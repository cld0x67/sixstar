//! The game's Windows folder (the prefix): made by Proton in the sandbox, then given larp's two
//! settings and Microsoft's shader compiler.
//!
//! The prefix holds none of the game's saves, settings or shader caches: those lie beside it. So a
//! prefix that was never finished is made again from nothing, and the mark that it was finished is
//! the last thing written.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use aws_lc_rs::digest;
use rustix::process::{Pid, Signal, kill_process_group};

use super::inside::Folder;
use super::{Ready, SetupError, on_disk};
use crate::engine::fetch::{Cancel, Sha256};
use crate::engine::host_environment;
use crate::engine::sandbox::{self, Sandbox};

pub(super) const FOLDER: &str = "prefix";
/// Lies in the prefix and names the Proton that last made or updated it.
const MARK: &str = ".sixstar-made";
/// Proton's own name for the prefix inside the folder: a link to the folder itself when umu made
/// it, a folder in it otherwise.
const WINE_FOLDER: &str = "pfx";
const SYSTEM32: &str = "drive_c/windows/system32";
pub(super) const SHADER_COMPILER: &str = "d3dcompiler_47.dll";
const USER_REGISTRY: &str = "user.reg";
/// Far above what a new prefix's `user.reg` takes (about 40 KB, measured 2026-12-13).
const REGISTRY_LIMIT: u64 = 64 << 20;
const COMPILER_LIMIT: u64 = 64 << 20;
/// Proton makes a prefix in well under a minute; one that takes this long has hung.
const PATIENCE: Duration = Duration::from_secs(300);
/// The lines of Proton's output that a failure carries.
const LAST_LINES: usize = 20;

/// larp's two settings, as Wine's `reg import` takes them: Windows 11 for `larp.exe`, which FSR's
/// frame generation needs, and the shader compiler from the prefix before Wine's own.
pub(super) const SETTINGS: &str = "Windows Registry Editor Version 5.00\r\n\
\r\n\
[HKEY_CURRENT_USER\\Software\\Wine\\AppDefaults\\larp.exe]\r\n\
\"Version\"=\"win11\"\r\n\
\r\n\
[HKEY_CURRENT_USER\\Software\\Wine\\DllOverrides]\r\n\
\"d3dcompiler_47\"=\"native\"\r\n";

/// [`SETTINGS`] as a `.reg` file of this version is written: UTF-16 with its byte order mark.
pub(super) fn settings_file() -> Vec<u8> {
    let mut file = vec![0xff, 0xfe];
    file.extend(SETTINGS.encode_utf16().flat_map(u16::to_le_bytes));
    file
}

/// The two settings as `user.reg` holds them: key, value name, value.
const VALUES: [(&str, &str, &str); 2] = [
    ("Software\\Wine\\AppDefaults\\larp.exe", "Version", "win11"),
    ("Software\\Wine\\DllOverrides", "d3dcompiler_47", "native"),
];

/// What a prefix still needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Need {
    Nothing,
    /// The shader compiler is missing or was changed.
    Compiler,
    /// Proton has to run in it: it is another Proton than last time, or a setting is missing.
    Update,
    /// It was never finished.
    Making,
}

/// Looks at the prefix without changing it.
pub(super) fn need(game: &Folder, proton: &Path, compiler: Sha256) -> Need {
    let Ok(Some(prefix)) = game.existing(Path::new(FOLDER)) else {
        return Need::Making;
    };
    let Ok(Some(mark)) = prefix.read(Path::new(MARK), 4096) else {
        return Need::Making;
    };
    // A link or a file where a folder of Wine's belongs: something else than Proton changed it.
    let Some(wine) = wine_folder(&prefix).ok().flatten() else {
        return Need::Making;
    };
    let Ok(Some(system32)) = wine.existing(Path::new(SYSTEM32)) else {
        return Need::Making;
    };
    let settings = wine
        .read(Path::new(USER_REGISTRY), REGISTRY_LIMIT)
        .ok()
        .flatten()
        .is_some_and(|registry| holds_settings(&String::from_utf8_lossy(&registry)));
    if mark != proton.as_os_str().as_bytes() || !settings {
        return Need::Update;
    }
    let compiler_there = system32
        .read(Path::new(SHADER_COMPILER), COMPILER_LIMIT)
        .ok()
        .flatten()
        .is_some_and(|bytes| has_sha256(&bytes, compiler));
    if compiler_there {
        Need::Nothing
    } else {
        Need::Compiler
    }
}

/// Brings the prefix to what [`need`] asks for.
pub(super) fn make(
    need: Need,
    ready: &Ready,
    sandbox: &Sandbox,
    log: &Path,
    compiler: &Path,
    cancel: &Cancel,
) -> Result<(), SetupError> {
    let game = Folder::open(&ready.game).map_err(|source| on_disk(&ready.game, source))?;
    if need == Need::Making {
        let prefix = game.path().join(FOLDER);
        match fs::remove_dir_all(&prefix) {
            Err(source) if source.kind() != io::ErrorKind::NotFound => {
                return Err(on_disk(&prefix, source));
            }
            Ok(()) | Err(_) => {}
        }
    }
    if matches!(need, Need::Making | Need::Update) {
        run(sandbox, log, cancel)?;
    }
    let prefix = game
        .existing(Path::new(FOLDER))
        .ok()
        .flatten()
        .ok_or_else(|| proton_failed(log, None))?;
    let wine = wine_folder(&prefix)
        .ok()
        .flatten()
        .ok_or_else(|| proton_failed(log, None))?;
    let registry = wine
        .read(Path::new(USER_REGISTRY), REGISTRY_LIMIT)
        .map_err(|source| on_disk(&wine.path().join(USER_REGISTRY), source))?;
    if !registry.is_some_and(|registry| holds_settings(&String::from_utf8_lossy(&registry))) {
        return Err(proton_failed(log, None));
    }
    let system32 = wine
        .existing(Path::new(SYSTEM32))
        .ok()
        .flatten()
        .ok_or_else(|| proton_failed(log, None))?;
    let mut source = File::open(compiler).map_err(|source| on_disk(compiler, source))?;
    // The prefix's own file can be a link into Proton's folder: it is replaced, never written
    // through.
    system32
        .replace_file(SHADER_COMPILER, &mut source)
        .map_err(|source| on_disk(&system32.path().join(SHADER_COMPILER), source))?;
    system32
        .sync()
        .map_err(|source| on_disk(system32.path(), source))?;
    let mut proton = ready.proton.as_os_str().as_bytes();
    prefix
        .replace_file(MARK, &mut proton)
        .and_then(|()| prefix.sync())
        .map_err(|source| on_disk(&prefix.path().join(MARK), source))
}

/// The folder that holds `drive_c` and the registry.
fn wine_folder(prefix: &Folder) -> io::Result<Option<Folder>> {
    match prefix.read_link(WINE_FOLDER)? {
        Some(target) if target == Path::new(".") => prefix.try_clone().map(Some),
        Some(_) => Ok(None),
        None => prefix.existing(Path::new(WINE_FOLDER)),
    }
}

/// Starts Proton in the sandbox and waits until it is done, a cancel ending it at once.
fn run(sandbox: &Sandbox, log: &Path, cancel: &Cancel) -> Result<(), SetupError> {
    run_for(sandbox, log, cancel, Some(PATIENCE))
}

/// Starts a window of Proton's in the sandbox and waits until the person closes it, a cancel
/// ending it at once.
pub(super) fn run_until_closed(
    sandbox: &Sandbox,
    log: &Path,
    cancel: &Cancel,
) -> Result<(), SetupError> {
    run_for(sandbox, log, cancel, None)
}

/// Starts a window of Proton's without the sandbox, as a game started without it runs: only the
/// desktop's environment and the setup's own variables reach it. Waits until the person closes it,
/// a cancel ending it at once.
pub(super) fn run_until_closed_plain(
    program: &Path,
    arguments: &[OsString],
    folder: &Path,
    environment: &[(OsString, OsString)],
    log: &Path,
    cancel: &Cancel,
) -> Result<(), SetupError> {
    let given: BTreeMap<OsString, OsString> = environment.iter().cloned().collect();
    let environment = host_environment::without_sandbox(
        &host_environment::current(),
        &given,
        crate::engine::list::Overrides::strict(),
    )
    .map_err(sandbox::Error::Variable)?;
    let output = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(log)
        .map_err(|source| on_disk(log, source))?;
    let errors = output.try_clone().map_err(|source| on_disk(log, source))?;
    let mut child = Command::new(program)
        .args(arguments)
        .env_clear()
        .envs(&environment)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(errors)
        .process_group(0)
        .spawn()
        .map_err(|source| SetupError::File {
            path: program.to_owned(),
            source,
        })?;
    loop {
        if let Some(status) = child.try_wait().map_err(|source| on_disk(log, source))? {
            return if status.success() {
                Ok(())
            } else {
                Err(proton_failed(log, status.code()))
            };
        }
        if cancel.is_cancelled() {
            let group = Pid::from_child(&child);
            let _signalled = kill_process_group(group, Signal::KILL);
            let _waited = child.wait();
            return Err(SetupError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Runs the sandbox's program to its end; `patience` bounds a program that opens no window.
fn run_for(
    sandbox: &Sandbox,
    log: &Path,
    cancel: &Cancel,
    patience: Option<Duration>,
) -> Result<(), SetupError> {
    let output = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(log)
        .map_err(|source| on_disk(log, source))?;
    let running = sandbox.start(output)?;
    let started = Instant::now();
    let status = loop {
        if let Some(ended) = running.try_wait() {
            break ended.map_err(|source| on_disk(log, source))?;
        }
        let hung = patience.is_some_and(|patience| started.elapsed() > patience);
        if cancel.is_cancelled() || hung {
            running.stop().map_err(|source| on_disk(log, source))?;
            drop(running.wait());
            if cancel.is_cancelled() {
                return Err(SetupError::Cancelled);
            }
            return Err(proton_failed(log, None));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if status.success() {
        Ok(())
    } else {
        Err(proton_failed(log, status.code()))
    }
}

fn proton_failed(log: &Path, status: Option<i32>) -> SetupError {
    SetupError::ProtonFailed {
        log: log.to_owned(),
        status,
        last_lines: last_lines(log),
    }
}

/// The last lines of the log, read from at most its last 64 KB.
fn last_lines(log: &Path) -> Vec<String> {
    let Ok(mut file) = File::open(log) else {
        return Vec::new();
    };
    let length = file.metadata().map_or(0, |metadata| metadata.len());
    if file
        .seek(SeekFrom::Start(length.saturating_sub(64 << 10)))
        .is_err()
    {
        return Vec::new();
    }
    let lines: Vec<String> = BufReader::new(file)
        .split(b'\n')
        .map_while(Result::ok)
        .map(|line| String::from_utf8_lossy(&line).trim_end().to_owned())
        .filter(|line| !line.is_empty())
        .collect();
    lines[lines.len().saturating_sub(LAST_LINES)..].to_vec()
}

/// Whether the registry, as Wine writes `user.reg`, holds both settings.
pub(super) fn holds_settings(registry: &str) -> bool {
    VALUES.iter().all(|&(key, name, value)| {
        let mut in_key = false;
        registry.lines().any(|line| {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix('[') {
                in_key = rest.split_once(']').is_some_and(|(found, _)| {
                    found.replace("\\\\", "\\").eq_ignore_ascii_case(key)
                });
                return false;
            }
            in_key
                && line.split_once('=').is_some_and(|(found, found_value)| {
                    found.eq_ignore_ascii_case(&format!("\"{name}\""))
                        && found_value == format!("\"{value}\"")
                })
        })
    })
}

/// Whether the bytes have this SHA-256.
fn has_sha256(bytes: &[u8], expected: Sha256) -> bool {
    let digest = digest::digest(&digest::SHA256, bytes);
    let found: String = digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    found == expected.to_string()
}

/// The path as Wine shows it on drive `Z:`, when it is Unicode.
pub(crate) fn windows_path(path: &Path) -> Option<OsString> {
    let text = path.to_str()?;
    Some(format!("Z:{}", text.replace('/', "\\")).into())
}

pub(super) fn path_of(game: &Path) -> PathBuf {
    game.join(FOLDER)
}
