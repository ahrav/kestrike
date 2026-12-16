use std::collections::BTreeSet;
use std::io::Write;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::super::cell::commands;
use super::super::cell::exercise::{Exercise, record_name};
use super::super::cell::ledger::{Book, Ledger};
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::Op;
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Fate, Pattern as Acts};
use super::super::cell::sim::{CYCLE, RUN};
use super::super::cell::state;
use super::capture::{Form, Mutation, capturing, held_at, mutating, mutation, removed, settling};
use super::commands_tests::rebooted;
use super::crash::{Interrupted, Recovered, Timing, filling, leaves, ruled, unreached};
use super::crash_tests::{Cycle, KEYS, SESSION, armed, check, rows_of, tagged, tenure};
use super::instants::{Checkpoint, Given, Instant, Loaded, Record, line};
use super::ops::{PLANT, Plant};
use super::owner_tests::{Doubled, rig, shape};
use super::passes::Removal;
use crate::storage::owner_fixture::TestPlatform;

/// The lines a command printed, which a case reads while the command still holds the writer.
#[derive(Clone, Default)]
struct Out(Arc<Mutex<Vec<u8>>>);

impl Out {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn given(instant: Instant) -> Given {
    Given {
        instant: Some(instant),
        ..Given::default()
    }
}

/// `fill` runs the cycle's fill, which leaves its tail where `leave` says so, and returns its exit.
fn fill(exercise: &Exercise, given: &Given, leave: bool) -> i32 {
    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
    let mut out = Vec::new();
    let exit = filling(exercise, given, leave, commands::remote, timing, &mut out);
    assert_eq!(
        out, b"",
        "a fill under a pass instant or none relays nothing"
    );
    exit
}

/// `capture` runs the command, whose clock passes its limit once the `INSTANT` line stands, and returns its exit
/// with the lines it printed.
fn capture(exercise: &Exercise, given: &Given) -> (i32, Vec<String>) {
    let out = Out::default();
    let printed = out.clone();
    let mut clock = move || match printed.text().contains("\nINSTANT ") {
        true => Some(u64::MAX),
        false => clock_us(),
    };
    let exit = capturing(exercise, given, &mut clock, &mut out.clone());
    let text = out.text();
    let lines = text.lines().filter(|line| !line.is_empty());
    (exit, lines.map(str::to_owned).collect())
}

fn mutate(exercise: &Exercise, given: &Given) -> i32 {
    mutating(exercise, given, commands::remote, &mut clock_us)
}

fn settle(exercise: &Exercise, form: Form) -> i32 {
    settling(exercise, Some(form), commands::remote, &mut clock_us)
}

/// `judged` runs `check` behind start 2 and returns its exit, its `RESULT` object and the report it left.
fn judged(exercise: &Exercise) -> (i32, Option<Value>, Value) {
    let (exit, out) = check(exercise);
    let name = record_name("check", 2);
    let report = state::read(&exercise.base.state, &name).unwrap();
    let report = serde_json::from_str(report.expect("the check report").trim_end()).unwrap();
    (exit, tagged(&out, "RESULT"), report)
}

/// The cycle's ledger, as a command's thread reads it.
fn ledger(exercise: &Exercise) -> Ledger {
    let held = Book::open(&exercise.base.state, &exercise.header()).unwrap();
    held.expect("the cycle's ledger").0
}

/// The record of the owner of start 1, as a command's thread reads it.
fn record(exercise: &Exercise) -> Option<Record> {
    Record::read(&exercise.base.state, &exercise.base, 1).unwrap()
}

/// The rows of the ledger as acts.
fn rows(ledger: &Ledger) -> Vec<Act> {
    let act = |line: &super::super::cell::ledger::Line| Act {
        op: line.op,
        key: line.key,
        version: line.version,
    };
    ledger.lines.iter().map(act).collect()
}

#[test]
fn a_crash_at_a_held_pass_relays_the_hold_and_the_check_reads_the_checkpoint_the_record_names() {
    for instant in [
        Instant::WalkDone,
        Instant::UnitWritten,
        Instant::UnitsVerified,
        Instant::PublishSubmitted,
        Instant::PublishCommitted,
    ] {
        let (word, given) = (instant.word(), given(instant));
        let cycle = Cycle::new();
        let (exercise, dir, base) = (&cycle.exercise, cycle.dir(), cycle.base());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (first, (filled, (captured, lines)), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                let filled = fill(exercise, &given, false);
                let captured = capture(exercise, &given);
                kill.store(true, Ordering::Release);
                (filled, captured)
            });
        assert_eq!((filled, captured, parks), (0, 0, 0), "{word}: {first:?}");
        let record = cycle.record(1).expect("the owner's record");
        let relayed = [
            format!("HELD {}", line(&record).trim_end()),
            format!("INSTANT {word}"),
        ];
        assert_eq!(lines, relayed, "{word}: the record, then the instant alone");
        let pass = record.pass.clone().expect("the pass of the record");
        assert!(
            pass.held && pass.reached && pass.stage == word,
            "{record:?}"
        );
        let sent = cycle.acts.steps().count();
        assert_eq!(
            cycle.ledger().lines.len(),
            sent,
            "{word}: the fill sent the pattern"
        );
        let named = match instant {
            Instant::PublishCommitted => pass.committed,
            _ => pass.before,
        };
        let named = named.expect("the checkpoint the record names");
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (second, (whole, strayed, unheld, behind), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
                let behind = (capture(exercise, &given), settle(exercise, Form::Published));
                let whole = judged(exercise);
                let loaded = Loaded::read(dir, base, 2).unwrap().unwrap();
                let other = Checkpoint {
                    capture: named.capture + 7,
                    ..named
                };
                let another = Loaded::of((RUN, CYCLE, 2), Some(other));
                let name = record_name("loaded", 2);
                state::publish(dir, &name, line(&another).as_bytes()).unwrap();
                let strayed = judged(exercise);
                state::publish(dir, &name, line(&loaded).as_bytes()).unwrap();
                let mut unheld = record.clone();
                unheld.pass.as_mut().unwrap().reached = false;
                let name = record_name("instant", 1);
                state::publish(dir, &name, line(&unheld).as_bytes()).unwrap();
                (whole, strayed, judged(exercise), behind)
            });
        assert_eq!(
            behind,
            ((1, Vec::new()), 1),
            "{word}: a start behind an earlier one holds no pass to capture or to release"
        );
        assert_eq!(
            (second.open, &second.stopped),
            (Opened::Warm, &Stopped::Clean),
            "{word}: {second:?}"
        );
        let (exit, result, report) = whole;
        let result = result.expect("a RESULT line");
        assert_eq!((exit, result["ok"].as_bool()), (0, Some(true)), "{report}");
        let named = serde_json::to_value(named).unwrap();
        assert_eq!(
            (&report["checkpoint_named"], &report["checkpoint_loaded"]),
            (&named, &named),
            "{word}: {report}"
        );
        assert_eq!(
            (&report["instant"], &report["no_result"], &report["removal"]),
            (&json!(word), &Value::Null, &Value::Null)
        );
        let (exit, result, report) = strayed;
        let result = result.expect("a RESULT line");
        assert_eq!(
            (exit, &result["ok"], &result["reason_code"]),
            (0, &json!(false), &json!("check:checkpoint")),
            "{word}: a start that loaded another checkpoint than the record names: {report}"
        );
        let (exit, result, report) = unheld;
        assert_eq!((exit, result), (1, None), "{word}: {report}");
        let why = report["no_result"].as_str().unwrap();
        assert!(why.contains("does not show the pass held"), "{why}");
    }
}

#[test]
fn a_mutation_under_a_held_pass_lands_a_row_for_each_act_and_a_settled_publish_is_what_the_next_start_loads()
 {
    for (instant, form) in [
        (Instant::WalkDone, Form::Held),
        (Instant::UnitsVerified, Form::Published),
    ] {
        let (word, given) = (instant.word(), given(instant));
        let cycle = Cycle::new();
        let exercise = &cycle.exercise;
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (first, done, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            let filled = fill(exercise, &given, true);
            let unheld = mutate(exercise, &given);
            let left = ledger(exercise);
            let (captured, _) = capture(exercise, &given);
            let mutated = mutate(exercise, &given);
            let landed = record(exercise);
            let settled = settle(exercise, form);
            kill.store(true, Ordering::Release);
            (filled, unheld, left, captured, mutated, landed, settled)
        });
        let (filled, unheld, left, captured, mutated, landed, settled) = done;
        assert_eq!((filled, captured), (0, 0), "{word}: {first:?}");
        assert_eq!(
            unheld, 1,
            "{word}: a mutation sends nothing while the record shows no hold at the stage"
        );
        let first_fills: Vec<Act> = cycle.acts.steps().take(KEYS as usize - 1).collect();
        assert_eq!(rows(&left), first_fills, "{word}: the fill left its tail");
        assert_eq!((mutated, settled), (0, 0), "{word}: {first:?}");
        let sent = mutation(&cycle.acts, &left, Some(instant)).unwrap();
        assert_eq!(
            sent.unanswered, None,
            "{word}: a running lane answers each act"
        );
        let sent = sent.acked;
        let fate = |act: &Act| cycle.acts.fate(act.key);
        let last_fill = sent[0] == cycle.acts.steps().nth(KEYS as usize - 1).unwrap();
        let refill = (sent.iter()).any(|act| act.op == Op::Fill && fate(act) == Fate::Twice);
        let gone = |act: &Act| act.op == Op::Invalidate && fate(act) == Fate::Invalidated;
        assert!(
            last_fill && refill && sent.iter().any(gone),
            "{word}: a fill, a refill and an invalidation for good land: {sent:?}"
        );
        let written = cycle.ledger();
        assert_eq!(
            rows(&written)[left.lines.len()..],
            sent,
            "{word}: a row for each act"
        );
        let landed = landed.expect("the record behind the mutation");
        let acked = written.lines.len() as u64;
        assert_eq!((landed.acked, landed.owed), (acked, acked), "{landed:?}");
        let held = landed.pass.as_ref().expect("the pass of the record");
        assert!(
            held.held && held.stage == word,
            "{word}: the mutation landed under the hold"
        );
        assert_eq!(
            landed.removal, None,
            "{word}: a running lane acknowledges: {landed:?}"
        );
        let last = cycle.record(1).expect("the last record");
        let pass = last.pass.as_ref().expect("the pass of the record");
        let named = match form {
            Form::Held => {
                assert_eq!(pass.committed, None, "{word}: {last:?}");
                pass.before
            }
            Form::Published => {
                assert!(pass.committed.is_some() && pass.committed != pass.before);
                pass.committed
            }
        };
        assert!(pass.reached, "{word}: {last:?}");
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (second, (exit, result, report), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
                judged(exercise)
            });
        assert_eq!(second.open, Opened::Warm, "{word}: {second:?}");
        let result = result.expect("a RESULT line");
        assert_eq!(
            (exit, result["ok"].as_bool()),
            (0, Some(true)),
            "{word}: {report}"
        );
        let named = serde_json::to_value(named).unwrap();
        assert_eq!(report["checkpoint_loaded"], named, "{word}: {report}");
        assert_eq!(report["missed_fills"], json!(0), "{word}: {report}");
    }
}

#[test]
fn a_mutation_under_a_held_lane_leaves_its_invalidation_taken_with_no_row_and_a_settled_cycle_appends_it()
 {
    const WAIT_US: u64 = 300_000;
    for form in [Form::Held, Form::Published] {
        let instant = Instant::PublishSubmitted;
        let given = given(instant);
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        PLANT.with(|planted| {
            *planted.borrow_mut() = Plant {
                wait_us: Some(WAIT_US),
                ..Plant::default()
            }
        });
        let (first, done, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            let filled = fill(exercise, &given, true);
            let (captured, _) = capture(exercise, &given);
            let mutated = mutate(exercise, &given);
            let (taken, left) = (record(exercise), ledger(exercise));
            let settled = settle(exercise, form);
            kill.store(true, Ordering::Release);
            (filled, captured, mutated, taken, left, settled)
        });
        let (filled, captured, mutated, taken, left, settled) = done;
        assert_eq!(
            (filled, captured, mutated, settled),
            (0, 0, 0, 0),
            "{form:?}: {first:?}"
        );
        let acts = cycle.acts.acts();
        let (fill_of_last, gone) = (acts[KEYS as usize - 1], acts[KEYS as usize]);
        assert_eq!(
            gone.op,
            Op::Invalidate,
            "the pattern's first act behind its first fills"
        );
        assert_eq!(
            rows(&left)[KEYS as usize - 1..],
            [fill_of_last],
            "the fill has its row and the invalidation none"
        );
        let taken = taken.expect("the record behind the mutation");
        let removal = Removal {
            key: gone.key,
            version: gone.version,
            persisted: true,
        };
        assert_eq!(taken.removal, Some(removal), "{form:?}: {taken:?}");
        assert_eq!((taken.acked, taken.owed), (KEYS, KEYS), "{taken:?}");
        let last = cycle.record(1).expect("the last record");
        let pass = last.pass.clone().expect("the pass of the record");
        let written = cycle.ledger();
        let named = match form {
            Form::Held => {
                assert_eq!(rows(&written), rows(&left), "the form held sends nothing");
                assert_eq!((last.removal, pass.committed), (Some(removal), None));
                pass.before
            }
            Form::Published => {
                assert_eq!(
                    rows(&written)[KEYS as usize..],
                    [gone],
                    "the row behind the release"
                );
                assert_eq!(last.removal, None, "{last:?}");
                assert!(pass.committed.is_some() && pass.committed != pass.before);
                pass.committed
            }
        };
        let hit = (0..KEYS).find(|key| *key != gone.key).unwrap();
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (second, (whole, served), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
                let whole = judged(exercise);
                let mut other = last.clone();
                other.removal = Some(Removal {
                    key: hit,
                    ..removal
                });
                let name = record_name("instant", 1);
                state::publish(dir, &name, line(&other).as_bytes()).unwrap();
                (whole, judged(exercise))
            });
        assert_eq!(second.open, Opened::Warm, "{form:?}: {second:?}");
        let (exit, result, report) = whole;
        let result = result.expect("a RESULT line");
        assert_eq!(
            (exit, result["ok"].as_bool()),
            (0, Some(true)),
            "{form:?}: {report}"
        );
        let named = serde_json::to_value(named).unwrap();
        assert_eq!(report["checkpoint_loaded"], named, "{form:?}: {report}");
        let stated = match form {
            Form::Held => json!({
                "key": gone.key, "version": gone.version, "persisted": true, "answered": "miss",
            }),
            Form::Published => Value::Null,
        };
        assert_eq!(report["removal"], stated, "{form:?}: {report}");
        let (exit, result, report) = served;
        let result = result.expect("a RESULT line");
        assert_eq!(
            (exit, &result["ok"], &result["reason_code"]),
            (0, &json!(false), &json!("check:persisted-removal-served")),
            "{form:?}: a hit of a key whose removal the record names persisted: {report}"
        );
        assert_eq!(report["removal"]["answered"], json!("hit"), "{report}");
    }
}

fn checkpoint(capture: u32) -> Checkpoint {
    Checkpoint {
        slot: capture % 2,
        session: SESSION,
        capture,
        units: 1,
    }
}

/// The owner counts an act as owed where the journal's end, sampled at the act's acknowledgment, lies at or below
/// the persisted prefix. A count taken at the certified end would leave this fill out: its journal record
/// enters the log behind the hold, above the head that stood there, and the certified end cannot pass that head
/// while the lane is held, since the lane runs one job at a time and the held Publish is that job.
#[test]
fn a_fill_acknowledged_under_a_held_lane_is_owed_at_the_persisted_prefix_while_the_certified_end_stands_still()
 {
    const WAIT_US: u64 = 300_000;
    let instant = Instant::PublishSubmitted;
    let given = given(instant);
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    PLANT.with(|planted| {
        *planted.borrow_mut() = Plant {
            wait_us: Some(WAIT_US),
            ..Plant::default()
        }
    });
    let (first, done, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let filled = fill(exercise, &given, true);
        let (captured, _) = capture(exercise, &given);
        let held = record(exercise);
        let mutated = mutate(exercise, &given);
        let behind = record(exercise);
        kill.store(true, Ordering::Release);
        (filled, captured, mutated, held, behind)
    });
    let (filled, captured, mutated, held, behind) = done;
    assert_eq!((filled, captured, mutated), (0, 0, 0), "{first:?}");
    let held = held.expect("the record of the hold");
    let behind = behind.expect("the record behind the fill");
    assert!(held_at(&held, instant) && held_at(&behind, instant));
    assert_eq!(
        (behind.acked, behind.owed),
        (held.acked + 1, held.acked + 1),
        "the fill of the last key is acknowledged under the hold and counted as owed: {behind:?}"
    );
    assert_eq!(
        behind.journal.certified, held.journal.certified,
        "the held lane runs no suffix step, so the certified end stands still: {held:?} {behind:?}"
    );
    assert!(
        behind.journal.certified <= held.journal.head,
        "the certified end lies at or below the head that stood at the hold: {held:?} {behind:?}"
    );
    assert!(
        held.journal.head < behind.journal.persisted,
        "the fill's journal record lies above that head and inside the persisted prefix: {held:?} {behind:?}"
    );
}

/// The record of an owner that a pass instant armed: two acknowledged and owed acts, the pass with the
/// checkpoints it names, and the invalidation that stands taken.
fn pass_record(
    (word, reached): (&str, bool),
    (before, committed): (Option<Checkpoint>, Option<Checkpoint>),
    removal: Option<Removal>,
) -> Record {
    let record = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1,
        "instant": "asked", "ask": 3, "session": SESSION,
        "outstanding": {"payload_writes": 0, "metadata_commands": 0, "table_commands": 0},
        "journal": {"certified": 0, "persisted": 9, "head": 9},
        "acked": 2, "owed": 2, "in_flight": null, "ranges": [], "unlisted_rise": 0,
        "reuse": null,
        "pass": {
            "stage": word, "unit": null, "held": reached, "turns": 4, "reached": reached,
            "before": before, "committed": committed,
        },
        "removal": removal,
    });
    serde_json::from_value(record).unwrap()
}

/// The verdict of [`ruled`] over a standing verdict that holds, for a cycle interrupted under `word` with
/// `record`, a ledger of two fills of the interrupted session, and the keys of `missed`.
fn verdict(
    cycle: (&str, Option<Record>),
    recovered: Recovered,
    missed: &[u64],
) -> (Result<String, String>, Value) {
    verdict_beside(cycle, recovered, (missed, None))
}

/// [`verdict`] beside `flight`: the pattern's first act with no ledger row, where that act is an invalidation.
fn verdict_beside(
    (word, record): (&str, Option<Record>),
    recovered: Recovered,
    (missed, flight): (&[u64], Option<(usize, u64)>),
) -> (Result<String, String>, Value) {
    let interrupted = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed(word, None)),
        record,
    };
    let ledger = rows_of(&[(Op::Fill, 0, 1, SESSION), (Op::Fill, 1, 1, SESSION)]);
    let missed: BTreeSet<u64> = missed.iter().copied().collect();
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let report = json!({"missed_fills": missed.len(), "result": result});
    let starts = std::slice::from_ref(&interrupted);
    let read = (&ledger, (2, 2), flight);
    let (report, verdict) = ruled(starts, &recovered, None, read, &missed, (result, report));
    let reason = |result: Value| result["reason_code"].as_str().unwrap().to_owned();
    (verdict.map(reason), report)
}

fn warm(loaded: Option<Option<Checkpoint>>) -> Recovered {
    Recovered {
        open: Opened::Warm,
        loaded,
    }
}

#[test]
fn a_recovery_from_another_checkpoint_than_the_record_names_or_with_no_warm_open_reads_check_checkpoint()
 {
    let (earlier, new) = (checkpoint(1), checkpoint(2));
    let held = |word: &str| pass_record((word, true), (Some(earlier), None), None);
    let reason = |record: Record, recovered: Recovered| {
        let word = record.pass.as_ref().unwrap().stage.clone();
        verdict((&word, Some(record)), recovered, &[]).0
    };
    let (passes, fails) = (
        Ok("opened warm".to_owned()),
        Ok("check:checkpoint".to_owned()),
    );
    for word in [
        "walk-done",
        "unit-written",
        "units-verified",
        "publish-submitted",
    ] {
        assert_eq!(
            reason(held(word), warm(Some(Some(earlier)))),
            passes,
            "{word}"
        );
        assert_eq!(
            reason(held(word), warm(Some(Some(new)))),
            fails,
            "{word}: the new one"
        );
        assert_eq!(
            reason(held(word), warm(Some(None))),
            fails,
            "{word}: none loaded"
        );
        let unloaded = reason(held(word), warm(None)).unwrap_err();
        assert!(
            unloaded.contains("left no record of the checkpoint it loaded"),
            "{word}: a judged start with no loaded record is no result: {unloaded}"
        );
        let cold = Recovered {
            open: Opened::Cold,
            loaded: Some(Some(earlier)),
        };
        assert_eq!(
            reason(held(word), cold),
            fails,
            "{word}: an open that is not warm"
        );
    }
    let committed = |word: &str| pass_record((word, true), (Some(earlier), Some(new)), None);
    for word in ["publish-committed", "walk-done"] {
        assert_eq!(
            reason(committed(word), warm(Some(Some(new)))),
            passes,
            "{word}"
        );
        assert_eq!(
            reason(committed(word), warm(Some(Some(earlier)))),
            fails,
            "{word}"
        );
    }
    let mut published = committed("walk-done");
    published.pass.as_mut().unwrap().held = false;
    assert_eq!(
        reason(published, warm(Some(Some(new)))),
        passes,
        "a released pass whose Publish committed is judged by the new checkpoint"
    );
    let (_, report) = verdict(
        ("walk-done", Some(held("walk-done"))),
        warm(Some(Some(new))),
        &[],
    );
    assert_eq!(
        (&report["checkpoint_named"], &report["checkpoint_loaded"]),
        (&json!(earlier), &json!(new)),
        "{report}"
    );
    assert_eq!(report["result"]["reason_code"], json!("check:checkpoint"));
    let unheld = pass_record(("idle", false), (Some(earlier), None), None);
    let (unreached_at, report) =
        verdict(("walk-done", Some(unheld)), warm(Some(Some(earlier))), &[]);
    let why = unreached_at.unwrap_err();
    assert!(
        why.contains("does not show the pass held at walk-done"),
        "{why}"
    );
    assert_eq!(
        report["result"],
        Value::Null,
        "a cycle that missed its stage is no result"
    );
    let (unrecorded, _) = verdict(("walk-done", None), warm(Some(Some(earlier))), &[]);
    assert!(unrecorded.unwrap_err().contains("left no record"));
    let mut released = held("walk-done");
    released.pass.as_mut().unwrap().held = false;
    let (unsettled, _) = verdict(
        ("walk-done", Some(released)),
        warm(Some(Some(earlier))),
        &[],
    );
    let why = unsettled.unwrap_err();
    assert!(
        why.contains("released at walk-done with no Publish committed"),
        "a recovery behind a released pass that committed nothing may load either checkpoint: {why}"
    );
    let back_idle = pass_record(("idle", true), (Some(earlier), None), None);
    let (unsettled, _) = verdict(
        ("walk-done", Some(back_idle)),
        warm(Some(Some(earlier))),
        &[],
    );
    assert!(
        unsettled.is_err_and(|why| why.contains("released at walk-done")),
        "a released pass that came back idle with no commit is held again as the idle pass, and is no result"
    );
    // The rules in their order: a strayed load is named ahead of a served removal and of a missed fill.
    let removal = Removal {
        key: 1,
        version: 1,
        persisted: true,
    };
    let served = pass_record(
        ("publish-submitted", true),
        (Some(earlier), None),
        Some(removal),
    );
    let strayed = warm(Some(Some(new)));
    let (first, _) = verdict(("publish-submitted", Some(served)), strayed, &[0]);
    assert_eq!(first, fails, "ahead of both other rules");
    let payload = "payload-write-outstanding";
    let mut parked = pass_record((payload, true), (Some(earlier), None), None);
    parked.instant = payload.to_owned();
    let interrupted = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed(payload, None)),
        record: Some(parked),
    };
    let no_ledger = rows_of(&[]);
    let why = unreached(&interrupted, None, (2, 2), &no_ledger).unwrap_or_default();
    assert!(
        why.contains("0 device operations"),
        "a held instant keeps its own rule: {why}"
    );
}

#[test]
fn a_key_whose_invalidation_stood_taken_is_judged_by_the_record_and_left_out_of_the_missed_fill_rule()
 {
    let earlier = checkpoint(1);
    let taken = |key: u64, persisted: bool| {
        let removal = Removal {
            key,
            version: 1,
            persisted,
        };
        let word = "publish-submitted";
        pass_record((word, true), (Some(earlier), None), Some(removal))
    };
    let rule = |record: Record, missed: &[u64]| {
        let recovered = warm(Some(Some(earlier)));
        let (reason, report) = verdict(("publish-submitted", Some(record)), recovered, missed);
        (reason.unwrap(), report)
    };
    let (reason, report) = rule(taken(1, true), &[]);
    assert_eq!(reason, "check:persisted-removal-served");
    let stated = json!({"key": 1, "version": 1, "persisted": true, "answered": "hit"});
    assert_eq!(report["removal"], stated, "{report}");
    let (reason, report) = rule(taken(1, true), &[1]);
    assert_eq!(
        reason, "opened warm",
        "a persisted removal whose key misses: {report}"
    );
    assert_eq!(report["removal"]["answered"], json!("miss"));
    let counts = |report: &Value| {
        let members = [
            "missed_fills",
            "missed_noted",
            "missed_failing",
            "missed_passing",
        ];
        members.map(|member| report[member].as_u64().unwrap())
    };
    assert_eq!(
        counts(&report),
        [1, 1, 0, 0],
        "the key is counted with the standing check's misses and judged by neither arm of the rule"
    );
    for (missed, answered) in [(&[][..], "hit"), (&[1][..], "miss")] {
        let (reason, report) = rule(taken(1, false), missed);
        assert_eq!(
            reason, "opened warm",
            "a removal above the prefix passes a {answered}"
        );
        assert_eq!(report["removal"]["answered"], json!(answered), "{report}");
        assert_eq!(report["removal"]["persisted"], json!(false));
    }
    let none = pass_record(("publish-submitted", true), (Some(earlier), None), None);
    let (reason, report) = rule(none.clone(), &[1]);
    assert_eq!(
        reason, "check:missed-fill",
        "the same miss with no invalidation taken is an owed fill that missed: {report}"
    );
    assert_eq!(counts(&report), [1, 1, 1, 0]);
    let cycle = ("publish-submitted", Some(none));
    let unsent = (&[1][..], Some((2, 1)));
    let (reason, report) = verdict_beside(cycle, warm(Some(Some(earlier))), unsent);
    assert_eq!(
        reason,
        Ok("check:missed-fill".to_owned()),
        "behind a pass instant an invalidation with no row was never sent, and excuses no miss: {report}"
    );
    let mut unarmed = pass_record(("idle", false), (None, None), None);
    unarmed.pass = None;
    let no_instant = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: None,
        record: Some(unarmed),
    };
    let ledger = rows_of(&[(Op::Fill, 0, 1, SESSION), (Op::Fill, 1, 1, SESSION)]);
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let report = json!({"missed_fills": 1, "result": result});
    let read = (&ledger, (2, 2), Some((2, 1)));
    let starts = std::slice::from_ref(&no_instant);
    let missed = BTreeSet::from([1]);
    let (_, verdict) = ruled(starts, &warm(None), None, read, &missed, (result, report));
    assert_eq!(
        verdict.map(|result| result["reason_code"].clone()),
        Ok(json!("check:missed-fill")),
        "with no instant the fill ended ahead of the kill, so no invalidation was in flight"
    );
    // Behind a held instant the kill cuts the fill, and the invalidation it had sent binds behind the rows.
    let payload = "payload-write-outstanding";
    let mut parked = pass_record((payload, true), (None, None), None);
    (parked.instant, parked.ask, parked.pass) = (payload.to_owned(), None, None);
    parked.outstanding.payload_writes = 1;
    let cut = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed(payload, None)),
        record: Some(parked),
    };
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let report = json!({"missed_fills": 1, "result": result});
    let read = (&ledger, (2, 2), Some((2, 1)));
    let starts = std::slice::from_ref(&cut);
    let (report, verdict) = ruled(starts, &warm(None), None, read, &missed, (result, report));
    assert_eq!(
        verdict.map(|result| result["reason_code"].clone()),
        Ok(json!("opened warm")),
        "an invalidation in flight at a held instant may have taken the owed fill: {report}"
    );
    let (reason, report) = rule(taken(1, false), &[0, 1]);
    assert_eq!(
        reason, "check:missed-fill",
        "another key's miss stays under the rule"
    );
    assert_eq!(counts(&report), [2, 2, 1, 0]);
    let (reason, _) = rule(taken(1, true), &[0]);
    assert_eq!(
        reason, "check:persisted-removal-served",
        "a served removal is named ahead of another key's missed fill"
    );
}

#[test]
fn a_mutation_is_the_last_key_s_fill_and_the_acts_behind_it_through_both_fates_or_the_next_invalidation()
 {
    let classes = shape().classes.clone();
    let pattern = |seed: u64, keys: u64| Acts::new(seed, keys, classes.clone(), &[3, 1]).unwrap();
    let fates = |acts: &Acts| (0..acts.keys).map(|key| acts.fate(key)).collect::<Vec<_>>();
    let left = |acts: &Acts, rows: usize| {
        let row = |act: Act| (act.op, act.key, act.version, SESSION);
        let fills: Vec<_> = acts.steps().take(rows).map(row).collect();
        rows_of(&fills)
    };
    let both = (0..64).map(|seed| pattern(seed, 6)).find(|acts| {
        let fates = fates(acts);
        fates.contains(&Fate::Twice) && fates.contains(&Fate::Invalidated)
    });
    let acts = both.expect("a seed whose pattern holds both fates");
    let all = acts.acts();
    let ledger = left(&acts, 5);
    for instant in [None, Some(Instant::WalkDone), Some(Instant::UnitsVerified)] {
        let Mutation { acked, unanswered } = mutation(&acts, &ledger, instant).unwrap();
        assert_eq!(unanswered, None, "each act is acknowledged");
        let sent = acked;
        assert_eq!(
            sent[..],
            all[5..5 + sent.len()],
            "the acts in the pattern's order"
        );
        let refill = |act: &Act| act.op == Op::Fill && act.version == 2;
        let gone = |act: &Act| act.op == Op::Invalidate && acts.fate(act.key) == Fate::Invalidated;
        let (refill, gone) = (sent.iter().position(refill), sent.iter().position(gone));
        let last = refill.zip(gone).map(|(refill, gone)| refill.max(gone));
        assert_eq!(
            last,
            Some(sent.len() - 1),
            "through the later of the two: {sent:?}"
        );
    }
    let sent = mutation(&acts, &ledger, Some(Instant::PublishSubmitted)).unwrap();
    assert_eq!(
        (&sent.acked[..], sent.unanswered),
        (&all[5..6], Some(all[6])),
        "the fill, and the next invalidation unanswered"
    );
    assert_eq!((all[5].op, all[6].op), (Op::Fill, Op::Invalidate));
    for stage in [Instant::UnitWritten, Instant::Streaming] {
        let refused = mutation(&acts, &ledger, Some(stage)).unwrap_err();
        assert!(refused.contains("no mutation lands at"), "{refused}");
    }
    for rows in [0, 4, 6, all.len()] {
        let refused = mutation(&acts, &left(&acts, rows), None).unwrap_err();
        let ends = refused.contains("does not end ahead of the last key's fill");
        assert!(ends, "{rows} rows: {refused}");
    }
    let mut other = left(&acts, 5);
    other.lines[4].key = 0;
    let refused = mutation(&acts, &other, None);
    assert!(refused.is_err(), "rows that are not the pattern's acts");
    let lacking = (0..64).map(|seed| pattern(seed, 3)).find(|acts| {
        let fates = fates(acts);
        fates.contains(&Fate::Twice) != fates.contains(&Fate::Invalidated)
    });
    let lacking = lacking.expect("a seed whose pattern lacks one of the two fates");
    let ledger = left(&lacking, 2);
    let refused = mutation(&lacking, &ledger, Some(Instant::WalkDone)).unwrap_err();
    assert!(refused.contains("hold no key"), "{refused}");
    let next = mutation(&lacking, &ledger, Some(Instant::PublishSubmitted));
    assert_eq!(
        next.map(|sent| (sent.acked.len(), sent.unanswered.is_some())),
        Ok((1, true)),
        "the next invalidation needs one fate"
    );
    let once = |acts: &Acts| fates(acts).iter().all(|fate| *fate == Fate::Once);
    let kept = (0..64).map(|seed| pattern(seed, 2)).find(once);
    let kept = kept.expect("a seed whose pattern invalidates nothing");
    let none = mutation(&kept, &left(&kept, 1), Some(Instant::PublishSubmitted));
    let none = none.unwrap_err();
    assert!(none.contains("no invalidation stands behind"), "{none}");
}

#[test]
fn a_mutation_under_a_held_lane_ends_once_the_record_names_its_invalidation_inside_the_prefix_or_taken_at_the_limit()
 {
    let gone = Act {
        op: Op::Invalidate,
        key: 4,
        version: 1,
    };
    let record = |removal: Option<(u64, bool)>| {
        let removal = removal.map(|(key, persisted)| Removal {
            key,
            version: 1,
            persisted,
        });
        pass_record(
            ("publish-submitted", true),
            (Some(checkpoint(1)), None),
            removal,
        )
    };
    let waited = |record: &Record, at_limit: bool| {
        removed(record, gone, at_limit).map(|ended| ended.is_ok())
    };
    let ends = |removal: Option<(u64, bool)>, at_limit: bool| waited(&record(removal), at_limit);
    assert_eq!(
        ends(Some((4, true)), false),
        Some(true),
        "inside the prefix"
    );
    assert_eq!(ends(Some((4, true)), true), Some(true));
    assert_eq!(ends(Some((4, false)), false), None, "the command waits on");
    assert_eq!(
        ends(Some((4, false)), true),
        Some(true),
        "at the limit the record names the act as taken, above the prefix"
    );
    assert_eq!(ends(None, false), None);
    assert_eq!(
        ends(None, true),
        Some(false),
        "at the limit the owner took no invalidation"
    );
    assert_eq!(
        [ends(Some((5, true)), false), ends(Some((5, true)), true)],
        [None, Some(false)],
        "another key's removal is not the act's"
    );
    let mut later = record(Some((4, true)));
    later.removal.as_mut().unwrap().version = 2;
    assert_eq!(
        [waited(&later, false), waited(&later, true)],
        [None, Some(false)],
        "the key's removal at another version is not the act's"
    );
}

fn var(held: &[(&str, &str)]) -> impl Fn(&str) -> Option<std::ffi::OsString> {
    let held: Vec<(String, String)> = (held.iter())
        .map(|(short, value)| (format!("KESTRIKE_CELL_{short}"), (*value).to_owned()))
        .collect();
    move |name: &str| {
        let value = held.iter().find(|(held, _)| held == name);
        value.map(|(_, value)| std::ffi::OsString::from(value))
    }
}

#[test]
fn the_words_of_leave_and_form_are_read_and_a_command_given_no_word_or_another_instant_sends_nothing()
 {
    assert_eq!(leaves(&var(&[])), Ok(false));
    assert_eq!(leaves(&var(&[("LEAVE", "")])), Ok(false));
    assert_eq!(leaves(&var(&[("LEAVE", "mutation")])), Ok(true));
    let refused = Err("KESTRIKE_CELL_LEAVE".to_owned());
    assert_eq!(leaves(&var(&[("LEAVE", "all")])), refused);
    assert_eq!(Form::read(&var(&[])), Ok(None));
    assert_eq!(Form::read(&var(&[("FORM", "")])), Ok(None));
    assert_eq!(Form::read(&var(&[("FORM", "held")])), Ok(Some(Form::Held)));
    let published = Form::read(&var(&[("FORM", "published")]));
    assert_eq!(published, Ok(Some(Form::Published)));
    let refused = Err("KESTRIKE_CELL_FORM".to_owned());
    assert_eq!(Form::read(&var(&[("FORM", "Published")])), refused);
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let walk = given(Instant::WalkDone);
    cycle.started(1, &walk);
    let asked = || cycle.dir().join(record_name("ask", 1)).exists();
    let unreachable = |_: &Exercise, _: &Acts, _: &super::super::cell::rules::Opening| {
        Err::<super::commands_tests::Clocked, _>("no command connects".to_owned())
    };
    let mut out = Vec::new();
    let none = Given::default();
    assert_eq!(capturing(exercise, &none, &mut clock_us, &mut out), 0);
    assert_eq!(settling(exercise, None, unreachable, &mut clock_us), 0);
    assert_eq!(
        settling(exercise, Some(Form::Held), unreachable, &mut clock_us),
        0
    );
    assert!(
        !asked() && out.is_empty(),
        "no instant and no form ask the owner for nothing"
    );
    let parked = given(Instant::PayloadWrite);
    assert_eq!(capturing(exercise, &parked, &mut clock_us, &mut out), 2);
    let other = given(Instant::UnitsVerified);
    assert_eq!(
        capturing(exercise, &other, &mut clock_us, &mut out),
        2,
        "another instant"
    );
    assert_eq!(mutating(exercise, &other, unreachable, &mut clock_us), 2);
    for stage in [
        Instant::UnitWritten,
        Instant::PublishCommitted,
        Instant::Streaming,
    ] {
        let exit = mutating(exercise, &given(stage), unreachable, &mut clock_us);
        assert_eq!(exit, 2, "{}: no mutation lands there", stage.word());
    }
    let timing: Timing<'_> = (&mut clock_us, &mut |_| ());
    let left = filling(exercise, &parked, true, unreachable, timing, &mut out);
    assert_eq!(
        left, 2,
        "a fill given another instant than its start was armed with"
    );
    assert!(
        !asked() && out.is_empty(),
        "a refused command asks nothing and prints nothing"
    );
    let held = Cycle::new();
    held.started(1, &parked);
    let timing: Timing<'_> = (&mut clock_us, &mut |_| ());
    let left = filling(&held.exercise, &parked, true, unreachable, timing, &mut out);
    assert_eq!(
        left, 2,
        "a fill leaves its tail under a pass instant or none"
    );
}
