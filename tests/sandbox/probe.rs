//! Answers questions about what a process can reach, one line of text each.

use std::env;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{self, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use keyutils::keytypes::User;
use keyutils::{Keyring, SpecialKeyring};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

/// The variable that holds the questions, one per line.
pub(crate) const QUESTIONS: &str = "LARP_TEST_QUESTIONS";
/// The questions for a probe in a container that the probe starts itself.
pub(crate) const NESTED_QUESTIONS: &str = "LARP_TEST_NESTED_QUESTIONS";

/// What a secret of the launcher looks like wherever the tests hide one.
pub(crate) const SECRET: &str = "hunter2";

pub(crate) fn answer_all() {
    let Ok(questions) = env::var(QUESTIONS) else {
        panic!("{QUESTIONS} is not set: only the other tests start this one");
    };
    for question in questions.lines() {
        let answer = answer(question).unwrap_or_else(|error| {
            let text = error.to_string();
            match text.split_once(" (os error") {
                Some((words, _)) => words.to_owned(),
                None => text,
            }
        });
        // The test runner leaves its own line unfinished.
        println!("\n{MARK}{question} = {answer}");
    }
}

const MARK: &str = "probe: ";

/// The probe's lines out of everything its process printed.
pub(crate) fn answers(output: &str) -> String {
    output
        .lines()
        .filter_map(|line| line.strip_prefix(MARK))
        .collect::<Vec<_>>()
        .join("\n")
}

fn answer(question: &str) -> io::Result<String> {
    let (verb, rest) = question.split_once(' ').unwrap_or((question, ""));
    let path = Path::new(rest);
    Ok(match verb {
        "read" => contents(path)?.trim_end().replace('\n', " | "),
        "list" => names(path)?.join(" "),
        "write" => write(path)?,
        "open" => {
            OpenOptions::new().read(true).write(true).open(path)?;
            "ok".to_owned()
        }
        "link" => fs::read_link(path)?.display().to_string(),
        "unix" => talk(UnixStream::connect(path)?)?,
        "offers" => offers(path)?.join(" "),
        "abstract" => {
            let address = net::SocketAddr::from_abstract_name(rest)?;
            talk(UnixStream::connect_addr(&address)?)?
        }
        "tcp" => {
            let address: SocketAddr = rest.parse().map_err(io::Error::other)?;
            talk(TcpStream::connect_timeout(
                &address,
                Duration::from_secs(5),
            )?)?
        }
        // Asks the routing table; nothing is sent.
        "route" => {
            UdpSocket::bind("0.0.0.0:0")?.connect(rest)?;
            "ok".to_owned()
        }
        "interfaces" => interfaces()?,
        "abstract-sockets" => {
            let sockets = fs::read_to_string("/proc/net/unix")?;
            sockets.matches(" @").count().to_string()
        }
        "mounts" => mounts(rest)?,
        "environment" => environment()?,
        "environments" => environments()?,
        "processes" => processes()?.join(" "),
        "namespace" => fs::read_link("/proc/self/ns/pid")?.display().to_string(),
        "files" => open_files()?.join(" "),
        "key" => key(rest)?,
        "container" => container(path)?,
        "rebind" => rebind()?,
        "await" => {
            await_file(path);
            "ok".to_owned()
        }
        "leave-children" => leave_children()?,
        "stay" => loop {
            thread::park();
        },
        _ => return Err(io::Error::other("the probe does not know this question")),
    })
}

fn contents(path: &Path) -> io::Result<String> {
    if path.is_dir() {
        return Ok("a folder".to_owned());
    }
    fs::read_to_string(path)
}

pub(crate) fn names(folder: &Path) -> io::Result<Vec<String>> {
    let mut names = folder
        .read_dir()?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort_unstable();
    Ok(names)
}

/// Leaves what is there as it was: a file is only opened, a folder keeps one new empty file.
fn write(path: &Path) -> io::Result<String> {
    if path.is_dir() {
        File::create(path.join("written"))?;
    } else {
        OpenOptions::new().append(true).open(path)?;
    }
    Ok("ok".to_owned())
}

/// Every interface that a compositor offers at the socket.
pub(crate) fn offers(socket: &Path) -> io::Result<Vec<String>> {
    let connection =
        Connection::from_socket(UnixStream::connect(socket)?).map_err(io::Error::other)?;
    let (globals, _queue) =
        registry_queue_init::<Nothing>(&connection).map_err(io::Error::other)?;
    let mut names: Vec<_> = globals
        .contents()
        .clone_list()
        .into_iter()
        .map(|global| global.interface)
        .collect();
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

struct Nothing;

impl Dispatch<WlRegistry, GlobalListContents> for Nothing {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// What the probe says to the listeners of the tests.
pub(crate) const GREETING: &str = "hello\n";

/// The listeners of the tests answer with their own words.
fn talk(mut stream: impl Read + Write) -> io::Result<String> {
    stream.write_all(GREETING.as_bytes())?;
    let mut words = String::new();
    BufReader::new(stream).read_line(&mut words)?;
    Ok(words.trim_end().to_owned())
}

fn interfaces() -> io::Result<String> {
    let mut seen: Vec<_> = fs::read_to_string("/proc/net/dev")?
        .lines()
        .filter_map(|line| Some(line.split_once(':')?.0.trim().to_owned()))
        .collect();
    seen.sort_unstable();
    Ok(seen.join(" "))
}

/// Where a mount with the option lies, leaving out what is below the kernel's own folders.
fn mounts(option: &str) -> io::Result<String> {
    let mut places: Vec<_> = fs::read_to_string("/proc/self/mountinfo")?
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ').skip(4);
            let place = fields.next()?;
            let has_option = fields.next()?.split(',').any(|found| found == option);
            let is_system = ["/dev/", "/etc/", "/proc/", "/sys/"]
                .iter()
                .any(|folder| place.starts_with(folder));
            (has_option && !is_system).then(|| place.to_owned())
        })
        .collect();
    places.sort_unstable();
    Ok(places.join(" "))
}

/// Everything but what a shell sets on its own.
fn environment() -> io::Result<String> {
    let environ = fs::read("/proc/self/environ")?;
    let mut variables: Vec<_> = environ
        .split(|&byte| byte == 0)
        .map(|variable| String::from_utf8_lossy(variable).into_owned())
        .filter(|variable| {
            !["", "OLDPWD", "PWD", "SHLVL", "_", QUESTIONS]
                .contains(&variable.split('=').next().unwrap_or_default())
        })
        .collect();
    variables.sort_unstable();
    Ok(variables.join(" "))
}

/// Looks for the secret in the environment of every process there is.
fn environments() -> io::Result<String> {
    let (mut readable, mut telling) = (0, 0);
    for process in process_folders()? {
        if let Ok(environ) = fs::read(process.join("environ")) {
            readable += 1;
            let tells = environ
                .windows(SECRET.len())
                .any(|part| part == SECRET.as_bytes());
            telling += u32::from(tells);
        }
    }
    Ok(match telling {
        0 => format!("no secret in {readable}"),
        _ => "a secret".to_owned(),
    })
}

pub(crate) fn process_folders() -> io::Result<Vec<PathBuf>> {
    Ok(names(Path::new("/proc"))?
        .iter()
        .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        .map(|name| Path::new("/proc").join(name))
        .collect())
}

fn processes() -> io::Result<Vec<String>> {
    let mut seen: Vec<_> = process_folders()?
        .iter()
        // One that has ended meanwhile has no name.
        .filter_map(|process| fs::read_to_string(process.join("comm")).ok())
        .map(|name| name.trim_end().to_owned())
        .collect();
    seen.sort_unstable();
    Ok(seen)
}

/// The numbers of the open files, without the folder that is open to list them.
fn open_files() -> io::Result<Vec<String>> {
    let folder = Path::new("/proc/self/fd");
    Ok(names(folder)?
        .into_iter()
        .filter(|number| folder.join(number).exists())
        .collect())
}

fn key(name: &str) -> io::Result<String> {
    let ring = Keyring::attach(SpecialKeyring::Session)?;
    let key = ring.search_for_key::<User, _, _>(name, None)?;
    String::from_utf8(key.read()?).map_err(io::Error::other)
}

/// Starts this probe once more, the way Proton starts its own container.
fn container(game: &Path) -> io::Result<String> {
    let questions = env::var_os(NESTED_QUESTIONS).unwrap_or_default();
    nested(
        &[OsStr::new("--bind"), game.as_os_str(), game.as_os_str()],
        &questions,
    )
}

/// Where the inner container finds the window's socket; Proton's has it in `/run/pressure-vessel`.
const REBOUND: &str = "/tmp/wayland-0";

/// Binds the window's socket into a container of its own, as Proton's container does, and asks what
/// a program there is offered through it.
fn rebind() -> io::Result<String> {
    let folder = env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| io::Error::other("no session"))?;
    let name = env::var_os("WAYLAND_DISPLAY").ok_or_else(|| io::Error::other("no display"))?;
    let socket = Path::new(&folder).join(name);
    let bind = [
        OsStr::new("--ro-bind"),
        socket.as_os_str(),
        OsStr::new(REBOUND),
    ];
    nested(&bind, OsStr::new(&format!("offers {REBOUND}")))
}

/// Waits until the file is there: the test makes it once the start has returned.
fn await_file(path: &Path) {
    while !path.exists() {
        thread::sleep(Duration::from_millis(5));
    }
}

fn nested(binds: &[&OsStr], questions: &OsStr) -> io::Result<String> {
    let output = Command::new("bwrap")
        .args(["--unshare-user", "--unshare-pid", "--unshare-ipc"])
        .args(["--ro-bind", "/", "/", "--proc", "/proc"])
        .args(["--dev-bind", "/dev", "/dev", "--tmpfs", "/tmp"])
        .args(binds)
        .arg(env::current_exe()?)
        .args(START)
        .env(QUESTIONS, questions)
        .output()?;
    if !output.status.success() {
        let words = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(io::Error::other(words));
    }
    Ok(answers(&String::from_utf8_lossy(&output.stdout)).replace('\n', ", "))
}

/// The arguments that make this program the probe.
pub(crate) const START: [&str; 4] = ["--exact", "probe", "--ignored", "--nocapture"];

/// Three processes that ignore the polite signals; two of them have left the session, and the
/// parent of one is gone.
fn leave_children() -> io::Result<String> {
    let script = r#"
        trap "" HUP INT TERM
        sleep 600 &
        setsid sh -c "sleep 600 & sleep 600" &
        exit 0
    "#;
    let status = Command::new("/bin/sh").args(["-c", script]).status()?;
    if !status.success() {
        return Err(io::Error::other(status.to_string()));
    }
    while processes()?.iter().filter(|name| *name == "sleep").count() < 3 {
        thread::sleep(Duration::from_millis(5));
    }
    Ok("ok".to_owned())
}

/// The processes that any thread of `process` started. One that has ended has none.
pub(crate) fn children(process: &Path) -> Vec<PathBuf> {
    let threads = process.join("task");
    names(&threads)
        .unwrap_or_default()
        .iter()
        .filter_map(|thread| fs::read_to_string(threads.join(thread).join("children")).ok())
        .flat_map(|children| {
            children
                .split_whitespace()
                .map(|pid| Path::new("/proc").join(pid))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Whether a process of the host runs the sandbox, or works for it, as its arguments tell.
pub(crate) fn mentions(process: &Path, text: &OsStr) -> bool {
    fs::read(process.join("cmdline")).is_ok_and(|arguments| {
        arguments
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    })
}
