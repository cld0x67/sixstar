//! A person's computer with a desktop sound system of its own, in namespaces where nothing of the
//! real one exists: no sound device, no session, no network.

use std::collections::VecDeque;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use command_fds::{CommandFdExt, FdMapping};
use rustix::process::{Pid, Signal, getpid, kill_process};
use sixstar::engine::audio::{Audio, Inside, Reach, Settings};

use crate::recording::Recording;

/// Set in the computer, to the name of the test.
const ENTERED: &str = "SIXSTAR_TEST_COMPUTER";
const GAME: &str = "SIXSTAR_TEST_GAME";
const FAKE: &str = "SIXSTAR_TEST_FAKE";
const SILENT: &str = "SIXSTAR_TEST_SILENT";
const HEARING: &str = "SIXSTAR_TEST_HEARING";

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

/// Starts the desktop's sound servers, each once the one before it listens.
pub(crate) fn start_servers() -> Vec<Pid> {
    // pipewire-pulse looks for this folder and then makes it, and ends when a program such as
    // `pactl` makes it in between.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(runtime_folder().join("pulse"))
        .expect("make a folder");
    let mut servers = Vec::new();
    for name in SERVERS {
        let log = fs::File::create(shared(&format!("{name}.log"))).expect("make a file");
        let server = Command::new(name)
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .expect("start a server");
        servers.push((name, server));
        let socket = match name {
            "pipewire" => "pipewire-0",
            "pipewire-pulse" => "pulse/native",
            _ => continue,
        };
        let socket = runtime_folder().join(socket);
        serve_until(&mut servers, &format!("{name} listens"), || {
            UnixStream::connect(&socket).is_ok()
        });
    }
    serve_until(&mut servers, "the sound server answers", || {
        run("pactl info").is_some()
    });
    servers
        .iter()
        .map(|(_, server)| Pid::from_child(server))
        .collect()
}

/// Waits until `done`, and fails at once when one of `servers` ended: that one never answers.
fn serve_until(servers: &mut [(&str, Child)], what: &str, mut done: impl FnMut() -> bool) {
    let mut ended = None;
    let happened = happens_within(Duration::from_secs(60), || {
        ended = servers.iter_mut().find_map(|(name, server)| {
            let status = server.try_wait().expect("ask for a server")?;
            Some((*name, status))
        });
        ended.is_some() || done()
    });
    let logs = || {
        SERVERS
            .map(|name| {
                let log = fs::read_to_string(shared(&format!("{name}.log"))).unwrap_or_default();
                format!("{name}:\n{log}")
            })
            .join("\n")
    };
    if let Some((name, status)) = ended {
        panic!(
            "never: {what}, because {name} ended with {status}\n{}",
            logs()
        );
    }
    assert!(happened, "never: {what}\n{}", logs());
}

/// Ends the desktop's sound system with `signal`, and waits until no program of it is left: a new
/// one cannot start while the old one holds its lock. Those in the sandbox have the same names.
pub(crate) fn end_desktop(servers: &[Pid], signal: Signal) {
    for &server in servers {
        kill_process(server, signal).expect("end a server");
    }
    wait_until("the sound system ends", || {
        let left = processes(&SERVERS);
        servers.iter().all(|server| !left.contains(server))
    });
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

pub(crate) const MICROPHONE: &str = "microphone";

/// Adds a microphone, [`MICROPHONE`], that hears what is played to `voice`, makes it the default
/// input, and returns the numbers to remove both by.
pub(crate) fn add_microphone() -> [String; 2] {
    let voice = ask("pactl load-module module-null-sink sink_name=voice rate=48000 channels=2");
    // A monitor cannot be the default input.
    let microphone = ask(&format!(
        "pactl load-module module-remap-source master=voice.monitor source_name={MICROPHONE}"
    ));
    wait_until("the microphone is the default input", || {
        ask("pactl info").contains(&format!("Default Source: {MICROPHONE}\n"))
    });
    [voice, microphone]
}

/// Plays the test's sound to `voice`, which the microphone hears.
#[expect(clippy::zombie_processes, reason = "it ends with the computer")]
pub(crate) fn speak() -> Pid {
    let speaker = Command::new("pacat")
        .args(["--playback", "--raw", "--format=float32le", "--rate=48000"])
        .args(["--channels=2", "--latency-msec=100", "--device=voice"])
        .arg(shared("sound"))
        .spawn()
        .expect("start a player");
    Pid::from_child(&speaker)
}

/// The recording streams of the programs on the desktop, each by its names, as the desktop lists
/// the programs that record. The streams of the sound server's own modules belong to no program.
pub(crate) fn recording_streams() -> Vec<String> {
    let list = ask("LC_ALL=C pactl list source-outputs");
    list.split("Source Output #")
        .skip(1)
        .filter(|stream| !stream.contains("\tClient: n/a\n"))
        .map(|stream| {
            let names = stream.lines().map(str::trim).filter(|line| {
                line.starts_with("application.name = ") || line.starts_with("media.name = ")
            });
            names.collect::<Vec<_>>().join(", ")
        })
        .collect()
}

/// Records what an output of the desktop plays.
pub(crate) fn listen_to(output: &str) -> Recording {
    record_from(&format!("{output}.monitor"))
}

/// Records what an input of the desktop gets.
#[expect(clippy::zombie_processes, reason = "it ends with the computer")]
pub(crate) fn record_from(input: &str) -> Recording {
    let mut recorder = Command::new("parec")
        .args([
            "--raw",
            "--format=float32le",
            "--rate=48000",
            "--channels=2",
        ])
        // Otherwise it goes on to another output when that becomes the default one.
        .arg("--property=node.dont-move=true")
        .args(["--latency-msec=100", "--device", input])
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
    /// Each line it tells, with the moment it came.
    lines: mpsc::Receiver<(Instant, String)>,
    /// Lines read while another kind was looked for.
    words: VecDeque<String>,
    reaches: VecDeque<(Instant, String)>,
}

/// What the launcher tells of where the game's sound gets, as `told` gives it.
const REACH: &str = "Reach ";

/// The `pacat` of [`Launcher::with_sound_probe`] runs the real player. When `inside.sh`'s probe,
/// `pacat --playback` alone, was played to its end, it leaves a `probe` line in
/// `/tmp/shared/order`.
const SOUND_PROBE: &str = "\
PATH=/usr/bin:/bin
export PATH
if [ \"$#\" -ne 1 ] || [ \"$1\" != \"--playback\" ]; then
    exec pacat \"$@\"
fi
pacat --playback && echo probe >> /tmp/shared/order
";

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

    /// The same in a session that names no runtime folder, and so no sound server.
    pub(crate) fn without_session(game: &str) -> Self {
        let mut launcher = Self::start(game, &[("XDG_RUNTIME_DIR", "")]);
        assert_eq!(launcher.word(), "ready");
        launcher
    }

    /// The same with the microphone switched on too.
    pub(crate) fn hearing(game: &str) -> Self {
        let mut launcher = Self::start(game, &[(HEARING, "yes")]);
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

    /// Starts `game` in a sandbox whose `pacat` marks `inside.sh`'s sound-system probe in
    /// `/tmp/shared/order` and runs the real player for any other call.
    pub(crate) fn with_sound_probe(game: &str) -> Self {
        let folder = shared("probe");
        fs::create_dir_all(&folder).expect("make the probe's folder");
        let pacat = folder.join("pacat");
        fs::write(&pacat, format!("#!/bin/sh\n{SOUND_PROBE}\n")).expect("write the probe");
        fs::set_permissions(&pacat, fs::Permissions::from_mode(0o755)).expect("allow to run");
        let folder = folder.to_str().expect("a Unicode path").to_owned();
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
        let words = BufReader::new(process.stdout.take().expect("a pipe was asked for"));
        let (tell, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in words.lines() {
                let line = line.expect("read from the launcher");
                // The test harness in there speaks too, on the same line.
                if let Some((_, word)) = line.split_once("launcher: ")
                    && tell.send((Instant::now(), word.to_owned())).is_err()
                {
                    return;
                }
            }
        });
        Self {
            orders: process.stdin.take(),
            lines,
            words: VecDeque::new(),
            reaches: VecDeque::new(),
            process,
        }
    }

    /// The next thing the launcher tells: `ready`, `over`, `stopped` or an error.
    pub(crate) fn word(&mut self) -> String {
        loop {
            if let Some(word) = self.words.pop_front() {
                return word;
            }
            self.read();
        }
    }

    /// The next change in where the game's sound gets, and when it was told.
    pub(crate) fn reach(&mut self) -> (Instant, String) {
        loop {
            if let Some(reach) = self.reaches.pop_front() {
                return reach;
            }
            self.read();
        }
    }

    /// The next change told for `way`, after those for the other way, which are left out.
    pub(crate) fn next_reach_of(&mut self, way: &str) -> String {
        loop {
            let (_, reach) = self.reach();
            if reach.starts_with(&format!("{REACH}{{ way: {way},")) {
                return reach;
            }
        }
    }

    /// Every change told so far and not read yet.
    pub(crate) fn reaches_so_far(&mut self) -> Vec<String> {
        self.has_told_more();
        self.reaches.drain(..).map(|(_, reach)| reach).collect()
    }

    /// Whether the launcher told something that was not read yet.
    pub(crate) fn has_told_more(&mut self) -> bool {
        while let Ok((moment, line)) = self.lines.try_recv() {
            self.sort(moment, line);
        }
        !self.words.is_empty() || !self.reaches.is_empty()
    }

    fn read(&mut self) {
        // Longer than the longest game of these tests.
        let (moment, line) = match self.lines.recv_timeout(Duration::from_secs(180)) {
            Ok(told) => told,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("the launcher told nothing in 180 s"),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("the launcher ended without a word")
            }
        };
        self.sort(moment, line);
    }

    fn sort(&mut self, moment: Instant, line: String) {
        if line.starts_with(REACH) {
            self.reaches.push_back((moment, line));
        } else {
            self.words.push_back(line);
        }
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
        microphone: env::var_os(HEARING).is_some(),
    };
    let arguments = [OsString::from("-c"), game];
    let told = |reach: Reach| say(&format!("{reach:?}"));
    let (mut audio, inside) = match Audio::start(settings, "/bin/sh".into(), arguments, told) {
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
