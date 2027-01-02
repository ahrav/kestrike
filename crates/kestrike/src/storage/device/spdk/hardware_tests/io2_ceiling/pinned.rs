//! The open for data of an entry whose type is known ahead of it.
//!
//! - TYPE-AHEAD: an open for data of a device runs its driver and can wait on it. An entry is pinned with nothing opened for data, its type is read on the pin, and the pinned file is the one that is opened. The crate is built for gnu targets alone: on musl the standard library takes `O_PATH` out of the flags, and the pin would be an open for data.

use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

/// The entry at `path`, opened for reading as [TYPE-AHEAD](self) states. `flags` stand beside `O_PATH` at the pin, and `admits` is asked of the pin ahead of the open: the caller reads the entry's type there. `None` for an entry that `admits` refuses, for one that cannot be opened, and where the opened file has other numbers than the pin.
pub(super) fn pinned_opened(
    path: &Path,
    flags: libc::c_int,
    admits: impl FnOnce(&File) -> bool,
) -> Option<File> {
    let opened = |path: &Path, flags| {
        let mut options = OpenOptions::new();
        options.read(true).custom_flags(flags).open(path).ok()
    };
    let pin = opened(path, libc::O_PATH | flags)?;
    if !admits(&pin) {
        return None;
    }
    let pinned = pin.metadata().ok()?;
    let through = Path::new("/proc/thread-self/fd").join(pin.as_raw_fd().to_string());
    // The open waits on no lease of the file.
    let file = opened(&through, libc::O_NONBLOCK)?;
    let found = file.metadata().ok()?;
    ((found.dev(), found.ino()) == (pinned.dev(), pinned.ino())).then_some(file)
}

/// The regular file at `path`, by [`pinned_opened`]. `admits` is asked of the pin of a regular file alone, and an entry of another type is refused unopened.
pub(super) fn regular_opened(
    path: &Path,
    flags: libc::c_int,
    admits: impl FnOnce(&File) -> bool,
) -> Option<File> {
    let regular = |pin: &File| pin.metadata().is_ok_and(|pinned| pinned.is_file());
    pinned_opened(path, flags, |pin| regular(pin) && admits(pin))
}
