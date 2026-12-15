//! The three commands of a crash at a step of a capture pass on the gated owner. `capture` asks the owner for a
//! pass and relays its hold, `mutate` sends the pattern's next acts while the pass is held, and `settle` ends the
//! hold in the form the cycle names. The ignored cases that run them stand in `gated::crash`, beside the cycle's
//! `fill`, `kill` and `check`.
//!
//! Invariants:
//!
//! - ROW-BEHIND-ACK: `mutate` and `settle` append a ledger row only behind the owner's acknowledgment under the
//!   open record's session, so an invalidation that a held lane leaves unacknowledged has no row.
//! - ASK-THEN-WATCH: a command acts on the owner's pass only through an ask the owner answers, and reads the
//!   pass only from the owner's record.
//! - NO-SEND-UNHELD: `mutate` under a pass instant sends nothing unless the owner's record shows the pass held
//!   at the instant's stage, and nothing where the acts left to it lack one of the two fates it lands.

use std::io::Write;
use std::path::Path;

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Replied};
use super::super::cell::commands::{self, Var, last_open, outside_state, own_euid, stated_as};
use super::super::cell::exercise::{Exercise, last_start};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{Book, Ledger};
use super::super::cell::measure::{clock_us, tagged};
use super::super::cell::ops::Op;
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Fate, Pattern};
use super::super::cell::rules::Opening;
use super::super::cell::tools::{Clock, Printed};
use super::commands::usage;
use super::crash::{At, WATCH, asked, failed, inside, sessioned, settled, window};
use super::instants::{self, Armed, Given, Instant, Record, Want};
use super::passes::Removal;

/// The short names of the variables of `fill` and `settle`: what a fill leaves unsent, and the cycle's form.
pub(crate) const LEAVE: &str = "LEAVE";
pub(crate) const FORM: &str = "FORM";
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

/// The form of a cycle's interruption: the kill lands on the held pass, or behind the Publish that a release let
/// commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    Held,
    Published,
}

impl Form {
    /// `read` reads `KESTRIKE_CELL_FORM`: `None` where it is unset or empty.
    ///
    /// # Errors
    ///
    /// `read` returns the variable's name for another word than `held` and `published`.
    pub(crate) fn read(var: Var<'_>) -> Result<Option<Self>, String> {
        match word(var, FORM)?.as_deref() {
            None => Ok(None),
            Some("held") => Ok(Some(Self::Held)),
            Some("published") => Ok(Some(Self::Published)),
            Some(_) => Err(Reader::name(FORM)),
        }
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
    shown(at, (clock, limit_us), answers).map_err(|last| {
        format!("the owner of start {ordinal} stated no record for ask {number} inside the limit: {last}")
    })
}

/// `shown` reads the owner's record of the start `at` names until one `fits`.
///
/// # Errors
///
/// `shown` returns the refusal of the record, and at `limit_us` the record that stands, as its line.
fn shown(
    (dir, base, ordinal): At<'_>,
    (clock, limit_us): Clock<'_>,
    fits: impl Fn(&Record) -> bool,
) -> Result<Record, String> {
    loop {
        let record = Record::read(dir, base, ordinal)?;
        match record {
            Some(record) if fits(&record) => return Ok(record),
            last if !inside(clock, limit_us) => {
                return Err(last.map_or("no record".to_owned(), |last| instants::line(&last)));
            }
            _ => std::thread::sleep(WATCH),
        }
    }
}

/// Whether `record` shows the pass or the lane held at the stage of `instant`.
pub(super) fn held_at(record: &Record, instant: Instant) -> bool {
    (record.pass.as_ref()).is_some_and(|pass| pass.held && pass.stage == instant.word())
}

pub(crate) fn capture_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    let read = stated_as(var, caller).and_then(|exercise| Ok((exercise, Given::read(var)?)));
    match read {
        Ok((exercise, given)) => capturing(&exercise, &given, &mut clock_us, &mut Printed),
        Err(why) => usage(&why),
    }
}

/// `capturing` asks the owner of the cycle's last start for a pass, watches for the record of the hold at
/// `given`'s instant, prints `HELD` with that record and then `INSTANT` with the word on a line of its own, and
/// waits until it is ended or the command's limit passes.
///
/// With no instant it asks the owner for nothing and exits 0. It exits 2 for an instant that is no pass instant
/// and where `given` is not what the last start was armed with; 1 where the owner answers no ask, holds no pass
/// or shows no hold at the instant's stage inside the limit; and 0 at the limit behind the two lines.
pub(crate) fn capturing(
    exercise: &Exercise,
    given: &Given,
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
) -> i32 {
    let Some(instant) = given.instant else {
        return 0;
    };
    let name = Reader::name(instants::INSTANT);
    if !instant.pass() {
        return usage(&format!("{name}: capture holds a pass at a pass instant"));
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let last = match armed_start(dir, base, given) {
        Ok(last) => last,
        Err(why) => return usage(&why),
    };
    let at: At<'_> = (dir, base, last);
    let held = window(clock, base.limit_s).and_then(|limit_us| {
        let let_go = wanted(at, Want::Pass, (&mut *clock, limit_us))?;
        if let_go.pass.is_none() {
            return Err(format!(
                "the owner of start {last} holds no pass: it stands behind an earlier start"
            ));
        }
        let held = shown(at, (&mut *clock, limit_us), |record| {
            held_at(record, instant)
        });
        let held = held.map_err(|last| {
            format!(
                "the pass did not hold at {} inside the limit: {last}",
                instant.word()
            )
        })?;
        Ok((held, limit_us))
    });
    let (held, limit_us) = match held {
        Ok(held) => held,
        Err(why) => return failed(&why),
    };
    let relayed = tagged(out, "HELD", instants::line(&held).trim_end())
        .and_then(|()| tagged(out, "INSTANT", instant.word()));
    if let Err(error) = relayed {
        return failed(&format!("standard output: {:?}", error.kind()));
    }
    while inside(clock, limit_us) {
        std::thread::sleep(WATCH);
    }
    0
}

/// `mutation` returns the acts a mutation sends behind the rows of `ledger`, which must end directly ahead of the
/// fill of the pattern's last key: that fill, and behind it the pattern's acts in order.
///
/// Under `publish-submitted` it is the next invalidation alone. Else it is every act through the first refill
/// and through the first invalidation of a key that takes no refill, whichever comes later, so a fill, an
/// invalidation and a refill land.
///
/// # Errors
///
/// `mutation` returns an error where the ledger's rows are not the pattern's acts up to the last key's fill,
/// and where the acts behind that fill hold no invalidation or, outside `publish-submitted`, no key of one of
/// the two fates.
pub(super) fn mutation(
    pattern: &Pattern,
    ledger: &Ledger,
    instant: Option<Instant>,
) -> Result<Vec<Act>, String> {
    let acts = pattern.acts();
    let rows = (ledger.lines.iter()).map(|line| (line.op, line.key, line.version));
    let sent = acts.iter().map(|act| (act.op, act.key, act.version));
    let left = (ledger.lines.len() as u64).checked_add(1) == Some(pattern.keys);
    if !left || !rows.eq(sent.take(ledger.lines.len())) {
        return Err(format!(
            "the ledger does not end ahead of the last key's fill: fill leaves it under {}={MUTATION}",
            Reader::name(LEAVE)
        ));
    }
    let rest = &acts[ledger.lines.len()..];
    let behind = rest.get(1..).unwrap_or_default();
    let gone = |act: &Act| act.op == Op::Invalidate;
    let through = match instant {
        Some(Instant::PublishSubmitted) => behind.iter().position(gone),
        _ => {
            let refill = behind.iter().position(|act| act.op == Op::Fill);
            let unfilled = |act: &Act| gone(act) && pattern.fate(act.key) == Fate::Invalidated;
            refill
                .zip(behind.iter().position(unfilled))
                .map(|(refill, gone)| refill.max(gone))
        }
    };
    let through = through.ok_or(
        "the acts behind the last key's fill hold no key that is refilled or none that is invalidated for good",
    )?;
    Ok(rest[..through + 2].to_vec())
}

/// `acted` sends `act` and appends its ledger row behind the owner's acknowledgment under `session`.
///
/// # Errors
///
/// `acted` returns the ledger's refusal of the row, the channel's error, and an error for an answer that is no
/// acknowledgment under `session`.
fn acted(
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

/// What a command reads of its cycle ahead of its first send: the pattern, the last start with its accepted
/// session, and the ledger with its book.
struct Cycle {
    pattern: Pattern,
    last: u64,
    opening: Opening,
    session: u64,
    ledger: Ledger,
    book: Book,
}

impl Cycle {
    /// # Errors
    ///
    /// `read` returns the refusal of an input or of a record of the cycle, and an error for a last start whose
    /// open was refused and for a cycle that holds no ledger.
    fn read(exercise: &Exercise) -> Result<Self, String> {
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        outside_state(&base.state, &[("WORKLOAD", exercise.workload.as_path())])?;
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload)?;
        let (last, opening) = last_open(exercise, &workload)?;
        let session = match (opening.open, opening.session) {
            (Opened::Warm | Opened::Cold, Some(session)) => session,
            _ => return Err("the last start's open was refused".to_owned()),
        };
        let (ledger, book) = Book::open(dir, &exercise.header())?
            .ok_or("the cycle holds no ledger: a fill writes it")?;
        Ok(Self {
            pattern,
            last,
            opening,
            session,
            ledger,
            book,
        })
    }
}

pub(crate) fn mutate_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    let read = stated_as(var, caller).and_then(|exercise| Ok((exercise, Given::read(var)?)));
    match read {
        Ok((exercise, given)) => mutating(&exercise, &given, commands::remote, &mut clock_us),
        Err(why) => usage(&why),
    }
}

/// `mutating` sends the acts [`mutation`] names behind the cycle's fill, while the pass is held.
///
/// At `walk-done` and `units-verified`, and with no instant, each act is acknowledged and takes its ledger row,
/// and the command returns once the owner's record counts every acknowledged act as owed, so the journal record
/// of every fill it sent lies inside the persisted prefix. At `publish-submitted` it sends the fill, waits until
/// the record counts it as owed, and sends the invalidation, which a held lane leaves unacknowledged and without
/// a row; it returns once the record shows that invalidation taken with its removal's journal record inside the
/// persisted prefix, or at its limit with the record as it stands.
///
/// It exits 2, ahead of its first send, for another instant, where `given` is not what the last start was armed
/// with, for a refused input or record, and where [`mutation`] names no acts. It exits 1 where the record does
/// not show the pass held at the instant's stage, where the owner refuses an act or acknowledges the
/// invalidation of `publish-submitted`, and where the acts are not owed at the limit.
pub(crate) fn mutating<C: Call>(
    exercise: &Exercise,
    given: &Given,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> i32 {
    let lands = [
        Instant::WalkDone,
        Instant::UnitsVerified,
        Instant::PublishSubmitted,
    ];
    if given
        .instant
        .is_some_and(|instant| !lands.contains(&instant))
    {
        let name = Reader::name(instants::INSTANT);
        return usage(&format!(
            "{name}: a mutation lands at walk-done, units-verified or publish-submitted"
        ));
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let read = armed_start(dir, base, given).and_then(|_| {
        let cycle = Cycle::read(exercise)?;
        let acts = mutation(&cycle.pattern, &cycle.ledger, given.instant)?;
        Ok((cycle, acts))
    });
    let (mut cycle, acts) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let at: At<'_> = (dir, base, cycle.last);
    let landed = window(clock, base.limit_s).and_then(|limit_us| {
        if let Some(instant) = given.instant {
            let record = wanted(at, Want::Record, (&mut *clock, limit_us))?;
            if !held_at(&record, instant) {
                let line = instants::line(&record);
                return Err(format!(
                    "the pass is not held at {}: {line}",
                    instant.word()
                ));
            }
        }
        let mut call = connect(exercise, &cycle.pattern, &cycle.opening)?;
        let held_lane = given.instant == Some(Instant::PublishSubmitted);
        let (acknowledged, unanswered) = acts.split_at(acts.len() - usize::from(held_lane));
        for act in acknowledged {
            acted(
                &mut call,
                &mut cycle.book,
                &cycle.pattern,
                *act,
                cycle.session,
            )?;
        }
        let acked = (cycle.ledger.lines.len() + acknowledged.len()) as u64;
        settled(at, acked, clock)?;
        match unanswered.first() {
            None => Ok(()),
            Some(act) => taken(at, (&mut call, &mut cycle), *act, clock),
        }
    });
    landed.map_or_else(|why| failed(&why), |()| 0)
}

/// `taken` sends the invalidation `act` to an owner whose lane is held and waits, to the command's limit, for the
/// record that shows it taken with its removal's journal record inside the persisted prefix. The call returns
/// once the owner gives the unacknowledged act up.
///
/// # Errors
///
/// `taken` returns the ledger's refusal of a row for the act and the refusal of the owner's record. Where the
/// owner acknowledges the act, its lane is not held: `taken` appends the row and returns an error.
fn taken<C: Call>(
    at: At<'_>,
    (call, cycle): (&mut C, &mut Cycle),
    act: Act,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<(), String> {
    let (book, pattern) = (&mut cycle.book, &cycle.pattern);
    book.room(act.op, act.key, act.version, cycle.session)?;
    let reply = call.call(asked(pattern, act.op, act.key, act.version));
    if let Ok(reply) = &reply
        && reply.replied == Replied::Acked
    {
        book.append(act.op, act.key, act.version, reply.session)?;
        return Err(format!(
            "the owner acknowledged {act:?}: its lane is not held"
        ));
    }
    let inside_prefix = Removal {
        key: act.key,
        version: act.version,
        persisted: true,
    };
    let limit_us = window(clock, at.1.limit_s)?;
    loop {
        let record = wanted(at, Want::Record, (&mut *clock, limit_us))?;
        if record.removal == Some(inside_prefix) || !inside(clock, limit_us) {
            return Ok(());
        }
        std::thread::sleep(WATCH);
    }
}

pub(crate) fn settle_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    let read = stated_as(var, caller).and_then(|exercise| Ok((exercise, Form::read(var)?)));
    match read {
        Ok((exercise, form)) => settling(&exercise, form, commands::remote, &mut clock_us),
        Err(why) => usage(&why),
    }
}

/// `settling` ends the hold in the cycle's `form`. With no form and in the form `held` it does nothing and exits
/// 0: the kill lands on the held pass.
///
/// In the form `published` it asks the owner of the cycle's last start to release the hold and waits until the
/// record shows the pass's Publish committed. Where the record names an invalidation that stands taken and not
/// acknowledged, it sends that invalidation again, appends its ledger row behind the acknowledgment and asks for
/// the record once more, which then names none. It exits 2 for a refused input or record of the cycle, and 1
/// where the owner holds no pass, the Publish is not committed inside the limit or the owner does not
/// acknowledge the invalidation sent again.
pub(crate) fn settling<C: Call>(
    exercise: &Exercise,
    form: Option<Form>,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> i32 {
    if form != Some(Form::Published) {
        return 0;
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let mut cycle = match Cycle::read(exercise) {
        Ok(cycle) => cycle,
        Err(why) => return usage(&why),
    };
    let at: At<'_> = (dir, base, cycle.last);
    let settled = window(clock, base.limit_s).and_then(|limit_us| {
        let mut record = wanted(at, Want::Release, (&mut *clock, limit_us))?;
        let committed = |record: &Record| {
            let pass = record.pass.as_ref().ok_or("the owner holds no pass")?;
            Ok::<_, String>(pass.committed.is_some())
        };
        while !committed(&record)? {
            if !inside(clock, limit_us) {
                let line = instants::line(&record);
                return Err(format!(
                    "the released pass committed no Publish inside the limit: {line}"
                ));
            }
            std::thread::sleep(WATCH);
            record = wanted(at, Want::Record, (&mut *clock, limit_us))?;
        }
        let Some(removal) = record.removal else {
            return Ok(());
        };
        let again = Act {
            op: Op::Invalidate,
            key: removal.key,
            version: removal.version,
        };
        let mut call = connect(exercise, &cycle.pattern, &cycle.opening)?;
        acted(
            &mut call,
            &mut cycle.book,
            &cycle.pattern,
            again,
            cycle.session,
        )?;
        wanted(at, Want::Record, (&mut *clock, limit_us)).map(drop)
    });
    settled.map_or_else(|why| failed(&why), |()| 0)
}
