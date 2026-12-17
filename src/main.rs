#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
mod bench;
mod play;
#[cfg(any(target_os = "linux", windows))]
mod tester;

use std::io::{self, Write};
use std::process::ExitCode;
#[cfg(target_os = "linux")]
use std::sync::Arc;

use clap::{Parser, Subcommand};
#[cfg(any(target_os = "linux", windows))]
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
    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    Bench(bench::Options),
    /// Ask the graphics drivers for this program
    #[cfg(any(target_os = "linux", windows))]
    #[command(name = hardware::ASK, hide = true)]
    Ask,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        None if cli.play => play::play(),
        None => match run_window() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::FAILURE
            }
        },
        Some(Command::Check) => print(&check()),
        Some(Command::PrintStart) => play::print_start(),
        #[cfg(target_os = "linux")]
        Some(Command::Bench(options)) => bench::bench(options),
        #[cfg(any(target_os = "linux", windows))]
        Some(Command::Ask) => print(&hardware::answer()),
    }
}

/// The window, connected to the engine on Linux and alone on the systems whose connection comes
/// later.
#[cfg(target_os = "linux")]
fn run_window() -> Result<(), ui::Error> {
    ui::run(ui::Parts::this_computer(Arc::new(|line: &str| {
        eprintln!("{line}");
    })))
}

#[cfg(not(target_os = "linux"))]
fn run_window() -> Result<(), ui::Error> {
    ui::run()
}

/// What `sixstar check` prints: on Linux and Windows the cards and what stops the game; on macOS
/// the untested mark, as the start of the game there is not built yet.
#[cfg(any(target_os = "linux", windows))]
fn check() -> String {
    tester::report()
}

#[cfg(not(any(target_os = "linux", windows)))]
fn check() -> String {
    format!(
        "sixstar {}\nuntested on this system\n",
        env!("CARGO_PKG_VERSION")
    )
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
