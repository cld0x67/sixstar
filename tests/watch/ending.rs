//! How a run ended, from the log and what the caller knows of the process.

use std::time::{Duration, Instant};

use sixstar::engine::watch::{Crash, Ended, Ending, Known, LAST_LINES, Verdict, Watch};

use crate::larp::{
    Line, all_made, being_made, device_setup_failed, error, exited, info, no_usable_device,
    presenting, stall,
};
use crate::{append, log};

const BY_ITSELF: Ended = Ended::ByItself { code: Some(0) };

/// A run whose log holds `lines`, ended as `ended`, with one ask while it ran.
fn ending(lines: &[Line], ended: Ended) -> Ending {
    let (_folder, log) = log();
    let mut watch = Watch::new(log.clone(), Instant::now());
    watch.poll(Instant::now(), Duration::ZERO);
    for line in lines {
        append(&log, &line.raw);
    }
    watch.end(ended)
}

fn crash(code: Option<i32>, line: Option<&Line>, known: Option<Known>) -> Verdict {
    Verdict::Crashed(Crash {
        code,
        line: line.map(|line| line.plain.clone()),
        known,
    })
}

#[test]
fn a_game_the_person_stopped_was_stopped_whatever_its_code() {
    for lines in [
        vec![presenting()],
        vec![presenting(), exited(-1_073_741_510)],
    ] {
        assert_eq!(ending(&lines, Ended::Stopped).verdict, Verdict::Stopped);
    }
}

#[test]
fn larp_ending_with_zero_and_no_error_ended_by_itself() {
    let lines = [presenting(), all_made(10), exited(0)];
    assert_eq!(ending(&lines, BY_ITSELF).verdict, Verdict::Ended);
    // umu passes no code of a Windows program on: larp's own line counts.
    assert_eq!(
        ending(&lines, Ended::ByItself { code: Some(1) }).verdict,
        Verdict::Ended
    );
}

#[test]
fn each_exit_code_larp_documents_carries_its_meaning() {
    let documented = [
        (-2_005_270_523, Known::DeviceRemoved),
        (-2_005_270_522, Known::DeviceHung),
        (-1_073_741_819, Known::AccessViolation),
        (-1_073_740_791, Known::Abort),
        (78, Known::NoRayTracing),
        (1_313_817_424, Known::MissingInstructions),
        (-2_147_483_645, Known::Breakpoint),
        (-805_306_369, Known::NotResponding),
    ];
    for (code, known) in documented {
        assert_eq!(
            ending(&[presenting(), exited(code)], BY_ITSELF).verdict,
            crash(Some(code), None, Some(known)),
            "{code}"
        );
    }
    assert_eq!(
        ending(&[presenting(), exited(1)], BY_ITSELF).verdict,
        crash(Some(1), None, None)
    );
}

#[test]
fn without_larp_s_line_the_process_s_own_code_counts() {
    let lines = [presenting(), being_made(0)];
    assert_eq!(ending(&lines, BY_ITSELF).verdict, Verdict::Ended);
    assert_eq!(
        ending(&lines, Ended::ByItself { code: Some(3) }).verdict,
        crash(Some(3), None, None)
    );
    assert_eq!(
        ending(&lines, Ended::ByItself { code: None }).verdict,
        crash(None, None, None)
    );
}

#[test]
fn the_last_exit_line_counts() {
    let lines = [exited(0), presenting(), exited(78)];
    assert_eq!(
        ending(&lines, BY_ITSELF).verdict,
        crash(Some(78), None, Some(Known::NoRayTracing))
    );
}

#[test]
fn a_fatal_line_carries_its_meaning_before_the_code_s() {
    let cases = [
        (
            error(
                "larp_gpu::host",
                "host device: unsupported GPU: it reports no DirectX ray tracing (DXR tier 0.0), and \
                 larp needs DXR (tier 1.1 for full lighting)",
            ),
            78,
            Known::NoRayTracing,
        ),
        (
            error(
                "larp_gpu::host",
                "host device: unsupported GPU: it does not support mesh shaders (shader model 6.6), \
                 which translated pipelines require",
            ),
            78,
            Known::UnsupportedCard,
        ),
        (
            error(
                "larp_gpu::host",
                "host device: no D3D12 device; command lists will not run error=E_FAIL",
            ),
            -1_073_740_791,
            Known::NoDevice,
        ),
        (
            error(
                "larp_gpu::copyback",
                "(WaterTarget): no host copy of the texture; stopping",
            ),
            -1_073_740_791,
            Known::NoHostCopy,
        ),
        (
            error(
                "larp_gpu::shader_replace",
                "no replacement shaders: none of these folders exists: Z:\\larp\\bin\\shader-replace",
            ),
            1,
            Known::NoReplacementShaders,
        ),
        (
            error(
                "larp_gpu::shader_replace",
                "no replacement shaders: this folder holds none of them: Z:\\larp\\bin\\shader-replace \
                 (restore bin/shader-replace from the matching FULL zip. LARP_SHADER_REPLACE=0 \
                 starts without them, much slower and without ray traced shadows and reflections)",
            ),
            1,
            Known::EmptyReplacementShaders,
        ),
        (
            error(
                "larp_gpu::host",
                "submitting a list failed; device removed: 0x887A0005 the GPU device instance has \
                 been suspended",
            ),
            -2_005_270_523,
            Known::DeviceRemoved,
        ),
        (
            error(
                "larp_gpu::host",
                "submitting a list failed; device removed: 0x887A0006 the GPU will not respond to \
                 more commands",
            ),
            -2_005_270_523,
            Known::DeviceHung,
        ),
    ];
    for (line, code, known) in cases {
        let lines = [presenting(), info("between"), line, exited(code)];
        assert_eq!(
            ending(&lines, BY_ITSELF).verdict,
            crash(Some(code), Some(&lines[2]), Some(known)),
            "{}",
            lines[2].plain
        );
    }
}

#[test]
fn a_code_78_run_with_either_host_device_line_names_no_device() {
    let old = error(
        "larp_gpu::host",
        "host device: no D3D12 device; command lists will not run",
    );
    for found in [no_usable_device(), device_setup_failed(), old] {
        let plain = found.plain.clone();
        let lines = [presenting(), found, exited(78)];
        let expected = Verdict::Crashed(Crash {
            code: Some(78),
            line: Some(plain.clone()),
            known: Some(Known::NoDevice),
        });
        assert_eq!(ending(&lines, BY_ITSELF).verdict, expected, "{plain}");
    }
    // A 78 with larp's ray-tracing line, or with no line at all, keeps its meaning.
    let ray_tracing = error(
        "larp_gpu::host",
        "host device: unsupported GPU: it reports no DirectX ray tracing (DXR tier 0.0), and larp \
         needs DXR (tier 1.1 for full lighting)",
    );
    let lines = [presenting(), ray_tracing, exited(78)];
    assert_eq!(
        ending(&lines, BY_ITSELF).verdict,
        crash(Some(78), Some(&lines[1]), Some(Known::NoRayTracing))
    );
    let lines = [presenting(), exited(78)];
    assert_eq!(
        ending(&lines, BY_ITSELF).verdict,
        crash(Some(78), None, Some(Known::NoRayTracing))
    );
}

#[test]
fn a_fatal_line_without_a_meaning_takes_the_code_s() {
    let unhandled = Line {
        raw: "larp: unhandled exception 0x80000003 at larp-image-0123456789abcdef.dll+0x3e42541\n"
            .into(),
        plain: "larp: unhandled exception 0x80000003 at larp-image-0123456789abcdef.dll+0x3e42541"
            .into(),
    };
    let lines = [presenting(), unhandled, exited(-2_147_483_645)];
    assert_eq!(
        ending(&lines, BY_ITSELF).verdict,
        crash(
            Some(-2_147_483_645),
            Some(&lines[1]),
            Some(Known::Breakpoint)
        )
    );
}

#[test]
fn a_fatal_line_makes_a_crash_of_a_zero_code() {
    let lines = [
        presenting(),
        Line {
            raw: "wine: Unhandled page fault on read access to 0000000000000000\n".into(),
            plain: "wine: Unhandled page fault on read access to 0000000000000000".into(),
        },
        exited(0),
    ];
    assert_eq!(
        ending(&lines, BY_ITSELF).verdict,
        crash(Some(0), Some(&lines[1]), None)
    );
}

#[test]
fn the_first_fatal_line_is_the_one_named() {
    let lines = [
        error(
            "larp_gpu::host",
            "host device: no D3D12 device; command lists will not run",
        ),
        error(
            "larp_gpu::copyback",
            "(WaterTarget): no host copy of the texture; stopping",
        ),
        exited(-1_073_740_791),
    ];
    assert_eq!(
        ending(&lines, BY_ITSELF).verdict,
        crash(Some(-1_073_740_791), Some(&lines[0]), Some(Known::NoDevice))
    );
}

#[test]
fn a_run_that_stalled_before_its_first_frame_says_so_and_a_later_stall_does_not() {
    let lines = [stall(1), exited(-2_147_483_645)];
    assert_eq!(
        ending(&lines, BY_ITSELF).verdict,
        crash(
            Some(-2_147_483_645),
            Some(&lines[0]),
            Some(Known::NoFirstFrame)
        )
    );
    // Pictures came after all: larp's own script then says nothing.
    let lines = [stall(1), presenting(), exited(0)];
    assert_eq!(ending(&lines, BY_ITSELF).verdict, Verdict::Ended);
    let lines = [presenting(), stall(225), exited(0)];
    assert_eq!(ending(&lines, BY_ITSELF).verdict, Verdict::Ended);
}

#[test]
fn an_ending_keeps_the_last_200_lines_and_the_unfinished_one() {
    let mut lines: Vec<Line> = (1..=250)
        .map(|number| info(&format!("line {number}")))
        .collect();
    lines.push(Line {
        raw: "the last words without an end".into(),
        plain: "the last words without an end".into(),
    });
    let kept = ending(&lines, BY_ITSELF).last_lines;
    let wanted: Vec<String> = lines[51..].iter().map(|line| line.plain.clone()).collect();
    assert_eq!(LAST_LINES, 200);
    assert_eq!(kept, wanted);
}
