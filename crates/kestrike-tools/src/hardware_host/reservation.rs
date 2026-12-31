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

use crate::process::{Environment, exec_last};
use crate::{fixtures, paths};

/// Dropping `Reservation` closes its descriptor. The kernel releases the lock when it releases the
/// open file description, which follows the close of the last descriptor and of every other
/// reference to it, or at a successful unlock through any descriptor of it. A child started through
/// [`Reservation::spawn_holding`] starts with a copy of the descriptor; the lock then lasts while any
/// copy of the open file description stays open, in the child or in a process that inherits it, so a
/// child that relies on the reservation keeps its copy open. A successful unlock through any copy
/// frees the lock for every copy.
#[derive(Debug)]
#[must_use = "the reservation frees when the value drops and no child holds it"]
pub struct Reservation {
    file: File,
}

/// Opens `<directory>/fis.lock`, by its spelling in the form of [`paths::pure_bytes`], for reading and
/// writing, made with mode 0644 when absent and refused where a link stands at the name, and takes
/// `flock(LOCK_EX | LOCK_NB)`. A `flock` that a signal interrupts runs again; every other refused
/// attempt makes `reserve_host` close the file once and return `Ok(None)` if the close succeeds.
///
/// `reserve_host` attempts the lock before it reads the descriptor's number. If another process
/// holds the lock, `reserve_host` takes the refusal path for every descriptor number, including 0, 1
/// and 2. Where the lock is taken on descriptor 0, 1 or 2, `reserve_host` calls [`File::try_clone`],
/// which duplicates the descriptor close-on-exec with `F_DUPFD_CLOEXEC` from a minimum of 3, keeps
/// the duplicate and closes the low number. The duplicate shares the open file description and so
/// the lock, and the low number is vacant after the close.
///
/// The reservation excludes the participants that take the same lock on their own: a caller takes it
/// before it reads the custody markers with [`held_custody`](super::held_custody) and holds it, itself
/// or through a child, while the cases it admits run. `flock` asks no write access, so a process that
/// can open `fis.lock` for reading can hold the lock and keep every holder out.
///
/// # Errors
///
/// `reserve_host` returns the open's error, and the close's error after a refused attempt. With the
/// lock taken on descriptor 0, 1 or 2, it returns the duplication's error or the error of closing the
/// low descriptor. Before returning either error, `reserve_host` calls `unlock` on the descriptor it
/// still holds and ignores the result. A successful unlock releases the lock even if a child forked
/// by another thread still holds an inherited descriptor before its exec. `reserve_host` then drops
/// its descriptor.
pub fn reserve_host(directory: &Path) -> io::Result<Option<Reservation>> {
    let joined = directory.join("fis.lock");
    let pure = paths::pure_bytes(joined.as_os_str().as_bytes());
    let file = lock_file(Path::new(OsStr::from_bytes(&pure)))?;
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::Error(error))
                if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return fixtures::close(file).map(|()| None),
        }
    }
    if file.as_raw_fd() > libc::STDERR_FILENO {
        return Ok(Some(Reservation { file }));
    }
    let moved = file.try_clone().and_then(|high| {
        if high.as_raw_fd() > libc::STDERR_FILENO {
            Ok(high)
        } else {
            Err(io::Error::other(
                "the duplicate of the reservation's descriptor took a standard descriptor's number",
            ))
        }
    });
    let high = match moved {
        Ok(high) => high,
        Err(error) => {
            let _ = file.unlock();
            return Err(error);
        }
    };
    if let Err(error) = fixtures::close(file) {
        let _ = high.unlock();
        return Err(error);
    }
    Ok(Some(Reservation { file: high }))
}

/// The open of the lock file at `path`, for reading and writing, made with mode 0644 when absent and
/// refused where a link stands at the name.
///
/// # Errors
///
/// The open's error.
fn lock_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

impl Reservation {
    /// Starts `command` with the reservation's descriptor left open in the child at the same number:
    /// the child clears the descriptor's close-on-exec flag after its fork and before its exec. The
    /// command is consumed, so no later start reuses the descriptor's number after the value drops.
    /// Every other descriptor the parent holds without close-on-exec reaches the child as well.
    ///
    /// `spawn_holding` returns an error before the spawn when descriptor 0, 1 or 2 of the caller is
    /// closed or close-on-exec, or when the caller ignores `SIGCHLD` or sets `SA_NOCLDWAIT` on it.
    /// The caller passes `command` with an empty list of `pre_exec` closures. Closures registered
    /// on `command` earlier run in the child before the closure `spawn_holding` registers, which
    /// acts on whatever stands on the reservation's number once they have returned: a vacant
    /// number fails the start with `EBADF`, and another file on that number gets its
    /// close-on-exec flag cleared in place of the reservation's. The child starts with `SIGXFSZ`
    /// ignored where the caller ignores it. The child then calls
    /// `execve` on each candidate of the program along the child's `PATH`, so a file the kernel
    /// refuses with `ENOEXEC` fails the start with that error and starts no shell. `environment` tells whether `command`'s
    /// environment was cleared, and `command` holds its program, arguments and environment with
    /// its `arg0` unset; a command that differs in either is refused before the spawn.
    ///
    /// # Errors
    ///
    /// `spawn_holding` returns errors from the pre-spawn checks or from the spawn.
    pub fn spawn_holding(
        &self,
        mut command: Command,
        environment: Environment,
    ) -> io::Result<Child> {
        let fd = self.file.as_raw_fd();
        // SAFETY: the closure runs in the child between fork and exec and calls `fcntl` alone, which is
        // async-signal-safe and allocates nothing. `fd` is the reservation's descriptor, open in the
        // parent for the whole of `spawn` because `self` is borrowed across it, so the child's copy
        // stands at the same number when the closure runs. `reserve_host` keeps the descriptor at 3 or
        // above, and the child's standard-stream setup, which runs before this closure, writes 0, 1 and
        // 2 alone, so it leaves that number as it is. A `pre_exec` closure the caller registered on
        // `command` earlier runs before this one. If `fd` is closed, the first `fcntl` returns -1 and
        // sets `errno` to `EBADF`. If a caller closure reuses `fd`, the flag operations target the
        // replacement descriptor.
        unsafe {
            command.pre_exec(move || {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        super::start::admitted()?;
        exec_last(&mut command, environment)?;
        command.spawn()
    }
}

#[cfg(test)]
#[path = "reservation_tests.rs"]
mod tests;
