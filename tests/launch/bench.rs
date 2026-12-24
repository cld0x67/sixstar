//! The bench: the route larp follows, in the sandbox and without it, a game stopped its seconds
//! after it reached the world or at the limit, and what larp's lines in the world sum up to, beside
//! what the game's processes used meanwhile. larp's lines are written here by hand in the shape
//! larp v1.3.1 writes them; the game is a stand-in of the tests' own.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sixstar::engine::launch::{self, Cut, Measure, Timing, Told, Usage};
use sixstar::engine::list::{Fault, Overrides, Setting};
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
    let launch = Launch::new(Overrides::strict(), None, &computer, &changes);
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
        let benched = launch::bench(game, timing(Some(SECONDS), LIMIT), None, |_| {});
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
    let benched = launch::bench(game, timing(None, LIMIT), None, |_| {});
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
    let benched = launch::bench(game, timing(Some(SECONDS), LIMIT), None, |_| {});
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
    let benched = launch::bench(game, timing(Some(LIMIT), SECONDS), None, |_| {});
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

/// What the stand-in game holds in memory, in MiB.
const HELD: usize = 64;
/// Where the stand-in writes its resident size before it takes [`HELD`] MiB, in the game folder.
const BEFORE_HELD: &str = "stand-in-ram";
/// Long enough that the stand-in's start counts for nothing in the load.
const HELD_SECONDS: Duration = Duration::from_secs(2);

/// The threads of this computer, as the bench needs them to count its load.
fn threads() -> u32 {
    u32::try_from(std::thread::available_parallelism().map_or(1, usize::from)).expect("few")
}

/// This process's resident size, from `/proc/self/status`, in bytes.
fn resident() -> u64 {
    let status = fs::read_to_string("/proc/self/status").expect("read this process's status");
    let kibibytes: u64 = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .expect("the process's resident size")
        .trim_end()
        .strip_suffix("kB")
        .expect("kilobytes")
        .trim()
        .parse()
        .expect("a number");
    kibibytes * 1024
}

/// The stand-in game of the tests' own: this program started with this test alone. It writes larp's
/// line that begins the world, holds [`HELD`] MiB and keeps one thread busy until it is killed, or,
/// with `SIXSTAR_STAND_IN_END` set to milliseconds, for that long, then it ends by itself. With
/// `SIXSTAR_STAND_IN_RAM` set to a file, it writes its resident size there before it takes the
/// memory.
#[test]
fn stand_in_game() {
    if std::env::var_os("SIXSTAR_STAND_IN").is_none() {
        return;
    }
    if let Some(path) = std::env::var_os("SIXSTAR_STAND_IN_RAM") {
        fs::write(&path, resident().to_string()).expect("write the stand-in's resident size");
    }
    let held: Vec<u8> = vec![1; HELD << 20];
    println!("{}", rate("2026-12-14T21:00:00.000000Z", "60.0", 600));
    let end = std::env::var("SIXSTAR_STAND_IN_END")
        .ok()
        .and_then(|ms| ms.parse::<u64>().ok())
        .map(|ms| Instant::now() + Duration::from_millis(ms));
    if end.is_some() {
        println!("{}", rate("2026-12-14T21:00:05.000000Z", "60.0", 600));
    }
    while end.is_none_or(|end| Instant::now() < end) {
        std::hint::black_box(&held);
        std::hint::spin_loop();
    }
}

/// This program as the stand-in game: copied where the sandbox sees it when the game runs in one.
fn stand_in(fixture: &Fixture, sandbox_off: bool) -> PathBuf {
    let exe = std::env::current_exe().expect("this program");
    if sandbox_off {
        return exe;
    }
    let inside = fixture.path("data/tools/stand-in/game");
    fs::create_dir_all(inside.parent().expect("a parent")).expect("make the folder");
    fs::copy(&exe, &inside).expect("copy the stand-in where the sandbox sees it");
    inside
}

/// Makes umu the stand-in game, which ends by itself after `end` milliseconds in the world when
/// given. Before it takes [`HELD`] MiB the stand-in writes its resident size to [`BEFORE_HELD`].
fn game_of_the_test(fixture: &Fixture, sandbox_off: bool, end: Option<u64>) {
    let program = stand_in(fixture, sandbox_off);
    let end = end.map_or(String::new(), |end| format!(" SIXSTAR_STAND_IN_END={end}"));
    fixture.umu(&format!(
        "SIXSTAR_STAND_IN=1{end} SIXSTAR_STAND_IN_RAM={BEFORE_HELD} exec '{}' bench::stand_in_game --exact --nocapture",
        program.display()
    ));
}

/// `/proc` counts processor time in this many ticks per second on every Linux: the kernel's
/// `USER_HZ`.
const USER_HZ: u64 = 100;

/// The Linux kernel's own count of one process's processor time: `utime`, `stime`, `cutime` and
/// `cstime` of `/proc/<pid>/stat`, in ticks of 1/[`USER_HZ`] second.
fn kernel_ticks(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(')')?;
    fields
        .split_whitespace()
        .skip(11)
        .take(4)
        .map(|field| field.parse::<u64>().ok())
        .sum()
}

/// The host process number of the stand-in game `fixture` started: the process whose command line
/// runs `bench::stand_in_game` and whose home lies in the fixture.
fn stand_in_pid(fixture: &Fixture) -> u32 {
    let deadline = Instant::now() + Duration::from_mins(1);
    loop {
        for entry in fs::read_dir("/proc").expect("list the processes") {
            let entry = entry.expect("a process entry");
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(cmdline) = fs::read(entry.path().join("cmdline")) else {
                continue;
            };
            if !cmdline
                .split(|byte| *byte == 0)
                .any(|argument| argument == b"bench::stand_in_game")
            {
                continue;
            }
            let Ok(environ) = fs::read(entry.path().join("environ")) else {
                continue;
            };
            let in_fixture = environ.split(|byte| *byte == 0).any(|entry| {
                entry.strip_prefix(b"HOME=").is_some_and(|home| {
                    Path::new(OsStr::from_bytes(home)).starts_with(&fixture.root)
                })
            });
            if in_fixture {
                return pid;
            }
        }
        assert!(Instant::now() < deadline, "the stand-in game did not start");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One look the bench took: the kernel's count of the stand-in's processor time, read just before
/// the moment recorded, in ticks of 1/[`USER_HZ`] second.
struct Look {
    at: Instant,
    ticks: Option<u64>,
}

/// The bench's figures for a stand-in game that holds 64 MiB and keeps one thread busy: the RAM
/// within a tenth of the stand-in's own resident size before it took the 64 MiB plus those 64 MiB,
/// and the processor load equal to what the kernel itself counted for the stand-in over the same
/// window, in the sandbox and without it. The person's settings file stays as it was.
#[test]
fn ram_and_processor_load_are_measured_over_the_world() {
    let threads = threads();
    for sandbox_off in [false, true] {
        let fixture = Fixture::new();
        let mut settings = Settings::default();
        settings.sound = false;
        settings.sandbox_off = sandbox_off;
        fixture.write_settings(&settings);
        let settings_file = fixture.path("home/.config/sixstar/settings.json");
        let before = fs::read(&settings_file).expect("read the settings");
        game_of_the_test(&fixture, sandbox_off, None);
        let start = fixture.plan(&settings, None, &[]).expect("a start");
        let game = launch::start(&start, &fixture.desktop(), |_| {}).expect("the start");
        let pid = stand_in_pid(&fixture);
        let mut looks = Vec::new();
        let mut first = None;
        let benched = launch::bench(
            game,
            timing(Some(HELD_SECONDS), LIMIT),
            Some(threads),
            |told| match told {
                Told::Status(_) => {
                    // Read the count before the time, so a pause during the read moves both.
                    let ticks = kernel_ticks(pid);
                    looks.push(Look {
                        at: Instant::now(),
                        ticks,
                    });
                }
                Told::World(_) => {
                    first = Some(looks.len().checked_sub(1).expect("a look before the world"));
                }
                Told::NotStopped(error) => panic!("the bench could not stop the game: {error}"),
            },
        );
        assert_eq!(
            (benched.cut, benched.outcome.ending.verdict),
            (Some(Cut::Measured), Verdict::Stopped),
            "sandbox off: {sandbox_off}"
        );
        let Usage {
            ram,
            processor_load,
        } = benched.usage;
        let ram = ram.expect("the memory was measured");
        let before_held: u64 = fs::read_to_string(fixture.path("data/game").join(BEFORE_HELD))
            .expect("the stand-in's resident size")
            .trim()
            .parse()
            .expect("a number of bytes");
        let expected = (before_held + ((HELD as u64) << 20)) >> 20;
        assert!(
            ((ram as f64) - (expected as f64)).abs() <= (expected as f64) / 10.0,
            "{ram} MiB against {expected} MiB, sandbox off: {sandbox_off}"
        );
        let load = processor_load.expect("the load was measured");
        let first = first.expect("the first look in the world");
        let start = looks[first].at;
        // The bench's last in-world look is the first one at or past the hold; a look after the
        // stop finds the stand-in ended or its count frozen, so step back over those.
        let mut last = looks
            .iter()
            .enumerate()
            .skip(first + 1)
            .find(|(_, look)| look.at.duration_since(start) >= HELD_SECONDS)
            .map_or(looks.len() - 1, |(index, _)| index);
        while last > first + 1
            && (looks[last].ticks.is_none() || looks[last].ticks == looks[last - 1].ticks)
        {
            last -= 1;
        }
        let first_ticks = looks[first]
            .ticks
            .expect("the kernel's count of the stand-in");
        let last_ticks = looks[last]
            .ticks
            .expect("the kernel's count of the stand-in");
        let seconds = looks[last]
            .at
            .saturating_duration_since(start)
            .as_secs_f64();
        let counted = 100.0 * ((last_ticks - first_ticks) as f64 / USER_HZ as f64)
            / seconds
            / f64::from(threads);
        // The kernel counts in ticks of 1/USER_HZ: a count read at either window edge can be a
        // tick off, and the bench reads its own count a moment after the test's look, so allow 6
        // ticks of processor time over the span. A wrong figure (the wrong processes, or the
        // whole processor in place of one thread) misses by many times this.
        let allowance = 100.0 * (6.0 / USER_HZ as f64) / seconds / f64::from(threads);
        assert!(
            (load - counted).abs() <= allowance,
            "{load} % against the kernel's {counted} % over {seconds:.3} s, sandbox off: {sandbox_off}"
        );
        assert_eq!(
            fs::read(&settings_file).expect("read the settings again"),
            before,
            "sandbox off: {sandbox_off}"
        );
    }
}

/// A game that ends in the world before its seconds gives the figures it measured, a process gone
/// between two looks ends nothing, and each line says what was not measured.
#[test]
fn a_game_that_ends_in_the_world_gives_what_it_measured_or_says_so() {
    let fixture = Fixture::new();
    let mut settings = Settings::default();
    settings.sound = false;
    settings.sandbox_off = true;
    game_of_the_test(&fixture, true, Some(600));
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    let game = launch::start(&start, &fixture.desktop(), |_| {}).expect("the start");
    let benched = launch::bench(
        game,
        timing(Some(HELD_SECONDS), LIMIT),
        Some(threads()),
        |_| {},
    );
    assert_eq!(
        (benched.cut, benched.outcome.ending.verdict),
        (None, Verdict::Ended)
    );
    assert!(benched.world_after.is_some());
    assert!(benched.summary.expect("a frame rate in the world").seconds > 0.0);
    let usage = benched.usage.to_string();
    assert!(usage.starts_with("ram: "), "{usage}");
    assert!(usage.contains("processor load: "), "{usage}");
    assert_eq!(
        Usage {
            ram: None,
            processor_load: None
        }
        .to_string(),
        "ram: not measured\nprocessor load: not measured\n"
    );
    assert_eq!(
        Usage {
            ram: Some(6280),
            processor_load: Some(37.46)
        }
        .to_string(),
        "ram: 6280 MiB at most\nprocessor load: 37.5% of the whole processor\n"
    );
}

/// The bench's card budget reaches larp as a person's change does, beside the preset's own settings;
/// a start without it names none.
#[test]
fn the_card_budget_reaches_larp_beside_the_preset() {
    let fixture = Fixture::new();
    let budget = Setting::new("--card-budget", "13500").expect("on the table");
    let start = fixture
        .plan(&Settings::default(), None, &[budget])
        .expect("a start");
    assert!(
        start
            .larp_arguments
            .windows(2)
            .any(|pair| pair[0] == "--card-budget" && pair[1] == "13500"),
        "{:?}",
        start.larp_arguments
    );
    assert!(start.batch_text.contains("\"--card-budget\" \"13500\""));
    let without = fixture.silent();
    assert!(!without.batch_text.contains("--card-budget"));
}
