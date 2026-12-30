//! The checks of what a C caller passes that are functions of numbers and addresses alone: none reads a byte behind a pointer, so each is decided ahead of the first read it admits.

use super::abi::{Config, VERSION};

/// Whether `size` is this build's own size of the record `T`: an equality, so no record of another size is read, in part or behind a filled tail.
pub(super) fn sized<T>(size: u32) -> bool {
    usize::try_from(size) == Ok(size_of::<T>())
}

/// Whether the two head words of a configuration record are the library's own: its size of the record and the number its version call returns.
pub(super) fn head_words(size: u32, version: u32) -> bool {
    sized::<Config>(size) && version == VERSION
}

/// Whether `pointer` can hold a `T`: it is not null and stands on `T`'s alignment.
pub(super) fn placed<T>(pointer: *const T) -> bool {
    !pointer.is_null() && pointer.is_aligned()
}

/// The elements a list of `count` at `pointer` is read as, or `None` for a list that is refused: a count of zero reads no element, whatever the pointer, and any other count reads that many where it is within `cap` and the pointer can hold an element.
pub(super) fn counted<T>(pointer: *const T, count: u32, cap: u32) -> Option<usize> {
    match count {
        0 => Some(0),
        _ if count <= cap && placed(pointer) => usize::try_from(count).ok(),
        _ => None,
    }
}
