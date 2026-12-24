//! Which known crash a game's end matches.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sixstar::engine::list::{CardMaker, List, Overrides, System};
use sixstar::engine::preset::{Card, Computer, Launch, Run, fix};
use sixstar::engine::watch::{Crash, Ending, Verdict};

use crate::{card, list};

pub(crate) fn crashed(code: Option<i32>, lines: &[&str]) -> Ending {
    Ending {
        verdict: Verdict::Crashed(Crash {
            code,
            line: None,
            known: None,
        }),
        last_lines: lines.iter().map(|&line| line.to_owned()).collect(),
    }
}

/// The id of the fix a run gets, started with `set` and nothing else.
pub(crate) fn fixed(
    list: &List,
    ending: &Ending,
    system: System,
    card: Option<&Card>,
    larp: &str,
    set: &[(&str, &str)],
) -> Option<String> {
    let changes: BTreeMap<String, String> = set
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let launch = Launch::new(Overrides::strict(), None, &Computer::default(), &changes);
    assert_eq!(launch.unusable, []);
    let run = Run {
        ending,
        system,
        card,
        larp,
        launch: &launch,
    };
    fix(list, &run).map(|fix| fix.id.clone())
}

fn with_fixes(fixes: Value) -> List {
    list(json!([]), fixes)
}

fn step(id: &str, crash: &Value) -> Value {
    json!({ "id": id, "crash": crash, "cause": "A cause.", "step": "A step." })
}

fn setting(id: &str, crash: &Value, name: &str, value: &str) -> Value {
    json!({
        "id": id,
        "crash": crash,
        "cause": "A cause.",
        "setting": { "name": name, "value": value },
    })
}

#[test]
fn stopped_or_clean_end_gets_no_fix() {
    let list = with_fixes(json!([step("any", &json!({ "log": ["boom"] }))]));
    let lines = vec!["boom".to_owned()];
    let card = card("Card", Some(CardMaker::Amd), Some(8192));
    for verdict in [Verdict::Stopped, Verdict::Ended] {
        let ending = Ending {
            verdict,
            last_lines: lines.clone(),
        };
        assert_eq!(
            fixed(&list, &ending, System::Linux, Some(&card), "v1", &[]),
            None
        );
    }
    let ending = crashed(Some(1), &["boom"]);
    assert_eq!(
        fixed(&list, &ending, System::Linux, Some(&card), "v1", &[]).as_deref(),
        Some("any")
    );
}

#[test]
fn first_matching_fix_counts_and_one_whose_value_is_set_is_passed() {
    let crash = json!({ "exit_codes": [3] });
    let list = with_fixes(json!([
        step("other", &json!({ "exit_codes": [4] })),
        setting("scale", &crash, "LARP_UPSCALER_SCALE", "quality"),
        setting("budget", &crash, "--stream-budget", "2400"),
        step("update", &crash),
    ]));
    let ending = crashed(Some(3), &[]);
    let run = |set: &[(&str, &str)]| fixed(&list, &ending, System::Windows, None, "v1", set);
    assert_eq!(run(&[]).as_deref(), Some("scale"));
    assert_eq!(
        run(&[("LARP_UPSCALER_SCALE", "native")]).as_deref(),
        Some("scale")
    );
    assert_eq!(
        run(&[("LARP_UPSCALER_SCALE", "quality")]).as_deref(),
        Some("budget")
    );
    assert_eq!(
        run(&[
            ("LARP_UPSCALER_SCALE", "quality"),
            ("--stream-budget", "2400")
        ])
        .as_deref(),
        Some("update")
    );
    assert_eq!(
        fixed(
            &list,
            &crashed(Some(5), &[]),
            System::Windows,
            None,
            "v1",
            &[]
        ),
        None
    );
}

/// A fix whose only change is a name the Proton page's switches decide is never offered, because
/// its button would change nothing.
#[test]
fn a_fix_naming_a_switch_decided_setting_is_never_offered() {
    let names = [
        "PROTON_NO_NTSYNC",
        "PROTON_ENABLE_HDR",
        "LARP_HDR",
        "PROTON_FORCE_HDR",
        "PROTON_NO_WM_DECORATION",
        "WAYLANDDRV_RAWINPUT",
    ];
    let crash = json!({ "exit_codes": [3] });
    let ending = crashed(Some(3), &[]);
    for name in names {
        for value in ["0", "1"] {
            let only = with_fixes(json!([setting("switch", &crash, name, value)]));
            assert_eq!(
                fixed(&only, &ending, System::Linux, None, "v1", &[]),
                None,
                "{name}={value}"
            );
            let list = with_fixes(json!([
                setting("switch", &crash, name, value),
                setting("scale", &crash, "LARP_UPSCALER_SCALE", "quality"),
            ]));
            let other = if value == "1" { "0" } else { "1" };
            let sets: [Vec<(&str, &str)>; 3] =
                [Vec::new(), vec![(name, value)], vec![(name, other)]];
            for set in &sets {
                assert_eq!(
                    fixed(&list, &ending, System::Linux, None, "v1", set).as_deref(),
                    Some("scale"),
                    "{name}={value} set={set:?}"
                );
            }
            assert_eq!(
                fixed(
                    &list,
                    &ending,
                    System::Linux,
                    None,
                    "v1",
                    &[("LARP_UPSCALER_SCALE", "quality")],
                ),
                None,
                "{name}={value}"
            );
        }
    }
}

#[test]
fn every_condition_has_to_hold() {
    let list = with_fixes(json!([step(
        "all",
        &json!({
            "exit_codes": [-2_147_483_645, 7],
            "log": ["first piece", "second piece"],
            "log_without": ["spoiler"],
            "system": "linux",
            "maker": "amd",
            "card": "rx 90",
            "memory_most": 16384,
            "larp": ["v1.3.0", "v1.3.1"],
        })
    )]));
    let lines = ["a first piece here", "and the second piece there"];
    let good = card("AMD Radeon RX 9070 XT", Some(CardMaker::Amd), Some(16304));
    let run =
        |code: Option<i32>, lines: &[&str], system: System, card: Option<&Card>, larp: &str| {
            fixed(&list, &crashed(code, lines), system, card, larp, &[])
        };
    assert_eq!(
        run(
            Some(-2_147_483_645),
            &lines,
            System::Linux,
            Some(&good),
            "v1.3.1"
        )
        .as_deref(),
        Some("all")
    );
    assert_eq!(
        run(Some(7), &lines, System::Linux, Some(&good), "v1.3.0").as_deref(),
        Some("all")
    );
    let at_most = card("AMD Radeon RX 9070 XT", Some(CardMaker::Amd), Some(16384));
    assert_eq!(
        run(Some(7), &lines, System::Linux, Some(&at_most), "v1.3.0").as_deref(),
        Some("all")
    );
    let misses = [
        (
            "other code",
            Some(8),
            lines.to_vec(),
            System::Linux,
            Some(good.clone()),
            "v1.3.1",
        ),
        (
            "no code",
            None,
            lines.to_vec(),
            System::Linux,
            Some(good.clone()),
            "v1.3.1",
        ),
        (
            "a piece missing",
            Some(7),
            vec![lines[0]],
            System::Linux,
            Some(good.clone()),
            "v1.3.1",
        ),
        (
            "pieces across lines",
            Some(7),
            vec!["first", "piece second piece"],
            System::Linux,
            Some(good.clone()),
            "v1.3.1",
        ),
        (
            "spoiler",
            Some(7),
            vec![lines[0], lines[1], "a spoiler"],
            System::Linux,
            Some(good.clone()),
            "v1.3.1",
        ),
        (
            "system",
            Some(7),
            lines.to_vec(),
            System::Windows,
            Some(good.clone()),
            "v1.3.1",
        ),
        (
            "maker",
            Some(7),
            lines.to_vec(),
            System::Linux,
            Some(card(
                "AMD Radeon RX 9070 XT",
                Some(CardMaker::Nvidia),
                Some(16304),
            )),
            "v1.3.1",
        ),
        (
            "card",
            Some(7),
            lines.to_vec(),
            System::Linux,
            Some(card(
                "AMD Radeon RX 7900 XTX",
                Some(CardMaker::Amd),
                Some(16304),
            )),
            "v1.3.1",
        ),
        (
            "memory",
            Some(7),
            lines.to_vec(),
            System::Linux,
            Some(card(
                "AMD Radeon RX 9070 XT",
                Some(CardMaker::Amd),
                Some(16385),
            )),
            "v1.3.1",
        ),
        (
            "memory unknown",
            Some(7),
            lines.to_vec(),
            System::Linux,
            Some(card("AMD Radeon RX 9070 XT", Some(CardMaker::Amd), None)),
            "v1.3.1",
        ),
        (
            "no card",
            Some(7),
            lines.to_vec(),
            System::Linux,
            None,
            "v1.3.1",
        ),
        (
            "larp",
            Some(7),
            lines.to_vec(),
            System::Linux,
            Some(good),
            "v1.3.2",
        ),
    ];
    for (what, code, lines, system, card, larp) in misses {
        assert_eq!(
            run(code, &lines, system, card.as_ref(), larp),
            None,
            "{what}"
        );
    }
}

#[test]
fn fix_without_conditions_beside_its_log_holds_anywhere() {
    let list = with_fixes(json!([step("loose", &json!({ "log": ["boom"] }))]));
    let ending = crashed(None, &["it went boom"]);
    for system in [System::Linux, System::Windows, System::MacOs] {
        assert_eq!(
            fixed(&list, &ending, system, None, "anything", &[]).as_deref(),
            Some("loose")
        );
    }
}
