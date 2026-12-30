#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

struct KilledOnDrop(Child);

impl Drop for KilledOnDrop {
    fn drop(&mut self) {
        if let Err(error) = self.0.kill().and_then(|()| self.0.wait()) {
            eprintln!("cannot end the program: {error}");
        }
    }
}

#[test]
#[ignore = "opens a window for a moment: needs a Wayland session"]
fn window_names_itself_to_the_compositor() {
    let mut program = KilledOnDrop(
        Command::new(env!("CARGO_BIN_EXE_sixstar"))
            .env("WAYLAND_DEBUG", "1")
            .env_remove("DISPLAY")
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the program"),
    );
    let trace = BufReader::new(program.0.stderr.take().expect("stderr is piped"));
    let (sender, lines) = mpsc::channel();
    thread::spawn(move || {
        trace
            .lines()
            .map_while(Result::ok)
            .try_for_each(|line| sender.send(line))
    });

    let mut missing = vec![
        r#".set_title("SixStar")"#,
        r#".set_app_id("io.github.uwuclxdy.sixstar")"#,
        ".set_min_size(760, 560)",
        // The first frame the compositor is asked to show.
        ".attach(",
    ];
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !missing.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(line) = lines.recv_timeout(left) else {
            panic!("never sent: {missing:?}\n{}", seen.join("\n"));
        };
        missing.retain(|request| !line.contains(request));
        seen.push(line);
    }
}

/// A second start hands its `XDG_ACTIVATION_TOKEN` to the desktop for the first window's own
/// surface and ends with 0 and the sentence.
#[test]
#[ignore = "starts two windows on a Wayland session"]
fn a_second_start_activates_the_window_with_its_token() {
    const TOKEN: &str = "sixstar-test-token";
    let mut first = KilledOnDrop(
        Command::new(env!("CARGO_BIN_EXE_sixstar"))
            .env("WAYLAND_DEBUG", "1")
            .env_remove("DISPLAY")
            .env_remove("XDG_ACTIVATION_TOKEN")
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the program"),
    );
    let trace = BufReader::new(first.0.stderr.take().expect("stderr is piped"));
    let (sender, lines) = mpsc::channel();
    thread::spawn(move || {
        trace
            .lines()
            .map_while(Result::ok)
            .try_for_each(|line| sender.send(line))
    });

    // The window is on the desktop once a surface is created and a buffer attached to it.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut created = None;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(line) = lines.recv_timeout(left) else {
            panic!("the window never showed");
        };
        if let Some(rest) = line.split("create_surface(new id ").nth(1) {
            created = Some(rest.trim_end_matches(')').to_owned());
        }
        if line.contains(".attach(") && created.is_some() {
            break;
        }
    }
    let surface = created.expect("a surface");

    let second = Command::new(env!("CARGO_BIN_EXE_sixstar"))
        .env("XDG_ACTIVATION_TOKEN", TOKEN)
        .output()
        .expect("start the second program");
    let errors = String::from_utf8_lossy(&second.stderr).into_owned();
    assert_eq!(second.status.code(), Some(0), "{errors}");
    assert!(errors.contains("SixStar is already open."), "{errors}");

    // The first window activates its own surface with the token.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(line) = lines.recv_timeout(left) else {
            panic!("the activation never arrived");
        };
        if line.contains(".activate(") {
            assert!(line.contains(&format!("\"{TOKEN}\"")), "{line}");
            assert!(line.contains(&surface), "{line}");
            break;
        }
    }
}
