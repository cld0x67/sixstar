//! A person's computer with a desktop sound system of its own, in namespaces where nothing of the
//! real one exists: no sound device, no session, no network.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use command_fds::{CommandFdExt, FdMapping};
use rustix::process::{Pid, Signal, getpid, kill_process};
use sixstar::engine::audio::{Audio, Inside, Settings};

use crate::recording::Recording;

/// Set in the computer, to the name of the test.
const ENTERED: &str = "SIXSTAR_TEST_COMPUTER";
const GAME: &str = "SIXSTAR_TEST_GAME";
const FAKE: &str = "SIXSTAR_TEST_FAKE";
const SILENT: &str = "SIXSTAR_TEST_SILENT";

/// Everything the desktop, the launcher and the game share.
const SHARED: &str = "/tmp/shared";

/// Runs `body` in a computer of its own. `name` is the name of the calling test.
pub(crate) fn on_a_computer(name: &str, body: fn()) {
    if env::var_os(ENTERED).is_some_and(|entered| entered == name) {
        let reach = real_session_in_reach();
        assert!(
            reach.is_empty(),
            "a real session could be in reach: {reach:?}"
        );
        return body();
    }
    let output = computer(name, &[]).output().expect("start bubblewrap");
    eprint!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{name} failed in its computer");
}

/// The call that enters a computer and runs the test `name` there.
pub(crate) fn computer(name: &str, more: &[&str]) -> Command {
    let program = env::current_exe().expect("the test knows its own file");
    let mut command = bubblewrap(&["--tmpfs", "/tmp", "--dir", SHARED, "--dir", "/tmp/home"]);
    if let Some(home) = env::var_os("HOME") {
        command.arg("--tmpfs").arg(home);
    }
    command
        .arg("--ro-bind")
        .args([&program, &program])
        .args(["--setenv", "HOME", "/tmp/home", "--setenv", ENTERED, name])
        .args(more)
        .arg("--")
        .arg(program)
        .args(["--exact", name, "--include-ignored", "--nocapture"]);
    command
}

/// The same programs and files as here, and nothing that runs or plays.
fn bubblewrap(folders: &[&str]) -> Command {
    let mut command = Command::new("bwrap");
    command
        .args(["--unshare-all", "--die-with-parent", "--new-session"])
        .args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"])
        .args(["--tmpfs", "/run", "--perms", "0700", "--dir"])
        .arg(runtime_folder())
        .args(folders)
        .args([
            "--clearenv",
            "--setenv",
            "PATH",
            "/usr/local/bin:/usr/bin:/bin",
        ])
        .args(["--setenv", "LANG", "C.UTF-8", "--setenv", "XDG_RUNTIME_DIR"])
        .arg(runtime_folder())
        .stdin(Stdio::null());
    command
}

pub(crate) fn runtime_folder() -> PathBuf {
    let user = rustix::process::getuid().as_raw();
    PathBuf::from(format!("/run/user/{user}"))
}

/// What a program here could play to before anything was started here.
pub(crate) fn real_session_in_reach() -> Vec<String> {
    let mut reach = Vec::new();
    let mut folders = vec![PathBuf::from("/run")];
    while let Some(folder) = folders.pop() {
        // One that is closed to the person is no part of a computer that was made for a test.
        let Ok(entries) = folder.read_dir() else {
            reach.push(folder.display().to_string());
            continue;
        };
        for entry in entries {
            let entry = entry.expect("list a folder");
            if entry.file_type().expect("the kind of a file").is_dir() {
                folders.push(entry.path());
            } else {
                reach.push(entry.path().display().to_string());
            }
        }
    }
    if Path::new("/dev/snd").exists() {
        reach.push("/dev/snd".to_owned());
    }
    // Sockets without a file belong to the network namespace, as the network itself does.
    let sockets = fs::read_to_string("/proc/net/unix").expect("list the sockets");
    reach.extend(sockets.lines().skip(1).map(str::to_owned));
    let devices = fs::read_to_string("/proc/net/dev").expect("list the network devices");
    reach.extend(
        devices
            .lines()
            .skip(2)
            .map(|device| device.trim().to_owned())
            .filter(|device| !device.starts_with("lo:")),
    );
    reach.extend(
        ["PULSE_SERVER", "PULSE_RUNTIME_PATH", "PIPEWIRE_REMOTE"]
            .into_iter()
            .filter(|name| env::var_os(name).is_some())
            .map(str::to_owned),
    );
    reach
}

/// The programs of a desktop's sound system. They end with the test, because the computer does.
const SERVERS: [&str; 3] = ["pipewire", "wireplumber", "pipewire-pulse"];

pub(crate) const OUTPUT: &str = "speakers";

/// Starts the desktop's sound system with one silent output, [`OUTPUT`].
pub(crate) fn start_desktop() -> Vec<Pid> {
    let servers = start_desktop_without_output();
    add_output(OUTPUT);
    servers
}

pub(crate) fn start_desktop_without_output() -> Vec<Pid> {
    // Otherwise a fallback output stands in for a missing one.
    let settings = Path::new("/tmp/home/.config/pipewire/pipewire-pulse.conf.d");
    fs::create_dir_all(settings).expect("make a folder");
    fs::write(
        settings.join("test.conf"),
        "context.properties = { pulse.cmd.always-sink = false }",
    )
    .expect("write a file");
    start_servers()
}

#[expect(clippy::zombie_processes, reason = "they end with the computer")]
pub(crate) fn start_servers() -> Vec<Pid> {
    let mut servers = Vec::new();
    for name in SERVERS {
        let log = fs::File::create(shared(&format!("{name}.log"))).expect("make a file");
        let server = Command::new(name)
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .expect("start a server");
        servers.push(Pid::from_child(&server));
        if name == "pipewire" {
            let socket = runtime_folder().join("pipewire-0");
            wait_until("PipeWire listens", || UnixStream::connect(&socket).is_ok());
        }
    }
    wait_until("the sound server answers", || run("pactl info").is_some());
    servers
}

/// Adds a silent output, makes it the default one, and returns the number to remove it by.
pub(crate) fn add_output(name: &str) -> String {
    let number = ask(&format!(
        "pactl load-module module-null-sink sink_name={name} rate=48000 channels=2"
    ));
    wait_until("the output can be the default one", || {
        run(&format!("pactl set-default-sink {name}")).is_some()
            && ask("pactl info").contains(&format!("Default Sink: {name}\n"))
    });
    number
}

pub(crate) fn shared(name: &str) -> PathBuf {
    Path::new(SHARED).join(name)
}

/// What a shell command prints, or `None` when it fails.
pub(crate) fn run(command: &str) -> Option<String> {
    let output = Command::new("sh")
        .args(["-c", command])
        .output()
        .expect("start a shell");
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub(crate) fn ask(command: &str) -> String {
    run(command).unwrap_or_else(|| panic!("{command} failed"))
}

/// Records what an output of the desktop plays.
#[expect(clippy::zombie_processes, reason = "it ends with the computer")]
pub(crate) fn listen_to(output: &str) -> Recording {
    let mut recorder = Command::new("parec")
        .args([
            "--raw",
            "--format=float32le",
            "--rate=48000",
            "--channels=2",
        ])
        // Otherwise it goes on to another output when that becomes the default one.
        .arg("--property=node.dont-move=true")
        .args(["--latency-msec=100", "--device"])
        .arg(format!("{output}.monitor"))
        .stdout(Stdio::piped())
        .spawn()
        .expect("start a recorder");
    Recording::start(recorder.stdout.take().expect("a pipe was asked for"))
}

/// The launcher, as a process of its own.
#[derive(Debug)]
pub(crate) struct Launcher {
    process: Child,
    orders: Option<ChildStdin>,
    words: BufReader<ChildStdout>,
}

impl Launcher {
    /// Starts `game`, a shell command, in the sandbox, and waits until it runs.
    pub(crate) fn ready(game: &str) -> Self {
        let mut launcher = Self::start(game, &[]);
        assert_eq!(launcher.word(), "ready");
        launcher
    }

    /// The same with the sound switched off.
    pub(crate) fn silent(game: &str) -> Self {
        let mut launcher = Self::start(game, &[(SILENT, "yes")]);
        assert_eq!(launcher.word(), "ready");
        launcher
    }

    /// Starts `game` where the shell command `script` takes the place of `program`.
    pub(crate) fn with_fake(game: &str, program: &str, script: &str) -> Self {
        let folder = format!("{SHARED}/{program} is {script}");
        fs::create_dir_all(&folder).expect("make a folder");
        let file = format!("{folder}/{program}");
        fs::write(&file, format!("#!/bin/sh\n{script}\n")).expect("write a file");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("allow to run");
        Self::start(game, &[(FAKE, &folder)])
    }

    fn start(game: &str, more: &[(&str, &str)]) -> Self {
        let mut process = Command::new(env::current_exe().expect("the test knows its own file"))
            .args(["--exact", "launcher", "--ignored", "--nocapture"])
            .env(GAME, game)
            .envs(more.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the launcher");
        Self {
            orders: process.stdin.take(),
            words: BufReader::new(process.stdout.take().expect("a pipe was asked for")),
            process,
        }
    }

    /// The next thing the launcher tells: `ready`, `over`, `stopped` or an error.
    pub(crate) fn word(&mut self) -> String {
        for line in self.words.by_ref().lines() {
            let line = line.expect("read from the launcher");
            // The test harness in there speaks too, on the same line.
            if let Some((_, word)) = line.split_once("launcher: ") {
                return word.to_owned();
            }
        }
        panic!("the launcher ended without a word");
    }

    /// Asks the launcher to end the game and its sound.
    pub(crate) fn stop(&mut self) {
        drop(self.orders.take());
    }

    pub(crate) fn kill(&mut self) {
        self.process.kill().expect("kill the launcher");
        self.process.wait().expect("wait for the launcher");
    }

    pub(crate) fn process(&self) -> Pid {
        Pid::from_child(&self.process)
    }
}

/// What [`Launcher`] runs: it starts the sound as the launcher does, then a sandbox as the launcher's
/// own one is.
pub(crate) fn be_the_launcher() {
    let game = env::var_os(GAME).expect("only the other tests start this one");
    let settings = Settings {
        sound: env::var_os(SILENT).is_none(),
    };
    let arguments = [OsString::from("-c"), game];
    let (mut audio, inside) = match Audio::start(settings, "/bin/sh".into(), arguments) {
        Ok(started) => started,
        Err(error) => return say(&format!("{error:?}")),
    };
    let mut sandbox = sandbox(inside).spawn().expect("start bubblewrap");
    match audio.wait() {
        Ok(()) => say("ready"),
        Err(error) => say(&format!("{error:?}")),
    }
    let (stop, stopped) = mpsc::channel::<()>();
    thread::spawn(move || {
        // The end of the orders is the order to stop, and the end of this thread tells it.
        io::copy(&mut io::stdin(), &mut io::sink()).expect("read the orders");
        drop(stop);
    });
    let mut over = false;
    while stopped.recv_timeout(Duration::from_millis(100)) == Err(mpsc::RecvTimeoutError::Timeout) {
        if !over && sandbox.try_wait().expect("ask for bubblewrap").is_some() {
            over = true;
            say("over");
        }
    }
    drop(audio);
    if !over {
        sandbox.kill().expect("end bubblewrap");
    }
    sandbox.wait().expect("wait for bubblewrap");
    say("stopped");
}

fn say(word: &str) {
    // A test that has seen enough no longer listens.
    drop(writeln!(io::stdout(), "launcher: {word}"));
}

fn sandbox(inside: Inside) -> Command {
    let mut command = bubblewrap(&["--tmpfs", "/tmp", "--bind", SHARED, SHARED]);
    command.args(["--setenv", "HOME", SHARED]);
    if let Some(folder) = env::var_os(FAKE) {
        // The first folder in which programs are looked for.
        command.arg("--ro-bind").arg(folder).arg("/usr/local/bin");
    }
    command
        .arg("--")
        .arg(&inside.program)
        .args(&inside.arguments);
    let output = fs::File::create(shared("output")).expect("make a file");
    command
        .stderr(output.try_clone().expect("copy a descriptor"))
        .stdout(output);
    let files = inside
        .descriptors
        .into_iter()
        .map(|(child_fd, parent_fd)| FdMapping {
            parent_fd,
            child_fd,
        })
        .collect();
    command.fd_mappings(files).expect("no number twice");
    command
}

/// What the game printed.
pub(crate) fn output() -> String {
    String::from_utf8_lossy(&fs::read(shared("output")).expect("read a file")).into_owned()
}

/// The processes in this computer that run a program of one of these names.
pub(crate) fn processes(names: &[&str]) -> Vec<Pid> {
    all_processes()
        .into_iter()
        .filter(|process| {
            // One that ended has no file any more.
            let folder = PathBuf::from(format!("/proc/{process}"));
            let name = fs::read_to_string(folder.join("comm")).unwrap_or_default();
            names.contains(&name.trim_end()) && folder.join("exe").read_link().is_ok()
        })
        .collect()
}

fn all_processes() -> Vec<Pid> {
    Path::new("/proc")
        .read_dir()
        .expect("list the processes")
        .filter_map(|entry| {
            let name = entry.expect("list the processes").file_name();
            Pid::from_raw(name.to_str()?.parse().ok()?)
        })
        .collect()
}

/// Stops every process in this computer but the test for that long.
pub(crate) fn sleep_all(time: Duration) {
    // Number 1 is bubblewrap, which does nothing.
    let others: Vec<Pid> = all_processes()
        .into_iter()
        .filter(|&process| process != getpid() && process != Pid::INIT)
        .collect();
    sleep_these(&others, time);
}

pub(crate) fn sleep_these(processes: &[Pid], time: Duration) {
    for signal in [Signal::STOP, Signal::CONT] {
        for &process in processes {
            kill_process(process, signal).expect("the process runs");
        }
        if signal == Signal::STOP {
            thread::sleep(time);
        }
    }
}

/// Long enough for a busy machine, short enough to fail instead of hanging.
pub(crate) fn wait_until(what: &str, done: impl FnMut() -> bool) {
    assert!(
        happens_within(Duration::from_secs(60), done),
        "never: {what}"
    );
}

pub(crate) fn happens_within(time: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + time;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
}
