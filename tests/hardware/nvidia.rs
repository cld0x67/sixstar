//! An NVIDIA card on NVIDIA's own driver: the kernel's mode setting and the device nodes the
//! sandbox needs, `nvidia-modprobe` stood in for, NVIDIA's own shader cache and HDR.

use std::fs::{self, File};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use sixstar::engine::hardware::{Card, DriverId, Feature, Maker, OldDriver, Problem, Sandbox};
use sixstar::engine::setup;

use crate::desk::{Desk, GIB, card};

/// What the stand-in for `nvidia-modprobe` was called with, one call a line.
const CALLS: &str = "modprobe-calls";
/// It writes down each call and makes the nodes that call makes, as the real tool does.
const MAKES_NODES: &str = r#"root="${0%/usr/bin/*}"
echo "$*" >> "$root/modprobe-calls"
case "$*" in
  "-c=0") : > "$root/dev/nvidiactl"; : > "$root/dev/nvidia0" ;;
  "-u -c=0") : > "$root/dev/nvidia-uvm" ;;
  "-m") : > "$root/dev/nvidia-modeset" ;;
esac"#;
/// It writes down each call and makes nothing, as on a computer whose module will not load.
const MAKES_NOTHING: &str = r#"root="${0%/usr/bin/*}"
echo "$*" >> "$root/modprobe-calls""#;

fn geforce() -> Card {
    let mut card = Card {
        maker: Maker::Nvidia,
        ..card("GeForce RTX 5070")
    };
    card.driver.id = DriverId::Nvidia;
    card.driver.version = "620.85.02".to_owned();
    card.driver.number = [620, 85, 2];
    card
}

/// Arch Linux with an NVIDIA card on its own driver, every node there and mode setting on.
fn nvidia_desk() -> Desk {
    let desk = Desk::new();
    desk.plug_in("0000:03:00.0", "0x030000", "0x10de");
    desk.cards(&[geforce()]);
    desk.nvidia_hardware();
    desk
}

fn calls(desk: &Desk) -> Option<String> {
    fs::read_to_string(desk.path().join(CALLS)).ok()
}

fn missing(node: &str) -> Problem {
    Problem::NvidiaDeviceMissing {
        node: PathBuf::from(node),
    }
}

#[test]
fn an_nvidia_card_with_its_nodes_and_mode_setting_has_no_problem() {
    let desk = nvidia_desk();
    desk.program("usr/bin/nvidia-modprobe", MAKES_NODES);
    assert_eq!(desk.problems(), []);
    assert_eq!(calls(&desk), None, "nothing was missing");
}

/// The sandbox's Wayland window needs NVIDIA's kernel mode setting; without the sandbox nothing of
/// it blocks.
#[test]
fn mode_setting_off_blocks_the_sandbox_alone() {
    let mut desk = nvidia_desk();
    let modeset = "sys/module/nvidia_drm/parameters/modeset";
    for value in [Some("N\n"), Some("\n"), None] {
        match value {
            Some(value) => drop(desk.write(modeset, value)),
            None => desk.remove(modeset),
        }
        for sandbox in [Sandbox::Works, Sandbox::Untried] {
            desk.needs.sandbox = sandbox;
            let problems = desk.problems();
            assert_eq!(problems, [Problem::NvidiaModesetOff], "{value:?}");
            assert!(problems[0].blocks());
        }
        desk.needs.sandbox = Sandbox::Off;
        assert_eq!(desk.problems(), [], "{value:?} with the sandbox off");
        desk.needs.sandbox = Sandbox::Works;
    }
    desk.write(modeset, "Y\n");
    assert_eq!(desk.problems(), []);
}

/// Each missing node gets the call that makes it, each call once and in the order Steam's container
/// makes them, before the check looks again.
#[test]
fn missing_nodes_are_made_by_nvidia_modprobe_first() {
    let desk = nvidia_desk();
    desk.program("usr/bin/nvidia-modprobe", MAKES_NODES);
    for node in [
        "dev/nvidiactl",
        "dev/nvidia0",
        "dev/nvidia-uvm",
        "dev/nvidia-modeset",
    ] {
        desk.remove(node);
    }
    assert_eq!(desk.problems(), []);
    assert_eq!(calls(&desk).as_deref(), Some("-c=0\n-u -c=0\n-m\n"));

    // One node alone gets its own call alone.
    fs::remove_file(desk.path().join(CALLS)).unwrap();
    desk.remove("dev/nvidia-uvm");
    assert_eq!(desk.problems(), []);
    assert_eq!(calls(&desk).as_deref(), Some("-u -c=0\n"));
}

/// A node the tool could not make, or the tool itself missing, blocks with the node named.
#[test]
fn a_node_still_missing_blocks_with_its_name() {
    let desk = nvidia_desk();
    desk.program("usr/bin/nvidia-modprobe", MAKES_NOTHING);
    desk.remove("dev/nvidia0");
    desk.remove("dev/nvidia-modeset");
    let problems = desk.problems();
    assert_eq!(
        problems,
        [missing("/dev/nvidia0"), missing("/dev/nvidia-modeset")]
    );
    assert!(problems.iter().all(Problem::blocks));
    assert_eq!(calls(&desk).as_deref(), Some("-c=0\n-m\n"));

    // The UVM node outlives its module: the module missing alone asks for the node again.
    desk.write("dev/nvidia0", "");
    desk.write("dev/nvidia-modeset", "");
    fs::remove_file(desk.path().join(CALLS)).unwrap();
    fs::remove_dir(desk.path().join("sys/module/nvidia_uvm")).unwrap();
    assert_eq!(desk.problems(), [missing("/dev/nvidia-uvm")]);
    assert_eq!(calls(&desk).as_deref(), Some("-u -c=0\n"));

    // Without the tool nothing runs.
    fs::create_dir_all(desk.path().join("sys/module/nvidia_uvm")).unwrap();
    fs::remove_file(desk.path().join(CALLS)).unwrap();
    desk.remove("usr/bin/nvidia-modprobe");
    desk.remove("dev/nvidiactl");
    assert_eq!(desk.problems(), [missing("/dev/nvidiactl")]);
    assert_eq!(calls(&desk), None);
}

/// No tool makes a render node, and any card's will do.
#[test]
fn no_render_node_blocks_and_asks_no_tool() {
    let desk = nvidia_desk();
    desk.program("usr/bin/nvidia-modprobe", MAKES_NODES);
    desk.remove("dev/dri/renderD128");
    desk.write("dev/dri/card1", "");
    assert_eq!(desk.problems(), [missing("/dev/dri/renderD*")]);
    assert_eq!(calls(&desk), None);
    desk.write("dev/dri/renderD129", "");
    assert_eq!(desk.problems(), []);
}

/// Without the sandbox the driver makes its nodes itself; on other cards and on Mesa's driver for
/// NVIDIA cards no NVIDIA node counts.
#[test]
fn nodes_count_only_for_nvidia_s_driver_in_the_sandbox() {
    let mut desk = nvidia_desk();
    desk.program("usr/bin/nvidia-modprobe", MAKES_NODES);
    for node in [
        "dev/nvidiactl",
        "dev/nvidia0",
        "dev/nvidia-uvm",
        "dev/nvidia-modeset",
        "dev/dri/renderD128",
        "sys/module/nvidia_drm/parameters/modeset",
    ] {
        desk.remove(node);
    }
    desk.needs.sandbox = Sandbox::Off;
    assert_eq!(desk.problems(), []);

    desk.needs.sandbox = Sandbox::Works;
    let mut mesa = geforce();
    mesa.driver.id = DriverId::Other;
    desk.cards(&[mesa]);
    assert_eq!(desk.problems(), []);

    desk.plug_in("0000:03:00.0", "0x030000", "0x1002");
    desk.cards(&[card("Good card")]);
    assert_eq!(desk.problems(), []);
    assert_eq!(calls(&desk), None);
}

/// Inside a Flatpak sandbox the game cannot start whatever the NVIDIA nodes are, so nobody looks
/// for them: the tool that makes them is not run.
#[test]
fn inside_flatpak_no_nvidia_node_is_asked_for() {
    let desk = nvidia_desk();
    desk.program("usr/bin/nvidia-modprobe", MAKES_NOTHING);
    desk.remove("dev/nvidia0");
    let info = desk.write(
        ".flatpak-info",
        "[Application]\nname=com.valvesoftware.Steam\n",
    );
    assert_eq!(desk.problems(), [Problem::FlatpakSandbox { steam: true }]);
    assert_eq!(calls(&desk), None);

    // The same computer outside of it runs the tool, and names the node.
    fs::remove_file(info).expect("take the marker away");
    assert_eq!(desk.problems(), [missing("/dev/nvidia0")]);
    assert_eq!(calls(&desk).as_deref(), Some("-c=0\n"));
}

/// A node this user may not read and write blocks with its name; NVIDIA's capability nodes, which
/// no game opens, do not count.
#[test]
fn a_node_this_user_cannot_open_alone_blocks_with_its_name() {
    let desk = nvidia_desk();
    let lock = |node: &str, mode| {
        let path = desk.path().join(node);
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    desk.write("dev/nvidia1", "");
    desk.write("dev/nvidia-caps/nvidia-cap1", "");
    lock("dev/nvidia1", 0o060);
    lock("dev/nvidia-uvm", 0o066);
    lock("dev/nvidia-caps/nvidia-cap1", 0o400);
    lock("dev/nvidia0", 0o600);
    let problems = desk.problems();
    let locked = |node: &str| Problem::NvidiaDeviceLocked {
        node: PathBuf::from(node),
    };
    assert_eq!(
        problems,
        [locked("/dev/nvidia-uvm"), locked("/dev/nvidia1")]
    );
    assert!(problems.iter().all(Problem::blocks));
}

/// NVIDIA's own shader cache past the 4 GiB its index covers is advice naming the folder; the
/// files are counted below every folder of it, links left out, and nothing is deleted.
#[test]
fn a_shader_cache_past_4_gib_names_its_folder() {
    let mut desk = nvidia_desk();
    let data = desk.path().join("data");
    desk.needs.data_folder.clone_from(&data);
    let folder = data.join("game/cache/gl-shader-cache");
    assert_eq!(folder, setup::nvidia_shader_cache(&data, None));
    desk.needs.nvidia_shader_cache.clone_from(&folder);
    let sized = |path: PathBuf, bytes: u64| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Sparse: the size counts, and no disk is filled.
        File::create(&path).unwrap().set_len(bytes).unwrap();
        path
    };
    let big = sized(folder.join("GLCache/a1/b2/one.bin"), 3 * GIB);
    sized(folder.join("GLCache/a1/two.toc"), GIB);
    let outside = sized(desk.path().join("elsewhere.bin"), 2 * GIB);
    symlink(&outside, folder.join("GLCache/linked.bin")).unwrap();
    assert_eq!(desk.problems(), [], "exactly 4 GiB is not past it");

    sized(folder.join("three.bin"), 1);
    let full = Problem::FullNvidiaShaderCache {
        folder,
        size: 4 * GIB + 1,
    };
    let problems = desk.problems();
    assert_eq!(problems, std::slice::from_ref(&full));
    assert!(!problems[0].blocks());
    assert!(big.is_file(), "the check deleted a file");

    // With the sandbox off too, and never for another maker's card.
    desk.needs.sandbox = Sandbox::Off;
    assert_eq!(desk.problems(), [full]);
    desk.plug_in("0000:03:00.0", "0x030000", "0x1002");
    desk.cards(&[card("Good card")]);
    assert_eq!(desk.problems(), []);
}

/// A maker build's start uses its own shader cache, and the check measures and names that folder,
/// not the official larp's.
#[test]
fn a_maker_builds_shader_cache_past_4_gib_is_measured_and_named() {
    let mut desk = nvidia_desk();
    let data = desk.path().join("data");
    let folder = setup::nvidia_shader_cache(&data, Some("fast"));
    assert_eq!(
        folder,
        data.join("game/cache/build-66617374/gl-shader-cache")
    );
    let official = setup::nvidia_shader_cache(&data, None);
    assert_eq!(official, data.join("game/cache/gl-shader-cache"));
    let sized = |path: PathBuf, bytes: u64| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create(&path).unwrap().set_len(bytes).unwrap();
        path
    };
    // The official larp's folder is over the limit too, and is not the one this start uses.
    sized(official.join("official.bin"), 5 * GIB);
    sized(folder.join("GLCache/a1/b2/one.bin"), 3 * GIB);
    sized(folder.join("GLCache/a1/two.toc"), GIB);
    sized(folder.join("three.bin"), 1);
    desk.needs.nvidia_shader_cache.clone_from(&folder);
    let full = Problem::FullNvidiaShaderCache {
        folder,
        size: 4 * GIB + 1,
    };
    assert_eq!(desk.problems(), std::slice::from_ref(&full));
    assert!(!full.blocks());
    // With the official larp chosen again, the top folder is measured instead.
    desk.needs.nvidia_shader_cache = official;
    assert_eq!(
        desk.problems(),
        [Problem::FullNvidiaShaderCache {
            folder: data.join("game/cache/gl-shader-cache"),
            size: 5 * GIB,
        }]
    );
}

#[test]
fn hdr_on_an_nvidia_card_is_advice() {
    let mut desk = nvidia_desk();
    assert_eq!(desk.problems(), []);
    desk.needs.hdr = true;
    let problems = desk.problems();
    assert_eq!(problems, [Problem::HdrOnNvidia]);
    assert!(!problems[0].blocks());
    desk.needs.sandbox = Sandbox::Off;
    assert_eq!(desk.problems(), [Problem::HdrOnNvidia]);

    desk.plug_in("0000:03:00.0", "0x030000", "0x1002");
    desk.cards(&[card("Good card")]);
    assert_eq!(desk.problems(), []);
}

/// From vkd3d-proton's 595 up to 620.73.04, the builds people reported the game's crashes and
/// hangs on included, NVIDIA's driver hears of 620.73.04; below 595 it is told of vkd3d-proton's
/// floor alone.
#[test]
fn an_nvidia_driver_from_595_to_620_73_04_hears_of_the_first_without_the_known_crashes() {
    let desk = nvidia_desk();
    let with = |number: [u32; 3], missing: &[Feature]| {
        let mut card = geforce();
        card.driver.number = number;
        card.driver.version = "what the driver says".to_owned();
        card.missing = missing.to_vec();
        desk.cards(&[card]);
        desk.problems()
    };
    let faulty = Problem::FaultyNvidiaDriver {
        found: "what the driver says".to_owned(),
        wanted: "620.73.04",
    };
    for number in [
        [595, 0, 0],
        [595, 58, 3],
        [595, 99, 0],
        [610, 57, 0],
        [615, 78, 8],
        [620, 73, 3],
    ] {
        let problems = with(number, &[]);
        assert_eq!(problems, std::slice::from_ref(&faulty), "{number:?}");
        assert!(!problems[0].blocks());
    }
    for number in [[620, 73, 4], [620, 85, 2], [700, 0, 0]] {
        assert_eq!(with(number, &[]), [], "{number:?}");
    }
    let old = Problem::OldGraphicsDriver(OldDriver {
        found: "what the driver says".to_owned(),
        needed: "595",
    });
    assert_eq!(with([594, 99, 9], &[]), [old]);
    // A card that cannot start the game hears only of what it lacks.
    let lacking = [Feature::MeshShaders];
    assert_eq!(
        with([600, 0, 0], &lacking),
        [Problem::CardLacks {
            card: "GeForce RTX 5070".to_owned(),
            features: lacking.to_vec(),
            old_driver: None,
        }]
    );
}
