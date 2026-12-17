//! The start's folder of a build from its maker's release, made as the setup makes larp's.

use super::*;
use crate::engine::builds::Installed as Build;

fn write_all(root: &Path, files: &[(&str, &str)]) {
    for (path, content) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a folder")).expect("make the folder");
        fs::write(path, content).expect("write the file");
    }
}

fn installed(id: &str, version: &str, root: &Path, executable: &str) -> Build {
    Build {
        id: id.to_owned(),
        version: version.to_owned(),
        published: 1,
        root: root.to_owned(),
        executable: PathBuf::from(executable),
    }
}

#[test]
fn a_builds_folder_links_its_release_with_sdl3_beside_its_executable_and_no_d3d12() {
    let scratch = Scratch::new("build-folder");
    let data = scratch.0.join("data");
    let release = data.join("tools/build-fast/v1/files/Fast v1");
    write_all(
        &release,
        &[
            ("bin/run.exe", "run"),
            ("bin/D3D12/core.dll", "core"),
            ("bin/SDL3.dll", "the maker's own"),
            ("bin/shaders/a.dxil", "shader"),
            ("options.ini", "[fast]"),
        ],
    );
    let sdl3 = data.join("tools/sdl3/3.4.22/files");
    write_all(&sdl3, &[("SDL3.dll", "sdl3")]);
    let before = kinds(&release);

    let fast = installed("fast", "v1", &release, "bin/run.exe");
    let exe = prepare_build_in(&data, &fast, &sdl3).expect("make the build's folder");
    let folder = data.join("tools/.setup/builds/fast/v1");
    assert_eq!(exe, folder.join("bin/run.exe"));
    let link = |target: PathBuf| format!("link {}", target.display());
    assert_eq!(
        kinds(&folder),
        BTreeMap::from([
            ("bin".to_owned(), "folder".to_owned()),
            ("bin/SDL3.dll".to_owned(), link(sdl3.join("SDL3.dll"))),
            ("bin/run.exe".to_owned(), link(release.join("bin/run.exe"))),
            ("bin/shaders".to_owned(), link(release.join("bin/shaders"))),
            ("options.ini".to_owned(), link(release.join("options.ini"))),
        ])
    );
    assert_eq!(fs::read(&exe).expect("read the executable"), b"run");
    assert_eq!(
        kinds(&release),
        before,
        "the release stays as it was fetched"
    );

    // Made once, the folder is taken as it is; another `SDL3.dll` makes it anew.
    fs::write(folder.join("marker"), "made before").expect("mark the folder");
    assert_eq!(prepare_build_in(&data, &fast, &sdl3).expect("again"), exe);
    assert!(folder.join("marker").exists());
    let newer = data.join("tools/sdl3/3.4.24/files");
    write_all(&newer, &[("SDL3.dll", "newer sdl3")]);
    assert_eq!(prepare_build_in(&data, &fast, &newer).expect("anew"), exe);
    assert!(!folder.join("marker").exists());
    assert_eq!(
        kinds(&folder).get("bin/SDL3.dll"),
        Some(&link(newer.join("SDL3.dll")))
    );

    // An executable at the top of its release: the `D3D12` beside it is left out too.
    let top = data.join("tools/build-top/v2/files");
    write_all(
        &top,
        &[
            ("start.exe", "start"),
            ("D3D12/core.dll", "core"),
            ("shaders/b.dxil", "shader"),
        ],
    );
    let exe = prepare_build_in(&data, &installed("top", "v2", &top, "start.exe"), &sdl3)
        .expect("make the other build's folder");
    let folder = data.join("tools/.setup/builds/top/v2");
    assert_eq!(exe, folder.join("start.exe"));
    assert_eq!(
        kinds(&folder),
        BTreeMap::from([
            ("SDL3.dll".to_owned(), link(sdl3.join("SDL3.dll"))),
            ("shaders".to_owned(), link(top.join("shaders"))),
            ("start.exe".to_owned(), link(top.join("start.exe"))),
        ])
    );

    // Without `SDL3.dll` nothing is made.
    let missing = data.join("tools/sdl3/none/files");
    let result = prepare_build_in(
        &data,
        &installed("other", "v3", &top, "start.exe"),
        &missing,
    );
    assert!(
        matches!(&result, Err(SetupError::Incomplete { part: Part::ControllerSupport, missing }) if missing == Path::new("SDL3.dll")),
        "{result:?}"
    );
    assert!(!data.join("tools/.setup/builds/other").exists());
}
