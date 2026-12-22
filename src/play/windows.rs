//! `sixstar --play` and `print-start` on Windows: the steps of the Linux start, without a sandbox or
//! Proton, and without a joined folder where the exe lies in the game's folder. Untested on
//! Windows.

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use sixstar::engine::fetch::Cancel;
use sixstar::engine::find::join::{self, Originals};
use sixstar::engine::hardware::{self, Computer, Needs, Sandbox};
use sixstar::engine::launch::{self, Inputs, Start};
use sixstar::engine::list::{CardMaker, Lists};
use sixstar::engine::setup::{self, Event, Files, Ready};
use sixstar::engine::state::{DataFolder, Folders, RunLog, Settings, StartError, State};
use sixstar::engine::update::Updates;

use super::{ending, exit_code, not_set_up, preset, say, watch_to_end};

/// The joined folder of a start without the window, below the data folder's `game` folder.
const JOINED: &str = "game/joined";
const CHOOSE: &str = "choose the game's folder and exe in SixStar's window first";

/// A start made from the settings, with the claim on the folders that a launcher holds while its
/// game runs.
struct Planned {
    start: Start,
    updates: Updates,
    _log: RunLog,
    _state: State,
}

pub(super) fn run(play: bool) -> Result<u8, String> {
    let planned = plan(play)?;
    if !play {
        return io::stdout()
            .write_all(planned.start.to_string().as_bytes())
            .map(|()| 0)
            .map_err(|error| error.to_string());
    }
    say(&format!(
        "starting the game; its log is {}",
        planned.start.log.display()
    ));
    let game = planned
        .start
        .start_for_person(&planned.updates)
        .map_err(|error| error.to_string())?;
    let signals = match launch::stop_on_signals(game.stopper()) {
        Ok(signals) => signals,
        Err(error) => {
            // A game nobody could stop must not outlive the start that failed.
            drop(game.stop());
            drop(game.wait());
            return Err(format!("the game was stopped: {error}"));
        }
    };
    let outcome = watch_to_end(game);
    say(&ending(&outcome));
    Ok(exit_code(&outcome.ending.verdict, signals.received()))
}

/// What larp is started with, from the settings. Downloads nothing, and refuses a start that
/// cannot happen.
fn plan(play: bool) -> Result<Planned, String> {
    let folders = Folders::from_environment().map_err(|error| error.to_string())?;
    plan_with(play, &folders, |needs| {
        hardware::check(&Computer::this(), needs)
    })
}

fn plan_with(
    play: bool,
    folders: &Folders,
    ask: impl FnOnce(&Needs) -> hardware::Report,
) -> Result<Planned, String> {
    let loaded = Settings::load(&folders.config);
    let lists = Lists::open(&folders.config);
    let chosen = loaded
        .settings
        .data_folder
        .unwrap_or_else(|| folders.data.clone());
    // Before the claim on the folders, which a window that plays holds too.
    if play && chosen.is_absolute() && launch::is_running(&chosen).unwrap_or(false) {
        return Err("the game is already running: stop it first".to_owned());
    }
    let mut state = State::open(folders.clone()).map_err(|error| error.to_string())?;
    let settings = state.settings().clone();
    // larp's own folder is checked by the setup below before the start uses it.
    let report = ask(&Needs {
        sandbox: Sandbox::Off,
        data_folder: state.data_folder().to_owned(),
        to_download: 0,
        for_shaders: 0,
        larp: None,
    });
    let blocking: Vec<String> = report
        .problems
        .iter()
        .filter(|problem| problem.blocks())
        .map(crate::tester::sentence)
        .collect();
    if !blocking.is_empty() {
        return Err(format!(
            "the game cannot start here: {}",
            blocking.join("; ")
        ));
    }

    let card = report.card.as_ref();
    let updates = Updates::start(
        lists,
        &folders.config,
        card.and_then(CardMaker::of),
        false,
        |_| {},
    )
    .map_err(|error| error.to_string())?;
    let files = Files::for_start_chosen(&updates, card, settings.build.as_deref())
        .map_err(|error| error.to_string())?;
    let missing = setup::still_to_download(state.data_folder(), &files);
    if missing > 0 {
        return Err(not_set_up(missing));
    }
    // Everything below writes into the data folder only through this judgement of it.
    let data = state.judge().map_err(|error| match error {
        StartError::GameNotChosen => CHOOSE.to_owned(),
        error => error.to_string(),
    })?;
    let ready = ready_without_downloads(&data, &files)?;
    let exe = game_exe(&settings, &data)?;
    let (_, preset) = updates.with_lists(|lists| {
        preset(
            lists.current(),
            &settings,
            &sixstar::engine::preset::Computer::of(&report),
        )
    });
    let log = RunLog::create(&data).map_err(|error| error.to_string())?;
    let start = launch::plan(&Inputs {
        settings: &settings,
        preset: &preset,
        ready: &ready,
        exe: &exe,
        data_folder: data.path(),
        log: log.path(),
    })
    .map_err(|error| error.to_string())?;
    Ok(Planned {
        start,
        updates,
        _log: log,
        _state: state,
    })
}

/// Where a finished setup lies. A setup that still has to download says so and downloads nothing.
fn ready_without_downloads(data: &DataFolder, files: &Files) -> Result<Ready, String> {
    let cancel = Cancel::default();
    let mut missing = 0;
    let ready = setup::prepare(data, files, &cancel, &mut |event| {
        if let Event::Plan(planned) = event {
            missing = planned.iter().map(|part| part.download).sum();
            if missing > 0 {
                cancel.cancel();
            }
        }
    });
    match ready {
        Err(_) if missing > 0 => Err(not_set_up(missing)),
        ready => ready.map_err(|error| error.to_string()),
    }
}

/// The exe larp gets. larp takes the exe's own folder as the game's folder: an exe that lies in the
/// game's folder goes as it is, and any other is joined with the game's folder, as on Linux.
fn game_exe(settings: &Settings, data: &DataFolder) -> Result<PathBuf, String> {
    let (Some(game_folder), Some(exe)) = (&settings.game_folder, &settings.game_exe) else {
        return Err(CHOOSE.to_owned());
    };
    let same = |a: &std::path::Path, b: &std::path::Path| matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b);
    if exe.parent().is_some_and(|folder| same(folder, game_folder)) {
        return Ok(exe.clone());
    }
    let exe_name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{} has no name larp can take", exe.display()))?;
    join::join(
        &Originals {
            game_folder,
            exe,
            exe_name,
        },
        &data.path().join(JOINED),
    )
    .map(|joined| joined.exe)
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use sixstar::engine::fetch;
    use sixstar::engine::hardware::{Card, Driver, DriverId, Kind, Maker, Report};

    use super::*;

    fn available(needs: &Needs) -> Report {
        assert_eq!(needs.larp, None);
        Report {
            cards: vec![],
            card: Some(Card {
                name: "Test card".into(),
                maker: Maker::Nvidia,
                kind: Kind::Own,
                video_memory: 16 << 30,
                driver: Driver {
                    id: DriverId::Other,
                    name: "driver".into(),
                    version: "1".into(),
                    number: [1, 0, 0],
                },
                missing: vec![],
                full_ray_tracing: true,
                uuid: None,
            }),
            wayland: None,
            memory: Some(32 << 30),
            threads: Some(16),
            display: None,
            problems: vec![],
        }
    }

    #[test]
    fn both_windows_commands_require_the_explicit_official_choice() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders {
            config: root.path().join("config"),
            data: root.path().join("data"),
        };
        let game = root.path().join("game");
        fs::create_dir_all(&game).unwrap();
        let exe = game.join("game.exe");
        fs::write(&exe, b"MZ").unwrap();
        let mut settings = Settings::default();
        settings.game_folder = Some(game);
        settings.game_exe = Some(exe.clone());
        settings.build = Some("unsupported".into());
        settings.save(&folders.config).unwrap();
        let lists = Lists::open(&folders.config);
        let list = lists.current();
        let official = list
            .larp
            .iter()
            .find(|l| {
                l.system == sixstar::engine::list::System::Windows && l.maker == CardMaker::Nvidia
            })
            .unwrap();
        let place = |name: &str, version: &str, file: &sixstar::engine::list::File| {
            let folder = folders.data.join("tools").join(name).join(version);
            let files = folder.join("files");
            fs::create_dir_all(&files).unwrap();
            let record = serde_json::json!({"sha256": fetch::Sha256::from(file.sha256), "kind":"Zip", "entries":[]});
            fs::write(folder.join("record.json"), record.to_string()).unwrap();
            files
        };
        let larp = place("larp", &official.version, &official.file);
        let sdl = place("sdl3", &list.sdl3.version, &list.sdl3.files[0]);
        fs::write(sdl.join("SDL3.dll"), b"controller").unwrap();
        let bin = larp.join("bin");
        for dir in ["shader-replace", "D3D12", "dlss", "fsr"] {
            fs::create_dir_all(bin.join(dir)).unwrap();
        }
        for name in [
            "D3D12/D3D12Core.dll",
            "msvcp140.dll",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
        ] {
            fs::write(bin.join(name), b"library").unwrap();
        }
        fs::write(bin.join("larp.exe"), b"official").unwrap();
        for play in [false, true] {
            let error = plan_with(play, &folders, available)
                .err()
                .expect("alternative refused");
            assert_eq!(
                error,
                setup::FilesError::BuildNotInstalled {
                    id: "unsupported".into()
                }
                .to_string()
            );
            assert_eq!(Settings::load(&folders.config).settings, settings);
            for path in ["tools/.setup", "game", "logs", "game.lock"] {
                assert!(!folders.data.join(path).exists(), "{path}");
            }
        }
        settings.build = None;
        settings.save(&folders.config).unwrap();
        for play in [false, true] {
            let planned = plan_with(play, &folders, available).unwrap();
            let start = planned.start;
            assert_eq!(
                start.program,
                start
                    .data_folder
                    .join("tools/.setup/larp")
                    .join("v1.3.1+3.4.22+646510d49837cad8+274a51d063f1e66d")
                    .join("bin/larp.exe")
            );
            assert_eq!(fs::read(&start.program).unwrap(), b"official");
            assert_eq!(
                fs::read(start.program.with_file_name("SDL3.dll")).unwrap(),
                b"controller"
            );
            assert_eq!(
                &start.arguments[..3],
                [OsStr::new("run"), exe.as_os_str(), OsStr::new("--execute")]
            );
            assert!(!start.data_folder.join("game.lock").exists());
        }
    }
}
