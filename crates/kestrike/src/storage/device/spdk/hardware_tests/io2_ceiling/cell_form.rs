//! The module's calls of items that the io2 kind's start commit lacks, each as one function. `cell_form.start.rs` holds the same functions over that commit's tree.

use std::path::Path;

use super::super::cell::inputs::Reader;
use super::super::cell::measure;

/// A refusal of the variable `short` by its name, the value it holds and the rule it breaks.
pub(super) fn refused(short: &str, value: &str, rule: &str) -> String {
    Reader::refused(short, value, rule)
}

/// The refusal of a state directory whose resolution gave `unread`.
pub(super) fn misplaced(state: &Path, unread: std::io::ErrorKind) -> String {
    Reader::misplaced(state, Some(unread))
}

/// Holds the span of `bytes` to a volume of `size` bytes with one block of 4,096 bytes behind it.
pub(super) fn fitted(bytes: u64, size: u64) -> Result<(), String> {
    measure::fitted(bytes, size)
}

/// Whether an open for data of the entry at `path` is seen while `act` runs. The cases alone call it.
pub(super) fn data_opened(path: &Path, act: impl FnOnce()) -> bool {
    crate::bind::fixture::data_opened(path, act)
}
