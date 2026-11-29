//! The `# Errors` text of `HeldPrefix::push` in `storage::blocks`: `Full` once the prefix holds the block's
//! `count` locators; the block is unchanged.
//!
//! The scenario lays one root of a `BlockArena` on heap tables and allocates five blocks side by side: two of
//! extent count 2 and one of count 6, whose locators fill their blocks to the last byte, and one each of counts 3
//! and 7, whose blocks keep spare words behind the last locator. It fills every held prefix through
//! `HeldPrefix::push`, then offers each full prefix one more locator. Each offer is observed into a value: the
//! push's answer, `len()` on both sides of it, and a copy of the whole arena (list heads, words and bits) on both
//! sides of it. The tests assert on those values after the arena's borrows have ended.
//!
//! A sibling test runs the same steps on prefixes one locator short of full and shows that the push is taken
//! there, so the refusal belongs to the full prefix and not to the block or the locator.

use super::allocation::AllocationId;
use super::blocks::{ArenaError, ArenaLists, BIT_WORDS, Block, BlockArena, ROOT_WORDS};
use super::budget::WorkBudget;
use super::extent::ExtentLocator;
use super::tables::SlotIndex;

/// The extent counts of the scenario's blocks, in allocation order. The two leading blocks of count 2 are each
/// one 32-byte granule, so a word written past the first one's second locator lands in the second block's header.
const COUNTS: [u32; 5] = [2, 2, 3, 6, 7];
/// Words of one 32-byte granule.
const GRANULE_WORDS: usize = 4;
/// Words of a block's header: the owner's tag, then the extent count and the held prefix's length.
const HEADER_WORDS: usize = 2;

/// The locators a block's bytes hold behind its 16-byte header, by the module's layout text: a block of order `k`
/// spans `32 << k` bytes and an allocation takes the smallest order that holds its header and `count` locators.
fn capacity(count: u32) -> u32 {
    let need = 16 + 8 * u64::from(count);
    let bytes = (0..=10)
        .map(|order| 32u64 << order)
        .find(|&bytes| bytes >= need)
        .expect("one root holds every count of the scenario");
    ((bytes - 16) / 8) as u32
}

/// The arena's tables on the heap: its list heads, its words and its bits.
#[derive(Clone, PartialEq, Eq)]
struct Tables {
    lists: ArenaLists,
    words: Vec<u64>,
    bits: Vec<u64>,
}

impl Tables {
    /// One root, listed whole.
    fn new() -> Self {
        let mut tables = Self {
            lists: ArenaLists::EMPTY,
            words: vec![0; ROOT_WORDS],
            bits: vec![0; BIT_WORDS],
        };
        tables.arena().init();
        tables
    }

    fn arena(&mut self) -> BlockArena<'_> {
        BlockArena::attach(&mut self.lists, &mut self.words, &mut self.bits)
    }

    /// What differs between `self` and `after`, in words a reader can find: empty when the two are equal.
    fn changes(&self, after: &Self) -> Vec<String> {
        let mut changes = Vec::new();
        if self.lists != after.lists {
            changes.push(format!("lists {:?} -> {:?}", self.lists, after.lists));
        }
        for (name, before, after) in [
            ("word", &self.words, &after.words),
            ("bit word", &self.bits, &after.bits),
        ] {
            for (index, (old, new)) in before.iter().zip(after).enumerate() {
                if old != new {
                    changes.push(format!("{name} {index}: {old:#x} -> {new:#x}"));
                }
            }
        }
        changes
    }
}

/// One block of the scenario.
#[derive(Clone, Copy)]
struct Held {
    block: Block,
    owner: AllocationId,
    count: u32,
}

impl Held {
    /// The index of the block's first word in the arena's words.
    fn header(&self) -> usize {
        self.block.0 as usize * GRANULE_WORDS
    }

    /// The locator the scenario pushes at `index`, distinct for every block and index and never zero.
    fn locator(&self, index: u32) -> ExtentLocator {
        ExtentLocator::new(
            u64::from(self.block.0 + 1) << 12 | u64::from(index),
            1 + index,
        )
        .expect("a start and a length inside the locator's fields")
    }

    /// The words the block holds once `held` locators are pushed: its header, then the locators in order.
    fn words(&self, held: u32) -> Vec<u64> {
        let mut words = vec![
            self.owner.record_tag(),
            u64::from(self.count) | u64::from(held) << 32,
        ];
        words.extend((0..held).map(|index| self.locator(index).bits()));
        words
    }
}

/// A push's answer beside the answer the prefix's length calls for.
type Pushed = (Result<u32, ArenaError>, u32);

/// One root with a block for every count of [`COUNTS`], each prefix filled to `count - short` locators. Returns
/// the tables, the blocks, and every push's answer beside the answer the prefix's length calls for.
fn filled(short: u32) -> (Tables, Vec<Held>, Vec<Pushed>) {
    let mut tables = Tables::new();
    let mut blocks = Vec::new();
    for (slot, count) in COUNTS.into_iter().enumerate() {
        let owner = AllocationId::new(SlotIndex(slot), slot as u32 + 1);
        let mut budget = WorkBudget::new(BlockArena::ALLOCATE_STEPS);
        let block = tables
            .arena()
            .allocate(owner, count, &mut budget)
            .expect("one root holds the scenario's five blocks");
        blocks.push(Held {
            block,
            owner,
            count,
        });
    }
    let mut pushes = Vec::new();
    for held in &blocks {
        let mut arena = tables.arena();
        let mut prefix = arena
            .open(held.block, held.owner, held.count)
            .expect("a block the scenario allocated opens for its owner and count");
        for index in 0..held.count - short {
            pushes.push((prefix.push(held.locator(index)), index + 1));
        }
    }
    (tables, blocks, pushes)
}

/// One more locator offered to a prefix: what the push answered and what stood on both sides of it.
struct Offer {
    held: Held,
    answer: Result<u32, ArenaError>,
    len_before: u32,
    len_after: u32,
    before: Tables,
    after: Tables,
    /// `BlockArena::held` and `BlockArena::prefix` of the block after the offer.
    recorded: Result<u32, ArenaError>,
    prefix: Result<Vec<u64>, ArenaError>,
}

/// Offers the locator of index `held.count - short` to each block of an arena filled by [`filled`]. Every offer
/// starts from the same filled tables, so one offer's effect never reaches the next one's observation.
fn offers(short: u32) -> Vec<Offer> {
    let (filled, blocks, _) = filled(short);
    blocks
        .into_iter()
        .map(|held| {
            let mut tables = filled.clone();
            let before = tables.clone();
            let (answer, len_before, len_after) = {
                let mut arena = tables.arena();
                let mut prefix = arena
                    .open(held.block, held.owner, held.count)
                    .expect("a filled block opens for its owner and count");
                let len_before = prefix.len();
                let answer = prefix.push(held.locator(held.count - short));
                (answer, len_before, prefix.len())
            };
            let after = tables.clone();
            let arena = tables.arena();
            let recorded = arena.held(held.block, held.owner, held.count);
            let prefix = arena
                .prefix(held.block, held.owner, held.count)
                .map(<[u64]>::to_vec);
            Offer {
                held,
                answer,
                len_before,
                len_after,
                before,
                after,
                recorded,
                prefix,
            }
        })
        .collect()
}

/// The scenario's premise: its counts hold a block filled to its last byte and a block with spare words, and
/// every push below `count` is taken with the new length as its answer.
#[test]
fn the_blocks_fill_to_their_counts_with_and_without_spare_words() {
    assert_eq!(
        COUNTS.map(capacity),
        [2, 2, 6, 6, 14],
        "counts 2 and 6 fill their blocks; counts 3 and 7 leave spare words"
    );
    let (mut tables, blocks, pushes) = filled(0);
    assert_eq!(pushes.len(), COUNTS.iter().sum::<u32>() as usize);
    for (answer, len) in pushes {
        assert_eq!(
            answer,
            Ok(len),
            "a push below the count returns the new length"
        );
    }
    assert_eq!(
        (blocks[0].block, blocks[1].block),
        (Block(0), Block(1)),
        "the two blocks of count 2 are neighbouring granules"
    );
    for held in blocks {
        let first = held.header();
        assert_eq!(
            tables.words[first..first + HEADER_WORDS + held.count as usize],
            held.words(held.count),
            "count {}: the header records a full prefix above its locators",
            held.count
        );
        assert_eq!(
            tables.arena().held(held.block, held.owner, held.count),
            Ok(held.count)
        );
    }
}

/// First half: a prefix that holds the block's `count` locators answers the next push with `Full`.
#[test]
fn a_push_to_a_full_prefix_is_refused_with_full() {
    let offers = offers(0);
    assert_eq!(offers.len(), COUNTS.len());
    for offer in offers {
        let count = offer.held.count;
        assert_eq!(
            offer.len_before, count,
            "count {count}: the prefix is full before the offer"
        );
        assert_eq!(
            offer.answer,
            Err(ArenaError::Full { count }),
            "count {count}: a prefix of {count} locators refuses the next push with Full"
        );
    }
}

/// Second half: the refused push leaves the prefix's length, the block's header and locators and every
/// other word of the arena as they were.
#[test]
fn a_refused_push_leaves_the_block_and_the_arena_unchanged() {
    for offer in offers(0) {
        let held = offer.held;
        let count = held.count;
        assert_eq!(
            (offer.len_before, offer.len_after),
            (count, count),
            "count {count}: the prefix's length across the refused push"
        );
        assert_eq!(
            offer.before.changes(&offer.after),
            Vec::<String>::new(),
            "count {count}: the refused push changed the arena"
        );
        let first = held.header();
        assert_eq!(
            offer.after.words[first..first + HEADER_WORDS + count as usize],
            held.words(count),
            "count {count}: the block's header and locators after the refused push"
        );
        assert_eq!(
            offer.recorded,
            Ok(count),
            "count {count}: the header still records {count} held locators"
        );
        assert_eq!(
            offer.prefix,
            Ok(held.words(count)[HEADER_WORDS..].to_vec()),
            "count {count}: the held prefix after the refused push"
        );
    }
}

/// The sibling without the fault: the same blocks, each one locator short of full, take the same offer, and the
/// push writes the locator and the header's length and nothing else.
#[test]
fn a_push_to_a_prefix_one_short_of_full_is_taken() {
    for offer in offers(1) {
        let held = offer.held;
        let count = held.count;
        assert_eq!(
            offer.answer,
            Ok(count),
            "count {count}: the last push returns the count"
        );
        assert_eq!((offer.len_before, offer.len_after), (count - 1, count));
        let first = held.header();
        assert_eq!(
            offer.before.changes(&offer.after),
            vec![
                format!(
                    "word {}: {:#x} -> {:#x}",
                    first + 1,
                    held.words(count - 1)[1],
                    held.words(count)[1]
                ),
                format!(
                    "word {}: {:#x} -> {:#x}",
                    first + HEADER_WORDS + count as usize - 1,
                    0,
                    held.locator(count - 1).bits()
                ),
            ],
            "count {count}: the last push writes the header's length and its locator"
        );
        assert_eq!(offer.recorded, Ok(count));
        assert_eq!(offer.prefix, Ok(held.words(count)[HEADER_WORDS..].to_vec()));
    }
}
