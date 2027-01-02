#![cfg(target_os = "linux")]
//! Hand cases of the runbook word tables under `readiness_words/tables/`: the activation, blocker,
//! wave, rollback, emergency-stop, correlated-hold, control-plane and store runbooks. A hand case
//! reads the words it compares from a hand row of its case's table; the case's other statements
//! stand as word rows, which the walking cases of `readiness_words` check.

mod bind_read;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use kestrike_tools::classes;
use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::python;
use kestrike_tools::readiness::{self, Effect};
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::{self, Text};

use crate::readiness_words::{Region, cut, document, flat, hand, hand_rows, table, top, written};
use crate::scratch_support::scratch_root;

const TABLES: [&str; 7] = [
    "RB-activation",
    "RB-blocker",
    "RB-correlated-hold",
    "RB-emergency-stop",
    "RB-rollback",
    "RB-wave",
    "runbooks",
];

const RETIRE: &str =
    "a_committed_activation_waits_for_a_retirement_that_proves_its_volume_is_its_shards";
const BUILDERS: &str = "a_committed_activation_asks_all_four_builders_of_every_owner_and_no_sequence_arena_of_every_host";
const SCHEMA: &str = "a_committed_activation_blocks_on_the_rollout_of_a_report_schema_change";
const STORE: &str =
    "a_committed_store_hold_names_a_source_outside_the_report_for_a_denied_write_alone";
const FAMILIES: &str =
    "a_committed_runbook_names_every_format_family_and_reads_a_sealed_field_in_status_json";
const CLOCK: &str = "a_committed_rollback_proves_the_authorization_past_the_actuation_clock_of_the_tick_that_takes_it";
const DOCS: &str = "a_committed_wave_and_the_gates_docs_end_a_halt_by_a_rollback_the_gate_installs";
const ROLL: &str =
    "a_committed_wave_runbook_names_the_owner_whose_roll_refusal_does_not_clear_by_itself";
const EFFECTS: &str =
    "every_committed_runbook_states_its_effect_in_the_header_table_under_its_title";
const CITES: &str = "a_committed_runbook_cites_a_source_by_its_symbol_and_never_by_a_line_number";
const PERSONS: &str =
    "a_committed_control_plane_runbook_names_both_persons_of_each_two_person_step";
const DRILL: &str = "a_committed_fire_drill_injects_each_control_in_a_window_of_its_own_after_the_earlier_alarms_cleared";
const SENDERS: &str =
    "a_committed_entry_anchors_the_command_function_its_runbook_sends_a_gate_command_through";
const DEPLOY: &str =
    "a_committed_deploy_guide_reads_roll_due_as_a_bound_that_only_capturing_and_rolling_duties_end";
const RECOVERY: &str = "a_committed_recovery_guide_gives_no_roll_and_no_publication_to_an_owner_with_no_capture_policy";
const NAMED: &str =
    "a_committed_deploy_guide_reads_the_named_standby_behind_a_protected_row_from_a_waiting_entry";
const BLOCKED: &str =
    "a_committed_activation_lists_each_blocked_read_ahead_of_step_1_and_numbers_step_12_s_checks";
const PARAMETERS: &str =
    "every_parameter_a_committed_runbook_names_stands_in_the_readmes_table_and_no_other";
const STEPS: &str = "a_committed_rollout_runbook_holds_its_steps_to_a_bound_of_words";

/// `READ` lists `(table, case, label, keys)` for each hand row read by [`words`], with `keys` the
/// key set of the row's `words`.
const READ: [(&str, &str, &str, &[&str]); 32] = [
    (
        "RB-activation",
        RETIRE,
        "sweep",
        &[
            "index",
            "skip",
            "step",
            "action",
            "drives",
            "blocked",
            "acts",
            "spellings",
            "document",
            "region",
            "stem",
            "link",
        ],
    ),
    (
        "RB-activation",
        RETIRE,
        "steps",
        &["document", "step", "steps"],
    ),
    (
        "RB-activation",
        RETIRE,
        "code",
        &["marker", "counts", "docs"],
    ),
    (
        "RB-activation",
        RETIRE,
        "uses",
        &["root", "suffix", "skip", "comment", "uses"],
    ),
    (
        "RB-activation",
        BUILDERS,
        "decide",
        &["document", "steps", "last", "marks", "ahead"],
    ),
    ("RB-activation", BUILDERS, "anchor", &["document", "anchor"]),
    (
        "RB-activation",
        BUILDERS,
        "named",
        &[
            "directory",
            "prefix",
            "suffix",
            "skip",
            "comment",
            "words",
            "with",
            "lines",
        ],
    ),
    (
        "RB-activation",
        BUILDERS,
        "link names",
        &[
            "directory",
            "prefix",
            "suffix",
            "skip",
            "comment",
            "words",
            "with",
            "lines",
        ],
    ),
    (
        "RB-activation",
        SCHEMA,
        "schema step",
        &["document", "steps", "last", "title", "step"],
    ),
    (
        "RB-activation",
        BLOCKED,
        "marks",
        &["document", "mark", "head", "others"],
    ),
    (
        "RB-blocker",
        STORE,
        "store route",
        &[
            "document",
            "route",
            "report",
            "report ids",
            "sources",
            "prefix",
            "status",
            "status signals",
        ],
    ),
    (
        "RB-rollback",
        FAMILIES,
        "families",
        &[
            "source",
            "pattern",
            "all",
            "document",
            "region",
            "separator",
        ],
    ),
    (
        "RB-rollback",
        CLOCK,
        "anchored",
        &["index", "id", "path", "symbol"],
    ),
    ("RB-wave", DOCS, "docs", &["source", "marker", "in", "out"]),
    (
        "RB-wave",
        ROLL,
        "roll fields",
        &["document", "region", "holding", "keys"],
    ),
    ("RB-wave", ROLL, "anchor", &["document", "anchor"]),
    ("RB-wave", STEPS, "RB-wave", &["document", "words"]),
    ("RB-wave", STEPS, "RB-rollback", &["document", "words"]),
    (
        "RB-wave",
        STEPS,
        "RB-emergency-stop",
        &["document", "words"],
    ),
    ("runbooks", EFFECTS, "effects", &["index", "counts"]),
    (
        "runbooks",
        CITES,
        "citations",
        &["directory", "suffix", "pattern", "read"],
    ),
    (
        "runbooks",
        PERSONS,
        "two persons",
        &[
            "document", "step", "effect", "mark", "evidence", "persons", "guarded",
        ],
    ),
    (
        "runbooks",
        DRILL,
        "prerequisites",
        &["document", "region", "id"],
    ),
    (
        "runbooks",
        SENDERS,
        "senders",
        &["index", "mark", "id", "path", "symbol"],
    ),
    (
        "runbooks",
        DEPLOY,
        "gone",
        &["document", "id", "cells", "out"],
    ),
    ("runbooks", DEPLOY, "anchor", &["document", "anchor"]),
    (
        "runbooks",
        DEPLOY,
        "blocker anchor",
        &["document", "anchor"],
    ),
    (
        "runbooks",
        DEPLOY,
        "phased",
        &[
            "directory",
            "prefix",
            "suffix",
            "skip",
            "comment",
            "words",
            "with",
            "lines",
        ],
    ),
    (
        "runbooks",
        DEPLOY,
        "roll fields",
        &["document", "region", "holding", "keys"],
    ),
    ("runbooks", RECOVERY, "anchor", &["document", "anchor"]),
    ("runbooks", NAMED, "written", &["document", "in"]),
    (
        "runbooks",
        PARAMETERS,
        "parameters",
        &["directory", "prefix", "suffix", "table", "region"],
    ),
];

/// `words` is the `words` of the hand row `label` of `case` in `tables/<name>.json`.
///
/// # Panics
///
/// `words` panics where `table` or `hand` returns an error, where [`READ`] lacks
/// `(name, case, label)`, and where the row's `words` is not an object with the keys [`READ`] gives.
fn words(name: &str, case: &str, label: &str) -> Value {
    let keys = READ
        .iter()
        .find(|&&(table, named, labelled, _)| (table, named, labelled) == (name, case, label))
        .unwrap_or_else(|| {
            panic!("the hand row ({name}, {case}, {label}) stands in no line of READ")
        })
        .3;
    let table = table(name).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    let words = hand(&table, case, label)
        .unwrap_or_else(|refused| panic!("tables/{name}.json: {refused}"))
        .clone();
    let Value::Object(object) = &words else {
        panic!("tables/{name}.json: the hand row {label} of {case} is no object");
    };
    let found: BTreeSet<&str> = object.iter().map(|(field, _)| key(field)).collect();
    let asked: BTreeSet<&str> = keys.iter().copied().collect();
    assert_eq!(
        found, asked,
        "tables/{name}.json: the keys of the hand row {label} of {case}"
    );
    words
}

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("{} holds no key {key:?}", json::line(value))),
        _ => panic!("{} is no object", json::line(value)),
    }
}

fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text
            .to_str()
            .unwrap_or_else(|| panic!("{} holds a lone surrogate", text.repr())),
        _ => panic!("{} is no text", json::line(value)),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        _ => panic!("{} is no list", json::line(value)),
    }
}

fn strings(value: &Value) -> Vec<&str> {
    items(value).iter().map(string).collect()
}

fn mark(value: &Value) -> &str {
    let text = string(value);
    assert!(!text.is_empty(), "{} is an empty mark", json::line(value));
    text
}

fn marks(value: &Value) -> Vec<&str> {
    let found: Vec<&str> = items(value).iter().map(mark).collect();
    assert!(!found.is_empty(), "{} holds no mark", json::line(value));
    found
}

fn pair(value: &Value) -> (&str, &str) {
    match marks(value)[..] {
        [start, end] => (start, end),
        _ => panic!("{} is no pair of marks", json::line(value)),
    }
}

fn number(value: &Value) -> usize {
    match value {
        Value::Integer(integer) => integer
            .to_string()
            .parse()
            .unwrap_or_else(|_| panic!("{integer} is no count")),
        _ => panic!("{} is no integer", json::line(value)),
    }
}

fn read(path: &str) -> String {
    document(path).unwrap_or_else(|failure| panic!("{path}: {failure}"))
}

fn parsed(path: &str) -> Value {
    json::parse_unique(&read(path)).unwrap_or_else(|error| panic!("{path}: no JSON: {error}"))
}

fn region(text: &str, cuts: &Value, path: &str) -> Region {
    cut(text, cuts).unwrap_or_else(|failure| panic!("{path}: {failure}"))
}

fn region_text(text: &str, cuts: &Value, path: &str) -> String {
    match region(text, cuts, path) {
        Region::Text(text) => text,
        Region::Value(value) => panic!("{path}: the region {} is no text", json::line(&value)),
    }
}

/// `step` returns the joined text of step `name` that the reader's cut `{"step": name}` gives.
fn step(text: &str, name: &str, path: &str) -> String {
    let mut cut = Object::new();
    cut.insert("step", Value::String(Text::from(name)));
    region_text(text, &Value::Array(vec![Value::Object(cut)]), path)
}

fn behind<'t>(text: &'t str, mark: &str) -> &'t str {
    text.find(mark).map_or("", |at| &text[at + mark.len()..])
}

fn ahead<'t>(text: &'t str, mark: &str) -> &'t str {
    text.find(mark).map_or(text, |at| &text[..at])
}

fn joined(text: &str) -> String {
    text::words(text).collect::<Vec<_>>().join(" ")
}

fn lines(text: &str) -> Vec<String> {
    Text::from(text)
        .splitlines()
        .iter()
        .map(|line| {
            line.to_str()
                .expect("a line of UTF-8 text reads as UTF-8")
                .to_owned()
        })
        .collect()
}

fn word_length(text: &str) -> usize {
    text.chars()
        .take_while(|&c| classes::is_word(c))
        .map(char::len_utf8)
        .sum()
}

/// `walk` returns `(name, step)` for each step of `text` in order. A step opens at a line that starts
/// with `prefix` and a word character, where a line feed ends that line; `name` is the run of word
/// characters behind `prefix`. The step runs to the next line that opens with `#`, or to the end of
/// `text`, and the search for the next step resumes there.
fn walk<'t>(text: &'t str, prefix: &str) -> Vec<(&'t str, &'t str)> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let (mut found, mut resume) = (Vec::new(), 0);
    for (index, &start) in starts.iter().enumerate() {
        let Some(rest) = text[start..].strip_prefix(prefix) else {
            continue;
        };
        let length = word_length(rest);
        if !text[start..].contains('\n') {
            continue;
        }
        if start < resume || length == 0 {
            continue;
        }
        let end = starts[index + 1..]
            .iter()
            .copied()
            .find(|&at| text[at..].starts_with('#'))
            .unwrap_or(text.len());
        found.push((&rest[..length], &text[start..end]));
        resume = end;
    }
    found
}

fn colon_names<'t>(text: &'t str, prefix: &str) -> Vec<&'t str> {
    text.split('\n')
        .filter_map(|line| {
            let rest = line.strip_prefix(prefix)?;
            let name = &rest[..rest.find(':')?];
            (!name.is_empty() && rest[name.len()..].starts_with(": ")).then_some(name)
        })
        .collect()
}

fn word_names<'t>(text: &'t str, prefix: &str) -> Vec<&'t str> {
    text.split('\n')
        .filter_map(|line| {
            let rest = line.strip_prefix(prefix)?;
            let length = word_length(rest);
            (length > 0 && rest[length..].starts_with(": ")).then(|| &rest[..length])
        })
        .collect()
}

/// `listed` returns, in byte order, the names in `directory`, a path from the tree's top, that end
/// with `suffix`. `listed` compares raw bytes and decodes only matching names.
///
/// # Errors
///
/// A directory that does not list and a name with `suffix` that is no UTF-8 each return an error that
/// names `directory`.
fn listed(directory: &str, suffix: &str) -> Result<Vec<String>, String> {
    let listing = fs::read_dir(top().join(directory))
        .map_err(|error| format!("{directory}: the directory does not list: {error}"))?;
    let mut names = Vec::new();
    for entry in listing {
        let entry =
            entry.map_err(|error| format!("{directory}: an entry does not list: {error}"))?;
        let raw = entry.file_name();
        if raw.as_bytes().ends_with(suffix.as_bytes()) {
            let name = raw
                .into_string()
                .map_err(|raw| format!("{directory}: the name {raw:?} is no UTF-8"))?;
            names.push(name);
        }
    }
    names.sort_unstable();
    Ok(names)
}

/// The expected values come from the self-test's patterns `^### Step (\w+)[^\n]*\n.*?(?=^#|\Z)`
/// (`finditer`, `re.M | re.S`), `^### Step ([^:\n]+): ` and `^### Step (\w+): ` (`findall`, `re.M`),
/// and from `^Step (\w+)[^\n]*\n.*?(?=^#|\Z)` (`finditer`, `re.M | re.S`), over the same texts under
/// `python3 -I` (Python 3.9.25).
#[test]
fn the_step_walks_find_the_steps_a_heading_pattern_finds() {
    let text = "### Step 1: One\nalpha\n#### Sub\nbeta\n### Step 2b: Two\n## Section\n### Step : none\n\
                gamma\n### Step \u{e9}3 (x): Three\ndelta\n### Step 4: tail\n### Step 5: end\nomega";
    assert_eq!(
        walk(text, "### Step "),
        [
            ("1", "### Step 1: One\nalpha\n"),
            ("2b", "### Step 2b: Two\n"),
            ("\u{e9}3", "### Step \u{e9}3 (x): Three\ndelta\n"),
            ("4", "### Step 4: tail\n"),
            ("5", "### Step 5: end\nomega"),
        ]
    );
    assert_eq!(
        colon_names(text, "### Step "),
        ["1", "2b", "\u{e9}3 (x)", "4", "5"]
    );
    assert_eq!(word_names(text, "### Step "), ["1", "2b", "4", "5"]);
    let tail = "### Step 1: One\n### Step 2: tail";
    assert_eq!(walk(tail, "### Step "), [("1", "### Step 1: One\n")]);
    let odd = "### Step 1: One\n# lone\nzeta\n### Step 2:x tight\n### Step 3: a: b\nend";
    assert_eq!(
        walk(odd, "### Step "),
        [
            ("1", "### Step 1: One\n"),
            ("2", "### Step 2:x tight\n"),
            ("3", "### Step 3: a: b\nend"),
        ]
    );
    assert_eq!(colon_names(odd, "### Step "), ["1", "3"]);
    assert_eq!(word_names(odd, "### Step "), ["1", "3"]);
    let bare = "Step 1: a\nStep 2: b\n# end\nStep 3: c\n";
    assert_eq!(
        walk(bare, "Step "),
        [("1", "Step 1: a\nStep 2: b\n"), ("3", "Step 3: c\n")]
    );
}

/// The expected count is `len(re.findall(r"\badd_spare\b", text))` under `python3 -I` (Python
/// 3.9.25) for the same text.
#[test]
fn the_use_count_reads_a_name_between_two_python_word_edges() {
    let text = "add_spare x_add_spare add_spare\u{e9} (add_spare) \u{e9}add_spare add_spare2 \u{b2}add_spare \
                add_spare";
    assert_eq!(uses_of(text, &name_pattern("add_spare")), 3);
}

/// `tree` creates a directory of mode 0700 under a fresh name in the scratch root, with an empty
/// file of mode 0600 at each of `files`, and returns its path.
fn tree(files: &[&[u8]]) -> String {
    let made =
        make_temp_dir("readiness-words-waves-", scratch_root()).expect("the directory is made");
    for file in files {
        let path = made.join(OsStr::from_bytes(file));
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path.parent().expect("a written path has a parent"))
            .expect("the parent is made");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
    made.into_os_string()
        .into_string()
        .expect("the scratch path is UTF-8")
}

/// Each pruned directory holds a name with the suffix that is no UTF-8, so a walk that lists either
/// directory returns an error. Each control arm changes one input, the skip word or the held path.
#[test]
fn the_source_walk_lists_no_directory_under_the_skip_word_and_not_the_held_subtree() {
    let root = tree(&[
        b"src/kept.rs",
        b"src/deep/also.rs",
        b"src/deep/other.md",
        b"unit_tests/\xff.rs",
        b"held/\xff.rs",
    ]);
    let held = format!("{root}/held");
    let found = files(&root, ".rs", "tests", Some(&held));
    let every_directory = files(&root, ".rs", "absent", Some(&held));
    let no_subtree = files(&root, ".rs", "tests", None);
    fs::remove_dir_all(&root).expect("the directory is removed");
    assert_eq!(
        found,
        Ok(vec![
            format!("{root}/src/deep/also.rs"),
            format!("{root}/src/kept.rs")
        ])
    );
    assert_eq!(
        every_directory,
        Err(format!(
            "{root}/unit_tests: the name \"\\xFF.rs\" is no UTF-8"
        ))
    );
    assert_eq!(
        no_subtree,
        Err(format!("{held}: the name \"\\xFF.rs\" is no UTF-8"))
    );
}

#[test]
fn the_source_walk_tests_the_skip_word_below_its_root_and_the_use_count_on_the_root_as_well() {
    let parent = tree(&[
        b"all_tests/root/src/kept.rs",
        b"all_tests/root/src/in_tests/gone.rs",
        b"all_tests/root/gone_tests.rs",
    ]);
    let root = format!("{parent}/all_tests/root");
    let walked = files(&root, ".rs", "tests", None);
    let filtered = sources(&root, ".rs", "tests", None);
    let unfiltered = sources(&root, ".rs", "\0", None);
    fs::remove_dir_all(&parent).expect("the directory is removed");
    assert_eq!(walked, Ok(vec![format!("{root}/src/kept.rs")]));
    assert_eq!(filtered, Ok(Vec::new()));
    assert_eq!(
        unfiltered,
        Ok(vec![
            format!("{root}/gone_tests.rs"),
            format!("{root}/src/in_tests/gone.rs"),
            format!("{root}/src/kept.rs")
        ])
    );
}

/// Each error case adds an invalid UTF-8 basename whose suffix selects it for both `files` and
/// `listed`.
#[test]
fn a_walk_decodes_a_name_with_its_suffix_and_passes_by_every_other_name() {
    let names: [&[u8]; 4] = [b"a.rs", b"b.md", b"cache-\xff.tmp", b"deep/c.rs"];
    let passed = tree(&names);
    let sources = files(&passed, ".rs", "tests", None);
    let guides = listed(&passed, ".md");
    fs::remove_dir_all(&passed).expect("the directory is removed");
    assert_eq!(
        sources,
        Ok(vec![
            format!("{passed}/a.rs"),
            format!("{passed}/deep/c.rs")
        ])
    );
    assert_eq!(guides, Ok(vec!["b.md".to_owned()]));
    for (name, suffix) in [(&b"\xff.rs"[..], ".rs"), (b"\xff.md", ".md")] {
        let refused = tree(&[&names[..], &[name][..]].concat());
        let walked = files(&refused, suffix, "tests", None);
        let read = listed(&refused, suffix);
        fs::remove_dir_all(&refused).expect("the directory is removed");
        let failure = Err(format!(
            "{refused}: the name {:?} is no UTF-8",
            OsStr::from_bytes(name)
        ));
        assert_eq!(walked, failure);
        assert_eq!(read, failure);
    }
}

#[test]
fn the_hand_rows_read_are_the_hand_rows_of_the_tables() {
    let mut rows = Vec::new();
    for name in TABLES {
        let table = table(name).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
        rows.extend(
            hand_rows(&table)
                .into_iter()
                .map(|(case, label)| (name.to_owned(), case.to_owned(), label.to_owned())),
        );
    }
    let listed_read: Vec<(String, String, String)> = READ
        .iter()
        .map(|&(name, case, label, _)| (name.to_owned(), case.to_owned(), label.to_owned()))
        .collect();
    assert_eq!(rows, listed_read);
}

#[test]
fn every_committed_runbook_states_its_effect_in_the_header_table_under_its_title() {
    let row = words("runbooks", EFFECTS, "effects");
    let index_path = string(at(&row, "index"));
    let index = parsed(index_path);
    let mut stated = BTreeMap::new();
    for entry in items(at(&index, "entries")) {
        let file = string(at(entry, "file"));
        let effect = readiness::stated_effect(&read(file))
            .unwrap_or_else(|refusal| panic!("{file}: stated_effect refuses: {refusal}"));
        stated.insert(file, effect);
    }
    let unstated: Vec<&&str> = stated
        .iter()
        .filter_map(|(file, effect)| effect.is_none().then_some(file))
        .collect();
    assert!(unstated.is_empty(), "no effect stated: {unstated:?}");
    let counts = at(&row, "counts");
    let count = |wanted: Effect| {
        stated
            .values()
            .filter(|&&effect| effect == Some(wanted))
            .count()
    };
    assert_eq!(
        (count(Effect::Mild), count(Effect::Risky)),
        (number(at(counts, "mild")), number(at(counts, "risky"))),
        "{index_path}: the (Mild, Risky) counts of {stated:?}"
    );
}

#[test]
fn a_committed_runbook_cites_a_source_by_its_symbol_and_never_by_a_line_number() {
    let row = words("runbooks", CITES, "citations");
    let directory = string(at(&row, "directory"));
    let pattern = classes::compiled(&string(at(&row, "pattern")).replace(r"\w", classes::WORD));
    let written = "see crates/\u{e9}/src/a.rs:12-14 and b.rs:3 or c.rs: none, d.rs:\u{663}, \
                   x\u{301}.rs:1 \u{b2}.rs:2 a\u{203f}b.rs:3";
    let found: Vec<&str> = pattern
        .find_iter(written)
        .map(|found| found.as_str())
        .collect();
    assert_eq!(
        found,
        [
            "crates/\u{e9}/src/a.rs:12-14",
            "b.rs:3",
            "d.rs:\u{663}",
            "\u{b2}.rs:2",
            "b.rs:3"
        ]
    );
    let mut cited = BTreeMap::new();
    let suffix = mark(at(&row, "suffix"));
    for name in listed(directory, suffix).unwrap_or_else(|failure| panic!("{failure}")) {
        let text = read(&format!("{directory}/{name}"));
        let lines: Vec<String> = pattern
            .find_iter(&text)
            .map(|found| found.as_str().to_owned())
            .collect();
        cited.insert(name, lines);
    }
    let named = string(at(&row, "read"));
    assert!(
        cited.contains_key(named),
        "{directory}: {named} is not read"
    );
    cited.retain(|_, lines| !lines.is_empty());
    assert!(cited.is_empty(), "line citations: {cited:?}");
}

/// `parameters` returns, in the order of `text`, each match of `\{[a-z][a-z0-9_]*\}`, braces
/// included. It skips a match whose opening brace stands directly behind `$` or `%`.
fn parameters(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for (open, _) in text.match_indices('{') {
        let name = &bytes[open + 1..];
        let length = name
            .iter()
            .take_while(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || **byte == b'_')
            .count();
        let expanded = open > 0 && matches!(bytes[open - 1], b'$' | b'%');
        if !expanded
            && name.first().is_some_and(u8::is_ascii_lowercase)
            && name.get(length) == Some(&b'}')
        {
            found.push(&text[open..open + length + 2]);
        }
    }
    found
}

fn first_cells(table: &str) -> (BTreeSet<&str>, Vec<String>) {
    let (mut tabled, mut faults) = (BTreeSet::new(), Vec::new());
    let rows = table.lines().filter_map(|line| line.strip_prefix('|'));
    for (index, row) in rows.enumerate() {
        let cell = row.split('|').next().unwrap_or_default().trim();
        let names = parameters(cell);
        let delimiter = index == 0
            && cell.contains('-')
            && cell.bytes().all(|byte| matches!(byte, b'-' | b':'));
        if names.is_empty() && !delimiter {
            faults.push(format!("a row's first cell holds no parameter: |{row}"));
        }
        for name in names {
            if !tabled.insert(name) {
                faults.push(format!("two first cells of the table hold {name}"));
            }
        }
    }
    (tabled, faults)
}

#[test]
fn every_parameter_a_committed_runbook_names_stands_in_the_readmes_table_and_no_other() {
    assert_eq!(
        parameters(
            "`{a_1}` ${ctrl} %{http_code} {Not} {9x} { slot } {\"k\":1} {escalation_*} {open {b}{a_1}"
        ),
        ["{a_1}", "{b}", "{a_1}"]
    );
    let (names, lines) = first_cells(
        "| :-- | --- |\n| `{a}`, `{b}` | of {c} | site |\n| plain words | of {d} | site |\n\
         |  | empty | site |\n| --- | a later rule | site |\n| `{a}` | twice | run |\n\n{e} in no row\n",
    );
    assert_eq!(Vec::from_iter(names), ["{a}", "{b}"]);
    assert_eq!(
        lines,
        [
            "a row's first cell holds no parameter: | plain words | of {d} | site |",
            "a row's first cell holds no parameter: |  | empty | site |",
            "a row's first cell holds no parameter: | --- | a later rule | site |",
            "two first cells of the table hold {a}",
        ]
    );
    let row = words("runbooks", PARAMETERS, "parameters");
    let directory = string(at(&row, "directory"));
    let (prefix, suffix) = (mark(at(&row, "prefix")), mark(at(&row, "suffix")));
    let mut named = BTreeMap::new();
    for name in listed(directory, suffix).unwrap_or_else(|failure| panic!("{failure}")) {
        if name.starts_with(prefix) {
            let text = read(&format!("{directory}/{name}"));
            for parameter in parameters(&text) {
                named
                    .entry(parameter.to_owned())
                    .or_insert_with(|| name.clone());
            }
        }
    }
    assert!(
        !named.is_empty(),
        "{directory}: no parameter is read from a runbook {prefix}*{suffix}"
    );
    let path = string(at(&row, "table"));
    let table = region_text(&read(path), at(&row, "region"), path);
    let (tabled, mut faults) = first_cells(&table);
    for (name, runbook) in &named {
        if !tabled.contains(name.as_str()) {
            faults.push(format!(
                "no first cell of the table holds {name}, which {runbook} names"
            ));
        }
    }
    for name in &tabled {
        if !named.contains_key(*name) {
            faults.push(format!(
                "a first cell of the table holds {name}, which no runbook names"
            ));
        }
    }
    assert!(faults.is_empty(), "{path}:\n{}", faults.join("\n"));
}

#[test]
fn a_committed_control_plane_runbook_names_both_persons_of_each_two_person_step() {
    let row = words("runbooks", PERSONS, "two persons");
    let path = string(at(&row, "document"));
    let text = read(path);
    let effect = pair(at(&row, "effect"));
    let evidence = mark(at(&row, "evidence"));
    let prefix = mark(at(&row, "step"));
    let (mark, persons) = (mark(at(&row, "mark")), mark(at(&row, "persons")));
    let (mut guarded, mut unnamed) = (Vec::new(), Vec::new());
    for name in colon_names(&text, prefix) {
        let body = step(&text, name, path);
        if ahead(behind(&body, effect.0), effect.1).contains(mark) {
            guarded.push(name);
            if !behind(&body, evidence).contains(persons) {
                unnamed.push(name);
            }
        }
    }
    assert!(
        unnamed.is_empty(),
        "{path}: no {persons:?} in the Evidence of {unnamed:?}"
    );
    let named = string(at(&row, "guarded"));
    assert!(
        guarded.contains(&named),
        "{path}: {mark} steps {guarded:?} lack {named}"
    );
}

fn label(variant: &str) -> String {
    let mut label = String::new();
    for letter in variant.chars() {
        if letter.is_ascii_uppercase() && !label.is_empty() {
            label.push(' ');
        }
        label.push(letter.to_ascii_lowercase());
    }
    label
}

fn family_differences(variants: &[&str], listed: &str, separator: &str) -> Vec<String> {
    let labels: Vec<String> = variants.iter().map(|variant| label(variant)).collect();
    let names: Vec<&str> = listed.split(separator).collect();
    let mut differences = Vec::new();
    for label in &labels {
        let times = names.iter().filter(|name| **name == label).count();
        if times != 1 {
            differences.push(format!("{label} stands {times} times"));
        }
    }
    for name in &names {
        if !labels.iter().any(|label| label == name) {
            differences.push(format!("{name} names no family"));
        }
    }
    differences
}

#[test]
fn a_committed_runbook_names_every_format_family_and_reads_a_sealed_field_in_status_json() {
    let row = words("RB-rollback", FAMILIES, "families");
    let source = string(at(&row, "source"));
    let code = read(source);
    let pattern = string(at(&row, "pattern"));
    let found = classes::compiled(pattern)
        .captures(&code)
        .unwrap_or_else(|| panic!("{source}: no match of the count's pattern"));
    let digits = found
        .get(1)
        .unwrap_or_else(|| panic!("{source}: the pattern {pattern} holds no group 1"));
    let count =
        python::decimal(digits.as_str()).unwrap_or_else(|error| panic!("{source}: {error}"));
    let all = region_text(&code, at(&row, "all"), source);
    let variants: Vec<&str> = (all.split(','))
        .map(str::trim)
        .filter(|variant| !variant.is_empty())
        .map(|variant| {
            variant
                .strip_prefix("Self::")
                .unwrap_or_else(|| panic!("{source}: {variant} is no variant of the list"))
        })
        .collect();
    assert_eq!(Integer::from(variants.len()), count, "{source}: {all}");
    let path = string(at(&row, "document"));
    let families = region_text(&read(path), at(&row, "region"), path);
    let separator = mark(at(&row, "separator"));
    assert_eq!(
        family_differences(&variants, &families, separator),
        [""; 0],
        "{path}: {families}"
    );
    let (first, last) = (label(variants[0]), label(variants[variants.len() - 1]));
    let retired = families.replace(&last, "status");
    assert_ne!(retired, families);
    assert_eq!(
        family_differences(&variants, &retired, separator),
        [
            format!("{last} stands 0 times"),
            "status names no family".to_owned()
        ]
    );
    let doubled = families.replace(&last, &first);
    assert_eq!(
        family_differences(&variants, &doubled, separator),
        [
            format!("{first} stands 2 times"),
            format!("{last} stands 0 times")
        ]
    );
}

#[test]
fn a_committed_fire_drill_injects_each_control_in_a_window_of_its_own_after_the_earlier_alarms_cleared()
 {
    let row = words("runbooks", DRILL, "prerequisites");
    let path = string(at(&row, "document"));
    let text = String::from_utf8(pinned(path)).unwrap_or_else(|_| panic!("{path}: no UTF-8"));
    let length = match region(&text, at(&row, "region"), path) {
        Region::Text(text) => Some(text.chars().count()),
        Region::Value(value) => python::len(&value),
    };
    let id = string(at(&row, "id"));
    let asked = readiness::GAMEDAY_PREREQUISITES
        .iter()
        .find(|(name, _)| *name == id)
        .unwrap_or_else(|| panic!("no count of prerequisites for {id}"))
        .1;
    assert_eq!(
        length.and_then(|length| u64::try_from(length).ok()),
        Some(asked),
        "{path}: {id}"
    );
}

fn pinned(path: &str) -> Vec<u8> {
    readiness::optional_file(&top(), path, readiness::INPUT_LIMIT)
        .unwrap_or_else(|refusal| panic!("{path}: {refusal}"))
        .unwrap_or_else(|| panic!("{path}: absent"))
}

fn entries(index: &str) -> Vec<Value> {
    readiness::read_index(Some(&pinned(index)))
        .unwrap_or_else(|refusal| panic!("{index}: read_index refuses: {refusal}"))
        .0
}

fn is_text(value: &Value, wanted: &str) -> bool {
    matches!(value, Value::String(text) if *text == wanted)
}

fn hashed(value: &Value) -> &Value {
    match value {
        Value::Array(_) | Value::Object(_) => panic!("{} is unhashable", json::line(value)),
        _ => value,
    }
}

fn anchors_action(entry: &Value, path: &str, symbol: &str) -> bool {
    let mut anchored = false;
    for action in items(at(entry, "actions")) {
        let (found, named) = (hashed(at(action, "path")), hashed(at(action, "symbol")));
        anchored |= is_text(found, path) && is_text(named, symbol);
    }
    anchored
}

#[test]
fn a_committed_entry_anchors_the_command_function_its_runbook_sends_a_gate_command_through() {
    let row = words("runbooks", SENDERS, "senders");
    let mark = mark(at(&row, "mark"));
    let indexed = entries(string(at(&row, "index")));
    let senders: Vec<&Value> = indexed
        .iter()
        .filter(|entry| read(string(at(entry, "file"))).contains(mark))
        .collect();
    let id = string(at(&row, "id"));
    let ids: Vec<&Value> = senders.iter().map(|entry| at(entry, "id")).collect();
    assert!(
        ids.iter().any(|found| is_text(found, id)),
        "{id} sends no {mark}"
    );
    let (path, symbol) = (string(at(&row, "path")), string(at(&row, "symbol")));
    let unanchored: Vec<String> = senders
        .iter()
        .filter(|entry| !anchors_action(entry, path, symbol))
        .map(|entry| json::line(at(entry, "id")))
        .collect();
    assert!(
        unanchored.is_empty(),
        "{unanchored:?} anchor no ({path}, {symbol})"
    );
}

#[test]
fn a_committed_rollback_proves_the_authorization_past_the_actuation_clock_of_the_tick_that_takes_it()
 {
    let row = words("RB-rollback", CLOCK, "anchored");
    let id = string(at(&row, "id"));
    let (path, symbol) = (string(at(&row, "path")), string(at(&row, "symbol")));
    let mut anchored = false;
    for entry in entries(string(at(&row, "index"))) {
        if is_text(at(&entry, "id"), id) {
            anchored |= anchors_action(&entry, path, symbol);
        }
    }
    assert!(anchored, "no action of {id} is ({path}, {symbol})");
}

#[test]
fn a_committed_wave_and_the_gates_docs_end_a_halt_by_a_rollback_the_gate_installs() {
    let row = words("RB-wave", DOCS, "docs");
    let source = string(at(&row, "source"));
    let marker = mark(at(&row, "marker"));
    let source_text = written(source).unwrap_or_else(|failure| panic!("{source}: {failure}"));
    let text_lines = lines(&source_text);
    let docs: Vec<&str> = text_lines
        .iter()
        .filter_map(|line| text::strip_str(line).strip_prefix(marker))
        .map(text::strip_str)
        .collect();
    let docs = docs.join(" ");
    for mark in marks(at(&row, "in")) {
        assert!(docs.contains(mark), "{source}: the docs lack {mark:?}");
    }
    for mark in marks(at(&row, "out")) {
        assert!(!docs.contains(mark), "{source}: the docs hold {mark:?}");
    }
}

#[test]
fn a_committed_store_hold_names_a_source_outside_the_report_for_a_denied_write_alone() {
    let row = words("RB-blocker", STORE, "store route");
    let catalog = parsed(string(at(&row, "document")));
    let route = at(&row, "route");
    let mut store = BTreeMap::new();
    for alarm in items(at(&catalog, "rows")) {
        if python::equal(at(alarm, "route"), route) {
            let fields = (at(alarm, "source").clone(), at(alarm, "signal").clone());
            store.insert(string(at(alarm, "id")).to_owned(), fields);
        }
    }
    let (report, status) = (at(&row, "report"), at(&row, "status"));
    let prefix = mark(at(&row, "prefix"));
    let (mut reports, mut sources, mut signals) = (Vec::new(), BTreeSet::new(), Object::new());
    for (name, (source, signal)) in &store {
        sources.insert(json::line(source));
        if python::equal(source, report) {
            reports.push(name.as_str());
            let read = string(signal);
            assert!(read.starts_with(prefix), "{name}: {read}");
        }
        if python::equal(source, status) {
            signals.insert(name.as_str(), signal.clone());
        }
    }
    assert_eq!(reports, strings(at(&row, "report ids")));
    let asked: BTreeSet<String> = items(at(&row, "sources")).iter().map(json::line).collect();
    assert_eq!(sources, asked);
    let signals = Value::Object(signals);
    assert!(
        python::equal(&signals, at(&row, "status signals")),
        "the status rows read {}",
        json::line(&signals)
    );
}

fn name_pattern(name: &str) -> regex::Regex {
    assert!(
        !name.is_empty() && name.chars().all(classes::is_word),
        "the name {name:?} holds a character outside a word"
    );
    classes::compiled(name)
}

fn uses_of(code: &str, pattern: &regex::Regex) -> usize {
    classes::bounded_iter(pattern, code).count()
}

fn key(text: &Text) -> &str {
    text.to_str()
        .unwrap_or_else(|| panic!("{} holds a lone surrogate", text.repr()))
}

/// `files` returns, sorted, each path below `root` whose name ends with `suffix` and lacks `skip`.
/// It starts at `root` and prunes a child directory whose name contains `skip` or whose path equals
/// `held`. `files` queues `root` unconditionally and tests `skip` on each entry's own name, so the
/// test covers each component below `root`. `files` compares `suffix` with the raw name bytes. It
/// skips an entry whose name fails UTF-8 conversion if the entry is no directory and the name lacks
/// `suffix`.
///
/// # Errors
///
/// `files` returns an error for a directory that does not list, for a name that fails UTF-8
/// conversion and ends with `suffix` or names a directory, and for a file-type error other than
/// `NotFound`.
fn files(root: &str, suffix: &str, skip: &str, held: Option<&str>) -> Result<Vec<String>, String> {
    let (mut found, mut open) = (Vec::new(), vec![root.to_owned()]);
    while let Some(directory) = open.pop() {
        let listing = fs::read_dir(top().join(&directory))
            .map_err(|error| format!("{directory}: the directory does not list: {error}"))?;
        for entry in listing {
            let entry =
                entry.map_err(|error| format!("{directory}: an entry does not list: {error}"))?;
            let raw = entry.file_name();
            let enters = match entry.file_type() {
                Ok(kind) => kind.is_dir(),
                Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                Err(error) => return Err(format!("{directory}: {raw:?}: no type: {error}")),
            };
            let ends = raw.as_bytes().ends_with(suffix.as_bytes());
            let name = match raw.into_string() {
                Ok(name) => name,
                Err(raw) if ends || enters => {
                    return Err(format!("{directory}: the name {raw:?} is no UTF-8"));
                }
                Err(_) => continue,
            };
            let path = format!("{directory}/{name}");
            let kept = !name.contains(skip);
            if ends && kept {
                found.push(path.clone());
            }
            if enters && kept && held != Some(path.as_str()) {
                open.push(path);
            }
        }
    }
    found.sort_unstable();
    Ok(found)
}

/// `sources` returns the paths of [`files`] if every component of `root` lacks `skip`, and an empty
/// list if one holds it. A returned path then lacks `skip` in each of its components.
fn sources(
    root: &str,
    suffix: &str,
    skip: &str,
    held: Option<&str>,
) -> Result<Vec<String>, String> {
    if root.split('/').any(|part| part.contains(skip)) {
        return Ok(Vec::new());
    }
    files(root, suffix, skip, held)
}

/// `scratch_below_top` returns the test executable's scratch root relative to the checkout's top,
/// or `None` if the scratch root lies outside the checkout. Cases of the executable create and
/// remove trees under that root while a walk of the checkout runs.
fn scratch_below_top() -> Option<String> {
    let resolved = |path: &Path| {
        path.canonicalize()
            .unwrap_or_else(|error| panic!("{}: no resolved path: {error}", path.display()))
    };
    let scratch = resolved(scratch_root());
    let below = scratch.strip_prefix(resolved(&top())).ok()?;
    let below = below
        .to_str()
        .unwrap_or_else(|| panic!("{}: the path is no UTF-8", below.display()));
    Some(below.to_owned())
}

fn counts(value: &Value) -> BTreeMap<String, usize> {
    match value {
        Value::Object(object) => object
            .iter()
            .map(|(name, count)| (key(name).to_owned(), number(count)))
            .collect(),
        _ => panic!("{} is no object", json::line(value)),
    }
}

#[test]
fn a_committed_activation_waits_for_a_retirement_that_proves_its_volume_is_its_shards() {
    retire_steps();
    retire_sweep();
    retire_codes();
    retire_uses();
}

fn retire_steps() {
    let steps = words("RB-activation", RETIRE, "steps");
    let path = string(at(&steps, "document"));
    let text = read(path);
    let names = word_names(&text, string(at(&steps, "step")));
    assert_eq!(names, strings(at(&steps, "steps")), "{path}");
}

fn retire_sweep() {
    let sweep = words("RB-activation", RETIRE, "sweep");
    let drives = classes::compiled(string(at(&sweep, "drives")));
    let (action, blocked) = (pair(at(&sweep, "action")), mark(at(&sweep, "blocked")));
    let (skip, prefix) = (mark(at(&sweep, "skip")), mark(at(&sweep, "step")));
    let index = parsed(string(at(&sweep, "index")));
    let indexed: BTreeSet<&str> = items(at(&index, "entries"))
        .iter()
        .map(|entry| string(at(entry, "file")))
        .collect();
    let mut acts = Vec::new();
    for file in indexed {
        if file.ends_with(skip) {
            continue;
        }
        let text = read(file);
        let name = file.rsplit('/').next().unwrap_or(file);
        for (number, found) in walk(&text, prefix) {
            let act = ahead(behind(found, action.0), action.1);
            if drives.is_match(act) {
                acts.push((name.to_owned(), number.to_owned(), act.contains(blocked)));
            }
        }
    }
    let asked: Vec<(String, String, bool)> = items(at(&sweep, "acts"))
        .iter()
        .map(|act| match items(act) {
            [file, number, Value::Bool(held)] => {
                (string(file).to_owned(), string(number).to_owned(), *held)
            }
            _ => panic!("{} is no act", json::line(act)),
        })
        .collect();
    assert_eq!(acts, asked);
    let path = string(at(&sweep, "document"));
    let field = region_text(&read(path), at(&sweep, "region"), path);
    let stem = mark(at(&sweep, "stem"));
    let [open, named, target, slug, tail] = marks(at(&sweep, "link"))[..] else {
        panic!(
            "{} is no link of five parts",
            json::line(at(&sweep, "link"))
        );
    };
    for (file, number, _) in &acts {
        let shown = file.strip_suffix(stem).unwrap_or(file);
        let link = format!("{open}{shown}{named}{number}{target}{file}{slug}{number}{tail}");
        assert!(field.contains(&link), "{path}: no {link:?}");
    }
    for spelling in marks(at(&sweep, "spellings")) {
        assert!(
            drives.is_match(spelling),
            "the sweep's pattern misses {spelling}"
        );
    }
}

fn retire_codes() {
    let code = words("RB-activation", RETIRE, "code");
    let marker = mark(at(&code, "marker"));
    counted(at(&code, "counts"), &|source| {
        let code = flat(source).unwrap_or_else(|failure| panic!("{source}: {failure}"));
        Box::new(move |mark| code.count(mark))
    });
    counted(at(&code, "docs"), &|source| {
        let text = written(source).unwrap_or_else(|failure| panic!("{source}: {failure}"));
        let text = joined(&text.replace(marker, " "));
        Box::new(move |mark| text.matches(mark).count())
    });
}

type Places = Box<dyn Fn(&str) -> usize>;

fn counted(sources: &Value, places: &dyn Fn(&str) -> Places) {
    let Value::Object(sources) = sources else {
        panic!("the counts are no object");
    };
    assert!(!sources.is_empty(), "the counts name no source");
    for (source, codes) in sources.iter() {
        let source = key(source);
        let places = places(source);
        let asked = counts(codes);
        assert!(!asked.is_empty(), "{source}: no code is counted");
        for (code, asked) in asked {
            assert!(!code.is_empty(), "{source}: an empty code");
            assert_eq!(places(code.as_str()), asked, "{source}: {code:?}");
        }
    }
}

fn retire_uses() {
    let uses = words("RB-activation", RETIRE, "uses");
    let comment = mark(at(&uses, "comment"));
    let Value::Object(names) = at(&uses, "uses") else {
        panic!("the uses are no object");
    };
    assert!(!names.is_empty(), "the uses name no name");
    let patterns: Vec<(&str, regex::Regex)> = names
        .iter()
        .map(|(name, _)| (key(name), name_pattern(key(name))))
        .collect();
    let mut found = vec![BTreeMap::new(); patterns.len()];
    let scratch = scratch_below_top();
    let sources = sources(
        mark(at(&uses, "root")),
        mark(at(&uses, "suffix")),
        mark(at(&uses, "skip")),
        scratch.as_deref(),
    )
    .unwrap_or_else(|failure| panic!("{failure}"));
    for file in sources {
        let text_lines = lines(&read(&file));
        let code: Vec<&str> = text_lines
            .iter()
            .map(String::as_str)
            .filter(|line| !text::strip_str(line).starts_with(comment))
            .collect();
        let code = code.join("\n");
        for ((_, pattern), counted) in patterns.iter().zip(&mut found) {
            let count = uses_of(&code, pattern);
            if count > 0 {
                counted.insert(file.clone(), count);
            }
        }
    }
    for (((name, _), counted), (_, asked)) in patterns.iter().zip(found).zip(names.iter()) {
        assert_eq!(counted, counts(asked), "the uses of {name}");
    }
}

/// `decided` returns the `(number, title)` of each step heading of the hand row's document with that
/// document's text, after it checks that the steps are numbered from 1 and the last one's title is the
/// hand row's `last`.
fn decided(words: &Value) -> (Vec<(String, String)>, String) {
    let path = string(at(words, "document"));
    let text = read(path);
    let pattern = string(at(words, "steps"));
    let steps: Vec<(String, String)> = classes::compiled(pattern)
        .captures_iter(&text)
        .map(|found| {
            let group = |index: usize| {
                found.get(index).map_or_else(
                    || panic!("{path}: the pattern {pattern} gives no group {index}"),
                    |part| part.as_str().to_owned(),
                )
            };
            (group(1), group(2))
        })
        .collect();
    let last = string(at(words, "last"));
    assert!(
        steps.last().is_some_and(|(_, title)| title == last),
        "{path}: {steps:?}"
    );
    let numbers: Vec<Integer> = steps
        .iter()
        .map(|(number, _)| {
            python::decimal(number).unwrap_or_else(|error| panic!("{path}: {error}"))
        })
        .collect();
    let asked: Vec<Integer> = (1..=steps.len()).map(Integer::from).collect();
    assert_eq!(numbers, asked, "{path}: {steps:?}");
    (steps, text)
}

fn anchored(words: &Value) {
    let path = string(at(words, "document"));
    let anchor = string(at(words, "anchor"));
    assert!(
        readiness::anchors(&read(path)).contains(anchor),
        "{path}: no anchor {anchor}"
    );
}

fn roll_fields(words: &Value) {
    let path = string(at(words, "document"));
    let mut fields: Vec<String> = match region(&read(path), at(words, "region"), path) {
        Region::Value(Value::Object(object)) => object
            .iter()
            .map(|(name, _)| key(name).to_owned())
            .collect(),
        Region::Value(Value::Array(items)) => {
            items.iter().map(|item| string(item).to_owned()).collect()
        }
        region => panic!("{path}: the region {region:?} is no object or list"),
    };
    fields.retain(|field| field.contains(mark(at(words, "holding"))));
    fields.sort_unstable();
    assert_eq!(fields, strings(at(words, "keys")), "{path}");
}

#[test]
fn a_committed_activation_asks_all_four_builders_of_every_owner_and_no_sequence_arena_of_every_host()
 {
    builders_decide();
    anchored(&words("RB-activation", BUILDERS, "anchor"));
    worded(&words("RB-activation", BUILDERS, "named"));
    worded(&words("RB-activation", BUILDERS, "link names"));
}

fn builders_decide() {
    let decide = words("RB-activation", BUILDERS, "decide");
    let path = string(at(&decide, "document"));
    let (steps, text) = decided(&decide);
    let last = steps.len();
    let flat = joined(&text);
    let asked = items(at(&decide, "marks"));
    assert!(!asked.is_empty(), "{path}: the hand row holds no mark");
    for mark in asked {
        let [head, back, tail] = items(mark) else {
            panic!("{} is no mark of three parts", json::line(mark));
        };
        let place = last
            .checked_sub(number(back))
            .unwrap_or_else(|| panic!("{path}: {last} steps"));
        let mark = format!("{}{place}{}", string(head), string(tail));
        assert!(flat.contains(&mark), "{path}: no {mark:?}");
    }
    let effect = mark(at(&decide, "ahead"));
    for number in 1..last {
        let body = step(&text, &number.to_string(), path);
        assert!(
            body.contains(effect),
            "{path}: step {number} lacks {effect:?}"
        );
    }
}

/// Whether `line` holds `word` between two characters that are no letter, digit or underscore, the
/// line's ends counting as such a character.
fn bounded(line: &str, word: &str) -> bool {
    let inner = |each: char| each.is_alphanumeric() || each == '_';
    line.match_indices(word).any(|(at, found)| {
        let ahead = line[..at].chars().next_back();
        let behind = line[at + found.len()..].chars().next();
        !ahead.is_some_and(inner) && !behind.is_some_and(inner)
    })
}

/// The hand row `words` lists every line of code that names one of its `words`: each line of the files
/// of `directory` whose names start with `prefix` and end with `suffix`, the names that end with `skip`
/// left out, that holds one of `words` as [`bounded`] reads it and, where `with` holds a mark, one of
/// those marks too, and that does not start with `comment` behind its indentation. Those lines, each
/// with its file's name and without the space around it, equal `lines` in the order of the file names
/// and of the lines.
fn worded(words: &Value) {
    let directory = string(at(words, "directory"));
    let (prefix, suffix) = (string(at(words, "prefix")), mark(at(words, "suffix")));
    let (skip, comment) = (mark(at(words, "skip")), mark(at(words, "comment")));
    let named = marks(at(words, "words"));
    let with = strings(at(words, "with"));
    let mut found = Vec::new();
    for name in listed(directory, suffix).unwrap_or_else(|failure| panic!("{failure}")) {
        if !name.starts_with(prefix) || name.ends_with(skip) {
            continue;
        }
        for line in lines(&read(&format!("{directory}/{name}"))) {
            let stripped = text::strip_str(&line);
            let names = named.iter().any(|word| bounded(&line, word));
            let holds = with.is_empty() || with.iter().any(|mark| line.contains(mark));
            if names && holds && !stripped.starts_with(comment) {
                found.push((name.clone(), stripped.to_owned()));
            }
        }
    }
    let asked: Vec<(String, String)> = items(at(words, "lines"))
        .iter()
        .map(|pair| match strings(pair)[..] {
            [file, line] => (file.to_owned(), line.to_owned()),
            _ => panic!("{} is no pair", json::line(pair)),
        })
        .collect();
    assert!(!asked.is_empty(), "{directory}: the hand row lists no line");
    assert_eq!(found, asked, "{directory}");
}

#[test]
fn a_committed_activation_blocks_on_the_rollout_of_a_report_schema_change() {
    let schema = words("RB-activation", SCHEMA, "schema step");
    let path = string(at(&schema, "document"));
    let (steps, _) = decided(&schema);
    let named: BTreeMap<&str, &str> = steps
        .iter()
        .map(|(number, title)| (title.as_str(), number.as_str()))
        .collect();
    let title = string(at(&schema, "title"));
    let number = named.get(title).copied();
    let earlier: Vec<String> = (1..steps.len()).map(|at| at.to_string()).collect();
    assert!(
        number.is_some_and(|number| earlier.iter().any(|at| at == number)),
        "{path}: {title:?} is step {number:?} of {}",
        steps.len()
    );
    assert_eq!(
        number,
        Some(string(at(&schema, "step"))),
        "{path}: {title:?}"
    );
}

#[test]
fn a_committed_deploy_guide_reads_roll_due_as_a_bound_that_only_capturing_and_rolling_duties_end() {
    let gone = words("runbooks", DEPLOY, "gone");
    let path = string(at(&gone, "document"));
    let text = read(path);
    let numbers = items(at(&gone, "cells"));
    assert!(!numbers.is_empty(), "{path}: the hand row names no cell");
    let cells: Vec<String> = numbers
        .iter()
        .map(|cell| {
            let mut cut = Object::new();
            cut.insert("cells", at(&gone, "id").clone());
            cut.insert("cell", cell.clone());
            region_text(&text, &Value::Array(vec![Value::Object(cut)]), path)
        })
        .collect();
    let cells = cells.join(" ");
    for mark in marks(at(&gone, "out")) {
        assert!(!cells.contains(mark), "{path}: the row holds {mark:?}");
    }
    anchored(&words("runbooks", DEPLOY, "anchor"));
    anchored(&words("runbooks", DEPLOY, "blocker anchor"));
    worded(&words("runbooks", DEPLOY, "phased"));
    roll_fields(&words("runbooks", DEPLOY, "roll fields"));
}

#[test]
fn a_committed_recovery_guide_gives_no_roll_and_no_publication_to_an_owner_with_no_capture_policy()
{
    anchored(&words("runbooks", RECOVERY, "anchor"));
}

#[test]
fn a_committed_wave_runbook_names_the_owner_whose_roll_refusal_does_not_clear_by_itself() {
    roll_fields(&words("RB-wave", ROLL, "roll fields"));
    anchored(&words("RB-wave", ROLL, "anchor"));
}

/// The words from the first step's heading to the next section. The steps of a runbook stand in one section, so a step
/// behind that section is refused: its words would escape the count.
fn steps_words(text: &str) -> Result<usize, String> {
    let (mut inside, mut closed, mut count) = (false, false, 0);
    for (_, line, block) in readiness::blocked(text) {
        if block.is_none() {
            closed |= inside && line.starts_with("## ");
            let opens = line
                .strip_prefix("### Step ")
                .is_some_and(|rest| word_length(rest) > 0);
            if opens && closed {
                return Err(format!("a step stands behind the steps' section: {line}"));
            }
            inside |= opens;
        }
        if inside && !closed {
            count += line.split_whitespace().count();
        }
    }
    if inside {
        Ok(count)
    } else {
        Err("no line opens a step".to_owned())
    }
}

#[test]
fn the_count_of_a_runbook_s_steps_takes_each_line_from_the_first_step_to_the_next_section() {
    let plain = "# T\n\n## What the code does\n\nx y\n\n### Step 1: a\n\n- **Action:** one two three\n\n\
                 ### Step 2: b\n\nfour five\n\n## Rehearsal\n\nsix\n";
    assert_eq!(steps_words(plain), Ok(15));
    let fenced = plain.replace(
        "four five",
        "```sh\n# a comment\n## no section\nrun it\n```",
    );
    assert_eq!(steps_words(&fenced), Ok(23));
    let headed = plain.replace("four five", "four five\n\n### Notes\n\nseven");
    assert_eq!(steps_words(&headed), Ok(18));
    assert!(steps_words("# T\n\n## What the code does\n\nx y\n").is_err());
    let split = plain.replace("### Step 2: b", "## Recovery\n\nw\n\n### Step 2: b");
    let refused = steps_words(&split).unwrap_err();
    assert!(refused.ends_with("### Step 2: b"), "{refused}");
}

#[test]
fn a_committed_rollout_runbook_holds_its_steps_to_a_bound_of_words() {
    for label in ["RB-wave", "RB-rollback", "RB-emergency-stop"] {
        let row = words("RB-wave", STEPS, label);
        let path = string(at(&row, "document"));
        let text = read(path);
        let count = steps_words(&text).unwrap_or_else(|refused| panic!("{path}: {refused}"));
        let bound = number(at(&row, "words"));
        assert!(
            count <= bound,
            "{path}: the steps hold {count} words, above the bound of {bound}: a rule for the deploy \
             controller stands in docs/agents/deploy-controller.md, and a statement of what the code \
             does stands under the runbook's heading \"The code at step\""
        );
    }
}

/// Each `in` mark of the hand row `written` must occur as a substring of the serialized document;
/// a match can span JSON token boundaries.
#[test]
fn a_committed_deploy_guide_reads_the_named_standby_behind_a_protected_row_from_a_waiting_entry() {
    let written = words("runbooks", NAMED, "written");
    let path = string(at(&written, "document"));
    let line = json::line(&parsed(path));
    for mark in marks(at(&written, "in")) {
        assert!(line.contains(mark), "{path}: the document lacks {mark:?}");
    }
}

/// Each blocked-read row in RB-activation cites a marked line within the named step or header row, and within the
/// named check where the row names one check; the cited lines and the hand row's `others` together account for each
/// mark exactly once.
#[test]
fn a_committed_activation_lists_each_blocked_read_ahead_of_step_1_and_numbers_step_12_s_checks() {
    let words = words("RB-activation", BLOCKED, "marks");
    let path = string(at(&words, "document"));
    let text = read(path);
    let (mark, head) = (string(at(&words, "mark")), string(at(&words, "head")));
    let lines: Vec<&str> = text.split('\n').collect();
    let start = lines
        .iter()
        .position(|line| *line == head)
        .unwrap_or_else(|| panic!("{path} holds no line {head:?}"));
    let first_step = lines
        .iter()
        .position(|line| line.starts_with("### Step 1: "))
        .unwrap_or_else(|| panic!("{path} holds no step 1"));
    let marked = |held: usize, place: &str, row: &str| {
        let line = held
            .checked_sub(1)
            .and_then(|at| lines.get(at))
            .unwrap_or_else(|| panic!("{path}: {row} names a line the file lacks"));
        assert!(
            line.contains(mark),
            "{path}: line {held} holds no mark, as {row} says"
        );
        let within = match place.strip_prefix("Step ") {
            Some(number) => lines[..held]
                .iter()
                .rev()
                .find(|line| line.starts_with('#'))
                .is_some_and(|heading| heading.starts_with(&format!("### Step {number}: "))),
            None if place == "Ahead of step 1" => held <= first_step && !line.starts_with('|'),
            None => line.starts_with(&format!("| {place} | ")),
        };
        assert!(
            within,
            "{path}: line {held} stands outside {place}, as {row} says"
        );
    };
    let mut cited = Vec::new();
    for row in lines[start + 2..]
        .iter()
        .take_while(|line| line.starts_with("| "))
    {
        let cells: Vec<&str> = row.trim_matches('|').split(" | ").map(str::trim).collect();
        let [_, step, at_line, read] = cells[..] else {
            panic!("{path}: the row {row:?} holds no four cells");
        };
        let held: usize = at_line
            .parse()
            .unwrap_or_else(|_| panic!("{path}: the row {row:?} names no line"));
        marked(held, step, &format!("the row {row:?}"));
        if let Some(check) = read
            .strip_suffix(')')
            .and_then(|read| read.rsplit_once("(check "))
            .map(|(_, check)| check)
        {
            let opening = format!("  - {check} ");
            let item = lines[..held]
                .iter()
                .rev()
                .find(|line| line.starts_with("  - 12.") || line.starts_with("- **"))
                .is_some_and(|line| line.starts_with(&opening));
            assert!(
                item,
                "{path}: line {held} stands outside check {check}, as the row {row:?} says"
            );
        }
        cited.push(held);
    }
    for other in items(at(&words, "others")) {
        let [place, held] = items(other) else {
            panic!("{path}: {} is no place and line", json::line(other));
        };
        let held = number(held);
        marked(
            held,
            string(place),
            &format!("the hand row's other {}", json::line(other)),
        );
        cited.push(held);
    }
    cited.sort_unstable();
    let every: Vec<usize> = lines
        .iter()
        .enumerate()
        .flat_map(|(at, line)| std::iter::repeat_n(at + 1, line.matches(mark).count()))
        .collect();
    assert_eq!(
        cited, every,
        "{path}: the lines the table and the hand row name against the lines of every mark"
    );
}
