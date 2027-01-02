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
        damaged: false,
        rules: crate::engine::list::Rules::default(),
        direct3d: None,
        engine: crate::engine::list::Engine::Larp,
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
    let tools = Tools::find(&data).expect("the tools folder");

    let fast = installed("fast", "v1", &release, "bin/run.exe");
    let exe = prepare_build_in(&tools, &fast, &sdl3).expect("make the build's folder");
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

    // Another `SDL3.dll` makes the folder anew, or takes the old one's place beside a file that a
    // person put into it.
    let newer = data.join("tools/sdl3/3.4.24/files");
    write_all(&newer, &[("SDL3.dll", "newer sdl3")]);
    assert_eq!(prepare_build_in(&tools, &fast, &newer).expect("anew"), exe);
    let controller = |sdl3: &Path| {
        assert_eq!(
            kinds(&folder).get("bin/SDL3.dll"),
            Some(&link(sdl3.join("SDL3.dll")))
        );
    };
    controller(&newer);
    fs::write(folder.join("marker"), "made before").expect("mark the folder");
    assert_eq!(prepare_build_in(&tools, &fast, &newer).expect("again"), exe);
    assert_eq!(prepare_build_in(&tools, &fast, &sdl3).expect("back"), exe);
    controller(&sdl3);
    assert_eq!(
        fs::read(folder.join("marker")).expect("the person's file"),
        b"made before"
    );
    let beside: Vec<_> = fs::read_dir(&prepared)
        .expect("list the prepared folders")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(beside, ["v1"]);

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
    let exe = prepare_build_in(&tools, &installed("top", "v2", &top, "start.exe"), &sdl3)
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
        &tools,
        &installed("other", "v3", &top, "start.exe"),
        &missing,
    );
    assert!(
        matches!(&result, Err(SetupError::Incomplete { part: Part::ControllerSupport, missing }) if missing == Path::new("SDL3.dll")),
        "{result:?}"
    );
    assert!(!prepared.join("v3").exists());
}

/// larp creates `options.ini` from the release's `options.example.ini` at its root, which is the
/// prepared folder. Bytes of the example are the build's: the next start keeps its links as they
/// are and a removal takes the folder. Other bytes are a person's file and keep all of it.
#[test]
fn larp_options_from_the_released_example_is_the_builds_and_other_bytes_are_the_persons() {
    use std::os::unix::fs::MetadataExt;
    for persons in [false, true] {
        let name = if persons {
            "build-options-person"
        } else {
            "build-options"
        };
        let scratch = Scratch::new(name);
        let data = scratch.0.join("data");
        let release = data.join("tools/build-options/v1/files");
        write_all(
            &release,
            &[
                ("bin/run.exe", "run"),
                ("options.example.ini", "[larp]\ncard_budget = 4096\n"),
            ],
        );
        let sdl3 = data.join("tools/sdl3/3.4.22/files");
        write_all(&sdl3, &[("SDL3.dll", "sdl3")]);
        let tools = Tools::find(&data).expect("the tools folder");
        let build = installed("options", "v1", &release, "bin/run.exe");
        let exe = prepare_build_in(&tools, &build, &sdl3).expect("make the build's folder");
        let prepared = data.join("tools/.setup/makers").join("01".repeat(32));
        let folder = prepared.join("v1");
        assert_eq!(exe, folder.join("bin/run.exe"));
        let options = if persons {
            b"[larp]\ncard_budget = 2048\n".as_slice()
        } else {
            b"[larp]\ncard_budget = 4096\n".as_slice()
        };
        fs::write(folder.join("options.ini"), options).expect("write options");
        let inode = |path: &Path| fs::symlink_metadata(path).expect("look at it").ino();
        let before = (inode(&folder), inode(&exe));
        if !persons {
            fs::set_permissions(&prepared, fs::Permissions::from_mode(0o500))
                .expect("keep the parent from making a new layout");
        }
        let again = prepare_build_in(&tools, &build, &sdl3);
        if !persons {
            fs::set_permissions(&prepared, fs::Permissions::from_mode(0o700))
                .expect("let the parent be written again");
        }
        assert_eq!(again.expect("start again"), exe, "person's: {persons}");
        assert_eq!(
            (inode(&folder), inode(&exe)),
            before,
            "linked anew, person's: {persons}"
        );
        assert_eq!(fs::read(folder.join("options.ini")).expect("kept"), options);
        clear_prepared(&prepared, Path::new("bin/run.exe"), None).expect("remove the build");
        assert_eq!(
            fs::read(folder.join("options.ini")).ok().as_deref(),
            persons.then_some(options),
            "what the removal leaves, person's: {persons}"
        );
        assert_eq!(
            prepared.exists(),
            persons,
            "the folder after the removal, person's: {persons}"
        );
    }
}

#[test]
fn successive_setups_share_title_bytes_but_plan_distinct_writable_caches() {
    use std::ffi::OsStr;

    use crate::engine::builds::Source;
    use crate::engine::find::join::Joined;
    use crate::engine::launch::{Inputs, plan};
    use crate::engine::list;

    let fixture = Fixture::new("shared-title");
    let mut files = fixture.files();
    let game = Joined {
        folder: fixture.home.join("original"),
        exe: fixture.home.join("original/start.exe"),
        read_only: vec![fixture.home.join("original")],
        kept: Vec::new(),
    };
    let mut settings = crate::engine::state::Settings::default();
    settings.sandbox_off = true;
    let mut previous = None;
    for (build, cache, value) in [
        (None, "larp", "first"),
        (Some("fast"), "build-66617374", "second"),
        (Some("wide"), "build-77696465", "third"),
        (None, "larp", "last"),
    ] {
        settings.build = build.map(str::to_owned);
        files.build = build.map(|id| {
            let release = fixture.data.join(format!("tools/build-{id}/v1/files"));
            write_all(&release, &[("run.exe", id)]);
            // As an installation names it: two entries of the list differ in their ids at least.
            let source = Source::of(&list::Build {
                id: id.to_owned(),
                name: "A build".to_owned(),
                line: String::new(),
                repository: "https://example.org/maker/build".to_owned(),
                executable: "run.exe".to_owned(),
                tag_prefix: None,
                tag_suffix: None,
                other_suffixes: Vec::new(),
                archive_name: None,
                archive_parts: None,
                systems: vec![list::System::Linux],
                makers: Vec::new(),
                not_makers: Vec::new(),
                rules: crate::engine::list::Rules::default(),
                direct3d: None,
                engine: list::Engine::Larp,
            });
            Build {
                source: source.key(),
                ..installed(id, "v1", &release, "run.exe")
            }
        });
        let ready = fixture.prepare(&files, &mut Vec::new()).unwrap();
        let start = plan(&Inputs {
            settings: &settings,
            card: None,
            preset: &[],
            ready: &ready,
            game: &game,
            data_folder: &fixture.data,
            log: &fixture.data.join("logs/session.log"),
            wayland: None,
            processors: 4,
            build: None,
        })
        .unwrap();
        let data = fixture.data.join("game/data");
        let expected = fixture.data.join("game/cache").join(cache);
        for (name, path) in [("LARP_DATA_DIR", &data), ("LARP_CACHE_DIR", &expected)] {
            let windows = format!("Z:{}", path.to_str().unwrap().replace('/', "\\"));
            assert_eq!(start.variables[OsStr::new(name)], OsStr::new(&windows));
        }
        let slot = ready.saves.join("0000A1B2/saves/slot");
        if let Some(previous) = previous {
            assert_eq!(fs::read_to_string(&slot).unwrap(), previous);
        }
        fs::create_dir_all(slot.parent().unwrap()).unwrap();
        fs::write(slot, value).unwrap();
        previous = Some(value);
        let shader = ready.caches.join("pipelines");
        if value == "last" {
            assert_eq!(fs::read(&shader).unwrap(), b"first");
        } else {
            assert!(!shader.try_exists().unwrap());
            fs::write(&shader, value).unwrap();
            assert_eq!(
                fs::read(expected.join("pipelines")).unwrap(),
                value.as_bytes()
            );
        }
    }
}

/// The larp of each repository link gets a shader cache of its own; the official larp and the
/// builds of the signed list keep the folders they have.
#[test]
fn a_repository_larps_shader_cache_is_its_own() {
    use crate::engine::builds::{self, Source};

    let fixture = Fixture::new("link-cache");
    for (link, cache) in [
        (
            "https://forge.example/maker/larp",
            "build-6c6172702d3634626539376533313363626163393030356139623730353461366462346231",
        ),
        (
            "https://forge.example/maker/other",
            "build-6c6172702d3535393964633164353133663161333337393435353538353766653936313131",
        ),
    ] {
        let build = builds::larp_build(link).expect("a repository link");
        let source = Source::of(&build).key();
        let release = fixture.data.join(format!("tools/maker-{source}/v2/files"));
        write_all(&release, &[("bin/larp.exe", "the fork")]);
        let installed = Build {
            source,
            ..installed("larp", "v2", &release, "bin/larp.exe")
        };
        let files = Files {
            build: Some(installed),
            ..fixture.files()
        };
        let ready = fixture.prepare(&files, &mut Vec::new()).expect("the setup");
        assert_eq!(
            ready.caches,
            fixture.data.join("game/cache").join(cache),
            "{link}"
        );
        assert_eq!(fs::read(ready.larp_exe).expect("the fork"), b"the fork");
    }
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
        is_here: part == Part::Build,
        download,
        size: download,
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
            caches: fixture.data.join("game/cache/build-66617374"),
            tools: fixture.tools(),
        }
    );
}
