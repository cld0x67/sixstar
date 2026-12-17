//! A failed step of the CI's Windows leg fails the whole run: no `continue-on-error` lets it
//! through. Only the macOS leg may fail without failing the run, until its tests have run on a Mac.

use std::fs;
use std::path::Path;

/// What `continue-on-error` may say: never, or for the macOS leg alone.
const ALLOWED: [&str; 2] = ["false", "${{ matrix.os == 'macos-latest' }}"];

fn workflow() -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows/ci.yml"))
        .expect("read the workflow")
}

/// The lines of the job `name`, from its key to the next job's key.
fn job<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let key = format!("  {name}:");
    let is_job_key = |line: &str| {
        line.strip_prefix("  ").is_some_and(|rest| {
            !rest.starts_with(' ') && !rest.starts_with('#') && rest.trim_end().ends_with(':')
        })
    };
    let mut lines = text.lines().skip_while(|line| *line != key);
    let Some(first) = lines.next() else {
        return Vec::new();
    };
    std::iter::once(first)
        .chain(lines.take_while(|line| !is_job_key(line)))
        .collect()
}

#[test]
fn no_job_or_step_lets_a_windows_leg_fail_without_failing_the_run() {
    let text = workflow();
    let lets_through: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("continue-on-error:"))
        .map(str::trim)
        .filter(|value| !ALLOWED.contains(value))
        .collect();
    assert_eq!(lets_through, Vec::<&str>::new());
    let check = job(&text, "check");
    let legs = check
        .iter()
        .find_map(|line| line.trim().strip_prefix("os: "))
        .expect("the check job's legs");
    assert!(legs.contains("windows-latest"), "{legs}");
}

#[test]
fn the_comment_over_the_checks_continue_on_error_names_macos_alone() {
    let text = workflow();
    let check = job(&text, "check");
    let Some(at) = check
        .iter()
        .position(|line| line.trim().starts_with("continue-on-error:"))
    else {
        return;
    };
    let comment: Vec<&str> = check[..at]
        .iter()
        .rev()
        .take_while(|line| line.trim().starts_with('#'))
        .map(|line| line.trim())
        .collect();
    let comment = comment.join(" ");
    assert!(
        comment.contains("macOS") && !comment.to_lowercase().contains("windows"),
        "{comment}"
    );
}

/// The job finder on a workflow of the test's own.
#[test]
fn a_job_ends_at_the_next_jobs_key() {
    let text = "jobs:\n  fmt:\n    runs-on: x\n  check:\n    # a comment\n    steps:\n      - run: y\n  deny:\n    runs-on: z\n";
    assert_eq!(
        job(text, "check"),
        [
            "  check:",
            "    # a comment",
            "    steps:",
            "      - run: y"
        ]
    );
    assert_eq!(job(text, "deny"), ["  deny:", "    runs-on: z"]);
    assert_eq!(job(text, "audit"), Vec::<&str>::new());
}
