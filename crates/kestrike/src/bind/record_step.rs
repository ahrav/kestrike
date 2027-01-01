//! Tests can script individual filesystem calls in mappings record and
//! single-reach hold operations, in the removals and directory syncs of
//! a lab cycle's reset of the soak store, and in a lay and a removal of the
//! mark of the boot.
//!
//! A scripted outcome governs one occurrence of its step on the calling
//! thread: an errno fails the step before the call takes effect, an
//! `ErrnoOn` fails a [`RecordStep::DirectorySync`] when the synced directory
//! matches the scripted device and inode, a short count at
//! [`RecordStep::Write`] passes only that prefix of the buffer to the file,
//! and `Pass` makes the call unchanged. A directory sync takes an `ErrnoOn`
//! as `Pass` when the device or the inode differs.

use std::fs::File;
use std::io::{self, Write};

/// Each `RecordStep` identifies one filesystem call in a mappings record
/// write or removal or a single-reach hold probe, removal, or exclusive
/// create.
///
/// A mappings record's write ([`Mappings::write`](super::Mappings::write),
/// [`Mappings::write_bytes_in`](super::Mappings::write_bytes_in)) opens an
/// unnamed file in the record's directory (`Create`), writes it, syncs it,
/// links it at the staging name, renames it onto the record's path, and
/// opens and syncs the directory holding that path. A create-only write
/// (`Mappings::create_bytes_in`) takes the same
/// steps, and its [`RecordStep::Rename`] is a rename that leaves an entry
/// standing under the record's name. Its removal
/// ([`Mappings::remove_in`](super::Mappings::remove_in),
/// [`Mappings::discard_in`](super::Mappings::discard_in)) unlinks the record,
/// then opens and syncs its directory.
///
/// The write for a caller that replaces the file it read
/// (`Mappings::write_kept_over`) takes the record write's steps through
/// [`RecordStep::Link`]. Its [`RecordStep::Rename`] moves the staging file
/// to the record's displaced name and replaces no entry. It then exchanges
/// the displaced name with the record's name ([`RecordStep::Exchange`]). One
/// [`RecordStep::Probe`] looks for the file read at the displaced name and
/// for the written file at the record's name. If both looks match, the write
/// unlinks the file read ([`RecordStep::Unlink`]), then opens and syncs the
/// directory. If a look finds another file or fails, a second
/// [`RecordStep::Exchange`] swaps the two names back and ends the write's
/// steps.
///
/// Any entry at the hold's name counts as a standing hold. A probe that finds
/// no entry opens and syncs the directory before the hold reads as absent.
/// The hold's removal probes the name, then opens the directory, unlinks the
/// entry and syncs the directory. If a removal step fails after the first
/// probe, the removal probes the hold's name again and writes the hold back:
/// through a record write when the name is absent, and through the exclusive
/// create when the probe fails or when that record write fails. After the
/// exclusive create, the hold's operation writes and syncs the hold file,
/// then opens and syncs its directory.
///
/// A lab cycle's reset of the soak store (`soak::store::emptied_with`) takes its
/// steps in this order: it reads the shard record's name and then the
/// watermark's in the store directory, each as [`RecordStep::Probe`];
/// unlinks each record of the store directory but
/// the last as [`RecordStep::Unlink`], with an open and a sync of that
/// directory behind the first, through
/// [`Mappings::sync_directory_of`](super::Mappings::sync_directory_of);
/// removes the authority record and its staging entry through
/// [`Mappings::remove_in`](super::Mappings::remove_in); reads the authority
/// record's name as [`RecordStep::Probe`]; removes the refusals and holds
/// that were retained for the record through the same removal; syncs the
/// store directory, unlinks its last entry, and syncs the store directory at
/// its end.
///
/// A lay of the mark of the boot (`OwnerLock::lay_boot_mark`) opens an
/// unnamed file in the state directory (`Create`), writes it, syncs it,
/// links it at the mark's name, opens and syncs the directory, and reads
/// the mark's name behind that sync as [`RecordStep::Probe`]. A removal
/// of the mark reads the mark's name as [`RecordStep::Probe`], renames the
/// entry to a name of its process as [`RecordStep::Rename`], reads that name,
/// and unlinks the entry there as [`RecordStep::Unlink`], with the directory's
/// open and sync behind an unlink that was made. Where the mark's name
/// links another file than the removal's at its first read, the removal ends
/// there. An entry is renamed back by a second [`RecordStep::Rename`], which
/// replaces no entry, where the first read of the process's name finds that
/// the entry there is not the removal's file, or fails. An admission's removal
/// reads its file a second time behind that read, which is no record step,
/// and renames the entry back as well where the mark is stale no longer.
/// Behind a return that succeeds the directory is opened and synced. Where
/// the first read of the process's name finds the removal's file with no link
/// left, the removal unlinks nothing and renames nothing back: it reads that
/// name again, each read a [`RecordStep::Probe`], thirty-two times at the
/// most. A read there that finds a name that links nothing is followed by
/// the directory's open and sync. Where one of those reads finds another
/// file or fails, or the last still finds the removal's file, the removal
/// ends with no second rename and no directory sync. Where the first read of
/// the process's name finds a name that links nothing, or the unlink finds
/// nothing there, the removal makes no second rename and unlinks nothing: it
/// reads the mark's name once more, as a
/// [`RecordStep::Probe`], and where that read finds its file with no link
/// left it reads that name again as above. The directory is then opened and
/// synced only where the removal counts as made: neither name links an entry
/// and the file has no link left.
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum RecordStep {
    Create,
    Write,
    FileSync,
    Link,
    Rename,
    /// `Exchange` swaps the entries at two names in one call.
    Exchange,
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
    /// A sync of a directory with another device or inode calls `sync_all`
    /// and records `Pass` in [`Script::reached`].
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
/// was scripted for that occurrence, and `Pass` for an `ErrnoOn` that names
/// a different directory.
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
/// this occurrence takes, if any.
#[cfg(test)]
fn scripted(at: RecordStep, directory: Option<&File>) -> Option<Scripted> {
    SCRIPT.with(|script| {
        let mut script = script.borrow_mut();
        let script = script.as_mut()?;
        (script.observe)(at);
        let outcome = script
            .outcomes
            .iter()
            .position(|(step, _)| *step == at)
            .map(|index| script.outcomes.remove(index).1)
            .map(|outcome| taken(outcome, directory));
        script.reached.push((at, outcome));
        outcome
    })
}

/// `taken` maps an `ErrnoOn` to `Pass` when `directory` has another device
/// or inode. It returns every other outcome unchanged, including an
/// `ErrnoOn` when `directory` is `None`.
///
/// # Panics
///
/// `taken` panics if `directory.metadata()` fails.
#[cfg(test)]
fn taken(outcome: Scripted, directory: Option<&File>) -> Scripted {
    use std::os::unix::fs::MetadataExt;
    let (Scripted::ErrnoOn { device, inode, .. }, Some(directory)) = (outcome, directory) else {
        return outcome;
    };
    let meta = directory
        .metadata()
        .expect("the metadata of the synced directory");
    match (meta.dev(), meta.ino()) == (device, inode) {
        true => outcome,
        false => Scripted::Pass,
    }
}

/// A scripted `Errno` makes `step` return the errno before `call` runs, and
/// a scripted `Short` or `ErrnoOn` panics.
#[inline(always)]
pub(crate) fn step<T>(at: RecordStep, call: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    admitted(at, None)?;
    call()
}

/// Syncs `directory` as step [`RecordStep::DirectorySync`]. A scripted
/// `Errno` fails the step before the sync, a scripted `ErrnoOn` fails the
/// step when `directory` has the scripted device and inode, and a scripted
/// `Short` panics.
#[inline(always)]
pub(super) fn sync_directory(directory: &File) -> io::Result<()> {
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
    match scripted(_at, _directory) {
        Some(Scripted::Errno(errno)) => return Err(io::Error::from_raw_os_error(errno)),
        Some(Scripted::ErrnoOn { errno, .. }) => {
            if _directory.is_none() {
                panic!("a directory's outcome is scripted at {_at:?}");
            }
            return Err(io::Error::from_raw_os_error(errno));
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
    match scripted(_at, None) {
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

/// The steps one scripted run reached, each with the outcome it took.
#[cfg(test)]
pub(crate) type Reached = Vec<(RecordStep, Option<Scripted>)>;

/// Installs `outcomes` and `observe` on this thread, runs `body`, and returns
/// its result with the steps it reached; every scripted outcome must have
/// been consumed.
#[cfg(test)]
pub(crate) fn scripted_run<T>(
    outcomes: &[(RecordStep, Scripted)],
    observe: impl FnMut(RecordStep) + 'static,
    body: impl FnOnce() -> T,
) -> (T, Reached) {
    SCRIPT.with(|script| {
        *script.borrow_mut() = Some(Script {
            outcomes: outcomes.to_vec(),
            reached: Vec::new(),
            observe: Box::new(observe),
        })
    });
    let result = body();
    let script = SCRIPT.with(|script| script.borrow_mut().take()).unwrap();
    assert!(
        script.outcomes.is_empty(),
        "every scripted outcome was reached: {:?}",
        script.outcomes
    );
    (result, script.reached)
}
