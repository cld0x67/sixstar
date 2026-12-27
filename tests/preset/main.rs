//! Drives the presets and the known crashes through lists of the tests' own and the built-in one.

mod built_in;
#[cfg(any(target_os = "linux", windows))]
mod detected;
mod fixes;
mod frame_generation;
mod frames;
mod graphics;
mod launching;
mod needs;
mod own;
mod picking;
#[cfg(windows)]
mod windows;

use std::path::PathBuf;
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};
use sixstar::engine::list::{CardMaker, List, Lists, Size};
use sixstar::engine::preset::{Card, Computer};

/// The text of the list the program is built with.
const BUILT_IN: &str = include_str!("../../src/engine/list/built-in.json");
/// Any well-formed key: a list read as the built-in one is not checked against it.
const KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";

/// A folder that holds no kept list, so that the list given counts.
fn nowhere() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        "preset-{}-{}-none",
        process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name)
}

/// The built-in list with these presets and fixes in place of its own.
fn list(presets: Value, fixes: Value) -> List {
    let mut text: Value = serde_json::from_str(BUILT_IN).expect("read the built-in list");
    text["presets"] = presets;
    text["fixes"] = fixes;
    let lists = Lists::open_from(&nowhere(), KEY, &text.to_string()).expect("open the test list");
    let list = lists.current().clone();
    assert_eq!(list.left_out, []);
    list
}

/// A preset with these limits and settings.
fn preset(id: &str, from: u32, to: Option<u32>, settings: Value) -> Value {
    let mut preset = json!({
        "id": id,
        "name": id,
        "line": format!("the line of {id}"),
        "memory_from": from,
        "memory_to": to,
        "ram_from": 16384,
        "cores_from": 6,
    });
    preset["settings"] = settings;
    preset
}

/// A card with this much video memory in MiB.
fn card(name: &str, maker: Option<CardMaker>, mib: Option<u64>) -> Card {
    Card {
        name: name.to_owned(),
        maker,
        video_memory: mib.map(|mib| mib << 20),
    }
}

fn computer(card: Option<Card>, display: Option<(u32, u32)>) -> Computer {
    Computer {
        card,
        ram: Some(32 << 30),
        threads: Some(16),
        display: display.map(|(width, height)| Size { width, height }),
    }
}
