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
//!   child's `start` line holds and the descriptor then reads its process as not ended. From its open on,
//!   the descriptor names one process, whatever its ID names later, so the signal cannot move to another
//!   process. The tick and the command line are read by the process table's path, under that ID: the
//!   process ran through both reads, so they are the held process's where no mount covers that process's
//!   entry of the table, and no further. The caller stands in the PID namespace of the supervisor that
//!   wrote the record, as in its time namespace (CLOCK-OF-THE-RECORD): in another one the recorded ID
//!   need not name the child. Ahead of the open the identity is the agreement of the three, the
//!   process ID, the start tick and the command line: a process that took the ID behind the recorded
//!   child's end, in the same tick and under the same command line, would pass it, and so would one of
//!   another boot, since the record holds no mark of its boot. The command line is compared as the
//!   `start` line holds it, the words with one space between two and each line feed and carriage return
//!   of a word as a space. So the comparison holds for a program whose command line reads as that text:
//!   a child started through an interpreter line, or one that rewrites its arguments to another text,
//!   shows another command line than its `start` line holds, so it is never held, never signalled and
//!   never read as one that runs, and one that rewrites them to words that read as the same text is held
//!   as the child. A process inside an exec shows the table a command line of no bytes, from the
//!   kernel's install of the new program's address space to its layout of that program's arguments,
//!   and a starter's spawn returns inside that span. A recorded child that stands in it at the look is
//!   not shown to be the record's: [`kill`] refuses it as [`Unkilled::Unheld`] and sends nothing,
//!   [`running`] reads it as one that does not run, and a look behind the exec holds it. A process that
//!   ends between the comparison and the signal takes the signal as an ended process does, or the kernel
//!   answers that none is there.
//! - ONE-SIGNAL: a call sends one `SIGKILL`, to that one process. The supervisor, the other processes of
//!   its unit and a process group are sent nothing. The supervisor's shell sends no `SIGKILL`
//!   (DESCRIPTOR-ONLY of `shell`); this module is no part of the shell.
//! - JUDGED-OR-NONE: a caller that judged a child ahead of its kill names that child to [`kill`]
//!   ([`Judged`]): the volume, the incarnation, the process ID and the start tick of its `start` line.
//!   The call then sends its signal only where the record's newest child with no end, as the call reads
//!   it, is that child. Where it is another, as behind the judged child's end and the supervisor's next
//!   start, the call sends nothing, removes no note and ends as [`Unkilled::Another`] with the child it
//!   found. A caller that names none takes the record's newest child whichever it is, as a run by hand
//!   does.
//! - NOTE-NAMES-ITS-CHILD: the kill file holds the killed child's volume, incarnation, process ID and the
//!   time of its `start` line beside the two readings of the boot clock around the signal, so a reader
//!   holds the note to a child of the record it reads ([`Killed::names`]). A reset empties the record and
//!   leaves the kill file: within one boot a later cycle's child has a later start time, so the note
//!   names no child of it.
//! - CLOCK-OF-THE-RECORD: the two readings are the boot clock's, in microseconds, read as the shell reads
//!   the times of its record's lines, so a reader compares them with those times within one boot. They
//!   are taken as the shell takes those times: a reading that the clock refuses is acknowledged and
//!   taken once more, and a clock that refuses that one too leaves the reading at its fallback, each of
//!   the two by itself: 0 for the first reading, and the first reading for the second. So a first
//!   reading of 0 can stand ahead of a second one that was read. The caller stands in the supervisor's
//!   time namespace, or its readings
//!   compare with no time of the record.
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
use super::reader::{Run, newest_run};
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
    /// The boot clock's reading right ahead of the signal, and 0 where the clock refused that reading
    /// twice.
    pub before_us: u64,
    /// The boot clock's reading right behind the call that sent it, and the first reading where the clock
    /// refused this one twice.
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

    /// The note of a kill file's bytes: one line, which the file's last byte, a line feed, ends, of the
    /// words `kill`, `volume=`, `incarnation=`, `pid=`, `start_us=`, `before_us=` and `after_us=` in that
    /// order, one space between two and no word behind them. The volume is a volume's ID and the
    /// incarnation a number above 0. Each number is held to the form its type parses, which takes a `+`
    /// or zeros ahead of its digits, and no further: the reader compares no value with a record or a
    /// clock, and takes a note that [`Display`](fmt::Display) would write otherwise.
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

/// The child that a caller of [`kill`] judged ahead of its kill, by what the child's `start` line in the
/// supervisor's record holds (JUDGED-OR-NONE).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Judged {
    pub volume: VolumeId,
    pub incarnation: Incarnation,
    pub pid: u32,
    /// The clock tick since boot the child's process started in.
    pub tick: u64,
}

impl Judged {
    /// The child that `run` records, and `None` for one whose `start` line holds no start tick: such a line
    /// names no process to hold, and no kill is sent over it.
    #[must_use]
    pub fn of(run: &Run) -> Option<Self> {
        let start = &run.start;
        Some(Self {
            volume: start.volume,
            incarnation: start.incarnation,
            pid: start.pid,
            tick: run.tick?,
        })
    }

    /// The child that four words name, in the order of this type's fields: a volume's ID, an incarnation
    /// above 0, a process ID and a start tick, each number in the form its type parses. `None` where one
    /// of the four is no such word.
    #[must_use]
    pub fn named([volume, incarnation, pid, tick]: [&str; 4]) -> Option<Self> {
        Some(Self {
            volume: VolumeId::new(volume)?,
            incarnation: Incarnation::new(incarnation.parse().ok()?)?,
            pid: pid.parse().ok()?,
            tick: tick.parse().ok()?,
        })
    }

    /// The four words that name this child, as [`Judged::named`] reads them.
    #[must_use]
    pub fn words(&self) -> [String; 4] {
        let (volume, incarnation) = (self.volume.as_str(), self.incarnation.get());
        [
            volume.to_owned(),
            incarnation.to_string(),
            self.pid.to_string(),
            self.tick.to_string(),
        ]
    }
}

/// Why a kill sent no signal.
#[derive(Debug)]
pub enum Unkilled {
    /// The state directory does not open, or the supervisor's record in it does not read, or is a record
    /// that another user than root and the directory's owner owns or that its group or others can write.
    Record(io::Error),
    /// The record holds no child, its newest child has ended, or its last `start` line reads as no child.
    /// It speaks for the record's last 16 MiB, which the reader takes: a child whose `start` line stands
    /// ahead of them is not given, and neither is one whose `start` line is the first line of those
    /// bytes in a longer record, which the reader passes over.
    NoChild,
    /// The caller named the child it judged, and the record's newest child with no end is another one,
    /// which this holds (JUDGED-OR-NONE): the judged child ended, and the supervisor started the next.
    Another(Box<Run>),
    /// The newest child's `start` line holds no start tick, so the record names no process to hold.
    Unnamed,
    /// No descriptor of the recorded process ID, or no reading of it.
    Descriptor(io::Error),
    /// No descriptor is held to the record (HELD-TO-THE-RECORD): the process under the recorded ID is not
    /// the recorded child, or has ended, or its start tick or its command line could not be read, or it
    /// is the recorded child, which runs, with a command line that no longer reads as its `start` line
    /// holds it, or with none yet: a child that is still inside its exec shows a command line of no
    /// bytes, so a kill right behind its start can meet this refusal. The refused call sent nothing. A
    /// call made again reads the record's newest child anew at its own look: that is the refused child
    /// only while no later child has started, and the later call can be refused as well.
    Unheld,
    /// The signal was refused.
    Signal(io::Error),
    /// The kill file that an earlier kill left could not be removed.
    Earlier(io::Error),
}

impl fmt::Display for Unkilled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Record(error) => write!(f, "the supervisor's record: {error}"),
            Self::NoChild => f.write_str("the supervisor's record shows no child that runs"),
            Self::Another(found) => {
                let start = &found.start;
                let (volume, incarnation, pid) =
                    (start.volume.as_str(), start.incarnation.get(), start.pid);
                let tick = found
                    .tick
                    .map_or_else(|| "none".to_owned(), |tick| tick.to_string());
                write!(
                    f,
                    "the newest child of the supervisor's record with no end is another than the judged \
                     one, volume={volume} incarnation={incarnation} pid={pid} started={tick}, so no \
                     signal is sent"
                )
            }
            Self::Unnamed => f.write_str(
                "the newest start of the supervisor's record holds no start tick, so no signal is sent",
            ),
            Self::Descriptor(error) => write!(f, "the recorded child's descriptor: {error}"),
            Self::Unheld => f.write_str(
                "the process under the recorded ID could not be held to the record, so no signal is sent",
            ),
            Self::Signal(error) => write!(f, "the signal: {error}"),
            Self::Earlier(error) => write!(f, "the kill file of an earlier kill: {error}"),
        }
    }
}

impl std::error::Error for Unkilled {}

/// Sends `SIGKILL` to the newest child of the supervisor's record in the state directory `state`, through a
/// descriptor held to that child's recorded identity, and writes the kill file (HELD-TO-THE-RECORD,
/// ONE-SIGNAL, NOTE-NAMES-ITS-CHILD, ONE-KILL-AT-A-TIME). `judged` is the child that the caller judged
/// ahead of the call, and the signal is sent only where the record's newest child with no end is that
/// child; with `None` the call takes that newest child whichever it is (JUDGED-OR-NONE). It takes no lock and reads beside the running
/// supervisor, which reads the child's end and starts the next child as it does behind every end. It
/// holds the state directory once: the record is read and the kill file replaced through that one hold,
/// so the note lands beside the record that was read, whatever the directory's path names by then. The
/// hold freezes no record: the supervisor appends to the record beside the read. The target is the
/// newest child of the record as read once, at the call's start, and the record is one that, at the look
/// behind its open, root or the state directory's owner owns and neither its group nor others can write:
/// another is refused unread. That look reads the opened file's owner and mode, and no more. Behind its
/// refusals of the record and of the process and ahead of the signal, the call removes the kill file
/// through the same hold. A kill that is refused ahead of that removal keeps an earlier kill's note, and
/// so does one refused at the removal ([`Unkilled::Earlier`]); one whose signal the kernel refused
/// ([`Unkilled::Signal`]) has removed it and writes none. Behind a signal that was sent no earlier
/// kill's note stands, so a reader takes no other kill's note for this one's: this kill's note stands
/// where its write was confirmed, and can stand where it was not, since the write installs the file and
/// then syncs the directory.
///
/// Behind a signal that was sent it returns the note with the result of the kill file's write. `Ok` says
/// that the kernel took the `SIGKILL` for the recorded child, whatever the second value holds, and no
/// more: how the child ended is what its `end` line states. It says so for a caller in the PID namespace
/// of the supervisor that wrote the record (HELD-TO-THE-RECORD). Each call that names no child takes the
/// record's newest child anew: a second such call between the first signal and that child's end can
/// signal the same child again, and then replaces the first note's readings. A caller that wants the
/// supervisor's next child
/// waits for that child's `start` line in the record.
///
/// The caller is another process than the record's newest child: behind a signal to itself no note is
/// written and nothing returns. And the caller has the signals that answer a write ignored or handled
/// ahead of the call, as the owner program's entry sets them: where the note's write meets a file size
/// limit, such a signal at its default action ends the caller behind the sent `SIGKILL`. The function
/// changes no signal's disposition.
///
/// # Errors
///
/// Each [`Unkilled`], with no signal sent.
pub fn kill(state: &Path, judged: Option<&Judged>) -> Result<(Killed, io::Result<()>), Unkilled> {
    let named = state;
    let state = HeldDirectory::open(named).map_err(Unkilled::Record)?;
    let newest = newest_run(&state, named).map_err(Unkilled::Record)?;
    let Some(run) = newest.filter(|run| run.end.is_none()) else {
        return Err(Unkilled::NoChild);
    };
    if judged.is_some_and(|judged| Judged::of(&run) != Some(*judged)) {
        return Err(Unkilled::Another(Box::new(run)));
    }
    let held = held(&run)?;
    // A kill under way leaves no earlier kill's note, whatever becomes of its own.
    match state.unlink(OsStr::new(KILL_NAME)) {
        Ok(()) => {}
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(Unkilled::Earlier(error)),
    }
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
    let noted = replaced(&state, OsStr::new(KILL_NAME), note.as_bytes());
    Ok((killed, noted))
}

/// Whether the child that `run` records runs at this look: the process table shows under its process ID
/// the start tick and the command line that its `start` line holds, and a descriptor of that process
/// reads it as not ended. These are the reads of HELD-TO-THE-RECORD, under its bound, and no signal is
/// sent: a process that took the ID behind the child's end reads as the child where it started in the
/// same tick under the same command line, the owner program's in a record that the owner's supervisor
/// wrote, and so does one of another boot. The record holds no mark of a supervisor's start, so a
/// supervisor that ended without its child's `end` line, at its unit's stop timeout or at a loss of
/// power, leaves a child that the record shows with no end; this reads that child as one that does not
/// run unless such a process stands under its ID. A `start` line with no start tick names no process, and
/// a descriptor that does not open reads as a child that does not run. The caller stands in the PID
/// namespace and the time namespace of the supervisor that wrote the record, as the caller of [`kill`]
/// does: in another PID namespace the recorded ID names another process or none, and in a time namespace
/// that shifts the boot clock the start tick under that ID reads otherwise, so there a child that runs
/// reads as one that does not.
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

/// The note of the kill file in the state directory `state`, and `None` where no kill file stands. It
/// holds the directory first, as [`kill`] does, takes no lock and follows no link at the file's name. The
/// file is read whole or refused: one longer than [`READ_BYTES`] holds no note, whatever its first bytes
/// read as.
///
/// # Errors
///
/// The error of the hold of the state directory, `NotFound` for a directory that does not stand among
/// them; the error of the file's open, other than for a state directory with no kill file, and of the
/// read; `InvalidData` for a file longer than [`READ_BYTES`] and for one whose bytes are no note as the
/// reader of a note takes one (`Killed::read`), which holds each field to its form and not to the bytes
/// that [`kill`] writes.
pub fn killed(state: &Path) -> io::Result<Option<Killed>> {
    let state = HeldDirectory::open(state)?;
    let file = match state.regular(OsStr::new(KILL_NAME), false) {
        Ok(file) => file,
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let unread = || io::Error::new(io::ErrorKind::InvalidData, "the kill file holds no note");
    let note = Host::bytes_within(file, READ_BYTES)?.ok_or_else(unread)?;
    Killed::read(&note).map(Some).ok_or_else(unread)
}

/// Runs `program` with `words` to its end and returns its exit status and the first line of its standard
/// output, without its line feed and cut at [`READ_BYTES`]: the bind command of a unit's start, whose
/// first line an operator reads beside its status. The caller gives the program by an absolute path, so no
/// search path is read for it; a bare name would be searched for, and this function judges no path. The
/// program takes the caller's environment, working directory and standard error, and the null device as
/// its standard input: the bind runbook runs the bind from its operator's shell, and the caller stands in
/// that shell's place. The rest of its standard output is read and dropped, so the program never waits on
/// its reader. The call returns once that output has read to its end and the program has ended, so a
/// process that the program started and that keeps the stream holds the call. The call has no bound in
/// time and signals nothing: a bind that waits is left as it is, as its runbook states, and the caller's
/// own deadline bounds the call.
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
