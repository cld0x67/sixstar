//! A sandboxed game is heard through the sound bridge, and hears the microphone only with its
//! switch on, on a computer of the test's own with a desktop sound system of its own: nothing plays
//! on or records from the devices of the person who runs the tests.

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::launch;
use sixstar::engine::state::Settings;
use sixstar::engine::watch::Verdict;

use crate::computer::{OUTPUT, add_microphone, listen_to, on_a_computer, start_desktop};
use crate::fixture::{Fixture, wait_until};
use crate::recording::loudest;

/// A game that names its default output and plays a second of noise to it.
const NOISY_GAME: &str = "LC_ALL=C pactl info | grep '^Default Sink'; \
    head -c 192000 /dev/urandom | pacat --raw --format=s16le --rate=48000 --channels=2; \
    echo '[larp exited with code 0]'";
/// A game that names its default input, then runs until it is stopped.
const LISTENING_GAME: &str = "LC_ALL=C pactl info | grep '^Default Source'; sleep 1000";

fn play(sound: bool) -> (String, f32) {
    let _servers = start_desktop();
    let heard = listen_to(OUTPUT);
    let fixture = Fixture::new();
    fixture.umu(NOISY_GAME);
    let mut settings = Settings::default();
    settings.sound = sound;
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    let mut game = launch::start(&start, &fixture.desktop(), |_| {}).expect("the start");
    let started = Instant::now();
    while !game.has_ended() {
        assert!(started.elapsed() < Duration::from_secs(60), "no end");
        game.status();
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(game.wait().ending.verdict, Verdict::Ended);
    // What was on its way when the game ended.
    thread::sleep(Duration::from_millis(500));
    let loudest = loudest(&heard.heard().right);
    (fixture.log_text(), loudest)
}

/// What the game names as its input, and what the launcher was told of the sound's reach, with the
/// game's own sound off so that only the microphone is told.
fn listen(microphone: bool) -> (String, Vec<String>) {
    let _servers = start_desktop();
    let _microphone = add_microphone();
    let fixture = Fixture::new();
    fixture.umu(LISTENING_GAME);
    let mut settings = Settings::default();
    settings.sound = false;
    settings.microphone = microphone;
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    let (tell, told) = mpsc::channel();
    let game = launch::start(&start, &fixture.desktop(), move |reach| {
        drop(tell.send(format!("{reach:?}")));
    })
    .expect("the start");
    wait_until("the game names its input", || {
        fixture.log_text().ends_with('\n')
    });
    let mut reaches = Vec::new();
    if microphone {
        reaches.push(
            told.recv_timeout(Duration::from_secs(60))
                .expect("told of the microphone"),
        );
    }
    game.stop().expect("the stop");
    assert_eq!(game.wait().ending.verdict, Verdict::Stopped);
    reaches.extend(told.try_iter());
    (fixture.log_text(), reaches)
}

#[test]
fn sandboxed_game_is_heard_through_the_bridge() {
    on_a_computer("sound::sandboxed_game_is_heard_through_the_bridge", || {
        let (log, loudest) = play(true);
        assert_eq!(log, "Default Sink: sixstar\n[larp exited with code 0]\n");
        assert!(loudest > 0.1, "the desktop heard nothing: {loudest}");
    });
}

#[test]
fn game_with_sound_off_has_an_output_and_is_not_heard() {
    on_a_computer(
        "sound::game_with_sound_off_has_an_output_and_is_not_heard",
        || {
            let (log, loudest) = play(false);
            assert_eq!(log, "Default Sink: sixstar\n[larp exited with code 0]\n");
            assert!(loudest < 0.001, "the desktop heard the game: {loudest}");
        },
    );
}

#[test]
fn sandboxed_game_hears_the_microphone_with_its_switch_on() {
    on_a_computer(
        "sound::sandboxed_game_hears_the_microphone_with_its_switch_on",
        || {
            assert_eq!(
                listen(true),
                (
                    "Default Source: sixstar-microphone\n".to_owned(),
                    vec!["Reach { way: Microphone, reached: true }".to_owned()]
                )
            );
        },
    );
}

#[test]
fn sandboxed_game_has_no_microphone_with_its_switch_off() {
    on_a_computer(
        "sound::sandboxed_game_has_no_microphone_with_its_switch_off",
        || {
            // The server inside has no input of its own to name.
            assert_eq!(
                listen(false),
                ("Default Source: @DEFAULT_SOURCE@\n".to_owned(), Vec::new())
            );
        },
    );
}
