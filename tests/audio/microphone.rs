//! The desktop's microphone, as a program inside records it.

use std::fs::{self, File};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::Signal;

use crate::computer::{
    Launcher, add_microphone, ask, end_desktop, on_a_computer, output, processes,
    recording_streams, shared, sleep_all, sleep_these, speak, start_desktop, wait_until,
};
use crate::recording::{Recording, loudest, test_sound};
use crate::{
    RECORD, SOON, Session, all_ends_after, end_the_game,
    game_reaches_no_sound_system_but_its_own_when,
};

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn voice_arrives_inside_in_time_with_its_pitch_loudness_and_sides() {
    on_a_computer(
        "microphone::voice_arrives_inside_in_time_with_its_pitch_loudness_and_sides",
        || {
            let session = Session::start_hearing(62);
            thread::sleep(session.length);
            session.is_in_time_since(session.start);
            // It stays there.
            session.is_in_time_since(session.start + Duration::from_secs(40));
            session.arrived_whole();
        },
    );
}

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn voice_is_live_again_after_the_launcher_stood_still() {
    on_a_computer(
        "microphone::voice_is_live_again_after_the_launcher_stood_still",
        || {
            let session = Session::start_hearing(36);
            thread::sleep(Duration::from_secs(2));
            sleep_these(&[session.launcher.process()], Duration::from_secs(20));
            session.is_live_since(Instant::now());
        },
    );
}

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn voice_is_live_again_after_the_desktop_stood_still() {
    on_a_computer(
        "microphone::voice_is_live_again_after_the_desktop_stood_still",
        || {
            let session = Session::start_hearing(36);
            thread::sleep(Duration::from_secs(2));
            sleep_these(&session.servers, Duration::from_secs(20));
            session.is_live_since(Instant::now());
        },
    );
}

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn voice_is_live_again_after_the_computer_slept() {
    on_a_computer(
        "microphone::voice_is_live_again_after_the_computer_slept",
        || {
            let session = Session::start_hearing(16);
            thread::sleep(Duration::from_secs(2));
            sleep_all(Duration::from_secs(5));
            session.is_live_since(Instant::now());
        },
    );
}

#[test]
fn switched_off_the_game_records_only_its_own_sound() {
    on_a_computer(
        "microphone::switched_off_the_game_records_only_its_own_sound",
        || {
            start_desktop();
            add_microphone();
            let mut launcher = Launcher::ready("pactl list short sources | cut -f 2; sleep 3");
            thread::sleep(Duration::from_secs(1));
            let streams = recording_streams();
            assert_eq!(streams, [] as [String; 0], "the desktop shows a microphone");
            assert_eq!(launcher.word(), "over");
            assert_eq!(output(), "sixstar.monitor\n");
            // Nothing tells the window of a microphone that is off.
            assert_eq!(
                launcher.reaches_so_far(),
                ["Reach { way: Speakers, reached: true }"]
            );
        },
    );
}

#[test]
fn game_records_silence_without_an_input_and_the_voice_once_there_is_one() {
    on_a_computer(
        "microphone::game_records_silence_without_an_input_and_the_voice_once_there_is_one",
        || {
            fs::write(shared("sound"), test_sound(90)).expect("write the sound");
            ask("mkfifo /tmp/shared/inside");
            start_desktop();
            let mut launcher = Launcher::hearing(&format!("{RECORD} sleep 120"));
            let inside = Recording::start(File::open(shared("inside")).expect("listen inside"));
            let is_silent = || {
                // What is on its way still arrives.
                thread::sleep(Duration::from_millis(500));
                inside.forget();
                thread::sleep(Duration::from_secs(1));
                let heard = inside.heard();
                let (frames, loudest) = (heard.right.len(), loudest(&heard.right));
                eprintln!("{frames} frames, the loudest {loudest}");
                frames > 24_000 && loudest.to_bits() == 0
            };
            let comes = || {
                inside.forget();
                let comes = crate::happens_within(Duration::from_secs(5), || inside.is_loud());
                assert!(comes, "the voice did not come");
            };
            assert!(is_silent(), "the game does not record silence");
            // The desktop's sound server refuses a recording without an input.
            let refused = "Reach { way: Microphone, reached: false }";
            assert_eq!(launcher.next_reach_of("Microphone"), refused);

            let [_, microphone] = add_microphone();
            speak();
            comes();
            let heard = "Reach { way: Microphone, reached: true }";
            assert_eq!(launcher.next_reach_of("Microphone"), heard);

            ask(&format!("pactl unload-module {microphone}"));
            assert!(is_silent(), "the game does not record silence");
            let again =
                ask("pactl load-module module-remap-source master=voice.monitor source_name=again");
            comes();

            ask(&format!("pactl unload-module {again}"));
            assert!(is_silent(), "the game does not record silence");
            assert_eq!(processes(&["sleep"]).len(), 1, "the game ended");
            launcher.stop();
            assert_eq!(launcher.word(), "stopped");
        },
    );
}

#[test]
fn recording_stream_is_named_sixstar_and_lives_only_with_the_game() {
    on_a_computer(
        "microphone::recording_stream_is_named_sixstar_and_lives_only_with_the_game",
        || {
            start_desktop();
            add_microphone();
            assert_eq!(recording_streams(), [] as [String; 0]);
            let mut launcher = Launcher::hearing("sleep 4");
            let mut streams = Vec::new();
            wait_until("the launcher records", || {
                streams = recording_streams();
                !streams.is_empty()
            });
            assert_eq!(
                streams,
                [r#"application.name = "Sixstar", media.name = "Sixstar""#]
            );
            assert_eq!(launcher.word(), "over");
            let ends = crate::happens_within(SOON, || recording_streams().is_empty());
            assert!(ends, "{:?}", recording_streams());
        },
    );
}

#[test]
fn caller_learns_when_the_microphone_is_out_of_reach_and_when_it_is_back() {
    on_a_computer(
        "microphone::caller_learns_when_the_microphone_is_out_of_reach_and_when_it_is_back",
        || {
            let both = |reached: bool| {
                [
                    format!("Reach {{ way: Microphone, reached: {reached} }}"),
                    format!("Reach {{ way: Speakers, reached: {reached} }}"),
                ]
            };
            // Since when the microphone, and the speakers, should be told.
            let are_told_soon = |launcher: &mut Launcher, reached: bool, since: [Instant; 2]| {
                let mut told = [launcher.reach(), launcher.reach()];
                told.sort_by(|(_, one), (_, other)| one.cmp(other));
                assert_eq!(told.clone().map(|(_, reach)| reach), both(reached));
                for ((moment, reach), since) in told.into_iter().zip(since) {
                    let after = moment.saturating_duration_since(since);
                    assert!(after < SOON, "{reach} told {after:?} later");
                }
            };
            // No sound server runs on the desktop yet. The game records only once it runs.
            let start = Instant::now();
            let mut launcher = Launcher::hearing("tail -f /dev/null");
            are_told_soon(&mut launcher, false, [Instant::now(), start]);

            let servers = start_desktop();
            add_microphone();
            let now = Instant::now();
            are_told_soon(&mut launcher, true, [now; 2]);

            let gone = Instant::now();
            end_desktop(&servers, Signal::KILL);
            are_told_soon(&mut launcher, false, [gone; 2]);
            start_desktop();
            add_microphone();
            let now = Instant::now();
            are_told_soon(&mut launcher, true, [now; 2]);

            thread::sleep(Duration::from_secs(1));
            assert!(!launcher.has_told_more(), "{}", launcher.word());
            assert_eq!(processes(&["tail"]).len(), 1);
            launcher.stop();
            assert_eq!(launcher.word(), "stopped");
        },
    );
}

#[test]
fn game_that_hears_reaches_no_sound_system_but_its_own() {
    on_a_computer(
        "microphone::game_that_hears_reaches_no_sound_system_but_its_own",
        || {
            game_reaches_no_sound_system_but_its_own_when(
                true,
                "sixstar\nsixstar-microphone-feed\n",
            );
        },
    );
}

#[test]
#[ignore = "measures real-time delay and load, which a busy computer breaks: run alone with --ignored before a merge"]
fn all_ends_with_the_game_that_hears() {
    on_a_computer("microphone::all_ends_with_the_game_that_hears", || {
        all_ends_after(end_the_game, true);
    });
}

#[test]
fn all_ends_when_the_launcher_stops_the_game_that_hears() {
    on_a_computer(
        "microphone::all_ends_when_the_launcher_stops_the_game_that_hears",
        || {
            all_ends_after(Launcher::stop, true);
        },
    );
}

#[test]
fn all_ends_when_the_launcher_of_the_game_that_hears_is_killed() {
    on_a_computer(
        "microphone::all_ends_when_the_launcher_of_the_game_that_hears_is_killed",
        || {
            all_ends_after(Launcher::kill, true);
        },
    );
}
