//! Standard error behind standard output, for the two tools that write lines on standard output and their
//! observations on standard error behind them, `measure-raw-pair` and `measure-pair`. Where a caller opens
//! one regular file for each stream, the two descriptors hold an offset each, and a write on standard error
//! at its own offset would stand over the lines that standard output wrote. [`Behind`] keeps every byte it
//! writes behind what standard output holds. [`Behind::output`] is its mirror for `measure-raw-pair`, which
//! writes sentences on standard error ahead of its lines as well: it writes on standard output behind what
//! standard error holds, so no line stands over such a sentence. Both read the two streams' offsets through
//! the streams' own descriptors, which [`Behind::new`] compares once and never closes: the comparison takes
//! no descriptor, so a run under a limit on open descriptors compares its streams as any other run does.
//!
//! Where the two streams are one regular file and an offset of the two is not read or not moved, nothing is
//! written and the write returns that error: a byte written there is not known to stand behind what the
//! other stream holds. Where the streams were not compared, a stream's status was not read, standard error
//! is written where its own offset stands and [`Behind::output`] writes nothing; [`Behind::compared`] tells
//! that case, in which `measure-pair` writes its notes and no observation and `measure-raw-pair` its
//! sentences and its observations and no line.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::mem::ManuallyDrop;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::rc::Rc;

/// A standard stream as a file, made of the stream's own descriptor. The file is never dropped, so it
/// never closes descriptor 1 or 2: a closed standard stream loses every later line of the run.
type Stream = ManuallyDrop<File>;

/// What comparing the two streams gave: standard error and standard output where the two are one regular
/// file, `None` where they are not, and the error where a stream was not read for what it is.
type Pair = io::Result<Option<(Stream, Stream)>>;

/// Standard error, behind what standard output holds where the two are one regular file under an offset
/// each, as a caller that opens one file for each stream gives them: ahead of each write, an offset of
/// standard error that is short of standard output's is moved up to it, so no byte of standard error
/// overwrites a line. Streams of one open file description share one offset, and nothing moves. Where an
/// offset of such a file is not read or not moved, the write is not made and returns that error. Where the
/// streams were not compared, the write goes to standard error where its own offset stands.
pub(crate) struct Behind(io::Stderr, Rc<Pair>);

impl Behind {
    /// `err` with what comparing standard error and standard output gives, compared here once.
    pub(crate) fn new(err: io::Stderr) -> Self {
        Self(err, Rc::new(one()))
    }

    /// Whether the two streams were compared: where they were not, a write on standard error is not
    /// known to stand behind what standard output holds.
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
        let pair = Rc::clone(&self.1);
        move |text| match &*pair {
            Ok(Some((err, out))) => {
                raised(out, err)?;
                let mut out: &File = out;
                out.write_all(text.as_bytes())
            }
            Ok(None) => {
                let mut out = File::from(io::stdout().as_fd().try_clone_to_owned()?);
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

/// Compares what standard error and standard output are, each read through its own descriptor, so the
/// comparison takes no descriptor.
fn one() -> Pair {
    // SAFETY: the descriptor is a standard stream's, and the file is never dropped, so nothing
    // closes the stream through it; a stream that is not open fails the read of its status.
    let held = |stream: RawFd| ManuallyDrop::new(unsafe { File::from_raw_fd(stream) });
    let err = held(io::stderr().as_raw_fd());
    let out = held(io::stdout().as_raw_fd());
    let (on, of) = (err.metadata()?, out.metadata()?);
    Ok((on.is_file() && (on.dev(), on.ino()) == (of.dev(), of.ino())).then_some((err, out)))
}

/// Moves the offset of `short` up to the offset of `held` where it stands below it.
fn raised(mut short: &File, mut held: &File) -> io::Result<()> {
    let (at, end) = (short.stream_position()?, held.stream_position()?);
    if at < end {
        short.seek(SeekFrom::Start(end))?;
    }
    Ok(())
}

impl Write for Behind {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Ok(Some((err, out))) = &*self.1 {
            raised(err, out)?;
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
