//! The takeover's commands. Each asks the recording disk of the last start's tenure for one act, waits for the
//! record that answers it and prints that record as its one line.
//!
//! A command exits 2 for a word it cannot take, a word that is not the form of the cycle's last start, a state
//! directory it cannot hold, a last start whose records it refuses or that another of these commands asks, and 1 with no
//! line at once behind a refused open
//! and where the state it waits for does not come inside its limit, which bounds each of its waits by itself. A standing
//! record of the stream or of a check that a command asks for ends it with 1 and no line as well, ahead of its ask, where
//! that record is of another session or start record, or does not state the four named extents. The two checks end so
//! behind either of their records, and behind one of this tenure that a named extent failed; a readback where it has no
//! overwrite to stand behind or came ahead of its wait; `pending` in a form of a made mark whose record states no whole
//! listing of the store; and `successor` where the restart took no interrupted start over, the second host's record states
//! no takeover on a made mark, or the fence shows no takeover. `late`, which asks the disk for nothing and prints what it
//! left at the tenure's end, ends so where that record does not come inside the limit or is no late attempt. A command
//! exits 1 with its line where a named extent is not equal to its verified block, by a failed command or by another byte,
//! and `late` where the device accepted a late write or read.

use std::cell::RefCell;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use super::super::super::cell::binding::Host;
use super::super::super::cell::boundary::preempt::opened;
use super::super::super::cell::commands::{self, Var, last_open, own_euid, stated_as, told};
use super::super::super::cell::exercise::{Exercise, preceding, record_name, reserved};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::ledger::LEDGER;
use super::super::super::cell::measure::{clock_us, inside, persisted_by, tagged};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::rules::Opening;
use super::super::super::cell::state;
use super::super::super::cell::tools::Printed;
use super::super::authority::holder_synced;
use super::super::commands::{demanded, usage};
use super::super::crash::{ASK_AGAIN, Timing, WATCH, answer, window};
use super::super::instant::once;
use super::super::instants::{Journal, line, recorded};
use super::super::reading::launched;
use super::super::successor as overtaking;
use super::block::{Ranges, ranges};
use super::desk::PATIENCE_US;
use super::fence::{Fence, Issuer};
use super::form::{Form, TAKEOVER, Taker, matched};
use super::late::Late;
use super::pairing::own_ledger;
use super::records::{ASK, Act, Answer, Ask, Of, Overwrite, Pending, Readback};
use crate::failover::evidence::Pair;

/// The short name of the variable that states how long `readback` waits behind the overwrite, in milliseconds.
const READBACK: &str = "READBACK_MS";
const DEFAULT_READBACK_MS: u64 = 2_000;

/// The state-directory entries that one command's ask adds: the two asks, the two records that answer them and a
/// staging name for each.
const RESERVE: usize = 8;

/// How a command ends short of its line: the exit and the reason.
pub(super) type Cut = (i32, String);

pub(super) fn unmet(why: String) -> Cut {
    (1, why)
}

/// The start a command asks: the cycle's exercise over the held state directory, and the last start with the digest of its
/// record, its accepted open and the session it opened under. `_alone` is the lock of [`alone`], which the command holds to its end.
struct Asked {
    exercise: Exercise,
    _held: File,
    _alone: File,
    ordinal: u64,
    started: String,
    open: Opening,
    session: u64,
}

/// `held` opens the state directory `dir` of `owner` and syncs each directory that holds a name of its path. Each is
/// opened as a directory with no wait, so an entry of another kind that took its name behind the walk of the path is
/// refused at once.
fn held(dir: &Path, owner: u32) -> Result<File, String> {
    let held = commands::state_opened(dir, owner)?;
    let synced = persisted_by(dir, &mut |holder| {
        WALKED.with_borrow_mut(|walked| walked.as_mut().map(|walked| walked(holder)));
        holder_synced(holder)
    });
    synced.map_err(|error| format!("{}: {:?}", Reader::name("STATE"), error.kind()))?;
    Ok(held)
}

/// A case's hook of [`held`], which takes the directory that is synced next.
type Walked = Box<dyn FnMut(&Path)>;

thread_local! {
    /// It holds nothing unless a case installed a hook on the thread of its command.
    pub(super) static WALKED: RefCell<Option<Walked>> = const { RefCell::new(None) };
}

/// `alone` takes the lock under which one takeover's command at a time asks the start `ordinal`: the kernel's, on that
/// start's open record, which its owner writes once and which no other command locks. So no two asks take one number, and
/// none is published between a command's read of the standing records and its own ask. It keeps out no command of another
/// exercise, and it does not end an ask whose command ended.
fn alone(dir: &Path, ordinal: u64) -> Result<File, String> {
    let name = record_name("open", ordinal);
    let record = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(&name));
    let record = record.map_err(|error| format!("{name}: {:?}", error.kind()))?;
    match record.try_lock() {
        Ok(()) => Ok(record),
        Err(TryLockError::WouldBlock) => {
            Err(format!("another takeover's command asks start {ordinal}"))
        }
        Err(TryLockError::Error(error)) => Err(format!("{name}: {:?}", error.kind())),
    }
}

impl Asked {
    /// `of` holds the state directory of `owner` and reads its last start, which was given the command's `form`. `names` is
    /// the count of the names that the command can add to that directory.
    fn of(exercise: &Exercise, (owner, form): (u32, Form), names: usize) -> Result<Self, Cut> {
        let refused = |why: String| (2, why);
        let held = held(&exercise.base.state, owner).map_err(refused)?;
        let mut exercise = exercise.clone();
        exercise.base.state = commands::pinned(&held);
        let workload = commands::admitted_workload(&exercise).map_err(refused)?;
        let (ordinal, open) = last_open(&exercise, &workload).map_err(refused)?;
        matched(&exercise.base, ordinal, Some(form)).map_err(refused)?;
        let unread = || refused(format!("{} does not read", record_name("start", ordinal)));
        let started = launched(&exercise.base.state, ordinal).ok_or_else(unread)?;
        let alone = alone(&exercise.base.state, ordinal).map_err(refused)?;
        reserved(&exercise.base.state, "the takeover's command", names).map_err(refused)?;
        let accepted = open.session.filter(|_| open.open != Opened::Refused);
        let session =
            accepted.ok_or_else(|| unmet(format!("the open of start {ordinal} was refused")))?;
        Ok(Self {
            exercise,
            _held: held,
            _alone: alone,
            ordinal,
            started,
            open,
            session,
        })
    }

    /// `quiet` waits until the owner's record shows its journal idle: every block that the journal holds is written
    /// and certified to the journal's end, which counts the records of the block still open, every acknowledged act
    /// lies below that end, and no act is in flight. A record that states no end shows no idle journal. It shows
    /// nothing of a checkpoint's capture or publication, which can still run or start behind it.
    fn quiet(&self, (clock, pause): Timing<'_>) -> Result<(), Cut> {
        let base = &self.exercise.base;
        let limit_us = window(clock, base.limit_s).map_err(unmet)?;
        let at = (base.state.as_path(), base, self.ordinal);
        loop {
            let record = answer(at, self.session, (&mut *clock, limit_us), &mut *pause);
            let record = record.map_err(unmet)?;
            let Journal {
                certified,
                persisted,
                end,
                ..
            } = record.journal;
            let written =
                [certified, persisted].map(Some) == [end; 2] && record.owed == record.acked;
            if written && record.in_flight.is_none() {
                return Ok(());
            }
            pause(ASK_AGAIN);
        }
    }

    /// `ask` publishes an ask for `act`, which `T` answers, and waits for the record that answers it. The ask's number is
    /// one above the standing ask's and each answer's that stands, so no record that stands answers it, also where the
    /// ask is lost. One command at a time asks a start ([`alone`]).
    ///
    /// A record of this ask answers it only while [`Answer::answers`] holds for it. The command syncs the state directory
    /// ahead of its return, since a record is visible behind its rename also where the owner's own sync of the directory
    /// failed. Limit: a file system can report a failed write of the directory once and answer the next sync with
    /// success, so behind such a failure a record that a command printed can be gone after a power cut, and the cycle
    /// then gives no result.
    fn ask<T: Answer>(&self, act: Act, (clock, pause): Timing<'_>) -> Result<T, Cut> {
        let base = &self.exercise.base;
        let (dir, ordinal) = (base.state.as_path(), self.ordinal);
        let limit_us = window(clock, base.limit_s).map_err(unmet)?;
        let standing = recorded::<Ask>(dir, ASK, ordinal, base).map_err(unmet)?;
        let asked = standing.map_or(0, |ask| ask.of.ask);
        let streamed = self.numbered::<Pending>()?;
        let checked = self
            .numbered::<Overwrite>()?
            .max(self.numbered::<Readback>()?)
            .max(self.numbered::<Fence>()?);
        let number = asked.max(streamed).max(checked).checked_add(1);
        let number =
            number.ok_or_else(|| unmet(format!("start {ordinal} takes no further ask")))?;
        let of = Of {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            started: self.started.clone(),
            session: self.session,
            ask: number,
        };
        let name = record_name(ASK, ordinal);
        state::publish(
            dir,
            &name,
            line(&Ask {
                of: of.clone(),
                act,
            })
            .as_bytes(),
        )
        .map_err(|error| unmet(format!("{name}: {:?}", error.kind())))?;
        loop {
            let record = self.read::<T>()?;
            if !inside(clock(), limit_us) {
                return Err(unmet(format!(
                    "the disk of start {ordinal} stated no {} record for ask {number} inside the limit",
                    T::KIND
                )));
            }
            let Some(record) = record.filter(|record| record.of().ask == number) else {
                pause(WATCH);
                continue;
            };
            if *record.of() == of && record.answers(act) {
                return self.synced().map(|()| record);
            }
            return Err(unmet(format!(
                "{} is no answer to ask {number}",
                record_name(T::KIND, ordinal)
            )));
        }
    }

    fn synced(&self) -> Result<(), Cut> {
        state::sync_directory(&self.exercise.base.state)
            .map_err(|error| unmet(format!("the state directory's sync: {:?}", error.kind())))
    }

    /// `late` waits for the late record of the last start and holds it to `own` ([`Late::judged`]). The disk writes it as
    /// the tenure ends, so it stands behind that, and the command syncs the directory ahead of its return as
    /// [`ask`](Self::ask) does.
    ///
    /// # Errors
    ///
    /// 2 where the start's successor record stands: this directory is then the second host's. 1 where no record comes
    /// inside the limit, and for one that [`stands`](Self::stands) or the rule refuses.
    fn late(&self, own: Pair, ranges: &Ranges, (clock, pause): Timing<'_>) -> Result<Late, Cut> {
        let (base, ordinal) = (&self.exercise.base, self.ordinal);
        let name = overtaking::record_name(ordinal);
        match std::fs::symlink_metadata(base.state.join(&name)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(unmet(format!("{name}: {:?}", error.kind()))),
            Ok(_) => {
                return Err((
                    2,
                    format!("{name} stands: the late record is the former's, on the first host"),
                ));
            }
        }
        let limit_us = window(clock, base.limit_s).map_err(unmet)?;
        loop {
            let record = self.stands::<Late>(ranges)?;
            if !inside(clock(), limit_us) {
                return Err(unmet(format!(
                    "the disk of start {ordinal} left no late record inside the limit"
                )));
            }
            if let Some(record) = record {
                record.judged(own, PATIENCE_US).map_err(unmet)?;
                return self.synced().map(|()| record);
            }
            pause(WATCH);
        }
    }

    fn read<T: Answer>(&self) -> Result<Option<T>, Cut> {
        let base = &self.exercise.base;
        recorded::<T>(&base.state, T::KIND, self.ordinal, base).map_err(unmet)
    }

    /// `numbered` is the ask that the standing record of `T`'s kind answers, or 0 where none stands.
    fn numbered<T: Answer>(&self) -> Result<u64, Cut> {
        Ok(self.read::<T>()?.map_or(0, |record| record.of().ask))
    }

    /// The record of `T`'s kind of the last start, or `None` where none stands.
    ///
    /// # Errors
    ///
    /// The record's name where it is of another session than this tenure's, which contradicts the start's accepted open,
    /// or of another start record, which an earlier launch of the ordinal left, and [`whole`]'s error. The record stays:
    /// an answer to a further ask would take its name.
    fn stands<T: Answer>(&self, ranges: &Ranges) -> Result<Option<T>, Cut> {
        let Some(record) = self.read::<T>()? else {
            return Ok(None);
        };
        let of = record.of();
        if (of.session, &of.started) != (self.session, &self.started) {
            let name = record_name(T::KIND, self.ordinal);
            return Err(unmet(format!(
                "{name} is of another session than the start's accepted open, or of another start record"
            )));
        }
        whole(record, ranges).map(Some)
    }

    /// `unfailed` is the standing overwrite of this tenure. It refuses a further check of the extents behind one of this
    /// tenure that an extent failed: the next answer would take the failed record's name, and the cycle's evidence with
    /// it. The disk refuses it too (FAILED-STAYS of `disk.rs`), where the failed record does not stand yet.
    fn unfailed(&self, ranges: &Ranges) -> Result<Option<Overwrite>, Cut> {
        let overwrite = self.stands::<Overwrite>(ranges)?;
        let readback = self.stands::<Readback>(ranges)?;
        let exact = overwrite.as_ref().is_none_or(Answer::exact)
            && readback.as_ref().is_none_or(Answer::exact);
        match exact {
            true => Ok(overwrite),
            false => Err(unmet(format!(
                "start {} holds a record of an extent that is not equal to its verified block, and it stays",
                self.ordinal
            ))),
        }
    }
}

pub(super) fn cut((exit, why): Cut) -> i32 {
    if exit == 2 {
        return usage(&why);
    }
    told(format_args!("{why}"));
    exit
}

/// `named` is the named extents below `bound`, the owner's byte bound.
fn named(bound: u64) -> Result<Ranges, Cut> {
    ranges(bound).ok_or_else(|| unmet(format!("no named extents lie below {bound} bytes")))
}

/// `whole` passes a record that states the named extents `ranges` ([`Answer::states`]).
fn whole<T: Answer>(record: T, ranges: &Ranges) -> Result<T, Cut> {
    if record.states(ranges) {
        return Ok(record);
    }
    let name = record_name(T::KIND, record.of().ordinal);
    Err(unmet(format!(
        "{name} does not state the four named extents below the owner's bytes"
    )))
}

/// `answered` prints the record a command asked for as its one line. Its exit is 1 with the line where the record is
/// not exact, and 1 with no line where nothing failed and a command was never tried ([`Answer::untried`]): that record
/// stands and is no result.
fn answered<T: Answer>(asked: Result<T, Cut>, out: &mut impl Write) -> i32 {
    let printed = asked.and_then(|record| {
        if let Some(why) = record.untried() {
            return Err(unmet(why));
        }
        let printed = tagged(out, T::TAG, line(&record).trim_end());
        let printed = printed.map(|()| i32::from(!record.exact()));
        printed.map_err(|error| unprinted(&error))
    });
    printed.unwrap_or_else(cut)
}

fn unprinted(error: &std::io::Error) -> Cut {
    unmet(format!("standard output: {:?}", error.kind()))
}

/// `overtaken` is the former that the start `ordinal` of `dir` took the volume over from, by its pair and with the whole
/// record: the start's successor record states it behind an accepted takeover on a made mark by `own`, this host's pair.
/// `open` is that start's open. A second host of the forms `foreign` and `refused` that opened cold took the volume over all
/// the same, so its fence is asked for and the check judges it. Every form that `taker` does not state as one that may
/// open cold ([`Form::cold`]) is held to a warm open here.
///
/// # Errors
///
/// 2 with the refusal of the form where no such record stands: this directory is then the former's, whose start took
/// nothing over. 1 for a record that does not read or hold beside the start's open, that is of another start or states
/// a played mark, that names another pair as the successor's, or that states no pair of the former.
pub(super) fn overtaken(
    (dir, ordinal, open): (&Path, u64, &Opening),
    (form, taker): (Form, Taker),
    own: Pair,
) -> Result<(Issuer, overtaking::Record), Cut> {
    let name = overtaking::record_name(ordinal);
    let named = |why: String| unmet(format!("{name}: {why}"));
    let text = state::read(dir, &name).map_err(|error| named(format!("{:?}", error.kind())))?;
    let text = text.ok_or_else(|| (2, elsewhere(form)))?;
    let record = overtaking::Record::parse(&text).map_err(named)?;
    let held = if taker.cold {
        overtaking::Record::held_beside
    } else {
        overtaking::Record::held_to
    };
    held(&record, open).map_err(named)?;
    let issuer = |(host_id, key)| Issuer { host_id, key };
    let made = record.made && record.ordinal == ordinal;
    let (former, successor) = record.hosts.clone();
    let ours = made && successor.map(issuer) == Some(own.into());
    let none =
        || named("it states no takeover of this start by this host on a made mark".to_owned());
    let former = former.filter(|_| ours).map(issuer).ok_or_else(none)?;
    Ok((former, record))
}

/// `pending` asks the disk of the last start for its stream over the four named extents below `bound`, the owner's byte
/// bound, and prints the record of one that runs. A stream's record that stands and is no such tenure's is refused ahead
/// of both asks. In the forms of a made mark the record states the store as well, whole, and in no other
/// ([`Pending::listed`]): behind one that was not read whole a further ask gets a listing of its own. It states a reading
/// of the ledger there too, which a further ask repairs for no stream that lost it.
pub(super) fn pending(
    exercise: &Exercise,
    by: (u32, Form),
    bound: u64,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, by, RESERVE).and_then(|asked| {
        let ranges = named(bound)?;
        asked.stands::<Pending>(&ranges)?;
        asked.quiet((&mut *clock, &mut *pause))?;
        let record = whole(asked.ask::<Pending>(Act::Pending, (clock, pause))?, &ranges)?;
        record.listed(by.1).map_err(unmet)?;
        // The second host starts behind this line, so a reading that bounds no rows of the cycle's ledger is told ahead of it.
        if let Some(reading) = record.reading() {
            let path = asked.exercise.base.state.join(LEDGER);
            let rows = opened(&path, &reading).ok().and_then(|(rows, _)| rows);
            let own = own_ledger(&asked.exercise).and(rows);
            own.ok_or_else(|| unmet("the bytes of the ledger that the record states are no whole rows of this cycle's".to_owned()))?;
        }
        Ok(record)
    });
    answered(asked, out)
}

/// `former` is the start that the start `ordinal` took over: the last one ahead of it whose open was accepted
/// ([`preceding`]). It ended by a kill or an interruption, so it left no end record or one of a failed end.
///
/// # Errors
///
/// [`preceding`]'s refusal, no such start, and a former whose end record reads clean: it stopped, and nothing was taken
/// over from it. A start between the two that entered its tenure and left no open record ends the search, since it may
/// have opened: the start is refused then too, and the reason names both cases.
pub(super) fn former(base: &Base, ordinal: u64) -> Result<u64, String> {
    match preceding(&base.state, ordinal, base)? {
        None => Err(format!(
            "start {ordinal} took over from no start that the records show: none ahead of it has an accepted open on record, or a later one of them entered its tenure and left no open record"
        )),
        Some((former, Some(0))) => Err(format!(
            "start {ordinal} took over from no start of the cycle: start {former} ahead of it stopped clean"
        )),
        Some((former, _)) => Ok(former),
    }
}

/// `successor` asks for the fence of the start that took the volume over, and is no result unless that fence shows the
/// takeover by `own`, the pair of the host that the successor of the form runs on ([`issuing`]). In the form `self` that
/// start is a restart that the cycle made behind an interrupted one ([`former`]), and it preempted its own host's
/// registration ([`Fence::preempted`]). In the two other forms it is the second host's, and it preempted the pair that the
/// carried records state for the former ([`overtaken`], [`Fence::took`]). A cold open there is refused behind the fence,
/// which the disk has published by then for the check.
pub(super) fn successor(
    exercise: &Exercise,
    by: (u32, Form),
    own: Pair,
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    succeeding(exercise, (by, by.1.taker()), own, timing, out)
}

/// `succeeding` is [`successor`] for a form that answers as `taker` states. The question for a warm open stands ahead of
/// the choice of the fence's road: where the form is none that may open cold ([`Form::cold`]), a taking start that opened
/// cold is refused ahead of any ask, on the second host's road and on the restart's alike.
pub(super) fn succeeding(
    exercise: &Exercise,
    (by, taker): ((u32, Form), Taker),
    own: Pair,
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, by, RESERVE).and_then(|asked| {
        taker.warm(asked.ordinal, asked.open.open).map_err(unmet)?;
        let overtaken = match taker.second {
            true => {
                let of = (
                    asked.exercise.base.state.as_path(),
                    asked.ordinal,
                    &asked.open,
                );
                Some(overtaken(of, (by.1, taker), own)?)
            }
            false => {
                former(&asked.exercise.base, asked.ordinal).map_err(unmet)?;
                None
            }
        };
        let fence = asked.ask::<Fence>(Act::Fence, timing)?;
        let shown = match &overtaken {
            Some((issuer, record)) => (fence.took(own, issuer)).and_then(|()| {
                let name = overtaking::record_name(asked.ordinal);
                (record.held_to(&asked.open)).map_err(|why| format!("{name}: {why}"))
            }),
            None => fence.preempted(own),
        };
        shown.map(|()| fence).map_err(unmet)
    });
    answered(asked, out)
}

/// The pair that the successor of a takeover of `form` issues its commands as: the second host's fixed one, or in the
/// form `self` the first host's.
pub(super) fn issuing(form: Form) -> Pair {
    match form.made() {
        true => overtaking::pair(),
        false => demanded(),
    }
}

/// `overwrite` asks for verified blocks over the named extents below `bound` and their first read, and for nothing behind
/// a check of this tenure that an extent failed.
pub(super) fn overwrite(
    exercise: &Exercise,
    by: (u32, Form),
    bound: u64,
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, by, RESERVE).and_then(|asked| {
        let ranges = named(bound)?;
        asked.unfailed(&ranges)?;
        whole(asked.ask::<Overwrite>(Act::Overwrite, timing)?, &ranges)
    });
    answered(asked, out)
}

/// `readback` asks for its reads of the named extents below `bound` once `wait_us` have passed behind the overwrite of
/// the tenure that serves. The wait ends inside `wait_us`, since a record that states a time ahead of this clock is
/// refused. The ask names that overwrite, and an answer that names another one is none ([`Answer::answers`]). An exact
/// answer is a result only for that overwrite and that wait: its own `waited_us`, which the owner's
/// clock gave, is no shorter, and the overwrite whose record stands behind it is the one that this command waited on. The
/// disk's worker publishes a later overwrite ahead of a readback of its blocks. An unequal extent is told in each case.
pub(super) fn readback(
    exercise: &Exercise,
    by: (u32, Form),
    (bound, wait_us): (u64, u64),
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, by, RESERVE).and_then(|asked| {
        let (ranges, ordinal) = (named(bound)?, asked.ordinal);
        let none = || unmet(format!("start {ordinal} overwrote no named extent"));
        let overwrite = asked.unfailed(&ranges)?.ok_or_else(none)?;
        let streamed = asked.stands::<Pending>(&ranges)?;
        if streamed.is_some_and(|stream| stream.of.ask > overwrite.of.ask) {
            return Err(unmet(format!(
                "a stream of start {ordinal} began behind its overwrite and wrote over the verified blocks"
            )));
        }
        let due = overwrite.at_us.saturating_add(wait_us);
        loop {
            let now = clock().ok_or_else(|| unmet("the clock".to_owned()))?;
            if overwrite.at_us > now {
                return Err(unmet(format!(
                    "the overwrite of start {ordinal} states a time ahead of this clock"
                )));
            }
            match due.saturating_sub(now) {
                0 => break,
                left => pause(Duration::from_micros(left)),
            }
        }
        let act = Act::Readback {
            asked_wait_us: wait_us,
            overwrite_ask: overwrite.of.ask,
        };
        let record = whole(asked.ask::<Readback>(act, (clock, pause))?, &ranges)?;
        if !record.exact() {
            return Ok(record);
        }
        if let Some(why) = record.early() {
            return Err(unmet(why));
        }
        let standing = asked.stands::<Overwrite>(&ranges)?;
        match standing.is_some_and(|standing| standing.of.ask == overwrite.of.ask) {
            true => Ok(record),
            false => Err(unmet(format!(
                "another overwrite of start {ordinal} ended ahead of its readback"
            ))),
        }
    });
    answered(asked, out)
}

/// `late` prints what the disk of a displaced owner tried on the named extents below `bound` behind the loss of its
/// registration. In the form `refused` that is the record of the former's start, whose owner issued its commands as
/// `own` ([`Asked::late`]). In the two other forms a disk tries nothing there: the line reads `LATE none`, and an entry at
/// the record's name contradicts the form and is exit 1 with no line.
pub(super) fn late(
    exercise: &Exercise,
    by: (u32, Form),
    (own, bound): (Pair, u64),
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, by, 0).and_then(|asked| match by.1 {
        Form::Refused => asked.late(own, &named(bound)?, timing).map(Some),
        Form::Own | Form::Foreign => {
            untried(&asked.exercise.base, asked.ordinal, by.1).map(|()| None)
        }
    });
    match asked.transpose() {
        Some(asked) => answered(asked, out),
        None => tagged(out, Late::TAG, "none").map_or_else(|error| cut(unprinted(&error)), |()| 0),
    }
}

/// `untried` is an error where an entry stands at the late record's name of the start `ordinal`, whose form `form` tries
/// nothing late.
pub(super) fn untried(base: &Base, ordinal: u64, form: Form) -> Result<(), Cut> {
    let name = record_name(Late::KIND, ordinal);
    match state::read(&base.state, &name) {
        Ok(None) => Ok(()),
        _ => Err(unmet(format!(
            "{name} stands, and the form {} tries nothing late",
            form.word()
        ))),
    }
}

/// `stated` reads the exercise of a takeover's command and the form that its word names.
fn stated(var: Var<'_>) -> Result<(Exercise, Form), String> {
    let exercise = stated_as(var, (0, (own_euid(), &Host::system())))?;
    let name = Reader::name(TAKEOVER);
    let unset = || format!("{name} is not set: a takeover's command takes the form of its cycle");
    Ok((exercise, Form::read(var)?.ok_or_else(unset)?))
}

/// `waited` reads how long a readback waits, in microseconds. An unset and an empty variable give the default, and one
/// read of the variable gives the number.
///
/// # Errors
///
/// The variable with its value, for one that is no whole number of milliseconds below the command's limit.
pub(super) fn waited(var: Var<'_>, limit_s: u64) -> Result<u64, String> {
    let ms = match Reader(var).set(READBACK)?.filter(|text| !text.is_empty()) {
        Some(text) => Reader(&|_| Some(text.clone().into())).number(READBACK)?,
        None => DEFAULT_READBACK_MS,
    };
    let limit_us = limit_s.saturating_mul(1_000_000);
    let wait_us = ms.checked_mul(1_000).filter(|wait| *wait < limit_us);
    let rule = format!("a wait below the command's limit of {limit_s} s, in milliseconds");
    wait_us.ok_or_else(|| Reader::refused(READBACK, &ms.to_string(), &rule))
}

fn run(
    var: Var<'_>,
    command: impl FnOnce(&Exercise, (u32, Form), Timing<'_>, &mut Printed) -> Result<i32, String>,
) -> i32 {
    let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
    let ran = stated(var)
        .and_then(|(exercise, form)| command(&exercise, (0, form), timing, &mut Printed));
    ran.unwrap_or_else(|why| usage(&why))
}

pub(crate) fn pending_command(var: Var<'_>) -> i32 {
    run(var, |exercise, by, timing, out| {
        Ok(pending(exercise, by, exercise.base.bytes, timing, out))
    })
}

/// `successor_command` refuses a held instant beside a made mark ([`overtaking::unjoined`]) ahead of the exercise's words,
/// as the second host's start does.
pub(crate) fn successor_command(var: Var<'_>) -> i32 {
    let var: Var<'_> = &once(var, Reader::name(TAKEOVER));
    let made = Form::read(var).map(|form| form.filter(|form| form.made()));
    let joined = made.and_then(|form| form.map_or(Ok(()), |form| overtaking::unjoined(var, form)));
    if let Err(why) = joined {
        return usage(&why);
    }
    run(var, |exercise, by, timing, out| {
        Ok(successor(exercise, by, issuing(by.1), timing, out))
    })
}

/// `first_host` admits the form of a check under the event arm: the check judges the first host's own successor and, beside
/// the peer's records, the second host's.
///
/// # Errors
///
/// None for a form of today. A form that no check judges belongs here.
pub(crate) fn first_host(form: Option<Form>) -> Result<(), String> {
    match form {
        None => Ok(()),
        Some(Form::Own | Form::Foreign | Form::Refused) => Ok(()),
    }
}

fn elsewhere(form: Form) -> String {
    let rule = "its successor runs on the second host, whose cycle this directory does not hold";
    Reader::refused(TAKEOVER, form.word(), rule)
}

/// `unarmed` refuses the takeover's word at the gated check, whose verdict the standing rules alone give.
///
/// # Errors
///
/// The takeover's variable where it is set.
pub(crate) fn unarmed(var: Var<'_>) -> Result<(), String> {
    let judged = "the crash's check judges the cycle of a takeover";
    match Form::read(var)? {
        None => Ok(()),
        Some(form) => Err(Reader::refused(TAKEOVER, form.word(), judged)),
    }
}

pub(crate) fn overwrite_command(var: Var<'_>) -> i32 {
    run(var, |exercise, by, timing, out| {
        Ok(overwrite(exercise, by, exercise.base.bytes, timing, out))
    })
}

pub(crate) fn readback_command(var: Var<'_>) -> i32 {
    run(var, |exercise, by, timing, out| {
        let wait_us = waited(var, exercise.base.limit_s)?;
        let reads = (exercise.base.bytes, wait_us);
        Ok(readback(exercise, by, reads, timing, out))
    })
}

pub(crate) fn late_command(var: Var<'_>) -> i32 {
    run(var, |exercise, by, timing, out| {
        let of = (demanded(), exercise.base.bytes);
        Ok(late(exercise, by, of, timing, out))
    })
}
