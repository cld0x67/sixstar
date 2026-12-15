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
//!
//! A game started without the sandbox gets the desktop's own variables and the variables of its
//! start from the launcher's environment, and no other; a sandboxed game gets the same list of
//! variables of its start, beside the language and time zone.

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

/// Crosses from the launcher's own environment into a game with or without the sandbox. Exact
/// names only: a family such as `PROTON_` or `VK_` also matches the tokens of programs and
/// services that share the prefix.
#[cfg(target_os = "linux")]
pub(crate) const INHERITED: [&str; 16] = [
    "LANG",
    "LANGUAGE",
    "LC_ADDRESS",
    "LC_ALL",
    "LC_COLLATE",
    "LC_CTYPE",
    "LC_IDENTIFICATION",
    "LC_MEASUREMENT",
    "LC_MESSAGES",
    "LC_MONETARY",
    "LC_NAME",
    "LC_NUMERIC",
    "LC_PAPER",
    "LC_TELEPHONE",
    "LC_TIME",
    "TZ",
];

/// What a game started without the sandbox takes from the launcher's environment besides
/// [`INHERITED`]: the desktop's own, through which it opens its window, plays its sound and finds
/// the person's folders. Exact names only.
#[cfg(target_os = "linux")]
const DESKTOP: [&str; 11] = [
    "DBUS_SESSION_BUS_ADDRESS",
    "DISPLAY",
    "HOME",
    "LOGNAME",
    "PATH",
    "PULSE_RUNTIME_PATH",
    "PULSE_SERVER",
    "USER",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_RUNTIME_DIR",
];

/// What a description may set besides [`INHERITED`] and [`GIVEN_FAMILIES`].
#[cfg(target_os = "linux")]
const GIVEN: [&str; 14] = [
    "DRI_PRIME",
    "GAMEID",
    "PROTONPATH",
    // The paths the batch file that starts larp reads: its own bytes reach `cmd` in another
    // code page than UTF-8 (measured 2026-12-13, GE-Proton11-17).
    "SIXSTAR_GAME",
    "SIXSTAR_LARP",
    "SIXSTAR_LOG",
    "STORE",
    "TMPDIR",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    // On the table of settings without a family below: Wine's Wayland driver, and Mesa's own
    // spelling.
    "WAYLANDDRV_RAWINPUT",
    "radv_disable_dcc_stores",
];

/// The settings of larp, Proton, umu, Wine and the graphics drivers.
#[cfg(target_os = "linux")]
const GIVEN_FAMILIES: [&str; 16] = [
    "ACO_",
    "AMD_",
    "DXVK_",
    "LARP_",
    "MESA_",
    "PRESSURE_VESSEL_",
    "PROTON_",
    "RADV_",
    "SDL_",
    "STEAM_COMPAT_",
    "UMU_",
    "VK_",
    "VKD3D_",
    "WINE",
    "__GL_",
    "__NV_",
];

/// Whether a game may be given a variable named `name` by its start.
#[cfg(target_os = "linux")]
pub(crate) fn may_be_given(name: &OsStr) -> bool {
    let Some(text) = name.to_str() else {
        return false;
    };
    INHERITED.contains(&text)
        || GIVEN.contains(&text)
        || GIVEN_FAMILIES.iter().any(|family| text.starts_with(family))
            // A `=` would set another variable than the list was asked about.
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// The environment of a game started without the sandbox: the desktop's variables and
/// [`INHERITED`] from the launcher's own environment `launcher`, and `start`'s variables over
/// them, which must be on the list the game may be given.
///
/// # Errors
///
/// The name of a variable of `start` the game may not be given.
#[cfg(target_os = "linux")]
pub(crate) fn without_sandbox(
    launcher: &BTreeMap<OsString, OsString>,
    start: &BTreeMap<OsString, OsString>,
) -> Result<BTreeMap<OsString, OsString>, OsString> {
    let mut environment: BTreeMap<OsString, OsString> = launcher
        .iter()
        .filter(|(name, _)| {
            name.to_str()
                .is_some_and(|text| DESKTOP.contains(&text) || INHERITED.contains(&text))
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    for (name, value) in start {
        if !may_be_given(name) {
            return Err(name.clone());
        }
        environment.insert(name.clone(), value.clone());
    }
    Ok(environment)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn variables(pairs: &[(&str, &str)]) -> BTreeMap<OsString, OsString> {
        pairs
            .iter()
            .map(|&(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
    }

    #[test]
    fn a_start_without_sandbox_gets_the_desktops_and_its_own_variables_alone() {
        let launcher = variables(&[
            ("HOME", "/home/person"),
            ("PATH", "/usr/bin:/bin"),
            ("USER", "person"),
            ("LOGNAME", "person"),
            ("DISPLAY", ":0"),
            ("WAYLAND_DISPLAY", "wayland-0"),
            ("XAUTHORITY", "/run/user/1000/xauth"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
            ("PULSE_SERVER", "unix:/run/user/1000/pulse/native"),
            ("PULSE_RUNTIME_PATH", "/run/user/1000/pulse"),
            ("LANG", "de_DE.UTF-8"),
            ("LC_TIME", "de_DE.UTF-8"),
            ("TZ", ":Europe/Berlin"),
            ("PROTON_ENABLE_HDR", "1"),
            (
                "VK_ICD_FILENAMES",
                "/usr/share/vulkan/icd.d/radeon_icd.json",
            ),
            ("LARP_INPUT_SCRIPT", "Z:\\route.txt"),
            ("DXVK_HUD", "fps"),
            ("LD_PRELOAD", "/tmp/x.so"),
            ("API_TOKEN", "a secret"),
            ("", "no name"),
        ]);
        let start = variables(&[
            ("LARP_FRAME_RATE", "40"),
            ("PROTON_ENABLE_HDR", "0"),
            // A variable of the start wins over the launcher's own.
            ("LANG", "en_GB.UTF-8"),
        ]);
        let environment = without_sandbox(&launcher, &start).expect("the environment");
        let expected = variables(&[
            ("HOME", "/home/person"),
            ("PATH", "/usr/bin:/bin"),
            ("USER", "person"),
            ("LOGNAME", "person"),
            ("DISPLAY", ":0"),
            ("WAYLAND_DISPLAY", "wayland-0"),
            ("XAUTHORITY", "/run/user/1000/xauth"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
            ("PULSE_SERVER", "unix:/run/user/1000/pulse/native"),
            ("PULSE_RUNTIME_PATH", "/run/user/1000/pulse"),
            ("LC_TIME", "de_DE.UTF-8"),
            ("TZ", ":Europe/Berlin"),
            ("LARP_FRAME_RATE", "40"),
            ("PROTON_ENABLE_HDR", "0"),
            ("LANG", "en_GB.UTF-8"),
        ]);
        assert_eq!(environment, expected);
        for name in [
            "VK_ICD_FILENAMES",
            "LARP_INPUT_SCRIPT",
            "DXVK_HUD",
            "LD_PRELOAD",
            "API_TOKEN",
        ] {
            assert!(
                !environment.contains_key(OsStr::new(name)),
                "{name} crossed"
            );
        }
    }

    #[test]
    fn a_start_variable_off_the_list_is_refused_with_its_name() {
        let launcher = variables(&[("HOME", "/home/person")]);
        for (name, expected) in [
            ("LD_PRELOAD", "LD_PRELOAD"),
            ("PROTONMAIL_PASSWORD", "PROTONMAIL_PASSWORD"),
            ("LARP_A=B", "LARP_A=B"),
            ("LARP_\u{e9}", "LARP_\u{e9}"),
            ("SIXSTAR_OTHER", "SIXSTAR_OTHER"),
            ("lowercase", "lowercase"),
        ] {
            let start = variables(&[(name, "x")]);
            assert_eq!(
                without_sandbox(&launcher, &start),
                Err(OsString::from(expected))
            );
        }
        let allowed = without_sandbox(
            &launcher,
            &variables(&[("SIXSTAR_LARP", "Z:\\larp.exe"), ("LARP_FRAME_RATE", "60")]),
        )
        .expect("variables on the list");
        assert_eq!(
            allowed,
            variables(&[
                ("HOME", "/home/person"),
                ("SIXSTAR_LARP", "Z:\\larp.exe"),
                ("LARP_FRAME_RATE", "60"),
            ])
        );
    }

    #[test]
    fn an_empty_or_missing_desktop_variable_crosses_as_it_is() {
        let launcher = variables(&[("DISPLAY", ""), ("LANG", "C")]);
        let environment = without_sandbox(&launcher, &BTreeMap::new()).expect("the environment");
        assert_eq!(environment, variables(&[("DISPLAY", ""), ("LANG", "C")]));
        assert!(!environment.contains_key(OsStr::new("WAYLAND_DISPLAY")));
    }
}
