//! The four commands of a crash with device writes outstanding on the gated owner. `fill` sends the cycle's pattern
//! to the instant its start was armed with, `kill` ends the owner's unit by SIGKILL, `reuse` refills behind the
//! next start until the recorded ranges are covered, and `check` judges the cycle. Behind a start that was armed
//! with `late` the same commands run the exercise of a completion that arrives after its timeout, with the two
//! commands of `late` between them.
//!
//! Invariants:
//!
//! - STANDING-FIRST: `fill` and `check` run the cell's standing fill and check through the seams those take, and
//!   `kill` runs the standing stop over units that kill. No file of the cell changes.
//! - PASS-THROUGH: [`Relay`] and [`Tap`] hand each request to the connection they hold and return its reply
//!   unchanged, in the order they were asked.
//! - ROW-BEHIND-ACK: the stream of `fill` and the refills of `reuse` append a ledger row only behind the owner's
//!   acknowledgment under the open record's session. A refill that the owner answers with no acknowledgment
//!   takes no row, also where a `reuse` behind `late` goes on past it.
//! - NO-RESULT: behind a held instant and behind `streaming`, `check` prints `RESULT` only for a cycle whose
//!   interrupted start reached its instant and whose
//!   reuse covered the recorded ranges or ended at a hit with other bytes; it then leaves the standing verdict as
//!   it reads unless a rule of its own fails. A cycle that was given an instant and has no interrupted start is
//!   no result.
//! - LATE-ORDER: behind `late` the rules of `check` stand in one order, which [`ruled`] holds. A hit with other
//!   bytes fails the cycle, whatever the owner's record says. Then the rules on the owner's record cut, and such
//!   a cycle is no result. Then a failing judgment that reads the record prints its failing `RESULT`. Then the
//!   rules of the event cut ([`late::unreached`]'s precondition of the form and [`unfilled`]), and such a cycle
//!   is no result. Any other cycle passes. So `ok` true shows a cycle that reached its event, and a failing
//!   `RESULT` shows a failure the cycle read, whether it reached its event or not. A hit with other bytes is one
//!   that the standing check read or that a `reuse` of any start of the cycle recorded. A standing check that
//!   exits 1, as at a bare error in answer to a read, judges nothing; where a hit with other bytes was read ahead
//!   of that end, [`unfinished`] prints a failing `RESULT` of the gated check's own and a report that says the
//!   scan did not finish. A standing check that exits 2 refused the state directory or an input ahead of every
//!   read: the gated check then prints no `RESULT`, writes no report and exits 2, whatever a reuse record names.
//! - LATE-MARKS: a late cycle has three marks on its interrupted start: an armed record that names `late`, the
//!   counts of `late` in the owner's record, and a settle record. A cycle in which the armed record or the
//!   counts stand without the other two is no result and is never graded by the rules of another instant or of
//!   none; that holds as well for a last start that stands behind no interrupted start while a start of the
//!   cycle holds one of those two marks. A settle record is read only behind an armed record of `late`:
//!   `settle` refuses every other start, so a settle record beside no such armed record changes no reading.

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
    self, Seen, Var, last_open, outside_state, own_euid, pinned, state_held, stated_as, told,
};
use super::super::cell::device::no_iommu_allowed;
use super::super::cell::exercise::{
    Exercise, clean, end_status, in_host_time, last_start, record_name, reserved,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{Book, Ledger, Line};
use super::super::cell::measure::{clock_us, marked, tagged};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::Opening;
use super::super::cell::state;
use super::super::cell::tools::{Clock, Printed};
use super::super::cell::units::{Live, Stopped, Systemd, Units};
use super::commands::usage;
use super::instants::{self, Armed, Given, Instant, Record, recorded};
use super::late::{self, Settled};

/// The period at which a command reads the state directory for the owner's record.
const WATCH: Duration = Duration::from_millis(10);
/// The least time between two asks of a command that asks again: a `fill` that waits for every acknowledged act
/// to be owed, and `settle` in the form `settled`, which waits for a record with no command outstanding. A
/// change of the value moves both periods.
pub(super) const ASK_AGAIN: Duration = Duration::from_millis(100);
/// `reuse` reserves 8 state-directory entries: its record, its asks and a staging name for each.
const REUSE_RESERVE: usize = 8;

pub(super) fn failed(why: &str) -> i32 {
    told(format_args!("{why}"));
    1
}

/// The deadline of one wait: `limit_s` seconds behind the clock's reading at the call.
pub(super) fn window(clock: &mut dyn FnMut() -> Option<u64>, limit_s: u64) -> Result<u64, String> {
    let end = clock().and_then(|now| now.checked_add(limit_s.checked_mul(1_000_000)?));
    end.ok_or_else(|| "the clock".to_owned())
}

pub(super) fn inside(clock: &mut dyn FnMut() -> Option<u64>, limit_us: u64) -> bool {
    clock().is_some_and(|now| now < limit_us)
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
pub(super) type At<'a> = (&'a Path, &'a Base, u64);

/// A command's clock and the pause between two refills of its stream.
pub(crate) type Timing<'t> = (
    &'t mut dyn FnMut() -> Option<u64>,
    &'t mut dyn FnMut(Duration),
);

/// `answer` publishes an ask for the owner of the start `at` names and waits for the record that states it.
///
/// # Errors
///
/// `answer` returns [`instants::ask`]'s error, the refusal of the owner's record, and an error where no record
/// states the ask ahead of `limit_us`.
pub(super) fn answer(at: At<'_>, (clock, limit_us): Clock<'_>) -> Result<Record, String> {
    let (dir, base, ordinal) = at;
    let number = instants::ask(dir, base, ordinal)?;
    loop {
        match Record::read(dir, base, ordinal)? {
            Some(record) if record.ask == Some(number) => return Ok(record),
            _ if !inside(clock, limit_us) => {
                return Err(format!(
                    "the owner of start {ordinal} stated no record for ask {number} inside the limit"
                ));
            }
            _ => std::thread::sleep(WATCH),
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

/// `refill` sends the fill of `key` at `version` and returns the owner's answer. Behind an acknowledgment it
/// appends the fill's ledger row; an answer that is no acknowledgment takes no row.
///
/// # Errors
///
/// `refill` returns the ledger's refusal of the row, the channel's error, and an error for an answer under
/// another session than `session`, whatever the answer reads.
fn refill(
    call: &mut dyn Call,
    book: &mut Book,
    pattern: &Pattern,
    (key, version): (u64, u64),
    session: u64,
) -> Result<Replied, String> {
    book.room(Op::Fill, key, version, session)?;
    let reply = call.call(asked(pattern, Op::Fill, key, version))?;
    sessioned(&reply, session)?;
    if reply.replied == Replied::Acked {
        book.append(Op::Fill, key, version, session)?;
    }
    Ok(reply.replied)
}

/// The error of a refill of `key` that the owner answered with `replied`, which is no acknowledgment.
fn unacked_refill(key: u64, replied: &Replied) -> String {
    format!("the owner answered {replied:?} to the refill of key {key}")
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
    let (keys, mut call) = (filled(&ledger), Relay { noted, ask: None });
    for _ in 0..given.rounds {
        for row in &keys {
            match refill(&mut call, &mut book, pattern, *row, session)? {
                Replied::Acked => {}
                replied => return Err(unacked_refill(row.0, &replied)),
            }
            pause(Duration::from_millis(given.pace_ms));
        }
    }
    Ok(())
}

/// `settled` asks for the owner's record, at most once in `ASK_AGAIN`, until it counts each of the `acked` acts
/// as owed.
pub(super) fn settled(
    at: At<'_>,
    acked: u64,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<(), String> {
    let limit_us = window(clock, at.1.limit_s)?;
    loop {
        let record = answer(at, (&mut *clock, limit_us))?;
        if (record.acked, record.owed) == (acked, acked) {
            return Ok(());
        }
        if !inside(clock, limit_us) {
            return Err(format!(
                "the owner's record counts {} of {acked} acknowledged acts as owed at the limit",
                record.owed
            ));
        }
        std::thread::sleep(ASK_AGAIN);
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
/// the pattern's last act. With no instant it waits until the owner's record counts every acknowledged act as
/// owed. Behind a pattern or a stream that it sent whole, a fill with an instant waits for the relay to its limit.
///
/// It exits 2 where the standing fill does and where `given` is not what the last start was armed with. With an
/// instant it exits 0 where the instant was relayed and the fill sent every act or ended on a call with no reply,
/// and 1 otherwise; with none it exits as the standing fill, and 1 where the acts are not owed at the limit.
/// Behind a start that was armed with `late` the owner holds at nothing and relays nothing, so the fill goes on
/// and exits as one with no instant. Its `given` still states `late`, as the armed record does; the fill reads
/// no timeout, which the `start` and its owner alone take.
pub(crate) fn filling<C: Call>(
    exercise: &Exercise,
    given: &Given,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
    out: &mut (impl Write + Send),
) -> i32 {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let armed = last_start(dir)
        .map_err(|error| format!("the state directory: {:?}", error.kind()))
        .and_then(|last| Ok((last, Armed::read(dir, base, last)?)));
    let (last, armed) = match armed {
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
    let noted = Noted {
        call: RefCell::new(None),
        under: RefCell::new(None),
        acked: Cell::new(0),
        cut: Cell::new(false),
    };
    let at: At<'_> = (dir, base, last);
    let instant = given.instant.filter(|instant| *instant != Instant::Late);
    let (asked, finished) = (AtomicU64::new(0), AtomicBool::new(false));
    let (asking, done) = (&asked, &finished);
    let half = (exercise.keys / 2).max(1);
    let ask = (instant == Some(Instant::Streaming)).then_some((at, half, asking));
    let noting = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        *noted.call.borrow_mut() = Some(connect(exercise, pattern, opening)?);
        *noted.under.borrow_mut() = Some((pattern.clone(), opening.session));
        Ok(Relay { noted: &noted, ask })
    };
    let (standing, behind, relayed) = std::thread::scope(|threads| {
        let ended = Ended(done);
        let watcher =
            instant.map(|instant| threads.spawn(move || watched(at, instant, (asking, done), out)));
        let standing = commands::filled(exercise, noting);
        let behind = match (standing, instant) {
            (0, None) => settled(at, noted.acked.get(), clock),
            (0, Some(Instant::Streaming)) => streamed(exercise, given, &noted, pause),
            _ => Ok(()),
        };
        if let (0, Ok(()), Some(watcher)) = (standing, &behind, &watcher) {
            let limit_us = window(clock, base.limit_s).unwrap_or(0);
            while !watcher.is_finished() && inside(clock, limit_us) {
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
    match (instant, standing, behind) {
        (None, 0, Err(why)) => failed(&why),
        (None, exit, _) => exit,
        (Some(_), 0, Ok(())) if relayed => 0,
        (Some(_), 0 | 1, _) if relayed && noted.cut.get() => 0,
        (Some(_), 0, Err(why)) => failed(&why),
        (Some(_), 0, Ok(())) => {
            failed("the fill sent every act and the owner stated no record of the instant")
        }
        (Some(_), exit, _) => exit,
    }
}

/// The start that a cycle's last start stands behind, the interrupted one: its session, what it was armed with,
/// the record its owner left, and, for `check` behind a start that was armed with `late`, the record of the
/// `settle` that ran behind it and the keys whose hit held other bytes in a `reuse` of a start below the last.
/// `reuse` reads no settle record, and behind any other start `check` reads none, so an exercise with no
/// `settle` step rests on none.
pub(super) struct Interrupted {
    pub(super) ordinal: u64,
    pub(super) session: Option<u64>,
    pub(super) armed: Option<Armed>,
    pub(super) record: Option<Record>,
    pub(super) settled: Option<Settled>,
    pub(super) changed: Vec<u64>,
}

impl Interrupted {
    /// `read` reads the interrupted start behind start `last` with every record but the settle record, which
    /// [`Interrupted::with_settle`] reads for `check`.
    fn read(dir: &Path, base: &Base, last: u64) -> Result<Option<Self>, String> {
        let Some((ordinal, opening)) = instants::earlier(dir, base, last)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            ordinal,
            session: opening.session,
            armed: Armed::read(dir, base, ordinal)?,
            record: Record::read(dir, base, ordinal)?,
            settled: None,
            changed: Vec::new(),
        }))
    }

    /// `with_settle` reads for `check`, behind a start that was armed with `late`, the record of the `settle`
    /// that ran behind it, and the reuse record of each start below `last`, of which it takes the keys whose hit
    /// held other bytes. Behind every other start it reads neither, so a settle record there is never read. It
    /// returns beside the start the refusal of a reuse record below `last` that it could not read.
    ///
    /// # Errors
    ///
    /// `with_settle` returns the refusal of the settle record.
    fn with_settle(
        mut self,
        dir: &Path,
        base: &Base,
        last: u64,
    ) -> Result<(Self, Option<String>), String> {
        if self.instant() != Some(Instant::Late) {
            return Ok((self, None));
        }
        self.settled = Settled::read(dir, base, self.ordinal)?;
        let (keys, unread) = changed(dir, base, 1..last);
        self.changed = keys;
        Ok((self, unread))
    }

    fn instant(&self) -> Option<Instant> {
        self.armed.as_ref().map(|armed| armed.instant)
    }

    fn ranges(&self) -> u64 {
        (self.record.as_ref()).map_or(0, |record| record.ranges.len() as u64)
    }
}

/// The record `cell-reuse.<ordinal>` of a `reuse` behind start `ordinal`: the interrupted start, the count of
/// keys read (those whose last ledger row is a fill), the count of hits with the pattern's exact bytes, the keys
/// whose hit held other bytes, the keys that missed, and the counts of the interrupted start's recorded ranges
/// and of those the owner states covered. A `reuse` behind a start that was armed with `late` also names the
/// keys whose read the owner answered with an error and those whose refill it answered with no acknowledgment,
/// and counts in `acked` the refills the owner acknowledged; the record of every other `reuse` holds none of
/// the three members.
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) unanswered: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) unacked: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) acked: Option<u64>,
}

/// `changed` reads the reuse record of each start in `starts` and returns the keys whose hit held other bytes
/// than the pattern's, a read that the owner refused at its integrity check among them, with the refusal of
/// the first reuse record it could not read. A record that is refused names no key, and it hides none that
/// another record names.
fn changed(dir: &Path, base: &Base, starts: std::ops::Range<u64>) -> (Vec<u64>, Option<String>) {
    let (mut keys, mut unread) = (Vec::new(), None);
    for start in starts {
        match recorded::<Reused>(dir, "reuse", start, base) {
            Ok(round) => keys.extend(round.into_iter().flat_map(|round| round.other)),
            Err(why) => unread = unread.or(Some(why)),
        }
    }
    (keys, unread)
}

/// `tried` reads each of `keys` once in order, leaves a key that misses as it is and refills a key whose hit holds
/// the pattern's bytes at its row's version. It ends at the first hit with other bytes. With `covering` it asks
/// the owner behind each refill, each ask with a limit of its own, and ends once the owner states every range
/// covered. With `late` it takes each answer as it comes: a read that the owner answers with an error and a
/// refill that it answers under the open record's session with an error or a refusal are noted, take no ledger
/// row and do not end the pass. The
/// owner of a tenure that was given `late` answers a read that failed its integrity check as a hit with no
/// bytes, and no such read with an error, so the pass ends at it as at every hit with other bytes.
fn tried(
    (call, book): (&mut dyn Call, &mut Book),
    (pattern, keys, session): (&Pattern, &[(u64, u64)], u64),
    tally: &mut Reused,
    late: bool,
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
            Replied::Error if late => {
                tally.unanswered.push(key);
                continue;
            }
            other => {
                return Err(format!(
                    "the owner answered {other:?} to the read of key {key}"
                ));
            }
        }
        match refill(call, book, pattern, (key, version), session)? {
            Replied::Acked => tally.acked = tally.acked.map(|acked| acked.saturating_add(1)),
            Replied::Error | Replied::Refused if late => {
                tally.unacked.push(key);
                continue;
            }
            replied => return Err(unacked_refill(key, &replied)),
        }
        if let Some((at, clock)) = covering.as_mut() {
            let limit_us = window(&mut **clock, at.1.limit_s)?;
            let record = answer(*at, (&mut **clock, limit_us))?;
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
        Ok(exercise) => reusing(&exercise, commands::remote, &mut clock_us),
        Err(why) => usage(&why),
    }
}

/// `reusing` runs `reuse` behind the cycle's last start and publishes `cell-reuse.<ordinal>`.
///
/// It takes the state directory once: it opens the directory the cycle's state path names, as the standing
/// check does, and reads its records, connects to its owner and publishes its tally through that one
/// directory, whatever the path names later. It exits 2 where the path names no directory of mode 0700 that the
/// command's user owns.
///
/// It asks the owner for the covered ranges only where the interrupted start's record names a range and that
/// start was armed with a held instant; else it tries each key once. Behind a last start that was armed with
/// `late` it goes on past a read that the owner answers with an error and past a refill that it answers with no
/// acknowledgment, and names those keys in its record. It exits 2 for a refused input or record of the cycle, 0
/// once every recorded range is covered or, with none to cover, behind its one pass, and 1 where a hit holds
/// other bytes, a range stays uncovered behind the pass, the owner refuses or the channel, the ledger or the
/// record's publication fails.
pub(crate) fn reusing<C: Call>(
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> i32 {
    let input = [("WORKLOAD", exercise.workload.as_path())];
    let held = outside_state(&exercise.base.state, &input)
        .and_then(|()| state_held(&exercise.base.state, own_euid()));
    let held = match held {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    let mut within = exercise.clone();
    within.base.state = pinned(&held);
    let exit = reusing_within(&within, connect, clock);
    drop(held);
    exit
}

/// `reusing_within` is [`reusing`] over an exercise whose state path names the directory that `reusing` holds.
fn reusing_within<C: Call>(
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> i32 {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let input = [("WORKLOAD", exercise.workload.as_path())];
    let taken = outside_state(&base.state, &input).and_then(|()| {
        reserved(dir, "reuse", REUSE_RESERVE)?;
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload)?;
        let (last, opening) = last_open(exercise, &workload)?;
        let interrupted = Interrupted::read(dir, base, last)?;
        let armed = Armed::read(dir, base, last)?;
        let late = armed.is_some_and(|armed| armed.instant == Instant::Late);
        let ledger = Book::open(dir, &exercise.header())?;
        Ok((pattern, (last, late), opening, interrupted, ledger))
    });
    let (pattern, (last, late), opening, interrupted, ledger) = match taken {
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
        unanswered: Vec::new(),
        unacked: Vec::new(),
        acked: late.then_some(0),
    };
    let held = (interrupted.as_ref())
        .is_some_and(|interrupted| interrupted.instant().is_some_and(Instant::held));
    let passed = connect(exercise, &pattern, &opening).and_then(|mut call| {
        let at: At<'_> = (dir, base, last);
        let covering = (held && tally.ranges > 0).then_some((at, &mut *clock));
        let keys = filled(&ledger);
        let over = (&pattern, keys.as_slice(), session);
        tried((&mut call, &mut book), over, &mut tally, late, covering)
    });
    let name = record_name("reuse", last);
    if let Err(error) = state::publish(dir, &name, instants::line(&tally).as_bytes()) {
        return failed(&format!("{name}: {:?}", error.kind()));
    }
    match (passed, tally.other.first()) {
        (Err(why), _) => failed(&why),
        (Ok(()), Some(key)) => failed(&format!(
            "the hit of key {key} holds other bytes than the pattern's at its last filled version"
        )),
        (Ok(()), None) if held && tally.covered < tally.ranges => failed(&format!(
            "{} of {} recorded ranges are covered behind one refill of each key that hit",
            tally.covered, tally.ranges
        )),
        (Ok(()), None) => 0,
    }
}

/// The keys the standing check read, those of them whose first answer was a miss, those whose hit the owner's
/// integrity check refused or whose bytes are the pattern's at no version the pattern fills the key with, and
/// the key of the first read that ended with an error, a refusal or no reply, at which a standing scan ends.
#[derive(Default)]
struct Reads {
    read: BTreeSet<u64>,
    missed: BTreeSet<u64>,
    other: BTreeSet<u64>,
    ended_at: Option<u64>,
}

/// `Tap` is the `Call` the standing check reads through. It hands each request to its connection and returns
/// the reply unchanged, and notes the key of each read whose first answer is a miss, of each hit with other
/// bytes that came under `session`, the open record's, and of the first read that ended with no answer.
/// `fills` holds, for each key, the versions the pattern fills it with: the ledger's rows name no other.
struct Tap<'n, C> {
    call: C,
    reads: &'n RefCell<Reads>,
    pattern: Pattern,
    session: Option<u64>,
    fills: BTreeMap<u64, Vec<u64>>,
}

impl<'n, C> Tap<'n, C> {
    fn over(call: C, reads: &'n RefCell<Reads>, (pattern, opening): (&Pattern, &Opening)) -> Self {
        let mut fills: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for act in pattern.steps().filter(|act| act.op == Op::Fill) {
            fills.entry(act.key).or_default().push(act.version);
        }
        Self {
            call,
            reads,
            pattern: pattern.clone(),
            session: opening.session,
            fills,
        }
    }

    /// Whether the hit of `key` holds other bytes: the owner judged it an error, or its bytes are the pattern's
    /// at neither the version the reply states nor, for a reply that states version 0, one the pattern fills.
    fn other(&self, key: u64, replied: &Replied) -> bool {
        let Replied::Hit {
            version,
            bytes,
            judged_error,
            ..
        } = replied
        else {
            return false;
        };
        let intact = |version: &u64| self.pattern.intact(key, *version, bytes);
        let exact = match version {
            0 => (self.fills.get(&key)).is_some_and(|fills| fills.iter().any(intact)),
            stated => intact(stated),
        };
        *judged_error || !exact
    }
}

impl<C: Call> Call for Tap<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let read = request.op == Op::Get;
        let reply = match self.call.call(request) {
            Ok(reply) => reply,
            Err(why) => {
                if read {
                    self.reads.borrow_mut().ended_at.get_or_insert(request.key);
                }
                return Err(why);
            }
        };
        let mut reads = self.reads.borrow_mut();
        let first = read && reads.read.insert(request.key);
        if first && reply.replied == Replied::Miss {
            reads.missed.insert(request.key);
        }
        let own = Some(reply.session) == self.session;
        if read && own && self.other(request.key, &reply.replied) {
            reads.other.insert(request.key);
        }
        if read && matches!(reply.replied, Replied::Error | Replied::Refused) {
            reads.ended_at.get_or_insert(request.key);
        }
        Ok(reply)
    }
}

/// `unfilled` names a cycle behind `late` no result where its last `reuse` had no refill acknowledged: no refill
/// of such a cycle is known to have filled over the space the late or the held writes name. It is a rule of the
/// event: [`ruled`] asks it last, only where no judgment of the cycle fails. A refill that the
/// owner answered with an error may have been published or not, and the record counts it with the refused ones.
/// `unfilled` names the cycle so as well where no `reuse` ran behind the last start, and where one ran that
/// counted no refill because that start was not armed with `late`. A `reuse` that ended at a hit with other
/// bytes is judged, whatever it refilled. One acknowledged refill is a lower bound: the count names no extent,
/// so it does not show that a refill covered the extent of a write the interrupted tenure held.
fn unfilled(reused: Option<&Reused>) -> Option<String> {
    let Some(reused) = reused else {
        return Some("no reuse ran behind the cycle's last start".to_owned());
    };
    if !reused.other.is_empty() {
        return None;
    }
    let why = match reused.acked {
        Some(0) => "the cycle's last reuse had no refill acknowledged",
        Some(_) => return None,
        None => "the cycle's last reuse counted no refill: its start was not armed with late",
    };
    Some(why.to_owned())
}

/// The reason a cycle is no result where the start `start` was armed with `instant` and its owner left no
/// record.
fn recordless(start: u64, instant: Instant) -> String {
    let word = instant.word();
    format!("start {start} was armed with {word} and its owner left no record")
}

/// `unrecorded` names why the owner's record of a cycle behind `late` carries no judgment, where it carries
/// none: the interrupted start's owner left no record, [`late::unstated`] names a reason, or the record is at
/// odds with the start's open record or with itself, since it states another session than the open record's
/// or more acts owed than acknowledged. The last two name a disagreement and an impossible count; a record
/// that agrees with itself is read as the owner's. It returns `None`
/// for a start that was armed with another instant or with none; [`unreached`] rules such a cycle whole.
fn unrecorded(interrupted: &Interrupted) -> Option<String> {
    if interrupted.instant() != Some(Instant::Late) {
        return None;
    }
    let start = interrupted.ordinal;
    let Some(record) = &interrupted.record else {
        return Some(recordless(start, Instant::Late));
    };
    if let Some(why) = late::unstated(start, record, interrupted.settled.as_ref()) {
        return Some(why);
    }
    if Some(record.session) != interrupted.session {
        return Some(format!(
            "the record of start {start} states session {}, and its open record states {:?}",
            record.session, interrupted.session
        ));
    }
    (record.owed > record.acked).then(|| {
        format!(
            "the record of start {start} counts {} acts owed of {} acknowledged",
            record.owed, record.acked
        )
    })
}

/// `unreached` names why a cycle behind `interrupted` is no result, where it is none: the start was armed with an
/// instant and its owner left no record; the instant is a held one and the record names another word or 0
/// device operations of the instant's kind; the reuse record covers fewer ranges than the record names and names
/// no hit with other bytes, at which a reuse ends; or the instant is `streaming` and the interrupted session's
/// rows behind the pattern's `acts` number the stream's rounds times the `refilled` keys, so the kill interrupted
/// no refill. Behind `late` the reasons are those of [`late::unreached`]: the ones [`unrecorded`] names, and
/// behind them the precondition of the cycle's form. [`ruled`] places them in the order of its rules, with the
/// rule on the cycle's last `reuse`, [`unfilled`]. A start whose owner's record holds the counts that only a
/// start with `late` has its owner keep, and which left no armed record or one of another instant, is no
/// result either: the cycle's records do not agree on what it was armed with.
pub(super) fn unreached(
    interrupted: &Interrupted,
    reused: Option<&Reused>,
    (acts, refilled): (u64, u64),
    ledger: &Ledger,
) -> Option<String> {
    let start = interrupted.ordinal;
    let Some(instant) = interrupted.instant() else {
        let kept = (interrupted.record.as_ref()).is_some_and(|record| record.late.is_some());
        return kept.then(|| {
            format!("start {start} left no armed record, and its owner kept the counts of late")
        });
    };
    let Some(record) = &interrupted.record else {
        return Some(recordless(start, instant));
    };
    let word = instant.word();
    if instant == Instant::Late {
        return late::unreached(start, record, interrupted.settled.as_ref());
    }
    if record.late.is_some() {
        return Some(format!(
            "start {start} was armed with {word}, and its owner kept the counts of late"
        ));
    }
    if instant.held() && record.instant != word {
        return Some(format!(
            "the owner of start {start} held at no instant: its record reads {}",
            record.instant
        ));
    }
    if record.outstanding.of_kind(instant) == Some(0) {
        return Some(format!(
            "the record of start {start} names 0 device operations outstanding at {word}"
        ));
    }
    let ranges = interrupted.ranges();
    let covered = reused.filter(|reused| reused.ranges == ranges);
    let covered = covered.map_or(0, |reused| reused.covered);
    let other = reused.is_some_and(|reused| !reused.other.is_empty());
    if instant.held() && covered < ranges && !other {
        return Some(format!(
            "the reuse covers {covered} of the {ranges} ranges that start {start} recorded"
        ));
    }
    let session = |line: &&Line| Some(line.session) == interrupted.session;
    let rows = ledger.lines.iter().filter(session).count() as u64;
    let rounds = (interrupted.armed.as_ref()).and_then(|armed| armed.rounds);
    let stream = rounds.unwrap_or(0).saturating_mul(refilled);
    let sent = instant == Instant::Streaming && rows >= acts.saturating_add(stream);
    sent.then(|| {
        format!("the ledger holds the stream's last act: the kill of start {start} cut no refill")
    })
}

/// `misses` judges the filled keys among `missed`, the keys whose last ledger row is a fill: it returns the count
/// of those whose miss fails the cycle and the count of those whose miss passes.
///
/// A row of the interrupted `session` binds a recovery where it is a fill among the session's first `owed` rows,
/// or an invalidation at any place: the journal's persisted prefix bounds what a recovery owes of a fill, and the
/// store holds an acknowledged invalidation. A miss fails where the key's last binding row is a fill. It passes
/// where that row is an invalidation and where the key has no binding row.
pub(super) fn misses(
    ledger: &Ledger,
    session: Option<u64>,
    owed: u64,
    missed: &BTreeSet<u64>,
) -> (u64, u64) {
    let rows = (ledger.lines.iter()).filter(|line| Some(line.session) == session);
    let rows: Vec<(u64, &Line)> = (0..).zip(rows).collect();
    let (mut failing, mut passing) = (0, 0);
    for (key, _) in filled(ledger) {
        if !missed.contains(&key) {
            continue;
        }
        let binds = |(at, line): &&(u64, &Line)| {
            line.key == key && (line.op == Op::Invalidate || *at < owed)
        };
        match rows.iter().rev().find(binds) {
            Some((_, line)) if line.op == Op::Fill => failing += 1,
            _ => passing += 1,
        }
    }
    (failing, passing)
}

/// `late_marked` names the first mark of `late` that a start of the cycle at or below `last` holds: an armed
/// record that names `late`, or an owner's record that keeps the counts of `late`. [`judged`] asks it for a
/// last start that stands behind no interrupted start and was given no instant: such a cycle is graded by no
/// rule of the late completion, so a mark of `late` in it is evidence that does not agree, and the cycle is no
/// result. It reads no settle record: `settle` refuses a start that was not armed with `late`, and behind such
/// a start no command reads one.
///
/// # Errors
///
/// `late_marked` returns the refusal of a record it reads.
fn late_marked(dir: &Path, base: &Base, last: u64) -> Result<Option<String>, String> {
    for start in 1..=last {
        let armed = Armed::read(dir, base, start)?;
        let record = Record::read(dir, base, start)?;
        let mark = if armed.is_some_and(|armed| armed.instant == Instant::Late) {
            "was armed with late"
        } else if record.is_some_and(|record| record.late.is_some()) {
            "has an owner's record that keeps the counts of late"
        } else {
            continue;
        };
        return Ok(Some(format!(
            "start {start} {mark}, and start {last} stands behind no interrupted start"
        )));
    }
    Ok(None)
}

/// `unfinished` judges a cycle behind `late` whose standing check exited 1, so that it printed no `RESULT`
/// and wrote no report: a hit with other bytes that was read ahead of that end fails the cycle, as the first
/// point of [`ruled`]'s order has it. `tapped` holds the keys of such hits that the standing check read through
/// its [`Tap`] and the key of the read its scan ended at, and the reuse record of each start of the cycle names
/// the hits a `reuse` read. [`checking`] does not ask it behind a standing exit of 2, which is that check's
/// refusal of the state directory or of an input.
///
/// Where either names a key, `unfinished` publishes a report `cell-check.<ordinal>` of its own, whose `scan`
/// reads `unfinished`, which names the keys and, in `scan_ended_at`, the key of the read that got no answer,
/// and returns the `RESULT` object, which reads `ok` false and `check:1`, with the `CLOCK` text, which names no
/// source since no hit was timed. `scan_ended_at` reads null where the scan ended at another act than a read,
/// as at a refill, or ahead of its first read. It returns `None` for a cycle with no such hit and for one whose
/// interrupted start was not armed with `late`: such a check ends as the standing check ended, with no result.
///
/// # Errors
///
/// `unfinished` returns the refusal of a record it reads and of the report's publication.
fn unfinished(
    exercise: &Exercise,
    tapped: &Reads,
    seen: &Seen,
) -> Result<Option<(Value, String)>, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let workload = exercise.snapshot()?;
    let (last, opening) = last_open(exercise, &workload)?;
    let late = Interrupted::read(dir, base, last)?
        .is_some_and(|interrupted| interrupted.instant() == Some(Instant::Late));
    if !late || clean(dir, last, &opening, base)? {
        return Ok(None);
    }
    let mut other = tapped.other.clone();
    let (named, unread) = changed(dir, base, 1..last.saturating_add(1));
    other.extend(named);
    if let Some(why) = unread {
        told(format_args!("{why}"));
    }
    if other.is_empty() {
        return Ok(None);
    }
    let result = json!({
        "ok": false,
        "open": opening.open.word(),
        "reason_code": "check:1",
        "format_version": opening.format_version,
        "first_hit_ms": null,
        "refill_s": null,
    });
    let name = record_name("check", last);
    let text = commands::check_report(exercise, last, &result, 0);
    let mut report: Value =
        serde_json::from_str(text.trim_end()).map_err(|error| format!("{name}: {error}"))?;
    report["missed_fills"] = Value::Null;
    report["scan"] = "unfinished".into();
    report["scan_ended_at"] = json!(tapped.ended_at);
    report["instant"] = Instant::Late.word().into();
    report["other"] = json!(other);
    report["no_result"] = Value::Null;
    state::publish(dir, &name, format!("{report}\n").as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let clock = json!({"source": "none", "boot_id": seen.boot, "start_boot_id": null});
    Ok(Some((result, clock.to_string())))
}

/// `judged` judges the cycle behind the standing check's verdict, which `printed` holds as that check printed
/// it, with `missed`, the keys whose first read by that check missed.
///
/// It returns `None` where the cycle's last start stands behind no interrupted start (no earlier accepted open,
/// or one whose tenure ended in a clean stop), was given no instant and stands in a cycle whose starts hold no
/// mark of `late`. Else it reads the interrupted start's records, the last start's reuse record and, behind
/// `late`, the reuse record of each start below it, the ledger and the standing check's report, rewrites the
/// report `cell-check.<ordinal>` as [`ruled`] returns it, and returns the `RESULT` object and the `CLOCK` text
/// to print.
///
/// # Errors
///
/// `judged` returns the reason a cycle is no result: [`ruled`]'s reason, behind the rewritten report; that the
/// last start was given an instant and stands behind no interrupted start, or holds no instant while a start of
/// the cycle holds a mark of `late` ([`late_marked`]); the refusal of a reuse record of a start below the last,
/// unless the cycle fails on a hit with other bytes; or the refusal of a record, the ledger, the standing
/// report ([`reported`], and a report that states another result than the standing check printed) or the
/// report's publication.
pub(super) fn judged(
    exercise: &Exercise,
    missed: &BTreeSet<u64>,
    printed: &str,
) -> Result<Option<(Value, String)>, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let workload = exercise.snapshot()?;
    let (pattern, _) = exercise.shaped(&workload)?;
    let (last, opening) = last_open(exercise, &workload)?;
    let (interrupted, unread) = match Interrupted::read(dir, base, last)? {
        Some(interrupted) if !clean(dir, last, &opening, base)? => {
            interrupted.with_settle(dir, base, last)?
        }
        _ => {
            if let Some(armed) = Armed::read(dir, base, last)? {
                return Err(format!(
                    "start {last} was given {} and stands behind no interrupted start",
                    armed.instant.word()
                ));
            }
            return late_marked(dir, base, last)?.map_or(Ok(None), Err);
        }
    };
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
    let report = reported(dir, base, last)?;
    let result = parsed(&result)?;
    if report["result"] != result {
        return Err(format!(
            "{name} states another result than the one the standing check printed"
        ));
    }
    let reused: Option<Reused> = recorded(dir, "reuse", last, base)?;
    let ledger = Book::open(dir, &exercise.header())?.map(|(ledger, _)| ledger);
    let ledger = ledger.ok_or("the cycle holds no ledger")?;
    let stream = (pattern.steps().count() as u64, instants::refilled(&pattern));
    let standing = (result, report);
    let read = (&ledger, stream);
    let (mut report, verdict) = ruled(&interrupted, reused.as_ref(), read, missed, standing);
    // A reuse record of a start below the last that cannot be read is a refused record of the cycle: it cuts
    // as the rules on the owner's record do, behind a hit with other bytes that another record or the standing
    // check names, and ahead of every other judgment.
    let verdict = match (unread, verdict) {
        (Some(why), Ok(result)) if result["reason_code"] != "check:1" => {
            (report["result"], report["no_result"]) = (Value::Null, why.as_str().into());
            Err(why)
        }
        (_, verdict) => verdict,
    };
    state::publish(dir, &name, format!("{report}\n").as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    verdict.map(|result| Some((result, clock)))
}

/// `ruled` applies the crash's rules to the standing check's `result` and `report` and returns the report with
/// the crash's members beside the verdict: the `RESULT` object, or the reason the cycle is no result.
///
/// Behind `late` the rules stand in one order. First, a hit with other bytes fails the cycle, whatever the
/// owner's record says: the last start's reuse record or that of a start below it names one
/// (`interrupted.changed`), or the standing verdict fails its rule on a hit's bytes
/// (`check:1`). Second, the rules on the owner's record cut, and the cycle is no result: [`unrecorded`] names a
/// reason, or the count of filled keys among `missed` is another than the report's `missed_fills` (the two are
/// one count taken twice, so a difference is a fault of the harness's own account). Third, a failing judgment
/// that reads the record prints its failing `RESULT`: an owed fill that missed, and a standing verdict that
/// fails another rule. Fourth, the rules of the event cut, and the cycle is no result: the precondition of the
/// form, which [`unreached`] names behind the record's rules, and [`unfilled`]. Any other cycle passes as the
/// standing verdict reads. Behind every other instant, and behind none, the cycle is no result where
/// [`unreached`] names a reason or the two counts of missed fills differ, whatever its judgments read. The order
/// is the late completion's: the rules of the other instants are the outstanding-writes exercise's, and this
/// function leaves them as that exercise has them.
///
/// The result reads `check:1` where the reuse record names a hit with other bytes, or behind `late` that of a
/// start below the last, whose keys the report then names in `reuse_other_earlier`,
/// whatever the standing verdict reads; where the standing verdict holds and [`misses`] counts a miss that
/// fails, it reads `check:missed-fill`. Behind `late`, where the owner's record holds its counts and is the one
/// that `settle` took, the report
/// also holds the members `settle` (the cycle's form), `timeout_us`, `late_writes`, `late_reads`, `late_others`,
/// `timeout_reports` and `window_closed`, the payload writes and the metadata commands the record names
/// outstanding, of which a metadata command may be a read
/// (`held_payload_writes`, `held_metadata_commands`), and of the cycle's last `reuse` three counts: the refills
/// the owner acknowledged (`reuse_refilled`) and the keys it left unanswered and unacknowledged
/// (`reuse_unanswered`, `reuse_unacked`). The reuse record names those keys. A count that no `reuse` took reads
/// null: all three where no `reuse` ran behind the last start, and the refills where that `reuse` counted none
/// because its start was not armed with `late`. A record that [`unrecorded`] refuses gives the report none of
/// these members, so no count of another ask stands beside the form that `settle` stated.
pub(super) fn ruled(
    interrupted: &Interrupted,
    reused: Option<&Reused>,
    (ledger, stream): (&Ledger, (u64, u64)),
    missed: &BTreeSet<u64>,
    (mut result, mut report): (Value, Value),
) -> (Value, Result<Value, String>) {
    let owed = (interrupted.record.as_ref()).map_or(0, |record| record.owed);
    let (failing, passing) = misses(ledger, interrupted.session, owed, missed);
    let (noted, counted) = (failing + passing, report["missed_fills"].as_u64());
    let late = interrupted.instant() == Some(Instant::Late);
    let earlier = late && !interrupted.changed.is_empty();
    let other = earlier || reused.is_some_and(|reused| !reused.other.is_empty());
    let holds = result["ok"].as_bool() == Some(true);
    let changed = other || (!holds && result["reason_code"] == "check:1");
    let fails = changed || !holds || failing > 0;
    let miscounted = || {
        (counted != Some(noted)).then(|| {
            format!("the standing check counts {counted:?} missed fills and its reads show {noted}")
        })
    };
    let reached = || unreached(interrupted, reused, stream, ledger);
    let cut = match (late, changed) {
        // Behind late: a hit with other bytes needs no record and fails the cycle.
        (true, true) => None,
        // The record's rules cut ahead of every judgment that reads the record, and the event's rules only
        // behind those judgments, so that neither hides a failure the cycle read behind a record that stands.
        (true, false) => unrecorded(interrupted).or_else(miscounted).or_else(|| {
            (!fails)
                .then(|| reached().or_else(|| unfilled(reused)))
                .flatten()
        }),
        (false, _) => reached().or_else(miscounted),
    };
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
        "interrupted": interrupted.ordinal,
        "instant": interrupted.instant().map(Instant::word),
        "owed": owed,
        "missed_noted": noted,
        "missed_failing": failing,
        "missed_passing": passing,
        "ranges": interrupted.ranges(),
        "covered": reused.map_or(0, |reused| reused.covered),
        "no_result": &cut,
    });
    for (member, value) in members.as_object().into_iter().flatten() {
        report[member.as_str()] = value.clone();
    }
    if late {
        report["reuse_other_earlier"] = json!(interrupted.changed);
    }
    let stands = late && unrecorded(interrupted).is_none();
    let record = interrupted.record.as_ref().filter(|_| stands);
    if let Some((record, kept)) = record.and_then(|record| Some((record, record.late?))) {
        let settle = interrupted.settled.as_ref().map(|settled| settled.settle);
        report["settle"] = json!(settle.map(late::Form::word));
        report["timeout_us"] = kept.timeout_us.into();
        report["late_writes"] = kept.writes.into();
        report["late_reads"] = kept.reads.into();
        report["late_others"] = kept.others.into();
        report["timeout_reports"] = kept.reports.into();
        report["window_closed"] = kept.window_closed.into();
        report["held_payload_writes"] = record.outstanding.payload_writes.into();
        report["held_metadata_commands"] = record.outstanding.metadata_commands.into();
        report["reuse_refilled"] = json!(reused.and_then(|reused| reused.acked));
        report["reuse_unanswered"] = json!(reused.map(|reused| reused.unanswered.len()));
        report["reuse_unacked"] = json!(reused.map(|reused| reused.unacked.len()));
    }
    (report, cut.map_or(Ok(result), Err))
}

/// `reported` reads the standing check's report `cell-check.<last>` as what that check publishes: one JSON
/// object that states its form, this run, this cycle, the start `last`, its arm and its count of missed fills.
///
/// # Errors
///
/// `reported` returns an error that names the report for an entry it cannot read or that is absent, for text
/// that is no JSON, and for a value that is no such object: an array, a scalar, a null, or an object that lacks
/// one of those members or states another run, cycle or start.
fn reported(dir: &Path, base: &Base, last: u64) -> Result<Value, String> {
    let name = record_name("check", last);
    let text = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let text = text.ok_or_else(|| format!("{name} is absent"))?;
    let report: Value =
        serde_json::from_str(text.trim_end()).map_err(|error| format!("{name}: {error}"))?;
    let own = report.is_object()
        && report["form"].is_u64()
        && report["run"].as_str() == Some(&base.run)
        && report["cycle"].as_u64() == Some(base.cycle)
        && report["ordinal"].as_u64() == Some(last)
        && report["arm"].is_string()
        && report["missed_fills"].is_u64();
    match own {
        true => Ok(report),
        false => Err(format!(
            "{name} is no report of the standing check: no object that states its form, this run, this \
             cycle, start {last}, its arm and its count of missed fills"
        )),
    }
}

/// `void` rewrites the standing check's report of a cycle that [`judged`] refused ahead of [`ruled`]: its `result`
/// reads null and its `no_result` names `why`. Behind `ruled` the report holds both already, and `void` writes
/// them again. A report it cannot rewrite is told and stays: one it cannot read, and one that [`reported`]
/// refuses, through which nothing is written.
pub(super) fn void(base: &Base, why: &str) {
    let dir = base.state.as_path();
    let unread = |error: std::io::Error| format!("{:?}", error.kind());
    let voided = last_start(dir).map_err(unread).and_then(|last| {
        let name = record_name("check", last);
        let mut report = reported(dir, base, last)?;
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

/// `checking` runs the standing check with its connection inside a [`Tap`] and its lines held back, and then
/// judges the cycle as [`judged`] does. It exits as the standing check where that exits above 0, and passes that
/// check's lines through, unless that exit is 1 and [`unfinished`] judges the cycle: then it prints that
/// `RESULT` and `CLOCK` and exits 0, as a check does behind a rule that fails. Behind a standing exit of 2 it
/// reads no record and writes no report. It exits 1 and prints no `RESULT` for a cycle that is no result, and
/// else exits 0 behind `RESULT` and `CLOCK`.
pub(crate) fn checking<C: Call>(
    exercise: Exercise,
    owner: u32,
    seen: &Seen,
    (listening, connect): (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
) -> i32 {
    let reads = RefCell::new(Reads::default());
    let tapped = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        connect(exercise, pattern, opening).map(|call| Tap::over(call, &reads, (pattern, opening)))
    };
    let mut printed = Vec::new();
    let seams = (listening, tapped);
    let standing =
        commands::checked_held(exercise.clone(), owner, seen, seams, clock, &mut printed);
    let printed = String::from_utf8_lossy(&printed);
    let (verdict, exit) = match standing {
        0 => (judged(&exercise, &reads.borrow().missed, &printed), 0),
        1 => match unfinished(&exercise, &reads.borrow(), seen) {
            Ok(Some(own)) => (Ok(Some(own)), 0),
            Ok(None) => (Ok(None), standing),
            Err(why) => {
                told(format_args!("{why}"));
                (Ok(None), standing)
            }
        },
        _ => (Ok(None), standing),
    };
    let lines = match verdict {
        Ok(None) => out.write_all(printed.as_bytes()).and_then(|()| out.flush()),
        Ok(Some((result, clock))) => {
            tagged(out, "RESULT", &result.to_string()).and_then(|()| tagged(out, "CLOCK", &clock))
        }
        Err(why) => {
            void(&exercise.base, &why);
            return failed(&why);
        }
    };
    match lines {
        Ok(()) => exit,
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

/// What the units of a `kill` noted: the units that took the signal, and the count of live units in the last
/// listing.
#[derive(Default)]
struct Killed {
    units: Vec<String>,
    live: Option<usize>,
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
        let live = self.units.active(prefix, limit_us)?;
        self.killed.borrow_mut().live = Some(live.len());
        Ok(live)
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        self.units.kill(unit, limit_us)?;
        self.killed.borrow_mut().units.push(unit.to_owned());
        let line = json!({"unit": unit, "signal": "SIGKILL"}).to_string();
        tagged(&mut *self.out.borrow_mut(), "KILL", &line)
            .map_err(|error| format!("standard output: {:?}", error.kind()))?;
        Ok(Stopped::Ended)
    }
}

/// `kill_command` runs `kill` as the standing stop runs: behind the cell's guard of the caller and the state path,
/// over the binder of a stop, with the standing release of the device.
pub(crate) fn kill_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let caller = (own_euid(), &host);
    let placed = &super::super::cell::inputs::placed;
    let read = Reader(var).stop_base_by(placed).and_then(|base| {
        commands::ruled(&base, 0, caller)?;
        let binder = commands::ebs_stop(var, Binder::new(Host::system(), base.state.clone()))?;
        Ok((base, binder))
    });
    let (base, binder) = match read {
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
    let killed = killed.into_inner();
    let mark = match marked(&base.state, boot.unwrap_or("")) {
        Err(mark) => Some(mark),
        Ok(()) if boot.is_none() && no_iommu => Some("the host's boot id is unreadable".to_owned()),
        Ok(()) => None,
    };
    let cuts = [
        (killed.units.is_empty()).then(|| "kill found no unit of the cycle to signal".to_owned()),
        (killed.live != Some(0)).then(|| "a unit stayed live behind the signal".to_owned()),
        (!freed.get()).then(|| "the device was not released".to_owned()),
        mark.map(|mark| format!("a custody mark stands: {mark}")),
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
