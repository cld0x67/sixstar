use std::fs;
use std::path::Path;
use std::process::Command;

const PROGRAM: &str = env!("CARGO_BIN_EXE_sixstar");

/// Exit code, stdout and stderr of the program, started outside any desktop session.
fn run(args: &[&str], environment: &[(&str, &str)]) -> (Option<i32>, String, String) {
    let output = Command::new(PROGRAM)
        .args(args)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("DISPLAY")
        .env("RUST_BACKTRACE", "1")
        .envs(environment.iter().copied())
        .output()
        .expect("start the program");
    (
        output.status.code(),
        String::from_utf8(output.stdout).expect("UTF-8 on stdout"),
        String::from_utf8(output.stderr).expect("UTF-8 on stderr"),
    )
}

#[test]
fn missing_desktop_session_is_named_in_one_sentence() {
    let sentence = "error: no desktop session found: start sixstar from a Wayland or X11 desktop\n";
    let expected = (Some(1), String::new(), sentence.to_owned());
    assert_eq!(run(&[], &[]), expected, "variables unset");

    let empty = [
        ("WAYLAND_DISPLAY", ""),
        ("WAYLAND_SOCKET", ""),
        ("DISPLAY", ""),
    ];
    assert_eq!(run(&[], &empty), expected, "variables empty");
}

#[test]
fn unreachable_desktop_session_is_not_called_missing() {
    for variable in ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"] {
        let (code, stdout, stderr) = run(&[], &[(variable, "sixstar-test-no-such-display")]);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{variable}");
        assert!(
            stderr.starts_with("error: the window failed: "),
            "{variable}: {stderr}"
        );
    }
}

#[test]
fn version_goes_to_stdout() {
    let version = format!("sixstar {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(run(&["--version"], &[]), (Some(0), version, String::new()));
}

#[test]
fn help_goes_to_stdout() {
    let help = "\
Sets up larp and starts the game, in one window

Usage: sixstar [OPTIONS]

Options:
      --play     Start the game without a window, for Lutris and Steam
  -h, --help     Print help
  -V, --version  Print version
";
    assert_eq!(
        run(&["--help"], &[]),
        (Some(0), help.to_owned(), String::new())
    );
}

#[test]
fn unknown_option_gets_the_usage_on_stderr() {
    let usage = "\
error: unexpected argument '--no-such-option' found

Usage: sixstar [OPTIONS]

For more information, try '--help'.
";
    assert_eq!(
        run(&["--no-such-option"], &[]),
        (Some(2), String::new(), usage.to_owned())
    );
}

/// The bench's switches exist on the hidden bench command alone, and it needs a route.
#[test]
fn bench_switches_reach_no_other_start() {
    for (args, usage) in [
        (["--play", "--sandbox-off"].as_slice(), "sixstar --play"),
        (
            ["print-start", "--sandbox-off"].as_slice(),
            "sixstar print-start",
        ),
        (
            ["print-start", "--route", "route.txt"].as_slice(),
            "sixstar print-start",
        ),
    ] {
        let flag = args[1];
        let refused = format!(
            "error: unexpected argument '{flag}' found\n\nUsage: {usage}\n\nFor more information, \
             try '--help'.\n"
        );
        assert_eq!(
            run(args, &[]),
            (Some(2), String::new(), refused),
            "{args:?}"
        );
    }
    let no_route = "\
error: the following required arguments were not provided:
  --route <FILE>

Usage: sixstar bench --route <FILE>

For more information, try '--help'.
";
    assert_eq!(
        run(&["bench"], &[]),
        (Some(2), String::new(), no_route.to_owned())
    );
}

#[test]
fn program_holds_every_font_file() {
    let program = fs::read(PROGRAM).expect("read the program");
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/fonts");
    for name in [
        "oswald/Oswald-Variable.ttf",
        "barlow/Barlow-Regular.ttf",
        "barlow/Barlow-Medium.ttf",
        "barlow/Barlow-SemiBold.ttf",
        "dejavu/DejaVuSansMono.ttf",
    ] {
        let font = fs::read(fonts.join(name)).expect("read the font");
        assert!(
            program.windows(font.len()).any(|bytes| bytes == font),
            "{name} is not inside"
        );
    }
}
