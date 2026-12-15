use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{AppWindow, Event, Screen};
use slint::ComponentHandle;
use slint::platform::Key;

use crate::common::HeadlessWindow;
use crate::common::tree::{self, DrawnText, Edges, Node};

/// The window of one test, with everything it reported.
pub(crate) struct Opened {
    pub(crate) headless: Rc<HeadlessWindow>,
    pub(crate) window: AppWindow,
    events: Rc<RefCell<Vec<Event>>>,
}

impl Opened {
    pub(crate) fn new(screen: &Screen, (width, height): (u16, u16)) -> Self {
        let headless = HeadlessWindow::install();
        let window = AppWindow::new().expect("create the window");
        let events = Rc::new(RefCell::new(Vec::new()));
        window.on_event({
            let events = Rc::clone(&events);
            move |event| events.borrow_mut().push(event)
        });
        window.display(screen);
        window.show().expect("show the window");
        headless.resize(width, height);
        Self {
            headless,
            window,
            events,
        }
    }

    /// Shows `screen` and lets every animation end.
    pub(crate) fn display(&self, screen: &Screen) {
        self.window.display(screen);
        self.settle();
    }

    pub(crate) fn settle(&self) {
        self.headless.advance(Duration::from_secs(1));
    }

    /// What was reported since the last call.
    pub(crate) fn events(&self) -> Vec<Event> {
        self.events.take()
    }

    pub(crate) fn texts(&self) -> Vec<DrawnText> {
        tree::texts(&self.window)
    }

    pub(crate) fn words(&self) -> Vec<String> {
        self.texts().into_iter().map(|drawn| drawn.text).collect()
    }

    pub(crate) fn nodes(&self) -> Vec<Node> {
        tree::nodes(&self.window)
    }

    pub(crate) fn controls(&self) -> Vec<Node> {
        let mut nodes = self.nodes();
        nodes.retain(Node::is_control);
        nodes
    }

    pub(crate) fn control(&self, name: &str) -> Node {
        only(self.controls(), name, |node| &node.name)
    }

    /// The box to type in that a screen reader calls `name`.
    pub(crate) fn field(&self, name: &str) -> Node {
        let mut fields = self.nodes();
        fields.retain(|node| node.role == AccessibleRole::TextInput);
        only(fields, name, |node| &node.name)
    }

    /// The control the keyboard is on.
    pub(crate) fn focused(&self) -> Option<String> {
        tree::focused(&self.window).map(|node| node.name)
    }

    pub(crate) fn clear_focus(&self) {
        tree::clear_focus(&self.window);
    }

    /// Presses Tab until the keyboard is on this control.
    pub(crate) fn tab_to(&self, name: &str) {
        for _ in self.controls() {
            self.headless.press(Key::Tab);
            if self.focused().as_deref() == Some(name) {
                return;
            }
        }
        panic!("Tab never reaches {name}");
    }

    pub(crate) fn invoke(&self, name: &str) {
        tree::invoke(&self.window, name);
    }

    pub(crate) fn text(&self, text: &str) -> DrawnText {
        only(self.texts(), text, |drawn| &drawn.text)
    }

    /// Panics where a text is cut, or where a text or a control leaves the window or runs into
    /// another one.
    pub(crate) fn assert_tidy(&self, what: &str) {
        self.tidy(what, |edges| edges);
    }

    /// The same for a page whose boxes scroll up and down: the part of a text or a control that
    /// such a box cuts off is not there.
    pub(crate) fn assert_tidy_in_view(&self, what: &str) {
        let boxes = tree::scroll_boxes(&self.window);
        self.tidy(what, |edges| {
            boxes
                .iter()
                .filter(|scroll_box| {
                    let (centre, _) = edges.centre();
                    scroll_box.overlaps(edges)
                        && scroll_box.left <= centre
                        && centre <= scroll_box.right
                })
                .fold(edges, |edges, scroll_box| Edges {
                    top: edges.top.max(scroll_box.top),
                    bottom: edges.bottom.min(scroll_box.bottom),
                    ..edges
                })
        });
    }

    fn tidy(&self, what: &str, shown: impl Fn(Edges) -> Edges) {
        let window = self.window.window();
        let size = window.size().to_logical(window.scale_factor());
        let mut controls = self.controls();
        let mut texts = self.texts();
        for text in &texts {
            assert!(!text.is_cut, "{what}: cut: {text:?}");
        }
        for text in &mut texts {
            text.edges = shown(text.edges);
        }
        for control in &mut controls {
            control.edges = shown(control.edges);
        }

        let text_places = texts.iter().map(|text| (&text.text, text.edges));
        let control_places = controls.iter().map(|node| (&node.name, node.edges));
        for places in [
            text_places.collect::<Vec<(&String, Edges)>>(),
            control_places.collect(),
        ] {
            for (index, (name, edges)) in places.iter().enumerate() {
                assert!(
                    edges.left >= 0.0
                        && edges.top >= 0.0
                        && edges.right <= size.width
                        && edges.bottom <= size.height,
                    "{what}: outside the window: {name} at {edges:?}"
                );
                for (other_name, other) in &places[index + 1..] {
                    assert!(
                        !edges.overlaps(*other),
                        "{what}: {name} at {edges:?} runs into {other_name} at {other:?}"
                    );
                }
            }
        }
        for (text, control) in texts
            .iter()
            .flat_map(|text| controls.iter().map(move |control| (text, control)))
        {
            assert!(
                control.edges.contains(text.edges) || !control.edges.overlaps(text.edges),
                "{what}: {text:?} runs into {control:?}"
            );
        }
    }
}

fn only<T: std::fmt::Debug>(mut all: Vec<T>, wanted: &str, key: impl Fn(&T) -> &String) -> T {
    all.retain(|one| key(one) == wanted);
    assert_eq!(all.len(), 1, "not exactly one {wanted}: {all:?}");
    all.remove(0)
}
