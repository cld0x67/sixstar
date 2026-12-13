//! A Windows program that stands in for larp: it writes where it was started from, with which
//! arguments and in which folder, into the file its first argument names. Built for
//! `x86_64-pc-windows-gnu` by the tests that start it; no target of this crate.

fn main() {
    let mut arguments = std::env::args().skip(1);
    let Some(answer) = arguments.next() else {
        std::process::exit(2);
    };
    let text = format!(
        "exe {}\nfolder {}\narguments {}\n",
        std::env::current_exe().map_or_else(|error| error.to_string(), |exe| exe.display().to_string()),
        std::env::current_dir().map_or_else(|error| error.to_string(), |dir| dir.display().to_string()),
        arguments.collect::<Vec<_>>().join("|"),
    );
    if std::fs::write(answer, text).is_err() {
        std::process::exit(3);
    }
}
