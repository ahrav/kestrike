use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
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
use crate::failover::records::ShardRecord;
use crate::failover::report::{ExitStatus, Gauge, RecoveryStatus, Resume, VolumeEntry};
use crate::failover::serving::State;
use crate::host::lane::Lane;
use crate::host::link::Link;
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::{Stage, TestOwner, staged_restart_as, take_over};
use crate::host::serve::tests::{inline, warm_volume_at};
use crate::host::{Exit, HostGate, Rerun};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits, suffix_start};
use crate::storage::device::sim::Media;
use crate::storage::gate_fixture::Control;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{object_key, region};
use crate::storage::{EngineBudget, LSN_LIMIT, Storage, WorkBudget};

type Served = BTreeMap<u8, Option<Vec<u8>>>;

#[derive(Debug, Clone, Copy)]
struct Plan {
    period_us: u64,
    rolling: bool,
    mutating_turns: u64,
    flush_ns: u64,
    request: Option<(Trigger, u64)>,
    cut: Option<(u64, u64)>,
    settles: bool,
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
            settles: true,
        }
    }
}

struct Left {
    store: Shared,
    media: Media,
    durable: i128,
}

struct Ran {
    exit: Exit,
    served: Served,
    odd: Vec<String>,
    fills: u64,
    removals: u64,
    refusals: BTreeMap<String, u64>,
    states: Vec<(i128, Held)>,
    publications: u64,
    roll_due: Option<u64>,
    roll_active: bool,
    planted: bool,
    blocks: i128,
    changes: Vec<String>,
    entries: Vec<VolumeEntry>,
    before: ShardRecord,
    after: ShardRecord,
    left: Option<Left>,
}

impl Ran {
    fn acked(&self) -> u64 {
        self.fills + self.removals
    }

    fn lsns(&self) -> u64 {
        suffix_start(&self.after).saturating_sub(suffix_start(&self.before))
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
}

fn back(lsn: u64) -> i128 {
    i128::from(lsn) - i128::from(LSN_LIMIT)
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
    fills: u64,
    removals: u64,
    refusals: BTreeMap<String, u64>,
    states: Vec<(i128, Held)>,
}

impl<'w> Mutations<'w> {
    fn new() -> Self {
        Self {
            filling: None,
            target: None,
            fills: 0,
            removals: 0,
            refusals: BTreeMap::new(),
            states: Vec::new(),
        }
    }

    fn refused(&mut self, label: String) {
        *self.refusals.entry(label).or_default() += 1;
        self.target = None;
    }

    fn acknowledged(&mut self, storage: &Storage<TestPlatform>, held: &Held) {
        let head = storage.with_suffix(|log| back(log.head()));
        self.states.push((head.unwrap_or(i128::MAX), held.clone()));
        self.target = None;
    }

    fn step(
        &mut self,
        owner: &mut TestOwner<'w>,
        storage: &'w Storage<TestPlatform>,
        (held, choices): (&mut Held, &mut Choices),
        serial: u64,
    ) {
        let keys: Vec<u8> = KEYS.collect();
        let (n, payload) = self.target.get_or_insert_with(|| {
            let n = keys[choices.next(keys.len() as u64) as usize];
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
                None => {}
                Some(Ok(())) => {
                    object.insert(payload);
                    self.fills += 1;
                    self.acknowledged(storage, held);
                }
                Some(Err(refusal)) => self.refused(format!("fill {refusal:?}")),
            },
        }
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
        let (checks_done, ended, cut_now) = (Cell::new(false), Cell::new(false), Cell::new(false));
        let durable_now = Cell::new(i128::MIN);
        let mut left = None;
        let mut mutations = Mutations::new();
        let (mut changes, mut last) = (Vec::new(), String::new());
        let mut entries = Vec::new();
        let (mut roll_due, mut roll_active, mut planted) = (None, false, false);
        let (mut first_head, mut last_head) = (None, 0);
        let (mut turn, mut serial) = (0_u64, 0_u64);
        let (ending, _) = stage.serve_until(
            |rounds, _, stop| {
                if !checks_done.get() {
                    let active = rounds.client.borrow().state() == SessionState::Active;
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
                let log = storage.with_suffix(|log| {
                    let open = log.handoff_due(u64::MAX);
                    (
                        open,
                        back(log.head()),
                        back(log.durable()),
                        back(log.bound()),
                        log.idle(),
                    )
                });
                let state = format!(
                    "open {:?} roll_due {} roll_active {} log {:?}",
                    duties.open,
                    duties.roll_due(),
                    duties.roll_active(),
                    log.as_ref().map(|log| (log.0, log.1, log.2, log.3)).ok()
                );
                if state != last && changes.len() < 80 {
                    changes.push(format!("t{turn}: {state}"));
                    last = state;
                }
                if duties.roll_due() {
                    roll_due.get_or_insert(turn);
                }
                roll_active |= duties.roll_active();
                if let Ok(log) = log.as_ref() {
                    if log.0 {
                        first_head.get_or_insert(log.1);
                        last_head = log.1;
                    }
                    durable_now.set(log.2);
                }
                if !checks_done.get() || ended.get() || exit.is_some() {
                    return exit;
                }
                turn += 1;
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
                    mutations.step(owner, storage, (held, choices), serial);
                } else if plan.settles {
                    let idle = log.map(|log| log.4).unwrap_or(false);
                    ended.set(idle || turn > plan.mutating_turns + 400);
                } else {
                    ended.set(true);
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
            states: mutations.states,
            publications: published(&duties),
            roll_due,
            roll_active,
            planted,
            blocks: first_head.map_or(0, |first| last_head - first),
            changes,
            entries,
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

const ROLLS: Plan = Plan::of(NEVER, true, 3_000);

struct World {
    volume: (Shared, Media),
    registry: Control,
    held: Held,
    choices: Choices,
}

impl World {
    fn at(base: u64) -> Self {
        Self {
            volume: warm_volume_at(base),
            registry: own_holds(),
            held: warm_objects(),
            choices: Choices::of(1),
        }
    }

    fn run(&mut self, identity: Identity, plan: Plan) -> Ran {
        let kept = (self.volume.0.clone(), self.volume.1.clone());
        let registry = self.registry.clone();
        let ledger = (&mut self.held, &mut self.choices);
        inline(|| tenure(identity, (kept, registry), ledger, plan))
    }
}

fn names(record: &ShardRecord) -> impl PartialEq + std::fmt::Debug + use<> {
    (
        record.generation,
        record.active,
        record.checkpoint,
        record.cut,
        record.ancestry,
    )
}

const NONE: [String; 0] = [];

#[test]
fn the_tenure_that_reaches_the_last_lsn_rolls_and_its_restart_serves_what_it_acknowledged() {
    for left in [12_u64, 5] {
        let mut world = World::at(LSN_LIMIT - left);
        let warm = world.held.clone();
        let last = world.run(Identity::owner(), ROLLS);
        assert_eq!(last.mismatches(&warm), NONE, "{left}");
        let refused = &last.refusals;
        assert!(last.fills > 0 && last.removals > 0, "{left}: {refused:?}");
        assert_eq!(
            last.blocks,
            i128::from(left),
            "the tenure sealed every LSN left"
        );
        assert!(
            refused.contains_key("invalidate History"),
            "{left}: {refused:?}"
        );
        assert_eq!(last.exit, Exit::Rerun(Rerun::Planned), "{left}");
        assert_eq!(suffix_start(&last.after), LSN_LIMIT + 1, "{left}");
        let acknowledged = world.held.clone();
        let behind = world.run(Identity::owner(), ROLLS);
        assert_eq!(behind.served.len(), 12, "{left}");
        assert_eq!(behind.mismatches(&acknowledged), NONE, "{left}");
        assert_eq!(behind.acked(), 0, "{left}");
    }
}

#[test]
fn behind_the_last_lsn_a_tenure_acknowledges_no_mutation_starts_no_roll_and_fires_no_report_row() {
    let mut world = World::at(LSN_LIMIT);
    let warm = world.held.clone();
    let behind = world.run(Identity::owner(), Plan::of(1_000, true, 3_000));
    assert_eq!(behind.served.len(), 12);
    assert_eq!(behind.mismatches(&warm), NONE);
    assert_eq!(behind.acked(), 0);
    let kinds: Vec<&str> = behind.refusals.keys().map(String::as_str).collect();
    let refused = [
        "fill History",
        "fill begin or reservation",
        "invalidate History",
    ];
    assert_eq!(kinds, refused);
    let open = behind.changes.last().expect("the duties' open moved");
    assert!(open.contains("open Stopped"), "{open}");
    let rolls = (behind.roll_due, behind.roll_active, behind.publications);
    assert_eq!(rolls, (None, false, 0));
    assert_eq!(
        behind.exit,
        Exit::Stopped,
        "the stage's stop ends the tenure"
    );
    assert_eq!(behind.after.attempts, behind.before.attempts + 1);
    assert_eq!(names(&behind.after), names(&behind.before));
    assert_eq!(behind.lsns(), 0);
    assert!(behind.entries.len() > 100, "{}", behind.entries.len());
    assert_eq!(firing(&behind.entries), []);
    let entry = behind.entries.last().unwrap();
    assert_eq!(entry.serving, Some(State::Serving));
    assert_eq!((entry.roll_due, entry.publication_due), (None, None));
    assert_eq!(entry.suffix.blocks, Gauge::Unavailable);
}

#[test]
fn a_requested_restart_ends_a_tenure_with_lsns_left_and_resumes_for_its_cut_behind_the_last() {
    let requested = |trigger| Plan {
        request: Some((trigger, 10)),
        ..ROLLS
    };
    let ahead =
        World::at(LSN_LIMIT - 1_000_000).run(Identity::owner(), requested(Trigger::Requested));
    assert!(ahead.planted);
    assert_eq!(ahead.exit, Exit::Rerun(Rerun::Planned));
    for trigger in [Trigger::Requested, Trigger::Transfer] {
        let behind = World::at(LSN_LIMIT).run(Identity::owner(), requested(trigger));
        assert!(behind.planted, "{trigger:?}");
        let status = (behind.entries.last()).and_then(|entry| entry.exit.map(|exit| exit.status));
        let resumed = Some(ExitStatus::Resumed(Resume::Cut));
        assert_eq!(status, resumed, "{trigger:?}");
        assert_eq!(behind.exit, Exit::Stopped, "{trigger:?}: the stage's stop");
        assert!(!behind.roll_active, "{trigger:?}");
        let (before, after) = (&behind.before, &behind.after);
        let hosts = (before.owner, before.standby);
        assert_eq!((after.owner, after.standby), hosts, "{trigger:?}");
        assert_eq!(behind.acked(), 0, "{trigger:?}");
    }
}

#[test]
fn a_takeover_behind_the_last_lsn_opens_warm_and_acknowledges_no_mutation() {
    let mut world = World::at(LSN_LIMIT - 12);
    let last = world.run(Identity::owner(), ROLLS);
    assert_eq!(last.exit, Exit::Rerun(Rerun::Planned));
    assert!(last.acked() > 0);
    inline(|| take_over(&world.registry, &world.volume.1, &world.volume.0));
    let taken = shard_record(&world.volume.0);
    let standby = Identity::standby();
    assert_eq!(taken.owner, standby.host);
    let acknowledged = world.held.clone();
    let behind = world.run(standby, ROLLS);
    assert_eq!(behind.served.len(), 12);
    assert_eq!(behind.mismatches(&acknowledged), NONE);
    assert_eq!(behind.acked(), 0);
    assert_eq!(behind.after.owner, standby.host);
    assert_eq!(names(&behind.after), names(&taken));
    let open = behind.changes.last().expect("the duties' open moved");
    assert!(open.contains("open Stopped"), "{open}");
}

#[test]
fn a_tenure_takes_its_reserved_end_from_the_generation_and_a_roll_takes_the_region() {
    let base = LSN_LIMIT - 1_000_000;
    let stopped = World::at(base).run(Identity::owner(), Plan::of(NEVER, true, 5));
    assert_eq!(stopped.exit, Exit::Stopped);
    assert!(stopped.acked() > 0);
    assert!(stopped.blocks < 8, "{}", stopped.blocks);
    assert_eq!(stopped.lsns(), wide().step);
    let rolled = World::at(base).run(Identity::owner(), ROLLS);
    assert_eq!(rolled.exit, Exit::Rerun(Rerun::Planned));
    let (lsns, acked) = (rolled.lsns(), rolled.acked());
    assert_eq!(lsns, region());
    assert!(
        lsns <= acked && acked < 2 * lsns,
        "{acked} mutations over {lsns} LSNs"
    );
}

#[test]
fn a_power_cut_at_each_turn_of_the_last_tenure_leaves_a_restart_that_serves_a_durable_prefix() {
    let (mut cuts, mut lost, mut kept) = (0_u64, 0_u64, 0_u64);
    let mut marks = Vec::new();
    for (at, seed) in (1..=50_u64).flat_map(|at| [(at, 1_u64), (at, 2)]) {
        let mut world = World::at(LSN_LIMIT - 9);
        let warm = world.held.clone();
        let plan = Plan {
            cut: Some((at, seed)),
            ..ROLLS
        };
        let cut = world.run(Identity::owner(), plan);
        let Some(left) = cut.left.as_ref() else {
            continue;
        };
        cuts += 1;
        let mut copies = World {
            volume: (left.store.clone(), left.media.clone()),
            held: Held::new(),
            ..World::at(LSN_LIMIT)
        };
        let again = copies.run(Identity::owner(), Plan::of(NEVER, true, 0));
        let durable = (cut.states.iter())
            .filter(|(lsn, _)| *lsn < left.durable)
            .count();
        let later = cut.states.iter().map(|(_, held)| held);
        let prefixes: Vec<&Held> = std::iter::once(&warm).chain(later).collect();
        let served: Held = (again.served.iter())
            .filter_map(|(n, bytes)| bytes.clone().map(|bytes| (*n, bytes)))
            .collect();
        let whole = again.odd.is_empty() && again.served.len() == 12;
        match (durable..prefixes.len()).find(|&prefix| *prefixes[prefix] == served) {
            Some(prefix) if whole => {
                lost += u64::from(prefix < cut.states.len());
                kept += u64::from(durable > 0);
            }
            _ => marks.push(format!(
                "cut at {at} seed {seed}: {durable} durable of {}, served {served:?}, {:?}",
                cut.states.len(),
                again.odd
            )),
        }
    }
    assert_eq!(marks, NONE);
    assert!(cuts >= 60, "{cuts} cuts fell inside the tenure");
    assert!(
        lost > 0,
        "no cut lost a mutation whose block was not durable"
    );
    assert!(kept > 0, "no cut fell behind a durable block");
}
