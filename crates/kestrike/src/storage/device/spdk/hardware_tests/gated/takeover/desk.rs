//! The recording disk's desk: the ask that the owner's last look found, and the records of the disk that wait for
//! their publication. The disk runs inside the cache's pick of completions, which may not block, so there it reads and
//! writes the desk alone. The disk's part of the owner's turn runs on the thread that also picks, and it too reads and
//! writes memory alone: it hands the tenure's [`Worker`] a look, at most one in [`ASK_PERIOD_US`], and each record that
//! waits, and takes the answer at a later turn. The desk holds no path of the state directory, so neither can reach it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use super::super::super::cell::commands::told;
use super::super::super::cell::inputs::Base;
use super::super::instants::{ASK_PERIOD_US, line};
use super::form::Form;
use super::records::{Answer, Ask};
use super::worker::{Done, Exchange, Piece, Worker};

/// How long the disk waits for the terminals of its own writes when the tenure hands its driver back, and for those of a
/// displaced owner's late writes and of its late reads behind that.
pub(crate) const PATIENCE_US: u64 = 1_000_000;

/// What arms a tenure's disk: where its records go and whose they are, the form of its start, whether the tenure is the
/// former's and not the second host's, the end of the tenure's shape in bytes, the clock its records state and
/// [`PATIENCE_US`], which a case shortens where nothing runs its device at the hand-back.
pub(crate) struct Armed {
    pub(crate) dir: PathBuf,
    pub(crate) base: Base,
    pub(crate) ordinal: u64,
    pub(crate) form: Form,
    pub(crate) former: bool,
    pub(crate) ends: u64,
    pub(crate) clock: fn() -> Option<u64>,
    pub(crate) patience_us: u64,
}

/// The desk of one tenure, which its disk and its adapter share on the owner's thread.
pub(super) type Shared = Rc<RefCell<Desk>>;

thread_local! {
    /// The desk of the armed tenure that runs on this thread. It holds nothing unless [`turning`] installed one.
    pub(super) static TURNS: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

/// `Turning` removes its thread's desk at its drop and closes the desk's exchange, on return and on unwind, so the
/// worker ends behind the piece it has.
#[must_use = "the thread's desk is removed when this guard drops"]
pub(super) struct Turning(std::marker::PhantomData<*const ()>);

impl Drop for Turning {
    fn drop(&mut self) {
        if let Some(desk) = TURNS.take() {
            desk.borrow_mut().exchange.close();
        }
    }
}

/// `turning` has the owner's turns on the calling thread serve `desk`.
///
/// # Panics
///
/// If the calling thread already holds a desk.
pub(super) fn turning(desk: &Shared) -> Turning {
    let held = TURNS.replace(Some(Rc::clone(desk)));
    assert!(held.is_none(), "the thread already holds a desk");
    Turning(std::marker::PhantomData)
}

/// `turned` is the owner's turn for the thread's desk ([`Desk::turned`]). With none installed it reads [`TURNS`] and
/// returns.
pub(crate) fn turned() {
    TURNS.with_borrow(|desk| {
        if let Some(desk) = desk {
            desk.borrow_mut().turned();
        }
    });
}

/// `asked` is what the last look found, until the disk's next pick takes it or leaves it for a later look, and
/// `answered` is the number of the last ask the disk took. `looked_us` is the reading at which the last look was handed
/// over. `denied` is set once an ask that the disk does not take was told. `waits` holds at most one record of a kind.
/// `late` is whether the disk tries the named extents once more at the hand-back (LATE-LAST of `disk.rs`).
/// `unconfirmed` is set once a record's publication failed. `unwound` holds what a pick, a submit or a loss query of the
/// driver said that unwound at the hand-back.
pub(super) struct Desk {
    pub(super) late: bool,
    pub(super) clock: fn() -> Option<u64>,
    pub(super) patience_us: u64,
    exchange: Exchange<Piece, Done>,
    pub(super) asked: Option<Ask>,
    pub(super) answered: u64,
    looked_us: u64,
    denied: bool,
    waits: Vec<(&'static str, String)>,
    pub(super) unconfirmed: bool,
    pub(super) unwound: Option<String>,
}

/// `laid` lays the desk of a tenure that `armed` arms, with the worker that serves it once a thread runs it.
pub(super) fn laid(armed: Armed) -> (Shared, Worker) {
    let (exchange, worker) = Worker::new(armed.dir, armed.base, (armed.ordinal, armed.form));
    let desk = Desk {
        late: armed.former && armed.form == Form::Refused,
        clock: armed.clock,
        patience_us: armed.patience_us,
        exchange,
        asked: None,
        answered: 0,
        looked_us: 0,
        denied: false,
        waits: Vec::new(),
        unconfirmed: false,
        unwound: None,
    };
    (Rc::new(RefCell::new(desk)), worker)
}

impl Desk {
    /// `confirms` is whether each record so far was confirmed and the worker still serves, as far as its answers show. It
    /// reads the worker's last answer, so one refill can still go out behind the worker's end, and that refill stands in no
    /// record.
    pub(super) fn confirms(&self) -> bool {
        !self.unconfirmed && !self.exchange.gone
    }

    /// `turned` is the disk's part of the owner's turn. It takes the answer that the worker has ready and hands over one
    /// piece, and it never waits: while the worker has a piece, what is due keeps its place. A record goes ahead of a
    /// look, so a directory so slow that a look is always due holds back no record.
    pub(super) fn turned(&mut self) {
        if let Some(done) = self.exchange.taken() {
            self.done(done);
        }
        if self.exchange.free() {
            self.record();
        }
        if self.exchange.free()
            && let Some(now) = (self.clock)()
        {
            self.look(now);
        }
    }

    /// `settled` hands over each record that waits and takes the answer to each piece. The hand-back of the driver calls
    /// it, behind which no turn comes and no pick serves, so there the owner may wait. The count of the pieces bounds that
    /// wait, and no clock does.
    pub(super) fn settled(&mut self) {
        loop {
            if let Some(done) = self.exchange.awaited() {
                self.done(done);
            }
            if self.waits.is_empty() {
                return;
            }
            self.record();
        }
    }

    /// `look` hands over a look for an ask, at most one in [`ASK_PERIOD_US`], and none while an ask stands on the desk:
    /// so `answered` stays as it is until the look's answer is taken, and no look finds an ask that the disk took
    /// meanwhile. An ask stands for a later look where the start's open record does not stand yet, where the disk finds
    /// no free buffer for it, and where the disk does not take it now. The disk takes no ask for the stream once that has
    /// ceased, at this look or a later one. An ask of another session than the accepted open's, or of another start record
    /// than the tenure's, is told once and taken by no look.
    fn look(&mut self, now: u64) {
        if self.asked.is_some() || now.saturating_sub(self.looked_us) < ASK_PERIOD_US {
            return;
        }
        self.looked_us = now;
        let answered = self.answered;
        self.exchange.hand(Piece::Look { answered });
    }

    fn done(&mut self, done: Done) {
        match done {
            Done::Look(Ok(ask)) => self.asked = ask,
            Done::Look(Err(why)) => {
                if !std::mem::replace(&mut self.denied, true) {
                    told(format_args!("{why}"));
                }
            }
            Done::Record(Ok(unlisted)) => {
                if let Some(why) = unlisted {
                    told(format_args!("the listing of the store: {why}"));
                }
            }
            Done::Record(Err(why)) => {
                told(format_args!("{why}"));
                self.unconfirmed = true;
            }
        }
    }

    /// `put` leaves `record` for the next publication, in the place of one of its kind that waits. So the record of a
    /// stream's end takes the place of one that states the stream as running, or comes behind it where the worker has
    /// that one.
    pub(super) fn put<T: Answer>(&mut self, record: &T) {
        self.waits.retain(|(waiting, _)| *waiting != T::KIND);
        self.waits.push((T::KIND, line(record)));
    }

    /// `record` hands over the record that waits longest, if any.
    fn record(&mut self) {
        if !self.waits.is_empty() {
            let (kind, line) = self.waits.remove(0);
            self.exchange.hand(Piece::Record { kind, line });
        }
    }
}
