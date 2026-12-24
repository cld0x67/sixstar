//! Play's play-time strip: no run, one short run, a long total, and the length in front of the
//! after-game line.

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

/// PA1-g: the strip over the stars shows all play time and when the last run was played, or no
/// play-time line before any run; under an hour it counts minutes; the after-game line begins
/// with the run's length in the same form; with no play-time line nothing moves to fill its
/// place; the strip stands as it was while a game runs, and leaves for a panel.
#[test]
fn the_play_strip_shows_the_total_the_last_played_time_and_the_last_game() {
    let now = SystemTime::now();
    let empty = screens::found();
    let opened = Opened::new(&empty, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let what = format!("{width}x{height}");

        // No run recorded: no play-time line.
        opened.display(&empty);
        save(&opened, "play-no-run", (width, height));
        assert!(
            !opened
                .words()
                .iter()
                .any(|word| word.starts_with("Play time:")),
            "{what}: a play-time line before any run"
        );

        // One short run: under an hour, counted in minutes.
        let short = screens::short_run(now);
        opened.display(&short);
        save(&opened, "play-short-run", (width, height));
        let short_line = opened.text("Play time: 42 min. Last played 2 hours ago.");
        assert!(!short_line.is_cut, "{what}: {short_line:?}");

        // A long total and the last played time.
        let long = screens::long_total(now);
        opened.display(&long);
        save(&opened, "play-long-total", (width, height));
        let long_line = opened.text("Play time: 14 h 22 min. Last played 2 days ago.");
        assert!(!long_line.is_cut, "{what}: {long_line:?}");

        // After a game: the same strip, and the after-game line with its length in front.
        let after = screens::after_game(now);
        opened.display(&after);
        save(&opened, "after-game", (width, height));
        let after_line = opened.text(
            "14 min. Last game: 87 FPS average, 52 FPS lowest, 9.4\u{a0}GB of video memory. \
             Generated frames excluded.",
        );
        assert!(!after_line.is_cut, "{what}: {after_line:?}");
        let play = opened
            .text("Play time: 14 h 22 min. Last played 2 days ago.")
            .edges;
        let game = after_line.edges;
        assert!(
            play.bottom <= game.top && game.bottom <= opened.stars().edges.top,
            "{what}: {play:?} and {game:?} over the stars"
        );
        opened.assert_tidy_in_view(&format!("after-game {what}"));

        // With no play-time line nothing moves to fill its place: the last game's line ends on
        // the same bottom edge as with one, and the play-time line alone does too.
        let only_game = Screen {
            play_time: None,
            ..after
        };
        opened.display(&only_game);
        let game_alone = opened
            .text(
                "14 min. Last game: 87 FPS average, 52 FPS lowest, 9.4\u{a0}GB of video memory. \
                 Generated frames excluded.",
            )
            .edges;
        assert!(
            (game_alone.bottom - game.bottom).abs() < 0.1,
            "{what}: the game line moved from {game:?} to {game_alone:?}"
        );
        opened.display(&screens::long_total(now));
        let line_alone = opened
            .text("Play time: 14 h 22 min. Last played 2 days ago.")
            .edges;
        assert!(
            (line_alone.bottom - play.bottom).abs() < 0.1,
            "{what}: the play-time line moved from {play:?} to {line_alone:?}"
        );

        // While a game runs the line stands as it was.
        let running = Screen {
            stage: screens::running().stage,
            ..screens::short_run(now)
        };
        opened.display(&running);
        opened.text("Play time: 42 min. Last played 2 hours ago.");
    }
    // Over a panel the strip is hidden whole.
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
                .any(|word| word.starts_with("Play time:") || word.starts_with("14 min. Last")),
            "beside a panel: {:?}",
            opened.words()
        );
    }
}
