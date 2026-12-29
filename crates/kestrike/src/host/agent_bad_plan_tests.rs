//! Each restart changes exactly one input relative to the tenure that saved the volume: the storage plan, the index
//! hasher or the volume clock. Each case runs the parent module's wave on the production restart under the
//! production gate and prints one `ROW` line for each run and one `BACK` line for the wave back to the first
//! tenure's storage. The `ROW` and `BACK` lines serve as diagnostic output.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;
use crate::storage::portable::Trust;

/// When bring-up ends before `Live`, `Played::second` holds the debug-formatted outcome in `Err`.
struct Played {
    ahead: (State, Option<Reason>),
    second: Result<Ran, String>,
    reads: Vec<Read>,
    next: Vec<(u64, u32)>,
    last: (State, Option<Reason>),
    /// The last sealed entry's retention account, metadata outcome and recovery, debug-formatted.
    account: String,
}

fn played(left: Left, spec: Spec, (id, from, target): Release) -> (Played, Option<Left>) {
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
    assert_eq!((restart.host, restart.shard.0), (a_host(), shard()));
    let (mut reads, mut pending, mut next) = (Vec::new(), Vec::new(), Vec::new());
    let waited = ticked(&mut gate, &mut world, &mut pending, &mut next);
    let ahead = (waited.state, waited.reason);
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
        carried.set(status);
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
            let stage = match staged {
                Ok(stage) => stage,
                Err(short) => return Err(format!("{short:?}")),
            };
            resync(&mut owner.agent, &store, base_us);
            let hosted = world.hosts.get_mut(&a_host()).expect("A's host");
            hosted.digest = Some(target);
            hosted.boot += 1;
            hosted.sequence += 1;
            let linking = (spec.plan, carried.get(), a_host(), incarnation);
            Ok(ran(stage, (&mut owner, base_us), linking, &mut |sealed| {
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
            }))
        },
    );
    let mut last = (State::Idle, None);
    for _ in 0..spec.linger {
        let outcome = ticked(&mut gate, &mut world, &mut pending, &mut next);
        last = (outcome.state, outcome.reason);
    }
    let account = last_sealed.map_or_else(String::new, |sealed: Sealed| {
        let entry = sealed.entry;
        format!(
            "{:?} metadata={:?} recovery={:?}/{:?}",
            entry.retention, entry.metadata, entry.recovery.kind, entry.recovery.outcome
        )
    });
    let left = match (&second, last_sealed) {
        (Ok(ran), Some(sealed)) => Some(Left {
            volume: ran.volume.clone(),
            registry: ran.registry.clone(),
            owner,
            sealed,
            end_us: ran.end_us,
            incarnations: incarnation,
        }),
        _ => None,
    };
    let played = Played {
        ahead,
        second,
        reads,
        next,
        last,
        account,
    };
    (played, left)
}

/// `Saved` sends one GET of each saved object, then one FILL and its GET. `Fresh` sends the FILL and its GET.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Saved,
    Fresh,
}

fn spec_of(make: Make, clock: ClockReading, asked: Asked, falls_back: bool) -> Spec {
    let mut spec = restarted(make, 1, 1);
    spec.clock = clock;
    spec.falls_back = falls_back;
    if asked == Asked::Fresh {
        spec.plan.saved = &[];
    }
    spec
}

/// Counts the GETs of `saved` by their end: the bytes their FILL wrote, `IntegrityError` with zero bytes,
/// `Missing`, complete with other bytes, and every other end.
fn ends(gets: &[(u8, Fetched, Vec<u8>)], saved: &[u8]) -> [usize; 5] {
    let mut counts = [0; 5];
    for (n, outcome, bytes) in &gets[..saved.len().min(gets.len())] {
        let at = match outcome {
            Fetched::Complete if *bytes == written(*n) => 0,
            Fetched::Failed(Wire::IntegrityError) if bytes.is_empty() => 1,
            Fetched::Missing => 2,
            Fetched::Complete => 3,
            _ => 4,
        };
        counts[at] += 1;
    }
    counts
}

fn shown(read: &Read) -> String {
    format!(
        "[served={:?} defects={:?} refused={} kept={:?} grade={:?} gate={:?}/{:?} unreleased={}]",
        read.served,
        read.read_defects,
        read.load_refused,
        read.retained,
        read.grade,
        read.state,
        read.reason,
        read.unreleased
    )
}

fn message(panic: Box<dyn std::any::Any + Send>) -> String {
    let text = (panic.downcast_ref::<String>().cloned())
        .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()));
    text.unwrap_or_else(|| "a panic with no text".to_owned())
        .replace('\n', " ")
}

/// The objects the third incarnation asks for: the saved set and the second tenure's own object.
const BACK_SAVED: [u8; 11] = [1, 2, 3, 4, 20, 21, 22, 23, 24, 25, SECOND];
/// The first object the third incarnation fills.
const THIRD: u8 = 60;
/// The release that restarts A from the second build back to the first.
const BACK: Release = (2, gate_tests::NEW, gate_tests::OLD);

/// Prints `played` under `label` and returns whether a report read the restart released.
fn line(label: &str, played: &Played, saved: &[u8]) -> bool {
    let released = played.reads.iter().any(|read| !read.unreleased);
    let reads: Vec<String> = played.reads.iter().map(shown).collect();
    let tenure = match &played.second {
        Ok(ran) => {
            let asked = saved.len().min(ran.gets.len());
            let own = &ran.gets[asked..];
            let right = |(n, outcome, bytes): &&(u8, Fetched, Vec<u8>)| {
                *outcome == Fetched::Complete && *bytes == content(*n, *n)
            };
            let odd: Vec<(u8, Fetched, usize)> = (ran.gets[..asked].iter())
                .filter(|(n, outcome, bytes)| match outcome {
                    Fetched::Complete => *bytes != written(*n),
                    Fetched::Failed(Wire::IntegrityError) => !bytes.is_empty(),
                    Fetched::Missing => false,
                    _ => true,
                })
                .map(|(n, outcome, bytes)| (*n, *outcome, bytes.len()))
                .collect();
            format!(
                "bring-up=Live installed={} saved={:?} odd={:?} own={}/{} filled={:?} exit={:?}",
                ran.installed,
                ends(&ran.gets, saved),
                odd,
                own.iter().filter(right).count(),
                own.len(),
                ran.filled,
                ran.exit
            )
        }
        Err(short) => format!("bring-up=Short {short}"),
    };
    println!(
        "{label}|{tenure}|ahead={:?}|reports={}|{}|released={released}|next={:?}|last={:?}|account={}",
        played.ahead,
        reads.len(),
        reads.join(""),
        played.next,
        played.last,
        played.account
    );
    released
}

/// One wave of `FORTH` under the changed input. Returns whether the bring-up reached `Live`, whether the gate
/// released the restart, and what the tenure left.
fn attempt(
    name: &str,
    (make, clock): (Make, ClockReading),
    (asked, falls_back): (Asked, bool),
    first: fn() -> Left,
) -> Option<(bool, bool, Option<Left>)> {
    let label = format!("ROW|{name}|{asked:?}|fallback={falls_back}");
    let spec = spec_of(make, clock, asked, falls_back);
    match catch_unwind(AssertUnwindSafe(|| played(first(), spec, FORTH))) {
        Ok((played, left)) => {
            let released = line(&label, &played, spec.plan.saved);
            Some((played.second.is_ok(), released, left))
        }
        Err(panic) => {
            println!("{label}|PANIC {}", message(panic));
            None
        }
    }
}

/// The wave of `BACK` over `left`: a third incarnation under the first tenure's storage, at the clock reading
/// `clock`, behind the cold fallback when `falls_back`. Returns whether its bring-up reached `Live`.
fn back(name: &str, released: bool, left: Left, (clock, falls_back): (ClockReading, bool)) -> bool {
    let label = format!("BACK|{name}|forth-released={released}|fallback={falls_back}");
    let mut spec = restarted(same, 1, 1);
    spec.plan.saved = &BACK_SAVED;
    spec.plan.fresh = THIRD;
    spec.clock = clock;
    spec.falls_back = falls_back;
    match catch_unwind(AssertUnwindSafe(|| played(left, spec, BACK))) {
        Ok((played, _)) => {
            line(&label, &played, &BACK_SAVED);
            played.second.is_ok()
        }
        Err(panic) => {
            println!("{label}|PANIC {}", message(panic));
            true
        }
    }
}

fn row(name: &str, make: Make, clock: ClockReading) {
    if let Err(panic) = catch_unwind(AssertUnwindSafe(|| drop(make()))) {
        println!("ROW|{name}|-|fallback=false|BUILD {}", message(panic));
        return;
    }
    for asked in [Asked::Saved, Asked::Fresh] {
        let mut run = attempt(name, (make, clock), (asked, false), first);
        if matches!(run, Some((false, ..))) {
            run = attempt(name, (make, clock), (asked, true), first);
        }
        let (Asked::Saved, Some((true, released, Some(left)))) = (asked, run) else {
            continue;
        };
        if back(name, released, left, (TRUSTED, false)) {
            continue;
        }
        let again = format!("{name}~again");
        let rerun = attempt(&again, (make, clock), (asked, false), first);
        if let Some((true, released, Some(left))) = rerun {
            back(name, released, left, (TRUSTED, true));
        }
    }
}

fn fewer_keys() -> Storage<TestPlatform> {
    storage_of(64, [4, 4])
}

fn short_body() -> Storage<TestPlatform> {
    storage_changed(|config| config.body_cap = 16)
}

fn short_metadata() -> Storage<TestPlatform> {
    storage_changed(|config| config.metadata_cap = Some(2))
}

fn eight_parts() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.payload_parts = 8)
}

fn low_at_ceiling() -> Storage<TestPlatform> {
    storage_changed(|config| {
        let valid = config.validate().expect("a valid configuration");
        config.volume.maintenance = Some(crate::storage::VolumeWatermarks {
            low_units: valid.placeable_ceiling(),
            min_free_slots: 1,
            retired_units: crate::storage::owner_fixture::largest_charge(config),
            apart_units: u64::MAX,
            read_units: 0,
            spare_rights: 0,
        });
    })
}

fn wide_reserve() -> Storage<TestPlatform> {
    storage_changed(|config| {
        let fits = |units: u64| {
            let mut probe = *config;
            probe.volume.reserve_units = units;
            probe.validate().is_ok()
        };
        let widest = (1..=65).rev().find(|&units| fits(units));
        config.volume.reserve_units = widest.expect("a reserve validation takes");
    })
}

fn more_slots() -> Storage<TestPlatform> {
    storage_of(128, [61, 61])
}

fn fewer_units() -> Storage<TestPlatform> {
    crate::storage::warm_sim::storage_sized(33, |_| {})
}

fn wider_prefix() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.metadata_units += 1)
}

fn other_feed() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.feed.contract += 1)
}

fn other_clock_contract() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.clock.provenance += 1)
}

fn few_rights() -> Storage<TestPlatform> {
    storage_changed(|config| {
        config.object_rights = 2;
        config.lease_limit = 4;
    })
}

fn sequence_arena() -> Storage<TestPlatform> {
    storage_changed(|config| {
        config.volume.block_roots = 1;
        config.volume.alloc_search_words = crate::storage::work_bound(65, 64, 64);
    })
}

fn wide_page() -> Storage<TestPlatform> {
    storage_changed(|config| config.page_size *= 2)
}

fn other_pair() -> Storage<TestPlatform> {
    let mut storage = same();
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(
        0x5eed_0003,
        0x5eed_0004,
    ));
    storage
}

fn half_budget() -> Storage<TestPlatform> {
    storage_changed(|config| config.engine_budget /= 2)
}

const DAY_NS: u64 = 86_400 * 1_000_000_000;

const fn ahead(by_ns: u64) -> ClockReading {
    ClockReading {
        earliest: TRUSTED.earliest + by_ns,
        latest: TRUSTED.latest + by_ns,
        trust: Trust::Trusted,
    }
}

#[test]
fn row_s00_none() {
    row("s00_none", same, TRUSTED);
}

#[test]
fn row_s01_chunk_len() {
    row("s01_chunk_len", chunk_4096, TRUSTED);
}

#[test]
fn row_s02_narrow() {
    row("s02_narrow", narrow, TRUSTED);
}

#[test]
fn row_s03_fewer_keys() {
    row("s03_fewer_keys", fewer_keys, TRUSTED);
}

#[test]
fn row_s04_body_cap() {
    row("s04_body_cap", short_body, TRUSTED);
}

#[test]
fn row_s05_metadata_cap() {
    row("s05_metadata_cap", short_metadata, TRUSTED);
}

#[test]
fn row_s06_payload_parts() {
    row("s06_payload_parts", eight_parts, TRUSTED);
}

#[test]
fn row_s07_low_units() {
    row("s07_low_units", low_at_ceiling, TRUSTED);
}

#[test]
fn row_s08_reserve_units() {
    row("s08_reserve_units", wide_reserve, TRUSTED);
}

#[test]
fn row_s09_slot_count() {
    row("s09_slot_count", more_slots, TRUSTED);
}

#[test]
fn row_s10_payload_units() {
    row("s10_payload_units", fewer_units, TRUSTED);
}

#[test]
fn row_s11_metadata_units() {
    row("s11_metadata_units", wider_prefix, TRUSTED);
}

#[test]
fn row_s12_feed() {
    row("s12_feed", other_feed, TRUSTED);
}

#[test]
fn row_s13_clock_contract() {
    row("s13_clock_contract", other_clock_contract, TRUSTED);
}

#[test]
fn row_s14_rights() {
    row("s14_rights", few_rights, TRUSTED);
}

#[test]
fn row_s15_block_roots() {
    row("s15_block_roots", sequence_arena, TRUSTED);
}

#[test]
fn row_s16_page_size() {
    row("s16_page_size", wide_page, TRUSTED);
}

#[test]
fn row_s17_key_pair() {
    row("s17_key_pair", other_pair, TRUSTED);
}

#[test]
fn row_s18_engine_budget() {
    row("s18_engine_budget", half_budget, TRUSTED);
}

#[test]
fn row_c1_a_day_ahead() {
    row("c1_a_day_ahead", same, ahead(DAY_NS));
}

#[test]
fn row_c2_ten_years_ahead() {
    row("c2_ten_years_ahead", same, ahead(3_650 * DAY_NS));
}

#[test]
fn row_c3_untrusted() {
    row("c3_untrusted", same, REFUSED_CLOCK);
}

#[test]
fn row_c3t_untrusted_as_the_parent_s_case() {
    let label = "ROW|c3t_untrusted_as_the_parent_s_case|Saved|fallback=false";
    let mut spec = restarted(same, 1, 1);
    spec.clock = REFUSED_CLOCK;
    spec.plan.saved = &FILLED;
    let first = first_under_a_refused_clock;
    match catch_unwind(AssertUnwindSafe(|| played(first(), spec, FORTH))) {
        Ok((played, _)) => {
            line(label, &played, &FILLED);
        }
        Err(panic) => println!("{label}|PANIC {}", message(panic)),
    }
}

fn sixteen_slots() -> Storage<TestPlatform> {
    storage_of(16, [16, 16])
}

fn more_slots_and_keys() -> Storage<TestPlatform> {
    storage_of(128, [101, 101])
}

fn few_free_slots() -> Storage<TestPlatform> {
    storage_changed(|config| {
        use crate::storage::owner_fixture::{PUTS, floor_marks, largest_charge};
        let mut marks = floor_marks(config, PUTS, largest_charge(config));
        marks.min_free_slots = config.volume.slot_count - 1;
        config.volume.maintenance = Some(marks);
    })
}

fn other_authority() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.feed.authority[0] ^= 0xff)
}

fn narrow_uncertainty() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.clock.max_uncertainty_ns = 1_000_000)
}

fn fewer_units_still() -> Storage<TestPlatform> {
    crate::storage::warm_sim::storage_sized(12, |_| {})
}

#[test]
fn row_x_c_2_days_ahead() {
    row("x_c_2_days_ahead", same, ahead(2 * DAY_NS));
}

#[test]
fn row_x_c_7_days_ahead() {
    row("x_c_7_days_ahead", same, ahead(7 * DAY_NS));
}

#[test]
fn row_x_c_30_days_ahead() {
    row("x_c_30_days_ahead", same, ahead(30 * DAY_NS));
}

#[test]
fn row_x_c_49_days_ahead() {
    row("x_c_49_days_ahead", same, ahead(49 * DAY_NS));
}

#[test]
fn row_x_c_50_days_ahead() {
    row("x_c_50_days_ahead", same, ahead(50 * DAY_NS));
}

#[test]
fn row_x_c_365_days_ahead() {
    row("x_c_365_days_ahead", same, ahead(365 * DAY_NS));
}

#[test]
fn row_x_s03b_sixteen_slots() {
    row("x_s03b_sixteen_slots", sixteen_slots, TRUSTED);
}

#[test]
fn row_x_s07b_min_free_slots() {
    row("x_s07b_min_free_slots", few_free_slots, TRUSTED);
}

#[test]
fn row_x_s09b_slots_and_keys() {
    row("x_s09b_slots_and_keys", more_slots_and_keys, TRUSTED);
}

#[test]
fn row_x_s10b_payload_units() {
    row("x_s10b_payload_units", fewer_units_still, TRUSTED);
}

#[test]
fn row_x_s12b_feed_authority() {
    row("x_s12b_feed_authority", other_authority, TRUSTED);
}

#[test]
fn row_x_s13b_uncertainty() {
    row("x_s13b_uncertainty", narrow_uncertainty, TRUSTED);
}

#[test]
fn row_x_c_5_seconds_ahead() {
    row("x_c_5_seconds_ahead", same, ahead(5 * SECOND_NS));
}

#[test]
fn row_x_c_1_minute_ahead() {
    row("x_c_1_minute_ahead", same, ahead(60 * SECOND_NS));
}

#[test]
fn row_x_c_1_hour_ahead() {
    row("x_c_1_hour_ahead", same, ahead(3_600 * SECOND_NS));
}

const SECOND_NS: u64 = 1_000_000_000;

/// The second tenure fills its own object under a clock a day ahead, or under the first tenure's clock. The third
/// incarnation reads fifty days and a half above the first tenure's reading.
#[test]
fn row_x_late() {
    let late = ahead(50 * DAY_NS + DAY_NS / 2);
    let forths = [
        ("x_late_behind_a_day_ahead", ahead(DAY_NS)),
        ("x_late_behind_the_first_clock", TRUSTED),
    ];
    for (name, forth) in forths {
        let run = attempt(name, (same, forth), (Asked::Saved, false), first);
        if let Some((true, released, Some(left))) = run {
            back(name, released, left, (late, false));
        }
    }
}

/// A planned transfer of A's shard to C behind A's restarted tenure: C restarts through its lineage arm under the
/// first tenure's storage and a trusted clock, where A's restarted tenure ran a day ahead or under the first clock.
#[test]
fn row_x_handed() {
    let forths = [
        ("x_handed_behind_a_day_ahead", ahead(DAY_NS)),
        ("x_handed_behind_the_first_clock", TRUSTED),
    ];
    for (name, forth) in forths {
        let run = attempt(name, (same, forth), (Asked::Saved, false), first);
        let Some((true, released, Some(left))) = run else {
            continue;
        };
        let label = format!("HAND|{name}|forth-released={released}");
        let mut spec = restarted(same, 1, 1);
        spec.plan.saved = &BACK_SAVED;
        spec.plan.fresh = THIRD;
        match catch_unwind(AssertUnwindSafe(|| handed(left, spec))) {
            Ok(waved) => {
                let played = Played {
                    ahead: waved.ahead,
                    second: Ok(waved.second),
                    reads: waved.reads,
                    next: waved.next,
                    last: waved.last,
                    account: String::new(),
                };
                line(&label, &played, &BACK_SAVED);
            }
            Err(panic) => println!("{label}|PANIC {}", message(panic)),
        }
    }
}
