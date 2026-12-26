//! How a game ran, summed up from its own log alone.

use std::fs;
use std::time::{Duration, Instant};

use sixstar::engine::watch::{Ended, Summary, Watch};

use crate::{append, log};

/// larp's frame-rate line of 5 s, written this many seconds after nine.
fn rate(second: u32, fps: &str, draws: u32) -> String {
    format!(
        "2026-12-14T09:00:{second:02}.000000Z  INFO larp_gpu::host: {fps} fps, 16.7 ms/frame \
         (1.0 ms), {draws} draws/frame; dropped per frame: 0\n"
    )
}

fn memory(used: u32) -> String {
    format!(
        "2026-12-14T09:00:05.000000Z  INFO larp_gpu::host: card memory, the system's count: the \
         card's own in use {used} MB of a budget of 20000 MB, 1\n"
    )
}

/// The card memory summary a build writes in place of the host's count, with `card_mb` as the
/// card's own memory in use.
fn card_summary(used: u32) -> String {
    format!(
        "2026-12-14T09:00:05.000000Z  INFO larp_gpu::cardmem: card memory summary \
         pools=Textures 554, FedHeap 174, Streamed 130, Bind 16, Copies 9, Geometry 4, \
         RayTracing 0 idle_lowered=0 host_textures_mb=543 ram_mb=4739 committed_mb=4458 \
         card_mb={used} budget_mb=21075 target_mb=20417\n"
    )
}

/// The summary line `sixstar-run-000008.log` writes in its world, its card's own memory in use
/// 12,460 MB.
const REAL_SUMMARY: &str = r#"2026-12-26T10:14:24.521099Z  INFO larp_gpu::cardmem: card memory summary pools=Textures 3961, Streamed 2678, Copies 1338, RayTracing 1227, Geometry 1128, FedHeap 174, Bind 165 idle_lowered=0 idle_raised=0 idle_max_us=0 host_textures_mb=3950 placed_textures=12 placed_textures_mb=1 evicted_held=0 evicted_held_mb=0 ram_mb=8249 committed_mb=11817 pc_ram_free_mb=37264 pc_commit_free_mb=82373 free_in_layer_heaps_mb=772 placed_card_free_mb=149 placed_fixed_tiles_free_mb=45 placed_geometry_tiles_free_mb=24 pool_free_mb=Some([241, 0, 79, 152, 80]) pool_order="medium,targets,4KiB,large,huge" card_mb=12460 budget_mb=21072 target_mb=20413 budget_samples=900 over_target_samples=0 at_budget_samples=0 min_headroom_mb=8601 window_refused=0 heaps_mb=3168 taken_mb=2614 kept_mb=458 moved=0 moved_mb=0 dropped=0 no_room=0 pool_mb=4603 pool_budget_mb=6236 refused=0 level=0 pipelines=76956 copies_owned_mb=1291 copies_mapped_win_mb=0 copies_slab_live_mb=450 copies_slab_kept_mb=496 rt_slabs=613 rt_leased=596 rt_slab_count=144 rt_own_slabs=66 rt_title_in_slabs=0 rt_positions_held=224 rt_positions_used=188 rt_blocks_held=266 rt_transient=118 rt_live_tables=2 compact_unread=299 title_compacted=8156 prebuilt_compacted=0 compacted_from_mb=0 compacted_to_mb=0 compactions_abandoned=0"#;

/// The summary at the end of a game whose log grows by `pieces`, with a look after each.
fn ran(pieces: &[String]) -> Option<Summary> {
    let (_folder, log) = log();
    let mut watch = Watch::new(log.clone(), Instant::now());
    for piece in pieces {
        append(&log, piece);
        watch.poll(Instant::now(), Duration::ZERO);
    }
    watch.end_measured(Ended::Stopped).1
}

/// 10 s in the world at 60 and 40 frames a second; the line that begins the world counts nothing,
/// and the last line counts without its line end.
#[test]
fn a_game_is_summed_up_from_the_world_on() {
    let last = rate(10, "40.0", 700);
    let pieces = [
        rate(0, "61.0", 500),
        memory(4000),
        rate(5, "60.0", 610),
        memory(3000),
        last.trim_end().to_owned(),
    ];
    let summary = ran(&pieces).expect("a summary");
    assert_eq!(
        (summary.average, summary.lowest, summary.video_memory),
        (50.0, 40.0, Some(4000))
    );
}

/// The title draws a few dozen: a game that ended there, one whose log holds no frame rate and one
/// that ended with its first frame of the world have nothing to say.
#[test]
fn a_game_that_never_ran_in_its_world_has_no_summary() {
    for (what, pieces) in [
        ("no log", vec![]),
        ("no frame rate", vec![memory(4000)]),
        (
            "the title alone",
            vec![rate(0, "60.0", 499), rate(5, "60.0", 60)],
        ),
        ("the first frame alone", vec![rate(0, "60.0", 500)]),
    ] {
        assert_eq!(ran(&pieces), None, "{what}");
    }
}

/// A log cut short, or another one in its place, takes the numbers of what it held before with it.
#[test]
fn a_cut_log_keeps_no_numbers_of_what_it_held_before() {
    let before = [rate(0, "61.0", 600), rate(5, "20.0", 600), memory(9000)].concat();
    let world = [rate(0, "61.0", 600), rate(5, "60.0", 600)].concat();
    for (after, wanted) in [("larp starts\n", None), (world.as_str(), Some(60.0))] {
        let (_folder, log) = log();
        let mut watch = Watch::new(log.clone(), Instant::now());
        append(&log, &before);
        watch.poll(Instant::now(), Duration::ZERO);
        assert!(watch.in_the_world());
        fs::write(&log, after).expect("cut the log short");
        watch.poll(Instant::now(), Duration::ZERO);
        let ran = watch.end_measured(Ended::Stopped).1;
        assert_eq!(ran.as_ref().map(|ran| ran.lowest), wanted, "{after}");
        assert_eq!(ran.and_then(|ran| ran.video_memory), None, "{after}");
    }
}

/// Vodka Continued writes the card memory summary in place of the host's count; its `card_mb`
/// is the card's own memory in use, the figure the host's line names.
#[test]
fn a_card_memory_summary_sets_the_video_memory_from_the_card_s_own_field() {
    // Before the world begins the summary is not the game's use: its card_mb is ignored.
    let before = ran(&[
        rate(0, "61.0", 120),
        card_summary(1_565),
        rate(5, "60.0", 610),
        rate(10, "60.0", 620),
    ])
    .expect("a summary");
    assert_eq!(before.video_memory, None);

    // In the world the most of it is kept, and a free figure or a pool's is never the card's own.
    let pieces = [
        rate(0, "61.0", 610),
        format!("{REAL_SUMMARY}\n"),
        rate(5, "60.0", 620),
        card_summary(12_245),
        "2026-12-14T09:00:05.000000Z  INFO larp_gpu::cardmem: card memory summary \
         pools=Textures 554, FedHeap 174, Streamed 130, Bind 16, Copies 9, Geometry 4, \
         RayTracing 0 pool_card_mb=9999 card_free_mb=8888\n"
            .to_owned(),
        card_summary(9_083),
    ];
    let summary = ran(&pieces).expect("a summary");
    assert_eq!(summary.video_memory, Some(12_460));
}

/// A last card memory summary line cut off inside its `card_mb` digits names no figure: the
/// most of the whole lines before it stands, or none. A whole last line without its line end
/// still counts, because the space after the number in it shows the digits ended.
#[test]
fn a_card_memory_summary_cut_inside_card_mb_gives_no_figure() {
    let world = format!("{}{}", rate(0, "61.0", 610), rate(5, "60.0", 620));
    let (before, _) = REAL_SUMMARY.split_once("card_mb=").expect("card_mb");
    let cut = |tail: &str| format!("{before}card_mb={tail}");
    let whole_line_before = card_summary(1_000);
    let cases = [
        // Cut off inside the digits, with no whole line before: no figure at all.
        (vec![world.clone(), cut("1246")], None),
        // Cut off inside the digits, with a whole line before: its figure stands.
        (
            vec![world.clone(), whole_line_before.clone(), cut("1246")],
            Some(1_000),
        ),
        // Cut off right after the digits: nothing in the line shows the number ended.
        (
            vec![world.clone(), whole_line_before, cut("12460")],
            Some(1_000),
        ),
        // A whole last line without its line end: the space after the number shows it ended.
        (
            vec![world, card_summary(9_083).trim_end().to_owned()],
            Some(9_083),
        ),
    ];
    for (pieces, wanted) in cases {
        let summary = ran(&pieces).expect("a summary");
        assert_eq!(summary.video_memory, wanted, "{pieces:?}");
    }
}
