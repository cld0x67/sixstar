#![forbid(unsafe_code)]
// Without a console window of its own: a person starts SixStar from Explorer or its icon. A
// command line still reaches the shell that called it, through `attach_parent_console`, while the
// window joins no console, so Ctrl+C there leaves it running; a window that fails to open joins
// the console to report why. Redirected handles keep working as they are.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod bench;
#[cfg(any(target_os = "linux", windows))]
mod play;
#[cfg(any(target_os = "linux", windows))]
mod tester;

use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::hardware;
use sixstar::engine::state::{self, Folders};
use sixstar::ui;

#[derive(Parser)]
#[command(version, about, disable_help_subcommand = true)]
struct Cli {
    /// Start the game without a window, for Lutris and Steam
    #[cfg(any(target_os = "linux", windows))]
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
    #[cfg(any(target_os = "linux", windows))]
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
    #[cfg(windows)]
    {
        if joins_console(&std::env::args_os().collect::<Vec<_>>()) {
            sixstar::attach_parent_console();
        }
    }
    let cli = Cli::parse();
    match cli.command {
        #[cfg(any(target_os = "linux", windows))]
        None if cli.play => play::play(),
        None if already_open() => ExitCode::SUCCESS,
        None => match run_window() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                // The window joined no console; an error that keeps it from opening joins the
                // shell's now, to reach the person as it did before.
                #[cfg(windows)]
                sixstar::attach_parent_console();
                // A window started without a console has nowhere to print: the exit code tells.
                drop(writeln!(io::stderr(), "error: {error}"));
                ExitCode::FAILURE
            }
        },
        Some(Command::Check) => print(&check()),
        #[cfg(any(target_os = "linux", windows))]
        Some(Command::PrintStart) => play::print_start(),
        #[cfg(target_os = "linux")]
        Some(Command::Bench(options)) => bench::bench(options),
        #[cfg(any(target_os = "linux", windows))]
        Some(Command::Ask) => print(&hardware::answer()),
    }
}

/// Asks the window holding the claim on the settings folder to come to the front: `true` when it
/// answered `yes`, so this start ends before anything of a window is made.
fn already_open() -> bool {
    let open = Folders::from_environment().is_ok_and(|folders| state::ask(&folders.config));
    if open {
        drop(writeln!(io::stderr(), "{}", ui::ALREADY_OPEN));
    }
    open
}

/// Whether this start prints to the console that started it: the window, started without an
/// argument, joins no console, and every command line does.
#[cfg(any(windows, test))]
fn joins_console(arguments: &[std::ffi::OsString]) -> bool {
    arguments.len() > 1
}

/// The window, connected to the engine; engine text goes to the terminal, and a window started
/// without one keeps running when nothing can take it.
fn run_window() -> Result<(), ui::Error> {
    ui::run(|| {
        ui::Parts::this_computer(Arc::new(|line: &str| {
            drop(writeln!(io::stderr(), "{line}"));
        }))
    })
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

    use super::{Cli, joins_console};

    #[test]
    fn command_line_has_no_conflicting_definitions() {
        Cli::command().debug_assert();
    }

    #[test]
    fn only_a_command_line_joins_the_console() {
        let name = std::ffi::OsString::from("sixstar");
        assert!(!joins_console(std::slice::from_ref(&name)));
        assert!(joins_console(&[
            name,
            std::ffi::OsString::from("--version")
        ]));
        assert!(joins_console(&[
            std::ffi::OsString::from("sixstar"),
            std::ffi::OsString::from("--play"),
        ]));
    }
}
