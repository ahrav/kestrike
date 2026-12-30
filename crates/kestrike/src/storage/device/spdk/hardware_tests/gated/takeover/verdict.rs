//! What a takeover's records add to the gated check of an armed cycle. The check publishes one report, and the
//! records stand in it under `takeover`.
//!
//! In the form `self` and the arm `event` no verdict that holds is given unless the judged start's fence record shows an
//! own Preempt-and-Abort that succeeded between two Reports of the own hold, that start stands behind an interrupted
//! one, and that interrupted one left a pending record of four writes that were out together, with one still on its way
//! at the stream's end ([`Pending::in_flight`]): a stream that ended with every write landed shows no write that the
//! takeover met.
//!
//! In the forms `foreign` and `refused` the check runs on the successor's host, and one prerequisite takes the place of
//! the three: the judged start's fence record shows that it took the volume from the former whose pair the start's
//! successor record states ([`Fence::took`]). The former's own records stand on its host, whose boundary record the
//! standing rules read. A key that the former filled and the successor lost, which those rules read as `check:3`, reads
//! `check:missed-fill` there, as a carried miss does behind an own restart. The rules below hold in the three forms.
//!
//! The failures `check:1` and `check:2` are told without the prerequisites: each is a finding of wrong bytes. Behind
//! them, a record of any start of the cycle with a named extent that is not equal to its verified block, by a
//! failed command or by another byte, fails a verdict that holds, as `check:overwrite` or `check:readback`. Where none
//! does, the judged start must have left a readback record of its own, or the verdict is withheld by that record's
//! name: the standing rules judge the keys, and with no readback nothing shows that the named extents were read again.
//! That record names its overwrite, so the one rule asks for both steps. A readback that began ahead of its asked wait
//! withholds the verdict too: that record is no evidence of the time it was asked to let pass. So does a readback with
//! no standing overwrite record of its start under the number that it names: a further overwrite took the record's
//! place, or none stands, and nothing shows then which blocks the readback was held to.
//!
//! The arm `control` is one tenure with no successor, and takes one of these rules: a record with an unequal extent
//! fails a verdict that holds, by the same two names and with no prerequisite ahead of it. The check asks no fence
//! record, no pending record, no readback record, no asked wait and no named overwrite there, and a record that is
//! refused withholds nothing. The arm is the word that the check was given, and no rule holds it to the starts of the
//! cycle.
//!
//! A record is evidence for the start at whose name it stands only where it is of the session that this start's
//! accepted open states, states the digest of this start's own record and states the four named extents. A record that
//! is none, or that left its name behind the listing, is refused by name: it proves no extent equal. It hides no
//! unequal extent that another record of the kinds `overwrite` and `readback` proves. In the arm `event` that holds
//! behind the form's prerequisites alone ([`Taken::placed`]): ahead of them the verdict is withheld whatever a record
//! proves.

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
use super::super::successor as overtaking;
use super::block::ranges;
use super::commands::{former, overtaken};
use super::fence::{Fence, Issuer};
use super::form::Form;
use super::records::{Answer, Of, Overwrite, Pending, Readback};
use super::store::Closed;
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

/// `Former` is whom the judged start took the volume over from. `Own` holds the interrupted start of this directory
/// ([`former`]), and `Foreign` holds the pair from the start's successor record ([`overtaken`]).
enum Former {
    Own(Result<u64, String>),
    Foreign(Result<Issuer, String>),
}

impl Former {
    fn of(base: &Base, ordinal: u64, form: Form) -> Self {
        if !form.made() {
            return Self::Own(former(base, ordinal));
        }
        let open = opening(&base.state, ordinal, base);
        let unopened = || format!("{} does not stand", record_name("open", ordinal));
        let stated = open
            .and_then(|open| open.ok_or_else(unopened))
            .and_then(|(open, _)| overtaken(base, (ordinal, &open)));
        let unrecorded = || absent("successor", ordinal, "successor_start");
        Self::Foreign(stated.and_then(|former| former.ok_or_else(unrecorded)))
    }
}

/// The records of one cycle's takeover as the check of the start `ordinal` reads them. `fence` is that start's own, and
/// `former` the start that it took over.
pub(crate) struct Taken {
    taking: Taking,
    arm: Arm,
    ordinal: u64,
    former: Former,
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

/// The refusal of a record of `kind` that the start `ordinal` did not leave, with the step that asks for it.
fn absent(kind: &str, ordinal: u64, step: &str) -> String {
    let name = record_name(kind, ordinal);
    format!("{name} does not stand: the step {step} asks for it")
}

/// `answered` is the length and the SHA-256 of the former's ledger as the pending record of its start `ordinal` states
/// them: the lines that stood when that record answered its last ask. `bound` is the owner's byte bound.
///
/// # Errors
///
/// [`taken`]'s, and the record's name where it does not stand or states no reading of the ledger.
pub(crate) fn answered(base: &Base, ordinal: u64, bound: u64) -> Result<(u64, String), String> {
    let record = taken::<Pending>(base, ordinal, bound)?;
    let record = record.ok_or_else(|| absent(Pending::KIND, ordinal, "pending"))?;
    match record.ledger {
        Some(Some(Closed { bytes, sha256 })) => Ok((bytes, sha256)),
        _ => Err(format!(
            "{} states no reading of the ledger",
            record_name(Pending::KIND, ordinal)
        )),
    }
}

/// Whether the standing rules failed the start by a key that the former filled and the successor lost.
fn missed(result: &Value) -> bool {
    let keys = result["inherited"]["missed"].as_array();
    result["reason_code"] == "check:3" && keys.is_some_and(|keys| !keys.is_empty())
}

impl Taken {
    pub(crate) fn of(exercise: &Exercise, ordinal: u64, taking: Taking) -> Self {
        let (base, bound) = (&exercise.base, taking.bound);
        Self {
            taking,
            arm: exercise.arm,
            ordinal,
            former: Former::of(base, ordinal, taking.form),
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
    /// missing prerequisite, and elsewhere a refused record, a judged start with no readback ([`Taken::unread`]), an
    /// early readback ([`Taken::early`]) or one with no overwrite of
    /// its own ([`Taken::unpaired`]), withholds the verdict, but for a standing failure of rule 1 or 2, which stands ahead
    /// of a refusal here as it does ahead of the crash's own. The report states the refusal beside a verdict under
    /// `refused`, where the crash's rules stated none. A
    /// report whose verdict is withheld here loses the member `missed_carried`, which counts for a verdict alone, and keeps
    /// a `refused` of the crash's. In a form on a made mark a verdict that fails by a key of the former that the successor
    /// lost takes the word `check:missed-fill` ahead of these rules.
    pub(crate) fn ruled(&self, mut report: Value, verdict: Verdict) -> (Value, Verdict) {
        self.stated(&mut report);
        let Ok((mut result, clock)) = verdict else {
            return (report, verdict);
        };
        let event = self.arm == Arm::Event;
        if event && self.taking.form.made() && missed(&result) {
            failed_as(&mut result, "check:missed-fill");
            report["result"] = result.clone();
        }
        let unplaced = self.placed().err().filter(|_| event);
        let holds = unplaced.is_none() && result["ok"] == true;
        let failed = self.failing().filter(|_| holds);
        if let Some(rule) = failed {
            failed_as(&mut result, rule);
            report["result"] = result.clone();
        }
        let unshown = || {
            refusal(&self.overwrite)
                .or(refusal(&self.readback))
                .cloned()
                .or_else(|| self.unread())
                .or_else(|| self.early())
                .or_else(|| self.unpaired())
        };
        let Some(why) = unplaced.or_else(unshown).filter(|_| event) else {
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

    /// Whether the records show the takeover that the exercise is about. On a made mark the fence alone shows it: it took
    /// the volume from the former of the start's successor record. In the form `self` a pending record of the former
    /// counts only where its stream had an accepted write out on each named extent together at one pick, and a write on
    /// its way at its end ([`Pending::in_flight`]): the disk leaves a closing record for a stream that never had the
    /// first as well, and one for a stream that its own tenure's `overwrite` ended with every write landed.
    ///
    /// # Errors
    ///
    /// The refusal of the fence or of a pending record, the error of [`Fence::preempted`] or of [`Fence::took`], the
    /// record that does not stand, and the error of [`former`] or of [`overtaken`].
    fn placed(&self) -> Result<(), String> {
        let ordinal = self.ordinal;
        let fence = self.fence.as_ref().map_err(String::clone)?;
        let fence = fence
            .as_ref()
            .ok_or_else(|| absent(Fence::KIND, ordinal, "successor"))?;
        let former = match &self.former {
            Former::Foreign(former) => {
                let former = former.as_ref().map_err(String::clone)?;
                return fence.took(overtaking::pair(), former);
            }
            Former::Own(former) => *former.as_ref().map_err(String::clone)?,
        };
        fence.preempted(self.taking.own)?;
        if let Some(why) = refusal(&self.pending) {
            return Err(why.clone());
        }
        let mut pending = self.pending.iter().flatten().flatten();
        let Some(record) = pending.find(|record| record.of.ordinal == former) else {
            return Err(format!(
                "start {former}, which start {ordinal} took over, left no pending record"
            ));
        };
        let name = record_name(Pending::KIND, former);
        match (record.together, record.in_flight()) {
            (true, true) => Ok(()),
            (false, _) => Err(format!(
                "{name} states no pick with a write out on each of the four named extents together"
            )),
            (true, false) => Err(format!(
                "{name} states a stream that ended with no write out and none that a status deposed"
            )),
        }
    }

    /// The refusal where the judged start left no readback record: nothing then shows that its named extents were read
    /// again. A readback that stands is held to its overwrite by [`Taken::unpaired`].
    fn unread(&self) -> Option<String> {
        let mut readbacks = self.readback.iter().flatten().flatten();
        let own = readbacks.any(|readback| readback.of.ordinal == self.ordinal);
        (!own).then(|| absent(Readback::KIND, self.ordinal, "readback"))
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
