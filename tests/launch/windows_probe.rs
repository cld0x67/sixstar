//! A Windows program that stands in for `larp.exe` and for VIctory's first program: it prints the
//! arguments it got and both engines' variables, one to a line, as larp prints its own lines, and each line of the input script that
//! `LARP_INPUT_SCRIPT` names, then its process id, then ends as the name of the game's exe asks:
//! `child-` in the name first starts the probe again with that part of the name taken out, as
//! larp's restart starts a new `larp.exe`; `sleep` in the name waits until it is ended,
//! `exit-<n>` ends with the code `n`, any other name ends with 0. Started as the launcher that asks
//! the graphics drivers, it answers after 2 s that there is no card. Built for
//! `x86_64-pc-windows-gnu` or the host by the tests that start it; no target of this crate.

use std::io::Write;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().map(String::as_str) == Some("ask-graphics-drivers") {
        std::thread::sleep(std::time::Duration::from_secs(2));
        println!("sixstar-cards {{\"Adapters\":{{\"build\":22631,\"adapters\":[]}}}}");
        return;
    }
    let mut variables: Vec<(String, String)> = std::env::vars()
        .filter(|(name, _)| {
            let name = name.to_ascii_uppercase();
            ["LARP_", "BOGDY_", "VICTORY_"]
                .iter()
                .any(|family| name.starts_with(family))
        })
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
    let _ = writeln!(out, "probe pid {}", std::process::id());
    let _ = out.flush();
    drop(out);
    let game = arguments.get(1).map_or("", String::as_str);
    if game.contains("child-") {
        let mut again = arguments.clone();
        again[1] = game.replacen("child-", "", 1);
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).args(&again).spawn();
        }
        std::process::exit(0);
    }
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
