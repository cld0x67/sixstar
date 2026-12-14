//! Stops the game when the launcher is asked to end: SIGTERM from Lutris, Steam or the system,
//! SIGINT from Ctrl+C in a terminal, SIGHUP when the terminal closes.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;

use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;

use super::game::Stopper;

/// Catches the three signals while it lives, and stops the game at the first. The launcher keeps
/// catching them after it is dropped: only a launcher that ends right after the game uses it.
#[derive(Debug)]
pub struct Signals {
    received: Arc<AtomicI32>,
    _done: oneshot::Sender<()>,
}

impl Signals {
    /// The number of the signal that stopped the game, if one did.
    #[must_use]
    pub fn received(&self) -> Option<i32> {
        match self.received.load(Ordering::SeqCst) {
            0 => None,
            number => Some(number),
        }
    }
}

/// Starts catching the signals, on a thread of its own.
///
/// # Errors
///
/// When the system refuses a thread or a handler for them; nothing is caught then.
pub fn stop_on_signals(stopper: Stopper) -> io::Result<Signals> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()?;
    let (mut terminate, mut interrupt, mut hang_up) = {
        let _inside = runtime.enter();
        (
            signal(SignalKind::terminate())?,
            signal(SignalKind::interrupt())?,
            signal(SignalKind::hangup())?,
        )
    };
    let received = Arc::new(AtomicI32::new(0));
    let (done, mut ended) = oneshot::channel();
    let record = Arc::clone(&received);
    thread::Builder::new()
        .name("signals".to_owned())
        .spawn(move || {
            runtime.block_on(async {
                let number = tokio::select! {
                    _ = terminate.recv() => SignalKind::terminate().as_raw_value(),
                    _ = interrupt.recv() => SignalKind::interrupt().as_raw_value(),
                    _ = hang_up.recv() => SignalKind::hangup().as_raw_value(),
                    _ = &mut ended => return,
                };
                record.store(number, Ordering::SeqCst);
                // A stop the system refuses leaves the game to end on its own; the caller waits
                // for that either way.
                drop(stopper.stop());
            });
        })?;
    Ok(Signals {
        received,
        _done: done,
    })
}
