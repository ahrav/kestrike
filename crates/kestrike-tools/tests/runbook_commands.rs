//! Each command that a failover runbook names stands in its program's source.
//!
//! A runbook under `docs/runbooks/failover/` names a command where a code span, or a line of a fenced block,
//! starts with the name of a program of this repository and a command word: a word of lower-case letters,
//! digits and hyphens that opens with a letter, so an option, a path and a parameter in braces are none.
//! A program is a binary root of a crate under `crates/`: `src/bin/NAME.rs`, `src/bin/NAME/main.rs`, or
//! `src/main.rs` under each name its manifest builds it by. The words a program's source lists are the arms
//! `Some("WORD") =>` of that root file, the form in which a program matches on its first argument; a
//! program that takes its words elsewhere lists none, and a runbook that names one of them is refused
//! until the root lists it.
//!
//! [`read`] returns the commands of one runbook and one line for each whose word its program does not
//! list, named by the runbook, its step and its line. One case applies it to the checkout's runbooks, and
//! the control applies it to a fixture runbook that names an absent word.

#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use kestrike_tools::readiness::spans;

const RUNBOOKS: &str = "docs/runbooks/failover";

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The names of the entries of `dir`, in order; none where `dir` is no directory.
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn is_word(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_lowercase())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The names under which Cargo builds the `src/main.rs` of the crate with `manifest`: the `name` of each
/// `[[bin]]` table that gives no `path` or gives `src/main.rs`, and the package's name where the manifest
/// holds no `[[bin]]` table.
fn main_names(manifest: &str) -> Vec<String> {
    let mut tables: Vec<(&str, BTreeMap<&str, &str>)> = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            tables.push((line, BTreeMap::new()));
        } else if let (Some((key, value)), Some((_, fields))) =
            (line.split_once('='), tables.last_mut())
        {
            fields.insert(key.trim(), value.trim().trim_matches('"'));
        }
    }
    let named = |header: &str| {
        let of = tables.iter().filter(move |(table, _)| *table == header);
        of.filter(|(_, fields)| fields.get("path").is_none_or(|path| *path == "src/main.rs"))
            .filter_map(|(_, fields)| fields.get("name").map(|name| (*name).to_owned()))
            .collect::<Vec<_>>()
    };
    if tables.iter().any(|(table, _)| *table == "[[bin]]") {
        named("[[bin]]")
    } else {
        named("[package]")
    }
}

/// The programs of the tree under `top`, each with the path of its root source from `top`.
fn programs(top: &Path) -> BTreeMap<String, String> {
    let mut programs = BTreeMap::new();
    for krate in entries(&top.join("crates")) {
        let dir = format!("crates/{krate}");
        for entry in entries(&top.join(&dir).join("src/bin")) {
            let nested = format!("{dir}/src/bin/{entry}/main.rs");
            if let Some(name) = entry.strip_suffix(".rs") {
                programs.insert(name.to_owned(), format!("{dir}/src/bin/{entry}"));
            } else if top.join(&nested).is_file() {
                programs.insert(entry, nested);
            }
        }
        if top.join(&dir).join("src/main.rs").is_file() {
            let manifest = fs::read_to_string(top.join(&dir).join("Cargo.toml")).unwrap();
            for name in main_names(&manifest) {
                programs.insert(name, format!("{dir}/src/main.rs"));
            }
        }
    }
    programs
}

/// The command words `source` lists: the word of each line that opens with an arm `Some("WORD") =>`.
fn listed(source: &str) -> BTreeSet<String> {
    let arm = |line: &str| {
        Some(
            line.trim_start()
                .strip_prefix("Some(\"")?
                .split_once("\") =>")?
                .0
                .to_owned(),
        )
    };
    source
        .lines()
        .filter_map(arm)
        .filter(|word| is_word(word))
        .collect()
}

/// What [`read`] finds in one runbook.
#[derive(Debug, Default, PartialEq, Eq)]
struct Read {
    /// Each command the runbook names, as its program and its word, in the runbook's order.
    commands: Vec<(String, String)>,
    /// One line for each command whose word its program's source does not list.
    unlisted: Vec<String>,
}

/// Reads the runbook `name`, whose text is `text`, against `words`, the words each program lists. A command
/// stands in a code span of a line outside a fenced block, or is a line of a fenced block; its step is the
/// last `### Step` heading above it.
fn read(name: &str, text: &str, words: &BTreeMap<String, BTreeSet<String>>) -> Read {
    let mut found = Read::default();
    let (mut step, mut fenced) = (None, false);
    for (index, line) in text.lines().enumerate() {
        if ["```", "~~~"]
            .iter()
            .any(|run| line.trim_start().starts_with(run))
        {
            fenced = !fenced;
            continue;
        }
        if !fenced && line.starts_with('#') {
            let heading = line.strip_prefix("### Step ");
            step = heading.and_then(|rest| Some(rest.split_once(':')?.0.to_owned()));
        }
        let texts: Vec<&str> = if fenced {
            vec![line]
        } else {
            let inner = |span: Range<usize>| line[span].trim_matches('`');
            spans(line).into_iter().map(inner).collect()
        };
        for command in texts {
            let mut parts = command.split_whitespace();
            let (Some(program), Some(word)) = (parts.next(), parts.next()) else {
                continue;
            };
            let Some(listed) = words.get(program).filter(|_| is_word(word)) else {
                continue;
            };
            found.commands.push((program.to_owned(), word.to_owned()));
            if !listed.contains(word) {
                let place = step
                    .as_ref()
                    .map_or_else(String::new, |step| format!(" step {step},"));
                found.unlisted.push(format!(
                    "{name}{place} line {}: `{program} {word}` names a word that the program's source does not list",
                    index + 1
                ));
            }
        }
    }
    found
}

fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let both = |(a, b): &(&str, &str)| ((*a).to_owned(), (*b).to_owned());
    pairs.iter().map(both).collect()
}

fn words_of(program: &str, words: &[&str]) -> BTreeMap<String, BTreeSet<String>> {
    let words = words.iter().map(|word| (*word).to_owned()).collect();
    BTreeMap::from([(program.to_owned(), words)])
}

/// Every command a committed failover runbook names is a word its program's source lists. The premises
/// show that the reader finds the tree's programs and their arms, and that it reads the two runbooks that
/// name the clock probe, so a pass does not stand on no command read.
#[test]
fn every_command_word_of_a_failover_runbook_stands_in_its_program_s_source() {
    let top = top();
    let words: BTreeMap<String, BTreeSet<String>> = programs(&top)
        .into_iter()
        .map(|(name, source)| (name, listed(&fs::read_to_string(top.join(source)).unwrap())))
        .collect();
    assert_eq!(
        words.get("kestrike-inspect"),
        words_of("kestrike-inspect", &["clock-probe"]).get("kestrike-inspect"),
        "premise: the image inspector's source lists its one word"
    );
    for program in [
        "kestrike-bind",
        "kestrike-owner",
        "kestrike-reconciler",
        "campaign",
    ] {
        assert!(
            words.contains_key(program),
            "premise: {program} is a program of the tree"
        );
    }
    let (mut commands, mut unlisted) = (Vec::new(), Vec::new());
    for name in entries(&top.join(RUNBOOKS)) {
        if name.ends_with(".md") {
            let text = fs::read_to_string(top.join(RUNBOOKS).join(&name)).unwrap();
            let found = read(&name, &text, &words);
            commands.extend(
                found
                    .commands
                    .into_iter()
                    .map(|command| (name.clone(), command)),
            );
            unlisted.extend(found.unlisted);
        }
    }
    assert_eq!(
        unlisted,
        Vec::<String>::new(),
        "a runbook names a command that is not there"
    );
    for runbook in ["RB-activation.md", "RB-route-recovery.md"] {
        let probe = (
            runbook.to_owned(),
            owned(&[("kestrike-inspect", "clock-probe")]).remove(0),
        );
        assert!(
            commands.contains(&probe),
            "premise: {runbook} names the clock probe: {commands:?}"
        );
    }
}

/// A runbook of two steps. Step 1 names the listed word, and the image scan, which has no command word.
/// Step 2 names an absent word in a code span and another in a fenced block, beside a command of a program
/// that is none of this repository's.
const FIXTURE: &str = "# RB-fixture\n\n### Step 1: Read\n\n- **Action:** run `kestrike-inspect clock-probe --wait-ms 0`, then `kestrike-inspect --image {image}`.\n\n### Step 2: Read again\n\n- **Action:** run `kestrike-inspect clock-prob --wait-ms 0`, or `journalctl -u kestrike-inspect status`:\n\n```sh\nkestrike-inspect image-scan {image}\n```\n";

/// Control: a fixture runbook that names two absent words is refused by the step and the line of each, and
/// the same runbook passes once the program lists both words.
#[test]
fn a_fixture_runbook_that_names_an_absent_word_is_refused_by_its_step() {
    let found = read(
        "RB-fixture.md",
        FIXTURE,
        &words_of("kestrike-inspect", &["clock-probe"]),
    );
    let names = [
        ("kestrike-inspect", "clock-probe"),
        ("kestrike-inspect", "clock-prob"),
        ("kestrike-inspect", "image-scan"),
    ];
    assert_eq!(found.commands, owned(&names));
    assert_eq!(
        found.unlisted,
        [
            "RB-fixture.md step 2, line 9: `kestrike-inspect clock-prob` names a word that the program's source does not list",
            "RB-fixture.md step 2, line 12: `kestrike-inspect image-scan` names a word that the program's source does not list",
        ]
    );
    let all = words_of(
        "kestrike-inspect",
        &["clock-probe", "clock-prob", "image-scan"],
    );
    assert_eq!(
        read("RB-fixture.md", FIXTURE, &all),
        Read {
            commands: owned(&names),
            unlisted: Vec::new(),
        }
    );
}

/// A source lists a word by an arm on the first argument alone: a `Some` of a text elsewhere on a line, an
/// arm of another form and an arm whose text is no command word list none. A crate's `src/main.rs` is built
/// under each `[[bin]]` name that gives no other path, or under the package's name.
#[test]
fn a_source_lists_its_arms_and_a_manifest_names_its_main() {
    let source = "    match args.peek().and_then(|word| word.to_str()) {\n        Some(\"clock-probe\") => {\n        Some(\"sim\") => Exit::Sim(sim(&args[1..])),\n        Some(\"Hardware\") => 1,\n        \"retire\" => 2,\n            options(Some(\"r\"), watchdog)\n        serial: Some(\"AWS1\"),\n";
    let expected: BTreeSet<String> = ["clock-probe", "sim"].map(str::to_owned).into();
    assert_eq!(listed(source), expected);
    for (manifest, names) in [
        (
            "[package]\nname = \"source-anchors\"\n",
            &["source-anchors"][..],
        ),
        (
            "[package]\nname = \"campaign-supervisor\"\n\n[[bin]]\nname = \"campaign\"\npath = \"src/main.rs\"\n",
            &["campaign"][..],
        ),
        (
            "[package]\nname = \"kestrike\"\n\n[[bin]]\nname = \"kestrike-measure\"\npath = \"src/bin/kestrike-measure.rs\"\n",
            &[][..],
        ),
    ] {
        assert_eq!(main_names(manifest), names, "{manifest}");
    }
}
