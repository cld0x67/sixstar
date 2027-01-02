//! `sixstar --play` and `print-start` on Windows: the steps of the Linux start, without a sandbox or
//! Proton, and without a joined folder where the exe lies in the game's folder. Untested on
//! Windows.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use sixstar::engine::builds;
use sixstar::engine::fetch::Cancel;
use sixstar::engine::find::join::{self, Originals};
use sixstar::engine::hardware::{self, Computer, Needs, Report, Sandbox};
use sixstar::engine::launch::{self, Holder, Inputs, Start};
use sixstar::engine::list::{CardMaker, Lists};
use sixstar::engine::mods;
use sixstar::engine::setup::{self, Files, Ready};
use sixstar::engine::state::{DataFolder, Folders, RunLog, Settings, State, history};
use sixstar::engine::update::{Event as UpdateEvent, Updates};
use sixstar::engine::victory;

use super::{
    CHOOSE, bytes_to_download, ending, exit_code, fall_back_to_older, not_set_up, preset, say,
    startable, take_back_for_start, watch_to_end,
};

/// A start made from the settings, with the claim on the folders that a launcher holds while its
/// game runs.
struct Planned {
    start: Start,
    /// The data folder the start was made in, claimed.
    data: DataFolder,
    updates: Updates,
    saves: sixstar::engine::saves::Saves,
    release: sixstar::engine::saves::Build,
    /// The preset the start was made with, its id and name, for the run history.
    preset_info: Option<history::PresetInfo>,
    automatic: bool,
    /// Whether a build from its maker's release starts in larp's official place.
    build: bool,
    log: RunLog,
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
    for left_out in &planned.start.left_out {
        say(&format!("left out: {left_out}"));
    }
    let session = planned
        .saves
        .before(&planned.release, planned.automatic)
        .map_err(|error| format!("cannot protect the saves before starting: {error}"))?;
    let mut game = planned
        .start
        .start_for_person(&planned.updates, planned.build)
        .map_err(|error| error.to_string())?;
    let played = history::Played {
        build: history::BuildInfo::of(session.build()),
        preset: planned.preset_info.clone(),
        log: planned
            .log
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned),
    };
    let (run, error) = history::begin(&planned.data, played, Box::new(history::SystemClock::new()));
    if let Some(error) = error {
        say(&error.to_string());
    }
    game.record(run);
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
    let chosen = choose(
        &folders,
        play,
        Lists::open,
        |needs| hardware::check(&Computer::this(), needs),
        Updates::start_with_hosts,
    )?;
    finish(play, chosen)
}

struct Chosen {
    state: State,
    settings: Settings,
    report: Report,
    updates: Updates,
    files: Files,
    missing: u64,
}

/// Chooses the list, the files and the hosts of a command start from the settings and the supplied
/// system check.
fn choose(
    folders: &Folders,
    play: bool,
    open: impl FnOnce(&Path) -> Lists,
    ask: impl FnOnce(&Needs) -> Report,
    start: impl FnOnce(
        Lists,
        &Path,
        Option<CardMaker>,
        bool,
        Vec<String>,
        fn(UpdateEvent),
    ) -> io::Result<Updates>,
) -> Result<Chosen, String> {
    let loaded = Settings::load(&folders.config);
    let lists = open(folders.config.as_path());
    let chosen = loaded
        .settings
        .data_folder
        .unwrap_or_else(|| folders.data.clone());
    // Before the claim on the folders, which a window that plays holds too, and one that gets a game
    // ready: the claim's refusal names that window.
    if play && chosen.is_absolute() && matches!(launch::holder(&chosen), Ok(Some(Holder::Game))) {
        return Err("the game is already running: stop it first".to_owned());
    }
    let state = State::open(folders.clone()).map_err(|error| error.to_string())?;
    let settings = state.settings().clone();
    // larp's own folder is checked by the setup below before the start uses it.
    let report = ask(&Needs {
        sandbox: Sandbox::Off,
        data_folder: state.data_folder().to_owned(),
        to_download: 0,
        for_shaders: 0,
        // The official larp's documents name no processor feature its build needs.
        cpu_features: &[],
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
    let hosts: Vec<String> = settings.sources.valid_hosts().map(str::to_owned).collect();
    let started = start(
        lists,
        &folders.config,
        card.and_then(CardMaker::of),
        false,
        hosts,
        |_| {},
    );
    let updates = started.map_err(|error| error.to_string())?;
    let files = builds::start_files(&updates, card, &settings, state.data_folder())
        .map_err(|error| error.to_string())?;
    let missing = setup::still_to_download(state.data_folder(), &files);
    Ok(Chosen {
        state,
        settings,
        report,
        updates,
        files,
        missing,
    })
}

fn finish(play: bool, chosen: Chosen) -> Result<Planned, String> {
    let Chosen {
        mut state,
        settings,
        report,
        updates,
        mut files,
        mut missing,
    } = chosen;
    let fell_back = play
        && fall_back_to_older(state.data_folder(), &mut files, &mut missing, || {
            builds::start_files_before(
                &updates,
                report.card.as_ref(),
                &settings,
                state.data_folder(),
            )
        });
    if play {
        victory::playable(&files).map_err(str::to_owned)?;
    }
    // Everything below writes into the data folder only through this judgement of it.
    let data = startable(state.judge(), &settings, missing)?;
    let saves = sixstar::engine::saves::Saves::open(data.clone(), &settings)
        .map_err(|error| error.to_string())?;
    saves.check().map_err(|error| error.to_string())?;
    if play {
        mods::switch_off_blocked(&data, &updates).map_err(|error| error.to_string())?;
    }
    let mut ready = ready_without_downloads(&data, &files)?;
    ready.saves = saves.root();
    let release = sixstar::engine::saves::Build::chosen(&files, &updates);
    let exe = game_exe(&settings, &data)?;
    let (_, preset_info, preset) = updates.with_lists(|lists| {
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
        build: files.build.as_ref(),
    })
    .map_err(|error| error.to_string())?;
    if fell_back {
        take_back_for_start(&updates);
    }
    Ok(Planned {
        start,
        data,
        updates,
        saves,
        release,
        preset_info,
        automatic: settings.automatic_backups,
        build: files.build.is_some(),
        log,
        _state: state,
    })
}

/// Where a finished setup lies. A setup that still has to download says so and downloads nothing.
fn ready_without_downloads(data: &DataFolder, files: &Files) -> Result<Ready, String> {
    let cancel = Cancel::default();
    let mut missing = 0;
    let ready = setup::prepare(data, files, &cancel, &mut |event| {
        let bytes = bytes_to_download(&event);
        if bytes > 0 {
            missing = bytes;
            cancel.cancel();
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
        &join::joined_folder(data.path()),
    )
    .map(|joined| joined.exe)
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ffi::OsStr;

    use sixstar::engine::fetch;
    use sixstar::engine::find::CONFIG_FILE;
    use sixstar::engine::hardware::{Card, Driver, DriverId, Kind, Maker, Problem, SystemFacts};
    use sixstar::engine::list::{Larp, List, System};
    use sixstar::engine::state::SourcePart;

    use super::*;

    fn available(needs: &Needs) -> Report {
        assert_eq!(needs.larp, None);
        supplied_report(Some(card(Maker::Nvidia)))
    }

    /// Plans a start as [`plan`] does, with the supplied check of a computer that can play.
    fn plan_available(play: bool, folders: &Folders) -> Result<Planned, String> {
        finish(
            play,
            choose(
                folders,
                play,
                Lists::open,
                available,
                Updates::start_with_hosts,
            )?,
        )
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
        fs::write(game.join(CONFIG_FILE), b"<Game/>").unwrap();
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
        let larp = place("larp-windows", &official.version, &official.file);
        let sdl = place("sdl3-windows", &list.sdl3.version, &list.sdl3.files[0]);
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
            let error = plan_available(play, &folders)
                .err()
                .expect("alternative refused");
            assert_eq!(
                error,
                setup::FilesError::BuildNotInstalled {
                    id: "unsupported".into(),
                    name: None,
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
            let planned = plan_available(play, &folders).unwrap();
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
            assert_eq!(
                start
                    .variables
                    .get(OsStr::new("LARP_SAFE_MODE"))
                    .map(std::ffi::OsString::as_os_str),
                Some(OsStr::new("0")),
                "{play}"
            );
            // A plan reads the saves under the game's lock, and lets it go.
            assert!(!launch::is_running(&start.data_folder).unwrap());
        }

        // An exe outside the game folder joins into Windows' own joined folder, and leaves a
        // Linux joined folder and its record in the shared data folder untouched.
        let linux_joined = folders.data.join("game/joined");
        fs::create_dir_all(&linux_joined).unwrap();
        fs::write(linux_joined.join("save.dat"), b"linux").unwrap();
        let linux_record = folders.data.join("game/joined.links");
        fs::write(&linux_record, b"linux record").unwrap();
        let elsewhere = root.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        let elsewhere_exe = elsewhere.join("game.exe");
        fs::write(&elsewhere_exe, b"MZ").unwrap();
        settings.game_exe = Some(elsewhere_exe);
        settings.save(&folders.config).unwrap();
        let planned = plan_available(false, &folders).expect("a joined start");
        let start = planned.start;
        let joined = folders.data.join("game/joined-windows");
        let exe_in_joined = joined.join("game.exe");
        assert_eq!(
            fs::canonicalize(PathBuf::from(&start.arguments[1])).unwrap(),
            fs::canonicalize(&exe_in_joined).unwrap()
        );
        assert_eq!(fs::read(&exe_in_joined).unwrap(), b"MZ");
        assert!(folders.data.join("game/joined-windows.links").is_file());
        assert_eq!(fs::read(linux_joined.join("save.dat")).unwrap(), b"linux");
        assert_eq!(fs::read(&linux_record).unwrap(), b"linux record");
        assert!(!linux_joined.join("game.exe").exists());
    }

    /// WB-7: `--play` and `print-start` name the program the window starts: the chosen build's
    /// executable in its prepared folder, with the shared saves named for the run's history.
    #[test]
    fn build_commands_name_the_prepared_program_and_the_build_for_the_window() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders {
            config: root.path().join("config"),
            data: root.path().join("data"),
        };
        fs::create_dir_all(&folders.config).unwrap();
        fs::create_dir_all(&folders.data).unwrap();
        let game = root.path().join("game");
        fs::create_dir_all(&game).unwrap();
        let exe = game.join("game.exe");
        fs::write(&exe, b"MZ").unwrap();
        fs::write(game.join(CONFIG_FILE), b"<Game/>").unwrap();
        let official_text = include_str!("../engine/list/built-in.json");
        let mut list: serde_json::Value = serde_json::from_str(official_text).unwrap();
        list["builds"] = serde_json::json!([{
            "id": "fast",
            "name": "Fast",
            "line": "A build of the test's own.",
            "repository": "https://forge.example/maker/fast",
            "executable": "bin/run.exe",
            "systems": ["windows"],
        }]);
        let text = list.to_string();
        let (public, _signature) = super::super::signed_list(&text);
        let lists = Lists::open_from(&folders.config, &public, &text).expect("the test list");
        let current = lists.current().clone();
        let build = current.builds[0].clone();
        let source = sixstar::engine::builds::Source::of(&build);
        let key = source.key().to_string();

        // The list's `SDL3.dll` package is whole in the data folder.
        let sdl = &current.sdl3;
        let sdl_folder = folders.data.join("tools/sdl3-windows").join(&sdl.version);
        fs::create_dir_all(sdl_folder.join("files")).unwrap();
        fs::write(sdl_folder.join("files/SDL3.dll"), b"controller").unwrap();
        let sdl_file = &sdl.files[0];
        fs::write(
            sdl_folder.join("record.json"),
            serde_json::json!({"sha256": fetch::Sha256::from(sdl_file.sha256), "kind":"Zip", "entries":[]}).to_string(),
        )
        .unwrap();

        // The build is installed and confirmed.
        let folder = folders
            .data
            .join("tools")
            .join(format!("maker-{}", &key[..16]));
        let slot = folder.join("v1");
        let program = slot.join("files/bin/run.exe");
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, b"run").unwrap();
        let sha = fetch::Sha256::from([0x33; 32]);
        fs::write(
            slot.join("record.json"),
            serde_json::json!({"sha256": sha, "kind":"Zip", "entries":[]}).to_string(),
        )
        .unwrap();
        fs::write(
            folder.join(".installed.json"),
            serde_json::json!({
                "source": source,
                "version": "v1",
                "published": 1,
                "fraction": "",
                "alternate": false,
                "sha256": sha,
            })
            .to_string(),
        )
        .unwrap();
        let mut settings = Settings::default();
        settings.sound = false;
        settings.daily_update_check = false;
        settings.game_folder = Some(game);
        settings.game_exe = Some(exe);
        settings.build = Some("fast".to_owned());
        settings.warned_sources.insert("fast".to_owned(), source);
        settings.save(&folders.config).unwrap();

        let report = supplied_report(Some(card(Maker::Nvidia)));
        let plan_with = |play: bool| -> Result<Planned, String> {
            let chosen = choose(
                &folders,
                play,
                |config| Lists::open_from(config, &public, &text).expect("the test list"),
                |_| report.clone(),
                Updates::start_with_hosts,
            )?;
            finish(play, chosen)
        };
        let printed = plan_with(false).expect("print-start");
        let printed_program = printed.start.program.clone();
        let printed_text = printed.start.to_string();
        // `print-start` holds the config folder while its plan lives; the next plan opens it.
        drop(printed);
        let played = plan_with(true).expect("the play plan");
        let expected = played
            .start
            .data_folder
            .join("tools")
            .join(".setup/makers")
            .join(&key[..16])
            .join("v1")
            .join("bin/run.exe");
        assert_eq!(printed_program, expected);
        assert_eq!(played.start.program, expected);
        assert!(
            printed_text.starts_with(&format!("program: {}\n", expected.display())),
            "{printed_text}"
        );
        assert_eq!(
            played.release,
            sixstar::engine::saves::Build {
                id: Some("fast".to_owned()),
                name: "Fast".to_owned(),
                version: "v1".to_owned(),
                repository: None,
            }
        );
        assert!(played.build);
        drop(played);

        // A listed mod of the person's is on; the list calls it malware from here on.
        let downloaded = root.path().join("beam.asi");
        fs::write(&downloaded, b"code").unwrap();
        let claim = {
            let mut state = State::open(folders.clone()).expect("open the state");
            state.judge().expect("judge the data folder")
        };
        let chosen = mods::inspect(&downloaded).expect("inspect the mod");
        chosen
            .import(&claim, &Cancel::default())
            .expect("add the mod");
        drop(claim);
        let index = folders.data.join("tools/.mods-windows/installed.json");
        let mut records: serde_json::Value =
            serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
        records["installed"][0]["origin"] =
            serde_json::json!({ "Listed": { "id": "beam", "package": "00".repeat(32) } });
        fs::write(&index, records.to_string()).unwrap();
        let slot = records["installed"][0]["slot"].as_str().unwrap();
        let package = folders.data.join("tools/.mods-windows").join(slot);

        // The list names the build no more: both commands start it from its own record, or refuse
        // it once the list calls it malware, or broken before the person's yes.
        let under = |play: bool, reason: Option<&str>| -> Result<Planned, String> {
            let mut dropped = serde_json::json!([{
                "kind": "mod", "id": "beam", "reason": "malware", "text": "It reads your files.",
            }]);
            if let Some(reason) = reason {
                dropped.as_array_mut().unwrap().push(serde_json::json!({
                    "kind": "build", "id": "fast", "reason": reason,
                    "repository": "https://forge.example/maker/fast", "text": "It reads your files.",
                }));
            }
            let mut list = list.clone();
            list["builds"] = serde_json::json!([]);
            list["dropped"] = dropped;
            let text = list.to_string();
            let chosen = choose(
                &folders,
                play,
                |config| Lists::open_from(config, &public, &text).expect("the test list"),
                |_| report.clone(),
                Updates::start_with_hosts,
            )?;
            finish(play, chosen)
        };
        for play in [false, true] {
            let refused = under(play, Some("malware")).err();
            let blocked = setup::FilesError::BuildBlocked {
                name: "fast".to_owned(),
                text: "It reads your files.".to_owned(),
            };
            assert_eq!(refused, Some(blocked.to_string()), "{play}");
            let refused = under(play, Some("broken")).err().expect("no yes yet");
            assert!(refused.starts_with("It reads your files. "), "{refused}");
        }
        let is_on = || {
            let records: serde_json::Value =
                serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
            records["installed"][0]["enabled"] == true
        };
        let printed = under(false, None).expect("print-start");
        assert_eq!(printed.start.program, expected);
        drop(printed);
        assert!(is_on(), "print-start starts nothing and changes no mod");
        fs::remove_file(package.join("beam.asi")).expect("take the mod's file away");
        for reason in [None, Some("discontinued")] {
            let planned = under(true, reason).unwrap_or_else(|error| panic!("{reason:?}: {error}"));
            assert_eq!(planned.start.program, expected, "{reason:?}");
            assert!(!folders.data.join("game/mods-windows/beam.asi").exists());
        }
        assert!(!is_on(), "--play turns it off");
    }

    const PERSONAL_LARP: [&str; 2] = [
        "https://larp-one.example/larp.zip",
        "https://larp-two.example/larp.zip",
    ];
    const PERSONAL_SDL3: [&str; 2] = [
        "https://sdl-one.example/sdl.zip",
        "https://sdl-two.example/sdl.zip",
    ];
    const PERSONAL_HOSTS: [&str; 2] = [
        "https://host-one.example/list/",
        "https://host-two.example/list/",
    ];

    fn card(maker: Maker) -> Card {
        Card {
            name: "A graphics card".to_owned(),
            maker,
            kind: Kind::Own,
            video_memory: 16 << 30,
            driver: Driver {
                id: DriverId::Other,
                name: "a driver".to_owned(),
                version: "1".to_owned(),
                number: [1, 0, 0],
            },
            missing: Vec::new(),
            full_ray_tracing: true,
            uuid: None,
        }
    }

    /// A Windows `--play` whose newer version is not downloaded yet starts the version it started
    /// last, taking the yes back once the start goes ahead; hidden `print-start` leaves the yes
    /// waiting and refuses.
    #[test]
    fn a_windows_command_start_uses_the_started_version_when_the_newer_files_are_not_here() {
        let root = tempfile::tempdir().expect("a test folder");
        let folders = command_folders(root.path());
        let game = root.path().join("game");
        fs::create_dir_all(&game).expect("the game folder");
        fs::write(game.join("game.exe"), b"MZ").expect("the game's exe");
        fs::write(game.join(CONFIG_FILE), b"<Game/>").expect("the game's config");
        let mut settings = Settings::default();
        settings.sound = false;
        settings.daily_update_check = false;
        settings.game_folder = Some(game.clone());
        settings.game_exe = Some(game.join("game.exe"));
        settings.save(&folders.config).expect("save the settings");
        let old_text = include_str!("../engine/list/built-in.json");
        let mut new_list: serde_json::Value = serde_json::from_str(old_text).expect("the list");
        new_list["serial"] = serde_json::json!(11);
        for larp in new_list["larp"].as_array_mut().expect("the larps") {
            if larp["system"] == "windows" && larp["maker"] == "nvidia" {
                larp["version"] = serde_json::json!("v9.9.9");
                let size = larp["file"]["size"].as_u64().expect("a size") + 1;
                larp["file"]["size"] = serde_json::json!(size);
                larp["file"]["sha256"] = serde_json::json!("09".repeat(32));
            }
        }
        let new_text = new_list.to_string();
        let (public, signature) = super::super::signed_list(&new_text);
        let versions = serde_json::json!({
            "checked_at": null,
            "larp": {
                "in_use": { "list": old_text, "signature": "" },
                "trying": { "list": new_text, "signature": signature },
            },
            "proton": {
                "in_use": { "list": old_text, "signature": "" },
                "trying": null,
            },
        });
        let versions_path = folders.config.join("updates.json");
        let report = supplied_report(Some(card(Maker::Nvidia)));
        let plan = |play: bool| -> Result<Planned, String> {
            let chosen = choose(
                &folders,
                play,
                |config| Lists::open_from(config, &public, old_text).expect("the test list"),
                |_| report.clone(),
                Updates::start_with_hosts,
            )?;
            finish(play, chosen)
        };

        fs::write(&versions_path, versions.to_string()).expect("write the versions");
        {
            let chosen = choose(
                &folders,
                true,
                |config| Lists::open_from(config, &public, old_text).expect("the test list"),
                |_| report.clone(),
                Updates::start_with_hosts,
            )
            .expect("the chosen files");
            let older = Files::for_start_before(
                &chosen.updates,
                chosen.report.card.as_ref(),
                &chosen.settings,
                &folders.data,
            )
            .expect("a version before")
            .expect("its files");
            assert_eq!(
                older
                    .larp
                    .as_ref()
                    .expect("the older larp's package")
                    .version,
                "v1.3.1"
            );
            assert_ne!(older.larp, chosen.files.larp);
            let place = |package: &sixstar::engine::fetch::Package| {
                let folder = folders
                    .data
                    .join("tools")
                    .join(&package.name)
                    .join(&package.version);
                let files = folder.join("files");
                fs::create_dir_all(&files).expect("a version folder");
                let record = serde_json::json!({
                    "sha256": package.sha256.to_string(),
                    "kind": serde_json::to_value(&package.kind).expect("a kind"),
                    "entries": [],
                });
                fs::write(folder.join("record.json"), record.to_string()).expect("a record");
                files
            };
            let larp_files = place(older.larp.as_ref().expect("the older larp's package"));
            let sdl_files = place(&older.sdl3);
            fs::write(sdl_files.join("SDL3.dll"), b"controller").expect("SDL3.dll");
            let bin = larp_files.join("bin");
            for dir in ["shader-replace", "D3D12", "dlss", "fsr"] {
                fs::create_dir_all(bin.join(dir)).expect("a larp folder");
            }
            for name in [
                "D3D12/D3D12Core.dll",
                "msvcp140.dll",
                "vcruntime140.dll",
                "vcruntime140_1.dll",
            ] {
                fs::write(bin.join(name), b"library").expect("a larp file");
            }
            fs::write(bin.join("larp.exe"), b"official").expect("larp's exe");
        }
        let before = fs::read(&versions_path).expect("the versions");
        let refused = plan(false);
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.starts_with("the game is not set up")),
            "{:?}",
            refused.err()
        );
        assert_eq!(
            fs::read(&versions_path).expect("the versions"),
            before,
            "print-start wrote the versions"
        );

        fs::write(&versions_path, versions.to_string()).expect("write the versions");
        let planned = plan(true).expect("the version started last starts");
        // The saves are kept for the version that starts, not for the one that waits.
        assert_eq!(
            planned.release,
            sixstar::engine::saves::Build::official("v1.3.1")
        );
        assert_eq!(
            fs::read(&planned.start.program).expect("larp's exe"),
            b"official"
        );
        let saved: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&versions_path).expect("the versions file"))
                .expect("a versions record");
        assert!(
            saved["larp"]["trying"].is_null() && saved["larp"]["in_use"].is_object(),
            "the yes was taken back: {saved}"
        );
    }

    fn supplied_report(card: Option<Card>) -> Report {
        Report {
            cards: card.iter().cloned().collect(),
            card,
            wayland: None,
            memory: Some(64 << 30),
            threads: Some(24),
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        }
    }

    fn command_folders(root: &Path) -> Folders {
        let folders = Folders {
            config: root.join("config"),
            data: root.join("data"),
        };
        fs::create_dir_all(&folders.config).expect("the config folder");
        fs::create_dir_all(&folders.data).expect("the data folder");
        folders
    }

    fn built_in_files() -> (List, Larp) {
        let folder = tempfile::tempdir().expect("a folder for the list");
        let list = Lists::open(folder.path()).current().clone();
        let larp = Larp::for_card(&list.larp, System::Windows, Some(CardMaker::Nvidia))
            .expect("a Windows larp")
            .clone();
        (list, larp)
    }

    /// What the update starter consumed in one start.
    struct Started {
        daily: bool,
        hosts: Vec<String>,
    }

    fn personal_plan(
        folders: &Folders,
        report: &Report,
        play: bool,
    ) -> Result<(Chosen, Option<Started>), String> {
        let seen = RefCell::new(None);
        let chosen = choose(
            folders,
            play,
            Lists::open,
            |needs| {
                assert_eq!(needs.sandbox, Sandbox::Off);
                assert!(needs.larp.is_none());
                report.clone()
            },
            |lists, folder, maker, daily, hosts, told| {
                let started = Started { daily, hosts };
                let answer = Updates::start_with_hosts(
                    lists,
                    folder,
                    maker,
                    started.daily,
                    started.hosts.clone(),
                    told,
                );
                let mut slot = seen.borrow_mut();
                assert!(slot.is_none(), "the update starter was called twice");
                *slot = Some(started);
                answer
            },
        )?;
        Ok((chosen, seen.into_inner()))
    }

    fn assert_data_folder_empty(folders: &Folders) {
        assert!(
            fs::read_dir(&folders.data)
                .expect("read the data folder")
                .next()
                .is_none(),
            "the data folder changed"
        );
    }

    #[test]
    fn windows_commands_plan_the_persons_larp_sdl3_and_list_hosts_in_order_without_downloading() {
        let (list, larp) = built_in_files();
        let sdl3 = list.sdl3.files.first().expect("an sdl3").clone();
        let root = tempfile::tempdir().expect("a folder for the command");
        let folders = command_folders(root.path());
        let mut settings = Settings::default();
        settings.sound = false;
        settings.daily_update_check = true;
        for address in PERSONAL_LARP {
            settings
                .sources
                .add_address(SourcePart::Larp, address)
                .expect("a larp address");
        }
        for address in PERSONAL_SDL3 {
            settings
                .sources
                .add_address(SourcePart::Sdl3, address)
                .expect("an sdl3 address");
        }
        for host in PERSONAL_HOSTS {
            settings.sources.add_host(host).expect("a list host");
        }
        settings.save(&folders.config).expect("save the settings");
        let report = supplied_report(Some(card(Maker::Nvidia)));
        for play in [false, true] {
            let (chosen, started) = personal_plan(&folders, &report, play)
                .unwrap_or_else(|error| panic!("{play}: {error}"));
            let started = started.expect("the update thread started");
            assert!(!started.daily, "{play}");
            let expected_hosts: Vec<String> = PERSONAL_HOSTS
                .iter()
                .map(|host| (*host).to_owned())
                .collect();
            assert_eq!(started.hosts, expected_hosts, "{play}");
            assert_eq!(
                chosen.report.card.as_ref().map(|card| card.maker),
                Some(Maker::Nvidia)
            );
            let mut larp_addresses: Vec<String> = PERSONAL_LARP
                .iter()
                .map(|address| (*address).to_owned())
                .collect();
            larp_addresses.extend(larp.file.addresses.iter().cloned());
            let larp_planned = chosen
                .files
                .larp
                .as_ref()
                .expect("the official larp's package");
            assert_eq!(larp_planned.addresses, larp_addresses, "{play}");
            let mut sdl3_addresses: Vec<String> = PERSONAL_SDL3
                .iter()
                .map(|address| (*address).to_owned())
                .collect();
            sdl3_addresses.extend(sdl3.addresses.iter().cloned());
            assert_eq!(chosen.files.sdl3.addresses, sdl3_addresses, "{play}");
            assert_eq!(larp_planned.size, larp.file.size, "{play}");
            assert_eq!(chosen.files.sdl3.size, sdl3.size, "{play}");
            assert!(chosen.missing > 0, "{play}");
            let missing = chosen.missing;
            assert_eq!(
                finish(play, chosen).err(),
                Some(not_set_up(missing)),
                "{play}"
            );
            assert_data_folder_empty(&folders);
        }
    }

    #[test]
    fn clearing_the_persons_sources_changes_the_windows_plans_not_their_sizes() {
        let (list, larp) = built_in_files();
        let sdl3 = list.sdl3.files.first().expect("an sdl3").clone();
        let root = tempfile::tempdir().expect("a folder for the command");
        let folders = command_folders(root.path());
        let report = supplied_report(Some(card(Maker::Nvidia)));
        let expected_hosts: Vec<String> = PERSONAL_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect();
        for play in [false, true] {
            let mut settings = Settings::default();
            settings.sound = false;
            settings.daily_update_check = true;
            for address in PERSONAL_LARP {
                settings
                    .sources
                    .add_address(SourcePart::Larp, address)
                    .expect("a larp address");
            }
            for address in PERSONAL_SDL3 {
                settings
                    .sources
                    .add_address(SourcePart::Sdl3, address)
                    .expect("an sdl3 address");
            }
            for host in PERSONAL_HOSTS {
                settings.sources.add_host(host).expect("a list host");
            }
            settings.save(&folders.config).expect("save the settings");
            let (with_sources, started) = personal_plan(&folders, &report, play)
                .unwrap_or_else(|error| panic!("{play}: {error}"));
            let started = started.expect("the update thread started");
            assert!(!started.daily, "{play}");
            assert_eq!(started.hosts, expected_hosts, "{play}");
            let with_larp = with_sources
                .files
                .larp
                .as_ref()
                .expect("the official larp's package");
            let (larp_size, sdl3_size) = (with_larp.size, with_sources.files.sdl3.size);
            let planned_larp = with_larp.addresses.clone();
            let planned_sdl3 = with_sources.files.sdl3.addresses.clone();
            let missing_with = with_sources.missing;
            assert_eq!(
                finish(play, with_sources).err(),
                Some(not_set_up(missing_with))
            );
            assert_data_folder_empty(&folders);

            settings.sources.clear();
            settings
                .save(&folders.config)
                .expect("save the cleared settings");
            let (without_sources, started) = personal_plan(&folders, &report, play)
                .unwrap_or_else(|error| panic!("{play}: {error}"));
            let started = started.expect("the update thread started");
            assert!(!started.daily, "{play}");
            assert_eq!(started.hosts, Vec::<String>::new(), "{play}");
            let without_larp = without_sources
                .files
                .larp
                .as_ref()
                .expect("the official larp's package");
            assert_eq!(without_larp.size, larp_size, "{play}");
            assert_eq!(without_sources.files.sdl3.size, sdl3_size, "{play}");
            assert_eq!(without_larp.addresses, larp.file.addresses, "{play}");
            assert_eq!(
                without_sources.files.sdl3.addresses, sdl3.addresses,
                "{play}"
            );
            assert_ne!(without_larp.addresses, planned_larp, "{play}");
            assert_ne!(without_sources.files.sdl3.addresses, planned_sdl3, "{play}");
            let missing = without_sources.missing;
            assert_eq!(missing, missing_with, "{play}");
            assert_eq!(
                finish(play, without_sources).err(),
                Some(not_set_up(missing)),
                "{play}"
            );
            assert_data_folder_empty(&folders);
        }
    }

    #[test]
    fn malformed_stored_sources_are_left_out_of_the_windows_plan() {
        let (list, larp) = built_in_files();
        let sdl3 = list.sdl3.files.first().expect("an sdl3").clone();
        let root = tempfile::tempdir().expect("a folder for the command");
        let folders = command_folders(root.path());
        let raw = serde_json::json!({
            "version": 1,
            "sound": false,
            "sources": {
                "larp": [
                    "https://larp-one.example/larp.zip",
                    "http://bad.example/larp.zip",
                    "https://larp-two.example/larp.zip",
                ],
                "sdl3": [
                    "https://sdl-one.example/sdl.zip",
                    "https://user@bad.example/sdl.zip",
                    "https://sdl-two.example/sdl.zip",
                ],
                "hosts": [
                    "https://host-one.example/list/",
                    "https://bad.example/list",
                    "https://host-two.example/list/",
                ],
            },
        });
        fs::write(folders.config.join("settings.json"), raw.to_string())
            .expect("write the settings");
        let report = supplied_report(Some(card(Maker::Nvidia)));
        let mut larp_addresses: Vec<String> = PERSONAL_LARP
            .iter()
            .map(|address| (*address).to_owned())
            .collect();
        larp_addresses.extend(larp.file.addresses.iter().cloned());
        let mut sdl3_addresses: Vec<String> = PERSONAL_SDL3
            .iter()
            .map(|address| (*address).to_owned())
            .collect();
        sdl3_addresses.extend(sdl3.addresses.iter().cloned());
        let expected_hosts: Vec<String> = PERSONAL_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect();
        for play in [false, true] {
            let (chosen, started) = personal_plan(&folders, &report, play)
                .unwrap_or_else(|error| panic!("{play}: {error}"));
            let started = started.expect("the update thread started");
            assert!(!started.daily, "{play}");
            assert_eq!(started.hosts, expected_hosts, "{play}");
            let larp_planned = chosen
                .files
                .larp
                .as_ref()
                .expect("the official larp's package");
            assert_eq!(larp_planned.addresses, larp_addresses, "{play}");
            assert_eq!(chosen.files.sdl3.addresses, sdl3_addresses, "{play}");
            let missing = chosen.missing;
            assert_eq!(
                finish(play, chosen).err(),
                Some(not_set_up(missing)),
                "{play}"
            );
            assert_data_folder_empty(&folders);
        }
    }

    #[test]
    fn a_blocking_hardware_fact_refuses_the_windows_command_without_writing() {
        let root = tempfile::tempdir().expect("a folder for the command");
        let folders = command_folders(root.path());
        let mut settings = Settings::default();
        settings.sound = false;
        settings.daily_update_check = true;
        settings.save(&folders.config).expect("save the settings");
        let report = Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: vec![Problem::NoGraphicsCard],
        };
        assert!(personal_plan(&folders, &report, false).is_err());
        assert_data_folder_empty(&folders);
    }

    #[test]
    fn a_card_maker_with_no_windows_larp_refuses_the_windows_command_before_any_download() {
        let root = tempfile::tempdir().expect("a folder for the command");
        let folders = command_folders(root.path());
        let mut settings = Settings::default();
        settings.sound = false;
        settings.daily_update_check = true;
        settings.save(&folders.config).expect("save the settings");
        let report = supplied_report(Some(card(Maker::Other)));
        assert!(personal_plan(&folders, &report, false).is_err());
        assert_data_folder_empty(&folders);
    }

    /// ML-8 and MW-4: `--play` and `print-start` both prepare the start folder of a start with a
    /// mod on: the junction beside the program shows the mod's bytes, and a person's `mods` folder
    /// at the top is refused with its path.
    #[test]
    fn a_windows_command_start_with_a_mod_on_prepares_the_junction_beside_the_program() {
        let root = tempfile::tempdir().expect("a folder for the command");
        let folders = command_folders(root.path());
        let game = root.path().join("game");
        fs::create_dir_all(&game).expect("the game folder");
        let exe = game.join("game.exe");
        fs::write(&exe, b"MZ").expect("the game's exe");
        fs::write(game.join(CONFIG_FILE), b"<Game/>").expect("the game's config");
        let mut settings = Settings::default();
        settings.sound = false;
        settings.daily_update_check = false;
        settings.game_folder = Some(game);
        settings.game_exe = Some(exe);
        settings.save(&folders.config).expect("save the settings");
        let lists = Lists::open(&folders.config);
        let list = lists.current().clone();
        let official = list
            .larp
            .iter()
            .find(|larp| {
                larp.system == sixstar::engine::list::System::Windows
                    && larp.maker == CardMaker::Nvidia
            })
            .expect("a Windows larp")
            .clone();
        let place = |name: &str, version: &str, file: &sixstar::engine::list::File| {
            let folder = folders.data.join("tools").join(name).join(version);
            let files = folder.join("files");
            fs::create_dir_all(&files).expect("the version's files");
            let record = serde_json::json!({"sha256": fetch::Sha256::from(file.sha256), "kind": "Zip", "entries": []});
            fs::write(folder.join("record.json"), record.to_string()).expect("the record");
            files
        };
        let larp = place("larp-windows", &official.version, &official.file);
        let sdl = place("sdl3-windows", &list.sdl3.version, &list.sdl3.files[0]);
        fs::write(sdl.join("SDL3.dll"), b"controller").expect("SDL3.dll");
        let bin = larp.join("bin");
        for dir in ["shader-replace", "D3D12", "dlss", "fsr"] {
            fs::create_dir_all(bin.join(dir)).expect("a larp folder");
        }
        for name in [
            "D3D12/D3D12Core.dll",
            "msvcp140.dll",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
        ] {
            fs::write(bin.join(name), b"library").expect("a larp file");
        }
        fs::write(bin.join("larp.exe"), b"official").expect("larp's exe");

        // A local mod, on, with its bytes in game\mods-windows as the sync places them.
        let source = root.path().join("mod-source");
        fs::create_dir_all(&source).expect("the mod's source");
        fs::write(source.join("m.asi"), b"code").expect("the mod's file");
        let claim = {
            let mut state = State::open(Folders {
                config: folders.config.clone(),
                data: folders.data.clone(),
            })
            .expect("open the state");
            state.settings_mut().game_folder = Some(root.path().join("game"));
            state.settings_mut().game_exe = Some(root.path().join("game/game.exe"));
            state.judge().expect("judge the data folder")
        };
        sixstar::engine::mods::inspect(&source)
            .expect("inspect the mod")
            .import(&claim, &Cancel::default())
            .expect("import the mod");
        drop(claim);
        let game_mods = folders.data.join("game/mods-windows");
        fs::create_dir_all(&game_mods).expect("the game's mods folder");
        fs::write(game_mods.join("m.asi"), b"code").expect("what the game loads");

        for play in [false, true] {
            let planned =
                plan_available(play, &folders).unwrap_or_else(|error| panic!("{play}: {error}"));
            let start = planned.start.folder.clone();
            assert_eq!(planned.start.program, start.join("bin/larp.exe"), "{play}");
            let link = start.join("bin/mods");
            assert!(
                fs::symlink_metadata(&link)
                    .expect("the junction")
                    .is_symlink(),
                "{play}"
            );
            let plain = |target: std::path::PathBuf| {
                let text = target.to_string_lossy().into_owned();
                std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
            };
            assert_eq!(
                plain(junction::get_target(&link).expect("the junction's target")),
                plain(fs::canonicalize(&game_mods).expect("the game's mods folder")),
                "{play}"
            );
            assert_eq!(
                fs::read(link.join("m.asi")).expect("the mod's file"),
                b"code",
                "{play}"
            );
            assert!(
                fs::symlink_metadata(start.join("mods")).is_err(),
                "{play}: the top has no mods"
            );
        }

        // A person's `mods` folder at the top stops both commands with the same sentence.
        let planned = plan_available(true, &folders).expect("the --play plan");
        let top = planned.start.folder.join("mods");
        drop(planned);
        fs::create_dir_all(&top).expect("the person's top mods");
        fs::write(top.join("own.asi"), b"mine").expect("the person's mod");
        let expected =
            setup::SetupError::Mods(sixstar::engine::mods::Error::OwnFolder(top.clone()))
                .to_string();
        for play in [false, true] {
            let refused = plan_available(play, &folders)
                .err()
                .unwrap_or_else(|| panic!("{play}: the top mods were not refused"));
            assert_eq!(refused, expected, "{play}");
            assert_eq!(
                fs::read(top.join("own.asi")).expect("the person's mod"),
                b"mine"
            );
        }
    }
}
