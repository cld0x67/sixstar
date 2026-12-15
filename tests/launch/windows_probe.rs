//! A Windows program that stands in for `larp.exe`: it prints the arguments it got and larp's
//! variables, one to a line, as larp prints its own lines, and each line of the input script that
//! `LARP_INPUT_SCRIPT` names, then ends as the name of the game's exe asks: `sleep` in the name
//! waits until it is ended, `exit-<n>` ends with the code `n`, any other name ends with 0. Built
//! for `x86_64-pc-windows-gnu` by the tests that start it; no target of this crate.

use std::io::Write;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let mut variables: Vec<(String, String)> = std::env::vars()
        .filter(|(name, _)| name.starts_with("LARP_"))
        .collect();
    variables.sort();
    let mut out = std::io::stdout().lock();
    for argument in &arguments {
        let _ = writeln!(out, "argument {argument}");
    }
    for (name, value) in &variables {
        let _ = writeln!(out, "variable {name}={value}");
    }
    if let Some(script) = std::env::var_os("LARP_INPUT_SCRIPT") {
        match std::fs::read_to_string(&script) {
            Ok(text) => {
                for line in text.lines() {
                    let _ = writeln!(out, "script {line}");
                }
            }
            Err(error) => {
                let _ = writeln!(out, "script unreadable: {error}");
            }
        }
    }
    let _ = writeln!(out, "probe started");
    let _ = out.flush();
    drop(out);
    let game = arguments.get(1).map_or("", String::as_str);
    if game.contains("sleep") {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }
    let code = game
        .rsplit_once("exit-")
        .and_then(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(0);
    std::process::exit(code);
}
