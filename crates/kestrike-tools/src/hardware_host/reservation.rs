//! The host reservation: an exclusive `flock` of `<directory>/fis.lock`, held while a descriptor of its
//! open file description stays open, and passed to a child the holder starts.

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};

use crate::{fixtures, paths};

/// The reservation's descriptor, open with its lock until the value drops. A child started through
/// [`Reservation::spawn_holding`] starts with a copy of the descriptor; the lock then lasts while any
/// copy of the open file description stays open, in the child or in a process that inherits it, so a
/// child that relies on the reservation keeps its copy open. An unlock through any copy frees the lock
/// for every copy.
#[derive(Debug)]
#[must_use = "the reservation frees when the value drops and no child holds it"]
pub struct Reservation {
    file: File,
}

/// Opens `<directory>/fis.lock`, by its spelling in the form of [`paths::pure_bytes`], for reading and
/// writing, made with mode 0644 when absent and refused where a link stands at the name, and takes
/// `flock(LOCK_EX | LOCK_NB)`. A `flock` that a signal interrupts runs again; every other refused
/// attempt closes the file once and gives none. Where the open lands on descriptor 0, 1 or 2, the
/// reservation keeps a close-on-exec duplicate of it at 3 or above, which shares the open file
/// description and so the lock, and closes the low number, so a child's standard streams never take
/// the reservation's number.
///
/// The reservation excludes the participants that take the same lock on their own: a caller takes it
/// before it reads the custody markers with [`held_custody`](super::held_custody) and holds it, itself
/// or through a child, while the cases it admits run. `flock` asks no write access, so a process that
/// can open `fis.lock` for reading can hold the lock and keep every holder out.
///
/// # Errors
///
/// The open's error, the duplication's error, and the close's error after a refused attempt.
pub fn reserve_host(directory: &Path) -> io::Result<Option<Reservation>> {
    let joined = directory.join("fis.lock");
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(OsStr::from_bytes(&paths::pure_bytes(
            joined.as_os_str().as_bytes(),
        )))?;
    if file.as_raw_fd() <= libc::STDERR_FILENO {
        let high = file.try_clone()?;
        fixtures::close(file)?;
        file = high;
    }
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(Reservation { file })),
            Err(std::fs::TryLockError::Error(error))
                if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return fixtures::close(file).map(|()| None),
        }
    }
}

impl Reservation {
    /// Starts `command` with the reservation's descriptor left open in the child at the same number:
    /// the child clears the descriptor's close-on-exec flag after its fork and before its exec. The
    /// command is consumed, so no later start reuses the descriptor's number after the value drops.
    /// Every other descriptor the parent holds without close-on-exec reaches the child as well.
    ///
    /// # Errors
    ///
    /// The error of the start, the flag's change in the child included.
    pub fn spawn_holding(&self, mut command: Command) -> io::Result<Child> {
        let fd = self.file.as_raw_fd();
        // SAFETY: the closure runs in the child between fork and exec and calls `fcntl` alone, which is
        // async-signal-safe and allocates nothing. `fd` is the reservation's descriptor, open in the
        // parent for the whole of `spawn` because `self` is borrowed across it, so the child's copy
        // stands at the same number when the closure runs. `reserve_host` keeps the descriptor at 3 or
        // above, and the child's standard-stream setup, which runs before this closure, writes 0, 1 and
        // 2 alone, so it leaves that number as it is.
        unsafe {
            command.pre_exec(move || {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        command.spawn()
    }
}

#[cfg(test)]
#[path = "reservation_tests.rs"]
mod tests;
