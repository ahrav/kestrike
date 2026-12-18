//! The rollout gate grades a cold restart after `fall_back` for each recovery status.

use super::*;
use crate::failover::report::{Ended as Label, VolumeEntry};
use crate::failover::rollout::tests::{self as gate_tests, Hosted, World};
use crate::failover::rollout::{Action, Gate, Grade, Reason, State, grade};
use crate::host::recover_tests::{recovered_on, role_pair, tenure};
use crate::host::serve::tests::content;
use crate::net::Status as Wire;
use crate::net::ownership::session_of;
use crate::storage::owner_fixture::reserve_at;
use crate::storage::warm_sim::storage_of;
use crate::storage::{CacheVersion, EngineBudget, Storage, WorkBudget, WritableFill};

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
    Some(owner.publish_fill(fill, u64::MAX, 2, &mut budget).is_ok())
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
/// host, the incarnation of its process and the exit label its starter gave it.
type Linking = (Plan, RecoveryStatus, Host, u32, Option<Label>);

/// The production duties of one tenure, linked to its host's agent.
fn duties_of<'w>(
    stage: &Stage<'w>,
    link: &'w Link,
    (plan, recovery, serving, incarnation, ended): Linking,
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
        ended,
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
                if let Some(published) = fill_turn(a, storage, filling, (n, &content(n, n))) {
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

#[derive(Clone, Copy)]
struct Spec {
    make: Make,
    plan: Plan,
    falls_back: bool,
    from_no_attempt: bool,
    linger: usize,
}

/// Flips one byte of the body of object `n` where `media` holds it: forty bytes of `n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Read {
    served: Option<u64>,
    read_defects: Option<u64>,
    load_refused: bool,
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
    second: Ran,
    reads: Vec<Read>,
    /// The restarts the gate admitted behind A's, as `(host, shard)`.
    next: Vec<(u64, u32)>,
    /// The state and reason of the last tick.
    last: (State, Option<Reason>),
}

/// The other owner of the wave's color and its standby, on hosts above A's and C's numbers.
const OTHER: (u64, u64) = (9_001, 9_002);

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
    let store = volume.0.clone();
    let mut owner = Owner {
        agent: agent_of(a_host(), &store),
        link: Box::leak(Box::default()),
    };
    let plan = Plan {
        saved: &WARM,
        fresh: FIRST.0,
        fills: FIRST.1,
        reads: 1,
        captures: true,
    };
    let mut last = None;
    let first = staged_over(volume, |stage| {
        let linking = (plan, RecoveryStatus::NO_ATTEMPT, a_host(), 1, None);
        ran(stage, (&mut owner, 0), linking, &mut |sealed| {
            last = Some(sealed);
        })
    });
    assert_eq!(first.exit, Exit::Stopped);
    let expected: Vec<_> = (SAVED.iter())
        .map(|&n| (n, Fetched::Complete, written(n)))
        .collect();
    assert_eq!(first.gets, expected, "the first tenure reads the saved set");
    Left {
        volume: first.volume,
        registry: first.registry,
        owner,
        sealed: last.expect("a report of the first tenure"),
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

    let carried = Cell::new(RecoveryStatus::NO_ATTEMPT);
    let mut label = None;
    if spec.falls_back {
        let changed = (spec.make)();
        let mut status = carried.get();
        let fallen =
            crate::host::fallback::reach_tests::Host::over((&store, &registry, &media), &changed)
                .run(|brought, _, _| {
                    let Err(unbrought) = brought else {
                        panic!("the load reached Live");
                    };
                    let gate = HostGate::qualified();
                    crate::host::fallback::fall_back(
                        &gate,
                        unbrought,
                        &mut client(&store),
                        &mut status,
                    )
                });
        assert!(
            matches!(fallen, crate::host::fallback::Fallback::Dropped(_)),
            "{fallen:?}"
        );
        carried.set(match spec.from_no_attempt {
            true => RecoveryStatus::NO_ATTEMPT,
            false => status,
        });
        label = Some(Label::Held);
    }
    let base_us = end_us + H;
    let pair = role_pair(Role::Restart, &store);
    let (mut reads, mut pending, mut next) = (Vec::new(), Vec::new(), Vec::new());
    let mut last_sealed = None;
    let recovered = store.clone();
    let incarnation = incarnations + 1 + u32::from(spec.falls_back);
    let second = staged_by(
        (registry, pair, false),
        (store.clone(), media),
        (spec.make, 0),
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
        |stage| {
            resync(&mut owner.agent, &store, base_us);
            let hosted = world.hosts.get_mut(&a_host()).expect("A's host");
            hosted.digest = Some(target);
            hosted.boot += 1;
            hosted.sequence += 1;
            let linking = (spec.plan, carried.get(), a_host(), incarnation, label);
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
fn same() -> Storage<TestPlatform> {
    storage(1)
}

/// Eight slots over index shards of four keys, which the saved set of ten objects does not fit.
fn narrow() -> Storage<TestPlatform> {
    storage_of(8, [4, 4])
}

/// The release that restarts A from the first build to the second, and the one that restarts it back.
const FORTH: Release = (1, gate_tests::OLD, gate_tests::NEW);
/// Ticks of 20 µs that pass the rollout fixture's progress bound of 10,000 µs.
const PAST_PROGRESS: usize = 700;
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
        from_no_attempt: false,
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

fn reopened_cold(from_no_attempt: bool, fills: u8, linger: usize) -> Waved {
    let spec = Spec {
        falls_back: true,
        from_no_attempt,
        linger,
        ..restarted(narrow, fills, usize::from(fills))
    };
    let (waved, left) = wave(first(), spec, FORTH);
    assert_eq!(waved.second.installed, 0, "the tenure opened cold");
    assert_eq!(saved_reads(&waved, &SAVED), (0, 0, 10));
    let entry = left.sealed.entry;
    assert_eq!(
        (entry.ended, entry.retention, entry.read_defects),
        (Some(Label::Held), None, Some(0))
    );
    assert_eq!(entry.load_refusal.is_none(), from_no_attempt);
    waved
}

#[test]
fn a_cold_restart_given_the_status_fall_back_wrote_halts_the_wave_as_load_damage() {
    let waved = reopened_cold(false, 1, 6);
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
fn a_cold_restart_given_no_attempt_is_released_on_its_first_read_and_the_next_owner_is_admitted() {
    let waved = reopened_cold(true, 1, 6);
    assert_eq!(fresh_reads(&waved, &SAVED), (1, 1));
    for read in &waved.reads {
        assert!(!read.load_refused, "{read:?}");
        match read.served {
            Some(0) => assert_eq!((read.grade, read.unreleased), (Grade::Inconclusive, true)),
            _ => assert_eq!(
                (read.grade, read.unreleased),
                (Grade::Healthy { full: true }, false)
            ),
        }
    }
    assert_eq!(last_read(&waved).served, Some(1));
    assert_eq!(waved.next, [NEXT]);
    assert_eq!(waved.last, (State::Done, None));
}

#[test]
fn a_cold_restart_given_no_attempt_that_serves_no_read_halts_at_the_progress_bound() {
    let waved = reopened_cold(true, 0, PAST_PROGRESS);
    for read in &waved.reads {
        assert_eq!((read.served, read.grade), (Some(0), Grade::Inconclusive));
        assert!(!read.load_refused && read.unreleased, "{read:?}");
    }
    assert_eq!(waved.next, []);
    assert_eq!(
        waved.last,
        (State::Halted, Some(Reason::ProgressUnverified))
    );
}

#[test]
fn a_restart_under_the_first_tenure_s_storage_reads_the_saved_set_and_the_wave_goes_on() {
    let (waved, left) = wave(first(), restarted(same, 1, 1), FORTH);
    assert_eq!(waved.second.installed, 10);
    assert_eq!(saved_reads(&waved, &SAVED), (10, 0, 0));
    assert_eq!(fresh_reads(&waved, &SAVED), (1, 1));
    let last = last_read(&waved);
    assert_eq!((last.served, last.load_refused), (Some(11), false));
    assert_eq!(
        (last.grade, last.unreleased),
        (Grade::Healthy { full: true }, false)
    );
    assert_eq!(left.sealed.entry.ended, None);
    assert_eq!(waved.next, [NEXT]);
    assert_eq!(waved.last, (State::Done, None));
}
