//! A Windows program that stands in for the launcher asked about the graphics cards, and for
//! larp's `nv-profile`. The file `stand-in.txt` beside it says what it does: its first line is the
//! order, the rest is printed first. `print` ends with 0, `exit <n>` with `n`, `abort` aborts,
//! `hang` writes its process id into `pid.txt` beside it and waits until it is ended, `helper`
//! starts itself again to wait forever with the output, writes that one's id into `pid.txt`, and
//! ends with 0, `record` adds a line with its arguments to `calls.txt` in the folder above its own,
//! and ends with 0. Built for the host by the tests that start it; no target of this crate.

use std::io::Write;
use std::time::Duration;

fn main() {
    let exe = std::env::current_exe().expect("the program's own file");
    let folder = exe.parent().expect("the program's folder").to_owned();
    if std::env::args().any(|argument| argument == "--helper") {
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    let text = std::fs::read_to_string(folder.join("stand-in.txt")).unwrap_or_default();
    let (order, rest) = text.split_once('\n').unwrap_or((text.as_str(), ""));
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(rest.as_bytes());
    let _ = out.flush();
    drop(out);
    let mut words = order.split_whitespace();
    match words.next().unwrap_or("print") {
        "exit" => {
            let code = words.next().and_then(|code| code.parse().ok()).unwrap_or(1);
            std::process::exit(code);
        }
        "abort" => std::process::abort(),
        "hang" => {
            let _ = std::fs::write(folder.join("pid.txt"), std::process::id().to_string());
            loop {
                std::thread::sleep(Duration::from_secs(60));
            }
        }
        "record" => {
            let calls = folder.with_file_name("calls.txt");
            let arguments: Vec<String> = std::env::args().skip(1).collect();
            let mut calls = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(calls)
                .expect("open the calls");
            writeln!(calls, "{}", arguments.join(" ")).expect("write the call down");
        }
        "helper" => {
            if let Ok(helper) = std::process::Command::new(&exe).arg("--helper").spawn() {
                let _ = std::fs::write(folder.join("pid.txt"), helper.id().to_string());
            }
        }
        _ => {}
    }
}
