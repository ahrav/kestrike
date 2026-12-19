use std::cell::{Cell, RefCell};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::num::{NonZeroU32, NonZeroU64};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::capture_tests::{CaptureDuties, policy_every, published, shard_record};
use super::step_tests::{Choices, Held, KEYS, STEP_US, fill, tick_fills, warm_objects, wide};
use super::tests::{Filling, TEST_VIEW_US as VIEW_US, periods, records_for};
use super::{Duties, Linked};
use crate::failover::records::{FIRST_SLOT_UNIT, ShardRecord};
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
use crate::storage::page_coverage::Interval;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, object_key, region};
use crate::storage::{
    CacheVersion, EngineBudget, IO_UNIT, MetadataOutcome, RecoveryReport, Storage, WorkBudget,
};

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
    Lying,
    Other(u64),
    Short,
}

impl Bad {
    fn fault(self) -> Fault {
        match self {
            Self::Failed => Fault::Status(DeviceStatus::Kernel(-5)),
            Self::Lying => Fault::CorruptSuccess,
            Self::Other(unit) => Fault::MisdirectedRead {
                source: unit * UNIT,
            },
            Self::Short => Fault::Short { units: 0 },
        }
    }
}

/// Under `Submitted`, the device controls read completion timing. Under `Reversed` and `Drawn`, [`Tap::observe`] holds
/// each slot or journal read the device agrees to hold. If the held set is nonempty and the call saw zero new slot or
/// journal reads, or the held count is at least [`HELD_CAP`], the call releases one held read: `Reversed` releases the
/// newest, and `Drawn` releases the one its seed selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Order {
    #[default]
    Submitted,
    Reversed,
    Drawn(u64),
}

const HELD_CAP: usize = 16;

type Fire = Box<dyn FnOnce()>;

thread_local! {
    static ORDER: Cell<Order> = const { Cell::new(Order::Submitted) };
    static PREEMPT: RefCell<Option<(u64, Fire)>> = const { RefCell::new(None) };
    static ALSO: Cell<Option<ReadFault>> = const { Cell::new(None) };
}

#[derive(Debug, Clone, Copy)]
struct ReadFault {
    unit: u64,
    bad: Bad,
    times: u64,
}

/// [`Tap::observe`] attempts to inject `DeviceStatus::Kernel(-5)` into submitted reads and writes selected by `reads`
/// and `writes` whose ranges meet the `span` units from `unit`. The injections that the device accepted share the
/// limit `times`.
#[derive(Debug, Clone, Copy)]
struct Defect {
    unit: u64,
    span: u64,
    reads: bool,
    writes: bool,
    times: u64,
}

#[derive(Default)]
struct Tap {
    reads: Vec<u64>,
    long: u64,
    fault: Option<ReadFault>,
    applied: u64,
    overflow: bool,
    defect: Option<Defect>,
    writes: Vec<u64>,
    failed: [u64; 2],
    missed: u64,
    storm: Option<Storm>,
    held: Vec<crate::storage::device::CommandToken>,
    peak: usize,
    drawn: Option<Choices>,
    also_applied: u64,
    loaded: u64,
}

/// `read_fail`, `read_lie` and `write_fail` express per-command probabilities in ten-thousandths. Every call to
/// `draw` advances `choices`, including calls that return `None`. `laid` counts the faults the device accepted:
/// read status faults, `CorruptSuccess`, `MisdirectedRead`, and write status faults, in index order.
struct Storm {
    choices: Choices,
    read_fail: u64,
    read_lie: u64,
    write_fail: u64,
    units: u64,
    laid: [u64; 4],
}

impl Storm {
    fn draw(&mut self, write: bool) -> Option<(usize, Fault)> {
        let failed = Fault::Status(DeviceStatus::Kernel(-5));
        let drawn = self.choices.next(10_000);
        if write {
            return (drawn < self.write_fail).then_some((3, failed));
        }
        if drawn < self.read_fail {
            return Some((0, failed));
        }
        if drawn >= self.read_fail + self.read_lie {
            return None;
        }
        Some(match self.choices.next(2) {
            0 => (1, Fault::CorruptSuccess),
            _ => {
                let source = self.choices.next(self.units) * UNIT;
                (2, Fault::MisdirectedRead { source })
            }
        })
    }
}

impl Tap {
    fn observe(&mut self, control: &SimControl) {
        let capture = control.capture();
        self.overflow |= capture.overflow;
        let order = ORDER.with(Cell::get);
        let mut fresh = 0;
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
            if let Some(storm) = self.storm.as_mut()
                && let Some((kind, fault)) = storm.draw(write)
                && control.try_fault(token, fault).is_ok()
            {
                storm.laid[kind] += 1;
            }
            let hit = (self.defect)
                .filter(|defect| {
                    unit < defect.unit.saturating_add(defect.span) && defect.unit < unit + units
                })
                .filter(|defect| if write { defect.writes } else { defect.reads })
                .filter(|defect| self.failed[0] + self.failed[1] < defect.times);
            if hit.is_some() {
                match control.try_fault(token, Fault::Status(DeviceStatus::Kernel(-5))) {
                    Ok(()) => self.failed[usize::from(write)] += 1,
                    Err(_) => self.missed += 1,
                }
            }
            if write {
                self.writes.extend(unit..unit + units);
                continue;
            }
            self.long += u64::from(units > 1);
            self.reads.extend(unit..unit + units);
            let due = (self.fault)
                .filter(|fault| (unit..unit + units).contains(&fault.unit))
                .filter(|fault| self.applied < fault.times);
            if let Some(fault) = due
                && control.try_fault(token, fault.bad.fault()).is_ok()
            {
                self.applied += 1;
            }
            let also = (ALSO.with(Cell::get))
                .filter(|fault| due.is_none() && (unit..unit + units).contains(&fault.unit))
                .filter(|fault| self.also_applied < fault.times);
            if let Some(fault) = also
                && control.try_fault(token, fault.bad.fault()).is_ok()
            {
                self.also_applied += 1;
            }
            if matches!(class_of(unit), Class::Unit | Class::Journal) {
                fresh += 1;
                self.loaded += 1;
                if order != Order::Submitted && control.try_hold(token).is_ok() {
                    self.held.push(token);
                }
            }
        }
        control.clear_capture();
        let due = PREEMPT.with(|preempt| {
            let mut preempt = preempt.borrow_mut();
            let due = preempt.as_ref().is_some_and(|(at, _)| self.loaded >= *at);
            if due { preempt.take() } else { None }
        });
        if let Some((_, fire)) = due {
            fire();
        }
        if order == Order::Submitted {
            self.peak = self.peak.max(fresh);
            return;
        }
        self.peak = self.peak.max(self.held.len());
        if self.held.is_empty() || (fresh > 0 && self.held.len() < HELD_CAP) {
            return;
        }
        let at = match order {
            Order::Drawn(seed) => {
                let choices = self.drawn.get_or_insert_with(|| Choices::of(seed));
                choices.next(self.held.len() as u64) as usize
            }
            Order::Submitted | Order::Reversed => self.held.len() - 1,
        };
        control.release(self.held.remove(at));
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

#[derive(Debug, Clone, Copy)]
struct Plan {
    period_us: u64,
    mutating_turns: u64,
    stop_at: Option<u64>,
    spoil: Option<(u64, u8, Rest)>,
    refill: Option<u64>,
    probes: bool,
    keys: u8,
    fill_to: u8,
    forget: bool,
    cuts: bool,
    cover: u8,
}

impl Plan {
    const fn of(period_us: u64, mutating_turns: u64) -> Self {
        Self {
            period_us,
            mutating_turns,
            stop_at: None,
            spoil: None,
            refill: None,
            probes: false,
            keys: *KEYS.end(),
            fill_to: 0,
            forget: false,
            cuts: false,
            cover: 0,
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
    probes: BTreeMap<String, u64>,
    marks: Vec<String>,
    ever: BTreeSet<(u8, Vec<u8>)>,
    publications: u64,
    entries: Vec<VolumeEntry>,
    payloads: BTreeMap<u8, Vec<u64>>,
    warm: Option<RecoveryReport>,
    log: Option<(u64, u64)>,
    refilled: Vec<String>,
    forgotten: Vec<u8>,
    covered: Vec<(u8, String)>,
    cuts: Vec<(Shared, Media, Held)>,
}

struct ShortEnd {
    exit: Exit,
    outcome: Option<MetadataOutcome>,
    warm: Option<RecoveryReport>,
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
    applied: u64,
    writes: Vec<u64>,
    failed: [u64; 2],
    missed: u64,
    peak: usize,
    also: u64,
}

fn body(n: u8, fill: u64) -> Vec<u8> {
    let mut body = [0xa5; 40];
    body[1..9].copy_from_slice(&fill.to_le_bytes());
    [&object_key(n)[..4], &body[..]].concat()
}

fn copied_store(store: &Shared) -> Shared {
    Shared(Rc::new(RefCell::new(store.0.borrow().clone())))
}

fn copied_media(media: &Media) -> Media {
    Rc::new(RefCell::new(media.borrow().clone()))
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
        ..wide()
    };
    let duties = Duties::new(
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
    barred: BTreeSet<u8>,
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
            barred: BTreeSet::new(),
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
        (serial, probed): (u64, Option<u8>),
        plan: Plan,
    ) {
        let keys: Vec<u8> = (1..=plan.keys).collect();
        let barred = &self.barred;
        let (n, payload) = self.target.get_or_insert_with(|| {
            let drawn = choices.next(keys.len() as u64) as usize;
            let fills = held.len() < usize::from(plan.fill_to);
            let n = (0..keys.len())
                .map(|step| keys[(drawn + step) % keys.len()])
                .find(|n| {
                    Some(*n) != probed && !barred.contains(n) && !(fills && held.contains_key(n))
                })
                .unwrap_or(keys[drawn]);
            (n, body(n, serial))
        });
        let (n, payload) = (*n, payload.clone());
        match held.entry(n) {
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
    }
}

type Asked = Option<(u8, RequestId, Vec<u8>, usize)>;
type Probed = (u8, Result<Option<Vec<u8>>, String>);

fn got(outcome: Fetched, bytes: &mut Vec<u8>) -> Result<Option<Vec<u8>>, String> {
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
    tap: &Rc<RefCell<Tap>>,
) -> Ran {
    let mut duties = duties_of(&stage, plan, identity, link);
    let storage = stage.storage;
    let media = stage.media.clone();
    let keys: Vec<u8> = (1..=plan.keys).collect();
    let missed: RefCell<Vec<u8>> = RefCell::new(Vec::new());
    let (mut forgotten, mut covered) = (None::<Vec<u8>>, Vec::<(u8, String)>::new());
    let mut cover_turns = 0_u64;
    let (store, mut cuts) = (stage.store.clone(), Vec::new());
    let (mut served, mut odd) = (Served::new(), Vec::new());
    let (mut pending, mut probing): (Asked, Asked) = (None, None);
    let (checks_done, ended) = (Cell::new(false), Cell::new(false));
    let (probe_key, target_key) = (Cell::new(None::<u8>), Cell::new(None::<u8>));
    let probe_done: RefCell<Vec<Probed>> = RefCell::new(Vec::new());
    let payloads: RefCell<BTreeMap<u8, Vec<u64>>> = RefCell::new(BTreeMap::new());
    let payload_reads = |from: usize| -> Vec<u64> {
        let tap = tap.borrow();
        let reads = tap.reads[from.min(tap.reads.len())..].iter();
        reads
            .copied()
            .filter(|unit| class_of(*unit) == Class::Payload)
            .collect()
    };
    let mut probe_next = 0_usize;
    let mut mutations = Mutations::new(held);
    let (mut probes, mut marks) = (BTreeMap::new(), Vec::new());
    let (mut entries, mut warm, mut log_end) = (Vec::new(), None, None);
    let (mut spoiled, mut refilled) = (None::<u8>, Vec::new());
    let mut here = BTreeSet::new();
    let (mut turn, mut serial) = (0_u64, 0_u64);
    let (ending, _) = stage.serve_until(
        |rounds, _, stop| {
            let active = rounds.client.borrow().state() == SessionState::Active;
            if !checks_done.get() {
                if active && pending.is_none() && served.len() + odd.len() < keys.len() {
                    let n = keys[served.len() + odd.len()];
                    pending = Some((n, rounds.get(n), Vec::new(), tap.borrow().reads.len()));
                }
                if let Some((n, id, bytes, from)) = pending.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    match got(outcome, bytes) {
                        Ok(bytes) => {
                            payloads.borrow_mut().insert(*n, payload_reads(*from));
                            if bytes.is_none() {
                                missed.borrow_mut().push(*n);
                            }
                            served.insert(*n, bytes);
                        }
                        Err(other) => odd.push(format!("object {n}: the GET ended {other}")),
                    }
                    pending = None;
                    checks_done.set(served.len() + odd.len() == keys.len());
                }
            } else if plan.probes && !ended.get() {
                if active && probing.is_none() && probe_key.get().is_none() {
                    if Some(keys[probe_next % keys.len()]) == target_key.get() {
                        probe_next += 1;
                    }
                    let n = keys[probe_next % keys.len()];
                    probe_next += 1;
                    if let Ok(id) = rounds.try_get(n) {
                        probe_key.set(Some(n));
                        probing = Some((n, id, Vec::new(), tap.borrow().reads.len()));
                    }
                }
                if let Some((n, id, bytes, from)) = probing.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    let got = got(outcome, bytes);
                    if matches!(got, Ok(Some(_))) {
                        payloads.borrow_mut().insert(*n, payload_reads(*from));
                    }
                    probe_done.borrow_mut().push((*n, got));
                    probing = None;
                }
            }
            if ended.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            if plan.cuts && checks_done.get() && !ended.get() {
                cuts.push((copied_store(&store), copied_media(&media), held.clone()));
            }
            let exit = duties.turn(owner, now);
            tick_fills(storage, now);
            if let Some(status) = link.status.take() {
                entries.extend(status.entry);
            }
            warm.get_or_insert_with(|| owner.recovery_report());
            let log = storage.with_suffix(|log| (log.head(), log.durable(), log.idle()));
            log_end = log.as_ref().ok().map(|log| (log.0, log.1));
            for (n, got) in probe_done.borrow_mut().drain(..) {
                let wanted = held.get(&n);
                let origin = match (wanted, spoiled == Some(n), here.contains(&n)) {
                    (_, true, _) => "spoiled",
                    (None, ..) => "absent",
                    (Some(_), _, true) => "filled",
                    (Some(_), _, false) => "restored",
                };
                let outcome = match &got {
                    Ok(Some(bytes)) if Some(bytes) == wanted => "hit".to_owned(),
                    Ok(Some(bytes)) => {
                        marks.push(format!(
                            "t{turn}: object {n} served {bytes:?}, held {wanted:?}"
                        ));
                        "off the ledger".to_owned()
                    }
                    Ok(None) => "miss".to_owned(),
                    Err(other) => other.clone(),
                };
                *probes.entry(format!("{origin} {outcome}")).or_insert(0_u64) += 1;
                probe_key.set(None);
            }
            if !checks_done.get() || ended.get() || exit.is_some() {
                return exit;
            }
            if plan.forget {
                let gone = forgotten.get_or_insert_with(|| {
                    let mut gone = missed.borrow().clone();
                    gone.retain(|n| held.remove(n).is_some());
                    gone
                });
                if let Some(n) = gone.get(covered.len()).copied()
                    && covered.len() < usize::from(plan.cover)
                    && cover_turns < 400
                {
                    cover_turns += 1;
                    let interval = Interval::new(CacheVersion(0), CacheVersion(5))
                        .expect("an ordered interval");
                    let mut budget = WorkBudget::new(1 << 20);
                    let asked = owner.invalidate_interval(&object_key(n), interval, 4, &mut budget);
                    let label = match asked {
                        Ok(Some(removal)) if removal.removed.is_some() => "removed".to_owned(),
                        Ok(Some(_)) => "held".to_owned(),
                        Ok(None) => return exit,
                        Err(refusal) => format!("{refusal:?}"),
                    };
                    mutations.barred.insert(n);
                    covered.push((n, label));
                    return exit;
                }
                if plan.cover > 0 && owner.held_invalidations() > 0 && cover_turns < 400 {
                    cover_turns += 1;
                    return exit;
                }
            }
            turn += 1;
            if let Some((at, pick, rest)) = plan.spoil
                && turn >= at
                && spoiled.is_none()
            {
                let known = payloads.borrow();
                let picked = match pick {
                    0 => here.iter().copied().find(|n| known.contains_key(n)),
                    n => Some(n).filter(|n| known.contains_key(n)),
                };
                if let Some(n) = picked {
                    known[&n]
                        .iter()
                        .for_each(|unit| damage(&media, *unit, rest));
                    spoiled = Some(n);
                }
            }
            if let (Some(at), Some(n)) = (plan.refill, spoiled)
                && turn + 8 >= at
                && refilled.is_empty()
            {
                target_key.set(Some(n));
            }
            if let (Some(at), Some(n)) = (plan.refill, spoiled)
                && turn >= at
                && refilled.is_empty()
            {
                let payload = body(n, 9_000);
                target_key.set(Some(n));
                if let Some(result) = mutations.fill_of(owner, storage, (n, &payload)) {
                    if result.is_ok() {
                        mutations.ever.insert((n, payload.clone()));
                        held.insert(n, payload);
                    }
                    refilled.push(format!("t{turn}: {result:?}"));
                    target_key.set(None);
                }
            } else if plan.stop_at.is_some_and(|at| turn >= at) {
                ended.set(true);
            } else if turn <= plan.mutating_turns {
                serial += 1;
                let before: BTreeSet<u8> = held.keys().copied().collect();
                let ledger = (&mut *held, &mut *choices);
                mutations.step(owner, storage, ledger, (serial, probe_key.get()), plan);
                here.retain(|n| held.contains_key(n));
                here.extend(held.keys().copied().filter(|n| !before.contains(n)));
                payloads
                    .borrow_mut()
                    .retain(|n, _| before.contains(n) && held.contains_key(n));
                target_key.set(mutations.target.as_ref().map(|target| target.0));
            } else if plan.stop_at.is_none() {
                let idle = log.map(|log| log.2).unwrap_or(false);
                ended.set(idle || turn > plan.mutating_turns + 400);
            }
            exit
        },
    );
    Ran {
        exit: ending.exit,
        served,
        odd,
        fills: mutations.fills,
        removals: mutations.removals,
        refusals: mutations.refusals,
        probes,
        marks,
        ever: mutations.ever,
        publications: published(&duties),
        entries,
        payloads: payloads.into_inner(),
        warm,
        log: log_end,
        refilled,
        forgotten: forgotten.unwrap_or_default(),
        covered,
        cuts,
    }
}

fn short(shorted: Shorted<'_>, link: &Link, store: &Shared) -> ShortEnd {
    use crate::host::fallback::Fallback;
    use crate::host::incarnation::Fell;
    let Shorted { unbrought, rounds } = shorted;
    let (outcome, warm) = match &unbrought.custody {
        Custody::Driver { .. } => (None, None),
        Custody::Volume { volume, .. } => (Some(volume.metadata_outcome()), None),
        Custody::Owner(owner) => (
            Some(owner.volume_metadata_outcome()),
            Some(owner.recovery_report()),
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
        &mut recovery,
        (&link.status, NonZeroU32::MIN),
        (|| rounds.round(), 1_000_000),
    );
    entries.extend(link.status.take().and_then(|status| status.entry));
    entries.extend(settled.unpublished.as_ref().and_then(|status| status.entry));
    let fell = match &settled.fallback {
        Fell::Back(Fallback::Dropped(_)) => "Dropped".to_owned(),
        Fell::Back(other) => format!("{other:?}"),
        Fell::Unwound => "Unwound".to_owned(),
    };
    ShortEnd {
        exit: settled.exit.clone(),
        outcome,
        warm,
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
        let opened = tapped(&tap, || {
            inline(|| {
                staged_unsettled_as(identity, (volume, registry), link, |staged| match staged {
                    Ok(stage) => {
                        Opened::Live(Box::new(live(stage, link, identity, ledger, plan, &tap)))
                    }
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
            applied: tap.applied,
            writes: tap.writes.clone(),
            failed: tap.failed,
            missed: tap.missed,
            peak: tap.peak,
            also: tap.also_applied,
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

const ENTRY_ROWS: [&str; 28] = [
    "store-regression",
    "store-instance-change",
    "retirement-requested",
    "hold-recorded-holder",
    "hold-no-holder",
    "hold-device",
    "hold-store",
    "unknown-recovery-write",
    "suffix-only",
    "load-refused",
    "load-refused-clock",
    "enumeration-foreign",
    "registrant-foreign",
    "retention-damage",
    "read-defect",
    "chain-at-cap",
    "handoff-due",
    "exit-restarting",
    "exit-stuck",
    "coverage-saturated",
    "first-hit-slow",
    "recovery-stuck",
    "mutation-backlog-full",
    "suffix-backlog-full",
    "publication-stuck",
    "enumeration-unlisted",
    "registrant-ended",
    "withdrawn-unverified",
];

fn firing(entries: &[VolumeEntry]) -> Vec<(&'static str, usize)> {
    use crate::failover::report::alarm_tests::fired_on_entries;
    if entries.is_empty() {
        return Vec::new();
    }
    (ENTRY_ROWS.iter())
        .filter_map(|id| {
            let fired = std::panic::catch_unwind(|| fired_on_entries(id, entries));
            match fired {
                Ok(0) => None,
                Ok(count) => Some((*id, count)),
                Err(_) => Some((*id, usize::MAX)),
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

    fn held_on(&self, outcome: &str, (verdict, fell): (&str, &str)) -> bool {
        let Opened::Short(end) = &self.opened else {
            return false;
        };
        matches!(end.exit, Exit::Held { .. })
            && end
                .outcome
                .is_some_and(|read| format!("{read:?}") == outcome)
            && end.verdict == format!("Some({verdict})")
            && end.fell == fell
            && self.after.attempts == self.before.attempts + 1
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
    slot: Vec<u64>,
}

fn journal_unit(lsn: u64) -> u64 {
    layout().units - region() + lsn % region()
}

fn base(seed: u64) -> Base {
    let mut world = World::seeded(seed);
    let built = world.incarnate(Identity::owner(), BUILD, None);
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
    assert!(
        suffix.start + 1 < suffix.certified && suffix.certified + 1 < head && head < suffix.end,
        "the left state holds certified blocks, later blocks and an unwritten one: {suffix:?}, head {head}"
    );
    let ever = ran.ever.clone();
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
        slot,
    }
}

#[derive(Debug, Clone, Copy)]
enum Form {
    Once(Bad),
    Always(Bad),
    Rest(Rest),
}

fn recover(world: &mut World, (unit, form): (u64, Form), starts: [usize; 2]) -> Vec<Inc> {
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
            let fault = match form {
                Form::Once(bad) if incs.is_empty() => Some((bad, 1)),
                Form::Always(bad) => Some((bad, u64::MAX)),
                Form::Once(_) | Form::Rest(_) => None,
            };
            let fault = fault.map(|(bad, times)| ReadFault { unit, bad, times });
            let inc = world.incarnate(identity, VERIFY, fault);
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
        Class::Unit => unit - 3,
        Class::Journal | Class::Payload => unit - 1,
    }
}

fn whole(base: &Base) -> Tally {
    Tally {
        hits: base.world.held.len() as u64,
        ..Tally::default()
    }
}

fn cold(base: &Base) -> Tally {
    Tally {
        lost: base.world.held.keys().copied().collect(),
        ..Tally::default()
    }
}

const NONE: [(&str, usize); 0] = [];

const SEEDS: [u64; 3] = [1, 2, 3];

#[test]
fn a_read_that_fails_once_in_a_warm_load_holds_the_incarnation_and_the_next_one_serves_the_ledger()
{
    for seed in SEEDS {
        let base = base(seed);
        let loaded: Vec<u64> = (base.slot.iter().copied())
            .chain(base.certified.iter().copied())
            .chain(base.later.iter().copied())
            .chain([base.last, base.unwritten])
            .collect();
        assert!(
            loaded.iter().all(|unit| base.reads.contains(unit)),
            "{loaded:?}"
        );
        for (unit, starts) in (loaded.iter().map(|unit| (*unit, [2, 0])))
            .chain([(base.slot[1], [0, 2]), (base.certified[0], [0, 2])])
        {
            let mut world = base.world.fork();
            let incs = recover(&mut world, (unit, Form::Once(Bad::Failed)), starts);
            assert_eq!(incs.len(), 2, "unit {unit}");
            assert_eq!(incs[0].applied, 1, "unit {unit}");
            assert!(
                incs[0].held_on("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)")),
                "unit {unit}: {:?} {}",
                incs[0].end().outcome,
                incs[0].end().fell
            );
            assert_eq!(
                incs[0].after.checkpoint, incs[0].before.checkpoint,
                "unit {unit}"
            );
            let load = incs[0]
                .end()
                .warm
                .as_ref()
                .expect("the held owner's report")
                .warm;
            let unread = (u64::from(load.unread_units), load.suffix_unread);
            let wanted = match class_of(unit) {
                Class::Unit => (1, 0),
                _ => (0, 1),
            };
            assert_eq!(unread, wanted, "unit {unit}");
            let fired = firing(&incs[0].end().entries);
            assert!(
                fired.contains(&("load-refused", 1)),
                "unit {unit}: {fired:?}"
            );
            let served = tally(incs[1].ran(), &base.world.held, &base.ever);
            assert_eq!(served, whole(&base), "unit {unit}");
        }
        for unit in [0, 1] {
            let mut world = base.world.fork();
            let incs = recover(&mut world, (unit, Form::Always(Bad::Failed)), [1, 0]);
            let served = tally(incs[0].ran(), &base.world.held, &base.ever);
            assert_eq!(served, whole(&base), "root slot {unit}");
        }
    }
}

#[test]
fn a_block_that_stays_unreadable_holds_each_incarnation_of_the_owner_and_of_the_standby() {
    let base = base(1);
    for unit in [base.certified[0], base.unwritten, base.slot[1]] {
        let mut world = base.world.fork();
        let before = shard_record(&world.volume.0);
        let incs = recover(&mut world, (unit, Form::Always(Bad::Failed)), [3, 2]);
        assert_eq!(incs.len(), 5, "unit {unit}");
        for inc in &incs {
            assert!(
                inc.held_on("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)")),
                "unit {unit}: {:?} {}",
                inc.end().outcome,
                inc.end().fell
            );
            let fired = firing(&inc.end().entries);
            assert!(
                fired.contains(&("load-refused", 1)),
                "unit {unit}: {fired:?}"
            );
        }
        let after = shard_record(&world.volume.0);
        assert_eq!(after.attempts, before.attempts + 6, "unit {unit}");
        assert_eq!(after.checkpoint, before.checkpoint, "unit {unit}");
        assert_eq!(after.owner, Identity::standby().host, "unit {unit}");
    }
    let mut world = base.world.fork();
    let incs = recover(
        &mut world,
        (base.certified[0], Form::Rest(Rest::Xor)),
        [3, 2],
    );
    assert_eq!(incs.len(), 2);
    assert!(incs[0].held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")));
    assert_eq!(
        tally(incs[1].ran(), &base.world.held, &base.ever),
        cold(&base)
    );
}

#[test]
fn one_lying_read_of_a_block_or_of_a_data_unit_drops_the_checkpoint_of_an_intact_medium() {
    for seed in SEEDS {
        let base = base(seed);
        let units: Vec<u64> = (base.certified.iter().copied())
            .chain(base.later.iter().copied())
            .chain([base.slot[1]])
            .collect();
        for (unit, bad) in
            (units.iter()).flat_map(|unit| [(*unit, Bad::Lying), (*unit, Bad::Other(other(*unit)))])
        {
            let mut world = base.world.fork();
            let incs = recover(&mut world, (unit, Form::Once(bad)), [2, 0]);
            assert_eq!(incs.len(), 2, "unit {unit} {bad:?}");
            assert_eq!(incs[0].applied, 1, "unit {unit} {bad:?}");
            assert!(
                incs[0].held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
                "unit {unit} {bad:?}: {:?} {}",
                incs[0].end().outcome,
                incs[0].end().fell
            );
            assert!(incs[0].before.checkpoint.is_some(), "unit {unit} {bad:?}");
            assert_eq!(incs[0].after.checkpoint, None, "unit {unit} {bad:?}");
            assert_eq!(firing(&incs[0].end().entries), NONE, "unit {unit} {bad:?}");
            let (left, now) = (base.world.volume.1.borrow(), world.volume.1.borrow());
            let saved = usize::try_from(FIRST_SLOT_UNIT * UNIT).unwrap()
                ..usize::try_from(layout().units * UNIT).unwrap();
            assert!(
                left[saved.clone()] == now[saved],
                "unit {unit} {bad:?}: the saved state stands"
            );
            let served = tally(incs[1].ran(), &base.world.held, &base.ever);
            assert_eq!(served, cold(&base), "unit {unit} {bad:?}");
        }
    }
}

#[test]
fn a_damaged_last_block_reads_as_the_tail_and_no_reader_is_told() {
    let base = base(1);
    let forms = [
        Form::Rest(Rest::Bit(20)),
        Form::Rest(Rest::Xor),
        Form::Rest(Rest::Zero),
        Form::Once(Bad::Lying),
    ];
    for form in forms {
        let mut world = base.world.fork();
        let incs = recover(&mut world, (base.last, form), [1, 0]);
        let ran = incs[0].ran();
        let served = tally(ran, &base.world.held, &base.ever);
        assert!(
            served.wrong.is_empty() && served.stale.is_empty() && served.odd == 0,
            "{form:?}: {served:?}"
        );
        assert!(
            served.lost.len() + served.back.len() >= 1,
            "{form:?}: a block of acknowledged records is gone: {served:?}"
        );
        let warm = ran.warm.as_ref().expect("the tenure's report").warm;
        assert_eq!(
            (warm.suffix_damage, warm.failed_units, warm.suffix_unread),
            (0, 0, 0),
            "{form:?}"
        );
        assert_eq!(firing(&ran.entries), NONE, "{form:?}");
    }
}

#[test]
fn damage_at_rest_serves_no_byte_off_the_ledger_and_one_block_costs_the_whole_set() {
    for seed in SEEDS {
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
                assert_eq!(served, whole(&base), "unit {unit} {rest:?}");
                loads[0] += 1;
            } else {
                assert_eq!(incs.len(), 2, "unit {unit} {rest:?}");
                assert!(
                    incs[0].held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
                    "unit {unit} {rest:?}"
                );
                assert_eq!(served, cold(&base), "unit {unit} {rest:?}");
                loads[1] += 1;
            }
            loads[2] += served.wrong.len() as u64 + served.stale.len() as u64;
        }
        assert_eq!(loads, [20, 5 * dropped.len() as u64, 0]);
    }
}

#[test]
fn a_damaged_payload_fails_each_get_until_a_fill_of_its_key_replaces_it() {
    let base = base(1);
    let n = *base.world.held.keys().next().unwrap();
    for refill in [false, true] {
        let mut world = base.world.fork();
        let plan = Plan {
            spoil: Some((10, n, Rest::Xor)),
            refill: refill.then_some(90),
            stop_at: Some(170),
            probes: true,
            ..VERIFY
        };
        let serving = world.incarnate(Identity::owner(), plan, None);
        let ran = serving.ran();
        assert_eq!(ran.marks, Vec::<String>::new(), "{refill}");
        assert_eq!(
            ran.payloads[&n].len(),
            1,
            "{refill}: the spoiled payload is one unit"
        );
        let failed = ran.probes.get("spoiled Failed(IntegrityError)").copied();
        assert!(failed >= Some(1), "{refill}: {:?}", ran.probes);
        let defects = ran
            .entries
            .iter()
            .filter_map(|entry| entry.read_defects)
            .max();
        assert_eq!(defects, failed, "{refill}");
        assert!(
            firing(&ran.entries)
                .iter()
                .any(|(id, _)| *id == "read-defect"),
            "{refill}"
        );
        assert_eq!(ran.refilled.len(), usize::from(refill), "{refill}");
        assert_eq!(
            ran.probes.contains_key("spoiled hit"),
            refill,
            "{:?}",
            ran.probes
        );
        let mut ever = base.ever.clone();
        ever.extend(ran.ever.iter().cloned());
        let again = world.incarnate(Identity::owner(), VERIFY, None);
        let served = tally(again.ran(), &world.held, &ever);
        let wanted = Tally {
            hits: world.held.len() as u64 - u64::from(!refill),
            odd: usize::from(!refill),
            ..Tally::default()
        };
        assert_eq!(served, wanted, "{refill}: {:?}", again.ran().odd);
    }
}

#[path = "duties_standing_defect_tests.rs"]
mod standing_defect;

#[path = "duties_local_loss_tests.rs"]
mod local_loss;

#[path = "duties_storm_tests.rs"]
mod storm;

#[path = "duties_warm_depth_tests.rs"]
mod warm_depth;
