//! What the check finds wrong, with one thing taken away at a time.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::thread;

use sixstar::engine::hardware::{
    Card, DriverId, Feature, Kind, Maker, OldDriver, Problem, SOUND_PROGRAMS, Sandbox,
};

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
    assert_eq!(desk.problems(), [Problem::NamespacesForbidden { message }]);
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
        }]
    );
    // An own card is there, so nobody misses the other one.
    desk.cards(&[card("Good card")]);
    assert_eq!(desk.problems(), []);
}

#[test]
fn an_old_driver_is_advice_unless_a_feature_is_missing() {
    let desk = Desk::new();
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
    for (id, last_old, first_new, needed) in [
        (DriverId::Radv, [26, 0, 9], [26, 1, 0], "Mesa 26.1"),
        (DriverId::Nvidia, [594, 99, 9], [595, 0, 0], "595"),
    ] {
        let advice = with(id, last_old, &[]);
        assert_eq!(advice, [Problem::OldGraphicsDriver(old(needed))]);
        assert_eq!(with(id, first_new, &[]), []);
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
            found,
            needed: asked,
            missing,
        },
    ] = problems[..]
    else {
        panic!("{problems:?}");
    };
    assert!(found > 0, "the folder is not made yet, its disk is there");
    assert_eq!((asked, missing), (needed, needed - found));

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
    let arch = [
        "bubblewrap",
        "pipewire",
        "wireplumber",
        "pipewire-pulse",
        "libpulse",
        "libpulse",
        "xdg-desktop-portal-gtk",
    ];
    let debian = [
        "bubblewrap",
        "pipewire-bin",
        "wireplumber",
        "pipewire-pulse",
        "pulseaudio-utils",
        "pulseaudio-utils",
        "xdg-desktop-portal-gtk",
    ];
    let fedora_and_suse = [
        "bubblewrap",
        "pipewire",
        "wireplumber",
        "pipewire-pulseaudio",
        "pulseaudio-utils",
        "pulseaudio-utils",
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
    assert_eq!(packages(&desk), [None; 7]);
    desk.remove("etc/os-release");
    assert_eq!(packages(&desk), [None; 7]);
    desk.write("usr/lib/os-release", "ID=debian\n");
    assert_eq!(packages(&desk), debian.map(Some));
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
