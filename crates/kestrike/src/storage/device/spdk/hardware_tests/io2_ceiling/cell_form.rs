//! The module's calls of cell items that the io2 kind's start commit holds in another form or lacks, each as one function. `cell_form.start.rs` holds the same functions over that commit's cell.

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

/// The serial at the sysfs attribute `path` below the root `sys`, less one final line feed and the spaces that then end it.
pub(super) fn serial_shown(sys: &Path, path: &Path) -> Option<String> {
    measure::shown_identity(sys, path)
}
