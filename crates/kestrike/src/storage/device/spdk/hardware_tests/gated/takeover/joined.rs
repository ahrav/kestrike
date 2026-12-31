//! The form `joined`: the second host takes the volume over from a former that a kill ended at a held instant, behind the
//! provider's detach of that former's host.
//!
//! Invariants:
//!
//! - ONE-CELL: the caller lays the former's records into the second host's state directory under their own names. So one
//!   directory holds the interrupted start and the start that took over behind it, and `reuse` and the crash's check judge
//!   the two as one cell.
//! - HELD-FORMER: nothing of this form is a result, and the second host's start is not launched, unless that directory
//!   shows the former's hold: a device write was outstanding as its owner parked. No pending record is asked.
//! - PLAYED-MARK: the takeover's record states the played mark, so its start had the provider's own readings.
//! - FIRST-HOST: the first Report of the second host's open shows the former's pair alone holding, and the check takes that
//!   pair for the first host's fixed one alone.

use super::super::super::cell::exercise::{Exercise, opening, record_name};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::rules::Event;
use super::super::crash::ledger_named;
use super::super::instants::{Armed, Instant, Record};
use super::super::successor::Record as Overtaking;
use super::commands::{Cut, former, overtaken, unmet};
use super::fence::{Fence, Issuer};
use super::form::{Form, matched};
use crate::failover::evidence::Pair;

/// Whether the record of the start `ordinal` states this form.
pub(crate) fn kills(base: &Base, ordinal: u64) -> bool {
    matched(base, ordinal, Some(Form::Joined)).is_ok()
}

/// `admits` holds the check of a cycle of this form, and of no other, to what it judges by, ahead of the standing check:
/// the plain event, whose rules are those of a cell behind its own interruption, and the ledger that the caller carried.
/// The standing check makes an empty ledger where none stands and would then read each kept key as one that nobody filled.
///
/// # Errors
///
/// The variable of the event for another one, and [`ledger_named`]'s error.
pub(crate) fn admits(exercise: &Exercise, form: Option<Form>) -> Result<(), String> {
    if form != Some(Form::Joined) {
        return Ok(());
    }
    if exercise.event != Event::Plain {
        let name = Reader::name("EVENT");
        return Err(format!(
            "{name} is set: the check of the form joined takes no event"
        ));
    }
    ledger_named(&exercise.base.state)
}

/// `witnessed` is the session of the former that the start `ordinal` takes over, as the record of that former's hold in
/// `base`'s directory states it. The start `ordinal` itself need not stand yet.
///
/// Limit: the record names no host and no digest of its start's record. One of another launch of the same run, cycle,
/// number and session is not told.
///
/// # Errors
///
/// [`former`]'s refusal, a former that was given another form or none, a record of the hold or an armed record that does not
/// read, no record of the hold, and one that is no hold with a device write outstanding at the instant and under the session
/// of its start. [`Record::read`] refuses a hold's word beside the number of an ask and a hold with nothing outstanding.
pub(crate) fn witnessed(base: &Base, ordinal: u64) -> Result<u64, String> {
    let (former, dir) = (former(base, ordinal)?, base.state.as_path());
    matched(base, former, Some(Form::Joined))?;
    let name = record_name("instant", former);
    let record = Record::read(dir, base, former)?.ok_or_else(|| {
        format!("{name} does not stand: the form joined takes over from a former that was killed at a held instant, and the carry holds that start's records")
    })?;
    let armed = Armed::read(dir, base, former)?.map(|armed| armed.instant);
    let armed =
        armed.filter(|instant| [Instant::PayloadWrite, Instant::SuffixWrite].contains(instant));
    let held = armed.is_some_and(|instant| instant.word() == record.instant);
    let session = opening(dir, former, base)?.and_then(|(open, _)| open.session);
    match held && session == Some(record.session) {
        true => Ok(record.session),
        false => Err(format!(
            "{name} states no hold with a device write outstanding at the instant and under the session of start {former}"
        )),
    }
}

/// `displaced` is the former that the start `ordinal` took over from, with the takeover's record, by the hold of that former
/// ([`witnessed`]) and by the start's own record of a takeover by `own` on a played mark ([`overtaken`]).
///
/// # Errors
///
/// 2 with [`witnessed`]'s refusal, [`overtaken`]'s, and 1 for a record that names another session of the former than the
/// hold.
pub(super) fn displaced(base: &Base, ordinal: u64, own: Pair) -> Result<(Issuer, Overtaking), Cut> {
    let session = witnessed(base, ordinal).map_err(|why| (2, why))?;
    let name = record_name("open", ordinal);
    let open = opening(&base.state, ordinal, base).map_err(unmet)?;
    let (open, _) = open.ok_or_else(|| unmet(format!("{name} does not stand")))?;
    let (former, record) = overtaken((&base.state, ordinal, &open), Form::Joined, own)?;
    match record.former == Some(session) {
        true => Ok((former, record)),
        false => Err(unmet(format!(
            "start {ordinal} took over from another session than session {session} of the carried hold"
        ))),
    }
}

/// `took` holds the fence of the second host's start to a takeover by `own` from the killed `former` ([`Fence::took`]). Its
/// first command is the Report that the takeover's record states first, and shows the former holding too: a registration
/// that came back behind a first Report without it is none that the detach left.
///
/// # Errors
///
/// [`Fence::took`]'s, and a first command that is no such Report.
pub(super) fn took(fence: &Fence, own: Pair, former: &Issuer) -> Result<(), String> {
    fence.took(own, former)?;
    let first = fence.commands.first();
    let first = first.and_then(|command| command.report.as_ref());
    match first.is_some_and(|report| report.held_by(former)) {
        true => Ok(()),
        false => Err(format!(
            "the fence of start {} opens with no Report that shows the former's pair alone holding",
            fence.of.ordinal
        )),
    }
}
