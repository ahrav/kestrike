//! The form of `cell_form.rs` over the cell of the io2 kind's start commit, laid over that file where the module is built in that commit's tree, beside the `io2` that the root's doc names. No `mod` line names it, and a case of `forms_tests` holds it to the names and the signatures of the compiled form.

use std::ffi::OsString;
use std::path::Path;

use super::super::cell::inputs::{Inputs, Reader};
use super::super::cell::measure::fits;

/// A refusal of the variable `short` by its name, the value it holds and the rule it breaks. This cell has no writer of a shown value, so `value` stands whole, with its control characters as they are, where this tree's form escapes them and cuts a value above 200 bytes.
pub(super) fn refused(short: &str, value: &str, rule: &str) -> String {
    format!("{}: {value}: {rule}", Reader::name(short))
}

/// The refusal of a state directory whose resolution gave `unread`.
pub(super) fn misplaced(state: &Path, unread: std::io::ErrorKind) -> String {
    let rule = format!("a path that resolves: the read gave {unread:?}");
    refused("STATE", &state.display().to_string(), &rule)
}

/// Holds the span of `bytes` to a volume of `size` bytes with one block of 4,096 bytes behind it.
pub(super) fn fitted(bytes: u64, size: u64) -> Result<(), String> {
    let rule = format!("at least 4096 bytes below the device's size, {size} bytes");
    match fits(bytes, size) {
        true => Ok(()),
        false => Err(refused("BYTES", &bytes.to_string(), &rule)),
    }
}

/// Whether a program with the owner `owner` and the mode `mode` is supplied by root or by the command's user `caller` alone: one of the two owns it, and neither its group nor others can write it. This cell states no such rule, so it is stated here.
pub(super) fn supplied(owner: u32, mode: u32, caller: u32) -> bool {
    (owner == 0 || owner == caller) && mode & 0o022 == 0
}

/// The serial that the caller names in `KESTRIKE_CELL_ADMITTED_SERIAL`, by one read of the variable. This cell's input check reads no such variable, so the read is made here.
pub(super) fn serial_named(
    var: &dyn Fn(&str) -> Option<OsString>,
    inputs: &Inputs,
) -> Option<OsString> {
    let _ = inputs;
    var("KESTRIKE_CELL_ADMITTED_SERIAL")
}
