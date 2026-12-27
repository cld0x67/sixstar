use std::fs;
use std::path::Path;
use std::process::Command;

#[cfg(target_os = "linux")]
#[path = "support/flatpak.rs"]
mod flatpak;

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

// A desktop session is what Linux names through those variables; on Windows and macOS the window
// opens without them.
#[cfg(target_os = "linux")]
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

// Those variables name a Linux desktop session; on Windows and macOS the window opens without
// them.
#[cfg(target_os = "linux")]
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

/// The program's own file name, as clap prints it in usage lines.
fn program_name() -> String {
    Path::new(env!("CARGO_BIN_EXE_sixstar"))
        .file_name()
        .expect("the program's file name")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn help_goes_to_stdout() {
    #[cfg(any(target_os = "linux", windows))]
    let help = format!(
        "\
Sets up larp and starts the game, in one window

Usage: {program} [OPTIONS]

Options:
      --play     Start the game without a window, for Lutris and Steam
  -h, --help     Print help
  -V, --version  Print version
",
        program = program_name()
    );
    #[cfg(not(any(target_os = "linux", windows)))]
    let help = format!(
        "\
Sets up larp and starts the game, in one window

Usage: {program}

Options:
  -h, --help     Print help
  -V, --version  Print version
",
        program = program_name()
    );
    assert_eq!(run(&["--help"], &[]), (Some(0), help, String::new()));
}

#[test]
fn unknown_option_gets_the_usage_on_stderr() {
    #[cfg(any(target_os = "linux", windows))]
    let usage_line = format!("Usage: {} [OPTIONS]", program_name());
    #[cfg(not(any(target_os = "linux", windows)))]
    let usage_line = format!("Usage: {}", program_name());
    let refused = format!(
        "\
error: unexpected argument '--no-such-option' found

{usage_line}

For more information, try '--help'.
"
    );
    assert_eq!(
        run(&["--no-such-option"], &[]),
        (Some(2), String::new(), refused)
    );
}

/// The bench's switches exist on the hidden bench command alone, and it needs a route.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn bench_switches_reach_no_other_start() {
    let program = program_name();
    for (args, usage) in [
        (
            ["--play", "--sandbox-off"].as_slice(),
            format!("{program} --play"),
        ),
        (
            ["print-start", "--sandbox-off"].as_slice(),
            format!("{program} print-start"),
        ),
        (
            ["print-start", "--route", "route.txt"].as_slice(),
            format!("{program} print-start"),
        ),
        (
            ["--play", "--card-budget", "13500"].as_slice(),
            format!("{program} --play"),
        ),
        (
            ["print-start", "--card-budget", "13500"].as_slice(),
            format!("{program} print-start"),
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
    // The bench exists on Linux alone, the one system whose start it drives.
    #[cfg(target_os = "linux")]
    {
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
}

/// The hidden `check` exists on every system; `print-start` and `--play` exist only where the
/// game can start, and macOS refuses them as an unknown command and option.
#[test]
fn check_exists_everywhere_and_print_start_only_where_the_game_starts() {
    let (code, stdout, stderr) = run(&["check"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(
        stdout.starts_with(&format!("sixstar {}", env!("CARGO_PKG_VERSION"))),
        "{stdout}"
    );

    #[cfg(any(target_os = "linux", windows))]
    {
        let root =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{}", std::process::id()));
        fs::create_dir_all(&root).expect("create the scratch folder");
        let mut environment = Vec::new();
        #[cfg(target_os = "linux")]
        environment.extend([
            ("XDG_CONFIG_HOME", root.join("config")),
            ("XDG_DATA_HOME", root.join("data")),
        ]);
        #[cfg(target_os = "windows")]
        environment.extend([
            ("APPDATA", root.join("AppData/Roaming")),
            ("LOCALAPPDATA", root.join("AppData/Local")),
            ("USERPROFILE", root.join("Users/zebra")),
        ]);
        let environment: Vec<(&str, &str)> = environment
            .iter()
            .map(|(name, value)| (*name, value.to_str().expect("a text path")))
            .collect();

        let (code, stdout, stderr) = run(&["print-start"], &environment);
        assert!([Some(0), Some(2)].contains(&code), "{stdout}{stderr}");
        assert!(!stderr.contains("unrecognized subcommand"), "{stderr}");
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    for (args, said) in [
        (["--play"], "unexpected argument '--play' found"),
        (["print-start"], "unrecognized subcommand 'print-start'"),
    ] {
        let (code, stdout, stderr) = run(&args, &[]);
        assert_eq!((code, stdout.as_str()), (Some(2), ""), "{args:?}: {stderr}");
        assert!(stderr.contains(said), "{args:?}: {stderr}");
    }
}

/// The check knows a Flatpak sandbox by its file alone: variables that name one change nothing it
/// prints. Free space moves while other tests write, so its line is left out of the comparison.
#[cfg(target_os = "linux")]
#[test]
fn check_takes_no_variable_for_a_flatpak_sandbox() {
    let printed = |environment: &[(&str, &str)]| {
        let (code, stdout, stderr) = run(&["check"], environment);
        let lines: Vec<String> = stdout
            .lines()
            .filter(|line| !line.contains("of free space"))
            .map(ToOwned::to_owned)
            .collect();
        (code, lines, stderr)
    };
    let plain = printed(&[]);
    assert_eq!(plain.0, Some(0), "{plain:?}");
    // Inside Flatpak the check names its own sandbox by its file, and names no variable still.
    if !flatpak::is_flatpak(Path::new("/")) {
        assert!(
            !plain.1.iter().any(|line| line.contains("Flatpak")),
            "{plain:?}"
        );
    }
    let named = printed(&[
        ("FLATPAK_ID", "com.valvesoftware.Steam"),
        ("container", "flatpak"),
    ]);
    assert_eq!(named, plain);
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

/// A Windows program built without a console still exits cleanly when `--play` is started with
/// redirected handles and no console of its own: a crash ends without an exit code.
#[cfg(windows)]
#[test]
fn play_with_redirected_handles_does_not_crash() {
    let root =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-play-{}", std::process::id()));
    fs::create_dir_all(&root).expect("create the scratch folder");
    let appdata = root.join("AppData/Roaming");
    let local = root.join("AppData/Local");
    let profile = root.join("Users/zebra");
    let output = Command::new(PROGRAM)
        .arg("--play")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .envs([
            ("APPDATA", appdata.as_os_str()),
            ("LOCALAPPDATA", local.as_os_str()),
            ("USERPROFILE", profile.as_os_str()),
        ])
        .output()
        .expect("start the program");
    let Some(code) = output.status.code() else {
        panic!("the program crashed: {output:?}");
    };
    assert!(
        code == 0 || code == 2,
        "exit code {code}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
