//! The judgments of `check` on a cycle whose latest interrupted start was armed with a pass instant.
//!
//! Invariants:
//!
//! - SHOWN-THERE: such a cycle has a result only where the record that the interrupted start's owner left shows
//!   the pass or the lane held at the instant's stage and names the checkpoint that an interruption at that
//!   stage binds the recovery to: at the first four instants the one the owner's view named when the pass was
//!   let go, and at `publish-committed` the one the pass's Publish committed.
//! - LOADED-NAMED: a verdict that holds fails with `check:checkpoint` where the judged start's open is not warm
//!   or its `cell-loaded.<ordinal>` names another checkpoint than that one. A verdict that fails already stays
//!   as it reads, and a cycle with no result stays one.
//! - FIGURES-STATED: the report states under `pass` the instant's word, the judged open's word, the checkpoint
//!   the interrupted owner's record names for the instant, the checkpoint that `cell-loaded.<ordinal>` names
//!   and the count of entries the warm load installed, which is null where the open record states no load.

use serde_json::{Value, json};

use super::super::cell::owner::Opened;
use super::super::cell::rules::{Clock, Opening};
use super::check::failed_as;
use super::instants::{Checkpoint, Instant, Loaded, Record};
use super::passes::Passing;

/// The rule of a judged start that loaded another checkpoint than its interruption binds it to.
pub(super) const CHECKPOINT: &str = "check:checkpoint";

/// The checkpoint that an interruption at `instant` binds the recovery to, as `pass` names it (SHOWN-THERE).
fn bound(pass: &Passing, instant: Instant) -> Option<Checkpoint> {
    match instant {
        Instant::PublishCommitted => pass.committed,
        _ => pass.before,
    }
}

/// `unshown` names why `record`, which the owner of start `start` left, does not show the pass at `instant`,
/// the pass instant that start was armed with, where it does not: the owner left no record; the record shows no
/// pass or lane held at the instant's stage; or it names no checkpoint for the instant (SHOWN-THERE).
pub(super) fn unshown(start: u64, instant: Instant, record: Option<&Record>) -> Option<String> {
    let word = instant.word();
    let Some(record) = record else {
        return Some(format!(
            "start {start} was armed with {word} and its owner left no record"
        ));
    };
    let held = (record.pass.as_ref()).filter(|pass| pass.held && pass.stage == word);
    let Some(pass) = held else {
        return Some(format!(
            "the record of start {start} does not show the pass held at {word}"
        ));
    };
    (bound(pass, instant).is_none()).then(|| {
        format!("the record of start {start} shows the pass held at {word} and names no checkpoint for it")
    })
}

/// `ruled` adds the member `pass` to `report` (FIGURES-STATED) and judges the checkpoint that the judged start
/// loaded (LOADED-NAMED). `record` is the record that the owner of the interrupted start left, `opening` the
/// judged start's open and `loaded` the read of its `cell-loaded.<ordinal>`.
///
/// `ruled` preserves an `Err` verdict and a verdict that fails. For a verdict that holds it sets `result` to
/// null, records the reason in `no_result` and returns `Err` where `loaded` is an error or names no record, and
/// where `record` names no checkpoint for `instant`; else it fails the verdict with [`CHECKPOINT`] where the
/// open is not warm or the loaded record names another checkpoint than `record` names for `instant`.
pub(super) fn ruled(
    (instant, record): (Instant, Option<&Record>),
    opening: &Opening,
    loaded: Result<Option<Loaded>, String>,
    (mut report, verdict): (Value, Result<Value, String>),
) -> (Value, Result<Value, String>) {
    let named = record
        .and_then(|record| record.pass.as_ref())
        .and_then(|pass| bound(pass, instant));
    let read = loaded.as_ref().ok().and_then(Option::as_ref);
    let installed = match &opening.clock {
        Clock::Segment(_, Some(load)) => Some(load.installed),
        Clock::Segment(_, None) | Clock::Scripted => None,
    };
    report["pass"] = json!({
        "word": instant.word(),
        "open": opening.open.word(),
        "named": named,
        "loaded": read.map(|loaded| loaded.checkpoint),
        "installed": installed,
    });
    let Ok(mut result) = verdict else {
        return (report, verdict);
    };
    if result["ok"].as_bool() != Some(true) {
        return (report, Ok(result));
    }
    let unread = match (&loaded, named) {
        (Err(why), _) => Some(why.clone()),
        (Ok(None), _) => {
            Some("the judged start left no record of the checkpoint it loaded".to_owned())
        }
        (Ok(Some(_)), None) => Some(format!(
            "the interrupted start's record names no checkpoint for {}",
            instant.word()
        )),
        (Ok(Some(_)), Some(_)) => None,
    };
    if let Some(why) = unread {
        (report["result"], report["no_result"]) = (Value::Null, why.clone().into());
        return (report, Err(why));
    }
    let another = read.is_some_and(|loaded| loaded.checkpoint != named);
    if opening.open != Opened::Warm || another {
        failed_as(&mut result, CHECKPOINT);
        report["result"] = result.clone();
    }
    (report, Ok(result))
}
