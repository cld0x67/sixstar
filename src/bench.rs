//! `sixstar bench`, hidden: starts the game as `--play` does, with larp following a route in place
//! of a person's hands, stops it a set time after it reached the world, and prints what larp
//! counted there, in numbers alone, for the README's chart and preset sheet. The person's settings
//! stay as they are.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::Args;
use sixstar::engine::launch::{self, Benched, Cut, Isolation, Timing, Told};
use sixstar::engine::watch::Status;

use crate::play::{self, Changes, say};

/// Far above a route of larp's idle scene, which is under 1 KB.
const ROUTE_LIMIT: u64 = 1 << 20;

#[derive(Debug, Args)]
pub(crate) struct Options {
    /// larp's input script: one step a line, such as `20s press A`
    #[arg(long, value_name = "FILE")]
    route: PathBuf,
    /// The id of the preset to start with, in place of the one the settings name
    #[arg(long, value_name = "ID")]
    preset: Option<String>,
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
    } = launch::bench(game, timing, |told| match told {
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
    let code = match cut {
        Some(Cut::Measured) => 0,
        Some(Cut::NeverInTheWorld) => {
            say(&format!(
                "the game had not reached the world {} s after the start and was stopped",
                options.limit
            ));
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
    let Some(summary) = summary else {
        say("larp wrote no frame rate in the world: there is nothing to sum up");
        return Ok(code.max(1));
    };
    let preset = planned.preset.as_deref().unwrap_or("none");
    io::stdout()
        .write_all(format!("preset: {preset}\nsandbox: {sandbox}\n{summary}").as_bytes())
        .map_err(|error| format!("the summary could not be written: {error}"))?;
    Ok(code)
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
