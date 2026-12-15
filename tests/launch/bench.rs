//! The bench: the route larp follows, in the sandbox and without it, a game stopped its seconds
//! after it reached the world or at the limit, and what larp's lines in the world sum up to. larp's
//! lines are written here by hand in the shape larp v1.3.1 writes them.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::symlink;
use std::time::{Duration, Instant};

use sixstar::engine::launch::{self, Cut, Measure, Timing};
use sixstar::engine::list::{Fault, Setting};
use sixstar::engine::preset::{Computer, Launch, Unusable};
use sixstar::engine::state::Settings;
use sixstar::engine::watch::{self, Verdict};

use crate::fixture::{Fixture, win};
use crate::start::{in_namespace, sandbox_of};

const ROUTE: &str = "# idle\n20s press A\n26s press A\n";
const SECONDS: Duration = Duration::from_secs(1);
const LIMIT: Duration = Duration::from_mins(1);
/// What the lines of [`recorded`] sum up to, counted by hand: 5 s at 60 fps, 10 s at 40 fps and
/// 5 s at 50 fps; 950 frames, of which at most 4 took longer than 50 ms (the second line's 99th
/// percentile, of 400 frames) and up to 20 longer than 45 ms (its 95th), where 1 % of them is 9.5.
/// The lowest rate and the most memory lie between the first line of the world and the last.
const SUMMED: &str = "\
measured: 20.0 s in the world
average: 47.5 fps
lowest: 40.0 fps over about 5 s
1% low: 20.0 fps or more
frames: 950, without generated frames
video memory: 9100 MB at most
";

/// A line larp writes about the card at `time`, coloured as larp colours it.
fn host(time: &str, message: &str) -> String {
    format!(
        "\x1b[2m{time}\x1b[0m \x1b[32m INFO\x1b[0m \x1b[2mlarp_gpu::host\x1b[0m\x1b[2m:\x1b[0m \
         {message}"
    )
}

fn rate(time: &str, fps: &str, draws: u32) -> String {
    host(
        time,
        &format!(
            "{fps} fps, 16.0 ms/frame (0.2 ms preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; \
             0.0 ms copying back 0.0 MB), {draws} draws/frame; dropped per frame: 0 without a host \
             pipeline (0 being made), 0 indirect executions; the card about 50% busy"
        ),
    )
}

fn presents(time: &str, frames: u32, [median, p95, p99, longest]: [&str; 4]) -> String {
    host(
        time,
        &format!(
            "times between presents over {frames} frames: shortest 0.2 ms, median {median}, 95th \
             percentile {p95}, 99th {p99}, longest {longest}; change from one to the next: median \
             6.2 ms, 95th percentile 19.1, largest 49.6"
        ),
    )
}

fn memory(time: &str, used: u32) -> String {
    host(
        time,
        &format!(
            "  card memory, the system's count: the card's own in use {used} MB of a budget of \
             16000 MB, the PC's shared with the card in use 32 MB of 11470 MB"
        ),
    )
}

/// A run's lines as larp writes them every 5 s: the title screen, a loading scene one draw short of
/// the world, then the world from the turn of the year on, with frame generation on.
fn recorded() -> String {
    let lines = [
        presents("2026-12-31T23:59:48.000000Z", 100, ["2.0", "3.0", "4.0", "500.0"]),
        rate("2026-12-31T23:59:48.000000Z", "200.0", 18),
        memory("2026-12-31T23:59:48.000000Z", 12_000),
        "\x1b[2m2026-12-31T23:59:50.000000Z\x1b[0m \x1b[32m INFO\x1b[0m \
         \x1b[2mlarp_gpu::dlssfg\x1b[0m\x1b[2m:\x1b[0m FSR frame generation: on, 1 generated to each \
         frame of the title (2x) generated_each=1"
            .to_owned(),
        presents("2026-12-31T23:59:53.000000Z", 150, ["20.0", "30.0", "40.0", "900.0"]),
        rate("2026-12-31T23:59:53.000000Z", "30.0", 499),
        memory("2026-12-31T23:59:53.000000Z", 12_500),
        presents("2026-12-31T23:59:58.000000Z", 120, ["20.0", "30.0", "40.0", "950.0"]),
        rate("2026-12-31T23:59:58.000000Z", "25.0", 500),
        memory("2026-12-31T23:59:58.000000Z", 8000),
        presents("2027-01-01T00:00:03.000000Z", 300, ["16.0", "20.0", "25.0", "40.0"]),
        rate("2027-01-01T00:00:03.000000Z", "60.0", 700),
        memory("2027-01-01T00:00:03.000000Z", 9000),
        presents("2027-01-01T00:00:13.000000Z", 400, ["24.0", "30.0", "50.0", "80.0"]),
        rate("2027-01-01T00:00:13.000000Z", "40.0", 650),
        memory("2027-01-01T00:00:13.000000Z", 9100),
        presents("2027-01-01T00:00:18.000000Z", 250, ["18.0", "22.0", "30.0", "45.0"]),
        rate("2027-01-01T00:00:18.000000Z", "50.0", 600),
        memory("2027-01-01T00:00:18.000000Z", 8900),
    ];
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn timing(seconds: Option<Duration>, limit: Duration) -> Timing {
    Timing { seconds, limit }
}

#[test]
fn input_script_is_named_by_the_bench_alone() {
    let refused = Fault::UnknownSetting("LARP_INPUT_SCRIPT".to_owned());
    assert_eq!(
        Setting::new("LARP_INPUT_SCRIPT", "Z:\\route.txt"),
        Err(refused.clone())
    );
    let computer = Computer {
        card: None,
        ram: None,
        threads: None,
        display: None,
    };
    let changes = BTreeMap::from([("LARP_INPUT_SCRIPT".to_owned(), "Z:\\route.txt".to_owned())]);
    let launch = Launch::new(None, &computer, &changes);
    assert_eq!(launch.settings, Vec::new());
    assert_eq!(
        launch.unusable,
        [Unusable {
            name: "LARP_INPUT_SCRIPT".to_owned(),
            why: refused,
        }]
    );
    let start = Fixture::new().silent();
    assert_eq!(
        (
            start.variables.get(OsStr::new("LARP_INPUT_SCRIPT")),
            start.route
        ),
        (None, None)
    );
}

#[test]
fn route_reaches_the_game_in_the_sandbox_and_without_it() {
    for sandbox_off in [false, true] {
        let fixture = Fixture::new();
        fixture.umu(
            r#"echo "$LARP_INPUT_SCRIPT"; cat "$(printf '%s' "$LARP_INPUT_SCRIPT" | cut -c3- | tr '\\' /)""#,
        );
        let mut settings = Settings::default();
        settings.sound = false;
        settings.sandbox_off = sandbox_off;
        let mut start = fixture.plan(&settings, None, &[]).expect("a start");
        start.follow(ROUTE.to_owned()).expect("the route");
        let game = launch::start(&start, &fixture.desktop(), |_| {}).expect("the start");
        let benched = launch::bench(game, timing(Some(SECONDS), LIMIT), |_| {});
        assert_eq!(
            (benched.outcome.ending.verdict, benched.cut, benched.summary),
            (Verdict::Ended, None, None),
            "sandbox off: {sandbox_off}"
        );
        assert_eq!(
            fixture.log_text(),
            format!(
                "{}\n{ROUTE}",
                win(&fixture.path("data/game/sixstar-route.txt"))
            ),
            "sandbox off: {sandbox_off}"
        );
    }
}

#[test]
fn route_is_never_written_through_a_link_the_game_left_in_its_place() {
    let fixture = Fixture::new();
    let letter = fixture.path("home/Documents/letter");
    let route = fixture.path("data/game/sixstar-route.txt");
    symlink(&letter, &route).expect("leave a link");
    fixture.umu("cat sixstar-route.txt");
    let mut start = fixture.silent();
    start.follow(ROUTE.to_owned()).expect("the route");
    let game = launch::start(&start, &fixture.desktop(), |_| {}).expect("the start");
    let benched = launch::bench(game, timing(None, LIMIT), |_| {});
    assert_eq!(benched.outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        fs::read_to_string(&letter).expect("read the letter"),
        "private"
    );
    assert!(!route.is_symlink());
    assert_eq!(fixture.log_text(), ROUTE);
}

#[test]
fn bench_stops_the_game_its_seconds_after_the_world_and_sums_up_larps_lines_in_numbers_alone() {
    let fixture = Fixture::new();
    fs::write(fixture.path("data/game/recorded.log"), recorded()).expect("write larp's lines");
    fixture.umu("cat recorded.log; sleep 1000");
    let game = launch::start(&fixture.silent(), &fixture.desktop(), |_| {}).expect("the start");
    let namespace = sandbox_of(&fixture);
    let started = Instant::now();
    let benched = launch::bench(game, timing(Some(SECONDS), LIMIT), |_| {});
    let took = started.elapsed();
    let world = benched.world_after.expect("the world");
    assert!(
        took >= world + SECONDS,
        "{took:?} after the start, in the world {world:?} after it"
    );
    assert!(
        took < world + SECONDS + watch::INTERVAL + Duration::from_secs(5),
        "{took:?} after the start, in the world {world:?} after it"
    );
    assert_eq!(in_namespace(&namespace), Vec::<u32>::new());
    assert_eq!(
        (benched.cut, benched.outcome.ending.verdict),
        (Some(Cut::Measured), Verdict::Stopped)
    );
    assert_eq!(benched.summary.expect("a summary").to_string(), SUMMED);
}

#[test]
fn game_that_never_reaches_the_world_is_stopped_at_the_limit() {
    let fixture = Fixture::new();
    let title: String = recorded()
        .lines()
        .take(7)
        .map(|line| format!("{line}\n"))
        .collect();
    fs::write(fixture.path("data/game/recorded.log"), title).expect("write larp's lines");
    fixture.umu("cat recorded.log; sleep 1000");
    let game = launch::start(&fixture.silent(), &fixture.desktop(), |_| {}).expect("the start");
    let namespace = sandbox_of(&fixture);
    let started = Instant::now();
    let benched = launch::bench(game, timing(Some(LIMIT), SECONDS), |_| {});
    let took = started.elapsed();
    assert!(took >= SECONDS, "{took:?}");
    assert!(
        took < SECONDS + watch::INTERVAL + Duration::from_secs(5),
        "{took:?}"
    );
    assert_eq!(in_namespace(&namespace), Vec::<u32>::new());
    assert_eq!(
        (
            benched.cut,
            benched.world_after,
            benched.summary,
            benched.outcome.ending.verdict
        ),
        (Some(Cut::NeverInTheWorld), None, None, Verdict::Stopped)
    );
}

/// larp's lines without their colours, as the log reader hands them on.
#[test]
fn summary_says_what_larps_lines_left_out() {
    let plain = |line: String| {
        line.replace("\x1b[2m", "")
            .replace("\x1b[0m", "")
            .replace("\x1b[32m", "")
    };
    let mut measure = Measure::default();
    measure.line(&plain(rate("2026-12-14T21:00:00.000000Z", "61.0", 520)));
    assert!(measure.in_the_world());
    assert_eq!(measure.summary(), None);
    measure.line(&plain(rate("2026-12-14T21:00:05.000000Z", "60.0", 610)));
    assert_eq!(
        measure.summary().expect("a summary").to_string(),
        "\
measured: 5.0 s in the world
average: 60.0 fps
lowest: 60.0 fps over about 5 s
1% low: not in larp's lines
frames: not in larp's lines
video memory: not in larp's lines
"
    );
}
