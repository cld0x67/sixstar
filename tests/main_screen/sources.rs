//! The Sources page, the permanent line while a larp repository is set, the larp's card on Play
//! and its offer and source on Updates, at both window sizes.

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use sixstar::engine::state::SourcePart;
use sixstar::ui::{
    BuildCard, BuildOffer, BuildRef, BuildSource, Builds, Event, Offered, Page, Platform,
    SaveState, SavesPage, Screen, Section, SourceKind, SourceRow, SourceSettings, Spot, Stage,
};
use slint::platform::Key;

use crate::common::Picture;
use crate::common::screens::{self, SIZES};
use crate::common::tree::{self, Edges};
use crate::look::lowest_contrast;
use crate::opened::Opened;

const OFFICIAL_LINE: &str = "Checked against SixStar's signed list.";
const MARK: &str = "The game's larp comes from a source SixStar doesn't check.";
const NOT_DOWNLOADED: &str = "Not downloaded yet";
const WARNING_TITLE: &str = "Use this larp source?";
const LINK_REFUSED: &str = "That isn't a repository link. Use one like https://host/owner/name.";
const LINK_EXAMPLE: &str = "A repository link, like https://host/owner/name.";
const HEADING_LINK: &str = "WHERE LARP COMES FROM";
const HEADING_DOWNLOADS: &str = "DOWNLOAD ADDRESSES";
const OFFICIAL_PART: &str = "larp (official)";
const OFFICIAL_PART_LINE: &str = "The official larp's download addresses.";
const ADDRESS_REFUSED: &str = "That isn't a web address. Use one that starts with https://.";
const HOST_REFUSED: &str = "A list host must be an https address ending in /.";
const UNREACHABLE: &str = "forge.example is unreachable. Check your network, then try again.";
const OFFER_NOTES: &str = "The larp you have keeps working until the new one is installed.";
const OFFER_SENTENCE: &str =
    "A new version of larp from forge.example/maker/larp is available (v1.3.2)! Install update?";
const GET_IT: &str = "GET IT 96\u{a0}MB";
const GET_IT_NAME: &str = "Get larp v1.3.2 from your repository";
const CANCEL_LINK: &str = "Cancel the download of larp v1.3.2";
const UPDATES_SOURCE: &str = "From forge.example/maker/larp";
const LINK_NAME: &str = "larp (forge.example/maker)";
const LINK_LINE: &str = "Not checked against SixStar's signed list.";
const DAMAGED: &str = "v1.3.1 · files missing or changed";
const DAMAGED_CARD: &str = "v1.3.1 · Installed · files missing or changed";
const ERROR: [u8; 3] = [0xFE, 0xC4, 0xD7];
const BODY: [u8; 3] = [0xE1, 0xDE, 0xE0];
const PLAY_NOT_INSTALLED: &str =
    "The larp from forge.example/maker/larp isn't installed yet. Install it on the Builds page.";
const CANCELLED_FIRST: &str =
    "The download of larp (forge.example/maker/larp) was cancelled. Nothing is installed yet.";
const FIRST_OFFER: &str = "larp from forge.example/maker/larp is available (v1.3.1)!";
const FIRST_GET_IT_NAME: &str = "Get larp v1.3.1 from your repository";
const FIRST_CANCEL_NAME: &str = "Cancel the download of larp v1.3.1";
const LAST_CHECKED: &str = "Last checked just now.";

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("w13")
        .join("sources");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn save(picture: &Picture, name: &str, (width, height): (u16, u16)) {
    picture.write(&pictures().join(format!("{name}-{width}x{height}.ppm")));
}

/// A window of its own: one headless window lives on one thread for good.
fn on_its_thread(run: impl FnOnce() + Send + 'static) {
    if let Err(panic) = thread::spawn(run).join() {
        std::panic::resume_unwind(panic);
    }
}

fn assert_clean(opened: &Opened, picture: &Picture, what: &str) {
    opened.assert_tidy_in_view_cutting(what, |text| text.text.starts_with("https://"));
    let texts = opened.texts();
    for (index, text) in texts.iter().enumerate() {
        if text.is_clipped
            || text.edges.left < 0.0
            || text.edges.top < 0.0
            || text.edges.right > picture.width as f32
            || text.edges.bottom > picture.height as f32
            || text.ink.left < 0.0
            || text.ink.top < 0.0
            || text.ink.right > picture.width as f32
            || text.ink.bottom > picture.height as f32
        {
            continue;
        }
        let contrast = lowest_contrast(opened, picture, &texts, index);
        assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
    }
}

fn sample_row(kind: SourceKind, name: &str, official: &[&str]) -> SourceRow {
    SourceRow {
        kind,
        name: name.to_owned(),
        added: Vec::new(),
        official: official
            .iter()
            .map(|address| (*address).to_owned())
            .collect(),
    }
}

fn rows() -> Vec<SourceRow> {
    let larp = sample_row(
        SourceKind::Larp,
        "larp (official)",
        &["https://downloads.example/larp/larp-1.3.1-linux-linux-FULL.zip"],
    );
    let proton = sample_row(
        SourceKind::Proton,
        "Proton",
        &["https://downloads.example/proton/GE-Proton11-19-x86_64.tar.gz"],
    );
    let umu = sample_row(
        SourceKind::Umu,
        "umu",
        &["https://downloads.example/umu/umu-launcher-1.4.4-zipapp.tar"],
    );
    let runtime = sample_row(
        SourceKind::Runtime,
        "umu's runtime",
        &["https://downloads.example/runtime/SteamLinuxRuntime_4.tar.xz"],
    );
    let sdl3 = sample_row(
        SourceKind::Sdl3,
        "SDL3.dll",
        &["https://downloads.example/sdl/SDL3-3.4.22-win32-x64.zip"],
    );
    let compiler = sample_row(
        SourceKind::D3dCompiler,
        "d3dcompiler_47.dll",
        &["https://downloads.example/sdk/d3dcompiler_47.cab"],
    );
    let hosts = sample_row(
        SourceKind::Hosts,
        "List hosts",
        &["https://list.example/sixstar/list/"],
    );
    if Platform::THIS == Platform::Linux {
        vec![larp, proton, umu, runtime, sdl3, compiler, hosts]
    } else {
        vec![larp, sdl3, compiler, hosts]
    }
}

fn sources(settings: SourceSettings) -> Screen {
    let mut screen = screens::settings(Section::Sources);
    screen.more.sources = settings;
    screen
}

fn official_screen() -> Screen {
    sources(SourceSettings {
        repository: None,
        line: OFFICIAL_LINE.to_owned(),
        problem: None,
        rows: rows(),
        changed: false,
        unchecked: false,
        locked: None,
    })
}

fn link_screen() -> Screen {
    let mut rows = rows();
    let proton = rows
        .iter_mut()
        .find(|row| row.kind == SourceKind::Proton)
        .expect("the Proton row");
    proton.added = vec![
        "https://mirror.example/proton/extra-one.tar.gz".to_owned(),
        "https://mirror.example/proton/extra-two.tar.gz".to_owned(),
    ];
    let hosts = rows
        .iter_mut()
        .find(|row| row.kind == SourceKind::Hosts)
        .expect("the list hosts row");
    hosts.added = vec!["https://hosts.example/list/".to_owned()];
    sources(SourceSettings {
        repository: Some("https://forge.example/maker/larp".to_owned()),
        line: "v1.3.1 installed".to_owned(),
        problem: None,
        rows,
        changed: true,
        unchecked: true,
        locked: None,
    })
}

fn unreachable_screen() -> Screen {
    sources(SourceSettings {
        repository: Some("https://forge.example/maker/larp".to_owned()),
        line: NOT_DOWNLOADED.to_owned(),
        problem: Some(UNREACHABLE.to_owned()),
        rows: rows(),
        changed: true,
        unchecked: true,
        locked: None,
    })
}

fn play_with_link(sandbox_off: bool) -> Screen {
    let mut screen = screens::found();
    screen.more.sources = link_screen().more.sources;
    screen.more.advanced.sandbox_off = sandbox_off;
    screen.builds = Builds {
        cards: vec![BuildCard {
            id: BuildRef::Official,
            name: LINK_NAME.to_owned(),
            line: LINK_LINE.to_owned(),
            source: BuildSource::Link,
            version: Some("v1.3.1".to_owned()),
            installed: true,
            offer: Some(BuildOffer {
                version: "v1.3.2".to_owned(),
                size: 96 << 20,
                repair: false,
                changed: false,
            }),
            ask_first: false,
            work: None,
            problem: None,
        }],
        consents: vec!["link-consent".to_owned()],
        chosen: 0,
        sheet: false,
        unavailable: None,
        checking: false,
        busy: false,
        hidden_work: None,
    };
    screen
}

/// The Builds page with the link's card in the given state.
fn link_build_page(installed: bool, offer: bool, ask_first: bool) -> Screen {
    let mut screen = play_with_link(false);
    screen.page = Page::Builds;
    let card = &mut screen.builds.cards[0];
    card.installed = installed;
    card.version = installed.then(|| "v1.3.1".to_owned());
    card.offer = offer.then(|| BuildOffer {
        version: "v1.3.2".to_owned(),
        size: 96 << 20,
        repair: false,
        changed: false,
    });
    card.ask_first = ask_first;
    screen
}

fn updates_with_offer(offer: Option<sixstar::ui::Offer>) -> Screen {
    let mut screen = screens::settings(Section::Updates);
    screen.more.sources = link_screen().more.sources;
    screen.more.updates.larp = Some("v1.3.1".to_owned());
    screen.more.updates.larp_source = Some(UPDATES_SOURCE.to_owned());
    screen.more.updates.changed = false;
    screen.more.updates.offers = offer.into_iter().collect();
    screen
}

fn custom_offer() -> sixstar::ui::Offer {
    sixstar::ui::Offer {
        what: Offered::Larp,
        version: "v1.3.2".to_owned(),
        sentence: OFFER_SENTENCE.to_owned(),
        notes: OFFER_NOTES.to_owned(),
        size: 96 << 20,
        waits: false,
        cancels: false,
        source_larp: true,
        problem: None,
    }
}

/// The Sources page shows the official addresses, the person's addresses above them, and the
/// source in use; every control reports its event.
#[test]
fn the_page_shows_its_sources_and_every_control_reports() {
    let opened = Opened::new(&official_screen(), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        scroll_to_top(&opened);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "sources-untouched", (width, height));
        opened.text(HEADING_LINK);
        opened.text("larp source: Official");
        opened.text(OFFICIAL_LINE);
        opened.text(LINK_EXAMPLE);
        assert_clean(&opened, &picture, &what);
        scroll_to_text(&opened, HEADING_DOWNLOADS);
        opened.text(HEADING_DOWNLOADS);
        scroll_to_text(&opened, OFFICIAL_PART);
        opened.text(OFFICIAL_PART);
        opened.text(OFFICIAL_PART_LINE);
        for name in [
            "Add larp (official)",
            "Add Proton",
            "Add umu",
            "Add umu's runtime",
            "Add SDL3.dll",
            "Add d3dcompiler_47.dll",
            "Add List hosts",
        ] {
            scroll_to_control(&opened, name);
            assert!(opened.control(name).enabled, "{what}: {name}");
        }
        scroll_to_control(&opened, "Add List hosts");
        assert!(
            opened
                .controls()
                .iter()
                .all(|control| control.name != "Reset sources"),
            "{what}: a reset with nothing changed"
        );
    }

    // With two addresses, a host and a link in use: the person's entries stand above the
    // official ones, each with its own REMOVE, and USE OFFICIAL goes back.
    opened.display(&link_screen());
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        scroll_to_top(&opened);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "sources-added", (width, height));
        opened.text("larp source: forge.example/maker/larp");
        opened.text("v1.3.1 installed");
        assert_clean(&opened, &picture, &what);
        let (one, two) = (
            "Remove https://mirror.example/proton/extra-one.tar.gz from Proton",
            "Remove https://mirror.example/proton/extra-two.tar.gz from Proton",
        );
        scroll_to_control(&opened, two);
        let remove_one = opened.control(one);
        let remove_two = opened.control(two);
        assert!(
            remove_one.edges.top < remove_two.edges.top,
            "{what}: order kept"
        );
        assert!(
            remove_two.edges.top - remove_one.edges.bottom >= 8.0,
            "{what}: REMOVE buttons touch: {:?} {:?}",
            remove_one.edges,
            remove_two.edges
        );
        // The official address of Proton stands under the two added ones.
        let official = opened
            .texts()
            .into_iter()
            .find(|text| {
                text.text
                    .contains("downloads.example/proton/GE-Proton11-19")
            })
            .or_else(|| {
                opened
                    .texts()
                    .into_iter()
                    .find(|text| text.text == "GE-Proton11-19-x86_64.tar.gz")
            })
            .expect("the official Proton address");
        assert!(official.edges.top > remove_two.edges.top, "{what}");
        scroll_to_control(
            &opened,
            "Remove https://hosts.example/list/ from List hosts",
        );
        scroll_to_control(&opened, "Reset sources");
        assert!(opened.control("Reset sources").enabled, "{what}");
    }
    scroll_to_top(&opened);
    opened
        .headless
        .click(opened.control("Use the official larp").edges.centre());
    assert_eq!(opened.events(), [Event::ClearLarpSource]);
    scroll_to_control(&opened, "Reset sources");
    opened
        .headless
        .click(opened.control("Reset sources").edges.centre());
    assert_eq!(opened.events(), [Event::Recommended(Section::Sources)]);
    scroll_to_control(
        &opened,
        "Remove https://mirror.example/proton/extra-one.tar.gz from Proton",
    );
    opened.headless.click(
        opened
            .control("Remove https://mirror.example/proton/extra-one.tar.gz from Proton")
            .edges
            .centre(),
    );
    assert_eq!(
        opened.events(),
        [Event::RemoveSourceAddress(
            SourcePart::Proton,
            "https://mirror.example/proton/extra-one.tar.gz".to_owned()
        )]
    );
    scroll_to_control(
        &opened,
        "Remove https://hosts.example/list/ from List hosts",
    );
    opened.headless.click(
        opened
            .control("Remove https://hosts.example/list/ from List hosts")
            .edges
            .centre(),
    );
    assert_eq!(
        opened.events(),
        [Event::RemoveSourceHost(
            "https://hosts.example/list/".to_owned()
        )]
    );

    // A change that could not be saved says so beside its row.
    scroll_to_top(&opened);
    let mut unsaved = link_screen();
    unsaved.more.unsaved = Some(Spot::SourcePart(SourcePart::Proton));
    opened.display(&unsaved);
    let sentence = opened
        .texts()
        .into_iter()
        .find(|text| text.text == "Couldn't save changes.")
        .expect("the unsaved sentence beside the row");
    let proton_row = opened
        .texts()
        .into_iter()
        .find(|text| text.text == "Proton")
        .expect("the Proton row");
    assert!(sentence.edges.top > proton_row.edges.top);
    opened.assert_tidy_in_view("unsaved source row");

    // A problem and the unsaved sentence show as two lines, never with a replacement letter
    // between them.
    let mut both = link_screen();
    both.more.sources.problem = Some(UNREACHABLE.to_owned());
    both.more.unsaved = Some(Spot::LarpSource);
    opened.display(&both);
    let problem = opened
        .texts()
        .into_iter()
        .find(|text| text.text.contains(UNREACHABLE))
        .expect("the problem and the unsaved sentence");
    assert!(
        problem.text.contains("Couldn't save changes."),
        "{}",
        problem.text
    );
    assert!(!problem.text.contains('\u{fffd}'), "{}", problem.text);
}

/// The scrolling box of the Settings page.
fn view_box(opened: &Opened) -> Edges {
    tree::scroll_boxes(&opened.window)
        .into_iter()
        .max_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
        .expect("the page's scroll box")
}

/// Scrolls the Settings page from its top until the control of `name` lies wholly in its view.
fn scroll_to_control(opened: &Opened, name: &str) {
    scroll_to_top(opened);
    for _ in 0..80 {
        if let Some(node) = opened.controls().into_iter().find(|node| node.name == name) {
            let view = view_box(opened);
            if view.top <= node.edges.top && node.edges.bottom <= view.bottom {
                return;
            }
        }
        let view = view_box(opened);
        opened.headless.scroll(view.centre(), -220.0);
    }
    panic!("{name} never came wholly into view");
}

/// Scrolls the Settings page until the text lies in its view.
fn scroll_to_text(opened: &Opened, text: &str) {
    for _ in 0..80 {
        let view = view_box(opened);
        if opened
            .texts()
            .into_iter()
            .any(|drawn| drawn.text == text && view.contains(drawn.edges))
        {
            return;
        }
        opened.headless.scroll(view.centre(), -220.0);
    }
    panic!("{text} never came into view");
}

fn scroll_to_top(opened: &Opened) {
    for _ in 0..24 {
        let view = view_box(opened);
        opened.headless.scroll(view.centre(), 400.0);
    }
    opened.settle();
}

/// Replaces the text of a field the way a person does: clears it and types `text`.
fn replace_field(opened: &Opened, name: &str, text: &str) {
    let node = opened.field(name);
    opened
        .headless
        .click((node.edges.right - 20.0, node.edges.centre().1));
    let old = opened.field(name).value;
    for _ in 0..old.chars().count() {
        opened.headless.press(Key::Backspace);
    }
    opened.headless.type_text(text);
    assert_eq!(opened.field(name).value, text, "{name}");
}

/// A link opens the warning before anything is saved or asked; an invalid link is refused beside
/// its field; an invalid address or host is refused beside the open field; a valid one reports.
#[test]
fn the_link_addresses_and_hosts_refuse_bad_input_and_report_good_input() {
    let opened = Opened::new(&official_screen(), SIZES[0]);
    opened.text(LINK_EXAMPLE);
    // A link that is no repository is refused beside the field, with no question and no event.
    replace_field(
        &opened,
        "Larp repository link",
        "https://forge.example/only-owner",
    );
    assert!(
        !opened.words().iter().any(|word| word == LINK_EXAMPLE),
        "the example goes once a link is typed"
    );
    opened
        .headless
        .click(opened.control("Use this larp source").edges.centre());
    opened.text(LINK_REFUSED);
    assert!(
        !opened.words().iter().any(|word| word == WARNING_TITLE),
        "refused link asks no question"
    );
    assert_eq!(opened.events(), []);
    let picture = opened.headless.picture(SIZES[0].0, SIZES[0].1);
    save(&picture, "sources-add-refused", SIZES[0]);

    // A valid link opens the warning with the repository named and Cancel focused.
    opened.display(&official_screen());
    replace_field(
        &opened,
        "Larp repository link",
        "https://forge.example/maker/larp",
    );
    opened
        .headless
        .click(opened.control("Use this larp source").edges.centre());
    opened.text(WARNING_TITLE);
    let warning = opened
        .texts()
        .into_iter()
        .find(|text| {
            text.text
                .starts_with("The larp from forge.example/maker/larp")
        })
        .expect("the warning names the repository");
    assert!(
        warning
            .text
            .contains("isn't checked against SixStar's signed list")
    );
    assert!(warning.text.contains("inside the sandbox"));
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    assert_eq!(opened.events(), []);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "sources-warning", (width, height));
        opened.assert_tidy_in_view(&format!("warning at {width}x{height}"));
    }
    // Escape saves nothing and leaves the old source.
    opened.headless.press(Key::Escape);
    opened.settle();
    assert_eq!(opened.events(), []);
    assert!(!opened.words().iter().any(|word| word == WARNING_TITLE));

    // USE asks again and the answer saves the normalized link.
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.display(&official_screen());
    replace_field(
        &opened,
        "Larp repository link",
        "https://Forge.Example/maker/larp.git/",
    );
    opened
        .headless
        .click(opened.control("Use this larp source").edges.centre());
    opened.text(WARNING_TITLE);
    opened
        .headless
        .click(opened.control("Use this larp source").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::UseLarpSource(
            "https://forge.example/maker/larp".into()
        )]
    );

    // An address that is no https address is refused beside its open field; Enter saves a good
    // one and closes the field.
    opened.display(&official_screen());
    opened
        .headless
        .click(opened.control("Add Proton").edges.centre());
    assert_eq!(opened.focused().as_deref(), Some("Address for Proton"));
    opened
        .headless
        .type_text("http://mirror.example/extra.tar.gz");
    opened.headless.press(Key::Return);
    opened.text(ADDRESS_REFUSED);
    assert_eq!(opened.events(), []);
    let picture = opened.headless.picture(SIZES[0].0, SIZES[0].1);
    save(&picture, "sources-field-refused", SIZES[0]);
    opened.headless.press(Key::Escape);
    assert_eq!(opened.focused().as_deref(), Some("Add Proton"));
    assert!(!opened.words().iter().any(|word| word == ADDRESS_REFUSED));

    opened
        .headless
        .click(opened.control("Add Proton").edges.centre());
    opened
        .headless
        .type_text("https://mirror.example/extra.tar.gz");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::AddSourceAddress(
            SourcePart::Proton,
            "https://mirror.example/extra.tar.gz".into()
        )]
    );
    assert_eq!(opened.focused().as_deref(), Some("Add Proton"));

    // The list hosts take only an https base ending in `/`.
    scroll_to_control(&opened, "Add List hosts");
    opened
        .headless
        .click(opened.control("Add List hosts").edges.centre());
    assert_eq!(opened.focused().as_deref(), Some("List host"));
    opened.headless.type_text("https://hosts.example");
    opened.headless.press(Key::Return);
    let refused = opened.text(HOST_REFUSED);
    assert!(
        !refused.is_clipped,
        "the host refusal is cut off by the page's box: {refused:?}"
    );
    assert_eq!(opened.events(), []);
    opened.headless.press(Key::Escape);
    opened
        .headless
        .click(opened.control("Add List hosts").edges.centre());
    opened.headless.type_text("https://hosts.example/list/");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::AddSourceHost("https://hosts.example/list/".into())]
    );

    // With the sandbox off, the warning says the files run without it.
    let mut bare = official_screen();
    bare.more.advanced.sandbox_off = true;
    opened.display(&bare);
    opened.events();
    scroll_to_top(&opened);
    replace_field(
        &opened,
        "Larp repository link",
        "https://forge.example/maker/larp",
    );
    opened
        .headless
        .click(opened.control("Use this larp source").edges.centre());
    let warning = opened
        .texts()
        .into_iter()
        .find(|text| {
            text.text
                .starts_with("The larp from forge.example/maker/larp")
        })
        .expect("the warning with the sandbox off");
    assert!(
        warning.text.contains("without the sandbox"),
        "{}",
        warning.text
    );
    assert!(
        !warning.text.contains("inside the sandbox"),
        "{}",
        warning.text
    );
    opened.headless.press(Key::Escape);
    opened.settle();
    assert_eq!(opened.events(), []);
}

/// While the settings are not this window's, the page says so with the window's sentence and
/// every control of the page is locked.
#[test]
fn the_page_locks_while_another_window_or_a_game_holds_the_settings() {
    let note = "Another SixStar window is already open.";
    let mut screen = link_screen();
    screen.more.sources.locked = Some(note.to_owned());
    let opened = Opened::new(&screen, SIZES[0]);
    opened.text(note);
    opened.assert_tidy_in_view("sources locked");
    // The field takes no text, and the controls beside it do nothing.
    let field = opened.field("Larp repository link");
    opened.headless.click(field.edges.centre());
    opened
        .headless
        .type_text("https://forge.example/maker/larp");
    assert_eq!(opened.field("Larp repository link").value, "");
    assert!(!opened.control("Use this larp source").enabled);
    assert!(!opened.control("Use the official larp").enabled);
    assert!(!opened.control("Add larp (official)").enabled);
    scroll_to_control(
        &opened,
        "Remove https://mirror.example/proton/extra-one.tar.gz from Proton",
    );
    assert!(
        !opened
            .control("Remove https://mirror.example/proton/extra-one.tar.gz from Proton")
            .enabled
    );
    scroll_to_control(&opened, "Reset sources");
    assert!(!opened.control("Reset sources").enabled);
    opened
        .headless
        .click(opened.control("Reset sources").edges.centre());
    assert!(opened.events().is_empty(), "a locked page reports nothing");
    assert!(
        !opened.words().iter().any(|word| word == WARNING_TITLE),
        "a locked page asks nothing"
    );
}

/// A long address keeps to one line, cut in its middle with its end kept, shows whole under the
/// pointer and with the keyboard on its row, and breaks no layout with 400 characters or letters
/// outside ASCII.
#[test]
fn a_long_address_is_cut_in_the_middle_and_can_be_read_whole() {
    let long = format!(
        "https://mirror.example/{}/larp-extra.tar.gz",
        "a".repeat(360)
    );
    let unicode = "https://mirror.example/ünïcödé/larp-éxtra-ünicode-ファイル.tar.gz";
    let mut screen = official_screen();
    let proton = screen
        .more
        .sources
        .rows
        .iter_mut()
        .find(|row| row.kind == SourceKind::Proton)
        .expect("the Proton row");
    proton.added = vec![long.clone(), unicode.to_owned()];
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let words = opened.words();
        assert!(
            !words.iter().any(|word| word == &long),
            "{what}: the long address stands whole"
        );
        assert!(
            words.iter().any(|word| word.ends_with("larp-extra.tar.gz")),
            "{what}: the end of the address is gone: {words:?}"
        );
        assert!(
            opened
                .nodes()
                .iter()
                .any(|node| node.name == format!("Remove {long} from Proton")),
            "{what}: a screen reader cannot read the whole address"
        );
        opened.assert_tidy_in_view_cutting(&what, |text| text.text.starts_with("https://"));
        // With the keyboard on REMOVE, the whole address stands under the shortened line.
        opened.clear_focus();
        opened.tab_to(&format!("Remove {long} from Proton"));
        assert!(
            opened.words().iter().any(|word| word == &long),
            "{what}: the whole address is not shown with the keyboard on its row"
        );
        opened.assert_tidy_in_view_cutting(&what, |text| text.text.starts_with("https://"));
        opened.clear_focus();
        opened.settle();
        assert!(
            !opened.words().iter().any(|word| word == &long),
            "{what}: the whole address stays after the keyboard left"
        );
    }
    // Under the pointer it stands whole too.
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let piece = opened
        .texts()
        .into_iter()
        .find(|text| text.text.starts_with("https://mirror.example/aaaa"))
        .expect("the shortened start of the long address");
    opened.headless.point_at(piece.edges.centre());
    opened.settle();
    assert!(opened.words().iter().any(|word| word == &long));
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert!(!opened.words().iter().any(|word| word == &long));

    // An official address too long for its row is read whole with the keyboard on its line.
    let mut official = official_screen();
    let proton = official
        .more
        .sources
        .rows
        .iter_mut()
        .find(|row| row.kind == SourceKind::Proton)
        .expect("the Proton row");
    proton.official = vec![long.clone()];
    opened.display(&official);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        assert!(
            !opened.words().iter().any(|word| word == &long),
            "{what}: the official address stands whole"
        );
        scroll_to_text(&opened, HEADING_DOWNLOADS);
        opened.tab_to(&long);
        assert!(
            opened.words().iter().any(|word| word == &long),
            "{what}: the keyboard cannot read the official address whole"
        );
        opened.assert_tidy_in_view_cutting(&what, |text| text.text.starts_with("https://"));
        opened.clear_focus();
        opened.settle();
        assert!(
            !opened.words().iter().any(|word| word == &long),
            "{what}: the whole official address stays after the keyboard left"
        );
    }
}

/// While a larp repository link is set, a permanent line stands on every page, under the
/// sandbox-off line when both show, and goes when the official larp is back.
#[test]
fn the_permanent_line_stands_on_every_page_and_under_the_sandbox_line() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (name, page) in [
        ("play", Page::Main),
        ("builds", Page::Builds),
        ("updates", Page::Settings(Section::Updates)),
        ("sources", Page::Settings(Section::Sources)),
    ] {
        for (width, height) in SIZES {
            let what = format!("{name} at {width}x{height}");
            let mut screen = play_with_link(false);
            screen.page = page;
            opened.display(&screen);
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let line = opened.text(MARK);
            assert_eq!(line.color, [0xF9; 3], "{what}");
            // It has nothing to close it: every control stays off it.
            for control in opened.controls().into_iter().chain(opened.places()) {
                assert!(
                    !control.edges.overlaps(line.edges),
                    "{what}: {} on the line",
                    control.name
                );
            }
            if name == "play" {
                let picture = opened.headless.picture(width, height);
                save(&picture, "play-source-card", (width, height));
                assert_clean(&opened, &picture, &what);
            } else {
                let picture = opened.headless.picture(width, height);
                assert_clean(&opened, &picture, &what);
            }
            // Back to the official larp, the line is gone.
            let mut official = screen;
            official.more.sources.repository = None;
            official.more.sources.unchecked = false;
            opened.display(&official);
            assert!(
                !opened.words().iter().any(|word| word == MARK),
                "{what}: the line stays after the official larp is back"
            );
        }
    }

    // A link the next start does not use carries no line: the page decides by the next start,
    // never by a saved link alone.
    let mut unused = play_with_link(false);
    unused.more.sources.unchecked = false;
    opened.display(&unused);
    assert!(
        !opened.words().iter().any(|word| word == MARK),
        "a link no start uses carries no permanent line"
    );

    // With the sandbox off too, the sandbox's line comes first and the page moves below both.
    let mut both = play_with_link(true);
    both.page = Page::Settings(Section::Updates);
    opened.display(&both);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        save(&picture, "play-both-marks", (width, height));
        let sandbox = opened.text("Sandbox off: the game can read and change all your files.");
        let mark = opened.text(MARK);
        assert!(
            sandbox.edges.top < mark.edges.top,
            "{width}x{height}: under the sandbox line"
        );
        assert_clean(&opened, &picture, &format!("both at {width}x{height}"));
    }
}

/// Play's larp card names the link's host and owner instead of "official"; its install and remove
/// controls ask their questions and report.
#[test]
fn plays_larp_card_names_the_link_and_its_controls_report() {
    on_its_thread(|| {
        let opened = Opened::new(&play_with_link(false), SIZES[0]);
        for (width, height) in SIZES {
            let what = format!("{width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let picture = opened.headless.picture(width, height);
            save(&picture, "play-source-card", (width, height));
            opened.text(LINK_NAME);
            opened.text("v1.3.1 · Installed");
            assert!(
                !opened.words().iter().any(|word| word == "larp (official)"),
                "{what}: the link's larp is called official"
            );
            assert_clean(&opened, &picture, &what);
        }
    });

    // On the Builds page its INSTALL and REMOVE controls work and ask first when needed.
    on_its_thread(|| {
        let opened = Opened::new(&link_build_page(false, true, false), SIZES[0]);
        let install = opened.control("Install larp (forge.example/maker)");
        assert!(install.enabled);
        assert!(
            opened
                .words()
                .iter()
                .any(|word| word == "INSTALL 96\u{a0}MB")
        );
        opened.headless.click(
            opened
                .control("Install larp (forge.example/maker)")
                .edges
                .centre(),
        );
        assert_eq!(
            opened.events(),
            [Event::InstallBuild(
                BuildRef::Official,
                "link-consent".to_owned(),
                false
            )]
        );
        // A link whose warning is not answered yet asks first, with Cancel focused.
        opened.display(&link_build_page(false, true, true));
        opened.headless.click(
            opened
                .control("Install larp (forge.example/maker)")
                .edges
                .centre(),
        );
        let question = "SixStar doesn't check larp (forge.example/maker): it comes straight from \
                        its maker. Install it?";
        opened.text(question);
        assert_eq!(opened.focused().as_deref(), Some("Cancel"));
        opened
            .headless
            .click(opened.control("Install").edges.centre());
        assert_eq!(
            opened.events(),
            [Event::InstallBuild(
                BuildRef::Official,
                "link-consent".to_owned(),
                true
            )]
        );
    });

    // REMOVE asks once with Cancel focused; only its answer removes.
    on_its_thread(|| {
        let opened = Opened::new(&link_build_page(true, false, false), SIZES[0]);
        opened.headless.click(
            opened
                .control("Remove larp (forge.example/maker)")
                .edges
                .centre(),
        );
        opened.text("Remove larp (forge.example/maker)? Your saves and the other builds stay.");
        assert_eq!(opened.focused().as_deref(), Some("Cancel"));
        opened.headless.press(Key::Escape);
        assert_eq!(opened.events(), []);
        opened.headless.click(
            opened
                .control("Remove larp (forge.example/maker)")
                .edges
                .centre(),
        );
        opened
            .headless
            .click(opened.control("Remove").edges.centre());
        assert_eq!(
            opened.events(),
            [Event::RemoveBuild(
                BuildRef::Official,
                "link-consent".to_owned()
            )]
        );
    });
}

/// F3: the link's card on the Builds page says a damaged larp's files are missing or changed and
/// offers INSTALL to repair it, while the file its maker changed under the installed version is
/// an UPDATE and says so.
#[test]
fn link_build_cards_say_whether_the_larp_is_damaged_or_changed_by_its_maker() {
    fn offer(repair: bool, changed: bool) -> BuildOffer {
        BuildOffer {
            version: "v1.3.1".to_owned(),
            size: 96 << 20,
            repair,
            changed,
        }
    }
    on_its_thread(|| {
        let mut screen = link_build_page(true, true, false);
        screen.builds.cards[0].offer = Some(offer(true, false));
        let opened = Opened::new(&screen, SIZES[0]);
        for (width, height) in SIZES {
            let what = format!("{width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let picture = opened.headless.picture(width, height);
            save(&picture, "link-card-damaged-repair", (width, height));
            let detail = opened.text(DAMAGED_CARD);
            assert!(
                detail.edges.right <= picture.width as f32 && detail.edges.left >= 0.0,
                "{what}: {detail:?}"
            );
            let install = opened.control("Install larp (forge.example/maker)");
            assert!(install.enabled, "{what}");
            assert!(
                opened
                    .words()
                    .iter()
                    .any(|word| word == "INSTALL 96\u{a0}MB"),
                "{what}: {:?}",
                opened.words()
            );
            opened.assert_tidy_in_view(&what);
        }
    });
    on_its_thread(|| {
        let mut screen = link_build_page(true, true, false);
        screen.builds.cards[0].offer = Some(offer(false, true));
        let opened = Opened::new(&screen, SIZES[0]);
        for (width, height) in SIZES {
            let what = format!("{width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let picture = opened.headless.picture(width, height);
            save(&picture, "link-card-changed-file", (width, height));
            let detail = opened
                .texts()
                .into_iter()
                .find(|text| text.text.starts_with("v1.3.1 · Installed · "))
                .expect("the card's state");
            assert!(
                detail.text.contains("maker changed the file"),
                "{what}: {}",
                detail.text
            );
            assert!(
                !detail.text.contains("missing or changed"),
                "{what}: {}",
                detail.text
            );
            assert!(
                detail.edges.right <= picture.width as f32 && detail.edges.left >= 0.0,
                "{what}: {detail:?}"
            );
            let update = opened.control("Update larp (forge.example/maker)");
            assert!(update.enabled, "{what}");
            assert!(
                opened
                    .words()
                    .iter()
                    .any(|word| word == "UPDATE 96\u{a0}MB"),
                "{what}: {:?}",
                opened.words()
            );
            assert!(
                !opened
                    .controls()
                    .iter()
                    .any(|node| node.name == "Install larp (forge.example/maker)"),
                "{what}: an install again is offered for a changed file"
            );
            opened.assert_tidy_in_view(&what);
        }
    });
}

/// F4: a damaged link larp's Sources row says its files are missing or changed, never that it is
/// installed.
#[test]
fn sources_names_a_damaged_larps_files_missing_or_changed() {
    on_its_thread(|| {
        let mut screen = link_screen();
        screen.more.sources.line = DAMAGED.to_owned();
        let opened = Opened::new(&screen, SIZES[0]);
        for (width, height) in SIZES {
            let what = format!("{width}x{height}");
            scroll_to_top(&opened);
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let picture = opened.headless.picture(width, height);
            save(&picture, "sources-damaged", (width, height));
            opened.text(DAMAGED);
            assert!(
                !opened
                    .words()
                    .iter()
                    .any(|word| word.contains("v1.3.1 installed")),
                "{what}: {:?}",
                opened.words()
            );
            assert_clean(&opened, &picture, &what);
        }
    });
}

/// The Updates page names where larp comes from beside its version and offers the link's newer
/// release with its own sentence, its size, progress and Cancel.
#[test]
fn updates_names_the_link_and_offers_its_new_release() {
    let opened = Opened::new(&screens::settings(Section::Updates), SIZES[0]);
    let screen = updates_with_offer(Some(custom_offer()));
    opened.display(&screen);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        scroll_to_control(&opened, GET_IT_NAME);
        let picture = opened.headless.picture(width, height);
        save(&picture, "updates-link-offer", (width, height));
        opened.text("larp");
        opened.text("v1.3.1");
        opened.text(UPDATES_SOURCE);
        opened.text(OFFER_SENTENCE);
        opened.text(OFFER_NOTES);
        let button = opened.control(GET_IT_NAME);
        assert!(button.enabled, "{what}");
        assert!(
            opened.words().iter().any(|word| word == GET_IT),
            "{what}: {:?}",
            opened.words()
        );
        assert_clean(&opened, &picture, &what);
    }
    opened
        .headless
        .click(opened.control(GET_IT_NAME).edges.centre());
    assert_eq!(
        opened.events(),
        [Event::TakeOffer(Offered::Larp, "v1.3.2".to_owned())]
    );

    // Downloading: its progress stands under the sentence and the button stops it.
    let mut downloading = custom_offer();
    downloading.notes = "Downloading: 41%".to_owned();
    downloading.cancels = true;
    opened.display(&updates_with_offer(Some(downloading)));
    scroll_to_text(&opened, "Downloading: 41%");
    opened.text("Downloading: 41%");
    let cancel = opened.control(CANCEL_LINK);
    assert!(cancel.enabled);
    opened.headless.click(cancel.edges.centre());
    assert_eq!(
        opened.events(),
        [Event::TakeOffer(Offered::Larp, "v1.3.2".to_owned())]
    );

    // Taken while a game runs: it waits, with no button.
    let mut waiting = custom_offer();
    waiting.waits = true;
    opened.display(&updates_with_offer(Some(waiting)));
    scroll_to_text(&opened, "Installs after the game ends.");
    opened.text("Installs after the game ends.");
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name == GET_IT_NAME),
        "a waiting offer has no button"
    );

    // A download that failed or was cancelled shows its sentence and keeps the offer.
    let mut failed = custom_offer();
    failed.problem = Some("The download of larp (forge.example/maker/larp) was cancelled. The larp you have keeps working.".to_owned());
    opened.display(&updates_with_offer(Some(failed)));
    let cancelled = "The download of larp (forge.example/maker/larp) was cancelled. The larp you have keeps working.";
    scroll_to_text(&opened, cancelled);
    let line = opened.text(cancelled);
    assert_eq!(line.color, ERROR);
    assert!(opened.control(GET_IT_NAME).enabled);
}

/// A link that cannot be reached says so on Sources and on Updates, and leaves the larp in use
/// working.
#[test]
fn an_unreachable_link_says_so_on_sources_and_updates() {
    on_its_thread(|| {
        let opened = Opened::new(&unreachable_screen(), SIZES[0]);
        let mut updates = screens::settings(Section::Updates);
        updates.more.sources = unreachable_screen().more.sources;
        updates.more.updates.larp = Some("v1.3.1".to_owned());
        updates.more.updates.larp_source = Some(UPDATES_SOURCE.to_owned());
        updates.more.updates.news = Some(UNREACHABLE.to_owned());
        updates.more.updates.offers = Vec::new();
        for (width, height) in SIZES {
            let what = format!("{width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            let picture = opened.headless.picture(width, height);
            save(&picture, "sources-unreachable", (width, height));
            let line = opened.text(UNREACHABLE);
            assert_eq!(line.color, ERROR, "{what}");
            opened.text(NOT_DOWNLOADED);
            opened.control("Use the official larp");
            assert_clean(&opened, &picture, &what);
        }
        opened.display(&updates);
        for (width, height) in SIZES {
            let what = format!("{width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            let picture = opened.headless.picture(width, height);
            opened.text(UNREACHABLE);
            opened.text("v1.3.1");
            opened.text(UPDATES_SOURCE);
            assert_clean(&opened, &picture, &what);
        }
    });
    // The larp in use stays whole and shown in its own colour.
    on_its_thread(|| {
        let opened = Opened::new(&link_screen(), SIZES[0]);
        assert_eq!(opened.text("v1.3.1 installed").color, BODY);
    });
}

/// The link's larp not installed, before its download and after a cancelled first download: Play
/// shows the start's refusal, its card is not installed and its offer says how to get it.
fn play_link_not_installed(cancelled: bool) -> Screen {
    let mut screen = play_with_link(false);
    screen.stage = Stage::Failed(PLAY_NOT_INSTALLED.to_owned());
    let problem = cancelled.then(|| CANCELLED_FIRST.to_owned());
    screen.more.updates.larp = Some("Not installed".to_owned());
    screen.more.updates.larp_source = Some(UPDATES_SOURCE.to_owned());
    screen.more.updates.offers = vec![sixstar::ui::Offer {
        what: Offered::Larp,
        version: "v1.3.1".to_owned(),
        sentence: FIRST_OFFER.to_owned(),
        notes: String::new(),
        size: 96 << 20,
        waits: false,
        cancels: false,
        source_larp: true,
        problem: problem.clone(),
    }];
    let card = &mut screen.builds.cards[0];
    card.installed = false;
    card.version = None;
    card.offer = Some(BuildOffer {
        version: "v1.3.1".to_owned(),
        size: 96 << 20,
        repair: false,
        changed: false,
    });
    card.problem = problem;
    screen
}

/// The Saves page while the link's larp is not installed: the separate-saves switch and the
/// stored set name the link larp by its host and owner.
fn saves_link_not_installed() -> Screen {
    let mut screen = screens::found();
    screen.page = Page::Saves;
    screen.more.sources = link_screen().more.sources;
    screen.stage = Stage::Failed(PLAY_NOT_INSTALLED.to_owned());
    screen.saves = SavesPage {
        request: 37,
        state: SaveState::Ready,
        build: LINK_NAME.to_owned(),
        stored: vec![LINK_NAME.to_owned()],
        private: true,
        progress: true,
        automatic: true,
        rows: Vec::new(),
        ..SavesPage::default()
    };
    screen
}

/// The Updates page above the link's first offer, and while it downloads: the news says only when
/// the last check was, never that all is up to date.
fn updates_link_state(downloading: bool) -> Screen {
    let mut offer = custom_offer();
    offer.version = "v1.3.1".to_owned();
    offer.sentence = FIRST_OFFER.to_owned();
    offer.notes = if downloading {
        "Downloading: 59%".to_owned()
    } else {
        String::new()
    };
    offer.cancels = downloading;
    let mut screen = updates_with_offer(Some(offer));
    screen.more.updates.larp = Some("Not installed".to_owned());
    screen.more.updates.news = Some(LAST_CHECKED.to_owned());
    screen
}

/// The pictures of the link findings at both sizes: Play with its larp not installed and after a
/// cancelled first download, Saves naming the link larp before install, and Updates with the
/// link's offer and download.
#[test]
fn the_link_fixes_stand_on_play_saves_and_updates() {
    on_its_thread(|| {
        let opened = Opened::new(&play_link_not_installed(false), SIZES[0]);
        for (cancelled, name) in [
            (false, "play-link-not-installed"),
            (true, "play-link-cancelled"),
        ] {
            opened.display(&play_link_not_installed(cancelled));
            for (width, height) in SIZES {
                let what = format!("{name} at {width}x{height}");
                opened.headless.resize(width, height);
                opened.headless.point_at((1.0, 1.0));
                opened.settle();
                let picture = opened.headless.picture(width, height);
                save(&picture, name, (width, height));
                let line = opened.text(PLAY_NOT_INSTALLED);
                assert_eq!(line.color, ERROR, "{what}");
                assert!(opened.control("Play").enabled, "{what}");
                assert!(
                    !opened.words().iter().any(|word| word == "Ready"),
                    "{what}: the line still says Ready"
                );
                opened.text(FIRST_OFFER);
                if cancelled {
                    assert!(
                        opened
                            .texts()
                            .iter()
                            .any(|text| text.text == CANCELLED_FIRST),
                        "{what}: the cancelled sentence"
                    );
                }
                assert_clean(&opened, &picture, &what);
            }
        }
    });
    on_its_thread(|| {
        let opened = Opened::new(&saves_link_not_installed(), SIZES[0]);
        for (width, height) in SIZES {
            let what = format!("saves-link-not-installed at {width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let picture = opened.headless.picture(width, height);
            save(&picture, "saves-link-not-installed", (width, height));
            opened.control("Separate saves for larp (forge.example/maker)");
            assert!(
                opened
                    .texts()
                    .iter()
                    .any(|text| text.text.contains("larp (forge.example/maker)")),
                "{what}: the link larp is not named on the Saves page"
            );
            assert!(
                !opened.words().iter().any(|word| word == "official"),
                "{what}: an official name stands for the link larp"
            );
            assert_clean(&opened, &picture, &what);
        }
    });
    on_its_thread(|| {
        let opened = Opened::new(&updates_link_state(false), SIZES[0]);
        for (downloading, name) in [
            (false, "updates-link-offer-last-checked"),
            (true, "updates-link-downloading-last-checked"),
        ] {
            opened.display(&updates_link_state(downloading));
            for (width, height) in SIZES {
                let what = format!("{name} at {width}x{height}");
                opened.headless.resize(width, height);
                opened.headless.point_at((1.0, 1.0));
                scroll_to_top(&opened);
                opened.settle();
                let picture = opened.headless.picture(width, height);
                save(&picture, name, (width, height));
                opened.text(LAST_CHECKED);
                assert!(
                    !opened
                        .texts()
                        .iter()
                        .any(|text| text.text.contains("all up to date")),
                    "{what}: all up to date above an offer or download"
                );
                opened.text(FIRST_OFFER);
                if downloading {
                    opened.text("Downloading: 59%");
                    opened.control(FIRST_CANCEL_NAME);
                } else {
                    opened.control(FIRST_GET_IT_NAME);
                }
                assert_clean(&opened, &picture, &what);
            }
        }
    });
}
