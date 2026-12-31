//! What a takeover's records add to the gated check of an armed cycle. The check publishes one report, and the
//! records stand in it under `takeover`.
//!
//! In the arm `event` no verdict that holds is given unless the judged start's fence record shows an own
//! Preempt-and-Abort that succeeded between two Reports of the own hold, that start stands behind an interrupted one,
//! and that interrupted one left a pending record of four writes that were out together, with one still on its way at
//! the stream's end ([`Pending::in_flight`]): a stream that ended with every write landed shows no write that the
//! takeover met. The failures `check:1` and `check:2` are told without them: each is a finding of wrong bytes. Behind
//! the three, a record of any start of the cycle with a named extent that is not equal to its verified block, by a
//! failed command or by another byte, fails a verdict that holds, as `check:overwrite` or `check:readback`. A read that
//! ended whole and states neither is no evidence, and withholds it. Where none
//! fails, the judged start must have left a readback record of its own, or the verdict is withheld by that record's
//! name: the standing rules judge the keys, and with no readback nothing shows that the named extents were read again.
//! That record names its overwrite, so the one rule asks for both steps. A readback that began ahead of its asked wait
//! withholds the verdict too: that record is no evidence of the time it was asked to let pass. So does a readback with
//! no standing overwrite record of its start under the number that it names: a further overwrite took the record's
//! place, or none stands, and nothing shows then which blocks the readback was held to.
//!
//! The arm `control` is one tenure with no successor, and takes one of these rules: a record with an unequal extent
//! fails a verdict that holds, by the same two names and with no prerequisite ahead of it. The check asks no fence
//! record, no pending record, no readback record, no asked wait and no named overwrite there, and a record that is
//! refused withholds nothing. The arm is the word that the check was given. A start that took the volume over from the
//! other host, as its successor record or its fence shows, is no such tenure, whatever the event that the check was given.
//!
//! A record is evidence for the start at whose name it stands only where it is of the session that this start's
//! accepted open states, states the digest of this start's own record and states the four named extents. A record that
//! is none, or that left its name behind the listing, is refused by name: it proves no extent equal. It hides no
//! unequal extent that another record of the kinds `overwrite` and `readback` proves. In the arm `event` that holds
//! behind the three prerequisites alone ([`Taken::placed`]): ahead of them the verdict is withheld whatever a record
//! proves.
//!
//! In the forms `foreign` and `refused` the one prerequisite is the judged start's fence record, which must show the
//! second host's own Preempt-and-Abort of the former that the start's record names. The former is on the other host, so
//! its pending record and its boundary come from the caller, and [`Pairing`] holds the rules on them. Behind the fence a
//! failing verdict, the standing rules' or one of these, stands ahead of each reason that withholds a pass: an
//! acknowledgment of the former behind the boundary would else go untold in a cycle whose readback began early. A check
//! of the event `successor` in the arm `control` is held to all of this too, and no verdict of it holds: with that word
//! the standing rules ask the former for nothing, so a pass would show no preempt.
//!
//! In the form `joined` the former is the interrupted start whose records the caller laid into this directory, so the
//! crash's rules judge it as this cell's own. The prerequisites are the carried record of its hold and a fence that shows
//! the second host's preempt of it ([`joined::displaced`], [`joined::took`]), whatever the arm. The former ran no stream, so
//! no pending record and no readback is asked: the held write stands in the place of the stream. The record of a `reuse`
//! that ended whole is asked, since the two commands give one verdict. The arm `control` gives no verdict that holds,
//! whatever the records show, and a failing verdict stands ahead of each reason that withholds a pass, as in the two forms
//! above.

use serde::Serialize;
use serde_json::{Value, json};

use super::super::super::cell::boundary::Record;
use super::super::super::cell::commands::told;
use super::super::super::cell::exercise::{Exercise, opening, ordinals, record_name};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::owner::Opened;
use super::super::super::cell::rules::{Arm, Event};
use super::super::super::cell::state;
use super::super::check::failed_as;
use super::super::crash::{Reused, Verdict, stood};
use super::super::instants::{self, recorded};
use super::super::reading::launched;
use super::super::successor as overtaking;
use super::block::ranges;
use super::commands::{former, issuing};
use super::fence::{Fence, Issuer};
use super::form::Form;
use super::joined;
use super::pairing::Pairing;
use super::records::{Answer, Of, Overwrite, Pending, Readback, Reread};
use crate::failover::evidence::Pair;

/// The kind of the record that the step of the same name leaves.
const REUSE: &str = "reuse";

/// The records of one kind that the starts of the cycle left, up to the judged one and in their order, each with its
/// refusal where it is no evidence ([`taken`]), or the failure of their listing.
type Listed<T> = Result<Vec<Result<T, String>>, String>;

/// What a check of a takeover's cycle is given beside its exercise: the form, the owner's byte bound, below which the
/// named extents lie, and the pair that the serving host issues its reservation commands as. The bound and the pair come
/// from outside the records, so a record that agrees with itself alone is none of the cycle's. In the forms whose
/// successor is the second host's the pair is that host's fixed one, and [`Pairing`] takes it from there. In the form
/// `joined` the pair given here is the killed former's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taking {
    pub(crate) form: Form,
    pub(crate) bound: u64,
    pub(crate) own: Pair,
}

/// The records of one cycle's takeover as the check of the start `ordinal` reads them. `fence` is that start's own, and
/// `former` the start that it took over on its own host. `pairing` holds the former of the other host, in the forms that
/// have one, and is `None` for the arm `control` of another event than `successor`: that is the check of one tenure.
/// `joined` is the pair of the killed former, in the form `joined` alone. `reused` is the refusal where the start left no
/// reuse record of a pass that ended whole.
pub(crate) struct Taken {
    taking: Taking,
    arm: Arm,
    ordinal: u64,
    former: Result<u64, String>,
    pairing: Option<Pairing>,
    joined: Option<Result<Issuer, String>>,
    reused: Option<String>,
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
pub(super) fn taken<T: Answer>(base: &Base, ordinal: u64, bound: u64) -> Result<Option<T>, String> {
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

/// `unreused` is why the reuse record of the start `ordinal` shows no whole pass: none stands or reads, or its pass was cut.
fn unreused(exercise: &Exercise, ordinal: u64) -> Option<String> {
    match Reused::read(exercise, ordinal) {
        Ok(None) => Some(absent(REUSE, ordinal, REUSE)),
        Ok(Some(reused)) => reused.cut.then(|| {
            format!(
                "{} states a pass that ended on an error",
                record_name(REUSE, ordinal)
            )
        }),
        Err(why) => Some(why),
    }
}

impl Taken {
    /// `of` reads the records of the takeover that the start `ordinal` made. `marked` is the boundary record as the standing
    /// check read it, for the forms whose former is on the other host.
    pub(crate) fn of(
        exercise: &Exercise,
        ordinal: u64,
        taking: Taking,
        marked: Option<Record>,
    ) -> Self {
        let (base, bound) = (&exercise.base, taking.bound);
        // A start that took the volume over from another host left a record of its takeover, also one that does not read, and
        // a fence that preempts another key than its own. No word of its check makes it the one tenure of a control.
        let took = state::read(&base.state, &overtaking::record_name(ordinal));
        let fence: Result<Option<Fence>, String> = taken(base, ordinal, bound);
        let displaced = matches!(&fence, Ok(Some(fence)) if fence.displaces());
        let alone = exercise.arm == Arm::Control && exercise.event != Event::Successor;
        let form = taking.form;
        let paired = form.made() && !(alone && matches!(took, Ok(None)) && !displaced);
        let killed = || match joined::displaced(base, ordinal, issuing(form)) {
            Ok((former, _)) => Ok(former),
            Err((_, why)) => Err(why),
        };
        Self {
            taking,
            arm: exercise.arm,
            ordinal,
            former: former(base, ordinal),
            pairing: paired.then(|| Pairing::of(exercise, ordinal, form, marked)),
            joined: (form == Form::Joined).then(killed),
            reused: unreused(exercise, ordinal),
            fence,
            pending: listed(base, ordinal, bound),
            overwrite: listed(base, ordinal, bound),
            readback: listed(base, ordinal, bound),
        }
    }

    /// `stated` puts the records into `report` as its member `takeover`: the fence record or null, and each other
    /// kind as a list, null where a record of it was refused, with what the pairing states ([`Pairing::stated`]).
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
        if let Some(pairing) = &self.pairing {
            pairing.stated(&mut report["takeover"]);
        }
    }

    /// `ruled` applies the takeover's rules behind the crash's, whose report and verdict it takes. An extent that failed
    /// ([`Answer::failed`]) fails a verdict that holds, also beside a record that was refused: in the arm `event` behind the
    /// takeover's own prerequisites ([`Taken::placed`]), and in the arm `control` behind none. In both arms a record with
    /// an extent that was never tried withholds the verdict where none failed ([`Taken::untried`]). `control` takes no
    /// other rule. In `event` a
    /// missing prerequisite, and elsewhere a refused record, a judged start with no readback ([`Taken::unread`]), an
    /// early readback ([`Taken::early`]) or one with no overwrite of
    /// its own ([`Taken::unpaired`]), withholds the verdict, but for a standing failure of rule 1 or 2, which stands ahead
    /// of a refusal here as it does ahead of the crash's own. The report states the refusal beside a verdict under
    /// `refused`, where the crash's rules stated none. A
    /// report whose verdict is withheld here loses the member `missed_carried`, which counts for a verdict alone, and keeps
    /// a `refused` of the crash's. A pairing judges the former's side ahead of the rule on the extents
    /// ([`Pairing::judged`]), and beside one every failing verdict stands ahead of a refusal. Under another event than
    /// `successor` it gives no verdict at all ([`Pairing::other_event`]), and in the arm `control` none that holds
    /// ([`Pairing::unmet`]).
    pub(crate) fn ruled(&self, mut report: Value, verdict: Verdict) -> (Value, Verdict) {
        self.stated(&mut report);
        let Ok((mut result, clock)) = verdict else {
            return (report, verdict);
        };
        // Behind a takeover that the fence shows or in the arm `event` the takeover's own rules withhold too.
        let crossed = self.pairing.is_some() || self.joined.is_some();
        let ruled = self.arm == Arm::Event || crossed;
        let withheld = |mut report: Value, why: String| {
            (report["result"], report["no_result"]) = (Value::Null, why.as_str().into());
            if let Some(members) = report.as_object_mut() {
                members.remove("missed_carried");
            }
            (report, Err(why))
        };
        if let Some(why) = self.pairing.as_ref().and_then(Pairing::other_event) {
            return withheld(report, why);
        }
        let unplaced = self.placed().err().filter(|_| ruled);
        let pairing = self.pairing.as_ref().filter(|_| unplaced.is_none());
        let crossed = crossed && unplaced.is_none();
        if let Some(pairing) = pairing {
            pairing.judged(&mut result);
            report["result"] = result.clone();
        }
        let holds = unplaced.is_none() && result["ok"] == true;
        let failed = self.failing().filter(|_| holds);
        if let Some(rule) = failed {
            failed_as(&mut result, rule);
            report["result"] = result.clone();
        }
        let unshown = || {
            pairing
                .and_then(|pairing| pairing.unmet(&result, self.reads()))
                .or_else(|| pairing.and_then(|_| self.unformed()))
                .or_else(|| self.unjudged())
                .or_else(|| {
                    refusal(&self.overwrite)
                        .or(refusal(&self.readback))
                        .cloned()
                })
                .or_else(|| self.unread())
                .or_else(|| self.early())
                .or_else(|| self.unpaired())
        };
        let unmet = unplaced.or_else(unshown).filter(|_| ruled);
        let untried = || self.untried().filter(|_| result["ok"] == true);
        let Some(why) = unmet.or_else(untried) else {
            return (report, Ok((result, clock)));
        };
        let found =
            failed.is_some() || stood(&result).is_some() || (crossed && result["ok"] == false);
        if !found {
            return withheld(report, why);
        }
        told(format_args!("{why}"));
        if report["refused"].is_null() {
            report["refused"] = why.into();
        }
        (report, Ok((result, clock)))
    }

    /// Each read of a named extent on record, of the overwrites and then of the readbacks.
    fn reads(&self) -> impl Iterator<Item = &Reread> {
        let overwrites = self.overwrite.iter().flatten().flatten();
        let readbacks = self.readback.iter().flatten().flatten();
        (overwrites.flat_map(Answer::reads)).chain(readbacks.flat_map(Answer::reads))
    }

    /// Whether the records show the takeover that the exercise is about. In a form whose former is on the other host the
    /// fence alone shows it ([`Pairing::fenced`]), in the form `joined` beside the carried record of the former's hold. A
    /// pending record of the former counts only where
    /// its stream had an accepted write out on each named extent together at one pick, and a write on its way at its
    /// end ([`Pending::in_flight`]): the disk leaves a closing record for a stream that never had the first as well, and
    /// one for a stream that its own tenure's `overwrite` ended with every write landed.
    ///
    /// # Errors
    ///
    /// The refusal of the fence or of a pending record, [`Fence::preempted`]'s error, the record that does not stand,
    /// [`former`]'s error, and in the form `joined` [`joined::displaced`]'s and [`joined::took`]'s, and another former than
    /// the first host's fixed pair.
    fn placed(&self) -> Result<(), String> {
        let ordinal = self.ordinal;
        let fence = self.fence.as_ref().map_err(String::clone)?;
        let fence = fence
            .as_ref()
            .ok_or_else(|| absent(Fence::KIND, ordinal, "successor"))?;
        if let Some(pairing) = &self.pairing {
            return pairing.fenced(fence);
        }
        if let Some(joined) = &self.joined {
            let killed = joined.as_ref().map_err(String::clone)?;
            if *killed != self.taking.own.into() {
                return Err(format!(
                    "start {ordinal} took over from another pair than the first host's"
                ));
            }
            return joined::took(fence, issuing(self.taking.form), killed);
        }
        fence.preempted(self.taking.own)?;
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
        record.listed(self.taking.form)?;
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
    /// again. A readback that stands is held to its overwrite by [`Taken::unpaired`]. A killed former wrote no named extent,
    /// so behind one none is asked.
    fn unread(&self) -> Option<String> {
        let mut readbacks = self.readback.iter().flatten().flatten();
        let own = readbacks.any(|readback| readback.of.ordinal == self.ordinal);
        (!own && self.joined.is_none()).then(|| absent(Readback::KIND, self.ordinal, "readback"))
    }

    /// Why a cycle of the form `joined` gets no pass whatever its records prove: under the arm `control`, which is the arm of
    /// one tenure, and with no `reuse` that ended whole. The crash's rules ask for one only behind a hold that names a range.
    fn unjudged(&self) -> Option<String> {
        self.joined.as_ref()?;
        if self.arm == Arm::Control {
            let (name, form) = (Reader::name("ARM"), self.taking.form.word());
            return Some(format!(
                "{name} is control: that arm judges no former of the form {form}"
            ));
        }
        self.reused.clone()
    }

    /// The refusal of the first readback, of any start, that began ahead of its asked wait ([`Readback::early`]).
    fn early(&self) -> Option<String> {
        let mut readbacks = self.readback.iter().flatten().flatten();
        readbacks.find_map(Readback::early)
    }

    /// The refusal of the first pending record of the judged host that does not read or that states its store and its ledger
    /// otherwise than a start of the cycle's form does. That host need not have left one.
    fn unformed(&self) -> Option<String> {
        let mut streams = self.pending.iter().flatten().flatten();
        let listed = || streams.find_map(|stream| stream.listed(self.taking.form).err());
        refusal(&self.pending).cloned().or_else(listed)
    }

    /// The refusal of the first readback, of any start, with no overwrite record of the same start, session and start
    /// record under the number that it names, or with one that was asked behind it: the disk holds no such block at its read.
    /// Another start's overwrite counts for nothing, also under that number.
    fn unpaired(&self) -> Option<String> {
        let alone = |readback: &&Readback| {
            let named = Of {
                ask: readback.overwrite_ask,
                ..readback.of.clone()
            };
            let mut overwrites = self.overwrite.iter().flatten().flatten();
            readback.overwrite_ask >= readback.of.ask
                || !overwrites.any(|overwrite| overwrite.of == named)
        };
        let mut readbacks = self.readback.iter().flatten().flatten();
        let readback = readbacks.find(alone)?;
        Some(format!(
            "the readback of start {} names the overwrite of ask {}, and no record of that one stands ahead of it",
            readback.of.ordinal, readback.overwrite_ask
        ))
    }

    /// The rule of the first kind with a record of an extent that failed ([`Answer::failed`]).
    fn failing(&self) -> Option<&'static str> {
        fn failed<T: Answer>(records: &Listed<T>) -> bool {
            records.iter().flatten().flatten().any(Answer::failed)
        }
        match (failed(&self.overwrite), failed(&self.readback)) {
            (true, _) => Some("check:overwrite"),
            (false, true) => Some("check:readback"),
            (false, false) => None,
        }
    }

    /// The refusal of the first record with an extent whose command was never tried ([`Answer::untried`]).
    fn untried(&self) -> Option<String> {
        fn first<T: Answer>(records: &Listed<T>) -> Option<String> {
            records.iter().flatten().flatten().find_map(Answer::untried)
        }
        first(&self.overwrite).or_else(|| first(&self.readback))
    }
}
