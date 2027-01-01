//! Each row of `rules_recorded.json` pairs an evidence set with the Python reference judge's result.
//! `recorded` identifies the Python reference judge's commit, interpreter, and recorder.
//! A row's `cases` names the reference cases that judged the evidence, or holds one label that starts
//! `row: ` for an evidence the recorder built beside them. `files` lists the files that differ from the
//! held fixture, and a `null` entry marks a file as absent. `catalog` selects the catalog the replay
//! judges under. The row stores the exit code and either the run record or the refusal message. Trimming
//! removes `catalog_sha256` and each rule's `text` from the stored record: the checkout's catalog supplies
//! both. A row with a `difference` member shows a stated difference of the library from the reference.
//! The library's `held` sentences of `origin-load` and `no-origin-before-hit` differ from the reference's
//! in each row that holds one, and [`reworded`] states both differences once.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::gameday::test_support::{
    Fixture, Judged, Judging, RECORDED, detail, encoded, field, field_mut, object, text, update,
    watch_for,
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

/// The clause that ends the library's `held` sentence of `origin-load`: its fixed words around the figures
/// of one interval, or the words for a run with no request behind the stop.
static HIGHEST: LazyLock<Regex> = LazyLock::new(|| {
    let number = r"-?[0-9]+(\.[0-9]+)?(e[-+]?[0-9]+)?";
    let interval = format!(
        r"the highest observed interval \[{number}, {number}\) holds [0-9]+ origin requests in {number} s"
    );
    let undecided = "(, [0-9]+ more within the clock error of the stop)?";
    let none = "no interval holds an origin request";
    Regex::new(&format!("^; ({interval}{undecided}|{none})$")).expect("the pattern compiles")
});

/// The `held` sentence of `no-origin-before-hit` as the reference writes it, and as the library does.
const BEFORE_HIT: (&str, &str) = (
    "no witness key is requested from the origin between the stop and its first hit",
    "by send order, no origin request for a witness key is stamped between the stop and the client \
     send time of its first hit; delivery order is unobserved",
);

/// `reworded` gives the reference's `record` the library's words where the library's record `given` states
/// one of the two differences, and tells for `origin-load` and for `no-origin-before-hit` whether it did.
/// The reference's sentence of `origin-load` opens the library's, and [`HIGHEST`] holds the rest.
fn reworded(record: &mut Value, given: &Value) -> [bool; 2] {
    let take = |record: &mut Value, rule: &str, sentence: &str| {
        let entry = field_mut(field_mut(record, "rules"), rule);
        update(entry, &[("detail", Value::Array(vec![text(sentence)]))]);
    };
    let mut taken = [false; 2];
    if let ([recorded], [library]) = (
        detail(record, "origin-load").as_slice(),
        detail(given, "origin-load").as_slice(),
    ) && recorded.starts_with("each interval from ")
        && let Some(clause) = library.strip_prefix(recorded.as_str())
        && HIGHEST.is_match(clause)
    {
        take(record, "origin-load", library);
        taken[0] = true;
    }
    if detail(record, "no-origin-before-hit") == [BEFORE_HIT.0] {
        take(record, "no-origin-before-hit", BEFORE_HIT.1);
        taken[1] = true;
    }
    taken
}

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
    let (mut highest, mut before_hit, mut either) = (0, 0, 0);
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
        let judged = judging.judged_files(&files);
        if let (Some(record @ Value::Object(_)), Some(library)) =
            (expected.get_mut("record"), &judged.record)
        {
            let [origin, witness] = reworded(record, library);
            highest += usize::from(origin);
            before_hit += usize::from(witness);
            either += usize::from(origin || witness);
        }
        let mut expected = line_sorted(&Value::Object(expected));
        let given = stated(&judged);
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
    assert_eq!(
        (highest, before_hit, either),
        (133, 123, 143),
        "the rows that hold the reference's sentence of origin-load, of no-origin-before-hit and of either"
    );
}
