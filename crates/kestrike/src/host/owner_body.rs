//! The [`owners`](super::owners) loop starts each [`body`] on a dedicated thread. [`body`] owns the
//! incarnation's parts, calls [`Owner::tenure`] within one unwind boundary, and releases the parts in
//! END-ORDER.
//!
//! Invariants:
//!
//! - FRAME-OWNS: [`body`]'s frame owns the place, the lock, the storage, the arena, the registration and the
//!   seat. [`Owner::tenure`] borrows the lock, the storage, the arena and the registration and takes the
//!   seat. [`bounded`] catches the tenure's unwind before the thread begins END-ORDER.
//! - END-ORDER: after the tenure returns, the thread drops the store client, closes and finalizes the
//!   storage, undoes the registration, releases the arena, drops the returned part of the seat, drops the
//!   lock, drops the place and returns its [`Ending`]. A refused start runs END-ORDER from the part it
//!   reached.
//! - SEATED-BEHIND-MAPPING: the thread calls [`Pulse::seated`] after [`Owner::arena`] returns and before
//!   [`Owner::register`].
//! - HEAD-ONCE: [`Report::rooted`] calls `head` for range 0 only, at most once per tenure.
//! - OWN-STOP: [`Held::stop`] is [`Start::stop`].
//! - SERIAL: the thread holds the [`Owner::serial`] guard during [`Owner::register`], and from
//!   [`Owner::watchdog`] until the registration's undo returns.
//! - PROOF-OF-ITS-TENURE: the undo uses [`Tenure::proof`]. When that is `None` and the registration still
//!   holds a lease of the range, the thread waits [`Owner::patience`] for a proof on [`Start::proof`]. With
//!   no proof the undo refuses and the arena stays mapped.
//! - KEPT-COUNTED: [`Entry::kept`] sums the bytes that each end of the range left mapped. [`Owner::place`]
//!   receives that sum. [`Ending::last`] is `true` when [`Owner::room`] refuses an end's bytes.

use std::cell::Cell;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use super::link::{Incarnation, Status};
use super::owners::{Cleaned, Ending, Pulse, Start, clean_up};
use super::panic_note::{Mark, PanicNote, bounded, mark};
use super::range_tenure::Stuck;
use crate::bind::OwnerLock;
use crate::failover::report::Ended;
use crate::native::{
    ArenaRegistration, DeviceStopped, RegistrationError, RegistrationStep, Watchdog,
};
use crate::storage::{
    BufferArena, DRAIN_BOUND_US, FormatId, PROOF_BOUND_US, Platform, Released, Storage, contain,
};

/// Bytes that one range's ends left mapped in this process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Kept {
    pub storage: u64,
    pub arena: u64,
}

impl Kept {
    pub fn is_none(&self) -> bool {
        self.storage == 0 && self.arena == 0
    }

    fn with(self, more: Self) -> Self {
        Self {
            storage: self.storage.saturating_add(more.storage),
            arena: self.arena.saturating_add(more.arena),
        }
    }
}

/// The [`Ending::entry`] of a range.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Entry {
    pub kept: Kept,
}

/// The part that refused a start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Place,
    Lock,
    Storage,
    Arena,
    Registration,
    /// When the undo watchdog refuses startup, the thread closes the storage and leaves the arena registered.
    Watchdog,
}

#[derive(Debug, Default)]
pub struct End {
    pub kept: Kept,
    pub undo: Option<RegistrationError>,
    pub unproven: bool,
    pub lost: bool,
    /// `note` holds the tenure's first panic.
    pub note: Option<PanicNote>,
    /// `unwound` is `true` when the tenure unwound or the drop of a value it returned unwound.
    pub unwound: bool,
    pub struck: bool,
    pub stuck: Vec<Stuck>,
}

impl End {
    pub fn holds(&self) -> Option<String> {
        if !self.unproven {
            return None;
        }
        let Kept { storage, arena } = self.kept;
        let causes: Vec<String> = self.stuck.iter().map(Stuck::to_string).collect();
        let cause = match (&causes[..], self.undo) {
            ([], Some(undo)) => format!("its undo ended {undo:?}"),
            ([], None) => "its teardown passed its deadline".to_owned(),
            (causes, _) => causes.join("; "),
        };
        Some(format!(
            "{arena} bytes of its arena and {storage} bytes of its storage, since {cause}"
        ))
    }
}

/// A tenure reports its statuses and its roots through a `Report`.
pub struct Report<'r> {
    owner: usize,
    pulse: &'r Pulse,
    last: Cell<Option<Status>>,
    rooted: Cell<bool>,
}

impl<'r> Report<'r> {
    fn new(owner: usize, pulse: &'r Pulse) -> Self {
        Self {
            owner,
            pulse,
            last: Cell::new(None),
            rooted: Cell::new(false),
        }
    }

    /// `Report::status` forwards `status` to [`Pulse::status`]; `Report::closing` forwards the most recent status
    /// again.
    pub fn status(&self, status: &Status) {
        self.last.set(Some(*status));
        self.pulse.status(status);
    }

    /// When `owner == 0`, `Report::rooted` calls `head(id)` once, for the first `Some(id)` it receives.
    pub fn rooted(&self, format: Option<FormatId>, head: impl FnOnce(FormatId)) {
        if self.owner != 0 || self.rooted.get() {
            return;
        }
        if let Some(format) = format {
            self.rooted.set(true);
            head(format);
        }
    }

    fn closing(&self) {
        if let Some(status) = self.last.get() {
            self.pulse.status(&status);
        }
    }
}

pub struct Held<'l, 'f, 'a, O: Owner + ?Sized> {
    pub owner: usize,
    pub incarnation: Incarnation,
    pub ended: Option<Ended>,
    pub unsettled: bool,
    pub lock: &'l OwnerLock,
    pub storage: &'f Storage<O::Platform>,
    pub arena: &'a BufferArena<O::Platform>,
    pub registration: &'f mut ArenaRegistration<'a>,
    pub seat: O::Seat,
    pub stop: &'f AtomicBool,
    pub report: &'f Report<'f>,
    pub panics: Mark,
}

pub struct Tenure<C, R> {
    pub label: Option<Ended>,
    pub planned: bool,
    /// [`body`] returns this value as [`Ending::done`].
    pub done: bool,
    pub unpublished: Option<Box<Status>>,
    pub client: Option<C>,
    pub returned: Option<R>,
    pub proof: Option<DeviceStopped>,
    pub stuck: Vec<Stuck>,
    pub cause: Option<String>,
}

pub(crate) const PATIENCE_US: u64 = PROOF_BOUND_US + DRAIN_BOUND_US;

pub trait Owner: Sync {
    type Platform: Platform;
    type Seat: Send;
    type Place;
    type Env;
    type Client;
    type Returned<'l>
    where
        Self: 'l;
    type Serial<'g>
    where
        Self: 'g;
    type Refusal;

    fn place(&self, owner: usize, kept: Kept) -> Result<Self::Place, Self::Refusal>;

    fn lock(&self, owner: usize) -> Result<OwnerLock, Self::Refusal>;

    fn storage(&self, owner: usize) -> Result<Storage<Self::Platform>, Self::Refusal>;

    fn env(&self) -> Self::Env;

    fn arena(&self, owner: usize) -> Result<BufferArena<Self::Platform>, Self::Refusal>;

    fn serial(&self) -> Self::Serial<'_>;

    fn register<'a>(
        &self,
        owner: usize,
        env: &'a Self::Env,
        arena: &'a BufferArena<Self::Platform>,
    ) -> Result<ArenaRegistration<'a>, Self::Refusal>;

    fn tenure<'l>(&self, held: Held<'l, '_, '_, Self>) -> Tenure<Self::Client, Self::Returned<'l>>;

    fn watchdog(&self) -> Result<Watchdog, Self::Refusal>;

    fn patience(&self) -> Duration {
        Duration::from_micros(PATIENCE_US)
    }

    fn port_stopped(&self, _owner: usize) -> bool {
        false
    }

    fn settled(&self, _owner: usize) -> bool {
        false
    }

    fn holds(&self, _owner: usize) -> Option<String> {
        None
    }

    fn room(&self, place: &mut Self::Place, kept: Kept) -> bool;

    fn refused(&self, owner: usize, step: Step, refusal: Self::Refusal);

    fn cause(&self, _owner: usize) -> Option<String> {
        None
    }

    fn ended(&self, owner: usize, end: End);
}

struct Told<'t> {
    at: usize,
    incarnation: Incarnation,
    ended: Option<Ended>,
    unsettled: bool,
    stop: &'t AtomicBool,
    report: &'t Report<'t>,
    proof: &'t Receiver<DeviceStopped>,
    panics: Mark,
}

struct Ran {
    label: Option<Ended>,
    planned: bool,
    done: bool,
    unpublished: Option<Box<Status>>,
    end: End,
}

fn closed<P: Platform>(storage: &mut Storage<P>) -> u64 {
    match storage.close_out() {
        Ok(()) => 0,
        Err(_) => storage.mapped_bytes() as u64,
    }
}

fn released<P: Platform>(arena: BufferArena<P>) -> u64 {
    match arena.release() {
        Ok(Released::Complete) => 0,
        Ok(Released::Retained(mapping)) => mapping.len as u64,
        Err(blocked) => {
            let extent = blocked.arena.backing().extent() as u64;
            std::mem::forget(blocked.arena);
            extent
        }
    }
}

fn dropped<T>(value: T, end: &mut End) {
    end.unwound |= contain(|| drop(value)).is_err();
}

pub fn body<O: Owner>(
    owner: &O,
    start: Start<'_, O::Seat, Entry>,
    lost: &dyn Fn() -> bool,
) -> Ending<Entry> {
    let Start {
        owner: at,
        incarnation,
        ended,
        unsettled,
        seat,
        entry,
        stop,
        pulse,
        proof,
    } = start;
    let carried = entry.map_or_else(Kept::default, |entry| entry.kept);
    let report = Report::new(at, pulse);
    let panics = mark(at);
    let told = Told {
        at,
        incarnation,
        ended,
        unsettled,
        stop,
        report: &report,
        proof: &proof,
        panics,
    };
    let mut ran = Ran {
        label: Some(Ended::Fault),
        planned: false,
        done: false,
        unpublished: None,
        end: End::default(),
    };
    let mut last = false;
    match owner.place(at, carried) {
        Err(refusal) => {
            owner.refused(at, Step::Place, refusal);
            dropped(seat, &mut ran.end);
        }
        Ok(mut place) => {
            match owner.lock(at) {
                Err(refusal) => {
                    owner.refused(at, Step::Lock, refusal);
                    dropped(seat, &mut ran.end);
                }
                Ok(lock) => {
                    locked(owner, &lock, seat, &told, &mut ran);
                    dropped(lock, &mut ran.end);
                }
            }
            let again = !ran.end.unproven && !ran.done && !owner.settled(at) && !lost();
            if again && !ran.end.kept.is_none() {
                last = !owner.room(&mut place, ran.end.kept);
            }
            dropped(place, &mut ran.end);
        }
    }
    let Ran {
        mut label,
        mut planned,
        done,
        unpublished,
        mut end,
    } = ran;
    end.struck = end.note.is_some() || end.unwound || panics.struck();
    if end.unwound {
        (label, planned) = (Some(Ended::Rerun), false);
    }
    let (kept, held) = (carried.with(end.kept), end.unproven);
    let lost = end.lost;
    let done = done || owner.settled(at);
    owner.ended(at, end);
    Ending {
        label,
        planned,
        unpublished,
        entry: Some(Entry { kept }),
        last,
        held,
        lost,
        done,
    }
}

fn locked<O: Owner>(owner: &O, lock: &OwnerLock, seat: O::Seat, told: &Told<'_>, ran: &mut Ran) {
    let at = told.at;
    let mut storage = match owner.storage(at) {
        Ok(storage) => storage,
        Err(refusal) => {
            owner.refused(at, Step::Storage, refusal);
            return dropped(seat, &mut ran.end);
        }
    };
    let env = owner.env();
    let arena = match owner.arena(at) {
        Ok(arena) => arena,
        Err(refusal) => {
            owner.refused(at, Step::Arena, refusal);
            ran.end.kept.storage = closed(&mut storage);
            return dropped(seat, &mut ran.end);
        }
    };
    told.report.pulse.seated();
    let registered = {
        let _serial = owner.serial();
        owner.register(at, &env, &arena)
    };
    let returned = match registered {
        Err(refusal) => {
            owner.refused(at, Step::Registration, refusal);
            ran.end.kept.storage = closed(&mut storage);
            dropped(seat, &mut ran.end);
            None
        }
        Ok(mut registration) => {
            let held = Held {
                owner: at,
                incarnation: told.incarnation,
                ended: told.ended,
                unsettled: told.unsettled,
                lock,
                storage: &storage,
                arena: &arena,
                registration: &mut registration,
                seat,
                stop: told.stop,
                report: told.report,
                panics: told.panics,
            };
            let (tenure, note) = bounded(&format!("owner.{at}"), || owner.tenure(held));
            ran.end.note = note;
            let (client, returned, proof) = match tenure {
                Some(tenure) => {
                    ran.label = tenure.label;
                    ran.planned = tenure.planned;
                    ran.done = tenure.done;
                    ran.unpublished = tenure.unpublished;
                    ran.end.stuck = tenure.stuck;
                    (tenure.client, tenure.returned, tenure.proof)
                }
                None => {
                    ran.label = Some(Ended::Rerun);
                    ran.end.unwound = true;
                    (None, None, None)
                }
            };
            dropped(client, &mut ran.end);
            let leased = registration.range_leased();
            let proof = match proof {
                None if leased => told.proof.recv_timeout(owner.patience()).ok(),
                proof => proof,
            };
            let _serial = owner.serial();
            match owner.watchdog() {
                Ok(watchdog) => {
                    let mut closing = || told.report.closing();
                    let Cleaned {
                        storage: left,
                        undone,
                    } = clean_up(&mut storage, registration, proof, &watchdog, &mut closing);
                    ran.end.kept.storage = left as u64;
                    ran.end.lost = undone
                        .as_ref()
                        .is_err_and(|retained| retained.port_counted());
                    ran.end.undo = undone.err().map(|retained| retained.error);
                    let live = |error: RegistrationError| {
                        matches!(
                            error.step,
                            RegistrationStep::DeviceStop | RegistrationStep::Watchdog
                        )
                    };
                    let _ = watchdog.disarm();
                    ran.end.unproven = ran.end.undo.is_some_and(live) || watchdog.expired();
                }
                Err(refusal) => {
                    owner.refused(at, Step::Watchdog, refusal);
                    ran.end.kept.storage = closed(&mut storage);
                    let _ = proof.map(|proof| registration.device_stopped(proof));
                    ran.end.unproven = registration.devices() > 0;
                    ran.end.lost = registration.port_counted();
                    drop(registration);
                }
            }
            returned
        }
    };
    ran.end.kept.arena = released(arena);
    dropped(returned, &mut ran.end);
}
