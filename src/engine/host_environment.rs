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
//! A game started without the sandbox gets the variables of its start and, from the launcher's
//! environment, the desktop's own and the ones `INHERITED` lists, and no other; a sandboxed game
//! gets the same list of variables of its start, beside the ones `INHERITED` lists. The two
//! pad-hiding lists cross only while Steam's flag `SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD`
//! says Steam Input is on.

use std::collections::BTreeMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The variable AppImageLauncher's bypass sets to the AppImage it copied into memory. Its shim
/// answers `readlink` on `/proc/self/exe` with this path.
pub(crate) const REDIRECT_APPIMAGE: &str = "REDIRECT_APPIMAGE";

/// What a runtime or a tool that starts AppImages tells the program about the AppImage.
const ABOUT_THE_APPIMAGE: [&str; 10] = [
    "APPDIR",
    "APPIMAGE",
    "APPOFFSET",
    "ARGV0",
    "DESKTOPINTEGRATION",
    "OWD",
    REDIRECT_APPIMAGE,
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

/// Steam's flag that Steam Input is on. Its value says on by Proton's own rule: present,
/// non-empty and not `0`.
#[cfg(target_os = "linux")]
pub(crate) const STEAM_INPUT_FLAG: &str = "SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD";

/// The two lists through which Steam Input hides the real pad. They cross from the launcher's
/// environment only while [`STEAM_INPUT_FLAG`] says Steam Input is on: without Steam Input,
/// Proton's Wayland driver drops its virtual pad, and a list that still reached the game would
/// hide the real one too.
#[cfg(target_os = "linux")]
const STEAM_PAD_LISTS: [&str; 2] = [
    "SDL_GAMECONTROLLER_IGNORE_DEVICES",
    "SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT",
];

/// Crosses from the launcher's own environment into a game with or without the sandbox. Exact
/// names only: a family such as `PROTON_` or `VK_` also matches the tokens of programs and
/// services that share the prefix.
#[cfg(target_os = "linux")]
pub(crate) const INHERITED: [&str; 19] = [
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
    STEAM_INPUT_FLAG,
    STEAM_PAD_LISTS[0],
    STEAM_PAD_LISTS[1],
    "TZ",
];

/// Whether Steam's flag in the launcher's environment says Steam Input is on: present, non-empty
/// and not `0`, Proton's own rule.
#[cfg(target_os = "linux")]
fn steam_input_is_on(flag: Option<&OsStr>) -> bool {
    flag.is_some_and(|value| !value.is_empty() && value != OsStr::new("0"))
}

/// Whether the launcher's variable `name` crosses into a game whose launcher holds `flag` for
/// Steam's flag. The two pad-hiding lists cross only while the flag says Steam Input is on.
#[cfg(target_os = "linux")]
pub(crate) fn inherited_crosses(name: &str, flag: Option<&OsStr>) -> bool {
    INHERITED.contains(&name) && (!STEAM_PAD_LISTS.contains(&name) || steam_input_is_on(flag))
}

/// Whether one of Steam's two pad-hiding lists crosses from the launcher's environment
/// `launcher` into the game with something in it, which only a start from Steam with Steam Input
/// on sends.
#[cfg(target_os = "linux")]
pub(crate) fn steam_list_crosses(launcher: &BTreeMap<OsString, OsString>) -> bool {
    let flag = launcher
        .get(OsStr::new(STEAM_INPUT_FLAG))
        .map(OsString::as_os_str);
    STEAM_PAD_LISTS.into_iter().any(|name| {
        inherited_crosses(name, flag)
            && launcher
                .get(OsStr::new(name))
                .is_some_and(|list| !list.is_empty())
    })
}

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
    let steam_flag = launcher
        .get(OsStr::new(STEAM_INPUT_FLAG))
        .map(OsString::as_os_str);
    let mut environment: BTreeMap<OsString, OsString> = launcher
        .iter()
        .filter(|(name, _)| {
            name.to_str()
                .is_some_and(|text| DESKTOP.contains(&text) || inherited_crosses(text, steam_flag))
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

    #[test]
    fn steams_pad_hiding_variables_cross_without_the_sandbox() {
        let launcher = variables(&[
            ("HOME", "/home/person"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
            ("SDL_VIDEODRIVER", "wayland"),
            (
                "SDL_GAMECONTROLLERCONFIG",
                "03000000000000000000000000000000,pad,a:b0,",
            ),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXTRA", "0x1234/0x5678"),
        ]);
        let crossed = variables(&[
            ("HOME", "/home/person"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
        ]);
        let environment = without_sandbox(&launcher, &BTreeMap::new()).expect("the environment");
        assert_eq!(environment, crossed);
        for (name, value) in [
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "0"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x1234/0x5678"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x9abc/0xdef0"),
        ] {
            let mut expected = crossed.clone();
            expected.insert(name.into(), value.into());
            let environment =
                without_sandbox(&launcher, &variables(&[(name, value)])).expect("the environment");
            assert_eq!(environment, expected, "{name}");
        }
        let one = variables(&[
            ("HOME", "/home/person"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
        ]);
        let environment = without_sandbox(&one, &BTreeMap::new()).expect("the environment");
        assert_eq!(
            environment,
            variables(&[
                ("HOME", "/home/person"),
                ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
                ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
            ])
        );
        let flag_only = variables(&[
            ("HOME", "/home/person"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
        ]);
        let environment = without_sandbox(&flag_only, &BTreeMap::new()).expect("the environment");
        assert_eq!(environment, flag_only);
        let one_except = variables(&[
            ("HOME", "/home/person"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
        ]);
        let environment = without_sandbox(&one_except, &BTreeMap::new()).expect("the environment");
        assert_eq!(environment, one_except);
        let environment =
            without_sandbox(&variables(&[("HOME", "/home/person")]), &BTreeMap::new())
                .expect("the environment");
        assert_eq!(environment, variables(&[("HOME", "/home/person")]));
        let empty = variables(&[
            ("HOME", "/home/person"),
            ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", ""),
        ]);
        let environment = without_sandbox(&empty, &BTreeMap::new()).expect("the environment");
        assert_eq!(environment, empty);
    }

    #[test]
    fn steams_pad_hiding_lists_stay_out_without_the_flag() {
        let lists = [
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea"),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x28de/0x11ff"),
        ];
        let bare = variables(&[("HOME", "/home/person"), lists[0], lists[1]]);
        let environment = without_sandbox(&bare, &BTreeMap::new()).expect("the environment");
        assert_eq!(environment, variables(&[("HOME", "/home/person")]));
        for flag in ["0", ""] {
            let launcher = variables(&[
                ("HOME", "/home/person"),
                ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", flag),
                lists[0],
                lists[1],
            ]);
            let environment =
                without_sandbox(&launcher, &BTreeMap::new()).expect("the environment");
            assert_eq!(
                environment,
                variables(&[
                    ("HOME", "/home/person"),
                    ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", flag),
                ]),
                "{flag:?}"
            );
        }
        for flag in ["1", "false"] {
            let launcher = variables(&[
                ("HOME", "/home/person"),
                ("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", flag),
                lists[0],
                lists[1],
            ]);
            let environment =
                without_sandbox(&launcher, &BTreeMap::new()).expect("the environment");
            assert_eq!(environment, launcher, "{flag:?}");
        }
    }
}
