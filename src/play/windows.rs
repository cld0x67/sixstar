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
const CHOOSE: &str = "choose the game's folder and exe in Sixstar's window first";

/// A start made from the settings, with the claim on the folders that a launcher holds while its
/// game runs.
struct Planned {
    start: Start,
    updates: Updates,
    saves: sixstar::engine::saves::Saves,
    release: sixstar::engine::saves::Build,
    automatic: bool,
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
    let session = planned
        .saves
        .before(&planned.release, planned.automatic)
        .map_err(|error| format!("cannot protect the saves before starting: {error}"))?;
    let game = planned
        .start
        .start_for_person(&planned.updates)
        .map_err(|error| error.to_string())?;
    if let Err(error) = session.started() {
        say(&format!("cannot record the version played: {error}"));
    }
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
    if let Err(error) = session.ended() {
        say(&format!("the after-game backup was not saved: {error}"));
    }
    say(&ending(&outcome));
    Ok(exit_code(&outcome.ending.verdict, signals.received()))
}

/// What larp is started with, from the settings. Downloads nothing, and refuses a start that
/// cannot happen.
fn plan(play: bool) -> Result<Planned, String> {
    let folders = Folders::from_environment().map_err(|error| error.to_string())?;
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
    let report = hardware::check(
        &Computer::this(),
        &Needs {
            sandbox: Sandbox::Off,
            data_folder: state.data_folder().to_owned(),
            to_download: 0,
            for_shaders: 0,
            larp: None,
        },
    );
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
    let files = Files::for_start(&updates, card).map_err(|error| error.to_string())?;
    let missing = setup::still_to_download(state.data_folder(), &files);
    if missing > 0 {
        return Err(not_set_up(missing));
    }
    // Everything below writes into the data folder only through this judgement of it.
    let data = state.judge().map_err(|error| match error {
        StartError::GameNotChosen => CHOOSE.to_owned(),
        error => error.to_string(),
    })?;
    let saves = sixstar::engine::saves::Saves::open(data.clone(), &settings)
        .map_err(|error| error.to_string())?;
    saves.check().map_err(|error| error.to_string())?;
    let mut ready = ready_without_downloads(&data, &files)?;
    ready.saves = saves.root();
    let release = sixstar::engine::saves::Build::chosen(&files, &updates);
    let exe = game_exe(&settings, &data)?;
    let (_, preset) = updates.with_lists(|lists| preset(lists.current(), &settings, card));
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
        saves,
        release,
        automatic: settings.automatic_backups,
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
