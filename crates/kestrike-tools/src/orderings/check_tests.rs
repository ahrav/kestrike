use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::{CATALOG, UNMODELED, check, family_kernel, row_entries};
use crate::genmc::package_sources;
use crate::json::{self, Object, Text, Value};
use crate::orderings::sites::tests::read_sites;
use crate::orderings::sites::{EXTERNAL, Pin};
use crate::orderings::sources::tests::{
    CLIENT, Plant, ROUTE_MODEL, client_without_invocation, committed, diagnostics, loom_site,
    module_source, package_of, planted as source, planted_package, reader, root_of, text, top,
};
use crate::orderings::sources::{c_literals, kernel_texts};
use crate::python::repr;

const FILL: &str = "crates/kestrike/src/storage/fill.rs";
const GRACE: &str = "crates/kestrike/src/storage/grace.rs";
const CREDIT: &str = "crates/kestrike/src/storage/credit.rs";
const STORAGE: &str = "crates/kestrike/src/storage/mod.rs";
const STEPS: &str = "crates/kestrike/src/storage/credit_steps.rs";
const SLOT: &str = "crates/kestrike/src/storage/slot.rs";
const TREE: &str = "crates/kestrike/src/mod.rs";
const LIB: &str = "crates/kestrike/src/lib.rs";
const PACKAGE: &str = "verification/genmc/packages/kernels";
const REVISION: &str = "0000000000000000000000000000000000000000";
const ANCHOR: &str = "pub(crate) fn observe<W: FillWord>";
const UNPIN: &str = "pub(crate) fn unpin<W: EraWord>(record: &W) {";
const ACQUIRE_UNROWED: &str = "Ordering::Acquire lies in no row's find";
const MACRO_TOKENS: &str =
    "a module declaration inside a macro's tokens, which the scope rule cannot read";

const DEPARTED: &str = r#"{"lane": "loom", "tests": ["storage::fill_model::two_owners_on_one_key_and_a_servicer", "storage::fill_model::three_participants_over_two_keys_reach_the_serial_maximum"], "failure": "a departed record whose owner had not ended"}"#;
const FOLLOWER: &str = r#"{"lane": "genmc", "tests": ["join-production"], "failure": "a follower saw the departure without its terminal"}"#;
const FREED: &str = r#"{"lane": "genmc", "tests": ["join-production"], "failure": "a follower's record was freed or reissued under it"}"#;

type Plants<'p> = Vec<(&'p str, Plant)>;

fn value(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

fn checked_at(root: &Path, plants: Plants<'_>, pins: &[Pin]) -> (Value, u8) {
    linkless(check(&reader(plants), root, &top(), pins, &package_sources))
}

/// `linkless` returns `found` unchanged unless the report in `found.0` has a `stop` string
/// containing `": a symbolic link;"`. A symbolic link under `crates/kestrike/src` stops all file
/// exclusions.
///
/// # Panics
///
/// `linkless` panics with the stop's line, which names the link.
fn linkless(found: (Value, u8)) -> (Value, u8) {
    if let Value::Object(report) = &found.0
        && let Some(Value::String(line)) = report.get("stop")
    {
        let line = line.to_string();
        assert!(
            !line.contains(": a symbolic link;"),
            "this checkout holds a symbolic link under crates/kestrike/src, so the check excludes \
             no file and this case's report differs: {line}"
        );
    }
    found
}

fn checked(plants: Plants<'_>) -> (Value, u8) {
    checked_at(&top(), plants, EXTERNAL)
}

fn member<'r>(report: &'r Value, key: &str) -> &'r Value {
    get(report, key)
}

fn catalog() -> Value {
    value(&committed(CATALOG))
}

fn catalog_with(change: impl FnOnce(&mut Value)) -> String {
    let mut planted = catalog();
    change(&mut planted);
    json::dump(&planted)
}

fn object(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        _ => panic!("an object: {value:?}"),
    }
}

fn rows(catalog: &mut Value) -> &mut Vec<Value> {
    match object(catalog).get_mut("rows") {
        Some(Value::Array(rows)) => rows,
        _ => panic!("the catalog holds rows"),
    }
}

fn row<'c>(catalog: &'c mut Value, id: &str) -> &'c mut Object {
    rows(catalog)
        .iter_mut()
        .map(object)
        .find(|row| row.get("id") == Some(&Value::String(Text::from(id))))
        .unwrap_or_else(|| panic!("the catalog holds row {id}"))
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

/// Sets row `id`'s disposition, whichever it holds, to `kind` with `disposition` and a revision.
fn decided(catalog: &mut Value, id: &str, kind: &str, disposition: Value) {
    let planted = row(catalog, id);
    for key in ["kill", "survives", "unrun"] {
        planted.remove(key);
    }
    planted.insert("revision", string(REVISION));
    planted.insert(kind, disposition);
}

fn get<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("{key} in {value:?}")),
        _ => panic!("an object: {value:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        _ => panic!("an array: {value:?}"),
    }
}

/// Sets every row to `survives`, with the tests of its needs as passed: none for a row of
/// `UNMODELED`.
fn survived(catalog: &mut Value) {
    let entries: Vec<(Text, Vec<Value>)> = rows(catalog)
        .iter()
        .map(|entry| {
            let Value::String(id) = get(entry, "id") else {
                panic!("a row's id is a string");
            };
            let passed = items(get(get(entry, "unrun"), "needs"))
                .iter()
                .map(|need| {
                    let mut pass = Object::new();
                    pass.insert("lane", get(need, "lane").clone());
                    pass.insert("tests", get(need, "tests").clone());
                    Value::Object(pass)
                })
                .collect();
            (id.clone(), passed)
        })
        .collect();
    for (id, passed) in entries {
        let mut survives = Object::new();
        survives.insert("reason", string("planted"));
        survives.insert("passed", Value::Array(passed));
        decided(
            catalog,
            &id.to_string(),
            "survives",
            Value::Object(survives),
        );
    }
}

/// An unrun row for the fill file beside the committed rows, with `fields` over its defaults.
fn planted_row(fields: &[(&str, Value)]) -> Value {
    let mut planted = Object::new();
    planted.insert("id", string("planted"));
    planted.insert("path", string(FILL));
    planted.insert("op", string("fence"));
    planted.insert("scope", value(r#"["fn extra"]"#));
    planted.insert("unrun", value(&format!(r#"{{"needs": [{DEPARTED}]}}"#)));
    for (key, field) in fields {
        planted.insert(*key, field.clone());
    }
    Value::Object(planted)
}

fn refusals_of<'r>(report: &'r Value, name: &str) -> Vec<&'r Value> {
    items(member(report, "refusals"))
        .iter()
        .filter(|entry| *get(entry, "refusal") == string(name))
        .map(|entry| get(entry, "message"))
        .collect()
}

fn messages_of(report: &Value, name: &str) -> Vec<String> {
    refusals_of(report, name)
        .into_iter()
        .map(|message| match message {
            Value::String(message) => message.to_string(),
            _ => panic!("a message is a string: {message:?}"),
        })
        .collect()
}

/// Asserts that the check over `plants` exits 1, credits nothing and refuses `name` with a sentence
/// that holds `holds`, and returns its report.
fn refused_at(root: &Path, plants: Plants<'_>, name: &str, holds: &str) -> Value {
    let (report, code) = checked_at(root, plants, EXTERNAL);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(*member(&report, "credited"), Value::Bool(false));
    let messages = messages_of(&report, name);
    assert!(
        messages.iter().any(|message| message.contains(holds)),
        "{name}: {holds:?} in {:?}",
        member(&report, "refusals")
    );
    report
}

fn refused(plants: Plants<'_>, name: &str, holds: &str) -> Value {
    refused_at(&top(), plants, name, holds)
}

/// Asserts that the check over `plants` exits 1, credits nothing and refuses `name` with exactly
/// `message`, compared by code points, and returns its report.
fn sentence(plants: Plants<'_>, name: &str, message: &str) -> Value {
    let report = refused(plants, name, message);
    assert!(
        refusals_of(&report, name).contains(&&string(message)),
        "{name}: {message:?} in {:?}",
        member(&report, "refusals")
    );
    report
}

/// Asserts that the check over `plants` exits 1, credits nothing and lists exactly the refusals
/// `expected`, each a name and a message, in that order, and returns its report.
fn refused_exactly(plants: Plants<'_>, expected: &[(&str, &str)], label: &str) -> Value {
    let (report, code) = checked(plants);
    assert_eq!(
        (code, member(&report, "credited")),
        (1, &Value::Bool(false)),
        "{label}: {report:?}"
    );
    assert_eq!(refusal_pairs(&report), pairs(expected), "{label}");
    report
}

fn with_catalog(change: impl FnOnce(&mut Value)) -> Plants<'static> {
    vec![(CATALOG, text(catalog_with(change)))]
}

fn with_source<'p>(path: &'p str, old: &str, new: &str) -> Plants<'p> {
    vec![(path, text(source(path, old, new)))]
}

/// Asserts that the check over `plants` exits 0 and refuses nothing.
fn accepted(plants: Plants<'_>) -> Value {
    let (report, code) = checked(plants);
    assert_eq!(
        (code, member(&report, "refusals")),
        (0, &Value::Array(Vec::new())),
        "{report:?}"
    );
    report
}

fn names(list: &[&str]) -> Value {
    Value::Array(list.iter().map(|name| string(name)).collect())
}

fn ids_of(report: &Value) -> Vec<Text> {
    match member(report, "rows") {
        Value::Object(rows) => rows.iter().map(|(id, _)| id.clone()).collect(),
        rows => panic!("rows is an object: {rows:?}"),
    }
}

fn disposition(report: &Value, id: &str) -> Value {
    get(member(report, "rows"), id).clone()
}

#[test]
fn the_committed_catalog_holds_29_unrun_rows_and_credits_nothing() {
    let report = accepted(vec![]);
    let ids = ids_of(&report);
    assert_eq!(ids.len(), 29);
    for id in &ids {
        assert_eq!(
            disposition(&report, &id.to_string()),
            string("unrun"),
            "{id}"
        );
    }
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(
        *member(&report, "unrun"),
        Value::Array(sorted.into_iter().map(Value::String).collect())
    );
    assert_eq!(*member(&report, "sites"), value("29"));
    assert_eq!(*member(&report, "credited"), Value::Bool(false));
    assert_eq!(*member(&report, "excluded"), names(&[STEPS]));
    let mut planted = catalog();
    let twin_steps = |catalog: &mut Value, id: &str| -> Vec<Value> {
        items(row(catalog, id).get("twin").expect("the row holds twins"))
            .iter()
            .map(|twin| get(twin, "steps").clone())
            .collect()
    };
    assert_eq!(
        twin_steps(&mut planted, "grace-bump"),
        [value("3"), value("3")]
    );
    assert_eq!(
        twin_steps(&mut planted, "grace-start"),
        [value("2"), value("2")]
    );
    let unmodeled: Vec<String> = items(get(&planted, "rows"))
        .iter()
        .filter(|entry| items(get(get(entry, "unrun"), "needs")).is_empty())
        .map(|entry| match get(entry, "id") {
            Value::String(id) => id.to_string(),
            id => panic!("an id is a string: {id:?}"),
        })
        .collect();
    let mut expected: Vec<String> = UNMODELED.iter().map(|id| (*id).to_owned()).collect();
    expected.sort();
    let mut unmodeled_sorted = unmodeled.clone();
    unmodeled_sorted.sort();
    assert_eq!(unmodeled_sorted, expected);
    assert_eq!(UNMODELED.len(), 4);
    for id in UNMODELED {
        let reason = row(&mut planted, id)
            .get("unrun")
            .map(|unrun| get(unrun, "reason").clone());
        assert!(
            matches!(&reason, Some(Value::String(reason)) if !reason.strip().is_empty()),
            "{id}: {reason:?}"
        );
    }
}

/// The committed declaration holds a binding whose production scope is an empty list and one with no
/// production, no row of the committed catalog names either, and the check accepts the committed files.
#[test]
fn the_committed_bindings_without_a_scope_or_a_production_are_named_by_no_row() {
    let declared = value(&committed(super::GENMC));
    let id_of = |entry: &Value| match get(entry, "id") {
        Value::String(id) => id.clone(),
        id => panic!("a binding's id is a string: {id:?}"),
    };
    let bindings = items(get(&declared, "bindings"));
    let scopeless: Vec<Text> = bindings
        .iter()
        .filter(|entry| match entry {
            Value::Object(entry) => entry
                .get("production")
                .is_some_and(|production| *get(production, "scope") == Value::Array(Vec::new())),
            _ => false,
        })
        .map(id_of)
        .collect();
    let unproduced: Vec<Text> = bindings
        .iter()
        .filter(|entry| matches!(entry, Value::Object(entry) if entry.get("production").is_none()))
        .map(id_of)
        .collect();
    assert!(!scopeless.is_empty() && !unproduced.is_empty());
    let named: BTreeSet<Text> = items(get(&catalog(), "rows"))
        .iter()
        .filter_map(|entry| match entry {
            Value::Object(entry) => match entry.get("binding") {
                Some(Value::String(binding)) => Some(binding.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert!(!named.is_empty());
    for id in scopeless.iter().chain(&unproduced) {
        assert!(!named.contains(id), "{id}");
    }
    accepted(vec![]);
}

/// The committed catalog holds a find with a run of exactly 4 spaces and one with a run of exactly 8,
/// indentation that stands in the source as written, and the check accepts it.
#[test]
fn the_committed_finds_with_runs_of_spaces_are_accepted() {
    let runs: BTreeSet<usize> = items(get(&catalog(), "rows"))
        .iter()
        .flat_map(|entry| match get(entry, "find") {
            Value::String(find) => find
                .to_string()
                .split(|c: char| c != ' ')
                .map(str::len)
                .filter(|&width| width > 0)
                .collect::<Vec<_>>(),
            find => panic!("a find is a string: {find:?}"),
        })
        .collect();
    assert!(runs.contains(&4) && runs.contains(&8), "{runs:?}");
    accepted(vec![]);
}

/// Every row of the committed catalog is unrun, its sites number 29, and the check accepts it with
/// exit 0 and credits nothing.
#[test]
fn the_committed_catalog_with_every_row_unrun_is_accepted_and_uncredited() {
    let report = accepted(vec![]);
    let rows = items(get(&catalog(), "rows")).len();
    assert_eq!(items(member(&report, "unrun")).len(), rows);
    assert_eq!(
        (member(&report, "sites"), member(&report, "credited")),
        (&value("29"), &Value::Bool(false))
    );
}

/// Each test of each loom entry of the committed catalog, with the entry's failure, has one message
/// literal in its model source that holds the failure, and `loom_site` returns that literal's line: the
/// 34 pairs of a test and a failure the entries list are the 18 distinct pairs below.
#[test]
fn each_committed_loom_entry_names_the_line_of_one_message_literal() {
    const GRACE_MODEL: &str = "crates/kestrike/src/storage/grace_model.rs";
    const FILL_MODEL_FILE: &str = "crates/kestrike/src/storage/fill_model.rs";
    const SCAN_MODEL: &str = "crates/kestrike/src/index/scan_model.rs";
    let departed = "a departed record whose owner had not ended";
    let follower = "a follower saw the departure without its terminal";
    let expected: BTreeMap<(String, String), (&str, usize)> = [
        ("storage::grace_model::pinned_readers_never_observe_a_released_anchor_or_a_reused_slot", "protection violated: anchor released under a pinned reader", GRACE_MODEL, 481),
        ("storage::grace_model::pinned_readers_never_observe_a_released_anchor_or_a_reused_slot", "protection violated: a pinned reader's retain refused: slot reused or anchor gone", GRACE_MODEL, 485),
        ("storage::grace_model::a_reused_record_with_a_delayed_announcement_stays_protected", "protection violated: anchor released under a delayed pinned reader", GRACE_MODEL, 734),
        ("storage::grace_model::a_reused_record_with_a_delayed_announcement_stays_protected", "protection violated: a delayed reader's retain refused: slot reused or anchor gone", GRACE_MODEL, 738),
        ("storage::fill_model::two_owners_on_one_key_and_a_servicer", departed, FILL_MODEL_FILE, 337),
        ("storage::fill_model::three_participants_over_two_keys_reach_the_serial_maximum", departed, FILL_MODEL_FILE, 337),
        ("storage::fill_model::two_owners_on_one_key_and_a_servicer_observing_the_run", departed, FILL_MODEL_FILE, 337),
        ("storage::fill_model::three_participants_over_two_keys_observing_the_run", departed, FILL_MODEL_FILE, 337),
        ("storage::fill_model::a_follower_sees_a_failed_producers_terminal_at_its_departure", follower, FILL_MODEL_FILE, 563),
        ("storage::fill_model::a_follower_of_a_publication_keeps_its_record_until_it_detaches", follower, FILL_MODEL_FILE, 563),
        ("index::scan_model::readers_return_no_copy_or_a_copy_of_one_stable_state_across_an_insert", "torn copy of", SCAN_MODEL, 473),
        ("index::scan_model::readers_return_no_copy_or_a_copy_of_one_stable_state_across_a_removal", "torn copy of", SCAN_MODEL, 473),
        ("index::scan_model::readers_return_no_copy_or_a_copy_of_one_stable_state_across_a_replacement", "torn copy of", SCAN_MODEL, 473),
        ("index::scan_model::readers_return_no_copy_or_a_copy_of_one_stable_state_across_a_recycle", "torn copy of", SCAN_MODEL, 473),
        ("index::scan_model::readers_return_no_copy_or_a_copy_of_one_stable_state_across_two_recycling_brackets", "torn copy of", SCAN_MODEL, 473),
        ("index::scan_model::readers_never_copy_a_pending_pair_and_copy_its_activation_once", "torn copy of", SCAN_MODEL, 473),
        ("index::scan_model::readers_never_copy_a_pair_reserved_after_a_removal_freed_it", "torn copy of", SCAN_MODEL, 473),
        ("index::scan_model::readers_never_copy_a_pair_a_next_holder_reserved_after_a_removal_freed_it", "torn copy of", SCAN_MODEL, 473),
    ]
    .into_iter()
    .map(|(test, failure, path, line)| ((test.to_owned(), failure.to_owned()), (path, line)))
    .collect();
    let read = reader(vec![]);
    let mut pairs = Vec::new();
    for entry in items(get(&catalog(), "rows")) {
        for need in items(get(get(entry, "unrun"), "needs")) {
            if *get(need, "lane") != string("loom") {
                continue;
            }
            let Value::String(failure) = get(need, "failure") else {
                panic!("a loom failure is a string: {need:?}");
            };
            for test in items(get(need, "tests")) {
                let Value::String(test) = test else {
                    panic!("a loom test is a string: {test:?}");
                };
                pairs.push((test.to_string(), failure.to_string()));
            }
        }
    }
    assert_eq!(pairs.len(), 34);
    let distinct: BTreeSet<&(String, String)> = pairs.iter().collect();
    assert_eq!(
        distinct.into_iter().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    for (test, failure) in &pairs {
        let (path, line) = expected[&(test.clone(), failure.clone())];
        assert_eq!(
            loom_site(test, failure, &read),
            Some((path.to_owned(), line)),
            "{test}: {failure}"
        );
    }
}

#[test]
fn a_kill_and_a_survivor_with_passed_tests_are_accepted() {
    let plants = with_catalog(|catalog| {
        survived(catalog);
        decided(
            catalog,
            "fill-observe",
            "kill",
            value(&format!("[{DEPARTED}, {FOLLOWER}]")),
        );
        decided(
            catalog,
            "row-observers",
            "kill",
            value(&format!("[{FREED}]")),
        );
        let departed = value(DEPARTED);
        decided(
            catalog,
            "fill-depart-release",
            "survives",
            value(&format!(
                r#"{{"reason": "planted", "passed": [{{"lane": "loom", "tests": {}}}, {{"lane": "genmc", "tests": ["join-production"]}}]}}"#,
                json::dump(get(&departed, "tests"))
            )),
        );
    });
    let report = accepted(plants);
    assert_eq!(*member(&report, "unrun"), Value::Array(Vec::new()));
    assert_eq!(*member(&report, "credited"), Value::Bool(true));
    let held: Vec<Value> = ["fill-observe", "row-observers", "fill-depart-release"]
        .iter()
        .map(|id| disposition(&report, id))
        .collect();
    assert_eq!(held, [string("kill"), string("kill"), string("survives")]);
}

#[test]
fn a_new_acquire_load_without_a_row_is_refused_by_file_and_token() {
    let peek = format!(
        "pub(crate) fn peek(state: &AtomicU64) -> u64 {{\n    state.load(Ordering::Acquire)\n}}\n\n{ANCHOR}"
    );
    refused(
        with_source(FILL, ANCHOR, &peek),
        "unrowed site",
        &format!("{FILL}:"),
    );
    let report = refused(
        with_source(FILL, ANCHOR, &peek),
        "unrowed site",
        ACQUIRE_UNROWED,
    );
    assert_eq!(
        (ids_of(&report).len(), member(&report, "sites")),
        (29, &value("30"))
    );
    let trailing = "pub(crate) fn peek(state: &AtomicU64, #[cfg(test)] probe: u8) -> u64 {\n    state.load(Ordering::Acquire)\n}\n\n";
    refused(
        with_source(FILL, ANCHOR, &format!("{trailing}{ANCHOR}")),
        "unrowed site",
        ACQUIRE_UNROWED,
    );
    let generic = "pub(crate) fn peek<A, #[cfg(test)] B>(state: &AtomicU64) -> u64 {\n    state.load(Ordering::Acquire)\n}\n\n";
    refused(
        with_source(FILL, ANCHOR, &format!("{generic}{ANCHOR}")),
        "unrowed site",
        ACQUIRE_UNROWED,
    );
}

#[test]
fn a_new_fence_without_a_row_is_refused() {
    for call in [
        "std::sync::atomic::fence(Ordering::SeqCst);",
        "std::sync::atomic::compiler_fence(Ordering::Release);",
        "::std::sync::atomic::fence(Ordering::SeqCst);",
        "<W as FillWord>::acquire_fence();",
        "<W as Into<u8>>::acquire_fence();",
        "W::fence_clear();",
    ] {
        let extra = format!("fn extra<W: FillWord>() {{\n    {call}\n}}\n\n{ANCHOR}");
        refused(
            with_source(FILL, ANCHOR, &extra),
            "unrowed site",
            &format!("{call} lies in no row's find"),
        );
    }
}

#[test]
fn a_rooted_fence_row_deletes_the_whole_path() {
    let call = "::std::sync::atomic::fence(Ordering::SeqCst);";
    let planted_text = source(
        FILL,
        ANCHOR,
        &format!("fn extra() {{\n    {call}\n}}\n\n{ANCHOR}"),
    );
    let planted = |replace: &str| -> Plants<'static> {
        let fields = [("find", string(call)), ("replace", string(replace))];
        vec![
            (FILL, text(planted_text.clone())),
            (
                CATALOG,
                text(catalog_with(|catalog| {
                    rows(catalog).push(planted_row(&fields))
                })),
            ),
        ]
    };
    accepted(planted(""));
    refused(
        planted("::"),
        "step",
        "planted: its replace is not its find after one fence step",
    );
}

/// An ordering in a repetition's body of a fence call's group belongs to the fence, so the call is
/// one site and the checker accepts a row that deletes the call. An ordering in a nested call's group
/// is a second site, so the checker refuses the row whose `find` matches the enclosing fence call.
#[test]
fn a_fence_row_over_a_repeated_argument_holds_one_site() {
    let planted = |call: &str| -> Plants<'static> {
        let fields = [("find", string(call)), ("replace", string(""))];
        let extra = format!("fn extra() {{\n    {call}\n}}\n\n{ANCHOR}");
        vec![
            (FILL, text(source(FILL, ANCHOR, &extra))),
            (
                CATALOG,
                text(catalog_with(|catalog| {
                    rows(catalog).push(planted_row(&fields))
                })),
            ),
        ]
    };
    accepted(planted(
        "std::sync::atomic::fence($(Ordering::SeqCst $tail)?);",
    ));
    refused(
        planted("std::sync::atomic::fence(order(Ordering::SeqCst));"),
        "find",
        "planted: its find holds 2 sites",
    );
}

#[test]
fn an_ordering_inside_a_comment_or_a_test_item_is_no_site() {
    let peek = format!(
        "// state.load(Ordering::Acquire)\n#[cfg(test)]\nfn peek(state: &AtomicU64) -> u64 {{\n    state.load(Ordering::Acquire)\n}}\n\n{ANCHOR}"
    );
    let (report, _) = checked(with_source(FILL, ANCHOR, &peek));
    assert_eq!(*member(&report, "refusals"), Value::Array(Vec::new()));
}

#[test]
fn a_site_after_a_test_only_element_is_a_site() {
    let load = "state.load(Ordering::Acquire)";
    let plants = [
        (
            "a generic parameter after a braced const argument",
            format!(
                "pub(crate) trait Planted<T: Bound<{{ true }}>, #[cfg(test)] U> {{\n    fn peek(state: &AtomicU64) -> u64 {{\n        {load}\n    }}\n}}\n"
            ),
        ),
        (
            "an arm after an arm that holds `||`",
            format!(
                "fn ready(state: &AtomicU64, a: bool, b: bool, n: u64) -> bool {{\n    match n {{\n        0 => a || b,\n        #[cfg(test)]\n        1 => n < 2,\n        _ => {load} == n,\n    }}\n}}\n"
            ),
        ),
        (
            "a field after a field that holds `||`",
            format!(
                "fn probe(state: &AtomicU64) -> S {{\n    S {{ a: x || y, #[cfg(test)] probe: n < 2, live: {load} }}\n}}\n"
            ),
        ),
    ];
    for (label, planted) in plants {
        let (report, code) = checked(with_source(FILL, ANCHOR, &format!("{planted}\n{ANCHOR}")));
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
        assert!(
            messages_of(&report, "unrowed site")
                .iter()
                .any(|message| message.contains(ACQUIRE_UNROWED)),
            "{label}: {report:?}"
        );
    }
}

#[test]
fn an_ordering_nested_in_a_fence_named_call_is_its_own_site() {
    let call = "record_fence_epoch(state.load(Ordering::Acquire));";
    let planted_text = source(
        FILL,
        ANCHOR,
        &format!("fn extra(state: &AtomicU64) {{\n    {call}\n}}\n\n{ANCHOR}"),
    );
    refused(
        vec![(FILL, text(planted_text.clone()))],
        "unrowed site",
        ACQUIRE_UNROWED,
    );
    let fields = [("find", string(call)), ("replace", string(""))];
    let whole = catalog_with(|catalog| rows(catalog).push(planted_row(&fields)));
    refused(
        vec![(FILL, text(planted_text)), (CATALOG, text(whole))],
        "find",
        "planted: its find holds 2 sites",
    );
    let computed = "std::sync::atomic::fence(order_of(state.load(Ordering::Acquire)));";
    let extra = format!("fn extra(state: &AtomicU64) {{\n    {computed}\n}}\n\n{ANCHOR}");
    refused(
        with_source(FILL, ANCHOR, &extra),
        "unrowed site",
        ACQUIRE_UNROWED,
    );
}

#[test]
fn a_hook_with_a_body_is_a_fence_site() {
    let body = "    fn fence_pin() {\n        std::sync::atomic::fence(Ordering::SeqCst);\n    }";
    let fence = "std::sync::atomic::fence(Ordering::SeqCst);";
    let plants = [
        (
            "a default with a body",
            source(GRACE, "    fn fence_pin() {}", body),
            names(&["fn fence_pin"]),
        ),
        (
            "a production override",
            source(
                GRACE,
                "impl Strength for Sequential {",
                &format!("impl Strength for Sequential {{\n{body}"),
            ),
            names(&["impl Strength for Sequential", "fn fence_pin"]),
        ),
    ];
    for (label, planted, scope) in plants {
        let fields = [
            ("path", string(GRACE)),
            ("find", string(fence)),
            ("replace", string("")),
            ("scope", scope),
        ];
        let rowed = catalog_with(|catalog| rows(catalog).push(planted_row(&fields)));
        let (report, code) = checked(vec![(GRACE, text(planted)), (CATALOG, text(rowed))]);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
        assert!(
            messages_of(&report, "unrowed site")
                .iter()
                .any(|message| message.contains("S::fence_pin(); lies in no row's find")),
            "{label}: {report:?}"
        );
    }
    for (label, definition) in [
        ("no definition", ""),
        ("a declaration", "trait Hooks {\n    fn fence_pin();\n}\n"),
    ] {
        let extra =
            format!("{definition}fn extra<S: Strength>() {{\n    S::fence_pin();\n}}\n\n{ANCHOR}");
        let (report, code) = checked(with_source(FILL, ANCHOR, &extra));
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
        assert!(
            messages_of(&report, "unrowed site")
                .iter()
                .any(|message| message.contains("S::fence_pin(); lies in no row's find")),
            "{label}: {report:?}"
        );
    }
}

#[test]
fn a_hidden_spelling_of_an_ordering_is_refused() {
    for spelling in [
        "use std::sync::atomic::Ordering::{Acquire};",
        "use std::sync::atomic::Ordering::*;",
        "use std::sync::atomic::Ordering as O;",
        "type O = Ordering;\nfn peek(s: &AtomicU64) -> u64 { s.load(O::Acquire) }",
        "type O<'a> = Ordering;\nfn peek(s: &AtomicU64) -> u64 { s.load(O::SeqCst) }",
        "fn peek(s: &AtomicU64) -> u64 { s.load(<Ordering>::Acquire) }",
        "fn peek(s: &AtomicU64) -> u64 { s.load(<std::sync::atomic::Ordering>::Acquire) }",
        "macro_rules! o { ($t:ident) => { $t::SeqCst }; }",
        "fn peek<W: FillWord>() { let f = W::acquire_fence; f(); }",
        "fn peek<W: FillWord>() { (W::acquire_fence)(); }",
        "fn peek() { std::convert::identity(std::sync::atomic::fence); }",
        "fn peek(order: Ordering) { apply(order, std::sync::atomic::fence); }",
        "fn peek(word: &W) { word.acquire_fence(); }",
        "fn peek() { $crate::x::settle_fence(); }",
    ] {
        refused(
            with_source(FILL, ANCHOR, &format!("{spelling}\n{ANCHOR}")),
            "spelling",
            "hides",
        );
    }
    let qualified = "fn peek<W>() { <W as Foo<Bar<Baz>>>::acquire_fence(); }";
    refused(
        with_source(FILL, ANCHOR, &format!("{qualified}\n{ANCHOR}")),
        "unrowed site",
        "<W as Foo<Bar<Baz>>>::acquire_fence(); lies in no row's find",
    );
    let raw = "fn peek(s: &AtomicU64) -> u64 { s.load(Ordering::r#Acquire) }";
    refused(
        with_source(FILL, ANCHOR, &format!("{raw}\n{ANCHOR}")),
        "unrowed site",
        "Ordering::r#Acquire lies in no row's find",
    );
}

#[test]
fn two_model_files_of_one_text_that_is_no_rust_are_each_refused() {
    let fill = "crates/kestrike/src/storage/fill_model.rs";
    let scan = "crates/kestrike/src/index/scan_model.rs";
    let model = "fn planted() {\u{a0}}\n";
    let reason = crate::rust_tokens::read(model)
        .expect_err("U+00A0 is no white space")
        .reason()
        .to_string();
    let need = with(
        DEPARTED,
        &[(
            "tests",
            names(&[
                "storage::fill_model::two_owners_on_one_key_and_a_servicer",
                "index::scan_model::readers_never_copy_a_pair_reserved_after_a_removal_freed_it",
            ]),
        )],
    );
    let mut plants = with_catalog(|catalog| {
        rows(catalog).retain(|row| *get(row, "id") == string("fill-observe"));
        needing(catalog, "fill-observe", list(&[need]));
    });
    plants.push((fill, text(model.to_owned())));
    plants.push((scan, text(model.to_owned())));
    let (report, code) = checked(plants);
    assert_eq!(code, 1, "{report:?}");
    let mut listed = under_the_stop(&report, &format!("{scan}:1: "));
    listed.sort();
    assert_eq!(
        listed,
        [format!("{scan}:1: {reason}"), format!("{fill}:1: {reason}")]
    );
    assert_eq!(messages_of(&report, "reference"), Vec::<String>::new());
}

#[test]
fn a_scoped_file_that_is_no_rust_is_refused_once() {
    let line = committed(FILL)
        .split(ANCHOR)
        .next()
        .expect("the anchor stands")
        .matches('\n')
        .count()
        + 1;
    let planted = source(FILL, ANCHOR, &format!("fn stray() {{}}\u{a0}{ANCHOR}"));
    let refusal = crate::rust_tokens::read(&planted).expect_err("U+00A0 is no white space");
    assert_eq!(refusal.line(), line);
    let sentence = format!("{FILL}:{line}: {}", refusal.reason());
    let report = refused(vec![(FILL, text(planted.clone()))], "scope file", &sentence);
    assert_eq!(
        under_the_stop(&report, &format!("{FILL}:{line}: ")),
        [sentence]
    );
    assert_eq!(items(member(&report, "refusals")).len(), 2);
    accepted(with_source(
        FILL,
        ANCHOR,
        &format!("fn stray() {{}} {ANCHOR}"),
    ));
}

#[test]
fn a_scoped_file_the_two_readings_lex_apart_is_refused_once() {
    let line = committed(FILL)
        .split(ANCHOR)
        .next()
        .expect("the anchor stands")
        .matches('\n')
        .count()
        + 1;
    let planted = |literal: &str| {
        format!("fn stray() {{ let _ = stringify!({literal}); }} // */ ); }}\n{ANCHOR}")
    };
    let apart = source(FILL, ANCHOR, &planted("\"a\"r\"\\\" /* \""));
    let sentence = format!(
        "{FILL}:{line}: the token reader and the test-only reading lex this file differently"
    );
    let report = refused(vec![(FILL, text(apart))], "scope file", &sentence);
    assert_eq!(
        messages_of(&report, "scope file"),
        std::slice::from_ref(&sentence)
    );
    assert_eq!(items(member(&report, "refusals")).len(), 1);
    accepted(with_source(FILL, ANCHOR, &planted("\"a\" r\"\\\" /* \"")));
}

#[test]
fn a_module_file_the_two_readings_lex_apart_is_refused_once() {
    let declaration = "\nmod fill;\n";
    let line = committed(STORAGE)
        .split(declaration)
        .next()
        .expect("the declaration stands")
        .matches('\n')
        .count()
        + 2;
    let planted = |literal: &str, tail: &str| {
        format!(
            "\nfn stray() {{ let _ = stringify!({literal}); }} // {tail}#[cfg(test)]{declaration}"
        )
    };
    let apart = source(STORAGE, declaration, &planted("\"a\"r\"\\\" /* \"", "*/ "));
    let sentence = format!(
        "{STORAGE}:{line}: the token reader and the test-only reading lex this file differently"
    );
    let report = refused(vec![(STORAGE, text(apart))], "scope file", &sentence);
    let found = messages_of(&report, "scope file");
    assert_eq!(
        found.iter().filter(|message| **message == sentence).count(),
        1,
        "{found:?}"
    );
    accepted(with_source(
        STORAGE,
        declaration,
        &planted("\"a\" r\"b\"", ""),
    ));
}

#[test]
fn a_forwarder_that_passes_another_fence_is_refused() {
    let invocation = "forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);";
    let swapped = "forward_fill_word!(std::sync::atomic::AtomicU64, settle);";
    let decoy = format!("{swapped}\nstringify!(u8, std::sync::atomic::fence);");
    let plants = [
        (
            "another function",
            swapped.to_owned(),
            "forward_fill_word! holds a $fence call, and 0 of its 1 production invocations",
        ),
        (
            "a hand-written impl",
            "impl FillWord for std::sync::atomic::AtomicU64 {\n    fn acquire_fence() {}\n}"
                .to_owned(),
            "forward_fill_word! holds a $fence call, and 0 of its 0 production invocations",
        ),
        (
            "a decoy macro",
            decoy.clone(),
            "stringify! receives std::sync::atomic::fence and holds no $fence call",
        ),
        (
            "a decoy macro beside the swap",
            decoy,
            "forward_fill_word! holds a $fence call, and 0 of its 1 production invocations",
        ),
        (
            "a $fence call outside a macro",
            format!("{invocation}\nfn stray() {{\n    $fence(Ordering::Acquire);\n}}"),
            "a $fence call lies in no macro_rules! body",
        ),
        (
            "a bracket invocation beside the canonical one",
            format!("{invocation}\nforward_fill_word![std::sync::atomic::AtomicU32, settle];"),
            "forward_fill_word! holds a $fence call, and 1 of its 2 production invocations",
        ),
        (
            "a brace invocation beside the canonical one",
            format!("{invocation}\nforward_fill_word! {{std::sync::atomic::AtomicU32, settle}}"),
            "forward_fill_word! holds a $fence call, and 1 of its 2 production invocations",
        ),
        (
            "a spaced-bang invocation beside the canonical one",
            format!("{invocation}\nforward_fill_word ! (std::sync::atomic::AtomicU32, settle);"),
            "forward_fill_word! holds a $fence call, and 1 of its 2 production invocations",
        ),
        (
            "the canonical invocation in an arm of another macro",
            format!(
                "impl FillWord for std::sync::atomic::AtomicU64 {{\n    fn acquire_fence() {{}}\n}}\nmacro_rules! spare {{\n    (unused) => {{\n        {invocation}\n    }};\n    () => {{}};\n}}\nspare!();"
            ),
            "forward_fill_word! is invoked among another macro's tokens",
        ),
    ];
    for (label, new, message) in plants {
        for holds in [format!("{FILL}: "), message.to_owned()] {
            let (report, code) = checked(with_source(FILL, invocation, &new));
            assert_eq!(code, 1, "{label}: {report:?}");
            assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
            assert!(
                messages_of(&report, "spelling")
                    .iter()
                    .any(|found| found.contains(&holds)),
                "{label}: {holds:?} in {report:?}"
            );
        }
    }
    let fill = committed(FILL);
    let start = fill
        .find("macro_rules! forward_fill_word {")
        .expect("the fill file defines its forwarder");
    let end = fill
        .find(invocation)
        .expect("the fill file invokes its forwarder")
        + invocation.len();
    let forwarder = &fill[start..end];
    for name in ["spare", "r#spare"] {
        let arm = format!(
            "impl FillWord for std::sync::atomic::AtomicU64 {{\n    fn acquire_fence() {{}}\n}}\nmacro_rules! {name} {{\n    (unused) => {{\n{forwarder}\n    }};\n    () => {{}};\n}}\nspare!();"
        );
        refused(
            vec![(FILL, text(fill.replace(forwarder, &arm)))],
            "spelling",
            "spare! holds a $fence call, and 0 of its 1 production invocations",
        );
    }
}

/// `text` with each `(old, new)` applied in order, every occurrence replaced.
fn edited(text: &str, edits: &[(String, String)]) -> String {
    edits.iter().fold(text.to_owned(), |text, (old, new)| {
        text.replace(old.as_str(), new)
    })
}

#[test]
fn a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused() {
    let header = "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {";
    let footer = "        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);";
    let invocation = "forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);";
    let fence = "            #[inline(always)]\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n\n";
    let fill = committed(FILL);
    for anchor in [header, footer, invocation, fence] {
        assert_eq!(fill.matches(anchor).count(), 1, "{anchor}");
    }
    let pair = |old: &str, new: String| (old.to_owned(), new);
    let mut plants: Vec<(&str, Vec<(String, String)>)> = vec![
        (
            "swapped parameters",
            vec![
                pair(
                    header,
                    header
                        .replace("($atomic:ty, $fence:path)", "($fence:path, $_unused:path)")
                        .replace("for $atomic", "for std::sync::atomic::AtomicU64"),
                ),
                pair(
                    invocation,
                    "fn noop<T>(_: T) {}\nforward_fill_word!(noop, std::sync::atomic::fence);"
                        .to_owned(),
                ),
            ],
        ),
        (
            "the fence in a second arm that no invocation matches",
            vec![
                pair(fence, String::new()),
                pair(
                    footer,
                    footer.replace(
                        "    };\n}",
                        "    };\n    (unused, $fence:path) => {\n        fn acquire_fence() {\n            $fence(Ordering::Acquire);\n        }\n    };\n}",
                    ),
                ),
            ],
        ),
        (
            "a catch-all arm before the arm",
            vec![pair(
                header,
                header.replace("    ($atomic", "    ($atomic:ty, $($rest:tt)*) => {};\n    ($atomic"),
            )],
        ),
        (
            "a literal arm before the arm",
            vec![pair(
                header,
                header.replace(
                    "    ($atomic",
                    "    (std::sync::atomic::AtomicU64, $other:path) => {};\n    ($atomic",
                ),
            )],
        ),
        (
            "an arm after the arm",
            vec![pair(footer, footer.replace("    };\n}", "    };\n    () => {};\n}"))],
        ),
        (
            "a third parameter",
            vec![pair(header, header.replace("$fence:path)", "$fence:path, $spare:path)"))],
        ),
    ];
    for (label, bang, name, open, close) in [
        ("a second definition", "!", "forward_fill_word", "{", "}"),
        (
            "a second definition with a spaced bang",
            " !",
            "forward_fill_word",
            "{",
            "}",
        ),
        (
            "a second definition in parentheses",
            "!",
            "forward_fill_word",
            "(",
            ");",
        ),
        (
            "a second definition named by a raw identifier",
            "!",
            "r#forward_fill_word",
            "{",
            "}",
        ),
    ] {
        let spare = format!(
            "macro_rules{bang} {name} {open}\n    ($atomic:ty, $fence:path) => {{\n        impl Spare for $atomic {{}}\n    }};\n{close}\n"
        );
        plants.push((
            label,
            vec![pair(invocation, format!("{spare}{invocation}"))],
        ));
    }
    let start = fill
        .find("macro_rules! forward_fill_word {")
        .expect("the fill file defines its forwarder");
    let definition = &fill[start
        ..fill
            .find(invocation)
            .expect("the fill file invokes its forwarder")];
    plants.push((
        "the definition after its invocation",
        vec![
            pair(definition, String::new()),
            pair(
                invocation,
                format!("{invocation}\n\n{}", definition.trim_end()),
            ),
        ],
    ));
    plants.push((
        "the definition in an inline module",
        vec![pair(
            definition,
            format!("mod forwarders {{\n{definition}}}\n\n"),
        )],
    ));
    plants.push((
        "an invocation through a path",
        vec![pair(
            invocation,
            invocation.replace("forward_fill_word!", "forwarders::forward_fill_word!"),
        )],
    ));
    plants.push((
        "an item between the definition and its invocation",
        vec![pair(
            invocation,
            format!("const SPARE: u8 = 0;\n{invocation}"),
        )],
    ));
    let expected = format!(
        "{FILL}: forward_fill_word! is not one arm ($name:ty, $fence:path) => {{..}} that its production invocations directly follow"
    );
    for (label, edits) in plants {
        let planted = edited(&fill, &edits);
        assert_ne!(planted, fill, "{label}");
        let (report, code) = checked(vec![(FILL, text(planted))]);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
        assert!(
            messages_of(&report, "spelling")
                .iter()
                .any(|message| message.contains(&expected)),
            "{label}: {report:?}"
        );
    }
    let sequence = "crates/kestrike/src/index/sequence.rs";
    let split = source(
        sequence,
        "macro_rules! forward_seq_word {\n",
        "macro_rules! forward_seq_word {\n    () => {};\n",
    );
    refused(
        vec![(sequence, text(split))],
        "spelling",
        &format!("{sequence}: forward_seq_word! is not one arm"),
    );
    let kept = [
        ("another name for the type parameter", fill.replace("$atomic", "$word")),
        (
            "the arm without its `;`",
            fill.replace(footer, &footer.replace("    };\n}", "    }\n}")),
        ),
        (
            "a comment before the arm and a reflowed header",
            fill.replace(
                header,
                &header.replace(
                    "    ($atomic:ty, $fence:path) =>",
                    "    // The arm.\n    (\n        $atomic:ty,\n        $fence:path\n    ) =>",
                ),
            ),
        ),
        (
            "a second invocation after a comment",
            fill.replace(
                invocation,
                &format!(
                    "{invocation}\n// Another word.\nforward_fill_word!(std::sync::atomic::AtomicUsize, std::sync::atomic::fence);"
                ),
            ),
        ),
    ];
    for (label, planted) in kept {
        assert_ne!(planted, fill, "{label}");
        let (report, code) = checked(vec![(FILL, text(planted))]);
        assert_eq!(
            (code, member(&report, "refusals"), member(&report, "sites")),
            (0, &Value::Array(Vec::new()), &value("29")),
            "{label}"
        );
    }
}

#[test]
fn a_test_only_element_the_matcher_cuts_is_refused() {
    let visit = "    const VISIT: Ordering = Ordering::SeqCst;\n";
    let weak = "    #[cfg(not(test))]\n    const VISIT: Ordering = Ordering::Relaxed;\n";
    let nested = "        const VISIT: Ordering = Ordering::SeqCst;\n        VISIT\n";
    let store = "    record.store(INACTIVE, Ordering::Release);\n}";
    let relaxed = "    record.store(INACTIVE, Ordering::Relaxed);\n}";
    let load = "    decode(state.load(Ordering::Acquire), next_serial)\n}";
    let plants: [(&str, &str, &str, String); 9] = [
        (
            "an arm with an or-pattern after an arm with an or-pattern",
            FILL,
            ANCHOR,
            format!(
                "fn extra(n: u8) -> u8 {{\n    match n {{\n        2 | 3 => 2,\n        #[cfg(test)]\n        0 | 1 => 1,\n        _ => 0,\n    }}\n}}\n\n{ANCHOR}"
            ),
        ),
        (
            "a statement cut at a comma among its own generic arguments",
            GRACE,
            store,
            format!(
                "    #[cfg(test)]\n    pick::<u8, u8>({{ record.store(INACTIVE, Ordering::Release); 1 }});\n{relaxed}"
            ),
        ),
        (
            "an assignment cut at a comma among its own closure parameters",
            GRACE,
            store,
            format!(
                "    #[cfg(test)]\n    hook = |a, b| {{ record.store(INACTIVE, Ordering::Release); }};\n{relaxed}"
            ),
        ),
        (
            "a fn-pointer field cut at a comma among its own generic arguments",
            GRACE,
            store,
            format!(
                "    struct _S(#[cfg(test)] fn() -> W<u8, {{ record.store(INACTIVE, Ordering::Release); 1 }}>, u8);\n{relaxed}"
            ),
        ),
        (
            "a first arm cut at a comma among its own generic arguments",
            FILL,
            load,
            "    match next_serial {\n        #[cfg(test)]\n        0 => pick::<u8, u8>(decode(state.load(Ordering::Acquire), next_serial)),\n        _ => decode(state.load(Ordering::Relaxed), next_serial),\n    }\n}".to_owned(),
        ),
        (
            "a parameter among a macro's tokens",
            FILL,
            ANCHOR,
            format!(
                "with_probe!(; #[cfg(test)] B> fn extra(state: &AtomicU64) {{ state.load(Ordering::Relaxed); }});\n\n{ANCHOR}"
            ),
        ),
        (
            "a generic parameter",
            FILL,
            ANCHOR,
            format!("fn extra<A, #[cfg(test)] B>(a: A) -> A {{\n    a\n}}\n\n{ANCHOR}"),
        ),
        (
            "a statement cut at the comma of its closure parameters",
            FILL,
            ANCHOR,
            format!("fn extra() {{\n    #[cfg(test)]\n    let sum = |a, b| a + b;\n}}\n\n{ANCHOR}"),
        ),
        (
            "a tuple element cut at the comma of its generic arguments",
            GRACE,
            store,
            "    let _ = (a | b, #[cfg(test)] if pick::<u8, u8>() { record.store(INACTIVE, Ordering::Release); 1 } else { 2 });\n    record.store(INACTIVE, Ordering::Relaxed);\n}".to_owned(),
        ),
    ];
    let cut = "a test-only element whose end the matcher reads more than one way";
    for (label, path, old, new) in &plants {
        let (report, code) = checked(with_source(path, old, new));
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
        assert!(
            messages_of(&report, "spelling")
                .iter()
                .any(|message| message.contains(cut)),
            "{label}: {report:?}"
        );
    }
    refused(
        with_source(
            FILL,
            ANCHOR,
            &format!(
                "with_probe!(; #[cfg(test)] B> fn extra(state: &AtomicU64) {{ state.load(Ordering::Acquire); }});\n\n{ANCHOR}"
            ),
        ),
        "unrowed site",
        ACQUIRE_UNROWED,
    );
    let compared = format!(
        "{weak}    #[cfg(test)]\n    const VISIT: Ordering = if 1 > 0 {{\n{nested}    }} else {{\n        Ordering::Relaxed\n    }};\n"
    );
    let arm = "    match next_serial {\n        #[cfg(test)]\n        0 | 1 => decode(state.load(Ordering::Acquire), next_serial),\n        _ => decode(state.load(Ordering::Relaxed), next_serial),\n    }\n}";
    let whole = format!("{weak}    #[cfg(test)]\n    const VISIT: Ordering = Ordering::SeqCst;\n");
    for (label, path, old, new, id) in [
        (
            "a const whose initializer holds a comparison",
            GRACE,
            visit,
            compared.as_str(),
            "grace-visit",
        ),
        (
            "an or-pattern first arm that holds a row's find",
            FILL,
            load,
            arm,
            "fill-observe",
        ),
        ("a const", GRACE, visit, whole.as_str(), "grace-visit"),
    ] {
        let (report, code) = checked(with_source(path, old, new));
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
        assert!(
            messages_of(&report, "find")
                .iter()
                .any(|message| message.contains(&format!("{id}: its find occurs 0 times"))),
            "{label}: {report:?}"
        );
        assert!(
            refusals_of(&report, "spelling").is_empty(),
            "{label}: {report:?}"
        );
    }
    let first = "fn extra(n: u8) -> u8 {\n    match n {\n        #[cfg(test)]\n        0 | 1 => 1,\n        _ => 0,\n    }\n}\n\n";
    accepted(with_source(FILL, ANCHOR, &format!("{first}{ANCHOR}")));
    let inner = "#[cfg(test)]\nmod probes {\n    #[cfg(all(test, loom))]\n    const ROOM: usize = 1 << 12;\n}\n\n";
    accepted(with_source(FILL, ANCHOR, &format!("{inner}{ANCHOR}")));
    for (label, whole) in [
        (
            "an extern fn with a comma in its generics",
            "#[cfg(test)]\nextern \"C\" fn probe<A, B>() {}\n\n",
        ),
        (
            "an extern fn with no ABI",
            "#[cfg(test)]\nextern fn probe<A, B>() {}\n\n",
        ),
    ] {
        let (report, code) = checked(with_source(FILL, ANCHOR, &format!("{whole}{ANCHOR}")));
        assert_eq!(
            (code, member(&report, "refusals")),
            (0, &Value::Array(Vec::new())),
            "{label}"
        );
    }
}

#[test]
fn the_text_of_a_test_only_element_after_its_first_block_is_a_stated_limit() {
    let store = "    record.store(INACTIVE, Ordering::Release);\n}";
    let weak = "    record.store(INACTIVE, Ordering::Relaxed);\n}";
    for (label, kept) in [
        (
            "the else of an if",
            "let _ = if skip() { 0 } else { record.store(INACTIVE, Ordering::Release); 1 };",
        ),
        (
            "a loop body after a struct pattern",
            "for Probe { n } in probes() { record.store(INACTIVE, Ordering::Release); }",
        ),
    ] {
        let (report, code) = checked(with_source(
            GRACE,
            store,
            &format!("    #[cfg(test)]\n    {kept}\n{weak}"),
        ));
        assert_eq!(
            (code, member(&report, "refusals")),
            (0, &Value::Array(Vec::new())),
            "{label}"
        );
    }
}

#[test]
fn an_ordering_type_in_a_type_position_is_no_spelling() {
    let pick =
        format!("fn pick(_: Option<Ordering>) -> Option<Ordering> {{\n    None\n}}\n\n{ANCHOR}");
    let (report, _) = checked(with_source(FILL, ANCHOR, &pick));
    assert_eq!(*member(&report, "refusals"), Value::Array(Vec::new()));
}

#[test]
fn a_cataloged_release_weakened_in_the_source_is_refused_by_row() {
    refused(
        with_source(
            GRACE,
            "record.store(INACTIVE, Ordering::Release);",
            "record.store(INACTIVE, Ordering::Relaxed);",
        ),
        "find",
        "grace-unpin: its find occurs 0 times",
    );
}

#[test]
fn an_emptied_fill_forwarder_is_refused() {
    refused(
        with_source(FILL, "$fence(Ordering::Acquire);", ""),
        "find",
        "fill-forward-fence: its find occurs 0 times",
    );
}

#[test]
fn a_find_that_occurs_twice_is_refused() {
    let spare = format!(
        "fn spare<W: EraWord>(record: &W) {{\n    // record.store(INACTIVE, Ordering::Release);\n}}\n\n{UNPIN}"
    );
    refused(
        with_source(GRACE, UNPIN, &spare),
        "find",
        "grace-unpin: its find occurs 2 times",
    );
}

#[test]
fn a_find_whose_site_moved_to_a_comment_holds_no_site() {
    refused(
        with_source(
            GRACE,
            "    record.store(INACTIVE, Ordering::Release);\n}",
            "    // record.store(INACTIVE, Ordering::Release);\n    record.store(INACTIVE, Ordering::Relaxed);\n}",
        ),
        "find",
        "grace-unpin: its find holds 0 sites",
    );
}

#[test]
fn a_find_that_holds_two_sites_is_refused() {
    refused(
        with_catalog(|catalog| {
            let planted = row(catalog, "grace-start");
            planted.insert(
                "find",
                string("const START: Ordering = Ordering::SeqCst;\n    const VISIT: Ordering = Ordering::SeqCst;"),
            );
            planted.insert(
                "replace",
                string("const START: Ordering = Ordering::Acquire;\n    const VISIT: Ordering = Ordering::SeqCst;"),
            );
        }),
        "find",
        "grace-start: its find holds 2 sites",
    );
}

fn field(catalog: &mut Value, id: &str, key: &str) -> String {
    match row(catalog, id).get(key) {
        Some(Value::String(text)) => text.to_string(),
        found => panic!("{id} holds {key}: {found:?}"),
    }
}

#[test]
fn a_replace_that_weakens_seqcst_to_relaxed_is_refused() {
    refused(
        with_catalog(|catalog| {
            row(catalog, "grace-visit").insert(
                "replace",
                string("const VISIT: Ordering = Ordering::Relaxed;"),
            );
        }),
        "step",
        "grace-visit: its replace is not its find after one load step",
    );
    refused(
        with_catalog(|catalog| {
            let replace = field(catalog, "grace-unpin", "replace").replace("INACTIVE", "0");
            row(catalog, "grace-unpin").insert("replace", string(&replace));
        }),
        "step",
        "grace-unpin: its replace is not its find after one store step",
    );
}

#[test]
fn an_op_the_matcher_reads_otherwise_is_refused() {
    refused(
        with_catalog(|catalog| {
            let planted = row(catalog, "grace-pin-store");
            planted.insert("op", string("load"));
            planted.insert(
                "replace",
                string("const PIN_STORE: Ordering = Ordering::Acquire;"),
            );
        }),
        "step",
        "grace-pin-store: its site is a store, the row says load",
    );
}

#[test]
fn a_site_whose_op_the_matcher_cannot_read_is_refused() {
    let credit = source(
        CREDIT,
        "map.fetch_or(bits, Ordering::SeqCst);",
        "let order = Ordering::SeqCst;\n    map.fetch_or(bits, order);",
    );
    let planted = catalog_with(|catalog| {
        let planted = row(catalog, "credit-reset-flag");
        planted.insert("find", string("let order = Ordering::SeqCst;"));
        planted.insert("replace", string("let order = Ordering::AcqRel;"));
    });
    refused(
        vec![(CREDIT, text(credit)), (CATALOG, text(planted))],
        "step",
        "credit-reset-flag: the matcher reads no op for its site",
    );
}

#[test]
fn a_strength_constant_takes_its_op_from_the_code() {
    for (op, step) in [("store", "Release"), ("rmw", "AcqRel")] {
        refused(
            with_catalog(|catalog| {
                let planted = row(catalog, "credit-reload");
                planted.insert("op", string(op));
                planted.insert(
                    "replace",
                    string(&format!("const RELOAD: Ordering = Ordering::{step};")),
                );
            }),
            "step",
            &format!("credit-reload: its site is a load, the row says {op}"),
        );
    }
    let (report, code) = checked_at(&top(), vec![], &[]);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(*member(&report, "credited"), Value::Bool(false));
    assert!(
        messages_of(&report, "step")
            .iter()
            .any(|message| message.contains("credit-reload: the matcher reads no op for its site")),
        "{report:?}"
    );
}

#[test]
fn a_strength_constant_passed_to_two_ops_is_unread() {
    for path in ["S::VISIT", "S :: VISIT"] {
        let spare = format!(
            "fn spare<W: EraWord, S: Strength>(record: &W) {{\n    record.store(0, {path});\n}}\n\n{UNPIN}"
        );
        refused(
            with_source(GRACE, UNPIN, &spare),
            "step",
            "grace-visit: the matcher reads no op for its site",
        );
    }
}

#[test]
fn a_fence_row_that_keeps_the_call_is_refused() {
    refused(
        with_catalog(|catalog| {
            row(catalog, "fill-forward-fence")
                .insert("replace", string("$fence(Ordering::Relaxed);"));
        }),
        "step",
        "fill-forward-fence: its replace is not its find after one fence step",
    );
}

#[test]
fn a_site_in_two_rows_is_refused() {
    let mut committed_catalog = catalog();
    let find = field(&mut committed_catalog, "grace-visit", "find");
    let line = committed(GRACE)
        .split('\n')
        .position(|line| line.contains(&find))
        .expect("the grace file holds grace-visit's find")
        + 1;
    refused(
        with_catalog(|catalog| {
            let mut again = row(catalog, "grace-visit").clone();
            again.insert("id", string("grace-visit-again"));
            rows(catalog).push(Value::Object(again));
        }),
        "site rows",
        &format!("{GRACE}:{line}: Ordering::SeqCst has rows to ['Acquire', 'Acquire']"),
    );
}

#[test]
fn an_acqrel_site_needs_a_row_to_acquire_and_a_row_to_release() {
    let new = "map.fetch_or(bits, Ordering::AcqRel);";
    let credit = source(CREDIT, "map.fetch_or(bits, Ordering::SeqCst);", new);
    let one = |catalog: &mut Value| {
        let planted = row(catalog, "credit-reset-flag");
        planted.insert("find", string(new));
        planted.insert("replace", string(&new.replace("AcqRel", "Acquire")));
    };
    let with = |id: &'static str, replace: Option<String>| {
        move |catalog: &mut Value| {
            one(catalog);
            let mut added = row(catalog, "credit-reset-flag").clone();
            added.insert("id", string(id));
            if let Some(replace) = &replace {
                added.insert("replace", string(replace));
            }
            rows(catalog).push(Value::Object(added));
        }
    };
    let planted = |catalog: String| vec![(CREDIT, text(credit.clone())), (CATALOG, text(catalog))];
    refused(
        planted(catalog_with(one)),
        "site rows",
        "Ordering::AcqRel has rows to ['Acquire'], its steps are ['Acquire', 'Release']",
    );
    refused(
        planted(catalog_with(with("credit-reset-again", None))),
        "site rows",
        "has rows to ['Acquire', 'Acquire']",
    );
    let report = accepted(planted(catalog_with(with(
        "credit-reset-release",
        Some(new.replace("AcqRel", "Release")),
    ))));
    assert_eq!(
        (ids_of(&report).len(), member(&report, "sites")),
        (30, &value("29"))
    );
}

fn refused_in(root: &Path, plants: Plants<'_>, holds: &str) {
    refused_at(root, plants, "scope file", holds);
}

fn lacks(path: &str) -> String {
    format!("{path} is a production file the kernel package includes and files lacks")
}

/// `under_the_stop` returns the remaining `scope file` messages after removing the refusal that
/// `files` lacks [`STEPS`]. It requires that refusal once, a `stop` starting with `place` and an
/// empty `excluded` list.
fn under_the_stop(report: &Value, place: &str) -> Vec<String> {
    let Value::String(line) = member(report, "stop") else {
        panic!("the stop's line is a string: {report:?}");
    };
    assert!(line.to_string().starts_with(place), "{place}: {line}");
    assert_eq!(*member(report, "excluded"), names(&[]), "{place}");
    let mut listed = messages_of(report, "scope file");
    let all = listed.len();
    listed.retain(|message| *message != lacks(STEPS));
    assert_eq!(all, listed.len() + 1, "{place}: {report:?}");
    listed
}

/// `stopped_at` checks the report in `found.0` and the exit code in `found.1`. It requires a
/// `stop` starting with `place`, exit 1 and the one refusal that `files` lacks [`STEPS`].
fn stopped_at(found: &(Value, u8), place: &str) {
    let (report, code) = found;
    assert_eq!(*code, 1, "{place}: {report:?}");
    assert_eq!(under_the_stop(report, place), Vec::<String>::new());
    assert_eq!(items(member(report, "refusals")).len(), 1, "{place}");
}

fn undeclared(path: &str) -> String {
    format!("the kernel package includes {path} and no module file declares it")
}

#[test]
fn a_production_file_the_package_includes_and_files_lacks_is_refused() {
    let scratch = planted_package(&[SLOT], None);
    refused_in(
        &root_of(&scratch),
        vec![],
        &format!("{SLOT} is a production file"),
    );
}

#[test]
fn an_include_macro_in_a_package_source_is_refused() {
    for planted in [
        "include!(\"{up}crates/kestrike/src/storage/slot.rs\");\n",
        "use std::include as inc;\ninc!(\"{up}crates/kestrike/src/storage/slot.rs\");\n",
    ] {
        let scratch = planted_package(&[], Some(planted));
        refused_in(
            &root_of(&scratch),
            vec![],
            "an include! macro, whose source the scope rule does not read",
        );
    }
}

#[test]
fn a_model_support_file_the_package_includes_is_excluded() {
    let model = "crates/kestrike/src/storage/credit_model.rs";
    let scratch = planted_package(&[model, CREDIT], None);
    let (report, code) = checked_at(&root_of(&scratch), vec![], EXTERNAL);
    assert_eq!(
        (code, member(&report, "excluded")),
        (0, &names(&[model, STEPS])),
        "{report:?}"
    );
}

#[test]
fn a_commented_declaration_declares_nothing() {
    let planted = "// mod credit_steps;\n// #[path = \"credit_steps.rs\"]\nconst _DECLARED: &str = \"mod credit_steps;\";\nmod credit;\n";
    let (report, code) = checked(with_source(
        STORAGE,
        "\nmod credit;\n",
        &format!("\n{planted}"),
    ));
    assert_eq!(
        (code, member(&report, "excluded")),
        (0, &names(&[STEPS])),
        "{report:?}"
    );
}

#[test]
fn a_module_declaration_inside_a_macro_is_refused() {
    let moved = source(
        STORAGE,
        "\nmod fill;\n",
        "\n#[path = \"fill_v2.rs\"]\nmod fill;\n",
    );
    let storage = committed(STORAGE);
    let plants = [
        (
            "an unexpanded definition beside a redirected module",
            format!("{moved}macro_rules! decoy {{\n    () => {{\n        mod fill;\n    }};\n}}\n"),
        ),
        (
            "a definition in parentheses",
            format!("{moved}macro_rules! decoy (\n    () => {{\n        mod fill;\n    }};\n);\n"),
        ),
        (
            "a definition named by a raw identifier",
            format!(
                "{moved}macro_rules! r#decoy {{\n    () => {{\n        mod fill;\n    }};\n}}\n"
            ),
        ),
        (
            "a definition with a spaced bang",
            format!(
                "{moved}macro_rules ! decoy {{\n    () => {{\n        mod fill;\n    }};\n}}\n"
            ),
        ),
        (
            "an invocation that drops its tokens",
            format!("{moved}ignore! {{\n    mod fill;\n}}\n"),
        ),
        (
            "an invocation in parentheses",
            format!("{moved}const _DECOY: &str = stringify!(mod fill;);\n"),
        ),
        (
            "an invoked definition beside a test-only declaration",
            format!(
                "{storage}macro_rules! live {{\n    () => {{\n        #[cfg(not(test))]\n        mod credit_steps;\n    }};\n}}\nlive!();\n"
            ),
        ),
        (
            "a path attribute in a definition",
            format!(
                "{storage}macro_rules! live {{\n    () => {{\n        #[path = \"credit_steps.rs\"]\n        mod steps_live;\n    }};\n}}\nlive!();\n"
            ),
        ),
        (
            "a module named by a fragment",
            format!(
                "{storage}macro_rules! declare {{\n    ($name:ident) => {{\n        mod $name;\n    }};\n}}\ndeclare!(credit_steps);\n"
            ),
        ),
        (
            "a module whose `;` the macro supplies",
            format!("{storage}#[cfg(not(all(test, loom)))]\ndeclare!(mod credit_steps);\n"),
        ),
        (
            "a module a macro declares from an inline block",
            format!(
                "{storage}macro_rules! child {{\n    ($kw:tt $name:ident $body:tt) => {{\n        $kw $name;\n    }};\n}}\nchild!(mod credit_steps {{}});\n"
            ),
        ),
        (
            "an inline module in a definition",
            format!(
                "{storage}macro_rules! plain {{\n    () => {{\n        mod inner {{}}\n    }};\n}}\nplain!();\n"
            ),
        ),
    ];
    for (label, planted) in plants {
        let (report, code) = checked(vec![(STORAGE, text(planted))]);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
        assert!(
            messages_of(&report, "scope file")
                .iter()
                .any(|message| message.contains(MACRO_TOKENS)),
            "{label}: {report:?}"
        );
    }
    let plain = |invoked: &str| {
        format!(
            "{storage}macro_rules! plain {{\n    () => {{\n        fn helper() {{}}\n    }};\n}}\n{invoked}\n"
        )
    };
    accepted(vec![(
        STORAGE,
        text(plain("fn user() {\n    plain!();\n}")),
    )]);
    let report = refused(
        vec![(STORAGE, text(plain("plain!();")))],
        "reference",
        "no model source of storage::fill_model::two_owners_on_one_key_and_a_servicer can be read",
    );
    assert_eq!(messages_of(&report, "scope file"), Vec::<String>::new());
}

#[test]
fn a_declaration_in_an_inline_module_loads_from_that_modules_directory() {
    let moved = source(
        STORAGE,
        "\nmod fill;\n",
        "\n#[path = \"fill_v2.rs\"]\nmod fill;\n",
    );
    refused(
        vec![(
            STORAGE,
            text(format!("{moved}mod inner {{\n    mod fill;\n}}\n")),
        )],
        "scope file",
        &undeclared(FILL),
    );
    let storage = committed(STORAGE);
    let nested = "mod nested {\n    mod credit_steps;\n}\n";
    let report = accepted(vec![(STORAGE, text(format!("{storage}{nested}")))]);
    assert_eq!(*member(&report, "excluded"), names(&[STEPS]));
    let line = |planted: &str| {
        let before = &planted[..planted.find("#[path").expect("a path attribute")];
        storage.matches('\n').count() + before.matches('\n').count() + 1
    };
    let attributed = "mod nested {\n    #[path = \"credit_steps.rs\"]\n    mod steps;\n}\n";
    let found = checked(vec![(STORAGE, text(format!("{storage}{attributed}")))]);
    stopped_at(&found, &format!("{STORAGE}:{}: ", line(attributed)));
    let climbing = "mod nested {\n    mod deeper {\n        #[path = \"../../credit_steps.rs\"]\n        mod steps;\n    }\n}\n";
    let climbs = || vec![(STORAGE, text(format!("{storage}{climbing}")))];
    let scratch = planted_package(&[], Some(""));
    let place = format!("{STORAGE}:{}: ", line(climbing));
    stopped_at(&checked_at(&root_of(&scratch), climbs(), EXTERNAL), &place);
    let deeper = root_of(&scratch).join("crates/kestrike/src/storage/nested/deeper");
    fs::create_dir_all(deeper).expect("the inline modules' directories are made");
    stopped_at(&checked_at(&root_of(&scratch), climbs(), EXTERNAL), &place);
}

#[test]
fn a_module_declared_by_a_raw_identifier_loads_its_file() {
    let storage = committed(STORAGE);
    for (label, declaration) in [
        ("a declaration", "mod r#credit_steps;"),
        (
            "a path attribute",
            "#[path = \"credit_steps.rs\"]\nmod r#steps;",
        ),
        (
            "an inline module",
            "mod r#storage {\n    #[path = \"../credit_steps.rs\"]\n    mod steps;\n}",
        ),
    ] {
        let scratch = planted_package(&[], Some(""));
        let inline = root_of(&scratch).join("crates/kestrike/src/storage/storage");
        fs::create_dir_all(inline).expect("the inline module's directory is made");
        let plants = vec![(
            STORAGE,
            text(format!("{storage}#[cfg(not(test))]\n{declaration}\n")),
        )];
        let (report, code) = checked_at(&root_of(&scratch), plants, EXTERNAL);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
        assert!(
            messages_of(&report, "scope file").contains(&lacks(STEPS)),
            "{label}: {report:?}"
        );
    }
    accepted(with_source(STORAGE, "\nmod fill;\n", "\nmod r#fill;\n"));
    refused(
        vec![(
            STORAGE,
            text(format!(
                "{storage}ignore! {{\n    mod r#credit_steps;\n}}\n"
            )),
        )],
        "scope file",
        MACRO_TOKENS,
    );
}

#[test]
fn a_parent_that_declares_a_file_by_path_makes_it_production() {
    let scratch = planted_package(&[SLOT], None);
    refused_in(
        &root_of(&scratch),
        with_source(
            STORAGE,
            "\nmod slot;\n",
            "\n#[path = \"slot.rs\"]\nmod slot_file;\n",
        ),
        &format!("{SLOT} is a production file"),
    );
}

#[test]
fn a_directory_module_is_classified_by_its_parent() {
    let include = "crates/kestrike/src/storage/planted/mod.rs";
    let scratch = planted_package(&[include], None);
    let root = root_of(&scratch);
    refused_in(
        &root,
        with_source(STORAGE, "\nmod slot;\n", "\nmod slot;\nmod planted;\n"),
        &lacks(include),
    );
    let (report, code) = checked_at(
        &root,
        with_source(
            STORAGE,
            "\nmod slot;\n",
            "\nmod slot;\n#[cfg(test)]\nmod planted;\n",
        ),
        EXTERNAL,
    );
    assert_eq!(code, 0, "{report:?}");
    assert!(
        items(member(&report, "excluded")).contains(&string(include)),
        "{report:?}"
    );
}

#[test]
fn a_crate_root_or_another_directory_declares_an_include() {
    let include = "crates/kestrike/src/planted.rs";
    let scratch = planted_package(&[include], None);
    refused_in(
        &root_of(&scratch),
        vec![(LIB, text(format!("{}\nmod planted;\n", committed(LIB))))],
        &lacks(include),
    );
    refused(
        vec![(
            LIB,
            text(format!(
                "{}\n#[path = \"storage/credit_steps.rs\"]\nmod steps;\n",
                committed(LIB)
            )),
        )],
        "scope file",
        &lacks(STEPS),
    );
    refused(
        vec![(
            STORAGE,
            text(format!(
                "{}\n#[path = r\"credit_steps.rs\"]\nmod steps;\n",
                committed(STORAGE)
            )),
        )],
        "scope file",
        &format!("{STORAGE} holds a path attribute the scope rule cannot read"),
    );
    refused(
        vec![(
            STORAGE,
            text(format!(
                "{}\n#[path = \"credit\\x5fsteps.rs\"]\nmod steps;\n",
                committed(STORAGE)
            )),
        )],
        "scope file",
        "the path attribute holds an escape the scope rule cannot read",
    );
}

#[test]
fn a_file_declared_only_from_another_directory_is_refused() {
    let holder = "crates/kestrike/src/failover/reconcile_tests.rs";
    let moved = source(
        STORAGE,
        "\nmod fill;\n",
        "\n#[path = \"fill_v2.rs\"]\nmod fill;\n",
    );
    let decoy = format!(
        "{}\n#[path = \"../storage/fill.rs\"]\nmod decoy;\n",
        committed(holder)
    );
    refused(
        vec![(STORAGE, text(moved)), (holder, text(decoy))],
        "scope file",
        &format!(
            "{FILL} is declared only by a path attribute outside its module files and the crate root"
        ),
    );
}

fn listed_files() -> Vec<String> {
    items(get(&catalog(), "files"))
        .iter()
        .map(|path| match path {
            Value::String(path) => path.to_string(),
            _ => panic!("a listed file is a string: {path:?}"),
        })
        .collect()
}

#[test]
fn an_included_file_is_classified_through_its_chain_to_the_crate_root() {
    let storage_files: Vec<String> = listed_files()
        .into_iter()
        .filter(|path| path.contains("/storage/"))
        .collect();
    let moved = source(
        STORAGE,
        "\nmod fill;\n",
        "\n#[path = \"fill_v2.rs\"]\nmod fill;\n",
    );
    refused(
        vec![
            (STORAGE, text(moved)),
            (
                "crates/kestrike/src/storage/lib.rs",
                text("mod fill;\n".to_owned()),
            ),
        ],
        "scope file",
        &undeclared(FILL),
    );
    let redirected = source(
        TREE,
        "pub mod storage;",
        "#[path = \"storage_v2/mod.rs\"]\npub mod storage;",
    );
    for (label, extra) in [
        ("a redirected directory", None),
        (
            "a declaration beside the source directory",
            Some(("crates/kestrike/src.rs", text("mod storage;\n".to_owned()))),
        ),
    ] {
        let mut plants = vec![(TREE, text(redirected.clone()))];
        plants.extend(extra);
        let (report, code) = checked(plants);
        let messages = messages_of(&report, "scope file");
        assert_eq!(code, 1, "{label}: {report:?}");
        let joined = messages.join(" ");
        for path in storage_files.iter().map(String::as_str).chain([STEPS]) {
            assert!(
                joined.contains(&undeclared(path)),
                "{label}: {path}: {messages:?}"
            );
        }
        assert!(
            !messages
                .iter()
                .any(|message| message.contains("index/sequence.rs")),
            "{label}: {messages:?}"
        );
        assert_eq!(
            *member(&report, "excluded"),
            Value::Array(Vec::new()),
            "{label}"
        );
    }
    let tested = source(TREE, "pub mod storage;", "#[cfg(test)]\npub mod storage;");
    let (report, code) = checked(vec![(TREE, text(tested.clone()))]);
    let mut excluded: Vec<&str> = storage_files
        .iter()
        .map(String::as_str)
        .chain([STEPS])
        .collect();
    excluded.sort_unstable();
    assert_eq!(
        (code, member(&report, "excluded")),
        (1, &names(&excluded)),
        "{report:?}"
    );
    refused(
        vec![(TREE, text(tested))],
        "scope file",
        &format!("{FILL} is listed and the kernel package includes no production file there"),
    );
    let sibling = "crates/kestrike/src/storage.rs";
    let by_path = source(
        TREE,
        "pub mod storage;",
        "#[path = \"storage.rs\"]\npub mod storage;",
    );
    refused(
        vec![
            (TREE, text(by_path.clone())),
            (sibling, text(committed(STORAGE))),
        ],
        "scope file",
        &undeclared(FILL),
    );
    let (report, _) = checked(vec![
        (TREE, text(by_path)),
        (
            sibling,
            text("#[path = \"storage/fill.rs\"]\nmod fill;\n".to_owned()),
        ),
    ]);
    let about_fill: Vec<String> = items(member(&report, "refusals"))
        .iter()
        .filter_map(|entry| match get(entry, "message") {
            Value::String(message) => Some(message.to_string()),
            _ => None,
        })
        .filter(|message| {
            message.starts_with(&format!("the kernel package includes {FILL} "))
                || message.starts_with(FILL)
        })
        .collect();
    assert!(about_fill.is_empty(), "{about_fill:?}");
    let report = accepted(with_source(
        TREE,
        "pub mod storage;",
        "#[path = \"storage/mod.rs\"]\npub mod storage;",
    ));
    assert_eq!(
        (member(&report, "sites"), member(&report, "excluded")),
        (&value("29"), &names(&[STEPS]))
    );
    let storage = committed(STORAGE);
    refused(
        vec![
            (
                STORAGE,
                text(format!("{storage}#[path = \"via.rs\"]\nmod via;\n")),
            ),
            (
                "crates/kestrike/src/storage/via.rs",
                text("mod credit_steps;\n".to_owned()),
            ),
        ],
        "scope file",
        &lacks(STEPS),
    );
    refused(
        vec![(
            TREE,
            text(format!(
                "{}\n#[path = \"storage/credit_steps.rs\"]\nmod steps;\n",
                committed(TREE)
            )),
        )],
        "scope file",
        &lacks(STEPS),
    );
    let before = source(
        STORAGE,
        "#[cfg(all(test, loom))]\nmod credit_steps;",
        "#[path = \"credit_steps.rs\"]\n#[cfg(all(test, loom))]\nmod credit_steps;",
    );
    let report = accepted(vec![(STORAGE, text(before))]);
    assert_eq!(*member(&report, "excluded"), names(&[STEPS]));
    let extra = "crates/kestrike/src/storage/helpers/extra.rs";
    let helpers = || {
        (
            "crates/kestrike/src/storage/helpers/mod.rs",
            text("mod extra;\n".to_owned()),
        )
    };
    let scratch = planted_package(&[extra], None);
    let root = root_of(&scratch);
    let (report, code) = checked_at(
        &root,
        vec![
            (
                STORAGE,
                text(format!("{storage}#[cfg(test)]\nmod helpers;\n")),
            ),
            helpers(),
        ],
        EXTERNAL,
    );
    assert_eq!(
        (code, member(&report, "refusals")),
        (0, &Value::Array(Vec::new())),
        "{report:?}"
    );
    assert!(
        items(member(&report, "excluded")).contains(&string(extra)),
        "{report:?}"
    );
    refused_in(
        &root,
        vec![
            (STORAGE, text(format!("{storage}mod helpers;\n"))),
            helpers(),
        ],
        &lacks(extra),
    );
    refused_in(&root, vec![helpers()], &undeclared(extra));
}

#[test]
fn a_scoped_file_that_loads_other_source_is_refused() {
    for (label, loaded) in [
        ("an include! macro", "include!(\"fill_peek.rs\");"),
        ("a child module", "mod extra;"),
        ("a child module named by a raw identifier", "mod r#extra;"),
        (
            "a renamed include macro",
            "use std::include as inc;\ninc!(\"fill_peek.rs\");",
        ),
        (
            "an include macro renamed from its raw identifier",
            "use std::r#include as inc;\ninc!(\"fill_peek.rs\");",
        ),
        (
            "a child module a macro names by a fragment",
            "macro_rules! child {\n    ($name:ident) => {\n        mod $name;\n    };\n}\nchild!(extra);",
        ),
        (
            "a child module whose `;` a macro supplies",
            "declare!(mod extra);",
        ),
        (
            "a child module a macro declares from an inline block",
            "child!(mod extra {});",
        ),
        ("an inline module", "mod extra {}"),
        (
            "a module by path",
            "#[path = \"fill_extra.rs\"]\nmod extra;",
        ),
    ] {
        for holds in [
            format!("{FILL}:"),
            "can load source that the catalog does not scope".to_owned(),
        ] {
            let (report, code) =
                checked(with_source(FILL, ANCHOR, &format!("{loaded}\n\n{ANCHOR}")));
            assert_eq!(code, 1, "{label}: {report:?}");
            assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
            assert!(
                messages_of(&report, "scope file")
                    .iter()
                    .any(|message| message.contains(&holds)),
                "{label}: {holds:?} in {report:?}"
            );
        }
    }
    for (label, kept) in [
        ("a test-only child module", "#[cfg(test)]\nmod fill_probes;"),
        ("a fn named by the raw identifier mod", "fn r#mod() {}"),
        (
            "a test-only module declared by path before its test attribute",
            "#[path = \"probes.rs\"]\n#[cfg(test)]\nmod fill_probes;",
        ),
    ] {
        let (report, code) = checked(with_source(FILL, ANCHOR, &format!("{kept}\n\n{ANCHOR}")));
        assert_eq!(
            (code, member(&report, "refusals")),
            (0, &Value::Array(Vec::new())),
            "{label}"
        );
    }
}

#[test]
fn an_include_no_module_file_declares_is_refused() {
    let include = "crates/kestrike/src/storage/undeclared.rs";
    let scratch = planted_package(&[include], None);
    let root = root_of(&scratch);
    refused_in(&root, vec![], &undeclared(include));
    refused_in(
        &root,
        vec![(STORAGE, Plant::Refused)],
        &format!("{STORAGE} cannot be read to classify {include}"),
    );
    let extra = "crates/kestrike/src/storage/extra.rs";
    let scratch = planted_package(&[extra], None);
    refused_in(
        &root_of(&scratch),
        vec![(
            STORAGE,
            text(format!(
                "{}\n#[cfg(test)]\n#[path = \"tests/extra.rs\"]\nmod extra;\n",
                committed(STORAGE)
            )),
        )],
        &undeclared(extra),
    );
    let scratch = planted_package(&["undeclared.rs"], None);
    refused_in(&root_of(&scratch), vec![], &undeclared("undeclared.rs"));
}

/// Writes `contents` to a new file at `path`, which no entry may hold yet.
fn create(path: &Path, contents: &str) {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(contents.as_bytes())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

#[test]
fn a_path_attribute_the_include_scanner_misses_is_refused() {
    let slot = "{up}crates/kestrike/src/storage/slot.rs";
    let missed = "kernels/src/planted.rs:1: a path attribute the include scanner misses";
    let plants = [
        (
            "a raw string",
            format!("#[path = r\"{slot}\"]\nmod m0;\n"),
            missed,
        ),
        (
            "other spacing",
            format!("#[path  =  \"{slot}\"]\nmod m0;\n"),
            missed,
        ),
        (
            "a conditional attribute",
            format!("#[cfg_attr(kernel = \"x\", path = \"{slot}\")]\nmod m0;\n"),
            missed,
        ),
        (
            "a commented include beside a missed one",
            format!("/*\n#[path = \"{{up}}{CREDIT}\"]\n*/\n#[path = r\"{slot}\"]\nmod m0;\n"),
            "kernels/src/planted.rs:2: the include scanner reads a path attribute outside live code",
        ),
        (
            "an escaped include",
            "#[path = \"{up}crates/kestrike/src/storage/sl\\x6ft.rs\"]\nmod m0;\n".to_owned(),
            "kernels/src/planted.rs:1: the include path",
        ),
    ];
    for (label, planted, message) in &plants {
        let scratch = planted_package(&[], Some(planted));
        let (report, code) = checked_at(&root_of(&scratch), vec![], EXTERNAL);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
        assert!(
            messages_of(&report, "scope file")
                .iter()
                .any(|found| found.contains(message)),
            "{label}: {report:?}"
        );
    }
    let scratch = planted_package(&[], Some("#[path = \"extra.inc\"]\nmod extra;\n"));
    create(
        &package_of(&scratch).join("src/extra.inc"),
        &format!(
            "#[path = \"../{}crates/kestrike/src/storage/slot.rs\"]\nmod m0;\n",
            "../".repeat(5)
        ),
    );
    refused_in(
        &root_of(&scratch),
        vec![],
        "the include 'extra.inc' is no Rust source of the package the scan reads",
    );
}

#[test]
fn a_directory_named_like_a_source_is_skipped() {
    let scratch = planted_package(&[], Some(""));
    fs::create_dir(package_of(&scratch).join("src/spare.rs")).expect("the directory is made");
    let (report, code) = checked_at(&root_of(&scratch), vec![], EXTERNAL);
    assert_eq!(
        (code, member(&report, "refusals")),
        (0, &Value::Array(Vec::new())),
        "{report:?}"
    );
}

#[test]
fn a_listed_file_the_package_does_not_include_is_refused() {
    let scratch = planted_package(&[], None);
    refused_in(
        &root_of(&scratch),
        with_catalog(|catalog| match object(catalog).get_mut("files") {
            Some(Value::Array(files)) => files.push(string(SLOT)),
            _ => panic!("the catalog lists files"),
        }),
        "slot.rs is listed and the kernel package includes no production file",
    );
}

#[test]
fn an_include_outside_the_repository_is_refused() {
    let scratch = planted_package(&["../outside.rs"], None);
    refused_in(&root_of(&scratch), vec![], "outside the repository");
}

#[test]
fn an_unreadable_scope_file_is_refused() {
    refused(
        vec![(FILL, Plant::Refused)],
        "scope file",
        &format!("{FILL} cannot be read"),
    );
    let (report, _) = checked(vec![(FILL, Plant::Refused)]);
    assert!(refusals_of(&report, "row").is_empty(), "{report:?}");
    assert!(refusals_of(&report, "find").is_empty(), "{report:?}");
    assert!(
        refusals_of(&report, "unrowed site").is_empty(),
        "{report:?}"
    );
    assert_eq!(disposition(&report, "fill-observe"), string("unrun"));
}

#[test]
fn an_empty_scoped_file_refuses_each_of_its_rows() {
    let (report, code) = checked(vec![(FILL, text(String::new()))]);
    assert_eq!(code, 1, "{report:?}");
    let refused_ids: BTreeSet<String> = messages_of(&report, "find")
        .iter()
        .map(|message| message.split(':').next().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(refused_ids, fill_ids().into_iter().collect());
    refused(
        vec![(FILL, text(String::new()))],
        "find",
        &format!("fill-observe: its find occurs 0 times in {FILL}"),
    );
}

#[test]
fn a_word_inside_a_path_attribute_belongs_to_its_refusal() {
    let loaded = "#[cfg_attr(include, path = \"fill_extra.rs\")]\nmod extra;\n\n";
    let planted = source(FILL, ANCHOR, &format!("{loaded}{ANCHOR}"));
    let line = planted[..planted.find(loaded).expect("the plant stands")]
        .matches('\n')
        .count()
        + 1;
    let (report, code) = checked(vec![(FILL, text(planted))]);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        messages_of(&report, "scope file"),
        [
            lacks(STEPS),
            format!(
                "{FILL}:{line}: #[cfg_attr(include, path = can load source that the catalog does not scope"
            ),
            format!(
                "{FILL}:{}: mod can load source that the catalog does not scope",
                line + 1
            ),
        ]
    );
}

const FILL_MODEL: &str = "storage::fill_model::";
const CONTROL: &str =
    "storage::fill_model::negative_control_a_relaxed_departure_loses_the_owners_last_write";
const CUTOFF: &str = r#"{"lane": "genmc", "tests": ["cutoff-pinfirst"], "failure": "protection violated: a scan after the close missed an admitted interval's live pin"}"#;
const TERMINAL: &str = r#"{"lane": "genmc", "tests": ["terminal-own"], "failure": "a copy of the terminal removal's bare store was accepted under the old sequence"}"#;
const TORN: &str = r#"{"lane": "loom", "tests": ["index::scan_model::readers_return_no_copy_or_a_copy_of_one_stable_state_across_an_insert"], "failure": "torn copy of"}"#;
const GRACE_MODEL: &str = "crates/kestrike/src/storage/grace_model.rs";
const GRACE_TEST: &str =
    "storage::grace_model::pinned_readers_never_observe_a_released_anchor_or_a_reused_slot";

/// Sets row `id`'s disposition, whichever it holds, to `unrun` with `needs`, and drops its revision.
fn needing(catalog: &mut Value, id: &str, needs: Value) {
    let planted = row(catalog, id);
    for key in ["kill", "survives", "unrun", "revision"] {
        planted.remove(key);
    }
    let mut unrun = Object::new();
    unrun.insert("needs", needs);
    planted.insert("unrun", Value::Object(unrun));
}

/// The entry `base` with each of `fields` set over its own.
fn with(base: &str, fields: &[(&str, Value)]) -> Value {
    let mut entry = value(base);
    for (key, field) in fields {
        object(&mut entry).insert(*key, field.clone());
    }
    entry
}

fn list(entries: &[Value]) -> Value {
    Value::Array(entries.to_vec())
}

/// The report of the check over `plants`.
fn report_of(plants: Plants<'_>) -> Value {
    checked(plants).0
}

#[test]
fn a_catalog_with_every_row_decided_and_none_refused_credits() {
    let (report, code) = checked(with_catalog(survived));
    assert_eq!(
        (
            code,
            member(&report, "refusals"),
            member(&report, "unrun"),
            member(&report, "credited")
        ),
        (
            0,
            &Value::Array(Vec::new()),
            &Value::Array(Vec::new()),
            &Value::Bool(true)
        ),
        "{report:?}"
    );
    let (report, code) = checked(with_catalog(|catalog| {
        survived(catalog);
        row(catalog, "grace-visit").insert("revision", string("planted"));
    }));
    assert_eq!(
        (code, member(&report, "unrun"), member(&report, "credited")),
        (1, &Value::Array(Vec::new()), &Value::Bool(false)),
        "{report:?}"
    );
    assert_eq!(
        messages_of(&report, "revision"),
        ["grace-visit: its survives disposition records no revision"]
    );
}

/// A file listed outside the package's scope and a test that is no positive one are refused without a
/// read of either for its row: the reader is asked for the file once, by the walk that reads every
/// source of the crate for its path attributes, and for no model source of the test's module, which no
/// file of the crate holds.
#[test]
fn a_refused_path_or_test_is_never_read() {
    let spy = "storage::spy_model::a_test";
    let planted = catalog_with(|catalog| {
        match object(catalog).get_mut("files") {
            Some(Value::Array(files)) => files.push(string(SLOT)),
            _ => panic!("the catalog lists files"),
        }
        needing(
            catalog,
            "fill-observe",
            list(&[with(DEPARTED, &[("tests", names(&[spy]))])]),
        );
    });
    let spied = std::cell::RefCell::new(Vec::new());
    let spy_path = "crates/kestrike/src/storage/spy_model.rs";
    let committed_read = reader(vec![
        (
            STORAGE,
            text(format!(
                "{}#[cfg(all(test, loom))]\nmod spy_model;\n",
                committed(STORAGE)
            )),
        ),
        (spy_path, text("// The spied model.\n".to_owned())),
    ]);
    assert_eq!(
        module_source(spy, &committed_read),
        Some("// The spied model.\n".to_owned())
    );
    let read = |path: &str| {
        spied.borrow_mut().push(path.to_owned());
        if path == CATALOG {
            Ok(planted.clone())
        } else {
            committed_read(path)
        }
    };
    let (report, code) = linkless(check(&read, &top(), &top(), EXTERNAL, &package_sources));
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(*member(&report, "credited"), Value::Bool(false));
    let refused = messages_of(&report, "reference");
    assert!(
        refused
            .iter()
            .any(|message| message.contains(&format!("{spy} is no positive loom test"))),
        "{report:?}"
    );
    assert!(
        !refused
            .iter()
            .any(|message| message.contains("no model source of")),
        "{report:?}"
    );
    assert!(
        messages_of(&report, "scope file").contains(&format!(
            "{SLOT} is listed and the kernel package includes no production file there"
        )),
        "{report:?}"
    );
    let spied = spied.into_inner();
    assert_eq!(
        spied.iter().filter(|path| *path == SLOT).count(),
        1,
        "the walk of the crate's sources reads {SLOT} once and no row reads it: {spied:?}"
    );
    assert!(
        !spied.iter().any(|path| path.contains("spy_model")),
        "{spied:?}"
    );
    assert!(spied.iter().any(|path| path == STORAGE), "{spied:?}");
}

fn with_binding(id: &'static str, binding: &'static str) -> Plants<'static> {
    with_catalog(move |catalog| {
        row(catalog, id).insert("binding", string(binding));
    })
}

#[test]
fn an_unknown_binding_is_refused() {
    refused(
        with_binding("row-detach", "join-detach-acquire"),
        "reference",
        "row-detach: binding 'join-detach-acquire' binds no operation",
    );
}

#[test]
fn a_binding_of_another_file_is_refused() {
    sentence(
        with_binding("row-detach", "publication-install"),
        "reference",
        "row-detach: binding 'publication-install' binds no operation in crates/kestrike/src/storage/row.rs",
    );
}

/// A binding of another call is refused by the call its find lacks, a binding whose scope names another
/// item by its enclosing item, and a binding whose production entry lacks its call or its scope by
/// that lack.
#[test]
fn a_binding_of_another_operation_in_the_same_file_is_refused() {
    refused(
        with_binding("row-detach", "join-observers-acquire"),
        "reference",
        "row-detach: binding 'join-observers-acquire' binds 'self.observers.load', which its find lacks",
    );
    sentence(
        with_binding("row-detach", "join-observers-acquire"),
        "enclosing item",
        "row-detach: impl FillRow > fn observers resolves to 1 bodies, or its body lacks the find",
    );
    refused(
        with_binding("sequence-read-stable", "sequence-second-load"),
        "enclosing item",
        "sequence-read-stable: fn still resolves to 1 bodies, or its body lacks the find",
    );
    for field in ["call", "scope"] {
        let declared = detach_production(|entry| match entry.get_mut("production") {
            Some(Value::Object(production)) => {
                production.remove(field);
            }
            _ => panic!("the binding has a production entry"),
        });
        refused(
            vec![(super::GENMC, text(declared))],
            "reference",
            "row-detach: binding 'join-detach-release' holds no call or scope",
        );
    }
}

fn twins(catalog: &mut Value, id: &str) -> Vec<Value> {
    items(row(catalog, id).get("twin").expect("the row holds twins")).to_vec()
}

fn twin_field(twin: &Value, key: &str) -> Value {
    get(twin, key).clone()
}

/// Each twin that is no control of its lane, or whose steps are absent, zero or a boolean, is refused
/// by row and twin, and the row's site stays rowed; a twin without a string lane, and a twin list that
/// is no list of entries, are refused as such.
#[test]
fn a_twin_that_is_no_control_is_refused() {
    type Plant = fn(&mut Vec<Value>);
    let plants: [(&str, Plant); 8] = [
        ("a positive GenMC case", |twin| {
            object(&mut twin[1]).insert("test", string("join-production"));
        }),
        ("a Never litmus test", |twin| {
            object(&mut twin[2]).insert("test", string("F0-fill-terminal-production"));
        }),
        ("a positive loom test", |twin| {
            object(&mut twin[0]).insert(
                "test",
                string("storage::fill_model::two_owners_on_one_key_and_a_servicer"),
            );
        }),
        ("a loom control under the genmc lane", |twin| {
            let control = twin_field(&twin[0], "test");
            object(&mut twin[1]).insert("test", control);
        }),
        ("no steps", |twin| {
            object(&mut twin[0]).remove("steps");
        }),
        ("zero steps", |twin| {
            object(&mut twin[0]).insert("steps", value("0"));
        }),
        ("boolean steps", |twin| {
            object(&mut twin[0]).insert("steps", Value::Bool(true));
        }),
        ("a list for a test", |twin| {
            let control = twin_field(&twin[0], "test");
            object(&mut twin[0]).insert("test", list(&[control]));
        }),
    ];
    for (label, plant) in plants {
        let plants = with_catalog(|catalog| {
            let mut twin = twins(catalog, "fill-depart-release");
            plant(&mut twin);
            row(catalog, "fill-depart-release").insert("twin", Value::Array(twin));
        });
        let report = refused(plants, "reference", "fill-depart-release: twin");
        assert!(
            refusals_of(&report, "unrowed site").is_empty(),
            "{label}: {report:?}"
        );
    }
    sentence(
        with_catalog(|catalog| {
            let mut twin = twins(catalog, "fill-depart-release");
            object(&mut twin[0]).insert("steps", value("0"));
            row(catalog, "fill-depart-release").insert("twin", Value::Array(twin));
        }),
        "reference",
        &format!(
            "fill-depart-release: twin {{'lane': 'loom', 'test': '{CONTROL}', 'steps': 0}} is no loom twin with its steps"
        ),
    );
    refused(
        with_catalog(|catalog| {
            let mut twin = twins(catalog, "fill-depart-release");
            object(&mut twin[0]).insert("lane", names(&["loom"]));
            row(catalog, "fill-depart-release").insert("twin", Value::Array(twin));
        }),
        "reference",
        "fill-depart-release: a twin names no lane",
    );
    for twin in ["null", "\"join-relaxeddepart\"", r#"{"lane": "loom"}"#] {
        refused(
            with_catalog(|catalog| {
                row(catalog, "fill-depart-release").insert("twin", value(twin));
            }),
            "reference",
            "fill-depart-release: its twin is no list of lane entries",
        );
    }
}

#[test]
fn two_twins_in_one_lane_are_refused() {
    refused(
        with_catalog(|catalog| {
            let mut twin = twins(catalog, "grace-bump");
            let mut extra = twin[0].clone();
            object(&mut extra).insert("test", string("grace2-bumprelaxed"));
            twin.push(extra);
            row(catalog, "grace-bump").insert("twin", Value::Array(twin));
        }),
        "reference",
        "grace-bump: its twins name a lane twice",
    );
}

#[test]
fn a_kill_row_naming_a_loom_control_is_refused() {
    refused(
        with_catalog(|catalog| {
            decided(
                catalog,
                "fill-depart-release",
                "kill",
                list(&[with(DEPARTED, &[("tests", names(&[CONTROL]))])]),
            );
        }),
        "reference",
        &format!("{CONTROL} is no positive loom test"),
    );
}

/// A GenMC violation case is no positive test of an unrun or a kill entry, and a loom control is none of
/// a passed entry.
#[test]
fn an_entry_naming_a_violation_case_or_a_control_is_refused() {
    let early = || list(&[with(FREED, &[("tests", names(&["join-earlydetach"]))])]);
    refused(
        with_catalog(|catalog| needing(catalog, "row-detach", early())),
        "reference",
        "join-earlydetach is no positive genmc test",
    );
    refused(
        with_catalog(|catalog| decided(catalog, "row-detach", "kill", early())),
        "reference",
        "join-earlydetach is no positive genmc test",
    );
    let passed = format!(
        r#"{{"reason": "planted", "passed": [{{"lane": "loom", "tests": ["{CONTROL}"]}}]}}"#
    );
    refused(
        with_catalog(|catalog| decided(catalog, "row-detach", "survives", value(&passed))),
        "reference",
        &format!("{CONTROL} is no positive loom test"),
    );
}

/// A loom control stays no positive test when a record also lists it under `tests`, for a kill and for
/// a survivor.
#[test]
fn a_control_also_listed_under_tests_is_no_positive_test() {
    let mut records = value(&committed(super::OBLIGATIONS));
    let listed = match object(&mut records).get_mut("records") {
        Some(Value::Array(listed)) => listed,
        _ => panic!("the obligation records list records"),
    };
    let record = listed
        .iter_mut()
        .find(|entry| match entry {
            Value::Object(entry) => matches!(entry.get("controls"), Some(Value::Array(controls))
                if controls.iter().any(|control| *get(control, "test") == string(CONTROL))),
            _ => false,
        })
        .expect("a record lists the control");
    match object(record).get_mut("tests") {
        Some(Value::Array(tests)) => tests.push(string(CONTROL)),
        _ => panic!("the record lists tests"),
    }
    let records = json::dump(&records);
    let passed = format!(
        r#"{{"reason": "planted", "passed": [{{"lane": "loom", "tests": ["{CONTROL}"]}}]}}"#
    );
    for (kind, planted) in [
        (
            "kill",
            list(&[with(DEPARTED, &[("tests", names(&[CONTROL]))])]),
        ),
        ("survives", value(&passed)),
    ] {
        let mut plants = with_catalog(|catalog| decided(catalog, "fill-observe", kind, planted));
        plants.push((super::OBLIGATIONS, text(records.clone())));
        refused(
            plants,
            "reference",
            &format!("{CONTROL} is no positive loom test"),
        );
    }
}

/// A loom failure that no message literal of each model source holds whole, as its head or as the text
/// after a `: ` separator is refused: an absent text, under a kill as under an unrun row, code text, a
/// literal of one model file of two, a substring and a message's leading part.
#[test]
fn a_loom_failure_in_no_string_literal_is_refused() {
    let scan = "index::scan_model::readers_never_copy_a_pending_pair_across_its_cancel";
    let run = format!("{FILL_MODEL}two_owners_on_one_key_and_a_servicer_observing_the_run");
    let one = [run.as_str()];
    let two = [run.as_str(), scan];
    let reversed = [scan, run.as_str()];
    let plants: [(&str, &str, &str, &[&str]); 7] = [
        ("absent", "unrun", "a record departed twice", &one),
        ("a kill row", "kill", "a record departed twice", &one),
        ("code text, not a literal", "unrun", "fill::depart", &one),
        (
            "in one model file of two",
            "unrun",
            "a departed record whose owner had not ended",
            &two,
        ),
        (
            "in one model file of two, the other file's test first",
            "unrun",
            "a departed record whose owner had not ended",
            &reversed,
        ),
        ("a substring of a literal", "unrun", "a", &one),
        (
            "the leading part of a message",
            "unrun",
            "protection violated",
            &one,
        ),
    ];
    for (_, kind, failure, tests) in plants {
        let mut entry = Object::new();
        entry.insert("lane", string("loom"));
        entry.insert("tests", names(tests));
        entry.insert("failure", string(failure));
        let entries = list(&[Value::Object(entry)]);
        let plants = with_catalog(|catalog| {
            if kind == "kill" {
                decided(catalog, "fill-run-fence", "kill", entries);
            } else {
                needing(catalog, "fill-run-fence", entries);
            }
        });
        refused(
            plants,
            "reference",
            &format!(
                "fill-run-fence: the failure {} is no message literal",
                Text::from(failure).repr()
            ),
        );
    }
}

fn fill_ids() -> Vec<String> {
    items(get(&catalog(), "rows"))
        .iter()
        .filter(|entry| *get(entry, "path") == string(FILL))
        .map(|entry| match get(entry, "id") {
            Value::String(id) => id.to_string(),
            id => panic!("an id is a string: {id:?}"),
        })
        .collect()
}

#[test]
fn an_empty_included_file_refuses_each_of_its_rows() {
    let names = fill_ids();
    assert!(!names.is_empty());
    refused(
        vec![(FILL, text(String::new()))],
        "find",
        &format!("{}: its find occurs 0 times in {FILL}", names[0]),
    );
    let (report, code) = checked(vec![(FILL, text(String::new()))]);
    assert_eq!(code, 1, "{report:?}");
    let refused = messages_of(&report, "find");
    for name in &names {
        let message = format!("{name}: its find occurs 0 times in {FILL}");
        assert!(refused.contains(&message), "{message} in {refused:?}");
    }
}

fn grace_unpin(entry: Value) -> Plants<'static> {
    with_catalog(move |catalog| needing(catalog, "grace-unpin", list(&[entry])))
}

fn grace_entry(failure: &str) -> Value {
    let mut entry = Object::new();
    entry.insert("lane", string("loom"));
    entry.insert("tests", names(&[GRACE_TEST]));
    entry.insert("failure", string(failure));
    Value::Object(entry)
}

#[test]
fn a_loom_failure_two_message_literals_hold_is_refused() {
    let held = diagnostics(&committed(GRACE_MODEL))
        .iter()
        .filter(|content| *content == "protection violated: anchor released twice")
        .count();
    assert_eq!(held, 2);
    sentence(
        grace_unpin(grace_entry("anchor released twice")),
        "reference",
        "grace-unpin: the failure 'anchor released twice' lies in more than one message literal of \
         a model source of its tests, so a panic holding it names no one assertion",
    );
}

#[test]
fn a_loom_failure_another_message_literal_extends_is_refused() {
    let anchor = "\"protection violated: anchor released under a pinned reader\"";
    let extended = source(
        GRACE_MODEL,
        anchor,
        &format!(
            "{anchor});\n        assert!(false, \"protection violated: anchor released under a pinned reader twice\""
        ),
    );
    let held = diagnostics(&extended)
        .iter()
        .filter(|content| content.contains("anchor released under a pinned reader"))
        .count();
    assert_eq!(held, 2);
    let mut plants = grace_unpin(grace_entry("anchor released under a pinned reader"));
    plants.push((GRACE_MODEL, text(extended)));
    refused(
        plants,
        "reference",
        "grace-unpin: the failure 'anchor released under a pinned reader' lies in more than one \
         message literal",
    );
}

/// A macro fragment leaves the planted assertion's arguments unsplit, so the string literal in its
/// repetition's body is a candidate message. When the candidate and a parsed message both contain the
/// failure text, `check` refuses the entry as lying in more than one message literal. When the
/// candidate holds another text, `check` accepts the entry.
#[test]
fn a_loom_failure_an_unsplit_assertion_also_holds_is_refused() {
    let anchor = "\"protection violated: anchor released under a pinned reader\"";
    let planted = |literal: &str| {
        let extended = source(
            GRACE_MODEL,
            anchor,
            &format!("{anchor});\n        assert!(true $( && $b, \"{literal}\")?"),
        );
        let mut plants = grace_unpin(grace_entry("anchor released under a pinned reader"));
        plants.push((GRACE_MODEL, text(extended)));
        plants
    };
    refused(
        planted("protection violated: anchor released under a pinned reader"),
        "reference",
        "grace-unpin: the failure 'anchor released under a pinned reader' lies in more than one \
         message literal",
    );
    accepted(planted("another text"));
}

/// A failure that only a `should_panic` attribute holds, whole or as a substring, is no message
/// literal, and a model source whose attribute is bare draws no `reference` refusal for a failure its
/// assertions hold.
#[test]
fn a_loom_failure_only_an_attribute_holds_is_refused() {
    assert!(
        committed("crates/kestrike/src/index/scan_model.rs")
            .contains("#[should_panic(expected = \"torn copy of B\")]")
    );
    for failure in ["torn copy of B", "A"] {
        refused(
            with_catalog(|catalog| {
                needing(
                    catalog,
                    "sequence-begin-fence",
                    list(&[with(TORN, &[("failure", string(failure))])]),
                );
            }),
            "reference",
            &format!(
                "sequence-begin-fence: the failure {} is no message literal",
                Text::from(failure).repr()
            ),
        );
    }
    let model = "crates/kestrike/src/storage/fill_model.rs";
    let attribute = "#[should_panic(expected = \"a departed record whose owner had not ended\")]";
    let text_of = committed(model);
    assert!(text_of.contains(attribute));
    let bare = text_of.replace(attribute, "#[should_panic]");
    let mut plants = with_catalog(|catalog| {
        needing(catalog, "fill-observe", list(&[value(DEPARTED)]));
    });
    plants.push((model, text(bare)));
    let report = report_of(plants);
    assert!(refusals_of(&report, "reference").is_empty(), "{report:?}");
}

#[test]
fn a_loom_test_whose_model_source_cannot_be_read_is_refused() {
    let model = "crates/kestrike/src/storage/fill_model.rs";
    let mut plants = with_catalog(|catalog| {
        needing(catalog, "fill-observe", list(&[value(DEPARTED)]));
    });
    plants.push((model, Plant::Refused));
    refused(
        plants,
        "reference",
        &format!(
            "fill-observe: no model source of {FILL_MODEL}two_owners_on_one_key_and_a_servicer can be read"
        ),
    );
}

/// A loom test's model source follows inline, path and bare declarations; a commented decoy loads
/// nothing; a path declaration moves the source, and the check then reads the moved one; no source
/// stands for an undeclared module, a dropped declaration, one in an unexpanded macro, or one a parent
/// declares by a path attribute beside a bare or an inline declaration, which the check refuses by test.
/// An opaque macro invocation among a module file's items leaves each module declared there without
/// a source, and a definition that nothing invokes there leaves the lookup as it is.
#[test]
fn a_loom_model_source_follows_inline_and_path_declared_modules() {
    let readiness = "crates/kestrike/src/storage/readiness.rs";
    let fill_model = "crates/kestrike/src/storage/fill_model.rs";
    let authority = "storage::readiness::authority_model::withdrawal_and_serving_publication_preserve_both_word_fields";
    let cases = [
        (authority, readiness),
        (
            "storage::fill_model::two_owners_on_one_key_and_a_servicer",
            fill_model,
        ),
    ];
    let committed_read = reader(vec![]);
    for (test, path) in cases {
        assert_eq!(
            module_source(test, &committed_read),
            Some(committed(path)),
            "{test}"
        );
    }
    assert_eq!(module_source(ROUTE_MODEL, &committed_read), None);
    let cleared_read = reader(vec![(CLIENT, client_without_invocation())]);
    assert_eq!(
        module_source(ROUTE_MODEL, &cleared_read),
        Some(committed("crates/kestrike/src/net/client/route_model.rs"))
    );
    assert_eq!(module_source("undeclared::a_test", &committed_read), None);
    let decoyed = format!(
        "/*\n#[path = \"decoy.rs\"]\nmod authority_model;\n*/\n{}",
        committed(readiness)
    );
    let read = reader(vec![(readiness, text(decoyed.clone()))]);
    assert_eq!(module_source(authority, &read), Some(decoyed));
    let live = "crates/kestrike/src/storage/fill_model_v2.rs";
    let test = "storage::fill_model::two_owners_on_one_key_and_a_servicer";
    let moved = || {
        vec![
            (
                STORAGE,
                text(source(
                    STORAGE,
                    "\nmod fill_model;\n",
                    "\n#[path = \"fill_model_v2.rs\"]\nmod fill_model;\n",
                )),
            ),
            (live, text("// The live model.\n".to_owned())),
        ]
    };
    assert_eq!(
        module_source(test, &reader(moved())),
        Some("// The live model.\n".to_owned())
    );
    refused(
        moved(),
        "reference",
        "is no message literal of a model source of its tests",
    );
    let dropped = reader(vec![(
        STORAGE,
        text(source(STORAGE, "\nmod fill_model;\n", "\n")),
    )]);
    assert_eq!(module_source(test, &dropped), None);
    let stale = "crates/kestrike/src/storage/fill_model_stale.rs";
    let stale_live =
        "#[cfg(all(test, loom))]\n#[path = \"fill_model_stale.rs\"]\nmod stale_model;\n";
    for (decoy, expected) in [
        (
            "macro_rules! decoy {\n    () => {\n#[path = \"fill_model_stale.rs\"]\nmod fill_model;\n    };\n}\n",
            Some(committed(fill_model)),
        ),
        (
            "macro_rules! decoy {\n    () => {\n#[path = \"fill_model_stale.rs\"]\nmod fill_model;\n    };\n}\ndecoy!();\n",
            None,
        ),
        (
            "/*\n#[path = \"fill_model_stale.rs\"]\nmod fill_model;\n*/\n",
            Some(committed(fill_model)),
        ),
    ] {
        let decoyed = reader(vec![
            (
                STORAGE,
                text(format!("{decoy}{}{stale_live}", committed(STORAGE))),
            ),
            (stale, text("// A stale model.\n".to_owned())),
        ]);
        assert_eq!(module_source(test, &decoyed), expected, "{decoy}");
    }
    let unexpanded = reader(vec![(
        STORAGE,
        text(source(
            STORAGE,
            "\nmod fill_model;\n",
            "\nmacro_rules! decoy {\n    () => {\n        mod fill_model;\n    };\n}\n",
        )),
    )]);
    assert_eq!(module_source(test, &unexpanded), None);
    let doubled = || {
        vec![
            (
                STORAGE,
                text(source(
                    STORAGE,
                    "#[cfg(all(test, loom))]\nmod fill_model;",
                    "#[cfg(all(test, loom, any()))]\n#[path = \"fill_model_stale.rs\"]\nmod fill_model;\n#[cfg(all(test, loom))]\nmod fill_model;",
                )),
            ),
            (stale, text("// A stale model.\n".to_owned())),
        ]
    };
    assert_eq!(module_source(test, &reader(doubled())), None);
    refused(
        doubled(),
        "reference",
        &format!("no model source of {test} can be read"),
    );
    let beside = format!(
        "#[cfg(any())]\n#[path = \"authority_model_stale.rs\"]\nmod authority_model;\n{}",
        committed(readiness)
    );
    let inline = reader(vec![
        (readiness, text(beside)),
        (
            "crates/kestrike/src/storage/authority_model_stale.rs",
            text("// A stale model.\n".to_owned()),
        ),
    ]);
    assert_eq!(module_source(authority, &inline), None);
}

/// A GenMC failure that is not exactly one `check!` message of its family's kernel file is refused: a
/// substring, another family's message, a message the kernel holds twice and a plain string; so is a
/// case whose family has no kernel file.
#[test]
fn a_genmc_failure_that_is_no_one_check_message_is_refused() {
    let cutoff = committed(&format!("{PACKAGE}/src/cutoff_kernel.rs"));
    let twice = c_literals(&cutoff)
        .iter()
        .filter(|message| *message == "pin refused")
        .count();
    assert_eq!(twice, 2);
    let plants = [
        (
            "a substring",
            "row-observers",
            FREED,
            "a follower's record was freed",
        ),
        (
            "another family's message",
            "row-observers",
            FREED,
            "pin refused",
        ),
        (
            "another family's message again",
            "row-observers",
            FREED,
            "a record holding credits is flagged",
        ),
        (
            "a message its kernel holds twice",
            "grace-era-load",
            CUTOFF,
            "pin refused",
        ),
        (
            "a plain string",
            "sequence-terminate-store",
            TERMINAL,
            "own",
        ),
    ];
    for (_, id, entry, failure) in plants {
        refused(
            with_catalog(|catalog| {
                needing(
                    catalog,
                    id,
                    list(&[with(entry, &[("failure", string(failure))])]),
                );
            }),
            "reference",
            &format!(
                "{id}: the failure {} is no one check! message of its cases' kernel file",
                Text::from(failure).repr()
            ),
        );
    }
    refused(
        with_catalog(|catalog| {
            needing(
                catalog,
                "row-observers",
                list(&[with(FREED, &[("tests", names(&["sb_sc"]))])]),
            );
        }),
        "reference",
        "row-observers: sb_sc has no kernel file of its family",
    );
}

/// A failure the kernel file spells as a `c"..."` literal only in a comment, outside a `check!` call or
/// in its condition is refused; a plain string beside the one message draws no `reference` refusal.
/// The kernel is read as its bytes decode, where a lone carriage return ends no line: the one check
/// behind a line comment and a carriage return stands in that comment and is refused, and with a line
/// feed in the carriage return's place it is the one message. A message whose line holds another
/// `check!` is refused, and with that check on the next line it is the one message. A check in square
/// brackets carries its message. A kernel whose first line starts with `#!` and not with `#![` is
/// refused, and one that opens with `#![` is read. A kernel that imports `check` under another name
/// is refused, and one that spells that import in a comment is read.
#[test]
fn a_genmc_failure_spelled_c_only_in_a_comment_is_refused() {
    let literal = "c\"a follower's record was freed or reissued under it\"";
    let plain = &literal[1..];
    let call = format!("check!(false, {literal})");
    let rows = [
        (
            "a comment",
            format!("check!(false, {plain} /* {literal} */)"),
            "",
            true,
        ),
        (
            "the literal outside check!",
            format!("check!(false, {plain}); let _stale = ({literal})"),
            "",
            true,
        ),
        (
            "the literal in the condition",
            format!("check!({literal}.is_empty(), c\"another message\")"),
            "",
            true,
        ),
        (
            "a plain duplicate beside it",
            format!("check!(false, {literal}); let _plain = ({plain})"),
            "",
            false,
        ),
        (
            "a lone carriage return between a line comment and the check",
            format!("// note\r{call}"),
            "",
            true,
        ),
        (
            "a line feed between a line comment and the check",
            format!("// note\n{call}"),
            "",
            false,
        ),
        (
            "another check on the message's line",
            format!("{call}; check!(true, c\"another message\")"),
            "",
            true,
        ),
        (
            "another check on the line below",
            format!("{call};\n    check!(true, c\"another message\")"),
            "",
            false,
        ),
        (
            "square brackets",
            format!("check![false, {literal}]"),
            "",
            false,
        ),
        (
            "a first line that starts with #! and not with #![",
            call.clone(),
            "#!/usr/bin/env run\n",
            true,
        ),
        (
            "a first line that starts with #![",
            call.clone(),
            "#![allow(unused)]\n",
            false,
        ),
        (
            "check imported under another name",
            call.clone(),
            "use crate::check::check as verify;\n",
            true,
        ),
        (
            "an import under another name in a comment",
            call.clone(),
            "// use crate::check::check as verify;\n",
            false,
        ),
    ];
    let planted =
        || with_catalog(|catalog| needing(catalog, "row-observers", list(&[value(FREED)])));
    for (label, new, first, refuses) in rows {
        let scratch = planted_package(&[], Some(""));
        let path = package_of(&scratch).join("src/join_kernel.rs");
        let kernel = fs::read_to_string(&path).expect("the kernel file reads");
        assert_eq!(kernel.matches(&call).count(), 1, "{label}");
        let planted_kernel = format!("{first}{}", kernel.replacen(&call, &new, 1));
        fs::write(&path, planted_kernel).expect("the kernel file is written");
        if refuses {
            refused_at(
                &root_of(&scratch),
                planted(),
                "reference",
                "row-observers: the failure \"a follower's record was freed or reissued under it\" \
                 is no one check! message",
            );
        } else {
            let (report, _) = checked_at(&root_of(&scratch), planted(), EXTERNAL);
            assert!(
                refusals_of(&report, "reference").is_empty(),
                "{label}: {report:?}"
            );
        }
    }
}

#[test]
fn a_survives_row_with_an_empty_reason_is_refused() {
    refused(
        with_catalog(|catalog| {
            decided(
                catalog,
                "fill-depart-held",
                "survives",
                value(r#"{"reason": " ", "passed": []}"#),
            );
        }),
        "disposition",
        "fill-depart-held: its survives disposition lacks a field",
    );
    let report = sentence(
        with_catalog(|catalog| {
            survived(catalog);
            decided(
                catalog,
                "fill-depart-held",
                "survives",
                value(r#"{"reason": " ", "passed": []}"#),
            );
        }),
        "disposition",
        "fill-depart-held: its survives disposition lacks a field, holds an empty one or has the wrong shape",
    );
    assert_eq!(*member(&report, "unrun"), Value::Array(Vec::new()));
    assert_eq!(items(member(&report, "refusals")).len(), 1, "{report:?}");
}

#[test]
fn a_survives_row_with_a_reason_and_its_revision_is_accepted() {
    let (report, code) = checked(with_catalog(|catalog| {
        decided(
            catalog,
            "fill-depart-held",
            "survives",
            value(r#"{"reason": "no model calls depart_held", "passed": []}"#),
        );
    }));
    assert_eq!(
        (code, disposition(&report, "fill-depart-held")),
        (0, string("survives")),
        "{report:?}"
    );
}

/// An empty `passed` or `needs` is refused on every row outside `UNMODELED` and only there, and an
/// unmodeled row may name a run.
#[test]
fn a_disposition_that_names_no_run_is_refused_outside_the_unmodeled_rows() {
    let (report, code) = checked(with_catalog(|catalog| {
        let ids: Vec<String> = ids_in(catalog);
        for id in ids {
            decided(
                catalog,
                &id,
                "survives",
                value(r#"{"reason": "planted", "passed": []}"#),
            );
        }
    }));
    assert_eq!(
        (code, member(&report, "credited")),
        (1, &Value::Bool(false)),
        "{report:?}"
    );
    let kinds: BTreeSet<String> = items(member(&report, "refusals"))
        .iter()
        .map(|entry| match get(entry, "refusal") {
            Value::String(name) => name.to_string(),
            name => panic!("a refusal's name is a string: {name:?}"),
        })
        .collect();
    assert_eq!(kinds, BTreeSet::from(["disposition".to_owned()]));
    let mut refused_ids: Vec<String> = messages_of(&report, "disposition")
        .iter()
        .map(|message| message.split(':').next().unwrap_or_default().to_owned())
        .collect();
    refused_ids.sort();
    let mut expected: Vec<String> = ids_in(&mut catalog())
        .into_iter()
        .filter(|id| !UNMODELED.contains(&id.as_str()))
        .collect();
    expected.sort();
    assert_eq!(refused_ids, expected);
    sentence(
        with_catalog(|catalog| {
            decided(
                catalog,
                "grace-visit",
                "survives",
                value(r#"{"reason": "planted", "passed": []}"#),
            );
        }),
        "disposition",
        "grace-visit: its survives disposition names no run, and the row is outside \
         ['word-install', 'fill-depart-held', 'sequence-begin-store', 'sequence-commit']",
    );
    refused(
        with_catalog(|catalog| {
            row(catalog, "grace-visit")
                .insert("unrun", value(r#"{"needs": [], "reason": "planted"}"#));
        }),
        "disposition",
        "grace-visit: its unrun disposition names no run",
    );
    let (report, code) = checked(with_catalog(|catalog| {
        needing(catalog, "fill-depart-held", list(&[value(DEPARTED)]));
    }));
    assert_eq!(
        (code, member(&report, "refusals")),
        (0, &Value::Array(Vec::new())),
        "{report:?}"
    );
}

fn ids_in(catalog: &mut Value) -> Vec<String> {
    rows(catalog)
        .iter()
        .map(|entry| match get(entry, "id") {
            Value::String(id) => id.to_string(),
            id => panic!("an id is a string: {id:?}"),
        })
        .collect()
}

type Change<'c> = &'c dyn Fn(&mut Value);

/// A row with two dispositions or none is refused by its count, maps to null and is no unrun row.
#[test]
fn a_row_with_two_dispositions_or_none_is_refused() {
    let two = |catalog: &mut Value| {
        needing(catalog, "grace-visit", list(&[value(CUTOFF)]));
        row(catalog, "grace-visit")
            .insert("survives", value(r#"{"reason": "planted", "passed": []}"#));
    };
    let none = |catalog: &mut Value| {
        for key in ["kill", "survives", "unrun"] {
            row(catalog, "grace-visit").remove(key);
        }
    };
    let changes: [(Change<'_>, usize, &str); 2] =
        [(&two, 2, "['survives', 'unrun']"), (&none, 0, "[]")];
    for (change, count, held) in changes {
        let report = sentence(
            with_catalog(change),
            "disposition",
            &format!("grace-visit: it holds {count} dispositions {held}"),
        );
        assert_eq!(disposition(&report, "grace-visit"), Value::Null);
        assert!(
            !items(member(&report, "unrun")).contains(&string("grace-visit")),
            "{report:?}"
        );
    }
}

/// Each malformed disposition is refused by its kind: an unrun without needs or a reason, beside a
/// blank reason, as a list or a string; a needs entry without a failure, with a blank or a numeric one,
/// or with no tests; an empty kill, a kill that is an object, a kill entry without a failure, two kill
/// entries in one lane; a survives that is a list, a passed entry without tests or in another lane.
#[test]
fn a_disposition_entry_without_its_fields_is_refused() {
    let without_failure = || {
        let entries = [DEPARTED, FOLLOWER].map(|entry| {
            let mut entry = value(entry);
            object(&mut entry).remove("failure");
            entry
        });
        list(&entries)
    };
    let needs = |entries: Value| {
        let mut unrun = Object::new();
        unrun.insert("needs", entries);
        Value::Object(unrun)
    };
    let plants: Vec<(&str, &str, Value)> = vec![
        (
            "unrun without needs or a reason",
            "unrun",
            value(r#"{"needs": []}"#),
        ),
        (
            "unrun without needs beside a blank reason",
            "unrun",
            value(r#"{"needs": [], "reason": " "}"#),
        ),
        ("unrun that is a list", "unrun", list(&[value(DEPARTED)])),
        ("unrun that is a string", "unrun", string("planted")),
        (
            "a needs entry without a failure",
            "unrun",
            needs(without_failure()),
        ),
        (
            "a needs entry with a blank failure",
            "unrun",
            needs(list(&[with(DEPARTED, &[("failure", string(" "))])])),
        ),
        (
            "a needs entry with a numeric failure",
            "unrun",
            needs(list(&[with(DEPARTED, &[("failure", value("7"))])])),
        ),
        (
            "a needs entry with no tests",
            "unrun",
            needs(list(&[with(DEPARTED, &[("tests", list(&[]))])])),
        ),
        (
            "a needs entry with a numeric test",
            "unrun",
            needs(list(&[with(DEPARTED, &[("tests", value(r#"["x", 7]"#))])])),
        ),
        ("an empty kill", "kill", list(&[])),
        (
            "a kill that is an object",
            "kill",
            needs(list(&[value(DEPARTED)])),
        ),
        ("a kill entry without a failure", "kill", without_failure()),
        (
            "two kill entries in one lane",
            "kill",
            list(&[value(DEPARTED), value(DEPARTED)]),
        ),
        (
            "a survives that is a list",
            "survives",
            list(&[with(
                r#"{"lane": "loom"}"#,
                &[("tests", get(&value(DEPARTED), "tests").clone())],
            )]),
        ),
        (
            "a passed entry without tests",
            "survives",
            value(r#"{"reason": "planted", "passed": [{"lane": "loom"}]}"#),
        ),
        (
            "a passed entry in another lane",
            "survives",
            value(r#"{"reason": "planted", "passed": [{"lane": "rc11", "tests": ["F0"]}]}"#),
        ),
    ];
    for (_, kind, planted) in plants {
        refused(
            with_catalog(|catalog| {
                decided(catalog, "fill-observe", kind, planted);
                if kind == "unrun" {
                    row(catalog, "fill-observe").remove("revision");
                }
            }),
            "disposition",
            &format!("fill-observe: its {kind} disposition lacks a field"),
        );
    }
}

/// A kill or a survivor whose revision is absent, a number, has a trailing newline, is upper case, holds
/// 39 or 41 digits or a letter past `f` is refused.
#[test]
fn a_decided_row_without_a_revision_is_refused() {
    let survives = format!(
        r#"{{"reason": "planted", "passed": [{{"lane": "loom", "tests": {}}}]}}"#,
        json::dump(get(&value(DEPARTED), "tests"))
    );
    let decisions = [
        ("kill", list(&[value(DEPARTED), value(FOLLOWER)])),
        ("survives", value(&survives)),
    ];
    let revisions = [
        ("none", None),
        ("a number", Some(value(&"1".repeat(40)))),
        ("a trailing newline", Some(string(&format!("{REVISION}\n")))),
        ("upper case", Some(string(&"A".repeat(40)))),
        ("39 digits", Some(string(&"0".repeat(39)))),
        ("41 digits", Some(string(&"0".repeat(41)))),
        ("a letter past f", Some(string(&"g".repeat(40)))),
    ];
    for (kind, planted) in &decisions {
        for (_, revision) in &revisions {
            let plants = with_catalog(|catalog| {
                decided(catalog, "fill-observe", kind, planted.clone());
                match revision {
                    None => {
                        row(catalog, "fill-observe").remove("revision");
                    }
                    Some(revision) => {
                        row(catalog, "fill-observe").insert("revision", revision.clone());
                    }
                }
            });
            refused(
                plants,
                "revision",
                &format!("fill-observe: its {kind} disposition records no revision"),
            );
        }
    }
}

const RELEASE_STORE: &str = "    record.store(INACTIVE, Ordering::Release);\n}";

/// A find moved into another item is refused by the row's scope, and a binding of null beside it is a
/// malformed row.
#[test]
fn a_find_moved_out_of_its_enclosing_item_is_refused() {
    let moved = source(
        GRACE,
        RELEASE_STORE,
        "    clear(record);\n}\n\nfn clear<W: EraWord>(record: &W) {\n    record.store(INACTIVE, Ordering::Release);\n}",
    );
    refused(
        vec![(GRACE, text(moved.clone()))],
        "enclosing item",
        "grace-unpin: fn unpin resolves to 1 bodies, or its body lacks the find",
    );
    let mut plants = with_catalog(|catalog| {
        row(catalog, "grace-unpin").insert("binding", Value::Null);
    });
    plants.push((GRACE, text(moved)));
    refused(
        plants,
        "row",
        "row 'grace-unpin' is malformed: a field has the wrong type",
    );
}

/// A find moved into an `fn` or an `impl` nested in the row's enclosing item is refused, a nested `fn`
/// with a `;` in its parameters included, and so is a find that holds the nested item's header.
#[test]
fn a_find_moved_into_a_nested_item_is_refused() {
    let live = "    record.store(INACTIVE, Ordering::Relaxed);\n}";
    let nested_fn = "    fn clear<W: EraWord>(record: &W) {\n        record.store(INACTIVE, Ordering::Release);\n    }\n";
    let plants = [
        ("a nested fn", nested_fn),
        (
            "a nested fn with an array parameter",
            "    fn clear<W: EraWord>(record: &W, _: [u8; 0]) {\n        record.store(INACTIVE, Ordering::Release);\n    }\n",
        ),
        (
            "a nested impl",
            "    impl Spare {\n        const _: () = record.store(INACTIVE, Ordering::Release);\n    }\n",
        ),
    ];
    for (_, helper) in plants {
        let nested = source(GRACE, RELEASE_STORE, &format!("{helper}{live}"));
        refused(
            vec![(GRACE, text(nested))],
            "enclosing item",
            "grace-unpin: its site lies in an item nested in fn unpin",
        );
    }
    let nested = source(GRACE, RELEASE_STORE, &format!("{nested_fn}{live}"));
    let find = "(record: &W) {\n        record.store(INACTIVE, Ordering::Release);";
    let mut plants = with_catalog(|catalog| {
        let planted = row(catalog, "grace-unpin");
        planted.insert("find", string(find));
        planted.insert("replace", string(&find.replace("Release", "Relaxed")));
    });
    plants.push((GRACE, text(nested)));
    refused(
        plants,
        "enclosing item",
        "grace-unpin: its site lies in an item nested in fn unpin",
    );
}

#[test]
fn a_scope_that_resolves_to_two_bodies_is_refused() {
    refused(
        with_source(
            GRACE,
            RELEASE_STORE,
            "    record.store(INACTIVE, Ordering::Release);\n}\n\nmod spare {\n    fn unpin() {}\n}",
        ),
        "enclosing item",
        "grace-unpin: fn unpin resolves to 2 bodies",
    );
}

#[test]
fn a_row_without_an_enclosing_item_is_refused() {
    refused(
        with_catalog(|catalog| {
            row(catalog, "grace-visit").remove("scope");
        }),
        "enclosing item",
        "grace-visit: it names no enclosing item",
    );
    refused(
        with_catalog(|catalog| {
            row(catalog, "grace-visit").insert("scope", list(&[]));
        }),
        "enclosing item",
        "grace-visit: it names no enclosing item",
    );
}

#[test]
fn a_repeated_row_id_is_refused() {
    refused(
        with_catalog(|catalog| {
            let repeated = Value::Object(row(catalog, "grace-visit").clone());
            rows(catalog).push(repeated);
        }),
        "row",
        "row 'grace-visit' is malformed: its id is repeated",
    );
}

type RowPlant = Box<dyn Fn(&mut Object)>;

/// Each malformed row is refused by the `repr` of its id and by its defect.
#[test]
fn a_malformed_row_is_refused_by_name() {
    let set = |key: &'static str, field: &'static str| {
        move |entry: &mut Object| entry.insert(key, value(field))
    };
    let drop = |key: &'static str| {
        move |entry: &mut Object| {
            entry.remove(key);
        }
    };
    let plants: Vec<(&str, RowPlant, &str, &str)> = vec![
        (
            "an unlisted path",
            Box::new(set("path", "\"crates/kestrike/src/storage/slot.rs\"")),
            "'grace-visit'",
            "it names an unlisted path",
        ),
        (
            "an unhashable path",
            Box::new(set("path", "[1]")),
            "'grace-visit'",
            "a field has the wrong type",
        ),
        (
            "an unhashable binding",
            Box::new(set("binding", "[\"x\"]")),
            "'grace-visit'",
            "a field has the wrong type",
        ),
        (
            "a scope of numbers",
            Box::new(set("scope", "[1]")),
            "'grace-visit'",
            "a field has the wrong type",
        ),
        (
            "a scope that is a string",
            Box::new(set("scope", "\"fn unpin\"")),
            "'grace-visit'",
            "a field has the wrong type",
        ),
        (
            "an unknown op",
            Box::new(set("op", "\"swap\"")),
            "'grace-visit'",
            "its op 'swap'",
        ),
        (
            "a numeric id",
            Box::new(set("id", "7")),
            "7",
            "a field has the wrong type",
        ),
        (
            "a numeric find",
            Box::new(set("find", "7")),
            "'grace-visit'",
            "a field has the wrong type",
        ),
        (
            "a blank id",
            Box::new(set("id", "\"\"")),
            "''",
            "its id is blank",
        ),
        (
            "a whitespace id",
            Box::new(set("id", "\"  \"")),
            "'  '",
            "its id is blank",
        ),
        ("no id", Box::new(drop("id")), "None", "it lacks ['id']"),
        (
            "no find",
            Box::new(drop("find")),
            "'grace-visit'",
            "it lacks ['find']",
        ),
        (
            "no replace",
            Box::new(drop("replace")),
            "'grace-visit'",
            "it lacks ['replace']",
        ),
        (
            "no path",
            Box::new(drop("path")),
            "'grace-visit'",
            "it lacks ['path']",
        ),
        (
            "no op",
            Box::new(drop("op")),
            "'grace-visit'",
            "it lacks ['op']",
        ),
        (
            "a numeric op",
            Box::new(set("op", "1")),
            "'grace-visit'",
            "a field has the wrong type",
        ),
        (
            "a numeric replace",
            Box::new(set("replace", "1")),
            "'grace-visit'",
            "a field has the wrong type",
        ),
        (
            "a binding beside a scope",
            Box::new(set("binding", "\"join-detach-release\"")),
            "'grace-visit'",
            "it holds both a binding and a scope",
        ),
        (
            "a misspelled key",
            Box::new(set("twins", "[]")),
            "'grace-visit'",
            "it holds the unknown keys ['twins']",
        ),
    ];
    for (label, plant, shown, defect) in plants {
        let plants = with_catalog(|catalog| plant(row(catalog, "grace-visit")));
        let report = refused(
            plants,
            "row",
            &format!("row {shown} is malformed: {defect}"),
        );
        assert_eq!(ids_of(&report).len(), 28, "{label}");
    }
    refused(
        with_catalog(|catalog| rows(catalog).push(string("grace-visit"))),
        "row",
        "row 'grace-visit' is malformed: it is no object",
    );
    sentence(
        with_catalog(|catalog| {
            row(catalog, "grace-visit").insert("op", string("swap"));
        }),
        "row",
        "row 'grace-visit' is malformed: its op 'swap' is none of ['load', 'store', 'rmw', 'fence']",
    );
}

fn error_of(report: &Value) -> String {
    match member(report, "error") {
        Value::String(error) => error.to_string(),
        error => panic!("the error is a string: {error:?}"),
    }
}

/// A walk of the kernel package that fails with the reason `planted` and the error kind `kind`.
fn failing(kind: io::ErrorKind) -> impl Fn(&Path, &Path) -> io::Result<Vec<PathBuf>> {
    move |_: &Path, _: &Path| Err(io::Error::new(kind, "planted"))
}

/// A catalog that is truncated, holds files or rows of another shape, repeats a file or a key, or
/// nests past the reader's bound exits 2 as unreadable, as does a declaration nested past it; a walk of
/// the kernel package that fails, whatever its error's kind, exits 2 with its reason alone.
#[test]
fn an_unreadable_catalog_exits_2() {
    let files = get(&catalog(), "files").clone();
    let listed = items(&files).to_vec();
    let document = |files: Value, rows: &str| {
        let mut planted = Object::new();
        planted.insert("files", files);
        planted.insert("rows", value(rows));
        json::dump(&Value::Object(planted))
    };
    let mut keyed = Object::new();
    for file in &listed {
        let Value::String(file) = file else {
            panic!("a file is a string");
        };
        keyed.insert(file.clone(), Value::Bool(true));
    }
    let repeated = {
        let mut planted = listed.clone();
        planted.push(listed[0].clone());
        planted
    };
    let numeric = {
        let mut planted = listed.clone();
        planted.push(value("7"));
        planted
    };
    let texts = [
        ("truncated", "{".to_owned()),
        ("files that are a number", document(value("5"), "[]")),
        (
            "files that are an object",
            document(Value::Object(keyed), "[]"),
        ),
        ("a repeated file", document(Value::Array(repeated), "[]")),
        ("a numeric file", document(Value::Array(numeric), "[]")),
        ("rows that are an object", document(files.clone(), "{}")),
        (
            "a repeated key",
            json::dump(&catalog()).replacen("\"find\":", "\"find\":\"stale\",\"find\":", 1),
        ),
        (
            "deep nesting",
            format!("{}{}", "[".repeat(100_000), "]".repeat(100_000)),
        ),
    ];
    for (label, planted) in texts {
        let (report, code) = checked(vec![(CATALOG, text(planted))]);
        assert_eq!(code, 2, "{label}: {report:?}");
        assert!(
            error_of(&report).contains("unreadable catalog"),
            "{label}: {report:?}"
        );
    }
    let mut keys = Vec::new();
    for (key, _) in object(&mut items(get(&catalog(), "rows"))[0].clone()).iter() {
        keys.push(Value::String(key.clone()));
        if *key == "find" {
            keys.push(Value::String(key.clone()));
        }
    }
    let repeated = json::dump(&catalog()).replacen("\"find\":", "\"find\":\"stale\",\"find\":", 1);
    assert_eq!(
        error_of(&checked(vec![(CATALOG, text(repeated))]).0),
        format!(
            "unreadable catalog or declaration: an object repeats a key among {}",
            repr(&Value::Array(keys))
        )
    );
    assert_eq!(
        error_of(&checked(vec![(CATALOG, text(document(value("5"), "[]")))]).0),
        "unreadable catalog or declaration: files is no list of distinct paths, or rows is no list"
    );
    let mut no_rows = Object::new();
    no_rows.insert("files", files.clone());
    for (label, plant) in [
        ("a list", text("[]".to_owned())),
        ("no rows", text(json::dump(&Value::Object(no_rows)))),
        ("a refused read", Plant::Refused),
    ] {
        let (report, code) = checked(vec![(CATALOG, plant)]);
        assert_eq!(code, 2, "{label}: {report:?}");
        assert!(
            error_of(&report).starts_with("unreadable catalog or declaration: "),
            "{label}: {report:?}"
        );
    }
    let (report, code) = checked(vec![(super::GENMC, text("[".repeat(100_000)))]);
    assert_eq!(code, 2, "{report:?}");
    assert!(
        error_of(&report).starts_with("unreadable catalog or declaration: "),
        "{report:?}"
    );
    for kind in [
        io::ErrorKind::Other,
        io::ErrorKind::NotFound,
        io::ErrorKind::InvalidData,
    ] {
        let walk = failing(kind);
        let (report, code) = linkless(check(&reader(vec![]), &top(), &top(), EXTERNAL, &walk));
        let mut expected = Object::new();
        expected.insert("error", string("unreadable kernel package: planted"));
        assert_eq!((code, report), (2, Value::Object(expected)), "{kind:?}");
    }
}

/// The one member of the report of a check that ends with exit 2.
fn error_alone(root: &Path, plants: Plants<'_>) -> String {
    let (report, code) = checked_at(root, plants, EXTERNAL);
    assert_eq!(code, 2, "{report:?}");
    let Value::Object(members) = &report else {
        panic!("the report is an object: {report:?}");
    };
    assert_eq!(members.len(), 1, "{report:?}");
    error_of(&report)
}

/// The committed GenMC declaration with `change` made to it.
fn declaration_with(change: impl FnOnce(&mut Object)) -> Plants<'static> {
    let mut declared = value(&committed(super::GENMC));
    change(object(&mut declared));
    vec![(super::GENMC, text(json::line(&declared)))]
}

/// A path that names no file under the checkout ends the check with exit 2 and a report of one member,
/// `error`, which names the path as the tracked file wrote it, before the file is read: a `#[path]`
/// attribute on a loom test's module path whose target is absolute or climbs out of the checkout, a
/// file of the kernel package that is a link out of the checkout, and a declared kernel package that
/// holds `..` or is absolute. The file outside the checkout holds bytes that are no UTF-8, whose read
/// each control reports: the same link inside the checkout makes the package unreadable.
#[test]
fn a_path_out_of_the_checkout_ends_the_check_with_exit_2_unread() {
    const PREFIX: &str = "a path outside the checkout: ";
    let moved = |target: &str| {
        vec![(
            STORAGE,
            text(source(
                STORAGE,
                "\nmod grace_model;\n",
                &format!("\n#[path = \"{target}\"]\nmod grace_model;\n"),
            )),
        )]
    };
    let line = committed(STORAGE)
        .split("\nmod grace_model;\n")
        .next()
        .expect("the declaration stands")
        .matches('\n')
        .count()
        + 2;
    for (target, named, reason) in [
        ("/outside/model.rs", "/outside/model.rs", "is absolute"),
        (
            "../../../../../outside/model.rs",
            "../outside/model.rs",
            "holds a .. component",
        ),
    ] {
        assert_eq!(
            error_alone(&top(), moved(target)),
            format!(
                "{PREFIX}{STORAGE}:{line}: the target {named} of the path attribute '{target}' \
                 {reason}"
            )
        );
    }
    let scratch = planted_package(&[], Some(""));
    let root = root_of(&scratch);
    let outside = scratch.0.join("outside.rs");
    fs::write(&outside, b"\xff\n").expect("the file is written");
    fs::write(root.join("inside.rs"), b"\xff\n").expect("the file is written");
    let link = package_of(&scratch).join("src/out.rs");
    std::os::unix::fs::symlink(&outside, &link).expect("the link is made");
    assert_eq!(
        error_alone(&root, vec![]),
        format!("{PREFIX}{PACKAGE}/src/out.rs leaves the checkout through a link")
    );
    fs::remove_file(&link).expect("the link is removed");
    std::os::unix::fs::symlink(root.join("inside.rs"), &link).expect("the link is made");
    let read = error_alone(&root, vec![]);
    assert!(
        read.starts_with("unreadable catalog or declaration: ") && read.contains("UTF-8"),
        "{read}"
    );
    fs::remove_file(&link).expect("the link is removed");
    for (package, reason) in [
        ("../outside", "holds a .. component"),
        ("verification/../verification", "holds a .. component"),
        ("/outside", "is absolute"),
    ] {
        let plants = declaration_with(|declared| {
            declared.insert("package", string(package));
        });
        assert_eq!(
            error_alone(&root, plants),
            format!("{PREFIX}the GenMC declaration's package '{package}' {reason}")
        );
    }
    // A package whose text holds a lone surrogate names no directory, and is refused by its spelling
    // even beside a catalog that lists nothing.
    let empty = r#"{"files": [], "rows": []}"#;
    for (package, shown, reason) in [
        ("../\\ud800", "'../\\ud800'", "holds a .. component"),
        ("/\\ud800", "'/\\ud800'", "is absolute"),
    ] {
        let declared = committed(super::GENMC).replacen(
            "\"package\": \"verification/genmc/packages/kernels\"",
            &format!("\"package\": \"{package}\""),
            1,
        );
        assert!(declared.contains(package), "the package is planted");
        let plants = vec![
            (CATALOG, text(empty.to_owned())),
            (super::GENMC, text(declared)),
        ];
        assert_eq!(
            error_alone(&root, plants),
            format!("{PREFIX}the GenMC declaration's package {shown} {reason}")
        );
    }
}

/// A listed file that the reader refuses as outside the checkout ends the check with exit 2 and the
/// refusal's sentence alone, where a listed file that cannot be read for another cause is a `scope file`
/// refusal with exit 1. The reader refuses the file from its first request, which the walk of the
/// crate's sources makes, or from its second, which the read of the listed files makes once the walk
/// has read the file.
#[test]
fn a_listed_file_refused_as_outside_the_checkout_ends_the_check_with_exit_2() {
    let committed_read = reader(vec![]);
    for from in [1, 2] {
        let requests = std::cell::Cell::new(0);
        let refusing = |path: &str| {
            if path == FILL {
                requests.set(requests.get() + 1);
            }
            if path == FILL && requests.get() >= from {
                Err(crate::paths::confined(&top(), Path::new("/planted"))
                    .expect_err("an absolute path")
                    .named(format!("the listed file {FILL}"))
                    .into_error())
            } else {
                committed_read(path)
            }
        };
        let (report, code) = linkless(check(&refusing, &top(), &top(), EXTERNAL, &package_sources));
        assert_eq!(code, 2, "from request {from}: {report:?}");
        let Value::Object(members) = &report else {
            panic!("the report is an object");
        };
        assert_eq!(members.len(), 1, "from request {from}: {report:?}");
        assert_eq!(
            error_of(&report),
            format!("a path outside the checkout: the listed file {FILL} is absolute")
        );
        assert_eq!(requests.get(), from, "the refusal ends the check");
    }
    refused(
        vec![(FILL, Plant::Refused)],
        "scope file",
        &format!("{FILL} cannot be read"),
    );
}

/// A GenMC declaration that names a case which is no one plain file-name component, under `cases` or in
/// a profile, ends the check with exit 2 and a report of one member, `error`, which names the case as
/// the declaration wrote it. The committed declaration, whose every name has the shape, is accepted.
#[test]
fn a_declared_case_name_with_path_parts_ends_the_check_with_exit_2() {
    const SHAPE: &str = "and a case name is a lowercase ASCII letter followed by lowercase ASCII \
                         letters, digits, _ or -";
    let case = get(get(&value(&committed(super::GENMC)), "cases"), "sb_sc").clone();
    for name in ["join/../../zq-outside", "..", "", "-x", "a/b"] {
        let plants = declaration_with(|declared| {
            let Some(Value::Object(cases)) = declared.get_mut("cases") else {
                panic!("the declaration holds cases");
            };
            cases.insert(name, case.clone());
        });
        assert_eq!(
            error_alone(&top(), plants),
            format!(
                "unreadable catalog or declaration: the GenMC declaration names the case {}, {SHAPE}",
                Text::from(name).repr()
            )
        );
    }
    let plants = declaration_with(|declared| {
        let Some(Value::Object(profiles)) = declared.get_mut("profiles") else {
            panic!("the declaration holds profiles");
        };
        let Some(Value::Array(scheduled)) = profiles.get_mut("scheduled") else {
            panic!("the declaration holds the scheduled profile");
        };
        scheduled.push(string("../../outside"));
    });
    assert_eq!(
        error_alone(&top(), plants),
        format!(
            "unreadable catalog or declaration: the GenMC declaration's profile 'scheduled' names \
             the case '../../outside', {SHAPE}"
        )
    );
    accepted(declaration_with(|_| {}));
}

/// A source of the kernel package that links to itself makes the package unreadable: exit 2, never an
/// accepted include.
#[test]
fn a_symlink_loop_in_the_kernel_package_is_never_accepted() {
    let scratch = planted_package(&[], Some("#[path = \"loop.rs\"]\nmod looped;\n"));
    std::os::unix::fs::symlink("loop.rs", package_of(&scratch).join("src/loop.rs"))
        .expect("the link is made");
    let (report, code) = checked_at(&root_of(&scratch), vec![], EXTERNAL);
    assert_eq!(code, 2, "{report:?}");
    assert!(
        error_of(&report).starts_with("unreadable kernel package: "),
        "{report:?}"
    );
}

/// Every GenMC failure of a row's entries is a `check!` message of its case family's one kernel file,
/// whose text the lookup gives; a family's kernel file stands at any depth of the package, and a family
/// with two has none.
#[test]
fn each_cataloged_genmc_failure_lies_in_its_case_family_kernel() {
    let package = top().join(PACKAGE);
    let kernels = kernel_texts(&package, &top()).expect("the kernel package reads");
    let catalog = catalog();
    let mut checked_cases = 0;
    for entry in items(get(&catalog, "rows")) {
        let Value::Object(entry) = entry else {
            panic!("a row is an object");
        };
        let (entries, _) =
            row_entries(entry).expect("a committed row's disposition is well formed");
        for entry in entries {
            let failure = match entry.get("failure") {
                Some(Value::String(failure)) if !failure.is_empty() => failure.to_string(),
                _ => continue,
            };
            if entry.get("lane") != Some(&string("genmc")) {
                continue;
            }
            for case in items(entry.get("tests").expect("an entry lists tests")) {
                let Value::String(case) = case else {
                    panic!("a test is a string");
                };
                let (path, text) =
                    family_kernel(case, &kernels).unwrap_or_else(|| panic!("{case} has a kernel"));
                assert_eq!(committed(&format!("{PACKAGE}/{path}")), text);
                assert!(text.contains(&format!("c\"{failure}\"")), "{case}");
                let messages = c_literals(text);
                assert_eq!(
                    messages
                        .iter()
                        .filter(|message| **message == failure)
                        .count(),
                    1,
                    "{case}"
                );
                checked_cases += 1;
            }
        }
    }
    let nested = BTreeMap::from([("src/nested/grace_kernel.rs".to_owned(), "t".to_owned())]);
    assert_eq!(
        family_kernel(&Text::from("grace1-seq"), &nested),
        Some(("src/nested/grace_kernel.rs", "t"))
    );
    let both = BTreeMap::from([
        ("src/grace_kernel.rs".to_owned(), "t".to_owned()),
        ("src/nested/grace_kernel.rs".to_owned(), "u".to_owned()),
    ]);
    assert_eq!(family_kernel(&Text::from("grace1-seq"), &both), None);
    assert!(checked_cases > 0);
}

/// The GenMC declaration with the production entry of `join-detach-release` set by `change`.
fn detach_production(change: impl FnOnce(&mut Object)) -> String {
    let mut declared = value(&committed(super::GENMC));
    let bindings = match object(&mut declared).get_mut("bindings") {
        Some(Value::Array(bindings)) => bindings,
        _ => panic!("the declaration lists bindings"),
    };
    let entry = bindings
        .iter_mut()
        .map(object)
        .find(|entry| entry.get("id") == Some(&string("join-detach-release")))
        .expect("the declaration binds join-detach-release");
    change(entry);
    json::dump(&declared)
}

/// A bound row whose binding's production is no object, or whose binding scope holds a header that is
/// no string, is a malformed row; that refusal ends the row's checks, so its planted second disposition
/// draws no `disposition` refusal.
#[test]
fn a_binding_of_another_shape_makes_its_row_malformed() {
    let production = |planted: &'static str| {
        move |entry: &mut Object| match entry.get_mut("production") {
            Some(Value::Object(production)) => {
                production.insert("scope", value(planted));
            }
            _ => panic!("the binding has a production entry"),
        }
    };
    let plants: [(&str, String, &str); 3] = [
        (
            "a production that is a number",
            detach_production(|entry| entry.insert("production", value("5"))),
            "its binding's production is no object",
        ),
        (
            "a header that is a number",
            detach_production(production("[1]")),
            "a header of its binding's scope is no string",
        ),
        (
            "a number after a header that resolves to no body",
            detach_production(production(r#"["fn nowhere", 1]"#)),
            "a header of its binding's scope is no string",
        ),
    ];
    for (label, declared, reason) in plants {
        let mut plants = with_catalog(|catalog| {
            row(catalog, "row-detach")
                .insert("survives", value(r#"{"reason": "planted", "passed": []}"#));
        });
        plants.push((super::GENMC, text(declared)));
        let (report, code) = checked(plants);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false), "{label}");
        assert_eq!(
            messages_of(&report, "row"),
            [format!("row 'row-detach' is malformed: {reason}")],
            "{label}"
        );
        let row_detach: Vec<&Value> = items(member(&report, "refusals"))
            .iter()
            .filter(|entry| match get(entry, "message") {
                Value::String(message) => message.to_string().contains("row-detach"),
                _ => false,
            })
            .collect();
        assert_eq!(row_detach.len(), 1, "{label}: {report:?}");
    }
}

/// `row_entries` gives a row's entries with the result each run must give, `killed`, `survived` or none,
/// and refuses a row with a malformed disposition or none by the row's id.
#[test]
fn row_entries_gives_each_disposition_its_entries_and_its_result() {
    let mut planted = catalog();
    let entry = |planted: &mut Value| Value::Object(row(planted, "fill-observe").clone());
    let read = |row: &Value| match row {
        Value::Object(row) => row_entries(row).map(|(entries, wanted)| {
            (
                entries
                    .into_iter()
                    .map(|entry| Value::Object(entry.clone()))
                    .collect::<Vec<_>>(),
                wanted,
            )
        }),
        _ => panic!("a row is an object"),
    };
    decided(
        &mut planted,
        "fill-observe",
        "kill",
        list(&[value(DEPARTED), value(FOLLOWER)]),
    );
    assert_eq!(
        read(&entry(&mut planted)),
        Ok((vec![value(DEPARTED), value(FOLLOWER)], Some("killed")))
    );
    let passed = with(
        r#"{"lane": "genmc"}"#,
        &[("tests", names(&["join-production"]))],
    );
    let departed_passed = with(
        r#"{"lane": "loom"}"#,
        &[("tests", get(&value(DEPARTED), "tests").clone())],
    );
    decided(
        &mut planted,
        "fill-observe",
        "survives",
        Value::Object({
            let mut survives = Object::new();
            survives.insert("reason", string("planted"));
            survives.insert("passed", list(&[passed.clone(), departed_passed.clone()]));
            survives
        }),
    );
    assert_eq!(
        read(&entry(&mut planted)),
        Ok((vec![passed, departed_passed], Some("survived")))
    );
    needing(
        &mut planted,
        "fill-observe",
        list(&[value(FREED), value(FOLLOWER)]),
    );
    assert_eq!(
        read(&entry(&mut planted)),
        Ok((vec![value(FREED), value(FOLLOWER)], None))
    );
    decided(&mut planted, "fill-observe", "kill", list(&[]));
    assert_eq!(
        read(&entry(&mut planted)),
        Err(Text::from(
            "fill-observe: its kill disposition is malformed"
        ))
    );
    row(&mut planted, "fill-observe").remove("kill");
    assert_eq!(
        read(&entry(&mut planted)),
        Err(Text::from("fill-observe: it holds no disposition"))
    );
    assert_eq!(
        read(&value(r#"{"id": 7, "kill": []}"#)),
        Err(Text::from("7: its kill disposition is malformed"))
    );
}

/// A site after an `fn` nested in its enclosing item lies at the item's own level, also where the
/// nested body's `}` directly precedes the site in the normalized text.
#[test]
fn a_site_after_a_nested_item_lies_in_its_enclosing_item() {
    let call = "std::sync::atomic::fence(Ordering::SeqCst);";
    let planted = source(
        FILL,
        ANCHOR,
        &format!("fn extra() {{\n    fn inner() {{}}\n    {call}\n}}\n\n{ANCHOR}"),
    );
    let mut plants = with_catalog(|catalog| {
        rows(catalog).push(planted_row(&[
            ("find", string(call)),
            ("replace", string("")),
        ]));
    });
    plants.push((FILL, text(planted)));
    accepted(plants);
}

/// A word that starts where a path attribute's match ends lies outside it and is refused on its own.
#[test]
fn a_word_after_a_path_attribute_is_its_own_refusal() {
    let loaded = "#[cfg_attr(x, path =include)]\nmod extra;\n\n";
    let planted = source(FILL, ANCHOR, &format!("{loaded}{ANCHOR}"));
    let line = planted[..planted.find(loaded).expect("the plant stands")]
        .matches('\n')
        .count()
        + 1;
    let (report, code) = checked(vec![(FILL, text(planted))]);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        messages_of(&report, "scope file"),
        [
            lacks(STEPS),
            format!(
                "{FILL}:{line}: #[cfg_attr(x, path = can load source that the catalog does not scope"
            ),
            format!("{FILL}:{line}: include can load source that the catalog does not scope"),
            format!(
                "{FILL}:{}: mod can load source that the catalog does not scope",
                line + 1
            ),
        ]
    );
}

/// A package name with no form as a path, a lone surrogate, names a package with no sources and no
/// kernel texts: the check exits 1 and refuses each listed file as one the package does not include.
#[test]
fn a_package_name_with_no_path_form_reads_as_an_empty_package() {
    let mut declared = value(&committed(super::GENMC));
    object(&mut declared).insert("package", value(r#""\ud800""#));
    let planted = json::dump(&declared);
    let spied = std::cell::RefCell::new(Vec::new());
    let committed_read = reader(vec![]);
    let read = |path: &str| {
        spied.borrow_mut().push(path.to_owned());
        if path == super::GENMC {
            Ok(planted.clone())
        } else {
            committed_read(path)
        }
    };
    let (report, code) = linkless(check(&read, &top(), &top(), EXTERNAL, &package_sources));
    let holder = "crates/kestrike/src/bind/group.rs";
    assert!(committed(holder).contains("#[path"));
    assert!(
        spied.borrow().iter().any(|path| path == holder),
        "the scope rule reads its path holders"
    );
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(*member(&report, "sites"), value("0"));
    let refused = messages_of(&report, "scope file");
    for file in items(get(&catalog(), "files")) {
        let Value::String(file) = file else {
            panic!("a file is a string");
        };
        let message =
            format!("{file} is listed and the kernel package includes no production file there");
        assert!(refused.contains(&message), "{message} in {refused:?}");
    }
    assert!(
        messages_of(&report, "reference")
            .iter()
            .any(|message| message
                == "fill-observe: join-production has no kernel file of its family"),
        "{report:?}"
    );
}

/// Plants of the fill file with `function` added before its anchor and of the catalog with `planted`
/// added to its rows.
fn with_extra(function: &str, planted: Vec<Value>) -> Plants<'static> {
    let fill = source(FILL, ANCHOR, &format!("{function}\n\n{ANCHOR}"));
    let catalog = catalog_with(|catalog| rows(catalog).extend(planted));
    vec![(FILL, text(fill)), (CATALOG, text(catalog))]
}

/// The production text blanks a test-only statement with one space per code point. A find that covers
/// that blank is refused as covering test-only text, with exit 1 and no credit. With the same code
/// points written as spaces in the source, the same find and replace are accepted, as is a find that
/// stands beside the blank and covers none of it. A find that covers the blank's last or first code
/// point alone, and one that holds no site, draw the same refusal. The checker accepts a find on the
/// line below the blank after a two-byte character that the production text keeps, where byte offsets
/// exceed code-point offsets, and rejects a find in that source that covers the blank's last code
/// point and deletes the fence.
#[test]
fn a_find_across_a_blanked_test_only_statement_is_refused() {
    let call = "std::sync::atomic::fence(Ordering::SeqCst);";
    let statement = "let probe = \"\u{e9}\";";
    let blank = format!(
        "{}\n    {}\n    ",
        " ".repeat(12),
        " ".repeat(statement.chars().count())
    );
    let planted = |body: String| {
        let fields = [
            ("find", string(&format!("{blank}{call}"))),
            ("replace", string(&blank)),
        ];
        let function = format!("fn extra() {{\n    {body}{call}\n}}");
        with_extra(&function, vec![planted_row(&fields)])
    };
    let (report, code) = checked(planted(format!("#[cfg(test)]\n    {statement}\n    ")));
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(*member(&report, "credited"), Value::Bool(false));
    assert_eq!(
        messages_of(&report, "find"),
        [format!("planted: its find covers test-only text of {FILL}")]
    );
    let report = accepted(planted(blank.clone()));
    assert_eq!(*member(&report, "sites"), value("30"));
    let beside = [("find", string(call)), ("replace", string(""))];
    let function = format!("fn extra() {{\n    #[cfg(test)]\n    {statement}\n    {call}\n}}");
    let adjacent =
        format!("fn extra() {{\n    #[cfg(test)] {statement}{call}#[cfg(test)] {statement}\n}}");
    let kept = format!(
        "fn extra() {{\n    let kept = \"\u{e9}\";\n    #[cfg(test)]\n    {statement}\n    {call}\n}}"
    );
    for function in [function.clone(), adjacent, kept.clone()] {
        accepted(with_extra(&function, vec![planted_row(&beside)]));
    }
    let covers = format!("planted: its find covers test-only text of {FILL}");
    let last = [
        ("find", string(&format!(" \n    {call}"))),
        ("replace", string(" \n    ")),
    ];
    refused_exactly(
        with_extra(&kept, vec![planted_row(&last)]),
        &[
            ("find", covers.as_str()),
            (
                "unrowed site",
                &format!(
                    "{FILL}:{}: {call} lies in no row's find",
                    committed_line(FILL, ANCHOR) + 4
                ),
            ),
        ],
        "the blank's last code point behind a kept two-byte character",
    );
    let unsited = format!("fn extra() {{\n    {blank}");
    let first = "fn extra() {\n     ".to_owned();
    for find in [format!(" \n    {call}"), first, unsited] {
        let fields = [("find", string(&find)), ("replace", string(&find))];
        let (report, _) = checked(with_extra(&function, vec![planted_row(&fields)]));
        assert_eq!(
            messages_of(&report, "find"),
            std::slice::from_ref(&covers),
            "{find:?}"
        );
    }
}

#[test]
fn a_row_on_a_raw_ordering_replaces_its_whole_path() {
    let find = "s.load(r#Ordering::r#Acquire)";
    let planted = |replace: &str| {
        let function = format!("fn extra(s: &AtomicU64) -> u64 {{\n    {find}\n}}");
        let fields = [
            ("op", string("load")),
            ("find", string(find)),
            ("replace", string(replace)),
        ];
        with_extra(&function, vec![planted_row(&fields)])
    };
    accepted(planted("s.load(Ordering::Relaxed)"));
    refused(
        planted("s.load(r#Ordering::r#Relaxed)"),
        "step",
        "planted: its replace is not its find after one ",
    );
}

/// A site as a case expects it: its line, its text and its op.
type Read<'r> = (usize, &'r str, &'r str);

#[test]
fn a_fence_row_that_deletes_a_return_before_a_rooted_fence_is_refused() {
    let planted = |call: &str, replace: &str| {
        let fields = [("find", string(call)), ("replace", string(replace))];
        with_extra(
            &format!("fn extra() {{\n    {call}\n}}"),
            vec![planted_row(&fields)],
        )
    };
    for (word, cut) in [("return ", ""), ("break 'r#done ", "break 'r#")] {
        let call = format!("{word}::std::sync::atomic::fence(Ordering::SeqCst);");
        let report = refused(
            planted(&call, cut),
            "step",
            "planted: its replace is not its find after one fence step",
        );
        assert_eq!(
            messages_of(&report, "step"),
            ["planted: its replace is not its find after one fence step"],
            "{word}"
        );
        accepted(planted(&call, word));
    }
    let fence = "::std::sync::atomic::fence(Ordering::SeqCst);";
    let keywords = "as break const continue else enum extern false fn for if impl in let loop match \
                    mod move mut pub ref return static struct trait true type unsafe use where while \
                    async await dyn abstract become box do final macro override priv typeof unsized \
                    virtual yield try gen";
    assert_eq!(keywords.split(' ').count(), 48);
    for word in keywords
        .split(' ')
        .chain(["#return", "_", "break 'a", "break 'r#done"])
    {
        let text = format!("fn extra() {{\n    {word} {fence}\n}}\n");
        assert_eq!(
            read_sites(FILL, &text),
            (vec![(2, fence.to_owned(), "fence")], Vec::new()),
            "{word}"
        );
    }
    let far = " ".repeat(173);
    for (word, site) in [
        ("crate ", format!("crate {fence}")),
        ("self ", format!("self {fence}")),
        ("super ", format!("super {fence}")),
        ("Self ", format!("Self {fence}")),
        ("union ", format!("union {fence}")),
        ("_x ", format!("_x {fence}")),
        ("r#return ", format!("r#return {fence}")),
        (&format!("r#return{far}"), format!("r#return{far}{fence}")),
        (&format!("xreturn{far}"), format!("xreturn{far}{fence}")),
        (&format!("return{far}"), fence.to_owned()),
    ] {
        let text = format!("fn extra() {{\n    {word}{fence}\n}}\n");
        assert_eq!(
            read_sites(FILL, &text),
            (vec![(2, site, "fence")], Vec::new()),
            "{word}"
        );
    }
    for (gap, line) in [("return", 2), ("return\n", 3), ("_", 2)] {
        let text = format!("fn extra() {{\n    {gap}{fence}\n}}\n");
        assert_eq!(
            read_sites(FILL, &text),
            (vec![(line, fence.to_owned(), "fence")], Vec::new()),
            "{gap:?}"
        );
    }
    for (gap, line) in [
        ("$return ", 2),
        ("$ return ", 2),
        ("$ /* c */ return ", 2),
        (&format!("${}return ", " ".repeat(200)), 2),
        ("$r#return ", 2),
        ("$r#return", 2),
    ] {
        let text = format!("fn extra() {{\n    {gap}{fence}\n}}\n");
        let (sites, defects) = read_sites(FILL, &text);
        assert_eq!(
            (sites.iter().map(|site| site.2).collect::<Vec<_>>(), defects),
            (
                vec!["unread"],
                vec![format!(
                    "{FILL}:{line}: a fence callee the matcher cannot delimit hides the sites it \
                     names from the matcher"
                )]
            ),
            "{gap:?}"
        );
    }
    let rooted = "::std::sync::atomic::fence(Ordering::SeqCst)";
    for (function, line) in [
        (
            format!(
                "fn extra(hits: u64, limit: u64, mode: Mode) {{\n    if hits < limit {{\n        \
                 match mode {{\n            Mode::Strong => {rooted},\n            Mode::Weak => \
                 {{}}\n        }}\n    }}\n}}"
            ),
            4,
        ),
        (
            format!(
                "fn extra(mode: Mode) {{\n    let shift = 1 << 3;\n    match mode {{\n        \
                 Mode::Strong => {rooted},\n        Mode::Weak => {{}}\n    }}\n}}"
            ),
            4,
        ),
    ] {
        assert_eq!(
            read_sites(FILL, &format!("{function}\n")),
            (vec![(line, rooted.to_owned(), "fence")], Vec::new()),
            "{function}"
        );
        let fields = [("find", string(rooted)), ("replace", string(""))];
        accepted(with_extra(&function, vec![planted_row(&fields)]));
    }
    let guarded = format!(
        "fn extra(hits: u64, limit: u64, mode: Mode) {{\n    match mode {{\n        Mode::Strong if \
         hits < limit => {rooted},\n        _ => {{}}\n    }}\n}}\n"
    );
    assert_eq!(
        read_sites(FILL, &guarded),
        (vec![(3, rooted.to_owned(), "fence")], Vec::new())
    );
    for call in [
        "<[u8; 1] as Gate>::fence();",
        "<Wrap<{ 1 }> as Gate>::fence();",
        "<[u8; 1] as Trigger>::apply_fence();",
        "<[u8; 1] as Gate> ::fence();",
        "<(u8, [u8; 1]) as Gate>::fence();",
    ] {
        assert_eq!(
            read_sites(FILL, &format!("fn extra() {{\n    {call}\n}}\n")),
            (vec![(2, call.to_owned(), "fence")], Vec::new()),
            "{call}"
        );
    }
    let compared = format!(
        "fn extra(low: u64, high: u64, n: u64) {{\n    if low < high && n > {rooted} {{\n    }}\n}}"
    );
    assert_eq!(
        read_sites(FILL, &format!("{compared}\n")),
        (vec![(2, rooted.to_owned(), "fence")], Vec::new())
    );
    let fields = [("find", string(rooted)), ("replace", string(""))];
    accepted(with_extra(&compared, vec![planted_row(&fields)]));
    let fields = [
        ("find", string(&format!("< high && n > {rooted}"))),
        ("replace", string("")),
    ];
    let report = refused(
        with_extra(&compared, vec![planted_row(&fields)]),
        "step",
        "planted: its replace is not its find after one fence step",
    );
    assert_eq!(
        messages_of(&report, "step"),
        ["planted: its replace is not its find after one fence step"]
    );
    for (before, after) in [
        ("probe!(< limit =>", ");"),
        ("let wide = 1 << 3; let more = { 2 } >", " ;"),
    ] {
        assert_eq!(
            read_sites(
                FILL,
                &format!("fn extra() {{\n    {before} {rooted}{after}\n}}\n")
            ),
            (vec![(2, rooted.to_owned(), "fence")], Vec::new()),
            "{before}"
        );
    }
    let marked = format!("::\u{200e}{}", &fence["::".len()..]);
    for (call, site) in [
        (format!("return\u{200e}{fence}"), fence),
        (format!("return {marked}"), marked.as_str()),
        (marked.clone(), marked.as_str()),
    ] {
        assert_eq!(
            read_sites(FILL, &format!("fn extra() {{\n    {call}\n}}\n")),
            (vec![(2, site.to_owned(), "fence")], Vec::new()),
            "{call:?}"
        );
    }
    let labeled = |label: &str| {
        format!("fn extra() {{\n    '{label}: loop {{ break '{label} {fence} }}\n}}\n")
    };
    assert_eq!(
        read_sites(FILL, &labeled("ab")),
        (vec![(2, fence.to_owned(), "fence")], Vec::new())
    );
    assert_eq!(
        read_sites(FILL, &labeled("a\u{338}b")),
        (vec![(2, fence.to_owned(), "fence")], Vec::new())
    );
    let marked = "a\u{338}b::fence(Ordering::SeqCst);";
    assert_eq!(
        read_sites(FILL, &format!("fn extra() {{\n    {marked}\n}}\n")),
        (vec![(2, marked.to_owned(), "fence")], Vec::new())
    );
}

#[test]
fn a_fence_row_that_keeps_a_raw_path_prefix_is_refused() {
    let planted = |call: &str, replace: &str| {
        let fields = [("find", string(call)), ("replace", string(replace))];
        with_extra(
            &format!("fn extra() {{\n    {call}\n}}"),
            vec![planted_row(&fields)],
        )
    };
    for (call, kept) in [
        (
            "std::sync::atomic::r#fence(Ordering::SeqCst);",
            "std::sync::atomic::r#",
        ),
        (
            "std::sync::atomic\u{200e}::r#fence(Ordering::SeqCst);",
            "std::sync::atomic\u{200e}",
        ),
        (
            "std::\u{200e}sync::atomic::r#fence(Ordering::SeqCst);",
            "std::\u{200e}",
        ),
        (
            "std::\u{200f}sync::atomic::fence(Ordering::SeqCst);",
            "std::\u{200f}",
        ),
    ] {
        let report = refused(
            planted(call, kept),
            "step",
            "planted: its replace is not its find after one fence step",
        );
        assert_eq!(
            messages_of(&report, "step"),
            ["planted: its replace is not its find after one fence step"],
            "{call}"
        );
        accepted(planted(call, ""));
    }
    for (call, site) in [
        (
            "std::sync::atomic\u{200f}::r#fence(Ordering::SeqCst);",
            "std::sync::atomic\u{200f}::r#fence(Ordering::SeqCst);",
        ),
        (
            "std::\u{200e}sync::atomic::fence(Ordering::SeqCst);",
            "std::\u{200e}sync::atomic::fence(Ordering::SeqCst);",
        ),
        (
            "std::sync::atomic::\u{200e}r#fence(Ordering::SeqCst);",
            "std::sync::atomic::\u{200e}r#fence(Ordering::SeqCst);",
        ),
        (
            "std::sync::atomic::\u{200f} r#fence(Ordering::SeqCst);",
            "std::sync::atomic::\u{200f} r#fence(Ordering::SeqCst);",
        ),
        (
            "std::sync::atomic:: r#fence(Ordering::SeqCst);",
            "std::sync::atomic:: r#fence(Ordering::SeqCst);",
        ),
        ("r#fence(Ordering::SeqCst);", "r#fence(Ordering::SeqCst);"),
    ] {
        let text = format!("fn extra() {{\n    {call}\n}}\n");
        assert_eq!(
            read_sites(FILL, &text),
            (vec![(2, site.to_owned(), "fence")], Vec::new()),
            "{call}"
        );
    }
}

/// An ordering before the last argument of `fetch_or` is no site: it is refused as a spelling that hides
/// its site, with exit 1 and no credit, and the two rows that weaken it hold no site. With `AcqRel` as
/// the last argument, the call is an `rmw` site and its two rows are accepted. A nested load is a load,
/// a store whose value holds `>>` is a store, a call of no atomic method orders nothing, a trailing
/// comma with white space or a comment leaves the ordering last, a bracketed or literal argument after
/// it does not, and a strength constant
/// mentioned before the last argument is unread despite its pin. A `<` behind a literal, a postfix
/// `.await` or the first `<` of a shift, and one with a comma directly inside its group, opens no
/// qualified path, so the comma after it separates arguments; a qualified path behind a comparison's
/// or a shift's `<` and one nested in another keep the ordering last. The `>` of `=>` and a turbofish
/// with no `>` leave the call's bracket inside the turbofish, which is refused.
#[test]
fn an_ordering_before_the_last_argument_of_an_rmw_is_refused() {
    let planted = |call: &str| {
        let rows = ["Acquire", "Release"]
            .map(|step| {
                planted_row(&[
                    ("id", string(&format!("planted-{}", step.to_lowercase()))),
                    ("op", string("rmw")),
                    ("find", string(call)),
                    ("replace", string(&call.replace("AcqRel", step))),
                ])
            })
            .to_vec();
        let function = format!("fn extra(state: &AtomicU64) {{\n    {call}\n}}");
        let fill = source(FILL, ANCHOR, &format!("{function}\n\n{ANCHOR}"));
        let line = fill[..fill.find(call).expect("the call stands")]
            .matches('\n')
            .count()
            + 1;
        (with_extra(&function, rows), line)
    };
    let (plants, line) = planted("state.fetch_or(Ordering::AcqRel as u64, Ordering::Relaxed);");
    let (report, code) = checked(plants);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(*member(&report, "credited"), Value::Bool(false));
    assert_eq!(
        messages_of(&report, "spelling"),
        [format!(
            "{FILL}:{line}: Ordering::AcqRel before the last argument of fetch_or hides its site \
             from the matcher"
        )]
    );
    assert_eq!(
        messages_of(&report, "find"),
        [
            "planted-acquire: its find holds 0 sites",
            "planted-release: its find holds 0 sites"
        ]
    );
    accepted(planted("state.fetch_or(Ordering::Relaxed as u64, Ordering::AcqRel);").0);
    let rows: [(&str, &[Read]); 3] = [
        (
            "fn f(a: &A, b: &A) {\n    a.store(b.load(Ordering::Acquire), Ordering::Release);\n}\n",
            &[
                (2, "Ordering::Acquire", "load"),
                (2, "Ordering::Release", "store"),
            ],
        ),
        (
            "fn f(x: &A, a: u64) {\n    x.store(a >> 3, Ordering::Release);\n}\n",
            &[(2, "Ordering::Release", "store")],
        ),
        (
            "fn f(word: &A) {\n    credits(word, Ordering::Relaxed);\n}\n",
            &[],
        ),
    ];
    for (text, expected) in rows {
        let expected: Vec<(usize, String, &str)> = expected
            .iter()
            .map(|&(line, token, op)| (line, token.to_owned(), op))
            .collect();
        assert_eq!(read_sites(FILL, text), (expected, Vec::new()), "{text}");
    }
    for last in [
        "Ordering::Release,\n    ",
        "Ordering::Release, /* v */ ",
        "Ordering::Release,\u{85}",
        "Ordering::Release.keep::<u8, u16>()",
        "Ordering::Release.keep::<Vec<u8>, fn(u8) -> u8>(),",
        "Ordering::Release, #[cfg(test)] \"probe\"",
        "if Ordering::Release == <Result<u8, u16> as Pick>::ORDER { a } else { b }",
        "Ordering::Release | <() as Mode<u8, u16>>::TAG",
        "Ordering::Release as <() as Pick<u8, u16>>::Value",
        "Ordering::Release | <<T as A<u8, u16>>::B as C>::D",
        "if Ordering::Release == o && x < <T as Trait<u8, u16>>::V { a } else { b }",
        "Ordering::Release as u64 | bits << <T as Trait<u8, u16>>::SHIFT",
    ] {
        let text = format!("fn f(x: &A, v: u64) {{\n    x.store(v, {last});\n}}\n");
        assert_eq!(
            read_sites(FILL, &text),
            (
                vec![(2, "Ordering::Release".to_owned(), "store")],
                Vec::new()
            ),
            "{last:?}"
        );
    }
    let firsts = [
        "Ordering::Release",
        "Ordering::Release.keep::<u8, u16>()",
        "Ordering::Release | <() as Mode<u8, u16>>::TAG",
        "Ordering::Release as <() as Pick<u8, u16>>::Value",
    ];
    for later in [
        "(v)",
        "()",
        "\"\"",
        "r#\"a\"#",
        "b'a'",
        "'a'",
        "v,",
        "\"probe\"",
    ] {
        for first in firsts {
            let text = format!("fn f(x: &A, v: u64) {{\n    x.store({first}, {later});\n}}\n");
            assert_eq!(
                read_sites(FILL, &text),
                (
                    Vec::new(),
                    vec![format!(
                        "{FILL}:2: Ordering::Release before the last argument of store hides its \
                         site from the matcher"
                    )]
                ),
                "{first}, {later}"
            );
        }
    }
    for first in firsts {
        let text = format!("fn f(x: &A, v: u64) {{\n    x.store({first}, \u{a0});\n}}\n");
        let reading = crate::orderings::sites::read(FILL, &text, EXTERNAL);
        assert_eq!(
            reading.refusal(),
            crate::rust_tokens::read(&text)
                .err()
                .map(crate::orderings::sites::SourceRefusal::Tokens)
                .as_ref(),
            "{first}"
        );
        assert_eq!(
            (
                reading.sites().len(),
                reading.defects().len(),
                reading.refusal().map(|refusal| refusal.line())
            ),
            (0, 0, Some(2)),
            "{first}"
        );
    }
    let compared = "fn f(x: &A) {\n    x.store(Ordering::Release == o && w < v, v > ::e);\n}\n";
    assert_eq!(
        read_sites(FILL, compared),
        (
            Vec::new(),
            vec![format!(
                "{FILL}:2: Ordering::Release before the last argument of store hides its site from \
                 the matcher"
            )]
        )
    );
    let larger = "if n > ::core::primitive::u8::MIN { o } else { Ordering::Relaxed }";
    for (call, ordering, method) in [
        (
            format!("x.store(Ordering::Release == o && 'a' < limit, {larger});"),
            "Release",
            "store",
        ),
        (
            "x.store(Ordering::Release == o && \"a\" < name, if n > ::std::env::consts::OS { o } \
             else { Ordering::Relaxed });"
                .to_owned(),
            "Release",
            "store",
        ),
        (
            format!(
                "x.store(Ordering::Release == o && std::future::ready(n).await < n, {larger});"
            ),
            "Release",
            "store",
        ),
        (
            "x.fetch_or(Ordering::AcqRel as u64 + 1 << 1, if pick > ::core::primitive::u64::MIN { \
             Ordering::Relaxed } else { fallback });"
                .to_owned(),
            "AcqRel",
            "fetch_or",
        ),
        (
            "stringify!(x.store(Ordering::Release == o && < limit, v > ::e));".to_owned(),
            "Release",
            "store",
        ),
        (
            "stringify!(x.store(Ordering::Release == o && 'a' < n < m, v >> ::e));".to_owned(),
            "Release",
            "store",
        ),
        (
            "stringify!(x.store(Ordering::Release == o && ready(n).await < n < m, v >> ::e));"
                .to_owned(),
            "Release",
            "store",
        ),
        (
            "stringify!(x.fetch_or(Ordering::AcqRel as u64 + 1 << 1 < m, v >> ::e));".to_owned(),
            "AcqRel",
            "fetch_or",
        ),
        (
            "stringify!(x.store(v, Ordering::Release as <() as Pick<u8, u16>>::Value, \"probe\"));"
                .to_owned(),
            "Release",
            "store",
        ),
        (
            "stringify!(x.fetch_or(1, Ordering::AcqRel.keep::<u8, u16()));".to_owned(),
            "AcqRel",
            "fetch_or",
        ),
    ] {
        assert_eq!(
            read_sites(FILL, &format!("fn f(x: &A) {{\n    {call}\n}}\n")),
            (
                Vec::new(),
                vec![format!(
                    "{FILL}:2: Ordering::{ordering} before the last argument of {method} hides its \
                     site from the matcher"
                )]
            ),
            "{call}"
        );
    }
    assert_eq!(
        read_sites(
            FILL,
            "fn f(x: &A) {\n    stringify!(x.fetch_or(1, Ordering::AcqRel.keep::<u8, u16>()));\n}\n"
        ),
        (vec![(2, "Ordering::AcqRel".to_owned(), "rmw")], Vec::new())
    );
    let swapped = "fn f(x: &A) {\n    x.swap(Ordering::AcqRel as u64, Ordering::Relaxed);\n}\n";
    assert_eq!(
        read_sites(FILL, swapped),
        (
            Vec::new(),
            vec![format!(
                "{FILL}:2: Ordering::AcqRel before the last argument of swap hides its site from \
                 the matcher"
            )]
        )
    );
    let unclosed = "fn f(state: &A) {\n    \
                    state.fetch_or(Ordering::AcqRel as u64 + helper::<u8, Ordering::Relaxed);\n}\n";
    let relayed = "macro_rules! relay {\n    \
                   ($x:ident.$m:ident($ty:ident::$ord:ident as u64::<, $last:expr)) => \
                   { $x.$m($ty::$ord as u64, $last) };\n}\nfn f(state: &A) {\n    \
                   relay!(state.fetch_or(Ordering::AcqRel as u64::<, Ordering::Relaxed));\n}\n";
    let arrowed = relayed
        .replace("$last:expr)", "$last:expr =>)")
        .replace("Ordering::Relaxed));", "Ordering::Relaxed =>));");
    assert_ne!(arrowed, relayed);
    for (text, line) in [(unclosed, 2), (relayed, 5), (&arrowed, 5)] {
        assert_eq!(
            read_sites(FILL, text),
            (
                Vec::new(),
                vec![format!(
                    "{FILL}:{line}: Ordering::AcqRel before the last argument of fetch_or hides \
                     its site from the matcher"
                )]
            ),
            "{text}"
        );
    }
    let constant = |call: &str| {
        format!(
            "impl Strength for Sequential {{\n    const RELOAD: Ordering = Ordering::SeqCst;\n}}\nfn visit<W: EraWord, S: Strength>(record: &W) {{\n    {call}\n}}\n"
        )
    };
    for (call, op) in [
        ("record.fetch_add(S::RELOAD, 1);", "unread"),
        ("record.fetch_add(1, S::RELOAD);", "rmw"),
        ("record.fetch_add(1, S::RELOAD.keep::<u8, u16>());", "rmw"),
        (
            "record.fetch_add(1, S::RELOAD, #[cfg(test)] \"probe\");",
            "rmw",
        ),
        ("record.fetch_add(1, S::RELOAD, \"probe\");", "unread"),
        (
            "record.fetch_add(1, S::RELOAD | <() as Mode<u8, u16>>::TAG);",
            "rmw",
        ),
        (
            "record.fetch_add(S::RELOAD | <() as Mode<u8, u16>>::TAG, 1);",
            "unread",
        ),
    ] {
        let expected = vec![(2, "Ordering::SeqCst".to_owned(), op)];
        assert_eq!(
            read_sites(CREDIT, &constant(call)),
            (expected, Vec::new()),
            "{call}"
        );
    }
}

/// A decided catalog in which the last of a survivor's several passed entries holds a `failure`
/// member, the number 7 or null, is refused for that disposition's shape, with exit 1 and no credit. The
/// same catalog without the member is accepted and credited.
#[test]
fn a_survivor_whose_passed_entry_holds_a_failure_is_refused() {
    let id = items(get(&catalog(), "rows"))
        .iter()
        .find(|entry| items(get(get(entry, "unrun"), "needs")).len() > 1)
        .map(|entry| match get(entry, "id") {
            Value::String(id) => id.to_string(),
            id => panic!("an id is a string: {id:?}"),
        })
        .expect("a row needs two runs");
    let planted = |failure: Option<&'static str>| {
        let id = id.clone();
        with_catalog(move |catalog| {
            survived(catalog);
            let Some(Value::Object(survives)) = row(catalog, &id).get_mut("survives") else {
                panic!("{id} survives");
            };
            let Some(Value::Array(passed)) = survives.get_mut("passed") else {
                panic!("{id} lists its passed runs");
            };
            if let Some(failure) = failure {
                let last = passed.last_mut().expect("the row passes a run");
                object(last).insert("failure", value(failure));
            }
        })
    };
    let message = format!(
        "{id}: its survives disposition lacks a field, holds an empty one or has the wrong shape"
    );
    for failure in ["7", "null", "\"planted\""] {
        let report = refused(planted(Some(failure)), "disposition", &message);
        assert_eq!(
            messages_of(&report, "disposition"),
            std::slice::from_ref(&message)
        );
    }
    let report = accepted(planted(None));
    assert_eq!(*member(&report, "credited"), Value::Bool(true));
}

/// A binding whose production call is a lone comment, which normalizes to empty text, is refused as
/// holding no call, with exit 1 and no credit. The committed call with that comment after it is
/// accepted.
#[test]
fn a_binding_whose_call_is_a_comment_is_refused() {
    let planted = |call: fn(&str) -> String| {
        let declared = detach_production(move |entry| match entry.get_mut("production") {
            Some(Value::Object(production)) => {
                let Some(Value::String(committed)) = production.get("call") else {
                    panic!("the binding names a call");
                };
                let planted = call(&committed.to_string());
                production.insert("call", string(&planted));
            }
            _ => panic!("the binding has a production entry"),
        });
        vec![(super::GENMC, text(declared))]
    };
    let report = refused(
        planted(|_| "/* */".to_owned()),
        "reference",
        "row-detach: binding 'join-detach-release' holds no call or scope",
    );
    assert_eq!(
        messages_of(&report, "reference"),
        ["row-detach: binding 'join-detach-release' holds no call or scope"]
    );
    accepted(planted(|committed| format!("{committed} /* */")));
}

/// The enclosing-item check judges a row at its site's place in the body. A row whose site lies in a
/// nested `fn`, beside an outer statement equal to its find after normalization, is refused as nested,
/// with exit 1 and no credit. With the same statement directly in the outer body, both rows are
/// accepted, as they are with the statement in a closure after a nested `fn` whose parameter list holds
/// `impl Tr`, `impl Tr<{ N }>` or `impl Tr<[(); { N }]>` or whose return type holds
/// `[impl Tr<{ N }>]`, and in an `if` block after a macro call whose tokens hold `impl Tr<{ 1 > 0 }, { 1 }>`.
/// U+200E or U+200F between a header's `<` or `,` and its const argument leaves the row refused as
/// nested. A row whose scope names another item that holds the lookalike, and not its site,
/// is refused as resolving to no body that holds its site; with its own item named it is accepted.
#[test]
fn a_nested_site_after_a_normalized_lookalike_is_refused() {
    let outer = "state.store(1, Ordering::Release);";
    let inner = "state.store(1,  Ordering::Release);";
    let planted = |body: String| {
        let function = format!("fn extra(state: &AtomicU64) {{\n    {outer}\n{body}}}");
        let rows = [("outer", outer), ("inner", inner)]
            .map(|(name, find)| {
                planted_row(&[
                    ("id", string(&format!("planted-{name}"))),
                    ("op", string("store")),
                    ("find", string(find)),
                    ("replace", string(&find.replace("Release", "Relaxed"))),
                ])
            })
            .to_vec();
        with_extra(&function, rows)
    };
    for header in [
        "fn inner(state: &AtomicU64) {",
        "fn inner(state: &AtomicU64) -> Ret<{ 1 }> {",
        "fn inner(state: &AtomicU64) where Ret<{ 1 }>: Sized {",
        "fn inner(state: &AtomicU64) -> Ret<{ 2 > 1 }, { true }> {",
        "fn inner(state: &AtomicU64) -> Ret<{ 4 >> 1 }, { 1 }> {",
        "fn inner(state: &AtomicU64, _: [u8; 4 >> 1]) -> Ret<{ 1 }> {",
        "fn inner(state: &AtomicU64) -> Ret<\u{200e}{ 1 }> {",
        "fn inner(state: &AtomicU64) where Ret<\u{200e}{ 1 }>: Sized {",
        "fn inner(state: &AtomicU64) -> Ret<{ 2 > 1 },\u{200f}{ true }> {",
    ] {
        let (report, code) = checked(planted(format!("    {header}\n        {inner}\n    }}\n")));
        assert_eq!(code, 1, "{header}: {report:?}");
        assert_eq!(*member(&report, "credited"), Value::Bool(false));
        assert_eq!(
            messages_of(&report, "enclosing item"),
            ["planted-inner: its site lies in an item nested in fn extra"],
            "{header}"
        );
    }
    accepted(planted(format!("    {inner}\n")));
    accepted(planted(format!(
        "    fn inner() -> Ret<{{ 1 }}> {{}}\n    {inner}\n"
    )));
    accepted(planted(format!(
        "    fn inner(probe: impl Tr<{{ N }}>) {{}}\n    call(|| {{\n        {inner}\n    }});\n"
    )));
    for before in [
        "fn inner(probe: impl Tr) {}",
        "fn inner(probe: impl Tr<[(); { N }]>) {}",
        "fn inner() -> &'static [impl Tr<{ N }>] { &[Concrete] }",
    ] {
        accepted(planted(format!(
            "    {before}\n    call(|| {{\n        {inner}\n    }});\n"
        )));
    }
    accepted(planted(format!(
        "    probe! {{ impl Tr<{{ 1 > 0 }}, {{ 1 }}> }}\n    if true {{\n        {inner}\n    }}\n"
    )));
    accepted(planted(format!(
        "    probe! {{\n        fn shape() if simple < 3 {{\n        }} else {{\n            {inner}\n        \
         }}\n    }}\n"
    )));
    for before in [
        "fn inner() where [(); (1 < 2) as usize]: Sized, {}\n    if true {",
        "fn inner() where Ret<{ 1 < 2 }>: Sized, {}\n    if true {",
        "if core::mem::size_of::<fn() -> Ret<{ 1 }>>() > 0 {",
        "let _ = |_: fn () -> Ret<{ 1 }>| {",
        "if r#impl::<{ 1 }>() {",
        "let _: fn() -> Ret<{ 1 }> = {",
    ] {
        let after = if before.starts_with("let") { "};" } else { "}" };
        accepted(planted(format!(
            "    {before}\n        {inner}\n    {after}\n"
        )));
    }
    let scoped = |scope: &str| {
        let function = format!(
            "fn extra(state: &AtomicU64) {{\n    {outer}\n}}\n\nfn other(state: &AtomicU64) {{\n    {inner}\n    let _ = state;\n}}"
        );
        let rows = [("outer", outer, "fn extra"), ("inner", inner, scope)]
            .map(|(name, find, scope)| {
                planted_row(&[
                    ("id", string(&format!("planted-{name}"))),
                    ("op", string("store")),
                    ("find", string(find)),
                    ("replace", string(&find.replace("Release", "Relaxed"))),
                    ("scope", Value::Array(vec![string(scope)])),
                ])
            })
            .to_vec();
        with_extra(&function, rows)
    };
    let (report, code) = checked(scoped("fn extra"));
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        messages_of(&report, "enclosing item"),
        ["planted-inner: fn extra resolves to 1 bodies, or its body lacks the find"]
    );
    accepted(scoped("fn other"));
    let header = "(record: &W) {\n    probe::note(Primitive::Store);\n    record.store(INACTIVE, ";
    let reaching = with_catalog(|catalog| {
        let planted = row(catalog, "grace-unpin");
        planted.insert("find", string(&format!("{header}Ordering::Release);")));
        planted.insert("replace", string(&format!("{header}Ordering::Relaxed);")));
    });
    let lacking = "grace-unpin: fn unpin resolves to 1 bodies, or its body lacks the find";
    let report = refused(reaching, "enclosing item", lacking);
    assert_eq!(messages_of(&report, "enclosing item"), [lacking]);
}

/// A package whose path names no directory, whether missing, a file, a link to a file or a dangling
/// link, stops the check with exit 2 and a report of one `error` member that names the package as
/// declared. A package that climbs, is absolute or is a link to a directory beside the checkout stops
/// it with exit 2 and an `error` that names the path as outside the checkout. A package that names a
/// directory of the checkout, through a link or as the root, is accepted beside an empty catalog with
/// no site, which the report does not credit.
#[test]
fn a_package_that_names_no_directory_is_unreadable() {
    let scratch = crate::paths::tests::Scratch::new("check-package");
    let root = scratch.0.join("top");
    fs::create_dir_all(root.join("empty")).expect("the directory is made");
    fs::write(root.join("file"), "").expect("the file is written");
    std::os::unix::fs::symlink("missing", root.join("dangling")).expect("the link is made");
    std::os::unix::fs::symlink("empty", root.join("linked")).expect("the link is made");
    std::os::unix::fs::symlink("file", root.join("linked-file")).expect("the link is made");
    let second = scratch.0.join("second");
    fs::create_dir(&second).expect("the directory is made");
    fs::create_dir(scratch.0.join("beside")).expect("the directory is made");
    std::os::unix::fs::symlink("../beside", second.join("leaving")).expect("the link is made");
    fs::create_dir(root.join("quo\"te\\d")).expect("the directory is made");
    let planted = |package: Value| {
        let mut declared = value(&committed(super::GENMC));
        object(&mut declared).insert("package", package);
        vec![
            (CATALOG, text(r#"{"files": [], "rows": []}"#.to_owned())),
            (super::GENMC, text(json::dump(&declared))),
        ]
    };
    for package in [
        "missing",
        "file",
        "dangling",
        "linked-file",
        "missing\\udcff",
        "missing\\\\udcff",
    ] {
        let (report, code) = checked_at(&root, planted(value(&format!("\"{package}\""))), EXTERNAL);
        let mut expected = Object::new();
        expected.insert(
            "error",
            value(&format!(
                "\"unreadable kernel package: {package} names no directory\""
            )),
        );
        assert_eq!((code, report), (2, Value::Object(expected)), "{package}");
    }
    let absolute = root.join("empty").to_str().expect("UTF-8").to_owned();
    for (top, package, reason) in [
        (&root, "../top/empty", "holds a .. component"),
        (&root, absolute.as_str(), "is absolute"),
        (&second, "leaving", "leaves the checkout through a link"),
    ] {
        let (report, code) = checked_at(top, planted(string(package)), EXTERNAL);
        let mut expected = Object::new();
        let error = format!(
            "a path outside the checkout: the GenMC declaration's package {} {reason}",
            repr(&string(package))
        );
        expected.insert("error", string(&error));
        assert_eq!((code, report), (2, Value::Object(expected)), "{package}");
    }
    for package in ["empty", "linked", ".", "", "quo\"te\\d"] {
        let (report, code) = checked_at(&root, planted(string(package)), EXTERNAL);
        assert_eq!(
            (
                code,
                member(&report, "refusals"),
                member(&report, "sites"),
                member(&report, "credited")
            ),
            (
                0,
                &Value::Array(Vec::new()),
                &value("0"),
                &Value::Bool(false)
            ),
            "{package}"
        );
    }
}

#[test]
fn an_assertion_operand_is_no_message_literal() {
    let model = "crates/kestrike/src/storage/fill_model.rs";
    let planted = |assertion: &str, failure: &str| {
        let probe = format!("\nfn planted_probe(state: &str) {{\n    {assertion}\n}}\n");
        let mut plants = with_catalog(|catalog| {
            let need = with(DEPARTED, &[("failure", string(failure))]);
            needing(catalog, "fill-observe", list(&[need]));
        });
        let planted = format!("{}{probe}", committed(model));
        let line = planted.lines().count() - 1;
        plants.push((model, text(planted.clone())));
        (plants, line, planted)
    };
    let failure = "planted operand";
    let operand = "fill-observe: the failure 'planted operand' is no message literal of a model \
                   source of its tests";
    for assertion in [
        "assert!(state == \"planted operand\", \"planted message\");",
        "assert!((state.len() | 1) == \"planted operand\".len());",
        "assert!((state.len() < 1) == \"planted operand\".is_empty());",
        "assert!(pick::<u8>() == \"planted operand\");",
        "assert!(state > \"planted operand\");",
        "assert!(state.chars().all(|c| \"planted operand\".contains(c)));",
        "assert!(pick::<u8, u8>() == \"planted operand\");",
        "assert!(state.len() | 1 == \"planted operand\".len());",
    ] {
        let report = refused(planted(assertion, failure).0, "reference", operand);
        assert_eq!(messages_of(&report, "reference"), [operand], "{assertion}");
    }
    for assertion in [
        "assert!\u{1f}(state == \"planted operand\", \"planted message\");",
        "assert!\u{1f}(state == \"planted message\", \"planted operand\");",
    ] {
        let (plants, line, planted) = planted(assertion, failure);
        let refusal = crate::rust_tokens::read(&planted).expect_err("U+001F is no token");
        assert_eq!(refusal.line(), line, "{assertion}");
        let reason = refusal.reason();
        let sentence = format!("{model}:{line}: {reason}");
        let report = refused(plants, "scope file", &sentence);
        assert_eq!(
            under_the_stop(&report, &format!("{model}:{line}: ")),
            [sentence.as_str()],
            "{assertion}"
        );
        assert_eq!(
            messages_of(&report, "reference"),
            Vec::<String>::new(),
            "{assertion}"
        );
    }
    accepted(
        planted(
            "assert!(state == \"planted message\", \"planted operand\");",
            failure,
        )
        .0,
    );
    let (plants, line, _) = planted(
        "assert!(state == \"planted twice\", \"planted twice\");",
        "planted twice",
    );
    let read = reader(plants.clone());
    accepted(plants);
    let test = "storage::fill_model::two_owners_on_one_key_and_a_servicer";
    assert_eq!(
        loom_site(test, "planted twice", &read),
        Some((model.to_owned(), line))
    );
}

/// A scope header that normalizes to empty text resolves to no body: the committed scope with empty
/// headers or a lone comment after it is refused, with exit 1 and no credit, while the committed scope
/// is accepted, and ``, `fn unpin` resolves to no body.
#[test]
fn an_empty_scope_header_resolves_to_no_body() {
    let planted = |scope: &str| {
        let scope = value(scope);
        with_catalog(move |catalog| {
            row(catalog, "grace-unpin").insert("scope", scope);
        })
    };
    for (scope, message) in [
        (
            r#"["fn unpin", "", ""]"#,
            "grace-unpin: fn unpin >  >  resolves to 0 bodies, or its body lacks the find",
        ),
        (
            r#"["fn unpin", " /* */"]"#,
            "grace-unpin: fn unpin >  /* */ resolves to 0 bodies, or its body lacks the find",
        ),
    ] {
        let report = refused(planted(scope), "enclosing item", message);
        assert_eq!(messages_of(&report, "enclosing item"), [message], "{scope}");
    }
    accepted(planted(r#"["fn unpin"]"#));
    let bound = |scope: &'static str| {
        let declared = detach_production(move |entry| match entry.get_mut("production") {
            Some(Value::Object(production)) => {
                production.insert("scope", value(scope));
            }
            _ => panic!("the binding has a production entry"),
        });
        vec![(super::GENMC, text(declared))]
    };
    accepted(bound("[]"));
    let report = refused(bound(r#"["/* */"]"#), "enclosing item", "row-detach: ");
    assert_eq!(
        messages_of(&report, "enclosing item"),
        ["row-detach: /* */ resolves to 0 bodies, or its body lacks the find"]
    );
    sentence(
        planted(r#"["", "fn unpin"]"#),
        "enclosing item",
        "grace-unpin:  > fn unpin resolves to 0 bodies, or its body lacks the find",
    );
}

/// A package source named exactly `.rs` is a kernel text, and its `#[path]` include of a production
/// file that `files` lacks is refused, with exit 1 and no credit. The same source including a listed
/// production file is accepted.
#[test]
fn a_production_file_a_source_named_dot_rs_includes_and_files_lacks_is_refused() {
    let up = "../".repeat(Path::new(PACKAGE).join("src").iter().count());
    let scratch = planted_package(&[], Some(""));
    let include = format!("#[path = \"{up}{SLOT}\"]\nmod s;\n");
    fs::write(package_of(&scratch).join("src/.rs"), include).expect("the source is written");
    let slot = || (SLOT, text(String::new()));
    let report = refused_at(&root_of(&scratch), vec![slot()], "scope file", &lacks(SLOT));
    assert_eq!(messages_of(&report, "scope file"), [lacks(SLOT)]);
    let listed = catalog_with(|catalog| match object(catalog).get_mut("files") {
        Some(Value::Array(files)) => files.push(string(SLOT)),
        _ => panic!("the catalog lists files"),
    });
    let plants = vec![slot(), (CATALOG, text(listed))];
    let (report, code) = checked_at(&root_of(&scratch), plants, EXTERNAL);
    assert_eq!(
        (code, member(&report, "refusals")),
        (0, &Value::Array(Vec::new())),
        "{report:?}"
    );
}

/// A path holder that `read` refuses holds no path attribute: with the fill module moved by a path
/// attribute, the holder's own attribute for `fill.rs` gives the refusal of a file declared elsewhere
/// while it reads, and the refusal of a file no module file declares while it is refused.
/// The checker takes the holder's declarations from `read` even when the holder declares `fill.rs`
/// through a `#[path]` attribute on disk. A refused holder stops every exclusion, so its report holds
/// the stop's line and the refusal that `files` lacks [`STEPS`]. The checker asks `read` for the
/// holder once and keeps that text: under a reader that refuses a second request for the holder, the
/// report holds the refusal of a file declared elsewhere.
#[test]
fn an_unreadable_path_holder_drops_its_declarations() {
    let holder = "crates/kestrike/src/failover/reconcile_tests.rs";
    let moved = source(
        STORAGE,
        "\nmod fill;\n",
        "\n#[path = \"fill_v2.rs\"]\nmod fill;\n",
    );
    let decoy = format!(
        "{}\n#[path = \"../storage/fill.rs\"]\nmod decoy;\n",
        committed(holder)
    );
    let scratch = planted_package(&[], Some(""));
    let tree = root_of(&scratch);
    let planted = "crates/kestrike/src/planted_holder.rs";
    let attribute = "#[path = \"storage/fill.rs\"]\nmod decoy;\n";
    fs::create_dir_all(tree.join("crates/kestrike/src")).expect("the directory is made");
    create(&tree.join(planted), attribute);
    let elsewhere = format!("{FILL} is declared only by a path attribute outside its module files");
    let undeclared = format!("the kernel package includes {FILL} and no module file declares it");
    for (tree, holder, plant, head, stop) in [
        (top(), holder, text(decoy), &elsewhere, false),
        (top(), holder, Plant::Refused, &undeclared, true),
        (
            tree.clone(),
            planted,
            text(attribute.to_owned()),
            &elsewhere,
            false,
        ),
        (tree.clone(), planted, Plant::Refused, &undeclared, true),
    ] {
        let read = reader(vec![(STORAGE, text(moved.clone())), (holder, plant)]);
        let (report, code) = check(&read, &tree, &tree, EXTERNAL, &package_sources);
        assert_eq!(code, 1, "{report:?}");
        let messages = if stop {
            under_the_stop(&report, &format!("{holder}: a source that cannot be read"))
        } else {
            messages_of(&report, "scope file")
        };
        assert_eq!(
            (messages.len(), messages[0].starts_with(head.as_str())),
            (2, true),
            "{holder}: {messages:?}"
        );
    }
    let others = reader(vec![(STORAGE, text(moved))]);
    let requests = std::cell::Cell::new(0);
    let once = |path: &str| {
        if path != planted {
            return others(path);
        }
        requests.set(requests.get() + 1);
        if requests.get() == 1 {
            Ok(attribute.to_owned())
        } else {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        }
    };
    let (report, code) = check(&once, &tree, &tree, EXTERNAL, &package_sources);
    assert_eq!(code, 1, "{report:?}");
    let messages = messages_of(&report, "scope file");
    assert_eq!(
        (
            requests.get(),
            messages.len(),
            messages[0].starts_with(elsewhere.as_str())
        ),
        (1, 2, true),
        "{messages:?}"
    );
}

/// A lone surrogate inside a comment of a scope header or of a binding call normalizes away, and one in
/// the last segment of a loom test name stays out of the model source lookup: each is accepted. A lone
/// surrogate outside a comment causes an enclosing-item refusal in a scope header or a reference
/// refusal in a binding call. Model source lookup fails for a lone surrogate appended to the segment
/// that names the file module `fill_model`.
#[test]
fn a_lone_surrogate_counts_only_where_the_check_reads_it() {
    let scope = |planted: &'static str| {
        with_catalog(move |catalog| {
            row(catalog, "grace-unpin").insert("scope", value(planted));
        })
    };
    accepted(scope(r#"["fn unpin /*\ud800*/"]"#));
    let (report, _) = checked(scope(r#"["fn unpin \ud800"]"#));
    assert_eq!(
        refusals_of(&report, "enclosing item"),
        [&value(
            r#""grace-unpin: fn unpin \ud800 resolves to 0 bodies, or its body lacks the find""#
        )]
    );
    let call = |suffix: &'static str| {
        let declared = detach_production(|entry| match entry.get_mut("production") {
            Some(Value::Object(production)) => {
                let planted = format!(r#""self.observers.fetch_sub{suffix}""#);
                production.insert("call", value(&planted));
            }
            _ => panic!("the binding has a production entry"),
        });
        vec![(super::GENMC, text(declared))]
    };
    accepted(call(r" /*\ud800*/"));
    sentence(
        call(r"\ud800"),
        "reference",
        r"row-detach: binding 'join-detach-release' binds 'self.observers.fetch_sub\ud800', which its find lacks",
    );
    let named = |test: &'static str| {
        let mut records = value(&committed(super::OBLIGATIONS));
        let listed = match object(&mut records).get_mut("records") {
            Some(Value::Array(listed)) => listed,
            _ => panic!("the obligation records list records"),
        };
        let tests = listed
            .iter_mut()
            .map(object)
            .find_map(|record| match record.get_mut("tests") {
                Some(Value::Array(tests))
                    if tests.contains(&string(&format!(
                        "{FILL_MODEL}two_owners_on_one_key_and_a_servicer"
                    ))) =>
                {
                    Some(tests)
                }
                _ => None,
            })
            .expect("a record lists the fill model's tests");
        let name = value(&format!("\"{test}\""));
        tests.push(name.clone());
        let mut plants = with_catalog(|catalog| {
            let need = with(DEPARTED, &[("tests", Value::Array(vec![name]))]);
            needing(catalog, "fill-observe", list(&[need]));
        });
        plants.push((super::OBLIGATIONS, text(json::dump(&records))));
        plants
    };
    accepted(named(r"storage::fill_model::\ud800"));
    let (report, _) = checked(named(r"storage::fill_model\ud800::t"));
    assert_eq!(
        refusals_of(&report, "reference"),
        [&value(
            r#""fill-observe: no model source of storage::fill_model\ud800::t can be read""#
        )]
    );
}

/// A row's find and its binding's call that hold the same lone surrogate: the find occurs 0 times, and
/// the call stands in the find, so the binding draws no refusal.
#[test]
fn a_find_and_a_call_of_one_lone_surrogate_draw_the_find_refusal_alone() {
    let declared = detach_production(|entry| match entry.get_mut("production") {
        Some(Value::Object(production)) => {
            production.insert("call", value(r#""\ud800""#));
        }
        _ => panic!("the binding has a production entry"),
    });
    let mut plants = with_catalog(|catalog| {
        row(catalog, "row-detach").insert("find", value(r#""\ud800""#));
    });
    plants.push((super::GENMC, text(declared)));
    let (report, code) = checked(plants);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        messages_of(&report, "find"),
        ["row-detach: its find occurs 0 times in crates/kestrike/src/storage/row.rs"]
    );
    assert!(refusals_of(&report, "reference").is_empty(), "{report:?}");
}

/// A GenMC kill entry whose cases come from two families is held to one `check!` message of each
/// family's kernel file: the join family's message alone is accepted for `join-production`, and the
/// same entry with `credit-seq-empty` beside it is refused, which leaves the decided catalog
/// uncredited. The checker rejects the entry in either order of its two cases. With the message
/// planted once in the credit family's kernel file, the checker accepts the entry in either order and
/// credits the catalog.
#[test]
fn a_genmc_failure_is_held_to_each_family_kernel() {
    let killed = |cases: &[&str]| {
        let entry = with(FREED, &[("tests", names(cases))]);
        with_catalog(move |catalog| {
            survived(catalog);
            decided(catalog, "row-observers", "kill", list(&[entry]));
        })
    };
    let report = accepted(killed(&["join-production"]));
    assert_eq!(*member(&report, "credited"), Value::Bool(true));
    let message = "a follower's record was freed or reissued under it";
    let scratch = planted_package(&[], Some(""));
    let kernel = package_of(&scratch).join("src/credit_kernel.rs");
    let held = fs::read_to_string(&kernel).expect("the kernel file reads");
    assert!(!held.contains(message));
    let planted = format!("{held}\nfn planted() {{\n    check!(false, c\"{message}\");\n}}\n");
    fs::write(&kernel, planted).expect("the kernel file is written");
    for cases in [
        ["join-production", "credit-seq-empty"],
        ["credit-seq-empty", "join-production"],
    ] {
        let (report, code) = checked(killed(&cases));
        assert_eq!(
            (
                code,
                member(&report, "credited"),
                messages_of(&report, "reference")
            ),
            (
                1,
                &Value::Bool(false),
                vec![format!(
                    "row-observers: the failure \"{message}\" is no one check! message of its \
                     cases' kernel file"
                )]
            ),
            "{cases:?}"
        );
        let (report, code) = checked_at(&root_of(&scratch), killed(&cases), EXTERNAL);
        assert_eq!(
            (
                code,
                member(&report, "refusals"),
                member(&report, "credited")
            ),
            (0, &Value::Array(Vec::new()), &Value::Bool(true)),
            "{cases:?}"
        );
    }
}

/// The report holds its six members in order and its rows in catalog order, and a plant that draws a
/// refusal in each of six passes gives them in the order of the passes: a listed file that cannot be
/// read, a hidden spelling, a row's disposition and its binding, a row that is no object, and an
/// unrowed site.
/// The checker ignores a hidden spelling quoted in a first-line comment.
#[test]
fn the_report_keeps_the_order_of_its_members_rows_and_refusals() {
    let report = accepted(vec![]);
    let Value::Object(members) = &report else {
        panic!("the report is an object");
    };
    let keys: Vec<String> = members.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(
        keys,
        ["refusals", "rows", "unrun", "sites", "excluded", "credited"]
    );
    let catalog_ids: Vec<Text> = items(get(&catalog(), "rows"))
        .iter()
        .map(|entry| match get(entry, "id") {
            Value::String(id) => id.clone(),
            id => panic!("an id is a string: {id:?}"),
        })
        .collect();
    assert_eq!(ids_of(&report), catalog_ids);
    let peek =
        "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.load(Ordering::Acquire)\n}\n\n";
    let import = "use std::sync::atomic::Ordering::*;";
    let fill = format!(
        "// {import}\n{}",
        source(FILL, ANCHOR, &format!("{import}\n{peek}{ANCHOR}"))
    );
    assert_eq!(fill.matches(peek).count(), 1);
    let line = fill[..fill.find(peek).expect("the plant stands")]
        .matches('\n')
        .count();
    let planted = catalog_with(|catalog| {
        rows(catalog).push(string("it is no object"));
        let visit = row(catalog, "grace-visit");
        visit.insert("find", string("no such text"));
        visit.insert("binding", string("join-detach-acquire"));
        visit.remove("scope");
        visit.insert("kill", list(&[]));
    });
    let (report, code) = checked(vec![
        (FILL, text(fill)),
        (GRACE, Plant::Refused),
        (CATALOG, text(planted)),
    ]);
    let Value::Object(members) = &report else {
        panic!("the report is an object");
    };
    let keys: Vec<String> = members.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(
        keys,
        [
            "refusals", "rows", "unrun", "sites", "excluded", "stop", "credited"
        ]
    );
    let refusals = refusal_pairs(&report);
    let expected = [
        ("scope file", lacks(STEPS)),
        ("scope file", format!("{GRACE} cannot be read")),
        (
            "spelling",
            format!("{FILL}:{line}: Ordering::* hides the sites it names from the matcher"),
        ),
        (
            "disposition",
            "grace-visit: it holds 2 dispositions ['kill', 'unrun']".to_owned(),
        ),
        (
            "reference",
            format!("grace-visit: binding 'join-detach-acquire' binds no operation in {GRACE}"),
        ),
        (
            "row",
            "row 'it is no object' is malformed: it is no object".to_owned(),
        ),
        (
            "unrowed site",
            format!(
                "{FILL}:{}: Ordering::Acquire lies in no row's find",
                line + 2
            ),
        ),
    ]
    .map(|(name, message)| (Text::from(name), Text::from(message.as_str())));
    assert_eq!((code, refusals), (1, expected.to_vec()));
}

/// A loom test that several entries name is held to the first model source the check finds for it.
/// The reader gives the model file of the fill tests its committed text for the walk of the crate's
/// sources and for one lookup of each test of that file that a `kill` or an `unrun` entry names, by
/// the count of requests one lookup makes, and from the request after those a text that holds no
/// message literal, which would refuse each later entry that names such a test. The check accepts the catalog, asks for the file that many times, and
/// hands over the committed text for each of those tests.
#[test]
fn a_loom_test_named_by_several_entries_is_held_to_its_first_model_source() {
    const MODEL: &str = "crates/kestrike/src/storage/fill_model.rs";
    let mut named = Vec::new();
    for row in items(get(&catalog(), "rows")) {
        let Value::Object(row) = row else {
            panic!("a row is an object");
        };
        let (entries, wanted) = row_entries(row).expect("a well-formed row");
        for entry in entries.into_iter().filter(|_| wanted != Some("survived")) {
            let Some(Value::Array(tests)) = entry.get("tests") else {
                panic!("an entry lists its tests");
            };
            named.extend(tests.iter().filter_map(|test| match test {
                Value::String(test) if test.to_string().starts_with("storage::fill_model::") => {
                    Some(test.clone())
                }
                _ => None,
            }));
        }
    }
    let tests: BTreeSet<Text> = named.iter().cloned().collect();
    assert!(
        named.len() > tests.len() && !tests.is_empty(),
        "{} entries name {} tests",
        named.len(),
        tests.len()
    );
    let first = committed(MODEL);
    let requests = std::cell::Cell::new(0);
    let committed_read = reader(vec![]);
    let counted = |path: &str| {
        requests.set(requests.get() + usize::from(path == MODEL));
        committed_read(path)
    };
    let one = tests.first().expect("a test").to_string();
    let looked = crate::orderings::sources::module_file(&one, &top(), &counted);
    assert_eq!(
        looked.expect("inside the checkout").map(|(name, _)| name),
        Some(MODEL.to_owned())
    );
    let stable = 1 + requests.replace(0) * tests.len();
    let read = |path: &str| {
        if path != MODEL {
            return committed_read(path);
        }
        requests.set(requests.get() + 1);
        Ok(if requests.get() <= stable {
            first.clone()
        } else {
            "// a text with no message literal\n".to_owned()
        })
    };
    let (report, code, models) =
        super::check_models(&read, &top(), &top(), EXTERNAL, &package_sources);
    let (report, code) = linkless((report, code));
    assert_eq!(code, 0, "{report:?}");
    assert_eq!(requests.get(), stable, "the walk and one lookup a test");
    for test in &tests {
        assert_eq!(
            models.get(test),
            Some(&(MODEL.to_owned(), first.clone())),
            "{test}"
        );
    }
}

fn open_storage() -> (String, String, usize) {
    let line = committed(STORAGE).matches('\n').count() + 2;
    let open = format!("{}\n/* open\n", committed(STORAGE));
    let refusal = crate::rust_tokens::read(&open).expect_err("the comment stays open");
    assert_eq!(refusal.line(), line);
    let sentence = format!("{STORAGE}:{line}: {}", refusal.reason());
    (open, sentence, line)
}

fn listed_once(report: &Value, sentence: &str) {
    assert_eq!(
        messages_of(report, "scope file")
            .iter()
            .filter(|message| **message == sentence)
            .count(),
        1,
        "{report:?}"
    );
}

#[test]
fn a_module_file_that_is_no_rust_is_refused_once() {
    let fill = "storage::fill_model::two_owners_on_one_key_and_a_servicer";
    let (open, sentence, line) = open_storage();
    let refusal = crate::rust_tokens::read(&open).expect_err("the comment stays open");
    let report = refused(vec![(STORAGE, text(open.clone()))], "scope file", &sentence);
    listed_once(&report, &sentence);
    assert!(
        !messages_of(&report, "reference")
            .iter()
            .any(|message| message.contains("no model source of storage::")),
        "{report:?}"
    );
    assert!(
        !messages_of(&report, "scope file")
            .iter()
            .any(|message| message.contains("no module file declares it")),
        "{report:?}"
    );
    let model = "crates/kestrike/src/storage/fill_model.rs";
    let lookup = |planted: String| {
        let asked = std::cell::RefCell::new(Vec::new());
        let planted = reader(vec![(STORAGE, text(planted))]);
        let read = |path: &str| {
            asked.borrow_mut().push(path.to_owned());
            planted(path)
        };
        let found = crate::orderings::sources::module_file(fill, &top(), &read)
            .map(|found| found.map(|(path, _)| path));
        (found, asked.take().contains(&model.to_owned()))
    };
    assert_eq!(
        lookup(open),
        (
            Err(crate::orderings::sources::Unread::NoRust {
                file: STORAGE.to_owned(),
                line,
                reason: refusal.reason().to_string(),
            }),
            false
        )
    );
    let closed = format!("{}\n// open\n", committed(STORAGE));
    assert_eq!(lookup(closed.clone()), (Ok(Some(model.to_owned())), true));
    accepted(vec![(STORAGE, text(closed))]);
    let dropped = source(STORAGE, "\nmod fill_model;\n", "\n");
    refused(
        vec![(STORAGE, text(dropped))],
        "reference",
        &format!("no model source of {fill} can be read"),
    );
}

#[test]
fn a_module_file_only_the_classification_reads_is_refused_once() {
    let (open, sentence, _) = open_storage();
    let mut plants = with_catalog(survived);
    plants.push((STORAGE, text(open)));
    let report = refused(plants, "scope file", &sentence);
    listed_once(&report, &sentence);
    let mut plants = with_catalog(survived);
    plants.push((STORAGE, text(format!("{}\n// open\n", committed(STORAGE)))));
    accepted(plants);
}

#[test]
fn a_module_file_only_the_lookup_reads_is_refused_once() {
    let index = "crates/kestrike/src/index/mod.rs";
    let probe = "crates/kestrike/src/index/probe_path.rs";
    let tests = ["index::probe_path::model::a", "index::probe_path::model::b"];
    let plants = |planted: &str| {
        let mut records = value(&committed(super::OBLIGATIONS));
        let Some(Value::Array(listed)) = object(&mut records).get_mut("records") else {
            panic!("the obligation records list records");
        };
        let held = listed
            .iter_mut()
            .map(object)
            .find_map(|record| match record.get_mut("tests") {
                Some(Value::Array(held))
                    if held.contains(&string(&format!(
                        "{FILL_MODEL}two_owners_on_one_key_and_a_servicer"
                    ))) =>
                {
                    Some(held)
                }
                _ => None,
            })
            .expect("a record lists the fill model's tests");
        held.extend(tests.map(string));
        let mut plants = with_catalog(|catalog| {
            let need = with(DEPARTED, &[("tests", list(&tests.map(string)))]);
            needing(catalog, "fill-observe", list(&[need]));
        });
        plants.push((super::OBLIGATIONS, text(json::dump(&records))));
        plants.push((
            index,
            text(format!("{}\nmod probe_path;\n", committed(index))),
        ));
        plants.push((probe, text(planted.to_owned())));
        plants
    };
    let open = "mod model;\n/* open\n";
    let refusal = crate::rust_tokens::read(open).expect_err("the comment stays open");
    let sentence = format!("{probe}:2: {}", refusal.reason());
    let (report, code) = checked(plants(open));
    assert_eq!(
        (
            code,
            messages_of(&report, "scope file"),
            messages_of(&report, "reference")
        ),
        (1, vec![sentence], vec![]),
        "{report:?}"
    );
    let (report, code) = checked(plants("mod model;\n// open\n"));
    assert_eq!(
        (code, messages_of(&report, "scope file")),
        (1, vec![]),
        "{report:?}"
    );
    assert_eq!(
        messages_of(&report, "reference"),
        tests.map(|test| format!("fill-observe: no model source of {test} can be read"))
    );
}

#[test]
fn each_test_of_an_entry_is_looked_up_behind_a_refused_module_file() {
    let index = "crates/kestrike/src/index/mod.rs";
    let first = "crates/kestrike/src/index/probe_path.rs";
    let second = "crates/kestrike/src/index/probe_other.rs";
    let tests = [
        "index::probe_path::model::a",
        "index::probe_other::model::a",
        "index::gone::a",
    ];
    let mut records = value(&committed(super::OBLIGATIONS));
    let Some(Value::Array(listed)) = object(&mut records).get_mut("records") else {
        panic!("the obligation records list records");
    };
    let held = listed
        .iter_mut()
        .map(object)
        .find_map(|record| match record.get_mut("tests") {
            Some(Value::Array(held))
                if held.contains(&string(&format!(
                    "{FILL_MODEL}two_owners_on_one_key_and_a_servicer"
                ))) =>
            {
                Some(held)
            }
            _ => None,
        })
        .expect("a record lists the fill model's tests");
    held.extend(tests.map(string));
    let mut plants = with_catalog(|catalog| {
        let need = with(DEPARTED, &[("tests", list(&tests.map(string)))]);
        needing(catalog, "fill-observe", list(&[need]));
    });
    plants.push((super::OBLIGATIONS, text(json::dump(&records))));
    plants.push((
        index,
        text(format!(
            "{}\nmod probe_path;\nmod probe_other;\n",
            committed(index)
        )),
    ));
    let open = "mod model;\n/* open\n";
    plants.push((first, text(open.to_owned())));
    plants.push((second, text(open.to_owned())));
    let refusal = crate::rust_tokens::read(open).expect_err("the comment stays open");
    let (report, code) = checked(plants);
    assert_eq!(
        (
            code,
            messages_of(&report, "scope file"),
            messages_of(&report, "reference")
        ),
        (
            1,
            vec![
                format!("{first}:2: {}", refusal.reason()),
                format!("{second}:2: {}", refusal.reason())
            ],
            vec![format!(
                "fill-observe: no model source of {} can be read",
                tests[2]
            )]
        ),
        "{report:?}"
    );
}

#[test]
fn a_refused_model_source_ends_the_failure_check_of_its_entry() {
    let fill = "storage::fill_model::two_owners_on_one_key_and_a_servicer";
    let scan =
        "index::scan_model::readers_return_no_copy_or_a_copy_of_one_stable_state_across_an_insert";
    let plants = |planted: String| {
        let mut plants = with_catalog(|catalog| {
            let need = with(DEPARTED, &[("tests", list(&[string(fill), string(scan)]))]);
            needing(catalog, "fill-observe", list(&[need]));
        });
        plants.push((STORAGE, text(planted)));
        plants
    };
    let lacking = "fill-observe: the failure 'a departed record whose owner had not ended' is no \
                   message literal of a model source of its tests";
    let open = format!("{}\n/* open\n", committed(STORAGE));
    let report = refused(plants(open), "scope file", STORAGE);
    assert_eq!(messages_of(&report, "reference"), Vec::<String>::new());
    let report = refused(plants(committed(STORAGE)), "reference", lacking);
    assert_eq!(messages_of(&report, "reference"), [lacking]);
}

#[test]
fn a_module_named_with_a_lone_surrogate_is_one_nothing_declares() {
    let colons = [u32::from(b':'); 2];
    let named = |modules: &[&[u32]]| {
        let mut codes = Vec::new();
        for module in modules {
            codes.extend_from_slice(module);
            codes.extend(colons);
        }
        codes.extend("case".chars().map(u32::from));
        Text::from_code_points(codes).expect("code points of a text")
    };
    let inline: Vec<u32> = "inline".chars().map(u32::from).collect();
    let surrogate = [0xd800];
    let read = reader(vec![(TREE, text("mod inline {}\n".to_owned()))]);
    let lookup = |test: &Text| {
        let name = super::lookup_name(test).expect("a name stands");
        crate::orderings::sources::module_file(&name, &top(), &read)
            .expect("no path leaves the checkout")
            .map(|(path, _)| path)
    };
    assert_eq!(
        lookup(&named(&[&inline, &surrogate])),
        Some(TREE.to_owned())
    );
    assert_eq!(lookup(&named(&[&surrogate, &inline])), None);
}

const LONE: &str = "a carriage return with no line feed behind it";

#[test]
fn a_rust_source_with_a_lone_carriage_return_is_refused_once_beside_its_crlf_control() {
    let declaration = "\nmod fill;\n";
    let at = committed_line(FILL, ANCHOR);
    let before = |planted: &str| source(FILL, ANCHOR, &format!("{planted}{ANCHOR}"));
    let rows: [(&str, &str, String, usize); 5] = [
        (
            "a line comment's tail that reads as a live attribute",
            FILL,
            before("// note\r#[cfg(test)]\n"),
            at,
        ),
        (
            "a commented fence that reads as a site",
            FILL,
            before("// note\rfence(Ordering::SeqCst);\n"),
            at,
        ),
        (
            "between two tokens outside a comment",
            FILL,
            before("fn stray()\r{}\n"),
            at,
        ),
        (
            "the file's last byte",
            FILL,
            format!("{}\r", committed(FILL)),
            committed(FILL).matches('\n').count() + 1,
        ),
        (
            "a module file below the root",
            STORAGE,
            source(STORAGE, declaration, &format!("\n// a\rb{declaration}")),
            committed_line(STORAGE, declaration) + 1,
        ),
    ];
    for (label, path, planted, line) in rows {
        let (report, code) = checked(vec![(path, text(planted.clone()))]);
        assert_eq!(code, 1, "{label}: {report:?}");
        let listed = if path == STORAGE {
            messages_of(&report, "scope file")
        } else {
            under_the_stop(&report, &format!("{path}:{line}: "))
        };
        let stopped = usize::from(path != STORAGE);
        assert_eq!(
            listed.len() + stopped,
            items(member(&report, "refusals")).len()
        );
        assert_eq!(listed[0], format!("{path}:{line}: {LONE}"), "{label}");
        let unlisted = " is listed and the kernel package includes no production file there";
        assert!(
            listed[1..].iter().all(|other| other.ends_with(unlisted)),
            "{label}: {listed:?}"
        );
        assert_eq!(listed.len() > 1, path == STORAGE, "{label}: {listed:?}");
        let fed = |end: &str| checked(vec![(path, text(planted.replace('\r', end)))]);
        assert_eq!(fed("\r\n"), fed("\n"), "{label}'s control");
    }
}

/// A binary root of the program's shape, planted on a root of this checkout, takes its module
/// file and that file's bare child from two files of the tools crate. While every file it reaches
/// stands outside `crates/kestrike/src`, the check's report is the committed one: exit 0, the
/// same excluded files, no stop, and the ordering in the grandchild is no site. With the
/// grandchild alone changed to load [`STEPS`], which `storage/mod.rs` declares under a test gate,
/// the stop names the root, no file is excluded and `files` lacks [`STEPS`]. A check that lifts
/// the stop by the root's text alone accepts the second catalog as it accepts the first.
#[test]
fn a_program_root_outside_the_crate_changes_no_report_until_a_file_it_reaches_loads_a_crate_source()
{
    let root = "crates/kestrike/src/bin/kestrike-soak.rs";
    let shim = "#[path = \"../../../kestrike-tools/src/orderings/mod.rs\"]\nmod program;\n\nfn main() -> std::process::ExitCode {\n    program::main()\n}\n";
    let module = "mod sources;\n\npub(crate) use sources::main;\n";
    let outside = "use std::sync::atomic::{AtomicU8, Ordering};\n\nstatic WORD: AtomicU8 = AtomicU8::new(0);\n\npub(crate) fn main() -> std::process::ExitCode {\n    std::process::ExitCode::from(WORD.load(Ordering::SeqCst))\n}\n";
    let returned = "#[path = \"../../../kestrike/src/storage/credit_steps.rs\"]\nmod live;\n";
    let planted = |grandchild: &str| {
        vec![
            (root, text(shim.to_owned())),
            (
                "crates/kestrike-tools/src/orderings/mod.rs",
                text(module.to_owned()),
            ),
            (
                "crates/kestrike-tools/src/orderings/sources.rs",
                text(grandchild.to_owned()),
            ),
        ]
    };
    let committed = checked(vec![]);
    assert_eq!(committed.1, 0, "{:?}", committed.0);
    assert!(
        items(member(&committed.0, "excluded")).contains(&string(STEPS)),
        "{:?}",
        committed.0
    );
    assert_eq!(checked(planted(outside)), committed);
    stopped_at(&checked(planted(returned)), &format!("{root}:1: "));
}

#[test]
fn a_crate_source_with_a_lone_carriage_return_is_refused_where_its_tokens_are_read() {
    let holder = "crates/kestrike/src/failover/reconcile_tests.rs";
    let expected = checked(vec![]);
    assert_eq!(expected.1, 0, "{:?}", expected.0);
    let lone = |path: &str| format!("{}// a\rb\n", committed(path));
    for path in [SLOT, holder] {
        let line = committed(path).matches('\n').count() + 1;
        let found = checked(vec![(path, text(lone(path)))]);
        stopped_at(&found, &format!("{path}:{line}: "));
    }
    let moved = source(
        STORAGE,
        "\nmod fill;\n",
        "\n#[path = \"fill_v2.rs\"]\nmod fill;\n",
    );
    let decoy = format!(
        "{}#[path = \"../storage/fill.rs\"]\nmod decoy;\n",
        lone(holder)
    );
    let naming = |end: &str| {
        checked(vec![
            (STORAGE, text(moved.clone())),
            (holder, text(decoy.replace('\r', end))),
        ])
    };
    let (report, code) = naming("\r");
    assert_eq!(code, 1, "{report:?}");
    let line = committed(holder).matches('\n').count() + 1;
    let listed = messages_of(&report, "scope file");
    let refusal = format!("{holder}:{line}: {LONE}");
    assert_eq!(
        listed.iter().filter(|found| **found == refusal).count(),
        1,
        "{listed:?}"
    );
    let elsewhere = format!("{FILL} is declared only by a path attribute outside its module files");
    assert!(!listed.iter().any(|found| found.starts_with(&elsewhere)));
    let fed = naming("\n");
    assert!(
        messages_of(&fed.0, "scope file")
            .iter()
            .any(|found| found.starts_with(&elsewhere)),
        "{:?}",
        fed.0
    );
    assert_eq!(naming("\r\n"), fed);
    let junk = "crates/kestrike/src/storage/junk.rs";
    let no_rust = "fn planted() {\u{a0}}\n";
    let attribute = "#[path = \"junk.rs\"]\nmod junk;\n";
    let lending = |end: &str| {
        let lender = format!("{}{attribute}", lone(holder)).replace('\r', end);
        checked(vec![(holder, text(lender)), (junk, text(String::new()))])
    };
    let (report, code) = lending("\r");
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        under_the_stop(&report, &format!("{holder}:{line}: ")),
        [refusal]
    );
    assert_eq!(lending("\n"), expected);
    assert_eq!(lending("\r\n"), expected);
    let searching = |end: &str| {
        let module = format!("\n// a\rb\n{attribute}mod fill;\n").replace('\r', end);
        let (report, _) = checked(vec![
            (STORAGE, text(source(STORAGE, "\nmod fill;\n", &module))),
            (junk, text(no_rust.to_owned())),
        ]);
        messages_of(&report, "scope file")
            .iter()
            .filter(|found| found.starts_with(junk))
            .count()
    };
    assert_eq!(
        [searching("\r"), searching("\n"), searching("\r\n")],
        [0, 1, 1]
    );
}

#[test]
fn a_path_holder_lends_the_name_its_bytes_hold_where_its_path_holds_a_lone_carriage_return() {
    let holder = "crates/kestrike/src/failover/reconcile_tests.rs";
    let expected = checked(vec![]);
    assert_eq!(expected.1, 0, "{:?}", expected.0);
    let file = |end: &str| format!("crates/kestrike/src/storage/ju{end}nk.rs");
    let lending = |end: &str, standing: &str| {
        let lender = format!(
            "{}#[path = \"ju{end}nk.rs\"]\nmod junk;\n",
            committed(holder)
        );
        let standing = file(standing);
        let read = reader(vec![
            (holder, text(lender)),
            (&standing, text(String::new())),
        ]);
        let asked = RefCell::new(BTreeSet::new());
        let recording = |path: &str| {
            asked.borrow_mut().insert(path.to_owned());
            read(path)
        };
        let found = linkless(check(
            &recording,
            &top(),
            &top(),
            EXTERNAL,
            &package_sources,
        ));
        (found, asked.into_inner())
    };
    let (found, asked) = lending("\r", "\n");
    let line = committed(holder).matches('\n').count() + 1;
    let place = format!("{holder}:{line}: ");
    stopped_at(&found, &place);
    assert!(!asked.contains(&file("\n")), "{asked:?}");
    let ((report, code), _) = lending("\r", "\r");
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        under_the_stop(&report, &place),
        [format!("{holder}:{line}: {LONE}")]
    );
    for end in ["\r\n", "\n"] {
        let (found, asked) = lending(end, "\n");
        assert_eq!(found, expected, "{end:?}");
        assert!(asked.contains(&file("\n")), "{end:?}: {asked:?}");
    }
}

#[test]
fn a_file_with_crlf_line_ends_and_a_record_with_any_line_ends_read_as_the_committed_tree() {
    let expected = checked(vec![]);
    assert_eq!(expected.1, 0, "{:?}", expected.0);
    for path in [FILL, STORAGE, TREE, LIB, SLOT] {
        let fed = committed(path).replace('\n', "\r\n");
        assert_eq!(checked(vec![(path, text(fed))]), expected, "{path}");
    }
    for end in ["\r\n", "\r"] {
        let fed = committed(CATALOG).replace('\n', end);
        assert_eq!(checked(vec![(CATALOG, text(fed))]), expected, "{end:?}");
    }
    let split = |end: &str| {
        let attribute = format!("\n#[path = \"fill{end}.rs\"]\nmod fill;\n");
        checked(vec![(
            STORAGE,
            text(source(STORAGE, "\nmod fill;\n", &attribute)),
        )])
    };
    let fed = split("\n");
    let listed = messages_of(&fed.0, "scope file");
    assert!(
        listed.iter().any(|found| found.contains("fill\\n.rs")),
        "{listed:?}"
    );
    assert_eq!(split("\r\n"), fed);
    let broken = |end: &str| checked(vec![(CATALOG, text(format!("{{{end}{end}]")))]);
    let (report, code) = broken("\n");
    assert_eq!(code, 2, "{report:?}");
    assert!(
        matches!(member(&report, "error"), Value::String(error) if error.to_string().ends_with(" at byte 3")),
        "{report:?}"
    );
    for end in ["\r\n", "\r"] {
        assert_eq!(broken(end), (report.clone(), code), "{end:?}");
    }
}

/// `refusal_pairs` returns `(name, message)` pairs in the order listed in `report["refusals"]`. Each
/// refusal object must contain exactly two string members, `refusal` and then `message`.
fn refusal_pairs(report: &Value) -> Vec<(Text, Text)> {
    items(member(report, "refusals"))
        .iter()
        .map(|entry| {
            let Value::Object(entry) = entry else {
                panic!("a refusal is an object: {entry:?}");
            };
            let fields: Vec<(String, &Text)> = entry
                .iter()
                .map(|(key, field)| match field {
                    Value::String(field) => (key.to_string(), field),
                    field => panic!("{key} is a string: {field:?}"),
                })
                .collect();
            let [(name_key, name), (message_key, message)] = &fields[..] else {
                panic!("a refusal holds two members: {fields:?}");
            };
            assert_eq!(
                (name_key.as_str(), message_key.as_str()),
                ("refusal", "message")
            );
            ((*name).clone(), (*message).clone())
        })
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(Text, Text)> {
    expected
        .iter()
        .map(|(name, message)| (Text::from(*name), Text::from(*message)))
        .collect()
}

fn committed_line(path: &str, marker: &str) -> usize {
    let text = committed(path);
    assert_eq!(text.matches(marker).count(), 1, "{marker:?} in {path}");
    let before = text.split(marker).next().expect("the marker stands");
    before.matches('\n').count() + 1
}

const ROW: &str = "crates/kestrike/src/storage/row.rs";
const DETACH: &str = "self.observers.fetch_sub(1, Ordering::Release)";

/// `detach_plants` parses `call` as JSON and stores the result in the `row-detach` binding's production
/// `call` field. A supplied `scope` overrides the binding's scope. The function prefixes both `find`
/// and `replace` with `lead`, placing `lead` immediately after each JSON string's opening quote.
/// If `comment` is `Some`, the function inserts `/* {comment} */` immediately before `DETACH` in `ROW`.
fn detach_plants(
    call: &str,
    scope: Option<&str>,
    lead: &str,
    comment: Option<&str>,
) -> Plants<'static> {
    let declared = detach_production(|entry| match entry.get_mut("production") {
        Some(Value::Object(production)) => {
            production.insert("call", value(call));
            if let Some(scope) = scope {
                production.insert("scope", value(scope));
            }
        }
        _ => panic!("the binding has a production entry"),
    });
    let mut plants = with_catalog(|catalog| {
        for key in ["find", "replace"] {
            let held = field(catalog, "row-detach", key);
            row(catalog, "row-detach").insert(key, value(&format!("\"{lead}{held}\"")));
        }
    });
    plants.push((super::GENMC, text(declared)));
    if let Some(comment) = comment {
        let planted = source(ROW, DETACH, &format!("/* {comment} */ {DETACH}"));
        plants.push((ROW, text(planted)));
    }
    plants
}

/// `detach_led` plants the call under the committed scope and source, with `lead` before the row's
/// `find` and `replace`.
fn detach_led(call: &str, lead: &str) -> Plants<'static> {
    detach_plants(call, None, lead, None)
}

/// `detach_commented` plants the call under the scope `[]`, with `stand` in a block comment before the
/// row's site and the row's `find` and `replace` starting at `stand` inside that comment.
fn detach_commented(call: &str, stand: &str) -> Plants<'static> {
    detach_plants(call, Some("[]"), &format!("{stand} */ "), Some(stand))
}

/// A binding call of one lone surrogate stands in a find only as that surrogate. A find that holds
/// U+F0000 and U+100000, in either order or one alone, lacks the call `\ud800`, and a find that holds
/// U+F0000, U+F0001, U+100000 and U+100001 lacks the call `\ud800\ud801`: the check exits 1 with that
/// one `reference` refusal and credits nothing. When the file lacks the find and the find lacks the
/// call, the check reports the `find`, the `reference` and the `unrowed site` refusals in that order.
/// A call of U+F0000 itself stands in a find that holds U+F0000, so the check accepts the call.
/// A find that holds another lone surrogate lacks the call, and the committed find lacks a call that
/// starts with the lone surrogate U+D873 in place of its first letter `s`, U+0073.
/// A find that holds the call's surrogates behind U+F0000 holds the call, where a match of the
/// plane 15 forms alone starts one code point earlier: the check lists the `find` and the
/// `unrowed site` refusals and no `reference` refusal.
#[test]
fn a_call_of_a_lone_surrogate_stands_in_no_private_use_text_of_its_find() {
    let lacks = |call: &str| {
        format!("row-detach: binding 'join-detach-release' binds '{call}', which its find lacks")
    };
    let lone = r#""\ud800""#;
    let lacking = lacks(r"\ud800");
    let reference = [("reference", lacking.as_str())];
    refused_exactly(detach_led(lone, ""), &reference, "the committed find");
    for stand in [
        "\u{f0000}\u{100000}",
        "\u{100000}\u{f0000}",
        "\u{f0000}",
        "\u{100000}",
    ] {
        refused_exactly(detach_commented(lone, stand), &reference, stand);
    }
    let absent = format!("row-detach: its find occurs 0 times in {ROW}");
    let unrowed = format!(
        "{ROW}:{}: Ordering::Release lies in no row's find",
        committed_line(ROW, DETACH)
    );
    let unmatched = [
        ("find", absent.as_str()),
        ("reference", lacking.as_str()),
        ("unrowed site", unrowed.as_str()),
    ];
    for (lead, label) in [
        ("\u{f0000}\u{100000} ", "a find the file lacks"),
        (r"\ud801 ", "a find behind another lone surrogate"),
    ] {
        refused_exactly(detach_led(lone, lead), &unmatched, label);
    }
    let held = [
        ("find", absent.as_str()),
        ("unrowed site", unrowed.as_str()),
    ];
    for (call, lead, label) in [
        (lone, "\u{f0000}\\ud800 ", "the surrogate behind U+F0000"),
        (
            r#""\ud800\ud800""#,
            "\u{f0000}\\ud800\\ud800 ",
            "two surrogates behind U+F0000",
        ),
    ] {
        refused_exactly(detach_led(call, lead), &held, label);
    }
    let spelled = r"\ud873elf.observers.fetch_sub";
    refused_exactly(
        detach_led(&format!("\"{spelled}\""), ""),
        &[("reference", lacks(spelled).as_str())],
        "a lone surrogate whose low bits are the code of the find's first letter",
    );
    let two = "\u{f0000}\u{f0001}\u{100000}\u{100001}";
    refused_exactly(
        detach_commented(r#""\ud800\ud801""#, two),
        &[("reference", lacks(r"\ud800\ud801").as_str())],
        "two lone surrogates",
    );
    let real = "\u{f0000}";
    accepted(detach_commented(&format!("\"{real}\""), real));
}

/// The lookup enters the inline module `authority_model` and seeks the next segment among its items.
/// The lookup exhausts the module's items and falls back to the enclosing file, where the planted
/// panic message stands. This holds for a segment with a lone surrogate, which the lookup seeks as
/// `?`, for two such segments, and where the module declares `mod café {}`. The lookup uses only the
/// module segments of the test path. The checker rejects a failure message absent from that file. A
/// lone surrogate in the crate's first segment, in a file module's segment, or in place of the inline
/// module's name causes a lookup failure, as does a segment `ü` below the module that declares
/// `mod café {}`. The checker reports that single refusal, awards zero credit, and exits with
/// status 1. The lookup treats a single `:` as part of its segment: the checker accepts a test name
/// that ends in one and rejects a file module's segment that holds one, with or without a letter
/// behind the colon. A module name outside ASCII stops every exclusion. Each report over the source
/// that declares `mod café {}` holds the stop's line and the refusal that `files` lacks [`STEPS`]
/// alongside the lookup's result. The checker returns status 1.
#[test]
fn a_lone_surrogate_below_an_inline_module_stays_out_of_the_lookup() {
    const READINESS: &str = "crates/kestrike/src/storage/readiness.rs";
    let open = "mod authority_model {\n";
    let panic = "    fn planted() { panic!(\"planted unique diagnostic\"); }\n";
    let model = source(READINESS, open, &format!("{open}{panic}"));
    let declaring = source(
        READINESS,
        open,
        &format!("{open}    mod caf\u{e9} {{}}\n{panic}"),
    );
    let planted = |model: &str, test: &str, failure: &str| {
        let name = value(&format!("\"{test}\""));
        let mut records = value(&committed(super::OBLIGATIONS));
        let listed = match object(&mut records).get_mut("records") {
            Some(Value::Array(listed)) => listed,
            _ => panic!("the obligation records list records"),
        };
        let record = listed
            .iter_mut()
            .map(object)
            .find(|record| record.get("module") == Some(&string("authority_model")))
            .expect("a record names the module");
        match record.get_mut("tests") {
            Some(Value::Array(tests)) => tests.push(name.clone()),
            _ => panic!("the record lists tests"),
        }
        let mut need = Object::new();
        need.insert("lane", string("loom"));
        need.insert("tests", list(&[name]));
        need.insert("failure", string(failure));
        let mut plants = with_catalog(|catalog| {
            needing(catalog, "word-install", list(&[Value::Object(need)]));
        });
        plants.push((super::OBLIGATIONS, text(json::dump(&records))));
        plants.push((READINESS, text(model.to_owned())));
        plants
    };
    let below = r"storage::readiness::authority_model::\ud800::probe";
    for test in [
        "storage::readiness::authority_model::inner::probe",
        below,
        r"storage::readiness::authority_model::\ud800::\udfff::probe",
        r"storage::readiness::authority_model::\ud800",
        "storage::readiness::authority_model::probe:",
    ] {
        accepted(planted(&model, test, "planted unique diagnostic"));
    }
    let (report, code) = checked(planted(&declaring, below, "planted unique diagnostic"));
    let place = format!(
        "{READINESS}:{}: a module whose name holds",
        committed_line(READINESS, open) + 1
    );
    assert_eq!(under_the_stop(&report, &place), Vec::<String>::new());
    assert_eq!(
        (code, items(member(&report, "refusals")).len()),
        (1, 1),
        "{report:?}"
    );
    refused_exactly(
        planted(&model, below, "absent text"),
        &[(
            "reference",
            "word-install: the failure 'absent text' is no message literal of a model source of \
             its tests",
        )],
        "a failure the source lacks",
    );
    for (model, test) in [
        (&model, r"\ud800::readiness::authority_model::probe"),
        (&model, r"storage::\ud800::authority_model::probe"),
        (&model, r"storage::readiness::\ud800::probe"),
        (&model, "storage:Xreadiness::authority_model::probe"),
        (&model, "storage:readiness::authority_model::probe"),
        (
            &declaring,
            "storage::readiness::authority_model::\u{fc}::probe",
        ),
    ] {
        let (report, code) = checked(planted(model, test, "planted unique diagnostic"));
        assert_eq!(
            (code, member(&report, "credited")),
            (1, &Value::Bool(false)),
            "{test}"
        );
        let sentence = format!("\"word-install: no model source of {test} can be read\"");
        let stopped = std::ptr::eq(model, &declaring);
        if stopped {
            assert_eq!(under_the_stop(&report, &place), Vec::<String>::new());
        }
        assert_eq!(
            (
                items(member(&report, "refusals")).len(),
                refusals_of(&report, "reference")
            ),
            (1 + usize::from(stopped), vec![&value(&sentence)]),
            "{test}"
        );
    }
}

/// The checker judges a site at its byte offset in the normalized production text. The checker accepts
/// a site in the enclosing body after a nested item. The `find` text contains a one-, two-, or
/// four-byte letter before `x.load`, and a string literal earlier in the body has the find's
/// normalized form. The checker rejects a site inside the nested item as nested for all three letter
/// widths. Four letters ahead of the nested item add four code points and twelve bytes, so subsequent
/// byte offsets exceed code-point offsets by eight. The checker accepts the site immediately after `q`
/// and rejects the site at the start of `q`'s body.
#[test]
fn a_site_behind_a_wider_letter_is_judged_at_its_own_place() {
    let nested = [(
        "enclosing item",
        "planted: its site lies in an item nested in fn extra",
    )];
    let load = |find: &str| {
        planted_row(&[
            ("op", string("load")),
            ("find", string(find)),
            ("replace", string(&find.replace("SeqCst", "Acquire"))),
        ])
    };
    let function = |body: &str| format!("fn extra(x: &AtomicU64) {{\n{body}}}");
    for letter in ["e", "\u{e9}", "\u{20000}"] {
        let find = format!("\", {letter}, x.load(Ordering::SeqCst), \"");
        let call = format!("f(\"a\", {letter}, x.load(Ordering::SeqCst), \"b\")");
        for statements in [";", "; ;"] {
            let body = format!("    let a = \"\";\n    fn q() {{ {statements} }}\n    {call}\n");
            accepted(with_extra(&function(&body), vec![load(&find)]));
        }
        let body = format!("    fn q(x: &AtomicU64) {{ {call} }}\n");
        refused_exactly(
            with_extra(&function(&body), vec![load(&find)]),
            &nested,
            letter,
        );
    }
    let find = "x.load(Ordering::SeqCst)";
    let wide = "    let \u{4e2d}\u{4e2d}\u{4e2d}\u{4e2d} = 0;\n";
    let behind = format!("{wide}    fn q() {{ ; }}\n    {find}\n");
    accepted(with_extra(&function(&behind), vec![load(find)]));
    let inside = format!("{wide}    fn q(x: &AtomicU64) {{ {find} }}\n");
    refused_exactly(
        with_extra(&function(&inside), vec![load(find)]),
        &nested,
        "four wide letters",
    );
}

/// The functions `extra` and `other` have one normalized body text. The checker accepts each row under
/// the scope that names its own function, also where `other` stands in `impl Planted` behind an
/// `impl Decoy` that holds another `fn other`, and where each load stands in a nested `fn q`. The
/// checker rejects a row whose scope names one function while its site stands in the other, in either
/// direction and under a scope of one header or of two: exit 1, zero credit, and the single refusal
/// that the named scope's body lacks the find. A function whose signature holds a braced block with
/// the body's text has that block as its body under the header `fn extra`, and its real body under a
/// header that runs through the signature.
#[test]
fn a_site_in_another_item_with_the_same_body_text_is_refused() {
    let (first, second) = ("x.load(Ordering::SeqCst)", "x.load( Ordering::SeqCst)");
    let rows = |scopes: [&str; 2]| {
        [("first", first), ("second", second)]
            .iter()
            .zip(scopes)
            .map(|((name, find), scope)| {
                planted_row(&[
                    ("id", string(&format!("planted-{name}"))),
                    ("op", string("load")),
                    ("scope", value(scope)),
                    ("find", string(find)),
                    ("replace", string(&find.replace("SeqCst", "Acquire"))),
                ])
            })
            .collect::<Vec<Value>>()
    };
    let item =
        |name: &str, body: &str| format!("fn {name}(x: &AtomicU64) -> u64 {{\n    {body}\n}}");
    let plain = format!("{}\n\n{}", item("extra", first), item("other", second));
    let wrapped = format!(
        "{}\n\nimpl Decoy {{\n    fn other(&self) {{}}\n}}\n\nimpl Planted {{\n{}\n}}",
        item("extra", first),
        item("other", second)
    );
    let inner = |find: &str| format!("fn q(x: &AtomicU64) -> u64 {{ {find} }}\n    q(x)");
    let nested = format!(
        "{}\n\n{}",
        item("extra", &inner(first)),
        item("other", &inner(second))
    );
    let signed = format!("fn extra(x: &AtomicU64) -> Ret<{{ {first} }}> {{\n    {second}\n}}");
    let extra = r#"["fn extra"]"#;
    let other = r#"["fn other"]"#;
    let method = r#"["impl Planted", "fn other"]"#;
    let extra_q = r#"["fn extra", "fn q"]"#;
    let through = r#"["fn extra(x: &AtomicU64) -> Ret<{ x.load(Ordering::SeqCst) }>"]"#;
    let report = accepted(with_extra(&plain, rows([extra, other])));
    assert_eq!(*member(&report, "sites"), value("31"));
    accepted(with_extra(&wrapped, rows([extra, method])));
    accepted(with_extra(
        &nested,
        rows([extra_q, r#"["fn other", "fn q"]"#]),
    ));
    accepted(with_extra(&signed, rows([extra, through])));
    for (function, scopes, row, header) in [
        (&plain, [extra, extra], "planted-second", "fn extra"),
        (&plain, [other, other], "planted-first", "fn other"),
        (&wrapped, [extra, extra], "planted-second", "fn extra"),
        (
            &wrapped,
            [method, method],
            "planted-first",
            "impl Planted > fn other",
        ),
        (&nested, [extra_q, extra], "planted-second", "fn extra"),
        (
            &nested,
            [extra_q, extra_q],
            "planted-second",
            "fn extra > fn q",
        ),
        (&signed, [extra, extra], "planted-second", "fn extra"),
    ] {
        let lacking = format!("{row}: {header} resolves to 1 bodies, or its body lacks the find");
        let report = sentence(
            with_extra(function, rows(scopes)),
            "enclosing item",
            &lacking,
        );
        assert_eq!(
            refusal_pairs(&report),
            pairs(&[("enclosing item", lacking.as_str())]),
            "{row}: {header}"
        );
    }
}

/// The span of a scoped body ends just past its closing brace. A fence directly behind the body of
/// `fn inner`, whose text holds the same call, lies outside that span: the checker rejects its row
/// under the scope `fn inner` and accepts it under `fn extra`, and accepts the row of the fence
/// inside `fn inner`.
#[test]
fn a_site_directly_behind_its_scoped_body_is_refused() {
    let inside = "std::sync::atomic::fence( Ordering::SeqCst);";
    let behind = "std::sync::atomic::fence(Ordering::SeqCst);";
    let function =
        format!("fn extra() {{\n    fn inner() {{\n        {inside}\n    }}\n    {behind}\n}}");
    let rows = |scope: &str| {
        [
            ("inside", inside, r#"["fn inner"]"#),
            ("behind", behind, scope),
        ]
        .map(|(name, find, scope)| {
            planted_row(&[
                ("id", string(&format!("planted-{name}"))),
                ("scope", value(scope)),
                ("find", string(find)),
                ("replace", string("")),
            ])
        })
        .to_vec()
    };
    accepted(with_extra(&function, rows(r#"["fn extra"]"#)));
    let lacking = "planted-behind: fn inner resolves to 1 bodies, or its body lacks the find";
    let report = sentence(
        with_extra(&function, rows(r#"["fn inner"]"#)),
        "enclosing item",
        lacking,
    );
    assert_eq!(
        refusal_pairs(&report),
        pairs(&[("enclosing item", lacking)])
    );
}

/// The checker reports the final `Ordering::Acquire` as an `unrowed site` even though the row's `find`
/// includes it: the planted constant has no use, so the row draws the `step` refusal of an unread op.
#[test]
fn a_find_holds_a_site_that_ends_at_the_last_byte_of_its_file() {
    let find = "const PLANTED: Ordering = Ordering::Acquire";
    let held = committed(FILL);
    let line = held.matches('\n').count() + 1;
    let mut plants = with_catalog(|catalog| {
        rows(catalog).push(planted_row(&[
            ("op", string("load")),
            ("find", string(find)),
            ("replace", string(&find.replace("Acquire", "Relaxed"))),
        ]));
    });
    assert!(held.ends_with('\n'));
    plants.push((FILL, text(format!("{held}{find}"))));
    let unrowed = format!("{FILL}:{line}: Ordering::Acquire lies in no row's find");
    refused_exactly(
        plants,
        &[
            ("step", "planted: the matcher reads no op for its site"),
            ("unrowed site", unrowed.as_str()),
        ],
        "a site at the last byte",
    );
}

/// `Matched::new` writes one space for a blanked code point of three bytes and keeps a two-byte code
/// point, so each offset behind them maps to its byte offset in the matched text, the end offset
/// included.
#[test]
fn the_matched_text_holds_one_space_for_a_blanked_code_point() {
    let source = "\u{e9}\u{4e2d}b";
    let matched = super::Matched::new(source, "\u{e9}   b");
    assert_eq!(matched.text, "\u{e9} b");
    assert_eq!(matched.spaces, [2]);
    assert_eq!(matched.offsets.len(), source.len() + 1);
    let at = |offset: usize| matched.offsets[offset];
    assert_eq!((at(0), at(2), at(5), at(6)), (0, 2, 3, 4));
}

/// A loom failure must stand in exactly one message literal of each model source of its entry. With
/// the failure planted once in the scan model, an entry of a fill test and a scan test is accepted in
/// either order. With a second literal that holds the failure planted there, the checker rejects the
/// entry as ambiguous in either order: exit 1, zero credit, that single refusal.
#[test]
fn a_loom_failure_two_literals_of_one_of_two_model_sources_hold_is_refused() {
    const SCAN_MODEL: &str = "crates/kestrike/src/index/scan_model.rs";
    let failure = "a departed record whose owner had not ended";
    let scan = "index::scan_model::readers_never_copy_a_pending_pair_across_its_cancel";
    let run = format!("{FILL_MODEL}two_owners_on_one_key_and_a_servicer_observing_the_run");
    let planted = |literals: &[&str], tests: [&str; 2]| {
        let probe: String = literals
            .iter()
            .map(|literal| format!("    panic!(\"{literal}\");\n"))
            .collect();
        let model = format!(
            "{}\nfn planted_probe() {{\n{probe}}}\n",
            committed(SCAN_MODEL)
        );
        let mut entry = Object::new();
        entry.insert("lane", string("loom"));
        entry.insert("tests", names(&tests));
        entry.insert("failure", string(failure));
        let mut plants = with_catalog(|catalog| {
            needing(catalog, "fill-run-fence", list(&[Value::Object(entry)]));
        });
        plants.push((SCAN_MODEL, text(model)));
        plants
    };
    let again = format!("again: {failure}");
    let ambiguous = format!(
        "fill-run-fence: the failure '{failure}' lies in more than one message literal of a model \
         source of its tests, so a panic holding it names no one assertion"
    );
    for tests in [[run.as_str(), scan], [scan, run.as_str()]] {
        accepted(planted(&[failure], tests));
        refused_exactly(
            planted(&[failure, again.as_str()], tests),
            &[("reference", ambiguous.as_str())],
            tests[0],
        );
    }
}

/// The refusals of eight checks over a store planted in the fill file with `c` beside a place the check
/// reads as a word edge. Rows one and two give the row's scope `fn extra` a second header of that
/// spelling, with `c` directly behind it and with `c` directly ahead of it in a macro's tokens. Rows
/// three and four plant the store under `impl Tr<c> for Extra` and name that scope without the spaces
/// beside `c` and with them. Rows five and six pass `v<c> as u64` to the store and bind a call that
/// spells the argument without the space behind `c` and with it. Row seven plants `fn extra<c>` alone
/// under the scope `fn extra`. Row eight names the scope of rows three and four up to `c`, `impl Tr<c>`.
fn word_edge_refusals(c: char) -> [Vec<(String, String)>; 8] {
    let store = "state.store(1, Ordering::Release);";
    let function = format!("fn extra(state: &AtomicU64) {{\n    {store}\n}}");
    let implemented = format!(
        "impl Tr{c} for Extra {{\n    fn run(state: &AtomicU64) {{\n        {store}\n    }}\n}}"
    );
    let stored = |find: &str, fields: &[(&str, Value)]| {
        let mut held = vec![
            ("op", string("store")),
            ("find", string(find)),
            ("replace", string(&find.replace("Release", "Relaxed"))),
        ];
        held.extend(fields.iter().cloned());
        planted_row(&held)
    };
    let scoped = |headers: &[&str]| stored(store, &[("scope", names(headers))]);
    let bound = |call: String| {
        let find = format!("state.store(v{c} as u64, Ordering::Release);");
        let function = format!("fn extra(state: &AtomicU64, v{c}: u8) {{\n    {find}\n}}");
        let mut planted = stored(&find, &[("binding", string("planted-binding"))]);
        object(&mut planted).remove("scope");
        let mut plants = with_extra(&function, vec![planted]);
        plants.extend(declaration_with(|declared| {
            let binding = value(&format!(
                r#"{{"id": "planted-binding", "kind": "store", "operands": ["v{c} as u64"],
                    "orderings": ["Release"],
                    "production": {{"file": "{FILL}", "scope": ["fn extra"], "call": "{call}"}}}}"#
            ));
            match declared.get_mut("bindings") {
                Some(Value::Array(bindings)) => bindings.push(binding),
                _ => panic!("the declaration lists bindings"),
            }
        }));
        plants
    };
    [
        with_extra(
            &format!("fn extra{c}(state: &AtomicU64) {{}}\n\n{function}"),
            vec![scoped(&["fn extra"])],
        ),
        with_extra(
            &format!("probe! {{ a{c}fn extra() {{}} }}\n\n{function}"),
            vec![scoped(&["fn extra"])],
        ),
        with_extra(
            &implemented,
            vec![scoped(&[&format!("impl Tr{c}for Extra"), "fn run"])],
        ),
        with_extra(
            &implemented,
            vec![scoped(&[&format!("impl Tr{c} for Extra"), "fn run"])],
        ),
        bound(format!("state.store(v{c}as u64")),
        bound(format!("state.store(v{c} as u64")),
        with_extra(
            &format!("fn extra{c}(state: &AtomicU64) {{\n    {store}\n}}"),
            vec![scoped(&["fn extra"])],
        ),
        with_extra(
            &implemented,
            vec![scoped(&[&format!("impl Tr{c}"), "fn run"])],
        ),
    ]
    .map(|plants| {
        let (report, code) = checked(plants);
        let refusals: Vec<(String, String)> = items(member(&report, "refusals"))
            .iter()
            .map(
                |entry| match (get(entry, "refusal"), get(entry, "message")) {
                    (Value::String(refusal), Value::String(message)) => {
                        (refusal.to_string(), message.to_string())
                    }
                    _ => panic!("a refusal names its class and its message: {entry:?}"),
                },
            )
            .collect();
        assert_eq!(code, u8::from(!refusals.is_empty()), "{report:?}");
        refusals
    })
}

/// A code point that Unicode assigned after 13.0 is no word character where the check normalizes a
/// production file, a scope header, a find or a binding's call, or looks for a header: a second
/// header with one directly behind it or ahead of it gives the scope two bodies, and the spaces beside
/// one close, so a scope or a call spelled without them is held. A word character of Unicode 13.0 in
/// the same place hides the second header and keeps its spaces. A whole header and a call spelled as
/// the source spells them are held with either. A header with one directly behind it is a header, so
/// `fn extra<c>` alone gives the scope `fn extra` its one body; and a scope named up to one, with a
/// space and a word behind it in the source, is a header no longer, since that space closes. With a
/// word character of Unicode 13.0 the first has no body and the second has its one. U+11F50 is a
/// later decimal digit and U+1E4D0 a later letter; U+0663 is a digit and U+16F4 a letter of Unicode
/// 13.0.
#[test]
fn a_code_point_assigned_after_unicode_13_is_no_word_character_of_a_scope_or_a_binding_s_call() {
    let two = (
        "enclosing item".to_owned(),
        "planted: fn extra resolves to 2 bodies, or its body lacks the find".to_owned(),
    );
    for later in ['\u{11f50}', '\u{1e4d0}'] {
        assert_eq!(
            word_edge_refusals(later),
            [
                vec![two.clone()],
                vec![two.clone()],
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![(
                    "enclosing item".to_owned(),
                    format!(
                        "planted: impl Tr{later} > fn run resolves to 0 bodies, or its body lacks the \
                         find"
                    ),
                )],
            ],
            "U+{:X}",
            u32::from(later)
        );
    }
    for earlier in ['\u{663}', '\u{16f4}'] {
        assert_eq!(
            word_edge_refusals(earlier),
            [
                Vec::new(),
                Vec::new(),
                vec![(
                    "enclosing item".to_owned(),
                    format!(
                        "planted: impl Tr{earlier}for Extra > fn run resolves to 0 bodies, or its body \
                         lacks the find"
                    ),
                )],
                Vec::new(),
                vec![(
                    "reference".to_owned(),
                    format!(
                        "planted: binding 'planted-binding' binds 'state.store(v{earlier}as u64', which \
                         its find lacks"
                    ),
                )],
                Vec::new(),
                vec![(
                    "enclosing item".to_owned(),
                    "planted: fn extra resolves to 0 bodies, or its body lacks the find".to_owned(),
                )],
                Vec::new(),
            ],
            "U+{:X}",
            u32::from(earlier)
        );
    }
}

/// A row whose site lies in a nested `fn` is refused as nested where the outer body holds a statement
/// that differs from its find by the space behind `c` alone, whether or not the normalization closes
/// that space: the check judges the row at its site's place. U+11F50 and U+1E4D0 are no word
/// characters, so the two statements normalize to one text; U+0663 and U+16F4 are, so they normalize
/// to two.
#[test]
fn a_site_nested_beside_a_statement_that_differs_by_a_space_is_refused_with_either_class_of_code_point()
 {
    for c in ['\u{11f50}', '\u{1e4d0}', '\u{663}', '\u{16f4}'] {
        let outer = format!("state.store(v{c} as u64, Ordering::Release);");
        let inner = format!("state.store(v{c}as u64, Ordering::Release);");
        assert_eq!(
            crate::genmc::normalized(&outer) == crate::genmc::normalized(&inner),
            matches!(c, '\u{11f50}' | '\u{1e4d0}'),
            "U+{:X}",
            u32::from(c)
        );
        let function = format!(
            "fn extra(state: &AtomicU64) {{\n    {outer}\n    fn inner(state: &AtomicU64) {{\n        \
             {inner}\n    }}\n}}"
        );
        let rows = [("outer", &outer), ("inner", &inner)]
            .map(|(name, find)| {
                planted_row(&[
                    ("id", string(&format!("planted-{name}"))),
                    ("op", string("store")),
                    ("find", string(find)),
                    ("replace", string(&find.replace("Release", "Relaxed"))),
                ])
            })
            .to_vec();
        let (report, code) = checked(with_extra(&function, rows));
        assert_eq!(code, 1, "U+{:X}: {report:?}", u32::from(c));
        assert_eq!(
            messages_of(&report, "enclosing item"),
            ["planted-inner: its site lies in an item nested in fn extra"],
            "U+{:X}",
            u32::from(c)
        );
        assert_eq!(items(member(&report, "refusals")).len(), 1, "{report:?}");
    }
}

/// A nested `fn` or `impl` is read as an item where the normalization joins its keyword to a code
/// point that Unicode assigned after 13.0, and a keyword is read wherever no word character of
/// Unicode 13.0 stands beside it. A row whose site lies in `fn <c>inner` or in `impl <c>Spare` is
/// refused as nested for U+1E4D0 as for U+16F4, a letter of Unicode 7.0; a digit starts no name, so
/// with U+11F50 or U+0663 the file does not lex and is refused as a scope file. Behind `a<c>` and a
/// space, the `fn` of a macro's tokens is an item for all four. Directly behind `a<c>`, and directly
/// ahead of `<c>flag` in the name of a condition, `fn` and `impl` are read as keywords for the two
/// later code points, whose rows are refused as nested, and as parts of one name for the two earlier
/// ones, whose rows are accepted. A source that the token reader refuses stops every exclusion: the
/// reports for U+11F50 and U+0663 in a name hold the stop's line for the planted file, and the
/// refusal that `files` lacks [`STEPS`] before the `scope file` refusal of that file.
#[test]
fn a_nested_item_beside_a_code_point_assigned_after_unicode_13_is_still_an_item() {
    let store = "state.store(1, Ordering::Release);";
    let reported = |function: String| {
        let row = planted_row(&[
            ("op", string("store")),
            ("find", string(store)),
            ("replace", string(&store.replace("Release", "Relaxed"))),
        ]);
        checked(with_extra(&function, vec![row]))
    };
    let refusals_in = |function: String| {
        let (report, code) = reported(function);
        let refusals: Vec<(String, String)> = items(member(&report, "refusals"))
            .iter()
            .map(
                |entry| match (get(entry, "refusal"), get(entry, "message")) {
                    (Value::String(refusal), Value::String(message)) => {
                        (refusal.to_string(), message.to_string())
                    }
                    _ => panic!("a refusal names its class and its message: {entry:?}"),
                },
            )
            .collect();
        assert_eq!(code, u8::from(!refusals.is_empty()), "{report:?}");
        refusals
    };
    let framed = |body: String| format!("fn extra(state: &AtomicU64) {{\n    {body}\n}}");
    let within = |body: String| refusals_in(framed(body));
    let nested = [(
        "enclosing item".to_owned(),
        "planted: its site lies in an item nested in fn extra".to_owned(),
    )];
    let function = |c: char| format!("fn {c}inner(state: &AtomicU64) {{\n        {store}\n    }}");
    let implementation =
        |c: char| format!("impl {c}Spare {{\n        const _: () = {store}\n    }}");
    let named = |c: char| within(function(c));
    let implemented = |c: char| within(implementation(c));
    let spaced = |c: char| within(format!("probe! {{ a{c} fn inner() {{ {store} }} }}"));
    let behind = |c: char| within(format!("probe! {{ a{c}fn inner() {{ {store} }} }}"));
    let ahead = |keyword: &str, c: char| {
        refusals_in(format!(
            "fn extra(state: &AtomicU64, {keyword}{c}flag: bool) {{\n    if {keyword}{c}flag {{\n        \
             {store}\n    }}\n}}"
        ))
    };
    for letter in ['\u{1e4d0}', '\u{16f4}'] {
        assert_eq!(named(letter), nested, "fn U+{:X}", u32::from(letter));
        assert_eq!(
            implemented(letter),
            nested,
            "impl U+{:X}",
            u32::from(letter)
        );
    }
    for digit in ['\u{11f50}', '\u{663}'] {
        for item in [function(digit), implementation(digit)] {
            let (report, code) = reported(framed(item));
            let messages = messages_of(&report, "scope file");
            let [first, second] = &messages[..] else {
                panic!("two refusals for U+{:X}: {messages:?}", u32::from(digit));
            };
            let (place, _) = second
                .split_once(": a token does not lex")
                .unwrap_or_else(|| panic!("{second}"));
            assert!(place.starts_with(&format!("{FILL}:")), "{place}");
            assert_eq!(
                (code, first, items(member(&report, "refusals")).len()),
                (1, &lacks(STEPS), 2),
                "{report:?}"
            );
            let stop = format!("{place}: a source that the token reader refuses");
            assert_eq!(under_the_stop(&report, &stop), std::slice::from_ref(second));
        }
    }
    for c in ['\u{11f50}', '\u{1e4d0}', '\u{663}', '\u{16f4}'] {
        assert_eq!(spaced(c), nested, "U+{:X}", u32::from(c));
    }
    for later in ['\u{11f50}', '\u{1e4d0}'] {
        assert_eq!(behind(later), nested, "U+{:X}", u32::from(later));
        assert_eq!(ahead("fn", later), nested, "U+{:X}", u32::from(later));
        assert_eq!(ahead("impl", later), nested, "U+{:X}", u32::from(later));
    }
    for earlier in ['\u{663}', '\u{16f4}'] {
        assert_eq!(behind(earlier), [], "U+{:X}", u32::from(earlier));
        assert_eq!(ahead("fn", earlier), [], "U+{:X}", u32::from(earlier));
        assert_eq!(ahead("impl", earlier), [], "U+{:X}", u32::from(earlier));
    }
}

/// The place of a site in a normalized text is the length of the normalized text ahead of it, read
/// with the class the whole text was normalized with. Ahead of the store below, the space behind
/// U+1E4D0 closes and the space behind U+1E2C0, a letter of Unicode 12.0 of the same length in UTF-8,
/// stays, so the store stands one byte further on with the earlier letter.
#[test]
fn a_site_s_place_counts_the_spaces_the_normalization_keeps() {
    let store = "state.store(1, Ordering::Release);";
    for (c, place) in [('\u{1e4d0}', 14), ('\u{1e2c0}', 15)] {
        let production = format!("fn f() {{ a{c} b; {store} }}");
        let normal = crate::genmc::normalized(&production);
        let start = production
            .find(store)
            .expect("the store stands in the text");
        assert_eq!(
            super::place_of(&normal, &production, start),
            place,
            "{normal}"
        );
        assert_eq!(&normal[place..place + 11], "state.store", "{normal}");
    }
}

/// The check requires `files` to list `leaf.rs` when a bare declaration inside an inline module of
/// `scope_parent/mod.rs` loads it, even if a test-only path attribute in the root names it too. With
/// only the test-only declaration, the check exits 0 and lists the file as excluded.
#[test]
fn a_file_an_inline_module_of_a_module_file_above_declares_is_production() {
    let parent = "crates/kestrike/src/scope_parent/mod.rs";
    let leaf = "crates/kestrike/src/scope_parent/ab/leaf.rs";
    let root = format!(
        "{}mod scope_parent;\n#[cfg(test)]\n#[path = \"scope_parent/ab/leaf.rs\"]\nmod helper;\n",
        committed(TREE)
    );
    let plants = |held: &str| vec![(TREE, text(root.clone())), (parent, text(held.to_owned()))];
    let scratch = planted_package(&[leaf], None);
    let report = refused_at(
        &root_of(&scratch),
        plants("mod ab { mod leaf; }\n"),
        "scope file",
        &lacks(leaf),
    );
    assert_eq!(messages_of(&report, "scope file"), [lacks(leaf)]);
    let (report, code) = checked_at(&root_of(&scratch), plants("// no declaration\n"), EXTERNAL);
    assert_eq!(
        (code, member(&report, "refusals")),
        (0, &Value::Array(Vec::new())),
        "{report:?}"
    );
    assert_eq!(*member(&report, "excluded"), names(&[leaf, STEPS]));
}

/// The check requires `files` to list `real.rs` when a live path attribute reaches it through
/// `alias.rs`, even if a test-only attribute names `real.rs` directly. With only the test-only
/// attribute, the check exits 0 and lists the file as excluded.
#[test]
fn a_file_a_live_path_attribute_reaches_through_a_link_is_production() {
    let real = "crates/kestrike/src/storage/real.rs";
    let scratch = planted_package(&[real], None);
    let storage = root_of(&scratch).join("crates/kestrike/src/storage");
    fs::create_dir_all(&storage).expect("the crate directory is made");
    create(&storage.join("real.rs"), "// real\n");
    std::os::unix::fs::symlink("real.rs", storage.join("alias.rs")).expect("the link is made");
    let tested = "#[cfg(test)]\n#[path = \"real.rs\"]\nmod helper;\n";
    let plants = |live: &str| {
        vec![(
            STORAGE,
            text(format!("{}{live}{tested}", committed(STORAGE))),
        )]
    };
    let linked = plants("#[path = \"alias.rs\"]\nmod alias;\n");
    let report = refused_at(&root_of(&scratch), linked, "scope file", &lacks(real));
    assert_eq!(messages_of(&report, "scope file"), [lacks(real)]);
    let (report, code) = checked_at(&root_of(&scratch), plants(""), EXTERNAL);
    assert_eq!(
        (code, member(&report, "refusals")),
        (0, &Value::Array(Vec::new())),
        "{report:?}"
    );
    assert_eq!(*member(&report, "excluded"), names(&[STEPS, real]));
}

/// The check exits 1 with a `reference` refusal when a loom test's module path traverses
/// `missing/..` and `storage/missing` does not exist. With `../storage`, whose `..` cancels the
/// directory `storage`, the check exits 0.
#[test]
fn a_model_source_behind_a_parent_step_across_no_directory_cannot_be_read() {
    let moved = |target: &str| {
        let attribute = format!("\n#[path = \"{target}\"]\nmod fill_model;\n");
        with_source(STORAGE, "\nmod fill_model;\n", &attribute)
    };
    let scratch = planted_package(&[], Some(""));
    let storage = root_of(&scratch).join("crates/kestrike/src/storage");
    fs::create_dir_all(&storage).expect("the module's directory is made");
    let report = refused_at(
        &root_of(&scratch),
        moved("missing/../fill_model.rs"),
        "reference",
        &format!("no model source of {FILL_MODEL}two_owners_on_one_key_and_a_servicer can be read"),
    );
    assert_eq!(messages_of(&report, "scope file"), Vec::<String>::new());
    fs::create_dir(storage.join("missing")).expect("the directory is made");
    let (report, code) = checked_at(
        &root_of(&scratch),
        moved("missing/../fill_model.rs"),
        EXTERNAL,
    );
    assert_eq!(
        (code, member(&report, "refusals")),
        (0, &Value::Array(Vec::new())),
        "{report:?}"
    );
}

/// The check over the committed tree exits 0 and keeps, for each loom test of a `kill` or an `unrun`
/// entry of the catalog, the file of the test's module under `crates/kestrike/src` with its
/// committed text. The case reads the entries from the catalog's own members, `kill` and the
/// `needs` of `unrun`, and pins the count of tests each module file holds.
#[test]
fn each_loom_test_of_the_catalog_finds_its_modules_file() {
    let (report, code, models) =
        super::check_models(&reader(vec![]), &top(), &top(), EXTERNAL, &package_sources);
    let (report, code) = linkless((report, code));
    assert_eq!(code, 0, "{report:?}");
    let mut named = BTreeSet::new();
    for row in items(get(&catalog(), "rows")) {
        let Value::Object(row) = row else {
            panic!("a row is an object");
        };
        let mut entries: Vec<&Value> = Vec::new();
        if let Some(kill) = row.get("kill") {
            entries.extend(items(kill));
        }
        if let Some(unrun) = row.get("unrun") {
            entries.extend(items(get(unrun, "needs")));
        }
        for entry in entries {
            if *get(entry, "lane") != string("loom") {
                continue;
            }
            named.extend(items(get(entry, "tests")).iter().map(|test| match test {
                Value::String(test) => test.clone(),
                _ => panic!("a test is a string: {test:?}"),
            }));
        }
    }
    assert_eq!(models.keys().cloned().collect::<BTreeSet<Text>>(), named);
    let files = [
        (
            "index::scan_model::",
            "crates/kestrike/src/index/scan_model.rs",
            8,
        ),
        (
            "storage::fill_model::",
            "crates/kestrike/src/storage/fill_model.rs",
            6,
        ),
        (
            "storage::grace_model::",
            "crates/kestrike/src/storage/grace_model.rs",
            2,
        ),
    ];
    let mut found = BTreeMap::new();
    for (test, (name, text)) in &models {
        let test = test.to_string();
        let (module, file, _) = files
            .iter()
            .find(|(module, ..)| test.starts_with(module))
            .unwrap_or_else(|| panic!("{test} stands in a module of the table"));
        assert_eq!(name, file, "{test}");
        assert_eq!(*text, committed(file), "{test}");
        *found.entry(*module).or_insert(0) += 1;
    }
    let expected: BTreeMap<&str, usize> = files
        .iter()
        .map(|(module, _, tests)| (*module, *tests))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn a_paired_path_attribute_out_of_the_checkout_ends_the_check_with_exit_2() {
    let planted_file = "crates/kestrike/src/storage/planted_live.rs";
    let tested = "#[cfg(test)]\n#[path = \"planted_live.rs\"]\nmod helper;\n";
    let planted = |live: &str| {
        vec![(
            STORAGE,
            text(format!("{}{live}{tested}", committed(STORAGE))),
        )]
    };
    let scratch = planted_package(&[planted_file], None);
    let (report, code) = checked_at(
        &root_of(&scratch),
        planted("#[path = \"/nowhere/planted_live.rs\"]\nmod live;\n"),
        EXTERNAL,
    );
    assert_eq!(code, 2, "{report:?}");
    let line = committed(STORAGE).matches('\n').count() + 1;
    let error = format!(
        "{STORAGE}:{line}: the target /nowhere/planted_live.rs of the path attribute '/nowhere/planted_live.rs' is \
         absolute"
    );
    assert!(
        matches!(member(&report, "error"), Value::String(found) if found.to_string().ends_with(&error)),
        "{report:?}"
    );
    let (report, code) = checked_at(&root_of(&scratch), planted(""), EXTERNAL);
    assert_eq!(
        (code, member(&report, "refusals")),
        (0, &Value::Array(Vec::new())),
        "{report:?}"
    );
    assert_eq!(*member(&report, "excluded"), names(&[STEPS, planted_file]));
}
