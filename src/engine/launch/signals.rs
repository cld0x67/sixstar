//! Stops the game when the launcher is asked to end: SIGTERM from Lutris, Steam or the system,
//! SIGINT from Ctrl+C in a terminal, SIGHUP when the terminal closes. On Windows: Ctrl+C, Ctrl+Break
//! and the console window's closing, counted as SIGINT, SIGQUIT and SIGHUP.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;

#[cfg(unix)]
use tokio::signal::unix::{SignalKind, signal};
#[cfg(windows)]
use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close};
use tokio::sync::oneshot;

use super::Stopper;

/// The numbers Windows' console events count as.
#[cfg(windows)]
const INTERRUPT: i32 = 2;
#[cfg(windows)]
const QUIT: i32 = 3;
#[cfg(windows)]
const HANG_UP: i32 = 1;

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
#[cfg(windows)]
pub fn stop_on_signals(stopper: Stopper) -> io::Result<Signals> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()?;
    let (mut interrupt, mut quit, mut hang_up) = {
        let _inside = runtime.enter();
        (ctrl_c()?, ctrl_break()?, ctrl_close()?)
    };
    let received = Arc::new(AtomicI32::new(0));
    let (done, mut ended) = oneshot::channel();
    let record = Arc::clone(&received);
    thread::Builder::new()
        .name("signals".to_owned())
        .spawn(move || {
            runtime.block_on(async {
                let number = tokio::select! {
                    _ = interrupt.recv() => INTERRUPT,
                    _ = quit.recv() => QUIT,
                    _ = hang_up.recv() => HANG_UP,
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

/// Starts catching the signals, on a thread of its own.
///
/// # Errors
///
/// When the system refuses a thread or a handler for them; nothing is caught then.
#[cfg(unix)]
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
