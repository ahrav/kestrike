//! The recording disk's desk: the ask that the owner's last look found, and the records of the disk that wait for
//! their publication. The disk runs inside the cache's pick of completions, which may not block, so there it reads and
//! writes the desk alone. The owner's turn does what reaches the state directory, on the thread that also picks: at most
//! once in [`ASK_PERIOD_US`] it reads the ask and the open record, and it publishes each record that waits, with its
//! syncs. The next pick waits for that turn, so a slow state directory delays it, and the owner's next Report.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use super::super::super::cell::commands::told;
use super::super::super::cell::exercise::{opening, record_name};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::owner::Opened;
use super::super::super::cell::state;
use super::super::instants::{ASK_PERIOD_US, line, recorded};
use super::records::{ASK, Act, Answer, Ask};

/// How long the disk waits for the terminals of its own writes when the tenure hands its driver back.
pub(crate) const PATIENCE_US: u64 = 1_000_000;

/// What arms a tenure's disk: where its records go and whose they are, the end of the tenure's shape in bytes, the
/// clock its records state and [`PATIENCE_US`], which a case shortens where nothing runs its device at the hand-back.
pub(crate) struct Armed {
    pub(crate) dir: PathBuf,
    pub(crate) base: Base,
    pub(crate) ordinal: u64,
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

/// `Turning` removes its thread's desk at its drop, on return and on unwind.
#[must_use = "the thread's desk is removed when this guard drops"]
pub(super) struct Turning(std::marker::PhantomData<*const ()>);

impl Drop for Turning {
    fn drop(&mut self) {
        TURNS.take();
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
/// `answered` is the number of the last ask the disk took. `refused` is set once an ask that the disk does not take was
/// told. `waits` holds at most one record of a kind. `unconfirmed` is set once a record's publication failed: nothing
/// is published behind that, since the entry at the record's name can then be another writer's.
pub(super) struct Desk {
    pub(super) armed: Armed,
    pub(super) asked: Option<Ask>,
    pub(super) answered: u64,
    looked_us: u64,
    refused: bool,
    waits: Vec<(Act, String)>,
    pub(super) unconfirmed: bool,
}

impl From<Armed> for Shared {
    fn from(armed: Armed) -> Self {
        Self::new(RefCell::new(Desk {
            armed,
            asked: None,
            answered: 0,
            looked_us: 0,
            refused: false,
            waits: Vec::new(),
            unconfirmed: false,
        }))
    }
}

impl Desk {
    /// `turned` is the disk's part of the owner's turn: a look for an ask, and behind it the publication of what
    /// waits.
    pub(super) fn turned(&mut self) {
        if let Some(now) = (self.armed.clock)() {
            self.look(now);
        }
        self.publish();
    }

    /// `look` reads the directory for an ask at most once in [`ASK_PERIOD_US`]. An ask stands for a later look where the
    /// start's open record does not stand yet, where the disk finds no free buffer for it, and where the disk does not
    /// take it now. The disk takes no ask for the stream once that has ceased, at this look or a later one. An ask of
    /// another session than the accepted open's is told once and taken by no look.
    fn look(&mut self, now: u64) {
        if now.saturating_sub(self.looked_us) < ASK_PERIOD_US {
            return;
        }
        self.looked_us = now;
        self.asked = self.due().unwrap_or_else(|why| {
            if !std::mem::replace(&mut self.refused, true) {
                told(format_args!("{why}"));
            }
            None
        });
    }

    /// `due` is an ask that the disk has not taken, of the session that the start's accepted open record states.
    fn due(&self) -> Result<Option<Ask>, String> {
        let Armed {
            dir, base, ordinal, ..
        } = &self.armed;
        let ask = recorded::<Ask>(dir, ASK, *ordinal, base)?;
        let Some(ask) = ask.filter(|ask| ask.of.ask > self.answered) else {
            return Ok(None);
        };
        let Some((open, _)) = opening(dir, *ordinal, base)? else {
            return Ok(None);
        };
        if open.open == Opened::Refused || open.session != Some(ask.of.session) {
            let name = record_name(ASK, *ordinal);
            return Err(format!(
                "{name} is of another session than the start's accepted open"
            ));
        }
        Ok(Some(ask))
    }

    /// `put` leaves `record` for the next publication, in the place of one of its kind that waits.
    pub(super) fn put<T: Answer>(&mut self, record: &T) {
        self.waits.retain(|(waiting, _)| *waiting != T::ACT);
        self.waits.push((T::ACT, line(record)));
    }

    /// `publish` writes each record that waits, in the order the disk left them. The owner's turn calls it, and the
    /// hand-back of the driver, behind which no turn comes.
    pub(super) fn publish(&mut self) {
        for (act, record) in std::mem::take(&mut self.waits) {
            if self.unconfirmed {
                return;
            }
            let name = record_name(act.kind(), self.armed.ordinal);
            if let Err(error) = state::publish(&self.armed.dir, &name, record.as_bytes()) {
                told(format_args!("{name}: {:?}", error.kind()));
                self.unconfirmed = true;
            }
        }
    }
}
