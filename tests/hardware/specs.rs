//! The computer's specs in the report: the memory, the threads and the display's size, each absent
//! where the system does not say it.

use std::time::Instant;

use sixstar::engine::list::Size;

use crate::desk::{Desk, GIB};

/// A 4K desktop with 64 GiB and 24 threads, as the kernel and the compositor say them.
#[test]
fn report_carries_the_memory_the_threads_and_the_display() {
    let mut desk = Desk::new();
    desk.memory(64 * GIB);
    desk.threads(24);
    // The listener that answered nobody gives way to one with an output.
    desk.output(&[(3840, 2160)]);
    let report = desk.report();
    assert_eq!(report.memory, Some(64 * GIB));
    assert_eq!(report.threads, Some(24));
    assert_eq!(
        report.display,
        Some(Size {
            width: 3840,
            height: 2160
        })
    );
    assert_eq!(
        report.card.as_ref().map(|card| card.name.as_str()),
        Some("Good card")
    );
}

/// The threads count the kernel's ranges, also those that skip numbers.
#[test]
fn threads_are_counted_from_the_kernels_ranges() {
    let desk = Desk::new();
    desk.threads(8);
    assert_eq!(desk.report().threads, Some(8));
    desk.write("sys/devices/system/cpu/online", "0-3,8-11,16\n");
    assert_eq!(desk.report().threads, Some(9));
    // A range that cannot be counted says nothing.
    desk.write("sys/devices/system/cpu/online", "0-x\n");
    assert_eq!(desk.report().threads, None);
}

/// A session without an output, an X11 session, or a system that says neither memory nor threads:
/// the value is absent, never 0.
#[test]
fn what_the_system_does_not_say_is_absent_never_zero() {
    let mut desk = Desk::new();
    desk.output(&[]);
    assert_eq!(desk.report().display, None);
    // X11: no Wayland socket is named.
    desk.computer.wayland_display = None;
    let report = desk.report();
    assert_eq!((report.wayland.clone(), report.display), (None, None));
    desk.computer.wayland_display = Some("wayland-5".into());
    desk.remove("proc/meminfo");
    let report = desk.report();
    assert_eq!((report.memory, report.threads), (None, None));
}

/// Several outputs: the largest counts, whichever the registry names first; an output whose mode
/// is no size counts as none.
#[test]
fn the_largest_output_counts() {
    let mut desk = Desk::new();
    desk.output(&[(1920, 1080), (3840, 2160), (2560, 1440)]);
    assert_eq!(
        desk.report().display,
        Some(Size {
            width: 3840,
            height: 2160
        })
    );
    desk.output(&[(0, 0)]);
    assert_eq!(desk.report().display, None, "a mode of no size");
}

/// The socket takes the connection and never answers: the display is absent within a second and the
/// check goes on with everything else it found.
#[test]
fn a_socket_that_never_answers_leaves_the_display_absent_and_the_check_goes_on() {
    let mut desk = Desk::new();
    desk.memory(64 * GIB);
    desk.threads(24);
    desk.silent();
    let started = Instant::now();
    let report = desk.report();
    let took = started.elapsed();
    assert_eq!(report.display, None);
    assert!(report.wayland.is_some(), "the socket took the connection");
    assert!(
        took < std::time::Duration::from_secs(2),
        "{took:?}: the check waited on a compositor that says nothing"
    );
    assert_eq!((report.memory, report.threads), (Some(64 * GIB), Some(24)));
    assert_eq!(
        report.card.as_ref().map(|card| card.name.as_str()),
        Some("Good card")
    );
}

/// A mode changed between two checks: the second check reports the new size.
#[test]
fn a_mode_changed_between_two_checks_is_reported_by_the_second() {
    let mut desk = Desk::new();
    let compositor = desk.output(&[(1920, 1080)]);
    assert_eq!(
        desk.report().display,
        Some(Size {
            width: 1920,
            height: 1080
        })
    );
    compositor.set_mode(0, (3840, 2160));
    assert_eq!(
        desk.report().display,
        Some(Size {
            width: 3840,
            height: 2160
        })
    );
}
