//! `return_gain` reads what a return of a held extent would do and leaves every table as it was: the placeable units the return would add, and the free units beside the extent.
//!
//! Each layout is a list of pieces in address order, each a length and whether the piece stays held; the pieces tile the volume, so every reservation starts where the last one ended, and the pieces that do not stay held are returned once all are placed. The charge is 4 units.
//!
//! The expected values of the named layout are worked by hand from the layout's free runs with `f(L) = L - L mod 4`: a return joining `before` free units, its own `len` and `after` free units adds `f(before + len + after) - f(before) - f(after)`. The generated layouts take the free units beside a piece from the list of pieces, which shares no code with the allocator, and the placeable units from the count before and after the same return on a copy of the tables.

use super::super::budget::WorkBudget;
use super::index::index_nodes;
use super::{
    ExtentAllocator, ExtentLocator, ExtentRoot, HeldPhase, RunNode, index_capacity, space_words,
};

const CHARGE: u64 = 4;
const METADATA_UNITS: u64 = 3;
const SLOTS: usize = 512;

/// The tables of one volume and the locator of each piece.
struct Laid {
    root: ExtentRoot,
    space: Vec<u64>,
    nodes: Vec<RunNode>,
    locators: Vec<ExtentLocator>,
}

/// Places `pieces` in address order and returns those that do not stay held.
fn lay(pieces: &[(u32, bool)]) -> Laid {
    let units: u64 = pieces.iter().map(|&(len, _)| u64::from(len)).sum();
    let capacity = index_capacity(SLOTS);
    let mut root = ExtentRoot::default();
    let mut space = vec![u64::MAX; space_words(units)];
    let mut nodes = vec![RunNode::default(); index_nodes(capacity)];
    let mut locators = Vec::new();
    {
        let mut allocator = ExtentAllocator::init(
            units,
            METADATA_UNITS,
            capacity,
            CHARGE,
            &mut root,
            &mut space,
            &mut nodes,
        )
        .expect("premise: the tables are valid");
        let mut start = 0;
        for &(len, _) in pieces {
            let limit = allocator.bound_for(u64::from(len));
            let locator = allocator
                .reserve(len, 0, limit, &mut WorkBudget::new(limit))
                .expect("premise: the pieces tile the volume");
            assert_eq!(locator.start_unit(), start, "premise: address order");
            start += u64::from(len);
            locators.push(locator);
        }
        for (&(_, held), &locator) in pieces.iter().zip(&locators) {
            if !held {
                allocator
                    .release(locator, HeldPhase::Reserved, 0)
                    .expect("premise: the piece was held");
            }
        }
    }
    Laid {
        root,
        space,
        nodes,
        locators,
    }
}

impl Laid {
    fn view(&mut self) -> ExtentAllocator<'_> {
        ExtentAllocator::attach(&mut self.root, &mut self.space, &mut self.nodes)
    }

    fn gain(&mut self, piece: usize) -> (u64, u64) {
        let locator = self.locators[piece];
        self.view().return_gain(locator)
    }
}

/// Units 0, 5 and 17 to 18 held alone; free runs of 3, 5 and 1 units between the pieces asked about.
const NAMED: [(u32, bool); 9] = [
    (1, true),
    (3, false),
    (1, true),
    (1, true),
    (5, false),
    (2, true),
    (1, false),
    (3, true),
    (2, true),
];

#[test]
fn a_return_adds_the_charges_its_joined_run_holds_beyond_its_neighbours() {
    let mut laid = lay(&NAMED);
    // Unit 0: nothing before the volume's start, 3 free units after: f(4) = 4.
    assert_eq!(laid.gain(0), (4, 3));
    // Unit 4: 3 free units before, a held unit after: f(4) - f(3) = 4.
    assert_eq!(laid.gain(2), (4, 3));
    // Unit 5: a held unit before, 5 free units after: f(6) - f(5) = 4 - 4.
    assert_eq!(laid.gain(3), (0, 5));
    // Units 11 to 12: 5 free units before and 1 after: f(8) - f(5) - f(1) = 8 - 4.
    assert_eq!(laid.gain(5), (4, 6));
    // Units 14 to 16: 1 free unit before, a held unit after: f(4) - f(1) = 4.
    assert_eq!(laid.gain(7), (4, 1));
    // Units 17 to 18: held before, the volume's end after: f(2) = 0.
    assert_eq!(laid.gain(8), (0, 0));
}

#[test]
fn an_extent_with_no_free_neighbour_adds_its_own_whole_charges() {
    let mut laid = lay(&[(9, true), (1, true)]);
    assert_eq!(laid.gain(0), (8, 0));
    assert_eq!(laid.gain(1), (0, 0));
}

#[test]
fn the_read_leaves_the_free_runs_the_index_and_the_count_as_they_were() {
    let mut laid = lay(&NAMED);
    let before = {
        let view = laid.view();
        (view.free_set(), view.indexed_runs(), view.placeable())
    };
    for piece in [0, 2, 3, 5, 7, 8] {
        laid.gain(piece);
    }
    let view = laid.view();
    assert_eq!(
        (view.free_set(), view.indexed_runs(), view.placeable()),
        before
    );
    view.check(METADATA_UNITS);
}

/// A fixed-increment generator, so a failing layout is named by its seed.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn generated_layouts_agree_with_the_pieces_beside_and_with_the_return_itself() {
    for seed in 0..64u64 {
        let mut state = seed;
        let pieces: Vec<(u32, bool)> = (0..40)
            .map(|_| {
                let len = 1 + (next(&mut state) % 9) as u32;
                (len, !next(&mut state).is_multiple_of(3))
            })
            .collect();
        let mut laid = lay(&pieces);
        for (piece, &(_, held)) in pieces.iter().enumerate() {
            if !held {
                continue;
            }
            // The free units beside the piece, from the list alone.
            let free_run = |side: &mut dyn Iterator<Item = &(u32, bool)>| -> u64 {
                side.take_while(|&&(_, held)| !held)
                    .map(|&(len, _)| u64::from(len))
                    .sum()
            };
            let beside = free_run(&mut pieces[..piece].iter().rev())
                + free_run(&mut pieces[piece + 1..].iter());
            // The placeable units the return itself adds, on a copy of the tables.
            let (mut root, mut space, mut nodes) =
                (laid.root, laid.space.clone(), laid.nodes.clone());
            let mut copy = ExtentAllocator::attach(&mut root, &mut space, &mut nodes);
            let was = copy.placeable();
            copy.release(laid.locators[piece], HeldPhase::Reserved, 0)
                .expect("premise: the piece is held");
            let added = copy.placeable() - was;
            assert_eq!(
                laid.gain(piece),
                (added, beside),
                "seed {seed}, piece {piece}"
            );
        }
    }
}
