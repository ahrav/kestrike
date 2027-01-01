//! Four calls on a held directory that take their names as C strings, for the record write that asks the allocator for nothing ([`Mappings::write_bytes_unowned`](super::Mappings::write_bytes_unowned)): the link of a file at a name, the look at a name, the rename of one name onto another and the unlink of a name.
//!
//! [`HeldDirectory`] makes the same calls for every other record write, and copies each name it is given into a C string of its own, which asks the allocator. The four here copy nothing: their caller forms each name in its own frame.
//!
//! Invariants owned by this module:
//!
//! - NOTHING OWNED: no call here asks the allocator. A name is a borrowed C string, an open gives a descriptor, a look reads two records of the operating system into this frame, and a refusal is the operating system's own error or a bare kind, neither of which is boxed.
//! - THE HELD DIRECTORY'S CALLS: each call resolves its name in the directory whose descriptor it is given, as the method of [`HeldDirectory`] it stands beside does, whatever directory that directory's path names by then.

use std::ffi::CStr;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd};
use std::os::unix::fs::MetadataExt;

use super::super::held_directory::{Alias, HeldDirectory, OPEN_RETRIES, alias};

/// An entry of `directory`, or the entry an absolute `name` gives for `None`, opened by its name with `flags`, which name no create: the open of [`HeldDirectory::entry`] for a name given as a C string. An open that a signal interrupts goes again, [`OPEN_RETRIES`] times at the most.
fn opened(directory: Option<BorrowedFd<'_>>, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let above = directory.map_or(libc::AT_FDCWD, |directory| directory.as_raw_fd());
    let mut retries = OPEN_RETRIES;
    loop {
        // SAFETY: `above` is the descriptor of a directory that the borrow in `directory` keeps open through the call, or `AT_FDCWD`. `name` is a C string that outlives the call. The flags name no create, so `openat` reads no mode. The call asks the allocator for nothing.
        let fd = unsafe { libc::openat(above, name.as_ptr(), flags | libc::O_CLOEXEC) };
        if fd >= 0 {
            // SAFETY: a nonnegative result of `openat` is a descriptor this process now owns, and nothing else holds it.
            return Ok(unsafe { File::from_raw_fd(fd) });
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted || retries == 0 {
            return Err(error);
        }
        retries -= 1;
    }
}

/// Whether `name`, read as the link itself, has the device and inode of `file`: the look of [`HeldDirectory::links`] for a name given as a C string. The answer is of the entry the look found.
///
/// # Errors
///
/// The operating system's error of the open of `name`, `NotFound` where it links nothing, and of either read.
pub(super) fn links(directory: &HeldDirectory, name: &CStr, file: &File) -> io::Result<bool> {
    let flags = libc::O_PATH | libc::O_NOFOLLOW;
    let named = opened(Some(directory.as_fd()), name, flags)?.metadata()?;
    let own = file.metadata()?;
    Ok((named.dev(), named.ino()) == (own.dev(), own.ino()))
}

/// Links `file` at `name` in `directory`: the link of [`HeldDirectory::link`] for a name given as a C string. The source is the file's entry in the thread's directory of descriptors. The open of that entry and the link read it from one descriptor of that directory, and the link is made only where the entry reaches `file`. An entry that stands at `name` stays as it is and fails the link with `EEXIST`.
///
/// # Errors
///
/// The operating system's error of either open, of the comparison or of the link, and `InvalidData`, a bare kind, where the source reaches another file than `file`.
pub(super) fn link(directory: &HeldDirectory, file: &File, name: &CStr) -> io::Result<()> {
    let descriptors = opened(
        None,
        c"/proc/thread-self/fd",
        libc::O_PATH | libc::O_DIRECTORY,
    )?;
    // A descriptor's number is a `c_int` that is not negative: ten decimal digits at the most, so the room's last byte stays the NUL.
    let mut digits = [0u8; 12];
    let mut left = &mut digits[..11];
    write!(left, "{}", file.as_raw_fd())?;
    let written = 11 - left.len();
    let from = CStr::from_bytes_with_nul(&digits[..=written])
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let reached = opened(Some(descriptors.as_fd()), from, libc::O_PATH)?;
    if alias(&reached, file)? != Alias::Same {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let (source, target) = (descriptors.as_raw_fd(), directory.as_fd().as_raw_fd());
    // SAFETY: `source` is the descriptor of the thread's directory of descriptors, which `descriptors` keeps open through the call, and `target` the held directory's, which the borrow of `directory` keeps open. `from` and `name` are C strings that outlive the call, and the borrow of `file` keeps the descriptor that `from` names open. The call asks the allocator for nothing.
    let linked = unsafe {
        libc::linkat(
            source,
            from.as_ptr(),
            target,
            name.as_ptr(),
            libc::AT_SYMLINK_FOLLOW,
        )
    };
    if linked != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Renames `from` onto `to` in `directory`, over whatever `to` links: the rename of [`HeldDirectory::rename`] for names given as C strings.
///
/// # Errors
///
/// The operating system's error of the rename.
pub(super) fn rename(directory: &HeldDirectory, from: &CStr, to: &CStr) -> io::Result<()> {
    let at = directory.as_fd().as_raw_fd();
    // SAFETY: `at` is the held directory's descriptor, which the borrow of `directory` keeps open through the call. `from` and `to` are C strings that outlive the call. The call asks the allocator for nothing.
    if unsafe { libc::renameat(at, from.as_ptr(), at, to.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Unlinks `name` in `directory`: the unlink of [`HeldDirectory::unlink`] for a name given as a C string.
///
/// # Errors
///
/// The operating system's error of the unlink, `NotFound` where `name` links nothing.
pub(super) fn unlink(directory: &HeldDirectory, name: &CStr) -> io::Result<()> {
    let at = directory.as_fd().as_raw_fd();
    // SAFETY: `at` is the held directory's descriptor, which the borrow of `directory` keeps open through the call. `name` is a C string that outlives the call. The call asks the allocator for nothing.
    if unsafe { libc::unlinkat(at, name.as_ptr(), 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
