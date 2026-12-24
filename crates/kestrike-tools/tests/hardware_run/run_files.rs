//! The lane's judge credits a receipt only beside the files of the same run: the two transcripts of
//! each case in the receipt's own directory, and the case's exit event in the observer's log
//! `observer/<episode>.jsonl` of the directory that holds that directory. Each case runs the
//! fixture's role to a receipt the judge credits, changes one of those files behind the run and
//! judges the same receipt again.

use std::fs;
use std::path::PathBuf;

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
    let transcript = run.join(format!("{}.stderr", case.replace("::", "-")));
    fs::remove_file(&transcript).expect("the run left the transcript beside its receipt");
    let refused = format!(
        "{profile}: not credited: role owner uncredited by its run's files: {case} has no standard \
         error transcript at '{}': No such file or directory (os error 2)\n",
        transcript.display()
    );
    assert_eq!(
        state.judge(profile, &[&receipt]),
        (1, refused),
        "the standard error transcript is removed behind the run"
    );
}

#[test]
fn a_receipt_whose_exit_event_s_status_was_changed_in_the_observer_s_log_is_refused() {
    let (mut state, profile, case, receipt) = credited();
    let log = PathBuf::from(state.observer()).join("e7.jsonl");
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let (exit, kept, changed) = (r#""kind": "exit""#, r#""status": 0"#, r#""status": 1"#);
    let lines: Vec<String> = events
        .lines()
        .map(|line| match line.contains(exit) {
            true => line.replacen(kept, changed, 1),
            false => line.to_owned(),
        })
        .collect();
    let written = lines.join("\n") + "\n";
    assert_eq!(
        (events.matches(exit).count(), written.len()),
        (1, events.len()),
        "the log holds one exit event, whose status alone changes: {events}"
    );
    assert_ne!(written, events, "the exit event recorded the status 0");
    fs::write(&log, written).expect("the log is written");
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
