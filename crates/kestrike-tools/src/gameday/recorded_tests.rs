//! Each row of `rules_recorded.json` pairs an evidence set with the Python reference judge's result.
//! `recorded` identifies the Python reference judge's commit, interpreter, and recorder.
//! A row's `cases` names the reference cases that judged the evidence, or holds one label that starts
//! `row: ` for an evidence the recorder built beside them. `files` lists the files that differ from the
//! held fixture, and a `null` entry marks a file as absent. `catalog` selects the catalog the replay
//! judges under. The row stores the exit code and either the run record or the refusal message. Trimming
//! removes `catalog_sha256` and each rule's `text` from the stored record: the checkout's catalog supplies
//! both. A row with a `difference` member shows a stated difference of the library from the reference.
//! [`GAPS`] states the other differences: the rows over a collection that starts late or ends early where
//! the reference keeps a finding that a completion undoes, or withholds one that none does.

use std::collections::BTreeMap;

use crate::gameday::test_support::{
    Fixture, Judged, Judging, RECORDED, encoded, field, object, patched, text, watch_for,
};
use crate::json::{Integer, Object, Value, line_sorted, parse_strict};
use crate::python::{hexdigest, str_of};
use crate::text::Text;

const SEAL: &str = "injection/collected.json";
const WATCH: &str = "injection/watch.json";
const STOPPED: &str = "injection/stopped.json";

const REFERENCE_STOPPED_SHA256: &str =
    "9a7d8ac4b27c39627c06d259fa45e12c2e4634e2d265b33e649c0d2f25e42160";

fn launched(files: &mut BTreeMap<Text, Vec<u8>>, launch: &Value) {
    let parsed = |rel: &str| {
        let data = files.get(&Text::from(rel))?;
        parse_strict(std::str::from_utf8(data).ok()?).ok()
    };
    let Some(Value::Object(mut stopped)) = parsed(STOPPED) else {
        return;
    };
    let data = files[&Text::from(STOPPED)].clone();
    let (old, new) = if stopped.get("launch").is_some() {
        (text(REFERENCE_STOPPED_SHA256), data)
    } else {
        stopped.insert("launch", launch.clone());
        let new = encoded(STOPPED, &Value::Object(stopped));
        (text(&hexdigest(&data)), new)
    };
    if let Some(Value::Object(mut seal)) = parsed(SEAL)
        && let Some(Value::Object(mut sealed)) = seal.get("files").cloned()
        && sealed.get(STOPPED) == Some(&old)
    {
        sealed.insert(STOPPED, text(&hexdigest(&new)));
        seal.insert("files", Value::Object(sealed));
        files.insert(Text::from(SEAL), encoded(SEAL, &Value::Object(seal)));
    }
    files.insert(Text::from(STOPPED), new);
}

/// If `watch_for` returns `None`, the seal fails to parse as an object, or `seal.files` is missing
/// or has another type, `watched` leaves `WATCH` absent and preserves the original seal bytes.
fn watched(files: &mut BTreeMap<Text, Vec<u8>>) {
    files.remove(&Text::from(WATCH));
    let parsed = |rel: &str| {
        let data = files.get(&Text::from(rel))?;
        parse_strict(std::str::from_utf8(data).ok()?).ok()
    };
    let read: BTreeMap<String, Value> = ["package.json", "injection/stopped.json"]
        .into_iter()
        .filter_map(|rel| Some((rel.to_owned(), parsed(rel)?)))
        .collect();
    let (Some(mark), Some(Value::Object(mut seal))) = (watch_for(&read), parsed(SEAL)) else {
        return;
    };
    let Some(Value::Object(mut sealed)) = seal.get("files").cloned() else {
        return;
    };
    let mark = encoded(WATCH, &mark);
    sealed.insert(WATCH, text(&hexdigest(&mark)));
    seal.insert("files", Value::Object(sealed));
    files.insert(Text::from(SEAL), encoded(SEAL, &Value::Object(seal)));
    files.insert(Text::from(WATCH), mark);
}

fn trimmed(record: &Value) -> Value {
    let mut kept = object(record).without("catalog_sha256");
    let mut rules = Object::new();
    for (name, rule) in object(field(record, "rules")).iter() {
        rules.insert(name.clone(), Value::Object(object(rule).without("text")));
    }
    kept.insert("rules", Value::Object(rules));
    Value::Object(kept)
}

/// `stated` writes a judgment as a row states it, in the layout of `json.dumps(value, sort_keys=True)`.
fn stated(judged: &Judged) -> String {
    let mut given = Object::new();
    let code = u64::try_from(judged.code).expect("an exit code of 0, 1 or 2");
    given.insert("code", Value::Integer(Integer::from(code)));
    given.insert(
        "record",
        judged.record.as_ref().map_or(Value::Null, trimmed),
    );
    let refusal = judged.refusal.as_deref().map(Text::from);
    given.insert("refusal", refusal.map_or(Value::Null, Value::String));
    line_sorted(&Value::Object(given))
}

/// The escape Python's `repr` writes for U+0378 in a quoted name, and the code point as the library
/// writes it, each as `line_sorted` spells it.
const ESCAPED: (&str, &str) = ("\\\\u0378", "\\u0378");

type Patches = &'static [(&'static str, Option<&'static str>)];

/// The entry of `one-owner-per-tenure` where s1's file starts at 50, and the result line beside it: a
/// version that the file lacks can name h2 owner at attempts 2.
const S1_FROM_50: Patches = &[
    ("rules/one-owner-per-tenure/result", Some(r#""unobserved""#)),
    (
        "rules/one-owner-per-tenure/detail",
        Some(r#"["the collection of records/s1.jsonl spans [50, 400], short of [0, 400)"]"#),
    ),
    (
        "result",
        Some(
            r#""held on 7 rules; disproven: takeover, witness-first-hit; unobserved: one-owner-per-tenure, standby-again""#,
        ),
    ),
];

/// The entry of `standby-again` under an unmet reach over blockers from 140, and the result line: a
/// blocker that the log lacks can close s1's drain, so its guardrail is not met.
const BLOCKERS_FROM_140: Patches = &[
    (
        "rules/standby-again/detail",
        Some(r#"["the reach oracle is unmet, so the phase grades none of its clauses"]"#),
    ),
    ("rules/standby-again/guardrail", Some("null")),
    ("rules/standby-again/past_stop_condition", Some("false")),
    (
        "result",
        Some(
            r#""held on 5 rules; unobserved: takeover, others-keep-owner, standby-again, origin-load, witness-first-hit, no-origin-before-hit""#,
        ),
    ),
];

/// The rows, by index, whose record the library writes otherwise over a gap, each with the members it
/// writes.
const GAPS: [(usize, Patches); 10] = [
    // A log of the activations from 100 can lack a third activation and another host.
    (
        85,
        &[(
            "rules/one-owner-per-tenure/detail",
            Some(
                r#"["s4 is activated at least 2 times at generation 3 epoch 2, by at least ['h2']"]"#,
            ),
        )],
    ),
    // The early end of s2's file leaves the last version of s1's whole file read.
    (
        142,
        &[(
            "rules/takeover/detail",
            Some(
                r#"["s1 ends the run window as {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1-replaced', 'attempts': 2}, not owned by h2 at generation 7 and volume vol-s1", "s1 names generation 7 and volume vol-s1-replaced at 150, from its takeover write on, not 7 and vol-s1"]"#,
            ),
        )],
    ),
    (194, S1_FROM_50),
    // No commit can stand between the stop at 112 and the read at 120, so the version at 50 that the
    // read names is the state at the stop.
    (
        203,
        &[
            ("rules/no-generation-change/result", Some(r#""held""#)),
            (
                "rules/no-generation-change/detail",
                Some(r#"["no shard's generation changes after its reference version"]"#),
            ),
            ("rules/changes-hands-once/result", Some(r#""held""#)),
            (
                "rules/changes-hands-once/detail",
                Some(r#"["no shard changes hands more than once in the versions the rules read"]"#),
            ),
            (
                "rules/one-owner-per-tenure/detail",
                Some(
                    r#"["the collection of records/s5.jsonl spans [60, 400], short of [0, 400)"]"#,
                ),
            ),
            (
                "result",
                Some(
                    r#""held on 4 rules; unobserved: takeover, others-keep-owner, one-owner-per-tenure, standby-again, origin-load, witness-first-hit, no-origin-before-hit""#,
                ),
            ),
        ],
    ),
    // s5's file holds nothing of s1's drain.
    (
        204,
        &[
            ("verdict", Some(r#""DISPROVEN""#)),
            ("rules/standby-again/result", Some(r#""disproven""#)),
            (
                "rules/standby-again/detail",
                Some(r#"["s1 names no enrolled standby and no blocker in [125, 245]"]"#),
            ),
            (
                "rules/standby-again/guardrail",
                Some(
                    r#""a shard without a standby or a named blocker past the re-enrollment drain""#,
                ),
            ),
            ("rules/standby-again/past_stop_condition", Some("true")),
            (
                "result",
                Some(
                    r#""held on 4 rules; disproven: standby-again (guardrail \"a shard without a standby or a named blocker past the re-enrollment drain\", past its stop condition); unobserved: takeover, others-keep-owner, no-generation-change, one-owner-per-tenure, witness-first-hit, changes-hands-once""#,
                ),
            ),
        ],
    ),
    // The read at 112 can name a version at 113 that s5's file to 113 lacks, behind the one at 111.5.
    (
        213,
        &[
            ("run_status", Some(r#""FAILED_TO_INJECT""#)),
            ("verdict", Some(r#""INCONCLUSIVE""#)),
            ("rules/no-generation-change/result", Some(r#""unobserved""#)),
            (
                "rules/no-generation-change/detail",
                Some(
                    r#"["the collection of records/s5.jsonl spans [0, 113], short of [100, 400)", "records/s5.jsonl may lack the version of s5 the roles read names, which may be stamped up to 113"]"#,
                ),
            ),
            ("rules/no-generation-change/guardrail", Some("null")),
            (
                "rules/no-generation-change/past_stop_condition",
                Some("false"),
            ),
            (
                "rules/changes-hands-once/detail",
                Some(
                    r#"["the collection of records/s5.jsonl spans [0, 113], short of [100, 400)", "records/s5.jsonl may lack the version of s5 the roles read names, which may be stamped up to 113"]"#,
                ),
            ),
            (
                "rules/one-owner-per-tenure/detail",
                Some(
                    r#"["the collection of records/s5.jsonl spans [0, 113], short of [0, 400)", "records/s5.jsonl may lack the version of s5 the roles read names, which may be stamped up to 113"]"#,
                ),
            ),
            (
                "result",
                Some(
                    r#""held on 2 rules; unobserved: takeover, others-keep-owner, no-generation-change, one-owner-per-tenure, standby-again, origin-load, witness-first-hit, no-origin-before-hit, changes-hands-once""#,
                ),
            ),
        ],
    ),
    (221, S1_FROM_50),
    (228, BLOCKERS_FROM_140),
    (229, BLOCKERS_FROM_140),
    // A version that s1's file from 140 lacks can name h2 owner at attempts 2.
    (
        230,
        &[
            ("run_status", Some(r#""FAILED_TO_INJECT""#)),
            ("verdict", Some(r#""INCONCLUSIVE""#)),
            ("rules/one-owner-per-tenure/result", Some(r#""unobserved""#)),
            (
                "rules/one-owner-per-tenure/detail",
                Some(
                    r#"["the collection of records/s1.jsonl spans [140, 400], short of [0, 400)"]"#,
                ),
            ),
            (
                "result",
                Some(
                    r#""held on 2 rules; unobserved: takeover, others-keep-owner, no-generation-change, one-owner-per-tenure, standby-again, origin-load, witness-first-hit, no-origin-before-hit, changes-hands-once""#,
                ),
            ),
        ],
    ),
];

#[test]
fn each_recorded_evidence_is_judged_to_the_result_the_reference_gives() {
    let [blocked, set] = Judging::both();
    let held = Fixture::held().bytes();
    let launch = match parse_strict(
        std::str::from_utf8(&held[&Text::from(STOPPED)]).expect("the held report is UTF-8"),
    ) {
        Ok(Value::Object(stopped)) => stopped.get("launch").expect("a launch").clone(),
        other => panic!("the held stopped report is an object: {other:?}"),
    };
    let Value::Array(rows) = field(&RECORDED, "rows") else {
        panic!("the recorded rows are a list");
    };
    assert_eq!(
        *field(field(&RECORDED, "recorded"), "rows"),
        Value::Integer(rows.len().into()),
        "the document holds each row its recorder wrote"
    );
    let (mut differing, mut differences) = (Vec::new(), 0);
    for (at, row) in rows.iter().enumerate() {
        let judging = match str_of(field(row, "catalog")).to_string().as_str() {
            "blocked" => &blocked,
            "set" => &set,
            other => panic!("row {at} names the catalog {other}"),
        };
        let mut files = held.clone();
        for (rel, text) in object(field(row, "files")).iter() {
            match text {
                Value::Null => drop(files.remove(rel)),
                Value::String(text) => drop(files.insert(rel.clone(), text.as_bytes().to_vec())),
                other => panic!("row {at} holds {other:?} for {rel}"),
            }
        }
        launched(&mut files, &launch);
        watched(&mut files);
        let mut expected = Object::new();
        for key in ["code", "record", "refusal"] {
            expected.insert(key, field(row, key).clone());
        }
        if let (Some(Value::Object(record)), Some(seal)) =
            (expected.get_mut("record"), files.get(&Text::from(SEAL)))
            && let Some(Value::Object(named)) = record.get_mut("seal")
        {
            named.insert("sha256", text(&hexdigest(seal)));
        }
        let given = stated(&judging.judged_files(&files));
        if let Some((_, patches)) = GAPS.iter().find(|(gap, _)| *gap == at) {
            let reference = line_sorted(&Value::Object(expected.clone()));
            assert_ne!(given, reference, "row {at} shows its difference over a gap");
            let record = expected.get_mut("record").expect("the row holds a record");
            *record = patched(record, patches);
        }
        let mut expected = line_sorted(&Value::Object(expected));
        if object(row).get("difference").is_some() {
            // The reference's own text differs, and equals the library's once its escape reads as the
            // code point.
            assert_ne!(given, expected, "row {at} shows its stated difference");
            assert!(expected.contains(ESCAPED.0), "row {at} holds the escape");
            expected = expected.replace(ESCAPED.0, ESCAPED.1);
            differences += 1;
        }
        if given != expected {
            let cases = line_sorted(field(row, "cases"));
            differing.push(format!(
                "row {at} of {cases}:\n the library: {given}\n the reference: {expected}"
            ));
        }
    }
    assert_eq!(differences, 2, "the rows of the stated difference");
    assert!(
        differing.is_empty(),
        "{} of {} rows differ:\n{}",
        differing.len(),
        rows.len(),
        differing.join("\n")
    );
}
