//! A list that names the next key also yields the handover copy and signs both.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::json;
use sixstar::engine::list::{Accepted, Lists};

use crate::run_with;

use super::*;

struct TestKey {
    folder: Scratch,
    public: String,
    number: String,
}

impl TestKey {
    fn new() -> Self {
        let folder = Scratch::new("key");
        minisign(
            &folder,
            &["-G", "-E", "-W", "-p", "key.pub", "-s", "key.sec"],
        );
        let text = fs::read_to_string(folder.path().join("key.pub")).unwrap();
        let mut lines = text.lines();
        let comment = lines.next().unwrap();
        let number = comment.rsplit(' ').next().unwrap().to_owned();
        let public = lines.next().unwrap().to_owned();
        Self {
            folder,
            public,
            number,
        }
    }

    fn sign(&self, file: &Path, signature: &Path) -> Vec<u8> {
        minisign(
            &self.folder,
            &[
                "-S",
                "-W",
                "-s",
                "key.sec",
                "-m",
                file.to_str().unwrap(),
                "-x",
                signature.to_str().unwrap(),
            ],
        );
        fs::read(signature).unwrap()
    }
}

fn minisign(folder: &Scratch, arguments: &[&str]) {
    let output = Command::new("minisign")
        .args(arguments)
        .current_dir(folder.path())
        .env("HOME", folder.path())
        .stdin(Stdio::null())
        .output()
        .expect("these tests need the program minisign");
    assert!(
        output.status.success(),
        "minisign {arguments:?}: {output:?}"
    );
}

#[test]
fn handover_file_is_named_by_the_key_number_ask_rs_uses() {
    let maker = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
    assert_eq!(
        crate::handover_file(maker).unwrap(),
        "sixstar-key-299152D06432C099.json"
    );
    assert_eq!(
        crate::handover_file("RWS*").unwrap_err().to_string(),
        "--signing-key \"RWS*\" is not a public key"
    );
    assert_eq!(
        crate::handover_file("RWSZ").unwrap_err().to_string(),
        "--signing-key \"RWSZ\" is not a public key"
    );
    let key = TestKey::new();
    assert_eq!(
        crate::handover_file(&key.public).unwrap(),
        format!("sixstar-key-{}.json", key.number)
    );
}

#[test]
fn a_list_naming_next_key_yields_its_handover_and_signs_both() {
    let home = Scratch::new("handover");
    let out = home.path().join("out");
    let signer = TestKey::new();
    let next = TestKey::new();
    assert_ne!(signer.number, next.number, "two keys name two files");
    let mut draft_value = draft();
    draft_value["next_key"] = json!(next.public);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    fs::create_dir_all(&out).unwrap();
    let mut old = before(4);
    old["next_key"] = json!(signer.public);
    fs::write(out.join("sixstar.json"), old.to_string()).unwrap();
    let server = Server::new();
    serve(&server);
    let mut options = options(&draft_path, &out);
    options.key = signer.folder.path().join("key.sec");
    options.signing_key = Some(signer.public.clone());
    let local = Local::new(&server);

    let report = run_with(&options, &local).expect("a handover list is made");

    let list_path = out.join("sixstar.json");
    let handover_name = format!("sixstar-key-{}.json", signer.number);
    let handover_path = out.join(&handover_name);
    let list_bytes = fs::read(&list_path).expect("the list");
    let handover_bytes = fs::read(&handover_path).expect("the handover list");
    assert_eq!(handover_bytes, list_bytes);
    assert!(
        !out.join(format!("sixstar-key-{}.json", next.number))
            .exists()
    );

    let commands: Vec<&str> = report
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("minisign -S "))
        .collect();
    assert_eq!(commands.len(), 2, "{report}");
    let list_sig = out.join("sixstar.json.minisig");
    let handover_sig = out.join(format!("{handover_name}.minisig"));
    let key_text = options.key.display().to_string();
    let expected: Vec<String> = [(&list_path, &list_sig), (&handover_path, &handover_sig)]
        .into_iter()
        .map(|(file, signature)| {
            format!(
                "minisign -S -s {key_text} -m {} -x {}",
                file.display(),
                signature.display()
            )
        })
        .collect();
    assert_eq!(commands, expected);
    assert!(report.contains(&next.public), "{report}");
    assert!(!list_sig.exists());
    assert!(!handover_sig.exists());

    let list_sig_bytes = signer.sign(&list_path, &list_sig);
    let handover_sig_bytes = signer.sign(&handover_path, &handover_sig);

    let launcher = Scratch::new("launcher");
    let mut lists = Lists::open_from(launcher.path(), &signer.public, &before(4).to_string())
        .expect("a launcher trusting the signing key");
    assert_eq!(
        lists.accept(&list_bytes, &list_sig_bytes).unwrap(),
        Accepted::New
    );
    assert_eq!(lists.current().serial, 5);
    assert_eq!(lists.trusted_key(), next.public);

    let fresh = Scratch::new("handover-launcher");
    let mut lists = Lists::open_from(fresh.path(), &signer.public, &before(4).to_string())
        .expect("a launcher that missed the list");
    assert_eq!(
        lists.accept(&handover_bytes, &handover_sig_bytes).unwrap(),
        Accepted::New
    );
    assert_eq!(lists.current().serial, 5);
    assert_eq!(lists.trusted_key(), next.public);

    let after_path = launcher.path().join("after.json");
    let after_sig_path = launcher.path().join("after.json.minisig");
    fs::write(&after_path, before(6).to_string()).unwrap();
    let after_sig = next.sign(&after_path, &after_sig_path);
    assert_eq!(
        lists
            .accept(&fs::read(&after_path).unwrap(), &after_sig)
            .unwrap(),
        Accepted::New
    );
    assert_eq!(lists.current().serial, 6);
    assert_eq!(lists.trusted_key(), next.public);
}

#[test]
fn a_list_naming_next_key_needs_a_valid_signing_key() {
    let home = Scratch::new("handover-key");
    let maker = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
    let mut draft_value = draft();
    draft_value["next_key"] = json!(maker);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);

    let cases: [(Option<&str>, &str); 5] = [
        (
            None,
            "the list names a next_key and needs --signing-key <PUBLIC_KEY> to name the handover list",
        ),
        (
            Some("not a key"),
            "--signing-key \"not a key\" is not a public key",
        ),
        (Some("RWSZ"), "--signing-key \"RWSZ\" is not a public key"),
        (
            Some("AAAAAAAAAAAAAAAA"),
            "--signing-key \"AAAAAAAAAAAAAAAA\" is not a public key",
        ),
        (Some(""), "--signing-key \"\" is not a public key"),
    ];
    for (number, (signing_key, expected)) in cases.into_iter().enumerate() {
        let server = Server::new();
        serve(&server);
        let out = home.path().join(format!("out-{number}"));
        fs::create_dir_all(&out).unwrap();
        let old = before(4).to_string().into_bytes();
        fs::write(out.join("sixstar.json"), &old).unwrap();
        let mut options = options(&draft_path, &out);
        options.signing_key = signing_key.map(str::to_owned);
        let local = Local::new(&server);

        let failure = run_with(&options, &local).expect_err(expected).to_string();
        assert_eq!(failure, expected);
        assert_eq!(fs::read(out.join("sixstar.json")).unwrap(), old);
        assert_eq!(server.requests(), Vec::<(String, String)>::new());
    }
}

#[test]
fn a_later_key_change_bases_steps_on_the_host_branch_and_keeps_earlier_handovers() {
    let home = Scratch::new("handover-later");
    let out = home.path().join("out");
    let signer = TestKey::new();
    let next = TestKey::new();
    let mut draft_value = draft();
    draft_value["next_key"] = json!(next.public);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    fs::create_dir_all(&out).unwrap();
    let mut old = before(4);
    old["next_key"] = json!(signer.public);
    fs::write(out.join("sixstar.json"), old.to_string()).unwrap();
    let old_handover = out.join("sixstar-key-1111111111111111.json");
    let old_handover_sig = out.join("sixstar-key-1111111111111111.json.minisig");
    fs::write(&old_handover, b"an earlier handover list").unwrap();
    fs::write(&old_handover_sig, b"its signature").unwrap();
    let server = Server::new();
    serve(&server);
    let mut options = options(&draft_path, &out);
    options.key = signer.folder.path().join("key.sec");
    options.signing_key = Some(signer.public.clone());
    let local = Local::new(&server);

    let report = run_with(&options, &local).expect("a later handover list");

    assert_eq!(
        fs::read(&old_handover).unwrap(),
        b"an earlier handover list"
    );
    assert_eq!(fs::read(&old_handover_sig).unwrap(), b"its signature");
    let handover_name = format!("sixstar-key-{}.json", signer.number);
    assert_eq!(
        fs::read(out.join(&handover_name)).unwrap(),
        fs::read(out.join("sixstar.json")).unwrap()
    );
    assert!(
        report
            .contains("Keep every earlier sixstar-key-*.json and its .minisig on the branch too."),
        "{report}"
    );
    assert!(
        report.contains(
            "git fetch https://github.com/uwuclxdy/sixstar list || git fetch https://codeberg.org/uwuclxdy/sixstar list"
        ),
        "{report}"
    );
    assert!(
        report.contains(
            "if git rev-parse --verify -q FETCH_HEAD >/dev/null; then git switch -C list-5 FETCH_HEAD; else git switch --orphan list-5; fi && mv .sixstar-list-5/* . && rmdir .sixstar-list-5"
        ),
        "{report}"
    );
    assert!(
        report.contains(&format!(
            "git add sixstar.json sixstar.json.minisig {handover_name} {handover_name}.minisig && git commit -m \"chore(list): publish serial 5\""
        )),
        "{report}"
    );
    assert!(
        report.contains(
            "git push https://github.com/uwuclxdy/sixstar list-5:list && git push https://codeberg.org/uwuclxdy/sixstar list-5:list"
        ),
        "{report}"
    );
}

#[test]
fn a_signing_key_that_did_not_take_over_is_refused() {
    let home = Scratch::new("handover-wrong-key");
    let signer = TestKey::new();
    let other = TestKey::new();
    let next = TestKey::new();
    let mut draft_value = draft();
    draft_value["next_key"] = json!(next.public);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let mut old = before(4);
    old["next_key"] = json!(signer.public);
    let old_bytes = old.to_string().into_bytes();
    fs::write(out.join("sixstar.json"), &old_bytes).unwrap();
    let server = Server::new();
    serve(&server);
    let mut options = options(&draft_path, &out);
    options.key = signer.folder.path().join("key.sec");
    options.signing_key = Some(other.public.clone());
    let local = Local::new(&server);

    let failure = run_with(&options, &local)
        .expect_err("a signing key that did not take over")
        .to_string();
    assert_eq!(
        failure,
        format!(
            "--signing-key \"{}\" is not the key that signs the new list: it needs to be {}",
            other.public, signer.public
        )
    );
    assert_eq!(fs::read(out.join("sixstar.json")).unwrap(), old_bytes);
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
}

#[test]
fn a_signing_key_that_is_not_the_built_in_key_is_refused() {
    let home = Scratch::new("handover-built-in-key");
    let maker = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
    let other = TestKey::new();
    let mut draft_value = draft();
    draft_value["next_key"] = json!(maker);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    let server = Server::new();
    serve(&server);
    let mut options = options(&draft_path, &out);
    options.key = other.folder.path().join("key.sec");
    options.signing_key = Some(other.public.clone());
    let local = Local::new(&server);

    let failure = run_with(&options, &local)
        .expect_err("a signing key that is not the built-in one")
        .to_string();
    assert_eq!(
        failure,
        format!(
            "--signing-key \"{}\" is not the key that signs the new list: it needs to be {maker}",
            other.public
        )
    );
    assert!(!out.join("sixstar.json").exists());
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
}

#[test]
fn a_rotation_list_checks_the_signature_of_the_list_before() {
    let home = Scratch::new("handover-before-sig");
    let signer = TestKey::new();
    let next = TestKey::new();
    let other = TestKey::new();
    let mut draft_value = draft();
    draft_value["next_key"] = json!(next.public);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);

    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let before_path = out.join("sixstar.json");
    let before_bytes = before(4).to_string();
    fs::write(&before_path, &before_bytes).unwrap();
    signer.sign(&before_path, &out.join("sixstar.json.minisig"));
    let server = Server::new();
    serve(&server);
    let mut opts = options(&draft_path, &out);
    opts.key = signer.folder.path().join("key.sec");
    opts.signing_key = Some(signer.public.clone());
    let local = Local::new(&server);

    let report = run_with(&opts, &local).expect("the key that signed the before list rotates it");
    let handover_name = format!("sixstar-key-{}.json", signer.number);
    assert_eq!(
        fs::read(out.join(&handover_name)).unwrap(),
        fs::read(out.join("sixstar.json")).unwrap()
    );
    assert!(
        !out.join(format!("sixstar-key-{}.json", next.number))
            .exists()
    );
    assert!(report.contains(&handover_name), "{report}");

    let out_mismatch = home.path().join("out-mismatch");
    fs::create_dir_all(&out_mismatch).unwrap();
    let before_path_mismatch = out_mismatch.join("sixstar.json");
    fs::write(&before_path_mismatch, &before_bytes).unwrap();
    signer.sign(
        &before_path_mismatch,
        &out_mismatch.join("sixstar.json.minisig"),
    );
    let server_mismatch = Server::new();
    serve(&server_mismatch);
    let mut options_mismatch = options(&draft_path, &out_mismatch);
    options_mismatch.key = other.folder.path().join("key.sec");
    options_mismatch.signing_key = Some(other.public.clone());
    let local_mismatch = Local::new(&server_mismatch);

    let failure = run_with(&options_mismatch, &local_mismatch)
        .expect_err("a signing key that did not sign the before list")
        .to_string();
    assert_eq!(
        failure,
        format!(
            "--signing-key \"{}\" did not sign the list before ({})",
            other.public,
            out_mismatch.join("sixstar.json.minisig").display()
        )
    );
    assert_eq!(
        fs::read(&before_path_mismatch).unwrap(),
        before_bytes.as_bytes()
    );
    assert_eq!(server_mismatch.requests(), Vec::<(String, String)>::new());
    assert!(
        !out_mismatch
            .join(format!("sixstar-key-{}.json", other.number))
            .exists()
    );
}

#[test]
fn a_key_change_over_a_list_before_without_its_signature_is_refused() {
    let home = Scratch::new("handover-unsigned-before");
    let next = TestKey::new();
    let mut draft_value = draft();
    draft_value["next_key"] = json!(next.public);
    let draft_path = write_json(home.path(), "draft.json", &draft_value);
    let out = home.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let old_bytes = before(4).to_string().into_bytes();
    fs::write(out.join("sixstar.json"), &old_bytes).unwrap();
    let server = Server::new();
    serve(&server);
    let mut options = options(&draft_path, &out);
    options.signing_key = Some(next.public.clone());
    let local = Local::new(&server);

    let failure = run_with(&options, &local)
        .expect_err("no signature to check the signing key against")
        .to_string();
    assert_eq!(
        failure,
        format!(
            "the list before has no signature at {}; a list that names a next_key needs it to check --signing-key",
            out.join("sixstar.json.minisig").display()
        )
    );
    assert_eq!(fs::read(out.join("sixstar.json")).unwrap(), old_bytes);
    assert!(
        !out.join(format!("sixstar-key-{}.json", next.number))
            .exists()
    );
    assert_eq!(server.requests(), Vec::<(String, String)>::new());
}
