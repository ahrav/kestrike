//! The cases exercise warm-volume host startup with a fresh [`DaemonClock`] reader per start.
//!
//! A warm load samples the clock once. The reader trusts a snapshot only if the writer's `as_of` is at or after reader construction. [`under`] constructs each stage's reader after recovery and before bring-up, then advances the host's monotonic clock by [`ROUND_NS`] per round. [`supervised`] retries after backoff until a start reaches `Live`. The `control_` cases use [`unwaited`] to attach immediately.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::host::serve::CLOCK_WAIT_OFF;
use crate::host::serve::loop_tests::{
    FALLEN, PROVIDER, ROUND_LIMIT, ROUND_START, ROUND_US, TRUSTED, staged_reading_on,
};
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};
use crate::storage::portable::daemon_sim::{DaemonClock, Writer};
use crate::storage::portable::scripted::TEST_EARLIEST;
use crate::storage::portable::{Reading, Trust};
use crate::storage::{PhysicalClock, Untrusted};

const ROUND_NS: u64 = ROUND_US * 1_000;
const SECOND_NS: u64 = 1_000_000_000;
/// The host's monotonic clock at the first start of a case.
const BOOTED_NS: u64 = 100 * SECOND_NS;
/// The coarse clock's tick on a kernel of 100 ticks a second.
const TICK_NS: u64 = 10_000_000;

type HostClock = Arc<AtomicU64>;

/// A provider that records the host's clock and the verdict at each reading.
struct Logged {
    inner: Box<dyn PhysicalClock>,
    now: HostClock,
    reads: Rc<RefCell<Vec<(u64, Trust)>>>,
}

impl crate::storage::portable::clock_seal::Sealed for Logged {}

impl PhysicalClock for Logged {
    fn scale(&self) -> crate::storage::ClockScale {
        self.inner.scale()
    }

    fn read(&mut self) -> Reading {
        let reading = self.inner.read();
        let at = self.now.load(Ordering::Relaxed);
        self.reads.borrow_mut().push((at, reading.trust));
        reading
    }
}

/// What one stage under [`under`] showed.
#[derive(Debug, Default)]
struct Seen {
    /// The host's clock at the reader's construction.
    constructed: u64,
    /// The host's clock and the verdict at each reading of the provider.
    reads: Vec<(u64, Trust)>,
    /// The fallback's answer with the owner's open reason, where the bring-up ended short of `Live`.
    fallen: Vec<String>,
}

/// Runs `body` with every stage's volume clock a reader constructed over `writer` between the stage's recovery
/// sequence and its bring-up, `lead_ns` of the host's clock ahead of the bring-up.
fn under<R>(now: &HostClock, writer: Writer, lead_ns: u64, body: impl FnOnce() -> R) -> (R, Seen) {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            PROVIDER.with(|make| make.replace(None));
            ROUND_START.with(|observer| observer.replace(None));
            FALLEN.with(|fallen| fallen.replace(None));
            ROUND_LIMIT.set(20_000);
        }
    }
    let _cleared = Cleared;
    // A bring-up that waits for its provider runs up to 40,000 rounds ahead of its attach.
    ROUND_LIMIT.set(100_000);
    let reads = Rc::new(RefCell::new(Vec::new()));
    let constructed = Rc::new(Cell::new(0));
    let (clock, log, at) = (Arc::clone(now), Rc::clone(&reads), Rc::clone(&constructed));
    PROVIDER.with(|make| {
        make.replace(Some(Box::new(move || {
            at.set(clock.load(Ordering::Relaxed));
            let inner = DaemonClock::constructed(&clock, writer);
            clock.fetch_add(lead_ns, Ordering::Relaxed);
            Box::new(Logged {
                inner,
                now: Arc::clone(&clock),
                reads: Rc::clone(&log),
            })
        })))
    });
    let clock = Arc::clone(now);
    ROUND_START.with(|observer| {
        observer.replace(Some(Box::new(move |_, _| {
            clock.fetch_add(ROUND_NS, Ordering::Relaxed);
        })))
    });
    FALLEN.with(|fallen| fallen.replace(Some(Vec::new())));
    let ran = body();
    let seen = Seen {
        constructed: constructed.get(),
        reads: reads.borrow().clone(),
        fallen: FALLEN.with(|fallen| fallen.borrow().clone().unwrap_or_default()),
    };
    (ran, seen)
}

/// Runs `body` with [`CLOCK_WAIT_OFF`] set.
fn unwaited<R>(body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            CLOCK_WAIT_OFF.set(false);
        }
    }
    let _cleared = Cleared;
    CLOCK_WAIT_OFF.set(true);
    body()
}

/// A writer of `period_ns` whose next update lands `gap_ns` behind the instant `now` reads.
fn writer_ahead(now: &HostClock, period_ns: u64, gap_ns: u64, tick_ns: u64) -> Writer {
    let next = now.load(Ordering::Relaxed) + gap_ns;
    Writer {
        period_ns,
        phase_ns: next % period_ns,
        tick_ns,
        ordered: true,
    }
}

fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 0,
        start_us: 0,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).expect("the supervisor's constants")
}

/// What a run of starts under the supervisor's backoff showed.
#[derive(Debug, Default)]
struct Supervised {
    starts: u32,
    /// The open reason of each start that ended short of `Live`, with its count.
    held: BTreeMap<String, u32>,
    /// The answers of the start that reached `Live`.
    live: Option<BTreeMap<u8, Got>>,
    /// The host's clock from the first start to the last start's end.
    elapsed_ns: u64,
    /// The span from the reader's construction to its first reading, for each start.
    sampled_ns: Vec<u64>,
    /// The span of the host's clock each held start took.
    ran_ns: Vec<u64>,
}

/// Starts the owner's host over `volume` until a start reaches `Live` or `limit` starts ended short of it. Each
/// start that ends short of `Live` is followed by the supervisor's backoff for its streak and by `jitter_ns()`.
fn supervised_with(
    volume: &(Shared, Media),
    now: &HostClock,
    (writer, lead_ns): (Writer, u64),
    limit: u32,
    mut jitter_ns: impl FnMut() -> u64,
) -> Supervised {
    let policy = policy();
    let began = now.load(Ordering::Relaxed);
    let mut run = Supervised::default();
    while run.starts < limit && run.live.is_none() {
        let started = now.load(Ordering::Relaxed);
        let (opened, seen) = under(now, writer, lead_ns, || restart(&volume.0, &volume.1));
        run.starts += 1;
        if let Some((at, _)) = seen.reads.first() {
            run.sampled_ns.push(at - seen.constructed);
        }
        match opened {
            Opened::Live { served, .. } => run.live = Some(served),
            Opened::Short { exit, outcome } => {
                let reason = (seen.fallen.first().cloned())
                    .unwrap_or_else(|| format!("{exit} with {outcome}"));
                *run.held.entry(reason).or_default() += 1;
                run.ran_ns.push(now.load(Ordering::Relaxed) - started);
                let backoff_ns = policy.backoff_us(run.starts) * 1_000;
                now.fetch_add(backoff_ns + jitter_ns(), Ordering::Relaxed);
            }
            Opened::Panicked(panic) => panic!("a start panicked: {panic}"),
        }
    }
    run.elapsed_ns = now.load(Ordering::Relaxed) - began;
    run
}

fn supervised(
    volume: &(Shared, Media),
    now: &HostClock,
    writer: Writer,
    lead_ns: u64,
    limit: u32,
) -> Supervised {
    supervised_with(volume, now, (writer, lead_ns), limit, || 0)
}

/// One whole tenure over `volume`, from the choices of `seed`.
fn whole(based: &Based, volume: (Shared, Media), held: &Held, seed: u64) -> Left {
    let left = tenure(
        volume,
        held,
        &mut Choices::of(seed),
        &mut { based.fills + 4096 * seed },
        PLAIN,
        &based.acquire,
        None,
    )
    .expect("the tenure");
    assert!(!left.acked.is_empty(), "seed {seed}: the tenure mutated");
    left
}

/// The warm volume behind one earlier tenure and one whole tenure of `seed`, with that tenure's ledger.
fn stopped(seed: u64) -> (Left, Based) {
    let based = based(seed, 1, None).expect("the warm volume");
    let left = whole(&based, from(&based), &based.held, seed);
    (left, based)
}

const FLOOR: &str = "Held(Cause) after LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=NoWriterUpdate";

#[test]
fn control_a_warm_start_that_samples_inside_the_reader_s_floor_is_held_for_the_clock_and_writes_no_device_byte()
 {
    let (left, based) = stopped(1);
    let volume = (copied_store(&left.store), copied_media(&left.media));
    let now: HostClock = Arc::new(AtomicU64::new(BOOTED_NS));
    let before = (stored_record(&volume.0), volume.1.borrow().clone());
    let writer = writer_ahead(&now, SECOND_NS, SECOND_NS / 2, TICK_NS);
    let start = || unwaited(|| restart(&volume.0, &volume.1));
    let (opened, seen) = under(&now, writer, 0, start);
    assert!(matches!(opened, Opened::Short { .. }), "{opened:?}");
    assert_eq!(seen.fallen, [FLOOR], "{seen:?}");
    assert_eq!(seen.reads.len(), 1, "the load samples once: {seen:?}");
    let after = stored_record(&volume.0);
    assert_eq!(after.attempts, before.0.attempts + 1);
    assert_eq!(after.checkpoint, before.0.checkpoint);
    assert!(
        *volume.1.borrow() == before.1,
        "the held start wrote the device"
    );
    let (opened, seen) = under(&now, writer, SECOND_NS, start);
    let Opened::Live { served, .. } = opened else {
        panic!("{opened:?} {seen:?}");
    };
    let (prefix, marks) = judged(&left, &based.held, &served);
    assert_eq!((prefix, marks), (Some(left.acked.len()), Vec::new()));
}

#[test]
fn control_each_restart_of_the_supervisor_meets_the_floor_of_its_own_reader() {
    let (left, based) = stopped(2);
    let volume = (copied_store(&left.store), copied_media(&left.media));
    let now: HostClock = Arc::new(AtomicU64::new(BOOTED_NS));
    let writer = writer_ahead(&now, SECOND_NS, SECOND_NS / 2, TICK_NS);
    let attempts = stored_record(&volume.0).attempts;
    let run = unwaited(|| supervised(&volume, &now, writer, 0, 12));
    assert_eq!(run.starts, 12, "{run:?}");
    assert_eq!(run.held.get(FLOOR), Some(&12), "{run:?}");
    assert_eq!(stored_record(&volume.0).attempts, attempts + 12);
    let run = unwaited(|| supervised(&volume, &now, writer, SECOND_NS, 12));
    assert_eq!((run.starts, run.held.len()), (1, 0), "{run:?}");
    let served = run.live.expect("the start reached Live");
    let (prefix, marks) = judged(&left, &based.held, &served);
    assert_eq!((prefix, marks), (Some(left.acked.len()), Vec::new()));
}

/// A rolling tenure under a reader constructed one period ahead of its bring-up, and the volume it left.
fn rolled_under(now: &HostClock, writer: Writer) -> (Left, Based, (Shared, Media)) {
    let based = based(1, 1, None).expect("the warm volume");
    let (left, _) = under(now, writer, SECOND_NS, || {
        rolled(&based, (REFUSALS, SLOTS), None)
    });
    let left = left.expect("the rolling tenure");
    assert_eq!(left.ended, PLANNED);
    let volume = (copied_store(&left.store), copied_media(&left.media));
    (left, based, volume)
}

#[test]
fn control_the_start_behind_a_roll_is_held_for_the_floor_of_its_reader() {
    let now: HostClock = Arc::new(AtomicU64::new(BOOTED_NS));
    let writer = writer_ahead(&now, SECOND_NS, SECOND_NS / 2, TICK_NS);
    let (_, _, volume) = rolled_under(&now, writer);
    let run = unwaited(|| supervised(&volume, &now, writer, 0, 8));
    assert_eq!(run.held.get(FLOOR), Some(&8), "{run:?}");
}

#[test]
fn a_bring_up_that_waits_for_its_provider_opens_warm_at_its_first_start() {
    let (left, based) = stopped(1);
    let volume = (copied_store(&left.store), copied_media(&left.media));
    let now: HostClock = Arc::new(AtomicU64::new(BOOTED_NS));
    let attempts = stored_record(&volume.0).attempts;
    let writer = writer_ahead(&now, 2 * SECOND_NS, SECOND_NS, TICK_NS);
    let (opened, seen) = under(&now, writer, 0, || restart(&volume.0, &volume.1));
    let Opened::Live { served, .. } = opened else {
        panic!("{opened:?} {seen:?}");
    };
    let (prefix, marks) = judged(&left, &based.held, &served);
    assert_eq!((prefix, marks), (Some(left.acked.len()), Vec::new()));
    assert_eq!(stored_record(&volume.0).attempts, attempts + 1);
    let trusted = |(_, trust): &&(u64, Trust)| *trust == Trust::Trusted;
    let first = seen.reads.iter().find(trusted).expect("a trusted reading");
    let waited = first.0 - seen.constructed;
    assert!(
        (SECOND_NS..SECOND_NS + TICK_NS + ROUND_NS).contains(&waited),
        "the wait ends at the writer's next update: {waited}"
    );
}

#[test]
fn the_start_behind_a_roll_waits_for_its_provider_and_serves_the_whole_ledger() {
    let now: HostClock = Arc::new(AtomicU64::new(BOOTED_NS));
    let writer = writer_ahead(&now, SECOND_NS, SECOND_NS / 2, TICK_NS);
    let (left, based, volume) = rolled_under(&now, writer);
    let run = supervised(&volume, &now, writer, 0, 8);
    assert_eq!((run.starts, run.held.len()), (1, 0), "{run:?}");
    let served = run.live.expect("the start reached Live");
    let (prefix, marks) = judged(&left, &based.held, &served);
    assert_eq!((prefix, marks), (Some(left.acked.len()), Vec::new()));
}

const ORDER: &str = "Held(Cause) after LoadRefusal::Unrestorable cause=Clock reason=WriterOrder sub_reason=UnorderedWriter";

#[test]
fn a_bring_up_under_a_provider_that_never_trusts_ends_held_behind_its_wait() {
    let (left, _) = stopped(1);
    let volume = (copied_store(&left.store), copied_media(&left.media));
    let now: HostClock = Arc::new(AtomicU64::new(BOOTED_NS));
    let media = volume.1.borrow().clone();
    let writer = Writer {
        ordered: false,
        ..writer_ahead(&now, SECOND_NS, SECOND_NS / 2, TICK_NS)
    };
    let (opened, seen) = under(&now, writer, 0, || restart(&volume.0, &volume.1));
    assert!(matches!(opened, Opened::Short { .. }), "{opened:?}");
    assert_eq!(seen.fallen, [ORDER], "{seen:?}");
    let waited = seen.reads.last().expect("a reading").0 - seen.constructed;
    let bound = crate::host::serve::CLOCK_WAIT_US * 1_000;
    assert!(
        (bound..bound + SECOND_NS / 100).contains(&waited),
        "the wait ends at its bound: {waited}"
    );
    assert!(
        *volume.1.borrow() == media,
        "the held start wrote the device"
    );
}

/// A same-host restart whose volume clock repeats `reading`, with the fallback's answers where it ended short of
/// `Live`.
fn restart_reading(store: &Shared, media: &Media, reading: Reading) -> (Opened, Vec<String>) {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            FALLEN.with(|fallen| fallen.replace(None));
        }
    }
    let _cleared = Cleared;
    FALLEN.with(|fallen| fallen.replace(Some(Vec::new())));
    let registry = crate::host::recover_tests::own_holds();
    let volume = (store.clone(), media.clone());
    let ran = crate::sim::unwind::caught(|| {
        staged_reading_on(volume, registry, reading, |staged| match staged {
            Err((exit, outcome)) => Opened::Short {
                exit: format!("{exit:?}"),
                outcome: format!("{outcome:?}"),
            },
            Ok(stage) => read_keys(stage),
        })
    });
    let fallen = FALLEN.with(|fallen| fallen.borrow().clone().unwrap_or_default());
    (ran.unwrap_or_else(Opened::Panicked), fallen)
}

/// A provider that repeats `reading` until the running tenure's serving round `distrust`, and reads untrusted from
/// that round on.
struct Fixed {
    reading: Reading,
    distrust: u64,
}

impl crate::storage::portable::clock_seal::Sealed for Fixed {}

impl PhysicalClock for Fixed {
    fn scale(&self) -> crate::storage::ClockScale {
        crate::storage::ClockScale::UtcSmeared
    }

    fn read(&mut self) -> Reading {
        let (first, now) = ROUNDS.get();
        if first != u64::MAX && now >= first && now - first >= self.distrust {
            Reading::untrusted(Untrusted::Stale)
        } else {
            self.reading
        }
    }
}

/// Runs `body` with every stage's volume clock a [`Fixed`] of `reading` and `distrust`.
fn fixed<R>(reading: Reading, distrust: u64, body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            PROVIDER.with(|make| make.replace(None));
        }
    }
    let _cleared = Cleared;
    PROVIDER.with(|make| {
        make.replace(Some(Box::new(move || {
            Box::new(Fixed { reading, distrust })
        })))
    });
    ROUNDS.set((u64::MAX, 0));
    body()
}

/// The trusted reading two milliseconds wide whose earliest bound lies `ms` behind the fixture's.
fn reading_at(ms: u64) -> Reading {
    let earliest = TEST_EARLIEST + ms * 1_000_000;
    Reading {
        earliest,
        latest: earliest + 2_000_000,
        trust: Trust::Trusted,
    }
}

/// The keys whose last mutation in `acked` is a FILL.
fn filled_last(acked: &[Mutation]) -> Vec<u8> {
    let mut last = BTreeMap::new();
    for mutation in acked {
        match mutation {
            Mutation::Fill(n, _) => last.insert(*n, true),
            Mutation::Invalidate(n) => last.insert(*n, false),
        };
    }
    let filled = last.into_iter().filter(|(_, fill)| *fill);
    filled.map(|(n, _)| n).collect()
}

/// The keys of `state` a restart under `reading` serves with their bytes, and those it reads missing.
fn answered(left: &Left, state: &Held, reading: Reading) -> (Vec<u8>, Vec<u8>) {
    let volume = (copied_store(&left.store), copied_media(&left.media));
    let (opened, fallen) = restart_reading(&volume.0, &volume.1, reading);
    let Opened::Live { served, .. } = opened else {
        panic!("{opened:?} {fallen:?}");
    };
    let (mut hits, mut misses) = (Vec::new(), Vec::new());
    for (n, bytes) in state {
        match served.get(n) {
            Some(Got::Bytes(got)) if got == bytes => hits.push(*n),
            Some(Got::Missing) => misses.push(*n),
            other => panic!("key {n} reads {other:?}"),
        }
    }
    (hits, misses)
}

const LIFE_NS: u64 = 100 * SECOND_NS;

#[test]
fn a_restart_serves_an_object_ahead_of_its_stored_deadline_and_leaves_it_out_behind_it() {
    let based = based(1, 1, None).expect("the warm volume");
    let first = expiring(LIFE_NS, || whole(&based, from(&based), &based.held, 1));
    let state = state_after(&based.held, &first.acked, first.acked.len());
    let filled = filled_last(&first.acked);
    assert!(!filled.is_empty() && filled.len() < state.len());
    let all: Vec<u8> = state.keys().copied().collect();
    let kept: Vec<u8> = (all.iter().copied())
        .filter(|n| !filled.contains(n))
        .collect();
    assert_eq!(
        answered(&first, &state, reading_at(98_900)),
        (all.clone(), vec![])
    );
    assert_eq!(
        answered(&first, &state, reading_at(100_010)),
        (kept.clone(), filled.clone())
    );
    // A second tenure under the reading at 50 s loads the first tenure's objects and fills its own.
    let volume = (copied_store(&first.store), copied_media(&first.media));
    let second = fixed(reading_at(50_000), u64::MAX, || {
        expiring(LIFE_NS, || whole(&based, volume, &state, 2))
    });
    let state = state_after(&state, &second.acked, second.acked.len());
    let later = filled_last(&second.acked);
    let touched = |n: &u8| {
        (second.acked.iter()).any(
            |mutation| matches!(mutation, Mutation::Fill(m, _) | Mutation::Invalidate(m) if m == n),
        )
    };
    let carried: Vec<u8> = (filled.iter().copied()).filter(|n| !touched(n)).collect();
    assert!(!carried.is_empty() && !later.is_empty());
    let (hits, misses) = answered(&second, &state, reading_at(100_010));
    assert_eq!(misses, carried, "the carried objects expired");
    assert!(later.iter().all(|n| hits.contains(n)), "{hits:?}");
    let (hits, misses) = answered(&second, &state, reading_at(150_010));
    assert!(
        later.iter().chain(&carried).all(|n| misses.contains(n)),
        "{misses:?}"
    );
    assert!(
        hits.iter().all(|n| kept.contains(n)),
        "only objects of a far deadline are served: {hits:?}"
    );
}

#[test]
fn the_next_load_leaves_out_each_object_published_under_an_untrusted_provider() {
    let based = based(1, 1, None).expect("the warm volume");
    for (distrust, lost) in [(u64::MAX, false), (0, true)] {
        let left = fixed(TRUSTED, distrust, || {
            whole(&based, from(&based), &based.held, 1)
        });
        let state = state_after(&based.held, &left.acked, left.acked.len());
        let filled = filled_last(&left.acked);
        assert!(!filled.is_empty());
        let (hits, misses) = answered(&left, &state, TRUSTED);
        match lost {
            false => assert_eq!(misses, Vec::<u8>::new()),
            true => assert_eq!(misses, filled, "served {hits:?}"),
        }
    }
}
