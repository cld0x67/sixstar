//! Decides which variables the game gets.

use std::collections::BTreeMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;

use super::{Error, Sandbox};

/// Crosses from the launcher's own environment. Exact names only: a family such as `PROTON_` or
/// `VK_` also matches the tokens of programs and services that share the prefix.
const INHERITED: [&str; 16] = [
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

/// What a description may set besides [`INHERITED`] and [`GIVEN_FAMILIES`].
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

/// Set unless the description says otherwise: umu tries to update its runtime and Wine looks for an
/// X11 server on their own.
const DEFAULTS: [(&str, &str); 2] = [("PROTON_ENABLE_WAYLAND", "1"), ("UMU_RUNTIME_UPDATE", "0")];

/// The variables that cross into the sandbox, besides the ones its own layout decides.
pub(super) fn build(sandbox: &Sandbox) -> Result<BTreeMap<OsString, OsString>, Error> {
    let mut environment: BTreeMap<_, _> = DEFAULTS
        .into_iter()
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
    environment.extend(
        INHERITED
            .into_iter()
            .filter_map(|name| Some((name.into(), env::var_os(name)?))),
    );
    for (name, value) in &sandbox.environment {
        if !may_be_given(name) {
            return Err(Error::Variable(name.clone()));
        }
        environment.insert(name.clone(), value.clone());
    }
    Ok(environment)
}

fn may_be_given(name: &OsStr) -> bool {
    let Some(text) = name.to_str() else {
        return false;
    };
    INHERITED.contains(&text)
        || GIVEN.contains(&text)
        || GIVEN_FAMILIES.iter().any(|family| text.starts_with(family))
            // A `=` would set another variable than the one the list was asked about.
            && name
                .as_bytes()
                .iter()
                .all(|&byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_names_and_whole_families_may_be_given() {
        let given = [
            "LC_TIME",
            "STORE",
            "WINEPREFIX",
            "LARP_GAME_DIR",
            "__GL_SHADER_DISK_CACHE",
            "SIXSTAR_LARP",
            "radv_disable_dcc_stores",
        ];
        let refused = [
            "",
            "HOME",
            "PATH",
            "LD_PRELOAD",
            "LC_TOKEN",
            "STORE_KEY",
            "PROTONMAIL_PASSWORD",
            "MY_LARP_SETTING",
            "larp_game_dir",
            "SIXSTAR_OTHER",
            "radv_debug",
            "LARP_A=B",
            "LARP_\u{e9}",
        ];
        for name in given {
            assert!(may_be_given(name.as_ref()), "{name}");
        }
        for name in refused {
            assert!(!may_be_given(name.as_ref()), "{name}");
        }
        assert!(!may_be_given(OsStr::from_bytes(b"LARP_\xff")));
    }
}
