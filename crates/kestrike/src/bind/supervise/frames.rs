//! The two pipes between an owner and its supervisor. On the status pipe each status the owner's relay takes
//! from its link's cell travels as one status message of the link codec (`host::link`), one frame a write,
//! from the child's end to the parent's, and a status that a later one replaced in that cell ahead of the
//! relay's take is not written. On the inbox pipe each message the supervisor's agent gave back for the
//! child travels the other way, as one inbound message of the same codec, one frame a write, and the child's
//! relay puts it into its link's inbox. The supervisor's side is [`pipe`], [`next`], [`stated`] and [`send`]; the
//! child's is [`Ends`], [`write`], [`relay`] and [`finish`].
//!
//! Invariants owned by this module:
//!
//! - ONE-FRAME-A-WRITE: each pipe is in packet mode and neither end waits. A frame is one `write` of a
//!   message's length, which the pipe takes whole or refuses, and one `read` returns one frame, whatever
//!   the frames around it hold: a frame that is cut short or too long is one refused frame, and the next read
//!   starts at the next frame.
//! - LINK-CODEC-ONLY: a frame is read by the link's decoder, which refuses a link version it does not read
//!   before it reads a field, a length that is not its message's and a byte outside its encoding. This module
//!   adds the refusal of a message of the other direction, a message that is no status on the status pipe
//!   and a status on the inbox pipe, and no layout of its own.
//! - WRITE-END-BY-NUMBER: the supervisor leaves the status pipe's write end open across its child's exec
//!   under the number it has in the supervisor, names that number on the child's command line and closes its
//!   own copy behind the spawn. The child takes a descriptor of its own on that end ([`sink`]) once the number
//!   reads as the write end of a pipe that neither waits nor splits a write, and marks the number
//!   close-on-exec, so the pipe ends with the child.
//! - READ-END-BY-NUMBER: the inbox pipe is handed over by the same rule with the ends' roles turned. The
//!   supervisor leaves the read end open across the exec under its number, names that number in the
//!   variable [`INBOX_NAME`] of the child's environment and closes its own copy of that end behind the
//!   spawn; it keeps the write end, which is close-on-exec, for as long as it holds the child. The number
//!   is no word of the command line, so that a child of a build that knows no inbox pipe is given no word it
//!   turns down: it passes the variable and the descriptor by and runs as it did. The child takes a
//!   descriptor of its own on the read end ([`Ends::taken`]) once the number reads as the read end of a pipe
//!   that does not wait, and marks the number close-on-exec. The kernel keeps packet mode on a pipe's write
//!   end alone, so the child's check reads none, and a descriptor's kind, its direction and its flags say
//!   nothing of where it came from: a frame's bounds rest on the supervisor's end, which this module made,
//!   and a fresh pair of pipes with one writer of packets on the inbox pipe is the starter's duty, which no
//!   check of the child shows. The child holds the two numbers to two pipes: an inbox descriptor that names
//!   the status pipe is refused. An inlet is made by that checked take alone. A
//!   child that is named a status pipe and no inbox pipe was
//!   started by a supervisor of a build that hands on no message: it relays its statuses and reads no
//!   inbox pipe. An inbox pipe with no status pipe, and a number that is no read end of such a pipe, are a
//!   fault of the starter and refuse the start. So the pipe is one incarnation's: what the supervisor wrote
//!   to it is gone with it, and a successor reads a pipe of its own that holds nothing of its
//!   predecessor's.
//! - INBOX-IN-ORDER: the relay reads the inbox pipe in its own turn, [`HEARD`] frames at the most, and the
//!   owner's thread reads nothing of it: that thread's turn costs the one load of its inbox's flag
//!   (OCCUPANCY-FLAG of `host::link`), and a child that is sent nothing costs its relay one read that finds
//!   the pipe empty. A message the inbox refused is kept, the one message the relay holds, and offered again
//!   at the relay's next turn ahead of every later frame, which stays in the pipe meanwhile: the inbox takes
//!   the messages in the order the supervisor wrote them, so an older nomination never follows a newer one,
//!   and a full inbox loses no nomination the pipe took. A nomination whose `until_us` the child's boot
//!   clock has reached is dropped at its offer, the first and each later one, as the supervisor's shell
//!   drops one that its own boot clock has reached ahead of its write. Each side reads `CLOCK_BOOTTIME`
//!   through a `storage::BootClock` of its own process: the supervisor's agent mints `until_us` from the
//!   shell's reading, the child's relay compares it with its own, and the standby's wait with its witness
//!   clock, which its process gives from the same clock. The three read one clock: each process refuses to
//!   run outside the host's initial time namespace ahead of its first reading (ONE-TIME-NAMESPACE of
//!   `host::time_namespace`), a child by a reading of its own thread's namespace, so a child that was
//!   started into another time namespace ends at its own check and reads no nomination, and the relay's
//!   thread starts behind its process's check.
//! - REFUSALS-COUNTED: a frame of the inbox pipe that the reader refuses, as one that is cut short, too long,
//!   of a link version the decoder does not read or no inbound message, is dropped and counted, and ends
//!   nothing. A message that reaches a process whose owners hold no inbox, the owners of several ranges, is
//!   counted the same way; a nomination that ran out is dropped ahead of the count and is no refusal. The
//!   count is the process's own, since its start, whatever the phase or the range of an owner: no status
//!   and no report states it, and no owner of a range states another's. The relay says it to its caller,
//!   which writes the line to the process's standard error: once at the first refusal, once each time the
//!   count has doubled, and once at the relay's end where the count is above 0 ([`Refused`]).
//! - LAST-FRAMES-BEHIND-THE-RELAY: the relay ends when its publisher drops the sender it holds, and takes
//!   nothing behind that. Each status the cell holds then, and a final status the publisher kept out of the
//!   cell, are written behind the relay's join ([`finish`]), so a run's last status rests on no ordering
//!   between the publisher's thread and the relay's.
//!
//! Packet mode needs Linux 3.4 or later (`pipe2` with `O_DIRECT`).

use std::convert::Infallible;
use std::fmt;
use std::fs::File;
use std::io::{self, PipeReader, Read, Write};
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::host::duties::STATUS_US;
use crate::host::gone::Named;
use crate::host::link::{
    self, Inbound, Inbox, Link, LinkError, Message, STATUS_LEN, STATUS_MOST, Status, StatusCell,
};
use crate::host::turns::reading;
use crate::storage::BootClock;

/// How often the relay looks at the cell it reads.
const RELAY: Duration = Duration::from_millis(10);
/// The frames of its inbox pipe the relay reads in one turn, a held message's offer among them
/// (INBOX-IN-ORDER).
pub const HEARD: usize = 4;
/// The name of the variable in which a supervisor gives its child the number of its inbox pipe's read end
/// (READ-END-BY-NUMBER).
pub const INBOX_NAME: &str = "KESTRIKE_OWNER_INBOX_FD";
/// The flags of a pipe's two ends beside their direction: neither end waits, and a write is a packet.
const PACKETS: libc::c_int = libc::O_DIRECT | libc::O_NONBLOCK;

// A pipe takes a write of at most `PIPE_BUF` bytes whole or not at all, and a status is the longest message.
const _: () = assert!(STATUS_LEN <= STATUS_MOST && STATUS_MOST <= libc::PIPE_BUF);

/// The two ends of a new pipe of this module, the read end first. For a status pipe they are the
/// supervisor's read end and the end its child writes to; for an inbox pipe the end its child reads and the
/// supervisor's write end. Both are close-on-exec (ONE-FRAME-A-WRITE).
///
/// # Errors
///
/// The `pipe2` error, `EINVAL` on a kernel without packet mode among them.
pub fn pipe() -> io::Result<(PipeReader, OwnedFd)> {
    let mut ends: [libc::c_int; 2] = [-1; 2];
    // SAFETY: `ends` is storage for the two descriptor numbers `pipe2` writes, and it outlives the call.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | PACKETS) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `pipe2` returned 0, so the two numbers are new descriptors of this process that no other value
    // owns: the read end and the write end of the new pipe.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    Ok((PipeReader::from(read), write))
}

/// A descriptor of the calling process on the write end of the status pipe that its starter left open for
/// it as descriptor `number` (WRITE-END-BY-NUMBER).
///
/// # Errors
///
/// `InvalidInput` for a number of a standard stream and for a descriptor that is no write end of a pipe in
/// packet mode that does not wait; the error of a refused call otherwise, `EBADF` for a number that names
/// no open descriptor among them.
pub fn sink(number: RawFd) -> io::Result<File> {
    const REFUSED: [&str; 2] = [
        "a status descriptor stands above the standard streams",
        "the status descriptor is no write end of a pipe in packet mode that does not wait",
    ];
    end(number, (libc::O_WRONLY, PACKETS), REFUSED).map(File::from)
}

/// A descriptor of the calling process on the end of a pipe of this module that its starter left open for it
/// as descriptor `number`, where that end's access mode is `access` and its status flags hold `flags`, with
/// the number marked close-on-exec behind the checks (WRITE-END-BY-NUMBER, READ-END-BY-NUMBER). `refused`
/// says a number of a standard stream and a descriptor that is no such end.
fn end(
    number: RawFd,
    (access, held): (libc::c_int, libc::c_int),
    refused: [&str; 2],
) -> io::Result<OwnedFd> {
    let refuse = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what.to_owned());
    if number <= libc::STDERR_FILENO {
        return Err(refuse(refused[0]));
    }
    // SAFETY: `fcntl` with `F_DUPFD_CLOEXEC` takes its arguments by value and reads no memory of the caller:
    // it answers with a new descriptor of the calling process, or with -1.
    let own = unsafe { libc::fcntl(number, libc::F_DUPFD_CLOEXEC, number) };
    if own < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `own` is the descriptor the call above made, which no other value owns.
    let pipe = File::from(unsafe { OwnedFd::from_raw_fd(own) });
    // SAFETY: `fcntl` with `F_GETFL` takes its arguments by value and reads the descriptor's status flags.
    let flags = unsafe { libc::fcntl(own, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let accessed = flags & libc::O_ACCMODE == access;
    if !pipe.metadata()?.file_type().is_fifo() || !accessed || flags & held != held {
        return Err(refuse(refused[1]));
    }
    // SAFETY: `fcntl` with `F_SETFD` takes its arguments by value and sets one flag of the calling process's
    // own descriptor `number`, which the checks above read as the starter's end.
    if unsafe { libc::fcntl(number, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(OwnedFd::from(pipe))
}

/// The child's end of its inbox pipe (READ-END-BY-NUMBER), with the count of the frames and messages its
/// process turned down since its start (REFUSALS-COUNTED). The relay reads through it, and it is made by the
/// checked take of a start's ends alone ([`Ends::taken`]).
#[derive(Debug)]
pub struct Inlet {
    pipe: File,
    refused: AtomicU64,
}

/// Why a start's pipe ends were not taken ([`Ends::taken`]).
#[derive(Debug)]
pub enum Untaken {
    /// The number the command line names is no write end of a status pipe.
    Status(io::Error),
    /// The text the environment names is no number of a read end of an inbox pipe.
    Inbox(io::Error),
    /// The environment names an inbox pipe and the command line no status pipe.
    InboxAlone,
}

impl std::fmt::Display for Untaken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status(refused) => write!(f, "the status descriptor is refused: {refused}"),
            Self::Inbox(refused) => {
                write!(
                    f,
                    "the inbox descriptor of {INBOX_NAME} is refused: {refused}"
                )
            }
            Self::InboxAlone => write!(
                f,
                "the inbox descriptor of {INBOX_NAME} is refused: the command line names no status descriptor \
                 beside it"
            ),
        }
    }
}

/// The ends of its supervisor's pipes that a supervised process holds: the write end of its status pipe and,
/// where its supervisor made one, its end of its inbox pipe. There is no inlet without a status pipe.
#[derive(Debug)]
pub struct Ends {
    /// The write end of the status pipe (WRITE-END-BY-NUMBER).
    pub statuses: File,
    /// The process's end of its inbox pipe, and `None` under a supervisor that named none: one of a build
    /// that hands on no message (READ-END-BY-NUMBER).
    pub inlet: Option<Inlet>,
}

impl Ends {
    /// The ends of a process whose command line named the status descriptor `status` and whose environment
    /// held `inbox` under [`INBOX_NAME`], each where it did (WRITE-END-BY-NUMBER, READ-END-BY-NUMBER).
    /// `None` for a process that was named neither: one that no supervisor started.
    ///
    /// # Errors
    ///
    /// [`Untaken::Status`] with the refusal of [`sink`]; [`Untaken::Inbox`] for a text that is no number of
    /// a descriptor's type, a number of a standard stream, a descriptor that is no read end of a pipe that
    /// does not wait, a descriptor on the status pipe itself, and a refused call, `EBADF` for a number that
    /// names no open descriptor among them; and [`Untaken::InboxAlone`] for an inbox descriptor with no
    /// status descriptor.
    pub fn taken(
        status: Option<RawFd>,
        inbox: Option<&std::ffi::OsStr>,
    ) -> Result<Option<Self>, Untaken> {
        let Some(status) = status else {
            return match inbox {
                Some(_) => Err(Untaken::InboxAlone),
                None => Ok(None),
            };
        };
        let statuses = sink(status).map_err(Untaken::Status)?;
        let numbered = |text: &std::ffi::OsStr| {
            let number = text.to_str().and_then(|text| text.parse::<RawFd>().ok());
            let unread = || {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{text:?} is no descriptor's number"),
                )
            };
            number.ok_or_else(unread).and_then(Inlet::taken)
        };
        let inlet = inbox.map(numbered).transpose().map_err(Untaken::Inbox)?;
        // The two numbers name two pipes: a relay that read its own status pipe would take each status it
        // wrote as a refused frame.
        let pipes = |inlet: &Inlet| Ok((identity(&statuses)?, identity(&inlet.pipe)?));
        let named = (inlet.as_ref().map(pipes).transpose()).map_err(Untaken::Inbox)?;
        if named.is_some_and(|(status, inbox)| status == inbox) {
            let one = "the inbox descriptor names the status pipe";
            return Err(Untaken::Inbox(io::Error::new(
                io::ErrorKind::InvalidInput,
                one,
            )));
        }
        Ok(Some(Self { statuses, inlet }))
    }
}

/// The device and the inode of the open file `pipe` stands on: for a pipe, which pipe it is.
fn identity(pipe: &File) -> io::Result<(u64, u64)> {
    let metadata = pipe.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

impl Inlet {
    /// A descriptor of the calling process on the read end of the inbox pipe that its starter left open for
    /// it as descriptor `number` (READ-END-BY-NUMBER). The kernel keeps a pipe's packet mode on its write
    /// end alone, so the read end is held to its kind, its direction and the flag that does not wait.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a number of a standard stream and for a descriptor that is no read end of a pipe
    /// that does not wait; the error of a refused call otherwise, `EBADF` for a number that names no open
    /// descriptor among them.
    fn taken(number: RawFd) -> io::Result<Self> {
        const REFUSED: [&str; 2] = [
            "an inbox descriptor stands above the standard streams",
            "the inbox descriptor is no read end of a pipe that does not wait",
        ];
        let held = (libc::O_RDONLY, libc::O_NONBLOCK);
        end(number, held, REFUSED).map(|own| Self::over(File::from(own)))
    }

    /// The inlet over `pipe`, the read end of an inbox pipe, with nothing counted. The cases of this crate
    /// make one so, over a pipe of their own; a start makes its inlet by [`Ends::taken`] alone.
    #[cfg(test)]
    pub(crate) fn unchecked(pipe: PipeReader) -> Self {
        Self::over(File::from(OwnedFd::from(pipe)))
    }

    fn over(pipe: File) -> Self {
        Self {
            pipe,
            refused: AtomicU64::new(0),
        }
    }

    /// The frames and messages the process turned down since its start, saturating (REFUSALS-COUNTED).
    pub fn refused(&self) -> u64 {
        self.refused.load(Ordering::Relaxed)
    }

    /// Counts one frame or message as turned down and returns the count with it. The relay's thread alone
    /// counts.
    fn refuse(&self) -> u64 {
        let count = self.refused().saturating_add(1);
        self.refused.store(count, Ordering::Relaxed);
        count
    }
}

/// What a relay says of the frames and messages its process turned down (REFUSALS-COUNTED), as the line its
/// caller writes to the process's standard error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The count has reached 1, or has doubled since the last line.
    Counted(u64),
    /// The relay has ended with a count above 0.
    Ended(u64),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (ended, count) = match self {
            Self::Counted(count) => ("", count),
            Self::Ended(count) => (" and has ended", count),
        };
        write!(
            f,
            "the relay turned down {count} of its inbox pipe's frames and messages since the process's \
             start{ended}"
        )
    }
}

/// The status `frame` holds (LINK-CODEC-ONLY).
///
/// # Errors
///
/// The link decoder's refusal: `Version` for a frame of a link version the decoder does not read, `Length`
/// for a frame that is shorter or longer than a status, `Field` or `Entry` for a byte outside its encoding;
/// and `Kind` for a message that is no status.
pub fn decode(frame: &[u8]) -> Result<Box<Status>, LinkError> {
    #[cfg(test)]
    let planted = tests::versioned(frame);
    #[cfg(test)]
    let frame = planted.as_deref().unwrap_or(frame);
    match link::decode(frame)? {
        Message::Status(status) => Ok(status),
        Message::Inbound(_) => Err(LinkError::Kind),
    }
}

/// The inbound message `frame` holds (LINK-CODEC-ONLY).
///
/// # Errors
///
/// The link decoder's refusal, as [`decode`] states it for a status, with `Length` for a frame that is
/// shorter or longer than its message; and `Kind` for a status.
pub fn inbound(frame: &[u8]) -> Result<Inbound, LinkError> {
    match link::decode(frame)? {
        Message::Inbound(message) => Ok(message),
        Message::Status(_) => Err(LinkError::Kind),
    }
}

/// Offers `frame` to `pipe` in one `write` (ONE-FRAME-A-WRITE).
///
/// # Errors
///
/// The error of the write, `WouldBlock` for a pipe with no room for the frame among them; and `WriteZero`
/// for a write that took a part of the frame, which a pipe in packet mode does not do.
fn put(frame: &[u8], pipe: &mut impl Write) -> io::Result<()> {
    match pipe.write(frame)? {
        count if count == frame.len() => Ok(()),
        _ => Err(io::ErrorKind::WriteZero.into()),
    }
}

/// Writes `status` to `pipe` as one frame, in one `write` (ONE-FRAME-A-WRITE).
///
/// # Errors
///
/// `InvalidInput` for a status the link's encoder refuses; the error of the write, `WouldBlock` for a pipe
/// with no room for the frame among them; and `WriteZero` for a write that took a part of the frame, which
/// a pipe in packet mode does not do.
pub fn write(status: &Status, pipe: &mut impl Write) -> io::Result<()> {
    let mut frame = [0; STATUS_LEN];
    link::encode_status(status, &mut frame)
        .map_err(|refused| io::Error::new(io::ErrorKind::InvalidInput, format!("{refused:?}")))?;
    put(&frame, pipe)
}

/// Why a message was not sent ([`send`]).
#[derive(Debug)]
pub enum Unsent {
    /// The link's encoder writes no such message in the version it was asked for, or refused the message:
    /// nothing was offered to the pipe.
    Unwritten(LinkError),
    /// The error of the write, `WouldBlock` for a pipe with no room for the frame among them, and
    /// `WriteZero` for a write that took a part of the frame, which a pipe in packet mode does not do.
    Refused(io::Error),
}

/// Writes `message` to `pipe`, the write end of a child's inbox pipe, as one frame of the link version
/// `version`, in one `write` (ONE-FRAME-A-WRITE). The version is the one its reader reads: the version word
/// of the last status the supervisor admitted from that child ([`stated`]; READER-S-VERSION of `child`).
///
/// # Errors
///
/// [`Unsent::Unwritten`] for a version the link's encoder writes no such message in, and
/// [`Unsent::Refused`] with the error of the write.
pub fn send(message: &Inbound, version: u16, pipe: &mut impl Write) -> Result<(), Unsent> {
    // The link holds every inbound message below a status's length.
    let mut frame = [0; STATUS_LEN];
    let len = link::encode(message, version, &mut frame).map_err(Unsent::Unwritten)?;
    put(&frame[..len], pipe).map_err(Unsent::Refused)
}

/// What the relay keeps of its inbox pipe between two of its turns (INBOX-IN-ORDER).
struct Heard<'i> {
    inlet: &'i Inlet,
    /// The message the inbox refused, which the next turn offers ahead of every later frame.
    held: Option<Inbound>,
    /// Whether the pipe has not read closed.
    open: bool,
    clock: BootClock,
}

impl<'i> Heard<'i> {
    fn of(inlet: &'i Inlet) -> Self {
        Self {
            inlet,
            held: None,
            open: true,
            clock: BootClock::default(),
        }
    }

    /// Whether `message` is a nomination that ran out: one whose `until_us` the boot clock has reached. A
    /// clock that gives no reading drops the nomination, which is valid only below a reading.
    fn ran_out(&mut self, message: &Inbound) -> bool {
        let Inbound::Nominate(witness) = message else {
            return false;
        };
        reading(&mut self.clock).is_none_or(|now_us| now_us >= witness.until_us)
    }

    /// One turn of the relay for its inbox pipe (INBOX-IN-ORDER, REFUSALS-COUNTED): offers `inbox` the held
    /// message and then each frame the pipe holds, [`HEARD`] in all at the most, and stops at the first
    /// message the inbox refuses, which it holds. A process with no inbox counts each message as turned
    /// down, behind the drop of a nomination that ran out. `said` takes the count where it reached 1 or has
    /// doubled.
    fn turn(&mut self, inbox: Option<&Inbox>, said: &mut dyn FnMut(Refused)) {
        let mut refuse = |inlet: &Inlet| {
            let count = inlet.refuse();
            if count.is_power_of_two() {
                said(Refused::Counted(count));
            }
        };
        for _ in 0..HEARD {
            let message = match self.held.take() {
                Some(held) => held,
                None if !self.open => return,
                None => match read(&self.inlet.pipe, inbound) {
                    Next::Frame(Ok(message)) => message,
                    Next::Frame(Err(_)) => {
                        refuse(self.inlet);
                        continue;
                    }
                    Next::Empty => return,
                    Next::Closed => {
                        self.open = false;
                        return;
                    }
                },
            };
            if self.ran_out(&message) {
                continue;
            }
            match inbox {
                Some(inbox) if inbox.piped(message) => {}
                Some(_) => {
                    // A control plants a relay that drops the refused message.
                    #[cfg(test)]
                    if tests::drops_refused() {
                        continue;
                    }
                    self.held = Some(message);
                    return;
                }
                None => refuse(self.inlet),
            }
        }
    }

    /// Says the count at the relay's end, where it is above 0 (REFUSALS-COUNTED).
    fn ended(&self, said: &mut dyn FnMut(Refused)) {
        match self.inlet.refused() {
            0 => {}
            count => said(Refused::Ended(count)),
        }
    }
}

/// Takes each status the cell of `link` holds and writes it to the status pipe of `ends` as a frame, and
/// reads the inbox pipe of `ends`, where it has one, into the inbox of `link` (INBOX-IN-ORDER), every
/// [`RELAY`], until the sender of `ended` is
/// dropped: the publisher of the cell holds that sender for as long as it publishes, so it ends the relay by
/// its own end, an unwind among them. A frame the pipe refuses is dropped (ONE-FRAME-A-WRITE). What the cell
/// holds at the relay's return is its caller's to write ([`finish`]). `said` takes what the relay says of
/// the frames it turned down, on the relay's thread (REFUSALS-COUNTED): its caller offers each to the
/// process's standard error as one line and does not wait there.
pub fn relay(link: &Link, ends: &Ends, ended: Receiver<Infallible>, said: &mut dyn FnMut(Refused)) {
    let mut heard = ends.inlet.as_ref().map(Heard::of);
    let mut pipe = &ends.statuses;
    while ended.recv_timeout(RELAY) == Err(RecvTimeoutError::Timeout) {
        if let Some(heard) = &mut heard {
            heard.turn(Some(&link.inbox), said);
        }
        if let Some(status) = link.status.take() {
            let _ = write(&status, &mut pipe);
        }
    }
    if let Some(heard) = &heard {
        heard.ended(said);
    }
}

/// Writes the last frames of a publisher that has ended and whose relay has returned: each status `cell`
/// still holds, in the order of its takes, and behind them `unpublished`, the final status the publisher
/// kept out of the cell.
/// The cell holds a final status that follows its incarnation's statuses beside a
/// status of the incarnation (`StatusCell` of `host::link`), that of a bring-up held on a load that ended
/// `collided` or `metadata-failed` among them, so two takes leave it empty. A frame the pipe refuses is
/// dropped.
pub fn finish(cell: &StatusCell, ends: &Ends, unpublished: Option<&Status>) {
    let left = [cell.take(), cell.take()];
    let mut pipe = &ends.statuses;
    for status in left.iter().flatten().chain(unpublished) {
        let _ = write(status, &mut pipe);
    }
}

const AGAIN: Duration = Duration::from_micros(STATUS_US);
const FIRST: Duration = Duration::from_micros(2 * STATUS_US);
pub const OFFERS: u32 = 200;

pub struct Relayed<'r> {
    pub cell: &'r StatusCell,
    pub named: Named,
}

struct Told {
    last: Option<Status>,
    next: Instant,
}

fn each_taken(relayed: &Relayed<'_>, told: &mut Told, ends: &Ends) {
    for status in [relayed.cell.take(), relayed.cell.take()]
        .into_iter()
        .flatten()
    {
        let _ = write(&status, &mut &ends.statuses);
        *told = Told {
            last: Some(status),
            next: Instant::now() + FIRST,
        };
    }
}

/// The relay of a process of several owners, each with a cell and none with an inbox: it writes each
/// owner's statuses as [`relay`] does, and reads the inbox pipe of `ends`, where it has one, with no inbox
/// to give a message to, so each message counts as turned down, whatever range stands or starts again
/// meanwhile, and `said` takes the count as [`relay`] gives it (REFUSALS-COUNTED).
pub fn relay_each(
    owners: &[Relayed<'_>],
    ends: &Ends,
    ended: Receiver<Infallible>,
    said: &mut dyn FnMut(Refused),
) {
    let next = Instant::now() + FIRST;
    let mut told: Vec<Told> = owners.iter().map(|_| Told { last: None, next }).collect();
    let mut heard = ends.inlet.as_ref().map(Heard::of);
    while ended.recv_timeout(RELAY) == Err(RecvTimeoutError::Timeout) {
        if let Some(heard) = &mut heard {
            heard.turn(None, said);
        }
        for (relayed, told) in owners.iter().zip(&mut told) {
            each_taken(relayed, told, ends);
            let now = Instant::now();
            if now < told.next {
                continue;
            }
            let gone = relayed.cell.gone();
            if let Some(status) =
                gone.and_then(|gone| gone.status(told.last.as_ref(), relayed.named))
            {
                let _ = write(&status, &mut &ends.statuses);
                told.next = now + AGAIN;
            }
        }
    }
    if let Some(heard) = &heard {
        heard.ended(said);
    }
}

/// After [`relay_each`] returns, `finish_each` offers each cell's remaining frames to the status pipe of
/// `ends`.
pub fn finish_each(owners: &[Relayed<'_>], ends: &Ends) -> Vec<(usize, io::Error)> {
    let mut offers = OFFERS;
    let mut refused = Vec::new();
    let mut pipe = &ends.statuses;
    for (owner, relayed) in owners.iter().enumerate() {
        let left = [relayed.cell.take(), relayed.cell.take()];
        let written = left.iter().flatten().try_for_each(|status| {
            loop {
                match write(status, &mut pipe) {
                    Err(full) if full.kind() == io::ErrorKind::WouldBlock && offers > 0 => {
                        offers -= 1;
                        std::thread::sleep(RELAY);
                    }
                    written => return written,
                }
            }
        });
        if let Err(error) = written {
            refused.push((owner, error));
        }
    }
    refused
}

/// What one read of a pipe's read end found: of a status pipe, whose frames hold statuses, where no other
/// kind of message is named.
#[derive(Debug, PartialEq, Eq)]
pub enum Next<T = Box<Status>> {
    /// One frame: the message it holds, or the refusal of the frame's reader ([`decode`], [`inbound`]).
    Frame(Result<T, LinkError>),
    /// The pipe holds no frame now.
    Empty,
    /// Every write end is closed and no frame is left, or the read failed.
    Closed,
}

/// Reads the next frame of `pipe` without a wait (ONE-FRAME-A-WRITE) and gives it to `decoded`, the reader
/// of the pipe's kind of message. The read asks for one byte more than a status, the longest message, so a
/// frame that is too long reads as too long, and the pipe drops what the read did not take of it.
fn read<T>(mut pipe: impl Read, decoded: impl Fn(&[u8]) -> Result<T, LinkError>) -> Next<T> {
    let mut frame = [0; STATUS_MOST + 1];
    loop {
        return match pipe.read(&mut frame) {
            Ok(0) => Next::Closed,
            Ok(count) => Next::Frame(decoded(&frame[..count])),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Next::Empty,
            Err(_) => Next::Closed,
        };
    }
}

/// Reads the next frame of `pipe`, the read end of a status pipe, without a wait ([`read`]).
pub fn next(pipe: &mut PipeReader) -> Next {
    read(pipe, decode)
}

/// [`next`] with the version word the frame's head states beside its status, read ahead of the decode: the
/// link version its writer reads its own messages in (READER-S-VERSION of `child`).
pub fn stated(pipe: &mut PipeReader) -> Next<(u16, Box<Status>)> {
    read(pipe, |frame| {
        let version = link::version_of(frame);
        decode(frame).and_then(|status| Ok((version?, status)))
    })
}

#[cfg(test)]
#[path = "frames_tests.rs"]
mod tests;
