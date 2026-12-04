//! The hit gate derives the campaign seed, campaign id and per-request record selection from their inputs
//! alone.

use sha2::{Digest, Sha256};

use super::generator::Generator;
use super::{Arm, GAMMA};
use crate::text::Text;

/// `draw` selects request `i`'s record from the first SplitMix64 output of the state `seed + i`, which
/// wraps modulo 2⁶⁴: the first index whose cumulative weight exceeds the output modulo the sum of
/// `weights`. `draw` returns `None` if the weights sum to zero.
pub fn draw(seed: u64, i: u64, weights: &[u64]) -> Option<usize> {
    let total: u128 = weights.iter().map(|&weight| u128::from(weight)).sum();
    if total == 0 {
        return None;
    }
    let mut z = seed.wrapping_add(i).wrapping_add(GAMMA);
    z = (z ^ z >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
    let mut left = u128::from(z ^ z >> 31) % total;
    for (n, &weight) in weights.iter().enumerate() {
        let weight = u128::from(weight);
        if left < weight {
            return Some(n);
        }
        left -= weight;
    }
    unreachable!("a remainder below the weight sum lies in one weight's range")
}

/// `campaign_seed` returns the first 16 hex digits, as an integer, of the SHA-256 of the UTF-8 bytes of
/// `digest`, `main` and `candidate` joined by `/`, or `None` if any of the three holds a lone surrogate.
pub fn campaign_seed(digest: &Text, main: &Text, candidate: &Text) -> Option<u64> {
    let mut hash = Sha256::new();
    hash.update(digest.to_str()?);
    hash.update("/");
    hash.update(main.to_str()?);
    hash.update("/");
    hash.update(candidate.to_str()?);
    let mut first = [0_u8; 8];
    first.copy_from_slice(&hash.finalize()[..8]);
    Some(u64::from_be_bytes(first))
}

pub fn campaign_id(seed: u64) -> String {
    format!("hit-gate-{seed:016x}")
}

/// `Counts` sets how many blocks and runs a cell's run order holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counts {
    /// The A/A blocks of the main revision, which come first.
    pub null_blocks: u32,
    /// The A/B blocks of the main revision and the candidate, after the null blocks.
    pub blocks: u32,
    /// The runs at each slot of a block.
    pub repeats: u32,
}

/// One run's place in a cell's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    /// The block, counted from 0 across the null blocks and then the blocks.
    pub block: u64,
    /// The slot within the block's pattern, 0 to 3.
    pub slot: u8,
    /// The run within the slot, counted from 0.
    pub repeat: u32,
    /// The arm of the slot, `A` or `B`.
    pub arm: Arm,
    /// `null` is true for an A/A block.
    pub null: bool,
}

/// `schedule` returns a cell's run order under `seed`, the null blocks first, or `None` if the key holds
/// a lone surrogate. The key is `seed` and the cell's three parts joined by `/`, byte for byte, so the
/// caller supplies each part as the exact text the key holds. One generator keyed with it shuffles both
/// groups in turn, so the blocks draw from the state the null blocks left.
///
/// `schedule` holds `null_blocks + blocks` patterns and returns `4 × (null_blocks + blocks) ×
/// repeats` positions, so its caller bounds `counts`; an allocation that fails ends the process.
pub fn schedule(seed: &Text, cell: [&Text; 3], counts: Counts) -> Option<Vec<Position>> {
    let [workload, phase, share] = cell;
    let key = Text::join("/", [seed, workload, phase, share]);
    let mut generator = Generator::keyed(key.to_str()?);
    let mut patterns: Vec<[Arm; 4]> = Vec::new();
    for count in [counts.null_blocks, counts.blocks] {
        let start = patterns.len();
        patterns.extend((0..count).map(|n| {
            if n % 2 == 0 {
                [Arm::A, Arm::B, Arm::B, Arm::A]
            } else {
                [Arm::B, Arm::A, Arm::A, Arm::B]
            }
        }));
        generator.shuffle(&mut patterns[start..]);
    }
    let mut order = Vec::new();
    for (block, pattern) in (0_u64..).zip(patterns) {
        let null = block < u64::from(counts.null_blocks);
        for (slot, arm) in (0_u8..).zip(pattern) {
            for repeat in 0..counts.repeats {
                order.push(Position {
                    block,
                    slot,
                    repeat,
                    arm,
                    null,
                });
            }
        }
    }
    Some(order)
}

#[cfg(test)]
#[path = "campaign_tests.rs"]
pub(crate) mod tests;
