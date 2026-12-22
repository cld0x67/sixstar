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
        source: [1; 32].into(),
        sha256: [2; 32].into(),
        fraction: String::new(),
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
    let prepared = data.join("tools/.setup/makers").join("01".repeat(32));
    let folder = prepared.join("v1");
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
    let folder = prepared.join("v2");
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
    assert!(!prepared.join("v3").exists());
}

/// With a build chosen, the setup names that build in larp's place, fetches the
/// shared parts and never larp's release, and the start's executable is the build's in its
/// folder of links; the game's folders are the ones larp's start uses.
#[test]
fn a_chosen_build_is_made_ready_in_larps_place_and_larps_release_is_not_fetched() {
    let fixture = Fixture::new("chosen-build");
    let release = fixture.data.join("tools/build-fast/v1/files");
    write_all(
        &release,
        &[("fast.exe", "fast"), ("shader-replace/a.dxil", "shader")],
    );
    let files = Files {
        build: Some(installed("fast", "v1", &release, "fast.exe")),
        ..fixture.files()
    };
    let mut events = Vec::new();
    let ready = fixture.prepare(&files, &mut events).expect("the setup");

    let Proton::Download(proton) = &files.proton else {
        unreachable!("the fixture downloads its Proton")
    };
    let planned = |part, version: &str, download| Planned {
        part,
        version: version.to_owned(),
        download,
    };
    assert_eq!(
        events.first(),
        Some(&Event::Plan(vec![
            planned(Part::Build, "v1", 0),
            planned(Part::Proton, &proton.version, proton.size),
            planned(Part::Umu, &files.umu.version, files.umu.size),
            planned(
                Part::ControllerSupport,
                &files.sdl3.version,
                files.sdl3.size
            ),
            planned(
                Part::ShaderCompiler,
                &files.shader_compiler.version,
                files.shader_compiler.size
            ),
            planned(
                Part::ProtonRuntime,
                &files.runtime.version,
                files.runtime.size
            ),
            planned(Part::WindowsFolder, "", 0),
        ]))
    );
    assert_eq!(
        parts_done(&events),
        [
            Part::Proton,
            Part::Build,
            Part::Umu,
            Part::ControllerSupport,
            Part::ShaderCompiler,
            Part::ProtonRuntime,
            Part::WindowsFolder
        ]
    );
    assert_eq!(
        fixture.requests_for("/larp-v1"),
        [],
        "larp's release was asked for"
    );
    assert!(!fixture.data.join("tools/larp").exists());
    assert!(!fixture.data.join("tools/.setup/larp").exists());

    let tools = fixture.data.join("tools");
    let folder = tools.join(".setup/makers").join("01".repeat(32)).join("v1");
    assert_eq!(ready.larp_exe, folder.join("fast.exe"));
    assert_eq!(
        fs::read(&ready.larp_exe).expect("the build's executable"),
        b"fast"
    );
    assert_eq!(
        fs::read_link(folder.join("shader-replace")).expect("the shaders' link"),
        release.join("shader-replace")
    );
    assert_eq!(
        fs::read_link(folder.join("SDL3.dll")).expect("SDL3.dll beside the executable"),
        tools.join("sdl3/3.4.22/files/SDL3.dll")
    );
    assert_eq!(
        ready,
        Ready {
            game: fixture.data.join("game"),
            read_only: vec![tools.clone()],
            larp_exe: folder.join("fast.exe"),
            proton: tools.join("proton/GE-Proton1/files/GE-Proton1"),
            umu_run: tools.join("umu/1.4.4/files/umu/umu-run"),
            umu_folders: fixture.data.join("game/umu"),
            prefix: fixture.data.join("game/prefix"),
            saves: fixture.data.join("game/data"),
            caches: fixture.data.join("game/cache"),
        }
    );
}
