//! Standard error behind standard output, for the two tools that write lines on standard output and their
//! observations on standard error behind them, `measure-raw-pair` and `measure-pair`. Where a caller opens
//! one regular file for each stream, the two descriptors hold an offset each, and a write on standard error
//! at its own offset would stand over the lines that standard output wrote. [`Behind`] keeps every byte it
//! writes behind what standard output holds.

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

impl Write for Behind {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some((err, out)) = &mut self.1
            && let (Ok(at), Ok(end)) = (err.stream_position(), out.stream_position())
            && at < end
        {
            let _ = err.seek(SeekFrom::Start(end));
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
