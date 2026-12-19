use std::cell::{Cell, RefCell};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::capture_tests::{CaptureDuties, policy_every, published, shard_record};
use super::roll_tests::Trigger;
use super::step_tests::{
    Choices, Held, KEYS, NEVER, STEP_US, fill, tick_fills, warm_objects, wide,
};
use super::tests::{Filling, TEST_VIEW_US as VIEW_US, periods, records_for};
use super::{Duties, Linked};
use crate::failover::planned::Kind;
use crate::failover::records::{FIRST_SLOT_UNIT, ShardRecord};
use crate::failover::report::{ExitStatus, Metadata, RecoveryStatus, Resume, VolumeEntry};
use crate::failover::serving::State;
use crate::host::lane::Lane;
use crate::host::link::Link;
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::{Stage, TestOwner, staged_restart_as, take_over};
use crate::host::serve::tests::{inline, warm_volume_certified};
use crate::host::{Exit, HostGate, Rerun};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::device::sim::{Captured, Fault, Media};
use crate::storage::device::{DeviceStatus, Operation};
use crate::storage::gate_fixture::Control;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, object_key, region};
use crate::storage::{EngineBudget, IO_UNIT, MetadataOutcome, Readiness, Storage, WorkBudget};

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
struct Faulting {
    class: Class,
    from: u64,
    span: Span,
    status: DeviceStatus,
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
    probes: bool,
    quiet: bool,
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
            probes: true,
            quiet: false,
        }
    }

    const fn failing(self, class: Class, from: u64, span: Span) -> Self {
        Self {
            fault: Some(Faulting {
                class,
                from,
                span,
                status: DeviceStatus::Kernel(-5),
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
    served: Served,
    odd: Vec<String>,
    fills: [u64; 2],
    removals: [u64; 2],
    refusals: BTreeMap<String, u64>,
    probes: BTreeMap<String, u64>,
    marks: Vec<String>,
    states: Vec<(u64, Held)>,
    publications: u64,
    roll_due: Option<u64>,
    roll_active: bool,
    planted: bool,
    changes: Vec<String>,
    entries: Vec<VolumeEntry>,
    ended_at: Option<u64>,
    failed: u64,
    first_failed: Option<u64>,
    writes: BTreeMap<Class, u64>,
    durable: u64,
    before: ShardRecord,
    after: ShardRecord,
    left: Option<Left>,
}

impl Ran {
    fn acked(&self) -> u64 {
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
        duties = duties.rolling(super::roll_tests::deadline());
    }
    if plan.request.is_some() {
        duties = duties.requesting(super::transfer_tests::key(), super::roll_tests::deadline());
    }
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
    here: BTreeSet<u8>,
    ended: bool,
    quiet: bool,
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
            quiet: false,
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

    fn acknowledged(&mut self, storage: &Storage<TestPlatform>, held: &Held) {
        let head = match self.quiet {
            true => Err(crate::storage::CaptureError::Unavailable),
            false => storage.with_suffix(|log| log.head()),
        };
        self.states.push((head.unwrap_or(u64::MAX), held.clone()));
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
        let (n, payload) = self.target.get_or_insert_with(|| {
            let drawn = choices.next(keys.len() as u64) as usize;
            let n = match keys[drawn] {
                n if Some(n) == probed => keys[(drawn + 1) % keys.len()],
                n => n,
            };
            (n, body(n, serial))
        });
        let (n, payload) = (*n, payload.clone());
        let phase = usize::from(self.ended);
        match held.entry(n) {
            Entry::Occupied(object) => {
                let mut budget = WorkBudget::new(1 << 20);
                match owner.invalidate(&object_key(n), 4, &mut budget) {
                    Ok(removal) if removal.removed.is_some() => {
                        object.remove();
                        self.here.remove(&n);
                        self.removals[phase] += 1;
                        self.acknowledged(storage, held);
                    }
                    Ok(_) => self.refused("invalidate removed nothing".to_owned()),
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
                    self.acknowledged(storage, held);
                }
                Some(Err(refusal)) => self.refused(format!("fill {refusal:?}")),
            },
        }
    }
}

type Probed = (u8, Result<Option<Vec<u8>>, String>);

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
        let mut probe_next = 0_usize;
        let (mut failed, mut first_failed, mut fault_unit) = (0_u64, None, None);
        let mut writes = BTreeMap::new();
        let mut left = None;
        let mut mutations = Mutations::new();
        mutations.quiet = plan.quiet;
        let (mut probes, mut marks) = (BTreeMap::new(), Vec::new());
        let (mut changes, mut last) = (Vec::new(), String::new());
        let mut entries = Vec::new();
        let (mut roll_due, mut roll_active, mut planted) = (None, false, false);
        let (mut ended_at, mut exit_turn) = (None, None);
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
                let exit = duties.turn(owner, now);
                tick_fills(storage, now);
                if let Some(status) = link.status.take() {
                    entries.extend(status.entry);
                }
                let log = match plan.quiet {
                    true => Err(crate::storage::CaptureError::Unavailable),
                    false => storage.with_suffix(|log| {
                        let open = log.handoff_due(u64::MAX);
                        (open, log.head(), log.durable(), log.bound(), log.idle())
                    }),
                };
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
                if state != last && changes.len() < 120 {
                    changes.push(format!("t{turn}: {state}"));
                    last = state;
                }
                if duties.roll_due() {
                    roll_due.get_or_insert(turn);
                }
                roll_active |= duties.roll_active();
                if let Ok(log) = log.as_ref() {
                    durable_now.set(log.2);
                }
                let withheld = outcome == MetadataOutcome::MetadataFailed;
                if checks_done.get() && ended_at.is_none() && withheld {
                    ended_at = Some(turn);
                    mutations.ended = true;
                }
                for (n, got) in probe_done.borrow_mut().drain(..) {
                    let wanted = held.get(&n);
                    let origin = match (wanted, mutations.here.contains(&n)) {
                        (None, _) => "absent",
                        (Some(_), true) => "filled",
                        (Some(_), false) => "restored",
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
                    let label = format!("{} {origin} {outcome}", mutations.phase());
                    *probes.entry(label).or_insert(0_u64) += 1;
                    probe_key.set(None);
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
        Ran {
            exit: ending.exit,
            exit_turn,
            turns: turn,
            torn_down: ending.teardown.is_ok(),
            served,
            odd,
            fills: mutations.fills,
            removals: mutations.removals,
            refusals: mutations.refusals,
            probes,
            marks,
            states: mutations.states,
            publications: published(&duties),
            roll_due,
            roll_active,
            planted,
            changes,
            entries,
            ended_at,
            failed,
            first_failed,
            writes,
            durable: durable_now.get(),
            before,
            after: shard_record(&stage.store),
            left,
        }
    })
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
        let again = self.run(identity, Plan::of(NEVER, true, 0));
        let durable = (behind.states.iter())
            .filter(|(head, _)| *head < durable_end)
            .count();
        let later = behind.states.iter().map(|(_, held)| held);
        let prefixes: Vec<&Held> = std::iter::once(warm).chain(later).collect();
        let served = again.served_set();
        let whole = again.odd.is_empty() && again.served.len() == 12;
        match (durable..prefixes.len()).find(|&prefix| *prefixes[prefix] == served) {
            Some(prefix) if whole => {
                self.held = served;
                Ok((again, [durable, prefix, behind.states.len()]))
            }
            _ => Err(format!(
                "{durable} durable of {}, served {served:?}, {:?}, exit {:?}",
                behind.states.len(),
                again.odd,
                again.exit
            )),
        }
    }
}

const ROLLS: Plan = Plan::of(NEVER, true, 3_000);

const NONE: [String; 0] = [];

fn failing_journal(results: u64) -> Plan {
    ROLLS.failing(Class::Journal, 5, Span::Block { results })
}

fn kinds(ran: &Ran, phase: &str) -> Vec<String> {
    (ran.refusals.keys())
        .filter(|label| label.starts_with(phase))
        .cloned()
        .collect()
}

fn hits_behind_the_end(ran: &Ran) -> u64 {
    ran.probed("ended restored hit") + ran.probed("ended filled hit")
}

#[test]
fn a_journal_block_inside_its_retry_budget_persists_and_the_tenure_rolls_as_with_no_fault() {
    let mut clean = World::seeded(1);
    let warm = clean.held.clone();
    let control = clean.run(Identity::owner(), ROLLS);
    assert_eq!(control.exit, Exit::Rerun(Rerun::Planned));
    assert!(control.acked() > 20, "{}", control.acked());
    for results in [1_u64, 2] {
        let mut world = World::seeded(1);
        let ran = world.run(Identity::owner(), failing_journal(results));
        assert_eq!(ran.failed, results);
        assert_eq!(ran.ended_at, None, "{results}");
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Planned), "{results}");
        assert_eq!(ran.acked(), control.acked(), "{results}");
        assert_eq!(ran.marks, NONE, "{results}");
        let journal = |ran: &Ran| ran.writes.get(&Class::Journal).copied();
        let written = journal(&control).map(|writes| writes + results);
        assert_eq!(journal(&ran), written, "{results}");
        let (_, kept) = world
            .restart(Identity::owner(), (&ran, ran.durable), &warm)
            .unwrap();
        assert_eq!(
            kept[1], kept[2],
            "{results}: the restart serves every acknowledgment"
        );
    }
}

#[test]
fn a_journal_block_past_its_retry_budget_ends_the_tenure_and_its_restart_serves_again() {
    let mut world = World::seeded(1);
    let warm = world.held.clone();
    let ran = world.run(Identity::owner(), failing_journal(3));
    assert_eq!(ran.mismatches(&warm), NONE);
    assert_eq!(ran.failed, 3);
    let ended = ran.ended_at.expect("the metadata ended");
    assert_eq!(Some(ended), ran.first_failed.map(|first| first + 2));
    assert_eq!(ran.exit, Exit::Rerun(Rerun::Metadata));
    assert_eq!((ran.exit_turn, ran.roll_due), (None, None));
    assert!(hits_behind_the_end(&ran) <= 1, "{:?}", ran.probes);
    assert_eq!(firing(&ran.entries), []);
    let serving = ran.entries.last().map(|entry| entry.serving);
    assert_eq!(serving, Some(Some(State::Serving)));
    assert!(ran.torn_down);
    assert_eq!(
        ran.turns,
        ended + 1,
        "the turn behind the end shows the exit"
    );
    assert!(ran.fills[0] + ran.removals[0] > 0);
    assert_eq!(ran.fills[1] + ran.removals[1], 0);
    let refused: u64 = (kinds(&ran, "ended").iter())
        .map(|kind| ran.refusals[kind])
        .sum();
    assert!(refused <= 1, "{:?}", ran.refusals);
    assert_eq!(ran.marks, NONE);
    let state = ran
        .changes
        .last()
        .expect("the stage logged the tenure's states");
    let stands = "metadata MetadataFailed readiness Withheld authority Serving lost false";
    assert!(state.contains(stands), "{state}");
    let dead = |entry: &&VolumeEntry| entry.metadata == Some(Metadata::MetadataFailed);
    assert!(ran.entries.iter().filter(dead).count() <= 1);
    let restarted = world.restart(Identity::owner(), (&ran, ran.durable), &warm);
    let (again, [durable, prefix, acked]) = restarted.unwrap();
    assert_eq!(again.served.len(), 12);
    let readiness = again.entries.last().map(|entry| entry.readiness);
    assert_eq!(readiness, Some(Some(Readiness::Live)));
    assert!(
        durable == prefix && prefix < acked,
        "{durable} {prefix} {acked}"
    );
    let next = world.run(Identity::owner(), ROLLS);
    assert_eq!((next.ended_at, next.marks.len()), (None, 0));
    assert_eq!(next.exit, Exit::Rerun(Rerun::Planned));
    assert!(next.acked() > 20, "{:?}", next.refusals);
    assert!(next.probed("live filled hit") > 0, "{:?}", next.probes);
    assert_eq!(next.after.attempts, ran.before.attempts + 3);
}

#[test]
fn a_burst_of_failed_journal_writes_ends_the_tenure_once_it_spans_the_retry_budget() {
    for (turns, ends) in [(2_u64, false), (3, true), (10, true)] {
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
        assert_eq!(ran.fills[1] + ran.removals[1], 0, "{turns}");
        let restarted = world.restart(Identity::owner(), (&ran, ran.durable), &warm);
        let (_, [durable, prefix, acked]) = restarted.unwrap();
        assert_eq!(durable, prefix, "{turns}");
        assert_eq!(prefix < acked, ends, "{turns}: {prefix} of {acked}");
    }
}

#[test]
fn a_device_that_keeps_failing_journal_writes_reruns_each_mutating_tenure() {
    let mut world = World::seeded(1);
    let always = ROLLS.failing(Class::Journal, 1, Span::Burst { turns: 1 << 40 });
    for incarnation in 0..3 {
        let ledger = world.held.clone();
        let ran = world.run(Identity::owner(), always);
        assert_eq!(ran.mismatches(&ledger), NONE, "{incarnation}");
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Metadata), "{incarnation}");
        assert!(ran.torn_down, "{incarnation}");
        assert!(ran.turns < 20, "{incarnation}: {}", ran.turns);
        assert_eq!(ran.after.attempts, ran.before.attempts + 1, "{incarnation}");
        let restarted = world.restart(Identity::owner(), (&ran, ran.durable), &ledger);
        let (_, [durable, prefix, _]) = restarted.unwrap();
        assert_eq!((durable, prefix), (0, 0), "{incarnation}");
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
fn a_restart_and_a_takeover_behind_the_failed_block_open_warm_on_the_durable_prefix() {
    for taken in [false, true] {
        let mut world = World::seeded(1);
        let warm = world.held.clone();
        let plan = Plan {
            mutating_turns: 200,
            ..failing_journal(3)
        };
        let ran = world.run(Identity::owner(), plan);
        assert!(ran.ended_at.is_some(), "{taken}");
        let identity = match taken {
            true => {
                inline(|| take_over(&world.registry, &world.volume.1, &world.volume.0));
                Identity::standby()
            }
            false => Identity::owner(),
        };
        let (again, [durable, prefix, acked]) =
            world.restart(identity, (&ran, ran.durable), &warm).unwrap();
        assert_eq!(again.served.len(), 12, "{taken}");
        assert!(
            durable == prefix && prefix < acked,
            "{taken}: {durable} {prefix} {acked}"
        );
        let next = world.run(identity, ROLLS);
        assert_eq!(next.marks, NONE, "{taken}");
        assert_eq!(next.ended_at, None, "{taken}");
        assert!(next.acked() > 10, "{taken}: {:?}", next.refusals);
        assert!(
            next.probed("live filled hit") > 0,
            "{taken}: {:?}",
            next.probes
        );
    }
}

#[test]
fn a_power_cut_around_the_failed_block_leaves_a_restart_that_serves_a_durable_prefix() {
    let (mut cuts, mut behind) = (0_u64, 0_u64);
    let mut marks = Vec::new();
    for (at, seed) in (1..=9_u64).flat_map(|at| (1..=4_u64).map(move |seed| (at, seed))) {
        let mut world = World::seeded(1);
        let warm = world.held.clone();
        let plan = Plan {
            cut: Some((at, seed)),
            ..failing_journal(3)
        };
        let cut = world.run(Identity::owner(), plan);
        let Some(left) = cut.left.as_ref() else {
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
    assert!(
        cuts >= 30 && behind >= 8,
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
    for (results, passes) in [(3_u64, 0_u64), (4, 1)] {
        let mut world = World::seeded(1);
        let plan = capturing.failing(Class::Unit, 1, Span::Block { results });
        let ran = world.run(Identity::owner(), plan);
        assert_eq!(ran.failed, results);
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
    assert_eq!(ran.refusals.get("live fill write failed"), Some(&1));
    assert_eq!(ran.ended_at, None);
    assert_eq!(ran.exit, Exit::Rerun(Rerun::Planned));
    assert!(ran.acked() > 20, "{:?}", ran.refusals);
    let (_, kept) = world
        .restart(Identity::owner(), (&ran, ran.durable), &warm)
        .unwrap();
    assert_eq!(kept[1], kept[2]);
}
