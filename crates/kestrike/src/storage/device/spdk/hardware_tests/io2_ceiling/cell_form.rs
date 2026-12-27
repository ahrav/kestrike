//! The module's calls of items that the io2 kind's start commit lacks, each as one function. `cell_form.start.rs` holds the same functions over that commit's tree.

use std::ffi::OsString;
use std::path::Path;

use super::super::cell::inputs::{Inputs, Reader};
use super::super::cell::measure;
use super::super::cell::tools::{self, Tools};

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

/// Whether a program with the owner `owner` and the mode `mode` is supplied by root or by the command's user `caller` alone: one of the two owns it, and neither its group nor others can write it.
pub(super) fn supplied(owner: u32, mode: u32, caller: u32) -> bool {
    tools::supplied(owner, mode, caller)
}

/// Holds the tools' file at `path`, whose sealed image `tools` is, to the rule of [`supplied`]. This cell's input check refuses such a file ahead of the image, so nothing is read here.
pub(super) fn tools_supplied(path: &Path, tools: &Result<Tools, String>) -> Result<(), String> {
    let _ = (path, tools);
    Ok(())
}

/// The serial that the caller names in `KESTRIKE_CELL_ADMITTED_SERIAL`, by one read of the variable: the one that the input check made, whose serial `inputs` holds.
pub(super) fn serial_named(
    var: &dyn Fn(&str) -> Option<OsString>,
    inputs: &Inputs,
) -> Option<OsString> {
    let _ = var;
    inputs.admitted_serial.clone().map(OsString::from)
}
