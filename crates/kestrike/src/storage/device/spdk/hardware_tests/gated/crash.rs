//! The four commands of a crash with device writes outstanding on the gated owner. `fill` sends the cycle's pattern
//! to the instant its start was armed with, `kill` ends the owner's unit by SIGKILL, `reuse` refills behind the
//! next start until the recorded ranges are covered, and `check` judges the cycle. Behind a start that was armed
//! with `late` the same commands run the exercise of a completion that arrives after its timeout, with the two
//! commands of `late` between them.
//!
//! Invariants:
//!
//! - STANDING-FIRST: `fill` and `check` run the cell's standing fill and check through the seams those take, and
//!   `kill` runs the standing stop's own parts, its lock, its wait, its release and its final scan, over units
//!   that kill. No file of the cell changes.
//! - PASS-THROUGH: [`Relay`] and [`Tap`] hand each request to the connection they hold and return its reply
//!   unchanged, in the order they were asked.
//! - ROW-BEHIND-ACK: the stream of `fill` and the refills of `reuse` append a ledger row only behind the owner's
//!   acknowledgment under the open record's session. A refill that the owner answers with no acknowledgment
//!   takes no row, also where a `reuse` behind `late` goes on past it.
//! - NO-RESULT: where the judged start stands behind no interrupted start and was given no instant, `check`
//!   reads the reuse record of every start of the cycle up to it whose open was accepted and, where the listing
//!   of those records and
//!   each of them reads and none of them names a hit with other bytes, passes the standing check's lines through
//!   and reads no standing report; a listing that fails is a refusal of the judgment there as it is behind an
//!   interruption, and so is a record of them that cannot be read, or that is no record of its kind, where no
//!   other record proves such a hit.
//!   A reuse record names such a hit only where it is its start's own: behind an interrupted start as that
//!   start's records admit it, and behind none, in the pattern's own tenure and behind a clean stop, as the
//!   record that `reuse` writes there, which names no earlier start and no range. A cycle is
//!   no result, whatever the
//!   standing verdict reads, where the start that the standing check judged is unknown, where the cycle's last
//!   start is another one, and, wherever `check` judges, where the standing report is not the judged start's
//!   own. Behind that attribution two standing failures stand
//!   ahead of every rule and every refusal that withholds a result: where the standing verdict reads `check:1`
//!   or `check:2`, or a reuse record of the cycle that is its start's own names a hit with other bytes, `check`
//!   prints `RESULT` with that failure (`check:1` beside such a hit) whatever the judged start's instant, an
//!   owner's record, the reuse record's ownership, the ledger's rows against a record and the two counts of
//!   missed fills read. With
//!   neither, `check` prints `RESULT` only for a cycle whose records it can place, and then leaves the standing
//!   verdict as it reads unless `check:missed-fill` fails a verdict that holds. Such a cycle is no result where
//!   the judged start was given an instant and has no interrupted start; where the interrupted start was armed
//!   with an instant and its owner left no record, or the record shows that the instant was not reached, a
//!   stream whose last act the ledger holds among them; where the reuse left a recorded range uncovered; where
//!   the reuse record or an owner's record is refused or is not the judged cycle's own; where an interrupted
//!   start opened under the session of another accepted open of the cycle, a clean start's and the judged
//!   start's among them; where a ledger row stands under a session that no accepted open of the cycle up to the
//!   judged start names; where an interrupted session holds rows and left no record, or its rows
//!   cannot be placed against its record's acknowledged acts; where the ledger cannot be reopened; and where
//!   the two counts of missed fills differ.
//! - LATE-ORDER: the late order is one branch of [`ruled`], taken where the interrupted start that the judged
//!   start stands behind was armed with `late`; for every other instant no line of the order above changes. A
//!   hit with other bytes and a standing failure of rule 2 stand first, as for every cycle. Then the rules on
//!   the records cut, the owner's record and the settle record among them, and such a cycle is no result. Then
//!   a failing judgment that read a valid record prints its failing `RESULT`. Then the rules of the event cut
//!   ([`late::unreached`]'s precondition of the form and [`unfilled`]), and such a cycle is no result. Any
//!   other cycle passes. So `ok` true shows a cycle that reached its event, and a failing `RESULT` shows a
//!   failure the cycle read, whether it reached its event or not, where behind every other instant an instant
//!   that was not reached cuts ahead of a missed fill. A standing check that ends ahead of its report, at a
//!   read with no answer, as at a bare error, at a refill of its own that ends with an error or with no
//!   acknowledgment, or at any other end, a connection that fails among them,
//!   exits 1 and judges nothing; where a hit with other bytes, or a hit at a version that the ledger's last
//!   invalidation of its key covers, was read ahead of
//!   that end, or a reuse record of the cycle names a hit with other bytes, [`unfinished`] prints a failing
//!   `RESULT` of the gated check's own and a report that says the
//!   scan did not finish. One standing exit of 1 stays that exit, with no `RESULT` and no further
//!   write: the one behind a scan that finished, where the publication of the standing report failed. A
//!   standing check that exits 2 refused the state directory or an input ahead of every read: the gated check
//!   then prints no `RESULT`, writes no report and exits 2, whatever a reuse record names.
//! - LATE-MARKS: a late cycle has three marks on its interrupted start: an armed record that names `late`, the
//!   counts of `late` in the owner's record, and a settle record. A cycle in which the armed record or the
//!   counts stand without the other two is no result and is never graded by the rules of another instant or of
//!   none; that holds as well for a judged start that was given no instant and stands behind no interrupted
//!   start while a start of the cycle holds one of those two marks ([`late_marked`]). A settle record is read
//!   only behind an armed record of `late`: `settle` refuses every other start, so a settle record beside no
//!   such armed record changes no reading.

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
    Exercise, clean, end_status, in_host_time, last_start, opening as opened, ordinals,
    record_name, reserved, resolved,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{Book, Ledger, Line};
use super::super::cell::measure::{clock_us, inside, marked, tagged};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::pattern::{Act, Pattern};
use super::super::cell::rules::{
    Opening, admitted as cold_admitted, covered as invalidation_covers, follows, unwritten,
};
use super::super::cell::state;
use super::super::cell::tools::{Clock, Printed};
use super::super::cell::units::{Live, Stopped, Systemd, Units, ended};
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

/// A command's clock and its pause: the wait between two refills of its stream and between two reads or two
/// asks for the owner's record. The watcher of a fill and the fill's wait for that watcher's relay sleep on
/// the host's clock: the watcher runs on a thread of its own, which the command's pause does not cross. `reuse`
/// takes a clock and no pause: its limits are read from that clock, and its wait between two reads for the
/// answer to an ask sleeps on the host's clock.
pub(crate) type Timing<'t> = (
    &'t mut dyn FnMut() -> Option<u64>,
    &'t mut dyn FnMut(Duration),
);

/// `answer` publishes an ask for the owner of the start `at` names and waits for the record that states it, one
/// `pause` of `WATCH` between two reads. It reads the clock behind each read of the record, and takes a record
/// only where that reading lies inside the limit: an answer first read behind the limit is refused as one that
/// never came is.
///
/// # Errors
///
/// `answer` returns [`instants::ask`]'s error, the refusal of the owner's record, and an error where no record
/// that states the ask is read ahead of `limit_us`.
/// `answer` returns an error that names both sessions when a record states the ask under a session other than
/// `session`, the session of the start's open record.
pub(super) fn answer(
    at: At<'_>,
    session: u64,
    (clock, limit_us): Clock<'_>,
    pause: &mut dyn FnMut(Duration),
) -> Result<Record, String> {
    let (dir, base, ordinal) = at;
    let number = instants::ask(dir, base, ordinal)?;
    loop {
        let record = Record::read(dir, base, ordinal)?;
        let ahead = inside(clock(), limit_us);
        match record {
            Some(record) if record.ask == Some(number) && record.session != session => {
                return Err(format!(
                    "the record of start {ordinal} answers ask {number} under session {}, and the open record \
                     names session {session}",
                    record.session
                ));
            }
            Some(record) if ahead && record.ask == Some(number) => return Ok(record),
            _ if !ahead => {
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
/// and the first call error, paired with the value of `relayed` that [`Relay`] reads after the call returns.
/// [`Relay`] raises `sent` before it calls the connection. The fill's watcher raises `relayed` after it wrote
/// and flushed the `HELD` line and the `INSTANT` line, and the fill raises `lost` on the watcher's thread where
/// the watcher ended with an error, behind which no relay can follow.
pub(super) struct Noted<C> {
    call: RefCell<Option<C>>,
    under: RefCell<Option<(Pattern, Option<u64>)>>,
    acked: Cell<u64>,
    sent: AtomicBool,
    relayed: AtomicBool,
    pub(super) lost: AtomicBool,
    failed: RefCell<Option<(String, bool)>>,
}

impl<C> Noted<C> {
    /// A connected fill starts with zero acknowledged acts: `call` stands for `pattern` under `session`.
    pub(super) fn connected(call: C, pattern: Pattern, session: u64) -> Self {
        Self {
            call: RefCell::new(Some(call)),
            under: RefCell::new(Some((pattern, Some(session)))),
            acked: Cell::new(0),
            sent: AtomicBool::new(false),
            relayed: AtomicBool::new(false),
            lost: AtomicBool::new(false),
            failed: RefCell::new(None),
        }
    }

    /// The session of the open record that the fill connected under.
    fn session(&self) -> Result<u64, String> {
        let under = self.under.borrow();
        let (_, session) = under.as_ref().ok_or("the fill connected to no owner")?;
        session.ok_or_else(|| "the open record names no session".to_owned())
    }
}

/// `Relay` is the `Call` the standing fill sends through. Beside `streaming` it publishes the fill's one ask
/// behind the acknowledgment that `ask` counts, and stores the ask's number where the watcher reads it.
/// It counts an acknowledgment, and publishes that ask, only under the session the fill connected under: the
/// standing fill refuses a reply of another session behind the call, so such a reply is no act of the fill's
/// midpoint, and the fill then publishes no ask and relays no record for it.
///
/// The fill's stream sends refills through `Relay`. `Relay` sets [`Noted::sent`] before calling the connection,
/// so the flag is set while the first call awaits its reply. `Relay` records the first call error together with
/// the value of [`Noted::relayed`] read after the call returns.
struct Relay<'n, C> {
    noted: &'n Noted<C>,
    ask: Option<(At<'n>, u64, &'n AtomicU64)>,
}

impl<C: Call> Call for Relay<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let noted = self.noted;
        let mut held = noted.call.borrow_mut();
        let call = held.as_mut().ok_or("the fill holds no connection")?;
        noted.sent.store(true, Ordering::Release);
        let reply = call.call(request);
        let connected = noted.session().ok();
        match &reply {
            Ok(reply) if reply.replied == Replied::Acked && connected == Some(reply.session) => {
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
            Err(why) => {
                let behind = noted.relayed.load(Ordering::Acquire);
                let mut failed = noted.failed.borrow_mut();
                failed.get_or_insert_with(|| (why.clone(), behind));
            }
        }
        reply
    }
}

/// Whether `error` is the cell's channel's report of a call that ended with no reply or at its limit. The texts
/// are those of `cell/channel.rs`: of `sent` and `unchecked` for a channel that ended, of `broken` for one that
/// broke, and of `left` for a passed limit. Every other error of a call names a reply, a clock, or a failure of
/// the channel ahead of the call, whose cause the call's error does not state.
fn unanswered(error: &str) -> bool {
    let texts = [
        "the channel ended",
        "the owner did not answer inside the limit",
    ];
    texts.contains(&error) || error.starts_with("the channel: ")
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
/// `watched` relays a matching record only when `session` is `Some(record.session)`.
///
/// `watched` sets `relayed` only after both `tagged` calls succeed. It requires `sent` before reading a record
/// or writing either line.
/// It returns `Ok(false)` with no line written when `done` is raised while `sent` is unset: the fill was
/// refused ahead of its first request, whatever record stands for its start.
///
/// # Errors
///
/// `watched` returns the refusal of the owner's record and the failure of a line's write.
fn watched(
    (dir, base, ordinal): At<'_>,
    (instant, session): (Instant, Option<u64>),
    (asked, sent): (&AtomicU64, &AtomicBool),
    (done, relayed): (&AtomicBool, &AtomicBool),
    out: &mut impl Write,
) -> Result<bool, String> {
    loop {
        let last = done.load(Ordering::Acquire);
        let fits = |record: &Record| {
            let number = asked.load(Ordering::Acquire);
            let named = match instant.held() {
                true => record.instant == instant.word(),
                false => number != 0 && record.ask == Some(number),
            };
            named && Some(record.session) == session
        };
        let read = match sent.load(Ordering::Acquire) {
            true => Record::read(dir, base, ordinal)?.filter(fits),
            false => None,
        };
        if let Some(record) = read {
            let written = tagged(out, "HELD", instants::line(&record).trim_end())
                .and_then(|()| tagged(out, "INSTANT", instant.word()));
            return match written {
                Ok(()) => {
                    relayed.store(true, Ordering::Release);
                    Ok(true)
                }
                Err(error) => Err(format!("standard output: {:?}", error.kind())),
            };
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
/// version: `given.rounds` rounds with one `pause` of `given.pace_ms` between two refills and none behind the
/// last, until a call ends with no reply. It holds the ledger from its first refill to its return, so it sleeps
/// no pace with the ledger held behind a stream it sent whole. It samples [`Noted::lost`] ahead of the ledger,
/// ahead of each pause and ahead of each refill, behind that refill's pause, and begins no pause and no refill
/// behind a read that finds the flag raised: behind a watcher that ended with an error no relay follows, so
/// the stream's further refills would serve no instant, and a pace slept with the ledger held would serve none
/// either. The flag is sampled and not held: a refill whose read came ahead of the watcher's error is sent,
/// and keeps its row behind the owner's acknowledgment.
///
/// # Errors
///
/// Before the first refill, `streamed` checks that the reopened ledger contains exactly the pattern's acts in
/// order, each under the connected session. `streamed` returns an error on a mismatch, an error where a read
/// of [`Noted::lost`] finds the watcher's relay lost, and propagates errors from [`refill`].
pub(super) fn streamed<C: Call>(
    exercise: &Exercise,
    given: &Given,
    noted: &Noted<C>,
    pause: &mut dyn FnMut(Duration),
) -> Result<(), String> {
    let under = noted.under.borrow();
    let (pattern, _) = under.as_ref().ok_or("the fill connected to no owner")?;
    let session = noted.session()?;
    let relay = || match noted.lost.load(Ordering::Acquire) {
        true => Err(
            "the relay of the owner's record failed: the stream sends no further refill".to_owned(),
        ),
        false => Ok(()),
    };
    relay()?;
    let dir = exercise.base.state.as_path();
    let (ledger, mut book) =
        Book::open(dir, &exercise.header())?.ok_or("the ledger left its name behind the fill")?;
    let acts = pattern.steps().count();
    let whole = unwritten(pattern, &ledger).is_none()
        && ledger.lines.len() == acts
        && ledger.lines.iter().all(|line| line.session == session);
    if !whole {
        return Err(format!(
            "the ledger's rows are not the pattern's {acts} acts, each once in order under session {session}"
        ));
    }
    let (keys, mut call) = (filled(&ledger), Relay { noted, ask: None });
    if keys.is_empty() {
        return Ok(());
    }
    let pace = Duration::from_millis(given.pace_ms);
    let mut sent = false;
    for _ in 0..given.rounds {
        for row in &keys {
            if std::mem::replace(&mut sent, true) {
                relay()?;
                pause(pace);
            }
            relay()?;
            match refill(&mut call, &mut book, pattern, *row, session)? {
                Replied::Acked => {}
                replied => return Err(unacked_refill(row.0, &replied)),
            }
        }
    }
    Ok(())
}

/// `settled` asks for the owner's record, at most once in `ASK_AGAIN`, until it counts each of the `acked` acts
/// as owed. It waits by its `pause` alone: one of `ASK_AGAIN` between two asks, beside those of [`answer`].
/// Where less than `ASK_AGAIN` is left to the limit it waits that time and asks no more: the wait then ends at
/// the limit, and `settled` returns the error of the count that stands.
/// `settled` retries only if the clock still reads below `limit_us` after its pause.
pub(super) fn settled(
    at: At<'_>,
    (acked, session): (u64, u64),
    (clock, pause): Timing<'_>,
) -> Result<(), String> {
    let limit_us = window(clock, at.1.limit_s)?;
    loop {
        let record = answer(at, session, (&mut *clock, limit_us), &mut *pause)?;
        if (record.acked, record.owed) == (acked, acked) {
            return Ok(());
        }
        let left = clock().and_then(|now| limit_us.checked_sub(now));
        let mut ahead = left.is_some_and(|left| left > 0);
        if let Some(left) = left.filter(|_| ahead) {
            pause(ASK_AGAIN.min(Duration::from_micros(left)));
            ahead = inside(clock(), limit_us);
        }
        if !ahead {
            return Err(format!(
                "the owner's record counts {} of {acked} acknowledged acts as owed at the limit",
                record.owed
            ));
        }
    }
}

pub(crate) fn fill_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    let read = stated_as(var, caller).and_then(|exercise| Ok((exercise, Given::read(var)?)));
    match read {
        Ok((exercise, given)) => {
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            filling(&exercise, 0, &given, commands::remote, timing, &mut Printed)
        }
        Err(why) => usage(&why),
    }
}

/// `filling` sends the cycle's pattern through the standing fill and goes on as `given`'s instant says, under
/// its own hold of the state directory, which `owner` owns: it reads the cycle's records, asks, watches, settles
/// and streams in the directory that hold pins, whatever the configured path names later.
///
/// At a held instant a watcher relays the owner's record while the act in flight waits for its reply; the fill
/// sends nothing more, and its wait ends with the channel or at the limit. Beside `streaming` the fill asks for
/// the record behind the acknowledgment of half of the first fills, relays it once it stands and streams behind
/// the pattern's last act. With no instant it waits until the owner's record counts every acknowledged act as
/// owed. The watcher and the settlement take a record only under the session of the last start's open record.
/// Behind a pattern or a stream that it sent whole, a fill at a held instant or behind its published ask waits
/// for the relay to its limit; a streaming fill whose ask could not be published waits for no relay and sends
/// no stream, and a stream begins no refill and no pause behind a read that finds the watcher ended with an
/// error, while a refill whose read came ahead of that error is sent and keeps its row.
///
/// It exits 2 for a state directory it cannot hold, where the standing fill exits 2, where the start history,
/// the last start's armed record or its open record is refused, where `given` is not what the last start was
/// armed with, and where `given` holds a held instant and the last start stands behind an earlier start of the
/// cycle, which arms no hold. With an instant it exits 0 where the instant was relayed and the fill sent every
/// act or its call ended with no reply or at its limit, as [`unanswered`] reads the call's error, and 1
/// otherwise: also behind a relayed instant for another error of a call, such as a reply under another session
/// or a clock that cannot be read, and where the owner's record is refused or stands under another session, the
/// streaming ask could not be published, the relay's line cannot be written or the watcher ended in a panic.
/// It exits 1 as well where the system gives the watcher no thread: the fill then ends ahead of the standing
/// fill, connects to no owner and sends no act of the pattern.
/// The call's error is told on the error stream in the channel's own words, so a reader of the fill's output
/// tells a call that ended with no reply from one that ended at its limit. The two lines of standard output
/// alone are ordered, `HELD` and then `INSTANT`: the error stream's line can stand ahead of them, where the call
/// ends before the watcher's next read of the record.
/// A call error counts as an unanswered call only if [`Relay`] records the error while [`Noted::relayed`] is
/// set.
/// A fill that is refused ahead of its first request prints neither line.
/// With none it exits as the standing fill, and 1 at once where the clock cannot be read, where an ask cannot be
/// published and where the owner's record is refused or answers the ask under another session, and 1 at its
/// limit where no record answers the ask inside it or the acts are not owed.
/// `filling` exits 2 before connecting if the cycle already has a pattern record or if reading the workload or
/// that record returns an error. The pattern record marks an earlier fill of the cycle that connected: the
/// owner may count one more acknowledgment of that fill than the ledger holds rows.
/// Behind a start that was armed with `late` the owner holds at nothing and relays nothing, so the fill starts
/// no watcher and exits as one with no instant. Its `given` still states `late`, as the armed record does; the
/// fill reads no timeout, which the `start` and its owner alone take.
pub(crate) fn filling<C: Call>(
    exercise: &Exercise,
    owner: u32,
    given: &Given,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
    out: &mut (impl Write + Send),
) -> i32 {
    let system: Spawner = |scope, watcher| std::thread::Builder::new().spawn_scoped(scope, watcher);
    filling_with(exercise, owner, given, connect, (clock, pause), out, system)
}

/// `Spawner` starts the fill's watcher on a thread of the fill's scope, or returns the system's refusal.
type Spawner =
    for<'s> fn(
        &'s std::thread::Scope<'s, '_>,
        Box<dyn FnOnce() -> Result<bool, String> + Send + 's>,
    ) -> std::io::Result<std::thread::ScopedJoinHandle<'s, Result<bool, String>>>;

/// `filling_with` is [`filling`] with the spawner handed in: it calls `spawn` once, where the watcher starts.
pub(super) fn filling_with<C: Call>(
    exercise: &Exercise,
    owner: u32,
    given: &Given,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
    out: &mut (impl Write + Send),
    spawn: Spawner,
) -> i32 {
    let hold = {
        let mut inputs = vec![("WORKLOAD", exercise.workload.as_path())];
        if let Some((open, ledger)) = &exercise.peer {
            inputs.push(("PEER_OPEN", open.as_path()));
            inputs.push(("PEER_LEDGER", ledger.as_path()));
        }
        outside_state(&exercise.base.state, &inputs)
            .and_then(|()| commands::state_held(&exercise.base.state, owner))
    };
    let hold = match hold {
        Ok(hold) => hold,
        Err(why) => return usage(&why),
    };
    let mut pinned = exercise.clone();
    pinned.base.state = commands::pinned(&hold);
    let exercise = &pinned;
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
        sent: AtomicBool::new(false),
        relayed: AtomicBool::new(false),
        lost: AtomicBool::new(false),
        failed: RefCell::new(None),
    };
    let at: At<'_> = (dir, base, last);
    let instant = given.instant.filter(|instant| *instant != Instant::Late);
    let (asked, finished) = (AtomicU64::new(0), AtomicBool::new(false));
    let (asking, done) = (&asked, &finished);
    let (sent, flushed) = (&noted.sent, &noted.relayed);
    let unrelayed = &noted.lost;
    let half = (exercise.keys / 2).max(1);
    let ask = (given.instant == Some(Instant::Streaming)).then_some((at, half, asking));
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let session = match opened(dir, last, &any_launch) {
        Ok(open) => open.and_then(|(open, _)| open.session),
        Err(why) => return usage(&why),
    };
    let begun = exercise
        .snapshot()
        .and_then(|workload| commands::patterned(exercise, &workload));
    match begun {
        Ok((_, false)) => {}
        Ok((_, true)) => {
            return usage(
                "the cycle's pattern record stands: an earlier fill connected, and the owner may count one \
                 acknowledgment more than the ledger holds rows",
            );
        }
        Err(why) => return usage(&why),
    }
    let noting = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        let another = || {
            format!("another start than start {last} opened behind the read of its armed record")
        };
        let stands =
            || last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()));
        let armed = opened(dir, last, &any_launch)?.map(|(open, _)| open.session);
        if stands()? != last || armed != Some(opening.session) || opening.session != session {
            return Err(another());
        }
        let call = connect(exercise, pattern, opening)?;
        if stands()? != last {
            return Err(another());
        }
        *noted.call.borrow_mut() = Some(call);
        *noted.under.borrow_mut() = Some((pattern.clone(), opening.session));
        Ok(Relay { noted: &noted, ask })
    };
    let (standing, behind, relayed) = std::thread::scope(|threads| {
        let ended = Ended(done);
        let watcher = instant.map(|instant| {
            let (asks, ends) = ((asking, sent), (done, flushed));
            Box::new(move || {
                let relayed = watched(at, (instant, session), asks, ends, out);
                unrelayed.store(relayed.is_err(), Ordering::Release);
                relayed
            })
        });
        // A watcher that the system gave no thread ends the fill ahead of the standing fill, which sends the
        // pattern: the error stands in the slot of the relay, and the fill exits 1 behind it.
        let watcher = match watcher.map(|body| spawn(threads, body)).transpose() {
            Ok(watcher) => watcher,
            Err(error) => {
                let unstarted = format!("the fill's watcher: no thread: {:?}", error.kind());
                return (0, Ok(()), Err(unstarted));
            }
        };
        let standing = commands::filled(exercise, noting);
        let behind = match (standing, instant) {
            (0, None) => noted.session().and_then(|session| {
                let counted = (noted.acked.get(), session);
                settled(at, counted, (&mut *clock, &mut *pause))
            }),
            (0, Some(Instant::Streaming)) if asking.load(Ordering::Acquire) == 0 => {
                Err("the fill published no ask for the owner's record".to_owned())
            }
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
    drop(hold);
    let relayed = match relayed {
        Ok(relayed) => relayed,
        Err(why) => return failed(&why),
    };
    let cut =
        (noted.failed.borrow().as_ref()).is_some_and(|(why, behind)| *behind && unanswered(why));
    match (instant, standing, behind) {
        (None, 0, Err(why)) => failed(&why),
        (None, exit, _) => exit,
        (Some(_), 0, Ok(())) if relayed => 0,
        (Some(_), 0 | 1, behind) if relayed && cut => {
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

/// Whether `record` names a range that the watch of its start did not write: a watch takes the ranges of a fill
/// in flight only while it is armed with a held instant, and `instant` is what the start was armed with, `None`
/// for a start with no armed record. `check` refuses such a record of an interrupted start
/// ([`Interrupted::read`]), and `settle` refuses it of the start it runs behind, which was armed with `late`,
/// so the two commands agree on it.
pub(super) fn ranged_unheld(record: &Record, instant: Option<Instant>) -> bool {
    !record.ranges.is_empty() && !instant.is_some_and(Instant::held)
}

/// The start that a cycle's last start stands behind, the interrupted one: its session, what it was armed with,
/// the record its owner left, and, for `check` behind a start that was armed with `late`, the record of the
/// `settle` that ran behind it.
/// `reuse` reads no settle record, and behind any other start `check` reads none, so an exercise with no
/// `settle` step rests on none.
pub(super) struct Interrupted {
    pub(super) ordinal: u64,
    pub(super) session: Option<u64>,
    pub(super) armed: Option<Armed>,
    pub(super) record: Option<Record>,
    pub(super) settled: Option<Settled>,
}

impl Interrupted {
    /// `read` returns the start that `last` stands behind: the latest earlier start with an accepted open, where
    /// that start's own end record reads no clean stop.
    ///
    /// For the accepted open selected by [`instants::earlier`], `read` requires start and tenure records for the
    /// same ordinal.
    ///
    /// # Errors
    ///
    /// `read` returns the refusal of a record it reads, and an error for an owner's record of another session
    /// than the start's open names. It returns an error for a hold's record, one with no ask's number, that the
    /// watch of that start writes at no hold: of a start that holds no armed record, of a start whose armed
    /// record names another word than the hold's, `streaming` among them, and of a start that stands behind an
    /// earlier start, as [`instants::earlier`] finds one. Only an owner that was armed with a held instant holds,
    /// at that instant's word, its command lodges the armed record ahead of its tenure, and a tenure behind an
    /// earlier start arms no hold.
    ///
    /// A record that names a range, an answer's and a hold's alike, is a claim that the watch of its start was
    /// armed, as a hold's record is: the watch takes the ranges of a fill in flight only while it is armed. So
    /// `read` returns an error for such a record where its start holds no armed record with a held instant,
    /// where its start stands behind an earlier start, as for a hold's record, and where the record states no
    /// fill in flight. An answer to an ask stands with no armed record, since a fill with no instant asks, and
    /// names a range only where an armed watch could have written it. [`Interrupted::halved`] holds the third
    /// condition of the arming, the count of acknowledged acts, for a reader that has the count of keys.
    ///
    /// `read` adds the ordinal and accepted-open context to errors from `started`. It reads every record but
    /// the settle record, which [`Interrupted::with_settle`] reads for `check`.
    fn read(dir: &Path, base: &Base, last: u64) -> Result<Option<Self>, String> {
        use super::super::cell::exercise::{entered, started};
        let Some((ordinal, opening)) = instants::earlier(dir, base, last)? else {
            return Ok(None);
        };
        started(dir, ordinal, base)
            .map_err(|why| format!("start {ordinal} holds an accepted open record: {why}"))?;
        if !entered(dir, ordinal, base)? {
            return Err(format!(
                "start {ordinal} holds an accepted open record and no tenure record"
            ));
        }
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
        let armed = Armed::read(dir, base, ordinal)?;
        let name = record_name("instant", ordinal);
        let hold = record.as_ref().filter(|record| record.ask.is_none());
        if let Some(hold) = hold {
            let Some(armed) = &armed else {
                return Err(format!(
                    "{name} states a hold, and start {ordinal} holds no armed record"
                ));
            };
            if armed.instant.word() != hold.instant {
                return Err(format!(
                    "{name} states a hold at {}, and start {ordinal} was armed with {}",
                    hold.instant,
                    armed.instant.word()
                ));
            }
        }
        let ranged = record.as_ref().filter(|record| !record.ranges.is_empty());
        let instant = armed.as_ref().map(|armed| armed.instant);
        if (record.as_ref()).is_some_and(|record| ranged_unheld(record, instant)) {
            return Err(format!(
                "{name} names a range, and start {ordinal} holds no armed record of a held instant"
            ));
        }
        // A hold's record and a record that names a range each claim that the watch of the start was armed.
        let claim = match (hold, ranged) {
            (Some(_), _) => Some("states a hold"),
            (None, Some(_)) => Some("names a range"),
            (None, None) => None,
        };
        if let Some(claim) = claim
            && let Some((before, _)) = instants::earlier(dir, base, ordinal)?
        {
            return Err(format!(
                "{name} {claim}, and start {ordinal} stands behind start {before}, where a tenure arms no hold"
            ));
        }
        let filling = |record: &Record| {
            (record.in_flight.as_ref()).is_some_and(|flight| flight.op == Op::Fill.word())
        };
        if ranged.is_some_and(|record| !filling(record)) {
            return Err(format!(
                "{name} names a range and states no fill in flight, whose ranges alone a watch takes"
            ));
        }
        Ok(Some(Self {
            ordinal,
            session: opening.session,
            armed,
            record,
            settled: None,
        }))
    }

    /// `with_settle` reads for `check`, behind a start that was armed with `late`, the record of the `settle`
    /// that ran behind it. Behind every other start it reads none, so a settle record there is never read.
    ///
    /// # Errors
    ///
    /// `with_settle` returns the refusal of the settle record.
    fn with_settle(mut self, dir: &Path, base: &Base) -> Result<Self, String> {
        if self.instant() == Some(Instant::Late) {
            self.settled = Settled::read(dir, base, self.ordinal)?;
        }
        Ok(self)
    }

    /// `all` returns the interrupted starts of the cycle, oldest first, where `last` itself stands behind an
    /// interruption. Each accepted open with an ordinal in `2..last` for which `clean` returns `false`
    /// contributes the start that [`Interrupted::read`] finds behind it, if any. `all` places the start behind
    /// `last` at the end of the list.
    ///
    /// It resolves `last`'s own interruption first. Where `clean` returns `true` for `last`, or
    /// [`Interrupted::read`] returns `None` for `last`, `all` returns an empty list before reading an older
    /// interruption's records.
    ///
    /// Between its listing of the open records and its read of the first it runs the thread's
    /// [`instants::LISTED`] hook, which holds nothing unless a case installed one.
    ///
    /// # Errors
    ///
    /// `all` returns the failure of the listing, the refusal of a record it reads, and an error for an open
    /// record that the listing named and that is absent at its read: the list would then be a part of the
    /// cycle's interruptions. An open record that stands and reads refused is skipped.
    pub(super) fn all(
        dir: &Path,
        base: &Base,
        (last, opening): (u64, &Opening),
    ) -> Result<Vec<Self>, String> {
        if clean(dir, last, opening, base)? {
            return Ok(Vec::new());
        }
        let Some(latest) = Self::read(dir, base, last)? else {
            return Ok(Vec::new());
        };
        let any_launch = Base {
            launch: None,
            ..base.clone()
        };
        let mut interrupted: Vec<Self> = Vec::new();
        let unlisted = |error: std::io::Error| format!("the open records: {:?}", error.kind());
        let mut opens = ordinals(dir, "open").map_err(unlisted)?;
        opens.retain(|ordinal| (2..last).contains(ordinal));
        opens.sort_unstable();
        opens.dedup();
        instants::listed("interruptions");
        for ordinal in opens {
            let Some((accepted, _)) = opened(dir, ordinal, &any_launch)? else {
                return Err(format!(
                    "{} left its name behind the listing of the open records",
                    record_name("open", ordinal)
                ));
            };
            if accepted.open == Opened::Refused {
                continue;
            }
            if !clean(dir, ordinal, &accepted, base)? {
                interrupted.extend(Self::read(dir, base, ordinal)?);
            }
        }
        interrupted.push(latest);
        Ok(interrupted)
    }

    fn instant(&self) -> Option<Instant> {
        self.armed.as_ref().map(|armed| armed.instant)
    }

    /// `halved` holds the start's record to the count of acknowledged acts at which a watch over `keys` keys is
    /// armed, half of them, as [`instants::Watch::armed`] reads it: a hold's record and a record that names a
    /// range are each written by an armed watch alone, on a turn that counts no fewer acknowledged acts than
    /// the turn that armed it. `reuse` and `check` call it with their exercise's count of keys, which the
    /// owner's command hands its watch, for each interrupted start whose record they read.
    ///
    /// # Errors
    ///
    /// `halved` returns an error for a hold's record and for a record that names a range where the record
    /// counts fewer acknowledged acts than half of `keys`.
    fn halved(&self, keys: u64) -> Result<(), String> {
        let claims = |record: &&Record| record.ask.is_none() || !record.ranges.is_empty();
        let early = |record: &&Record| record.acked < keys / 2;
        match self.record.as_ref().filter(claims).filter(early) {
            None => Ok(()),
            Some(record) => Err(format!(
                "{} states a hold or names a range behind {} acknowledged acts, and a watch over {keys} keys \
                 is armed behind {}",
                record_name("instant", self.ordinal),
                record.acked,
                keys / 2
            )),
        }
    }

    /// The count of the ranges that the start's hold names: 0 for a start whose record is an answer to an ask,
    /// whatever range that answer names. The owner of the recovery adopts the ranges of a hold's record alone, as
    /// [`instants::Watch::of`] reads them, and its answers count those, so `reuse` and `check` count the same
    /// ranges: an answer is a snapshot of a tenure that served on, and its range is none for a reuse to cover.
    pub(super) fn ranges(&self) -> u64 {
        let hold = (self.record.as_ref()).filter(|record| record.ask.is_none());
        hold.map_or(0, |record| record.ranges.len() as u64)
    }
}

/// The record `cell-reuse.<ordinal>` of a `reuse` behind start `ordinal`: the interrupted start, the count of
/// keys read (those whose last ledger row is a fill), the count of hits with the pattern's exact bytes, the keys
/// whose hit held other bytes, the keys that missed, and the counts of the ranges that the interrupted start's
/// hold recorded, as [`Interrupted::ranges`] counts them, and of those the owner states covered. A `reuse`
/// behind a start that was armed with `late` also names the keys whose read the owner answered with an error
/// and those whose refill it answered with no acknowledgment, and counts in `acked` the refills the owner
/// acknowledged; the record of every other `reuse` holds none of the three members.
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

/// `stated` returns the number of ranges the owner reports as covered.
///
/// # Errors
///
/// `stated` returns an error if `reuse` is `None`, `Some(reuse.earlier) != tally.earlier`,
/// `reuse.ranges != tally.ranges`, or `reuse.covered > reuse.ranges`.
pub(super) fn stated(reuse: Option<instants::Reuse>, tally: &Reused) -> Result<u64, String> {
    let Some(reuse) = reuse else {
        return Err("the owner's answer states nothing of an earlier start's ranges".to_owned());
    };
    if Some(reuse.earlier) != tally.earlier || reuse.ranges != tally.ranges {
        return Err(format!(
            "the owner's answer states {} ranges of start {}, and the reuse reads {} ranges of start {:?}",
            reuse.ranges, reuse.earlier, tally.ranges, tally.earlier
        ));
    }
    if reuse.covered > reuse.ranges {
        return Err(format!(
            "the owner's answer states {} of {} ranges covered",
            reuse.covered, reuse.ranges
        ));
    }
    Ok(reuse.covered)
}

/// `tried` reads each of `keys` once in order, leaves a key that misses as it is and refills a key whose hit holds
/// the pattern's bytes at its row's version. It ends at the first hit with other bytes. With `covering` it asks
/// the owner behind each refill, each ask with a limit of its own read from `covering`'s clock and a wait on the
/// host's clock between two reads for its answer, and ends once the owner states every range covered. With
/// `late` it takes each answer as it comes: a read that the owner answers with an error and a refill that it
/// answers under the open record's session with an error or a refusal are noted, take no ledger row and do not
/// end the pass. The owner of a tenure that was given `late` answers a read that failed its integrity check as
/// a hit with no bytes, and no such read with an error, so the pass ends at it as at every hit with other bytes.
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
            let record = answer(
                *at,
                session,
                (&mut **clock, limit_us),
                &mut std::thread::sleep,
            )?;
            tally.covered = stated(record.reuse, tally)?;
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
/// A cycle runs `reuse` at most once behind one start. `check` places a session's ledger rows against its
/// owner's count of acknowledged acts by position, so the rows of a second `reuse` behind a row that a kill cost
/// the first could be bound to the wrong keys; no rule of `check` tells such a cycle, and the exercises hold to
/// the one run by their own rule.
///
/// Ahead of its connection it reads the reuse record that stands for the last start. Where that record is the
/// interrupted start's own, as [`admitted`] reads it, and names a hit with other bytes, `reusing` leaves the
/// record as it stands, sends nothing, appends no row and exits 0: the observation is made, and a second pass
/// would replace the record that `check` fails the cycle on. It exits 2 where that record does not read as a
/// reuse record of the last start. A record that reads and that [`admitted`] refuses is taken as absent: the
/// pass runs, and its tally is published over that record. A record of a last start that stands behind no
/// interrupted start is taken so whatever it names, a hit with other bytes that `check` fails the cycle on
/// among them: there the one run behind one start alone keeps the record.
///
/// It asks the owner for the covered ranges only where the interrupted start's record is a hold's and names a
/// range, as [`Interrupted::ranges`] counts them; else it tries each key once, also behind an answer that names
/// a range, of which the recovery's owner adopts none. Behind a last start that was armed with `late` it goes
/// on past a read that the owner answers with an error and past a refill that it answers with no
/// acknowledgment under the open record's session, names those keys in its record and counts the refills the
/// owner acknowledged; neither answer is then a cause of an exit of 1. It exits 2 for a state directory it cannot
/// hold and for a refused input or record of the cycle: behind a serving owner also for an absent pattern
/// record, a ledger that cannot be opened, a ledger whose rows are not the pattern's acts and refills of them,
/// a ledger that holds a row under a session above the last open's, and a ledger that holds a row under a
/// session that no accepted open of the cycle up to the last start names, as [`accepted_opens`] lists them and
/// [`unbound`] reads the rows. It exits 0 once every recorded range is
/// covered, behind its one pass with none to cover, and behind a hit with other bytes, which it names and its
/// record holds for `check` to fail the cycle on. It exits 1 for what it could not judge: a last start whose
/// open was refused, whose owner has ended or whose end record is refused, each decided ahead of an absent
/// pattern record and the ledger, while a pattern record that stands and is refused exits 2 ahead of them; a
/// later start that stands where `reusing` reads the last start again, ahead of its dial and behind it; a
/// cycle with no ledger; a range that stays uncovered behind the pass; an owner that
/// refuses, answers a refill with no acknowledgment or answers under another session than the open record's;
/// an ask that cannot be published or that no record answers inside its limit; a clock that cannot be read; an
/// owner's record that is refused; an answer that [`stated`] refuses; or a channel, an append to the ledger or
/// a publication of the record that fails.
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
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let (last, opening) = last_open(exercise, &workload)?;
        clean(dir, last, &opening, base)?;
        let (_, stands) = commands::patterned(exercise, &workload)?;
        let interrupted = Interrupted::read(dir, base, last)?;
        if let Some(interrupted) = &interrupted {
            interrupted.halved(exercise.keys)?;
        }
        let armed = Armed::read(dir, base, last)?;
        let late = armed.is_some_and(|armed| armed.instant == Instant::Late);
        Ok((pattern, (last, late), opening, interrupted, stands))
    });
    let (pattern, (last, late), opening, interrupted, stands) = match taken {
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
    let ledger = match stands {
        true => Book::open(dir, &exercise.header()),
        false => {
            Err("the cycle holds no pattern record: reuse refills what a fill wrote".to_owned())
        }
    };
    let ledger = ledger.and_then(|ledger| {
        if let Some((ledger, _)) = &ledger
            && !follows(&pattern, ledger)
        {
            return Err(
                "the ledger's rows are not the pattern's acts and refills of them".to_owned(),
            );
        }
        // Before connecting, reuse requires every ledger line's session to be at or below the opening session.
        if let Some((ledger, _)) = &ledger
            && let Some(line) = ledger.lines.iter().find(|line| line.session > session)
        {
            return Err(format!(
                "the ledger holds a row under session {}, above session {session} of start {last}'s open",
                line.session
            ));
        }
        // Each row's session is also an accepted open's: the sender labels a row with the session it connected
        // under, so a row under any other session is no row of a command of the cycle.
        if let Some((ledger, _)) = &ledger
            && let Some(why) = unbound(ledger, &accepted_opens(dir, base, last)?)
        {
            return Err(why);
        }
        Ok(ledger)
    });
    let ledger = match ledger {
        Ok(ledger) => ledger,
        Err(why) => return usage(&why),
    };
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
    let standing: Option<Reused> = match recorded(dir, "reuse", last, base) {
        Ok(standing) => standing,
        Err(why) => return usage(&why),
    };
    let met = (interrupted.as_ref())
        .and_then(|interrupted| admitted(interrupted, standing.as_ref()).ok().flatten())
        .and_then(|standing| standing.other.first());
    if let Some(key) = met {
        told(format_args!(
            "the reuse record of start {last} holds the hit of key {key} with other bytes: it stays as it stands"
        ));
        return 0;
    }
    let held = (interrupted.as_ref())
        .is_some_and(|interrupted| interrupted.instant().is_some_and(Instant::held));
    // The last start is read again ahead of the dial and behind it: a later start that stands at one of the two
    // reads ends the pass ahead of its first request; neither read tells a start that opens behind the second
    // one.
    let another = || match last_start(dir) {
        Ok(stands) if stands == last => Ok(()),
        Ok(_) => Err(format!(
            "another start than start {last} opened behind the read of its records"
        )),
        Err(error) => Err(format!("the state directory: {:?}", error.kind())),
    };
    let dialed = another().and_then(|()| connect(exercise, &pattern, &opening));
    let passed = dialed.and_then(|mut call| {
        another()?;
        let at: At<'_> = (dir, base, last);
        let covering = (held && tally.ranges > 0).then_some((at, &mut *clock));
        let keys = filled(&ledger);
        let over = (&pattern, keys.as_slice(), session);
        tried((&mut call, &mut book), over, &mut tally, late, covering)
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

/// The keys the standing check read, those of them whose first answer was a miss, the session of its first
/// reply, and whether the open it connected behind was refused, so that the owner it reads is an adopted one;
/// and, for a cycle behind `late` whose scan does not finish, the keys whose hit the owner's integrity check
/// refused or whose bytes are the pattern's at no version the pattern fills the key with, for each other hit
/// under the open record's session the version whose bytes it holds, and the key of the
/// first read that ended with an error, a refusal or no reply, at which a standing scan ends. For the one
/// standing exit of 1 that is judged no further, the one behind a scan that finished, it holds what such a scan
/// shows: the count of the pattern's keys, once a connection was made, the keys that a request named and that
/// the standing check owes a read of, whether that check sent a refill, and whether no owner listened behind a
/// refused open, where that check makes no request.
#[derive(Default)]
pub(super) struct Reads {
    read: BTreeSet<u64>,
    pub(super) missed: BTreeSet<u64>,
    pub(super) session: Option<u64>,
    pub(super) adopted: bool,
    other: BTreeSet<u64>,
    versions: BTreeMap<u64, u64>,
    ended_at: Option<u64>,
    keys: Option<u64>,
    owed: BTreeSet<u64>,
    refilled: bool,
    silent: bool,
}

impl Reads {
    /// Whether the tap saw what a standing scan that finished shows: a connection, a read of each key of the
    /// pattern, and no key that a request named and that the standing check owes a read of. That check owes
    /// a read of a key behind a read of it that ended with no reply or with an answer it does not take, which
    /// is any but a hit or a miss under the session it pins, and behind a refill, which it follows with a read
    /// of the refilled key. Behind a refused open that no owner listens behind, the standing check makes no
    /// request, and its scan is finished as it begins. A scan that ended ahead of its first request, at a
    /// connection that failed among them, read no key, and is not one that finished.
    fn scanned(&self) -> bool {
        let whole = self.keys == Some(self.read.len() as u64);
        self.silent || (whole && self.owed.is_empty())
    }
}

/// `Tap` is the `Call` the standing check reads through. It hands each request to its connection and returns
/// the reply unchanged, and notes the key of each read whose first answer is a miss, of each hit with other
/// bytes that came under `session`, the open record's, the version of each other hit that came under it,
/// the key of the first read that ended with no answer, and what a scan that finished shows
/// ([`Reads::scanned`]). `pinned` is the session the standing check holds each answer to a read to: the open
/// record's, and none behind a refused open.
/// `fills` holds, for each key, the versions the pattern fills it with: the ledger's rows name no other.
struct Tap<'n, C> {
    call: C,
    reads: &'n RefCell<Reads>,
    pattern: Pattern,
    session: Option<u64>,
    pinned: Option<u64>,
    fills: BTreeMap<u64, Vec<u64>>,
}

impl<'n, C> Tap<'n, C> {
    fn over(call: C, reads: &'n RefCell<Reads>, (pattern, opening): (&Pattern, &Opening)) -> Self {
        let mut fills: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for act in pattern.steps().filter(|act| act.op == Op::Fill) {
            fills.entry(act.key).or_default().push(act.version);
        }
        reads.borrow_mut().keys = Some(pattern.keys);
        Self {
            call,
            reads,
            pattern: pattern.clone(),
            session: opening.session,
            pinned: (opening.session).filter(|_| opening.open != Opened::Refused),
            fills,
        }
    }

    /// What the hit of `key` holds, for a reply that is a hit. `Err` is a hit with other bytes: the owner judged
    /// it an error, or its bytes are the pattern's at neither the version the reply states nor, for a reply that
    /// states version 0, one the pattern fills the key with. `Ok` is the version whose bytes the hit holds: the
    /// stated one or, for version 0, the one that [`resolved`] finds among the versions the pattern fills the
    /// key with, as the standing check resolves it. Whether the ledger issued that version, and no later one of
    /// the key, is [`unfinished`]'s to read. `None` is a reply that is no hit, and a hit whose bytes equal two
    /// versions, at which the standing check ends its scan with an error.
    fn held(&self, key: u64, replied: &Replied) -> Option<Result<u64, ()>> {
        let Replied::Hit {
            version,
            bytes,
            judged_error,
            ..
        } = replied
        else {
            return None;
        };
        if *judged_error {
            return Some(Err(()));
        }
        match *version {
            0 => {
                let fills = self.fills.get(&key).map_or(&[][..], Vec::as_slice);
                // `resolved` reads 0 for bytes that equal no version.
                match resolved(&self.pattern, fills, key, bytes).ok()? {
                    0 => Some(Err(())),
                    version => Some(Ok(version)),
                }
            }
            stated if self.pattern.intact(key, stated, bytes) => Some(Ok(stated)),
            _ => Some(Err(())),
        }
    }
}

impl<C: Call> Call for Tap<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let read = request.op == Op::Get;
        // The standing check sends a fill only as the refill of a key whose read missed.
        let refill = request.op == Op::Fill;
        let reply = match self.call.call(request) {
            Ok(reply) => reply,
            Err(why) => {
                let mut reads = self.reads.borrow_mut();
                if read {
                    reads.ended_at.get_or_insert(request.key);
                }
                reads.refilled |= refill;
                reads.owed.insert(request.key);
                return Err(why);
            }
        };
        let mut reads = self.reads.borrow_mut();
        reads.session.get_or_insert(reply.session);
        let first = read && reads.read.insert(request.key);
        if first && reply.replied == Replied::Miss {
            reads.missed.insert(request.key);
        }
        let own = Some(reply.session) == self.session;
        match self
            .held(request.key, &reply.replied)
            .filter(|_| read && own)
        {
            Some(Ok(version)) => {
                reads.versions.insert(request.key, version);
            }
            Some(Err(())) => {
                reads.other.insert(request.key);
            }
            None => {}
        }
        if read && matches!(reply.replied, Replied::Error | Replied::Refused) {
            reads.ended_at.get_or_insert(request.key);
        }
        reads.refilled |= refill;
        // The standing check takes a hit or a miss in answer to a read, under the session it pins. It owes a
        // read of the key behind every other answer, at which its scan ends, and behind a refill, which it
        // follows with a read of the refilled key.
        let pinned = self.pinned.is_none_or(|session| session == reply.session);
        let taken = read && pinned && matches!(reply.replied, Replied::Hit { .. } | Replied::Miss);
        match taken {
            true => reads.owed.remove(&request.key),
            false => reads.owed.insert(request.key),
        };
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
/// that agrees with itself is read as the owner's. It returns `None` for a start that was armed with another
/// instant or with none: for such a cycle [`ruled`] asks [`unreached`] for the instant's precondition among its
/// rules on the records, and holds the two counts of missed fills and the judgments apart from it.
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

/// `written` holds a reuse record's counts to those a `reuse` writes. [`tried`] counts a key as read ahead of its
/// answer and then as a miss or as a hit with exact bytes, ends at the first hit with other bytes, which it
/// counts in neither, and takes the owner's count of covered ranges only behind a refill, which follows a hit
/// with exact bytes. So the record names at most one key with other bytes; its count of keys read is the misses
/// and the exact hits and one more beside such a key; with no such key it is that sum, or one more where the
/// reuse ended on a read's own error; and it states a range covered only beside an exact hit. A pass with ranges
/// to cover ends at the refill behind which the owner states the last of them covered, so it meets no hit with
/// other bytes and no read's error behind that refill, and a pass that ended at either had a range left: a
/// record that states every one of a positive count of ranges covered names no key with other bytes and counts
/// no read beyond its exact hits and misses.
///
/// A `reuse` behind a start that was armed with `late` counts the refills the owner acknowledged in `acked`, and
/// it alone goes on past a read that the owner answered with an error, which it names in `unanswered` and
/// counts as a key read that is neither a hit nor a miss, and past a refill answered with no acknowledgment,
/// which it names in `unacked`. So for a record that holds `acked` the count of keys read is the exact hits,
/// the misses and the unanswered reads, or one more beside a key with other bytes or a read's own error; and a
/// record that holds no `acked` names no unanswered read and no unacknowledged refill. For a record whose three
/// late members read nothing the sums are those of the paragraph above.
///
/// Each hit with exact bytes takes one refill, which the owner acknowledges or leaves with no acknowledgment.
/// So for a record that holds `acked`, that count and the keys of `unacked` number the exact hits. They number
/// one fewer only where the pass ended at a refill's own error, behind its last exact hit: such a record names
/// no key with other bytes, counts no key read beyond its exact hits, misses and unanswered reads, and does
/// not state every one of a positive count of ranges covered. The sum is a consistency of the tally: it names
/// no extent that a refill covered. A pass takes the owner's count of covered ranges only behind a refill that
/// the owner acknowledged, so such a record states a range covered only beside an acknowledged refill.
///
/// # Errors
///
/// `written` returns an error that states the counts for a record outside those, a sum that passes `u64`
/// included.
fn written(reused: &Reused) -> Result<(), String> {
    let (exact, missed, other) = (reused.exact, reused.missed.len(), reused.other.len());
    let (unanswered, unacked) = (reused.unanswered.len(), reused.unacked.len());
    if reused.acked.is_none() && (unanswered > 0 || unacked > 0) {
        return Err(format!(
            "the reuse record names {unanswered} reads left unanswered and {unacked} refills left \
             unacknowledged and counts no acknowledged refill, which no reuse writes: its start was not \
             armed with late"
        ));
    }
    let judged = exact
        .checked_add(missed as u64)
        .and_then(|judged| judged.checked_add(unanswered as u64));
    let ended = judged.and_then(|judged| judged.checked_add(1));
    let counted = match other {
        0 => judged == Some(reused.read) || ended == Some(reused.read),
        1 => ended == Some(reused.read),
        _ => false,
    };
    if !counted {
        return Err(format!(
            "the reuse record counts {} keys read beside {exact} hits with exact bytes, {missed} misses and \
             {other} hits with other bytes, which no reuse writes",
            reused.read
        ));
    }
    if reused.covered > 0 && exact == 0 {
        return Err(format!(
            "the reuse record states {} ranges covered behind no hit with exact bytes, which no reuse writes",
            reused.covered
        ));
    }
    let whole = reused.ranges > 0 && reused.covered >= reused.ranges;
    if whole && (other > 0 || judged != Some(reused.read)) {
        return Err(format!(
            "the reuse record states each of its {} ranges covered beside {other} hits with other bytes and \
             {} keys read over {exact} hits with exact bytes and {missed} misses, which no reuse writes: a \
             pass ends at the refill that covers its last range",
            reused.ranges, reused.read
        ));
    }
    if let Some(acked) = reused.acked {
        let refilled = acked.checked_add(unacked as u64);
        let ended_at_a_refill = other == 0
            && judged == Some(reused.read)
            && !whole
            && refilled.and_then(|refilled| refilled.checked_add(1)) == Some(exact);
        if refilled != Some(exact) && !ended_at_a_refill {
            return Err(format!(
                "the reuse record counts {acked} refills acknowledged and {unacked} left unacknowledged \
                 beside {exact} hits with exact bytes, which no reuse writes"
            ));
        }
        if reused.covered > 0 && acked == 0 {
            return Err(format!(
                "the reuse record states {} ranges covered beside no refill acknowledged, which no reuse \
                 writes",
                reused.covered
            ));
        }
    }
    Ok(())
}

/// `admitted` accepts `None` and returns `Ok(reused)` on success.
///
/// # Errors
///
/// `admitted` returns an error if `reused.earlier != Some(interrupted.ordinal)`,
/// `reused.ranges != interrupted.ranges()`, or `reused.covered > reused.ranges`, and [`written`]'s error for
/// counts that no `reuse` writes.
pub(super) fn admitted<'r>(
    interrupted: &Interrupted,
    reused: Option<&'r Reused>,
) -> Result<Option<&'r Reused>, String> {
    let Some(reused) = reused else {
        return Ok(None);
    };
    let start = interrupted.ordinal;
    if reused.earlier != Some(start) {
        return Err(format!(
            "the reuse record names start {:?} as the interrupted one, and that start is start {start}",
            reused.earlier
        ));
    }
    if reused.ranges != interrupted.ranges() {
        return Err(format!(
            "the reuse record counts {} ranges, and the record of start {start} names {}",
            reused.ranges,
            interrupted.ranges()
        ));
    }
    if reused.covered > reused.ranges {
        return Err(format!(
            "the reuse record states {} of {} ranges covered",
            reused.covered, reused.ranges
        ));
    }
    written(reused)?;
    Ok(Some(reused))
}

/// `covered` returns `reused.covered` if [`admitted`] admits `reused`, and 0 otherwise.
fn covered(interrupted: &Interrupted, reused: Option<&Reused>) -> u64 {
    let admitted = admitted(interrupted, reused).ok().flatten();
    admitted.map_or(0, |reused| reused.covered)
}

/// The shape of a cycle's stream: the count of the pattern's acts, behind which the stream's refills follow in
/// the ledger, the count of keys that one round of the stream refills, and the count of the pattern's acts that
/// stand in the ledger, as its first rows and in the pattern's order.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stream {
    pub(super) acts: u64,
    pub(super) refilled: u64,
    pub(super) written: u64,
}

/// `unreached` names why a cycle behind `interrupted` is no result, where it is none: the start was armed with an
/// instant and its owner left no record; the instant is a held one and the record names another word or 0
/// device operations of the instant's kind; the instant is `streaming` and the record does not read asked with
/// an ask's number, a number that is not held to the fill's own ask; the reuse
/// record covers fewer ranges than the record names and names no hit with other bytes, at which
/// a reuse ends; or the instant is `streaming` and the interrupted session's rows behind the stream's `acts`
/// number the stream's rounds times its `refilled` keys, so the kill interrupted no refill. Behind `late` the
/// reasons are those of [`late::unreached`]: the ones [`unrecorded`] names, and behind them the precondition of
/// the cycle's form. [`ruled`] places them in the order of its late branch, with the rule on the cycle's last
/// `reuse`, [`unfilled`]. A start whose owner's record holds the counts that only a start with `late` has its
/// owner keep, and which left no armed record or one of another instant, is no result either: the cycle's
/// records do not agree on what it was armed with.
pub(super) fn unreached(
    interrupted: &Interrupted,
    reused: Option<&Reused>,
    Stream { acts, refilled, .. }: Stream,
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
    if !instant.held() && (record.instant != instants::ASKED || record.ask.is_none()) {
        return Some(format!(
            "the record of start {start} is no answer to an ask with its number: it reads {}",
            record.instant
        ));
    }
    if record.outstanding.of_kind(instant) == Some(0) {
        return Some(format!(
            "the record of start {start} names 0 device operations outstanding at {word}"
        ));
    }
    let ranges = interrupted.ranges();
    // Only reuse records that `admitted` accepts can contribute coverage or a hit with other bytes.
    let reused = admitted(interrupted, reused).ok().flatten();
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
/// `sessions` names each session of the cycle whose rows bind a recovery, with the count of its first rows that
/// bind as fills: an interrupted session with its `owed`, and a session whose tenure ended in a clean stop with
/// `u64::MAX`, every row. A row of such a session binds a recovery where it is a fill among that many first rows
/// of its session, or an invalidation at any place: the journal's persisted prefix bounds what a recovery owes
/// of an interrupted session's fill, a clean stop settles every act that its owner acknowledged, and the store
/// holds an acknowledged invalidation. The rows bind in the ledger's order. A miss fails where the key's last
/// binding row is a fill, in whichever of those sessions it lies. It passes where that row is an invalidation
/// and where the key has no binding row.
///
/// `flight` names the first act of the pattern that has no ledger row, where that act is an invalidation and
/// [`in_flight`] does not rule it out: the count of the pattern's rows in the ledger, and the key. The rule
/// proves neither that the fill sent it nor that the owner took it; the owner may have applied it, or may have
/// acknowledged it with its row lost to the kill, so it binds as an invalidation behind those rows. It excuses
/// a miss of its key and forbids no hit.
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

/// `late_marked` names the first mark of `late` that a start of the cycle at or below `last` holds: an armed
/// record that names `late`, or an owner's record that keeps the counts of `late`. [`judged`] asks it for a
/// last start that stands behind no interrupted start and was given no instant: such a cycle is graded by no
/// rule of the late completion, so a mark of `late` in it is evidence that does not agree, and the cycle is no
/// result. It reads no settle record: `settle` refuses a start that was not armed with `late`, and behind such
/// a start no command reads one.
///
/// It lists the armed records and the owner's records of the directory and reads those at or below `last`, by
/// rising ordinal, so the first mark it names is the lowest start's and its cost follows the directory's
/// entries, whatever the ordinal of the last start.
///
/// # Errors
///
/// `late_marked` returns the failure of either listing, the refusal of a record it reads, and an error for a
/// record that a listing named and that is absent at its read: the mark of such a start is unread.
pub(super) fn late_marked(dir: &Path, base: &Base, last: u64) -> Result<Option<String>, String> {
    let listed = |kind: &str| {
        let unlisted = |error: std::io::Error| format!("the {kind} records: {:?}", error.kind());
        let found = ordinals(dir, kind).map_err(unlisted)?;
        let below = found.into_iter().filter(|start| *start <= last);
        Ok::<BTreeSet<u64>, String>(below.collect())
    };
    let (arms, records) = (listed("armed")?, listed("instant")?);
    let left = |kind: &str, start: u64| {
        format!(
            "{} left its name behind the listing of the {kind} records",
            record_name(kind, start)
        )
    };
    for &start in arms.union(&records) {
        let armed = Armed::read(dir, base, start)?;
        let record = Record::read(dir, base, start)?;
        if armed.is_none() && arms.contains(&start) {
            return Err(left("armed", start));
        }
        if record.is_none() && records.contains(&start) {
            return Err(left("instant", start));
        }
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

/// `unfinished` judges a cycle behind `late` whose standing check ended ahead of its report, whatever end it
/// took, a read with no answer and a refill of its own with no acknowledgment among them, so
/// that it exited 1, printed no `RESULT` and wrote no report: a hit with other bytes that was read ahead of
/// that end fails the cycle, as the first
/// point of the late order of [`ruled`] has it. `tapped` holds the keys of such hits that the standing check
/// read through its [`Tap`], the version of each other hit it read under the open record's session, and the
/// key of the read its scan ended at. `unfinished` holds each of those other hits to the standing check's
/// rule on a hit's bytes, against the ledger as it reopens it in the pinned directory: the ledger holds a fill
/// of the key at the hit's version, or lacks that fill as the first act of the pattern it does not hold, and it
/// holds no later fill of the key. A hit that fails it, the intact bytes of a version that a later fill
/// superseded among them, is a hit with other bytes. For an exercise with a peer the standing rule also
/// credits a version that the former owner's ledger issued, and `unfinished` holds no hit of such a cycle to
/// that rule. It holds each of those hits to the standing check's rule on an invalidated key as well, by that
/// check's own predicate: a hit at a version that the ledger's last invalidation of its key covers is a served
/// removal, and it fails the cycle with `check:2` where no hit fails the rule on a hit's bytes. A ledger that
/// cannot be reopened is told and proves no such
/// hit. [`changed`] reads whether a reuse
/// record of the cycle that is its start's own names a hit that a `reuse` read. A reuse record whose evidence
/// [`changed`] could not read is told and proves no hit here. [`checking`] asks it behind every standing exit
/// of 1 but one, the failed publication of the standing report, which follows a scan that finished
/// ([`unpublished`]): behind that one, and behind a standing exit of 2, which is that check's refusal of the
/// state
/// directory or of an input, it is not asked and nothing more is written.
///
/// Where the tap names a key or a reuse record such a hit, or a hit fails the rule on an invalidated key,
/// `unfinished` publishes a report
/// `cell-check.<ordinal>` of its own, whose `scan` reads `unfinished`, which names the keys of the hits with
/// other bytes that the scan read in `other` and the keys of the hits at an invalidated version in
/// `invalidated`,
/// states in `reuse_other` whether a reuse record names such a hit and, in `scan_ended_at`, the key of the read
/// that got no answer, which reads null where the scan ended at another end, and returns the `RESULT` object,
/// which
/// reads `ok` false and `check:1`, or `check:2` where a served removal alone fails the cycle, with the `CLOCK`
/// text, which names no source since no hit was timed. It returns `None` for a cycle with no
/// such hit and for one whose interrupted start was not armed with `late`: such a check ends as the standing
/// check ended, with no result. The interrupted start is the latest earlier start with an accepted open, as
/// [`instants::earlier`] finds it, whose end record reads no clean stop, and its armed record alone tells
/// what it was armed with. `unfinished` reads no owner's record of that start and no other record of the
/// start history: a record of it that [`Interrupted::read`] refuses, for its session or for what it claims of
/// a hold or a range, and a start, tenure, ready or took record that the cell's reading of a clean stop
/// refuses, hide no hit that the tap read. A reuse record still names a hit only as [`changed`] admits it
/// against those records.
///
/// `start` is the last start that [`checking`] sampled ahead of the standing check, the one the tap's reads
/// are of. `unfinished` judges that start alone: where the cycle's last start, read again, is another one, or
/// answered under another session than its accepted open names (behind a refused open the standing check
/// adopts an owner, whose session is not compared), it returns an error ahead of every write, so one start's
/// reads give no `RESULT` and no report under another start.
///
/// # Errors
///
/// `unfinished` returns the refusal of a record it reads and of the report's publication, an error for a
/// last start that is another than `start`, and an error that names both sessions for replies that came under
/// another session than that start's accepted open.
fn unfinished(
    exercise: &Exercise,
    start: u64,
    tapped: &Reads,
    seen: &Seen,
) -> Result<Option<(Value, String)>, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let workload = exercise.snapshot()?;
    let (last, opening) = last_open(exercise, &workload)?;
    if last != start {
        return Err(format!(
            "start {last} is another start than start {start}, which the standing check read"
        ));
    }
    let accepted = matches!(opening.open, Opened::Warm | Opened::Cold);
    if accepted && tapped.session.is_some() && tapped.session != opening.session {
        return Err(format!(
            "the standing check read start {start} under session {:?}, and its accepted open names {:?}",
            tapped.session, opening.session
        ));
    }
    // The cycle is one behind `late` by the start that the last start stands behind and that start's armed
    // record alone: no refusal of its owner's record, and none of another record of the start history, hides a
    // hit that the tap read.
    let late = match instants::earlier(dir, base, last)? {
        Some((earlier, _)) if end_status(dir, earlier, base)? != Some(0) => {
            let armed = Armed::read(dir, base, earlier)?;
            armed.is_some_and(|armed| armed.instant == Instant::Late)
        }
        _ => false,
    };
    if !late {
        return Ok(None);
    }
    let recorded = match changed(dir, base, (last, exercise.keys)) {
        Ok(recorded) => recorded,
        Err(why) => {
            told(format_args!("{why}"));
            false
        }
    };
    // The standing check's first two rules over each hit the tap read with the bytes of a version. Rule 1: the
    // ledger holds a fill of the key at that version, or lacks that fill as the first act of the pattern it
    // does not hold, and holds no later fill of the key. Rule 2, by the standing check's own predicate: the
    // ledger's last invalidation of the key does not cover the version.
    let held = || -> Result<(Vec<u64>, Vec<u64>), String> {
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let ledger = Book::open(dir, &exercise.header())?.map(|(ledger, _)| ledger);
        let ledger = ledger.ok_or("the cycle holds no ledger")?;
        let next = unwritten(&pattern, &ledger);
        let superseded = |key: u64, version: u64| {
            let filled = |line: &&Line| line.key == key && line.op == Op::Fill;
            let fills = || ledger.lines.iter().filter(filled);
            let last = fills().next_back().map_or(0, |line| line.version);
            let owed = Act {
                op: Op::Fill,
                key,
                version,
            };
            let issued = fills().any(|line| line.version == version) || next == Some(owed);
            !(issued && version >= last)
        };
        let invalidated = |key: u64, version: u64| {
            let own: Vec<&Line> = ledger.lines.iter().filter(|line| line.key == key).collect();
            invalidation_covers(&own, version)
        };
        // Behind a peer the standing rule on a hit's bytes also credits a version that the former's ledger
        // issued, which is not read here: no hit of such a cycle is held to that rule.
        let lone = exercise.peer.is_none();
        let hits = || {
            tapped
                .versions
                .iter()
                .map(|(&key, &version)| (key, version))
        };
        let first = hits().filter(|&(key, version)| lone && superseded(key, version));
        let second = hits().filter(|&(key, version)| invalidated(key, version));
        Ok((
            first.map(|(key, _)| key).collect(),
            second.map(|(key, _)| key).collect(),
        ))
    };
    let mut other = tapped.other.clone();
    let removed = match held() {
        Ok((superseded, removed)) => {
            other.extend(superseded);
            removed
        }
        Err(why) => {
            told(format_args!("{why}"));
            Vec::new()
        }
    };
    let failed_bytes = !other.is_empty() || recorded;
    if !failed_bytes && removed.is_empty() {
        return Ok(None);
    }
    let rule = match failed_bytes {
        true => "check:1",
        false => "check:2",
    };
    let result = json!({
        "ok": false,
        "open": opening.open.word(),
        "reason_code": rule,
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
    report["invalidated"] = json!(removed);
    report["reuse_other"] = recorded.into();
    report["no_result"] = Value::Null;
    state::publish(dir, &name, format!("{report}\n").as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let clock = json!({"source": "none", "boot_id": seen.boot, "start_boot_id": null});
    Ok(Some((result, clock.to_string())))
}

/// `unsent` reads whether the standing check owed a refill that it did not send, behind reads that were each
/// answered. That check refills each key whose first read missed and whose last ledger row is a fill, behind a
/// cold open that its rule on the open takes ([`cold_admitted`]) and under a session that the ledger's last row
/// does not exceed, and it asks the ledger for the row's room ahead of each request. Where the ledger refuses
/// the room of the first of them, the standing check ends with every read answered and no refill sent, as a
/// scan with no key to refill does: the tap cannot tell the two, and this reading does. It reads the last
/// start's open record, that start's clean stop and the ledger as the standing check read them, and only where
/// the tap saw a first read miss and no refill sent.
///
/// # Errors
///
/// `unsent` returns the refusal of the workload, of a record of the start history and of the ledger.
fn unsent(exercise: &Exercise, start: u64, tapped: &Reads) -> Result<bool, String> {
    if tapped.refilled || tapped.missed.is_empty() {
        return Ok(false);
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let (last, opening) = last_open(exercise, &exercise.snapshot()?)?;
    if last != start || !cold_admitted(&opening, clean(dir, last, &opening, base)?, exercise.event)
    {
        return Ok(false);
    }
    let ledger = Book::open(dir, &exercise.header())?.map(|(ledger, _)| ledger);
    let Some((ledger, own)) = ledger.zip(opening.session) else {
        return Ok(false);
    };
    let rises = (ledger.lines.last()).is_none_or(|line| own >= line.session);
    let owed = |(key, _): &(u64, u64)| tapped.missed.contains(key);
    Ok(rises && filled(&ledger).iter().any(owed))
}

/// Whether a standing exit of 1 is the failed publication of the standing report, the one such exit that
/// [`checking`] judges no further. The standing check publishes its report behind a scan that finished and
/// behind nothing else, so the exit is that one where the tap saw the scan finish ([`Reads::scanned`]) and the
/// standing check owed no refill that it did not send ([`unsent`]). Every other exit of 1 of that check came
/// ahead of its report, whatever end it took. A record that [`unsent`] cannot read is told and proves no
/// refill owed.
///
/// Limit: between the last answer of its scan and that publication the standing check judges, and a refusal
/// of that judgment would read as the failed publication here. Its refusals are those of the history, which
/// that check read ahead of its first request and which the rows of its refills keep, and two that the scan's
/// own answers meet, one answer for each key and each hit in its key's slot. Behind a refused open that no
/// owner listens behind, the standing check makes no request, and each exit of 1 of it behind that answer
/// reads as the failed publication.
fn unpublished(exercise: &Exercise, start: u64, tapped: &Reads) -> bool {
    let owed = || match unsent(exercise, start, tapped) {
        Ok(owed) => owed,
        Err(why) => {
            told(format_args!("{why}"));
            false
        }
    };
    tapped.scanned() && !owed()
}

/// The invalidation in flight behind the pattern's ledger rows, which excuses a miss of its key.
///
/// An idle record rules the invalidation out: the record of the interrupted start, the latest or an older one,
/// whose session wrote the pattern's last ledger row. A record is idle with no `ask`, no `in_flight` and an
/// `acked` equal to the count of its session's ledger rows: a hold's record, written on the turn the owner
/// parked, that names no act in flight and counts no acknowledgment beyond the rows. Every other record, and an
/// absent one, leaves the invalidation in flight: the owner may have applied it behind its last acknowledgment.
///
/// Limit: an idle record does not show that the owner took no invalidation behind its last acknowledgment. An
/// invalidation that the wire took and ended with no acknowledgment, late or refused, leaves the same three
/// members, and the owner's record holds no count of the acts its wire took. `check` can therefore read
/// `check:missed-fill` for a key that the owner removed ahead of its hold.
pub(super) fn in_flight(
    pattern: &Pattern,
    ledger: &Ledger,
    interrupted: &[Interrupted],
) -> Option<(usize, u64)> {
    let act = unwritten(pattern, ledger).filter(|act| act.op == Op::Invalidate)?;
    let rows = pattern.steps().position(|step| step == act)?;
    let last = rows.checked_sub(1).and_then(|last| ledger.lines.get(last));
    let writer = last.map(|line| line.session);
    let parked = interrupted.iter().any(|start| {
        let acted = |line: &&Line| Some(line.session) == start.session;
        let written = ledger.lines.iter().filter(acted).count() as u64;
        let idle = |record: &Record| {
            record.ask.is_none() && record.in_flight.is_none() && record.acked == written
        };
        writer.is_some() && start.session == writer && start.record.as_ref().is_some_and(idle)
    });
    (!parked).then_some((rows, act.key))
}

/// What the first act of the pattern that the ledger lacks binds at a recovery, where it binds anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lacking {
    /// An invalidation that may have been in flight, as [`in_flight`] reads it: the count of the pattern's rows
    /// in the ledger, and the key. It excuses a miss of its key.
    Flight(usize, u64),
    /// A fill that a recovery owes, as [`owing`] reads it: the key. A miss of its key fails the cycle.
    Owed(u64),
}

/// The owed fill that the ledger lacks: the key of the first act of the pattern that has no ledger row, where a
/// recovery owes that act and neither count of missed fills reads its key.
///
/// The act is a fill, and its key is no filled key of the ledger, no key whose last ledger row is a fill: the
/// standing check counts a missed fill, and [`misses`] judges one, only for a filled key, so a miss of this key
/// stands in neither count. A recovery owes the act where an interrupted start's record counts it as
/// acknowledged and owed: the start whose session wrote the pattern's last ledger row, or, where the ledger
/// holds no row of the pattern, one whose session holds no row, counts one more acknowledged act than its
/// session has rows, with an `owed` above those rows. The kill, or a call that ended with no reply, cost the
/// ledger that one row: the owner acknowledged the act, and its journal record lies inside the persisted prefix.
/// Every other record, and an absent one, names no such act.
pub(super) fn owing(
    pattern: &Pattern,
    ledger: &Ledger,
    interrupted: &[Interrupted],
) -> Option<u64> {
    let act = unwritten(pattern, ledger).filter(|act| act.op == Op::Fill)?;
    if filled(ledger).iter().any(|(key, _)| *key == act.key) {
        return None;
    }
    let rows = pattern.steps().position(|step| step == act)?;
    let last = rows.checked_sub(1).and_then(|last| ledger.lines.get(last));
    let writer = last.map(|line| line.session);
    let lacks = |start: &Interrupted| {
        let acted = |line: &&Line| Some(line.session) == start.session;
        let written = ledger.lines.iter().filter(acted).count() as u64;
        let wrote = match writer {
            Some(writer) => start.session == Some(writer),
            None => written == 0,
        };
        let owes = |record: &Record| record.acked == written + 1 && record.owed > written;
        wrote && start.record.as_ref().is_some_and(owes)
    };
    interrupted.iter().any(lacks).then_some(act.key)
}

/// `Ok` pairs the `RESULT` object with the `CLOCK` text to print. `Err` carries [`ruled`]'s reason or the
/// report publication error.
type Verdict = Result<(Value, String), String>;

/// `read_start` returns the ordinal judged by the standing check. `start` is the last start before the check.
/// If `start` is still the last start, `read_start` returns `start`. Otherwise it returns the ordinal of the
/// one open record, listed from `start` to the last start, that names `session`, the session of the check's
/// first reply. The report at the highest listed `check` ordinal in that interval is an object whose `ordinal`
/// equals that listed ordinal and the matching `open` ordinal.
///
/// `adopted` states that the standing check connected behind a refused open, so that the owner it read is one
/// it adopted. The session of an adopted owner's reply names the start that answered and not the start the
/// check selected and published its report under, so behind a later start the two witnesses name no start.
///
/// # Errors
///
/// `read_start` returns an error if `last_start` fails. If a later start began, it returns an error if the
/// check read behind a refused open, if the check read no reply, if an open record in the interval is refused
/// or absent, or if the count of opens that name `session` is not one. It returns an error if the highest
/// listed `check` ordinal differs from the matching `open` ordinal, or if the report cannot be read as a JSON
/// object with a `u64` `ordinal` equal to that listed ordinal.
pub(super) fn read_start(
    exercise: &Exercise,
    start: u64,
    (session, adopted): (Option<u64>, bool),
) -> Result<u64, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    if last == start {
        return Ok(start);
    }
    if adopted {
        return Err(format!(
            "start {last} began while the standing check ran behind the refused open of start {start}, and \
             the session of an adopted owner names no start that the check selected"
        ));
    }
    let Some(session) = session else {
        return Err(format!(
            "start {last} began while the standing check ran, and that check read no reply that names \
             its start"
        ));
    };
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let listed = |kind: &str| {
        let unlisted = |error: std::io::Error| format!("the {kind} records: {:?}", error.kind());
        let mut found = ordinals(dir, kind).map_err(unlisted)?;
        found.retain(|ordinal| (start..=last).contains(ordinal));
        found.sort_unstable();
        Ok::<_, String>(found)
    };
    let mut named = Vec::new();
    for ordinal in listed("open")? {
        let open = opened(dir, ordinal, &any_launch)?;
        let (open, _) =
            open.ok_or_else(|| format!("{} left its name", record_name("open", ordinal)))?;
        if open.session == Some(session) {
            named.push(ordinal);
        }
    }
    let [judged] = named[..] else {
        return Err(format!(
            "{} starts from start {start} to start {last} opened under session {session}, which the \
             standing check read under",
            named.len()
        ));
    };
    let Some(highest) = listed("check")?.pop() else {
        return Err(format!(
            "no check report stands from start {start} to start {last}"
        ));
    };
    let name = record_name("check", highest);
    let text = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let report = text.and_then(|text| serde_json::from_str::<Value>(text.trim_end()).ok());
    let stated = (report.as_ref().and_then(Value::as_object))
        .and_then(|report| report.get("ordinal")?.as_u64());
    match stated == Some(highest) && highest == judged {
        true => Ok(judged),
        false => Err(format!(
            "{name} is no report of start {judged}, the one start from start {start} to start {last} that \
             opened under session {session}, which the standing check read under"
        )),
    }
}

/// `accepted_opens` lists every accepted open of the cycle up to start `last`, the judged start's among them:
/// each start whose open record reads warm or cold and names a session, with that session, by rising ordinal.
///
/// # Errors
///
/// `accepted_opens` returns the failure of the listing, the refusal of an open record it reads, and an error
/// for an open record that the listing named and that is absent at its read.
fn accepted_opens(dir: &Path, base: &Base, last: u64) -> Result<Vec<(u64, u64)>, String> {
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let unlisted = |error: std::io::Error| format!("the open records: {:?}", error.kind());
    let mut listed = ordinals(dir, "open").map_err(unlisted)?;
    listed.retain(|ordinal| *ordinal <= last);
    listed.sort_unstable();
    listed.dedup();
    let mut opens = Vec::new();
    for ordinal in listed {
        let Some((open, _)) = opened(dir, ordinal, &any_launch)? else {
            return Err(format!(
                "{} left its name behind the listing of the open records",
                record_name("open", ordinal)
            ));
        };
        if let (Opened::Warm | Opened::Cold, Some(session)) = (open.open, open.session) {
            opens.push((ordinal, session));
        }
    }
    Ok(opens)
}

/// `unbound` names the first ledger row that stands under a session that no start of `opens` names, where one
/// stands: `opens` lists the accepted opens of the cycle, as [`accepted_opens`] reads them. The sender of a row
/// labels it with the session it connected under, which an accepted open names, so such a row is no row of a
/// command of the cycle, and no rule places it against a start's record.
fn unbound(ledger: &Ledger, opens: &[(u64, u64)]) -> Option<String> {
    let named = |line: &&Line| !opens.iter().any(|&(_, session)| session == line.session);
    let line = ledger.lines.iter().find(named)?;
    Some(format!(
        "the ledger holds a row under session {}, which no accepted open of the cycle names",
        line.session
    ))
}

/// `changed` reads whether the reuse record of a start of the cycle names a hit with other bytes: of a start up to
/// `last` whose open was accepted, as [`accepted_opens`] lists them, and whose reuse record stands and is that
/// start's own. `reuse` publishes its record behind an accepted open alone, so a reuse record at a start whose
/// open was refused, and one at an ordinal that holds no open record, is no record of a `reuse` of the cycle: it
/// is passed over ahead of its read, whatever it names. Behind an interrupted start the record is the
/// start's own as [`admitted`] reads it against the start that [`Interrupted::read`] finds behind it, whose
/// record [`Interrupted::halved`] holds to `keys`. Where the
/// start stands behind no interrupted start, in the pattern's own tenure and behind a clean stop, the record is
/// its own where it is the one that [`reusing`] writes there: it names no earlier start and no range, and its
/// counts are those [`written`] holds. A hit with other bytes in a record of either kind stands for the `check`
/// of its start and of every later start of the cycle.
///
/// Each listed record reads as one of three: a proven hit, no hit, or evidence that was not read. A record names
/// no hit where it was read and names no key with other bytes, whatever start it stands behind, and where it
/// names such a key and is not admitted: a record of a start behind no interrupted start that names an earlier
/// start or a range or holds counts that no `reuse` writes, and a record that [`admitted`] refuses. The evidence
/// is unread where the record's read fails, where its bytes are no reuse record of its start, where the listing
/// named it and its read does not find it, and, for a record that names a key with other bytes, where the lookup
/// of the start it stands behind fails, the failed read and the refused record of that start alike: the readers
/// return each failure as text, so a read that failed is not told from bytes that were read and refused, and
/// both leave unread what the record may prove. `changed` reads every listed record, by rising ordinal, for a
/// proven hit.
///
/// # Errors
///
/// `changed` returns the failure of the listing of the reuse records; where a reuse record is listed up to
/// `last`, the error of [`accepted_opens`]; and, where no record proves a hit, the
/// error of the first record whose evidence was not read: a record that may name a hit is then not passed over
/// as one that names none.
fn changed(dir: &Path, base: &Base, (last, keys): (u64, u64)) -> Result<bool, String> {
    let unlisted = |error: std::io::Error| format!("the reuse records: {:?}", error.kind());
    let mut recoveries = ordinals(dir, "reuse").map_err(unlisted)?;
    recoveries.retain(|recovery| *recovery <= last);
    recoveries.sort_unstable();
    recoveries.dedup();
    if recoveries.is_empty() {
        return Ok(false);
    }
    // Only a start whose open was accepted holds a reuse record of the cycle.
    let opens = accepted_opens(dir, base, last)?;
    recoveries.retain(|recovery| opens.iter().any(|(ordinal, _)| ordinal == recovery));
    // `Ok(true)` is a proven hit and `Ok(false)` no hit; an `Err` is evidence that was not read.
    let met = |recovery: u64| -> Result<bool, String> {
        let reused: Option<Reused> = recorded(dir, "reuse", recovery, base)?;
        let Some(reused) = reused else {
            return Err(format!(
                "{} left its name behind the listing of the reuse records",
                record_name("reuse", recovery)
            ));
        };
        if reused.other.is_empty() {
            return Ok(false);
        }
        let Some(interrupted) = Interrupted::read(dir, base, recovery)? else {
            // Behind no interrupted start `reusing` writes no earlier start and no range, with a pass's counts.
            let ranged = reused.ranges > 0 || reused.covered > 0;
            return Ok(reused.earlier.is_none() && !ranged && written(&reused).is_ok());
        };
        interrupted.halved(keys)?;
        Ok(admitted(&interrupted, Some(&reused)).is_ok())
    };
    let mut unread = None;
    for recovery in recoveries {
        match met(recovery) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(why) => {
                unread.get_or_insert(why);
            }
        }
    }
    unread.map_or(Ok(false), Err)
}

/// `judged` judges the cycle behind the standing check's verdict, which `printed` holds as that check printed
/// it, for `read`, the start that check judged, with `reads`: the keys whose first read by that check missed
/// and the session of its first reply.
///
/// It returns `None` where the cycle's last start stands behind no interruption (no earlier accepted open, or
/// one whose tenure ended in a clean stop), was given no instant, and the listing of the cycle's reuse records
/// and each record of them reads and none of them names a hit
/// with other bytes. Else it reads the records of every interrupted start of the cycle, the reuse record of
/// every recovery of the cycle, the ledger and the standing check's report, rewrites the report
/// `cell-check.<ordinal>` as [`ruled`] returns it, and returns the `RESULT` object and the `CLOCK` text to
/// print.
///
/// A hit with other bytes in the reuse record of any recovery of the cycle, as [`changed`] reads those records,
/// fails the cycle with `check:1`: `judged` takes the standing verdict as a failure of rule 1 then, whatever
/// that verdict reads, so the hit stands wherever a standing `check:1` stands, ahead of every rule of [`ruled`]
/// that withholds a result and of each refusal below. A listing of the reuse records that fails is a refusal
/// of the judgment, and so is a record of them whose evidence [`changed`] could not read, one that cannot be
/// read or is no record of its kind among them, where no other record proves such a hit. `judged` reads those
/// records ahead of its `None` too: a last start that stands behind no
/// interruption and was given no instant has no interrupted start for [`ruled`] to judge, so beside such a hit
/// that absence is the refusal the failure stands ahead of. A listing that fails, and a record that was not
/// read, is a refusal there as well:
/// the start keeps its `None` only where the listing and each record read and none names a hit, and the error is
/// handed on, so a hit that a record behind a failed listing or an unread record names is not passed through
/// unread.
///
/// A standing failure of rule 1 or of rule 2 of the judged start, as [`stood`] reads the printed `RESULT`,
/// stands ahead of each refusal of the judgment behind the start's attribution: the refusal of an interrupted
/// start's record or of an open record of the history, a last start that stands behind no interrupted start
/// and was given an instant or stands beside such a hit, the refusal of the reuse record, and a ledger that
/// cannot be reopened. Both rules read the standing check's own reads against the ledger as that check held it,
/// so the failure needs none of the refused records. `judged` then leaves the report its `result`, states the
/// refusal in the report's member `refused`, tells it, and returns the standing `RESULT` and `CLOCK`. No other
/// path writes that member, so a reader of the report takes it as optional; a report kept so holds the standing
/// check's members and none of the counts that [`ruled`] writes. The start is attributed where it is the cycle's
/// last start under its open's session, the standing check printed both lines, and the standing report is the
/// start's own, as [`reported`] reads it; a refusal of one of these, and of the workload or the last open,
/// stands whatever the standing verdict reads.
///
/// A failed [`Verdict`] carries [`ruled`]'s reason if publication succeeds or the publication error if it fails.
/// `judged` returns that error inside `Ok`: [`checking`] calls [`void`] for an `Err` of `judged`, and a
/// second publication under the report's name would begin by unlinking the staging entry, which can be another
/// writer's.
/// A publication error leaves the report's bytes unconfirmed because [`state::publish`] can fail after the rename.
///
/// # Errors
///
/// `judged` returns an outer `Err` before publication in the following cases: that the cycle's last start is
/// another than `read`, or answered under another session than its accepted open names (behind a refused open
/// the standing check adopts an owner, whose session is not compared); that the standing report cannot be read
/// or is not the judged start's own, as [`reported`] reads it; and, where the standing verdict is no failure of
/// rule 1 or of rule 2 and no reuse record of the cycle names a hit with other bytes, that the last start was
/// given an instant and stands behind no interrupted start, or the refusal of a record or the ledger, the
/// failed listing of the reuse records and a reuse record whose evidence was not read among them, also for a
/// last start that stands behind no interrupted start.
pub(super) fn judged(
    exercise: &Exercise,
    read: u64,
    reads: &Reads,
    printed: &str,
) -> Result<Option<Verdict>, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let missed = &reads.missed;
    let workload = exercise.snapshot()?;
    let (pattern, _) = exercise.shaped(&workload, None)?;
    let (last, opening) = last_open(exercise, &workload)?;
    let accepted = matches!(opening.open, Opened::Warm | Opened::Cold);
    let answered = reads.session.is_some() && reads.session != opening.session;
    let another = read != last || (accepted && answered);
    if another {
        return Err(format!(
            "start {last} is another start than start {read}, which the standing check read"
        ));
    }
    let halved = |start: &Interrupted| start.halved(exercise.keys);
    // The start that the judged start stands behind takes the record of its `settle`, which stands only
    // behind a start that was armed with `late`.
    let settled = |mut all: Vec<Interrupted>| match all.pop() {
        Some(latest) => {
            all.push(latest.with_settle(dir, base)?);
            Ok(all)
        }
        None => Ok(all),
    };
    let interruptions = Interrupted::all(dir, base, (last, &opening))
        .and_then(|all| all.iter().try_for_each(halved).map(|()| all))
        .and_then(settled);
    let met = changed(dir, base, (last, exercise.keys));
    let history = match interruptions {
        Ok(interrupted) if interrupted.is_empty() => match (Armed::read(dir, base, last), &met) {
            // A start of the cycle that holds a mark of `late` does not agree with a judged start that was
            // given no instant and stands behind no interrupted start: such a cycle is no result.
            (Ok(None), Ok(false)) => match late_marked(dir, base, last) {
                Ok(None) => return Ok(None),
                Ok(Some(marked)) => Err(marked),
                Err(why) => Err(why),
            },
            (Ok(None), Ok(true)) => Err(format!(
                "start {last} stands behind no interrupted start, and the reuse record of a recovery of \
                 the cycle names a hit with other bytes"
            )),
            // The reuse records could not be listed, or the evidence of one of them was not read: a hit that
            // one of them names is not read.
            (Ok(None), Err(unlisted)) => Err(unlisted.clone()),
            (Ok(Some(armed)), _) => Err(format!(
                "start {last} was given {} and stands behind no interrupted start",
                armed.instant.word()
            )),
            (Err(why), _) => Err(why),
        },
        history => history,
    };
    let name = record_name("check", last);
    // The standing verdict of the attributed start: the printed `RESULT` and `CLOCK`, and the start's own report.
    // Beside a hit with other bytes in a reuse record of the cycle the verdict is taken as a failure of rule 1.
    let standing = || -> Result<(Value, String, Value), String> {
        let line_of = |tag: &str| {
            let line = |line: &str| line.strip_prefix(tag)?.strip_prefix(' ').map(str::to_owned);
            printed.lines().find_map(line)
        };
        let lines = line_of("RESULT").zip(line_of("CLOCK"));
        let (result, clock) = lines.ok_or("the standing check printed no RESULT and CLOCK")?;
        let mut result = serde_json::from_str::<Value>(result.trim_end())
            .map_err(|error| format!("{name}: {error}"))?;
        if met == Ok(true) {
            (result["ok"], result["reason_code"]) = (false.into(), "check:1".into());
        }
        Ok((result, clock, reported(exercise, last)?))
    };
    let ruling = history.and_then(|interrupted| {
        let (result, clock, report) = standing()?;
        met.clone()?;
        let reused: Option<Reused> = recorded(dir, "reuse", last, base)?;
        let ledger = Book::open(dir, &exercise.header())?.map(|(ledger, _)| ledger);
        let ledger = ledger.ok_or("the cycle holds no ledger")?;
        let acts = pattern.steps().count() as u64;
        let lacking = unwritten(&pattern, &ledger);
        let written = lacking.and_then(|act| pattern.steps().position(|step| step == act));
        let stream = Stream {
            acts,
            refilled: instants::refilled(&pattern),
            written: written.map_or(acts, |written| written as u64),
        };
        let flight = in_flight(&pattern, &ledger, &interrupted);
        let lacking = flight
            .map(|(rows, key)| Lacking::Flight(rows, key))
            .or_else(|| owing(&pattern, &ledger, &interrupted).map(Lacking::Owed));
        let read = (&ledger, stream, lacking);
        let opens = accepted_opens(dir, base, last)?;
        let (report, verdict) = ruled(
            (&interrupted, &opens),
            reused.as_ref(),
            read,
            missed,
            (result, report),
        );
        Ok((report, verdict, clock))
    });
    let (report, verdict, clock) = match ruling {
        Ok(ruling) => ruling,
        Err(why) => {
            let failed = standing()
                .ok()
                .filter(|(result, ..)| stood(result).is_some());
            let Some((result, clock, mut report)) = failed else {
                return Err(why);
            };
            told(format_args!("{why}"));
            (report["result"], report["no_result"]) = (result.clone(), Value::Null);
            report["refused"] = why.into();
            (report, Ok(result), clock)
        }
    };
    if let Err(error) = state::publish(dir, &name, format!("{report}\n").as_bytes()) {
        return Ok(Some(Err(format!("{name}: {:?}", error.kind()))));
    }
    Ok(Some(verdict.map(|result| (result, clock))))
}

/// `stood` names the standing failure that stands ahead of every rule and every refusal that withholds a
/// result: `check:1` or `check:2`, where `result` is a failure with that reason code. Rule 1 of the standing
/// check reads a hit's bytes against the versions the ledger and the pattern issue, and rule 2 reads a hit's
/// version against the ledger's last row of an invalidation of its key; an acknowledged invalidation binds a
/// recovery wherever its journal record lies. Neither read needs an owner's record or a reached instant. Every
/// other standing failure, `check:3` and those behind it, is none of the two.
fn stood(result: &Value) -> Option<&'static str> {
    let failed = result["ok"].as_bool() == Some(false);
    let rules = ["check:1", "check:2"];
    (rules.into_iter()).find(|rule| failed && result["reason_code"] == *rule)
}

/// `ruled` applies the crash's rules to the standing check's `result` and `report` and returns the report with
/// the crash's members beside the verdict: the `RESULT` object, or the reason the cycle is no result.
///
/// `interrupted` holds every interrupted start of the cycle, oldest first, and is not empty; its last start is
/// the one the judged start stands behind, whose instant and reuse [`unreached`] judges. `opens` names every
/// accepted open of the cycle with its session, as [`accepted_opens`] lists them: the interrupted starts', the
/// clean starts' and the judged start's. The cycle is no result
/// where [`admitted`] refuses the reuse record, which then counts for no rule; where an interrupted start
/// opened under the session of another interrupted start or of another start of `opens`, so that session's
/// rows and its debt cannot be told apart between them; where a ledger row stands under a session that no
/// start of `opens` names, as [`unbound`] reads the rows, so no rule places the row; where
/// `unreached` names a reason; where an interrupted session holds ledger rows and its owner left no record, so
/// what that session owes is unknown; where an interrupted session's rows cannot be placed against its record's
/// acknowledged acts; and where the count of filled keys among `missed` is another than the report's
/// `missed_fills`: the two are one count taken twice, so a difference is a fault of the harness's own account.
/// The result reads `check:1` where the reuse record names a hit with other bytes, whatever the standing
/// verdict reads; where the standing verdict holds and [`misses`] counts a miss that fails, it reads
/// `check:missed-fill`. `lacking` is what the first act of the pattern that the ledger lacks binds, as
/// [`Lacking`] names it: the invalidation in flight that [`misses`] takes, or the owed fill that [`owing`] reads.
/// A miss of that fill's key fails the cycle as a miss that [`misses`] counts as failing does, and the report
/// counts it in `missed_failing` and outside `missed_noted`, the count that is held to `missed_fills`: the key
/// is no filled key of the ledger, so the standing check counts no missed fill for it. A filled key that the
/// admitted reuse record names as missed is judged as a key whose first read by the standing check missed is,
/// also where that read found the key: `reuse` read the miss behind the same recovery, and a miss of an owed
/// fill fails the cycle at whichever of the two reads it was met. The report counts such a key in
/// `missed_failing` or `missed_passing` and outside `missed_noted`, which holds what the standing check's own
/// reads missed. [`misses`] takes the rows
/// of each interrupted start's session inside its `owed`, and every row of the session of a clean start: a start
/// of `opens` below the latest interrupted one that is no interrupted start, whose tenure ended in a clean stop
/// that settled each act its owner acknowledged. A fill of a tenure that stopped clean so stays owed behind each
/// later interruption, unless a later row that binds invalidates its key.
///
/// Two judgments stand ahead of every rule that withholds a result: a hit with other bytes, and a standing
/// failure of rule 2. Where the admitted reuse record names a hit with other bytes, or the standing verdict
/// reads `check:1`, the cycle fails with `check:1` whatever the interrupted start's record, the ledger's rows
/// against it and the two counts of missed fills read: the changed byte is read from the bytes and the ledger
/// and needs no owner's record. Where the standing verdict reads `check:2` and the reuse record names no such
/// hit, the cycle fails with `check:2` on the same ground, as [`stood`] states it; beside such a hit `check:1`
/// stands first. A reuse record that [`admitted`] refuses names no hit, so the refusal stands unless the
/// standing verdict itself reads `check:1` or `check:2`. Every other standing failure stays behind the rules
/// that withhold a result.
///
/// A session's rows are placed where they number its record's acknowledged acts, and where they number one
/// fewer and end inside its fill's rows: a kill can cost the ledger the row of the last acknowledgment and no
/// other. Rows above the acknowledged acts are placed behind an answer to an ask, whose owner served on and
/// acknowledged more, and are placed nowhere behind a hold's record: a parked owner acknowledges no further
/// act in its tenure, so a row above its count is no row of an act it acknowledged. The fill's rows of a
/// session are the pattern's acts that the ledger holds as its first rows and, behind a pattern that this
/// session wrote whole, at most the armed rounds of the fill's own stream: a pattern that the ledger holds
/// whole under two sessions gives neither of them the stream's rounds. A row of the session behind those is a
/// later command's, and the absent row then has no known place. The stream's rounds are allowed only to a session
/// that wrote an act of the pattern: a session that wrote no such act ran no fill, each of its rows is a later
/// command's, such as a refill of `reuse`, and where it holds a row and lacks one the absent row has no known
/// place either. A session with no row that lacks one lacks its one acknowledgment's, and rows two or more
/// below the acknowledged acts are placed nowhere.
///
/// **The late order.** Where the start that the judged start stands behind was armed with `late`, the rules
/// stand in one order, and for every other instant no line of the order above changes. First, as for every
/// cycle, a hit with other bytes and a standing failure of rule 2 fail the cycle whatever the records read.
/// Second, the rules on the records cut, and the cycle is no result: a reuse record that [`admitted`] refuses,
/// sessions that cannot be told apart, a row that no rule places, what [`unrecorded`] names of the owner's
/// record and of the settle record, an interrupted session that holds rows and left no record or whose rows
/// cannot be placed, and two counts of missed fills that differ. Third, a failing judgment that read a valid
/// record prints its failing `RESULT`: an owed fill that missed, as [`misses`] counts it over the ledger, the
/// sessions and the flight, and a standing verdict that fails another rule than rule 1 or rule 2. Fourth, the
/// rules of the event cut, and the cycle is no result: the precondition of the form, which [`unreached`] names
/// behind the record's rules, and [`unfilled`]: no `reuse` ran behind the judged start, or its last `reuse`
/// had no refill acknowledged. Any other cycle passes as the standing verdict reads. So behind `late` a rule
/// of the event hides no failure that the cycle read behind a record that stands, while behind every other
/// instant an instant that was not reached cuts ahead of a missed fill.
///
/// Behind `late`, where the owner's record holds its counts and is the one that `settle` took, the report also
/// holds the members `settle` (the cycle's form), `timeout_us`, `late_writes`, `late_reads`, `late_others`,
/// `timeout_reports` and `window_closed`, the payload writes and the metadata commands the record names
/// outstanding, of which a metadata command may be a read (`held_payload_writes`, `held_metadata_commands`),
/// and of the cycle's last `reuse`, as [`admitted`] admits its record, three counts: the refills the owner
/// acknowledged (`reuse_refilled`) and the keys it left unanswered and unacknowledged (`reuse_unanswered`,
/// `reuse_unacked`). The reuse record names those keys. A count that no `reuse` took reads null: all three
/// where no `reuse` ran behind the last start, and the refills where that `reuse` counted none because its
/// start was not armed with `late`. A record that [`unrecorded`] refuses gives the report none of these
/// members, so no count of another ask stands beside the form that `settle` stated.
pub(super) fn ruled(
    (interrupted, opens): (&[Interrupted], &[(u64, u64)]),
    reused: Option<&Reused>,
    (ledger, stream, lacking): (&Ledger, Stream, Option<Lacking>),
    missed: &BTreeSet<u64>,
    (mut result, mut report): (Value, Value),
) -> (Value, Result<Value, String>) {
    let latest = interrupted.last().expect("an interrupted start");
    // The late order is a branch of the rules below, taken where the start that the judged start stands behind
    // was armed with `late`: `unsettled` is what the late rules name of its owner's record and settle record.
    let (late, unsettled) = (latest.instant() == Some(Instant::Late), unrecorded(latest));
    let stands = late && unsettled.is_none();
    let (reused, foreign) =
        admitted(latest, reused).map_or_else(|why| (None, Some(why)), |reused| (reused, None));
    let owed = |start: &Interrupted| start.record.as_ref().map_or(0, |record| record.owed);
    // A start of `opens` below the latest interrupted one that is no interrupted start ended in a clean stop:
    // the stop settled every act that its owner acknowledged, so each row of its session binds.
    let stopped = opens.iter().filter(|(ordinal, _)| {
        *ordinal < latest.ordinal && interrupted.iter().all(|start| start.ordinal != *ordinal)
    });
    let sessions: Vec<(u64, u64)> = (interrupted.iter())
        .filter_map(|start| Some((start.session?, owed(start))))
        .chain(stopped.map(|&(_, session)| (session, u64::MAX)))
        .collect();
    let (flight, lost) = match lacking {
        Some(Lacking::Flight(rows, key)) => (Some((rows, key)), None),
        Some(Lacking::Owed(key)) => (None, Some(key)),
        None => (None, None),
    };
    let (failing, passing) = misses(ledger, &sessions, missed, flight);
    let (noted, counted) = (failing + passing, report["missed_fills"].as_u64());
    // A key that the admitted reuse record names as missed and that the standing check's first read found:
    // `reuse` read that miss behind the same recovery, so it is judged as a miss of the standing check's read
    // is, beside the count held to `missed_fills`, which holds only what that check's own reads missed.
    let found: BTreeSet<u64> = (reused.into_iter())
        .flat_map(|reused| reused.missed.iter().copied())
        .filter(|key| !missed.contains(key))
        .collect();
    let (unserved, excused) = misses(ledger, &sessions, &found, flight);
    let passing = passing + excused;
    // The owed fill that the ledger lacks is no filled key of the ledger, so neither count of missed fills reads
    // its key: its miss fails beside the misses that `misses` counts, outside the count held to `missed_fills`.
    let failing = failing + unserved + u64::from(lost.is_some_and(|key| missed.contains(&key)));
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
    let doubled = interrupted.iter().enumerate().find_map(|(at, start)| {
        let session = start.session?;
        let earlier = interrupted[..at].iter();
        let earlier = earlier.filter_map(|twin| Some((twin.ordinal, twin.session?)));
        let mut twins = earlier.chain(opens.iter().copied());
        let (twin, _) =
            twins.find(|&(ordinal, twin)| ordinal != start.ordinal && twin == session)?;
        let (first, second) = (twin.min(start.ordinal), twin.max(start.ordinal));
        Some(format!(
            "starts {first} and {second} opened under one session {session}, so that session's ledger rows \
             are placed against neither start's record"
        ))
    });
    let short = interrupted.iter().find_map(|start| {
        let record = start.record.as_ref()?;
        let acked = record.acked;
        let acted = |(_, line): &(u64, &Line)| Some(line.session) == start.session;
        let rows = (0..).zip(&ledger.lines).filter(acted);
        let (acts, behind) = rows.fold((0_u64, 0_u64), |(acts, behind), (at, _)| {
            match at < stream.written {
                true => (acts + 1, behind),
                false => (acts, behind + 1),
            }
        });
        let rounds = (start.armed.as_ref()).and_then(|armed| armed.rounds);
        // The fill owns the session's rows among the pattern's acts that the ledger holds, followed, behind a
        // pattern that this session wrote whole, by at most `streamed` refills of the fill's stream: a fill
        // streams only behind a ledger whose every pattern row stands under its own session. A row of the
        // session past those belongs to a later command.
        let whole = acts == stream.acts;
        let streamed = match whole {
            true => rounds.unwrap_or(0).saturating_mul(stream.refilled),
            false => 0,
        };
        let (rows, ordinal) = (acts + behind, start.ordinal);
        let held = format!("the ledger holds {rows} rows of the session of start {ordinal}");
        if record.ask.is_none() && rows > acked {
            return Some(format!(
                "{held}, more than the {acked} acts that its owner acknowledged ahead of its hold"
            ));
        }
        match (rows + 1).cmp(&acked) {
            std::cmp::Ordering::Less => Some(format!(
                "{held}, whose record counts {acked} acknowledged acts"
            )),
            // A session that wrote no act of the pattern ran no fill and no stream.
            std::cmp::Ordering::Equal if acts == 0 && behind > 0 => Some(format!(
                "{held}, one below its record's {acked} acknowledged acts, and that session wrote no act \
                 of the pattern, so each of its rows is a later command's"
            )),
            std::cmp::Ordering::Equal if behind > streamed => Some(format!(
                "{held}, one below its record's {acked} acknowledged acts, and a later command's rows \
                 stand behind its fill's"
            )),
            _ => None,
        }
    });
    let other = reused.is_some_and(|reused| !reused.other.is_empty());
    // A hit with other bytes and a standing failure of rule 2 are read from the standing check's reads and the
    // ledger and need no owner's record: no rule that withholds a result stands ahead of either.
    let cut = match other || stood(&result).is_some() {
        true => None,
        // The late order: the rules on the records cut, the owner's record and the settle record among them;
        // then a failing judgment that read a valid record stands, uncut; then the rules of the event cut.
        false if late => foreign
            .or(doubled)
            .or_else(|| unbound(ledger, opens))
            .or(unsettled)
            .or(unrecorded)
            .or(short)
            .or(differ)
            .or_else(|| {
                let fails = result["ok"].as_bool() != Some(true) || failing > 0;
                let event =
                    || unreached(latest, reused, stream, ledger).or_else(|| unfilled(reused));
                (!fails).then(event).flatten()
            }),
        false => foreign
            .or(doubled)
            .or_else(|| unbound(ledger, opens))
            .or_else(|| unreached(latest, reused, stream, ledger))
            .or(unrecorded)
            .or(short)
            .or(differ),
    };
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
        "owed": owed(latest),
        "missed_noted": noted,
        "missed_failing": failing,
        "missed_passing": passing,
        "ranges": latest.ranges(),
        "covered": covered(latest, reused),
        "no_result": &cut,
    });
    for (member, value) in members.as_object().into_iter().flatten() {
        report[member.as_str()] = value.clone();
    }
    let record = latest.record.as_ref().filter(|_| stands);
    if let Some((record, kept)) = record.and_then(|record| Some((record, record.late?))) {
        let settle = latest.settled.as_ref().map(|settled| settled.settle);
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

/// `reported` returns `cell-check.<ordinal>` when the report is a JSON object whose `form`, `run`, `cycle`,
/// `ordinal`, `arm` and `replacement` match the values [`commands::check_report`] produces for `exercise` and
/// `ordinal`: every member that the standing check's writer fixes for the exercise and the start, so a report
/// of the other arm, or of another event's replacement member, is no report of this check. It leaves `result`
/// and `missed_fills` unread, which the check's own judgment gives.
///
/// # Errors
///
/// `reported` names the report in errors for missing or unreadable entries, invalid JSON, non-object JSON
/// values, and a report of another form, run, cycle, ordinal, arm or replacement member.
fn reported(exercise: &Exercise, ordinal: u64) -> Result<Value, String> {
    let (name, dir) = (record_name("check", ordinal), exercise.base.state.as_path());
    let parsed = |text: &str| {
        serde_json::from_str::<Value>(text.trim_end()).map_err(|error| format!("{name}: {error}"))
    };
    let text = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let report = parsed(&text.ok_or_else(|| format!("{name} is absent"))?)?;
    if !report.is_object() {
        return Err(format!("{name} is no object"));
    }
    let own = parsed(&commands::check_report(exercise, ordinal, &Value::Null, 0))?;
    let same = |member: &&str| report.get(*member) == own.get(*member);
    let fixed = ["form", "run", "cycle", "ordinal", "arm", "replacement"];
    match fixed.iter().all(same) {
        true => Ok(report),
        false => Err(format!(
            "{name} is of another form, run, cycle, ordinal, arm or replacement"
        )),
    }
}

/// `void` rewrites the standing check's report of start `start` for a cycle that [`judged`] refused with an
/// outer error: its `result` reads null and its `no_result` names `why`. A report that [`reported`] refuses is
/// told and stays. A publication that fails is told once, and the null result can stand at the report's name
/// then, since [`state::publish`] can fail behind its rename.
pub(super) fn void(exercise: &Exercise, start: u64, why: &str) {
    let voided = reported(exercise, start).and_then(|mut report| {
        let name = record_name("check", start);
        (report["result"], report["no_result"]) = (Value::Null, why.into());
        state::publish(
            &exercise.base.state,
            &name,
            format!("{report}\n").as_bytes(),
        )
        .map_err(|error| format!("{name}: {:?}", error.kind()))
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
/// cycle with an outer error, `checking` voids the report of that start and of no other; where the start that
/// the standing check judged is unknown, it voids none. It exits 2 for a state directory it cannot hold, for an
/// input that lies inside it and for a start history it cannot read ahead of the standing check. It exits as
/// the standing check where that exits above 0 and its lines are written, and passes those lines through. It
/// exits 1 and prints no `RESULT` for a cycle that is no result. It exits 1 too where a line cannot be written,
/// and lines written ahead of that failure, `RESULT` among them, can stand on the output. Else it exits 0
/// behind `RESULT` and `CLOCK`, also behind a standing failure of rule 1 or of rule 2, or a hit with other bytes
/// in a reuse record of the cycle, that [`judged`] kept ahead of a refusal. The `Err` of [`judged`]'s
/// [`Verdict`] carries [`ruled`]'s reason, which the rewritten
/// report holds, or the report publication error. `checking` returns `failed(&why)` for either cause and
/// publishes no more under the report's name. It calls [`void`], which publishes the report, only for an outer
/// `Err` of [`judged`].
/// Behind a standing exit of 1 that came ahead of that check's report, whatever end the check took, a read
/// with no answer, a refill of its own that ended with an error or with no acknowledgment and a connection
/// that failed among them, the standing check
/// printed no `RESULT` and wrote no report, and [`unfinished`] judges a cycle behind `late` in the same pinned
/// directory, for the last start that `checking` read ahead of the standing check and for no other: where a
/// hit with other bytes was read ahead of that end, or a reuse record of the cycle names one, `checking`
/// prints that `RESULT` and
/// `CLOCK` and exits 0, as a check does behind a rule that fails. One standing exit of 1 stays that
/// exit with its lines and no further write: the standing check exits 1 as well where the publication of its
/// report fails, behind a scan that finished ([`unpublished`]), and no report is published again behind that.
/// Behind a standing exit of 2 it reads no record
/// and writes no report.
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
        Err(error) => return usage(&format!("the state directory: {:?}", error.kind())),
    };
    let reads = RefCell::new(Reads::default());
    // Behind a refused open that no owner listens behind, the standing check makes no request.
    let heard = |dir: &Path| {
        let listens = listening(dir);
        reads.borrow_mut().silent = listens == Ok(false);
        listens
    };
    let tapped = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        reads.borrow_mut().adopted = opening.open == Opened::Refused;
        connect(exercise, pattern, opening).map(|call| Tap::over(call, &reads, (pattern, opening)))
    };
    let mut printed = Vec::new();
    let seams = (heard, tapped);
    let standing = commands::checked(&exercise, seen, seams, clock, &mut printed);
    let printed = String::from_utf8_lossy(&printed);
    let verdict = match standing {
        0 => {
            let reads = reads.borrow();
            match read_start(&exercise, start, (reads.session, reads.adopted)) {
                Ok(read) => {
                    judged(&exercise, read, &reads, &printed).map_err(|why| (Some(read), why))
                }
                Err(why) => Err((None, why)),
            }
        }
        // A standing exit of 1 judges nothing. Ahead of its report that check stopped at some end, whichever:
        // behind `late`, a hit with other bytes that was read ahead of that end fails the cycle. The one exit
        // of 1 that stays as it is follows a scan that finished: the publication of that check's report
        // failed, and nothing publishes again behind it.
        1 if !unpublished(&exercise, start, &reads.borrow()) => {
            match unfinished(&exercise, start, &reads.borrow(), seen) {
                Ok(own) => Ok(own.map(Ok)),
                Err(why) => {
                    told(format_args!("{why}"));
                    Ok(None)
                }
            }
        }
        _ => Ok(None),
    };
    // A verdict behind a standing exit of 1 is `unfinished`'s own, and the check exits 0 behind its lines.
    let exit = match (standing, &verdict) {
        (1, Ok(Some(Ok(_)))) => 0,
        _ => standing,
    };
    let lines = match verdict {
        Ok(None) => out.write_all(printed.as_bytes()).and_then(|()| out.flush()),
        Ok(Some(Ok((result, clock)))) => {
            tagged(out, "RESULT", &result.to_string()).and_then(|()| tagged(out, "CLOCK", &clock))
        }
        // `judged` has already attempted to publish the report.
        Ok(Some(Err(why))) => return failed(&why),
        Err((read, why)) => {
            if let Some(read) = read {
                void(&exercise, read, &why);
            }
            return failed(&why);
        }
    };
    drop(held);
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
/// it and records its name. The standing stop waits for the unit to end after `Killing::stop` returns
/// `Stopped::Ended`. The stop asks `Killing` whether a unit was launched over the state directory it holds, and
/// `Killing` answers with the read of the units it wraps, so a unit that this read refuses takes no signal.
struct Killing<'k, S> {
    units: S,
    killed: &'k RefCell<Killed>,
}

impl<S: Signals> Units for Killing<'_, S> {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        let live = self.units.active(prefix, limit_us);
        self.killed.borrow_mut().live = live.as_ref().ok().map(Vec::len);
        live
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        self.units.kill(unit, limit_us)?;
        self.killed.borrow_mut().units.push(unit.to_owned());
        Ok(Stopped::Ended)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        self.units.launched_over(unit, state, limit_us)
    }
}

/// `kill_command` runs `kill` behind the guard of the exercise's other commands, which admits fewer spellings of
/// the state path than the standing stop's guard of a recovery. As the standing stop does, it opens the state
/// directory once and reads each record through that handle, and it reads the binder of a stop twice: ahead of
/// the lifecycle lock, where a refusal is a usage error, and under that lock, where `kill_run` asks for it. Its
/// release is the standing release's two parts, the settlement and the `RELEASE` line, with the line written
/// into the buffer that `kill_run` prints behind its `KILL` lines, and it answers with the settlement's refusal
/// where the device was not released, beside the directory that the settlement's step admitted under the owner
/// lock, as [`commands::released_by`] returns it.
pub(crate) fn kill_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let caller = (own_euid(), &host);
    let stop =
        |base: &Base| commands::ebs_stop(var, Binder::new(Host::system(), base.state.clone()));
    let read = Reader(var).stop_base().and_then(|base| {
        commands::ruled(&base, 0, caller)?;
        let held = commands::state_opened(&base.state, 0)?;
        let state = commands::pinned(&held);
        let base = Base { state, ..base };
        stop(&base)?;
        Ok((base, held))
    });
    let (base, held) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let boot = host.instance_and_boot().map(|(_, boot)| boot);
    let custody = (boot.as_deref(), no_iommu_allowed());
    let own = || {
        let binder = stop(&base)?;
        Ok(move |serial: &str, limit: u64, line: &mut Vec<u8>| {
            let reads = (
                super::super::cell::measure::kernel_read,
                super::super::cell::measure::unrecorded_read,
            );
            let timed: Clock<'_> = (&mut clock_us, limit);
            let settled = commands::settled_on(&*binder, serial, None, timed, reads);
            let refused = settled.0.1.as_ref().err().cloned();
            let (freed, held) = commands::released_by(settled, line);
            let answer = match freed {
                true => Ok(()),
                false => Err(refused.unwrap_or_else(|| "the RELEASE line".to_owned())),
            };
            (answer, held)
        })
    };
    let units = Systemd::new(base.limit_s);
    kill_run(
        &base,
        &held,
        units,
        &mut clock_us,
        own,
        custody,
        &mut Printed,
    )
}

/// `kill_run` runs the standing stop's parts over units that kill, in the stop's order. It reads the state
/// directory and takes its lock through `held`, and hands that directory's device and inode to each wait, which
/// signals a listed unit only where [`Units::launched_over`] accepts it for that pair. It takes the stop's
/// lifecycle lock ([`commands::alone`]), which waits while another command holds the lock and signals no unit
/// meanwhile, and calls `own` under that lock, ahead of its first listing of the units. `own` reads the standing
/// record of the command's kind and returns that kind's release; where it returns `Err`, `kill_run` exits 2
/// there, as the standing stop does. Behind `own` come the stop's wait for each unit's end, its release and its
/// final scan of the start history ([`commands::stopped`]). `kill_run` selects its path with a single
/// identity-record read under the lock, and the release runs on the identified path alone. If that read fails,
/// because no identity record stands or because the one that stands cannot be read, is malformed or is of
/// another run, cycle, size or device, `kill_run` holds the lock while waiting for each unit's end ([`ended`]). Like the
/// standing stop, `kill_run` exits 2 on this path when no unit took the signal, the wait passed and the standing
/// custody rule ([`commands::custody_exit`]) keeps 2; every other outcome of this path is a cut.
/// On the identified path the release answers with its result beside the device and inode of the directory that
/// its settle step admitted under the owner lock, `None` where the step admitted none, and `kill_run` hands that
/// pair to [`commands::stopped`], which returns an error where it is another than `held`'s: the kill is a cut
/// then, behind a release that ran.
///
/// The standing stop exits 1 behind a start that left no clean end record, as every killed start does, so
/// `kill_run` reads its own exit: 0 where a unit took the signal, the last listing shows no live unit, the
/// lock, the wait and the final scan each passed, the release ran and answered that the device is released, its
/// settle step admitted no other directory than `held`'s, no custody mark stands and every line was written;
/// and 1 otherwise, with each reason told.
///
/// It writes nothing while the stop works. Behind the release it writes one `KILL` line for each unit that took
/// the signal; then, where the release ran, the `RELEASE` line that the release left in its buffer; then, only
/// where no IOMMU is allowed and the stop mark holds this boot's id, `CUSTODY`. A line that cannot be written
/// is a cut. A boot id that cannot be read is a cut by itself only where no IOMMU is allowed, and a custody
/// mark of another kind than this boot's stop mark is a cut either way.
///
/// Where no IOMMU is allowed and the boot's id is read, an early tenure stands under the stop mark of its boot,
/// which a kill leaves, and the standing release then leaves the device bound. Where the release ran and its
/// refusal names that mark, as the standing release's does, the mark and the device are no cut: `kill_run`
/// prints `CUSTODY` with both facts and exits 0 behind a signalled unit that ended. A release that did not run,
/// or that failed for another cause, is a cut under that mark too; `CUSTODY` states `released` as the release
/// answered, and null where it did not run. It clears no mark, so the next bind waits for the host's next boot.
/// A mark of another kind stays a cut.
pub(crate) fn kill_run<S: Signals, R>(
    base: &Base,
    held: &std::fs::File,
    units: S,
    clock: &mut dyn FnMut() -> Option<u64>,
    own: impl FnOnce() -> Result<R, String>,
    (boot, no_iommu): (Option<&str>, bool),
    out: &mut dyn Write,
) -> i32
where
    R: FnOnce(&str, u64, &mut Vec<u8>) -> (Result<(), String>, Option<(u64, u64)>),
{
    use std::os::unix::fs::MetadataExt;
    let _said = super::super::cell::said::Deferred::begin();
    let base = &Base {
        state: commands::pinned(held),
        ..base.clone()
    };
    let state = match held.metadata() {
        Ok(meta) => (meta.dev(), meta.ino()),
        Err(error) => {
            return failed(&format!("{}: {:?}", Reader::name("STATE"), error.kind()));
        }
    };
    let killed = RefCell::new(Killed::default());
    let (freed, released) = (RefCell::new(None), RefCell::new(Vec::new()));
    let mut killing = Killing {
        units,
        killed: &killed,
    };
    let (cycle, unstood) = match commands::alone(base, clock) {
        Err(why) => (None, Some(why)),
        Ok(cycle) => {
            let release = match own() {
                Ok(release) => release,
                Err(why) => return usage(&why),
            };
            match super::super::cell::exercise::identity_serial(&base.state, base) {
                Ok(serial) => {
                    let noting = |limit: u64| {
                        let (answer, held) = release(&serial, limit, &mut released.borrow_mut());
                        let answered = answer.is_ok();
                        *freed.borrow_mut() = Some(answer);
                        (answered, held)
                    };
                    let stopped = commands::stopped(base, state, &mut killing, clock, noting);
                    (Some(cycle), stopped.err())
                }
                Err(why) => {
                    let waited = window(clock, base.limit_s)
                        .and_then(|limit| ended(base, state, &mut killing, (&mut *clock, limit)));
                    if matches!(waited, Ok(false))
                        && killed.borrow().units.is_empty()
                        && commands::custody_exit(2, &base.state, boot, no_iommu) == 2
                    {
                        return usage(&why);
                    }
                    let cut = match waited {
                        Ok(_) => format!("{why}: kill released nothing"),
                        Err(error) => format!("{why}; {error}"),
                    };
                    (Some(cycle), Some(cut))
                }
            }
        }
    };
    let killed = killed.into_inner();
    let mark = match marked(&base.state, boot.unwrap_or("")) {
        Err(mark) => Some(mark),
        Ok(()) if boot.is_none() && no_iommu => Some("the host's boot id is unreadable".to_owned()),
        Ok(()) => None,
    };
    let own = boot.filter(|_| no_iommu).is_some_and(|boot| {
        let standing = state::read_bounded(&base.state, STOP_MARK, boot.len() + 1);
        standing.is_ok_and(|standing| standing.as_deref() == Some(boot.as_bytes()))
    });
    drop(cycle);
    let freed: Option<Result<(), String>> = freed.into_inner();
    let mut lines = Vec::new();
    let kills = killed.units.iter().try_for_each(|unit| {
        let line = json!({"unit": unit, "signal": "SIGKILL"}).to_string();
        tagged(&mut lines, "KILL", &line)
    });
    lines.extend(released.into_inner());
    let custody = match own {
        true => {
            let line = json!({
                "stop_mark": "this boot",
                "released": freed.as_ref().map(Result::is_ok),
                "next_bind": "the host's next boot",
            });
            tagged(&mut lines, "CUSTODY", &line.to_string())
        }
        false => Ok(()),
    };
    let written = (kills.and(custody))
        .and_then(|()| out.write_all(&lines))
        .and_then(|()| out.flush());
    let unsaid = (written.err()).map(|error| format!("standard output: {:?}", error.kind()));
    // This boot's mark accounts for a device that a release left bound only where the release ran and its
    // refusal names that mark, as the standing release's does: the mark is its first refusal.
    let under_mark = |why: &str| own && (mark.as_deref()).is_some_and(|mark| why.contains(mark));
    let unfreed = match &freed {
        Some(Ok(())) => None,
        Some(Err(why)) if under_mark(why) => None,
        Some(Err(_)) => Some("the device was not released"),
        None => Some("the device's release did not run"),
    };
    let custody = [
        unfreed.map(str::to_owned),
        (mark.filter(|_| !own)).map(|mark| format!("a custody mark stands: {mark}")),
    ];
    let cuts = [
        unstood,
        (killed.units.is_empty()).then(|| "kill found no unit of the cycle to signal".to_owned()),
        (killed.live != Some(0)).then(|| "a unit stayed live behind the signal".to_owned()),
        unsaid,
    ];
    let cuts: Vec<String> = (cuts.into_iter().chain(custody)).flatten().collect();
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
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound behind a kill, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text; a cycle runs it at most once behind one start"]
fn reuse() {
    commands::run(reuse_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound behind a kill, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn check() {
    commands::run(check_command);
}
