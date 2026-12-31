//! One thread holds the process's drive and calls [`run`]: it steps one supervisor [`Core`] for each owner
//! and carries out each core's outputs. Each incarnation runs on a thread of its own, which the loop starts
//! with a [`Start`] and joins for its [`Ending`].
//!
//! Invariants:
//!
//! - END-BEHIND-JOIN: after joining an incarnation's thread, the loop reports its end to the core using the
//!   returned [`Ending`]. The caller's `body` returns behind its clean-up, so a range's next incarnation
//!   starts after the previous incarnation's drain, join, and cleanup.
//! - OWN-WORD: each owner has its own stop word. The loop stores `true` into one owner's word for that
//!   owner's forwarded stop and for that owner's silence, and stores `false` into it at that owner's next
//!   start. The process's stop request gives every core its stop.
//! - UNWIND-ENDS-ALL: unwinding [`run`] requests a stop for every owner.
//! - SILENCE: the loop stores `true` into the word of a served incarnation whose last status is
//!   [`RESTART_GRACE_US`] old, and closes the drive [`DRAIN_BOUND_US`] later while that thread still runs.
//! - FIRST-IN-ORDER: owner `k` receives its first tick once every owner below `k` called [`Pulse::seated`],
//!   ended one incarnation, or passed [`WAITED_US`] behind its own turn to start. The loop reports an owner
//!   that passes the bound to [`Holding::unmapped`] once.
//! - HEAD-WAIT: while [`Holding::waits`] returns `true` for an owner's range and the first owner's core is
//!   active, the loop withholds that owner's ticks, preventing its incarnation starts and ends. When owner 0 has
//!   exited and both `asked` and `lost` are false, the loop marks a waiting owner done and calls
//!   [`Holding::unformatted`] once for its range if `running` is `None` and `exited`, `held`, and `done` are false.

use std::panic::resume_unwind;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{Builder, Scope, ScopedJoinHandle};

use super::agent::RESTART_GRACE_US;
use super::gone::Gone;
use super::link::{Incarnation, Status, StatusCell};
use super::supervise::{Core, Event, Faulted, Output, Policy, State, Unpublished};
use super::time_namespace::{Refused, Source};
use crate::bind::BootMark;
use crate::failover::report::Ended;
use crate::native::{ArenaRegistration, DeviceStopped, Retained, Unregistered, Watchdog};
use crate::net::body_check::OWNER_THREAD;
use crate::storage::device::Native;
use crate::storage::{CloseOut, DRAIN_BOUND_US, Drive, Platform, Seat, Storage, Turn};

/// The bound of a wait for one owner: for the arena of its first start, and for the end of its thread behind
/// the stop of every owner.
pub const WAITED_US: u64 = 4 * DRAIN_BOUND_US;

pub trait Holding {
    type Seat: Send;

    /// The holder lends `range` for one tenure. It returns `None` while a tenure holds `range` or the drive
    /// closes.
    fn lend(&mut self, range: usize) -> Option<Self::Seat>;

    fn waits(&self, _range: usize) -> bool {
        false
    }

    fn turn(&mut self, now_us: u64) -> Turn;

    fn turn_beside(&mut self, now_us: u64) -> Turn;

    fn close(&mut self, now_us: u64);

    /// No start of `range` mapped its arena in the `waited_us` behind its turn to start, and the loop holds
    /// the owners above it back for that arena no longer.
    fn unmapped(&mut self, _range: usize, _waited_us: u64) {}

    fn unstarted(&mut self, _range: usize) {}

    fn unformatted(&mut self, _range: usize) {}

    fn awaits(&mut self, _range: usize) {}

    fn undrained(&self) -> Option<usize> {
        None
    }

    fn failed(&self) -> Option<usize> {
        None
    }

    fn silent(&mut self, _range: usize) {}

    /// If the driver drops before proving the device stopped, the holder returns `Some(DeviceStopped)` after
    /// draining `range`.
    fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped>;
}

#[derive(Debug, Default)]
pub struct Pulse {
    statuses: AtomicU64,
    served: AtomicBool,
    seated: AtomicBool,
}

impl Pulse {
    /// The incarnation calls `seated` after mapping its arena.
    pub fn seated(&self) {
        self.seated.store(true, Ordering::Release);
    }

    /// The incarnation calls `status` for each status it published.
    pub fn status(&self, status: &Status) {
        if status.served() {
            self.served.store(true, Ordering::Release);
        }
        self.statuses.fetch_add(1, Ordering::AcqRel);
    }
}

pub struct Start<'l, S, E> {
    /// The owner's index, which is its range's index on the drive.
    pub owner: usize,
    pub incarnation: Incarnation,
    /// The exit label of the range's last end.
    pub ended: Option<Ended>,
    pub unsettled: bool,
    pub seat: S,
    /// The [`Ending::entry`] of the range's last incarnation.
    pub entry: Option<E>,
    pub stop: &'l AtomicBool,
    pub pulse: &'l Pulse,
    /// Receives [`Holding::ended_proof`] of the owner's range.
    pub proof: Receiver<DeviceStopped>,
}

pub struct Ending<E> {
    pub label: Option<Ended>,
    pub planned: bool,
    /// The final status the incarnation returned unpublished.
    pub unpublished: Option<Box<Status>>,
    /// What the range keeps for its next incarnation in this process.
    pub entry: Option<E>,
    /// When `last` is `true`, the loop stops every owner and returns [`Over::Full`].
    pub last: bool,
    /// When `held` is `true`, the loop suppresses further restarts for the owner.
    pub held: bool,
    pub lost: bool,
    /// When `done` is `true`, the loop suppresses further restarts for the owner, and the other owners stay
    /// eligible to run under their own restart conditions.
    pub done: bool,
}

#[derive(Clone, Copy)]
pub struct Owned<'o> {
    pub stop: &'o AtomicBool,
    pub cell: &'o StatusCell,
}

pub struct Owners<'o, H> {
    pub holder: H,
    /// One entry for each owner, in the order of the drive's ranges.
    pub ranges: &'o [Owned<'o>],
    pub policy: Policy,
    pub ended: Option<Ended>,
    pub time: &'o Source<'o>,
    /// The process's stop request.
    pub stop: &'o AtomicBool,
    /// Reads the host's `CLOCK_BOOTTIME` in microseconds.
    pub now_us: &'o mut dyn FnMut() -> u64,
    /// The wait between two turns of the loop.
    pub park: &'o mut dyn FnMut(),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    /// After a process stop request, [`run`] returns `Requested` when the holder reports [`Turn::Stopped`].
    Requested,
    /// After the drive closes for its own cause, [`run`] returns `Closed` when the holder reports
    /// [`Turn::Stopped`].
    Closed,
    /// When the loop closes the drive for the silence of an owner (SILENCE), it selects `Silent` with that
    /// owner's index if the outcome is still unset. [`run`] returns the selected outcome when the holder
    /// reports [`Turn::Stopped`].
    Silent(usize),
    /// After an incarnation returns an `Ending` with [`Ending::last`] set to `true`, [`run`] returns `Full`
    /// when the holder reports [`Turn::Stopped`].
    Full,
    /// When every owner has exited with [`Ending::done`] recorded, [`run`] selects `Done` if the outcome is
    /// still unset. It returns the selected outcome when the holder reports [`Turn::Stopped`].
    Done,
    /// [`run`] returns `Kept` when the holder reports [`Turn::Kept`] and every thread is joined.
    Kept,
}

pub struct Ran<H> {
    pub over: Over,
    pub holder: H,
    /// `held` lists owner indices in drive range order, including each owner for which any ending set
    /// [`Ending::held`].
    pub held: Vec<usize>,
}

impl<H> Ran<H> {
    /// When `held` is empty, `lifts` returns the boot mark from drive detach. Otherwise it drops the mark
    /// and returns `None`.
    pub fn lifts(&self, laid: Option<BootMark>) -> Option<BootMark> {
        laid.filter(|_| self.held.is_empty())
    }
}

pub type Body<'b, S, E> = dyn Fn(Start<'_, S, E>) -> Ending<E> + Sync + 'b;

struct Running<'s, E> {
    incarnation: Incarnation,
    thread: ScopedJoinHandle<'s, Ending<E>>,
    proof: Sender<DeviceStopped>,
}

struct Owner<'s, E> {
    core: Core,
    keeper: Unpublished,
    wake: Option<u64>,
    running: Option<Running<'s, E>>,
    entry: Option<E>,
    label: Option<Ended>,
    word: Option<Ended>,
    faulted: Faulted,
    began: u64,
    seen: (u64, u64),
    asked_us: Option<u64>,
    /// The first reading at which every owner below this one had passed.
    due_us: Option<u64>,
    /// The owners above this one wait for its arena no longer.
    passed: bool,
    ends: u64,
    exited: bool,
    held: bool,
    done: bool,
    awaits: bool,
}

struct StopsAll<'o>(&'o [Owned<'o>]);

fn fault(incarnation: Option<Incarnation>) -> Option<Gone> {
    Some(Gone {
        label: Some(Ended::Fault),
        incarnation,
    })
}

impl Drop for StopsAll<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            for owned in self.0 {
                owned.stop.store(true, Ordering::Release);
                if owned.cell.gone().is_none() {
                    owned.cell.leave(fault(None));
                }
            }
        }
    }
}

/// # Errors
///
/// [`run`] returns [`Refused`] if [`Core::new`] rejects `time`. It validates all owners before starting any
/// threads.
pub fn run<H: Holding, E: Send>(
    owners: Owners<'_, H>,
    body: &Body<'_, H::Seat, E>,
) -> Result<Ran<H>, Refused> {
    let Owners {
        holder,
        ranges,
        policy,
        ended,
        time,
        stop,
        now_us,
        park,
    } = owners;
    let pulses: Vec<Pulse> = ranges.iter().map(|_| Pulse::default()).collect();
    let mut owners = Vec::with_capacity(ranges.len());
    for _ in ranges {
        owners.push(Owner {
            core: Core::new(policy, None, time)?,
            keeper: Unpublished::new(),
            wake: None,
            running: None,
            entry: None,
            label: None,
            word: ended,
            faulted: Faulted::default(),
            began: 0,
            seen: (0, 0),
            asked_us: None,
            due_us: None,
            passed: false,
            ends: 0,
            exited: false,
            held: false,
            done: false,
            awaits: false,
        });
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "the loop runs each incarnation on its own thread; a simulation steps its owners on one thread and calls no `run`"
    )]
    let ran = std::thread::scope(|scope| {
        let _stops = StopsAll(ranges);
        let mut turns = Turns {
            holder,
            ranges,
            pulses: &pulses,
            scope,
            body,
            owners,
            over: None,
            lost: false,
            asked: false,
        };
        loop {
            if let Some(over) = turns.turn(now_us(), stop) {
                let held = |at: usize| turns.owners[at].held;
                return Ran {
                    over,
                    held: (0..ranges.len()).filter(|at| held(*at)).collect(),
                    holder: turns.holder,
                };
            }
            park();
        }
    });
    Ok(ran)
}

struct Turns<'s, 'e, H: Holding, E> {
    holder: H,
    ranges: &'e [Owned<'e>],
    pulses: &'e [Pulse],
    scope: &'s Scope<'s, 'e>,
    body: &'e Body<'e, H::Seat, E>,
    owners: Vec<Owner<'s, E>>,
    over: Option<Over>,
    lost: bool,
    asked: bool,
}

impl<'s, 'e, H: Holding, E: Send> Turns<'s, 'e, H, E> {
    fn turn(&mut self, now: u64, stop: &AtomicBool) -> Option<Over> {
        let turned = self.holder.turn(now);
        let joined = self.owners.iter().all(|owner| owner.running.is_none());
        match turned {
            Turn::Stopped if joined => return Some(self.over.unwrap_or(Over::Closed)),
            Turn::Kept if joined => return Some(Over::Kept),
            Turn::Lending => {}
            Turn::Closing | Turn::Stopped | Turn::Kept => _ = self.over.get_or_insert(Over::Closed),
        }
        if stop.load(Ordering::Acquire) {
            self.over.get_or_insert(Over::Requested);
        }
        if self.over.is_some() && !self.asked {
            self.asked = true;
            for at in 0..self.owners.len() {
                let output = self.owners[at].core.step(Event::Stop);
                self.carry(at, now, output);
            }
        }
        for at in 0..self.owners.len() {
            self.attend(at, now);
        }
        let lost = self.lost;
        let ended = |owner: &Owner<'s, E>| owner.exited && (owner.done || owner.held || lost);
        if self.owners.iter().all(ended) {
            self.over.get_or_insert(Over::Done);
        }
        if self.asked && self.owners.iter().all(|owner| owner.exited) {
            self.holder.close(now);
        }
        None
    }

    fn attend(&mut self, at: usize, now: u64) {
        let first = self.owners[..at].iter().all(|below| below.passed);
        let waits = self.holder.waits(at);
        let (ends, exited) = (self.owners[0].ends, self.owners[0].exited);
        let runs = !self.asked && !self.lost;
        let owner = &mut self.owners[at];
        let idle = owner.running.is_none() && !owner.exited && !owner.held && !owner.done;
        if waits && idle && runs && exited {
            owner.done = true;
            self.holder.unformatted(at);
        } else if waits && idle && runs && ends > 0 && !owner.awaits {
            owner.awaits = true;
            self.holder.awaits(at);
        }
        let (owner, pulse) = (&mut self.owners[at], &self.pulses[at]);
        let count = pulse.statuses.load(Ordering::Acquire);
        if let Some(running) = owner.running.as_ref().filter(|_| count != owner.seen.0) {
            owner.seen = (count, now);
            self.ranges[at].cell.leave(None);
            let (incarnation, served) = (running.incarnation, pulse.served.load(Ordering::Acquire));
            let _ = owner.core.step(Event::Status {
                incarnation,
                served,
            });
        }
        let output = match owner.running.take() {
            Some(running) if running.thread.is_finished() => {
                let ending = running
                    .thread
                    .join()
                    .unwrap_or_else(|payload| resume_unwind(payload));
                owner.entry = ending.entry;
                let served = pulse.served.load(Ordering::Acquire);
                let own = (ending.label, ending.planned);
                owner.faulted = owner.faulted.behind(own, served, false);
                owner.label = owner.faulted.shown(ending.label);
                if pulse.statuses.load(Ordering::Acquire) == owner.began {
                    (self.ranges[at].cell).leave(fault(Some(running.incarnation)));
                }
                owner.ends += 1;
                owner.held |= ending.held;
                self.lost |= ending.lost;
                owner.done |= ending.done;
                if ending.last {
                    self.over.get_or_insert(Over::Full);
                }
                let (core, keeper, incarnation) =
                    (&mut owner.core, &mut owner.keeper, running.incarnation);
                match ending.planned {
                    true => {
                        keeper.planned_end(core, incarnation, now, ending.label, ending.unpublished)
                    }
                    false => keeper.end(core, incarnation, now, ending.label, ending.unpublished),
                }
            }
            Some(running) => {
                if let Some(proof) = self.holder.ended_proof(at) {
                    let _ = running.proof.send(proof);
                }
                let quiet_us = now.saturating_sub(owner.seen.1);
                if pulse.served.load(Ordering::Acquire) && quiet_us >= RESTART_GRACE_US {
                    self.ranges[at].stop.store(true, Ordering::Release);
                    owner.asked_us.get_or_insert(now);
                }
                let past = |asked_us: u64| now.saturating_sub(asked_us) >= DRAIN_BOUND_US;
                if owner.asked_us.is_some_and(past) {
                    if self.over.is_none() {
                        self.over = Some(Over::Silent(at));
                        self.holder.silent(at);
                    }
                    self.holder.close(now);
                }
                owner.running = Some(running);
                None
            }
            None => {
                let due = match owner.core.state() {
                    State::Idle => first,
                    _ => owner.wake.is_some_and(|at_us| now >= at_us),
                };
                (due && !waits && !owner.held && !owner.done && !self.lost)
                    .then(|| owner.wake.take())
                    .and_then(|_| owner.core.step(Event::Tick { now_us: now }))
            }
        };
        self.carry(at, now, output);
        let owner = &mut self.owners[at];
        let withheld = owner.held || owner.done || self.lost;
        if withheld && owner.running.is_none() && !owner.exited {
            let lost = !owner.held && !owner.done;
            let output = owner.core.step(Event::Stop);
            self.carry(at, now, output);
            if lost {
                self.holder.unstarted(at);
            }
        }
        let owner = &mut self.owners[at];
        if first && !owner.passed && !self.asked && !self.lost {
            let waited = now.saturating_sub(*owner.due_us.get_or_insert(now));
            let mapped = owner.ends > 0 || self.pulses[at].seated.load(Ordering::Acquire);
            owner.passed = mapped || waited >= WAITED_US;
            if owner.passed && !mapped {
                self.holder.unmapped(at, waited);
            }
        }
    }
}

impl<'s, 'e, H: Holding, E: Send> Turns<'s, 'e, H, E> {
    fn carry(&mut self, at: usize, now: u64, mut output: Option<Output>) {
        while let Some(carried) = output.take() {
            let (owned, pulse) = (self.ranges[at], &self.pulses[at]);
            let owner = &mut self.owners[at];
            output = match carried {
                Output::Start {
                    incarnation,
                    ended,
                    unsettled,
                } => {
                    let ended = owner.faulted.shown(ended.or(owner.word.take()));
                    let (send, proof) = mpsc::channel();
                    let spawned = self.holder.lend(at).and_then(|seat| {
                        owned.stop.store(false, Ordering::Release);
                        pulse.served.store(false, Ordering::Release);
                        let start = Start {
                            owner: at,
                            incarnation,
                            ended,
                            unsettled,
                            seat,
                            entry: owner.entry.take(),
                            stop: owned.stop,
                            pulse,
                            proof,
                        };
                        let body = self.body;
                        let named = Builder::new().name(format!("{OWNER_THREAD}{at}"));
                        #[expect(
                            clippy::disallowed_methods,
                            reason = "the loop runs each incarnation on its own thread; a simulation steps its owners on one thread and calls no `run`"
                        )]
                        let spawned = named.spawn_scoped(self.scope, move || {
                            super::panic_note::adopt(Some(at));
                            body(start)
                        });
                        spawned.ok()
                    });
                    match spawned {
                        Some(thread) => {
                            owner.began = pulse.statuses.load(Ordering::Acquire);
                            owner.seen = (owner.began, now);
                            owner.asked_us = None;
                            owner.running = Some(Running {
                                incarnation,
                                thread,
                                proof: send,
                            });
                            None
                        }
                        None => {
                            owned.cell.leave(fault(Some(incarnation)));
                            let keeper = &mut owner.keeper;
                            keeper.end(&mut owner.core, incarnation, now, ended, None)
                        }
                    }
                }
                Output::Publish { incarnation } => {
                    let kept = owner.keeper.status(incarnation);
                    let accepted = kept.is_some_and(|status| owned.cell.publish(*status));
                    if !accepted {
                        std::thread::yield_now();
                    }
                    owner.core.step(Event::Published {
                        incarnation,
                        accepted,
                    })
                }
                Output::Wake { at_us } => {
                    owner.wake = Some(at_us);
                    None
                }
                Output::Forward => {
                    owned.stop.store(true, Ordering::Release);
                    None
                }
                Output::Exit => {
                    owner.exited = true;
                    let closed = matches!(self.over, Some(Over::Closed | Over::Silent(_)));
                    let out = owner.held || owner.done || self.lost || closed;
                    let last = owner.core.last();
                    let own = Gone {
                        label: owner.label,
                        incarnation: last,
                    };
                    owned.cell.leave(if out { fault(last) } else { Some(own) });
                    None
                }
            };
        }
    }
}

/// `Cleaned` pairs the storage's remaining bytes with the registration's outcome.
pub struct Cleaned<'a> {
    pub storage: usize,
    pub undone: Result<Unregistered<'a>, Retained<'a>>,
}

pub fn clean_up<'a, P: Platform>(
    storage: &mut Storage<P>,
    mut registration: ArenaRegistration<'a>,
    proof: Option<DeviceStopped>,
    watchdog: &Watchdog,
    closing: &mut dyn FnMut(),
) -> Cleaned<'a> {
    let mut close = CloseOut::default();
    let closed = loop {
        match close.step(storage) {
            Ok(false) => closing(),
            ended => break ended,
        }
    };
    let storage = closed.map_or_else(|_| storage.mapped_bytes(), |_| 0);
    closing();
    let _ = proof.map(|proof| registration.device_stopped(proof));
    Cleaned {
        storage,
        undone: registration.unregister(watchdog),
    }
}

impl<N: Native> Holding for Drive<'_, N> {
    type Seat = Seat<N>;

    fn lend(&mut self, range: usize) -> Option<Seat<N>> {
        Drive::lend(self, range).ok()
    }

    fn waits(&self, range: usize) -> bool {
        Drive::waits(self, range)
    }

    fn turn(&mut self, now_us: u64) -> Turn {
        Drive::turn(self, now_us)
    }

    fn turn_beside(&mut self, now_us: u64) -> Turn {
        Drive::turn_beside(self, now_us)
    }

    fn close(&mut self, now_us: u64) {
        Drive::close(self, now_us);
    }

    fn undrained(&self) -> Option<usize> {
        Drive::undrained(self)
    }

    fn failed(&self) -> Option<usize> {
        Drive::failed(self)
    }

    fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped> {
        Drive::ended_proof(self, range)
    }
}

#[cfg(test)]
#[path = "owners_tests.rs"]
pub(crate) mod tests;
