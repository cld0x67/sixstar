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
    /// The window once it has opened: the stars rest in their corner and the page is drawn.
    pub(crate) fn new(screen: &Screen, size: (u16, u16)) -> Self {
        let opened = Self::opening(screen, size);
        // A click while the window opens only ends the opening. What stands over the page until
        // then is made when the window is first looked at, and goes when it is looked at again.
        opened.nodes();
        opened.headless.click((1.0, 1.0));
        opened.nodes();
        opened.settle();
        opened
    }

    /// The window at the beginning of its opening.
    pub(crate) fn opening(screen: &Screen, (width, height): (u16, u16)) -> Self {
        let headless = HeadlessWindow::install();
        let window = AppWindow::new().expect("create the window");
        let events = Rc::new(RefCell::new(Vec::new()));
        window.on_event({
            let events = Rc::clone(&events);
            move |event| events.borrow_mut().push(event)
        });
        window.display(screen);
        window.show().expect("show the window");
        // The clock of the opening waits for the first frame, whatever its size.
        headless.picture(1000, 680);
        headless.resize(width, height);
        for _ in 0..3 {
            headless.advance(Duration::ZERO);
        }
        Self {
            headless,
            window,
            events,
        }
    }

    /// Shows `screen` and lets every animation end. A page scrolls to what was asked for in the
    /// turn after the one that lays it out.
    pub(crate) fn display(&self, screen: &Screen) {
        self.window.display(screen);
        self.settle();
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

    /// The rows of the rail, top to bottom.
    pub(crate) fn places(&self) -> Vec<Node> {
        let mut nodes = self.nodes();
        nodes.retain(Node::is_place);
        nodes
    }

    /// The row of the rail that opens the place of this name.
    pub(crate) fn place(&self, name: &str) -> Node {
        only(self.places(), name, |node| &node.name)
    }

    /// Clicks the rail's row of this place.
    pub(crate) fn go_to(&self, name: &str) {
        self.headless.click(self.place(name).edges.centre());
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

    /// The control or the rail's row the keyboard is on, with where it stands.
    pub(crate) fn focused_node(&self) -> Option<Node> {
        tree::focused(&self.window)
    }

    /// The box of the tip while one shows.
    pub(crate) fn tip(&self) -> Option<Edges> {
        tree::tip(&self.window)
    }

    /// The six stars, as a screen reader finds them: one progress indicator.
    pub(crate) fn stars(&self) -> Node {
        let mut stars = self.nodes();
        stars.retain(|node| {
            node.role == AccessibleRole::ProgressIndicator && node.name == "Readiness"
        });
        assert_eq!(stars.len(), 1, "not exactly one row of stars: {stars:?}");
        stars.remove(0)
    }

    /// The starts of the game that Logs lists: the rows after the last part of Settings in its
    /// list, which is Logs itself, and not the two choices over the box under it.
    pub(crate) fn starts(&self) -> Vec<Node> {
        self.controls()
            .into_iter()
            .filter(|node| node.role == AccessibleRole::RadioButton)
            .skip_while(|node| node.name != "Logs")
            .skip(1)
            .filter(|node| node.name != "Show the log" && node.name != "Show the report")
            .collect()
    }

    /// Presses the rail's row of this place the way a screen reader does.
    pub(crate) fn invoke_place(&self, name: &str) {
        tree::invoke_place(&self.window, name);
    }

    pub(crate) fn clear_focus(&self) {
        tree::clear_focus(&self.window);
    }

    /// Whether the keyboard is on a row of the rail.
    pub(crate) fn focus_is_in_rail(&self) -> bool {
        tree::focused(&self.window).is_some_and(|node| node.is_place())
    }

    /// Presses Tab until the keyboard is on this control. The rail's rows come first and are
    /// passed: one of them has the name of Play's bar.
    pub(crate) fn tab_to(&self, name: &str) {
        self.tab_until(name, || {
            !self.focus_is_in_rail() && self.focused().as_deref() == Some(name)
        });
    }

    /// Presses Tab until the keyboard is on the rail's row of this place.
    pub(crate) fn tab_to_place(&self, name: &str) {
        self.tab_until(name, || {
            self.focus_is_in_rail() && self.focused().as_deref() == Some(name)
        });
    }

    /// Presses Tab until `is_there`, and panics once the keyboard comes to a control again: it has
    /// been all around then, or is caught. The controls in view do not tell how long that takes,
    /// because Tab also stops at those a box has scrolled out of view.
    fn tab_until(&self, wanted: &str, is_there: impl Fn() -> bool) {
        let mut passed = Vec::new();
        loop {
            self.headless.press(Key::Tab);
            if is_there() {
                return;
            }
            let stop = tree::focus_item(&self.window);
            assert!(!passed.contains(&stop), "Tab never reaches {wanted}");
            passed.push(stop);
        }
    }

    /// Presses Tab until the keyboard has left the rail, and names the control it is on then.
    pub(crate) fn tab_past_rail(&self) -> Option<String> {
        for _ in 0..=self.places().len() {
            self.headless.press(Key::Tab);
            if !self.focus_is_in_rail() {
                break;
            }
        }
        self.focused()
    }

    pub(crate) fn invoke(&self, name: &str) {
        tree::invoke(&self.window, name);
    }

    /// Presses the `index`th control of this name the way a screen reader does.
    pub(crate) fn invoke_nth(&self, name: &str, index: usize) {
        tree::invoke_nth(&self.window, name, index);
    }

    pub(crate) fn text(&self, text: &str) -> DrawnText {
        only(self.texts(), text, |drawn| &drawn.text)
    }

    /// The one text on the screen that holds these words: a test names the few that carry the fact.
    pub(crate) fn saying(&self, words: &str) -> DrawnText {
        let mut texts = self.texts();
        texts.retain(|drawn| drawn.text.contains(words));
        assert_eq!(texts.len(), 1, "not exactly one with {words}: {texts:?}");
        texts.remove(0)
    }

    /// Whether a screen reader finds a picture or a glyph of this name.
    pub(crate) fn has_glyph(&self, name: &str) -> bool {
        self.nodes()
            .iter()
            .any(|node| node.role == AccessibleRole::Image && node.name == name)
    }

    /// Panics where a text is cut, or where a text or a control leaves the window or runs into
    /// another one.
    pub(crate) fn assert_tidy(&self, what: &str) {
        let faults = self.tidy(what, |edges| edges, &|_| false);
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    }

    /// The same for a page whose boxes scroll up and down: the part of a text or a control that
    /// such a box cuts off is not there.
    pub(crate) fn assert_tidy_in_view(&self, what: &str) {
        self.assert_tidy_in_view_cutting(what, |_| false);
    }

    /// The same as `assert_tidy_in_view`, for a screen whose shortened path keeps the start of a
    /// field elided on purpose: `may_be_cut` names those texts, and every other stays whole.
    pub(crate) fn assert_tidy_in_view_cutting(
        &self,
        what: &str,
        may_be_cut: impl Fn(&DrawnText) -> bool,
    ) {
        let faults = self.untidy_in_view(what, &may_be_cut);
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    }

    /// What `assert_tidy_in_view` would stop at, all of it, for a walk over many screens.
    pub(crate) fn untidy(&self, what: &str) -> Vec<String> {
        self.untidy_in_view(what, &|_| false)
    }

    fn untidy_in_view(&self, what: &str, may_be_cut: &dyn Fn(&DrawnText) -> bool) -> Vec<String> {
        let boxes = tree::scroll_boxes(&self.window);
        let sideways = tree::sideways_boxes(&self.window);
        self.tidy(
            what,
            |edges| {
                // A row that scrolls sideways cuts off what stands past its ends.
                let edges = sideways
                    .iter()
                    .filter(|row| {
                        row.overlaps(edges)
                            && row.top - 0.1 <= edges.top
                            && edges.bottom <= row.bottom + 0.1
                    })
                    .fold(edges, |edges, row| Edges {
                        left: edges.left.max(row.left),
                        right: edges.right.min(row.right),
                        ..edges
                    });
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
            },
            may_be_cut,
        )
    }

    fn tidy(
        &self,
        what: &str,
        shown: impl Fn(Edges) -> Edges,
        may_be_cut: &dyn Fn(&DrawnText) -> bool,
    ) -> Vec<String> {
        let mut faults = Vec::new();
        let window = self.window.window();
        let size = window.size().to_logical(window.scale_factor());
        let mut controls = self.controls();
        controls.extend(self.places());
        let mut texts = self.texts();
        for text in &texts {
            if text.is_cut && !may_be_cut(text) {
                faults.push(format!("{what}: cut: {text:?}"));
            }
        }
        // A tip lies over the page for as long as it shows: it only has to stay in the window.
        if let Some(tip) = self.tip() {
            texts.pop();
            if tip.left < 0.0 || tip.top < 0.0 || tip.right > size.width || tip.bottom > size.height
            {
                faults.push(format!("{what}: the tip leaves the window: {tip:?}"));
            }
        }
        for text in &mut texts {
            text.edges = shown(text.edges);
        }
        for control in &mut controls {
            control.edges = shown(control.edges);
        }

        let text_places = text_places(&texts);
        let control_places: Vec<(&String, Edges)> = controls
            .iter()
            .map(|node| (&node.name, node.edges))
            .collect();
        for places in [text_places, control_places] {
            for (name, edges) in &places {
                if edges.left < 0.0
                    || edges.top < 0.0
                    || edges.right > size.width
                    || edges.bottom > size.height
                {
                    faults.push(format!("{what}: outside the window: {name} at {edges:?}"));
                }
            }
            faults.extend(running_into(what, &places));
        }
        let paths = tree::stroked_paths(&self.window);
        for (text, control) in texts
            .iter()
            .flat_map(|text| controls.iter().map(move |control| (text, control)))
        {
            // The undo button's pointer area is wider than the arrow it draws: the words reach
            // into its empty left edge by design (graphics.md: the row words end a small gap
            // before the arrow's visible left edge), so this button is checked by what it draws.
            let drawn = if control.name.starts_with("Put back ") {
                paths
                    .iter()
                    .copied()
                    .find(|path| control.edges.contains(*path))
                    .unwrap_or(control.edges)
            } else {
                control.edges
            };
            if !drawn.contains(text.edges) && drawn.overlaps(text.edges) {
                faults.push(format!("{what}: {text:?} runs into {control:?}"));
            }
        }
        faults
    }
}

fn only<T: std::fmt::Debug>(mut all: Vec<T>, wanted: &str, key: impl Fn(&T) -> &String) -> T {
    all.retain(|one| key(one) == wanted);
    assert_eq!(all.len(), 1, "not exactly one {wanted}: {all:?}");
    all.remove(0)
}

fn text_places(texts: &[DrawnText]) -> Vec<(&String, Edges)> {
    texts.iter().map(|text| (&text.text, text.edges)).collect()
}

/// Where two places overlap, named: two texts that run into each other, or two controls.
fn running_into(what: &str, places: &[(&String, Edges)]) -> Vec<String> {
    let mut faults = Vec::new();
    for (index, (name, edges)) in places.iter().enumerate() {
        for (other_name, other) in &places[index + 1..] {
            if edges.overlaps(*other) {
                faults.push(format!(
                    "{what}: {name} at {edges:?} runs into {other_name} at {other:?}"
                ));
            }
        }
    }
    faults
}

/// A tip drawn over page text is no overlap; two texts that run into each other still are.
#[cfg(target_os = "linux")]
#[test]
fn a_tip_over_a_text_passes_and_two_overlapping_texts_fail() {
    let opened = Opened::new(
        &crate::common::screens::logs_report(std::time::SystemTime::now()),
        (1000, 680),
    );
    opened.clear_focus();
    opened.tab_to("Save report");
    opened.settle();
    let report = opened.text("SixStar's report of a run.");
    let tip = opened.tip().expect("the tip of Save report");
    assert!(
        tip.overlaps(report.edges),
        "the tip {tip:?} covers no text of the page: {report:?}"
    );
    opened.assert_tidy_in_view("a tip over the page's text");

    let drawn = |text: &str, edges: Edges| DrawnText {
        text: text.to_owned(),
        color: [249, 249, 249],
        size: 13.0,
        letter_spacing: 0.0,
        edges,
        ink: edges,
        line: edges,
        is_cut: false,
        is_clipped: false,
    };
    let one = drawn(
        "one",
        Edges {
            left: 10.0,
            top: 10.0,
            right: 100.0,
            bottom: 30.0,
        },
    );
    let two = drawn(
        "two",
        Edges {
            left: 50.0,
            top: 20.0,
            right: 150.0,
            bottom: 40.0,
        },
    );
    let faults = running_into("probe", &text_places(&[one, two]));
    assert!(
        faults.iter().any(|fault| fault.contains("runs into")),
        "{faults:?}"
    );
}
