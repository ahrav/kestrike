//! The commands of a crash with device writes outstanding, and of a device loss, on the gated owner. `fill` sends
//! the cycle's pattern to the instant its start was armed with, `kill` ends the owner's unit by SIGKILL, `reuse`
//! refills behind the next start until the recorded ranges are covered, `loss` waits for the record and the end of
//! an owner whose device is lost, and `check` judges the cycle.
//!
//! Invariants:
//!
//! - STANDING-FIRST: `fill` and `check` run the cell's standing fill and check through the seams those take, `kill`
//!   runs the standing stop over units that kill, and `loss` runs that stop's lock, wait and release over units
//!   that it leaves to end by themselves. No file of the cell changes.
//! - PASS-THROUGH: [`Relay`] and [`Tap`] hand each request to the connection they hold and return its reply
//!   unchanged, in the order they were asked.
//! - ROW-BEHIND-ACK: the stream of `fill` and the refills of `reuse` append a ledger row only behind the owner's
//!   acknowledgment under the open record's session.
//! - NO-RESULT: `check` prints `RESULT` only for a cycle whose interrupted start reached its instant and whose
//!   reuse covered the recorded ranges or ended at a hit with other bytes, or whose interrupted start was armed
//!   with `loss` and left its loss record, with a count of owed acts in that record or, where it states none, in
//!   an answer of the owner to an ask that is numbered above 0 and counts every act the loss record acknowledges
//!   as owed; it then leaves the standing verdict as it reads unless a rule of its own fails. A cycle is no
//!   result too where it was given an instant and has no interrupted start; where a start below the judged one
//!   was armed with `loss` and left no loss record (the judged start, the restart, owes none); where a loss
//!   record stands beside no armed record of `loss` or beside a clean end record of its start; where the judged
//!   start was given `loss` and the start it stands behind itself was not armed with it or stopped cleanly; where
//!   an interrupted session holds rows and no record of it states what it owes, a loss record with no count that
//!   no such answer completes among them; where a session's rows number fewer than its record's acknowledged
//!   acts less one; and where the rows of a session that was armed with `loss` number fewer than its loss
//!   record's owed acts, since a loss costs the ledger no row.
//! - MARK-STANDS: `loss` reads the custody mark and writes none: no line of it clears, replaces or unlinks the
//!   stop mark of an owner whose driver's stop is unproven.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::cell::binding::{Binder, Host};
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::{
    self, Seen, Var, last_open, outside_state, own_euid, stated_as, told,
};
use super::super::cell::device::no_iommu_allowed;
use super::super::cell::exercise::{
    Exercise, clean, end_status, identity_serial, in_host_time, last_start, opening as opened,
    ordinals, record_name, reserved, started,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{Book, Ledger, Line};
use super::super::cell::measure::{clock_us, inside, marked, tagged};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::{Opening, follows, unwritten};
use super::super::cell::said::Deferred;
use super::super::cell::state;
use super::super::cell::tools::{Clock, Printed};
use super::super::cell::units::{Live, Stopped, Systemd, Units};
use super::commands::usage;
use super::instants::{self, Armed, Given, Instant, Lost, Record, recorded};

/// The period at which a command reads the state directory for the owner's record.
const WATCH: Duration = Duration::from_millis(10);
/// The least time between two asks of a `fill` that waits for every acknowledged act to be owed.
const ASK_AGAIN: Duration = Duration::from_millis(100);
/// `reuse` reserves 8 state-directory entries: its record, its asks and a staging name for each.
const REUSE_RESERVE: usize = 8;
/// The name of the cell's stop mark in the state directory, which holds the id of the boot that set it.
const STOP_MARK: &str = "cell-unstopped";

fn failed(why: &str) -> i32 {
    told(format_args!("{why}"));
    1
}

/// The deadline of one wait: `limit_s` seconds behind the clock's reading at the call.
fn window(clock: &mut dyn FnMut() -> Option<u64>, limit_s: u64) -> Result<u64, String> {
    let end = clock().and_then(|now| now.checked_add(limit_s.checked_mul(1_000_000)?));
    end.ok_or_else(|| "the clock".to_owned())
}

/// The request of `op` on `key` at `version`, in the class the pattern gives the key.
fn asked(pattern: &Pattern, op: Op, key: u64, version: u64) -> Request {
    Request {
        op,
        key,
        version,
        class: pattern.class(key),
    }
}

/// The keys whose last ledger row is a fill, each with that row's version, in the order of those rows.
pub(crate) fn filled(ledger: &Ledger) -> Vec<(u64, u64)> {
    let rows = || (0..).zip(&ledger.lines);
    let last: BTreeMap<u64, usize> = rows().map(|(at, line)| (line.key, at)).collect();
    let fills = rows().filter(|(at, line)| line.op == Op::Fill && last.get(&line.key) == Some(at));
    fills.map(|(_, line)| (line.key, line.version)).collect()
}

/// `sessioned` requires the owner's reply to stand under `session`, the session of the open record.
fn sessioned(reply: &Reply, session: u64) -> Result<(), String> {
    match reply.session == session {
        true => Ok(()),
        false => Err(format!(
            "the owner answers under session {}, and the open record names session {session}",
            reply.session
        )),
    }
}

/// The state directory, the cycle's base and the ordinal of the start a command serves.
type At<'a> = (&'a Path, &'a Base, u64);

/// A command's clock and its pause: the wait between two refills of its stream and between two reads or two
/// asks for the owner's record. The watcher of a fill and the fill's wait for that watcher's relay sleep on
/// the host's clock: the watcher runs on a thread of its own, which the command's pause does not cross.
pub(crate) type Timing<'t> = (
    &'t mut dyn FnMut() -> Option<u64>,
    &'t mut dyn FnMut(Duration),
);

/// The cycle's last start with what it was armed with, `None` for a start that was given no instant.
///
/// # Errors
///
/// `last_armed` returns the failure of the start history's read and the refusal of the armed record.
fn last_armed(dir: &Path, base: &Base) -> Result<(u64, Option<Armed>), String> {
    let last =
        last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))?;
    Ok((last, Armed::read(dir, base, last)?))
}

/// `answer` publishes an ask for the owner of the start `at` names and waits for the record that states it, one
/// `pause` of `WATCH` between two reads.
///
/// # Errors
///
/// `answer` returns [`instants::ask`]'s error, the refusal of the owner's record, and an error where no record
/// states the ask ahead of `limit_us`.
fn answer(
    at: At<'_>,
    (clock, limit_us): Clock<'_>,
    pause: &mut dyn FnMut(Duration),
) -> Result<Record, String> {
    let (dir, base, ordinal) = at;
    let number = instants::ask(dir, base, ordinal)?;
    loop {
        match Record::read(dir, base, ordinal)? {
            Some(record) if record.ask == Some(number) => return Ok(record),
            _ if !inside(clock(), limit_us) => {
                return Err(format!(
                    "the owner of start {ordinal} stated no record for ask {number} inside the limit"
                ));
            }
            _ => pause(WATCH),
        }
    }
}

/// What the connection of a `fill` notes for its command: the connection itself, kept for the stream behind the
/// standing fill, with the pattern and the session it was made under; the count of the owner's acknowledgments;
/// and whether the last call ended with no reply.
struct Noted<C> {
    call: RefCell<Option<C>>,
    under: RefCell<Option<(Pattern, Option<u64>)>>,
    acked: Cell<u64>,
    cut: Cell<bool>,
}

/// `Relay` is the `Call` the standing fill sends through. Beside `streaming` it publishes the fill's one ask
/// behind the acknowledgment that `ask` counts, and stores the ask's number where the watcher reads it.
struct Relay<'n, C> {
    noted: &'n Noted<C>,
    ask: Option<(At<'n>, u64, &'n AtomicU64)>,
}

impl<C: Call> Call for Relay<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let noted = self.noted;
        let mut held = noted.call.borrow_mut();
        let call = held.as_mut().ok_or("the fill holds no connection")?;
        let reply = call.call(request);
        match &reply {
            Ok(reply) if reply.replied == Replied::Acked => {
                noted.acked.set(noted.acked.get() + 1);
                if let Some(((dir, base, ordinal), after, asked)) = self.ask
                    && noted.acked.get() == after
                {
                    match instants::ask(dir, base, ordinal) {
                        Ok(number) => asked.store(number, Ordering::Release),
                        Err(why) => told(format_args!("{why}")),
                    }
                }
            }
            Ok(_) => {}
            Err(_) => noted.cut.set(true),
        }
        reply
    }
}

/// `Ended` raises its flag at its drop, so the watcher of a fill ends also where the fill's scope unwinds.
struct Ended<'f>(&'f AtomicBool);

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// `watched` reads for the owner's record of `instant` until it stands or `done` is raised, and relays it: `HELD`
/// with the record, then `INSTANT` with the word on a line of its own. A held instant's record names the word;
/// the record beside `streaming` answers the fill's one ask, whose number `asked` holds once it is published.
///
/// # Errors
///
/// `watched` returns the refusal of the owner's record and the failure of a line's write.
fn watched(
    (dir, base, ordinal): At<'_>,
    instant: Instant,
    (asked, done): (&AtomicU64, &AtomicBool),
    out: &mut impl Write,
) -> Result<bool, String> {
    loop {
        let last = done.load(Ordering::Acquire);
        let fits = |record: &Record| match instant.held() {
            true => record.instant == instant.word(),
            false => record.ask == Some(asked.load(Ordering::Acquire)),
        };
        if let Some(record) = Record::read(dir, base, ordinal)?.filter(fits) {
            let relayed = tagged(out, "HELD", instants::line(&record).trim_end())
                .and_then(|()| tagged(out, "INSTANT", instant.word()));
            return (relayed.map(|()| true))
                .map_err(|error| format!("standard output: {:?}", error.kind()));
        }
        if last {
            return Ok(false);
        }
        std::thread::sleep(WATCH);
    }
}

/// `refill` sends the fill of `key` at `version` and appends its ledger row behind the owner's acknowledgment.
///
/// # Errors
///
/// `refill` returns the ledger's refusal of the row, the channel's error, and an error for an answer that is no
/// acknowledgment under `session`.
fn refill(
    call: &mut dyn Call,
    book: &mut Book,
    pattern: &Pattern,
    (key, version): (u64, u64),
    session: u64,
) -> Result<(), String> {
    book.room(Op::Fill, key, version, session)?;
    let reply = call.call(asked(pattern, Op::Fill, key, version))?;
    if reply.replied != Replied::Acked {
        return Err(format!(
            "the owner answered {:?} to the refill of key {key}",
            reply.replied
        ));
    }
    sessioned(&reply, session)?;
    book.append(Op::Fill, key, version, session).map(drop)
}

/// `streamed` refills, behind the pattern's last act, each key that [`filled`] reads from the ledger, at its row's
/// version: `given.rounds` rounds with one `pause` of `given.pace_ms` behind each refill, until a call ends with
/// no reply.
fn streamed<C: Call>(
    exercise: &Exercise,
    given: &Given,
    noted: &Noted<C>,
    pause: &mut dyn FnMut(Duration),
) -> Result<(), String> {
    let under = noted.under.borrow();
    let (pattern, session) = under.as_ref().ok_or("the fill connected to no owner")?;
    let session = session.ok_or("the open record names no session")?;
    let dir = exercise.base.state.as_path();
    let (ledger, mut book) =
        Book::open(dir, &exercise.header())?.ok_or("the ledger left its name behind the fill")?;
    if !follows(pattern, &ledger) {
        return Err("the ledger's rows are not the pattern's acts and refills of them".to_owned());
    }
    let (keys, mut call) = (filled(&ledger), Relay { noted, ask: None });
    if keys.is_empty() {
        return Ok(());
    }
    for _ in 0..given.rounds {
        for row in &keys {
            refill(&mut call, &mut book, pattern, *row, session)?;
            pause(Duration::from_millis(given.pace_ms));
        }
    }
    Ok(())
}

/// `settled` asks for the owner's record, at most once in `ASK_AGAIN`, until it counts each of the `acked` acts
/// as owed. It waits by its `pause` alone: one of `ASK_AGAIN` between two asks, beside those of [`answer`].
pub(super) fn settled(at: At<'_>, acked: u64, (clock, pause): Timing<'_>) -> Result<(), String> {
    let limit_us = window(clock, at.1.limit_s)?;
    loop {
        let record = answer(at, (&mut *clock, limit_us), &mut *pause)?;
        if (record.acked, record.owed) == (acked, acked) {
            return Ok(());
        }
        if !inside(clock(), limit_us) {
            return Err(format!(
                "the owner's record counts {} of {acked} acknowledged acts as owed at the limit",
                record.owed
            ));
        }
        pause(ASK_AGAIN);
    }
}

pub(crate) fn fill_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    let read = stated_as(var, caller).and_then(|exercise| Ok((exercise, Given::read(var)?)));
    match read {
        Ok((exercise, given)) => {
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            filling(&exercise, &given, commands::remote, timing, &mut Printed)
        }
        Err(why) => usage(&why),
    }
}

/// `filling` sends the cycle's pattern through the standing fill and goes on as `given`'s instant says.
///
/// At a held instant a watcher relays the owner's record while the act in flight waits for its reply; the fill
/// sends nothing more, and its wait ends with the channel or at the limit. Beside `streaming` the fill asks for
/// the record behind the acknowledgment of half of the first fills, relays it once it stands and streams behind
/// the pattern's last act. With no instant, and beside `loss`, which arms no hold, it waits until the owner's
/// record counts every acknowledged act as owed. Behind a pattern or a stream that it sent whole, a fill with an
/// instant that it relays waits for the relay to its limit.
///
/// It exits 2 where the standing fill does, where the start history or the last start's armed record is refused,
/// where `given` is not what the last start was armed with, and where `given` holds a held instant and the last
/// start stands behind an earlier start of the cycle, which arms no hold. With an instant that it relays it exits
/// 0 where the instant was relayed and the fill sent every act or ended on a call with no reply, and 1 otherwise:
/// also where the owner's record is refused, the relay's line cannot be written or the watcher ended in a panic.
/// With none, and beside `loss`, it exits as the standing fill, and 1 where the acts are not owed at the limit.
pub(crate) fn filling<C: Call>(
    exercise: &Exercise,
    given: &Given,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
    out: &mut (impl Write + Send),
) -> i32 {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let (last, armed) = match last_armed(dir, base) {
        Ok(armed) => armed,
        Err(why) => return usage(&why),
    };
    let same = match &armed {
        None => given.instant.is_none(),
        Some(armed) => armed.holds(given),
    };
    if !same {
        let name = Reader::name(instants::INSTANT);
        return usage(&format!(
            "{name}: the last start was armed with another instant or stream, or with none"
        ));
    }
    let behind_earlier = match instants::earlier(dir, base, last) {
        Ok(earlier) => earlier.is_some(),
        Err(why) => return usage(&why),
    };
    if behind_earlier && given.instant.is_some_and(Instant::held) {
        let name = Reader::name(instants::INSTANT);
        return usage(&format!(
            "{name}: start {last} stands behind an earlier start of the cycle and arms no hold"
        ));
    }
    let noted = Noted {
        call: RefCell::new(None),
        under: RefCell::new(None),
        acked: Cell::new(0),
        cut: Cell::new(false),
    };
    let at: At<'_> = (dir, base, last);
    let (asked, finished) = (AtomicU64::new(0), AtomicBool::new(false));
    let (asking, done) = (&asked, &finished);
    let half = (exercise.keys / 2).max(1);
    let ask = (given.instant == Some(Instant::Streaming)).then_some((at, half, asking));
    let relay = given.instant.filter(|instant| instant.relayed());
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let noting = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        let armed = opened(dir, last, &any_launch)?.map(|(open, _)| open.session);
        if armed != Some(opening.session) {
            return Err(format!(
                "another start than start {last} opened behind the read of its armed record"
            ));
        }
        *noted.call.borrow_mut() = Some(connect(exercise, pattern, opening)?);
        *noted.under.borrow_mut() = Some((pattern.clone(), opening.session));
        Ok(Relay { noted: &noted, ask })
    };
    let (standing, behind, relayed) = std::thread::scope(|threads| {
        let ended = Ended(done);
        let watcher =
            relay.map(|instant| threads.spawn(move || watched(at, instant, (asking, done), out)));
        let standing = commands::filled(exercise, noting);
        let behind = match (standing, relay) {
            (0, None) => settled(at, noted.acked.get(), (&mut *clock, &mut *pause)),
            (0, Some(Instant::Streaming)) => streamed(exercise, given, &noted, pause),
            _ => Ok(()),
        };
        let awaited =
            given.instant.is_some_and(Instant::held) || asking.load(Ordering::Acquire) != 0;
        if let (0, Ok(()), Some(watcher), true) = (standing, &behind, &watcher, awaited) {
            let limit_us = window(clock, base.limit_s).unwrap_or(0);
            while !watcher.is_finished() && inside(clock(), limit_us) {
                std::thread::sleep(WATCH);
            }
        }
        drop(ended);
        let relayed = watcher.map_or(Ok(false), |watcher| {
            let joined = watcher.join();
            joined.unwrap_or_else(|_| Err("the fill's watcher ended in a panic".to_owned()))
        });
        (standing, behind, relayed)
    });
    let relayed = match relayed {
        Ok(relayed) => relayed,
        Err(why) => return failed(&why),
    };
    match (relay, standing, behind) {
        (None, 0, Err(why)) => failed(&why),
        (None, exit, _) => exit,
        (Some(_), 0, Ok(())) if relayed => 0,
        (Some(_), 0 | 1, behind) if relayed && noted.cut.get() => {
            if let Err(why) = behind {
                told(format_args!("{why}"));
            }
            0
        }
        (Some(_), 0, Err(why)) => failed(&why),
        (Some(_), 0, Ok(())) => {
            failed("the fill sent every act and the owner stated no record of the instant")
        }
        (Some(_), exit, _) => exit,
    }
}

/// The start that a cycle's last start stands behind, the interrupted one: its session, what it was armed with
/// and the records its owner left, the one of its instant and the one of its device's loss.
pub(super) struct Interrupted {
    pub(super) ordinal: u64,
    pub(super) session: Option<u64>,
    pub(super) armed: Option<Armed>,
    pub(super) record: Option<Record>,
    pub(super) loss: Option<Lost>,
}

impl Interrupted {
    /// `read` returns the start that `last` stands behind: the latest earlier start with an accepted open, where
    /// that start's own end record reads no clean stop.
    ///
    /// # Errors
    ///
    /// `read` returns the refusal of a record it reads, and an error for an owner's record or a loss record of
    /// another session than the start's open names.
    fn read(dir: &Path, base: &Base, last: u64) -> Result<Option<Self>, String> {
        let Some((ordinal, opening)) = instants::earlier(dir, base, last)? else {
            return Ok(None);
        };
        if end_status(dir, ordinal, base)? == Some(0) {
            return Ok(None);
        }
        let record = Record::read(dir, base, ordinal)?;
        let loss = Lost::read(dir, base, ordinal)?;
        let sessions = [
            ("instant", record.as_ref().map(|record| record.session)),
            ("loss", loss.as_ref().map(|loss| loss.session)),
        ];
        for (kind, session) in sessions {
            if session.is_some() && session != opening.session {
                return Err(format!(
                    "{} names another session than the open of its start",
                    record_name(kind, ordinal)
                ));
            }
        }
        Ok(Some(Self {
            ordinal,
            session: opening.session,
            armed: Armed::read(dir, base, ordinal)?,
            record,
            loss,
        }))
    }

    /// `all` returns every interrupted start of the cycle below `last`, oldest first: for `last` and for each
    /// start below it whose open was accepted behind no clean stop, the start that [`Interrupted::read`] finds
    /// behind it. It is empty where `last` itself stands behind no interruption.
    fn all(dir: &Path, base: &Base, (last, opening): (u64, &Opening)) -> Result<Vec<Self>, String> {
        let any_launch = Base {
            launch: None,
            ..base.clone()
        };
        let mut interrupted: Vec<Self> = Vec::new();
        for ordinal in 2..=last {
            let accepted = match ordinal == last {
                true => Some(opening.clone()),
                false => (opened(dir, ordinal, &any_launch)?.map(|(opening, _)| opening))
                    .filter(|opening| opening.open != Opened::Refused),
            };
            let Some(accepted) = accepted else {
                continue;
            };
            let cut = !clean(dir, ordinal, &accepted, base)?;
            if ordinal == last && !cut {
                return Ok(Vec::new());
            }
            if let Some(before) = Self::read(dir, base, ordinal)?.filter(|_| cut)
                && (interrupted.last()).is_none_or(|earlier| earlier.ordinal != before.ordinal)
            {
                interrupted.push(before);
            }
        }
        Ok(interrupted)
    }

    fn instant(&self) -> Option<Instant> {
        self.armed.as_ref().map(|armed| armed.instant)
    }

    fn ranges(&self) -> u64 {
        (self.record.as_ref()).map_or(0, |record| record.ranges.len() as u64)
    }

    /// The loss record of a start that was armed with `loss`, which stands in the place of its owner's record.
    fn lost(&self) -> Option<&Lost> {
        (self.loss.as_ref()).filter(|_| self.instant() == Some(Instant::Loss))
    }

    /// The count of the start's acknowledged acts that a recovery owes, and `None` where no record of the start
    /// states one. For a start that was armed with `loss` it is the loss record's count, of the turn of the
    /// loss. Where that record states none, the owner's answer to an ask states it only where the answer is
    /// numbered above 0 and both of its counts equal the loss record's `acked`: the answer is of the same session
    /// and of that turn or an earlier one, so every act acknowledged at the loss was owed already and the count
    /// is the one at the loss. A lower answer is a lower bound, under which a missed fill that the loss owed
    /// would pass, so it states no count. For every other start it is the count of the owner's record of an
    /// instant or an ask.
    fn owed(&self) -> Option<u64> {
        let record = self.record.as_ref();
        match self.lost() {
            None => record.map(|record| record.owed),
            Some(loss) => loss.owed.or_else(|| {
                let exact = |record: &&Record| {
                    let numbered = record.ask.is_some_and(|ask| ask > 0);
                    numbered && (record.acked, record.owed) == (loss.acked, loss.acked)
                };
                record.filter(exact).map(|record| record.owed)
            }),
        }
    }

    /// The count of acts the start's owner recorded as acknowledged, and `None` where it left no record: the
    /// loss record's for a start that was armed with `loss`, of the turn of the loss, and else the owner's
    /// record's.
    fn acked(&self) -> Option<u64> {
        let lost = self.lost().map(|loss| loss.acked);
        lost.or(self.record.as_ref().map(|record| record.acked))
    }
}

/// The record `cell-reuse.<ordinal>` of a `reuse` behind start `ordinal`: the interrupted start, the count of
/// keys read (those whose last ledger row is a fill), the count of hits with the pattern's exact bytes, the keys
/// whose hit held other bytes, the keys that missed, and the counts of the interrupted start's recorded ranges
/// and of those the owner states covered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reused {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(crate) earlier: Option<u64>,
    pub(crate) read: u64,
    pub(crate) exact: u64,
    pub(crate) other: Vec<u64>,
    pub(crate) missed: Vec<u64>,
    pub(crate) ranges: u64,
    pub(crate) covered: u64,
}

/// `tried` reads each of `keys` once in order, leaves a key that misses as it is and refills a key whose hit holds
/// the pattern's bytes at its row's version. It ends at the first hit with other bytes. With `covering` it asks
/// the owner behind each refill, each ask with a limit of its own, and ends once the owner states every range
/// covered.
fn tried(
    (call, book): (&mut dyn Call, &mut Book),
    (pattern, keys, session): (&Pattern, &[(u64, u64)], u64),
    tally: &mut Reused,
    mut covering: Option<(At<'_>, &mut dyn FnMut() -> Option<u64>)>,
) -> Result<(), String> {
    for &(key, version) in keys {
        tally.read += 1;
        let reply = call.call(asked(pattern, Op::Get, key, 0))?;
        sessioned(&reply, session)?;
        match reply.replied {
            Replied::Miss => {
                tally.missed.push(key);
                continue;
            }
            Replied::Hit {
                bytes,
                judged_error: false,
                ..
            } if pattern.intact(key, version, &bytes) => tally.exact += 1,
            Replied::Hit { .. } => {
                tally.other.push(key);
                return Ok(());
            }
            other => {
                return Err(format!(
                    "the owner answered {other:?} to the read of key {key}"
                ));
            }
        }
        refill(call, book, pattern, (key, version), session)?;
        if let Some((at, clock)) = covering.as_mut() {
            let limit_us = window(&mut **clock, at.1.limit_s)?;
            let record = answer(*at, (&mut **clock, limit_us), &mut std::thread::sleep)?;
            tally.covered = record.reuse.map_or(0, |reuse| reuse.covered);
            if tally.covered >= tally.ranges {
                return Ok(());
            }
        }
    }
    Ok(())
}

pub(crate) fn reuse_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    match stated_as(var, caller) {
        Ok(exercise) => reusing(&exercise, 0, commands::remote, &mut clock_us),
        Err(why) => usage(&why),
    }
}

/// `reusing` runs `reuse` behind the cycle's last start and publishes `cell-reuse.<ordinal>`, under its own hold
/// of the state directory, which `owner` owns: it reads the cycle's records, asks and publishes in the directory
/// that hold pins, whatever the configured path names later.
///
/// It asks the owner for the covered ranges only where the interrupted start's record names a range and that
/// start was armed with a held instant; else it tries each key once. It exits 2 for a state directory it cannot
/// hold and for a refused input or record of the cycle; 0 once every recorded range is covered, behind its one
/// pass with none to cover, and behind a hit with other bytes, which it names and its record holds for `check`
/// to fail the cycle on; and 1 for what it could not judge: a last start whose open was refused, whose owner has
/// ended or whose end record is refused; a cycle with no ledger; a range that stays uncovered behind the pass;
/// an owner that refuses, answers a refill with no acknowledgment or answers under another session than the
/// open record's; an ask that no record answers inside its limit; or a channel, a ledger or a publication of
/// the record that fails.
pub(crate) fn reusing<C: Call>(
    exercise: &Exercise,
    owner: u32,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> i32 {
    let input = [("WORKLOAD", exercise.workload.as_path())];
    let hold = outside_state(&exercise.base.state, &input)
        .and_then(|()| commands::state_held(&exercise.base.state, owner));
    let hold = match hold {
        Ok(hold) => hold,
        Err(why) => return usage(&why),
    };
    let mut pinned = exercise.clone();
    pinned.base.state = commands::pinned(&hold);
    let exercise = &pinned;
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let taken = outside_state(&base.state, &input).and_then(|()| {
        reserved(dir, "reuse", REUSE_RESERVE)?;
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload)?;
        let (last, opening) = last_open(exercise, &workload)?;
        clean(dir, last, &opening, base)?;
        if !commands::patterned(exercise, &workload)?.1 {
            return Err(
                "the cycle holds no pattern record: reuse refills what a fill wrote".to_owned(),
            );
        }
        let interrupted = Interrupted::read(dir, base, last)?;
        let ledger = Book::open(dir, &exercise.header())?;
        if let Some((ledger, _)) = &ledger
            && !follows(&pattern, ledger)
        {
            return Err(
                "the ledger's rows are not the pattern's acts and refills of them".to_owned(),
            );
        }
        Ok((pattern, last, opening, interrupted, ledger))
    });
    let (pattern, last, opening, interrupted, ledger) = match taken {
        Ok(taken) => taken,
        Err(why) => return usage(&why),
    };
    let session = match (opening.open, opening.session) {
        (Opened::Warm | Opened::Cold, Some(session)) => session,
        _ => return failed("the last start's open was refused"),
    };
    match end_status(dir, last, base) {
        Ok(None) => {}
        Ok(Some(status)) => {
            return failed(&format!(
                "the owner of start {last} has ended with status {status}"
            ));
        }
        Err(why) => return failed(&why),
    }
    let Some((ledger, mut book)) = ledger else {
        return failed("the cycle holds no ledger: reuse refills what a fill wrote");
    };
    let mut tally = Reused {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: last,
        earlier: interrupted.as_ref().map(|interrupted| interrupted.ordinal),
        read: 0,
        exact: 0,
        other: Vec::new(),
        missed: Vec::new(),
        ranges: interrupted.as_ref().map_or(0, Interrupted::ranges),
        covered: 0,
    };
    let held = (interrupted.as_ref())
        .is_some_and(|interrupted| interrupted.instant().is_some_and(Instant::held));
    let passed = connect(exercise, &pattern, &opening).and_then(|mut call| {
        let at: At<'_> = (dir, base, last);
        let covering = (held && tally.ranges > 0).then_some((at, &mut *clock));
        let keys = filled(&ledger);
        let over = (&pattern, keys.as_slice(), session);
        tried((&mut call, &mut book), over, &mut tally, covering)
    });
    let name = record_name("reuse", last);
    let published = state::publish(dir, &name, instants::line(&tally).as_bytes());
    drop(hold);
    if let Err(error) = published {
        return failed(&format!("{name}: {:?}", error.kind()));
    }
    match (passed, tally.other.first()) {
        (Err(why), _) => failed(&why),
        (Ok(()), Some(key)) => {
            told(format_args!(
                "the hit of key {key} holds other bytes than the pattern's at its last filled version"
            ));
            0
        }
        (Ok(()), None) if held && tally.covered < tally.ranges => failed(&format!(
            "{} of {} recorded ranges are covered behind one refill of each key that hit",
            tally.covered, tally.ranges
        )),
        (Ok(()), None) => 0,
    }
}

/// The keys the standing check read, those of them whose first answer was a miss, and the session of its first
/// reply.
#[derive(Default)]
struct Reads {
    read: BTreeSet<u64>,
    missed: BTreeSet<u64>,
    session: Option<u64>,
}

/// `Tap` is the `Call` the standing check reads through. It hands each request to its connection and returns
/// the reply unchanged, and notes the key of each read whose first answer is a miss.
struct Tap<'n, C> {
    call: C,
    reads: &'n RefCell<Reads>,
}

impl<C: Call> Call for Tap<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.call.call(request)?;
        let mut reads = self.reads.borrow_mut();
        reads.session.get_or_insert(reply.session);
        let first = request.op == Op::Get && reads.read.insert(request.key);
        if first && reply.replied == Replied::Miss {
            reads.missed.insert(request.key);
        }
        Ok(reply)
    }
}

/// The count of `interrupted`'s recorded ranges that `reused` states covered: 0 where the reuse record names
/// another interrupted start or another count of ranges.
fn covered(interrupted: &Interrupted, reused: Option<&Reused>) -> u64 {
    let own = |reused: &&Reused| {
        reused.ranges == interrupted.ranges() && reused.earlier == Some(interrupted.ordinal)
    };
    reused.filter(own).map_or(0, |reused| reused.covered)
}

/// The shape of a cycle's stream: the count of the pattern's acts, behind which the stream's refills follow in
/// the ledger, and the count of keys that one round of the stream refills.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stream {
    pub(super) acts: u64,
    pub(super) refilled: u64,
}

/// `unreached` names why a cycle behind `interrupted` is no result, where it is none: the start was armed with an
/// instant and its owner left no record; the instant is a held one and the record names another word or 0
/// device operations of the instant's kind; the reuse record covers fewer ranges than the record names and names
/// no hit with other bytes, at which a reuse ends; or the instant is `streaming` and the interrupted session's
/// rows behind the stream's `acts` number the stream's rounds times its `refilled` keys, so the kill
/// interrupted no refill. A start that was armed with `loss` owes no instant, no range and no stream: its cycle
/// is no result where the loss record is absent, and where neither that record nor an answer of the owner to an
/// ask that counts every act the loss record acknowledges as owed states a count of owed acts.
pub(super) fn unreached(
    interrupted: &Interrupted,
    reused: Option<&Reused>,
    Stream { acts, refilled }: Stream,
    ledger: &Ledger,
) -> Option<String> {
    let (start, instant) = (interrupted.ordinal, interrupted.instant()?);
    let word = instant.word();
    if instant == Instant::Loss {
        return match (&interrupted.loss, interrupted.owed()) {
            (None, _) => Some(format!(
                "start {start} was armed with {word} and its owner left no loss record"
            )),
            (Some(_), None) => Some(format!(
                "no record of start {start} states a count of owed acts: the turn of the loss \
                 read no journal, and no answer of the owner to an ask counts every acknowledged \
                 act as owed"
            )),
            (Some(_), Some(_)) => None,
        };
    }
    let Some(record) = &interrupted.record else {
        return Some(format!(
            "start {start} was armed with {word} and its owner left no record"
        ));
    };
    if instant.held() && record.instant != word {
        return Some(format!(
            "the owner of start {start} held at no instant: its record reads {}",
            record.instant
        ));
    }
    if !instant.held() && (record.instant != instants::ASKED || record.ask.is_none()) {
        return Some(format!(
            "the record of start {start} answers no ask of its fill: it reads {}",
            record.instant
        ));
    }
    if record.outstanding.of_kind(instant) == Some(0) {
        return Some(format!(
            "the record of start {start} names 0 device operations outstanding at {word}"
        ));
    }
    let ranges = interrupted.ranges();
    let covered = covered(interrupted, reused);
    let other = reused.is_some_and(|reused| !reused.other.is_empty());
    if instant.held() && covered < ranges && !other {
        return Some(format!(
            "the reuse covers {covered} of the {ranges} ranges that start {start} recorded"
        ));
    }
    let session = |line: &&Line| Some(line.session) == interrupted.session;
    let rows = ledger.lines.iter().filter(session).count() as u64;
    let rounds = (interrupted.armed.as_ref()).and_then(|armed| armed.rounds);
    let refills = rounds.unwrap_or(0).saturating_mul(refilled);
    let sent = instant == Instant::Streaming && rows >= acts.saturating_add(refills);
    sent.then(|| {
        format!("the ledger holds the stream's last act: the kill of start {start} cut no refill")
    })
}

/// `misses` judges the filled keys among `missed`, the keys whose last ledger row is a fill: it returns the count
/// of those whose miss fails the cycle and the count of those whose miss passes.
///
/// `sessions` names each interrupted session of the cycle with its `owed`. A row of such a session binds a
/// recovery where it is a fill among that session's first `owed` rows, or an invalidation at any place: the
/// journal's persisted prefix bounds what a recovery owes of a fill, and the store holds an acknowledged
/// invalidation. A miss fails where the key's last binding row is a fill, in whichever interrupted session it
/// lies. It passes where that row is an invalidation and where the key has no binding row.
///
/// `flight` names an invalidation that the pattern's fill had sent and the owner had not acknowledged when the
/// fill was cut: the count of the pattern's rows in the ledger, and the key. The owner may have applied it, so it
/// binds as an invalidation behind those rows.
pub(super) fn misses(
    ledger: &Ledger,
    sessions: &[(u64, u64)],
    missed: &BTreeSet<u64>,
    flight: Option<(usize, u64)>,
) -> (u64, u64) {
    let mut seen: BTreeMap<u64, u64> = BTreeMap::new();
    let mut binding: Vec<(Op, u64)> = Vec::new();
    for (index, line) in ledger.lines.iter().enumerate() {
        if let Some((_, key)) = flight.filter(|(rows, _)| *rows == index) {
            binding.push((Op::Invalidate, key));
        }
        let Some((_, owed)) = sessions
            .iter()
            .find(|(session, _)| *session == line.session)
        else {
            continue;
        };
        let at = seen.entry(line.session).or_insert(0);
        if line.op == Op::Invalidate || *at < *owed {
            binding.push((line.op, line.key));
        }
        *at += 1;
    }
    if let Some((_, key)) = flight.filter(|(rows, _)| *rows >= ledger.lines.len()) {
        binding.push((Op::Invalidate, key));
    }
    let (mut failing, mut passing) = (0, 0);
    for (key, _) in filled(ledger) {
        if !missed.contains(&key) {
            continue;
        }
        match binding.iter().rev().find(|(_, bound)| *bound == key) {
            Some((Op::Fill, _)) => failing += 1,
            _ => passing += 1,
        }
    }
    (failing, passing)
}

/// The verdict of a judged cycle: the `RESULT` object with the `CLOCK` text to print, or the reason the cycle is
/// no result, which its report holds already.
type Verdict = Result<(Value, String), String>;

/// `witnessed` holds the cycle's loss records to its armed records and its end records, whatever ended each
/// start's tenure: every start below `last` that was armed with `loss` left a loss record, every loss record
/// stands beside its start's armed record of `loss`, and no loss record stands beside a clean end record of its
/// start, since a tenure that a loss ended does not stop cleanly. The judged start `last` owes no loss record: it
/// is the restart, whose owner serves.
///
/// # Errors
///
/// `witnessed` names the start that was armed with `loss` and left no loss record, the loss record whose start
/// was armed with another word or with none, and the loss record whose start's end record reads a clean stop. It
/// returns the failure of the directory's scan and the refusal of a record it reads.
fn witnessed(dir: &Path, base: &Base, last: u64) -> Result<(), String> {
    let listed = |kind: &str| {
        ordinals(dir, kind).map_err(|error| format!("the {kind} records: {:?}", error.kind()))
    };
    let armed = |ordinal: u64| {
        let armed = Armed::read(dir, base, ordinal)?;
        Ok::<_, String>(armed.is_some_and(|armed| armed.instant == Instant::Loss))
    };
    for ordinal in listed("armed")? {
        if ordinal < last && armed(ordinal)? && Lost::read(dir, base, ordinal)?.is_none() {
            return Err(format!(
                "start {ordinal} was armed with loss and its owner left no loss record"
            ));
        }
    }
    for ordinal in listed("loss")? {
        let name = record_name("loss", ordinal);
        if !armed(ordinal)? {
            return Err(format!("{name} stands beside no armed record of loss"));
        }
        if end_status(dir, ordinal, base)? == Some(0) {
            return Err(format!(
                "{name} stands beside a clean end record of its start, which no loss leaves"
            ));
        }
    }
    Ok(())
}

/// `read_start` names the start the standing check judged: the latest start from `start` on, the start that
/// stood last ahead of that check, whose open record names `session`, the session of the check's first reply. A
/// check that read no reply judged `start` where no start has begun since.
///
/// # Errors
///
/// `read_start` returns the refusal of the start history or of an open record, and an error where the start
/// that check judged is unknown: no start's open names `session`, or the check read no reply and a later start
/// has begun.
fn read_start(exercise: &Exercise, start: u64, session: Option<u64>) -> Result<u64, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    let Some(session) = session else {
        return match last == start {
            true => Ok(start),
            false => Err(format!(
                "start {last} began while the standing check ran, and that check read no reply that names \
                 its start"
            )),
        };
    };
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    for ordinal in (start..=last).rev() {
        let open = opened(dir, ordinal, &any_launch)?;
        if open.is_some_and(|(opening, _)| opening.session == Some(session)) {
            return Ok(ordinal);
        }
    }
    Err(format!(
        "no start from start {start} on opened under session {session}, which the standing check read under"
    ))
}

/// `judged` judges the cycle behind the standing check's verdict, which `printed` holds as that check printed
/// it, for `read`, the start that check judged, with `missed`, the keys whose first read by that check missed.
///
/// It first holds the cycle's loss records to its armed records and its end records, as [`witnessed`] does, also
/// for a start whose tenure ended in a clean stop. It returns `None` where [`Interrupted::all`] names no
/// interrupted start of the cycle (no earlier accepted open, or a history that reads clean up to the last start)
/// and the last start was given no instant. Else it reads the records of every interrupted start of the cycle,
/// the reuse record, the ledger and the standing check's report, rewrites the report `cell-check.<ordinal>` as
/// [`ruled`] returns it, and returns the `RESULT` object and the `CLOCK` text to print. It judges behind the
/// cycle's latest interruption. A last start that was given `loss` is held to stand behind that start itself;
/// one that was given another instant, or none, is not, so behind a start that stopped cleanly it can be judged
/// by an older interruption of the cycle.
///
/// # Errors
///
/// `judged` returns the reason a cycle is no result: [`ruled`]'s reason, behind the rewritten report;
/// [`witnessed`]'s; that the last start was given an instant and the cycle holds no interrupted start; that it
/// was given `loss` and the start it stands behind was not armed with it or stopped cleanly; that the cycle's
/// last start is another than `read`; or the refusal of a record, the ledger or the report's publication.
fn judged(
    exercise: &Exercise,
    read: u64,
    reads: &Reads,
    printed: &str,
) -> Result<Option<Verdict>, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let missed = &reads.missed;
    let workload = exercise.snapshot()?;
    let (pattern, _) = exercise.shaped(&workload)?;
    let (last, opening) = last_open(exercise, &workload)?;
    let another = read != last || (reads.session.is_some() && reads.session != opening.session);
    if another {
        return Err(format!(
            "start {last} is another start than start {read}, which the standing check read"
        ));
    }
    witnessed(dir, base, last)?;
    let interrupted = Interrupted::all(dir, base, (last, &opening))?;
    let given = Armed::read(dir, base, last)?.map(|armed| armed.instant);
    if interrupted.is_empty() {
        return match given {
            None => Ok(None),
            Some(instant) => Err(format!(
                "start {last} was given {} and stands behind no interrupted start",
                instant.word()
            )),
        };
    }
    if given == Some(Instant::Loss) {
        // The start the judged start itself stands behind, which an older interruption of the cycle is not.
        let refused = match Interrupted::read(dir, base, last)? {
            Some(behind) if behind.instant() == Some(Instant::Loss) => None,
            Some(behind) => Some(format!(
                "start {}, which it stands behind, was not armed with it",
                behind.ordinal
            )),
            None => Some("stands behind a start whose tenure ended in a clean stop".to_owned()),
        };
        if let Some(refused) = refused {
            return Err(format!("start {last} was given loss and {refused}"));
        }
    }
    let line_of = |tag: &str| {
        let line = |line: &str| line.strip_prefix(tag)?.strip_prefix(' ').map(str::to_owned);
        printed.lines().find_map(line)
    };
    let lines = line_of("RESULT").zip(line_of("CLOCK"));
    let (result, clock) = lines.ok_or("the standing check printed no RESULT and CLOCK")?;
    let name = record_name("check", last);
    let parsed = |text: &str| {
        serde_json::from_str::<Value>(text.trim_end()).map_err(|error| format!("{name}: {error}"))
    };
    let report = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let report = parsed(&report.ok_or_else(|| format!("{name} is absent"))?)?;
    if !report.is_object() {
        return Err(format!("{name} is no object"));
    }
    let reused: Option<Reused> = recorded(dir, "reuse", last, base)?;
    let ledger = Book::open(dir, &exercise.header())?.map(|(ledger, _)| ledger);
    let ledger = ledger.ok_or("the cycle holds no ledger")?;
    let stream = Stream {
        acts: pattern.steps().count() as u64,
        refilled: instants::refilled(&pattern),
    };
    let flight = unwritten(&pattern, &ledger)
        .filter(|act| act.op == Op::Invalidate)
        .and_then(|act| Some((pattern.steps().position(|step| step == act)?, act.key)));
    let standing = (parsed(&result)?, report);
    let read = (&ledger, stream, flight);
    let (report, verdict) = ruled(&interrupted, reused.as_ref(), read, missed, standing);
    state::publish(dir, &name, format!("{report}\n").as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    Ok(Some(verdict.map(|result| (result, clock))))
}

/// `ruled` applies the crash's rules to the standing check's `result` and `report` and returns the report with
/// the crash's members beside the verdict: the `RESULT` object, or the reason the cycle is no result. Among the
/// members stand the latest interrupted start's count of owed acts, null where no record states it, that
/// start's loss record, null where it left none, and the word of the judged start's open, as the standing
/// check's `result` names it.
///
/// `interrupted` holds every interrupted start of the cycle, oldest first, and is not empty; its last start is
/// the cycle's latest interruption, whose instant and reuse [`unreached`] judges. For a judged start that was
/// given `loss`, [`judged`] has held that start to be the one the judged start stands behind itself; for a
/// judged start that was given another instant or none it can be an older interruption, where the start the
/// judged one stands behind stopped cleanly. The cycle is no result
/// where `unreached` names a reason; where an interrupted session, whichever of the cycle's, holds ledger rows
/// and no record states what it owes ([`Interrupted::owed`]): its owner left no record, or, for a start that was
/// armed with `loss`, its loss record states no count and no answer of its owner to an ask states it; where an
/// interrupted session's rows number fewer than its record's acknowledged acts less one, since a kill can cost
/// the ledger the row of the last acknowledgment and no other, so the rows of a shorter ledger cannot be placed;
/// where the rows of a session that was armed with `loss` number fewer than its loss record's count of owed
/// acts, since a loss costs the ledger no row: the fill ended ahead of it, so the rows cover what the loss owed;
/// and where the count of filled keys among `missed`
/// is another than the report's `missed_fills`: the two are one count taken twice, so a difference is a fault of
/// the harness's own account. The result reads `check:1` where the reuse record names a hit with other bytes,
/// whatever the standing verdict reads; where the standing verdict holds and [`misses`] counts a miss that
/// fails, it reads `check:missed-fill`. `flight` is the invalidation in flight that [`misses`] takes. Each
/// session's count of owed acts is [`Interrupted::owed`], and its count of acknowledged acts for the two rules
/// on its rows is [`Interrupted::acked`]: for a start that was armed with `loss` both read the loss record, which
/// so stands in the place of the owner's record.
pub(super) fn ruled(
    interrupted: &[Interrupted],
    reused: Option<&Reused>,
    (ledger, stream, flight): (&Ledger, Stream, Option<(usize, u64)>),
    missed: &BTreeSet<u64>,
    (mut result, mut report): (Value, Value),
) -> (Value, Result<Value, String>) {
    let latest = interrupted.last().expect("an interrupted start");
    let owed = |start: &Interrupted| start.owed().unwrap_or(0);
    let sessions: Vec<(u64, u64)> = (interrupted.iter())
        .filter_map(|start| Some((start.session?, owed(start))))
        .collect();
    let (failing, passing) = misses(ledger, &sessions, missed, flight);
    let (noted, counted) = (failing + passing, report["missed_fills"].as_u64());
    let unrecorded = interrupted.iter().find(|start| {
        let acted = |line: &Line| Some(line.session) == start.session;
        start.owed().is_none() && ledger.lines.iter().any(acted)
    });
    let unrecorded = unrecorded.map(|start| {
        let ordinal = start.ordinal;
        match start.lost() {
            Some(_) => format!(
                "the session of start {ordinal} holds ledger rows, its loss record states no count of \
                 owed acts and no answer of its owner to an ask states it"
            ),
            None => format!(
                "the owner of start {ordinal} acknowledged acts and left no record of what it owes"
            ),
        }
    });
    let differ = (counted != Some(noted)).then(|| {
        format!("the standing check counts {counted:?} missed fills and its reads show {noted}")
    });
    let short = interrupted.iter().find_map(|start| {
        let acked = start.acked()?;
        let acted = |line: &&Line| Some(line.session) == start.session;
        let rows = ledger.lines.iter().filter(acted).count() as u64;
        let ordinal = start.ordinal;
        // A loss costs the ledger no row: the fill ended ahead of it, so the rows cover what the loss owed.
        let owed = start.lost().and_then(|_| start.owed()).unwrap_or(0);
        if rows < owed {
            return Some(format!(
                "the ledger holds {rows} rows of the session of start {ordinal}, whose loss counts \
                 {owed} owed acts"
            ));
        }
        (rows + 1 < acked).then(|| {
            format!(
                "the ledger holds {rows} rows of the session of start {ordinal}, whose record counts \
                 {acked} acknowledged acts"
            )
        })
    });
    let cut = unreached(latest, reused, stream, ledger)
        .or(unrecorded)
        .or(short)
        .or(differ);
    let other = reused.is_some_and(|reused| !reused.other.is_empty());
    let holds = result["ok"].as_bool() == Some(true);
    let rule = match (other, holds && failing > 0) {
        (true, _) => Some("check:1"),
        (false, true) => Some("check:missed-fill"),
        (false, false) => None,
    };
    if let Some(rule) = rule {
        (result["ok"], result["reason_code"]) = (false.into(), rule.into());
    }
    report["result"] = match &cut {
        None => result.clone(),
        Some(_) => Value::Null,
    };
    let members = json!({
        "interrupted": latest.ordinal,
        "interruptions": interrupted.len(),
        "instant": latest.instant().map(Instant::word),
        "owed": latest.owed(),
        "missed_noted": noted,
        "missed_failing": failing,
        "missed_passing": passing,
        "ranges": latest.ranges(),
        "covered": covered(latest, reused),
        "loss": &latest.loss,
        "open": &result["open"],
        "no_result": &cut,
    });
    for (member, value) in members.as_object().into_iter().flatten() {
        report[member.as_str()] = value.clone();
    }
    (report, cut.map_or(Ok(result), Err))
}

/// `void` rewrites the standing check's report of start `start` for a cycle that [`judged`] refused ahead of
/// [`ruled`]: its `result` reads null and its `no_result` names `why`. A report that is absent, unread, unparsed
/// or no JSON object is told and stays as it stands. A publication that fails is told, and the report then holds
/// the old text or the new one, as `state::publish` states.
pub(super) fn void(dir: &Path, start: u64, why: &str) {
    let unread = |error: std::io::Error| format!("{:?}", error.kind());
    let voided: Result<(), String> = Ok(start).and_then(|last| {
        let name = record_name("check", last);
        let text = state::read(dir, &name).map_err(unread)?;
        let text = text.ok_or_else(|| format!("{name} is absent"))?;
        let mut report: Value =
            serde_json::from_str(text.trim_end()).map_err(|error| error.to_string())?;
        if !report.is_object() {
            return Err(format!("{name} is no object"));
        }
        (report["result"], report["no_result"]) = (Value::Null, why.into());
        state::publish(dir, &name, format!("{report}\n").as_bytes()).map_err(unread)
    });
    if let Err(unwritten) = voided {
        told(format_args!("the check report: {unwritten}"));
    }
}

pub(crate) fn check_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    match stated_as(var, (0, (own_euid(), &host))) {
        Ok(exercise) => {
            let seen = Seen {
                boot: host.instance_and_boot().map(|(_, boot)| boot),
                host_time: in_host_time(Path::new("/proc")).unwrap_or(false),
            };
            let seams = (commands::answering, commands::remote);
            checking(exercise, 0, &seen, seams, &mut clock_us, &mut Printed)
        }
        Err(why) => usage(&why),
    }
}

/// `checking` runs the standing check under its own hold of the state directory, with its connection inside a
/// [`Tap`] and its lines held back, and then judges the cycle as [`judged`] does, in the directory that hold pins
/// and for the start that [`read_start`] names: the one the standing check judged. Where [`judged`] refuses the
/// cycle ahead of its rules, `checking` voids the report of that start and of no other; where the start that the
/// standing check judged is unknown, it voids none. It exits as the standing check where that exits above 0,
/// and passes that check's lines through. It exits 1 and prints no `RESULT` for a cycle that is no result, and
/// else exits 0 behind `RESULT` and `CLOCK`.
pub(crate) fn checking<C: Call>(
    mut exercise: Exercise,
    owner: u32,
    seen: &Seen,
    (listening, connect): (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
) -> i32 {
    let held = {
        let mut inputs = vec![("WORKLOAD", exercise.workload.as_path())];
        if let Some((open, ledger)) = &exercise.peer {
            inputs.push(("PEER_OPEN", open.as_path()));
            inputs.push(("PEER_LEDGER", ledger.as_path()));
        }
        outside_state(&exercise.base.state, &inputs)
            .and_then(|()| commands::state_held(&exercise.base.state, owner))
    };
    let held = match held {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    exercise.base.state = commands::pinned(&held);
    let start = match last_start(&exercise.base.state) {
        Ok(start) => start,
        Err(error) => return failed(&format!("the start history: {:?}", error.kind())),
    };
    let reads = RefCell::new(Reads::default());
    let tapped = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        connect(exercise, pattern, opening).map(|call| Tap {
            call,
            reads: &reads,
        })
    };
    let mut printed = Vec::new();
    let seams = (listening, tapped);
    let standing = commands::checked(&exercise, seen, seams, clock, &mut printed);
    let printed = String::from_utf8_lossy(&printed);
    let verdict = match standing {
        0 => {
            let reads = reads.borrow();
            match read_start(&exercise, start, reads.session) {
                Ok(read) => {
                    judged(&exercise, read, &reads, &printed).map_err(|why| (Some(read), why))
                }
                Err(why) => Err((None, why)),
            }
        }
        _ => Ok(None),
    };
    let lines = match verdict {
        Ok(None) => out.write_all(printed.as_bytes()).and_then(|()| out.flush()),
        Ok(Some(Ok((result, clock)))) => {
            tagged(out, "RESULT", &result.to_string()).and_then(|()| tagged(out, "CLOCK", &clock))
        }
        Ok(Some(Err(why))) => return failed(&why),
        Err((read, why)) => {
            if let Some(read) = read {
                void(exercise.base.state.as_path(), read, &why);
            }
            return failed(&why);
        }
    };
    drop(held);
    match lines {
        Ok(()) => standing,
        Err(error) => failed(&format!("standard output: {:?}", error.kind())),
    }
}

/// `Signals` are the cycle's units with the act of `kill`: SIGKILL to every process of a unit.
pub(crate) trait Signals: Units {
    fn kill(&mut self, unit: &str, limit_us: u64) -> Result<(), String>;
}

/// The words of `systemctl` that send SIGKILL to every process of `unit`.
pub(super) fn kill_words(unit: &str) -> Vec<String> {
    let words = ["kill", "--signal=SIGKILL", "--"].map(str::to_owned);
    (words.into_iter())
        .chain([format!("{unit}.service")])
        .collect()
}

impl Signals for Systemd {
    fn kill(&mut self, unit: &str, limit_us: u64) -> Result<(), String> {
        let ran = self.ran("systemctl", &kill_words(unit), (false, limit_us));
        match ran.map_err(|error| format!("systemctl kill {unit}: {error}"))? {
            (status, _) if status.success() => Ok(()),
            (status, _) => Err(format!("systemctl kill {unit}: {status}")),
        }
    }
}

/// What the units of a `kill` noted: the units that took the signal, the count of live units in the last
/// listing, and a `KILL` line that could not be written.
#[derive(Default)]
struct Killed {
    units: Vec<String>,
    live: Option<usize>,
    unsaid: Vec<String>,
}

/// `Killing` stands for the cycle's units inside the standing stop. Where the stop ends a unit, `Killing` kills
/// it and prints the `KILL` line that names the unit and the signal; the stop then waits for the unit's end as
/// it does behind its own stop.
struct Killing<'k, 'w, S> {
    units: S,
    killed: &'k RefCell<Killed>,
    out: &'k RefCell<&'w mut (dyn Write + 'w)>,
}

impl<S: Signals> Units for Killing<'_, '_, S> {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        let live = self.units.active(prefix, limit_us);
        self.killed.borrow_mut().live = live.as_ref().ok().map(Vec::len);
        live
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        self.units.kill(unit, limit_us)?;
        let mut killed = self.killed.borrow_mut();
        killed.units.push(unit.to_owned());
        let line = json!({"unit": unit, "signal": "SIGKILL"}).to_string();
        if let Err(error) = tagged(&mut *self.out.borrow_mut(), "KILL", &line) {
            killed
                .unsaid
                .push(format!("standard output: {:?}", error.kind()));
        }
        Ok(Stopped::Ended)
    }
}

/// The base and the binder of a command that ends a cycle's tenure as the standing stop runs: behind the guard of
/// the exercise's commands (`commands::ruled`), which admits fewer spellings of the state path than the standing
/// stop's guard of a recovery, with the base of a stop, which admits a state path where the cell's device
/// directory could not be read, and the binder of a stop.
fn stopping(var: Var<'_>, host: &Host) -> Result<(Base, Box<dyn commands::Owner>), String> {
    let base = Reader(var).stop_base()?;
    commands::ruled(&base, 0, (own_euid(), host))?;
    let binder = commands::ebs_stop(var, Binder::new(Host::system(), base.state.clone()))?;
    Ok((base, binder))
}

/// The words of the custody mark that stands in the cycle's state directory: the words of each refusal of
/// `marked`, as for a stop mark of this boot and for a mark or a boot id that is malformed, or an unreadable boot
/// id on a host that takes custody early. `None` where no mark stands and where the mark is another boot's.
fn standing_mark(base: &Base, (boot, no_iommu): (Option<&str>, bool)) -> Option<String> {
    match marked(&base.state, boot.unwrap_or("")) {
        Err(mark) => Some(mark),
        Ok(()) if boot.is_none() && no_iommu => Some("the host's boot id is unreadable".to_owned()),
        Ok(()) => None,
    }
}

/// `kill_command` runs `kill` behind the guard of the exercise's other commands, which admits fewer spellings of
/// the state path than the standing stop's guard of a recovery, over the binder of a stop; the lock, the wait and
/// the release of the device are the standing stop's.
pub(crate) fn kill_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let (base, binder) = match stopping(var, &host) {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let boot = host.instance_and_boot().map(|(_, boot)| boot);
    let custody = (boot.as_deref(), no_iommu_allowed());
    let release =
        |serial: &str, limit| commands::released(&*binder, serial, None, (&mut clock_us, limit));
    let units = Systemd::new(base.limit_s);
    kill_run(&base, units, &mut clock_us, release, custody, &mut Printed)
}

/// `kill_run` is the standing stop's run over units that kill, so the stop's lifecycle lock, its wait for each
/// unit's end, its release with the `RELEASE` line and its order are the standing ones. The standing stop exits
/// 1 behind a start that left no clean end record, as every killed start does, so `kill_run` reads its own exit:
/// 2 where the stop exits 2; 0 where a unit took the signal, the last listing shows no live unit, `release`
/// answered that the device is released and no custody mark stands; and 1 otherwise, with each reason told.
///
/// Where no IOMMU is allowed and the boot's id is read, an early tenure stands under the stop mark of its boot,
/// which a kill leaves, and the standing release then leaves the device bound. That mark and that device are no
/// cut: `kill_run` prints `CUSTODY` with both facts and exits 0 behind a signalled unit that ended. It clears no
/// mark, so the next bind waits for the host's next boot. A mark of another kind stays a cut.
pub(crate) fn kill_run<S: Signals>(
    base: &Base,
    units: S,
    clock: &mut dyn FnMut() -> Option<u64>,
    release: impl FnOnce(&str, u64) -> bool,
    (boot, no_iommu): (Option<&str>, bool),
    out: &mut dyn Write,
) -> i32 {
    let (killed, out) = (RefCell::new(Killed::default()), RefCell::new(out));
    let freed = Cell::new(false);
    let noting = |serial: &str, limit: u64| {
        freed.set(release(serial, limit));
        freed.get()
    };
    let mut killing = Killing {
        units,
        killed: &killed,
        out: &out,
    };
    if commands::stop_run(base, &mut killing, clock, noting, (boot, no_iommu)) == 2 {
        return 2;
    }
    let (killed, mut out) = (killed.into_inner(), out.into_inner());
    let mark = standing_mark(base, (boot, no_iommu));
    let own = boot.filter(|_| no_iommu).is_some_and(|boot| {
        let standing = state::read_bounded(&base.state, STOP_MARK, boot.len() + 1);
        standing.is_ok_and(|standing| standing.as_deref() == Some(boot.as_bytes()))
    });
    let untold = own.then(|| {
        let line = json!({
            "stop_mark": "this boot",
            "released": freed.get(),
            "next_bind": "the host's next boot",
        });
        tagged(&mut out, "CUSTODY", &line.to_string()).err()
    });
    let custody = match own {
        true => [
            (untold.flatten()).map(|error| format!("standard output: {:?}", error.kind())),
            None,
        ],
        false => [
            (!freed.get()).then(|| "the device was not released".to_owned()),
            mark.map(|mark| format!("a custody mark stands: {mark}")),
        ],
    };
    let cuts = [
        (killed.units.is_empty()).then(|| "kill found no unit of the cycle to signal".to_owned()),
        (killed.live != Some(0)).then(|| "a unit stayed live behind the signal".to_owned()),
    ];
    let unsaid = killed.unsaid.iter().cloned().map(Some);
    let cuts: Vec<String> = (cuts.into_iter().chain(custody).chain(unsaid))
        .flatten()
        .collect();
    for why in &cuts {
        told(format_args!("{why}"));
    }
    i32::from(!cuts.is_empty())
}

/// `Waiting` stands for the cycle's units inside the standing stop. It lists them as they are and stops none: an
/// owner whose device is lost ends by itself, so the stop's wait for a unit that it asked to end is the wait for
/// that end, and `stop` answers that it ended no unit.
struct Waiting<U>(U);

impl<U: Units> Units for Waiting<U> {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        self.0.active(prefix, limit_us)
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<Stopped, String> {
        Ok(Stopped::Absent)
    }
}

/// `awaited` reads for the loss record of the start `at` names until it stands or `limit_s` seconds have passed
/// on `clock`. It reads the clock behind each read of the record, so a record that a read first finds at or past
/// the limit is no record of this watch, and each sleep it asks for is no longer than the time the limit leaves.
/// A clock that reads nothing behind a read of the record ends the watch with `None`, as the limit does, also
/// where that read found the record.
///
/// # Errors
///
/// `awaited` returns the refusal of the record and, at the watch's start alone, of the clock.
fn awaited(
    (dir, base, ordinal): At<'_>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_s: u64,
) -> Result<Option<Lost>, String> {
    let limit_us = window(clock, limit_s)?;
    loop {
        let record = Lost::read(dir, base, ordinal)?;
        let Some(now) = clock().filter(|now| *now < limit_us) else {
            return Ok(None);
        };
        if record.is_some() {
            return Ok(record);
        }
        std::thread::sleep(WATCH.min(Duration::from_micros(limit_us - now)));
    }
}

/// `loss_command` runs `loss` as `kill` runs: behind the cell's guard of the caller and the state path, over the
/// binder of a stop, with the standing release of the device. Its watch for the record lasts the seconds of
/// `KESTRIKE_CELL_LOSS_LIMIT_S`, which [`instants::loss_limit_s`] reads.
pub(crate) fn loss_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let read = stopping(var, &host)
        .and_then(|(base, binder)| Ok((base, binder, instants::loss_limit_s(var)?)));
    let (base, binder, limit_s) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let boot = host.instance_and_boot().map(|(_, boot)| boot);
    let custody = (boot.as_deref(), no_iommu_allowed());
    let release =
        |serial: &str, limit| commands::released(&*binder, serial, None, (&mut clock_us, limit));
    let units = Systemd::new(base.limit_s);
    let clock = &mut clock_us;
    loss_run(&base, units, clock, limit_s, release, custody, &mut Printed)
}

/// `loss_run` watches for the loss record of the cycle's last start for `limit_s` seconds, prints it under `LOSS`
/// and then runs the standing stop's phases over units that it leaves to end by themselves: the stop's lifecycle
/// lock (`commands::alone`), its wait for each unit's end and its release with the `RELEASE` line
/// (`commands::stopped`), in the standing order. Behind that wait and ahead of the release it prints `MARK` with
/// what [`standing_mark`] reads: the words of a refusal of `marked`, or of an unreadable boot id on a host that
/// takes custody early, and null where no mark stands and where the mark is another boot's. It reads the mark
/// and writes none, and the release prints its line as it ends.
///
/// It takes the wait's result apart from the release's answer. The standing stop's own exit reads 1 behind a
/// refused release, a standing mark and a start with no clean end record, which a loss leaves, so `loss_run`
/// reads no exit of it: the wait succeeded where the stop's last listing showed no live unit inside its limit and
/// the start history reads as the standing stop admits it, and it failed otherwise, with the wait's own words.
///
/// It exits 2, ahead of its watch, where the scan of the start history's names fails or finds no start, where
/// the last start was not armed with `loss`, where that start's armed record is refused and where its start
/// record is refused as the standing stop reads it (`started` of the cell). It exits 1 with no
/// line where no loss record stands inside the limit, where the record is refused, and where the stored open of
/// the record's start is refused, is absent, was not accepted or names another session than the record, so that
/// `loss` relays no record that `check` refuses for its open. It exits 0 where its own two lines, `LOSS` and
/// `MARK`, are printed, the wait succeeded, the stop reached its release, which prints `RELEASE`, and the start
/// whose record is printed is still the cycle's last under the stop's lock, read ahead of the wait. It exits 1
/// otherwise, with each reason told: a later start, which gets no wait, no `MARK` and no release; a wait that
/// failed, also on a start history that the standing stop refuses under its lock, a record above the last start
/// among them, which it reads behind the release and so behind all three lines; a stop that ended ahead of its
/// release; or one of its own two lines unprinted. A mark
/// that stands and what the release answers leave exit 0 as it is: behind a device that is gone the driver's
/// stop is unproven, so the owner parts with its mark standing and the release is refused.
///
/// It reads the cycle's device identity under the stop's lock, behind its read of the last start. Where that
/// identity is refused, `loss_run` names no device: behind its `LOSS` line it runs the stop's wait, prints no
/// `MARK` and calls no release, and exits as the standing stop's run does where it cannot name the device: 2, or
/// 1 where the wait failed or a custody mark stands (`commands::custody_exit`).
pub(crate) fn loss_run<U: Units>(
    base: &Base,
    units: U,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_s: u64,
    release: impl FnOnce(&str, u64) -> bool,
    custody: (Option<&str>, bool),
    out: &mut dyn Write,
) -> i32 {
    let dir = base.state.as_path();
    let last = match last_armed(dir, base) {
        Ok((last, Some(armed))) if last > 0 && armed.instant == Instant::Loss => last,
        Ok(_) => {
            let name = Reader::name(instants::INSTANT);
            return usage(&format!("{name}: the last start was not armed with loss"));
        }
        Err(why) => return usage(&why),
    };
    // The record of the start whose loss this command relays, as the standing stop reads it under its lock.
    if let Err(why) = started(dir, last, base) {
        return usage(&format!("the record of start {last}: {why}"));
    }
    let record = match awaited((dir, base, last), &mut *clock, limit_s) {
        Ok(Some(record)) => record,
        Ok(None) => {
            return failed(&format!(
                "the owner of start {last} recorded no loss inside {limit_s} s"
            ));
        }
        Err(why) => return failed(&why),
    };
    // The record is relayed only for a start whose stored open was accepted under the record's own session, the
    // open that `check` holds the same record to.
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let accepted = match opened(dir, last, &any_launch) {
        Ok(open) => (open.map(|(open, _)| open)).filter(|open| open.open != Opened::Refused),
        Err(why) => return failed(&why),
    };
    match accepted {
        Some(open) if open.session == Some(record.session) => {}
        Some(_) => {
            let name = record_name("loss", last);
            return failed(&format!(
                "{name} names another session than the open of its start"
            ));
        }
        None => {
            return failed(&format!(
                "start {last} left a loss record and no accepted open"
            ));
        }
    }
    let out = RefCell::new(out);
    let printed = |tag: &str, text: &str| match tagged(&mut *out.borrow_mut(), tag, text) {
        Ok(()) => true,
        Err(error) => {
            told(format_args!("standard output: {:?}", error.kind()));
            false
        }
    };
    let lined = printed("LOSS", instants::line(&record).trim_end());
    // `marking` holds whether the `MARK` line was printed, once the standing stop has reached its release.
    let marking = Cell::new(None);
    let releasing = |serial: &str, limit: u64| {
        let line = json!({"mark": standing_mark(base, custody)}).to_string();
        marking.set(Some(printed("MARK", &line)));
        release(serial, limit)
    };
    let mut waiting = Waiting(units);
    // The refusal of the cycle's device identity, where the read under the stop's lock refuses it.
    let unidentified = RefCell::new(None);
    let waited = {
        let _said = Deferred::begin();
        commands::alone(base, &mut waiting, clock).and_then(|(_cycle, before)| {
            // Under the lifecycle lock and ahead of the wait: a later start gets no wait, no mark and no
            // release of this command.
            match last_start(dir) {
                Ok(later) if later == last => {}
                Ok(later) => {
                    return Err(format!(
                        "start {later} stands behind start {last}, whose loss record is printed"
                    ));
                }
                Err(error) => return Err(format!("the start history: {:?}", error.kind())),
            }
            match identity_serial(dir, base) {
                Ok(serial) => {
                    let release = |limit: u64| releasing(&serial, limit);
                    commands::stopped(base, &mut waiting, (&mut *clock, before), release).map(drop)
                }
                Err(reason) => {
                    // No device to name: the stop's wait runs, with no mark printed and no release called.
                    *unidentified.borrow_mut() = Some(reason);
                    let unreleased = |_: u64| false;
                    commands::stopped(base, &mut waiting, (&mut *clock, before), unreleased)
                        .map(drop)
                }
            }
        })
    };
    if let Some(reason) = unidentified.into_inner() {
        let exit = match waited {
            Ok(()) => usage(&reason),
            Err(why) => failed(&format!("{reason}; {why}")),
        };
        let (boot, no_iommu) = custody;
        return commands::custody_exit(exit, dir, boot, no_iommu);
    }
    let unprinted = !lined || marking.get() == Some(false);
    let unreleased = waited.is_ok() && marking.get().is_none();
    let cuts = [
        waited.err(),
        unreleased.then(|| "the stop ended ahead of its release".to_owned()),
        unprinted.then(|| "a line of loss stayed unprinted".to_owned()),
    ];
    let cuts: Vec<String> = cuts.into_iter().flatten().collect();
    for why in &cuts {
        told(format_args!("{why}"));
    }
    i32::from(!cuts.is_empty())
}

#[test]
#[ignore = "needs a cell: root, a bound EBS volume whose owner a gated start launched and the KESTRIKE_CELL_* variables of the usage text"]
fn kill() {
    commands::run(kill_command);
}

#[test]
#[ignore = "needs a cell: root, an EBS volume that was detached by force while the owner that a gated start launched with the instant loss served on it, and the KESTRIKE_CELL_* variables of the usage text"]
fn loss() {
    commands::run(loss_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text and the instant and stream variables the gated start was given"]
fn fill() {
    commands::run(fill_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound behind a kill, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn reuse() {
    commands::run(reuse_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound behind a kill, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn check() {
    commands::run(check_command);
}
