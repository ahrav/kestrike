//! `mark` for a takeover on a made mark: the boundary record of a former that a second host's preempt excluded.
//!
//! Invariants:
//!
//! - KNOWN-HERE: the record states what this host's own records show, and the two instance IDs that the caller gives. It
//!   says nothing of the preempt: the successor's fence record does, on the other host.
//! - ONE-READING: the boundary is the ledger's reading that the stream's answers share. The last row inside it and the
//!   invalidations inside it are the record's, whatever the ledger holds behind it.
//! - DECIDED-AHEAD: each rule decides ahead of the record's publication, since no second `mark` replaces a record.

use std::io::Write;

use super::super::super::cell::boundary::preempt::{Beside, Preempt, opened};
use super::super::super::cell::boundary::{Excluded, Record};
use super::super::super::cell::commands::{Var, last_open};
use super::super::super::cell::exercise::{Exercise, opened_launch, record_name};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::ledger::{Book, LEDGER};
use super::super::super::cell::measure::inside;
use super::super::super::cell::said::Deferred;
use super::super::boundary::{
    ASKED, DETACHED, LISTED, Listening, accepted, acknowledged, cells, former_ended, held,
    invalidations, locked, lodged,
};
use super::super::commands::usage;
use super::super::crash::{Timing, WATCH, filled, window};
use super::super::reading::launched;
use super::commands::{Cut, cut, unmet, untried};
use super::desk::PATIENCE_US;
use super::form::{Form, TAKEOVER, matched};
use super::late::Late;
use super::records::{Answer, Ended, Pending};
use super::verdict::taken;
use crate::failover::evidence::Pair;

/// `worded` refuses a form that has no second host, and each word of a detach: this form's cycle has none.
fn worded(var: Var<'_>, form: Form) -> Result<(String, String), String> {
    if !form.made() {
        let rule = "the former's own host takes over, so no second host bounds its acknowledgments";
        return Err(Reader::refused(TAKEOVER, form.word(), rule));
    }
    for short in [ASKED, DETACHED, LISTED[0], LISTED[1]] {
        if let Some(word) = Reader(var).set(short)? {
            let rule = "no detach stands behind a takeover on a made mark";
            return Err(Reader::refused(short, &word, rule));
        }
    }
    cells(var)
}

/// `mark` writes the boundary record of the last start, whose owner issued its commands as `own`, and prints it as one
/// line `BOUNDARY`. It first waits for that start's end record inside the command's limit, holding no lock, and goes on
/// with none where it does not come.
///
/// It exits 2 with no record for a word outside its form, a form that is not the start's, a lock that another command
/// holds, a start that began behind the wait and a record that stands. It exits 1 with no record behind a refused open,
/// and where [`marked`] refuses.
pub(in super::super) fn mark(
    var: Var<'_>,
    exercise: &Exercise,
    ((owner, form), (own, bound)): ((u32, Form), (Pair, u64)),
    (listening, timing): (Listening<'_>, Timing<'_>),
    out: &mut impl Write,
) -> i32 {
    let admitted = worded(var, form).and_then(|cells| Ok((cells, held(exercise, owner)?)));
    let (cells, (exercise, hold)) = match admitted {
        Ok(admitted) => admitted,
        Err(why) => return usage(&why),
    };
    let base = &exercise.base;
    let _said = Deferred::begin();
    // The rules on the start itself decide ahead of the wait, which can take the command's whole limit.
    let waited = start(&exercise, form).and_then(|waited| {
        awaited(base, waited.ordinal, timing).map_err(unmet)?;
        Ok(waited)
    });
    let waited = match waited {
        Ok(waited) => waited,
        Err(why) => return cut(why),
    };
    let lock = match locked(base, "mark") {
        Ok(lock) => lock,
        Err(exit) => return exit,
    };
    match marked(&exercise, &waited, (form, own, bound), cells, listening) {
        Ok((record, book)) => lodged(
            &base.state,
            waited.ordinal,
            &record,
            (book, lock, hold),
            out,
        ),
        Err(why) => cut(why),
    }
}

/// The start that `mark` waits for: its number, the digest of its record, its open's session and the launch that its open
/// states. A wipe and a launch behind
/// it can repeat the number and the session, and the digest parts the two.
#[derive(PartialEq, Eq)]
struct Start {
    ordinal: u64,
    started: String,
    session: u64,
    launch: Option<String>,
}

/// `start` is the last start, of the form `form` and with an accepted open.
///
/// # Errors
///
/// 2 for no such start and for another form, 1 for a refused open and for a start record that does not read.
fn start(exercise: &Exercise, form: Form) -> Result<Start, Cut> {
    let refused = |why: String| (2, why);
    let workload = exercise.snapshot().map_err(refused)?;
    let (ordinal, opening) = last_open(exercise, &workload).map_err(refused)?;
    matched(&exercise.base, ordinal, Some(form)).map_err(refused)?;
    let session = accepted(ordinal, &opening).map_err(unmet)?;
    let started = launched(&exercise.base.state, ordinal);
    let started = started.ok_or_else(|| unmet(format!("the record of start {ordinal}")))?;
    let launch = opened_launch(&exercise.base.state, ordinal, &exercise.base).map_err(unmet)?;
    Ok(Start {
        ordinal,
        started,
        session,
        launch,
    })
}

/// `awaited` returns behind the end record of the start `last` or at the command's limit.
fn awaited(base: &Base, last: u64, (clock, pause): Timing<'_>) -> Result<(), String> {
    let limit_us = window(clock, base.limit_s)?;
    while former_ended(base, last)?.is_none() && inside(clock(), limit_us) {
        pause(WATCH);
    }
    Ok(())
}

/// `marked` is the record of the start `waited`, with the ledger's lock that it was read under.
///
/// # Errors
///
/// 2 for a start that began behind the wait, another form, a ledger that another writer holds and one whose last row has no
/// line feed ([`Book::whole`]). 1 for a refused open; for a pending
/// record that is no evidence of the start, that states another launch than the start's open record, that is of a further stream of its tenure, that states no one reading of the ledger, no end of its stream or no four
/// writes out together, or whose stream ended with no write on its way ([`Pending::in_flight`]); for a write with no
/// terminal where no end of the start is on record, since the disk states the stream's end once more behind the last one
/// and the boundary names that record by its digest; in the form `refused` for a late record that is absent, no late
/// attempt or of an earlier ask than the pending record, since the disk makes it at the hand-back behind its last ask, or
/// in which the device accepted a command, which `late` tells; and
/// for a ledger that does not open with the reading or holds no fill inside it, for which `probe` could ask.
fn marked<'e>(
    exercise: &'e Exercise,
    waited: &Start,
    (form, own, bound): (Form, Pair, u64),
    (former, successor): (String, String),
    listening: Listening<'_>,
) -> Result<(Record, impl Sized + use<'e>), Cut> {
    let refused = |why: String| (2, why);
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let last = waited.ordinal;
    let stands = start(exercise, form)?;
    if stands != *waited {
        return Err(refused(format!(
            "start {} began behind the wait for the end of start {last}",
            stands.ordinal
        )));
    }
    let listened = listening(dir).map_err(unmet)?;
    let former_end = former_ended(base, last).map_err(unmet)?;

    let absent = |kind: &str| unmet(format!("{} does not stand", record_name(kind, last)));
    let pending = taken::<Pending>(base, last, bound).map_err(unmet)?;
    let pending = pending.ok_or_else(|| absent(Pending::KIND))?;
    pending.listed(form).map_err(unmet)?;
    // The record holds the digest of its start's record beside the launch of the disk that wrote it, and the boundary
    // states that digest beside the launch of the open record. So the two launches are one, or the open record is
    // another launch's. A record of an earlier build states no launch, and is held to none.
    if pending.launch.is_some() && pending.launch != waited.launch {
        return Err(unmet(format!(
            "{} is of another launch than the open record of start {last}",
            record_name(Pending::KIND, last)
        )));
    }
    // The second host starts behind the first stream's answer, and a further stream takes a reading of its own there. The
    // tenure numbers its blocks from 1, so the first block of a further one has a later number.
    if pending.first != 1 {
        return Err(unmet(format!(
            "{} is of a further stream of its tenure: the second host's start waited on the first one's answer",
            record_name(Pending::KIND, last)
        )));
    }
    if pending.ended.is_none() {
        return Err(unmet(format!(
            "{} states no end of its stream: nothing shows yet that a preempt met it",
            record_name(Pending::KIND, last)
        )));
    }
    if !pending.together || !pending.in_flight() {
        return Err(unmet(format!(
            "{} shows no write on its way at the stream's end, so no preempt met one",
            record_name(Pending::KIND, last)
        )));
    }
    let out = |ended: &Ended| ended.outstanding > 0;
    if former_end.is_none() && pending.ended.as_ref().is_some_and(out) {
        return Err(unmet(format!(
            "{} counts a write with no terminal and no end of the start is on record, so the disk can state that end once more",
            record_name(Pending::KIND, last)
        )));
    }
    // The disk tries nothing late in the form `foreign`, so a record there is of a former that the form does not describe.
    if form == Form::Foreign {
        untried(base, last, form)?;
    }
    if form == Form::Refused {
        let late = taken::<Late>(base, last, bound).map_err(unmet)?;
        let late = late.ok_or_else(|| absent(Late::KIND))?;
        late.judged(own, PATIENCE_US).map_err(unmet)?;
        if late.of.ask < pending.of.ask {
            return Err(unmet(format!(
                "{} names an earlier ask than the stream's record",
                record_name(Late::KIND, last)
            )));
        }
        if !late.exact() {
            return Err(unmet(format!(
                "{} states a command that the device accepted: the command late tells it",
                record_name(Late::KIND, last)
            )));
        }
    }

    let (whole, _, book) = acknowledged(dir, exercise, Book::whole).map_err(refused)?;
    let reading = pending.reading().ok_or_else(|| absent(LEDGER))?;
    let read = book.as_ref().and_then(|(ledger, _)| {
        let (rows, _) = opened(&dir.join(LEDGER), &reading).ok()?;
        let mut ledger = ledger.clone();
        ledger.lines.truncate(usize::try_from(rows?).ok()?);
        Some(ledger)
    });
    let ledger = read.ok_or_else(|| {
        unmet(
            "the ledger does not open with the reading that the stream's record states".to_owned(),
        )
    })?;
    if filled(&ledger).is_empty() {
        return Err(unmet(
            "the ledger holds no fill ahead of the pending answer, so probe has no key to ask for"
                .to_owned(),
        ));
    }
    let last_acknowledged = (whole.zip(ledger.lines.last())).map(|(mut last, line)| {
        (last.seq, last.key) = (line.seq, line.key);
        last
    });
    let record = Record {
        run: base.run.clone(),
        cycle: base.cycle,
        former: (former, waited.session),
        successor: (successor, None),
        last_acknowledged,
        invalidated: invalidations(&ledger),
        excluded: Excluded::Preempt(Preempt {
            form: form.word().to_owned(),
            ordinal: last,
            started: pending.of.started.clone(),
            launch: waited.launch.clone(),
            stream: pending.digest(),
            pending: reading,
            listened,
            ledger: None,
            beside: Beside::default(),
        }),
        replies: Vec::new(),
        silent: None,
        former_end,
        former_end_refused: None,
    };
    Ok((record, book))
}
