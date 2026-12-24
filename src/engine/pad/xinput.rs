//! Windows: XInput pads, asked 60 times a second while on.

use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use super::{Action, Level, Reader, Snapshot};

/// How often each pad is asked while the reader is on.
const POLL: Duration = Duration::from_micros(16_667);
/// The pads XInput has: user indexes 0 to 3.
const PADS: usize = 4;

/// Starts the reader, off, on a thread of its own.
pub(super) fn start(told: impl FnMut(Action) + Send + 'static) -> io::Result<Reader> {
    let (orders, waits) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("pads".to_owned())
        .spawn(move || run(&waits, told))?;
    Ok(Reader {
        control: Some(orders),
        thread: Some(thread),
    })
}

fn run(waits: &Receiver<bool>, mut told: impl FnMut(Action) + Send) {
    let mut pads: [Option<Level>; PADS] = [None, None, None, None];
    let mut on = false;
    loop {
        if !on {
            // Off: no pad is asked; the thread waits for the next order.
            match waits.recv() {
                Ok(order) => {
                    on = order;
                    if !on {
                        continue;
                    }
                }
                Err(_) => return,
            }
        }
        let now = Instant::now();
        let mut actions = Vec::new();
        for (user, pad) in pads.iter_mut().enumerate() {
            let user = u32::try_from(user).unwrap_or(0);
            let Some(polled) = crate::windows::xinput_pad(user) else {
                *pad = None;
                continue;
            };
            let snapshot = Snapshot {
                buttons: polled.buttons,
                left_x: polled.left_x,
                left_y: polled.left_y,
            };
            match pad {
                Some(level) => level.next(snapshot, now, &mut |action| actions.push(action)),
                None => {
                    *pad = Some(Level::first(snapshot, now, &mut |action| {
                        actions.push(action);
                    }));
                }
            }
        }
        for action in actions {
            told(action);
        }
        match waits.recv_timeout(POLL) {
            Ok(order) => {
                on = order;
                if !on {
                    pads = [None, None, None, None];
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
