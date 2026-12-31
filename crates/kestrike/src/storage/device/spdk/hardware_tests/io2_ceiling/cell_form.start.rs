//! The form of `cell_form.rs` over the cell of the io2 kind's start commit, laid over that file where the module is built in that commit's tree, beside the `io2` that the root's doc names. No `mod` line names it, and a case of `forms_tests` holds it to the names and the signatures of the compiled form.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::super::cell::inputs::Reader;
use super::super::cell::measure::fits;
use super::super::cell::units::digest_formed;
use super::reserved::SERIAL_VARIABLE;

/// A refusal of the variable `short` by its name, the value it holds and the rule it breaks. This cell has no writer of a shown value, so `value` stands whole, with its control characters as they are, where this tree's form escapes them and cuts a value above 200 bytes.
pub(super) fn refused(short: &str, value: &str, rule: &str) -> String {
    format!("{}: {value}: {rule}", Reader::name(short))
}

/// The refusal of a state directory whose resolution gave `unread`.
pub(super) fn misplaced(state: &Path, unread: std::io::ErrorKind) -> String {
    let rule = format!("a path that resolves: the read gave {unread:?}");
    refused("STATE", &state.display().to_string(), &rule)
}

/// The absolute path that the variable `short` names, or its refusal, by the variable's name alone in this cell.
pub(super) fn path_of(
    var: &dyn Fn(&str) -> Option<OsString>,
    short: &str,
) -> Result<PathBuf, String> {
    Reader(var).path(short)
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

/// Whether `name` is the staged form of a record of the bind, which an acquisition of the owner lock in the compiled form's tree sweeps from the state directory. The match is by name alone, so an entry that the sweep would keep, as one with a second link, counts too. This cell's acquisition sweeps and moves nothing and the cell states no such rule, so it is stated here, and the comparison of the inputs is the same.
pub(super) fn swept(name: &std::ffi::OsStr) -> bool {
    use crate::bind::{
        AUTHORITY_NAME, MAPPINGS_NAME, REFUSAL_PREFIX, STAGING_SUFFIX, UNCONFIRMED_PREFIX,
    };
    let record = |name: &str| {
        let of_digest = [REFUSAL_PREFIX, UNCONFIRMED_PREFIX].map(|ahead| name.strip_prefix(ahead));
        [MAPPINGS_NAME, AUTHORITY_NAME].contains(&name)
            || of_digest.into_iter().flatten().any(digest_formed)
    };
    let staged = name
        .to_str()
        .and_then(|name| name.strip_suffix(STAGING_SUFFIX));
    staged.is_some_and(record)
}

/// The serial that the caller names in `KESTRIKE_CELL_ADMITTED_SERIAL`, by one read of the variable, or the refusal of a value of another form by that name. The `io2` that stands beside this form has no such read, so the kind's rule is stated here.
pub(super) fn serial_named(
    var: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Option<String>, String> {
    let Some(value) = var(SERIAL_VARIABLE) else {
        return Ok(None);
    };
    let refused = |value: &str, rule: &str| Err(refused("ADMITTED_SERIAL", value, rule));
    match value.into_string() {
        Ok(serial) if crate::bind::is_serial(&serial) => Ok(Some(serial)),
        Ok(serial) => {
            let rule = "1 to 20 printable ASCII characters with no space and no =";
            refused(&serial, rule)
        }
        Err(value) => refused(&value.to_string_lossy(), "a value in UTF-8"),
    }
}
