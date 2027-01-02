//! What changed against the list before, and the words the tool prints for the maker.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};

use sixstar::engine::fetch::Sha256;
use sixstar::engine::list::{
    Build, CardMaker, Choice, Component, Crash, Date, Dropped, DroppedKind, Engine, File, Fix,
    Helper, Kind, Larp, Launcher, List, Measurement, Mod, ModFile, Preset, Reason, Recompile,
    Remedy, Soon, Source, System, When,
};

/// The list hosts the built-in list names, in order: GitHub, gtahub, Tangled and GitFlic.
pub(crate) const DEFAULT_HOSTS: [&str; 4] = [GITHUB_HOST, GTAHUB_HOST, TANGLED_HOST, GITFLIC_HOST];

/// The approved GitHub list host.
const GITHUB_HOST: &str = "https://raw.githubusercontent.com/cld0x67/sixstar/list/";
/// The gtahub list host.
const GTAHUB_HOST: &str = "https://git.gtahub.st/cloudy/sixstar/raw/branch/list/";
/// The Tangled list host: the repository's `list` branch, at its root.
const TANGLED_HOST: &str = "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=";
/// The GitFlic list host: the project's `master` branch, at its root.
const GITFLIC_HOST: &str = "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=";

/// The project's repository; the printed git steps use it, never a host base.
const REPOSITORY: &str = "https://github.com/cld0x67/sixstar";
/// The gtahub repository the printed git steps push to.
const GTAHUB_REPOSITORY: &str = "ssh://git@ssh.gtahub.st/cloudy/sixstar.git";

/// The lines the report prints for the new list against the one before.
pub(crate) fn changes(
    before: &List,
    before_next_key: &str,
    after: &List,
    after_next_key: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    out.push(format!("serial: {} -> {}", before.serial, after.serial));
    push(
        &mut out,
        "date",
        &date_text(before.date),
        &date_text(after.date),
    );
    push(
        &mut out,
        "stale_after",
        &date_text(before.stale_after),
        &date_text(after.stale_after),
    );
    push(
        &mut out,
        "next_key",
        &quote(before_next_key),
        &quote(after_next_key),
    );
    if !after.hosts.is_empty() {
        push(
            &mut out,
            "hosts",
            &names(before.hosts.iter()),
            &names(after.hosts.iter()),
        );
    }

    match (&before.launcher, &after.launcher) {
        (None, None) => {}
        (None, Some(new)) => out.push(format!("launcher: added ({})", launcher_summary(new))),
        (Some(old), None) => out.push(format!("launcher: removed ({})", launcher_summary(old))),
        (Some(old), Some(new)) => {
            push(
                &mut out,
                "launcher version",
                &quote(&old.version),
                &quote(&new.version),
            );
            push(
                &mut out,
                "launcher news",
                &quote(&old.news),
                &quote(&new.news),
            );
            let new_files: BTreeMap<&str, &File> = new
                .files
                .iter()
                .map(|entry| (system_name(entry.system), &entry.file))
                .collect();
            for entry in &old.files {
                let system = system_name(entry.system);
                match new_files.get(system) {
                    Some(file) => push(
                        &mut out,
                        &format!("launcher file {system}"),
                        &file_text(&entry.file),
                        &file_text(file),
                    ),
                    None => out.push(format!(
                        "launcher file {system}: removed ({})",
                        file_text(&entry.file)
                    )),
                }
            }
            let old_systems: Vec<&str> = old
                .files
                .iter()
                .map(|entry| system_name(entry.system))
                .collect();
            for entry in &new.files {
                let system = system_name(entry.system);
                if !old_systems.contains(&system) {
                    out.push(format!(
                        "launcher file {system}: added ({})",
                        file_text(&entry.file)
                    ));
                }
            }
        }
    }

    diff_larps(&before.larp, &after.larp, &mut out);
    component_changes("proton", &before.proton, &after.proton, &mut out);
    component_changes("umu", &before.umu, &after.umu, &mut out);
    component_changes("sdl3", &before.sdl3, &after.sdl3, &mut out);
    component_changes(
        "d3dcompiler",
        &before.d3dcompiler,
        &after.d3dcompiler,
        &mut out,
    );
    let version =
        |component: Option<&Component>| component.map_or_else(String::new, |c| quote(&c.version));
    match (before.direct3d.as_ref(), after.direct3d.as_ref()) {
        (Some(old), Some(new)) => component_changes("direct3d", old, new, &mut out),
        (old, new) => push(&mut out, "direct3d version", &version(old), &version(new)),
    }
    diff_presets(&before.presets, &after.presets, &mut out);
    diff_fixes(&before.fixes, &after.fixes, &mut out);
    diff_by_id(
        "build",
        &before.builds,
        &after.builds,
        |build| build.id.as_str(),
        BUILD_FIELDS,
        &mut out,
    );
    diff_by_id(
        "soon",
        &before.soon,
        &after.soon,
        |soon| soon.id.as_str(),
        SOON_FIELDS,
        &mut out,
    );
    diff_by_id(
        "helper",
        &before.helpers,
        &after.helpers,
        |helper| helper.id.as_str(),
        HELPER_FIELDS,
        &mut out,
    );
    diff_by_id(
        "mod",
        &before.mods,
        &after.mods,
        |curated| curated.id.as_str(),
        MOD_FIELDS,
        &mut out,
    );
    diff_by_id(
        "dropped",
        &keyed(&before.dropped, &after.dropped),
        &keyed(&after.dropped, &before.dropped),
        |(key, _)| key.as_str(),
        DROPPED_FIELDS,
        &mut out,
    );
    out
}

/// Each entry of `dropped` with what tells it from the others: several can be about one build.
/// Their reason tells two about the same versions apart, whether this list or the `other` has them.
fn keyed(dropped: &[Dropped], other: &[Dropped]) -> Vec<(String, Dropped)> {
    let key = |entry: &Dropped| {
        let kind = match entry.kind {
            DroppedKind::Build => "build",
            DroppedKind::Mod => "mod",
        };
        if entry.versions.is_empty() {
            format!("{kind} {}", entry.id)
        } else {
            format!("{kind} {} {}", entry.id, names(entry.versions.iter()))
        }
    };
    let is_repeated = |name: &str| {
        let same = |list: &[Dropped]| list.iter().filter(|entry| key(entry) == name).count();
        same(dropped) > 1 || same(other) > 1
    };
    let entries = dropped.iter().map(|entry| match key(entry) {
        name if is_repeated(&name) => (format!("{name} {:?}", entry.reason), entry.clone()),
        name => (name, entry.clone()),
    });
    entries.collect()
}

const DROPPED_FIELDS: &[Field<(String, Dropped)>] = &[
    ("repository", |(_, entry)| {
        entry.repository.clone().unwrap_or_default()
    }),
    ("reason", |(_, entry)| {
        let reason = match entry.reason {
            Reason::Malware => "malware",
            Reason::Broken => "broken",
            Reason::Discontinued => "discontinued",
        };
        reason.to_owned()
    }),
    ("text", |(_, entry)| quote(&entry.text)),
];

/// A field of an entry as the report names it and prints its value.
type Field<T> = (&'static str, fn(&T) -> String);

const BUILD_FIELDS: &[Field<Build>] = &[
    ("name", |build| quote(&build.name)),
    ("line", |build| quote(&build.line)),
    ("repository", |build| build.repository.clone()),
    ("executable", |build| quote(&build.executable)),
    ("engine", |build| match build.engine {
        Engine::Larp => String::new(),
        other @ Engine::Victory => other.name().to_owned(),
    }),
    ("tag_prefix", |build| {
        build.tag_prefix.as_deref().map_or_else(String::new, quote)
    }),
    ("tag_suffix", |build| {
        build.tag_suffix.as_deref().map_or_else(String::new, quote)
    }),
    ("archive_name", |build| {
        build
            .archive_name
            .as_deref()
            .map_or_else(String::new, quote)
    }),
    ("archive_parts", |build| {
        build
            .archive_parts
            .map_or_else(String::new, |n| n.to_string())
    }),
    ("systems", |build| {
        names(build.systems.iter().map(|&system| system_name(system)))
    }),
    ("makers", |build| {
        names(build.makers.iter().map(|&maker| maker_name(maker)))
    }),
    ("not_makers", |build| {
        names(build.not_makers.iter().map(|&maker| maker_name(maker)))
    }),
    ("unread", |build| {
        if build.rules.unread.is_empty() {
            String::new()
        } else {
            names(build.rules.unread.iter())
        }
    }),
    ("swaps", |build| swaps_text(&build.rules.swaps)),
    ("direct3d", |b| b.direct3d.clone().unwrap_or_default()),
];

/// A build's swaps, each row's values as `from -> to`, where `default` stands for the build's own
/// default.
fn swaps_text(swaps: &BTreeMap<String, BTreeMap<String, Option<String>>>) -> String {
    let rows: Vec<String> = swaps
        .iter()
        .map(|(name, values)| {
            let pairs: Vec<String> = values
                .iter()
                .map(|(from, to)| {
                    let to = to.as_deref().map_or_else(|| "default".to_owned(), quote);
                    format!("{from} -> {to}")
                })
                .collect();
            format!("{name} {{{}}}", pairs.join(", "))
        })
        .collect();
    rows.join("; ")
}

const SOON_FIELDS: &[Field<Soon>] = &[
    ("name", |soon| quote(&soon.name)),
    ("line", |soon| {
        soon.line.as_deref().map_or_else(String::new, quote)
    }),
];

const HELPER_FIELDS: &[Field<Helper>] = &[
    ("name", |helper| quote(&helper.name)),
    ("licence", |helper| quote(&helper.licence)),
    ("credits", |helper| quote(&helper.credits)),
    ("files", |helper| mod_files_text(&helper.files)),
];

const MOD_FIELDS: &[Field<Mod>] = &[
    ("name", |curated| quote(&curated.name)),
    ("line", |curated| quote(&curated.line)),
    ("licence", |curated| quote(&curated.licence)),
    ("credits", |curated| quote(&curated.credits)),
    ("group", |curated| {
        curated.group.as_deref().map_or_else(String::new, quote)
    }),
    ("maker", |curated| {
        curated.maker.as_deref().map_or_else(String::new, quote)
    }),
    ("tested", |curated| {
        if curated.tested { "yes" } else { "" }.to_owned()
    }),
    ("needs", |curated| {
        if curated.needs.is_empty() {
            String::new()
        } else {
            names(curated.needs.iter())
        }
    }),
    ("files", |curated| mod_files_text(&curated.files)),
];

fn mod_files_text(files: &[ModFile]) -> String {
    let listed = files.iter().map(|entry| {
        let installed = entry.installed.iter().map(|path| quote(path));
        let text = format!("{} installed {}", file_text(&entry.file), names(installed));
        match &entry.within {
            Some(within) => format!("{text} within {}", quote(within)),
            None => text,
        }
    });
    format!("[{}]", listed.collect::<Vec<_>>().join("; "))
}

fn names<S: AsRef<str>>(names: impl Iterator<Item = S>) -> String {
    let names: Vec<String> = names.map(|name| name.as_ref().to_owned()).collect();
    format!("[{}]", names.join(", "))
}

/// The entries of a sort that were added, removed or changed by id, then a new order of the same
/// ids.
fn diff_by_id<T>(
    sort: &str,
    before: &[T],
    after: &[T],
    id: fn(&T) -> &str,
    fields: &[Field<T>],
    out: &mut Vec<String>,
) {
    let summary = |entry: &T| {
        let parts = fields.iter().filter_map(|(name, value)| {
            let text = value(entry);
            (!text.is_empty()).then(|| format!("{name} {text}"))
        });
        parts.collect::<Vec<_>>().join(", ")
    };
    let old_ids: Vec<&str> = before.iter().map(id).collect();
    let new_ids: Vec<&str> = after.iter().map(id).collect();
    for old in before {
        let name = id(old);
        match after.iter().find(|new| id(new) == name) {
            None => out.push(format!("{sort} {name}: removed ({})", summary(old))),
            Some(new) => {
                for (field, value) in fields {
                    push(
                        out,
                        &format!("{sort} {name} {field}"),
                        &value(old),
                        &value(new),
                    );
                }
            }
        }
    }
    for new in after {
        if !old_ids.contains(&id(new)) {
            out.push(format!("{sort} {}: added ({})", id(new), summary(new)));
        }
    }
    let mut old_sorted = old_ids.clone();
    old_sorted.sort_unstable();
    let mut new_sorted = new_ids.clone();
    new_sorted.sort_unstable();
    if old_sorted == new_sorted && old_ids != new_ids {
        out.push(format!(
            "{sort} order: [{}] -> [{}]",
            old_ids.join(", "),
            new_ids.join(", ")
        ));
    }
}

fn push(out: &mut Vec<String>, label: &str, old: &str, new: &str) {
    if old != new {
        out.push(format!("{label}: {old} -> {new}"));
    }
}

fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn date_text(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

fn system_name(system: System) -> &'static str {
    match system {
        System::Linux => "linux",
        System::Windows => "windows",
        System::MacOs => "macos",
    }
}

fn maker_name(maker: CardMaker) -> &'static str {
    match maker {
        CardMaker::Amd => "amd",
        CardMaker::Nvidia => "nvidia",
        CardMaker::Intel => "intel",
        CardMaker::Apple => "apple",
    }
}

fn recompile_name(recompile: Recompile) -> &'static str {
    match recompile {
        Recompile::None => "none",
        Recompile::Partial => "partial",
        Recompile::Full => "full",
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Plain => "plain",
        Kind::Zip => "zip",
        Kind::Tar => "tar",
        Kind::TarGz => "tar.gz",
        Kind::TarXz => "tar.xz",
        Kind::TarZst => "tar.zst",
    }
}

fn source_name(source: Source) -> &'static str {
    match source {
        Source::Larp => "larp",
        Source::Measured => "measured",
    }
}

fn file_text(file: &File) -> String {
    format!(
        "size {} sha256 {} kind {} addresses [{}]",
        file.size,
        Sha256::from(file.sha256),
        kind_name(file.kind),
        file.addresses.join(", ")
    )
}

fn when_text(when: &When) -> String {
    let mut parts = Vec::new();
    if let Some(maker) = when.maker {
        parts.push(format!("maker={}", maker_name(maker)));
    }
    if !when.families.is_empty() {
        parts.push(format!("families=[{}]", when.families.join(", ")));
    }
    if let Some(memory) = when.memory_from {
        parts.push(format!("memory_from={memory}"));
    }
    if let Some(size) = when.display_from {
        parts.push(format!("display_from={}x{}", size.width, size.height));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" when {}", parts.join(", "))
    }
}

fn settings_text(choices: &[Choice]) -> String {
    if choices.is_empty() {
        return "(none)".to_owned();
    }
    choices
        .iter()
        .map(|choice| {
            format!(
                "{}={} ({}{})",
                choice.setting.name(),
                choice.setting.value(),
                source_name(choice.source),
                when_text(&choice.when)
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn measured_text(measured: &[Measurement]) -> String {
    if measured.is_empty() {
        return "(none)".to_owned();
    }
    measured
        .iter()
        .map(|run| {
            format!(
                "frames={} lowest={} video_memory={} ram={} processor_load={} machine={} card={} run={}",
                run.frames,
                run.lowest,
                run.video_memory,
                run.ram,
                run.processor_load,
                quote(&run.machine),
                quote(&run.card),
                quote(&run.run)
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn crash_text(crash: &Crash) -> String {
    let mut parts = Vec::new();
    if !crash.exit_codes.is_empty() {
        let codes: Vec<String> = crash.exit_codes.iter().map(ToString::to_string).collect();
        parts.push(format!("exit_codes=[{}]", codes.join(", ")));
    }
    if !crash.log.is_empty() {
        let lines: Vec<String> = crash.log.iter().map(|line| quote(line)).collect();
        parts.push(format!("log=[{}]", lines.join(", ")));
    }
    if !crash.log_without.is_empty() {
        let lines: Vec<String> = crash.log_without.iter().map(|line| quote(line)).collect();
        parts.push(format!("log_without=[{}]", lines.join(", ")));
    }
    if let Some(system) = crash.system {
        parts.push(format!("system={}", system_name(system)));
    }
    if let Some(maker) = crash.maker {
        parts.push(format!("maker={}", maker_name(maker)));
    }
    if let Some(card) = &crash.card {
        parts.push(format!("card={}", quote(card)));
    }
    if let Some(memory) = crash.memory_most {
        parts.push(format!("memory_most={memory}"));
    }
    if !crash.larp.is_empty() {
        parts.push(format!("larp=[{}]", crash.larp.join(", ")));
    }
    if parts.is_empty() {
        "(any crash)".to_owned()
    } else {
        parts.join(", ")
    }
}

fn remedy_text(fix: &Fix) -> String {
    match &fix.remedy {
        Remedy::Setting(setting) => format!("setting {}={}", setting.name(), setting.value()),
        Remedy::Step(step) => format!("step {}", quote(step)),
    }
}

fn launcher_summary(launcher: &Launcher) -> String {
    let files = if launcher.files.is_empty() {
        "(none)".to_owned()
    } else {
        launcher
            .files
            .iter()
            .map(|entry| format!("{} {}", system_name(entry.system), file_text(&entry.file)))
            .collect::<Vec<_>>()
            .join("; ")
    };
    format!(
        "version {}, news {}, files: {files}",
        quote(&launcher.version),
        quote(&launcher.news)
    )
}

fn larp_summary(larp: &Larp) -> String {
    format!(
        "version {}, {}, shaders_compile_again {}, test_build {}",
        quote(&larp.version),
        file_text(&larp.file),
        recompile_name(larp.shaders_compile_again),
        larp.test_build
    )
}

fn preset_summary(preset: &Preset) -> String {
    format!(
        "name {}, line {}, memory_from {}, memory_to {}, ram_from {}, cores_from {}, settings: {}, measured: {}",
        quote(&preset.name),
        quote(&preset.line),
        preset.memory_from,
        memory_to_text(preset.memory_to),
        preset.ram_from,
        preset.cores_from,
        settings_text(&preset.settings),
        measured_text(&preset.measured)
    )
}

fn fix_summary(fix: &Fix) -> String {
    format!(
        "crash: {}, cause: {}, remedy: {}",
        crash_text(&fix.crash),
        quote(&fix.cause),
        remedy_text(fix)
    )
}

fn diff_larps(before: &[Larp], after: &[Larp], out: &mut Vec<String>) {
    let key = |larp: &Larp| format!("{}/{}", system_name(larp.system), maker_name(larp.maker));
    let new: BTreeMap<String, &Larp> = after.iter().map(|larp| (key(larp), larp)).collect();
    let old_keys: Vec<String> = before.iter().map(key).collect();
    for larp in before {
        let name = key(larp);
        match new.get(&name) {
            None => out.push(format!("larp {name}: removed ({})", larp_summary(larp))),
            Some(next) => {
                push(
                    out,
                    &format!("larp {name} version"),
                    &quote(&larp.version),
                    &quote(&next.version),
                );
                push(
                    out,
                    &format!("larp {name} size"),
                    &larp.file.size.to_string(),
                    &next.file.size.to_string(),
                );
                push(
                    out,
                    &format!("larp {name} sha256"),
                    &Sha256::from(larp.file.sha256).to_string(),
                    &Sha256::from(next.file.sha256).to_string(),
                );
                push(
                    out,
                    &format!("larp {name} kind"),
                    kind_name(larp.file.kind),
                    kind_name(next.file.kind),
                );
                push(
                    out,
                    &format!("larp {name} addresses"),
                    &format!("[{}]", larp.file.addresses.join(", ")),
                    &format!("[{}]", next.file.addresses.join(", ")),
                );
                push(
                    out,
                    &format!("larp {name} shaders_compile_again"),
                    recompile_name(larp.shaders_compile_again),
                    recompile_name(next.shaders_compile_again),
                );
                push(
                    out,
                    &format!("larp {name} test_build"),
                    &larp.test_build.to_string(),
                    &next.test_build.to_string(),
                );
            }
        }
    }
    for larp in after {
        let name = key(larp);
        if !old_keys.contains(&name) {
            out.push(format!("larp {name}: added ({})", larp_summary(larp)));
        }
    }
}

fn component_changes(part: &str, before: &Component, after: &Component, out: &mut Vec<String>) {
    push(
        out,
        &format!("{part} version"),
        &quote(&before.version),
        &quote(&after.version),
    );
    if before.files == after.files {
        return;
    }
    let count = before.files.len().max(after.files.len());
    for index in 0..count {
        match (before.files.get(index), after.files.get(index)) {
            (Some(old), Some(new)) => push(
                out,
                &format!("{part} file {}", index + 1),
                &file_text(old),
                &file_text(new),
            ),
            (None, Some(new)) => out.push(format!(
                "{part} file {}: added ({})",
                index + 1,
                file_text(new)
            )),
            (Some(old), None) => out.push(format!(
                "{part} file {}: removed ({})",
                index + 1,
                file_text(old)
            )),
            (None, None) => {}
        }
    }
}

fn diff_presets(before: &[Preset], after: &[Preset], out: &mut Vec<String>) {
    let new: BTreeMap<&str, &Preset> = after
        .iter()
        .map(|preset| (preset.id.as_str(), preset))
        .collect();
    let old_ids: Vec<&str> = before.iter().map(|preset| preset.id.as_str()).collect();
    let new_ids: Vec<&str> = after.iter().map(|preset| preset.id.as_str()).collect();
    for preset in before {
        match new.get(preset.id.as_str()) {
            None => out.push(format!(
                "preset {}: removed ({})",
                preset.id,
                preset_summary(preset)
            )),
            Some(next) => {
                let id = &preset.id;
                push(
                    out,
                    &format!("preset {id} name"),
                    &quote(&preset.name),
                    &quote(&next.name),
                );
                push(
                    out,
                    &format!("preset {id} line"),
                    &quote(&preset.line),
                    &quote(&next.line),
                );
                push(
                    out,
                    &format!("preset {id} memory_from"),
                    &preset.memory_from.to_string(),
                    &next.memory_from.to_string(),
                );
                push(
                    out,
                    &format!("preset {id} memory_to"),
                    &memory_to_text(preset.memory_to),
                    &memory_to_text(next.memory_to),
                );
                push(
                    out,
                    &format!("preset {id} ram_from"),
                    &preset.ram_from.to_string(),
                    &next.ram_from.to_string(),
                );
                push(
                    out,
                    &format!("preset {id} cores_from"),
                    &preset.cores_from.to_string(),
                    &next.cores_from.to_string(),
                );
                push(
                    out,
                    &format!("preset {id} settings"),
                    &settings_text(&preset.settings),
                    &settings_text(&next.settings),
                );
                push(
                    out,
                    &format!("preset {id} measured"),
                    &measured_text(&preset.measured),
                    &measured_text(&next.measured),
                );
            }
        }
    }
    for preset in after {
        if !old_ids.contains(&preset.id.as_str()) {
            out.push(format!(
                "preset {}: added ({})",
                preset.id,
                preset_summary(preset)
            ));
        }
    }
    let mut old_sorted = old_ids.clone();
    old_sorted.sort_unstable();
    let mut new_sorted = new_ids.clone();
    new_sorted.sort_unstable();
    if old_sorted == new_sorted && old_ids != new_ids {
        out.push(format!(
            "preset order: [{}] -> [{}]",
            old_ids.join(", "),
            new_ids.join(", ")
        ));
    }
}

fn memory_to_text(memory: Option<u32>) -> String {
    memory.map_or_else(|| "(none)".to_owned(), |memory| memory.to_string())
}

fn diff_fixes(before: &[Fix], after: &[Fix], out: &mut Vec<String>) {
    let new: BTreeMap<&str, &Fix> = after.iter().map(|fix| (fix.id.as_str(), fix)).collect();
    let old_ids: Vec<&str> = before.iter().map(|fix| fix.id.as_str()).collect();
    let new_ids: Vec<&str> = after.iter().map(|fix| fix.id.as_str()).collect();
    for fix in before {
        match new.get(fix.id.as_str()) {
            None => out.push(format!("fix {}: removed ({})", fix.id, fix_summary(fix))),
            Some(next) => {
                let id = &fix.id;
                push(
                    out,
                    &format!("fix {id} crash"),
                    &crash_text(&fix.crash),
                    &crash_text(&next.crash),
                );
                push(
                    out,
                    &format!("fix {id} cause"),
                    &quote(&fix.cause),
                    &quote(&next.cause),
                );
                push(
                    out,
                    &format!("fix {id} remedy"),
                    &remedy_text(fix),
                    &remedy_text(next),
                );
            }
        }
    }
    for fix in after {
        if !old_ids.contains(&fix.id.as_str()) {
            out.push(format!("fix {}: added ({})", fix.id, fix_summary(fix)));
        }
    }
    let mut old_sorted = old_ids.clone();
    old_sorted.sort_unstable();
    let mut new_sorted = new_ids.clone();
    new_sorted.sort_unstable();
    if old_sorted == new_sorted && old_ids != new_ids {
        out.push(format!(
            "fix order: [{}] -> [{}]",
            old_ids.join(", "),
            new_ids.join(", ")
        ));
    }
}

/// Where one list address reads `sixstar.json` and its signature, as a line of the report.
fn placement(host: &str) -> String {
    match host {
        GITHUB_HOST => format!("GitHub: branch list of {REPOSITORY}, at its root"),
        GTAHUB_HOST => format!("gtahub: branch list of {GTAHUB_REPOSITORY}, at its root"),
        TANGLED_HOST => {
            "Tangled: branch list of the repository did:plc:5xv2vone2lb35c4z3i5goi36, at its root"
                .to_owned()
        }
        GITFLIC_HOST => {
            "GitFlic: branch master of the project uwuclxdy/sixstar-list, at its root (branch names are ignored)"
                .to_owned()
        }
        other => format!("{other}: at the root of its base"),
    }
}

/// The whole report: the change list, what was written, how to put it on the hosts, and the
/// minisign command(s) last.
pub(crate) fn render(
    before_label: &str,
    changed: &[String],
    hosts: &[String],
    list_path: &Path,
    handover: Option<&Path>,
    serial: u64,
    key: &Path,
) -> String {
    let mut out = String::new();
    put(&mut out, format_args!("Changes against {before_label}:\n"));
    for line in changed {
        out.push_str("  ");
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("Wrote:\n");
    put(&mut out, format_args!("  {}\n", list_path.display()));
    if let Some(path) = handover {
        put(&mut out, format_args!("  {}\n", path.display()));
    }
    out.push('\n');
    out.push_str("Put the files on every host the list names (nothing was pushed):\n");
    out.push_str("  The launcher reads them at these list addresses:\n");
    for host in hosts {
        put(&mut out, format_args!("    {host}\n"));
    }
    out.push_str("  Put sixstar.json and sixstar.json.minisig where each address reads them:\n");
    for host in hosts {
        put(&mut out, format_args!("    {}\n", placement(host)));
    }
    let mut files = Vec::from(file_names(list_path));
    let mut to_sign = vec![list_path.to_owned()];
    if let Some(path) = handover {
        files.extend(file_names(path));
        to_sign.push(path.to_owned());
    }
    put(
        &mut out,
        format_args!(
            "  Files for the list branch, at its root: {}\n",
            files.join(", ")
        ),
    );
    out.push_str("  Keep every earlier sixstar-key-*.json and its .minisig on the branch too.\n");
    out.push_str("  1. Run the minisign command(s) at the end; each writes its .minisig file beside the list.\n");
    put(
        &mut out,
        format_args!(
            "  2. In a checkout of the sixstar repository with a clean working tree, from its top folder, move the files above aside, start branch list-{serial} from the list branch (or new when there is none), put them at its root, and commit:\n"
        ),
    );
    let staging = format!(".sixstar-list-{serial}");
    let mut moved = vec![list_path.to_owned(), with_minisig(list_path)];
    if let Some(path) = handover {
        moved.push(path.to_owned());
        moved.push(with_minisig(path));
    }
    let sources: Vec<String> = moved.iter().map(|path| shell_word(path)).collect();
    put(
        &mut out,
        format_args!(
            "     mkdir -p {staging} && mv {} {staging}/\n",
            sources.join(" ")
        ),
    );
    put(&mut out, format_args!("     git fetch {REPOSITORY} list\n"));
    put(
        &mut out,
        format_args!(
            "     if git rev-parse --verify -q FETCH_HEAD >/dev/null; then git switch -C list-{serial} FETCH_HEAD; else git switch --orphan list-{serial}; fi && mv {staging}/* . && rmdir {staging} && git add {} && git commit -m \"chore(list): publish serial {serial}\"\n",
            files.join(" ")
        ),
    );
    out.push_str("  3. Push the branch to each host the list names:\n");
    if hosts.iter().any(|host| host == GITHUB_HOST) {
        put(
            &mut out,
            format_args!("     git push {REPOSITORY} list-{serial}:list\n"),
        );
    }
    if hosts.iter().any(|host| host == GTAHUB_HOST) {
        put(
            &mut out,
            format_args!("     git push {GTAHUB_REPOSITORY} list-{serial}:list\n"),
        );
    }
    if hosts.iter().any(|host| host == TANGLED_HOST) {
        put(
            &mut out,
            format_args!(
                "  For Tangled, push branch list-{serial} to branch list of the repository did:plc:5xv2vone2lb35c4z3i5goi36 with your own remote.\n"
            ),
        );
    }
    if hosts.iter().any(|host| host == GITFLIC_HOST) {
        put(
            &mut out,
            format_args!(
                "  For GitFlic, push branch list-{serial} to branch master of the project uwuclxdy/sixstar-list with your own remote.\n"
            ),
        );
    }
    if hosts
        .iter()
        .any(|host| !DEFAULT_HOSTS.contains(&host.as_str()))
    {
        put(
            &mut out,
            format_args!(
                "  For any other host, push branch list-{serial} to the branch its base reads, with your own remote.\n"
            ),
        );
    }
    out.push('\n');
    out.push_str("Run to sign (sixstar-list never touches a key):\n");
    for file in &to_sign {
        out.push_str("  ");
        out.push_str(&minisign_command(key, file));
        out.push('\n');
    }
    out
}

fn put(out: &mut String, text: fmt::Arguments<'_>) {
    out.write_fmt(text).expect("a string takes every text");
}

fn file_names(list: &Path) -> [String; 2] {
    let name = list
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    [name.clone(), format!("{name}.minisig")]
}

fn with_minisig(list: &Path) -> PathBuf {
    let name = list
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    list.with_file_name(format!("{name}.minisig"))
}

fn minisign_command(key: &Path, list: &Path) -> String {
    format!(
        "minisign -S -s {} -m {} -x {}",
        shell_word(key),
        shell_word(list),
        shell_word(&with_minisig(list))
    )
}

fn shell_word(path: &Path) -> String {
    let text = path.display().to_string();
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || "-._/:+".contains(letter));
    if plain {
        text
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}
