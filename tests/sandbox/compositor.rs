//! Compositors of the tests' own: the real one of a desktop without a screen, and one that can
//! misbehave. Neither is the compositor of the person who runs the tests.

use std::fs;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, poll};
use rustix::time::Timespec;
use wayland_protocols::ext::data_control::v1::server::ext_data_control_manager_v1::{
    self, ExtDataControlManagerV1,
};
use wayland_protocols::wp::security_context::v1::server::{
    wp_security_context_manager_v1::{self, WpSecurityContextManagerV1},
    wp_security_context_v1::{self, WpSecurityContextV1},
};
use wayland_server::backend::protocol::Interface;
use wayland_server::backend::{
    ClientData, ClientId, GlobalHandler, GlobalId, Handle, ObjectData, ObjectId,
};
use wayland_server::protocol::wl_compositor::{self, WlCompositor};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
};

use crate::fixture::{Fixture, wait_until};

/// KWin without a screen. It runs in a container that holds neither the real home nor the sockets
/// of the real session.
pub(crate) struct Kwin(Child);

impl Kwin {
    pub(crate) fn start(fixture: &Fixture) -> Self {
        let run = fixture.path("run");
        fs::create_dir_all(&run).expect("make a folder");
        fs::create_dir_all(fixture.path("desktop")).expect("make a folder");
        let log = fs::File::create(fixture.path("desktop/log")).expect("make the log");
        let compositor = Command::new("bwrap")
            .args(["--die-with-parent", "--unshare-pid", "--dev-bind", "/", "/"])
            .args(["--proc", "/proc", "--tmpfs", "/home", "--tmpfs", "/run"])
            .args(["--tmpfs", "/tmp", "--bind"])
            .args([&fixture.root, &fixture.root])
            .args(["kwin_wayland", "--virtual", "--no-lockscreen"])
            .args(["--no-global-shortcuts", "--socket", "wayland-7"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", fixture.path("desktop"))
            .env("XDG_RUNTIME_DIR", &run)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .expect("start KWin: this test needs bubblewrap and `kwin_wayland`");
        let mut kwin = Self(compositor);
        wait_until("KWin listens", || {
            let ended = kwin.0.try_wait().expect("ask for KWin's end");
            assert!(
                ended.is_none(),
                "KWin cannot run here, so this test proves nothing: {}",
                fs::read_to_string(fixture.path("desktop/log")).unwrap_or_default()
            );
            run.join("wayland-7").exists()
        });
        kwin
    }
}

impl Drop for Kwin {
    fn drop(&mut self) {
        if let Err(error) = self.0.kill().and_then(|()| self.0.wait()) {
            eprintln!("cannot end KWin: {error}");
        }
    }
}

/// What the small compositor does when a program asks for a restricted connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Restricts,
    /// It does not know the protocol.
    NotOffered,
    Refuses,
    /// It takes the request and never says a word again.
    FallsSilent,
    /// It agrees, and nobody answers on the new connection.
    NeverServes,
    /// It agrees, and the new connection offers as much as the plain one.
    RestrictsNothing,
    /// It agrees, and the new connection offers the interface of this name besides.
    AlsoOffers(&'static str),
}

/// A compositor that offers `wl_compositor`, the clipboard and, unless told otherwise, restricted
/// connections without the clipboard.
pub(crate) struct Compositor {
    /// Whether it still accepts programs on a restricted connection.
    open: Arc<AtomicBool>,
}

impl Compositor {
    /// Listens at the socket of the fixture's session until the test's process ends.
    pub(crate) fn start(fixture: &Fixture, answer: Answer) -> Self {
        let path = fixture.path("run/wayland-7");
        fs::create_dir_all(path.parent().expect("a file in a folder")).expect("make a folder");
        Self::listen(&path, answer)
    }

    fn listen(path: &Path, answer: Answer) -> Self {
        let listener = UnixListener::bind(path).expect("listen");
        let open = Arc::default();
        let compositor = Self {
            open: Arc::clone(&open),
        };
        thread::spawn(move || serve(&listener, answer, &open));
        compositor
    }

    pub(crate) fn has_restricted_connection(&self) -> bool {
        self.open.load(Ordering::Relaxed)
    }
}

struct State {
    answer: Answer,
    asked: Option<(UnixListener, OwnedFd)>,
    restricted: Option<(UnixListener, OwnedFd)>,
}

struct Program {
    is_restricted: bool,
}

impl ClientData for Program {}

fn serve(listener: &UnixListener, answer: Answer, open: &AtomicBool) {
    let mut display = Display::<State>::new().expect("make a compositor");
    let mut handle = display.handle();
    handle.create_global::<State, WlCompositor, _>(6, ());
    handle.create_global::<State, ExtDataControlManagerV1, _>(1, answer);
    if answer != Answer::NotOffered {
        handle.create_global::<State, WpSecurityContextManagerV1, _>(1, ());
    }
    if let Answer::AlsoOffers(name) = answer {
        let interface = Box::leak(Box::new(Interface {
            name,
            version: 1,
            requests: &[],
            events: &[],
            c_ptr: None,
        }));
        handle
            .backend_handle()
            .create_global::<State>(interface, 1, Arc::new(OnlyRestricted));
    }
    listener.set_nonblocking(true).expect("do not wait");
    let mut state = State {
        answer,
        asked: None,
        restricted: None,
    };
    loop {
        if let Ok((stream, _)) = listener.accept() {
            let program = Program {
                is_restricted: false,
            };
            handle
                .insert_client(stream, Arc::new(program))
                .expect("take the program");
        }
        if answer != Answer::NeverServes
            && let Some((listener, _)) = &state.restricted
            && let Ok((stream, _)) = listener.accept()
        {
            let program = Program {
                is_restricted: true,
            };
            handle
                .insert_client(stream, Arc::new(program))
                .expect("take the program");
        }
        if state
            .restricted
            .as_ref()
            .is_some_and(|(_, end)| has_hung_up(end))
        {
            state.restricted = None;
        }
        open.store(state.restricted.is_some(), Ordering::Relaxed);
        display
            .dispatch_clients(&mut state)
            .expect("read the requests");
        if answer == Answer::FallsSilent && state.restricted.is_some() {
            loop {
                thread::park();
            }
        }
        // A program that is gone needs no answer.
        drop(display.flush_clients());
        thread::sleep(Duration::from_millis(1));
    }
}

fn has_hung_up(end: &OwnedFd) -> bool {
    let mut ends = [PollFd::from_borrowed_fd(end.as_fd(), PollFlags::empty())];
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    poll(&mut ends, Some(&now)).expect("ask for the end");
    // The protocol's end is the reading one: a writing end would report an error instead.
    ends[0].revents().contains(PollFlags::HUP)
}

/// An interface that only a restricted connection is offered. Nothing binds it: the launcher only
/// reads its name.
struct OnlyRestricted;

impl GlobalHandler<State> for OnlyRestricted {
    fn can_view(&self, _: ClientId, client: &Arc<dyn ClientData>, _: GlobalId) -> bool {
        client
            .downcast_ref::<Program>()
            .is_some_and(|program| program.is_restricted)
    }

    fn bind(
        self: Arc<Self>,
        _: &Handle,
        _: &mut State,
        _: ClientId,
        _: GlobalId,
        _: ObjectId,
    ) -> Arc<dyn ObjectData<State>> {
        unreachable!("the tests only look at what is offered")
    }
}

fn is_restricted(client: &Client) -> bool {
    client
        .get_data::<Program>()
        .is_some_and(|program| program.is_restricted)
}

impl GlobalDispatch<WlCompositor, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlCompositor>,
        (): &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl GlobalDispatch<ExtDataControlManagerV1, Answer> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtDataControlManagerV1>,
        _: &Answer,
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, answer: &Answer) -> bool {
        !is_restricted(&client) || *answer == Answer::RestrictsNothing
    }
}

impl GlobalDispatch<WpSecurityContextManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpSecurityContextManagerV1>,
        (): &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, (): &()) -> bool {
        !is_restricted(&client)
    }
}

impl Dispatch<WlCompositor, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlCompositor,
        _: wl_compositor::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        unreachable!("the tests draw nothing here");
    }
}

impl Dispatch<ExtDataControlManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtDataControlManagerV1,
        _: ext_data_control_manager_v1::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        unreachable!("the tests only look at what is offered");
    }
}

impl Dispatch<WpSecurityContextManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WpSecurityContextManagerV1,
        request: wp_security_context_manager_v1::Request,
        (): &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_security_context_manager_v1::Request::CreateListener {
            id,
            listen_fd,
            close_fd,
        } = request
        {
            data_init.init(id, ());
            let listener = UnixListener::from(listen_fd);
            listener.set_nonblocking(true).expect("do not wait");
            state.asked = Some((listener, close_fd));
        }
    }
}

impl Dispatch<WpSecurityContextV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WpSecurityContextV1,
        request: wp_security_context_v1::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if !matches!(request, wp_security_context_v1::Request::Commit) {
            return;
        }
        if state.answer == Answer::Refuses {
            resource.post_error(
                wp_security_context_v1::Error::InvalidMetadata,
                "not for this program",
            );
        } else {
            state.restricted = state.asked.take();
        }
    }
}
