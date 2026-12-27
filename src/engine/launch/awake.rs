//! Asks the person's desktop to stay awake while the game runs: no sleep, no dimmed or blank screen.
//!
//! The launcher asks on the desktop's session bus, which the sandbox never shows the game. The
//! desktop portal is asked first, as every desktop that has one answers it; desktops without one
//! often still answer the older screensaver service. Both let the request go when the connection
//! that made it closes, so the launcher's own end lets it go too.

use std::collections::HashMap;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use zbus::connection::Builder;
use zbus::{Connection, OwnedObjectPath, Variant};

/// A desktop that answers at all answers within this.
const PATIENCE: Duration = Duration::from_secs(5);
/// The portal's flags for "suspend" and "idle".
const SLEEP_AND_IDLE: u32 = 4 | 8;
const APPLICATION: &str = "SixStar";
const REASON: &str = "The game is running";

/// Who answered the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptAwake {
    Portal,
    ScreenSaver,
    /// No bus, or no service on it that keeps a desktop awake. The game runs all the same.
    Nobody,
}

/// The request, held until this is dropped.
#[derive(Debug)]
pub(super) struct Awake {
    /// Dropping it wakes the thread that holds the connection, which then closes it.
    _release: mpsc::Sender<()>,
    answer: mpsc::Receiver<KeptAwake>,
}

impl Awake {
    /// Asks on the bus at `address` on a thread of its own, so the start never waits for it.
    pub(super) fn ask(address: Option<String>) -> Self {
        let (release, released) = mpsc::channel::<()>();
        let (answered, answer) = mpsc::sync_channel(1);
        // A thread that cannot start drops its end of `answered`, which [`Self::answer`] takes for
        // nobody having answered.
        drop(
            thread::Builder::new()
                .name("awake".to_owned())
                .spawn(move || {
                    let held = address.and_then(|address| ask_on(&address));
                    let who = held.as_ref().map_or(KeptAwake::Nobody, |(who, _)| *who);
                    // The game may have ended already, and nobody waits for the answer then.
                    let _ = answered.send(who);
                    // Returns when the sender is dropped.
                    let _ = released.recv();
                    drop(held);
                }),
        );
        Self {
            _release: release,
            answer,
        }
    }

    /// Who answered. Waits for the answer when the game ended before it came, as long as a
    /// connection and a call may take.
    pub(super) fn answer(&self) -> KeptAwake {
        self.answer
            .recv_timeout(PATIENCE.saturating_mul(2))
            .unwrap_or(KeptAwake::Nobody)
    }
}

fn ask_on(address: &str) -> Option<(KeptAwake, Connection)> {
    zbus::block_on(ask_on_async(address))
}

async fn ask_on_async(address: &str) -> Option<(KeptAwake, Connection)> {
    let connection = Builder::address(address)
        .method_timeout(PATIENCE)
        .build()
        .await
        .ok()?;
    let options: HashMap<&str, Variant<'_>> = HashMap::from([("reason", Variant::from(REASON))]);
    let portal = connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Inhibit"),
            "Inhibit",
            &("", SLEEP_AND_IDLE, options),
        )
        .await
        .and_then(|reply| reply.body().deserialize::<OwnedObjectPath>());
    if portal.is_ok() {
        return Some((KeptAwake::Portal, connection));
    }
    let screensaver = connection
        .call_method(
            Some("org.freedesktop.ScreenSaver"),
            "/org/freedesktop/ScreenSaver",
            Some("org.freedesktop.ScreenSaver"),
            "Inhibit",
            &(APPLICATION, REASON),
        )
        .await
        .and_then(|reply| reply.body().deserialize::<u32>());
    screensaver
        .is_ok()
        .then_some((KeptAwake::ScreenSaver, connection))
}
