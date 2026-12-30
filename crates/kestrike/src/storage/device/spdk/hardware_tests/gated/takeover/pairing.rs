//! The rules by which the check of a takeover on a made mark reads the former's side: the boundary record and the former's
//! pending record, which the caller carried from the other host, beside the records of the judged start.
//!
//! Invariants:
//!
//! - NO-COMMON-CLOCK: no rule compares a time of one host with a time of the other. The fence record gives the device's
//!   order of the two pairs, and the ledger's length at `pending`'s line gives the former's acknowledgments ahead of the
//!   second host's start.
//! - FENCE-FIRST: behind a fence that shows no takeover of the former no other rule here is asked.
//! - FINDING-AHEAD: behind that fence a failure stands ahead of each reason that withholds a pass.
//! - TOLD-NOT-JUDGED: whether a write of the former was on its way at the preempt is a word of the result
//!   ([`Pending::at_preempt`]). No rule fails or withholds by it.

use std::io::BufReader;
use std::path::Path;

use serde_json::{Value, json};

use super::super::super::cell::boundary::preempt::Preempt;
use super::super::super::cell::boundary::{self, Excluded, Record};
use super::super::super::cell::commands::{peer, told};
use super::super::super::cell::exercise::{Exercise, opening, record_name};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::ledger::{BOUNDS, LEDGER, Ledger, streamed};
use super::super::super::cell::ops::{Op, Outcome};
use super::super::super::cell::rules::{Arm, Event};
use super::super::super::cell::state;
use super::super::check::failed_as;
use super::super::crash::filled;
use super::super::instants::line;
use super::super::successor as overtaking;
use super::commands::{issuing, overtaken};
use super::fence::{Fence, Issuer};
use super::form::{EXTENTS, Form};
use super::records::{Of, Pending, Reread};

/// The rule that a boundary of another start than the pair's former fails by.
const FORMER: &str = "check:former";
const MISSED_FILL: &str = "check:missed-fill";
/// The standing rule on an acknowledgment of the former behind the boundary.
const LATE: &str = "check:6";

/// The former's records as they stand on this host. `pending` stands beside its open record.
struct Carried {
    boundary: Record,
    preempt: Preempt,
    pending: Result<Pending, String>,
    ledger: Ledger,
}

/// What the check of the start `ordinal` holds of its former. `arm` and `event` are the words that the check was given.
/// `overtaken` is the former's pair with the whole record of that start's takeover, and `own` the ledger of that start's
/// cycle, where it reads.
pub(super) struct Pairing {
    form: Form,
    arm: Arm,
    event: Event,
    overtaken: Result<(Issuer, overtaking::Record), String>,
    own: Option<Ledger>,
    carried: Result<Carried, String>,
}

/// `stream_of` reads the former's pending record at `path`, which is of the cycle of `base` and stands in its own
/// rendering.
fn stream_of(path: &Path, base: &Base) -> Result<Pending, String> {
    let name = path.file_name().unwrap_or_default().display();
    let named = |what: &str| format!("the former's {name} beside its open record {what}");
    let text = boundary::text_at(path).ok_or_else(|| named("does not read"))?;
    let record = serde_json::from_str::<Pending>(&text).ok();
    let record = record.filter(|record| line(record) == text);
    let record = record.ok_or_else(|| named("is no pending record"))?;
    match (record.of.run.as_str(), record.of.cycle) == (base.run.as_str(), base.cycle) {
        true => Ok(record),
        false => Err(named("is of another run or cycle")),
    }
}

/// `own_ledger` reads the ledger of the judged cycle beside the check that holds its lock.
fn own_ledger(exercise: &Exercise) -> Option<Ledger> {
    let file = state::unfollowed(&exercise.base.state, LEDGER).ok()??;
    let header = exercise.header();
    let read = streamed(BufReader::new(file), Some(&header), BOUNDS, &mut Vec::new());
    Some(read.ok()?.ledger)
}

impl Carried {
    fn read(exercise: &Exercise) -> Result<Self, String> {
        let absent = |short: &str| format!("{} is not set", Reader::name(short));
        let boundary = boundary::read(exercise)?.ok_or_else(|| absent(boundary::BOUNDARY))?;
        let Excluded::Preempt(preempt) = boundary.excluded.clone() else {
            return Err("the boundary record names no preempt".to_owned());
        };
        let (open, _) = exercise.peer.as_ref().ok_or_else(|| absent("PEER_OPEN"))?;
        let ((_, ledger), _) = peer(exercise)?.ok_or_else(|| absent("PEER_LEDGER"))?;
        let stream = (preempt.beside.stream(open))
            .ok_or_else(|| "the peer's open record states no ordinal".to_owned());
        Ok(Self {
            boundary,
            preempt,
            pending: stream.and_then(|path| stream_of(&path, &exercise.base)),
            ledger,
        })
    }

    /// `inside` is the former's ledger up to the boundary's last row.
    fn inside(&self) -> Ledger {
        let last = self.boundary.last_acknowledged.as_ref();
        let mut inside = self.ledger.clone();
        (inside.lines).retain(|line| last.is_some_and(|last| line.seq <= last.seq));
        inside
    }

    /// `late` is whether the former acknowledged an act behind the boundary: by a row of its ledger, or by a reply to `probe`.
    fn late(&self) -> bool {
        let acknowledged = |(_, outcome): &(Op, Outcome)| {
            matches!(
                outcome,
                Outcome::Acked | Outcome::Hit | Outcome::Mismatched
            )
        };
        self.inside() != self.ledger || self.boundary.replies.iter().any(acknowledged)
    }

    /// `rests` is whether the boundary rests on `key`: it is the key of the last row inside it, or the one that `probe`
    /// asks the former for, the first key whose last row inside it is a fill.
    fn rests(&self, key: u64) -> bool {
        let last = self.boundary.last_acknowledged.as_ref();
        let asked = filled(&self.inside()).first().map(|(key, _)| *key);
        last.map(|last| last.key) == Some(key) || asked == Some(key)
    }
}

impl Pairing {
    pub(super) fn of(exercise: &Exercise, ordinal: u64, form: Form) -> Self {
        let (base, own) = (&exercise.base, issuing(form));
        let open = opening(&base.state, ordinal, base).and_then(|open| {
            open.ok_or_else(|| format!("{} does not stand", record_name("open", ordinal)))
        });
        let overtaken = open.and_then(|(open, _)| {
            overtaken((&base.state, ordinal, &open), form, own).map_err(|(_, why)| why)
        });
        Self {
            form,
            arm: exercise.arm,
            event: exercise.event,
            overtaken,
            own: own_ledger(exercise),
            carried: Carried::read(exercise),
        }
    }

    /// `other_event` is why the check of another event than `successor` gives no verdict, a failure of the standing rules
    /// included: no other event reads the former's rows, so a hit of one reads there as a hit of bytes that nobody issued.
    pub(super) fn other_event(&self) -> Option<String> {
        (self.event != Event::Successor).then(|| {
            format!(
                "{} is not successor: no other event judges a takeover of the form {}",
                Reader::name("EVENT"),
                self.form.word()
            )
        })
    }

    /// `fenced` holds the judged start's fence to a takeover by the second host from the former that the start's own record
    /// states.
    ///
    /// # Errors
    ///
    /// [`overtaken`]'s refusal, and [`Fence::took`]'s, which names the first command that did not succeed.
    pub(super) fn fenced(&self, fence: &Fence) -> Result<(), String> {
        let (former, _) = self.overtaken.as_ref().map_err(String::clone)?;
        fence.took(issuing(self.form), former)
    }

    /// `other_start` names the record that states another former than the boundary does. Each states one start of one host:
    /// the successor's record its host and session, the open record its session and ordinal, and the pending record both of
    /// these with the digest of the start's record, which parts two launches of one ordinal and session.
    fn other_start(&self, carried: &Carried) -> Option<String> {
        let (cell, session) = &carried.boundary.former;
        let Preempt {
            ordinal,
            started,
            beside,
            ..
        } = &carried.preempt;
        let (_, taken) = self.overtaken.as_ref().ok()?;
        let (host, tenure) = (taken.former_instance.as_ref(), taken.former);
        let streamed = carried.pending.as_ref().ok().map(|pending| &pending.of);
        let streams =
            |of: &Of| (of.ordinal, &of.started, of.session) == (*ordinal, started, *session);
        let named = [
            (
                (host, tenure) == (Some(cell), Some(*session)),
                "the successor's record",
            ),
            (
                (beside.ordinal, beside.session) == (Some(*ordinal), Some(*session)),
                "the peer's open record",
            ),
            (streamed.is_none_or(streams), "the former's pending record"),
        ];
        let (_, other) = named.into_iter().find(|(same, _)| !same)?;
        Some(format!(
            "{other} names another start than the boundary's former: start {ordinal} of {cell} under session {session}"
        ))
    }

    /// `missed` is the first key of `result` whose miss fails the cycle: a filled key of the former that missed, or one that
    /// the standing rules excused and the boundary rests on. The standing rules excuse one key at the most, that of the
    /// first act of the pattern that the former's ledger lacks. No named extent holds a key.
    fn missed(carried: &Carried, result: &Value) -> Option<u64> {
        let keys = |list: &str| {
            let keys = result["inherited"][list].as_array().into_iter().flatten();
            keys.filter_map(Value::as_u64)
        };
        let excused = keys("excused").find(|key| carried.rests(*key));
        keys("missed").next().or(excused)
    }

    /// `judged` puts the former's rules into `result`, the standing verdict behind a fence that [`fenced`](Self::fenced)
    /// takes, with the word on the stream as its member `at_preempt`. A miss of a filled key reads `check:missed-fill` in
    /// the place of the standing rule on it, or `check:6` where the former acknowledged an act behind the boundary: a late
    /// invalidation of that key gives both, and the miss alone would hide it. A boundary of another start fails a verdict
    /// that holds as `check:former`. Every other standing failure stays.
    pub(super) fn judged(&self, result: &mut Value) {
        let Ok(carried) = &self.carried else {
            return;
        };
        let missed = Self::missed(carried, result);
        let holds = result["ok"] == true;
        if let Some(key) = missed.filter(|_| holds || result["reason_code"] == "check:3") {
            told(format_args!(
                "key {key}, whose last row inside the boundary is a fill, did not answer a hit"
            ));
            failed_as(result, if carried.late() { LATE } else { MISSED_FILL });
        } else if let Some(why) = self.other_start(carried).filter(|_| holds) {
            told(format_args!("{why}"));
            failed_as(result, FORMER);
        }
        if let Ok(stream) = &carried.pending {
            result["at_preempt"] = json!(stream.at_preempt());
        }
    }

    /// `unmet` is why the former's records give no pass, where they do not: they do not read, the pending record states no
    /// one reading of the ledger or another one than the boundary, its stream has no end on record or ended with no sign
    /// that the preempt met it ([`Pending::in_flight`]), or it names other extents than `reads`, the rows of the judged
    /// host's records with [`EXTENTS`] for each. The arm `control` gives none either: the standing rules ask the former
    /// for nothing there. Nor does a ledger of the second host that names a key which the former had filled: a fill there
    /// put its own value in the place of the former's, and the standing rules owe the former's nothing for that key.
    pub(super) fn unmet<'r>(&self, reads: impl Iterator<Item = &'r Reread>) -> Option<String> {
        if self.arm == Arm::Control {
            let (name, form) = (Reader::name("ARM"), self.form.word());
            return Some(format!(
                "{name} is control: that arm judges no former of the form {form}"
            ));
        }
        let read = self.carried.as_ref().map_err(String::clone);
        let read = read.and_then(|carried| match &carried.pending {
            Ok(stream) => Ok((carried, stream)),
            Err(why) => Err(why.clone()),
        });
        let (carried, stream) = match read {
            Ok(read) => read,
            Err(why) => return Some(why),
        };
        if let Err(why) = stream.listed(self.form) {
            return Some(format!("the former's {why}"));
        }
        if stream.reading().as_ref() != Some(&carried.preempt.pending) {
            return Some(
                "the former's pending record states another reading of its ledger than the boundary"
                    .to_owned(),
            );
        }
        if stream.ended.is_none() {
            return Some("the former's pending record states no end of its stream".to_owned());
        }
        if !stream.together || !stream.in_flight() {
            return Some(
                "the former's stream ended with no write out and none that a status deposed: no preempt met it"
                    .to_owned(),
            );
        }
        let named = |at: usize| stream.extents.get(at % EXTENTS);
        let same = reads
            .enumerate()
            .all(|(at, read)| named(at) == Some(&read.range));
        if !same || stream.extents.len() != EXTENTS {
            return Some("the two hosts' records name other extents than one another".to_owned());
        }
        let Some(own) = &self.own else {
            return Some("the second host's ledger does not read".to_owned());
        };
        let wrote = |key: &u64| own.lines.iter().any(|line| line.key == *key);
        let mut keys = filled(&carried.inside()).into_iter().map(|(key, _)| key);
        keys.find(wrote).map(|key| {
            format!(
                "the second host wrote key {key} ahead of this check, a key that the former had filled: no fill of the former is shown there"
            )
        })
    }

    /// `stated` puts the former's records into `takeover`, the member of the report: the boundary record and the pending
    /// record, each null where one of them did not read, and the word on the stream.
    pub(super) fn stated(&self, takeover: &mut Value) {
        let carried = self.carried.as_ref().ok();
        let boundary = carried.map(|carried| carried.boundary.line());
        let boundary = boundary.and_then(|line| serde_json::from_str::<Value>(&line).ok());
        let stream = carried.and_then(|carried| carried.pending.as_ref().ok());
        takeover["boundary"] = boundary.into();
        takeover["former_pending"] = json!(stream);
        takeover["at_preempt"] = json!(stream.map(Pending::at_preempt));
    }
}
