//! Runs the Flatpak shortcut's wrapper with a stand-in `flatpak-spawn` first on PATH.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use sixstar::engine::steam::{self, Outcome};

use crate::fixture::{Home, LAUNCHER, flatpak, one_entry, wait_for, write};

struct StandIn {
    child: Child,
}

impl Drop for StandIn {
    fn drop(&mut self) {
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

#[test]
fn the_wrapper_runs_the_launcher_on_the_host_and_forwards_only_steam_and_sdl() {
    let home = Home::new();
    let root = home.flatpak_root();
    home.user_config(&root, "11111");
    let places = home.places();
    let report = steam::add(&[flatpak(&root)], &places, || Ok(false));
    assert_eq!(report.users[0].outcome, Outcome::Added);
    let entry = one_entry(&home.shortcuts_path(&root, "11111"));
    let exe = entry.text("Exe").expect("Exe field");
    let wrapper = PathBuf::from(exe.trim_matches('"'));
    assert!(wrapper.is_file(), "wrapper file {}", wrapper.display());

    let bin = home.base.join("bin");
    let args_file = home.base.join("args");
    let pid_file = home.base.join("pid");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\necho $$ > '{}'\nexec sleep 60\n",
        args_file.display(),
        pid_file.display()
    );
    let spawn = bin.join("flatpak-spawn");
    write(&spawn, script.as_bytes());
    fs::set_permissions(&spawn, fs::Permissions::from_mode(0o755)).expect("executable stand-in");

    let child = Command::new(&wrapper)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1")
        .env("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x02ea")
        .env("SteamVirtualGamepadInfo", "/run/user/1000/steam-pad.info")
        .env("WAYLAND_DISPLAY", "wayland-0")
        .env("DISPLAY", ":0")
        .env("UNRELATED_VARIABLE", "not forwarded")
        .spawn()
        .expect("start wrapper");
    let mut guard = StandIn { child };
    assert!(
        wait_for(Duration::from_secs(5), || {
            args_file.exists() && pid_file.exists()
        }),
        "the stand-in wrote its arguments"
    );
    let pid: u32 = fs::read_to_string(&pid_file)
        .expect("pid file")
        .trim()
        .parse()
        .expect("stand-in pid");
    if pid != guard.child.id() {
        drop(Command::new("kill").args(["-9", &pid.to_string()]).status());
    }
    assert_eq!(
        pid,
        guard.child.id(),
        "the wrapper must replace itself with flatpak-spawn"
    );

    let arguments = fs::read_to_string(&args_file).expect("arguments");
    let arguments: Vec<&str> = arguments.lines().collect();
    assert_eq!(arguments.first(), Some(&"--host"));
    assert_eq!(arguments.get(1), Some(&"--watch-bus"));
    let launcher_at = arguments
        .iter()
        .position(|argument| *argument == LAUNCHER)
        .expect("the launcher's host path");
    assert_eq!(arguments.get(launcher_at + 1), Some(&"--play"));
    assert_eq!(launcher_at + 2, arguments.len(), "nothing after --play");
    let mut forwarded: Vec<&str> = arguments[2..launcher_at].to_vec();
    let mut expected = vec![
        "--env=SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD=1",
        "--env=SDL_GAMECONTROLLER_IGNORE_DEVICES=0x045e/0x02ea",
        "--env=SteamVirtualGamepadInfo=/run/user/1000/steam-pad.info",
    ];
    forwarded.sort_unstable();
    expected.sort_unstable();
    assert_eq!(forwarded, expected);

    guard.child.kill().expect("kill the wrapper");
    guard.child.wait().expect("reap the wrapper");
    assert!(!Path::new("/proc").join(pid.to_string()).exists());
}
