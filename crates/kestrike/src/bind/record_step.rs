//! Tests can script individual filesystem calls in mappings record and
//! single-reach hold operations, in the removals and directory syncs of
//! a lab cycle's reset of the soak store, in the publication of the soak's
//! receipt, and in a lay and a removal of the mark of the boot.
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
use std::time::SystemTime;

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
/// and removes the entry there through
/// [`Mappings::remove_in`](super::Mappings::remove_in). Where the mark's name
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
/// ends with no second rename and no directory sync.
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
    /// A [`RecordStep::DirectorySync`] makes its sync, and the next
    /// [`sync_named`] of the thread fails at the calls that hold an errno.
    /// Scripting it at another step panics.
    Behind(Behind),
    /// The step makes its call, so a later outcome for the same step applies
    /// to a later occurrence.
    Pass,
}

#[cfg(test)]
impl Scripted {
    /// The two outcomes of a directory's sync that succeeds over a lost
    /// entry: the next [`sync_named`] fails with `errno` at the setting of
    /// the time, and at the file's sync.
    pub(crate) fn behind(errno: i32) -> [Self; 2] {
        let (none, fails) = (None, Some(errno));
        [(fails, none), (none, fails)].map(|(time, sync)| Self::Behind(Behind { time, sync }))
    }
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
/// step when `directory` has the scripted device and inode, a scripted
/// `Behind` fails the [`sync_named`] that follows, and a scripted `Short`
/// panics.
///
/// `Ok` is no proof that the entries of `directory` stand behind the next
/// boot: a file system whose device failed can answer so over a lost entry.
/// A caller that holds the file it wrote asks again with [`sync_named`], and
/// one behind a removal or an absence, or one that closed its file, syncs
/// with [`sync_entries`].
#[inline(always)]
pub(crate) fn sync_directory(directory: &File) -> io::Result<()> {
    admitted(RecordStep::DirectorySync, Some(directory))?;
    let synced = directory.sync_all();
    // Nothing is asked behind a sync that failed.
    #[cfg(test)]
    if synced.is_err() {
        BEHIND.take();
    }
    synced
}

/// Syncs `directory` and asks the directory itself once more
/// ([`sync_named`]), for an entry that was removed or is absent, or whose
/// file its writer closed.
///
/// # Errors
///
/// The error of the sync, or the one of [`sync_named`].
#[inline(always)]
pub(crate) fn sync_entries(directory: &File) -> io::Result<()> {
    sync_directory(directory)?;
    sync_named(directory)
}

/// Asks the file system once more, right behind the sync of a directory,
/// whether it still keeps what it was given: asks for the modification time
/// of `file`, which an entry of that directory names, to be set to now, and
/// for a sync of `file`.
/// `file` is the descriptor that wrote the file, since a sync through one
/// that was opened behind the write can answer with success over a block
/// that the device refused. A directory has no such writer: `file` can be
/// the synced directory itself ([`sync_entries`]), or a directory that the
/// caller made in it.
///
/// A directory's sync can answer with success over an entry that the file
/// system lost, where the device under it refused a write. Over such losses
/// the sync of `file` was seen to fail on ext4, and the setting of the time
/// on XFS, where the sync behind it could succeed again. So the answer of
/// each call counts, and a caller takes an error of this function as it
/// takes one of the directory's sync.
///
/// The rule for each caller: first sync the containing directory. Then set
/// the time and sync the indicated inode, through the writer's open file
/// description for a written file that its writer still holds; for removal,
/// for absence and for a file that its writer closed, use the directory
/// itself. All three must succeed. This confirms the current state only on a
/// stack that reports loss through these calls; it cannot recover an already
/// lost rename.
///
/// The time can equal the one that stood, or precede it if the clock was
/// set back. No caller relies on a newer one.
///
/// # Errors
///
/// The error of the first call that failed. The sync does not run behind a
/// time that was not set.
#[inline(always)]
pub fn sync_named(file: &File) -> io::Result<()> {
    behind(
        |behind| &mut behind.time,
        || file.set_modified(SystemTime::now()),
    )?;
    behind(|behind| &mut behind.sync, || file.sync_all())
}

/// The errno of each call of one [`sync_named`], or `None` for a call that
/// runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Behind {
    pub(crate) time: Option<i32>,
    pub(crate) sync: Option<i32>,
}

#[cfg(test)]
thread_local! {
    /// What a scripted [`Scripted::Behind`] left for the next
    /// [`sync_named`]. Each call takes its own errno, so one that did not
    /// run leaves its errno here.
    pub(crate) static BEHIND: std::cell::RefCell<Behind> =
        const { std::cell::RefCell::new(Behind { time: None, sync: None }) };
}

/// `admitted` returns the scripted errno for `Errno`, or for `ErrnoOn` when
/// `_directory` matches the scripted device and inode, and `Ok` for `Pass`
/// or an unscripted occurrence of `_at`. For a `Behind` it leaves the two
/// outcomes in `BEHIND` and returns `Ok`. An `ErrnoOn` or a `Behind` with no
/// directory panics, and so does a `Short`. Outside tests `admitted` returns
/// `Ok`.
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
        Some(Scripted::Behind(behind)) => {
            assert!(
                _directory.is_some(),
                "a file's outcome is scripted at {_at:?}"
            );
            BEHIND.set(behind);
        }
        Some(Scripted::Short(_)) => panic!("a short outcome is scripted at {_at:?}"),
        Some(Scripted::Pass) | None => {}
    }
    Ok(())
}

/// Makes `call`, one of the two calls of [`sync_named`], and returns its answer. Where a test scripted an errno for
/// it, that errno is the answer, taken, and `call` is not made. So one `?` serves both answers, and a caller that
/// passed over one would pass over the other.
#[inline(always)]
fn behind(
    _of: impl FnOnce(&mut Behind) -> &mut Option<i32>,
    call: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    #[cfg(test)]
    if let Some(errno) = BEHIND.with_borrow_mut(|behind| _of(behind).take()) {
        return Err(io::Error::from_raw_os_error(errno));
    }
    call()
}

/// The part of `buf` step `at` passes to its call: all of it, or the prefix
/// a test scripted; or the errno a test scripted for it.
#[inline(always)]
fn prefix(_at: RecordStep, buf: &[u8]) -> io::Result<&[u8]> {
    #[cfg(test)]
    match scripted(_at, None) {
        Some(Scripted::Errno(errno)) => return Err(io::Error::from_raw_os_error(errno)),
        Some(Scripted::ErrnoOn { .. } | Scripted::Behind(_)) => {
            panic!("a directory's outcome is scripted at {_at:?}")
        }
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
    let behind = BEHIND.take();
    assert_eq!(
        behind,
        Behind::default(),
        "a scripted call behind a sync was not made"
    );
    (result, script.reached)
}
