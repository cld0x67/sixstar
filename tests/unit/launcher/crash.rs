//! What the launcher's worker makes of a crash that a window cannot be driven to without a real
//! build: the crash of a build from its maker's release.

use std::path::PathBuf;

use super::crash::Run;
use super::tests::parts_on;
use super::{After, Stage, Worker, mpsc, play};
use crate::engine::launch::{KeptAwake, Outcome};
use crate::engine::list::{Lists, Overrides};
use crate::engine::preset::Computer;
use crate::engine::state::Folders;
use crate::engine::update::Updates;
use crate::engine::watch::{Crash, Ending, Known, Verdict};

/// The end of a game the built-in list's fix `series-s-native` matches.
fn native_crash() -> Outcome {
    Outcome {
        ending: Ending {
            verdict: Verdict::Crashed(Crash {
                code: Some(-2_147_483_645),
                line: None,
                known: Some(Known::Breakpoint),
            }),
            last_lines: [
                "larp: unhandled exception 0x80000003 at larp-image-b99f876b74d4a77f.dll+0x2219650",
                "rax 0x1 rdx 0x882000 rsi 0x2 rdi 0x882000 rsp 0x3",
            ]
            .map(str::to_owned)
            .to_vec(),
        },
        ran: None,
        log: PathBuf::from("/data/logs/sixstar-run-000001.log"),
        kept_awake: KeptAwake::Nobody,
        breach: None,
    }
}

/// The known fixes are written for larp's official releases: the same crash of a maker's build says
/// larp's words and offers nothing, even where the build has the version a fix names.
#[test]
fn a_fix_is_offered_for_the_official_larp_alone() {
    let folder = tempfile::tempdir().expect("a test folder");
    let folders = Folders {
        config: folder.path().join("config"),
        data: folder.path().join("data"),
    };
    let updates = Updates::start(
        Lists::open(&folders.config),
        &folders.config,
        None,
        false,
        |_| {},
    )
    .expect("the update thread");
    let (sender, _messages) = mpsc::channel();
    let parts = parts_on(folder.path(), folders, updates.into());
    let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
    let outcome = native_crash();
    for (official, cause) in [
        (
            true,
            Some("The Series S profile has no room for native 1080p upscaling."),
        ),
        (false, None),
    ] {
        let run = Run {
            larp: "v1.3.1".to_owned(),
            official,
            proton: "GE-Proton11-17".to_owned(),
            card: None,
            computer: Computer::default(),
            launch: play::with_page_settings(
                crate::engine::preset::Launch::new(
                    Overrides::strict(),
                    None,
                    &Computer::default(),
                    &std::collections::BTreeMap::new(),
                ),
                &worker.more,
            ),
            choice: None,
        };
        worker.after = Some(After {
            stage: Stage::Crashed(Vec::new()),
            failure: None,
            crash: worker.crashed(run, &outcome),
            played: None,
            no_backup: None,
        });
        let shown = worker.crash_shown();
        assert_eq!(
            shown.meaning.as_deref(),
            Some("larp says: Engine breakpoint / assertion (int3)")
        );
        assert_eq!(shown.cause.as_deref(), cause, "official: {official}");
    }
}
