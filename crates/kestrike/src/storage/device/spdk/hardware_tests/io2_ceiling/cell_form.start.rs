//! The form of `cell_form.rs` over the cell of the io2 kind's start commit, laid over that file where the module is built in that commit's tree, beside the `io2` that the root's doc names. No `mod` line names it, and a case of `forms_tests` holds it to the names and the signatures of the compiled form.

use std::path::Path;

use super::super::cell::inputs::Reader;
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

/// Whether an open for data of the entry at `path` is seen while `act` runs. The cases alone call it. This tree's fixtures hold no such watch, so it is stated here.
pub(super) fn data_opened(path: &Path, act: impl FnOnce()) -> bool {
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `inotify_init1` takes flags alone.
    let made = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    assert!(made >= 0, "{}", std::io::Error::last_os_error());
    // SAFETY: a nonnegative result is an open descriptor that nothing else owns.
    let mut watch = unsafe { std::fs::File::from_raw_fd(made) };
    // SAFETY: `name` ends in NUL and outlives the call, and `watch` is an open inotify descriptor.
    let added = unsafe { libc::inotify_add_watch(watch.as_raw_fd(), name.as_ptr(), libc::IN_OPEN) };
    assert!(added >= 0, "{}", std::io::Error::last_os_error());
    act();
    // The watch asks for opens alone, so a queue that holds a record holds one.
    match watch.read(&mut [0; 4096]) {
        Ok(read) => read > 0,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => false,
        Err(error) => panic!("the watch's read: {error}"),
    }
}
