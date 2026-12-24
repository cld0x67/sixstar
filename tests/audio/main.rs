//! Plays a known sound in the sandbox and listens to what a desktop's output gets of it.
//!
//! These tests fail where bubblewrap, PipeWire, WirePlumber or PulseAudio's tools are missing. They
//! never play to, record from or change the sound system of the machine they run on.
//!
//! The desktop's sound system here has no right to run ahead of other programs, as it has on a real
//! desktop, so a machine that is too busy breaks the sound off by itself. These tests judge the
//! seconds in which it kept time. Whether the launcher breaks the sound off is what the tests beside
//! its `bridge` module find out, on clocks of their own.

#![cfg(target_os = "linux")]

mod computer;
mod microphone;
mod recording;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal};
use sixstar::engine::audio::{self, Audio, Error, Settings};

use computer::{
    Launcher, MICROPHONE, OUTPUT, add_microphone, add_output, ask, be_the_launcher, computer,
    end_desktop, happens_within, listen_to, on_a_computer, output, processes,
    real_session_in_reach, record_from, recording_streams, run, runtime_folder, shared, sleep_all,
    sleep_these, speak, start_desktop, start_desktop_without_output, start_servers, wait_until,
};
use recording::{
    Recording, STEADY, Watch, level, loudest, loudness, mean, median, pitch, pitch_of, test_sound,
};

/// Plays the test's sound through the PulseAudio interface, which Wine uses too.
const PLAY: &str = "pacat --playback --raw --format=float32le --rate=48000 --channels=2 \
    --latency-msec=200 /tmp/shared/sound";
/// Hands the test what the output inside gets.
const LISTEN: &str = "parec --raw --format=float32le --rate=48000 --channels=2 \
    --latency-msec=100 --device=@DEFAULT_MONITOR@ >/tmp/shared/inside & sleep 1;";
/// Hands the test what a program inside records from its default input.
const RECORD: &str = "parec --raw --format=float32le --rate=48000 --channels=2 \
    --latency-msec=100 --device=@DEFAULT_SOURCE@ >/tmp/shared/inside &";
/// The most that the launcher may add between the two outputs.
const LATEST: f64 = 120.0;
const SOON: Duration = Duration::from_secs(2);

#[test]
#[ignore = "the launcher that the other tests start"]
fn launcher() {
    be_the_launcher();
}

fn start_desktop_and_listen() -> Recording {
    start_desktop();
    listen_to(OUTPUT)
}

/// The test's sound on its way between the game and the desktop, recorded at both ends.
struct Session {
    /// The programs of the desktop's sound system.
    servers: Vec<Pid>,
    launcher: Launcher,
    /// Where the sound starts, and where it arrives.
    origin: Recording,
    arrival: Recording,
    watch: Watch,
    start: Instant,
    /// Of the test's sound.
    length: Duration,
}

impl Session {
    /// A game that plays the test's sound to the desktop's output.
    fn start(seconds: u32) -> Self {
        let start = Instant::now();
        let watch = Watch::start();
        fs::write(shared("sound"), test_sound(seconds)).expect("write the sound");
        ask("mkfifo /tmp/shared/inside");
        let servers = start_desktop();
        let arrival = listen_to(OUTPUT);
        let launcher = Launcher::ready(&format!(
            "{LISTEN} date +%s%N; {PLAY}; date +%s%N; echo ended {}",
            "$?"
        ));
        let origin = Recording::start(File::open(shared("inside")).expect("listen inside"));
        wait_until("the sound comes", || arrival.is_loud());
        Self {
            servers,
            launcher,
            origin,
            arrival,
            watch,
            start,
            length: Duration::from_secs(seconds.into()),
        }
    }

    /// A game that records the desktop's microphone while the test's sound is played to it.
    fn start_hearing(seconds: u32) -> Self {
        let start = Instant::now();
        let watch = Watch::start();
        fs::write(shared("sound"), test_sound(seconds)).expect("write the sound");
        ask("mkfifo /tmp/shared/inside");
        let servers = start_desktop();
        add_microphone();
        let origin = record_from(MICROPHONE);
        let launcher = Launcher::hearing(&format!("{RECORD} sleep {}", seconds + 30));
        let arrival = Recording::start(File::open(shared("inside")).expect("listen inside"));
        speak();
        wait_until("the voice comes", || arrival.is_loud());
        Self {
            servers,
            launcher,
            origin,
            arrival,
            watch,
            start,
            length: Duration::from_secs(seconds.into()),
        }
    }

    /// Checks how late the seconds of the sound arrived that started after `since`.
    fn is_in_time_since(&self, since: Instant) {
        let there = self.origin.heard().times();
        let here = self.arrival.heard().times();
        // The newest one may still be on the way.
        let until = *there.values().max().expect("a sound");
        let (mut all, mut calm) = (Vec::new(), Vec::new());
        let mut lost = 0_usize;
        for (second, there) in there {
            if !(since..until).contains(&there) {
                continue;
            }
            let keeps_time = self.watch.kept_time_around(there);
            let Some(here) = here.get(&second) else {
                lost += usize::from(keeps_time);
                continue;
            };
            let delay = here.duration_since(there).as_secs_f64() * 1000.0;
            all.push(delay);
            calm.extend(keeps_time.then_some(delay));
        }
        // A sound from before a standstill, and a delay that has grown, are late in each second.
        // A busy computer spares some.
        assert!(all.len() >= 3, "only these came, in ms: {all:?}");
        let mut best = all.clone();
        best.sort_unstable_by(f64::total_cmp);
        assert!(best[best.len() / 4] <= LATEST, "in ms: {all:?}");
        if calm.len() >= 3 {
            assert!(mean(&calm) <= LATEST, "in ms, in calm seconds: {calm:?}");
            assert!(lost <= 1 + calm.len() / 10, "{lost} lost beside {calm:?}");
        }
    }

    /// The same from one second after `moment` on, for the next few seconds.
    fn is_live_since(&self, moment: Instant) {
        thread::sleep(Duration::from_secs(12));
        self.is_in_time_since(moment + Duration::from_secs(1));
    }

    /// Waits for the game's end, and checks that it played for as long as its sound is.
    fn was_not_held_up(&mut self) {
        assert_eq!(self.launcher.word(), "over");
        let output = output();
        let [from, to, "ended 0"] = output.lines().collect::<Vec<_>>()[..] else {
            panic!("the game did not play to its end: {output}");
        };
        let [from, to] = [from, to].map(|time| time.parse::<u64>().expect("a time"));
        // It takes a moment to start and to end. The standstills of these tests are twice as long.
        let played = Duration::from_nanos(to - from);
        let most = self.length + Duration::from_secs(10);
        assert!((self.length..most).contains(&played), "{played:?}");
    }
}

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn tone_arrives_in_time_with_its_pitch_loudness_and_sides() {
    on_a_computer(
        "tone_arrives_in_time_with_its_pitch_loudness_and_sides",
        || {
            let mut session = Session::start(62);
            session.was_not_held_up();
            session.is_in_time_since(session.start);
            // It stays there.
            session.is_in_time_since(session.start + Duration::from_secs(40));
            session.arrived_whole();
        },
    );
}

impl Session {
    /// Checks the pitch, the loudness and the sides of what arrived.
    fn arrived_whole(&self) {
        let here = self.arrival.heard();
        // What both sides and the second's own pitch say, in the middle of all seconds.
        let middle = |judge: fn(&[f32], &[f32], f64) -> f64| {
            median(here.starts().into_iter().map(|(second, start)| {
                let part = start..start + 9_600;
                let (left, right) = (&here.left[part.clone()], &here.right[part]);
                judge(left, right, pitch_of(second))
            }))
        };
        for (what, found, expected) in [
            ("level left", middle(|left, _, _| level(left)), 0.5),
            ("level right", middle(|_, right, _| level(right)), 0.25),
            ("pitch left", middle(|left, _, own| pitch(left) / own), 1.0),
            (
                "pitch right",
                middle(|_, right, _| pitch(right) / STEADY),
                1.0,
            ),
            (
                "right on the left",
                middle(|left, _, _| loudness(left, STEADY)),
                0.0,
            ),
            (
                "left on the right",
                middle(|_, right, own| loudness(right, own)),
                0.0,
            ),
        ] {
            assert!(
                (found - expected).abs() < 0.005,
                "{what}: {found} instead of {expected}"
            );
        }
    }
}

/// The command starts once a sound played at that moment would be heard: the sound system's
/// probe runs before the command, and the command's sound reaches the desktop. What is measured
/// is that order and the arrival of the sound, not how long the runner takes to schedule the
/// processes or whether the desktop's sound system breaks the sound off while it is busy.
#[test]
fn command_starts_once_it_would_be_heard() {
    on_a_computer("command_starts_once_it_would_be_heard", || {
        fs::write(shared("sound"), test_sound(3)).expect("write the sound");
        let here = start_desktop_and_listen();
        // The game command marks its start, then plays the test's sound with the real player.
        let game = format!("echo started >> /tmp/shared/order; {PLAY}");
        let mut launcher = Launcher::with_sound_probe(&game);
        assert_eq!(launcher.word(), "ready");
        assert_eq!(launcher.word(), "over");
        // The sound system was proved heard before the command started: each probe of
        // `inside.sh` leaves a mark, and the command marks its start only after that proof.
        let order = fs::read_to_string(shared("order")).expect("the probe and the command's marks");
        let marks: Vec<&str> = order.lines().collect();
        assert!(
            marks.len() > 1 && marks[..marks.len() - 1].iter().all(|mark| *mark == "probe"),
            "the sound system was not first proved heard: {marks:?}"
        );
        assert_eq!(
            marks.last().copied(),
            Some("started"),
            "the command did not start after the proof: {marks:?}"
        );
        // The desktop heard the command's sound: at least a second of it and one of its tones.
        wait_until("the command's sound is heard", || {
            let heard = here.heard();
            heard
                .right
                .iter()
                .filter(|sample| sample.abs() > 0.01)
                .count()
                > 48_000
                && !heard.starts().is_empty()
        });
        let heard = here.heard();
        assert!(
            !heard.starts().is_empty(),
            "no tone of the command's sound was heard"
        );
    });
}

#[test]
fn program_that_dies_or_hangs_is_named_and_the_command_never_starts() {
    on_a_computer(
        "program_that_dies_or_hangs_is_named_and_the_command_never_starts",
        || {
            let programs = [
                ("pipewire", "PipeWire"),
                ("wireplumber", "WirePlumber"),
                ("pipewire-pulse", "PipeWirePulse"),
            ];
            // An answer that takes 20 seconds is another error.
            for script in ["exit 1", "exec sleep 60"] {
                let launchers = programs.map(|(program, name)| {
                    let game = "touch /tmp/shared/started";
                    (Launcher::with_fake(game, program, script), name)
                });
                for (mut launcher, name) in launchers {
                    assert_eq!(launcher.word(), format!("Failed({name})"));
                    assert_eq!(launcher.word(), "over");
                }
            }
            assert!(!shared("started").exists());
        },
    );
}

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn sound_is_live_again_after_the_launcher_stood_still() {
    on_a_computer("sound_is_live_again_after_the_launcher_stood_still", || {
        let mut session = Session::start(36);
        thread::sleep(Duration::from_secs(2));
        sleep_these(&[session.launcher.process()], Duration::from_secs(20));
        session.is_live_since(Instant::now());
        session.was_not_held_up();
    });
}

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn sound_is_live_again_after_the_desktop_stood_still() {
    on_a_computer("sound_is_live_again_after_the_desktop_stood_still", || {
        let mut session = Session::start(36);
        thread::sleep(Duration::from_secs(2));
        sleep_these(&session.servers, Duration::from_secs(20));
        session.is_live_since(Instant::now());
        session.was_not_held_up();
    });
}

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn sound_is_live_again_after_the_computer_slept() {
    on_a_computer("sound_is_live_again_after_the_computer_slept", || {
        let session = Session::start(16);
        thread::sleep(Duration::from_secs(2));
        sleep_all(Duration::from_secs(5));
        session.is_live_since(Instant::now());
    });
}

#[test]
fn sound_follows_the_default_output_and_survives_its_absence() {
    on_a_computer(
        "sound_follows_the_default_output_and_survives_its_absence",
        || {
            fs::write(shared("sound"), test_sound(60)).expect("write the sound");
            let servers = start_desktop_without_output();
            let mut launcher = Launcher::ready(&format!("{PLAY}; echo ended $?"));
            let comes = |here: &Recording| {
                here.forget();
                let comes = happens_within(Duration::from_secs(5), || here.is_loud());
                assert!(comes, "the sound did not come");
            };
            thread::sleep(Duration::from_secs(2));

            let first = add_output("first");
            let at_first = listen_to("first");
            comes(&at_first);

            let second = add_output("second");
            let at_second = listen_to("second");
            comes(&at_second);
            at_first.forget();
            thread::sleep(Duration::from_secs(1));
            assert!(!at_first.is_loud(), "both outputs play");

            ask(&format!("pactl unload-module {second}"));
            comes(&at_first);

            ask(&format!("pactl unload-module {first}"));
            thread::sleep(Duration::from_secs(2));
            add_output("third");
            comes(&listen_to("third"));

            // The desktop's sound system starts over.
            end_desktop(&servers, Signal::TERM);
            start_servers();
            add_output("fourth");
            comes(&listen_to("fourth"));

            assert_eq!(launcher.word(), "over");
            assert_eq!(output(), "ended 0\n");
        },
    );
}

#[test]
fn caller_learns_when_the_desktop_is_out_of_reach_and_when_it_is_back() {
    on_a_computer(
        "caller_learns_when_the_desktop_is_out_of_reach_and_when_it_is_back",
        || {
            let away = "Reach { way: Speakers, reached: false }";
            let back = "Reach { way: Speakers, reached: true }";
            let is_told_soon = |launcher: &mut Launcher, expected: &str, since: Instant| {
                let (moment, reach) = launcher.reach();
                assert_eq!(reach, expected);
                let after = moment.saturating_duration_since(since);
                assert!(after < SOON, "told {after:?} later");
            };
            // No sound server runs on the desktop yet.
            let start = Instant::now();
            let mut launcher = Launcher::ready("tail -f /dev/null");
            is_told_soon(&mut launcher, away, start);

            let servers = start_desktop();
            is_told_soon(&mut launcher, back, Instant::now());

            // Its socket goes with it.
            let gone = Instant::now();
            end_desktop(&servers, Signal::KILL);
            is_told_soon(&mut launcher, away, gone);
            start_desktop();
            is_told_soon(&mut launcher, back, Instant::now());

            // The game played on all the while.
            thread::sleep(Duration::from_secs(1));
            assert!(!launcher.has_told_more(), "{}", launcher.word());
            assert_eq!(processes(&["tail"]).len(), 1);
            launcher.stop();
            assert_eq!(launcher.word(), "stopped");
        },
    );
}

#[test]
fn caller_learns_when_the_desktop_never_answers() {
    on_a_computer("caller_learns_when_the_desktop_never_answers", || {
        // Where the desktop's sound server listens, something takes the connection and says
        // nothing, as a sound server that hangs does.
        let socket = runtime_folder().join("pulse/native");
        fs::create_dir_all(runtime_folder().join("pulse")).expect("make a folder");
        let hung = UnixListener::bind(&socket).expect("listen");
        let start = Instant::now();
        let mut launcher = Launcher::ready("tail -f /dev/null");
        let (moment, reach) = launcher.reach();
        assert_eq!(reach, "Reach { way: Speakers, reached: false }");
        let after = moment.saturating_duration_since(start);
        assert!(after < SOON, "told {after:?} later");

        drop(hung);
        fs::remove_file(&socket).expect("remove the socket");
        start_desktop();
        let (_, reach) = launcher.reach();
        assert_eq!(reach, "Reach { way: Speakers, reached: true }");
        thread::sleep(Duration::from_secs(1));
        assert!(!launcher.has_told_more(), "{}", launcher.word());
        launcher.stop();
        assert_eq!(launcher.word(), "stopped");
    });
}

#[test]
fn caller_learns_at_once_in_a_session_without_a_sound_server_to_find() {
    on_a_computer(
        "caller_learns_at_once_in_a_session_without_a_sound_server_to_find",
        || {
            start_desktop();
            let start = Instant::now();
            let mut launcher = Launcher::without_session("sleep 60");
            let (moment, reach) = launcher.reach();
            assert_eq!(reach, "Reach { way: Speakers, reached: false }");
            let after = moment.saturating_duration_since(start);
            assert!(after < SOON, "told {after:?} later");
            thread::sleep(Duration::from_secs(1));
            assert!(!launcher.has_told_more(), "{}", launcher.word());
        },
    );
}

#[test]
fn switched_off_nothing_is_heard_and_the_game_has_its_output() {
    on_a_computer(
        "switched_off_nothing_is_heard_and_the_game_has_its_output",
        || {
            fs::write(shared("sound"), test_sound(3)).expect("write the sound");
            let here = start_desktop_and_listen();
            let mut launcher = Launcher::silent(&format!(
                "LC_ALL=C pactl info | grep 'Default Sink'; {PLAY}; echo ended $?"
            ));
            thread::sleep(Duration::from_secs(1));
            assert_eq!(ask("pactl list short sink-inputs"), "");
            assert_eq!(launcher.word(), "over");
            assert_eq!(output(), "Default Sink: sixstar\nended 0\n");
            assert_eq!(loudest(&here.heard().right).to_bits(), 0);
        },
    );
}

/// What the game finds of sound systems, with `sinks` as the names of the outputs inside.
fn game_reaches_no_sound_system_but_its_own_when(hearing: bool, sinks: &str) {
    start_desktop();
    add_microphone();
    let game = "env | grep -i -e pulse -e pipewire -e sound -e audio
        find /run /tmp -type s | sort
        tail -n +2 /proc/net/unix | grep -c @
        pactl list short sinks | cut -f 2
        pactl list short clients | grep -c SixStar
        for number in 7 8 9; do
            if [ -e /proc/self/fd/$number ]; then echo \"descriptor $number\"; fi
        done";
    let mut launcher = if hearing {
        Launcher::hearing(game)
    } else {
        Launcher::ready(game)
    };
    assert_eq!(launcher.word(), "over");
    let runtime = runtime_folder().display().to_string();
    assert_eq!(
        output(),
        format!(
            "PULSE_SERVER=unix:{runtime}/pulse/native\n\
            {runtime}/pipewire-0\n\
            {runtime}/pipewire-0-manager\n\
            {runtime}/pulse/native\n\
            0\n{sinks}0\n"
        )
    );
}

#[test]
fn game_reaches_no_sound_system_but_its_own() {
    on_a_computer("game_reaches_no_sound_system_but_its_own", || {
        game_reaches_no_sound_system_but_its_own_when(false, "sixstar\n");
    });
}

#[test]
fn any_bytes_from_the_game_are_a_sound_no_louder_than_full_scale() {
    on_a_computer(
        "any_bytes_from_the_game_are_a_sound_no_louder_than_full_scale",
        || {
            let here = start_desktop_and_listen();
            let launcher = Launcher::ready(
                "for process in $(pgrep -x pipewire); do
                    printf odd >/proc/$process/fd/8
                    cat /dev/urandom >/proc/$process/fd/8 &
                done
                sleep 60",
            );
            wait_until("the noise comes", || here.is_loud());
            let memory = || {
                let status = fs::read_to_string(format!("/proc/{}/status", launcher.process()));
                status
                    .expect("the launcher runs")
                    .lines()
                    .find_map(|line| line.strip_prefix("VmRSS:")?.trim().strip_suffix(" kB"))
                    .and_then(|size| size.parse::<u64>().ok())
                    .expect("a size")
            };
            let before = memory();
            thread::sleep(Duration::from_secs(8));
            // A busy computer can break the sound off for a moment; a launcher that stopped stays
            // silent.
            wait_until("the launcher still plays", || here.is_loud());
            let after = memory();
            assert!(after < before + 4_096, "from {before} to {after} kB");
            let here = here.heard();
            for side in [&here.left, &here.right] {
                let loudest = loudest(side);
                assert!((0.5..=1.0).contains(&loudest), "{loudest}");
            }
        },
    );
}

#[test]
#[ignore = "another test starts it on computers without one of the programs"]
fn missing_program() {
    let settings = Settings {
        sound: true,
        microphone: true,
    };
    let Err(Error::Missing(checked)) = audio::check() else {
        panic!("nothing is missing");
    };
    let Err(Error::Missing(refused)) = Audio::start(settings, "/bin/true".into(), [], |_| {})
    else {
        panic!("the game would start");
    };
    println!("missing: {checked} {refused}");
}

#[test]
fn missing_program_is_named_before_anything_starts() {
    let programs = [
        "pipewire",
        "wireplumber",
        "pipewire-pulse",
        "pactl",
        "pacat",
    ];
    for program in programs {
        let mut folder = vec!["--tmpfs", "/usr/local/bin", "--tmpfs", "/usr/bin"];
        let files = programs.map(|other| (other, format!("/usr/bin/{other}")));
        for (other, file) in &files {
            // Nothing starts them, so any two files do: one that may run and one that may not.
            let target = if *other == program {
                "/proc/version"
            } else {
                "/proc/self/exe"
            };
            folder.extend(["--symlink", target, file]);
        }
        let output = computer("missing_program", &folder)
            .output()
            .expect("start bubblewrap");
        let words = String::from_utf8_lossy(&output.stdout);
        assert!(
            words.contains(&format!("missing: {program} {program}\n")),
            "{program}: {words}"
        );
    }
}

#[test]
fn launcher_needs_no_sound_library_to_start() {
    // The loader prints what it would load.
    let output = Command::new(env!("CARGO_BIN_EXE_sixstar"))
        .env("LD_TRACE_LOADED_OBJECTS", "1")
        .output()
        .expect("start the loader");
    let libraries = String::from_utf8_lossy(&output.stdout);
    assert!(libraries.contains("libc.so"), "{libraries}");
    for library in ["asound", "jack", "pipewire", "pulse", "sndio"] {
        assert!(!libraries.contains(library), "{libraries}");
    }
}

/// Starts a game, lets `end` end it, and checks that only the desktop is left. With `hearing`, the
/// microphone is on.
fn all_ends_after(end: fn(&mut Launcher), hearing: bool) {
    // The game is a `tail` that never ends by itself. Inside, a `pacat` feeds the microphone.
    let programs = ["pipewire", "wireplumber", "pipewire-pulse", "pacat", "tail"];
    start_desktop();
    add_microphone();
    let desktop = processes(&programs);
    let game = "tail -f /dev/null";
    let (mut launcher, started) = if hearing {
        (Launcher::hearing(game), 5)
    } else {
        (Launcher::ready(game), 4)
    };
    wait_until("the launcher plays", || {
        !ask("pactl list short sink-inputs").is_empty()
    });
    wait_until("the launcher records", || {
        recording_streams().is_empty() != hearing
    });
    wait_until("the game runs", || {
        processes(&programs).len() == desktop.len() + started
    });
    end(&mut launcher);
    let ends = happens_within(SOON, || {
        processes(&programs) == desktop
            && ask("pactl list short sink-inputs").is_empty()
            && recording_streams().is_empty()
    });
    assert!(ends, "{:?} is left", processes(&programs));
}

fn end_the_game(_: &mut Launcher) {
    ask("pkill -x tail");
}

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn all_ends_with_the_game() {
    on_a_computer("all_ends_with_the_game", || {
        all_ends_after(end_the_game, false);
    });
}

#[test]
fn all_ends_when_the_launcher_stops_it() {
    on_a_computer("all_ends_when_the_launcher_stops_it", || {
        all_ends_after(Launcher::stop, false);
    });
}

#[test]
fn all_ends_when_the_launcher_is_killed() {
    on_a_computer("all_ends_when_the_launcher_is_killed", || {
        all_ends_after(Launcher::kill, false);
    });
}

#[test]
fn volume_mixer_shows_one_stream_named_sixstar() {
    on_a_computer("volume_mixer_shows_one_stream_named_sixstar", || {
        start_desktop();
        let _launcher = Launcher::ready("sleep 60");
        let mut names = String::new();
        wait_until("the launcher plays", || {
            names = run("LC_ALL=C pactl list sink-inputs | grep -e application.name -e media.name")
                .unwrap_or_default();
            !names.is_empty()
        });
        let names: Vec<&str> = names.lines().map(str::trim).collect();
        assert_eq!(
            names,
            [
                r#"application.name = "SixStar""#,
                r#"media.name = "SixStar""#
            ]
        );
    });
}

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn playing_takes_under_two_percent_of_a_core_on_a_thread_of_its_own() {
    on_a_computer(
        "playing_takes_under_two_percent_of_a_core_on_a_thread_of_its_own",
        || {
            fs::write(shared("sound"), test_sound(60)).expect("write the sound");
            let here = start_desktop_and_listen();
            let launcher = Launcher::ready(PLAY);
            wait_until("the sound comes", || here.is_loud());
            let threads = format!("/proc/{}/task", launcher.process());
            let used = || {
                Path::new(&threads)
                    .read_dir()
                    .expect("list the threads")
                    .map(|thread| {
                        let folder = thread.expect("list the threads").path();
                        let read = |name| fs::read_to_string(folder.join(name)).expect("read");
                        let time = read("schedstat");
                        let time = time.split(' ').next().and_then(|time| time.parse().ok());
                        (read("comm").trim().to_owned(), time.expect("nanoseconds"))
                    })
                    .collect::<BTreeMap<String, u64>>()
            };
            let before = used();
            thread::sleep(Duration::from_secs(10));
            let (sound, others): (Vec<_>, Vec<_>) = used()
                .into_iter()
                .map(|(name, time)| {
                    let before = before.get(&name).copied().unwrap_or_default();
                    (name, Duration::from_nanos(time - before))
                })
                .partition(|(name, _)| name == "sound");
            let [(_, sound)] = sound[..] else {
                panic!("no thread of its own: {others:?}");
            };
            let most = Duration::from_millis(200);
            assert!(!sound.is_zero() && sound < most, "{sound:?} in 10 s");
            let others: Duration = others.into_iter().map(|(_, time)| time).sum();
            assert!(others < Duration::from_millis(20), "{others:?} elsewhere");
        },
    );
}

#[test]
#[ignore = "another test starts it on a computer that a real session reaches into"]
fn computer_with_a_session() {
    on_a_computer("computer_with_a_session", || {
        println!("the body ran");
    });
}

#[test]
fn these_tests_refuse_a_computer_that_reaches_a_real_session() {
    // An empty file where the sound server of a session would listen.
    let socket = runtime_folder().join("pulse/native").display().to_string();
    let reached = |more: &[&str]| {
        let output = computer("computer_with_a_session", more)
            .output()
            .expect("start bubblewrap");
        String::from_utf8_lossy(&output.stdout).contains("the body ran")
    };
    assert!(reached(&[]));
    assert!(!reached(&["--ro-bind", "/dev/null", &socket]));
    assert!(!reached(&["--dir", "/dev/snd"]));
    assert!(!reached(&["--setenv", "PULSE_SERVER", "tcp:localhost"]));
    assert!(!reached(&["--share-net"]));
    // The control: this is what the machine itself looks like, or the network alone.
    assert_ne!(real_session_in_reach(), [] as [std::string::String; 0]);
}
