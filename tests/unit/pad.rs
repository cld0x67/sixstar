//! The pad reader's core: which control makes which action, what repeats and when, what a stick
//! counts, and what waits for a release when reading starts.

use std::time::{Duration, Instant};

use super::code::{
    ABS_HAT0X, ABS_HAT0Y, ABS_X, ABS_Y, BTN_DPAD_DOWN, BTN_DPAD_LEFT, BTN_DPAD_RIGHT, BTN_DPAD_UP,
    BTN_EAST, BTN_SOUTH, BTN_TL, BTN_TR,
};
use super::xinput_bits::{
    A, B, DPAD_DOWN, DPAD_LEFT, DPAD_RIGHT, DPAD_UP, LEFT_SHOULDER, RIGHT_SHOULDER,
};
use super::{Action, Core, FIRST_REPEAT, Level, NEXT_REPEAT, Snapshot};

fn at(base: Instant, millis: u64) -> Instant {
    base + Duration::from_millis(millis)
}

fn packet(core: &mut Core, now: Instant) -> Vec<Action> {
    let mut out = Vec::new();
    core.packet(now, &mut |action| out.push(action));
    out
}

fn tick(core: &mut Core, now: Instant) -> Vec<Action> {
    let mut out = Vec::new();
    core.tick(now, &mut |action| out.push(action));
    out
}

fn key(core: &mut Core, now: Instant, code: u16, down: bool) -> Vec<Action> {
    core.key(code, down);
    packet(core, now)
}

fn axis(core: &mut Core, now: Instant, code: u16, value: i32) -> Vec<Action> {
    core.axis(code, value);
    packet(core, now)
}

fn free_sticks(core: &mut Core, now: Instant) {
    core.axis(ABS_X, 0);
    core.axis(ABS_Y, 0);
    assert_eq!(packet(core, now), []);
}

#[test]
fn the_eight_actions_follow_the_controls_by_position() {
    let base = Instant::now();
    let mut core = Core::new();

    assert_eq!(key(&mut core, base, BTN_SOUTH, true), [Action::Press]);
    assert_eq!(key(&mut core, base, BTN_SOUTH, false), []);
    assert_eq!(key(&mut core, base, BTN_EAST, true), [Action::Back]);
    assert_eq!(key(&mut core, base, BTN_EAST, false), []);
    assert_eq!(
        key(&mut core, base, BTN_TL, true),
        [Action::PreviousSection]
    );
    assert_eq!(key(&mut core, base, BTN_TL, false), []);
    assert_eq!(key(&mut core, base, BTN_TR, true), [Action::NextSection]);
    assert_eq!(key(&mut core, base, BTN_TR, false), []);

    for (code, action) in [
        (BTN_DPAD_UP, Action::Up),
        (BTN_DPAD_DOWN, Action::Down),
        (BTN_DPAD_LEFT, Action::Left),
        (BTN_DPAD_RIGHT, Action::Right),
    ] {
        assert_eq!(key(&mut core, base, code, true), [action]);
        assert_eq!(key(&mut core, base, code, false), []);
    }

    // A pad that reports its directional pad as a hat: y negative up, x negative left.
    assert_eq!(axis(&mut core, base, ABS_HAT0Y, -1), [Action::Up]);
    assert_eq!(axis(&mut core, base, ABS_HAT0Y, 0), []);
    assert_eq!(axis(&mut core, base, ABS_HAT0Y, 1), [Action::Down]);
    assert_eq!(axis(&mut core, base, ABS_HAT0Y, 0), []);
    assert_eq!(axis(&mut core, base, ABS_HAT0X, -1), [Action::Left]);
    assert_eq!(axis(&mut core, base, ABS_HAT0X, 0), []);
    assert_eq!(axis(&mut core, base, ABS_HAT0X, 1), [Action::Right]);
    assert_eq!(axis(&mut core, base, ABS_HAT0X, 0), []);

    // The left stick in the kernel's axes: x positive right, y negative up.
    free_sticks(&mut core, base);
    assert_eq!(axis(&mut core, base, ABS_X, 32767), [Action::Right]);
    assert_eq!(axis(&mut core, base, ABS_X, 0), []);
    assert_eq!(axis(&mut core, base, ABS_X, -32768), [Action::Left]);
    assert_eq!(axis(&mut core, base, ABS_X, 0), []);
    assert_eq!(axis(&mut core, base, ABS_Y, -32768), [Action::Up]);
    assert_eq!(axis(&mut core, base, ABS_Y, 0), []);
    assert_eq!(axis(&mut core, base, ABS_Y, 32767), [Action::Down]);
    assert_eq!(axis(&mut core, base, ABS_Y, 0), []);
}

#[test]
fn controls_the_launcher_does_not_read_do_nothing() {
    let base = Instant::now();
    let mut core = Core::new();
    // BTN_WEST, BTN_NORTH, BTN_SELECT, BTN_START, BTN_TL2, a keyboard key and BTN_TRIGGER.
    for code in [0x134, 0x133, 0x13a, 0x13b, 0x138, 0x160, 0x120] {
        assert_eq!(key(&mut core, base, code, true), []);
        assert_eq!(key(&mut core, base, code, false), []);
    }
    // ABS_Z, ABS_RX, ABS_RY and the other hat axes.
    for (code, value) in [
        (0x02, 32767),
        (0x03, 32767),
        (0x04, 32767),
        (0x12, 1),
        (0x13, 1),
    ] {
        assert_eq!(axis(&mut core, base, code, value), []);
    }
    // A release of a button that is not down counts nothing.
    assert_eq!(key(&mut core, base, BTN_SOUTH, false), []);
    // A press repeated while the button stays down counts once.
    assert_eq!(key(&mut core, base, BTN_SOUTH, true), [Action::Press]);
    assert_eq!(key(&mut core, base, BTN_SOUTH, true), []);
}

#[test]
fn a_held_direction_repeats_after_400_ms_and_then_every_120_ms() {
    let base = Instant::now();
    let mut core = Core::new();
    assert_eq!(key(&mut core, base, BTN_DPAD_UP, true), [Action::Up]);
    assert_eq!(core.next_due(), Some(base + FIRST_REPEAT));
    assert_eq!(tick(&mut core, at(base, 399)), []);
    assert_eq!(tick(&mut core, at(base, 400)), [Action::Up]);
    assert_eq!(core.next_due(), Some(base + FIRST_REPEAT + NEXT_REPEAT));
    assert_eq!(tick(&mut core, at(base, 519)), []);
    assert_eq!(tick(&mut core, at(base, 520)), [Action::Up]);
    assert_eq!(tick(&mut core, at(base, 639)), []);
    assert_eq!(tick(&mut core, at(base, 640)), [Action::Up]);
    assert_eq!(base + FIRST_REPEAT + NEXT_REPEAT * 2, at(base, 640));
    assert_eq!(key(&mut core, at(base, 650), BTN_DPAD_UP, false), []);
    assert_eq!(core.next_due(), None);
    assert_eq!(tick(&mut core, at(base, 2000)), []);

    // The left stick follows the same clock.
    let mut core = Core::new();
    free_sticks(&mut core, base);
    assert_eq!(axis(&mut core, base, ABS_X, 32767), [Action::Right]);
    assert_eq!(tick(&mut core, at(base, 399)), []);
    assert_eq!(tick(&mut core, at(base, 400)), [Action::Right]);
    assert_eq!(tick(&mut core, at(base, 520)), [Action::Right]);
}

#[test]
fn nothing_but_a_direction_repeats() {
    let base = Instant::now();
    let mut core = Core::new();
    for code in [BTN_SOUTH, BTN_EAST, BTN_TL, BTN_TR] {
        assert_eq!(key(&mut core, base, code, true).len(), 1);
    }
    // All four held for one and a half seconds: no tick repeats any of them.
    for step in 0..30 {
        assert_eq!(tick(&mut core, at(base, 50 + step * 50)), []);
    }
    for code in [BTN_SOUTH, BTN_EAST, BTN_TL, BTN_TR] {
        assert_eq!(key(&mut core, at(base, 1550), code, false), []);
    }
    // A direction does repeat.
    assert_eq!(
        key(&mut core, at(base, 1600), BTN_DPAD_LEFT, true),
        [Action::Left]
    );
    assert_eq!(tick(&mut core, at(base, 1999)), []);
    assert_eq!(tick(&mut core, at(base, 2000)), [Action::Left]);
}

#[test]
fn a_stick_counts_past_half_and_frees_below_a_third() {
    let base = Instant::now();
    let mut core = Core::new();
    free_sticks(&mut core, base);

    // Half of the way is 16383.5: 16384 is past it.
    assert_eq!(axis(&mut core, base, ABS_X, 16383), []);
    assert_eq!(axis(&mut core, base, ABS_X, 16384), [Action::Right]);
    // Between a third and half it stays held and keeps repeating.
    assert_eq!(axis(&mut core, at(base, 100), ABS_X, 10923), []);
    assert_eq!(tick(&mut core, at(base, 400)), [Action::Right]);
    // Below a third (10922.33) it is free and the repeating stops.
    assert_eq!(axis(&mut core, at(base, 410), ABS_X, 10922), []);
    assert_eq!(core.next_due(), None);
    assert_eq!(tick(&mut core, at(base, 1000)), []);

    // The same on the left side.
    assert_eq!(axis(&mut core, at(base, 1010), ABS_X, -16383), []);
    assert_eq!(
        axis(&mut core, at(base, 1020), ABS_X, -16384),
        [Action::Left]
    );
    assert_eq!(axis(&mut core, at(base, 1030), ABS_X, -10923), []);
    assert_eq!(tick(&mut core, at(base, 1420)), [Action::Left]);
    assert_eq!(axis(&mut core, at(base, 1430), ABS_X, -10922), []);
    assert_eq!(core.next_due(), None);
    assert_eq!(tick(&mut core, at(base, 2000)), []);
}

#[test]
fn a_control_held_when_reading_starts_counts_only_after_let_go() {
    let base = Instant::now();

    // A stick already past half: movement while held counts nothing until it is free.
    let mut core = Core::new();
    assert_eq!(axis(&mut core, base, ABS_X, 32767), []);
    assert_eq!(tick(&mut core, at(base, 400)), []);
    assert_eq!(axis(&mut core, at(base, 410), ABS_X, 32767), []);
    assert_eq!(axis(&mut core, at(base, 420), ABS_X, 0), []);
    assert_eq!(
        axis(&mut core, at(base, 430), ABS_X, 32767),
        [Action::Right]
    );

    // Buttons blocked from a first snapshot wait for their release.
    let mut core = Core::new();
    core.held(BTN_SOUTH);
    core.held(BTN_DPAD_LEFT);
    core.held(0x134); // not a control read: ignored
    assert_eq!(key(&mut core, base, BTN_SOUTH, true), []);
    assert_eq!(key(&mut core, base, BTN_DPAD_LEFT, true), []);
    assert_eq!(key(&mut core, at(base, 10), BTN_SOUTH, false), []);
    assert_eq!(key(&mut core, at(base, 20), BTN_DPAD_LEFT, false), []);
    assert_eq!(
        key(&mut core, at(base, 30), BTN_SOUTH, true),
        [Action::Press]
    );
    assert_eq!(
        key(&mut core, at(base, 40), BTN_DPAD_LEFT, true),
        [Action::Left]
    );
}

#[test]
fn a_direction_from_both_sources_counts_and_repeats_once() {
    let base = Instant::now();
    let mut core = Core::new();
    free_sticks(&mut core, base);

    // The d-pad goes up, then the stick joins the same way: no second press.
    assert_eq!(key(&mut core, base, BTN_DPAD_UP, true), [Action::Up]);
    assert_eq!(axis(&mut core, at(base, 10), ABS_Y, -32767), []);
    assert_eq!(tick(&mut core, at(base, 400)), [Action::Up]);
    // The d-pad lets go while the stick stays up: still held, no new press.
    assert_eq!(key(&mut core, at(base, 410), BTN_DPAD_UP, false), []);
    assert_eq!(tick(&mut core, at(base, 520)), [Action::Up]);
    // The stick lets go: the repeat stops.
    assert_eq!(axis(&mut core, at(base, 530), ABS_Y, 0), []);
    assert_eq!(core.next_due(), None);
    assert_eq!(tick(&mut core, at(base, 1000)), []);

    // Two directions in one packet: the most recently engaged wins, and only one is told.
    let mut core = Core::new();
    free_sticks(&mut core, base);
    core.axis(ABS_Y, -32767);
    core.axis(ABS_X, 32767);
    assert_eq!(packet(&mut core, base), [Action::Right]);
    // Pushing the stick from right to left changes the held direction.
    assert_eq!(
        axis(&mut core, at(base, 100), ABS_X, -32767),
        [Action::Left]
    );
    assert_eq!(tick(&mut core, at(base, 499)), []);
    assert_eq!(tick(&mut core, at(base, 500)), [Action::Left]);
    // Letting go of the x axis leaves the up direction that is still pushed.
    assert_eq!(axis(&mut core, at(base, 510), ABS_X, 0), [Action::Up]);
    assert_eq!(tick(&mut core, at(base, 910)), [Action::Up]);
}

#[test]
fn xinput_snapshots_map_by_position_and_hold_until_let_go() {
    let base = Instant::now();
    let none = Snapshot::default();
    let held = Snapshot {
        buttons: A | DPAD_UP,
        left_x: 0,
        left_y: 32767,
    };
    let mut out = Vec::new();
    let mut level = Level::first(held, base, &mut |action| out.push(action));
    assert_eq!(out, [], "held at the start counts nothing");
    level.next(held, at(base, 16), &mut |action| out.push(action));
    assert_eq!(out, []);
    level.next(none, at(base, 32), &mut |action| out.push(action));
    assert_eq!(out, [], "letting go counts nothing yet");

    level.next(
        Snapshot { buttons: A, ..none },
        at(base, 48),
        &mut |action| out.push(action),
    );
    assert_eq!(out, [Action::Press]);
    out.clear();
    level.next(
        Snapshot {
            buttons: B | LEFT_SHOULDER | RIGHT_SHOULDER,
            ..none
        },
        at(base, 64),
        &mut |action| out.push(action),
    );
    assert_eq!(
        out,
        [Action::Back, Action::PreviousSection, Action::NextSection]
    );
    out.clear();
    level.next(none, at(base, 80), &mut |action| out.push(action));
    assert_eq!(out, []);

    for (bit, action) in [
        (DPAD_UP, Action::Up),
        (DPAD_DOWN, Action::Down),
        (DPAD_LEFT, Action::Left),
        (DPAD_RIGHT, Action::Right),
    ] {
        level.next(
            Snapshot {
                buttons: bit,
                ..none
            },
            at(base, 96),
            &mut |action| out.push(action),
        );
        assert_eq!(out, [action]);
        out.clear();
        level.next(none, at(base, 112), &mut |action| out.push(action));
        assert_eq!(out, []);
    }

    // The left stick was centred on the first snapshot, so pushing it counts; x negative left,
    // y positive up as XInput reports it.
    for (x, y, action) in [
        (-32767, 0, Action::Left),
        (32767, 0, Action::Right),
        (0, 32767, Action::Up),
        (0, -32767, Action::Down),
    ] {
        level.next(
            Snapshot {
                left_x: x,
                left_y: y,
                ..none
            },
            at(base, 128),
            &mut |action| out.push(action),
        );
        assert_eq!(out, [action]);
        out.clear();
    }

    // A held face button never repeats while the snapshots keep asking the pad.
    level.next(
        Snapshot { buttons: A, ..none },
        at(base, 144),
        &mut |action| out.push(action),
    );
    assert_eq!(out, [Action::Press]);
    out.clear();
    for step in 0..10 {
        level.next(
            Snapshot { buttons: A, ..none },
            at(base, 160 + step * 50),
            &mut |action| out.push(action),
        );
    }
    assert_eq!(out, []);
}
