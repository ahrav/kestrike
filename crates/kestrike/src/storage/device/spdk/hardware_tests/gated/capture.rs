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

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Replied};
use super::super::cell::commands::{self, Var, last_open, outside_state, own_euid, stated_as};
use super::super::cell::exercise::Exercise;
use super::super::cell::inputs::Reader;
use super::super::cell::ledger::{Book, Ledger};
use super::super::cell::measure::clock_us;
use super::super::cell::ops::Op;
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Fate, Pattern};
use super::super::cell::rules::Opening;
use super::super::cell::tools::Printed;
use super::commands::usage;
use super::crash::{
    ASK_AGAIN, At, LEAVE, MUTATION, WATCH, acted, armed_start, asked, failed, inside, printed_hold,
    sessioned, settled, shown, wanted, window, word,
};
use super::instants::{self, Given, Instant, Record, Want};
use super::passes::Removal;

/// The short name of the variable of `settle`: the cycle's form.
pub(crate) const FORM: &str = "FORM";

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
        })?;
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
    if let Err(why) = printed_hold(out, &held, instant) {
        return failed(&why);
    }
    while inside(clock, limit_us) {
        std::thread::sleep(WATCH);
    }
    0
}

/// The acts of a mutation: those the owner acknowledges, in the pattern's order, and behind them the
/// invalidation that a held lane leaves unanswered, where the mutation lands under one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mutation {
    pub(super) acked: Vec<Act>,
    pub(super) unanswered: Option<Act>,
}

/// `mutation` returns the acts a mutation sends behind the rows of `ledger`, which must end directly ahead of the
/// fill of the pattern's last key: that fill, and behind it the pattern's acts in order.
///
/// Under `publish-submitted` the acts end with the next invalidation, which stays unanswered. Else they run
/// through the first refill and through the first invalidation of a key that takes no refill, whichever comes
/// later, so a fill, an invalidation and a refill land, each acknowledged.
///
/// # Errors
///
/// `mutation` returns an error for another instant; where the ledger's rows are not the pattern's acts up to the
/// last key's fill; under `publish-submitted` where no invalidation stands behind that fill; and else where the
/// acts behind it hold no key of one of the two fates.
pub(super) fn mutation(
    pattern: &Pattern,
    ledger: &Ledger,
    instant: Option<Instant>,
) -> Result<Mutation, String> {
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
    let (fill, behind) = acts[ledger.lines.len()..]
        .split_first()
        .ok_or("the pattern ends ahead of the last key's fill")?;
    let gone = |act: &Act| act.op == Op::Invalidate;
    let through = |last: usize| [&[*fill], &behind[..last]].concat();
    match instant {
        Some(Instant::PublishSubmitted) => {
            let next = behind.iter().position(gone);
            let next = next.ok_or("no invalidation stands behind the last key's fill")?;
            Ok(Mutation {
                acked: through(next),
                unanswered: Some(behind[next]),
            })
        }
        None | Some(Instant::WalkDone | Instant::UnitsVerified) => {
            let refill = behind.iter().position(|act| act.op == Op::Fill);
            let unfilled = |act: &Act| gone(act) && pattern.fate(act.key) == Fate::Invalidated;
            let last = refill
                .zip(behind.iter().position(unfilled))
                .map(|(refill, gone)| refill.max(gone));
            let last = last.ok_or(
                "the acts behind the last key's fill hold no key that is refilled or none that is \
                 invalidated for good",
            )?;
            Ok(Mutation {
                acked: through(last + 1),
                unanswered: None,
            })
        }
        Some(other) => Err(format!("no mutation lands at {}", other.word())),
    }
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
    /// `read` tells the reason and returns the exit: 2, with the usage text, for the refusal of an input or of a
    /// record of the cycle, and 1 for a last start whose open was refused and for a cycle that holds no ledger,
    /// as `reuse` exits for both.
    fn read(exercise: &Exercise) -> Result<Self, i32> {
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        let read = || {
            outside_state(&base.state, &[("WORKLOAD", exercise.workload.as_path())])?;
            let workload = exercise.snapshot()?;
            let (pattern, _) = exercise.shaped(&workload)?;
            let (last, opening) = last_open(exercise, &workload)?;
            let held = Book::open(dir, &exercise.header())?;
            Ok::<_, String>((pattern, last, opening, held))
        };
        let (pattern, last, opening, held) = read().map_err(|why| usage(&why))?;
        let session = match (opening.open, opening.session) {
            (Opened::Warm | Opened::Cold, Some(session)) => session,
            _ => return Err(failed("the last start's open was refused")),
        };
        let unfilled = || failed("the cycle holds no ledger: a fill writes it");
        let (ledger, book) = held.ok_or_else(unfilled)?;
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
/// persisted prefix, or at its limit where the record names the invalidation as taken ([`removed`]). That
/// limit opens once the owner gave the invalidation up, behind the limit of the wait for the acts to be owed.
/// The command's limit has to exceed the owner's wait for an act, 5 s: under a shorter one the call for the
/// invalidation ends with no reply and the command exits 1.
///
/// It exits 2, ahead of its first send, for another instant, where `given` is not what the last start was armed
/// with, for a refused input or record, and where [`mutation`] names no acts. It exits 1 for a last start whose
/// open was refused and for a cycle with no ledger; where the record does not show the pass held at the
/// instant's stage; where the owner refuses an act or a call ends with no reply; where the acts are not owed at
/// the limit; and at `publish-submitted` where the owner acknowledges the invalidation, whose row it then
/// appends, or the record at the limit does not name it as taken.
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
    let read = (armed_start(dir, base, given).map_err(|why| usage(&why))).and_then(|_| {
        let cycle = Cycle::read(exercise)?;
        let acts = mutation(&cycle.pattern, &cycle.ledger, given.instant);
        Ok((cycle, acts.map_err(|why| usage(&why))?))
    });
    let (mut cycle, acts) = match read {
        Ok(read) => read,
        Err(exit) => return exit,
    };
    let at: At<'_> = (dir, base, cycle.last);
    let landed = window(clock, base.limit_s).and_then(|limit_us| {
        if let Some(instant) = given.instant {
            let record = wanted(at, Want::Record, (&mut *clock, limit_us))?;
            if !held_at(&record, instant) {
                let line = instants::line(&record);
                return Err(format!(
                    "the pass is not held at {}: {}",
                    instant.word(),
                    line.trim_end()
                ));
            }
        }
        let mut call = connect(exercise, &cycle.pattern, &cycle.opening)?;
        for act in &acts.acked {
            acted(
                &mut call,
                &mut cycle.book,
                &cycle.pattern,
                *act,
                cycle.session,
            )?;
        }
        let acked = (cycle.ledger.lines.len() + acts.acked.len()) as u64;
        settled(at, acked, clock)?;
        match acts.unanswered {
            None => Ok(()),
            Some(act) => taken(at, (&mut call, &mut cycle), act, clock),
        }
    });
    landed.map_or_else(|why| failed(&why), |()| 0)
}

/// `removed` judges the record a mutation under a held lane reads behind its unanswered invalidation `act`: `None`
/// while the command waits on; `Ok` once the record names the act as taken with its removal's journal record
/// inside the persisted prefix, and at the command's limit where it names the act as taken; an error at the
/// limit where it names no such act, since the owner then took none.
pub(super) fn removed(record: &Record, act: Act, at_limit: bool) -> Option<Result<(), String>> {
    let taken =
        (record.removal).filter(|taken| (taken.key, taken.version) == (act.key, act.version));
    match taken {
        Some(Removal {
            persisted: true, ..
        }) => Some(Ok(())),
        Some(_) if at_limit => Some(Ok(())),
        None if at_limit => Some(Err(format!(
            "the owner's record does not name {act:?} as taken at the limit: {}",
            instants::line(record).trim_end()
        ))),
        _ => None,
    }
}

/// `taken` sends the invalidation `act` to an owner whose lane is held and asks for the record, at most once in
/// `ASK_AGAIN` and each ask under a limit of its own, until [`removed`] ends the wait. The call returns once the
/// owner gives the unacknowledged act up.
///
/// # Errors
///
/// `taken` returns the ledger's refusal of a row for the act, the channel's error, the refusal of the owner's
/// record and [`removed`]'s error. Where the owner acknowledges the act, its lane is not held: `taken` appends the
/// row under the open record's session and returns an error.
fn taken<C: Call>(
    at: At<'_>,
    (call, cycle): (&mut C, &mut Cycle),
    act: Act,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<(), String> {
    let (book, pattern, session) = (&mut cycle.book, &cycle.pattern, cycle.session);
    book.room(act.op, act.key, act.version, session)?;
    let reply = call.call(asked(pattern, act.op, act.key, act.version))?;
    if reply.replied == Replied::Acked {
        sessioned(&reply, session)?;
        book.append(act.op, act.key, act.version, session)?;
        return Err(format!(
            "the owner acknowledged {act:?}: its lane is not held"
        ));
    }
    let limit_us = window(clock, at.1.limit_s)?;
    loop {
        let ask_limit_us = window(clock, at.1.limit_s)?;
        let record = wanted(at, Want::Record, (&mut *clock, ask_limit_us))?;
        if let Some(waited) = removed(&record, act, !inside(clock, limit_us)) {
            return waited;
        }
        std::thread::sleep(ASK_AGAIN);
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
/// In the form `published` it asks the owner of the cycle's last start to release the hold and asks for the
/// record, at most once in `ASK_AGAIN`, until it shows the pass's Publish committed. Where the record names an
/// invalidation that stands taken and not acknowledged, it sends that invalidation again, appends its ledger row
/// behind the acknowledgment and asks for the record once more, which then names none. It exits 2 for a refused
/// input or record of the cycle, and 1 for a last start whose open was refused, for a cycle with no ledger, and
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
        Err(exit) => return exit,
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
                    "the released pass committed no Publish inside the limit: {}",
                    line.trim_end()
                ));
            }
            std::thread::sleep(ASK_AGAIN);
            let ask_limit_us = window(clock, base.limit_s)?;
            record = wanted(at, Want::Record, (&mut *clock, ask_limit_us))?;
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
        // The row stands: the last ask takes a limit of its own, so a spent window fails no settled cycle.
        let last_limit_us = window(clock, base.limit_s)?;
        wanted(at, Want::Record, (&mut *clock, last_limit_us)).map(drop)
    });
    settled.map_or_else(|why| failed(&why), |()| 0)
}
