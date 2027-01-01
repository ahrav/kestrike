//! [`Ranged`] implements [`Owner`] for the owners of one drive's ranges.

use std::cell::Cell;
use std::io;
use std::marker::PhantomData;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::{Ground, Places, Ported, Ports, Serial, Serialized, Several, ported};
use crate::bind::{HeldRanges, HeldStart, OwnerLock, Seating};
use crate::failover::report::Ended;
use crate::host::config::Config;
use crate::host::link::Incarnation;
use crate::host::owner_body::{End, Held, Kept, Owner, Report, Step, Tenure};
use crate::host::owners::Holding;
use crate::host::panic_note::Mark;
use crate::host::plan::Plan;
use crate::host::several_start::Cards;
use crate::native::{
    ArenaRegistration, Asked, DeviceStopped, DmaPolicy, Registrations, Supervisor, Watchdog,
};
use crate::storage::device::{Leased, Native};

use crate::storage::{
    BufferArena, CpuSet, DRAIN_BOUND_US, Disk, EngineBudget, Lent, LinuxPlatform, Platform,
    QuiesceStatus, Seat, SpdkDisk, Storage, Turn, ValidatedBufferConfig,
};

use crate::host::range_tenure::{Devices, Place, Stuck};
use crate::native::{Burst, EnaPort};

pub trait Frames: Sync {
    type Platform: Platform;
    type Env;

    fn platform(&self) -> Self::Platform;

    fn env(&self) -> Self::Env;

    fn arena(
        &self,
        config: &ValidatedBufferConfig,
        held: Option<&HeldStart>,
        budget: &mut EngineBudget,
    ) -> Result<BufferArena<Self::Platform>, String>;

    fn register<'a>(
        &self,
        env: &'a Self::Env,
        arena: &'a BufferArena<Self::Platform>,
        policy: DmaPolicy,
        teardown: Duration,
    ) -> Result<ArenaRegistration<'a>, String>;

    fn watchdog(&self, deadline: Duration) -> Result<Watchdog, String>;
}

pub struct Frame<'l, 'f, 't, P: Platform, N: Native, U> {
    pub owner: usize,
    pub config: &'f Config,
    pub plan: &'f Plan,
    pub incarnation: Incarnation,
    pub ended: Option<Ended>,
    pub unsettled: bool,
    pub lock: &'l OwnerLock,
    pub storage: &'f Storage<P>,
    pub arena: &'t BufferArena<P>,
    pub registration: &'f mut ArenaRegistration<'t>,
    pub seat: Seat<N>,
    pub port: &'f mut U,
    pub budget: &'f mut EngineBudget,
    pub stop: &'f AtomicBool,
    pub report: &'f Report<'f>,
    pub panics: Mark,
    pub serial: &'f Serial,
}

pub trait Serves<P: Platform, N: Native, Q: Ports<P>>: Sync {
    type Client;
    type Returned<'l>;

    fn serve<'l, 't>(
        &self,
        ports: &Q,
        frame: Frame<'l, '_, 't, P, N, Q::Up<'t>>,
    ) -> Tenure<Self::Client, Self::Returned<'l>>;
}

thread_local! {
    static OWNER: Cell<Option<usize>> = const { Cell::new(None) };
}

#[derive(Default)]
struct Slot {
    plan: Option<Plan>,
    budget: Option<EngineBudget>,
    mapped: bool,
    spent: bool,
    port_out: bool,
    told: Option<Told>,
    holds: Option<String>,
    cause: Option<String>,
}

struct Told {
    incarnation: Incarnation,
    label: Option<Ended>,
    planned: bool,
    done: bool,
}

pub struct Parts<'a, F, Q, S> {
    pub several: &'a Several,
    /// The owners' records and the locks that they were read behind.
    pub cards: &'a Cards,
    pub places: &'a Places<'a>,
    pub permitted: &'a [u32],
    pub standing: u32,
    pub controller: Option<&'a str>,
    pub bind: &'a (dyn Fn(u32) -> io::Result<Option<io::Error>> + Sync),
    pub frames: &'a F,
    pub ground: Ground,
    pub held: Option<&'a HeldRanges>,
    pub ports: &'a Q,
    pub serves: &'a S,
    pub said: &'a (dyn Fn(String) + Sync),
}

pub struct Ranged<'a, F, N, Q, S> {
    parts: Parts<'a, F, Q, S>,
    serial: Serial,
    slots: Vec<Mutex<Slot>>,
    _native: PhantomData<fn() -> N>,
}

impl<'a, F, N, Q, S> Ranged<'a, F, N, Q, S> {
    pub fn new(parts: Parts<'a, F, Q, S>) -> Self {
        let owners = parts.several.owners().len();
        Self {
            parts,
            serial: Serial::default(),
            slots: (0..owners).map(|_| Mutex::default()).collect(),
            _native: PhantomData,
        }
    }

    pub fn serial(&self) -> &Serial {
        &self.serial
    }

    fn slot(&self, owner: usize) -> Result<MutexGuard<'_, Slot>, String> {
        let slot = self.slots.get(owner);
        let slot = slot.ok_or_else(|| format!("the process plans no owner {owner}"))?;
        Ok(slot.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn range(&self, owner: usize) -> Result<&HeldStart, String> {
        let range = u32::try_from(owner).ok();
        let range = range.and_then(|range| self.parts.held?.range(range));
        let range = range.ok_or_else(|| {
            format!(
                "the process laid no directory of held files for owner {owner}, and on a host \
                 without an IOMMU an arena is mapped in one alone"
            )
        })?;
        let mut slot = self.slot(owner)?;
        if slot.mapped {
            slot.spent = true;
            return Err(format!(
                "owner {owner} mapped its range's arena in this process: on a host without an \
                 IOMMU the file stands until the drive's close gives it back, so the owner starts \
                 no more in this process, while the other owners serve on; it starts again with \
                 the process, at the next planned restart, which ends the other owners with it"
            ));
        }
        Ok(range.as_ref())
    }

    fn port_out(&self, owner: usize, out: bool) {
        if let Ok(mut slot) = self.slot(owner) {
            slot.port_out = out;
        }
    }

    fn plan(&self, owner: usize) -> Result<Plan, String> {
        let plan = self.slot(owner)?.plan.clone();
        plan.ok_or_else(|| format!("owner {owner} holds no place in the host's table"))
    }

    fn named(&self, owner: usize) -> &str {
        let planned = self.parts.several.owners().get(owner);
        planned.map_or("unplanned", |planned| planned.range.as_str())
    }

    fn caused(&self, owner: usize, cause: Option<String>) {
        if let Ok(mut slot) = self.slot(owner) {
            slot.cause = cause;
        }
    }

    fn tell(&self, owner: usize, told: Told) {
        if let Ok(mut slot) = self.slot(owner) {
            slot.told = Some(told);
        }
    }
}

impl<F, N, Q, S> Ranged<'_, F, N, Q, S>
where
    F: Frames,
    N: Native,
    Q: Ports<F::Platform>,
    Q::Refusal: std::fmt::Debug,
    S: Serves<F::Platform, N, Q>,
{
    fn served<'l, 't>(&self, held: Held<'l, '_, 't, Self>) -> Tenure<S::Client, S::Returned<'l>> {
        let owner = held.owner;
        let say = |line: String| (self.parts.said)(format!("owner {owner}: {line}"));
        let planned = self.parts.several.owners().get(owner);
        let taken = self
            .slot(owner)
            .map(|mut slot| (slot.plan.clone(), slot.budget.take()));
        let (Some(planned), Ok((Some(plan), Some(mut budget)))) = (planned, taken) else {
            let why = "its tenure found no plan or no budget of its frame".to_owned();
            say(why.clone());
            return unserved(Ended::Fault, why);
        };
        let Held {
            incarnation,
            ended,
            unsettled,
            lock,
            storage,
            arena,
            registration,
            seat,
            stop,
            report,
            panics,
            ..
        } = held;
        if let Err(unlent) = lock.lend_entry(seat.entry().clone()) {
            let why = format!(
                "its lock takes no entry of the drive, since an owner of a range records an interface \
                 alone: {unlent:?}"
            );
            say(why.clone());
            return unserved(Ended::Fault, why);
        }
        let serial = &self.serial;
        let ports = self.parts.ports;
        let serve = |port: &mut Q::Up<'t>,
                     registration: &mut ArenaRegistration<'t>,
                     budget: &mut EngineBudget| {
            let frame = Frame {
                owner,
                config: &planned.config,
                plan: &plan,
                incarnation,
                ended,
                unsettled,
                lock,
                storage,
                arena,
                registration,
                seat,
                port,
                budget,
                stop,
                report,
                panics,
                serial,
            };
            self.parts.serves.serve(ports, frame)
        };
        self.port_out(owner, true);
        let ported = ported(
            ports,
            owner,
            arena,
            registration,
            &mut budget,
            serial,
            serve,
        );
        let out = match &ported {
            Ok(ported) => !ported.proven,
            Err(_) => registration.port_counted(),
        };
        self.port_out(owner, out);
        match ported {
            Err(refused) => {
                let why = format!("its port is refused: {refused:?}");
                say(why.clone());
                unserved(Ended::Fault, why)
            }
            Ok(Ported { served: None, .. }) => {
                unserved(Ended::Rerun, "its tenure unwound".to_owned())
            }
            Ok(Ported {
                served: Some(tenure),
                proven,
            }) => {
                if !proven {
                    say("its port's stop is not proven".to_owned());
                }
                tenure
            }
        }
    }
}

fn unserved<C, R>(label: Ended, cause: String) -> Tenure<C, R> {
    Tenure {
        label: Some(label),
        planned: false,
        done: false,
        unpublished: None,
        client: None,
        returned: None,
        proof: None,
        stuck: Vec::new(),
        cause: Some(cause),
    }
}

impl<'a, F, N, Q, S> Owner for Ranged<'a, F, N, Q, S>
where
    F: Frames,
    N: Native,
    Q: Ports<F::Platform>,
    Q::Refusal: std::fmt::Debug,
    S: Serves<F::Platform, N, Q>,
{
    type Platform = F::Platform;
    type Seat = Seat<N>;
    type Place = usize;
    type Env = F::Env;
    type Client = S::Client;
    type Returned<'l>
        = S::Returned<'l>
    where
        Self: 'l;
    type Serial<'g>
        = Serialized<'g>
    where
        Self: 'g;
    type Refusal = String;

    fn place(&self, owner: usize, _: Kept) -> Result<usize, String> {
        OWNER.set(Some(owner));
        let planned = self.parts.several.owners().get(owner);
        let planned = planned.ok_or_else(|| format!("the process plans no owner {owner}"))?;
        let permitted = planned.plan.permitted(self.parts.permitted);
        let seating = Seating {
            permitted: &permitted,
            standing: self.parts.standing,
            controller: self.parts.controller,
            arena: planned.plan.backing()?,
            checks: planned.plan.body_checkers(),
            bind: self.parts.bind,
        };
        let (name, bytes) = (planned.config.state.as_path(), planned.plan.budgets());
        let range = u32::try_from(owner).ok();
        let held = range.and_then(|range| self.parts.held?.range(range));
        let held = held.map(std::sync::Arc::as_ref);
        let seated = self.parts.places.seat(owner, name, bytes, &seating, held);
        let (seat, rebound) = seated.map_err(|unplaced| unplaced.to_string())?;
        let mut slot = self.slot(owner)?;
        let first = slot.plan.is_none().then(|| seat.said().iter().cloned());
        for line in first.into_iter().flatten().chain(rebound) {
            (self.parts.said)(format!("owner {owner}: {line}"));
        }
        let recovery: Vec<usize> = seat.recovery().iter().map(|cpu| *cpu as usize).collect();
        let recovery = CpuSet::from_cpus(&recovery);
        let checks: Vec<usize> = seat.checks().iter().map(|cpu| *cpu as usize).collect();
        let checks = (checks.as_slice(), seat.shares());
        let plan = match recovery {
            Some(recovery) => planned.plan.clone().seated(recovery, checks, seat.node()),
            None => Err("a recovery CPU is beyond the affinity mask".to_owned()),
        };
        match plan {
            Ok(plan) => slot.plan = Some(plan),
            Err(refused) => {
                if slot.plan.is_none() {
                    let left = self.parts.places.leave(owner);
                    left.map_err(|unplaced| format!("{refused}; {unplaced}"))?;
                }
                return Err(refused);
            }
        }
        Ok(owner)
    }

    fn lock(&self, owner: usize) -> Result<OwnerLock, String> {
        let planned = self.parts.several.owners().get(owner);
        let planned = planned.ok_or_else(|| format!("the process plans no owner {owner}"))?;
        self.parts.cards.lock(owner, &planned.config.state)
    }

    fn storage(&self, owner: usize) -> Result<Storage<F::Platform>, String> {
        self.plan(owner)?.storage(self.parts.frames.platform())
    }

    fn env(&self) -> F::Env {
        self.parts.frames.env()
    }

    fn arena(&self, owner: usize) -> Result<BufferArena<F::Platform>, String> {
        let plan = self.plan(owner)?;
        let dataplane = plan.dataplane();
        let held = match self.parts.ground {
            Ground::Files => Some(self.range(owner)?),
            Ground::Iommu => None,
        };
        let config = dataplane.arena.validate();
        let config = config.map_err(|error| format!("arena config: {error:?}"))?;
        let mut budget = EngineBudget::new(plan.allowance());
        let arena = self.parts.frames.arena(&config, held, &mut budget)?;
        let mut slot = self.slot(owner)?;
        slot.mapped = held.is_some();
        slot.budget = Some(budget);
        Ok(arena)
    }

    fn serial(&self) -> Serialized<'_> {
        self.serial.hold(OWNER.get())
    }

    fn register<'x>(
        &self,
        owner: usize,
        env: &'x F::Env,
        arena: &'x BufferArena<F::Platform>,
    ) -> Result<ArenaRegistration<'x>, String> {
        let plan = self.plan(owner)?;
        let dataplane = plan.dataplane();
        (self.parts.frames).register(env, arena, dataplane.dma, dataplane.teardown)
    }

    fn tenure<'l, 'f, 't>(
        &self,
        held: Held<'l, 'f, 't, Self>,
    ) -> Tenure<S::Client, S::Returned<'l>> {
        let (owner, incarnation) = (held.owner, held.incarnation);
        let mut told = Told {
            incarnation,
            label: Some(Ended::Rerun),
            planned: false,
            done: false,
        };
        let behind = match held.ended {
            None => String::new(),
            Some(ended) => format!(", behind an end {ended:?}"),
        };
        let (number, range) = (incarnation.get(), self.named(owner));
        (self.parts.said)(format!(
            "owner {owner}: incarnation {number} starts on range {range}{behind}"
        ));
        self.tell(owner, Told { ..told });
        let mut tenure = self.served(held);
        self.caused(owner, tenure.cause.take());
        (told.label, told.planned, told.done) = (tenure.label, tenure.planned, tenure.done);
        self.tell(owner, told);
        tenure
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        let first = self.parts.several.owners().first();
        let first = first.ok_or("the process plans no owner")?;
        self.parts.frames.watchdog(first.plan.dataplane().teardown)
    }

    fn port_stopped(&self, owner: usize) -> bool {
        self.slot(owner).is_ok_and(|slot| !slot.port_out)
    }

    fn settled(&self, owner: usize) -> bool {
        self.slot(owner).is_ok_and(|slot| slot.spent)
    }

    fn holds(&self, owner: usize) -> Option<String> {
        self.slot(owner).ok()?.holds.clone()
    }

    fn room(&self, place: &mut usize, kept: Kept) -> bool {
        let bytes = kept.storage.saturating_add(kept.arena);
        let Err(refused) = self.parts.places.grow(*place, bytes) else {
            return true;
        };
        (self.parts.said)(format!(
            "owner {place}: the {bytes} bytes that its end kept mapped find no room in the host's table, and the \
             process ends: {refused}"
        ));
        false
    }

    fn refused(&self, owner: usize, step: Step, refusal: String) {
        let why = format!("its start is refused at {step:?}: {refusal}");
        (self.parts.said)(format!("owner {owner}: {why}"));
        self.caused(owner, Some(why));
    }

    fn cause(&self, owner: usize) -> Option<String> {
        self.slot(owner).ok()?.cause.clone()
    }

    fn ended(&self, owner: usize, end: End) {
        let clean = end.kept.is_none() && end.undo.is_none() && !end.unwound && !end.struck;
        let whole = clean && end.stuck.is_empty();
        let told = self.slot(owner).ok().and_then(|mut slot| {
            slot.holds = end.holds();
            slot.told.take()
        });
        let ran = told.map(|told| {
            let how = match (told.done, told.planned) {
                (true, _) => ", and starts no more in this process",
                (false, true) => ", as planned",
                (false, false) => "",
            };
            let label = told
                .label
                .map_or_else(|| "with no label".to_owned(), |label| format!("{label:?}"));
            let (number, range) = (told.incarnation.get(), self.named(owner));
            format!("incarnation {number} on range {range} ended {label}{how}")
        });
        if whole {
            if let Some(ran) = ran {
                (self.parts.said)(format!("owner {owner}: {ran}"));
            }
            return;
        }
        let ran = ran.map_or_else(String::new, |ran| format!("{ran}; "));
        let Kept { storage, arena } = end.kept;
        let stuck: String = end.stuck.iter().map(|stuck| format!("{stuck}; ")).collect();
        let note = end.note.map(|note| format!("; {}", note.text));
        (self.parts.said)(format!(
            "owner {owner}: {ran}{stuck}its end kept {storage} bytes of its storage and {arena} bytes of its arena \
             mapped; its undo: {:?}; unwound: {}; a panic counts against it: {}{}",
            end.undo,
            end.unwound,
            end.struck,
            note.unwrap_or_default()
        ));
    }
}

pub const PASSED_US: u64 = DRAIN_BOUND_US;

pub fn passed(owner: Option<usize>, seconds: u64) -> String {
    let owner = owner.map_or_else(|| "an owner".to_owned(), |owner| format!("owner {owner}"));
    format!(
        "{owner} has held the process's lock for {seconds} s: the drive's holder turns without the lock \
         from here on"
    )
}

pub struct Guarded<'s, H> {
    holder: H,
    serial: &'s Serial,
    said: &'s dyn Fn(String),
    last: Turn,
    passed: Option<u64>,
    named: bool,
}

pub fn guarded<'s, H>(holder: H, serial: &'s Serial, said: &'s dyn Fn(String)) -> Guarded<'s, H> {
    Guarded {
        holder,
        serial,
        said,
        last: Turn::Lending,
        passed: None,
        named: false,
    }
}

impl<H> Guarded<'_, H> {
    pub fn into_inner(self) -> H {
        self.holder
    }
}

impl<H: Holding> Holding for Guarded<'_, H> {
    type Seat = H::Seat;

    fn lend(&mut self, range: usize) -> Option<H::Seat> {
        self.holder.lend(range)
    }

    fn waits(&self, range: usize) -> bool {
        self.holder.waits(range)
    }

    fn turn(&mut self, now_us: u64) -> Turn {
        let guard = self.serial.try_hold();
        if guard.is_some() {
            (self.passed, self.named) = (None, false);
            self.last = self.holder.turn(now_us);
            return self.last;
        }
        let since = now_us.saturating_sub(*self.passed.get_or_insert(now_us));
        if since >= PASSED_US {
            if !self.named {
                self.named = true;
                (self.said)(passed(self.serial.holder(), since / 1_000_000));
            }
            self.last = self.holder.turn_beside(now_us);
        }
        self.last
    }

    fn turn_beside(&mut self, now_us: u64) -> Turn {
        self.holder.turn_beside(now_us)
    }

    fn close(&mut self, now_us: u64) {
        self.holder.close(now_us);
    }

    fn undrained(&self) -> Option<usize> {
        self.holder.undrained()
    }

    fn failed(&self) -> Option<usize> {
        self.holder.failed()
    }

    fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped> {
        self.holder.ended_proof(range)
    }
}

pub struct Linux<'e> {
    registrations: &'e Registrations,
    supervisor: Arc<Asked>,
}

impl<'e> Linux<'e> {
    /// # Safety
    ///
    /// The caller holds one lock around each [`Frames::register`] call and around the undo of each
    /// registration that call returned. Every call that changes the DPDK heap's size between the first
    /// registration and the last undo holds the same lock.
    pub unsafe fn new(registrations: &'e Registrations, supervisor: Arc<Asked>) -> Self {
        Self {
            registrations,
            supervisor,
        }
    }
}

impl<'e> Frames for Linux<'e> {
    type Platform = LinuxPlatform;
    type Env = &'e Registrations;

    fn platform(&self) -> LinuxPlatform {
        LinuxPlatform
    }

    fn env(&self) -> &'e Registrations {
        self.registrations
    }

    fn arena(
        &self,
        config: &ValidatedBufferConfig,
        held: Option<&HeldStart>,
        budget: &mut EngineBudget,
    ) -> Result<BufferArena<LinuxPlatform>, String> {
        let arena = match held {
            Some(held) => BufferArena::initialize_held(config, held, LinuxPlatform, budget),
            None => BufferArena::initialize(config, LinuxPlatform, budget),
        };
        arena.map_err(|failure| failure.refusal(config))
    }

    fn register<'a>(
        &self,
        env: &'a &'e Registrations,
        arena: &'a BufferArena<LinuxPlatform>,
        policy: DmaPolicy,
        teardown: Duration,
    ) -> Result<ArenaRegistration<'a>, String> {
        // SAFETY: the caller of `Linux::new` holds one lock around this call, around the registration's undo
        // and around every call that changes the DPDK heap's size between the first registration and the
        // last undo.
        let registered = unsafe { ArenaRegistration::register_in(env, arena, policy) };
        let mut registration = registered.map_err(|error| format!("{error:?}"))?;
        let mapped = registration.map();
        let verified = mapped.and_then(|()| registration.verify().map(drop));
        let Err(failed) = verified else {
            return Ok(registration);
        };
        let undone = self.watchdog(teardown).map(|watchdog| {
            let undone = registration.unregister(&watchdog);
            undone.map(drop).map_err(|retained| retained.error)
        });
        Err(format!(
            "the registration's map or verify: {failed:?}; its undo: {undone:?}"
        ))
    }

    fn watchdog(&self, deadline: Duration) -> Result<Watchdog, String> {
        let supervisor: Arc<dyn Supervisor> = self.supervisor.clone();
        let armed = Watchdog::arm(deadline, supervisor);
        armed.map_err(|error| format!("the undo's watchdog: {error}"))
    }
}

pub struct Lending<'f, 'l, N: Native> {
    leased: Cell<Option<Leased<'l, N>>>,
    owner: usize,
    serial: &'f Serial,
    now_us: &'f dyn Fn() -> u64,
    pause: &'f dyn Fn(),
}

impl<'f, 'l, N: Native> Lending<'f, 'l, N> {
    pub fn new(
        leased: Leased<'l, N>,
        (owner, serial): (usize, &'f Serial),
        now_us: &'f dyn Fn() -> u64,
        pause: &'f dyn Fn(),
    ) -> Self {
        Self {
            leased: Cell::new(Some(leased)),
            owner,
            serial,
            now_us,
            pause,
        }
    }

    pub fn take(&self) -> Option<Leased<'l, N>> {
        self.leased.take()
    }

    pub fn holds(&self) -> bool {
        let leased = self.leased.take();
        let holds = leased.is_some();
        self.leased.set(leased);
        holds
    }

    pub fn given_up(&self) -> (Option<DeviceStopped>, Vec<Stuck>) {
        let Some(leased) = self.take() else {
            return (None, Vec::new());
        };
        let place = Place::Driver;
        match halted(leased.into_disk(), self.now_us, self.pause) {
            Ok(proof) => (Some(proof), Vec::new()),
            Err(cause) => {
                let cause = Some(cause);
                (None, vec![Stuck { place, cause }])
            }
        }
    }
}

fn halted<N: Native>(
    mut disk: SpdkDisk<'_, N, Lent>,
    now_us: &dyn Fn() -> u64,
    pause: &dyn Fn(),
) -> Result<DeviceStopped, String> {
    stopped(&mut disk, now_us, pause).ok_or_else(|| {
        format!(
            "the device proved no stop within {} s",
            STOP_BOUND_US / 1_000_000
        )
    })
}

impl<'l, 'b, 'e, N: Native> Devices<SpdkDisk<'l, N, Lent>, Burst<'b, EnaPort<'e>>>
    for Lending<'_, 'l, N>
{
    type Port = EnaPort<'e>;
    type Serial<'g>
        = Serialized<'g>
    where
        Self: 'g;

    fn serial(&self) -> Serialized<'_> {
        self.serial.hold(Some(self.owner))
    }

    fn now_us(&self) -> u64 {
        (self.now_us)()
    }

    fn pause(&self) {
        (self.pause)();
    }

    fn driver(&self, disk: SpdkDisk<'l, N, Lent>) -> Result<DeviceStopped, String> {
        halted(disk, self.now_us, self.pause)
    }

    fn unconnected(&self) -> Option<SpdkDisk<'l, N, Lent>> {
        self.take().map(Leased::into_disk)
    }

    fn port(&self, transport: Burst<'b, EnaPort<'e>>) -> (Option<EnaPort<'e>>, Result<(), String>) {
        let mut port = transport.into_port();
        let stopped = port.stop_once();
        let stopped =
            stopped.map_err(|_| "its function showed no reset behind the stop".to_owned());
        (Some(port), stopped)
    }
}

pub const STOP_BOUND_US: u64 = 4 * DRAIN_BOUND_US;

pub fn stopped<N: Native>(
    disk: &mut SpdkDisk<'_, N, Lent>,
    mut now_us: impl FnMut() -> u64,
    mut park: impl FnMut(),
) -> Option<DeviceStopped> {
    let began = now_us();
    loop {
        let passed = now_us().saturating_sub(began) >= STOP_BOUND_US;
        if disk.quiesce() == QuiesceStatus::Stopped {
            return disk.stop_proof();
        }
        if passed {
            return None;
        }
        park();
    }
}
