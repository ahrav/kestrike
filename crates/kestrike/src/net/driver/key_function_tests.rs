//! The key functions' cases: each member's range, [`modulo`] against the key's integer and its two limits, [`jump`]'s bound on the keys an appended slot moves, the share it moves, its spread over keys that differ in one word, its exact quotient, the fold's step, the slots a computation outside the crate recorded, and each member's function.

use std::collections::BTreeSet;

use super::{KeyFunctionName, jump, modulo, step};
use crate::net::driver::KeyFunction;
use crate::storage::seeded::SplitMix64;

/// A key of the measurement cell's form: a fixed text, sixteen zero bytes, and `number` big-endian in the last eight.
fn counted(number: u64) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[..8].copy_from_slice(b"cell-key");
    key[24..].copy_from_slice(&number.to_be_bytes());
    key
}

/// A key that holds `number` big-endian in its 64-bit word `word` and zeros in the three others.
fn placed(word: usize, number: u64) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[word * 8..][..8].copy_from_slice(&number.to_be_bytes());
    key
}

/// A key of 32 drawn bytes.
fn drawn(rng: &mut SplitMix64) -> [u8; 32] {
    let mut key = [0u8; 32];
    for word in key.as_chunks_mut::<8>().0 {
        *word = rng.next_u64().to_be_bytes();
    }
    key
}

/// The keys the cases sample: 200 counted keys, 200 placed in each word and 200 drawn.
fn sample() -> Vec<[u8; 32]> {
    let mut rng = SplitMix64::new(0x5107);
    let mut keys: Vec<_> = (0..200).map(counted).collect();
    for word in 0..4 {
        keys.extend((0..200).map(|number| placed(word, number)));
    }
    keys.extend((0..200).map(|_| drawn(&mut rng)));
    keys
}

/// Counts of slots from one to forty, and three large ones with the largest a count takes.
fn counts() -> impl Iterator<Item = u32> + Clone {
    (1..=40).chain([1 << 16, 1 << 31, u32::MAX])
}

/// Whether `count` of `trials` lies within six standard deviations of the mean of a binomial whose rate is one in `parts`.
fn near(count: usize, trials: usize, parts: u32) -> bool {
    let rate = 1.0 / f64::from(parts);
    let mean = trials as f64 * rate;
    let deviation = (trials as f64 * rate * (1.0 - rate)).sqrt();
    (count as f64 - mean).abs() <= 6.0 * deviation
}

/// IN RANGE: over the sample and every count of [`counts`], each member returns an index below the count, and 0 for a count of 0. A member that returned the jump that passed the count, or a remainder ahead of its last reduction, fails at the first count it reaches.
#[test]
fn every_member_returns_a_slot_below_the_count_and_zero_for_no_slot() {
    for member in [KeyFunctionName::Modulo, KeyFunctionName::Jump] {
        let function = member.function();
        for key in sample() {
            assert_eq!(function(&key, 0), 0, "{member:?} with no slot");
            for count in counts() {
                let slot = function(&key, count);
                assert!(
                    slot < count,
                    "{member:?} gave slot {slot} of {count} for {key:?}"
                );
            }
        }
    }
}

/// The remainder of the key's big-endian integer under `slots`, by long division one byte at a time.
fn remainder(key: &[u8; 32], slots: u32) -> u32 {
    let mut remainder = 0u64;
    for byte in key {
        remainder = (remainder * 256 + u64::from(*byte)) % u64::from(slots);
    }
    u32::try_from(remainder).unwrap()
}

/// [`modulo`] is the remainder of the key's 256-bit big-endian integer: it agrees with the long division by bytes over the sample and [`counts`], and a key that holds a number in its last word alone takes that number's remainder. A reading of the words in another order, or of fewer bytes, differs on the keys placed in a word.
#[test]
fn modulo_is_the_remainder_of_the_keys_big_endian_integer() {
    for key in sample() {
        for count in counts() {
            assert_eq!(
                modulo(&key, count),
                remainder(&key, count),
                "{key:?} under {count}"
            );
        }
    }
    for number in [0, 1, 599_999, u64::MAX] {
        for count in [1, 2, 3, 7, 1000, u32::MAX] {
            let slot = u64::from(modulo(&placed(3, number), count));
            assert_eq!(slot, number % u64::from(count), "{number} under {count}");
        }
    }
}

/// Keys whose integers are consecutive take consecutive slots, so a run of as many counted keys as there are slots holds every slot once, wherever the run starts.
#[test]
fn modulo_gives_each_slot_one_key_of_a_run_of_consecutive_keys() {
    for count in [1u32, 2, 3, 8, 9, 64] {
        for start in [0u64, 1, 599_990] {
            let run = start..start + u64::from(count);
            let slots: BTreeSet<u32> = run.map(|number| modulo(&counted(number), count)).collect();
            assert_eq!(slots.len(), count as usize, "a run of {count} from {start}");
        }
    }
}

/// [`modulo`] keeps a key across an appended slot only where the key's integer leaves one remainder under both counts: of every `n * (n + 1)` consecutive integers that is `n`. Of 60,000 consecutive counted keys it therefore keeps `n` for each whole period, and `n` at most of the keys behind the last one.
#[test]
fn modulo_keeps_one_key_in_the_new_count_when_a_slot_is_appended() {
    let keys: Vec<_> = (0..60_000).map(counted).collect();
    for count in [1u32, 2, 3, 7, 8, 15, 16, 63] {
        let kept = keys
            .iter()
            .filter(|key| modulo(key, count) == modulo(key, count + 1))
            .count();
        let each = count as usize;
        let whole = keys.len() / (each * (each + 1)) * each;
        assert!(
            (whole..=whole + each).contains(&kept),
            "{kept} keys kept from {count} slots"
        );
    }
}

/// [`modulo`] gives keys whose integers share a power of two one slot of a count that divides it. A key that ends in a zero byte is a multiple of 256: 64,000 such keys all take slot 0 of 2, 8 and 256, and of 512 they take slots 0 and 256 alone. A key that ends in eight zero bytes is a multiple of 2^64: 64,000 keys that differ in their third word all take slot 0 of 2, 64 and 2^31, the largest power of two a count holds.
#[test]
fn modulo_gives_keys_that_end_in_zero_bytes_slot_zero_of_a_power_of_two() {
    let slots = |keys: &[[u8; 32]], count| {
        keys.iter()
            .map(|key| modulo(key, count))
            .collect::<BTreeSet<u32>>()
    };
    let byte: Vec<_> = (0..64_000).map(|number| placed(3, number << 8)).collect();
    for count in [2, 8, 256] {
        assert_eq!(
            slots(&byte, count),
            BTreeSet::from([0]),
            "one zero byte under {count}"
        );
    }
    assert_eq!(slots(&byte, 512), BTreeSet::from([0, 256]));
    let word: Vec<_> = (0..64_000).map(|number| placed(2, number)).collect();
    for count in [2, 64, 1 << 31] {
        assert_eq!(
            slots(&word, count),
            BTreeSet::from([0]),
            "eight zero bytes under {count}"
        );
    }
}

/// The keys of `keys` whose slot among `count + 1` slots is neither their slot among `count` nor the appended slot.
fn strays(function: KeyFunction, keys: &[[u8; 32]], count: u32) -> usize {
    let stray = |key: &&[u8; 32]| {
        let slot = function(key, count + 1);
        slot != function(key, count) && slot != count
    };
    keys.iter().filter(stray).count()
}

/// Holds `function` to the bound on an appended slot over the sample: from every count of 1 to 300, and from three large ones up to the last a count can grow from, no key moves between the slots that stood.
fn moves_to_the_appended_slot_alone(function: KeyFunction) {
    let keys = sample();
    for count in (1..=300).chain([1 << 16, (1 << 31) - 1, u32::MAX - 1]) {
        let strays = strays(function, &keys, count);
        assert_eq!(
            strays, 0,
            "keys moved between the slots that stood, from {count} slots"
        );
    }
}

/// AN APPENDED SLOT TAKES KEYS, AND NO OTHER SLOT DOES: under [`jump`] every sampled key keeps its slot or takes the appended one.
#[test]
fn jump_keeps_a_key_at_its_slot_or_moves_it_to_the_appended_slot() {
    moves_to_the_appended_slot_alone(jump);
}

/// The control of the bound: with [`modulo`] in [`jump`]'s place the check fails at its count assertion, from two slots, where a key leaves slot 0 for slot 1 or slot 1 for slot 0.
#[test]
#[should_panic(expected = "keys moved between the slots that stood, from 2 slots")]
fn negative_control_modulo_moves_keys_between_the_slots_that_stood() {
    moves_to_the_appended_slot_alone(modulo);
}

/// [`jump`] moves about one key in `n + 1` when a slot is appended to `n`: of 60,000 counted keys, a count within six standard deviations of that share. A sequence that visited each slot more often than the draw's law would move more, and one that never reached the appended slot none.
#[test]
fn jump_moves_about_one_key_in_the_new_count_to_an_appended_slot() {
    let keys: Vec<_> = (0..60_000).map(counted).collect();
    for count in [1u32, 2, 3, 7, 8, 15, 16, 63] {
        let moved = keys
            .iter()
            .filter(|key| jump(key, count) != jump(key, count + 1))
            .count();
        assert!(
            near(moved, keys.len(), count + 1),
            "{moved} keys moved from {count} slots"
        );
    }
}

/// Holds `function` to an even spread of keys that differ in one word alone: for each of the four words, 64,000 keys that hold a number there and zeros elsewhere give every slot of 2, 3, 5, 8, 16 and 64 a load within six standard deviations of an even share.
fn spreads_keys_that_differ_in_one_word(function: KeyFunction) {
    for word in 0..4 {
        let keys: Vec<_> = (0..64_000).map(|number| placed(word, number)).collect();
        for count in [2u32, 3, 5, 8, 16, 64] {
            let mut loads = vec![0usize; count as usize];
            for key in &keys {
                loads[function(key, count) as usize] += 1;
            }
            for (slot, load) in loads.into_iter().enumerate() {
                let even = near(load, keys.len(), count);
                assert!(
                    even,
                    "{load} keys that differ in word {word} took slot {slot} of {count}"
                );
            }
        }
    }
}

/// [`jump`] reads every word of the key: keys that differ in any one word alone fill the slots evenly.
#[test]
fn jump_spreads_keys_that_differ_in_one_word_alone() {
    spreads_keys_that_differ_in_one_word(jump);
}

/// The control of the spread: a function that runs [`jump`] on the key with its last word cleared gives the keys that differ there one slot, and the check fails at its load assertion for word 3, having passed words 0 to 2.
#[test]
#[should_panic(expected = "64000 keys that differ in word 3 took slot")]
fn negative_control_a_function_that_skips_the_last_word_fails_the_spread() {
    fn skips_the_last_word(key: &[u8; 32], slots: u32) -> u32 {
        let mut key = *key;
        key[24..].fill(0);
        jump(&key, slots)
    }
    spreads_keys_that_differ_in_one_word(skips_the_last_word);
}

/// The counts of slots the recorded rows state.
const RECORDED_COUNTS: [u32; 10] = [1, 2, 3, 5, 8, 9, 64, 1000, 65536, u32::MAX];

/// The slots of eight keys under [`RECORDED_COUNTS`], [`jump`]'s first and [`modulo`]'s second, as a computation outside this crate gave them from the members' definitions in arbitrary-precision integers. The keys are 32 zero bytes, 32 bytes of `0xFF`, the bytes 0 to 31, the counted keys 0, 1 and 599,999, and the two keys whose first byte is 100 or 101 and whose last is seven times that, modulo 256.
#[rustfmt::skip]
const RECORDED: [([u32; 10], [u32; 10]); 8] = [
    ([0, 0, 2, 4, 4, 4, 24, 160, 46544, 2547163251], [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ([0, 0, 0, 0, 0, 0, 40, 116, 14739, 4188712784], [0, 1, 0, 0, 7, 6, 63, 935, 65535, 0]),
    ([0, 1, 2, 4, 7, 7, 63, 742, 22772, 3933895921], [0, 1, 1, 1, 7, 4, 31, 671, 7711, 1886945416]),
    ([0, 1, 1, 4, 4, 4, 33, 33, 17531, 205508696], [0, 0, 1, 0, 0, 7, 0, 520, 0, 2429604325]),
    ([0, 1, 1, 1, 7, 7, 33, 542, 30758, 800840485], [0, 1, 2, 1, 1, 8, 1, 521, 1, 2429604326]),
    ([0, 1, 1, 1, 7, 7, 7, 430, 5511, 1149906288], [0, 1, 0, 4, 7, 3, 63, 519, 10175, 2430204324]),
    ([0, 0, 2, 2, 2, 2, 63, 318, 38508, 716000344], [0, 0, 0, 3, 4, 3, 60, 788, 188, 1677721788]),
    ([0, 0, 2, 3, 5, 5, 60, 566, 33212, 3071263049], [0, 1, 2, 1, 3, 5, 3, 451, 195, 1694499011]),
];

/// ONE MAPPING EVERYWHERE: each member gives the recorded slots. A change of a constant, of the order the words fold in or of a word's byte order gives another slot in some row.
#[test]
fn the_members_give_the_recorded_slots() {
    let paired = |first: u8| {
        let mut key = [0u8; 32];
        (key[0], key[31]) = (first, first.wrapping_mul(7));
        key
    };
    let ramp = std::array::from_fn(|at| u8::try_from(at).unwrap());
    let keys = [
        [0; 32],
        [0xFF; 32],
        ramp,
        counted(0),
        counted(1),
        counted(599_999),
        paired(100),
        paired(101),
    ];
    for (key, (jumps, remainders)) in keys.iter().zip(RECORDED) {
        let slots = |function: KeyFunction| RECORDED_COUNTS.map(|count| function(key, count));
        assert_eq!(slots(jump), jumps, "jump of {key:?}");
        assert_eq!(slots(modulo), remainders, "modulo of {key:?}");
    }
}

/// [`jump`] takes the exact quotient. The key whose last word is `0xD79A_B039_901E_7072` jumps from slot 0 to slot 48 and then, on a draw of 49 * 2^20, to 49 * 2^31 / (49 * 2^20), which is 2,048: its slot is 48 among 2,048 slots and 2,048 among 2,049, as a computation outside this crate gave them. The double-precision product 49 * (2^31 / (49 * 2^20)) lies below 2,048 and truncates to 2,047, the slot that arithmetic gives among both counts.
#[test]
fn jump_takes_the_exact_quotient_where_a_double_product_rounds_below_it() {
    let key = placed(3, 0xD79A_B039_901E_7072);
    assert_eq!(
        [48, 49, 2048, 2049].map(|count| jump(&key, count)),
        [0, 48, 48, 2048]
    );
}

/// The fold's step is the first output of the crate's SplitMix64 from the same state, whose own case holds that generator to the reference sequence.
#[test]
fn the_folds_step_is_the_first_output_of_splitmix64() {
    let mut rng = SplitMix64::new(0x57E9);
    for state in [0, 1, u64::MAX, 0x9E37_79B9_7F4A_7C15]
        .into_iter()
        .chain((0..64).map(|_| rng.next_u64()))
    {
        assert_eq!(
            step(state),
            SplitMix64::new(state).next_u64(),
            "from {state:#x}"
        );
    }
}

/// Each member's function is that member's: over the sample and [`counts`] it gives the slots of the function the member names, which differ between the two members.
#[test]
fn a_members_function_is_the_function_the_member_names() {
    let slots = |function: KeyFunction| -> Vec<u32> {
        let of = |key: [u8; 32]| counts().map(move |count| function(&key, count));
        sample().into_iter().flat_map(of).collect()
    };
    assert_eq!(slots(KeyFunctionName::Modulo.function()), slots(modulo));
    assert_eq!(slots(KeyFunctionName::Jump.function()), slots(jump));
    assert_ne!(slots(modulo), slots(jump));
}
