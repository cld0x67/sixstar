#![forbid(unsafe_code)]

mod bench;
mod play;
mod tester;

use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use sixstar::engine::hardware;
use sixstar::ui;

#[derive(Parser)]
#[command(version, about, disable_help_subcommand = true)]
struct Cli {
    /// Start the game without a window, for Lutris and Steam
    #[arg(long)]
    play: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Print the graphics cards and what stops the game from starting
    #[command(hide = true)]
    Check,
    /// Print what larp would be started with, and start nothing
    #[command(hide = true)]
    PrintStart,
    /// Start the game with larp following a route, and sum up its frames in the world
    #[command(hide = true)]
    Bench(bench::Options),
    /// Ask the graphics drivers for this program
    #[command(name = hardware::ASK, hide = true)]
    Ask,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        None if cli.play => play::play(),
        None => match ui::run(ui::Parts::this_computer(Arc::new(|line: &str| {
            eprintln!("{line}");
        }))) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::FAILURE
            }
        },
        Some(Command::Check) => print(&tester::report()),
        Some(Command::PrintStart) => play::print_start(),
        Some(Command::Bench(options)) => bench::bench(options),
        Some(Command::Ask) => print(&hardware::answer()),
    }
}

/// Fails quietly when nobody reads the output any more.
fn print(text: &str) -> ExitCode {
    match io::stdout().write_all(text.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::Cli;

    #[test]
    fn command_line_has_no_conflicting_definitions() {
        Cli::command().debug_assert();
    }
}
