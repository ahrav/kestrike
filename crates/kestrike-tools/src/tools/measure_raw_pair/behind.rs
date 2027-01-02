//! Standard error behind standard output, for the two tools that write lines on standard output and their
//! observations on standard error behind them, `measure-raw-pair` and `measure-pair`. Where a caller opens
//! one regular file for each stream, the two descriptors hold an offset each, and a write on standard error
//! at its own offset would stand over the lines that standard output wrote. [`Behind`] keeps every byte it
//! writes behind what standard output holds. [`Behind::output`] is its mirror for `measure-raw-pair`, which
//! writes sentences on standard error ahead of its lines as well: it writes on standard output behind what
//! standard error holds, so no line stands over such a sentence. Both read the two streams' offsets through
//! the streams' own descriptors, which [`Behind::new`] compares once and never closes: the comparison takes
//! no descriptor, so a run under a limit on open descriptors compares its streams as any other run does.
//! The comparison holds neither file: descriptors 1 and 2 name the same open files from the comparison to
//! the last write, and a caller that gives a stream another file meanwhile starts the tool in a child.
//! That sentence says which files the comparison's answer is of. No call here rests on it: each call on a
//! standard stream, the look, an offset's read and move, the text's write and [`duplicate`], hands the
//! stream's number to the system call, which refuses a number that holds no open file, and takes no borrow
//! of the stream's descriptor. A stream that is closed, at the comparison or behind it, is so the error of
//! the call that met it, and the one owned descriptor is made from a number that a duplication returned.
//!
//! Where the two streams are one regular file and an offset of the two is not read or not moved, nothing is
//! written and the write returns that error: a byte written there is not known to stand behind what the
//! other stream holds. Where the streams were not compared, a stream's status was not read, standard error
//! is written where its own offset stands and [`Behind::output`] writes nothing; `compared` of [`Behind`],
//! which is built on Linux alone, as its caller `measure-pair` is, tells
//! that case, in which `measure-pair` writes its notes and no observation and `measure-raw-pair` its
//! sentences and its observations and no line.

use std::fs::File;
use std::io::{self, Write};
use std::mem::MaybeUninit;
use std::os::fd::{FromRawFd, OwnedFd};
use std::rc::Rc;

/// What comparing the two streams gave: whether standard error and standard output are one regular file,
/// and the error where a stream was not read for what it is.
type Compared = io::Result<bool>;

/// Standard error, behind what standard output holds where the two are one regular file under an offset
/// each, as a caller that opens one file for each stream gives them: ahead of each write, an offset of
/// standard error that is short of standard output's is moved up to it, so no byte of standard error
/// overwrites a line. Streams of one open file description share one offset, and nothing moves. Where an
/// offset of such a file is not read or not moved, the write is not made and returns that error. Where the
/// streams were not compared, the write goes to standard error where its own offset stands. The value
/// holds the comparison's answer and neither file: descriptors 1 and 2 name the same open files from
/// [`Behind::new`] to the last write.
pub(crate) struct Behind(io::Stderr, Rc<Compared>);

impl Behind {
    /// `err` with what comparing standard error and standard output gives, compared here once.
    pub(crate) fn new(err: io::Stderr) -> Self {
        Self(err, Rc::new(one()))
    }

    /// Whether the two streams were compared: where they were not, a write on standard error is not
    /// known to stand behind what standard output holds. Its one caller outside the cases is the
    /// entry of `measure-pair`, which is built on Linux alone, and so is this.
    #[cfg(target_os = "linux")]
    pub(crate) fn compared(&self) -> bool {
        self.1.is_ok()
    }

    /// The write of a text on standard output, whole, behind what standard error holds, over the pair of
    /// streams this value compared: where the two streams are one regular file under an offset each, an
    /// offset of standard output that is short of standard error's is moved up to it ahead of the write, so
    /// no byte of the text overwrites a sentence that standard error wrote there. The write asks for no
    /// descriptor of such a file. Where the two streams are not one regular file, the text goes to
    /// a duplicate of standard output's descriptor.
    ///
    /// The write's errors: the error of the comparison where the streams were not compared, since a text
    /// written at standard output's own offset could then stand over a sentence; an offset that is not
    /// read or not moved; the duplicate's; and the write's own, as of a write that a file size limit stops.
    pub(crate) fn output(&self) -> impl FnOnce(&str) -> io::Result<()> + use<> {
        let compared = Rc::clone(&self.1);
        move |text| match &*compared {
            Ok(true) => {
                raised(libc::STDOUT_FILENO, libc::STDERR_FILENO)?;
                Unowned(libc::STDOUT_FILENO).write_all(text.as_bytes())
            }
            Ok(false) => {
                let mut out = File::from(duplicate(libc::STDOUT_FILENO)?);
                out.write_all(text.as_bytes())
            }
            Err(error) => {
                let reason =
                    format!("standard output is not compared with standard error: {error}");
                Err(io::Error::new(error.kind(), reason))
            }
        }
    }
}

/// Compares what standard error and standard output are, each by the status of its own descriptor, so the
/// comparison takes no descriptor. Each stream is named by its number, and no borrow of it is taken
/// ahead of the look: a stream that is closed is refused by the look itself. The offsets' reads and the
/// writes behind the comparison name the streams by their numbers as well.
fn one() -> Compared {
    let (on, of) = (status(libc::STDERR_FILENO)?, status(libc::STDOUT_FILENO)?);
    let regular = on.st_mode & libc::S_IFMT == libc::S_IFREG;
    Ok(regular && (on.st_dev, on.st_ino) == (of.st_dev, of.st_ino))
}

/// The status of the file at the descriptor number `stream`, which need not be open.
fn status(stream: libc::c_int) -> io::Result<libc::stat> {
    let mut found = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `fstat` takes a descriptor's number and asks nothing of it: a number that holds no
    // open file is refused with an error. It writes one `stat` at the pointer, which `found` has
    // room for, and keeps neither the pointer nor the number.
    if unsafe { libc::fstat(stream, found.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstat` returned 0, so it wrote the whole `stat`.
    Ok(unsafe { found.assume_init() })
}

/// A duplicate of the file at the descriptor number `stream`, which need not be open, as a descriptor
/// that the caller owns. The duplicate takes the least free number of 3 or above and is closed at an
/// `exec`, as the standard library's clone of a descriptor is.
///
/// # Errors
///
/// The duplication's own: that of a number that holds no open file, and that of a process at its limit
/// on open descriptors.
pub(crate) fn duplicate(stream: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: `fcntl` with `F_DUPFD_CLOEXEC` takes a descriptor's number and an integer minimum and
    // touches no memory of the caller. It asks nothing of the number: one that holds no open file is
    // refused with an error, and no value of the caller has to own or to borrow the file at it.
    let copy = unsafe { libc::fcntl(stream, libc::F_DUPFD_CLOEXEC, 3) };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call returned `copy`, a descriptor that it opened for this caller, which no other
    // value owns. The ownership taken here is of `copy` alone and never of `stream`.
    Ok(unsafe { OwnedFd::from_raw_fd(copy) })
}

/// The stream at a descriptor's number as a writer: each write is one `write(2)` on the number, and
/// its error is the call's own, that of a stream closed since the comparison among them, so no byte
/// counts as written that the call did not write. The writer owns and borrows no descriptor. The
/// crate's `stream::Unbuffered` is not used here: it counts a text as written on a stream that is
/// closed.
struct Unowned(libc::c_int);

impl Write for Unowned {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // SAFETY: `bytes` is an initialized slice that outlives the call, and the count is its
        // length. `write` takes a descriptor's number and asks nothing of it: a number that holds
        // no open file is refused with an error. Which file the number holds is the comparison's
        // answer only while descriptors 1 and 2 are not closed and opened again behind it; the
        // call is sound whichever file, or none, the number holds.
        let wrote = unsafe { libc::write(self.0, bytes.as_ptr().cast(), bytes.len()) };
        usize::try_from(wrote).map_err(|_| io::Error::last_os_error())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Moves the offset of the descriptor number `short` up to the offset of the number `held` where it
/// stands below it. Neither number need be open: a closed one is the error of its offset's read.
fn raised(short: libc::c_int, held: libc::c_int) -> io::Result<()> {
    let (at, end) = (
        sought(short, 0, libc::SEEK_CUR)?,
        sought(held, 0, libc::SEEK_CUR)?,
    );
    if at < end {
        sought(short, end, libc::SEEK_SET)?;
    }
    Ok(())
}

/// The offset of the descriptor number `stream`, which need not be open, behind a seek to `offset`
/// from `whence`.
fn sought(
    stream: libc::c_int,
    offset: libc::off_t,
    whence: libc::c_int,
) -> io::Result<libc::off_t> {
    // SAFETY: `lseek` takes a descriptor's number and two integers and touches no memory of the
    // caller. It asks nothing of the number: one that holds no open file is refused with an error.
    // Which file the number holds is the comparison's answer only while descriptors 1 and 2 are
    // not closed and opened again behind it; the call is sound whichever file, or none, it holds.
    let at = unsafe { libc::lseek(stream, offset, whence) };
    if at < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(at)
}

impl Write for Behind {
    /// One write of a note, behind a move of standard error's offset where the two streams are one
    /// regular file. The offsets are read by the streams' numbers. The bytes go through the standard
    /// library's handle of standard error, which makes its own `write(2)` on the number 2 and reads
    /// a stream that is closed as a write done: a note on a closed standard error is passed over.
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Ok(true) = &*self.1 {
            raised(libc::STDERR_FILENO, libc::STDOUT_FILENO)?;
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
