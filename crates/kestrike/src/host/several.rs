//! [`road`] selects whole-device or per-range ownership from `config.owners`. [`Several`] holds the per-range
//! plans in owner-index order.
//!
//! Invariants:
//!
//! - ONE-IS-WHOLE: for `config.owners == super::config::OWNERS`, [`road`] returns [`Road::Whole`] before
//!   per-owner planning.
//! - EVERY-OWNER-PLANNED: [`Several`] holds one [`Planned`] for each owner index. Each plan comes from
//!   [`Plan::of_owner`] and each configuration from [`Config::owner`].

use std::cell::Cell;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};

use super::agent::RESTART_GRACE_US;
use super::config::Config;
use super::owner_body::{Owner, body};
use super::owners::{self, Ending, Holding, Over, Owners, Ran, WAITED_US};
use super::plan::{Plan, Refused, range_entry};
use super::time_namespace;
use crate::bind::{
    BootMark, BudgetsRefusal, Held as HeldFiles, HeldRanges, HeldStart, Host, NvmeBinding,
    OWNER_PROCESSORS, OwnerBudgets, OwnerLock, Seat, Seating,
};
use crate::failover::records::{Layout, VolumeId, delta_blocks};
use crate::failover::report::Ended;
use crate::native::{
    ArenaRegistration, Dataplane, DeviceStopped, DmaObserved, RegistrationError, Retained,
    Returned, Unregistered, Watchdog,
};
use crate::storage::device::{Native, serves_kind};
use crate::storage::{
    BufferArena, CpuSet, DRAIN_BOUND_US, Drive, EngineBudget, HostShare, Platform, Turn, contain,
};

const HUGEPAGE: u64 = 2 << 20;

#[derive(Debug)]
pub struct Planned {
    pub config: Config,
    pub plan: Plan,
    /// `range` names the owner's planned range on `mapped.volume`.
    pub range: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unplanned {
    pub owner: u8,
    pub refused: Refused,
}

#[derive(Debug)]
pub struct Several {
    owners: Vec<Planned>,
}

#[derive(Debug)]
pub enum Road {
    Whole,
    Ranges(Several),
}

/// # Errors
///
/// [`road`] returns [`Unplanned`] with the index of the first owner that [`Plan::of_owner`] or
/// [`Config::owner`] refuses.
pub fn road(config: &Config, recovery: CpuSet, mapped: &NvmeBinding) -> Result<Road, Unplanned> {
    if config.owners == super::config::OWNERS {
        return Ok(Road::Whole);
    }
    let mut owners = Vec::with_capacity(usize::from(config.owners));
    for owner in 0..config.owners {
        let unplanned = |refused| Unplanned { owner, refused };
        let plan = Plan::of_owner(config, recovery, Some(mapped), owner).map_err(unplanned)?;
        let name = plan.range().and_then(|range| range.name(&mapped.volume));
        let (Some(config), Some(range)) = (config.owner(owner), name) else {
            let refusal = format!("owner {owner} has no configuration or no range of its own");
            return Err(unplanned(Refused {
                keys: &["owners"],
                refusal,
            }));
        };
        owners.push(Planned {
            config,
            plan,
            range,
        });
    }
    Ok(Road::Ranges(Several { owners }))
}

/// # Errors
///
/// `volumes` returns [`Refused`] if `range_entry` fails for any owner or `VolumeId::new` rejects the resulting
/// range name.
pub fn volumes(config: &Config, mapped: &NvmeBinding) -> Result<Vec<VolumeId>, Refused> {
    if config.owners == super::config::OWNERS {
        return Ok(Vec::new());
    }
    let named = |owner| {
        let entry = range_entry(Some(mapped), config.owners, owner)?;
        VolumeId::new(&entry.volume).ok_or_else(|| Refused {
            keys: &["owners"],
            refusal: format!("the range `{}` is no volume's name", entry.volume),
        })
    };
    (0..config.owners).map(named).collect()
}

/// If `serves_kind(mapped.kind, mapped.pci)` returns `false`, the run stops before taking a lock or opening the
/// device.
pub fn gated(mapped: &NvmeBinding) -> Result<(), String> {
    match serves_kind(mapped.kind, mapped.pci) {
        true => Ok(()),
        false => Err(format!(
            "this build's serving gate refuses a drive of kind {}, so the run takes no lock and opens no \
             device",
            mapped.kind
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cost {
    pub owners: u8,
    pub arena: u64,
    pub budgets: u64,
    pub journal: u64,
    pub pass: u32,
    pub share: HostShare,
}

impl Cost {
    pub fn arenas(&self) -> u64 {
        self.arena.saturating_mul(u64::from(self.owners))
    }

    pub fn hugepages(&self) -> u64 {
        (self.arena.div_ceil(HUGEPAGE)).saturating_mul(u64::from(self.owners))
    }

    pub fn memory(&self) -> u64 {
        self.budgets.saturating_mul(u64::from(self.owners))
    }

    pub fn journals(&self) -> u64 {
        self.journal.saturating_mul(u64::from(self.owners))
    }

    pub fn passes(&self) -> u64 {
        u64::from(self.pass).saturating_mul(u64::from(self.owners))
    }

    pub fn processors(&self) -> usize {
        usize::from(self.owners).saturating_mul(OWNER_PROCESSORS)
    }
}

#[derive(Debug)]
pub enum Unfit {
    Arena { owner: usize, refused: String },
    Host(BudgetsRefusal),
    Rings(String),
}

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Arena { owner, refused } => write!(f, "owner {owner}: {refused}"),
            Self::Host(refused) => write!(f, "{refused}"),
            Self::Rings(lacks) => write!(
                f,
                "a process of several owners starts none: {}",
                lacks.trim_end()
            ),
        }
    }
}

impl Cost {
    pub fn of<'p>(plans: impl IntoIterator<Item = &'p Plan>) -> Result<Option<Self>, Unfit> {
        let mut cost: Option<Self> = None;
        for (owner, plan) in plans.into_iter().enumerate() {
            let arena = plan.backing();
            let arena = arena.map_err(|refused| Unfit::Arena { owner, refused })?;
            let layout = plan.layout();
            let so_far = cost.unwrap_or(Self {
                owners: 0,
                arena: 0,
                budgets: 0,
                journal: 0,
                pass: 0,
                share: plan.recovery_share(),
            });
            cost = Some(Self {
                owners: so_far.owners.saturating_add(1),
                arena: so_far.arena.max(arena),
                budgets: so_far.budgets.max(plan.budgets()),
                journal: so_far.journal.max(delta_blocks(&layout)),
                pass: so_far.pass.max(layout.slot_units),
                share: so_far.share,
            });
        }
        Ok(cost)
    }
}

impl Several {
    pub fn ranges(&self) -> Vec<(&str, Layout)> {
        let owners = self.owners.iter();
        owners
            .map(|planned| (planned.range.as_str(), planned.plan.layout()))
            .collect()
    }

    pub fn owners(&self) -> &[Planned] {
        &self.owners
    }

    pub fn region_lines(&self) -> Vec<String> {
        let owners = self.owners.iter().enumerate();
        owners
            .filter_map(|(owner, planned)| {
                let line = planned.plan.region_line()?;
                Some(format!("owner {owner}: {line}"))
            })
            .collect()
    }

    pub fn cost(&self) -> Result<Cost, Unfit> {
        let cost = Cost::of(self.owners.iter().map(|planned| &planned.plan))?;
        cost.ok_or(Unfit::Arena {
            owner: 0,
            refused: "the process plans no owner".to_owned(),
        })
    }

    /// The process asks this behind the lift of an earlier start's mark: files that still stand count, and the
    /// refusal names them ahead of the process's first owner.
    pub fn admitted(
        &self,
        host: &Host,
        locks: &Path,
        seating: &Seating<'_>,
        rings: Result<(), String>,
        observed: DmaObserved,
    ) -> Result<Admitted, Unfit> {
        rings.map_err(Unfit::Rings)?;
        let cost = self.cost()?;
        let seating = Seating {
            arena: cost.arena,
            checks: (self.owners.iter())
                .map(|planned| planned.plan.body_checkers())
                .max()
                .unwrap_or(0),
            ..*seating
        };
        for planned in &self.owners {
            let (name, bytes) = (planned.config.state.as_path(), planned.plan.budgets());
            OwnerBudgets::nameable(locks, name, bytes).map_err(Unfit::Host)?;
        }
        OwnerBudgets::admits(host, locks, cost.owners, cost.budgets, &seating)
            .map_err(Unfit::Host)?;
        let first = self.owners.first().map(|planned| planned.plan.dataplane());
        let listed = first.is_some_and(|dataplane| observed.listed(dataplane.dma));
        Ok(Admitted {
            cost,
            ground: Ground::of(listed),
        })
    }

    /// Lays the ranges' directories of a process whose devices can reach memory without an IOMMU. `laid` is the
    /// process's own mark of the boot, which stands ahead of the first directory.
    ///
    /// # Errors
    ///
    /// `held` refuses such a process that laid no mark, and a pool that is no mount of the arena's page size.
    pub fn held(
        &self,
        lock: &OwnerLock,
        pool: &Path,
        laid: Option<&BootMark>,
        ground: Ground,
    ) -> Result<Option<HeldRanges>, String> {
        if ground == Ground::Iommu {
            return Ok(None);
        }
        let first = self.owners.first().map(|planned| planned.plan.dataplane());
        let first = first.ok_or("the process plans no owner")?;
        laid.ok_or("the process laid no mark of the boot ahead of its ranges' directories")?;
        let page = u64::try_from(first.arena.hugepage.bytes()).unwrap_or(u64::MAX);
        let ranges = u32::try_from(self.owners.len()).ok();
        let ranges = ranges.and_then(NonZeroU32::new);
        let ranges = ranges.ok_or("the process plans no owner")?;
        let held = lock.held_ranges(pool, ranges).map_err(|error| {
            format!(
                "the ranges' directories under the hugepage pool {}: {error}",
                pool.display()
            )
        })?;
        for range in 0..ranges.get() {
            let paged = held.range(range).map(|range| range.directory_of(page));
            if let Some(Err(refused)) = paged {
                let _ = held.clear_behind(true);
                return Err(refused);
            }
        }
        Ok(Some(held))
    }

    pub fn run<H, O>(
        &self,
        admitted: &Admitted,
        owners: Owners<'_, H>,
        owner: &O,
        said: &(dyn Fn(String) + Sync),
    ) -> Result<Ran<H>, Unstarted>
    where
        H: Holding,
        O: Owner<Seat = H::Seat>,
    {
        let (planned, given) = (self.owners.len(), owners.ranges.len());
        if planned != given || usize::from(admitted.cost.owners) != planned {
            return Err(Unstarted::Ranges {
                planned,
                given,
                admitted: admitted.cost.owners,
            });
        }
        bodies(owners, owner, admitted.ground, said).map_err(Unstarted::Time)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Admitted {
    cost: Cost,
    ground: Ground,
}

impl Admitted {
    pub fn cost(&self) -> Cost {
        self.cost
    }

    pub fn ground(&self) -> Ground {
        self.ground
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    Iommu,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Custody {
    Parks,
    Leaves,
}

impl Ground {
    pub fn of(files: bool) -> Self {
        match files {
            true => Self::Files,
            false => Self::Iommu,
        }
    }

    fn custody(self) -> Custody {
        match self {
            Self::Iommu => Custody::Parks,
            Self::Files => Custody::Leaves,
        }
    }

    fn end(self) -> &'static str {
        match self {
            Self::Iommu => {
                "the host's IOMMU contains its device: end this process, and the next start brings the \
                 owner up again"
            }
            Self::Files => {
                "its range's files and the boot's mark stay behind this process, and the next start proves \
                 the device quiet or asks for a reboot"
            }
        }
    }

    fn act(self) -> &'static str {
        match self {
            Self::Iommu => {
                "the host's IOMMU contains its device: stop this process at its next planned restart, \
                 and the owner starts with it"
            }
            Self::Files => {
                "its range's files and the boot's mark stay behind this process's end: stop this \
                 process at its next planned restart, and its next start proves the device quiet or \
                 asks for a reboot"
            }
        }
    }
}

fn others(lost: bool) -> &'static str {
    match lost {
        true => "each other owner serves until its own next end and starts no more",
        false => "the other owners serve on",
    }
}

pub fn stays(owner: usize, owners: usize, lost: bool, ground: Ground) -> String {
    format!(
        "owner {owner} ended with a device of its registration not proven stopped or with its teardown \
         past its deadline: {}, and range {owner} of the drive's {owners} is out until this process \
         starts again; its arena stays mapped and the owner starts no more in this process; {}",
        others(lost),
        ground.act()
    )
}
pub fn unstarted(owner: usize, by: usize) -> String {
    format!(
        "owner {owner} starts no more: the port of owner {by} is not proven stopped, its driver gave \
         its rings back to the memory every port of this process takes its own from, and no owner of this \
         process starts again"
    )
}

pub fn awaits(owner: usize, cause: Option<&str>) -> String {
    format!(
        "owner {owner} waits to start: the drive's first range has no format yet, and owner 0, whose start gives \
         it one, ended ahead of it: {}",
        cause.unwrap_or("no cause is stated")
    )
}

pub fn unformatted(owner: usize) -> String {
    format!(
        "owner {owner} starts no more in this process: owner 0 ended for good ahead of the format of the \
         drive's first range, which each later range waits for; the next start of the process tries the first \
         range again"
    )
}

pub fn unwound(owner: usize, owners: usize, lost: bool, ground: Ground) -> String {
    format!(
        "owner {owner} unwound outside its tenure: {}, and range {owner} of the drive's {owners} is out until this \
         process starts again; what its frame left mapped or registered is not known, so the owner \
         starts no more in this process; {}",
        others(lost),
        ground.act()
    )
}

pub fn still(owner: usize, owners: usize, holds: Option<String>, ground: Ground) -> String {
    let holds = holds.unwrap_or_else(|| "what its frame left mapped or registered".to_owned());
    format!(
        "every owner of this process has ended, and owner {owner}, range {owner} of the drive's {owners}, \
         still holds {holds}; {}",
        ground.end()
    )
}

pub fn unanswered(owner: usize) -> String {
    format!(
        "the drive did not answer a command of owner {owner} within {} s of the owner's stop: the drive \
         closes, since its controller's disable alone ends that command, and every owner of this process \
         stops with it",
        DRAIN_BOUND_US / 1_000_000
    )
}

pub fn unwritten(owner: usize) -> String {
    format!(
        "a write of owner {owner} did not end as written and can still land: the drive closes, since its \
         controller's disable alone ends that write, and every owner of this process stops with it"
    )
}

fn quiet(owner: usize) -> String {
    format!(
        "owner {owner} said no status for {} s and did not end within {} s of its stop",
        RESTART_GRACE_US / 1_000_000,
        DRAIN_BOUND_US / 1_000_000
    )
}

pub fn silent(owner: usize) -> String {
    format!(
        "{}: the drive closes, and every owner of this process stops with it",
        quiet(owner)
    )
}

/// The cause that a process's end line states where the loop closed the drive for the silence of `owner`.
pub fn silenced(owner: usize) -> String {
    format!("{}, so the drive closed", quiet(owner))
}

pub fn waited(owner: usize, seconds: u64) -> String {
    format!(
        "owner {owner} has not ended {seconds} s behind the stop of every owner: the process waits for \
         its thread"
    )
}

pub fn unmapped(owner: usize, seconds: u64) -> String {
    format!(
        "owner {owner} has mapped no arena {seconds} s behind its turn to start: the owners behind it wait \
         for its arena no longer"
    )
}

struct Watched<'w, H> {
    holder: H,
    closing: &'w Cell<bool>,
    said: &'w dyn Fn(String),
    behind: &'w Behind,
    cause: &'w dyn Fn(usize) -> Option<String>,
}

struct Behind {
    lost: OnceLock<usize>,
    told: Vec<AtomicBool>,
}

impl Behind {
    fn of(owners: usize) -> Self {
        Self {
            lost: OnceLock::new(),
            told: (0..owners).map(|_| AtomicBool::new(false)).collect(),
        }
    }

    fn line(&self, at: usize) -> Option<String> {
        let by = self.lost.get().filter(|by| **by != at)?;
        let first = !self.told[at].swap(true, Ordering::AcqRel);
        first.then(|| unstarted(at, *by))
    }
}

impl<H: Holding> Holding for Watched<'_, H> {
    type Seat = H::Seat;

    fn lend(&mut self, range: usize) -> Option<H::Seat> {
        self.holder.lend(range)
    }

    fn waits(&self, range: usize) -> bool {
        self.holder.waits(range)
    }

    fn turn(&mut self, now_us: u64) -> Turn {
        let turned = self.holder.turn(now_us);
        if turned != Turn::Lending && !self.closing.replace(true) {
            let unwritten = || self.holder.failed().map(unwritten);
            let cause = self.holder.undrained().map(unanswered).or_else(unwritten);
            cause.into_iter().for_each(self.said);
        }
        turned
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

    fn silent(&mut self, range: usize) {
        (self.said)(silent(range));
    }

    fn unmapped(&mut self, range: usize, waited_us: u64) {
        (self.said)(unmapped(range, waited_us / 1_000_000));
    }

    fn unstarted(&mut self, range: usize) {
        if let Some(line) = self.behind.line(range) {
            (self.said)(line);
        }
    }

    fn unformatted(&mut self, range: usize) {
        (self.said)(unformatted(range));
    }

    fn awaits(&mut self, range: usize) {
        (self.said)(awaits(range, (self.cause)(0).as_deref()));
    }

    fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped> {
        self.holder.ended_proof(range)
    }
}

pub(crate) fn bodies<H, O>(
    owners: Owners<'_, H>,
    owner: &O,
    ground: Ground,
    said: &(dyn Fn(String) + Sync),
) -> Result<Ran<H>, time_namespace::Refused>
where
    H: Holding,
    O: Owner<Seat = H::Seat>,
{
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
    let running: Vec<AtomicBool> = ranges.iter().map(|_| AtomicBool::new(false)).collect();
    let behind = Behind::of(ranges.len());
    let (closing, read) = (Cell::new(false), Cell::new(0_u64));
    let mut clock = || {
        read.set(now_us());
        read.get()
    };
    let (mut asked, mut named) = (None, vec![false; ranges.len()]);
    let mut parked = || {
        park();
        if !stop.load(Ordering::Acquire) && !closing.get() {
            return;
        }
        let since = read.get().saturating_sub(*asked.get_or_insert(read.get()));
        if since < WAITED_US {
            return;
        }
        for (at, named) in named.iter_mut().enumerate() {
            if !*named && running[at].load(Ordering::Acquire) {
                *named = true;
                said(waited(at, since / 1_000_000));
            }
        }
    };
    let cause = |at: usize| owner.cause(at);
    let watched = Owners {
        holder: Watched {
            holder,
            closing: &closing,
            said,
            behind: &behind,
            cause: &cause,
        },
        ranges,
        policy,
        ended,
        time,
        stop,
        now_us: &mut clock,
        park: &mut parked,
    };
    let ran = owners::run(watched, &|start| {
        let at = start.owner;
        running[at].store(true, Ordering::Release);
        let ending = contain(|| body(owner, start, &|| behind.lost.get().is_some()));
        running[at].store(false, Ordering::Release);
        let (ending, line) = match ending {
            Ok(ending) => {
                let line = ending
                    .held
                    .then(|| stays(at, ranges.len(), ending.lost, ground));
                (ending, line)
            }
            Err(_) => {
                let ending = Ending {
                    label: Some(Ended::Rerun),
                    planned: false,
                    unpublished: None,
                    entry: None,
                    last: false,
                    held: true,
                    lost: !owner.port_stopped(at),
                    done: false,
                };
                let line = unwound(at, ranges.len(), ending.lost, ground);
                (ending, Some(line))
            }
        };
        // The loss stands ahead of its line, so an owner that ends behind the line names the port.
        if ending.lost {
            let _ = behind.lost.set(at);
        }
        if let Some(line) = line {
            said(line);
        }
        if let Some(line) = behind.line(at) {
            said(line);
        }
        ending
    })?;
    for at in &ran.held {
        said(still(*at, ranges.len(), owner.holds(*at), ground));
    }
    Ok(Ran {
        over: ran.over,
        holder: ran.holder.holder,
        held: ran.held,
    })
}

#[derive(Debug)]
pub enum Unstarted {
    Ranges {
        planned: usize,
        given: usize,
        admitted: u8,
    },
    Time(time_namespace::Refused),
}

pub trait Ports<P: Platform>: Sync {
    type Up<'t>;
    type Refusal;

    fn up<'t>(
        &self,
        owner: usize,
        arena: &'t BufferArena<P>,
        registration: &mut ArenaRegistration<'t>,
        budget: &mut EngineBudget,
    ) -> Result<Self::Up<'t>, Self::Refusal>;

    fn down<'t>(
        &self,
        owner: usize,
        up: Self::Up<'t>,
        registration: &mut ArenaRegistration<'t>,
    ) -> bool;
}

/// [`Lends`] scopes access to an owner's raised port to the body of [`Lends::lend`].
pub trait Lends<'e, P: Platform>: Ports<P> {
    /// `lend` passes the [`Dataplane`] for `up` to `body`.
    ///
    /// # Errors
    ///
    /// If `lend` cannot provide the [`Dataplane`] for `up`, it returns `Err(Self::Refusal)` before calling `body`.
    fn lend<'t, X, R>(
        &self,
        up: &mut Self::Up<'t>,
        places: (&BufferArena<P>, &ArenaRegistration<'t>),
        budget: &mut EngineBudget,
        beside: &mut X,
        body: impl for<'b> FnOnce(Dataplane<'b, 'e, P>, &'b mut X) -> (Option<Returned<'b, 'e>>, R),
    ) -> Result<R, Self::Refusal>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ported<T> {
    pub served: Option<T>,
    pub proven: bool,
}

#[derive(Debug, Default)]
pub struct Serial {
    lock: Mutex<()>,
    holder: AtomicUsize,
}

pub struct Serialized<'s> {
    holder: &'s AtomicUsize,
    _guard: MutexGuard<'s, ()>,
}

impl Drop for Serialized<'_> {
    fn drop(&mut self) {
        self.holder.store(0, Ordering::Release);
    }
}

impl Serial {
    fn held<'s>(&'s self, guard: MutexGuard<'s, ()>, owner: Option<usize>) -> Serialized<'s> {
        let holder = owner.map_or(usize::MAX, |owner| owner.saturating_add(1));
        self.holder.store(holder, Ordering::Release);
        Serialized {
            holder: &self.holder,
            _guard: guard,
        }
    }

    pub fn hold(&self, owner: Option<usize>) -> Serialized<'_> {
        let guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.held(guard, owner)
    }

    pub fn try_hold(&self) -> Option<Serialized<'_>> {
        match self.lock.try_lock() {
            Ok(guard) => Some(self.held(guard, None)),
            Err(TryLockError::Poisoned(poisoned)) => Some(self.held(poisoned.into_inner(), None)),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    pub fn holder(&self) -> Option<usize> {
        match self.holder.load(Ordering::Acquire) {
            0 | usize::MAX => None,
            holder => Some(holder - 1),
        }
    }
}

pub fn ported<'t, P, Q, T>(
    ports: &Q,
    owner: usize,
    arena: &'t BufferArena<P>,
    registration: &mut ArenaRegistration<'t>,
    budget: &mut EngineBudget,
    serial: &Serial,
    serve: impl FnOnce(&mut Q::Up<'t>, &mut ArenaRegistration<'t>, &mut EngineBudget) -> T,
) -> Result<Ported<T>, Q::Refusal>
where
    P: Platform,
    Q: Ports<P>,
{
    let mut up = {
        let _serial = serial.hold(Some(owner));
        ports.up(owner, arena, registration, budget)?
    };
    let served = contain(|| serve(&mut up, registration, budget)).ok();
    if served.is_none() {
        super::panic_note::strike(owner);
    }
    let _serial = serial.hold(Some(owner));
    let proven = ports.down(owner, up, registration);
    Ok(Ported { served, proven })
}

#[derive(Debug)]
pub enum Held {
    Loop,
    Owners(Vec<usize>),
    Function(String),
    Unproven,
    Proof(RegistrationError),
    Undo,
    Detach,
}

impl std::fmt::Display for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Loop => write!(
                f,
                "the drive's holder proved no disable of the controller, or a driver can still call it"
            ),
            Self::Owners(owners) => write!(
                f,
                "owners {owners:?} ended with a device of their registration not proven stopped"
            ),
            Self::Function(shown) => {
                write!(f, "a listed network function is not shown stopped: {shown}")
            }
            Self::Unproven => write!(f, "the drive gave no proof of its stop"),
            Self::Proof(refused) => write!(
                f,
                "the holder's registration refused the drive's stop proof: {refused:?}"
            ),
            Self::Undo => write!(f, "the holder's registration is not undone"),
            Self::Detach => write!(f, "the drive's detach is refused"),
        }
    }
}

pub enum Left<'a> {
    Registered(Box<ArenaRegistration<'a>>),
    Retained(Retained<'a>),
    Undone(Unregistered<'a>),
}

pub enum Closed<'l, 'a, N: Native> {
    Released {
        mark: Option<BootMark>,
        undone: Unregistered<'a>,
        files: std::io::Result<Option<HeldFiles>>,
    },
    Kept {
        held: Held,
        custody: Custody,
        drive: Box<Drive<'l, N>>,
        left: Left<'a>,
    },
}

impl<N: Native> Closed<'_, '_, N> {
    pub fn released(&self) -> bool {
        matches!(self, Self::Released { .. })
    }
}

pub fn close<'l, 'a, N: Native>(
    ran: Ran<Drive<'l, N>>,
    functions: impl FnOnce() -> Result<(), String>,
    mut registration: ArenaRegistration<'a>,
    watchdog: &Watchdog,
    files: Option<&HeldRanges>,
) -> Closed<'l, 'a, N> {
    let Ran {
        over,
        holder: mut drive,
        held,
    } = ran;
    let custody = Ground::of(files.is_some()).custody();
    let kept = |held, drive: Drive<'l, N>, left| Closed::Kept {
        held,
        custody,
        drive: Box::new(drive),
        left,
    };
    let registered = |registration| Left::Registered(Box::new(registration));
    if over == Over::Kept {
        return kept(Held::Loop, drive, registered(registration));
    }
    if !held.is_empty() {
        return kept(Held::Owners(held), drive, registered(registration));
    }
    if let Err(shown) = functions() {
        return kept(Held::Function(shown), drive, registered(registration));
    }
    let Some(proof) = drive.stop_proof() else {
        return kept(Held::Unproven, drive, registered(registration));
    };
    if let Err(refused) = registration.device_stopped(proof) {
        return kept(Held::Proof(refused), drive, registered(registration));
    }
    let undone = match registration.unregister(watchdog) {
        Ok(undone) => undone,
        Err(retained) => return kept(Held::Undo, drive, Left::Retained(retained)),
    };
    match drive.detach(&undone) {
        Ok(mark) => Closed::Released {
            mark,
            undone,
            files: files.map_or(Ok(None), |files| files.clear_behind(true)),
        },
        Err(drive) => Closed::Kept {
            held: Held::Detach,
            custody,
            drive,
            left: Left::Undone(undone),
        },
    }
}

#[derive(Debug)]
pub enum Unplaced {
    Owner(usize),
    Host(BudgetsRefusal),
    Held(std::io::Error),
}

impl std::fmt::Display for Unplaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Owner(owner) => write!(f, "the process holds no place for owner {owner}"),
            Self::Host(refused) => write!(f, "{refused}"),
            Self::Held(error) => write!(
                f,
                "the host's table takes no name of the range's held directory: {error}"
            ),
        }
    }
}

pub struct Places<'a> {
    host: &'a Host,
    locks: &'a Path,
    entries: Vec<Mutex<Option<OwnerBudgets>>>,
}

impl<'a> Places<'a> {
    pub fn new(host: &'a Host, locks: &'a Path, owners: usize) -> Self {
        Self {
            host,
            locks,
            entries: (0..owners).map(|_| Mutex::new(None)).collect(),
        }
    }

    fn entry(&self, owner: usize) -> Result<MutexGuard<'_, Option<OwnerBudgets>>, Unplaced> {
        let entry = self.entries.get(owner).ok_or(Unplaced::Owner(owner))?;
        Ok(entry.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn seat(
        &self,
        owner: usize,
        name: &Path,
        bytes: u64,
        seating: &Seating<'_>,
        held: Option<&HeldStart>,
    ) -> Result<(Seat, Option<String>), Unplaced> {
        let mut entry = self.entry(owner)?;
        if let Some(entered) = entry.as_ref() {
            let said = entered.rebind(seating.bind).map_err(Unplaced::Host)?;
            return Ok((entered.seat().clone(), said));
        }
        let of = [self.entries.len(), owner].map(|count| u8::try_from(count).unwrap_or(u8::MAX));
        let entered =
            OwnerBudgets::enter_of(self.host, self.locks, name, bytes, seating, of.into());
        let entered = entered.map_err(Unplaced::Host)?;
        // The entry is the calling thread's, so its range's directory is named beside it here. A refused name drops
        // the entry, and the owner's next start enters again.
        held.map_or(Ok(()), HeldStart::beside_entry)
            .map_err(Unplaced::Held)?;
        let seat = entered.seat().clone();
        *entry = Some(entered);
        Ok((seat, None))
    }

    /// Ends the entry of an owner whose first start failed behind [`Places::seat`].
    pub fn leave(&self, owner: usize) -> Result<(), Unplaced> {
        *self.entry(owner)? = None;
        Ok(())
    }

    pub fn grow(&self, owner: usize, kept: u64) -> Result<(), Unplaced> {
        let mut entry = self.entry(owner)?;
        let entered = entry.as_mut().ok_or(Unplaced::Owner(owner))?;
        entered
            .grow(self.host, self.locks, kept)
            .map_err(Unplaced::Host)
    }
}

#[path = "several_ranged.rs"]
mod ranged;

pub use ranged::{
    Frame, Frames, Guarded, Lending, Linux, PASSED_US, Parts, Ranged, STOP_BOUND_US, Serves,
    guarded, passed, stopped,
};

#[cfg(test)]
#[path = "several_tests.rs"]
pub(crate) mod tests;
