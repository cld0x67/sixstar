//! A compositor of the tests' own that answers: it offers as many outputs as the test names, each
//! with the current mode the test sets. It is not the compositor of the person who runs the tests.

use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use wayland_server::backend::ClientData;
use wayland_server::protocol::wl_output::{self, WlOutput};
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New};

/// The current mode of one output, in pixels, as the test sets it.
type Mode = Arc<Mutex<(i32, i32)>>;

/// Compositors of the tests' own. Their sockets stay until the test's process ends.
pub(crate) struct Compositor {
    modes: Vec<Mode>,
}

impl Compositor {
    /// Listens at `socket`, showing one output of each of `modes`; none with no mode.
    pub(crate) fn listen(socket: &Path, modes: &[(i32, i32)]) -> Self {
        let listener = UnixListener::bind(socket).expect("listen");
        let modes: Vec<Mode> = modes
            .iter()
            .map(|&mode| Arc::new(Mutex::new(mode)))
            .collect();
        let served: Arc<[Mode]> = modes.clone().into();
        thread::spawn(move || serve(&listener, &served));
        Self { modes }
    }

    /// Changes the current mode of the output at `at`; the next program that asks sees it.
    pub(crate) fn set_mode(&self, at: usize, mode: (i32, i32)) {
        *self.modes[at].lock().expect("the mode") = mode;
    }
}

struct Program;

impl ClientData for Program {}

fn serve(listener: &UnixListener, modes: &[Mode]) {
    let mut display = Display::<Program>::new().expect("make a compositor");
    let mut handle = display.handle();
    for mode in modes {
        handle.create_global::<Program, WlOutput, _>(4, Arc::clone(mode));
    }
    listener.set_nonblocking(true).expect("do not wait");
    loop {
        if let Ok((stream, _)) = listener.accept() {
            handle
                .insert_client(stream, Arc::new(Program))
                .expect("take the program");
        }
        display
            .dispatch_clients(&mut Program)
            .expect("read the requests");
        drop(display.flush_clients());
        thread::sleep(Duration::from_millis(1));
    }
}

impl GlobalDispatch<WlOutput, Mode> for Program {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlOutput>,
        global_data: &Mode,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let (width, height) = *global_data.lock().expect("the mode");
        let output = data_init.init(resource, ());
        output.geometry(
            0,
            0,
            600,
            340,
            wl_output::Subpixel::Unknown,
            "Tests' own".to_owned(),
            "Output".to_owned(),
            wl_output::Transform::Normal,
        );
        output.mode(wl_output::Mode::Current, width, height, 60_000);
        output.done();
    }
}

impl Dispatch<WlOutput, ()> for Program {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlOutput,
        _: wl_output::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
