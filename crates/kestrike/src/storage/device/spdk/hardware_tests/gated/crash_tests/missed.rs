//! The cases of the record of the keys that a standing check missed and refilled, `cell-missed.<ordinal>`. The
//! standing check of the crash exercise's `check` repairs what it judges: behind an acknowledged refill the
//! key is served, so a second `check` of the start reads a hit where the first read the miss of a fill that
//! the recovery owed. The record is written under the ledger's lock, ahead of the first refill's send, and each
//! later `check` of the start judges its keys beside its own reads.
//!
//! Each cycle stands behind a kill and an open whose records read cold ([`cold`]), and the first check's
//! connection answers each read of one owed key with a miss. The second check is a call of its own, behind the
//! first's release of the ledger's lock, over a plain connection. No case here shows a recovery that lost a
//! key: the miss is the connection's, and the open's word is planted.
use super::super::super::cell::ledger::FAILED_SYNCS;
use super::*;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
/// What two checks of one start leave a case: what the first returned, the owed key, the session of start 2,
/// the ledger's count of rows ahead of the first check and behind it, the record of the missed keys as it
/// stood behind the first check, and the second check's exit, `RESULT` and report.
struct Twice<T> {
    first: T,
    key: u64,
    session: u64,
    rows: [usize; 2],
    record: Option<String>,
    second: (i32, Value, Value),
}
/// `twice` runs two checks of start 2 of a fresh cycle behind a kill and a cold open. `first` runs the first
/// check and is given the owed key, the first filled key of the ledger; the second runs over a plain
/// connection.
fn twice<T: Send>(first: impl FnOnce(&Exercise, u64) -> T + Send) -> Twice<T> {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    behind_a_kill(&cycle, || {
        cold(exercise, 2);
        let ledger = || {
            let held = Book::open(dir, &exercise.header()).unwrap();
            held.expect("the cycle's ledger").0
        };
        let before = ledger();
        let (key, _) = filled(&before)[0];
        let first = first(exercise, key);
        let rows = [before.lines.len(), ledger().lines.len()];
        let record = state::read(dir, &record_name("missed", 2)).unwrap();
        Twice {
            first,
            key,
            session: second_session(dir),
            rows,
            record,
            second: check_with(exercise, None, 2),
        }
    })
}
impl<T> Twice<T> {
    /// The record names the owed key alone, under the session of start 2.
    fn recorded(&self) {
        let record = self.record.as_deref();
        let record = record.expect("the record of the missed keys");
        let record: Value = serde_json::from_str(record.trim_end()).unwrap();
        assert_eq!(
            (
                &record["ordinal"],
                record["session"].as_u64(),
                &record["keys"]
            ),
            (&json!(2), Some(self.session), &json!([self.key])),
            "the record of the missed keys behind the first check: {record}"
        );
    }
    /// The second check fails the cycle on the recorded key alone. It exits 0 behind `check:missed-fill`. Its
    /// own reads missed no key, so the standing check counted no missed fill and the key was served: the one
    /// failing miss is the record's, outside the count that is held to `missed_fills`.
    fn failed_by_the_record(&self) {
        let (exit, result, report) = &self.second;
        let counts = [
            "missed_fills",
            "missed_noted",
            "missed_failing",
            "missed_passing",
        ]
        .map(|member| report[member].as_u64());
        assert_eq!(
            (*exit, result["ok"].as_bool(), &result["reason_code"]),
            (0, Some(false), &json!("check:missed-fill")),
            "the second check of a start whose first check refilled an owed key: {report}"
        );
        assert_eq!(
            counts,
            [Some(0), Some(0), Some(1), Some(0)],
            "the second check read a hit of the key, and the record's miss fails beside its reads: {report}"
        );
        assert_eq!(
            result_of(report),
            result,
            "the report holds the printed result"
        );
    }
}
/// A connection to the owner that answers each read of `key` with a miss.
fn missing(
    exercise: &Exercise,
    acts: &Acts,
    opening: &Opening,
    key: u64,
) -> Result<Changing<'static, impl Call + use<>>, String> {
    let call = commands::remote(exercise, acts, opening)?;
    let (miss, other, sent) = (Some(key), None, None);
    Ok(Changing {
        call,
        miss,
        other,
        sent,
    })
}
/// `checked_over` runs `check` over the connection that `connect` makes and returns its exit and its lines. It
/// reads no report, so it serves a check that publishes none.
fn checked_over<C: Call>(
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Acts, &Opening) -> Result<C, String>,
) -> (i32, String) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let mut out = Vec::new();
    let seams = (commands::answering, connect);
    let held = exercise.clone();
    let exit = checking(
        held,
        (own_euid(), None),
        &seen,
        seams,
        &mut clock_us,
        &mut out,
    );
    (exit, String::from_utf8(out).unwrap())
}
/// A whole first check fails the cycle on the owed key's miss, refills the key and publishes its failing
/// report. A second check of the start reads a hit of the key and fails the cycle all the same, by the record:
/// the record stays behind the first check's publication. A record kept in the first check's memory alone, and
/// one cleared at its publication, pass the cycle at the second check and put a passing report in the failing
/// one's place.
#[test]
fn a_second_check_fails_the_cycle_whose_first_check_failed_it_and_refilled_the_owed_key() {
    let twice = twice(|exercise, key| check_with(exercise, Some(key), 2));
    let (exit, result, report) = &twice.first;
    assert_eq!(
        (
            *exit,
            result["ok"].as_bool(),
            &result["reason_code"],
            report["missed_fills"].as_u64()
        ),
        (0, Some(false), &json!("check:missed-fill"), Some(1)),
        "the first check, whole: the owed key's miss fails the cycle: {report}"
    );
    assert_eq!(
        twice.rows[1],
        twice.rows[0] + 1,
        "premise: the first check refilled the key, and the row of its refill stands"
    );
    twice.failed_by_the_record();
    twice.recorded();
}
/// The first check ends between its standing check and its judgment: the hook between the two ends it by an
/// unwind, so it judges nothing and publishes nothing, and its standing check refilled the owed key. The
/// second check fails the cycle by the record.
#[test]
fn a_second_check_fails_the_cycle_whose_first_check_ended_behind_its_standing_check() {
    let twice = twice(|exercise, key| {
        STOOD.set(Some(Box::new(|| {
            resume_unwind(Box::new("the check ends behind its standing check"))
        })));
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            missing(exercise, acts, opening, key)
        };
        let ended = catch_unwind(AssertUnwindSafe(|| checked_over(exercise, connect)));
        (ended.is_err(), standing_under(&exercise.base.state, 2))
    });
    assert_eq!(
        twice.first,
        (true, None),
        "premise: the first check ended ahead of its judgment and published nothing"
    );
    assert_eq!(
        twice.rows[1],
        twice.rows[0] + 1,
        "premise: the standing check refilled the key, and the row of its refill stands"
    );
    twice.failed_by_the_record();
    twice.recorded();
}
/// The first check ends behind an acknowledged refill at each of three places, and the second check fails the
/// cycle by the record at each. At the row: the ledger refuses the row of the refill, so the owner serves the
/// key and no row names the refill. At the second read: the read of the refilled key ends with no reply. At
/// the refill itself: the owner takes the refill and answers it, and the check reads no reply. A record
/// written behind a row that was appended fails the first; one written behind a scan that ended fails the
/// second; one written behind the acknowledgment fails the third, where the check ends ahead of it.
#[test]
fn a_second_check_fails_the_cycle_whose_first_check_ended_at_its_refill_at_the_row_or_at_the_second_read()
 {
    let appended = twice(|exercise, key| {
        FAILED_SYNCS.set(1);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            missing(exercise, acts, opening, key)
        };
        (checked_over(exercise, connect), FAILED_SYNCS.get())
    });
    assert_eq!(
        (&appended.first, appended.rows[1]),
        (&((1, String::new()), 0), appended.rows[0]),
        "premise: the first check ended at the row of its refill, which the ledger does not hold"
    );
    let reread = twice(|exercise, key| {
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = missing(exercise, acts, opening, key)?;
            let (op, left) = (Op::Get, exercise.keys + 1);
            Ok(HaltingAt { call, op, left })
        };
        checked_over(exercise, connect)
    });
    assert_eq!(
        (&reread.first, reread.rows[1]),
        (&(1, String::new()), reread.rows[0] + 1),
        "premise: the first check ended at its second read of the key, behind the row of its refill"
    );
    let refilled = twice(|exercise, key| {
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = missing(exercise, acts, opening, key)?;
            let (at, relayed): (_, &dyn Fn() -> bool) = (exercise.keys + 1, &|| true);
            Ok(Late { call, at, relayed })
        };
        checked_over(exercise, connect)
    });
    assert_eq!(
        (&refilled.first, refilled.rows[1]),
        (&(1, String::new()), refilled.rows[0]),
        "premise: the first check ended at the refill that its owner took, with no reply and no row"
    );
    for twice in [&reread, &refilled] {
        twice.failed_by_the_record();
        twice.recorded();
    }
    appended.failed_by_the_record();
    appended.recorded();
}

/// A second check that itself refills another key takes that key into the record beside the first. The first
/// check misses and refills one owed key. The second check's connection misses a second owed key, which it
/// refills: its own reads count one missed fill, and the cycle fails on both keys, the one it missed and the
/// one that the record names. The record then names both keys in rising order. A writer that puts its keys
/// in the record's place loses the first key, and the second check counts one failing miss.
#[test]
fn a_second_check_that_refills_another_key_records_it_beside_the_first_and_fails_the_cycle_on_both()
{
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (mut keys, first, second, record) = behind_a_kill(&cycle, || {
        cold(exercise, 2);
        let held = Book::open(dir, &exercise.header()).unwrap();
        let owed = filled(&held.expect("the cycle's ledger").0);
        let keys = [owed[0].0, owed[1].0];
        let first = check_with(exercise, Some(keys[0]), 2);
        let second = check_with(exercise, Some(keys[1]), 2);
        let record = state::read(dir, &record_name("missed", 2)).unwrap();
        (keys, first, second, record)
    });
    assert_eq!(
        first.1["reason_code"],
        json!("check:missed-fill"),
        "premise: the first check fails the cycle and refills its key: {}",
        first.2
    );
    let (exit, result, report) = &second;
    let counts = [
        "missed_fills",
        "missed_noted",
        "missed_failing",
        "missed_passing",
    ]
    .map(|member| report[member].as_u64());
    assert_eq!(
        (*exit, &result["reason_code"], counts),
        (
            0,
            &json!("check:missed-fill"),
            [Some(1), Some(1), Some(2), Some(0)]
        ),
        "the second check fails on the key it missed and on the key that the record names: {report}"
    );
    let record = record.expect("the record of the missed keys");
    let record: Value = serde_json::from_str(record.trim_end()).unwrap();
    keys.sort_unstable();
    assert_eq!(
        record["keys"],
        json!(keys),
        "the record names both keys: {record}"
    );
}
/// A cycle in which no key misses holds no record, and each of its two checks passes: the record fails no
/// second check by itself.
#[test]
fn a_second_check_of_a_cycle_that_missed_no_key_passes_and_no_record_is_written() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (checks, record) = behind_a_kill(&cycle, || {
        cold(exercise, 2);
        let checks = [(); 2].map(|()| check_with(exercise, None, 2));
        (checks, state::read(dir, &record_name("missed", 2)).unwrap())
    });
    for (exit, result, report) in &checks {
        assert_eq!(
            (
                *exit,
                result["ok"].as_bool(),
                report["missed_failing"].as_u64()
            ),
            (0, Some(true), Some(0)),
            "a check of a cycle that missed no key: {report}"
        );
    }
    assert_eq!(
        record, None,
        "no key was refilled, and no record is written"
    );
}
/// The control of the fixture: the same cycle with the records of start 2 as its owner wrote them, warm. The
/// standing check refills nothing behind a warm open. So the first check, whose connection misses the owed
/// key, fails the cycle, appends no row and writes no record, and the second, over a plain connection, reads
/// as it read ahead of this record: the owner served the key all along, and nothing was repaired.
#[test]
fn a_check_behind_a_warm_open_refills_nothing_and_writes_no_record_and_a_second_check_reads_as_before()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (first, second, record, rows) = behind_a_kill(&cycle, || {
        let ledger = || {
            let held = Book::open(dir, &exercise.header()).unwrap();
            held.expect("the cycle's ledger").0
        };
        let before = ledger();
        let (key, _) = filled(&before)[0];
        let first = check_with(exercise, Some(key), 2);
        let record = state::read(dir, &record_name("missed", 2)).unwrap();
        let rows = [before.lines.len(), ledger().lines.len()];
        (first, check_with(exercise, None, 2), record, rows)
    });
    assert_eq!(
        (first.0, &first.1["reason_code"], rows[1]),
        (0, &json!("check:missed-fill"), rows[0]),
        "the first check fails the cycle on the connection's miss and refills nothing: {}",
        first.2
    );
    assert_eq!(record, None, "no refill was sent, and no record is written");
    assert_eq!(
        (second.0, second.1["ok"].as_bool()),
        (0, Some(true)),
        "the second check reads the key that the owner served all along: {}",
        second.2
    );
}
/// A record that stands and does not read is no result. The first check fails the cycle, refills the owed key
/// and writes the record. The text under the record's name is then another one: no record of its form, a
/// record under another session than the open of start 2, and a record that names a key that the pattern does
/// not hold. Over each, a second check exits 1 with no `RESULT` and publishes the standing report of the start
/// with a null `result` and a reason that names the record. Over the first of them, a check whose connection
/// misses another owed key ends ahead of its first refill: it exits 1 with no line, the ledger gains no row
/// and the text under the record's name keeps its bytes. A reader that takes a record it cannot read for none
/// passes the cycle at the second check, and a writer that does so loses the keys that the record named.
#[test]
fn a_record_of_the_missed_keys_that_does_not_read_is_no_result_at_a_second_check() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("missed", 2);
    let (rows, unsent) = behind_a_kill(&cycle, || {
        cold(exercise, 2);
        let ledger = || {
            let held = Book::open(dir, &exercise.header()).unwrap();
            held.expect("the cycle's ledger").0
        };
        let owed = filled(&ledger());
        let (key, other) = (owed[0].0, owed[1].0);
        let first = check_with(exercise, Some(key), 2);
        assert_eq!(
            first.1["reason_code"],
            json!("check:missed-fill"),
            "premise: the first check fails the cycle and refills the key"
        );
        let own = state::read(dir, &name).unwrap();
        let own = own.expect("the record of the missed keys");
        let stated = |change: &dyn Fn(&mut Value)| {
            let mut record: Value = serde_json::from_str(own.trim_end()).unwrap();
            change(&mut record);
            format!("{record}\n")
        };
        let session = second_session(dir);
        let texts = [
            ("no record of its form", "{}\n".to_owned()),
            (
                "a record under another session",
                stated(&|record| record["session"] = (session + 2).into()),
            ),
            (
                "a record of a key that the pattern does not hold",
                stated(&|record| record["keys"] = json!([key, exercise.keys])),
            ),
        ];
        let rows = texts.map(|(what, text)| {
            state::publish(dir, &name, text.as_bytes()).unwrap();
            let (exit, out) = check(exercise);
            (what, exit, out, standing_under(dir, 2))
        });
        state::publish(dir, &name, b"{}\n").unwrap();
        let before = ledger().lines.len();
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            missing(exercise, acts, opening, other)
        };
        let ended = checked_over(exercise, connect);
        let kept = state::read(dir, &name).unwrap();
        (rows, (ended, ledger().lines.len() - before, kept))
    });
    for (what, exit, out, report) in rows {
        assert_eq!((exit, out.as_str()), (1, ""), "{what}: no RESULT");
        let report = report.expect("the report of start 2");
        let report: Value = serde_json::from_str(report.trim_end()).unwrap();
        let why = report["no_result"].as_str().unwrap_or("");
        assert_eq!(result_of(&report), &Value::Null, "{what}: {report}");
        assert!(
            why.contains(&name),
            "{what}: the reason names the record: {report}"
        );
    }
    assert_eq!(
        unsent,
        ((1, String::new()), 0, Some("{}\n".to_owned())),
        "a check that would refill over a record that does not read ends ahead of its refill: its exit and \
         lines, the rows it appended, and the text under the record's name"
    );
}
