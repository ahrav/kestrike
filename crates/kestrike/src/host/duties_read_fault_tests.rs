use std::cell::{Cell, RefCell};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::num::{NonZeroU32, NonZeroU64};
use std::rc::Rc;
use std::sync::LazyLock;
use std::sync::atomic::Ordering;

use super::capture_tests::{CaptureDuties, owe_each_slot, policy_every, published, shard_record};
use super::step_tests::power_cut_tests::{copied_media, copied_store};
use super::step_tests::{Choices, Held, KEYS, STEP_US, fill, tick_fills, warm_objects, wide};
use super::tests::{Filling, TEST_VIEW_US as VIEW_US, periods, records_for};
use super::{Duties, Linked, Open};
use crate::failover::records::{FIRST_SLOT_UNIT, ShardRecord};
use crate::failover::report::alarm_tests::entry_rows;
use crate::failover::report::{RecoveryStatus, VolumeEntry};
use crate::host::incarnation::settle;
use crate::host::lane::Lane;
use crate::host::link::Link;
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::{
    ROUND_START, Shorted, Stage, TestOwner, staged_unsettled_as, take_over,
};
use crate::host::serve::tests::{inline, warm_volume_certified};
use crate::host::{Custody, Exit, HostGate};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::device::sim::{Captured, Fault, Media, SimControl};
use crate::storage::device::{DeviceStatus, Operation};
use crate::storage::gate_fixture::Control;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, object_key, on_case_threads, region};
use crate::storage::{EngineBudget, IO_UNIT, MetadataOutcome, RecoveryReport, Storage, WorkBudget};

type Served = BTreeMap<u8, Option<Vec<u8>>>;

const UNIT: u64 = IO_UNIT as u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Root,
    Unit,
    Journal,
    Payload,
}

fn class_of(unit: u64) -> Class {
    let units = layout().units;
    if unit < FIRST_SLOT_UNIT {
        Class::Root
    } else if unit < units - region() {
        Class::Unit
    } else if unit < units {
        Class::Journal
    } else {
        Class::Payload
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bad {
    Failed,
    Unreadable,
    Short,
    Lying,
    Other(u64),
}

impl Bad {
    fn fault(self) -> Fault {
        match self {
            Self::Failed => Fault::Status(DeviceStatus::Kernel(-5)),
            Self::Unreadable => Fault::Status(DeviceStatus::Nvme((2 << 9) | (0x81 << 1))),
            Self::Short => Fault::Short { units: 0 },
            Self::Lying => Fault::CorruptSuccess,
            Self::Other(unit) => Fault::MisdirectedRead {
                source: unit * UNIT,
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ReadFault {
    unit: u64,
    bad: Bad,
    second: Option<Bad>,
    times: u64,
    skip: u64,
}

/// [`Tap::observe`] attempts to inject `bad` into submitted commands of at least `least` units, selected by `reads` and
/// `writes`, whose ranges overlap the `span` units starting at `unit`. Each device-accepted injection counts toward
/// `times`.
#[derive(Debug, Clone, Copy)]
struct Defect {
    unit: u64,
    span: u64,
    reads: bool,
    writes: bool,
    times: u64,
    bad: Bad,
    least: u64,
}

#[derive(Default)]
struct Tap {
    reads: Vec<u64>,
    spans: Vec<(u64, u64)>,
    wrote: Vec<(u64, u64)>,
    fault: Option<ReadFault>,
    applied: u64,
    covered: u64,
    overflow: bool,
    defect: Option<Defect>,
    failed: [u64; 2],
    missed: u64,
    hit: Option<(u64, u64)>,
}

impl Tap {
    fn observe(&mut self, control: &SimControl) {
        let capture = control.capture();
        self.overflow |= capture.overflow;
        for event in &capture.events {
            let Captured::Submitted {
                token,
                operation,
                device,
                ..
            } = *event
            else {
                continue;
            };
            let unit = device.start() / UNIT;
            let units = (device.end() - device.start()).div_ceil(UNIT);
            let write = operation == Operation::Write;
            let hit = (self.defect)
                .filter(|defect| {
                    unit < defect.unit.saturating_add(defect.span) && defect.unit < unit + units
                })
                .filter(|defect| if write { defect.writes } else { defect.reads })
                .filter(|defect| units >= defect.least)
                .filter(|defect| self.failed[0] + self.failed[1] < defect.times);
            if let Some(defect) = hit {
                match control.try_fault(token, defect.bad.fault()) {
                    Ok(()) => self.failed[usize::from(write)] += 1,
                    Err(_) => self.missed += 1,
                }
            }
            if write {
                self.wrote.push((unit, units));
                continue;
            }
            self.reads.extend(unit..unit + units);
            self.spans.push((unit, units));
            let covering = (self.fault).filter(|fault| (unit..unit + units).contains(&fault.unit));
            let due = covering
                .filter(|fault| self.covered >= fault.skip)
                .filter(|fault| self.applied < fault.times);
            self.covered += u64::from(covering.is_some());
            let bad = |fault: ReadFault| match self.applied {
                0 => fault.bad,
                _ => fault.second.unwrap_or(fault.bad),
            };
            if let Some(fault) = due
                && control.try_fault(token, bad(fault).fault()).is_ok()
            {
                self.applied += 1;
                self.hit.get_or_insert((unit, units));
            }
        }
        control.clear_capture();
    }
}

struct Untap;

impl Drop for Untap {
    fn drop(&mut self) {
        ROUND_START.with(|observer| *observer.borrow_mut() = None);
    }
}

fn tapped<R>(tap: &Rc<RefCell<Tap>>, run: impl FnOnce() -> R) -> R {
    let seen = Rc::clone(tap);
    ROUND_START.with(|observer| {
        *observer.borrow_mut() = Some(Box::new(move |_, control| {
            seen.borrow_mut().observe(control);
        }));
    });
    let _untap = Untap;
    run()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rest {
    Bit(usize),
    Xor,
    Zero,
    Swap(u64),
}

fn damage(media: &Media, unit: u64, rest: Rest) {
    let mut bytes = media.borrow_mut();
    let at = usize::try_from(unit * UNIT).unwrap();
    match rest {
        Rest::Bit(offset) => bytes[at + offset] ^= 0x10,
        Rest::Xor => bytes[at..at + IO_UNIT]
            .iter_mut()
            .for_each(|byte| *byte ^= 0x5a),
        Rest::Zero => bytes[at..at + IO_UNIT].fill(0),
        Rest::Swap(other) => {
            let from = usize::try_from(other * UNIT).unwrap();
            bytes.copy_within(from..from + IO_UNIT, at);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum One {
    Fill,
    Replace,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gets {
    Plain,
    Settled,
    /// `Asked` follows `Settled` scheduling. On even turns during replacement, `Asked` cycles through matching keys
    /// in `keys` order if any match; otherwise, `Asked` uses `keys[turn / 2]`.
    Asked(u64),
    Cut(Option<u8>),
    Refill(u8, Option<u8>),
    Owed(u64),
}

#[derive(Debug, Clone, Copy)]
struct Plan {
    period_us: u64,
    mutating_turns: u64,
    keys: u8,
    fill_to: u8,
    one: Option<One>,
    periodic: bool,
    step: u64,
    gets: Gets,
    once: bool,
}

impl Plan {
    const fn of(period_us: u64, mutating_turns: u64) -> Self {
        Self {
            period_us,
            mutating_turns,
            keys: *KEYS.end(),
            fill_to: 0,
            one: None,
            periodic: true,
            step: 8,
            gets: Gets::Plain,
            once: false,
        }
    }
}

struct Ran {
    exit: Exit,
    served: Served,
    odd: Vec<String>,
    fills: u64,
    removals: u64,
    refusals: BTreeMap<String, u64>,
    ever: BTreeSet<(u8, Vec<u8>)>,
    publications: u64,
    entries: Vec<VolumeEntry>,
    warm: Option<RecoveryReport>,
    log: Option<(u64, u64)>,
    turns: bool,
    last: Option<u8>,
    early: Vec<(u8, Got)>,
    cut: Option<(bool, Option<bool>)>,
    refill: Option<(Result<(), String>, bool)>,
    placed: Vec<(u8, u64)>,
}

struct ShortEnd {
    exit: Exit,
    outcome: Option<MetadataOutcome>,
    warm: Option<RecoveryReport>,
    reason: Option<String>,
    verdict: String,
    fell: String,
    entries: Vec<VolumeEntry>,
}

enum Opened {
    Live(Box<Ran>),
    Short(Box<ShortEnd>),
}

struct Inc {
    opened: Opened,
    before: ShardRecord,
    after: ShardRecord,
    reads: Vec<u64>,
    spans: Vec<(u64, u64)>,
    wrote: Vec<(u64, u64)>,
    applied: u64,
    failed: [u64; 2],
    hit: Option<(u64, u64)>,
}

fn body(n: u8, fill: u64) -> Vec<u8> {
    let mut body = [0xa5; 40];
    body[1..9].copy_from_slice(&fill.to_le_bytes());
    [&object_key(n)[..4], &body[..]].concat()
}

fn duties_of<'w>(
    stage: &Stage<'w>,
    plan: Plan,
    identity: Identity,
    link: &'w Link,
) -> CaptureDuties<'w> {
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    let bounds = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 1,
            ..wide().limits
        },
        step: plan.step,
        ..wide()
    };
    let mut duties = Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records_for(identity.host),
        None,
        bounds,
        periods().with_step(NonZeroU64::new(STEP_US).unwrap()),
    )
    .capturing(policy_every(plan.period_us), EngineBudget::unlimited())
    .unwrap();
    (duties.period_only, duties.margin_only) = (plan.periodic, true);
    duties.linked(Linked {
        link,
        run: crate::host::link::tests::run(42),
        status_us: VIEW_US,
        recovery: Some(RecoveryStatus::NO_ATTEMPT),
        ended: None,
    })
}

struct Mutations<'w> {
    filling: Filling<'w>,
    target: Option<(u8, Vec<u8>)>,
    fills: u64,
    removals: u64,
    refusals: BTreeMap<String, u64>,
    ever: BTreeSet<(u8, Vec<u8>)>,
    last: Option<u8>,
    placed: Vec<(u8, u64)>,
}

impl<'w> Mutations<'w> {
    fn new(held: &Held) -> Self {
        Self {
            filling: None,
            target: None,
            fills: 0,
            removals: 0,
            refusals: BTreeMap::new(),
            ever: held.iter().map(|(n, bytes)| (*n, bytes.clone())).collect(),
            last: None,
            placed: Vec::new(),
        }
    }

    fn refused(&mut self, label: String) {
        *self.refusals.entry(label).or_default() += 1;
        self.target = None;
    }

    fn fill_of(
        &mut self,
        owner: &mut TestOwner<'w>,
        storage: &'w Storage<TestPlatform>,
        (n, payload): (u8, &[u8]),
    ) -> Option<Result<(), String>> {
        match fill(owner, storage, &mut self.filling, (n, payload)) {
            // A fill refused for room while a retired slot awaits its return waits for the next round.
            None if self.filling.is_none() && storage.awaits_certified() => None,
            None if self.filling.is_none() => Some(Err("fill begin or reservation".to_owned())),
            None => {
                let failed = (self.filling.as_ref())
                    .is_some_and(|(pending, _)| owner.fill_progress(pending).failed);
                let (pending, _) = self.filling.take_if(|_| failed)?;
                pending.abort();
                Some(Err("fill write failed".to_owned()))
            }
            Some(Ok(())) => Some(Ok(())),
            Some(Err(refusal)) => Some(Err(format!("fill {refusal:?}"))),
        }
    }

    fn step(
        &mut self,
        owner: &mut TestOwner<'w>,
        storage: &'w Storage<TestPlatform>,
        (held, choices): (&mut Held, &mut Choices),
        serial: u64,
        plan: Plan,
    ) {
        let keys: Vec<u8> = (1..=plan.keys).collect();
        let (n, payload) = self.target.get_or_insert_with(|| {
            let drawn = choices.next(keys.len() as u64) as usize;
            let fills = held.len() < usize::from(plan.fill_to);
            let fits = |n: &u8| match plan.one {
                Some(One::Fill) => !held.contains_key(n),
                Some(One::Replace | One::Remove) => held.contains_key(n),
                None => !(fills && held.contains_key(n)),
            };
            let n = (0..keys.len())
                .map(|step| keys[(drawn + step) % keys.len()])
                .find(fits)
                .unwrap_or(keys[drawn]);
            (n, body(n, serial))
        });
        let (n, payload) = (*n, payload.clone());
        let before = self.fills + self.removals;
        match held.entry(n) {
            Entry::Occupied(mut object) if plan.one == Some(One::Replace) => {
                match self.fill_of(owner, storage, (n, &payload)) {
                    None => {}
                    Some(Ok(())) => {
                        self.ever.insert((n, payload.clone()));
                        object.insert(payload);
                        self.fills += 1;
                        self.target = None;
                    }
                    Some(Err(refusal)) => self.refused(refusal),
                }
            }
            Entry::Occupied(object) => {
                let mut budget = WorkBudget::new(1 << 20);
                match owner.invalidate(&object_key(n), 4, &mut budget) {
                    Ok(removal) if removal.removed.is_some() => {
                        object.remove();
                        self.removals += 1;
                        self.target = None;
                    }
                    Ok(_) => self.refused("invalidate removed nothing".to_owned()),
                    Err(refusal) => self.refused(format!("invalidate {refusal:?}")),
                }
            }
            Entry::Vacant(object) => match self.fill_of(owner, storage, (n, &payload)) {
                None => {}
                Some(Ok(())) => {
                    self.ever.insert((n, payload.clone()));
                    object.insert(payload);
                    self.fills += 1;
                    self.target = None;
                }
                Some(Err(refusal)) => self.refused(refusal),
            },
        }
        if self.fills + self.removals > before {
            self.last = Some(n);
            let block = storage.with_suffix(|log| log.last_block());
            self.placed.push((n, block.unwrap_or(u64::MAX)));
        }
    }
}

type Asked = Option<(u8, RequestId, Vec<u8>)>;

type Got = Result<Option<Vec<u8>>, String>;

fn got(outcome: Fetched, bytes: &mut Vec<u8>) -> Got {
    match outcome {
        Fetched::Complete => Ok(Some(std::mem::take(bytes))),
        Fetched::Missing if bytes.is_empty() => Ok(None),
        other => Err(format!("{other:?}")),
    }
}

fn live<'w>(
    mut stage: Stage<'w>,
    link: &'w Link,
    identity: Identity,
    (held, choices): (&mut Held, &mut Choices),
    plan: Plan,
) -> Ran {
    if plan.once {
        stage.rounds.write_once(&layout());
    }
    let mut duties = duties_of(&stage, plan, identity, link);
    let storage = stage.storage;
    let store = stage.store.clone();
    let keys: Vec<u8> = (1..=plan.keys).collect();
    let (mut served, mut odd) = (Served::new(), Vec::new());
    let mut pending: Asked = None;
    let (checks_done, ended) = (Cell::new(false), Cell::new(false));
    let waits = Cell::new(matches!(
        plan.gets,
        Gets::Settled | Gets::Asked(_) | Gets::Owed(_)
    ));
    let (mut early, mut asked): (Vec<_>, Asked) = (Vec::new(), None);
    let cut = Cell::new(None);
    let (mut refill, mut refilling, mut owed) = (None, None, 0_u64);
    let probing: Cell<bool> = Cell::new(false);
    let mut mutations = Mutations::new(held);
    let (mut entries, mut warm, mut log_end) = (Vec::new(), None, None);
    let mut turns = false;
    let (mut turn, mut serial, mut closing) = (0_u64, 0_u64, None);
    let (ending, _) = stage.serve_until(
        |rounds, _, stop| {
            let active = rounds.client.borrow().state() == SessionState::Active;
            if let (true, Gets::Refill(filled, Some(other))) = (probing.get(), plan.gets) {
                if active && asked.is_none() {
                    let n = [other, filled][early.len()];
                    asked = Some((n, rounds.get(n), Vec::new()));
                }
                if let Some((n, id, bytes)) = asked.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    early.push((*n, got(outcome, bytes)));
                    asked = None;
                    probing.set(early.len() < 2);
                }
            } else if waits.get() || asked.is_some() {
                if waits.get() && active && asked.is_none() {
                    let turn = early.len() % keys.len();
                    let named: Vec<u8> = match plan.gets {
                        Gets::Asked(mask) => (keys.iter().copied())
                            .filter(|n| mask >> n & 1 == 1)
                            .collect(),
                        _ => Vec::new(),
                    };
                    let n = match turn % 2 {
                        0 if !named.is_empty() => named[turn / 2 % named.len()],
                        0 => keys[turn / 2],
                        _ => keys[keys.len() - 1 - turn / 2],
                    };
                    asked = Some((n, rounds.get(n), Vec::new()));
                }
                if let Some((n, id, bytes)) = asked.as_mut()
                    && let Some(outcome) = rounds.fetched_late(*id, bytes)
                {
                    if waits.get() {
                        early.push((*n, got(outcome, bytes)));
                    }
                    asked = None;
                }
            } else if !checks_done.get() && !matches!(plan.gets, Gets::Cut(_) | Gets::Refill(..)) {
                if active && pending.is_none() && served.len() + odd.len() < keys.len() {
                    let n = keys[served.len() + odd.len()];
                    pending = Some((n, rounds.get(n), Vec::new()));
                }
                if let Some((n, id, bytes)) = pending.as_mut()
                    && let Some(outcome) = rounds.fetched_late(*id, bytes)
                {
                    match got(outcome, bytes) {
                        Ok(bytes) => _ = served.insert(*n, bytes),
                        Err(other) => odd.push(format!("object {n}: the GET ended {other}")),
                    }
                    pending = None;
                    checks_done.set(served.len() + odd.len() == keys.len());
                }
            }
            if ended.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            if plan.period_us != super::step_tests::NEVER {
                owe_each_slot(&mut duties);
            }
            tick_fills(storage, now);
            if let Some(status) = link.status.take() {
                entries.extend(status.entry);
            }
            warm.get_or_insert_with(|| owner.recovery_report());
            let log = storage.with_suffix(|log| (log.head(), log.durable(), log.idle()));
            log_end = log.as_ref().ok().map(|log| (log.0, log.1));
            turns = storage
                .with_suffix(|log| log.turning().is_some())
                .unwrap_or(turns);
            if matches!(plan.gets, Gets::Settled | Gets::Asked(_) | Gets::Owed(_)) {
                waits.set(owner.replacing());
            }
            if let Gets::Owed(turns) = plan.gets
                && owner.replacing()
            {
                owed += 1;
                ended.set(owed > turns);
            }
            let live = owner.readiness() == crate::storage::Readiness::Live;
            if let Gets::Refill(n, probed) = plan.gets
                && !ended.get()
                && live
                && duties.open == Open::Opened
            {
                let key = object_key(n);
                match refill {
                    None => {
                        let reserved = match refilling {
                            Some(_) => Ok(()),
                            None => crate::storage::owner_fixture::reserve(storage, &key, 4, 40)
                                .map(|fill| refilling = Some((fill, 0))),
                        };
                        let filled = match reserved {
                            Ok(()) => fill(owner, storage, &mut refilling, (n, &body(n, u64::MAX)))
                                .map(|published| {
                                    published.map_err(|refusal| format!("{refusal:?}"))
                                }),
                            Err(refusal) => Some(Err(format!("{refusal:?}"))),
                        };
                        ended.set(filled.as_ref().is_some_and(Result::is_err));
                        probing.set(matches!(filled, Some(Ok(()))) && probed.is_some());
                        refill = filled.map(|filled| (filled, false));
                    }
                    Some((Ok(()), false)) if probing.get() => {}
                    Some((Ok(()), false)) => {
                        let mut budget = WorkBudget::new(1 << 20);
                        let removal = owner.invalidate(&key, 4, &mut budget);
                        let removed = removal.is_ok_and(|removal| removal.removed.is_some());
                        ended.set(!removed);
                        refill = Some((Ok(()), removed));
                    }
                    Some(_) => {
                        ended.set(matches!(log, Ok((head, durable, true)) if head == durable))
                    }
                }
            }
            if let Gets::Cut(invalidated) = plan.gets
                && cut.get().is_none()
                && owner.readiness() == crate::storage::Readiness::Live
            {
                let acknowledged = invalidated.map(|n| {
                    let interval = crate::storage::page_coverage::Interval::new(
                        crate::storage::CacheVersion(0),
                        crate::storage::CacheVersion(5),
                    )
                    .expect("an ordered interval");
                    let mut budget = WorkBudget::new(1 << 20);
                    let held = owner.invalidate_interval(&object_key(n), interval, 4, &mut budget);
                    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
                    let mut acknowledged = Vec::new();
                    let written = owner.cover_pending(&mut client, &mut acknowledged, now);
                    held.is_ok() && written.is_ok() && acknowledged.len() == 1
                });
                cut.set(Some((owner.replacing(), acknowledged)));
                ended.set(true);
            }
            if !checks_done.get() || ended.get() || exit.is_some() {
                return exit;
            }
            turn += 1;
            let count = mutations.fills + mutations.removals;
            let pending = plan.one.is_some() && closing.is_none() && mutations.target.is_some();
            let mixed = turn <= plan.mutating_turns || pending;
            if !mixed {
                closing.get_or_insert(count);
            }
            let owed = plan.one.filter(|_| closing == Some(count));
            let over = turn > plan.mutating_turns + 400;
            if (mixed || owed.is_some()) && !over {
                serial += 1;
                let ledger = (&mut *held, &mut *choices);
                let plan = Plan {
                    one: owed.filter(|_| !mixed),
                    ..plan
                };
                mutations.step(owner, storage, ledger, serial, plan);
            } else {
                let idle = log.map(|log| log.2).unwrap_or(false);
                ended.set(idle || over);
            }
            exit
        },
    );
    let sweeps = matches!(plan.gets, Gets::Plain | Gets::Settled | Gets::Asked(_));
    assert!(
        checks_done.get() || !sweeps,
        "the tenure ended {:?} ahead of its GET sweep, with {} of {} keys answered",
        ending.exit,
        served.len() + odd.len(),
        keys.len()
    );
    Ran {
        exit: ending.exit,
        served,
        odd,
        fills: mutations.fills,
        removals: mutations.removals,
        refusals: mutations.refusals,
        ever: mutations.ever,
        publications: published(&duties),
        entries,
        warm,
        log: log_end,
        turns,
        last: mutations.last,
        early,
        cut: cut.get(),
        refill,
        placed: mutations.placed,
    }
}

fn short(shorted: Shorted<'_>, link: &Link, store: &Shared) -> ShortEnd {
    use crate::host::fallback::Fallback;
    use crate::host::incarnation::Fell;
    let Shorted {
        unbrought,
        rounds,
        given,
        arena,
    } = shorted;
    let (outcome, warm, reason) = match &unbrought.custody {
        Custody::Driver { .. } => (None, None, None),
        Custody::Volume { volume, .. } => (Some(volume.metadata_outcome()), None, None),
        Custody::Owner(owner) => (
            Some(owner.volume_metadata_outcome()),
            Some(owner.recovery_report()),
            Some(owner.open_reason().to_string()),
        ),
    };
    let verdict = format!("{:?}", unbrought.verdict());
    let mut entries: Vec<VolumeEntry> = Vec::new();
    entries.extend(link.status.take().and_then(|status| status.entry));
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    let settled = settle(
        &HostGate::qualified(),
        unbrought,
        &mut client,
        given,
        &mut recovery,
        (&link.status, NonZeroU32::MIN),
        (|| rounds.round(), 1_000_000),
    );
    entries.extend(link.status.take().and_then(|status| status.entry));
    entries.extend(settled.unpublished.as_ref().and_then(|status| status.entry));
    assert!(
        matches!(settled.held, crate::host::incarnation::Held::Driver { .. }),
        "the settled start releases its custody down to the driver"
    );
    let pool = arena.report(crate::storage::PoolKind::Maintenance);
    assert_eq!(
        (pool.free, pool.held_high_water > 0),
        (pool.count, true),
        "the settled start gave back each maintenance buffer its reads held"
    );
    let fell = match &settled.fallback {
        Fell::Back(Fallback::Dropped(_)) => "Dropped".to_owned(),
        Fell::Back(other) => format!("{other:?}"),
        Fell::Unwound => "Unwound".to_owned(),
    };
    ShortEnd {
        exit: settled.exit.clone(),
        outcome,
        warm,
        reason,
        verdict,
        fell,
        entries,
    }
}

struct World {
    volume: (Shared, Media),
    registry: Control,
    held: Held,
    choices: Choices,
}

impl World {
    fn seeded(seed: u64) -> Self {
        Self {
            volume: warm_volume_certified(0),
            registry: own_holds(),
            held: warm_objects(),
            choices: Choices::of(seed),
        }
    }

    fn fork(&self) -> Self {
        Self {
            volume: (copied_store(&self.volume.0), copied_media(&self.volume.1)),
            registry: own_holds(),
            held: self.held.clone(),
            choices: Choices::of(77),
        }
    }

    fn incarnate(&mut self, identity: Identity, plan: Plan, fault: Option<ReadFault>) -> Inc {
        self.incarnate_over(identity, plan, (fault, None))
    }

    fn incarnate_over(
        &mut self,
        identity: Identity,
        plan: Plan,
        (fault, defect): (Option<ReadFault>, Option<Defect>),
    ) -> Inc {
        let tap = Rc::new(RefCell::new(Tap {
            fault,
            defect,
            ..Tap::default()
        }));
        let before = shard_record(&self.volume.0);
        let link: &'static Link = Box::leak(Box::default());
        let volume = (self.volume.0.clone(), self.volume.1.clone());
        let (registry, store) = (self.registry.clone(), self.volume.0.clone());
        let ledger = (&mut self.held, &mut self.choices);
        let _reserve = (plan.keys == *KEYS.end()).then(super::step_tests::plan_reserve_in_small);
        let opened = tapped(&tap, || {
            inline(|| {
                staged_unsettled_as(identity, (volume, registry), link, |staged| match staged {
                    Ok(stage) => Opened::Live(Box::new(live(stage, link, identity, ledger, plan))),
                    Err(shorted) => Opened::Short(Box::new(short(shorted, link, &store))),
                })
            })
        });
        let tap = tap.borrow();
        assert!(!tap.overflow, "the capture held every command");
        Inc {
            opened,
            before,
            after: shard_record(&self.volume.0),
            reads: tap.reads.clone(),
            spans: tap.spans.clone(),
            wrote: tap.wrote.clone(),
            applied: tap.applied,
            failed: tap.failed,
            hit: tap.hit,
        }
    }

    fn take_over(&self) {
        inline(|| take_over(&self.registry, &self.volume.1, &self.volume.0));
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    hits: u64,
    lost: Vec<u8>,
    back: Vec<u8>,
    stale: Vec<u8>,
    wrong: Vec<u8>,
    odd: usize,
}

fn tally(ran: &Ran, held: &Held, ever: &BTreeSet<(u8, Vec<u8>)>) -> Tally {
    let mut tally = Tally {
        odd: ran.odd.len(),
        ..Tally::default()
    };
    for (&n, got) in &ran.served {
        match (got, held.get(&n)) {
            (None, None) => {}
            (Some(got), Some(want)) if got == want => tally.hits += 1,
            (None, Some(_)) => tally.lost.push(n),
            (Some(got), want) => match (ever.contains(&(n, got.clone())), want) {
                (true, None) => tally.back.push(n),
                (true, Some(_)) => tally.stale.push(n),
                (false, _) => tally.wrong.push(n),
            },
        }
    }
    tally
}

/// `ENTRY_ROWS` holds the IDs of entry-scoped catalog rows whose windows count reports.
pub(super) static ENTRY_ROWS: LazyLock<Vec<String>> = LazyLock::new(|| entry_rows().0);

fn firing(entries: &[VolumeEntry]) -> Vec<(&'static str, usize)> {
    use crate::failover::report::alarm_tests::fired_on_entries;
    assert!(!entries.is_empty(), "the tenure sealed no report entry");
    (ENTRY_ROWS.iter())
        .filter_map(|id| {
            let fired = std::panic::catch_unwind(|| fired_on_entries(id, entries));
            match fired {
                Ok(0) => None,
                Ok(count) => Some((id.as_str(), count)),
                Err(_) => Some((id.as_str(), usize::MAX)),
            }
        })
        .collect()
}

type Ever = BTreeSet<(u8, Vec<u8>)>;

const VERIFY: Plan = Plan::of(super::step_tests::NEVER, 0);

const BUILD: Plan = Plan::of(3_000, 20);

impl Inc {
    fn ran(&self) -> &Ran {
        match &self.opened {
            Opened::Live(ran) => ran,
            Opened::Short(end) => panic!("the incarnation ended {:?}", end.exit),
        }
    }

    fn end(&self) -> &ShortEnd {
        match &self.opened {
            Opened::Short(end) => end,
            Opened::Live(_) => panic!("the incarnation served"),
        }
    }

    fn held_on(&self, outcome: &str, fallen: (&str, &str)) -> bool {
        self.short_on(outcome, fallen)
            .is_some_and(|end| matches!(end.exit, Exit::Held { .. }))
    }

    /// [`Inc::held_on`] for a start at the bound of held warm ends: the same outcome, verdict and fallback behind
    /// the start's one bump, with the exit the park at the tenure of that bump in the hold's place.
    fn parked_on(&self, outcome: &str, fallen: (&str, &str)) -> bool {
        let tenure = crate::failover::retire::Target::of(&self.after);
        let parked = Exit::Refused(crate::host::Refusal::WarmLoad(tenure));
        self.short_on(outcome, fallen)
            .is_some_and(|end| end.exit == parked)
    }

    /// The end of a start that ended short of `Live` with `outcome`, the verdict and the fallback named, behind
    /// its one bump.
    fn short_on(&self, outcome: &str, (verdict, fell): (&str, &str)) -> Option<&ShortEnd> {
        let Opened::Short(end) = &self.opened else {
            return None;
        };
        let short = (end.outcome).is_some_and(|read| format!("{read:?}") == outcome)
            && end.verdict == format!("Some({verdict})")
            && end.fell == fell
            && self.after.attempts == self.before.attempts + 1;
        short.then_some(end)
    }
}

struct Base {
    world: World,
    ever: Ever,
    reads: Vec<u64>,
    certified: Vec<u64>,
    later: Vec<u64>,
    last: u64,
    unwritten: u64,
    tail: Vec<u64>,
    slot: Vec<u64>,
    closed: Option<u8>,
    tail_keys: BTreeSet<u8>,
    slot_first: u64,
    log_first: u64,
}

impl Base {
    fn place(&self, unit: u64) -> (Option<u32>, Option<u64>) {
        let mut lsns = self.log_first..self.log_first + region();
        match class_of(unit) {
            Class::Unit => (u32::try_from(unit - self.slot_first).ok(), None),
            _ => (None, lsns.find(|lsn| journal_unit(*lsn) == unit)),
        }
    }

    /// The held line of `inc`, whose one faulted read of `unit` ended `bad`: a completed read that lied or
    /// returned another unit's bytes leaves the unit disputed with no read's end to name.
    fn located(&self, inc: &Inc, unit: u64, bad: Bad, what: &str) {
        let (disputed, ended) = match bad {
            Bad::Failed => (false, "Kernel(-5)"),
            Bad::Unreadable => (false, "Nvme(1282)"),
            Bad::Short => (false, "Short(0)"),
            Bad::Lying | Bad::Other(_) => (true, "-"),
        };
        let warm = refusal_of(inc).warm;
        let place = self.place(unit);
        assert_eq!(
            (warm.first_unread_unit, warm.first_unread_lsn),
            place,
            "{what}"
        );
        let again = reissued(inc);
        assert_eq!(warm.second_reads as usize, again, "{what}");
        let count = |at: Option<u64>| match at {
            Some(at) => (1, at.to_string()),
            None => (0, "-".to_owned()),
        };
        let ((units, unit), (blocks, lsn)) = (count(place.0.map(u64::from)), count(place.1));
        let (disputed_units, disputed_blocks) = match disputed {
            true => (units, blocks),
            false => (0, 0),
        };
        let (unit_read, lsn_read) = match place {
            (Some(_), _) => (ended, "-"),
            _ => ("-", ended),
        };
        let line = format!(
            "LoadRefusal::Unreadable unread_units={units} first_unread_unit={unit} unread_blocks={blocks} \
             first_unread_lsn={lsn} disputed_units={disputed_units} disputed_blocks={disputed_blocks} \
             second_reads={again} first_unit_read={unit_read} first_lsn_read={lsn_read}"
        );
        assert_eq!(inc.end().reason.as_deref(), Some(&line[..]), "{what}");
    }
}

fn reissued(inc: &Inc) -> usize {
    let loaded = |span: &&(u64, u64)| matches!(class_of(span.0), Class::Unit | Class::Journal);
    let spans: Vec<&(u64, u64)> = inc.spans.iter().filter(loaded).collect();
    let distinct: BTreeSet<&(u64, u64)> = spans.iter().copied().collect();
    spans.len() - distinct.len()
}

fn journal_unit(lsn: u64) -> u64 {
    layout().units - region() + lsn % region()
}

fn base(seed: u64) -> Base {
    built(seed, BUILD)
}

fn built(seed: u64, plan: Plan) -> Base {
    let mut world = World::seeded(seed);
    let built = world.incarnate(Identity::owner(), plan, None);
    let ran = built.ran();
    assert_eq!(ran.exit, Exit::Stopped);
    assert!(
        ran.fills >= 3 && ran.removals >= 3 && ran.publications >= 1 && ran.refusals.is_empty(),
        "the building tenure filled, removed and published: {} {} {} {:?}",
        ran.fills,
        ran.removals,
        ran.publications,
        ran.refusals
    );
    let (head, durable) = ran.log.expect("the building tenure's log");
    assert_eq!(
        head, durable,
        "the building tenure stopped with its log idle"
    );
    let suffix = *built.after.ancestry.as_slice().last().expect("a suffix");
    let uncertified = head - suffix.certified.min(head);
    assert!(
        suffix.start + 1 < suffix.certified
            && uncertified >= 2 - u64::from(plan.one.is_some())
            && head < suffix.end,
        "the left state holds certified blocks, later blocks and an unwritten one: {suffix:?}, head {head}"
    );
    let ever = ran.ever.clone();
    let closed = ran.last;
    let tail_keys: BTreeSet<u8> = (ran.placed.iter())
        .filter(|(_, block)| Some(*block) == head.checked_sub(1))
        .map(|(n, _)| *n)
        .collect();
    let mut control = world.fork();
    let again = control.incarnate(Identity::owner(), VERIFY, None);
    let whole = Tally {
        hits: world.held.len() as u64,
        ..Tally::default()
    };
    assert_eq!(
        tally(again.ran(), &world.held, &ever),
        whole,
        "the control serves the ledger"
    );
    assert!(world.held.len() >= 3, "the ledger holds objects");
    let slot: Vec<u64> = (again.reads.iter().copied())
        .filter(|unit| class_of(*unit) == Class::Unit)
        .take(2)
        .collect();
    Base {
        world,
        ever,
        reads: again.reads,
        certified: (suffix.start..suffix.certified).map(journal_unit).collect(),
        later: (suffix.certified..head - 1).map(journal_unit).collect(),
        last: journal_unit(head - 1),
        unwritten: journal_unit(head),
        tail: (head..suffix.end).map(journal_unit).collect(),
        slot,
        closed,
        tail_keys,
        slot_first: FIRST_SLOT_UNIT
            + u64::from(built.after.checkpoint.expect("a checkpoint").slot)
                * u64::from(layout().slot_units),
        log_first: suffix.start,
    }
}

/// `Twice` applies one `Bad` to both reads; `Each` specifies a `Bad` for each read.
#[derive(Debug, Clone, Copy)]
enum Form {
    Once(Bad),
    Second(Bad),
    Twice(Bad),
    Each(Bad, Bad),
    Always(Bad),
    Rest(Rest),
}

impl Form {
    fn fault(self, unit: u64, first: bool) -> Option<ReadFault> {
        let (bad, second, times, skip) = match self {
            Form::Once(bad) if first => (bad, None, 1, 0),
            Form::Second(bad) if first => (bad, None, 1, 1),
            Form::Twice(bad) if first => (bad, None, 2, 0),
            Form::Each(bad, second) if first => (bad, Some(second), 2, 0),
            Form::Always(bad) => (bad, None, u64::MAX, 0),
            Form::Once(_) | Form::Second(_) | Form::Twice(_) | Form::Each(..) | Form::Rest(_) => {
                return None;
            }
        };
        Some(ReadFault {
            unit,
            bad,
            second,
            times,
            skip,
        })
    }
}

fn recover(world: &mut World, (unit, form): (u64, Form), starts: [usize; 2]) -> Vec<Inc> {
    recover_beside(world, (unit, form), None, starts)
}

fn recover_beside(
    world: &mut World,
    (unit, form): (u64, Form),
    defect: Option<Defect>,
    starts: [usize; 2],
) -> Vec<Inc> {
    if let Form::Rest(rest) = form {
        damage(&world.volume.1, unit, rest);
    }
    let mut incs: Vec<Inc> = Vec::new();
    for (host, starts) in starts.into_iter().enumerate() {
        let identity = match host {
            0 => Identity::owner(),
            _ => Identity::standby(),
        };
        if host == 1 && starts > 0 {
            world.take_over();
        }
        for _ in 0..starts {
            let fault = form.fault(unit, incs.is_empty());
            let inc = world.incarnate_over(identity, VERIFY, (fault, defect));
            let live = matches!(inc.opened, Opened::Live(_));
            incs.push(inc);
            if live {
                return incs;
            }
        }
    }
    incs
}

fn other(unit: u64) -> u64 {
    match class_of(unit) {
        Class::Root => 1 - unit,
        Class::Unit | Class::Journal | Class::Payload => unit - 1,
    }
}

fn whole(held: &Held) -> Tally {
    Tally {
        hits: held.len() as u64,
        ..Tally::default()
    }
}

fn cold(held: &Held) -> Tally {
    Tally {
        lost: held.keys().copied().collect(),
        ..Tally::default()
    }
}

const NONE: [(&str, usize); 0] = [];

fn held_rows(end: &ShortEnd) -> Vec<(&'static str, usize)> {
    let warm = end.warm.as_ref().map(|report| report.warm);
    let (damaged, units, blocks) = warm.map_or((false, 0, 0), |warm| {
        let damaged = warm.first_damage.is_some();
        (damaged, warm.disputed_units, warm.disputed_blocks)
    });
    let rows = [
        ("load-refused", true),
        ("retention-damage", damaged),
        ("unit-disputed", units != 0),
        ("block-disputed", blocks != 0),
    ];
    let fired = rows.iter().filter(|(_, fired)| *fired);
    fired.map(|(id, _)| (*id, 1)).collect()
}

const SEEDS: [u64; 3] = [1, 2, 3];

fn issues(inc: &Inc, unit: u64) -> usize {
    inc.reads.iter().filter(|read| **read == unit).count()
}

fn saved_state(media: &Media) -> Vec<u8> {
    let saved = usize::try_from(FIRST_SLOT_UNIT * UNIT).unwrap()
        ..usize::try_from(layout().units * UNIT).unwrap();
    media.borrow()[saved].to_vec()
}

fn held_and_nothing_written(inc: &Inc, what: &str) {
    assert!(
        inc.held_on("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)")),
        "{what}: {:?} {}",
        inc.end().outcome,
        inc.end().fell
    );
    assert!(inc.before.checkpoint.is_some(), "{what}");
    assert_eq!(
        inc.after,
        ShardRecord {
            attempts: inc.before.attempts + 1,
            binding: inc.after.binding,
            pages: inc.after.pages,
            ..inc.before
        },
        "{what}: the start writes its own attempt and coverage alone"
    );
    assert_eq!(inc.wrote, Vec::<(u64, u64)>::new(), "{what}");
    let fired = firing(&inc.end().entries);
    assert_eq!(fired, held_rows(inc.end()), "{what}");
}

fn serves_warm(inc: &Inc, base: &Base, what: &str) {
    let ran = inc.ran();
    let served = tally(ran, &base.world.held, &base.ever);
    assert_eq!(served, whole(&base.world.held), "{what}");
    assert_eq!(firing(&ran.entries), NONE, "{what}");
    let warm = ran.warm.as_ref().expect("the tenure's report").warm;
    assert_eq!((warm.unread_units, warm.suffix_unread), (0, 0), "{what}");
    assert_eq!(
        (warm.first_unread_unit, warm.first_unread_lsn),
        (None, None),
        "{what}"
    );
    assert_eq!(warm.second_reads as usize, reissued(inc), "{what}");
    assert_eq!(warm.installed as usize, base.world.held.len(), "{what}");
}

fn refusal_of(inc: &Inc) -> &RecoveryReport {
    inc.end().warm.as_ref().expect("the held load's report")
}

const BY_NEED: Plan = Plan {
    periodic: false,
    step: 16,
    ..Plan::of(3_000, 30)
};

const NEED_SEEDS: [u64; 3] = [1, 5, 6];

fn failed_once_holds(base: &Base, seed: u64) {
    let loaded: Vec<u64> = (base.slot.iter().copied())
        .chain(base.certified.iter().copied())
        .chain(base.later.iter().copied())
        .chain([base.last, base.unwritten])
        .collect();
    assert!(
        loaded.iter().all(|unit| base.reads.contains(unit)),
        "{loaded:?}"
    );
    for (unit, bad) in
        (loaded.iter()).flat_map(|unit| [Bad::Failed, Bad::Short].map(|bad| (*unit, bad)))
    {
        let what = format!("seed {seed} unit {unit} {bad:?}");
        let mut world = base.world.fork();
        let incs = recover(&mut world, (unit, Form::Once(bad)), [2, 0]);
        assert_eq!(incs.len(), 2, "{what}");
        held_and_nothing_written(&incs[0], &what);
        assert_eq!(
            (incs[0].applied, issues(&incs[0], unit)),
            (1, 1),
            "{what}: the failed read is not issued again"
        );
        let slot = class_of(unit) == Class::Unit;
        let warm = refusal_of(&incs[0]).warm;
        assert_eq!(
            (warm.unread_units, warm.suffix_missed),
            if slot { (1, 0) } else { (0, 1) },
            "{what}"
        );
        assert_eq!(
            (warm.disputed_units, warm.disputed_blocks),
            (0, 0),
            "{what}"
        );
        base.located(&incs[0], unit, bad, &what);
        serves_warm(&incs[1], base, &what);
    }
}

#[test]
fn a_read_that_fails_once_behind_a_tenure_of_steps_by_need_holds_the_start_and_the_next_start_opens_warm()
 {
    on_case_threads(NEED_SEEDS.len(), |at| {
        let seed = NEED_SEEDS[at];
        failed_once_holds(&built(seed, BY_NEED), seed);
    });
}

#[test]
fn a_read_that_fails_once_in_a_warm_load_holds_the_start_and_the_next_start_opens_warm() {
    on_case_threads(SEEDS.len(), |at| {
        let seed = SEEDS[at];
        let base = base(seed);
        failed_once_holds(&base, seed);
        for (unit, what) in [
            (base.slot[1], "a slot unit"),
            (base.certified[0], "a block"),
        ] {
            let mut world = base.world.fork();
            let incs = recover(&mut world, (unit, Form::Once(Bad::Failed)), [1, 1]);
            held_and_nothing_written(&incs[0], what);
            serves_warm(
                &incs[1],
                &base,
                &format!("seed {seed}, {what}: the standby"),
            );
        }
        for unit in [0, 1] {
            let mut world = base.world.fork();
            let incs = recover(&mut world, (unit, Form::Always(Bad::Failed)), [1, 0]);
            assert!(
                incs[0].applied >= 1,
                "root slot {unit}: the start reads the slot and its read fails"
            );
            let served = tally(incs[0].ran(), &base.world.held, &base.ever);
            assert_eq!(served, whole(&base.world.held), "root slot {unit}");
        }
    });
}

#[test]
fn a_failed_read_of_several_blocks_or_units_leaves_each_of_them_unread_and_the_next_start_opens_warm()
 {
    let base = base(1);
    for units in [2, 4] {
        let mut longest = 0;
        for unit in [base.slot[0], base.slot[1], base.certified[0], base.last] {
            let what = format!("reads of {units} units, unit {unit}");
            let mut world = base.world.fork();
            let form = Form::Once(Bad::Failed);
            let incs = span::with_reads(units, || recover(&mut world, (unit, form), [2, 0]));
            held_and_nothing_written(&incs[0], &what);
            let (start, span) = incs[0].hit.expect("the failed read");
            longest = longest.max(span);
            assert!(
                (start..start + span).all(|unit| issues(&incs[0], unit) == 1),
                "{what}"
            );
            let warm = refusal_of(&incs[0]).warm;
            let unread = u64::from(warm.unread_units) + warm.suffix_missed;
            assert_eq!(unread, span, "{what}");
            serves_warm(&incs[1], &base, &what);
        }
        assert!(
            longest > 1,
            "reads of {units} units: a failed read spans several units"
        );
    }
}

#[test]
fn a_failed_read_whose_reissue_would_return_a_wrong_image_that_fits_is_not_issued_again() {
    let (base, other) = (base(1), base(2));
    let slot = |base: &Base| {
        let named = shard_record(&base.world.volume.0).checkpoint;
        named.expect("a checkpoint")
    };
    assert_eq!(
        (slot(&base).slot, slot(&base).units),
        (slot(&other).slot, slot(&other).units),
        "both slots stand at one place"
    );
    for unit in [base.slot[1], base.certified[0]] {
        let what = format!("unit {unit}");
        let mut world = base.world.fork();
        let image = other.world.volume.1.borrow();
        let from = usize::try_from(unit * UNIT).unwrap();
        let wrong = span::keep_beside(&world.volume.1, &image[from..from + IO_UNIT]);
        let form = Form::Each(Bad::Failed, Bad::Other(wrong));
        let incs = recover(&mut world, (unit, form), [2, 0]);
        held_and_nothing_written(&incs[0], &what);
        assert_eq!((incs[0].applied, issues(&incs[0], unit)), (1, 1), "{what}");
        serves_warm(&incs[1], &base, &what);
    }
}

#[test]
fn a_second_read_that_fails_leaves_its_block_or_unit_unread_and_the_next_start_opens_warm() {
    on_case_threads(SEEDS.len(), |at| {
        let seed = SEEDS[at];
        let base = base(seed);
        for (unit, form) in [
            (base.unwritten, Form::Second(Bad::Failed)),
            (base.unwritten, Form::Second(Bad::Short)),
            (base.certified[0], Form::Each(Bad::Lying, Bad::Failed)),
            (base.slot[1], Form::Each(Bad::Lying, Bad::Failed)),
        ] {
            let what = format!("seed {seed} unit {unit} {form:?}");
            let mut world = base.world.fork();
            let incs = recover(&mut world, (unit, form), [2, 0]);
            held_and_nothing_written(&incs[0], &what);
            assert_eq!(issues(&incs[0], unit), 2, "{what}");
            let warm = refusal_of(&incs[0]).warm;
            assert_eq!(
                u64::from(warm.unread_units) + warm.suffix_missed,
                1,
                "{what}"
            );
            assert_eq!(
                (warm.disputed_units, warm.disputed_blocks),
                (0, 0),
                "{what}: a failed command is no disagreement"
            );
            serves_warm(&incs[1], &base, &what);
        }
    });
}

/// A read that fails at every start ends each start's warm load unreadable, with the checkpoint named and the
/// unit read once. The owner's three starts stand one, two and three attempts past the tenure whose suffix the
/// record names, and each ends held. The standby's takeover write is the fourth attempt and its two starts the
/// fifth and the sixth, so each stands at the bound of held warm ends and parks at its own tenure.
#[test]
fn a_read_that_fails_at_every_start_holds_the_owner_s_starts_and_parks_the_standby_s_at_the_bound()
{
    let base = base(1);
    for unit in [base.certified[0], base.unwritten, base.slot[1]] {
        let mut world = base.world.fork();
        let before = shard_record(&world.volume.0);
        let incs = recover(&mut world, (unit, Form::Always(Bad::Failed)), [3, 2]);
        assert_eq!(incs.len(), 5, "unit {unit}");
        for (start, inc) in incs.iter().enumerate() {
            let unreadable = ("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)"));
            let ended = match start < 3 {
                true => inc.held_on(unreadable.0, unreadable.1),
                false => inc.parked_on(unreadable.0, unreadable.1),
            };
            assert!(
                ended,
                "unit {unit} start {start}: {:?} {}",
                inc.end().outcome,
                inc.end().fell
            );
            assert_eq!(
                (inc.applied, issues(inc, unit)),
                (1, 1),
                "unit {unit}: each start reads the unit once"
            );
            let fired = firing(&inc.end().entries);
            assert_eq!(fired, held_rows(inc.end()), "unit {unit}");
        }
        let after = shard_record(&world.volume.0);
        assert_eq!(after.attempts, before.attempts + 6, "unit {unit}");
        assert_eq!(after.checkpoint, before.checkpoint, "unit {unit}");
        assert_eq!(after.owner, Identity::standby().host, "unit {unit}");
    }
}

#[test]
fn one_lying_read_of_a_block_or_of_a_unit_holds_the_start_and_the_next_start_opens_warm() {
    on_case_threads(SEEDS.len(), |at| {
        let seed = SEEDS[at];
        let base = base(seed);
        let units: Vec<u64> = (base.slot.iter().copied())
            .chain(base.certified.iter().copied())
            .chain(base.later.iter().copied())
            .chain([base.last])
            .collect();
        for (unit, bad) in
            (units.iter()).flat_map(|unit| [(*unit, Bad::Lying), (*unit, Bad::Other(other(*unit)))])
        {
            let what = format!("seed {seed} unit {unit} {bad:?}");
            let mut world = base.world.fork();
            let incs = recover(&mut world, (unit, Form::Once(bad)), [2, 0]);
            assert_eq!(incs.len(), 2, "{what}");
            held_and_nothing_written(&incs[0], &what);
            assert_eq!(
                (incs[0].applied, issues(&incs[0], unit)),
                (1, 2),
                "{what}: one read lies and the load reads the unit once more"
            );
            let warm = refusal_of(&incs[0]).warm;
            let disputed = match class_of(unit) {
                Class::Unit => (1, 0),
                _ => (0, 1),
            };
            assert_eq!(
                (warm.disputed_units, warm.disputed_blocks),
                disputed,
                "{what}"
            );
            let row = match class_of(unit) {
                Class::Unit => "unit-disputed",
                _ => "block-disputed",
            };
            let fired = firing(&incs[0].end().entries);
            let rows = fired.iter().filter(|(id, _)| id.ends_with("-disputed"));
            assert_eq!(rows.collect::<Vec<_>>(), [&(row, 1)], "{what}");
            assert_eq!((warm.unread_units, warm.suffix_missed), disputed, "{what}");
            base.located(&incs[0], unit, bad, &what);
            assert!(
                saved_state(&base.world.volume.1) == saved_state(&world.volume.1),
                "{what}: the saved state stands"
            );
            serves_warm(&incs[1], &base, &what);
        }
    });
}

#[test]
fn two_reads_that_lie_alike_drop_the_checkpoint_as_bytes_changed_at_rest_do() {
    let base = base(1);
    for unit in [base.certified[0], base.later[0], base.slot[1]] {
        let lies = [Bad::Lying, Bad::Other(other(unit))].map(Form::Twice);
        let rests = [Rest::Xor, Rest::Swap(other(unit))].map(Form::Rest);
        for form in lies.into_iter().chain(rests) {
            let mut world = base.world.fork();
            let incs = recover(&mut world, (unit, form), [2, 0]);
            assert_eq!(incs.len(), 2, "unit {unit} {form:?}");
            let lied = match form {
                Form::Twice(_) => 2,
                _ => 0,
            };
            assert_eq!(
                (incs[0].applied, issues(&incs[0], unit)),
                (lied, 2),
                "unit {unit} {form:?}: the load reads the unit twice ahead of the drop"
            );
            assert!(
                incs[0].held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
                "unit {unit} {form:?}: {:?} {}",
                incs[0].end().outcome,
                incs[0].end().fell
            );
            assert!(incs[0].before.checkpoint.is_some(), "unit {unit} {form:?}");
            assert_eq!(incs[0].after.checkpoint, None, "unit {unit} {form:?}");
            let warm = refusal_of(&incs[0]).warm;
            assert_eq!(
                (warm.disputed_units, warm.disputed_blocks),
                (0, 0),
                "unit {unit} {form:?}"
            );
            let served = tally(incs[1].ran(), &base.world.held, &base.ever);
            assert_eq!(served, cold(&base.world.held), "unit {unit} {form:?}");
        }
    }
}

#[test]
fn a_second_read_that_fails_another_check_or_comes_back_short_holds_with_the_checkpoint_named() {
    let base = base(1);
    for unit in [base.slot[1], base.certified[0], base.last] {
        for second in [Bad::Other(other(unit)), Bad::Short] {
            let mut world = base.world.fork();
            let form = Form::Each(Bad::Lying, second);
            let incs = recover(&mut world, (unit, form), [2, 0]);
            assert_eq!(incs.len(), 2, "unit {unit} {second:?}");
            assert_eq!(
                (incs[0].applied, issues(&incs[0], unit)),
                (2, 2),
                "unit {unit} {second:?}"
            );
            assert!(
                incs[0].held_on("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)")),
                "unit {unit} {second:?}: {:?} {}",
                incs[0].end().outcome,
                incs[0].end().fell
            );
            assert_eq!(
                incs[0].after.checkpoint, incs[0].before.checkpoint,
                "unit {unit} {second:?}"
            );
            let fired = firing(&incs[0].end().entries);
            assert_eq!(fired, held_rows(incs[0].end()), "unit {unit} {second:?}");
            let served = tally(incs[1].ran(), &base.world.held, &base.ever);
            assert_eq!(served, whole(&base.world.held), "unit {unit} {second:?}");
        }
    }
}

#[test]
fn a_last_block_that_two_reads_fail_alike_is_the_tail_and_its_records_leave_no_byte_off_the_ledger()
{
    let base = base(1);
    for bad in [Bad::Lying, Bad::Other(other(base.last))] {
        let mut world = base.world.fork();
        let incs = recover(&mut world, (base.last, Form::Twice(bad)), [1, 0]);
        let (inc, ran) = (&incs[0], incs[0].ran());
        assert_eq!((inc.applied, issues(inc, base.last)), (2, 2), "{bad:?}");
        let served = tally(ran, &base.world.held, &base.ever);
        assert!(
            served.wrong.is_empty() && served.stale.is_empty() && served.odd == 0,
            "{bad:?}: {served:?}"
        );
        let off: BTreeSet<u8> = (served.lost.iter().chain(&served.back).copied()).collect();
        assert!(
            !off.is_empty() && off.is_subset(&base.tail_keys),
            "{bad:?}: the tail costs records of the last written block alone, those of {:?}: {served:?}",
            base.tail_keys
        );
        let warm = ran.warm.as_ref().expect("the tenure's report").warm;
        assert_eq!((warm.suffix_tails, warm.suffix_damage), (1, 0), "{bad:?}");
    }
}

#[test]
fn a_unit_two_reads_fail_alike_beside_a_block_that_stays_unread_holds_with_the_checkpoint_named() {
    let base = base(1);
    let unread = Defect {
        unit: base.certified[0],
        span: 1,
        reads: true,
        writes: false,
        times: u64::MAX,
        bad: Bad::Failed,
        least: 1,
    };
    let mut control = base.world.fork();
    let twice = (base.slot[1], Form::Twice(Bad::Lying));
    let dropped = recover(&mut control, twice, [1, 0]);
    assert!(
        dropped[0].held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
        "control: the unit's two reads alone drop the checkpoint"
    );
    let mut world = base.world.fork();
    let incs = recover_beside(&mut world, twice, Some(unread), [1, 0]);
    let inc = &incs[0];
    assert_eq!((inc.applied, issues(inc, base.slot[1])), (2, 2));
    assert_eq!(inc.failed[0], 1, "the block's read fails");
    assert!(
        inc.held_on("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)")),
        "{:?} {}",
        inc.end().outcome,
        inc.end().fell
    );
    assert_eq!(inc.after.checkpoint, inc.before.checkpoint);
    let warm = inc.end().warm.as_ref().expect("the held owner's report");
    assert_eq!((warm.warm.failed_units, warm.warm.suffix_unread), (1, 1));
}

#[test]
fn bytes_changed_at_rest_are_read_twice_and_one_changed_block_or_data_unit_still_drops_the_checkpoint()
 {
    on_case_threads(SEEDS.len(), |at| {
        let seed = SEEDS[at];
        let base = base(seed);
        let rests = |unit: u64| {
            [
                Rest::Bit(20),
                Rest::Bit(2_000),
                Rest::Xor,
                Rest::Zero,
                Rest::Swap(other(unit)),
            ]
        };
        let mut loads = [0_u64; 3];
        let kept: Vec<u64> = vec![0, 1, base.slot[0], base.unwritten];
        let dropped: Vec<u64> = (base.certified.iter().copied())
            .chain(base.later.iter().copied())
            .chain([base.slot[1]])
            .collect();
        for (unit, rest) in
            (kept.iter().chain(&dropped)).flat_map(|unit| rests(*unit).map(|rest| (*unit, rest)))
        {
            let mut world = base.world.fork();
            let incs = recover(&mut world, (unit, Form::Rest(rest)), [2, 0]);
            let served = tally(incs.last().unwrap().ran(), &base.world.held, &base.ever);
            if kept.contains(&unit) {
                assert_eq!(incs.len(), 1, "unit {unit} {rest:?}");
                assert_eq!(served, whole(&base.world.held), "unit {unit} {rest:?}");
                loads[0] += 1;
            } else {
                assert_eq!(incs.len(), 2, "unit {unit} {rest:?}");
                assert!(
                    incs[0].held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
                    "unit {unit} {rest:?}"
                );
                assert_eq!(
                    issues(&incs[0], unit),
                    2,
                    "unit {unit} {rest:?}: the load reads the changed unit twice ahead of the drop"
                );
                assert_eq!(served, cold(&base.world.held), "unit {unit} {rest:?}");
                loads[1] += 1;
            }
            loads[2] += served.wrong.len() as u64 + served.stale.len() as u64;
        }
        assert_eq!(loads, [20, 5 * dropped.len() as u64, 0]);
    });
}

#[test]
fn the_fault_sweeps_judge_an_entry_at_nine_tenths_of_its_largest_coverage_page() {
    use crate::failover::report::alarm_tests::controls;
    use crate::failover::report::{Coverage, Gauge};
    let entry = VolumeEntry {
        coverage: Coverage {
            saturated: Gauge::known(0, 8),
            largest: Gauge::known(9, 10),
        },
        ..controls::owner()
    };
    assert_eq!(firing(&[entry]), [("coverage-page-near-cap", 1)]);
}

struct Beside {
    ahead: (bool, Got),
    later: Vec<(u8, Got, usize)>,
    failed: u64,
    entry: VolumeEntry,
    exit: Exit,
}

fn beside_failing_reads(world: &World, first: u8, later: &[u8]) -> Beside {
    let every_read = Defect {
        unit: 0,
        span: u64::MAX,
        reads: true,
        writes: false,
        times: u64::MAX,
        bad: Bad::Failed,
        least: 1,
    };
    let tap = Rc::new(RefCell::new(Tap::default()));
    let link: &'static Link = Box::leak(Box::default());
    let volume = (world.volume.0.clone(), world.volume.1.clone());
    let identity = Identity::owner();
    let opened = tapped(&tap, || {
        inline(|| {
            staged_unsettled_as(identity, (volume, world.registry.clone()), link, |staged| {
                let Ok(mut stage) = staged else {
                    panic!("the owner's start reached no live stage");
                };
                let mut duties = duties_of(&stage, VERIFY, identity, link);
                let storage = stage.storage;
                let entries = RefCell::new(Vec::new());
                let (mut asked, mut sent): (Asked, usize) = (None, 0);
                let (mut began, mut ahead, mut answers) = (false, None, Vec::new());
                let mut sealed = None;
                let (ending, _) = stage.serve_until(
                    |rounds, _, stop| {
                        if let Some((n, id, bytes)) = asked.as_mut()
                            && let Some(outcome) = rounds.fetched(*id, bytes)
                        {
                            let reads = tap.borrow().spans.len() - sent;
                            match ahead {
                                None => ahead = Some((began, got(outcome, bytes))),
                                Some(_) => answers.push((*n, got(outcome, bytes), reads)),
                            }
                            asked = None;
                        }
                        let payload = |span: &(u64, u64)| class_of(span.0) == Class::Payload;
                        let read = tap.borrow().spans[sent..].iter().any(payload);
                        if asked.is_some() && !began && read {
                            tap.borrow_mut().defect = Some(every_read);
                            began = true;
                        }
                        let next = match ahead {
                            None => Some(first),
                            Some(_) => later.get(answers.len()).copied(),
                        };
                        let active = rounds.client.borrow().state() == SessionState::Active;
                        match next {
                            Some(n) if active && asked.is_none() => {
                                sent = tap.borrow().spans.len();
                                asked = Some((n, rounds.get(n), Vec::new()));
                            }
                            Some(_) => {}
                            None => {
                                let behind = *sealed.get_or_insert(entries.borrow().len());
                                if entries.borrow().len() > behind {
                                    stop.store(true, Ordering::Release);
                                }
                            }
                        }
                    },
                    |owner, now| {
                        let exit = duties.turn(owner, now);
                        tick_fills(storage, now);
                        if let Some(status) = link.status.take() {
                            entries.borrow_mut().extend(status.entry);
                        }
                        exit
                    },
                );
                let behind = sealed.expect("the owner answered each GET");
                let entry = entries.borrow()[behind];
                (
                    ahead.expect("the first GET's answer"),
                    answers,
                    entry,
                    ending.exit,
                )
            })
        })
    });
    let (ahead, later, entry, exit) = opened;
    let tap = tap.borrow();
    assert!(!tap.overflow, "the capture held every command");
    Beside {
        ahead,
        later,
        failed: tap.failed[0],
        entry,
        exit,
    }
}

#[test]
fn a_live_owner_beside_reads_that_all_fail_answers_the_hit_read_ahead_and_a_miss_of_its_index_and_stays_serving()
 {
    let world = World::seeded(1);
    let (first, second, absent) = (1, 2, 5);
    let held = |n: u8| world.held.get(&n).cloned();
    assert!(
        held(first).is_some() && held(second).is_some() && held(absent).is_none(),
        "premise: the ledger holds objects 1 and 2 and no object 5"
    );
    let beside = beside_failing_reads(&world, first, &[first, second, absent]);
    assert_eq!(
        beside.ahead,
        (true, Ok(held(first))),
        "every read fails once the device has taken the payload read of the first GET, which is unanswered \
         then; its answer carries the ledger's bytes"
    );
    let refused = || {
        Err(format!(
            "{:?}",
            Fetched::Failed(crate::net::Status::DeviceError)
        ))
    };
    assert_eq!(
        beside.later,
        [
            (first, refused(), 1),
            (second, refused(), 1),
            (absent, Ok(None), 0)
        ],
        "each later GET with the reads the device took for it: a GET of a held object takes one read and ends \
         as a device error with no byte handed out, the object read ahead included, and a GET of an object \
         the index lacks is answered missing with no read"
    );
    assert_eq!(
        beside.failed, 2,
        "the device failed one read for each later GET of a held object"
    );
    assert_eq!(
        (beside.entry.serving, beside.entry.readiness, beside.exit),
        (
            Some(crate::failover::serving::State::Serving),
            Some(crate::storage::Readiness::Live),
            Exit::Stopped
        ),
        "the first entry sealed behind the last answer reads serving and live, and the case's stop ends the \
         tenure"
    );
}

fn beside_two_keys(firsts: usize, seconds: usize) -> Beside {
    let world = World::seeded(1);
    let mut later = vec![1_u8; firsts];
    later.extend(std::iter::repeat_n(2_u8, seconds));
    beside_failing_reads(&world, 1, &later)
}

#[test]
fn a_second_key_s_failed_reads_behind_254_raise_the_wide_count_and_fire_read_failed_once() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    let (one, two) = (beside_two_keys(260, 0), beside_two_keys(260, 40));
    assert_eq!(
        (one.failed, two.failed),
        (260, 300),
        "the device failed one read for each GET behind the first"
    );
    let bytes = [one.entry.read_errors, two.entry.read_errors];
    assert_eq!(bytes, [Some(254), Some(254)]);
    let wide = [one.entry.read_failed, two.entry.read_failed];
    assert_eq!(wide, [Some(260), Some(300)]);
    assert_eq!(
        fired_on_entries("read-failed", &[one.entry, two.entry]),
        1,
        "the 40 failed reads of the second key are one rise"
    );
    assert_eq!(fired_on_entries("read-failed", &[one.entry, one.entry]), 0);
}

#[test]
fn a_second_key_s_failed_reads_below_254_raise_both_counts_and_fire_read_failed_once() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    let (one, two) = (beside_two_keys(100, 0), beside_two_keys(100, 40));
    assert_eq!((one.failed, two.failed), (100, 140));
    let bytes = [one.entry.read_errors, two.entry.read_errors];
    assert_eq!(bytes, [Some(100), Some(140)]);
    let wide = [one.entry.read_failed, two.entry.read_failed];
    assert_eq!(wide, [Some(100), Some(140)]);
    assert_eq!(fired_on_entries("read-failed", &[one.entry, two.entry]), 1);
    assert_eq!(fired_on_entries("read-failed", &[one.entry, one.entry]), 0);
}

#[path = "duties_read_span_tests.rs"]
pub(super) mod span;

#[path = "duties_unreadable_tail_tests.rs"]
mod unreadable_tail;

#[path = "duties_storm_tests.rs"]
mod storm;
