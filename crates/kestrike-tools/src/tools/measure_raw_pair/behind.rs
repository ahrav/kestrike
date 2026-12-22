//! Standard error behind standard output, for the two tools that write lines on standard output and their
//! observations on standard error behind them, `measure-raw-pair` and `measure-pair`. Where a caller opens
//! one regular file for each stream, the two descriptors hold an offset each, and a write on standard error
//! at its own offset would stand over the lines that standard output wrote. [`Behind`] keeps every byte it
//! writes behind what standard output holds. [`output`] is its mirror for `measure-raw-pair`, which writes
//! sentences on standard error ahead of its lines as well: it writes on standard output behind what
//! standard error holds, so no line stands over such a sentence.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;

/// Standard error, behind what standard output holds where the two are one regular file under an offset
/// each, as a caller that opens one file for each stream gives them: ahead of each write, an offset of
/// standard error that is short of standard output's is moved up to it, so no byte of standard error
/// overwrites a line. Streams of one open file description share one offset, and nothing moves.
pub(crate) struct Behind(io::Stderr, Option<(File, File)>);

impl Behind {
    /// `err` with the descriptors of standard error and standard output, where the two are one regular file.
    pub(crate) fn new(err: io::Stderr) -> Self {
        Self(err, one())
    }
}

/// The descriptors of standard error and standard output, where the two are one regular file.
fn one() -> Option<(File, File)> {
    let held = |stream: &dyn AsFd| stream.as_fd().try_clone_to_owned().map(File::from).ok();
    let (err, out) = (held(&io::stderr())?, held(&io::stdout())?);
    let (on, of) = (err.metadata().ok()?, out.metadata().ok()?);
    (on.is_file() && (on.dev(), on.ino()) == (of.dev(), of.ino())).then_some((err, out))
}

/// Moves the offset of `short` up to the offset of `held` where it stands below it.
fn raised(short: &mut File, held: &mut File) {
    if let (Ok(at), Ok(end)) = (short.stream_position(), held.stream_position())
        && at < end
    {
        let _ = short.seek(SeekFrom::Start(end));
    }
}

impl Write for Behind {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some((err, out)) = &mut self.1 {
            raised(err, out);
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Writes `text` whole to a duplicate of standard output's descriptor, behind what standard error holds
/// where the two are one regular file under an offset each: an offset of standard output that is short of
/// standard error's is moved up to it ahead of the write, so no byte of `text` overwrites a sentence that
/// standard error wrote there.
///
/// # Errors
///
/// The error of the duplicate or of the write, as of a write that a file size limit stops.
pub(crate) fn output(text: &str) -> io::Result<()> {
    let mut out = match one() {
        Some((mut err, mut out)) => {
            raised(&mut out, &mut err);
            out
        }
        None => File::from(io::stdout().as_fd().try_clone_to_owned()?),
    };
    out.write_all(text.as_bytes())
}
