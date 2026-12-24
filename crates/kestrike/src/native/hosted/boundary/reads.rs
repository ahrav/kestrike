//! The reads behind a caller's pointer that more than one call makes: a list's elements and a key's 32 bytes.

use super::checks::counted;

/// The elements of the list of `count` at `pointer`, or `None` for a list [`counted`] refuses under `cap`.
///
/// # Safety
///
/// Where `count` is neither zero nor above `cap`, `pointer` is null, off `T`'s alignment, or points to `count` initialized elements in one allocation, which stays allocated, and which nothing writes, for the whole of the lifetime `'a` the caller gives the returned slice.
pub(super) unsafe fn list<'a, T>(pointer: *const T, count: u32, cap: u32) -> Option<&'a [T]> {
    match counted(pointer, count, cap)? {
        0 => Some(&[]),
        // SAFETY: the pointer is not null and stands on the element's alignment, and by the caller's contract it points to this many initialized elements in one allocation that stands unwritten for the slice's lifetime.
        count => Some(unsafe { std::slice::from_raw_parts(pointer, count) }),
    }
}

/// The 32 bytes at `pointer`, a principal's credential or an object's key, or `None` for a null pointer.
///
/// # Safety
///
/// `pointer` is null or points to 32 initialized bytes, which nothing writes while the call runs.
pub(super) unsafe fn key(pointer: *const u8) -> Option<[u8; 32]> {
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the pointer is not null, and by the caller's contract it points to 32 initialized bytes, which have no alignment.
    Some(unsafe { pointer.cast::<[u8; 32]>().read() })
}
