//! Prototype harness of an outside explore seat: the reclaim an operating
//! system's page reclaim uses for a contiguous request ("lumpy reclaim",
//! and a watermark kept in single pages with a high-order request served
//! on demand) beside SIEVE order, over the real [`ExtentAllocator`] under
//! the headroom rule of `storage/maintain.rs`.
//!
//! This is a model, not the engine; `storage/reclaim_engine_explore_tests.rs`
//! runs the same workloads on the engine. The model keeps what the question
//! needs and nothing else:
//!
//! - Units come from the real allocator, placed as the builder places them:
//!   one `reserve_run` for the full extents left, the last extent joining
//!   the run where the fit allows, and a return for each extent of a victim.
//! - An object's extents and their units come from the real
//!   `ObjectGeometry` under a record configuration with 8192-byte chunks.
//! - Headroom is the rule of `maintain.rs` with no escrow and no in-flight
//!   term: evict one victim while `placeable < low_units`, with
//!   `low_units = R + Cmax`.
//! - SIEVE is the paper's algorithm: the hand walks from the tail toward
//!   the head, clears a visited bit and moves on, and takes the first
//!   member with a clear bit.
//!
//! Left out: leases, grace, expiry, replacement, budgets, the escrow of
//! builders in flight and every device effect. A victim's units return at
//! once.
//!
//! A stationary run prints one `ROW` line. A run with a change of mix, a
//! cache warmed on short objects and then asked for long ones in a share of
//! its requests, prints one `WIN` line a window. Every run takes each
//! [`Policy`] on each seed. The runs are `#[ignore]`d: they measure, they
//! judge nothing.

use std::time::Instant;

use super::super::budget::WorkBudget;
use super::super::layout::ObjectGeometry;
use super::super::record::{RecordConfig, ValidRecordConfig};
use super::index::index_nodes;
use super::{
    ExtentAllocator, ExtentLocator, ExtentRefusal, ExtentRoot, HeldPhase, RunNode, index_capacity,
    space_words,
};

const NONE: u32 = u32::MAX;
/// Steps a placement call may spend; far above any search of these volumes.
const LIMIT: usize = 1 << 20;
/// The clean reserve `R` of the model's volumes, in units.
const CLEAN_RESERVE: u64 = 64;

/// SplitMix64, the seeded generator of every draw.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A draw in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The object sizes of a catalog.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sizes {
    /// The four payload lengths of `campaign-perf/bench/workload.json`,
    /// metadata included, in equal shares.
    House,
    /// Log-uniform between 4 KiB and 4 MiB: objects of one to seventeen
    /// extents with tails of every length.
    Wide,
    /// Uniform between 1 KiB and 248 KiB: one extent each, of 1 to 62 units.
    Small,
    /// The three short lengths of the house mix alone: two to four units.
    Tiny,
    /// The long length of the house mix alone: 59 units.
    Long,
}

impl Sizes {
    fn draw(self, rng: &mut Rng) -> u32 {
        match self {
            Sizes::House => [8192 + 48, 15743 + 48, 241_011 + 48, 8076][(rng.next() % 4) as usize],
            Sizes::Wide => {
                let (low, high) = ((4096f64).ln(), (4_194_304f64).ln());
                (low + rng.unit() * (high - low)).exp() as u32
            }
            Sizes::Small => 1024 + (rng.next() % (253_952 - 1024)) as u32,
            Sizes::Tiny => [8192 + 48, 15743 + 48, 8076][(rng.next() % 3) as usize],
            Sizes::Long => 241_011 + 48,
        }
    }
}

/// How a victim is chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Policy {
    /// SIEVE's victim, nothing else: the engine's rule.
    Sieve,
    /// SIEVE's victim, then the device neighbours of the run its return
    /// leaves, while that run is shorter than the charge `c` and a
    /// neighbour's visited bit is clear; at most `extra` neighbours.
    Lumpy { extra: u32 },
    /// As `Lumpy`, but a neighbour is taken whatever its visited bit says.
    LumpyHot { extra: u32 },
    /// Of the next `k` SIEVE candidates within `4 k` members of the hand,
    /// the one whose return adds the most placeable units; SIEVE's own
    /// victim on a tie.
    BestOf { k: u32 },
    /// SIEVE's victim alone for the first `after` victims of one fill's
    /// headroom; from then on, while the fill still lacks its placeable
    /// units, each victim's neighbours as `Lumpy` (`hot` false) or
    /// `LumpyHot` (`hot` true) takes them.
    Escalate { after: u32, extra: u32, hot: bool },
    /// Headroom on free units, whatever their runs: SIEVE's victim while the
    /// free units are under `low_units`. A placement that finds no run of
    /// its extent's units takes SIEVE's victim and the neighbours of the run
    /// its return leaves until that run holds the extent, as `Lumpy` or
    /// `LumpyHot` picks them: the reclaim of a kernel that serves a
    /// high-order request on demand and keeps its watermark in single pages.
    Demand { extra: u32, hot: bool },
    /// As `Demand`, with neighbours taken as `Lumpy` takes them for the
    /// first `cold` victims of one fill and as `LumpyHot` from then on.
    DemandThen { extra: u32, cold: u32 },
    /// The watermark follows the demand, as a reclaim daemon woken for an
    /// order keeps that order's watermark and falls back to single pages.
    /// A fill whose first extent charges at least half the charge arms the
    /// placeable watermark for the next `quiet` fills. While armed,
    /// headroom is the engine's with `Escalate`'s neighbours past `after`
    /// victims, cold ones for sixteen victims more and any from then on.
    /// While not armed, headroom counts free units. A placement with no run
    /// is served as `DemandThen` serves it, cold for sixteen victims.
    Armed { after: u32, extra: u32, quiet: u64 },
}

/// One catalog object: its payload bytes and, while resident, its extents,
/// its visited bit and its place in SIEVE's list.
struct Object {
    len: u32,
    extents: Vec<ExtentLocator>,
    visited: bool,
    newer: u32,
    older: u32,
}

/// What a run counts from its warm-up on.
#[derive(Default, Clone, Copy)]
struct Counts {
    requests: u64,
    hits: u64,
    bytes: u64,
    hit_bytes: u64,
    fills: u64,
    /// Victims SIEVE's order named, the headroom's and the no-fit ones.
    victims: u64,
    /// Victims taken as a neighbour of one.
    neighbours: u64,
    /// Victims taken because a placement found no run above the watermark.
    no_fit: u64,
    samples: u64,
    resident_units: u64,
    placeable_units: u64,
}

/// The cache model over one allocator.
struct Model<'t> {
    alloc: ExtentAllocator<'t>,
    record: ValidRecordConfig,
    objects: Vec<Object>,
    /// The key that holds each unit, or `NONE`.
    owner: Vec<u32>,
    head: u32,
    tail: u32,
    hand: u32,
    members: u64,
    resident_units: u64,
    charge: u64,
    low_units: u64,
    policy: Policy,
    /// Victims of the fill in hand.
    episode: u32,
    /// Fills so far, and the fill at which an `Armed` watermark disarms.
    clock: u64,
    armed_until: u64,
    counts: Counts,
}

impl Model<'_> {
    fn geometry(&self, key: u32) -> ObjectGeometry {
        ObjectGeometry::new(u64::from(self.objects[key as usize].len), &self.record)
            .expect("premise: a catalog object is under the object limit")
    }

    fn resident(&self, key: u32) -> bool {
        !self.objects[key as usize].extents.is_empty()
    }

    fn link_head(&mut self, key: u32) {
        let old = self.head;
        let object = &mut self.objects[key as usize];
        (object.newer, object.older, object.visited) = (NONE, old, false);
        if old == NONE {
            self.tail = key;
        } else {
            self.objects[old as usize].newer = key;
        }
        self.head = key;
        self.members += 1;
    }

    fn unlink(&mut self, key: u32) {
        let (newer, older) = {
            let object = &self.objects[key as usize];
            (object.newer, object.older)
        };
        if self.hand == key {
            self.hand = newer;
        }
        match newer {
            NONE => self.head = older,
            newer => self.objects[newer as usize].older = older,
        }
        match older {
            NONE => self.tail = newer,
            older => self.objects[older as usize].newer = newer,
        }
        self.members -= 1;
    }

    /// Returns every extent of `key` and takes it out of the list.
    fn evict(&mut self, key: u32) {
        let extents = std::mem::take(&mut self.objects[key as usize].extents);
        assert!(!extents.is_empty(), "a victim is resident");
        for locator in extents {
            let (start, len) = (locator.start_unit() as usize, locator.len_units() as usize);
            self.alloc
                .release(locator, HeldPhase::Reserved, 0)
                .expect("a resident extent is held");
            self.owner[start..start + len].fill(NONE);
            self.resident_units -= len as u64;
        }
        self.unlink(key);
    }

    /// SIEVE's walk: clears visited bits from the hand toward the head,
    /// wrapping to the tail, and rests the hand on the first member with a
    /// clear bit, which it returns.
    fn candidate(&mut self) -> u32 {
        assert!(self.members > 0, "a walk needs a member");
        let mut at = if self.hand == NONE {
            self.tail
        } else {
            self.hand
        };
        while self.objects[at as usize].visited {
            self.objects[at as usize].visited = false;
            at = match self.objects[at as usize].newer {
                NONE => self.tail,
                newer => newer,
            };
        }
        self.hand = at;
        at
    }

    /// The maximal run of units that are free or `key`'s around `unit`,
    /// looking at most `reach` units each way.
    fn run_around(&self, unit: usize, key: u32, reach: usize) -> (usize, usize) {
        let open = |unit: usize| self.owner[unit] == NONE || self.owner[unit] == key;
        let (floor, ceiling) = (
            unit.saturating_sub(reach),
            (unit + reach).min(self.owner.len()),
        );
        let (mut low, mut high) = (unit, unit + 1);
        while low > floor && open(low - 1) {
            low -= 1;
        }
        while high < ceiling && open(high) {
            high += 1;
        }
        (low, high)
    }

    /// The placeable units the return of `key` would add: over the runs its
    /// return leaves, `f` of each less `f` of the free runs inside it now,
    /// with `f(L) = L - L mod c`.
    fn gain(&self, key: u32) -> u64 {
        let c = self.charge as usize;
        let f = |len: usize| len - len % c;
        let mut seen: Vec<(usize, usize)> = Vec::new();
        let mut gain = 0;
        for locator in &self.objects[key as usize].extents {
            let run = self.run_around(locator.start_unit() as usize, key, 4 * c);
            if seen.contains(&run) {
                continue;
            }
            seen.push(run);
            let (mut before, mut free) = (0, 0);
            for unit in run.0..run.1 {
                if self.owner[unit] == NONE {
                    free += 1;
                } else {
                    before += f(free);
                    free = 0;
                }
            }
            gain += f(run.1 - run.0) - before - f(free);
        }
        gain as u64
    }

    /// Takes one victim by the policy, and the neighbours the policy adds.
    fn evict_one(&mut self) {
        let first = self.candidate();
        self.counts.victims += 1;
        self.episode += 1;
        match self.policy {
            Policy::Sieve => self.evict_at_hand(first),
            Policy::Lumpy { extra } => self.evict_lumpy(first, extra, false, self.charge),
            Policy::LumpyHot { extra } => self.evict_lumpy(first, extra, true, self.charge),
            Policy::Demand { .. } | Policy::DemandThen { .. } => self.evict_at_hand(first),
            Policy::Armed { after, extra, .. } => {
                if self.clock < self.armed_until && self.episode > after {
                    self.evict_lumpy(first, extra, self.episode > after + 16, self.charge);
                } else {
                    self.evict_at_hand(first);
                }
            }
            Policy::Escalate { after, extra, hot } => {
                if self.episode > after {
                    self.evict_lumpy(first, extra, hot, self.charge);
                } else {
                    self.evict_at_hand(first);
                }
            }
            Policy::BestOf { k } => {
                let (mut best, mut best_gain) = (first, self.gain(first));
                let (mut at, mut found) = (first, 1);
                for _ in 0..4 * k {
                    at = match self.objects[at as usize].newer {
                        NONE => self.tail,
                        newer => newer,
                    };
                    if at == first || found == k {
                        break;
                    }
                    if self.objects[at as usize].visited {
                        continue;
                    }
                    found += 1;
                    let gain = self.gain(at);
                    if gain > best_gain {
                        (best, best_gain) = (at, gain);
                    }
                }
                if best == first {
                    self.evict_at_hand(first);
                } else {
                    self.evict(best);
                }
            }
        }
    }

    /// Evicts the hand's member and rests the hand on its head-side neighbour.
    fn evict_at_hand(&mut self, key: u32) {
        debug_assert_eq!(self.hand, key);
        self.evict(key);
    }

    /// Lumpy reclaim: SIEVE's victim, then neighbours of the run around its
    /// first extent while that run is shorter than `want` units.
    fn evict_lumpy(&mut self, first: u32, extra: u32, hot: bool, want: u64) {
        let anchor = self.objects[first as usize].extents[0].start_unit() as usize;
        self.evict(first);
        let c = want as usize;
        for _ in 0..extra {
            let (low, high) = self.run_around(anchor, NONE, c);
            if high - low >= c {
                break;
            }
            let left = if low > 0 { self.owner[low - 1] } else { NONE };
            let right = self.owner.get(high).copied().unwrap_or(NONE);
            let pick = [left, right]
                .into_iter()
                .filter(|&key| key != NONE && self.resident(key))
                .filter(|&key| hot || !self.objects[key as usize].visited)
                .min_by_key(|&key| {
                    let object = &self.objects[key as usize];
                    let units: u32 = object.extents.iter().map(|e| e.len_units()).sum();
                    (object.visited, units)
                });
            let Some(neighbour) = pick else { break };
            self.counts.neighbours += 1;
            self.evict(neighbour);
        }
    }

    /// The volume is short of headroom: of placeable units, as `maintain.rs`
    /// reads it, or of free units under `Demand`.
    fn short(&self) -> bool {
        match self.policy {
            Policy::Demand { .. } | Policy::DemandThen { .. } => {
                self.owner.len() as u64 - self.resident_units < self.low_units
            }
            Policy::Armed { .. } if self.clock >= self.armed_until => {
                self.owner.len() as u64 - self.resident_units < self.low_units
            }
            _ => self.alloc.placeable() < self.low_units,
        }
    }

    /// One more victim for a placement that found no run of `units` units.
    fn evict_for(&mut self, units: u64) {
        match self.policy {
            Policy::Armed { extra, .. } => {
                let first = self.candidate();
                self.counts.victims += 1;
                self.episode += 1;
                self.evict_lumpy(first, extra, self.episode > 16, units);
            }
            Policy::DemandThen { extra, cold } => {
                let first = self.candidate();
                self.counts.victims += 1;
                self.episode += 1;
                self.evict_lumpy(first, extra, self.episode > cold, units);
            }
            Policy::Demand { extra, hot } => {
                let first = self.candidate();
                self.counts.victims += 1;
                self.evict_lumpy(first, extra, hot, units);
            }
            _ => self.evict_one(),
        }
    }

    /// A miss: headroom as `maintain.rs` keeps it, then the builder's
    /// placement, with one more victim for each run the placement lacks.
    fn fill(&mut self, key: u32) {
        self.episode = 0;
        self.clock += 1;
        let geometry = self.geometry(key);
        if let Policy::Armed { quiet, .. } = self.policy
            && geometry.units(0) * 2 >= self.charge
        {
            self.armed_until = self.clock + quiet;
        }
        while self.short() && self.members > 0 {
            self.evict_one();
        }
        let count = geometry.extents();
        let last = geometry.extent(count - 1).units as u32;
        let mut extents = Vec::with_capacity(count as usize);
        let mut placed = 0;
        while placed < count {
            let units = geometry.extent(placed).units as u32;
            let full = count - 1 - placed;
            let (wanted, tail) = if full > 0 {
                (full, Some((last, 0)))
            } else {
                (1, None)
            };
            let mut budget = WorkBudget::new(LIMIT);
            let run = match self
                .alloc
                .reserve_run(units, wanted, 0, tail, LIMIT, &mut budget)
            {
                Ok(run) => run,
                Err(ExtentRefusal::NoFit { .. }) => {
                    assert!(self.members > 0, "an empty volume holds the largest object");
                    self.counts.no_fit += 1;
                    self.evict_for(u64::from(units));
                    continue;
                }
                Err(refusal) => panic!("a placement refused: {refusal:?}"),
            };
            let mut hold = |locator: ExtentLocator| {
                let (start, len) = (locator.start_unit() as usize, locator.len_units() as usize);
                self.owner[start..start + len].fill(key);
                self.resident_units += len as u64;
                extents.push(locator);
            };
            for index in 0..run.taken {
                let start = run.first.start_unit() + u64::from(index * units);
                hold(ExtentLocator::new(start, units).expect("a reserved extent is locatable"));
            }
            placed += run.taken;
            if let Some(located) = run.tail {
                hold(located);
                placed += 1;
            }
        }
        self.objects[key as usize].extents = extents;
        self.link_head(key);
        self.counts.fills += 1;
    }
}

impl Model<'_> {
    /// One request of `key`: a hit sets its visited bit, a miss fills it.
    /// Returns whether it hit.
    fn request(&mut self, key: u32) -> bool {
        let len = u64::from(self.objects[key as usize].len);
        self.counts.requests += 1;
        self.counts.bytes += len;
        if self.resident(key) {
            self.objects[key as usize].visited = true;
            self.counts.hits += 1;
            self.counts.hit_bytes += len;
            true
        } else {
            self.fill(key);
            false
        }
    }

    /// Adds one sample of the resident and the placeable units.
    fn sample(&mut self) {
        self.counts.samples += 1;
        self.counts.resident_units += self.resident_units;
        self.counts.placeable_units += self.alloc.placeable();
    }
}

/// The keys of one population, `first` onward, under a Zipf popularity.
struct Population {
    first: u32,
    cumulative: Vec<f64>,
}

impl Population {
    fn draw(&self, rng: &mut Rng) -> u32 {
        let sum = *self.cumulative.last().expect("a population holds a key");
        let point = rng.unit() * sum;
        let rank = self.cumulative.partition_point(|&c| c <= point);
        self.first + rank.min(self.cumulative.len() - 1) as u32
    }
}

/// Every object of a run, its populations, and the units of its largest
/// object with those of that object's first extent, the charge `c`.
struct Catalog {
    record: ValidRecordConfig,
    objects: Vec<Object>,
    populations: Vec<Population>,
    largest: u64,
    charge: u64,
}

impl Catalog {
    fn new() -> Self {
        Self {
            record: RecordConfig { chunk_len: 8192 }
                .validate()
                .expect("premise: an 8192-byte chunk is a valid record configuration"),
            objects: Vec::new(),
            populations: Vec::new(),
            largest: 0,
            charge: 0,
        }
    }

    /// Adds a population of `sizes` whose objects charge `units` units in
    /// all, popular by Zipf `alpha` in the order drawn.
    fn add(&mut self, sizes: Sizes, units: u64, alpha: f64, rng: &mut Rng) {
        let first = self.objects.len();
        let mut total = 0;
        while total < units {
            let len = sizes.draw(rng);
            let geometry =
                ObjectGeometry::new(u64::from(len), &self.record).expect("under the limit");
            let charged = geometry.total_units();
            total += charged;
            if charged > self.largest {
                (self.largest, self.charge) = (charged, geometry.units(0));
            }
            self.objects.push(Object {
                len,
                extents: Vec::new(),
                visited: false,
                newer: NONE,
                older: NONE,
            });
        }
        let mut cumulative = Vec::with_capacity(self.objects.len() - first);
        let mut sum = 0.0;
        for rank in 1..=self.objects.len() - first {
            sum += (rank as f64).powf(-alpha);
            cumulative.push(sum);
        }
        self.populations.push(Population {
            first: first as u32,
            cumulative,
        });
    }
}

/// The allocator's tables of one run.
struct Tables {
    root: ExtentRoot,
    space: Vec<u64>,
    nodes: Vec<RunNode>,
}

impl Tables {
    fn new(units: u64, slots: usize) -> Self {
        Self {
            root: ExtentRoot::default(),
            space: vec![u64::MAX; space_words(units)],
            nodes: vec![RunNode::default(); index_nodes(index_capacity(slots))],
        }
    }

    /// An empty cache of `units` units over `catalog` under `policy`, with
    /// the catalog's populations.
    fn model(
        &mut self,
        units: u64,
        slots: usize,
        catalog: Catalog,
        policy: Policy,
    ) -> (Model<'_>, Vec<Population>) {
        let alloc = ExtentAllocator::init(
            units,
            1,
            index_capacity(slots),
            catalog.charge,
            &mut self.root,
            &mut self.space,
            &mut self.nodes,
        )
        .expect("premise: the tables fit the volume");
        let model = Model {
            alloc,
            record: catalog.record,
            objects: catalog.objects,
            owner: vec![NONE; units as usize],
            head: NONE,
            tail: NONE,
            hand: NONE,
            members: 0,
            resident_units: 0,
            charge: catalog.charge,
            low_units: CLEAN_RESERVE + catalog.largest,
            policy,
            episode: 0,
            clock: 0,
            armed_until: 0,
            counts: Counts::default(),
        };
        (model, catalog.populations)
    }
}

/// One stationary configuration.
#[derive(Clone, Copy)]
struct Shape {
    sizes: Sizes,
    /// Payload units of the volume.
    units: u64,
    /// Slots the run index is sized for.
    slots: usize,
    /// The catalog's units over the volume's.
    catalog: u64,
    /// The exponent of the Zipf popularity.
    alpha: f64,
    warm: u64,
    measured: u64,
}

/// Runs `shape` under `policy` from `seed` and returns its `ROW` line.
fn run(shape: Shape, policy: Policy, seed: u64) -> String {
    let mut rng = Rng(seed);
    let mut catalog = Catalog::new();
    catalog.add(
        shape.sizes,
        shape.catalog * shape.units,
        shape.alpha,
        &mut rng,
    );
    let keys = catalog.objects.len();
    let mut tables = Tables::new(shape.units, shape.slots);
    let (mut model, populations) = tables.model(shape.units, shape.slots, catalog, policy);
    let started = Instant::now();
    for request in 0..shape.warm + shape.measured {
        if request == shape.warm {
            model.counts = Counts::default();
        }
        let key = populations[0].draw(&mut rng);
        model.request(key);
        if request % 1024 == 0 {
            model.sample();
        }
    }
    let c = model.counts;
    let per = |sum: u64| sum as f64 / c.samples as f64 / shape.units as f64;
    let (occupancy, placeable) = (per(c.resident_units), per(c.placeable_units));
    format!(
        "ROW sizes={:?} policy={:?} seed={seed} units={} keys={keys} c={} low={} \
         requests={} occupancy={occupancy:.5} placeable={placeable:.5} unplaceable={:.5} \
         hit={:.5} byte_hit={:.5} fills={} victims={} neighbours={} no_fit={} drops={} secs={:.1}",
        shape.sizes,
        policy,
        shape.units,
        model.charge,
        model.low_units,
        c.requests,
        1.0 - occupancy - placeable,
        c.hits as f64 / c.requests as f64,
        c.hit_bytes as f64 / c.bytes as f64,
        c.fills,
        c.victims,
        c.neighbours,
        c.no_fit,
        model.alloc.drops(),
        started.elapsed().as_secs_f64(),
    )
}

/// A change of mix: a cache warmed on the short objects alone, then asked
/// for the long objects in `share` of its requests.
#[derive(Clone, Copy)]
struct Shift {
    units: u64,
    slots: usize,
    catalog: u64,
    alpha: f64,
    /// The share of the requests for long objects from the change on.
    share: f64,
    /// Requests ahead of the change, short objects alone.
    warm: u64,
    /// Requests of one window from the change on, and the windows.
    window: u64,
    windows: u64,
}

/// Runs `shape` under `policy` from `seed` and returns one `WIN` line for
/// each window from the change on, behind one for the last window of the
/// warm-up, window -1.
fn shift(shape: Shift, policy: Policy, seed: u64) -> Vec<String> {
    let mut rng = Rng(seed);
    let mut catalog = Catalog::new();
    let units = shape.catalog * shape.units;
    catalog.add(Sizes::Tiny, units, shape.alpha, &mut rng);
    catalog.add(Sizes::Long, units, shape.alpha, &mut rng);
    let mut tables = Tables::new(shape.units, shape.slots);
    let (mut model, populations) = tables.model(shape.units, shape.slots, catalog, policy);
    // The last window of the warm-up is read as window -1.
    let first = if shape.warm >= shape.window { -1 } else { 0 };
    let unread = if first < 0 {
        shape.warm - shape.window
    } else {
        shape.warm
    };
    for _ in 0..unread {
        let key = populations[0].draw(&mut rng);
        model.request(key);
    }
    let share = |units: u64| units as f64 / shape.units as f64;
    let mut lines = Vec::new();
    for window in first..shape.windows as i64 {
        model.counts = Counts::default();
        // Requests and hits, short then long.
        let mut asked = [(0u64, 0u64); 2];
        let (mut least, mut most) = (u64::MAX, 0);
        for request in 0..shape.window {
            let long = usize::from(window >= 0 && rng.unit() < shape.share);
            let key = populations[long].draw(&mut rng);
            let hit = model.request(key);
            asked[long].0 += 1;
            asked[long].1 += u64::from(hit);
            if request % 64 == 0 {
                model.sample();
                least = least.min(model.resident_units);
                most = most.max(shape.units - model.resident_units - model.alloc.placeable());
            }
        }
        let c = model.counts;
        let mean = |sum: u64| share(sum) / c.samples as f64;
        let ratio = |(asked, hits): (u64, u64)| hits as f64 / asked.max(1) as f64;
        lines.push(format!(
            "WIN policy={:?} seed={seed} window={window} occupancy={:.5} least={:.5} \
             unplaceable={:.5} most_unplaceable={:.5} short_hit={:.5} long_hit={:.5} hit={:.5} \
             byte_hit={:.5} fills={} victims={} neighbours={} no_fit={} drops={}",
            policy,
            mean(c.resident_units),
            share(least),
            1.0 - mean(c.resident_units) - mean(c.placeable_units),
            share(most),
            ratio(asked[0]),
            ratio(asked[1]),
            c.hits as f64 / c.requests as f64,
            c.hit_bytes as f64 / c.bytes as f64,
            c.fills,
            c.victims,
            c.neighbours,
            c.no_fit,
            model.alloc.drops(),
        ));
    }
    lines
}

const SEEDS: [u64; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

const POLICIES: [Policy; 15] = [
    Policy::Sieve,
    Policy::Lumpy { extra: 8 },
    Policy::Lumpy { extra: 64 },
    Policy::LumpyHot { extra: 64 },
    Policy::BestOf { k: 16 },
    Policy::BestOf { k: 64 },
    Policy::Escalate {
        after: 8,
        extra: 64,
        hot: false,
    },
    Policy::Escalate {
        after: 8,
        extra: 64,
        hot: true,
    },
    Policy::Escalate {
        after: 32,
        extra: 64,
        hot: true,
    },
    Policy::Demand {
        extra: 64,
        hot: false,
    },
    Policy::Demand {
        extra: 64,
        hot: true,
    },
    Policy::DemandThen { extra: 64, cold: 4 },
    Policy::DemandThen {
        extra: 64,
        cold: 16,
    },
    Policy::Armed {
        after: 8,
        extra: 64,
        quiet: 4096,
    },
    Policy::Armed {
        after: 32,
        extra: 64,
        quiet: 4096,
    },
];

/// Runs `one` for every policy on every seed, one thread a run, and prints
/// the lines policy by policy.
fn table(one: impl Fn(Policy, u64) -> Vec<String> + Sync) {
    let one = &one;
    let lines = std::thread::scope(|scope| {
        let runs: Vec<_> = POLICIES
            .iter()
            .flat_map(|&policy| SEEDS.iter().map(move |&seed| (policy, seed)))
            .map(|(policy, seed)| scope.spawn(move || one(policy, seed)))
            .collect();
        runs.into_iter()
            .flat_map(|run| run.join().expect("a run ends"))
            .collect::<Vec<_>>()
    });
    for line in lines {
        println!("{line}");
    }
}

/// A 16 GiB volume under a catalog of eight times its units, Zipf 0.8.
fn volume(sizes: Sizes, slots: usize, warm: u64, measured: u64) -> Shape {
    Shape {
        sizes,
        units: 1 << 22,
        slots,
        catalog: 8,
        alpha: 0.8,
        warm,
        measured,
    }
}

/// A 4 GiB volume with a run index for `slots` slots, warmed on short
/// objects for `warm` requests, then read in 120 windows of fifty thousand
/// requests with `share` of them for long objects.
fn change(share: f64, slots: usize, warm: u64) -> Shift {
    Shift {
        units: 1 << 20,
        slots,
        catalog: 8,
        alpha: 0.8,
        share,
        warm,
        window: 50_000,
        windows: 120,
    }
}

#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_house() {
    let shape = volume(Sizes::House, 1 << 19, 3_000_000, 6_000_000);
    table(|policy, seed| vec![run(shape, policy, seed)]);
}

#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_wide() {
    let shape = volume(Sizes::Wide, 1 << 16, 600_000, 1_200_000);
    table(|policy, seed| vec![run(shape, policy, seed)]);
}

#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_small() {
    let shape = volume(Sizes::Small, 1 << 18, 1_500_000, 3_000_000);
    table(|policy, seed| vec![run(shape, policy, seed)]);
}

#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_tiny() {
    let shape = volume(Sizes::Tiny, 1 << 21, 6_000_000, 12_000_000);
    table(|policy, seed| vec![run(shape, policy, seed)]);
}

#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_shift_quarter() {
    table(|policy, seed| shift(change(0.25, 1 << 19, 4_000_000), policy, seed));
}

/// The same change with a run index that holds every free run the volume
/// can have, so the index drops none.
#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_shift_quarter_whole_index() {
    table(|policy, seed| shift(change(0.25, 1 << 23, 4_000_000), policy, seed));
}

/// The control of the change: the mixed requests from an empty volume.
#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_shift_quarter_from_empty() {
    table(|policy, seed| shift(change(0.25, 1 << 19, 0), policy, seed));
}

#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_shift_rare() {
    table(|policy, seed| shift(change(0.02, 1 << 19, 4_000_000), policy, seed));
}

/// The control with no change: short objects alone throughout, on a volume
/// whose charge is a long object's.
#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_short_alone() {
    table(|policy, seed| shift(change(0.0, 1 << 19, 4_000_000), policy, seed));
}

/// The scale of `storage/reclaim_engine_explore_tests.rs`: a 128 MiB volume
/// with 16,384 slots, warmed for 400,000 requests and read in forty windows
/// of ten thousand.
fn engine_scale(share: f64) -> Shift {
    Shift {
        units: 1 << 15,
        slots: 1 << 14,
        catalog: 8,
        alpha: 0.8,
        share,
        warm: 400_000,
        window: 10_000,
        windows: 40,
    }
}

#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_shift_quarter_engine_scale() {
    table(|policy, seed| shift(engine_scale(0.25), policy, seed));
}

#[test]
#[ignore = "a measurement of the reclaim prototype"]
fn reclaim_short_alone_engine_scale() {
    table(|policy, seed| shift(engine_scale(0.0), policy, seed));
}
