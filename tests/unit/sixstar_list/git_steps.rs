//! Runs the printed host steps in a scratch repository with a host `list` branch.

use std::fs;
use std::path::Path;
use std::process::Command;

use crate::run_with;

use super::*;

const GITHUB: &str = "https://github.com/cld0x67/sixstar";
const GTAHUB: &str = "ssh://git@ssh.gtahub.st/cloudy/sixstar.git";

fn git_output(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .envs(envs.iter().copied())
        .output()
        .expect("start git")
}

fn git(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> String {
    let output = git_output(dir, args, envs);
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).expect("git output")
}

fn git_bytes(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Vec<u8> {
    let output = git_output(dir, args, envs);
    assert!(output.status.success(), "git {args:?}: {output:?}");
    output.stdout
}

/// Runs the report's indented command lines in `checkout`, with the project's GitHub and gtahub
/// repositories swapped for the local bare repositories.
fn run_printed_steps(report: &str, checkout: &Path, gh: &str, gt: &str, envs: &[(&str, &str)]) {
    let quote = |path: &str| format!("'{}'", path.replace('\\', "/").replace('\'', "'\\''"));
    let gh = quote(gh);
    let gt = quote(gt);
    let mut script = String::new();
    for line in report.lines() {
        if let Some(command) = line.strip_prefix("     ") {
            script.push_str(&command.replace(GITHUB, &gh).replace(GTAHUB, &gt));
            script.push('\n');
        }
    }
    assert!(!script.is_empty(), "{report}");
    let output = Command::new("sh")
        .arg("-c")
        .arg(&script)
        .current_dir(checkout)
        .envs(envs.iter().copied())
        .output()
        .expect("start sh");
    assert!(
        output.status.success(),
        "the printed steps failed: {output:?}\n{script}"
    );
}

#[test]
fn the_printed_git_steps_publish_from_a_checkout_with_a_host_branch() {
    let home = Scratch::new("git-steps");
    let empty_config = home.path().join("gitconfig-empty");
    fs::write(&empty_config, "").unwrap();
    let checkout = home.path().join("co");
    let gh = home.path().join("gh.git");
    let cb = home.path().join("cb.git");
    fs::create_dir_all(&checkout).unwrap();
    let home_text = home.path().display().to_string();
    let empty_text = empty_config.display().to_string();
    let gh_text = gh.display().to_string();
    let cb_text = cb.display().to_string();
    let envs = [
        ("HOME", home_text.as_str()),
        ("GIT_CONFIG_GLOBAL", empty_text.as_str()),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_LFS_SKIP_SMUDGE", "1"),
    ];

    git(&checkout, &["init", "-q"], &envs);
    git(&checkout, &["config", "user.name", "tester"], &envs);
    git(
        &checkout,
        &["config", "user.email", "tester@example.invalid"],
        &envs,
    );
    fs::write(checkout.join("README.md"), "readme\n").unwrap();
    git(&checkout, &["add", "README.md"], &envs);
    git(&checkout, &["commit", "-q", "-m", "feat: init"], &envs);
    let main_branch = git(&checkout, &["rev-parse", "--abbrev-ref", "HEAD"], &envs)
        .trim()
        .to_owned();

    git(&checkout, &["switch", "-q", "-c", "list"], &envs);
    fs::write(checkout.join("sixstar.json"), "old list\n").unwrap();
    fs::write(checkout.join("sixstar.json.minisig"), "old signature\n").unwrap();
    fs::write(checkout.join("sixstar-key-AAAA.json"), "old handover\n").unwrap();
    fs::write(
        checkout.join("sixstar-key-AAAA.json.minisig"),
        "old handover sig\n",
    )
    .unwrap();
    git(&checkout, &["add", "."], &envs);
    git(
        &checkout,
        &["commit", "-q", "-m", "chore(list): publish serial 0"],
        &envs,
    );
    git(
        &checkout,
        &["init", "-q", "--bare", gh.to_str().unwrap()],
        &envs,
    );
    git(
        &checkout,
        &["init", "-q", "--bare", cb.to_str().unwrap()],
        &envs,
    );
    git(&checkout, &["push", "-q", &gh_text, "list:list"], &envs);
    git(&checkout, &["push", "-q", &cb_text, "list:list"], &envs);
    git(&checkout, &["switch", "-q", &main_branch], &envs);
    git(&checkout, &["branch", "-D", "list"], &envs);

    let server = Server::new();
    serve(&server);
    let draft_path = write_json(home.path(), "draft.json", &{
        let mut value = draft();
        value["hosts"] = json!(BUILT_IN_HOSTS);
        value
    });
    let local = Local::new(&server);
    let report = run_with(&options(&draft_path, &checkout), &local).expect("a report");
    let list_path = checkout.join("sixstar.json");
    let list_bytes = fs::read(&list_path).unwrap();
    fs::write(checkout.join("sixstar.json.minisig"), "new signature\n").unwrap();

    run_printed_steps(&report, &checkout, &gh_text, &cb_text, &envs);

    assert_eq!(
        git(&checkout, &["branch", "--show-current"], &envs).trim(),
        "list-1"
    );
    assert!(!checkout.join(".sixstar-list-1").exists());
    assert_eq!(fs::read(&list_path).unwrap(), list_bytes);
    let names = git(
        &checkout,
        &["--git-dir", &gh_text, "ls-tree", "--name-only", "list"],
        &envs,
    );
    for name in [
        "sixstar.json",
        "sixstar.json.minisig",
        "sixstar-key-AAAA.json",
        "sixstar-key-AAAA.json.minisig",
    ] {
        assert!(names.lines().any(|line| line == name), "{names}");
    }
    assert_eq!(
        git_bytes(
            &checkout,
            &["--git-dir", &gh_text, "show", "list:sixstar.json"],
            &envs,
        ),
        list_bytes
    );
    assert_eq!(
        git_bytes(
            &checkout,
            &["--git-dir", &gh_text, "show", "list:sixstar-key-AAAA.json"],
            &envs,
        ),
        b"old handover\n"
    );
    assert_eq!(
        git(
            &checkout,
            &["--git-dir", &gh_text, "log", "-1", "--format=%s", "list"],
            &envs,
        )
        .trim(),
        "chore(list): publish serial 1"
    );
    assert_eq!(
        git_bytes(
            &checkout,
            &["--git-dir", &cb_text, "show", "list:sixstar.json"],
            &envs,
        ),
        list_bytes
    );
    assert_eq!(
        git_bytes(
            &checkout,
            &["--git-dir", &cb_text, "show", "list:sixstar-key-AAAA.json"],
            &envs,
        ),
        b"old handover\n"
    );
    assert_eq!(
        git(
            &checkout,
            &["--git-dir", &cb_text, "log", "-1", "--format=%s", "list"],
            &envs,
        )
        .trim(),
        "chore(list): publish serial 1"
    );
}

#[test]
fn a_list_made_after_the_printed_steps_must_follow_the_list_the_hosts_serve() {
    let home = Scratch::new("git-steps-again");
    let empty_config = home.path().join("gitconfig-empty");
    fs::write(&empty_config, "").unwrap();
    let checkout = home.path().join("co");
    let out = home.path().join("out");
    let gh = home.path().join("gh.git");
    let cb = home.path().join("cb.git");
    fs::create_dir_all(&checkout).unwrap();
    let home_text = home.path().display().to_string();
    let empty_text = empty_config.display().to_string();
    let gh_text = gh.display().to_string();
    let cb_text = cb.display().to_string();
    let envs = [
        ("HOME", home_text.as_str()),
        ("GIT_CONFIG_GLOBAL", empty_text.as_str()),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_LFS_SKIP_SMUDGE", "1"),
    ];
    git(&checkout, &["init", "-q"], &envs);
    git(&checkout, &["config", "user.name", "tester"], &envs);
    git(
        &checkout,
        &["config", "user.email", "tester@example.invalid"],
        &envs,
    );
    fs::write(checkout.join("README.md"), "readme\n").unwrap();
    git(&checkout, &["add", "README.md"], &envs);
    git(&checkout, &["commit", "-q", "-m", "feat: init"], &envs);
    git(&checkout, &["init", "-q", "--bare", &gh_text], &envs);
    git(&checkout, &["init", "-q", "--bare", &cb_text], &envs);

    let server = Server::new();
    serve(&server);
    let local = Local::new(&server);
    let first_path = write_json(home.path(), "first.json", &draft());
    let report = run_with(&options(&first_path, &out), &local).expect("the first list");
    fs::write(out.join("sixstar.json.minisig"), "first signature\n").unwrap();
    run_printed_steps(&report, &checkout, &gh_text, &cb_text, &envs);
    let published = git_bytes(
        &checkout,
        &["--git-dir", &gh_text, "show", "list:sixstar.json"],
        &envs,
    );
    for (_, path) in HOST_PATHS {
        server.put(&format!("{path}sixstar.json"), &published);
    }
    assert!(!out.join("sixstar.json").exists(), "the steps moved it");

    let mut next = draft();
    next["launcher"]["news"] = serde_json::json!("Plays even sooner.");
    let next_path = write_json(home.path(), "next.json", &next);
    let failure = run_with(&options(&next_path, &out), &local)
        .expect_err("a serial the hosts' list already has")
        .to_string();
    assert_eq!(
        failure,
        "https://raw.githubusercontent.com/cld0x67/sixstar/list/sixstar.json serves serial 1 already, and a launcher that took it refuses serial 1: pass --before with that list and its .minisig beside it"
    );
    assert!(!out.join("sixstar.json").exists());

    let published_path = home.path().join("published.json");
    fs::write(&published_path, &published).unwrap();
    let mut after = options(&next_path, &out);
    after.before = Some(published_path);
    let report = run_with(&after, &local).expect("a list after the hosts' one");
    assert_eq!(read_json(&out.join("sixstar.json"))["serial"], 2);
    assert!(report.contains("  serial: 1 -> 2\n"), "{report}");
}

#[test]
fn a_host_that_answers_no_readable_list_refuses_the_list() {
    let home = Scratch::new("host-down");
    let draft_path = write_json(home.path(), "draft.json", &{
        let mut value = draft();
        value["hosts"] = json!([MIRROR_HOST]);
        value
    });

    let server = Server::new();
    serve(&server);
    server.put("/mirror/sixstar.json", b"{\"format\": \"\\u001b[31m\"}");
    let out = home.path().join("out-junk");
    let failure = run_with(&options(&draft_path, &out), &Local::new(&server))
        .expect_err("a host serving no list")
        .to_string();
    assert_eq!(
        failure,
        "the list at https://mirror.example/list/sixstar.json is not one the launcher of today reads"
    );
    assert!(!out.join("sixstar.json").exists());

    let server = Server::new();
    serve(&server);
    server.redirect("/mirror/sixstar.json", "/mirror/sixstar.json");
    let out = home.path().join("out-loop");
    let failure = run_with(&options(&draft_path, &out), &Local::new(&server))
        .expect_err("a host that never answers")
        .to_string();
    assert!(
        failure.starts_with(
            "cannot ask https://mirror.example/list/sixstar.json for the list the launchers take: "
        ),
        "{failure}"
    );
    assert!(!out.join("sixstar.json").exists());
}
