//! The commands of a crash on the gated owner. `fill` sends the cycle's pattern to the instant its start was armed
//! with, `kill` ends the owner's unit by SIGKILL, `reuse` refills behind the next start until the recorded ranges
//! are covered, and `check` judges the cycle. The ignored cases `capture`, `mutate` and `settle` run the commands
//! of `gated::capture`, which hold a capture pass, land a mutation under the hold and end it.
//!
//! Invariants:
//!
//! - STANDING-FIRST: `fill` and `check` run the cell's standing fill and check through the seams those take, and
//!   `kill` runs the standing stop over units that kill. No file of the cell changes.
//! - PASS-THROUGH: [`Relay`] and [`Tap`] hand each request to the connection they hold and return its reply
//!   unchanged, in the order they were asked. One request is the exception: a relay of a fill that leaves its
//!   tail answers the first act of that tail itself, with an error that ends the standing fill, and sends it to
//!   no connection.
//! - ROW-BEHIND-ACK: the stream of `fill` and the refills of `reuse` append a ledger row only behind the owner's
//!   acknowledgment under the open record's session.
//! - NO-RESULT: `check` prints `RESULT` only for a cycle whose interrupted start reached its instant and whose
//!   reuse covered the recorded ranges or ended at a hit with other bytes; it then leaves the standing verdict as
//!   it reads unless a rule of its own fails. A cycle is no result too where it was given an instant and has no
//!   interrupted start, where an interrupted session holds rows and left no record, and where a session's rows
//!   number fewer than its record's acknowledged acts less one.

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
    Exercise, clean, end_status, in_host_time, last_start, opening as opened, record_name, reserved,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{Book, Ledger, Line};
use super::super::cell::measure::{clock_us, marked, tagged};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::pattern::{Act, Pattern};
use super::super::cell::rules::{Opening, follows, unwritten};
use super::super::cell::state;
use super::super::cell::tools::{Clock, Printed};
use super::super::cell::units::{Live, Stopped, Systemd, Units};
use super::commands::usage;
use super::instants::{self, Armed, Checkpoint, Given, Instant, Loaded, Record, Want, recorded};
use super::passes::Removal;

/// The period at which a command reads the state directory for the owner's record.
pub(super) const WATCH: Duration = Duration::from_millis(10);
/// The least time between two asks of a command that waits for the owner's record to show a state.
pub(super) const ASK_AGAIN: Duration = Duration::from_millis(100);
/// `reuse` reserves 8 state-directory entries: its record, its asks and a staging name for each.
const REUSE_RESERVE: usize = 8;
/// The name of the cell's stop mark in the state directory, which holds the id of the boot that set it.
const STOP_MARK: &str = "cell-unstopped";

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
pub(super) fn asked(pattern: &Pattern, op: Op, key: u64, version: u64) -> Request {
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
pub(super) fn sessioned(reply: &Reply, session: u64) -> Result<(), String> {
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

/// The short name of the variable of `fill` that names what a fill leaves unsent.
pub(crate) const LEAVE: &str = "LEAVE";
/// The word of `KESTRIKE_CELL_LEAVE` under which a fill leaves the last key's fill and every act behind it.
pub(crate) const MUTATION: &str = "mutation";

/// `word` reads the optional variable `short`: `None` where it is unset or empty.
///
/// # Errors
///
/// `word` returns the variable's name for a value that is no UTF-8 text.
pub(crate) fn word(var: Var<'_>, short: &str) -> Result<Option<String>, String> {
    Ok(Reader(var).set(short)?.filter(|text| !text.is_empty()))
}

/// `leaves` reads `KESTRIKE_CELL_LEAVE`: whether the fill leaves its tail to `mutate`.
///
/// # Errors
///
/// `leaves` returns the variable's name for another word than [`MUTATION`].
pub(crate) fn leaves(var: Var<'_>) -> Result<bool, String> {
    match word(var, LEAVE)?.as_deref() {
        None => Ok(false),
        Some(MUTATION) => Ok(true),
        Some(_) => Err(Reader::name(LEAVE)),
    }
}

/// `armed_start` returns the cycle's last start where `given` is what that start was armed with: the same
/// instant, and beside `streaming` the same rounds and pace, or no instant for a start that wrote no armed record.
///
/// # Errors
///
/// `armed_start` returns the refusal of the start history or of the armed record, and the name of the instant's
/// variable where the last start was armed with another instant or stream, or with none.
pub(super) fn armed_start(dir: &Path, base: &Base, given: &Given) -> Result<u64, String> {
    let last =
        last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))?;
    let same = match Armed::read(dir, base, last)? {
        None => given.instant.is_none(),
        Some(armed) => armed.holds(given),
    };
    match same {
        true => Ok(last),
        false => Err(format!(
            "{}: the last start was armed with another instant or stream, or with none",
            Reader::name(instants::INSTANT)
        )),
    }
}

/// `wanted` publishes an ask of `want` for the owner of the start `at` names and waits for a record that states
/// that ask, or a later one, as answered.
///
/// # Errors
///
/// `wanted` returns [`instants::ask_for`]'s error, the refusal of the owner's record, and an error where no
/// record states the ask ahead of `limit_us`.
pub(super) fn wanted(
    at: At<'_>,
    want: Want,
    (clock, limit_us): Clock<'_>,
) -> Result<Record, String> {
    let (dir, base, ordinal) = at;
    let number = instants::ask_for(dir, base, ordinal, want)?;
    let answers = |record: &Record| record.ask.is_some_and(|answered| answered >= number);
    shown(at, (clock, limit_us), answers)?.map_err(|last| {
        format!("the owner of start {ordinal} stated no record for ask {number} inside the limit: {last}")
    })
}

/// `shown` reads the owner's record of the start `at` names until one `fits`. At `limit_us` it returns, as the
/// inner error, the line of the record that stands.
///
/// # Errors
///
/// `shown` returns the refusal of the record.
pub(super) fn shown(
    (dir, base, ordinal): At<'_>,
    (clock, limit_us): Clock<'_>,
    fits: impl Fn(&Record) -> bool,
) -> Result<Result<Record, String>, String> {
    loop {
        match Record::read(dir, base, ordinal)? {
            Some(record) if fits(&record) => return Ok(Ok(record)),
            last if !inside(clock, limit_us) => {
                let line = |last: Record| instants::line(&last).trim_end().to_owned();
                return Ok(Err(last.map_or("no record".to_owned(), line)));
            }
            _ => std::thread::sleep(WATCH),
        }
    }
}

/// `relayed` prints `HELD` with `record` and then `INSTANT` with the word of `instant` on a line of its own.
///
/// # Errors
///
/// `relayed` returns the failure of a line's write.
pub(super) fn relayed(
    out: &mut impl Write,
    record: &Record,
    instant: Instant,
) -> Result<(), String> {
    tagged(out, "HELD", instants::line(record).trim_end())
        .and_then(|()| tagged(out, "INSTANT", instant.word()))
        .map_err(|error| format!("standard output: {:?}", error.kind()))
}

/// What the connection of a `fill` notes for its command: the connection itself, kept for the stream behind the
/// standing fill, with the pattern and the session it was made under; the count of the owner's acknowledgments;
/// whether the last call ended with no reply; and whether the fill left its tail unsent.
struct Noted<C> {
    call: RefCell<Option<C>>,
    under: RefCell<Option<(Pattern, Option<u64>)>>,
    acked: Cell<u64>,
    cut: Cell<bool>,
    left: Cell<bool>,
}

/// `Relay` is the `Call` the standing fill sends through. Beside `streaming` it publishes the fill's one ask
/// behind the acknowledgment that `ask` counts, and stores the ask's number where the watcher reads it. A relay
/// that leaves a tail ends the standing fill at `leave`, which it does not send.
struct Relay<'n, C> {
    noted: &'n Noted<C>,
    ask: Option<(At<'n>, u64, &'n AtomicU64)>,
    leave: Option<Request>,
}

impl<C: Call> Call for Relay<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if self.leave == Some(request) {
            self.noted.left.set(true);
            return Err(
                "the fill leaves the last key's fill and every act behind it unsent".to_owned(),
            );
        }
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
            return relayed(out, &record, instant).map(|()| true);
        }
        if last {
            return Ok(false);
        }
        std::thread::sleep(WATCH);
    }
}

/// `acted` sends `act` and appends its ledger row behind the owner's acknowledgment under `session`.
///
/// # Errors
///
/// `acted` returns the ledger's refusal of the row, the channel's error, and an error for an answer that is no
/// acknowledgment under `session`.
pub(super) fn acted(
    call: &mut dyn Call,
    book: &mut Book,
    pattern: &Pattern,
    act: Act,
    session: u64,
) -> Result<(), String> {
    book.room(act.op, act.key, act.version, session)?;
    let reply = call.call(asked(pattern, act.op, act.key, act.version))?;
    if reply.replied != Replied::Acked {
        return Err(format!("the owner answered {:?} to {act:?}", reply.replied));
    }
    sessioned(&reply, session)?;
    book.append(act.op, act.key, act.version, session).map(drop)
}

/// `refill` is [`acted`] for the fill of `key` at `version`.
fn refill(
    call: &mut dyn Call,
    book: &mut Book,
    pattern: &Pattern,
    (key, version): (u64, u64),
    session: u64,
) -> Result<(), String> {
    let op = Op::Fill;
    acted(call, book, pattern, Act { op, key, version }, session)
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
    let relay = Relay {
        noted,
        ask: None,
        leave: None,
    };
    let (keys, mut call) = (filled(&ledger), relay);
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
/// as owed.
pub(super) fn settled(
    at: At<'_>,
    acked: u64,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<(), String> {
    let limit_us = window(clock, at.1.limit_s)?;
    loop {
        let record = wanted(at, Want::Record, (&mut *clock, limit_us))?;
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
    let read = stated_as(var, caller).and_then(|exercise| {
        let given = Given::read(var)?;
        Ok((exercise, given, leaves(var)?))
    });
    match read {
        Ok((exercise, given, leave)) => {
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let connect = commands::remote;
            filling(&exercise, &given, leave, connect, timing, &mut Printed)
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
/// Under a pass instant the fill goes on as with no instant: the pass is held by `capture`, behind the fill. A
/// fill that leaves its tail (`leave`) sends the pattern up to the fill of the last key, which it leaves unsent
/// with every act behind it, and then waits as a fill with no instant does.
///
/// It exits 2 where the standing fill does, where `given` is not what the last start was armed with, and where a
/// tail is left under a held instant or `streaming`. With a held instant or `streaming` it exits 0 where the
/// instant was relayed and the fill sent every act or ended on a call with no reply, and 1 otherwise; else it
/// exits as the standing fill, and 1 where the acts are not owed at the limit.
pub(crate) fn filling<C: Call>(
    exercise: &Exercise,
    given: &Given,
    leave: bool,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
    out: &mut (impl Write + Send),
) -> i32 {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let last = match armed_start(dir, base, given) {
        Ok(last) => last,
        Err(why) => return usage(&why),
    };
    // A pass instant is held by `capture`, behind the fill: the fill itself goes on as with no instant.
    let instant = given.instant.filter(|instant| !instant.pass());
    if leave && instant.is_some() {
        let name = Reader::name(LEAVE);
        return usage(&format!(
            "{name}: a fill leaves its tail under a pass instant or none"
        ));
    }
    let behind_earlier = match instants::earlier(dir, base, last) {
        Ok(earlier) => earlier.is_some(),
        Err(why) => return usage(&why),
    };
    if behind_earlier && instant.is_some_and(Instant::held) {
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
        left: Cell::new(false),
    };
    let at: At<'_> = (dir, base, last);
    let (asked_at, finished) = (AtomicU64::new(0), AtomicBool::new(false));
    let (asking, done) = (&asked_at, &finished);
    let half = (exercise.keys / 2).max(1);
    let ask = (instant == Some(Instant::Streaming)).then_some((at, half, asking));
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
        let last_key = (pattern.keys as usize).checked_sub(1);
        let tail = last_key
            .and_then(|at| pattern.steps().nth(at))
            .filter(|_| leave);
        let tail = tail.map(|act| asked(pattern, act.op, act.key, act.version));
        Ok(Relay {
            noted: &noted,
            ask,
            leave: tail,
        })
    };
    let (standing, behind, relayed) = std::thread::scope(|threads| {
        let ended = Ended(done);
        let watcher =
            instant.map(|instant| threads.spawn(move || watched(at, instant, (asking, done), out)));
        // A fill that left its tail ended the standing fill at the act it left.
        let standing = match (commands::filled(exercise, noting), noted.left.get()) {
            (1, true) => 0,
            (exit, _) => exit,
        };
        let behind = match (standing, instant) {
            (0, None) => settled(at, noted.acked.get(), clock),
            (0, Some(Instant::Streaming)) => streamed(exercise, given, &noted, pause),
            _ => Ok(()),
        };
        let awaited = instant.is_some_and(Instant::held) || asking.load(Ordering::Acquire) != 0;
        if let (0, Ok(()), Some(watcher), true) = (standing, &behind, &watcher, awaited) {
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
/// and the record its owner left.
pub(super) struct Interrupted {
    pub(super) ordinal: u64,
    pub(super) session: Option<u64>,
    pub(super) armed: Option<Armed>,
    pub(super) record: Option<Record>,
}

impl Interrupted {
    /// `read` returns the start that `last` stands behind: the latest earlier start with an accepted open, where
    /// that start's own end record reads no clean stop.
    ///
    /// # Errors
    ///
    /// `read` returns the refusal of a record it reads, and an error for an owner's record of another session
    /// than the start's open names.
    fn read(dir: &Path, base: &Base, last: u64) -> Result<Option<Self>, String> {
        let Some((ordinal, opening)) = instants::earlier(dir, base, last)? else {
            return Ok(None);
        };
        if end_status(dir, ordinal, base)? == Some(0) {
            return Ok(None);
        }
        let record = Record::read(dir, base, ordinal)?;
        if let Some(record) = &record
            && Some(record.session) != opening.session
        {
            return Err(format!(
                "{} names another session than the open of its start",
                record_name("instant", ordinal)
            ));
        }
        Ok(Some(Self {
            ordinal,
            session: opening.session,
            armed: Armed::read(dir, base, ordinal)?,
            record,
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
            let record = wanted(*at, Want::Record, (&mut **clock, limit_us))?;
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
/// It asks the owner for the covered ranges only where the interrupted start's record names a range and that
/// start was armed with a held instant; else it tries each key once. It exits 2 for a refused input or record of
/// the cycle; 0 once every recorded range is covered, behind its one pass with none to cover, and behind a hit
/// with other bytes, which it names and its record holds for `check` to fail the cycle on; and 1 for what it
/// could not judge: a range that stays uncovered behind the pass, an owner that refuses, or a channel, a ledger
/// or a publication of the record that fails.
pub(crate) fn reusing<C: Call>(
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
    if let Err(error) = state::publish(dir, &name, instants::line(&tally).as_bytes()) {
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

/// `unreached` names why a cycle behind `interrupted` is no result, where it is none: the start was armed with an
/// instant and its owner left no record; the instant is a held one and the record names another word or 0
/// device operations of the instant's kind; the instant is a pass instant and the record does not show the pass
/// held at its stage, or shows it released with no Publish committed, behind which a recovery may load either
/// checkpoint; the reuse record covers fewer ranges than the record names and names
/// no hit with other bytes, at which a reuse ends; or the instant is `streaming` and the interrupted session's
/// rows behind the pattern's `acts` number the stream's rounds times the `refilled` keys, so the kill interrupted
/// no refill.
pub(super) fn unreached(
    interrupted: &Interrupted,
    reused: Option<&Reused>,
    (acts, refilled): (u64, u64),
    ledger: &Ledger,
) -> Option<String> {
    let (start, instant) = (interrupted.ordinal, interrupted.instant()?);
    let word = instant.word();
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
    let answered = record.instant == instants::ASKED && record.ask.is_some();
    if instant == Instant::Streaming && !answered {
        return Some(format!(
            "the record of start {start} answers no ask of its fill: it reads {}",
            record.instant
        ));
    }
    let pass = record.pass.as_ref().filter(|pass| pass.reached);
    if instant.pass() && pass.is_none() {
        return Some(format!(
            "the record of start {start} does not show the pass held at {word}"
        ));
    }
    if instant.pass() && pass.is_some_and(|pass| !pass.held && pass.committed.is_none()) {
        return Some(format!(
            "the record of start {start} shows the pass released at {word} with no Publish committed"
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
    let stream = rounds.unwrap_or(0).saturating_mul(refilled);
    let sent = instant == Instant::Streaming && rows >= acts.saturating_add(stream);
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

/// `judged` judges the cycle behind the standing check's verdict, which `printed` holds as that check printed
/// it, with `missed`, the keys whose first read by that check missed.
///
/// It returns `None` where the cycle's last start stands behind no interruption (no earlier accepted open, or
/// one whose tenure ended in a clean stop) and was given no instant. Else it reads the records of every
/// interrupted start of the cycle, the last start's `cell-loaded.<ordinal>`, the reuse record, the ledger and
/// the standing check's report, rewrites the report `cell-check.<ordinal>` as [`ruled`] returns it, and returns
/// the `RESULT` object and the `CLOCK` text to print.
///
/// # Errors
///
/// `judged` returns the reason a cycle is no result: [`ruled`]'s reason, behind the rewritten report; that the
/// last start was given an instant and stands behind no interrupted start; or the refusal of a record, the
/// ledger or the report's publication.
fn judged(
    exercise: &Exercise,
    start: u64,
    reads: &Reads,
    printed: &str,
) -> Result<Option<Verdict>, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let missed = &reads.missed;
    let workload = exercise.snapshot()?;
    let (pattern, _) = exercise.shaped(&workload)?;
    let (last, opening) = last_open(exercise, &workload)?;
    let another = start != last || (reads.session.is_some() && reads.session != opening.session);
    if another {
        return Err(format!(
            "start {last} is another start than the one the standing check read"
        ));
    }
    let interrupted = Interrupted::all(dir, base, (last, &opening))?;
    if interrupted.is_empty() {
        return match Armed::read(dir, base, last)? {
            None => Ok(None),
            Some(armed) => Err(format!(
                "start {last} was given {} and stands behind no interrupted start",
                armed.instant.word()
            )),
        };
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
    let stream = (pattern.steps().count() as u64, instants::refilled(&pattern));
    let flight = unwritten(&pattern, &ledger)
        .filter(|act| act.op == Op::Invalidate)
        .and_then(|act| Some((pattern.steps().position(|step| step == act)?, act.key)));
    let standing = (parsed(&result)?, report);
    let read = (&ledger, stream, flight);
    let loaded = Loaded::read(dir, base, last)?.map(|loaded| loaded.checkpoint);
    let recovered = Recovered {
        open: opening.open,
        loaded,
    };
    let (report, verdict) = ruled(
        &interrupted,
        &recovered,
        reused.as_ref(),
        read,
        missed,
        standing,
    );
    state::publish(dir, &name, format!("{report}\n").as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    Ok(Some(verdict.map(|result| (result, clock))))
}

/// What the cycle's last start recovered: how it opened, and the checkpoint its record `cell-loaded.<ordinal>`
/// names, whose outer `None` is a start that wrote no such record.
pub(super) struct Recovered {
    pub(super) open: Opened,
    pub(super) loaded: Option<Option<Checkpoint>>,
}

/// What the rules of a pass instant read of a cycle: the checkpoint the interrupted owner's record names last,
/// whether the last start recovered from another or did not open warm, and the invalidation that stood taken
/// and not acknowledged.
struct Passed {
    named: Option<Checkpoint>,
    strayed: bool,
    stood: Option<Stood>,
}

/// An invalidation that stood taken and not acknowledged, and whether its key answered a hit behind the recovery.
#[derive(Clone, Copy)]
struct Stood {
    removal: Removal,
    hit: bool,
}

/// `passed` reads a cycle whose interrupted start was armed with a pass instant and whose owner's record states
/// the pass; `None` for every other cycle.
///
/// The record names the checkpoint a recovery behind the interruption loads: the one the pass committed where
/// it names one, and else the one the store named when the pass was let go. So it is the earlier checkpoint at
/// the first four pass instants held to the kill, and the new one at `publish-committed` and behind a Publish
/// that a release let commit. Every key is read by the standing check, so a key outside `missed` answered a hit.
fn passed(
    interrupted: &Interrupted,
    recovered: &Recovered,
    missed: &BTreeSet<u64>,
) -> Option<Passed> {
    let record = interrupted.record.as_ref()?;
    let armed = interrupted.instant().filter(|instant| instant.pass());
    let pass = armed.and(record.pass.as_ref())?;
    let named = pass.committed.or(pass.before);
    let stood = |removal: Removal| Stood {
        removal,
        hit: !missed.contains(&removal.key),
    };
    Some(Passed {
        named,
        strayed: recovered.open != Opened::Warm || recovered.loaded != Some(named),
        stood: record.removal.map(stood),
    })
}

/// `ruled` applies the crash's rules to the standing check's `result` and `report` and returns the report with
/// the crash's members beside the verdict: the `RESULT` object, or the reason the cycle is no result.
///
/// `interrupted` holds every interrupted start of the cycle, oldest first, and is not empty; its last start is
/// the one the judged start stands behind, whose instant and reuse [`unreached`] judges. The cycle is no result
/// where `unreached` names a reason; where the interrupted start was armed with a pass instant and the judged
/// start left no record of the checkpoint it loaded; where an interrupted session holds ledger rows and its
/// owner left no
/// record, so what that session owes is unknown; where an interrupted session's rows number fewer than its
/// record's acknowledged acts less one, since a kill can cost the ledger the row of the last acknowledgment and
/// no other, so the rows of a shorter ledger cannot be placed; and where the count of filled keys among `missed`
/// is another than the report's `missed_fills`: the two are one count taken twice, so a difference is a fault of
/// the harness's own account. The result reads `check:1` where the reuse record names a hit with other bytes,
/// whatever the standing verdict reads. Where the standing verdict holds, the first of three rules that fails
/// names the result. `check:checkpoint`: behind a pass instant the last start did not open warm, or loaded
/// another checkpoint than the one [`passed`] reads from the owner's record. `check:persisted-removal-served`:
/// the key of an invalidation that stood taken and not acknowledged answered a hit while its removal's journal
/// record lay inside the persisted prefix; where the record lay above the prefix a hit and a miss both pass, and
/// the report states which the key answered. `check:missed-fill`: [`misses`] counts a miss that fails, over the
/// missed keys without that invalidation's key, which the record judges and the missed-fill rule leaves out.
///
/// `flight` is the invalidation in flight that [`misses`] takes, for a fill that the kill cut: behind a held
/// instant and beside `streaming`. Behind a pass instant and with no instant the fill ends ahead of the kill, so
/// the pattern's first act with no row was either never sent or is the invalidation the owner's record names,
/// and `misses` takes none there.
pub(super) fn ruled(
    interrupted: &[Interrupted],
    recovered: &Recovered,
    reused: Option<&Reused>,
    (ledger, stream, flight): (&Ledger, (u64, u64), Option<(usize, u64)>),
    missed: &BTreeSet<u64>,
    (mut result, mut report): (Value, Value),
) -> (Value, Result<Value, String>) {
    let latest = interrupted.last().expect("an interrupted start");
    let owed = |start: &Interrupted| start.record.as_ref().map_or(0, |record| record.owed);
    let sessions: Vec<(u64, u64)> = (interrupted.iter())
        .filter_map(|start| Some((start.session?, owed(start))))
        .collect();
    let passed = passed(latest, recovered, missed);
    let stood = passed.as_ref().and_then(|passed| passed.stood);
    let taken = stood.map(|stood| stood.removal.key);
    let judged: BTreeSet<u64> = (missed.iter().copied())
        .filter(|key| Some(*key) != taken)
        .collect();
    // A kill cuts a fill behind a held instant and beside `streaming` alone: elsewhere the fill ended ahead of
    // the kill, and the pattern's first act with no row was never sent or is the one the record names.
    let cut_fill = latest.instant().is_some_and(|instant| !instant.pass());
    let flight = flight.filter(|_| cut_fill);
    let (failing, passing) = misses(ledger, &sessions, &judged, flight);
    // The key the record judges counts with the standing check's missed fills where it is filled and missed.
    let excused = stood.is_some_and(|stood| {
        let key = stood.removal.key;
        !stood.hit && filled(ledger).iter().any(|(filled, _)| *filled == key)
    });
    let noted = failing + passing + u64::from(excused);
    let counted = report["missed_fills"].as_u64();
    let unloaded = (passed.is_some() && recovered.loaded.is_none())
        .then(|| "the judged start left no record of the checkpoint it loaded".to_owned());
    let unrecorded = interrupted.iter().find(|start| {
        let acted = |line: &Line| Some(line.session) == start.session;
        start.record.is_none() && ledger.lines.iter().any(acted)
    });
    let unrecorded = unrecorded.map(|start| {
        let ordinal = start.ordinal;
        format!("the owner of start {ordinal} acknowledged acts and left no record of what it owes")
    });
    let differ = (counted != Some(noted)).then(|| {
        format!("the standing check counts {counted:?} missed fills and its reads show {noted}")
    });
    let short = interrupted.iter().find_map(|start| {
        let acked = start.record.as_ref()?.acked;
        let acted = |line: &&Line| Some(line.session) == start.session;
        let rows = ledger.lines.iter().filter(acted).count() as u64;
        let ordinal = start.ordinal;
        (rows + 1 < acked).then(|| {
            format!(
                "the ledger holds {rows} rows of the session of start {ordinal}, whose record counts \
                 {acked} acknowledged acts"
            )
        })
    });
    let cut = unreached(latest, reused, stream, ledger)
        .or(unloaded)
        .or(unrecorded)
        .or(short)
        .or(differ);
    let other = reused.is_some_and(|reused| !reused.other.is_empty());
    let holds = result["ok"].as_bool() == Some(true);
    let strayed = passed.as_ref().is_some_and(|passed| passed.strayed);
    let served = stood.is_some_and(|stood| stood.removal.persisted && stood.hit);
    // The first rule that fails names the result, in this order.
    let rule = if other {
        Some("check:1")
    } else if !holds {
        None
    } else if strayed {
        Some("check:checkpoint")
    } else if served {
        Some("check:persisted-removal-served")
    } else if failing > 0 {
        Some("check:missed-fill")
    } else {
        None
    };
    if let Some(rule) = rule {
        (result["ok"], result["reason_code"]) = (false.into(), rule.into());
    }
    report["result"] = match &cut {
        None => result.clone(),
        Some(_) => Value::Null,
    };
    let removal = stood.map(|stood| {
        json!({
            "key": stood.removal.key,
            "version": stood.removal.version,
            "persisted": stood.removal.persisted,
            "answered": if stood.hit { "hit" } else { "miss" },
        })
    });
    let members = json!({
        "interrupted": latest.ordinal,
        "interruptions": interrupted.len(),
        "instant": latest.instant().map(Instant::word),
        "owed": owed(latest),
        "missed_noted": noted,
        "missed_failing": failing,
        "missed_passing": passing,
        "ranges": latest.ranges(),
        "covered": covered(latest, reused),
        "checkpoint_named": passed.as_ref().map(|passed| passed.named),
        "checkpoint_loaded": recovered.loaded,
        "removal": removal,
        "no_result": &cut,
    });
    for (member, value) in members.as_object().into_iter().flatten() {
        report[member.as_str()] = value.clone();
    }
    (report, cut.map_or(Ok(result), Err))
}

/// `void` rewrites the standing check's report of start `start` for a cycle that [`judged`] refused ahead of
/// [`ruled`]: its `result` reads null and its `no_result` names `why`. A report it cannot rewrite is told and
/// stays.
fn void(dir: &Path, start: u64, why: &str) {
    let unread = |error: std::io::Error| format!("{:?}", error.kind());
    let voided: Result<(), String> = Ok(start).and_then(|last| {
        let name = record_name("check", last);
        let text = state::read(dir, &name).map_err(unread)?;
        let text = text.ok_or_else(|| format!("{name} is absent"))?;
        let mut report: Value =
            serde_json::from_str(text.trim_end()).map_err(|error| error.to_string())?;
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
/// and for the start that stood last ahead of the standing check. It exits as the standing check where that exits above 0, and passes that
/// check's lines through. It exits 1 and prints no `RESULT` for a cycle that is no result, and else exits 0
/// behind `RESULT` and `CLOCK`.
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
        0 => judged(&exercise, start, &reads.borrow(), &printed),
        _ => Ok(None),
    };
    let lines = match verdict {
        Ok(None) => out.write_all(printed.as_bytes()).and_then(|()| out.flush()),
        Ok(Some(Ok((result, clock)))) => {
            tagged(out, "RESULT", &result.to_string()).and_then(|()| tagged(out, "CLOCK", &clock))
        }
        Ok(Some(Err(why))) => return failed(&why),
        Err(why) => {
            let dir = exercise.base.state.as_path();
            let later = last_start(dir).ok().filter(|later| *later != start);
            for ordinal in [Some(start), later].into_iter().flatten() {
                void(dir, ordinal, &why);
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

/// `kill_command` runs `kill` behind the guard of the exercise's other commands, which admits fewer spellings of
/// the state path than the standing stop's guard of a recovery, over the binder of a stop; the lock, the wait and
/// the release of the device are the standing stop's.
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
    let mark = match marked(&base.state, boot.unwrap_or("")) {
        Err(mark) => Some(mark),
        Ok(()) if boot.is_none() && no_iommu => Some("the host's boot id is unreadable".to_owned()),
        Ok(()) => None,
    };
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

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound with a pass instant, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text and the instant variable the gated start was given"]
fn capture() {
    commands::run(super::capture::capture_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound, a pass that capture holds, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text and the instant variable the gated start was given"]
fn mutate() {
    commands::run(super::capture::mutate_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound, a pass that capture holds, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text and the cycle's form in KESTRIKE_CELL_FORM"]
fn settle() {
    commands::run(super::capture::settle_command);
}
