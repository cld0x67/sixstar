//! Lines as larp writes them into its log, after its source: the text of the `tracing` crate with
//! terminal colours, and the line that the start's batch file adds when larp has ended.

use std::fmt::Write;

/// One log line: the bytes in the file, and the text a person reads.
pub(crate) struct Line {
    pub(crate) raw: String,
    pub(crate) plain: String,
}

const TIME: &str = "2026-12-13T09:00:00.000000Z";

fn line(level: &str, target: &str, message: &str, fields: &[(&str, String)]) -> Line {
    let colour = match level {
        "INFO" => "32",
        "WARN" => "33",
        _ => "31",
    };
    let mut raw = format!(
        "\x1b[2m{TIME}\x1b[0m \x1b[{colour}m{level:>5}\x1b[0m \x1b[2m{target}\x1b[0m\x1b[2m:\x1b[0m {message}"
    );
    let mut plain = format!("{TIME} {level:>5} {target}: {message}");
    for (key, value) in fields {
        write!(raw, " \x1b[3m{key}\x1b[0m\x1b[2m=\x1b[0m{value}").expect("write the log line");
        write!(plain, " {key}={value}").expect("write the log line");
    }
    raw.push('\n');
    Line { raw, plain }
}

/// `crates/larp-gpu/src/pipeline/make.rs`: the pipelines that earlier runs listed are queued.
pub(crate) fn queued(listed: u64, queued: u64) -> Line {
    line(
        "INFO",
        "larp_gpu::pipeline::make",
        "pipelines: those of the title's creations in earlier runs are queued",
        &[
            ("listed", listed.to_string()),
            ("queued", queued.to_string()),
            ("quad_mask_variants", "364".into()),
            ("without_a_stored_shader", "0".into()),
            ("ms", "2133".into()),
        ],
    )
}

/// `crates/larp-gpu/src/host.rs`: every 5 s while frames are presented, with the pipelines that
/// are still queued or being made.
pub(crate) fn being_made(making: u64) -> Line {
    line(
        "INFO",
        "larp_gpu::host",
        &format!(
            "59.8 fps, 16.7 ms/frame (0.1 ms preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms \
             copying back 0.0 MB), 3 draws/frame; dropped per frame: 0 without a host pipeline \
             ({making} being made), 0 indirect executions; the card about 12% busy"
        ),
        &[],
    )
}

/// `crates/larp-gpu/src/pipeline/make.rs`: the queue is empty and the title gets its input.
pub(crate) fn all_made(made: u64) -> Line {
    line(
        "INFO",
        "larp_gpu::pipeline::make",
        "pipelines: every queued one is made, the title gets its input",
        &[
            ("made", made.to_string()),
            ("resident_graphics", "3193".into()),
            ("loaded_with_blob", "5875".into()),
        ],
    )
}

/// `crates/larp-gpu/src/pipeline/make.rs` in v1.4.0: the queue is empty and the warmup is done.
pub(crate) fn warmup_done(made: u64) -> Line {
    line(
        "INFO",
        "larp_gpu::pipeline::make",
        "pipelines: every queued one is made, startup warmup complete",
        &[("made", made.to_string())],
    )
}

/// `crates/larp-gpu/src/pipeline/make.rs` in v1.4.0: the title gets its input while the shaders
/// are still being made.
pub(crate) fn input_during_warmup(waiting: u64) -> Line {
    line(
        "INFO",
        "larp_gpu::pipeline::make",
        "pipelines: the title gets its input during warmup",
        &[("waiting", waiting.to_string())],
    )
}

/// `crates/larp-gpu/src/host.rs` in v1.4.0: no usable D3D12 device was made.
pub(crate) fn no_usable_device() -> Line {
    error(
        "larp_gpu::host",
        "host device: no usable D3D12 device (the host device has no D3D12 enhanced barriers), so \
         larp stops here instead of starting the title with nothing to draw with",
    )
}

/// `crates/larp-gpu/src/host.rs` in v1.4.0: a setup step after the D3D12 device was made failed.
pub(crate) fn device_setup_failed() -> Line {
    error(
        "larp_gpu::host",
        "host device: the D3D12 device was made, but creating the copy fence failed (Not enough \
         memory resources, HRESULT 0x8007000e), so larp stops here",
    )
}

/// `crates/larp-gpu/src/host.rs`: the first picture is on its way to the window.
pub(crate) fn presenting() -> Line {
    line(
        "INFO",
        "larp_gpu::host",
        "swap chain: presenting to a window",
        &[
            ("width", "1920".into()),
            ("height", "1080".into()),
            ("format", "28".into()),
            ("tearing", "false".into()),
        ],
    )
}

/// Another maker's build: `pipeline/make::banner` writes this every 10 s while pipelines are
/// queued or made, with the count made and the count still waiting.
pub(crate) fn maker_progress(made: u64, waiting: u64) -> Line {
    line(
        "INFO",
        "larp_gpu::pipeline::make::banner",
        "pipeline progress: queue and pipeline cache activity",
        &[
            ("made", made.to_string()),
            ("waiting", waiting.to_string()),
            ("elapsed_ms", "10027".into()),
            ("loaded", "0".into()),
            ("verified", "0".into()),
            ("compiled", made.to_string()),
        ],
    )
}

/// `crates/larp-gpu/src/pipeline/make.rs` in v1.4.0: the title's render phases are built and the
/// hold until every queued pipeline is made ends.
pub(crate) fn render_phases_built() -> Line {
    line(
        "INFO",
        "larp_gpu::pipeline::make",
        "pipelines: the title's render phases are built, it was held until every queued pipeline \
         was made",
        &[
            ("queued_at_its_start", "22731".into()),
            ("ms", "104713".into()),
        ],
    )
}

/// `crates/larp-gpu/src/pipeline/make.rs` from v1.4.1: the title's render phases are built and
/// the hold for the queued pipelines ends.
pub(crate) fn render_phases_built_for_queued_pipelines() -> Line {
    line(
        "INFO",
        "larp_gpu::pipeline::make",
        "pipelines: the title's render phases are built, it was held for the queued pipelines",
        &[
            ("queued_at_its_start", "22731".into()),
            ("ms", "104713".into()),
            ("held_for_all", "false".into()),
        ],
    )
}

/// `crates/larp-gpu/src/pipeline/make/let_go.rs` in v1.4.2: the hold ends after its wait runs
/// long, preparation continues in play, and the count still queued stays in the line's fields.
pub(crate) fn let_go(stood_s: u64, still_queued: u64) -> Line {
    line(
        "WARN",
        "larp_gpu::pipeline::make::let_go",
        "pipelines: preparation will continue in play. First uses may hitch. Set \
         LARP_PRELOAD_LET_GO=0 to wait for all",
        &[
            ("stood_s", stood_s.to_string()),
            ("still_queued", still_queued.to_string()),
            ("reason", "\"thirty minutes elapsed\"".into()),
        ],
    )
}

/// `crates/larp-gpu/src/pipeline/make.rs` in v1.4.1: the hold ends after its wait runs long and
/// the world starts now, with those the title asks for first made in play.
pub(crate) fn let_go_v141(stood_s: u64, still_queued: u64) -> Line {
    line(
        "WARN",
        "larp_gpu::pipeline::make",
        "pipelines: the rest would take hours, the world starts now and they are made in play, \
         those it asks for first (LARP_PRELOAD_LET_GO=0 waits for all)",
        &[
            ("queued_at_its_start", "22731".into()),
            ("still_queued", still_queued.to_string()),
            ("new_shaders_queued", "364".into()),
            ("stood_s", stood_s.to_string()),
            ("rest_estimate_min", "120".into()),
        ],
    )
}

/// `crates/larp-gpu/src/stall.rs`: no frame has begun for a while.
pub(crate) fn stall(frame: u64) -> Line {
    line(
        "WARN",
        "larp_gpu::stall",
        &format!(
            "stall: no frame begun for 20 s (frame {frame}); the submitting thread is between \
             submissions (of 0 lists) for 20061.1 ms"
        ),
        &[],
    )
}

pub(crate) fn error(target: &str, message: &str) -> Line {
    line("ERROR", target, message, &[])
}

pub(crate) fn info(message: &str) -> Line {
    line("INFO", "larp_gpu::host", message, &[])
}

/// The start's batch file: `echo [larp exited with code %LARP_RC%] >> <log>` from cmd, which
/// keeps the space before `>>` and ends the line with CR LF.
pub(crate) fn exited(code: i32) -> Line {
    Line {
        raw: format!("[larp exited with code {code}] \r\n"),
        plain: format!("[larp exited with code {code}]"),
    }
}
