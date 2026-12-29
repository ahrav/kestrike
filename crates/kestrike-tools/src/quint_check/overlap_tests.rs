//! `overlap_recorded.json` records the overlap family's cases from its Python module and, for each case,
//! its argv and each input text's file name and SHA-256 digest.
//! Each scan row stores the model edits and the expected `check_model` result (`ok` or the error text).
#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::super::case_tests::{array, object, text};
use super::super::forms_tests::{probe_unbound_argv, probe_unbound_replay};
use super::super::recorded_tests::{self, control};
use super::super::{Command, DISPATCH, Dispatch, mint};
use super::*;
use crate::json::Value;
use crate::red_green::tree::blob_id;

const RECORD: &str = "overlap-former-owner-window-bounds-admission-model";
const DOCUMENT: &str = include_str!("overlap_recorded.json");

fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, member).unwrap()
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn model() -> String {
    crate::text::newlines(include_str!("../../../../quint/overlap.qnt").into())
}

static ALL: LazyLock<Vec<Case>> = LazyLock::new(|| DISPATCH.cases(&source()).unwrap());

static CASES: LazyLock<Vec<Case>> = LazyLock::new(|| {
    let cases: Vec<_> = ALL
        .iter()
        .filter(|c| c.fields().family == "overlap")
        .cloned()
        .collect();
    assert_eq!(cases, super::cases(Some(&model())).unwrap());
    cases
});

fn named(name: &str) -> &'static Case {
    CASES.iter().find(|c| c.fields().name == name).unwrap()
}

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, "overlap", 61);
}

#[test]
fn each_argv_takes_the_given_executable_directory_and_port() {
    probe_unbound_argv(DOCUMENT, "overlap");
}

#[test]
fn each_case_of_the_hold_is_its_unlocked_twin_under_w_and_each_plant_edits_the_target_s_search() {
    let held: Vec<&Case> = CASES
        .iter()
        .filter(|case| case.fields().name.starts_with("overlap-W-"))
        .collect();
    assert_eq!(held.len(), 20);
    let mut planted = Vec::new();
    for case in held {
        let name = &case.fields().name;
        let twin = match name.split_once("-mutant-") {
            Some((_, rest)) => {
                let (plant, target) = rest.split_once('-').unwrap();
                let mutations = &case.fields().mutations;
                planted.push((plant.to_owned(), target.to_owned(), mutations.clone()));
                edit(named(&format!("overlap-W-{target}")), |f| {
                    f.name.clone_from(name);
                    f.expected = Expected::Violation;
                    f.after = once(Expected::Violation);
                    f.mutations.clone_from(mutations);
                })
            }
            None => {
                let unlocked = match name.as_str() {
                    "overlap-W-reach-witnessAckBesideF" => "overlap-U-reach-witnessAck".into(),
                    name => name.replace("overlap-W-", "overlap-U-"),
                };
                edit(named(&unlocked), |f| {
                    f.name.clone_from(name);
                    f.settings.insert("CONFIG".into(), "\"W\"".into());
                    if unlocked.ends_with("-H3") || unlocked.ends_with("-H4") {
                        assert_eq!(f.expected, Expected::Violation, "{unlocked}");
                        f.expected = Expected::Ok;
                        f.after = None;
                    }
                    if unlocked.ends_with("witnessAck") {
                        let beside = "\"witnessAckBesideF\"";
                        f.settings.insert("WATCH".into(), beside.into());
                        f.extra = "  val unreached = not(witnessAckBesideF)\n".into();
                    }
                })
            }
        };
        assert_eq!(case, &twin, "{name}");
    }
    let edits = |old: &str, new: &str| vec![(old.to_owned(), new.to_owned())];
    let crossing = r#"closed: if (CONFIG == "W") s.clock + HOLD else NONE"#;
    let last = "closed: if (m.closed == NONE) now else later(m.closed, now),";
    let short = ("pure val HOLD = DELTA\n", "pure val HOLD = DELTA - 2\n");
    let naming = r#"val stepped = if (r.result == "naming") refresh(m, r.sentAt)"#;
    let any =
        r#"val stepped = if (r.result == "naming" or r.result == "other") refresh(m, r.sentAt)"#;
    let rows = [
        ("noHold", "H3", edits(crossing, "closed: NONE")),
        ("noHold", "H4", edits(crossing, "closed: NONE")),
        ("shortHold", "H3", edits(short.0, short.1)),
        ("failedReadReplaces", "H3", edits(last, "closed: now,")),
        ("anyRecord", "H3", edits(naming, any)),
    ];
    let rows = rows.map(|(plant, target, edits)| (plant.to_owned(), target.to_owned(), edits));
    assert_eq!(planted, rows);
}

#[test]
fn an_ordinary_replay_reads_the_model() {
    probe_unbound_replay("overlap");
}

/// `quint/overlap.qnt` at the blob that the recording's `other_blobs` names: the model each scan row edits.
const SCANNED: &str = include_str!("overlap_scanned.qnt");

const SCANNED_BOTH: &[(&str, Expected)] = &[
    ("H1", Expected::Ok),
    ("H2", Expected::Ok),
    ("H3", Expected::Violation),
    ("H4", Expected::Violation),
];

/// The tables the scan rows were recorded under.
#[rustfmt::skip]
const SCANNED_TABLES: Tables<'static> = Tables {
    configs: &["L", "D", "U"],
    targets: &[("L", &[("H1", Expected::Ok)]), ("D", SCANNED_BOTH), ("U", SCANNED_BOTH)],
    shortest: &[("D-H3", 8), ("D-H4", 9), ("U-H3", 6), ("U-H4", 7)],
    controls: &["witnessHitInWindow", "witnessClosedByFailedRead", "witnessAnswerAfterCommit", "witnessLandedAfterEnd",
                "witnessLateDelivery", "witnessPastNaming", "witnessPastCommit"],
    owed: &[("L", &["witnessAckAfterRelease", "witnessLockBarsN"]),
            ("D", &["witnessAckAfterRelease", "witnessLockBarsN", "witnessNamingAfterCommit"]),
            ("U", &["witnessAck", "witnessLiveStall", "witnessNamingAfterCommit"])],
};

fn edited(edits: &[(&str, &str)]) -> String {
    let mut text = crate::text::newlines(SCANNED.into());
    for (old, new) in edits {
        assert_eq!(text.matches(old).count(), 1, "{old}");
        text = text.replace(old, new);
    }
    text
}

fn scan_rows(range: std::ops::Range<usize>) {
    let rows = rows("scans");
    assert_eq!(rows.len(), 38);
    for row in &rows[range] {
        let row = object(row);
        let edits: Vec<(&str, &str)> = array(row.get("edits").unwrap())
            .iter()
            .map(|pair| {
                let [old, new] = array(pair) else {
                    panic!("an edit is a pair")
                };
                (text(old), text(new))
            })
            .collect();
        let result = check_model(&edited(&edits), &SCANNED_TABLES)
            .map_or_else(|e| e.to_string(), |()| "ok".into());
        assert_eq!(result, text(row.get("result").unwrap()), "{edits:?}");
    }
}

#[test]
fn the_scan_rows_edit_the_model_of_the_recorded_blob_whatever_the_tree_s_model_holds() {
    let document = crate::json::parse_unique(DOCUMENT).unwrap();
    let head = object(object(&document).get("recorded").unwrap());
    let scanned = object(head.get("other_blobs").unwrap());
    let id = text(scanned.get("quint/overlap.qnt").unwrap());
    assert_eq!(blob_id::<sha1::Sha1>(SCANNED.as_bytes()), id);
    assert_eq!(check_model(&edited(&[]), &SCANNED_TABLES), Ok(()));
}

#[test]
fn a_string_that_holds_a_backslash_ends_at_its_next_double_quote() {
    scan_rows(0..2);
}

#[test]
fn blanks_or_a_comment_between_the_tokens_of_a_recorder_and_behind_val_are_read() {
    scan_rows(2..4);
}

#[test]
fn a_witness_with_a_type_annotation_stands_in_the_roster() {
    scan_rows(4..5);
}

#[test]
fn a_witness_stands_in_the_roster_wherever_its_line_holds_it_and_as_a_def() {
    scan_rows(5..21);
}

#[test]
fn a_string_is_inert_and_a_recorder_or_a_witness_keeps_its_place_in_another_form() {
    scan_rows(21..28);
}

#[test]
fn a_recorder_outside_the_code_or_in_a_form_the_scan_cannot_read_is_refused() {
    scan_rows(28..38);
}

#[test]
fn a_shortest_table_whose_keys_differ_from_the_reached_targets_refuses_the_model() {
    let rows = rows("tables");
    let [row] = &rows[..] else {
        panic!("one made table")
    };
    let row = object(row);
    let made: Vec<(&str, u64)> = object(row.get("shortest").unwrap())
        .iter()
        .map(|(key, v)| (key.to_str().unwrap(), python::repr(v).parse().unwrap()))
        .collect();
    let less: BTreeMap<&str, u64> = SCANNED_TABLES
        .shortest
        .iter()
        .copied()
        .filter(|&(key, _)| key != "U-H4")
        .collect();
    assert_eq!(made.iter().copied().collect::<BTreeMap<_, _>>(), less);
    let tables = Tables {
        shortest: &made,
        ..SCANNED_TABLES
    };
    let result = check_model(&edited(&[]), &tables).unwrap_err().to_string();
    assert_eq!(result, text(row.get("result").unwrap()));
    let more: Vec<(&str, u64)> = SCANNED_TABLES
        .shortest
        .iter()
        .copied()
        .chain([("L-H1", 5)])
        .collect();
    let tables = Tables {
        shortest: &more,
        ..SCANNED_TABLES
    };
    let mut keys: Vec<&str> = more.iter().map(|&(key, _)| key).collect();
    keys.sort_unstable();
    assert_eq!(keys.len(), SCANNED_TABLES.shortest.len() + 1);
    let listed: Vec<String> = keys.iter().map(|key| format!("'{key}'")).collect();
    assert_eq!(
        check_model(&edited(&[]), &tables).unwrap_err().to_string(),
        format!(
            "overlap: the shortest traces [{}] differ from the reached targets",
            listed.join(", ")
        )
    );
    check_model(&model(), &TABLES).unwrap();
}

#[test]
fn a_missing_row_of_a_table_refuses_the_model() {
    let refusal = "overlap: the tables hold no row L";
    let targets = Tables {
        targets: &TABLES.targets[1..],
        ..TABLES
    };
    assert_eq!(
        check_model(&model(), &targets).unwrap_err().to_string(),
        refusal
    );
    let owed = Tables {
        owed: &TABLES.owed[1..],
        ..TABLES
    };
    assert_eq!(check_model("\"", &owed).unwrap_err().to_string(), refusal);
}

#[test]
fn the_scan_reads_each_form_of_a_recorder_and_a_witness_and_refuses_the_others() {
    let refused = "overlap: line 1: a use of rec other than a call with one string literal";
    for text in [r#"rec("H1", x)"#, r#"rec("H1""#, r#""H1".rec("H2")"#] {
        assert_eq!(recorded(text).unwrap_err().to_string(), refused, "{text}");
    }
    assert_eq!(
        recorded("x\n#! rec").unwrap_err().to_string(),
        "overlap: line 2: a use of rec other than a call with one string literal"
    );
    assert_eq!(
        recorded("/* a\n b */\n\"").unwrap_err().to_string(),
        "overlap: line 3: an unclosed string or comment"
    );
    let set = |names: &[&str]| names.iter().map(|&n| n.to_owned()).collect::<BTreeSet<_>>();
    for (text, names, witnesses) in [
        (r#""H1".rec()"#, &["H1"][..], &[][..]),
        (
            "val { witnessA, witnessB } = s",
            &[],
            &["witnessA", "witnessB"],
        ),
        ("val y = witnessA", &[], &[]),
        ("val (witnessA) = witnessB", &[], &["witnessA"]),
        ("val (witnessA def foo witnessB)", &[], &["witnessA"]),
        ("/* rec\n */ rec(\"H1\")", &["H1"], &[]),
        ("#! rec\nrec(\"H1\")", &["H1"], &[]),
        ("a / b", &[], &[]),
        (
            "rec(\"H\u{0663}\") rec(\"H12\") rec(\"X1\") rec(\"H2\")",
            &["H2", "H\u{0663}"],
            &[],
        ),
    ] {
        assert_eq!(
            recorded(text).unwrap(),
            (set(names), set(witnesses)),
            "{text}"
        );
    }
}

#[test]
fn a_recipe_steps_an_overlap_case_under_the_recipe_and_a_verify_needs_an_invariant() {
    let quint = std::ffi::OsStr::new("quint");
    let directory = Path::new("/evidence");
    let directed = edit(named("overlap-L-H1"), |f| f.recipe = vec!["tick".into()]);
    let argv = DISPATCH
        .command(&directed, quint, directory, Some(9999), None)
        .unwrap();
    assert_eq!(argv[argv.len() - 2..], ["--step", "recipe"]);
    let instance = &DISPATCH.inputs(&directed, &source()).unwrap()[1].1;
    assert!(
        instance.ends_with("  action recipe = any {\n    all { turn == 0, tick },\n  }\n}\n"),
        "{instance}"
    );
    let bare = edit(named("overlap-L-H1"), |f| {
        f.invariant = None;
        f.temporal = Some("live".into());
    });
    assert_eq!(
        DISPATCH
            .command(&bare, quint, directory, Some(9999), None)
            .unwrap_err()
            .to_string(),
        "overlap-L-H1: the overlap command needs an invariant"
    );
}

#[test]
fn an_instance_binds_every_constant_in_declaration_order() {
    let case = edit(named("overlap-L-H1"), |f| {
        let mut settings = Settings::default();
        settings.insert("WATCH".into(), "\"H2\"".into());
        settings.insert("BOUND".into(), "7".into());
        f.settings = settings;
    });
    assert_eq!(
        DISPATCH.inputs(&case, &source()).unwrap()[1].1,
        "module overlapCase {\n  import overlap(BOUND = 7, CONFIG = \"L\", WATCH = \"H2\").* from \"./overlap\"\n}\n"
    );
}

#[test]
fn an_empty_or_unclosed_model_text_or_none_refuses_ahead_of_every_case() {
    let refusal = |text: &str| check_model(text, &TABLES).unwrap_err().to_string();
    assert_eq!(
        refusal(""),
        "overlap: the controls [] of the model differ from the declared ones"
    );
    for (text, line) in [("\"", 1), ("a\n\"b", 2), ("x /* y", 1), ("\n\n/*", 3)] {
        assert_eq!(
            refusal(text),
            format!("overlap: line {line}: an unclosed string or comment")
        );
    }
    let twice = "pure def rec(n: str): bool = true\npure def rec(n: str): bool = false\n";
    assert_eq!(
        refusal(twice),
        "overlap: line 2: a second definition of rec"
    );
    assert!(super::cases(Some("")).is_err());
    assert_eq!(
        super::cases(None).unwrap_err().to_string(),
        "overlap: the cases read the witnesses of overlap.qnt"
    );
    let root = crate::paths::tests::Scratch::new("overlap-entry");
    const BOTH: Dispatch = Dispatch(&[("mint", &mint::FAMILY), ("overlap", &FAMILY)]);
    std::fs::write(root.0.join("overlap.qnt"), "\"").unwrap();
    let entry = BOTH.cases(&root.0).unwrap_err().to_string();
    assert!(
        entry.starts_with(&format!("{}: ", root.0.join("mint.qnt").display())),
        "{entry}"
    );
    std::fs::remove_file(root.0.join("overlap.qnt")).unwrap();
    crate::quint_check::sweep_tests::restaged(&source(), "mint.qnt", &root.0).unwrap();
    let entry = BOTH.cases(&root.0).unwrap_err().to_string();
    assert!(
        entry.starts_with(&format!("{}: ", root.0.join("overlap.qnt").display())),
        "{entry}"
    );
    std::fs::write(root.0.join("overlap.qnt"), "\"").unwrap();
    assert_eq!(
        BOTH.cases(&root.0).unwrap_err().to_string(),
        "overlap: line 1: an unclosed string or comment"
    );
}

#[derive(Clone, Debug)]
struct Record {
    tests: Vec<String>,
    controls: Vec<(String, String)>,
}

fn strings(v: Option<&Value>) -> Option<Vec<String>> {
    let Value::Array(items) = v? else { return None };
    items
        .iter()
        .map(|v| match v {
            Value::String(t) => t.to_str().map(String::from),
            _ => None,
        })
        .collect()
}

fn record(catalog: &Value) -> Result<Record, String> {
    let Some(Value::Array(records)) = object(catalog).get("records") else {
        return Err("the catalog holds no list of records".into());
    };
    let found: Vec<_> = records
        .iter()
        .filter_map(|v| match v {
            Value::Object(o) if o.get("id") == Some(&Value::String(RECORD.into())) => Some(o),
            _ => None,
        })
        .collect();
    let [entry] = found[..] else {
        return Err(format!("the catalog holds {RECORD} {} times", found.len()));
    };
    let tests = strings(entry.get("tests")).ok_or("its tests are no list of names")?;
    let Some(Value::Array(listed)) = entry.get("controls") else {
        return Err("its controls are no list".into());
    };
    let controls = listed
        .iter()
        .map(|v| match v {
            Value::Object(o) => match (o.get("test"), o.get("violation")) {
                (Some(Value::String(t)), Some(Value::String(w))) => {
                    Some((t.to_str()?.into(), w.to_str()?.into()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or("a control is no test with its violation")?;
    Ok(Record { tests, controls })
}

fn catalog(text: &str) -> Result<Value, String> {
    crate::json::parse_strict(text).map_err(|e| e.to_string())
}

static CATALOG: LazyLock<Value> = LazyLock::new(|| {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/obligations.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    catalog(&text).unwrap()
});

fn checked(case: &Case) -> Option<(Option<String>, String)> {
    let f = case.fields();
    (f.command == Command::Tlc).then(|| (f.invariant.clone(), f.extra.clone()))
}

static IMPORT: LazyLock<regex::Regex> =
    LazyLock::new(|| classes::compiled(r"import overlap\((.*?)\)\.\*"));

fn instance(case: &Case) -> String {
    let inputs = DISPATCH.inputs(case, &source()).unwrap();
    IMPORT.captures(&inputs[1].1).unwrap()[1].to_owned()
}

/// Returns the sorted names on which `record` and the overlap cases of `cases` disagree: a case
/// that the record lists zero or several times across `tests` and `controls`, a listed name
/// outside the overlap family, and a case on the wrong list. A control is a case that must violate
/// an invariant, with its own definitions, that an unmutated passing TLC case of the family holds;
/// every other case is a test.
fn misnamed(record: &Record, cases: &[Case]) -> Vec<String> {
    let family: BTreeMap<&str, &Case> = cases
        .iter()
        .filter(|c| c.fields().family == "overlap")
        .map(|c| (c.fields().name.as_str(), c))
        .collect();
    let controls: Vec<&str> = record
        .controls
        .iter()
        .map(|(test, _)| test.as_str())
        .collect();
    let mut named: BTreeMap<&str, usize> = BTreeMap::new();
    for name in record
        .tests
        .iter()
        .map(String::as_str)
        .chain(controls.iter().copied())
    {
        *named.entry(name).or_default() += 1;
    }
    let held: BTreeSet<_> = family
        .values()
        .filter(|c| c.fields().expected == Expected::Ok && c.fields().mutations.is_empty())
        .filter_map(|c| checked(c))
        .collect();
    let owed: BTreeSet<&str> = family
        .iter()
        .filter(|(_, c)| {
            c.fields().expected == Expected::Violation
                && checked(c).is_some_and(|p| held.contains(&p))
        })
        .map(|(&name, _)| name)
        .collect();
    let names: BTreeSet<&str> = family.keys().copied().collect();
    let listed: BTreeSet<&str> = named.keys().copied().collect();
    let controls: BTreeSet<&str> = controls.into_iter().collect();
    let mut wrong: BTreeSet<&str> = names.symmetric_difference(&listed).copied().collect();
    wrong.extend(named.iter().filter(|(_, n)| **n > 1).map(|(&name, _)| name));
    wrong.extend(owed.symmetric_difference(&controls));
    wrong.into_iter().map(String::from).collect()
}

const CELLS: &[(&str, &str, &str)] = &[
    ("L", "noH1", "H1"),
    ("D", "noH1", "H1"),
    ("U", "noH1", "H1"),
    ("D", "noH2", "H2"),
    ("U", "noH2", "H2"),
    ("W", "noH3", "H3"),
    ("W", "noH4", "H4"),
];
const SUPPORTING: &[(&str, u64, &str)] = &[("endBounded", 32, "H1"), ("withinBound", 33, "every")];

fn predicate(case: &Case) -> String {
    let invariant = case.fields().invariant.as_deref().unwrap_or("None");
    format!("{invariant} at {}", instance(case))
}

/// Returns, sorted, each requirement of the record that the overlap TLC cases of `cases` leave
/// unmet. `gaps` counts the unmutated passing cases with empty definitions by invariant and
/// rendered instance: exactly one checks each cell of `CELLS`, and those seven are the only target
/// searches; exactly one checks each check of `SUPPORTING` in each configuration.
fn gaps(record: &Record, cases: &[Case]) -> Vec<String> {
    let family: BTreeMap<&str, &Case> = cases
        .iter()
        .filter(|c| c.fields().family == "overlap" && c.fields().command == Command::Tlc)
        .map(|c| (c.fields().name.as_str(), c))
        .collect();
    let violated: Vec<&Case> = record
        .controls
        .iter()
        .filter_map(|(test, _)| family.get(test.as_str()).copied())
        .filter(|c| c.fields().expected == Expected::Violation)
        .collect();
    let passing: Vec<&Case> = family
        .values()
        .copied()
        .filter(|c| c.fields().expected == Expected::Ok && c.fields().mutations.is_empty())
        .collect();
    let target = |c: &Case| {
        let f = c.fields();
        f.extra.is_empty()
            && matches!(
                f.invariant.as_deref(),
                Some("noH1" | "noH2" | "noH3" | "noH4")
            )
    };
    let searches: Vec<&Case> = passing.iter().copied().filter(|c| target(c)).collect();
    let mut stated: Vec<(String, &str)> = CELLS
        .iter()
        .map(|(config, invariant, watch)| {
            (
                format!("{invariant} at BOUND = 32, CONFIG = \"{config}\", WATCH = \"{watch}\""),
                "target search",
            )
        })
        .collect();
    for (invariant, bound, watch) in SUPPORTING {
        for config in ["L", "D", "U", "W"] {
            stated.push((
                format!(
                    "{invariant} at BOUND = {bound}, CONFIG = \"{config}\", WATCH = \"{watch}\""
                ),
                "supporting check",
            ));
        }
    }
    let mut counted: BTreeMap<String, usize> = BTreeMap::new();
    for c in passing.iter().filter(|c| c.fields().extra.is_empty()) {
        *counted.entry(predicate(c)).or_default() += 1;
    }
    let count = |cell: &str| counted.get(cell).copied().unwrap_or_default();
    let searched: BTreeSet<String> = searches.iter().map(|c| predicate(c)).collect();
    let mut lacking: Vec<String> = Vec::new();
    lacking.extend(
        stated
            .iter()
            .filter(|(cell, _)| count(cell) == 0)
            .map(|(cell, kind)| format!("{cell}: no {kind}")),
    );
    lacking.extend(
        stated
            .iter()
            .filter(|(cell, _)| count(cell) > 1)
            .map(|(cell, kind)| format!("{cell}: more than one {kind}")),
    );
    lacking.extend(
        searched
            .iter()
            .filter(|cell| !stated.iter().any(|(s, _)| s == *cell))
            .map(|cell| format!("{cell}: a target search outside the record's seven")),
    );
    for c in &searches {
        if !violated.iter().any(|v| {
            !v.fields().mutations.is_empty()
                && checked(v) == checked(c)
                && instance(v) == instance(c)
        }) {
            lacking.push(format!(
                "{}: no mutant control in its instance",
                c.fields().name
            ));
        }
    }
    let within = (Some("withinBound".to_owned()), String::new());
    let held: BTreeSet<_> = passing
        .iter()
        .filter_map(|c| checked(c))
        .filter(|p| *p != within)
        .collect();
    let controlled: BTreeSet<_> = violated.iter().filter_map(|c| checked(c)).collect();
    for (invariant, _) in held.difference(&controlled) {
        lacking.push(format!(
            "{}: no control",
            invariant.as_deref().unwrap_or("None")
        ));
    }
    lacking.extend(
        passing
            .iter()
            .filter(|c| {
                c.fields().invariant.as_deref() == Some("withinBound") && c.fields().depth.is_none()
            })
            .map(|c| format!("{}: no declared depth", c.fields().name)),
    );
    lacking.sort();
    lacking
}

fn edit(case: &Case, change: impl FnOnce(&mut CaseFields)) -> Case {
    let mut f = case.fields().clone();
    change(&mut f);
    Case::try_from(f).unwrap()
}

fn watch(case: &Case, name: &str, watched: &str) -> Case {
    edit(case, |f| {
        f.name = name.into();
        f.settings.insert("WATCH".into(), format!("\"{watched}\""));
    })
}

fn renamed(case: &Case, name: &str) -> Case {
    edit(case, |f| f.name = name.into())
}

fn with(cases: &[Case], added: &[Case]) -> Vec<Case> {
    cases.iter().chain(added).cloned().collect()
}

fn swapped(case: &Case, change: impl FnOnce(&mut CaseFields)) -> Vec<Case> {
    let replaced = edit(case, change);
    CASES
        .iter()
        .map(|c| {
            if c.fields().name == case.fields().name {
                replaced.clone()
            } else {
                c.clone()
            }
        })
        .collect()
}

fn listed(record: &Record, tests: &[&str], controls: &[(&str, &str)]) -> Record {
    let mut edited = record.clone();
    edited.tests.extend(tests.iter().map(|&t| t.to_owned()));
    edited
        .controls
        .extend(controls.iter().map(|&(t, v)| (t.to_owned(), v.to_owned())));
    edited
}

fn without(record: &Record, names: &[&str]) -> (Record, Vec<Case>) {
    let edited = Record {
        tests: record
            .tests
            .iter()
            .filter(|t| !names.contains(&t.as_str()))
            .cloned()
            .collect(),
        controls: record
            .controls
            .iter()
            .filter(|(t, _)| !names.contains(&t.as_str()))
            .cloned()
            .collect(),
    };
    let cases = CASES
        .iter()
        .filter(|c| !names.contains(&c.fields().name.as_str()))
        .cloned()
        .collect();
    (edited, cases)
}

#[test]
fn the_obligation_record_names_every_case_of_the_family_once_as_a_test_or_a_control() {
    let record = record(&CATALOG).unwrap();
    assert!(misnamed(&record, &ALL).is_empty());
    assert_eq!(record.tests.len() + record.controls.len(), CASES.len());
    let (tests, controls) = (&record.tests, &record.controls);
    let moved = controls[0].0.clone();
    let reach = ("overlap-L-reach-witnessHitInWindow", "violation unreached");
    // `never` passes under its own definition of `unreached`, so the reach cases stay tests.
    let never = edit(named("overlap-L-reach-witnessHitInWindow"), |f| {
        f.name = "overlap-L-never".into();
        f.expected = Expected::Ok;
        f.extra = "  val unreached = true\n".into();
        f.after = None;
    });
    let stray = edit(named("overlap-D-H3"), |f| {
        f.name = "overlap-D-H9".into();
        f.invariant = Some("noH9".into());
    });
    let rows: Vec<(Vec<&str>, Record, Vec<Case>)> = vec![
        (
            vec!["overlap-L-H9"],
            record.clone(),
            with(&CASES, &[renamed(named("overlap-L-H1"), "overlap-L-H9")]),
        ),
        (
            vec![&tests[0]],
            Record {
                tests: tests[1..].to_vec(),
                ..record.clone()
            },
            CASES.clone(),
        ),
        (
            vec![&tests[0]],
            listed(&record, &[&tests[0]], &[]),
            CASES.clone(),
        ),
        (
            vec!["typecheck"],
            listed(&record, &["typecheck"], &[]),
            CASES.clone(),
        ),
        (
            vec![&moved],
            Record {
                tests: listed(&record, &[&moved], &[]).tests,
                controls: controls[1..].to_vec(),
            },
            CASES.clone(),
        ),
        (
            vec![reach.0],
            listed(&without(&record, &[reach.0]).0, &[], &[reach]),
            CASES.clone(),
        ),
        (
            vec![],
            listed(&record, &["overlap-L-never"], &[]),
            with(&CASES, &[never]),
        ),
        (
            vec![],
            listed(&record, &["overlap-D-H9"], &[]),
            with(&CASES, &[stray]),
        ),
    ];
    for (wrong, edited, among) in rows {
        assert_eq!(
            misnamed(&edited, &among),
            wrong,
            "{} tests, {} controls",
            edited.tests.len(),
            edited.controls.len()
        );
    }
}

type Edited = (Record, Vec<Case>);

#[test]
fn the_record_s_seven_target_searches_stand_and_each_held_invariant_has_a_control() {
    let record = record(&CATALOG).unwrap();
    assert!(gaps(&record, &ALL).is_empty());
    let h1 = named("overlap-L-H1");
    let h2 = r#"noH2 at BOUND = 32, CONFIG = "U", WATCH = "H2""#;
    let control = named("overlap-U-mutant-anyRecord-H2");
    let h2_controls: Vec<&str> = record
        .controls
        .iter()
        .filter(|(_, violation)| violation == "violation noH2")
        .map(|(test, _)| test.as_str())
        .collect();
    let again = renamed(h1, "overlap-L-H1-again");
    let end_again = renamed(named("overlap-L-end"), "overlap-L-end-again");
    let elsewhere = watch(h1, "overlap-L-H1-watch-H2", "H2");
    let elsewhere_control = watch(
        named("overlap-L-mutant-answerTime-H1"),
        "overlap-L-mutant-answerTime-H1-watch-H2",
        "H2",
    );
    let rows: Vec<(Vec<String>, Edited)> = vec![
        (
            vec![
                r#"noH1 at BOUND = 32, CONFIG = "L", WATCH = "H1": no target search"#.into(),
                r#"noH1 at BOUND = 32, CONFIG = "L", WATCH = "witnessPastNaming": a target search outside the record's seven"#.into(),
                "overlap-L-H1: no mutant control in its instance".into(),
            ],
            (record.clone(), swapped(h1, |f| { f.settings.insert("WATCH".into(), "\"witnessPastNaming\"".into()); })),
        ),
        (vec![format!("{h2}: no target search")], without(&record, &["overlap-U-H2"])),
        (
            vec![r#"noH1 at BOUND = 32, CONFIG = "L", WATCH = "H1": more than one target search"#.into()],
            (listed(&record, &["overlap-L-H1-again"], &[]), with(&CASES, &[again])),
        ),
        (
            vec![r#"withinBound at BOUND = 33, CONFIG = "L", WATCH = "every": no supporting check"#.into()],
            without(&record, &["overlap-L-bound"]),
        ),
        (
            vec![r#"endBounded at BOUND = 32, CONFIG = "L", WATCH = "H1": no supporting check"#.into()],
            (record.clone(), swapped(named("overlap-L-end"), |f| f.invariant = Some("lockExcludes".into()))),
        ),
        (
            vec![
                "noH2: no control".into(),
                "overlap-D-H2: no mutant control in its instance".into(),
                "overlap-U-H2: no mutant control in its instance".into(),
            ],
            without(&record, &h2_controls),
        ),
        (
            vec!["overlap-U-H2: no mutant control in its instance".into()],
            (record.clone(), swapped(control, |f| { f.settings.insert("WATCH".into(), "\"witnessPastCommit\"".into()); })),
        ),
        (
            vec!["overlap-U-H2: no mutant control in its instance".into()],
            (record.clone(), swapped(control, |f| f.mutations.clear())),
        ),
        (
            vec!["overlap-D-H1: no mutant control in its instance".into()],
            without(&record, &["overlap-D-mutant-answerTime-H1"]),
        ),
        (
            vec!["overlap-L-bound: no declared depth".into()],
            (record.clone(), swapped(named("overlap-L-bound"), |f| f.depth = None)),
        ),
        (
            vec![r#"endBounded at BOUND = 32, CONFIG = "L", WATCH = "H1": more than one supporting check"#.into()],
            (listed(&record, &["overlap-L-end-again"], &[]), with(&CASES, &[end_again])),
        ),
        (
            vec![r#"noH1 at BOUND = 32, CONFIG = "L", WATCH = "H2": a target search outside the record's seven"#.into()],
            (
                listed(
                    &record,
                    &["overlap-L-H1-watch-H2"],
                    &[("overlap-L-mutant-answerTime-H1-watch-H2", "violation noH1")],
                ),
                with(&CASES, &[elsewhere, elsewhere_control]),
            ),
        ),
    ];
    for (lacking, (edited, among)) in rows {
        assert_eq!(gaps(&edited, &among), lacking);
    }
}

#[test]
fn a_record_held_twice_absent_or_with_a_list_of_another_shape_fails_the_rule() {
    record(&CATALOG).unwrap();
    for constant in ["NaN", "Infinity"] {
        assert_eq!(
            catalog(&format!(r#"{{"records":[],"weight":{constant}}}"#)).unwrap_err(),
            format!("the constant {constant} is no number")
        );
    }
    let Value::Object(catalog) = &*CATALOG else {
        panic!("the catalog is an object")
    };
    let Some(Value::Array(records)) = catalog.get("records") else {
        panic!("the catalog holds records")
    };
    let entry = records
        .iter()
        .find(
            |v| matches!(v, Value::Object(o) if o.get("id") == Some(&Value::String(RECORD.into()))),
        )
        .unwrap();
    let made = |records: Vec<Value>| {
        let text = format!(
            r#"{{"records":{}}}"#,
            crate::json::dump(&Value::Array(records))
        );
        record(&crate::json::parse_unique(&text).unwrap()).unwrap_err()
    };
    assert_eq!(made(vec![]), format!("the catalog holds {RECORD} 0 times"));
    assert_eq!(
        made(vec![entry.clone(), entry.clone()]),
        format!("the catalog holds {RECORD} 2 times")
    );
    let Value::Object(fields) = entry else {
        panic!("the record is an object")
    };
    for (key, value, reason) in [
        (
            "tests",
            "\"overlap-typecheck\"",
            "its tests are no list of names",
        ),
        ("tests", "[1]", "its tests are no list of names"),
        ("controls", "{}", "its controls are no list"),
        (
            "controls",
            r#"[{"test":"overlap-U-lock"}]"#,
            "a control is no test with its violation",
        ),
    ] {
        let mut edited = fields.clone();
        edited.insert(
            crate::text::Text::from(key),
            crate::json::parse_unique(value).unwrap(),
        );
        assert_eq!(made(vec![Value::Object(edited)]), reason, "{key} {value}");
    }
}
