//! [`place`] maps a slice-relative command start to a namespace byte offset.
//!
//! A slice is `length` bytes of the namespace from byte `base`. Callers address it from byte 0.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// A placed command ends at or below namespace byte `base + length`.
#[cfg_attr(verus_keep_ghost, verus_spec(placed =>
    ensures
        placed matches Some(at) ==> {
            &&& at == base + start
            &&& start <= end
            &&& at + (end - start) <= base + length
            &&& base + length <= u64::MAX
        },
        placed is None <==> start > end || end > length || base + length > u64::MAX,
))]
#[inline(always)]
pub(super) fn place(base: u64, length: u64, start: u64, end: u64) -> Option<u64> {
    if start <= end && end <= length && length <= u64::MAX - base {
        Some(base + start)
    } else {
        None
    }
}
