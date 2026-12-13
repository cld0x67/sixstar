#![forbid(unsafe_code)]

mod tester;

use std::io::{self, Write};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use sixstar::engine::hardware;
use sixstar::ui;

#[derive(Parser)]
#[command(version, about, disable_help_subcommand = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Print the graphics cards and what stops the game from starting
    #[command(hide = true)]
    Check,
    /// Ask the graphics drivers for this program
    #[command(name = hardware::ASK, hide = true)]
    Ask,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        None => match ui::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::FAILURE
            }
        },
        Some(Command::Check) => print(&tester::report()),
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
