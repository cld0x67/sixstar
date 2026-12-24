//! A newer launcher, brought into the download folder.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use aws_lc_rs::digest;

use super::*;
use crate::engine::fetch::{Conduct, FetchError};
use crate::engine::list::{File, Kind};
use crate::engine::state::{Folders, Settings, State};
use crate::engine::update::launcher::{download_folder, download_in, get};

const NAME: &str = "sixstar-0.2.0.AppImage";

fn sha256(bytes: &[u8]) -> [u8; 32] {
    digest::digest(&digest::SHA256, bytes)
        .as_ref()
        .try_into()
        .unwrap()
}

/// A host with the launcher's file, and the file as the list names it.
fn hosted(bytes: &[u8], listed: &[u8]) -> (Host, File) {
    let host = Host::new();
    host.put(NAME, bytes);
    let file = File {
        addresses: vec![format!("{}{NAME}", host.address())],
        size: u64::try_from(listed.len()).unwrap(),
        sha256: sha256(listed),
        kind: Kind::Plain,
    };
    (host, file)
}

fn get_into(host: &Host, file: &File, folder: &Scratch) -> Result<Got, LauncherError> {
    get(
        &Conduct::through(host.server.door),
        "0.2.0".to_owned(),
        file,
        &folder.path().join("data"),
        &folder.path().join("Downloads"),
        &Cancel::default(),
        &mut |_| {},
    )
}

#[test]
fn the_new_launcher_lands_in_the_download_folder_beside_what_is_there() {
    let bytes = b"the new launcher".repeat(1000);
    let (host, file) = hosted(&bytes, &bytes);
    let folder = Scratch::new("launcher");
    let downloads = folder.path().join("Downloads");
    fs::create_dir_all(folder.path().join("data")).unwrap();

    let got = get_into(&host, &file, &folder).unwrap();
    let expected = Got {
        version: "0.2.0".to_owned(),
        path: downloads.join(NAME),
    };
    assert_eq!(got, expected);
    assert_eq!(fs::read(&got.path).unwrap(), bytes);
    #[cfg(unix)]
    assert_eq!(
        fs::metadata(&got.path).unwrap().permissions().mode() & 0o777,
        0o755
    );

    assert_eq!(get_into(&host, &file, &folder).unwrap(), expected);
    let person = b"a file of the person".to_vec();
    fs::write(&got.path, &person).unwrap();
    let again = get_into(&host, &file, &folder).unwrap();
    assert_eq!(again.path, downloads.join("sixstar-0.2.0 (2).AppImage"));
    assert_eq!(fs::read(&again.path).unwrap(), bytes);
    assert_eq!(fs::read(downloads.join(NAME)).unwrap(), person);
    let mut names: Vec<_> = fs::read_dir(&downloads)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["sixstar-0.2.0 (2).AppImage", NAME]);
}

#[test]
fn a_launcher_file_falls_through_the_lists_addresses_and_keeps_the_lists_size_and_hash() {
    let bytes = b"the new launcher".repeat(1000);
    for (case, first) in [
        ("missing", None),
        ("other", Some(vec![b'x'; bytes.len()])),
        ("larger", Some([bytes.as_slice(), b"more"].concat())),
    ] {
        let host = Host::new();
        if let Some(first) = first {
            host.put(&format!("one/{NAME}"), &first);
        }
        host.put(&format!("two/{NAME}"), &bytes);
        let file = File {
            addresses: vec![
                format!("{}one/{NAME}", host.address()),
                format!("{}two/{NAME}", host.address()),
            ],
            size: u64::try_from(bytes.len()).unwrap(),
            sha256: sha256(&bytes),
            kind: Kind::Plain,
        };
        let folder = Scratch::new(&format!("launcher-addresses-{case}"));
        fs::create_dir_all(folder.path().join("data")).unwrap();

        let got = get_into(&host, &file, &folder).unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_eq!(
            got.path,
            folder.path().join("Downloads").join(NAME),
            "{case}"
        );
        assert_eq!(fs::read(&got.path).unwrap(), bytes, "{case}");
        assert_eq!(
            host.paths(),
            [format!("/one/{NAME}"), format!("/two/{NAME}")],
            "{case}"
        );
    }
}

#[test]
fn a_launcher_file_whose_addresses_all_fail_lands_nowhere_and_reports_the_last_reason() {
    let bytes = b"the new launcher".repeat(1000);
    let host = Host::new();
    host.put(&format!("two/{NAME}"), &vec![b'x'; bytes.len()]);
    let file = File {
        addresses: vec![
            format!("{}one/{NAME}", host.address()),
            format!("{}two/{NAME}", host.address()),
        ],
        size: u64::try_from(bytes.len()).unwrap(),
        sha256: sha256(&bytes),
        kind: Kind::Plain,
    };
    let folder = Scratch::new("launcher-all-fail");
    fs::create_dir_all(folder.path().join("data")).unwrap();

    let error = get_into(&host, &file, &folder).unwrap_err();
    assert!(
        matches!(
            &error,
            LauncherError::Damaged {
                source: FetchError::WrongSha256 { address, .. },
                ..
            } if address == &format!("{}two/{NAME}", host.address())
        ),
        "{error:?}"
    );
    assert!(!folder.path().join("Downloads").exists());
}

#[test]
fn a_damaged_launcher_is_named_and_never_lands() {
    let bytes = b"the new launcher".repeat(1000);
    let mut damaged = bytes.clone();
    damaged[10] = b'X';
    let (host, file) = hosted(&damaged, &bytes);
    let folder = Scratch::new("damaged");
    fs::create_dir_all(folder.path().join("data")).unwrap();

    let error = get_into(&host, &file, &folder).unwrap_err();
    assert!(
        matches!(&error, LauncherError::Damaged { version, source: FetchError::WrongSha256 { .. } } if version == "0.2.0"),
        "{error:?}"
    );
    assert!(!folder.path().join("Downloads").exists());
}

#[test]
fn an_address_whose_name_is_no_plain_name_gives_the_file_a_name_of_its_own() {
    let bytes = b"the new launcher".to_vec();
    let host = Host::new();
    host.put("SixStar%200.2.0.AppImage", &bytes);
    let file = File {
        addresses: vec![format!("{}SixStar%200.2.0.AppImage", host.address())],
        size: u64::try_from(bytes.len()).unwrap(),
        sha256: sha256(&bytes),
        kind: Kind::Plain,
    };
    let folder = Scratch::new("named");
    fs::create_dir_all(folder.path().join("data")).unwrap();

    let got = get_into(&host, &file, &folder).unwrap();
    let named = if cfg!(windows) {
        "Downloads/sixstar-windows-0.2.0"
    } else {
        "Downloads/sixstar-0.2.0"
    };
    assert_eq!(got.path, folder.path().join(named));
    assert_eq!(fs::read(&got.path).unwrap(), bytes);
    let package = if cfg!(windows) {
        "sixstar-windows"
    } else {
        "sixstar"
    };
    assert!(
        folder
            .path()
            .join("data/tools")
            .join(package)
            .join("0.2.0")
            .join("record.json")
            .is_file()
    );
}

/// One data folder used by both systems keeps one launcher download for each: the other system's
/// folder and its record stay byte-for-byte, and nothing is set aside.
#[test]
fn a_shared_data_folder_keeps_both_systems_launcher_downloads() {
    let bytes = b"the new launcher".repeat(1000);
    let (host, file) = hosted(&bytes, &bytes);
    let folder = Scratch::new("launcher-shared");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let ours = if cfg!(windows) {
        "sixstar-windows"
    } else {
        "sixstar"
    };
    let theirs = if cfg!(windows) {
        "sixstar"
    } else {
        "sixstar-windows"
    };
    let foreign = data.join("tools").join(theirs).join("0.2.0");
    let foreign_file = foreign.join("files/foreign");
    let foreign_record = foreign.join("record.json");
    fs::create_dir_all(foreign_file.parent().unwrap()).unwrap();
    fs::write(&foreign_file, b"the other system's copy").unwrap();
    let record = if cfg!(windows) {
        r#"{"sha256":"0000000000000000000000000000000000000000000000000000000000000000","kind":{"File":{"name":"sixstar"}},"entries":[[{"Unix":[115,105,120,115,116,97,114]},{"File":{"size":1,"sha256":"0000000000000000000000000000000000000000000000000000000000000000","executable":false}}]]}"#
    } else {
        r#"{"sha256":"0000000000000000000000000000000000000000000000000000000000000000","kind":{"File":{"name":"sixstar"}},"entries":[[{"Windows":[115,105,120,115,116,97,114]},{"File":{"size":1,"sha256":"0000000000000000000000000000000000000000000000000000000000000000","executable":false}}]]}"#
    };
    fs::write(&foreign_record, record).unwrap();

    let got = get_into(&host, &file, &folder).unwrap();
    assert_eq!(got.path, folder.path().join("Downloads").join(NAME));
    assert!(
        data.join("tools")
            .join(ours)
            .join("0.2.0")
            .join("record.json")
            .is_file()
    );
    assert_eq!(fs::read(&foreign_file).unwrap(), b"the other system's copy");
    assert_eq!(fs::read_to_string(&foreign_record).unwrap(), record);
    let kept: Vec<_> = fs::read_dir(data.join("tools").join(ours))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".kept-"))
        .collect();
    assert!(kept.is_empty(), "a folder was set aside: {kept:?}");
}

#[test]
fn a_list_without_a_launcher_for_this_system_names_none() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, Duration::from_hours(24));
    let mut other_only = list(11);
    let other = if cfg!(target_os = "windows") {
        "linux"
    } else {
        "windows"
    };
    other_only["launcher"]["files"] = json!([{
        "system": other,
        "file": file("sixstar-0.2.0.zip", "zip", 90)
    }]);
    host.put_list("sixstar.json", &other_only, &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));

    let folder = Scratch::new("none");
    let game = folder.path().join("game");
    fs::create_dir_all(&game).unwrap();
    fs::write(game.join("game.exe"), b"MZ").unwrap();
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    let config = folder.path().join("config");
    settings.save(&config).unwrap();
    let mut state = State::open(Folders {
        config,
        data: folder.path().join("data"),
    })
    .unwrap();
    let data = state.judge().unwrap();
    let got = bench
        .updates
        .get_launcher(&data, folder.path(), &Cancel::default(), &mut |_| {});
    assert!(matches!(got, Err(LauncherError::NoFile)), "{got:?}");
}

#[test]
fn the_download_folder_is_the_one_user_dirs_names() {
    let home = Path::new("/home/someone");
    let cases = [
        (
            "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n",
            Some("/home/someone/Downloads"),
        ),
        (
            "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/Herunterladen\"\n",
            Some("/home/someone/Herunterladen"),
        ),
        (
            "XDG_DOWNLOAD_DIR=\"/data/incoming\"\n",
            Some("/data/incoming"),
        ),
        ("XDG_DOWNLOAD_DIR=\"$HOME/\"\n", None),
        ("XDG_DOWNLOAD_DIR=\"$HOME\"\n", None),
        ("XDG_DOWNLOAD_DIR=\"$HOMEDIR/Downloads\"\n", None),
        ("XDG_DOWNLOAD_DIR=\"downloads\"\n", None),
        ("XDG_DOWNLOAD_DIR=$HOME/Downloads\n", None),
        ("", None),
    ];
    for (dirs, expected) in cases {
        assert_eq!(
            download_in(dirs, home),
            expected.map(PathBuf::from),
            "{dirs:?}"
        );
    }
}

#[test]
fn the_download_folder_is_downloads_under_home() {
    let home = Scratch::new("download-home");
    let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let test = "engine::update::tests::launcher::the_download_folder_child";
    let output = std::process::Command::new(std::env::current_exe().expect("this test program"))
        .args([test, "--exact", "--ignored", "--nocapture"])
        .env_clear()
        .env(variable, home.path())
        .output()
        .expect("start the test binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("1 passed"), "{stdout}");
}

#[test]
#[ignore = "started by the_download_folder_is_downloads_under_home"]
fn the_download_folder_child() {
    let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = PathBuf::from(std::env::var_os(variable).expect("the test set the home variable"));
    assert_eq!(download_folder(), Some(home.join("Downloads")));
}
