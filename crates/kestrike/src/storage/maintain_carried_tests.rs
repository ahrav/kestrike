//! A Headroom stage reads the domain whole at its first step and carries that reading to its later steps.
//!
//! A later step carries the reading while no extent was claimed or returned, no run is kept, refused or waited for,
//! and the goal of the runs stands. It then reads the counters alone. The drawn histories run twice side by side,
//! one of them with every step reading whole (`maintain::READ_WHOLE`), and agree at each call in the victims and
//! their order, in the report, in the steps left and in the tables. Each other case moves one thing between two
//! victims of one call and asks for the step that a whole reading takes.

use std::cell::RefCell;
use std::sync::atomic::Ordering;

use super::allocation::AllocationId;
use super::attempt_tests::invalidate;
use super::budget::WorkBudget;
use super::checkpoint::SuffixLimits;
use super::config::StorageConfig;
use super::evict::{Commit, OBSERVE_COMMIT};
use super::lookup_tests::{key, lookup, publish};
use super::maintain::{CARRIED, MaintainReport, READ_WHOLE, RemovedMember};
use super::maintain_tests::{fill_big, generous, maintain, ready, storage_capped};
use super::owner::Storage;
use super::publication_tests::{DEADLINE, reserved};
use super::publish_tests::{PAGE, RETRIES, TRIES, index_config, storage_config, storage_from};
use super::record::Crc32c;
use super::recovery::LSN_SHIFT;
use super::seeded::SplitMix64;
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::volume_fixture::{Device, arena_with};
use super::{ExtentLease, IO_UNIT, Registration};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix, slot_units};
use crate::index::{IndexConfig, KeyHasher, ShardIndex};

type Act = Box<dyn FnOnce()>;

thread_local! {
    static ACT: RefCell<Option<Act>> = const { RefCell::new(None) };
}

/// Runs the act once, behind the selection of the call's first victim and ahead of its commit.
fn behind_the_first(_: AllocationId, commit: Option<Commit>) {
    if commit.is_none()
        && let Some(act) = ACT.take()
    {
        act();
    }
}

/// One maintenance call of `storage` with `act` between its first two selections, and the steps that carried.
fn call_around(
    storage: &'static Storage<TestPlatform>,
    act: impl FnOnce() + 'static,
) -> (MaintainReport, u64) {
    ACT.set(Some(Box::new(act)));
    OBSERVE_COMMIT.set(Some(behind_the_first));
    let before = CARRIED.get();
    let report = maintain(storage);
    OBSERVE_COMMIT.set(None);
    assert!(ACT.take().is_none(), "premise: the call chose a victim");
    (report, CARRIED.get() - before)
}

fn leaked(storage: Storage<TestPlatform>) -> &'static Storage<TestPlatform> {
    Box::leak(Box::new(storage))
}

/// A volume one unit below its mark: the first victim's unit in flight meets it, and the second step reads that from
/// the counters. A step that carried the counters as well would take a second victim.
#[test]
fn the_step_behind_the_one_victim_that_the_mark_lacks_rests_on_the_carried_reading() {
    let storage = leaked(ready(2));
    fill_big(storage);
    let (report, carried) = call_around(storage, || {});
    let domain = report.domain.expect("the stage read the domain");
    assert_eq!(
        (report.evicted, carried, domain.in_flight_units),
        (1, 1, 1),
        "{report:?}"
    );
}

/// An unfinished fill gives its place back between two victims. The free units rise and the units in flight stand,
/// so a step that carried the reading over the return would take a second victim.
#[test]
fn a_return_between_two_victims_is_read_by_the_next_step() {
    let storage = leaked(ready(3));
    let fill = storage
        .reserve(Some(4), Some(100), &mut generous())
        .expect("premise: an empty volume admits a fill");
    fill_big(storage);
    let (report, carried) = call_around(storage, move || {
        fill.cancel().expect("premise: the place comes back");
    });
    let domain = report.domain.expect("the stage read the domain");
    assert_eq!(
        (report.evicted, carried, domain.free_units),
        (1, 0, 2),
        "{report:?}"
    );
}

/// A volume of 16 units whose largest object takes two, full of objects of one.
fn full_of_halves(low_units: u64) -> &'static Storage<TestPlatform> {
    let marks = VolumeWatermarks {
        low_units,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = leaked(storage_capped(16, Some(marks), IO_UNIT + 1));
    fill_big(storage);
    storage
}

/// Between two victims the owner hears that an upload's claim of two units found no run, or the claim itself is
/// refused, or an upload waits for a run. The next step reads whole each time: it keeps a run of two units in the
/// first two rows, and in the third it tells the goal of the upload. A step that carried the reading over the news
/// would end the call with no run kept, and with a goal that nobody asked.
#[test]
fn a_run_refused_or_waited_for_between_two_victims_is_read_by_the_next_step() {
    type News = fn(&'static Storage<TestPlatform>);
    let told: News = |storage| storage.await_runs(0, 2, 1);
    let claimed: News = |storage| {
        let marks = storage.live_pool().expect("a live storage");
        let mut access = marks
            .try_lock()
            .expect("the gate is free between two steps");
        marks.telemetry().keep_run(&mut access.tables(), 2);
        access.release();
    };
    let waited: News = |storage| storage.await_runs(1, 0, 1);
    for (news, act, kept) in [
        ("told", told, 2),
        ("claimed", claimed, 2),
        ("waited", waited, 0),
    ] {
        let [carried, whole] = [false, true].map(|whole| {
            let storage = full_of_halves(3);
            READ_WHOLE.set(whole);
            let (report, steps) = call_around(storage, move || act(storage));
            READ_WHOLE.set(false);
            let goal = format!("{:?}", storage.maintain.window());
            (report, goal, steps)
        });
        let domain = carried.0.domain.expect("the stage read the domain");
        assert_eq!(domain.kept_run, kept, "{news}: {:?}", carried.0);
        assert_eq!(
            (carried.0, &carried.1, carried.2),
            (whole.0, &whole.1, 0),
            "{news}"
        );
    }
}

/// Two uploads waited for a run ahead of the call, so the goal wants two and each victim's run is named on its way.
/// The report counts the named runs, which move with each victim, so no step carries. A step that did would report
/// none on its way.
#[test]
fn a_stage_whose_goal_wants_two_runs_reads_whole_at_every_step() {
    let storage = leaked(ready(4));
    fill_big(storage);
    let pool = storage.live_pool().expect("a live storage");
    pool.suffix_tail
        .store((1 << LSN_SHIFT) + 1, Ordering::Release);
    storage.await_runs(2, 0, 1_000);
    let opened = maintain(storage);
    pool.journal_words().prefix.store(2, Ordering::Release);
    storage.returns.certain.store(2, Ordering::Release);
    storage.await_runs(2, 0, 2_000);
    let turned = maintain(storage);
    for n in 100..103 {
        publish(storage, key(n), u64::MAX, &[1; 100]);
    }
    storage.await_runs(0, 0, 3_000);
    let (report, carried) = call_around(storage, || {});
    let domain = report.domain.expect("the stage read the domain");
    assert_eq!(
        (
            report.evicted,
            carried,
            domain.runs_wanted,
            domain.kept_run,
            domain.runs_out
        ),
        (3, 0, 2, 0, 3),
        "{opened:?} {turned:?} {report:?}"
    );
}

/// A promise of one unit is refunded without the gate between two victims, so the next step counts the unit as free.
/// A step that carried the escrow as well would take a second victim.
#[test]
fn a_refund_between_two_victims_is_read_by_the_next_step_that_carries() {
    let storage = leaked(ready(2));
    fill_big(storage);
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.try_lock().expect("premise: the gate is free");
    pool.telemetry().promise(&mut access.tables(), 1);
    access.release();
    let (report, carried) = call_around(storage, move || pool.telemetry().refund(1));
    let domain = report.domain.expect("the stage read the domain");
    assert_eq!(
        (report.evicted, carried, domain.escrow_units),
        (1, 1, 0),
        "{report:?}"
    );
}

/// No round of the goal stands open at the call's first reading, and the record of the first victim opens one in the
/// same call. A step that carried the reading over that record would leave the round to the next call.
#[test]
fn the_record_of_the_first_victim_opens_the_round_of_the_goal_in_its_own_call() {
    let goals = [false, true].map(|whole| {
        let storage = leaked(ready(4));
        fill_big(storage);
        storage.await_runs(0, 0, 1_000);
        let pool = storage.live_pool().expect("a live storage");
        READ_WHOLE.set(whole);
        let (report, carried) = call_around(storage, move || {
            let tail = (1 << LSN_SHIFT) + 1;
            pool.suffix_tail.store(tail, Ordering::Release);
        });
        READ_WHOLE.set(false);
        let goal = format!("{:?}", storage.maintain.window());
        (goal, report, carried)
    });
    let [(goal, report, carried), (expected, whole, none)] = goals;
    assert_eq!((goal, report), (expected, whole));
    assert_eq!(
        (report.evicted, carried, none),
        (3, 2, 0),
        "the second step of four reads whole, and the two behind it carry: {report:?}"
    );
}

const POOL: usize = 640;
const UNITS: usize = 600;
/// The blocks that the log of the removals can write in one history.
const REGION: u64 = 256;
const CALLS: u64 = 240;

fn layout() -> Layout {
    let per_slot = slot_units(POOL as u64) as u32;
    Layout {
        units: FIRST_SLOT_UNIT + 3 * u64::from(per_slot) + REGION,
        slots: 3,
        slot_units: per_slot,
        entries: POOL as u32,
    }
}

fn volume(marks: VolumeWatermarks, pages: usize) -> Storage<TestPlatform> {
    let fills = [8usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&[POOL], (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume_with(UNITS * IO_UNIT, layout().units, POOL);
    volume.maintenance = Some(marks);
    let config = StorageConfig {
        lease_limit: 64,
        body_cap: body(pages),
        volume,
        ..storage_config(POOL)
    };
    let mut storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.install_hasher(KeyHasher::with_key_pair(0x5eed_0695, 0x5eed_4096));
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// The body of an object of `pages` units.
fn body(pages: usize) -> usize {
    (pages - 1) * IO_UNIT + 200
}

fn named(n: u64) -> [u8; 32] {
    let mut name = [0u8; 32];
    name[..8].copy_from_slice(&n.to_le_bytes());
    name
}

/// What one call did and left behind.
#[derive(Debug, PartialEq, Eq)]
struct Call {
    outcome: String,
    report: MaintainReport,
    removed: Vec<RemovedMember>,
    left: usize,
    pool: String,
    queue: String,
    goal: String,
}

struct Side<'s, 'a> {
    storage: &'s Storage<TestPlatform>,
    dev: Device<'s, 'a>,
    reader: Registration<'s, TestPlatform>,
    leases: Vec<ExtentLease<'s, TestPlatform>>,
    whole: bool,
}

impl Side<'_, '_> {
    fn open(&mut self) {
        let (shard, session) = self.dev.pair();
        let limits = SuffixLimits {
            flush_ns: 1,
            queue_blocks: 64,
            oldest_ns: 1 << 40,
            uncertified: REGION,
            rest_ns: 50_000_000,
        };
        let own = Suffix {
            session,
            start: 0,
            certified: 0,
            end: REGION,
        };
        let opened = self
            .storage
            .with_suffix(|log| log.open((Crc32c::detect(), shard), (limits, &layout()), own, 0));
        assert_eq!(opened, Ok(true), "premise: the log of the removals opens");
    }

    fn fill(&mut self, n: u64, pages: usize) -> String {
        let bytes = vec![n as u8; body(pages)];
        let ended = match reserved(self.storage, &named(n), &bytes) {
            Ok(mut fill) => {
                let payload = super::publication_tests::payload(&named(n), &bytes);
                self.dev.fill(&mut fill, &payload);
                let ended = fill.publish(&mut self.dev.volume, DEADLINE, TRIES, &mut generous());
                format!("{:?}", ended.map(drop))
            }
            Err(refused) => format!("{refused:?}"),
        };
        let served = (self.storage).service_fills(ShardIndex(0), TRIES, &mut generous());
        served.expect("the shard's gate is free");
        ended
    }

    /// Seals the log's open block, writes each sealed one and certifies them up to `lag` blocks behind the last.
    fn certify(&mut self, lag: u64) -> u64 {
        (self.storage.with_suffix(|log| log.seal_cut())).expect("the capture mutex is free");
        self.dev.tick_journal(64);
        let prefix = &self.storage.pool().journal_words().prefix;
        let end = prefix.load(Ordering::Acquire).saturating_sub(lag);
        self.dev.volume.certify_to(end);
        self.storage
            .with_suffix(|log| log.certified(end))
            .expect("the capture mutex is free");
        end
    }

    fn call(&mut self, steps: usize) -> Call {
        READ_WHOLE.set(self.whole);
        let mut budget = WorkBudget::new(steps);
        let (mut report, mut removed) = (MaintainReport::default(), Vec::new());
        let ended =
            (self.storage).maintain_into(&mut budget, &mut report, |member| removed.push(member));
        READ_WHOLE.set(false);
        let pool = self.storage.live_pool().expect("a live storage");
        let mut access = pool.try_lock().expect("the gate is free behind the call");
        let mut tables = access.tables();
        let (domain, state) = (*tables.domain, *tables.state);
        let queue = format!("{domain:?} {state:?} {:?}", tables.queue().nodes());
        access.release();
        Call {
            outcome: format!("{ended:?}"),
            report,
            removed,
            left: budget.remaining(),
            pool: format!("{:?}", self.storage.pool_report()),
            queue,
            goal: format!("{:?}", self.storage.maintain.window()),
        }
    }
}

/// What a drawn history reached.
#[derive(Debug, Default)]
struct Reached {
    carried: u64,
    evicted: usize,
    /// Victims of the calls that a capture pass stood open over, and steps of those calls that carried.
    under_a_pass: (usize, u64),
    kept: bool,
}

/// A drawn history over a full volume. Where `passes`, a capture pass is under way in most of its calls, so the commit
/// of a victim that the pass still needs copies its entry under the pool's gate.
fn history(seed: u64, passes: bool) -> Reached {
    let mut drawn = SplitMix64::new(seed);
    let pages = 1 + drawn.below(3) as usize;
    // Where one upload in two is wide, the late claims are of more than one unit and no step carries their reading.
    let share = [2, 8][drawn.below(2) as usize];
    let marks = VolumeWatermarks {
        low_units: 8 + drawn.below(24),
        min_free_slots: 1 + drawn.below(60) as usize,
        retired_units: [u64::MAX, 40][drawn.below(2) as usize],
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storages = [volume(marks, pages), volume(marks, pages)];
    let buffers = [arena_with(4, 9), arena_with(4, 9)];
    let mut sides: Vec<_> = (storages.iter().zip(&buffers))
        .enumerate()
        .map(|(at, (storage, buffers))| Side {
            storage,
            dev: Device::laid_out(storage, buffers, layout()),
            reader: storage.register().expect("a reader's place"),
            leases: Vec::new(),
            whole: at == 1,
        })
        .collect();
    for side in &mut sides {
        side.open();
    }
    let both = |sides: &mut Vec<Side<'_, '_>>,
                what: &str,
                act: &mut dyn FnMut(&mut Side<'_, '_>) -> String| {
        let seen: Vec<_> = sides.iter_mut().map(act).collect();
        assert_eq!(seen[0], seen[1], "seed {seed:#x}: {what}");
    };
    let least = storages[0].maintain_minimum();
    let (mut next, mut now_us, mut reached) = (0, 1_000, Reached::default());
    for _ in 0..UNITS - marks.low_units as usize {
        next += 1;
        both(&mut sides, "a fill", &mut |side| side.fill(next, 1));
    }
    let started = CARRIED.get();
    let mut pass: Option<(u32, u64)> = None;
    for at in 0..CALLS {
        for _ in 0..drawn.below(12) {
            next += 1;
            let units = match drawn.below(share) {
                0 => 1 + drawn.below(pages as u64) as usize,
                _ => 1,
            };
            both(&mut sides, "a fill", &mut |side| side.fill(next, units));
        }
        let (old, kind) = (next.saturating_sub(drawn.below(600)), drawn.below(8));
        match kind {
            0 => both(&mut sides, "an invalidation", &mut |side| {
                format!(
                    "{:?}",
                    invalidate(side.storage, &named(old)).map(|ended| ended.removed)
                )
            }),
            1 => both(&mut sides, "a lookup", &mut |side| {
                let found = lookup(&mut side.reader, &named(old), RETRIES);
                let seen = format!("{:?}", found.as_ref().map(|_| ()));
                side.leases.extend(found.ok());
                seen
            }),
            2 => both(&mut sides, "a lease's end", &mut |side| {
                side.leases.clear();
                String::new()
            }),
            _ => {}
        }
        if drawn.below(2) == 0 {
            let lag = drawn.below(2);
            both(&mut sides, "a certified end", &mut |side| {
                side.certify(lag).to_string()
            });
        }
        if let Some((counter, calls)) = pass {
            let slots = drawn.below(40) as usize + 1;
            both(&mut sides, "a pass's visits", &mut |side| {
                let mut entries = 0;
                let walked = side.storage.capture_visit(counter, slots, |_| entries += 1);
                format!("{walked:?} {entries}")
            });
            pass = (calls > 0).then_some((counter, calls.saturating_sub(1)));
            if pass.is_none() {
                for side in &sides {
                    let mut capture = side.storage.pool().capture_lock().expect("a free mutex");
                    capture.finish();
                }
            }
        } else if passes && drawn.below(4) == 0 {
            let started = [0, 1].map(|at| sides[at].storage.start_capture(POOL, true, POOL));
            assert_eq!(started[0], started[1], "seed {seed:#x}: a pass's start");
            let counter = started[0].expect("premise: a pass starts");
            pass = Some((counter, drawn.below(30)));
        }
        now_us += [0, 15, 400, 30_000][drawn.below(4) as usize];
        let runs = at > CALLS * 2 / 3;
        let refused = match runs && drawn.below(16) == 0 {
            true => 1 + drawn.below(pages as u64),
            false => 0,
        };
        let waiting = match runs && reached.kept {
            true => drawn.below(3) as u32,
            false => 0,
        };
        let steps = match drawn.below(4) {
            0 => least,
            1 => least + drawn.below(4 * least as u64) as usize,
            _ => 1 << 16,
        };
        let before = CARRIED.get();
        let calls: Vec<_> = (sides.iter_mut())
            .map(|side| {
                side.storage.await_runs(waiting, refused, now_us);
                side.call(steps)
            })
            .collect();
        assert_eq!(calls[0], calls[1], "seed {seed:#x}: call {at}");
        reached.evicted += calls[0].report.evicted;
        if pass.is_some() {
            reached.under_a_pass.0 += calls[0].report.evicted;
            reached.under_a_pass.1 += CARRIED.get() - before;
        }
        reached.kept |= refused != 0;
    }
    reached.carried = CARRIED.get() - started;
    reached
}

#[test]
fn a_drawn_history_takes_the_same_victims_and_leaves_the_same_tables_where_every_step_reads_whole()
{
    let reached: Vec<_> = (0..8)
        .map(|seed| history(0x5EED_CA55 + seed, seed % 2 == 1))
        .collect();
    let carried: u64 = reached.iter().map(|history| history.carried).sum();
    let evicted: usize = reached.iter().map(|history| history.evicted).sum();
    let under_a_pass: u64 = reached.iter().map(|history| history.under_a_pass.1).sum();
    assert!(
        carried > 1_500
            && under_a_pass > 600
            && evicted > 3_000
            && reached.iter().all(|history| history.kept),
        "premise: {reached:?}"
    );
}
