use std::cell::{Cell, RefCell};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::capture::Pass;
use super::capture_tests::{CaptureDuties, policy_every, published, shard_record};
use super::read_fault_tests::ENTRY_ROWS;
use super::roll_tests::Trigger;
use super::step_tests::{
    Choices, Held, KEYS, NEVER, STEP_US, fill, tick_fills, warm_objects, wide,
};
use super::tests::{Filling, TEST_VIEW_US as VIEW_US, periods, records_for};
use super::{Duties, Linked};
use crate::failover::planned::Kind;
use crate::failover::records::{CoveragePage, Record};
use crate::failover::records::{FIRST_SLOT_UNIT, ShardRecord};
use crate::failover::report::{
    Ended, ExitStatus, Gauge, Metadata, Phase, RecoveryStatus, Resume, VolumeEntry,
};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Event, State};
use crate::host::fallback::{Fallback, fall_back};
use crate::host::lane::Lane;
use crate::host::link::{Incarnation, Link, Status};
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::{
    REFUSED, ROUND_START, Stage, TRUSTED, TestOwner, staged_reading_on, staged_restart_as,
    take_over,
};
use crate::host::serve::tests::{inline, warm_volume_certified, warm_volume_with};
use crate::host::serve::{Custody, ended};
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event as Supervised, Output, PUBLISH_TRIES, Policy, Terms,
    Unpublished,
};
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate, Rerun};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::device::sim::{Captured, Fault, Media, SimControl};
use crate::storage::device::{DeviceStatus, Operation};
use crate::storage::gate_fixture::Control;
use crate::storage::page_coverage::Interval;
use crate::storage::page_coverage::decode_entries;
use crate::storage::store::Client;
use crate::storage::store::sim::{Arm, MemLog, Met, Shared};
use crate::storage::store::{Key, Write};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, object_key, region};
use crate::storage::{
    CacheVersion, EngineBudget, IO_UNIT, MetadataOutcome, Readiness, Storage, WorkBudget,
};

type Served = BTreeMap<u8, Option<Vec<u8>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Root,
    Unit,
    Journal,
    Payload,
}

fn class_of(start: u64) -> Class {
    let unit = start / IO_UNIT as u64;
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

#[derive(Debug, Clone, Copy)]
enum Span {
    Block { results: u64 },
    Burst { turns: u64 },
}

#[derive(Debug, Clone, Copy)]
struct StoreShot {
    arm: Arm,
    at: u64,
    release_after: u64,
}

#[derive(Debug, Clone, Copy)]
struct Faulting {
    class: Class,
    from: u64,
    span: Span,
    status: DeviceStatus,
    store: Option<StoreShot>,
}

#[derive(Debug, Clone, Copy)]
enum Meeting {
    Gone,
    Withdraws(Cause),
    Closes,
}

#[derive(Debug, Clone, Copy)]
struct Plan {
    period_us: u64,
    rolling: bool,
    mutating_turns: u64,
    flush_ns: u64,
    request: Option<(Trigger, u64)>,
    cut: Option<(u64, u64)>,
    fault: Option<Faulting>,
    cover: bool,
    meeting: Option<Meeting>,
    label: Option<Ended>,
    incarnation: Option<Incarnation>,
    rebase: bool,
    periodic: bool,
    step: u64,
    covered: u16,
    /// Each mutating turn attempts `removes` REMOVE appends before its own mutation.
    removes: u64,
}

impl Plan {
    const fn of(period_us: u64, rolling: bool, mutating_turns: u64) -> Self {
        Self {
            period_us,
            rolling,
            mutating_turns,
            flush_ns: 1,
            request: None,
            cut: None,
            fault: None,
            cover: false,
            meeting: None,
            label: None,
            incarnation: None,
            rebase: false,
            periodic: false,
            step: 8,
            covered: 0,
            removes: 0,
        }
    }

    const fn failing(self, class: Class, from: u64, span: Span) -> Self {
        Self {
            fault: Some(Faulting {
                class,
                from,
                span,
                status: DeviceStatus::Kernel(-5),
                store: None,
            }),
            ..self
        }
    }
}

struct Left {
    store: Shared,
    media: Media,
    durable: u64,
}

struct Ran {
    exit: Exit,
    exit_turn: Option<u64>,
    turns: u64,
    torn_down: bool,
    warm: bool,
    risen_writes: usize,
    rose: Option<State>,
    served: Served,
    odd: Vec<String>,
    fills: [u64; 2],
    removals: [u64; 2],
    refusals: BTreeMap<String, u64>,
    probes: BTreeMap<String, u64>,
    marks: Vec<String>,
    states: Vec<(u64, Held)>,
    covers: Vec<u8>,
    covers_acked: usize,
    publications: u64,
    roll_due: Option<u64>,
    roll_active: bool,
    planted: bool,
    state: String,
    entries: Vec<VolumeEntry>,
    statuses: Vec<Status>,
    ending: Option<Status>,
    ended_at: Option<u64>,
    behind_end: u64,
    writes_behind_end: u64,
    pass_at_end: Option<&'static str>,
    named_at_end: Option<(ShardRecord, u64)>,
    failed: u64,
    first_failed: Option<u64>,
    sooner_behind: u64,
    writes: BTreeMap<Class, u64>,
    durable: u64,
    before: ShardRecord,
    after: ShardRecord,
    left: Option<Left>,
}

impl Ran {
    fn applied(&self) -> u64 {
        self.fills.iter().sum::<u64>() + self.removals.iter().sum::<u64>()
    }

    fn mismatches(&self, held: &Held) -> Vec<String> {
        let mut found = self.odd.clone();
        for n in KEYS {
            let (got, wanted) = (self.served.get(&n).cloned().flatten(), held.get(&n));
            if got.as_ref() != wanted {
                found.push(format!("object {n}: served {got:?}, held {wanted:?}"));
            }
        }
        found
    }

    fn served_set(&self) -> Held {
        (self.served.iter())
            .filter_map(|(n, bytes)| bytes.clone().map(|bytes| (*n, bytes)))
            .collect()
    }

    fn probed(&self, label: &str) -> u64 {
        self.probes.get(label).copied().unwrap_or(0)
    }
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
            flush_ns: plan.flush_ns,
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
    if plan.rolling {
        duties = duties.rolling(super::roll_tests::deadline(), 0);
    }
    if plan.request.is_some() {
        duties = duties.requesting(super::transfer_tests::key(), super::roll_tests::deadline());
    }
    (duties.period_only, duties.margin_only) = (plan.periodic, true);
    duties.linked(Linked {
        link,
        run: (plan.incarnation).map_or(crate::host::link::tests::run(42), |of| (42, of)),
        status_us: VIEW_US,
        recovery: Some(RecoveryStatus::NO_ATTEMPT),
        ended: plan.label,
    })
}

struct Mutations<'w> {
    filling: Filling<'w>,
    target: Option<(u8, Vec<u8>)>,
    here: BTreeSet<u8>,
    ended: bool,
    cover: bool,
    covered: u16,
    covers: Vec<u8>,
    fills: [u64; 2],
    removals: [u64; 2],
    refusals: BTreeMap<String, u64>,
    states: Vec<(u64, Held)>,
}

impl<'w> Mutations<'w> {
    fn new() -> Self {
        Self {
            filling: None,
            target: None,
            here: BTreeSet::new(),
            ended: false,
            cover: false,
            covered: 0,
            covers: Vec::new(),
            fills: [0; 2],
            removals: [0; 2],
            refusals: BTreeMap::new(),
            states: Vec::new(),
        }
    }

    fn phase(&self) -> &'static str {
        if self.ended { "ended" } else { "live" }
    }

    fn refused(&mut self, label: String) {
        let label = format!("{} {label}", self.phase());
        *self.refusals.entry(label).or_default() += 1;
        self.target = None;
    }

    fn applied(&mut self, storage: &Storage<TestPlatform>, held: &Held) {
        let last = storage.with_suffix(|log| log.last_block());
        self.states.push((last.unwrap_or(u64::MAX), held.clone()));
        self.target = None;
    }

    fn step(
        &mut self,
        owner: &mut TestOwner<'w>,
        storage: &'w Storage<TestPlatform>,
        (held, choices): (&mut Held, &mut Choices),
        (serial, probed): (u64, Option<u8>),
    ) {
        let keys: Vec<u8> = KEYS.collect();
        if self.target.is_none() && agenda_active() {
            match take_agenda() {
                Some(n) => self.target = Some((n, body(n, serial))),
                None => return,
            }
        }
        if self.target.is_none() {
            let drawn = choices.next(keys.len() as u64) as usize;
            let covered = |n: &u8| self.covered & (1 << *n) != 0;
            let free = |n: &u8| Some(*n) != probed && !self.covers.contains(n) && !covered(n);
            let Some(n) = (0..keys.len())
                .map(|step| keys[(drawn + step) % keys.len()])
                .find(free)
            else {
                return;
            };
            self.target = Some((n, body(n, serial)));
        }
        let Some((n, payload)) = self.target.clone() else {
            return;
        };
        let phase = usize::from(self.ended);
        match held.entry(n) {
            Entry::Occupied(object) => {
                let mut budget = WorkBudget::new(1 << 20);
                let removed = match self.cover {
                    false => owner.invalidate(&object_key(n), 4, &mut budget).map(Some),
                    true => {
                        let interval = Interval::new(CacheVersion(0), CacheVersion(5))
                            .expect("an ordered interval");
                        owner.invalidate_interval(&object_key(n), interval, 4, &mut budget)
                    }
                };
                match removed {
                    Ok(Some(removal)) if removal.removed.is_some() => {
                        object.remove();
                        self.here.remove(&n);
                        self.removals[phase] += 1;
                        if self.cover {
                            self.covers.push(n);
                        }
                        self.applied(storage, held);
                    }
                    Ok(Some(_)) => self.refused("invalidate removed nothing".to_owned()),
                    Ok(None) => self.refused("invalidate contended".to_owned()),
                    Err(refusal) => self.refused(format!("invalidate {refusal:?}")),
                }
            }
            Entry::Vacant(object) => match fill(owner, storage, &mut self.filling, (n, &payload)) {
                None if self.filling.is_none() => {
                    self.refused("fill begin or reservation".to_owned());
                }
                None => {
                    let failed = (self.filling.as_ref())
                        .is_some_and(|(pending, _)| owner.fill_progress(pending).failed);
                    if failed && let Some((pending, _)) = self.filling.take() {
                        pending.abort();
                        self.refused("fill write failed".to_owned());
                    }
                }
                Some(Ok(())) => {
                    object.insert(payload);
                    self.here.insert(n);
                    self.fills[phase] += 1;
                    self.applied(storage, held);
                }
                Some(Err(refusal)) => self.refused(format!("fill {refusal:?}")),
            },
        }
    }
}

type Probed = (u8, Result<Option<Vec<u8>>, String>);

fn judged(
    phase: &str,
    held: &Held,
    here: &BTreeSet<u8>,
    (n, got): &Probed,
) -> (String, Option<String>) {
    let wanted = held.get(n);
    let origin = match (wanted, here.contains(n)) {
        (None, _) => "absent",
        (Some(_), true) => "filled",
        (Some(_), false) => "restored",
    };
    let refusing = matches!(phase, "ended" | "withdrawn" | "drained");
    let unserved = |ending: &str| {
        let mark = format!("object {n}: the {phase} GET ended {ending}, held {wanted:?}");
        (wanted.is_some() && !refusing).then_some(mark)
    };
    let (outcome, mark) = match got {
        Ok(Some(bytes)) if Some(bytes) == wanted => ("hit".to_owned(), None),
        Ok(Some(bytes)) => {
            let mark = format!("object {n} served {bytes:?}, held {wanted:?}");
            ("off the ledger".to_owned(), Some(mark))
        }
        Ok(None) => ("miss".to_owned(), unserved("in a miss")),
        Err(other) => (other.clone(), unserved(other)),
    };
    (format!("{phase} {origin} {outcome}"), mark)
}

fn pass_of(duties: &CaptureDuties<'_>) -> &'static str {
    match duties.capture.as_ref().map(|capture| &capture.pass) {
        None | Some(Pass::Idle) => "idle",
        Some(Pass::Walking { .. }) => "walking",
        Some(Pass::Walked { .. }) => "walked",
        Some(Pass::Encoding { .. }) => "encoding",
        Some(Pass::Writing { .. }) => "writing",
        Some(Pass::Proving { .. }) => "proving",
        Some(Pass::Publishing { .. }) => "publishing",
        Some(Pass::Finishing { .. }) => "finishing",
    }
}

fn tenure(
    identity: Identity,
    (volume, registry): ((Shared, Media), Control),
    (held, choices): (&mut Held, &mut Choices),
    plan: Plan,
) -> Ran {
    let before = shard_record(&volume.0);
    staged_restart_as(identity, (volume, registry), |mut stage| {
        let link: &'static Link = Box::leak(Box::default());
        let mut duties = duties_of(&stage, plan, identity, link);
        let storage = stage.storage;
        let (store, media) = (stage.store.clone(), stage.media.clone());
        let requests = stage.store.clone();
        let keys: Vec<u8> = KEYS.collect();
        let (mut served, mut odd) = (Served::new(), Vec::new());
        let mut pending: Option<(u8, RequestId, Vec<u8>)> = None;
        let mut probing: Option<(u8, RequestId, Vec<u8>)> = None;
        let (checks_done, ended, cut_now) = (Cell::new(false), Cell::new(false), Cell::new(false));
        let (durable_now, turn_now) = (Cell::new(0_u64), Cell::new(0_u64));
        let (probe_key, target_key) = (Cell::new(None::<u8>), Cell::new(None::<u8>));
        let probe_done: RefCell<Vec<Probed>> = RefCell::new(Vec::new());
        let rebased: RefCell<Option<Held>> = RefCell::new(None);
        let mut probe_next = 0_usize;
        let (mut failed, mut first_failed, mut fault_unit) = (0_u64, None, None);
        let (failing, mut sooner_behind) = (Cell::new(false), 0_u64);
        let store_sent = Cell::new(false);
        let mut writes = BTreeMap::new();
        let mut left = None;
        let mut mutations = Mutations::new();
        mutations.cover = plan.cover;
        mutations.covered = plan.covered;
        let control: SimControl = stage.rounds.control.clone();
        let warm = (stage.owner.as_ref()).is_some_and(TestOwner::warm_committed);
        let risen_writes = control.accepted(Operation::Write);
        let rose = stage.owner.as_ref().map(TestOwner::authority_state);
        let (mut probes, mut marks) = (BTreeMap::new(), Vec::new());
        let mut last = String::new();
        let (mut entries, mut statuses) = (Vec::new(), Vec::new());
        let (mut roll_due, mut roll_active, mut planted) = (None, false, false);
        let (mut ended_at, mut exit_turn) = (None, None);
        let (mut behind_end, mut writes_at_end, mut covers_acked) = (0_u64, 0_usize, 0_usize);
        let (mut pass_at_end, mut named_at_end) = (None, None);
        let (mut turn, mut serial) = (0_u64, 0_u64);
        let (ending, _) = stage.serve_until(
            |rounds, _, stop| {
                let capture = rounds.control.capture();
                for event in &capture.events {
                    let Captured::Submitted {
                        token,
                        operation: Operation::Write,
                        device,
                        ..
                    } = *event
                    else {
                        continue;
                    };
                    let class = class_of(device.start());
                    *writes.entry(class).or_insert(0_u64) += 1;
                    let at = turn_now.get();
                    note_device(at, class);
                    let Some(fault) = (plan.fault)
                        .filter(|fault| fault.class == class && at >= fault.from)
                    else {
                        continue;
                    };
                    let unit = device.start() / IO_UNIT as u64;
                    let due = match fault.span {
                        Span::Block { results } => {
                            *fault_unit.get_or_insert(unit) == unit && failed < results
                        }
                        Span::Burst { turns } => at < fault.from + turns,
                    };
                    let status = Fault::Status(fault.status);
                    if due && rounds.control.try_fault(token, status).is_ok() {
                        failed += 1;
                        first_failed.get_or_insert(at);
                        failing.set(true);
                        if let Some(shot) = fault.store
                            && !store_sent.replace(true)
                        {
                            let received = requests.0.borrow().received();
                            let at = received.saturating_add(shot.at);
                            let mut store = requests.0.borrow_mut();
                            store.arm_at = Some((at, shot.arm));
                            if matches!(shot.arm, Arm::Hold) && shot.release_after > 0 {
                                store.release_at = Some(at.saturating_add(shot.release_after));
                            }
                        }
                    }
                }
                rounds.control.clear_capture();
                let active = rounds.client.borrow().state() == SessionState::Active;
                if !checks_done.get() {
                    if active && pending.is_none() && served.len() + odd.len() < keys.len() {
                        let n = keys[served.len() + odd.len()];
                        pending = Some((n, rounds.get(n), Vec::new()));
                    }
                    if let Some((n, id, bytes)) = pending.as_mut()
                        && let Some(outcome) = rounds.fetched(*id, bytes)
                    {
                        match outcome {
                            Fetched::Complete => {
                                served.insert(*n, Some(std::mem::take(bytes)));
                            }
                            Fetched::Missing if bytes.is_empty() => {
                                served.insert(*n, None);
                            }
                            other => odd.push(format!("object {n}: the GET ended {other:?}")),
                        }
                        pending = None;
                        checks_done.set(served.len() + odd.len() == keys.len());
                        if checks_done.get() && plan.rebase {
                            let shown = served.iter().filter_map(|(n, bytes)| Some((*n, bytes.clone()?)));
                            rebased.replace(Some(shown.collect::<Held>()));
                        }
                    }
                } else if !ended.get() {
                    if active && probing.is_none() && probe_key.get().is_none() {
                        if Some(keys[probe_next % keys.len()]) == target_key.get() {
                            probe_next += 1;
                        }
                        let n = keys[probe_next % keys.len()];
                        probe_next += 1;
                        if let Ok(id) = rounds.try_get(n) {
                            probe_key.set(Some(n));
                            probing = Some((n, id, Vec::new()));
                        }
                    }
                    if let Some((n, id, bytes)) = probing.as_mut()
                        && let Some(outcome) = rounds.fetched(*id, bytes)
                    {
                        let got = match outcome {
                            Fetched::Complete => Ok(Some(std::mem::take(bytes))),
                            Fetched::Missing if bytes.is_empty() => Ok(None),
                            other => Err(format!("{other:?}")),
                        };
                        probe_done.borrow_mut().push((*n, got));
                        probing = None;
                    }
                }
                if let Some((_, seed)) = plan.cut
                    && cut_now.get()
                    && left.is_none()
                {
                    let _ = rounds.control.cut(seed);
                    left = Some(Left {
                        store: copied_store(&store),
                        media: copied_media(&media),
                        durable: durable_now.get(),
                    });
                    ended.set(true);
                }
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                note_step(turn_now.get(), requests.0.borrow().received());
                if let Some(shown) = rebased.take() {
                    *held = shown;
                }
                let phase = match (mutations.ended, owner.authority_state()) {
                    (true, _) => "ended",
                    (false, State::Serving) => "live",
                    (false, _) => "withdrawn",
                };
                for probed in probe_done.borrow_mut().drain(..) {
                    let (label, mark) = judged(phase, held, &mutations.here, &probed);
                    marks.extend(mark.map(|mark| format!("t{turn}: {mark}")));
                    *probes.entry(label).or_insert(0_u64) += 1;
                    probe_key.set(None);
                }
                let failed = owner.volume_metadata_outcome() == MetadataOutcome::MetadataFailed;
                if failed && checks_done.get() {
                    behind_end += u64::from(ended_at.is_some());
                }
                if failed && checks_done.get() && ended_at.is_none() {
                    ended_at = Some(turn);
                    mutations.ended = true;
                    pass_at_end = Some(pass_of(&duties));
                    named_at_end = Some((shard_record(&requests), published(&duties)));
                    writes_at_end = control.accepted(Operation::Write);
                    match plan.meeting {
                        Some(Meeting::Gone) => control.set_gone(),
                        Some(Meeting::Withdraws(cause)) => {
                            owner.authority_event(Event::Withdraw(cause), now);
                        }
                        Some(Meeting::Closes) => {
                            owner.authority_event(Event::Close, now);
                        }
                        None => {}
                    }
                }
                let (early, at) = (now < duties.step_at, duties.step_at);
                let exit = duties.turn(owner, now);
                sooner_behind += u64::from(failing.get() && early && duties.step_at != at);
                tick_fills(storage, now);
                if let Some(status) = link.status.take() {
                    entries.extend(status.entry);
                    statuses.push(status);
                }
                if owner.held_invalidations() == 0 {
                    covers_acked = mutations.covers.len();
                }
                let log = storage.with_suffix(|log| {
                    let open = log.handoff_due(u64::MAX);
                    (open, log.head(), log.durable(), log.bound(), log.idle())
                });
                let outcome = owner.volume_metadata_outcome();
                let state = format!(
                    "metadata {outcome:?} readiness {:?} authority {:?} lost {} open {:?} roll_due {} \
                     roll_active {} log {:?}",
                    owner.readiness(),
                    owner.authority_state(),
                    owner.lost(),
                    duties.open,
                    duties.roll_due(),
                    duties.roll_active(),
                    log.as_ref().map(|log| (log.0, log.1, log.2, log.3)).ok()
                );
                last = state;
                if duties.roll_due() {
                    roll_due.get_or_insert(turn);
                }
                roll_active |= duties.roll_active();
                if let Ok(log) = log.as_ref() {
                    durable_now.set(log.2);
                }
                if !checks_done.get() || ended.get() || exit.is_some() {
                    if exit.is_some() {
                        exit_turn.get_or_insert(turn);
                    }
                    return exit;
                }
                turn += 1;
                turn_now.set(turn);
                if let Some((trigger, at)) = plan.request
                    && turn >= at
                    && !planted
                {
                    let record = shard_record(&requests);
                    let kind = match (trigger, record.standby) {
                        (Trigger::Transfer, Some(target)) => Some(Kind::Transfer { target }),
                        (Trigger::Transfer, None) => None,
                        _ => Some(Kind::Restart),
                    };
                    if let Some(kind) = kind {
                        duties.deliver(&super::transfer_tests::sealed(&record, kind, 1));
                        planted = true;
                    }
                }
                if plan.cut.is_some_and(|(at, _)| turn == at) {
                    cut_now.set(true);
                } else if turn <= plan.mutating_turns {
                    serial += 1;
                    for _ in 0..plan.removes {
                        let _refused = storage.probe_append(super::capture::nanos(now));
                    }
                    let ledger = (&mut *held, &mut *choices);
                    mutations.step(owner, storage, ledger, (serial, probe_key.get()));
                    target_key.set(mutations.target.as_ref().map(|target| target.0));
                } else {
                    let idle = log.map(|log| log.4).unwrap_or(false);
                    ended.set(idle || turn > plan.mutating_turns + 400);
                }
                exit
            },
        );
        for probed in probe_done.borrow_mut().drain(..) {
            let (label, mark) = judged("drained", held, &mutations.here, &probed);
            marks.extend(mark.map(|mark| format!("teardown: {mark}")));
            *probes.entry(label).or_insert(0_u64) += 1;
        }
        if probing.is_some() {
            *probes.entry("unanswered".to_owned()).or_insert(0_u64) += 1;
        }
        let accepted = control.accepted(Operation::Write);
        assert!(
            ending.exit != Exit::Rerun(Rerun::Metadata)
                || left.is_some()
                || ending.teardown.is_ok(),
            "the rerun's teardown kept its owner"
        );
        Ran {
            exit: ending.exit,
            exit_turn,
            turns: turn,
            torn_down: ending.teardown.is_ok(),
            warm,
            risen_writes,
            rose,
            served,
            odd,
            fills: mutations.fills,
            removals: mutations.removals,
            refusals: mutations.refusals,
            probes,
            marks,
            states: mutations.states,
            covers: mutations.covers,
            covers_acked,
            publications: published(&duties),
            roll_due,
            roll_active,
            planted,
            state: last,
            entries,
            statuses,
            ending: duties.ending_status(),
            ended_at,
            behind_end,
            writes_behind_end: (ended_at.map_or(0, |_| accepted - writes_at_end)) as u64,
            pass_at_end,
            named_at_end,
            failed,
            first_failed,
            sooner_behind,
            writes,
            durable: durable_now.get(),
            before,
            after: shard_record(&stage.store),
            left,
        }
    })
}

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
                Ok(count) => Some((id.as_str(), count)),
                Err(_) => Some((id.as_str(), usize::MAX)),
            }
        })
        .collect()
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

    fn run(&mut self, identity: Identity, plan: Plan) -> Ran {
        let kept = (self.volume.0.clone(), self.volume.1.clone());
        let registry = self.registry.clone();
        let ledger = (&mut self.held, &mut self.choices);
        inline(|| tenure(identity, (kept, registry), ledger, plan))
    }

    fn restart(
        &mut self,
        identity: Identity,
        (behind, durable_end): (&Ran, u64),
        warm: &Held,
    ) -> Result<(Ran, [usize; 3]), String> {
        let plan = Plan {
            label: Some(Ended::from(&behind.exit)),
            ..Plan::of(NEVER, true, 0)
        };
        let again = self.run(identity, plan);
        let kept = prefix_behind((behind, durable_end), warm, &again)?;
        self.held = again.served_set();
        Ok((again, kept))
    }
}

fn prefix_behind(
    (behind, durable_end): (&Ran, u64),
    warm: &Held,
    again: &Ran,
) -> Result<[usize; 3], String> {
    let durable = (behind.states.iter())
        .filter(|(head, _)| *head < durable_end)
        .count();
    let uncovered = |held: &Held| -> Held {
        (held.iter())
            .filter(|(n, _)| !behind.covers.contains(n))
            .map(|(n, bytes)| (*n, bytes.clone()))
            .collect()
    };
    let later = behind.states.iter().map(|(_, held)| held);
    let states: Vec<&Held> = std::iter::once(warm).chain(later).collect();
    let served = again.served_set();
    let shown = uncovered(&served);
    let whole = again.odd.is_empty() && again.served.len() == 12;
    let (acknowledged, pending) = behind.covers.split_at(behind.covers_acked);
    let lost: Vec<u8> = (acknowledged.iter())
        .filter(|n| served.contains_key(n))
        .copied()
        .collect();
    let fits = |state: &Held| {
        let held = |n: &u8| {
            let got = served.get(n);
            got.is_none() || got == state.get(n)
        };
        uncovered(state) == shown && pending.iter().all(held)
    };
    match (durable..states.len()).find(|&prefix| fits(states[prefix])) {
        Some(prefix) if whole && again.warm && lost.is_empty() => {
            Ok([durable, prefix, behind.states.len()])
        }
        _ => Err(format!(
            "{durable} durable of {}, served {served:?}, {:?}, exit {:?}, warm {}, served behind an \
             acknowledged covered INVALIDATE {lost:?}, covered with no acknowledgment {pending:?}",
            behind.states.len(),
            again.odd,
            again.exit,
            again.warm
        )),
    }
}

struct Noted {
    device: Vec<(u64, Class)>,
    /// Each owner step records `(turn, store writes already received)`.
    steps: Vec<(u64, u64)>,
}

thread_local! {
    static NOTED: RefCell<Option<Noted>> = const { RefCell::new(None) };
    static AGENDA: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

fn agenda_active() -> bool {
    AGENDA.with(|agenda| agenda.borrow().is_some())
}

fn take_agenda() -> Option<u8> {
    AGENDA.with(|agenda| {
        let mut agenda = agenda.borrow_mut();
        let keys = agenda.as_mut()?;
        if keys.is_empty() {
            return None;
        }
        Some(keys.remove(0))
    })
}

fn note_device(turn: u64, class: Class) {
    NOTED.with(|noted| {
        if let Some(noted) = noted.borrow_mut().as_mut() {
            noted.device.push((turn, class));
        }
    });
}

fn note_step(turn: u64, received: u64) {
    NOTED.with(|noted| {
        if let Some(noted) = noted.borrow_mut().as_mut() {
            noted.steps.push((turn, received));
        }
    });
}

const ROLLS: Plan = Plan::of(NEVER, true, 3_000);

const NONE: [String; 0] = [];

fn failing_journal(results: u64) -> Plan {
    ROLLS.failing(Class::Journal, 5, Span::Block { results })
}

fn refused_behind_the_end(ran: &Ran) -> u64 {
    (ran.refusals.iter())
        .filter(|(label, _)| label.starts_with("ended"))
        .map(|(_, count)| count)
        .sum()
}

fn metadata_of(status: Option<&Status>) -> Option<(Phase, Option<Metadata>, Option<Readiness>)> {
    let status = status?;
    let entry = status.entry?;
    Some((status.phase, entry.metadata, entry.readiness))
}

const FAILED: (Phase, Option<Metadata>, Option<Readiness>) = (
    Phase::Serving,
    Some(Metadata::MetadataFailed),
    Some(Readiness::Withheld),
);

#[test]
fn a_get_of_a_held_key_that_misses_or_fails_is_a_mark_outside_the_phases_that_may_refuse_it() {
    let held = Held::from([(1, body(1, 3))]);
    let here = BTreeSet::from([1]);
    for phase in ["live", "ended", "withdrawn", "drained"] {
        let marked = phase == "live";
        let unserved = [(Ok(None), "miss"), (Err("Failed".to_owned()), "Failed")];
        for (got, ending) in unserved {
            let (label, mark) = judged(phase, &held, &here, &(1, got));
            assert_eq!(label, format!("{phase} filled {ending}"));
            assert_eq!(mark.is_some(), marked, "{label}");
        }
        let absent = judged(phase, &held, &here, &(2, Ok(None)));
        assert_eq!(absent, (format!("{phase} absent miss"), None));
        let hit = judged(phase, &held, &here, &(1, Ok(Some(body(1, 3)))));
        assert_eq!(hit, (format!("{phase} filled hit"), None));
        let (label, mark) = judged(phase, &held, &here, &(1, Ok(Some(body(1, 4)))));
        assert_eq!(label, format!("{phase} filled off the ledger"));
        assert!(mark.is_some(), "{label}");
    }
}

#[test]
fn a_key_under_unacknowledged_coverage_restarts_absent_or_at_the_value_of_its_prefix() {
    let mut world = World::seeded(1);
    let warm = world.held.clone();
    let quiet = Plan::of(NEVER, true, 0);
    let n = 1_u8;
    let (kept, refill, planted) = (warm[&n].clone(), body(n, 7), body(n, 99));
    let mut removed = warm.clone();
    removed.remove(&n);
    let mut refilled = removed.clone();
    refilled.insert(n, refill.clone());
    let states = vec![(0, removed.clone()), (1, refilled), (2, removed)];
    let rows = [
        (1, 0, Some(kept.clone()), Err(())),
        (0, 0, Some(planted), Err(())),
        (0, 0, None, Ok([0, 0, 3])),
        (0, 0, Some(kept.clone()), Ok([0, 0, 3])),
        (0, 0, Some(refill), Ok([0, 2, 3])),
        (0, 1, None, Ok([0, 0, 3])),
        (0, 1, Some(kept), Err(())),
    ];
    for (durable_end, covers_acked, shown, judgment) in rows {
        let behind = Ran {
            states: states.clone(),
            covers: vec![n],
            covers_acked,
            ..world.run(Identity::owner(), quiet)
        };
        let mut again = world.run(Identity::owner(), quiet);
        assert_eq!(again.mismatches(&warm), NONE);
        again.served.insert(n, shown.clone());
        let verdict = prefix_behind((&behind, durable_end), &warm, &again).map_err(drop);
        let row = format!("durable end {durable_end}, {covers_acked} acknowledged, {shown:?}");
        assert_eq!(verdict, judgment, "{row}");
    }
}

#[test]
fn a_journal_block_inside_its_retry_budget_persists_and_the_tenure_rolls_as_with_no_fault() {
    let mut clean = World::seeded(1);
    let warm = clean.held.clone();
    let control = clean.run(Identity::owner(), ROLLS);
    assert_eq!(control.exit, Exit::Rerun(Rerun::Planned));
    assert_eq!(control.rose, Some(State::Serving));
    assert!(control.applied() > 20, "{}", control.applied());
    for results in [1_u64, 2] {
        let mut world = World::seeded(1);
        let ran = world.run(Identity::owner(), failing_journal(results));
        assert_eq!(ran.failed, results);
        assert_eq!(ran.ended_at, None, "{results}");
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Planned), "{results}");
        assert!(ran.roll_due.is_some(), "{results}");
        assert_eq!(ran.applied(), control.applied(), "{results}");
        assert_eq!(ran.marks, NONE, "{results}");
        let journal = |ran: &Ran| ran.writes.get(&Class::Journal).copied();
        let written = journal(&control).map(|writes| writes + results);
        assert_eq!(journal(&ran), written, "{results}");
        let (_, kept) = world
            .restart(Identity::owner(), (&ran, ran.durable), &warm)
            .unwrap();
        assert_eq!(
            kept[1], kept[2],
            "{results}: the restart serves every applied mutation"
        );
    }
}

#[test]
fn a_journal_block_past_its_retry_budget_reruns_the_tenure_and_its_restart_serves_again() {
    let mut world = World::seeded(1);
    let warm = world.held.clone();
    let ran = world.run(Identity::owner(), failing_journal(3));
    assert_eq!(ran.mismatches(&warm), NONE);
    assert_eq!((ran.rose, ran.failed), (Some(State::Serving), 3));
    let ended = ran.ended_at.expect("the metadata ended");
    assert_eq!(Some(ended), ran.first_failed.map(|first| first + 2));
    assert_eq!(ran.exit, Exit::Rerun(Rerun::Metadata));
    assert_eq!(
        (ran.behind_end, ran.writes_behind_end),
        (0, 0),
        "the turn that reads the end shows the exit"
    );
    assert_eq!((ran.exit_turn, ran.roll_due), (None, None));
    assert!(ran.torn_down);
    assert!(ran.fills[0] + ran.removals[0] > 0);
    assert_eq!(ran.fills[1] + ran.removals[1], 0);
    assert!(refused_behind_the_end(&ran) <= 1, "{:?}", ran.refusals);
    assert_eq!(ran.marks, NONE);
    let drained = "drained restored hit";
    assert_eq!(
        (ran.probed(drained), ran.probed("unanswered")),
        (1, 0),
        "{:?}",
        ran.probes
    );
    let stands = "metadata MetadataFailed readiness Withheld authority Serving lost false";
    assert!(ran.state.contains(stands), "{}", ran.state);
    assert_eq!(metadata_of(ran.ending.as_ref()), Some(FAILED));
    assert_eq!(ran.statuses.last(), ran.ending.as_ref());
    assert_eq!(firing(&ran.entries), [("write-failed", 1)]);
    assert_eq!(ran.after.checkpoint, ran.before.checkpoint);
    let restarted = world.restart(Identity::owner(), (&ran, ran.durable), &warm);
    let (again, [durable, prefix, applied]) = restarted.unwrap();
    assert_eq!((again.served.len(), again.warm), (12, true));
    assert_eq!(again.before.checkpoint, ran.before.checkpoint);
    let (ending, first) = (ran.ending.expect("an ending status"), again.statuses[0]);
    assert_eq!(
        (first.ended, first.volume, first.shard),
        (Some(Ended::Rerun), ending.volume, ending.shard)
    );
    let readiness = again.entries.last().map(|entry| entry.readiness);
    assert_eq!(readiness, Some(Some(Readiness::Live)));
    assert!(
        durable == prefix && prefix < applied,
        "{durable} {prefix} {applied}"
    );
    let next = world.run(Identity::owner(), ROLLS);
    assert_eq!((next.ended_at, next.marks.len()), (None, 0));
    assert_eq!(next.exit, Exit::Rerun(Rerun::Planned));
    assert!(next.applied() > 20, "{:?}", next.refusals);
    assert!(next.probed("live filled hit") > 0, "{:?}", next.probes);
    assert_eq!(next.after.attempts, ran.before.attempts + 3);
}

#[test]
fn a_burst_of_failed_journal_writes_reruns_the_tenure_once_it_spans_the_retry_budget() {
    for (turns, ends) in [(2_u64, false), (3, true), (4, true), (6, true), (10, true)] {
        let mut world = World::seeded(1);
        let warm = world.held.clone();
        let plan = ROLLS.failing(Class::Journal, 30, Span::Burst { turns });
        let ran = world.run(Identity::owner(), plan);
        assert_eq!(ran.failed, turns.min(3), "{turns}");
        assert_eq!(ran.ended_at.is_some(), ends, "{turns}");
        let exit = match ends {
            true => Exit::Rerun(Rerun::Metadata),
            false => Exit::Rerun(Rerun::Planned),
        };
        assert_eq!(ran.exit, exit, "{turns}");
        assert_eq!((ran.behind_end, ran.marks.len()), (0, 0), "{turns}");
        assert_eq!(ran.fills[1] + ran.removals[1], 0, "{turns}");
        let restarted = world.restart(Identity::owner(), (&ran, ran.durable), &warm);
        let (_, [durable, prefix, applied]) = restarted.unwrap();
        assert_eq!(durable, prefix, "{turns}");
        assert!(
            durable > 0,
            "{turns}: no mutation of the tenure was durable"
        );
        assert_eq!(prefix < applied, ends, "{turns}: {prefix} of {applied}");
    }
}

#[test]
fn a_block_that_fails_past_its_budget_under_a_longer_flush_interval_reruns_the_tenure() {
    for flush_ns in [500_000_u64, 10_000_000] {
        let mut world = World::seeded(1);
        let warm = world.held.clone();
        let plan = Plan {
            flush_ns,
            ..failing_journal(3)
        };
        let ran = world.run(Identity::owner(), plan);
        assert_eq!(ran.failed, 3, "{flush_ns}");
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Metadata), "{flush_ns}");
        assert_eq!((ran.behind_end, ran.marks.len()), (0, 0), "{flush_ns}");
        let restarted = world.restart(Identity::owner(), (&ran, ran.durable), &warm);
        let (_, [durable, prefix, applied]) = restarted.unwrap();
        assert!(
            durable == prefix && prefix < applied,
            "{flush_ns}: {durable} {prefix} {applied}"
        );
    }
}

#[test]
fn a_device_that_fails_every_journal_write_reruns_each_tenure_and_spends_one_attempt_a_restart() {
    let mut world = World::seeded(1);
    let always = Plan {
        rebase: true,
        ..ROLLS.failing(Class::Journal, 1, Span::Burst { turns: 1 << 40 })
    };
    let start = shard_record(&world.volume.0);
    let mut behind: Option<Ran> = None;
    for incarnation in 1..=3_u32 {
        let plan = match incarnation {
            3 => Plan {
                rebase: true,
                ..ROLLS
            },
            _ => always,
        };
        let ran = world.run(Identity::owner(), plan);
        if let Some(ended) = behind.as_ref() {
            let kept = prefix_behind((ended, ended.durable), &ended.served_set(), &ran);
            let [durable, prefix, applied] = kept.unwrap();
            assert!(
                durable == prefix && prefix < applied,
                "{incarnation}: {durable} {prefix} {applied}"
            );
        }
        let exit = match incarnation {
            3 => Exit::Rerun(Rerun::Planned),
            _ => Exit::Rerun(Rerun::Metadata),
        };
        assert_eq!(ran.exit, exit, "{incarnation}");
        assert_eq!(ran.rose, Some(State::Serving), "{incarnation}");
        assert!(ran.torn_down && ran.warm, "{incarnation}");
        assert_eq!((ran.behind_end, ran.marks.len()), (0, 0), "{incarnation}");
        let spent = (ran.before.attempts, ran.after.attempts);
        let counted = start.attempts + incarnation;
        assert_eq!(spent, (counted - 1, counted), "{incarnation}");
        let serving = |status: &Status| status.phase == Phase::Serving;
        assert!(ran.statuses.iter().any(serving), "{incarnation}");
        if incarnation < 3 {
            assert!(ran.turns < 20, "{incarnation}: {}", ran.turns);
            assert_eq!(ran.after.checkpoint, ran.before.checkpoint, "{incarnation}");
        }
        behind = Some(ran);
    }
}

#[test]
fn a_planned_request_whose_drain_meets_the_failed_block_ends_in_the_tenures_rerun() {
    for trigger in [Trigger::Requested, Trigger::Transfer] {
        let plan = Plan {
            request: Some((trigger, 3)),
            ..failing_journal(3)
        };
        let ran = World::seeded(1).run(Identity::owner(), plan);
        assert!(ran.planted && ran.roll_active, "{trigger:?}");
        assert_eq!(ran.marks, NONE, "{trigger:?}");
        assert!(ran.ended_at.is_some(), "{trigger:?}");
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Metadata), "{trigger:?}");
        let status = (ran.entries.last()).and_then(|entry| entry.exit.map(|exit| exit.status));
        let resumed = Some(ExitStatus::Resumed(Resume::Cut));
        assert_eq!(status, resumed, "{trigger:?}");
        let (before, after) = (&ran.before, &ran.after);
        let hosts = (before.owner, before.standby);
        assert_eq!((after.owner, after.standby), hosts, "{trigger:?}");
    }
}

#[test]
fn a_restart_and_a_takeover_behind_the_rerun_open_warm_on_the_durable_prefix() {
    for taken in [false, true] {
        let mut world = World::seeded(1);
        let warm = world.held.clone();
        let plan = Plan {
            mutating_turns: 200,
            ..failing_journal(3)
        };
        let ran = world.run(Identity::owner(), plan);
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Metadata), "{taken}");
        assert_eq!(ran.marks, NONE, "{taken}");
        let identity = match taken {
            true => {
                inline(|| take_over(&world.registry, &world.volume.1, &world.volume.0));
                Identity::standby()
            }
            false => Identity::owner(),
        };
        let (again, [durable, prefix, applied]) =
            world.restart(identity, (&ran, ran.durable), &warm).unwrap();
        assert_eq!((again.served.len(), again.warm), (12, true), "{taken}");
        assert!(
            durable == prefix && prefix < applied,
            "{taken}: {durable} {prefix} {applied}"
        );
        let next = world.run(identity, ROLLS);
        assert_eq!(next.marks, NONE, "{taken}");
        assert_eq!(next.ended_at, None, "{taken}");
        assert!(next.applied() > 10, "{taken}: {:?}", next.refusals);
        assert!(
            next.probed("live filled hit") > 0,
            "{taken}: {:?}",
            next.probes
        );
    }
}

#[test]
fn a_power_cut_around_the_failed_block_leaves_a_restart_that_serves_a_durable_prefix() {
    let (mut cuts, mut behind, mut ended) = (0_u64, 0_u64, 0_u64);
    let mut marks = Vec::new();
    for (at, seed) in (1..=20_u64).flat_map(|at| (1..=12_u64).map(move |seed| (at, seed))) {
        let mut world = World::seeded(1);
        let warm = world.held.clone();
        let plan = Plan {
            cut: Some((at, seed)),
            ..failing_journal(3)
        };
        let cut = world.run(Identity::owner(), plan);
        let Some(left) = cut.left.as_ref() else {
            ended += u64::from(cut.exit == Exit::Rerun(Rerun::Metadata));
            continue;
        };
        cuts += 1;
        behind += u64::from(cut.failed > 0);
        let mut copies = World {
            volume: (left.store.clone(), left.media.clone()),
            held: Held::new(),
            ..World::seeded(1)
        };
        if let Err(mark) = copies.restart(Identity::owner(), (&cut, left.durable), &warm) {
            marks.push(format!("cut at {at} seed {seed}: {mark}"));
        }
    }
    assert_eq!(marks, NONE);
    assert!(ended > 0, "no tenure ended ahead of its cut");
    assert_eq!(
        cuts + ended,
        240,
        "{cuts} cuts, {ended} tenures ended ahead of their cut"
    );
    assert!(
        cuts >= 90 && behind >= 24,
        "{cuts} cuts, {behind} behind a failed write"
    );
}

#[test]
fn a_failed_checkpoint_unit_is_staged_again_and_one_past_its_retries_abandons_the_pass() {
    let capturing = Plan::of(1_000, true, 3_000);
    let abandoned = |ran: &Ran| {
        ran.entries
            .last()
            .and_then(|entry| entry.captures.abandoned)
    };
    let mut clean = World::seeded(1);
    let warm = clean.held.clone();
    let control = clean.run(Identity::owner(), capturing);
    assert!(control.publications > 0);
    assert_eq!(abandoned(&control), Some(0));
    assert_eq!(control.marks, NONE);
    for (results, passes) in [(3_u64, 0_u64), (4, 1)] {
        let mut world = World::seeded(1);
        let plan = capturing.failing(Class::Unit, 1, Span::Block { results });
        let ran = world.run(Identity::owner(), plan);
        assert_eq!(ran.failed, results);
        assert_eq!(ran.marks, NONE, "{results}");
        assert_eq!(abandoned(&ran), Some(passes), "{results}");
        assert_eq!(ran.publications, control.publications - passes, "{results}");
        assert_eq!(ran.ended_at, None, "{results}");
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Planned), "{results}");
        let (_, kept) = world
            .restart(Identity::owner(), (&ran, ran.durable), &warm)
            .unwrap();
        assert_eq!(kept[1], kept[2], "{results}");
    }
}

#[test]
fn a_failed_payload_write_refuses_its_fill_alone() {
    let mut world = World::seeded(1);
    let warm = world.held.clone();
    let plan = ROLLS.failing(Class::Payload, 5, Span::Block { results: 1 });
    let ran = world.run(Identity::owner(), plan);
    assert_eq!(ran.failed, 1);
    assert_eq!(ran.marks, NONE);
    assert_eq!(ran.refusals.get("live fill write failed"), Some(&1));
    assert_eq!(ran.ended_at, None);
    assert_eq!(ran.exit, Exit::Rerun(Rerun::Planned));
    assert!(ran.applied() > 20, "{:?}", ran.refusals);
    let (_, kept) = world
        .restart(Identity::owner(), (&ran, ran.durable), &warm)
        .unwrap();
    assert_eq!(kept[1], kept[2]);
}

fn met(meeting: Meeting) -> Ran {
    let plan = Plan {
        meeting: Some(meeting),
        mutating_turns: 60,
        ..failing_journal(3)
    };
    let ran = World::seeded(1).run(Identity::owner(), plan);
    assert!(ran.ended_at.is_some(), "{meeting:?}");
    assert_eq!(ran.marks, NONE, "{meeting:?}");
    assert!(
        ran.state.contains("metadata MetadataFailed"),
        "{meeting:?}: {}",
        ran.state
    );
    assert_eq!(ran.writes_behind_end, 0, "{meeting:?}");
    ran
}

#[test]
fn a_lost_device_beside_the_ended_metadata_reruns_as_a_controller_event() {
    let ran = met(Meeting::Gone);
    assert!(
        ran.state.contains("authority Serving lost true"),
        "{}",
        ran.state
    );
    assert_eq!(ran.exit, Exit::Rerun(Rerun::ControllerEvent));
    assert_eq!(ran.behind_end, 0);
}

#[test]
fn a_withdrawn_or_closed_authority_beside_the_ended_metadata_keeps_its_own_exit() {
    let rows = [
        (
            Meeting::Withdraws(Cause::Planned),
            Exit::Rerun(Rerun::Planned),
        ),
        (Meeting::Withdraws(Cause::LaterTenure), Exit::Deposed),
        (Meeting::Closes, Exit::Rerun(Rerun::Withdrawn)),
    ];
    for (meeting, exit) in rows {
        let ran = met(meeting);
        assert_eq!(ran.exit, exit, "{meeting:?}");
        assert_eq!(ran.behind_end, 0, "{meeting:?}");
        let closed = matches!(meeting, Meeting::Closes);
        let state = match closed {
            true => "authority Closed",
            false => "authority Withdrawn",
        };
        assert!(ran.state.contains(state), "{meeting:?}: {}", ran.state);
    }
}

#[test]
fn a_withdrawal_that_waits_beside_the_ended_metadata_keeps_the_tenure_polling_with_no_write() {
    let held = met(Meeting::Withdraws(Cause::RecordedHolder));
    assert_eq!(held.exit, Exit::Rerun(Rerun::RecordedHolder));
    assert!(held.behind_end >= 10, "{}", held.behind_end);
    assert!(held.state.contains("authority Withdrawn"), "{}", held.state);
    assert_eq!(held.fills[1] + held.removals[1], 0);
    assert_eq!(refused_behind_the_end(&held), held.behind_end);
    let unheld = met(Meeting::Withdraws(Cause::Unheld));
    assert_eq!(unheld.exit, Exit::Stopped);
    assert!(unheld.behind_end >= 400, "{}", unheld.behind_end);
    assert_eq!(unheld.fills[1] + unheld.removals[1], 0);
}

#[test]
fn a_block_that_fails_past_its_budget_under_a_capture_names_no_partial_checkpoint() {
    let capturing = Plan {
        cover: true,
        periodic: true,
        ..Plan::of(1_000, true, 3_000)
    };
    let mut passes = BTreeMap::<&str, u64>::new();
    let (mut covered, mut given_up) = (0_usize, 0_usize);
    const LAST: u64 = 29;
    let behind = capturing.failing(Class::Journal, LAST + 1, Span::Block { results: 3 });
    let behind = World::seeded(1).run(Identity::owner(), behind);
    assert_eq!(
        (behind.failed, behind.exit),
        (0, Exit::Stopped),
        "premise: the tenure submits its last journal write at turn {LAST}"
    );
    for from in 1..=LAST {
        let mut world = World::seeded(1);
        let warm = world.held.clone();
        let plan = capturing.failing(Class::Journal, from, Span::Block { results: 3 });
        let ran = world.run(Identity::owner(), plan);
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Metadata), "{from}");
        assert_eq!((ran.behind_end, ran.marks.len()), (0, 0), "{from}");
        let pass = ran.pass_at_end.expect("the pass at the end");
        *passes.entry(pass).or_default() += 1;
        let (named, published) = ran.named_at_end.expect("the record at the end");
        assert_eq!(ran.after.checkpoint, named.checkpoint, "{from}: {pass}");
        let adopted = u64::from(pass == "publishing");
        assert_eq!(
            ran.publications,
            published + adopted,
            "{from}: {pass}: the Publish in flight at the end is counted once adopted"
        );
        let restarted = world.restart(Identity::owner(), (&ran, ran.durable), &warm);
        let (again, [durable, prefix, applied]) = restarted.unwrap();
        assert_eq!(again.before.checkpoint, named.checkpoint, "{from}: {pass}");
        assert_eq!(durable, prefix, "{from}: {pass}");
        covered += ran.covers_acked;
        given_up += applied - prefix;
    }
    assert!(
        passes.get("writing").is_some_and(|runs| *runs >= 9),
        "{passes:?}"
    );
    assert!(
        passes.get("publishing").is_some_and(|runs| *runs >= 1),
        "{passes:?}"
    );
    assert!(
        covered >= 50 && given_up >= 50,
        "{covered} covered, {given_up} given up"
    );
}

#[test]
fn a_block_that_fails_past_its_budget_under_a_capture_and_duties_that_step_by_need_names_no_partial_checkpoint()
 {
    for (removes, reached) in [(0, false), (24, true)] {
        let capturing = Plan {
            cover: true,
            step: 16,
            removes,
            ..Plan::of(1_000, true, 3_000)
        };
        let (mut met, mut swept) = (0_u64, 0_u64);
        for from in 1..=40 {
            let mut world = World::seeded(1);
            let warm = world.held.clone();
            let plan = capturing.failing(Class::Journal, from, Span::Block { results: 3 });
            let ran = world.run(Identity::owner(), plan);
            if ran.failed == 0 {
                break;
            }
            swept = from;
            let row = format!("{removes} REMOVEs a turn, from {from}");
            assert_eq!(ran.exit, Exit::Rerun(Rerun::Metadata), "{row}");
            assert_eq!((ran.behind_end, ran.marks.len()), (0, 0), "{row}");
            let pass = ran.pass_at_end.expect("the pass at the end");
            let (named, published) = ran.named_at_end.expect("the record at the end");
            assert_eq!(ran.after.checkpoint, named.checkpoint, "{row}: {pass}");
            let adopted = u64::from(pass == "publishing");
            assert_eq!(ran.publications, published + adopted, "{row}: {pass}");
            let restarted = world.restart(Identity::owner(), (&ran, ran.durable), &warm);
            let (again, [durable, prefix, _]) = restarted.unwrap();
            assert_eq!(again.before.checkpoint, named.checkpoint, "{row}: {pass}");
            assert_eq!(durable, prefix, "{row}: {pass}");
            met += u64::from(ran.sooner_behind > 0);
        }
        assert!(
            swept >= 10,
            "{removes} REMOVEs a turn: the tenure wrote its journal for {swept} turns"
        );
        assert_eq!(
            met >= 1,
            reached,
            "{removes} REMOVEs a turn: a step by need went out behind a failed journal write in {met} of \
             {swept} tenures"
        );
    }
}

struct Risen {
    short: Option<(Exit, Option<MetadataOutcome>)>,
    writes: BTreeMap<Class, u64>,
    failed: u64,
    held: Option<(State, Option<Exit>, Fallback)>,
    after: ShardRecord,
}

fn rise(volume: &(Shared, Media), registry: &Control, failing: Option<Class>) -> Risen {
    struct Unobserved;
    impl Drop for Unobserved {
        fn drop(&mut self) {
            ROUND_START.with(|observer| observer.replace(None));
            REFUSED.with(|observer| observer.replace(None));
        }
    }
    let _unobserved = Unobserved;
    let seen = Rc::new(RefCell::new((BTreeMap::<Class, u64>::new(), 0_u64)));
    let counting = Rc::clone(&seen);
    ROUND_START.with(|observer| {
        observer.replace(Some(Box::new(move |_, control| {
            if failing.is_none() {
                control.set_read_only();
            }
            let capture = control.capture();
            let mut seen = counting.borrow_mut();
            for event in &capture.events {
                let Captured::Submitted {
                    token,
                    operation: Operation::Write,
                    device,
                    ..
                } = *event
                else {
                    continue;
                };
                let class = class_of(device.start());
                *seen.0.entry(class).or_insert(0) += 1;
                let status = Fault::Status(DeviceStatus::Kernel(-5));
                if Some(class) == failing && control.try_fault(token, status).is_ok() {
                    seen.1 += 1;
                }
            }
            control.clear_capture();
        })));
    });
    let held = Rc::new(RefCell::new(None));
    let (slot, falling) = (Rc::clone(&held), volume.0.clone());
    REFUSED.with(|observer| {
        observer.replace(Some(Box::new(move |unbrought, given| {
            let Custody::Owner(owner) = &unbrought.custody else {
                return;
            };
            let (state, named) = (owner.authority_state(), ended(owner));
            let mut client = crate::storage::store_tests::client(&falling);
            let mut status = RecoveryStatus::NO_ATTEMPT;
            let gate = HostGate::qualified();
            let fell = fall_back(&gate, unbrought, &mut client, given, &mut status);
            slot.replace(Some((state, named, fell)));
        })));
    });
    let over = (volume.0.clone(), volume.1.clone());
    let short = staged_reading_on(over, registry.clone(), TRUSTED, |staged| staged.err());
    let (writes, failed) = seen.take();
    Risen {
        short,
        writes,
        failed,
        held: held.take(),
        after: shard_record(&volume.0),
    }
}

fn cold_volume(registry: &Control) -> (Shared, Media) {
    let (store, media, _) = warm_volume_with(true);
    let volume = (store, media);
    let dropped = rise(&volume, registry, Some(Class::Payload));
    assert!(
        matches!(dropped.held, Some((_, _, Fallback::Dropped(_)))),
        "{:?}",
        dropped.short
    );
    assert_eq!(dropped.after.checkpoint, None);
    volume
}

#[test]
fn a_warm_bring_up_behind_failing_journal_writes_reaches_live_with_no_write() {
    let (volume, registry) = (warm_volume_certified(0), own_holds());
    let start = shard_record(&volume.0);
    for incarnation in 1..=2_u32 {
        let risen = rise(&volume, &registry, Some(Class::Journal));
        assert_eq!(risen.short, None, "{incarnation}");
        assert_eq!(risen.writes, BTreeMap::new(), "{incarnation}");
        assert_eq!(risen.after.attempts, start.attempts + incarnation);
        assert_eq!(risen.after.checkpoint, start.checkpoint, "{incarnation}");
    }
}

#[test]
fn a_cold_bring_up_whose_root_writes_fail_past_the_budget_holds_and_spends_one_attempt() {
    let registry = own_holds();
    let volume = cold_volume(&registry);
    let start = shard_record(&volume.0);
    let opens = rise(
        &(copied_store(&volume.0), copied_media(&volume.1)),
        &registry,
        Some(Class::Journal),
    );
    assert_eq!(opens.short, None);
    assert_eq!(opens.writes, BTreeMap::from([(Class::Root, 2)]));
    let (mut attempts, media) = (start.attempts, volume.1.borrow().clone());
    for failing in [Some(Class::Root), Some(Class::Root), None] {
        let risen = rise(&volume, &registry, failing);
        attempts += 1;
        let row = format!("failing {failing:?}, attempt {attempts}");
        assert_eq!(risen.after.attempts, attempts, "{row}");
        let held = Exit::Held {
            recovery: Target::of(&risen.after),
        };
        let short = Some((held, Some(MetadataOutcome::MetadataFailed)));
        assert_eq!(risen.short, short, "{row}");
        assert_eq!(risen.writes, BTreeMap::from([(Class::Root, 3)]), "{row}");
        let faulted = failing.map_or(0, |_| 3);
        assert_eq!(risen.failed, faulted, "{row}");
        let rerun = Some(Exit::Rerun(Rerun::Metadata));
        let seen = Some((State::Recovering, rerun, Fallback::Kept));
        assert_eq!(risen.held, seen, "{row}");
    }
    assert!(
        *volume.1.borrow() == media,
        "a refused root write moved a byte of the medium"
    );
}

#[test]
fn the_supervisor_starts_the_next_incarnation_one_first_backoff_behind_each_rerun_tenure() {
    const S: u64 = 1_000_000;
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 12 * S,
        start_us: 40 * S,
        tries: PUBLISH_TRIES,
    };
    let mut core = Core::new(Policy::new(terms, None).unwrap(), None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    let mut world = World::seeded(1);
    let always = ROLLS.failing(Class::Journal, 1, Span::Burst { turns: 1 << 40 });
    let (mut now, mut label) = (5 * S, None);
    for restart in 0..3 {
        let started = core.step(Supervised::Tick { now_us: now });
        let Some(Output::Start {
            incarnation, ended, ..
        }) = started
        else {
            panic!("{restart}: the tick at the backoff's end answered {started:?}");
        };
        assert_eq!(ended, label, "{restart}");
        let plan = Plan {
            label: ended,
            incarnation: Some(incarnation),
            ..always
        };
        let ran = world.run(Identity::owner(), plan);
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Metadata), "{restart}");
        for status in &ran.statuses {
            assert_eq!(
                (status.incarnation, status.ended),
                (incarnation, label),
                "{restart}"
            );
            let _ = core.step(Supervised::status(status));
        }
        now += S / 2;
        label = Some(Ended::from(&ran.exit));
        let wake = Some(Output::Wake {
            at_us: now + BACKOFF_US,
        });
        assert_eq!(keeper.end(&mut core, incarnation, now, label, None), wake);
        assert_eq!((core.streak(), core.ended()), (0, label), "{restart}");
        now += BACKOFF_US;
        let early = core.step(Supervised::Tick { now_us: now - 1 });
        assert_eq!(early, wake, "{restart}");
    }
    assert_eq!(label, Some(Ended::Rerun));
    let held = Some(Ended::Held);
    for backoff in [1, 2, 4, 8, 8].map(|seconds| seconds * S) {
        let started = core.step(Supervised::Tick { now_us: now });
        let Some(Output::Start { incarnation, .. }) = started else {
            panic!("the tick at the backoff's end answered {started:?}");
        };
        let _ = core.step(Supervised::Status {
            incarnation,
            served: false,
        });
        now += S / 2;
        let wake = Some(Output::Wake {
            at_us: now + backoff,
        });
        assert_eq!(keeper.end(&mut core, incarnation, now, held, None), wake);
        now += backoff;
    }
}

struct ReadOnly;

impl ReadOnly {
    fn planted() -> Self {
        ROUND_START.with(|observer| {
            observer.replace(Some(Box::new(|_, control| control.set_read_only())));
        });
        Self
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        ROUND_START.with(|observer| observer.replace(None));
    }
}

#[test]
fn a_disk_that_refuses_every_write_serves_its_pool_through_each_restart_and_ends_no_tenure_on_a_failed_block_at_the_journal_s_bound()
 {
    let capturing = Plan {
        cover: true,
        rebase: true,
        ..Plan::of(1_000, false, 3_000)
    };
    let (mut purges, mut hits, mut refused_fills, mut refused_removals) =
        (0_usize, 0_u64, 0_u64, 0_u64);
    let mut classes = BTreeSet::new();
    let rows = [false, true]
        .into_iter()
        .flat_map(|rolling| (1..=4_u64).map(move |seed| (rolling, seed)));
    for (rolling, seed) in rows {
        let mut world = World::seeded(seed);
        let media = world.volume.1.borrow().clone();
        let start = shard_record(&world.volume.0);
        let _refusing = ReadOnly::planted();
        let settled = match rolling {
            true => Exit::Rerun(Rerun::Planned),
            false => Exit::Stopped,
        };
        let mut covered = 0_u16;
        let mut behind: Option<Ran> = None;
        for incarnation in 1..=5_u32 {
            let row = format!("rolling {rolling}, seed {seed}, incarnation {incarnation}");
            let plan = Plan {
                rolling,
                covered,
                ..capturing
            };
            let ran = world.run(Identity::owner(), plan);
            assert_eq!(
                (ran.warm, ran.rose, ran.risen_writes),
                (true, Some(State::Serving), 0),
                "{row}"
            );
            assert_eq!((&ran.odd, &ran.marks), (&Vec::new(), &Vec::new()), "{row}");
            let opened = ran.served_set();
            let owed = match behind.as_ref() {
                None => warm_objects(),
                Some(ended) => {
                    let (acknowledged, pending) = ended.covers.split_at(ended.covers_acked);
                    let mut owed = ended.served_set();
                    owed.retain(|n, bytes| {
                        let shown = opened.get(n) == Some(&*bytes);
                        !acknowledged.contains(n) && (shown || !pending.contains(n))
                    });
                    owed
                }
            };
            assert_eq!(opened, owed, "{row}");
            assert_eq!((ran.fills, ran.publications), ([0, 0], 0), "{row}");
            assert_eq!(ran.after.checkpoint, start.checkpoint, "{row}");
            assert_eq!(ran.after.attempts, start.attempts + incarnation, "{row}");
            if incarnation <= 2 {
                assert_eq!(ran.exit, Exit::Rerun(Rerun::Metadata), "{row}");
                assert_eq!(ran.writes.get(&Class::Journal), Some(&3), "{row}");
            } else {
                assert_eq!((&ran.exit, ran.ended_at), (&settled, None), "{row}");
                assert_eq!(ran.writes.get(&Class::Journal), None, "{row}");
                assert_eq!(ran.removals, [0, 0], "{row}");
                assert!(ran.state.contains("roll_due true"), "{row}: {}", ran.state);
            }
            if incarnation > 2 && !rolling {
                assert!(ran.turns > 3_000, "{row}: {}", ran.turns);
                let tickets = [
                    ("handoff-due", 1),
                    ("publication-stuck", 1),
                    ("replacement-refused", 1),
                ];
                let mut fired = firing(&ran.entries);
                let failed = fired.iter().position(|(id, _)| *id == "write-failed");
                let failed = failed.map(|at| fired.remove(at));
                assert!(failed.is_some_and(|(_, count)| count >= 1), "{row}");
                assert_eq!(fired, tickets, "{row}");
                let last = ran.entries.last().expect("an entry of the tenure");
                assert!(last.write_errors > Some(0), "{row}");
                let due = (last.roll_due, last.publication_due);
                assert_eq!(due, (Some(true), Some(true)), "{row}");
                assert_eq!(last.captures.abandoned, Some(2), "{row}");
                assert!(last.captures.refused > Some(0), "{row}");
                assert_eq!(last.suffix.blocks, Gauge::Unavailable, "{row}");
                let stands = (Some(Metadata::Open), Some(Readiness::Live));
                assert_eq!((last.metadata, last.readiness), stands, "{row}");
            }
            let refused = |label: &str| ran.refusals.get(label).copied().unwrap_or(0);
            refused_fills += refused("live fill write failed");
            refused_removals += refused("live invalidate History");
            hits += ran.probed("live restored hit");
            classes.extend(ran.writes.keys().copied());
            purges += ran.covers_acked;
            for n in &ran.covers {
                covered |= 1 << *n;
            }
            behind = Some(ran);
        }
        assert!(
            *world.volume.1.borrow() == media,
            "rolling {rolling}, seed {seed}: a write moved a byte of the medium"
        );
    }
    assert_eq!(
        classes,
        BTreeSet::from([Class::Unit, Class::Journal, Class::Payload])
    );
    assert!(
        purges >= 8 && hits >= 100 && refused_fills >= 1_000 && refused_removals >= 100,
        "{purges} acknowledged purges, {hits} hits, {refused_fills} refused fills, \
         {refused_removals} removals refused at the bound"
    );
}

fn beside(class: Class, arm: Arm) -> Plan {
    shot(class, 5, arm, 1, 0)
}

fn shot(class: Class, from: u64, arm: Arm, at: u64, release_after: u64) -> Plan {
    Plan {
        fault: Some(Faulting {
            class,
            from,
            span: Span::Block { results: 1 },
            status: DeviceStatus::Kernel(-5),
            store: Some(StoreShot {
                arm,
                at,
                release_after,
            }),
        }),
        ..ROLLS
    }
}

fn one_beside(class: Class, arm: Arm) -> Result<(), String> {
    let mut world = World::seeded(1);
    let warm = world.held.clone();
    let ran = world.run(Identity::owner(), beside(class, arm));
    if ran.failed != 1 {
        return Err(format!(
            "{class:?} {arm:?}: the device write failed {} times",
            ran.failed
        ));
    }
    if !ran.marks.is_empty() {
        return Err(format!("{class:?} {arm:?}: {:?}", ran.marks));
    }
    let met = !world.volume.0.0.borrow().drained.is_empty();
    if matches!(arm, Arm::Delay | Arm::Duplicate) && !met {
        return Err(format!(
            "{class:?} {arm:?}: the unknown write never met a later request"
        ));
    }
    let (_, kept) = world
        .restart(Identity::owner(), (&ran, ran.durable), &warm)
        .map_err(|failure| format!("{class:?} {arm:?}: {failure}"))?;
    if kept[1] != kept[2] {
        return Err(format!(
            "{class:?} {arm:?}: the restart serves prefix {} of the acknowledged ledger {}",
            kept[1], kept[2]
        ));
    }
    Ok(())
}

#[test]
fn a_late_or_duplicated_store_answer_beside_one_failed_device_write_keeps_the_acknowledged_set() {
    let arms = [Arm::Delay, Arm::Duplicate];
    let classes = [Class::Payload, Class::Journal];
    let mut done = 0_usize;
    for class in classes {
        for arm in arms {
            one_beside(class, arm).unwrap_or_else(|failure| panic!("{failure}"));
            done += 1;
        }
    }
    assert_eq!(done, 4);
}

fn flip_payload(media: &Media) {
    let mut bytes = media.borrow_mut();
    let first = layout().units as usize;
    let sector = 512;
    for unit in first..bytes.len() / IO_UNIT {
        let at = unit * IO_UNIT;
        if at + sector <= bytes.len() {
            for byte in &mut bytes[at..at + sector] {
                *byte ^= 0x5a;
            }
        }
    }
}

#[test]
fn control_flipped_payload_bytes_fail_the_restart_beside_a_delayed_store_answer() {
    let mut world = World::seeded(1);
    let warm = world.held.clone();
    let ran = world.run(Identity::owner(), beside(Class::Payload, Arm::Delay));
    flip_payload(&world.volume.1);
    let failure = match world.restart(Identity::owner(), (&ran, ran.durable), &warm) {
        Err(failure) => failure,
        Ok(_) => panic!("flipped payload bytes fail the restart's judgment"),
    };
    assert!(failure.contains("served"), "{failure}");
}

fn covered_rolls() -> Plan {
    Plan {
        cover: true,
        ..ROLLS
    }
}

fn counted_window(seed: u64) -> Vec<(Class, u64, u64)> {
    NOTED.with(|noted| {
        *noted.borrow_mut() = Some(Noted {
            device: Vec::new(),
            steps: Vec::new(),
        });
    });
    let mut world = World::seeded(seed);
    let _ran = world.run(Identity::owner(), covered_rolls());
    let noted = NOTED.with(|noted| noted.borrow_mut().take().expect("the notes"));
    let final_received = world.volume.0.0.borrow().received();
    let mut rows = Vec::new();
    for class in [Class::Unit, Class::Journal, Class::Payload] {
        let mut turns = Vec::new();
        for (turn, of) in &noted.device {
            if *of == class && !turns.contains(turn) {
                turns.push(*turn);
            }
        }
        for turn in turns {
            let baseline = (noted.steps.iter())
                .find(|(at, _)| *at == turn)
                .map(|(_, received)| *received);
            let remaining = final_received.saturating_sub(baseline.unwrap_or(final_received));
            if remaining > 0 {
                rows.push((class, turn, remaining));
            }
        }
    }
    rows
}

#[derive(Clone, Copy)]
struct Hist {
    seed: u64,
    class: Class,
    turn: u64,
    at: u64,
    arm: Arm,
    release_after: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Meet {
    Retry,
    Newer,
    OtherKey,
}

fn page_keys(write: &Write) -> Option<BTreeSet<[u8; 32]>> {
    let bytes = match write {
        Write::Create(value) | Write::Exact { value, .. } => value.as_slice(),
    };
    let page = CoveragePage::decode(bytes).ok()?;
    let entries = decode_entries(&page.entries)?;
    Some(entries.into_iter().map(|(key, _)| key).collect())
}

fn meet_fact(met: Option<&Met>) -> &'static str {
    let Some(met) = met else {
        return "no-arm";
    };
    let Some(between) = met.between.as_ref() else {
        return "no-between";
    };
    if met.late.key != between.key {
        return "other-record";
    }
    if met.late.write == between.write {
        return "retry";
    }
    match met.late.key {
        Key::Page(_, _) => match (page_keys(&met.late.write), page_keys(&between.write)) {
            (None, _) | (_, None) => "page-decode-fail",
            (Some(late), Some(next)) if late != next => "other-key",
            _ => "page-same-keys",
        },
        Key::Shard(_) => "shard",
        Key::Volume(_) => "volume",
        Key::Standbys(_) => "standbys",
        Key::Replacement(_) => "replacement",
    }
}

fn kind_name(key: &Key) -> &'static str {
    match key {
        Key::Shard(_) => "shard",
        Key::Volume(_) => "volume",
        Key::Page(_, _) => "page",
        Key::Standbys(_) => "standbys",
        Key::Replacement(_) => "replacement",
    }
}
fn classify(met: &Met) -> Option<Meet> {
    match meet_fact(Some(met)) {
        "retry" => Some(Meet::Retry),
        "other-key" => Some(Meet::OtherKey),
        "page-same-keys" | "shard" | "volume" | "standbys" | "replacement" => Some(Meet::Newer),
        _ => None,
    }
}

fn quiet(store: &Shared) {
    let mut store = store.0.borrow_mut();
    store.arm_at = None;
    store.release_at = None;
    store.stale_left = 0;
    store.met = None;
}

fn live(ran: &Ran) -> bool {
    let ready = |entry: &VolumeEntry| entry.readiness == Some(Readiness::Live);
    ran.entries.iter().any(ready)
        || ran
            .statuses
            .iter()
            .any(|status| status.entry.is_some_and(|entry| ready(&entry)))
}

fn change_head(states: &[(u64, Held)], warm: &Held, n: u8) -> Option<u64> {
    let mut prev = warm.get(&n).cloned();
    let mut head = None;
    for (at, held) in states {
        let now = held.get(&n).cloned();
        if now != prev {
            head = Some(*at);
            prev = now;
        }
    }
    head
}

fn promises(behind: &Ran, again: &Ran, warm: &Held) -> Result<(), String> {
    if !again.warm || !again.odd.is_empty() || again.served.len() != 12 || !live(again) {
        return Err(format!(
            "restart warm {} odd {:?} served {} live {} exit {:?}",
            again.warm,
            again.odd,
            again.served.len(),
            live(again),
            again.exit
        ));
    }
    let last = behind.states.last().map(|(_, held)| held).unwrap_or(warm);
    for n in KEYS {
        let wanted = last.get(&n);
        let got = again.served.get(&n).cloned().flatten();
        match (wanted, got) {
            (Some(bytes), Some(got)) if &got == bytes => {}
            (Some(_), Some(_)) => return Err(format!("object {n} served an older body")),
            (None, Some(_)) => return Err(format!("object {n} came back")),
            (None, None) => {}
            (Some(_), None) => {
                let tail =
                    change_head(&behind.states, warm, n).is_some_and(|head| head >= behind.durable);
                if !tail {
                    return Err(format!("object {n} missed a durable fill"));
                }
            }
        }
    }
    Ok(())
}

fn open_on(
    volume: (Shared, Media),
    registry: Control,
    held: Held,
    behind: &Ran,
    warm: &Held,
) -> Result<(), String> {
    let mut world = World {
        volume,
        registry,
        held,
        choices: Choices::of(0),
    };
    let plan = Plan {
        label: Some(Ended::from(&behind.exit)),
        ..Plan::of(NEVER, true, 0)
    };
    let again = world.run(Identity::owner(), plan);
    promises(behind, &again, warm)
}

fn touched_keys(warm: &Held, ran: &Ran) -> Vec<u8> {
    let last = ran.states.last().map(|(_, held)| held).unwrap_or(warm);
    KEYS.filter(|n| warm.get(n) != last.get(n)).collect()
}

fn follow_up(
    volume: (Shared, Media),
    registry: Control,
    held: Held,
    behind: &Ran,
    warm: &Held,
) -> Result<(), String> {
    let keys = touched_keys(warm, behind);
    AGENDA.with(|agenda| *agenda.borrow_mut() = Some(keys));
    let mut world = World {
        volume,
        registry,
        held: held.clone(),
        choices: Choices::of(1),
    };
    let ran = world.run(Identity::owner(), Plan::of(NEVER, true, 40));
    AGENDA.with(|agenda| *agenda.borrow_mut() = None);
    world.volume.0.0.borrow_mut().land_waiting();
    quiet(&world.volume.0);
    let volume = (world.volume.0.clone(), world.volume.1.clone());
    open_on(
        volume,
        world.registry.clone(),
        world.held.clone(),
        &ran,
        &held,
    )
}

fn run_hist(hist: Hist) -> Result<(Option<Meet>, &'static str), String> {
    let mut world = World::seeded(hist.seed);
    let warm = world.held.clone();
    let mut plan = shot(hist.class, hist.turn, hist.arm, hist.at, hist.release_after);
    plan.cover = true;
    let ran = world.run(Identity::owner(), plan);
    if ran.failed != 1 {
        return Err(format!(
            "device {:?} t{} {:?} failed {}",
            hist.class, hist.turn, hist.arm, ran.failed
        ));
    }
    let met = world.volume.0.0.borrow().met.clone();
    let fact = meet_fact(met.as_ref());
    let kind = met.as_ref().and_then(classify);
    let registry = world.registry.clone();
    let held = world.held.clone();
    let (store, media) = (&world.volume.0, &world.volume.1);
    let applied = copied_store(store);
    applied.0.borrow_mut().land_waiting();
    quiet(&applied);
    open_on(
        (applied, copied_media(media)),
        registry.clone(),
        held.clone(),
        &ran,
        &warm,
    )
    .map_err(|error| format!("applied: {error}"))?;
    let dropped = copied_store(store);
    dropped.0.borrow_mut().drop_waiting();
    quiet(&dropped);
    open_on(
        (dropped, copied_media(media)),
        registry.clone(),
        held.clone(),
        &ran,
        &warm,
    )
    .map_err(|error| format!("dropped: {error}"))?;
    let follow = copied_store(store);
    quiet(&follow);
    follow_up((follow, copied_media(media)), registry, held, &ran, &warm)
        .map_err(|error| format!("follow: {error}"))?;
    Ok((kind, fact))
}

fn judgment(error: &str) -> bool {
    error.starts_with("applied:") || error.starts_with("dropped:") || error.starts_with("follow:")
}

fn control_arm(arm: Arm, rows: &[(Class, u64, u64)]) -> Result<(), String> {
    let Some((class, turn, remaining)) = rows.iter().find(|(class, _, _)| *class == Class::Payload)
    else {
        return Err("no payload turn".to_owned());
    };
    let mut saw = None;
    for at in 1..=*remaining {
        let hist = Hist {
            seed: 1,
            class: *class,
            turn: *turn,
            at,
            arm,
            release_after: 0,
        };
        match run_hist(hist) {
            Err(error) if judgment(&error) => {
                saw = Some(error);
                break;
            }
            Err(error) => return Err(error),
            Ok(_) => {}
        }
    }
    saw.map(|_| ())
        .ok_or_else(|| format!("{arm:?} stayed green"))
}

fn control_double() -> Result<(), String> {
    let mut world = World::seeded(1);
    let warm = world.held.clone();
    let ran = world.run(Identity::owner(), covered_rolls());
    let shared = world.volume.0.clone();
    let media = world.volume.1.clone();
    let registry = world.registry.clone();
    let held = world.held.clone();
    let planted = {
        let store = shared.0.borrow();
        let key = store
            .keys()
            .copied()
            .find(|key| matches!(key, Key::Shard(_)))
            .ok_or("no shard")?;
        let versions = store.versions(&key);
        if versions.len() < 2 {
            return Err("one shard version".to_owned());
        }
        let newest_bytes = versions[versions.len() - 1].value.clone();
        let expect = versions[versions.len() - 1].version;
        let value = versions[0].value.clone();
        (key, Write::Exact { expect, value }, newest_bytes)
    };
    let copy = copied_store(&shared);
    {
        let mut store = copy.0.borrow_mut();
        let at = store.received().saturating_add(1);
        store.arm_at = Some((at, Arm::DoubleWin));
    }
    let mut client = copy.clone();
    let outcome = crate::storage::store::Store::write(&mut client, &planted.0, &planted.1);
    let read = crate::storage::store::Store::read(&mut client, &planted.0);
    let answered_newest = read
        .ok()
        .flatten()
        .is_some_and(|item| item.value == planted.2);
    if !answered_newest {
        return Ok(());
    }
    let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        open_on((copy, copied_media(&media)), registry, held, &ran, &warm)
    }));
    match opened {
        Ok(Err(_)) | Err(_) => Ok(()),
        Ok(Ok(())) => Err(format!("DoubleWin stayed green, write {outcome:?}")),
    }
}

fn control_stale() -> Result<(), String> {
    let mut world = World::seeded(1);
    let warm = world.held.clone();
    let ran = world.run(Identity::owner(), ROLLS);
    let store = world.volume.0.clone();
    store.0.borrow_mut().stale_left = 8;
    let opened = open_on(world.volume, world.registry, world.held, &ran, &warm);
    let hit = store
        .0
        .borrow()
        .stale_hit
        .map(|key| kind_name(&key).to_owned());
    let left = store.0.borrow().stale_left;
    match opened {
        Err(_) => Ok(()),
        Ok(()) => Err(format!(
            "StaleCurrentRead stayed green, hit {hit:?}, left {left}"
        )),
    }
}

#[test]
fn a_late_store_write_beside_one_failed_device_write_keeps_the_acknowledged_record() {
    AGENDA.with(|agenda| *agenda.borrow_mut() = None);
    let samples = [
        (
            Hist {
                seed: 1,
                class: Class::Journal,
                turn: 4,
                at: 10,
                arm: Arm::Delay,
                release_after: 0,
            },
            Meet::Retry,
        ),
        (
            Hist {
                seed: 1,
                class: Class::Journal,
                turn: 4,
                at: 2,
                arm: Arm::Delay,
                release_after: 0,
            },
            Meet::Newer,
        ),
        (
            Hist {
                seed: 1,
                class: Class::Journal,
                turn: 4,
                at: 1,
                arm: Arm::Delay,
                release_after: 0,
            },
            Meet::OtherKey,
        ),
    ];
    for (hist, want) in samples {
        let judged = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_hist(hist)));
        match judged {
            Ok(Ok((Some(kind), _))) if kind == want => {}
            Ok(Ok((kind, _))) => panic!("met {kind:?}, wanted {want:?}"),
            Ok(Err(error)) => panic!("{error}"),
            Err(_) => panic!("the restart did not open"),
        }
    }
}

#[test]
fn the_three_controls_fail_their_judgments() {
    let rows = counted_window(1);
    let lost = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        control_arm(Arm::LostWrite, &rows)
    }))
    .unwrap_or(Ok(()));
    let doubled =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(control_double)).unwrap_or(Ok(()));
    let stale =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(control_stale)).unwrap_or(Ok(()));
    assert!(lost.is_ok(), "lost {lost:?}");
    assert!(doubled.is_ok(), "doubled {doubled:?}");
    assert!(stale.is_ok(), "stale {stale:?}");
}
