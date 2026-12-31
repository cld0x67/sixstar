//! What the launcher makes of a crash, of the preset a person picks, of updates while a game runs
//! and of a finished game, with the stand-ins of `play` in the place of the setup and larp.

use std::collections::BTreeMap;
use std::fs;
use std::sync::{Arc, Mutex, mpsc};

use serde_json::Value;

use sixstar::engine::hardware::{Maker, Needs, Report, SystemFacts};
use sixstar::engine::launch::{self, Start};
use sixstar::engine::list::{Lists, Refused, Size};
use sixstar::engine::state::{Profile, SourcePart};
use sixstar::engine::update::{self, Checked, News, Refusal, Unanswered, Updates};
use sixstar::ui::{
    Check, CrashNews, Event, LastGame, LogText, Page, Phase, Picture, Reason, Recommended, Screen,
    Section, Source, Stage,
};

use crate::harness::card;
use crate::play::{keep, parts, picked, ready, running, say};
use crate::{FakeCheck, Home, Run, Setup as Parts};

/// The lines larp ends with where native upscaling has no room in the Series S profile, as the
/// built-in list's fix `series-s-native` matches them, and larp's exit code line.
const NATIVE_CRASH: &str = "echo 'larp: unhandled exception 0x80000003 at \
     larp-image-b99f876b74d4a77f.dll+0x2219650'\n\
     echo 'rax 0x1 rdx 0x882000 rsi 0x2 rdi 0x882000 rsp 0x3'\n\
     echo '[larp exited with code -2147483645]'\nexit 3";
const SCALE: &str = "LARP_UPSCALER_SCALE";
/// What the built-in fix changes, as the Graphics tab names it.
const CHANGE: &str = "Upscaler mode: quality";
const BREAKPOINT: &str = "larp says: Engine breakpoint / assertion (int3)";
const NO_ROOM: &str = "The Series S profile has no room for native 1080p upscaling.";

fn crash(run: &mut Run) -> Screen {
    run.until("crashed", |screen| {
        matches!(screen.stage, Stage::Crashed(_))
    })
}

/// A person whose own change is the one the crash comes from.
fn native(home: &Home) {
    let mut settings = picked(home);
    settings.profile = Profile::named("balanced".to_owned());
    settings
        .profile_switches
        .insert(SCALE.to_owned(), "native".to_owned());
    keep(home, &settings);
}

/// C4-a, C4-b: the crash says larp's words and its cause; its button changes the one setting among
/// the person's own, where Settings shows it, and starts the game again. Once the setting has the
/// value, the same crash offers nothing.
#[test]
fn the_fix_after_a_crash_changes_one_setting_and_starts_again() {
    let home = Home::new("rest-fix");
    native(&home);
    say(&home, "stand-in.sh", NATIVE_CRASH);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    let known = CrashNews {
        meaning: Some(BREAKPOINT.to_owned()),
        cause: Some(NO_ROOM.to_owned()),
        fix: Some(CHANGE.to_owned()),
        report: None,
    };
    assert_eq!(crash(&mut run).crash, known);
    let before = home.settings();

    fs::remove_file(home.root.join("prepared")).expect("forget the first start");
    run.saves_read();
    run.handle(Event::ApplyFix);
    let again = run.until("the second crash", |screen| {
        matches!(screen.stage, Stage::Crashed(_)) && screen.crash.fix.is_none()
    });
    assert!(home.root.join("prepared").exists(), "it did not start");
    assert_eq!(again.crash.meaning.as_deref(), Some(BREAKPOINT));
    let row = again
        .more
        .graphics
        .rows
        .iter()
        .find(|row| row.name == SCALE)
        .expect("the changed setting among the settings");
    assert_eq!(
        (row.value.as_str(), row.source),
        ("quality", Some(Source::Person))
    );
    let mut wanted = before;
    wanted
        .profile_switches
        .insert(SCALE.to_owned(), "quality".to_owned());
    wanted.decided(SCALE);
    assert_eq!(home.settings(), wanted, "another setting changed");
}

/// C4-b: the change goes where the person's own value counts, which is an extra variable's.
#[test]
fn the_fix_changes_the_extra_variable_that_would_win_over_it() {
    let home = Home::new("rest-fix-variable");
    let mut settings = picked(&home);
    settings.profile = Profile::named("balanced".to_owned());
    settings
        .extra_variables
        .insert(SCALE.to_owned(), "native".to_owned());
    keep(&home, &settings);
    say(&home, "stand-in.sh", NATIVE_CRASH);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    assert_eq!(crash(&mut run).crash.fix.as_deref(), Some(CHANGE));
    run.saves_read();
    run.handle(Event::ApplyFix);
    run.until("the second crash", |screen| {
        matches!(screen.stage, Stage::Crashed(_)) && screen.crash.fix.is_none()
    });
    let kept = home.settings();
    assert_eq!(
        kept.extra_variables.get(SCALE).map(String::as_str),
        Some("quality")
    );
    assert!(kept.profile_switches.is_empty());
}

/// C4-b: the change goes to the one typed entry that names the row, under another name larp's
/// table knows it by, and the next game gets that value.
#[test]
fn the_fix_changes_a_typed_entry_that_names_the_row_by_another_name() {
    for key in ["upscaler_mode", "larp_upscaler_scale"] {
        let home = Home::new(&format!("rest-fix-alias-{key}"));
        let mut settings = picked(&home);
        settings.lists_off = true;
        settings.profile = Profile::named("balanced".to_owned());
        settings
            .extra_variables
            .insert(key.to_owned(), "native".to_owned());
        keep(&home, &settings);
        let marker = home.root.join("crashed-once");
        let seen = home.root.join("scale-seen");
        say(
            &home,
            "stand-in.sh",
            &format!(
                "if [ ! -e '{m}' ]; then\n  touch '{m}'\n  {crash}\nfi\n\
                 printf '%s\\n' \"$LARP_UPSCALER_SCALE\" > '{seen}'\nexit 0",
                m = marker.display(),
                crash = NATIVE_CRASH,
                seen = seen.display(),
            ),
        );
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        run.handle(Event::Play);
        assert_eq!(crash(&mut run).crash.fix.as_deref(), Some(CHANGE), "{key}");
        fs::remove_file(home.root.join("prepared")).expect("forget the first start");
        run.saves_read();
        run.handle(Event::ApplyFix);
        run.until("the fixed game ended", |screen| {
            screen.stage == Stage::Closed || screen.stage == Stage::Stopped
        });
        assert_eq!(
            fs::read_to_string(&seen)
                .expect("what the second game got")
                .trim(),
            "quality",
            "{key}: the start did not use the fixed value"
        );
        let kept = home.settings();
        assert_eq!(
            kept.extra_variables.get(key).map(String::as_str),
            Some("quality"),
            "{key}: the typed entry was not changed"
        );
        assert_eq!(
            kept.extra_variables.len(),
            1,
            "{key}: another entry was added"
        );
        assert!(kept.profile_switches.is_empty(), "{key}");
    }
}

/// C4-b: a game the person stopped has no fix, whatever its log says; neither has a start that
/// failed before the game ran, nor a crash once Play would start something else.
#[test]
fn no_fix_after_a_stop_a_failed_start_or_another_choice() {
    let home = Home::new("rest-no-fix");
    native(&home);
    let endless = NATIVE_CRASH.replace("exit 3", "exec sleep 600");
    say(&home, "stand-in.sh", &endless);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    running(&mut run, Phase::Starting);
    run.handle(Event::Stop);
    let stopped = run.until("stopped", |screen| screen.stage == Stage::Stopped);
    assert_eq!(stopped.crash, CrashNews::default());

    say(&home, "setup.txt", "offline");
    run.saves_read();
    run.handle(Event::Play);
    let failed = run.until("offline", |screen| matches!(screen.stage, Stage::Failed(_)));
    assert_eq!(failed.crash, CrashNews::default());

    say(&home, "setup.txt", "");
    say(&home, "stand-in.sh", NATIVE_CRASH);
    run.saves_read();
    run.handle(Event::Play);
    assert_eq!(crash(&mut run).crash.fix.as_deref(), Some(CHANGE));
    // The person picks another exe: the crash was not that game's.
    let other = home.exe("other/game.exe");
    run.handle(Event::Typed(sixstar::ui::Which::Exe, other.clone()));
    let shown = run.until("another exe", |screen| {
        screen.exe.path() == Some(other.as_path()) && screen.crash.fix.is_none()
    });
    assert_eq!(shown.crash.meaning.as_deref(), Some(BREAKPOINT));
}

/// C4-c: the report holds the crash without the person's names, home folder and own addresses, and
/// each press hands it over once.
#[test]
fn the_copied_report_leaves_out_the_persons_names_and_addresses() {
    let home = Home::new("rest-report");
    let mut settings = picked(&home);
    let sources = &mut settings.sources;
    sources
        .add_address(SourcePart::Larp, "https://nas.stripes-lan.example/larp.zip")
        .expect("an address");
    keep(&home, &settings);
    let inside = home.root.display();
    say(
        &home,
        "stand-in.sh",
        &format!(
            "cat <<'LINE'\nopened {inside}/saves/one.sav\nuser zebra on stripes\nfrom \
             https://nas.stripes-lan.example/larp.zip via nas.stripes-lan.example\nbuilt from \
             zebra/striped-larp at https://forge.invalid/zebra/striped-larp/releases\nthe last \
             line\n[larp exited with code -1073741819]\nLINE\nexit 5"
        ),
    );
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    assert_eq!(crash(&mut run).crash.report, None);
    // The report is copied while an own build of a repository is added, though no game ran with
    // it: the repository's host, owner and name must still be taken out of the report.
    let link = "https://forge.invalid/zebra/striped-larp";
    run.handle(Event::OpenAddBuild);
    run.handle(Event::AddOwnBuild(link.to_owned()));
    run.handle(Event::AnswerAddBuild(true));
    run.until("the own build added", |screen| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.source == sixstar::ui::BuildSource::Own)
    });
    run.handle(Event::CopyReport);
    let first = run
        .until("a report", |screen| screen.crash.report.is_some())
        .crash
        .report
        .expect("the report");
    for told in [
        "Access violation",
        "larp: v1.3.1",
        "GE-Proton",
        "the last line",
    ] {
        assert!(first.text.contains(told), "{told}: {}", first.text);
    }
    let text = first.text.to_lowercase();
    for hidden in [
        home.root.to_str().expect("a plain path"),
        "zebra",
        "stripes",
        "nas.",
        "forge.invalid",
        "striped-larp",
    ] {
        assert!(!text.contains(&hidden.to_lowercase()), "{hidden}: {text}");
    }
    run.handle(Event::CopyReport);
    run.until("a second copy", |screen| {
        screen
            .crash
            .report
            .as_ref()
            .is_some_and(|report| report.number != first.number && report.text == first.text)
    });
}

/// C4-c: the full log opens on the run that crashed, though a later one lies beside it.
#[test]
fn the_full_log_opens_on_the_run_that_crashed() {
    let home = Home::new("rest-full-log");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "echo 'this very run'\nexit 3");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    crash(&mut run);
    fs::write(
        home.folders().data.join("logs/sixstar-run-000009.log"),
        "a later run\n",
    )
    .expect("write a later log");
    run.handle(Event::OpenFullLog);
    let shown = run.until("its log", |screen| {
        screen.page == Page::Logs && matches!(screen.logs.text, LogText::Read(_))
    });
    let LogText::Read(lines) = &shown.logs.text else {
        unreachable!()
    };
    assert_eq!(shown.logs.games.len(), 2);
    assert_eq!(lines.line(0), Some("this very run"));
    assert_eq!(shown.logs.chosen, 1);
}

/// Writes down what a start would give larp, and starts nothing.
fn planned(
    start: &Start,
    desktop: &launch::Desktop,
    _: Box<dyn FnMut(sixstar::engine::audio::Reach) + Send>,
) -> Result<launch::Game, launch::StartError> {
    let mut lines: Vec<String> = start
        .variables
        .iter()
        .map(|(name, value)| format!("{}={}", name.display(), value.display()))
        .collect();
    lines.push(format!("arguments: {}", start.larp_arguments.join(" ")));
    for file in &start.graphics.files {
        for (key, value) in &file.values {
            lines.push(format!("{key}={value}"));
        }
    }
    fs::write(
        desktop.host.person_home.join("planned"),
        lines.join("\n") + "\n",
    )
    .expect("write the plan down");
    Err(launch::StartError::AlreadyRunning)
}

/// C5-b: each preset picked on Play is the one the window shows after a restart and the one the
/// next start gives larp, on a card that would be given another.
#[test]
fn the_picked_preset_is_the_one_that_starts_after_a_restart() {
    // The built-in list's presets in its order: the arguments, the output on a 4K display with a
    // card of 16 GB, the upscaling and the textures (the last three in larp's own file), and the
    // console in `menu_style.ini`.
    let presets = [
        (
            "very-low",
            "--stream-budget 2400",
            ["1280x720", "performance", "2 levels down"],
            "series-s",
        ),
        (
            "low",
            "--stream-budget 2400",
            ["1920x1080", "performance", "2 levels down"],
            "series-s",
        ),
        (
            "balanced",
            "",
            ["1920x1080", "balanced", "1 level down"],
            "series-s",
        ),
        ("high", "", ["2560x1440", "quality", "full"], "series-s"),
        (
            "very-high",
            "",
            ["2560x1440", "quality", "full"],
            "series-x",
        ),
    ];
    for (index, (id, arguments, [output, scale, textures], console)) in
        presets.into_iter().enumerate()
    {
        let home = Home::new(&format!("rest-preset-{id}"));
        keep(&home, &picked(&home));
        let check = FakeCheck::four_k(Maker::Amd, 16 << 10);
        let setup = || Parts {
            start: planned,
            ..parts()
        };
        let mut run = Run::start_with(&home, &check, setup());
        let first = run.until("the presets", |screen| screen.picture.profiles.len() == 5);
        assert_eq!(first.picture.chosen, 4, "picked for the card");
        assert_ne!(first.picture.reason, Reason::ChosenByPerson);
        run.handle(Event::PickProfile(index));
        run.until("the choice", |screen| {
            screen.picture.reason == Reason::ChosenByPerson && screen.picture.chosen == index
        });
        assert_eq!(home.settings().profile, Profile::named(id.to_owned()));
        drop(run);

        let mut run = Run::start_with(&home, &check, setup());
        run.until("the kept choice", |screen| {
            screen.picture.reason == Reason::ChosenByPerson
                && screen.picture.chosen == index
                && matches!(screen.stage, Stage::Ready | Stage::Advised(_))
        });
        run.handle(Event::Play);
        run.until("the start", |screen| {
            matches!(screen.stage, Stage::Failed(_))
        });
        let plan = fs::read_to_string(home.root.join("planned")).expect("the plan");
        for wanted in [
            format!("arguments: {arguments}"),
            format!("resolution={output}"),
            format!("upscaler_mode={scale}"),
            format!("texture_detail={textures}"),
            "upscaler=fsr".to_owned(),
            format!("console={console}"),
        ] {
            assert!(
                plan.lines().any(|line| line == wanted),
                "{id}: {wanted}: {plan}"
            );
        }
    }
}

/// C5-a to C5-f: the preset's name, line and reason, the computer it was picked for, its advice and
/// its warning are about one preset and one card, and follow the pick.
#[test]
fn the_window_says_one_preset_for_one_computer() {
    let home = Home::new("rest-picture");
    keep(&home, &picked(&home));
    let mut check = FakeCheck::four_k(Maker::Amd, 6 << 10);
    check.threads = Some(8);
    let mut run = Run::start_with(&home, &check, parts());
    let shown = run.until("the preset", |screen| {
        !screen.picture.profiles.is_empty() && screen.stage == Stage::Ready
    });
    let few_threads = "With 8 CPU threads, busy scenes can stutter.".to_owned();
    let recommended = Recommended {
        profile: 1,
        card: "A graphics card".into(),
        memory_gb: 6,
    };
    assert_eq!(
        shown.picture,
        Picture {
            profiles: ["Very Low", "Low", "Balanced", "High", "Very High"]
                .map(String::from)
                .to_vec(),
            own: vec![false; 5],
            chosen: 1,
            reason: Reason::PickedFor {
                card: "A graphics card".into(),
                memory_gb: 6,
            },
            recommended: Some(recommended.clone()),
            line: Some("1080p, textures much softer. Made for 6 GB cards.".into()),
            lines: [
                "720p, textures much softer. Made for cards under 6 GB.",
                "1080p, textures much softer. Made for 6 GB cards.",
                "1080p, textures a bit softer. Made for 8 GB cards.",
                "1440p on a 16:9 screen of 1440p or more, full textures. Made for 10 to 12 GB \
                 cards.",
                "1440p on a 16:9 screen of 1440p or more, 4K on a 4K screen from 20 GB, full \
                 textures. Made for cards with 16 GB and more.",
            ]
            .map(String::from)
            .to_vec(),
            short: None,
            frames: None,
            advice: vec![few_threads.clone()],
        }
    );
    assert_eq!(shown.stage, Stage::Ready, "advice stops nothing");

    // Very High needs 7519 MiB at 1440p.
    run.handle(Event::PickProfile(4));
    let shown = run.until("the choice", |screen| {
        screen.picture.reason == Reason::ChosenByPerson
    });
    assert_eq!(
        shown.picture.short.as_deref(),
        Some(
            "6.0\u{a0}GB of video memory, 7.4\u{a0}GB needed. The game may run poorly or not at \
             all."
        )
    );
    // The star stays on the preset picked for the card, whichever one is chosen.
    assert_eq!(
        (shown.picture.advice, shown.picture.recommended),
        (vec![few_threads], Some(recommended))
    );
    assert_eq!(
        shown.stage,
        Stage::Ready,
        "the warning stands under the preset alone"
    );

    // Back to recommended goes back to the preset picked for the card.
    run.handle(Event::Recommended(Section::Graphics));
    run.until("recommended", |screen| {
        screen.picture.chosen == 1 && screen.stage == Stage::Ready
    });
    assert_eq!(home.settings().profile, Profile::automatic());
}

/// C5-e: a check that finds another display, card and memory shows them without a restart, and what
/// it could not read is left out.
#[test]
fn a_new_check_shows_the_computer_it_found() {
    let home = Home::new("rest-computer");
    keep(&home, &picked(&home));
    let found = Arc::new(Mutex::new(Report {
        cards: Vec::new(),
        card: None,
        wayland: None,
        memory: None,
        threads: Some(24),
        display: Some(Size {
            width: 1920,
            height: 1080,
        }),
        system: SystemFacts::default(),
        problems: Vec::new(),
    }));
    let check: Arc<Check> = {
        let found = Arc::clone(&found);
        Arc::new(move |_: &Needs| found.lock().expect("the report").clone())
    };
    let setup = Parts {
        check: Some(check),
        ..parts()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    let shown = run.until("the first check", |screen| {
        !screen.picture.profiles.is_empty()
    });
    assert_eq!(
        (shown.picture.chosen, shown.picture.reason),
        (0, Reason::Unknown { card: None })
    );
    assert_eq!(shown.picture.recommended, None, "no card to recommend for");
    {
        let mut report = found.lock().expect("the report");
        report.card = Some(card(Maker::Amd));
        report.memory = Some(16 << 30);
        report.display = Some(Size {
            width: 3840,
            height: 2160,
        });
    }
    run.launcher.came_to_front();
    let shown = run.until("the second check", |screen| screen.picture.chosen == 4);
    assert_eq!(
        shown.picture.recommended,
        Some(Recommended {
            profile: 4,
            card: "A graphics card".into(),
            memory_gb: 16,
        })
    );
    assert_eq!(
        shown.picture.advice,
        ["With 16\u{a0}GB of RAM, busy scenes can stutter. Close other programs while playing."]
    );
}

/// The update thread over the built-in list as `change` leaves it, asking no host.
fn updates_over(home: &Home, change: impl FnOnce(&mut Value)) -> Arc<Updates> {
    let config = home.folders().config;
    let mut list: Value = serde_json::from_str(include_str!("../../src/engine/list/built-in.json"))
        .expect("the built-in list");
    change(&mut list);
    let key = Lists::open(&config).trusted_key().to_owned();
    let lists = Lists::open_from(&config, &key, &list.to_string()).expect("the changed list");
    Arc::new(Updates::start(lists, &config, None, false, |_| {}).expect("the update thread"))
}

/// C5-b, C5-c, C5-f: a list without presets shows no picker; one that lost the chosen preset says
/// so and picks for the card; a change its launcher cannot use is named beside its row; and the
/// frames it measured are an estimate on another card.
#[test]
fn the_window_follows_the_presets_of_the_list() {
    let home = Home::new("rest-lists");
    let mut settings = picked(&home);
    settings.profile = Profile::named("extra-high".to_owned());
    settings
        .profile_switches
        .insert("LARP_GONE".to_owned(), "1".to_owned());
    keep(&home, &settings);
    let start = |updates| {
        Run::start_with(
            &home,
            &FakeCheck::four_k(Maker::Amd, 8 << 10),
            Parts {
                updates: Some(updates),
                ..parts()
            },
        )
    };
    let mut run = start(updates_over(&home, |list| {
        list["presets"] = serde_json::json!([]);
    }));
    assert_eq!(ready(&mut run).picture, Picture::default());
    drop(run);

    let mut run = start(updates_over(&home, |list| {
        list["presets"][2]["measured"] = serde_json::json!([{
            "frames": 61.4, "lowest": 40.0, "video_memory": 5000, "ram": 9000,
            "processor_load": 30.0, "machine": "a bench", "card": "Another card", "run": "one",
        }]);
    }));
    let shown = run.until("the preset", |screen| !screen.picture.profiles.is_empty());
    assert_eq!(shown.picture.chosen, 2);
    assert_eq!(
        shown.picture.advice.first().map(String::as_str),
        Some("Extra High is no longer available. Balanced was picked for your card.")
    );
    assert_eq!(
        shown.picture.frames.as_deref(),
        Some("Estimate: 61 FPS average, measured on Another card.")
    );
    let left_out = shown
        .more
        .graphics
        .rows
        .iter()
        .find(|row| row.name == "LARP_GONE")
        .expect("the change");
    assert_eq!(
        (left_out.label.as_str(), left_out.problem.as_deref()),
        (
            "LARP_GONE",
            Some("Your change to LARP_GONE isn't supported in this version.")
        )
    );
    // The choice stays the person's, for a list that has it again.
    assert_eq!(
        home.settings().profile,
        Profile::named("extra-high".to_owned())
    );
}

/// G1, P7: the reset button on the Graphics card shows only while the values differ from what
/// SixStar recommends: stepping the preset away and back to the automatic pick leaves nothing to
/// reset.
#[test]
fn choosing_the_automatic_picks_own_preset_by_name_shows_no_reset_button() {
    let home = Home::new("rest-reset-glyph");
    let mut settings = picked(&home);
    settings.sandbox_off = false;
    settings.hdr = false;
    keep(&home, &settings);
    let mut run = Run::start_with(&home, &FakeCheck::four_k(Maker::Amd, 24 << 10), parts());
    let shown = run.until("the settings", |screen| {
        !screen.picture.profiles.is_empty()
            && screen.more.graphics.rows.iter().any(|row| {
                row.name == "LARP_RESOLUTION"
                    && row.value == "3840x2160"
                    && row.source == Some(Source::Measured)
            })
    });
    assert!(!shown.more.graphics.changed);
    // One step away from the automatic pick shows the glyph.
    run.handle(Event::PickProfile(3));
    run.until("another preset", |screen| screen.more.graphics.changed);
    assert_eq!(home.settings().profile, Profile::named("high".to_owned()));
    // One step back chooses the automatic pick's own preset by name: nothing differs, so the
    // glyph goes.
    run.handle(Event::PickProfile(4));
    let shown = run.until("the automatic pick again", |screen| {
        screen.picture.chosen == 4 && !screen.more.graphics.changed
    });
    assert_eq!(
        home.settings().profile,
        Profile::named("very-high".to_owned())
    );
    assert!(
        shown
            .more
            .graphics
            .rows
            .iter()
            .all(|row| row.source != Some(Source::Person))
    );
}

/// W7-c, W7-e: a setting changed on the Graphics page is the person's; the preset's own value
/// takes the change away again; Back to recommended clears the change and returns to the
/// automatic pick without touching another section.
#[test]
fn a_single_change_is_the_persons_until_the_presets_value_is_back() {
    let home = Home::new("rest-single");
    let mut settings = picked(&home);
    settings.sandbox_off = false;
    settings.hdr = false;
    keep(&home, &settings);
    let mut run = Run::start_with(&home, &FakeCheck::four_k(Maker::Amd, 8 << 10), parts());
    let shown = run.until("the settings", |screen| {
        // The rows wait for the check's computer, as the preset card does.
        !screen.picture.profiles.is_empty()
            && screen
                .more
                .graphics
                .rows
                .iter()
                .any(|row| row.name == SCALE && row.kind == sixstar::ui::GraphicsKind::Option)
    });
    let rows = &shown.more.graphics.rows;
    let index = rows
        .iter()
        .position(|row| row.name == SCALE)
        .expect("the upscaling");
    let place = |value: &str| {
        rows[index]
            .choices
            .iter()
            .position(|choice| choice == value)
            .expect("the value")
    };
    assert_eq!(rows[index].value, "balanced");
    assert_eq!(rows[index].source, Some(Source::Larp));
    let changed = |source| {
        move |screen: &Screen| {
            screen
                .more
                .graphics
                .rows
                .iter()
                .find(|row| row.name == SCALE)
                .is_some_and(|row| row.source == Some(source))
        }
    };
    let quality = rows[index].choices[place("quality")].clone();
    let balanced = rows[index].choices[place("balanced")].clone();
    run.handle(Event::SetGraphics(SCALE.to_owned(), quality));
    let shown = run.until("the change", changed(Source::Person));
    assert!(shown.more.graphics.changed);
    assert_eq!(
        home.settings()
            .profile_switches
            .get(SCALE)
            .map(String::as_str),
        Some("quality")
    );
    run.handle(Event::SetGraphics(SCALE.to_owned(), balanced));
    let shown = run.until("the preset's own", changed(Source::Larp));
    assert!(!shown.more.graphics.changed);
    assert!(home.settings().profile_switches.is_empty());

    // Back to recommended clears a change and a chosen preset, leaving the Proton page's
    // switches alone.
    run.handle(Event::SetGraphics(SCALE.to_owned(), "quality".to_owned()));
    run.until("a change", changed(Source::Person));
    run.handle(Event::ProtonSwitch(sixstar::ui::ProtonSwitch::Hdr, true));
    run.until("hdr on", |screen| {
        screen
            .more
            .proton
            .on
            .contains(&sixstar::ui::ProtonSwitch::Hdr)
    });
    run.handle(Event::Recommended(Section::Graphics));
    let shown = run.until("graphics recommended", |screen| {
        !screen.more.graphics.changed
            && screen
                .more
                .graphics
                .rows
                .iter()
                .all(|row| row.source != Some(Source::Person))
    });
    assert!(
        shown
            .more
            .proton
            .on
            .contains(&sixstar::ui::ProtonSwitch::Hdr)
    );
    assert!(!shown.more.advanced.sandbox_off);
    assert_eq!(home.settings().profile, Profile::automatic());
    assert!(home.settings().profile_switches.is_empty());
    assert!(home.settings().hdr);
}

/// C6-a: Check now while a game runs waits for its end, and then asks the host.
#[test]
fn a_check_asked_for_during_a_game_comes_after_it() {
    let home = Home::new("rest-check-later");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", "exec sleep 600");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    running(&mut run, Phase::Starting);
    run.handle(Event::CheckUpdates);
    let news = |screen: &Screen| screen.more.updates.news.clone().unwrap_or_default();
    run.until("it waits", |screen| {
        news(screen) == "Updates are checked after the game ends."
    });
    run.handle(Event::Stop);
    run.until("stopped", |screen| screen.stage == Stage::Stopped);
    run.until("asked", |screen| {
        news(screen) == "No update server responded."
    });
}

/// C6-a: each end of a check says its own sentence, as the update thread tells it.
#[test]
fn every_end_of_a_check_has_its_sentence() {
    let home = Home::new("rest-check-ends");
    let mut settings = picked(&home);
    settings.daily_update_check = true;
    keep(&home, &settings);
    let (told, events) = mpsc::channel();
    // The thread's own switch is off: only what this test tells reaches the page.
    let updates = updates_over(&home, |_| {});
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Parts {
            updates: Some(updates),
            update_events: Some(events),
            ..parts()
        },
    );
    ready(&mut run);
    let refused = |why| {
        Checked::Refused(vec![Refusal {
            host: "https://one.example/".to_owned(),
            why,
        }])
    };
    let news = |presets, fixes| {
        Checked::New(News {
            presets,
            fixes,
            offers: Vec::new(),
        })
    };
    let hour_ago = crate::harness::test_day() - std::time::Duration::from_secs(3600);
    for (checked, sentence) in [
        (
            news(true, 2),
            "From the next start: new presets and 2 crash fixes.",
        ),
        (news(false, 1), "From the next start: 1 new crash fix."),
        // Nothing to say but when it was.
        (Checked::UpToDate { at: hour_ago }, ""),
        (
            refused(Refused::BadSignature),
            "The update list has an invalid signature and was ignored.",
        ),
        (
            refused(Refused::TooLarge { limit: 1 }),
            "Can't read the update list. Retrying tomorrow.",
        ),
        (
            refused(Refused::NotKept {
                path: home.root.clone(),
                source: std::io::ErrorKind::PermissionDenied.into(),
            }),
            "Couldn't save updates to the settings folder.",
        ),
        (
            Checked::NoAnswer {
                daily: true,
                hosts: vec![Unanswered {
                    host: "https://one.example/".to_owned(),
                    detail: "gone".to_owned(),
                }],
            },
            "No update server responded. Retrying tomorrow.",
        ),
        (
            refused(Refused::NewerFormat { format: 2 }),
            "Latest updates require a newer SixStar. Download it from the SixStar page.",
        ),
    ] {
        told.send(update::Event::Checking).expect("the launcher");
        run.until("a check began", |screen| screen.more.updates.checking);
        let answered = matches!(checked, Checked::New(_) | Checked::UpToDate { .. });
        told.send(update::Event::Checked(checked))
            .expect("the launcher");
        let ended = run.until(sentence, |screen| {
            !screen.more.updates.checking
                && screen.more.updates.news.as_deref().unwrap_or_default() == sentence
        });
        assert_eq!(
            ended.more.updates.checked.as_deref(),
            Some("Checked just now"),
            "{sentence}"
        );
        assert_eq!(ended.more.updates.current, answered, "{sentence}");
    }
    // The last one stands beside Play too, and stops nothing.
    run.until("beside Play", |screen| {
        screen.stage
            == Stage::Advised(
                "Latest updates require a newer SixStar. Download it from the SixStar page."
                    .to_owned(),
            )
    });
}

/// U9: a list past its day says since when nothing came, beside Play and among the updates.
#[test]
fn a_stale_list_says_since_when_no_updates_came() {
    const SENTENCE: &str = "No updates received since 13 December 2026. Check your network, then \
                            check again.";
    let home = Home::new("rest-stale");
    keep(&home, &picked(&home));
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Parts {
            clock: || crate::harness::test_day() + std::time::Duration::from_hours(24 * 365),
            ..parts()
        },
    );
    let shown = run.until("the advice", |screen| {
        screen.stage == Stage::Advised(SENTENCE.to_owned())
    });
    assert_eq!(shown.more.updates.news.as_deref(), Some(SENTENCE));
}

/// larp's lines of a game in its world: 10 s at 60 and 40 frames a second, and the most of the
/// card's memory it used.
const IN_THE_WORLD: &str = "cat <<'LINE'
2026-12-14T21:00:00.000000Z  INFO larp_gpu::host: 61.0 fps, 16.4 ms/frame (1.0 ms), 520 draws/frame; dropped per frame: 0
2026-12-14T21:00:05.000000Z  INFO larp_gpu::host: 60.0 fps, 16.7 ms/frame (1.0 ms), 610 draws/frame; dropped per frame: 0
2026-12-14T21:00:05.000000Z  INFO larp_gpu::host: card memory, the system's count: the card's own in use 9626 MB of a budget of 20000 MB, 1
2026-12-14T21:00:10.000000Z  INFO larp_gpu::host: 40.0 fps, 25.0 ms/frame (1.0 ms), 610 draws/frame; dropped per frame: 0
[larp exited with code 0]
LINE";

/// C7-a to C7-c: a game that reached its world says how it ran, from its own log, also at the next
/// start of the window; one that never got there has no figures, and nothing but larp's own log
/// and the record keeps the numbers.
#[test]
fn a_finished_game_says_how_it_ran_at_every_later_start() {
    let home = Home::new("rest-ran");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", IN_THE_WORLD);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    assert_eq!(ready(&mut run).last_game, None);
    run.handle(Event::Play);
    let shown = run.until("closed", |screen| screen.stage == Stage::Closed);
    let figures = Some(LastGame {
        average: 50,
        lowest: 40,
        video_memory: Some("9.4\u{a0}GB".to_owned()),
    });
    assert_eq!(shown.last_game, figures);
    assert!(shown.play_time.is_some(), "all play time");

    // They are still there at the next start of SixStar.
    drop(run);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let shown = ready(&mut run);
    assert_eq!(shown.last_game, figures);
    assert!(shown.play_time.is_some(), "all play time");
    let mut logs: Vec<_> = fs::read_dir(home.folders().data.join("logs"))
        .expect("the logs")
        .map(|entry| entry.expect("a log").file_name())
        .collect();
    logs.sort();
    assert_eq!(
        logs,
        ["sixstar-history.json", "sixstar-run-000001.log"],
        "the numbers lie beside"
    );
    let settings =
        fs::read_to_string(home.folders().config.join("settings.json")).expect("the settings");
    assert!(!settings.contains("FPS") && !settings.contains("9626"));

    // The title alone draws a few dozen.
    let title = IN_THE_WORLD
        .replace(" 520 draws", " 52 draws")
        .replace(" 610 draws", " 61 draws")
        .replace("[larp exited with code 0]\nLINE", "LINE\nexec sleep 600");
    say(&home, "stand-in.sh", &title);
    run.saves_read();
    run.handle(Event::Play);
    running(&mut run, Phase::Starting);
    run.handle(Event::Stop);
    let shown = run.until("stopped", |screen| {
        screen.stage == Stage::Stopped && screen.last_game.is_none()
    });
    assert!(shown.play_time.is_some(), "all play time");
}

/// A game that reached its world and whose start left a saved setting out: the window has its
/// figures and names the setting.
#[test]
fn a_finished_game_says_how_it_ran_and_names_the_setting_left_out() {
    let home = Home::new("rest-ran-left-out");
    let mut settings = picked(&home);
    settings
        .extra_variables
        .insert("LARP_RESOLUTION".to_owned(), "1x1".to_owned());
    keep(&home, &settings);
    say(&home, "stand-in.sh", IN_THE_WORLD);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    let shown = run.until("closed", |screen| screen.stage == Stage::Closed);
    assert_eq!(shown.last_game.map(|last| last.average), Some(50));
    assert_eq!(
        shown.left_out.as_deref(),
        Some("Settings left out: LARP_RESOLUTION.")
    );
}

/// W7-b, W7-c, W7-h: the Graphics page's rows come from the list, the card and the person's
/// changes; a change is kept as the person's single change; the Proton page's names take none.
#[test]
fn graphics_rows_come_from_the_list_the_card_and_the_persons_changes() {
    let home = Home::new("graphics-rows");
    let mut run = Run::start_with(&home, &FakeCheck::four_k(Maker::Nvidia, 24 << 10), parts());
    let shown = run.until("the graphics rows", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.name == "LARP_RESOLUTION" && row.value == "3840x2160")
    });
    let rows = &shown.more.graphics.rows;
    let option = |label: &str| {
        rows.iter()
            .find(|row| row.label == label && row.kind == sixstar::ui::GraphicsKind::Option)
    };
    let options = rows
        .iter()
        .filter(|row| row.kind == sixstar::ui::GraphicsKind::Option)
        .count();
    assert_eq!(options, 156);
    assert_eq!(
        rows.iter()
            .filter(|row| row.kind == sixstar::ui::GraphicsKind::Option && row.next_start)
            .count(),
        28
    );
    let sharpening = option("Upscaler sharpening").expect("upscaler sharpening");
    assert_eq!(sharpening.value, "0.2");
    for label in [
        "Tinted see-through shadows",
        "Long shadows",
        "Particle shadows",
    ] {
        assert!(option(label).expect(label).next_start, "{label}");
    }
    let resolution = option("Resolution").expect("resolution");
    assert_eq!(resolution.value, "3840x2160");
    assert_eq!(resolution.source, Some(Source::Measured));
    let upscaler = option("Upscaler").expect("upscaler");
    assert_eq!(upscaler.value, "dlss");
    assert_eq!(upscaler.source, Some(Source::Larp));
    let hdr = option("HDR10 output").expect("hdr");
    assert!(hdr.proton);
    assert_eq!(hdr.control, sixstar::ui::GraphicsControl::None);
    assert_eq!(hdr.value, "off");

    // A value outside larp's list is shown as it is, and kept as the person's change.
    run.handle(Event::SetGraphics("LARP_FRAME_RATE".into(), "75".into()));
    let shown = run.until("the frame-rate change", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.name == "LARP_FRAME_RATE" && row.changed)
    });
    let rate = shown
        .more
        .graphics
        .rows
        .iter()
        .find(|row| row.name == "LARP_FRAME_RATE")
        .expect("the frame-rate row");
    assert_eq!(rate.value, "75");
    assert_eq!(rate.source, Some(Source::Person));
    assert_eq!(rate.tip, "");
    assert_eq!(rate.source_tip, "Yours. Preset: 60.");
    assert!(rate.choices.iter().any(|choice| choice == "75"));
    assert_eq!(
        home.settings()
            .profile_switches
            .get("LARP_FRAME_RATE")
            .map(String::as_str),
        Some("75")
    );

    // A switch is a change too.
    run.handle(Event::SetGraphics("stretch".into(), "1".into()));
    let shown = run.until("the stretch switch", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.name == "stretch" && row.changed)
    });
    let stretch = shown
        .more
        .graphics
        .rows
        .iter()
        .find(|row| row.name == "stretch")
        .expect("the stretch row");
    assert!(stretch.on);
    assert_eq!(stretch.value, "1");
    assert_eq!(stretch.source, Some(Source::Person));

    // The Proton page's switches own LARP_HDR, and the table refuses an unusable value: neither
    // is kept.
    let before = home.settings().profile_switches;
    run.handle(Event::SetGraphics("LARP_HDR".into(), "on".into()));
    run.handle(Event::SetGraphics("LARP_RESOLUTION".into(), "1x1".into()));
    run.handle(Event::SetGraphics("LARP_GONE".into(), "1".into()));
    run.handle(Event::SetGraphics("vignette".into(), "off".into()));
    let shown = run.until("the vignette change", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.name == "vignette" && row.changed)
    });
    let after = home.settings().profile_switches;
    assert_eq!(after.get("LARP_FRAME_RATE").map(String::as_str), Some("75"));
    assert_eq!(after.get("stretch").map(String::as_str), Some("1"));
    assert_eq!(after.get("vignette").map(String::as_str), Some("off"));
    assert!(!after.contains_key("LARP_HDR"));
    assert!(!after.contains_key("LARP_RESOLUTION"));
    assert!(!after.contains_key("LARP_GONE"));
    assert_eq!(after.len(), before.len() + 1);
    let hdr = shown
        .more
        .graphics
        .rows
        .iter()
        .find(|row| row.name == "LARP_HDR")
        .expect("the HDR row");
    assert_eq!(hdr.value, "off");
}

/// W7-d: after a check finds another card the rows show the preset's value for it.
#[test]
fn graphics_rows_follow_a_new_card_after_a_check() {
    let home = Home::new("graphics-card");
    let check = FakeCheck::four_k(Maker::Amd, 8 << 10);
    let mut run = Run::start_with(&home, &check, parts());
    let shown = run.until("the AMD rows", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.name == "LARP_UPSCALER" && row.value == "fsr")
    });
    let upscaler = shown
        .more
        .graphics
        .rows
        .iter()
        .find(|row| row.name == "LARP_UPSCALER")
        .expect("the upscaler row");
    assert_eq!(upscaler.value, "fsr");
    assert_eq!(upscaler.source, Some(Source::Larp));
    let mut nvidia = crate::harness::card_named(Maker::Nvidia, "GeForce RTX 4090");
    nvidia.video_memory = 24 << 30;
    *check.card.lock().expect("the card") = Some(nvidia);
    run.launcher.came_to_front();
    let shown = run.until("the NVIDIA rows", |screen| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .any(|row| row.name == "LARP_UPSCALER" && row.value == "dlss")
    });
    let resolution = shown
        .more
        .graphics
        .rows
        .iter()
        .find(|row| row.name == "LARP_RESOLUTION")
        .expect("the resolution row");
    assert_eq!(resolution.value, "3840x2160");
    assert_eq!(resolution.source, Some(Source::Measured));
}

/// W7-d: a change the table cannot use shows P4 beside its row and keeps the preset's value; a
/// change without a row shows at the end by its stored name.
#[test]
fn unusable_changes_show_p4_and_keep_the_preset_value() {
    let home = Home::new("graphics-unusable");
    let mut settings = picked(&home);
    settings.profile_switches = BTreeMap::from([
        ("LARP_RESOLUTION".to_owned(), "1x1".to_owned()),
        ("LARP_GONE".to_owned(), "1".to_owned()),
    ]);
    keep(&home, &settings);
    let mut run = Run::start_with(&home, &FakeCheck::four_k(Maker::Amd, 24 << 10), parts());
    let shown = run.until("the unusable rows", |screen| {
        // The rows wait for the check's computer, as the preset card does.
        !screen.picture.profiles.is_empty()
            && screen
                .more
                .graphics
                .rows
                .iter()
                .any(|row| row.name == "LARP_RESOLUTION" && row.problem.is_some())
    });
    let rows = &shown.more.graphics.rows;
    let resolution = rows
        .iter()
        .find(|row| row.name == "LARP_RESOLUTION")
        .expect("the resolution row");
    assert_eq!(resolution.value, "3840x2160");
    assert_eq!(
        resolution.problem.as_deref(),
        Some("Your change to Resolution isn't supported in this version.")
    );
    let gone = rows
        .iter()
        .find(|row| row.name == "LARP_GONE")
        .expect("the stored-name row");
    assert_eq!(gone.label, "LARP_GONE");
    assert_eq!(
        gone.problem.as_deref(),
        Some("Your change to LARP_GONE isn't supported in this version.")
    );
    assert_eq!(gone.value, "1");
    assert_eq!(gone.source, Some(Source::Person));
    assert_eq!(
        rows.iter()
            .filter(|row| row.kind == sixstar::ui::GraphicsKind::Option)
            .count(),
        157
    );
}

/// F1: the crash panel's fix writes over a value changed in larp's menu for that one option,
/// starts the game with it, and another open change still asks afterwards.
#[test]
fn the_fix_after_a_crash_writes_over_an_f10_change_and_starts() {
    let home = Home::new("rest-fix-f10");
    let mut settings = picked(&home);
    settings.profile = Profile::named("balanced".to_owned());
    keep(&home, &settings);
    let settings_file = home.folders().data.join("game/data/00000000/settings.ini");
    let marker = home.root.join("ran-once");
    say(
        &home,
        "stand-in.sh",
        &format!(
            "if [ ! -e '{m}' ]; then\n  touch '{m}'\n  printf 'upscaler_mode = native\\ngamma = \
             14\\n' >> '{f}'\n  {crash}\nfi\nexit 0",
            m = marker.display(),
            f = settings_file.display(),
            crash = NATIVE_CRASH,
        ),
    );
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    assert_eq!(crash(&mut run).crash.fix.as_deref(), Some(CHANGE));
    fs::remove_file(home.root.join("prepared")).expect("forget the first start");
    run.saves_read();
    run.handle(Event::ApplyFix);
    let shown = run.until("the question after the fixed game", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "14")
    });
    assert!(
        home.root.join("prepared").exists(),
        "the fixed game did not start"
    );
    assert_eq!(
        shown
            .changes
            .rows
            .iter()
            .map(|row| row.label.as_str())
            .collect::<Vec<_>>(),
        ["Gamma"],
        "the settled option came back to the question"
    );
    let text = fs::read_to_string(&settings_file).expect("settings.ini");
    let last = text
        .lines()
        .rfind(|line| line.trim_start().starts_with("upscaler_mode"))
        .map(|line| line.trim().to_owned());
    assert_eq!(last.as_deref(), Some("upscaler_mode = quality"), "{text}");
    assert!(
        text.lines().any(|line| line.trim() == "gamma = 14"),
        "{text}"
    );
    let kept = home.settings();
    assert_eq!(
        kept.profile_switches.get(SCALE).map(String::as_str),
        Some("quality")
    );
    assert_eq!(kept.profile_switches.len(), 1);
}

/// F1: a fix whose setting goes by variable, because its value is outside larp's menu choices,
/// settles that option and reaches the next game as the variable.
#[test]
fn the_fix_after_a_crash_goes_by_variable_outside_the_menu() {
    let home = Home::new("rest-fix-f10-variable");
    let mut settings = picked(&home);
    settings.profile = Profile::named("balanced".to_owned());
    keep(&home, &settings);
    let settings_file = home.folders().data.join("game/data/00000000/settings.ini");
    let marker = home.root.join("ran-once");
    let seen = home.root.join("frame-rate");
    say(
        &home,
        "stand-in.sh",
        &format!(
            "if [ ! -e '{m}' ]; then\n  touch '{m}'\n  printf 'frame_rate = 60\\n' >> '{f}'\n  \
             {crash}\nfi\nprintf '%s\\n' \"$LARP_FRAME_RATE\" > '{seen}'\nexit 0",
            m = marker.display(),
            f = settings_file.display(),
            crash = NATIVE_CRASH,
            seen = seen.display(),
        ),
    );
    let updates = updates_over(&home, |list| {
        list["fixes"] = serde_json::json!([{
            "id": "frame-rate-fix",
            "crash": {
                "exit_codes": [-2_147_483_645],
                "log": [
                    "larp: unhandled exception 0x80000003 at larp-image-b99f876b74d4a77f.dll+0x2219650",
                    "rax 0x1 rdx 0x882000",
                    "rdx 0x882000 rsi"
                ]
            },
            "cause": "A frame-rate fix.",
            "setting": {"name": "LARP_FRAME_RATE", "value": "75"}
        }]);
    });
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Parts {
            updates: Some(updates),
            ..parts()
        },
    );
    ready(&mut run);
    run.handle(Event::Play);
    assert_eq!(
        crash(&mut run).crash.fix.as_deref(),
        Some("Frame-rate cap: 75")
    );
    fs::remove_file(home.root.join("prepared")).expect("forget the first start");
    run.saves_read();
    run.handle(Event::ApplyFix);
    run.until("the fixed game ended", |screen| {
        screen.stage == Stage::Closed || screen.stage == Stage::Stopped
    });
    assert_eq!(
        fs::read_to_string(&seen).expect("what the game got").trim(),
        "75"
    );
    let text = fs::read_to_string(&settings_file).expect("settings.ini");
    let last = text
        .lines()
        .rfind(|line| line.trim_start().starts_with("frame_rate"))
        .map(|line| line.trim().to_owned());
    assert_eq!(
        last.as_deref(),
        Some("frame_rate = 60"),
        "the menu's line changed on a variable route"
    );
    assert_eq!(
        home.settings()
            .profile_switches
            .get("LARP_FRAME_RATE")
            .map(String::as_str),
        Some("75")
    );
}

/// A Balanced start whose menu change to native upscaling ends in the known crash.
fn crash_after_menu_change(home: &Home) {
    let mut settings = picked(home);
    settings.profile = Profile::named("balanced".to_owned());
    keep(home, &settings);
    let settings_file = home.folders().data.join("game/data/00000000/settings.ini");
    say(
        home,
        "stand-in.sh",
        &format!(
            "printf 'upscaler_mode = native\\n' >> '{}'\n{NATIVE_CRASH}",
            settings_file.display()
        ),
    );
}

/// F1: while another holder keeps the game lock, the crash panel's button says so beside Play
/// and starts nothing, leaving the person's change as it was.
#[test]
fn the_fix_after_a_crash_says_so_while_the_game_lock_is_held() {
    let home = Home::new("rest-fix-locked");
    crash_after_menu_change(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    assert_eq!(crash(&mut run).crash.fix.as_deref(), Some(CHANGE));
    fs::remove_file(home.root.join("prepared")).expect("forget the first start");
    run.saves_read();
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.folders().data.join("game.lock"))
        .expect("the lock file");
    lock.lock().expect("hold the game lock");
    run.handle(Event::ApplyFix);
    let refused = run.until("the busy sentence", |screen| {
        screen.stage == Stage::Failed("The game is still running. Close it first.".to_owned())
    });
    assert!(
        !home.root.join("prepared").exists(),
        "a game started while the lock was held"
    );
    assert_eq!(refused.crash.fix, None);
    assert!(home.settings().profile_switches.is_empty());
    drop(lock);
}

/// F1: when the settings cannot be saved, the crash panel's button says so beside Play, puts the
/// change back and starts nothing.
#[test]
fn the_fix_after_a_crash_says_so_when_the_settings_cannot_be_saved() {
    let home = Home::new("rest-fix-unsaved");
    crash_after_menu_change(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    assert_eq!(crash(&mut run).crash.fix.as_deref(), Some(CHANGE));
    fs::remove_file(home.root.join("prepared")).expect("forget the first start");
    let blocker = home.folders().config.join("settings.json.tmp");
    fs::create_dir_all(blocker.join("in-the-way")).expect("block the save");
    run.saves_read();
    run.handle(Event::ApplyFix);
    let refused = run.until("the unsaved sentence", |screen| {
        screen.stage == Stage::Failed("Couldn't save changes.".to_owned())
    });
    assert!(
        !home.root.join("prepared").exists(),
        "a game started without saved settings"
    );
    assert_eq!(refused.crash.fix, None);
    assert_eq!(refused.more.unsaved, None);
    assert!(home.settings().profile_switches.is_empty());
    fs::remove_dir_all(&blocker).expect("free the way");
}
