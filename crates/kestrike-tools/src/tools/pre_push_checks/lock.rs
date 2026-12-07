//! An exclusive file lock with a bounded, cancellable wait.
//!
//! An `flock` belongs to the open file description. A descriptor that a child inherits names the same
//! description, so the kernel keeps the lock until every such descriptor is closed, and an unlock
//! through any one of them frees it for all. [`Held::spawn`] starts a child that keeps the descriptor
//! across its `exec`; [`Held::release`] unlocks; dropping [`Held`] closes the tool's descriptor alone.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use crate::ownership::real_uid;

use super::clock::{Clock, Monotonic};
use super::{cancel, shown};

#[cfg(test)]
#[path = "lock_tests.rs"]
mod tests;

/// The longest [`take`] waits for the lock, counted from its first attempt.
pub(super) const LIMIT: Duration = Duration::from_secs(600);

/// The first pause between two attempts; each later pause doubles, up to [`LONGEST_PAUSE`].
const FIRST_PAUSE: Duration = Duration::from_millis(1);
const LONGEST_PAUSE: Duration = Duration::from_millis(50);

#[derive(Debug)]
pub(super) struct Held {
    file: File,
}

impl Held {
    /// `spawn` starts `command` with the lock's descriptor open in the child: the child clears the
    /// descriptor's close-on-exec flag before its `exec`. On Linux the child then runs the program
    /// through the hook of `process::exec_last`: `cleared` tells whether
    /// `command`'s environment was cleared, and `command` holds its program, arguments and
    /// environment with its `arg0` unset. On other systems the standard library starts the program.
    pub(super) fn spawn(&self, mut command: Command, cleared: bool) -> io::Result<Child> {
        let descriptor = self.file.as_raw_fd();
        // SAFETY: the closure runs in the forked child before its `exec`. Another thread of the parent
        // may have held a lock at the fork, so the child may call async-signal-safe functions alone and
        // may neither allocate nor take a lock. The closure calls `fcntl`, which is async-signal-safe,
        // once, and its error path reads `errno` into a value that needs no allocation. `descriptor`
        // is open in the parent for the whole of `spawn`, since `self` is borrowed across it, so the
        // child inherits the open descriptor at the same number.
        unsafe {
            command.pre_exec(move || {
                if libc::fcntl(descriptor, libc::F_SETFD, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        #[cfg(target_os = "linux")]
        {
            use crate::process::{Environment, exec_last};
            let environment = if cleared {
                Environment::Cleared
            } else {
                Environment::Inherited
            };
            exec_last(&mut command, environment)?;
        }
        #[cfg(not(target_os = "linux"))]
        let _ = cleared;
        command.spawn()
    }

    /// A link change after lock acquisition can redirect `path` while the descriptor still refers to
    /// the locked file.
    pub(super) fn names(&self, path: &Path) -> bool {
        match (self.file.metadata(), fs::symlink_metadata(path)) {
            (Ok(held), Ok(found)) => {
                found.is_file() && found.dev() == held.dev() && found.ino() == held.ino()
            }
            _ => false,
        }
    }

    /// The unlock frees the lock for every descriptor of the open file description, including
    /// descriptors inherited through [`Held::spawn`].
    ///
    /// # Errors
    ///
    /// `release` retries `File::unlock` on `Interrupted` and returns any other error.
    pub(super) fn release(self) -> io::Result<()> {
        loop {
            match self.file.unlock() {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                unlocked => return unlocked,
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unheld {
    /// `Cancelled` carries the exit code for the recorded signal.
    Cancelled(u8),
    /// `Unsaid` carries the exit code of the failed `note`.
    Unsaid(u8),
    /// `Refused` names the lock path and reports why `open` rejected the entry or that `waited` reached
    /// the limit.
    Refused(String),
    /// `Fault` carries the path and the system's error of a failed open, status read or attempt.
    Fault(String),
}

/// `take` calls `note` once on the first contended attempt so the caller can report the wait.
pub(super) fn take(path: &Path, note: impl FnOnce() -> Result<(), u8>) -> Result<Held, Unheld> {
    let file = open(path)?;
    let mut clock = Monotonic(Instant::now());
    waited(&file, path, LIMIT, &mut clock, cancel::check, note)?;
    Ok(Held { file })
}

/// `O_NOFOLLOW` fails the open of a link, and `O_NONBLOCK` returns from the open of a FIFO at once.
/// After a successful open, `fstat` on the descriptor decides the entry's kind, owner and mode.
/// After a failed open, `open` returns [`Unheld::Refused`] if `lstat` identifies a nonregular entry; otherwise, it reports the original open error as [`Unheld::Fault`].
fn open(path: &Path) -> Result<File, Unheld> {
    let fault = |error: &io::Error| Unheld::Fault(format!("{}: {error}", shown(path)));
    let opened = OpenOptions::new()
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let other = || Unheld::Refused(format!("the lock {} is no regular file", shown(path)));
    let file = match opened {
        Ok(file) => file,
        Err(error) => {
            return Err(match fs::symlink_metadata(path) {
                Ok(found) if found.is_symlink() => {
                    Unheld::Refused(format!("the lock {} is a link", shown(path)))
                }
                Ok(found) if !found.is_file() => other(),
                _ => fault(&error),
            });
        }
    };
    let file = if file.as_raw_fd() < 3 {
        file.try_clone().map_err(|error| fault(&error))?
    } else {
        file
    };
    let found = file.metadata().map_err(|error| fault(&error))?;
    if !found.is_file() {
        return Err(other());
    }
    match exposed(found.uid(), found.mode(), real_uid()) {
        Some(state) => Err(Unheld::Refused(format!("the lock {} {state}", shown(path)))),
        None => Ok(file),
    }
}

fn exposed(owner: u32, mode: u32, user: u32) -> Option<&'static str> {
    if owner != user {
        Some(
            "is owned by another user; remove it with no push of this checkout running, nor of \
             another checkout that builds into its directory, and with no process of an earlier \
             push holding it, and the next push makes it",
        )
    } else {
        (mode & 0o077 != 0).then_some(
            "is open to its group or to other users; clear those bits of its mode, which keeps \
             the file that a waiting push has open",
        )
    }
}

/// `waited` caps each requested pause at `limit.saturating_sub(clock.elapsed())`. Once that is zero,
/// `waited` makes one more attempt before it refuses: `note` or a pause can outlast the remaining time
/// while the holder releases the lock.
fn waited(
    file: &File,
    path: &Path,
    limit: Duration,
    clock: &mut impl Clock,
    cancelled: impl Fn() -> Result<(), u8>,
    note: impl FnOnce() -> Result<(), u8>,
) -> Result<(), Unheld> {
    let mut note = Some(note);
    let mut pause = FIRST_PAUSE;
    loop {
        let last = clock.elapsed() >= limit;
        match attempt(file) {
            Ok(true) => return cancelled().map_err(Unheld::Cancelled),
            Ok(false) => {}
            Err(error) => return Err(Unheld::Fault(format!("{}: {error}", shown(path)))),
        }
        cancelled().map_err(Unheld::Cancelled)?;
        if last {
            return Err(Unheld::Refused(format!(
                "another push held the lock {} for {} seconds",
                shown(path),
                limit.as_secs()
            )));
        }
        if let Some(note) = note.take() {
            let said = note();
            cancelled().map_err(Unheld::Cancelled)?;
            said.map_err(Unheld::Unsaid)?;
        }
        let rest = limit.saturating_sub(clock.elapsed());
        if !rest.is_zero() {
            clock.pause(pause.min(rest));
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
    }
}

pub(super) fn attempt(file: &File) -> io::Result<bool> {
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(true),
            Err(TryLockError::WouldBlock) => return Ok(false),
            Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}
