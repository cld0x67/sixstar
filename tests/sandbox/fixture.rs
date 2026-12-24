//! A person's computer in a folder of its own: a home, the launcher's folders, the original game and
//! the sockets of a desktop session.

use std::env;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::mem;
use std::net::TcpListener;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::symlink;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rustix::io::{FdFlags, fcntl_setfd};
use sixstar::engine::sandbox::{Error, ExtraFolder, PadWatch, Running, Sandbox};
use tempfile::TempDir;

use crate::probe::{self, GREETING, NESTED_QUESTIONS, QUESTIONS, SECRET};

const ROOT: &str = "LARP_TEST_ROOT";
/// Set when the launcher ends on its own once the sandbox stands.
pub(crate) const LEAVE: &str = "LARP_TEST_LEAVE";
pub(crate) const KEY: &str = "larp-test-key";
/// Set to lines of `NAME=VALUE` that the start itself sets, beside the questions.
pub(crate) const GIVEN: &str = "LARP_TEST_GIVEN";

#[derive(Debug)]
pub(crate) struct Fixture {
    pub(crate) root: PathBuf,
    folder: Option<TempDir>,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let folder = tempfile::Builder::new()
            .prefix("person-")
            .tempdir()
            .expect("make a folder for the test");
        let root = fs::canonicalize(folder.path()).expect("the folder exists");
        let fixture = Self {
            root,
            folder: Some(folder),
        };
        for (path, content) in [
            ("home/Documents/letter", "private"),
            ("home/.config/launcher/settings", "sandbox on"),
            ("home/.local/share/launcher/logs/last", "a log"),
            ("home/.local/share/launcher/game/save", "a save"),
            ("home/.local/share/launcher/tools/runner", "a tool"),
            ("disk/original/data", "game data"),
            ("disk/title.exe", "MZ"),
            ("disk/mods/mod", "a mod"),
            ("disk/recordings/clip", "a clip"),
        ] {
            let path = fixture.path(path);
            fs::create_dir_all(path.parent().expect("a file in a folder")).expect("make a folder");
            fs::write(path, content).expect("write a file");
        }
        for (link, target) in [
            ("data", "disk/original/data"),
            ("title.exe", "disk/title.exe"),
            ("runner", "home/.local/share/launcher/tools/runner"),
            ("letter", "home/Documents/letter"),
        ] {
            symlink(fixture.path(target), fixture.game().join(link)).expect("make a link");
        }
        fixture
    }

    pub(crate) fn path(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    pub(crate) fn game(&self) -> PathBuf {
        self.path("home/.local/share/launcher/game")
    }

    /// Answers at every socket of the session with the socket's own name.
    pub(crate) fn open_session(&self) {
        for name in SOCKETS {
            let path = self.path("run").join(name);
            fs::create_dir_all(path.parent().expect("a file in a folder")).expect("make a folder");
            answer_at(UnixListener::bind(path).expect("listen"), name);
        }
    }

    /// The same, at a name without a file.
    pub(crate) fn open_abstract(&self) -> String {
        let name = format!("larp-test{}", self.root.display());
        let address = SocketAddr::from_abstract_name(&name).expect("a short name");
        answer_at(
            UnixListener::bind_addr(&address).expect("listen"),
            "abstract",
        );
        name
    }

    /// A description that gives the probe what the launcher will give the game.
    pub(crate) fn sandbox(&self, questions: &[String]) -> Sandbox {
        let probe = env::current_exe().expect("the test knows its own file");
        Sandbox {
            person_home: self.path("home"),
            config: self.path("home/.config/launcher"),
            game: self.game(),
            saves: sixstar::engine::sandbox::SaveMounts::default(),
            read_only: vec![
                self.path("home/.local/share/launcher/tools"),
                self.path("disk/original"),
                self.path("disk/title.exe"),
                probe.clone(),
            ],
            extra: Vec::new(),
            controllers: Vec::new(),
            wayland: Some(self.path("run/wayland-7")),
            environment: vec![(QUESTIONS.into(), questions.join("\n").into())],
            overrides: sixstar::engine::list::Overrides::strict(),
            program: probe,
            arguments: probe::START.map(Into::into).to_vec(),
        }
    }

    pub(crate) fn start(&self, sandbox: &Sandbox) -> Result<Running, Error> {
        sandbox.start(File::create(self.path("output")).expect("make the output file"))
    }

    /// Starts a description whose gamepad nodes `watch` chose.
    pub(crate) fn start_watched(
        &self,
        sandbox: &Sandbox,
        watch: PadWatch,
    ) -> Result<Running, Error> {
        sandbox.start_watched(
            File::create(self.path("output")).expect("make the output file"),
            Vec::new(),
            watch,
        )
    }

    /// Runs a description to its end and returns everything it printed.
    pub(crate) fn run(&self, sandbox: &Sandbox) -> Vec<u8> {
        self.run_started(self.start(sandbox))
    }

    /// [`Self::run`] for a description whose gamepad nodes `watch` chose.
    pub(crate) fn run_watched(&self, sandbox: &Sandbox, watch: PadWatch) -> Vec<u8> {
        self.run_started(self.start_watched(sandbox, watch))
    }

    fn run_started(&self, started: Result<Running, Error>) -> Vec<u8> {
        let running = started.unwrap_or_else(|error| {
            panic!("the sandbox cannot run here, so this test proves nothing: {error}")
        });
        wait_until("the program ends", || running.try_wait().is_some());
        fs::read(self.path("output")).expect("read the output")
    }

    pub(crate) fn inside(&self, questions: &[String]) -> String {
        probe::answers(&text(self.run(&self.sandbox(questions))))
    }

    /// The control: the same program with the same questions and no sandbox.
    pub(crate) fn outside(&self, questions: &[String]) -> String {
        outside(
            &mut Command::new(env::current_exe().expect("the test's own file")),
            questions,
        )
    }

    /// The launcher as a process of its own, which runs the description above with `questions`.
    pub(crate) fn launcher(&self, wrapper: &[&OsStr], questions: &[String]) -> Command {
        let launcher = env::current_exe().expect("the test knows its own file");
        let mut words = wrapper.iter().copied().chain([launcher.as_os_str()]);
        let mut command = Command::new(words.next().expect("at least the launcher"));
        command
            .args(words)
            .args(["--exact", "launcher", "--ignored", "--nocapture"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .env(ROOT, &self.root)
            .env(QUESTIONS, questions.join("\n"));
        command
    }

    pub(crate) fn output(&self) -> String {
        // Nothing is there before the launcher made it.
        fs::read(self.path("output")).map_or_else(|_| String::new(), text)
    }

    /// The probe's answers so far.
    pub(crate) fn answers(&self) -> String {
        probe::answers(&self.output())
    }

    /// The names of the processes that belong to a sandbox of this fixture.
    pub(crate) fn processes(&self) -> Vec<String> {
        self.process_folders()
            .iter()
            .filter_map(|process| fs::read_to_string(process.join("comm")).ok())
            .map(|name| name.trim_end().to_owned())
            .collect()
    }

    /// The same processes as the host's `/proc` lists them.
    pub(crate) fn process_folders(&self) -> Vec<PathBuf> {
        let namespace = self
            .answers()
            .lines()
            .find_map(|line| line.strip_prefix("namespace = ").map(PathBuf::from));
        probe::process_folders()
            .expect("list the processes")
            .into_iter()
            .filter(|process| {
                let is_inside =
                    namespace.is_some() && fs::read_link(process.join("ns/pid")).ok() == namespace;
                is_inside || is_helper(process) && probe::mentions(process, self.root.as_os_str())
            })
            .filter(|process| !has_ended(process))
            .collect()
    }
}

/// An ended process stays in the list while the kernel releases it: as `Z` while its parent has
/// not asked for its exit code, and as `X` for the moment the parent reaps it (measured 2026-12-16
/// on Linux 7.3.8).
pub(crate) fn has_ended(process: &Path) -> bool {
    fs::read_to_string(process.join("stat")).map_or(true, |line| {
        line.rsplit_once(") ")
            .is_none_or(|(_, rest)| rest.starts_with(['Z', 'X']))
    })
}

fn is_helper(process: &Path) -> bool {
    fs::read_to_string(process.join("comm")).is_ok_and(|name| name == "bwrap\n")
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(folder) = self.folder.take()
            && let Err(error) = folder.close()
        {
            eprintln!("the test's folder stays: {error}");
        }
    }
}

pub(crate) const SOCKETS: [&str; 6] = [
    "wayland-7",
    "bus",
    "pipewire-0",
    "pulse/native",
    "system_bus_socket",
    ".X11-unix/X0",
];

pub(crate) fn extra(path: PathBuf, writable: bool) -> ExtraFolder {
    ExtraFolder { path, writable }
}

/// The test's own program as the launcher: it holds secrets in every way a process can hand one to
/// its children, then starts the sandbox.
pub(crate) fn be_the_launcher() {
    let root = env::var_os(ROOT).expect("only the other tests start this one");
    let fixture = Fixture {
        root: root.into(),
        folder: None,
    };
    // Many, because the files that bubblewrap is given take the place of the first few.
    let _letters = [(); 20].map(|()| {
        let letter = File::open(fixture.path("home/Documents/letter")).expect("open the letter");
        fcntl_setfd(&letter, FdFlags::empty()).expect("let children inherit it");
        letter
    });
    let mut ring = keyutils::Keyring::join_anonymous_session().expect("make a ring");
    ring.add_key::<keyutils::keytypes::User, _, _>(KEY, SECRET.as_bytes())
        .expect("add a key");

    let questions = env::var(QUESTIONS).expect("questions for the probe");
    let mut sandbox = fixture.sandbox(&[questions]);
    if let Ok(nested) = env::var(NESTED_QUESTIONS) {
        sandbox
            .environment
            .push((NESTED_QUESTIONS.into(), nested.into()));
    }
    if let Ok(given) = env::var(GIVEN) {
        for line in given.lines() {
            let (name, value) = line.split_once('=').expect("NAME=VALUE");
            sandbox.environment.push((name.into(), value.into()));
        }
    }
    match fixture.start(&sandbox) {
        Ok(running) if env::var_os(LEAVE).is_some() => {
            wait_until("the probe stays", || {
                fixture.answers().contains("namespace")
            });
            // The process ends next, without the stop that a drop would give.
            mem::forget(running);
        }
        Ok(running) => drop(running.wait().expect("the sandbox ends")),
        Err(error) => {
            fs::write(fixture.path("output"), format!("refused: {error:?}")).expect("write");
        }
    }
}

/// Asks the probe without a sandbox, started through `command`.
pub(crate) fn outside(command: &mut Command, questions: &[String]) -> String {
    let output = command
        .args(probe::START)
        .env(QUESTIONS, questions.join("\n"))
        .output()
        .expect("start the probe");
    assert!(output.status.success(), "{output:?}");
    probe::answers(&text(output.stdout))
}

/// How the kernel names the probe, which is this program.
pub(crate) fn process_name() -> String {
    let name = fs::read_to_string("/proc/self/comm").expect("read the own name");
    name.trim_end().to_owned()
}

pub(crate) fn names(folder: impl AsRef<Path>) -> Vec<String> {
    probe::names(folder.as_ref()).expect("list the folder")
}

pub(crate) fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).expect("UTF-8")
}

/// Long enough for a busy machine, short enough to fail instead of hanging.
pub(crate) fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Ends the launcher when a test fails before it does so itself.
pub(crate) struct Launcher(pub(crate) Child);

impl Drop for Launcher {
    fn drop(&mut self) {
        if let Err(error) = self.0.kill().and_then(|()| self.0.wait()) {
            eprintln!("cannot end the launcher: {error}");
        }
    }
}

trait Listener: Send + 'static {
    fn next(&self) -> io::Result<impl Read + Write>;
}

impl Listener for UnixListener {
    fn next(&self) -> io::Result<impl Read + Write> {
        Ok(self.accept()?.0)
    }
}

impl Listener for TcpListener {
    fn next(&self) -> io::Result<impl Read + Write> {
        Ok(self.accept()?.0)
    }
}

/// A thread that answers each greeting with `words`, until the test's process ends. It hangs up on
/// a caller that says anything else.
#[expect(
    private_bounds,
    reason = "only the two listeners of the standard library are meant"
)]
pub(crate) fn answer_at(listener: impl Listener, words: &str) {
    let words = format!("{words}\n");
    thread::spawn(move || {
        while let Ok(mut caller) = listener.next() {
            let mut greeting = [0; GREETING.len()];
            if caller.read_exact(&mut greeting).is_ok() && greeting == GREETING.as_bytes() {
                // A caller that hangs up early wants no answer.
                drop(caller.write_all(words.as_bytes()));
            }
        }
    });
}
