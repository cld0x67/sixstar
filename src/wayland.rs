//! Brings the window to the front on Wayland through winit's own display and surface.

#![expect(
    unsafe_code,
    reason = "Wayland calls on winit's display; each block says why it is sound"
)]

use slint::winit_030::winit::raw_window_handle::{
    DisplayHandle, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
    WindowHandle,
};
use slint::winit_030::winit::window::{UserAttentionType, Window};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

/// Brings `window` to the front on Wayland: with `token` through `xdg_activation_v1`, else, or
/// where the desktop lacks it, by asking for attention. `false` for another display server.
pub(crate) fn bring_to_front(window: &Window, token: Option<&str>) -> bool {
    let (Ok(display), Ok(surface)) = (window.display_handle(), window.window_handle()) else {
        return false;
    };
    if !matches!(display.as_raw(), RawDisplayHandle::Wayland(_)) {
        return false;
    }
    let activated = token.and_then(|token| activate(display, surface, token));
    if activated.is_none() {
        window.request_user_attention(Some(UserAttentionType::Informational));
    }
    true
}

/// Hands `token` to the desktop for `surface`; `None` where the desktop took none.
fn activate(display: DisplayHandle<'_>, surface: WindowHandle<'_>, token: &str) -> Option<()> {
    let (RawDisplayHandle::Wayland(shown), RawWindowHandle::Wayland(drawn)) =
        (display.as_raw(), surface.as_raw())
    else {
        return None;
    };
    // SAFETY: `display` promises a live wl_display for as long as it is borrowed, which is this
    // whole call; the guest backend and every copy of it are dropped before the call returns.
    let backend = unsafe { Backend::from_foreign_display(shown.display.as_ptr().cast()) };
    let connection = Connection::from_backend(backend);
    // SAFETY: `surface` promises a live wl_surface for as long as it is borrowed, and the id is
    // used within this call alone; `from_ptr` refuses a pointer of another interface.
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), drawn.surface.as_ptr().cast()) };
    let surface = WlSurface::from_id(&connection, id.ok()?).ok()?;
    let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
    let activation: XdgActivationV1 = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
    activation.activate(token.to_owned(), &surface);
    activation.destroy();
    connection.flush().ok()
}

struct State;

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: XdgActivationV1);

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicBool as Flag, Ordering as Order};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use slint::winit_030::winit::raw_window_handle::{
        self, WaylandDisplayHandle, WaylandWindowHandle,
    };
    use wayland_client::protocol::wl_compositor::WlCompositor as ClientCompositor;
    use wayland_protocols::xdg::activation::v1::server::xdg_activation_v1::{
        self, XdgActivationV1,
    };
    use wayland_server::backend::ClientData;
    use wayland_server::protocol::wl_compositor::{self, WlCompositor};
    use wayland_server::protocol::wl_surface::{self, WlSurface as ServerSurface};
    use wayland_server::{Client, DataInit, Display, DisplayHandle, GlobalDispatch, New, Resource};

    /// What the compositor heard: the token and the protocol id of the surface activated.
    type Heard = Arc<Mutex<Option<(String, u32)>>>;

    struct Offered {
        activated: Heard,
    }

    struct Program;

    impl ClientData for Program {}

    impl GlobalDispatch<WlCompositor, ()> for Offered {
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

    impl wayland_server::Dispatch<WlCompositor, ()> for Offered {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &WlCompositor,
            request: wl_compositor::Request,
            (): &(),
            _: &DisplayHandle,
            data_init: &mut DataInit<'_, Self>,
        ) {
            if let wl_compositor::Request::CreateSurface { id } = request {
                data_init.init(id, ());
            }
        }
    }

    impl wayland_server::Dispatch<ServerSurface, ()> for Offered {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &ServerSurface,
            _: wl_surface::Request,
            (): &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
        }
    }

    impl GlobalDispatch<XdgActivationV1, ()> for Offered {
        fn bind(
            _: &mut Self,
            _: &DisplayHandle,
            _: &Client,
            resource: New<XdgActivationV1>,
            (): &(),
            data_init: &mut DataInit<'_, Self>,
        ) {
            data_init.init(resource, ());
        }
    }

    impl wayland_server::Dispatch<XdgActivationV1, ()> for Offered {
        fn request(
            state: &mut Self,
            _: &Client,
            _: &XdgActivationV1,
            request: xdg_activation_v1::Request,
            (): &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
            if let xdg_activation_v1::Request::Activate { token, surface } = request {
                let id = surface.id().protocol_id();
                *state.activated.lock().expect("the activation") = Some((token, id));
            }
        }
    }

    /// A compositor on `socket` that offers `wl_compositor` and, when `offer` is set,
    /// `xdg_activation_v1`, running until `stop` is set.
    fn compositor(socket: &Path, offer: bool, stop: Arc<Flag>) -> (thread::JoinHandle<()>, Heard) {
        let listener = UnixListener::bind(socket).expect("listen");
        let activated: Heard = Arc::default();
        let seen = Arc::clone(&activated);
        let serving = thread::spawn(move || {
            let mut display = Display::<Offered>::new().expect("a compositor");
            let mut handle = display.handle();
            handle.create_global::<Offered, WlCompositor, _>(6, ());
            if offer {
                handle.create_global::<Offered, XdgActivationV1, _>(1, ());
            }
            let (stream, _) = listener.accept().expect("a client");
            drop(
                handle
                    .insert_client(stream, Arc::new(Program))
                    .expect("take the client"),
            );
            let mut state = Offered { activated: seen };
            while !stop.load(Order::SeqCst) {
                drop(display.dispatch_clients(&mut state));
                drop(display.flush_clients());
                thread::sleep(Duration::from_millis(1));
            }
        });
        (serving, activated)
    }

    /// The client half: connects to `socket` and creates a surface, with the pointers
    /// `raw-window-handle` hands the window; `None` where this machine has no libwayland-client.
    fn client(socket: &Path) -> Option<(Connection, WlSurface)> {
        let stream = UnixStream::connect(socket).expect("connect");
        let connection = match Connection::from_socket(stream) {
            Ok(connection) => connection,
            Err(wayland_client::ConnectError::NoWaylandLib) => return None,
            Err(error) => panic!("a client: {error:?}"),
        };
        let (globals, queue) = registry_queue_init::<Viewer>(&connection).expect("the globals");
        let compositor: ClientCompositor = globals
            .bind(&queue.handle(), 1..=6, ())
            .expect("wl_compositor");
        let surface = compositor.create_surface(&queue.handle(), ());
        Some((connection, surface))
    }

    struct Viewer;

    impl Dispatch<WlRegistry, GlobalListContents> for Viewer {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    delegate_noop!(Viewer: ClientCompositor);
    delegate_noop!(Viewer: WlSurface);

    /// [`activate`] on the display and surface of `client`, borrowed as winit lends its own.
    fn activate_on((connection, surface): &(Connection, WlSurface)) -> Option<()> {
        let shown = NonNull::new(connection.backend().display_ptr().cast()).expect("display");
        let shown = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(shown));
        // SAFETY: `connection` keeps its wl_display live while it is borrowed here.
        let shown = unsafe { raw_window_handle::DisplayHandle::borrow_raw(shown) };
        let drawn = NonNull::new(surface.id().as_ptr().cast()).expect("surface");
        let drawn = RawWindowHandle::Wayland(WaylandWindowHandle::new(drawn));
        // SAFETY: nothing destroys the wl_surface while its connection is borrowed here.
        let drawn = unsafe { WindowHandle::borrow_raw(drawn) };
        activate(shown, drawn, "the-token")
    }

    /// The activation arrives with the token the second start sent, for the window's own surface;
    /// a desktop that lacks the protocol has `activate` say so.
    #[test]
    fn activation_reaches_the_desktop_with_the_token_and_the_windows_surface() {
        let folder = tempfile::tempdir().expect("a test folder");
        let socket = folder.path().join("wayland-test");
        let stop = Arc::new(Flag::new(false));
        let (serving, activated) = compositor(&socket, true, Arc::clone(&stop));
        let Some(shown) = client(&socket) else {
            stop.store(true, Order::SeqCst);
            serving.join().expect("the compositor ends");
            eprintln!("no libwayland-client here: the activation is not checked");
            return;
        };
        assert_eq!(activate_on(&shown), Some(()));
        let end = Instant::now() + Duration::from_secs(10);
        let heard = loop {
            let heard = activated.lock().expect("the activation").clone();
            if let Some(heard) = heard {
                break heard;
            }
            assert!(Instant::now() < end, "the activation never arrived");
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(heard, ("the-token".to_owned(), shown.1.id().protocol_id()));
        stop.store(true, Order::SeqCst);
        serving.join().expect("the compositor ends");

        let socket = folder.path().join("wayland-plain");
        let stop = Arc::new(Flag::new(false));
        let (serving, activated) = compositor(&socket, false, Arc::clone(&stop));
        let shown = client(&socket).expect("a client as before");
        assert_eq!(activate_on(&shown), None);
        assert!(activated.lock().expect("the activation").is_none());
        stop.store(true, Order::SeqCst);
        serving.join().expect("the compositor ends");
    }
}
