//! Play's figures of how the game was played: no run, one short run, a long total, and the three
//! figures after a game.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sixstar::ui::Screen;

use crate::common::screens::{self, SIZES};
use crate::opened::Opened;

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn save(opened: &Opened, name: &str, (width, height): (u16, u16)) {
    let picture = opened.headless.picture(width, height);
    picture.write(&pictures().join(format!("{name}-{width}x{height}.ppm")));
}

/// PA1-g: Play's figures show the total play time and when the last run was played, and after a
/// game the last game's average frames and video memory beside them; nothing shows before the
/// first game, they leave for a panel and while a game runs, and the last-played time is in the
/// time figure's tip.
#[test]
fn the_play_strip_shows_the_total_the_last_played_time_and_the_last_game() {
    let now = SystemTime::now();
    let empty = screens::found();
    let opened = Opened::new(&empty, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let what = format!("{width}x{height}");

        // No run recorded: no figure at all.
        opened.display(&empty);
        save(&opened, "play-no-run", (width, height));
        assert!(
            opened
                .controls()
                .iter()
                .all(|control| !control.name.starts_with("Time played:")),
            "{what}: a play-time figure before any run"
        );

        // One short run: under an hour, counted in minutes, with the last played time in its tip.
        let short = screens::short_run(now);
        opened.display(&short);
        save(&opened, "play-short-run", (width, height));
        let time = opened.control("Time played: 42 min");
        assert!(time.enabled, "{what}");
        assert!(
            time.description.contains("Last played 2 hours ago"),
            "{what}: {}",
            time.description
        );

        // A long total and the last played time.
        let long = screens::long_total(now);
        opened.display(&long);
        save(&opened, "play-long-total", (width, height));
        let time = opened.control("Time played: 14 h 22 min");
        assert!(
            time.description.contains("Last played 2 days ago"),
            "{what}: {}",
            time.description
        );

        // After a game: the three figures in a row, over the stars.
        let after = screens::after_game(now);
        opened.display(&after);
        save(&opened, "after-game", (width, height));
        let figures = [
            opened.control("Time played: 14 h 22 min").edges,
            opened.control("Last game: 87 FPS").edges,
            opened.control("Video memory: 9.4\u{a0}GB").edges,
        ];
        let stars = opened.stars().edges;
        let mut left = 0.0_f32;
        for figure in figures {
            assert!(
                figure.left >= left && figure.bottom <= stars.top,
                "{what}: {figure:?} beside {stars:?}"
            );
            left = figure.left;
        }
        opened.assert_tidy_in_view(&format!("after-game {what}"));

        // While a game runs the figures stand away; with only a time played, one figure stands.
        let running = Screen {
            stage: screens::running().stage,
            ..after
        };
        opened.display(&running);
        assert!(
            !opened
                .words()
                .iter()
                .any(|word| word == "14 h 22 min" || word == "87 FPS"),
            "{what}: figures over a running game: {:?}",
            opened.words()
        );
        opened.display(&screens::long_total(now));
        opened.control("Time played: 14 h 22 min");
        assert!(
            opened
                .controls()
                .iter()
                .all(|control| !control.name.starts_with("Last game:")),
            "{what}: a last-game figure with no last game"
        );
    }
    // Over a panel the figures are hidden whole.
    let after = screens::after_game(now);
    for panel in [screens::getting(), screens::crash()] {
        let panel = Screen {
            play_time: after.play_time.clone(),
            last_game: after.last_game.clone(),
            ..panel
        };
        opened.display(&panel);
        assert!(
            !opened
                .words()
                .iter()
                .any(|word| word == "14 h 22 min" || word == "87 FPS"),
            "beside a panel: {:?}",
            opened.words()
        );
    }
}
