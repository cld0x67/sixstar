//! The guard of the hover pass: points at every control and glyph spot of every state at both
//! sizes, and reports what looks broken under the rules of `docs/research/v1/hover.md`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use i_slint_core::items::AccessibleRole;
use sixstar::engine::list::Overrides;
use sixstar::engine::preset::{Computer, graphics as preset_graphics};
use sixstar::engine::state::{Settings, history};
use sixstar::ui::{
    GraphicsForm, GraphicsSettings, Match, ModTyping, Origin, Screen, Section, Slot, SourceKind,
    VariableRow,
};
use slint::platform::Key;

use crate::common::Picture;
use crate::common::screens::{self, SIZES};
use crate::common::tree::{self, DrawnText, Edges, Node, Tip};
use crate::opened::Opened;
use crate::tour;

fn b(left: f32, top: f32, right: f32, bottom: f32) -> Edges {
    Edges {
        left,
        top,
        right,
        bottom,
    }
}
fn near(one: Edges, other: Edges, slack: f32) -> bool {
    (one.left - other.left).abs() <= slack
        && (one.top - other.top).abs() <= slack
        && (one.right - other.right).abs() <= slack
        && (one.bottom - other.bottom).abs() <= slack
}
fn around(one: Edges, other: Edges) -> Edges {
    b(
        one.left.min(other.left),
        one.top.min(other.top),
        one.right.max(other.right),
        one.bottom.max(other.bottom),
    )
}
fn centre_in(edges: Edges, point: (f32, f32)) -> bool {
    point.0 >= edges.left
        && point.0 <= edges.right
        && point.1 >= edges.top
        && point.1 <= edges.bottom
}
fn pixel_in(edges: Edges, x: usize, y: usize) -> bool {
    edges.left < x as f32 + 1.0
        && (x as f32) < edges.right
        && edges.top < y as f32 + 1.0
        && (y as f32) < edges.bottom
}
fn in_any(areas: &[Edges], x: usize, y: usize) -> bool {
    areas.iter().any(|edges| pixel_in(*edges, x, y))
}
fn thin(edges: Edges) -> bool {
    edges.right - edges.left <= 2.5 || edges.bottom - edges.top <= 2.5
}
fn show(edges: Edges) -> String {
    format!(
        "[{:.0}..{:.0}, {:.0}..{:.0}]",
        edges.left, edges.top, edges.right, edges.bottom
    )
}
fn gap(one: Edges, other: Edges) -> f32 {
    let across = (one.left - other.right)
        .max(other.left - one.right)
        .max(0.0);
    let down = (one.top - other.bottom)
        .max(other.top - one.bottom)
        .max(0.0);
    across.hypot(down)
}
/// Whether a drawn text is the middle-shortened form of `whole`, with its start and end kept.
fn shortened_from(text: &str, whole: &str) -> bool {
    let Some((head, tail)) = text.split_once('\u{2026}') else {
        return false;
    };
    !head.is_empty()
        && !tail.is_empty()
        && text != whole
        && whole.len() > head.len() + tail.len()
        && whole.contains(head)
        && whole.ends_with(tail)
}
/// What moves by itself, left out of rules 1, 4 and 6.
#[derive(Default, Clone)]
struct Moving {
    regions: Vec<Edges>,
}
impl Moving {
    fn covers(&self, x: usize, y: usize) -> bool {
        in_any(&self.regions, x, y)
    }
    fn add(&mut self, region: Edges) {
        if self.regions.iter().all(|known| !near(*known, region, 0.5)) {
            self.regions.push(region);
        }
    }
}
/// The box of the Stop button, whose bar counts how long the game has run.
fn stop_box(page: &Page) -> Option<Edges> {
    page.controls
        .iter()
        .find(|node| node.role == AccessibleRole::Button && node.name == "Stop")
        .map(|node| node.edges)
}
/// A running time as Play's bar counts it: "4:07" or "1:02:14".
fn running_time(text: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let under_sixty = |part: &str| {
        part.len() == 2
            && part.bytes().all(|byte| byte.is_ascii_digit())
            && part.parse::<u8>().is_ok_and(|value| value < 60)
    };
    match text.split(':').collect::<Vec<_>>().as_slice() {
        [minutes, seconds] => {
            minutes.len() <= 2
                && digits(minutes)
                && minutes.parse::<u8>().is_ok_and(|value| value < 60)
                && under_sixty(seconds)
        }
        [hours, minutes, seconds] => digits(hours) && under_sixty(minutes) && under_sixty(seconds),
        _ => false,
    }
}
/// The box of the running time a drawing holds inside the Stop button: what moves by itself,
/// known from what the window draws and not from a wait.
fn time_box(texts: &[DrawnText], stop: Option<Edges>) -> Option<Edges> {
    let stop = stop?;
    texts
        .iter()
        .find(|text| centre_in(stop, text.ink.centre()) && running_time(&text.text))
        .map(|text| text.edges)
}

#[derive(Default)]
struct Marks {
    words: Vec<(String, Edges)>,
    spots: Vec<(String, Edges)>,
    controls: Vec<(String, Edges)>,
    paths: Vec<Edges>,
    bars: Vec<Edges>,
}
struct Page {
    width: f32,
    height: f32,
    progress: Vec<Edges>,
    controls: Vec<Node>,
    spots: Vec<Node>,
    texts: Vec<DrawnText>,
    paths: Vec<Edges>,
    painted: Vec<Edges>,
    scroll: Vec<Edges>,
    sideways: Vec<Edges>,
    marks: Marks,
}
fn clipped_edges(edges: Edges, scroll: &[Edges], sideways: &[Edges]) -> Edges {
    let (cx, _) = edges.centre();
    let edges = sideways
        .iter()
        .filter(|r| r.overlaps(edges) && r.top - 0.1 <= edges.top && edges.bottom <= r.bottom + 0.1)
        .fold(edges, |e, r| {
            b(e.left.max(r.left), e.top, e.right.min(r.right), e.bottom)
        });
    scroll
        .iter()
        .filter(|s| s.overlaps(edges) && s.left <= cx && cx <= s.right)
        .fold(edges, |e, s| {
            b(e.left, e.top.max(s.top), e.right, e.bottom.min(s.bottom))
        })
}
fn area_of(edges: Edges) -> f32 {
    (edges.right - edges.left).max(0.0) * (edges.bottom - edges.top).max(0.0)
}
fn overlap_area(one: Edges, other: Edges) -> f32 {
    let width = (one.right.min(other.right) - one.left.max(other.left)).max(0.0);
    let height = (one.bottom.min(other.bottom) - one.top.max(other.top)).max(0.0);
    width * height
}
fn read_page(opened: &Opened, width: u16, height: u16) -> Page {
    let nodes = opened.nodes();
    let controls: Vec<Node> = nodes
        .iter()
        .filter(|n| pressable(n.role))
        .cloned()
        .collect();
    let spots: Vec<Node> = nodes
        .iter()
        .filter(|n| spot(n.role, n.text_item))
        .filter(|n| !matches!(n.description.as_str(), "Log" | "Report"))
        .cloned()
        .collect();
    let progress = nodes
        .iter()
        .filter(|n| n.role == AccessibleRole::ProgressIndicator)
        .map(|n| n.edges)
        .collect();
    let texts = opened.texts();
    let all_paths = tree::stroked_paths(&opened.window);
    let painted = tree::painted(&opened.window);
    let parts = tree::painted_parts(&opened.window);
    let scroll = tree::scroll_boxes(&opened.window);
    let sideways = tree::sideways_boxes(&opened.window);
    let clip = |e: Edges| {
        let c = clipped_edges(e, &scroll, &sideways);
        (c.right > c.left && c.bottom > c.top).then_some(c)
    };
    let words: Vec<(String, Edges)> = texts
        .iter()
        .filter_map(|t| clip(t.ink).map(|e| (t.text.clone(), e)))
        .collect();
    let paths: Vec<Edges> = all_paths.iter().filter_map(|p| clip(*p)).collect();
    // What a glyph spot draws: a badge or swatch of its own, never the empty box of a row it
    // spans.
    let mut drawn_spots: Vec<(String, Edges)> = Vec::new();
    for n in &spots {
        for part in parts.iter().filter(|p| near(p.owner, n.edges, 0.5)) {
            let Some(shape) = clip(part.edges) else {
                continue;
            };
            if drawn_spots
                .iter()
                .any(|(_, known)| near(*known, shape, 0.5))
            {
                continue;
            }
            drawn_spots.push((n.name.clone(), shape));
        }
    }
    // What a control draws of its own: a button's ground, a switch's or a slider's drawing. The
    // empty ground of a row, card or title that is a control does not count.
    let mut drawn_controls: Vec<(String, Edges)> = Vec::new();
    for n in &controls {
        let e = n.edges;
        let box_area = area_of(e);
        if box_area <= 0.0 {
            continue;
        }
        let allow_thin = n.role == AccessibleRole::Slider;
        for part in parts.iter().filter(|p| near(p.owner, e, 0.5)) {
            let Some(shape) = clip(part.edges) else {
                continue;
            };
            if thin(shape) && !allow_thin {
                continue;
            }
            let (wide, high) = (e.right - e.left, e.bottom - e.top);
            let (sw, sh) = (shape.right - shape.left, shape.bottom - shape.top);
            if sw > 4.0 * wide || sh > 2.0 * high || sw * sh > 4.0 * box_area {
                continue;
            }
            let drawn = match n.role {
                AccessibleRole::Button
                | AccessibleRole::TextInput
                | AccessibleRole::Tab
                | AccessibleRole::Combobox => {
                    !thin(shape) && overlap_area(shape, e) >= 0.5 * box_area
                }
                AccessibleRole::Switch | AccessibleRole::Slider => true,
                _ => false,
            };
            if !drawn
                || drawn_controls
                    .iter()
                    .any(|(_, known)| near(*known, shape, 0.5))
            {
                continue;
            }
            drawn_controls.push((n.name.clone(), shape));
        }
    }
    let mut bars: Vec<Edges> = painted
        .iter()
        .filter_map(|s| clip(*s))
        .filter(|s| {
            !thin(*s)
                && !words.iter().any(|(_, ink)| ink.overlaps(*s))
                && !paths.iter().any(|p| p.overlaps(*s))
        })
        .collect();
    for part in &parts {
        if part.role == AccessibleRole::ProgressIndicator
            && let Some(shape) = clip(part.edges)
            && bars.iter().all(|known| !near(*known, shape, 0.5))
        {
            bars.push(shape);
        }
    }
    bars.retain(|s| {
        drawn_controls.iter().all(|(_, d)| !near(*s, *d, 0.5))
            && drawn_spots.iter().all(|(_, d)| !near(*s, *d, 0.5))
    });
    let marks = Marks {
        words,
        spots: drawn_spots,
        controls: drawn_controls,
        paths: paths.clone(),
        bars,
    };
    Page {
        width: f32::from(width),
        height: f32::from(height),
        progress,
        controls,
        spots,
        texts,
        paths,
        painted,
        scroll,
        sideways,
        marks,
    }
}
fn pressable(role: AccessibleRole) -> bool {
    matches!(
        role,
        AccessibleRole::Button
            | AccessibleRole::Switch
            | AccessibleRole::RadioButton
            | AccessibleRole::Combobox
            | AccessibleRole::Slider
            | AccessibleRole::Tab
            | AccessibleRole::TextInput
    )
}
fn spot(role: AccessibleRole, text_item: bool) -> bool {
    role == AccessibleRole::Image || (role == AccessibleRole::Text && !text_item)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Free,
    RightEnd,
    CutText,
    /// A slot of Play: its tip, and the tip of a glyph in it, stand under the slot, over whatever
    /// stands there.
    Slot,
    /// A row of Play's open list of builds: its tip, and the tip of a shield in it, stand under
    /// the row, over whatever stands there.
    ListRow,
    Tiles,
    Cross,
    Segment,
}

#[derive(Clone)]
struct Target {
    name: String,
    role: AccessibleRole,
    edges: Edges,
    raw: Edges,
    row: Option<Edges>,
    surface: Vec<Edges>,
    anchor: Edges,
    enabled: bool,
    chosen: bool,
    description: String,
    cut_texts: Vec<String>,
    kind: Kind,
    pressable: bool,
}
fn target_of(page: &Page, node: &Node, focused: Option<&str>) -> Target {
    let raw = node.edges;
    let area = |s: Edges| (s.right - s.left) * (s.bottom - s.top);
    let edges = if node.role == AccessibleRole::TextInput {
        page.painted
            .iter()
            .copied()
            .filter(|s| {
                s.contains(raw)
                    && !near(*s, raw, 0.5)
                    && s.bottom - s.top <= raw.bottom - raw.top + 2.0
            })
            .min_by(|one, other| area(*one).total_cmp(&area(*other)))
            .unwrap_or(raw)
    } else {
        raw
    };
    let mut surface = vec![edges];
    if pressable(node.role) {
        let (wide, high) = (edges.right - edges.left, edges.bottom - edges.top);
        for s in &page.painted {
            if thin(*s)
                || near(*s, edges, 0.5)
                || !s.overlaps(edges)
                || s.right - s.left > 4.0 * wide
                || s.bottom - s.top > 2.0 * high
                || area(*s) > 4.0 * wide * high
            {
                continue;
            }
            if surface.iter().all(|known| !near(*known, *s, 0.5)) {
                surface.push(*s);
            }
        }
    } else {
        let height_limit = (edges.bottom - edges.top).mul_add(5.0, 24.0);
        let container = page
            .painted
            .iter()
            .copied()
            .filter(|s| {
                !thin(*s)
                    && !near(*s, edges, 0.5)
                    && s.contains(edges)
                    && s.bottom - s.top <= height_limit
                    && area(*s) <= 0.5 * page.width * page.height
            })
            .min_by(|one, other| area(*one).total_cmp(&area(*other)));
        if let Some(s) = container {
            surface.push(s);
        }
    }
    let anchor = surface.iter().copied().fold(edges, around);
    let anchor = node.row.map_or(anchor, |row| around(anchor, row));
    let chosen = match node.role {
        AccessibleRole::RadioButton => node.checked == Some(true),
        AccessibleRole::Tab => node.selected == Some(true),
        AccessibleRole::TextInput => focused == Some(node.name.as_str()),
        _ => false,
    };
    let cut_texts = page
        .texts
        .iter()
        .filter(|t| !t.is_clipped && centre_in(edges, t.ink.centre()))
        .filter_map(|t| {
            if t.is_cut {
                return Some(t.text.clone());
            }
            if shortened_from(&t.text, &node.name) {
                Some(node.name.clone())
            } else if shortened_from(&t.text, &node.description) {
                Some(node.description.clone())
            } else {
                None
            }
        })
        .collect();
    Target {
        name: node.name.clone(),
        role: node.role,
        edges,
        raw,
        row: node.row,
        surface,
        anchor,
        enabled: node.enabled,
        chosen,
        description: node.description.clone(),
        cut_texts,
        kind: Kind::Free,
        pressable: pressable(node.role),
    }
}
fn classify(target: &Target, page: &Page, controls: &[Target], sheet: bool) -> Kind {
    let area = |e: Edges| (e.right - e.left) * (e.bottom - e.top);
    if target.pressable {
        let wide = target.edges.right - target.edges.left;
        let high = target.edges.bottom - target.edges.top;
        if matches!(target.name.as_str(), "Cancel" | "Stop") && wide <= 72.0 {
            return Kind::Cross;
        }
        // A slot of Play holds one of its state glyphs.
        if target.role == AccessibleRole::Button
            && page.spots.iter().any(|n| {
                n.role == AccessibleRole::Image
                    && target.edges.contains(n.edges)
                    && matches!(
                        n.name.as_str(),
                        "Found automatically." | "Found" | "Problem"
                    )
            })
        {
            return Kind::Slot;
        }
        if target.role == AccessibleRole::Switch
            && (50.0..=160.0).contains(&wide)
            && (40.0..=90.0).contains(&high)
        {
            return Kind::Tiles;
        }
        if target.role == AccessibleRole::RadioButton && wide <= 26.0 && high <= 28.0 {
            return Kind::Free;
        }
        if sheet && target.role == AccessibleRole::RadioButton && wide > 180.0 {
            return Kind::ListRow;
        }
        if !target.cut_texts.is_empty() {
            return Kind::CutText;
        }
        let row_control = matches!(
            target.role,
            AccessibleRole::Combobox | AccessibleRole::Slider | AccessibleRole::Switch
        );
        return if row_control || wide > 180.0 {
            Kind::Free
        } else {
            Kind::RightEnd
        };
    }
    if target.role == AccessibleRole::Image
        && target.edges.bottom - target.edges.top <= 20.0
        && target.edges.right - target.edges.left <= 130.0
        && page
            .spots
            .iter()
            .any(|n| n.role == AccessibleRole::Image && segment_neighbour(target.edges, n.edges))
    {
        return Kind::Segment;
    }
    if let Some(control) = controls
        .iter()
        .filter(|c| {
            c.edges.contains(target.edges)
                && centre_in(c.edges, target.edges.centre())
                && area(c.edges) > area(target.edges)
        })
        .min_by(|one, other| area(one.edges).total_cmp(&area(other.edges)))
    {
        if !control.cut_texts.is_empty() {
            return Kind::CutText;
        }
        return control.kind;
    }
    if !target.cut_texts.is_empty() {
        Kind::CutText
    } else {
        Kind::Free
    }
}
fn in_view(page: &Page, edges: Edges) -> bool {
    if edges.left < 0.0 || edges.top < 0.0 || edges.right > page.width || edges.bottom > page.height
    {
        return false;
    }
    near(
        clipped_edges(edges, &page.scroll, &page.sideways),
        edges,
        0.6,
    )
}

#[derive(Clone, Copy)]
enum Expect {
    Change,
    Free,
    Still,
}
struct Part {
    name: &'static str,
    expect: Expect,
}
struct PointSpec {
    label: String,
    at: (f32, f32),
    part: usize,
}
fn points_of(page: &Page, target: &Target, controls: &[Target]) -> (Vec<Part>, Vec<PointSpec>) {
    let mut parts = Vec::new();
    let count = if target.pressable && target.role == AccessibleRole::Combobox {
        parts.extend([
            Part {
                name: "left arrow",
                expect: Expect::Free,
            },
            Part {
                name: "middle",
                expect: Expect::Still,
            },
            Part {
                name: "right arrow",
                expect: Expect::Free,
            },
        ]);
        3
    } else if target.pressable && target.role == AccessibleRole::Slider {
        parts.extend([
            Part {
                name: "track",
                expect: Expect::Change,
            },
            Part {
                name: "value",
                expect: Expect::Still,
            },
        ]);
        2
    } else {
        let expect = if target.pressable {
            Expect::Change
        } else {
            Expect::Free
        };
        parts.push(Part {
            name: "control",
            expect,
        });
        1
    };
    let e = target.edges;
    let area = |e: Edges| (e.right - e.left) * (e.bottom - e.top);
    let dx = 3.0_f32.min((e.right - e.left) / 2.0 - 0.5).max(0.5);
    let dy = 3.0_f32.min((e.bottom - e.top) / 2.0 - 0.5).max(0.5);
    let mut candidates: Vec<(String, (f32, f32))> = vec![
        ("centre".to_owned(), e.centre()),
        ("top left".to_owned(), (e.left + dx, e.top + dy)),
        ("top right".to_owned(), (e.right - dx, e.top + dy)),
        ("bottom left".to_owned(), (e.left + dx, e.bottom - dy)),
        ("bottom right".to_owned(), (e.right - dx, e.bottom - dy)),
    ];
    let mut glyphs = 0;
    for path in &page.paths {
        if centre_in(e, path.centre()) {
            glyphs += 1;
            candidates.push((format!("glyph {glyphs}"), path.centre()));
        }
    }
    for node in &page.spots {
        if e.contains(node.edges) && !near(node.edges, e, 0.5) && area(node.edges) < area(e) {
            candidates.push(("glyph spot".to_owned(), node.edges.centre()));
        }
    }
    let mut points: Vec<PointSpec> = Vec::new();
    for (label, at) in candidates {
        let nested = target.pressable
            && controls.iter().any(|o| {
                let same = o.name == target.name && near(o.raw, target.raw, 0.5);
                !same
                    && e.contains(o.raw)
                    && centre_in(o.raw, at)
                    && (area(o.edges) < area(e) || o.role == AccessibleRole::TextInput)
            });
        let over_spot = !target.pressable
            && page.spots.iter().any(|n| {
                !near(n.edges, e, 0.5)
                    && e.contains(n.edges)
                    && centre_in(n.edges, at)
                    && area(n.edges) < area(e)
            });
        let duplicate = points
            .iter()
            .any(|p: &PointSpec| (p.at.0 - at.0).abs() < 2.0 && (p.at.1 - at.1).abs() < 2.0);
        if nested || over_spot || duplicate {
            continue;
        }
        let share = (at.0 - e.left) / (e.right - e.left).max(1.0);
        let part = if count == 1 {
            0
        } else if count == 2 {
            usize::from(share >= 0.75)
        } else if share < 0.25 {
            0
        } else if share > 0.75 {
            2
        } else {
            1
        };
        points.push(PointSpec { label, at, part });
    }
    (parts, points)
}
fn spot_at(
    spots: &[Target],
    target: &Target,
    at: (f32, f32),
    self_spot: Option<usize>,
) -> Option<usize> {
    if self_spot.is_some() || !target.pressable {
        return self_spot;
    }
    let area = |e: Edges| (e.right - e.left) * (e.bottom - e.top);
    spots
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            target.edges.contains(s.edges)
                && centre_in(s.edges, at)
                && area(s.edges) < area(target.edges)
        })
        .min_by(|one, other| area(one.1.edges).total_cmp(&area(other.1.edges)))
        .map(|(index, _)| index)
}
/// One of a row of download segments: an image as high as the one beside it, as wide, and
/// touching it. A preset's star and pencil stand apart and are no segment.
fn segment_neighbour(edges: Edges, other: Edges) -> bool {
    (other.top - edges.top).abs() <= 1.0
        && (other.bottom - edges.bottom).abs() <= 1.0
        && ((other.right - other.left) - (edges.right - edges.left)).abs() <= 1.0
        && !near(other, edges, 0.5)
        && ((other.left - edges.right).abs() <= 1.0
            || (edges.left - other.right).abs() <= 1.0
            || other.overlaps(edges))
}
fn segment_line(page: &Page, target: &Target) -> Edges {
    let width = target.edges.right - target.edges.left;
    let (left, right) = page
        .spots
        .iter()
        .filter(|n| {
            n.role == AccessibleRole::Image
                && (n.edges.top - target.edges.top).abs() <= 1.0
                && (n.edges.bottom - target.edges.bottom).abs() <= 1.0
                && ((n.edges.right - n.edges.left) - width).abs() <= 1.0
        })
        .fold(
            (target.edges.left, target.edges.right),
            |(left, right), n| (left.min(n.edges.left), right.max(n.edges.right)),
        );
    b(
        left,
        target.edges.bottom,
        right,
        (target.edges.bottom + 74.0).min(page.height),
    )
}
fn leaked(
    rest: &Picture,
    other: &Picture,
    moving: &Moving,
    skip: impl Fn(usize, usize) -> bool,
) -> Option<(usize, Edges)> {
    let (mut count, mut bounds) = (0usize, None::<Edges>);
    for y in 0..rest.height.min(other.height) {
        if rest.same_row(other, y) {
            continue;
        }
        for x in 0..rest.width.min(other.width) {
            if rest.pixel(x, y) == other.pixel(x, y) || moving.covers(x, y) || skip(x, y) {
                continue;
            }
            count += 1;
            let pixel = b(x as f32, y as f32, x as f32 + 1.0, y as f32 + 1.0);
            bounds = Some(bounds.map_or(pixel, |known| around(known, pixel)));
        }
    }
    bounds.map(|bounds| (count, bounds))
}
fn rule1_outside(
    rest: &Picture,
    hover: &Picture,
    surface: &[Edges],
    tip: &[Edges],
    extra: &[Edges],
    moving: &Moving,
) -> Vec<String> {
    let skip =
        |x: usize, y: usize| in_any(surface, x, y) || in_any(tip, x, y) || in_any(extra, x, y);
    leaked(rest, hover, moving, skip).map_or_else(Vec::new, |(count, bounds)| {
        vec![format!(
            "pixels changed outside the surface: {count} px in {}",
            show(bounds)
        )]
    })
}
fn rule2_tip(
    marks: &Marks,
    own: &[Edges],
    tip: Option<&Tip>,
    width: f32,
    height: f32,
) -> Vec<String> {
    let Some(tip) = tip else {
        return Vec::new();
    };
    let mut faults = Vec::new();
    if tip.edges.left < 0.0
        || tip.edges.top < 0.0
        || tip.edges.right > width
        || tip.edges.bottom > height
    {
        faults.push(format!("tip leaves the window: {}", show(tip.edges)));
    }
    let mine = |s: Edges| own.iter().any(|o| o.overlaps(s));
    let cover = |label: &str, shape: Edges| -> Option<String> {
        (mine(shape) && tip.edges.overlaps(shape))
            .then(|| format!("tip covers its own {label} at {}", show(shape)))
    };
    for (text, ink) in &marks.words {
        if let Some(fault) = cover(&format!("words {text:?}"), *ink) {
            faults.push(fault);
        }
    }
    for path in &marks.paths {
        if let Some(fault) = cover("glyph", *path) {
            faults.push(fault);
        }
    }
    for (name, shape) in &marks.spots {
        if let Some(fault) = cover(&format!("glyph spot {name:?}"), *shape) {
            faults.push(fault);
        }
    }
    for shape in &marks.bars {
        if let Some(fault) = cover("drawn part", *shape) {
            faults.push(fault);
        }
    }
    faults
}
fn rule3_drawn(
    rest_texts: &[DrawnText],
    hover_texts: &[DrawnText],
    rest_paths: &[Edges],
    hover_paths: &[Edges],
    surface: &[Edges],
    tip: &[Edges],
    moving: &Moving,
) -> Vec<String> {
    let shown = |s: Edges| surface.iter().any(|o| o.overlaps(s));
    let in_tip = |s: Edges| tip.iter().any(|o| o.overlaps(s));
    let still = |s: Edges| {
        let (x, y) = s.centre();
        !moving.covers(x.max(0.0) as usize, y.max(0.0) as usize)
    };
    let mut faults = Vec::new();
    for text in rest_texts.iter().filter(|t| {
        !t.is_cut && !t.is_clipped && !t.text.is_empty() && shown(t.ink) && still(t.ink)
    }) {
        let wanted = unmarked(&text.text);
        let same = hover_texts
            .iter()
            .find(|o| unmarked(&o.text) == wanted && near(o.edges, text.edges, 6.0));
        if let Some(other) = same {
            if other.is_cut {
                faults.push(format!("words {:?} cut under the pointer", text.text));
            }
            continue;
        }
        if let Some(other) = hover_texts
            .iter()
            .find(|o| unmarked(&o.text) == wanted && shown(o.edges))
        {
            if other.is_cut {
                faults.push(format!("words {:?} cut under the pointer", text.text));
            }
            continue;
        }
        let over = hover_texts
            .iter()
            .find(|o| !in_tip(o.ink) && o.ink.overlaps(text.ink));
        let what = if let Some(o) = over {
            format!("under words {:?}", o.text)
        } else if hover_paths.iter().any(|p| p.overlaps(text.ink)) {
            "under a glyph".to_owned()
        } else {
            "gone under the pointer".to_owned()
        };
        faults.push(format!("words {:?} {what}", text.text));
    }
    for path in rest_paths.iter().filter(|p| shown(**p) && still(**p)) {
        if hover_paths.iter().any(|o| near(*o, *path, 6.0)) {
            continue;
        }
        let over = hover_texts
            .iter()
            .find(|o| !in_tip(o.ink) && o.ink.overlaps(*path));
        let what = if let Some(o) = hover_paths.iter().find(|o| o.overlaps(*path)) {
            format!("now at {}", show(*o))
        } else if let Some(o) = over {
            format!("under words {:?}", o.text)
        } else {
            "gone under the pointer".to_owned()
        };
        faults.push(format!("glyph at {} {what}", show(*path)));
    }
    faults
}
struct Answer<'a> {
    point: &'a str,
    picture: &'a Picture,
    tip_box: Option<Edges>,
    tip_words: Option<&'a str>,
    spot: Option<usize>,
    part: usize,
}
fn scans(
    one: &Picture,
    two: &Picture,
    tip_one: Option<Edges>,
    tip_two: Option<Edges>,
    moving: &Moving,
    surface: &[Edges],
) -> bool {
    let (width, height) = (one.width.min(two.width), one.height.min(two.height));
    for shape in surface {
        let x0 = shape.left.floor().max(0.0) as usize;
        let x1 = (shape.right.ceil().max(0.0) as usize).min(width);
        let y0 = shape.top.floor().max(0.0) as usize;
        let y1 = (shape.bottom.ceil().max(0.0) as usize).min(height);
        for y in y0..y1 {
            if one.same_span(two, y, x0, x1) {
                continue;
            }
            for x in x0..x1 {
                if one.pixel(x, y) == two.pixel(x, y) || moving.covers(x, y) {
                    continue;
                }
                if tip_one.is_some_and(|t| pixel_in(t, x, y))
                    || tip_two.is_some_and(|t| pixel_in(t, x, y))
                {
                    continue;
                }
                return true;
            }
        }
    }
    false
}
fn has_still(surface: &[Edges], moving: &Moving) -> bool {
    surface.iter().any(|shape| {
        let x0 = shape.left.floor().max(0.0) as usize;
        let x1 = shape.right.ceil().max(0.0) as usize;
        let y0 = shape.top.floor().max(0.0) as usize;
        let y1 = shape.bottom.ceil().max(0.0) as usize;
        (y0..y1).any(|y| (x0..x1).any(|x| !moving.covers(x, y)))
    })
}
fn rule4_answer(
    rest: &Picture,
    answers: &[Answer<'_>],
    parts: &[Part],
    surface: &[Edges],
    moving: &Moving,
    enabled: bool,
    chosen: bool,
) -> Vec<String> {
    if !enabled || chosen {
        return Vec::new();
    }
    let still = has_still(surface, moving);
    let mut faults = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let members: Vec<&Answer<'_>> = answers.iter().filter(|a| a.part == index).collect();
        for (at, answer) in members.iter().enumerate() {
            let changed = scans(rest, answer.picture, None, answer.tip_box, moving, surface);
            if matches!(part.expect, Expect::Change) && !changed && still {
                faults.push(format!(
                    "does not change in its {} at {}",
                    part.name, answer.point
                ));
            }
            if matches!(part.expect, Expect::Still) && changed {
                faults.push(format!("its dead {} lights at {}", part.name, answer.point));
            }
            let first = members[0];
            if at > 0
                && scans(
                    first.picture,
                    answer.picture,
                    first.tip_box,
                    answer.tip_box,
                    moving,
                    surface,
                )
            {
                faults.push(format!(
                    "answers differently: {} and {} differ in its {}",
                    first.point, answer.point, part.name
                ));
            }
        }
    }
    let mut keys: Vec<Option<usize>> = Vec::new();
    for answer in answers {
        if !keys.contains(&answer.spot) {
            keys.push(answer.spot);
        }
    }
    for key in keys {
        let members: Vec<&Answer<'_>> = answers.iter().filter(|a| a.spot == key).collect();
        if let Some(first) = members.first() {
            for other in members.iter().skip(1) {
                let same_box = match (first.tip_box, other.tip_box) {
                    (Some(one), Some(two)) => near(one, two, 1.5),
                    (None, None) => true,
                    _ => false,
                };
                let words_differ = match (first.tip_words, other.tip_words) {
                    (Some(one), Some(two)) => unmarked(one) != unmarked(two),
                    (None, None) => false,
                    _ => true,
                };
                if words_differ || !same_box {
                    faults.push(format!(
                        "answers differently: the tip at {} is {:?}, at {} is {:?}",
                        first.point, first.tip_words, other.point, other.tip_words
                    ));
                }
            }
        }
    }
    faults
}
/// The words of a text without the marks that break or hold a line, with its no-break spaces and
/// line breaks read as spaces.
fn unmarked(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{200b}' | '\u{2060}'))
        .map(|c| {
            if matches!(c, '\u{a0}' | '\n' | '\r') {
                ' '
            } else {
                c
            }
        })
        .collect()
}
fn bare(text: &str) -> String {
    unmarked(text)
        .trim()
        .trim_end_matches('.')
        .trim()
        .to_owned()
}
fn tip_words(target: &Target) -> &str {
    if target.description.is_empty() {
        &target.name
    } else {
        &target.description
    }
}
fn rule5_words(
    attended: &Target,
    tip: Option<&Tip>,
    at: (f32, f32),
    controls: &[Target],
    spots: &[Target],
) -> Vec<String> {
    let Some(tip) = tip else {
        return if attended.cut_texts.is_empty() {
            Vec::new()
        } else {
            vec![format!("cut text {:?} has no tip", attended.cut_texts[0])]
        };
    };
    if attended.kind == Kind::Segment {
        return vec![format!("a download segment has no tip: {:?}", tip.words)];
    }
    if !attended.cut_texts.is_empty() {
        let whole = bare(&tip.words);
        let description = bare(&attended.description);
        let covers = |cut: &str| whole.contains(&bare(cut));
        if !description.is_empty()
            && attended
                .cut_texts
                .iter()
                .all(|cut| description.contains(&bare(cut.as_str())))
        {
            return if whole == description {
                Vec::new()
            } else {
                vec![format!(
                    "tip shows {:?} where its whole words are {:?}",
                    tip.words, attended.description
                )]
            };
        }
        return attended
            .cut_texts
            .iter()
            .filter(|cut| !cut.is_empty() && !covers(cut.as_str()))
            .map(|cut| format!("tip lacks the whole words {cut:?}: shows {:?}", tip.words))
            .collect();
    }
    let words = bare(&tip.words);
    // A control's description may go on after its tip's sentence with what a glyph beside it says.
    let owns = |t: &Target| {
        let whole = bare(tip_words(t));
        whole == words || (!words.is_empty() && whole.starts_with(&format!("{words}. ")))
    };
    let spot = !attended.pressable;
    let rows_ok = spot && attended.description.is_empty() && attended.cut_texts.is_empty();
    // A row's own tip stands over its buttons too, where these have no words of their own.
    let row_tip = attended.pressable
        && attended.description.is_empty()
        && attended.cut_texts.is_empty()
        && attended.row.is_some_and(|row| centre_in(row, at));
    let belongs = owns(attended)
        || row_tip
        || controls.iter().chain(spots).any(|t| {
            owns(t)
                && (centre_in(t.edges, at)
                    || (spot && t.edges.contains(attended.edges))
                    || (rows_ok && t.row.is_some_and(|r| centre_in(r, at))))
        });
    if belongs {
        return Vec::new();
    }
    vec![format!(
        "tip shows {:?} where its control's words are {:?}",
        tip.words,
        tip_words(attended)
    )]
}
fn rule6_left(rest: &Picture, after: &Picture, moving: &Moving) -> Vec<String> {
    leaked(rest, after, moving, |_, _| false).map_or_else(Vec::new, |(count, bounds)| {
        vec![format!(
            "after the pointer left the window differs: {count} px in {}",
            show(bounds)
        )]
    })
}
fn rule7_place(
    marks: &Marks,
    controls: &[Target],
    target: &Target,
    tip: Option<&Tip>,
) -> Vec<String> {
    let Some(tip) = tip else {
        return Vec::new();
    };
    let mut faults = Vec::new();
    let beside_left = tip.edges.top < target.edges.bottom
        && target.edges.top < tip.edges.bottom
        && tip.edges.right <= target.edges.left + 1.0;
    let above = tip.edges.bottom <= target.edges.top + 1.0;
    // Where "Where a tip stands" asks for a free place: a cut text, a slot, a row of a list and
    // Play's tiles do not, since the first three cover what stands there and a tile's tip takes
    // the heading GRAPHICS's own place. A button at the right end's tip answers when it stands
    // left of it or above it, as the table puts it.
    let free = match target.kind {
        Kind::CutText | Kind::Slot | Kind::Segment | Kind::Tiles | Kind::ListRow => false,
        Kind::RightEnd => beside_left || above,
        _ => true,
    };
    // On a row of a list or of a cut text, where the tip may cover words, it covers a word whole
    // or none of it: a word of a row as high as the tip's own, as the rows of a list are.
    if matches!(target.kind, Kind::CutText | Kind::ListRow) {
        let own = target.edges.bottom - target.edges.top;
        for (text, ink) in &marks.words {
            if !tip.edges.overlaps(*ink) || tip.edges.contains(*ink) {
                continue;
            }
            let same_row = controls.iter().any(|c| {
                c.edges.contains(*ink) && (c.edges.bottom - c.edges.top - own).abs() <= 2.0
            });
            if !same_row {
                continue;
            }
            faults.push(format!("tip slices words {text:?} at {}", show(*ink)));
        }
    }
    let belongs = |s: Edges| centre_in(target.edges, s.centre());
    if free {
        let words = marks
            .words
            .iter()
            .map(|(text, ink)| (format!("words {text:?}"), *ink));
        let spots = marks
            .spots
            .iter()
            .map(|(name, edges)| (format!("glyph spot {name:?}"), *edges));
        let paths = marks
            .paths
            .iter()
            .map(|edges| ("a glyph".to_owned(), *edges));
        let controls = marks
            .controls
            .iter()
            .map(|(name, edges)| (format!("control {name:?}"), *edges));
        let bars = marks
            .bars
            .iter()
            .map(|edges| ("a bar or swatch".to_owned(), *edges));
        for (label, shape) in words.chain(spots).chain(paths) {
            if belongs(shape) || !tip.edges.overlaps(shape) {
                continue;
            }
            faults.push(format!("tip covers {label} at {}", show(shape)));
        }
        for (label, shape) in controls.chain(bars) {
            if !tip.edges.overlaps(shape) {
                continue;
            }
            faults.push(format!("tip covers {label} at {}", show(shape)));
        }
    }
    // A slot with a sentence under it has its path under the sentence, further than 24 px from
    // the slot itself.
    let sentence_under = target.pressable
        && target.kind == Kind::CutText
        && marks.words.iter().any(|(_, ink)| {
            ink.top >= target.edges.bottom - 0.5
                && ink.top <= target.edges.bottom + 8.0
                && ink.bottom <= tip.edges.top
                && ink.left >= target.edges.left - 0.5
                && ink.right <= target.edges.right + 0.5
        });
    let preset_mark = !target.pressable
        && matches!(
            target.name.as_str(),
            "Recommended" | "Your preset" | "Changed by you"
        );
    // The preset's dots stand in a row of their own, and their tips under the warnings too.
    let preset_dot = target.pressable
        && target.role == AccessibleRole::RadioButton
        && target.edges.right - target.edges.left <= 26.0
        && target.edges.bottom - target.edges.top <= 28.0;
    // A glyph spot's tip stands under the whole row or stepper that holds it.
    let under_span = !target.pressable
        && tip.edges.top >= target.anchor.bottom - 1.0
        && tip.edges.left <= target.edges.left + 1.0
        && tip.edges.right >= target.edges.right - 1.0;
    // A tip above a button inside a form stands above the form's line, which can be wider than
    // the button.
    let form_line = target.pressable
        && tip.edges.bottom <= target.edges.top + 1.0
        && target.edges.top - tip.edges.bottom <= 8.0;
    let exempt = target.kind == Kind::Cross
        || target.kind == Kind::Slot
        || preset_mark
        || preset_dot
        || sentence_under
        || under_span
        || form_line;
    if !exempt {
        let distance = gap(tip.edges, target.anchor);
        if distance > 24.0 {
            faults.push(format!(
                "tip stands {distance:.0} px from its row, card or control, over 24"
            ));
        }
    }
    faults
}

#[derive(Clone, Copy, Debug)]
struct Exception {
    state: &'static str,
    control: &'static str,
    rule: u8,
    reason: &'static str,
}
/// Faults only the window at 760x560 shows, where the tips of the rows around Frame-rate cap cover
/// the rows below them.
const EXCEPTIONS: &[Exception] = &[
    Exception {
        state: "*",
        control: "Put back Frame-rate cap",
        rule: 7,
        reason: "its tip covers FPS in the background at 760x560",
    },
    Exception {
        state: "*",
        control: "FPS in the background",
        rule: 7,
        reason: "its tip covers Sync interval at 760x560",
    },
    Exception {
        state: "*",
        control: "Changed by you",
        rule: 7,
        reason: "its tip covers FPS in the background at 760x560",
    },
];

fn excuse(
    list: &[Exception],
    state: &str,
    control: &str,
    rule: u8,
    used: &mut [bool],
) -> Option<&'static str> {
    let mut hit = None;
    for (index, exception) in list.iter().enumerate() {
        if (exception.state == "*" || exception.state == state)
            && exception.control == control
            && exception.rule == rule
        {
            used[index] = true;
            hit = Some(exception.reason);
        }
    }
    hit
}
fn unused_exceptions(list: &[Exception], states: &[&str], used: &[bool]) -> Vec<String> {
    list.iter()
        .enumerate()
        .filter(|(i, e)| {
            !used.get(*i).copied().unwrap_or(false) && (e.state == "*" || states.contains(&e.state))
        })
        .map(|(_, e)| {
            let (control, state, rule, reason) = (e.control, e.state, e.rule, e.reason);
            format!(
                "exception on {control:?} for {state:?} under rule {rule} ({reason:?}): \
                 excuses nothing"
            )
        })
        .collect()
}
const DIGITS: [&str; 10] = [
    "111101101101111",
    "010110010010111",
    "111001111100111",
    "111001111001111",
    "101101111001001",
    "111100111001111",
    "111100111101111",
    "111001001001001",
    "111101111101111",
    "111101111001111",
];

fn draw_number(picture: &mut Picture, mut number: usize, x: usize, y: usize) {
    let mut digits = Vec::new();
    loop {
        digits.push(number % 10);
        number /= 10;
        if number == 0 {
            break;
        }
    }
    for (at, digit) in digits.iter().rev().enumerate() {
        for (cell, bit) in DIGITS[*digit].bytes().enumerate() {
            if bit == b'1' {
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let px = x + at * 8 + (cell % 3) * 2 + dx;
                    let py = y + (cell / 3) * 2 + dy;
                    if px < picture.width && py < picture.height {
                        picture.set(px, py, [249, 249, 249]);
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct Sheet {
    rows: Vec<(usize, String, String, Picture, Picture)>,
}
impl Sheet {
    fn add(&mut self, number: usize, what: &str, point: &str, rest: Picture, hover: Picture) {
        self.rows
            .push((number, what.to_owned(), point.to_owned(), rest, hover));
    }
    fn write(&self, state: &str, width: u16, height: u16) {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("w13")
            .join("hover");
        fs::create_dir_all(&dir).expect("create the sheet directory");
        let mut text = format!("# {state} {width}x{height}\n");
        for (number, what, point, _, _) in &self.rows {
            writeln!(text, "#{number} {what} at {point}").expect("write the sheet's numbers");
        }
        fs::write(dir.join(format!("{state}-{width}x{height}.txt")), text)
            .expect("write the sheet's numbers");
        if self.rows.is_empty() {
            return;
        }
        let widest = self
            .rows
            .iter()
            .map(|(_, _, _, r, h)| r.width + 2 + h.width)
            .max()
            .unwrap_or_default();
        let heights: Vec<usize> = self
            .rows
            .iter()
            .map(|(_, _, _, r, h)| r.height.max(h.height).max(12))
            .collect();
        let total: usize = heights.iter().map(|h| *h + 4).sum();
        let mut sheet = Picture::from_pixel(36 + widest, total, |_, _| [31, 31, 43]);
        let mut y = 2usize;
        for ((number, _, _, rest, hover), height) in self.rows.iter().zip(&heights) {
            draw_number(&mut sheet, *number, 2, y);
            sheet.blit(rest, 36, y);
            sheet.blit(hover, 36 + rest.width + 2, y);
            y += *height + 4;
        }
        sheet.write(&dir.join(format!("{state}-{width}x{height}.ppm")));
    }
}
struct Recorded {
    label: String,
    picture: Picture,
    tip_box: Option<Edges>,
    tip_words: Option<String>,
    spot: Option<usize>,
    part: usize,
}

type Row = (u8, String, String, String, String, String);
/// Faults grouped one line per state, size, control and rule.
#[derive(Default)]
struct Faults {
    rows: Vec<Row>,
    plain: Vec<String>,
}
impl Faults {
    fn add(&mut self, rule: u8, state: &str, size: &str, control: &str, point: &str, detail: &str) {
        self.rows.push((
            rule,
            state.to_owned(),
            size.to_owned(),
            control.to_owned(),
            point.to_owned(),
            detail.to_owned(),
        ));
    }
    fn render(&self) -> Option<String> {
        if self.rows.is_empty() && self.plain.is_empty() {
            return None;
        }
        let key = |row: &Row| (row.0, row.1.clone(), row.2.clone(), row.3.clone());
        let mut rows = self.rows.clone();
        rows.sort_by_key(key);
        let mut counts = [0usize; 8];
        let mut lines = Vec::new();
        let mut i = 0;
        while i < rows.len() {
            let (rule, state, size, control) = (
                rows[i].0,
                rows[i].1.clone(),
                rows[i].2.clone(),
                rows[i].3.clone(),
            );
            let first = rows[i].4.clone();
            let (mut points, mut seen) = (Vec::new(), Vec::new());
            while i < rows.len()
                && rows[i].0 == rule
                && rows[i].1 == state
                && rows[i].2 == size
                && rows[i].3 == control
            {
                if !points.contains(&rows[i].4) {
                    points.push(rows[i].4.clone());
                }
                if !seen.contains(&rows[i].5) {
                    seen.push(rows[i].5.clone());
                }
                i += 1;
            }
            counts[usize::from(rule)] += 1;
            let at = match points.len() {
                1 => "1 point".to_owned(),
                many => format!("{many} points"),
            };
            lines.push(format!(
                "rule {rule} {state} {size} {control}: first {first}, {at}: {}",
                seen.join("; ")
            ));
        }
        let mut out = vec![format!(
            "faults by rule: 1={} 2={} 3={} 4={} 5={} 6={} 7={}",
            counts[1], counts[2], counts[3], counts[4], counts[5], counts[6], counts[7]
        )];
        let more = lines.len().saturating_sub(400);
        lines.truncate(400);
        out.extend(lines);
        out.extend(self.plain.iter().cloned());
        if more > 0 {
            out.push(format!("... and {more} more faults"));
        }
        Some(out.join("\n"))
    }
}
struct Walk<'a> {
    opened: &'a Opened,
    state: &'a str,
    width: u16,
    height: u16,
    rest: &'a Picture,
    page: &'a Page,
    controls: &'a [Target],
    spots: &'a [Target],
    moving: &'a Moving,
    stop: Option<Edges>,
    faults: &'a mut Faults,
    used: &'a mut [bool],
    sheet: &'a mut Sheet,
    number: usize,
}
impl Walk<'_> {
    fn note(&mut self, control: &str, desc: &str, point: &str, rule: u8, details: Vec<String>) {
        let size = format!("{}x{}", self.width, self.height);
        for detail in details {
            if excuse(EXCEPTIONS, self.state, control, rule, &mut *self.used).is_some() {
                continue;
            }
            self.faults
                .add(rule, self.state, &size, desc, point, &detail);
        }
    }
    fn check(&mut self, target: &Target, self_spot: Option<usize>) {
        let (role, name) = (target.role, target.name.as_str());
        let desc = format!("{role:?} {name:?} at {}", show(target.edges));
        let own = target.surface.clone();
        let mut boxed = own.clone();
        if let Some(row) = target.row
            && boxed.iter().all(|known| !near(*known, row, 0.5))
        {
            boxed.push(row);
        }
        let (parts, specs) = points_of(self.page, target, self.controls);
        let mut recorded: Vec<Recorded> = Vec::new();
        let mut pair: Option<(Picture, Picture)> = None;
        let mut first_label = String::from("?");
        let mut clock_span: Option<Edges> = None;
        for spec in &specs {
            self.opened.headless.point_at(spec.at);
            // A binding that follows an animated property starts its own animation on the frame
            // the first one ends, so a second turn settles it.
            self.opened.headless.advance(Duration::from_millis(300));
            self.opened.headless.advance(Duration::from_millis(150));
            let hover = self.opened.headless.picture(self.width, self.height);
            let drawn = self.opened.hover_drawn();
            let tip = drawn.tip;
            let (hover_texts, hover_paths) = (drawn.texts, drawn.paths);
            let clock = time_box(&hover_texts, self.stop);
            if let Some(clock) = clock {
                clock_span = Some(clock_span.map_or(clock, |span| around(span, clock)));
            }
            let grown = |edges: Edges| {
                b(
                    edges.left - 6.0,
                    edges.top - 6.0,
                    edges.right + 6.0,
                    edges.bottom + 6.0,
                )
            };
            let tip_shapes: Vec<Edges> =
                tip.as_ref().map_or_else(Vec::new, |t| vec![grown(t.edges)]);
            let mut extra = if target.kind == Kind::Segment {
                vec![segment_line(self.page, target)]
            } else {
                Vec::new()
            };
            extra.extend(clock);
            let zone = b(
                target.edges.left - 6.0,
                target.edges.top - 6.0,
                target.edges.right + 6.0,
                target.edges.bottom + 6.0,
            );
            let mut surface = boxed.clone();
            surface.push(zone);
            let found = rule1_outside(
                self.rest,
                &hover,
                &surface,
                &tip_shapes,
                &extra,
                self.moving,
            );
            self.note(name, &desc, &spec.label, 1, found);
            let size = (self.page.width, self.page.height);
            let found = rule2_tip(&self.page.marks, &boxed, tip.as_ref(), size.0, size.1);
            self.note(name, &desc, &spec.label, 2, found);
            let found = rule3_drawn(
                &self.page.texts,
                &hover_texts,
                &self.page.paths,
                &hover_paths,
                &own,
                &tip_shapes,
                self.moving,
            );
            self.note(name, &desc, &spec.label, 3, found);
            let spot = spot_at(self.spots, target, spec.at, self_spot);
            let owner = if spot.is_none() && target.role == AccessibleRole::TextInput {
                let area = |e: Edges| (e.right - e.left) * (e.bottom - e.top);
                self.controls
                    .iter()
                    .filter(|c| c.name != target.name && c.edges.contains(target.edges))
                    .min_by(|one, other| area(one.edges).total_cmp(&area(other.edges)))
            } else {
                None
            };
            let attended = match spot {
                Some(index) => &self.spots[index],
                None => owner.unwrap_or(target),
            };
            let found = rule5_words(attended, tip.as_ref(), spec.at, self.controls, self.spots);
            self.note(name, &desc, &spec.label, 5, found);
            let found = rule7_place(&self.page.marks, self.controls, attended, tip.as_ref());
            self.note(name, &desc, &spec.label, 7, found);
            if pair.is_none() {
                let crop = b(
                    target.edges.left - 8.0,
                    target.edges.top - 8.0,
                    target.edges.right + 8.0,
                    target.edges.bottom + 8.0,
                );
                pair = Some((self.rest.crop(crop), hover.crop(crop)));
                first_label = spec.label.clone();
            }
            recorded.push(Recorded {
                label: spec.label.clone(),
                picture: hover,
                tip_box: tip.as_ref().map(|t| grown(t.edges)),
                tip_words: tip.as_ref().map(|t| t.words.clone()),
                spot,
                part: spec.part,
            });
        }
        if target.pressable {
            let answers: Vec<Answer<'_>> = recorded
                .iter()
                .map(|r| Answer {
                    point: &r.label,
                    picture: &r.picture,
                    tip_box: r.tip_box,
                    tip_words: r.tip_words.as_deref(),
                    spot: r.spot,
                    part: r.part,
                })
                .collect();
            let mut moving = self.moving.clone();
            if let Some(span) = clock_span {
                moving.add(span);
            }
            let found = rule4_answer(
                self.rest,
                &answers,
                &parts,
                &target.surface,
                &moving,
                target.enabled,
                target.chosen,
            );
            self.note(name, &desc, "points", 4, found);
        }
        if let Some((rest_crop, hover_crop)) = pair {
            self.sheet
                .add(self.number, &desc, &first_label, rest_crop, hover_crop);
        }
        self.opened.headless.point_at((1.0, 1.0));
        self.opened.headless.advance(Duration::from_millis(300));
        self.opened.headless.advance(Duration::from_millis(150));
        let after = self.opened.headless.picture(self.width, self.height);
        let mut moving = self.moving.clone();
        if let Some(clock) = self
            .stop
            .and_then(|_| time_box(&self.opened.texts(), self.stop))
        {
            moving.add(clock);
        }
        let found = rule6_left(self.rest, &after, &moving);
        self.note(name, &desc, "after", 6, found);
        self.number += 1;
    }
}
fn mask_moving(moving: &mut Moving, page: &Page, changed: &[(usize, usize)]) {
    let mut candidates: Vec<Edges> = Vec::new();
    candidates.extend(page.paths.iter().copied());
    candidates.extend(page.texts.iter().map(|text| text.edges));
    candidates.extend(
        page.spots
            .iter()
            .filter(|node| node.role == AccessibleRole::Image)
            .map(|node| node.edges),
    );
    candidates.extend(page.progress.iter().copied());
    let area = |e: Edges| (e.right - e.left) * (e.bottom - e.top);
    candidates.sort_by(|one, other| area(*one).total_cmp(&area(*other)));
    for shape in candidates {
        let hits = changed
            .iter()
            .any(|&(x, y)| pixel_in(shape, x, y) && !moving.covers(x, y));
        if hits {
            moving.add(shape);
        }
    }
    for &(x, y) in changed {
        if !moving.covers(x, y) {
            moving.add(b(
                (x as f32 - 8.0).max(0.0),
                (y as f32 - 8.0).max(0.0),
                x as f32 + 9.0,
                y as f32 + 9.0,
            ));
        }
    }
}
fn check_state(
    opened: &Opened,
    state: &str,
    width: u16,
    height: u16,
    sheet: bool,
    faults: &mut Faults,
    used: &mut [bool],
) {
    let rest = opened.headless.picture(width, height);
    let page = read_page(opened, width, height);
    let stop = stop_box(&page);
    let rest_clock = time_box(&page.texts, stop);
    let stop = if rest_clock.is_some() { stop } else { None };
    let focused_node = opened.focused_node();
    let focused = focused_node.as_ref().map(|node| node.name.as_str());
    let focus_field = focused_node
        .as_ref()
        .filter(|node| node.role == AccessibleRole::TextInput)
        .map(|node| node.edges);
    let mut moving = Moving::default();
    // A running time counts on by the computer's own clock, which no wait of the test moves: the
    // window draws its digits inside the Stop button, and that box is known from the drawing.
    if let Some(clock) = rest_clock {
        moving.add(clock);
    }
    // What else moves by itself is found by comparing pictures at rest over time: the blinking
    // caret of a focused box, the light of a bar, a spinner.
    let first = if focus_field.is_some() { 500 } else { 170 };
    let mut changed = Vec::new();
    let mut seen = vec![false; rest.width * rest.height];
    for wait in [first, 300, 300, 300, 300, 300] {
        opened.headless.advance(Duration::from_millis(wait));
        let later = opened.headless.picture(width, height);
        let later_clock = rest_clock.and_then(|_| time_box(&opened.texts(), stop));
        let clocked = |x: usize, y: usize| {
            rest_clock.is_some_and(|clock| pixel_in(clock, x, y))
                || later_clock.is_some_and(|clock| pixel_in(clock, x, y))
        };
        for y in 0..rest.height.min(later.height) {
            if rest.same_row(&later, y) {
                continue;
            }
            for x in 0..rest.width.min(later.width) {
                let at = y * rest.width + x;
                if clocked(x, y) || seen[at] || rest.pixel(x, y) == later.pixel(x, y) {
                    continue;
                }
                seen[at] = true;
                changed.push((x, y));
            }
        }
    }
    if let Some(field) = focus_field {
        let mut caret: Option<Edges> = None;
        let mut others = Vec::new();
        for &(x, y) in &changed {
            if pixel_in(field, x, y) {
                let pixel = b(x as f32, y as f32, x as f32 + 1.0, y as f32 + 1.0);
                caret = Some(caret.map_or(pixel, |known| around(known, pixel)));
            } else {
                others.push((x, y));
            }
        }
        if let Some(caret) = caret {
            moving.add(caret);
        }
        changed = others;
    }
    if !changed.is_empty() {
        mask_moving(&mut moving, &page, &changed);
    }
    let mut controls: Vec<Target> = page
        .controls
        .iter()
        .map(|n| target_of(&page, n, focused))
        .collect();
    for t in &mut controls {
        t.kind = classify(t, &page, &[], sheet);
    }
    let mut spots: Vec<Target> = page
        .spots
        .iter()
        .filter(|n| {
            let (cx, cy) = n.edges.centre();
            !moving.covers(cx.max(0.0) as usize, cy.max(0.0) as usize)
        })
        .map(|n| target_of(&page, n, focused))
        .collect();
    for t in &mut spots {
        t.kind = classify(t, &page, &controls, sheet);
    }
    let mut sheet = Sheet::default();
    {
        let mut walk = Walk {
            opened,
            state,
            width,
            height,
            rest: &rest,
            page: &page,
            controls: &controls,
            spots: &spots,
            moving: &moving,
            stop,
            faults,
            used,
            sheet: &mut sheet,
            number: 0,
        };
        for t in &controls {
            if in_view(&page, t.edges) {
                walk.check(t, None);
            }
        }
        for (i, t) in spots.iter().enumerate() {
            if in_view(&page, t.edges) {
                walk.check(t, Some(i));
            }
        }
    }
    sheet.write(state, width, height);
}
struct State {
    name: String,
    screen: Screen,
    presses: &'static [&'static str],
    add_mod: bool,
}
fn state(part: &str, name: &str, screen: Screen, presses: &'static [&'static str]) -> State {
    State {
        name: format!("{part}-{name}"),
        screen,
        presses,
        add_mod: false,
    }
}
fn plain(part: &str, list: Vec<(&'static str, Screen)>) -> Vec<State> {
    list.into_iter()
        .map(|(name, screen)| state(part, name, screen, &[]))
        .collect()
}
fn long_path() -> String {
    let path = format!(
        "/mnt/{}/game.exe",
        "0123456789/abcdefgh/".repeat(19) + "012345"
    );
    assert_eq!(path.chars().count(), 400);
    path
}
const DRIVE: &str = "/run/media/someone/Games Drive/Collected Copies Sorted By Date Of Copying";

fn match_list() -> Screen {
    let matches = [
        long_path(),
        format!("{DRIVE}/old copy from last year/game.exe"),
        format!("{DRIVE}/new copy from this week/game.exe"),
        format!("{DRIVE}/a copy on the backup disk/game.exe"),
        format!("/mnt{}/game.exe", "/0123456789/abcdefgh".repeat(41)),
    ]
    .into_iter()
    .map(|path| Match {
        path: PathBuf::from(path),
        origin: Some(Origin::FoundInside),
    })
    .collect();
    Screen {
        folder: screens::filled("/mnt/games/my-game", Origin::Chosen),
        exe: Slot::Several {
            path: None,
            sentence: "Multiple exes found.".to_owned(),
            matches,
        },
        ..screens::found()
    }
}
fn typing_slot(folder: bool) -> Screen {
    let sentence = "No window to choose in opened. Type the path.".to_owned();
    let before = if folder {
        screens::filled("/mnt/games/my-game", Origin::Chosen)
    } else {
        screens::filled("/mnt/games/my-game-exe/game.exe", Origin::FoundBeside)
    };
    let earlier = Box::new(before);
    let mut screen = screens::found();
    if folder {
        screen.folder = Slot::Typing { sentence, earlier };
    } else {
        screen.exe = Slot::Typing { sentence, earlier };
    }
    screen
}
fn cut_log() -> Screen {
    let now = SystemTime::now();
    let (long_first, long_version, long_preset) = (
        "A Very Long Build Name",
        "v1.2.345",
        "Another Very Long Preset Name",
    );
    let mut screen = screens::logs(now);
    screen.logs.games = vec![screens::game(
        now,
        3,
        long_first,
        long_version,
        Some(long_preset),
        Some(14 * 60),
        Some(60),
        Some(52),
        Some("9.4\u{a0}GB"),
        Some(history::Ending::Stopped),
        true,
    )];
    screen
}
fn graphics_with_form(form: GraphicsForm) -> Screen {
    let mut screen = screens::settings(Section::Graphics);
    screen.more.graphics.form = Some(form);
    screen
}
fn custom_graphics() -> Screen {
    let mut settings = Settings::default();
    settings.lists_off = true;
    settings.profile_switches =
        BTreeMap::from([("picture/bloom_scale".to_owned(), "7".to_owned())]);
    let mut screen = screens::settings(Section::Graphics);
    screen.more.advanced.lists_off = true;
    let built = preset_graphics(
        Overrides::of(&settings),
        None,
        &Computer::default(),
        &settings.profile_switches,
        &[],
    );
    *screen.more.graphics = GraphicsSettings::from_settings(&built, &settings);
    screen.more.graphics.reveal = screen.more.graphics.custom_add_row;
    screen
}
fn play_states() -> Vec<State> {
    let path = long_path();
    let mut states = plain("play", tour::play());
    states.push(state(
        "play",
        "long-paths",
        Screen {
            folder: screens::filled(path.clone(), Origin::Chosen),
            exe: screens::filled(path, Origin::FoundBeside),
            ..screens::found()
        },
        &[],
    ));
    states.push(state("play", "match-list", match_list(), &[]));
    states.push(state("play", "typing-folder", typing_slot(true), &[]));
    states.push(state("play", "typing-exe", typing_slot(false), &[]));
    states
}
fn settings_states() -> Vec<State> {
    let list = tour::settings()
        .into_iter()
        .filter(|(name, _)| *name != "graphics")
        .collect();
    plain("settings", list)
}
fn graphics_states() -> Vec<State> {
    let page = tour::settings()
        .into_iter()
        .find_map(|(name, screen)| (name == "graphics").then_some(screen))
        .expect("the graphics tab");
    let why = "The file window didn't open. Type the path instead.".to_owned();
    let forms = [
        GraphicsForm::Save {
            refused: Some("This name is taken.".into()),
        },
        GraphicsForm::Rename {
            from: "My preset".into(),
            refused: None,
        },
        GraphicsForm::ExportPath { why: why.clone() },
        GraphicsForm::ImportPath { why },
    ];
    let names = [
        "graphics-save",
        "graphics-rename",
        "graphics-export",
        "graphics-import",
    ];
    let mut states = vec![state("settings", "graphics", page, &[])];
    for (name, form) in names.into_iter().zip(forms) {
        states.push(state("form", name, graphics_with_form(form), &[]));
    }
    states.push(state("form", "graphics-custom", custom_graphics(), &[]));
    states.push(state(
        "form",
        "graphics-adding",
        tour::own_settings(),
        &["Add setting"],
    ));
    states
}
fn proton_states() -> Vec<State> {
    let mut states = plain("proton", tour::proton());
    states.push(state(
        "form",
        "proton-variable",
        screens::settings(Section::Proton),
        &["Add variable"],
    ));
    states
}
fn sources_states() -> Vec<State> {
    let mut states = plain("settings-sources", tour::sources());
    states.push(state(
        "form",
        "sources-address",
        screens::settings(Section::Sources),
        &["Add Proton"],
    ));
    states
}
fn logs_states() -> Vec<State> {
    let mut states = plain("logs", tour::logs());
    states.push(state("logs", "cut-row", cut_log(), &[]));
    let mut typing = screens::logs_report(SystemTime::now());
    typing.logs.typing_report = Some(
        "The file chooser needs xdg-desktop-portal. Until it's installed, type the path.".into(),
    );
    states.push(state("form", "logs-typing", typing, &[]));
    states
}
fn places_states(prefix: &str) -> Vec<State> {
    let list = tour::places()
        .into_iter()
        .filter(|(name, _)| name.starts_with(prefix))
        .collect();
    let mut states = plain("place", list);
    if prefix == "mods" {
        let mut screen = tour::mod_page();
        screen.mods.typing = Some(ModTyping {
            folder: true,
            why: "No window to choose in opened. Type the path.".to_owned(),
        });
        states.push(state("form", "mods-typing", screen, &[]));
    }
    states
}
fn tabs_states() -> Vec<State> {
    let mut states = plain("settings-updates", tour::updates());
    states.extend(plain("storage", tour::storage()));
    states
}
fn question_states() -> Vec<State> {
    let mut states: Vec<State> = tour::questions()
        .into_iter()
        .map(|(name, screen, presses)| State {
            name: format!("question-{name}"),
            screen,
            presses,
            add_mod: false,
        })
        .collect();
    states.push(State {
        name: "question-add-mod".to_owned(),
        screen: screens::found(),
        presses: &[],
        add_mod: true,
    });
    states
}
fn park(opened: &Opened) {
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
}
fn walk(states: &[State]) -> Faults {
    let mut faults = Faults::default();
    let mut used = vec![false; EXCEPTIONS.len()];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let mut reveal_serial = 0u64;
    let mut seen_pages: Vec<String> = Vec::new();
    for (width, height) in SIZES {
        let larger = (width, height) == SIZES[0];
        for state in states {
            // At the larger size keep every state of Play, one state of every other page, and the
            // own builds' new states.
            if larger
                && !state.name.starts_with("play-")
                && !state.name.starts_with("place-builds-own")
                && !state.name.starts_with("question-add-build")
            {
                let page = format!("{:?}", state.screen.page);
                if seen_pages.contains(&page) {
                    continue;
                }
                seen_pages.push(page);
            }
            opened.headless.resize(width, height);
            park(&opened);
            opened.display(&screens::found());
            opened.clear_focus();
            if state.add_mod {
                tour::ask_about_a_mod(&opened);
            } else {
                let mut screen = tour::honest(&state.screen);
                if screen.more.graphics.reveal.is_some() {
                    reveal_serial += 1;
                    screen.more.graphics.reveal_serial = reveal_serial;
                }
                opened.display(&screen);
                for press in state.presses {
                    opened.invoke(press);
                    opened.settle();
                }
            }
            park(&opened);
            check_state(
                &opened,
                &state.name,
                width,
                height,
                state.screen.builds.sheet,
                &mut faults,
                &mut used,
            );
            opened.headless.press(Key::Escape);
            opened.settle();
            park(&opened);
        }
    }
    let names: Vec<&str> = states.iter().map(|s| s.name.as_str()).collect();
    faults
        .plain
        .extend(unused_exceptions(EXCEPTIONS, &names, &used));
    faults
}
fn run(states: &[State]) {
    if let Some(text) = walk(states).render() {
        panic!("{text}");
    }
}
#[test]
fn play_states_one() {
    run(&play_states()[..8]);
}
#[test]
fn play_states_two() {
    run(&play_states()[8..16]);
}
#[test]
fn play_states_three() {
    run(&play_states()[16..]);
}
#[test]
fn settings_states_test() {
    run(&settings_states());
}
#[test]
fn graphics_page() {
    run(&graphics_states()[..1]);
}
#[test]
fn graphics_forms() {
    run(&graphics_states()[1..]);
}
#[test]
fn proton_states_test() {
    run(&proton_states());
}
#[test]
fn tabs_states_test() {
    run(&tabs_states());
}
#[test]
fn sources_states_test() {
    run(&sources_states());
}
#[test]
fn logs_states_test() {
    run(&logs_states());
}
#[test]
fn places_states_test() {
    let mut states = places_states("builds");
    states.extend(places_states("mods"));
    states.extend(places_states("saves"));
    run(&states);
}
#[test]
fn questions_states_test() {
    run(&question_states());
}
/// T1: a control that goes under the resting pointer takes its tip with it within a quarter of a
/// second, and once the pointer leaves the window is as the new screen rests.
#[test]
fn a_control_that_goes_under_the_pointer_takes_its_tip_with_it() {
    let (width, height) = SIZES[0];
    let mut sheet = screens::found();
    sheet.builds.sheet = true;
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (what, before, control, after) in [
        (
            "the cross when work ends",
            screens::getting(),
            "Cancel",
            screens::found(),
        ),
        (
            "the gear when the build list opens",
            screens::found(),
            "Graphics settings",
            sheet,
        ),
    ] {
        opened.display(&before);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let at = opened.control(control).edges.centre();
        opened.headless.point_at(at);
        opened.headless.advance(Duration::from_millis(450));
        assert!(
            opened.tip().is_some(),
            "{what}: no tip under the resting pointer"
        );
        // The control goes, without the pointer moving.
        opened.window.display(&after);
        opened.headless.advance(Duration::from_millis(250));
        assert_eq!(
            opened.tip(),
            None,
            "{what}: the tip stayed after its control went"
        );
        // Once the pointer leaves, the window is as the new screen rests.
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let left = opened.headless.picture(width, height);
        opened.display(&after);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let rest = opened.headless.picture(width, height);
        assert!(
            left == rest,
            "{what}: the window differs from its rest after the pointer left"
        );
    }
}

/// The one box the Settings page scrolls its sections in.
fn view_box(opened: &Opened) -> Edges {
    tree::scroll_boxes(&opened.window)
        .into_iter()
        .max_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
        .expect("the page's scroll box")
}

/// Scrolls the Settings page until the control of `name` lies wholly in its view.
fn scroll_into_view(opened: &Opened, name: &str) {
    // The page opens its sections and scrolls to the one asked for over two turns.
    opened.settle();
    opened.settle();
    for _ in 0..80 {
        let node = only_control(opened, name);
        let view = view_box(opened);
        if view.top <= node.edges.top && node.edges.bottom <= view.bottom {
            return;
        }
        let delta = if node.edges.top < view.top {
            220.0
        } else {
            -220.0
        };
        opened.headless.scroll(view.centre(), delta);
    }
    panic!("{name} never came wholly into view");
}

fn only_control(opened: &Opened, name: &str) -> Node {
    let mut nodes: Vec<Node> = opened
        .controls()
        .into_iter()
        .filter(|node| node.name == name)
        .collect();
    assert_eq!(
        nodes.len(),
        1,
        "not exactly one control named {name}: {nodes:?}"
    );
    nodes.remove(0)
}

/// Check 2: a control that an `if` takes out, and that no watcher names, takes its tip within a
/// quarter of a second: a row of a list that goes while the pointer rests on its bin, and a
/// crash panel's button on Play that goes when the panel does.
#[test]
fn a_control_taken_out_by_an_unnamed_if_takes_its_tip_with_it() {
    let mut with_address = screens::settings(Section::Sources);
    with_address
        .more
        .sources
        .rows
        .iter_mut()
        .find(|row| row.kind == SourceKind::Proton)
        .expect("the Proton row")
        .added
        .push("https://mirror.example/proton/extra-one.tar.gz".to_owned());
    let mut without_address = with_address.clone();
    for row in &mut without_address.more.sources.rows {
        row.added.clear();
    }
    let opened = Opened::new(&with_address, SIZES[0]);
    let remove = "Remove https://mirror.example/proton/extra-one.tar.gz from Proton";
    scroll_into_view(&opened, remove);
    opened
        .headless
        .point_at(only_control(&opened, remove).edges.centre());
    opened.headless.advance(Duration::from_millis(450));
    assert!(opened.tip().is_some(), "no tip on the address's bin");
    opened.window.display(&without_address);
    opened.headless.advance(Duration::from_millis(250));
    assert_eq!(
        opened.tip(),
        None,
        "the address row went and its bin's tip stayed"
    );

    // Another page: the crash panel's buttons go when the panel does.
    opened.display(&screens::crash());
    opened
        .headless
        .point_at(only_control(&opened, "Copy report").edges.centre());
    opened.headless.advance(Duration::from_millis(450));
    assert!(opened.tip().is_some(), "no tip on the panel's button");
    opened.window.display(&screens::found());
    opened.headless.advance(Duration::from_millis(250));
    assert_eq!(
        opened.tip(),
        None,
        "the crash panel went and its button's tip stayed"
    );
}

/// Check 3: a list that gains or loses a row while the pointer rests on a control that stays
/// where it is leaves that control's tip standing.
#[test]
fn a_list_changing_beside_a_resting_tip_leaves_the_tip_standing() {
    let variable = |name: &str| VariableRow {
        name: name.into(),
        value: "1".into(),
        line: String::new(),
        dimmed: false,
    };
    let mut one = screens::settings(Section::Proton);
    one.more.proton.variables = vec![variable("LARP_HDR")];
    let mut two = one.clone();
    two.more.proton.variables.push(variable("LARP_FRAME_RATE"));
    let opened = Opened::new(&one, SIZES[0]);
    scroll_into_view(&opened, "Raw mouse input");
    opened
        .headless
        .point_at(only_control(&opened, "Raw mouse input").edges.centre());
    opened.headless.advance(Duration::from_millis(450));
    assert!(opened.tip().is_some(), "no tip on the switch");
    opened.window.display(&two);
    opened.headless.advance(Duration::from_millis(250));
    assert!(
        opened.tip().is_some(),
        "a row that came took the tip of a control that stayed"
    );
    opened.window.display(&one);
    opened.headless.advance(Duration::from_millis(250));
    assert!(
        opened.tip().is_some(),
        "a row that went took the tip of a control that stayed"
    );
}

/// Check 5: display arriving every 50 ms for a second, while a control goes, does not push its
/// tip's round off: the tip is gone within 250 ms. Takes a second because the display repeats.
#[test]
fn displays_every_fifty_milliseconds_do_not_push_the_tip_round_off() {
    let opened = Opened::new(&screens::crash(), SIZES[0]);
    opened
        .headless
        .point_at(only_control(&opened, "Copy report").edges.centre());
    opened.headless.advance(Duration::from_millis(450));
    assert!(opened.tip().is_some(), "no tip on the panel's button");
    let after = screens::found();
    opened.window.display(&after);
    for step in 1..=20 {
        opened.headless.advance(Duration::from_millis(50));
        if step == 5 {
            assert_eq!(
                opened.tip(),
                None,
                "the tip stood 250 ms after the panel went"
            );
        }
        if step < 20 {
            opened.window.display(&after);
        }
    }
    assert_eq!(opened.tip(), None, "the tip stood after a second");
}
// Made-up cases: one input each rule must report and the nearest one it must let through.

fn black(width: usize, height: usize) -> Picture {
    Picture::from_pixel(width, height, |_, _| [0, 0, 0])
}
fn with_pixel(width: usize, height: usize, points: &[(usize, usize)]) -> Picture {
    Picture::from_pixel(width, height, |x, y| {
        if points.contains(&(x, y)) {
            [255, 255, 255]
        } else {
            [0, 0, 0]
        }
    })
}
fn text_of(text: &str, edges: Edges, is_cut: bool) -> DrawnText {
    DrawnText {
        text: text.to_owned(),
        color: [249, 249, 249],
        size: 13.0,
        letter_spacing: 0.0,
        edges,
        ink: edges,
        line: edges,
        is_cut,
        is_clipped: false,
    }
}
fn tip_of(words: &str, edges: Edges) -> Tip {
    Tip {
        edges,
        words: words.to_owned(),
    }
}
fn target_of_kind(kind: Kind, edges: Edges, name: &str) -> Target {
    Target {
        name: name.to_owned(),
        role: AccessibleRole::Button,
        edges,
        raw: edges,
        row: None,
        surface: vec![edges],
        anchor: edges,
        enabled: true,
        chosen: false,
        description: String::new(),
        cut_texts: Vec::new(),
        kind,
        pressable: !matches!(kind, Kind::Segment),
    }
}
fn spot_of_kind(kind: Kind, edges: Edges, name: &str) -> Target {
    Target {
        role: AccessibleRole::Image,
        pressable: false,
        ..target_of_kind(kind, edges, name)
    }
}
fn answer_at<'a>(point: &'a str, picture: &'a Picture) -> Answer<'a> {
    Answer {
        point,
        picture,
        tip_box: None,
        tip_words: None,
        spot: None,
        part: 0,
    }
}
macro_rules! clean {
    ($found:expr) => {{
        assert_eq!($found, Vec::<String>::new());
    }};
}
macro_rules! reports {
    ($found:expr) => {{
        assert_ne!($found, Vec::<String>::new());
    }};
}
#[test]
fn every_rule_reports_its_fault_and_lets_its_nearest_through() {
    let (rest, surface) = (black(12, 12), [b(0.0, 0.0, 6.0, 6.0)]);
    let out = with_pixel(12, 12, &[(10, 10)]);
    reports!(rule1_outside(
        &rest,
        &out,
        &surface,
        &[],
        &[],
        &Moving::default()
    ));
    let tip_box = [b(9.0, 9.0, 12.0, 12.0)];
    clean!(rule1_outside(
        &rest,
        &out,
        &surface,
        &tip_box,
        &[],
        &Moving::default()
    ));
    let mut mover = Moving::default();
    mover.add(b(9.0, 9.0, 12.0, 12.0));
    clean!(rule1_outside(&rest, &out, &surface, &[], &[], &mover));
    let marks = Marks {
        words: vec![("name".to_owned(), b(2.0, 2.0, 5.0, 4.0))],
        ..Marks::default()
    };
    let own = [b(0.0, 0.0, 10.0, 10.0)];
    let covered = tip_of("tip", b(2.0, 2.0, 5.0, 4.0));
    reports!(rule2_tip(&marks, &own, Some(&covered), 10.0, 10.0));
    let clear = tip_of("tip", b(5.0, 5.0, 6.0, 6.0));
    clean!(rule2_tip(&marks, &own, Some(&clear), 10.0, 10.0));
    let at = b(2.0, 2.0, 8.0, 4.0);
    let rest_text = [text_of("Path", at, false)];
    let cut = [text_of("Path", at, true)];
    let view = [b(0.0, 0.0, 20.0, 20.0)];
    reports!(rule3_drawn(
        &rest_text,
        &cut,
        &[],
        &[],
        &view,
        &[],
        &Moving::default()
    ));
    clean!(rule3_drawn(
        &rest_text,
        &rest_text,
        &[],
        &[],
        &view,
        &[],
        &Moving::default()
    ));
    let clock = [text_of("1:02:29", at, false)];
    let tick = [text_of("1:02:30", at, false)];
    reports!(rule3_drawn(
        &clock,
        &tick,
        &[],
        &[],
        &view,
        &[],
        &Moving::default()
    ));
    let mut ticking = Moving::default();
    ticking.add(at);
    clean!(rule3_drawn(&clock, &tick, &[], &[], &view, &[], &ticking));
    let (lit, none) = (with_pixel(12, 12, &[(2, 2)]), black(12, 12));
    let one = [Part {
        name: "control",
        expect: Expect::Change,
    }];
    let moving = Moving::default();
    let still = [answer_at("centre", &none)];
    let changed = [answer_at("centre", &lit)];
    reports!(rule4_answer(
        &black(12, 12),
        &still,
        &one,
        &view,
        &moving,
        true,
        false
    ));
    clean!(rule4_answer(
        &black(12, 12),
        &changed,
        &one,
        &view,
        &moving,
        true,
        false
    ));
    let one_tip = Answer {
        tip_words: Some("a\u{a0}b"),
        ..answer_at("centre", &lit)
    };
    let two_tip = Answer {
        tip_words: Some("a b"),
        ..answer_at("right", &lit)
    };
    clean!(rule4_answer(
        &black(12, 12),
        &[one_tip, two_tip],
        &one,
        &view,
        &moving,
        true,
        false
    ));
    let (at, tip_edges) = (b(0.0, 0.0, 40.0, 10.0), b(0.0, 20.0, 40.0, 30.0));
    let mut button = target_of_kind(Kind::Free, b(20.0, 0.0, 60.0, 10.0), "Open");
    button.description = "One. Two.".to_owned();
    let wrapped = tip_of("One.\nTwo.", tip_edges);
    clean!(rule5_words(&button, Some(&wrapped), (30.0, 5.0), &[], &[]));
    let other = tip_of("One. Three.", tip_edges);
    reports!(rule5_words(&button, Some(&other), (30.0, 5.0), &[], &[]));
    let first = tip_of("One.", tip_edges);
    clean!(rule5_words(&button, Some(&first), (30.0, 5.0), &[], &[]));
    let part = tip_of("On", tip_edges);
    reports!(rule5_words(&button, Some(&part), (30.0, 5.0), &[], &[]));
    let last = tip_of("Two.", tip_edges);
    reports!(rule5_words(&button, Some(&last), (30.0, 5.0), &[], &[]));
    let mut open = target_of_kind(Kind::Free, b(20.0, 0.0, 60.0, 10.0), "Open");
    open.row = Some(b(0.0, 0.0, 80.0, 40.0));
    let row_said = tip_of("Opens the window.", tip_edges);
    clean!(rule5_words(&open, Some(&row_said), (30.0, 20.0), &[], &[]));
    let loose = target_of_kind(Kind::Free, b(20.0, 0.0, 60.0, 10.0), "Open");
    reports!(rule5_words(&loose, Some(&row_said), (30.0, 20.0), &[], &[]));
    let mut slot = target_of_kind(Kind::CutText, at, "Change game exe");
    slot.description = "/mnt/a/very/long/path".to_owned();
    slot.cut_texts = vec!["/mnt/a/very/long".to_owned()];
    reports!(rule5_words(&slot, None, at.centre(), &[], &[]));
    let whole = tip_of("/mnt/a/very/long/path", tip_edges);
    clean!(rule5_words(&slot, Some(&whole), at.centre(), &[], &[]));
    let mut words_slot = target_of_kind(Kind::CutText, at, "Change game exe");
    words_slot.description = "/mnt/a very/long/path".to_owned();
    words_slot.cut_texts = vec!["/mnt/a very/long".to_owned()];
    let marked = tip_of("/mnt/a\u{a0}very/long/\u{200b}path\u{2060}", tip_edges);
    clean!(rule5_words(
        &words_slot,
        Some(&marked),
        at.centre(),
        &[],
        &[]
    ));
    let mut glyph = spot_of_kind(Kind::Free, b(0.0, 0.0, 10.0, 10.0), "Recommended by larp");
    glyph.row = Some(b(0.0, 0.0, 100.0, 10.0));
    let dotted = tip_of("Recommended by larp.", tip_edges);
    clean!(rule5_words(&glyph, Some(&dotted), (5.0, 5.0), &[], &[]));
    let mut picker = target_of_kind(Kind::Free, b(80.0, 0.0, 100.0, 10.0), "Resolution");
    picker.description = "The size of the picture. Recommended by larp.".to_owned();
    picker.row = Some(b(0.0, 0.0, 100.0, 10.0));
    let row_tip = tip_of("The size of the picture. Recommended by larp.", tip_edges);
    clean!(rule5_words(
        &glyph,
        Some(&row_tip),
        (5.0, 5.0),
        &[picker],
        &[]
    ));
    let after = with_pixel(8, 8, &[(5, 5)]);
    reports!(rule6_left(&black(8, 8), &after, &Moving::default()));
    let mut moved = Moving::default();
    moved.add(b(4.0, 4.0, 8.0, 8.0));
    clean!(rule6_left(&black(8, 8), &after, &moved));
    for text in ["0:07", "4:07", "59:59", "1:02:14", "10:00:00"] {
        assert!(running_time(text), "{text}");
    }
    for text in [
        "Stop", "1:2", "1:60", "1:02:60", ":07", "1::07", "1:02:3", "1:02:345", "1:2:3", "a:07",
    ] {
        assert!(!running_time(text), "{text}");
    }
    let clock_at = b(2.0, 2.0, 8.0, 4.0);
    let stop = Some(b(0.0, 0.0, 10.0, 10.0));
    assert_eq!(
        time_box(&[text_of("1:02:14", clock_at, false)], stop),
        Some(clock_at)
    );
    assert_eq!(time_box(&[text_of("Stop", clock_at, false)], stop), None);
    assert_eq!(
        time_box(
            &[text_of("1:02:14", clock_at, false)],
            Some(b(20.0, 20.0, 30.0, 30.0))
        ),
        None
    );
    let row = target_of_kind(Kind::Free, b(0.0, 0.0, 10.0, 1.0), "Row");
    let clear = tip_of("tip", b(20.0, 8.0, 24.0, 10.0));
    reports!(rule7_place(&marks, &[], &row, Some(&covered)));
    clean!(rule7_place(&marks, &[], &row, Some(&clear)));
    let list_row = target_of_kind(Kind::ListRow, b(0.0, 0.0, 10.0, 1.0), "Row");
    clean!(rule7_place(&marks, &[], &list_row, Some(&covered)));
    let star = spot_of_kind(Kind::Free, b(0.0, 0.0, 10.0, 10.0), "Recommended");
    let far = tip_of("tip", b(40.0, 40.0, 44.0, 42.0));
    clean!(rule7_place(&marks, &[], &star, Some(&far)));
    let dot = spot_of_kind(Kind::Free, b(0.0, 0.0, 10.0, 10.0), "Low");
    reports!(rule7_place(&marks, &[], &dot, Some(&far)));
    let mut preset_dot = target_of_kind(Kind::Free, b(0.0, 0.0, 20.0, 24.0), "Balanced");
    preset_dot.role = AccessibleRole::RadioButton;
    clean!(rule7_place(&marks, &[], &preset_dot, Some(&far)));
    let drawn = Marks {
        words: vec![("Row".to_owned(), b(0.0, 0.0, 10.0, 4.0))],
        controls: vec![("Row".to_owned(), b(60.0, 2.0, 70.0, 8.0))],
        ..Marks::default()
    };
    let row = target_of_kind(Kind::Free, b(0.0, 0.0, 100.0, 20.0), "Row");
    let empty_cover = tip_of("tip", b(20.0, 2.0, 40.0, 8.0));
    clean!(rule7_place(&drawn, &[], &row, Some(&empty_cover)));
    let drawn_cover = tip_of("tip", b(60.0, 2.0, 72.0, 8.0));
    reports!(rule7_place(&drawn, &[], &row, Some(&drawn_cover)));
    let remove = target_of_kind(Kind::RightEnd, b(80.0, 0.0, 100.0, 20.0), "Remove");
    let above = tip_of("Remove", b(84.0, -15.0, 96.0, -3.0));
    clean!(rule7_place(&marks, &[], &remove, Some(&above)));
    let far_above = tip_of("Remove", b(84.0, -40.0, 96.0, -28.0));
    reports!(rule7_place(&marks, &[], &remove, Some(&far_above)));
    let covered_a = Answer {
        tip_box: Some(b(9.0, 9.0, 12.0, 12.0)),
        ..answer_at("centre", &out)
    };
    let covered_b = Answer {
        tip_box: Some(b(9.0, 9.0, 12.0, 12.0)),
        ..answer_at("top left", &rest)
    };
    let free_part = [Part {
        name: "control",
        expect: Expect::Free,
    }];
    clean!(rule4_answer(
        &rest,
        &[covered_a, covered_b],
        &free_part,
        &[b(0.0, 0.0, 12.0, 12.0)],
        &moving,
        true,
        false
    ));
    let open_a = Answer {
        tip_box: None,
        ..answer_at("centre", &out)
    };
    let open_b = Answer {
        tip_box: None,
        ..answer_at("top left", &rest)
    };
    reports!(rule4_answer(
        &rest,
        &[open_a, open_b],
        &free_part,
        &[b(0.0, 0.0, 12.0, 12.0)],
        &moving,
        true,
        false
    ));
    let heading = Marks {
        words: vec![("GRAPHICS".to_owned(), b(0.0, 10.0, 10.0, 14.0))],
        ..Marks::default()
    };
    let tile = target_of_kind(Kind::Tiles, b(0.0, 0.0, 10.0, 6.0), "Sound");
    let across = tip_of("Sound", b(0.0, 10.0, 10.0, 14.0));
    clean!(rule7_place(&heading, &[], &tile, Some(&across)));
    let sentence = Marks {
        words: vec![("The folder is gone.".to_owned(), b(2.0, 12.0, 30.0, 14.0))],
        ..Marks::default()
    };
    let below = tip_of("/mnt/a/very/long/path", b(0.0, 40.0, 40.0, 50.0));
    reports!(rule7_place(&Marks::default(), &[], &slot, Some(&below)));
    clean!(rule7_place(&sentence, &[], &slot, Some(&below)));
}
#[test]
fn exceptions_match_state_control_rule_or_every_state_and_one_unused_fails() {
    let list = [
        Exception {
            state: "play-ready",
            control: "Play",
            rule: 1,
            reason: "seen once",
        },
        Exception {
            state: "*",
            control: "Sound",
            rule: 4,
            reason: "everywhere",
        },
    ];
    let mut used = [false; 2];
    assert!(excuse(&list, "play-ready", "Play", 1, &mut used).is_some());
    assert_eq!(used, [true, false]);
    assert!(excuse(&list, "play-ready", "Play", 2, &mut used).is_none());
    assert!(excuse(&list, "play-other", "Sound", 4, &mut used).is_some());
    assert_eq!(used, [true, true]);
    let unused = unused_exceptions(&list, &["play-ready"], &[true, false]);
    assert_eq!(unused.len(), 1, "{unused:?}");
    let no_unused = unused_exceptions(&list, &["play-other"], &[false, true]);
    assert!(no_unused.is_empty(), "{no_unused:?}");
    let names: Vec<String> = [
        play_states(),
        settings_states(),
        graphics_states(),
        proton_states(),
        tabs_states(),
        sources_states(),
        logs_states(),
        places_states("builds"),
        places_states("mods"),
        places_states("saves"),
        question_states(),
    ]
    .into_iter()
    .flat_map(|list| list.into_iter().map(|s| s.name))
    .collect();
    for e in EXCEPTIONS {
        assert!(!e.control.is_empty(), "{e:?}");
        assert!((1..=7).contains(&e.rule), "{e:?}");
        assert!(!e.reason.is_empty(), "{e:?}");
        assert!(
            e.state == "*" || names.iter().any(|name| name.as_str() == e.state),
            "exception {:?} names no walked state",
            e.state
        );
    }
}
