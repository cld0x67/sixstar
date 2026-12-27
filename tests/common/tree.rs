//! Reads what a window holds: the tree Slint hands to screen readers, and the texts it draws.

use std::rc::Rc;

use i_slint_core::accessibility::{
    AccessibilityAction, AccessibleStringProperty, nearest_accessible_item,
};
use i_slint_core::item_tree::{ItemRc, ItemWeak, ParentItemTraversalMode};
use i_slint_core::items::{
    AccessibleRole, BasicBorderRectangle, BorderRectangle, ComplexText, Flickable, FocusReason,
    ImageItem, Opacity, Orientation, Path, Rectangle, SimpleText, TextHorizontalAlignment,
    TextVerticalAlignment, TextWrap,
};
use i_slint_core::window::{WindowAdapter, WindowInner};
use slint::{Brush, ComponentHandle, Image};

use super::Rgb;

/// Left, top, right and bottom in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Edges {
    pub(crate) left: f32,
    pub(crate) top: f32,
    pub(crate) right: f32,
    pub(crate) bottom: f32,
}

impl Edges {
    fn of(item: &ItemRc) -> Self {
        let geometry = item.geometry();
        let origin = item.map_to_window(geometry.origin);
        Self {
            left: origin.x,
            top: origin.y,
            right: origin.x + geometry.width(),
            bottom: origin.y + geometry.height(),
        }
    }

    pub(crate) fn centre(self) -> (f32, f32) {
        (
            f32::midpoint(self.left, self.right),
            f32::midpoint(self.top, self.bottom),
        )
    }

    /// Edges that only touch, or cross by the rounding of a length, do not overlap.
    pub(crate) fn overlaps(self, other: Self) -> bool {
        self.left + 0.1 < other.right
            && other.left + 0.1 < self.right
            && self.top + 0.1 < other.bottom
            && other.top + 0.1 < self.bottom
    }

    /// Within the two logical pixels that a text's width moves when its letters are placed on
    /// finer pixels.
    pub(crate) fn is_near(self, other: Self) -> bool {
        [
            self.left - other.left,
            self.top - other.top,
            self.right - other.right,
            self.bottom - other.bottom,
        ]
        .into_iter()
        .all(|difference| difference.abs() <= 2.0)
    }

    pub(crate) fn contains(self, other: Self) -> bool {
        self.left - 0.1 <= other.left
            && self.top - 0.1 <= other.top
            && self.right + 0.1 >= other.right
            && self.bottom + 0.1 >= other.bottom
    }

    /// These edges moved `by` toward the middle on every side.
    fn inset(self, by: f32) -> Self {
        Self {
            left: self.left + by,
            top: self.top + by,
            right: self.right - by,
            bottom: self.bottom - by,
        }
    }
}

/// One node a screen reader can stand on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Node {
    pub(crate) role: AccessibleRole,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) value: String,
    pub(crate) checked: Option<bool>,
    /// Whether it is the open one of its list, for a place of the rail.
    pub(crate) selected: Option<bool>,
    pub(crate) enabled: bool,
    pub(crate) edges: Edges,
    /// The row, card or form line the node stands in: the outermost enclosing item wider than it
    /// and no more than twice as high.
    pub(crate) row: Option<Edges>,
    /// The node is a text item rather than a box a component gave the role of text, such as a
    /// name that shows a tip.
    pub(crate) text_item: bool,
}

impl Node {
    fn of(item: &ItemRc) -> Self {
        let property = |what| {
            item.accessible_string_property(what)
                .map(|value| value.to_string())
        };
        let edges = Edges::of(item);
        let row = row_of(item, edges);
        Self {
            role: item.accessible_role(),
            name: property(AccessibleStringProperty::Label).unwrap_or_default(),
            description: property(AccessibleStringProperty::Description).unwrap_or_default(),
            value: property(AccessibleStringProperty::Value).unwrap_or_default(),
            checked: property(AccessibleStringProperty::Checked).map(|value| value == "true"),
            selected: property(AccessibleStringProperty::ItemSelected).map(|value| value == "true"),
            enabled: property(AccessibleStringProperty::Enabled)
                .is_none_or(|value| value == "true"),
            edges,
            row,
            text_item: item.downcast::<ComplexText>().is_some()
                || item.downcast::<SimpleText>().is_some(),
        }
    }

    pub(crate) fn is_control(&self) -> bool {
        matches!(
            self.role,
            AccessibleRole::Button
                | AccessibleRole::Switch
                | AccessibleRole::RadioButton
                | AccessibleRole::Combobox
                | AccessibleRole::Slider
        )
    }

    /// A row of the rail, which opens a place of the window.
    pub(crate) fn is_place(&self) -> bool {
        self.role == AccessibleRole::Tab
    }
}

/// One text on the screen.
#[derive(Clone, Debug)]
pub(crate) struct DrawnText {
    pub(crate) text: String,
    pub(crate) color: Rgb,
    /// The size of its letters in logical pixels; 0 where the text takes the window's own.
    pub(crate) size: f32,
    /// The spacing added after each letter, in logical pixels.
    pub(crate) letter_spacing: f32,
    pub(crate) edges: Edges,
    /// The part of `edges` that the letters reach.
    pub(crate) ink: Edges,
    /// The part of `ink` as high as the text's lines: a text that stands in the middle of a
    /// button is given all of the button's height, its border with it.
    pub(crate) line: Edges,
    /// The text is larger than the room it was given.
    pub(crate) is_cut: bool,
    /// A box around the text, such as a list's, shows only part of it.
    pub(crate) is_clipped: bool,
}

/// Every visible node, in the order a screen reader walks them.
pub(crate) fn nodes(window: &impl ComponentHandle) -> Vec<Node> {
    visible_items(window)
        .iter()
        .filter(|item| item.is_accessible())
        .map(Node::of)
        .collect()
}

/// The node a screen reader stands on, where the keyboard is.
pub(crate) fn focused(window: &impl ComponentHandle) -> Option<Node> {
    let window_inner = WindowInner::from_pub(window.window());
    // What the next picture would do first: make a question or row that came in since the
    // last one, whose creation puts the keyboard where it belongs.
    window_inner.ensure_tree_instantiated();
    let item = window_inner.focus_item.borrow().upgrade()?;
    Some(Node::of(&nearest_accessible_item(item)))
}

/// What the keyboard is on, to compare with where it was: names repeat, and places move as a box
/// scrolls.
pub(crate) fn focus_item(window: &impl ComponentHandle) -> ItemWeak {
    WindowInner::from_pub(window.window())
        .focus_item
        .borrow()
        .clone()
}

/// Takes the keyboard off whatever it is on, so that the next Tab starts at the first control.
pub(crate) fn clear_focus(window: &impl ComponentHandle) {
    let window = WindowInner::from_pub(window.window());
    let item = window.focus_item.borrow().upgrade();
    if let Some(item) = item {
        window.set_focus_item(&item, false, FocusReason::Programmatic);
    }
}

/// Presses the control of this name the way a screen reader does.
pub(crate) fn invoke(window: &impl ComponentHandle, name: &str) {
    invoke_one(window, name, Node::is_control);
}

/// Presses the `index`th control of this name, from 0 in reading order, as a screen reader does.
pub(crate) fn invoke_nth(window: &impl ComponentHandle, name: &str, index: usize) {
    let items = visible_items(window);
    let item = items
        .iter()
        .filter(|item| {
            item.is_accessible() && {
                let node = Node::of(item);
                Node::is_control(&node) && node.name == name
            }
        })
        .nth(index)
        .unwrap_or_else(|| panic!("no control {index} of this name: {name}"));
    item.accessible_action(&AccessibilityAction::Default);
}

/// Presses the rail's row of this place the way a screen reader does.
pub(crate) fn invoke_place(window: &impl ComponentHandle, name: &str) {
    invoke_one(window, name, Node::is_place);
}

fn invoke_one(window: &impl ComponentHandle, name: &str, wanted: fn(&Node) -> bool) {
    let items = visible_items(window);
    let mut named = items.iter().filter(|item| {
        item.is_accessible() && {
            let node = Node::of(item);
            wanted(&node) && node.name == name
        }
    });
    named
        .next()
        .expect("a control of this name")
        .accessible_action(&AccessibilityAction::Default);
}

/// Every visible text that says something.
pub(crate) fn texts(window: &impl ComponentHandle) -> Vec<DrawnText> {
    let adapter = WindowInner::from_pub(window.window()).window_adapter();
    visible_items(window)
        .iter()
        .filter_map(|item| drawn_text(item, &adapter))
        .filter(|drawn| !drawn.text.is_empty())
        .collect()
}

/// Every visible picture: where it stands and what it shows.
pub(crate) fn images(window: &impl ComponentHandle) -> Vec<(Edges, Image)> {
    visible_items(window)
        .iter()
        .filter_map(|item| {
            let image = item.downcast::<ImageItem>()?;
            Some((Edges::of(item), image.as_pin_ref().source()))
        })
        .collect()
}

/// The box of every visible scrolling area: what lies outside it is cut off.
pub(crate) fn scroll_boxes(window: &impl ComponentHandle) -> Vec<Edges> {
    visible_items(window)
        .iter()
        .filter(|item| item.downcast::<Flickable>().is_some())
        .map(Edges::of)
        .collect()
}

/// The box of every visible scrolling area whose content is wider than it: what lies left or right
/// of it is cut off.
pub(crate) fn sideways_boxes(window: &impl ComponentHandle) -> Vec<Edges> {
    visible_items(window)
        .iter()
        .filter_map(|item| {
            let content = item
                .downcast::<Flickable>()?
                .as_pin_ref()
                .content_width()
                .get();
            let edges = Edges::of(item);
            (content > edges.right - edges.left + 0.5).then_some(edges)
        })
        .collect()
}

/// The box of the tip while one shows, with the caret that some have at a side. The window draws it
/// over everything else, its words last and its caret right before them.
pub(crate) fn tip(window: &impl ComponentHandle) -> Option<Edges> {
    let items = visible_items(window);
    let (words, before) = items.split_last()?;
    if words.downcast::<ComplexText>().is_none() && words.downcast::<SimpleText>().is_none() {
        return None;
    }
    let mut ancestor = words.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(parent) = ancestor {
        if paints(&parent) {
            let edges = Edges::of(&parent);
            let caret = before
                .iter()
                .rev()
                .take_while(|item| **item != parent)
                .filter(|item| item.downcast::<Path>().is_some())
                .map(Edges::of);
            return Some(caret.fold(edges, |edges, caret| Edges {
                left: edges.left.min(caret.left),
                right: edges.right.max(caret.right),
                ..edges
            }));
        }
        ancestor = parent.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    None
}

/// The window's one tip while it shows, and its words. A box a page draws inside itself is no
/// tip of the window.
#[derive(Clone, Debug)]
pub(crate) struct Tip {
    pub(crate) edges: Edges,
    pub(crate) words: String,
}

/// What the window draws now, read in one walk of its tree.
pub(crate) struct Drawn {
    pub(crate) texts: Vec<DrawnText>,
    pub(crate) paths: Vec<Edges>,
    pub(crate) tip: Option<Tip>,
}

pub(crate) fn drawn(window: &impl ComponentHandle) -> Drawn {
    let items = visible_items(window);
    let adapter = WindowInner::from_pub(window.window()).window_adapter();
    let texts: Vec<DrawnText> = items
        .iter()
        .filter_map(|item| drawn_text(item, &adapter))
        .filter(|drawn| !drawn.text.is_empty())
        .collect();
    let paths = items
        .iter()
        .filter(|item| !faded_out(item))
        .filter_map(|item| {
            let path = item.downcast::<Path>()?;
            (!path.as_pin_ref().stroke().is_transparent()).then(|| Edges::of(item))
        })
        .collect();
    let tip = items
        .iter()
        .rev()
        .find_map(|item| {
            let drawn = drawn_text(item, &adapter)?;
            (!drawn.text.is_empty()).then(|| (item.clone(), drawn))
        })
        .and_then(|(last, drawn)| tip_box(window, &last, drawn));
    Drawn { texts, paths, tip }
}

/// The tip of `last`, whose words are `drawn`, when those words stand in an overlay that fills the
/// window and paints nothing of its own: a box the page itself draws is no window tip.
fn tip_box(window: &impl ComponentHandle, last: &ItemRc, drawn: DrawnText) -> Option<Tip> {
    let mut top = last.clone();
    while let Some(parent) = top.parent_item(ParentItemTraversalMode::StopAtPopups) {
        if parent
            .parent_item(ParentItemTraversalMode::StopAtPopups)
            .is_none()
        {
            break;
        }
        top = parent;
    }
    let size = window
        .window()
        .size()
        .to_logical(window.window().scale_factor());
    let full = Edges {
        left: 0.0,
        top: 0.0,
        right: size.width,
        bottom: size.height,
    };
    if paints(&top) || !Edges::of(&top).is_near(full) {
        return None;
    }
    let mut ancestor = last.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(parent) = ancestor {
        if paints(&parent) {
            return Some(Tip {
                edges: Edges::of(&parent),
                words: drawn.text,
            });
        }
        ancestor = parent.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    None
}

/// Every visible rectangle that paints a background or a border.
pub(crate) fn painted(window: &impl ComponentHandle) -> Vec<Edges> {
    visible_items(window)
        .iter()
        .filter(|item| paints(item))
        .map(Edges::of)
        .collect()
}

/// A painted shape and the accessible item it belongs to: its control, glyph spot or bar.
pub(crate) struct PaintedPart {
    pub(crate) edges: Edges,
    pub(crate) role: AccessibleRole,
    pub(crate) owner: Edges,
}

/// Every painted shape the window draws, with the nearest accessible item above it.
pub(crate) fn painted_parts(window: &impl ComponentHandle) -> Vec<PaintedPart> {
    visible_items(window)
        .iter()
        .filter(|item| paints(item))
        .filter_map(|item| {
            let owner = nearest_accessible_item(item.clone());
            owner.is_accessible().then(|| PaintedPart {
                edges: Edges::of(item),
                role: owner.accessible_role(),
                owner: Edges::of(&owner),
            })
        })
        .collect()
}

/// The box of every visible path the window draws with a stroke, such as a chevron or the undo
/// arrow.
pub(crate) fn stroked_paths(window: &impl ComponentHandle) -> Vec<Edges> {
    visible_items(window)
        .iter()
        .filter(|item| !faded_out(item))
        .filter_map(|item| {
            let path = item.downcast::<Path>()?;
            (!path.as_pin_ref().stroke().is_transparent()).then(|| Edges::of(item))
        })
        .collect()
}

/// What the window draws after this text and over some of it: shapes that paint, pictures and
/// other texts.
pub(crate) fn drawn_over(window: &impl ComponentHandle, text: &DrawnText) -> Vec<Edges> {
    let adapter = WindowInner::from_pub(window.window()).window_adapter();
    let items = visible_items(window);
    let at = drawn_at(&items, &adapter, text);
    items[at + 1..]
        .iter()
        .filter(|item| {
            !faded_out(item)
                && (paints(item)
                    || item.downcast::<ImageItem>().is_some()
                    || drawn_text(item, &adapter).is_some_and(|drawn| !drawn.text.is_empty()))
        })
        .map(Edges::of)
        .filter(|edges| edges.overlaps(text.edges))
        .collect()
}

/// What a painted shape covers: its whole box where it has a fill, only the band of its border
/// where it has none.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Paint {
    edges: Edges,
    /// The width of its border, for a shape without a fill.
    border_only: Option<f32>,
}

impl Paint {
    /// Whether the shape paints on some of the pixel whose top left corner is at `x` and `y`.
    pub(crate) fn covers(&self, x: f32, y: f32) -> bool {
        let outer = self.edges;
        let reaches = |edges: Edges| {
            edges.left < x + 1.0 && x < edges.right && edges.top < y + 1.0 && y < edges.bottom
        };
        if !reaches(outer) {
            return false;
        }
        self.border_only.is_none_or(|border| {
            let inner = outer.inset(border);
            // The pixel lies wholly in the hole the border goes around.
            !(inner.left <= x
                && x + 1.0 <= inner.right
                && inner.top <= y
                && y + 1.0 <= inner.bottom)
        })
    }
}

/// Every painted shape that reaches into `area` and none of `text`'s letters, whether the window
/// draws it before or after the text: a bar, a line or a ring that stands beside the text, not
/// behind it.
pub(crate) fn painted_beside(
    window: &impl ComponentHandle,
    text: &DrawnText,
    area: Edges,
) -> Vec<Paint> {
    visible_items(window)
        .iter()
        .filter(|item| paints(item))
        .map(|item| Paint {
            edges: Edges::of(item),
            border_only: (!has_fill(item)).then(|| border_width(item)),
        })
        .filter(|paint| {
            let edges = paint.edges;
            edges.left < area.right
                && area.left < edges.right
                && edges.top < area.bottom
                && area.top < edges.bottom
                && !edges.overlaps(text.line)
        })
        .collect()
}

/// The fill inside its border that the window draws last before `text` and that holds all of the
/// text's line: what the text stands on, such as a button's bar or a chip. A text that stands on
/// the page has none.
pub(crate) fn backing(window: &impl ComponentHandle, text: &DrawnText) -> Option<Edges> {
    let adapter = WindowInner::from_pub(window.window()).window_adapter();
    let items = visible_items(window);
    let at = drawn_at(&items, &adapter, text);
    items[..at]
        .iter()
        .rev()
        .filter(|item| paints(item) && has_fill(item))
        .map(|item| Edges::of(item).inset(border_width(item)))
        .find(|fill| fill.contains(text.line))
}

/// Where `text` stands among `items`, which the window draws in their order.
fn drawn_at(items: &[ItemRc], adapter: &Rc<dyn WindowAdapter>, text: &DrawnText) -> usize {
    items
        .iter()
        .position(|item| {
            drawn_text(item, adapter)
                .is_some_and(|drawn| drawn.text == text.text && drawn.edges == text.edges)
        })
        .unwrap_or_else(|| panic!("{text:?}: not drawn"))
}

/// A shape inside an `opacity: 0` layer paints nothing.
fn faded_out(item: &ItemRc) -> bool {
    let mut ancestor = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(parent) = ancestor {
        if let Some(opacity) = parent.downcast::<Opacity>()
            && opacity.as_pin_ref().opacity() <= 0.0
        {
            return true;
        }
        ancestor = parent.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    false
}

fn paints(item: &ItemRc) -> bool {
    if faded_out(item) {
        return false;
    }
    let paints = |background: Brush, border: f32, border_color: Brush| {
        !background.is_transparent() || border > 0.0 && !border_color.is_transparent()
    };
    if let Some(rectangle) = item.downcast::<Rectangle>() {
        return !rectangle.as_pin_ref().background().is_transparent();
    }
    if let Some(rectangle) = item.downcast::<BasicBorderRectangle>() {
        let rectangle = rectangle.as_pin_ref();
        let border = rectangle.border_width().get();
        return paints(rectangle.background(), border, rectangle.border_color());
    }
    item.downcast::<BorderRectangle>().is_some_and(|rectangle| {
        let rectangle = rectangle.as_pin_ref();
        let border = rectangle.border_width().get();
        paints(rectangle.background(), border, rectangle.border_color())
    })
}

/// A painting shape with a background of its own, not only a border.
fn has_fill(item: &ItemRc) -> bool {
    if let Some(rectangle) = item.downcast::<Rectangle>() {
        return !rectangle.as_pin_ref().background().is_transparent();
    }
    if let Some(rectangle) = item.downcast::<BasicBorderRectangle>() {
        return !rectangle.as_pin_ref().background().is_transparent();
    }
    item.downcast::<BorderRectangle>()
        .is_some_and(|rectangle| !rectangle.as_pin_ref().background().is_transparent())
}

/// The width of a shape's border in logical pixels; 0 for one without a border.
fn border_width(item: &ItemRc) -> f32 {
    if let Some(rectangle) = item.downcast::<BasicBorderRectangle>() {
        return rectangle.as_pin_ref().border_width().get();
    }
    item.downcast::<BorderRectangle>()
        .map_or(0.0, |rectangle| rectangle.as_pin_ref().border_width().get())
}

/// The width of every border the window draws, in logical pixels.
pub(crate) fn borders(window: &impl ComponentHandle) -> Vec<(Edges, f32)> {
    visible_items(window)
        .iter()
        .filter(|item| !faded_out(item))
        .filter_map(|item| {
            let color = if let Some(rectangle) = item.downcast::<BasicBorderRectangle>() {
                rectangle.as_pin_ref().border_color()
            } else {
                item.downcast::<BorderRectangle>()?
                    .as_pin_ref()
                    .border_color()
            };
            let width = border_width(item);
            (width > 0.0 && !color.is_transparent()).then(|| (Edges::of(item), width))
        })
        .collect()
}

/// The part of the window that the items around `item` that cut off their children leave it.
fn room_of(item: &ItemRc) -> Option<Edges> {
    let mut room: Option<Edges> = None;
    let mut parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(ancestor) = parent {
        if ancestor.borrow().as_ref().clips_children() {
            let edges = Edges::of(&ancestor);
            room = Some(room.map_or(edges, |room| Edges {
                left: room.left.max(edges.left),
                top: room.top.max(edges.top),
                right: room.right.min(edges.right),
                bottom: room.bottom.min(edges.bottom),
            }));
        }
        parent = ancestor.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    room
}

fn drawn_text(item: &ItemRc, adapter: &Rc<dyn WindowAdapter>) -> Option<DrawnText> {
    let (text, brush, wrap, alignment, size, letter_spacing) =
        if let Some(text) = item.downcast::<ComplexText>() {
            let text = text.as_pin_ref();
            let alignment = (text.horizontal_alignment(), text.vertical_alignment());
            let size = text.font_size().get();
            (
                text.text(),
                text.color(),
                text.wrap(),
                alignment,
                size,
                text.letter_spacing().get(),
            )
        } else {
            let text = item.downcast::<SimpleText>()?;
            let text = text.as_pin_ref();
            let alignment = (text.horizontal_alignment(), text.vertical_alignment());
            let size = text.font_size().get();
            (
                text.text(),
                text.color(),
                TextWrap::NoWrap,
                alignment,
                size,
                0.0,
            )
        };
    let Brush::SolidColor(color) = brush else {
        panic!("{text}: not in one colour");
    };
    assert_eq!(color.alpha(), 255, "{text}: not opaque");

    let edges = Edges::of(item);
    let wanted = |orientation, across| {
        let item_ref = item.borrow();
        item_ref
            .as_ref()
            .layout_info(orientation, across, adapter, item)
            .preferred
    };
    let width = edges.right - edges.left;
    let wanted_width = wanted(Orientation::Horizontal, -1.0);
    // The layout reports a text's height rounded up to a whole pixel, so a box as high as the
    // text's own line can read up to one pixel short of it.
    let height = edges.bottom - edges.top;
    let wanted_height = wanted(Orientation::Vertical, width);
    let is_cut =
        wanted_height > height + 1.0 || wrap == TextWrap::NoWrap && wanted_width > width + 0.5;
    // A word on Play's bar is drawn once on the filled part and once on the rest, each cut off
    // where its own part ends: only what is left of it is there.
    let room = room_of(item);
    let beside = |edges: Edges| {
        room.map_or(edges, |room| Edges {
            left: edges.left.max(room.left),
            right: edges.right.min(room.right),
            ..edges
        })
    };
    let unused = (width - wanted_width).max(0.0);
    let (across, down) = alignment;
    let unused_left = match across {
        TextHorizontalAlignment::Start | TextHorizontalAlignment::Left => 0.0,
        TextHorizontalAlignment::Center => unused / 2.0,
        TextHorizontalAlignment::End | TextHorizontalAlignment::Right => unused,
        other => panic!("{text}: aligned in a new way: {other:?}"),
    };
    let ink = beside(Edges {
        left: edges.left + unused_left,
        right: edges.right - (unused - unused_left),
        ..edges
    });
    let unused_height = (height - wanted_height).max(0.0);
    let unused_above = match down {
        TextVerticalAlignment::Top => 0.0,
        TextVerticalAlignment::Center => unused_height / 2.0,
        TextVerticalAlignment::Bottom => unused_height,
        other => panic!("{text}: aligned in a new way: {other:?}"),
    };
    let line = Edges {
        top: ink.top + unused_above,
        bottom: ink.bottom - (unused_height - unused_above),
        ..ink
    };
    if ink.right <= ink.left && wanted_width > 0.0 {
        return None;
    }
    Some(DrawnText {
        text: text.to_string(),
        color: [color.red(), color.green(), color.blue()],
        size,
        letter_spacing,
        edges: beside(edges),
        ink,
        line,
        is_cut,
        is_clipped: room.is_some_and(|room| !room.contains(edges)),
    })
}

/// The enclosing item that is a row, form line or card: wider than `own` and no more than four
/// times as high, as far out as that reaches, so that a glyph in a two-line row finds its row and
/// a control inside a picker finds its row. A box that scrolls is no row; a row no more than twice
/// as high wins, so that a stack of short rows is not taken for one row; and a box holding more
/// than one row of controls or readable texts, such as a list, is no row either.
fn row_of(item: &ItemRc, own: Edges) -> Option<Edges> {
    let within = |ancestor: &ItemRc, limit: f32| {
        let edges = Edges::of(ancestor);
        (ancestor.downcast::<Flickable>().is_none()
            && edges.right - edges.left > own.right - own.left + 8.0
            && edges.bottom - edges.top > own.bottom - own.top + 1.0
            && edges.bottom - edges.top <= limit
            && edges.contains(own)
            && single_row(ancestor))
        .then_some(edges)
    };
    let mut row = None;
    let mut parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    let tight = (own.bottom - own.top).mul_add(2.0, 12.0);
    let loose = (own.bottom - own.top).mul_add(4.0, 24.0);
    while let Some(ancestor) = parent {
        if let Some(edges) = within(&ancestor, tight) {
            row = Some(edges);
        }
        parent = ancestor.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    if row.is_some() {
        return row;
    }
    let mut parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(ancestor) = parent {
        if let Some(edges) = within(&ancestor, loose) {
            row = Some(edges);
        }
        parent = ancestor.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    row
}

/// Whether a box draws one row: its controls and readable texts lie on one line, not one row
/// under another as a list or a stack of cards does.
fn single_row(ancestor: &ItemRc) -> bool {
    fn gather(item: &ItemRc, spans: &mut Vec<(f32, f32)>) {
        if !ItemRc::is_visible(item) {
            return;
        }
        let role = item.accessible_role();
        let text_item =
            item.downcast::<ComplexText>().is_some() || item.downcast::<SimpleText>().is_some();
        let carrier = item.is_accessible()
            && (matches!(
                role,
                AccessibleRole::Button
                    | AccessibleRole::Switch
                    | AccessibleRole::RadioButton
                    | AccessibleRole::Combobox
                    | AccessibleRole::Slider
                    | AccessibleRole::Tab
                    | AccessibleRole::TextInput
            ) || (role == AccessibleRole::Text && !text_item));
        if carrier {
            let edges = Edges::of(item);
            if edges.bottom > edges.top {
                spans.push((edges.top, edges.bottom));
            }
        }
        let mut next = item.first_child();
        while let Some(child) = next {
            next = child.next_sibling();
            gather(&child, spans);
        }
    }
    let mut spans = Vec::new();
    gather(ancestor, &mut spans);
    spans.sort_by(|one, other| one.0.total_cmp(&other.0));
    let mut rows = 0;
    let mut bottom = f32::NEG_INFINITY;
    for (top, low) in spans {
        if top + 0.5 >= bottom {
            rows += 1;
            if rows > 1 {
                return false;
            }
            bottom = low;
        } else {
            bottom = bottom.max(low);
        }
    }
    true
}

fn visible_items(window: &impl ComponentHandle) -> Vec<ItemRc> {
    /// `boxes` are the scrolling areas around `item`. Slint counts an item that only touches the
    /// edge of one as visible, though none of it is drawn.
    fn walk(item: ItemRc, boxes: &[Edges], items: &mut Vec<ItemRc>) {
        let edges = Edges::of(&item);
        let has_area = edges.right > edges.left && edges.bottom > edges.top;
        let mut inner = boxes.to_vec();
        if item.downcast::<Flickable>().is_some() {
            inner.push(edges);
        }
        let mut next = item.first_child();
        if !has_area || boxes.iter().all(|scroll_box| scroll_box.overlaps(edges)) {
            items.push(item);
        }
        while let Some(child) = next {
            next = child.next_sibling();
            walk(child, &inner, items);
        }
    }

    let window = WindowInner::from_pub(window.window());
    // What the next picture would do first: make the rows that came or went since the last one.
    window.ensure_tree_instantiated();
    let root = ItemRc::new_root(window.component());
    let mut items = Vec::new();
    walk(root, &[], &mut items);
    items.retain(ItemRc::is_visible);
    items
}
