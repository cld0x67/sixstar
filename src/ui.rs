//! The window. Its markup lives in `ui/*.slint`.

mod about;
#[cfg(not(target_os = "linux"))]
mod chooser;
mod history;
mod launcher;
mod loom;
mod pages;
#[cfg(target_os = "linux")]
mod portal;
mod saves;
mod screen;
mod sources;
mod steam;
mod storage;
mod updates;
mod view;
mod words;

use std::cell::{Cell, RefCell};
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak, mpsc};
use std::time::Duration;

use crate::engine::state::Answering;

#[cfg(target_os = "macos")]
use slint::winit_030::winit::event::ElementState;
use slint::winit_030::winit::event::WindowEvent;
#[cfg(any(target_os = "macos", test))]
use slint::winit_030::winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, PlatformError, Timer};

use crate::engine::state::Settings;
pub use crate::markup::AppWindow;
use crate::markup::{
    Asking, DropTarget, MainView, MoveInView, PageView, Panel, Question, SavesView, SettingsView,
};
#[cfg(any(target_os = "macos", test))]
use crate::markup::{Opening, Tips};
#[cfg(not(target_os = "linux"))]
pub use chooser::{Chooser, OpenFolder, Portal, PortalError};
#[cfg(windows)]
pub use launcher::RaiseShaderHeap;
pub use launcher::{AskSite, InstallBuild, LookUp, OpenBrowser};
#[cfg(any(target_os = "linux", windows))]
pub use launcher::{Check, Prepare, StartGame};
pub use launcher::{Launcher, Log, Parts};
#[cfg(target_os = "linux")]
pub use launcher::{ResetWindowsFolder, Trial, Winecfg};
#[cfg(target_os = "linux")]
pub use portal::{Portal, PortalError};
pub use saves::{
    BackupRow, PathTyping, SaveAction, SaveQuestion, SaveState, SavesPage, SetCard, SetTarget,
};
pub use screen::{
    Access, AdvancedSettings, BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, Builds,
    ChangedOption, ChangesQuestion, Choice, CopiedReport, CrashNews, Elevate, Event, ExtraFolder,
    Faults, FolderBox, FolderSettings, Game, Getting, Given, GraphicsControl, GraphicsForm,
    GraphicsKind, GraphicsNotice, GraphicsRow, GraphicsSettings, Group, INTERFACE_SIZES, LastGame,
    LauncherAction, LogLines, LogText, Logs, Match, ModAction, ModCard, ModTyping, ModWarning,
    Mods, More, MoveIn, MoveInAction, MoveInCard, MoveInCopy, MoveInList, MoveInResult, MoveInRow,
    NewLauncher, Offer, Offered, Origin, Page, Phase, Picture, Platform, PlayTime, Progress,
    ProtonBuild, ProtonSettings, ProtonSwitch, Readiness, Reason, Recommended, ReplaceQuestion,
    Report, ReportNote, ReportState, ReportView, Request, Running, Screen, Section, SettingFile,
    Slot, Source, SourceKind, SourceRow, SourceSettings, Spot, Stage, SteamLine, SteamPage, Step,
    StorageBuild, StorageClear, StorageKind, StorageLine, StoragePage, StoragePart, UntestedCard,
    UpdateSettings, Variable, VariableRow, Which, WindowSettings,
};
pub use screen::{AddBuild, BuildQuestion, FileChoice, FileRow, OwnCard};
pub use words::ALREADY_OPEN;

const APP_ID: &str = "io.github.uwuclxdy.sixstar";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no desktop session found: start sixstar from a Wayland or X11 desktop")]
    NoDesktopSession,
    #[error("the window failed: {0}")]
    Window(PlatformError),
    #[error("the launcher cannot start: {0}")]
    Launcher(io::Error),
}

/// Shows the window connected to the engine through what `parts` gives, and returns once it is
/// closed. A window that closes for Relaunch starts the new file once nothing of its launcher is
/// left; when that fails, the same window comes back with a launcher of new `parts`.
pub fn run(parts: impl Fn() -> Parts) -> Result<(), Error> {
    let first = parts();
    // Which installation this is, asked once at the program's start, before the window opens, and
    // handed on to the window.
    let running = match crate::engine::update::Running::current() {
        Ok(running) => Some(running),
        Err(error) => {
            (first.log)(&format!("the running file: {error}"));
            None
        }
    };
    let kept = match &first.folders {
        Ok(folders) => Settings::load(&folders.config).settings.window_size,
        Err(_) => None,
    };
    let window = open(kept)?;
    let behind = Behind::default();
    connect(&window, &behind);
    let (token, show) = screens(&window);
    let answering = Some(answering(&window));
    let launcher = Launcher::start_with_running(first, running, answering.clone(), show)
        .map_err(Error::Launcher)?;
    behind.begin(launcher, token);
    loop {
        window.run().map_err(Error::Window)?;
        let size = window.window_size();
        let Some(Err(stayed)) = behind.end(size).map(launcher::Relaunch::start) else {
            return Ok(());
        };
        window.restore_size();
        view::closing().store(false, Ordering::SeqCst);
        let (token, show) = screens(&window);
        let launcher = Launcher::start_after(parts(), stayed, answering.clone(), show)
            .map_err(Error::Launcher)?;
        behind.begin(launcher, token);
    }
}

/// The answering end of `window`, asked for on the window's thread: a question reaches that thread,
/// which has a second to bring the window to the front and answer `yes`, or `no` when it is
/// closing by then.
pub fn answering(window: &AppWindow) -> Answering {
    let window = window.as_weak();
    Answering {
        closing: view::closing(),
        front: Arc::new(move |token| {
            let (sender, answer) = mpsc::channel();
            let token = token.map(str::to_owned);
            let raise = move |window: AppWindow| {
                let closing = view::closing().load(Ordering::SeqCst);
                let _ = sender.send(!closing && window.bring_to_front(token.as_deref()));
            };
            window.upgrade_in_event_loop(raise).ok()?;
            answer.recv_timeout(Duration::from_secs(1)).ok()
        }),
    }
}

/// The launcher behind the window: none while one ends, and another one after a Relaunch that did
/// not start the new file.
#[derive(Clone, Default)]
struct Behind(Rc<RefCell<Option<Connected>>>);

/// A launcher whose screens are shown while the token is kept.
struct Connected {
    launcher: Launcher,
    _token: Arc<()>,
}

impl Behind {
    fn begin(&self, launcher: Launcher, token: Arc<()>) {
        self.0.replace(Some(Connected {
            launcher,
            _token: token,
        }));
    }

    /// Ends the launcher as every close does, with the size the window closed at.
    fn end(&self, size: Option<[u16; 2]>) -> Option<launcher::Relaunch> {
        let connected = self.0.take()?;
        connected.launcher.window_closed(size);
        connected.launcher.close()
    }

    fn tell(&self, tell: impl FnOnce(&Launcher)) {
        if let Some(connected) = &*self.0.borrow() {
            tell(&connected.launcher);
        }
    }
}

/// How a launcher shows its screens in `window`, for as long as the token is kept: a screen that an
/// ended launcher left on its way, such as the one that closed the window, is not shown any more.
fn screens(window: &AppWindow) -> (Arc<()>, impl Fn(Screen) + Send + use<>) {
    let token = Arc::new(());
    let kept = Arc::downgrade(&token);
    let weak = window.as_weak();
    let show = move |screen| {
        let kept = Weak::clone(&kept);
        // A window that closed meanwhile shows nothing more.
        let _closed = weak.upgrade_in_event_loop(move |window| {
            if kept.strong_count() > 0 {
                window.display(&screen);
            }
        });
    };
    (token, show)
}

/// Hands what happens in the window to the launcher behind it.
fn connect(window: &AppWindow, behind: &Behind) {
    window.on_event({
        let behind = behind.clone();
        move |event| behind.tell(|launcher| launcher.handle(event))
    });
    let unpainted = Rc::new(Cell::new(false));
    window.on_page_shown({
        let (behind, unpainted) = (behind.clone(), Rc::clone(&unpainted));
        let weak = window.as_weak();
        move || {
            // macOS paints from its display link, which no event of the window tells.
            if cfg!(target_os = "macos") {
                behind.tell(Launcher::page_shown);
            } else if let Some(window) = weak.upgrade() {
                unpainted.set(true);
                window.window().request_redraw();
            }
        }
    });
    window.on_question_opened({
        let behind = behind.clone();
        move || behind.tell(Launcher::question_opened)
    });
    let painted = {
        let behind = behind.clone();
        move || {
            if unpainted.take() {
                // The window hears of a frame before Slint draws it; a timer runs after it.
                let behind = behind.clone();
                Timer::single_shot(Duration::ZERO, move || behind.tell(Launcher::page_shown));
            }
        }
    };
    let focused = {
        let behind = behind.clone();
        move |shown: &slint::Window| {
            #[cfg(target_os = "linux")]
            let _ = shown.with_winit_window(|window| window.request_user_attention(None));
            // The display the window is on now, the preset's fallback where the check reports none.
            let display = shown
                .with_winit_window(|window| window.current_monitor().map(|monitor| monitor.size()))
                .flatten();
            behind.tell(|launcher| {
                if let Some(size) = display {
                    launcher.shown_on(size.width, size.height);
                }
                launcher.came_to_front();
            });
        }
    };
    watch_display(window, behind.clone(), focused, painted);
}

/// Whether `logical`, at `physical`, is `letter` typed: its own letter is `letter`, or where the
/// layout gives no Latin letter on that key, the key on the place of `letter`.
#[cfg(any(target_os = "macos", test))]
fn is_letter(logical: &Key, physical: PhysicalKey, letter: char, place: KeyCode) -> bool {
    match logical {
        Key::Character(text)
            if text
                .chars()
                .next()
                .is_some_and(|c| c.eq_ignore_ascii_case(&letter))
                && text.chars().nth(1).is_none() =>
        {
            true
        }
        Key::Character(text) if text.chars().any(|c| c.is_ascii_alphabetic()) => false,
        _ => matches!(physical, PhysicalKey::Code(code) if code == place),
    }
}

/// Whether `key` is W: its own letter is W, or where the layout gives no Latin letter on that
/// key, the key on the place of W.
#[cfg(any(target_os = "macos", test))]
fn is_w(logical: &Key, physical: PhysicalKey) -> bool {
    is_letter(logical, physical, 'w', KeyCode::KeyW)
}

/// Whether `logical`, at `physical`, is Escape.
#[cfg(any(target_os = "macos", test))]
fn is_escape(logical: &Key, physical: PhysicalKey) -> bool {
    matches!(logical, Key::Named(NamedKey::Escape))
        || matches!(physical, PhysicalKey::Code(KeyCode::Escape))
}

/// What a key press does to the window before Slint sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(any(target_os = "macos", test))]
enum KeyAction {
    None,
    Close,
    ToggleFullScreen,
    LeaveFullScreen,
}

/// What a pressed key (`logical`, at `physical`) with `modifiers` does on macOS: Cmd+W closes as
/// the red button does, Cmd+Ctrl+F toggles full screen, and Escape leaves full screen when it is
/// on and nothing on the page wants Escape.
#[cfg(any(target_os = "macos", test))]
fn key_action(
    logical: &Key,
    physical: PhysicalKey,
    modifiers: ModifiersState,
    full_screen: bool,
    escape_wanted: bool,
) -> KeyAction {
    if modifiers == ModifiersState::SUPER && is_w(logical, physical) {
        KeyAction::Close
    } else if modifiers == (ModifiersState::SUPER | ModifiersState::CONTROL)
        && is_letter(logical, physical, 'f', KeyCode::KeyF)
    {
        KeyAction::ToggleFullScreen
    } else if full_screen && !escape_wanted && is_escape(logical, physical) {
        KeyAction::LeaveFullScreen
    } else {
        KeyAction::None
    }
}

/// Whether a question stands over the window: the launcher's, the saves page's, or the one about
/// settings changed in the game.
fn question_open(window: &AppWindow) -> bool {
    let question = window.global::<Question<'_>>().get_asking() != Asking::Nothing;
    let saves = window.global::<SavesView<'_>>();
    let settings = window.global::<SettingsView<'_>>();
    let main = window.global::<MainView<'_>>();
    let changes = settings.get_changes_showing()
        && !question
        && !saves.get_asking()
        && saves.get_question().is_empty()
        && !(settings.get_page() == PageView::Main && main.get_panel() == Panel::Crash);
    question
        || saves.get_asking()
        || !saves.get_question().is_empty()
        || window.global::<MoveInView<'_>>().get_open()
        || changes
}

/// Whether a drop counts now: Play is in front, no game runs and no question stands.
fn takes_drop(window: &AppWindow) -> bool {
    !window.global::<MainView<'_>>().get_running()
        && window.global::<SettingsView<'_>>().get_page() == PageView::Main
        && !question_open(window)
}

/// Whether something on the page would take Escape: a question, an open tip, the opening still
/// under way, another page's way back to Play, or a slot's box to type a path in.
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(
    not(target_os = "macos"),
    expect(dead_code, reason = "the macOS keys are its only caller")
)]
fn escape_wanted(window: &AppWindow) -> bool {
    let settings = window.global::<SettingsView<'_>>();
    let main = window.global::<MainView<'_>>();
    question_open(window)
        || window.global::<Tips<'_>>().get_shown()
        || !window.global::<Opening<'_>>().get_finished()
        || settings.get_page() != PageView::Main
        || main.get_folder().typing
        || main.get_exe().typing
}

/// What a dropped path is by its own bytes: a folder, a program (the two bytes the engine takes
/// for one), or something neither slot takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropKind {
    Folder,
    Program,
    Other,
}

/// What a path is by its bytes; a path that cannot be read is neither folder nor program.
fn drop_kind(path: &Path) -> DropKind {
    let Ok(metadata) = fs::metadata(path) else {
        return DropKind::Other;
    };
    if metadata.is_dir() {
        return DropKind::Folder;
    }
    if !metadata.is_file() || metadata.len() < 2 {
        return DropKind::Other;
    }
    let mut head = [0_u8; 2];
    match fs::File::open(path).and_then(|mut file| file.read_exact(&mut head)) {
        Ok(()) if head == *b"MZ" => DropKind::Program,
        _ => DropKind::Other,
    }
}

/// What a drop under way fills: each slot takes the first folder or first program of the drag,
/// once.
#[derive(Debug, Default, PartialEq, Eq)]
struct Dropped {
    folder: Option<PathBuf>,
    exe: Option<PathBuf>,
}

impl Dropped {
    /// Takes `path`, of `kind`, of the drop under way: `Some` with the slot it fills when it is
    /// the first folder or the first program of the drag, `None` for the rest of that kind and
    /// for what neither slot takes.
    fn take(&mut self, path: PathBuf, kind: DropKind) -> Option<(Which, PathBuf)> {
        match kind {
            DropKind::Folder if self.folder.is_none() => {
                self.folder = Some(path.clone());
                Some((Which::Folder, path))
            }
            DropKind::Program if self.exe.is_none() => {
                self.exe = Some(path.clone());
                Some((Which::Exe, path))
            }
            DropKind::Folder | DropKind::Program | DropKind::Other => None,
        }
    }
}

fn watch_display(
    window: &AppWindow,
    behind: Behind,
    focused: impl Fn(&slint::Window) + 'static,
    painted: impl Fn() + 'static,
) {
    let weak = window.as_weak();
    #[cfg(target_os = "macos")]
    let mut modifiers = ModifiersState::empty();
    let mut dropped = Dropped::default();
    window.window().on_winit_window_event(move |shown, event| {
        #[cfg(target_os = "macos")]
        if let WindowEvent::ModifiersChanged(changed) = event {
            modifiers = changed.state();
            return EventResult::Propagate;
        }
        match event {
            #[cfg(target_os = "macos")]
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                let full_screen = shown.is_fullscreen();
                let wanted = weak.upgrade().is_some_and(|app| escape_wanted(&app));
                return match key_action(
                    &event.logical_key,
                    event.physical_key,
                    modifiers,
                    full_screen,
                    wanted,
                ) {
                    KeyAction::Close => {
                        let _closed = weak.upgrade_in_event_loop(|window| {
                            if window.close_asked() {
                                let _shown = window.hide();
                            }
                        });
                        EventResult::PreventDefault
                    }
                    KeyAction::ToggleFullScreen => {
                        shown.set_fullscreen(!full_screen);
                        EventResult::PreventDefault
                    }
                    KeyAction::LeaveFullScreen => {
                        shown.set_fullscreen(false);
                        EventResult::PreventDefault
                    }
                    KeyAction::None => EventResult::Propagate,
                };
            }
            WindowEvent::HoveredFile(_) => {
                dropped = Dropped::default();
                if let Some(app) = weak.upgrade() {
                    let over = takes_drop(&app);
                    app.global::<DropTarget<'_>>().set_over(over);
                    app.tips_moved();
                }
                return EventResult::Propagate;
            }
            WindowEvent::HoveredFileCancelled => {
                dropped = Dropped::default();
                if let Some(app) = weak.upgrade() {
                    app.global::<DropTarget<'_>>().set_over(false);
                    app.tips_moved();
                }
                return EventResult::Propagate;
            }
            WindowEvent::DroppedFile(path) => {
                if let Some(app) = weak.upgrade() {
                    app.global::<DropTarget<'_>>().set_over(false);
                    app.tips_moved();
                    if takes_drop(&app) {
                        let kind = drop_kind(path);
                        if let Some((which, chosen)) = dropped.take(path.clone(), kind) {
                            behind.tell(|launcher| launcher.handle(Event::Typed(which, chosen)));
                        }
                    }
                }
                return EventResult::Propagate;
            }
            WindowEvent::RedrawRequested => {
                painted();
                return EventResult::Propagate;
            }
            WindowEvent::Focused(true) => focused(shown),
            WindowEvent::Moved(_)
            | WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. } => {}
            _ => return EventResult::Propagate,
        }
        // The filter runs before Slint applies the new scale and size.
        let _closed = weak.upgrade_in_event_loop(|window| window.fit_display());
        EventResult::Propagate
    });
}

fn open(kept: Option<[u16; 2]>) -> Result<AppWindow, Error> {
    let window = AppWindow::new().map_err(|error| {
        if desktop_session_is_set() {
            Error::Window(error)
        } else {
            Error::NoDesktopSession
        }
    })?;
    slint::set_xdg_app_id(APP_ID).map_err(Error::Window)?;
    let mut screen = Screen::default();
    screen.more.window.kept_size = kept;
    window.display(&screen);
    Ok(window)
}

/// Winit looks at the same three variables and takes an empty one as unset. Windows and macOS
/// always have their desktop.
fn desktop_session_is_set() -> bool {
    Platform::THIS != Platform::Linux
        || ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"]
            .into_iter()
            .any(|name| env::var(name).is_ok_and(|value| !value.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::winit_030::winit::keyboard::ModifiersState;
    use std::fs;

    /// The key on the place of W closes the window where the layout gives no Latin letter there:
    /// Cyrillic and Greek letters do, a Latin one from another layout does not, and another key's
    /// non-Latin letter is not W.
    #[test]
    fn the_place_of_w_counts_where_the_layout_gives_no_latin_letter() {
        let cases = [
            ("w", KeyCode::KeyW, true),
            ("W", KeyCode::KeyQ, true),
            ("ц", KeyCode::KeyW, true),
            ("ς", KeyCode::KeyW, true),
            ("z", KeyCode::KeyW, false),
            ("ц", KeyCode::KeyQ, false),
        ];
        for (letter, code, wanted) in cases {
            let logical: Key = Key::Character(letter.into());
            assert_eq!(
                is_w(&logical, PhysicalKey::Code(code)),
                wanted,
                "{letter} at {code:?}"
            );
        }
    }

    /// A drag with several things fills each slot from the first of its kind: the first folder
    /// for the folder slot and the first program for the exe slot; what neither slot takes and
    /// the rest of each kind do nothing.
    #[test]
    fn a_drop_takes_the_first_folder_and_the_first_program() {
        let path = |name: &str| PathBuf::from(name);
        let mut dropped = Dropped::default();
        assert_eq!(dropped.take(path("readme.txt"), DropKind::Other), None);
        assert_eq!(
            dropped.take(path("game"), DropKind::Folder),
            Some((Which::Folder, path("game")))
        );
        assert_eq!(dropped.take(path("other"), DropKind::Folder), None);
        assert_eq!(
            dropped.take(path("game.exe"), DropKind::Program),
            Some((Which::Exe, path("game.exe")))
        );
        assert_eq!(dropped.take(path("again.exe"), DropKind::Program), None);
        assert_eq!(dropped.folder, Some(path("game")));
        assert_eq!(dropped.exe, Some(path("game.exe")));
        // The next drag starts over.
        let mut dropped = Dropped::default();
        assert_eq!(
            dropped.take(path("second"), DropKind::Folder),
            Some((Which::Folder, path("second")))
        );
        assert_eq!(
            dropped.take(path("only.exe"), DropKind::Program),
            Some((Which::Exe, path("only.exe")))
        );
    }

    /// A dropped folder is a folder, a program is a file whose first two bytes are MZ, and a text
    /// file, an empty or one-byte file or a missing path counts as neither.
    #[test]
    fn a_dropped_path_is_a_folder_or_a_program_by_its_bytes() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let folder = dir.path().join("game");
        fs::create_dir_all(&folder).expect("create the folder");
        let program = dir.path().join("game.exe");
        fs::write(&program, b"MZ hello").expect("write the program");
        let text = dir.path().join("readme.txt");
        fs::write(&text, b"hello").expect("write the text");
        let empty = dir.path().join("empty.exe");
        fs::write(&empty, b"").expect("write the empty file");
        let short = dir.path().join("short.exe");
        fs::write(&short, b"M").expect("write the short file");
        assert_eq!(drop_kind(&folder), DropKind::Folder);
        assert_eq!(drop_kind(&program), DropKind::Program);
        assert_eq!(drop_kind(&text), DropKind::Other);
        assert_eq!(drop_kind(&empty), DropKind::Other);
        assert_eq!(drop_kind(&short), DropKind::Other);
        assert_eq!(drop_kind(&dir.path().join("missing")), DropKind::Other);
    }

    /// Cmd+W closes in full screen too, Cmd+Ctrl+F toggles full screen on and off on any page,
    /// and Escape leaves full screen only while it is on and nothing on the page wants Escape.
    #[test]
    fn the_keys_that_toggle_and_leave_full_screen() {
        let case = |logical: Key, code: KeyCode, modifiers, full_screen, wanted| {
            key_action(
                &logical,
                PhysicalKey::Code(code),
                modifiers,
                full_screen,
                wanted,
            )
        };
        let key = |text: &str| Key::Character(text.into());
        let none = ModifiersState::empty();
        let cmd = ModifiersState::SUPER;
        let cmd_ctrl = ModifiersState::SUPER | ModifiersState::CONTROL;
        let escape = Key::Named(NamedKey::Escape);
        // Cmd+W closes, full screen or not.
        assert_eq!(
            case(key("w"), KeyCode::KeyW, cmd, false, false),
            KeyAction::Close
        );
        assert_eq!(
            case(key("w"), KeyCode::KeyW, cmd, true, false),
            KeyAction::Close
        );
        // Cmd+Ctrl+F toggles; Cmd+F and Ctrl+F alone do nothing.
        assert_eq!(
            case(key("f"), KeyCode::KeyF, cmd_ctrl, false, false),
            KeyAction::ToggleFullScreen
        );
        assert_eq!(
            case(key("f"), KeyCode::KeyF, cmd_ctrl, true, false),
            KeyAction::ToggleFullScreen
        );
        assert_eq!(
            case(key("f"), KeyCode::KeyF, cmd, true, false),
            KeyAction::None
        );
        assert_eq!(
            case(
                key("f"),
                KeyCode::KeyF,
                ModifiersState::CONTROL,
                true,
                false
            ),
            KeyAction::None
        );
        // F counts at its place where the layout gives no Latin letter there.
        assert_eq!(
            case(key("а"), KeyCode::KeyF, cmd_ctrl, false, false),
            KeyAction::ToggleFullScreen
        );
        // Escape leaves full screen only while it is on and nothing else wants Escape.
        assert_eq!(
            case(escape.clone(), KeyCode::Escape, none, true, false),
            KeyAction::LeaveFullScreen
        );
        assert_eq!(
            case(escape.clone(), KeyCode::Escape, none, true, true),
            KeyAction::None
        );
        assert_eq!(
            case(escape, KeyCode::Escape, none, false, false),
            KeyAction::None
        );
    }
}
