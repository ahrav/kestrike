//! The checker of a journal run's record: a record that the measure case's own function states for a run over the simulated rig reads `ok`, each group that the run withheld reads its reason, and each kind of record that the checker refuses is refused in words of its own. The records are the measure case's, stated by `measure_tests::stated` over the cell's end of a run that its five phases did not make; the cases change one member of such a record at a time.

use std::ffi::OsString;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::owner::{Cut, FORM};
use super::super::cell::record::RECORD;
use super::super::io2::pass::Flight;
use super::judged::{judged_as, resulted};
use super::measure::Judged;
use super::measure_tests::{KIND, WIDE, all, judging, stated, stated_of, tools_binary};
use super::run::Measured;
use super::run_tests::{TAPE, plan, played};
use super::tenure_tests::Dir;

/// The run and the cycle of the cases' records.
const RUN: (&str, u64) = ("made-run-1", 1);

/// A whole run over the golden tape.
fn ran() -> Measured {
    played(&plan(), TAPE).0
}

/// The record that the measure case states for a whole run whose three files each judged.
fn whole() -> Value {
    stated(Some(&ran()), &all()).record
}

/// What the checker makes of `record` as the text the measure case writes for it.
fn read(record: &Value) -> Result<Value, String> {
    resulted(&record.to_string(), RUN, KIND)
}

/// The object of a `RESULT` line: `ok` with no reason, or the reason.
fn result(reason: Option<&str>) -> Result<Value, String> {
    Ok(json!({
        "ok": reason.is_none(),
        "open": null,
        "reason_code": reason,
        "format_version": null,
        "first_hit_ms": null,
        "refill_s": null,
    }))
}

/// `record` with the member at `pointer` set to `value`.
fn set(record: &Value, pointer: &str, value: Value) -> Value {
    let mut changed = record.clone();
    *changed
        .pointer_mut(pointer)
        .unwrap_or_else(|| panic!("{pointer}")) = value;
    changed
}

/// `record` with the unsigned member at `pointer` changed by `by`.
fn moved(record: &Value, pointer: &str, by: i64) -> Value {
    let stood = record.pointer(pointer).and_then(Value::as_u64);
    let stood = stood.unwrap_or_else(|| panic!("{pointer}: no count"));
    set(
        record,
        pointer,
        json!(stood.checked_add_signed(by).expect(pointer)),
    )
}

/// `record` with the member `name` of the object at `pointer` taken out.
fn lacking(record: &Value, pointer: &str, name: &str) -> Value {
    let mut changed = record.clone();
    let object = changed.pointer_mut(pointer).and_then(Value::as_object_mut);
    let object = object.unwrap_or_else(|| panic!("{pointer}: no object"));
    assert!(object.remove(name).is_some(), "{pointer}/{name}: no member");
    changed
}

/// A whole run's record reads `ok`, with or without one line feed behind its text, and each run that withheld a group reads its reason, in the checker's order. A capture span whose pass stood in flight for a microsecond less than 95 percent of it, or read released for one, reads `judged:capture-withheld` beside exit 0. A span "journal" in which a poll read a pass in flight, and a samples file of that span that its judge refused, read `judged:lines`. A run cut in its capture span, which printed the other three lines and exits 0, and a run with no tenure, which printed none and exits 1, read `judged:cut`.
#[test]
fn a_whole_run_reads_ok_and_each_withheld_group_reads_its_reason() {
    let whole = whole();
    assert_eq!(read(&whole), result(None));
    let fed = format!("{whole}\n");
    assert_eq!(resulted(&fed, RUN, KIND), result(None));
    assert_eq!((&whole["exit"], &whole["measures"]), (&json!(0), &json!(5)));

    let judges = all();
    let of = |ran: &Measured| read(&stated(Some(ran), &judges).record);
    let length_us = ran().closed[2].span.length_us;
    let mut short = ran();
    short.closed[2].span.flight.in_flight_us = (length_us * 95).div_ceil(100) - 1;
    assert_eq!(of(&short), result(Some("judged:capture-withheld")));
    let mut released = ran();
    released.closed[2].span.flight = Flight {
        in_flight_us: length_us - 1,
        released_us: 1,
    };
    released.closed[2].seen.in_flight -= 1;
    released.closed[2].seen.released = 1;
    assert_eq!(of(&released), result(Some("judged:capture-withheld")));

    let mut flown = ran();
    flown.closed[1].span.flight.in_flight_us = 1;
    flown.closed[1].seen.in_flight = 1;
    assert_eq!(of(&flown), result(Some("judged:lines")));
    // A poll of the first span that saw a pass at one reading of the clock, and one that could not read the word, withhold that span's lines with no microsecond under either sum.
    let mut seen = ran();
    seen.closed[1].seen.in_flight = 1;
    assert_eq!(of(&seen), result(Some("judged:lines")));
    let mut unread = ran();
    unread.closed[1].seen.unread = 1;
    let stated_unread = stated(Some(&unread), &judges).record;
    let word = &stated_unread["journal_run"]["rows"]["journal"]["withheld"];
    assert_eq!(word, &json!("unread"));
    assert_eq!(read(&stated_unread), result(Some("judged:lines")));
    let refused: Judged = Some(Err("the judge refused the samples".to_owned()));
    let unjudged = stated(
        Some(&ran()),
        &[judges[0].clone(), refused, judges[2].clone()],
    );
    assert_eq!((unjudged.exit, unjudged.measures.len()), (0, 3));
    assert_eq!(read(&unjudged.record), result(Some("judged:lines")));

    let mut cut = ran();
    cut.closed.truncate(2);
    cut.cut = Some(Cut::new("journal-capture: fill of key 10 refused"));
    cut.cut_in = Some("journal-capture");
    let ended = stated(Some(&cut), &judges);
    assert_eq!((ended.exit, ended.measures.len()), (0, 3));
    assert_eq!(read(&ended.record), result(Some("judged:cut")));
    let unrun = stated(None, &[None, None, None]);
    assert_eq!((unrun.exit, unrun.measures.len()), (1, 0));
    assert_eq!(read(&unrun.record), result(Some("judged:cut")));
}

/// A record whose counts were changed by one is refused. Each count that the record states twice, or that another count of it fixes, is changed by one in a whole run's record, one member at a time: the count of lines; for the load and each span the records, the sealed and the written blocks against the log's two readings, each reading itself, the acknowledged fills and the completed rows against the mix of a stretch that closed, the hits, and each count of a get or a fill that was refused or failed; a microsecond in flight or released in the span "journal"; and a microsecond in flight or released past the capture span's length. Each is refused as a count that does not add up, or as a group stated as printed beside a stretch whose numbers withhold it. A pass in flight for exactly 95 percent of the capture span reads `ok`, and for a microsecond less is refused; a log that reads one record more than the span's fills, with every sum kept, is refused; and so is a most of unwritten blocks below a reading of the log. No other count of the record fixes a stretch's polls or its processor time, and its length only bounds its microseconds in flight and released: one more of each of the three in the load is no refusal.
#[test]
fn a_record_whose_counts_were_changed_by_one_is_refused() {
    let whole = whole();
    let sums = "does not add up";
    let reads = "beside a stretch that reads";
    let stretch = |at: usize, name: &str| format!("/journal_run/stretches/{at}/{name}");
    let mut changes: Vec<(String, i64, &str)> = vec![("/measures".to_owned(), 1, sums)];
    changes.push(("/measures".to_owned(), -1, sums));
    for at in 0..3 {
        for name in ["records", "sealed", "written", "fills", "completed"] {
            changes.push((stretch(at, name), 1, sums));
        }
        for name in ["records", "fills", "completed"] {
            changes.push((stretch(at, name), -1, sums));
        }
        for end in ["opened", "closed"] {
            for name in ["records", "sealed", "written"] {
                changes.push((stretch(at, &format!("log/{end}/{name}")), 1, sums));
            }
        }
        for name in ["hits", "refused", "failed", "fills_refused", "fills_failed"] {
            changes.push((stretch(at, name), 1, sums));
        }
    }
    changes.push((stretch(1, "hits"), -1, sums));
    changes.push((stretch(1, "in_flight_us"), 1, sums));
    changes.push((stretch(1, "released_us"), 1, sums));
    changes.push((stretch(2, "released_us"), 1, sums));
    for name in ["polls_in_flight", "polls_released", "polls_unread"] {
        changes.push((stretch(1, name), 1, reads));
    }
    changes.push((stretch(2, "polls_in_flight"), 1, sums));
    changes.push((stretch(2, "polls_released"), 1, sums));
    for (pointer, by, words) in &changes {
        let refusal = read(&moved(&whole, pointer, *by)).expect_err(pointer);
        assert!(refusal.contains(words), "{pointer} by {by}: {refusal}");
    }
    assert_eq!(changes.len(), 2 + 3 * 19 + 9);

    let length_us = whole
        .pointer(&stretch(2, "length_us"))
        .and_then(Value::as_u64);
    let length_us = length_us.expect("the capture span's length");
    let past = set(&whole, &stretch(2, "in_flight_us"), json!(length_us + 1));
    let past = read(&past).expect_err("a microsecond past the span");
    assert!(past.contains(sums), "{past}");
    let least = (length_us * 95).div_ceil(100);
    let edge = set(&whole, &stretch(2, "in_flight_us"), json!(least));
    assert_eq!(read(&edge), result(None), "95 percent of the span holds it");
    let under = read(&moved(&edge, &stretch(2, "in_flight_us"), -1)).expect_err("a microsecond");
    assert!(under.ends_with("reads share"), "{under}");

    let mut recorded = moved(&whole, &stretch(1, "records"), 1);
    recorded = moved(&recorded, &stretch(1, "log/closed/records"), 1);
    let unrecorded = read(&recorded).expect_err("a record more than the fills");
    assert!(unrecorded.ends_with("reads records"), "{unrecorded}");

    let mut behind = moved(&whole, &stretch(1, "sealed"), 1);
    behind = moved(&behind, &stretch(1, "log/closed/sealed"), 1);
    behind = set(
        &behind,
        &stretch(1, "sealed_unwritten_sampled_most"),
        json!(0),
    );
    let below = read(&behind).expect_err("a reading above the most");
    assert_eq!(
        below,
        "journal: its count of sealed_unwritten_sampled_most does not add up"
    );
    for once in ["polls", "cpu_us", "length_us"] {
        let stated = whole.pointer(&stretch(0, once)).expect(once);
        let by_one = stated.as_u64().map_or(json!(1), |count| json!(count + 1));
        assert_eq!(
            read(&set(&whole, &stretch(0, once), by_one)),
            result(None),
            "{once}"
        );
    }
}

/// A record of another form, run, cycle or kind, a record that lacks a member the checker reads, and a group named withheld beside a printed line are each refused in words of their own. The first in one sentence for all four, also for a record that lacks its form and for a kind the caller names otherwise. The second with the member's name, for each member the checker reads: those of the cell's record, of `journal_run`, of a group, of the pass, of the two digests, of a stretch and of a reading of the log. The third for a group stated as withheld whose ids still stand. A group stated as printed with a word of why not, or as withheld with none, and a group printed beside another group's ids have words of their own as well.
#[test]
fn a_record_of_another_kind_a_missing_member_and_a_group_withheld_beside_a_line_are_each_refused() {
    let whole = whole();
    let refused = |record: &Value| read(record).expect_err("a refusal");
    let other = "the record is of another form, run, cycle or kind";
    for (member, value) in [
        ("/form", json!(FORM + 1)),
        ("/run", json!("made-run-2")),
        ("/cycle", json!(2)),
        ("/kind", json!("ebs")),
    ] {
        assert_eq!(refused(&set(&whole, member, value)), other, "{member}");
    }
    assert_eq!(
        resulted(&whole.to_string(), RUN, "io2"),
        Err(other.to_owned())
    );
    assert_eq!(refused(&lacking(&whole, "", "form")), other);

    let run = "/journal_run";
    let members = [
        (
            "",
            vec![
                "journal_run",
                "exit",
                "cut",
                "measures",
                "teardown",
                "unstopped",
                "release",
                "limit",
                "samples_sha256",
            ],
        ),
        (
            run,
            vec![
                "rows",
                "stretches",
                "pass",
                "samples_sha256",
                "samples_held",
                "judged",
                "judge",
                "working",
                "log_open",
            ],
        ),
        ("/journal_run/rows", vec!["journal", "capture", "rate"]),
        (
            "/journal_run/rows/capture",
            vec!["printed", "withheld", "targets", "lines"],
        ),
        (
            "/journal_run/pass",
            vec![
                "intact",
                "proven",
                "stage_ended",
                "ended",
                "units",
                "pace_us",
                "encode_us",
            ],
        ),
        (
            "/journal_run/samples_sha256",
            vec!["load", "journal", "capture"],
        ),
        (
            "/journal_run/samples_held",
            vec!["load", "journal", "capture"],
        ),
        ("/journal_run/samples_held/capture", vec!["roles", "shift"]),
        ("/journal_run/samples_held/load", vec!["roles", "shift"]),
        ("/journal_run/judged", vec!["load", "journal", "capture"]),
        ("/journal_run/judge", vec!["load", "journal", "capture"]),
        (
            "/journal_run/working",
            vec!["population", "requests_per_second", "steady_s"],
        ),
        (
            "/journal_run/stretches/2",
            vec![
                "phase",
                "log",
                "records",
                "sealed",
                "written",
                "sealed_unwritten_sampled_most",
                "boundary_sealed",
                "refused",
                "failed",
                "fills_refused",
                "fills_failed",
                "hits",
                "fills",
                "completed",
                "length_us",
                "in_flight_us",
                "released_us",
                "polls",
                "polls_in_flight",
                "polls_released",
                "polls_unread",
            ],
        ),
        ("/journal_run/stretches/2/log", vec!["opened", "closed"]),
        (
            "/journal_run/stretches/2/log/closed",
            vec!["records", "sealed", "written"],
        ),
    ];
    for (object, names) in members {
        for name in names {
            let lacks = refused(&lacking(&whole, object, name));
            assert_eq!(lacks, format!("the record states no {name}"), "{object}");
        }
    }

    let group = |name: &str, member: &str, value: Value| {
        set(&whole, &format!("{run}/rows/{name}/{member}"), value)
    };
    let beside = group("journal", "printed", json!(false));
    let beside = set(
        &beside,
        "/journal_run/rows/journal/withheld",
        json!("flight"),
    );
    assert_eq!(
        refused(&beside),
        "journal: named withheld beside a printed line"
    );
    let worded = "stated as printed with a word of why not, or as withheld with none";
    let with_a_word = refused(&group("capture", "withheld", json!("share")));
    assert_eq!(with_a_word, format!("capture: {worded}"));
    let with_none = refused(&group("rate", "printed", json!(false)));
    assert_eq!(with_none, format!("rate: {worded}"));
    let ids = whole.pointer("/journal_run/rows/capture/targets").cloned();
    let others = refused(&group("journal", "targets", ids.expect("the ids")));
    assert_eq!(
        others,
        "journal: stated as printed beside other ids than its rows'"
    );
    // A printed group states one whole line under each of its ids, in their order, and a withheld one none.
    let lined = "journal: stated as printed beside other lines than one of each of its ids";
    let lines = whole.pointer("/journal_run/rows/capture/lines").cloned();
    let lent = refused(&group("journal", "lines", lines.expect("the lines")));
    assert_eq!(lent, lined);
    assert_eq!(refused(&group("journal", "lines", json!([]))), lined);
    let own = whole.pointer("/journal_run/rows/journal/lines").cloned();
    let mut turned = own.expect("the lines");
    turned.as_array_mut().expect("a list").reverse();
    assert_eq!(refused(&group("journal", "lines", turned)), lined);

    // A printed group stands beside a judge that ran over its file and refused nothing, and beside the run's own roles and shift of that file.
    let unjudged =
        "stated as printed beside a judge of its samples that refused them or did not run";
    for (name, file) in [
        ("rate", "load"),
        ("journal", "journal"),
        ("capture", "capture"),
    ] {
        let idle = set(&whole, &format!("{run}/judged/{file}"), json!(false));
        assert_eq!(refused(&idle), format!("{name}: {unjudged}"));
        let refusal = set(&whole, &format!("{run}/judge/{file}"), json!("refused"));
        assert_eq!(refused(&refusal), format!("{name}: {unjudged}"));
    }
    let other = "its samples file is held by other roles or another shift than the run's own";
    let roles = set(
        &whole,
        &format!("{run}/samples_held/load/roles"),
        json!("load,steady"),
    );
    assert_eq!(refused(&roles), format!("rate: {other}"));
    let shift = set(
        &whole,
        &format!("{run}/samples_held/journal/shift"),
        json!(2),
    );
    assert_eq!(refused(&shift), format!("journal: {other}"));
    let sealed = set(&whole, "/verdict", Value::Null);
    assert_eq!(read(&sealed), result(None), "premise: a sealed record");
    let mut unsealed = whole.clone();
    unsealed["unsynced"] = json!("Other");
    let failed = "the record states an id beside a seal that failed";
    assert_eq!(refused(&unsealed), failed);
}

/// A record that contradicts itself is refused. A text that is not, byte for byte, what the measure case writes for the value it parses to: a space behind a member's name, a member stated twice, half a record. An exit that its lines contradict: exit 1 beside five ids, exit 0 beside none, and exit 0 beside a mark of an end that is not clean. A group stated as printed that the record does not let stand: a digest of its samples that is none, a log stated as not open, a pass that did not run intact. And a group withheld with a word that the numbers do not give, or as cut beside no cut of the record. A group withheld with a word that no number of the record gives, a judge's refusal here, is read as it is stated.
#[test]
fn a_record_that_contradicts_itself_is_refused() {
    let whole = whole();
    let refused = |record: &Value| read(record).expect_err("a refusal");
    let text = whole.to_string();
    let unwritten = "the record is not the text the measure case writes";
    let spaced = text.replacen("\"exit\":0", "\"exit\": 0", 1);
    assert_ne!(spaced, text, "premise: the member stands in the text");
    assert_eq!(resulted(&spaced, RUN, KIND), Err(unwritten.to_owned()));
    let twice = text.replacen('{', "{\"exit\":1,", 1);
    assert_eq!(resulted(&twice, RUN, KIND), Err(unwritten.to_owned()));
    let no_json = Err("the record is no JSON text".to_owned());
    assert_eq!(resulted(&text[..text.len() / 2], RUN, KIND), no_json);

    let contradicts = "the record's exit contradicts its lines or its end";
    assert_eq!(refused(&set(&whole, "/exit", json!(1))), contradicts);
    for mark in ["teardown", "unstopped", "release", "limit"] {
        let marked = set(&whole, &format!("/{mark}"), json!("a mark"));
        assert_eq!(refused(&marked), contradicts, "{mark}");
    }
    let unrun = stated(None, &[None, None, None]).record;
    assert_eq!(refused(&set(&unrun, "/exit", json!(0))), contradicts);

    let undigested = set(&whole, "/journal_run/samples_sha256/capture", json!("0f"));
    let digest = "capture: stated as printed beside no digest of its samples";
    assert_eq!(refused(&undigested), digest);
    let unlogged = set(&whole, "/journal_run/log_open", json!(false));
    let closed = "journal: stated as printed beside a log that did not read open";
    assert_eq!(refused(&unlogged), closed);
    let broken = set(&whole, "/journal_run/pass/intact", json!(false));
    let broken = set(&broken, "/journal_run/pass/proven", json!(false));
    let pass = "capture: stated as printed beside a stretch that reads pass";
    assert_eq!(refused(&broken), pass);

    let withheld = |word: &str| {
        let group = "/journal_run/rows/capture";
        let named = set(&whole, &format!("{group}/printed"), json!(false));
        let named = set(&named, &format!("{group}/withheld"), json!(word));
        let named = set(&named, &format!("{group}/targets"), json!([]));
        let named = set(&named, &format!("{group}/lines"), json!([]));
        set(&named, "/measures", json!(3))
    };
    let unread = refused(&withheld("share"));
    assert_eq!(
        unread,
        "capture: withheld as share beside a stretch that reads None"
    );
    let uncut = refused(&withheld("cut"));
    assert_eq!(
        uncut,
        "capture: withheld as cut beside no cut of the record"
    );
    assert_eq!(read(&withheld("judge")), result(Some("judged:lines")));
}

/// The checker holds more than the record tells it. The stretches are the run's own: the load, the span "journal" and the span "journal-capture", each once and in that order, so a record that states a span twice, the spans in the other order or the load behind a span is refused. Each stretch holds the counts of its workload: a load whose counts add up to no fill at all, or to one fill fewer than the population, and a span whose hits and fills add up to another count of rows than the tape's, or whose fills are another count than the misses the second samples file is raised by, are each refused, though every sum inside the stretch holds. A pass stated as intact beside what ended it early, or beside a stage of no unit, is refused: the pass reads intact only at its own end. A record whose exit is not 0 and whose cut states nothing is refused: a run that printed no line states by what. And a record that names two digests of its first samples file is refused. A checker that read each stretch by itself would read a load of no fill as a whole load.
#[test]
fn a_record_of_other_stretches_counts_or_pass_than_the_run_s_is_refused() {
    let whole = whole();
    let refused = |record: &Value| read(record).expect_err("a refusal");
    let stretch = |at: usize, name: &str| format!("/journal_run/stretches/{at}/{name}");
    let listed = |order: &[usize]| {
        let stretches = whole
            .pointer("/journal_run/stretches")
            .and_then(Value::as_array);
        let stretches = stretches.expect("the stretches");
        let again: Vec<Value> = order.iter().map(|at| stretches[*at].clone()).collect();
        set(&whole, "/journal_run/stretches", json!(again))
    };
    let unordered = "the record's stretches are not the run's, each once and in its order";
    for order in [
        &[0, 1, 1][..],
        &[0, 2, 1],
        &[1, 0, 2],
        &[0, 1, 2, 2],
        &[1, 2],
    ] {
        assert_eq!(refused(&listed(order)), unordered, "{order:?}");
    }
    assert_eq!(read(&listed(&[0, 1, 2])), result(None), "premise");

    let rows = "its count of rows against its workload's does not add up";
    let emptied = |record: &Value, at: usize, fills: u64, hits: u64| {
        let mut changed = record.clone();
        let records = changed.pointer(&stretch(at, "log/opened/records")).cloned();
        let opened = records
            .and_then(|records| records.as_u64())
            .expect("a count");
        let completed = if at == 0 { fills } else { 2 * fills + hits };
        for (name, count) in [
            ("fills", fills),
            ("hits", hits),
            ("records", fills),
            ("completed", completed),
            ("log/closed/records", opened + fills),
        ] {
            changed = set(&changed, &stretch(at, name), json!(count));
        }
        changed
    };
    assert_eq!(read(&emptied(&whole, 0, 8, 0)), result(None), "premise");
    assert_eq!(refused(&emptied(&whole, 0, 0, 0)), format!("load: {rows}"));
    assert_eq!(refused(&emptied(&whole, 0, 7, 0)), format!("load: {rows}"));
    assert_eq!(read(&emptied(&whole, 1, 2, 4)), result(None), "premise");
    assert_eq!(
        refused(&emptied(&whole, 1, 2, 3)),
        format!("journal: {rows}")
    );
    assert_eq!(
        refused(&emptied(&whole, 1, 3, 3)),
        format!("journal: {rows}")
    );
    let capture = format!("journal-capture: {rows}");
    assert_eq!(refused(&emptied(&whole, 2, 1, 5)), capture);
    let shifted = set(&whole, "/journal_run/samples_held/capture/shift", json!(3));
    assert_eq!(refused(&shifted), format!("journal: {rows}"));

    let unheld = "the record's pass reads intact beside no proof, a stage that did not end or what ended it early, or reads not intact beside all three";
    let early = set(
        &whole,
        "/journal_run/pass/ended",
        json!("capture-unit 0: Busy"),
    );
    assert_eq!(refused(&early), unheld);
    for member in ["proven", "stage_ended"] {
        let short = set(&whole, &format!("/journal_run/pass/{member}"), json!(false));
        assert_eq!(refused(&short), unheld, "{member}");
    }
    let denied = set(&whole, "/journal_run/pass/intact", json!(false));
    assert_eq!(refused(&denied), unheld, "not intact beside all three");
    let unsound = "the record's pass reads intact beside no unit, pace or encode of its stage";
    for (member, value) in [
        ("units", json!(0)),
        ("pace_us", json!(0)),
        ("encode_us", Value::Null),
    ] {
        let unstaged = set(&whole, &format!("/journal_run/pass/{member}"), value);
        assert_eq!(refused(&unstaged), unsound, "{member}");
    }

    let unrun = stated(None, &[None, None, None]).record;
    assert_eq!(read(&unrun), result(Some("judged:cut")), "premise");
    let uncut = "the record's exit is not 0 and its cut states nothing";
    assert_eq!(refused(&set(&unrun, "/cut", Value::Null)), uncut);
    let other = set(&whole, "/samples_sha256", json!("0".repeat(64)));
    let twice = "the record names two digests of the samples file at the cell's name";
    assert_eq!(refused(&other), twice);

    // The boundary is the capture span's alone: blocks that its pass's start sealed, or the word of a reading that failed, and never nothing; the load and the span "journal" state none.
    let boundary = |stretch: usize| format!("/journal_run/stretches/{stretch}/boundary_sealed");
    let unread = set(&whole, &boundary(2), json!("unread"));
    assert_eq!(read(&unread), result(None), "a boundary that was not read");
    let unbounded = "journal-capture: its count of boundary_sealed does not add up";
    for other in [Value::Null, json!("unknown"), json!(-1)] {
        assert_eq!(refused(&set(&whole, &boundary(2), other)), unbounded);
    }
    for (stretch, phase) in [(0, "load"), (1, "journal")] {
        let stated = format!("{phase}: its count of boundary_sealed does not add up");
        for other in [json!(1), json!("unread")] {
            assert_eq!(refused(&set(&whole, &boundary(stretch), other)), stated);
        }
    }
}

/// The variables of the case for the cases' run in `state`, with `cycle` as the cycle: the run, the cycle and the state directory, and for the case's own judge the tools binary that the cases' program runs, the checkout it is handed and `workload`, the run's workload file.
fn variables(
    state: &Path,
    cycle: &str,
    workload: &Path,
) -> impl Fn(&str) -> Option<OsString> + use<> {
    let (state, cycle, workload) = (state.to_owned(), cycle.to_owned(), workload.to_owned());
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let top = std::fs::canonicalize(top).expect("the checkout's top");
    let tools = tools_binary();
    move |name| match name {
        "KESTRIKE_CELL_RUN" => Some("made-run-1".into()),
        "KESTRIKE_CELL_CYCLE" => Some(cycle.clone().into()),
        "KESTRIKE_CELL_STATE" => Some(state.clone().into()),
        "KESTRIKE_CELL_TOOLS" => Some(tools.clone().into()),
        "KESTRIKE_CELL_TOP" => Some(top.clone().into()),
        "KESTRIKE_CELL_WORKLOAD" => Some(workload.clone().into()),
        _ => None,
    }
}

/// The case over `var`: its exit and what it wrote to its standard output.
fn checked(var: &dyn Fn(&str) -> Option<OsString>) -> (i32, String) {
    let mut out = Vec::new();
    let exit = judged_as(var, KIND, &mut out);
    (exit, String::from_utf8(out).expect("the line is text"))
}

/// A standard output that refuses every write.
struct Refusing;

impl std::io::Write for Refusing {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The names of a run's three samples files in its state directory, in the order of the run's files.
const FILES: [&str; 3] = ["cell-samples-load", "cell-samples", "cell-samples-capture"];

/// Writes the three samples files of `ran` into `state`, each at its name.
fn filed_in(state: &Path, ran: &Measured) {
    let texts = [ran.load.text(), ran.journal.text(), ran.capture.text()];
    for (name, text) in FILES.iter().zip(texts) {
        std::fs::write(state.join(name), text).unwrap();
    }
}

/// The case holds each printed line to a judgement of its own, over one run's files from its start to its end. The run is one over the simulated rig with enough rows for both percentiles, near 400 hits and near 400 fills a span; its tape is the one `measure-tape` prints, its three samples files are its writer's, its five lines are the ones the tools' program printed for those files, and its record is the one the measure case states for it. The case reads that record beside those files, runs the tools' judge again over each file by the roles and the shift the record states, and prints one line for it with exit 0: a line feed, `RESULT`, the object and a line feed.
///
/// It exits 1 with no line for a record that states what its own judge does not print: a line whose value was changed, a line of another row's numbers under this row's id, the lines of a file that was replaced by another whole file of the run with the record's digest turned to it, and the record of a run of six steady rows, whose files give no 99th percentile, with another run's five lines lent to it, which reads `ok` by the record alone. It exits 1 as well where the workload file is another workload's, so that its judge refuses every file. It holds each samples file that the record names a digest of to that digest: it exits 1 with no line where the state directory holds no such file, where the file holds other bytes than the ones the record names, and where a link stands at the file's name. It exits 1 with no line where the state directory holds no record, where the record is another cycle's, where its standard output refuses the line, and where the record states no `journal_run`, as the record of another entry's measure does not. It exits 2 with no line for a variable that is not named, the tools program, its checkout and the workload file among them, for a tools program that cannot be pinned, and for a state directory with a `..` component. The tool runner's stage file does not stay in the state directory. A checker that held the record's sums and the files' digests alone would print `ok` for lines that no judge prints for those files.
#[test]
fn the_case_holds_each_printed_line_to_its_own_judge_over_one_run_s_files() {
    let judging = judging();
    let (state, ran) = (Dir::new(), &judging.ran);
    let whole = stated_of(Some(ran), &judging.judges(), WIDE).record;
    assert_eq!((&whole["exit"], &whole["measures"]), (&json!(0), &json!(5)));
    let line = format!("\nRESULT {}\n", result(None).unwrap());
    let var = variables(state.path(), "1", &judging.workload());
    let none = (1, String::new());
    assert_eq!(checked(&var), none, "no record");
    let publish = |record: &Value| {
        std::fs::write(state.path().join(RECORD), format!("{record}\n")).unwrap();
    };
    publish(&whole);
    assert_eq!(checked(&var), none, "no samples file");
    filed_in(state.path(), ran);
    assert_eq!(checked(&var), (0, line.clone()), "one run's own files");
    let entries = std::fs::read_dir(state.path()).unwrap().count();
    assert_eq!(entries, 4, "the record and three files, and no stage file");

    // Lines that the case's own judge does not print for the files.
    let at = |group: &str, line: usize| format!("/journal_run/rows/{group}/lines/{line}");
    let printed = |pointer: &str| {
        let line = whole.pointer(pointer).and_then(Value::as_str);
        line.expect("a printed line").to_owned()
    };
    let fill = printed(&at("journal", 0));
    let changed = fill.replacen("\"value\": ", "\"value\": 1", 1);
    assert_ne!(changed, fill, "premise: a value is changed");
    publish(&set(&whole, &at("journal", 0), json!(changed)));
    assert_eq!(checked(&var), none, "a line of another value");
    let rate = printed(&at("rate", 0));
    let lent = rate.replacen("fill-throughput-journal", "fill-latency-p99-journal", 1);
    assert_ne!(
        lent, rate,
        "premise: the rate's numbers under the fill's id"
    );
    publish(&set(&whole, &at("journal", 0), json!(lent)));
    assert_eq!(checked(&var), none, "another row's numbers");

    // A file replaced by another whole file of the run, with the record's digest turned to it.
    let capture = state.path().join(FILES[2]);
    std::fs::write(&capture, ran.journal.text()).unwrap();
    publish(&whole);
    assert_eq!(checked(&var), none, "other bytes");
    let digest = whole
        .pointer("/journal_run/samples_sha256/journal")
        .cloned();
    let turned = set(
        &whole,
        "/journal_run/samples_sha256/capture",
        digest.expect("a digest"),
    );
    publish(&turned);
    assert_eq!(
        checked(&var),
        none,
        "another file under the record's digest"
    );
    std::fs::remove_file(&capture).unwrap();
    let elsewhere = state.path().join("elsewhere");
    std::fs::write(&elsewhere, ran.capture.text()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &capture).unwrap();
    publish(&whole);
    assert_eq!(checked(&var), none, "a link at the file's name");
    std::fs::remove_file(&capture).unwrap();
    std::fs::remove_file(&elsewhere).unwrap();
    filed_in(state.path(), ran);
    assert_eq!(checked(&var), (0, line.clone()), "the run's own again");

    // Another workload's file: the judge refuses every samples file.
    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike-tools/tests/measure/workload.json");
    let golden = std::fs::canonicalize(golden).expect("the golden tape's workload");
    let other = variables(state.path(), "1", &golden);
    assert_eq!(checked(&other), none, "another workload");

    // The record of a run whose files give no 99th percentile, with another run's lines lent to it.
    let (small, lent_to) = (Dir::new(), self::ran());
    let lent = stated(Some(&lent_to), &all()).record;
    assert_eq!(read(&lent), result(None), "premise: ok by the record alone");
    std::fs::write(small.path().join(RECORD), format!("{lent}\n")).unwrap();
    filed_in(small.path(), &lent_to);
    let small_var = variables(small.path(), "1", &golden);
    assert_eq!(checked(&small_var), none, "lines that no judge prints");

    assert_eq!(
        checked(&variables(state.path(), "2", &judging.workload())),
        none
    );
    assert_eq!(judged_as(&var, KIND, &mut Refusing), 1);
    for lacks in [
        "KESTRIKE_CELL_RUN",
        "KESTRIKE_CELL_CYCLE",
        "KESTRIKE_CELL_STATE",
        "KESTRIKE_CELL_TOOLS",
        "KESTRIKE_CELL_TOP",
        "KESTRIKE_CELL_WORKLOAD",
    ] {
        let unnamed = |name: &str| var(name).filter(|_| name != lacks);
        assert_eq!(checked(&unnamed), (2, String::new()), "{lacks}");
    }
    let unpinned = |name: &str| match name {
        "KESTRIKE_CELL_TOOLS" => var("KESTRIKE_CELL_WORKLOAD"),
        _ => var(name),
    };
    assert_eq!(checked(&unpinned), (2, String::new()), "no program");
    let above = state.path().join("..").join("elsewhere");
    let above = variables(&above, "1", &judging.workload());
    assert_eq!(checked(&above), (2, String::new()));

    let other = lacking(&whole, "", "journal_run");
    std::fs::write(state.path().join(RECORD), other.to_string()).unwrap();
    assert_eq!(checked(&var), none);
    std::fs::remove_file(state.path().join(RECORD)).unwrap();
}

/// The cases call `judged_as` directly, so this case holds the entry's order in its text: `judged` sets the process to take a write at its file size limit as an error ahead of the case, so such a write of the line ends the case with exit 1.
#[test]
fn the_entry_sets_limits_as_errors_ahead_of_the_case() {
    let source = include_str!("judged.rs");
    let entry = source.split("\nfn judged() {\n").nth(1).expect("the entry");
    let limits = entry.find("limits_as_errors()").expect("the limits");
    let case = entry.find("judged_as(").expect("the case");
    assert!(limits < case, "the limits stand ahead of the case");
}
