//! What the check finds wrong, with one thing taken away at a time.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::hardware::{
    Card, DriverId, Feature, Kind, Maker, NamespaceRule, OldDriver, Problem, SOUND_PROGRAMS,
    Sandbox,
};
use sixstar::engine::sandbox;

use crate::asking::wait_until;
use crate::desk::{Desk, GIB, card};

const MIB: u64 = 1 << 20;

fn missing(program: &'static str, package: &'static str) -> Problem {
    Problem::MissingProgram {
        program,
        package: Some(package),
    }
}

#[test]
fn a_computer_that_has_everything_has_no_problem() {
    let desk = Desk::new();
    let report = desk.report();
    assert_eq!(report.problems, []);
    assert_eq!(report.cards, [card("Good card")]);
    assert_eq!(report.card, Some(card("Good card")));
    assert_eq!(report.wayland, Some(desk.path().join("wayland-5")));
}

#[test]
fn it_can_be_asked_again_from_another_thread_and_changes_nothing() {
    let desk = Desk::new();
    let listed = || {
        let names = fs::read_dir(desk.path()).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = listed();
    desk.remove("dev/ntsync");
    thread::scope(|scope| {
        for _ in 0..2 {
            let problems = scope.spawn(|| desk.problems()).join().unwrap();
            assert_eq!(problems, [Problem::NoNtsync { old_kernel: false }]);
        }
    });
    desk.write("dev/ntsync", "");
    assert_eq!(desk.problems(), []);
    assert_eq!(listed(), before);
}

#[test]
fn what_blocks_comes_before_advice_and_in_the_order_to_fix_it() {
    let mut desk = Desk::new();
    let weak = Card {
        video_memory: 2 * GIB,
        missing: vec![Feature::MeshShaders, Feature::RayTracing],
        full_ray_tracing: false,
        ..card("Weak card")
    };
    desk.cards(&[weak]);
    desk.memory(4 * GIB);
    desk.computer.wayland_display = None;
    desk.needs.sandbox = Sandbox::BubblewrapMissing;
    for program in SOUND_PROGRAMS {
        desk.remove(&format!("usr/bin/{program}"));
    }
    desk.needs.to_download = u64::MAX;
    desk.remove("dev/ntsync");
    desk.remove("usr/share/xdg-desktop-portal/portals/gtk.portal");

    let problems = desk.problems();
    let [first @ .., space, ntsync, portal] = &problems[..] else {
        panic!("too few: {problems:?}");
    };
    assert_eq!(
        first,
        [
            Problem::CardLacks {
                card: "Weak card".to_owned(),
                features: vec![Feature::MeshShaders, Feature::RayTracing],
                old_driver: None,
            },
            Problem::TooLittleVideoMemory {
                card: "Weak card".to_owned(),
                found: 2 * GIB,
                needed: 4 * GIB,
            },
            Problem::TooLittleMemory {
                found: 4 * GIB,
                needed: 8 * GIB,
            },
            Problem::NoWaylandSession,
            missing("bwrap", "bubblewrap"),
            missing("pipewire", "pipewire"),
            missing("wireplumber", "wireplumber"),
            missing("pipewire-pulse", "pipewire-pulse"),
            missing("pactl", "libpulse"),
            missing("pacat", "libpulse"),
        ]
    );
    assert!(matches!(space, Problem::TooLittleSpace { .. }), "{space:?}");
    assert_eq!(*ntsync, Problem::NoNtsync { old_kernel: false });
    let package = Some("xdg-desktop-portal-gtk");
    assert_eq!(*portal, Problem::NoDesktopPortal { package });
    assert_eq!(
        problems.iter().filter(|problem| problem.blocks()).count(),
        11
    );

    // Advice about the card is found before a program is missed, and still comes after it.
    let modest = Card {
        video_memory: 6 * GIB,
        ..card("Modest card")
    };
    desk.cards(&[modest]);
    desk.memory(32 * GIB);
    desk.computer.wayland_display = Some("wayland-5".into());
    desk.needs.sandbox = Sandbox::Works;
    desk.needs.to_download = 0;
    desk.write("dev/ntsync", "");
    let problems = desk.problems();
    let blocks: Vec<_> = problems.iter().map(Problem::blocks).collect();
    assert_eq!(blocks, [true, true, true, true, true, false, false]);
}

#[test]
fn without_the_sandbox_nothing_of_it_is_asked_for() {
    let mut desk = Desk::new();
    desk.computer.wayland_display = None;
    desk.needs.sandbox = Sandbox::Off;
    for program in SOUND_PROGRAMS {
        desk.remove(&format!("usr/bin/{program}"));
    }
    assert_eq!(desk.problems(), []);
}

/// What Flatpak writes at the root of Flathub Steam's sandbox.
const FLATPAK_STEAM: &str = "[Application]\nname=com.valvesoftware.Steam\n\
                             runtime=runtime/org.freedesktop.Platform/x86_64/26.08\n\n\
                             [Instance]\ninstance-id=3810221484\n";

/// Inside a Flatpak sandbox, known by its file, the sandbox cannot start whatever else holds: its
/// problem comes first and stands for every one of the sandbox's own, with the switch off too.
#[test]
fn a_flatpak_sandbox_comes_first_and_stands_for_all_the_sandbox_needs() {
    let mut desk = Desk::new();
    desk.write(".flatpak-info", FLATPAK_STEAM);
    desk.computer.wayland_display = None;
    for program in ["wireplumber", "pipewire-pulse", "pactl", "pacat"] {
        desk.remove(&format!("usr/bin/{program}"));
    }
    desk.program(
        "usr/bin/pipewire",
        "echo pipewire\necho 'Linked with libpipewire 0.3.48'",
    );
    let pulseaudio = desk.write("usr/bin/pulseaudio", "");
    fs::set_permissions(pulseaudio, fs::Permissions::from_mode(0o755)).unwrap();
    let steam = Problem::FlatpakSandbox { steam: true };
    for sandbox in [
        Sandbox::Works,
        Sandbox::Untried,
        Sandbox::BubblewrapMissing,
        Sandbox::NamespacesForbidden {
            message: "No permissions to create a new namespace".to_owned(),
        },
        Sandbox::Off,
    ] {
        desk.needs.sandbox = sandbox.clone();
        assert_eq!(desk.problems(), std::slice::from_ref(&steam), "{sandbox:?}");
    }

    // The same computer without the file names each of them.
    desk.remove(".flatpak-info");
    desk.needs.sandbox = Sandbox::BubblewrapMissing;
    assert_eq!(
        desk.problems(),
        [
            Problem::NoWaylandSession,
            missing("bwrap", "bubblewrap"),
            Problem::OldProgram {
                program: "pipewire",
                found: "0.3.48".to_owned(),
                needed: "0.3.52",
                package: Some("pipewire"),
            },
            Problem::PlainPulseAudio {
                package: Some("pipewire-pulse"),
            },
            missing("wireplumber", "wireplumber"),
            missing("pactl", "libpulse"),
            missing("pacat", "libpulse"),
        ]
    );

    // Before what else stops the game.
    desk.write(".flatpak-info", FLATPAK_STEAM);
    desk.memory(4 * GIB);
    assert_eq!(
        desk.problems(),
        [
            steam,
            Problem::TooLittleMemory {
                found: 4 * GIB,
                needed: 8 * GIB,
            },
        ]
    );
}

/// The app the file names decides whether the sandbox is Steam's, read as Flatpak writes it; a
/// file that names no app, or cannot be read, still says Flatpak.
#[test]
fn a_flatpak_sandbox_names_steam_only_for_flathubs_steam() {
    let desk = Desk::new();
    for (info, steam) in [
        ("[Application]\nname=org.videolan.VLC\n", false),
        ("[Application]\nname = com.valvesoftware.Steam\n", true),
        ("[Application]\nname=com.valvesoftware.SteamLink\n", false),
        ("[Instance]\nname=com.valvesoftware.Steam\n", false),
        (
            "[Runtime]\nruntime=runtime/org.freedesktop.Platform/x86_64/26.08\n",
            false,
        ),
        ("", false),
    ] {
        desk.write(".flatpak-info", info);
        assert_eq!(
            desk.problems(),
            [Problem::FlatpakSandbox { steam }],
            "{info:?}"
        );
    }
    let info = desk.write(".flatpak-info", FLATPAK_STEAM);
    fs::set_permissions(&info, fs::Permissions::from_mode(0o000)).unwrap();
    let problems = desk.problems();
    fs::set_permissions(&info, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(problems, [Problem::FlatpakSandbox { steam: false }]);
}

#[test]
fn nixos_and_guix_sound_programs_are_found_in_their_system_folders() {
    for (id, folder) in [
        ("nixos", "run/current-system/sw/bin"),
        ("guix", "run/current-system/profile/bin"),
    ] {
        let mut desk = Desk::new();
        desk.write("etc/os-release", &format!("ID={id}\n"));
        for program in ["wireplumber", "pipewire-pulse", "pactl", "pacat"] {
            desk.remove(&format!("usr/bin/{program}"));
            let file = desk.write(&format!("{folder}/{program}"), "");
            fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        desk.remove("usr/bin/pipewire");
        desk.program(
            &format!("{folder}/pipewire"),
            "echo pipewire\necho 'Linked with libpipewire 1.6.12'",
        );
        desk.remove("usr/bin/python3");
        desk.program(&format!("{folder}/python3"), "echo 'Python 3.14.10'");
        assert_eq!(desk.problems(), [], "{id}");

        // Where the sandbox cannot start, the line names that, not a missing program.
        let message = "bwrap: No permissions to create a new namespace".to_owned();
        desk.needs.sandbox = Sandbox::NamespacesForbidden {
            message: message.clone(),
        };
        assert_eq!(
            desk.problems(),
            [Problem::NamespacesForbidden {
                message,
                rule: NamespaceRule::Kernel,
            }],
            "{id}"
        );
    }
}

#[test]
fn the_answer_of_the_sandbox_is_passed_on() {
    let mut desk = Desk::new();
    desk.needs.sandbox = Sandbox::Untried;
    assert_eq!(desk.problems(), []);
    desk.needs.sandbox = Sandbox::BubblewrapMissing;
    assert_eq!(desk.problems(), [missing("bwrap", "bubblewrap")]);
    let message = "setting up uid map: Permission denied".to_owned();
    desk.needs.sandbox = Sandbox::NamespacesForbidden {
        message: message.clone(),
    };
    let rule = NamespaceRule::Kernel;
    assert_eq!(
        desk.problems(),
        [Problem::NamespacesForbidden { message, rule }]
    );
}

#[test]
fn forbidden_namespaces_name_the_rule_to_change() {
    let mut desk = Desk::new();
    let message = "setting up uid map: Permission denied".to_owned();
    let forbidden = |rule| {
        vec![Problem::NamespacesForbidden {
            message: message.clone(),
            rule,
        }]
    };
    let setting = "proc/sys/kernel/apparmor_restrict_unprivileged_userns";
    for (os, value, rule) in [
        (
            "ID=ubuntu\nID_LIKE=debian",
            Some("1"),
            NamespaceRule::AppArmor,
        ),
        (
            "ID=linuxmint\nID_LIKE=\"ubuntu debian\"",
            Some("1"),
            NamespaceRule::AppArmor,
        ),
        // AppArmor lets them be made, so something else forbids them.
        (
            "ID=ubuntu\nID_LIKE=debian",
            Some("0"),
            NamespaceRule::Kernel,
        ),
        (
            "ID=ubuntu\nID_LIKE=debian",
            Some("on"),
            NamespaceRule::Kernel,
        ),
        ("ID=ubuntu\nID_LIKE=debian", None, NamespaceRule::Kernel),
        ("ID=debian", None, NamespaceRule::Kernel),
        ("ID=arch", None, NamespaceRule::Kernel),
    ] {
        desk.write("etc/os-release", &format!("{os}\n"));
        match value {
            Some(value) => {
                desk.write(setting, &format!("{value}\n"));
            }
            None => drop(fs::remove_file(desk.path().join(setting))),
        }
        desk.needs.sandbox = Sandbox::NamespacesForbidden {
            message: message.clone(),
        };
        assert_eq!(desk.problems(), forbidden(rule), "{os} {value:?}");
        // The rule alone is no problem: a profile may let bubblewrap through.
        desk.needs.sandbox = Sandbox::Works;
        assert_eq!(desk.problems(), [], "{os} {value:?}");
    }
}

/// Ubuntu 26.04's own profile, `bwrap-userns-restrict`: bubblewrap may make its namespaces, and
/// what it starts runs under `unpriv_bwrap`, which may not.
const PACKAGED_PROFILE: &str = "abi <abi/4.0>,
include <tunables/global>

profile bwrap /usr/bin/bwrap flags=(attach_disconnected,mediate_deleted) {
  allow capability,
  allow file rwlkm /{**,},
  allow userns,
  allow px /** -> &bwrap//&unpriv_bwrap,

  include if exists <local/bwrap-userns-restrict>
}

profile unpriv_bwrap flags=(attach_disconnected,mediate_deleted) {
  allow file rwlkmix /{**,},
  audit deny capability,

  include if exists <local/unpriv_bwrap>
}
";
/// The README's fix: bubblewrap may make namespaces, with nothing stacked on what it starts.
const UNCONFINED_PROFILE: &str = "abi <abi/4.0>,
include <tunables/global>

profile bwrap /usr/bin/bwrap flags=(unconfined) {
  userns,
}
";

/// The setting's value, empty for a kernel without it; the profiles by name and text; whether each
/// has its disable link; the rule.
type ProfileCase = (
    &'static str,
    &'static [(&'static str, &'static str)],
    bool,
    NamespaceRule,
);

/// With the kernel's setting off, the files under `/etc/apparmor.d` decide whether AppArmor still
/// keeps the nested bubblewrap out: each file's contents, unless a link of its name disables it.
#[test]
fn a_profile_that_restricts_bubblewrap_names_apparmor_with_the_setting_off() {
    let mut desk = Desk::new();
    desk.write("etc/os-release", "ID=ubuntu\nID_LIKE=debian\n");
    let message = "bwrap: setting up uid map: Permission denied".to_owned();
    desk.needs.sandbox = Sandbox::NamespacesForbidden {
        message: message.clone(),
    };
    let profiles = desk.path().join("etc/apparmor.d");
    let setting = "proc/sys/kernel/apparmor_restrict_unprivileged_userns";
    let commented =
        format!("# Unlike unpriv_bwrap, this lets bubblewrap nest.\n{UNCONFINED_PROFILE}");
    let cases: [ProfileCase; 8] = [
        ("0", &[], false, NamespaceRule::Kernel),
        (
            "0",
            &[("bwrap-userns-restrict", PACKAGED_PROFILE)],
            false,
            NamespaceRule::AppArmor,
        ),
        (
            "0",
            &[("bwrap-userns-restrict", PACKAGED_PROFILE)],
            true,
            NamespaceRule::Kernel,
        ),
        (
            "0",
            &[("bwrap", UNCONFINED_PROFILE)],
            false,
            NamespaceRule::Kernel,
        ),
        (
            "0",
            &[("local-bwrap", UNCONFINED_PROFILE)],
            false,
            NamespaceRule::Kernel,
        ),
        (
            "0",
            &[("local-bwrap", PACKAGED_PROFILE)],
            false,
            NamespaceRule::AppArmor,
        ),
        (
            "1",
            &[("bwrap", UNCONFINED_PROFILE)],
            false,
            NamespaceRule::AppArmor,
        ),
        // A kernel without the setting keeps its sentence, profile or not.
        (
            "",
            &[("bwrap-userns-restrict", PACKAGED_PROFILE)],
            false,
            NamespaceRule::Kernel,
        ),
    ];
    for (value, files, disabled, rule) in cases {
        drop(fs::remove_dir_all(&profiles));
        fs::create_dir_all(profiles.join("disable")).unwrap();
        for (name, text) in files {
            desk.write(&format!("etc/apparmor.d/{name}"), text);
            if disabled {
                symlink(profiles.join(name), profiles.join("disable").join(name)).unwrap();
            }
        }
        match value {
            "" => drop(fs::remove_file(desk.path().join(setting))),
            value => drop(desk.write(setting, &format!("{value}\n"))),
        }
        let names: Vec<&str> = files.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            desk.problems(),
            [Problem::NamespacesForbidden {
                message: message.clone(),
                rule,
            }],
            "setting {value:?}, {names:?}, disabled {disabled}"
        );
    }

    // Only a rule names the restricted profile: one in a comment attaches nothing.
    desk.write(setting, "0\n");
    drop(fs::remove_dir_all(&profiles));
    desk.write("etc/apparmor.d/bwrap", &commented);
    assert_eq!(
        desk.problems(),
        [Problem::NamespacesForbidden {
            message,
            rule: NamespaceRule::Kernel,
        }]
    );
}

#[test]
fn a_trial_of_the_sandbox_reaches_the_check_as_it_said() {
    let message = "setting up uid map: Permission denied".to_owned();
    assert_eq!(Sandbox::tried(Ok(())), Sandbox::Works);
    assert_eq!(
        Sandbox::tried(Err(sandbox::Error::BubblewrapMissing)),
        Sandbox::BubblewrapMissing
    );
    assert_eq!(
        Sandbox::tried(Err(sandbox::Error::NamespacesForbidden {
            message: message.clone()
        })),
        Sandbox::NamespacesForbidden { message }
    );
    assert_eq!(
        Sandbox::tried(Err(sandbox::Error::OutputIsATerminal)),
        Sandbox::Untried
    );
}

#[test]
fn python_3_10_or_newer_is_needed_with_the_sandbox_on_or_off() {
    let mut desk = Desk::new();
    let old = |found: &str, package| {
        vec![Problem::OldProgram {
            program: "python3",
            found: found.to_owned(),
            needed: "3.10",
            package: Some(package),
        }]
    };
    for sandbox in [Sandbox::Works, Sandbox::Off] {
        desk.needs.sandbox = sandbox.clone();
        for (script, problems) in [
            ("echo 'Python 3.9.18'", old("3.9.18", "python")),
            ("echo 'Python 3.9.99+'", old("3.9.99+", "python")),
            ("echo 'Python 3.10.0'", vec![]),
            ("echo 'Python 3.10.0rc1'", vec![]),
            ("echo 'Python 3.14.10'", vec![]),
            ("echo 'Python 2.7.18'", old("2.7.18", "python")),
            // Python before 3.4 says it on the error output.
            ("echo 'Python 3.3.7' >&2", old("3.3.7", "python")),
            // Nothing that reads as a version: the start names what fails.
            ("echo 'Python three'", vec![]),
            ("echo 'Python 3.9'", vec![]),
            ("echo 'Python 3.9.1.2'", vec![]),
            ("exit 1", vec![]),
        ] {
            desk.program("usr/bin/python3", script);
            assert_eq!(desk.problems(), problems, "{sandbox:?} {script}");
        }
        desk.remove("usr/bin/python3");
        assert_eq!(
            desk.problems(),
            [missing("python3", "python")],
            "{sandbox:?}"
        );
        desk.write("etc/os-release", "ID=ubuntu\nID_LIKE=debian\n");
        assert_eq!(
            desk.problems(),
            [missing("python3", "python3")],
            "{sandbox:?}"
        );
        desk.program("usr/bin/python3", "echo 'Python 3.8.10'");
        assert_eq!(desk.problems(), old("3.8.10", "python3"), "{sandbox:?}");
        desk.write("etc/os-release", "ID=arch\n");
    }
}

#[test]
fn a_program_asked_for_its_version_gets_no_variable_of_the_launcher() {
    let desk = Desk::new();
    desk.program(
        "usr/bin/python3",
        "export -p > \"${0%/*}/seen\"\necho 'Python 3.14.10'",
    );
    assert_eq!(desk.problems(), []);
    let seen = fs::read_to_string(desk.path().join("usr/bin/seen")).unwrap();
    let names: Vec<&str> = seen
        .lines()
        .filter_map(|line| line.strip_prefix("export "))
        .map(|line| line.split('=').next().unwrap())
        .collect();
    // Every shell sets the first; bash also the others. Names only: the values may be secrets.
    assert!(names.contains(&"PWD"), "{names:?}");
    let own = ["PWD", "OLDPWD", "SHLVL"];
    assert!(names.iter().all(|name| own.contains(name)), "{names:?}");
}

#[test]
fn a_python_that_does_not_answer_holds_the_check_up_for_a_second() {
    let desk = Desk::new();
    desk.program(
        "usr/bin/python3",
        "echo $$ > \"${0%/*}/pid\"\nexec sleep 20",
    );
    let start = Instant::now();
    assert_eq!(desk.problems(), []);
    let took = start.elapsed();
    assert!(
        (Duration::from_secs(1)..Duration::from_secs(3)).contains(&took),
        "{took:?}"
    );
    let pid = fs::read_to_string(desk.path().join("usr/bin/pid")).unwrap();
    let process = Path::new("/proc").join(pid.trim());
    wait_until("the program is gone", || !process.exists());
}

#[test]
fn the_sandboxs_sound_needs_pipewire_0_3_52_in_place_of_pulseaudio() {
    let mut desk = Desk::new();
    let pipewire = |linked: &str| {
        desk.program(
            "usr/bin/pipewire",
            &format!(
                "echo pipewire\necho 'Compiled with libpipewire 0.3.52'\necho 'Linked with libpipewire {linked}'"
            ),
        );
    };
    let old = |found: &str, package| Problem::OldProgram {
        program: "pipewire",
        found: found.to_owned(),
        needed: "0.3.52",
        package: Some(package),
    };
    let plain = |package| Problem::PlainPulseAudio {
        package: Some(package),
    };
    for (linked, problems) in [
        ("0.3.51", vec![old("0.3.51", "pipewire")]),
        ("0.3.48", vec![old("0.3.48", "pipewire")]),
        ("0.3.52", vec![]),
        ("0.4.0", vec![]),
        ("1.0.5", vec![]),
        ("1.6.12", vec![]),
        ("three", vec![]),
    ] {
        pipewire(linked);
        assert_eq!(desk.problems(), problems, "{linked}");
    }

    let pulseaudio = desk.write("usr/bin/pulseaudio", "");
    fs::set_permissions(pulseaudio, fs::Permissions::from_mode(0o755)).unwrap();
    // Installed beside PipeWire's own, it is not in the way.
    assert_eq!(desk.problems(), []);
    desk.remove("usr/bin/pipewire-pulse");
    assert_eq!(desk.problems(), [plain("pipewire-pulse")]);
    desk.remove("usr/bin/wireplumber");
    pipewire("0.3.48");
    // Installing pipewire-pulse cannot help an old PipeWire, so updating it comes first.
    assert_eq!(
        desk.problems(),
        [
            old("0.3.48", "pipewire"),
            plain("pipewire-pulse"),
            missing("wireplumber", "wireplumber"),
        ]
    );
    for (os, pulse, pipewire) in [
        (
            "ID=ubuntu\nID_LIKE=debian",
            "pipewire-pulse",
            "pipewire-bin",
        ),
        ("ID=fedora", "pipewire-pulseaudio", "pipewire"),
        (
            "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"",
            "pipewire-pulseaudio",
            "pipewire",
        ),
    ] {
        desk.write("etc/os-release", &format!("{os}\n"));
        let problems = desk.problems();
        assert_eq!(
            problems[..2],
            [old("0.3.48", pipewire), plain(pulse)],
            "{os}"
        );
    }
    // Before every other problem of the sound, and after the sandbox's own.
    desk.needs.sandbox = Sandbox::BubblewrapMissing;
    let problems = desk.problems();
    assert_eq!(
        problems[..3],
        [
            missing("bwrap", "bubblewrap"),
            old("0.3.48", "pipewire"),
            plain("pipewire-pulseaudio")
        ]
    );
    assert!(problems.iter().all(Problem::blocks), "{problems:?}");

    desk.needs.sandbox = Sandbox::Off;
    assert_eq!(desk.problems(), []);
}

#[test]
fn a_wayland_session_is_one_that_answers() {
    let mut desk = Desk::new();
    let full = desk.path().join("wayland-5");
    for (display, folder) in [
        (None, Some(desk.path().as_os_str().to_owned())),
        (Some("".into()), Some(desk.path().as_os_str().to_owned())),
        (
            Some("wayland-6".into()),
            Some(desk.path().as_os_str().to_owned()),
        ),
        (Some("wayland-5".into()), None),
        // A file that nobody listens on, as a crashed session leaves it.
        (
            Some("answer".into()),
            Some(desk.path().as_os_str().to_owned()),
        ),
    ] {
        desk.computer.wayland_display = display.clone();
        desk.computer.runtime_folder = folder;
        let report = desk.report();
        assert_eq!(report.problems, [Problem::NoWaylandSession], "{display:?}");
        assert_eq!(report.wayland, None);
    }

    desk.computer.wayland_display = Some(full.clone().into());
    desk.computer.runtime_folder = None;
    let report = desk.report();
    assert_eq!((report.problems, report.wayland), (vec![], Some(full)));
}

#[test]
fn a_computer_without_a_card_is_not_told_to_install_a_driver() {
    let desk = Desk::new();
    desk.remove("sys/bus/pci/devices/0000:03:00.0/class");
    // A network card, and the display of a virtual machine.
    desk.plug_in("0000:00:01.0", "0x020000", "0x8086");
    desk.plug_in("0000:00:02.0", "0x030000", "0x1234");
    let software = Card {
        kind: Kind::Software,
        maker: Maker::Other,
        ..card("llvmpipe")
    };
    desk.cards(&[software]);
    assert_eq!(desk.problems(), [Problem::NoGraphicsCard]);
    desk.answer("\"NoLoader\"");
    assert_eq!(desk.problems(), [Problem::NoGraphicsCard]);
}

#[test]
fn a_card_that_no_driver_shows_wants_its_driver() {
    let desk = Desk::new();
    desk.cards(&[]);
    let driver = |maker, installed, package| Problem::NoGraphicsDriver {
        maker,
        installed,
        package: Some(package),
        headers: None,
    };
    assert_eq!(
        desk.problems(),
        [driver(Maker::Amd, false, "vulkan-radeon")]
    );
    desk.write(
        "usr/share/vulkan/icd.d/radeon_icd.json",
        "the driver after an update",
    );
    assert_eq!(desk.problems(), [driver(Maker::Amd, true, "vulkan-radeon")]);
    desk.plug_in("0000:04:00.0", "0x030200", "0x10de");
    assert_eq!(
        desk.problems(),
        [driver(Maker::Nvidia, false, "nvidia-open")]
    );

    let reason = "a layer is broken".to_owned();
    desk.answer("{\"Refused\":\"a layer is broken\"}");
    assert_eq!(desk.problems(), [Problem::GraphicsDriverRefused { reason }]);

    desk.answer("\"NoLoader\"");
    let package = Some("vulkan-icd-loader");
    assert_eq!(desk.problems(), [Problem::NoVulkanLoader { package }]);
}

#[test]
fn a_laptop_whose_own_card_has_no_driver_is_told_so() {
    let desk = Desk::new();
    desk.plug_in("0000:01:00.0", "0x030000", "0x10de");
    let built_in = Card {
        kind: Kind::BuiltIn,
        ..card("In the processor")
    };
    // Good enough to play on.
    desk.cards(std::slice::from_ref(&built_in));
    let package = Some("nvidia-open");
    assert_eq!(
        desk.problems(),
        [Problem::UnusedCard {
            maker: Maker::Nvidia,
            installed: false,
            package,
            headers: None,
        }]
    );
    // Not good enough: what it lacks is not what has to be fixed.
    desk.cards(&[Card {
        video_memory: GIB,
        ..built_in
    }]);
    assert_eq!(
        desk.problems(),
        [Problem::NoGraphicsDriver {
            maker: Maker::Nvidia,
            installed: false,
            package,
            headers: None,
        }]
    );
    // An own card is there, so nobody misses the other one.
    desk.cards(&[card("Good card")]);
    assert_eq!(desk.problems(), []);
}

#[test]
fn an_old_driver_is_advice_unless_a_feature_is_missing() {
    let desk = Desk::new();
    // With the sandbox on, NVIDIA's driver also asks for its nodes and mode setting: only the
    // driver's version is what varies here.
    desk.nvidia_hardware();
    let with = |id, number: [u32; 3], missing: &[Feature]| {
        let mut card = card("Card");
        card.driver.id = id;
        card.driver.number = number;
        card.driver.version = "what the driver says".to_owned();
        card.missing = missing.to_vec();
        desk.cards(&[card]);
        desk.problems()
    };
    let old = |needed| OldDriver {
        found: "what the driver says".to_owned(),
        needed,
    };
    // NVIDIA's driver from vkd3d-proton's 595 on hears of the first one without the game's known
    // crashes instead.
    let faulty = vec![Problem::FaultyNvidiaDriver {
        found: "what the driver says".to_owned(),
        wanted: "620.73.04",
    }];
    for (id, last_old, first_new, at_first_new, needed) in [
        (
            DriverId::Radv,
            [26, 0, 9],
            [26, 1, 0],
            Vec::new(),
            "Mesa 26.1",
        ),
        (DriverId::Nvidia, [594, 99, 9], [595, 0, 0], faulty, "595"),
    ] {
        let advice = with(id, last_old, &[]);
        assert_eq!(advice, [Problem::OldGraphicsDriver(old(needed))]);
        assert_eq!(with(id, first_new, &[]), at_first_new);
        assert_eq!(
            with(id, last_old, &[Feature::Direct3D12]),
            [Problem::CardLacks {
                card: "Card".to_owned(),
                features: vec![Feature::Direct3D12],
                old_driver: Some(old(needed)),
            }]
        );
    }
    assert_eq!(with(DriverId::Other, [0, 0, 1], &[]), []);
}

#[test]
fn an_nvidia_card_on_mesas_driver_wants_its_makers_driver() {
    let desk = Desk::new();
    desk.remove("sys/bus/pci/devices/0000:03:00.0/class");
    desk.plug_in("0000:01:00.0", "0x030000", "0x10de");
    desk.write("usr/share/vulkan/icd.d/nouveau_icd.json", "");
    let mut open = Card {
        maker: Maker::Nvidia,
        missing: vec![Feature::MeshShaders, Feature::RayTracing],
        full_ray_tracing: false,
        ..card("RTX on Mesa")
    };
    open.driver.id = DriverId::Other;
    desk.cards(std::slice::from_ref(&open));
    let wants = Problem::NoGraphicsDriver {
        maker: Maker::Nvidia,
        installed: false,
        package: Some("nvidia-open"),
        headers: None,
    };
    assert_eq!(desk.problems(), std::slice::from_ref(&wants));
    // No driver shows it at all: Mesa's file is still not the driver it needs.
    desk.cards(&[]);
    assert_eq!(desk.problems(), [wants]);
    // Too old for larp whatever the driver.
    open.missing.insert(0, Feature::Barycentrics);
    desk.cards(std::slice::from_ref(&open));
    assert_eq!(
        desk.problems(),
        [Problem::CardLacks {
            card: "RTX on Mesa".to_owned(),
            features: open.missing,
            old_driver: None,
        }]
    );
}

#[test]
fn an_intel_card_that_lacks_something_hears_of_a_newer_mesa() {
    let desk = Desk::new();
    let with = |number, missing: &[Feature]| {
        let mut card = card("Arc");
        card.maker = Maker::Intel;
        card.driver.id = DriverId::Anv;
        card.driver.number = number;
        card.driver.version = "what the driver says".to_owned();
        card.missing = missing.to_vec();
        desk.cards(&[card]);
        desk.problems()
    };
    let lacks = |old_driver| {
        [Problem::CardLacks {
            card: "Arc".to_owned(),
            features: vec![Feature::Barycentrics],
            old_driver,
        }]
    };
    let old = OldDriver {
        found: "what the driver says".to_owned(),
        needed: "Mesa 25.2",
    };
    assert_eq!(with([25, 1, 9], &[Feature::Barycentrics]), lacks(Some(old)));
    assert_eq!(with([25, 2, 0], &[Feature::Barycentrics]), lacks(None));
    assert_eq!(with([25, 0, 0], &[]), []);
}

#[test]
fn partial_ray_tracing_is_advice() {
    let desk = Desk::new();
    desk.cards(&[Card {
        full_ray_tracing: false,
        ..card("Card")
    }]);
    let card = "Card".to_owned();
    let advice = Problem::PartialRayTracing { card };
    assert!(!advice.blocks());
    assert_eq!(desk.problems(), [advice]);
}

#[test]
fn video_memory_blocks_below_4_gb_and_is_advice_below_8() {
    let desk = Desk::new();
    let with = |video_memory| {
        desk.cards(&[Card {
            video_memory,
            ..card("Card")
        }]);
        desk.problems()
    };
    let too_little = |found| Problem::TooLittleVideoMemory {
        card: "Card".to_owned(),
        found,
        needed: 4 * GIB,
    };
    let low = |found| Problem::LowVideoMemory {
        card: "Card".to_owned(),
        found,
        recommended: 8 * GIB,
    };
    assert_eq!(with(0), [too_little(0)]);
    assert_eq!(with(3583 * MIB), [too_little(3583 * MIB)]);
    assert_eq!(with(3584 * MIB), [low(3584 * MIB)]);
    assert_eq!(with(7167 * MIB), [low(7167 * MIB)]);
    assert_eq!(with(7168 * MIB), []);
}

#[test]
fn memory_blocks_below_8_gb_and_is_advice_up_to_16() {
    let desk = Desk::new();
    let with = |found| {
        desk.memory(found);
        desk.problems()
    };
    let too_little = |found| Problem::TooLittleMemory {
        found,
        needed: 8 * GIB,
    };
    let low = |found| Problem::LowMemory {
        found,
        tight: 16 * GIB,
    };
    assert_eq!(with(6143 * MIB), [too_little(6143 * MIB)]);
    assert_eq!(with(6144 * MIB), [low(6144 * MIB)]);
    assert_eq!(with(16895 * MIB), [low(16895 * MIB)]);
    assert_eq!(with(16896 * MIB), []);

    // An amount that cannot be read is no reason to send anybody away.
    desk.write("proc/meminfo", "MemTotal: many kB\n");
    assert_eq!(desk.problems(), []);
    desk.remove("proc/meminfo");
    assert_eq!(desk.problems(), []);
}

#[test]
fn too_little_space_gives_the_missing_amount() {
    let mut desk = Desk::new();
    let needed = u64::MAX;
    desk.needs.to_download = needed;
    desk.needs.for_shaders = needed;
    let problems = desk.problems();
    let [
        Problem::TooLittleSpace {
            folder,
            found,
            needed: asked,
            missing,
        },
    ] = &problems[..]
    else {
        panic!("{problems:?}");
    };
    assert_eq!(*folder, desk.needs.data_folder);
    assert!(*found > 0, "the folder is not made yet, its disk is there");
    assert_eq!((*asked, *missing), (needed, needed - found));

    desk.needs.to_download = 1;
    let problems = desk.problems();
    let [
        Problem::LowSpaceForShaders {
            left,
            needed: asked,
        },
    ] = problems[..]
    else {
        panic!("{problems:?}");
    };
    assert!(left > 0 && !problems[0].blocks(), "{problems:?}");
    assert_eq!(asked, needed);
}

/// `tools` leads to the memory drive, which no folder for tests shares with the computer's disks.
/// The amount asked for fits on one of the two drives alone.
#[test]
fn the_downloads_count_on_the_drive_a_link_at_tools_leads_to() {
    let free = |folder: &Path| {
        let space = rustix::fs::statvfs(folder).unwrap();
        space.f_bavail * space.f_frsize
    };
    let mut desk = Desk::new();
    let far = tempfile::tempdir_in("/dev/shm").unwrap();
    let (tools, data) = (free(far.path()), free(desk.path()));
    assert!(
        tools.abs_diff(data) > 64 * MIB,
        "too alike: {tools} and {data} free"
    );
    let between = tools.midpoint(data);
    fs::create_dir_all(&desk.needs.data_folder).unwrap();
    symlink(far.path(), desk.needs.data_folder.join("tools")).unwrap();

    desk.needs.to_download = between;
    let refused = desk
        .problems()
        .iter()
        .any(|problem| matches!(problem, Problem::TooLittleSpace { .. }));
    assert_eq!(refused, tools < between, "{tools} and {data} free");

    // The folder that is named is the one on the drive that is too full.
    desk.needs.to_download = u64::MAX;
    let named = desk
        .problems()
        .into_iter()
        .find_map(|problem| match problem {
            Problem::TooLittleSpace { folder, .. } => Some(folder),
            _ => None,
        });
    let far_folder = far.path().canonicalize().unwrap();
    assert_eq!(named.as_deref(), Some(far_folder.as_path()));

    // The shaders go into the data folder itself, whatever the downloads leave on the other drive.
    desk.needs.to_download = 1;
    desk.needs.for_shaders = between;
    let short = desk
        .problems()
        .iter()
        .any(|problem| matches!(problem, Problem::LowSpaceForShaders { .. }));
    assert_eq!(short, data < between, "{tools} and {data} free");
}

#[test]
fn ntsync_is_advice_with_the_reason_it_is_missing() {
    let desk = Desk::new();
    desk.remove("dev/ntsync");
    for (release, old_kernel) in [
        ("6.13.12-generic", true),
        ("5.15.0", true),
        ("6.14.0-rc1", false),
        ("7.0", false),
        ("unreadable", false),
    ] {
        desk.write("proc/sys/kernel/osrelease", release);
        let advice = Problem::NoNtsync { old_kernel };
        assert!(!advice.blocks());
        assert_eq!(desk.problems(), [advice], "{release}");
    }
}

#[test]
fn a_portal_needs_a_part_that_shows_files() {
    let mut desk = Desk::new();
    let advice = [Problem::NoDesktopPortal {
        package: Some("xdg-desktop-portal-gtk"),
    }];
    assert!(!advice[0].blocks());
    let part = "usr/share/xdg-desktop-portal/portals/gtk.portal";
    desk.write(
        part,
        "[portal]\nInterfaces=org.freedesktop.impl.portal.Screenshot;\n",
    );
    assert_eq!(desk.problems(), advice);

    desk.write(
        "opt/desktop/xdg-desktop-portal/portals/its.portal",
        "[portal]\nInterfaces=org.freedesktop.impl.portal.FileChooser\n",
    );
    desk.computer.data_folders = Some("relative:/opt/desktop".into());
    assert_eq!(desk.problems(), []);

    desk.remove("usr/share/dbus-1/services/org.freedesktop.portal.Desktop.service");
    assert_eq!(desk.problems(), advice);
}

#[test]
fn a_program_counts_where_the_sandbox_finds_it_and_when_it_can_start() {
    let desk = Desk::new();
    let file = desk.path().join("usr/bin/pactl");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(desk.problems(), [missing("pactl", "libpulse")]);
    let other = desk.write("usr/local/bin/pactl", "");
    fs::set_permissions(other, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(desk.problems(), []);
}

#[test]
fn packages_have_the_name_of_the_distribution() {
    let mut desk = Desk::new();
    desk.needs.sandbox = Sandbox::BubblewrapMissing;
    for program in SOUND_PROGRAMS {
        desk.remove(&format!("usr/bin/{program}"));
    }
    desk.remove("usr/share/xdg-desktop-portal/portals/gtk.portal");
    desk.remove("usr/bin/python3");
    let arch = [
        "bubblewrap",
        "pipewire",
        "wireplumber",
        "pipewire-pulse",
        "libpulse",
        "libpulse",
        "python",
        "xdg-desktop-portal-gtk",
    ];
    let debian = [
        "bubblewrap",
        "pipewire-bin",
        "wireplumber",
        "pipewire-pulse",
        "pulseaudio-utils",
        "pulseaudio-utils",
        "python3",
        "xdg-desktop-portal-gtk",
    ];
    let fedora_and_suse = [
        "bubblewrap",
        "pipewire",
        "wireplumber",
        "pipewire-pulseaudio",
        "pulseaudio-utils",
        "pulseaudio-utils",
        "python3",
        "xdg-desktop-portal-gtk",
    ];
    for (release, loader, amd, names) in [
        ("ID=arch", "vulkan-icd-loader", "vulkan-radeon", arch),
        (
            "ID=cachyos\nID_LIKE=arch",
            "vulkan-icd-loader",
            "vulkan-radeon",
            arch,
        ),
        ("ID=debian", "libvulkan1", "mesa-vulkan-drivers", debian),
        (
            "ID=ubuntu\nID_LIKE=debian",
            "libvulkan1",
            "mesa-vulkan-drivers",
            debian,
        ),
        (
            "ID=linuxmint\nID_LIKE=\"ubuntu debian\"",
            "libvulkan1",
            "mesa-vulkan-drivers",
            debian,
        ),
        (
            "ID=fedora",
            "vulkan-loader",
            "mesa-vulkan-drivers",
            fedora_and_suse,
        ),
        (
            "ID=nobara\nID_LIKE=\"rhel centos fedora\"",
            "vulkan-loader",
            "mesa-vulkan-drivers",
            fedora_and_suse,
        ),
        (
            "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"",
            "libvulkan1",
            "libvulkan_radeon",
            fedora_and_suse,
        ),
        (
            "ID='opensuse-leap'",
            "libvulkan1",
            "libvulkan_radeon",
            fedora_and_suse,
        ),
    ] {
        desk.write(
            "etc/os-release",
            &format!("NAME=\"ID=arch\"\n{release}\nVERSION_ID=1\n"),
        );
        desk.cards(&[card("Good card")]);
        assert_eq!(packages(&desk), names.map(Some), "{release}");
        desk.answer("\"NoLoader\"");
        assert_eq!(packages(&desk)[0], Some(loader), "{release}");
        desk.cards(&[]);
        assert_eq!(packages(&desk)[0], Some(amd), "{release}");
    }

    desk.cards(&[card("Good card")]);
    desk.write("etc/os-release", "ID=gentoo\n");
    assert_eq!(packages(&desk), [None; 8]);
    desk.remove("etc/os-release");
    assert_eq!(packages(&desk), [None; 8]);
    desk.write("usr/lib/os-release", "ID=debian\n");
    assert_eq!(packages(&desk), debian.map(Some));
}

/// What the check names for a card of `vendor` that no driver shows.
fn driver_hint(desk: &Desk, vendor: &str) -> Vec<Problem> {
    desk.plug_in("0000:03:00.0", "0x030000", vendor);
    desk.cards(&[]);
    desk.problems()
}

#[test]
fn an_nvidia_card_on_arch_gets_the_driver_for_the_running_kernel() {
    let desk = Desk::new();
    // Every kernel is installed, none with its headers; only the running one counts.
    for (release, pkgbase) in [
        ("6.12.62-1-lts", "linux-lts"),
        ("7.3.8-zen1-1-zen", "linux-zen"),
        ("7.3.8-hardened1-1-hardened", "linux-hardened"),
        ("7.3.8-2-cachyos", "linux-cachyos"),
        ("6.12.62-rt14-1-rt-lts", "linux-rt-lts"),
        ("6.12.117-1-MANJARO", "linux612"),
        ("7.3.9-arch1-1", ""),
        // No package is called so.
        ("7.3.8-zen2-1-zen", "Linux Zen"),
        ("7.3.8-zen3-1-zen", "-zen"),
        ("7.3.8-zen4-1-zen", "linux-zen/../linux"),
    ] {
        desk.write(
            &format!("usr/lib/modules/{release}/pkgbase"),
            &format!("{pkgbase}\n"),
        );
    }
    // Built by hand: modules without the name of a package.
    desk.write("usr/lib/modules/7.3.8/modules.dep", "");
    // Outside the folder of the modules.
    desk.write("usr/lib/lts/pkgbase", "linux-lts\n");
    desk.write("usr/lib/modules/pkgbase", "linux\n");
    let wants = |package: Option<&'static str>, headers: Option<&str>| {
        vec![Problem::NoGraphicsDriver {
            maker: Maker::Nvidia,
            installed: false,
            package,
            headers: headers.map(str::to_owned),
        }]
    };
    let running = |release: &str| desk.write("proc/sys/kernel/osrelease", &format!("{release}\n"));
    let dkms = Some("nvidia-open-dkms");
    for (release, package, headers) in [
        ("7.3.8-arch1-1", Some("nvidia-open"), None),
        ("6.12.62-1-lts", Some("nvidia-open-lts"), None),
        ("7.3.8-zen1-1-zen", dkms, Some("linux-zen-headers")),
        (
            "7.3.8-hardened1-1-hardened",
            dkms,
            Some("linux-hardened-headers"),
        ),
        ("7.3.8-2-cachyos", dkms, Some("linux-cachyos-headers")),
        ("6.12.62-rt14-1-rt-lts", dkms, Some("linux-rt-lts-headers")),
        ("6.12.117-1-MANJARO", dkms, Some("linux612-headers")),
        // No package can be named for the headers.
        ("7.3.8", None, None),
        ("7.3.9-arch1-1", None, None),
        ("7.3.8-zen2-1-zen", None, None),
        ("7.3.8-zen3-1-zen", None, None),
        ("7.3.8-zen4-1-zen", None, None),
        // Named like Arch's kernels, and no package says so.
        ("6.12.0-1-lts", None, None),
        ("../lts", None, None),
        (".", None, None),
    ] {
        running(release);
        assert_eq!(
            driver_hint(&desk, "0x10de"),
            wants(package, headers),
            "{release}"
        );
    }
    desk.remove("proc/sys/kernel/osrelease");
    assert_eq!(driver_hint(&desk, "0x10de"), wants(None, None));

    // Headers that dkms cannot build against are none.
    desk.write("usr/lib/modules/7.3.8-zen1-1-zen/build/Makefile", "");
    desk.write("usr/lib/modules/7.3.8-zen1-1-zen/build/include", "");
    running("7.3.8-zen1-1-zen");
    assert_eq!(
        driver_hint(&desk, "0x10de"),
        wants(dkms, Some("linux-zen-headers"))
    );
    desk.remove("usr/lib/modules/7.3.8-zen1-1-zen/build/include");
    // With them, dkms builds the driver for any kernel.
    for (release, package) in [
        ("7.3.8-zen1-1-zen", dkms),
        ("7.3.8", dkms),
        ("7.3.8-zen2-1-zen", dkms),
        ("7.3.8-arch1-1", Some("nvidia-open")),
        ("6.12.62-1-lts", Some("nvidia-open-lts")),
    ] {
        desk.write(
            &format!("usr/lib/modules/{release}/build/include/linux/version.h"),
            "",
        );
        running(release);
        assert_eq!(
            driver_hint(&desk, "0x10de"),
            wants(package, None),
            "{release} with headers"
        );
    }

    // The kernel decides, not the distribution's name.
    for (os, release, package, headers) in [
        (
            "ID=cachyos\nID_LIKE=arch",
            "6.12.62-1-lts",
            Some("nvidia-open-lts"),
            None,
        ),
        (
            "ID=endeavouros\nID_LIKE=arch",
            "7.3.8-arch1-1",
            Some("nvidia-open"),
            None,
        ),
        (
            "ID=arch",
            "7.3.8-2-cachyos",
            dkms,
            Some("linux-cachyos-headers"),
        ),
        (
            "ID=manjaro\nID_LIKE=arch",
            "6.12.117-1-MANJARO",
            dkms,
            Some("linux612-headers"),
        ),
    ] {
        desk.write("etc/os-release", &format!("{os}\n"));
        running(release);
        assert_eq!(
            driver_hint(&desk, "0x10de"),
            wants(package, headers),
            "{os} {release}"
        );
    }
}

#[test]
fn only_an_nvidia_driver_whose_module_the_running_kernel_has_waits_for_a_restart() {
    let desk = Desk::new();
    desk.write("usr/share/vulkan/icd.d/nvidia_icd.json", "");
    let wants = |installed, package, headers: Option<&str>| {
        vec![Problem::NoGraphicsDriver {
            maker: Maker::Nvidia,
            installed,
            package,
            headers: headers.map(str::to_owned),
        }]
    };
    let modules = |release: &str, listed: &str| {
        desk.write(&format!("usr/lib/modules/{release}/modules.dep"), listed);
    };
    let others = "kernel/drivers/net/ethernet/nvidia/forcedeth.ko.zst:\n\
        kernel/drivers/acpi/apei/ghes-nvidia.ko.zst:\n\
        extramodules/nvidia-drm.ko.zst: extramodules/nvidia-modeset.ko.zst\n\
        extramodules/nvidia.ko.zst.old:\n";
    let open = Some("nvidia-open");
    // Nobody can say which modules the kernel has.
    assert_eq!(driver_hint(&desk, "0x10de"), wants(true, open, None));
    // Only the driver's other package is installed.
    modules("7.3.8-arch1-1", others);
    assert_eq!(driver_hint(&desk, "0x10de"), wants(false, open, None));
    for module in [
        "extramodules/nvidia.ko.zst:\n",
        "updates/dkms/nvidia.ko.xz: kernel/drivers/video/fbdev/core/fb.ko.xz\n",
        "/usr/lib/modules/7.3.8-arch1-1/extra/nvidia.ko:\n",
    ] {
        modules("7.3.8-arch1-1", &format!("{others}{module}"));
        assert_eq!(
            driver_hint(&desk, "0x10de"),
            wants(true, open, None),
            "{module}"
        );
    }

    // dkms built nothing for a kernel without its headers.
    desk.write("proc/sys/kernel/osrelease", "7.3.8-zen1-1-zen\n");
    desk.write("usr/lib/modules/7.3.8-zen1-1-zen/pkgbase", "linux-zen\n");
    modules("7.3.8-zen1-1-zen", others);
    let dkms = Some("nvidia-open-dkms");
    let headers = Some("linux-zen-headers");
    assert_eq!(driver_hint(&desk, "0x10de"), wants(false, dkms, headers));
    // A laptop plays on its other card meanwhile.
    desk.plug_in("0000:00:02.0", "0x030000", "0x8086");
    let built_in = Card {
        kind: Kind::BuiltIn,
        maker: Maker::Intel,
        ..card("In the processor")
    };
    desk.cards(&[built_in]);
    assert_eq!(
        desk.problems(),
        [Problem::UnusedCard {
            maker: Maker::Nvidia,
            installed: false,
            package: dkms,
            headers: headers.map(str::to_owned),
        }]
    );
    desk.remove("sys/bus/pci/devices/0000:00:02.0/class");
    // A module built before, or one that came built for the kernel.
    modules(
        "7.3.8-zen1-1-zen",
        &format!("{others}extramodules/nvidia.ko.zst:\n"),
    );
    assert_eq!(driver_hint(&desk, "0x10de"), wants(true, dkms, headers));

    // Updated and not restarted: the running kernel's modules are gone.
    desk.write("proc/sys/kernel/osrelease", "7.3.7-zen1-1-zen\n");
    assert_eq!(driver_hint(&desk, "0x10de"), wants(true, None, None));

    // Elsewhere the driver's file alone still says it.
    desk.write("proc/sys/kernel/osrelease", "7.3.8-arch1-1\n");
    modules("7.3.8-arch1-1", others);
    for os in ["ID=debian", "ID=fedora", "ID=gentoo"] {
        desk.write("etc/os-release", &format!("{os}\n"));
        assert_eq!(
            driver_hint(&desk, "0x10de"),
            wants(true, None, None),
            "{os}"
        );
    }
}

#[test]
fn with_nvidias_dkms_installed_every_kernel_wants_its_headers() {
    let desk = Desk::new();
    // Built for `linux` by an earlier hint, which dkms's package cannot be installed beside.
    let open = Some("nvidia-open");
    let wants = |package, headers: Option<&str>| {
        vec![Problem::NoGraphicsDriver {
            maker: Maker::Nvidia,
            installed: false,
            package,
            headers: headers.map(str::to_owned),
        }]
    };
    desk.write("usr/lib/modules/6.12.62-1-lts/pkgbase", "linux-lts\n");
    // Not the sources dkms builds NVIDIA's module from.
    desk.write("usr/src/nvidia-620.85.02/Makefile", "");
    desk.write("usr/src/linux-7.3.8/dkms.conf", "");
    assert_eq!(driver_hint(&desk, "0x10de"), wants(open, None));
    desk.write("usr/src/nvidia-620.85.02/dkms.conf", "");
    let dkms = Some("nvidia-open-dkms");
    assert_eq!(
        driver_hint(&desk, "0x10de"),
        wants(dkms, Some("linux-headers"))
    );
    desk.write("proc/sys/kernel/osrelease", "6.12.62-1-lts\n");
    assert_eq!(
        driver_hint(&desk, "0x10de"),
        wants(dkms, Some("linux-lts-headers"))
    );
    desk.write(
        "usr/lib/modules/6.12.62-1-lts/build/include/linux/version.h",
        "",
    );
    assert_eq!(driver_hint(&desk, "0x10de"), wants(dkms, None));
}

#[test]
fn the_running_kernel_changes_no_other_hint() {
    let desk = Desk::new();
    desk.write("usr/lib/modules/6.12.62-1-lts/pkgbase", "linux-lts\n");
    desk.write("usr/lib/modules/7.3.8-zen1-1-zen/pkgbase", "linux-zen\n");
    let wants = |maker, package| {
        vec![Problem::NoGraphicsDriver {
            maker,
            installed: false,
            package,
            headers: None,
        }]
    };
    let mesa = Some("mesa-vulkan-drivers");
    for release in [
        "7.3.8-arch1-1",
        "6.12.62-1-lts",
        "7.3.8-zen1-1-zen",
        "7.3.8",
    ] {
        desk.write("proc/sys/kernel/osrelease", &format!("{release}\n"));
        for (os, amd, intel, nvidia) in [
            ("ID=arch", Some("vulkan-radeon"), Some("vulkan-intel"), None),
            ("ID=debian", mesa, mesa, Some(None)),
            ("ID=ubuntu\nID_LIKE=debian", mesa, mesa, Some(None)),
            ("ID=fedora", mesa, mesa, Some(None)),
            (
                "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"",
                Some("libvulkan_radeon"),
                Some("libvulkan_intel"),
                Some(None),
            ),
            ("ID=gentoo", None, None, Some(None)),
        ] {
            desk.write("etc/os-release", &format!("{os}\n"));
            let at = format!("{os} {release}");
            assert_eq!(driver_hint(&desk, "0x1002"), wants(Maker::Amd, amd), "{at}");
            assert_eq!(
                driver_hint(&desk, "0x8086"),
                wants(Maker::Intel, intel),
                "{at}"
            );
            // Arch's own is what the kernel changes.
            if let Some(nvidia) = nvidia {
                assert_eq!(
                    driver_hint(&desk, "0x10de"),
                    wants(Maker::Nvidia, nvidia),
                    "{at}"
                );
            }
        }
    }
}

/// What each problem names as its package.
fn packages(desk: &Desk) -> Vec<Option<&'static str>> {
    let package = |problem| match problem {
        Problem::NoVulkanLoader { package }
        | Problem::NoGraphicsDriver { package, .. }
        | Problem::MissingProgram { package, .. }
        | Problem::NoDesktopPortal { package } => package,
        other => panic!("{other:?} names no package"),
    };
    desk.problems().into_iter().map(package).collect()
}
