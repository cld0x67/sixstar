//! A clock a test moves by hand for the run history: no test waits a minute of real time.

#![allow(
    dead_code,
    clippy::allow_attributes,
    reason = "each test crate uses its own share of the clock's moves"
)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use sixstar::engine::state::history::Clock;

/// A clock with a wall time and, when it has one, a clock that stops while the computer sleeps.
/// Clones share the one clock.
#[derive(Debug, Clone)]
pub(crate) struct FakeClock {
    inner: Arc<Mutex<Fake>>,
}

#[derive(Debug)]
struct Fake {
    /// Seconds since 1970 UTC.
    wall: u64,
    /// Seconds awake since the clock was made; `None` where the system offers no such clock.
    awake: Option<u64>,
}

impl FakeClock {
    /// A clock whose wall reads `wall` seconds since 1970, and whose awake time counts from zero
    /// when `sleep_free` is on, else which offers no sleep-free clock.
    pub(crate) fn new(wall: u64, sleep_free: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Fake {
                wall,
                awake: sleep_free.then_some(0),
            })),
        }
    }

    /// Time passes while the computer is awake: the wall and, when offered, the awake clock both
    /// move on.
    pub(crate) fn advance(&self, seconds: u64) {
        let mut fake = self.inner.lock().expect("the clock");
        fake.wall = fake.wall.saturating_add(seconds);
        if let Some(awake) = &mut fake.awake {
            *awake = awake.saturating_add(seconds);
        }
    }

    /// The computer sleeps: the wall clock moves on and a sleep-free clock stands still.
    pub(crate) fn sleep(&self, seconds: u64) {
        let mut fake = self.inner.lock().expect("the clock");
        fake.wall = fake.wall.saturating_add(seconds);
    }

    /// Sets the wall clock to `wall` seconds since 1970, as setting the computer's clock does.
    pub(crate) fn set_wall(&self, wall: u64) {
        self.inner.lock().expect("the clock").wall = wall;
    }
}

impl Clock for FakeClock {
    fn wall(&self) -> SystemTime {
        let wall = self.inner.lock().expect("the clock").wall;
        SystemTime::UNIX_EPOCH + Duration::from_secs(wall)
    }

    fn awake(&self) -> Option<Duration> {
        let awake = self.inner.lock().expect("the clock").awake;
        awake.map(Duration::from_secs)
    }
}
