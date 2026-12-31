//! The claims on the launcher's files: one launcher per config folder and one per data folder.
//! Both are let go when the process ends, however it ends.
//!
//! The config folder is shared by every launcher of this user and holds the settings. On Linux its
//! claim is a name in the abstract socket namespace: a refused start writes nothing at all. Windows
//! and macOS have no such namespace, so there the claim is a lock file inside the folder, held like
//! the data folder's. The data folder's claim is a lock file inside it on every system, because
//! that folder is the person's to move.

#[cfg(not(target_os = "linux"))]
use std::fs::OpenOptions;
use std::fs::{self, File, TryLockError};
#[cfg(windows)]
use std::io::Cursor;
use std::io::{self, Read, Write};
use std::iter;
#[cfg(target_os = "linux")]
use std::os::linux::net::SocketAddrExt;
#[cfg(all(unix, not(target_os = "linux")))]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(target_os = "linux")]
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use rustix::event::{PollFd, PollFlags, Timespec, poll};
#[cfg(target_os = "linux")]
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, socket_with};

use super::{DataFolderError, StartError};
#[cfg(windows)]
use crate::engine::saves::while_in_use;
#[cfg(windows)]
use crate::windows::{self, Answerer, Asker, pipe_name};

const LOCK_FILE: &str = "instance.lock";
#[cfg(target_os = "linux")]
const CLAIM_PREFIX: &str = "sixstar/";
/// How long a new launcher waits for one that is closing to let go of the config folder, so that
/// a relaunched launcher starts without meeting the old one's claim.
const CLOSING_WAIT: Duration = Duration::from_secs(2);
/// The wait between two tries at the config folder's claim.
const CLOSING_STEP: Duration = Duration::from_millis(25);
/// The second a second start asks in all, and the silence that ends a connection.
const SECOND: Duration = Duration::from_secs(1);

/// A window's answering end for its claim: the flag that says the window is closing, and the call
/// that brings it to the front on its own thread (`Some(true)` yes, `Some(false)` closing by then,
/// `None` a thread that did not answer or is gone).
#[expect(missing_debug_implementations, reason = "the front call has no Debug")]
#[derive(Clone)]
pub struct Answering {
    pub closing: Arc<AtomicBool>,
    pub front: Arc<Front>,
}
type Front = dyn Fn(Option<&str>) -> Option<bool> + Send + Sync;

#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(super) struct ConfigClaim {
    listener: Arc<UnixListener>,
    /// The thread answering a second start; it is shut down and joined before the listener goes,
    /// since closing a listening socket alone does not wake `accept`.
    answerer: Option<thread::JoinHandle<Option<()>>>,
}

#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub(super) struct ConfigClaim {
    /// Dropped before the lock file, which lets go of the claim, so the pipe name goes first.
    #[cfg(windows)]
    _answerer: Option<Answerer>,
    _file: File,
}

#[cfg(target_os = "linux")]
impl Drop for ConfigClaim {
    fn drop(&mut self) {
        if let Some(answerer) = self.answerer.take() {
            let _ = rustix::net::shutdown(&self.listener, rustix::net::Shutdown::Both);
            drop(answerer.join());
        }
    }
}

impl ConfigClaim {
    /// Takes the claim on the config folder, waiting a short, bounded time for a launcher that is
    /// closing to let go of it. A launcher that is still running keeps it past that wait, and the
    /// second start is then told the config folder is in use. With `answering`, the claim answers
    /// second starts for as long as it is held.
    pub(super) fn acquire(
        config_folder: &Path,
        answering: Option<&Answering>,
    ) -> Result<Self, StartError> {
        let deadline = Instant::now() + CLOSING_WAIT;
        loop {
            match Self::try_acquire(config_folder, answering) {
                Err(StartError::ConfigInUse { .. }) if Instant::now() < deadline => {
                    thread::sleep(CLOSING_STEP);
                }
                result => return result,
            }
        }
    }

    fn try_acquire(config_folder: &Path, window: Option<&Answering>) -> Result<Self, StartError> {
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = window;
        #[cfg(target_os = "linux")]
        {
            let address = claim_address(config_folder)?;
            match UnixListener::bind_addr(&address).map(Arc::new) {
                Ok(listener) => {
                    let answerer = window.cloned().and_then(|window| {
                        let listener = Arc::clone(&listener);
                        let named = thread::Builder::new().name("front".into());
                        named.spawn(move || serve_front(&listener, &window)).ok()
                    });
                    Ok(Self { listener, answerer })
                }
                Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                    Err(StartError::ConfigInUse {
                        path: config_folder.to_owned(),
                    })
                }
                Err(source) => Err(StartError::ConfigFolder {
                    path: config_folder.to_owned(),
                    source,
                }),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            // The lock file needs the folder. A launcher that is refused opens the lock of the one
            // before it and writes nothing; what the folder holds besides it is untouched.
            fs::create_dir_all(config_folder).map_err(|source| StartError::ConfigFolder {
                path: config_folder.to_owned(),
                source,
            })?;
            // A folder an earlier run closed to others would refuse the lock file; the caller
            // closes it again once the claim is held.
            super::settings::close_to_others(config_folder).map_err(|source| {
                StartError::ConfigFolder {
                    path: config_folder.to_owned(),
                    source,
                }
            })?;
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(config_folder.join(LOCK_FILE))
                .map_err(|source| StartError::ConfigFolder {
                    path: config_folder.to_owned(),
                    source,
                })?;
            match file.try_lock() {
                Ok(()) => Ok(Self {
                    #[cfg(windows)]
                    _answerer: window.cloned().and_then(|window| {
                        let name = pipe_name(fingerprint(config_folder))?;
                        let answer = move |talk: &mut Cursor<_>| answer(talk, &window);
                        windows::serve_front(name, SECOND, Arc::new(answer))
                    }),
                    _file: file,
                }),
                Err(TryLockError::WouldBlock) => Err(StartError::ConfigInUse {
                    path: config_folder.to_owned(),
                }),
                Err(TryLockError::Error(source)) => Err(StartError::ConfigFolder {
                    path: config_folder.to_owned(),
                    source,
                }),
            }
        }
    }
}

/// The abstract socket that is the claim on `config_folder`.
#[cfg(target_os = "linux")]
fn claim_address(config_folder: &Path) -> Result<SocketAddr, StartError> {
    let name = format!("{CLAIM_PREFIX}{:016x}", fingerprint(config_folder));
    SocketAddr::from_abstract_name(name.as_bytes()).map_err(|source| StartError::ConfigFolder {
        path: config_folder.to_owned(),
        source,
    })
}

/// FNV-1a over the folder's canonical path, so that two spellings of it share one name, which must
/// not spell the person's path out.
#[cfg(any(target_os = "linux", windows))]
fn fingerprint(config_folder: &Path) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in super::path_bytes::encode(&super::resolve(config_folder)) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Asks the window holding the claim on `config_folder` to come to the front, with this program's
/// activation token where it is a valid one, for one second in all: after a `no` it asks again
/// until that second is over, because a relaunched version may be about to answer; when nobody
/// listens it returns at once.
pub fn ask(config_folder: &Path) -> bool {
    let token = std::env::var("XDG_ACTIVATION_TOKEN")
        .ok()
        .filter(|token| token.len() <= 400 && is_token(token));
    let var = |name: &str| std::env::var(name).ok().filter(|value| is_token(value));
    let place = match (var("WAYLAND_DISPLAY"), var("DISPLAY")) {
        (None, None) => String::new(),
        (w, d) => format!("@ {} {}", w.unwrap_or_default(), d.unwrap_or_default()),
    };
    let question = match token {
        Some(token) => format!("front{place} {token}\n"),
        None => format!("front{place}\n"),
    };
    let deadline = Instant::now() + SECOND;
    let mut heard = false;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        if let Some(mut talk) = ask_front(config_folder, left) {
            heard = true;
            if talk.write_all(question.as_bytes()).is_ok()
                && read_line(&mut talk).as_deref() == Some("yes")
            {
                return true;
            }
        } else if !heard {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    false
}

/// Reads the question from `talk` and writes the answer: `no` at once while the window is
/// closing, else what the window's own thread answers; a window that did not answer gets none.
#[cfg_attr(
    not(any(target_os = "linux", windows)),
    expect(dead_code, reason = "only Linux and Windows answer")
)]
fn answer(mut talk: impl Read + Write, answering: &Answering) -> Option<()> {
    let line = read_line(&mut talk)?;
    // Missing on either side says nothing; only a differing variable both have refuses.
    let same_place = |w: &str, d: &str| {
        let valid = |v: &str| v.is_empty() || is_token(v);
        let differs = |v: &str, name: &str| {
            !v.is_empty() && std::env::var(name).is_ok_and(|mine| !mine.is_empty() && mine != v)
        };
        valid(w) && valid(d) && !differs(w, "WAYLAND_DISPLAY") && !differs(d, "DISPLAY")
    };
    let fields = line.split(' ').collect::<Vec<_>>();
    let token = match fields.as_slice() {
        ["front"] => None,
        ["front", token] if is_token(token) => Some(*token),
        ["front@", wayland, display] if same_place(wayland, display) => None,
        ["front@", wayland, display, token] if same_place(wayland, display) && is_token(token) => {
            Some(*token)
        }
        _ => return None,
    };
    let yes = !answering.closing.load(Ordering::SeqCst) && (answering.front)(token)?;
    talk.write_all(if yes { b"yes\n" } else { b"no\n" }).ok()
}

fn is_token(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_graphic())
}

/// One line of at most 512 bytes with its line break, returned without it. Both ends write a line
/// in one piece, so one read holds it whole or it is none.
fn read_line(talk: &mut impl Read) -> Option<String> {
    let mut bytes = [0; 512];
    let read = talk.read(&mut bytes).ok()?;
    let line = bytes.get(..read)?.strip_suffix(b"\n")?;
    Some(std::str::from_utf8(line).ok()?.to_owned())
}

/// The connection to the window holding the claim on `config_folder`, whose answer is waited for
/// no longer than `wait`; `None` where nobody of this user listens.
#[cfg(target_os = "linux")]
fn ask_front(config_folder: &Path, wait: Duration) -> Option<UnixStream> {
    let address = claim_address(config_folder).ok()?;
    let name = SocketAddrUnix::new_abstract_name(address.as_abstract_name()?).ok()?;
    let flags = SocketFlags::NONBLOCK | SocketFlags::CLOEXEC;
    let socket = socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None).ok()?;
    rustix::net::connect(&socket, &name).ok()?;
    let stream = UnixStream::from(socket);
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(wait)).ok()?;
    same_user(&stream).then_some(stream)
}

#[cfg(windows)]
fn ask_front(config_folder: &Path, wait: Duration) -> Option<Asker> {
    windows::ask_front(&pipe_name(fingerprint(config_folder))?, wait)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn ask_front(_: &Path, _: Duration) -> Option<io::Empty> {
    None
}

/// Whether the other end of `stream` belongs to this user, as `SO_PEERCRED` says.
#[cfg(target_os = "linux")]
fn same_user(stream: &UnixStream) -> bool {
    rustix::net::sockopt::socket_peercred(stream)
        .is_ok_and(|credential| credential.uid == rustix::process::getuid())
}

/// Answers second starts on `listener` until it is shut down. A connection has a place only until
/// it speaks, its second is over, or sixteen newer ones came: one that asks is answered before
/// another is let in, so silent ones never keep it out. `None` when it ended.
#[cfg(target_os = "linux")]
fn serve_front(listener: &UnixListener, answering: &Answering) -> Option<()> {
    let mut silent = std::collections::VecDeque::<(UnixStream, Instant)>::new();
    loop {
        let mut watched: Vec<PollFd<'_>> = silent
            .iter()
            .map(|(stream, _)| PollFd::new(stream, PollFlags::IN))
            .chain([PollFd::new(listener, PollFlags::IN)])
            .collect();
        let left = silent
            .front()
            .map(|(_, until)| until.saturating_duration_since(Instant::now()))
            .and_then(|left| Timespec::try_from(left).ok());
        rustix::io::retry_on_intr(|| poll(&mut watched, left.as_ref())).ok()?;
        let ready = watched.iter().position(|end| !end.revents().is_empty());
        if let Some((stream, _)) = ready.and_then(|at| silent.remove(at)) {
            answer(stream, answering);
            continue;
        }
        // The listener is watched last, behind every connection.
        if ready.is_some() {
            let (stream, _) = listener.accept().ok()?;
            if same_user(&stream) {
                silent.push_back((stream, Instant::now() + SECOND));
            }
        }
        if ready.is_none() || silent.len() > 16 {
            silent.pop_front();
        }
    }
}

#[derive(Debug)]
pub(super) struct DataClaim {
    file: File,
    #[cfg(any(target_os = "linux", windows))]
    pub(super) root: (u64, u64),
    #[cfg(any(target_os = "linux", windows))]
    pub(super) saving: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// What says to other launchers that this one gets a game ready, while a judgement keeps it.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) setup: std::sync::Mutex<std::sync::Weak<File>>,
}

/// Whether a launcher has claimed the data folder before: the lock file stays after the claim.
pub(super) fn was_claimed(data_folder: &Path) -> bool {
    fs::symlink_metadata(data_folder.join(LOCK_FILE)).is_ok()
}

/// Whether another launcher holds the data folder now. Only reads: it is asked before the folder
/// is judged, which may never let anything be written there.
pub(super) fn held_by_another(data_folder: &Path) -> bool {
    let path = data_folder.join(LOCK_FILE);
    if !path.symlink_metadata().is_ok_and(|entry| entry.is_file()) {
        return false;
    }
    File::open(path)
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

impl DataClaim {
    pub(super) fn acquire_with(
        data_folder: &Path,
        link: impl Fn(&Path, &Path) -> io::Result<()> + Copy,
    ) -> Result<Self, StartError> {
        fs::create_dir_all(data_folder).map_err(|source| data_folder_error(data_folder, source))?;
        let lock = data_folder.join(LOCK_FILE);
        // Where a launcher has been, one may be running, and a refusal must leave no lock file
        // behind; the probes leave no file behind in either phase.
        #[cfg(any(target_os = "linux", windows))]
        let claimed_before = crate::engine::saves::file_or_missing(&lock)
            .map_err(|source| data_folder_error(data_folder, source))?;
        #[cfg(not(any(target_os = "linux", windows)))]
        let claimed_before = lock.exists();
        if !claimed_before {
            check_takes_new_files(data_folder)?;
            check_makes_links(data_folder, link)?;
        }
        #[cfg(any(target_os = "linux", windows))]
        let root = crate::engine::saves::root_id(data_folder)
            .map_err(|source| data_folder_error(data_folder, source))?;
        #[cfg(any(target_os = "linux", windows))]
        let file = crate::engine::saves::lock_file(&lock, true);
        #[cfg(not(any(target_os = "linux", windows)))]
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(lock);
        let file = file.map_err(|source| data_folder_error(data_folder, source))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(StartError::DataInUse {
                    path: data_folder.to_owned(),
                });
            }
            Err(TryLockError::Error(source)) => {
                return Err(data_folder_error(data_folder, source));
            }
        }
        if claimed_before {
            check_takes_new_files(data_folder)?;
            check_makes_links(data_folder, link)?;
        }
        let claim = Self {
            file,
            #[cfg(any(target_os = "linux", windows))]
            root,
            #[cfg(any(target_os = "linux", windows))]
            saving: std::sync::Arc::default(),
            #[cfg(any(target_os = "linux", windows))]
            setup: std::sync::Mutex::default(),
        };
        claim
            .verify(data_folder)
            .map_err(|source| data_folder_error(data_folder, source))?;
        Ok(claim)
    }

    pub(super) fn verify(&self, folder: &Path) -> io::Result<()> {
        let path = folder.join(LOCK_FILE);
        #[cfg(any(target_os = "linux", windows))]
        let same = self.root == crate::engine::saves::root_id(folder)?
            && crate::engine::saves::lock_matches(&path, &self.file)?;
        #[cfg(not(any(target_os = "linux", windows)))]
        let same = {
            use std::os::unix::fs::MetadataExt;
            let metadata = path.symlink_metadata()?;
            let held = self.file.metadata()?;
            metadata.is_file()
                && metadata.nlink() == 1
                && metadata.dev() == held.dev()
                && metadata.ino() == held.ino()
        };
        if !same {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

/// Makes a new file in the data folder and in its log folder and removes it again: a file or
/// folder that an earlier run left there says nothing about what can be made now. A missing log
/// folder is left for the first log to make.
fn check_takes_new_files(data_folder: &Path) -> Result<(), StartError> {
    let logs = data_folder.join(super::log::FOLDER);
    let logs_exist = fs::symlink_metadata(&logs).is_ok();
    for folder in iter::once(data_folder).chain(logs_exist.then_some(logs.as_path())) {
        make_and_remove_file(folder).map_err(|source| data_folder_error(folder, source))?;
    }
    Ok(())
}

/// Anything can lie in the log folder of a chosen data folder, so a name that is taken is stepped
/// around and never opened: it can be a link to a file of the person.
fn make_and_remove_file(folder: &Path) -> io::Result<()> {
    let mut number = 0_u64;
    loop {
        let path = folder.join(format!(".write-check-{number}"));
        match File::create_new(&path) {
            Ok(_) => return remove_probe(&path),
            Err(error) if super::name_is_taken(&path, &error) => {
                number = number.wrapping_add(1);
            }
            Err(error) => return Err(error),
        }
    }
}

/// A virus scanner opens a file just made, and Windows removes none that it holds.
fn remove_probe(path: &Path) -> io::Result<()> {
    while_in_use(path, || fs::remove_file(path))
}

/// Only Windows refuses what another program has open.
#[cfg(not(windows))]
fn while_in_use<T>(_path: &Path, step: impl Fn() -> io::Result<T>) -> io::Result<T> {
    step()
}

/// Refuses a data folder where no hard link can be made, as FAT and exFAT allow none: an archive
/// with a link could not be unpacked there. A probe file is made and linked under the folder; any
/// failure but a name that is taken means the drive cannot link. A first claim probes before its
/// lock file is made; a folder claimed before is probed with the claim held.
fn check_makes_links(
    data_folder: &Path,
    link: impl Fn(&Path, &Path) -> io::Result<()> + Copy,
) -> Result<(), StartError> {
    links_can_be_made_with(data_folder, link).map_err(|_| {
        DataFolderError::NoLinks {
            path: data_folder.to_owned(),
        }
        .into()
    })
}

/// Whether a file just made in the folder can gain a second name through `link`. The probe's names
/// are stepped around whatever lies there already, as nothing in a chosen data folder is opened.
fn links_can_be_made_with(
    folder: &Path,
    link: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut number = 0_u64;
    loop {
        let source = folder.join(format!(".link-check-{number}"));
        let second = folder.join(format!(".link-check-{number}.link"));
        let file = match File::create_new(&source) {
            Ok(file) => file,
            Err(error) if super::name_is_taken(&source, &error) => {
                number = number.wrapping_add(1);
                continue;
            }
            Err(error) => return Err(error),
        };
        // Windows opens the folder for writing to link into it, as it does for a rename.
        match while_in_use(&second, || link(&source, &second)) {
            Ok(()) => {
                drop(file);
                remove_probe(&second)?;
                return remove_probe(&source);
            }
            Err(error) if super::name_is_taken(&second, &error) => {
                drop(file);
                remove_probe(&source)?;
                number = number.wrapping_add(1);
            }
            Err(error) => {
                drop(file);
                remove_probe(&source)?;
                return Err(error);
            }
        }
    }
}

fn data_folder_error(folder: &Path, source: io::Error) -> StartError {
    let path = folder.to_owned();
    match source.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            DataFolderError::NotWritable { path }.into()
        }
        _ => DataFolderError::Io { path, source }.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    #[cfg(any(target_os = "linux", windows))]
    use std::sync::atomic::AtomicUsize;

    #[cfg(windows)]
    type Connection = Asker;
    #[cfg(target_os = "linux")]
    type Connection = UnixStream;

    /// A folder of the tests' own: under the build's temporary folder when cargo names one, else
    /// the system's, neither of which is a person's path.
    fn test_folder(name: &str) -> PathBuf {
        let root =
            std::env::var_os("CARGO_TARGET_TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        root.join(format!("{name}-{}", std::process::id()))
    }

    #[test]
    fn a_folder_on_a_read_only_file_system_counts_as_not_writable() {
        let error = data_folder_error(Path::new("/data"), io::ErrorKind::ReadOnlyFilesystem.into());
        assert!(
            matches!(
                &error,
                StartError::DataFolder(DataFolderError::NotWritable { path }) if path == "/data"
            ),
            "{error:?}"
        );
    }

    /// A drive where a link cannot be made refuses the data folder, and the probe leaves nothing
    /// behind.
    #[test]
    fn a_folder_that_cannot_make_links_is_refused() {
        let folder = test_folder("sixstar-link-check");
        fs::create_dir_all(&folder).expect("create the probe folder");
        let refuse = |_: &Path, _: &Path| Err(io::ErrorKind::Unsupported.into());
        let error = links_can_be_made_with(&folder, refuse).expect_err("no links");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert!(
            fs::read_dir(&folder)
                .expect("list the folder")
                .next()
                .is_none(),
            "the probe left a file behind"
        );
        let error = StartError::from(DataFolderError::NoLinks {
            path: folder.clone(),
        });
        assert!(
            error.to_string().contains(&folder.display().to_string()),
            "{error}"
        );
        fs::remove_dir(&folder).expect("remove the probe folder");
    }

    /// Nobody is told that their drive makes no links because another program had the folder open.
    #[cfg(windows)]
    #[test]
    fn a_link_refused_while_the_folder_is_in_use_is_made_a_moment_later() {
        let folder = test_folder("sixstar-link-in-use");
        fs::create_dir_all(&folder).expect("create the probe folder");
        let in_use = std::cell::Cell::new(true);
        links_can_be_made_with(&folder, |source, second| {
            if in_use.replace(false) {
                return Err(io::Error::from_raw_os_error(32));
            }
            fs::hard_link(source, second)
        })
        .expect("the link is made at the second try");
        fs::remove_dir(&folder).expect("the probe left nothing behind");
    }

    /// A data folder on a drive without links is refused when the launcher claims it, before a
    /// lock file is made, and the sentence names the folder.
    #[test]
    fn a_folder_that_cannot_make_links_is_refused_when_the_launcher_claims_it() {
        let root = test_folder("sixstar-open-no-links");
        fs::create_dir_all(&root).expect("create the test folder");
        let folders = crate::engine::state::Folders {
            config: root.join("config-home"),
            data: root.join("data-home"),
        };
        let data = super::super::resolve(&folders.data);
        let mut state =
            crate::engine::state::State::open(folders.clone()).expect("open the folders");
        state.settings_mut().game_folder = Some(root.join("game"));
        state.settings_mut().game_exe = Some(root.join("game").join("game.exe"));
        let result = state.judge_with_links(|_, _| Err(io::ErrorKind::Unsupported.into()), true);
        drop(state);
        let error = result.expect_err("no links");
        let sentence = error.to_string();
        assert!(sentence.contains(&data.display().to_string()), "{sentence}");
        assert!(
            matches!(
                &error,
                StartError::DataFolder(DataFolderError::NoLinks { path }) if path == &data
            ),
            "{error:?}"
        );
        assert!(
            !folders.data.join(LOCK_FILE).exists(),
            "the refusal left a lock file in the data folder"
        );
        fs::remove_dir_all(&root).expect("remove the test folder");
    }

    /// A folder where links work is accepted, and one where every probe name is taken steps past
    /// them without opening anything.
    #[test]
    fn a_folder_that_makes_links_is_accepted_and_taken_names_are_stepped_past() {
        let folder = test_folder("sixstar-link-ok");
        fs::create_dir_all(&folder).expect("create the probe folder");
        links_can_be_made_with(&folder, |source, second| fs::hard_link(source, second))
            .expect("links can be made");
        assert!(
            fs::read_dir(&folder)
                .expect("list the folder")
                .next()
                .is_none(),
            "the probe left a file behind"
        );

        // A folder and a file with the first names: the probe steps past them, untouched.
        fs::create_dir_all(folder.join(".link-check-0.link")).expect("take the link name");
        fs::write(folder.join(".link-check-1"), "a person's file").expect("take the source name");
        links_can_be_made_with(&folder, |source, second| fs::hard_link(source, second))
            .expect("links can be made beside the taken names");
        let mut left: Vec<String> = fs::read_dir(&folder)
            .expect("list the folder")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        left.sort();
        assert_eq!(left, [".link-check-0.link", ".link-check-1"]);
        fs::remove_dir_all(&folder).expect("remove the probe folder");
    }

    /// A claim on `folder` whose window is on `front`, and the flag that says it is closing.
    #[cfg(any(target_os = "linux", windows))]
    fn answering(
        folder: &Path,
        front: impl Fn(Option<&str>) -> Option<bool> + Send + Sync + 'static,
    ) -> (ConfigClaim, Arc<AtomicBool>) {
        let closing = Arc::new(AtomicBool::new(false));
        let answering = Answering {
            closing: Arc::clone(&closing),
            front: Arc::new(front),
        };
        let claim = ConfigClaim::acquire(folder, Some(&answering)).expect("take the claim");
        (claim, closing)
    }

    /// Lets go of `claim` and of what it left in `folder`: on Windows its lock file.
    #[cfg(any(target_os = "linux", windows))]
    fn end(claim: ConfigClaim, folder: &Path) {
        drop(claim);
        drop(fs::remove_dir_all(folder));
    }

    /// A connection to the claim. The five seconds only keep a broken test short.
    #[cfg(target_os = "linux")]
    fn connect(folder: &Path) -> UnixStream {
        let address = claim_address(folder).expect("the address");
        let stream = UnixStream::connect_addr(&address).expect("connect");
        let short = Some(Duration::from_secs(5));
        stream.set_read_timeout(short).expect("a read timeout");
        stream.set_write_timeout(short).expect("a write timeout");
        stream
    }

    #[cfg(windows)]
    fn connect(folder: &Path) -> Asker {
        ask_front(folder, Duration::from_secs(5)).expect("connect")
    }

    #[cfg(target_os = "linux")]
    fn reads_wait(stream: &mut UnixStream, wait: bool) {
        stream.set_nonblocking(!wait).expect("set the wait");
    }

    /// Without a wait a read gets what has come already, which Windows hands over in a moment.
    #[cfg(windows)]
    fn reads_wait(asker: &mut Asker, wait: bool) {
        asker.wait = Duration::from_millis(if wait { 5000 } else { 5 });
    }

    /// A connection that says nothing: whether it still has its place is asked without waiting.
    #[cfg(any(target_os = "linux", windows))]
    fn silent(folder: &Path) -> Connection {
        let mut silent = connect(folder);
        reads_wait(&mut silent, false);
        silent
    }

    #[cfg(any(target_os = "linux", windows))]
    fn has_its_place(silent: &mut Connection) -> bool {
        silent.read(&mut [0]).is_err_and(|error| {
            matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            )
        })
    }

    /// What the other end answered on `talk`; `None` when it closed it without a word.
    #[cfg(any(target_os = "linux", windows))]
    fn heard_on(mut talk: Connection) -> Option<String> {
        let mut answer = [0; 16];
        let read = talk.read(&mut answer).ok()?;
        (read > 0).then(|| String::from_utf8_lossy(&answer[..read]).into_owned())
    }

    /// One raw question to the claim and its answer.
    #[cfg(any(target_os = "linux", windows))]
    fn converse(folder: &Path, bytes: &[u8]) -> Option<String> {
        let mut stream = connect(folder);
        drop(stream.write_all(bytes));
        heard_on(stream)
    }

    /// A claim whose queue is full because its window never answers does not hold the second
    /// start: it counts as nobody listening and returns at once.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_queue_on_a_silent_claim_does_not_hold_the_second_start() {
        let folder = test_folder("sixstar-full-queue");
        let claim = ConfigClaim::acquire(&folder, None).expect("the claim");
        let address = claim_address(&folder).expect("the address");
        let name = rustix::net::SocketAddrUnix::new_abstract_name(
            address.as_abstract_name().expect("an abstract name"),
        )
        .expect("the name");
        let flags = rustix::net::SocketFlags::NONBLOCK | rustix::net::SocketFlags::CLOEXEC;
        let mut queued = 0_usize;
        loop {
            let socket = rustix::net::socket_with(
                rustix::net::AddressFamily::UNIX,
                rustix::net::SocketType::STREAM,
                flags,
                None,
            )
            .expect("a socket");
            match rustix::net::connect(&socket, &name) {
                Ok(()) => queued += 1,
                Err(rustix::io::Errno::AGAIN) => break,
                Err(error) => panic!("a connection: {error:?}"),
            }
            // Measured 2026-12-31: a closed connection stays in the kernel's queue until accepted.
            drop(UnixStream::from(socket));
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let asking = folder.clone();
        thread::spawn(move || {
            let _ = sender.send(ask(&asking));
        });
        let answered = receiver
            .recv_timeout(Duration::from_secs(3))
            .expect("the second start was held by the full queue");
        assert!(!answered, "a claim without an answer answered");
        assert!(queued > 1, "the queue was not full");
        end(claim, &folder);
    }

    /// `front` reaches the window's own thread with its token, and is answered `yes`; once the
    /// window is closing, the answering thread alone answers `no` and the window is not asked.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn the_claim_answers_front_with_yes_and_no_by_its_flag() {
        let folder = test_folder("sixstar-answer");
        let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
        let calls = Arc::clone(&heard);
        let (claim, closing) = answering(&folder, move |token| {
            calls
                .lock()
                .expect("the calls")
                .push(token.map(str::to_owned));
            Some(true)
        });
        assert_eq!(converse(&folder, b"front\n").as_deref(), Some("yes\n"));
        assert_eq!(converse(&folder, b"front tok\n").as_deref(), Some("yes\n"));
        assert_eq!(
            *heard.lock().expect("the calls"),
            [None, Some("tok".to_owned())]
        );

        closing.store(true, Ordering::SeqCst);
        assert_eq!(converse(&folder, b"front\n").as_deref(), Some("no\n"));
        assert_eq!(heard.lock().expect("the calls").len(), 2);
        end(claim, &folder);

        let folder = test_folder("sixstar-answers-no");
        let (claim, _) = answering(&folder, |_| Some(false));
        assert_eq!(converse(&folder, b"front\n").as_deref(), Some("no\n"));
        end(claim, &folder);
        let folder = test_folder("sixstar-no-answer");
        let (claim, _) = answering(&folder, |_| None);
        assert_eq!(converse(&folder, b"front\n"), None);
        end(claim, &folder);
    }

    /// Anything but `front [token]` of at most 512 bytes, and a connection that says nothing for
    /// a second, gets no answer and the window is not asked. The test takes a second because the
    /// protocol's silence is one.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn a_malformed_long_or_silent_question_gets_no_answer() {
        let folder = test_folder("sixstar-questions");
        let heard = Arc::new(AtomicUsize::new(0));
        let calls = Arc::clone(&heard);
        let (claim, _) = answering(&folder, move |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            Some(true)
        });
        let too_long = format!("front {}\n", "t".repeat(506));
        assert_eq!(too_long.len(), 513);
        let bad: [&[u8]; 10] = [
            b"fron\n",
            b"frontx\n",
            b"front \n",
            b"front a b\n",
            b"front a\tb\n",
            b"front\r\n",
            too_long.as_bytes(),
            b"front@\n",
            b"front@ a\tb :0\n",
            b"front@ :0 x y z\n",
        ];
        for question in bad {
            assert_eq!(converse(&folder, question), None, "{question:?}");
        }
        assert_eq!(heard.load(Ordering::SeqCst), 0);
        let longest = format!("front {}\n", "t".repeat(505));
        assert_eq!(longest.len(), 512);
        assert_eq!(
            converse(&folder, longest.as_bytes()).as_deref(),
            Some("yes\n")
        );
        assert_eq!(heard.load(Ordering::SeqCst), 1);

        let started = Instant::now();
        let mut silent = silent(&folder);
        assert_eq!(converse(&folder, b"front\n").as_deref(), Some("yes\n"));
        assert!(
            has_its_place(&mut silent),
            "a silent connection held up another"
        );
        reads_wait(&mut silent, true);
        assert_eq!(heard_on(silent), None);
        assert!(started.elapsed() >= SECOND, "it had less than its second");
        assert!(started.elapsed() < Duration::from_secs(5), "it stayed");
        assert_eq!(heard.load(Ordering::SeqCst), 2);
        end(claim, &folder);
    }

    /// A hundred connections of 1 MB, closed at once and silent keep no second start from its
    /// answer: not one that comes last, and not one that asked among the silent ones while the
    /// window's thread was busy. The newest silent ones keep the sixteen places, and while they
    /// hold their ends the next window answers in the place of a window that closed.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn a_hundred_bad_connections_leave_the_window_answering() {
        let folder = test_folder("sixstar-flood");
        let busy = Arc::new(AtomicBool::new(false));
        let waits = Arc::clone(&busy);
        let (claim, _) = answering(&folder, move |_| {
            let end = Instant::now() + Duration::from_secs(5);
            while waits.load(Ordering::SeqCst) && Instant::now() < end {
                thread::sleep(Duration::from_millis(1));
            }
            Some(true)
        });
        thread::scope(|scope| {
            for _ in 0..33 {
                scope.spawn(|| drop(connect(&folder).write_all(&vec![b'x'; 1 << 20])));
                scope.spawn(|| drop(connect(&folder)));
            }
        });

        // On Windows one connection waits to be let in and the others come after it, so nobody
        // could join the flood while the window's thread is busy.
        busy.store(cfg!(target_os = "linux"), Ordering::SeqCst);
        let question = || {
            let mut talk = connect(&folder);
            talk.write_all(b"front\n").expect("ask");
            // An answer waits there only until sixteen newer connections came.
            #[cfg(windows)]
            let talk = heard_on(talk);
            talk
        };
        let first = question();
        let mut flood: Vec<Connection> = (0..17).map(|_| silent(&folder)).collect();
        let among = question();
        flood.extend((0..17).map(|_| silent(&folder)));
        busy.store(false, Ordering::SeqCst);
        assert!(ask(&folder), "the second start was not answered");
        // The second start took the sixteenth place and left it with its answer.
        let kept: Vec<bool> = flood.iter_mut().map(has_its_place).collect();
        let newest: Vec<bool> = (0..34).map(|at| at >= 19).collect();
        assert_eq!(kept, newest);
        #[cfg(target_os = "linux")]
        let (first, among) = (heard_on(first), heard_on(among));
        assert_eq!(first.as_deref(), Some("yes\n"));
        assert_eq!(among.as_deref(), Some("yes\n"));

        drop(claim);
        let (next, _) = answering(&folder, |_| Some(true));
        assert!(ask(&folder), "the next window did not answer");
        end(next, &folder);
        drop(flood);
    }
}
