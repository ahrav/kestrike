//! The rollout gate grades A's tenure after A restarts under a different storage configuration.
//!
//! A serves the warm volume under the fixture's storage, with the production duties linked to its host agent,
//! and stops. The production gate takes the `Start` of a release over the store's shard record and the entry
//! A's agent sealed, and admits A's restart. A's next incarnation runs the production restart and bring-up over
//! the same store, media and reservation table under the storage one row names. Its client reads each object of
//! the saved set and then each object the tenure fills. A's agent seals a report each report period from the
//! statuses the duties publish. At each sealed report the gate ticks over the entry read back from the sealed
//! bytes and the store's record.
//!
//! Each run records the saved objects that read, the entry's served count, read defects, load refusal and
//! retention account, the grade and the gate's state at each report, the report at which the gate released A's
//! restart, and the restart it admitted next.

use super::*;
use crate::failover::flip::{designated, transferred};
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::records::VolumeRecord;
use crate::failover::report::VolumeEntry;
use crate::failover::rollout::tests::{self as gate_tests, Hosted, World};
use crate::failover::rollout::{Action, ActionKind, Command, Gate, Grade, Reason, State, grade};
use crate::failover::takeover::tests::rewrite;
use crate::host::recover_tests::{reached_over, recovered_on, role_pair, tenure};
use crate::host::serve::loop_tests::{TRUSTED, staged_fresh_reading, staged_reading_by};
use crate::host::serve::tests::content;
use crate::net::Status as Wire;
use crate::net::ownership::session_of;
use crate::storage::owner_fixture::reserve_at;
use crate::storage::portable::{Reading as ClockReading, Untrusted};
use crate::storage::warm_sim::{storage_changed, storage_of};
use crate::storage::{CacheVersion, Storage, WorkBudget, WritableFill};

/// The objects the warm volume's checkpoint and suffix hold.
const WARM: [u8; 4] = [1, 2, 3, 4];
/// The first object the first tenure fills, and the count it fills.
const FIRST: (u8, u8) = (20, 6);
/// The saved set behind the first tenure: the warm volume's objects and the first tenure's own.
const SAVED: [u8; 10] = [1, 2, 3, 4, 20, 21, 22, 23, 24, 25];
/// The first object the restarted tenure fills.
const SECOND: u8 = 40;
/// The rounds a tenure runs behind its last read while it waits for its checkpoint's name in the record.
const PATIENCE: u64 = 4_000;

thread_local! {
    static NO_USE_LOG: RefCell<Vec<(VolumeEntry, ShardRecord)>> = const { RefCell::new(Vec::new()) };
    static NO_USE_OVERSIZE: Cell<bool> = const { Cell::new(false) };
    static NO_USE_BEHIND: Cell<i32> = const { Cell::new(2) };
    static NO_USE_LIFE: Cell<u64> = const { Cell::new(u64::MAX) };
    static NO_USE_FIRST_READS: Cell<usize> = const { Cell::new(1) };
}

/// What a tenure's client asks for: one GET of each object of `saved`, then `fills` objects of the tenure's own
/// from `fresh` up, each filled and read `reads` times.
#[derive(Clone, Copy)]
struct Plan {
    saved: &'static [u8],
    fresh: u8,
    fills: u8,
    reads: usize,
    /// Whether the duties capture, so the tenure publishes a checkpoint of its own.
    captures: bool,
}

/// The bytes a FILL of object `n` wrote: the warm volume's own for its four objects, and `content(n, n)` for each
/// object a tenure of these cases filled.
fn written(n: u8) -> Vec<u8> {
    match WARM.contains(&n) {
        true => retained(n),
        false => content(n, n),
    }
}

type Filling<'w> = Option<(WritableFill<'w, 'w, TestPlatform>, usize)>;

/// One turn of a local FILL of object `n` with `payload`: four metadata bytes and the body behind them.
fn fill_turn<'w>(
    owner: &mut TestOwner<'w>,
    storage: &'w Storage<TestPlatform>,
    filling: &mut Filling<'w>,
    (n, payload): (u8, &[u8]),
) -> Option<bool> {
    if filling.is_none() {
        let reserved = reserve_at(
            storage,
            &object_key(n),
            CacheVersion(0),
            4,
            payload.len() - 4,
        );
        let Ok(fill) = reserved else {
            return Some(false);
        };
        *filling = Some((fill, 0));
    }
    let (fill, taken) = filling.as_mut()?;
    let progress = owner.fill_progress(fill);
    if !progress.is_ready() {
        let staged = progress.submitted_units < progress.len_units;
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        if (*taken < payload.len() || staged)
            && let Ok(more) = owner.receive_fill(fill, &payload[*taken..], &mut budget)
        {
            *taken += more;
        }
        return None;
    }
    let (fill, _) = filling.take()?;
    let mut budget = WorkBudget::new(1024);
    let life = NO_USE_LIFE.with(Cell::get);
    Some(owner.publish_fill(fill, life, 2, &mut budget).is_ok())
}

/// The traffic of one tenure, shared by the round script, which sends the GETs, and the duties' turn, which
/// fills.
struct Traffic<'w> {
    plan: Plan,
    pending: Option<(RequestId, Vec<u8>)>,
    /// Each GET that ended: the object, its outcome and the bytes the client surfaced.
    done: Vec<(u8, Fetched, Vec<u8>)>,
    filling: Filling<'w>,
    /// Whether each FILL published, in order.
    filled: Vec<bool>,
}

impl Traffic<'_> {
    /// The object of the GET at `at` in the tenure's order, once the plan has reached it.
    fn object(&self, at: usize) -> Option<u8> {
        if let Some(n) = self.plan.saved.get(at) {
            return Some(*n);
        }
        if self.plan.reads == 0 {
            return None;
        }
        let fresh = (at - self.plan.saved.len()) / self.plan.reads;
        (fresh < self.filled.len()).then(|| self.plan.fresh + fresh as u8)
    }

    fn gets(&self) -> usize {
        self.plan.saved.len() + usize::from(self.plan.fills) * self.plan.reads
    }

    fn step(&mut self, rounds: &Rounds<'_>) {
        let active = rounds.client.borrow().state() == SessionState::Active;
        if active
            && self.pending.is_none()
            && let Some(n) = self.object(self.done.len())
        {
            self.pending = Some((rounds.get(n), Vec::new()));
        }
        let sent = self.object(self.done.len());
        if let Some((id, bytes)) = self.pending.as_mut()
            && let Some(outcome) = rounds.fetched(*id, bytes)
        {
            let n = sent.expect("the pending GET");
            let bytes = std::mem::take(bytes);
            self.done.push((n, outcome, bytes));
            self.pending = None;
        }
    }

    fn ended(&self) -> bool {
        self.done.len() == self.gets() && self.filled.len() == usize::from(self.plan.fills)
    }
}

/// One report of A's agent that holds an entry of the shard: the entry as the report's reader returns it, and the
/// store's shard record at the seal.
#[derive(Clone, Copy)]
struct Sealed {
    entry: VolumeEntry,
    record: ShardRecord,
}

/// What one tenure of A showed.
struct Ran {
    /// The entries the warm load installed.
    installed: u64,
    gets: Vec<(u8, Fetched, Vec<u8>)>,
    filled: Vec<bool>,
    exit: Exit,
    volume: (Shared, Media),
    registry: Control,
    /// The agent's time at the tenure's last turn.
    end_us: u64,
}

/// A tenure's traffic, the volume's recovery status as the sequence that acquired the tenure left it, the tenure's
/// host and the incarnation of its process.
type Linking = (Plan, RecoveryStatus, Host, u32);

/// The production duties of one tenure, linked to its host's agent.
fn duties_of<'w>(
    stage: &Stage<'w>,
    link: &'w Link,
    (plan, recovery, serving, incarnation): Linking,
) -> Duties<'w, Shared, MemLog, TestPlatform> {
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    let records = match serving == a_host() {
        true => records(),
        false => crate::host::duties::tests::records_for(serving),
    };
    let duties = Duties::new(
        (&HostGate::qualified(), StandbyGate::qualified()),
        Lane::inline(client, stage.storage),
        records,
        None,
        suffix_bounds(),
        periods(),
    );
    let duties = match plan.captures {
        true => {
            let policy = crate::host::duties::capture_tests::policy_bounded(1_000_000, 1 << 12);
            let captured = duties.capturing(policy, EngineBudget::unlimited());
            captured.unwrap_or_else(|_| panic!("the duties take the capture policy"))
        }
        false => duties,
    };
    duties.linked(Linked {
        link,
        run: run(incarnation),
        status_us: H,
        recovery: Some(recovery),
        ended: (serving != a_host()).then_some(crate::failover::report::Ended::RoleChanged),
    })
}

/// Runs the tenure of `stage` under `linking`'s plan. The host's agent turns at each turn of the duties, at
/// `base_us` past the tenure's own time, and `sealed` takes each report that holds an entry of the shard. The tenure stops
/// two such reports behind its last read, and, where its duties capture, behind the record's first name of a
/// checkpoint of its own session or [`PATIENCE`] rounds, whichever comes first.
fn ran<'w>(
    mut stage: Stage<'w>,
    (owner, base_us): (&mut Owner, u64),
    linking: Linking,
    sealed: &mut dyn FnMut(Sealed),
) -> Ran {
    let plan = linking.0;
    let mut duties = duties_of(&stage, owner.link, linking);
    let (storage, store) = (stage.storage, stage.store.clone());
    let warm = stage.owner.as_ref().expect("the tenure's owner");
    let installed = warm.recovery_report().warm.installed;
    let traffic = RefCell::new(Traffic {
        plan,
        pending: None,
        done: Vec::new(),
        filling: None,
        filled: Vec::new(),
    });
    let (finished, behind, end_us) = (Cell::new(false), Cell::new(0), Cell::new(base_us));
    let mut ended_at = None;
    let (served, _) = stage.serve_until(
        |rounds, _, stop| {
            traffic.borrow_mut().step(rounds);
            if finished.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |a: &mut TestOwner<'w>, now| {
            let exit = duties.turn(a, now);
            let mut traffic = traffic.borrow_mut();
            let open = storage.with_suffix(|log| log.is_open()).unwrap_or(false);
            let due = traffic.done.len() >= plan.saved.len();
            if due && open && traffic.filled.len() < usize::from(plan.fills) {
                let n = plan.fresh + traffic.filled.len() as u8;
                let Traffic {
                    filling, filled, ..
                } = &mut *traffic;
                if NO_USE_OVERSIZE.with(Cell::get) {
                    let decided = storage.decide_admission(Some(4), Some(64 << 20));
                    let decided = format!("{decided:?}");
                    println!("PFILL object={n} decided={decided}");
                    filled.push(decided.starts_with("Admit"));
                } else if let Some(published) = fill_turn(a, storage, filling, (n, &content(n, n)))
                {
                    filled.push(published);
                }
            }
            let record = shard_now(&store);
            let at_us = base_us + now;
            end_us.set(at_us);
            let out = owner_turn(owner, at_us);
            let mut reported = false;
            if let Some(report) = &out.report {
                let report = Reader::default().accept(report, reader_key).unwrap();
                for entry in report.entries.iter().filter(|e| e.shard == shard()) {
                    sealed(Sealed {
                        entry: *entry,
                        record,
                    });
                    reported = true;
                }
            }
            if traffic.ended() {
                (storage.with_suffix(|log| log.flush_due(u64::MAX))).expect("a live suffix");
                let since = *ended_at.get_or_insert(now);
                let session = session_of(record.generation.get() as u32, record.attempts * 2);
                let named = (record.checkpoint).is_some_and(|named| named.session == session);
                let waited = now >= since + PATIENCE * crate::host::serve::loop_tests::ROUND_US;
                if reported && (!plan.captures || named || waited) {
                    behind.set(behind.get() + 1);
                }
                finished.set(behind.get() >= NO_USE_BEHIND.with(Cell::get));
            }
            exit
        },
    );
    let traffic = traffic.into_inner();
    Ran {
        installed,
        gets: traffic.done,
        filled: traffic.filled,
        exit: served.exit,
        volume: (stage.store.clone(), stage.media.clone()),
        registry: stage.registry.clone(),
        end_us: end_us.get(),
    }
}

/// The storage one incarnation of A runs under.
type Make = fn() -> Storage<TestPlatform>;

/// One restart of a wave: the storage of the restarted incarnation, its traffic, whether an incarnation ahead of
/// it runs the cold fallback over the refused load, the saved object whose payload is damaged on the device
/// ahead of the restart, and the ticks the gate takes behind the tenure's stop.
#[derive(Clone, Copy)]
struct Spec {
    make: Make,
    plan: Plan,
    falls_back: bool,
    own_process: bool,
    clock: ClockReading,
    damaged: Option<u8>,
    linger: usize,
}

/// Flips one byte of the body of object `n` where `media` holds it: forty bytes of `n`.
fn damage(media: &Media, n: u8) {
    let body = [n; 40];
    let mut bytes = media.borrow_mut();
    let at = (bytes.windows(body.len())).position(|window| window == body);
    bytes[at.expect("the object's body on the device") + 20] ^= 0xff;
}

/// What the gate read at one report of the restarted tenure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Read {
    served: Option<u64>,
    read_defects: Option<u64>,
    load_refused: bool,
    /// The entry's retention account as `(installed, omitted)`.
    retained: Option<(Option<u64>, Option<u64>)>,
    grade: Grade,
    state: State,
    reason: Option<Reason>,
    /// Whether A's restart stood unreleased behind the tick.
    unreleased: bool,
}

/// What A's host and volume hold behind a tenure: the store, the media and the reservation table, A's agent, the
/// last report of the tenure, the agent's time, and the incarnations A's process has run.
struct Left {
    volume: (Shared, Media),
    registry: Control,
    owner: Owner,
    sealed: Sealed,
    end_us: u64,
    incarnations: u32,
}

/// One wave of a release over A's shard and the fixture's sixth shard.
struct Waved {
    /// The state and reason of a tick behind the admission and ahead of the restart or the transfer's write, over
    /// the entry of the tenure that the action ends.
    ahead: (State, Option<Reason>),
    second: Ran,
    reads: Vec<Read>,
    /// The restarts the gate admitted behind A's, as `(host, shard)`.
    next: Vec<(u64, u32)>,
    /// The state and reason of the last tick.
    last: (State, Option<Reason>),
}

/// The other owner of the wave's color and its standby, on hosts above A's and C's numbers.
const OTHER: (u64, u64) = (9_001, 9_002);

/// The gate's world over A's shard as `sealed` shows it, with A on the build `digest`, beside the fixture's
/// sixth shard on two other hosts.
fn world_of(sealed: &Sealed, digest: [u8; 32]) -> World {
    let mut world = World::new();
    world.records.clear();
    world.entries.clear();
    world.states.clear();
    let (a, b) = (gate_tests::A, gate_tests::B);
    let placed = [
        (a_host(), 5, a, digest),
        (c_host(), 6, b, gate_tests::OLD),
        (host(OTHER.0), 7, a, gate_tests::OLD),
        (host(OTHER.1), 8, b, gate_tests::OLD),
    ];
    for (number, partition, color, digest) in placed {
        let hosted = Hosted {
            placement: gate_tests::placed(partition, color),
            digest: Some(digest),
            boot: 1,
            sequence: 1,
            fresh: true,
            reported: true,
            recovery: crate::failover::report::Gauge::known(0, 1),
            schema: crate::failover::report::SCHEMA,
        };
        world.hosts.insert(number, hosted);
    }
    world.put(gate_tests::sixth(OTHER.0, OTHER.1));
    world.put(sealed.record);
    world.entries.insert(sealed.record.shard, sealed.entry);
    world
}

/// One tick of `gate` over `world`, with each restart of the sixth shard in `pending` completed ahead of it as the
/// rollout fixture completes one. Returns the tick's outcome; its admissions of the sixth shard join `pending`
/// and each joins `next`.
fn ticked(
    gate: &mut Gate,
    world: &mut World,
    pending: &mut Vec<Action>,
    next: &mut Vec<(u64, u32)>,
) -> crate::failover::rollout::TickOutcome {
    world.later(20);
    for action in pending.drain(..) {
        world.complete(&action);
    }
    let outcome = gate_tests::tick(gate, world, Vec::new());
    for action in outcome.admitted.iter().filter(|a| a.shard.0 != shard()) {
        pending.push(*action);
        next.push((action.host.get(), action.shard.0.get()));
    }
    outcome
}

/// A's first tenure over the warm volume under the fixture's storage: it reads the warm volume's objects, fills
/// and reads [`FIRST`]'s objects, publishes a checkpoint of its own and stops.
fn first() -> Left {
    let volume = warm_volume_certified(0);
    let mut owner = owner_of(&volume.0);
    let (first, sealed) = staged_over(volume, |stage| first_tenure(stage, &mut owner, &WARM));
    left_by(first, owner, sealed)
}

fn first_under_a_refused_clock() -> Left {
    let volume = VolumeRecord {
        layout: crate::storage::warm_sim::layout(),
        ..fresh_tests::volume_record()
    };
    let store = fresh_tests::store(fresh_tests::shard_record(0), volume);
    let mut owner = owner_of(&store);
    let (first, mut sealed) = staged_fresh_reading(store.clone(), (same, REFUSED_CLOCK), |stage| {
        first_tenure(stage, &mut owner, &[])
    });
    rewrite(&store, |stored| {
        designated(&stored, Target::of(&stored), c_host()).expect("the designation")
    });
    sealed.record = shard_now(&store);
    left_by(first, owner, sealed)
}

fn owner_of(store: &Shared) -> Owner {
    Owner {
        agent: agent_of(a_host(), store),
        link: Box::leak(Box::default()),
    }
}

fn first_tenure(stage: Stage<'_>, owner: &mut Owner, warm: &'static [u8]) -> (Ran, Sealed) {
    let reads = NO_USE_FIRST_READS.with(Cell::get);
    let plan = Plan {
        saved: warm,
        fresh: FIRST.0,
        fills: FIRST.1,
        reads,
        captures: true,
    };
    let mut last = None;
    let linking = (plan, RecoveryStatus::NO_ATTEMPT, a_host(), 1);
    let first = ran(stage, (owner, 0), linking, &mut |sealed| {
        last = Some(sealed);
    });
    assert_eq!(first.exit, Exit::Stopped);
    let filled = (FILLED.iter()).flat_map(|n| std::iter::repeat_n(n, reads));
    let expected: Vec<_> = (warm.iter().chain(filled))
        .map(|&n| (n, Fetched::Complete, written(n)))
        .collect();
    assert_eq!(first.gets, expected, "the first tenure reads the saved set");
    (first, last.expect("a report of the first tenure"))
}

fn left_by(first: Ran, owner: Owner, sealed: Sealed) -> Left {
    Left {
        volume: first.volume,
        registry: first.registry,
        owner,
        sealed,
        end_us: first.end_us,
        incarnations: 1,
    }
}

/// A release: its id, the build A runs ahead of it, and its target.
type Release = (u64, [u8; 32], [u8; 32]);

/// The `Start` of `release` over what `left` holds, and A's restarted tenure under `spec` with the gate ticking at
/// each of its reports and `spec.linger` times behind its stop.
fn wave(left: Left, spec: Spec, (id, from, target): Release) -> (Waved, Left) {
    let Left {
        volume: (store, media),
        registry,
        mut owner,
        sealed,
        end_us,
        incarnations,
    } = left;
    let mut world = world_of(&sealed, from);
    let mut gate = gate_tests::gate();
    world.later(20);
    let command = gate_tests::start(gate_tests::A, gate_tests::release(id, target));
    let started = gate_tests::tick(&mut gate, &mut world, vec![command]);
    let [restart] = started.admitted[..] else {
        panic!("the start admits one restart: {started:?}");
    };
    let admitted_at = (sealed.record.generation, sealed.record.attempts);
    assert_eq!((restart.host, restart.shard.0), (a_host(), shard()));
    assert_eq!((restart.shard.1, restart.shard.2), admitted_at);
    let (mut reads, mut pending, mut next) = (Vec::new(), Vec::new(), Vec::new());
    let waited = ticked(&mut gate, &mut world, &mut pending, &mut next);
    let ahead = (waited.state, waited.reason);

    if let Some(n) = spec.damaged {
        damage(&media, n);
    }
    let carried = Cell::new(RecoveryStatus::NO_ATTEMPT);
    if spec.falls_back {
        let changed = (spec.make)();
        let mut status = carried.get();
        let fallen =
            crate::host::fallback::reach_tests::Host::over((&store, &registry, &media), &changed)
                .run(|brought, _, _, refused| {
                    let Err(unbrought) = brought else {
                        panic!("the load reached Live");
                    };
                    let gate = HostGate::qualified();
                    crate::host::fallback::fall_back(
                        &gate,
                        unbrought,
                        &mut client(&store),
                        refused,
                        &mut status,
                    )
                });
        assert!(
            matches!(fallen, crate::host::fallback::Fallback::Dropped(_)),
            "{fallen:?}"
        );
        if !spec.own_process {
            carried.set(status);
        }
    }
    let base_us = end_us + H;
    let pair = role_pair(Role::Restart, &store);
    let mut last_sealed = None;
    let recovered = store.clone();
    let incarnation = incarnations + 1 + u32::from(spec.falls_back);
    let second = staged_reading_by(
        (registry, pair, false),
        (store.clone(), media),
        (spec.make, 0, spec.clock),
        |disk, arena, fencing_clock, serving| {
            let mut status = carried.get();
            let marks = (&mut status, 0);
            let sequence = recovered_on(
                Role::Restart,
                &recovered,
                disk,
                arena,
                fencing_clock,
                serving,
                marks,
            );
            let acquired = tenure(sequence);
            carried.set(status);
            acquired
        },
        |staged| {
            let stage = staged.unwrap_or_else(|short| panic!("the bring-up ended {short:?}"));
            resync(&mut owner.agent, &store, base_us);
            let hosted = world.hosts.get_mut(&a_host()).expect("A's host");
            hosted.digest = Some(target);
            hosted.boot += 1;
            hosted.sequence += 1;
            let linking = (spec.plan, carried.get(), a_host(), incarnation);
            ran(stage, (&mut owner, base_us), linking, &mut |sealed| {
                last_sealed = Some(sealed);
                NO_USE_LOG.with(|log| log.borrow_mut().push((sealed.entry, sealed.record)));
                world.records.insert(sealed.record.shard, sealed.record);
                world.entries.insert(sealed.record.shard, sealed.entry);
                let outcome = ticked(&mut gate, &mut world, &mut pending, &mut next);
                let bounds = gate_tests::bounds();
                let graded = grade(&restart, &world.observation(), &bounds);
                reads.push(Read {
                    served: sealed.entry.served,
                    read_defects: sealed.entry.read_defects,
                    load_refused: sealed.entry.load_refusal.is_some(),
                    retained: (sealed.entry.retention).map(|kept| (kept.installed, kept.omitted)),
                    grade: graded,
                    state: outcome.state,
                    reason: outcome.reason,
                    unreleased: gate.unreleased().any(|action| action.id == restart.id),
                });
            })
        },
    );
    let mut last = (State::Idle, None);
    for _ in 0..spec.linger {
        let outcome = ticked(&mut gate, &mut world, &mut pending, &mut next);
        last = (outcome.state, outcome.reason);
    }
    let left = Left {
        volume: second.volume.clone(),
        registry: second.registry.clone(),
        owner,
        sealed: last_sealed.expect("a report of the restarted tenure"),
        end_us: second.end_us,
        incarnations: incarnation,
    };
    let fills = usize::from(spec.plan.fills);
    if !NO_USE_OVERSIZE.with(Cell::get) {
        assert_eq!(second.filled, vec![true; fills], "each FILL published");
    }
    let waved = Waved {
        ahead,
        second,
        reads,
        next,
        last,
    };
    (waved, left)
}

/// A transfer of A's shard to C over what `left` holds, and C's tenure under `spec`. The gate admits the transfer
/// on a `Handoff`. A raw write commits the record [`transferred`] gives, the rollout fixture reports A's exit, and
/// C restarts through its lineage arm under `spec`'s storage. A second raw write names A standby by the record
/// [`designated`] gives, and the gate ticks at each report C's agent seals and `spec.linger` times behind C's
/// stop.
fn handed(left: Left, spec: Spec) -> Waved {
    let Left {
        volume: (store, media),
        registry,
        sealed,
        end_us,
        ..
    } = left;
    let mut world = world_of(&sealed, gate_tests::OLD);
    let mut gate = gate_tests::gate();
    world.later(20);
    let read = sealed.record;
    let command = Command::Handoff {
        id: gate_tests::operation(9),
        shard: read.shard,
        generation: read.generation,
        attempts: read.attempts,
    };
    let started = gate_tests::tick(&mut gate, &mut world, vec![command]);
    let [transfer] = started.admitted[..] else {
        panic!("the handoff admits one transfer: {started:?}");
    };
    let target = ActionKind::Transfer { target: c_host() };
    assert_eq!((transfer.host, transfer.kind), (a_host(), target));
    let (mut reads, mut pending, mut next) = (Vec::new(), Vec::new(), Vec::new());
    let waited = ticked(&mut gate, &mut world, &mut pending, &mut next);
    let ahead = (waited.state, waited.reason);
    rewrite(&store, |stored| {
        let outgoing = (shard(), Target::of(&stored));
        transferred(&stored, outgoing, c_host()).expect("the transfer's record")
    });
    world.complete(&transfer);

    let mut owner = Owner {
        agent: agent_of(c_host(), &store),
        link: Box::leak(Box::default()),
    };
    let base_us = end_us + H;
    let carried = Cell::new(RecoveryStatus::NO_ATTEMPT);
    let recovered = store.clone();
    let second = staged_by(
        (registry, c_pair(), false),
        (store.clone(), media),
        (spec.make, 0),
        |disk, arena, fencing_clock, serving| {
            let mut status = carried.get();
            let records = (recovered.clone(), reached_over(&recovered));
            let device = (disk, arena, fencing_clock);
            let sequence =
                restarted_over(Identity::standby(), records, device, serving, &mut status);
            let acquired = tenure(sequence);
            carried.set(status);
            acquired
        },
        |stage| {
            rewrite(&store, |stored| {
                designated(&stored, Target::of(&stored), a_host()).expect("the designation")
            });
            resync(&mut owner.agent, &store, base_us);
            let linking = (spec.plan, carried.get(), c_host(), 3);
            ran(stage, (&mut owner, base_us), linking, &mut |sealed| {
                world.records.insert(sealed.record.shard, sealed.record);
                world.entries.insert(sealed.record.shard, sealed.entry);
                let outcome = ticked(&mut gate, &mut world, &mut pending, &mut next);
                let bounds = gate_tests::bounds();
                let graded = grade(&transfer, &world.observation(), &bounds);
                reads.push(Read {
                    served: sealed.entry.served,
                    read_defects: sealed.entry.read_defects,
                    load_refused: sealed.entry.load_refusal.is_some(),
                    retained: (sealed.entry.retention).map(|kept| (kept.installed, kept.omitted)),
                    grade: graded,
                    state: outcome.state,
                    reason: outcome.reason,
                    unreleased: gate.unreleased().any(|action| action.id == transfer.id),
                });
            })
        },
    );
    let mut last = (State::Idle, None);
    for _ in 0..spec.linger {
        let outcome = ticked(&mut gate, &mut world, &mut pending, &mut next);
        last = (outcome.state, outcome.reason);
    }
    let fills = usize::from(spec.plan.fills);
    assert_eq!(second.filled, vec![true; fills], "each FILL published");
    Waved {
        ahead,
        second,
        reads,
        next,
        last,
    }
}

fn same() -> Storage<TestPlatform> {
    storage(1)
}

fn chunk_4096() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.record.chunk_len = 4096)
}

fn chunk_16384() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.record.chunk_len = 16384)
}

fn narrow() -> Storage<TestPlatform> {
    storage_of(8, [8, 8])
}

/// The release that restarts A from the first build to the second.
const FORTH: Release = (1, gate_tests::OLD, gate_tests::NEW);
/// The restart of the sixth shard's owner.
const NEXT: (u64, u32) = (OTHER.0, 6);

/// A restart under `make` whose tenure captures, fills `fills` objects and reads each `reads` times.
fn restarted(make: Make, fills: u8, reads: usize) -> Spec {
    Spec {
        make,
        plan: Plan {
            saved: &SAVED,
            fresh: SECOND,
            fills,
            reads,
            captures: true,
        },
        falls_back: false,
        own_process: false,
        clock: TRUSTED,
        damaged: None,
        linger: 6,
    }
}

/// How the restarted tenure's GETs of `saved` ended: those that returned the bytes their FILL wrote, those that
/// ended `IntegrityError` with no byte, and those that found no object.
fn saved_reads(waved: &Waved, saved: &[u8]) -> (usize, usize, usize) {
    let gets = &waved.second.gets[..saved.len()];
    let count =
        |ended: fn(&(u8, Fetched, Vec<u8>)) -> bool| gets.iter().filter(|g| ended(g)).count();
    (
        count(|(n, outcome, bytes)| *outcome == Fetched::Complete && *bytes == written(*n)),
        count(|(_, outcome, bytes)| {
            *outcome == Fetched::Failed(Wire::IntegrityError) && bytes.is_empty()
        }),
        count(|(_, outcome, _)| *outcome == Fetched::Missing),
    )
}

/// The GETs of the restarted tenure's own objects that returned their bytes, of those it sent.
fn fresh_reads(waved: &Waved, saved: &[u8]) -> (usize, usize) {
    let gets = &waved.second.gets[saved.len()..];
    let read = |(n, outcome, bytes): &&(u8, Fetched, Vec<u8>)| {
        *outcome == Fetched::Complete && *bytes == content(*n, *n)
    };
    (gets.iter().filter(read).count(), gets.len())
}

fn last_read(waved: &Waved) -> Read {
    *waved
        .reads
        .last()
        .expect("a report of the restarted tenure")
}

#[test]
fn a_restart_under_the_first_tenure_s_storage_reads_the_saved_set_and_the_wave_goes_on() {
    let (waved, _) = wave(first(), restarted(same, 1, 1), FORTH);
    assert_eq!(waved.ahead, (State::Verifying, Some(Reason::Canary)));
    assert_eq!(waved.second.installed, 10);
    assert_eq!(saved_reads(&waved, &SAVED), (10, 0, 0));
    assert_eq!(fresh_reads(&waved, &SAVED), (1, 1));
    let last = last_read(&waved);
    assert_eq!(
        (last.served, last.read_defects, last.load_refused),
        (Some(11), Some(0), false)
    );
    assert_eq!(
        (last.grade, last.unreleased),
        (Grade::Healthy { full: true }, false)
    );
    assert_eq!(waved.next, [NEXT]);
    assert_eq!(waved.last, (State::Done, None));
}

/// Each report of the tenure holds a read defect, the gate halts at the first as load damage, and the action
/// stays unreleased.
fn halted_on_defects(waved: &Waved) {
    for read in &waved.reads {
        assert!(read.read_defects > Some(0) && read.unreleased, "{read:?}");
        assert_eq!(read.grade, Grade::Unhealthy(Reason::LoadDamage));
        assert_eq!(
            (read.state, read.reason),
            (State::Halted, Some(Reason::LoadDamage))
        );
    }
    assert_eq!(waved.next, []);
    assert_eq!(waved.last, (State::Halted, Some(Reason::LoadDamage)));
}

#[test]
fn a_restart_under_another_chunk_length_halts_the_wave_at_its_first_report_of_a_read_defect() {
    let unpublished = {
        let mut spec = restarted(chunk_4096, 1, 1);
        spec.plan.captures = false;
        spec
    };
    let specs = [
        restarted(chunk_4096, 1, 1),
        restarted(chunk_16384, 1, 1),
        restarted(chunk_4096, 6, 4),
        restarted(chunk_4096, 0, 0),
        unpublished,
    ];
    for spec in specs {
        let (waved, _) = wave(first(), spec, FORTH);
        assert_eq!(
            waved.second.installed, 10,
            "the load installs the saved set"
        );
        assert_eq!(saved_reads(&waved, &SAVED), (0, 10, 0));
        let sent = usize::from(spec.plan.fills) * spec.plan.reads;
        assert_eq!(fresh_reads(&waved, &SAVED), (sent, sent));
        halted_on_defects(&waved);
        let last = last_read(&waved);
        assert_eq!(
            (last.served, last.read_defects),
            (Some(sent as u64), Some(10))
        );
    }
}

#[test]
fn a_restart_back_under_the_first_tenure_s_chunk_length_serves_every_saved_object() {
    const BACK: Release = (2, gate_tests::NEW, gate_tests::OLD);
    for make in [chunk_4096, chunk_16384] {
        let mut forth = restarted(make, 0, 0);
        forth.plan.captures = false;
        let (waved, left) = wave(first(), forth, FORTH);
        assert_eq!(saved_reads(&waved, &SAVED), (0, 10, 0));
        let (back, _) = wave(left, restarted(same, 0, 0), BACK);
        assert_eq!(back.second.installed, 10, "the load installs the saved set");
        assert_eq!(saved_reads(&back, &SAVED), (10, 0, 0));
    }
}

#[test]
fn a_restart_that_reopened_cold_under_a_narrowed_limit_halts_the_wave_as_load_damage() {
    let spec = Spec {
        falls_back: true,
        ..restarted(narrow, 1, 1)
    };
    let (waved, _) = wave(first(), spec, FORTH);
    assert_eq!(waved.second.installed, 0, "the tenure opened cold");
    assert_eq!(saved_reads(&waved, &SAVED), (0, 0, 10));
    assert_eq!(fresh_reads(&waved, &SAVED), (1, 1));
    for read in &waved.reads {
        assert!(read.load_refused && read.unreleased, "{read:?}");
        assert_eq!(read.grade, Grade::Unhealthy(Reason::LoadDamage));
    }
    assert_eq!(last_read(&waved).served, Some(1));
    assert_eq!(waved.next, []);
    assert_eq!(waved.last, (State::Halted, Some(Reason::LoadDamage)));
}

#[test]
fn a_restart_that_reads_one_damaged_saved_object_halts_the_wave_as_load_damage() {
    let spec = Spec {
        damaged: Some(WARM[0]),
        ..restarted(same, 1, 1)
    };
    let (waved, _) = wave(first(), spec, FORTH);
    assert_eq!(waved.second.installed, 10);
    assert_eq!(saved_reads(&waved, &SAVED), (9, 1, 0));
    assert_eq!(fresh_reads(&waved, &SAVED), (1, 1));
    halted_on_defects(&waved);
    let last = last_read(&waved);
    assert_eq!((last.served, last.read_defects), (Some(10), Some(1)));
}

#[test]
fn a_transfer_onto_a_target_under_the_first_tenure_s_storage_reads_the_saved_set_and_is_released() {
    let waved = handed(first(), restarted(same, 1, 1));
    assert_eq!(waved.second.installed, 10);
    assert_eq!(saved_reads(&waved, &SAVED), (10, 0, 0));
    assert_eq!(fresh_reads(&waved, &SAVED), (1, 1));
    assert!(waved.reads.iter().all(|read| !read.unreleased));
    let last = last_read(&waved);
    assert_eq!((last.served, last.read_defects), (Some(11), Some(0)));
    assert_eq!(last.grade, Grade::Healthy { full: true });
}

/// `handed` ticks the fixture's gate past its progress bound.
const PAST_THE_BOUND: usize = 520;

#[test]
fn a_transfer_onto_a_target_that_no_client_asks_stays_unreleased_and_halts_past_the_progress_bound()
{
    let asked = restarted(same, 0, 0);
    let plan = Plan {
        saved: &[],
        ..asked.plan
    };
    let spec = Spec {
        plan,
        linger: PAST_THE_BOUND,
        ..asked
    };
    let waved = handed(first(), spec);
    assert_eq!(waved.second.installed, 10);
    assert_eq!(waved.second.gets.len(), 0);
    let first_report = waved.reads.first().expect("a report of the target");
    assert_eq!(first_report.state, State::Verifying);
    for read in &waved.reads {
        let counted = (read.served, read.grade, read.unreleased);
        assert_eq!(counted, (Some(0), Grade::Inconclusive, true), "{read:?}");
    }
    assert_eq!(waved.next, []);
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    assert_eq!(waved.last, halted);
}

#[test]
fn a_transfer_onto_a_target_under_another_chunk_length_halts_the_gate_and_stays_unreleased() {
    for make in [chunk_4096, chunk_16384] {
        let waved = handed(first(), restarted(make, 1, 1));
        assert_eq!(
            waved.second.installed, 10,
            "the load installs the saved set"
        );
        assert_eq!(saved_reads(&waved, &SAVED), (0, 10, 0));
        assert_eq!(fresh_reads(&waved, &SAVED), (1, 1));
        halted_on_defects(&waved);
        let last = last_read(&waved);
        assert_eq!((last.served, last.read_defects), (Some(1), Some(10)));
    }
}

const RELEASED: &str = "a restart whose tenure holds none of its saved set was released";

/// `release_failures` returns `[RELEASED]` if the gate released the restart of `waved` or admitted a later restart.
fn release_failures(waved: &Waved) -> Vec<&'static str> {
    let released = waved.reads.iter().any(|read| !read.unreleased) || !waved.next.is_empty();
    match released {
        true => vec![RELEASED],
        false => Vec::new(),
    }
}

fn cold_in_its_own_process() -> Waved {
    let spec = Spec {
        falls_back: true,
        own_process: true,
        ..restarted(narrow, 1, 1)
    };
    wave(first(), spec, FORTH).0
}

#[test]
fn a_cold_restart_in_a_process_of_its_own_behind_a_cleared_checkpoint_halts_the_wave_as_load_damage()
 {
    let waved = cold_in_its_own_process();
    assert_eq!(waved.second.installed, 0, "the tenure opened cold");
    assert_eq!(saved_reads(&waved, &SAVED), (0, 0, 10));
    assert_eq!(fresh_reads(&waved, &SAVED), (1, 1));
    for read in &waved.reads {
        assert_eq!((read.load_refused, read.retained), (false, None));
        assert_eq!(read.grade, Grade::Unhealthy(Reason::LoadDamage));
    }
    assert_eq!(last_read(&waved).served, Some(1));
    assert_eq!(release_failures(&waved), Vec::<&str>::new());
    assert_eq!(waved.last, (State::Halted, Some(Reason::LoadDamage)));
}

#[test]
fn control_saved_unread_fails_the_cold_restart_scenario() {
    let waved = gate_tests::with_plant(gate_tests::Plant::SavedUnread, cold_in_its_own_process);
    assert_eq!(
        release_failures(&waved),
        ["a restart whose tenure holds none of its saved set was released"]
    );
    assert_eq!(waved.next, [NEXT]);
    assert_eq!(waved.last, (State::Done, None));
}

const REFUSED_CLOCK: ClockReading = ClockReading::untrusted(Untrusted::UnorderedWriter);
const FILLED: [u8; 6] = [20, 21, 22, 23, 24, 25];

fn restarted_under_a_refused_clock() -> Waved {
    let mut spec = restarted(same, 1, 1);
    spec.clock = REFUSED_CLOCK;
    spec.plan.saved = &FILLED;
    wave(first_under_a_refused_clock(), spec, FORTH).0
}

#[test]
fn a_restart_under_a_refused_clock_halts_the_wave_on_its_omitted_entries_whatever_the_admission_read()
 {
    let plant = gate_tests::Plant::SavedUnread;
    let planted = gate_tests::with_plant(plant, restarted_under_a_refused_clock);
    for waved in [restarted_under_a_refused_clock(), planted] {
        assert_eq!(waved.second.installed, 0);
        assert_eq!(saved_reads(&waved, &FILLED), (0, 0, 6));
        assert_eq!(fresh_reads(&waved, &FILLED), (1, 1));
        for read in &waved.reads {
            assert_eq!(
                (read.load_refused, read.retained),
                (false, Some((Some(0), Some(6))))
            );
            assert_eq!(read.grade, Grade::Unhealthy(Reason::LoadDamage));
        }
        assert_eq!(release_failures(&waved), Vec::<&str>::new());
        assert_eq!(waved.last, (State::Halted, Some(Reason::LoadDamage)));
    }
}

const ABSENT: [u8; 10] = [60, 61, 62, 63, 64, 65, 66, 67, 68, 69];
const ABSENT_THEN_ONE: [u8; 10] = [60, 61, 62, 63, 64, 65, 66, 67, 68, 1];
const HOUR_NS: u64 = 3_600_000_000_000;
const BACK: Release = (2, gate_tests::NEW, gate_tests::OLD);

#[derive(Clone, Copy)]
struct NoUse {
    name: &'static str,
    plan: Plan,
    linger: usize,
    oversize: bool,
    behind: i32,
    life: u64,
    ahead_ns: u64,
    back: bool,
    first_reads: usize,
}

fn no_use_clock(ahead_ns: u64) -> ClockReading {
    ClockReading {
        earliest: TRUSTED.earliest + ahead_ns,
        latest: TRUSTED.latest + ahead_ns,
        ..TRUSTED
    }
}

fn no_use_print(name: &str, waved: &Waved, logged: &[(VolumeEntry, ShardRecord)]) {
    use crate::failover::report::alarm_tests::{entry_rows, fired_on_entries};
    let mut gets: Vec<String> = (waved.second.gets.iter())
        .map(|(n, outcome, bytes)| format!("{n}:{outcome:?}:{}", bytes.len()))
        .collect();
    if gets.len() > 16 {
        let whole = (waved.second.gets.iter()).filter(|get| get.1 == Fetched::Complete);
        let missing = (waved.second.gets.iter()).filter(|get| get.1 == Fetched::Missing);
        gets = vec![format!(
            "{} GETs: {} complete, {} missing",
            gets.len(),
            whole.count(),
            missing.count()
        )];
    }
    println!(
        "PROW {name} installed={} gets=[{}] filled={:?} ahead={:?} next={:?} last={:?} reports={}",
        waved.second.installed,
        gets.join(" "),
        waved.second.filled,
        waved.ahead,
        waved.next,
        waved.last,
        logged.len(),
    );
    let mut before = None;
    for (at, ((entry, record), read)) in logged.iter().zip(&waved.reads).enumerate() {
        let session = session_of(record.generation.get() as u32, record.attempts * 2);
        let own = (record.checkpoint).is_some_and(|named| named.session == session);
        let line = format!(
            "tenure={:?} phase={:?} served={:?} missed={:?} evicted={:?} defects={:?} first_hit_us={:?} \
             fill_us={:?} publication_due={:?} installed_omitted_expired={:?} captures={:?} \
             holds_refused={:?} members_free_slots={:?} entry_checkpoint={:?} record_attempts={} \
             record_names_own={own} grade={:?} state={:?} reason={:?} unreleased={}",
            entry.tenure,
            entry.phase,
            entry.served,
            entry.missed,
            entry.evicted,
            entry.read_defects,
            entry.times.first_hit_us,
            entry.times.fill_us,
            entry.publication_due,
            (entry.retention).map(|kept| (kept.installed, kept.omitted, kept.expired)),
            (entry.captures.refused, entry.captures.abandoned),
            entry.holds_refused,
            (entry.holdings.members, entry.holdings.free_slots),
            entry.checkpoint.map(|named| named.session),
            record.attempts,
            read.grade,
            read.state,
            read.reason,
            read.unreleased,
        );
        let brief = logged.len() > 30 && at > 2 && at + 3 < logged.len();
        let turned =
            |before: &String| before.split(" grade=").nth(1) != line.split(" grade=").nth(1);
        let shown = match brief {
            true => before.as_ref().is_some_and(turned),
            false => before.as_ref() != Some(&line) || at + 1 == logged.len(),
        };
        if shown {
            println!("PREP {name} report={at} {line}");
        }
        before = Some(line);
    }
    if let Some((entry, _)) = logged.first() {
        println!("PENTRY {name} report=0 {entry:?}");
    }
    let tenures: std::collections::BTreeSet<String> = (logged.iter())
        .map(|(entry, _)| format!("{:?}", entry.tenure))
        .collect();
    println!("PTENURES {name} {tenures:?}");
    let entries: Vec<VolumeEntry> = logged.iter().map(|(entry, _)| *entry).collect();
    let (counted, timed) = entry_rows();
    for id in &counted {
        let fired = fired_on_entries(id, &entries);
        if fired == 0 {
            continue;
        }
        let first = (1..=entries.len())
            .find(|upto| fired_on_entries(id, &entries[..*upto]) > 0)
            .expect("a prefix that fires");
        println!(
            "PALARM {name} row={id} fired={fired} first_at_report={} over_reports={}",
            first - 1,
            entries.len()
        );
    }
    println!(
        "PALARMS {name} counted_rows={} timed_rows={} over_reports={}",
        counted.len(),
        timed.len(),
        entries.len()
    );
}

fn no_use_row(row: NoUse) {
    let name = row.name;
    NO_USE_LOG.with(|log| log.borrow_mut().clear());
    NO_USE_LIFE.with(|cell| cell.set(row.life));
    NO_USE_FIRST_READS.with(|cell| cell.set(row.first_reads));
    let spec = Spec {
        plan: row.plan,
        linger: row.linger,
        clock: no_use_clock(row.ahead_ns),
        ..restarted(same, 0, 0)
    };
    let left = first();
    let ahead_entry = left.sealed.entry;
    let ahead_record = left.sealed.record;
    NO_USE_OVERSIZE.with(|cell| cell.set(row.oversize));
    NO_USE_BEHIND.with(|cell| cell.set(row.behind));
    let (waved, left) = wave(left, spec, FORTH);
    NO_USE_OVERSIZE.with(|cell| cell.set(false));
    NO_USE_BEHIND.with(|cell| cell.set(2));
    NO_USE_LIFE.with(|cell| cell.set(u64::MAX));
    NO_USE_FIRST_READS.with(|cell| cell.set(1));
    let logged = NO_USE_LOG.with(|log| log.borrow().clone());
    println!(
        "PAHEAD {name} tenure={:?} served={:?} missed={:?} evicted={:?} first_hit_us={:?} fill_us={:?} \
         members_free_slots={:?} record_attempts={} record_checkpoint={:?}",
        ahead_entry.tenure,
        ahead_entry.served,
        ahead_entry.missed,
        ahead_entry.evicted,
        ahead_entry.times.first_hit_us,
        ahead_entry.times.fill_us,
        (
            ahead_entry.holdings.members,
            ahead_entry.holdings.free_slots
        ),
        ahead_record.attempts,
        ahead_record.checkpoint.map(|named| named.session),
    );
    no_use_print(name, &waved, &logged);
    if row.back {
        NO_USE_LOG.with(|log| log.borrow_mut().clear());
        let returning = Spec {
            clock: no_use_clock(row.ahead_ns),
            ..restarted(same, 0, 0)
        };
        let (back, _) = wave(left, returning, BACK);
        let logged = NO_USE_LOG.with(|log| log.borrow().clone());
        no_use_print(&format!("{name}-back"), &back, &logged);
    }
}

fn no_use(name: &'static str, saved: &'static [u8], fills: u8, reads: usize) -> NoUse {
    NoUse {
        name,
        plan: Plan {
            saved,
            fresh: SECOND,
            fills,
            reads,
            captures: true,
        },
        linger: 6,
        oversize: false,
        behind: 2,
        life: u64::MAX,
        ahead_ns: 0,
        back: false,
        first_reads: 1,
    }
}

#[test]
fn no_use_p_s0() {
    no_use_row(NoUse {
        back: true,
        ..no_use("p-s0", &SAVED, 1, 1)
    });
}

#[test]
fn no_use_p_i0() {
    no_use_row(NoUse {
        linger: PAST_THE_BOUND,
        ..no_use("p-i0", &[], 0, 0)
    });
}

#[test]
fn no_use_p_a0() {
    no_use_row(NoUse {
        linger: PAST_THE_BOUND,
        ..no_use("p-a0", &ABSENT, 0, 0)
    });
}

#[test]
fn no_use_p_a0f() {
    no_use_row(NoUse {
        linger: PAST_THE_BOUND,
        ..no_use("p-a0f", &ABSENT, 2, 0)
    });
}

#[test]
fn no_use_p_a1() {
    no_use_row(no_use("p-a1", &ABSENT_THEN_ONE, 0, 0));
}

#[test]
fn no_use_p_a2() {
    no_use_row(no_use("p-a2", &ABSENT, 2, 1));
}

#[test]
fn no_use_p_a4() {
    no_use_row(NoUse {
        life: HOUR_NS,
        ahead_ns: 2 * HOUR_NS,
        back: true,
        ..no_use("p-a4", &SAVED, 2, 1)
    });
}

#[test]
fn no_use_p_a4_control() {
    no_use_row(NoUse {
        life: HOUR_NS,
        back: true,
        ..no_use("p-a4c", &SAVED, 2, 1)
    });
}

#[test]
fn no_use_p_b0() {
    no_use_row(no_use("p-b0", &SAVED, 0, 0));
}

#[test]
fn no_use_p_b1() {
    let row = no_use("p-b1", &SAVED, 0, 0);
    no_use_row(NoUse {
        plan: Plan {
            captures: false,
            ..row.plan
        },
        linger: PAST_THE_BOUND,
        ..row
    });
}

#[test]
fn no_use_p_b2() {
    no_use_row(NoUse {
        oversize: true,
        ..no_use("p-b2", &SAVED, 2, 0)
    });
}

#[test]
fn no_use_p_long_a0() {
    no_use_row(NoUse {
        behind: 10,
        linger: PAST_THE_BOUND,
        ..no_use("p-long-a0", &ABSENT, 0, 0)
    });
}

#[test]
fn no_use_p_long_i0() {
    no_use_row(NoUse {
        behind: 10,
        linger: PAST_THE_BOUND,
        ..no_use("p-long-i0", &[], 0, 0)
    });
}

#[test]
fn no_use_p_long_a1() {
    no_use_row(NoUse {
        behind: 10,
        ..no_use("p-long-a1", &ABSENT_THEN_ONE, 0, 0)
    });
}

#[test]
fn a_restart_whose_load_ends_six_of_ten_saved_objects_holds_the_wave_at_its_canary() {
    NO_USE_LIFE.with(|cell| cell.set(HOUR_NS));
    let left = first();
    let spec = Spec {
        clock: no_use_clock(2 * HOUR_NS),
        ..restarted(same, 2, 1)
    };
    let (waved, _) = wave(left, spec, FORTH);
    NO_USE_LIFE.with(|cell| cell.set(u64::MAX));
    assert_eq!(waved.second.installed, 4, "the load installs four of ten");
    assert_eq!(saved_reads(&waved, &SAVED), (4, 0, 6));
    assert_eq!(fresh_reads(&waved, &SAVED), (2, 2));
    let last = last_read(&waved);
    assert_eq!(last.retained, Some((Some(4), Some(0))));
    assert_eq!(
        waved.next,
        [],
        "the wave admits the next host behind a restart that answered six of ten saved objects as missing"
    );
}

fn no_use_list(parts: &[(&[u8], usize)]) -> &'static [u8] {
    let mut list = Vec::new();
    for (keys, times) in parts {
        for _ in 0..*times {
            list.extend_from_slice(keys);
        }
    }
    Box::leak(list.into_boxed_slice())
}

fn no_use_ruled(rule_name: &str, share: Option<(u64, u64)>, ended: bool, row: NoUse) {
    use crate::failover::rollout::grade::nu;
    let rule = nu::Rule {
        share,
        on_rollback: false,
        ended,
        latch: rule_name.starts_with("L-"),
        once: (rule_name == "C").then_some(1_000),
    };
    nu::reset((share.is_some() || ended || rule.once.is_some()).then_some(rule));
    let name: &'static str = Box::leak(format!("{}/{rule_name}", row.name).into_boxed_str());
    no_use_row(NoUse { name, ..row });
    let (by_share, by_ended) = nu::HELD.with(Cell::get);
    let read = nu::READ.with(Cell::get);
    println!(
        "PHELD {name} held_by_share={by_share} held_by_ended={by_ended} hits_lost={} read={read:?}",
        nu::hits_lost(1)
    );
    nu::reset(None);
}

type NoUseRule = (&'static str, Option<(u64, u64)>, bool);

const NO_USE_RULES: [NoUseRule; 8] = [
    ("none", None, false),
    ("R-half-100", Some((2, 100)), false),
    ("R-half-1000", Some((2, 1_000)), false),
    ("R-3q-100", Some((3, 100)), false),
    ("R-3q-1000", Some((3, 1_000)), false),
    ("L-half-100", Some((2, 100)), false),
    ("L-3q-100", Some((3, 100)), false),
    ("E", None, true),
];

#[test]
fn no_use_r_short_rows() {
    for (rule_name, share, ended) in NO_USE_RULES {
        let rows = [
            no_use("p-s0", &SAVED, 1, 1),
            no_use("p-a1", &ABSENT_THEN_ONE, 0, 0),
            no_use("p-a2", &ABSENT, 2, 1),
            NoUse {
                life: HOUR_NS,
                ahead_ns: 2 * HOUR_NS,
                ..no_use("p-a4", &SAVED, 2, 1)
            },
            NoUse {
                life: HOUR_NS,
                ..no_use("p-a4c", &SAVED, 2, 1)
            },
        ];
        for row in rows {
            let linger = PAST_THE_BOUND;
            no_use_ruled(rule_name, share, ended, NoUse { linger, ..row });
        }
    }
    for (rule_name, share) in [("R-half-8", Some((2, 8))), ("R-3q-8", Some((3, 8)))] {
        let row = NoUse {
            life: HOUR_NS,
            ahead_ns: 2 * HOUR_NS,
            linger: PAST_THE_BOUND,
            ..no_use("p-a4", &SAVED, 2, 1)
        };
        no_use_ruled(rule_name, share, false, row);
    }
}

#[test]
fn no_use_r_long_rows() {
    let hits = no_use_list(&[(&SAVED, 11)]);
    let lost = no_use_list(&[(&ABSENT, 10)]);
    let scan_1x = no_use_list(&[(&ABSENT, 10), (&SAVED, 10)]);
    let scan_3x = no_use_list(&[(&ABSENT, 30), (&SAVED, 10)]);
    for (rule_name, share, ended) in NO_USE_RULES {
        if rule_name == "R-half-1000" || rule_name == "R-3q-1000" {
            continue;
        }
        let rows = [
            no_use("pl-s0", hits, 1, 1),
            no_use("pl-a2", lost, 2, 5),
            no_use("pl-scan-1x", scan_1x, 0, 0),
            no_use("pl-scan-3x", scan_3x, 0, 0),
            NoUse {
                life: HOUR_NS,
                ahead_ns: 2 * HOUR_NS,
                ..no_use("pl-a4", hits, 2, 5)
            },
        ];
        for row in rows {
            let linger = PAST_THE_BOUND;
            no_use_ruled(rule_name, share, ended, NoUse { linger, ..row });
        }
    }
}

#[test]
fn no_use_once_rows() {
    let hits = no_use_list(&[(&SAVED, 100)]);
    let lost = no_use_list(&[(&ABSENT, 100)]);
    let scan = no_use_list(&[(&ABSENT, 100), (&SAVED, 100)]);
    for rule_name in ["none", "C"] {
        let rows = [
            no_use("pc-s0", hits, 1, 1),
            no_use("pc-a2", lost, 2, 50),
            no_use("pc-scan", scan, 0, 0),
            NoUse {
                life: HOUR_NS,
                ahead_ns: 2 * HOUR_NS,
                ..no_use("pc-a4", hits, 2, 50)
            },
            NoUse {
                life: HOUR_NS,
                ..no_use("pc-a4c", hits, 2, 50)
            },
        ];
        for row in rows {
            let row = NoUse {
                linger: PAST_THE_BOUND,
                first_reads: 166,
                ..row
            };
            no_use_ruled(rule_name, None, false, row);
        }
    }
    no_use_ruled("C", None, false, no_use("pc-short-a4", &SAVED, 2, 1));
}
