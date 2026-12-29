//! [`Ranged`] implements [`Owner`] for the owners of one drive's ranges.

use std::io;
use std::marker::PhantomData;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use super::{Places, Ported, Ports, Several, ported};
use crate::bind::{BootMarkRefusal, OwnerLock, Seating};
use crate::failover::report::Ended;
use crate::host::config::Config;
use crate::host::link::Incarnation;
use crate::host::owner_body::{End, Held, Kept, Owner, Report, Step, Tenure};
use crate::host::owners::Holding;
use crate::host::plan::Plan;
use crate::native::{ArenaRegistration, DeviceStopped, DmaPolicy, Watchdog};
use crate::storage::device::Native;
use crate::storage::{
    BufferArena, CpuSet, EngineBudget, Platform, Seat, Storage, Turn, ValidatedBufferConfig,
};

pub trait Frames: Sync {
    type Platform: Platform;
    type Env;

    fn platform(&self) -> Self::Platform;

    fn env(&self) -> Self::Env;

    fn arena(
        &self,
        config: &ValidatedBufferConfig,
        budget: &mut EngineBudget,
    ) -> Result<BufferArena<Self::Platform>, String>;

    fn register<'a>(
        &self,
        env: &'a Self::Env,
        arena: &'a BufferArena<Self::Platform>,
        policy: DmaPolicy,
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
}

pub trait Serves<P: Platform, N: Native, Q: Ports<P>>: Sync {
    type Client;
    type Returned<'l>;

    fn serve<'l, 't>(
        &self,
        frame: Frame<'l, '_, 't, P, N, Q::Up<'t>>,
    ) -> Tenure<Self::Client, Self::Returned<'l>>;
}

#[derive(Default)]
struct Slot {
    plan: Option<Plan>,
    budget: Option<EngineBudget>,
}

pub struct Parts<'a, F, Q, S> {
    pub several: &'a Several,
    pub places: &'a Places<'a>,
    pub permitted: &'a [u32],
    pub standing: u32,
    pub controller: Option<&'a str>,
    pub boot: Option<&'a str>,
    pub bind: &'a (dyn Fn(u32) -> io::Result<Option<io::Error>> + Sync),
    pub frames: &'a F,
    pub ports: &'a Q,
    pub serves: &'a S,
    pub said: &'a (dyn Fn(String) + Sync),
}

pub struct Ranged<'a, F, N, Q, S> {
    parts: Parts<'a, F, Q, S>,
    serial: Mutex<()>,
    slots: Vec<Mutex<Slot>>,
    _native: PhantomData<fn() -> N>,
}

impl<'a, F, N, Q, S> Ranged<'a, F, N, Q, S> {
    pub fn new(parts: Parts<'a, F, Q, S>) -> Self {
        let owners = parts.several.owners().len();
        Self {
            parts,
            serial: Mutex::new(()),
            slots: (0..owners).map(|_| Mutex::default()).collect(),
            _native: PhantomData,
        }
    }

    pub fn serial(&self) -> &Mutex<()> {
        &self.serial
    }

    fn slot(&self, owner: usize) -> Result<MutexGuard<'_, Slot>, String> {
        let slot = self.slots.get(owner);
        let slot = slot.ok_or_else(|| format!("the process plans no owner {owner}"))?;
        Ok(slot.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn plan(&self, owner: usize) -> Result<Plan, String> {
        let plan = self.slot(owner)?.plan.clone();
        plan.ok_or_else(|| format!("owner {owner} holds no place in the host's table"))
    }
}

fn unserved<C, R>(label: Ended) -> Tenure<C, R> {
    Tenure {
        label: Some(label),
        planned: false,
        unpublished: None,
        client: None,
        returned: None,
        proof: None,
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
        = MutexGuard<'g, ()>
    where
        Self: 'g;
    type Refusal = String;

    fn place(&self, owner: usize, _: Kept) -> Result<usize, String> {
        let planned = self.parts.several.owners().get(owner);
        let planned = planned.ok_or_else(|| format!("the process plans no owner {owner}"))?;
        let permitted = planned.plan.permitted(self.parts.permitted);
        let seating = Seating {
            permitted: &permitted,
            standing: self.parts.standing,
            controller: self.parts.controller,
            arena: planned.plan.backing()?,
            bind: self.parts.bind,
        };
        let (name, bytes) = (planned.config.state.as_path(), planned.plan.budgets());
        let seated = self.parts.places.seat(owner, name, bytes, &seating);
        let (seat, rebound) = seated.map_err(|unplaced| unplaced.to_string())?;
        let mut slot = self.slot(owner)?;
        let first = slot.plan.is_none().then(|| seat.said().iter().cloned());
        for line in first.into_iter().flatten().chain(rebound) {
            (self.parts.said)(format!("owner {owner}: {line}"));
        }
        let recovery: Vec<usize> = seat.recovery().iter().map(|cpu| *cpu as usize).collect();
        let recovery = CpuSet::from_cpus(&recovery);
        let recovery = recovery.ok_or("a recovery CPU is beyond the affinity mask")?;
        slot.plan = Some(planned.plan.clone().seated(recovery, seat.node())?);
        Ok(owner)
    }

    fn lock(&self, owner: usize) -> Result<OwnerLock, String> {
        let planned = self.parts.several.owners().get(owner);
        let planned = planned.ok_or_else(|| format!("the process plans no owner {owner}"))?;
        OwnerLock::acquire(&planned.config.state)
            .map_err(|error| format!("the lock of {}: {error}", planned.config.state.display()))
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
        if dataplane.dma.allow_no_iommu {
            return Err(
                "a process of several owners maps its arenas on a host with an IOMMU alone: the start \
                 files of a host without one are one owner's"
                    .to_owned(),
            );
        }
        let config = dataplane.arena.validate();
        let config = config.map_err(|error| format!("arena config: {error:?}"))?;
        let mut budget = EngineBudget::new(plan.allowance());
        let arena = self.parts.frames.arena(&config, &mut budget)?;
        self.slot(owner)?.budget = Some(budget);
        Ok(arena)
    }

    fn serial(&self) -> MutexGuard<'_, ()> {
        self.serial.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn register<'x>(
        &self,
        owner: usize,
        env: &'x F::Env,
        arena: &'x BufferArena<F::Platform>,
    ) -> Result<ArenaRegistration<'x>, String> {
        let policy = self.plan(owner)?.dataplane().dma;
        self.parts.frames.register(env, arena, policy)
    }

    fn tenure<'l, 'f, 't>(
        &self,
        held: Held<'l, 'f, 't, Self>,
    ) -> Tenure<S::Client, S::Returned<'l>> {
        let owner = held.owner;
        let say = |line: String| (self.parts.said)(format!("owner {owner}: {line}"));
        let planned = self.parts.several.owners().get(owner);
        let taken = self
            .slot(owner)
            .map(|mut slot| (slot.plan.clone(), slot.budget.take()));
        let (Some(planned), Ok((Some(plan), Some(mut budget)))) = (planned, taken) else {
            say("its tenure found no plan or no budget of its frame".to_owned());
            return unserved(Ended::Fault);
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
            ..
        } = held;
        if let Err(unlent) = lock.lend_entry(seat.entry().clone()) {
            say(format!(
                "its lock takes no entry of the drive, since an owner of a range records an interface \
                 alone: {unlent:?}"
            ));
            return unserved(Ended::Fault);
        }
        let serve = |port: &mut Q::Up<'t>, registration: &mut ArenaRegistration<'t>| {
            self.parts.serves.serve(Frame {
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
                budget: &mut budget,
                stop,
                report,
            })
        };
        let listed = plan.dataplane().dma.allow_no_iommu;
        let port = || {
            let (ports, serial) = (self.parts.ports, &self.serial);
            let ported = ported(ports, owner, arena, registration, serial, serve);
            let proven = match &ported {
                Ok(ported) => ported.proven,
                Err(_) => registration.devices() == 0,
            };
            (ported, proven)
        };
        let (ported, unlifted) = match under_mark(lock, self.parts.boot, listed, port) {
            Ok(ran) => ran,
            Err(marked) => {
                say(format!(
                    "the mark of the boot in its state directory: {marked}"
                ));
                return unserved(Ended::Fault);
            }
        };
        if let Some(unlifted) = unlifted {
            say(unlifted.to_string());
        }
        match ported {
            Err(refused) => {
                say(format!("its port is refused: {refused:?}"));
                unserved(Ended::Fault)
            }
            Ok(Ported { served: None, .. }) => unserved(Ended::Rerun),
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

    fn watchdog(&self) -> Result<Watchdog, String> {
        let first = self.parts.several.owners().first();
        let first = first.ok_or("the process plans no owner")?;
        self.parts.frames.watchdog(first.plan.dataplane().teardown)
    }

    fn room(&self, place: &mut usize, kept: Kept) -> bool {
        let bytes = kept.storage.saturating_add(kept.arena);
        self.parts.places.grow(*place, bytes).is_ok()
    }

    fn refused(&self, owner: usize, step: Step, refusal: String) {
        (self.parts.said)(format!(
            "owner {owner}: its start is refused at {step:?}: {refusal}"
        ));
    }

    fn ended(&self, owner: usize, end: End) {
        let whole = end.kept.is_none() && end.undo.is_none() && !end.unwound;
        if whole {
            return;
        }
        let Kept { storage, arena } = end.kept;
        let note = end.note.map(|note| format!("; {}", note.text));
        (self.parts.said)(format!(
            "owner {owner}: its end kept {storage} bytes of its storage and {arena} bytes of its arena \
             mapped; its undo: {:?}; unwound: {}{}",
            end.undo,
            end.unwound,
            note.unwrap_or_default()
        ));
    }
}

pub struct Guarded<'s, H> {
    holder: H,
    serial: &'s Mutex<()>,
    last: Turn,
}

pub fn guarded<H>(holder: H, serial: &Mutex<()>) -> Guarded<'_, H> {
    Guarded {
        holder,
        serial,
        last: Turn::Lending,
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
        let guard = match self.serial.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        };
        if guard.is_some() {
            self.last = self.holder.turn(now_us);
        }
        self.last
    }

    fn close(&mut self, now_us: u64) {
        self.holder.close(now_us);
    }

    fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped> {
        self.holder.ended_proof(range)
    }
}

#[derive(Debug)]
pub enum Marked {
    Stands(BootMarkRefusal),
    Unread,
    Lay(BootMarkRefusal),
}

impl std::fmt::Display for Marked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stands(refused) => write!(f, "{refused}"),
            Self::Unread => write!(
                f,
                "the host's boot id cannot be read, so no mark of the boot is laid, and this host may run \
                 without an IOMMU"
            ),
            Self::Lay(refused) => write!(f, "{refused}"),
        }
    }
}

pub fn under_mark<T>(
    lock: &OwnerLock,
    boot: Option<&str>,
    listed: bool,
    port: impl FnOnce() -> (T, bool),
) -> Result<(T, Option<BootMarkRefusal>), Marked> {
    lock.admit_boot(boot).map_err(Marked::Stands)?;
    let laid = match (listed, boot) {
        (false, _) => None,
        (true, Some(boot)) => Some(lock.lay_boot_mark(boot).map_err(Marked::Lay)?),
        (true, None) => return Err(Marked::Unread),
    };
    let (served, proven) = port();
    let unlifted = match (proven, laid) {
        (true, Some(laid)) => lock.lift_boot_mark(laid).err(),
        _ => None,
    };
    Ok((served, unlifted))
}
