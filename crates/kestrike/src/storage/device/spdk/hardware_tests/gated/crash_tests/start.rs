//! The cases of the start that a `check` judges. The standing check selects a start by one read of that
//! start's record, which gives it its clock too, and the crash exercise's check publishes under that start
//! alone, by the digest of those bytes. Each case changes the state directory at up to five places of one
//! command: ahead of the command, ahead of its standing check through [`AHEAD`], inside the standing check
//! behind its selection through [`SELECTED`], between the standing check and the judgment, at the drop
//! of the standing check's connection, and inside the judgment ahead of its own selection through [`ATTRIBUTED`].

use super::super::super::cell::commands::SELECTED;
use super::*;

/// Bytes at a record's name that are a regular file's and no text: the reader of a record refuses them.
const NO_TEXT: &[u8] = &[0xff, b'\n'];

/// A start that begins ahead of the standing check's selection, with its open refused and no owner that
/// answers, is the start that check selects and judges: the check prints and publishes the report of that
/// start, `check:open`. The first tenure stopped clean, so its start is the last one where the command looks
/// ahead of its standing check, and nothing changes behind that. A check that holds the judged start to what
/// stood ahead of its standing check refuses the start for want of a reply and publishes nothing.
#[test]
fn a_refused_start_that_begins_ahead_of_the_standing_check_s_selection_is_judged_and_its_report_published()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, filled, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        fill(exercise, &given)
    });
    assert_eq!(
        (first.open, &first.stopped, filled),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    cycle.ended(1);
    let session = {
        let open = state::read(dir, &record_name("open", 1)).unwrap();
        let open: Value = serde_json::from_str(open.expect("the open record").trim_end()).unwrap();
        open["session"].as_u64().expect("the session of start 1")
    };
    let (held, planted) = (exercise.clone(), Rc::new(Cell::new(false)));
    let begun = Rc::clone(&planted);
    AHEAD.set(Some(Box::new(move || {
        opening_from(&held, 1, (2, session + 2), false);
        refuse(&held.base.state, 2);
        begun.set(true);
    })));
    let (exit, out) = check(exercise);
    assert!(
        planted.get(),
        "premise: start 2 began ahead of the standing check"
    );
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:open")),
        "the refused open of start 2, which the standing check selected: {out}"
    );
    let report = cycle.report(2);
    assert_eq!(
        (&report["ordinal"], result_of(&report)),
        (&json!(2), &result),
        "the report of start 2 holds the printed result: {report}"
    );
    assert_eq!(
        standing_under(dir, 1),
        None,
        "no report is written under the start that stood ahead of the standing check"
    );
}

/// What stands under the name of the record of start 2 at one place of a command: the record that the start
/// wrote, the record of another launch at that ordinal, or bytes that are no text.
#[derive(Clone, Copy)]
enum Stands {
    Own,
    Relaunched,
    NoText,
}

impl Stands {
    /// The bytes that stand, for a start whose own record is `own`.
    fn bytes(self, exercise: &Exercise, own: &str) -> Vec<u8> {
        match self {
            Self::Own => own.as_bytes().to_vec(),
            Self::Relaunched => {
                // The same ordinal on the same boot, launched at another reading of the clock.
                let clock = (2_000_000, None, None);
                let other = start_record(&exercise.base, 2, FIRST_BOOT, clock, true);
                assert_ne!(other, own, "premise: the record of another launch");
                other.into_bytes()
            }
            Self::NoText => NO_TEXT.to_vec(),
        }
    }
}

/// `check_over_three_records` runs `check` in the second tenure of `cycle`, behind an earlier whole `check`
/// of start 2 that leaves that start's report. Under the name of the record of start 2 it has `ahead` stand
/// while the command looks at the directory ahead of its standing check, `timed` while the standing check
/// reads the record for its clock, and `behind` at the judgment. It returns the premise that the standing
/// check passes over the start's own record, what `check` returned, and the report of start 2 ahead of the
/// command and behind it, and puts the start's own record back.
fn check_over_three_records(
    cycle: &Cycle,
    [ahead, timed, behind]: [Stands; 3],
) -> (i32, (i32, String), [Option<String>; 2]) {
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("start", 2);
    behind_a_kill(cycle, || {
        let standing = standing_exit(exercise);
        let whole = check(exercise);
        assert_eq!(
            whole.0, 0,
            "premise: the earlier check of start 2: {}",
            whole.1
        );
        let earlier = standing_under(dir, 2);
        let own = state::read(dir, &name).unwrap();
        let own = own.expect("the record of start 2");
        let written = |stands: Stands| {
            state::publish(dir, &name, &stands.bytes(exercise, &own)).unwrap();
        };
        written(ahead);
        let (held, at, read) = (dir.to_owned(), name.clone(), timed.bytes(exercise, &own));
        AHEAD.set(Some(Box::new(move || {
            state::publish(&held, &at, &read).unwrap();
        })));
        let checked = check_behind(exercise, || written(behind));
        let after = standing_under(dir, 2);
        written(Stands::Own);
        (standing, checked, [earlier, after])
    })
}

/// The clock that a `check` prints is of the launch whose record the standing check read for it. Another
/// launch's record stands under the ordinal of start 2 while the standing check reads it, and the start's own
/// record stands there ahead of the standing check and again at the judgment. The command exits 1 with no
/// `RESULT`, publishes nothing and writes no void, and the report of the earlier check keeps its bytes. A
/// check that holds the start to the record that stood ahead of its standing check finds the same bytes at
/// the judgment and prints a `RESULT` under the ordinal whose clock another launch's record gave.
#[test]
fn a_check_whose_standing_check_timed_another_launch_s_record_that_left_ahead_of_the_judgment_publishes_nothing()
 {
    let cycle = Cycle::new();
    let places = [Stands::Own, Stands::Relaunched, Stands::Own];
    let (standing, checked, [earlier, after]) = check_over_three_records(&cycle, places);
    assert_eq!(standing, 0, "premise: the standing check of start 2 passes");
    assert_eq!(
        checked,
        (1, String::new()),
        "the record at the judgment is another than the one that gave the clock: no RESULT"
    );
    assert!(earlier.is_some(), "premise: the earlier check's report");
    assert_eq!(
        after, earlier,
        "no report and no void is published, and the earlier report keeps its bytes"
    );
}

/// A start record that does not read at the judgment names no start, also where none read ahead of the
/// standing check. The record is a regular file that holds no text ahead of the command, the start's own
/// record while the standing check reads it for its clock, and no text again at the judgment. The command
/// exits 1 with no `RESULT`, publishes nothing and writes no void, and the report of the earlier check keeps
/// its bytes. A check that compares two readings of the name, one ahead of its standing check and one at the
/// judgment, takes two that do not read for one record, names the start and writes a void over the earlier
/// report.
#[test]
fn a_check_whose_start_record_reads_for_the_standing_check_s_clock_alone_publishes_nothing() {
    let cycle = Cycle::new();
    let places = [Stands::NoText, Stands::Own, Stands::NoText];
    let (standing, checked, [earlier, after]) = check_over_three_records(&cycle, places);
    assert_eq!(standing, 0, "premise: the standing check of start 2 passes");
    assert_eq!(
        checked,
        (1, String::new()),
        "the record does not read at the judgment: no RESULT"
    );
    assert!(earlier.is_some(), "premise: the earlier check's report");
    assert_eq!(
        after, earlier,
        "no report and no void is published, and the earlier report keeps its bytes"
    );
}

/// The start that a `check` judges, the clock that it prints and the digest that it is held to come from one
/// read of the start's record, the one that selected the start. Another launch's record is written under the
/// ordinal of start 2 inside the standing check, behind that selection, and stays there: the owner of the
/// start's own launch answers on, under its unchanged session. The command exits 1 with no `RESULT`,
/// publishes nothing and writes no void, and the report of the earlier check keeps its bytes: the record at
/// the judgment is another than the one that was selected. A standing check that reads the record a second
/// time for its clock times the other launch's record, takes its digest from it, and prints the verdict of the
/// first launch's opening with the clock of the second under a record that the judgment then admits.
#[test]
fn a_check_whose_start_record_is_written_again_behind_the_standing_check_s_selection_publishes_nothing()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("start", 2);
    let (standing, checked, [earlier, after], planted) = behind_a_kill(&cycle, || {
        let standing = standing_exit(exercise);
        let whole = check(exercise);
        assert_eq!(
            whole.0, 0,
            "premise: the earlier check of start 2: {}",
            whole.1
        );
        let earlier = standing_under(dir, 2);
        let own = state::read(dir, &name).unwrap();
        let own = own.expect("the record of start 2");
        let other = Stands::Relaunched.bytes(exercise, &own);
        let (held, at) = (dir.to_owned(), name.clone());
        SELECTED.set(Some(Box::new(move || {
            state::publish(&held, &at, &other).unwrap();
        })));
        let checked = check(exercise);
        let planted = SELECTED.take().is_none();
        let after = standing_under(dir, 2);
        state::publish(dir, &name, own.as_bytes()).unwrap();
        (standing, checked, [earlier, after], planted)
    });
    assert_eq!(standing, 0, "premise: the standing check of start 2 passes");
    assert!(
        planted,
        "premise: the record was written again inside the standing check, behind its selection"
    );
    assert_eq!(
        checked,
        (1, String::new()),
        "the record at the judgment is another than the one that the selection read: no RESULT"
    );
    assert!(earlier.is_some(), "premise: the earlier check's report");
    assert_eq!(
        after, earlier,
        "no report and no void is published, and the earlier report keeps its bytes"
    );
}

/// The judgment selects the last start once more, and that selection reads the start's record. Another
/// launch's record is written under the ordinal of start 2 behind the judgment's hold of the start to the
/// handed digest and ahead of that selection, and stays there. The judgment then reads the other launch's
/// record: nobody knows whose answers the standing check read, so the command exits 1 with no `RESULT`,
/// publishes no verdict and writes no void, and the report of the earlier check keeps its bytes. A judgment
/// that drops the record of its own selection judges the first launch's answers and publishes their verdict
/// and the first launch's clock under the second launch's record.
#[test]
fn a_check_whose_start_record_is_written_again_behind_the_handoff_and_ahead_of_the_judgment_s_selection_publishes_nothing()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("start", 2);
    let (checked, [earlier, after], planted) = behind_a_kill(&cycle, || {
        let whole = check(exercise);
        assert_eq!(
            whole.0, 0,
            "premise: the earlier check of start 2: {}",
            whole.1
        );
        let earlier = standing_under(dir, 2);
        let own = state::read(dir, &name).unwrap();
        let own = own.expect("the record of start 2");
        let other = Stands::Relaunched.bytes(exercise, &own);
        let (held, at) = (dir.to_owned(), name.clone());
        ATTRIBUTED.set(Some(Box::new(move || {
            state::publish(&held, &at, &other).unwrap();
        })));
        let checked = check(exercise);
        let planted = ATTRIBUTED.take().is_none();
        let after = standing_under(dir, 2);
        state::publish(dir, &name, own.as_bytes()).unwrap();
        (checked, [earlier, after], planted)
    });
    assert!(
        planted,
        "premise: the record was written again behind the judgment's hold of the start to the handed digest"
    );
    assert_eq!(
        checked,
        (1, String::new()),
        "the judgment's selection read another launch's record: no RESULT"
    );
    assert!(earlier.is_some(), "premise: the earlier check's report");
    assert_eq!(
        after, earlier,
        "no verdict and no void is published, and the earlier report keeps its bytes"
    );
}
