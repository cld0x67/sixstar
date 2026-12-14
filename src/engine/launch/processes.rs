//! The processes of one game, read from the system's `/proc`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::Duration;

/// `/proc` counts processor time in these per second on every Linux: the kernel's `USER_HZ`.
const TICKS: u64 = 100;

/// The processes that descend from `root`, itself included, in no order. A process that ends while
/// they are read is left out.
pub(super) fn descendants(root: u32) -> Vec<u32> {
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    let mut next = vec![root];
    while let Some(process) = next.pop() {
        if !seen.insert(process) {
            continue;
        }
        found.push(process);
        let Ok(threads) = fs::read_dir(format!("/proc/{process}/task")) else {
            continue;
        };
        for thread in threads.filter_map(Result::ok) {
            let Ok(children) = fs::read_to_string(thread.path().join("children")) else {
                continue;
            };
            next.extend(
                children
                    .split_whitespace()
                    .filter_map(|number| number.parse::<u32>().ok()),
            );
        }
    }
    found
}

/// The processes of this user whose first environment holds `marker` as one whole entry.
pub(super) fn marked(marker: &[u8]) -> Vec<u32> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&process| holds(process, marker))
        .collect()
}

/// Whether the process's environment, as it was started, holds `marker` as one whole entry.
pub(super) fn holds(process: u32, marker: &[u8]) -> bool {
    fs::read(format!("/proc/{process}/environ")).is_ok_and(|environment| {
        environment
            .split(|&byte| byte == 0)
            .any(|entry| entry == marker)
    })
}

/// The processor time of the processes, with what their ended children used.
pub(super) fn processor_time(processes: &[u32]) -> Duration {
    let ticks: u64 = processes.iter().filter_map(|&process| ticks(process)).sum();
    Duration::from_millis(ticks.saturating_mul(1000 / TICKS))
}

/// `utime`, `stime`, `cutime` and `cstime` of `/proc/<process>/stat`.
fn ticks(process: u32) -> Option<u64> {
    let stat =
        fs::read_to_string(Path::new("/proc").join(process.to_string()).join("stat")).ok()?;
    // The name in brackets can hold spaces and brackets of its own.
    let (_, fields) = stat.rsplit_once(')')?;
    // After the name: state is field 3, utime field 14.
    let fields: Vec<&str> = fields.split_whitespace().collect();
    fields
        .get(11..15)?
        .iter()
        .map(|field| field.parse::<u64>().ok())
        .sum()
}
