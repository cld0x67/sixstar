//! A whole long run's log, read in a process of its own so that its memory can be counted.
//!
//! The memory is counted from `/proc`, which Linux alone has.

#![cfg(target_os = "linux")]

use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use sixstar::engine::watch::{Ended, Shaders, Status, Verdict, Watch};

use crate::larp::{being_made, exited, presenting};

const LOG: &str = "SIXSTAR_TEST_WATCH_LOG";
const MIB: u64 = 1 << 20;

#[test]
fn a_log_of_200_mb_with_a_line_of_10_mb_is_read_in_under_20_mb() {
    let (_folder, log) = crate::log();
    write_long_run(&log);
    assert!(fs::metadata(&log).unwrap().len() >= 200 * MIB);
    let output = Command::new(env::current_exe().unwrap())
        .args([
            "memory::measured_alone",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(LOG, &log)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    let grew = text
        .lines()
        .find_map(|line| Some(line.split_once("grew by kB: ")?.1))
        .unwrap_or_else(|| panic!("no count in {text}"));
    let grew: u64 = grew.parse().unwrap();
    assert!(grew < 20 * 1024, "{grew} kB");
}

#[test]
#[ignore = "started by the test above in a process of its own"]
fn measured_alone() {
    let log = env::var_os(LOG).expect("the log to read");
    let before = memory("VmRSS:");
    let now = Instant::now();
    let mut watch = Watch::new(log.into(), now);
    // The synthetic counts cycle from 0 up to 999: the final 4,321 comes after 864, a rise
    // that adds itself to the total, so all 4,321 are still to make.
    assert_eq!(
        watch.poll(now, Duration::ZERO),
        Status {
            shaders: Some(Shaders {
                left: 4321,
                all: Some(4321)
            }),
            pictures: true,
            ..Status::default()
        }
    );
    let ending = watch.end(Ended::ByItself { code: Some(0) });
    assert_eq!(ending.verdict, Verdict::Ended);
    assert_eq!(ending.last_lines.len(), 200);
    assert_eq!(
        ending.last_lines.last().map(String::as_str),
        Some("[larp exited with code 0]")
    );
    assert!(ending.last_lines.iter().all(|line| !line.contains('\x1b')));
    let peak = memory("VmHWM:");
    println!("grew by kB: {}", peak.saturating_sub(before));
}

/// The peak or present memory of this process in kB, from the kernel.
fn memory(field: &str) -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .unwrap();
    line.trim().trim_end_matches(" kB").parse().unwrap()
}

/// Half an hour of pictures, a line of 10 MB, bytes that are no text, and larp's last lines.
fn write_long_run(log: &Path) {
    let mut file = BufWriter::new(File::create(log).unwrap());
    file.write_all(presenting().raw.as_bytes()).unwrap();
    let mut written = 0;
    let mut making = 0;
    let mut huge = Some(vec![b'y'; 10 << 20]);
    while written < 200 * MIB {
        let line = being_made(making).raw;
        file.write_all(line.as_bytes()).unwrap();
        written += line.len() as u64;
        making = (making + 1) % 1000;
        if written > 100 * MIB
            && let Some(huge) = huge.take()
        {
            file.write_all(&huge).unwrap();
            file.write_all(b"\xff\xfe not text \xc3\n").unwrap();
        }
    }
    file.write_all(being_made(4321).raw.as_bytes()).unwrap();
    file.write_all(exited(0).raw.as_bytes()).unwrap();
    file.flush().unwrap();
}
