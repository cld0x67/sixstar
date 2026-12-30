//! The interface size on every system: a size the window held is given back on return, a resize
//! the person made sets the other sizes, and a grown window stays on its display.

use sixstar::ui::{Screen, Section};
use slint::ComponentHandle;

use crate::common::screens;
use crate::opened::Opened;

/// The Launcher tab of Settings with the interface size kept at `index`.
fn keeping(index: usize) -> Screen {
    let mut screen = screens::settings(Section::Launcher);
    screen.more.window.interface_size = index;
    screen.more.window.changed = index != 2;
    screen
}

/// The display the window stands on, as the window system tells it.
fn on_display(opened: &Opened, (width, height): (f32, f32)) {
    opened.window.set_display_width(width);
    opened.window.set_display_height(height);
}

/// The Launcher tab of Settings at `index`, with `size` kept for the window.
fn keeping_size(index: usize, size: [u16; 2]) -> Screen {
    let mut screen = keeping(index);
    screen.more.window.kept_size = Some(size);
    screen
}

/// The window's own size on the desktop.
fn window_size(opened: &Opened) -> (u32, u32) {
    let size = opened.window.window().size();
    (size.width, size.height)
}

/// The window's own size in its logical pixels, at its current screen scale.
fn logical_window_size(opened: &Opened) -> (f32, f32) {
    let window = opened.window.window();
    let size = window.size().to_logical(window.scale_factor());
    (size.width, size.height)
}

/// The window's top-left corner on the desktop, in its own pixels.
fn window_position(opened: &Opened) -> (f32, f32) {
    let window = opened.window.window();
    let at = window.position().to_logical(window.scale_factor());
    (at.x, at.y)
}

/// A size a display held back on the way up is given back as it was on the way down.
#[test]
fn interface_size_returns_to_the_size_the_window_had_at_a_size() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    on_display(&opened, (1500.0, 950.0));
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1000, 680));
    // 150% asks 1500 by 1020, and the 950 high display holds it to 1500 by 950.
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1500, 950));
    // Back at 100% the window is the 1000 by 680 it had there, not 950 scaled down by a third.
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1000, 680));
}

/// A window the person resized is the size the other interface sizes grow from.
#[test]
fn a_person_resizing_the_window_sets_the_other_sizes() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    on_display(&opened, (1920.0, 1080.0));
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1500, 1020));
    opened.headless.resize(1200, 900);
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (800, 600));
}

/// A window grown by its interface stays whole on its display, and keeps its corner going back.
#[test]
fn a_grown_window_stays_on_its_display() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    on_display(&opened, (1920.0, 1080.0));
    opened.headless.move_to((460.0, 96.0));
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1500, 1020));
    // 460 + 1500 is 40 past the display's right edge, and 96 + 1020 is 36 past its bottom.
    assert_eq!(window_position(&opened), (420.0, 60.0));
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1000, 680));
    assert_eq!(window_position(&opened), (420.0, 60.0));
}

/// A size chosen while the window is maximized is given when it leaves, and going back to a size
/// gives the size that size had before.
#[test]
fn a_size_chosen_while_maximized_is_given_when_the_window_leaves() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    on_display(&opened, (1920.0, 1080.0));
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1500, 1020));
    // 150% on the display, then maximized: 100% chosen there changes the page, not the window.
    opened.window.window().set_maximized(true);
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1500, 1020));
    // Restored, the window takes the 100% size it had, not a share of the maximized one.
    opened.window.window().set_maximized(false);
    opened.headless.resize(1500, 1020);
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1000, 680));
    // Maximize at 100%, choose 150% there, then restore: the window grows to 150%.
    opened.window.window().set_maximized(true);
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1000, 680));
    opened.window.window().set_maximized(false);
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1500, 1020));
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1000, 680));
}

/// A window moved to another display between two sizes keeps its whole frame there.
#[test]
fn a_window_moved_to_another_display_stays_on_it() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    on_display(&opened, (1920.0, 1080.0));
    opened.headless.move_to((460.0, 96.0));
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1500, 1020));
    // A 1440 by 900 display offers 150% too, but the 150% window fits no more: it shrinks to
    // the display and moves whole onto it.
    on_display(&opened, (1440.0, 900.0));
    opened.window.set_display_x(1920.0);
    opened.headless.move_to((2100.0, 100.0));
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1440, 900));
    assert_eq!(window_position(&opened), (1920.0, 0.0));
    // Back at 100% the window is the 1000 by 680 it had, whole on this display too.
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1000, 680));
    let (x, y) = window_position(&opened);
    assert!(x >= 1920.0 && x + 1000.0 <= 1920.0 + 1440.0 && y >= 0.0 && y + 680.0 <= 900.0);
}

/// A resize by hand at 100 % interface size keeps the size the person gave the window.
#[test]
fn a_resized_window_gives_the_size_the_person_gave_it() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    opened.display(&keeping(2));
    opened.headless.resize(1300, 900);
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1300, 900));
    assert_eq!(opened.window.window_size(), Some([1300, 900]));
}

/// A resize to 1300 by 900 at 125 % interface size keeps the 1040 by 720 size at 100 %, which
/// a start at 100 % opens at.
#[test]
fn a_resize_at_125_percent_keeps_the_1040_by_720_size_at_100_percent() {
    let opened = Opened::new(&keeping(4), (1250, 850));
    opened.display(&keeping(4));
    opened.headless.resize(1300, 900);
    opened.display(&keeping(4));
    assert_eq!(window_size(&opened), (1300, 900));
    assert_eq!(opened.window.window_size(), Some([1040, 720]));
}

/// The same on a screen of 150 % scale: 1300 by 900 logical pixels are 1950 by 1350 screen
/// pixels, and still keep 1040 by 720.
#[test]
fn a_resize_at_125_percent_keeps_the_same_size_on_a_scale_of_150_percent() {
    let opened = Opened::new(&keeping(4), (1250, 850));
    opened.display(&keeping(4));
    opened.headless.set_scale(1.5);
    opened.headless.resize(1950, 1350);
    opened.display(&keeping(4));
    assert_eq!(logical_window_size(&opened), (1300.0, 900.0));
    assert_eq!(opened.window.window_size(), Some([1040, 720]));
}

/// A start at 100 % opens at the kept 1040 by 720 rather than the window's first 1000 by 680.
#[test]
fn a_kept_size_opens_the_window_at_it() {
    let screen = keeping_size(2, [1040, 720]);
    let opened = Opened::new(&screen, (1000, 680));
    opened.display(&screen);
    assert_eq!(window_size(&opened), (1040, 720));
    assert_eq!(opened.window.window_size(), None);
}

/// A kept size too large for the screen it opens on is held to the screen and is not the
/// person's; back on a large screen the window takes the person's size again.
#[test]
fn a_kept_size_fits_a_small_screen_and_returns_on_a_large_one() {
    let screen = keeping_size(2, [1300, 900]);
    let opened = Opened::new(&screen, (1000, 680));
    on_display(&opened, (900.0, 600.0));
    opened.display(&screen);
    assert_eq!(window_size(&opened), (900, 600));
    assert_eq!(opened.window.window_size(), None);
    on_display(&opened, (1920.0, 1080.0));
    opened.display(&screen);
    assert_eq!(window_size(&opened), (1300, 900));
    assert_eq!(opened.window.window_size(), None);
}

/// At 100 % interface size a kept size taller than the display is held to the display, and the
/// person's size stays kept.
#[test]
fn a_kept_size_at_100_percent_is_held_to_a_short_display() {
    let screen = keeping_size(2, [1300, 900]);
    let opened = Opened::new(&screen, (1000, 680));
    on_display(&opened, (1366.0, 768.0));
    opened.display(&screen);
    assert_eq!(window_size(&opened), (1300, 768));
    assert_eq!(opened.window.window_size(), None);
}

/// Maximized or full screen, the window keeps the size from before it.
#[test]
fn a_maximized_or_full_screen_window_keeps_the_size_from_before() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    opened.display(&keeping(2));
    opened.headless.resize(1300, 900);
    opened.display(&keeping(2));
    let window = opened.window.window();
    for (maximized, fullscreen) in [(true, false), (false, true)] {
        window.set_maximized(maximized);
        window.set_fullscreen(fullscreen);
        opened.display(&keeping(2));
        assert_eq!(opened.window.window_size(), Some([1300, 900]));
    }
}

/// A start at 100 % with "Start maximized" off opens at the kept size, not maximized.
#[test]
fn a_kept_size_opens_not_maximized_with_start_maximized_off() {
    let screen = keeping_size(2, [1300, 900]);
    let opened = Opened::new(&screen, (1000, 680));
    opened.display(&screen);
    assert_eq!(window_size(&opened), (1300, 900));
    assert!(!opened.window.window().is_maximized());
}

/// The interface size changed without a resize by hand keeps nothing new: the window opens at
/// its first size.
#[test]
fn an_interface_size_change_without_a_resize_keeps_no_size() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1000, 680));
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1500, 1020));
    assert_eq!(opened.window.window_size(), None);
}

/// The interface size changed without a resize by hand keeps a size kept before unchanged.
#[test]
fn a_kept_size_stays_kept_while_the_interface_size_changes() {
    let screen = keeping_size(2, [1300, 900]);
    let opened = Opened::new(&screen, (1000, 680));
    opened.display(&screen);
    assert_eq!(window_size(&opened), (1300, 900));
    opened.display(&keeping_size(5, [1300, 900]));
    assert_eq!(window_size(&opened), (1950, 1350));
    assert_eq!(opened.window.window_size(), None);
}

/// A kept 3000 by 2000 opens at it on a display that holds the window to 1920 by 1080 while
/// nobody knows the display yet: the held size is not the person's, and the kept size returns on
/// a large screen.
#[test]
fn a_display_holding_a_window_smaller_before_it_is_known_is_not_the_persons() {
    let screen = keeping_size(2, [3000, 2000]);
    let opened = Opened::new(&screen, (1000, 680));
    // The kept size is asked for and stands at once, before the window's display is known.
    opened.display(&screen);
    assert_eq!(window_size(&opened), (3000, 2000));
    // The desktop holds the window to 1920 by 1080 before it tells the window its display.
    opened.headless.resize(1920, 1080);
    opened.display(&screen);
    assert_eq!(opened.window.window_size(), None);
    on_display(&opened, (1920.0, 1080.0));
    opened.display(&screen);
    assert_eq!(window_size(&opened), (1920, 1080));
    assert_eq!(opened.window.window_size(), None);
    on_display(&opened, (3840.0, 2160.0));
    opened.display(&screen);
    assert_eq!(window_size(&opened), (3000, 2000));
    assert_eq!(opened.window.window_size(), None);
}

/// A kept 3000 by 2000 held to a 1920 by 1080 display that is already known is not the person's
/// either, and a smaller size the person drags afterwards is.
#[test]
fn a_display_holding_a_window_smaller_after_it_is_known_is_not_the_persons() {
    let screen = keeping_size(2, [3000, 2000]);
    let opened = Opened::new(&screen, (1000, 680));
    // The kept size is asked for and stands at once, before the window's display is known.
    opened.display(&screen);
    assert_eq!(window_size(&opened), (3000, 2000));
    // The desktop knows the 1920 by 1080 display and holds the window to it.
    on_display(&opened, (1920.0, 1080.0));
    opened.headless.resize(1920, 1080);
    opened.display(&screen);
    assert_eq!(window_size(&opened), (1920, 1080));
    assert_eq!(opened.window.window_size(), None);
    // A smaller size the person drags afterwards is the person's.
    opened.headless.resize(1800, 1000);
    opened.display(&screen);
    assert_eq!(window_size(&opened), (1800, 1000));
    assert_eq!(opened.window.window_size(), Some([1800, 1000]));
}

/// A relaunch that failed brings the window back at the size it had, not at the 1000 by 680 a
/// new window takes from the markup, and that size stays kept.
#[test]
fn a_window_shown_again_after_a_failed_relaunch_keeps_its_size() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    on_display(&opened, (1920.0, 1080.0));
    opened.display(&keeping(2));
    opened.headless.resize(1400, 1000);
    opened.display(&keeping(2));
    assert_eq!(opened.window.window_size(), Some([1400, 1000]));
    // The window goes and comes back as a new window at the preferred 1000 by 680.
    opened.headless.resize(1000, 680);
    opened.window.restore_size();
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1400, 1000));
    assert_eq!(opened.window.window_size(), Some([1400, 1000]));
}
