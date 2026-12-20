//! The reads behind a caller's pointer that more than one call makes: a list's elements and a key's 32 bytes.

use super::checks::counted;

/// The elements of the list of `count` at `pointer`, or `None` for a list [`counted`] refuses under `cap`.
///
/// # Safety
///
/// Where `count` is neither zero nor above `cap`, `pointer` is null, off `T`'s alignment, or valid for reads of `count` elements that nothing writes while the returned slice is read.
pub(super) unsafe fn list<'a, T>(pointer: *const T, count: u32, cap: u32) -> Option<&'a [T]> {
    match counted(pointer, count, cap)? {
        0 => Some(&[]),
        // SAFETY: the pointer is not null and stands on the element's alignment, and by the caller's contract it is valid for reads of this many elements.
        count => Some(unsafe { std::slice::from_raw_parts(pointer, count) }),
    }
}

/// The 32 bytes at `pointer`, a principal's credential or an object's key, or `None` for a null pointer.
///
/// # Safety
///
/// `pointer` is null or valid for reads of 32 bytes.
pub(super) unsafe fn key(pointer: *const u8) -> Option<[u8; 32]> {
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the pointer is not null, and by the caller's contract it is valid for reads of 32 bytes, which have no alignment.
    Some(unsafe { pointer.cast::<[u8; 32]>().read() })
}
