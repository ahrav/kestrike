//! Each command that a failover runbook names stands in its program's source.
//!
//! A runbook under `docs/runbooks/failover/` names a command where a code span, or a line of a fenced block,
//! starts with the name of a program of this repository and a command word: a word of lower-case letters,
//! digits and hyphens that opens with a letter, so an option, a path and a parameter in braces are none.
//! A program is a binary root of a crate under `crates/`: `src/bin/NAME.rs`, `src/bin/NAME/main.rs`, or
//! `src/main.rs` under each name its manifest builds it by. The words a program's source lists are the texts
//! of the arms on `Some(..)` of that root file, the form in which a program matches on its first argument: a
//! pattern that opens a line with `Some(` and whose parenthesis closes just ahead of its `=>`, with one text
//! or with several joined by `|` inside it. A program that takes its words elsewhere lists none, so a runbook
//! that names one of them is refused until the root lists it; the refusal names the root it read.
//!
//! [`read`] returns the commands of one runbook and one line for each whose word its program does not
//! list, named by the runbook, its step and its line. One case applies it to the checkout's runbooks, and
//! the control applies it to a fixture runbook that names an absent word.

#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use kestrike_tools::readiness::{Block, RUNBOOKS, blocked, spans};
use toml::de::{DeTable, DeValue};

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
    let document = DeTable::parse(manifest).expect("the manifest parses");
    let text = |table: &DeValue, key: &str| match table {
        DeValue::Table(table) => match table.get(key).map(|value| value.get_ref()) {
            Some(DeValue::String(text)) => Some(text.to_string()),
            _ => None,
        },
        _ => None,
    };
    let named = |table: &DeValue| {
        let path = text(table, "path");
        text(table, "name").filter(|_| path.is_none_or(|path| path == "src/main.rs"))
    };
    let member = |key: &str| document.get_ref().get(key).map(|value| value.get_ref());
    match member("bin") {
        Some(DeValue::Array(bins)) => bins.iter().filter_map(|bin| named(bin.get_ref())).collect(),
        _ => member("package").and_then(named).into_iter().collect(),
    }
}

/// A program of the tree: the path of its root source from the top, and the command words that source lists.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Program {
    source: String,
    words: BTreeSet<String>,
}

/// Whether `pattern`, the text between a `Some(` and the next `=>`, is that `Some`'s whole pattern: outside
/// its texts it holds no `;` and no brace, and the parenthesis the `Some(` opened closes at its last character
/// that is no white space and not ahead of it.
fn whole(pattern: &str) -> bool {
    let outside: String = pattern.split('"').step_by(2).collect();
    let mut depth = 1_usize;
    for c in outside.trim_end().chars() {
        match c {
            _ if depth == 0 => return false,
            ';' | '{' | '}' => return false,
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
    }
    depth == 0
}

/// The command words `source` lists: each text that is a command word in a `Some(` that opens a line and is
/// [`whole`] up to the next `=>`. A `Some` behind other text on its line lists none, and neither does one that
/// opens a line of an expression, whose parenthesis closes ahead of the text that follows it.
fn listed(source: &str) -> BTreeSet<String> {
    let mut words = BTreeSet::new();
    for (at, some) in source.match_indices("Some(") {
        let line = source[..at].rfind('\n').map_or(0, |end| end + 1);
        let Some((pattern, _)) = source[at + some.len()..].split_once("=>") else {
            break;
        };
        if source[line..at].trim().is_empty() && whole(pattern) {
            let texts = pattern.split('"').skip(1).step_by(2);
            words.extend(texts.filter(|text| is_word(text)).map(str::to_owned));
        }
    }
    words
}

/// The programs of the tree under `top`, by name.
fn programs(top: &Path) -> BTreeMap<String, Program> {
    let mut roots = BTreeMap::new();
    for krate in entries(&top.join("crates")) {
        let dir = format!("crates/{krate}");
        for entry in entries(&top.join(&dir).join("src/bin")) {
            let nested = format!("{dir}/src/bin/{entry}/main.rs");
            if let Some(name) = entry.strip_suffix(".rs") {
                roots.insert(name.to_owned(), format!("{dir}/src/bin/{entry}"));
            } else if top.join(&nested).is_file() {
                roots.insert(entry, nested);
            }
        }
        if top.join(&dir).join("src/main.rs").is_file() {
            let manifest = fs::read_to_string(top.join(&dir).join("Cargo.toml")).unwrap();
            for name in main_names(&manifest) {
                roots.insert(name, format!("{dir}/src/main.rs"));
            }
        }
    }
    let program = |(name, source): (String, String)| {
        let words = listed(&fs::read_to_string(top.join(&source)).unwrap());
        (name, Program { source, words })
    };
    roots.into_iter().map(program).collect()
}

/// What [`read`] finds in one runbook.
#[derive(Debug, Default, PartialEq, Eq)]
struct Read {
    /// Each command the runbook names, as its program and its word, in the runbook's order.
    commands: Vec<(String, String)>,
    /// One line for each command whose word its program's source does not list.
    unlisted: Vec<String>,
}

/// Reads the runbook `name`, whose text is `text`, against `programs`. A command stands in a code span of a
/// line outside every block, or is a line of a fenced block; its step is the last `### Step` heading above it.
fn read(name: &str, text: &str, programs: &BTreeMap<String, Program>) -> Read {
    let mut found = Read::default();
    let mut step = None;
    for (index, line, block) in blocked(text) {
        let texts: Vec<&str> = match block {
            Some(Block::Comment) => continue,
            Some(Block::Fence) => vec![line],
            None => {
                if line.starts_with('#') {
                    let heading = line.strip_prefix("### Step ");
                    step = heading.and_then(|rest| Some(rest.split_once(':')?.0.to_owned()));
                }
                let inner = |span: Range<usize>| line[span].trim_matches('`');
                spans(line).into_iter().map(inner).collect()
            }
        };
        for command in texts {
            let mut parts = command.split_whitespace();
            let (Some(name_of), Some(word)) = (parts.next(), parts.next()) else {
                continue;
            };
            let Some(program) = programs.get(name_of).filter(|_| is_word(word)) else {
                continue;
            };
            found.commands.push((name_of.to_owned(), word.to_owned()));
            if !program.words.contains(word) {
                let place = step
                    .as_ref()
                    .map_or_else(String::new, |step| format!(" step {step},"));
                found.unlisted.push(format!(
                    "{name}{place} line {}: `{name_of} {word}` names a word that {} does not list: no arm on `Some(..)` of that file holds \"{word}\"",
                    index + 1,
                    program.source,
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

/// The image inspector as a fixture's one program, with `words` as the words its source lists.
fn inspector(words: &[&str]) -> BTreeMap<String, Program> {
    let program = Program {
        source: "crates/kestrike/src/bin/kestrike-inspect/main.rs".to_owned(),
        words: words.iter().map(|word| (*word).to_owned()).collect(),
    };
    BTreeMap::from([("kestrike-inspect".to_owned(), program)])
}

/// Every command a committed failover runbook names is a word its program's source lists. The premises
/// show that the reader finds the tree's programs, and that it reads the two runbooks that name the clock
/// probe, so a pass does not stand on no command read.
#[test]
fn every_command_word_of_a_failover_runbook_stands_in_its_program_s_source() {
    let top = top();
    let programs = programs(&top);
    for program in [
        "kestrike-inspect",
        "kestrike-bind",
        "kestrike-owner",
        "kestrike-reconciler",
        "campaign",
    ] {
        assert!(
            programs.contains_key(program),
            "premise: {program} is a program of the tree"
        );
    }
    for word in ["sim", "status"] {
        assert!(
            programs["campaign"].words.contains(word),
            "premise: the reader takes {word} from an arm of the campaign program"
        );
    }
    let (mut commands, mut unlisted) = (Vec::new(), Vec::new());
    for name in entries(&top.join(RUNBOOKS)) {
        if name.ends_with(".md") {
            let text = fs::read_to_string(top.join(RUNBOOKS).join(&name)).unwrap();
            let found = read(&name, &text, &programs);
            let named = found.commands.into_iter();
            commands.extend(named.map(|command| (name.clone(), command)));
            unlisted.extend(found.unlisted);
        }
    }
    assert_eq!(
        unlisted,
        Vec::<String>::new(),
        "a runbook names a command that is not there"
    );
    let probe = owned(&[("kestrike-inspect", "clock-probe")]).remove(0);
    for runbook in ["RB-activation.md", "RB-route-recovery.md"] {
        assert!(
            commands.contains(&(runbook.to_owned(), probe.clone())),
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
    let found = read("RB-fixture.md", FIXTURE, &inspector(&["clock-probe"]));
    let names = [
        ("kestrike-inspect", "clock-probe"),
        ("kestrike-inspect", "clock-prob"),
        ("kestrike-inspect", "image-scan"),
    ];
    assert_eq!(found.commands, owned(&names));
    assert_eq!(
        found.unlisted,
        [
            "RB-fixture.md step 2, line 9: `kestrike-inspect clock-prob` names a word that crates/kestrike/src/bin/kestrike-inspect/main.rs does not list: no arm on `Some(..)` of that file holds \"clock-prob\"",
            "RB-fixture.md step 2, line 12: `kestrike-inspect image-scan` names a word that crates/kestrike/src/bin/kestrike-inspect/main.rs does not list: no arm on `Some(..)` of that file holds \"image-scan\"",
        ]
    );
    let all = inspector(&["clock-probe", "clock-prob", "image-scan"]);
    assert_eq!(
        read("RB-fixture.md", FIXTURE, &all),
        Read {
            commands: owned(&names),
            unlisted: Vec::new(),
        }
    );
}

/// A source lists a word by an arm on `Some(..)` alone, of one text or of several joined by `|` over more
/// than one line: a `Some` of a text elsewhere on a line, one `Some` inside another behind an arm's `=>`, a
/// `Some` that opens an argument's line of an arm's expression, an arm of another form and an arm whose text
/// is no command word list none. A crate's `src/main.rs` is built under each `[[bin]]` name that gives no
/// other path, or under the package's name.
#[test]
fn a_source_lists_its_arms_and_a_manifest_names_its_main() {
    let source = "    match args.peek().and_then(|word| word.to_str()) {\n        Some(\"clock-probe\") => {\n        Some(\n            command @ (\"admit\" | \"show\"\n            | \"sweep-status\"),\n        ) => run(command),\n        Some(\"sim\") => Exit::Sim(sim(&args[1..])),\n        Some(\"Hardware\") => 1,\n        \"retire\" => wrap(Some(Some(\"nested\"))),\n        Some(\"status\") => show(\n            Some(\"volume\"),\n            &args,\n        ),\n        Some(\"stop\") => stop(),\n            options(Some(\"r\"), watchdog)\n        serial: Some(\"AWS1\"),\n        Some(\"kept\");\n        None => 3,\n";
    let expected: BTreeSet<String> = [
        "admit",
        "clock-probe",
        "show",
        "sim",
        "status",
        "stop",
        "sweep-status",
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(listed(source), expected);
    for (manifest, names) in [
        (
            "[package]\nname = \"source-anchors\"\n",
            &["source-anchors"][..],
        ),
        (
            "[package]\nname = \"campaign-supervisor\"\n\n[[bin]] # the launcher\nname = \"campaign\" # its name\npath = 'src/main.rs'\n",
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
