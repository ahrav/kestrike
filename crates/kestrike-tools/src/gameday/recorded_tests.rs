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
//! [`DEPARTURES`] states each row that the library judges otherwise over a history that starts late.

use std::collections::BTreeMap;

use crate::gameday::test_support::{
    Fixture, Judged, Judging, RECORDED, detail, encoded, field, field_mut, guardrail, object, text,
    update, watch_for,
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

/// The highest interval of each row that holds the reference's `held` sentence of `origin-load`, but for the
/// rows of [`PEAKS`]. The held fixture's run window is [100, 400) in intervals of 30 s, and its stop at 112
/// joins [112, 130) to [130, 160). Behind the stop its origin log holds 3 requests in those 48 s, then 2, 1,
/// 2, 1, 1, 2, 1 and 2 in 30 s each, so the 2 from 160 on are the first of the highest rate.
const PEAK: &str = "[160, 190) holds 2 origin requests in 30 s";

/// The highest interval of each other such row, worked by hand from the row's own stop, clock error,
/// interval and origin log. A stop at 100.5 or 101 joins [100.5, 130) or [101, 130) to [130, 160), which then
/// holds the requests at 122, 143 and 150, and the one at 101 within the clock error of 1 or 0.75.
const PEAKS: [(&str, &[usize]); 7] = [
    (
        "[100.5, 160) holds 3 origin requests in 59.5 s, 1 more within the clock error of the stop",
        &[
            4, 5, 50, 51, 52, 60, 61, 62, 63, 64, 65, 68, 72, 75, 76, 100, 102, 107, 110, 207,
        ],
    ),
    // 62 requests at 99.75, ahead of the run window, and the one at 101 lie within 1 s of the stop.
    (
        "[100.5, 160) holds 3 origin requests in 59.5 s, 63 more within the clock error of the stop",
        &[6],
    ),
    // 40 requests at 111.5 lie within 1 s of the stop at 112.
    (
        "[112, 160) holds 3 origin requests in 48 s, 40 more within the clock error of the stop",
        &[7],
    ),
    // Intervals of 1.875 s: the stop at 112 joins [112, 113.125) to the next, which ends at 115 and holds 3
    // requests at 113.25.
    ("[112, 115) holds 3 origin requests in 3 s", &[8]),
    // One request more, at 139.5 or at 120.
    ("[112, 160) holds 4 origin requests in 48 s", &[17, 55]),
    // No clock error, so the request at 101 is behind the stop at 100.5.
    ("[100.5, 160) holds 4 origin requests in 59.5 s", &[126]),
    (
        "[101, 160) holds 3 origin requests in 59 s, 1 more within the clock error of the stop",
        &[223],
    ),
];

/// The `held` sentence of `no-origin-before-hit` as the reference writes it, and as the library does.
const BEFORE_HIT: (&str, &str) = (
    "no witness key is requested from the origin between the stop and its first hit",
    "by send order, no origin request for a witness key is stamped between the stop and the client \
     send time of its first hit, or the end of observation if no hit was seen; delivery order is \
     unobserved",
);

/// `reworded` gives the reference's `record` of row `at` the library's words where it holds one of the two
/// sentences, and tells for `origin-load` and for `no-origin-before-hit` whether it did. The reference's
/// sentence of `origin-load` opens the library's, and [`PEAKS`] or [`PEAK`] names the interval of the rest.
fn reworded(record: &mut Value, at: usize) -> [bool; 2] {
    let take = |record: &mut Value, rule: &str, sentence: &str| {
        let entry = field_mut(field_mut(record, "rules"), rule);
        update(entry, &[("detail", Value::Array(vec![text(sentence)]))]);
    };
    let mut taken = [false; 2];
    if let [recorded] = detail(record, "origin-load").as_slice()
        && recorded.starts_with("each interval from ")
    {
        let peak = PEAKS.iter().find(|(_, rows)| rows.contains(&at));
        let peak = peak.map_or(PEAK, |(peak, _)| *peak);
        let sentence = format!("{recorded}; the highest observed interval {peak}");
        take(record, "origin-load", &sentence);
        taken[0] = true;
    }
    if detail(record, "no-origin-before-hit") == [BEFORE_HIT.0] {
        take(record, "no-origin-before-hit", BEFORE_HIT.1);
        taken[1] = true;
    }
    taken
}

/// A row that the library judges otherwise than the reference, which writes a finding of the collected rows
/// whatever a collection lacks: the one rule whose entry differs with its result and its detail, whether the entry
/// names the rule's guardrail as met past its stop condition, and the record's status, verdict and summary.
struct Departure {
    row: usize,
    rule: &'static str,
    result: &'static str,
    guardrail: bool,
    detail: &'static [&'static str],
    status: &'static str,
    verdict: &'static str,
    summary: &'static str,
}

const UNMET: &str = "the reach oracle is unmet, so the phase grades none of its clauses";

/// The summary of a day with an unmet reach on which a shard's versions are not read from its reference on.
const VERSIONS_UNREAD: &str = "held on 2 rules; unobserved: takeover, others-keep-owner, no-generation-change, \
     one-owner-per-tenure, standby-again, origin-load, witness-first-hit, no-origin-before-hit, \
     changes-hands-once";

/// The summary of the held fixture with an unmet reach.
const NONE_GRADED: &str = "held on 5 rules; unobserved: takeover, others-keep-owner, standby-again, \
     origin-load, witness-first-hit, no-origin-before-hit";

const fn withheld(
    row: usize,
    rule: &'static str,
    detail: &'static [&'static str],
    summary: &'static str,
) -> Departure {
    Departure {
        row,
        rule,
        result: "unobserved",
        guardrail: false,
        detail,
        status: "FAILED_TO_INJECT",
        verdict: "INCONCLUSIVE",
        summary,
    }
}

/// Each departure follows from the spans and the stamps of its row's evidence alone. Over a collection that starts
/// late a finding stands where it stays true whatever rows stand ahead of the start, with its shard's reference
/// read: an absence does not, and a finding that rests on collected rows does. A missed drain needs the shard's own
/// versions and the blockers over the drain, and no other shard's.
const DEPARTURES: [Departure; 9] = [
    // The roles are read behind the stop at 112, and s5's first version is at 113.5, 115 or 113.
    withheld(
        119,
        "no-generation-change",
        &[
            "the collection of records/s5.jsonl spans [110, 400], short of [100, 400)",
            "records/s5.jsonl covers no version of s5 surely before the stop, so the shard's state at the stop \
             is not read",
        ],
        VERSIONS_UNREAD,
    ),
    withheld(
        122,
        "no-generation-change",
        &[
            "the collection of records/s5.jsonl spans [114, 400], short of [100, 400)",
            "records/s5.jsonl covers no version of s5 surely before the stop, so the shard's state at the stop \
             is not read",
        ],
        VERSIONS_UNREAD,
    ),
    withheld(
        151,
        "changes-hands-once",
        &[
            "records/s5.jsonl covers no version of s5 surely before the stop, so the shard's state at the stop \
             is not read",
        ],
        VERSIONS_UNREAD,
    ),
    // h2 activates s1, and the version that may name it owner can stand ahead of 50 or of 140, where the file starts.
    Departure {
        status: "COMPLETED",
        verdict: "DISPROVEN",
        ..withheld(
            194,
            "one-owner-per-tenure",
            &["the collection of records/s1.jsonl spans [50, 400], short of [0, 400)"],
            "held on 7 rules; disproven: takeover, witness-first-hit; unobserved: one-owner-per-tenure, \
             standby-again",
        )
    },
    // s1 is never enrolled again over its own whole file and the whole log of blockers; s5's file starts at 101.
    Departure {
        row: 204,
        rule: "standby-again",
        result: "disproven",
        guardrail: true,
        detail: &["s1 names no enrolled standby and no blocker in [125, 245]"],
        status: "COMPLETED",
        verdict: "DISPROVEN",
        summary: "held on 4 rules; disproven: standby-again (guardrail \"a shard without a standby or a named \
                  blocker past the re-enrollment drain\", past its stop condition); unobserved: takeover, \
                  others-keep-owner, no-generation-change, one-owner-per-tenure, witness-first-hit, \
                  changes-hands-once",
    },
    Departure {
        status: "COMPLETED",
        verdict: "DISPROVEN",
        ..withheld(
            221,
            "one-owner-per-tenure",
            &["the collection of records/s1.jsonl spans [50, 400], short of [0, 400)"],
            "held on 7 rules; disproven: takeover, witness-first-hit; unobserved: one-owner-per-tenure, \
             standby-again",
        )
    },
    // The log of blockers starts at 140 and may lack one of s1 in its drain, which starts at 125.
    withheld(
        228,
        "standby-again",
        &[
            UNMET,
            "the collection of blockers.jsonl spans [140, 400], short of [100, 400)",
        ],
        NONE_GRADED,
    ),
    withheld(
        229,
        "standby-again",
        &[
            UNMET,
            "the collection of blockers.jsonl spans [140, 400], short of [100, 400)",
        ],
        NONE_GRADED,
    ),
    withheld(
        230,
        "one-owner-per-tenure",
        &["the collection of records/s1.jsonl spans [140, 400], short of [0, 400)"],
        VERSIONS_UNREAD,
    ),
];

/// `departed` writes a row's [`Departure`] into the reference's `record` of it and tells whether the row has one.
fn departed(record: &mut Value, at: usize) -> bool {
    let Some(departure) = DEPARTURES.iter().find(|departure| departure.row == at) else {
        return false;
    };
    let guard = departure.guardrail.then(|| guardrail(departure.rule));
    let detail = departure.detail.iter().map(|line| text(line)).collect();
    let entry = [
        ("result", text(departure.result)),
        ("guardrail", guard.map_or(Value::Null, text)),
        ("past_stop_condition", Value::Bool(departure.guardrail)),
        ("detail", Value::Array(detail)),
    ];
    update(
        field_mut(field_mut(record, "rules"), departure.rule),
        &entry,
    );
    let head = [
        ("run_status", text(departure.status)),
        ("verdict", text(departure.verdict)),
        ("result", text(departure.summary)),
    ];
    update(record, &head);
    true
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
    let mut departures = 0;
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
        if let Some(record @ Value::Object(_)) = expected.get_mut("record") {
            departures += usize::from(departed(record, at));
            let [origin, witness] = reworded(record, at);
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
    assert_eq!(
        departures,
        DEPARTURES.len(),
        "the rows judged over a partial history"
    );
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
