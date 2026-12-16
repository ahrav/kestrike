//! Tests can script individual filesystem calls in mappings record and
//! single-reach hold operations.
//!
//! A scripted outcome governs one occurrence of its step on the calling
//! thread: an errno fails the step before the call takes effect, an
//! `ErrnoOn` fails a [`RecordStep::DirectorySync`] when the synced directory
//! matches the scripted device and inode, a short count at
//! [`RecordStep::Write`] passes only that prefix of the buffer to the file,
//! and `Pass` makes the call unchanged.

use std::fs::File;
use std::io::{self, Write};

/// Each `RecordStep` identifies one filesystem call in a mappings record
/// write or removal or a single-reach hold probe, removal, or exclusive
/// create.
///
/// A mappings record's write ([`Mappings::write`](super::Mappings::write),
/// [`Mappings::write_bytes_in`](super::Mappings::write_bytes_in)) unlinks a
/// stale temporary file, best effort, creates the temporary file
/// exclusively, writes it, syncs it, renames it onto the record's path, and
/// opens and syncs the directory holding that path. Its removal
/// ([`Mappings::remove_in`](super::Mappings::remove_in),
/// [`Mappings::discard_in`](super::Mappings::discard_in)) unlinks the record,
/// then opens and syncs its directory.
///
/// Any entry at the hold's name counts as a standing hold. A probe that finds
/// no entry opens and syncs the directory before the hold reads as absent.
/// The hold's removal probes the name, then opens the directory, unlinks the
/// entry and syncs the directory. If a removal step fails after the first
/// probe, the removal probes the hold's name again and writes the hold back:
/// through a record write when the name is absent, and through the exclusive
/// create when the probe fails. After the exclusive create, the hold's
/// operation writes and syncs the hold file, then opens and syncs its
/// directory.
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum RecordStep {
    TemporaryUnlink,
    Create,
    Write,
    FileSync,
    Rename,
    DirectoryOpen,
    DirectorySync,
    Unlink,
    /// `Probe` reads the metadata for a name.
    Probe,
}

/// An outcome a test scripts for one occurrence of a step.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scripted {
    /// The step fails with this errno before its call takes effect.
    Errno(i32),
    /// `ErrnoOn` fails a [`RecordStep::DirectorySync`] with `errno` before
    /// the sync when the synced directory has the scripted device and inode.
    /// A sync of a directory with another device or inode calls `sync_all`.
    /// An `ErrnoOn` scripted at any other step panics.
    ErrnoOn { errno: i32, device: u64, inode: u64 },
    /// A `write` passes the first `min(count, len)` bytes of its buffer to
    /// the file and returns the file's result. Scripting it at another step
    /// panics.
    Short(usize),
    /// The step makes its call, so a later outcome for the same step applies
    /// to a later occurrence.
    Pass,
}

/// The scripted outcomes, each consumed by the next occurrence of its step,
/// and every step reached with the outcome it took: `None` when no outcome
/// was scripted for that occurrence.
#[cfg(test)]
pub(crate) struct Script {
    pub(crate) outcomes: Vec<(RecordStep, Scripted)>,
    pub(crate) reached: Vec<(RecordStep, Option<Scripted>)>,
    /// `scripted` calls `observe` before selecting each step's outcome. The
    /// callback may read or change the filesystem directly, as another actor
    /// would at that moment. A call inside it that reaches a `RecordStep` on
    /// this thread panics, since the script is borrowed.
    pub(crate) observe: Box<dyn FnMut(RecordStep)>,
}

#[cfg(test)]
thread_local! {
    pub(crate) static SCRIPT: std::cell::RefCell<Option<Script>> =
        const { std::cell::RefCell::new(None) };
}

/// Records that `at` was reached on this thread and returns the outcome
/// scripted for this occurrence, if any.
#[cfg(test)]
fn scripted(at: RecordStep) -> Option<Scripted> {
    SCRIPT.with(|script| {
        let mut script = script.borrow_mut();
        let script = script.as_mut()?;
        (script.observe)(at);
        let outcome = script
            .outcomes
            .iter()
            .position(|(step, _)| *step == at)
            .map(|index| script.outcomes.remove(index).1);
        script.reached.push((at, outcome));
        outcome
    })
}

/// A scripted `Errno` makes `step` return the errno before `call` runs, and
/// a scripted `Short` or `ErrnoOn` panics.
#[inline(always)]
pub(super) fn step<T>(at: RecordStep, call: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    admitted(at, None)?;
    call()
}

/// Syncs `directory` as step [`RecordStep::DirectorySync`]. A scripted
/// `Errno` fails the step before the sync, a scripted `ErrnoOn` fails the
/// step when `directory` has the scripted device and inode, and a scripted
/// `Short` panics.
#[inline(always)]
pub(crate) fn sync_directory(directory: &File) -> io::Result<()> {
    admitted(RecordStep::DirectorySync, Some(directory))?;
    directory.sync_all()
}

/// `admitted` returns the scripted errno for `Errno`, or for `ErrnoOn` when
/// `_directory` matches the scripted device and inode, and `Ok` for `Pass`
/// or an unscripted occurrence of `_at`. An `ErrnoOn` with no directory
/// panics, and so does a `Short`. Outside tests `admitted` returns `Ok`.
#[inline(always)]
fn admitted(_at: RecordStep, _directory: Option<&File>) -> io::Result<()> {
    #[cfg(test)]
    match scripted(_at) {
        Some(Scripted::Errno(errno)) => return Err(io::Error::from_raw_os_error(errno)),
        Some(Scripted::ErrnoOn {
            errno,
            device,
            inode,
        }) => {
            use std::os::unix::fs::MetadataExt;
            let Some(directory) = _directory else {
                panic!("a directory's outcome is scripted at {_at:?}");
            };
            let meta = directory.metadata()?;
            if (meta.dev(), meta.ino()) == (device, inode) {
                return Err(io::Error::from_raw_os_error(errno));
            }
        }
        Some(Scripted::Short(_)) => panic!("a short outcome is scripted at {_at:?}"),
        Some(Scripted::Pass) | None => {}
    }
    Ok(())
}

/// The part of `buf` step `at` passes to its call: all of it, or the prefix
/// a test scripted; or the errno a test scripted for it.
#[inline(always)]
fn prefix(_at: RecordStep, buf: &[u8]) -> io::Result<&[u8]> {
    #[cfg(test)]
    match scripted(_at) {
        Some(Scripted::Errno(errno)) => return Err(io::Error::from_raw_os_error(errno)),
        Some(Scripted::ErrnoOn { .. }) => panic!("a directory's outcome is scripted at {_at:?}"),
        Some(Scripted::Short(count)) => return Ok(&buf[..count.min(buf.len())]),
        Some(Scripted::Pass) | None => {}
    }
    Ok(buf)
}

/// Wraps the staging file so each `write` passes through [`prefix`].
pub(super) struct StepWriter<W>(pub(super) W);

impl<W: Write> Write for StepWriter<W> {
    #[inline(always)]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let buf = prefix(RecordStep::Write, buf)?;
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
