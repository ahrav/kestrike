//! Standard error behind standard output, for the two tools that write lines on standard output and their
//! observations on standard error behind them, `measure-raw-pair` and `measure-pair`. Where a caller opens
//! one regular file for each stream, the two descriptors hold an offset each, and a write on standard error
//! at its own offset would stand over the lines that standard output wrote. [`Behind`] keeps every byte it
//! writes behind what standard output holds. [`Behind::output`] is its mirror for `measure-raw-pair`, which
//! writes sentences on standard error ahead of its lines as well: it writes on standard output behind what
//! standard error holds, so no line stands over such a sentence. Both read the two streams' offsets through
//! one pair of descriptors, which [`Behind::new`] duplicates and compares once.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::rc::Rc;

/// What comparing the two streams gave: the descriptors of standard error and standard output where the two
/// are one regular file, `None` where they are not, and the error where a stream was not duplicated or not
/// read for what it is.
type Pair = io::Result<Option<(File, File)>>;

/// Standard error, behind what standard output holds where the two are one regular file under an offset
/// each, as a caller that opens one file for each stream gives them: ahead of each write, an offset of
/// standard error that is short of standard output's is moved up to it, so no byte of standard error
/// overwrites a line. Streams of one open file description share one offset, and nothing moves. Standard
/// error is best effort: where the streams were not compared or an offset is not read, the write goes to
/// standard error where its own offset stands.
pub(crate) struct Behind(io::Stderr, Rc<Pair>);

impl Behind {
    /// `err` with what comparing standard error and standard output gives, compared here once.
    pub(crate) fn new(err: io::Stderr) -> Self {
        Self(err, Rc::new(one()))
    }

    /// The write of a text on standard output, whole, behind what standard error holds, over the pair of
    /// descriptors this value compared: where the two streams are one regular file under an offset each, an
    /// offset of standard output that is short of standard error's is moved up to it ahead of the write, so
    /// no byte of the text overwrites a sentence that standard error wrote there. The write asks for no
    /// further descriptor of such a file. Where the two streams are not one regular file, the text goes to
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
                let mut out = out;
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

/// Duplicates the descriptors of standard error and standard output and compares what the two are.
fn one() -> Pair {
    let held = |stream: &dyn AsFd| stream.as_fd().try_clone_to_owned().map(File::from);
    let (err, out) = (held(&io::stderr())?, held(&io::stdout())?);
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
            let _ = raised(err, out);
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
