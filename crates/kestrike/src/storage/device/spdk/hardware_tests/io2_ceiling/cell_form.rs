//! The module's calls of items that the io2 kind's start commit lacks, each as one function, and `path_of`, which the kind's driver calls by that name. `cell_form.start.rs` holds the same functions over that commit's tree.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::super::cell::binding;
use super::super::cell::inputs::Reader;
use super::super::cell::measure;
use super::super::cell::tools;
use super::super::io2;

/// A refusal of the variable `short` by its name, the value it holds and the rule it breaks.
pub(super) fn refused(short: &str, value: &str, rule: &str) -> String {
    Reader::refused(short, value, rule)
}

/// The refusal of a state directory whose resolution gave `unread`.
pub(super) fn misplaced(state: &Path, unread: std::io::ErrorKind) -> String {
    Reader::misplaced(state, Some(unread))
}

/// The absolute path that the variable `short` names, or its refusal.
pub(super) fn path_of(
    var: &dyn Fn(&str) -> Option<OsString>,
    short: &str,
) -> Result<PathBuf, String> {
    Reader(var).path(short)
}

/// Holds the span of `bytes` to a volume of `size` bytes with one block of 4,096 bytes behind it.
pub(super) fn fitted(bytes: u64, size: u64) -> Result<(), String> {
    measure::fitted(bytes, size)
}

/// Whether a program with the owner `owner` and the mode `mode` is supplied by root or by the command's user `caller` alone: one of the two owns it, and neither its group nor others can write it.
pub(super) fn supplied(owner: u32, mode: u32, caller: u32) -> bool {
    tools::supplied(owner, mode, caller)
}

/// Whether `name` is the staged form of a record of the bind, which an acquisition of the owner lock sweeps from the state directory: the cell's own rule. The match is by name alone, so an entry that the sweep would keep, as one with a second link, counts too.
pub(super) fn swept(name: &std::ffi::OsStr) -> bool {
    use std::os::unix::ffi::OsStrExt;
    binding::swept(name.as_bytes())
}

/// The serial that the caller names in `KESTRIKE_CELL_ADMITTED_SERIAL`, by one read of the variable, or the refusal of a value of another form by that name: the kind's own read.
pub(super) fn serial_named(
    var: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Option<String>, String> {
    io2::measure::serial_named(var)
}
