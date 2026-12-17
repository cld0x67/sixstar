//! The processes of one game, read from the system's `/proc`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::Duration;

/// `/proc` counts processor time in these per second on every Linux: the kernel's `USER_HZ`.
const TICKS: u64 = 100;

/// The processes of the game a sandbox runs, `init` being the sandbox's process 1: the program the
/// sandbox started, pid 2 in the sandbox's own pid namespace, and everything it started. The
/// launcher's own processes in the sandbox, its init and the sound system started beside the
/// program, are left out.
pub(super) fn game(init: u32) -> Vec<u32> {
    children(init)
        .into_iter()
        .find(|&process| namespace_pid(process) == Some(2))
        .map_or_else(Vec::new, descendants)
}

/// The processes whose parent is `process`, in no order. A process that ends while they are read is
/// left out.
fn children(process: u32) -> Vec<u32> {
    let mut children = Vec::new();
    let Ok(threads) = fs::read_dir(format!("/proc/{process}/task")) else {
        return children;
    };
    for thread in threads.filter_map(Result::ok) {
        let Ok(list) = fs::read_to_string(thread.path().join("children")) else {
            continue;
        };
        children.extend(
            list.split_whitespace()
                .filter_map(|number| number.parse::<u32>().ok()),
        );
    }
    children
}

/// The processes that descend from `root`, itself included, in no order. A process that ends while
/// they are read is left out.
fn descendants(root: u32) -> Vec<u32> {
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    let mut next = vec![root];
    while let Some(process) = next.pop() {
        if !seen.insert(process) {
            continue;
        }
        found.push(process);
        next.extend(children(process));
    }
    found
}

/// The pid of `process` in the pid namespace below the launcher's, where it is in one: the
/// sandbox's. A process outside every child pid namespace has one number in `NSpid`.
fn namespace_pid(process: u32) -> Option<u32> {
    let status =
        fs::read_to_string(Path::new("/proc").join(process.to_string()).join("status")).ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("NSpid:"))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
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

/// What the processes use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Usage {
    /// Their processor time, with what their ended children used.
    pub(super) processor_time: Duration,
    /// The bytes they hold in the computer's memory, each counted once a process, where at least
    /// one could be read.
    pub(super) resident: Option<u64>,
}

/// What the processes use at this moment. A process that ended meanwhile counts for nothing.
pub(super) fn usage(processes: &[u32]) -> Usage {
    Usage {
        processor_time: processor_time(processes),
        resident: processes
            .iter()
            .filter_map(|&process| resident(process))
            .reduce(|held, bytes| held + bytes),
    }
}

/// `VmRSS` of `/proc/<process>/status`, in bytes.
fn resident(process: u32) -> Option<u64> {
    let status =
        fs::read_to_string(Path::new("/proc").join(process.to_string()).join("status")).ok()?;
    let kibibytes: u64 = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .trim_end()
        .strip_suffix("kB")?
        .trim()
        .parse()
        .ok()?;
    kibibytes.checked_mul(1024)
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::usage;

    /// No process that could be read leaves the memory absent, never 0.
    #[test]
    fn no_process_read_leaves_the_memory_absent() {
        let usage = usage(&[]);
        assert_eq!(usage.resident, None);
        assert_eq!(usage.processor_time, Duration::ZERO);
    }
}
