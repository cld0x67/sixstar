//! The environment for a program the launcher starts outside the sandbox.
//!
//! The launcher's own environment may hold what an AppImage put there: the runtime of another
//! AppImage the launcher was started from, or a tool that starts AppImages, such as
//! AppImageLauncher, which also preloads a library of its own. A program of the system must not
//! inherit that:
//!
//! ```no_run
//! # use std::process::Command;
//! use sixstar::engine::host_environment;
//!
//! Command::new("pactl")
//!     .env_clear()
//!     .envs(host_environment::current())
//!     .status()?;
//! # Ok::<(), std::io::Error>(())
//! ```

use std::collections::BTreeMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// What a runtime or a tool that starts AppImages tells the program about the AppImage.
const ABOUT_THE_APPIMAGE: [&str; 10] = [
    "APPDIR",
    "APPIMAGE",
    "APPOFFSET",
    "ARGV0",
    "DESKTOPINTEGRATION",
    "OWD",
    "REDIRECT_APPIMAGE",
    "TARGET_APPIMAGE",
    "URUNTIME",
    "URUNTIME_DIR",
];

/// The library AppImageLauncher 2 preloads in place of any other, so that the program's
/// `/proc/self/exe` names the AppImage. A program of the system would take the AppImage for itself.
const LAUNCHER_LIBRARY: &str = "libbinfmt-bypass-preload.so";

/// The variables the runtime points at a folder beside the AppImage when the person made one, and
/// the ending of that folder's name. It keeps the earlier value under `REAL_` and the name.
const PORTABLE: [(&str, &str); 4] = [
    ("HOME", ".home"),
    ("XDG_CACHE_HOME", ".cache"),
    ("XDG_CONFIG_HOME", ".config"),
    ("XDG_DATA_HOME", ".share"),
];

/// The launcher's environment without the AppImage's part in it.
pub fn current() -> BTreeMap<OsString, OsString> {
    cleaned(env::vars_os())
}

/// `variables` without the AppImage's part in them: its own variables, each entry of a path list
/// that lies inside it, its portable folders and the library preloaded for it.
pub fn cleaned(
    variables: impl IntoIterator<Item = (OsString, OsString)>,
) -> BTreeMap<OsString, OsString> {
    let mut variables: BTreeMap<_, _> = variables.into_iter().collect();

    if let Some(image) = variables.get(OsStr::new("APPIMAGE")).cloned() {
        for (name, ending) in PORTABLE {
            let mut folder = image.clone();
            folder.push(ending);
            if variables.get(OsStr::new(name)) == Some(&folder)
                && let Some(real) = variables.remove(OsStr::new(&format!("REAL_{name}")))
            {
                variables.insert(name.into(), real);
            }
        }
    }

    let contents = variables.remove(OsStr::new("APPDIR")).map(PathBuf::from);
    for name in ABOUT_THE_APPIMAGE {
        variables.remove(OsStr::new(name));
    }
    let preload = OsStr::new("LD_PRELOAD");
    if variables
        .get(preload)
        .is_some_and(|library| Path::new(library).file_name() == Some(OsStr::new(LAUNCHER_LIBRARY)))
    {
        variables.remove(preload);
    }
    // An empty or a root `APPDIR` would take every path with it.
    if let Some(contents) = contents.filter(|path| path.is_absolute() && path.parent().is_some()) {
        variables.retain(|_, value| keep_outside(value, &contents));
    }
    variables
}

/// Takes the entries inside `folder` out of a path list. False when none is left.
fn keep_outside(list: &mut OsString, folder: &Path) -> bool {
    let outside = |path: &PathBuf| !path.starts_with(folder);
    if env::split_paths(list).all(|path| outside(&path)) {
        return true;
    }
    let kept = env::join_paths(env::split_paths(list).filter(outside))
        .expect("an entry of a split list holds no separator");
    *list = kept;
    !list.is_empty()
}
