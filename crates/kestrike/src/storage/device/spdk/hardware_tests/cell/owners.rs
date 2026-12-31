super::binding::head_form! {
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::device::no_iommu_allowed;
use super::counted::{Dialed, Ending};
use super::loads::{self, Answer, Ask, Beside, End, Load, Pace, Planned, Running, Stated, Tenure};
use super::loads::{Times, Waits};
use super::loads_tape::{Marked, Played, Round};
use super::memory::Far;
use super::ops::Op;
use super::peer::Wire;
use super::shipped::{Behind, Card, Control, Device, Marks, Parts, Plan, Report, Seats, life};
use crate::bind::supervise::POLICY;
use crate::bind::{FreshRecords, OwnerLock};
use crate::failover::report::Ended;
use crate::host::link::StatusCell;
use crate::host::owner_body::{self, End as Frame, Held, Kept, Step};
use crate::host::owners::{Holding, Owned as Range, Owners, Ran};
use crate::host::several::{self, Ground, Serial, Serialized, guarded};
use crate::host::time_namespace::Source;
use crate::native::{ArenaRegistration, DeviceStopped, Watchdog};
use crate::storage::device::assume_label;
use crate::storage::{
    BootClock, BufferArena, CpuSet, EngineBudget, PROOF_BOUND_US, PhysicalClock, Platform,
    ServingClock, Storage, Turn,
};

/// Between two turns of the loop that keeps the drive, as long as the pause of the product's own lane (`host/lane.rs`).
const PARK: Duration = Duration::from_millis(1);
/// The new keys that each owner fills and every sibling is then asked for.
const THEIRS: u64 = 256;
/// The phases of fills that are offered until each stands. No figure is made of them.
const LAID: [&str; 3] = ["lay", "refill", "new"];
const ABSENT: &str = "absent";
const OWN: &str = "own";

thread_local! {
    static AT: Cell<Option<usize>> = const { Cell::new(None) };
}

fn now_ns() -> u64 {
    loads::clock().unwrap_or(0)
}

/// One owner of the process: its plan, its state directory and the ends of its one life.
pub(super) struct Member {
    pub(super) plan: Plan,
    pub(super) state: PathBuf,
    pub(super) store: Behind,
    pub(super) marks: Marks,
    pub(super) control: Control,
    card: Card,
    cell: StatusCell,
    budget: Mutex<Option<EngineBudget>>,
    report: Mutex<Option<Result<Report, String>>>,
    lent: AtomicBool,
    /// Whether a device could reach the owner's arena, or whether a part of its frame stayed.
    reached: AtomicBool,
    quiet: AtomicBool,
    shut: AtomicBool,
    returned_ns: AtomicU64,
}

pub(super) type Laid = (Far, Receiver<Wire>);

impl Member {
    pub(super) fn laid(plan: Plan, state: PathBuf, store: Behind) -> Result<(Self, Laid), String> {
        let marks = Marks::laid(&state);
        let marks = marks.map_err(|error| format!("the watermark's file: {error}"))?;
        let (card, far, wires) = Card::laid(&plan);
        let owner = Self {
            plan,
            state,
            store,
            marks,
            control: Control::default(),
            card,
            cell: StatusCell::default(),
            budget: Mutex::default(),
            report: Mutex::default(),
            lent: AtomicBool::new(false),
            reached: AtomicBool::new(false),
            quiet: AtomicBool::new(false),
            shut: AtomicBool::new(false),
            returned_ns: AtomicU64::new(0),
        };
        Ok((owner, (far, wires)))
    }
}

/// What the product's body lends a life of an owner.
pub(super) struct Lease<'l, 'f, 'a, P: Platform, S> {
    pub(super) incarnation: u64,
    pub(super) lock: &'l OwnerLock,
    pub(super) storage: &'f Storage<P>,
    pub(super) arena: &'a BufferArena<P>,
    pub(super) registration: &'f mut ArenaRegistration<'a>,
    pub(super) seat: S,
    pub(super) report: &'f owner_body::Report<'f>,
    pub(super) budget: EngineBudget,
}

type Lived = (Result<Report, String>, Option<DeviceStopped>);

/// The ranges of one drive, each lent to one owner.
pub(super) trait Ranges: Sync {
    type Platform: Platform + 'static;
    type Seat: Send;
    type Env;

    fn platform(&self) -> Self::Platform;

    fn env(&self) -> Self::Env;

    fn register<'a>(
        &self,
        plan: &Plan,
        env: &'a Self::Env,
        arena: &'a BufferArena<Self::Platform>,
    ) -> Result<ArenaRegistration<'a>, String>;

    fn watchdog(&self) -> Result<Watchdog, String>;

    /// Runs one life over the lent range and gives the proof that the range's driver stopped.
    fn life(
        &self,
        at: usize,
        owner: &Member,
        lease: Lease<'_, '_, '_, Self::Platform, Self::Seat>,
    ) -> Lived;
}

type Clocks<'c> = &'c mut dyn FnMut() -> Result<Box<dyn PhysicalClock>, String>;

/// The wire as the peers of one of several owners on `seats` ask it. One thread that serves both clients gives their receipts by turns, so when it asks anew more ended gets than the common places that a peer leaves free can still hold their places. Each of its clients then asks its own places alone, and the common ones stay for what still waits for a receipt.
pub(super) fn asked_from(mut wire: Wire, seats: &Seats) -> Wire {
    if seats.watch.clients(seats.form, &seats.peers) > 1 {
        wire.config.common_gets = 0;
    }
    wire
}

/// One life of the shipped owner over `device`, which comes back with what it holds of the stop.
pub(super) fn lived<P, V>(
    owner: &Member,
    (storage, arena, mut budget): (&Storage<P>, &BufferArena<P>, EngineBudget),
    device: V,
    (local, clocks, platform): (FreshRecords<'_>, Clocks<'_>, P),
    incarnation: u64,
) -> (Result<Report, String>, V)
where
    P: Platform + 'static,
    V: for<'x> Device<'x, P>,
{
    let plan = &owner.plan;
    let fencing = BootClock::default();
    let device = RefCell::new(device);
    let lived = (|| {
        let view = plan.view(arena)?;
        let wire = asked_from(plan.wire(storage)?, plan.seats());
        let transport = owner.card.open(wire)?;
        let moved = || owner.card.moved();
        let lived = life(Parts {
            plan,
            storage,
            arena,
            view: &view,
            fencing: &fencing,
            budget: &mut budget,
            device: &device,
            transport,
            moved: &moved,
            store: owner.store.clone(),
            marks: owner.marks.clone(),
            local,
            clocks,
            platform,
            control: &owner.control,
            incarnation,
        })?;
        Card::close(lived.transport).map(|()| lived.report)
    })();
    (lived, device.into_inner())
}

/// The first end of an owner ahead of the process's stop.
#[derive(Debug, Clone)]
pub(super) struct Early {
    pub(super) owner: Option<usize>,
    pub(super) at_ns: u64,
    pub(super) why: String,
}

/// Each owner of the process has one life. The first owner that ends ahead of the process's stop stops every other
/// one.
struct Process<'p, R> {
    ranges: &'p R,
    owners: &'p [Member],
    serial: Serial,
    stop: AtomicBool,
    early: Mutex<Option<Early>>,
    said: Mutex<Vec<String>>,
    off_ns: AtomicU64,
    kept: AtomicBool,
}

impl<R: Ranges> Process<'_, R> {
    /// Takes a line on the calling owner's end, and stops the process where nothing had stopped it.
    fn say(&self, why: String) {
        let at = AT.get();
        if !self.stop.load(Ordering::Acquire) {
            let mut early = self.early.lock().unwrap_or_else(PoisonError::into_inner);
            early.get_or_insert_with(|| Early {
                owner: at,
                at_ns: now_ns(),
                why: why.clone(),
            });
        }
        self.stop.store(true, Ordering::Release);
        let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        said.push(match at {
            Some(at) => format!("owner {at}: {why}"),
            None => why,
        });
    }

    fn early(&self) -> Option<Early> {
        (self.early.lock().unwrap_or_else(PoisonError::into_inner)).clone()
    }

    /// Waits for the holder's proof that the controller is off, ahead of the return of an owner's arena.
    fn off(&self) -> bool {
        let (began, bound) = (Instant::now(), Duration::from_micros(PROOF_BOUND_US));
        while self.off_ns.load(Ordering::Acquire) == 0 {
            if self.kept.load(Ordering::Acquire) || began.elapsed() > bound {
                return false;
            }
            std::thread::sleep(PARK);
        }
        true
    }
}

/// Shuts the peers out of the owner's buffers and marks its range quiet, also where its life unwinds, and names an
/// unwound life at once. A life that unwound in its teardown leaves its transport open, and its peers write on into the
/// arena until the rings close.
struct Quiet<'q, 'p, R: Ranges>(&'q Process<'p, R>, usize);

impl<R: Ranges> Drop for Quiet<'_, '_, R> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.say("its life unwound".to_owned());
        }
        let owner = &self.0.owners[self.1];
        let shut = owner.card.shut();
        owner.shut.store(shut, Ordering::Release);
        if !shut {
            self.0
                .say("a peer stayed inside its buffers, so its arena stays".to_owned());
        }
        owner.quiet.store(true, Ordering::Release);
    }
}

impl<R: Ranges> owner_body::Owner for Process<'_, R> {
    type Platform = R::Platform;
    type Seat = R::Seat;
    type Place = ();
    type Env = R::Env;
    type Client = ();
    type Returned<'l>
        = ()
    where
        Self: 'l;
    type Serial<'g>
        = Serialized<'g>
    where
        Self: 'g;
    type Refusal = String;

    fn place(&self, at: usize, _: Kept) -> Result<(), String> {
        AT.set(Some(at));
        let Some(turn) = self.owners[at].plan.seats().owner else {
            return Ok(());
        };
        let seat = CpuSet::from_cpus(&[turn as usize]).ok_or("its processor is beyond the mask")?;
        match seat.seat_current() {
            Ok(None) => Ok(()),
            Ok(Some(error)) | Err(error) => Err(format!("its seat: {error}")),
        }
    }

    fn lock(&self, at: usize) -> Result<OwnerLock, String> {
        OwnerLock::acquire(&self.owners[at].state).map_err(|error| error.to_string())
    }

    fn storage(&self, at: usize) -> Result<Storage<R::Platform>, String> {
        self.owners[at].plan.storage(self.ranges.platform())
    }

    fn env(&self) -> R::Env {
        self.ranges.env()
    }

    fn arena(&self, at: usize) -> Result<BufferArena<R::Platform>, String> {
        let owner = &self.owners[at];
        let mut budget = owner.plan.budget();
        let arena = owner.plan.arena(self.ranges.platform(), &mut budget)?;
        let mut held = owner.budget.lock().unwrap_or_else(PoisonError::into_inner);
        *held = Some(budget);
        Ok(arena)
    }

    fn serial(&self) -> Serialized<'_> {
        self.serial.hold(AT.get())
    }

    fn register<'a>(
        &self,
        at: usize,
        env: &'a R::Env,
        arena: &'a BufferArena<R::Platform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        let owner = &self.owners[at];
        let registered = self.ranges.register(&owner.plan, env, arena)?;
        owner.reached.store(true, Ordering::Release);
        Ok(registered)
    }

    fn tenure<'l>(&self, held: Held<'l, '_, '_, Self>) -> owner_body::Tenure<(), ()> {
        let (at, owner) = (held.owner, &self.owners[held.owner]);
        // The serving gate reads the selection of a single-reach kind from the calling thread, and the command's own
        // selection stands on the thread that holds the drive.
        let _selected = assume_label(owner.plan.mapped().kind);
        let quiet = Quiet(self, at);
        let budget = (owner.budget.lock().unwrap_or_else(PoisonError::into_inner)).take();
        let (lived, proof) = match budget {
            Some(budget) => {
                let lease = Lease {
                    incarnation: held.incarnation.get(),
                    lock: held.lock,
                    storage: held.storage,
                    arena: held.arena,
                    registration: held.registration,
                    seat: held.seat,
                    report: held.report,
                    budget,
                };
                self.ranges.life(at, owner, lease)
            }
            None => (Err("its frame holds no budget".to_owned()), None),
        };
        let asked = self.stop.load(Ordering::Acquire);
        let clean = lived.as_ref().is_ok_and(|report| report.closed_cleanly);
        match &lived {
            Err(why) => self.say(why.clone()),
            Ok(report) if !clean => self.say(format!("its life ended {}", report.ended_by)),
            Ok(_) if !asked => self.say("its life ended clean with no stop asked".to_owned()),
            Ok(_) => {}
        }
        *owner.report.lock().unwrap_or_else(PoisonError::into_inner) = Some(lived);
        drop(quiet);
        let apart = self.off() && owner.shut.load(Ordering::Acquire);
        let proof = proof.filter(|_| apart);
        owner_body::Tenure {
            label: Some(if clean { Ended::Stopped } else { Ended::Fault }),
            planned: asked && clean,
            done: false,
            unpublished: None,
            client: None,
            returned: None,
            proof,
            stuck: Vec::new(),
            cause: None,
        }
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        self.ranges.watchdog()
    }

    fn room(&self, (): &mut (), _: Kept) -> bool {
        true
    }

    fn refused(&self, at: usize, step: Step, refusal: String) {
        self.owners[at].quiet.store(true, Ordering::Release);
        self.say(format!("its start is refused at {step:?}: {refusal}"));
    }

    fn ended(&self, at: usize, end: Frame) {
        let owner = &self.owners[at];
        owner.quiet.store(true, Ordering::Release);
        let whole = end.kept.is_none() && end.undo.is_none() && !end.unwound;
        if whole {
            owner.returned_ns.store(now_ns(), Ordering::Release);
            return;
        }
        owner.reached.store(true, Ordering::Release);
        let note = end.note.map(|note| note.text);
        self.say(format!(
            "its end kept {:?}; its undo: {:?}; unwound: {}, {note:?}",
            end.kept, end.undo, end.unwound
        ));
    }
}

/// Closes the drive once the process's stop is asked and each lent range is quiet, and gives an ended range's proof
/// behind the controller's disable and the owner's shut rings alone. So an owner's arena goes back with the controller
/// off and with no peer inside it.
struct Closing<'c, H> {
    holder: H,
    owners: &'c [Member],
    stop: &'c AtomicBool,
    off_ns: &'c AtomicU64,
    kept: &'c AtomicBool,
}

impl<H: Holding> Holding for Closing<'_, H> {
    type Seat = H::Seat;

    fn lend(&mut self, range: usize) -> Option<H::Seat> {
        let seat = self.holder.lend(range)?;
        self.owners[range].lent.store(true, Ordering::Release);
        Some(seat)
    }

    fn waits(&self, range: usize) -> bool {
        self.holder.waits(range)
    }

    fn turn(&mut self, now_us: u64) -> Turn {
        let quiet = |owner: &Member| {
            !owner.lent.load(Ordering::Acquire) || owner.quiet.load(Ordering::Acquire)
        };
        if self.stop.load(Ordering::Acquire) && self.owners.iter().all(quiet) {
            self.holder.close(now_us);
        }
        let turned = self.holder.turn(now_us);
        match turned {
            Turn::Stopped if self.off_ns.load(Ordering::Acquire) == 0 => {
                self.off_ns.store(now_ns().max(1), Ordering::Release);
            }
            Turn::Kept => self.kept.store(true, Ordering::Release),
            Turn::Stopped | Turn::Lending | Turn::Closing => {}
        }
        turned
    }

    fn turn_beside(&mut self, now_us: u64) -> Turn {
        self.holder.turn_beside(now_us)
    }

    fn close(&mut self, now_us: u64) {
        self.holder.close(now_us);
    }

    fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped> {
        let off = self.off_ns.load(Ordering::Acquire) != 0;
        let apart = off && self.owners[range].shut.load(Ordering::Acquire);
        apart.then(|| self.holder.ended_proof(range)).flatten()
    }
}

/// What each owner's life, its load and the drive's holder left.
pub(super) struct Served {
    lives: Vec<(Tenure<Report>, Vec<Round>)>,
    over: String,
    held: Vec<usize>,
    early: Option<Early>,
    said: Vec<String>,
    off_ns: Option<u64>,
    /// For each owner, whether a device could reach its arena or a part of its frame stayed, and when the arena went back.
    returned_ns: Vec<(bool, Option<u64>)>,
}

impl Served {
    /// Whether the holder read the controller off, and each arena that a device could reach went back behind that
    /// reading. An arena that stayed gives no such word. An owner that was refused ahead of its registration asks none.
    pub(super) fn off_ahead_of_each_arena(&self) -> bool {
        let behind = |off: u64| {
            (self.returned_ns.iter()).all(|(reached, returned)| {
                !reached || returned.is_some_and(|returned| returned >= off)
            })
        };
        self.off_ns.is_some_and(behind)
    }
}

/// The keys of a phase of gets that no owner but a sibling holds: each owner fills [`THEIRS`] new keys of its own,
/// and each is then asked for the keys that its siblings filled.
fn theirs<F: loads::Flags, P: loads::Peer>(
    lives: &mut [Running<'_, F, P>],
    waits: &Waits<'_>,
    gate: &mut loads::Gate<'_>,
) -> Result<(), String> {
    let first = lives.iter().map(|life| life.load.fresh()).max();
    let first = first.unwrap_or(0);
    let of = |at: usize| {
        let from = (at as u64)
            .checked_mul(THEIRS)
            .and_then(|keys| first.checked_add(keys));
        let from = from.filter(|from| from.checked_add(THEIRS).is_some());
        from.ok_or_else(|| "the load: the siblings' keys pass u64".to_owned())
    };
    let firsts = (0..lives.len()).map(of).collect::<Result<Vec<_>, _>>()?;
    for (life, from) in lives.iter_mut().zip(&firsts) {
        life.load.fresh_from(*from);
    }
    loads::phase(lives, Ask::New(THEIRS), waits, gate)?;
    for at in 0..lives.len() {
        let others = firsts.iter().enumerate().filter(|(other, _)| *other != at);
        let keys: Vec<u64> = others.flat_map(|(_, from)| *from..from + THEIRS).collect();
        loads::phase(&mut lives[at..=at], Ask::Absent(&keys), waits, gate)?;
    }
    Ok(())
}

/// Fails the phase in which an owner answered a sibling's key with a hit, or missed a key that it laid itself.
pub(super) fn judged(phases: &mut [Stated]) {
    for phase in phases {
        let (hits, missed) = (phase.ended.saturating_add(phase.unlike), phase.missed);
        let why = match phase.name {
            ABSENT if hits > 0 => {
                format!("{hits} gets of keys that a sibling alone holds came back as hits")
            }
            OWN if missed > 0 => format!("{missed} gets of keys that the owner laid missed"),
            _ => continue,
        };
        phase.failed.get_or_insert(why);
    }
}

/// Runs one life of each of `owners` over its range of the drive that `holder` lends, with the load of all of them
/// beside it. The calling thread keeps the drive.
pub(super) fn run<R, H>(
    ranges: &R,
    holder: H,
    owners: &[Member],
    (loads, laid): (&mut [Load], Vec<Laid>),
    (asks, wait_ns, mut attended): (&[Ask<'_>], u64, Beside<'_>),
) -> Result<(Ran<H>, Served), String>
where
    R: Ranges,
    H: Holding<Seat = R::Seat>,
{
    if owners.is_empty() || owners.len() != loads.len() || owners.len() != laid.len() {
        return Err("the process names no owner, or a load too many or too few".to_owned());
    }
    let process = Process {
        ranges,
        owners,
        serial: Serial::default(),
        stop: AtomicBool::new(false),
        early: Mutex::default(),
        said: Mutex::default(),
        off_ns: AtomicU64::new(0),
        kept: AtomicBool::new(false),
    };
    let lanes = owners.iter().flat_map(|owner| {
        let lane = owner.plan.seats().recovery;
        lane.cpus().collect::<Vec<_>>()
    });
    let lanes = CpuSet::from_cpus(&lanes.collect::<Vec<_>>());
    let lanes = lanes.ok_or("the lanes' processors are beyond the mask")?;
    let carried: Vec<_> = (loads.iter())
        .map(|load| (load.bodies().to_vec(), load.classes().to_vec()))
        .collect();
    let (told, telling) = sync_channel::<()>(1);
    let over = AtomicBool::new(false);
    let (process, carried, ended) = (&process, &carried, &over);
    let (ran, loaded) = std::thread::scope(|threads| {
        let loading = threads.spawn(move || {
            let _stops = Stops(&process.stop);
            let placed = match lanes.is_empty() {
                true => Ok(()),
                false => lanes.apply_current(),
            };
            std::thread::scope(|scope| {
                let marked: Vec<_> = owners.iter().map(|at| Marked::over(&at.control)).collect();
                let dialed = (owners.iter().zip(laid).zip(carried)).map(|((at, laid), held)| {
                    let load = (held.0.as_slice(), held.1.as_slice());
                    Dialed::over(&at.control, scope, laid, load, at.plan.seats())
                });
                let dialed = dialed.zip(&marked);
                let mut peers: Vec<_> = dialed
                    .map(|(peer, marked)| Played::over(marked, peer, true))
                    .collect();
                let ended = &|| match (process.early(), ended.load(Ordering::Acquire)) {
                    (Some(Early { owner, why, .. }), _) => Err(match owner {
                        Some(at) => format!("owner {at} ended ahead of the load's stop: {why}"),
                        None => format!("the process stopped ahead of the load: {why}"),
                    }),
                    (None, true) => Err("the drive closed ahead of the load's stop".to_owned()),
                    (None, false) => Ok(()),
                };
                let waits = Waits {
                    clock: &loads::clock,
                    wait_ns,
                };
                let answers: Vec<_> = (0..owners.len())
                    .map(|at| attended.answers.map(|dir| dir.join(format!("owner-{at}"))))
                    .collect();
                let running = marked.iter().zip(&mut peers).zip(loads.iter_mut());
                let mut lives: Vec<_> = (running.zip(&answers))
                    .map(|(((flags, peer), load), answers)| Running {
                        flags,
                        ended,
                        peer,
                        load,
                        answers: answers.as_deref(),
                        phases: Vec::new(),
                    })
                    .collect();
                let mut gate = (attended.step.take(), attended.limit_ns);
                let ran = loads::phased(&mut lives, asks, &waits, &mut gate)
                    .and_then(|()| theirs(&mut lives, &waits, &mut gate));
                let phases: Vec<_> = lives.into_iter().map(|life| life.phases).collect();
                process.stop.store(true, Ordering::Release);
                let _ = telling.recv();
                let cut = placed.map_err(|error| format!("the load's seat: {error}"));
                let cut = ran.and(cut).err();
                let ends = peers.into_iter().zip(phases).map(|(peer, mut phases)| {
                    let (peer, rounds) = peer.done();
                    judged(&mut phases);
                    (phases, rounds, cut.clone().or(peer.stop().err()))
                });
                ends.collect::<Vec<_>>()
            })
        });
        let ending = Ending(told, &over);
        let ran = held(process, holder);
        drop(ending);
        (ran, loading.join())
    });
    let ran = ran?;
    let loaded = loaded.map_err(|_| "the load's thread panicked".to_owned())?;
    let lives = owners.iter().zip(loaded).map(|(owner, loaded)| {
        let (phases, rounds, cut) = loaded;
        let report = (owner.report.lock().unwrap_or_else(PoisonError::into_inner)).take();
        let report = report.unwrap_or_else(|| Err("the owner had no life".to_owned()));
        let tenure = Tenure {
            report,
            phases,
            cut,
        };
        (tenure, rounds)
    });
    let read = |at: &AtomicU64| Some(at.load(Ordering::Acquire)).filter(|at_ns| *at_ns != 0);
    let served = Served {
        lives: lives.collect(),
        over: format!("{:?}", ran.over),
        held: ran.held.clone(),
        early: process.early(),
        said: (process.said.lock().unwrap_or_else(PoisonError::into_inner)).clone(),
        off_ns: read(&process.off_ns),
        returned_ns: (owners.iter())
            .map(|owner| {
                (
                    owner.reached.load(Ordering::Acquire),
                    read(&owner.returned_ns),
                )
            })
            .collect(),
    };
    Ok((ran, served))
}

fn held<R, H>(process: &Process<'_, R>, holder: H) -> Result<Ran<H>, String>
where
    R: Ranges,
    H: Holding<Seat = R::Seat>,
{
    let ranges: Vec<Range<'_>> = (process.owners.iter())
        .map(|owner| Range {
            stop: &owner.control.stop,
            cell: &owner.cell,
        })
        .collect();
    let (boot, mut last) = (BootClock::default(), 0_u64);
    let mut now_us = || {
        last = boot.now_us().map_or(last, |now| now.max(last));
        last
    };
    let time = Source::host();
    let say = |why: String| process.say(why);
    let holder = Closing {
        holder: guarded(holder, &process.serial, &say),
        owners: process.owners,
        stop: &process.stop,
        off_ns: &process.off_ns,
        kept: &process.kept,
    };
    let looped = Owners {
        holder,
        ranges: &ranges,
        policy: POLICY,
        ended: None,
        time: &time,
        stop: &process.stop,
        now_us: &mut now_us,
        park: &mut || std::thread::sleep(PARK),
    };
    let ran = several::bodies(looped, process, Ground::of(no_iommu_allowed()), &say);
    let ran = ran.map_err(|refused| format!("the process's loop: {refused:?}"))?;
    Ok(Ran {
        over: ran.over,
        holder: ran.holder.holder.into_inner(),
        held: ran.held,
    })
}

/// Ends the process's loop where the load's thread ends, also by a panic.
struct Stops<'s>(&'s AtomicBool);

impl Drop for Stops<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Whether the process's loop starts on this host, asked ahead of the drive's claim.
pub(super) fn startable() -> Result<(), String> {
    let core = crate::host::supervise::Core::new(POLICY, None, &Source::host());
    core.map(drop)
        .map_err(|refused| format!("the process's loop: {refused:?}"))
}

/// The phases that every owner ran, each over the window that all owners share. A phase that gives no sum says why.
fn sums(lives: &[(Tenure<Report>, Vec<Round>)]) -> Vec<Value> {
    let counted = |(tenure, rounds): &'_ (Tenure<Report>, Vec<Round>)| {
        let phases = (1_u32..).zip(&tenure.phases);
        let phases =
            phases.filter(|(_, phase)| !LAID.contains(&phase.name) && phase.name != ABSENT);
        let last = |index: u32| rounds.iter().rposition(|round| round.phase == index);
        phases
            .map(|(index, phase)| {
                (
                    phase.name,
                    last(index),
                    phase.pace,
                    phase.late_ns,
                    phase.lead,
                )
            })
            .collect::<Vec<_>>()
    };
    let each: Vec<_> = lives.iter().map(counted).collect();
    let most = each.iter().map(Vec::len).max().unwrap_or(0);
    let sum = |at: usize| {
        let mut offered = Vec::with_capacity(lives.len());
        let mut said = ("a phase", false);
        for (owner, (phases, (_, rounds))) in each.iter().zip(lives).enumerate() {
            let phase = phases.get(at).and_then(|phase| Some((phase, phase.1?)));
            let (&(name, _, pace, late_ns, lead), round) =
                phase.ok_or_else(|| format!("{}: owner {owner} ran none of it", said.0))?;
            let paced = pace != Pace::Closed;
            let round = &rounds[round];
            said = (name, paced);
            offered.push(Offered {
                begin: round.begin,
                late_ns,
                lead: if paced { lead as usize } else { 0 },
                sends: &round.sends,
                answers: &round.answers,
            });
        }
        phase(said.0, said.1, &offered)
    };
    (0..most)
        .map(|at| sum(at).unwrap_or_else(|why| json!({"unsummed": why})))
        .collect()
}

/// Gives an owner's part of the record, and whether that part stands.
pub(super) type Made<'m> = &'m mut dyn FnMut(usize, Tenure<Report>) -> (bool, Value);

/// The record of one process: the part that `made` gives of each owner, and what the owners share. It says whether each owner's part
/// stands, every end was clean and the controller read off ahead of the return of each arena.
pub(super) fn record(
    mut served: Served,
    owners: &[Member],
    (seats, made): (&Value, Made<'_>),
    (shared_medium, closed): (&str, &Result<(), String>),
) -> (bool, Value) {
    let returned = served.off_ahead_of_each_arena();
    let clean = |(tenure, _): &(Tenure<Report>, _)| {
        tenure
            .report
            .as_ref()
            .is_ok_and(|report| report.closed_cleanly)
    };
    let closed_cleanly = closed.is_ok()
        && served.early.is_none()
        && served.held.is_empty()
        && returned
        && served.lives.iter().all(clean);
    let foreign = |(tenure, _): &(Tenure<Report>, _)| {
        let named =
            |name: &'static str| tenure.phases.iter().filter(move |phase| phase.name == name);
        let sum = |name, of: fn(&Stated) -> u64| named(name).map(of).fold(0, u64::saturating_add);
        json!({
            "siblings_keys_asked": sum(ABSENT, |phase| phase.offered),
            "siblings_keys_hit": sum(ABSENT, |phase| phase.ended.saturating_add(phase.unlike)),
            "own_keys_asked": sum(OWN, |phase| phase.offered),
            "own_keys_whole": sum(OWN, |phase| phase.ended),
            "own_keys_of_other_bytes": sum(OWN, |phase| phase.unlike),
        })
    };
    let (phases, foreign): (_, Vec<Value>) = (
        sums(&served.lives),
        served.lives.iter().map(foreign).collect(),
    );
    let (mut parts, mut whole) = (Vec::with_capacity(owners.len()), true);
    let lives = std::mem::take(&mut served.lives).into_iter().enumerate();
    for ((owner, (at, (tenure, _))), returned_ns) in
        owners.iter().zip(lives).zip(&served.returned_ns)
    {
        let (stands, life) = made(at, tenure);
        whole &= stands;
        let (product, mapped) = (owner.plan.product(), owner.plan.mapped());
        let slice = product.spdk().slice;
        parts.push(json!({
            "range": mapped.volume,
            "base": slice.map(|slice| slice.base),
            "length": slice.map(|slice| slice.length),
            "arena_returned_ns": returned_ns.1,
            "life": life,
        }));
    }
    let early = served
        .early
        .as_ref()
        .map(|early| json!({"owner": early.owner, "at_ns": early.at_ns, "why": early.why}));
    let record = json!({
        "owners_count": owners.len(),
        "over": served.over,
        "shared_medium": shared_medium,
        "seats": seats,
        "phases": phases,
        "foreign": foreign,
        "ended_early": early,
        "held": served.held,
        "said": served.said,
        "controller_off_ns": served.off_ns,
        "controller_off_ahead_of_each_arena": returned,
        "drive_closed": closed.as_ref().map_or_else(Clone::clone, |()| "whole".to_owned()),
        "closed_cleanly": closed_cleanly,
        "owners": parts,
        "exit": i32::from(!(closed_cleanly && whole)),
    });
    (closed_cleanly && whole, record)
}

pub(super) struct Offered<'p> {
    pub(super) begin: u64,
    pub(super) late_ns: u64,
    pub(super) lead: usize,
    pub(super) sends: &'p [Planned],
    pub(super) answers: &'p [Answer],
}

impl Offered<'_> {
    fn counted(&self) -> impl Iterator<Item = (&Planned, &Answer)> {
        let sends = self.sends.iter().zip(self.answers).skip(self.lead);
        sends.filter(|(_, answer)| answer.changed.is_none())
    }

    fn from(&self, paced: bool, send: &Planned, answer: &Answer) -> u64 {
        match paced {
            true => self.begin.saturating_add(send.at),
            false => answer.sent,
        }
    }

    fn span(&self, paced: bool) -> Option<(u64, u64)> {
        let began = |(send, answer)| self.from(paced, send, answer);
        let begin = self.counted().map(began).min()?;
        let end = self.counted().map(|(_, answer)| answer.end).max()?;
        Some((begin, end))
    }
}

fn ended(op: Op, answer: &Answer) -> bool {
    match op {
        Op::Get => answer.end_kind == End::Hit,
        Op::Fill => answer.end_kind == End::Stored,
        Op::Invalidate => false,
    }
}

fn figure(span_ns: u64, times: &mut Times) -> (u64, Value) {
    let ended = times.count() as u128 * 1_000_000_000 / u128::from(span_ns);
    let per_second = u64::try_from(ended).unwrap_or(u64::MAX);
    let stated = json!({
        "count": times.count(),
        "per_second": per_second,
        "p50_ns": times.quantile(500),
        "p90_ns": times.quantile(900),
        "p99_ns": times.quantile(990),
    });
    (per_second, stated)
}

/// The refused sends, those that the peer began late, and those that were late since every place in the owner was taken.
fn fell(op: Op, paced: bool, owner: &Offered<'_>) -> [u64; 3] {
    let [mut refused, mut late, mut waited] = [0; 3];
    for (send, answer) in owner.counted().filter(|(send, _)| send.op == op) {
        refused += u64::from(matches!(answer.end_kind, End::Refused(_)));
        let due = owner.begin.saturating_add(send.at);
        let behind = answer.sent.saturating_sub(due);
        let behind = paced && answer.sent != 0 && behind > owner.late_ns;
        late += u64::from(behind && !answer.waited);
        waited += u64::from(behind && answer.waited);
    }
    [refused, late, waited]
}

fn shared(op: Op, paced: bool, (begin, end): (u64, u64), owners: &[Offered<'_>]) -> Option<Value> {
    let mut each = Vec::with_capacity(owners.len());
    let mut pooled = Times::default();
    for owner in owners {
        let mut times = Times::default();
        let inside = |(send, answer): &(&Planned, &Answer)| {
            send.op == op && ended(op, answer) && (begin..=end).contains(&answer.end)
        };
        for (send, answer) in owner.counted().filter(inside) {
            let from = owner.from(paced, send, answer);
            let ns = answer.end.saturating_sub(from);
            (times.take(ns) && pooled.take(ns)).then_some(())?;
        }
        each.push(times);
    }
    let span = end - begin;
    const FELL: [&str; 3] = ["refused", "late", "waited_for_a_place"];
    let mut fallen = [0_u64; 3];
    let mut stated = Vec::with_capacity(owners.len());
    for (owner, times) in owners.iter().zip(each.iter_mut()) {
        let (rate, mut figure) = figure(span, times);
        let fell = fell(op, paced, owner);
        for (at, name) in FELL.into_iter().enumerate() {
            figure[name] = json!(fell[at]);
            fallen[at] = fallen[at].saturating_add(fell[at]);
        }
        stated.push((rate, figure));
    }
    let least = (stated.iter().enumerate()).min_by_key(|(_, (rate, _))| *rate);
    let least = least.map(|(owner, (rate, stated))| {
        json!({"owner": owner, "per_second": rate, "p99_ns": stated["p99_ns"]})
    });
    let mut sum = figure(span, &mut pooled).1;
    for (name, count) in FELL.into_iter().zip(fallen) {
        sum[name] = json!(count);
    }
    Some(json!({
        "owners": stated.iter().map(|(_, stated)| stated).collect::<Vec<_>>(),
        "sum": sum,
        "least": least,
    }))
}

pub(super) fn phase(name: &str, paced: bool, owners: &[Offered<'_>]) -> Result<Value, String> {
    let mut spans = Vec::with_capacity(owners.len());
    for (owner, offered) in owners.iter().enumerate() {
        if offered.answers.len() != offered.sends.len() {
            return Err(format!(
                "{name}: owner {owner} holds {} answers to {} sends",
                offered.answers.len(),
                offered.sends.len()
            ));
        }
        let span = offered.span(paced);
        spans.push(span.ok_or_else(|| format!("{name}: owner {owner} counted no send"))?);
    }
    let begin = spans.iter().map(|span| span.0).max();
    let end = spans.iter().map(|span| span.1).min();
    let window = begin.zip(end).filter(|(begin, end)| begin < end);
    let window = window.ok_or_else(|| format!("{name}: the owners share no window"))?;
    let unheld = || format!("{name}: no memory for the phase's times");
    Ok(json!({
        "phase": name,
        "first_ns": owners.iter().map(|owner| owner.begin).collect::<Vec<_>>(),
        "window": {"begin_ns": window.0, "end_ns": window.1},
        "hits": shared(Op::Get, paced, window, owners).ok_or_else(unheld)?,
        "fills": shared(Op::Fill, paced, window, owners).ok_or_else(unheld)?,
    }))
}

pub(super) fn seated(owners: &[&Plan], custody: u32) -> Result<Value, String> {
    let limit = spdk_sys::RTE_MAX_LCORE;
    let mut named = BTreeMap::<usize, String>::new();
    // Owners may share the thread that hands their datagrams over, and the set that their lanes and their checks stand on.
    let shared = |first: &str, thread: &str| {
        let roles = ["the watcher of", "the lane of", "the checks of"];
        (roles.iter()).any(|role| first.starts_with(role) && thread.starts_with(role))
    };
    let mut name = |processor: usize, thread: String| match named.get(&processor) {
        Some(first) if shared(first, &thread) => Ok(()),
        Some(first) => Err(format!(
            "processor {processor} is named for {first} and for {thread}"
        )),
        None => {
            named.insert(processor, thread);
            Ok(())
        }
    };
    if custody >= limit {
        return Err(format!(
            "the custody thread stands on processor {custody}, and the environment's core lies below {limit}"
        ));
    }
    name(custody as usize, "the custody thread".to_owned())?;
    let mut stated = Vec::with_capacity(owners.len());
    for (owner, plan) in owners.iter().enumerate() {
        let seats = plan.seats();
        let turn = seats.owner.filter(|turn| *turn < limit);
        let turn =
            turn.ok_or_else(|| format!("owner {owner} names no turn below processor {limit}"))?;
        name(turn as usize, format!("the turn of owner {owner}"))?;
        let checks = plan.product().body_check_cpus();
        let lane: Vec<usize> = (seats.recovery.cpus())
            .filter(|processor| !checks.contains(processor))
            .collect();
        if lane.is_empty() || seats.peers.is_empty() {
            return Err(format!(
                "owner {owner} names no processor for its lane or for a peer"
            ));
        }
        let watcher = seats.watch.seat(seats.form, &seats.peers);
        let apart = watcher.filter(|watcher| !seats.peers.contains(watcher));
        for (role, processors) in [
            ("lane", &lane[..]),
            ("checks", checks),
            ("peers", &seats.peers[..]),
            ("watcher", apart.as_slice()),
        ] {
            for processor in processors {
                name(*processor, format!("the {role} of owner {owner}"))?;
            }
        }
        stated.push(json!({
            "turn": turn,
            "lane": lane,
            "checks": checks,
            "peers": seats.peers,
            "watcher": watcher,
            "laid_lines": seats.lines.word(),
            "changed_byte": seats.changes,
            "large_prepares": seats.prepares.word(),
            "ttl_s": seats.ttl_ms / 1000,
            "node": seats.node,
        }));
    }
    Ok(json!({
        "custody": custody,
        "processors": named.len(),
        "owners": stated,
    }))
}
}
