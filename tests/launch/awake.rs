//! The desktop is asked to stay awake while the game runs, on a session bus of the test's own with a
//! portal and a screensaver of the test's own; without either the game runs all the same.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};
use sixstar::engine::launch::{self, KeptAwake};
use sixstar::engine::watch::Verdict;
use zbus::connection::Builder;
use zbus::message::Header;
use zbus::{Connection, ObjectPath, OwnedObjectPath, OwnedVariant};

use crate::fixture::{Fixture, wait_until};

/// A session bus that knows no service of the computer: nothing it is asked starts a program.
struct Bus {
    daemon: Child,
    address: String,
}

impl Bus {
    fn start(fixture: &Fixture) -> Self {
        let socket = fixture.path("run/bus");
        let config = fixture.path("run/bus.conf");
        fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                 <busconfig><type>session</type><listen>unix:path={}</listen>\
                 <policy context=\"default\"><allow send_destination=\"*\"/><allow own=\"*\"/>\
                 <allow receive_sender=\"*\"/></policy></busconfig>\n",
                socket.display()
            ),
        )
        .expect("write the bus's settings");
        let mut daemon = Command::new("timeout")
            .args(["300", "dbus-daemon", "--nofork", "--print-address"])
            .arg(format!("--config-file={}", config.display()))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("piped"))
            .read_line(&mut address)
            .expect("the bus's address");
        Self {
            daemon,
            address: address.trim().to_owned(),
        }
    }

    async fn connect(&self) -> Connection {
        Builder::address(self.address.as_str())
            .build()
            .await
            .expect("connect to the test's bus")
    }

    fn has_owner(&self, name: &str) -> bool {
        zbus::block_on(async {
            self.connect()
                .await
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "NameHasOwner",
                    &(name,),
                )
                .await
                .and_then(|reply| reply.body().deserialize::<bool>())
                .expect("ask the bus")
        })
    }
}

impl Drop for Bus {
    /// `timeout` hands a TERM on to the bus, and a KILL to nobody.
    fn drop(&mut self) {
        let ended = i32::try_from(self.daemon.id())
            .ok()
            .and_then(Pid::from_raw)
            .ok_or_else(|| std::io::Error::other("no process number"))
            .and_then(|pid| Ok(kill_process(pid, Signal::TERM)?))
            .and_then(|()| self.daemon.wait().map(drop));
        if let Err(error) = ended {
            eprintln!("cannot end the test's bus: {error}");
        }
    }
}

/// Who asked, with the portal's flags or the screensaver's application name.
type Asked = Arc<Mutex<Vec<(String, String)>>>;

struct Portal(Asked);

#[zbus::interface(name = "org.freedesktop.portal.Inhibit")]
impl Portal {
    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus hands a call's values over by value"
    )]
    fn inhibit(
        &self,
        window: &str,
        flags: u32,
        options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: Header<'_>,
    ) -> OwnedObjectPath {
        let reason = options
            .get("reason")
            .and_then(|reason| String::try_from(reason.clone()).ok())
            .unwrap_or_default();
        let sender = header.sender().map_or_default(ToString::to_string);
        self.0.lock().expect("a lock nobody poisoned").push((
            sender,
            format!("window {window:?}, flags {flags}, reason {reason}"),
        ));
        ObjectPath::from_static_str_unchecked("/org/freedesktop/portal/desktop/request/1/t").into()
    }
}

struct ScreenSaver(Asked);

#[zbus::interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaver {
    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus hands a call's values over by value"
    )]
    fn inhibit(&self, application: &str, reason: &str, #[zbus(header)] header: Header<'_>) -> u32 {
        let sender = header.sender().map_or_default(ToString::to_string);
        self.0
            .lock()
            .expect("a lock nobody poisoned")
            .push((sender, format!("{application}: {reason}")));
        7
    }
}

fn asked(asked: &Asked) -> Vec<(String, String)> {
    asked.lock().expect("a lock nobody poisoned").clone()
}

fn with_bus(fixture: &Fixture, bus: &Bus) -> launch::Desktop {
    let mut desktop = fixture.desktop();
    desktop.session_bus = Some(bus.address.clone());
    desktop
}

#[test]
fn portal_keeps_the_desktop_awake_while_the_game_runs_and_lets_go_after() {
    let fixture = Fixture::new();
    let bus = Bus::start(&fixture);
    let asked_portal = Asked::default();
    let _portal = zbus::block_on(
        Builder::address(bus.address.as_str())
            .name("org.freedesktop.portal.Desktop")
            .serve_at(
                "/org/freedesktop/portal/desktop",
                Portal(Arc::clone(&asked_portal)),
            )
            .build(),
    )
    .expect("the portal");
    fixture.umu("sleep 1000");
    let game =
        launch::start(&fixture.silent(), &with_bus(&fixture, &bus), |_| {}).expect("the start");
    wait_until("the portal is asked", || !asked(&asked_portal).is_empty());
    let calls = asked(&asked_portal);
    let [(sender, call)] = calls.as_slice() else {
        panic!("{calls:?}");
    };
    assert_eq!(call, "window \"\", flags 12, reason The game is running");
    assert!(
        bus.has_owner(sender),
        "the request ended while the game runs"
    );

    game.stop().expect("the stop");
    let outcome = game.wait();
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
    assert_eq!(outcome.kept_awake, KeptAwake::Portal);
    // The portal lets a request go when the connection that made it closes.
    wait_until("the request ends", || !bus.has_owner(sender));
}

#[test]
fn screensaver_keeps_the_desktop_awake_where_there_is_no_portal() {
    let fixture = Fixture::new();
    let bus = Bus::start(&fixture);
    let asked_screensaver = Asked::default();
    let _screensaver = zbus::block_on(
        Builder::address(bus.address.as_str())
            .name("org.freedesktop.ScreenSaver")
            .serve_at(
                "/org/freedesktop/ScreenSaver",
                ScreenSaver(Arc::clone(&asked_screensaver)),
            )
            .build(),
    )
    .expect("the screensaver");
    fixture.umu("sleep 1000");
    let game =
        launch::start(&fixture.silent(), &with_bus(&fixture, &bus), |_| {}).expect("the start");
    wait_until("the screensaver is asked", || {
        !asked(&asked_screensaver).is_empty()
    });
    let calls = asked(&asked_screensaver);
    let [(sender, call)] = calls.as_slice() else {
        panic!("{calls:?}");
    };
    assert_eq!(call, "SixStar: The game is running");
    game.stop().expect("the stop");
    assert_eq!(game.wait().kept_awake, KeptAwake::ScreenSaver);
    wait_until("the request ends", || !bus.has_owner(sender));
}

#[test]
fn game_runs_all_the_same_where_nothing_keeps_the_desktop_awake() {
    let fixture = Fixture::new();
    let bus = Bus::start(&fixture);
    fixture.umu("echo '[larp exited with code 0]'");
    for session_bus in [
        // A bus without either service.
        Some(bus.address.clone()),
        // A bus that is gone.
        Some(format!("unix:path={}", fixture.path("run/gone").display())),
        None,
    ] {
        fs::write(fixture.log(), "").expect("empty the log");
        let mut desktop = fixture.desktop();
        desktop.session_bus = session_bus.clone();
        let game = launch::start(&fixture.silent(), &desktop, |_| {}).expect("the start");
        let mut game = game;
        while !game.has_ended() {
            game.status();
            std::thread::sleep(Duration::from_millis(20));
        }
        let outcome = game.wait();
        assert_eq!(outcome.ending.verdict, Verdict::Ended, "{session_bus:?}");
        assert_eq!(outcome.kept_awake, KeptAwake::Nobody, "{session_bus:?}");
    }
}
