//! The offer, the list, the copy and the result beside the window: what the card says, the rows
//! of the list as the engine found them, NO THANKS kept across a start, and BRING OVER on Saves.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sixstar::engine::state::Settings;
use sixstar::ui::{Event, MoveInAction, Page, Portal, SaveState, Stage, Which};

use crate::chooser::{Answer, Asked, Bus, portal};
use crate::{FakeCheck, Home, Run, Setup};

/// A launcher whose desktop portal answers each choice with the next of `chosen`.
fn with_portal(home: &Home, chosen: &[&Path]) -> (Run, Bus, std::sync::mpsc::Receiver<Asked>) {
    let bus = Bus::start(&home.root);
    let asked = portal(
        &bus,
        Answer::InTurn(
            chosen
                .iter()
                .map(|path| format!("file://{}", path.display()))
                .collect(),
        ),
    );
    let run = Run::start_with(
        home,
        &FakeCheck::default(),
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..Setup::default()
        },
    );
    (run, bus, asked)
}

const TITLE_HEX: &str = "7952987A";
const SCID: &str = "00000000-0000-0000-0000-00007952987a";
const SLOT: &str = "SARC0003~f3a9b3e1a0576ae3";

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("a file's folder")).expect("create a folder");
    fs::write(path, bytes).expect("write a file");
}

fn word(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn label(title: &str, out: &mut [u8]) {
    let mut at = 0;
    for unit in title.encode_utf16() {
        out[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        at += 2;
    }
}

fn slot_data() -> Vec<u8> {
    let mut data = vec![0_u8; 0x1a0];
    data[..4].copy_from_slice(b"ASAV");
    word(&mut data, 4, 2);
    word(&mut data, 8, 1);
    word(&mut data, 0x0c, 3);
    word(&mut data, 0x10, 0x180);
    word(&mut data, 0x14, 0x170);
    word(&mut data, 0x18, 0x180);
    word(&mut data, 0x1c, 0x370);
    data[0x20..0x28].copy_from_slice(&1_795_098_284_u64.to_le_bytes());
    label("(Test) Slam Dunk", &mut data[0x28..0x128]);
    data[0x128..0x130].copy_from_slice(b"SARC0003");
    word(&mut data, 0x154, 0x001c_a430);
    data[0x158..0x15c].copy_from_slice(&32.67_f32.to_le_bytes());
    word(&mut data, 0x15c, 3);
    word(&mut data, 0x160, 0x14c7_a6b1);
    word(&mut data, 0x168, 0x1a0);
    for (at, byte) in data[0x170..0x180].iter_mut().enumerate() {
        *byte = at as u8;
    }
    data
}

fn slot_header() -> Vec<u8> {
    let mut header = vec![0_u8; 296];
    word(&mut header, 0, 6);
    word(&mut header, 4, 0x1a0);
    word(&mut header, 8, 0x5525_f10f);
    header[0x10..0x18].copy_from_slice(&1_795_098_284_u64.to_le_bytes());
    word(&mut header, 0x18, 0x001c_a430);
    word(&mut header, 0x1c, 0x180);
    word(&mut header, 0x20, 0x370);
    label("(Test) Slam Dunk", &mut header[0x24..0x124]);
    word(&mut header, 0x0c, 0x0fe4_baa1);
    header
}

fn slot_manifest() -> Vec<u8> {
    let mut out = Vec::new();
    for name in ["SARC0003", "SARC0003", "Save Game Data", "Save Game Header"] {
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
    }
    out
}

/// A valid save as a port's title folder keeps it: one whole story slot, and `storage`.
fn slot_entries(title: &Path, changed: SystemTime) {
    let v1 = title
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1");
    for (name, bytes) in [
        ("0", slot_data()),
        ("1", slot_header()),
        ("manifest", slot_manifest()),
    ] {
        let path = v1.join(name);
        write(&path, &bytes);
        let file = fs::File::options()
            .write(true)
            .open(&path)
            .expect("open the save file");
        file.set_times(fs::FileTimes::new().set_modified(changed))
            .expect("set its time");
    }
    write(&title.join("storage/extra"), b"storage");
}

/// Two hours before the clock the launcher reads.
fn two_hours_ago() -> SystemTime {
    crate::harness::test_day()
        .checked_sub(Duration::from_hours(2))
        .expect("a time after 1970")
}

/// A port folder in Downloads, as larp unpacks it: `bin/larp.exe`, its saves and its mods.
fn port(home: &Home, name: &str) -> PathBuf {
    port_at(&home.root.join("Downloads").join(name), two_hours_ago())
}

fn port_at(folder: &Path, changed: SystemTime) -> PathBuf {
    write(&folder.join("bin/larp.exe"), b"MZ");
    let title = folder.join("data").join(TITLE_HEX);
    slot_entries(&title, changed);
    write(&folder.join("mods/alpha.asi"), b"alpha");
    write(&folder.join("mods/off.asi.off"), b"off");
    write(&folder.join("mods/readme.txt"), b"text");
    folder.to_owned()
}

/// A game folder whose config names `game.exe` and the title, and its exe.
fn game_folder(home: &Home) -> PathBuf {
    let folder = home.root.join("game");
    write(
        &folder.join("MicrosoftGame.Config"),
        format!(
            "<Game><TitleId>{TITLE_HEX}</TitleId><ExecutableList><Executable \
             Name=\"game.exe\"/></ExecutableList></Game>"
        )
        .as_bytes(),
    );
    write(&folder.join("game.exe"), b"MZ");
    folder
}

/// The list's warning before the mods on this system.
const WARNING: &str = "SixStar doesn't check local mods. This code runs with the game's access and \
could damage your files.";

/// M-1 and M-6 in the window: the card names the source and what it holds, the list has its rows
/// in the order of the eye with the warning only while a mod is checked, and CANCEL leaves the
/// card standing.
#[test]
fn the_card_names_the_source_and_the_list_shows_its_rows() {
    let home = Home::new("move-in-list");
    port(&home, "Larp");
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("the card", |screen| screen.move_in.offer.is_some());
    let card = shown.move_in.offer.expect("the card");
    assert_eq!(card.line, "Found larp");
    assert_eq!(card.summary, "Save from 2 hours ago · 2 mods");
    assert_eq!(
        card.pick,
        "Pick your game first, then SixStar can bring it over."
    );
    assert_eq!(shown.page, Page::Main);

    run.handle(Event::MoveIn(MoveInAction::OpenList));
    let shown = run.until("the list", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.rows.is_empty())
    });
    let list = shown.move_in.list.clone().expect("the list");
    assert!(!list.ready, "BRING OVER without a known game");
    assert_eq!(list.source, "larp");
    assert_eq!(list.problem, "");
    let rows = &list.rows;
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(
        (rows[0].heading.as_str(), rows[0].name.as_str()),
        ("SAVES", "Last played 2 hours ago")
    );
    assert!(rows[0].checked && !rows[0].gray);
    assert_eq!(
        (rows[1].heading.as_str(), rows[1].name.as_str()),
        ("MODS", "alpha.asi")
    );
    assert_eq!(list.warning, WARNING, "the warning stands above the mods");
    assert!(rows[1].checked && !rows[1].off);
    assert_eq!(rows[2].name, "off.asi");
    assert!(rows[2].checked && rows[2].off);

    // The warning goes away once no mod is checked, and comes back with one.
    for (index, on) in [(1, false), (2, false)] {
        run.handle(Event::MoveIn(MoveInAction::Toggle(index, on)));
        let shown = run.until("the row toggled", |screen| {
            screen
                .move_in
                .list
                .as_ref()
                .is_some_and(|list| list.rows[index].checked == on)
        });
        let warns = !shown
            .move_in
            .list
            .as_ref()
            .expect("the list")
            .warning
            .is_empty();
        assert_eq!(warns, index == 1, "warning after unchecking {index}");
    }
    run.handle(Event::MoveIn(MoveInAction::Toggle(2, true)));
    let shown = run.until("the mod on again", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| list.rows[2].checked)
    });
    assert_eq!(
        shown.move_in.list.as_ref().expect("the list").warning,
        WARNING
    );

    // CANCEL closes the list, and the card is there again.
    run.handle(Event::MoveIn(MoveInAction::Cancel));
    let shown = run.until("the list closed", |screen| screen.move_in.list.is_none());
    assert!(shown.move_in.offer.is_some(), "the card is there again");
}

/// Two sources: the title stays generic, each row names its own source, and the card counts the
/// second.
#[test]
fn two_sources_name_each_row_and_the_card_counts_the_other() {
    let home = Home::new("move-in-two-sources");
    let older = two_hours_ago()
        .checked_sub(Duration::from_hours(1))
        .expect("an older time");
    let lmb = home.root.join("Downloads/Lmb");
    write(&lmb.join("lmb.toml"), b"[lmb]\n");
    slot_entries(&lmb.join("data").join(TITLE_HEX), older);
    write(&lmb.join("mods/beta.asi"), b"beta");
    port(&home, "Larp");
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("the card", |screen| screen.move_in.offer.is_some());
    let card = shown.move_in.offer.expect("the card");
    assert_eq!(card.line, "Found larp and 1 more");
    assert_eq!(card.summary, "Save from 2 hours ago · 2 mods");

    run.handle(Event::MoveIn(MoveInAction::OpenList));
    let shown = run.until("the list", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.rows.is_empty())
    });
    let list = shown.move_in.list.expect("the list");
    assert_eq!(list.source, "", "several sources keep the generic title");
    let saves: Vec<(&str, bool)> = list
        .rows
        .iter()
        .filter(|row| row.name.starts_with("Last played"))
        .map(|row| (row.source.as_str(), row.checked))
        .collect();
    assert_eq!(saves, [("larp", true), ("Larp More Better", false)]);
    let row = |name: &str| {
        list.rows
            .iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("the row {name}"))
    };
    assert_eq!(row("alpha.asi").source, "larp");
    assert!(!row("alpha.asi").off);
    assert_eq!(row("beta.asi").source, "Larp More Better");
    assert!(row("off.asi").off);
    assert_eq!(row("off.asi").source, "larp");
    let settings = list
        .rows
        .iter()
        .find(|row| row.heading == "SETTINGS")
        .expect("the settings line");
    assert!(!settings.toggle);
    assert_eq!(settings.source, "Larp More Better");
    assert_eq!(
        settings.name,
        "Settings of Larp More Better can't be used by larp. SixStar picks them for your \
         graphics card."
    );
}

/// M-8: NO THANKS keeps the answer, and the button on Saves looks anew; with nothing found it
/// says so.
#[test]
fn no_thanks_removes_the_card_and_saves_still_looks_anew() {
    let home = Home::new("move-in-thanks");
    port(&home, "Larp");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("the card", |screen| screen.move_in.offer.is_some());
    run.handle(Event::MoveIn(MoveInAction::NoThanks));
    run.until("no card", |screen| screen.move_in.offer.is_none());
    assert!(home.settings().move_in_done);
    drop(run);

    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("ready", |screen| screen.stage == Stage::Ready);
    let later = run.during(Duration::from_millis(150));
    assert!(
        later.iter().all(|screen| screen.move_in.offer.is_none()),
        "the card came back after NO THANKS"
    );
    run.handle(Event::OpenSaves);
    run.until("the Saves page", |screen| screen.page == Page::Saves);
    run.handle(Event::MoveIn(MoveInAction::Look));
    let shown = run.until("the list", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.rows.is_empty())
    });
    let rows = shown.move_in.list.expect("the list").rows;
    assert_ne!(rows, Vec::new());
    drop(run);

    let empty = Home::new("move-in-nothing");
    let mut run = Run::start(&empty, &FakeCheck::default());
    run.until("ready", |screen| screen.stage == Stage::Ready);
    run.handle(Event::OpenSaves);
    run.until("the Saves page", |screen| screen.page == Page::Saves);
    run.handle(Event::MoveIn(MoveInAction::Look));
    let shown = run.until("nothing found", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.note.is_empty())
    });
    let list = shown.move_in.list.expect("the list");
    assert_eq!(list.rows, []);
    assert_ne!(list.note, "");
}

/// M-1 with a port that names the game: the list has the game's folder, its save and its mods;
/// BRING OVER copies them on a worker and the result says what came.
#[test]
fn bring_over_copies_and_the_result_says_what_came() {
    let home = Home::new("move-in-bring");
    let port = home.root.join("VodkaPort");
    let title = port.join("data").join(TITLE_HEX);
    slot_entries(&title, two_hours_ago());
    write(&port.join("mods/alpha.asi"), b"alpha");
    write(&port.join("mods/off.asi.off"), b"off");
    let game = game_folder(&home);
    let config = home.root.join(".config/vodka/launcher-config.json");
    write(
        &config,
        serde_json::json!({
            "paths": {
                "dataDir": port.join("data").to_string_lossy(),
                "gameDir": game.to_string_lossy(),
                "modsDir": port.join("mods").to_string_lossy(),
            }
        })
        .to_string()
        .as_bytes(),
    );
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("the card", |screen| screen.move_in.offer.is_some());
    let card = shown.move_in.offer.expect("the card");
    assert_eq!(card.line, "Found Vodka Continued");
    assert_eq!(card.summary, "Save from 2 hours ago · 2 mods · game folder");
    assert_eq!(card.pick, "");
    run.handle(Event::MoveIn(MoveInAction::OpenList));
    let shown = run.until("the list", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.rows.is_empty())
    });
    let list = shown.move_in.list.clone().expect("the list");
    assert!(list.ready);
    assert_eq!(list.source, "Vodka Continued");
    assert_eq!(list.rows[0].heading, "GAME FOLDER");
    assert_eq!(list.rows[0].name, "Game folder");
    assert_eq!(list.rows[0].line, game.display().to_string());
    assert_eq!(list.rows[1].heading, "SAVES");
    assert_eq!(list.rows[1].name, "Last played 2 hours ago");
    assert_eq!(list.rows[2].heading, "SETTINGS");
    assert!(!list.rows[2].toggle);
    assert_eq!(list.rows[3].heading, "MODS");
    assert_eq!(list.rows[3].name, "alpha.asi");

    run.handle(Event::MoveIn(MoveInAction::BringOver));
    let copying = run.until("the copy", |screen| screen.move_in.copying.is_some());
    assert_eq!(copying.page, Page::Main);
    assert!(copying.move_in.list.is_none());
    let done = run.until("the result", |screen| screen.move_in.result.is_some());
    let result = done.move_in.result.clone().expect("the result");
    assert!(result.missed.is_empty(), "{:?}", result.missed);
    assert!(result.notes.is_empty(), "{:?}", result.notes);
    assert_eq!(
        result.line,
        "Brought over: your game folder, your save from 2 hours ago, 2 mods."
    );
    assert!(!result.clean_up, "the clean-up is not offered yet");
    assert!(done.move_in.copying.is_none());
    let saved: Settings = home.settings();
    assert!(saved.move_in_done);
    assert_eq!(saved.game_folder, Some(game));
    assert_ne!(saved.brought_over, Vec::new());
    drop(run);
}

/// A row that cannot be taken stays gray with its reason, and is not checked.
#[test]
fn gray_rows_keep_their_reason() {
    let home = Home::new("move-in-gray");
    let folder = port(&home, "Larp");
    let title = folder.join("data").join(TITLE_HEX);
    write(&title.join("saves/0009000000000002/slot"), b"other");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("the card", |screen| screen.move_in.offer.is_some());
    run.handle(Event::MoveIn(MoveInAction::OpenList));
    let shown = run.until("the list", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.rows.is_empty())
    });
    let list = shown.move_in.list.expect("the list");
    let save = list.rows.iter().find(|row| row.gray).expect("the gray row");
    assert_eq!(save.name, "Save");
    assert!(save.gray && !save.checked);
    assert_eq!(save.line, "A save for another player folder.");
}

#[test]
fn the_list_is_made_anew_from_the_settings_of_the_moment() {
    let home = Home::new("move-in-anew");
    let game = home.games.join("my-game");
    write(
        &game.join("MicrosoftGame.Config"),
        format!(
            "<Game><TitleId>{TITLE_HEX}</TitleId><ExecutableList><Executable \
             Name=\"game.exe\"/></ExecutableList></Game>"
        )
        .as_bytes(),
    );
    write(&game.join("game.exe"), b"MZ");
    port_at(&home.games.join("Port"), two_hours_ago());
    let outside = home.root.join("outside/ChosenPort");
    slot_entries(
        &outside.join("data").join(TITLE_HEX),
        two_hours_ago() + Duration::from_hours(1),
    );
    write(&outside.join("mods/chosen.asi"), b"chosen");
    let (mut run, _bus, _asked) = with_portal(&home, &[&outside]);
    let shown = run.until("checked", |screen| screen.stage != Stage::Checking);
    assert!(
        shown.move_in.offer.is_none(),
        "found a port beside a game not picked yet"
    );

    // Picking the game makes the card anew, with the port beside the game's folder.
    run.handle(Event::Typed(Which::Folder, game));
    let shown = run.until("the card", |screen| screen.move_in.offer.is_some());
    let card = shown.move_in.offer.expect("the card");
    assert!(card.line.contains("larp"), "{:?}", card.line);
    assert!(card.summary.contains("Save"), "{:?}", card.summary);

    // Opening the list shows the look's word until the look is back, never the old list.
    run.handle(Event::MoveIn(MoveInAction::OpenList));
    let opening = run.until("the list opens", |screen| screen.move_in.list.is_some());
    let list = opening.move_in.list.as_ref().expect("the list");
    assert_eq!(list.rows, [], "an old list stood before the look was back");
    assert_ne!(list.note, "");
    let shown = run.until("the rows", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.rows.is_empty())
    });
    let list = shown.move_in.list.expect("the list");
    assert_eq!(list.note, "");
    assert_eq!(list.source, "larp");
    assert!(list.rows.iter().any(|row| row.name == "alpha.asi"));

    // "Choose a folder" looks with the picked folder beside what was found.
    run.handle(Event::MoveIn(MoveInAction::ChooseFolder));
    let shown = run.until("the chosen folder's rows", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| list.rows.iter().any(|row| row.name == "chosen.asi"))
    });
    assert_eq!(shown.move_in.list.as_ref().expect("the list").source, "");

    // CANCEL drops the picked folder, and the card is made anew without it.
    run.handle(Event::MoveIn(MoveInAction::Cancel));
    let shown = run.until("the card without the chosen folder", |screen| {
        screen
            .move_in
            .offer
            .as_ref()
            .is_some_and(|card| !card.line.contains("ChosenPort"))
    });
    assert!(shown.move_in.offer.expect("the card").line.contains("larp"));
}

#[test]
fn a_source_with_nothing_takeable_shows_no_card() {
    let home = Home::new("move-in-gray-card");
    let folder = home.root.join("Downloads/Gray");
    write(&folder.join("bin/larp.exe"), b"MZ");
    let title = folder.join("data").join(TITLE_HEX);
    write(&title.join("saves/0009000000000002/slot"), b"other");
    write(&title.join("storage/extra"), b"storage");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("ready", |screen| screen.stage == Stage::Ready);
    run.during(Duration::from_millis(500));
    run.handle(Event::OpenSaves);
    let shown = run.until("the Saves page", |screen| screen.page == Page::Saves);
    assert!(
        shown.move_in.offer.is_none(),
        "a source with only a gray row made a card"
    );
    run.handle(Event::MoveIn(MoveInAction::Look));
    let shown = run.until("the list with the gray row", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.rows.is_empty())
    });
    let list = shown.move_in.list.expect("the list");
    assert_eq!(list.rows.len(), 1);
    assert!(list.rows[0].gray);
}

#[test]
fn a_game_folder_without_its_exe_does_not_know_the_game() {
    let home = Home::new("move-in-no-exe");
    let game = game_folder(&home);
    port(&home, "Larp");
    let mut settings = Settings::default();
    settings.game_folder = Some(game);
    settings
        .save(&home.folders().config)
        .expect("save the settings");
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("the card", |screen| screen.move_in.offer.is_some());
    let card = shown.move_in.offer.expect("the card");
    assert_ne!(card.pick, "", "BRING OVER was offered without the exe");
    run.handle(Event::MoveIn(MoveInAction::OpenList));
    let shown = run.until("the rows", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.rows.is_empty())
    });
    assert!(!shown.move_in.list.expect("the list").ready);
}

/// A port folder with only a save, named `name` by its folder.
fn save_port(home: &Home, name: &str, changed: SystemTime) -> PathBuf {
    let folder = home.root.join("Downloads").join(name);
    slot_entries(&folder.join("data").join(TITLE_HEX), changed);
    folder
}

#[test]
fn the_result_says_what_came_and_names_progress_only_when_it_stayed() {
    // With progress in SixStar, the save stays on the Saves page and is in the first line.
    let home = Home::new("move-in-result-progress");
    let game = game_folder(&home);
    write(
        &home
            .folders()
            .data
            .join("game/data")
            .join(TITLE_HEX)
            .join("saves/0009000000000001")
            .join(SCID)
            .join(SLOT)
            .join("v1/0"),
        &slot_data(),
    );
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.save(&home.folders().config).expect("settings");
    let folder = save_port(&home, "Larp", two_hours_ago());
    write(&folder.join("bin/larp.exe"), b"MZ");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("the card", |screen| screen.move_in.offer.is_some());
    run.handle(Event::MoveIn(MoveInAction::OpenList));
    run.until("the rows", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.rows.is_empty())
    });
    run.handle(Event::MoveIn(MoveInAction::BringOver));
    let done = run.until("the result", |screen| screen.move_in.result.is_some());
    let result = done.move_in.result.expect("the result");
    assert!(result.line.contains("save"), "{:?}", result.line);
    assert!(
        result.notes.iter().any(|note| note.contains("larp")),
        "{:?}",
        result.notes
    );
    assert!(
        result.notes.iter().any(|note| note.contains("stays")),
        "{:?}",
        result.notes
    );

    // Two saves with no progress before: the newer goes into play, the other on the page,
    // and nothing says progress in SixStar stayed.
    let home = Home::new("move-in-result-noprogress");
    let game = game_folder(&home);
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.save(&home.folders().config).expect("settings");
    let newer = home.root.join("Downloads/Larp");
    slot_entries(&newer.join("data").join(TITLE_HEX), two_hours_ago());
    save_port(&home, "Other", two_hours_ago() + Duration::from_hours(1));
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("the card", |screen| screen.move_in.offer.is_some());
    run.handle(Event::MoveIn(MoveInAction::OpenList));
    let shown = run.until("the rows", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| list.rows.len() >= 2)
    });
    let rows = shown.move_in.list.expect("the list").rows;
    assert_eq!(rows.iter().filter(|row| row.toggle).count(), 2, "{rows:?}");
    run.handle(Event::MoveIn(MoveInAction::Toggle(1, true)));
    run.until("both checked", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| list.rows.iter().filter(|row| row.checked).count() == 2)
    });
    run.handle(Event::MoveIn(MoveInAction::BringOver));
    let done = run.until("the result", |screen| screen.move_in.result.is_some());
    let result = done.move_in.result.expect("the result");
    assert_eq!(
        result.line.matches("your save").count(),
        2,
        "{:?}",
        result.line
    );
    assert!(
        result
            .notes
            .iter()
            .all(|note| !note.contains("stays") && !note.contains("progress")),
        "{:?}",
        result.notes
    );
}

#[test]
fn after_bring_over_the_pages_show_what_came_without_a_restart() {
    let home = Home::new("move-in-refresh");
    let game = game_folder(&home);
    let folder = port(&home, "Larp");
    write(
        &folder.join("data").join(TITLE_HEX).join("settings.ini"),
        b"[picture]\nupscaler = dlss\n",
    );
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings
        .save(&home.folders().config)
        .expect("save the settings");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("the card", |screen| screen.move_in.offer.is_some());
    // The Saves page reads the empty installation once before the copy.
    run.handle(Event::OpenSaves);
    run.until("the empty saves page", |screen| {
        screen.page == Page::Saves && screen.saves.seen && screen.saves.state == SaveState::Ready
    });
    run.handle(Event::Back);
    run.until("Play", |screen| {
        screen.page == Page::Main && screen.move_in.offer.is_some()
    });
    run.handle(Event::MoveIn(MoveInAction::OpenList));
    run.until("the rows", |screen| {
        screen
            .move_in
            .list
            .as_ref()
            .is_some_and(|list| !list.rows.is_empty())
    });
    run.handle(Event::MoveIn(MoveInAction::BringOver));
    let done = run.until("the result", |screen| screen.move_in.result.is_some());
    assert!(
        done.mods.cards.iter().any(|card| card.name == "alpha.asi"),
        "the Mods page kept its old cards: {:?}",
        done.mods
            .cards
            .iter()
            .map(|card| &card.name)
            .collect::<Vec<_>>()
    );
    assert!(done.more.graphics.changed, "the Graphics page stayed old");
    run.handle(Event::OpenSaves);
    let shown = run.until("the Saves page shows the save", |screen| {
        screen.page == Page::Saves && screen.saves.progress
    });
    assert!(shown.saves.progress);
}
