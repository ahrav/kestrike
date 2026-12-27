//! Prototype harness of an outside explore seat: the workloads that
//! `extent/reclaim_explore_tests.rs` models, on the engine itself.
//!
//! A heap-backed storage with headroom watermarks is warmed on short
//! objects alone and then asked for long objects in a share of its
//! requests. A miss is filled through the public surface (`reserve`,
//! `complete`, `publish`), with funded `maintain` calls until the volume
//! reads settled ahead of each fill and after each refused reservation. A
//! hit is one `lookup` whose lease drops at once. Nothing is leased across
//! requests, nothing expires, no device is attached.
//!
//! Two rules run on the same engine:
//!
//! - The engine's own: headroom counts placeable units, and maintenance
//!   takes SIEVE's victims until they reach `low_units`.
//! - The prototype, the reclaim of a kernel that keeps its watermark in
//!   single pages and serves a high-order request on demand: headroom
//!   counts free units, through `maintain::FREE_UNIT_HEADROOM`, and a
//!   reservation refused `PayloadFull` takes SIEVE's victim with one
//!   `evict_step` and then removes the residents beside the run its return
//!   leaves, by key, until that run holds the extent. The driver keeps the
//!   map from units to residents that this needs; the engine has none.
//!
//! Each window prints one `ENG` line with the engine's own counts: the
//! victims of `maintain_totals` and the free, placeable and longest-run
//! units of `domain_report`. The runs are `#[ignore]`d: they measure, they
//! judge nothing.

use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::evict::Commit;
use super::layout::ObjectGeometry;
use super::lookup_tests::lookup;
use super::maintain::{FREE_UNIT_HEADROOM, MaintainReport};
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, RETRIES, TRIES, index_config, storage_config};
use super::record::ValidRecordConfig;
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::{AllocationId, LookupError};
use crate::index::{IndexConfig, Key};

/// The headroom target: the model's `R + Cmax` with its `R` of 64 units.
const LOW_UNITS: u64 = 123;
/// The body of a long object: 59 units with its header.
const LONG: usize = 241_011;
/// The bodies of the short objects: two to four units.
const SHORT: [usize; 3] = [8192, 15743, 8076];
/// The metadata bytes of every object.
const METADATA: usize = 4;

/// One measured configuration.
#[derive(Clone, Copy)]
struct Shape {
    /// Payload units of the volume, and its slots.
    units: usize,
    slots: usize,
    /// The largest body the storage admits, which sets the charge `c`.
    body_cap: usize,
    /// The share of the requests for long objects from the change on.
    share: f64,
    warm: u64,
    window: u64,
    windows: u64,
    /// The prototype's rule in place of the engine's.
    demand: bool,
    /// Under the prototype's rule, the victims of one fill whose
    /// neighbours go only while their visited bit is clear; from then on a
    /// neighbour goes whatever its bit says.
    cold: u32,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// One population: the body of each key and the Zipf 0.8 table over them.
struct Population {
    first: u32,
    bodies: Vec<usize>,
    cumulative: Vec<f64>,
}

impl Population {
    /// `keys` keys from `first` on whose bodies `draw` gives.
    fn new(first: u32, keys: usize, mut draw: impl FnMut() -> usize) -> Self {
        let bodies: Vec<usize> = (0..keys).map(|_| draw()).collect();
        let mut sum = 0.0;
        let cumulative = (1..=keys)
            .map(|rank| {
                sum += (rank as f64).powf(-0.8);
                sum
            })
            .collect();
        Self {
            first,
            bodies,
            cumulative,
        }
    }

    fn draw(&self, rng: &mut Rng) -> (Key, usize) {
        let sum = *self.cumulative.last().expect("a population holds a key");
        let point = rng.unit() * sum;
        let rank = self
            .cumulative
            .partition_point(|&c| c <= point)
            .min(self.bodies.len() - 1);
        let mut key = [0xA5; 32];
        key[..4].copy_from_slice(&(self.first + rank as u32).to_le_bytes());
        (key, self.bodies[rank])
    }
}

fn generous() -> WorkBudget {
    WorkBudget::new(1 << 20)
}

/// An indexed heap storage of `shape`'s units and slots that admits bodies
/// up to its cap and keeps `LOW_UNITS` units of headroom and one slot free,
/// with its record configuration.
fn storage(shape: Shape) -> (Storage<TestPlatform>, ValidRecordConfig) {
    let limits = [shape.slots];
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume =
        crate::storage::test_volume(shape.units * crate::storage::IO_UNIT, shape.slots);
    volume.maintenance = Some(VolumeWatermarks {
        low_units: LOW_UNITS,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    });
    volume.alloc_search_words = crate::storage::work_bound(shape.units as u64, shape.slots, 64);
    let config = StorageConfig {
        engine_budget: 1 << 34,
        lease_limit: 64,
        body_cap: shape.body_cap,
        volume,
        ..storage_config(shape.slots)
    };
    let validated = config
        .validate()
        .expect("premise: the configuration is valid");
    let index = index.validate(&validated).expect("premise: the index fits");
    let placement = PlacementConfig { control_home: 0 };
    let storage =
        Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(PAGE))
            .expect("premise: the storage initializes");
    storage.platform.ticks(&[Some(1)]);
    (storage, validated.record())
}

/// One resident as the driver knows it: its key, its identity and its
/// extent's units.
#[derive(Clone, Copy)]
struct Resident {
    key: Key,
    id: AllocationId,
    start: usize,
    len: usize,
}

/// The owner's side of one run.
struct Driver<'s> {
    storage: &'s Storage<TestPlatform>,
    record: ValidRecordConfig,
    demand: bool,
    cold: u32,
    /// The resident of each slot, and for each unit its slot plus one, or
    /// zero for a unit no resident holds.
    residents: Vec<Option<Resident>>,
    owner: Vec<u32>,
    fills: u64,
    /// Victims the driver took with `evict_step` for a run, and the
    /// neighbours it removed beside them.
    taken: u64,
    neighbours: u64,
}

impl Driver<'_> {
    fn forget(&mut self, slot: usize) {
        if let Some(resident) = self.residents[slot].take() {
            self.owner[resident.start..resident.start + resident.len].fill(0);
        }
    }

    /// Funded maintenance calls until one removes nothing and reports no
    /// more work, at most 4096 of them.
    fn settle(&mut self) {
        let mut removed = Vec::new();
        for _ in 0..4096 {
            let mut report = MaintainReport::default();
            let closed = self
                .storage
                .maintain_into(&mut generous(), &mut report, |member| {
                    removed.push(member.allocation.slot_index());
                })
                .expect("premise: maintenance of a live storage runs");
            assert!(closed.is_none(), "premise: the storage is open");
            for slot in removed.drain(..) {
                self.forget(slot);
            }
            if report.evicted == 0 && !report.more_work {
                return;
            }
        }
    }

    /// The maximal run of units no resident holds around `unit`, looking
    /// at most `reach` units each way.
    fn run_around(&self, unit: usize, reach: usize) -> (usize, usize) {
        let (floor, ceiling) = (
            unit.saturating_sub(reach),
            (unit + reach).min(self.owner.len()),
        );
        let (mut low, mut high) = (unit, unit + 1);
        while low > floor && self.owner[low - 1] == 0 {
            low -= 1;
        }
        while high < ceiling && self.owner[high] == 0 {
            high += 1;
        }
        (low, high)
    }

    /// The prototype's answer to a reservation with no run: SIEVE's victim
    /// by one `evict_step`, then the residents beside the run its return
    /// leaves, the shorter first, until that run holds an object of `body`
    /// bytes or 64 of them went. A resident whose visited bit is set stays
    /// unless `hot`.
    fn reclaim_run(&mut self, body: usize, hot: bool) {
        let want = ObjectGeometry::new((METADATA + body) as u64, &self.record)
            .expect("premise: the body is under the object limit")
            .units(0) as usize;
        let report = self
            .storage
            .evict_step(&mut generous(), |_, _| true)
            .expect("premise: an eviction step on a live storage runs");
        let Some(Commit::Evicted { victim, .. }) = report.commit else {
            return;
        };
        let Some(resident) = self.residents[victim.slot_index()] else {
            return;
        };
        self.forget(victim.slot_index());
        self.taken += 1;
        for _ in 0..64 {
            let (low, high) = self.run_around(resident.start, want);
            if high - low >= want {
                break;
            }
            let left = if low > 0 { self.owner[low - 1] } else { 0 };
            let right = self.owner.get(high).copied().unwrap_or(0);
            let pick = [left, right]
                .into_iter()
                .filter(|&held| held != 0)
                .filter(|&held| {
                    let word = self
                        .storage
                        .live_pool()
                        .expect("a live pool")
                        .word(held as usize - 1);
                    hot || word & super::word::VISITED == 0
                })
                .min_by_key(|&held| {
                    self.residents[held as usize - 1].map_or(usize::MAX, |r| r.len)
                });
            let Some(pick) = pick else { break };
            let slot = pick as usize - 1;
            let neighbour = self.residents[slot].expect("a unit's holder is resident");
            // A removal that finds its object gone leaves nothing to undo:
            // the map forgets the resident either way.
            let _ = self
                .storage
                .remove(&neighbour.key, neighbour.id, TRIES, &mut generous());
            self.forget(slot);
            self.neighbours += 1;
        }
    }

    /// Fills `key` with a body of `body` bytes: settled maintenance, then
    /// one reservation, again after each refusal.
    fn fill(&mut self, key: Key, body: usize) {
        let mut reclaims = 0;
        for _ in 0..1024 {
            self.settle();
            let mut allocation =
                match self
                    .storage
                    .reserve(Some(METADATA), Some(body), &mut generous())
                {
                    Ok(allocation) => allocation,
                    Err(ReserveError::PayloadFull) if self.demand => {
                        self.reclaim_run(body, reclaims >= self.cold);
                        reclaims += 1;
                        continue;
                    }
                    Err(_) => continue,
                };
            let locator = allocation.locator();
            allocation.mark_written();
            let completed = allocation
                .complete(key, u64::MAX, &mut generous())
                .ok()
                .expect("a reserved fill completes");
            let id = completed
                .publish(TRIES, &mut generous())
                .expect("a completed fill publishes");
            let (start, len) = (locator.start_unit() as usize, locator.len_units() as usize);
            let slot = id.slot_index();
            self.forget(slot);
            self.residents[slot] = Some(Resident {
                key,
                id,
                start,
                len,
            });
            self.owner[start..start + len].fill(slot as u32 + 1);
            self.fills += 1;
            return;
        }
        panic!("a fill of {body} bytes found no room in 1024 settled tries");
    }
}

/// Runs `shape` from `seed` and returns one `ENG` line for the end of the
/// warm-up, window -1, and one for each window after it.
fn run(shape: Shape, seed: u64) -> Vec<String> {
    FREE_UNIT_HEADROOM.with(|flag| flag.set(shape.demand));
    let mut rng = Rng(seed);
    let (storage, record) = storage(shape);
    let short = Population::new(0, 8 * shape.units / 3, || SHORT[(rng.next() % 3) as usize]);
    let long = Population::new(1 << 30, 8 * shape.units / 59, || LONG);
    let mut reader = storage.register().expect("premise: a registration is free");
    let mut driver = Driver {
        storage: &storage,
        record,
        demand: shape.demand,
        cold: shape.cold,
        residents: vec![None; shape.slots],
        // Room past the payload for a locator that counts the volume's
        // metadata prefix.
        owner: vec![0; shape.units + 4096],
        fills: 0,
        taken: 0,
        neighbours: 0,
    };
    let rule = match (shape.demand, shape.cold) {
        (false, _) => "engine",
        (true, 0) => "demand-hot",
        (true, _) => "demand",
    };
    let mut lines = Vec::new();
    let mut before = (0u64, 0u64, 0u64, 0u64);
    for window in -1..shape.windows as i64 {
        // Requests and hits, short then long.
        let mut asked = [(0u64, 0u64); 2];
        let requests = if window < 0 { shape.warm } else { shape.window };
        for _ in 0..requests {
            let to_long = usize::from(window >= 0 && rng.unit() < shape.share);
            let (key, body) = [&short, &long][to_long].draw(&mut rng);
            asked[to_long].0 += 1;
            match lookup(&mut reader, &key, RETRIES) {
                Ok(lease) => {
                    drop(lease);
                    asked[to_long].1 += 1;
                }
                Err(LookupError::Missing) => driver.fill(key, body),
                Err(other) => panic!("a lookup with nothing held: {other:?}"),
            }
        }
        let domain = storage.domain_report().expect("premise: a live domain");
        let now = (
            driver.fills,
            storage.maintain_totals().evicted as u64,
            driver.taken,
            driver.neighbours,
        );
        let share = |units: u64| units as f64 / shape.units as f64;
        let ratio = |(asked, hits): (u64, u64)| hits as f64 / asked.max(1) as f64;
        let hits = asked[0].1 + asked[1].1;
        lines.push(format!(
            "ENG rule={rule} seed={seed} window={window} occupancy={:.5} placeable={:.5} \
             unplaceable={:.5} longest_run={} members={} short_hit={:.5} long_hit={:.5} \
             hit={:.5} fills={} victims={} taken={} neighbours={}",
            1.0 - share(domain.free_units),
            share(domain.placeable_units),
            share(domain.free_units - domain.placeable_units),
            domain.longest_run,
            domain.members,
            ratio(asked[0]),
            ratio(asked[1]),
            hits as f64 / requests as f64,
            now.0 - before.0,
            now.1 - before.1,
            now.2 - before.2,
            now.3 - before.3,
        ));
        before = now;
    }
    lines
}

/// Runs `shape` on eight seeds under the engine's rule, under the
/// prototype's with every neighbour taken, and under the prototype's with
/// sixteen victims of cold neighbours first, one thread a run, and prints
/// the lines in that order.
fn table(shape: Shape) {
    let lines = std::thread::scope(|scope| {
        let runs: Vec<_> = [(false, 0), (true, 0), (true, 16)]
            .into_iter()
            .flat_map(|rule| (1..=8u64).map(move |seed| (rule, seed)))
            .map(|((demand, cold), seed)| {
                scope.spawn(move || {
                    run(
                        Shape {
                            demand,
                            cold,
                            ..shape
                        },
                        seed,
                    )
                })
            })
            .collect();
        runs.into_iter()
            .flat_map(|run| run.join().expect("a run ends"))
            .collect::<Vec<_>>()
    });
    for line in lines {
        println!("{line}");
    }
}

/// A 128 MiB volume with 16,384 slots that admits a long object, warmed
/// for 400,000 requests and read in forty windows of ten thousand.
fn small(share: f64) -> Shape {
    Shape {
        units: 1 << 15,
        slots: 1 << 14,
        body_cap: LONG,
        share,
        warm: 400_000,
        window: 10_000,
        windows: 40,
        demand: false,
        cold: 0,
    }
}

/// A 1 GiB volume with 131,072 slots that admits a long object, warmed for
/// 3,200,000 requests and read in forty windows of eighty thousand.
fn large(share: f64) -> Shape {
    Shape {
        units: 1 << 18,
        slots: 1 << 17,
        body_cap: LONG,
        share,
        warm: 3_200_000,
        window: 80_000,
        windows: 40,
        demand: false,
        cold: 0,
    }
}

#[test]
#[ignore = "a measurement of the engine with short objects alone"]
fn reclaim_engine_short_alone() {
    table(small(0.0));
}

/// The control of the charge: the same short objects on a volume that
/// admits nothing longer, so its charge is four units.
#[test]
#[ignore = "a measurement of the engine with short objects alone"]
fn reclaim_engine_short_alone_short_charge() {
    table(Shape {
        body_cap: SHORT[1],
        ..small(0.0)
    });
}

#[test]
#[ignore = "a measurement of the engine under a change of mix"]
fn reclaim_engine_shift_rare() {
    table(small(0.02));
}

#[test]
#[ignore = "a measurement of the engine under a change of mix"]
fn reclaim_engine_shift_quarter() {
    table(small(0.25));
}

#[test]
#[ignore = "a measurement of the engine with short objects alone"]
fn reclaim_engine_large_short_alone() {
    table(large(0.0));
}

#[test]
#[ignore = "a measurement of the engine under a change of mix"]
fn reclaim_engine_large_shift_rare() {
    table(large(0.02));
}

#[test]
#[ignore = "a measurement of the engine under a change of mix"]
fn reclaim_engine_large_shift_quarter() {
    table(large(0.25));
}
