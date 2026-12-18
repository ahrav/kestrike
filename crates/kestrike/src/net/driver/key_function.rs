//! The key functions a configuration can name: the closed set that maps a 32-byte key to one of a client's configured slots.
//!
//! Invariants owned by this module:
//!
//! - ONE MAPPING EVERYWHERE: each member is integer arithmetic over the key's bytes and the slot count alone, with no table, no secret and no floating point, so one key and one count give one slot in every process and on every CPU.
//! - IN RANGE: for a count of one or more a member returns an index below the count. For a count of zero it returns 0, which names no slot.
//! - AN APPENDED SLOT TAKES KEYS, AND NO OTHER SLOT DOES: under [`jump`], a key's slot among `n + 1` slots is its slot among `n` or the appended slot `n`, for every key and every `n` of one or more. A configuration that appends a slot therefore leaves every key it does not give the new slot at the owner that holds it, and one that drops the last of `n + 1` slots moves that slot's keys alone. [`modulo`] gives no such bound: between `n` and `n + 1` slots it keeps a key only where the key's integer leaves one remainder under both counts, which holds for `n` of every `n * (n + 1)` consecutive integers, one key in `n + 1`.
//!
//! Both members read every byte of the key, so two keys that differ in any byte can take different slots: [`modulo`] reads the key as one unsigned big-endian integer, and [`jump`] folds the key's four big-endian 64-bit words into one word, each through one SplitMix64 step.
//! The bound on an appended slot covers the list's end alone: a configuration that takes a slot from the middle of its list gives the slots behind it new indexes, and their keys move under either member.
//! No member takes a secret, so a party that chooses keys chooses their slots under either.

use super::KeyFunction;

/// The increment of SplitMix64's state (Steele, Lea and Flood, *Fast Splittable Pseudorandom Number Generators*, OOPSLA 2014).
const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// The multiplier of the congruential step that draws [`jump`]'s next slot (Lamping and Veach, *A Fast, Minimal Memory, Consistent Hash Algorithm*, 2014).
const DRAW: u64 = 2_862_933_555_777_941_757;

/// A member of the closed set of key functions. A configuration states a member as this value, and two configurations state one mapping where their members are equal and their slots are the same in the same order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFunctionName {
    /// The remainder of the key's integer under the count: keys whose integers are consecutive take consecutive slots, and a change of the count by one moves `n` keys in `n + 1`.
    Modulo,
    /// The key's jump sequence: an appended slot takes about one key in `n + 1` and no other slot takes any.
    Jump,
}

impl KeyFunctionName {
    /// The member as the function a driver's configuration takes.
    pub const fn function(self) -> KeyFunction {
        match self {
            Self::Modulo => modulo,
            Self::Jump => jump,
        }
    }
}

/// The key, read as one unsigned 256-bit big-endian integer, modulo `slots`; 0 where `slots` is 0.
///
/// Keys whose integers are consecutive take consecutive slots, so a run of `slots` of them holds every slot once.
/// Keys whose integers are all multiples of a number that shares a divisor `g` above one with `slots` take only the slots whose index `g` divides: keys that end in a zero byte all take slot 0 among 2, 4 and each power of two up to 256.
fn modulo(key: &[u8; 32], slots: u32) -> u32 {
    if slots == 0 {
        return 0;
    }
    // Horner's rule over the key's eight 32-bit digits. The remainder stays below `slots`, so it fits 32 bits and each step's dividend, the remainder followed by the next digit, fits 64.
    let mut remainder = 0u32;
    for digit in key.as_chunks::<4>().0 {
        let dividend = (u64::from(remainder) << 32) | u64::from(u32::from_be_bytes(*digit));
        remainder = index(dividend % u64::from(slots));
    }
    remainder
}

/// The last slot below `slots` in the key's jump sequence (Lamping and Veach, *A Fast, Minimal Memory, Consistent Hash Algorithm*, 2014); 0 where `slots` is 0.
///
/// The sequence starts at slot 0 and depends on the key alone: from slot `b` it jumps to `floor((b + 1) * 2^31 / r)`, where `r` is the next draw, from 1 to 2^31, of a congruential sequence that starts at the key's folded word. Each jump lands above `b`, and for a uniform draw it reaches a slot of `t` or more with probability `(b + 1) / t`, to within 2^-31.
/// The slot among `n + 1` slots is therefore the slot among `n`, or `n` where the sequence visits `n`.
/// A draw has 31 bits, so the share of keys whose sequence visits `n` is `1 / (n + 1)` only for counts far below 2^31: for uniform draws it departs from that share by less than a part in a million for every `n` up to 64 and by less than a part in 5,000 for every `n` up to 2^16.
/// The paper computes the jump in double precision; here it is the exact quotient, so the function is integer arithmetic throughout, and it differs from the paper's on the rare draw whose quotient is a whole number that the double product rounds below.
fn jump(key: &[u8; 32], slots: u32) -> u32 {
    let mut state = folded(key);
    let mut slot = 0u32;
    let mut next = 0u64;
    while next < u64::from(slots) {
        // `next` is below `slots` here, so it fits 32 bits.
        slot = index(next);
        state = state.wrapping_mul(DRAW).wrapping_add(1);
        let draw = (state >> 33) + 1;
        // The dividend is below 2^32 * 2^31 and the draw at most 2^31, so the quotient is `slot + 1` at least and the loop ends.
        next = ((u64::from(slot) + 1) << 31) / draw;
    }
    slot
}

/// The key's four big-endian 64-bit words folded into one: each word in turn is xored into the running word, which then passes through [`step`], a bijection, so two keys that differ in one word alone fold to different words.
fn folded(key: &[u8; 32]) -> u64 {
    let mut word = 0u64;
    for next in key.as_chunks::<8>().0 {
        word = step(word ^ u64::from_be_bytes(*next));
    }
    word
}

/// The first output of SplitMix64 from the state `state`, a bijection of the 64-bit words.
///
/// The constants stand here and not behind the simulation's generator of the same name: they are part of a mapping that every client of a service computes alike, so they change with this module's recorded slots alone.
const fn step(state: u64) -> u64 {
    let mut z = state.wrapping_add(GAMMA);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// `value` as a slot index, for a value the caller holds below a slot count.
fn index(value: u64) -> u32 {
    u32::try_from(value).unwrap_or_else(|_| unreachable!("a value below a 32-bit slot count"))
}

#[cfg(test)]
#[path = "key_function_tests.rs"]
mod tests;
