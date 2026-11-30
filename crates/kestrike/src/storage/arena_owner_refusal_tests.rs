//! The sequence arena refuses an owner that is not the block's own, and a
//! prefix it opened needs no owner again.
//!
//! `BlockArena::open` runs the header checks of `held` once and returns the
//! held prefix, whose appends and pops take no owner argument. Those checks
//! are therefore the only thing between an `AllocationId` and a block's
//! locators. The case that matters is a reused slot: an object slot whose
//! sequence block was returned, and whose successor (the same slot index, a
//! later incarnation) holds a block at the same granule. `held`, `open`,
//! `prefix` and `free` under the earlier incarnation each return
//! `ArenaError::Owner`, naming the earlier tag as expected and the
//! successor's as found, and leave the lists, the words and the bits as they
//! were.
//!
//! Each test builds its own one-root arena on the heap, as
//! `storage::blocks_tests` does. A step that only sets the scene is a
//! premise and says so in its message; the judgments come after it.

use super::allocation::AllocationId;
use super::blocks::{ArenaError, ArenaLists, BIT_WORDS, Block, BlockArena, ROOT_WORDS};
use super::budget::WorkBudget;
use super::extent::ExtentLocator;
use super::tables::SlotIndex;

/// The object slot whose sequence block is returned and taken again.
const SLOT: usize = 5;
/// The extent count of the blocks under test: 16 header bytes and four
/// locators take one 64-byte block, two granules.
const COUNT: u32 = 4;

/// One root's arena tables on the heap, as the control mapping holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tables {
    lists: ArenaLists,
    words: Vec<u64>,
    bits: Vec<u64>,
}

impl Tables {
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
}

fn owner(slot: usize, incarnation: u32) -> AllocationId {
    AllocationId::new(SlotIndex(slot), incarnation)
}

/// The locator a test appends at `index`, distinct for every index.
fn locator(index: u32) -> ExtentLocator {
    ExtentLocator::new(0x100 + u64::from(index), 1 + index).expect("a small locator packs")
}

/// Premise: `owner` takes a block for `count` extents.
fn allocated(tables: &mut Tables, owner: AllocationId, count: u32) -> Block {
    let mut budget = WorkBudget::new(BlockArena::ALLOCATE_STEPS);
    tables
        .arena()
        .allocate(owner, count, &mut budget)
        .expect("premise: the arena has a block for the allocation")
}

/// Premise: `owner` appends `locators` locators to its block's held prefix.
fn appended(tables: &mut Tables, block: Block, owner: AllocationId, count: u32, locators: u32) {
    let mut arena = tables.arena();
    let Ok(mut prefix) = arena.open(block, owner, count) else {
        panic!("premise: the block's own owner opens its prefix");
    };
    for index in prefix.len()..prefix.len() + locators {
        prefix
            .push(locator(index))
            .expect("premise: the prefix has room for the locator");
    }
}

/// Premise: `owner` returns its block.
fn returned(tables: &mut Tables, block: Block, owner: AllocationId, count: u32) {
    let mut budget = WorkBudget::new(BlockArena::FREE_STEPS);
    tables
        .arena()
        .free(block, owner, count, &mut budget)
        .expect("premise: the block's own owner returns it");
}

/// What `held`, `open`, `prefix` and `free` each answered for one owner, and
/// whether the tables then equalled the tables before the four calls.
#[derive(Debug, PartialEq, Eq)]
struct Answers {
    held: Result<u32, ArenaError>,
    open: Result<u32, ArenaError>,
    prefix: Result<Vec<u64>, ArenaError>,
    free: Result<(), ArenaError>,
    free_work: usize,
    unchanged: [bool; 4],
}

impl Answers {
    /// Every call refused with `error`, spent no work and changed nothing.
    fn refused(error: ArenaError) -> Self {
        Self {
            held: Err(error),
            open: Err(error),
            prefix: Err(error),
            free: Err(error),
            free_work: 0,
            unchanged: [true; 4],
        }
    }
}

/// Runs `held`, `open`, `prefix` and `free` of `block` for `owner` and
/// `count`, comparing the tables with their state before the calls after
/// each one. A free that the arena accepts changes the tables, and the
/// answers say so.
fn asked(tables: &mut Tables, block: Block, owner: AllocationId, count: u32) -> Answers {
    let before = tables.clone();
    let held = tables.arena().held(block, owner, count);
    let after_held = *tables == before;
    let open = tables
        .arena()
        .open(block, owner, count)
        .map(|prefix| prefix.len());
    let after_open = *tables == before;
    let prefix = tables
        .arena()
        .prefix(block, owner, count)
        .map(<[u64]>::to_vec);
    let after_prefix = *tables == before;
    let mut budget = WorkBudget::new(BlockArena::FREE_STEPS);
    let free = tables.arena().free(block, owner, count, &mut budget);
    let after_free = *tables == before;
    Answers {
        held,
        open,
        prefix,
        free,
        free_work: BlockArena::FREE_STEPS - budget.remaining(),
        unchanged: [after_held, after_open, after_prefix, after_free],
    }
}

/// A slot's earlier incarnation, whose block was returned, reaches nothing
/// of the block its successor holds at the same granule: each of the four
/// entries refuses `Owner` with the earlier tag expected and the successor's
/// found, and the arena and the successor's prefix stay as they were. The
/// successor's own calls, the same steps without the fault, then succeed.
#[test]
fn an_earlier_incarnation_of_a_reused_slot_is_refused_owner_and_changes_nothing() {
    let (earlier, successor) = (owner(SLOT, 1), owner(SLOT, 2));
    let mut tables = Tables::new();
    let whole = tables.clone();

    let old_block = allocated(&mut tables, earlier, COUNT);
    appended(&mut tables, old_block, earlier, COUNT, 2);
    returned(&mut tables, old_block, earlier, COUNT);
    assert_eq!(
        tables.lists, whole.lists,
        "premise: the returned block joined back into the root"
    );

    let block = allocated(&mut tables, successor, COUNT);
    assert_eq!(
        block, old_block,
        "premise: the successor's block starts at the earlier block's granule"
    );
    appended(&mut tables, block, successor, COUNT, 3);
    let held_prefix: Vec<u64> = (0..3).map(|index| locator(index).bits()).collect();
    let before = tables.clone();

    let stale = asked(&mut tables, block, earlier, COUNT);
    let own = {
        let arena = tables.arena();
        (
            arena.held(block, successor, COUNT),
            arena.prefix(block, successor, COUNT).map(<[u64]>::to_vec),
        )
    };
    let unchanged = tables == before;
    returned(&mut tables, block, successor, COUNT);

    assert_eq!(
        stale,
        Answers::refused(ArenaError::Owner {
            expected: earlier.record_tag(),
            found: successor.record_tag(),
        }),
        "held, open, prefix and free refuse the slot's earlier incarnation and change nothing"
    );
    assert!(unchanged, "the arena equals its state before the refusals");
    assert_eq!(
        own,
        (Ok(3), Ok(held_prefix)),
        "the successor reads its own prefix of three locators after the refusals"
    );
    assert_eq!(
        tables.lists, whole.lists,
        "the successor's free returns the root whole"
    );
}

/// The earlier incarnation's handle names a granule inside a larger block
/// of the successor: no live block starts there, so every entry refuses
/// `NotLive`. An owner of another slot, at the successor's incarnation
/// number, is refused `Owner` at the successor's block. Neither changes the
/// arena.
#[test]
fn a_handle_inside_the_successors_block_is_not_live_and_another_slot_is_refused_owner() {
    let (earlier, successor) = (owner(SLOT, 1), owner(SLOT, 2));
    let (neighbor, other) = (owner(SLOT + 1, 1), owner(SLOT + 1, 2));
    let mut tables = Tables::new();
    let whole = tables.clone();

    // Two one-granule blocks: the neighbor's at granule 0 and the earlier incarnation's at granule 1.
    let first = allocated(&mut tables, neighbor, 2);
    let old_block = allocated(&mut tables, earlier, 2);
    assert_eq!(
        (first, old_block),
        (Block(0), Block(1)),
        "premise: the two smallest blocks take the root's first two granules"
    );
    returned(&mut tables, old_block, earlier, 2);
    returned(&mut tables, first, neighbor, 2);
    assert_eq!(
        tables.lists, whole.lists,
        "premise: both returned blocks joined back into the root"
    );

    let block = allocated(&mut tables, successor, COUNT);
    assert_eq!(
        block,
        Block(0),
        "premise: the successor's two-granule block covers granule 1"
    );
    appended(&mut tables, block, successor, COUNT, 3);
    let before = tables.clone();

    let inside = asked(&mut tables, old_block, earlier, 2);
    let wrong_slot = asked(&mut tables, block, other, COUNT);
    let unchanged = tables == before;

    assert_eq!(
        inside,
        Answers::refused(ArenaError::NotLive { block: old_block }),
        "a handle inside the successor's block names no live block"
    );
    assert_eq!(
        wrong_slot,
        Answers::refused(ArenaError::Owner {
            expected: other.record_tag(),
            found: successor.record_tag(),
        }),
        "an owner of another slot is refused at the successor's block"
    );
    assert!(unchanged, "the arena equals its state before the refusals");
}

/// The prefix the successor opened takes appends and pops with no further
/// owner argument, and the header records each one: the checks `open` ran
/// cover every later operation on the prefix.
#[test]
fn the_prefix_its_owner_opened_appends_and_pops_without_an_owner_argument() {
    let successor = owner(SLOT, 2);
    let mut tables = Tables::new();
    let block = allocated(&mut tables, successor, COUNT);

    let (pushed, full, popped, length) = {
        let mut arena = tables.arena();
        let Ok(mut prefix) = arena.open(block, successor, COUNT) else {
            panic!("premise: the block's own owner opens its prefix");
        };
        let pushed: Vec<_> = (0..COUNT)
            .map(|index| prefix.push(locator(index)))
            .collect();
        let full = prefix.push(locator(COUNT));
        let popped = prefix.pop();
        (pushed, full, popped, prefix.len())
    };
    let recorded = {
        let arena = tables.arena();
        (
            arena.held(block, successor, COUNT),
            arena.prefix(block, successor, COUNT).map(<[u64]>::to_vec),
        )
    };

    assert_eq!(
        pushed,
        vec![Ok(1), Ok(2), Ok(3), Ok(4)],
        "each append returns the new length"
    );
    assert_eq!(
        full,
        Err(ArenaError::Full { count: COUNT }),
        "an append past the count is refused"
    );
    assert_eq!(
        popped,
        Some((3, locator(3))),
        "a pop takes the last locator"
    );
    assert_eq!(length, 3);
    assert_eq!(
        recorded,
        (
            Ok(3),
            Ok((0..3).map(|index| locator(index).bits()).collect())
        ),
        "the header records the prefix after the appends and the pop"
    );
}
