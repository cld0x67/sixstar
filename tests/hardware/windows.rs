//! The Windows check: what comes back from DXGI and Direct3D 12 through a stand-in asker of the
//! tests' own, larp's folder, its `nv-profile` and Windows' own settings as fixture facts. No test
//! asks a real driver, shows a prompt or changes the registry.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use sixstar::engine::hardware::{
    Card, CardsError, Computer, CpuFeature, Driver, DriverId, Elevated, Facts, Feature, HeapError,
    Kind, Maker, Needs, PageFile, Problem, Raised, Report, Sandbox, SystemFacts, X86_64_V3, cards,
    check, raise_shader_heap,
};
use sixstar::engine::list::{CardMaker, Date, Lists};
use sixstar::engine::setup::Files;
use sixstar::engine::update::Updates;
use tempfile::TempDir;

use crate::stand_in;

const GIB: u64 = 1 << 30;
const RUNTIME: [&str; 3] = ["MSVCP140.dll", "VCRUNTIME140.dll", "VCRUNTIME140_1.dll"];
const NVIDIA: u32 = 0x10de;
const AMD: u32 = 0x1002;
const INTEL: u32 = 0x8086;
/// 2025-06-01 as a Windows FILETIME, the release day of a recent driver.
const DRIVER_DATE: u64 = 133_932_096_000_000_000;
/// 2024-12-05, the release day of a driver from before 2025.
const OLD_DRIVER_DATE: u64 = 133_778_304_000_000_000;
/// 2026-12-02, this month's release of AMD's legacy Polaris/Vega branch.
const RECENT_LEGACY_DATE: u64 = 134_406_432_000_000_000;
/// 2024-08-20, NVIDIA 560.94's release day.
const NVIDIA_2024_DATE: u64 = 133_685_856_000_000_000;
/// 2024-01-25, Intel 31.0.101.5186's release day.
const INTEL_2024_DATE: u64 = 133_506_144_000_000_000;
/// The folder of a desk that a launcher started by a test reads.
const DESK: &str = "SIXSTAR_TEST_DESK";

/// A change to one answer of an adapter.
type Change = fn(&mut Adapter);

/// One adapter as the asking process sends it.
#[derive(Debug, Clone)]
struct Adapter {
    name: &'static str,
    vendor: u32,
    video_memory: u64,
    software: bool,
    remote: bool,
    driver: Option<[u16; 4]>,
    unified_memory: Option<bool>,
    barycentrics: Option<bool>,
    mesh_shader_tier: Option<i32>,
    shader_model: Option<i32>,
    ray_tracing_tier: Option<i32>,
    rebar: Option<bool>,
    driver_date: Option<u64>,
}

/// A card of its own that answers everything larp asks with yes, on a recent driver.
fn good(name: &'static str, vendor: u32, video_memory: u64) -> Adapter {
    Adapter {
        name,
        vendor,
        video_memory,
        software: false,
        remote: false,
        driver: Some(if vendor == NVIDIA {
            [32, 0, 15, 7216]
        } else {
            [32, 0, 24027, 1012]
        }),
        unified_memory: Some(false),
        barycentrics: Some(true),
        mesh_shader_tier: Some(10),
        shader_model: Some(0x66),
        ray_tracing_tier: Some(11),
        rebar: Some(true),
        driver_date: Some(DRIVER_DATE),
    }
}

fn answer(build: Option<u32>, adapters: &[Adapter]) -> String {
    let adapters: Vec<_> = adapters
        .iter()
        .map(|adapter| {
            json!({
                "name": adapter.name,
                "vendor": adapter.vendor,
                "video_memory": adapter.video_memory,
                "software": adapter.software,
                "remote": adapter.remote,
                "driver": adapter.driver,
                "unified_memory": adapter.unified_memory,
                "barycentrics": adapter.barycentrics,
                "mesh_shader_tier": adapter.mesh_shader_tier,
                "shader_model": adapter.shader_model,
                "ray_tracing_tier": adapter.ray_tracing_tier,
                "rebar": adapter.rebar,
                "driver_date": adapter.driver_date,
            })
        })
        .collect();
    json!({"Adapters": {"build": build, "adapters": adapters}}).to_string()
}

/// The desks place byte-sized runtime DLLs beside the stand-in as larp's package does, so the
/// stand-in must not load the system runtime from there.
fn stand_in() -> PathBuf {
    stand_in::built(
        "tests/hardware/windows_stand_in.rs",
        "stand-in",
        &["-C", "target-feature=+crt-static"],
    )
}

/// A computer in a folder: a stand-in for the launcher beside its orders, a `System32` with the
/// Visual C++ runtime, Windows 11 with one good AMD card and enough of everything.
struct Desk {
    folder: TempDir,
    computer: Computer,
    needs: Needs,
}

impl Desk {
    fn new() -> Self {
        let folder = TempDir::with_prefix("desk").expect("a folder for the test");
        let launcher = folder.path().join("sixstar.exe");
        fs::copy(stand_in(), &launcher).expect("place the stand-in");
        let system = folder.path().join("System32");
        fs::create_dir_all(&system).expect("make System32");
        for name in RUNTIME {
            fs::write(system.join(name), "MZ").expect("place the runtime");
        }
        let desk = Self {
            computer: Computer {
                launcher,
                facts: Some(Facts {
                    memory: Some(32 * GIB),
                    threads: Some(24),
                    processor: Some("Test processor".to_owned()),
                    cores: Some(8),
                    features: Some(X86_64_V3.to_vec()),
                    space: Some(500 * GIB),
                    shader_space: None,
                    disk_free: Some(500 * GIB),
                    system_folder: Some(system),
                    gpu_preferences: BTreeMap::new(),
                    page_file: Some(PageFile::SystemManaged {
                        free: Some(100 * GIB),
                    }),
                    gpu_scheduling: Some(2),
                    game_mode: Some(true),
                    windows_build: Some(22_631),
                    windows_edition: Some("Professional".to_owned()),
                    commit_free: Some(100 * GIB),
                }),
            },
            needs: Needs {
                sandbox: Sandbox::Off,
                data_folder: folder.path().join("data"),
                to_download: 0,
                for_shaders: 0,
                cpu_features: &[],
                larp: None,
            },
            folder,
        };
        desk.answer(Some(22_631), &[good("Good card", AMD, 16 * GIB)]);
        desk
    }

    fn path(&self) -> &Path {
        self.folder.path()
    }

    fn facts(&mut self) -> &mut Facts {
        self.computer
            .facts
            .as_mut()
            .expect("facts of the test's own")
    }

    /// Tells the stand-in beside the launcher what to do.
    fn order(&self, text: &str) {
        fs::write(self.path().join("stand-in.txt"), text).expect("write the order");
    }

    fn answer(&self, build: Option<u32>, adapters: &[Adapter]) {
        self.order(&format!(
            "print\nsixstar-cards {}\n",
            answer(build, adapters)
        ));
    }

    fn report(&self) -> Report {
        check(&self.computer, &self.needs)
    }

    fn problems(&self) -> Vec<Problem> {
        self.report().problems
    }

    /// A larp folder of the package's parts but those in `left_out`, its `larp.exe` the stand-in
    /// that answers `nv-profile` as `heap` orders; the Play this desk checks starts it.
    fn larp(&mut self, heap: &str, left_out: &[&str]) -> PathBuf {
        let larp = self.path().join("larp");
        let bin = larp.join("bin");
        fs::create_dir_all(&bin).expect("make bin");
        for folder in ["shader-replace", "dlss", "fsr", "D3D12"] {
            if !left_out.contains(&folder) {
                fs::create_dir_all(bin.join(folder)).expect("make a folder of the package");
            }
        }
        let mut files = vec!["D3D12\\D3D12Core.dll"];
        files.extend(RUNTIME);
        for file in files {
            if !left_out.contains(&file) && bin.join(file).parent().is_some_and(Path::is_dir) {
                fs::write(bin.join(file), "MZ").expect("place a file of the package");
            }
        }
        if !left_out.contains(&"larp.exe") {
            fs::copy(stand_in(), bin.join("larp.exe")).expect("place larp's stand-in");
        }
        fs::write(bin.join("stand-in.txt"), heap).expect("write nv-profile's order");
        self.needs.larp = Some(larp.clone());
        larp
    }
}

fn exe(larp: &Path) -> PathBuf {
    larp.join("bin").join("larp.exe")
}

/// Whether Windows lists a process of this id.
fn is_alive(id: &str) -> bool {
    let output = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {id}"), "/NH", "/FO", "CSV"])
        .output()
        .expect("start tasklist");
    String::from_utf8_lossy(&output.stdout).contains(&format!("\"{id}\""))
}

/// Looks again and again, for 5 s at the most.
fn wait_until(what: &str, mut holds: impl FnMut() -> bool) {
    let start = Instant::now();
    while !holds() {
        assert!(start.elapsed() < Duration::from_secs(5), "never: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// The id the stand-in wrote, once it is whole.
fn written_id(desk: &Desk) -> String {
    let file = desk.path().join("pid.txt");
    let mut id = String::new();
    wait_until("the stand-in writes its id", || {
        id = fs::read_to_string(&file).unwrap_or_default();
        id.trim().parse::<u32>().is_ok()
    });
    id.trim().to_owned()
}

#[test]
fn every_adapter_larp_could_use_comes_back_judged() {
    let desk = Desk::new();
    let mut amd = good("AMD Radeon RX 5700", AMD, 8 * GIB);
    amd.mesh_shader_tier = Some(0);
    amd.shader_model = Some(0x65);
    amd.ray_tracing_tier = Some(0);
    let mut intel = good("Intel(R) UHD Graphics 770", INTEL, 134_217_728);
    intel.driver = Some([31, 0, 101, 5186]);
    intel.unified_memory = Some(true);
    intel.ray_tracing_tier = Some(10);
    let mut software = good("Microsoft Basic Render Driver", 0x1414, 0);
    software.software = true;
    let mut remote = good("Remote card", NVIDIA, 4 * GIB);
    remote.remote = true;
    let display = Adapter {
        name: "Virtual display",
        vendor: 0x15ad,
        video_memory: 0,
        software: false,
        remote: false,
        driver: None,
        unified_memory: None,
        barycentrics: None,
        mesh_shader_tier: None,
        shader_model: None,
        ray_tracing_tier: None,
        rebar: None,
        driver_date: None,
    };
    // Direct3D does not say whether these share the processor's memory: their memory decides.
    let virtual_card = Adapter {
        name: "Virtual card",
        video_memory: 2 * GIB,
        ..display
    };
    let small_card = Adapter {
        name: "Small virtual card",
        video_memory: 512 << 20,
        ..display
    };
    desk.answer(
        Some(22_631),
        &[
            good("NVIDIA GeForce RTX 4070", NVIDIA, 12_878_610_432),
            amd,
            intel,
            software,
            remote,
            display,
            virtual_card,
            small_card,
        ],
    );
    let expected = [
        Card {
            name: "NVIDIA GeForce RTX 4070".to_owned(),
            maker: Maker::Nvidia,
            kind: Kind::Own,
            video_memory: 12_878_610_432,
            driver: Driver {
                id: DriverId::Nvidia,
                name: "NVIDIA".to_owned(),
                version: "572.16".to_owned(),
                number: [572, 16, 0],
            },
            missing: Vec::new(),
            full_ray_tracing: true,
            uuid: None,
        },
        Card {
            name: "AMD Radeon RX 5700".to_owned(),
            maker: Maker::Amd,
            kind: Kind::Own,
            video_memory: 8_589_934_592,
            driver: Driver {
                id: DriverId::Other,
                name: "AMD".to_owned(),
                version: "32.0.24027.1012".to_owned(),
                number: [32, 0, 24027],
            },
            missing: vec![
                Feature::MeshShaders,
                Feature::ShaderModel66,
                Feature::RayTracing,
            ],
            full_ray_tracing: false,
            uuid: None,
        },
        Card {
            name: "Intel(R) UHD Graphics 770".to_owned(),
            maker: Maker::Intel,
            kind: Kind::BuiltIn,
            video_memory: 134_217_728,
            driver: Driver {
                id: DriverId::Other,
                name: "Intel".to_owned(),
                version: "31.0.101.5186".to_owned(),
                number: [31, 0, 101],
            },
            missing: Vec::new(),
            full_ray_tracing: false,
            uuid: None,
        },
        Card {
            name: "Virtual card".to_owned(),
            maker: Maker::Other,
            kind: Kind::Own,
            video_memory: 2_147_483_648,
            driver: Driver {
                id: DriverId::Other,
                name: "other".to_owned(),
                version: String::new(),
                number: [0, 0, 0],
            },
            missing: Vec::new(),
            full_ray_tracing: false,
            uuid: None,
        },
        Card {
            name: "Small virtual card".to_owned(),
            maker: Maker::Other,
            kind: Kind::BuiltIn,
            video_memory: 536_870_912,
            driver: Driver {
                id: DriverId::Other,
                name: "other".to_owned(),
                version: String::new(),
                number: [0, 0, 0],
            },
            missing: Vec::new(),
            full_ray_tracing: false,
            uuid: None,
        },
    ];
    assert_eq!(cards(&desk.computer.launcher).expect("the cards"), expected);
}

#[test]
fn each_missing_capability_is_named_and_tier_1_0_is_advice() {
    let desk = Desk::new();
    let lacks = |feature| {
        vec![Problem::CardLacks {
            card: "Card".to_owned(),
            features: vec![feature],
            old_driver: None,
        }]
    };
    let cases: [(Change, Vec<Problem>); 6] = [
        (
            |card| card.barycentrics = Some(false),
            lacks(Feature::Barycentrics),
        ),
        (
            |card| card.mesh_shader_tier = Some(0),
            lacks(Feature::MeshShaders),
        ),
        (
            |card| card.shader_model = Some(0x65),
            lacks(Feature::ShaderModel66),
        ),
        (
            |card| card.ray_tracing_tier = Some(0),
            lacks(Feature::RayTracing),
        ),
        (
            |card| card.ray_tracing_tier = Some(10),
            vec![Problem::PartialRayTracing {
                card: "Card".to_owned(),
            }],
        ),
        (|card| card.ray_tracing_tier = Some(12), Vec::new()),
    ];
    for (change, expected) in cases {
        let mut card = good("Card", AMD, 16 * GIB);
        change(&mut card);
        desk.answer(Some(22_631), std::slice::from_ref(&card));
        assert_eq!(desk.problems(), expected, "{card:?}");
    }
}

/// Windows 10's own Direct3D stops at shader model 6.5: on a build before 22000 the card keeps its
/// place, the NVIDIA release is chosen for it, and only the advice says that nobody could check.
#[test]
fn before_build_22000_nothing_is_known_and_the_nvidia_card_and_its_larp_stay_chosen() {
    let desk = Desk::new();
    let mut nvidia = good("NVIDIA GeForce RTX 3060", NVIDIA, 12 * GIB);
    nvidia.shader_model = Some(0x65);
    desk.answer(Some(19_045), &[nvidia]);
    let report = desk.report();
    assert_eq!(
        report.problems,
        [Problem::CapabilitiesUnknown {
            card: "NVIDIA GeForce RTX 3060".to_owned(),
        }]
    );
    let expected = Card {
        name: "NVIDIA GeForce RTX 3060".to_owned(),
        maker: Maker::Nvidia,
        kind: Kind::Own,
        video_memory: 12_884_901_888,
        driver: Driver {
            id: DriverId::Nvidia,
            name: "NVIDIA".to_owned(),
            version: "572.16".to_owned(),
            number: [572, 16, 0],
        },
        missing: Vec::new(),
        full_ray_tracing: false,
        uuid: None,
    };
    assert_eq!(report.card.as_ref(), Some(&expected));
    let config = desk.path().join("config");
    fs::create_dir_all(&config).expect("make the config folder");
    let updates = Updates::start(
        Lists::open(&config),
        &config,
        CardMaker::of(&expected),
        false,
        |_| {},
    )
    .expect("the update thread");
    let files = Files::for_start(
        &updates,
        Some(&expected),
        &sixstar::engine::state::Sources::default(),
    )
    .expect("the files of the list");
    let larp = files.larp.as_ref().expect("the official larp's package");
    assert_eq!(
        (larp.addresses.first().map(String::as_str), files.maker),
        (
            Some(
                "https://git.larpcity.xyz/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-windows-FULL.zip"
            ),
            Some(CardMaker::Nvidia)
        )
    );
    // An answer for a build nobody could read is no more known.
    desk.answer(None, &[good("Card", AMD, 16 * GIB)]);
    assert_eq!(
        desk.problems(),
        [Problem::CapabilitiesUnknown {
            card: "Card".to_owned(),
        }]
    );
}

#[test]
fn a_question_windows_cannot_answer_is_unknown_never_missing() {
    let desk = Desk::new();
    let unknown = vec![Problem::CapabilitiesUnknown {
        card: "Card".to_owned(),
    }];
    let cases: [Change; 4] = [
        |card| card.barycentrics = None,
        |card| card.mesh_shader_tier = None,
        |card| card.shader_model = None,
        // Not known to be tier 1.0 either: no advice of a partial ray tracing.
        |card| card.ray_tracing_tier = None,
    ];
    for change in cases {
        let mut card = good("Card", AMD, 16 * GIB);
        change(&mut card);
        desk.answer(Some(22_631), std::slice::from_ref(&card));
        assert_eq!(desk.problems(), unknown, "{card:?}");
    }
}

#[test]
fn a_card_of_its_own_that_can_run_larp_and_has_more_memory_is_picked() {
    let desk = Desk::new();
    let mut built_in = good("Intel(R) Iris(R) Xe Graphics", INTEL, 128 << 20);
    built_in.unified_memory = Some(true);
    let mut old = good("AMD Radeon RX 5700 XT", AMD, 16 * GIB);
    old.mesh_shader_tier = Some(0);
    let cases = [
        // A laptop: Windows names the card built into the processor first.
        (
            vec![
                built_in,
                good("NVIDIA GeForce RTX 3070 Laptop GPU", NVIDIA, 8 * GIB),
            ],
            "NVIDIA GeForce RTX 3070 Laptop GPU",
        ),
        (
            vec![old, good("NVIDIA GeForce RTX 3070", NVIDIA, 8 * GIB)],
            "NVIDIA GeForce RTX 3070",
        ),
        (
            vec![
                good("NVIDIA GeForce RTX 3070", NVIDIA, 8 * GIB),
                good("AMD Radeon RX 7800 XT", AMD, 16 * GIB),
            ],
            "AMD Radeon RX 7800 XT",
        ),
    ];
    for (adapters, picked) in cases {
        desk.answer(Some(22_631), &adapters);
        let report = desk.report();
        assert_eq!(
            report.card.map(|card| card.name).as_deref(),
            Some(picked),
            "{adapters:?}"
        );
    }
}

/// PB5-a: the report carries the computer's facts beside the card, memory, threads and display;
/// a fact Windows did not give is absent, and its row does not show.
#[test]
fn the_report_carries_the_computers_facts() {
    let desk = Desk::new();
    desk.answer(
        Some(22_631),
        &[good("AMD Radeon RX 7800 XT", AMD, 16 * GIB)],
    );
    let report = desk.report();
    assert_eq!((report.threads, report.display), (Some(24), None));
    assert_eq!(
        (
            report
                .card
                .as_ref()
                .map(|card| card.driver.version.as_str()),
            report.system.clone(),
        ),
        (
            Some("32.0.24027.1012"),
            SystemFacts {
                processor: Some("Test processor".to_owned()),
                cores: Some(8),
                card_family: Some("rdna3"),
                driver_date: Some(Date {
                    year: 2025,
                    month: 6,
                    day: 1,
                }),
                disk_free: Some(500 * GIB),
                windows_build: Some(22_631),
                rebar: Some(true),
                hags: Some(true),
                game_mode: Some(true),
            }
        )
    );

    // Every fact Windows does not give stays absent, and none of their rows shows.
    let mut absent = Desk::new();
    let mut card = good("Card", AMD, 16 * GIB);
    card.rebar = None;
    card.driver_date = None;
    absent.answer(Some(22_631), &[card]);
    let facts = absent.facts();
    facts.processor = None;
    facts.cores = None;
    facts.features = None;
    facts.disk_free = None;
    facts.windows_build = None;
    facts.windows_edition = None;
    facts.gpu_scheduling = None;
    facts.game_mode = None;
    facts.commit_free = None;
    let report = absent.report();
    assert_eq!(report.system, SystemFacts::default());
    assert_eq!(report.problems, Vec::new());
}

#[test]
fn a_driver_that_crashes_is_named_as_crashed_and_the_launcher_lives_on() {
    let desk = Desk::new();
    for (order, status) in [
        ("exit 101\n", "exit code: 101"),
        // Rust's abort ends a Windows process with STATUS_STACK_BUFFER_OVERRUN.
        ("abort\n", "exit code: 0xc0000409"),
    ] {
        desk.order(order);
        let Err(CardsError::Crashed { status: found }) = cards(&desk.computer.launcher) else {
            panic!("{order} is no crash");
        };
        assert_eq!(found, status, "{order}");
        assert_eq!(
            desk.problems(),
            [Problem::GraphicsDriverCrashed {
                status: status.to_owned(),
            }],
            "{order}"
        );
    }
}

/// DXGI that refuses is the drivers' answer; an asker that says nothing readable is the launcher's
/// own fault, which blocks nothing.
#[test]
fn a_refusal_and_an_answer_nobody_can_read_have_problems_of_their_own() {
    let desk = Desk::new();
    desk.order("print\nsixstar-cards {\"Refused\":\"no DXGI factory\"}\n");
    assert_eq!(
        desk.problems(),
        [Problem::GraphicsDriverRefused {
            reason: "no DXGI factory".to_owned(),
        }]
    );
    for order in ["print\n", "print\nsixstar-cards {\"Adapters\":{}}\n"] {
        desk.order(order);
        let problems = desk.problems();
        assert!(
            matches!(problems[..], [Problem::CardsUnknown { .. }]),
            "{order}: {problems:?}"
        );
    }
}

#[test]
fn a_driver_that_hangs_is_given_up_within_10_s_and_ended() {
    let desk = Desk::new();
    desk.order("hang\n");
    let start = Instant::now();
    assert_eq!(
        desk.problems(),
        [Problem::GraphicsDriverHung {
            after: Duration::from_secs(8),
        }]
    );
    assert!(start.elapsed() < Duration::from_secs(10), "too late");
    let id = written_id(&desk);
    wait_until("the stand-in is gone", || !is_alive(&id));
}

#[test]
#[ignore = "the launcher that the next test starts and kills"]
fn launcher_asking_a_hanging_driver() {
    let folder = PathBuf::from(env::var_os(DESK).expect("only a test starts this"));
    // The test that started this ends it long before the 8 s are over.
    drop(cards(&folder.join("sixstar.exe")));
}

#[test]
fn the_asker_ends_with_a_launcher_that_is_killed() {
    let desk = Desk::new();
    desk.order("hang\n");
    let mut launcher = Command::new(env::current_exe().expect("the test knows its own file"))
        .args([
            "--exact",
            "windows::launcher_asking_a_hanging_driver",
            "--ignored",
        ])
        .env(DESK, desk.path())
        .spawn()
        .expect("start the launcher");
    let id = written_id(&desk);
    launcher.kill().expect("kill the launcher");
    launcher.wait().expect("the launcher ends");
    wait_until("the asker is gone", || !is_alive(&id));
}

#[test]
fn a_helper_of_a_driver_that_stays_behind_does_not_block_and_ends() {
    let desk = Desk::new();
    desk.order(&format!(
        "helper\nsixstar-cards {}\n",
        answer(Some(22_631), &[good("Card", AMD, 16 * GIB)])
    ));
    let start = Instant::now();
    assert!(matches!(
        cards(&desk.computer.launcher),
        Err(CardsError::Ask(_))
    ));
    assert!(start.elapsed() < Duration::from_secs(10), "too late");
    let id = written_id(&desk);
    wait_until("the helper is gone", || !is_alive(&id));
}

#[test]
fn no_adapter_is_the_one_problem_that_blocks() {
    let mut desk = Desk::new();
    let mut software = good("Microsoft Basic Render Driver", 0x1414, 0);
    software.software = true;
    desk.answer(Some(22_631), &[software]);
    desk.facts().memory = Some(4 * GIB);
    desk.facts().space = Some(GIB);
    desk.needs.to_download = 2 * GIB;
    let report = desk.report();
    assert_eq!(report.cards, Vec::<Card>::new());
    assert_eq!(report.problems, [Problem::NoGraphicsCard]);
}

#[test]
fn blocking_problems_come_in_the_order_a_person_fixes_them() {
    let mut desk = Desk::new();
    let mut card = good("Small card", AMD, 3 * GIB);
    card.ray_tracing_tier = Some(0);
    desk.answer(Some(22_631), &[card]);
    desk.facts().memory = Some(4 * GIB);
    desk.facts().space = Some(10 * GIB);
    desk.needs.to_download = 20 * GIB;
    let empty = desk.path().join("Empty32");
    fs::create_dir_all(&empty).expect("make an empty System32");
    desk.facts().system_folder = Some(empty);
    let mut left_out = vec!["shader-replace"];
    left_out.extend(RUNTIME);
    desk.larp("print\n", &left_out);
    desk.facts().features = Some(
        X86_64_V3
            .iter()
            .copied()
            .filter(|feature| *feature != CpuFeature::Avx2)
            .collect(),
    );
    desk.needs.cpu_features = X86_64_V3;
    assert_eq!(
        desk.problems(),
        [
            Problem::CardLacks {
                card: "Small card".to_owned(),
                features: vec![Feature::RayTracing],
                old_driver: None,
            },
            Problem::TooLittleVideoMemory {
                card: "Small card".to_owned(),
                found: 3_221_225_472,
                needed: 4_294_967_296,
            },
            Problem::ProcessorLacks {
                missing: vec![CpuFeature::Avx2],
            },
            Problem::TooLittleMemory {
                found: 4_294_967_296,
                needed: 8_589_934_592,
            },
            Problem::TooLittleSpace {
                folder: desk.needs.data_folder.clone(),
                found: 10_737_418_240,
                needed: 21_474_836_480,
                missing: 10_737_418_240,
            },
            Problem::NoVisualCppRuntime {
                missing: vec!["MSVCP140.dll", "VCRUNTIME140.dll", "VCRUNTIME140_1.dll"],
            },
            Problem::IncompleteLarp {
                missing: "bin\\shader-replace",
            },
        ]
    );
}

/// A fresh computer without larp has nothing from larp's package or the runtime that blocks the
/// first Play, which brings them.
#[test]
fn the_package_and_the_runtime_count_only_once_larp_is_unpacked() {
    let mut desk = Desk::new();
    let empty = desk.path().join("Empty32");
    fs::create_dir_all(&empty).expect("make an empty System32");
    desk.facts().system_folder = Some(empty);
    assert_eq!(desk.problems(), Vec::<Problem>::new(), "no larp");
    desk.needs.larp = Some(desk.path().join("not unpacked"));
    assert_eq!(desk.problems(), Vec::<Problem>::new(), "no larp folder");
    desk.larp("print\n", &[]);
    assert_eq!(
        desk.problems(),
        Vec::<Problem>::new(),
        "the runtime beside larp.exe"
    );
    fs::remove_dir_all(desk.path().join("larp")).expect("take larp away again");

    let system = desk.path().join("System32");
    desk.facts().system_folder = Some(system.clone());
    desk.larp("print\n", &RUNTIME);
    assert_eq!(
        desk.problems(),
        Vec::<Problem>::new(),
        "the runtime in System32"
    );
    fs::remove_file(system.join("VCRUNTIME140_1.dll")).expect("take a file away");
    assert_eq!(
        desk.problems(),
        [Problem::NoVisualCppRuntime {
            missing: vec!["VCRUNTIME140_1.dll"],
        }]
    );
}

#[test]
fn each_missing_part_of_larps_folder_is_named() {
    for (left_out, missing) in [
        ("larp.exe", "bin\\larp.exe"),
        ("shader-replace", "bin\\shader-replace"),
        ("D3D12\\D3D12Core.dll", "bin\\D3D12\\D3D12Core.dll"),
        ("dlss", "bin\\dlss"),
        ("fsr", "bin\\fsr"),
    ] {
        let mut desk = Desk::new();
        desk.larp("print\n", &[left_out]);
        assert_eq!(
            desk.problems(),
            [Problem::IncompleteLarp { missing }],
            "{left_out}"
        );
    }
}

#[test]
fn windows_has_no_driver_floor() {
    let desk = Desk::new();
    let mut card = good("NVIDIA GeForce GTX 1080", NVIDIA, 8 * GIB);
    card.driver = Some([27, 0, 15, 5000]);
    card.driver_date = Some(OLD_DRIVER_DATE);
    card.mesh_shader_tier = Some(0);
    card.ray_tracing_tier = Some(0);
    desk.answer(Some(22_631), &[card]);
    assert_eq!(
        desk.problems(),
        [
            Problem::CardLacks {
                card: "NVIDIA GeForce GTX 1080".to_owned(),
                features: vec![Feature::MeshShaders, Feature::RayTracing],
                old_driver: None,
            },
            Problem::DriverBefore2025 {
                maker: Maker::Nvidia,
                found: "550.00".to_owned(),
            },
            Problem::OldDriverForDlss {
                found: "550.00".to_owned(),
                wanted: "572.16",
            },
        ]
    );
}

#[test]
fn little_video_memory_memory_and_space_are_advice() {
    let mut desk = Desk::new();
    desk.answer(Some(22_631), &[good("Card", AMD, 6 * GIB)]);
    desk.facts().memory = Some(12 * GIB);
    desk.facts().space = Some(30 * GIB);
    desk.needs.to_download = 15 * GIB;
    desk.needs.for_shaders = 20 * GIB;
    assert_eq!(
        desk.problems(),
        [
            Problem::LowSpaceForShaders {
                left: 16_106_127_360,
                needed: 21_474_836_480,
            },
            Problem::LowVideoMemory {
                card: "Card".to_owned(),
                found: 6_442_450_944,
                recommended: 8_589_934_592,
            },
            Problem::LowMemory {
                found: 12_884_901_888,
                tight: 17_179_869_184,
            },
        ]
    );
}

#[test]
fn a_shader_heap_below_1024_mib_is_advice_with_the_size_larp_wants() {
    let mut desk = Desk::new();
    let larp = desk.larp("print\n", &[]);
    let small = |found, wanted, ours: bool| Problem::SmallShaderHeap {
        found,
        wanted,
        larp: ours.then(|| exe(&larp)),
    };
    let six = Problem::LowVideoMemory {
        card: "NVIDIA card".to_owned(),
        found: 6 * GIB,
        recommended: 8 * GIB,
    };
    let cases = [
        (
            NVIDIA,
            12_878_610_432,
            "print\nlarp.exe: shader heap 512 MiB\n",
            vec![small(512, 2048, true)],
        ),
        (
            NVIDIA,
            8 * GIB,
            "print\nlarp.exe: not set (the driver's 512 MiB)\n",
            vec![small(512, 1024, true)],
        ),
        (
            NVIDIA,
            11 * GIB,
            "print\nlarp.exe: shader heap 768 MiB\n",
            vec![small(768, 1024, true)],
        ),
        (
            NVIDIA,
            6 * GIB,
            "print\nlarp.exe: shader heap 512 MiB\n",
            vec![small(512, 1024, true), six],
        ),
        (
            NVIDIA,
            12_878_610_432,
            "print\nC:\\Other\\larp.exe: shader heap 512 MiB\n",
            vec![small(512, 2048, false)],
        ),
        (
            NVIDIA,
            12_878_610_432,
            "print\nlarp.exe: shader heap 1024 MiB\n",
            Vec::new(),
        ),
        // A failed `nv-profile` says nothing of the heap.
        (
            NVIDIA,
            12_878_610_432,
            "exit 1\nlarp.exe: shader heap 512 MiB\n",
            Vec::new(),
        ),
        (
            AMD,
            12_878_610_432,
            "print\nlarp.exe: shader heap 512 MiB\n",
            Vec::new(),
        ),
    ];
    for (vendor, memory, heap, expected) in cases {
        desk.answer(Some(22_631), &[good("NVIDIA card", vendor, memory)]);
        fs::write(larp.join("bin").join("stand-in.txt"), heap).expect("write nv-profile's order");
        assert_eq!(desk.problems(), expected, "{memory} {heap}");
    }
}

/// `nv-profile` runs only from a larp folder with every part of the package and the runtime beside
/// `larp.exe`, a runtime that Windows has installed or not: a folder with a part missing is one
/// nobody proved.
#[test]
fn nothing_of_a_larp_folder_with_a_part_missing_runs() {
    const RECORD: &str = "record\nlarp.exe: shader heap 512 MiB\n";
    let calls = |larp: &Path| fs::read_to_string(larp.join("calls.txt")).ok();
    let incomplete = |missing| vec![Problem::IncompleteLarp { missing }];
    let cases = [
        ("shader-replace", incomplete("bin\\shader-replace")),
        (
            "D3D12\\D3D12Core.dll",
            incomplete("bin\\D3D12\\D3D12Core.dll"),
        ),
        ("dlss", incomplete("bin\\dlss")),
        ("fsr", incomplete("bin\\fsr")),
        (RUNTIME[0], Vec::new()),
        (RUNTIME[1], Vec::new()),
        (RUNTIME[2], Vec::new()),
    ];
    for (left_out, problems) in cases {
        let mut desk = Desk::new();
        desk.answer(Some(22_631), &[good("NVIDIA card", NVIDIA, 16 * GIB)]);
        let larp = desk.larp(RECORD, &[left_out]);
        assert_eq!(desk.problems(), problems, "{left_out}");
        assert_eq!(calls(&larp), None, "{left_out}");
    }

    // The same folder with every part is asked once.
    let mut desk = Desk::new();
    desk.answer(Some(22_631), &[good("NVIDIA card", NVIDIA, 16 * GIB)]);
    let larp = desk.larp(RECORD, &[]);
    assert_eq!(
        desk.problems(),
        [Problem::SmallShaderHeap {
            found: 512,
            wanted: 2048,
            larp: Some(exe(&larp)),
        }]
    );
    assert_eq!(calls(&larp).as_deref(), Some("nv-profile\n"));
}

#[test]
fn raising_the_heap_runs_larps_command_elevated_and_reads_it_again() {
    let mut desk = Desk::new();
    let larp = desk.larp("print\nlarp.exe: shader heap 512 MiB\n", &[]);
    let larp_exe = exe(&larp);
    let order = larp.join("bin").join("stand-in.txt");
    let raised = raise_shader_heap(&larp_exe, 2048, |program, arguments| {
        assert_eq!(
            (program, arguments),
            (
                larp_exe.as_path(),
                ["nv-profile", "--mb", "2048"].as_slice()
            )
        );
        fs::write(&order, "print\nlarp.exe: shader heap 2048 MiB\n")?;
        Ok(Elevated::Ended(0))
    });
    assert_eq!(raised.expect("raised"), Raised::Cleared { found: 2048 });

    fs::write(&order, "print\nlarp.exe: shader heap 512 MiB\n").expect("write the order");
    let declined = raise_shader_heap(&larp_exe, 1024, |_, _| Ok(Elevated::Declined));
    let command = format!("\"{}\" nv-profile --mb 1024", larp_exe.display());
    assert!(
        matches!(&declined, Err(HeapError::Declined { command: found }) if *found == command),
        "{declined:?}"
    );
    let still = raise_shader_heap(&larp_exe, 1024, |_, _| Ok(Elevated::Ended(1)));
    assert_eq!(
        still.expect("read again"),
        Raised::StillSmall { found: 512 }
    );
    let failed = raise_shader_heap(&larp_exe, 1024, |_, _| Err(io::Error::other("no shell")));
    assert!(
        matches!(&failed, Err(HeapError::Elevation { command: found, .. }) if *found == command),
        "{failed:?}"
    );
    let size = raise_shader_heap(&larp_exe, 4096, |_, _| -> io::Result<Elevated> {
        panic!("a size larp refuses is never run")
    });
    assert!(
        matches!(size, Err(HeapError::Size { mebibytes: 4096 })),
        "{size:?}"
    );
}

#[test]
fn larp_not_set_to_high_performance_beside_a_second_adapter_is_advice() {
    let mut desk = Desk::new();
    let larp = desk.larp("print\n", &[]);
    let mut built_in = good("Intel(R) UHD Graphics", INTEL, 128 << 20);
    built_in.unified_memory = Some(true);
    let two = [good("Card", AMD, 16 * GIB), built_in];
    let advice = vec![Problem::NotHighPerformance { larp: exe(&larp) }];
    let cases = [
        (two.as_slice(), None, advice.clone()),
        (
            two.as_slice(),
            Some((exe(&larp), "SwapEffectUpgradeEnable=1;GpuPreference=2;")),
            Vec::new(),
        ),
        (
            two.as_slice(),
            Some((exe(&larp), "GpuPreference=1;")),
            advice.clone(),
        ),
        // The setting of the larp before an update names another path.
        (
            two.as_slice(),
            Some((desk.path().join("old\\bin\\larp.exe"), "GpuPreference=2;")),
            advice,
        ),
        (&two[..1], None, Vec::new()),
    ];
    for (adapters, preference, expected) in cases {
        desk.answer(Some(22_631), adapters);
        desk.facts().gpu_preferences = preference
            .clone()
            .map(|(path, value)| (path, value.to_owned()))
            .into_iter()
            .collect();
        assert_eq!(desk.problems(), expected, "{preference:?}");
    }
}

#[test]
fn a_page_file_off_too_small_or_without_room_is_advice() {
    let mut desk = Desk::new();
    let plenty = Some(32 * GIB);
    let cases = [
        (plenty, Some(PageFile::Off), vec![Problem::PageFileOff]),
        // Without the memory's size the least page file still counts.
        (
            None,
            Some(PageFile::Fixed { maximum: 12 * GIB }),
            vec![Problem::SmallPageFile {
                maximum: 12_884_901_888,
                wanted: 17_179_869_184,
            }],
        ),
        (
            plenty,
            Some(PageFile::Fixed { maximum: 8 * GIB }),
            vec![Problem::SmallPageFile {
                maximum: 8_589_934_592,
                wanted: 17_179_869_184,
            }],
        ),
        (
            plenty,
            Some(PageFile::Fixed { maximum: 16 * GIB }),
            Vec::new(),
        ),
        // 36 GiB of commit less 17 GiB of memory is more than the least page file.
        (
            Some(17 * GIB),
            Some(PageFile::Fixed { maximum: 18 * GIB }),
            vec![Problem::SmallPageFile {
                maximum: 19_327_352_832,
                wanted: 20_401_094_656,
            }],
        ),
        (
            plenty,
            Some(PageFile::SystemManaged {
                free: Some(10 * GIB),
            }),
            vec![Problem::PageFileDriveFull {
                free: 10_737_418_240,
                wanted: 21_474_836_480,
            }],
        ),
        (
            plenty,
            Some(PageFile::SystemManaged {
                free: Some(20 * GIB),
            }),
            Vec::new(),
        ),
        (
            plenty,
            Some(PageFile::SystemManaged { free: None }),
            Vec::new(),
        ),
        (plenty, None, Vec::new()),
    ];
    for (memory, page_file, expected) in cases {
        desk.facts().memory = memory;
        desk.facts().page_file = page_file;
        assert_eq!(desk.problems(), expected, "{memory:?} {page_file:?}");
    }
}

#[test]
fn gpu_scheduling_off_is_advice_on_any_card() {
    let mut desk = Desk::new();
    let cases = [
        (
            good("NVIDIA card", NVIDIA, 16 * GIB),
            Some(1),
            vec![Problem::GpuSchedulingOff],
        ),
        (
            good("AMD card", AMD, 16 * GIB),
            Some(1),
            vec![Problem::GpuSchedulingOff],
        ),
        (
            good("Intel card", INTEL, 16 * GIB),
            Some(1),
            vec![Problem::GpuSchedulingOff],
        ),
        (good("NVIDIA card", NVIDIA, 16 * GIB), Some(2), Vec::new()),
        (good("NVIDIA card", NVIDIA, 16 * GIB), None, Vec::new()),
        // A number Windows does not use for the switch tells nothing either way.
        (good("NVIDIA card", NVIDIA, 16 * GIB), Some(0), Vec::new()),
    ];
    for (card, scheduling, expected) in cases {
        desk.answer(Some(22_631), std::slice::from_ref(&card));
        desk.facts().gpu_scheduling = scheduling;
        assert_eq!(desk.problems(), expected, "{card:?} {scheduling:?}");
    }
}

#[test]
fn game_mode_off_is_advice_on_other_windows_and_an_absent_value_is_no_row() {
    let mut desk = Desk::new();
    for (edition, game_mode, expected) in [
        (Some("Professional"), Some(true), Vec::new()),
        (
            Some("Professional"),
            Some(false),
            vec![Problem::GameModeOff],
        ),
        // An N edition has no "Gaming" page in Settings: no hint about Game Mode there.
        (Some("ProfessionalN"), Some(false), Vec::new()),
        (Some("CoreN"), Some(false), Vec::new()),
        (Some("Professional"), None, Vec::new()),
        // An edition Windows could not name is no reason to point at a page it may lack.
        (None, Some(false), Vec::new()),
    ] {
        desk.facts().windows_edition = edition.map(str::to_owned);
        desk.facts().game_mode = game_mode;
        assert_eq!(desk.problems(), expected, "{edition:?} {game_mode:?}");
    }
}

#[test]
fn commit_room_under_8_gb_is_advice_and_unknown_is_no_row() {
    let mut desk = Desk::new();
    let needed = 8 * GIB;
    for (commit_free, expected) in [
        (Some(100 * GIB), Vec::new()),
        (Some(8 * GIB), Vec::new()),
        (
            Some(8 * GIB - 1),
            vec![Problem::LowCommitRoom {
                free: 8 * GIB - 1,
                needed,
            }],
        ),
        (None, Vec::new()),
    ] {
        desk.facts().commit_free = commit_free;
        assert_eq!(desk.problems(), expected, "{commit_free:?}");
    }
}

#[test]
fn a_driver_from_before_2025_is_advice_by_its_release_date() {
    let desk = Desk::new();
    let with = |vendor, driver, driver_date| {
        let mut card = good("Card", vendor, 16 * GIB);
        card.driver = driver;
        card.driver_date = driver_date;
        card
    };
    let old = Some(OLD_DRIVER_DATE);
    let cases = [
        // AMD Adrenalin 24.12.1, December 2024: its version starts with 32, its date is old.
        (
            with(AMD, Some([32, 0, 12033, 1030]), old),
            vec![Problem::DriverBefore2025 {
                maker: Maker::Amd,
                found: "32.0.12033.1030".to_owned(),
            }],
        ),
        // AMD's legacy Polaris/Vega branch, on this month's release: its version starts with 31,
        // its date is recent.
        (
            with(AMD, Some([31, 0, 21927, 6001]), Some(RECENT_LEGACY_DATE)),
            Vec::new(),
        ),
        // Intel 31.0.101.5186, January 2024: old by its date, as for the other makers.
        (
            with(INTEL, Some([31, 0, 101, 5186]), Some(INTEL_2024_DATE)),
            vec![Problem::DriverBefore2025 {
                maker: Maker::Intel,
                found: "31.0.101.5186".to_owned(),
            }],
        ),
        (
            with(INTEL, Some([32, 0, 101, 6083]), Some(DRIVER_DATE)),
            Vec::new(),
        ),
        // Without a date there is no such hint, whatever the version number says.
        (with(AMD, Some([31, 0, 24027, 1012]), None), Vec::new()),
        (with(AMD, Some([0, 0, 0, 0]), old), Vec::new()),
        (with(AMD, None, old), Vec::new()),
        // NVIDIA 560.94, August 2024: old by its date, with real Windows version 32.0.15.6094.
        (
            with(NVIDIA, Some([32, 0, 15, 6094]), Some(NVIDIA_2024_DATE)),
            vec![
                Problem::DriverBefore2025 {
                    maker: Maker::Nvidia,
                    found: "560.94".to_owned(),
                },
                Problem::OldDriverForDlss {
                    found: "560.94".to_owned(),
                    wanted: "572.16",
                },
            ],
        ),
        (
            with(NVIDIA, Some([32, 0, 15, 6094]), None),
            vec![Problem::OldDriverForDlss {
                found: "560.94".to_owned(),
                wanted: "572.16",
            }],
        ),
        (
            with(NVIDIA, Some([32, 0, 15, 7215]), Some(DRIVER_DATE)),
            vec![Problem::OldDriverForDlss {
                found: "572.15".to_owned(),
                wanted: "572.16",
            }],
        ),
        (
            with(NVIDIA, Some([32, 0, 15, 7216]), Some(DRIVER_DATE)),
            Vec::new(),
        ),
        // A maker the check does not place gets no row either.
        (with(0x15ad, Some([1, 2, 3, 4]), old), Vec::new()),
    ];
    for (card, expected) in cases {
        desk.answer(Some(22_631), std::slice::from_ref(&card));
        assert_eq!(desk.problems(), expected, "{card:?}");
    }
}

#[test]
fn resizable_bar_off_is_advice_only_on_cards_that_can_have_it() {
    let desk = Desk::new();
    let cases = [
        ("AMD Radeon RX 7800 XT", AMD, Some(true), Vec::new()),
        (
            "AMD Radeon RX 7800 XT",
            AMD,
            Some(false),
            vec![Problem::ReBarOff],
        ),
        ("AMD Radeon RX 7800 XT", AMD, None, Vec::new()),
        (
            "AMD Radeon RX 5700 XT",
            AMD,
            Some(false),
            vec![Problem::ReBarOff],
        ),
        (
            "NVIDIA GeForce RTX 3060",
            NVIDIA,
            Some(false),
            vec![Problem::ReBarOff],
        ),
        (
            "Intel(R) Arc(TM) A770 Graphics",
            INTEL,
            Some(false),
            vec![Problem::ReBarOff],
        ),
        // Cards that cannot have Resizable BAR, and cards nobody can place, get no hint.
        ("AMD Radeon RX 580", AMD, Some(false), Vec::new()),
        ("AMD Radeon RX Vega 64", AMD, Some(false), Vec::new()),
        ("NVIDIA GeForce GTX 1660", NVIDIA, Some(false), Vec::new()),
        ("NVIDIA GeForce RTX 2080", NVIDIA, Some(false), Vec::new()),
        ("Intel(R) UHD Graphics 770", INTEL, Some(false), Vec::new()),
        ("Mystery card", 0x15ad, Some(false), Vec::new()),
    ];
    for (name, vendor, rebar, expected) in cases {
        let mut card = good(name, vendor, 16 * GIB);
        card.rebar = rebar;
        desk.answer(Some(22_631), std::slice::from_ref(&card));
        assert_eq!(desk.problems(), expected, "{name} {rebar:?}");
    }
}

/// Beside Play the first hint is one the person can change: what they can only live with, the
/// memory they have and a Windows that could not be asked, comes after.
#[test]
fn the_first_hint_beside_play_is_one_the_person_can_change() {
    let mut desk = Desk::new();
    desk.facts().memory = Some(15 * GIB);
    desk.facts().game_mode = Some(false);
    assert_eq!(
        desk.problems(),
        [
            Problem::GameModeOff,
            Problem::LowMemory {
                found: 15 * GIB,
                tight: 16 * GIB,
            },
        ]
    );

    // Windows 10 cannot answer what the card can do, and that comes after a changeable hint too.
    desk.answer(
        Some(19_045),
        &[good("NVIDIA GeForce RTX 3060", NVIDIA, 12 * GIB)],
    );
    desk.facts().memory = Some(32 * GIB);
    assert_eq!(
        desk.problems(),
        [
            Problem::GameModeOff,
            Problem::CapabilitiesUnknown {
                card: "NVIDIA GeForce RTX 3060".to_owned(),
            },
        ]
    );
}

#[test]
fn a_processor_feature_blocks_only_for_a_build_that_names_it() {
    let mut desk = Desk::new();
    // The official larp's documents name no processor feature: nothing about the processor
    // blocks its play, however little the processor has.
    desk.facts().features = Some(Vec::new());
    assert_eq!(desk.problems(), Vec::new());
    desk.facts().features = None;
    assert_eq!(desk.problems(), Vec::new());

    // A build that names x86-64-v3 needs every feature of it that the processor lacks.
    desk.needs.cpu_features = X86_64_V3;
    desk.facts().features = Some(
        X86_64_V3
            .iter()
            .copied()
            .filter(|feature| ![CpuFeature::Avx2, CpuFeature::Bmi2].contains(feature))
            .collect(),
    );
    let report = desk.report();
    assert_eq!(
        report.problems,
        [Problem::ProcessorLacks {
            missing: vec![CpuFeature::Avx2, CpuFeature::Bmi2],
        }]
    );
    assert!(report.problems[0].blocks());

    desk.facts().features = Some(X86_64_V3.to_vec());
    assert_eq!(desk.problems(), Vec::new());

    // Windows could not say which features the processor has: absent, never a block.
    desk.facts().features = None;
    assert_eq!(desk.problems(), Vec::new());
}

#[test]
fn advice_rows_never_stop_play_and_a_missing_processor_feature_does() {
    for advice in [
        Problem::DriverBefore2025 {
            maker: Maker::Nvidia,
            found: "560.94".to_owned(),
        },
        Problem::ReBarOff,
        Problem::GpuSchedulingOff,
        Problem::GameModeOff,
        Problem::LowCommitRoom {
            free: 4 * GIB,
            needed: 8 * GIB,
        },
        Problem::OldDriverForDlss {
            found: "560.94".to_owned(),
            wanted: "572.16",
        },
    ] {
        assert!(!advice.blocks(), "{advice:?}");
    }
    assert!(
        Problem::ProcessorLacks {
            missing: vec![CpuFeature::Avx2],
        }
        .blocks()
    );
}

/// `sixstar check` on this computer: its cards and problems, no line of Linux's and no name of the
/// person or the computer.
#[test]
fn sixstar_check_prints_cards_and_problems_and_no_linux_line_or_name() {
    let folder = TempDir::with_prefix("check").expect("a folder for the test");
    let home = folder.path().join("Users").join("zebra");
    fs::create_dir_all(&home).expect("make the home");
    let output = Command::new(env!("CARGO_BIN_EXE_sixstar"))
        .arg("check")
        .env("USERNAME", "zebra")
        .env("COMPUTERNAME", "ZEBRA-DESK")
        .env("USERPROFILE", &home)
        .output()
        .expect("start the program");
    let text = String::from_utf8(output.stdout).expect("UTF-8 on stdout");
    assert_eq!(
        (output.status.code(), output.stderr),
        (Some(0), Vec::new()),
        "{text}"
    );
    assert!(
        text.starts_with(&format!(
            "sixstar {}\ngraphics cards:\n",
            env!("CARGO_PKG_VERSION")
        )),
        "{text}"
    );
    for part in ["\nstops the game:\n", "\nadvice:\n"] {
        assert!(text.contains(part), "{part:?} is not in {text}");
    }
    for part in ["bubblewrap", "pinned by", "zebra", "ZEBRA"] {
        assert!(!text.contains(part), "{part:?} is in {text}");
    }
    assert_eq!(fs::read_dir(&home).expect("read the home").count(), 0);
}
