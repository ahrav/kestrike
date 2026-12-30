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

/// What a tenure's client asks for: one GET of each object of `saved`, then `fills` objects of the tenure's own
/// from `fresh` up, each filled and read `reads` times.
#[derive(Clone, Copy)]
struct Plan {
    saved: &'static [u8],
    fresh: u8,
    fills: u8,
    reads: usize,
    life_ns: u64,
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
    life_ns: u64,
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
    Some(owner.publish_fill(fill, life_ns, 2, &mut budget).is_ok())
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
                let object = (n, &content(n, n)[..]);
                if let Some(published) = fill_turn(a, storage, filling, object, plan.life_ns) {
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
                finished.set(behind.get() >= 2);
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
    world.entry(6).served = Some(10);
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
        world.entry(6).served = Some(10);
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
    first_with(1, u64::MAX)
}

fn first_with(reads: usize, life_ns: u64) -> Left {
    let volume = warm_volume_certified(0);
    let mut owner = owner_of(&volume.0);
    let (first, sealed) = staged_over(volume, |stage| {
        first_tenure(stage, &mut owner, &WARM, (reads, life_ns))
    });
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
        first_tenure(stage, &mut owner, &[], (1, u64::MAX))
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

fn first_tenure(
    stage: Stage<'_>,
    owner: &mut Owner,
    warm: &'static [u8],
    (reads, life_ns): (usize, u64),
) -> (Ran, Sealed) {
    let plan = Plan {
        saved: warm,
        fresh: FIRST.0,
        fills: FIRST.1,
        reads,
        life_ns,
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
    assert_eq!(second.filled, vec![true; fills], "each FILL published");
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
            life_ns: u64::MAX,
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
    assert_eq!(waved.last, (State::Done, Some(Reason::HitsUnread)));
}

const HOUR_NS: u64 = 3_600_000_000_000;

fn a_thousand_gets_behind_a_thousand(clock_ahead_ns: u64) -> Waved {
    let mut spec = restarted(same, 2, 50);
    spec.plan.saved = Box::leak(SAVED.repeat(100).into_boxed_slice());
    spec.clock = ClockReading {
        earliest: TRUSTED.earliest + clock_ahead_ns,
        latest: TRUSTED.latest + clock_ahead_ns,
        ..TRUSTED
    };
    wave(first_with(166, HOUR_NS), spec, FORTH).0
}

#[test]
fn a_restart_whose_load_ends_six_of_ten_saved_objects_halts_the_wave_at_its_thousandth_get() {
    let kept = a_thousand_gets_behind_a_thousand(0);
    assert_eq!(kept.second.installed, 10);
    assert_eq!(last_read(&kept).served, Some(1_100));
    assert_eq!(kept.next, [NEXT]);
    assert_eq!(kept.last, (State::Done, None));

    let lost = a_thousand_gets_behind_a_thousand(2 * HOUR_NS);
    assert_eq!(lost.second.installed, 4, "the load installs four of ten");
    let saved = lost.second.gets[..1_000].iter();
    let missing = saved.filter(|(_, outcome, _)| *outcome == Fetched::Missing);
    assert_eq!(missing.count(), 600);
    assert_eq!(last_read(&lost).retained, Some((Some(4), Some(0))));
    assert_eq!(last_read(&lost).served, Some(500));
    assert_eq!(lost.next, [NEXT], "the first report releases the canary");
    assert_eq!(lost.last, (State::Halted, Some(Reason::HitsLost)));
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
    assert_eq!(waved.last, (State::Done, Some(Reason::HitsUnread)));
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

fn roads_spec(saved: Vec<u8>, fills: u8, reads: usize, clock_ahead_ns: u64) -> Spec {
    let mut spec = restarted(same, fills, reads);
    spec.plan.saved = Box::leak(saved.into_boxed_slice());
    spec.clock = ClockReading {
        earliest: TRUSTED.earliest + clock_ahead_ns,
        latest: TRUSTED.latest + clock_ahead_ns,
        ..TRUSTED
    };
    spec
}

fn scanned(for_each_hit: usize) -> Vec<u8> {
    let round = for_each_hit + 1;
    (0..1_000)
        .map(|at| match at % round {
            0 => SAVED[(at / round) % SAVED.len()],
            _ => ABSENT[at % ABSENT.len()],
        })
        .collect()
}

fn roads_sealed(name: &str, spec: Spec) {
    let (waved, left) = wave(first_with(166, HOUR_NS), spec, FORTH);
    let entry = left.sealed.entry;
    let gets = &waved.second.gets;
    let complete = gets
        .iter()
        .filter(|(_, outcome, _)| *outcome == Fetched::Complete);
    let missing = gets
        .iter()
        .filter(|(_, outcome, _)| *outcome == Fetched::Missing);
    let first_lost = (waved.reads.iter()).position(|read| read.reason == Some(Reason::HitsLost));
    println!(
        "ROW|P|{name}|last {:?}|next {:?}|reports {} first hits-lost at {first_lost:?}|GETs {} complete {} missing {}|\
         served {:?} missed {:?} evicted {:?}|installed omitted expired {:?}|members {:?}|fill_us set {}",
        waved.last,
        waved.next,
        waved.reads.len(),
        gets.len(),
        complete.count(),
        missing.count(),
        entry.served,
        entry.missed,
        entry.evicted,
        (entry.retention).map(|kept| (kept.installed, kept.omitted, kept.expired)),
        entry.holdings.members,
        entry.times.fill_us.is_some(),
    );
}

#[test]
fn roads_p_sound() {
    roads_sealed(
        "sound, 1,000 GETs of the saved set, two fills",
        roads_spec(SAVED.repeat(100), 2, 50, 0),
    );
}

#[test]
fn roads_p_load_ends_six_of_ten() {
    let spec = roads_spec(SAVED.repeat(100), 2, 50, 2 * HOUR_NS);
    roads_sealed("the load ends six of ten, two fills", spec);
}

#[test]
fn roads_p_scan_three_times() {
    roads_sealed(
        "sound, a scan three times the hits, no fill",
        roads_spec(scanned(3), 0, 0, 0),
    );
}

#[test]
fn roads_p_scan_three_times_with_fills() {
    roads_sealed(
        "sound, a scan three times the hits, two fills",
        roads_spec(scanned(3), 2, 50, 0),
    );
}

#[test]
fn roads_p_scan_as_large() {
    roads_sealed(
        "sound, a scan as large as the hits, no fill",
        roads_spec(scanned(1), 0, 0, 0),
    );
}

#[test]
fn roads_p_scan_alone() {
    roads_sealed(
        "sound, 1,000 GETs of keys nobody stored",
        roads_spec(ABSENT.repeat(100), 0, 0, 0),
    );
}

fn roads_counts(name: &str, waved: &Waved, entry: &VolumeEntry) {
    println!(
        "ROW|P2|{name}|last {:?}|next {:?}|served {:?} missed {:?}|installed omitted expired {:?}|members {:?}",
        waved.last,
        waved.next,
        entry.served,
        entry.missed,
        (entry.retention).map(|kept| (kept.installed, kept.omitted, kept.expired)),
        entry.holdings.members,
    );
}

fn roads_second_try(returns_under_ns: u64) -> [(State, Option<Reason>); 3] {
    let spec = |fresh: u8, clock_ahead_ns: u64| {
        let mut spec = roads_spec(SAVED.repeat(100), 2, 50, clock_ahead_ns);
        spec.plan.fresh = fresh;
        spec
    };
    let (first, left) = wave(first_with(166, HOUR_NS), spec(SECOND, 2 * HOUR_NS), FORTH);
    roads_counts(
        "the first build: its load ends six of ten",
        &first,
        &left.sealed.entry,
    );
    let back = (2, gate_tests::NEW, gate_tests::OLD);
    let (returned, left) = wave(left, spec(50, returns_under_ns), back);
    roads_counts(
        "the return over what the build left",
        &returned,
        &left.sealed.entry,
    );
    let again = (3, gate_tests::OLD, gate_tests::NEW);
    let (second, left) = wave(left, spec(70, 2 * HOUR_NS), again);
    roads_counts(
        "the second build, the same clock",
        &second,
        &left.sealed.entry,
    );
    [first.last, returned.last, second.last]
}

#[test]
fn roads_p_second_try() {
    let ends = roads_second_try(2 * HOUR_NS);
    println!("ROW|P2|ends|{ends:?}");
}
