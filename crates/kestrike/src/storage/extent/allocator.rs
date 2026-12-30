//! `ExtentAllocator` reserves and returns space using a bitmap, run summaries, and a capped run index stored in caller-provided fixed tables.
//!
//! A call counts work in visits, one unit per step: one per bitmap word and summary node a search or a held check reads, the reads a full recomputation of the summaries it updates makes (see the `bitmap` module), and the index steps the `index` module counts: one per node a descent, a leaf walk or a path rebuild reads, one per first leaf read, two per level a split or a refill touches and one per new root.
//! A visit counts one step of work, including writes to nodes the step read and reads of the root record's tree mask and tree roots; an empty-tree lookup counts zero visits.

use super::super::budget::{BudgetExhausted, WorkBudget, WorkKind};
use super::super::device::IO_UNIT;
use super::super::ledger::LedgerOverflow;
use super::bitmap::{
    CHUNK, CHUNK_WORDS, Change, FANOUT, LEVEL_LIMIT, edge_chunk, levels, space_base,
};
use super::index::{
    Found, IndexHeads, MAX_HEIGHT, NONE, RunNode, SATURATED, Step, TREES, index_height,
    index_nodes, key_run, run_key, tree_of,
};
use super::locator::{ExtentLocator, LOCATOR_LEN_LIMIT, LOCATOR_START_LIMIT, pack};
use super::partition::{HeldPhase, RawPartition};
use super::parts::{self, Group};
use super::plan;

/// The allocator's header record.
///
/// [`ExtentAllocator::init`] overwrites every field, so the caller may pass any value; every later view reads the geometry and the index state it wrote.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExtentRoot {
    pub(super) ledger: RawPartition,
    pub(super) payload_units: u64,
    /// Word offsets of the summary levels, as [`space_base`] computes them.
    pub(super) base: [u64; LEVEL_LIMIT + 1],
    pub(super) levels: u32,
    /// The payload's part count: 1 from [`ExtentAllocator::init`], the count [`ExtentAllocator::place_in_parts`] sets, and the same count behind [`ExtentAllocator::restore_runs`].
    pub(super) parts: u32,
    pub(super) index: IndexHeads,
    /// Runs the index has left out since initialization: each run a full index refused or evicted, and each segment of a returned extent across a part's edge whose offer the return's work bound did not cover. While it is zero the index holds every maximal free run of a part.
    pub(super) drops: u64,
    /// The lowest chunk with fewer than [`CHUNK_WORDS`] words or an ancestor below the root with fewer than [`FANOUT`] children, as [`edge_chunk`] computes it: the chunk count when no chunk qualifies, and zero for a one-level volume; a one-chunk summary pass below it takes its visit count in closed form.
    pub(super) edge: u64,
    /// The full-extent charge `c` in units, positive, fixed by [`ExtentAllocator::init`] and kept by [`ExtentAllocator::restore_runs`].
    pub(super) charge: u64,
    /// `placeable` sums [`plan::placeable`]`(len, charge)` over the maximal free runs of the parts, where `len` is each run's length; the sum is at most the free units.
    pub(super) placeable: u64,
    /// `late[0]` holds a placement count. The remaining entries start with nonzero entries in ascending size order, followed by zeros. Each nonzero entry stores the extent size in units in its high six bits and the placement count for that size in its low ten bits.
    pub(super) late: [u16; LATE_SIZES + 1],
    /// `short[len - 1]` sums the units of the maximal free runs of the parts that are exactly `len` units long, for `len` from 1 to [`SHORT_RUNS`].
    pub(super) short: [u64; SHORT_RUNS],
    pub(super) hold_count: u32,
    pub(super) places: u32,
    /// The units the first `hold_count` entries of `holds` cover.
    pub(super) held_units: u64,
    /// The first `hold_count` entries identify the held runs.
    pub(super) holds: [ExtentLocator; HOLD_LIMIT],
    /// On an address-ordered volume, the unit where [`ExtentAllocator::next_fit`] starts its search. On a volume of several parts, the word's eight bytes, the lowest for part 0, hold each part's count of records out, which [`ExtentAllocator::record_out`] raises and [`ExtentAllocator::record_in`] lowers. Zero on a best-fit volume of one part.
    pub(super) cursor: u64,
    pub(super) group: Group,
}

impl Default for ExtentRoot {
    fn default() -> Self {
        Self {
            ledger: RawPartition::default(),
            payload_units: 0,
            base: Default::default(),
            levels: 0,
            parts: 1,
            index: IndexHeads::default(),
            drops: 0,
            edge: 0,
            charge: 0,
            placeable: 0,
            late: [0; LATE_SIZES + 1],
            short: [0; SHORT_RUNS],
            holds: [ExtentLocator::from_bits(0); HOLD_LIMIT],
            hold_count: 0,
            places: 0,
            held_units: 0,
            cursor: 0,
            group: Group::default(),
        }
    }
}

const _: () = assert!(size_of::<ExtentRoot>() == 3616);

/// `HOLD_LIMIT` caps the hold set's entry count.
pub(crate) const HOLD_LIMIT: usize = 64;

/// Run lengths the root's census counts: 1 to 62 units, each length below the 63 units of the largest extent.
const SHORT_RUNS: usize = 62;

const LATE: u16 = 1024;

const LATE_LEAST: u16 = 16;

const LATE_SIZES: usize = 7;

const LATE_COUNT_BITS: u32 = 10;
const _: () = assert!(LATE <= 1 << LATE_COUNT_BITS);

const HOLD_UNIT_SHARE: u64 = 16;

/// The hold set's unit cap is one sixteenth of `payload_units`, rounded down with a minimum cap of one unit.
pub(crate) fn hold_unit_limit(payload_units: u64) -> u64 {
    (payload_units / HOLD_UNIT_SHARE).max(1)
}

/// With every slot's extents returned, the hold set leaves `free_units` units free and `placeable_units` units placeable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HoldFloor {
    pub(crate) free_units: u64,
    pub(crate) placeable_units: u64,
}

/// The refusal an allocator constructor reports for its volume size, full-extent charge, index capacity, tables or held extents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtentConfigError {
    ZeroUnits,
    /// The full-extent charge is zero.
    ZeroCharge,
    /// The payload holds more units than a locator start can name.
    VolumeTooLarge {
        payload_units: u64,
    },
    /// The space table holds `len` words where the volume's bitmap and summaries take `needed`.
    SpaceLength {
        len: usize,
        needed: usize,
    },
    /// The index capacity is zero, or its node table would reach `2^32 - 1` nodes, the null link.
    IndexCapacity {
        capacity: usize,
    },
    /// The node table holds `len` nodes where an index of the requested capacity takes `needed`.
    IndexLength {
        len: usize,
        needed: usize,
    },
    /// The held run starting at `start` is empty, overlaps or precedes the one before it, or ends past the payload; or, at `start` equal to the payload's units, the held runs hold other than the caller's unit total or fewer bytes than its payload total.
    Held {
        start: u64,
    },
}

/// A reservation refused; the bitmap, the summaries, the index, the placeable count and the ledger are unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtentRefusal {
    /// `units` is zero or at least `2^24`, or `payload` exceeds `units` whole units.
    Length { units: u32, payload: usize },
    /// The budget holds fewer steps than the caller's work limit; it is unchanged.
    BudgetExhausted,
    /// No free run of a part holds `units` units, or the search passed the work limit or, behind an index miss on a volume of several parts, its share of that limit; the visits the search made, at most the limit, are debited.
    NoFit { units: u32 },
    /// The ledger refused the transition, which a conserved ledger never does; the search's visits are debited.
    Ledger,
}

/// A return refused; the bitmap, the summaries, the index, the placeable count and the ledger are unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtentStateError {
    /// The extent is empty, reaches past the volume, or covers a free unit.
    NotHeld,
    /// The ledger's terms cannot cover the payload in the phase the caller named and the extent's waste.
    Ledger,
}

impl From<BudgetExhausted> for ExtentRefusal {
    fn from(_: BudgetExhausted) -> Self {
        Self::BudgetExhausted
    }
}

impl From<LedgerOverflow> for ExtentRefusal {
    fn from(_: LedgerOverflow) -> Self {
        Self::Ledger
    }
}

impl From<LedgerOverflow> for ExtentStateError {
    fn from(_: LedgerOverflow) -> Self {
        Self::Ledger
    }
}

/// Entries of the run index for `slot_count` slots: `slot_count.div_ceil(8)`, at least one for any validated slot count.
pub(crate) fn index_capacity(slot_count: usize) -> usize {
    slot_count.div_ceil(8)
}

/// Nodes of the run index's table for `slot_count` slots: [`index_nodes`] of [`index_capacity`].
pub(crate) fn index_table_nodes(slot_count: usize) -> usize {
    index_nodes(index_capacity(slot_count))
}

/// `space_words` counts the bitmap words and every summary-level word for a payload of `payload_units` units.
pub(crate) fn space_words(payload_units: u64) -> usize {
    let (base, levels) = space_base(payload_units);
    base[levels] as usize
}

/// For `charge > 0`, summing `f(L) = L - L mod charge` over part lengths `L` gives an upper bound on placeable units in every allocation state. Within each part, free-run lengths total at most `L`, and `f(a) + f(b) <= f(a + b)`. The payload's first unit is device unit `offset_units`, and `count` is its [`part_count`](super::parts::part_count).
pub(crate) fn empty_placeable(
    payload_units: u64,
    offset_units: u64,
    charge: u64,
    count: u64,
) -> u64 {
    let begin = |part| parts::part_begin(payload_units, offset_units, count, part);
    (0..count)
        .map(|part| {
            let end = if part + 1 == count {
                payload_units
            } else {
                begin(part + 1)
            };
            plan::placeable(end - begin(part), charge)
        })
        .sum()
}

/// The most visits one reservation or return of an extent of at most `record_units` units can make on a volume of `payload_units` units with `slot_count` slots.
pub(crate) fn work_bound(payload_units: u64, slot_count: usize, record_units: u64) -> usize {
    bound(payload_units, index_capacity(slot_count), record_units)
}

/// [`work_bound`] for an index of `capacity` entries.
///
/// With `h` the inner levels one tree of the index reaches at most ([`index_height`]), `d` summary levels above the chunks, `w` bitmap words per chunk (at most 8) and `c` the chunks an extent of at most `record_units` units touches, `min(record_units / CHUNK + 2, volume_chunks)`:
/// a best-fit lookup costs `3h + 1`, a descent `h + 1`, a removal `3h`, an insertion at a found position `2h + 3`, an offer to a full index the minimum's first-leaf read, a removal, a descent and an insertion, a run-end search `w + 7d`, a held check `c w` and a summary update `c (w + 8d)`.
/// A take and a fallback each visit a fixed part plus the summary update, and a return visits its fixed part plus the update and the held check; the bound is the largest of the three.
/// On a volume of several parts a take makes up to two run-end searches, one at each edge of its part that the run touches, where the take of one part makes one; the fallback's fixed part exceeds the take's by a first fit and one visit more than an insertion, `8d + w + 1`, which covers the second search. A fallback there makes the searches of one part's fallback and goes on to a further bitmap run only while its visits stay inside the share that [`bounds`] leaves the searches, and a return makes those of one part's return.
pub(super) fn bound(payload_units: u64, capacity: usize, record_units: u64) -> usize {
    bounds(payload_units, capacity, record_units).0
}

/// [`bound`], and the visits of it that a fallback's searches may make: the bound less an offer and the summary update, which the fallback's take makes behind them.
fn bounds(payload_units: u64, capacity: usize, record_units: u64) -> (usize, usize) {
    let depth = levels(payload_units) as u64 - 1;
    let words = payload_units.div_ceil(64).min(CHUNK_WORDS);
    let height = index_height(capacity);
    let lookup = 3 * height + 1;
    let descent = height + 1;
    let remove = 3 * height;
    let insert = descent + 2 * height + 3;
    let offer = 1 + remove + insert;
    let run_end = words + (FANOUT - 1) * depth;
    let update = words + FANOUT * depth;
    let root = 1;
    let first_fit = FANOUT * depth + words;
    let take = root + lookup + run_end + remove + insert;
    let fallback = root + lookup + first_fit + run_end + offer;
    let reserve_fixed = take.max(fallback);
    let give_fixed = 2 * run_end + descent + 2 * (descent + remove) + offer;
    let chunks = (record_units / CHUNK + 2).min(payload_units.div_ceil(CHUNK));
    let whole = (reserve_fixed + chunks * update).max(give_fixed + chunks * (words + update));
    (whole as usize, (whole - offer - chunks * update) as usize)
}

/// What a run reservation placed: `taken >= 1` adjoining extents from
/// `first`, each of `first`'s units, then the tail extent right after them
/// when the call placed it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Run {
    pub first: ExtentLocator,
    pub taken: u32,
    pub tail: Option<ExtentLocator>,
}

/// Where a search placed a reservation.
enum Fit {
    /// The indexed run `start..start + len`, its length exact, inside the bitmap's maximal free run `low..top`.
    Indexed {
        found: Found,
        start: u64,
        len: u64,
        low: u64,
        top: u64,
    },
    /// The first fit at `start`, which begins the unindexed run `start..high`, a maximal free run of its part inside the bitmap's maximal free run `low..top`.
    Fallback {
        start: u64,
        high: u64,
        low: u64,
        top: u64,
    },
    /// `start..high` is the maximal free run selected in address order. The index may hold that run.
    Ordered {
        start: u64,
        high: u64,
    },
    Grouped {
        start: u64,
        high: u64,
        top: u64,
    },
}

/// The extent allocator of one volume, over tables it borrows and never grows.
///
/// The module's bitmap, summary, index, placeable-count and ledger invariants hold after every call. A reservation resets `work` after its checks and budget preflight, and a return resets it before its checks; each then counts its visits.
#[derive(Debug)]
pub(crate) struct ExtentAllocator<'t> {
    pub(super) root: &'t mut ExtentRoot,
    pub(super) space: &'t mut [u64],
    pub(super) nodes: &'t mut [RunNode],
    pub(super) work: usize,
    /// The inner nodes and children of the last descent, from a tree's root down.
    /// A split, a traced removal and a leaf walk read it, so each requires the path of the descent that produced its position or entry to be the most recent one.
    pub(super) path: [Step; MAX_HEIGHT],
    /// Whether the lookup of a volume of several parts orders its leaf's runs by the records out and the units, as [`place`](Self::place) sets it for one reservation: under a limit of at least the bound of the span asked for, which funds the take of any run of the leaf. Otherwise the leaf's own order stands.
    pub(super) by_count: bool,
    grouped: bool,
    /// The units of the run the caller keeps free for its largest record, which [`keep_run`](Self::keep_run) sets and a view starts at zero: on a volume of one part, no group opens in a run that holds as many units and would hold fewer with the group's units out.
    pub(super) keep: u64,
}

impl<'t> ExtentAllocator<'t> {
    /// `init` initializes the tables in place with one free run of `payload_units` units, a `capacity`-entry index over `nodes`, a ledger recording `metadata_units` metadata units and `payload_units` free units, and the full-extent charge `charge`.
    ///
    /// # Errors
    ///
    /// Checked in this order, each before any table is written:
    /// - `ZeroUnits` if `payload_units == 0`.
    /// - `ZeroCharge` if `charge == 0`.
    /// - `VolumeTooLarge` if `payload_units > LOCATOR_START_LIMIT`.
    /// - `SpaceLength` if `space.len()` differs from [`space_words`]`(payload_units)`.
    /// - `IndexCapacity` if `capacity` is zero or its [`index_nodes`] reach `2^32 - 1`.
    /// - `IndexLength` if `nodes.len()` differs from [`index_nodes`]`(capacity)`.
    pub fn init(
        payload_units: u64,
        metadata_units: u64,
        capacity: usize,
        charge: u64,
        root: &'t mut ExtentRoot,
        space: &'t mut [u64],
        nodes: &'t mut [RunNode],
    ) -> Result<Self, ExtentConfigError> {
        let mut allocator = Self::blank(
            (payload_units, metadata_units, capacity, charge),
            root,
            space,
            nodes,
        )?;
        let mut counts = [0; TREES];
        counts[tree_of(run_key(0, payload_units))] = 1;
        let placeable = empty_placeable(payload_units, 0, charge, 1);
        allocator.fill(std::iter::once((0, payload_units)), &counts, placeable);
        Ok(allocator)
    }

    /// `blank` checks the tables as [`init`](Self::init) documents, then writes the state both constructors start from: every unit taken and every summary zero, the root's geometry and charge, a placeable count of zero, an empty `capacity`-entry index, and a ledger whose payload is all free.
    fn blank(
        (payload_units, metadata_units, capacity, charge): (u64, u64, usize, u64),
        root: &'t mut ExtentRoot,
        space: &'t mut [u64],
        nodes: &'t mut [RunNode],
    ) -> Result<Self, ExtentConfigError> {
        if payload_units == 0 {
            return Err(ExtentConfigError::ZeroUnits);
        }
        if charge == 0 {
            return Err(ExtentConfigError::ZeroCharge);
        }
        if payload_units > LOCATOR_START_LIMIT {
            return Err(ExtentConfigError::VolumeTooLarge { payload_units });
        }
        let (base, levels) = space_base(payload_units);
        let needed = base[levels] as usize;
        if space.len() != needed {
            return Err(ExtentConfigError::SpaceLength {
                len: space.len(),
                needed,
            });
        }
        let needed = index_nodes(capacity);
        if capacity == 0 || needed >= NONE as usize {
            return Err(ExtentConfigError::IndexCapacity { capacity });
        }
        if nodes.len() != needed {
            return Err(ExtentConfigError::IndexLength {
                len: nodes.len(),
                needed,
            });
        }
        space.fill(0);
        // Bounded by `LOCATOR_START_LIMIT` units of 4 KiB, 2^49 bytes.
        let payload_bytes = payload_units as usize * IO_UNIT;
        *root = ExtentRoot {
            ledger: RawPartition::new(metadata_units as usize * IO_UNIT, payload_bytes),
            payload_units,
            base,
            levels: levels as u32,
            parts: 1,
            index: IndexHeads::default(),
            drops: 0,
            edge: edge_chunk(payload_units),
            charge,
            placeable: 0,
            late: [0; LATE_SIZES + 1],
            short: [0; SHORT_RUNS],
            holds: [ExtentLocator::from_bits(0); HOLD_LIMIT],
            hold_count: 0,
            places: 0,
            held_units: 0,
            cursor: 0,
            group: Group::default(),
        };
        let mut allocator = Self::attach(root, space, nodes);
        allocator.index_init(capacity);
        Ok(allocator)
    }

    /// `fill` starts from a bitmap whose every unit is taken, and marks free each run of `runs`, the nonempty maximal free runs in address order. The summaries take each run whole, and the index takes its segments between the parts' first units; `counts` and `placeable` count those segments.
    /// `fill` builds the chunk summaries and places the index keys in one pass, then builds the upper summaries and links the index trees; `counts` gives each index tree's run count.
    /// Each caller passes in `placeable` the sum of [`plan::placeable`] over `runs` at the root's charge, and `fill` stores it as the root's placeable count; debug builds check the sum against the runs.
    fn fill(
        &mut self,
        runs: impl Iterator<Item = (u64, u64)>,
        counts: &[u64; TREES],
        placeable: u64,
    ) {
        let (mut filling, mut open, mut sum) = (self.fill_plan(counts), None, 0);
        for (start, len) in runs {
            self.summarize_run(&mut open, start, len);
            for (at, end) in self.segments(start, start + len) {
                self.fill_run(&mut filling, at, end - at);
                if let Some(units) = self.short(end - at) {
                    *units += end - at;
                }
                if cfg!(debug_assertions) {
                    sum += plan::placeable(end - at, self.root.charge);
                }
            }
        }
        debug_assert_eq!(placeable, sum, "the caller's sum matches the runs");
        self.root.placeable = placeable;
        self.summarize_end(open);
        self.fill_end(&filling);
        self.debug_check_placeable();
        self.work = 0;
    }

    /// `restored_runs` initializes the tables with every unit of `held` held, every other unit free and the full-extent charge `charge`: `held` lists half-open unit ranges in ascending, pairwise-disjoint order inside the payload that hold `units_held` units and `payload_held` payload bytes. One checked reserve and one publish move the held units out of the free term, their payload bytes into resident and the rest into waste; the capped index holds the largest free runs of the complement, as offering each run in address order leaves it.
    ///
    /// The warm bootstrap passes the maximal runs of the held bitmap its restored entries marked; every later reservation searches the bitmap `restored_runs` filled.
    /// The payload has `parts` parts, a count that [`part_count`](parts::part_count) gives it, and each free run of the complement enters the index and the placeable count as its segments between the parts' first units.
    ///
    /// # Panics
    ///
    /// For a `parts` other than [`part_count`](parts::part_count) of the payload for that count.
    ///
    /// # Errors
    ///
    /// `VolumeTooLarge` for a payload past `LOCATOR_START_LIMIT` units; `Held` at its start for a range that is empty, out
    /// of order, overlaps the one before it or ends past the payload, and `Held` at `payload_units` when the ranges hold
    /// other than `units_held` units or `payload_held` exceeds their bytes; [`init`](Self::init)'s refusals; each before
    /// any table is written.
    pub(crate) fn restored_runs(
        (payload_units, metadata_units, capacity, charge): (u64, u64, usize, u64),
        parts: u64,
        (root, space, nodes): (&'t mut ExtentRoot, &'t mut [u64], &'t mut [RunNode]),
        held: impl Iterator<Item = (u64, u64)> + Clone,
        (units_held, payload_held): (usize, usize),
    ) -> Result<Self, ExtentConfigError> {
        if payload_units > LOCATOR_START_LIMIT {
            return Err(ExtentConfigError::VolumeTooLarge { payload_units });
        }
        assert!(
            parts::part_count(payload_units, parts) == parts,
            "a payload of {payload_units} units takes no {parts} parts"
        );
        // Tree 0 holds the free runs of at least `TREES` units and tree `t` the runs of exactly `t` units for `0 < t < TREES`. The pass that checks the held ranges also counts the free run before each and the one after the last, and sums `plan::placeable(len, c)` for tree 0's runs; `counts[t] * plan::placeable(t, c)` then joins the sum for each exact-length tree. The pass precedes the charge check in `blank`, so `c = charge.max(1)` keeps the divisor positive; `fill` receives the sum only after that check passes, when `c == charge`.
        let (mut counts, mut placeable, c) = ([0; TREES], 0, charge.max(1));
        let mut count = |start: u64, len: u64| {
            let run = (start, start + len);
            for (at, end) in parts::segments(payload_units, metadata_units, parts, run) {
                let len = end - at;
                counts[tree_of(run_key(at, len))] += 1;
                if len >= TREES as u64 {
                    placeable += plan::placeable(len, c);
                }
            }
        };
        let (mut free, mut summed) = (0, 0u64);
        for (start, end) in held.clone() {
            if start < free || end <= start || end > payload_units {
                return Err(ExtentConfigError::Held { start });
            }
            count(free, start - free);
            (free, summed) = (end, summed + (end - start));
        }
        count(free, payload_units - free);
        if summed != units_held as u64 {
            return Err(ExtentConfigError::Held {
                start: payload_units,
            });
        }
        // `units_held` now equals the runs' units, which lie inside a payload of at most `LOCATOR_START_LIMIT` units,
        // so their bytes fit `usize`.
        let bytes = units_held * IO_UNIT;
        if payload_held > bytes {
            return Err(ExtentConfigError::Held {
                start: payload_units,
            });
        }
        let runs = held
            .chain([(payload_units, payload_units)])
            .scan(0, |free, (start, end)| {
                let run = (*free, start - *free);
                *free = end;
                Some(run)
            })
            .filter(|&(_, len)| len > 0);
        for (len, runs) in (0..).zip(&counts).skip(1) {
            placeable += runs * plan::placeable(len, c);
        }
        let shape = (payload_units, metadata_units, capacity, charge);
        let mut allocator = Self::blank(shape, root, space, nodes)?;
        let ledger = (allocator.root.ledger).reserve(bytes, payload_held);
        let Ok(ledger) = ledger.and_then(|ledger| ledger.publish(payload_held)) else {
            unreachable!(
                "held units={units_held} payload={payload_held} must fit the free term; ledger={:?}",
                allocator.root.ledger
            )
        };
        allocator.root.ledger = ledger;
        allocator.root.parts = parts as u32;
        allocator.fill(runs, &counts, placeable);
        Ok(allocator)
    }

    /// `restore_runs` runs [`restored_runs`](Self::restored_runs) over tables a prior [`init`](Self::init) sized, keeping their payload units, metadata units, index capacity and charge, each read before the blank state overwrites the root; it returns true when the runs and totals are valid and the root's charge is positive.
    /// Restored tables of an address-ordered volume stay address-ordered, with the cursor [`place_in_order`](Self::place_in_order) sets.
    /// Restored tables of a volume of several parts keep the part count, and the restored free runs enter the index as their segments between the parts' first units.
    pub(crate) fn restore_runs(
        (root, space, nodes): (&'t mut ExtentRoot, &'t mut [u64], &'t mut [RunNode]),
        held: impl Iterator<Item = (u64, u64)> + Clone,
        totals: (usize, usize),
    ) -> bool {
        let shape = Self::shape_of(root);
        let (places, parts) = (root.places(), u64::from(root.parts));
        let groups = root.group.groups();
        match Self::restored_runs(shape, parts, (root, space, nodes), held, totals) {
            Ok(mut allocator) => {
                if places != 0 {
                    allocator.place_in_order(places);
                }
                if groups {
                    allocator.place_in_groups();
                }
                true
            }
            Err(_) => false,
        }
    }

    /// `place_in_groups` has a best-fit volume of one part place its records of one extent of at most [`GROUP_RUN`](parts::GROUP_RUN) units in groups, as a volume of several parts places its one-unit records: a record takes the units behind the grouped record before it while the group holds as many more, they are free and the unit below them is taken, [`GROUP_UNITS`](parts::GROUP_UNITS) units a group, and otherwise opens a group at the low end of the best fit of [`group_run`](Self::group_run) units or of its own, whichever are more. Records claimed in a row then lie side by side, so a volume that joins adjoining writes sends them in one command where the best fit of each record's units sends each to a hole of its own. A group opens in no run that holds the caller's kept run ([`keep_run`](Self::keep_run)) and would hold fewer units with the group out: such a record takes the best fit of its units, as on a volume without groups. The tables' init calls it on a fresh allocator, and a restore keeps it. The root holds the choice in a bit of its group word, so no table grows.
    ///
    /// # Panics
    ///
    /// On an address-ordered volume or one of several parts, before any change.
    pub(crate) fn place_in_groups(&mut self) {
        assert!(
            self.root.places == 0 && self.root.parts == 1,
            "a best-fit volume of one part takes its groups"
        );
        self.root.group = Group::one_part();
    }

    /// `place_in_order` enables address-ordered placement. The cursor starts at the lowest start address among the longest free runs, or at unit 0 when every unit is taken. Reservations select the lowest fitting run at or after the cursor, wrapping to the lowest fitting run in the volume if needed.
    pub(crate) fn place_in_order(&mut self, places: u64) {
        assert_eq!(places, 1, "the allocator keeps one cursor");
        assert_eq!(self.root.parts, 1, "address order places in one part");
        self.root.places = places as u32;
        self.root.cursor = match self.longest_free_run() {
            0 => 0,
            longest => self.first_fit(longest).unwrap_or(0),
        };
        self.work = 0;
    }

    /// `place_in_parts` sets the part count of a best-fit volume of one part to `count`, the payload's own count for a configured maximum, and cuts each indexed free run at the parts' first units, where [`part_begin`](parts::part_begin) puts them. The tables' init calls it on a fresh allocator, and a restore keeps the count. The bitmap and the summaries keep a free run across an edge whole; the index is offered the run's segment on each side, and `root.placeable` counts whole charges on each side.
    ///
    /// # Panics
    ///
    /// On an address-ordered volume or one of several parts, and for a `count` that [`part_count`](parts::part_count) of the payload does not return for `count`, which holds for 1 and, on a payload whose eighth holds three periods, for 8. Both checks precede any change.
    pub(crate) fn place_in_parts(&mut self, count: u64) {
        assert!(
            self.root.places == 0 && self.root.parts == 1,
            "a best-fit volume of one part takes its parts once"
        );
        assert!(
            parts::part_count(self.root.payload_units, count) == count,
            "a payload of {} units takes no {count} parts",
            self.root.payload_units
        );
        self.root.parts = count as u32;
        for part in 1..count {
            let (below, edge) = (self.part_begin(part - 1), self.part_begin(part));
            let before = self.free_before(edge).min(edge - below);
            let after = self.free_after(edge);
            if before == 0 || after == 0 {
                continue;
            }
            let (low, high) = (edge - before, edge + after);
            self.unindex(low, high - low);
            self.offer(low, before);
            self.offer(edge, after);
            self.run_out(high - low);
            self.run_in(before);
            self.run_in(after);
        }
        self.work = 0;
    }

    /// The device unit of the payload's first unit: the metadata prefix precedes the payload.
    #[inline(always)]
    fn offset_units(&self) -> u64 {
        (self.root.ledger.metadata / IO_UNIT) as u64
    }

    pub(super) fn part_begin(&self, part: u64) -> u64 {
        let (units, count) = (self.root.payload_units, u64::from(self.root.parts));
        parts::part_begin(units, self.offset_units(), count, part)
    }

    /// The number of the part that holds a unit, as a function that reads the volume's geometry once.
    #[inline(always)]
    pub(super) fn part_of_unit(&self) -> impl Fn(u64) -> usize + use<> {
        let (units, count) = (self.root.payload_units, u64::from(self.root.parts));
        parts::part_index(units, self.offset_units(), count)
    }

    #[inline(always)]
    pub(super) fn half_of_unit(&self) -> impl Fn(u64) -> usize + use<> {
        let offset = self.offset_units();
        move |unit| parts::half(offset, unit)
    }

    #[inline(always)]
    pub(super) fn part_range(&self) -> impl Fn(u64) -> (u64, u64) + use<> {
        let (units, count) = (self.root.payload_units, u64::from(self.root.parts));
        parts::part_range(units, self.offset_units(), count)
    }

    /// On a multipart volume, a record with a filling slot contributes one to each of two counts: the count for the part containing `unit` and the count for `unit`'s half of the device-address period. Each count saturates at 255. The allocator uses these counts to rank runs for a new record.
    pub(crate) fn record_out(&mut self, unit: u64) {
        self.count_out(unit, u8::saturating_add);
    }

    /// Counts one record fewer out in the part that holds `unit`, down to zero: the record's slot left the filling state.
    pub(crate) fn record_in(&mut self, unit: u64) {
        self.count_out(unit, u8::saturating_sub);
    }

    fn count_out(&mut self, unit: u64, step: fn(u8, u8) -> u8) {
        // One byte of the root's word for each part.
        const _: () = assert!(parts::PARTS as usize == size_of::<u64>());
        if self.root.parts == 1 {
            return;
        }
        let mut out = self.root.cursor.to_le_bytes();
        let part = self.part_of_unit()(unit);
        out[part] = step(out[part], 1);
        self.root.cursor = u64::from_le_bytes(out);
        let half = &mut self.root.index.halves[self.half_of_unit()(unit)];
        *half = step(*half, 1);
    }

    /// Each part's count of records out, part 0 first; zeros on a volume of one part.
    #[cfg(test)]
    pub(crate) fn records_out(&self) -> [u8; parts::PARTS as usize] {
        match self.root.parts {
            1 => [0; parts::PARTS as usize],
            _ => self.root.cursor.to_le_bytes(),
        }
    }

    /// The half-open unit range of the part that holds `unit`.
    #[inline(always)]
    pub(crate) fn part_of(&self, unit: u64) -> (u64, u64) {
        let (units, count) = (self.root.payload_units, u64::from(self.root.parts));
        parts::part_around(units, self.offset_units(), count, unit)
    }

    /// [`parts::segments`] of the units `low..high` on this volume's parts.
    #[inline(always)]
    fn segments(&self, low: u64, high: u64) -> impl Iterator<Item = (u64, u64)> + use<> {
        let (units, count) = (self.root.payload_units, u64::from(self.root.parts));
        parts::segments(units, self.offset_units(), count, (low, high))
    }

    /// The part edges cut the free units `low..high` into segments; the result sums [`plan::placeable`] over them.
    fn placeable_in(&self, low: u64, high: u64) -> u64 {
        let c = self.root.charge;
        (self.segments(low, high))
            .map(|(at, end)| plan::placeable(end - at, c))
            .sum()
    }

    /// The payload units, metadata units, index capacity and charge a prior [`init`](Self::init) set on `root`.
    fn shape_of(root: &ExtentRoot) -> (u64, u64, usize, u64) {
        let metadata_units = (root.ledger.metadata / IO_UNIT) as u64;
        (
            root.payload_units,
            metadata_units,
            root.index.capacity as usize,
            root.charge,
        )
    }

    /// A view over tables a prior [`init`](Self::init) initialized, as that call or a later one left them.
    ///
    /// The caller passes only tables `init` accepted for the same volume, so every invariant holds on the view because it held when the last view ended.
    /// Device writes and reads rely on the bitmap invariant: held extents are pairwise disjoint, so each slot's locator names units no other slot holds.
    pub(crate) fn attach(
        root: &'t mut ExtentRoot,
        space: &'t mut [u64],
        nodes: &'t mut [RunNode],
    ) -> Self {
        Self {
            root,
            space,
            nodes,
            work: 0,
            path: [Step::default(); MAX_HEIGHT],
            by_count: false,
            grouped: false,
            keep: 0,
        }
    }

    /// Sets the units of the run this view's caller keeps free for its largest record. See [`place_in_groups`](Self::place_in_groups).
    pub(crate) fn keep_run(&mut self, units: u64) {
        self.keep = units;
    }

    /// [`bound`] for an extent of `units` units on this volume and index.
    pub(super) fn bound_for(&self, units: u64) -> usize {
        bound(
            self.root.payload_units,
            self.root.index.capacity as usize,
            units,
        )
    }

    /// Reserves `units` units, with `payload` of them counted as payload bytes and the rest as waste, by the module's fit rule.
    ///
    /// The call preflights `limit`, refuses `NoFit` when its search's visits exceed it, and debits its visits capped at `limit`.
    /// The storage passes [`work_bound`] for this extent, which covers the search and every update after it, so a placed reservation debits every visit it counted.
    ///
    /// # Errors
    ///
    /// Checked in this order; every refusal leaves the tables and the ledger unchanged:
    /// - `Length` if `units == 0`, `units >= LOCATOR_LEN_LIMIT` or `payload > units * IO_UNIT`, before the preflight.
    /// - `BudgetExhausted` if `budget` holds fewer than `limit` steps; the budget is unchanged.
    /// - `NoFit` if no free run holds `units` units, which the root summary shows in one read, or the search passed `limit`.
    /// - `Ledger` if the ledger refuses the reservation.
    pub fn reserve(
        &mut self,
        units: u32,
        payload: usize,
        limit: usize,
        budget: &mut WorkBudget,
    ) -> Result<ExtentLocator, ExtentRefusal> {
        self.reserve_run(units, 1, payload, None, limit, budget)
            .map(|run| run.first)
    }

    /// Reserves up to `count` adjoining extents of `units` units each, with `payload` bytes of each counted as payload, from the start of the run the fit rule selects for one extent; extent `i` starts `i * units` units after the first.
    /// An indexed fit takes as many of the `count` extents as its run holds; a first-fit fallback takes one.
    /// A `tail` of `(units, payload)` adds one extent right after them when the call takes all `count`, the selected run is the run the index's fit rule gives the tail alone ahead of the take, and the run's remainder holds the tail; on several parts a record's tail therefore stays in the part of its extents.
    /// The caller passes a `limit` that covers the search, the tail's index lookup and the updates for the whole span requested.
    /// [`reserve`](Self::reserve) inlines this call with `count` fixed at one.
    ///
    /// # Errors
    ///
    /// As for [`reserve`](Self::reserve), with `NoFit` judged for one extent of `units` units and `Ledger` for the whole span placed, and with `Length` also when `count == 0`, when `count * units` plus the tail's units reaches `LOCATOR_LEN_LIMIT`, or for a tail of no units or with a payload past its units.
    #[inline(always)]
    pub fn reserve_run(
        &mut self,
        units: u32,
        count: u32,
        payload: usize,
        tail: Option<(u32, usize)>,
        limit: usize,
        budget: &mut WorkBudget,
    ) -> Result<Run, ExtentRefusal> {
        let extent = units as usize * IO_UNIT;
        let (tail_units, tail_payload) = tail.unwrap_or((0, 0));
        let span = u64::from(units) * u64::from(count) + u64::from(tail_units);
        if units == 0
            || count == 0
            || span >= u64::from(LOCATOR_LEN_LIMIT)
            || payload > extent
            || tail.is_some_and(|_| tail_units == 0)
            || tail_payload > tail_units as usize * IO_UNIT
        {
            return Err(ExtentRefusal::Length { units, payload });
        }
        budget.preflight(limit)?;
        self.work = 0;
        let reserved = self.place(units, count, payload, tail, limit);
        budget
            .debit_n(WorkKind::Visit, plan::charged(self.work, limit))
            .expect("the preflight covered the work limit");
        reserved
    }

    /// [`reserve_run`](Self::reserve_run) after its checks and preflight, counting its visits in `work`.
    #[inline(always)]
    fn place(
        &mut self,
        units: u32,
        count: u32,
        payload: usize,
        tail: Option<(u32, usize)>,
        limit: usize,
    ) -> Result<Run, ExtentRefusal> {
        let n = u64::from(units);
        // A run chosen by the records out can cost more visits than the leaf's first choice, so the choice stands only
        // where the limit funds every run of the leaf.
        let asked = n * u64::from(count) + tail.map_or(0, |(m, _)| u64::from(m));
        self.by_count = self.root.parts > 1 && limit >= self.bound_for(asked);
        // On a volume of one part that places in groups, a record of one extent of at most a group's opening run
        // joins a group. Its take costs the visits of a taken run's removal and its remainder's offer, as a group's
        // take on a volume of several parts does, so it stands under the same funding.
        let small = count == 1 && tail.is_none() && n <= parts::GROUP_RUN as u64;
        self.grouped = (asked == 1 && self.by_count)
            || (small && self.root.group.groups() && limit >= self.bound_for(asked));
        // The tail's fit, read before the search because a long fit's
        // descent records the path the removal reads.
        let tail_key = tail
            .and_then(|(m, _)| self.index_fit(u64::from(m)))
            .map(|found| found.key);
        let fit = self.search(n);
        let fit = match fit {
            Some(fit) if plan::within(self.work, limit) => fit,
            _ => return Err(ExtentRefusal::NoFit { units }),
        };
        self.prefetch(match fit {
            Fit::Indexed { start, .. }
            | Fit::Fallback { start, .. }
            | Fit::Ordered { start, .. }
            | Fit::Grouped { start, .. } => start,
        });
        let taken = match fit {
            // The minimum precedes the narrowing: a run can hold `2^32` or more extents of `n` units.
            Fit::Indexed { len, .. } if count > 1 => (len / n).min(u64::from(count)) as u32,
            _ => 1,
        };
        let full = n * u64::from(taken);
        let tail = match (&fit, tail) {
            (Fit::Indexed { found, len, .. }, Some((m, bytes)))
                if taken == count && tail_key == Some(found.key) && *len - full >= u64::from(m) =>
            {
                Some((m, bytes))
            }
            _ => None,
        };
        let (tail_units, tail_payload) = tail.unwrap_or((0, 0));
        let span = full + u64::from(tail_units);
        let ledger = self.root.ledger.reserve(
            span as usize * IO_UNIT,
            payload * taken as usize + tail_payload,
        )?;
        let start = match fit {
            Fit::Indexed {
                found,
                start,
                len,
                low,
                top,
            } => {
                self.index_remove(found);
                self.mark(start, span, false);
                self.update(
                    start,
                    start + span,
                    Change::Split {
                        low,
                        start,
                        end: start + span,
                        high: top,
                    },
                );
                let (rest, rest_len) = plan::remainder(start, span, start + len);
                if rest_len > 0 {
                    self.index_insert(rest, rest_len);
                }
                self.run_out(len);
                self.run_in(rest_len);
                start
            }
            Fit::Fallback {
                start,
                high,
                low,
                top,
            } => self.take_low(start, n, high, (low, top)),
            Fit::Ordered { start, high } => {
                self.unindex(start, high - start);
                self.root.cursor = start + n;
                self.take_low(start, n, high, (start, high))
            }
            Fit::Grouped { start, high, top } => {
                self.unindex(start, high - start);
                self.take_low(start, n, high, (start, top))
            }
        };
        self.root.ledger = ledger;
        if self.root.parts > 1 {
            let next = (self.part_of_unit()(start) as u32 + 1) % self.root.parts;
            self.root.index.next = next as u16;
        }
        if self.grouped {
            self.root.group = match fit {
                Fit::Grouped { .. } => self.root.group.taken(n),
                _ => self.root.group.open(start, n, self.part_of(start).1),
            };
        }
        self.count_late(n);
        self.debug_check_placeable();
        debug_assert!(
            self.work <= limit
                && self.work <= self.bound_for(span) + self.bound_for(u64::from(tail_units))
        );
        // Inside both limits: the start lies in a volume of at most 2^37 units, and lengths of 2^24 or more were refused above.
        Ok(Run {
            first: ExtentLocator::from_bits(pack(start, units)),
            taken,
            tail: tail.map(|(m, _)| ExtentLocator::from_bits(pack(start + full, m))),
        })
    }

    /// `reserve_unit_below` reserves one unit whose start lies below `bound`, or returns `NoFit`.
    pub(crate) fn reserve_unit_below(
        &mut self,
        bound: u64,
        limit: usize,
        budget: &mut WorkBudget,
    ) -> Result<ExtentLocator, ExtentRefusal> {
        if bound >= self.root.payload_units {
            return self.reserve(1, 0, limit, budget);
        }
        budget.preflight(limit)?;
        self.work = 0;
        let placed = self.place_below(bound);
        budget
            .debit_n(WorkKind::Visit, plan::charged(self.work, limit))
            .expect("the preflight covered the work limit");
        placed
    }

    fn place_below(&mut self, bound: u64) -> Result<ExtentLocator, ExtentRefusal> {
        let below = |start: &u64| *start < bound;
        let ahead = match self.root.places {
            0 => None,
            _ => self.fit_from(self.root.cursor, 1).filter(below),
        };
        let lowest = match (ahead, self.longest_run()) {
            (Some(start), _) => Some(start),
            (None, 0) => None,
            (None, _) => self.first_fit(1).filter(below),
        };
        let start = lowest.ok_or(ExtentRefusal::NoFit { units: 1 })?;
        let ledger = self.root.ledger.reserve(IO_UNIT, 0)?;
        let top = start + self.free_after(start);
        let high = top.min(self.part_of(start).1);
        self.unindex(start, high - start);
        if ahead.is_some() {
            self.root.cursor = start + 1;
        }
        self.take_low(start, 1, high, (start, top));
        self.root.ledger = ledger;
        self.debug_check_placeable();
        Ok(ExtentLocator::from_bits(pack(start, 1)))
    }

    /// The placement of `n` units, leaving the tables unchanged: the smallest indexed key at least `(n, 0)`, else first fit, which then finds the maximal run around its start.
    /// A grouped reservation of a volume of one part takes its group's next units, or asks the index for the run a group opens in ([`place_in_groups`](Self::place_in_groups)).
    /// An index miss with a root that shows a fitting run means every fitting run was dropped, so the first fit lies in an unindexed run.
    /// An address-ordered volume places by [`next_fit`](Self::next_fit), and a volume of several parts by [`part_fit`](Self::part_fit).
    #[inline(always)]
    fn search(&mut self, n: u64) -> Option<Fit> {
        if self.longest_run() < n {
            return None;
        }
        if self.root.places != 0 {
            return self.next_fit(n);
        }
        if self.root.parts > 1 {
            return self.part_fit(n);
        }
        if self.grouped
            && let Some(fit) = self.group_fit(n)
        {
            return Some(fit);
        }
        // A record that opens a group asks for the run a group opens in, which holds `n` units. Where that run is
        // the caller's kept run, the record takes its best fit and opens no group.
        let opened = if self.grouped {
            self.opening_run(n)
        } else {
            None
        };
        self.grouped = opened.is_some();
        let asked = opened.unwrap_or(n);
        if let Some(found) = self.index_best_fit(asked) {
            let (start, mut len) = key_run(found.key);
            if len == SATURATED {
                len = self.free_after(start);
            }
            return Some(Fit::Indexed {
                found,
                start,
                len,
                low: start,
                top: start + len,
            });
        }
        let start = self.first_fit(n)?;
        debug_assert!(
            start == 0 || self.space[((start - 1) / 64) as usize] >> ((start - 1) % 64) & 1 == 0,
            "the lowest fit starts a maximal free run"
        );
        let high = start + self.free_after(start);
        Some(Fit::Fallback {
            start,
            high,
            low: start,
            top: high,
        })
    }

    /// The indexed fit of a multipart volume is [`index_part_fit`](Self::index_part_fit)'s run when it holds `n` units. The run's units end at its part's edges, and the bitmap's free run around it passes an edge where the unit across it is free.
    /// When the index yields no fit and `root.drops > 0`, `part_fit` reads the bitmap's runs of at least `n` units in address order and returns the lowest part-local segment that holds `n` units. A run whose segments are all shorter lies across a part's edge, so at most one run an edge is passed over. The search ends with `None` behind the last such run, and where its visits pass the share of the reservation's bound that [`bounds`] leaves the searches.
    #[inline(never)]
    fn part_fit(&mut self, n: u64) -> Option<Fit> {
        if self.grouped
            && let Some(fit) = self.group_fit(n)
        {
            return Some(fit);
        }
        // The lookup returns a run that holds `n` units; a key of `SATURATED` units names a run of at least that many, which holds every extent.
        let asked = if self.grouped { self.group_run() } else { n };
        if let Some(found) = self.index_part_fit(asked) {
            let (start, keyed) = key_run(found.key);
            let (part_low, part_high) = self.part_of(start);
            let (len, top) = if keyed == SATURATED {
                let top = start + self.free_after(start);
                (top.min(part_high) - start, top)
            } else if start + keyed == part_high {
                (keyed, part_high + self.free_after(part_high))
            } else {
                (keyed, start + keyed)
            };
            let before = if start == part_low {
                self.free_before(start)
            } else {
                0
            };
            return Some(Fit::Indexed {
                found,
                start,
                len,
                low: start - before,
                top,
            });
        }
        if self.root.drops == 0 {
            return None;
        }
        let (payload, capacity) = (self.root.payload_units, self.root.index.capacity);
        let allowed = bounds(payload, capacity as usize, n).1;
        let mut low = self.first_fit(n)?;
        while self.work <= allowed {
            let top = low + self.free_after(low);
            let fit = (self.segments(low, top)).find(|(start, high)| high - start >= n);
            if let Some((start, high)) = fit {
                return (self.work <= allowed).then_some(Fit::Fallback {
                    start,
                    high,
                    low,
                    top,
                });
            }
            low = self.fit_from(top, n)?;
        }
        None
    }

    /// `group_fit` returns `None` when the group holds fewer than `n` units more, the free run at its next unit holds fewer than `n` units inside its part or the unit below that one is free.
    fn group_fit(&mut self, n: u64) -> Option<Fit> {
        let start = self.root.group.next(n)?;
        if !self.taken(start - 1, 1) {
            return None;
        }
        let top = start + self.free_after(start);
        let high = top.min(self.part_of(start).1);
        (high - start >= n).then_some(Fit::Grouped { start, high, top })
    }

    #[inline(always)]
    fn index_fit(&mut self, n: u64) -> Option<Found> {
        if self.root.parts > 1 {
            self.index_part_fit(n)
        } else {
            self.index_best_fit(n)
        }
    }

    /// The caller requires a root summary with `longest_run() >= n`. On an address-ordered volume, `next_fit` leaves the tables unchanged and selects the lowest fitting run at or after `cursor`, wrapping to the lowest fitting run in the volume if needed.
    /// For a nonzero address-order `cursor`, unit `cursor - 1` is taken, so even a fit at `cursor` starts a maximal free run.
    #[inline(never)]
    fn next_fit(&mut self, n: u64) -> Option<Fit> {
        let start = match self.fit_from(self.root.cursor, n) {
            Some(start) => start,
            None => self.first_fit(n)?,
        };
        assert!(
            start == 0 || self.space[((start - 1) / 64) as usize] >> ((start - 1) % 64) & 1 == 0,
            "an address-order fit of {n} units at unit {start} from cursor {} starts inside a free run",
            self.root.cursor
        );
        let last = start + n - 1;
        let high = last + self.free_after(last);
        Some(Fit::Ordered { start, high })
    }

    /// The caller supplies the unindexed maximal free run `start..high` within one part and the enclosing maximal bitmap run `low..top`. `take_low` allocates the run's lowest `n` units and offers the remainder to the index.
    #[inline(always)]
    fn take_low(&mut self, start: u64, n: u64, high: u64, (low, top): (u64, u64)) -> u64 {
        self.mark(start, n, false);
        self.update(
            start,
            start + n,
            Change::Split {
                low,
                start,
                end: start + n,
                high: top,
            },
        );
        let (rest, rest_len) = plan::remainder(start, n, high);
        self.offer(rest, rest_len);
        self.run_out(high - start);
        self.run_in(rest_len);
        start
    }

    #[inline(always)]
    fn short(&mut self, len: u64) -> Option<&mut u64> {
        self.root.short.get_mut((len as usize).wrapping_sub(1))
    }

    /// Adds a maximal free run of `len` units of a part to the placeable count and the census. A `len` of zero adds nothing.
    #[inline(always)]
    fn run_in(&mut self, len: u64) {
        self.root.placeable += plan::placeable(len, self.root.charge);
        if let Some(units) = self.short(len) {
            *units += len;
        }
    }

    /// Removes a maximal free run of `len` units of a part from the placeable count and the census. A `len` of zero removes nothing.
    #[inline(always)]
    fn run_out(&mut self, len: u64) {
        self.root.placeable -= plan::placeable(len, self.root.charge);
        if let Some(units) = self.short(len) {
            *units -= len;
        }
    }

    /// `late[0]` counts every call. `count_late` caps `n` at `SHORT_RUNS + 1` and keeps up to `LATE_SIZES` distinct sizes in ascending order. A matching size increments its count. When the table is full, a new size below the largest displaces the largest. When `late[0]` reaches [`LATE`], `halve_late` halves the total and each per-size count, rounds down, and removes zero-count entries.
    #[inline(always)]
    fn count_late(&mut self, n: u64) {
        self.root.late[0] += 1;
        if self.root.late[0] == LATE {
            self.halve_late();
        }
        let late = &mut self.root.late;
        let size = n.min(SHORT_RUNS as u64 + 1) as u16;
        let mut at = 1;
        while at <= LATE_SIZES && late[at] != 0 && late[at] >> LATE_COUNT_BITS < size {
            at += 1;
        }
        if at <= LATE_SIZES {
            if late[at] >> LATE_COUNT_BITS != size {
                late.copy_within(at..LATE_SIZES, at + 1);
                late[at] = size << LATE_COUNT_BITS;
            }
            late[at] += 1;
        }
    }

    #[cold]
    #[inline(never)]
    fn halve_late(&mut self) {
        let late = &mut self.root.late;
        let counts = (1 << LATE_COUNT_BITS) - 1;
        let mut kept = 1;
        for at in 1..=LATE_SIZES {
            let halved = (late[at] & counts) / 2;
            if halved != 0 {
                late[kept] = late[at] & !counts | halved;
                kept += 1;
            }
        }
        late[kept..].fill(0);
        late[0] /= 2;
    }

    /// Debug builds check that the placeable count is at most the ledger's whole free units after `fill` and after a reservation or return updates `root.ledger`.
    fn debug_check_placeable(&self) {
        debug_assert!(
            self.root.placeable <= (self.root.ledger.free / IO_UNIT) as u64,
            "placeable {} exceeds free units {} at charge {}",
            self.root.placeable,
            self.root.ledger.free / IO_UNIT,
            self.root.charge,
        );
    }

    /// Moves `payload` bytes of a reserved extent to resident, when its record is published.
    ///
    /// # Errors
    ///
    /// `LedgerOverflow` when fewer than `payload` bytes are reserved or `resident` would overflow; the ledger is unchanged.
    pub fn publish(&mut self, payload: usize) -> Result<(), LedgerOverflow> {
        self.root.ledger = self.root.ledger.publish(payload)?;
        Ok(())
    }

    /// Moves `payload` bytes of a resident extent to retired, when its record retires.
    ///
    /// # Errors
    ///
    /// `LedgerOverflow` when fewer than `payload` bytes are resident or `retired` would overflow; the ledger is unchanged.
    pub fn retire(&mut self, payload: usize) -> Result<(), LedgerOverflow> {
        self.root.ledger = self.root.ledger.retire(payload)?;
        Ok(())
    }

    /// Returns the extent `locator` names, whose `payload` bytes sit in `phase`, to the free set.
    ///
    /// The extent's bits join any free neighbours into one run; the neighbours' index entries leave the index and the joined run is offered to it.
    /// On a volume of several parts the summaries take that run, and the index and the placeable count take its units inside the extent's part. An extent that crosses a part's edge returns through [`join_across`](Self::join_across), which offers its segment in each part.
    /// The call counts its visits in `work`, at most [`work_bound`] for the extent, and debits nothing: the caller preflights that bound where it can refuse and debits the count, and a rollback returns uncharged.
    ///
    /// Validation rejects an empty or out-of-volume extent before reading the index, because [`index_position`](Self::index_position) requires an in-volume key.
    /// The index descent for the extent's own key runs before the held check, so its loads and the check's read of the extent's bitmap words are in flight together; an extent with a taken unit on each side hangs its entry at the position found while the index has a spare entry.
    ///
    /// The held check reads the extent's bits: it refuses an extent with a free unit, which catches a second return and a locator past any held extent's end.
    /// The check proves every unit is held and takes slot ownership from the locator, so a locator naming units another slot holds passes it; the slot record's locator is written under the gate by the claim, or by a restored install from a validated, pairwise-disjoint held set whose extents the allocator holds before any restored slot publishes, retires or returns (the warm hold rebuilds the allocator before its installs), and device reads and writes trust the same locator.
    ///
    /// # Errors
    ///
    /// Each refusal leaves the tables and the ledger unchanged:
    /// - `NotHeld` if the extent is empty, reaches past the volume, covers a free unit or shares a unit with a hold entry.
    /// - `Ledger` if the ledger's terms cannot cover `payload` bytes in `phase` and the extent's waste.
    pub fn release(
        &mut self,
        locator: ExtentLocator,
        phase: HeldPhase,
        payload: usize,
    ) -> Result<(), ExtentStateError> {
        let (start, len) = (locator.start_unit(), u64::from(locator.len_units()));
        let end = start + len;
        self.work = 0;
        self.prefetch(start);
        if len == 0 || end > self.root.payload_units || self.overlaps_hold(start, end) {
            return Err(ExtentStateError::NotHeld);
        }
        let own = self.index_position(run_key(start, len));
        if !self.taken(start, len) {
            return Err(ExtentStateError::NotHeld);
        }
        let ledger = self
            .root
            .ledger
            .release(phase, len as usize * IO_UNIT, payload)?;
        self.mark(start, len, true);
        let (low, high) = plan::joined(start, end, self.free_before(start), self.free_after(end));
        self.update(start, end, Change::Joined { low, high });
        if self.root.places != 0 && start < self.root.cursor && self.root.cursor <= end {
            self.root.cursor = low;
        }
        // The joined run inside the parts of the extent's first and last unit; an extent that ends at its part's end stays in that part.
        let (low, high, across) = if self.root.parts > 1 {
            let (part_low, part_high) = self.part_of(start);
            let last_high = match part_high < end {
                true => self.part_of(end - 1).1,
                false => part_high,
            };
            (low.max(part_low), high.min(last_high), part_high < end)
        } else {
            (low, high, false)
        };
        if across {
            self.join_across(start, end, (low, high));
        } else if low == start && high == end {
            self.offer_at(start, len, own);
            self.run_in(len);
        } else {
            self.unindex(low, start - low);
            self.unindex(end, high - end);
            self.offer(low, high - low);
            self.run_out(start - low);
            self.run_out(high - end);
            self.run_in(high - low);
        }
        self.root.ledger = ledger;
        self.debug_check_placeable();
        debug_assert!(self.work <= self.bound_for(len));
        Ok(())
    }

    /// `start..end` crosses a part boundary. `low..high` spans the surrounding bitmap free run clipped to the parts containing `start` and `end - 1`. Each part-local segment contributes to `placeable`. `join_across` offers the first longest segment to the index, then each other segment whose offer the return's work bound still covers by [`offer_cost`](Self::offer_cost), and counts one drop for a segment it leaves out.
    #[cold]
    #[inline(never)]
    fn join_across(&mut self, start: u64, end: u64, (low, high): (u64, u64)) {
        self.unindex(low, start - low);
        self.unindex(end, high - end);
        self.run_out(start - low);
        self.run_out(high - end);
        let mut longest = (low, 0);
        for (at, end) in self.segments(low, high) {
            self.run_in(end - at);
            if end - at > longest.1 {
                longest = (at, end - at);
            }
        }
        self.offer(longest.0, longest.1);
        let limit = self.bound_for(end - start);
        for (at, end) in self.segments(low, high) {
            if at == longest.0 {
                continue;
            }
            if self.work + self.offer_cost(at, end - at) <= limit {
                self.offer(at, end - at);
            } else {
                self.root.drops += 1;
            }
        }
    }

    /// On `Ok(true)`, the tables reserve the extent named by `locator` for their lifetime and charge its `payload`
    /// bytes in `phase` to waste.
    ///
    /// `hold` applies [`release`](Self::release)'s held check and preserves the free term, the bitmap, the index
    /// and the placeable count. It returns `Ok(false)` with every table unchanged when the hold set holds
    /// [`HOLD_LIMIT`] entries and the extent requires a new entry, when the extent would take the held units past [`hold_unit_limit`], or when the hold
    /// would leave fewer than `floor.free_units` free units or fewer than `floor.placeable_units` placeable units.
    /// `hold` returns `Ok(false)` before the held check reads the bitmap.
    ///
    /// # Errors
    ///
    /// `hold` uses the same error conditions as [`release`](Self::release). On `Err`, the tables and ledger retain
    /// their prior state.
    pub fn hold(
        &mut self,
        locator: ExtentLocator,
        phase: HeldPhase,
        payload: usize,
        floor: HoldFloor,
    ) -> Result<bool, ExtentStateError> {
        let (start, len) = (locator.start_unit(), u64::from(locator.len_units()));
        let end = start + len;
        self.work = 0;
        let units = self.root.held_units.saturating_add(len);
        let joined = self.adjoining_holds(start, end);
        if (self.root.hold_count as usize >= HOLD_LIMIT && joined == [None; 2])
            || units > hold_unit_limit(self.root.payload_units)
            || self.root.payload_units.saturating_sub(units) < floor.free_units
        {
            return Ok(false);
        }
        self.prefetch(start);
        if len == 0 || end > self.root.payload_units || self.overlaps_hold(start, end) {
            return Err(ExtentStateError::NotHeld);
        }
        if floor.placeable_units > 0 && self.placeable_around(start, len) < floor.placeable_units {
            return Ok(false);
        }
        if !self.taken(start, len) {
            return Err(ExtentStateError::NotHeld);
        }
        self.root.ledger = self.wasted(len, phase, payload)?;
        self.add_hold((start, end), joined);
        self.root.held_units += len;
        debug_assert_eq!(
            self.root.held_units,
            (self.holds().iter())
                .map(|held| u64::from(held.len_units()))
                .sum::<u64>()
        );
        debug_assert!(self.work <= self.bound_for(len));
        Ok(true)
    }

    /// `adjoining_holds` returns hold indices in boundary order: slot 0 for a hold ending at `start`, slot 1 for a hold starting at `end`. It selects holds in scan order while the combined length stays below `LOCATOR_LEN_LIMIT`.
    fn adjoining_holds(&self, start: u64, end: u64) -> [Option<usize>; 2] {
        let mut joined = [None; 2];
        let mut len = end - start;
        for (at, held) in self.holds().iter().enumerate() {
            let (low, units) = (held.start_unit(), u64::from(held.len_units()));
            let side = match (low + units == start, low == end) {
                (true, _) => 0,
                (_, true) => 1,
                _ => continue,
            };
            if len + units < u64::from(LOCATOR_LEN_LIMIT) {
                joined[side] = Some(at);
                len += units;
            }
        }
        joined
    }

    fn add_hold(&mut self, (start, end): (u64, u64), joined: [Option<usize>; 2]) {
        let bounds = |at: usize| {
            let held = self.root.holds[at];
            (
                held.start_unit(),
                held.start_unit() + u64::from(held.len_units()),
            )
        };
        let low = joined[0].map_or(start, |at| bounds(at).0);
        let high = joined[1].map_or(end, |at| bounds(at).1);
        let run = ExtentLocator::from_bits(pack(low, (high - low) as u32));
        let count = self.root.hold_count as usize;
        let (at, count) = match joined {
            [Some(at), Some(gone)] => {
                self.root.holds[gone] = self.root.holds[count - 1];
                (if at == count - 1 { gone } else { at }, count - 1)
            }
            [Some(at), None] | [None, Some(at)] => (at, count),
            [None, None] => (count, count + 1),
        };
        self.root.holds[at] = run;
        self.root.hold_count = count as u32;
    }

    pub(crate) fn keep(&mut self, locator: ExtentLocator, phase: HeldPhase, payload: usize) {
        if let Ok(ledger) = self.wasted(u64::from(locator.len_units()), phase, payload) {
            self.root.ledger = ledger;
        }
    }

    fn wasted(
        &self,
        len: u64,
        phase: HeldPhase,
        payload: usize,
    ) -> Result<RawPartition, LedgerOverflow> {
        let extent = len as usize * IO_UNIT;
        (self.root.ledger)
            .release(phase, extent, payload)
            .and_then(|ledger| ledger.reserve(extent, 0))
    }

    pub(crate) fn holds(&self) -> &[ExtentLocator] {
        &self.root.holds[..self.root.hold_count as usize]
    }

    fn overlaps_hold(&self, start: u64, end: u64) -> bool {
        (self.holds().iter()).any(|held| {
            held.start_unit() < end && start < held.start_unit() + u64::from(held.len_units())
        })
    }

    /// Held runs and the proposed `start..start + len` range divide the payload into gaps. Each placement must fit entirely within one gap.
    fn placeable_around(&self, start: u64, len: u64) -> u64 {
        let count = self.root.hold_count as usize;
        let mut runs = [(start, len); HOLD_LIMIT + 1];
        for (run, held) in runs.iter_mut().zip(self.holds()) {
            *run = (held.start_unit(), u64::from(held.len_units()));
        }
        let runs = &mut runs[..=count];
        runs.sort_unstable_by_key(|run| run.0);
        let (mut free, mut placeable) = (0, 0);
        for &(start, len) in runs.iter() {
            placeable += self.placeable_in(free, start);
            free = start + len;
        }
        placeable + self.placeable_in(free, self.root.payload_units)
    }

    #[cfg(test)]
    pub(crate) fn held_units(&self) -> u64 {
        self.root.held_units
    }

    pub fn ledger(&self) -> RawPartition {
        self.root.ledger
    }

    /// Visits the last reservation or return counted.
    pub fn visits(&self) -> usize {
        self.work
    }

    /// Runs the index has left out since initialization, by either cause the root's `drops` counts.
    pub fn drops(&self) -> u64 {
        self.root.drops
    }

    /// Free units in whole full extents: the sum over the maximal free runs of the parts of each run's largest multiple of the charge.
    pub fn placeable(&self) -> u64 {
        self.root.placeable
    }

    /// The root's census gives the total free units across all parts in maximal runs shorter than `min(below, 63)` units.
    pub fn short_units(&self, below: u64) -> u64 {
        let lengths = (below.saturating_sub(1) as usize).min(SHORT_RUNS);
        self.root.short[..lengths].iter().sum()
    }

    pub fn late_units(&self) -> u64 {
        let late = &self.root.late;
        if late[0] < LATE_LEAST {
            return 1;
        }
        let (mut had, mut size) = (0, 1);
        for &entry in late[1..].iter().take_while(|&&entry| entry != 0) {
            had += u32::from(entry & ((1 << LATE_COUNT_BITS) - 1));
            size = u64::from(entry >> LATE_COUNT_BITS);
            if 8 * had >= u32::from(late[0]) {
                return size;
            }
        }
        match late[LATE_SIZES] {
            0 => 1,
            _ => size,
        }
    }

    pub fn charge(&self) -> u64 {
        self.root.charge
    }
}

impl ExtentRoot {
    #[inline(always)]
    pub(crate) fn places(&self) -> u64 {
        u64::from(self.places)
    }

    /// The address-order cursor. The caller holds a volume whose `places` is nonzero; on a volume of several parts the word holds the parts' counts of records out.
    pub(crate) fn cursor(&self) -> u64 {
        self.cursor
    }
}

#[cfg(test)]
impl ExtentAllocator<'_> {
    /// Sets the ledger's free term to `free` bytes and returns the term it replaced, for a plant whose reservations the ledger refuses while the bitmap still holds a free run.
    pub(crate) fn plant_ledger_free(&mut self, free: usize) -> usize {
        std::mem::replace(&mut self.root.ledger.free, free)
    }

    /// The recorded count can differ from the number of entries in the hold set.
    pub(crate) fn plant_hold_count(&mut self, count: u32) -> u32 {
        let empty = ExtentLocator::from_bits(pack(self.root.payload_units, 0));
        let held = self.root.hold_count as usize;
        if let Some(planted) = self.root.holds.get_mut(held..count as usize) {
            planted.fill(empty);
        }
        std::mem::replace(&mut self.root.hold_count, count)
    }

    /// Sets the root's summary level count to `levels` and returns the count it replaced, for a plant of a malformed root that a read of the longest free run panics on.
    pub(crate) fn plant_levels(&mut self, levels: u32) -> u32 {
        std::mem::replace(&mut self.root.levels, levels)
    }

    /// Free runs as `(start, len)` in address order, read from the bitmap alone.
    pub(crate) fn free_set(&self) -> Vec<(u64, u64)> {
        let mut runs: Vec<(u64, u64)> = Vec::new();
        let mut extend = |unit: u64, len: u64| match runs.last_mut() {
            Some((start, run)) if *start + *run == unit => *run += len,
            _ => runs.push((unit, len)),
        };
        for (index, &x) in self.space[..self.root.base[0] as usize].iter().enumerate() {
            let base = index as u64 * 64;
            if x == u64::MAX {
                extend(base, 64);
                continue;
            }
            let mut bit = 0;
            while bit < 64 {
                let rest = x >> bit;
                if rest == 0 {
                    break;
                }
                let skip = u64::from(rest.trailing_zeros());
                let ones = u64::from((rest >> skip).trailing_ones());
                extend(base + bit + skip, ones);
                bit += skip + ones;
            }
        }
        runs
    }

    /// The runs of [`free_set`](Self::free_set), each cut at the part edges inside it.
    pub(crate) fn part_runs(&self) -> Vec<(u64, u64)> {
        let mut runs = Vec::new();
        for (start, len) in self.free_set() {
            let segments = self.segments(start, start + len);
            runs.extend(segments.map(|(at, end)| (at, end - at)));
        }
        runs
    }

    /// The indexed runs as `(start, len)` in address order, asserting that each key names a maximal free run of its part.
    pub(crate) fn indexed_runs(&self) -> Vec<(u64, u64)> {
        let free = self.part_runs();
        let mut runs: Vec<(u64, u64)> = self
            .index_keys()
            .into_iter()
            .map(|key| {
                let (start, len) = key_run(key);
                let at = free
                    .binary_search_by_key(&start, |run| run.0)
                    .expect("an indexed key starts a maximal run");
                let exact = free[at].1;
                assert_eq!(
                    len,
                    exact.min(SATURATED),
                    "an indexed key names a maximal run"
                );
                (start, exact)
            })
            .collect();
        runs.sort_unstable();
        runs
    }

    pub(super) fn capacity(&self) -> usize {
        self.root.index.capacity as usize
    }

    /// The cursor of an address-ordered volume, or `None` on a best-fit volume.
    pub(crate) fn cursor(&self) -> Option<u64> {
        (self.root.places != 0).then_some(self.root.cursor)
    }

    /// Asserts the module's invariants: the ledger against the set bits, the placeable count against the free runs, the clear tail, every summary against the bitmap, the index's tree shape and entries, and an index that holds every free run while nothing was dropped.
    pub(crate) fn check(&self, metadata_units: u64) {
        let bitmap = self.free_set();
        let free = self.part_runs();
        assert_eq!(
            self.longest_free_run(),
            bitmap.iter().map(|run| run.1).max().unwrap_or(0),
            "the longest-run accessor matches the free bitmap"
        );
        let longest = free.iter().map(|run| run.1).max().unwrap_or(0);
        assert!(
            self.run_bound() >= longest.min(SATURATED),
            "the run bound is at or above the longest run of a part"
        );
        if self.root.parts == 1 {
            assert_eq!(self.longest_part_run(), longest);
        } else if self.root.drops == 0 {
            assert_eq!(
                self.longest_part_run(),
                longest.min(SATURATED),
                "the longest indexed run is the longest free run of a part, up to a key's length field"
            );
        }
        match self.longest_run_at() {
            None => assert!(free.is_empty(), "a free unit gives a longest run"),
            Some((start, len)) => {
                let at = free.binary_search_by_key(&start, |run| run.0);
                let run = free[at.expect("the longest run starts a free run of a part")];
                let keyed = len == SATURATED && run.1 >= SATURATED;
                assert!(len == run.1 || keyed, "the longest run's length: {len}");
                assert_eq!(self.longest_part_run(), len);
            }
        }
        let free_units: u64 = free.iter().map(|run| run.1).sum();
        let c = self.root.charge;
        assert_eq!(
            self.root.placeable,
            free.iter().map(|run| run.1 / c * c).sum::<u64>(),
            "the placeable count sums each free run's whole charges"
        );
        assert!(
            self.root.placeable <= free_units,
            "the placeable count is at most the free units"
        );
        for (len, &units) in (1..).zip(&self.root.short) {
            let runs = free.iter().filter(|run| run.1 == len);
            assert_eq!(
                units,
                runs.map(|run| run.1).sum::<u64>(),
                "the census sums the free runs of {len} units"
            );
        }
        assert_eq!(
            self.root.ledger.free,
            free_units as usize * IO_UNIT,
            "set bits count the free units"
        );
        let ledger = self.root.ledger;
        assert_eq!(
            [
                ledger.free,
                ledger.reserved,
                ledger.resident,
                ledger.retired,
                ledger.waste
            ]
            .iter()
            .sum::<usize>(),
            self.root.payload_units as usize * IO_UNIT,
            "the payload terms sum to the allocator's units"
        );
        assert_eq!(
            ledger.metadata,
            metadata_units as usize * IO_UNIT,
            "the metadata term holds the volume's prefix"
        );
        let words = self.root.base[0] as usize;
        let tail = self.root.payload_units % 64;
        if tail != 0 {
            assert_eq!(
                self.space[words - 1] >> tail,
                0,
                "bits past the volume stay clear"
            );
        }
        let cursor = self.root.cursor;
        if self.root.places != 0 {
            assert!(
                cursor <= self.root.payload_units,
                "an address-order cursor stays within the volume"
            );
            assert!(
                cursor == 0
                    || self.space[((cursor - 1) / 64) as usize] >> ((cursor - 1) % 64) & 1 == 0,
                "the unit below an address-order cursor is taken"
            );
        }
        self.summaries_check(&bitmap);
        self.index_check();
        let indexed = self.indexed_runs();
        if self.root.drops == 0 {
            assert_eq!(
                indexed, free,
                "an index that dropped nothing holds every free run"
            );
        }
    }

    /// Asserts every summary equals the one `free`, the bitmap's maximal runs in address order, gives over the node's span.
    pub(super) fn summaries_check(&self, free: &[(u64, u64)]) {
        let units = self.root.payload_units;
        for level in 0..self.levels() {
            let span = super::bitmap::span(level);
            let mut runs = free.iter().peekable();
            for node in 0..self.nodes(level) {
                let (low, high) = (node * span, (node + 1) * span);
                let mut expected = super::summary::Summary::default();
                while let Some(&&(start, len)) = runs.peek() {
                    let (from, to) = (start.max(low), (start + len).min(high).min(units));
                    if from < to {
                        expected.max = expected.max.max(to - from);
                        if from == low {
                            expected.start = to - from;
                        }
                        if to == high {
                            expected.end = to - from;
                        }
                    }
                    if start + len > high {
                        break;
                    }
                    runs.next();
                }
                assert_eq!(self.decode(level, node), expected, "summary {level}/{node}");
            }
        }
    }
}
