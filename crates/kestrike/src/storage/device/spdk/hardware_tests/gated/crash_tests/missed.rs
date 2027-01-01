//! The cases of the record of the keys that a standing check missed and refilled, `cell-missed.<ordinal>`. The
//! standing check of the crash exercise's `check` repairs what it judges: behind an acknowledged refill the
//! key is served, so a second `check` of the start reads a hit where the first read the miss of a fill that
//! the recovery owed. The record is written under the ledger's lock, ahead of the first refill's send, and each
//! later `check` of the start judges its keys beside its own reads.
//!
//! Each cycle stands behind a kill and an open whose records read cold ([`cold`]), and the first check's
//! connection answers the reads of one owed key with a miss until the owner acknowledges its refill. The second
//! check is a call of its own, behind the first's release of the ledger's lock, over a plain connection. No
//! case here shows a recovery that lost a key: the miss is the connection's, and the open's word is planted.
//! One case keeps the miss behind the acknowledged refill ([`Losing`]), as an owner that lost that fill
//! answers.
use super::super::super::cell::ledger::FAILED_SYNCS;
use super::super::crash::Missed;
use super::super::reading::launched;
use super::*;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
/// What two checks of one start leave a case: what the first returned, the owed key, the session of start 2
/// and the digest of its record, the ledger's count of rows ahead of the first check and behind it, the record
/// of the missed keys as it stood behind the first check, and the second check's exit, `RESULT` and report.
struct Twice<T> {
    first: T,
    key: u64,
    session: u64,
    launch: String,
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
            launch: launched(dir, 2).expect("the record of start 2"),
            rows,
            record,
            second: check_with(exercise, None, 2),
        }
    })
}
impl<T> Twice<T> {
    /// The record names the owed key alone, at the count of the rows that the first check read, under the
    /// session of start 2 and the digest of that start's record.
    fn recorded(&self) {
        let record = self.record.as_deref();
        let record = record.expect("the record of the missed keys");
        let record: Value = serde_json::from_str(record.trim_end()).unwrap();
        let keys = json!({self.key.to_string(): self.rows[0]});
        assert_eq!(
            (
                &record["ordinal"],
                record["started"].as_str(),
                record["session"].as_u64(),
                &record["keys"]
            ),
            (
                &json!(2),
                Some(self.launch.as_str()),
                Some(self.session),
                &keys
            ),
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
/// A connection to the owner that answers each read of `key` with a miss until the owner acknowledges a fill
/// of it.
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
/// one that the record names. The record then names both keys in rising order, the first at the count of the
/// rows that the first check read and the second at one row more, the row of the first check's refill. A
/// writer that puts its keys in the record's place loses the first key, and the second check counts one
/// failing miss.
#[test]
fn a_second_check_that_refills_another_key_records_it_beside_the_first_and_fails_the_cycle_on_both()
{
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (keys, rows, first, second, record) = behind_a_kill(&cycle, || {
        cold(exercise, 2);
        let held = Book::open(dir, &exercise.header()).unwrap();
        let ledger = held.expect("the cycle's ledger").0;
        let owed = filled(&ledger);
        let keys = [owed[0].0, owed[1].0];
        let first = check_with(exercise, Some(keys[0]), 2);
        let second = check_with(exercise, Some(keys[1]), 2);
        let record = state::read(dir, &record_name("missed", 2)).unwrap();
        (keys, ledger.lines.len() as u64, first, second, record)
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
    let named: BTreeMap<u64, u64> = serde_json::from_value(record["keys"].clone()).unwrap();
    assert_eq!(
        named,
        BTreeMap::from([(keys[0], rows), (keys[1], rows + 1)]),
        "the record names both keys, each at the rows that the check that missed it read: {record}"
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
/// and writes the record. The text under the record's name is then another one: no record of its form, and
/// the record as its writer wrote it with one member changed, in the writer's order of members: the digest
/// of another launch's start record, another session than the open of start 2, and one key more that the
/// pattern does not hold. Over each, a second check exits 1 with no `RESULT` and publishes the standing
/// report of the start with a null `result` and a reason that names the record and the row's own rule. Over
/// the first of them and over the record of another launch, a check whose connection misses another owed
/// key ends ahead of its first refill: it exits 1 with no line, the ledger gains no row and the text under
/// the record's name keeps its bytes. So does a check that misses the record's own key over a count of no
/// row under that key: the record that stands is held to the ledger ahead of the merge of the new miss. A
/// writer that merges first puts the new count in the place of the one that no check wrote, refills the key
/// and replaces the record. A reader that takes a record it cannot read for none passes the cycle
/// at the second check, and a writer that does so loses the keys that the record named. A reader without
/// one of the three rules on a member gives its row the reason of another rule or none.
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
        let (owed, read) = (filled(&ledger()), ledger().lines.len());
        let (key, other) = (owed[0].0, owed[1].0);
        let first = check_with(exercise, Some(key), 2);
        assert_eq!(
            first.1["reason_code"],
            json!("check:missed-fill"),
            "premise: the first check fails the cycle and refills the key"
        );
        let own = state::read(dir, &name).unwrap();
        let own = own.expect("the record of the missed keys");
        // The record with `member` turned to `other`, every other byte as its writer left it.
        let stated = |member: String, other: String| {
            assert_eq!(
                own.matches(&member).count(),
                1,
                "premise: {member} in {own}"
            );
            own.replace(&member, &other)
        };
        let session = second_session(dir);
        let launch = launched(dir, 2).expect("the record of start 2");
        let relaunched = sha256_of(b"the start record of another launch");
        let another = stated(
            format!("\"started\":\"{launch}\""),
            format!("\"started\":\"{relaunched}\""),
        );
        // A count past the ledger's rows, also behind the row of the first check's refill.
        let beyond = stated(
            format!("\"keys\":{{\"{key}\":{read}}}"),
            format!("\"keys\":{{\"{key}\":{}}}", read + 100),
        );
        let unplaced =
            format!("names key {key} at a count of rows at which the ledger holds no fill of it");
        // A count of no row under the key that the first check missed.
        let none = stated(
            format!("\"keys\":{{\"{key}\":{read}}}"),
            format!("\"keys\":{{\"{key}\":0}}"),
        );
        let texts = [
            (
                "no record of its form",
                "is of another form, run, cycle or ordinal".to_owned(),
                "{}\n".to_owned(),
            ),
            (
                "a record of another launch",
                "states another start record".to_owned(),
                another.clone(),
            ),
            (
                "a record under another session",
                format!("names session {}", session + 2),
                stated(
                    format!("\"session\":{session},"),
                    format!("\"session\":{},", session + 2),
                ),
            ),
            (
                "a record of a key that the pattern does not hold",
                "names a key that the exercise's pattern does not hold".to_owned(),
                stated(
                    format!("\"keys\":{{\"{key}\":{read}}}"),
                    format!("\"keys\":{{\"{key}\":{read},\"{}\":{read}}}", exercise.keys),
                ),
            ),
            (
                "a count of more rows than the ledger holds",
                unplaced.clone(),
                beyond.clone(),
            ),
            ("a count of no row", unplaced, none.clone()),
        ];
        let rows = texts.map(|(what, rule, text)| {
            state::publish(dir, &name, text.as_bytes()).unwrap();
            let (exit, out) = check(exercise);
            (what, rule, exit, out, standing_under(dir, 2))
        });
        // The last row misses the record's own key, whose count of no row a new miss of it would replace.
        let unsent = [
            ("{}\n".to_owned(), other),
            (another, other),
            (beyond, other),
            (none, key),
        ]
        .map(|(text, missed)| {
            state::publish(dir, &name, text.as_bytes()).unwrap();
            let before = ledger().lines.len();
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                missing(exercise, acts, opening, missed)
            };
            let ended = checked_over(exercise, connect);
            let kept = state::read(dir, &name).unwrap();
            (ended, ledger().lines.len() - before, kept == Some(text))
        });
        (rows, unsent)
    });
    // Each row is judged by itself, so that a reader without one rule shows each row that it then misreads.
    let mut misread = Vec::new();
    for (what, rule, exit, out, report) in rows {
        let report = report.expect("the report of start 2");
        let report: Value = serde_json::from_str(report.trim_end()).unwrap();
        let why = report["no_result"].as_str().unwrap_or("");
        let refused = (exit, out.as_str()) == (1, "") && result_of(&report) == &Value::Null;
        if !(refused && why.contains(&name) && why.contains(&rule)) {
            misread.push(format!("{what} ({rule}): exit {exit}, {out:?}, {report}"));
        }
    }
    assert_eq!(
        misread,
        Vec::<String>::new(),
        "each row exits 1 with no RESULT, and its report holds a null result and a reason that names the \
         record and the row's rule"
    );
    for ended in unsent {
        assert_eq!(
            ended,
            ((1, String::new()), 0, true),
            "a check that would refill over a record that does not read, over another launch's, over \
             one of a count that the ledger does not hold, or over one whose count of no row stands under \
             the key that it misses, ends ahead of its refill: its exit and lines, the \
             rows it appended, and whether the text under the record's name kept its bytes"
        );
    }
}
/// `alone` runs `commands` in the first tenure of a fresh cycle, behind its fill, and returns what they
/// returned: the pattern's own tenure, which stands behind no interrupted start. The tenure opens cold, so
/// its standing check refills a key whose first read missed.
fn alone<T: Send>(commands: impl FnOnce(&Exercise, &Path) -> T + Send) -> T {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (filled, done), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        (fill(exercise, &given), commands(exercise, dir))
    });
    assert_eq!(
        (first.open, filled),
        (Opened::Cold, (0, String::new())),
        "premise: the pattern's own tenure opened cold and its fill sent the pattern: {first:?}"
    );
    done
}
/// Two checks in the pattern's own tenure, which no interruption stands ahead of. The first check's
/// connection misses a key that the tenure filled and never invalidated: the check records the key and
/// refills it. The tenure owes its own fills, so the cycle fails with `check:missed-fill` at the check that
/// read the miss and at the second check, whose read found the key: the record's miss fails beside its reads
/// and outside the count that is held to `missed_fills`. Beside no record the same tenure passes at both
/// checks. A check that hands the standing verdict on where no interruption stands, ahead of the read of the
/// record, passes the cycle at the second check and puts a passing report in the failing one's place.
#[test]
fn a_second_check_of_the_pattern_s_own_tenure_fails_the_cycle_on_the_key_that_its_first_check_recorded()
 {
    let (first, second, record, control) = alone(|exercise, dir| {
        let held = Book::open(dir, &exercise.header()).unwrap();
        let (key, _) = filled(&held.expect("the cycle's ledger").0)[0];
        let first = check_with(exercise, Some(key), 1);
        let record = state::read(dir, &record_name("missed", 1)).unwrap();
        (first, check_with(exercise, None, 1), record, key)
    });
    let record = record.expect("the record of the missed keys");
    let record: Value = serde_json::from_str(record.trim_end()).unwrap();
    let named = record["keys"].as_object().map(|keys| keys.len());
    assert_eq!(
        (named, record["keys"].get(control.to_string()).is_some()),
        (Some(1), true),
        "premise: the first check recorded the key that it missed and refilled: {record}"
    );
    for (which, (exit, result, report)) in [("first", &first), ("second", &second)] {
        assert_eq!(
            (*exit, result["ok"].as_bool(), &result["reason_code"]),
            (0, Some(false), &json!("check:missed-fill")),
            "the {which} check of a tenure behind no interruption whose record names a key that it owes: \
             {report}"
        );
        assert_eq!(
            (result_of(report), report["missed_carried"].as_u64()),
            (result, Some(1)),
            "the {which} check's report holds the printed result and counts the record's miss: {report}"
        );
    }
    let unmissed = alone(|exercise, dir| {
        let checks = [(); 2].map(|()| check_with(exercise, None, 1));
        (checks, state::read(dir, &record_name("missed", 1)).unwrap())
    });
    for (exit, result, report) in &unmissed.0 {
        assert_eq!(
            (*exit, result["ok"].as_bool(), report.get("missed_carried")),
            (0, Some(true), None),
            "a check of the same tenure that missed no key: {report}"
        );
    }
    assert_eq!(unmissed.1, None, "no key was missed, and no record stands");
}
/// A record of the missed keys that does not read hides no miss that the rules count without it. Start 2
/// stands behind a kill that owes each fill, and its open reads warm, so its standing check refills nothing
/// and only the judgment meets the record, whose bytes are no record. Two reads prove the miss of an owed
/// key: the check's own first read, and behind it the pass of start 2, whose reuse record names the key that
/// the check then reads served. Each cycle fails with `check:missed-fill`, and its report names the record of
/// the missed keys under `refused`. A check whose reads miss no key, over a start that holds no reuse record,
/// is no result beside the same bytes. A judgment that refuses the cycle at the record, ahead of the count,
/// prints no `RESULT` in the two rows that prove the loss. In the pattern's own tenure, behind no
/// interruption, the miss that the start's reuse record proves stands beside such bytes too, and the report
/// names the record there as well.
#[test]
fn a_record_of_the_missed_keys_that_does_not_read_stands_beside_a_counted_miss() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("missed", 2);
    let (whole, scanned, (passed, reused)) = behind_a_kill(&cycle, || {
        let held = Book::open(dir, &exercise.header()).unwrap();
        let (key, _) = filled(&held.expect("the cycle's ledger").0)[0];
        state::publish(dir, &name, b"{}\n").unwrap();
        let whole = check_with(exercise, None, 2);
        let scanned = check_with(exercise, Some(key), 2);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            missing(exercise, acts, opening, key)
        };
        let passed = reusing(exercise, own_euid(), connect, &mut clock_us);
        (whole, scanned, (passed, check_with(exercise, None, 2)))
    });
    assert_eq!(passed, 0, "premise: the pass of start 2 ends whole");
    let (exit, result, report) = whole;
    let why = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report), why.contains(&name)),
        (1, &Value::Null, &Value::Null, true),
        "with no miss the record that does not read withholds the result: {report}"
    );
    for (row, noted, (exit, result, report)) in [("scan", 1, scanned), ("reuse", 0, reused)] {
        let counts = ["missed_noted", "missed_failing"].map(|member| report[member].as_u64());
        assert_eq!(
            (exit, result["ok"].as_bool(), &result["reason_code"], counts),
            (
                0,
                Some(false),
                &json!("check:missed-fill"),
                [Some(noted), Some(1)]
            ),
            "{row}: the miss of an owed fill fails the cycle beside the record that does not read: {report}"
        );
        let refused = report["refused"].as_str().unwrap_or_default();
        assert!(
            refused.contains(&name) && result_of(&report) == &result,
            "{row}: the report holds the printed result and names the record: {report}"
        );
    }
    let (passed, (exit, result, report)) = alone(|exercise, dir| {
        let held = Book::open(dir, &exercise.header()).unwrap();
        let (key, _) = filled(&held.expect("the cycle's ledger").0)[0];
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            missing(exercise, acts, opening, key)
        };
        let passed = reusing(exercise, own_euid(), connect, &mut clock_us);
        state::publish(dir, &record_name("missed", 1), b"{}\n").unwrap();
        (passed, check_with(exercise, None, 1))
    });
    let refused = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            passed,
            exit,
            &result["reason_code"],
            refused.contains("cell-missed.1")
        ),
        (0, 0, &json!("check:missed-fill"), true),
        "behind no interruption the miss of the start's own pass fails the cycle, and the report names the \
         record that does not read: {report}"
    );
}
/// Each miss of a key in the judged tenure is judged by the rows that its own read could see, and a key that
/// several reads missed counts once. Start 1 fills the keys 0 and 3 and is interrupted with each fill owed.
/// Each row is a history of start 2 and what its reads missed: the keys that an earlier check recorded with
/// their counts, the first count and the misses of its `reuse`, and the misses of the judging check's scan with
/// the count of them that the standing check prints. In each the miss of key 0 is that of an owed fill, and the
/// cycle fails with one failing miss.
///
/// - A check missed the key and refilled it, a later round invalidated it, and the scan misses it too. Charged
///   by the whole ledger, which holds the key as no filled key, the recorded miss counts as nothing and the
///   cycle passes.
/// - The same round, and the scan reads no miss.
/// - A round invalidated the key ahead of the `reuse` and filled it again behind it, and a check then missed it.
///   Charged by the rows ahead of the pass, the recorded miss counts as nothing.
/// - The `reuse`, a check and the scan each missed the key, and no row invalidates it: three misses, one key.
#[test]
fn a_recorded_miss_is_judged_by_the_rows_ahead_of_its_count_and_a_key_counts_once_over_the_reads() {
    let later = SESSION + (1 << 32);
    let fill = |key: u64, version: u64, session: u64| (Op::Fill, key, version, session);
    let owed = [fill(0, 1, SESSION), fill(3, 1, SESSION)];
    let round = (Op::Invalidate, 0, 1, later);
    type Reads<'r> = (&'r [(u64, u64)], Option<(u64, &'r [u64])>, (&'r [u64], u64));
    let rows: [(&str, Vec<_>, Reads<'_>); 4] = [
        (
            "a recorded miss, a later round and a miss of the scan",
            vec![fill(0, 1, later), round],
            (&[(0, 2)], None, (&[0], 0)),
        ),
        (
            "a recorded miss and a later round",
            vec![fill(0, 1, later), round],
            (&[(0, 2)], None, (&[], 0)),
        ),
        (
            "a round ahead of the pass, its second half behind it, and a recorded miss",
            vec![round, fill(3, 1, later), fill(0, 2, later)],
            (&[(0, 5)], Some((3, &[])), (&[], 0)),
        ),
        (
            "a miss of each of the three reads",
            vec![fill(3, 1, later), fill(0, 1, later)],
            (&[(0, 3)], Some((2, &[0])), (&[0], 1)),
        ),
    ];
    for (row, behind, (recorded, reuse, (scan, counted))) in rows {
        let mut answer = held_record("asked", (0, 0), &[]);
        (answer.ask, answer.acked, answer.owed) = (Some(1), 2, 2);
        let interrupted = [Interrupted {
            ordinal: 1,
            session: Some(SESSION),
            armed: None,
            record: Some(answer),
            settled: None,
        }];
        let ledger = rows_of(&owed.iter().copied().chain(behind).collect::<Vec<_>>());
        let pass = reuse.map(|(began, missed)| {
            let mut pass = reuse_record(0, 0);
            pass.keys = missed.iter().copied().chain([3]).collect();
            (pass.read, pass.missed) = (pass.keys.len() as u64, missed.to_vec());
            pass.pass = [began, began + 1];
            pass
        });
        let stream = Stream {
            acts: 2,
            refilled: 1,
            written: 2,
        };
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": counted, "result": result});
        let (report, verdict) = ruled(
            (&interrupted, &[(1, SESSION), (2, later)]),
            pass.as_ref(),
            (&ledger, stream, None),
            (
                &scan.iter().copied().collect(),
                &recorded.iter().copied().collect(),
            ),
            (result, report),
        );
        let failing = (&report["missed_failing"], &report["missed_passing"]);
        assert_eq!(
            (verdict.map(|result| result["reason_code"].clone()), failing),
            (Ok(json!("check:missed-fill")), (&json!(1), &json!(0))),
            "{row}: {report}"
        );
    }
}
/// The same tenure over a record that stands and does not read: a second check exits 1 with no `RESULT` and
/// publishes the start's report with a null `result` and a reason that names the record. A check that reads
/// the record only behind an interruption takes the text for no record and passes the cycle.
#[test]
fn a_record_of_the_missed_keys_that_does_not_read_is_no_result_in_the_pattern_s_own_tenure() {
    let name = record_name("missed", 1);
    let (recorded, (exit, out), report) = alone(|exercise, dir| {
        let held = Book::open(dir, &exercise.header()).unwrap();
        let (key, _) = filled(&held.expect("the cycle's ledger").0)[0];
        check_with(exercise, Some(key), 1);
        let recorded = state::read(dir, &name).unwrap().is_some();
        state::publish(dir, &name, b"{}\n").unwrap();
        (recorded, check(exercise), standing_under(dir, 1))
    });
    assert!(
        recorded,
        "premise: the first check read the miss and wrote the record"
    );
    assert_eq!((exit, out.as_str()), (1, ""), "no RESULT");
    let report = report.expect("the report of start 1");
    let report: Value = serde_json::from_str(report.trim_end()).unwrap();
    let why = report["no_result"].as_str().unwrap_or("");
    assert_eq!(result_of(&report), &Value::Null, "{report}");
    assert!(
        why.contains(&name) && why.contains("is of another form, run, cycle or ordinal"),
        "the reason names the record and why it does not read: {report}"
    );
}
/// A record of the missed keys that cannot be written or read hides no hit with other bytes that the scan
/// had read. The check's connection hands back other bytes in the hit of one key and misses another owed
/// key, whose record the check would write ahead of its refill. Where the record's staging name holds
/// another writer's bytes, so the record does not write, and where the text under the record's name is no
/// record, the check sends no refill, exits 0 behind `check:1` and names the record in its report's
/// `refused`; the ledger gains no row, and what stood under the two names keeps its bytes. The same miss
/// beside no such hit ends the check with 1 and no line, as before. A check that returns the record's error
/// ahead of its verdict on the bytes exits 1 with no `RESULT` beside the hit too.
#[test]
fn a_hit_with_other_bytes_fails_the_cycle_beside_a_miss_whose_record_does_not_write_or_does_not_read()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("missed", 2);
    let stage = format!("{name}.tmp");
    let rows = behind_a_kill(&cycle, || {
        cold(exercise, 2);
        let ledger = || {
            let held = Book::open(dir, &exercise.header()).unwrap();
            held.expect("the cycle's ledger").0
        };
        let owed = filled(&ledger());
        let (changed, missed) = (owed[0].0, owed[1].0);
        let plants: [(&str, &str, &[u8]); 2] = [
            (
                "does not write",
                stage.as_str(),
                b"another writer's stage\n",
            ),
            ("does not read", name.as_str(), b"{}\n"),
        ];
        plants.map(|(what, at, bytes)| {
            std::fs::write(dir.join(at), bytes).unwrap();
            let before = ledger().lines.len();
            let over = |other: Option<u64>| {
                move |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    let call = commands::remote(exercise, acts, opening)?;
                    let (miss, sent) = (Some(missed), None);
                    Ok(Changing {
                        call,
                        miss,
                        other,
                        sent,
                    })
                }
            };
            let unchanged = checked_over(exercise, over(None));
            let (exit, out) = checked_over(exercise, over(Some(changed)));
            let result = tagged(&out, "RESULT").unwrap_or(Value::Null);
            let report = standing_under(dir, 2)
                .and_then(|report| serde_json::from_str(report.trim_end()).ok())
                .unwrap_or(Value::Null);
            let hit = (exit, result, report);
            let kept = std::fs::read(dir.join(at)).unwrap() == bytes;
            let stands = [&name, &stage].map(|entry| dir.join(entry).exists());
            std::fs::remove_file(dir.join(at)).unwrap();
            (
                what,
                unchanged,
                hit,
                (ledger().lines.len() - before, kept),
                stands,
            )
        })
    });
    for (what, unchanged, (exit, result, report), sent, stands) in rows {
        assert_eq!(
            unchanged,
            (1, String::new()),
            "a record that {what}, beside no hit with other bytes: the check ends ahead of its refill"
        );
        assert_eq!(
            (exit, result["ok"].as_bool(), &result["reason_code"]),
            (0, Some(false), &json!("check:1")),
            "a record that {what}, beside a hit with other bytes: the cycle fails on the bytes: {report}"
        );
        let refused = report["refused"].as_str().unwrap_or("");
        assert!(
            result_of(&report) == &result && refused.contains(&name),
            "a record that {what}: the report holds the printed result and names the record: {report}"
        );
        assert_eq!(
            (sent, stands.iter().filter(|stands| **stands).count()),
            ((0, true), 1),
            "a record that {what}: no refill is sent, and the one entry that was planted keeps its bytes"
        );
    }
}
/// `carried` holds a check to the failure of a carried miss: exit 0, `check:missed-fill` and `count` under
/// `missed_carried`.
fn carried(row: &str, (exit, result, report): &(i32, Value, Value), count: u64) {
    assert_eq!(
        (
            *exit,
            &result["reason_code"],
            report["missed_carried"].as_u64()
        ),
        (0, &json!("check:missed-fill"), Some(count)),
        "{row}: {report}"
    );
}
/// A key that both records of the judged tenure name is one miss. In the pattern's own tenure the pass of
/// `reuse` misses a key that the tenure filled. The check behind it misses the key too, records it and refills
/// it, and the next one reads it served: each counts one carried miss. A third check misses a second key, which
/// no pass missed, and counts two. A judgment that adds the two records' counts reads two, two and three, and
/// one that leaves the record of the missed keys out beside a reuse record that proves a miss reads one at the
/// third.
#[test]
fn a_key_that_the_reuse_record_and_the_record_of_the_missed_keys_both_name_is_one_carried_miss() {
    let (passed, checks) = alone(|exercise, dir| {
        let held = Book::open(dir, &exercise.header()).unwrap();
        let owed = filled(&held.expect("the cycle's ledger").0);
        let (key, other) = (owed[0].0, owed[1].0);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            missing(exercise, acts, opening, key)
        };
        let passed = reusing(exercise, own_euid(), connect, &mut clock_us);
        let checks = [Some(key), None, Some(other)].map(|miss| check_with(exercise, miss, 1));
        (passed, checks)
    });
    assert_eq!(passed, 0, "premise: the pass of start 1 ends whole");
    let [both, served, second] = &checks;
    carried("the pass and the check each missed the key", both, 1);
    carried("the check reads the key served", served, 1);
    carried("a second key that the check alone missed", second, 2);
}
/// A miss whose fill stands under a session that two accepted opens name is charged to neither, by the record
/// of the missed keys as by the reuse record. Start 1 fills nothing and stops clean. Start 2 opens warm and fills
/// the pattern, and a record of its checks names one of those keys as missed, as a check behind a cold open
/// writes it. While each open has a session of its own the cycle fails on that miss. With the open record of
/// start 1 under the session of start 2, a check that reads the key served is no result, in words that name the
/// record, the key and the session, and so is a check behind a pass of start 2 that misses the key too, in the
/// words on the reuse record. A judgment that compares the session's number alone fails the cycle at both.
#[test]
fn a_recorded_miss_under_a_session_that_two_opens_name_is_no_result_and_the_words_name_the_record()
{
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {});
    assert_eq!(first.stopped, Stopped::Clean, "{first:?}");
    cycle.ended(1);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (_, (sent, key, session, own, shared, passed), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            let sent = fill(exercise, &given);
            let key = first_filled(exercise);
            let session = second_session(dir);
            let held = Book::open(dir, &exercise.header()).unwrap();
            let rows = held.expect("the cycle's ledger").0.lines.len();
            let missed = json!({
                "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 2, "started": launched(dir, 2),
                "session": session, "keys": {key.to_string(): rows},
            });
            let missed: Missed = serde_json::from_value(missed).unwrap();
            state::publish(dir, &record_name("missed", 2), line(&missed).as_bytes()).unwrap();
            let own = check_with(exercise, None, 2);
            let name = record_name("open", 1);
            let open = state::read(dir, &name).unwrap().expect("the open record");
            let mut open: Value = serde_json::from_str(open.trim_end()).unwrap();
            open["session"] = session.into();
            state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
            let shared = check_with(exercise, None, 2);
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                missing(exercise, acts, opening, key)
            };
            let pass = reusing(exercise, own_euid(), connect, &mut clock_us);
            let passed = (pass, check_with(exercise, None, 2));
            (sent, key, session, own, shared, passed)
        });
    assert_eq!(
        (sent, passed.0),
        ((0, String::new()), 0),
        "premise: the fill and the pass of start 2 end whole"
    );
    carried("each open has a session of its own", &own, 1);
    for (row, record, (exit, result, report)) in [
        ("the check's record alone", "cell-missed.2", &shared),
        ("beside the reuse record", "cell-reuse.2", &passed.1),
    ] {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (*exit, result, result_of(report)),
            (1, &Value::Null, &Value::Null),
            "{row}: {report}"
        );
        let named = [
            record.to_owned(),
            format!("names the miss of key {key}"),
            format!(
                "under session {session}, which more than one accepted open of the cycle names"
            ),
        ];
        assert!(
            named.iter().all(|words| told.contains(words)),
            "{row}: {report}"
        );
    }
}
/// A reuse record that does not read is named beside the miss that the record of the missed keys proves, once,
/// whatever refusal stands first. In the pattern's own tenure a check misses a key that the tenure filled and
/// records it, and the bytes at the name of the start's reuse record are then no record. The next check reads
/// the key served and fails the cycle on the recorded miss. With no instant the unread record is the refusal
/// itself. With an armed record the refusal is that the start was given an instant, and a judgment that names
/// it alone leaves the unread record out of the report.
#[test]
fn a_reuse_record_that_does_not_read_is_named_beside_the_miss_that_the_check_s_record_proves() {
    let (noted, plain, armed) = alone(|exercise, dir| {
        let key = first_filled(exercise);
        let noted = check_with(exercise, Some(key), 1);
        state::publish(dir, &record_name("reuse", 1), b"{}\n").unwrap();
        let plain = check_with(exercise, None, 1);
        arm(dir, &exercise.base, 1, Instant::SuffixWrite);
        (noted, plain, check_with(exercise, None, 1))
    });
    carried("premise: the check records the miss", &noted, 1);
    for (row, given, checked) in [("no instant", false, &plain), ("an instant", true, &armed)] {
        carried(row, checked, 1);
        let report = &checked.2;
        let refused = report["refused"].as_str().unwrap_or_default();
        assert_eq!(
            (
                refused.matches("cell-reuse.1").count(),
                refused.contains("start 1 was given")
            ),
            (1, given),
            "{row}: {report}"
        );
    }
}
/// A connection to the owner that answers each read of its key with a miss, the read behind an acknowledged
/// refill of that key among them: an owner that took a fill and did not serve it.
struct Losing<C>(C, u64);
impl<C: Call> Call for Losing<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.0.call(request)?;
        if (request.op, request.key) == (Op::Get, self.1) {
            reply.replied = Replied::Miss;
        }
        Ok(reply)
    }
}
/// `lost_behind` runs one check of start 2 over a connection that misses the first filled key, and returns
/// what the check read and the count of the rows that it appended. `interrupted` is whether start 1 was
/// killed behind its fill or stopped clean. The records of start 2 read as a cold open ([`cold`]), behind
/// which the standing check refills a first miss: behind the kill under the cycle's own event, and behind the
/// clean stop under the event `replace` in the arm `control`, whose rule on the open takes a cold one. With
/// `losing` the connection keeps the miss behind the acknowledged refill ([`Losing`]), and else the key is
/// served from that acknowledgment on.
fn lost_behind(interrupted: bool, losing: bool) -> ((i32, Value, Value), usize) {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let rows = || {
        let held = Book::open(dir, &exercise.header()).unwrap();
        held.expect("the cycle's ledger").0.lines.len()
    };
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(interrupted, Ordering::Release);
        sent
    });
    assert_eq!(sent, (0, String::new()), "the fill of start 1: {first:?}");
    if !interrupted {
        assert_eq!(first.stopped, Stopped::Clean, "{first:?}");
        cycle.ended(1);
    }
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (_, done, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        cold(exercise, 2);
        let (key, before) = (first_filled(exercise), rows());
        let judged = match interrupted {
            true => exercise.clone(),
            false => Exercise {
                event: Event::Replace,
                arm: Arm::Control,
                ..exercise.clone()
            },
        };
        let checked = match losing {
            true => check_over(
                &judged,
                |exercise, acts, opening| {
                    commands::remote(exercise, acts, opening).map(|call| Losing(call, key))
                },
                2,
            ),
            false => check_with(&judged, Some(key), 2),
        };
        (checked, rows() - before)
    });
    done
}
/// A miss right behind an acknowledged refill fails the cycle as the miss of an owed fill. Start 1 fills the
/// pattern, and start 2 opens cold: its standing check refills the key that its first read misses, the owner
/// acknowledges the refill and a row is appended, and the read behind that acknowledgment misses again. The
/// owner of start 2 took that fill in its own tenure and did not serve it.
///
/// Behind a clean stop of start 1, under a replaced volume in the arm `control`, the first miss charges
/// nobody and the standing verdict holds: the check fails the cycle with `check:missed-fill`, counts the key
/// under `missed_carried` and names the read under `refused`, where the same check over a refill that is
/// served passes. Behind a kill of start 1 the first miss fails the cycle by the rules already, and the read
/// behind the refill is counted beside it. A judgment that reads first misses alone passes the first cycle
/// and counts no carried miss in the second.
#[test]
fn a_miss_right_behind_an_acknowledged_refill_fails_the_cycle_behind_a_clean_stop_and_behind_a_kill()
 {
    let ((exit, result, report), appended) = lost_behind(false, false);
    assert_eq!(
        (
            exit,
            result["ok"].as_bool(),
            appended,
            report.get("missed_carried")
        ),
        (0, Some(true), 1, None),
        "premise: behind the clean stop the cold open's first miss charges nobody, and a refill that is \
         acknowledged and served passes the cycle: {report}"
    );
    let ((exit, result, report), appended) = lost_behind(false, true);
    let named = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result["reason_code"],
            appended,
            report["missed_carried"].as_u64()
        ),
        (0, &json!("check:missed-fill"), 1, Some(1)),
        "the same check whose read behind the acknowledged refill misses: {report}"
    );
    assert_eq!(
        result_of(&report),
        &result,
        "the report holds the printed result"
    );
    assert!(
        named.contains("the read behind a refill that its owner acknowledged"),
        "the report names what proved the miss: {report}"
    );
    let counted = |losing: bool| {
        let ((exit, result, report), appended) = lost_behind(true, losing);
        let counts = ["missed_failing", "missed_carried"].map(|member| report[member].as_u64());
        ((exit, result["reason_code"].clone(), appended), counts)
    };
    let by_miss = (0, json!("check:missed-fill"), 1);
    assert_eq!(
        counted(false),
        (by_miss.clone(), [Some(1), None]),
        "premise: behind the kill the first miss of an owed key fails the cycle by the rules"
    );
    assert_eq!(
        counted(true),
        (by_miss, [Some(1), Some(1)]),
        "behind the kill the miss behind the acknowledged refill is counted beside the first one"
    );
}
/// An act in flight excuses no fill that was acknowledged behind it. Start 1 sends the pattern's first fills
/// and is killed ahead of the first invalidation, which has no row and may have been applied; start 2 stops
/// clean, and start 3 stands behind no interrupted start, with records that read as a cold open under a
/// replaced volume in the arm `control`. Its first check misses that invalidation's key, refills it, and
/// ends behind its standing check. Its second check misses the key again and records it at a count of rows
/// that holds start 3's own refill: the key's last fill ahead of that miss is the tenure's own, and its row
/// stands behind the place of the act in flight, so the act removed nothing of it. The cycle fails with
/// `check:missed-fill` on the one recorded key. One whole check of the same start, whose miss stands behind
/// the fill of start 1 alone, passes. A judgment that excuses a recorded key by the key of the act in flight
/// alone passes the second check as well.
#[test]
fn an_act_in_flight_excuses_no_recorded_miss_of_a_fill_that_the_tenure_acknowledged_behind_it() {
    let replaced = |exercise: &Exercise| Exercise {
        event: Event::Replace,
        arm: Arm::Control,
        ..exercise.clone()
    };
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let ((), (ended, rows, retried)) = behind_a_halt(
        &cycle,
        |_, _, _| (),
        |rows, _, gone| {
            cold(exercise, 3);
            let judged = replaced(exercise);
            STOOD.set(Some(Box::new(|| {
                resume_unwind(Box::new("the check ends behind its standing check"))
            })));
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                missing(exercise, acts, opening, gone.key)
            };
            let ended = catch_unwind(AssertUnwindSafe(|| checked_over(&judged, connect)));
            let held = Book::open(dir, &exercise.header()).unwrap();
            let appended = held.expect("the cycle's ledger").0.lines.len() - rows;
            let ended = (ended.is_err(), standing_under(dir, 3), appended);
            (ended, rows, check_with(&judged, Some(gone.key), 3))
        },
    );
    assert_eq!(
        ended,
        (true, None, 1),
        "premise: the first check refilled the key behind the {rows} rows of start 1, ended ahead of its \
         judgment and published nothing"
    );
    let (exit, result, report) = retried;
    assert_eq!(
        (
            exit,
            &result["reason_code"],
            report["missed_carried"].as_u64()
        ),
        (0, &json!("check:missed-fill"), Some(1)),
        "the second check records the miss of the key that start 3 itself refilled behind the act in \
         flight: {report}"
    );
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let ((), (exit, result, report)) = behind_a_halt(
        &cycle,
        |_, _, _| (),
        |_, _, gone| {
            cold(exercise, 3);
            check_with(&replaced(exercise), Some(gone.key), 3)
        },
    );
    assert_eq!(
        (exit, result["ok"].as_bool(), report.get("missed_carried")),
        (0, Some(true), None),
        "one whole check of start 3, whose miss stands behind the fill of start 1 alone: {report}"
    );
}
