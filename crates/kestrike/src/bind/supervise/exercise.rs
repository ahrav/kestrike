//! What the commands of a lab exercise do in a supervised volume's state directory, beside its supervisor
//! and in another process than it: the kill of the supervised child, the note of that kill, which a later
//! command reads, the reading of whether a recorded child runs, and the run of a bind command ahead of a
//! unit's start.
//!
//! Invariants owned by this module:
//!
//! - HELD-TO-THE-RECORD: [`kill`] signals the process a descriptor names and none by a process ID. It
//!   opens the descriptor for the process ID of the record's newest child, and sends nothing unless,
//!   behind that open, the process table shows under that ID the start tick and the command line that the
//!   child's `start` line holds and the descriptor then reads its process as not ended. The descriptor
//!   names one process, whatever its ID names later, and that process ran through both reads, so they
//!   read it and no other. A process that took the ID behind the recorded child's end was started in
//!   another tick, or stands under a command line of its own. A process that ends between the comparison
//!   and the signal takes the signal as an ended process does, or the kernel answers that none is there.
//!   So the signal reaches the recorded child or no process.
//! - ONE-SIGNAL: a call sends one `SIGKILL`, to that one process. The supervisor, the other processes of
//!   its unit and a process group are sent nothing. The supervisor's shell sends no `SIGKILL`
//!   (DESCRIPTOR-ONLY of `shell`); this module is no part of the shell.
//! - NOTE-NAMES-ITS-CHILD: the kill file holds the killed child's volume, incarnation, process ID and the
//!   time of its `start` line beside the two readings of the boot clock around the signal, so a reader
//!   holds the note to a child of the record it reads ([`Killed::names`]). A reset empties the record and
//!   leaves the kill file, and the note of an earlier cycle then names no child of the next.
//! - CLOCK-OF-THE-RECORD: the two readings are the boot clock's, in microseconds, read as the shell reads
//!   the times of its record's lines, so a reader compares them with those times within one boot.
//! - ONE-KILL-AT-A-TIME: the kill file is replaced through the staged rename that the open file's one
//!   writer uses, and a kill takes no lock. Its caller runs one kill at a time over a state directory: of
//!   two at once the later removes the earlier's staging entry, and the earlier's signal is sent with no
//!   note written.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, BufRead, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use super::super::descriptor::{poll, signal};
use super::super::held_directory::HeldDirectory;
use super::super::host::Host;
use super::super::walk::leader_start_tick;
use super::reader::{Run, recorded};
use super::record::replaced;
use super::shell::reading;
use crate::failover::records::VolumeId;
use crate::host::link::Incarnation;
use crate::storage::BootClock;

/// The name of the kill file in the state directory.
pub const KILL_NAME: &str = "kill";
/// The most bytes of a kill file, of a process's command line and of a bind command's first line that this
/// module reads.
const READ_BYTES: u64 = 1 << 16;

/// The note of one kill (NOTE-NAMES-ITS-CHILD, CLOCK-OF-THE-RECORD).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Killed {
    pub volume: VolumeId,
    pub incarnation: Incarnation,
    pub pid: u32,
    /// The time of the child's `start` line in the supervisor's record.
    pub start_us: u64,
    /// The boot clock's reading right ahead of the signal.
    pub before_us: u64,
    /// The boot clock's reading right behind the call that sent it.
    pub after_us: u64,
}

impl Killed {
    /// Whether `run` is the child this note names: its volume, incarnation, process ID and the time of its
    /// `start` line.
    pub fn names(&self, run: &Run) -> bool {
        let start = &run.start;
        (start.volume, start.incarnation) == (self.volume, self.incarnation)
            && (start.pid, start.at_us) == (self.pid, self.start_us)
    }

    /// The note of a kill file's bytes: the file's one line, as [`Display`](fmt::Display) writes it, and
    /// nothing behind its line feed.
    fn read(note: &[u8]) -> Option<Self> {
        let line = std::str::from_utf8(note.strip_suffix(b"\n")?).ok()?;
        let mut words = line.split(' ');
        if words.next()? != "kill" {
            return None;
        }
        let mut value = |key: &str| words.next()?.strip_prefix(key);
        let volume = VolumeId::new(value("volume=")?)?;
        let incarnation = Incarnation::new(value("incarnation=")?.parse().ok()?)?;
        let pid = value("pid=")?.parse().ok()?;
        let start_us = value("start_us=")?.parse().ok()?;
        let before_us = value("before_us=")?.parse().ok()?;
        let after_us = value("after_us=")?.parse().ok()?;
        words.next().is_none().then_some(Self {
            volume,
            incarnation,
            pid,
            start_us,
            before_us,
            after_us,
        })
    }
}

impl fmt::Display for Killed {
    /// The kill file's one line without its line feed, which a caller prints as the kill's report.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (volume, incarnation, pid) = (self.volume.as_str(), self.incarnation.get(), self.pid);
        let (start_us, before_us, after_us) = (self.start_us, self.before_us, self.after_us);
        write!(
            f,
            "kill volume={volume} incarnation={incarnation} pid={pid} start_us={start_us} \
             before_us={before_us} after_us={after_us}"
        )
    }
}

/// Why a kill sent no signal.
#[derive(Debug)]
pub enum Unkilled {
    /// The supervisor's record does not read.
    Record(io::Error),
    /// The record holds no child, or its newest child has ended.
    NoChild,
    /// The newest child's `start` line holds no start tick, so the record names no process to hold.
    Unnamed,
    /// No descriptor of the recorded process ID, or no reading of it.
    Descriptor(io::Error),
    /// No descriptor is held to the record: the process under the recorded ID is not the recorded child,
    /// or has ended (HELD-TO-THE-RECORD).
    Unheld,
    /// The signal was refused.
    Signal(io::Error),
}

impl fmt::Display for Unkilled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Record(error) => write!(f, "the supervisor's record: {error}"),
            Self::NoChild => f.write_str("the supervisor's record shows no child that runs"),
            Self::Unnamed => f.write_str(
                "the newest start of the supervisor's record holds no start tick, so no signal is sent",
            ),
            Self::Descriptor(error) => write!(f, "the recorded child's descriptor: {error}"),
            Self::Unheld => f.write_str(
                "the process under the recorded ID is not the recorded child or has ended, so no signal \
                 is sent",
            ),
            Self::Signal(error) => write!(f, "the signal: {error}"),
        }
    }
}

impl std::error::Error for Unkilled {}

/// Sends `SIGKILL` to the newest child of the supervisor's record in the state directory `state`, through a
/// descriptor held to that child's recorded identity, and writes the kill file (HELD-TO-THE-RECORD,
/// ONE-SIGNAL, NOTE-NAMES-ITS-CHILD, ONE-KILL-AT-A-TIME). It takes no lock and reads beside the running
/// supervisor, which reads the child's end and starts the next child as it does behind every end.
///
/// Behind a signal that was sent it returns the note with the result of the kill file's write: a caller
/// that reads `Ok` has ended the child, whatever the second value holds, and a second kill would reach
/// the supervisor's next child.
///
/// # Errors
///
/// Each [`Unkilled`], with no signal sent.
pub fn kill(state: &Path) -> Result<(Killed, io::Result<()>), Unkilled> {
    let runs = recorded(state).map_err(Unkilled::Record)?;
    let Some(run) = runs.last().filter(|run| run.end.is_none()) else {
        return Err(Unkilled::NoChild);
    };
    let held = held(run)?;
    let mut clock = BootClock::default();
    let before_us = reading(&mut clock, 0);
    signal(&held, libc::SIGKILL).map_err(Unkilled::Signal)?;
    let killed = Killed {
        volume: run.start.volume,
        incarnation: run.start.incarnation,
        pid: run.start.pid,
        start_us: run.start.at_us,
        before_us,
        after_us: reading(&mut clock, before_us),
    };
    let note = format!("{killed}\n");
    let noted = HeldDirectory::open(state)
        .and_then(|state| replaced(&state, OsStr::new(KILL_NAME), note.as_bytes()));
    Ok((killed, noted))
}

/// Whether the child that `run` records runs: the process table shows under its process ID the start tick
/// and the command line that its `start` line holds, and a descriptor of that process reads it as not
/// ended. These are the reads of HELD-TO-THE-RECORD, and no signal is sent. The record holds no mark of a
/// supervisor's start, so a supervisor that ended without its child's `end` line, as at its unit's stop
/// timeout or a loss of power, leaves a child that the record shows with no end; no process stands under
/// that child's identity, and this reads it as one that does not run. A `start` line with no start tick
/// names no process, and a descriptor that does not open reads as a child that does not run.
#[must_use]
pub fn running(run: &Run) -> bool {
    held(run).is_ok()
}

/// A descriptor of the process under the ID that `run` records, held to the identity `run` records
/// (HELD-TO-THE-RECORD).
fn held(run: &Run) -> Result<OwnedFd, Unkilled> {
    let (pid, tick) = (run.start.pid, run.tick.ok_or(Unkilled::Unnamed)?);
    let held = kept_threads::descriptor::of_process(pid).map_err(Unkilled::Descriptor)?;
    let proc = Path::new("/proc");
    let recorded = leader_start_tick(proc, pid) == Some(tick)
        && command_line(proc, pid).is_some_and(|line| line == run.command);
    let [ended] = poll([(Some(held.as_raw_fd()), libc::POLLIN)], Duration::ZERO)
        .map_err(Unkilled::Descriptor)?;
    match recorded && !ended {
        true => Ok(held),
        false => Err(Unkilled::Unheld),
    }
}

/// The command line of the process `pid` under the process table at `proc`, as a `start` line of the
/// supervisor's record holds a child's: its words with one space between two, and each line feed and
/// carriage return of a word as a space. `None` where the entry cannot be read or passes [`READ_BYTES`].
fn command_line(proc: &Path, pid: u32) -> Option<Vec<u8>> {
    let mut line = Host::bytes_of(&proc.join(format!("{pid}/cmdline")), READ_BYTES)?;
    // The table ends each word, the last among them, with a zero byte.
    line.pop_if(|last| *last == 0);
    for byte in &mut line {
        if matches!(byte, 0 | b'\n' | b'\r') {
            *byte = b' ';
        }
    }
    Some(line)
}

/// The note of the kill file in the state directory `state`, and `None` where no kill file stands. It takes
/// no lock and follows no link at the file's name.
///
/// # Errors
///
/// The error of the open, other than for a state directory with no kill file, and of the read;
/// `InvalidData` for a file that holds no note as [`kill`] writes it.
pub fn killed(state: &Path) -> io::Result<Option<Killed>> {
    let file = match HeldDirectory::regular_at(&state.join(KILL_NAME), false) {
        Ok(file) => file,
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut note = Vec::new();
    file.take(READ_BYTES).read_to_end(&mut note)?;
    let unread = || io::Error::new(io::ErrorKind::InvalidData, "the kill file holds no note");
    Killed::read(&note).map(Some).ok_or_else(unread)
}

/// Runs `program` with `words` to its end and returns its exit status and the first line of its standard
/// output, without its line feed and cut at [`READ_BYTES`]: the bind command of a unit's start, whose one
/// line an operator reads beside its status. The caller gives the program by an absolute path, so no
/// search path is read for it; a bare name would be searched for, and this function judges no path. The
/// program takes the caller's environment, working directory and standard error, and the null device as
/// its standard input: the bind runbook runs the bind from its operator's shell, and the caller stands in
/// that shell's place. The rest of its standard output is read and dropped, so the program never waits on
/// its reader. The call has no bound in time and signals nothing: a bind that waits is left as it is, as
/// its runbook states, and the caller's own deadline bounds the call.
///
/// # Errors
///
/// The error of the start; and, behind the program's end, the error of the read of its standard output
/// or of the wait. A read that fails closes the program's standard output and does not end the wait.
pub fn ran(program: &OsStr, words: &[OsString]) -> io::Result<(ExitStatus, Vec<u8>)> {
    let mut command = Command::new(program);
    command
        .args(words)
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let mut child = command.spawn()?;
    let mut line = Vec::new();
    let read = child.stdout.take().map_or(Ok(()), |out| {
        let mut out = io::BufReader::new(out);
        (&mut out).take(READ_BYTES).read_until(b'\n', &mut line)?;
        io::copy(&mut out, &mut io::sink()).map(drop)
    });
    let status = child.wait()?;
    line.pop_if(|last| *last == b'\n');
    read.map(|()| (status, line))
}
