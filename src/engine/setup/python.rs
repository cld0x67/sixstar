//! umu is a Python program: the `python3` that the sandbox finds has to be new enough for it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustix::fs::{Access, access};

use super::SetupError;
use crate::engine::sandbox::PROGRAM_FOLDERS;

/// The folders of the sandbox's `PATH`, in its order, where umu's `/usr/bin/env python3` looks.
pub(super) const FOLDERS: [&str; 5] = PROGRAM_FOLDERS;

/// The oldest Python that umu 1.4.4 takes (`requires-python` in its `pyproject.toml`).
const OLDEST: (u32, u32) = (3, 10);

/// Refuses a system whose first `python3` along the folders that may be run, the one `env` starts,
/// is missing, does not run, or is older than umu needs.
pub(super) fn check(folders: &[PathBuf]) -> Result<(), SetupError> {
    let Some(python) = folders
        .iter()
        .map(|folder| folder.join("python3"))
        .find(|path| path.is_file() && access(path, Access::EXEC_OK).is_ok())
    else {
        return Err(SetupError::NoPython { found: None });
    };
    match version_of(&python) {
        Some(version) if version >= OLDEST => Ok(()),
        found => Err(SetupError::NoPython {
            found: found.map(|(major, minor)| format!("{major}.{minor}")),
        }),
    }
}

/// The version that the program says it is, or nothing when it does not run or says something
/// else.
fn version_of(python: &Path) -> Option<(u32, u32)> {
    let output = Command::new(python)
        .args(["-I", "-c", "import sys; print(*sys.version_info[:2])"])
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let (major, minor) = text.trim().split_once(' ')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}
