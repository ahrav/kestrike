#![cfg(target_os = "linux")]
//! Hand cases of the runbook word tables under `readiness_words/tables/`: the activation, blocker,
//! wave, rollback, emergency-stop, correlated-hold, control-plane and store runbooks. Each case reads
//! the words it compares from a hand row of its case's table and checks a rule over every step,
//! entry, file or alarm row.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use kestrike_tools::classes;
use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::python;
use kestrike_tools::readiness::{self, Effect};
use kestrike_tools::text::{self, Text};

use crate::readiness_words::{Region, cut, document, hand, hand_rows, table, top};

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
const BUILDERS: &str = "a_committed_activation_asks_all_three_builders_of_every_owner_and_no_sequence_arena_of_every_host";
const SCHEMA: &str = "a_committed_activation_blocks_on_the_rollout_of_a_report_schema_change";
const STORE: &str =
    "a_committed_store_hold_names_a_source_outside_the_report_for_a_denied_write_alone";
const FAMILIES: &str =
    "a_committed_runbook_names_every_format_family_and_blocks_a_read_of_the_sealed_status";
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

/// The `(table, case, label)` of each hand row that a case of this module reads through [`words`].
const READ: [(&str, &str, &str); 23] = [
    ("RB-activation", RETIRE, "sweep"),
    ("RB-activation", RETIRE, "steps"),
    ("RB-activation", RETIRE, "code"),
    ("RB-activation", RETIRE, "uses"),
    ("RB-activation", BUILDERS, "decide"),
    ("RB-activation", BUILDERS, "anchor"),
    ("RB-activation", BUILDERS, "named"),
    ("RB-activation", SCHEMA, "schema step"),
    ("RB-blocker", STORE, "store route"),
    ("RB-rollback", FAMILIES, "families"),
    ("RB-rollback", CLOCK, "anchored"),
    ("RB-wave", DOCS, "docs"),
    ("RB-wave", ROLL, "roll fields"),
    ("RB-wave", ROLL, "anchor"),
    ("runbooks", EFFECTS, "effects"),
    ("runbooks", CITES, "citations"),
    ("runbooks", PERSONS, "two persons"),
    ("runbooks", DRILL, "prerequisites"),
    ("runbooks", SENDERS, "senders"),
    ("runbooks", DEPLOY, "gone"),
    ("runbooks", DEPLOY, "anchor"),
    ("runbooks", DEPLOY, "roll fields"),
    ("runbooks", RECOVERY, "anchor"),
];

/// `words` is the `words` of the hand row `label` of `case` in `tables/<name>.json`.
///
/// # Panics
///
/// `words` panics on the reader's refusal or where `(name, case, label)` is missing from [`READ`].
fn words(name: &str, case: &str, label: &str) -> Value {
    assert!(
        READ.contains(&(name, case, label)),
        "the hand row ({name}, {case}, {label}) stands in no line of READ"
    );
    let table = table(name).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    hand(&table, case, label)
        .unwrap_or_else(|refused| panic!("tables/{name}.json: {refused}"))
        .clone()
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
    for &start in &starts {
        let Some(rest) = text[start..].strip_prefix(prefix) else {
            continue;
        };
        let length = word_length(rest);
        let Some(feed) = text[start..].find('\n') else {
            continue;
        };
        if start < resume || length == 0 {
            continue;
        }
        let body = start + feed + 1;
        let end = starts
            .iter()
            .copied()
            .find(|&at| at >= body && text[at..].starts_with('#'))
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

/// `listed` returns the entry names of `directory`, a path from the tree's top, in byte order.
fn listed(directory: &str) -> Vec<String> {
    let path = top().join(directory);
    let mut names: Vec<String> = fs::read_dir(&path)
        .unwrap_or_else(|error| panic!("{directory}: the directory does not list: {error}"))
        .map(|entry| {
            let entry = entry
                .unwrap_or_else(|error| panic!("{directory}: an entry does not list: {error}"));
            entry
                .file_name()
                .into_string()
                .unwrap_or_else(|name| panic!("{directory}: the name {name:?} is no UTF-8"))
        })
        .collect();
    names.sort_unstable();
    names
}

/// The expected values come from the self-test's patterns `^### Step (\w+)[^\n]*\n.*?(?=^#|\Z)`
/// (`finditer`), `^### Step ([^:\n]+): ` and `^### Step (\w+): ` (`findall`, `re.M`) over the same
/// text under `python3 -I` (Python 3.9.25).
#[test]
fn the_step_walks_find_the_steps_a_heading_pattern_finds() {
    let text = "### Step 1: One\nalpha\n#### Sub\nbeta\n### Step 2b: Two\n## Section\n### Step : none\n\
                gamma\n### Step \u{e9}3 (x): Three\ndelta\n### Step 4: tail";
    assert_eq!(
        walk(text, "### Step "),
        [
            ("1", "### Step 1: One\nalpha\n"),
            ("2b", "### Step 2b: Two\n"),
            ("\u{e9}3", "### Step \u{e9}3 (x): Three\ndelta\n"),
        ]
    );
    assert_eq!(
        colon_names(text, "### Step "),
        ["1", "2b", "\u{e9}3 (x)", "4"]
    );
    assert_eq!(word_names(text, "### Step "), ["1", "2b", "4"]);
}

#[test]
fn every_hand_row_of_the_tables_is_read_by_a_case() {
    let mut rows = Vec::new();
    for name in TABLES {
        let table = table(name).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
        rows.extend(
            hand_rows(&table)
                .into_iter()
                .map(|(case, label)| (name.to_owned(), case.to_owned(), label.to_owned())),
        );
    }
    let read: Vec<(String, String, String)> = READ
        .iter()
        .map(|&(name, case, label)| (name.to_owned(), case.to_owned(), label.to_owned()))
        .collect();
    assert_eq!(rows, read);
}

#[test]
fn every_committed_runbook_states_its_effect_in_the_header_table_under_its_title() {
    let words = words("runbooks", EFFECTS, "effects");
    let index = parsed(string(at(&words, "index")));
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
    let counts = at(&words, "counts");
    let count = |wanted: Effect| {
        stated
            .values()
            .filter(|&&effect| effect == Some(wanted))
            .count()
    };
    assert_eq!(
        (count(Effect::Mild), count(Effect::Risky)),
        (number(at(counts, "mild")), number(at(counts, "risky")))
    );
}

#[test]
fn a_committed_runbook_cites_a_source_by_its_symbol_and_never_by_a_line_number() {
    let words = words("runbooks", CITES, "citations");
    let directory = string(at(&words, "directory"));
    let word = classes::WORD.trim_start_matches('[').trim_end_matches(']');
    let pattern = classes::compiled(&string(at(&words, "pattern")).replace(r"\w", word));
    let mut cited = BTreeMap::new();
    for name in listed(directory) {
        if !name.ends_with(string(at(&words, "suffix"))) {
            continue;
        }
        let text = read(&format!("{directory}/{name}"));
        let lines: Vec<String> = pattern
            .find_iter(&text)
            .map(|found| found.as_str().to_owned())
            .collect();
        cited.insert(name, lines);
    }
    let read = string(at(&words, "read"));
    assert!(cited.contains_key(read), "{directory}: {read} is not read");
    cited.retain(|_, lines| !lines.is_empty());
    assert!(cited.is_empty(), "line citations: {cited:?}");
}

#[test]
fn a_committed_control_plane_runbook_names_both_persons_of_each_two_person_step() {
    let words = words("runbooks", PERSONS, "two persons");
    let path = string(at(&words, "document"));
    let text = read(path);
    let effect = strings(at(&words, "effect"));
    let (mark, persons) = (string(at(&words, "mark")), string(at(&words, "persons")));
    let (mut guarded, mut unnamed) = (Vec::new(), Vec::new());
    for name in colon_names(&text, string(at(&words, "step"))) {
        let step = step(&text, name, path);
        if ahead(behind(&step, effect[0]), effect[1]).contains(mark) {
            guarded.push(name);
            if !behind(&step, string(at(&words, "evidence"))).contains(persons) {
                unnamed.push(name);
            }
        }
    }
    assert!(
        unnamed.is_empty(),
        "{path}: no {persons:?} in the Evidence of {unnamed:?}"
    );
    let named = string(at(&words, "guarded"));
    assert!(
        guarded.contains(&named),
        "{path}: {mark} steps {guarded:?} lack {named}"
    );
}

#[test]
fn a_committed_runbook_names_every_format_family_and_blocks_a_read_of_the_sealed_status() {
    let words = words("RB-rollback", FAMILIES, "families");
    let source = string(at(&words, "source"));
    let code = read(source);
    let found = classes::compiled(string(at(&words, "pattern")))
        .captures(&code)
        .unwrap_or_else(|| panic!("{source}: no match of the count's pattern"));
    let count = python::decimal(&found[1]).unwrap_or_else(|error| panic!("{source}: {error}"));
    let path = string(at(&words, "document"));
    let listed = region_text(&read(path), at(&words, "region"), path);
    let names = listed.split(string(at(&words, "separator"))).count();
    assert_eq!(Integer::from(names), count, "{path}: {listed}");
}

#[test]
fn a_committed_fire_drill_injects_each_control_in_a_window_of_its_own_after_the_earlier_alarms_cleared()
 {
    let words = words("runbooks", DRILL, "prerequisites");
    let path = string(at(&words, "document"));
    let length = match region(&read(path), at(&words, "region"), path) {
        Region::Text(text) => Some(text.chars().count()),
        Region::Value(value) => python::len(&value),
    };
    let id = string(at(&words, "id"));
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

fn entries(index: &str) -> Vec<Value> {
    readiness::read_index(Some(read(index).as_bytes()))
        .unwrap_or_else(|refusal| panic!("{index}: read_index refuses: {refusal}"))
        .0
}

fn is_text(value: &Value, wanted: &str) -> bool {
    matches!(value, Value::String(text) if *text == wanted)
}

fn anchors_action(entry: &Value, path: &str, symbol: &str) -> bool {
    items(at(entry, "actions"))
        .iter()
        .any(|action| is_text(at(action, "path"), path) && is_text(at(action, "symbol"), symbol))
}

#[test]
fn a_committed_entry_anchors_the_command_function_its_runbook_sends_a_gate_command_through() {
    let words = words("runbooks", SENDERS, "senders");
    let mark = string(at(&words, "mark"));
    let entries = entries(string(at(&words, "index")));
    let senders: Vec<&Value> = entries
        .iter()
        .filter(|entry| read(string(at(entry, "file"))).contains(mark))
        .collect();
    let id = string(at(&words, "id"));
    assert!(
        senders.iter().any(|entry| is_text(at(entry, "id"), id)),
        "{id} sends no {mark}"
    );
    let (path, symbol) = (string(at(&words, "path")), string(at(&words, "symbol")));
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
    let words = words("RB-rollback", CLOCK, "anchored");
    let id = string(at(&words, "id"));
    let (path, symbol) = (string(at(&words, "path")), string(at(&words, "symbol")));
    assert!(
        entries(string(at(&words, "index")))
            .iter()
            .filter(|entry| is_text(at(entry, "id"), id))
            .any(|entry| anchors_action(entry, path, symbol)),
        "no action of {id} is ({path}, {symbol})"
    );
}

#[test]
fn a_committed_wave_and_the_gates_docs_end_a_halt_by_a_rollback_the_gate_installs() {
    let words = words("RB-wave", DOCS, "docs");
    let source = string(at(&words, "source"));
    let marker = string(at(&words, "marker"));
    let lines = lines(&read(source));
    let docs: Vec<&str> = lines
        .iter()
        .filter_map(|line| text::strip_str(line).strip_prefix(marker))
        .map(text::strip_str)
        .collect();
    let docs = docs.join(" ");
    for mark in strings(at(&words, "in")) {
        assert!(docs.contains(mark), "{source}: the docs lack {mark:?}");
    }
    for mark in strings(at(&words, "out")) {
        assert!(!docs.contains(mark), "{source}: the docs hold {mark:?}");
    }
}

#[test]
fn a_committed_store_hold_names_a_source_outside_the_report_for_a_denied_write_alone() {
    let words = words("RB-blocker", STORE, "store route");
    let catalog = parsed(string(at(&words, "document")));
    let route = at(&words, "route");
    let mut store = BTreeMap::new();
    for row in items(at(&catalog, "rows")) {
        if python::equal(at(row, "route"), route) {
            let read = (at(row, "source").clone(), at(row, "signal").clone());
            store.insert(string(at(row, "id")).to_owned(), read);
        }
    }
    let (report, status) = (at(&words, "report"), at(&words, "status"));
    let reports: Vec<&str> = store
        .iter()
        .filter(|(_, (source, _))| python::equal(source, report))
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(reports, strings(at(&words, "report ids")));
    let sources: BTreeSet<String> = store
        .values()
        .map(|(source, _)| json::line(source))
        .collect();
    let asked: BTreeSet<String> = items(at(&words, "sources"))
        .iter()
        .map(json::line)
        .collect();
    assert_eq!(sources, asked);
    let prefix = string(at(&words, "prefix"));
    for (name, (source, signal)) in &store {
        if python::equal(source, report) {
            assert!(
                string(signal).starts_with(prefix),
                "{name}: {}",
                json::line(signal)
            );
        }
    }
    let mut signals = Object::new();
    for (name, (source, signal)) in &store {
        if python::equal(source, status) {
            signals.insert(name.as_str(), signal.clone());
        }
    }
    assert!(
        python::equal(
            &Value::Object(signals.clone()),
            at(&words, "status signals")
        ),
        "the status rows read {}",
        json::line(&Value::Object(signals))
    );
}

fn uses_of(code: &str, name: &str) -> usize {
    let (mut count, mut from) = (0, 0);
    while let Some(found) = code[from..].find(name) {
        let (start, end) = (from + found, from + found + name.len());
        let opens = code[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !classes::is_word(c));
        let closes = code[end..]
            .chars()
            .next()
            .is_none_or(|c| !classes::is_word(c));
        if opens && closes {
            count += 1;
            from = end;
        } else {
            from = start + code[start..].chars().next().map_or(1, char::len_utf8);
        }
    }
    count
}

fn files(root: &str, suffix: &str, skip: &str) -> Vec<String> {
    let (mut found, mut open) = (Vec::new(), vec![root.to_owned()]);
    while let Some(directory) = open.pop() {
        for name in listed(&directory) {
            let path = format!("{directory}/{name}");
            let status = fs::symlink_metadata(top().join(&path))
                .unwrap_or_else(|error| panic!("{path}: no status: {error}"));
            if name.ends_with(suffix) && !path.split('/').any(|part| part.contains(skip)) {
                found.push(path.clone());
            }
            if status.is_dir() {
                open.push(path);
            }
        }
    }
    found.sort_unstable();
    found
}

fn counts(value: &Value) -> BTreeMap<String, usize> {
    match value {
        Value::Object(object) => object
            .iter()
            .map(|(key, count)| {
                (
                    string(&Value::String(key.clone())).to_owned(),
                    number(count),
                )
            })
            .collect(),
        _ => panic!("{} is no object", json::line(value)),
    }
}

#[test]
fn a_committed_activation_waits_for_a_retirement_that_proves_its_volume_is_its_shards() {
    let steps = words("RB-activation", RETIRE, "steps");
    let path = string(at(&steps, "document"));
    let text = read(path);
    let names = word_names(&text, string(at(&steps, "step")));
    assert_eq!(names, strings(at(&steps, "steps")), "{path}");

    let sweep = words("RB-activation", RETIRE, "sweep");
    let drives = classes::compiled(string(at(&sweep, "drives")));
    let (action, blocked) = (strings(at(&sweep, "action")), string(at(&sweep, "blocked")));
    let index = parsed(string(at(&sweep, "index")));
    let indexed: BTreeSet<&str> = items(at(&index, "entries"))
        .iter()
        .map(|entry| string(at(entry, "file")))
        .collect();
    let mut acts = Vec::new();
    for file in indexed {
        if file.ends_with(string(at(&sweep, "skip"))) {
            continue;
        }
        let text = read(file);
        let name = file.rsplit('/').next().unwrap_or(file);
        for (number, found) in walk(&text, string(at(&sweep, "step"))) {
            let act = ahead(behind(found, action[0]), action[1]);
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
    for spelling in strings(at(&sweep, "spellings")) {
        assert!(
            drives.is_match(spelling),
            "the sweep's pattern misses {spelling}"
        );
    }

    let code = words("RB-activation", RETIRE, "code");
    let marker = string(at(&code, "marker"));
    let Value::Object(sources) = at(&code, "counts") else {
        panic!("the counts are no object");
    };
    for (source, codes) in sources.iter() {
        let source = string(&Value::String(source.clone())).to_owned();
        let flat = joined(&read(&source).replace(marker, " "));
        for (code, asked) in counts(codes) {
            assert_eq!(
                flat.matches(code.as_str()).count(),
                asked,
                "{source}: {code:?}"
            );
        }
    }

    let uses = words("RB-activation", RETIRE, "uses");
    let comment = string(at(&uses, "comment"));
    let mut sources = Vec::new();
    for file in files(
        string(at(&uses, "root")),
        string(at(&uses, "suffix")),
        string(at(&uses, "skip")),
    ) {
        let lines = lines(&read(&file));
        let code: Vec<&str> = lines
            .iter()
            .map(String::as_str)
            .filter(|line| !text::strip_str(line).starts_with(comment))
            .collect();
        sources.push((file, code.join("\n")));
    }
    let Value::Object(names) = at(&uses, "uses") else {
        panic!("the uses are no object");
    };
    for (name, asked) in names.iter() {
        let name = string(&Value::String(name.clone())).to_owned();
        let found: BTreeMap<String, usize> = sources
            .iter()
            .map(|(file, code)| (file.clone(), uses_of(code, &name)))
            .filter(|&(_, count)| count > 0)
            .collect();
        assert_eq!(found, counts(asked), "the uses of {name}");
    }
}

/// `decided` returns the `(number, title)` of each step heading of the hand row's document with that
/// document's text, after it checks that the steps are numbered from 1 and the last one's title is the
/// hand row's `last`.
fn decided(words: &Value) -> (Vec<(String, String)>, String) {
    let path = string(at(words, "document"));
    let text = read(path);
    let steps: Vec<(String, String)> = classes::compiled(string(at(words, "steps")))
        .captures_iter(&text)
        .map(|found| (found[1].to_owned(), found[2].to_owned()))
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
            .map(|(key, _)| string(&Value::String(key.clone())).to_owned())
            .collect(),
        Region::Value(Value::Array(items)) => {
            items.iter().map(|item| string(item).to_owned()).collect()
        }
        region => panic!("{path}: the region {region:?} is no object or list"),
    };
    fields.retain(|field| field.contains(string(at(words, "holding"))));
    fields.sort_unstable();
    assert_eq!(fields, strings(at(words, "keys")), "{path}");
}

#[test]
fn a_committed_activation_asks_all_three_builders_of_every_owner_and_no_sequence_arena_of_every_host()
 {
    let decide = words("RB-activation", BUILDERS, "decide");
    let path = string(at(&decide, "document"));
    let (steps, text) = decided(&decide);
    let last = steps.len();
    let flat = joined(&text);
    for mark in items(at(&decide, "marks")) {
        let [head, back, tail] = items(mark) else {
            panic!("{} is no mark of three parts", json::line(mark));
        };
        let at = last
            .checked_sub(number(back))
            .unwrap_or_else(|| panic!("{path}: {last} steps"));
        let mark = format!("{}{at}{}", string(head), string(tail));
        assert!(flat.contains(&mark), "{path}: no {mark:?}");
    }
    let effect = string(at(&decide, "ahead"));
    for number in 1..last {
        let step = step(&text, &number.to_string(), path);
        assert!(
            step.contains(effect),
            "{path}: step {number} lacks {effect:?}"
        );
    }
    anchored(&words("RB-activation", BUILDERS, "anchor"));

    let named = words("RB-activation", BUILDERS, "named");
    let directory = string(at(&named, "directory"));
    let (word, comment) = (string(at(&named, "word")), string(at(&named, "comment")));
    let mut found = Vec::new();
    for name in listed(directory) {
        if !name.ends_with(string(at(&named, "suffix")))
            || name.ends_with(string(at(&named, "skip")))
        {
            continue;
        }
        for line in lines(&read(&format!("{directory}/{name}"))) {
            let stripped = text::strip_str(&line);
            if line.contains(word) && !stripped.starts_with(comment) {
                found.push((name.clone(), stripped.to_owned()));
            }
        }
    }
    let asked: Vec<(String, String)> = items(at(&named, "lines"))
        .iter()
        .map(|pair| match strings(pair)[..] {
            [file, line] => (file.to_owned(), line.to_owned()),
            _ => panic!("{} is no pair", json::line(pair)),
        })
        .collect();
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
    let ahead: Vec<String> = (1..steps.len()).map(|at| at.to_string()).collect();
    assert!(
        number.is_some_and(|number| ahead.iter().any(|at| at == number)),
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
    let cells: Vec<String> = items(at(&gone, "cells"))
        .iter()
        .map(|cell| {
            let mut cut = Object::new();
            cut.insert("cells", at(&gone, "id").clone());
            cut.insert("cell", cell.clone());
            region_text(&text, &Value::Array(vec![Value::Object(cut)]), path)
        })
        .collect();
    let cells = cells.join(" ");
    for mark in strings(at(&gone, "out")) {
        assert!(!cells.contains(mark), "{path}: the row holds {mark:?}");
    }
    anchored(&words("runbooks", DEPLOY, "anchor"));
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
