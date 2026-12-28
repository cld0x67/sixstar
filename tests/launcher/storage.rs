//! The Storage page beside the window: the six parts counted as the engine counts them, the
//! counts and clears that follow the engine's locks, and the row that opens its folder.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::builds;
use sixstar::engine::fetch::Cancel;
use sixstar::engine::storage::{self, Context};
use sixstar::engine::update::Updates;
use sixstar::ui::{Event, Page, Portal, Screen, Section, Stage, StorageClear, StorageKind};

use futures_util::StreamExt;
use zbus::Connection;
use zbus::connection::Builder;
use zbus::message::Type;

use crate::chooser::Bus;
use crate::harness::lists_of_nobody;
use crate::play::{keep, parts, picked, ready, say};
use crate::{FakeCheck, Home, Run, Setup as Parts};

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("a file's folder")).expect("create a folder");
    fs::write(path, bytes).expect("write a file");
}

/// A home with the game chosen, its settings kept and the data folder laid out by `setup`.
fn picked_home(name: &str, setup: impl FnOnce(&Path)) -> (Home, PathBuf) {
    let home = Home::new(name);
    keep(&home, &picked(&home));
    let data = home.folders().data;
    fs::create_dir_all(&data).expect("create the data folder");
    setup(&data);
    (home, data)
}

fn sum_known(screen: &Screen) -> u64 {
    screen
        .storage
        .parts
        .iter()
        .filter_map(|part| part.bytes)
        .fold(0_u64, u64::saturating_add)
}

fn bytes_of(screen: &Screen, kind: StorageKind) -> Option<u64> {
    screen
        .storage
        .parts
        .iter()
        .find(|part| part.part == kind)
        .and_then(|part| part.bytes)
}

/// The engine's own count of the data folder, with the built-in list this computer's launcher
/// counts it with.
fn measured(data: &Path, home: &Home) -> storage::Measured {
    let settings = home.settings();
    let config = home.folders().config;
    let updates =
        Updates::start(lists_of_nobody(&config), &config, None, false, |_| {}).expect("a list");
    let context = Context {
        updates: Some(&updates),
        card: None,
        settings: &settings,
    };
    storage::measure(data, &context, &Cancel::default(), &mut |_| {}).expect("a count")
}

/// The Storage page opens at once, counts each part as the engine does, keeps the bar, total and
/// rows of one count, and counts again when it opens and after a clear.
#[test]
fn storage_counts_as_the_engine_does_and_refreshes_on_open_and_after_a_clear() {
    let (home, data) = picked_home("storage-count", |data| {
        write(&data.join("game/data/save.bin"), &[1; 100]);
        write(&data.join("game/cache/nv/a.bin"), &[2; 200]);
        // Many small files beside one larger one.
        for index in 0..300 {
            write(
                &data.join("game/cache/progress").join(format!("f{index}")),
                &[3],
            );
        }
        write(&data.join("game/prefix/drive_c/p.bin"), &[4; 300]);
        write(&data.join("game/umu/u.bin"), &[5; 50]);
        write(&data.join("logs/sixstar-run-000001.log"), &[6; 25]);
        write(&data.join("logs/sixstar-setup.log"), &[7; 15]);
        write(&data.join("tools/larp/.v1.4.0.work/download"), &[8; 17]);
    });
    let expected = measured(&data, &home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);

    run.handle(Event::ShowSection(Section::Storage));
    let first = run.until("the storage page at once", |screen| {
        screen.page == Page::Settings(Section::Storage)
    });
    assert_eq!(first.storage.parts.len(), 6, "the page is there at once");
    assert!(first.storage.counting, "the count started with the page");

    let mut saw_partial = false;
    let mut screen = first;
    let counted = loop {
        assert_eq!(
            screen.storage.total,
            sum_known(&screen),
            "the total is of the count its rows show"
        );
        let known = screen
            .storage
            .parts
            .iter()
            .filter(|part| part.bytes.is_some())
            .count();
        if screen.storage.counting && known > 0 && known < 6 {
            saw_partial = true;
        }
        if !screen.storage.counting {
            break screen;
        }
        screen = run.next();
        assert_eq!(screen.page, Page::Settings(Section::Storage));
    };
    assert!(
        saw_partial,
        "no screen showed the parts counted before others"
    );

    // Every part is the engine's own count, and the whole six their sum.
    for (part, engine) in counted.storage.parts.iter().zip(&expected.parts) {
        assert_eq!(part.part, kind_of(engine.part));
        assert_eq!(part.bytes, Some(engine.bytes), "{part:?}");
    }
    assert_eq!(counted.storage.total, expected.total);
    assert_eq!(
        (
            bytes_of(&counted, StorageKind::GameData),
            bytes_of(&counted, StorageKind::Proton),
            bytes_of(&counted, StorageKind::WindowsFolder),
            bytes_of(&counted, StorageKind::ShaderCache),
            bytes_of(&counted, StorageKind::DownloadedUpdates),
            bytes_of(&counted, StorageKind::Logs),
        ),
        (
            Some(100),
            Some(50),
            Some(300),
            Some(500),
            Some(17),
            Some(40)
        )
    );
    // Every row with files has a folder that a click opens, the Proton row through `game/umu`
    // when no Proton build was downloaded.
    for part in &counted.storage.parts {
        assert!(part.openable, "opening {:?}", part.part);
    }

    // Leaving and opening Settings again counts anew: a new log file shows.
    run.handle(Event::Back);
    run.until("Play", |screen| screen.page == Page::Main);
    write(&data.join("logs/sixstar-run-000002.log"), &[9; 10]);
    run.handle(Event::OpenSettings);
    let reopened = run.until("Storage again", |screen| {
        screen.page == Page::Settings(Section::Storage)
    });
    assert!(reopened.storage.counting);
    assert!(
        reopened.storage.lines.is_empty(),
        "old lines left on opening"
    );
    let recount = loop {
        let shown = if reopened.storage.counting {
            run.next()
        } else {
            reopened.clone()
        };
        assert_eq!(shown.storage.total, sum_known(&shown));
        if !shown.storage.counting {
            break shown;
        }
    };
    assert_eq!(bytes_of(&recount, StorageKind::Logs), Some(50));
    assert_eq!(recount.storage.total, expected.total + 10);

    // Clear the logs: the row says so while it clears, the sizes are counted again beside the
    // line of what was freed, and what was not logs stays.
    run.handle(Event::ClearStorage(StorageClear::Logs));
    let clearing = run.until("clearing", |screen| {
        screen.page == Page::Settings(Section::Storage)
            && screen.storage.clearing == Some(StorageClear::Logs)
    });
    assert_eq!(bytes_of(&clearing, StorageKind::Logs), Some(50));
    let mut saw_recount = false;
    let cleared = loop {
        let shown = run.next();
        assert_eq!(shown.storage.total, sum_known(&shown));
        if shown.storage.counting && !shown.storage.lines.is_empty() {
            saw_recount = true;
            assert!(shown.storage.clearing.is_none());
        }
        if shown.page == Page::Settings(Section::Storage)
            && shown.storage.clearing.is_none()
            && !shown.storage.counting
            && !shown.storage.lines.is_empty()
        {
            break shown;
        }
    };
    assert!(
        saw_recount,
        "the sizes were not counted again after the clear"
    );
    assert_eq!(bytes_of(&cleared, StorageKind::Logs), Some(0));
    assert_eq!(bytes_of(&cleared, StorageKind::ShaderCache), Some(500));
    assert_eq!(bytes_of(&cleared, StorageKind::GameData), Some(100));
    assert_eq!(cleared.storage.total, expected.total + 10 - 50);
    assert_eq!(cleared.storage.lines.len(), 1);
    assert!(!cleared.storage.lines[0].error);
    assert!(
        cleared.storage.lines[0].text.contains("50"),
        "the freed line: {}",
        cleared.storage.lines[0].text
    );
    assert!(!data.join("logs/sixstar-run-000001.log").exists());
    assert!(!data.join("logs/sixstar-run-000002.log").exists());
    assert!(!data.join("logs/sixstar-setup.log").exists());
    assert_eq!(fs::read(data.join("game/data/save.bin")).unwrap(), [1; 100]);
}

fn kind_of(part: storage::Part) -> StorageKind {
    match part {
        storage::Part::GameData => StorageKind::GameData,
        storage::Part::Proton => StorageKind::Proton,
        storage::Part::WindowsFolder => StorageKind::WindowsFolder,
        storage::Part::ShaderCache => StorageKind::ShaderCache,
        storage::Part::DownloadedUpdates => StorageKind::DownloadedUpdates,
        storage::Part::Logs => StorageKind::Logs,
    }
}

/// Every screen until the launcher has taken what was handed to it so far. It takes events in
/// order, and `maximized`, another value than the window's setting has now, is the last of them. A
/// span of time cannot tell: while a game holds the folder, each screen of the page waits for the
/// lock before it shows.
fn until_taken(run: &mut Run, maximized: bool) -> Vec<Screen> {
    run.handle(Event::StartMaximized(maximized));
    let mut shown = Vec::new();
    loop {
        let screen = run.next();
        let taken = screen.more.window.start_maximized == maximized;
        shown.push(screen);
        if taken {
            return shown;
        }
    }
}

/// The page answers a click while a large folder is still being counted; while a game runs or
/// SixStar gets things ready CLEAR is dimmed and refuses; and while a clear runs Play waits.
#[test]
fn storage_answers_while_counting_and_holds_clears_and_play_against_the_lock() {
    let (home, data) = picked_home("storage-locks", |data| {
        write(&data.join("game/data/save.bin"), &[1; 11]);
        write(&data.join("logs/sixstar-run-000001.log"), &[2; 13]);
        // Thousands of files keep a count and a clear under way long enough to observe both.
        let many = data.join("game/cache/many");
        fs::create_dir_all(&many).expect("create the cache folder");
        for index in 0..12_000 {
            fs::write(many.join(format!("f{index}")), [3]).expect("write a cache file");
        }
    });
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);

    // A click is handled while the large folder is being counted: Play's page comes back at once
    // with the count still under way.
    run.handle(Event::ShowSection(Section::Storage));
    let opened_page = run.until("the storage page at once", |screen| {
        screen.page == Page::Settings(Section::Storage)
    });
    assert!(opened_page.storage.counting);
    run.handle(Event::Back);
    let back = run.until("Play while counting", |screen| screen.page == Page::Main);
    assert!(
        back.storage.counting,
        "the count ended before the window took the next click"
    );
    run.handle(Event::OpenSettings);
    let opened = run.until("Storage", |screen| {
        screen.page == Page::Settings(Section::Storage)
    });
    assert!(opened.storage.counting);
    let counted = loop {
        let shown = run.next();
        if shown.page == Page::Settings(Section::Storage) && !shown.storage.counting {
            break shown;
        }
    };
    assert_eq!(bytes_of(&counted, StorageKind::ShaderCache), Some(12_000));

    // A game holding the data folder from outside: CLEAR says why and refuses.
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(data.join("game.lock"))
        .expect("the game's lock");
    lock.lock().expect("hold the game's lock");
    run.launcher.came_to_front();
    let blocked = run.until("the game runs", |screen| {
        screen.page == Page::Settings(Section::Storage) && screen.storage.blocked.is_some()
    });
    assert!(
        blocked
            .storage
            .blocked
            .as_deref()
            .is_some_and(|why| !why.is_empty()),
        "a line says why CLEAR is off"
    );
    assert!(!blocked.storage.counting);
    run.handle(Event::ClearStorage(StorageClear::Logs));
    let quiet = until_taken(&mut run, true);
    assert!(
        quiet.iter().all(|screen| screen.storage.clearing.is_none()),
        "a clear started while the game held the folder"
    );
    assert!(data.join("logs/sixstar-run-000001.log").exists());
    drop(lock);
    run.launcher.came_to_front();
    run.until("the folder is free", |screen| {
        screen.page == Page::Settings(Section::Storage) && screen.storage.blocked.is_none()
    });

    // Getting ready: a Play whose setup waits says why and holds CLEAR off.
    say(&home, "setup.txt", "wait");
    run.handle(Event::Play);
    run.until("getting ready", |screen| {
        screen.page == Page::Settings(Section::Storage) && matches!(screen.stage, Stage::Getting(_))
    });
    let busy = run.until("CLEAR waits while getting ready", |screen| {
        screen.page == Page::Settings(Section::Storage) && screen.storage.blocked.is_some()
    });
    assert!(matches!(busy.stage, Stage::Getting(_)));
    run.handle(Event::ClearStorage(StorageClear::ShaderCache));
    let quiet = until_taken(&mut run, false);
    assert!(
        quiet.iter().all(|screen| screen.storage.clearing.is_none()),
        "a clear started while SixStar got things ready"
    );
    assert!(data.join("game/cache/many/f0").exists());
    run.handle(Event::CancelGetting);
    run.until("getting ready ended", |screen| {
        !matches!(screen.stage, Stage::Getting(_))
            && screen.page == Page::Settings(Section::Storage)
            && screen.storage.blocked.is_none()
    });

    // While the clear runs, Play waits and says so from the clear's first screen on: its click is
    // refused, and it is accepted once the clear ended.
    run.handle(Event::ClearStorage(StorageClear::ShaderCache));
    let clearing = run.until("clearing the cache", |screen| {
        screen.page == Page::Settings(Section::Storage)
            && screen.storage.clearing == Some(StorageClear::ShaderCache)
    });
    assert!(
        matches!(&clearing.stage, Stage::Blocked(why) if why.contains("Play waits")),
        "Play did not say it waits for the clear: {:?}",
        clearing.stage
    );
    run.handle(Event::Play);
    let mut played_while_clearing = false;
    let cleared = loop {
        let shown = run.next();
        if matches!(shown.stage, Stage::Getting(_) | Stage::Running(_)) {
            played_while_clearing = true;
        }
        if shown.page == Page::Settings(Section::Storage)
            && shown.storage.clearing.is_none()
            && !shown.storage.counting
            && !shown.storage.lines.is_empty()
        {
            break shown;
        }
    };
    assert!(!played_while_clearing, "Play started while the clear ran");
    assert_eq!(bytes_of(&cleared, StorageKind::ShaderCache), Some(0));
    assert!(!cleared.storage.lines[0].error);
    assert_ne!(cleared.storage.lines[0].text, "");
    assert!(!data.join("game/cache/many").exists());
    assert!(data.join("game/data/save.bin").exists());

    // Play works again once the clear ended.
    run.handle(Event::Play);
    run.until("Play after the clear", |screen| {
        matches!(screen.stage, Stage::Getting(_))
    });
    run.handle(Event::CancelGetting);
    run.until("Play cancelled", |screen| {
        !matches!(screen.stage, Stage::Getting(_))
    });
}

/// A read-only folder in the cache stays with its reason in a person's words while the rest of the
/// cache goes; a folder that cannot be read stops the count and opens again once it can.
#[test]
fn what_a_clear_left_and_a_count_that_failed_are_said_on_the_page() {
    let (home, data) = picked_home("storage-left", |data| {
        write(&data.join("game/data/save.bin"), &[1; 4]);
        write(&data.join("game/cache/ok/a.bin"), &[2; 5]);
        write(&data.join("game/cache/ro/b.bin"), &[3; 7]);
        fs::set_permissions(
            data.join("game/cache/ro"),
            fs::Permissions::from_mode(0o500),
        )
        .expect("make the cache folder read-only");
    });
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::ShowSection(Section::Storage));
    let counted = loop {
        let shown = run.next();
        if shown.page == Page::Settings(Section::Storage) && !shown.storage.counting {
            break shown;
        }
    };
    assert_eq!(bytes_of(&counted, StorageKind::ShaderCache), Some(12));

    run.handle(Event::ClearStorage(StorageClear::ShaderCache));
    let cleared = loop {
        let shown = run.next();
        if shown.page == Page::Settings(Section::Storage)
            && shown.storage.clearing.is_none()
            && !shown.storage.counting
            && !shown.storage.lines.is_empty()
        {
            break shown;
        }
    };
    assert_eq!(bytes_of(&cleared, StorageKind::ShaderCache), Some(7));
    assert_eq!(
        cleared.storage.lines.len(),
        2,
        "{:?}",
        cleared.storage.lines
    );
    assert!(!cleared.storage.lines[0].error);
    assert!(
        cleared.storage.lines[1].error,
        "the stayed entry is not in the error colour"
    );
    assert!(
        cleared.storage.lines[1].text.contains("game/cache/ro"),
        "the stayed entry names its path: {}",
        cleared.storage.lines[1].text
    );
    assert!(
        !cleared.storage.lines[1]
            .text
            .trim()
            .ends_with("game/cache/ro"),
        "the stayed entry is a path alone: {}",
        cleared.storage.lines[1].text
    );
    assert!(data.join("game/cache/ro/b.bin").exists());
    assert!(!data.join("game/cache/ok").exists());
    assert_eq!(fs::read(data.join("game/data/save.bin")).unwrap(), [1; 4]);
    fs::set_permissions(
        data.join("game/cache/ro"),
        fs::Permissions::from_mode(0o700),
    )
    .expect("let the folder be removed");
    drop(run);

    // A cache folder that cannot be read stops the count with its sentence; once it can be read,
    // opening the page counts again.
    let (home, data) = picked_home("storage-unreadable", |data| {
        write(&data.join("game/cache/bad/a.bin"), &[4; 3]);
        fs::set_permissions(
            data.join("game/cache/bad"),
            fs::Permissions::from_mode(0o000),
        )
        .expect("make the cache folder unreadable");
    });
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::ShowSection(Section::Storage));
    let failed = run.until("the count failed", |screen| {
        screen.page == Page::Settings(Section::Storage) && !screen.storage.counting
    });
    assert_eq!(failed.storage.lines.len(), 1);
    assert!(failed.storage.lines[0].error);
    assert!(
        failed.storage.lines[0].text.contains("game/cache/bad"),
        "the sentence names the folder: {}",
        failed.storage.lines[0].text
    );
    assert!(
        failed.storage.parts.iter().all(|part| part.bytes.is_none()),
        "sizes were shown of a count that failed"
    );
    fs::set_permissions(
        data.join("game/cache/bad"),
        fs::Permissions::from_mode(0o700),
    )
    .expect("let the folder be read");
    run.handle(Event::Back);
    run.until("Play", |screen| screen.page == Page::Main);
    run.handle(Event::OpenSettings);
    let recount = loop {
        let shown = run.next();
        if shown.page == Page::Settings(Section::Storage) && !shown.storage.counting {
            break shown;
        }
    };
    assert_eq!(bytes_of(&recount, StorageKind::ShaderCache), Some(3));
    assert_eq!(recount.storage.lines, []);
}

/// The stand-in file manager on a bus of the test's own: it records each folder opened and
/// answers after `delay`.
struct FileManager {
    calls: mpsc::Receiver<Vec<String>>,
    replied: Arc<AtomicBool>,
}

fn file_manager(address: &str, delay: Duration) -> FileManager {
    let (connection, messages) = zbus::block_on(async {
        let messages = Builder::address(address)
            .build_message_stream()
            .await
            .expect("connect the file manager");
        let connection = Connection::from(&messages);
        connection
            .request_name("org.freedesktop.FileManager1")
            .await
            .expect("the file manager's name");
        (connection, messages)
    });
    let (sender, calls) = mpsc::channel();
    let replied = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&replied);
    thread::spawn(move || {
        zbus::block_on(async {
            let mut messages = messages;
            while let Some(message) = messages.next().await {
                let Ok(message) = message else { return };
                let header = message.header();
                if header.message_type() != Type::MethodCall
                    || header
                        .member()
                        .is_none_or(|member| member.as_str() != "ShowFolders")
                {
                    continue;
                }
                let (uris, _startup): (Vec<String>, String) = message
                    .body()
                    .deserialize()
                    .expect("ShowFolders' arguments");
                drop(sender.send(uris));
                if !delay.is_zero() {
                    thread::sleep(delay);
                }
                if let Err(error) = connection.reply(&header, &()).await {
                    panic!("answering ShowFolders: {error}");
                }
                flag.store(true, Ordering::SeqCst);
            }
        });
    });
    FileManager { calls, replied }
}

/// A click on a row opens its folder in the file manager without holding the window; a row whose
/// folder is not there yet is not sent; and with no file manager one sentence is shown.
#[test]
fn a_row_opens_its_folder_in_the_file_manager_and_says_when_none_answers() {
    let (home, data) = picked_home("storage-open", |data| {
        write(&data.join("game/data/save.bin"), &[1; 4]);
        write(&data.join("logs/sixstar-run-000001.log"), &[2; 5]);
    });
    let bus = Bus::start(&home.root);
    let manager = file_manager(&bus.address, Duration::from_millis(400));
    let setup = Parts {
        portal: Portal::at(bus.address.clone()),
        ..Parts::default()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::ShowSection(Section::Storage));
    loop {
        let shown = run.next();
        if shown.page == Page::Settings(Section::Storage) && !shown.storage.counting {
            break;
        }
    }

    // Clicking a row's folder: the file manager is asked for the folder, while the window still
    // answers at once.
    run.handle(Event::OpenStorage(StorageKind::GameData));
    run.handle(Event::Back);
    run.until("Play before the file manager answered", |screen| {
        screen.page == Page::Main
    });
    assert!(
        !manager.replied.load(Ordering::SeqCst),
        "the window waited for the file manager"
    );
    let uris = manager
        .calls
        .recv_timeout(Duration::from_secs(5))
        .expect("the folder asked for");
    assert_eq!(
        uris,
        [format!("file://{}", data.join("game/data").display())],
        "the folder the row opens"
    );
    let end = Instant::now() + Duration::from_secs(5);
    while !manager.replied.load(Ordering::SeqCst) && Instant::now() < end {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(manager.replied.load(Ordering::SeqCst));

    // A row whose folder is not there yet is not sent to the file manager.
    run.handle(Event::OpenSettings);
    run.until("Storage", |screen| {
        screen.page == Page::Settings(Section::Storage)
    });
    run.handle(Event::OpenStorage(StorageKind::Proton));
    assert!(
        manager
            .calls
            .recv_timeout(Duration::from_millis(200))
            .is_err(),
        "a missing folder was opened"
    );
    drop(bus);
    drop(run);

    // No file manager and no portal answer: one sentence, nothing else.
    let bus = Bus::start(&home.root);
    let setup = Parts {
        portal: Portal::at(bus.address.clone()),
        ..Parts::default()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::ShowSection(Section::Storage));
    loop {
        let shown = run.next();
        if shown.page == Page::Settings(Section::Storage) && !shown.storage.counting {
            break;
        }
    }
    run.handle(Event::OpenStorage(StorageKind::GameData));
    let refused = run.until("no file manager", |screen| {
        screen.page == Page::Settings(Section::Storage) && !screen.storage.lines.is_empty()
    });
    assert_eq!(refused.storage.lines.len(), 1);
    assert!(refused.storage.lines[0].error);
    assert!(
        refused.storage.lines[0].text.contains("file manager"),
        "the sentence: {}",
        refused.storage.lines[0].text
    );
    drop(bus);
}

/// A row whose main folder is missing opens the first folder its part really has: Game data's
/// downloads in `tools` and Proton's `game/umu`.
#[test]
fn a_row_opens_a_folder_the_part_has_when_its_main_folder_is_missing() {
    let (home, data) = picked_home("storage-open-other", |data| {
        write(&data.join("tools/person/keep.bin"), &[1; 6]);
        write(&data.join("game/umu/umu/default"), &[2; 8]);
    });
    let bus = Bus::start(&home.root);
    let manager = file_manager(&bus.address, Duration::from_millis(10));
    let setup = Parts {
        portal: Portal::at(bus.address.clone()),
        ..Parts::default()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::ShowSection(Section::Storage));
    let shown = loop {
        let shown = run.next();
        if shown.page == Page::Settings(Section::Storage) && !shown.storage.counting {
            break shown;
        }
    };
    for (kind, path) in [
        (StorageKind::GameData, data.join("tools")),
        (StorageKind::Proton, data.join("game/umu")),
    ] {
        let row = shown
            .storage
            .parts
            .iter()
            .find(|part| part.part == kind)
            .expect("the part's row");
        assert!(row.openable, "the row of {kind:?} cannot open its folder");
        run.handle(Event::OpenStorage(kind));
        let uris = manager
            .calls
            .recv_timeout(Duration::from_secs(5))
            .expect("the folder asked for");
        assert_eq!(uris, [format!("file://{}", path.display())], "{kind:?}");
    }
    drop(bus);
    drop(run);
}

/// A count that fails after it reported part of a folder leaves no partial size behind, and
/// opening the page again counts once the folder can be read.
#[test]
fn a_count_that_fails_after_progress_leaves_every_size_unknown_and_counts_again_on_open() {
    let (home, data) = picked_home("storage-failed-partial", |data| {
        let cache = data.join("game/cache");
        fs::create_dir_all(&cache).expect("make the cache folder");
        for index in 0..300 {
            fs::write(cache.join(format!("many{index:03}")), [1]).expect("write a cache file");
        }
        let bad = cache.join("z-bad");
        fs::create_dir_all(&bad).expect("make the bad folder");
        fs::write(bad.join("secret"), [2]).expect("write a cache file");
        fs::set_permissions(&bad, fs::Permissions::from_mode(0o000))
            .expect("make the cache folder unreadable");
    });
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::ShowSection(Section::Storage));
    let failed = run.until("the count failed", |screen| {
        screen.page == Page::Settings(Section::Storage)
            && !screen.storage.counting
            && !screen.storage.lines.is_empty()
    });
    assert!(failed.storage.lines.iter().any(|line| line.error));
    assert!(
        failed.storage.parts.iter().all(|part| part.bytes.is_none()),
        "sizes were left on a count that failed: {:?}",
        failed.storage.parts
    );
    assert_eq!(failed.storage.total, 0);
    fs::set_permissions(
        data.join("game/cache/z-bad"),
        fs::Permissions::from_mode(0o700),
    )
    .expect("let the folder be read");
    run.handle(Event::Back);
    run.until("Play", |screen| screen.page == Page::Main);
    run.handle(Event::OpenSettings);
    let recount = loop {
        let shown = run.next();
        if shown.page == Page::Settings(Section::Storage) && !shown.storage.counting {
            break shown;
        }
    };
    assert_eq!(bytes_of(&recount, StorageKind::ShaderCache), Some(301));
    assert_eq!(recount.storage.lines, []);
}

/// An own build's row in Storage is named once in its one-line form: `<name> (<host>/<owner>)`.
#[test]
fn an_own_build_is_named_once_in_storage() {
    let home = Home::new("storage-own-name");
    let link = "https://forge.example/maker/larp";
    let build = builds::larp_build(link).expect("the link's build");
    let mut settings = picked(&home);
    settings.own_builds.add(link, true);
    settings.own_builds.set_program(&build.id, "bin/larp.exe");
    settings.build = Some(build.id.clone());
    keep(&home, &settings);
    let data = home.folders().data;
    fs::create_dir_all(&data).expect("the data folder");
    let source = builds::Source::of(&build);
    let maker = data.join("tools").join(format!("maker-{}", source.key()));
    let slot = maker.join("v1.3.1");
    write(&slot.join("files/bin/larp.exe"), b"MZ");
    write(
        &slot.join("record.json"),
        &serde_json::to_vec(&serde_json::json!({
            "sha256": "0".repeat(64),
            "kind": "Zip",
            "entries": [[std::ffi::OsString::from("bin/larp.exe"), {
                "File": {
                    "size": 2,
                    "sha256": "9b8db510ef42b8ed54a3712636fda55a4f8cfcd5493e20b74ab00cd4f3979f2d",
                    "executable": false,
                }
            }]],
        }))
        .expect("the version's record"),
    );
    write(
        &maker.join(".installed.json"),
        &serde_json::to_vec(&serde_json::json!({
            "source": source,
            "name": "larp",
            "version": "v1.3.1",
            "published": 1,
            "fraction": "",
            "alternate": false,
            "sha256": "0".repeat(64),
        }))
        .expect("the installed record"),
    );
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::ShowSection(Section::Storage));
    let counted = loop {
        let shown = run.next();
        if shown.page == Page::Settings(Section::Storage) && !shown.storage.counting {
            break shown;
        }
    };
    let game = counted
        .storage
        .parts
        .iter()
        .find(|part| part.part == StorageKind::GameData)
        .expect("game data");
    assert_eq!(game.builds.len(), 1, "{:?}", game.builds);
    assert_eq!(game.builds[0].name, "larp (forge.example/maker) v1.3.1");
}
