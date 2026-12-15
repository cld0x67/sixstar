#![forbid(unsafe_code)]

mod draft;
mod remote;
mod report;

#[cfg(test)]
#[path = "../../../tests/unit/sixstar_list/mod.rs"]
mod tests;

pub(crate) use draft::{Options, run};
#[cfg(test)]
pub(crate) use draft::{handover_file, run_with};

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

/// Builds the signed list from one hand-written draft.
#[derive(Parser)]
#[command(name = "sixstar-list", version)]
struct Cli {
    /// The hand-written list draft: no serial, and files without size or SHA-256
    draft: PathBuf,
    /// Folder to write sixstar.json (and the handover list) into
    #[arg(long, default_value = ".")]
    out: PathBuf,
    /// The list before, for the raised serial and the change report
    #[arg(long)]
    before: Option<PathBuf>,
    /// The minisign secret key file named in the printed command; never opened
    #[arg(long, default_value = "sixstar.key")]
    key: PathBuf,
    /// Public key that signs the new list; names the handover file when next_key is set
    #[arg(long)]
    signing_key: Option<String>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let options = Options {
        draft: cli.draft,
        out: cli.out,
        before: cli.before,
        key: cli.key,
        signing_key: cli.signing_key,
    };
    match run(&options) {
        Ok(report) => match io::stdout().write_all(report.as_bytes()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        },
        Err(failure) => {
            eprintln!("error: {failure}");
            ExitCode::FAILURE
        }
    }
}
