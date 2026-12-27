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

/// The window's own size on the desktop.
fn window_size(opened: &Opened) -> (u32, u32) {
    let size = opened.window.window().size();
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
