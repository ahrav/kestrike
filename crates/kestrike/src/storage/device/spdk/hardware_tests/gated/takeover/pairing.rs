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
//!   ([`Pending::at_preempt`]), and so is whether the former's launch was compared. No rule fails or withholds by
//!   either.

use std::io::BufReader;
use std::path::Path;

use serde_json::{Value, json};

use super::super::super::cell::boundary::preempt::{Preempt, deposed};
use super::super::super::cell::boundary::{self, Excluded, Record, Silent, WITHDRAWN};
use super::super::super::cell::commands::{PATTERN, peer, told};
use super::super::super::cell::exercise::{Exercise, opening, record_name};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::ledger::{BOUNDS, LEDGER, Ledger, streamed};
use super::super::super::cell::ops::{Op, Outcome};
use super::super::super::cell::owner::FORM;
use super::super::super::cell::rules::{Arm, Event};
use super::super::super::cell::state;
use super::super::super::cell::units::digest_formed;
use super::super::check::failed_as;
use super::super::commands::STOP_REQUESTED;
use super::super::crash::filled;
use super::super::instants::line;
use super::super::successor as overtaking;
use super::commands::{issuing, overtaken};
use super::fence::{Fence, Issuer};
use super::form::{EXTENTS, Form, Taker};
use super::records::{Answer, Of, Pending, Reread};

/// The rule that a boundary of another start than the pair's former fails by.
const FORMER: &str = "check:former";
const MISSED_FILL: &str = "check:missed-fill";
/// The standing rule on an acknowledgment of the former behind the boundary.
const LATE: &str = "check:6";
/// The standing rule on a former that fell silent and whose end shows no loss of its registration.
const SILENT: &str = "check:6-silent";
/// The standing rule on a key of the carried store that did not answer.
const UNKEPT: &str = "check:3";

/// The former's records as they stand on this host. `pending` stands beside its open record.
struct Carried {
    boundary: Record,
    preempt: Preempt,
    pending: Result<Pending, String>,
    ledger: Ledger,
}

/// What the check of the start `ordinal` holds of its former. `arm` and `event` are the words that the check was given.
/// `overtaken` is the former's pair with the whole record of that start's takeover. `own` is the ledger of that start's
/// cycle, where one stands, and `connected` whether a fill of that cycle connected to the owner: it leaves the cycle's
/// pattern record ahead of its first request. `marked` is the boundary record as the standing check read it, which the
/// report states also where `carried` does not read.
pub(super) struct Pairing {
    form: Form,
    arm: Arm,
    event: Event,
    overtaken: Result<(Issuer, overtaking::Record), String>,
    own: Option<Ledger>,
    connected: bool,
    marked: Option<Record>,
    carried: Result<Carried, String>,
}

/// `stream_of` reads the former's pending record at `path`, which is of the format and the cycle of `base`, stands in its
/// own rendering, names its start by a digest and is no contradiction in itself ([`Pending::sound`]).
fn stream_of(path: &Path, base: &Base) -> Result<Pending, String> {
    let name = path.file_name().unwrap_or_default().display();
    let named = |what: &str| format!("the former's {name} beside its open record {what}");
    let text = boundary::text_at(path).ok_or_else(|| named("does not read"))?;
    let record = serde_json::from_str::<Pending>(&text).ok();
    let formed = |of: &Of| of.form == FORM && digest_formed(&of.started);
    let sound = |record: &Pending| formed(&record.of) && record.sound();
    let record = record.filter(|record| line(record) == text && sound(record));
    let record = record.ok_or_else(|| named("is no pending record"))?;
    match (record.of.run.as_str(), record.of.cycle) == (base.run.as_str(), base.cycle) {
        true => Ok(record),
        false => Err(named("is of another run or cycle")),
    }
}

/// `own_ledger` reads the ledger of the cycle of `exercise` with no lock.
pub(super) fn own_ledger(exercise: &Exercise) -> Option<Ledger> {
    let file = state::unfollowed(&exercise.base.state, LEDGER).ok()??;
    let header = exercise.header();
    let read = streamed(BufReader::new(file), Some(&header), BOUNDS, &mut Vec::new());
    Some(read.ok()?.ledger)
}

impl Carried {
    fn read(exercise: &Exercise, marked: Option<Record>) -> Result<Self, String> {
        let absent = |short: &str| format!("{} is not set", Reader::name(short));
        let boundary = marked.ok_or_else(|| absent(boundary::BOUNDARY))?;
        let Excluded::Preempt(preempt) = boundary.excluded.clone() else {
            return Err("the boundary record names no preempt".to_owned());
        };
        let (open, _) = exercise.peer.as_ref().ok_or_else(|| absent("PEER_OPEN"))?;
        let ((_, ledger), whole) = peer(exercise)?.ok_or_else(|| absent("PEER_LEDGER"))?;
        // The rules here judge this read of the ledger. The boundary's reader held a file of the record's closing digest to
        // the bytes of `pending`, so one of that digest is that file.
        if preempt.ledger != Some(whole) {
            return Err(
                "the peer's ledger is another file than the boundary record states".to_owned(),
            );
        }
        let unread = match preempt.beside.read {
            true => "the peer's open record states no ordinal",
            false => "the peer's open record does not read again",
        };
        let stream = (preempt.beside.ordinal)
            .map(|ordinal| open.with_file_name(record_name(Pending::KIND, ordinal)))
            .ok_or_else(|| unread.to_owned());
        Ok(Self {
            boundary,
            preempt,
            pending: stream.and_then(|path| stream_of(&path, &exercise.base)),
            ledger,
        })
    }

    /// `launched` is the word on the former's launch: `compared` where `stream`, the carried pending record, and the
    /// boundary each state one, so that [`Pairing::other_start`] held the two to one another, and `not-compared` where
    /// either states none, as a disk or a `mark` of an earlier build leaves it. Nothing then holds the launch of the
    /// former's open record to the start whose digest the boundary states. The word is told and judges nothing.
    fn launched(&self, stream: &Pending) -> &'static str {
        match stream.launch.is_some() && self.preempt.launch.is_some() {
            true => "compared",
            false => "not-compared",
        }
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
            matches!(outcome, Outcome::Acked | Outcome::Hit | Outcome::Mismatched)
        };
        self.inside() != self.ledger || self.boundary.replies.iter().any(acknowledged)
    }

    /// `undecided` is why the silence of the former decides nothing. `mark` and `probe` found no end, or one that states a
    /// stop, which ends a tenure whatever became of its registration. Or its end is one that the loss of its registration
    /// gives, and it did not come ahead of all asks: an ask that the former left unanswered can have taken effect, and an
    /// owner that still listened when `mark` looked ended later. An end by another cause is no loss of the registration, and
    /// the standing rule on it is a finding.
    fn undecided(&self) -> Option<String> {
        let silent = self.boundary.silent?;
        let what = match &self.boundary.former_end {
            None => "no end of the former, and an owner that still runs can still answer",
            Some((None, _)) => "an end of the former with no cause, as a clean stop leaves",
            Some((Some(cause), _)) if cause.ends_with(STOP_REQUESTED) => {
                "an end of the former behind a requested stop"
            }
            Some((Some(cause), _)) if !deposed(cause, self.boundary.former.1) => return None,
            Some(_) if silent != Silent::Ended || !self.boundary.replies.is_empty() => {
                "an ask of probe that the former left unanswered"
            }
            Some(_) if self.preempt.listened => "an owner that still listened when mark looked",
            Some(_) => return None,
        };
        Some(format!(
            "the boundary record states {what}: the former's silence decides nothing"
        ))
    }

    /// `withdrew` is whether the former is judged by an end that reads [`WITHDRAWN`], which counts only beside a refused
    /// write of its stream.
    fn withdrew(&self) -> bool {
        let cause = self
            .boundary
            .former_end
            .as_ref()
            .and_then(|(cause, _)| cause.as_deref());
        self.boundary.silent.is_some() && cause.is_some_and(|cause| cause.starts_with(WITHDRAWN))
    }

    /// `unrefused` is whether the former withdrew and its stream ended whole with no refused write, as behind a store client
    /// that withdrew. A write with no terminal can have been refused, and a record that `mark` did not read tells of another
    /// stream. A silence that decides nothing, as behind a requested stop, is none.
    fn unrefused(&self) -> bool {
        let ended = self
            .pending
            .as_ref()
            .ok()
            .filter(|stream| !stream.deposed() && stream.digest() == self.preempt.stream);
        let ended = ended.and_then(|stream| stream.ended.as_ref());
        let withdrew = self.withdrew() && self.undecided().is_none();
        withdrew && ended.is_some_and(|ended| ended.outstanding == 0)
    }

    /// `disordered` is a row of the former's ledger under the session of its successor or a later one, or a row of `own`, the
    /// second host's ledger, under no later session than the former's last. The standing rule on the order of the sessions
    /// asks this behind the former's silence alone.
    fn disordered(&self, own: Option<&Ledger>) -> Option<u64> {
        let (_, successor) = self.boundary.successor;
        let sessions = || self.ledger.lines.iter().map(|line| line.session);
        let tenure = sessions().fold(self.boundary.former.1, u64::max);
        let mut own = own.into_iter().flat_map(|ledger| &ledger.lines);
        let early = own.find(|line| line.session <= tenure);
        let mut late = sessions().filter(|session| successor.is_none_or(|own| *session >= own));
        late.next().or(early.map(|line| line.session))
    }
}

impl Pairing {
    /// `of` reads the former's records beside `marked`, the boundary record as the standing check read it: the verdict of that
    /// check, the rules here and the report rest on one reading of it. `taker` is what the form answers of its taking start.
    pub(super) fn of(
        exercise: &Exercise,
        ordinal: u64,
        (form, taker): (Form, Taker),
        marked: Option<Record>,
    ) -> Self {
        let (base, own) = (&exercise.base, issuing(form));
        let open = opening(&base.state, ordinal, base).and_then(|open| {
            open.ok_or_else(|| format!("{} does not stand", record_name("open", ordinal)))
        });
        let overtaken = open.and_then(|(open, _)| {
            overtaken((&base.state, ordinal, &open), (form, taker), own).map_err(|(_, why)| why)
        });
        Self {
            form,
            arm: exercise.arm,
            event: exercise.event,
            overtaken,
            own: own_ledger(exercise),
            connected: match std::fs::symlink_metadata(base.state.join(PATTERN)) {
                Ok(_) => true,
                Err(error) => error.kind() != std::io::ErrorKind::NotFound,
            },
            carried: Carried::read(exercise, marked.clone()),
            marked,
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
    /// these with the digest of the start's record, which parts two launches of one ordinal and session, and with its
    /// disk's launch where it states one: a boundary of another launch joins that digest with another launch's open
    /// record.
    ///
    /// Limit: the successor's record holds no such digest. A whole set of the former's files from another launch of that
    /// ordinal and session, as a wipe that left copies behind can give one, agrees with itself and is not told.
    fn other_start(&self, carried: &Carried) -> Option<String> {
        let (cell, session) = &carried.boundary.former;
        let Preempt {
            ordinal,
            started,
            launch,
            beside,
            ..
        } = &carried.preempt;
        let (_, taken) = self.overtaken.as_ref().ok()?;
        let (host, tenure) = (taken.former_instance.as_ref(), taken.former);
        let streamed = carried.pending.as_ref().ok();
        // The pending record holds the start's digest beside its disk's launch. Where it and the boundary each state a
        // launch, the two are one.
        let streams = |stream: &Pending| {
            let of = &stream.of;
            let launched = stream.launch.is_none() || launch.is_none() || stream.launch == *launch;
            (of.ordinal, &of.started, of.session) == (*ordinal, started, *session) && launched
        };
        let named = [
            (
                (host, tenure) == (Some(cell), Some(*session)),
                "the successor's record",
            ),
            (
                !beside.another(*ordinal, *session, launch.as_deref()),
                "the peer's open record",
            ),
            (streamed.is_none_or(streams), "the former's pending record"),
        ];
        let (_, other) = named.into_iter().find(|(same, _)| !same)?;
        Some(format!(
            "{other} names another start than the boundary's former: start {ordinal} of {cell} under session {session}"
        ))
    }

    /// `missed` is the first filled key of the former that `result` lists as missed.
    fn missed(result: &Value) -> Option<u64> {
        result["inherited"]["missed"].as_array()?.first()?.as_u64()
    }

    /// `excused` is the key that the standing rules excuse: the key of the first act of the pattern that the former's ledger
    /// lacks. That act can have taken effect with no acknowledgment, so its miss shows no lost fill, and it shows none that
    /// was kept. No named extent holds a key.
    fn excused(result: &Value) -> Option<u64> {
        result["inherited"]["excused"].as_array()?.first()?.as_u64()
    }

    /// `judged` puts the former's rules into `result`, the standing verdict behind a fence that [`fenced`](Self::fenced)
    /// takes, with the word on the stream as its member `at_preempt` and the word on the former's launch as
    /// `former_launch` ([`Carried::launched`]). Each rule stands ahead of the ones behind it:
    ///
    /// - A boundary of another start is `check:former`, in the place of a verdict that holds and of each standing failure that
    ///   rests on the former's records. A hit of wrong bytes, `check:1` and `check:2`, stays, and so does the standing rule on
    ///   the carried store where no key missed, as for a second host that opened cold.
    /// - A miss of a filled key is `check:missed-fill` in the place of the standing rule on it, or `check:6` where the former
    ///   acknowledged an act behind the boundary and the arm asks for that: a late invalidation of the key gives both, and
    ///   the miss alone would hide it.
    /// - `check:6-silent` stays where the former's end states a cause that is no loss of its registration, and comes for a
    ///   withdrawn one whose stream ended whole with no refused write. A silence that decides nothing
    ///   ([`Carried::undecided`]) is no finding, and [`unmet`](Self::unmet) withholds its pass. A row under a session out of
    ///   order ([`Carried::disordered`]) is `check:6` beside it, since the standing rule stopped at the silence.
    ///
    /// Every other standing failure stays. Where the former's records do not read, a silence is no finding either: nothing
    /// shows which end it was, and [`unmet`](Self::unmet) withholds the pass by the read's reason.
    pub(super) fn judged(&self, result: &mut Value) {
        let Ok(carried) = &self.carried else {
            if result["reason_code"] == SILENT {
                (result["ok"], result["reason_code"]) = (true.into(), Value::Null);
            }
            return;
        };
        if let Ok(stream) = &carried.pending {
            result["at_preempt"] = json!(stream.at_preempt());
            result["former_launch"] = carried.launched(stream).into();
        }
        let code = result["reason_code"].clone();
        let holds = result["ok"] == true;
        let missed = Self::missed(result);
        let rests = code == LATE || code == SILENT || code == UNKEPT && missed.is_some();
        if let Some(why) = self.other_start(carried)
            && (holds || rests)
        {
            let beside = if holds {
                String::new()
            } else {
                format!(", beside {code}")
            };
            told(format_args!("{why}{beside}"));
            return failed_as(result, FORMER);
        }
        if code == SILENT && carried.undecided().is_some() {
            if let Some(session) = carried.disordered(self.own.as_ref()) {
                told(format_args!(
                    "a row under session {session} is out of the order of the two hosts' sessions"
                ));
                return failed_as(result, LATE);
            }
            (result["ok"], result["reason_code"]) = (true.into(), Value::Null);
        }
        let holds = result["ok"] == true;
        if let Some(key) = missed.filter(|_| holds || code == UNKEPT) {
            told(format_args!(
                "key {key}, whose last row inside the boundary is a fill, did not answer a hit"
            ));
            let late = self.arm == Arm::Event && carried.late();
            failed_as(result, if late { LATE } else { MISSED_FILL });
        } else if holds && self.arm == Arm::Event && carried.unrefused() {
            told(format_args!(
                "the former ended withdrawn, and no write of its stream was refused or left out"
            ));
            failed_as(result, SILENT);
            // The member states a former that rule 6 judged by its end, and this one is not.
            if let Some(members) = result.as_object_mut() {
                members.remove("former");
            }
        }
    }

    /// `unmet` is why the former's records give no pass, where they do not. The arm `control` gives none: the standing rules
    /// ask the former for nothing there. Nor do records that do not read, a boundary that states a refused reading of the
    /// former's end, a silence that decides nothing, and a pending
    /// record that states no one reading of the ledger or another one than the boundary, that has no end on record, that is
    /// another one than `mark` read, that is of a further stream of its tenure than the first, as a boundary of an older
    /// `mark` can name one, whose end shows no sign that the preempt met the stream ([`Pending::in_flight`]), or
    /// that names other extents than `reads`, the rows of the judged host's records with [`EXTENTS`] for each. Last, no
    /// pass comes where no fill of the former is shown: its ledger holds none inside the boundary, a key of `result` is
    /// excused, or a `fill` ran on the second host, which can have put its own value in the place
    /// of the former's also where its row is not on record.
    pub(super) fn unmet<'r>(
        &self,
        result: &Value,
        reads: impl Iterator<Item = &'r Reread>,
    ) -> Option<String> {
        if self.arm == Arm::Control {
            let (name, form) = (Reader::name("ARM"), self.form.word());
            return Some(format!(
                "{name} is control: that arm judges no former of the form {form}"
            ));
        }
        let read = self.carried.as_ref().map_err(String::clone);
        // `probe` states this where it exited 1 behind replies that it kept: the second host sees the record and no exit.
        let refused = read.as_ref().ok();
        let refused = refused.and_then(|carried| carried.boundary.former_end_refused.as_ref());
        if let Some(why) = refused {
            return Some(format!(
                "the boundary record states that the reading of the former's end was refused: {why}"
            ));
        }
        let read = read.and_then(|carried| match &carried.pending {
            Ok(stream) => Ok((carried, stream)),
            Err(why) => Err(why.clone()),
        });
        let (carried, stream) = match read {
            Ok(read) => read,
            Err(why) => return Some(why),
        };
        if let Some(why) = carried.undecided() {
            return Some(why);
        }
        if let Err(why) = stream.listed(self.form) {
            return Some(format!("the former's {why}"));
        }
        let named = |at: usize| stream.extents.get(at % EXTENTS);
        let same = (reads.enumerate()).all(|(at, read)| named(at) == Some(&read.range));
        let inside = filled(&carried.inside());
        let rules = [
            (
                stream.reading().as_ref() != Some(&carried.preempt.pending),
                "the former's pending record states another reading of its ledger than the boundary",
            ),
            (
                stream.ended.is_none(),
                "the former's pending record states no end of its stream",
            ),
            (
                stream.digest() != carried.preempt.stream,
                "the former's pending record is another one than mark read",
            ),
            // `mark` refuses such a stream. A boundary that an older one bound to it names the record that stands here.
            (
                stream.first != 1,
                "the former's pending record is of a further stream of its tenure: the second host's start waited on the first one's answer",
            ),
            (
                !stream.together || !stream.in_flight(),
                "the former's stream ended with no write out and none that a status deposed: no preempt met it",
            ),
            (
                carried.withdrew() && !stream.deposed(),
                "the former ended withdrawn, and a write of its stream has no terminal: nothing shows a refused one",
            ),
            (
                !same || stream.extents.len() != EXTENTS,
                "the two hosts' records name other extents than one another",
            ),
            (
                inside.is_empty(),
                "the former's ledger holds no fill inside the boundary, so the cycle shows none that was kept",
            ),
        ];
        if let Some((_, why)) = rules.into_iter().find(|(unmet, _)| *unmet) {
            return Some(why.to_owned());
        }
        if let Some(key) = Self::excused(result) {
            return Some(format!(
                "key {key} missed, and the first act that the former's ledger lacks is one of it: neither a lost fill nor a kept one is shown"
            ));
        }
        let Some(own) = &self.own else {
            return Some("the second host's ledger does not read".to_owned());
        };
        let wrote = |key: &u64| own.lines.iter().any(|line| line.key == *key);
        let mut keys = inside.into_iter().map(|(key, _)| key);
        if let Some(key) = keys.find(wrote) {
            return Some(format!(
                "the second host wrote key {key} ahead of this check, a key that the former had filled: no fill of the former is shown there"
            ));
        }
        self.connected.then(|| {
            format!(
                "{PATTERN} stands on the second host: a fill connected there, and it can have written a key with no row on record"
            )
        })
    }

    /// `stated` puts the former's records into `takeover`, the member of the report: the boundary record that the standing
    /// check read and the pending record, which is null where it did not read, the word on the stream and the word on the
    /// former's launch.
    pub(super) fn stated(&self, takeover: &mut Value) {
        let carried = self.carried.as_ref().ok();
        let boundary = self.marked.as_ref().map(Record::line);
        let boundary = boundary.and_then(|line| serde_json::from_str::<Value>(&line).ok());
        let stream = carried.and_then(|carried| carried.pending.as_ref().ok());
        takeover["boundary"] = boundary.into();
        takeover["former_pending"] = json!(stream);
        takeover["at_preempt"] = json!(stream.map(Pending::at_preempt));
        let launched = carried.zip(stream);
        takeover["former_launch"] =
            json!(launched.map(|(carried, stream)| carried.launched(stream)));
    }
}
