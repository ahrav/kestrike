//! One child of the supervisor's shell: its launch, the hook that runs in the forked child ahead of its
//! exec, the read of the image it runs, and what the shell holds of the child until it has read its end.
//!
//! Invariants owned by this module:
//!
//! - DESCRIPTOR-OR-NO-CHILD: a launch ends in one of three ways, which its caller tells apart
//!   ([`Launch`]). It started a child and holds the process descriptor that `kept_threads::descriptor`
//!   opened for it, behind that module's wait and parent check; it
//!   made no child; or it made a child and holds no descriptor of it. Only the first is a child the shell
//!   supervises: every wait and every signal of the shell goes through that descriptor. The module's checks
//!   of `/proc` do not depend on the child and run ahead of the spawn, so a `/proc` that cannot pass them
//!   makes no child.
//! - ORPHAN-ENDS: the hook gives `SIGTERM` its default action in the child and takes it out of the child's
//!   mask, whatever action and mask the starter handed down, so that the forwarded stop and the signal below
//!   reach a child that has not chosen otherwise, and a signal that arrives ahead of the exec ends the
//!   child. It then asks the kernel to send the child `SIGTERM` when the thread that started it
//!   ends, and ends the child with `_exit` where it reads another parent than the process that started it,
//!   so a child whose supervisor died ahead of the request executes nothing. The request is tied to the
//!   starting thread, which is why a supervisor starts its children from the thread it runs on to its end.
//!   The kernel keeps the request across an exec and clears it at the exec of a program that is set-user-ID
//!   or set-group-ID or has file capabilities, and at a change of the child's effective or file system user
//!   or group ID: the child of a caller that names such a program takes no signal at its starter's end.
//!   `SIGTERM` is a lab owner's stop request: an owner that outlives its supervisor takes its teardown.
//! - OUTPUT-NEVER-BLOCKS-THE-SHELL: the read end of the child's standard output is set nonblocking ahead of
//!   the spawn, so a failure of that call makes no child, and no read of the shell waits for the child. The
//!   status pipe is made with neither end waiting (`frames`).
//! - STATUS-END-TO-THE-CHILD: a launch makes the child's status pipe, gives the caller the number of its
//!   write end for the child's command line, and has the hook leave that one number open across the exec.
//!   Both ends are made close-on-exec, as each descriptor the shell opens is, so a child takes the write
//!   end and no other descriptor of its supervisor: its table holds its three standard streams and that
//!   end. The shell's
//!   own copy of the write end closes behind the spawn, made or failed, so the read end reads closed once
//!   the child and every process it gave the end to have ended.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, PipeReader, Read};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

use sha2::{Digest, Sha256};

use super::super::held_directory::HeldDirectory;
use super::super::host::Host;
use super::super::tool::nonblocking;
use super::frames::{self, Next};
use crate::failover::report::{Ended, Phase, Withdrawal};
use crate::host::link::{Incarnation, LinkError, Status};
use crate::host::supervise::{SPACED_NAME, SPACED_WORDS};

/// The status a forked child that reads another parent than its starter ends with, ahead of its exec.
const ORPHANED: libc::c_int = 127;

/// The longest line of a child's standard output the shell takes, in bytes, without its line feed: the bound
/// of the handoff in front of an owner's standard output.
pub(super) const LINE_BYTES: usize = 4096;

/// A case's hold of the next read of a child's image.
#[cfg(test)]
#[derive(Debug)]
pub(super) struct Hold {
    /// The read end of a pipe that the case puts here. The next read of a child's image takes it and waits
    /// for the stream's end, which comes when the case closes its own end.
    pub(super) end: Option<PipeReader>,
    /// The process ID that the read which took the end was given.
    pub(super) taker: Option<u32>,
}

/// The hold of the calling process's cases.
#[cfg(test)]
pub(super) static HELD: std::sync::Mutex<Hold> = std::sync::Mutex::new(Hold {
    end: None,
    taker: None,
});

/// A child the shell started and supervises.
#[derive(Debug)]
pub(super) struct Child {
    /// The incarnation the core's start carried.
    pub(super) incarnation: Incarnation,
    /// The exit label the core's start carried, which an exit code that names none of its own keeps.
    pub(super) carried: Option<Ended>,
    /// The process ID the spawn returned, for the record's `start` line and the read of the child's image.
    pub(super) pid: u32,
    /// The monotonic clock's reading right behind the spawn's return, from which the shell counts its wait
    /// for the digest of this child's image.
    pub(super) spawned: Instant,
    /// The process descriptor every wait and signal of the shell goes through.
    pub(super) descriptor: OwnedFd,
    /// The read end of the child's standard output, until its end of file or a failed read.
    pub(super) out: Option<PipeReader>,
    /// The read end of the child's status pipe, until it reads closed.
    statuses: Option<PipeReader>,
    /// The words of the child's command line, behind the program's name.
    pub(super) words: Vec<OsString>,
    /// The phase of the newest status the shell took from the child.
    pub(super) phase: Option<Phase>,
    /// `reports_late` of the last entry that `Agent::own_entry` returned for a status of this child.
    pub(super) reports_late: Option<u32>,
    /// The withdrawal label of the child's last `status` line of the record, and `None` for a line that
    /// carried none.
    pub(super) withdrawal: Option<Withdrawal>,
    /// That newest status, where the volume's cell refused it when it came: a status the cell took is in
    /// the cell, and an earlier one is not kept behind a later one.
    pub(super) unpublished: Option<Box<Status>>,
    pub(super) versioned: bool,
    /// The part of a line of standard output read so far.
    line: Lines,
}

/// How a launch ended (DESCRIPTOR-OR-NO-CHILD).
#[derive(Debug)]
pub(super) enum Launch {
    Started(Child),
    /// No child was made: the pipe, its flag, the checks of `/proc` or the spawn failed.
    None(io::Error),
    /// A child was made and the shell holds no descriptor of it.
    Partial {
        pid: u32,
        error: io::Error,
    },
}

/// Starts `program` as the child of `incarnation`, whose start carried `carried`, with the words that
/// `words` gives for the number of the status pipe's write end (DESCRIPTOR-OR-NO-CHILD, ORPHAN-ENDS,
/// OUTPUT-NEVER-BLOCKS-THE-SHELL, STATUS-END-TO-THE-CHILD). The child's standard input is the null device
/// and its standard error the caller's own.
pub(super) fn launch(
    program: &Path,
    words: &dyn Fn(RawFd) -> Vec<OsString>,
    (incarnation, spaced): (Incarnation, bool),
    carried: Option<Ended>,
) -> Launch {
    let piped = io::pipe().and_then(|(out, theirs)| {
        nonblocking(out.as_raw_fd())?;
        Ok((out, theirs, frames::pipe()?))
    });
    let (out, theirs, (statuses, status)) = match piped {
        Ok(piped) => piped,
        Err(error) => return Launch::None(error),
    };
    // The checks of `/proc` do not depend on the child, so a `/proc` that cannot pass them makes no child.
    let proc = match kept_threads::descriptor::check_proc() {
        Ok(proc) => proc,
        Err(error) => return Launch::None(error),
    };
    let number = status.as_raw_fd();
    let words = words(number);
    let mut command = Command::new(program);
    command.args(&words).stdin(Stdio::null()).stdout(theirs);
    command.env(SPACED_NAME, SPACED_WORDS[usize::from(!spaced)]);
    let starter = std::process::id();
    let term = crate::net::serving::only(libc::SIGTERM);
    // A control plants a launch whose hook leaves the request out.
    #[cfg(test)]
    let asks = super::shell::PLANT.get() != Some(super::shell::Plant::AsksNoSignal);
    #[cfg(not(test))]
    let asks = true;
    // SAFETY: the hook runs in the forked child ahead of its exec and makes six calls, `signal`,
    // `sigprocmask`, `prctl`, `getppid`, `_exit` and `fcntl`, each of which is async-signal-safe and touches
    // no memory of the parent's image beyond a read of `term`, a signal set the closure owns, and of `asks`
    // and `number`, a flag and a descriptor's number it owns. It allocates nothing and takes no lock.
    unsafe {
        command
            .pre_exec(move || orphan_ends(starter, &term, asks).and_then(|()| kept_open(number)));
    }
    let spawned = command.spawn();
    let at = Instant::now();
    drop(status);
    let pid = match spawned {
        Ok(child) => child.id(),
        Err(error) => return Launch::None(error),
    };
    match proc.of_child(pid) {
        Ok(descriptor) => Launch::Started(Child {
            incarnation,
            carried,
            pid,
            spawned: at,
            descriptor,
            out: Some(out),
            statuses: Some(statuses),
            words,
            phase: None,
            reports_late: None,
            withdrawal: None,
            unpublished: None,
            versioned: false,
            line: Lines::default(),
        }),
        Err(error) => Launch::Partial { pid, error },
    }
}

/// Leaves the descriptor `number` open across the exec of the forked child that calls it
/// (STATUS-END-TO-THE-CHILD).
///
/// # Errors
///
/// The `fcntl` error, which the spawn reports as its own.
fn kept_open(number: RawFd) -> io::Result<()> {
    // SAFETY: `fcntl` with `F_SETFD` takes its arguments by value and clears the close-on-exec flag of the
    // calling process's own descriptor.
    match unsafe { libc::fcntl(number, libc::F_SETFD, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The hook of a forked child ahead of its exec (ORPHAN-ENDS): gives `SIGTERM` its default action and takes
/// it out of the mask by `term`, a set that holds that signal alone, asks for `SIGTERM` at the end of the
/// thread that started the child, then ends the child where its parent is no longer `starter`. `asks` is
/// true in every launch but a control's, whose hook makes no request.
///
/// # Errors
///
/// The error of `signal`, `sigprocmask` or `prctl`, which the spawn reports as its own.
fn orphan_ends(starter: u32, term: &libc::sigset_t, asks: bool) -> io::Result<()> {
    // SAFETY: `signal` takes its arguments by value, and `sigprocmask` reads `term`, which outlives the call,
    // and writes no earlier mask through its null third argument. Both change the calling process's own
    // state for `SIGTERM` alone.
    let reset = unsafe {
        libc::signal(libc::SIGTERM, libc::SIG_DFL) != libc::SIG_ERR
            && libc::sigprocmask(libc::SIG_UNBLOCK, term, std::ptr::null_mut()) == 0
    };
    if !reset {
        return Err(io::Error::last_os_error());
    }
    let none: libc::c_ulong = 0;
    // SAFETY: this `prctl` option takes integer arguments and changes the calling process's own state.
    let refused = asks
        && unsafe {
            libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGTERM as libc::c_ulong,
                none,
                none,
                none,
            )
        } != 0;
    if refused {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `getppid` takes no argument and returns the caller's parent as the kernel reads it.
    if unsafe { libc::getppid() }.cast_unsigned() != starter {
        // SAFETY: the calling process is a forked child whose starter has ended. `_exit` ends it in the
        // kernel, with none of the parent image's destructors or exit handlers run.
        unsafe { libc::_exit(ORPHANED) }
    }
    Ok(())
}

/// The SHA-256 of the bytes that `file` holds from its offset to its end, read in one pass: the digest of a
/// file's bytes, with no era of a build beside it. `None` where a read fails.
fn sha256(file: File) -> Option<[u8; 32]> {
    let mut hash = Sha256::new();
    Host::drain(file, |chunk| hash.update(chunk)).ok()?;
    Some(hash.finalize().into())
}

/// The SHA-256 of the regular file at `path`, for a reader that names a file by its path, as the lab word
/// `launch` names the file at the path the kernel gives for its executable. The entry is pinned with no
/// open for data and with no final link followed, the file's type is read on the pin, and only that same
/// regular file is opened for the one pass, as the record's reader opens the record
/// (`HeldDirectory::regular_at`): a device, a FIFO, a socket, a directory or a link at the path is opened
/// for no data, so no driver's open runs for it. `None` where no entry stands at the path, where the entry
/// is no regular file, where the caller may not read it, and where a read of it fails.
pub fn file_sha256(path: &Path) -> Option<[u8; 32]> {
    HeldDirectory::regular_at(path, false).ok().and_then(sha256)
}

/// The SHA-256 of the bytes read from the file that the process `pid` executes when this call opens it:
/// the kernel's link of the process, `/proc/<pid>/exe`, opened once and read in one pass. The link names
/// the file the process executes at that open, an interpreter for a script, whatever the path of a
/// program names by then. For a child whose spawn has returned that is the file the kernel executed for
/// the spawn only where the started program has not replaced itself by a further exec ahead of the open:
/// the digest is of the image the process ran at the open, and no witness of the spawn's own exec. Where
/// the program has replaced itself by then, once or more than once, the digest is of the image the
/// process ran at the open. An exec or an end of the process behind the open changes nothing of the
/// pass, which reads the file that open reached: a child that ends behind the open gives its digest all
/// the same. The digest is of the bytes the pass read: bytes of that file that another hand changes
/// behind the open are not excluded. The kernel executes regular files alone, so the open of the link for
/// data reaches no device, and the file's type is read through the descriptor all the same
/// (`Host::regular`). `None` where the link does not open as a regular file or a read of it fails: for a
/// process that has ended ahead of the open, and for an executable the caller's user may not read.
///
/// The open, the read of the file's type and the pass can each wait on the file's storage with no bound,
/// so the shell calls this on its reader's thread and never on the thread of its loop (IMAGE-OFF-LOOP of
/// `shell`). The process ID names the shell's child while the shell holds that child unreaped, which it
/// does for as long as it waits for this call's answer.
pub(super) fn image(pid: u32) -> Option<[u8; 32]> {
    #[cfg(test)]
    {
        let held = {
            let mut hold = HELD.lock().expect("the cases' hold");
            let end = hold.end.take();
            if end.is_some() {
                hold.taker = Some(pid);
            }
            end
        };
        // `read_to_end` returns at the stream's end, and reads again behind a read that a signal
        // interrupted.
        if let Some(mut held) = held {
            let _ = held.read_to_end(&mut Vec::new());
        }
    }
    let link = format!("/proc/{pid}/exe");
    Host::regular(Path::new(&link)).ok().and_then(sha256)
}

impl Child {
    /// Reads what the child's standard output holds, without a wait, and passes each whole line to `each`,
    /// without its line feed. An end of file or a failed read closes the stream; a read that would block
    /// leaves it open. `reads` bounds the reads of one call, so a writer that never stops cannot hold the
    /// shell here. Returns whether that count ended the call with the stream still open, so that bytes may
    /// stand unread behind it.
    pub(super) fn lines(&mut self, reads: usize, mut each: impl FnMut(&[u8])) -> bool {
        let mut chunk = [0; LINE_BYTES];
        for _ in 0..reads {
            let Some(out) = self.out.as_mut() else {
                return false;
            };
            match out.read(&mut chunk) {
                Ok(0) => self.out = None,
                Ok(count) => self.line.take(&chunk[..count], &mut each),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return false,
                Err(_) => self.out = None,
            }
        }
        self.out.is_some()
    }

    /// The read end of the status pipe, while it is open, for the shell's `poll`.
    pub(super) fn statuses(&self) -> Option<RawFd> {
        self.statuses.as_ref().map(AsRawFd::as_raw_fd)
    }

    /// Reads the next frame of the child's status pipe, without a wait: the status it holds or the refusal
    /// of the frame, and `None` where the pipe holds no frame now. A pipe that reads closed is dropped.
    pub(super) fn frame(&mut self) -> Option<Result<Box<Status>, LinkError>> {
        match frames::next(self.statuses.as_mut()?) {
            Next::Frame(frame) => Some(frame),
            Next::Empty => None,
            Next::Closed => {
                self.statuses = None;
                None
            }
        }
    }
}

/// The lines of a byte stream. A line longer than [`LINE_BYTES`] is cut there: the bytes past the bound,
/// up to its line feed, are dropped. The part behind the stream's last line feed is no line.
#[derive(Debug, Default)]
struct Lines {
    held: Vec<u8>,
}

impl Lines {
    fn take(&mut self, bytes: &[u8], each: &mut impl FnMut(&[u8])) {
        for byte in bytes {
            match byte {
                b'\n' => {
                    each(&self.held);
                    self.held.clear();
                }
                byte if self.held.len() < LINE_BYTES => self.held.push(*byte),
                _ => {}
            }
        }
    }
}
