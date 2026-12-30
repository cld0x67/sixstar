//! `unsafe` lives in `src/wayland.rs` and `src/windows.rs` alone: the crate's lint is lowered there
//! and nowhere else, and `src/lib.rs` keeps `engine` and `ui` under `forbid`.

use std::fs;
use std::path::{Path, PathBuf};

const MODULES: [&str; 2] = ["src/wayland.rs", "src/windows.rs"];
const LOWERING: [&str; 3] = ["allow", "expect", "warn"];
const KEEPING: [&str; 2] = ["deny", "forbid"];

/// The code of a Rust file: comments go, and so does what strings and characters hold, so that
/// neither a comment nor a string counts as code.
fn code(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(&character) = characters.get(at) {
        let next = characters.get(at + 1).copied();
        match (character, next) {
            ('/', Some('/')) => {
                while characters.get(at).is_some_and(|&c| c != '\n') {
                    at += 1;
                }
            }
            ('/', Some('*')) => {
                let mut depth = 0_usize;
                while let Some(&c) = characters.get(at) {
                    match (c, characters.get(at + 1).copied()) {
                        ('/', Some('*')) => {
                            depth += 1;
                            at += 2;
                        }
                        ('*', Some('/')) => {
                            depth -= 1;
                            at += 2;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => at += 1,
                    }
                }
                out.push(' ');
            }
            ('r', Some('#' | '"')) if !word_before(&characters, at) => {
                let mut hashes = 0;
                let mut look = at + 1;
                while characters.get(look) == Some(&'#') {
                    hashes += 1;
                    look += 1;
                }
                if characters.get(look) != Some(&'"') {
                    out.push(character);
                    at += 1;
                    continue;
                }
                at = look + 1;
                loop {
                    match characters.get(at) {
                        None => break,
                        Some('"') if (1..=hashes).all(|i| characters.get(at + i) == Some(&'#')) => {
                            at += 1 + hashes;
                            break;
                        }
                        Some(_) => at += 1,
                    }
                }
                out.push_str("\"\"");
            }
            ('"', _) => {
                at += 1;
                while let Some(&c) = characters.get(at) {
                    at += if c == '\\' { 2 } else { 1 };
                    if c == '"' {
                        break;
                    }
                }
                out.push_str("\"\"");
            }
            ('\'', Some('\\')) => {
                at += 2;
                while characters.get(at).is_some_and(|&c| c != '\'') {
                    at += 1;
                }
                at += 1;
                out.push_str("' '");
            }
            ('\'', Some(_)) if characters.get(at + 2) == Some(&'\'') => {
                at += 3;
                out.push_str("' '");
            }
            _ => {
                out.push(character);
                at += 1;
            }
        }
    }
    out
}

fn word_before(characters: &[char], at: usize) -> bool {
    at.checked_sub(1)
        .and_then(|before| characters.get(before))
        .is_some_and(|c| c.is_alphanumeric() || *c == '_')
}

/// Each `unsafe` of the code, and each lint attribute that lets `unsafe_code` pass, by line.
fn marks(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut line = 1;
    let mut word = String::new();
    // The name before each open parenthesis, so that `unsafe_code` knows the lint it stands in.
    let mut calls: Vec<String> = Vec::new();
    let mut last = String::new();
    for character in code(text).chars().chain(std::iter::once(' ')) {
        if character.is_alphanumeric() || character == '_' {
            word.push(character);
            continue;
        }
        if !word.is_empty() {
            if word == "unsafe" {
                found.push(format!("line {line}: unsafe"));
            }
            if word == "unsafe_code" {
                let lint = calls.iter().rev().find(|call| {
                    LOWERING.contains(&call.as_str()) || KEEPING.contains(&call.as_str())
                });
                if let Some(lint) = lint.filter(|lint| LOWERING.contains(&lint.as_str())) {
                    found.push(format!("line {line}: {lint} unsafe_code"));
                }
            }
            last = std::mem::take(&mut word);
        }
        match character {
            '(' => calls.push(std::mem::take(&mut last)),
            ')' => {
                calls.pop();
            }
            '\n' => line += 1,
            c if !c.is_whitespace() => last.clear(),
            _ => {}
        }
    }
    found
}

fn rust_files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).expect("read the source folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

fn source(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).expect("read the file")
}

#[test]
fn engine_and_ui_forbid_unsafe_code_and_each_unsafe_module_is_declared_for_its_system() {
    let lib: Vec<String> = code(&source("src/lib.rs"))
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let lib = lib.join(" ");
    for declared in [
        "#[forbid(unsafe_code)] pub mod engine;",
        "#[forbid(unsafe_code)] pub mod ui;",
        // What a string holds goes from the code, the system's name too.
        "#[cfg(target_os = \"\")] mod wayland;",
        "#[cfg(windows)] mod windows;",
    ] {
        assert!(
            lib.contains(declared),
            "{declared} is not in src/lib.rs: {lib}"
        );
    }
}

#[test]
fn no_file_but_the_two_modules_holds_unsafe_or_lowers_its_lint() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    let mut found = Vec::new();
    for file in &files {
        let relative = file.strip_prefix(root).expect("below the crate");
        if MODULES.iter().any(|module| relative == Path::new(module)) {
            continue;
        }
        let text = fs::read_to_string(file).expect("read a source file");
        found.extend(
            marks(&text)
                .into_iter()
                .map(|mark| format!("{}: {mark}", relative.display())),
        );
    }
    assert_eq!(found, Vec::<String>::new());
    for module in MODULES {
        let text: Vec<String> = code(&source(module))
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        assert!(
            text.join(" ").contains("#![expect( unsafe_code,"),
            "{module} does not lower the lint for itself"
        );
    }
}

/// The scan on texts whose answer is known, near misses included.
#[test]
fn the_scan_finds_unsafe_code_and_passes_comments_strings_and_forbid() {
    let clean = [
        "// unsafe { x }\nfn a() {}",
        "/* unsafe fn b() {} /* nested */ still */ fn c() {}",
        "let s = \"unsafe { }\";",
        "let s = r#\"unsafe fn \" quoted\"#;",
        "let c = '{'; fn d<'a>(x: &'a u8) {}",
        "#![forbid(unsafe_code)]",
        "#[deny(unsafe_code)] mod x;",
        "let unsafe_ish = 1;",
    ];
    for text in clean {
        assert_eq!(marks(text), Vec::<String>::new(), "{text}");
    }
    let marked = [
        ("unsafe { f() }", vec!["line 1: unsafe"]),
        ("pub unsafe fn g() {}", vec!["line 1: unsafe"]),
        ("#[unsafe(no_mangle)]", vec!["line 1: unsafe"]),
        ("unsafe impl Send for X {}", vec!["line 1: unsafe"]),
        ("#[allow(unsafe_code)]", vec!["line 1: allow unsafe_code"]),
        (
            "#![cfg_attr(windows, expect(dead_code, unsafe_code))]",
            vec!["line 1: expect unsafe_code"],
        ),
        (
            "// note\n#[warn(unsafe_code)]",
            vec!["line 2: warn unsafe_code"],
        ),
        (
            "#[expect(\n    clippy::x,\n    unsafe_code,\n    reason = \"y\"\n)]",
            vec!["line 3: expect unsafe_code"],
        ),
    ];
    for (text, expected) in marked {
        assert_eq!(marks(text), expected, "{text}");
    }
}
