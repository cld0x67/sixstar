//! A failed step of the CI's Windows leg fails the whole run: no `continue-on-error` lets it
//! through. Only the macOS leg may fail without failing the run, until its tests have run on a Mac.
//! And the package steps read Ubuntu's archive alone, ignoring any source the runner image adds.

use std::fs;
use std::path::Path;

use sixstar::engine::request;

/// What `continue-on-error` may say: never, or for the macOS leg alone.
const ALLOWED: [&str; 2] = ["false", "${{ matrix.os == 'macos-latest' }}"];

/// The source list the workflow writes for apt, naming Ubuntu's archive alone.
const UBUNTU_LIST: &str = "$RUNNER_TEMP/ubuntu.list";

/// Ubuntu's archive and security hosts; the apt source list may name no other.
const ARCHIVE_HOSTS: [&str; 2] = ["archive.ubuntu.com", "security.ubuntu.com"];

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

/// What breaks the apt isolation: an `apt-get` or `apt` command in an Ubuntu step lacking the
/// options that limit it to the workflow's own source list, or a step writing that list that names
/// a host other than Ubuntu's archive and security hosts. A shell form the scan does not read (a
/// masked exit status, `set +e`, a substitution, a command assembled at run time, a quoted
/// mention) is outside it.
fn apt_findings(text: &str) -> Vec<String> {
    let mut findings = Vec::new();
    let (mut linux, mut writes_list) = (false, false);
    for line in job(text, "check") {
        let line = line.trim();
        if line.starts_with("- ") {
            (linux, writes_list) = (false, false);
        }
        if line.starts_with('#') {
            continue;
        }
        linux |= line.starts_with("if:") && line.contains("runner.os == 'Linux'");
        if line
            .find('>')
            .zip(line.find(UBUNTU_LIST))
            .is_some_and(|(at, list)| at < list)
        {
            writes_list = true;
        }
        if writes_list {
            for host in line.split("://").skip(1) {
                let host = host.split(['/', ' ', ':']).next().unwrap_or("");
                if !ARCHIVE_HOSTS.contains(&host) {
                    findings.push(format!("the apt sources step names {host}: {line}"));
                }
            }
        }
        if linux
            && line
                .split_whitespace()
                .any(|word| matches!(word.rsplit('/').next(), Some("apt-get" | "apt")))
        {
            let flat = line
                .replace(['\'', '"'], "")
                .replace("${RUNNER_TEMP}", "$RUNNER_TEMP");
            let option = |name: &str| {
                flat.contains(&format!("-o {name}")) || flat.contains(&format!("-o{name}"))
            };
            if !option("Dir::Etc::sourcelist=$RUNNER_TEMP/ubuntu.list")
                || !option("Dir::Etc::sourceparts=-")
            {
                findings.push(format!("an apt command lacks the archive options: {line}"));
            }
        }
    }
    findings
}

#[test]
fn the_ubuntu_package_steps_read_ubuntus_archive_alone() {
    let text = workflow();
    assert_eq!(apt_findings(&text), Vec::<String>::new());
    let apt_frontend = text.replace("sudo apt-get -o ", "sudo apt -o ");
    assert!(
        apt_findings(&apt_frontend).is_empty(),
        "an apt command with each option present passes"
    );
    let list = " -o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\"";
    let parts = " -o Dir::Etc::sourceparts=-";
    let foreign = text.replace(
        "http://archive.ubuntu.com/ubuntu",
        "https://packages.microsoft.com/ubuntu/26.04/prod",
    );
    for (case, workflow) in [
        (
            "apt-get without the source list option",
            text.replace(list, ""),
        ),
        (
            "apt without the source parts option",
            apt_frontend.replace(parts, ""),
        ),
        ("apt sources step naming another host", foreign),
    ] {
        assert!(!apt_findings(&workflow).is_empty(), "{case}");
    }
}

#[test]
fn package_workflow_runs_apart_and_reads_only() {
    let text = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows/package.yml"),
    )
    .expect("read the package workflow")
    // A Windows checkout can give the file its own line ends.
    .replace("\r\n", "\n");
    assert!(text.contains("branches: [\"dev-package-*\"]"), "{text}");
    assert!(text.contains("permissions:\n  contents: read\n"), "{text}");
    assert!(!text.contains("contents: write"), "{text}");
    assert!(!text.contains("packages: write"), "{text}");
    for job in ["linux:", "windows:", "windows-run:", "macos:"] {
        assert!(text.contains(&format!("\n  {job}")), "{job}");
    }
    for script in [
        "packaging/build-linux.sh",
        "packaging/build-windows.sh",
        "packaging/build-macos.sh",
    ] {
        assert!(text.contains(&format!("run: ./{script}")), "{script}");
    }
    assert_eq!(
        text.matches("cargo test --locked --release --test package")
            .count(),
        1
    );
    assert_eq!(text.matches("actions/upload-artifact@v7").count(), 3);
}

/// The issue form GitHub shows for a build request.
fn build_request_form() -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".github/ISSUE_TEMPLATE/build-request.yml"),
    )
    .expect("read the build request form")
    // A Windows checkout can give the file its own line ends.
    .replace("\r\n", "\n")
}

/// The form's fields in the order they stand: each `id` and whether it is required.
fn form_fields(form: &str) -> Vec<(String, bool)> {
    let mut fields: Vec<(String, bool)> = Vec::new();
    for line in form.lines() {
        let line = line.trim();
        if let Some(id) = line.strip_prefix("id: ") {
            fields.push((id.trim().to_owned(), false));
        } else if line == "required: true"
            && let Some(last) = fields.last_mut()
        {
            last.1 = true;
        }
    }
    fields
}

/// G10, G14: the build request form holds the fields the GitHub address fills, the link alone is
/// required, and no config hides the blank-issue link beside the form.
#[test]
fn the_build_request_form_holds_the_fields_its_address_fills() {
    let form = build_request_form();
    assert!(form.starts_with("name: "), "{form}");
    assert!(form.contains("\ndescription: "), "{form}");
    assert!(form.contains("\ntitle: "), "{form}");
    assert_eq!(
        form_fields(&form),
        [
            ("link".to_owned(), true),
            ("system".to_owned(), false),
            ("card".to_owned(), false),
            ("notes".to_owned(), false),
        ]
    );

    // The address's template is this form, and each value it fills names a field of the form.
    let address = request::Site::GitHub.address("Linux", Some("A card"));
    assert!(
        address.contains("template=build-request.yml"),
        "{address}"
    );
    for (id, _) in form_fields(&form) {
        if matches!(id.as_str(), "system" | "card") {
            assert!(address.contains(&format!("{id}=")), "{id}: {address}");
        }
    }

    // GitHub goes on offering an empty issue beside the form.
    let templates = Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/ISSUE_TEMPLATE");
    assert!(!templates.join("config.yml").exists());
}
