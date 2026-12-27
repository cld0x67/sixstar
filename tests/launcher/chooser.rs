//! Choose opens the desktop's own window through the desktop portal; where none answers, the slot
//! asks for the path to be typed (C1-a). Each test runs a bus of its own with a portal of its own on
//! it, never the session's.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use futures_util::StreamExt;
use rustix::process::{Pid, Signal, kill_process};
use sixstar::engine::hardware::Problem;
use sixstar::engine::mods::Store;
use sixstar::ui::{
    Choice, Event, ModAction, Origin, Page, Portal, PortalError, Slot, Stage, Which,
};
use zbus::connection::Builder;
use zbus::message::Type;
use zbus::names::{InterfaceName, MemberName};
use zbus::{Connection, Message, MessageStream, ObjectPath, OwnedVariant, Variant};

use crate::{FakeCheck, Home, Run, Setup};

/// A D-Bus daemon of the test's own, with no service it could start by itself.
pub(crate) struct Bus {
    daemon: Child,
    pub(crate) address: String,
    /// A socket's path has room for about a hundred bytes: the build's folder is too deep.
    _sockets: tempfile::TempDir,
}

impl Bus {
    pub(crate) fn start(folder: &Path) -> Self {
        let sockets = tempfile::Builder::new()
            .prefix("sixstar-bus")
            .tempdir()
            .expect("create the bus's folder");
        let config = folder.join("bus.conf");
        fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n<busconfig>\
                 <type>session</type><listen>unix:tmpdir={}</listen><auth>EXTERNAL</auth>\
                 <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                 <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>\n",
                sockets.path().display()
            ),
        )
        .expect("write the bus's config");
        // `timeout` ends the daemon even when the test dies before its `Drop`.
        let mut daemon = Command::new("timeout")
            .args(["120", "dbus-daemon", "--nofork", "--print-address"])
            .arg(format!("--config-file={}", config.display()))
            .stdout(Stdio::piped())
            .spawn()
            .expect("start dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("the daemon's output"))
            .read_line(&mut address)
            .expect("read the bus's address");
        let address = address.trim().to_owned();
        assert!(address.starts_with("unix:"), "no address: {address:?}");
        Self {
            daemon,
            address,
            _sockets: sockets,
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let pid = Pid::from_raw(i32::try_from(self.daemon.id()).expect("a process id"))
            .expect("a process id");
        // A daemon that already ended takes no signal; `wait` collects it all the same.
        let _signalled = kill_process(pid, Signal::TERM);
        drop(self.daemon.wait());
    }
}

/// How the test's portal ends a choice.
#[derive(Clone)]
pub(crate) enum Answer {
    Chosen(String),
    /// Each choice the next of these, and closes the window once they are used up.
    InTurn(Vec<String>),
    Cancelled,
    Failed,
    /// Opens its window, then ends without an answer.
    Vanishes,
}

/// What the test's portal was asked.
#[derive(Debug, PartialEq)]
pub(crate) struct Asked {
    pub(crate) method: String,
    pub(crate) title: String,
    pub(crate) directory: bool,
    pub(crate) current_folder: Option<Vec<u8>>,
    pub(crate) current_name: Option<String>,
    /// The `filters` option: each filter's name and its `(type, pattern)` rules.
    pub(crate) filters: Vec<(String, Vec<(u32, String)>)>,
}

/// Owns the portal's name on `bus` and answers every choice with `answer`.
pub(crate) fn portal(bus: &Bus, answer: Answer) -> mpsc::Receiver<Asked> {
    let (connection, messages) = zbus::block_on(async {
        // Listening starts before the name is taken: a call that comes before the thread runs
        // waits in the stream instead of being dropped.
        let messages = Builder::address(bus.address.as_str())
            .build_message_stream()
            .await
            .expect("connect the test's portal");
        let connection = Connection::from(&messages);
        connection
            .request_name("org.freedesktop.portal.Desktop")
            .await
            .expect("the portal's name");
        (connection, messages)
    });
    let (sender, asked) = mpsc::channel();
    thread::spawn(move || {
        zbus::block_on(serve(&connection, messages, &answer, &sender));
    });
    asked
}

async fn serve(
    connection: &Connection,
    mut messages: MessageStream,
    answer: &Answer,
    asked: &mpsc::Sender<Asked>,
) {
    let mut turn = 0;
    while let Some(message) = messages.next().await {
        let Ok(message) = message else { return };
        let header = message.header();
        let method = header.member().map_or_default(MemberName::as_str);
        if header.message_type() != Type::MethodCall || !matches!(method, "OpenFile" | "SaveFile") {
            continue;
        }
        let (_parent, title, options): (String, String, HashMap<String, OwnedVariant>) =
            message.body().deserialize().expect("OpenFile's arguments");
        let text = |name: &str| -> Option<String> {
            String::try_from(options.get(name)?.try_clone().ok()?).ok()
        };
        let token = text("handle_token").expect("a handle token");
        let sender = header.sender().expect("a caller").to_string();
        let handle = format!(
            "/org/freedesktop/portal/desktop/request/{}/{token}",
            sender.trim_start_matches(':').replace('.', "_")
        );
        connection
            .reply(
                &header,
                &ObjectPath::try_from(handle.as_str()).expect("a path"),
            )
            .await
            .expect("answer OpenFile");
        let directory = options
            .get("directory")
            .and_then(|value| bool::try_from(value).ok())
            .unwrap_or(false);
        let current_folder = options
            .get("current_folder")
            .and_then(|value| Vec::<u8>::try_from(value.try_clone().ok()?).ok());
        let current_name = text("current_name");
        let filters = options
            .get("filters")
            .and_then(|value| {
                Vec::<(String, Vec<(u32, String)>)>::try_from(value.try_clone().ok()?).ok()
            })
            .unwrap_or_default();
        drop(asked.send(Asked {
            method: method.to_owned(),
            title,
            directory,
            current_folder,
            current_name,
            filters,
        }));
        let chosen = |uri: &String| {
            (
                0,
                HashMap::from([("uris", Variant::from(vec![uri.clone()]))]),
            )
        };
        let (code, results): (u32, HashMap<&str, Variant<'_>>) = match answer {
            Answer::Chosen(uri) => chosen(uri),
            Answer::InTurn(uris) => {
                let this = uris.get(turn);
                turn += 1;
                this.map_or_else(|| (1, HashMap::new()), chosen)
            }
            Answer::Cancelled => (1, HashMap::new()),
            Answer::Failed => (2, HashMap::new()),
            // Its connection closes with the thread, which gives up the portal's name.
            Answer::Vanishes => return,
        };
        connection
            .emit_signal(
                Some(sender.as_str()),
                handle.as_str(),
                "org.freedesktop.portal.Request",
                "Response",
                &(code, results),
            )
            .await
            .expect("send the answer");
    }
}

/// A desktop portal that answers `OpenURI.OpenURI` with `code`, and reports each address it was
/// asked to open.
fn uri_portal(bus: &Bus, code: u32) -> mpsc::Receiver<String> {
    let (connection, messages) = zbus::block_on(async {
        let messages = Builder::address(bus.address.as_str())
            .build_message_stream()
            .await
            .expect("connect the test's portal");
        let connection = Connection::from(&messages);
        connection
            .request_name("org.freedesktop.portal.Desktop")
            .await
            .expect("the portal's name");
        (connection, messages)
    });
    let (sender, asked) = mpsc::channel();
    thread::spawn(move || {
        zbus::block_on(async {
            let mut messages = messages;
            while let Some(message) = messages.next().await {
                let Ok(message) = message else { return };
                let header = message.header();
                let method = header.member().map_or_default(MemberName::as_str);
                let interface = header.interface().map(InterfaceName::as_str);
                if header.message_type() != Type::MethodCall
                    || method != "OpenURI"
                    || interface != Some("org.freedesktop.portal.OpenURI")
                {
                    continue;
                }
                let (_parent, uri, options): (String, String, HashMap<String, OwnedVariant>) =
                    message.body().deserialize().expect("OpenURI's arguments");
                let token = options
                    .get("handle_token")
                    .and_then(|value| String::try_from(value.try_clone().ok()?).ok())
                    .expect("a handle token");
                let caller = header.sender().expect("a caller").to_string();
                let handle = format!(
                    "/org/freedesktop/portal/desktop/request/{}/{token}",
                    caller.trim_start_matches(':').replace('.', "_")
                );
                connection
                    .reply(
                        &header,
                        &ObjectPath::try_from(handle.as_str()).expect("a path"),
                    )
                    .await
                    .expect("answer OpenURI");
                drop(sender.send(uri));
                let none: HashMap<&str, Variant<'_>> = HashMap::new();
                connection
                    .emit_signal(
                        Some(caller.as_str()),
                        handle.as_str(),
                        "org.freedesktop.portal.Request",
                        "Response",
                        &(code, none),
                    )
                    .await
                    .expect("send the answer");
            }
        });
    });
    asked
}

/// A desktop whose file windows stand until the test answers one or SixStar closes it.
pub(crate) struct Desktop {
    connection: Connection,
    windows: Arc<(Mutex<Windows>, Condvar)>,
}

#[derive(Default)]
struct Windows {
    asked: usize,
    /// Each window that stands: its request, and who asked for it.
    open: Vec<(String, String)>,
}

impl Desktop {
    /// Owns the portal's name on `bus`. A slow one opens its first window only once it is asked for
    /// the second.
    pub(crate) fn on(bus: &Bus, is_slow: bool) -> Self {
        let (connection, messages) = zbus::block_on(async {
            let messages = Builder::address(bus.address.as_str())
                .build_message_stream()
                .await
                .expect("connect the test's desktop");
            let connection = Connection::from(&messages);
            connection
                .request_name("org.freedesktop.portal.Desktop")
                .await
                .expect("the portal's name");
            (connection, messages)
        });
        let desktop = Self {
            connection,
            windows: Arc::default(),
        };
        let (connection, windows) = (desktop.connection.clone(), Arc::clone(&desktop.windows));
        thread::spawn(move || {
            zbus::block_on(async move {
                let mut unopened = Vec::new();
                let mut messages = messages;
                while let Some(message) = messages.next().await {
                    let Ok(message) = message else { return };
                    let header = message.header();
                    if header.message_type() != Type::MethodCall {
                        continue;
                    }
                    let member = header.member().map_or_default(MemberName::as_str);
                    match member {
                        "OpenFile" | "SaveFile" => {
                            let opening = {
                                let (windows, _) = &*windows;
                                let mut open = windows.lock().expect("the windows");
                                open.asked += 1;
                                unopened.push(message.clone());
                                let wanted = if is_slow { 2 } else { 1 };
                                if open.asked >= wanted {
                                    std::mem::take(&mut unopened)
                                } else {
                                    Vec::new()
                                }
                            };
                            let mut opened = Vec::with_capacity(opening.len());
                            for call in opening {
                                opened.push(open_window(&connection, &call).await);
                            }
                            if !opened.is_empty() {
                                let (windows, _) = &*windows;
                                let mut open = windows.lock().expect("the windows");
                                open.open.extend(opened);
                            }
                        }
                        "Close" => {
                            let closed = header.path().map(ToString::to_string);
                            let (windows, _) = &*windows;
                            let mut open = windows.lock().expect("the windows");
                            open.open
                                .retain(|(request, _)| Some(request) != closed.as_ref());
                        }
                        _ => {}
                    }
                    let (_, changed) = &*windows;
                    changed.notify_all();
                }
            });
        });
        desktop
    }

    /// Waits until windows were asked for `asked` times and `open` of them stand.
    pub(crate) fn until(&self, what: &str, asked: usize, open: usize) {
        let (windows, changed) = &*self.windows;
        let (windows, _) = changed
            .wait_timeout_while(
                windows.lock().expect("the windows"),
                Duration::from_secs(10),
                |windows| (windows.asked, windows.open.len()) != (asked, open),
            )
            .expect("the windows");
        let now = (windows.asked, windows.open.len());
        drop(windows);
        assert_eq!(now, (asked, open), "{what}: asked for, open");
    }

    /// Answers the window that stands with the file or folder at `path`.
    pub(crate) fn answer(&self, path: &Path) {
        let (windows, _) = &*self.windows;
        let standing = windows.lock().expect("the windows").open.pop();
        let (request, caller) = standing.expect("a window that stands");
        let uris = Variant::from(vec![format!("file://{}", path.display())]);
        zbus::block_on(self.connection.emit_signal(
            Some(caller.as_str()),
            request.as_str(),
            "org.freedesktop.portal.Request",
            "Response",
            &(0_u32, HashMap::from([("uris", uris)])),
        ))
        .expect("send the answer");
    }
}

async fn open_window(connection: &Connection, call: &Message) -> (String, String) {
    let window = request_of(call);
    connection
        .reply(
            &call.header(),
            &ObjectPath::try_from(window.0.as_str()).expect("a path"),
        )
        .await
        .expect("open the window");
    window
}

/// The request a call for a file window makes, by its path, and its caller.
fn request_of(call: &Message) -> (String, String) {
    let (_parent, _title, options): (String, String, HashMap<String, OwnedVariant>) =
        call.body().deserialize().expect("the window's arguments");
    let token = options["handle_token"].try_clone().expect("a token");
    let token = String::try_from(token).expect("a token");
    let caller = call.header().sender().expect("a caller").to_string();
    let name = caller.trim_start_matches(':').replace('.', "_");
    (
        format!("/org/freedesktop/portal/desktop/request/{name}/{token}"),
        caller,
    )
}

/// A double click on Choose, also where the desktop is slower than the person: the first window
/// goes, and the answer of the one that stands counts.
#[test]
fn a_double_click_leaves_one_window_whose_answer_counts() {
    for is_slow in [false, true] {
        let home = Home::new("double-click");
        let game = home.game_folder("my-game");
        let bus = Bus::start(&home.root);
        let desktop = Desktop::on(&bus, is_slow);
        let mut run = Run::start_with(
            &home,
            &FakeCheck::default(),
            Setup {
                portal: Portal::at(bus.address.clone()),
                ..Setup::default()
            },
        );
        run.handle(Event::ChooseFolder);
        desktop.until("the first click", 1, usize::from(!is_slow));
        run.handle(Event::ChooseFolder);
        desktop.until("the second click", 2, 1);
        desktop.answer(&game);
        let screen = run.until("the chosen folder", |screen| screen.folder.path().is_some());
        assert_eq!(screen.folder.path(), Some(game.as_path()));
    }
}

/// Another program saves a file at the chosen place while the window stands, which can have asked
/// about none there.
#[test]
fn a_file_that_comes_behind_the_window_for_the_settings_stays() {
    let home = Home::new("export-behind");
    let bus = Bus::start(&home.root);
    let desktop = Desktop::on(&bus, false);
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..Setup::default()
        },
    );
    run.until("the check answered", |screen| {
        screen.stage != Stage::Checking
    });
    let target = home.root.join("settings.ini");
    run.handle(Event::Export);
    desktop.until("the window to save in", 1, 1);
    fs::write(&target, "another program's").expect("a file that comes");
    desktop.answer(&target);
    let asked = run.until("the question", |screen| screen.replacing.is_some());
    let theirs = fs::read_to_string(&target).expect("their file");
    assert_eq!(theirs, "another program's");
    let question = asked.replacing.expect("the question");
    run.handle(Event::AnswerReplace(question.number, true));
    run.until("the export", |screen| {
        screen
            .more
            .graphics
            .notice
            .as_ref()
            .is_some_and(|notice| !notice.failed)
    });
    let ours = fs::read_to_string(&target).expect("the export");
    assert!(ours.starts_with("[larp-settings]"), "{ours}");
}

/// The filters a file chooser for `extension` asks the portal for: the kind first and "All files"
/// second, the kind's globs in every case.
pub(crate) fn filters(name: &str, extension: &str) -> Vec<(String, Vec<(u32, String)>)> {
    let patterns: &[&str] = match extension {
        "exe" => &[
            "*.exe", "*.Exe", "*.eXe", "*.EXe", "*.exE", "*.ExE", "*.eXE", "*.EXE",
        ],
        "zip" => &[
            "*.zip", "*.Zip", "*.zIp", "*.ZIp", "*.ziP", "*.ZiP", "*.zIP", "*.ZIP",
        ],
        "ini" => &[
            "*.ini", "*.Ini", "*.iNi", "*.INi", "*.inI", "*.InI", "*.iNI", "*.INI",
        ],
        other => panic!("no expected globs for {other}"),
    };
    let patterns = patterns.iter().map(|p| (0, (*p).to_owned())).collect();
    vec![
        (name.to_owned(), patterns),
        ("All files".to_owned(), vec![(0, "*".to_owned())]),
    ]
}

#[test]
fn a_folder_is_chosen_in_the_portals_window() {
    let home = Home::new("portal-folder");
    let bus = Bus::start(&home.root);
    let asked = portal(
        &bus,
        Answer::Chosen("file:///mnt/my%20games/f%C3%BCr%FF".to_owned()),
    );
    let chosen = Portal::at(bus.address.clone())
        .choose(Choice::Slot(Which::Folder), Some(Path::new("/mnt")))
        .expect("a choice");
    assert_eq!(
        chosen,
        Some(PathBuf::from(std::ffi::OsString::from(
            <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(
                b"/mnt/my games/f\xc3\xbcr\xff"
            )
        )))
    );
    assert_eq!(
        asked.recv().expect("the portal was asked"),
        Asked {
            method: "OpenFile".to_owned(),
            title: "Game folder".to_owned(),
            directory: true,
            current_folder: Some(b"/mnt\0".to_vec()),
            current_name: None,
            filters: Vec::new(),
        }
    );
}

#[test]
fn an_exe_is_chosen_as_a_file_and_a_closed_window_chooses_nothing() {
    let home = Home::new("portal-exe");
    let bus = Bus::start(&home.root);
    let asked = portal(&bus, Answer::Cancelled);
    let chosen = Portal::at(bus.address.clone())
        .choose(Choice::Slot(Which::Exe), None)
        .expect("an answer");
    assert_eq!(chosen, None);
    assert_eq!(
        asked.recv().expect("the portal was asked"),
        Asked {
            method: "OpenFile".to_owned(),
            title: "Game exe".to_owned(),
            directory: false,
            current_folder: None,
            current_name: None,
            filters: filters("Programs", "exe"),
        }
    );
}

#[test]
fn a_portal_that_fails_or_is_not_there_is_an_error() {
    let home = Home::new("portal-errors");
    let bus = Bus::start(&home.root);
    let nobody = Portal::at(bus.address.clone()).choose(Choice::Slot(Which::Folder), None);
    assert!(
        matches!(nobody, Err(PortalError::Bus(_))),
        "no portal on the bus: {nobody:?}"
    );
    let _asked = portal(&bus, Answer::Failed);
    let failed = Portal::at(bus.address.clone()).choose(Choice::Slot(Which::Folder), None);
    assert!(
        matches!(failed, Err(PortalError::Ended(2))),
        "the portal failed: {failed:?}"
    );
}

#[test]
fn a_portal_that_ends_with_its_window_open_lets_the_path_be_typed() {
    let home = Home::new("portal-vanishes");
    let bus = Bus::start(&home.root);
    let asked = portal(&bus, Answer::Vanishes);
    let (sender, answer) = mpsc::channel();
    let portal_at = Portal::at(bus.address.clone());
    thread::spawn(move || {
        drop(sender.send(portal_at.choose(Choice::Slot(Which::Folder), None)));
    });
    asked.recv().expect("the portal was asked");
    let answer = answer
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("an answer once the portal ended");
    assert!(
        matches!(answer, Err(PortalError::Gone)),
        "the portal ended: {answer:?}"
    );

    let _asked = portal(&bus, Answer::Vanishes);
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..Setup::default()
        },
    );
    run.handle(Event::ChooseFolder);
    run.until("the box to type in", |screen| {
        matches!(screen.folder, Slot::Typing { .. })
    });
}

#[test]
fn change_runs_the_search_on_what_the_portal_chose() {
    let home = Home::new("portal-search");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let bus = Bus::start(&home.root);
    let _asked = portal(&bus, Answer::Chosen(format!("file://{}", game.display())));
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..Setup::default()
        },
    );
    run.handle(Event::ChooseFolder);
    let screen = run.until("the exe is found", |screen| {
        matches!(screen.exe, Slot::Filled { .. })
    });
    assert_eq!(
        screen.folder,
        Slot::Filled {
            path: game,
            origin: Origin::Chosen
        }
    );
    assert_eq!(
        screen.exe,
        Slot::Filled {
            path: exe,
            origin: Origin::FoundInside
        }
    );
}

#[test]
fn local_file_and_folder_each_need_their_own_confirmation() {
    let home = Home::new("mod-chooser");
    let game = home.game_folder("original");
    let exe = home.exe("original/game.exe");
    let mut settings = home.settings();
    settings.game_folder = Some(game);
    settings.game_exe = Some(exe);
    settings.save(&home.folders().config).unwrap();
    let file = home.file("kit/shade.dll", b"shade");
    home.file("kit/sizes.ini", b"small");
    let folder = file.parent().unwrap();
    let bus = Bus::start(&home.root);
    let choices = [file.as_path(), folder, folder].map(|path| format!("file://{}", path.display()));
    let asked = portal(&bus, Answer::InTurn(choices.to_vec()));
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..Setup::default()
        },
    );
    run.handle(Event::OpenMods);
    let first = run.until("the empty catalogue", |s| s.page == Page::Mods);
    assert_eq!(first.mods.cards, []);
    let data = home.folders().data;
    for (request, directory, count) in [(1, false, 1), (2, true, 2), (3, true, 2)] {
        let action = if directory {
            ModAction::ChooseFolder(request)
        } else {
            ModAction::ChooseFile(request)
        };
        run.handle(Event::Mod(action));
        let shown = run.until("the inspected selection", |s| {
            s.mods
                .warning
                .as_ref()
                .is_some_and(|w| w.request == request)
        });
        let warning = shown.mods.warning.unwrap();
        assert_eq!(warning.count, count);
        assert_eq!(warning.name, if directory { "kit" } else { "shade.dll" });
        assert_eq!(asked.recv().unwrap().directory, directory);
        assert_eq!(Store::read(&data).unwrap(), Store::default());
        if request == 1 {
            run.handle(Event::Mod(ModAction::Discard(request)));
        } else if request == 2 {
            run.handle(Event::Back);
            run.handle(Event::OpenMods);
        }
    }
    let before = home.settings();
    for request in [2, 3, 3] {
        run.handle(Event::Mod(ModAction::Confirm(request)));
    }
    let shown = run.until(
        "one enabled copy",
        |s| matches!(s.mods.cards.as_slice(), [card] if card.enabled == Some(true)),
    );
    let item = &shown.mods.cards[0];
    assert_eq!(item.name, "kit");
    let stored = Store::read(&data).unwrap();
    assert!(stored.installed()[0].is_local());
    let view = data.join("tools/.mods/current/active");
    assert_eq!(fs::read(view.join("shade.dll")).unwrap(), b"shade");
    assert_eq!(fs::read(view.join("sizes.ini")).unwrap(), b"small");
    let moved = home.root.join("kit-moved");
    fs::rename(folder, &moved).unwrap();
    assert_eq!(fs::read(view.join("shade.dll")).unwrap(), b"shade");
    run.handle(Event::Mod(ModAction::Remove(item.key.clone())));
    run.until("removed", |s| s.mods.cards.is_empty());
    assert_eq!(Store::read(&data).unwrap(), Store::default());
    assert_eq!(fs::read(moved.join("shade.dll")).unwrap(), b"shade");
    assert_eq!(fs::read(moved.join("sizes.ini")).unwrap(), b"small");
    assert_eq!(home.settings(), before);
}

/// Settings that name a game, and a window whose portal gives these choices in turn.
fn choosing(home: &Home, bus: &Bus, choices: &[PathBuf]) -> Run {
    let mut settings = home.settings();
    settings.game_folder = Some(home.game_folder("original"));
    settings.game_exe = Some(home.exe("original/game.exe"));
    settings
        .save(&home.folders().config)
        .expect("keep the settings");
    let choices = choices
        .iter()
        .map(|path| format!("file://{}", path.display()))
        .collect();
    drop(portal(bus, Answer::InTurn(choices)));
    let mut run = Run::start_with(
        home,
        &FakeCheck::default(),
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..Setup::default()
        },
    );
    run.handle(Event::OpenMods);
    run.until("the empty catalogue", |s| s.page == Page::Mods);
    run
}

/// A home or a downloads folder on another drive: the person never sees that they pass a link.
#[test]
fn a_mod_is_found_through_a_linked_folder_and_refused_as_a_link() {
    let home = Home::new("mod-behind-a-link");
    let file = home.file("kit/shade.dll", b"shade");
    let [linked, twice] = ["linked", "twice"].map(|name| home.root.join(name));
    symlink(file.parent().unwrap(), &linked).unwrap();
    symlink(&linked, &twice).unwrap();
    symlink(&file, file.with_file_name("other.dll")).unwrap();
    let bus = Bus::start(&home.root);
    let choices = [
        linked.join("shade.dll"),
        twice.join("shade.dll"),
        linked.join("other.dll"),
        linked.clone(),
    ];
    let mut run = choosing(&home, &bus, &choices);
    for request in [1, 2] {
        run.handle(Event::Mod(ModAction::ChooseFile(request)));
        let shown = run.until("the inspected selection", |s| {
            s.mods
                .warning
                .as_ref()
                .is_some_and(|w| w.request == request)
        });
        assert_eq!(shown.mods.warning.unwrap().name, "shade.dll");
        run.handle(Event::Mod(ModAction::Discard(request)));
    }
    for (choose, name) in [
        (ModAction::ChooseFile(3), "other.dll"),
        (ModAction::ChooseFolder(4), "linked"),
    ] {
        run.handle(Event::Mod(choose));
        let shown = run.until("the refused link", |s| {
            s.mods
                .problem
                .as_ref()
                .is_some_and(|why| why.contains(name))
        });
        assert_eq!(shown.mods.warning, None);
    }
    assert_eq!(Store::read(&home.folders().data).unwrap(), Store::default());
}

#[test]
fn an_edited_mod_is_removed_and_added_again_from_the_window() {
    let home = Home::new("mod-again");
    let file = home.file("kit/shade.dll", b"shade");
    let bus = Bus::start(&home.root);
    let mut run = choosing(&home, &bus, &[file.clone(), file.clone()]);
    let loads = home
        .folders()
        .data
        .join("tools/.mods/current/active/shade.dll");
    for request in [1, 2] {
        run.handle(Event::Mod(ModAction::ChooseFile(request)));
        run.until("the inspected selection", |s| s.mods.warning.is_some());
        run.handle(Event::Mod(ModAction::Confirm(request)));
        let shown = run.until(
            "one enabled copy",
            |s| matches!(s.mods.cards.as_slice(), [card] if card.enabled == Some(true)),
        );
        assert_eq!(fs::read(&loads).unwrap(), b"shade");
        if request == 1 {
            fs::write(&loads, b"brighter").unwrap();
            let key = shown.mods.cards[0].key.clone();
            run.handle(Event::Mod(ModAction::Remove(key)));
            run.until("removed", |s| s.mods.cards.is_empty());
            assert!(!loads.is_symlink());
        }
    }
    assert_eq!(fs::read(file).unwrap(), b"shade");
}

#[test]
fn without_a_portal_the_path_is_typed_and_searched_from() {
    let home = Home::new("typed");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let check = FakeCheck::finding(vec![Problem::NoDesktopPortal {
        package: Some("xdg-desktop-portal-gtk"),
    }]);
    let mut run = Run::start(&home, &check);
    let sentence = "The file chooser needs xdg-desktop-portal-gtk. Until it's installed, type the \
                    path.";
    let screen = run.until("the check answered", |screen| {
        matches!(screen.stage, Stage::Advised(_))
    });
    assert_eq!(screen.stage, Stage::Advised(sentence.to_owned()));

    run.handle(Event::ChooseExe);
    let screen = run.until("the slot asks for the path", |screen| {
        matches!(screen.exe, Slot::Typing { .. })
    });
    assert_eq!(
        screen.exe,
        Slot::Typing {
            sentence: sentence.to_owned(),
            earlier: Box::default(),
        }
    );

    run.handle(Event::Typed(Which::Exe, exe));
    let screen = run.until("the folder is found", |screen| {
        matches!(screen.folder, Slot::Filled { .. })
    });
    assert_eq!(
        screen.folder,
        Slot::Filled {
            path: game,
            origin: Origin::FoundInside
        }
    );
}

/// W9-a, W9-b: the save dialog asks the portal's SaveFile with larp's file name suggested, and
/// the import chooser its OpenFile.
#[test]
fn export_asks_the_portal_to_save_with_the_larp_file_name() {
    let home = Home::new("portal-settings-file");
    let bus = Bus::start(&home.root);
    let asked = portal(
        &bus,
        Answer::InTurn(vec![
            "file:///mnt/out.ini".to_owned(),
            "file:///mnt/in.ini".to_owned(),
        ]),
    );
    let portal = Portal::at(bus.address.clone());
    assert_eq!(
        portal.choose(Choice::ExportSave, None).expect("a choice"),
        Some(PathBuf::from("/mnt/out.ini"))
    );
    assert_eq!(
        asked.recv().expect("the portal was asked"),
        Asked {
            method: "SaveFile".to_owned(),
            title: "Export settings".to_owned(),
            directory: false,
            current_folder: None,
            current_name: Some("larp-settings-export.ini".to_owned()),
            filters: filters("Settings", "ini"),
        }
    );
    assert_eq!(
        portal.choose(Choice::SettingsFile, None).expect("a choice"),
        Some(PathBuf::from("/mnt/in.ini"))
    );
    assert_eq!(
        asked.recv().expect("the portal was asked"),
        Asked {
            method: "OpenFile".to_owned(),
            title: "Import settings".to_owned(),
            directory: false,
            current_folder: None,
            current_name: None,
            filters: filters("Settings", "ini"),
        }
    );
}

/// The report, the save set and a mod's file each offer archives first and all files second;
/// the export save set keeps its suggested name.
#[test]
fn the_archive_choosers_offer_zip_first_and_all_files_second() {
    let home = Home::new("portal-archives");
    let bus = Bus::start(&home.root);
    let asked = portal(&bus, Answer::Cancelled);
    let portal = Portal::at(bus.address.clone());
    let cases = [
        (
            Choice::ReportSave,
            "SaveFile",
            "Save report",
            Some("sixstar-report.zip".to_owned()),
        ),
        (
            Choice::SaveSet {
                name: "sixstar-saves-set-2026.zip".to_owned(),
            },
            "SaveFile",
            "Export save set",
            Some("sixstar-saves-set-2026.zip".to_owned()),
        ),
        (Choice::SaveArchive, "OpenFile", "Import save set", None),
        (Choice::ModFile, "OpenFile", "Choose a mod file", None),
    ];
    for (choice, method, title, current_name) in cases {
        portal.choose(choice, None).expect("a choice");
        assert_eq!(
            asked.recv().expect("the portal was asked"),
            Asked {
                method: method.to_owned(),
                title: title.to_owned(),
                directory: false,
                current_folder: None,
                current_name,
                filters: filters("Archives", "zip"),
            },
            "{title}"
        );
    }
}

/// F4, F5: a typed mod path that is missing, relative or the other kind each says so, and the two
/// kinds ask for their own.
#[test]
fn a_mod_path_box_names_what_is_wrong_with_the_typed_path() {
    let home = Home::new("mod-typed-errors");
    let file = home.file("kit/shade.dll", b"shade");
    let folder = home.root.join("empty-mod-folder");
    fs::create_dir_all(&folder).unwrap();
    let mut settings = home.settings();
    settings.game_folder = Some(home.game_folder("original"));
    settings.game_exe = Some(home.exe("original/game.exe"));
    settings
        .save(&home.folders().config)
        .expect("keep the settings");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.handle(Event::OpenMods);
    run.until("the empty catalogue", |s| s.page == Page::Mods);
    let mut problems = Vec::new();
    for (request, folder_choice, path) in [
        (1, false, home.root.join("absent/shade.dll")),
        (2, true, home.root.join("absent-folder")),
        (3, false, PathBuf::from("kit/shade.dll")),
        (4, false, folder),
        (5, true, file),
    ] {
        let choose = if folder_choice {
            ModAction::ChooseFolder(request)
        } else {
            ModAction::ChooseFile(request)
        };
        run.handle(Event::Mod(choose));
        let typing = run.until("the box takes the path", |s| s.mods.typing.is_some());
        assert_eq!(
            typing.mods.typing.as_ref().map(|typing| typing.folder),
            Some(folder_choice)
        );
        run.handle(Event::Mod(ModAction::Typed(path)));
        let failed = run.until("the path refused", |s| {
            s.mods.problem.is_some() && s.mods.typing.is_none()
        });
        problems.push(failed.mods.problem.expect("the sentence"));
    }
    let [
        missing_file,
        missing_folder,
        relative,
        wrong_file,
        wrong_folder,
    ]: [String; 5] = problems.try_into().expect("five sentences");
    assert_ne!(missing_file, relative, "a relative path is named as such");
    assert_ne!(missing_file, wrong_file, "a wrong kind is named as such");
    assert_ne!(relative, wrong_file, "a wrong kind is named as such");
    assert_ne!(
        wrong_file, wrong_folder,
        "each kind asks for the kind it needs"
    );
    assert_ne!(missing_file, missing_folder);
}

/// W4, F5: the box blames the missing portal only when the check found it missing; a chooser
/// that opened and failed says that instead.
#[test]
fn a_mod_box_blames_the_portal_only_when_it_is_missing() {
    const NO_CHOOSER: &str =
        "The file chooser needs xdg-desktop-portal. Until it's installed, type the path.";
    let open = |home: &Home, check: &FakeCheck, portal: Portal| {
        let mut settings = home.settings();
        settings.game_folder = Some(home.game_folder("original"));
        settings.game_exe = Some(home.exe("original/game.exe"));
        settings
            .save(&home.folders().config)
            .expect("keep the settings");
        let mut run = Run::start_with(
            home,
            check,
            Setup {
                portal,
                ..Setup::default()
            },
        );
        run.until("the check answered", |s| s.stage != Stage::Checking);
        run.handle(Event::OpenMods);
        run.until("the empty catalogue", |s| s.page == Page::Mods);
        run
    };
    let why = |run: &mut Run, request: i32, folder: bool| -> String {
        run.handle(Event::Mod(if folder {
            ModAction::ChooseFolder(request)
        } else {
            ModAction::ChooseFile(request)
        }));
        run.until("the box takes the path", |s| s.mods.typing.is_some())
            .mods
            .typing
            .expect("the box")
            .why
    };

    // The check found the portal missing: its package is named.
    let home = Home::new("mod-portal-missing");
    let check = FakeCheck::finding(vec![Problem::NoDesktopPortal {
        package: Some("xdg-desktop-portal-gtk"),
    }]);
    let mut run = open(
        &home,
        &check,
        Portal::at("unix:path=/nonexistent/sixstar-test-bus".to_owned()),
    );
    let missing = why(&mut run, 1, false);
    assert_eq!(
        missing,
        "The file chooser needs xdg-desktop-portal-gtk. Until it's installed, type the path."
    );

    // The portal answered with an error: not the missing-portal sentence.
    let home = Home::new("mod-portal-ended");
    let bus = Bus::start(&home.root);
    drop(portal(&bus, Answer::Failed));
    let mut run = open(
        &home,
        &FakeCheck::default(),
        Portal::at(bus.address.clone()),
    );
    let ended = why(&mut run, 1, false);
    assert_ne!(ended, NO_CHOOSER);

    // The portal closed mid-choice: not the missing-portal sentence.
    let home = Home::new("mod-portal-gone");
    let bus = Bus::start(&home.root);
    drop(portal(&bus, Answer::Vanishes));
    let mut run = open(
        &home,
        &FakeCheck::default(),
        Portal::at(bus.address.clone()),
    );
    let gone = why(&mut run, 1, false);
    assert_ne!(gone, NO_CHOOSER);

    // The portal answered no local file: its own failure, not the missing portal's.
    let home = Home::new("mod-portal-uri");
    let bus = Bus::start(&home.root);
    drop(portal(
        &bus,
        Answer::Chosen("https://example.invalid/shade.dll".to_owned()),
    ));
    let mut run = open(
        &home,
        &FakeCheck::default(),
        Portal::at(bus.address.clone()),
    );
    let no_file = why(&mut run, 1, false);
    assert_ne!(no_file, NO_CHOOSER);
    assert_ne!(no_file, ended, "the two failures are told apart");
}

/// G10: the desktop's portal opens the address of a browser request, through `OpenURI.OpenURI`.
#[test]
fn the_portal_opens_an_address_in_the_browser() {
    let home = Home::new("portal-open-address");
    let bus = Bus::start(&home.root);
    let asked = uri_portal(&bus, 0);
    let address =
        "https://github.com/cld0x67/sixstar/issues/new?template=build-request.yml&system=Linux";
    Portal::at(bus.address.clone())
        .open_address(address)
        .expect("the portal opened the address");
    assert_eq!(
        asked
            .recv_timeout(Duration::from_secs(10))
            .expect("the portal was asked"),
        address
    );
}
