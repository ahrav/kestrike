//! Made and torn end and ready records against RECORDS: "a reader takes only a record the writer can have
//! made".
//!
//! The writer's form is taken from the module text and from the two records a scripted `serve` publishes: an
//! end record holds its fifteen facts in one order, then the time of each stage the start reached, in the
//! bring-up's order, then its verdict; a ready record holds six facts and the times of every stage, the
//! burst's last. RECORDS leaves the value of a stage's time to the record's reader, so the form here judges
//! which keys a record holds and in what order, and no time's value. The cases cut a writer's record at every
//! byte and change it one pair at a time, and hold each record the reader takes to that form.

use std::path::Path;

use super::super::bringup::ReleaseStage;
use super::super::bringup_tests::UP;
use super::super::hosted::{check, served_run};
use super::{Free, ROUTED, RUN, free, held, no_share, run_start, scratch, trusted};

/// The keys an end record opens with, in the writer's order.
const FACTS: [&str; 15] = [
    "format",
    "word",
    "run",
    "ready",
    "failed",
    "held",
    "page",
    "backing",
    "first",
    "arena",
    "environment",
    "share",
    "second",
    "third",
    "stayed",
];

/// The keys a ready record opens with, in the writer's order.
const READY_FACTS: [&str; 6] = ["format", "word", "run", "first", "second", "start_us"];

/// The release stages by the names format 1 holds.
const DOWN: [ReleaseStage; 12] = [
    ReleaseStage::PortBack,
    ReleaseStage::CallerStop,
    ReleaseStage::PortStop,
    ReleaseStage::ReceivePool,
    ReleaseStage::HeaderPool,
    ReleaseStage::PayloadPool,
    ReleaseStage::Undo,
    ReleaseStage::PortClose,
    ReleaseStage::CallerDetach,
    ReleaseStage::EnvironmentFinish,
    ReleaseStage::ViewDrop,
    ReleaseStage::ArenaRelease,
];

/// The pairs of `text` where every line ends with one line feed and holds an `=`.
fn pairs(text: &str) -> Option<Vec<(&str, &str)>> {
    let lines = text.strip_suffix('\n')?.split('\n');
    lines.map(|line| line.split_once('=')).collect()
}

/// Whether the keys of `timed` are the times of the first stages of the bring-up, in its order. No value is
/// judged: RECORDS leaves the times to the record's reader.
fn stage_times(timed: &[(&str, &str)]) -> bool {
    let stages = UP.map(|stage| format!("us.{stage:?}"));
    timed.len() <= stages.len()
        && timed
            .iter()
            .zip(&stages)
            .all(|((key, _), stage)| key == stage)
}

/// Whether `text` has the form of an end record the writer makes: the facts in order, a refused stage and a
/// held stage by a name of format 1, the times of the stages reached, and the verdict last. The values of the
/// counts and the verdict's agreement with them are the reader's to hold and are not judged here.
fn end_form(text: &str) -> bool {
    let Some(pairs) = pairs(text) else {
        return false;
    };
    let Some(((last, _), body)) = pairs.split_last() else {
        return false;
    };
    if *last != "ok" || body.len() < FACTS.len() {
        return false;
    }
    let (facts, timed) = body.split_at(FACTS.len());
    let keys = facts.iter().map(|(key, _)| *key);
    let fact = |key: &str| {
        facts
            .iter()
            .find(|(name, _)| *name == key)
            .map(|pair| pair.1)
    };
    let ups = UP.map(|stage| format!("{stage:?}"));
    let downs = DOWN.map(|stage| format!("{stage:?}"));
    let failed = fact("failed").is_some_and(|stage| {
        stage == "none" || stage == "unstarted" || ups.iter().any(|up| up == stage)
    });
    let held =
        fact("held").is_some_and(|stage| stage == "none" || downs.iter().any(|down| down == stage));
    keys.eq(FACTS) && failed && held && stage_times(timed)
}

/// Whether `text` has the form of a ready record a `serve` publishes: the six facts in order, then the time
/// of every stage of the bring-up.
fn ready_form(text: &str) -> bool {
    let Some(pairs) = pairs(text) else {
        return false;
    };
    if pairs.len() != READY_FACTS.len() + UP.len() {
        return false;
    }
    let (facts, timed) = pairs.split_at(READY_FACTS.len());
    facts.iter().map(|(key, _)| *key).eq(READY_FACTS) && stage_times(timed)
}

/// The line of a `check` over `state` beside a host's count of `host`.
fn check_line(state: &Path, host: Option<Free>) -> String {
    let mut count = || host.clone();
    check(Ok((&held(state), trusted())), &mut count)
}

/// Whether a `check` over `state` took its end record: every reason code but the one of no record.
fn end_taken(state: &Path, host: Option<Free>) -> bool {
    !check_line(state, host).contains("\"check:record\"")
}

/// The records one pair away from `whole`, each with the name of its change and the key it changes: each
/// pair removed, given a second time behind itself, exchanged with the pair behind it, and moved to the
/// record's head; an unknown pair ahead of each pair and behind the last; each value respelled, with a sign,
/// a leading zero, a space and a carriage return behind it, and as a word that is no number; and a line feed
/// more at the record's head and at its end.
fn one_pair_away(whole: &str) -> Vec<(&'static str, String, String)> {
    let lines: Vec<&str> = whole.strip_suffix('\n').unwrap().split('\n').collect();
    let joined = |lines: &[String]| lines.join("\n") + "\n";
    let owned = || {
        lines
            .iter()
            .map(|line| (*line).to_owned())
            .collect::<Vec<_>>()
    };
    let mut made = Vec::new();
    for at in 0..lines.len() {
        let (key, value) = lines[at].split_once('=').unwrap();
        let mut row = |change: &'static str, lines: &[String]| {
            made.push((change, key.to_owned(), joined(lines)));
        };
        let mut without = owned();
        without.remove(at);
        row("a pair removed", &without);
        let mut twice = owned();
        twice.insert(at, lines[at].to_owned());
        row("a pair given twice", &twice);
        if at + 1 < lines.len() {
            let mut exchanged = owned();
            exchanged.swap(at, at + 1);
            row("a pair behind its successor", &exchanged);
        }
        if at > 0 {
            let mut moved = owned();
            let line = moved.remove(at);
            moved.insert(0, line);
            row("a pair at the record's head", &moved);
        }
        let mut unknown = owned();
        unknown.insert(at, "made=1".to_owned());
        row("an unknown pair ahead of a pair", &unknown);
        let respelled = [
            ("a sign ahead of a value", format!("+{value}")),
            ("a zero ahead of a value", format!("0{value}")),
            ("a space behind a value", format!("{value} ")),
            ("a carriage return behind a value", format!("{value}\r")),
            ("a word in place of a value", "made".to_owned()),
            ("nothing in place of a value", String::new()),
        ];
        for (change, value) in respelled {
            let mut changed = owned();
            changed[at] = format!("{key}={value}");
            row(change, &changed);
        }
    }
    let mut behind = owned();
    behind.push("made=1".to_owned());
    let last = String::new();
    made.push((
        "an unknown pair behind the last",
        last.clone(),
        joined(&behind),
    ));
    made.push((
        "a second line feed at the record's end",
        last.clone(),
        format!("{whole}\n"),
    ));
    made.push((
        "a line feed at the record's head",
        last,
        format!("\n{whole}"),
    ));
    made
}

/// The changes of `unmade`, each with the count of its records.
fn by_change(unmade: &[(&'static str, String)]) -> Vec<(&'static str, usize)> {
    let mut changes: Vec<&'static str> = unmade.iter().map(|(change, _)| *change).collect();
    changes.sort_unstable();
    changes.dedup();
    let count = |change: &'static str| unmade.iter().filter(|(of, _)| *of == change).count();
    changes
        .into_iter()
        .map(|change| (change, count(change)))
        .collect()
}

/// A scripted `serve` that came up and stopped, with its counts returned: its state directory and the bytes of
/// its two records.
fn served(name: &str) -> (std::path::PathBuf, String, String) {
    let state = scratch(name);
    let counts = no_share(free(10), free(6), free(10));
    let shown = run_start("serve", &state, ROUTED, (None, None), &counts, true);
    assert!(shown.ok && shown.reported);
    let ready = std::fs::read_to_string(state.join("ready")).unwrap();
    let end = std::fs::read_to_string(state.join("end")).unwrap();
    (state, ready, end)
}

/// RECORDS: a record cut short reads as no record, at every byte: the end record of a served start cut behind
/// each of its bytes but the last is taken by no `check`, and its ready record cut the same way names no run.
/// A reader that takes a record cut inside a pair, or at a pair's end ahead of the last, fails here.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_record_cut_behind_any_byte_but_its_last_is_no_record() {
    let (state, ready, end) = served("made-cut");
    assert!(
        end_form(&end) && ready_form(&ready),
        "the premise: the writer's own records have its form"
    );
    assert!(
        end_taken(&state, free(10)),
        "the premise: the whole end record is taken"
    );
    let run = served_run(&held(&state), trusted());
    assert!(
        run.is_some(),
        "the premise: the whole ready record names its run"
    );
    let mut taken = Vec::new();
    for kept in 0..end.len() {
        std::fs::write(state.join("end"), &end[..kept]).unwrap();
        if end_taken(&state, free(10)) {
            taken.push(format!("end cut to {kept} of {} bytes", end.len()));
        }
    }
    for kept in 0..ready.len() {
        std::fs::write(state.join("ready"), &ready[..kept]).unwrap();
        if served_run(&held(&state), trusted()).is_some() {
            taken.push(format!("ready cut to {kept} of {} bytes", ready.len()));
        }
    }
    let _ = std::fs::remove_dir_all(&state);
    assert!(taken.is_empty(), "{taken:#?}");
}

/// RECORDS states that a reader takes only a record the writer can have made. Of the 596 records one pair
/// away from a served start's two records, the readers take 184 that lack the writer's form, under four
/// changes and no other: an unknown pair ahead of any pair, a pair exchanged with the one behind it, a pair
/// moved to the record's head, and the time of a stage ahead of the last one removed. Each count follows by
/// hand from a reader that looks up the pairs it judges by their keys and holds the record's last pair alone
/// to its place: the end record's 32 pairs take an unknown pair ahead of each, 30 exchanges and 30 moves that
/// leave the verdict last, and the removal of each of the 15 times ahead of the burst's; the ready record's
/// 22 pairs take an unknown pair ahead of each, 20 exchanges and 20 moves that leave the burst's time last,
/// and the same 15 removals. Each taken end record gives `check` the line the writer's record gives, and
/// each taken ready record names the writer's run, so none changes a verdict or a binding. A reader that
/// holds a record to the writer's keys in the writer's order takes none of the 184, and this case then fails
/// with the counts it took.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_readers_take_an_unknown_pair_another_order_and_a_missing_stage_time_beyond_the_writer_s_form()
 {
    let (state, ready, end) = served("made-pairs");
    // The writer's own records: the line `check` gives for the end record, and the run the ready record names.
    let whole = check_line(&state, free(10));
    assert!(whole.contains("\"ok\": true"), "{whole}");
    let run = served_run(&held(&state), trusted());
    assert_eq!(run.as_deref(), Some(RUN));
    let (mut of_end, mut of_ready) = (Vec::new(), Vec::new());
    let mut tried = 0;
    for (change, key, text) in one_pair_away(&end) {
        tried += 1;
        std::fs::write(state.join("end"), &text).unwrap();
        let line = check_line(&state, free(10));
        if !line.contains("\"check:record\"") && !end_form(&text) {
            assert_eq!(
                line, whole,
                "{change}, {key}: the line of the writer's record"
            );
            of_end.push((change, key));
        }
    }
    for (change, key, text) in one_pair_away(&ready) {
        tried += 1;
        std::fs::write(state.join("ready"), &text).unwrap();
        let named = served_run(&held(&state), trusted());
        if named.is_some() && !ready_form(&text) {
            assert_eq!(
                named, run,
                "{change}, {key}: the run of the writer's record"
            );
            of_ready.push((change, key));
        }
    }
    let _ = std::fs::remove_dir_all(&state);
    assert_eq!(tried, 596, "the records one pair away from the two records");
    let changes = |head: usize, exchanged: usize, unknown: usize| {
        [
            ("a pair at the record's head", head),
            ("a pair behind its successor", exchanged),
            ("a pair removed", 15),
            ("an unknown pair ahead of a pair", unknown),
        ]
    };
    assert_eq!(by_change(&of_end), changes(30, 30, 32), "{of_end:?}");
    assert_eq!(by_change(&of_ready), changes(20, 20, 22), "{of_ready:?}");
}
