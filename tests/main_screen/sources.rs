//! The Sources page's rows of addresses and hosts, at both window sizes.

use sixstar::ui::{Platform, Screen, Section, SourceKind, SourceRow, SourceSettings};

use crate::common::screens::{self, SIZES};
use crate::opened::Opened;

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
        "Update hosts",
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
        rows: rows(),
        changed: false,
        locked: None,
    })
}

fn plain(text: &str) -> String {
    text.replace(['\u{200b}', '\u{2060}'], "")
        .replace('\u{a0}', " ")
}

/// The Sources page has no repository link row at either size: its first row is the first part
/// this system downloads, with no link field, shield, undo button or refusal line.
#[test]
fn the_first_row_stands_with_no_repository_link_row() {
    let screen = official_screen();
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let words = opened.words();
        assert!(
            !words.contains(&"larp repository".to_owned()),
            "{what}: {words:?}"
        );
        assert!(
            !words.contains(&"Official".to_owned()),
            "{what}: the source shield's word stands: {words:?}"
        );
        assert!(
            !words.contains(&"Checked against SixStar's signed list.".to_owned()),
            "{what}: the source shield's tip stands: {words:?}"
        );
        assert!(
            words.contains(&"larp (official)".to_owned()),
            "{what}: {words:?}"
        );
        for gone in [
            "Larp repository link",
            "Use this larp source",
            "Use the official larp",
        ] {
            assert!(
                !opened
                    .nodes()
                    .iter()
                    .any(|node| node.name.as_str() == gone || node.description.as_str() == gone),
                "{what}: {gone}"
            );
        }
        assert!(
            opened.control("Add larp (official)").edges.top
                < opened.control("Add Proton").edges.top,
            "{what}: the larp row stands first"
        );
        opened.assert_tidy_in_view_cutting(&what, |text| text.text.starts_with("https://"));
    }
}

/// A long address keeps to one line, cut in its middle with its end joined to its kept end, shows
/// whole under the pointer and with the keyboard on its line, its bin still says Remove, and
/// breaks no layout with 400 characters or letters outside ASCII.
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
    let remove_name = format!("Remove {long} from Proton");
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let words: Vec<String> = opened
            .words()
            .into_iter()
            .map(|word| plain(&word))
            .collect();
        assert!(
            !words.iter().any(|word| word == &long),
            "{what}: the long address stands whole"
        );
        assert!(
            words.iter().any(|word| word.ends_with("larp-extra.tar.gz")),
            "{what}: the end of the address is gone: {words:?}"
        );
        assert!(
            words
                .iter()
                .any(|word| word.contains("\u{2026}/larp-extra.tar.gz")),
            "{what}: the kept end does not follow the dots without a gap: {words:?}"
        );
        assert!(
            opened.nodes().iter().any(|node| node.name == remove_name),
            "{what}: a screen reader cannot read the whole address"
        );
        opened.assert_tidy_in_view_cutting(&what, |text| text.text.starts_with("https://"));
        // With the keyboard on REMOVE, its own tip shows and its name holds the whole address.
        opened.clear_focus();
        opened.tab_to(&remove_name);
        opened.settle();
        assert_eq!(
            opened.focused().as_deref(),
            Some(remove_name.as_str()),
            "{what}"
        );
        assert!(
            opened.words().iter().any(|word| word == "Remove"),
            "{what}: the bin of a shortened address has no tip: {:?}",
            opened.words()
        );
        opened.assert_tidy_in_view_cutting(&what, |text| text.text.starts_with("https://"));
        opened.clear_focus();
        opened.settle();
        assert!(
            !opened
                .words()
                .into_iter()
                .map(|word| plain(&word))
                .any(|word| word == long),
            "{what}: the whole address stays after the keyboard left"
        );
    }
    // Under the pointer on the shortened line it stands whole in the tip.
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
    assert!(
        opened
            .words()
            .into_iter()
            .map(|word| plain(&word))
            .any(|word| word == long)
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert!(
        !opened
            .words()
            .into_iter()
            .map(|word| plain(&word))
            .any(|word| word == long)
    );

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
        let words = || -> Vec<String> {
            opened
                .words()
                .into_iter()
                .map(|word| plain(&word))
                .collect()
        };
        assert!(
            !words().iter().any(|word| word == &long),
            "{what}: the official address stands whole"
        );
        opened.tab_to(&long);
        opened.settle();
        assert!(
            words().iter().any(|word| word == &long),
            "{what}: the keyboard cannot read the official address whole"
        );
        opened.assert_tidy_in_view_cutting(&what, |text| text.text.starts_with("https://"));
        opened.clear_focus();
        opened.settle();
        assert!(
            !words().iter().any(|word| word == &long),
            "{what}: the whole official address stays after the keyboard left"
        );
    }
}
