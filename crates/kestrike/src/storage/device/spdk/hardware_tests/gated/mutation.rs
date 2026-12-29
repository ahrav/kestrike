//! A mutation lands behind a fill that left the cycle's last key unsent: `mutate` sends the pattern's next acts to
//! the gated owner, and `settle` takes the word of the exercise's form.
//!
//! Invariants:
//!
//! - PATTERN-NEXT: `mutate` sends acts of the cycle's pattern alone, in the pattern's order, from the first act
//!   the ledger lacks. It sends none unless the ledger's rows are the pattern's acts ahead of the first fill of
//!   the last key, each once in order under the session of the last start's open, as [`unsent`] reads them.
//! - BOTH-FATES: the acts end at the later of the first refill and the first invalidation of a key that takes no
//!   refill, as [`through_both`] reads them. Where the acts behind the last key's fill hold no refill or no such
//!   invalidation, `mutate` exits 2 ahead of its connection.
//! - ROW-BEHIND-ACK: each act takes its ledger row behind the owner's acknowledgment under that session, through
//!   the cell's [`acted`], and `mutate` exits 0 only once the owner's record counts as many acknowledged acts as
//!   the ledger holds rows and each of them as owed.
//! - FORM-WORDED: `settle` takes one of the two words of [`Form`] from `KESTRIKE_CELL_FORM` and refuses an unset
//!   variable and every other value ahead of any read of the cycle.

use std::io::Write;

use serde_json::json;

use super::super::cell::channel::Call;
use super::super::cell::commands::{self, Var, last_open, outside_state};
use super::super::cell::exercise::{Exercise, acted, clean, end_status, last_start};
use super::super::cell::inputs::Reader;
use super::super::cell::ledger::{Book, Ledger};
use super::super::cell::measure::tagged;
use super::super::cell::ops::Op;
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Pattern};
use super::super::cell::rules::{Opening, unwritten};
use super::super::cell::said::Deferred;
use super::commands::usage;
use super::crash::{Timing, failed, settled};

/// The short name of the variable that hands `settle` the word of the exercise's form.
pub(crate) const FORM: &str = "FORM";

/// `unsent` returns the acts of `pattern` that a fill left unsent: the first fill of the last key and every act
/// behind it, in the pattern's order.
///
/// # Errors
///
/// `unsent` returns an error where the rows of `ledger` are not the pattern's acts ahead of that fill, each once
/// in order under `session`: a ledger that holds that fill or lacks an earlier act, one that holds a row of no
/// act of the pattern, and one that holds a row under another session.
pub(super) fn unsent(pattern: &Pattern, ledger: &Ledger, session: u64) -> Result<Vec<Act>, String> {
    let (last, rows) = (pattern.keys - 1, ledger.lines.len());
    let fill = (pattern.steps()).position(|act| (act.op, act.key) == (Op::Fill, last));
    let left = fill == Some(rows)
        && unwritten(pattern, ledger) == pattern.steps().nth(rows)
        && ledger.lines.iter().all(|line| line.session == session);
    match left {
        true => Ok(pattern.steps().skip(rows).collect()),
        false => Err(format!(
            "the ledger's rows are not the pattern's acts ahead of the first fill of key {last}, each once in \
             order under session {session}: mutate sends what a fill left unsent"
        )),
    }
}

/// `through_both` returns the acts that `mutate` sends of `unsent`, the acts that [`unsent`] returns: the fill of
/// the last key, and behind it each act through the first refill and through the first invalidation of a key
/// that takes no refill, whichever comes later. It returns `None` where the acts behind that fill hold no refill
/// or no such invalidation.
pub(super) fn through_both(unsent: &[Act]) -> Option<&[Act]> {
    let behind = unsent.get(1..)?;
    let refilled = |at: usize, key: u64| {
        let later = &behind[at..];
        later.iter().any(|act| (act.op, act.key) == (Op::Fill, key))
    };
    let refill = behind.iter().position(|act| act.op == Op::Fill)?;
    let gone = (behind.iter().enumerate())
        .position(|(at, act)| act.op == Op::Invalidate && !refilled(at, act.key))?;
    Some(&unsent[..=1 + refill.max(gone)])
}

/// `through_invalidation` returns the first two acts of `unsent`, the acts that [`unsent`] returns, where the
/// second is an invalidation: the fill of the last key and the invalidation that the pattern orders next. It
/// returns `None` where no invalidation stands directly behind that fill; the pattern orders every first fill
/// ahead of any invalidation, so `None` says that the pattern invalidates no key.
pub(super) fn through_invalidation(unsent: &[Act]) -> Option<[Act; 2]> {
    match unsent {
        [fill, gone, ..] if gone.op == Op::Invalidate => Some([*fill, *gone]),
        _ => None,
    }
}

/// What `mutate` reads of its cycle ahead of its connection: the pattern, the last start with its open and that
/// open's session, and the ledger with the book that appends to it.
struct Stood {
    pattern: Pattern,
    last: u64,
    opening: Opening,
    session: u64,
    ledger: Ledger,
    book: Book,
}

impl Stood {
    /// `read` reads the cycle of `exercise` in its state directory, which the caller holds.
    ///
    /// # Errors
    ///
    /// `read` returns an exit status with its reason. The status is 2 for a refused input or record of the
    /// cycle: a workload or a start history that does not read, a pattern record that is refused or absent, and
    /// a ledger that cannot be opened or is absent. It is 1 for a last start whose open was refused, whose owner
    /// has ended or whose end record is refused, each decided ahead of an absent pattern record and the ledger.
    fn read(exercise: &Exercise) -> Result<Self, (i32, String)> {
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        let refused = |why: String| (2, why);
        let workload = exercise.snapshot().map_err(refused)?;
        let (pattern, _) = exercise.shaped(&workload, None).map_err(refused)?;
        let (last, opening) = last_open(exercise, &workload).map_err(refused)?;
        clean(dir, last, &opening, base).map_err(refused)?;
        let (_, stands) = commands::patterned(exercise, &workload).map_err(refused)?;
        let session = match (opening.open, opening.session) {
            (Opened::Warm | Opened::Cold, Some(session)) => session,
            _ => return Err((1, "the last start's open was refused".to_owned())),
        };
        match end_status(dir, last, base) {
            Ok(None) => {}
            Ok(Some(status)) => {
                let ended = format!("the owner of start {last} has ended with status {status}");
                return Err((1, ended));
            }
            Err(why) => return Err((1, why)),
        }
        if !stands {
            let unfilled =
                "the cycle holds no pattern record: mutate sends what a fill left unsent";
            return Err((2, unfilled.to_owned()));
        }
        let held = Book::open(dir, &exercise.header()).map_err(refused)?;
        let (ledger, book) = held.ok_or_else(|| {
            let unfilled = "the cycle holds no ledger: mutate sends what a fill left unsent";
            (2, unfilled.to_owned())
        })?;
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

/// `mutating` sends the pattern's next acts behind a fill that left the last key unsent, under its own hold of
/// the state directory, which `owner` owns: it reads the cycle's records, appends its rows and asks in the
/// directory that hold pins, whatever the configured path names later.
///
/// It sends the acts that [`through_both`] reads of the acts that [`unsent`] returns, each through [`acted`],
/// which appends the act's row behind the owner's acknowledgment under the session of the last start's open.
/// Behind the last act it lets go of the ledger and asks for the owner's record, as [`settled`] does, until that
/// record counts as many acknowledged acts as the ledger holds rows and each of them as owed: an act is owed
/// once its sample of the journal's end lies at or below the persisted prefix, so each fill it sent then has its
/// journal record inside that prefix. It then prints `MUTATED` with the count of the acts it sent and the
/// session.
///
/// It exits 2 ahead of its connection for a state directory it cannot hold, for what [`Stood::read`] refuses
/// with that status, for a ledger that [`unsent`] refuses and where [`through_both`] finds no refill or no
/// invalidation of a key that takes no refill. It exits 1 for what [`Stood::read`] could not judge; for a later
/// start that stands where it reads the last start again, ahead of its dial and behind it; for a connection
/// that fails; for an act that the owner refuses, answers with no acknowledgment or answers under another
/// session, and for one whose row cannot be appended, each of which ends the sends; where [`settled`] returns
/// an error, at its limit among them; and where the line cannot be written.
pub(super) fn mutating<C: Call>(
    exercise: &Exercise,
    owner: u32,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let _said = Deferred::begin();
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
    let stood = match Stood::read(exercise) {
        Ok(stood) => stood,
        Err((2, why)) => return usage(&why),
        Err((_, why)) => return failed(&why),
    };
    let (pattern, last, session) = (&stood.pattern, stood.last, stood.session);
    let acts = unsent(pattern, &stood.ledger, session).and_then(|unsent| {
        let both = through_both(&unsent).map(<[Act]>::to_vec);
        both.ok_or_else(|| {
            "the acts behind the fill of the last key hold no refill or no invalidation of a key that takes \
             no refill: mutate lands one of each"
                .to_owned()
        })
    });
    let acts = match acts {
        Ok(acts) => acts,
        Err(why) => return usage(&why),
    };
    // The last start is read again ahead of the dial and behind it, as `reuse` reads it: a later start that
    // stands at one of the two reads ends the command ahead of its first request.
    let another = || match last_start(dir) {
        Ok(stands) if stands == last => Ok(()),
        Ok(_) => Err(format!(
            "another start than start {last} opened behind the read of its records"
        )),
        Err(error) => Err(format!("the state directory: {:?}", error.kind())),
    };
    let mut book = stood.book;
    let sent = another()
        .and_then(|()| connect(exercise, pattern, &stood.opening))
        .and_then(|mut call| {
            another()?;
            (acts.iter()).try_for_each(|act| acted(&mut call, &mut book, session, pattern, *act))
        });
    drop(book);
    let rows = (stood.ledger.lines.len() + acts.len()) as u64;
    let owed = sent.and_then(|()| settled((dir, base, last), (rows, session), (clock, pause)));
    drop(hold);
    if let Err(why) = owed {
        return failed(&why);
    }
    let line = json!({"acts": acts.len(), "session": session});
    match tagged(out, "MUTATED", &line.to_string()) {
        Ok(()) => 0,
        Err(error) => failed(&format!(
            "standard output: {:?}; the mutation's acts stand in the ledger",
            error.kind()
        )),
    }
}

/// The form of the exercise whose cycle `settle` ends, as `KESTRIKE_CELL_FORM` words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    /// The cycle is interrupted while the pass is held.
    Held,
    /// The hold is released and the Publish commits ahead of the cycle's end.
    Published,
}

impl Form {
    const ALL: [Self; 2] = [Self::Held, Self::Published];

    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::Published => "published",
        }
    }

    /// `read` takes the form's word from `KESTRIKE_CELL_FORM`.
    ///
    /// # Errors
    ///
    /// `read` returns one line that names the variable and the two words: for an unset variable and for every
    /// value but the two words, an empty one and one that is no UTF-8 among them. It reads no other variable,
    /// so a variable whose name begins with the same letters sets no form.
    pub(super) fn read(var: Var<'_>) -> Result<Self, String> {
        let word = Reader(var).set(FORM).ok().flatten();
        let named = (Self::ALL.into_iter()).find(|form| Some(form.word()) == word.as_deref());
        named.ok_or_else(|| {
            let words = Self::ALL.map(Self::word).join(", ");
            format!("{}: it admits one of {words}", Reader::name(FORM))
        })
    }
}

/// `settling` ends a cycle as the form's word of `var` says. Under `held` it reads no record of the cycle, sends
/// nothing, prints `SETTLED` with the word and returns 0, or 1 where that line cannot be written. Under
/// `published` it returns what `published` returns. Where [`Form::read`] refuses the variable it returns 2 with
/// that reader's line and calls `published` not at all.
pub(super) fn settling(var: Var<'_>, out: &mut impl Write, published: impl FnOnce() -> i32) -> i32 {
    match Form::read(var) {
        Err(why) => usage(&why),
        Ok(Form::Published) => published(),
        Ok(form @ Form::Held) => {
            let line = json!({"form": form.word()});
            match tagged(out, "SETTLED", &line.to_string()) {
                Ok(()) => 0,
                Err(error) => failed(&format!("standard output: {:?}", error.kind())),
            }
        }
    }
}
