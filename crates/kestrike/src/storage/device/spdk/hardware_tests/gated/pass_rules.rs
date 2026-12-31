//! The rules of `check` behind an interruption at an instant of a capture pass. [`super::crash::judged`] asks them
//! for the interrupted start that the judged start stands behind, where that start was armed at such an instant.
//!
//! Invariants:
//!
//! - SHOWN-OR-NO-RESULT: a cycle whose owner's record does not show the pass at the armed stage is no result
//!   ([`unshown`]). An answer to an ask shows it as the hold's own record does ([`super::pass::Passing`]). A cycle in
//!   which a mark of a pass stands and its start's open record does not is none either ([`unopened`]).
//! - CHECKPOINT-NAMED: a judged start opened warm over the checkpoint that the record names for the instant, else the
//!   cycle fails with `check:checkpoint`. That is the published one at `publish-committed` and the one ahead of the
//!   pass at each other instant.
//! - PERSISTED-REMOVAL-GONE: the cycle fails with `check:persisted-removal-served` where the check's first read hits
//!   a key whose invalidation the record states as taken with `persisted` true, and the ledger holds no row of that
//!   invalidation. No other hit is forbidden here: with `persisted` false the hit's exact bytes pass, and so does a
//!   miss. The standing check judges the bytes of each hit and every invalidation that has a row. A record that names a
//!   key that the check read no hit and no miss of cannot be judged, and its cycle is no result.
//! - STANDING-FIRST: a verdict that fails with `check:1` or `check:2`, and one that is already no result, stay.

use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::exercise::{ordinals, record_name};
use super::super::cell::inputs::Base;
use super::super::cell::ledger::Ledger;
use super::super::cell::ops::Op;
use super::super::cell::owner::Opened;
use super::super::cell::rules::Opening;
use super::crash::{Interrupted, stood};
use super::instants::{Armed, Record};
use super::pass::{Named, Removal, Stage};

/// Why the record of start `start`, which was armed at `stage`, does not show its pass there.
pub(super) fn unshown(start: u64, stage: Stage, record: &Record) -> Option<String> {
    let shown = record.pass.is_some_and(|pass| pass.stands_at(stage));
    (!shown).then(|| {
        let word = stage.word();
        format!("the record of start {start} does not show the pass at {word}")
    })
}

/// The invalidation that `record` states as taken and that has no row in `ledger`: no command saw it acknowledged.
pub(super) fn unanswered(record: Option<&Record>, ledger: &Ledger) -> Option<Removal> {
    let removal = record?.pass?.removal?;
    let act = (Op::Invalidate, removal.key, removal.version);
    let mut rows = ledger.lines.iter();
    let answered = rows.any(|line| (line.op, line.key, line.version) == act);
    (!answered).then_some(removal)
}

/// `unopened` refuses a cycle that lost the open record of a start below `last` whose pass left a mark: its armed record
/// names an instant of the pass, or its owner's record states one. The lookup of the start that `last` stands behind
/// reads the open records alone, so it passes such a start over, and no rule here would be asked for its pass. The
/// marks are listed ahead of the open records, each of which stands ahead of the pass that it opened.
///
/// # Errors
///
/// The text of that refusal, the failure of a listing and the refusal of a mark that it reads.
pub(super) fn unopened(dir: &Path, base: &Base, last: u64) -> Result<(), String> {
    let listed = |kind: &str| {
        ordinals(dir, kind).map_err(|error| format!("the {kind} records: {:?}", error.kind()))
    };
    let mut marked = listed("armed")?;
    marked.extend(listed("instant")?);
    let opens = listed("open")?;
    marked.retain(|start| *start < last && !opens.contains(start));
    for start in marked {
        let armed = Armed::read(dir, base, start)?;
        let record = Record::read(dir, base, start)?;
        let word = armed.is_some_and(|armed| armed.instant.pass().is_some());
        if word || record.is_some_and(|record| record.pass.is_some()) {
            return Err(format!(
                "the pass of start {start} left a mark, and {} does not stand",
                record_name("open", start)
            ));
        }
    }
    Ok(())
}

/// What the judged start shows of its recovery: its open, and the checkpoint that its warm load was given.
pub(super) type Loads<'o> = (&'o Opening, Option<Named>);

/// `ruled` applies CHECKPOINT-NAMED and then PERSISTED-REMOVAL-GONE to `verdict`, and states in the report's member
/// `pass` what it read. `removal` is what [`unanswered`] reads for `interrupted`, with the word of the check's first
/// read of its key. Ahead of the two it withholds the result where that word is `None`: the scan asks for each key of
/// the cycle, so the record names a key that no act of the cycle has.
pub(super) fn ruled(
    (interrupted, stage): (&Interrupted, Stage),
    (opening, loaded): Loads<'_>,
    removal: Option<(Removal, Option<&'static str>)>,
    (mut report, verdict): (Value, Result<Value, String>),
) -> (Value, Result<Value, String>) {
    let pass = (interrupted.record.as_ref()).and_then(|record| record.pass);
    let named = pass.and_then(|pass| pass.published.or(pass.ahead));
    report["pass"] = json!({
        "word": stage.word(),
        "stage": pass.and_then(|pass| pass.stage),
        "named": named,
        "open": opening.open.word(),
        "loaded": loaded,
        "removal": removal.map(|(removal, answer)| json!({
            "key": removal.key,
            "version": removal.version,
            "persisted": removal.persisted,
            "answer": answer,
        })),
    });
    let mut result = match verdict {
        Ok(result) if stood(&result).is_none() => result,
        verdict => return (report, verdict),
    };
    if let Some((Removal { key, .. }, None)) = removal {
        let why = format!(
            "the record of start {} states the removal of key {key}, and the check read no hit and no miss of it",
            interrupted.ordinal
        );
        (report["result"], report["no_result"]) = (Value::Null, why.as_str().into());
        return (report, Err(why));
    }
    let served = |(removal, answer): (Removal, _)| removal.persisted && answer == Some("hit");
    let rule = if opening.open != Opened::Warm || loaded != named {
        Some("check:checkpoint")
    } else if removal.is_some_and(served) {
        Some("check:persisted-removal-served")
    } else {
        None
    };
    if let Some(rule) = rule {
        super::check::failed_as(&mut result, rule);
        report["result"] = result.clone();
    }
    (report, Ok(result))
}
