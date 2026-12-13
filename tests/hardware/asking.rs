//! What comes back from the drivers, the broken ones included.

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::hardware::{
    Card, CardsError, Driver, DriverId, Feature, Kind, Maker, Problem, cards,
};

use crate::desk::Desk;

#[test]
fn every_device_comes_back_whole() {
    let desk = Desk::new();
    desk.answer(
        r#"{"Cards":[{"name":"GeForce RTX 5070","maker":"Nvidia","kind":"Own","video_memory":12878610432,"driver":{"id":"Nvidia","name":"NVIDIA","version":"620.85.02","number":[620,85,2]},"missing":[],"full_ray_tracing":true,"uuid":[170,187,204,221,0,1,2,3,4,5,6,7,8,9,10,11]},{"name":"llvmpipe","maker":"Other","kind":"Software","video_memory":0,"driver":{"id":"Other","name":"llvmpipe","version":"Mesa 26.3.1","number":[26,3,1]},"missing":["Barycentrics","RayTracing"],"full_ray_tracing":false,"uuid":null}]}"#,
    );
    let expected = [
        Card {
            name: "GeForce RTX 5070".to_owned(),
            maker: Maker::Nvidia,
            kind: Kind::Own,
            video_memory: 12_878_610_432,
            driver: Driver {
                id: DriverId::Nvidia,
                name: "NVIDIA".to_owned(),
                version: "620.85.02".to_owned(),
                number: [620, 85, 2],
            },
            missing: Vec::new(),
            full_ray_tracing: true,
            uuid: Some([170, 187, 204, 221, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
        },
        Card {
            name: "llvmpipe".to_owned(),
            maker: Maker::Other,
            kind: Kind::Software,
            video_memory: 0,
            driver: Driver {
                id: DriverId::Other,
                name: "llvmpipe".to_owned(),
                version: "Mesa 26.3.1".to_owned(),
                number: [26, 3, 1],
            },
            missing: vec![Feature::Barycentrics, Feature::RayTracing],
            full_ray_tracing: false,
            uuid: None,
        },
    ];
    assert_eq!(cards(&desk.computer.launcher).unwrap(), expected);
}

#[test]
fn lines_that_a_driver_prints_do_not_hide_the_answer() {
    let desk = Desk::new();
    desk.driver(
        "echo 'WARNING: old driver'; printf 'bytes \\377\\n'; cat \"${0%/*}/answer\"; echo bye",
    );
    assert_eq!(cards(&desk.computer.launcher).unwrap().len(), 1);
}

#[test]
fn a_driver_that_crashes_is_named_as_crashed() {
    let desk = Desk::new();
    for (script, words) in [
        ("kill -SEGV $$", "signal: 11"),
        ("kill -ABRT $$", "signal: 6"),
        ("cat \"${0%/*}/answer\"; exit 101", "exit status: 101"),
    ] {
        desk.driver(script);
        let Err(CardsError::Crashed { status }) = cards(&desk.computer.launcher) else {
            panic!("{script} is no crash");
        };
        assert!(status.starts_with(words), "{script}: {status}");
        assert_eq!(desk.problems(), [Problem::GraphicsDriverCrashed { status }]);
    }
}

#[test]
fn a_driver_that_hangs_is_given_up_and_ended() {
    let desk = Desk::new();
    desk.driver("echo $$ > \"${0%/*}/pid\"; exec sleep 60");
    let start = Instant::now();
    let after = Duration::from_secs(8);
    assert_eq!(desk.problems(), [Problem::GraphicsDriverHung { after }]);
    assert!(start.elapsed() < Duration::from_secs(10), "too late");

    let pid = fs::read_to_string(desk.path().join("pid")).unwrap();
    let process = Path::new("/proc").join(pid.trim());
    wait_until("the process is gone", || !process.exists());
}

#[test]
fn a_helper_of_a_driver_that_stays_behind_does_not_block() {
    let desk = Desk::new();
    desk.driver("sleep 30 & cat \"${0%/*}/answer\"");
    let start = Instant::now();
    assert!(matches!(
        cards(&desk.computer.launcher),
        Err(CardsError::Ask(_))
    ));
    assert!(start.elapsed() < Duration::from_secs(10), "too late");
}

#[test]
fn our_own_failure_is_not_blamed_on_a_driver() {
    let mut desk = Desk::new();
    for script in [
        "true",
        "echo 'sixstar-cards {'",
        "echo 'sixstar-cards {\"Cards\":[{}]}'",
    ] {
        desk.driver(script);
        assert!(
            matches!(desk.problems()[..], [Problem::CardsUnknown { .. }]),
            "{script}"
        );
    }
    desk.computer.launcher = desk.path().join("not there");
    assert!(matches!(
        desk.problems()[..],
        [Problem::CardsUnknown { .. }]
    ));
}

/// Looks again and again, for 5 s at the most.
pub(crate) fn wait_until(what: &str, mut holds: impl FnMut() -> bool) {
    let start = Instant::now();
    while !holds() {
        assert!(start.elapsed() < Duration::from_secs(5), "never: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}
