//! What a takeover's records add to the gated check of an armed cycle. The check publishes one report, and the
//! records stand in it under `takeover`.
//!
//! In the arm `event` no verdict that holds is given unless the judged start's fence record shows an own
//! Preempt-and-Abort that succeeded between two Reports of the own hold, that start stands behind an interrupted one,
//! and that interrupted one left a pending record of four writes that were out together. The failures `check:1` and
//! `check:2` are told without them: each is a finding of wrong bytes. Behind the three, a record of any start of the
//! cycle with a named extent that is not equal to its verified block, by a failed command or by another byte, fails a
//! verdict that holds, as `check:overwrite` or `check:readback`. Where none does, a readback that began ahead of its
//! asked wait withholds it: that record is no evidence of the time it was asked to let pass. So does a readback with no
//! standing overwrite record of its start under the number that it names: a further overwrite took the record's place, or
//! none stands, and nothing shows then which blocks the readback was held to.
//!
//! The arm `control` is one tenure with no successor, and takes one of these rules: a record with an unequal extent fails a
//! verdict that holds, by the same two names and with no prerequisite ahead of it. The check asks no fence record, no
//! pending record, no asked wait and no named overwrite there, and a record that is refused withholds nothing. The arm is
//! the word that the check was given, and no rule holds it to the starts of the cycle.
//!
//! A record is evidence for the start at whose name it stands only where it is of the session that this start's accepted
//! open states, states the digest of this start's own record and states the four named extents. A record that is none, or
//! that left its name behind the listing, is refused by name: it proves no extent equal, and it hides no other record's
//! finding.

use serde::Serialize;
use serde_json::{Value, json};

use super::super::super::cell::commands::told;
use super::super::super::cell::exercise::{Exercise, opening, ordinals, record_name};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::owner::Opened;
use super::super::super::cell::rules::Arm;
use super::super::check::failed_as;
use super::super::crash::{Verdict, stood};
use super::super::instants::{self, recorded};
use super::super::reading::launched;
use super::block::ranges;
use super::commands::former;
use super::fence::Fence;
use super::form::Form;
use super::records::{Answer, Of, Overwrite, Pending, Readback};
use crate::failover::evidence::Pair;

/// The records of one kind that the starts of the cycle left, up to the judged one and in their order, each with its
/// refusal where it is no evidence ([`taken`]), or the failure of their listing.
type Listed<T> = Result<Vec<Result<T, String>>, String>;

/// What a check of a takeover's cycle is given beside its exercise: the form, the owner's byte bound, below which the
/// named extents lie, and the pair that the serving host issues its reservation commands as. The bound and the pair come
/// from outside the records, so a record that agrees with itself alone is none of the cycle's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taking {
    pub(crate) form: Form,
    pub(crate) bound: u64,
    pub(crate) own: Pair,
}

/// The records of one cycle's takeover as the check of the start `ordinal` reads them. `fence` is that start's own, and
/// `former` the start that it took over.
pub(crate) struct Taken {
    taking: Taking,
    arm: Arm,
    ordinal: u64,
    former: Result<u64, String>,
    fence: Result<Option<Fence>, String>,
    pending: Listed<Pending>,
    overwrite: Listed<Overwrite>,
    readback: Listed<Readback>,
}

/// `taken` reads the record of `T`'s kind that stands for the start `ordinal`, as evidence of that start's tenure. The
/// record's `started` is held to the start record that stands at `ordinal` now, so what an earlier launch left under one
/// ordinal and one session with it is no evidence of the later one.
///
/// # Errors
///
/// [`recorded`]'s refusal, that of the start's open record, and the record's name where it is of another session than
/// that start's accepted open, states another digest than the start record's, stands beside a start record that does not
/// read, or does not state the four named extents ([`Answer::states`]).
fn taken<T: Answer>(base: &Base, ordinal: u64, bound: u64) -> Result<Option<T>, String> {
    let kind = T::KIND;
    let Some(record) = recorded::<T>(&base.state, kind, ordinal, base)? else {
        return Ok(None);
    };
    let name = record_name(kind, ordinal);
    let open = opening(&base.state, ordinal, base)?.map(|(open, _)| open);
    let accepted = open.filter(|open| open.open != Opened::Refused);
    if accepted.and_then(|open| open.session) != Some(record.of().session) {
        return Err(format!(
            "{name} is of another session than its start's accepted open"
        ));
    }
    if launched(&base.state, ordinal).as_deref() != Some(record.of().started.as_str()) {
        return Err(format!(
            "{name} does not state the start record that stands at its ordinal"
        ));
    }
    match ranges(bound).is_some_and(|ranges| record.states(&ranges)) {
        true => Ok(Some(record)),
        false => Err(format!(
            "{name} does not state the four named extents below the owner's bytes"
        )),
    }
}

fn listed<T: Answer>(base: &Base, judged: u64, bound: u64) -> Listed<T> {
    let kind = T::KIND;
    let all = ordinals(&base.state, kind);
    let mut all = all.map_err(|error| format!("the {kind} records: {:?}", error.kind()))?;
    all.retain(|&ordinal| ordinal <= judged);
    all.sort_unstable();
    instants::listed(kind);
    let gone = |ordinal| {
        let name = record_name(kind, ordinal);
        format!("{name} was listed and left its name ahead of its read")
    };
    let read = |ordinal| taken(base, ordinal, bound)?.ok_or_else(|| gone(ordinal));
    Ok(all.into_iter().map(read).collect())
}

/// The first refusal among the records of a kind.
fn refusal<T>(records: &Listed<T>) -> Option<&String> {
    match records {
        Ok(all) => all.iter().find_map(|record| record.as_ref().err()),
        Err(why) => Some(why),
    }
}

impl Taken {
    pub(crate) fn of(exercise: &Exercise, ordinal: u64, taking: Taking) -> Self {
        let (base, bound) = (&exercise.base, taking.bound);
        Self {
            taking,
            arm: exercise.arm,
            ordinal,
            former: former(base, ordinal),
            fence: taken(base, ordinal, bound),
            pending: listed(base, ordinal, bound),
            overwrite: listed(base, ordinal, bound),
            readback: listed(base, ordinal, bound),
        }
    }

    /// `stated` puts the records into `report` as its member `takeover`: the fence record or null, and each other
    /// kind as a list, null where a record of it was refused.
    pub(crate) fn stated(&self, report: &mut Value) {
        fn list<T: Serialize>(records: &Listed<T>) -> Value {
            let whole = |all: &Vec<Result<T, String>>| -> Option<Value> {
                let all: Option<Vec<&T>> = all.iter().map(|record| record.as_ref().ok()).collect();
                all.map(|all| json!(all))
            };
            records.as_ref().ok().and_then(whole).unwrap_or(Value::Null)
        }
        report["takeover"] = json!({
            "form": self.taking.form,
            "fence": self.fence.as_ref().ok(),
            "pending": list(&self.pending),
            "overwrite": list(&self.overwrite),
            "readback": list(&self.readback),
        });
    }

    /// `ruled` applies the takeover's rules behind the crash's, whose report and verdict it takes. An unequal extent fails
    /// a verdict that holds, also beside a record that was refused: in the arm `event` behind the takeover's own
    /// prerequisites ([`Taken::placed`]), and in the arm `control` behind none. `control` takes no other rule. In `event` a
    /// missing prerequisite, and elsewhere a refused record, an early readback ([`Taken::early`]) or one with no overwrite of
    /// its own ([`Taken::unpaired`]), withholds the verdict, but for a standing failure of rule 1 or 2, which stands ahead
    /// of a refusal here as it does ahead of the crash's own. The report states the refusal beside a verdict under
    /// `refused`, where the crash's rules stated none. A
    /// report whose verdict is withheld here loses the member `missed_carried`, which counts for a verdict alone, and keeps
    /// a `refused` of the crash's.
    pub(crate) fn ruled(&self, mut report: Value, verdict: Verdict) -> (Value, Verdict) {
        self.stated(&mut report);
        let Ok((mut result, clock)) = verdict else {
            return (report, verdict);
        };
        let event = self.arm == Arm::Event;
        let unplaced = self.placed().err().filter(|_| event);
        let holds = unplaced.is_none() && result["ok"] == true;
        let failed = self.failing().filter(|_| holds);
        if let Some(rule) = failed {
            failed_as(&mut result, rule);
            report["result"] = result.clone();
        }
        let unread = || {
            refusal(&self.overwrite)
                .or(refusal(&self.readback))
                .cloned()
                .or_else(|| self.early())
                .or_else(|| self.unpaired())
        };
        let Some(why) = unplaced.or_else(unread).filter(|_| event) else {
            return (report, Ok((result, clock)));
        };
        if failed.is_none() && stood(&result).is_none() {
            (report["result"], report["no_result"]) = (Value::Null, why.as_str().into());
            if let Some(members) = report.as_object_mut() {
                members.remove("missed_carried");
            }
            return (report, Err(why));
        }
        told(format_args!("{why}"));
        if report["refused"].is_null() {
            report["refused"] = why.into();
        }
        (report, Ok((result, clock)))
    }

    /// Whether the records show the takeover that the exercise is about. A pending record of the former counts only where
    /// its stream had an accepted write out on each named extent together at one pick: the disk leaves a closing record
    /// for a stream that never had as well.
    ///
    /// # Errors
    ///
    /// The refusal of the fence or of a pending record, [`Fence::preempted`]'s error, the record that does not stand,
    /// and [`former`]'s error.
    fn placed(&self) -> Result<(), String> {
        let ordinal = self.ordinal;
        let fence = self.fence.as_ref().map_err(String::clone)?;
        let absent = || {
            let name = record_name(Fence::KIND, ordinal);
            format!("{name} does not stand: the step successor asks for it")
        };
        fence
            .as_ref()
            .ok_or_else(absent)?
            .preempted(self.taking.own)?;
        let former = *self.former.as_ref().map_err(String::clone)?;
        if let Some(why) = refusal(&self.pending) {
            return Err(why.clone());
        }
        let mut pending = self.pending.iter().flatten().flatten();
        let Some(record) = pending.find(|record| record.of.ordinal == former) else {
            return Err(format!(
                "start {former}, which start {ordinal} took over, left no pending record"
            ));
        };
        match record.together {
            true => Ok(()),
            false => Err(format!(
                "{} states no pick with a write out on each of the four named extents together",
                record_name(Pending::KIND, former)
            )),
        }
    }

    /// The refusal of the first readback, of any start, that began ahead of its asked wait ([`Readback::early`]).
    fn early(&self) -> Option<String> {
        let mut readbacks = self.readback.iter().flatten().flatten();
        readbacks.find_map(Readback::early)
    }

    /// The refusal of the first readback, of any start, with no overwrite record of the same start, session and start
    /// record under the number that it names. Another start's overwrite counts for nothing, also under that number.
    fn unpaired(&self) -> Option<String> {
        let alone = |readback: &&Readback| {
            let named = Of {
                ask: readback.overwrite_ask,
                ..readback.of.clone()
            };
            let mut overwrites = self.overwrite.iter().flatten().flatten();
            !overwrites.any(|overwrite| overwrite.of == named)
        };
        let mut readbacks = self.readback.iter().flatten().flatten();
        let readback = readbacks.find(alone)?;
        Some(format!(
            "the readback of start {} names the overwrite of ask {}, and no record of that one stands",
            readback.of.ordinal, readback.overwrite_ask
        ))
    }

    /// The rule of the first kind with a record that is evidence of an unequal extent.
    fn failing(&self) -> Option<&'static str> {
        fn exact<T: Answer>(records: &Listed<T>) -> bool {
            records.iter().flatten().flatten().all(Answer::exact)
        }
        match (exact(&self.overwrite), exact(&self.readback)) {
            (false, _) => Some("check:overwrite"),
            (true, false) => Some("check:readback"),
            (true, true) => None,
        }
    }
}
