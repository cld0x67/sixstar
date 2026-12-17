//! `sixstar bench`, hidden: starts the game as `--play` does, with larp following a route in place
//! of a person's hands, stops it a set time after it reached the world, and prints what larp
//! counted there and what the game's processes used, in numbers alone, for the README's chart and
//! preset sheet, with the computer it ran on. The person's settings stay as they are.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::Args;
use sixstar::engine::launch::{self, Benched, Cut, Isolation, Summary, Timing, Told, Usage};
use sixstar::engine::preset::Computer;
use sixstar::engine::watch::Status;

use crate::play::{self, Changes, say};

/// Far above a route of larp's idle scene, which is under 1 KB.
const ROUTE_LIMIT: u64 = 1 << 20;
const MIB: u64 = 1 << 20;

#[derive(Debug, Args)]
pub(crate) struct Options {
    /// larp's input script: one step a line, such as `20s press A`
    #[arg(long, value_name = "FILE")]
    route: PathBuf,
    /// The id of the preset to start with, in place of the one the settings name
    #[arg(long, value_name = "ID")]
    preset: Option<String>,
    /// larp's card budget in MiB for this run, in place of a smaller card's memory
    #[arg(long, value_name = "MIB")]
    card_budget: Option<String>,
    /// Stop the game this many seconds after it reached the world
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..))]
    seconds: Option<u64>,
    /// Stop a game that has not reached the world this many seconds after the start
    #[arg(
        long,
        value_name = "N",
        default_value_t = 1200,
        value_parser = clap::value_parser!(u64).range(1..)
    )]
    limit: u64,
    /// Start the game without the sandbox, for the comparison
    #[arg(long)]
    sandbox_off: bool,
}

pub(crate) fn bench(options: Options) -> ExitCode {
    play::finish(run(options))
}

fn run(options: Options) -> Result<u8, String> {
    let route = read_route(&options.route)?;
    let changes = Changes {
        preset: options.preset,
        card_budget: options.card_budget,
        sandbox_off: options.sandbox_off,
    };
    let mut planned = play::plan(true, Some(&changes))?;
    planned
        .start
        .follow(route)
        .map_err(|error| error.to_string())?;
    let sandbox = match planned.start.isolation {
        Isolation::Sandbox(_) => "on",
        Isolation::None => "off",
    };
    let threads = planned.computer.threads;
    let (game, signals) = play::start(&planned)?;
    let timing = Timing {
        seconds: options.seconds.map(Duration::from_secs),
        limit: Duration::from_secs(options.limit),
    };
    let mut said = Status::default();
    let Benched {
        outcome,
        world_after,
        cut,
        summary,
        usage,
    } = launch::bench(game, timing, threads, |told| match told {
        Told::Status(status) => {
            if let Some(line) = play::news(&said, status) {
                say(&line);
            }
            said = status.clone();
        }
        Told::World(after) => say(&format!(
            "the game reached the world after {} s",
            after.as_secs()
        )),
        Told::NotStopped(error) => say(&format!(
            "the game could not be stopped, and is asked again: {error}"
        )),
    });
    let preset = planned.preset.as_deref().unwrap_or("none");
    let budget = changes.card_budget.as_deref();
    let code = match cut {
        Some(Cut::Measured) => 0,
        Some(Cut::NeverInTheWorld) => {
            say(&format!(
                "the game had not reached the world {} s after the start and was stopped",
                options.limit
            ));
            write(&output(
                preset,
                sandbox,
                None,
                &usage,
                &planned.computer,
                budget,
            ))?;
            return Ok(1);
        }
        // The game ended, or a signal stopped it, before the bench did.
        None => {
            say(&play::ending(&outcome));
            let code = play::exit_code(&outcome.ending.verdict, signals.received());
            match options.seconds {
                Some(seconds) if code == 0 && world_after.is_some() => {
                    say(&format!(
                        "the game ended before its {seconds} s in the world"
                    ));
                    1
                }
                _ => code,
            }
        }
    };
    let (summary, code) = match summary {
        Some(summary) => (Some(summary), code),
        None => {
            say("larp wrote no frame rate in the world: there is nothing to sum up");
            (None, code.max(1))
        }
    };
    write(&output(
        preset,
        sandbox,
        summary.as_ref(),
        &usage,
        &planned.computer,
        budget,
    ))?;
    Ok(code)
}

/// What the command prints on stdout: the preset and sandbox, larp's summary when it wrote one,
/// what the game's processes used, the computer and the card budget given.
fn output(
    preset: &str,
    sandbox: &str,
    summary: Option<&Summary>,
    usage: &Usage,
    computer: &Computer,
    budget: Option<&str>,
) -> String {
    let summary = summary.map_or_default(ToString::to_string);
    let budget = budget.map_or_else(String::new, |budget| format!("card budget: {budget} MiB\n"));
    format!(
        "preset: {preset}\nsandbox: {sandbox}\n{summary}{usage}{}{budget}",
        machine(computer)
    )
}

fn write(text: &str) -> Result<(), String> {
    io::stdout()
        .write_all(text.as_bytes())
        .map_err(|error| format!("the summary could not be written: {error}"))
}

/// The computer the run was made on: its card and video memory, its memory and its threads, each
/// unknown where the check could not read it.
fn machine(computer: &Computer) -> String {
    let mib = |bytes: u64| bytes / MIB;
    let said =
        |value: Option<String>, what: &str| value.unwrap_or_else(|| format!("{what} unknown"));
    let card = match &computer.card {
        Some(card) => format!(
            "{}, {}",
            card.name,
            said(
                card.video_memory
                    .map(|bytes| format!("{} MiB of video memory", mib(bytes))),
                "video memory"
            )
        ),
        None => "no card".to_owned(),
    };
    format!(
        "machine: {card}, {}, {}\n",
        said(
            computer
                .ram
                .map(|bytes| format!("{} MiB of RAM", mib(bytes))),
            "RAM"
        ),
        said(
            computer.threads.map(|threads| format!("{threads} threads")),
            "threads"
        )
    )
}

/// The route as text, read whole.
fn read_route(path: &Path) -> Result<String, String> {
    let cannot = |why: &str| format!("the route {} cannot be used: {why}", path.display());
    let is_file = fs::metadata(path)
        .map_err(|error| cannot(&error.to_string()))?
        .is_file();
    if !is_file {
        return Err(cannot("it is no file"));
    }
    let mut text = String::new();
    File::open(path)
        .and_then(|file| file.take(ROUTE_LIMIT + 1).read_to_string(&mut text))
        .map_err(|error| match error.kind() {
            io::ErrorKind::InvalidData => cannot("it is no text"),
            _ => cannot(&error.to_string()),
        })?;
    if u64::try_from(text.len()).map_or(true, |length| length > ROUTE_LIMIT) {
        return Err(cannot("it is larger than 1 MiB"));
    }
    let steps = text
        .lines()
        .map(str::trim)
        .any(|line| !line.is_empty() && !line.starts_with('#'));
    if !steps {
        return Err(cannot("it holds no step"));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use sixstar::engine::launch::Usage;
    use sixstar::engine::preset::{Card, Computer};

    use super::{machine, output};

    /// Every value is named in MiB and threads, and each the check could not read says unknown.
    #[test]
    fn the_machine_line_names_the_card_memory_and_threads() {
        let full = Computer {
            card: Some(Card {
                name: "A card".to_owned(),
                maker: None,
                video_memory: Some(24_576 << 20),
            }),
            ram: Some(64 << 30),
            threads: Some(24),
            display: None,
        };
        assert_eq!(
            machine(&full),
            "machine: A card, 24576 MiB of video memory, 65536 MiB of RAM, 24 threads\n"
        );
        let bare = Computer::default();
        assert_eq!(
            machine(&bare),
            "machine: no card, RAM unknown, threads unknown\n"
        );
        let silent = Computer {
            card: Some(Card {
                name: "A card".to_owned(),
                maker: None,
                video_memory: None,
            }),
            ..Computer::default()
        };
        assert_eq!(
            machine(&silent),
            "machine: A card, video memory unknown, RAM unknown, threads unknown\n"
        );
    }

    /// With no frame-rate line in the world, the output still names what the run measured, the
    /// computer and the card budget.
    #[test]
    fn the_output_without_a_summary_still_names_the_usage_and_the_computer() {
        let usage = Usage {
            ram: Some(6280),
            processor_load: None,
        };
        assert_eq!(
            output(
                "low",
                "on",
                None,
                &usage,
                &Computer::default(),
                Some("13500")
            ),
            "preset: low\nsandbox: on\nram: 6280 MiB at most\nprocessor load: not measured\n\
             machine: no card, RAM unknown, threads unknown\ncard budget: 13500 MiB\n"
        );
    }
}
