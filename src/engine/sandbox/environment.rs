//! Decides which variables the game gets.

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;

use super::{Error, Sandbox};
use crate::engine::host_environment::{
    INHERITED, STEAM_INPUT_FLAG, inherited_crosses, layout_owned,
};

/// Set unless the description says otherwise: umu tries to update its runtime and Wine looks for an
/// X11 server on their own.
const DEFAULTS: [(&str, &str); 2] = [("PROTON_ENABLE_WAYLAND", "1"), ("UMU_RUNTIME_UPDATE", "0")];

/// The variables that cross into the sandbox, besides the ones its own layout decides. With the
/// lists off, any storable name the start carries crosses except those the sandbox layout and the
/// sound set themselves.
pub(super) fn build(sandbox: &Sandbox) -> Result<BTreeMap<OsString, OsString>, Error> {
    let overrides = sandbox.overrides;
    let mut environment: BTreeMap<_, _> = DEFAULTS
        .into_iter()
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
    let steam_flag = env::var_os(STEAM_INPUT_FLAG);
    environment.extend(
        INHERITED
            .into_iter()
            .filter(|name| inherited_crosses(name, steam_flag.as_deref()))
            .filter_map(|name| Some((name.into(), env::var_os(name)?))),
    );
    for (name, value) in &sandbox.environment {
        if !overrides.may_be_given(name) {
            return Err(Error::Variable(name.clone()));
        }
        if overrides.lists_off() && layout_owned(name) {
            continue;
        }
        environment.insert(name.clone(), value.clone());
    }
    Ok(environment)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    use crate::engine::list::{Engine, Overrides};
    use crate::engine::state::Settings;

    fn overrides(over: impl FnOnce(&mut Settings)) -> Overrides {
        let mut settings = Settings::default();
        over(&mut settings);
        Overrides::of(&settings)
    }

    #[test]
    fn only_listed_names_and_whole_families_may_be_given() {
        let strict = overrides(|_| {});
        let given = [
            "LC_TIME",
            "STORE",
            "WINEPREFIX",
            "LARP_GAME_DIR",
            "__GL_SHADER_DISK_CACHE",
            "SIXSTAR_LARP",
            "radv_disable_dcc_stores",
            "SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD",
            "SDL_GAMECONTROLLER_IGNORE_DEVICES",
            "SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT",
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
            assert!(strict.may_be_given(name.as_ref()), "{name}");
        }
        for name in refused {
            assert!(!strict.may_be_given(name.as_ref()), "{name}");
        }
        assert!(!strict.may_be_given(OsStr::from_bytes(b"LARP_\xff")));

        // VIctory's own family belongs to its starts alone.
        let victorys = strict.with_engine(Engine::Victory);
        assert!(victorys.may_be_given("BOGDY_HOME".as_ref()));
        assert!(!strict.may_be_given("BOGDY_HOME".as_ref()));
        for name in ["BOGDY_A=B", "MY_BOGDY_HOME", "VICTORY_X", "LD_PRELOAD"] {
            assert!(!victorys.may_be_given(name.as_ref()), "{name}");
        }

        // With the lists off any name the system can store crosses, non-UTF-8 bytes included; an
        // empty name or one with `=` or NUL stays refused.
        let off = overrides(|settings| settings.lists_off = true);
        for name in [
            "MANGOHUD",
            "LD_PRELOAD",
            "PATH",
            "larp_game_dir",
            "LARP_\u{e9}",
        ] {
            assert!(off.may_be_given(name.as_ref()), "{name}");
        }
        assert!(off.may_be_given(OsStr::from_bytes(b"LARP_\xff")));
        for name in [
            OsStr::from_bytes(b""),
            OsStr::from_bytes(b"A=B"),
            OsStr::from_bytes(b"A\0B"),
        ] {
            assert!(!off.may_be_given(name), "{name:?}");
        }
    }
}
