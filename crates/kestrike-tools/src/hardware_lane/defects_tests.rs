//! These tests check which defects `recorded_defects` reports for a single role's receipt. The first
//! member of `defects_recorded.json` names the commit, the interpreter's release, the machine, the
//! recording command, the blob ID of each loaded file and the recorder's program text. A receipt test
//! row names a base in `bases` and lists the edits to apply to it, and a row of `passing_summary` holds
//! its arguments; each row records the return value, or the exception's class and message, for its
//! inputs. One test checks the library's result against every recorded outcome. Other tests isolate
//! individual defect messages with single edits, and cover inputs that yield an empty defect list, the
//! order of reported defects, and each fault site.
//!
//! The recording's script read no `mappings_after`, and its bases hold none. The replay gives each
//! recorded case of a base that holds `mappings` that member, equal to the case's `mappings.sha256`,
//! ahead of a row's edits, so the library's result is compared with a row's recorded outcome on the
//! row's recorded inputs and that one member more. The recorded rows therefore do not decide the
//! rule on a case's end digest: on the bases as recorded, a row whose case comes to that rule would
//! hold its defect. The cases of this file that edit `mappings_after` decide it.
//! Thirty-two rows of the base `killed` read one reason more than they record, that the case was
//! not killed at its declared point, since their kill holds no name of its case and the pass asks
//! one of a kill; `UNNAMED` lists them.
//!
//! A change that departs by intent from a rule these rows decide retires those rows in the same pull
//! request and names them there with the reason. The retired rows stay in the repository's history.

use std::path::Path;
use std::sync::LazyLock;

use super::{POLL, RELEASED_RECORDS};
use crate::hardware_lane::recorded::{fault_words, provenance};
use crate::hardware_lane::{OBSERVER_SECONDS, passing_summary, recorded_defects};
use crate::json::{self, Object, Value};
use crate::rust_text::code_text;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("defects_recorded.json")).expect("the recorded file is JSON") {
        Value::Object(top) => top,
        other => panic!("the recorded file is an object, not {other:?}"),
    }
});

fn value(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text} is JSON: {}", error.reason()))
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn index(key: &Value) -> usize {
    match key {
        Value::Integer(index) => index.to_string().parse().expect("an index fits a usize"),
        other => panic!("an index, not {other:?}"),
    }
}

/// `apply` deletes the member at `edit[0]` if `edit` contains only the path; otherwise it sets the
/// member to `edit[1]`. `apply` appends the value when the final index equals the array length.
fn apply(arguments: &mut Value, edit: &[Value]) {
    let Some(Value::Array(path)) = edit.first() else {
        panic!("an edit opens with its path");
    };
    let (last, through) = path.split_last().expect("a path names a member");
    let mut holder = arguments;
    for key in through {
        holder = match (holder, key) {
            (Value::Object(members), Value::String(key)) => members
                .get_mut(&key.to_string())
                .expect("the path's member stands"),
            (Value::Array(items), key) => &mut items[index(key)],
            (holder, key) => panic!("{key:?} reads no member of {holder:?}"),
        };
    }
    match (holder, last, edit.get(1)) {
        (Value::Object(members), Value::String(key), None) => {
            members
                .remove(&key.to_string())
                .expect("the deleted member stands");
        }
        (Value::Object(members), Value::String(key), Some(set)) => {
            members.insert(key.clone(), set.clone());
        }
        (Value::Array(items), key, None) => {
            items.remove(index(key));
        }
        (Value::Array(items), key, Some(set)) if index(key) == items.len() => {
            items.push(set.clone())
        }
        (Value::Array(items), key, Some(set)) => items[index(key)] = set.clone(),
        (holder, key, _) => panic!("{key:?} edits no member of {holder:?}"),
    }
}

fn edited(base: &str, edits: &[Value]) -> Value {
    let Some(Value::Object(bases)) = RECORDED.get("bases") else {
        panic!("the recorded file holds its bases");
    };
    let mut arguments = bases.get(base).expect("the base stands").clone();
    ended(&mut arguments);
    for edit in edits {
        let Value::Array(edit) = edit else {
            panic!("an edit is an array, not {edit:?}");
        };
        apply(&mut arguments, edit);
    }
    arguments
}

/// The base `base` as [`edited`] gives it with no edit, each recorded kill named by [`named`], and
/// then the edits `edits`: the arguments of a receipt whose kills name their cases as the lane
/// writes them.
fn given(base: &str, edits: &[Value]) -> Value {
    let mut arguments = edited(base, &[]);
    named(&mut arguments);
    for edit in edits {
        let Value::Array(edit) = edit else {
            panic!("an edit is an array, not {edit:?}");
        };
        apply(&mut arguments, edit);
    }
    arguments
}

/// The lane records behind each case the digest its mappings file then has, as `mappings_after`.
/// The recording's script read no such member, so its bases hold none: `ended` gives each recorded
/// case of a base that holds `mappings` that `sha256` as the member, ahead of a row's edits.
fn ended(arguments: &mut Value) {
    let section = object(object(arguments).get("section").expect("a base's section"));
    let Some(Value::Array(cases)) = section.get("cases") else {
        panic!("a base's section holds its cases");
    };
    let digests: Vec<(usize, Value)> = cases
        .iter()
        .enumerate()
        .filter_map(|(at, case)| match object(case).get("mappings") {
            Some(Value::Object(mappings)) => Some((at, mappings.get("sha256")?.clone())),
            _ => None,
        })
        .collect();
    for (at, digest) in digests {
        let path = value(&format!(r#"["section", "cases", {at}, "mappings_after"]"#));
        apply(arguments, &[path, digest]);
    }
}

/// The lane's kill names the case it killed, and the recording's script read no such name, so a
/// base's kills hold none: `named` gives each recorded case's object `killed` the case's `id` as
/// its `case`.
fn named(arguments: &mut Value) {
    let section = object(object(arguments).get("section").expect("a base's section"));
    let Some(Value::Array(cases)) = section.get("cases") else {
        panic!("a base's section holds its cases");
    };
    let kills: Vec<(usize, Value)> = cases
        .iter()
        .enumerate()
        .filter_map(|(at, case)| match object(case).get("killed") {
            Some(Value::Object(_)) => Some((at, object(case).get("id")?.clone())),
            _ => None,
        })
        .collect();
    for (at, id) in kills {
        let path = value(&format!(r#"["section", "cases", {at}, "killed", "case"]"#));
        apply(arguments, &[path, id]);
    }
}

fn judged(arguments: &Value) -> Result<Vec<Text>, Text> {
    let arguments = object(arguments);
    let read = |name: &str| arguments.get(name).expect("the argument stands");
    recorded_defects(
        read("platforms"),
        object(read("profile")),
        object(read("role")),
        object(read("section")),
    )
}

/// The defects of the base `base` under the edits `edits`, judged as [`given`] lays it: each
/// recorded kill names its case, so an unedited base yields no defect and an edit leaves its own.
fn outcome(base: &str, edits: &str) -> Result<Vec<String>, String> {
    let Value::Array(edits) = value(edits) else {
        panic!("the edits are an array");
    };
    judged(&given(base, &edits))
        .map(|defects| defects.iter().map(Text::to_string).collect())
        .map_err(|fault| fault.to_string())
}

fn defects(base: &str, edits: &str) -> Vec<String> {
    outcome(base, edits).unwrap_or_else(|fault| panic!("{base} {edits}: {fault}"))
}

fn alone(base: &str, edits: &str) -> String {
    match defects(base, edits).as_slice() {
        [defect] => defect.clone(),
        other => panic!("{base} {edits} gives {other:?}"),
    }
}

fn fault(base: &str, edits: &str) -> String {
    match outcome(base, edits) {
        Err(fault) => fault,
        Ok(defects) => panic!("{base} {edits} gives {defects:?}"),
    }
}

fn texts(items: &[Text]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

/// The test compares `json::text` output, so list order and defect wording must match the recording. A
/// raised row's fault ends with the words [`fault_words`] gives for the recorded class and message. The
/// count of each function's returned and raised rows is pinned, so a removed row fails the test.
///
/// The rows run on the recording's input as [`edited`] lays it. A row of [`UNNAMED`] returns the
/// table's one reason at the table's place, and without that reason its recorded defects in their
/// order; every other row returns what it records.
#[test]
fn every_row_returns_its_recorded_defects_or_a_fault_where_the_script_raised() {
    replayed(edited, &UNNAMED);
}

/// The rows of the recording whose kill holds no name of its case and meets the pass's other
/// conditions of a kill: the row's place among the recording's rows, the place of the reason
/// "was not killed at its declared point" among the defects the pass returns for it, and the exit
/// that reason names. Each is a row of the base `killed`.
const UNNAMED: [(usize, usize, &str); 32] = [
    (2, 0, "-9"),
    (20, 1, "-9"),
    (22, 1, "-9"),
    (26, 1, "-9"),
    (39, 0, "-9"),
    (40, 1, "-9"),
    (44, 0, "-9.0"),
    (125, 0, "-9"),
    (126, 0, "-9"),
    (140, 1, "-9"),
    (169, 1, "-9"),
    (191, 0, "-9"),
    (192, 1, "-9"),
    (193, 0, "-9"),
    (194, 1, "-9"),
    (196, 0, "-9"),
    (197, 1, "-9"),
    (198, 0, "-9"),
    (199, 1, "-9"),
    (239, 0, "-9"),
    (240, 1, "-9"),
    (241, 1, "-9"),
    (263, 1, "-9"),
    (264, 2, "-9"),
    (271, 1, "-9"),
    (275, 0, "-9"),
    (288, 1, "-9"),
    (295, 5, "-9"),
    (299, 1, "-9"),
    (300, 1, "-9"),
    (301, 0, "-9"),
    (302, 3, "-9"),
];

/// The same rows, each judged with the name of its case in each recorded kill of its base, as
/// [`given`] lays it. The lane writes that name and the recording's script read none, so this is
/// a run of this file's own and no replay of the recording's input. With the name given every row
/// returns what it records: [`UNNAMED`] holds all that the rule on the case a kill names adds.
#[test]
fn every_row_returns_its_row_s_defects_where_each_recorded_kill_names_its_case() {
    replayed(given, &[]);
}

/// Judges every row of the recording over the arguments `arguments` lays for its base and its
/// edits. A row that `more` names by its place must return the reason of [`K`]'s kill with the
/// named exit at the named place, and is compared with its recording without that reason.
fn replayed(arguments: fn(&str, &[Value]) -> Value, more: &[(usize, usize, &str)]) {
    let Some(Value::Array(rows)) = RECORDED.get("rows") else {
        panic!("the recorded file holds its rows");
    };
    let mut counts = [[0_usize; 2]; 2];
    for (at, row) in rows.iter().enumerate() {
        let row = object(row);
        let passing = matches!(row.get("function"), Some(Value::String(function)) if *function == "passing_summary");
        let result = match row.get("function") {
            Some(Value::String(function)) if *function == "recorded_defects" => {
                let Some(Value::String(base)) = row.get("base") else {
                    panic!("a row names its base");
                };
                let Some(Value::Array(edits)) = row.get("edits") else {
                    panic!("a row holds its edits");
                };
                let found = judged(&arguments(&base.to_string(), edits));
                let added = more.iter().find(|(row, _, _)| *row == at);
                found.map(|mut defects| {
                    if let Some(&(_, place, exit)) = added {
                        let reason =
                            format!("{K} was not killed at its declared point; exit {exit}");
                        assert_eq!(
                            defects.get(place).map(Text::to_string),
                            Some(reason),
                            "row {at}: {defects:?}"
                        );
                        defects.remove(place);
                    }
                    texts(&defects)
                })
            }
            Some(Value::String(function)) if *function == "passing_summary" => {
                let Some(Value::Array(arguments)) = row.get("arguments") else {
                    panic!("a row holds its arguments");
                };
                passing_summary(object(&arguments[0]), object(&arguments[1])).map(Value::Bool)
            }
            other => panic!("no function {other:?}"),
        };
        match (row.get("returned"), row.get("raised"), &result) {
            (Some(expected), None, Ok(value)) => {
                assert_eq!(json::text(value), json::text(expected), "{row:?}");
                counts[usize::from(passing)][0] += 1;
            }
            (None, Some(Value::String(_)), Err(fault)) => {
                let words = fault_words(row);
                assert!(fault.to_string().ends_with(&words), "{row:?}: {fault}");
                counts[usize::from(passing)][1] += 1;
            }
            _ => panic!("{row:?} gives {result:?}"),
        }
    }
    assert_eq!(counts, [[235, 75], [22, 5]]);
}

#[test]
fn the_recorded_file_names_the_commit_and_the_blobs_of_its_recording() {
    assert_eq!(provenance(&RECORDED, "defects_recorded.json", &[]), Ok(()));
}

#[test]
fn the_constants_are_the_recorded_values() {
    assert_eq!(RECORDED.get("POLL"), Some(&Value::Float(POLL)));
    assert_eq!(
        RECORDED.get("OBSERVER_SECONDS"),
        Some(&Value::Float(OBSERVER_SECONDS))
    );
}

/// The duration limit includes one observer poll interval, a `Duration` of a module that builds on
/// Linux alone.
#[cfg(target_os = "linux")]
#[test]
fn the_poll_is_the_observer_poll_interval() {
    assert_eq!(POLL, crate::hardware_host::POLL.as_secs_f64());
}

/// Each unedited base serves as a defect-free control for the single-defect cases.
#[test]
fn every_base_yields_no_defect() {
    for base in ["pair", "ready", "killed"] {
        assert_eq!(defects(base, "[]"), Vec::<String>::new(), "{base}");
    }
}

const A: &str = "bind::tests::maps_one";
const B: &str = "bind::tests::reads_none";
const C: &str = "serve::tests::level_one";
const K: &str = "contain::tests::killed_mid_write";

const SUMMARY: &str = r"['running 1 test\ntest bind::tests::maps_one ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.01s\n']";

#[test]
fn a_receipt_that_names_no_row_is_the_one_defect() {
    for edit in [
        r#"[["section", "platform"]]"#,
        r#"[["section", "platform", "row"], 7]"#,
    ] {
        let edits = format!("[{edit}]");
        assert_eq!(alone("pair", &edits), "the receipt names no platform row");
    }
}

#[test]
fn a_row_the_manifest_lacks_is_the_one_defect() {
    assert_eq!(
        alone("pair", r#"[[["section", "platform", "row"], "q"]]"#),
        "the receipt names no platform row of the manifest: 'q'"
    );
}

#[test]
fn a_host_of_another_machine_is_the_platform_defect() {
    assert_eq!(
        alone("pair", r#"[[["section", "host", "machine"], "x86_64"]]"#),
        "Inconclusive: platform row r names machine aarch64, not the host's 'x86_64'"
    );
}

#[test]
fn a_falsy_episode_or_revision_is_the_defect() {
    for edits in [
        r#"[[["section", "episode"], ""]]"#,
        r#"[[["section", "episode"], 0]]"#,
        r#"[[["section", "revision"]]]"#,
    ] {
        assert_eq!(
            alone("pair", edits),
            "the receipt names no episode or revision"
        );
    }
}

/// The validator matches the entire digest, so a trailing line feed invalidates an otherwise valid
/// digest.
#[test]
fn a_digest_other_than_64_lowercase_hex_digits_is_the_defect() {
    let lower = "ab".repeat(32);
    for digest in [
        lower.to_uppercase(),
        lower[1..].to_owned(),
        format!("{lower}\\n"),
    ] {
        let edits = format!(r#"[[["section", "executable", "sha256"], "{digest}"]]"#);
        assert_eq!(
            alone("pair", &edits),
            "the receipt names no executable digest"
        );
    }
}

#[test]
fn a_toolchain_without_both_nonempty_versions_is_the_defect() {
    for edits in [
        r#"[[["section", "toolchain", "cargo"], ""]]"#,
        r#"[[["section", "toolchain", "rustc"]]]"#,
        r#"[[["section", "toolchain"], ["rustc", "cargo"]]]"#,
    ] {
        assert_eq!(alone("pair", edits), "the receipt names no toolchain");
    }
}

#[test]
fn dependencies_other_than_a_nonempty_array_of_strings_are_the_defect() {
    for edits in [
        r#"[[["section", "dependencies"], []]]"#,
        r#"[[["section", "dependencies"], ["libc 0.2.0", 1]]]"#,
        r#"[[["section", "dependencies"], "libc 0.2.0"]]"#,
    ] {
        assert_eq!(
            alone("pair", edits),
            "the receipt names no resolved dependencies"
        );
    }
}

#[test]
fn a_build_environment_other_than_strings_is_the_defect() {
    for edits in [
        r#"[[["section", "build_environment", "RUSTFLAGS"], 1]]"#,
        r#"[[["section", "build_environment"]]]"#,
    ] {
        assert_eq!(
            alone("pair", edits),
            "the receipt records no build environment"
        );
    }
}

#[test]
fn a_retry_or_an_attempt_count_other_than_the_integer_one_is_the_defect() {
    for edits in [
        r#"[[["section", "retries"], 1]]"#,
        r#"[[["section", "retries"], false]]"#,
        r#"[[["section", "attempts_allowed"], true]]"#,
        r#"[[["section", "attempts_allowed"], 1.0]]"#,
        r#"[[["section", "attempts_allowed"], 2]]"#,
        r#"[[["section", "attempts_allowed"]]]"#,
    ] {
        assert_eq!(
            alone("pair", edits),
            "the receipt allows a retry: every case runs exactly once"
        );
    }
}

#[test]
fn an_input_recorded_with_two_values_is_the_defect() {
    assert_eq!(
        alone(
            "ready",
            r#"[[["section", "cases", 1, "inputs", "KESTRIKE_LEVEL"], "4"]]"#
        ),
        "the role's cases record different values for ['KESTRIKE_LEVEL']"
    );
}

/// The mappings texts sort their keys, so the same members in another order are one value.
#[test]
fn two_mappings_texts_are_the_defect() {
    let mappings = r#"{"path": "/other", "sha256": "x", "format": "4", "functions": []}"#;
    let edits = format!(r#"[[["section", "cases", 1, "mappings"], {mappings}]]"#);
    assert_eq!(
        alone("pair", &edits),
        "the role's cases record different values for ['mappings']"
    );
    let reordered = r#"{"functions": ["0000:00:1f.0"], "format": "4",
        "sha256": "abababababababababababababababababababababababababababababababab",
        "path": "/var/lib/kestrike/mappings"}"#;
    let edits = format!(r#"[[["section", "cases", 1, "mappings"], {reordered}]]"#);
    assert_eq!(defects("pair", &edits), Vec::<String>::new());
}

/// An input named `mappings` can trigger the `mappings` variation defect even when the case member
/// stays unchanged.
#[test]
fn an_input_named_mappings_adds_to_the_set_of_the_member() {
    assert_eq!(
        defects(
            "pair",
            r#"[[["section", "cases", 1, "inputs"], {"mappings": "x"}]]"#
        ),
        [
            "the role's cases record different values for ['mappings']".to_owned(),
            format!("{B} ran with inputs ['mappings'] the manifest does not declare for it"),
        ]
    );
}

#[test]
fn a_command_other_than_the_exact_run_is_the_defect() {
    let exe = "/w/target/debug/deps/kestrike-0123";
    let arguments = format!("'--exact', '{A}', '--test-threads=1', '--ignored', '--nocapture'");
    for (edits, written) in [
        (
            r#"[[["section", "cases", 0, "command", 0], "/other"]]"#,
            format!("['/other', {arguments}]"),
        ),
        (
            r#"[[["section", "cases", 0, "command", 2], "a"]]"#,
            format!("['{exe}', '--exact', 'a', '--test-threads=1', '--ignored', '--nocapture']"),
        ),
        (
            r#"[[["section", "cases", 0, "command", 6], "--quiet"]]"#,
            format!("['{exe}', {arguments}, '--quiet']"),
        ),
        (
            r#"[[["section", "cases", 0, "command", 3], "--test-threads=2"]]"#,
            format!("['{exe}', '--exact', '{A}', '--test-threads=2', '--ignored', '--nocapture']"),
        ),
        (
            r#"[[["section", "cases", 0, "command"], "run"]]"#,
            "'run'".to_owned(),
        ),
    ] {
        assert_eq!(
            alone("pair", edits),
            format!(
                "{A} records a command other than the exact-ID run of the recorded executable: {written}"
            )
        );
    }
}

#[test]
fn inputs_that_are_no_environment_of_strings_are_the_defect() {
    assert_eq!(
        alone(
            "killed",
            r#"[[["section", "cases", 0, "inputs", "KESTRIKE_CONTROLLER_ACKS"], 5]]"#
        ),
        format!(
            "{K} records inputs that are not an environment of strings: {{'KESTRIKE_MODE': 'fast', \
             'KESTRIKE_MAPPINGS': '/var/lib/kestrike/mappings', 'KESTRIKE_CONTROLLER_REQUESTS': \
             '/run/k/requests', 'KESTRIKE_CONTROLLER_ACKS': 5}}"
        )
    );
}

#[test]
fn a_declared_input_the_case_lacks_is_the_defect() {
    assert_eq!(
        alone(
            "ready",
            r#"[[["section", "cases", 0, "inputs", "KESTRIKE_LEVEL"]]]"#
        ),
        format!("{C} lacks inputs ['KESTRIKE_LEVEL']")
    );
}

#[test]
fn an_env_input_recorded_otherwise_is_the_defect() {
    assert_eq!(
        alone(
            "killed",
            r#"[[["section", "cases", 0, "inputs", "KESTRIKE_MODE"], "slow"]]"#
        ),
        format!(
            "{K} inputs {{'KESTRIKE_MODE': 'slow'}} differ from the role's declared {{'KESTRIKE_MODE': 'fast'}}"
        )
    );
}

#[test]
fn an_input_the_manifest_does_not_declare_is_the_defect() {
    assert_eq!(
        alone(
            "pair",
            r#"[[["section", "cases", 1, "inputs"], {"KESTRIKE_Z": "1", "KESTRIKE_EXTRA": "1"}]]"#
        ),
        format!(
            "{B} ran with inputs ['KESTRIKE_EXTRA', 'KESTRIKE_Z'] the manifest does not declare for it"
        )
    );
}

/// The path input triggers the mappings identity check, so clearing the inputs makes
/// `mappings.sha256` irrelevant to that check.
#[test]
fn a_path_input_without_a_mappings_identity_is_the_defect() {
    assert_eq!(
        alone(
            "pair",
            r#"[[["section", "cases", 0, "mappings", "sha256"], "x"]]"#
        ),
        format!("{A} records no mappings identity for the mappings file its inputs name")
    );
    let edits = r#"[[["section", "cases", 0, "mappings", "sha256"], "x"],
        [["role", "cases", 0, "inputs"], []], [["section", "cases", 0, "inputs"], {}]]"#;
    assert_eq!(defects("pair", edits), Vec::<String>::new());
}

const ENDED: &str =
    "names a mappings file that has another digest at the case's end than before it, or none";

/// The lane reads a case's mappings file by its path ahead of the case and again behind it. A
/// second read that finds another digest, or none, leaves open which file the case ran on, so a
/// case that names `KESTRIKE_MAPPINGS` earns credit only where the second read finds the digest of
/// the first: another digest, a null and an absent member are each the one defect. A rule that
/// reads no `mappings_after` passes all three, and one that compares only where the member is a
/// string passes the null and the absent member.
///
/// The recorded digest is the defect too beside a `mappings_unread`, the lane's word that it read
/// no digest behind the case: beside `failed`, `refused` and `absent`, and beside a member that is
/// no such word, null among them. A rule that takes the recorded digest without reading the
/// member passes each of those rows.
#[test]
fn a_mappings_digest_that_differs_at_the_case_s_end_is_the_defect() {
    let other = "cd".repeat(32);
    let unread = |word: &str| format!(r#"[["section", "cases", 0, "mappings_unread"], {word}]"#);
    for edit in [
        format!(r#"[["section", "cases", 0, "mappings_after"], "{other}"]"#),
        r#"[["section", "cases", 0, "mappings_after"], null]"#.to_owned(),
        r#"[["section", "cases", 0, "mappings_after"]]"#.to_owned(),
        unread(r#""failed""#),
        unread(r#""refused""#),
        unread(r#""absent""#),
        unread(r#""""#),
        unread("null"),
        unread("false"),
    ] {
        assert_eq!(
            alone("pair", &format!("[{edit}]")),
            format!("{A} {ENDED}"),
            "{edit}"
        );
    }
}

/// A case that names `KESTRIKE_RELEASE_STATE_DIR` and no `KESTRIKE_MAPPINGS` releases its binding,
/// and a release that succeeds has unlinked the mappings file, so the lane reads no digest behind
/// the case. The null `mappings_after` is no defect only with the case's own evidence of that
/// release: one `observed` event named `mappings-selected` and one named `mappings-released`, each
/// of the case and each with the recorded `mappings.sha256` as its detail. With a released record
/// of another digest, a selected record of another digest, no event, a second event of one name or
/// events of another case, the same null is the defect: the case ran on, or released, another
/// record than the lane read, or the receipt does not show which. Another end digest is the defect
/// whatever the events, and so is an absent member, which is no read of the lane's at all. A rule
/// that takes the null alone credits a release of a record the receipt never names, and a rule that
/// refuses every null takes the credit of a run that released.
///
/// The null passes only under the lane's word that its read behind the case found no entry at the
/// path, `mappings_unread` of `absent`. Each row of the events above holds that word, so its
/// events alone decide it, and the credited entry with its `mappings_after` taken out is the
/// defect: a rule that reads a missing member as a null credits it. One template gives a row its
/// end digest, its events and its word, so the rows of the word differ from the credited row in
/// the word alone. With the two events of the
/// recorded digest and no such member, as a lane that wrote none left the entry, the null is the
/// defect, and so it is under `refused`, under `failed`, and under a value that is not that text:
/// another case of its letters, the word with a space behind it, `true`, null and a list of the
/// word. A rule that takes the null on the events alone credits a read the lane's reader refused
/// or could not make, and a rule that takes any member, or a truthy one, credits each other word.
/// The word stands for a read that gave no digest, so beside the recorded digest as the end digest
/// each word is the defect as well, `absent` among them. Another digest is the defect with the
/// events and no word, and beside the word too, an entry no lane writes: a rule that asks no null
/// of a release credits that row. Three rows hold neither an event nor a word: the base as it
/// stands, the bare null and the bare missing member.
///
/// The null is a release's alone. A case that names `KESTRIKE_MAPPINGS` and no state directory has
/// the defect with the null, the word and both events, and so has a case that names both. The
/// manifest's check refuses a case of both names ahead of any judgment, so that row holds the rule's
/// own reading and no state a checked manifest reaches.
#[test]
fn a_case_of_the_release_state_directory_alone_may_end_with_no_mappings_file() {
    let directory = r#""KESTRIKE_RELEASE_STATE_DIR": "/var/lib/kestrike""#;
    let file = r#""KESTRIKE_MAPPINGS": "/var/lib/kestrike/mappings""#;
    let named = |declared: &str, recorded: &str, after: &str| {
        format!(
            r#"[[["role", "cases", 0, "inputs"], [{declared}]],
                [["section", "cases", 0, "inputs"], {{{recorded}}}]{after}]"#
        )
    };
    let alone_named = |after: &str| named(r#""KESTRIKE_RELEASE_STATE_DIR""#, directory, after);
    // The digest the base records for its mappings file, and another.
    let (read, other) = ("ab".repeat(32), "cd".repeat(32));
    let event = |name: &str, digest: &str, case: &str| {
        format!(r#"{{"name": "mappings-{name}", "detail": "{digest}", "case": "{case}"}}"#)
    };
    let unread = |word: &str| format!(r#", [["section", "cases", 0, "mappings_unread"], {word}]"#);
    let absent = Some(r#""absent""#);
    // An ending's end digest and events, and the lane's word where the row holds one.
    let ending = |after: &str, events: &[String], word: Option<&str>| {
        format!(
            r#", [["section", "cases", 0, "mappings_after"], {after}],
                [["section", "cases", 0, "observed"], [{}]]{}"#,
            events.join(", "),
            word.map(unread).unwrap_or_default()
        )
    };
    let released = [event("selected", &read, A), event("released", &read, A)];
    let credited = ending("null", &released, absent);
    for after in [String::new(), credited.clone()] {
        assert_eq!(
            defects("pair", &alone_named(&after)),
            Vec::<String>::new(),
            "{after}"
        );
    }
    let another = format!(r#""{other}""#);
    let unended = r#", [["section", "cases", 0, "mappings_after"]]"#;
    for after in [
        ending(
            "null",
            &[event("selected", &read, A), event("released", &other, A)],
            absent,
        ),
        ending(
            "null",
            &[event("selected", &other, A), event("released", &read, A)],
            absent,
        ),
        ending("null", &[], absent),
        ending("null", &[event("selected", &read, A)], absent),
        ending(
            "null",
            &[
                event("selected", &read, A),
                event("released", &read, A),
                event("released", &read, A),
            ],
            absent,
        ),
        ending(
            "null",
            &[event("selected", &read, B), event("released", &read, B)],
            absent,
        ),
        r#", [["section", "cases", 0, "mappings_after"], null]"#.to_owned(),
        ending(&another, &released, absent),
        ending(&another, &released, None),
        unended.to_owned(),
        format!("{credited}{unended}"),
    ] {
        assert_eq!(
            alone("pair", &alone_named(&after)),
            format!("{A} {ENDED}"),
            "{after}"
        );
    }
    for word in [
        None,
        Some(r#""refused""#),
        Some(r#""failed""#),
        Some(r#""Absent""#),
        Some(r#""absent ""#),
        Some("true"),
        Some("null"),
        Some(r#"["absent"]"#),
    ] {
        assert_eq!(
            alone("pair", &alone_named(&ending("null", &released, word))),
            format!("{A} {ENDED}"),
            "{word:?}"
        );
    }
    // The base's end digest is the recorded one, so each row holds that digest beside a word.
    for word in [r#""absent""#, r#""failed""#, r#""refused""#, "null"] {
        assert_eq!(
            alone("pair", &alone_named(&unread(word))),
            format!("{A} {ENDED}"),
            "the recorded digest beside {word}"
        );
    }
    let mappings_alone = named(r#""KESTRIKE_MAPPINGS""#, file, &credited);
    let both = named(
        r#""KESTRIKE_MAPPINGS", "KESTRIKE_RELEASE_STATE_DIR""#,
        &format!("{file}, {directory}"),
        &credited,
    );
    for named in [mappings_alone, both] {
        assert_eq!(alone("pair", &named), format!("{A} {ENDED}"), "{named}");
    }
}

/// The file of the hardware release case, whose two `observe: ` lines the lane relays as the events
/// the judge reads.
const RELEASE_CASE: &str = include_str!("../../../kestrike/src/bind/group_hardware_tests.rs");

/// The judge reads a release from two events, which the hardware release case prints: for each
/// name of [`RELEASED_RECORDS`] the case's file holds, outside its comments, exactly one line that
/// prints `observe: `, that name and one value behind it. A name changed in the case's file or in
/// the judge's list alone, and a line printed twice, each fail here.
#[test]
fn the_release_case_prints_one_line_for_each_name_the_judge_reads() {
    let path = "crates/kestrike/src/bind/group_hardware_tests.rs";
    let code = code_text(RELEASE_CASE, Path::new(path)).expect("each comment of the file closes");
    for name in RELEASED_RECORDS {
        let opening = format!(r#"!("observe: {name} {{"#);
        assert_eq!(
            code.lines().filter(|line| line.contains(&opening)).count(),
            1,
            "{path} prints `observe: {name}` and a value on one line"
        );
    }
}

/// The lane gives a case the names of its role's `env` beside its own inputs, so a mappings file
/// that the role's `env` alone pins selects the case's file as a declared input does, and the case
/// comes under the end rule: with no path input declared by the case, the equal end digest is no
/// defect, and another digest, a null and an absent member are each the one defect. Every recorded
/// case of the role holds the pinned value and its identity, so no other defect stands beside it. A
/// rule that reads the case's declared inputs alone passes all three.
#[test]
fn a_mappings_file_that_the_role_s_env_alone_pins_comes_under_the_end_rule() {
    let file = "/var/lib/kestrike/mappings";
    let read = "ab".repeat(32);
    let pinned = |after: &str| {
        format!(
            r#"[[["role", "env"], {{"KESTRIKE_MAPPINGS": "{file}"}}],
                [["role", "cases", 0, "inputs"], []],
                [["section", "cases", 1, "inputs"], {{"KESTRIKE_MAPPINGS": "{file}"}}],
                [["section", "cases", 1, "mappings"],
                 {{"path": "{file}", "sha256": "{read}", "format": "4",
                   "functions": ["0000:00:1f.0"]}}],
                [["section", "cases", 1, "mappings_after"], "{read}"]{after}]"#
        )
    };
    assert_eq!(defects("pair", &pinned("")), Vec::<String>::new());
    for after in [
        format!(
            r#", [["section", "cases", 0, "mappings_after"], "{}"]"#,
            "cd".repeat(32)
        ),
        r#", [["section", "cases", 0, "mappings_after"], null]"#.to_owned(),
        r#", [["section", "cases", 0, "mappings_after"]]"#.to_owned(),
    ] {
        assert_eq!(
            alone("pair", &pinned(&after)),
            format!("{A} {ENDED}"),
            "{after}"
        );
    }
}

/// The judge prints a role's first defect, so a defect's place among a case's defects decides the
/// sentence an operator reads. The end digest's defect stands behind the defects of the case's
/// inputs and ahead of the function gap: a case that ran with an undeclared input, ended on another
/// digest and bound a function outside its row's envelope holds the three in that order. A rule
/// that tests the end digest behind the function gap gives the gap second.
#[test]
fn an_end_digest_s_defect_stands_behind_the_inputs_and_ahead_of_the_function_gap() {
    let edits = format!(
        r#"[[["section", "cases", 0, "inputs", "KESTRIKE_EXTRA"], "1"],
            [["section", "cases", 0, "mappings_after"], "{}"],
            [["section", "cases", 0, "mappings", "functions"], ["0000:00:02.0"]]]"#,
        "cd".repeat(32)
    );
    assert_eq!(
        defects("pair", &edits),
        [
            format!("{A} ran with inputs ['KESTRIKE_EXTRA'] the manifest does not declare for it"),
            format!("{A} {ENDED}"),
            format!(
                "{A} binds PCI functions ['0000:00:02.0'] outside platform row r's envelope \
                 devices ['0000:00:1f.0']"
            ),
        ]
    );
}

#[test]
fn a_function_outside_the_envelope_is_the_defect() {
    assert_eq!(
        alone(
            "pair",
            r#"[[["section", "cases", 0, "mappings", "functions"], ["0000:00:02.0"]]]"#
        ),
        format!(
            "{A} binds PCI functions ['0000:00:02.0'] outside platform row r's envelope devices \
             ['0000:00:1f.0']"
        )
    );
}

#[test]
fn a_channel_without_an_acknowledged_exchange_is_the_defect() {
    for edits in [
        r#"[[["section", "cases", 0, "channel", 0, "acknowledged"], false]]"#,
        r#"[[["section", "cases", 0, "channel"]]]"#,
    ] {
        assert_eq!(
            alone("killed", edits),
            format!(
                "{K} records no single acknowledged containment exchange naming its endpoint with a census"
            )
        );
    }
}

#[test]
fn a_case_started_without_readiness_is_the_defect() {
    assert_eq!(
        alone("ready", r#"[[["section", "cases", 0, "ack"], {}]]"#),
        format!("{C} started without the server role's readiness")
    );
}

#[test]
fn a_stopped_case_is_the_defect() {
    assert_eq!(
        alone("pair", r#"[[["section", "cases", 0, "stop"], null]]"#),
        format!("{A} stopped by None; its output is cut off")
    );
}

/// The lane's close writes `device_stop` where a ready case outlived its grace behind SIGTERM: the
/// stop of the case's device functions is unproven. A case whose entry holds the member is no pass,
/// by the member's presence and whatever its value, and the same receipt without it has no defect.
/// Behind a `stop`, which the close leaves beside the member, the stopped case's sentence stays
/// first.
///
/// The case rejects a judge that reads no `device_stop`, which credits a receipt whose other
/// members pass, and one that puts the member's sentence ahead of the stop's.
#[test]
fn a_case_that_records_an_unproven_device_stop_is_the_defect() {
    let unproven = "the stop of the case's device functions is unproven: the ready case outlived \
                    its grace behind SIGTERM; no mappings file names its port";
    assert_eq!(defects("pair", "[]"), Vec::<String>::new());
    for value in [format!("{unproven:?}"), "null".to_owned()] {
        let edits = format!(r#"[[["section", "cases", 0, "device_stop"], {value}]]"#);
        assert_eq!(
            alone("pair", &edits),
            format!("{A} records an unproven stop of its device functions"),
            "{value}"
        );
    }
    let stopped = format!(
        r#"[[["section", "cases", 0, "stop"], "lane signal 15"],
            [["section", "cases", 0, "device_stop"], {unproven:?}]]"#
    );
    assert_eq!(
        defects("pair", &stopped),
        [
            format!("{A} stopped by lane signal 15; its output is cut off"),
            format!("{A} records an unproven stop of its device functions"),
        ]
    );
}

/// The lane's close writes `close_requested` and `grace`, and its close, its containment of an
/// exit with survivors and its hold write `stopped`: each says that the lane closed or stopped
/// the case. A case whose entry holds one of the three is no pass, by the member's presence and
/// whatever its value, and the sentence names each member the entry holds. The hold writes
/// `stopped` into an entry that holds no `stop`, no `descendants` and no `containment`, so the
/// three are read on their own. Beside a `stop`, and for `stopped` beside `descendants` and
/// `containment`, the sentence comes last, so the first defect of such an entry stays the one
/// it was.
///
/// The case rejects a judge that reads none of the three, which credits a receipt whose other
/// members pass; one that reads them only behind a `stop`, or only in a role that holds no
/// `kill`; and one that puts their sentence ahead of the stop's, the descendants' or the
/// containment's.
#[test]
fn a_case_that_records_the_lane_s_close_or_stop_is_the_defect() {
    assert_eq!(defects("pair", "[]"), Vec::<String>::new());
    for member in ["close_requested", "grace", "stopped"] {
        for value in [r#""exited within grace""#, "null"] {
            let edits = format!(r#"[[["section", "cases", 0, "{member}"], {value}]]"#);
            assert_eq!(
                alone("pair", &edits),
                format!("{A} records that the lane closed or stopped it: {member}"),
                "{member} {value}"
            );
        }
    }
    // A role that holds `kill` reads its case's exit by another rule, and the check stands in it
    // as well: a judge that reads the three only where it reads a summary credits this receipt.
    assert_eq!(
        alone("killed", r#"[[["section", "cases", 0, "stopped"], null]]"#),
        format!("{K} records that the lane closed or stopped it: stopped")
    );
    let closed = r#"[[["section", "cases", 0, "stop"], "lane signal 15"],
                     [["section", "cases", 0, "grace"], "exited within grace"],
                     [["section", "cases", 0, "close_requested"], 1.57]]"#;
    assert_eq!(
        defects("pair", closed),
        [
            format!("{A} stopped by lane signal 15; its output is cut off"),
            format!("{A} records that the lane closed or stopped it: close_requested, grace"),
        ]
    );
    let contained = r#"[[["section", "cases", 0, "descendants"], "left running after the case exited"],
                        [["section", "cases", 0, "stopped"], "every member stopped before the controller was asked"],
                        [["section", "cases", 0, "containment"], {"acknowledged": true}]]"#;
    assert_eq!(
        defects("pair", contained),
        [
            format!("{A} left descendants running"),
            format!("{A} asked for containment or holds custody"),
            format!("{A} records that the lane closed or stopped it: stopped"),
        ]
    );
}

/// A 20 s deadline has an inclusive limit of 20 + 0.05 + 5.0 = 25.05 s in double precision.
#[test]
fn a_duration_outside_its_limit_is_the_defect() {
    let seconds = |value: &str| format!(r#"[[["section", "cases", 0, "seconds"], {value}]]"#);
    for (value, written) in [
        ("25.06", "25.06"),
        ("true", "True"),
        ("NaN", "nan"),
        ("-1", "-1"),
        ("\"1\"", "'1'"),
    ] {
        assert_eq!(
            alone("pair", &seconds(value)),
            format!("{A} records no duration within its 20 s deadline: {written}")
        );
    }
    for value in ["25.05", "25", "0"] {
        assert_eq!(
            defects("pair", &seconds(value)),
            Vec::<String>::new(),
            "{value}"
        );
    }
}

/// A role that holds `kill` adds the case's `grace` of 2.5 last, so 37.55 is within a deadline of 30.
#[test]
fn a_killed_role_adds_the_grace_to_the_limit() {
    let seconds = |value: &str| format!(r#"[[["section", "cases", 0, "seconds"], {value}]]"#);
    assert_eq!(
        alone("killed", &seconds("37.56")),
        format!("{K} records no duration within its 30 s deadline: 37.56")
    );
    assert_eq!(defects("killed", &seconds("37.55")), Vec::<String>::new());
}

/// `seconds` of 5.15 is within a deadline of 0.1 only where the limit sums `(0.1 + 0.05) + 5.0`, since
/// `0.1 + (0.05 + 5.0)` is the double below it; in a role that holds `kill` the grace of 0.2 comes last.
#[test]
fn the_limit_sums_deadline_poll_observer_and_grace_in_that_order() {
    let edits = |base: &str, deadline: &str, seconds: &str| {
        let grace = if base == "killed" {
            r#", [["role", "cases", 0, "grace"], 0.2]"#
        } else {
            ""
        };
        format!(
            r#"[[["role", "cases", 0, "deadline"], {deadline}]{grace},
                [["section", "cases", 0, "seconds"], {seconds}]]"#
        )
    };
    assert_eq!(
        defects("pair", &edits("pair", "0.1", "5.15")),
        Vec::<String>::new()
    );
    assert_eq!(
        alone("pair", &edits("pair", "0.1", "5.150000000000001")),
        format!("{A} records no duration within its 0.1 s deadline: 5.150000000000001")
    );
    assert_eq!(
        defects("killed", &edits("killed", "0.1", "5.3500000000000005")),
        Vec::<String>::new()
    );
    assert_eq!(
        alone("killed", &edits("killed", "0.1", "5.350000000000001")),
        format!("{K} records no duration within its 0.1 s deadline: 5.350000000000001")
    );
    for (deadline, grace, seconds, above) in [
        ("1", "1.1", "7.15", "7.150000000000001"),
        ("3", "0.1", "8.15", "8.150000000000002"),
    ] {
        let edits = |seconds: &str| {
            format!(
                r#"[[["role", "cases", 0, "deadline"], {deadline}],
                    [["role", "cases", 0, "grace"], {grace}],
                    [["section", "cases", 0, "seconds"], {seconds}]]"#
            )
        };
        assert_eq!(defects("killed", &edits(seconds)), Vec::<String>::new());
        assert_eq!(
            alone("killed", &edits(above)),
            format!("{K} records no duration within its {deadline} s deadline: {above}")
        );
    }
}

/// An integer `seconds` meets the limit by exact value: 2**53 + 5 rounds to the limit 2**53 + 4 as a
/// double, but its exact integer value exceeds the limit.
#[test]
fn an_integer_duration_meets_the_limit_by_exact_value() {
    let edits = |deadline: &str, seconds: &str| {
        format!(
            r#"[[["role", "cases", 0, "deadline"], {deadline}],
                [["section", "cases", 0, "seconds"], {seconds}]]"#
        )
    };
    let deadline = "9007199254740992";
    assert_eq!(
        defects("pair", &edits(deadline, "9007199254740996")),
        Vec::<String>::new()
    );
    assert_eq!(
        alone("pair", &edits(deadline, "9007199254740997")),
        format!("{A} records no duration within its {deadline} s deadline: 9007199254740997")
    );
    assert_eq!(
        defects("pair", &edits("true", "6.05")),
        Vec::<String>::new()
    );
    assert_eq!(
        alone("pair", &edits("true", "6.06")),
        format!("{A} records no duration within its True s deadline: 6.06")
    );
}

/// The checker reads `summary` items only when `exit` is 0 and `executed` equals `expected`, so a
/// summary item that faults when read yields the exit's sentence where either differs.
#[test]
fn the_summary_is_read_behind_the_exit_and_the_count() {
    for (member, value, exit) in [("executed", "2", "0"), ("exit", "1", "1")] {
        let edits = format!(
            r#"[[["section", "cases", 0, "{member}"], {value}],
                [["section", "cases", 0, "summary"], [5]]]"#
        );
        assert_eq!(alone("pair", &edits), format!("{A} exited {exit} with [5]"));
    }
    assert_eq!(
        fault("pair", r#"[[["section", "cases", 0, "summary"], [5]]]"#),
        "the recorded `summary` item: an integer stands where a string is read"
    );
    assert_eq!(
        alone(
            "killed",
            r#"[[["section", "cases", 0, "exit"], 0], [["section", "cases", 0, "executed"], 1],
                [["section", "cases", 0, "summary"], [5]]]"#
        ),
        format!("{K} was not killed at its declared point; exit 0")
    );
}

#[test]
fn a_case_closed_on_a_sigterm_is_the_defect() {
    assert_eq!(
        alone("pair", r#"[[["section", "cases", 0, "closed"], true]]"#),
        format!("{A} closed on a SIGTERM; its run was cut short")
    );
    assert_eq!(
        defects("pair", r#"[[["section", "cases", 0, "closed"], 0]]"#),
        Vec::<String>::new()
    );
}

/// The lane's kill names the case it killed, so a `killed` that names another case, or none,
/// is no kill of the declared case: a pass that compares the name only where the kill holds
/// one takes a kill without it.
#[test]
fn a_killed_role_without_its_kill_is_the_defect() {
    let head = object(RECORDED.get("recorded").expect("the document's head"));
    let stated = object(head.get("in_source").expect("the head's in_source"));
    assert!(
        stated.get("a killed that holds ended").is_some(),
        "the head states the rule on `ended`, which no recorded row decides"
    );
    for (edits, exit) in [
        (r#"[[["section", "cases", 0, "exit"], -15]]"#, "-15"),
        (r#"[[["section", "cases", 0, "exit"]]]"#, "None"),
        (
            r#"[[["section", "cases", 0, "killed", "kind"], "exited"]]"#,
            "-9",
        ),
        (
            r#"[[["section", "cases", 0, "killed", "ordinal"], 1.0]]"#,
            "-9",
        ),
        (r#"[[["section", "cases", 0, "killed"], ["killed"]]]"#, "-9"),
        (
            r#"[[["section", "cases", 0, "killed", "ended"], -9]]"#,
            "-9",
        ),
        (
            r#"[[["section", "cases", 0, "killed", "case"], "another::case"]]"#,
            "-9",
        ),
        (r#"[[["section", "cases", 0, "killed", "case"]]]"#, "-9"),
    ] {
        assert_eq!(
            alone("killed", edits),
            format!("{K} was not killed at its declared point; exit {exit}")
        );
    }
}

#[test]
fn each_part_of_a_passing_run_fails_alone() {
    let failing = "running 1 test\\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.01s\\n";
    for (edits, exit, summary) in [
        (
            r#"[[["section", "cases", 0, "exit"], 1]]"#.to_owned(),
            "1",
            SUMMARY.to_owned(),
        ),
        (
            r#"[[["section", "cases", 0, "executed"], 2]]"#.to_owned(),
            "0",
            SUMMARY.to_owned(),
        ),
        (
            format!(r#"[[["section", "cases", 0, "summary", 0], "{failing}"]]"#),
            "0",
            format!("['{failing}']"),
        ),
    ] {
        assert_eq!(
            alone("pair", &edits),
            format!("{A} exited {exit} with {summary}")
        );
    }
}

#[test]
fn descendants_left_running_are_the_defect() {
    assert_eq!(
        alone("pair", r#"[[["section", "cases", 0, "descendants"], []]]"#),
        format!("{A} left descendants running")
    );
}

#[test]
fn containment_or_custody_is_the_defect() {
    for member in ["containment", "custody"] {
        let edits = format!(r#"[[["section", "cases", 0, "{member}"], null]]"#);
        assert_eq!(
            alone("pair", &edits),
            format!("{A} asked for containment or holds custody")
        );
    }
}

#[test]
fn a_case_without_witness_counts_is_the_defect() {
    assert_eq!(
        alone(
            "pair",
            r#"[[["section", "cases", 0, "witness_counts"], ["bound"]]]"#
        ),
        format!("{A} records no witness_counts")
    );
}

#[test]
fn a_witness_without_a_positive_integer_count_is_the_defect() {
    for count in ["0", "true", "2.0", "-1", "null"] {
        let edits = format!(r#"[[["section", "cases", 0, "witness_counts", "bound"], {count}]]"#);
        assert_eq!(
            alone("pair", &edits),
            format!("{A} lacks witnesses ['bound']"),
            "{count}"
        );
    }
}

#[test]
fn missing_witnesses_other_than_an_empty_array_are_the_defect() {
    for (missing, written) in [
        (r#"["bound"]"#, "['bound']"),
        ("{}", "{}"),
        ("null", "None"),
    ] {
        let edits = format!(r#"[[["section", "cases", 0, "missing_witnesses"], {missing}]]"#);
        assert_eq!(
            alone("pair", &edits),
            format!("{A} lacks witnesses {written}")
        );
    }
}

/// Each edit reaches a state that yields no defect: `false` equals 0, -9.0 equals -9 and 1.0 equals 1.
#[test]
fn the_states_that_hold_no_reason_yield_no_defect() {
    for (base, edits) in [
        ("pair", r#"[[["section", "cases", 0, "exit"], false]]"#),
        ("killed", r#"[[["section", "cases", 0, "exit"], -9.0]]"#),
        ("pair", r#"[[["section", "cases", 0, "executed"], 1.0]]"#),
        ("pair", r#"[[["section", "build_environment"], {}]]"#),
        (
            "ready",
            r#"[[["role", "after"]], [["section", "cases", 0, "ack"]]]"#,
        ),
        (
            "pair",
            r#"[[["role", "cases", 0, "inputs"], []], [["section", "cases", 0, "inputs"], {}], [["section", "cases", 0, "mappings"]]]"#,
        ),
    ] {
        assert_eq!(defects(base, edits), Vec::<String>::new(), "{base} {edits}");
    }
}

#[test]
fn the_first_cases_defects_come_first() {
    assert_eq!(
        defects(
            "pair",
            r#"[[["section", "cases", 0, "missing_witnesses"], ["bound"]],
                [["section", "cases", 1, "command"], []]]"#
        ),
        [
            format!("{A} lacks witnesses ['bound']"),
            format!(
                "{B} records a command other than the exact-ID run of the recorded executable: []"
            ),
        ]
    );
}

/// A declared case past the receipt's recorded cases reads an empty object, so each value it writes is
/// `None`.
#[test]
fn a_case_the_receipt_lacks_yields_its_defects_with_none() {
    assert_eq!(
        defects("pair", r#"[[["section", "cases", 1]]]"#),
        [
            format!(
                "{B} records a command other than the exact-ID run of the recorded executable: None"
            ),
            format!("{B} records inputs that are not an environment of strings: None"),
            format!("{B} records no duration within its 20 s deadline: None"),
            format!("{B} exited None with None"),
            format!("{B} records no witness_counts"),
            format!("{B} lacks witnesses None"),
        ]
    );
}

#[test]
fn a_fault_behind_an_earlier_defect_is_the_result() {
    let edits = r#"[[["section", "episode"], ""], [["role", "cases", 0, "deadline"]]]"#;
    assert_eq!(
        fault("pair", edits),
        "the declared case holds no `deadline`"
    );
    assert_eq!(
        alone("pair", r#"[[["section", "episode"], ""]]"#),
        "the receipt names no episode or revision"
    );
}

fn passing(text: &str) -> String {
    format!(
        "running 1 test\ntest {A} ... ok\n{text}\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.01s\n"
    )
}

fn summary_of(items: Vec<Value>, expected: &str) -> Result<bool, Text> {
    let mut entry = Object::new();
    entry.insert("summary", Value::Array(items));
    let case = object(&value(&format!(
        r#"{{"id": "{A}", "expected": {expected}}}"#
    )))
    .clone();
    passing_summary(&entry, &case)
}

fn run(text: &str) -> Value {
    Value::String(Text::from(text))
}

#[test]
fn a_passing_summary_is_one_text_of_one_passing_line_counting_the_expected_tests() {
    let line = passing("");
    assert_eq!(summary_of(vec![run(&line)], "1"), Ok(true));
    assert_eq!(summary_of(vec![run(&line)], "1.0"), Ok(true));
    for (items, expected) in [
        (vec![run(&line), run(&line)], "1"),
        (vec![run(&format!("{line}{line}"))], "1"),
        (vec![run(&line)], "2"),
        (
            vec![run(&line.replace(
                "ok. 1 passed; 0 failed",
                "FAILED. 0 passed; 1 failed",
            ))],
            "1",
        ),
        (vec![run(&format!("Killed\n{line}"))], "1"),
        (vec![run("running 1 test\n")], "1"),
        (vec![], "1"),
    ] {
        assert_eq!(summary_of(items.clone(), expected), Ok(false), "{items:?}");
    }
    let mut entry = Object::new();
    entry.insert("summary", run(&line));
    let case = object(&value(r#"{"expected": 1}"#)).clone();
    assert_eq!(passing_summary(&entry, &case), Ok(false));
    let failed = line.replace("ok. 1 passed; 0 failed", "FAILED. 0 passed; 1 failed");
    for text in [failed, format!("{line}{line}")] {
        entry.insert("summary", Value::Array(vec![run(&text)]));
        assert_eq!(passing_summary(&entry, &Object::new()), Ok(false), "{text}");
    }
}

/// The parse refuses a text that holds a lone surrogate, so a passing line beside one is no passing
/// summary.
#[test]
fn a_lone_surrogate_beside_a_passing_line_is_no_passing_summary() {
    let surrogate = Text::from_code_points([0xdcff]).expect("U+DCFF is a code point");
    let mut text = Text::from(passing("").as_str());
    text.push_text(&surrogate);
    assert_eq!(summary_of(vec![Value::String(text)], "1"), Ok(false));
    assert_eq!(summary_of(vec![run(&passing(""))], "1"), Ok(true));
}

/// The parse stops at its first refused line, so a lone surrogate ahead of a count past 4,300 digits
/// yields no passing summary, and the same lines in the other order yield the count's fault.
#[test]
fn a_lone_surrogate_ahead_of_a_count_past_the_digit_bound_is_no_passing_summary() {
    let mut surrogate = Text::from_code_points([0xdcff]).expect("U+DCFF is a code point");
    surrogate.push_text(&Text::from("\n"));
    let long = passing("").replace("1 passed", &format!("{} passed", "1".repeat(4301)));
    let mut first = surrogate.clone();
    first.push_text(&Text::from(long.as_str()));
    assert_eq!(
        summary_of(vec![Value::String(first.clone())], "1"),
        Ok(false)
    );
    let path = value(r#"["section", "cases", 0, "summary"]"#);
    let edits = [Value::Array(vec![
        path.clone(),
        Value::Array(vec![Value::String(first)]),
    ])];
    let found = judged(&edited("pair", &edits)).expect("a list of defects");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0]
            .to_string()
            .starts_with(&format!("{A} exited 0 with ")),
        "{found:?}"
    );
    let mut last = Text::from(long.as_str());
    last.push_text(&surrogate);
    assert_eq!(
        summary_of(vec![Value::String(last.clone())], "1"),
        Err(parse_fault(&long))
    );
    let edits = [Value::Array(vec![
        path,
        Value::Array(vec![Value::String(last)]),
    ])];
    assert_eq!(judged(&edited("pair", &edits)), Err(parse_fault(&long)));
}

#[test]
fn a_sum_of_counts_past_the_digit_bound_is_the_fault() {
    let nines = "9".repeat(4300);
    let line = format!(
        "test result: ok. {nines} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
    );
    let fault = summary_of(vec![run(&format!("{line}{line}"))], "1").expect_err("the sum faults");
    assert_eq!(fault, parse_fault(&format!("{line}{line}")));
    assert!(fault.to_string().contains("passed"), "{fault}");
    assert_eq!(summary_of(vec![run(&line)], "1"), Ok(false));
    let path = value(r#"["section", "cases", 0, "summary"]"#);
    let edits = [
        value(r#"[["section", "episode"], ""]"#),
        Value::Array(vec![
            path,
            Value::Array(vec![run(&format!("{line}{line}"))]),
        ]),
    ];
    assert_eq!(judged(&edited("pair", &edits)), Err(fault));
}

#[test]
fn a_count_past_the_digit_bound_under_a_named_target_is_its_fault() {
    let ones = "1".repeat(4301);
    let text = format!(
        "{}   Doc-tests other\n\nrunning 1 test\ntest result: FAILED. 0 passed; {ones} failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
        passing("")
    );
    let fault = summary_of(vec![run(&text)], "1").expect_err("the count faults");
    assert_eq!(fault, parse_fault(&text));
    assert!(fault.to_string().contains("failed"), "{fault}");
    assert!(!fault.to_string().contains("<listing>"), "{fault}");
    let path = value(r#"["section", "cases", 0, "summary"]"#);
    let edits = [Value::Array(vec![path, Value::Array(vec![run(&text)])])];
    assert_eq!(judged(&edited("pair", &edits)), Err(fault));
}

fn parse_fault(text: &str) -> Text {
    match crate::selector::parse_summaries(&Text::from(text)) {
        Err(crate::selector::Error::Fault(fault)) => fault,
        _ => panic!("the parse faults on {text}"),
    }
}

#[test]
fn a_summary_item_that_is_no_text_or_a_count_past_the_bound_is_a_fault() {
    for item in [Value::Integer(5_u64.into()), Value::Null] {
        let fault = summary_of(vec![item], "1").expect_err("an item that is no text");
        assert!(
            fault.to_string().contains(" stands where a string is read"),
            "{fault}"
        );
    }
    let long = passing("").replace("1 passed", &format!("{} passed", "1".repeat(4301)));
    assert_eq!(summary_of(vec![run(&long)], "1"), Err(parse_fault(&long)));
    let path = value(r#"["section", "cases", 0, "summary"]"#);
    let edits = [Value::Array(vec![path, Value::Array(vec![run(&long)])])];
    assert_eq!(judged(&edited("pair", &edits)), Err(parse_fault(&long)));
    let mut entry = Object::new();
    entry.insert("summary", run(&passing("")));
    assert_eq!(passing_summary(&entry, &Object::new()), Ok(false));
    entry.insert("summary", Value::Array(vec![run(&passing(""))]));
    assert_eq!(
        passing_summary(&entry, &Object::new()).map_err(|fault| fault.to_string()),
        Err("the declared case holds no `expected`".to_owned())
    );
}

fn sites(base: &str, faulting: &[(&str, &str)], passing: &[&str]) {
    for (edits, at) in faulting {
        let found = fault(base, edits);
        assert!(
            found.starts_with(at) && !found.contains("Error"),
            "{edits}: {found}"
        );
    }
    for edits in passing {
        assert!(outcome(base, edits).is_ok(), "{edits}");
    }
}

#[test]
fn platforms_that_cannot_be_read_for_the_row_are_a_fault() {
    sites(
        "pair",
        &[
            (
                r#"[[["platforms"], 5]]"#,
                "the manifest's `platforms`: an integer",
            ),
            (
                r#"[[["platforms"], true]]"#,
                "the manifest's `platforms`: a boolean",
            ),
            (
                r#"[[["platforms"], 1.5]]"#,
                "the manifest's `platforms`: a float",
            ),
            (
                r#"[[["platforms"], null]]"#,
                "the manifest's `platforms`: null",
            ),
            (
                r#"[[["platforms"], "rq"]]"#,
                "the manifest's `platforms`: a string",
            ),
            (
                r#"[[["platforms"], ["r"]]]"#,
                "the manifest's `platforms`: an array",
            ),
            (
                r#"[[["platforms"], "abc"], [["section", "platform"]]]"#,
                "the row name of the receipt's `platform`: null",
            ),
            (
                r#"[[["platforms"], [null]], [["section", "platform"]]]"#,
                "the manifest's `platforms`: an array",
            ),
            (
                r#"[[["platforms", "r"], 5]]"#,
                "the manifest's platform row: an integer",
            ),
            (
                r#"[[["platforms", "r"], []]]"#,
                "the manifest's platform row: an array",
            ),
        ],
        &[
            r#"[[["platforms"], {}]]"#,
            r#"[[["platforms"], "abc"]]"#,
            r#"[[["platforms"], ["q"]]]"#,
            r#"[[["platforms"], []], [["section", "platform"]]]"#,
        ],
    );
}

#[test]
fn a_truthy_executable_that_is_no_object_is_a_fault() {
    sites(
        "pair",
        &[
            (
                r#"[[["section", "executable"], ["x"]]]"#,
                "the receipt's `executable`: an array",
            ),
            (
                r#"[[["section", "executable"], "x"]]"#,
                "the receipt's `executable`: a string",
            ),
            (
                r#"[[["section", "executable"], 5]]"#,
                "the receipt's `executable`: an integer",
            ),
        ],
        &[
            r#"[[["section", "executable"], null]]"#,
            r#"[[["section", "executable"], ""]]"#,
            r#"[[["section", "executable"], []]]"#,
        ],
    );
}

#[test]
fn recorded_cases_that_cannot_be_read_are_a_fault() {
    sites(
        "pair",
        &[
            (
                r#"[[["section", "cases"], 5]]"#,
                "the receipt's `cases`: an integer",
            ),
            (
                r#"[[["section", "cases"], true]]"#,
                "the receipt's `cases`: a boolean",
            ),
            (
                r#"[[["section", "cases", 0, "inputs"], 5]]"#,
                "a recorded case's `inputs`: an integer",
            ),
            (
                r#"[[["section", "cases"], null]]"#,
                "the receipt's `cases`: null",
            ),
            (
                r#"[[["section", "cases"], "ab"]]"#,
                "a recorded case: a string",
            ),
            (
                r#"[[["section", "cases"], {"a": 1}]]"#,
                "the receipt's `cases` holds no `0`",
            ),
            (
                r#"[[["section", "cases", 0], 5]]"#,
                "a recorded case: an integer",
            ),
            (
                r#"[[["section", "cases", 0, "inputs"], ["KESTRIKE_MAPPINGS"]]]"#,
                "a recorded case's `inputs`: an array",
            ),
            (
                r#"[[["section", "cases", 0, "inputs"], "x"]]"#,
                "a recorded case's `inputs`: a string",
            ),
            (
                r#"[[["section", "cases", 0, "inputs"], true]]"#,
                "a recorded case's `inputs`: a boolean",
            ),
        ],
        &[
            r#"[[["section", "cases"], ""]]"#,
            r#"[[["section", "cases"], {}]]"#,
            r#"[[["section", "cases"]]]"#,
            r#"[[["section", "cases", 2], 5]]"#,
            r#"[[["section", "cases", 0, "inputs"], []]]"#,
            r#"[[["section", "cases", 0, "inputs"], 0]]"#,
        ],
    );
}

#[test]
fn declared_cases_that_cannot_be_read_are_a_fault() {
    sites(
        "pair",
        &[
            (r#"[[["role", "cases"]]]"#, "the role holds no `cases`"),
            (
                r#"[[["role", "cases"], 5]]"#,
                "the role's `cases`: an integer",
            ),
            (
                r#"[[["role", "cases"], ["x"]]]"#,
                "a declared case: a string",
            ),
            (
                r#"[[["role", "cases"], {"a": {}}]]"#,
                "a declared case: a string",
            ),
            (
                r#"[[["role", "cases", 0, "id"]]]"#,
                "the declared case holds no `id`",
            ),
        ],
        &[
            r#"[[["role", "cases"], []]]"#,
            r#"[[["role", "cases"], ""]]"#,
            r#"[[["role", "cases", 0, "id"], 7]]"#,
        ],
    );
}

#[test]
fn declared_inputs_that_cannot_be_read_are_a_fault() {
    sites(
        "pair",
        &[
            (
                r#"[[["role", "cases", 0, "inputs"]]]"#,
                "the declared case holds no `inputs`",
            ),
            (
                r#"[[["role", "cases", 0, "inputs"], 5]]"#,
                "the declared case's `inputs`: an integer",
            ),
            (
                r#"[[["role", "cases", 0, "inputs"], [["KESTRIKE_MAPPINGS"]]]]"#,
                "the declared case's `inputs`: an array",
            ),
            (
                r#"[[["role", "cases", 0, "inputs"], [{"a": 1}]]]"#,
                "the declared case's `inputs`: an object",
            ),
        ],
        &[
            r#"[[["role", "cases", 0, "inputs"], "KESTRIKE_MAPPINGS"]]"#,
            r#"[[["role", "cases", 1, "inputs"], ""]]"#,
            r#"[[["role", "cases", 1, "inputs"], {}]]"#,
        ],
    );
}

/// A boolean deadline adds as 0 or 1, and an integer adds as a double where one holds it.
#[test]
fn a_deadline_or_grace_that_is_no_number_is_a_fault() {
    let huge = format!("1{}", "0".repeat(400));
    let large = format!("1{}", "0".repeat(300));
    let deadline = |value: &str| format!(r#"[[["role", "cases", 0, "deadline"], {value}]]"#);
    let at = "the declared case's `deadline`: ";
    let named = |kind: &str| format!("{at}{kind}");
    sites(
        "pair",
        &[
            (
                r#"[[["role", "cases", 0, "deadline"]]]"#,
                "the declared case holds no `deadline`",
            ),
            (&deadline("\"20\""), &named("a string")),
            (&deadline("null"), &named("null")),
            (&deadline("[]"), &named("an array")),
            (&deadline(&huge), &named("an integer too large for a float")),
        ],
        &[&deadline("true"), &deadline("20.0"), &deadline(&large)],
    );
    assert_eq!(defects("pair", &deadline("true")), Vec::<String>::new());
    let grace = |value: &str| format!(r#"[[["role", "cases", 0, "grace"], {value}]]"#);
    sites(
        "killed",
        &[
            (
                r#"[[["role", "cases", 0, "grace"]]]"#,
                "the declared case holds no `grace`",
            ),
            (&grace("\"1\""), "the declared case's `grace`: a string"),
            (&grace("null"), "the declared case's `grace`: null"),
        ],
        &[&grace("true"), &grace("0")],
    );
    assert_eq!(defects("pair", &grace("\"x\"")), Vec::<String>::new());
    let killed = r#"[[["role", "kill"], {}], [["role", "cases", 0, "grace"], "x"]]"#;
    assert_eq!(
        fault("pair", killed),
        "the declared case's `grace`: a string stands where a number is added"
    );
}

#[test]
fn an_absent_expected_behind_an_exit_of_zero_is_a_fault() {
    sites(
        "pair",
        &[(
            r#"[[["role", "cases", 0, "expected"]]]"#,
            "the declared case holds no `expected`",
        )],
        &[r#"[[["role", "cases", 0, "expected"]], [["section", "cases", 0, "exit"], 1]]"#],
    );
}

#[test]
fn witnesses_beside_an_object_of_counts_that_cannot_be_read_are_a_fault() {
    sites(
        "pair",
        &[
            (
                r#"[[["role", "cases", 0, "witnesses"]]]"#,
                "the declared case holds no `witnesses`",
            ),
            (
                r#"[[["role", "cases", 0, "witnesses"], 5]]"#,
                "the declared case's `witnesses`: an integer",
            ),
            (
                r#"[[["role", "cases", 0, "witnesses"], [["bound"]]]]"#,
                "the declared case's `witnesses`: an array",
            ),
            (
                r#"[[["role", "cases", 0, "witnesses"], [{"a": 1}]]]"#,
                "the declared case's `witnesses`: an object",
            ),
        ],
        &[
            r#"[[["role", "cases", 0, "witnesses"], "bound"]]"#,
            r#"[[["role", "cases", 0, "witnesses"], {"bound": 1}]]"#,
            r#"[[["role", "cases", 0, "witnesses"]], [["section", "cases", 0, "witness_counts"]]]"#,
        ],
    );
}

#[test]
fn a_fault_of_a_rule_the_pass_calls_is_the_result() {
    sites(
        "killed",
        &[
            (r#"[[["role", "env"], []]]"#, "the role's `env`: an array"),
            (r#"[[["role", "env"], null]]"#, "the role's `env`: null"),
        ],
        &[r#"[[["role", "env"]]]"#],
    );
    sites(
        "pair",
        &[
            (
                r#"[[["section", "cases", 0, "inputs"], {}],
                    [["section", "cases", 0, "mappings"], {"sha256": "x"}]]"#,
                "the recorded mappings holds no `path`",
            ),
            (
                r#"[[["section", "cases", 0, "inputs"], {"KESTRIKE_RELEASE_STATE_DIR": 5}]]"#,
                "the input `KESTRIKE_RELEASE_STATE_DIR`: an integer",
            ),
            (
                r#"[[["platforms", "r", "supported"], false], [["platforms", "r", "envelope"], 5]]"#,
                "the platform row's `envelope`: an integer",
            ),
            (
                r#"[[["platforms", "r", "supported"]]]"#,
                "the platform row holds no `supported`",
            ),
            (
                r#"[[["platforms", "r", "machine"]]]"#,
                "the platform row holds no `machine`",
            ),
            (
                r#"[[["section", "cases", 0, "summary"], [5]]]"#,
                "the recorded `summary` item: an integer",
            ),
        ],
        &[
            r#"[[["section", "cases", 0, "inputs"], {}],
                [["section", "cases", 0, "mappings", "path"], null]]"#,
            r#"[[["platforms", "r", "supported"], false]]"#,
            r#"[[["section", "cases", 0, "summary"], []]]"#,
        ],
    );
    sites(
        "ready",
        &[
            (
                r#"[[["platforms", "r", "envelope"], "x"]]"#,
                "the platform row's `envelope`: a string stands where an object is read by key",
            ),
            (
                r#"[[["platforms", "r", "envelope"], ["fp"]]]"#,
                "the platform row's `envelope`: an array stands where an object is read by key",
            ),
            (
                r#"[[["platforms", "r", "envelope", "cpu_features"], 5]]"#,
                "the envelope's `cpu_features`: an integer stands where items are read",
            ),
            (
                r#"[[["platforms", "r", "envelope", "cpu_features"], [["x"]]]]"#,
                "the envelope's `cpu_features`: an array stands where a key or a set member is read",
            ),
        ],
        &[
            r#"[[["platforms", "r", "envelope"], null]]"#,
            r#"[[["platforms", "r", "envelope", "cpu_features"], ["fp"]]]"#,
        ],
    );
    sites(
        "pair",
        &[
            (
                r#"[[["platforms", "r", "supported"], false],
                    [["platforms", "r", "envelope", "devices"], 5]]"#,
                "the envelope's `devices`: an integer stands where items are read",
            ),
            (
                r#"[[["platforms", "r", "supported"], false],
                    [["platforms", "r", "envelope", "devices"], ["0000:00:1f.0", 1]],
                    [["section", "cases", 0, "mappings", "functions"], ["0000:00:1f.0", "0000:00:02.0"]]]"#,
                "the envelope's `devices`: '0000:00:1f.0' and 1 stand where items are sorted",
            ),
        ],
        &[
            r#"[[["platforms", "r", "supported"], false],
                [["platforms", "r", "envelope", "devices"], ["0000:00:1f.0", 1]]]"#,
            r#"[[["platforms", "r", "supported"], false],
                [["platforms", "r", "envelope", "devices"], ["a", "0000:00:1f.0"]],
                [["section", "cases", 0, "mappings", "functions"], ["0000:00:1f.0", "0000:00:02.0"]]]"#,
        ],
    );
}

#[test]
fn a_null_command_head_meets_an_absent_executable_path() {
    let absent = r#"[["section", "executable", "path"]]"#;
    let found = defects("pair", &format!("[{absent}]"));
    assert_eq!(found.len(), 2, "{found:?}");
    for (defect, id) in found.iter().zip([A, B]) {
        assert!(
            defect.starts_with(&format!(
                "{id} records a command other than the exact-ID run of the recorded executable: "
            )),
            "{defect}"
        );
    }
    assert_eq!(
        defects(
            "pair",
            &format!(
                r#"[{absent}, [["section", "cases", 0, "command", 0], null],
                    [["section", "cases", 1, "command", 0], null]]"#
            )
        ),
        Vec::<String>::new()
    );
}
