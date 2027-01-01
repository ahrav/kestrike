//! The removal of a directory the run made, walked by directory descriptors, going past what it cannot
//! remove.

use std::ffi::{CStr, CString};
use std::fs::{File, OpenOptions};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

/// The deepest directory level `remove` walks below its root; a directory deeper than this stays in
/// place with everything under it, and every entry of a directory at this level that is no directory
/// is unlinked.
pub(super) const REMOVAL_DEPTH: usize = 512;

/// `remove` removes `path` and everything under it, going past each entry it cannot remove; a link at
/// `path` stays. The walk opens each directory relative to its parent's descriptor with `O_NOFOLLOW`
/// and unlinks a link inside the tree itself. After `remove` opens the parent of `path` as a path
/// descriptor, which needs search permission on it and no read permission, each `fstatat`, `openat`
/// and `unlinkat` call resolves a single name relative to a directory descriptor. Every directory,
/// the root and each one below it, is walked only when the directory opened at its name has the
/// device and inode that the status read of that name gave, with no link followed; a directory put
/// in its place between the two stays as it is, with its entries. An empty directory put at a name
/// after the directory opened there was walked is removed in its place, since the last `unlinkat`
/// takes the name. The status read of `path` and the open of its parent resolve the path by name
/// and follow a link at any ancestor of `path`, so the removal acts where those ancestors lead; the
/// caller passes a path whose ancestors it trusts. The walk goes at most
/// [`REMOVAL_DEPTH`] levels below the root.
pub(crate) fn remove(path: &Path) {
    remove_with(path, |_| {});
}

/// `remove_with` is [`remove`] with `between` run for each directory, given its name, after the
/// status read of that name and before the open of its directory.
pub(super) fn remove_with(path: &Path, mut between: impl FnMut(&CStr)) {
    let Ok(whole) = CString::new(path.as_os_str().as_bytes()) else {
        return;
    };
    let Some(status) = status_at(libc::AT_FDCWD, &whole, libc::AT_SYMLINK_NOFOLLOW) else {
        return;
    };
    if !is_directory(&status) {
        return;
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open(parent);
    let (Ok(parent), Ok(name)) = (opened, CString::new(name.as_bytes())) else {
        return;
    };
    remove_at(&parent, &name, &status, 0, &mut between);
}

/// `remove_made` unlinks the file `name`, a single name, of the open directory `directory` where it is the one
/// that `made` holds open, with no link followed at the name. Any other entry there stays. The system
/// unlinks a name and no open file, so a gap is left between the status read and the `unlinkat`: another hand can
/// exchange the name there.
pub(crate) fn remove_made(directory: &File, name: &str, made: &File) {
    let (Ok(name), Ok(own)) = (CString::new(name), made.metadata()) else {
        return;
    };
    let found = status_at(directory.as_raw_fd(), &name, libc::AT_SYMLINK_NOFOLLOW);
    if found.is_some_and(|found| (found.st_dev, found.st_ino) == (own.dev(), own.ino())) {
        // SAFETY: `directory` is open and `name` a NUL-terminated string, both live for the call.
        unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) };
    }
}

/// `status_at` is the status of `name` relative to the open directory `directory`, read with `flags`:
/// `AT_SYMLINK_NOFOLLOW` for the entry itself, or `AT_EMPTY_PATH` with an empty `name` for the open
/// `directory`. A failed read is `None`.
fn status_at(directory: RawFd, name: &CStr, flags: libc::c_int) -> Option<libc::stat> {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is a NUL-terminated string and `status` a writable `stat`, both live for the
    // call; `fstatat` writes the whole `stat` when it returns 0.
    let read = unsafe { libc::fstatat(directory, name.as_ptr(), status.as_mut_ptr(), flags) };
    // SAFETY: `fstatat` returned 0, so it initialized `status`.
    (read == 0).then(|| unsafe { status.assume_init() })
}

fn is_directory(status: &libc::stat) -> bool {
    status.st_mode & libc::S_IFMT == libc::S_IFDIR
}

/// `remove_at` removes the directory `name` of the open directory `parent` with its entries, where
/// `read` is the status of `name` as read before this call. It walks the directory it opens only when
/// that directory has the device and inode of `read`, and leaves `name` as it is otherwise, when the
/// open fails, and at a depth past [`REMOVAL_DEPTH`]. Inside a walked directory it reads each entry's
/// status with no link followed, removes an entry whose status is a directory's through this
/// function, and unlinks every other entry. The caller continues with the remaining siblings.
fn remove_at(
    parent: &File,
    name: &CStr,
    read: &libc::stat,
    depth: usize,
    between: &mut dyn FnMut(&CStr),
) {
    if depth > REMOVAL_DEPTH {
        return;
    }
    between(name);
    let flags =
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
    // SAFETY: `parent` is an open descriptor and `name` a NUL-terminated string, both live for the call.
    let descriptor = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
    if descriptor < 0 {
        return;
    }
    // SAFETY: `descriptor` is a new open descriptor that this call alone owns.
    let directory = unsafe { File::from_raw_fd(descriptor) };
    let same = status_at(directory.as_raw_fd(), c"", libc::AT_EMPTY_PATH)
        .is_some_and(|opened| opened.st_dev == read.st_dev && opened.st_ino == read.st_ino);
    if !same {
        return;
    }
    for inner in entries(&directory) {
        match status_at(directory.as_raw_fd(), &inner, libc::AT_SYMLINK_NOFOLLOW) {
            Some(status) if is_directory(&status) => {
                remove_at(&directory, &inner, &status, depth + 1, between);
            }
            _ => {
                // SAFETY: `directory` is open and `inner` points to a live NUL-terminated string.
                unsafe { libc::unlinkat(directory.as_raw_fd(), inner.as_ptr(), 0) };
            }
        }
    }
    drop(directory);
    // SAFETY: dropping `directory` leaves `parent` open. `name` points to a live NUL-terminated string
    // throughout `unlinkat`.
    unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) };
}

/// `entries` lists the names in the open directory `directory`, `.` and `..` left out; a failed
/// listing lists the names read before it.
fn entries(directory: &File) -> Vec<CString> {
    // SAFETY: `directory` keeps the descriptor open, and `F_DUPFD_CLOEXEC` takes an integer minimum
    // descriptor as its third argument.
    let copy = unsafe { libc::fcntl(directory.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if copy < 0 {
        return Vec::new();
    }
    // SAFETY: `copy` is an open descriptor of a directory that `fdopendir` takes over on success.
    let stream = unsafe { libc::fdopendir(copy) };
    if stream.is_null() {
        // SAFETY: `fdopendir` failed, so `copy` is still this call's to close, once.
        unsafe { libc::close(copy) };
        return Vec::new();
    }
    let mut names = Vec::new();
    loop {
        // SAFETY: `stream` is an open directory stream that this loop alone reads.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            break;
        }
        // SAFETY: `readdir` returned a live entry whose `d_name` is NUL-terminated. The raw place
        // projection addresses the first byte of `d_name` even when the record holds fewer than 256
        // bytes for the field.
        let name = unsafe { CStr::from_ptr((&raw const (*entry).d_name).cast::<libc::c_char>()) };
        if name != c"." && name != c".." {
            names.push(name.to_owned());
        }
    }
    // SAFETY: `stream` is open and closed here once, which closes `copy`.
    unsafe { libc::closedir(stream) };
    names
}

#[cfg(test)]
#[path = "removal_tests.rs"]
mod tests;
