//! A failed step of the CI's Windows leg fails the whole run: no `continue-on-error` lets it
//! through. Only the macOS leg may fail without failing the run, until its tests have run on a Mac.
//! And the package steps read Ubuntu's archive alone, ignoring any source the runner image adds.

use std::fs;
use std::path::Path;

/// What `continue-on-error` may say: never, or for the macOS leg alone.
const ALLOWED: [&str; 2] = ["false", "${{ matrix.os == 'macos-latest' }}"];

/// The source list the workflow writes for apt, naming Ubuntu's archive alone.
const UBUNTU_LIST: &str = "$RUNNER_TEMP/ubuntu.list";

/// Ubuntu's own archive hosts; a source list naming any other host is refused.
const ARCHIVE_HOSTS: [&str; 2] = ["archive.ubuntu.com", "security.ubuntu.com"];

fn workflow() -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows/ci.yml"))
        .expect("read the workflow")
}

/// The lines of the job `name`, from its key to the next job's key.
fn job<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let key = format!("  {name}:");
    let is_job_key = |line: &str| {
        line.strip_prefix("  ").is_some_and(|rest| {
            !rest.starts_with(' ') && !rest.starts_with('#') && rest.trim_end().ends_with(':')
        })
    };
    let mut lines = text.lines().skip_while(|line| *line != key);
    let Some(first) = lines.next() else {
        return Vec::new();
    };
    std::iter::once(first)
        .chain(lines.take_while(|line| !is_job_key(line)))
        .collect()
}

#[test]
fn no_job_or_step_lets_a_windows_leg_fail_without_failing_the_run() {
    let text = workflow();
    let lets_through: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("continue-on-error:"))
        .map(str::trim)
        .filter(|value| !ALLOWED.contains(value))
        .collect();
    assert_eq!(lets_through, Vec::<&str>::new());
    let check = job(&text, "check");
    let legs = check
        .iter()
        .find_map(|line| line.trim().strip_prefix("os: "))
        .expect("the check job's legs");
    assert!(legs.contains("windows-latest"), "{legs}");
}

#[test]
fn the_comment_over_the_checks_continue_on_error_names_macos_alone() {
    let text = workflow();
    let check = job(&text, "check");
    let Some(at) = check
        .iter()
        .position(|line| line.trim().starts_with("continue-on-error:"))
    else {
        return;
    };
    let comment: Vec<&str> = check[..at]
        .iter()
        .rev()
        .take_while(|line| line.trim().starts_with('#'))
        .map(|line| line.trim())
        .collect();
    let comment = comment.join(" ");
    assert!(
        comment.contains("macOS") && !comment.to_lowercase().contains("windows"),
        "{comment}"
    );
}

/// The job finder on a workflow of the test's own.
#[test]
fn a_job_ends_at_the_next_jobs_key() {
    let text = "jobs:\n  fmt:\n    runs-on: x\n  check:\n    # a comment\n    steps:\n      - run: y\n  deny:\n    runs-on: z\n";
    assert_eq!(
        job(text, "check"),
        [
            "  check:",
            "    # a comment",
            "    steps:",
            "      - run: y"
        ]
    );
    assert_eq!(job(text, "deny"), ["  deny:", "    runs-on: z"]);
    assert_eq!(job(text, "audit"), Vec::<&str>::new());
}

/// The steps of the check job, each its raw lines.
fn steps<'a>(job: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut steps: Vec<Vec<&'a str>> = Vec::new();
    for &line in job {
        if line.starts_with("      - ") {
            steps.push(vec![line]);
        } else if let Some(step) = steps.last_mut() {
            step.push(line);
        }
    }
    steps
}

/// A step key's value, such as `if:`.
fn step_value<'a>(step: &[&'a str], key: &str) -> Option<&'a str> {
    step.iter().copied().find_map(|line| {
        line.trim()
            .strip_prefix(key)
            .and_then(|rest| rest.strip_prefix(':'))
            .map(str::trim)
    })
}

/// The script of a step's `run:` key; a block's lines are trimmed and kept one per line.
fn run_script(step: &[&str]) -> String {
    let Some(at) = step.iter().position(|line| {
        let trimmed = line.trim_start();
        let trimmed = trimmed.strip_prefix("- ").unwrap_or(trimmed);
        trimmed.starts_with("run:")
    }) else {
        return String::new();
    };
    let line = step[at];
    let trimmed = line.trim_start();
    let trimmed = trimmed.strip_prefix("- ").unwrap_or(trimmed);
    let rest = trimmed.strip_prefix("run:").unwrap_or("").trim();
    if !rest.starts_with('|') && !rest.starts_with('>') {
        return rest.to_owned();
    }
    let indent = line.len() - line.trim_start().len();
    let mut script = String::new();
    for body in &step[at + 1..] {
        let trimmed = body.trim();
        if !trimmed.is_empty() && body.len() - body.trim_start().len() <= indent {
            break;
        }
        if !trimmed.is_empty() {
            script.push_str(trimmed);
            script.push('\n');
        }
    }
    script
}

/// The script's lines with `\` continuations joined and comment lines left out.
fn logical_lines(script: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut continuing = false;
    for raw in script.lines() {
        let trimmed = raw.trim();
        if !continuing && (trimmed.is_empty() || trimmed.starts_with('#')) {
            continue;
        }
        let continues = trimmed.ends_with('\\');
        let body = trimmed.strip_suffix('\\').unwrap_or(trimmed).trim_end();
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(body);
        continuing = continues;
        if !continues {
            lines.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// One command piece of a script and the operator after it.
type Piece = (String, Option<&'static str>);

/// The command pieces of a script, grouped by logical line and split at `&&`, `||`, `|`, `&` and
/// `;` outside quotes.
fn command_lines(script: &str) -> Vec<Vec<Piece>> {
    let mut lines = Vec::new();
    for line in logical_lines(script) {
        let chars: Vec<char> = line.chars().collect();
        let mut pieces: Vec<String> = Vec::new();
        let mut operators: Vec<&'static str> = Vec::new();
        let mut current = String::new();
        let mut quote: Option<char> = None;
        let mut at = 0;
        while at < chars.len() {
            let c = chars[at];
            if let Some(open) = quote {
                current.push(c);
                if c == '\\' && open == '"' && at + 1 < chars.len() {
                    at += 1;
                    current.push(chars[at]);
                } else if c == open {
                    quote = None;
                }
            } else if c == '\'' || c == '"' {
                quote = Some(c);
                current.push(c);
            } else if (c == '&' || c == '|') && chars.get(at + 1) == Some(&c) {
                pieces.push(std::mem::take(&mut current));
                operators.push(if c == '&' { "&&" } else { "||" });
                at += 1;
            } else if c == '&'
                && chars
                    .get(at.wrapping_sub(1))
                    .is_none_or(|prev| *prev != '<' && *prev != '>')
                && chars.get(at + 1).is_none_or(|next| *next != '>')
            {
                pieces.push(std::mem::take(&mut current));
                operators.push("&");
            } else if c == '|' {
                pieces.push(std::mem::take(&mut current));
                operators.push("|");
            } else if c == ';' {
                pieces.push(std::mem::take(&mut current));
                operators.push(";");
            } else {
                current.push(c);
            }
            at += 1;
        }
        pieces.push(current);
        let mut kept = Vec::new();
        for (position, piece) in pieces.into_iter().enumerate() {
            let text = piece.trim().to_owned();
            if !text.is_empty() {
                kept.push((text, operators.get(position).copied()));
            }
        }
        lines.push(kept);
    }
    lines
}

/// The command pieces of a script, without their operators.
fn commands(script: &str) -> Vec<String> {
    command_lines(script)
        .into_iter()
        .flatten()
        .map(|(text, _)| text)
        .collect()
}

fn unquoted(word: &str) -> &str {
    word.trim_matches(['\'', '"'])
}

/// Whether the command after `||` still ends the step with a failure.
fn fails_step(command: &str) -> bool {
    let mut words = command.split_whitespace();
    match words.next().map(unquoted) {
        Some("false") => true,
        Some("exit") => words.next().map(unquoted).is_none_or(|code| code != "0"),
        _ => false,
    }
}

/// The hosts of every URL in an apt source line.
fn archive_hosts(line: &str) -> Vec<&str> {
    let mut hosts = Vec::new();
    let mut rest = line;
    while let Some((_, after)) = rest.split_once("://") {
        let end = after.find(['/', ' ']).unwrap_or(after.len());
        hosts.push(&after[..end]);
        rest = &after[end..];
    }
    hosts
}

/// A script with quotes and the braced variable spelling removed, for text checks.
fn normalized(script: &str) -> String {
    script
        .replace(['\'', '"'], "")
        .replace("${RUNNER_TEMP}", "$RUNNER_TEMP")
}

/// A script without its comment lines.
fn uncommented(script: &str) -> String {
    script
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether a script redirects its output (`>` or `>>`) to the file, in any quote or spacing.
fn redirects_to(script: &str, file: &str) -> bool {
    let flat = normalized(script);
    let mut from = 0;
    while let Some(at) = flat[from..].find('>') {
        let start = from + at;
        let rest = flat[start + 1..].trim_start();
        let rest = rest.strip_prefix('>').unwrap_or(rest).trim_start();
        if rest.starts_with(file) {
            return true;
        }
        from = start + 1;
    }
    false
}

/// The `-o key=value` options of a command, whether `-o` is its own word or joined to its key.
fn apt_options(command: &str) -> Vec<(String, String)> {
    let cleaned = normalized(command);
    let tokens: Vec<&str> = cleaned.split_whitespace().collect();
    let mut options = Vec::new();
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        let option = if *token == "-o" {
            at += 1;
            tokens.get(at).copied()
        } else {
            token.strip_prefix("-o").filter(|rest| !rest.is_empty())
        };
        if let Some(option) = option
            && let Some((key, value)) = option.split_once('=')
        {
            options.push((key.to_owned(), value.to_owned()));
        }
        at += 1;
    }
    options
}

/// The `deb` or `deb-src` line embedded in a script line, from its first such word on.
fn deb_line(line: &str) -> Option<&str> {
    for needle in ["deb-src", "deb"] {
        let mut from = 0;
        while let Some(at) = line[from..].find(needle) {
            let start = from + at;
            let end = start + needle.len();
            let word_start = line[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'));
            let word_end = line[end..].chars().next().is_some_and(char::is_whitespace);
            if word_start && word_end {
                return Some(&line[start..]);
            }
            from = end;
        }
    }
    None
}

fn apt_program(word: &str) -> bool {
    let word = unquoted(word);
    word == "apt" || word == "apt-get" || word.ends_with("/apt") || word.ends_with("/apt-get")
}

/// Whether any word of a command names apt-get or apt, however it is wrapped or quoted.
fn mentions_apt_get(command: &str) -> bool {
    command
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '/'))
        .any(apt_program)
}

fn assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Whether a command runs a command substitution outside single quotes.
fn has_substitution(command: &str) -> bool {
    let chars: Vec<char> = command.chars().collect();
    let mut single = false;
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if c == '\\' && !single {
            at += 2;
            continue;
        }
        if c == '\'' {
            single = !single;
        } else if !single && (c == '`' || (c == '$' && chars.get(at + 1) == Some(&'('))) {
            return true;
        }
        at += 1;
    }
    false
}

/// Whether the command's own program is apt-get or apt, after assignments, `do` and `sudo`.
fn starts_with_apt_get(command: &str) -> bool {
    let mut words = command.split_whitespace().peekable();
    while words
        .peek()
        .is_some_and(|word| assignment(unquoted(word)) || unquoted(word) == "do")
    {
        words.next();
    }
    let Some(first) = words.next() else {
        return false;
    };
    if unquoted(first) == "sudo" {
        while let Some(word) = words.next() {
            if !word.starts_with('-') {
                return apt_program(word);
            }
            if word.chars().count() == 2
                && word
                    .chars()
                    .nth(1)
                    .is_some_and(|flag| "ugpChrtUDRT".contains(flag))
            {
                words.next();
            }
        }
        false
    } else {
        apt_program(first)
    }
}

/// Updates whether errexit is on from a `set` command, with `builtin`, `command` and short flags.
fn apply_set(command: &str, errexit: &mut bool) {
    let words: Vec<&str> = command.split_whitespace().collect();
    let mut at = usize::from(
        words
            .first()
            .map(|word| unquoted(word))
            .is_some_and(|word| word == "builtin" || word == "command"),
    );
    if words.get(at).map(|word| unquoted(word)) != Some("set") {
        return;
    }
    at += 1;
    while let Some(word) = words.get(at) {
        let word = unquoted(word);
        let Some(sign) = word.chars().next().filter(|c| *c == '+' || *c == '-') else {
            at += 1;
            continue;
        };
        let letters = &word[1..];
        if letters.contains('e') {
            *errexit = sign == '-';
        }
        if letters.contains('o')
            && let Some(option) = words.get(at + 1)
        {
            if unquoted(option) == "errexit" {
                *errexit = sign == '-';
                at += 1;
            } else if !option.starts_with(['+', '-']) {
                at += 1;
            }
        }
        at += 1;
    }
}

/// Whether an apt-get command's failure leaves the step able to pass through its and-or chains.
fn apt_chain_masked(lines: &[Vec<Piece>], line: usize, position: usize) -> bool {
    let pieces = &lines[line];
    match pieces[position].1 {
        Some("|" | "&") => true,
        Some("&&") => {
            line + 1 < lines.len()
                || pieces[position + 1..]
                    .iter()
                    .any(|(_, operator)| !matches!(operator, None | Some("&&")))
        }
        Some("||") => {
            let Some((next, next_operator)) = pieces.get(position + 1) else {
                return true;
            };
            let words: Vec<&str> = next.split_whitespace().map(unquoted).collect();
            if words.first() == Some(&"exit") && words.get(1).is_none_or(|code| *code != "0") {
                return false;
            }
            !fails_step(next) || !matches!(next_operator, None | Some(";"))
        }
        _ => false,
    }
}

fn linux_gate(step: &[&str]) -> bool {
    step_value(step, "if").is_some_and(|value| {
        let value = value.trim();
        let value = value.strip_prefix("${{").unwrap_or(value).trim();
        let value = value.strip_suffix("}}").unwrap_or(value).trim();
        value == "runner.os == 'Linux'"
    })
}

/// What lets an apt package step of the check job fail on, or install from, a source the workflow
/// does not name; empty when every apt step reads Ubuntu's archive alone. The scan judges the
/// script's literal text through the shell forms it models: a list written by a command it does
/// not parse, a shell form it does not model, or a line assembled from variables at run time is
/// outside it.
fn apt_findings(text: &str) -> Vec<String> {
    let check = job(text, "check");
    let steps = steps(&check);
    let scripts: Vec<String> = steps.iter().map(|step| run_script(step)).collect();
    let mut findings = Vec::new();
    let setup = scripts
        .iter()
        .position(|script| redirects_to(&uncommented(script), UBUNTU_LIST));
    let setup = match setup {
        Some(index) => {
            if !linux_gate(&steps[index]) {
                findings.push("the apt sources step is not gated to Linux alone".to_owned());
            }
            let clean = uncommented(&scripts[index]);
            let naming: Vec<&str> = clean
                .lines()
                .filter(|line| normalized(line).contains(UBUNTU_LIST))
                .collect();
            if naming.len() != 1
                || !naming[0].contains("<<")
                || !redirects_to(naming[0], UBUNTU_LIST)
            {
                findings.push(
                    "the apt sources step does not write its list once through a heredoc"
                        .to_owned(),
                );
            }
            let debs_in_setup = clean.lines().filter_map(deb_line).count();
            if debs_in_setup == 0 {
                findings.push("the apt sources step writes no deb line".to_owned());
            }
            for script in &scripts {
                for raw in uncommented(script).lines() {
                    let Some(line) = deb_line(raw) else {
                        continue;
                    };
                    let hosts = archive_hosts(line);
                    if hosts.is_empty() {
                        findings.push(format!("an apt source names no archive: {line}"));
                    }
                    for host in hosts {
                        if !ARCHIVE_HOSTS.contains(&host) {
                            findings.push(format!("an apt source names {host}: {line}"));
                        }
                    }
                    if line.contains("trusted=yes") {
                        findings.push(format!("an apt source skips its signature check: {line}"));
                    }
                }
            }
            let option = format!("Dir::Etc::sourcelist={UBUNTU_LIST}");
            for (other, script) in scripts.iter().enumerate() {
                if other == index {
                    continue;
                }
                let stripped = normalized(&uncommented(script)).replace(&option, "");
                if stripped.contains(UBUNTU_LIST) {
                    findings
                        .push("a step other than the apt sources step names its list".to_owned());
                }
            }
            Some(index)
        }
        None => {
            findings.push(format!("no step writes the apt sources list {UBUNTU_LIST}"));
            None
        }
    };
    for (index, script) in scripts.iter().enumerate() {
        let lines = command_lines(script);
        let mut errexit = true;
        let mut order_named = false;
        for (line, pieces) in lines.iter().enumerate() {
            for (position, (text, _)) in pieces.iter().enumerate() {
                apply_set(text, &mut errexit);
                if !mentions_apt_get(text) {
                    continue;
                }
                if !order_named && setup.is_some_and(|setup| index < setup) {
                    findings.push("a package step runs before the apt sources step".to_owned());
                    order_named = true;
                }
                let prefix_masked = ["! ", "if ", "while ", "until "]
                    .iter()
                    .any(|prefix| text.starts_with(prefix));
                if prefix_masked
                    || apt_chain_masked(&lines, line, position)
                    || !errexit
                    || !starts_with_apt_get(text)
                    || has_substitution(text)
                {
                    findings.push(format!(
                        "an apt-get command can fail without failing the step: {text}"
                    ));
                    continue;
                }
                let options = apt_options(text);
                let value = |key: &str| {
                    options
                        .iter()
                        .rev()
                        .find(|(option, _)| option == key)
                        .map(|(_, value)| value.as_str())
                };
                if value("Dir::Etc::sourceparts") != Some("-") {
                    findings.push(format!(
                        "an apt-get command reads the image's source lists: {text}"
                    ));
                }
                if value("Dir::Etc::sourcelist") != Some(UBUNTU_LIST) {
                    findings.push(format!(
                        "an apt-get command does not read {UBUNTU_LIST}: {text}"
                    ));
                }
            }
        }
    }
    findings
}

const SOURCES_STEP: &str = r#"      - name: apt sources
        if: runner.os == 'Linux'
        run: |
          cat > "$RUNNER_TEMP/ubuntu.list" <<EOF
          deb [signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg] http://archive.ubuntu.com/ubuntu $codename main restricted universe multiverse
          EOF
"#;

const PACKAGE_STEP: &str = r#"      - name: packages
        if: runner.os == 'Linux'
        run: |
          sudo apt-get -o Dir::Etc::sourcelist="$RUNNER_TEMP/ubuntu.list" -o Dir::Etc::sourceparts=- update
          sudo apt-get -o Dir::Etc::sourcelist="$RUNNER_TEMP/ubuntu.list" -o Dir::Etc::sourceparts=- install -y mold
"#;

fn check_steps(steps_text: &str) -> Vec<String> {
    apt_findings(&format!("jobs:\n  check:\n    steps:\n{steps_text}"))
}

/// Asserts the text test accepts this workflow's check-job steps.
fn assert_apt_accepted(case: &str, steps_text: &str) {
    assert_eq!(check_steps(steps_text), Vec::<String>::new(), "{case}");
}

/// Asserts the text test refuses this workflow's check-job steps.
fn assert_apt_refused(case: &str, steps_text: &str) {
    assert_ne!(
        check_steps(steps_text),
        Vec::<String>::new(),
        "{case} was accepted"
    );
}

#[test]
fn the_ubuntu_package_steps_read_ubuntus_archive_alone() {
    let text = workflow();
    let check = job(&text, "check");
    let updates = steps(&check)
        .iter()
        .flat_map(|step| commands(&run_script(step)))
        .filter(|command| {
            mentions_apt_get(command) && command.split_whitespace().any(|word| word == "update")
        })
        .count();
    assert!(updates > 0, "the check job no longer runs apt-get update");
    assert_eq!(apt_findings(&text), Vec::<String>::new());
}

#[test]
fn an_apt_get_without_the_archive_options_or_a_failing_one_is_refused() {
    assert_apt_accepted(
        "the restricted package step",
        &format!("{SOURCES_STEP}{PACKAGE_STEP}"),
    );
    let chained = PACKAGE_STEP.replace(
        "          sudo apt-get -o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\" -o Dir::Etc::sourceparts=- update\n          sudo apt-get -o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\" -o Dir::Etc::sourceparts=- install -y mold\n",
        "          sudo apt-get -o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\" -o Dir::Etc::sourceparts=- update && sudo apt-get -o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\" -o Dir::Etc::sourceparts=- install -y mold\n",
    );
    assert_apt_accepted(
        "a chained apt-get update and install",
        &format!("{SOURCES_STEP}{chained}"),
    );
    let exit_one = PACKAGE_STEP.replace(" update\n", " update || exit 1\n");
    assert_apt_accepted(
        "apt-get update || exit 1",
        &format!("{SOURCES_STEP}{exit_one}"),
    );
    let still_fails = PACKAGE_STEP.replace(" update\n", " update || false\n");
    assert_apt_accepted(
        "apt-get update || false",
        &format!("{SOURCES_STEP}{still_fails}"),
    );
    let braces = PACKAGE_STEP.replace("$RUNNER_TEMP/ubuntu.list", "${RUNNER_TEMP}/ubuntu.list");
    assert_apt_accepted(
        "the braced RUNNER_TEMP spelling in the options",
        &format!("{SOURCES_STEP}{braces}"),
    );
    let setup_braces =
        SOURCES_STEP.replace("$RUNNER_TEMP/ubuntu.list", "${RUNNER_TEMP}/ubuntu.list");
    assert_apt_accepted(
        "the braced RUNNER_TEMP spelling in the setup step",
        &format!("{setup_braces}{PACKAGE_STEP}"),
    );
    let attached = PACKAGE_STEP
        .replace("-o Dir::Etc::sourcelist", "-oDir::Etc::sourcelist")
        .replace("-o Dir::Etc::sourceparts", "-oDir::Etc::sourceparts");
    assert_apt_accepted(
        "the attached -o spelling",
        &format!("{SOURCES_STEP}{attached}"),
    );
    let plain = PACKAGE_STEP.replace(
        "-o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\" -o Dir::Etc::sourceparts=- ",
        "",
    );
    assert_apt_refused(
        "apt-get without the archive options",
        &format!("{SOURCES_STEP}{plain}"),
    );
    let parts = PACKAGE_STEP.replace(
        "Dir::Etc::sourceparts=-",
        "Dir::Etc::sourceparts=/etc/apt/sources.list.d",
    );
    assert_apt_refused(
        "apt-get reading sources.list.d",
        &format!("{SOURCES_STEP}{parts}"),
    );
    let other_list = PACKAGE_STEP.replace("$RUNNER_TEMP/ubuntu.list", "/tmp/other.list");
    assert_apt_refused(
        "apt-get reading another list",
        &format!("{SOURCES_STEP}{other_list}"),
    );
    let absolute = PACKAGE_STEP.replace("sudo apt-get", "sudo /usr/bin/apt-get");
    assert_apt_accepted(
        "apt-get by its path with the archive options",
        &format!("{SOURCES_STEP}{absolute}"),
    );
    let absolute_plain = plain.replace("sudo apt-get", "sudo /usr/bin/apt-get");
    assert_apt_refused(
        "apt-get by its path without the archive options",
        &format!("{SOURCES_STEP}{absolute_plain}"),
    );
    let masked = PACKAGE_STEP.replace(" update\n", " update || true\n");
    assert_apt_refused("apt-get update || true", &format!("{SOURCES_STEP}{masked}"));
    let masked_echo = PACKAGE_STEP.replace(" update\n", " update || echo failed\n");
    assert_apt_refused(
        "apt-get update || echo",
        &format!("{SOURCES_STEP}{masked_echo}"),
    );
    let piped = PACKAGE_STEP.replace(" update\n", " update | cat\n");
    assert_apt_refused("apt-get update piped", &format!("{SOURCES_STEP}{piped}"));
    let background = PACKAGE_STEP.replace(" update\n", " update &\n");
    assert_apt_refused(
        "apt-get update in the background",
        &format!("{SOURCES_STEP}{background}"),
    );
    let negated = PACKAGE_STEP.replace("          sudo apt-get", "          ! sudo apt-get");
    assert_apt_refused("a negated apt-get", &format!("{SOURCES_STEP}{negated}"));
    let conditional =
        PACKAGE_STEP.replacen("          sudo apt-get", "          if sudo apt-get", 1);
    assert_apt_refused(
        "apt-get as an if condition",
        &format!("{SOURCES_STEP}{conditional}"),
    );
    let until = PACKAGE_STEP.replacen("          sudo apt-get", "          until sudo apt-get", 1);
    assert_apt_refused(
        "apt-get in an until condition",
        &format!("{SOURCES_STEP}{until}"),
    );
    let substitution = PACKAGE_STEP.replacen(
        "          sudo apt-get -o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\" -o Dir::Etc::sourceparts=- update\n",
        "          echo \"$(sudo apt-get -o Dir::Etc::sourcelist=$RUNNER_TEMP/ubuntu.list -o Dir::Etc::sourceparts=- update)\"\n",
        1,
    );
    assert_apt_refused(
        "apt-get in a command substitution",
        &format!("{SOURCES_STEP}{substitution}"),
    );
    let errexit =
        PACKAGE_STEP.replacen("        run: |\n", "        run: |\n          set +e\n", 1);
    assert_apt_refused("a step with set +e", &format!("{SOURCES_STEP}{errexit}"));
    let set_o = PACKAGE_STEP.replacen(
        "        run: |\n",
        "        run: |\n          set +o errexit\n",
        1,
    );
    assert_apt_refused(
        "a step with set +o errexit",
        &format!("{SOURCES_STEP}{set_o}"),
    );
    let same_line = PACKAGE_STEP.replacen(
        "          sudo apt-get -o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\" -o Dir::Etc::sourceparts=- update\n",
        "          set +e; sudo apt-get -o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\" -o Dir::Etc::sourceparts=- update\n",
        1,
    );
    assert_apt_refused(
        "a same-line set +e; apt-get",
        &format!("{SOURCES_STEP}{same_line}"),
    );
    let single = "      - name: packages\n        run: sudo apt-get update\n";
    assert_apt_refused("a single-line run step", &format!("{SOURCES_STEP}{single}"));
    let both_streams = PACKAGE_STEP.replace(" update\n", " update 2>&1\n");
    assert_apt_accepted(
        "apt-get update with 2>&1",
        &format!("{SOURCES_STEP}{both_streams}"),
    );
    let merged = PACKAGE_STEP.replace(" update\n", " update &>/dev/null\n");
    assert_apt_accepted("apt-get update with &>", &format!("{SOURCES_STEP}{merged}"));
    let chain_later = PACKAGE_STEP.replace(" update\n", " update && echo ok\n");
    assert_apt_refused(
        "apt-get update && echo with a later command",
        &format!("{SOURCES_STEP}{chain_later}"),
    );
    let or_chain_true = PACKAGE_STEP.replace(" update\n", " update || false || true\n");
    assert_apt_refused(
        "apt-get update || false || true",
        &format!("{SOURCES_STEP}{or_chain_true}"),
    );
    let no_space_background = PACKAGE_STEP.replace(" update\n", " update&\n");
    assert_apt_refused(
        "apt-get update& without a space",
        &format!("{SOURCES_STEP}{no_space_background}"),
    );
    let redirect_background = PACKAGE_STEP.replace(" update\n", " update 2>&1&\n");
    assert_apt_refused(
        "apt-get update 2>&1& in the background",
        &format!("{SOURCES_STEP}{redirect_background}"),
    );
    let apt_frontend = PACKAGE_STEP.replace("sudo apt-get", "sudo apt");
    assert_apt_accepted(
        "the apt front-end with the archive options",
        &format!("{SOURCES_STEP}{apt_frontend}"),
    );
    let apt_plain = plain.replace("sudo apt-get", "sudo apt");
    assert_apt_refused(
        "the apt front-end without the archive options",
        &format!("{SOURCES_STEP}{apt_plain}"),
    );
    let quoted_sudo = PACKAGE_STEP.replace("sudo apt-get", "'sudo' apt-get");
    assert_apt_accepted("a quoted sudo", &format!("{SOURCES_STEP}{quoted_sudo}"));
    let sudo_user = PACKAGE_STEP.replace("sudo apt-get", "sudo -u root apt-get");
    assert_apt_accepted("sudo -u root", &format!("{SOURCES_STEP}{sudo_user}"));
    let sudo_user_plain = plain.replace("sudo apt-get", "sudo -u root apt-get");
    assert_apt_refused(
        "sudo -u root without the archive options",
        &format!("{SOURCES_STEP}{sudo_user_plain}"),
    );
    let for_loop = PACKAGE_STEP.replacen(
        "          sudo apt-get -o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\" -o Dir::Etc::sourceparts=- update\n",
        "          for i in 1; do sudo apt-get -o Dir::Etc::sourcelist=\"$RUNNER_TEMP/ubuntu.list\" -o Dir::Etc::sourceparts=- update; done\n",
        1,
    );
    assert_apt_accepted(
        "a for loop running apt-get",
        &format!("{SOURCES_STEP}{for_loop}"),
    );
    let nested = PACKAGE_STEP.replace(" update\n", " update $(sudo apt-get update)\n");
    assert_apt_refused(
        "apt-get update with a nested substitution",
        &format!("{SOURCES_STEP}{nested}"),
    );
    let backtick = PACKAGE_STEP.replace(" update\n", " update `sudo apt-get update`\n");
    assert_apt_refused(
        "apt-get update with a backtick substitution",
        &format!("{SOURCES_STEP}{backtick}"),
    );
    let combined = PACKAGE_STEP.replacen(
        "        run: |\n",
        "        run: |\n          set +eo pipefail\n",
        1,
    );
    assert_apt_refused(
        "a step with set +eo pipefail",
        &format!("{SOURCES_STEP}{combined}"),
    );
    let builtin = PACKAGE_STEP.replacen(
        "        run: |\n",
        "        run: |\n          builtin set +e\n",
        1,
    );
    assert_apt_refused(
        "a step with builtin set +e",
        &format!("{SOURCES_STEP}{builtin}"),
    );
    let quoted_errexit = PACKAGE_STEP.replacen(
        "        run: |\n",
        "        run: |\n          set +o \"errexit\"\n",
        1,
    );
    assert_apt_refused(
        "a step with set +o \"errexit\"",
        &format!("{SOURCES_STEP}{quoted_errexit}"),
    );
    let pipefail = PACKAGE_STEP.replacen(
        "        run: |\n",
        "        run: |\n          set -uo pipefail\n",
        1,
    );
    assert_apt_accepted(
        "a step with set -uo pipefail",
        &format!("{SOURCES_STEP}{pipefail}"),
    );
    let reenabled = PACKAGE_STEP.replacen(
        "        run: |\n",
        "        run: |\n          set +e\n          set -e\n",
        1,
    );
    assert_apt_accepted(
        "a step re-enabling errexit before apt-get",
        &format!("{SOURCES_STEP}{reenabled}"),
    );
}

#[test]
fn the_apt_sources_step_is_gated_ordered_and_names_ubuntus_hosts_only() {
    let foreign = SOURCES_STEP.replace(
        "http://archive.ubuntu.com/ubuntu",
        "https://packages.microsoft.com/ubuntu/26.04/prod",
    );
    assert_apt_refused(
        "a deb line from packages.microsoft.com",
        &format!("{foreign}{PACKAGE_STEP}"),
    );
    let foreign_src = SOURCES_STEP.replace("deb [", "deb-src [").replace(
        "http://archive.ubuntu.com/ubuntu",
        "https://packages.microsoft.com/ubuntu/26.04/prod",
    );
    assert_apt_refused(
        "a deb-src line from packages.microsoft.com",
        &format!("{foreign_src}{PACKAGE_STEP}"),
    );
    let no_url = SOURCES_STEP.replace("http://archive.ubuntu.com/ubuntu", "file:/srv/ubuntu");
    assert_apt_refused(
        "a deb line with no archive host",
        &format!("{no_url}{PACKAGE_STEP}"),
    );
    let appended = SOURCES_STEP.replace(
        "          EOF\n",
        "          EOF\n          echo \"deb https://packages.microsoft.com/ubuntu/26.04/prod $codename main\" >> \"$RUNNER_TEMP/ubuntu.list\"\n",
    );
    assert_apt_refused(
        "an echoed deb line from another host",
        &format!("{appended}{PACKAGE_STEP}"),
    );
    let extra_writer = format!(
        "{SOURCES_STEP}      - name: rewrite packages\n        if: runner.os == 'Linux'\n        run: |\n          echo \"deb http://archive.ubuntu.com/ubuntu $codename main\" >> \"$RUNNER_TEMP/ubuntu.list\"\n"
    );
    assert_apt_refused(
        "a second step writing the apt sources list",
        &format!("{extra_writer}{PACKAGE_STEP}"),
    );
    let unsigned = SOURCES_STEP.replace(
        "signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg",
        "trusted=yes",
    );
    assert_apt_refused(
        "an apt source that skips signature checks",
        &format!("{unsigned}{PACKAGE_STEP}"),
    );
    let ungated = SOURCES_STEP.replace("        if: runner.os == 'Linux'\n", "");
    assert_apt_refused(
        "an apt sources step not gated to Linux",
        &format!("{ungated}{PACKAGE_STEP}"),
    );
    let braced_gate = SOURCES_STEP.replace(
        "if: runner.os == 'Linux'",
        "if: ${{ runner.os == 'Linux' }}",
    );
    assert_apt_accepted(
        "a braced Linux gate",
        &format!("{braced_gate}{PACKAGE_STEP}"),
    );
    let empty = SOURCES_STEP.replace(
        "          deb [signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg] http://archive.ubuntu.com/ubuntu $codename main restricted universe multiverse\n",
        "",
    );
    assert_apt_refused(
        "an apt sources step with no deb line",
        &format!("{empty}{PACKAGE_STEP}"),
    );
    assert_apt_refused(
        "a package step before the apt sources step",
        &format!("{PACKAGE_STEP}{SOURCES_STEP}"),
    );
    let tab = SOURCES_STEP
        .replace("deb [signed-by", "deb\t[signed-by")
        .replace(
            "http://archive.ubuntu.com/ubuntu",
            "https://packages.microsoft.com/ubuntu/26.04/prod",
        );
    assert_apt_refused(
        "a tab-separated deb line from packages.microsoft.com",
        &format!("{tab}{PACKAGE_STEP}"),
    );
    let commented = SOURCES_STEP.replace(
        "          EOF\n",
        "          EOF\n          # old deb https://packages.microsoft.com/ubuntu/26.04/prod $codename main\n",
    );
    assert_apt_accepted(
        "a commented-out foreign deb line",
        &format!("{commented}{PACKAGE_STEP}"),
    );
    let tight_redirect = SOURCES_STEP.replace(
        "cat > \"$RUNNER_TEMP/ubuntu.list\"",
        "cat >\"$RUNNER_TEMP/ubuntu.list\"",
    );
    assert_apt_accepted(
        "a heredoc redirect without a space",
        &format!("{tight_redirect}{PACKAGE_STEP}"),
    );
    let copied = format!(
        "{SOURCES_STEP}      - name: copy sources\n        if: runner.os == 'Linux'\n        run: |\n          sudo cp /etc/apt/sources.list.d/microsoft.list \"$RUNNER_TEMP/ubuntu.list\"\n"
    );
    assert_apt_refused(
        "a second step copying a list over ubuntu.list",
        &format!("{copied}{PACKAGE_STEP}"),
    );
    let teed = format!(
        "{SOURCES_STEP}      - name: pass sources\n        if: runner.os == 'Linux'\n        run: |\n          echo \"deb http://archive.ubuntu.com/ubuntu $codename main\" | sudo tee -a \"${{RUNNER_TEMP}}/ubuntu.list\"\n"
    );
    assert_apt_refused(
        "a second step piping into a braced tee",
        &format!("{teed}{PACKAGE_STEP}"),
    );
    let curl = SOURCES_STEP.replace(
        "          EOF\n",
        "          EOF\n          curl -fsSL -o \"$RUNNER_TEMP/ubuntu.list\" https://example.invalid/list\n",
    );
    assert_apt_refused(
        "a curl after the heredoc in the setup step",
        &format!("{curl}{PACKAGE_STEP}"),
    );
    let overwrite = format!(
        "{SOURCES_STEP}      - name: overwrite sources\n        if: runner.os == 'Linux'\n        run: |\n          echo done >\"$RUNNER_TEMP/ubuntu.list\"\n"
    );
    assert_apt_refused(
        "a second step redirecting into ubuntu.list",
        &format!("{overwrite}{PACKAGE_STEP}"),
    );
}
