//! The lane's judge credits a receipt only beside the files of the same run: the two transcripts of
//! each case in the receipt's own directory, and the exit event the case records, in the observer's
//! log `observer/<episode>.jsonl` of the directory that holds that directory. Each case runs the
//! fixture's role to a receipt the judge credits, then changes one of those files behind the run
//! and judges the same receipt again, or runs the role again with no observer directory and judges
//! the second receipt.

use std::fs;
use std::path::PathBuf;

use kestrike_tools::text::Text;

use super::fixture::{ROW, State};
use super::packages;
use super::ways_out::runnable;

/// `credited` runs the controller-reset role with its observer directory at the sweep's default
/// place, and returns the state, the case's ID and the receipt's path once the judge has credited
/// the receipt with its transcripts and its exit event as the run left them.
fn credited() -> (State, &'static str, String, PathBuf) {
    let (mut state, profile) = runnable();
    let observer = state.observer();
    let ran = state.lane(profile, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    let whole = state.judge(profile, &[&receipt]);
    let line = format!("{profile}: credited on platform row {ROW}\n");
    assert_eq!(whole, (0, line), "the whole receipt");
    let [reset, _] = packages();
    (state, profile, reset.case, receipt)
}

#[test]
fn a_receipt_whose_standard_error_transcript_was_removed_behind_the_run_is_refused() {
    let (mut state, profile, case, receipt) = credited();
    let run = receipt.parent().expect("the receipt stands in a directory");
    let run = fs::canonicalize(run).expect("the run directory resolves");
    let transcript = run.join(format!("{}.stderr", case.replace("::", "-")));
    fs::remove_file(&transcript).expect("the run left the transcript beside its receipt");
    let at = Text::from_os(transcript.as_os_str()).repr();
    let refused = format!(
        "{profile}: not credited: role owner uncredited by its run's files: {case} has no standard \
         error transcript at {at}: No such file or directory (os error 2)\n"
    );
    assert_eq!(
        state.judge(profile, &[&receipt]),
        (1, refused),
        "the standard error transcript is removed behind the run"
    );
}

/// The role runs again under the same episode with no observer directory. Its receipt stands in a
/// run directory of its own beside the first, its case records no exit event, and the first run's
/// exit event, of the same status, still stands in the log at the default place. The judge refuses
/// the second receipt: the log must hold the exit event of the receipt's own run, and a judge that
/// takes any exit event of the case's episode, role and status credits here.
#[test]
fn a_receipt_of_a_second_run_with_no_observer_is_refused_beside_the_first_run_s_exit_event() {
    let (mut state, profile, case, first) = credited();
    let ran = state.lane(profile, &[]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let second = ran.receipt_path();
    assert_ne!(second, first, "the second run has a directory of its own");
    assert_eq!(
        second.parent().and_then(|run| run.parent()),
        first.parent().and_then(|run| run.parent())
    );
    let refused = format!(
        "{profile}: not credited: role owner uncredited by its run's files: {case} records no exit \
         event of its run: its end is None\n"
    );
    assert_eq!(
        state.judge(profile, &[&second]),
        (1, refused),
        "the second run wrote no exit event"
    );
}

#[test]
fn a_receipt_whose_exit_event_s_status_was_changed_in_the_observer_s_log_is_refused() {
    let (mut state, profile, case, receipt) = credited();
    let log = PathBuf::from(state.observer()).join("e7.jsonl");
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let exit = events
        .lines()
        .find(|line| line.contains(r#""kind": "exit""#));
    let exit = exit.expect("the log holds the case's exit event");
    let changed = exit.replacen(r#""status": 0"#, r#""status": 1"#, 1);
    assert_ne!(changed, exit, "the exit event recorded the status 0");
    fs::write(&log, events.replacen(exit, &changed, 1)).expect("the log is written");
    let refused = format!(
        "{profile}: not credited: role owner uncredited by its run's files: {case} exited 0 by its \
         receipt and 1 by its exit event\n"
    );
    assert_eq!(
        state.judge(profile, &[&receipt]),
        (1, refused),
        "the exit event's status is changed in the observer's log"
    );
}
