//! The ignored case `measure`: inputs, identity and bind, the tape, five phases, release, the judge and `RECORD`.

#[cfg(test)]
mod recovery_tests;

#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };
}

use std::fs::{self, File, OpenOptions};
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use super::super::AbortOnUnwind;
use super::arrival::{self, Arrival, Turn};
use super::binding::{self, Binder, Host, Manifest, OwnerLock, Recorded, Resolved, Unbound};
pub(crate) use super::binding::{cleared, stale_step};
use super::clocked::{Clocks, Provider};
use super::device::{
    Bound, Lent, bound, cell_arena, finish, held_dir, no_iommu_allowed, reported, state_of, unbound,
};
use super::inputs::{Base, Inputs, Reader, USAGE, Workload};
use super::journal::Word;
use super::ops::{Class, Compare, Pattern, Pool};
use super::owner::{
    Cpus, ENGINE_BUDGET, Shape, cpus, dir_identity, recover_held_store, recover_store, startable,
};
use super::phases::{End, Plan, Ran, Step, ended_behind, gated_pooled};
use super::record::{
    Attached, Binding, Ended, JUDGE_LATE, Provenance, Released, Unjudged, busy_relayed, cell_ended,
    identity,
};
use super::samples::Samples;
use super::shape::{Arena, Record, arena_pages};
use super::state;
use super::tape::Tape;
use super::tools::{
    Clock, MEASURES, Pinned, Printed, Reading, TAPE, Tools, Unpinned, built, children_awaited,
    judged, limits_as_errors, sha256_of, taped, threaded, until,
};
use crate::native::Environment;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle;

const BLOCK: usize = 4096;
const NODE_POLL_US: u64 = 50_000;
pub(crate) const NODE_POLL: Duration = Duration::from_micros(NODE_POLL_US);
const FILE_BYTES: u64 = 1 << 20;
const ATTRIBUTE_BYTES: usize = 4096;
pub(crate) const UNSTOPPED: &str = "cell-unstopped";
pub(crate) const BOOT_BYTES: usize = 256;
const LOAD_BYTES: usize = 256;
#[cfg(test)]
pub(crate) const SHIPPED_INSTALL_RUN: usize = 1 << 20;
pub(crate) const UNPUBLISHED: &str = "the samples file was not published";

pub(crate) fn clock_us() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC).map(|ticks| ticks / 1_000)
}

/// An unreadable clock reads as past the limit; a reading equal to the limit is also past it.
pub(crate) fn inside(reading: Option<u64>, limit_us: u64) -> bool {
    reading.is_some_and(|now| now < limit_us)
}

pub(crate) fn load_figures(text: &str) -> Option<String> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let pair = |text: &str, by: char| {
        (text.split_once(by)).is_some_and(|(whole, part)| digits(whole) && digits(part))
    };
    let fields: Vec<&str> = text.strip_suffix('\n')?.split(' ').collect();
    let [one, five, fifteen, tasks, last] = fields.as_slice() else {
        return None;
    };
    let figures = [*one, *five, *fifteen];
    (figures.iter().all(|figure| pair(figure, '.')) && pair(tasks, '/') && digits(last))
        .then(|| figures.join(" "))
}

/// `opened` returns the regular file at `path`, opened for reading, `Ok(None)` where no entry stands at the path's last name, and an error for any other entry. It takes the entry through [`state::unfollowed`], by the directory ahead of the path's last name and that name: the entry is pinned with no link followed at its last name and nothing opened for data, its type is read on the pin, and a regular file is opened through the pin's descriptor path and handed on only where its device and inode are the pin's. An open for data of a device node runs its driver, and one of a FIFO releases a writer that waits on it or waits for one itself, so no entry is opened for data ahead of the read of its type. For an entry of another type that helper hands on the pin, which `opened` refuses by its own read of the type. A path with no directory ahead of its last name, or whose last name is not UTF-8, is an error.
fn opened(path: &Path) -> io::Result<Option<File>> {
    let name = path.file_name().and_then(|name| name.to_str());
    let Some((dir, name)) = path.parent().zip(name) else {
        return Err(io::Error::other("the path names no entry"));
    };
    let Some(file) = state::unfollowed(dir, name)? else {
        return Ok(None);
    };
    match file.metadata()?.is_file() {
        true => Ok(Some(file)),
        false => Err(io::Error::other("the entry is no regular file")),
    }
}

fn within(file: File, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

#[cfg(test)]
fn bounded(path: &Path, limit: usize) -> Option<Vec<u8>> {
    within(opened(path).ok()??, limit)
}

/// `mount` returns the mount id of `file` and whether `file` is the root of that mount. A call that returns 0 and wrote no record reads as one that gave no mount id.
fn mount(file: &File) -> Option<(u64, bool)> {
    let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
    let flags = libc::AT_EMPTY_PATH | libc::AT_NO_AUTOMOUNT;
    let (fd, mask) = (file.as_raw_fd(), libc::STATX_MNT_ID);
    // SAFETY: the path is a NUL-terminated empty string, `file` keeps its descriptor open across the call, and `found` is writable for one `statx` record.
    let result = unsafe { libc::statx(fd, c"".as_ptr(), flags, mask, found.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    // SAFETY: all-zero bytes are a valid `statx` record, so the zeroed record is initialized whether or not the call wrote to it.
    let found = unsafe { found.assume_init() };
    let root = libc::STATX_ATTR_MOUNT_ROOT as u64;
    let known = found.stx_mask & mask != 0 && found.stx_attributes_mask & root != 0;
    known.then_some((found.stx_mnt_id, found.stx_attributes & root != 0))
}

/// Whether `file` stands on a file system of the type `own`. A call that returns 0 and wrote no record reads as another type: no type this file asks for is 0.
fn on(file: &File, own: libc::c_long) -> bool {
    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `file` keeps its descriptor open across the call, and `found` is writable for one `statfs` record.
    if unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: all-zero bytes are a valid `statfs` record, so the zeroed record is initialized whether or not the call wrote to it.
    let found = unsafe { found.assume_init() };
    found.f_type == own
}

/// `base` returns the directory `root`, held by a descriptor that is open for no data, with its mount id, where `root` is no mount root or stands on a file system of the type `own`. The caller keeps the descriptor until it has compared that id with another entry's: the open descriptor holds the root's mount in place, so the id names that mount for as long.
fn base(root: &Path, own: libc::c_long) -> Option<(File, u64)> {
    let flags = libc::O_PATH | libc::O_DIRECTORY;
    let root = (OpenOptions::new().read(true).custom_flags(flags).open(root)).ok()?;
    let (base, mounted) = mount(&root)?;
    (!mounted || on(&root, own)).then_some((root, base))
}

fn shown(root: &Path, own: libc::c_long, path: &Path, limit: usize) -> Option<Vec<u8>> {
    shown_or_absent(root, own, path, limit).ok().flatten()
}

/// `shown_or_absent` is one checked read of the entry at `path` under `root`, with its three answers kept apart. `Ok(Some)` holds the bytes of a regular file that stands on the mount of `root`, `limit` of them at most. `Ok(None)` is an absent entry: no entry stands at the path's last name in the directory the path leads to, so a caller that needs the kernel's own absence hands a path through a directory it holds by [`held_directory`]. Every other outcome is an error: a root that [`base`] does not admit, a link at the last name, an entry of another type, an entry on another mount than the root's, and a file past `limit` or one that does not read. The steps are [`opened`]'s and the comparison of the two mounts, with the root held across it.
pub(crate) fn shown_or_absent(
    root: &Path,
    own: libc::c_long,
    path: &Path,
    limit: usize,
) -> io::Result<Option<Vec<u8>>> {
    shown_where(root, own, path, limit, |_| true)
}

fn shown_where(
    root: &Path,
    own: libc::c_long,
    path: &Path,
    limit: usize,
    admits: impl FnOnce(&File) -> bool,
) -> io::Result<Option<Vec<u8>>> {
    let unshown = |why: &str| io::Error::other(why.to_owned());
    let (_held, base) = base(root, own).ok_or_else(|| unshown("the root shows no mount"))?;
    let Some(file) = opened(path)? else {
        return Ok(None);
    };
    if mount(&file).map(|(id, _)| id) != Some(base) || !admits(&file) {
        return Err(unshown("the entry is on another mount than its root"));
    }
    let read = within(file, limit);
    read.map(Some)
        .ok_or_else(|| unshown("the entry is past its bound or did not read"))
}

pub(crate) fn shown_directory(sys: &Path, dir: &Path) -> io::Result<()> {
    sys_directory(sys, dir).map(drop)
}

fn sys_directory(sys: &Path, dir: &Path) -> io::Result<File> {
    held_directory(sys, libc::SYSFS_MAGIC, dir)
}

/// `held_directory` returns the directory at `dir`, opened with no link followed at its last name, where it stands on the mount of `root`, a root that [`base`] admits for the file system type `own`. A name looked up through the returned descriptor is looked up in that directory, whatever `dir` names later, so a name that is missing there is missing from a directory of the root's mount.
pub(crate) fn held_directory(root: &Path, own: libc::c_long, dir: &Path) -> io::Result<File> {
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let opened = (OpenOptions::new().read(true).custom_flags(flags)).open(dir)?;
    let found = base(root, own).zip(mount(&opened));
    match found.is_some_and(|((_held, base), (id, _))| base == id) {
        true => Ok(opened),
        false => Err(io::Error::other("the directory is on another mount")),
    }
}

/// `shown_attribute` checks and reads `path` through the same descriptor. The descriptor must share `sys`'s mount. If `sys` is a mount root, its filesystem must be sysfs.
pub(crate) fn shown_attribute(sys: &Path, path: &Path) -> Option<String> {
    let bytes = shown(sys, libc::SYSFS_MAGIC, path, ATTRIBUTE_BYTES)?;
    Some(String::from_utf8(bytes).ok()?.trim().to_owned())
}

pub(crate) fn shown_identity(sys: &Path, path: &Path) -> Option<String> {
    let bytes = shown(sys, libc::SYSFS_MAGIC, path, ATTRIBUTE_BYTES)?;
    let mut field = String::from_utf8(bytes).ok()?;
    if field.ends_with('\n') {
        field.pop();
    }
    field.truncate(field.trim_end_matches(' ').len());
    Some(field)
}

pub(crate) fn load_of(proc: &Path, source: &Path) -> Option<String> {
    let bytes = shown(proc, libc::PROC_SUPER_MAGIC, source, LOAD_BYTES)?;
    load_figures(std::str::from_utf8(&bytes).ok()?)
}

fn load() -> Option<String> {
    let source = Path::new(super::record::LOAD_SOURCE);
    load_of(source.parent()?, source)
}

pub(crate) fn tagged(out: &mut impl Write, tag: &str, text: &str) -> io::Result<()> {
    let line = format!("\n{tag} {text}\n");
    out.write_all(line.as_bytes()).and_then(|()| out.flush())
}

fn usage(why: &str) -> i32 {
    super::said::said(format_args!("measure: {why}\n{USAGE}"));
    2
}

pub(crate) fn regular(path: &Path) -> io::Result<Vec<u8>> {
    binding::read_bytes(path, FILE_BYTES, |_| true)
}

fn unread(short: &str, path: &Path, error: &io::Error) -> String {
    let kind = error.kind();
    let rule = format!(
        "a regular file of at most {FILE_BYTES} bytes, its last name no symbolic link: the read gave {kind:?}"
    );
    Reader::refused(short, &path.display().to_string(), &rule)
}

fn recorded(path: &Path) -> Result<Record, String> {
    let bytes = regular(path).map_err(|error| unread("SHAPE", path, &error))?;
    Record::parse(&bytes)
}

pub(crate) fn shaped(
    named: Option<&Path>,
    kind: &str,
    (clock, rated): (Provider, Option<&binding::Rated>),
) -> Result<Option<Record>, String> {
    let selected = Record::selected(kind, rated)?;
    match named {
        Some(path) => recorded(path).map(Some),
        None => Ok(selected.map(|record| paced(record, kind, clock))),
    }
}

/// Lays the journal of `word` into the shape of `plan`, and holds the restart's span to twice the checkpoint that the plan's recovery share writes.
pub(crate) fn journal_laid(
    word: Word,
    plan: &mut Plan,
    (kind, end): (&str, End),
) -> Result<(), String> {
    if word == Word::Closed {
        return Ok(());
    }
    let record = plan.shape.record.take();
    plan.shape.record = Some(Record::journaled(record, plan.shape.concurrency, kind));
    let refused = |rule: &str| Reader::refused(Word::VARIABLE, "plan", rule);
    let share = plan
        .shape
        .recovery_share()
        .map_err(|error| refused(&error))?;
    let floor = super::journal::restart_floor_s(plan.population, (share.bytes, share.interval));
    let floor = floor.ok_or_else(|| refused("a recovery share of some bytes"))?;
    if end == End::Refill && plan.restart_span_s < floor {
        return Err(refused(&format!(
            "a workload whose durations.restart_span_s is {floor} or more: twice the checkpoint of {} objects over the plan's recovery share",
            plan.population
        )));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn attribute_within(path: &Path, limit: usize) -> Option<String> {
    let bytes = bounded(path, limit)?;
    Some(String::from_utf8(bytes).ok()?.trim().to_owned())
}

pub(crate) fn placed(dir: &Path) -> bool {
    let standing = (dir.ancestors()).find(|level| fs::symlink_metadata(level).is_ok());
    let resolved = standing.and_then(|level| fs::canonicalize(level).ok());
    outside_run(dir) && resolved.is_some_and(|level| outside_run(&level))
}

pub(crate) fn outside_run(path: &Path) -> bool {
    !(path.starts_with("/run") || path.starts_with("/var/run"))
}

#[cfg(test)]
pub(crate) fn owner_apart(owner: u32, overflow: Option<&str>) -> bool {
    let digits = overflow.and_then(|text| text.strip_suffix('\n'));
    let digits = digits.filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()));
    let id = digits.and_then(|digits| digits.parse::<u32>().ok());
    id.is_some_and(|id| id != owner && id != 0)
}

pub(crate) fn state_rule(dir: &Path, owner: u32) -> Result<(), String> {
    let meta = fs::symlink_metadata(dir).map_err(|error| format!("{:?}", error.kind()))?;
    if !meta.is_dir() || meta.uid() != owner || meta.mode() & 0o7777 != 0o700 {
        return Err("a directory of mode 0700 that the command's user owns".to_owned());
    }
    let canonical = fs::canonicalize(dir).map_err(|error| format!("{:?}", error.kind()))?;
    if !outside_run(&canonical) {
        return Err("a directory outside /run".to_owned());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Device {
    pub(crate) serial: String,
    pub(crate) namespace: String,
    pub(crate) size: u64,
    pub(crate) step: Binding,
    pub(crate) bound: Option<Recorded>,
    pub(crate) resolved: Option<Resolved>,
    pub(crate) boot: String,
}

/// `mark` returns `Ok` where a custody mark that holds `boot` stands behind the call. An entry that already holds
/// `boot` stays as it is, this owner's and another writer's alike. An owner's mark of other bytes and a stale
/// mark are removed first, and the mark is then installed by [`state::lodged_held`], which keeps an entry that
/// stands at the name. Another writer's entry of other bytes stays and the call returns the error that
/// [`state::replaced`] reads true for.
pub(crate) fn mark(state: &Path, boot: &str) -> io::Result<()> {
    let bytes = boot.as_bytes();
    let holds = || {
        let held = state::read_bounded(state, UNSTOPPED, BOOT_BYTES)?;
        Ok::<_, io::Error>(held.as_deref() == Some(bytes))
    };
    if state::own(state, UNSTOPPED)? && !holds()? {
        state::remove_own(state, UNSTOPPED)?;
    }
    if holds()? {
        return state::sync_directory(state);
    }
    unstale(state, boot)?;
    match state::lodged_held(state, UNSTOPPED, bytes).map_err(|unlodged| unlodged.error)? {
        true => Ok(()),
        false if holds()? => Ok(()),
        false => Err(state::another(state, UNSTOPPED)),
    }
}

/// `unstale` unlinks a stale mark through [`state::remove_read`], so it unlinks the file whose bytes it read.
fn unstale(state: &Path, boot: &str) -> io::Result<()> {
    state::remove_read(state, UNSTOPPED, BOOT_BYTES, |held| stale(held, boot)).map(drop)
}

/// A stale mark holds the well-formed id of another boot than the well-formed `boot`.
fn stale(held: &[u8], boot: &str) -> bool {
    held != boot.as_bytes() && well_formed(held) && well_formed(boot.as_bytes())
}

fn well_formed(boot: &[u8]) -> bool {
    let hex = |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte);
    let placed = |(at, byte): (usize, &u8)| match at {
        8 | 13 | 18 | 23 => *byte == b'-',
        _ => hex(byte),
    };
    boot.len() == 36 && boot.iter().enumerate().all(placed)
}

/// The standing refusal of a stop mark that holds the running boot's id.
pub(crate) const UNPROVEN: &str =
    "a driver's stop was unproven in this boot: reboot the host before the next bind";

/// Where a refusal of the custody check stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// At the mark's own name: the entry there, or the state directory where it did not open or did not list, which the refusal's line words behind that name.
    Own,
    /// At an entry at a name that a removal set the mark aside to, which the refusal's line names by its path.
    Aside,
}

/// A refusal of the custody check, from one pass of it ([`judged_mark`]). It carries what each reader of the check decides by, so none asks the marks a second time for what this pass answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    /// Whether the entry that refuses holds the running boot's id.
    pub(crate) current: bool,
    pub(crate) place: Place,
    /// The refusal's line, as [`marked`] gives it.
    pub(crate) line: String,
}

impl Refusal {
    /// Whether the refusal is of a mark of the running boot at the mark's own name, in a boot whose id `boot` is well formed: the one refusal that the owner's proof of a quiet controller answers ([`binding::quiet`]). The check judges each entry at a name aside ahead of the mark's own name, so where this reads true the pass turned down no entry aside. In the head form both reads of that name then found the mark: the check hands its own read of the name to the admission's judgment, and a pass whose two reads disagree, in either direction, is refused as a disagreement, which reads false here.
    pub(crate) fn own_mark(&self, boot: &str) -> bool {
        self.current && self.place == Place::Own && well_formed(boot.as_bytes())
    }
}

/// `judged_mark` is the custody check: `Ok` says whether a stale mark stands at the mark's own name, where no entry refuses at that name or at a name that a removal set the mark aside to. The cell's own read judges the entry at the mark's own name first. It refuses at once an entry there that does not read, one whose bytes are neither `boot` nor a boot's id, and one that holds another boot's id where `boot` is no boot's id. An entry that equals `boot` byte for byte is a mark of the running boot also where `boot` is malformed, and it is not refused at once. Behind that reading and every other of that name, an owner's admission is asked for its judgment of the directory ([`binding::unmarked_boot`]): each entry at a name aside, and then the entry at the mark's own name once more, by the admission's one rule. So an entry at a name aside that the judgment turns down refuses ahead of a mark of the running boot at the mark's own name, which refuses by the standing words where the judgment turned nothing down ahead of it. The judgment is handed whether this function's own read found a mark of the running boot at the mark's own name. In the head form both reads of that name must agree on such a mark: where both found it, the pass refuses it by the standing words as a mark of the running boot at its own name, the one refusal that entitles to the owner's proof; where the own read found it and the admission turns nothing down, since the entry went or another took its place between the two reads, and where the own read found none and the admission finds one, the pass is refused as a disagreement of the two reads, as no mark of the running boot. So this function's closing words, the standing refusal on its own read alone, are reached in the start form alone. The stale mark that `Ok` reports is the own read's in both forms. A stale mark at a name aside is not turned down and stays where it stands. The start form of the binding file holds no admission to ask: its `unmarked_boot` lists the directory and refuses each entry at a name aside, a stale mark among them, with the entry unread (`aside_unjudged`), and it judges no entry at the mark's own name, for which this function's own read decides.
///
/// # Errors
///
/// The refusal, which says whether the entry that refuses holds the running boot's id, where it stands, and its line: the cell's standing words for the entry at the mark's own name, and for an entry at a name aside a line that names the entry's path, with the standing words behind it for a mark of the running boot.
pub(crate) fn judged_mark(state: &Path, boot: &str) -> Result<bool, Refusal> {
    let own = |current: bool, line: String| Refusal {
        current,
        place: Place::Own,
        line,
    };
    let failed = |error: io::Error| own(false, format!("{UNSTOPPED}: {error}"));
    let stale = match state::read_bounded(state, UNSTOPPED, BOOT_BYTES).map_err(failed)? {
        None => Some(false),
        Some(held) if held == boot.as_bytes() => None,
        Some(held) if !well_formed(&held) => {
            let unformed = format!(
                "{UNSTOPPED} holds no boot's id: reboot the host before the next bind and remove the file"
            );
            return Err(own(false, unformed));
        }
        Some(_) if !well_formed(boot.as_bytes()) => {
            let unbooted = format!(
                "{UNSTOPPED} stands and the host's boot id is malformed: reboot the host before the next bind"
            );
            return Err(own(false, unbooted));
        }
        Some(_) => Some(true),
    };
    binding::unmarked_boot(state, boot, stale.is_none())?;
    stale.ok_or_else(|| own(true, UNPROVEN.to_owned()))
}

fn stale_mark(state: &Path, boot: &str) -> Result<bool, String> {
    judged_mark(state, boot).map_err(|refusal| refusal.line)
}

/// The words, behind the entry's path, by which the start form's check refuses an entry at a name that a removal sets the stop mark aside to. They say what that form knows and no more: that the build did not read the entry, that the line clears no bind, here or in another state directory, and hands no device back, that a removal of the stop mark takes the entry's name, and that the entry stays. The form read nothing of the entry, so the words call it neither stale nor a mark of this boot, and they name no way on: where the entry is a mark of this boot, the device may still write into the host's memory, and a directory that lacks the entry shows nothing of that. The first two stand first because a record holds a bounded part of a line (`TEXT_LIMIT` of `cell/record.rs`), so behind a long path the clauses on the name and on the entry's stay are the ones that are cut.
#[cfg(test)]
const UNJUDGED: &str = "this build did not read it; this line is no clearance to bind, here or in another state directory, and no handback of a device; a removal of the stop mark takes this name; the entry stays";

/// `aside_unjudged` is the start form's answer for the names that a removal sets the stop mark aside to: the start commit's crate holds no admission, so the start form of the binding file judges no entry's bytes and returns this function's answer from its `unmarked_boot`. It lists the directory at `state` and refuses an entry at such a name ([`state::set_aside`] over [`UNSTOPPED`]), whatever boot the entry names and whatever it holds, with no read of the entry. A removal that ended between its rename and its unlink leaves the entry that it was removing at such a name alone, a mark of this boot or a stale one, so a start that read the mark's own name alone would go on beside a stop that may not be proven. It passes a directory that lists and holds no such name: an entry at the removal name of another record, as `cell-open.<ordinal>.<pid>.aside`, is none. The head form asks an owner's admission in this function's place, and its build compiles the function for its cases alone.
///
/// # Errors
///
/// The refusal, which reads no mark of the running boot, since the entry's bytes are not read, and its line: at the entry, its path, with [`UNJUDGED`] behind it. That path is the name as the listing gave it, behind the path that `state` resolved to ahead of the listing, or behind `state` as given where it did not resolve. The resolution is a walk of its own, apart from the one that the listing opens the directory by, so the path can name another directory than the one that was listed, where `state` came to lead elsewhere between the two. A directory that does not open or does not list is refused by the system's error behind [`UNSTOPPED`]: a listing that was not made shows no name free of an entry.
#[cfg(test)]
pub(crate) fn aside_unjudged(state: &Path) -> Result<(), Refusal> {
    use std::os::unix::ffi::OsStrExt;
    let refused = |place: Place, line: String| Refusal {
        current: false,
        place,
        line,
    };
    let unlisted = |error: io::Error| {
        let line = format!("{UNSTOPPED}: the state directory: {error}");
        refused(Place::Own, line)
    };
    let held = fs::canonicalize(state).unwrap_or_else(|_| state.to_owned());
    for entry in fs::read_dir(state).map_err(unlisted)? {
        let name = entry.map_err(unlisted)?.file_name();
        if state::set_aside(name.as_bytes(), UNSTOPPED) {
            let entry = held.join(name);
            let line = format!("{}: {UNJUDGED}", entry.display());
            return Err(refused(Place::Aside, line));
        }
    }
    Ok(())
}

/// `marked` preserves the stop mark. When a mark exists, at the mark's own name or at a name that a removal set it aside to, `marked` returns an error if the stored ID matches `boot` or either ID is malformed, and for an entry at a name aside that an owner's admission turns down for another cause ([`judged_mark`]). It returns an error as well where the state directory does not open or does not list, in the head form where the check's two reads of the mark's own name disagree, and in the start form for each entry at a name aside.
pub(crate) fn marked(state: &Path, boot: &str) -> Result<(), String> {
    stale_mark(state, boot).map(drop)
}

/// `carried` is a start's read of the stop mark ahead of its owner, made by one pass of the custody check ([`judged_mark`]). Where the pass refuses a well-formed mark of the running boot, at the mark's own name or at a name that a removal set it aside to, that mark is carried, untouched, to the owner's own read ([`binding::quiet`]), which lifts a mark at its own name behind the proof alone and refuses, ahead of the proof, beside an entry at a name aside that the check turns down: the answer is `Ok` with [`marked`]'s line for that mark, for whatever may not run under such a mark. The pass gives its first refusal and no more, so beside such a mark an entry that it turns down first, or a read that failed, is the answer, and nothing is carried. Every other reading is [`marked`]'s: `Ok(None)` for no mark and for a stale one, and its refusal for a malformed mark, an unread one and a mark that equals a malformed boot id. The read writes nothing.
pub(crate) fn carried(state: &Path, boot: &str) -> Result<Option<String>, String> {
    match judged_mark(state, boot) {
        Err(refusal) if refusal.current && well_formed(boot.as_bytes()) => Ok(Some(refusal.line)),
        read => read.map(|_| None).map_err(|refusal| refusal.line),
    }
}

/// The host's overcommit setting for hugepages, under its proc.
const OVERCOMMIT: &str = "sys/vm/nr_overcommit_hugepages";
/// The directory of the host's hugepage sizes, under its sys, and the two counts of a size that stand outside its reserved pool.
const HUGEPAGE_SIZES: &str = "kernel/mm/hugepages";
const OUTSIDE_POOL: [&str; 2] = ["nr_overcommit_hugepages", "surplus_hugepages"];

/// `hugepages_pooled` returns `Ok` where every hugepage of the host stands in a reserved pool: the overcommit setting reads 0, and each size's overcommit and surplus counts read 0. An owner with no IOMMU behind its volume starts only on such a host: a killed owner's hugepages then return to a pool and to no other use, which bounds what its controller can still write between the kill and the close of its device file to memory that one later owner maps. A count above 0, a count that cannot be read and a host that lists no size are refused, each by its name.
pub(crate) fn hugepages_pooled(host: &Host) -> Result<(), String> {
    let (sys, proc) = (host.sys(), host.proc());
    let refused = |name: &dyn std::fmt::Display, read: Option<u64>| match read {
        Some(0) => Ok(()),
        Some(count) => Err(format!("hugepages: {name} reads {count}, above 0")),
        None => Err(format!("hugepages: {name} cannot be read as a count")),
    };
    let counted = |root: &Path, own: libc::c_long, path: &Path| -> Option<u64> {
        let bytes = shown(root, own, path, ATTRIBUTE_BYTES)?;
        std::str::from_utf8(&bytes).ok()?.trim().parse().ok()
    };
    let setting = counted(proc, libc::PROC_SUPER_MAGIC, &proc.join(OVERCOMMIT));
    refused(&OVERCOMMIT, setting)?;
    let sizes = sys.join(HUGEPAGE_SIZES);
    let listed = shown_directory(sys, &sizes).and_then(|()| fs::read_dir(&sizes));
    let mut names: Vec<_> = match listed.and_then(Iterator::collect::<io::Result<Vec<_>>>) {
        Ok(entries) => entries.iter().map(fs::DirEntry::file_name).collect(),
        Err(_) => return Err(format!("hugepages: {HUGEPAGE_SIZES} cannot be listed")),
    };
    names.sort();
    if names.is_empty() {
        return Err(format!("hugepages: {HUGEPAGE_SIZES} lists no size"));
    }
    for size in names {
        for count in OUTSIDE_POOL {
            let read = counted(sys, libc::SYSFS_MAGIC, &sizes.join(&size).join(count));
            let named = format!("{}/{count}", size.to_string_lossy());
            refused(&named, read)?;
        }
    }
    Ok(())
}

pub(crate) trait Reads {
    fn host(&self) -> &Host;

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String>;

    fn resolved(&self, serial: &str) -> Result<Resolved, String>;

    fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        self.resolved(serial).map_err(Unlocated::told)
    }
}

/// `Unlocated` carries the resolver's failure text and the fields [`located_by`] uses to classify the failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unlocated {
    pub(crate) answer: String,
    /// `NotFound` and `Namespaces(0)` set `absent`: either answer can occur while the kernel driver lists a controller.
    pub(crate) absent: bool,
    pub(crate) unread: Option<String>,
}

impl Unlocated {
    pub(crate) fn told(answer: String) -> Self {
        let absent = matches!(answer.as_str(), "NotFound" | "Namespaces(0)");
        let named = answer.strip_prefix("Attribute(\"");
        let unread = named.and_then(|name| name.strip_suffix("\")"));
        let unread = unread.map(str::to_owned);
        Self {
            answer,
            absent,
            unread,
        }
    }
}

/// `Unlocated::unread` holds `MODEL` when the resolver could not read a controller's model.
pub(crate) const MODEL: &str = "model";
pub(crate) const PAIR: &str = "vendor and device";
pub(crate) const MODEL_OR_PAIR: &str = "model or PCI pair";
pub(crate) const CONTROLLERS: &str = "controllers";

struct Listing<'a> {
    sys: PathBuf,
    ahead: Ahead<'a>,
}

impl Listing<'_> {
    fn directory(&self, entry: &Path) -> io::Result<File> {
        if !(self.ahead)() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let dir = fs::canonicalize(entry)?;
        if !dir.starts_with(&self.sys) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let opened = sys_directory(&self.sys, &dir)?;
        let held = fs::read_link(Self::anchored(&opened))?;
        if !held.starts_with(&self.sys) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(opened)
    }

    fn anchored(dir: &File) -> PathBuf {
        PathBuf::from(format!("/proc/thread-self/fd/{}", dir.as_raw_fd()))
    }

    fn entries(&self, dir: &File, mut read: impl FnMut(&Path) -> Option<bool>) -> Option<bool> {
        if !(self.ahead)() {
            return None;
        }
        fs::read_dir(Self::anchored(dir))
            .ok()?
            .try_fold(false, |any, entry| {
                if !(self.ahead)() {
                    return None;
                }
                let found = read(&entry.ok()?.path())?;
                Some(any || found)
            })
    }

    fn without(&self, dir: &File, name: &str) -> Option<bool> {
        if !(self.ahead)() {
            return None;
        }
        let path = Self::anchored(dir);
        let parent = name
            .split_once('/')
            .map(|(part, name)| (path.join(part), name));
        let (dir, name) = if let Some((parent, name)) = parent {
            let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
            match OpenOptions::new()
                .read(true)
                .custom_flags(flags)
                .open(parent)
            {
                Ok(queue) if mount(&queue)?.0 == mount(dir)?.0 => (Some(queue), name),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Some(true),
                _ => return None,
            }
        } else {
            (None, name)
        };
        if !(self.ahead)() {
            return None;
        }
        let at = dir.as_ref().map_or(path, Self::anchored);
        match fs::symlink_metadata(at.join(name)) {
            Ok(_) => Some(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(true),
            Err(_) => None,
        }
    }

    fn missing(&self, host: &Host, name: &str, bdf: &str) -> Option<bool> {
        let class = self.directory(&self.sys.join("class/nvme")).ok()?;
        let pair = || {
            let function = self
                .directory(&self.sys.join("bus/pci/devices").join(bdf))
                .ok()?;
            Some(self.without(&function, "vendor")? | self.without(&function, "device")?)
        };
        let model = |entry: &File| self.without(entry, MODEL);
        let by_controller = |probe: &dyn Fn(&File, &Path) -> Option<bool>| {
            self.entries(&class, |entry| {
                let dir = self.directory(entry).ok()?;
                let function = self.directory(&Self::anchored(&dir).join("device")).ok()?;
                let path = fs::read_link(Self::anchored(&function)).ok()?;
                if path.file_name() != Some(bdf.as_ref()) {
                    return Some(false);
                }
                probe(&dir, entry)
            })
        };
        match name {
            CONTROLLERS | "serial" => {
                let missing = self.entries(&class, |entry| {
                    let dir = self.directory(entry).ok()?;
                    let absent = self.without(&dir, "serial")?;
                    if !absent
                        && (!(self.ahead)()
                            || shown_identity(&self.sys, &Self::anchored(&dir).join("serial"))
                                .is_none())
                    {
                        return None;
                    }
                    Some(absent)
                })?;
                Some(if name == CONTROLLERS {
                    !missing
                } else {
                    missing
                })
            }
            MODEL => by_controller(&|dir, _| model(dir)),
            MODEL_OR_PAIR => {
                let (want_model, (vendor, device)) = host.untyped_identity()?;
                by_controller(&|dir, _| {
                    let model_missing = model(dir)?;
                    if !model_missing
                        && (!(self.ahead)()
                            || shown_identity(&self.sys, &Self::anchored(dir).join(MODEL))
                                .as_deref()
                                != Some(want_model))
                    {
                        return Some(false);
                    }
                    let function = self
                        .directory(&self.sys.join("bus/pci/devices").join(bdf))
                        .ok()?;
                    let pci = Self::anchored(&function);
                    let absent_or_expected = |name, expected| {
                        let missing = self.without(&function, name)?;
                        let matches = missing
                            || ((self.ahead)()
                                && shown_attribute(&self.sys, &pci.join(name)).and_then(|read| {
                                    read.strip_prefix("0x")
                                        .and_then(|value| u16::from_str_radix(value, 16).ok())
                                }) == Some(expected));
                        Some((missing, matches))
                    };
                    let (vendor_missing, vendor_ok) = absent_or_expected("vendor", vendor)?;
                    let (device_missing, device_ok) = absent_or_expected("device", device)?;
                    Some(
                        vendor_ok
                            && device_ok
                            && (model_missing || vendor_missing || device_missing),
                    )
                })
            }
            "nsid" | "size" | "queue/logical_block_size" => by_controller(&|dir, entry| {
                let prefix = format!("{}n", entry.file_name()?.to_str()?);
                self.entries(dir, |entry| {
                    let is_namespace = entry
                        .file_name()?
                        .to_str()?
                        .strip_prefix(&prefix)
                        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
                    if is_namespace {
                        self.without(&self.directory(entry).ok()?, name)
                    } else {
                        Some(false)
                    }
                })
            }),
            PAIR => pair(),
            _ => Some(false),
        }
    }
}

pub(crate) fn unlisted(host: &Host, name: &str, bdf: &str, ahead: Ahead<'_>) -> bool {
    if !ahead() {
        return false;
    }
    fs::canonicalize(host.sys())
        .ok()
        .is_some_and(|sys| Listing { sys, ahead }.missing(host, name, bdf) == Some(true))
}

pub(crate) fn located_by(
    located: impl Fn() -> Result<Resolved, Unlocated>,
    unlisted: impl Fn(&str) -> bool,
    ahead: Ahead<'_>,
) -> Result<Resolved, (String, bool)> {
    let classify = |error: Unlocated| match (error.absent, error.unread.as_deref()) {
        (true, _) => (error.answer, true),
        (false, Some(_)) if !ahead() => (
            format!(
                "the read's window ended before checking the listing: {}",
                error.answer
            ),
            true,
        ),
        (false, Some(name)) => (error.answer, unlisted(name)),
        (false, None) => (error.answer, false),
    };
    match located() {
        Err(first) if !first.absent && first.unread.is_some() => {
            let (answer, listing) = classify(first);
            if listing || !ahead() {
                Err((answer, listing))
            } else {
                located().map_err(classify)
            }
        }
        read => read.map_err(classify),
    }
}

pub(crate) trait Steps: Reads {
    fn attached(&self, kind: &str) -> Result<(), String>;

    fn state_dir(&self) -> &Path;

    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound>;

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured>;

    /// `release` checks the record for `serial` against `whole` when supplied, restores the device, and removes the record. `left` bounds the wait for device identity after `release` binds the kernel driver.
    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String>;
}

/// A release reads the caller's remaining time when it begins waiting for device identity after binding the kernel driver. For `nvme` and `hdd`, `release` checks any absolute deadline in `left` before the first write and each subsequent control write. It rejects the write if the clock is unreadable or reads at or past the deadline.
pub(crate) type Left<'l> = &'l dyn ReleaseBudget;

pub(crate) trait ReleaseBudget {
    fn remaining(&self) -> Duration;

    fn absolute(&self) -> Option<ReadDeadline<'_>> {
        None
    }
}

impl<F: Fn() -> Duration> ReleaseBudget for F {
    fn remaining(&self) -> Duration {
        self()
    }
}

impl ReleaseBudget for ReadDeadline<'_> {
    fn remaining(&self) -> Duration {
        left_of((self.clock)(), self.end)
    }

    fn absolute(&self) -> Option<ReadDeadline<'_>> {
        Some(*self)
    }
}

/// `Ahead` returns true while the caller's clock precedes its deadline. An `nvme` or `hdd` release checks `Ahead` before each write to a driver control file or `driver_override`. When restoring the saved override requires an identity read, the release also checks `Ahead` on each poll and after the read. An absolute deadline in `Left` takes precedence over `Ahead`.
pub(crate) type Ahead<'a> = &'a dyn Fn() -> bool;

/// `NO_END` is the `Ahead` that always returns true. An absolute deadline in `Left` takes precedence over it.
pub(crate) const NO_END: Ahead<'static> = &|| true;

/// The time ahead of `limit_us` that a release leaves for the read of the block node behind it: two polls of that read.
const NODE_RESERVE_US: u64 = 100_000;
const NODE_RESERVE: Duration = Duration::from_micros(NODE_RESERVE_US);

/// `left_of` is what `reading` leaves of `limit_us`, less `NODE_RESERVE`. An unread clock leaves no time.
pub(crate) fn left_of(reading: Option<u64>, limit_us: u64) -> Duration {
    until(reading, limit_us).saturating_sub(NODE_RESERVE)
}

pub(crate) type Kind<'k> = &'k dyn Fn(Binder) -> Result<Box<dyn Steps>, String>;

pub(crate) fn ebs(binder: Binder) -> Result<Box<dyn Steps>, String> {
    Ok(Box::new(binder))
}

impl Reads for Host {
    fn host(&self) -> &Host {
        self
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        binding::held(lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        Host::resolved(self, serial)
    }

    fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        Host::located(self, serial)
    }
}

impl Reads for Binder {
    fn host(&self) -> &Host {
        Binder::host(self)
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        binding::held(lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        Binder::host(self).resolved(serial)
    }

    fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        Binder::host(self).located(serial)
    }
}

impl Steps for Binder {
    fn attached(&self, kind: &str) -> Result<(), String> {
        binding::attached(kind)
    }

    fn state_dir(&self) -> &Path {
        Binder::state_dir(self)
    }

    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        Binder::bind(self, serial, manifest, allow_no_iommu)
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        bound(state, binding, boot, cpus)
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        Binder::release(self, serial, whole, left)
    }
}

/// `device` is the probe of a command that refuses a stop mark of the running boot: [`device_by`] with [`marked`] as its read of the mark.
pub(crate) fn device(inputs: &Base, kind: &dyn Reads, lock: &OwnerLock) -> Result<Device, String> {
    device_of(inputs, None, kind, lock)
}

/// When `admitted` is `Some`, `device_of` returns an error if the node's serial, or the serial in the record of a
/// volume bound in this boot, differs from it.
pub(crate) fn device_of(
    inputs: &Base,
    admitted: Option<&str>,
    kind: &dyn Reads,
    lock: &OwnerLock,
) -> Result<Device, String> {
    device_by(inputs, admitted, kind, lock, marked)
}

/// `device_started` is a start's probe. It carries a well-formed mark of the running boot to the owner's read ([`carried`]), and under such a mark it answers the reuse of the standing binding alone: any other step, and a probe that fails, is refused by the mark's standing line, so no bind runs under the mark.
pub(crate) fn device_started(
    inputs: &Base,
    kind: &dyn Reads,
    lock: &OwnerLock,
) -> Result<Device, String> {
    let mut under = None;
    let read = |state: &Path, boot: &str| {
        under = carried(state, boot)?;
        Ok(())
    };
    match device_by(inputs, None, kind, lock, read) {
        Ok(device) => reused_under(under, device),
        Err(why) => Err(under.unwrap_or(why)),
    }
}

/// `reused_under` holds a start's admitted `device` to the rule of a mark of the running boot, which `standing` carries as its refusal's line: under such a mark the start goes on with the reuse of the standing binding alone, so no bind runs under it.
pub(crate) fn reused_under(standing: Option<String>, device: Device) -> Result<Device, String> {
    match standing {
        Some(standing) if device.step != Binding::Reuse => Err(standing),
        _ => Ok(device),
    }
}

/// `device_by` probes the run's device under the owner lock, with `read` as its read of the stop mark, made in the directory the command holds ahead of the device's discovery.
fn device_by(
    inputs: &Base,
    admitted: Option<&str>,
    kind: &dyn Reads,
    lock: &OwnerLock,
    read: impl FnOnce(&Path, &str) -> Result<(), String>,
) -> Result<Device, String> {
    let same = |serial: &str| match admitted {
        Some(admitted) if admitted != serial => Err(format!(
            "the volume's serial reads {serial:?}, and KESTRIKE_CELL_ADMITTED_SERIAL names another"
        )),
        _ => Ok(()),
    };
    let host = kind.host();
    let namespace = (inputs.device.file_name())
        .and_then(|name| name.to_str())
        .ok_or("the device's name")?
        .to_owned();
    let (instance, boot) = host.instance_and_boot().ok_or("the host's identity")?;
    // A launch's base spells the directory its start holds, so the stop mark is read in that directory.
    let state = match inputs.launch {
        Some(_) => inputs.state.clone(),
        None => binding::held_state(lock),
    };
    read(&state, &boot)?;
    binding::discard_vacant(lock).map_err(|refused| format!("the mappings file: {refused}"))?;
    let held = kind.held(lock, (&instance, &boot))?;
    let named = host.sys().join("block").join(&namespace);
    if let Some((nvme, true)) = &held {
        same(nvme.serial())?;
        if let Err(error) = shown_directory(host.sys(), &host.sys().join("block")) {
            return Err(format!("the block listing: {:?}", error.kind()));
        }
        match fs::symlink_metadata(&named) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(format!(
                    "{namespace} is a live node beside the bound volume"
                ));
            }
            Err(error) => return Err(format!("{namespace}: {:?}", error.kind())),
        }
        if !host.on_vfio(nvme.bdf()) {
            return Err(format!(
                "the recorded controller {} is off vfio-pci beside the bound volume",
                nvme.bdf()
            ));
        }
        return Ok(Device {
            serial: nvme.serial().to_owned(),
            namespace,
            size: nvme.capacity(),
            step: Binding::Reuse,
            bound: Some(nvme.clone()),
            resolved: None,
            boot,
        });
    }
    let serial = shown_attribute(host.sys(), &named.join("device/serial"));
    let serial = serial.ok_or("the serial is unreadable")?;
    same(&serial)?;
    let controller =
        (kind.resolved(&serial)).map_err(|error| format!("the controller: {error}"))?;
    if controller.namespace() != namespace {
        return Err(format!("the serial resolves to {}", controller.namespace()));
    }
    let step = match &held {
        None => Binding::Bind,
        Some((nvme, _)) => stale_step(host.on_kernel(controller.bdf()), nvme.serial() == serial),
    };
    Ok(Device {
        serial,
        namespace,
        size: controller.capacity(),
        step,
        bound: held.map(|(nvme, _)| nvme),
        resolved: Some(controller),
        boot,
    })
}

pub(crate) fn fits(bytes: u64, size: u64) -> bool {
    bytes
        .checked_add(BLOCK as u64)
        .is_some_and(|end| end <= size)
}

pub(crate) fn fitted(bytes: u64, size: u64) -> Result<(), String> {
    let rule = format!("at least {BLOCK} bytes below the device's size, {size} bytes");
    Reader::held("BYTES", bytes, &rule, fits(bytes, size))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unclaimed {
    Refused(String),
    Left(String),
    /// `admit_by` refuses the command for both `Unresolved` and `Refused`. `claimed_by` keeps the claim's mark for
    /// both `Unresolved` and `Left`.
    Unresolved(String),
}

impl Unclaimed {
    pub(crate) fn why(&self) -> &str {
        match self {
            Unclaimed::Refused(why) | Unclaimed::Left(why) | Unclaimed::Unresolved(why) => why,
        }
    }
}

pub(crate) fn claim_kind(
    linked: io::Result<()>,
    mut sync: impl FnMut() -> io::Result<()>,
    unlink: impl FnOnce() -> io::Result<()>,
) -> Result<bool, Unclaimed> {
    let name = super::record::IDENTITY;
    match linked {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(error) => return Err(Unclaimed::Refused(error.to_string())),
    }
    let Err(unsynced) = sync() else {
        return Ok(true);
    };
    let unproven = |left: io::Error| {
        Unclaimed::Left(format!(
            "{name} was linked and unsynced, and its removal is unproven: {unsynced}; {left}"
        ))
    };
    Err(match unlink() {
        Ok(()) => match sync() {
            Ok(()) => Unclaimed::Refused(format!(
                "{name} was linked, unsynced and removed again: {unsynced}"
            )),
            Err(left) => unproven(left),
        },
        Err(left) if state::replaced(&left) || state::restored_unsynced(&left) => {
            Unclaimed::Refused(format!(
                "{name} was linked and unsynced, and another entry stands at its name: {unsynced}; {left}"
            ))
        }
        Err(left) if state::unreturned(&left) => Unclaimed::Unresolved(format!(
            "{name} was linked and unsynced, and an entry taken from its name was not returned: {unsynced}; {left}"
        )),
        Err(left) => unproven(left),
    })
}

pub(crate) fn claimed(state: &Path, line: &str) -> Result<bool, Unclaimed> {
    claimed_by(state, line, super::ledger::linked, state::sync_directory)
}

/// [`claimed_by`] links the written file at `CLAIM_MARK` before it calls `identity_link`, and keeps the mark where the
/// identity's verdict is `Left`.
const CLAIM_MARK: &str = "cell-identity.tmp";

/// `claimed_by` returns `Ok(true)` where the verdict's directory sync succeeded and the identity's name then holds the
/// written file, and `Ok(false)` where another entry stood at the identity's name. It links the written file at
/// [`CLAIM_MARK`] and syncs the directory before the identity's link. After `Ok(true)`, `Ok(false)` and `Refused` it
/// calls [`state::unlinked`] on the mark with the written file, and a `Left` verdict keeps the mark. An error of that
/// call turns `Ok(true)` into `Left` and `Ok(false)` or `Refused` into `Refused`.
pub(crate) fn claimed_by(
    state: &Path,
    line: &str,
    identity_link: impl FnOnce(&File, &Path) -> io::Result<()>,
    verdict_sync: impl FnMut(&Path) -> io::Result<()>,
) -> Result<bool, Unclaimed> {
    let refused = |error: io::Error| Unclaimed::Refused(error.to_string());
    let mut file = OpenOptions::new()
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE)
        .open(state)
        .map_err(refused)?;
    (file.write_all(line.as_bytes()))
        .and_then(|()| file.sync_all())
        .map_err(refused)?;
    super::ledger::linked(&file, &state.join(CLAIM_MARK))
        .map_err(|error| Unclaimed::Refused(format!("{CLAIM_MARK}: {error}")))?;
    let verdict = match state::sync_directory(state) {
        Ok(()) => linked_claim(state, &file, identity_link, verdict_sync),
        Err(error) => Err(Unclaimed::Refused(format!(
            "{CLAIM_MARK} was linked and unsynced: {error}"
        ))),
    };
    if matches!(verdict, Err(Unclaimed::Left(_) | Unclaimed::Unresolved(_))) {
        return verdict;
    }
    let Err(error) = state::unlinked(state, CLAIM_MARK, &file) else {
        return verdict;
    };
    let unproven =
        format!("{CLAIM_MARK}'s removal behind the claim's verdict is unproven: {error}");
    Err(match verdict {
        Ok(true) => Unclaimed::Left(unproven),
        Ok(false) => Unclaimed::Refused(format!("{} stood; {unproven}", super::record::IDENTITY)),
        Err(refusal) => Unclaimed::Refused(format!("{}; {unproven}", refusal.why())),
    })
}

fn linked_claim(
    state: &Path,
    file: &File,
    identity_link: impl FnOnce(&File, &Path) -> io::Result<()>,
    mut verdict_sync: impl FnMut(&Path) -> io::Result<()>,
) -> Result<bool, Unclaimed> {
    let named = state.join(super::record::IDENTITY);
    let linked = identity_link(file, &named);
    let installed = || state::installed(&named, file);
    let unread = |error: io::Error| {
        let absent = error.kind() == io::ErrorKind::NotFound;
        match state::replaced(&error) || absent {
            true => Unclaimed::Refused(error.to_string()),
            false => Unclaimed::Left(format!(
                "{} was linked, and the entry at its name is unread: {error}",
                super::record::IDENTITY
            )),
        }
    };
    if linked.is_ok() {
        installed().map_err(unread)?;
    }
    let rollback = || state::unlinked_unsynced(state, super::record::IDENTITY, file).map(drop);
    let claimed = claim_kind(linked, || verdict_sync(state), rollback);
    // Behind a rollback whose removal is unproven, another file at the identity's name is another writer's claim.
    let claimed = claimed.map_err(|unclaimed| match unclaimed {
        Unclaimed::Left(why) => match installed() {
            Ok(()) => Unclaimed::Left(why),
            Err(held) if held.kind() == io::ErrorKind::NotFound => Unclaimed::Left(why),
            Err(held) if state::replaced(&held) => {
                Unclaimed::Refused(format!("{why}; another entry stands at its name"))
            }
            Err(held) => {
                Unclaimed::Unresolved(format!("{why}; the entry at its name is unread: {held}"))
            }
        },
        unclaimed => unclaimed,
    })?;
    match claimed {
        true => installed().map(|()| true).map_err(unread),
        false => Ok(false),
    }
}

#[cfg(test)]
pub(crate) fn admitted(state: &Path, line: &str, step: Binding) -> Result<(), Unclaimed> {
    admitted_by(state, line, step, || claimed(state, line))
}

/// `claim_mark` checks the opened file's kind and link count even if another entry replaces [`CLAIM_MARK`] after the
/// open. For a regular file with one link, `claim_mark` returns `Ok(Some(mark))`. For a regular file of any other link
/// count, `claim_mark` returns `Left` if the contents equal `line.as_bytes()` and `Refused` otherwise. `claim_mark`
/// returns `Ok(None)` for `NotFound` on open and `Left` for other open errors, nonregular files, or metadata or read
/// errors.
fn claim_mark(state: &Path, line: &str) -> Result<Option<File>, Unclaimed> {
    let left = |why: String| Unclaimed::Left(format!("{CLAIM_MARK} {why}"));
    let unread = |error: io::Error| left(format!("is unread: {error}"));
    let Some(mark) = state::unfollowed(state, CLAIM_MARK).map_err(unread)? else {
        return Ok(None);
    };
    let meta = mark.metadata().map_err(unread)?;
    if !meta.is_file() {
        return Err(left("is no regular file".to_owned()));
    }
    if meta.nlink() == 1 {
        return Ok(Some(mark));
    }
    let held = state::head(&mark, state::TEXT_LIMIT).map_err(unread)?;
    match super::record::same_volume(&held, line) {
        true => Err(Unclaimed::Left(format!(
            "{}'s claim of an earlier command has no verdict",
            super::record::IDENTITY
        ))),
        false => Err(Unclaimed::Refused(ANOTHER_RUN.to_owned())),
    }
}

/// `unmarked` returns the error of [`claim_mark`] unchanged. It identifies a cut claim's mark to [`state::unlinked`] by
/// both [`CLAIM_MARK`] and the file opened by [`claim_mark`], and returns `Left` where that removal fails.
fn unmarked(state: &Path, mark: Result<Option<File>, Unclaimed>) -> Result<(), Unclaimed> {
    let Some(cut) = mark? else {
        return Ok(());
    };
    state::unlinked(state, CLAIM_MARK, &cut)
        .map(drop)
        .map_err(|error| {
            let why = format!("{CLAIM_MARK} of a cut claim has an unproven removal: {error}");
            Unclaimed::Left(why)
        })
}

const ANOTHER_RUN: &str = "the state directory is of another run, cycle, size or device";

/// `displaced` scans up to `budget` entries in `state` and returns the first qualifying `cell-identity.<pid>.aside`
/// name. `<pid>` is a positive decimal `u32` without leading zeros. With `Some(mark)`, a matching name qualifies when
/// `state::installed(&state.join(name), mark)` returns an error; with `None`, every matching name qualifies.
///
/// # Errors
///
/// `displaced` propagates errors from `fs::read_dir` and the budgeted iterator.
pub(crate) fn displaced(
    state: &Path,
    mark: Option<&File>,
    budget: usize,
) -> io::Result<Option<String>> {
    let taken = |name: &str| {
        let pid = name.strip_prefix(super::record::IDENTITY)?;
        let pid = pid.strip_prefix('.')?.strip_suffix(".aside")?;
        let plain = !pid.starts_with('0') && pid.bytes().all(|byte| byte.is_ascii_digit());
        plain.then(|| pid.parse::<u32>().ok()).flatten()
    };
    for entry in super::exercise::budgeted(fs::read_dir(state)?, budget) {
        let name = entry?.file_name();
        let Some(name) = name.to_str().filter(|name| taken(name).is_some()) else {
            continue;
        };
        if !mark.is_some_and(|mark| state::installed(&state.join(name), mark).is_ok()) {
            return Ok(Some(name.to_owned()));
        }
    }
    Ok(None)
}

/// `admitted_by` reads the mark by [`claim_mark`] before it reads the identity. An error from `held()`, an identity of
/// another line and a reused binding with no identity take precedence over the mark's result and leave the mark
/// untouched. When [`claim_mark`] returns `Ok`, `admitted_by` returns `Refused` before it calls [`unmarked`] if
/// [`displaced`] returns a name or an error. For an eligible identity (a match for `line`, or an absent identity with
/// `step != Binding::Reuse`), `admitted_by` calls [`unmarked`] if [`claim_mark`] returns an error or [`displaced`]
/// returns `Ok(None)`.
pub(crate) fn admitted_by(
    state: &Path,
    line: &str,
    step: Binding,
    claim: impl FnOnce() -> Result<bool, Unclaimed>,
) -> Result<(), Unclaimed> {
    let stated = |why: String| Unclaimed::Refused(format!("KESTRIKE_CELL_STATE: {why}"));
    let failed = |error: io::Error| stated(error.to_string());
    let synced = || state::sync_directory(state).map_err(failed);
    let held =
        || state::read_bounded(state, super::record::IDENTITY, state::TEXT_LIMIT).map_err(failed);
    let other = || Err(Unclaimed::Refused(ANOTHER_RUN.to_owned()));
    let mark = claim_mark(state, line);
    let standing = held()?;
    match &standing {
        Some(held) if !super::record::same_volume(held, line) => return other(),
        None if step == Binding::Reuse => {
            let why = "the state directory holds a bound volume and no identity record";
            return Err(Unclaimed::Refused(why.to_owned()));
        }
        _ => {}
    }
    if let Ok(mark) = &mark {
        let budget = super::exercise::SCAN_ENTRIES;
        if let Some(name) = displaced(state, mark.as_ref(), budget).map_err(failed)? {
            let why = "holds an identity that a removal took aside and did not return";
            return Err(stated(format!("{name} {why}")));
        }
    }
    unmarked(state, mark)?;
    if standing.is_some() {
        return synced();
    }
    match claim() {
        Ok(true) => Ok(()),
        Ok(false) => match held()? {
            Some(held) if super::record::same_volume(&held, line) => synced(),
            _ => other(),
        },
        Err(Unclaimed::Refused(why)) => Err(stated(why)),
        Err(Unclaimed::Unresolved(why)) => {
            Err(Unclaimed::Unresolved(format!("KESTRIKE_CELL_STATE: {why}")))
        }
        Err(left) => Err(left),
    }
}

/// `retired` removes what an earlier run left in the state directory: the entries at the two names of this
/// process that a removal takes the record's and the samples' entries aside to ([`state::aside_name`]), the
/// stop mark of an earlier boot, where one stands, and the entries at the record's and the samples' names. An
/// earlier process of this number that stopped inside a removal left at a name aside the entry it took from
/// one of the two names, a symbolic link itself where one stood there, and that entry would refuse this run's
/// own removals, those of the seal of a run that `retired` refuses among them. So `retired` takes the two names
/// aside first, ahead of every check that can refuse at another name: it checks the type of both, returns an
/// error that names the first that holds a directory, which no unlink removes, with nothing removed, and
/// removes every other entry at the two, a symbolic link itself and not the file it names. It then reads the
/// stop mark and checks the type of every other name, returns an error that names the first entry that is no
/// regular file, with none of those removed, and removes them in that order. It returns at the first removal
/// that fails. The caller holds the owner lock.
pub(crate) fn retired(state: &Path, boot: &str) -> Result<(), String> {
    let of_type = |admits: fn(&fs::Metadata) -> bool| {
        move |name: &&str| match fs::symlink_metadata(state.join(name)) {
            Ok(meta) if admits(&meta) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Ok(_) => Err(format!("{name}: no regular file")),
            Err(error) => Err(format!("{name}: {:?}", error.kind())),
        }
    };
    let regular = of_type(fs::Metadata::is_file);
    let failed = |name: &str, error: io::Error| format!("{name}: {:?}", error.kind());
    let removed = |name: &&str| state::remove(state, name).map_err(|error| failed(name, error));
    let asides = [super::record::RECORD, super::record::SAMPLES].map(state::aside_name);
    let asides = asides.each_ref().map(String::as_str);
    asides.iter().try_for_each(of_type(|meta| !meta.is_dir()))?;
    asides.iter().try_for_each(removed)?;
    let names = [super::record::RECORD, super::record::SAMPLES];
    let stale = stale_mark(state, boot)?.then_some(UNSTOPPED);
    stale.iter().chain(&names).try_for_each(regular)?;
    if stale.is_some() {
        let removed = unstale(state, boot).and_then(|()| state::remove_own(state, UNSTOPPED));
        removed.map_err(|error| failed(UNSTOPPED, error))?;
    }
    names.iter().try_for_each(removed)
}

pub(crate) fn settled(state: &Path, owner: u32) -> Result<(), String> {
    if !placed(state) {
        return Err("KESTRIKE_CELL_STATE: a directory outside /run".to_owned());
    }
    binding::prepare_state_dir(state, owner)
        .and_then(|()| persisted(state))
        .map_err(|error| format!("KESTRIKE_CELL_STATE: {error}"))
}

pub(crate) struct Admitted {
    pub(crate) device: Device,
    pub(crate) lock: OwnerLock,
    pub(crate) left: Option<String>,
}

pub(crate) fn admit(
    inputs: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<Admitted, String> {
    admit_by(inputs, owner, probe, claimed)
}

/// `admitted_alone` returns the state directory's lifecycle lock with the admission that [`admit`] made under it.
///
/// # Errors
///
/// If another holder has the lifecycle lock, `admitted_alone` returns an error with `KESTRIKE_CELL_STATE: `
/// followed by [`BUSY`](super::commands::BUSY).
pub(crate) fn admitted_alone(
    inputs: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<(File, Admitted), String> {
    use super::commands::{BUSY, LIFECYCLE, lifecycle, pinned, state_opened, within};
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    let held = state_opened(&inputs.state, owner)?;
    let cycle = lifecycle(&within(&held)).map_err(|error| match error.kind() {
        io::ErrorKind::WouldBlock => stated(BUSY.to_owned()),
        kind => stated(format!("{LIFECYCLE}: {kind:?}")),
    })?;
    let admitted = admit(inputs, owner, probe)?;
    binding::state_held(Some(&admitted.lock), &pinned(&held)).map_err(stated)?;
    Ok((cycle, admitted))
}

pub(crate) const HELD_STATE: &str = "the soak store's rule for its state directory: a 0700 directory of this user under ancestors only root or this user can write, outside /run and /var/run by path and by identity, on a file system other than tmpfs and ramfs";

pub(crate) fn admit_by(
    inputs: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
    claim: impl FnOnce(&Path, &str) -> Result<bool, Unclaimed>,
) -> Result<Admitted, String> {
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    state_rule(&inputs.state, owner).map_err(stated)?;
    let lock = OwnerLock::acquire(&inputs.state)
        .map_err(|error| stated(format!("the owner lock: {:?}", error.kind())))?;
    held_dir(&lock, &inputs.state).map_err(|cut| stated(cut.what))?;
    binding::state_admitted(&lock).map_err(|why| stated(format!("{HELD_STATE}: {why}")))?;
    // A launch's base spells the directory its start holds, so the identity record is read and claimed in that
    // directory, whatever the path the lock resolved names behind the check above.
    let state = match inputs.launch {
        Some(_) => inputs.state.clone(),
        None => binding::held_state(&lock),
    };
    let device = probe(&lock).map_err(|error| format!("KESTRIKE_CELL_DEVICE: {error}"))?;
    fitted(inputs.bytes, device.size)?;
    let line = identity(inputs, &device.serial, &device.namespace);
    let claim = || claim(&state, &line);
    let left = match admitted_by(&state, &line, device.step, claim) {
        Ok(()) => None,
        Err(Unclaimed::Left(why)) => Some(why),
        Err(Unclaimed::Refused(why) | Unclaimed::Unresolved(why)) => return Err(why),
    };
    Ok(Admitted { device, lock, left })
}

pub(crate) const IDENTITY_UNSYNCED: &str = "identity-unsynced";

pub(crate) fn begun(
    state: &Path,
    device: &Device,
    left: Option<String>,
) -> Result<(), (String, Standing)> {
    let standing = standing_of(device.step);
    let retired = retired(state, &device.boot);
    match (left, retired) {
        (None, retired) => retired.map_err(|why| (why, standing)),
        (Some(left), Ok(())) => Err((format!("{IDENTITY_UNSYNCED}: {left}"), standing)),
        (Some(left), Err(why)) => Err((format!("{IDENTITY_UNSYNCED}: {left}; {why}"), standing)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Standing {
    None,
    Stale,
    Published,
    Unread,
    Unrestored,
    /// `Misbound` preserves the bind record for release when `as_admitted` cannot verify it against the admitted device.
    Misbound(Box<Recorded>),
}

fn stood_under(lock: &OwnerLock, kind: &dyn Reads) -> Standing {
    let pair = kind.host().instance_and_boot();
    let held = pair.map(|(instance, boot)| kind.held(lock, (&instance, &boot)));
    match held {
        Some(Ok(None)) => Standing::None,
        Some(Ok(Some((_, true)))) => Standing::Published,
        Some(Ok(Some((_, false)))) => Standing::Stale,
        Some(Err(_)) | None => Standing::Unread,
    }
}

pub(crate) fn stood(binder: &dyn Steps) -> Standing {
    match OwnerLock::acquire(binder.state_dir()) {
        Ok(lock) => stood_under(&lock, binder),
        Err(_) => Standing::Unread,
    }
}

pub(crate) fn handed_back<T>(
    standing: Standing,
    release: impl FnOnce(Option<&Recorded>) -> Result<T, String>,
) -> Result<T, String> {
    match standing {
        Standing::None => Err("no bind stood".to_owned()),
        Standing::Stale => Err("a mappings file of another boot stands".to_owned()),
        Standing::Published => Err("a mappings file of this boot stands".to_owned()),
        Standing::Unread => Err("the mappings file is unread behind the refused bind".to_owned()),
        Standing::Unrestored => release(None),
        Standing::Misbound(wrote) => release(Some(&*wrote)),
    }
}

pub(crate) fn approved(
    manifest: &Result<Manifest, String>,
    step: Binding,
) -> Result<&Manifest, (String, Standing)> {
    let unread = |error: &String| (format!("wc-manifest: {error}"), standing_of(step));
    manifest.as_ref().map_err(unread)
}

/// `bind` is the bind step of a command that refuses a stop mark of the running boot: [`bind_by`] with [`device`] as its second probe.
pub(crate) fn bind(
    device: &Device,
    manifest: &Manifest,
    binder: &dyn Steps,
    lock: OwnerLock,
    clock: (&mut dyn FnMut() -> Option<u64>, u64),
    inputs: &Base,
) -> Result<Recorded, (String, Standing)> {
    let probe = |lock: &OwnerLock| self::device(inputs, binder, lock);
    bind_by(device, manifest, binder, lock, clock, inputs, probe)
}

/// `bind_by` probes the device again with `probe`, the probe of the command's admission, holds the answer to the admitted `device`, and then makes the admitted step: the reuse of the standing binding, or a bind.
pub(crate) fn bind_by(
    device: &Device,
    manifest: &Manifest,
    binder: &dyn Steps,
    lock: OwnerLock,
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
    inputs: &Base,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<Recorded, (String, Standing)> {
    let standing = standing_of(device.step);
    let again = probe(&lock);
    let again = again.map_err(|why| (why, standing.clone()))?;
    if again != *device {
        let why = "the device changed behind its admission".to_owned();
        return Err((why, standing));
    }
    match device.step {
        Binding::Reuse => {
            binding::reusable(&lock, binder.host(), manifest)
                .map_err(|why| (format!("wc-manifest: {why}"), standing))?;
            let held = device.bound.clone();
            return held.ok_or_else(|| ("the reused binding".to_owned(), Standing::Stale));
        }
        Binding::Refuse => {
            let why = "the mappings file is of another boot, and it names another volume or the controller is off its kernel driver";
            return Err((why.to_owned(), Standing::Stale));
        }
        Binding::RemoveThenBind | Binding::Bind => {}
    }
    cleared(device.step, &lock, device.bound.as_ref())
        .map_err(|why| (why, stood_under(&lock, binder)))?;
    binding::state_held(Some(&lock), &inputs.state)
        .map_err(|why| (why, stood_under(&lock, binder)))?;
    drop(lock);
    if !inside(clock(), limit_us) {
        return Err((
            "the limit passed ahead of the bind".to_owned(),
            Standing::None,
        ));
    }
    let bound = binder.bind(&device.serial, manifest, no_iommu_allowed());
    let bound = bound.map_err(|unbound| refused_bind(unbound, || stood(binder)))?;
    let unrecorded = || ("bind: no volume recorded".to_owned(), Standing::Unrestored);
    as_admitted(device, bound.ok_or_else(unrecorded)?)
}

pub(crate) fn refused_bind(
    unbound: Unbound,
    stood: impl FnOnce() -> Standing,
) -> (String, Standing) {
    let standing = match unbound.unrestored {
        true => Standing::Unrestored,
        false => stood(),
    };
    let step = match unbound.manifest {
        true => "wc-manifest",
        false => "bind",
    };
    (format!("{step}: {}", unbound.why), standing)
}

pub(crate) fn as_admitted(
    device: &Device,
    bound: Recorded,
) -> Result<Recorded, (String, Standing)> {
    let same = |admitted: &Resolved| bound.serial() == device.serial && admitted.sits_at(&bound);
    match device.resolved.as_ref().is_some_and(same) {
        true => Ok(bound),
        false => {
            let why = "bind: the bound volume is not the admitted controller and namespace";
            Err((why.to_owned(), Standing::Misbound(Box::new(bound))))
        }
    }
}

pub(crate) fn timely(
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
    device: &Device,
    lock: OwnerLock,
) -> Result<OwnerLock, (String, Standing)> {
    if inside(clock(), limit_us) {
        return Ok(lock);
    }
    drop(lock);
    let why = "the limit passed ahead of the bind".to_owned();
    Err((why, standing_of(device.step)))
}

pub(crate) fn held_to<'r>(
    step: Binding,
    bound: Option<&'r Recorded>,
    wrote: Option<&'r Recorded>,
) -> Option<&'r Recorded> {
    match (wrote, step) {
        (Some(wrote), _) => Some(wrote),
        (None, Binding::Reuse) => bound,
        (None, Binding::Bind | Binding::RemoveThenBind | Binding::Refuse) => None,
    }
}

pub(crate) fn handed_serial<'s>(probed: &'s str, wrote: Option<&'s Recorded>) -> &'s str {
    wrote.map_or(probed, Recorded::serial)
}

pub(crate) const UNHELD_BIND: &str =
    "measure holds no record of its bind: it handed nothing back, and the binding stands for stop";

pub(crate) fn unwound(
    device: &Device,
    standing: Standing,
    binder: &dyn Steps,
    limit_us: u64,
) -> Released {
    handed_back(standing, |wrote| {
        let Some(whole) = held_to(device.step, device.bound.as_ref(), wrote) else {
            return Err(UNHELD_BIND.to_owned());
        };
        let serial = handed_serial(&device.serial, wrote);
        release(serial, Some(whole), binder, || limit_us)
    })
}

fn standing_of(step: Binding) -> Standing {
    match step {
        Binding::Reuse => Standing::Unrestored,
        Binding::Bind => Standing::None,
        Binding::RemoveThenBind | Binding::Refuse => Standing::Stale,
    }
}

/// An early tenure begins under a mark that this owner installs by [`state::lodged_held`]. A stale mark read
/// ahead of the install is unlinked first. An entry that stands at the name when the link is made stays, whatever
/// it holds, and the tenure is refused. No tenure begins, and none installs a mark, behind an entry that
/// [`marked`] refuses, at the mark's own name or at a name that a removal set the mark aside to.
pub(crate) fn custody_begun(state: &Path, boot: &str, early: bool) -> Result<(), Untenured> {
    marked(state, boot).map_err(Untenured::marked)?;
    if !early {
        return Ok(());
    }
    let unlinked = |error| state::Unlodged {
        linked: false,
        error,
    };
    let lodged = unstale(state, boot)
        .map_err(unlinked)
        .and_then(|()| state::lodged_held(state, UNSTOPPED, boot.as_bytes()))
        .and_then(|own| match own {
            true => Ok(()),
            false => Err(unlinked(state::another(state, UNSTOPPED))),
        });
    lodged.map_err(|state::Unlodged { linked, error }| {
        let unwritten = format!("{UNSTOPPED}: {:?}", error.kind());
        let cleaned = match linked && !state::replaced(&error) {
            true => state::remove_own(state, UNSTOPPED),
            false => Ok(()),
        };
        Untenured::refused(match cleaned {
            Ok(()) => unwritten,
            Err(kept) => format!("{unwritten}; {UNSTOPPED} stays: {:?}", kept.kind()),
        })
    })
}

pub(crate) fn custody_ended<T>(
    state: &Path,
    boot: &str,
    early: bool,
    ended: Result<(T, Stopped), Untenured>,
) -> Result<(T, Stopped), Untenured> {
    let unwritten = |error: io::Error| format!("{UNSTOPPED}: {:?}", error.kind());
    let unproven = matches!(&ended, Ok((_, Stopped::Unproven(_))));
    let kept = match (unproven, early) {
        (true, _) => mark(state, boot),
        (false, true) => state::remove_own(state, UNSTOPPED),
        (false, false) => Ok(()),
    };
    match (ended, kept.map_err(unwritten)) {
        (ended, Ok(())) => ended,
        (Ok((ran, Stopped::Unproven(what))), Err(error)) => {
            Ok((ran, Stopped::Unproven(format!("{what}; {error}"))))
        }
        (Ok((ran, Stopped::Unfinished(what))), Err(error)) => {
            Ok((ran, Stopped::Unfinished(format!("{what}; {error}"))))
        }
        (Ok((ran, Stopped::Clean)), Err(error)) => Ok((ran, Stopped::Unfinished(error))),
        (Err(refused), Err(error)) => Err(refused.left(error)),
    }
}

pub(crate) const MARK_PAUSE: Duration = Duration::from_secs(1);

pub(crate) fn mark_written(
    state: &Path,
    mut boot: impl FnMut() -> Option<String>,
    mut pause: impl FnMut(),
) {
    let _said = super::said::Deferred::begin();
    let mut printed = false;
    loop {
        let written = match boot() {
            Some(boot) => mark(state, &boot).map_err(|error| format!("{:?}", error.kind())),
            None => Err("the host's boot id is unreadable".to_owned()),
        };
        let Err(failed) = written else {
            return;
        };
        if !std::mem::replace(&mut printed, true) {
            let held = "the process keeps the owner lock and writes the mark again; ending it is a killed owner";
            super::said::said(format_args!("{UNSTOPPED}: {failed}: {held}"));
            binding::HeldLog::aside();
        }
        pause();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stopped {
    Clean,
    /// A teardown step failed behind a proven driver stop, which permits release.
    Unfinished(String),
    /// An unproven driver stop blocks release.
    Unproven(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Untenured {
    why: String,
    marked: bool,
    teardown: Option<String>,
}

impl Untenured {
    pub(crate) fn marked(why: String) -> Self {
        Self {
            why,
            marked: true,
            teardown: None,
        }
    }

    pub(crate) fn refused(why: String) -> Self {
        Self {
            why,
            marked: false,
            teardown: None,
        }
    }

    pub(crate) fn why(&self) -> &str {
        &self.why
    }

    pub(crate) fn is_marked(&self) -> bool {
        self.marked
    }

    pub(crate) fn behind(self, ended: Result<(), String>) -> Self {
        Self {
            teardown: ended.err(),
            ..self
        }
    }

    fn left(self, what: String) -> Self {
        let teardown = match &self.teardown {
            Some(earlier) => format!("{earlier}; {what}"),
            None => what,
        };
        Self {
            teardown: Some(teardown),
            ..self
        }
    }
}

/// `Late` means the time limit expired before the next draw, and `Refused` means a draw returned `Err`. Under either variant, earlier draws may have observed sessions at or below `last`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Advance {
    Passed,
    Behind,
    Late,
    Refused,
}

impl Advance {
    pub(crate) fn unfinished(self) -> Option<&'static str> {
        match self {
            Self::Passed => None,
            Self::Behind => Some("the soak store stayed behind the run's sessions"),
            Self::Late => Some("the limit passed ahead of the store's advance"),
            Self::Refused => Some(
                "a draw of the soak store was refused, and the store's place behind it is unread",
            ),
        }
    }
}

/// `advanced` returns `Late` if `timely()` is false before a draw. A session above `last` ends the loop with `Passed`; `Err` ends it with `Refused`. If all `tries` draws yield sessions at or below `last`, `advanced` returns `Behind`.
pub(crate) fn advanced<R>(
    mut draw: impl FnMut() -> Result<u64, R>,
    mut timely: impl FnMut() -> bool,
    last: u64,
    tries: usize,
) -> Advance {
    for _ in 0..tries {
        if !timely() {
            return Advance::Late;
        }
        match draw() {
            Ok(session) if session > last => return Advance::Passed,
            Ok(_) => {}
            Err(_) => return Advance::Refused,
        }
    }
    Advance::Behind
}

pub(crate) struct Tenures<'t> {
    pub(crate) state: &'t Path,
    /// The directory held by the tenure's owner lock must match `admitted` in both device and inode.
    pub(crate) admitted: (u64, u64),
    pub(crate) binding: &'t Recorded,
    pub(crate) shape: &'t Shape,
    pub(crate) scope: (&'t str, u64),
    pub(crate) limit_us: u64,
    pub(crate) boot: &'t str,
    pub(crate) binder: &'t dyn Steps,
}

pub(crate) fn tenures<T>(
    of: &Tenures<'_>,
    io: &mut Option<serde_json::Value>,
    custody: &mut Option<OwnerLock>,
    run: impl FnOnce(&mut Bound<'_, '_>) -> T,
    last: impl FnOnce(&T) -> Option<u64>,
) -> Result<(T, Stopped), Untenured> {
    let early = no_iommu_allowed();
    tenures_by(of, early, custody, unbound, |of, bound| {
        driven(of, io, bound, run, last)
    })
}

/// `tenures_by` refuses the tenure ahead of the binder's call where `of.state` does not open as the admitted directory. It hands the binder the path of its own descriptor of that directory, so in the head form of the binding file the owner lock's acquisition acts in the admitted directory whatever takes the name `of.state` behind the comparison. In the start form the lock goes by the path that descriptor resolves to.
///
/// `tenures_by` lends the lock to `drive` and holds it through `custody_ended`, keeping the custody mark in the locked directory. If `custody_ended` returns `Ok((_, Stopped::Unproven(_)))`, `tenures_by` transfers the lock to `custody`; otherwise it releases the lock. If `tenure_dir` or `custody_begun` fails after binding, `tenures_by` calls `unbound(env)`.
pub(crate) fn tenures_by<T>(
    of: &Tenures<'_>,
    early: bool,
    custody: &mut Option<OwnerLock>,
    unbound: impl FnOnce(Environment) -> Result<(), String>,
    drive: impl FnOnce(&Tenures<'_>, (Lent<'_>, Environment)) -> Result<(T, Stopped), Untenured>,
) -> Result<(T, Stopped), Untenured> {
    if !inside(clock_us(), of.limit_us) {
        let late = "the limit passed ahead of the first tenure".to_owned();
        return Err(Untenured::refused(late));
    }
    let named = admitted_at(of.state, of.admitted).map_err(Untenured::refused)?;
    let state = super::commands::pinned(&named);
    let (mut lock, env) = of
        .binder
        .bound(&state, of.binding, of.boot, of.shape.cpus)?;
    drop(named);
    let held = match tenure_dir(&lock, of.state, of.admitted) {
        Ok(held) => held,
        Err(cut) => return Err(Untenured::refused(cut).behind(unbound(env))),
    };
    let of = &Tenures {
        state: &held,
        ..*of
    };
    if let Err(why) = custody_begun(of.state, of.boot, early) {
        return Err(why.behind(unbound(env)));
    }
    let ended = drive(of, (Lent::of(&mut lock), env));
    let ended = custody_ended(of.state, of.boot, early, ended);
    if let Ok((_, Stopped::Unproven(_))) = &ended {
        *custody = Some(lock);
    }
    ended
}

/// The refusal of a tenure in another directory than the admitted one, whether `tenures_by` reads it at the state path ahead of the binder's call or `tenure_dir` reads it from the lock behind that call.
const ANOTHER: &str =
    "state-directory: the tenure's owner lock holds another directory than the admitted one";

/// `admitted_at` opens the directory at `state` with `O_PATH`, following no link at its last name, and returns the descriptor where its device and inode are `admitted`, or else the words of the tenure's refusal. The open makes, changes and locks no entry.
fn admitted_at(state: &Path, admitted: (u64, u64)) -> Result<File, String> {
    let unread = |error: io::Error| format!("state-directory {:?}", error.kind());
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let named = (OpenOptions::new().read(true).custom_flags(flags)).open(state);
    let named = named.map_err(unread)?;
    let meta = named.metadata().map_err(unread)?;
    match (meta.dev(), meta.ino()) == admitted {
        true => Ok(named),
        false => Err(ANOTHER.to_owned()),
    }
}

/// `None` indicates that the drive transferred the owner lock to another holder.
#[cfg(test)]
pub(crate) type Driven<T> = (Option<OwnerLock>, Result<(T, Stopped), Untenured>);

pub(crate) fn tenure_dir(
    lock: &OwnerLock,
    state: &Path,
    admitted: (u64, u64),
) -> Result<PathBuf, String> {
    held_dir(lock, state).map_err(|cut| cut.what)?;
    match state_of(lock) {
        Ok(held) if held == admitted => Ok(binding::held_state(lock)),
        Ok(_) => Err(ANOTHER.to_owned()),
        Err(error) => Err(format!("state-directory {:?}", error.kind())),
    }
}

#[cfg(test)]
pub(crate) fn closed<T>(
    state: &Path,
    boot: &str,
    early: bool,
    (held, ended): Driven<T>,
) -> Result<(T, Stopped), Untenured> {
    let ended = custody_ended(state, boot, early, ended);
    drop(held);
    ended
}

/// `driven` recovers the store before `run`, and the bench draws a session after each zeroing. If `bench.unstopped` is set after `run`, `driven` forgets `env` and `arena` and returns `Stopped::Unproven`. Otherwise, if `last(&ran)` returns a session number, `driven` attempts to advance the store past that session.
fn driven<T>(
    of: &Tenures<'_>,
    io: &mut Option<serde_json::Value>,
    (mut lock, env): (Lent<'_>, Environment),
    run: impl FnOnce(&mut Bound<'_, '_>) -> T,
    last: impl FnOnce(&T) -> Option<u64>,
) -> Result<(T, Stopped), Untenured> {
    let unset = |why: String, env| Err(Untenured::refused(why).behind(unbound(env)));
    // In the binding file's head form `held` is the path of the lock's descriptor, and `recover_held_store` resolves every name of the recovery in the directory the lock holds, whatever the lock's state path names by then. In the start form `held` is the lock's state path.
    let held = binding::held_state(lock.lock());
    let recovered = match held == lock.lock().0.state_dir() {
        true => recover_store(&held),
        false => recover_held_store(&held),
    };
    if let Err(cut) = recovered {
        return unset(cut.what, env);
    }
    let arena = match cell_arena(of.shape, TestPlatform::linux()) {
        Ok(arena) => arena,
        Err(refused) => return unset(refused.code, env),
    };
    let guard = AbortOnUnwind;
    let unwound = super::said::Deferred::begin();
    let mut bench = Bound {
        sessions: lock.sessions(),
        env: &env,
        arena: &arena,
        serial: of.binding.serial().to_owned(),
        run: of.scope.0.to_owned(),
        cycle: of.scope.1,
        bytes: of.shape.bytes,
        depth: of.shape.values().table_depth,
        tick: of.shape.tick(),
        bounded: of.shape.bounded(),
        budget: ENGINE_BUDGET,
        unstopped: false,
        io: None,
        started: Vec::new(),
    };
    let ran = run(&mut bench);
    reported(&mut bench.started);
    *io = bench.io.take();
    let idle = !bench.unstopped;
    drop(bench);
    drop(unwound);
    drop(guard);
    if !idle {
        // A driver whose stop is unproven may still reach the arena, so the environment stays unfinished and the arena mapped until the process ends.
        std::mem::forget((env, arena));
        let unproven = "a driver's stop is unproven".to_owned();
        return Ok((ran, Stopped::Unproven(unproven)));
    }
    let last = last(&ran);
    let advance = last.map_or(Advance::Passed, |last| {
        let tries = usize::try_from(last).map_or(usize::MAX, |last| last.saturating_add(2));
        let timely = || inside(clock_us(), of.limit_us);
        advanced(|| lock.drawn(), timely, last, tries)
    });
    let stopped = stopped(finish(env, arena), advance);
    Ok((ran, stopped))
}

pub(crate) fn stopped(finished: Result<(), String>, advance: Advance) -> Stopped {
    match (finished, advance.unfinished()) {
        (Ok(()), None) => Stopped::Clean,
        (Ok(()), Some(behind)) => Stopped::Unfinished(behind.to_owned()),
        (Err(unfinished), None) => Stopped::Unfinished(unfinished),
        (Err(unfinished), Some(behind)) => Stopped::Unfinished(format!("{unfinished}; {behind}")),
    }
}

pub(crate) fn staged<T>(
    tape: Result<Tape, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
    tenures: impl FnOnce(&Tape) -> Result<T, Untenured>,
) -> Result<T, Untenured> {
    let tape = tape.map_err(Untenured::refused)?;
    if !inside(clock(), limit_us) {
        let late = "the limit passed ahead of the first tenure".to_owned();
        return Err(Untenured::refused(late));
    }
    tenures(&tape)
}

pub(crate) struct Concluded {
    pub(crate) ran: Result<Ran, String>,
    pub(crate) released: Released,
    pub(crate) teardown: Option<String>,
    pub(crate) unstopped: bool,
    pub(crate) unproven: bool,
}

pub(crate) fn concluded(
    ran: Result<(Ran, Stopped), Untenured>,
    release: impl FnOnce() -> Released,
) -> Concluded {
    let unproven = matches!(&ran, Ok((_, Stopped::Unproven(_))));
    let (ran, teardown, unstopped) = match ran {
        Ok((ran, Stopped::Clean)) => (Ok(ran), None, false),
        Ok((ran, Stopped::Unfinished(what))) => (Ok(ran), Some(what), false),
        Ok((ran, Stopped::Unproven(what))) => (Ok(ran), Some(what), true),
        Err(refused) => (Err(refused.why), refused.teardown, refused.marked),
    };
    let released = if unstopped {
        Err("no release behind an unproven driver stop".to_owned())
    } else {
        release()
    };
    Concluded {
        ran,
        released,
        teardown,
        unstopped,
        unproven,
    }
}

pub(crate) fn awaited<T>(
    mut probe: impl FnMut() -> Option<T>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
    pause: impl Fn(Duration, u64),
) -> Option<T> {
    loop {
        if !inside(clock(), limit_us) {
            return None;
        }
        if let Some(found) = probe() {
            return Some(found);
        }
        let (delay, wake) = poll_slice(clock()?, limit_us)?;
        pause(delay, wake);
    }
}

pub(crate) fn node_entry(sys: &Path, rdev: u64) -> PathBuf {
    let (major, minor) = (libc::major(rdev), libc::minor(rdev));
    sys.join(format!("dev/block/{major}:{minor}"))
}

pub(crate) fn node_serial(sys: &Path, rdev: u64) -> PathBuf {
    node_entry(sys, rdev).join("device/serial")
}

/// The label `read_label` gives a read that returned the 4,096 bytes it asked for, whatever the device's logical block size.
pub(crate) const WHOLE_READ: &str = "ok";

pub(crate) fn read_label(read: io::Result<usize>) -> String {
    match read {
        Ok(BLOCK) => WHOLE_READ.to_owned(),
        Ok(short) => format!("Short {short}"),
        Err(error) => match error.raw_os_error() {
            Some(code) => format!("{:?} errno {code}", error.kind()),
            None => format!("{:?}", error.kind()),
        },
    }
}

#[cfg(test)]
pub(crate) fn same_node(sys: &Path, rdev: u64, serial: &str, expected: &Recorded) -> bool {
    same_node_within(sys, rdev, serial, expected, NO_END)
}

fn same_node_within(
    sys: &Path,
    rdev: u64,
    serial: &str,
    expected: &Recorded,
    ahead: Ahead<'_>,
) -> bool {
    let entry = node_entry(sys, rdev);
    let read = |name: &str| {
        ahead()
            .then(|| shown_attribute(sys, &entry.join(name)))
            .flatten()
    };
    let sectors = read("size").and_then(|sectors| sectors.parse::<u64>().ok());
    ahead()
        && shown_identity(sys, &node_serial(sys, rdev)).as_deref() == Some(serial)
        && read("nsid") == Some(expected.nsid().to_string())
        && sectors.and_then(|sectors| sectors.checked_mul(512)) == Some(expected.capacity())
        && ahead()
        && node_function(sys, rdev).as_deref() == Some(expected.bdf())
}

/// `node_function` returns the controller's PCI address when the PCI function's `uevent` for `rdev` contains exactly
/// one `PCI_SLOT_NAME=` line.
pub(crate) fn node_function(sys: &Path, rdev: u64) -> Option<String> {
    let uevent = shown_attribute(sys, &node_entry(sys, rdev).join("device/device/uevent"))?;
    let mut stated = (uevent.lines()).filter_map(|line| line.strip_prefix("PCI_SLOT_NAME="));
    let function = stated.next()?;
    stated.next().is_none().then(|| function.to_owned())
}

pub(crate) fn returned(
    host: &dyn Reads,
    serial: &str,
    whole: &Recorded,
    ahead: Ahead<'_>,
) -> Result<Option<Resolved>, String> {
    if serial != whole.serial() || !ahead() {
        return Ok(None);
    }
    let missing = |name: &str| unlisted(host.host(), name, whole.bdf(), ahead);
    match located_by(|| host.located(serial), missing, ahead) {
        Ok(controller) if controller.bdf() != whole.bdf() => Err(format!(
            "the serial resolved at {} instead of {}",
            controller.bdf(),
            whole.bdf()
        )),
        Ok(controller) => Ok(controller.sits_at(whole).then_some(controller)),
        Err((_, true)) => Ok(None),
        Err((answer, false)) => Err(format!("the serial's resolution answered {answer}")),
    }
}

/// The read of one block node that `kernel_node` resolved: `None` where no node opens or the opened node is another than the resolved one, else the label of the read. It owns the host's roots, the serial and the record it reads by, so its caller can run it on a thread of its own while the open or the read waits on the device.
pub(crate) type NodeRead = Box<dyn FnOnce(Ahead<'_>) -> Option<String> + Send>;

/// A verified resolution supplies a deferred `NodeRead`. `Ok(None)` allows another poll, and `Err` carries a terminal resolution refusal.
pub(crate) type NodeResolved = Result<Option<NodeRead>, String>;

/// `kernel_node` resolves `serial` on the caller's thread and returns the read of the resolved controller's block node. That read opens the node with [`node_opened`] and reads only after verifying that the opened block node matches `whole`.
pub(crate) fn kernel_node(
    host: &dyn Reads,
    serial: &str,
    whole: &Recorded,
    ahead: Ahead<'_>,
) -> NodeResolved {
    kernel_node_by(host, serial, whole, Box::new(node_opened), ahead)
}

/// `kernel_node_by` resolves `serial` on the caller's thread. The returned [`NodeRead`] invokes `open` on the thread that runs the read.
pub(crate) fn kernel_node_by(
    host: &dyn Reads,
    serial: &str,
    whole: &Recorded,
    open: Opener,
    ahead: Ahead<'_>,
) -> NodeResolved {
    let Some(controller) = returned(host, serial, whole, ahead)? else {
        return Ok(None);
    };
    let (host, namespace) = (host.host().clone(), controller.namespace().to_owned());
    let (serial, whole) = (serial.to_owned(), whole.clone());
    Ok(Some(Box::new(move |ahead| {
        node_read(
            &host,
            &namespace,
            open,
            |rdev| same_node_within(host.sys(), rdev, &serial, &whole, ahead),
            ahead,
        )
    })))
}

/// A pending listing or an unavailable node yields `Ok(None)` so the caller can poll again. A terminal resolution failure returns its reason in `Err`.
pub(crate) fn kernel_read(
    host: &dyn Reads,
    serial: &str,
    whole: &Recorded,
    ahead: Ahead<'_>,
) -> Result<Option<String>, String> {
    Ok(kernel_node(host, serial, whole, ahead)?.and_then(|read| read(ahead)))
}

/// `end` gives the owner's absolute deadline in microseconds on the monotonic clock shared by the worker and timer.
#[derive(Clone, Copy)]
pub(crate) struct ReadDeadline<'a> {
    pub(crate) end: u64,
    pub(crate) clock: &'a dyn Fn() -> Option<u64>,
}

const READ_CLOCK: &str = "the clock is unread during the block node's wait";

impl ReadDeadline<'_> {
    pub(crate) fn reserved_end(self) -> u64 {
        self.end.saturating_sub(NODE_RESERVE_US)
    }

    pub(crate) fn remaining(self) -> Result<Duration, String> {
        let now = (self.clock)().ok_or_else(|| READ_CLOCK.to_owned())?;
        Ok(Duration::from_micros(self.end.saturating_sub(now)))
    }

    pub(crate) fn poll(self) -> Result<Option<(Duration, u64)>, String> {
        let now = (self.clock)().ok_or_else(|| READ_CLOCK.to_owned())?;
        Ok(poll_slice(now, self.end))
    }
}

/// The caller waits on its absolute deadline while an admitted read runs on a detached thread.
pub(crate) fn read_within(
    read: NodeRead,
    deadline: ReadDeadline<'_>,
) -> Result<Option<String>, String> {
    read_started(read, deadline, threaded, clock_us, pipe_ready)
}

#[cfg(test)]
pub(crate) fn read_inline(
    read: NodeRead,
    deadline: ReadDeadline<'_>,
) -> Result<Option<String>, String> {
    Ok(read(&|| inside((deadline.clock)(), deadline.end)))
}

pub(crate) fn read_started(
    read: NodeRead,
    deadline: ReadDeadline<'_>,
    start: impl FnOnce(Reading) -> io::Result<()>,
    clock: impl Fn() -> Option<u64> + Send + 'static,
    ready: impl FnOnce(&PipeReader, u64) -> io::Result<bool>,
) -> Result<Option<String>, String> {
    let offered = deadline.remaining()?;
    if offered.is_zero() {
        return Err("the block node's read has no time left and is not started".to_owned());
    }
    let wait_error = |error: io::Error| format!("the block node's wait: {:?}", error.kind());
    let (notification, signal) = io::pipe().map_err(wait_error)?;
    let (answers, answer) = mpsc::sync_channel(1);
    let waiting = Arc::new(());
    let caller = Arc::downgrade(&waiting);
    let end = deadline.end;
    let reading = move || {
        let unread = std::cell::Cell::new(false);
        let ahead = || match clock() {
            Some(now) => caller.strong_count() != 0 && !unread.get() && now < end,
            None => {
                unread.set(true);
                false
            }
        };
        let read = if ahead() { read(&ahead) } else { None };
        let result = if unread.get() {
            Err(READ_CLOCK.to_owned())
        } else {
            Ok(read)
        };
        drop(answers.send(result));
        drop(signal);
    };
    start(Box::new(reading))
        .map_err(|error| format!("the block node's read: its thread: {:?}", error.kind()))?;
    let timed_out = || {
        format!(
            "the block node's read gave no answer inside the {} ms its caller had left",
            offered.as_millis()
        )
    };
    if deadline.remaining()?.is_zero() || !ready(&notification, end).map_err(wait_error)? {
        return Err(timed_out());
    }
    if deadline.remaining()?.is_zero() {
        return Err(timed_out());
    }
    answer
        .try_recv()
        .map_err(|_| "the block node's read ended with no answer".to_owned())?
}

pub(crate) fn poll_slice(now: u64, end: u64) -> Option<(Duration, u64)> {
    (now < end).then(|| {
        let wake = now.saturating_add(NODE_POLL_US).min(end);
        (Duration::from_micros(wake.saturating_sub(now)), wake)
    })
}

fn monotonic_at(end: u64) -> io::Result<libc::timespec> {
    const US_PER_SECOND: u64 = 1_000_000;
    let seconds = libc::time_t::try_from(end / US_PER_SECOND).map_err(io::Error::other)?;
    let nanos = libc::c_long::try_from(end % US_PER_SECOND * 1_000).map_err(io::Error::other)?;
    Ok(libc::timespec {
        tv_sec: seconds,
        tv_nsec: nanos,
    })
}

pub(crate) fn pause_node(_: Duration, wake: u64) {
    let Ok(at) = monotonic_at(wake) else {
        return;
    };
    loop {
        // SAFETY: `&at` points to an initialized monotonic timestamp. With `TIMER_ABSTIME`, `clock_nanosleep` ignores the remainder pointer.
        let result = unsafe {
            libc::clock_nanosleep(
                libc::CLOCK_MONOTONIC,
                libc::TIMER_ABSTIME,
                &at,
                std::ptr::null_mut(),
            )
        };
        if result != libc::EINTR {
            break;
        }
    }
}

fn pipe_ready(pipe: &PipeReader, end: u64) -> io::Result<bool> {
    let setting = libc::itimerspec {
        it_interval: libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: monotonic_at(end)?,
    };
    // SAFETY: The arguments select the monotonic clock and an owned close-on-exec descriptor.
    let timer = unsafe { libc::timerfd_create(libc::CLOCK_MONOTONIC, libc::TFD_CLOEXEC) };
    if timer < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `timer` is a new descriptor owned by this call.
    let timer = unsafe { OwnedFd::from_raw_fd(timer) };
    // SAFETY: `setting` is initialized and the old timer value is discarded.
    if unsafe {
        libc::timerfd_settime(
            timer.as_raw_fd(),
            libc::TFD_TIMER_ABSTIME,
            &setting,
            std::ptr::null_mut(),
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut watched = [pipe.as_raw_fd(), timer.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    loop {
        // SAFETY: `watched` holds two live descriptors and two writable poll records.
        if unsafe { libc::poll(watched.as_mut_ptr(), 2, -1) } >= 0 {
            return Ok(watched[1].revents == 0 && watched[0].revents & libc::POLLHUP != 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// `unrecorded_read` reads only after verifying that the opened block node shows `serial`.
pub(crate) fn unrecorded_read(host: &dyn Reads, serial: &str, ahead: Ahead<'_>) -> Option<String> {
    if !ahead() {
        return None;
    }
    let controller = host.resolved(serial).ok()?;
    let open = Box::new(node_opened);
    node_read(
        host.host(),
        controller.namespace(),
        open,
        |rdev| {
            let sys = host.host().sys();
            ahead() && shown_identity(sys, &node_serial(sys, rdev)).as_deref() == Some(serial)
        },
        ahead,
    )
}

/// The opener defers content reads to `first_block`. `rdev` and `block` must describe the same open file that `first_block` reads at offset 0. `node_read` passes `first_block` a `BLOCK`-aligned slice of `BLOCK` bytes only after `block` identifies a block device, `rdev` matches the namespace's `dev` entry, and the caller's identity check accepts `rdev`.
pub(crate) struct OpenedNode {
    pub(crate) rdev: u64,
    pub(crate) block: bool,
    pub(crate) first_block: FirstBlock,
}

pub(crate) type FirstBlock = Box<dyn FnOnce(&mut [u8]) -> io::Result<usize>>;

pub(crate) type Opener = Box<dyn FnOnce(&Path) -> Option<OpenedNode> + Send>;

fn node_opened(path: &Path) -> Option<OpenedNode> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECT | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    Some(OpenedNode {
        rdev: meta.rdev(),
        block: meta.file_type().is_block_device(),
        first_block: Box::new(move |block| file.read_at(block, 0)),
    })
}

fn node_read(
    host: &Host,
    namespace: &str,
    open: Opener,
    same: impl FnOnce(u64) -> bool,
    ahead: Ahead<'_>,
) -> Option<String> {
    if !ahead() {
        return None;
    }
    let node = open(&host.dev().join(namespace))?;
    let number = format!("{}:{}", libc::major(node.rdev), libc::minor(node.rdev));
    let named = (host.sys().join("block")).join(namespace);
    if !node.block
        || !ahead()
        || shown_attribute(host.sys(), &named.join("dev")) != Some(number)
        || !same(node.rdev)
    {
        return None;
    }
    let mut buffer = vec![0u8; 2 * BLOCK];
    let at = buffer.as_ptr().align_offset(BLOCK);
    let block = buffer.get_mut(at..at.saturating_add(BLOCK))?;
    ahead().then(|| read_label((node.first_block)(block)))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReleaseReadError {
    Step(String),
    Resolution(String),
    Unreturned,
}

impl ReleaseReadError {
    pub(crate) fn reason(self) -> String {
        match self {
            Self::Step(why) | Self::Resolution(why) => why,
            Self::Unreturned => {
                "the volume's block node did not return inside the limit".to_owned()
            }
        }
    }
}

pub(crate) fn released_then<T, R>(
    release: impl FnOnce() -> Result<T, String>,
    deadline: impl FnOnce() -> u64,
    mut read: impl FnMut(&T) -> Result<Option<R>, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    pause: impl Fn(Duration, u64),
) -> Result<R, ReleaseReadError> {
    let admitted = release().map_err(ReleaseReadError::Step)?;
    let limit_us = deadline();
    awaited(|| read(&admitted).transpose(), clock, limit_us, pause)
        .ok_or(ReleaseReadError::Unreturned)?
        .map_err(ReleaseReadError::Resolution)
}

pub(crate) fn release(
    serial: &str,
    whole: Option<&Recorded>,
    binder: &dyn Steps,
    deadline: impl FnOnce() -> u64,
) -> Released {
    let mut now = clock_us;
    let limit_us = deadline();
    released_then(
        || {
            binder.release(
                serial,
                whole,
                &ReadDeadline {
                    end: limit_us,
                    clock: &clock_us,
                },
            )
        },
        || limit_us,
        |admitted| kernel_read(binder, serial, admitted, &|| inside(clock_us(), limit_us)),
        &mut now,
        pause_node,
    )
    .map_err(ReleaseReadError::reason)
}

/// `sealed_by` publishes the run's record through `publish` and returns the end that the run reports. `publish` returns, beside its result, the file it wrote where the writer handed that file back, beside success and beside an error that follows the writer's rename, and `stood` is the file that stood at the record's name ahead of the first publication. Where the publication fails, that end reads exit 1 with no measure, a null verdict and the error's kind under `unsynced`, and `sealed_by` publishes the amended record in the first one's place.
///
/// `sealed_by` calls `retire` at most once and hands it the files it holds, the newest first. These are the files of this seal: the file that each of its publications returned, and `stood`. `retire` takes an entry from the record's name only while that name holds a file it is handed, and it never unlinks the record's name itself: the retirement of [`sealed`] goes through [`state::unlinked`], which renames the entry to a name of this process, compares it there with the handed file and unlinks that name at a further lookup. So a record of this seal that stands at the record's name, or has returned to it, is taken whichever of the seal's files it is, and an entry there that is none of them stays, or is put back where a removal took it aside. The entry that is unlinked is the handed file only while no other writer changes the name aside between that comparison and the unlink, as the doc of [`state::unlinked`] states. Behind a first publication whose error [`state::foreign_staging`] or [`state::replaced`] reads true for, `sealed_by` publishes no second time and hands `retire` the file that this publication returned and then `stood`: a staging conflict refuses the publication ahead of its rename and returns no file, and an error of kind `AlreadyExists` that follows the rename reads as a staging conflict as well and returns the file that the rename installed. Where the amended publication fails, replaced or not, it hands `retire` the file that the amended publication returned, then the file that the first publication returned, then `stood`. On each of these roads it calls `retire` also where it holds no file, with none. `retire` returns whether it was handed a file and no removal of it removed an entry or failed: every one found the record's name absent or holding another file. Behind such a retirement no removal has synced the state directory for the seal's own renames, and `sealed_by` calls `settle` once, with [`UNREMOVED`], unless it called `settle` for a replaced publication ahead of that retirement. Where `sealed_by` holds no file, nothing is removed and nothing more is synced, and an entry at the record's name stays there. Where a removal fails at or ahead of its rename aside, the entry stays at the record's name; where the unlink behind that rename fails, the entry stands at the name aside and the record's name is vacant; where the return of another writer's entry to the record's name fails, that entry stands at the name aside; and where the directory's open or sync behind the unlink fails, the entry is unlinked and the removal's durability is unproven. The end reads exit 1 on each of these roads, and the seal says no line for a failed removal.
///
/// Where the error of the first or of the amended publication reads [`state::replaced`], one look at the record's name behind the rename, the writer's or the publication's own, read another file than the one this publication wrote: one that another writer renamed onto that name behind the seal's rename, or one that took the staging name behind the publication's check of it and that the seal's own rename installed, which can hold bytes its writer had not finished or synced, or be a hard link of this seal's first record or of the record that stood at the name ahead of the seal. The error says nothing of the entry at the name when `sealed_by` acts: another writer can have put the written file back, or removed the entry, behind that look. `sealed_by` writes nothing over the entry at the name, and it calls `settle` once, with [`REPLACED`], the sync of the state directory behind that publication's return. It then retires as behind every other failed publication, and takes an entry from the record's name only while that name holds a file of this seal, under the limit that the doc of [`state::unlinked`] states. Behind a replaced first publication it hands `retire` the file that this publication returned and then `stood`, and behind a replaced amended publication the amended publication's file, the first publication's file and then `stood`. Where a hard link of a record that the seal holds stood at the staging name for the publication's rename and the record's name still linked that same file, that rename changed nothing and the name keeps that record, the seal's first one or the one that stood there ahead of the seal, which can read exit 0, and the retirement removes it, while an entry of another inode keeps its inode and its bytes. It calls no second `settle` behind that retirement, also where the retirement removed nothing. Where the sync fails, or where a directory sync of one of this seal's own publications failed ahead of it, the durable entry at the record's name is unknown and can be the seal's first record, which can read exit 0: a later sync that passes does not prove that the changes of an earlier failed sync are durable, and the seal says no line for the earlier failure. Where a look, the writer's or the publication's own, read another file and the writer's directory sync failed as well, the publication reports the replacement alone, and the seal does not say that its own sync failed: behind a first publication the end's `unsynced` word is then the replacement's kind and not the failed sync's, and behind an amended one it stays the first publication's.
///
/// The rule reaches a replacement that the publication reports and no other. In both forms of the cell a publication reports one where its own look behind the writer's return reads another file by device and inode, beside the writer's success and beside an error of the writer that follows its rename, a failed directory sync's among them. In the head form it also reports one where the writer's look at the record's name behind its rename, ahead of its directory sync, reads another file, whether or not that sync fails as well; the start form's writer takes no look. A look that finds the name absent, and a look that fails, report none, and neither withdraws one that the writer's look reported. Behind a first publication whose error then reads neither as a replacement nor as a staging conflict the seal publishes its amended record, which at a vacant name is written over nobody's file. The publication takes no look behind an error of the writer that hands no file back: one ahead of a completed rename and, in the head form, a failed unlock of the written file behind it. An entry that takes the name behind the publication's own look and ahead of the amended publication's rename is not seen, and the amended publication replaces it; where the amended publication fails ahead of its rename, `retire` is handed the first publication's file, which the name no longer holds, and the other writer's entry stays.
pub(crate) fn sealed_by(
    mut ended: Ended,
    stood: Option<File>,
    mut publish: impl FnMut(&[u8]) -> (Option<File>, io::Result<()>),
    retire: impl FnOnce(&[File]) -> bool,
    settle: impl Fn(&str),
) -> Ended {
    let (first, published) = publish(ended.text().as_bytes());
    let Err(error) = published else {
        return ended;
    };
    ended.unsynced(error.kind());
    let replaced = |error: &io::Error| {
        let replaced = state::replaced(error);
        if replaced {
            settle(REPLACED);
        }
        replaced
    };
    let settled = replaced(&error);
    let (second, settled) = match settled || state::foreign_staging(&error) {
        true => (None, settled),
        false => {
            let (second, published) = publish(ended.text().as_bytes());
            let Err(again) = published else {
                return ended;
            };
            (second, replaced(&again))
        }
    };
    let held: Vec<File> = [second, first, stood].into_iter().flatten().collect();
    if retire(&held) && !settled {
        settle(UNREMOVED);
    }
    ended
}

/// The act that the seal's sync of the state directory follows, as its line on the error stream names it: a
/// publication that reports another entry at the record's name.
pub(crate) const REPLACED: &str = "a replaced publication";

/// The act that a sync of the state directory follows where every removal of a retirement found the name absent
/// or holding another file.
pub(crate) const UNREMOVED: &str = "a retirement that removed nothing";

/// `unlinked_in_turn` hands each file of `held` to [`state::unlinked`] at `dir/name`, in the order of `held`, and
/// drops each result. It returns whether it was handed a file and no call removed an entry or failed at its
/// removal: each returned `Ok(false)`, for an absent name, or an error that [`state::replaced`] reads true for,
/// for another file at the name.
fn unlinked_in_turn(dir: &Path, name: &str, held: &[File]) -> bool {
    let nothing = |file: &&File| match state::unlinked(dir, name, file) {
        Ok(removed) => !removed,
        Err(error) => state::replaced(&error),
    };
    !held.is_empty() && held.iter().filter(nothing).count() == held.len()
}

/// `synced_behind` syncs the state directory `dir` through [`state::sync_directory`] and says a failure of that
/// sync on the error stream, with `name` and with `behind`, the act that the sync follows.
fn synced_behind(dir: &Path, name: &str, behind: &str) {
    if let Err(error) = state::sync_directory(dir) {
        let kind = error.kind();
        super::said::said(format_args!(
            "measure: {name}: the state directory's sync behind {behind}: {kind:?}"
        ));
    }
}

/// `sealed` requires the caller to hold the state directory's owner lock for publication. When `locked` is false, the record reads exit 1 with `unsynced`, and the seal reads and writes nothing in the state directory. Under the lock it looks at the record's name ahead of the first publication and holds the entry that stands there, a link itself included and a directory excepted; where the open of that entry or the read of its type fails, it holds none, as for an absent name, and says no line. Its retirement hands each file to [`state::unlinked`] in turn and drops the result of each removal. Its sync, behind a replaced publication and behind a retirement that removed nothing, is [`state::sync_directory`], whose failure it says on the error stream.
pub(crate) fn sealed(inputs: &Inputs, ended: Ended, locked: bool) -> Ended {
    let (dir, name) = (&inputs.state, super::record::RECORD);
    let stood = locked.then(|| state::named(dir, name)).flatten();
    let publish = |line: &[u8]| match locked {
        true => state::published(dir, name, line),
        false => {
            let unlocked = io::Error::new(io::ErrorKind::WouldBlock, "the owner lock");
            (None, Err(unlocked))
        }
    };
    let retire = |held: &[File]| unlinked_in_turn(dir, name, held);
    let settle = |behind: &str| synced_behind(dir, name, behind);
    sealed_by(ended, stood, publish, retire, settle)
}

pub(crate) fn sealing_inputs(inputs: &Inputs, lock: Option<&OwnerLock>) -> Inputs {
    let state = lock.map_or_else(|| inputs.state.clone(), binding::held_state);
    Inputs {
        state,
        ..inputs.clone()
    }
}

pub(crate) fn finished(inputs: &Inputs, ended: Ended, locked: bool, out: &mut impl Write) -> i32 {
    let ended = sealed(inputs, ended, locked);
    let printed = (ended.measures.iter())
        .try_for_each(|measure| {
            let (tag, text) = measure.split_once(' ').unwrap_or((measure, ""));
            tagged(out, tag, text)
        })
        .and_then(|()| {
            let mut lines = ended.lines().into_iter();
            lines.try_for_each(|(tag, line)| tagged(out, tag, &line))
        });
    match printed {
        Ok(()) => ended.exit,
        Err(error) => {
            super::said::said(format_args!("measure: standard output: {:?}", error.kind()));
            1
        }
    }
}

/// `finished_held` prints the end through `finished` and then runs `hold`, under a `Deferred` scope: the line of a failed print waits in the queue while `hold` runs. Under a caller's scope the line stays in that scope's queue, and with no caller's scope it is written at the return.
pub(crate) fn finished_held(
    inputs: &Inputs,
    ended: Ended,
    locked: bool,
    out: &mut impl Write,
    hold: impl FnOnce(),
) -> i32 {
    let _said = super::said::Deferred::begin();
    let exit = finished(inputs, ended, locked, out);
    hold();
    exit
}

/// `published` publishes the samples under the owner lock and returns their digest where the publication
/// succeeds. It looks at the samples' name ahead of the publication and holds the entry that stands there, a
/// link itself included and a directory excepted; where the open of that entry or the read of its type fails,
/// it holds none, as for an absent name. Behind a failed publication, replaced or not, it hands to
/// [`state::unlinked`], in turn, the file that the publication wrote, where the publication handed one back, and
/// then the entry of its look, and it drops the result of each removal; where it holds neither it unlinks
/// nothing and syncs nothing. Each removal takes an entry from the samples' name only while that name holds
/// the handed file, and unlinks it at a name aside under the limit that the doc of [`state::unlinked`] states.
/// Where it held a file and every removal found the samples' name absent or holding
/// another file, it syncs the state directory once and says a failure of that sync on the error stream, as the
/// record's seal does.
pub(crate) fn published(lock: &OwnerLock, text: &str) -> Option<String> {
    let (held, name) = (binding::held_state(lock), super::record::SAMPLES);
    let stood = state::named(&held, name);
    let (wrote, written) = state::published(&held, name, text.as_bytes());
    if written.is_err() {
        let files: Vec<File> = [wrote, stood].into_iter().flatten().collect();
        if unlinked_in_turn(&held, name, &files) {
            synced_behind(&held, name, UNREMOVED);
        }
    }
    written.is_ok().then(|| sha256_of(text.as_bytes()))
}

#[cfg(test)]
thread_local! {
    /// When `custody` is empty, `resealed` takes the callback stored in `REACQUIRING` and runs it before it
    /// acquires the claimed directory's lock.
    pub(crate) static REACQUIRING: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

const CLAIMED: [&str; 4] = [
    super::record::IDENTITY,
    CLAIM_MARK,
    super::record::RECORD,
    super::record::SAMPLES,
];

/// `Claim` keeps the directory a command admitted and the entries at the names of `CLAIMED` open, so a later
/// comparison by device and inode names the same directory and the same entries. `None` records a name that had
/// no entry.
pub(crate) struct Claim {
    dir: File,
    place: (u64, u64),
    entries: Vec<Option<File>>,
}

impl Claim {
    pub(crate) fn of(lock: &OwnerLock) -> io::Result<Self> {
        let held = binding::held_state(lock);
        let opened = |flags: libc::c_int, path: &Path| {
            let flags = libc::O_PATH | flags;
            (OpenOptions::new().read(true).custom_flags(flags)).open(path)
        };
        let dir = opened(libc::O_DIRECTORY, &held)?;
        let meta = dir.metadata()?;
        let entry = |name: &&str| match opened(libc::O_NOFOLLOW, &held.join(name)) {
            Ok(entry) => Ok(Some(entry)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        };
        let entries = CLAIMED.iter().map(entry).collect::<io::Result<_>>()?;
        let place = (meta.dev(), meta.ino());
        Ok(Self {
            dir,
            place,
            entries,
        })
    }

    pub(crate) fn dir(&self) -> (u64, u64) {
        self.place
    }

    /// `stands` is true only where `lock` holds the claimed directory and every name of `CLAIMED` still holds the
    /// entry, or the absence, that `of` captured. For a name recorded as `None`, only `NotFound` confirms absence.
    fn stands(&self, lock: &OwnerLock) -> bool {
        let held = binding::held_state(lock);
        let kept = |(name, entry): (&&str, &Option<File>)| {
            let named = held.join(name);
            match entry {
                Some(entry) => state::installed(&named, entry).is_ok(),
                None => fs::symlink_metadata(&named)
                    .is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
            }
        };
        state_of(lock).is_ok_and(|dir| dir == self.place)
            && CLAIMED.iter().zip(&self.entries).all(kept)
    }

    /// `locked` takes the owner lock of the claimed directory through that directory's descriptor, so its lock
    /// file is an entry of that directory even when another directory stands at the state path.
    fn locked(&self) -> io::Result<OwnerLock> {
        let number = self.dir.as_raw_fd().to_string();
        OwnerLock::acquire(&Path::new("/proc/thread-self/fd").join(number))
    }
}

/// `resealed` returns a lock only where `Claim::stands` passes for it. A custody lock that fails the check stays
/// with the caller. With no custody lock, the lock taken by `Claim::locked` is returned only where `state` also
/// names the claimed directory.
pub(crate) fn resealed(
    state: &Path,
    claim: &Claim,
    custody: &mut Option<OwnerLock>,
) -> Option<OwnerLock> {
    if custody.is_some() {
        return custody.take_if(|lock| claim.stands(lock));
    }
    #[cfg(test)]
    if let Some(between) = REACQUIRING.take() {
        between();
    }
    let lock = claim.locked().ok()?;
    let named = dir_identity(state).is_ok_and(|named| named == claim.dir());
    (named && claim.stands(&lock)).then_some(lock)
}

pub(crate) fn published_admitted(
    state: &Path,
    claim: &Claim,
    custody: &mut Option<OwnerLock>,
    samples: Option<&str>,
) -> (Option<OwnerLock>, Option<String>) {
    let sealing = resealed(state, claim, custody);
    let digest = (sealing.as_ref().zip(samples)).and_then(|(lock, text)| published(lock, text));
    (sealing, digest)
}

pub(crate) fn published_pinned(
    state: &Path,
    claim: &Claim,
    custody: &mut Option<OwnerLock>,
    samples: Option<String>,
) -> (Option<OwnerLock>, Result<Pinned, String>) {
    published_pinned_by(state, claim, custody, samples, Pinned::moved)
}

/// `published_pinned_by` returns the copy `seal` made only where `published_admitted` returns a digest. A refusal
/// of `seal` causes `published_pinned_by` to pass `None` to `published_admitted` and return `UNPUBLISHED` with the
/// error kind; any other end without a digest returns `UNPUBLISHED` alone.
pub(crate) fn published_pinned_by(
    state: &Path,
    claim: &Claim,
    custody: &mut Option<OwnerLock>,
    samples: Option<String>,
    seal: impl FnOnce(String) -> io::Result<Pinned>,
) -> (Option<OwnerLock>, Result<Pinned, String>) {
    let mapped = |copy: Pinned| copy.mapped().map(|bytes| (bytes, copy));
    let copy = samples.map(|text| seal(text).and_then(mapped)).transpose();
    let text = match &copy {
        Ok(Some((bytes, _))) => std::str::from_utf8(bytes).ok(),
        _ => None,
    };
    let (sealing, digest) = published_admitted(state, claim, custody, text);
    let copy = match copy {
        Ok(copy) => (digest.and(copy).map(|(_, copy)| copy)).ok_or_else(|| UNPUBLISHED.to_owned()),
        Err(error) => Err(format!(
            "{UNPUBLISHED}: its sealed copy: {:?}",
            error.kind()
        )),
    };
    (sealing, copy)
}

pub(crate) fn stopped_in(custody: Option<&OwnerLock>, sealed: &Path) -> PathBuf {
    custody.map_or_else(|| sealed.to_owned(), binding::held_state)
}

/// `shed` frees the sample text when `ran.samples.whole()` returns true, preserving `cut` and `opens`.
pub(crate) fn shed(mut ran: Ran) -> Ran {
    if ran.samples.whole() {
        ran.samples = ran.samples.shed();
    }
    ran
}

pub(crate) fn guarded(
    kept: Result<(), String>,
    judge: impl FnOnce() -> Result<Vec<String>, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
) -> Result<Vec<String>, Unjudged> {
    if let Err(why) = kept {
        return Err(Unjudged { why, late: false });
    }
    let judged = judge();
    let late = !inside(clock(), limit_us);
    match judged {
        Ok(lines) if !late => Ok(lines),
        Ok(_) => Err(Unjudged {
            why: JUDGE_LATE.to_owned(),
            late,
        }),
        Err(why) => Err(Unjudged { why, late }),
    }
}

/// For each level of `path` with a parent, `walked` passes the canonical parent and the level to `visit`, in that order. `walked` tests the path that `probe` returns for that pair for a symlink and reads the link through it. At a symlink, `walked` also visits the target path, resolving relative targets against the canonical parent.
fn walked(
    path: &Path,
    links: usize,
    probe: &dyn Fn(&Path, &Path) -> PathBuf,
    visit: &mut dyn FnMut(&Path, &Path),
) -> io::Result<()> {
    let levels: Vec<&Path> = path.ancestors().collect();
    for level in levels.into_iter().rev() {
        let Some(parent) = level.parent() else {
            continue;
        };
        let parent = match parent.as_os_str().is_empty() {
            true => Path::new("."),
            false => parent,
        };
        let holder = fs::canonicalize(parent)?;
        visit(&holder, level);
        let probed = probe(&holder, level);
        let linked = match fs::symlink_metadata(&probed) {
            Ok(meta) => meta.file_type().is_symlink(),
            Err(error) if error.kind() == io::ErrorKind::NotFound && level == path => false,
            Err(error) => return Err(error),
        };
        if linked {
            let fewer = links.checked_sub(1);
            let fewer = fewer.ok_or_else(|| io::Error::from_raw_os_error(libc::ELOOP))?;
            let target = holder.join(fs::read_link(&probed)?);
            walked(&target, fewer, probe, visit)?;
        }
    }
    Ok(())
}

pub(crate) fn persisted(dir: &Path) -> io::Result<()> {
    persisted_by(dir, &mut |holder| File::open(holder)?.sync_all())
}

pub(crate) fn persisted_by(
    dir: &Path,
    sync: &mut dyn FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut found: Vec<PathBuf> = Vec::new();
    let spelled = |_: &Path, level: &Path| level.to_owned();
    walked(dir, 40, &spelled, &mut |holder, _| {
        if !found.iter().any(|known| known == holder) {
            found.push(holder.to_owned());
        }
    })?;
    found.iter().try_for_each(|holder| sync(holder))
}

/// `tools_of` opens the tools binary once and pins its sealed image; `inputs.tools` retains the operator's path. If the path fails to resolve to an executable ELF file, the outer `Err` identifies `KESTRIKE_CELL_TOOLS`. The inner `Err` identifies the image-processing step that failed.
fn tools_of(inputs: &Inputs) -> Result<Result<Tools, String>, String> {
    match Tools::pinned(&inputs.tools) {
        Ok(tools) => Ok(Ok(tools)),
        Err(Unpinned::File) => {
            let rule = "a regular file with an execute bit that the command opens";
            Err(Reader::refused(
                "TOOLS",
                &inputs.tools.display().to_string(),
                rule,
            ))
        }
        Err(Unpinned::Image(refused)) => Ok(Err(refused)),
    }
}

/// `pinned` returns the pinned tools of `inputs`, or either refusal of [`tools_of`] as its text.
#[cfg(test)]
pub(crate) fn pinned(inputs: &Inputs) -> Result<Tools, String> {
    tools_of(inputs).and_then(|image| image)
}

/// `runnable` returns the pinned tools of a run, or the image's refusal with the standing that `step` leaves where no bind was tried.
pub(crate) fn runnable(
    tools: &Result<Tools, String>,
    step: Binding,
) -> Result<&Tools, (String, Standing)> {
    (tools.as_ref()).map_err(|refused| (refused.clone(), standing_of(step)))
}

pub(crate) struct Checked {
    pub(crate) inputs: Inputs,
    pub(crate) workload: Workload,
    pub(crate) plan: Plan,
    pub(crate) executable_sha256: String,
    /// `Err` names the step of the sealed image that was refused.
    pub(crate) tools: Result<Tools, String>,
    pub(crate) shape: Option<serde_json::Value>,
    pub(crate) compare: Compare,
    /// The turn and the pace of a run whose fills take their bodies in fragments.
    pub(crate) arrival: Option<(Turn, u64)>,
    pub(crate) end: End,
    pub(crate) clock: Provider,
    pub(crate) journal: Word,
    /// The plan's grant for the rates stated of the volume, `None` where none is stated.
    pub(crate) rated: Option<binding::Rated>,
    pub(crate) cpus: Cpus,
    pub(crate) step: Option<Step>,
    pub(crate) hugepages: Option<serde_json::Value>,
    /// The sealed copy of the targets file that `inputs.targets` names.
    targets: Option<Pinned>,
    bytes: Vec<u8>,
    limit_us: u64,
}

impl Checked {
    /// `targets_sha256` returns the sealed copy's digest where `inputs.targets` names a file and `None` otherwise.
    #[cfg(test)]
    pub(crate) fn targets_sha256(&self) -> Option<&str> {
        self.targets.as_ref().map(Pinned::sha256)
    }
}

/// `deepest` returns the longest ancestor of `path`, `path` itself included, whose entry `symlink_metadata` reads, or `/` where it reads none. A lookup through a regular file fails like an absent entry, so for a path below a regular file `deepest` returns that file, and [`located`] joins the rest of the path to the file's resolved path.
fn deepest(path: &Path) -> &Path {
    let named = |level: &&Path| match (level.parent(), level.file_name()) {
        (Some(parent), Some(name)) => fs::symlink_metadata(parent.join(name)).is_ok(),
        _ => fs::symlink_metadata(level).is_ok(),
    };
    path.ancestors().find(named).unwrap_or(Path::new("/"))
}

/// `located` accepts a missing suffix when the ancestor returned by `deepest` resolves. A dangling symlink at that ancestor causes `located` to return a canonicalization error.
fn located(path: &Path) -> io::Result<PathBuf> {
    let standing = deepest(path);
    let below = path.strip_prefix(standing).unwrap_or(Path::new(""));
    Ok(fs::canonicalize(standing)?.join(below))
}

/// Owned top-level names and their staged variants recognized by [`binding::staged_record`] reserve their subtrees under `state`. Ownership includes this process's record and samples aside names ([`state::aside_name`]) because the pre-run sweep removes files at those paths. A first name that [`binding::swept`] accepts as it is spelled, ahead of any strip of a staging suffix, reserves its subtree as well: the acquisition of the owner lock unlinks an eligible file at such a staging name, `mappings.tmp`, `authority.tmp`, and `authority-refused-` or `authority-unconfirmed-` with 64 lowercase hexadecimal digits and `.tmp`, compared byte for byte by the binder's own rule. The start form's `binding::swept` accepts no name, since the start commit's acquisition sweeps nothing.
pub(crate) fn owned(state: &Path, entry: &Path) -> bool {
    let own = [
        super::record::RECORD,
        super::record::SAMPLES,
        super::record::IDENTITY,
        MEASURES,
        TAPE,
        UNSTOPPED,
        state::OWNER,
        state::SCOPE,
        "mappings",
        "bind.lock",
        binding::HANDOFF,
        binding::DISCARD,
    ];
    let asides = [super::record::RECORD, super::record::SAMPLES].map(state::aside_name);
    let below = entry.strip_prefix(state).ok();
    let first = below.and_then(|below| below.components().next());
    first.is_some_and(|first| {
        let spelled = first.as_os_str().as_encoded_bytes();
        let name = binding::staged_record(spelled).unwrap_or(spelled);
        let store = crate::soak::STORE_DIR.as_bytes();
        binding::swept(spelled)
            || own.iter().any(|own| own.as_bytes() == name)
            || asides.iter().any(|aside| aside.as_bytes() == name)
            || name.split(|byte| *byte == b'.').next() == Some(store)
    })
}

/// `collides` checks the spelling of the path [`located`] returns and the named entries `walked` visits, including entries in symlink targets. A mount alias or hard link can reach an entry under the state directory while every checked path falls outside `state`. A later open resolves `path` again and can reach a replacement for a directory `walked` visited.
///
/// # Errors
///
/// `collides` propagates a `walked` error even if a visited entry matched. It propagates a `located` error only if no visited entry matched.
pub(crate) fn collides(state: &Path, path: &Path) -> io::Result<bool> {
    let mut crossed = false;
    let entry = |holder: &Path, level: &Path| match level.file_name() {
        Some(name) => holder.join(name),
        None => level.to_owned(),
    };
    walked(deepest(path), 40, &entry, &mut |holder, level| {
        crossed |= level.file_name().is_some() && owned(state, &entry(holder, level));
    })?;
    Ok(crossed || owned(state, &located(path)?))
}

/// [`binding::granted`] evaluates the stated volume rates under the owner's reservation limits using `Plan::starting`.
pub(crate) type Granted = fn(
    &str,
    Option<(u64, u64)>,
    crate::storage::ReservationLimits,
) -> Result<Option<binding::Rated>, String>;

pub(crate) fn cell_checked(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<Checked, String> {
    checked_over(var, Arena::Cell, binding::patch_sets(), binding::granted)
}

#[cfg(test)]
pub(crate) fn checked(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<Checked, String> {
    checked_over(var, Arena::Stand, binding::patch_sets(), binding::granted)
}

/// A `candidate` run requires matching installed and committed patch sets because its sealed row uses the commit's native library. `patched` accepts every other class.
///
/// # Errors
///
/// For the class `candidate`, `patched` returns an error that starts with `KESTRIKE_CELL_CLASS` and names both patch sets when `installed` is `None` or differs from `committed`. The error names a `None` as `none`.
pub(crate) fn patched(
    class: &str,
    (installed, committed): (Option<&str>, &str),
) -> Result<(), String> {
    if class != "candidate" || installed == Some(committed) {
        return Ok(());
    }
    let installed = installed.unwrap_or("none");
    Err(format!(
        "KESTRIKE_CELL_CLASS: candidate asks for a sealed row, which a run takes over the commit's native library: the install states the patch set {installed} and the commit {committed}"
    ))
}

/// The attach budget of `kind`. A run of the product's owner, whose record states the engine bytes, attaches no volume of the
/// cell's, and the owner's plan budgets its own attach.
fn budget_of(shape: &Shape, kind: &str) -> usize {
    match shape.record.as_ref().and_then(Record::budget) {
        Some(_) => usize::MAX,
        None => binding::attach_budget(kind),
    }
}

pub(crate) fn checked_over(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    arena: Arena,
    sets: (Option<&str>, &str),
    granted: Granted,
) -> Result<Checked, String> {
    let cpus = cpus()?;
    startable(&cpus)?;
    let inputs = Inputs::read(var)?;
    binding::head_form! {
        if arena == Arena::Cell {
            super::counted::owner_worded(var)?;
        }
    }
    let (mut compare, end, clock, fills) = match arena {
        Arena::Cell => (
            Compare::named(var)?,
            End::named(var)?,
            Provider::named(var)?,
            fills_named(var)?,
        ),
        #[cfg(test)]
        Arena::Stand => (Compare::Whole, End::Refill, Provider::Scripted, None),
    };
    let mut budget: Option<usize> = None;
    binding::head_form! {
        if matches!(arena, Arena::Cell)
            && let Some((stated, bytes)) = super::counted::stated(var)?
        {
            (compare, budget) = (stated, Some(bytes));
        }
    }
    let gets = match arena {
        Arena::Cell => gets_named(var)?,
        #[cfg(test)]
        Arena::Stand => None,
    };
    let journal = match arena {
        Arena::Cell => Word::named(var)?.beside(clock == Provider::Segment)?,
        #[cfg(test)]
        Arena::Stand => Word::Closed,
    };
    let bodies = match arena {
        Arena::Cell => arrival::Word::named(var)?,
        #[cfg(test)]
        Arena::Stand => arrival::Word::Whole,
    };
    if inputs.class != "characterization" {
        if bodies == arrival::Word::Fragments {
            let (variable, word) = (arrival::Word::VARIABLE, bodies.word());
            return Err(Reader::refused(variable, word, arrival::SEALED));
        }
        if compare == Compare::Edges {
            let word = compare.word();
            return Err(Reader::refused(Compare::VARIABLE, word, SEALED_WHOLE));
        }
        if end == End::Saturation {
            return Err(Reader::refused(End::VARIABLE, "saturation", SEALED_FIVE));
        }
        if let Some(fills) = fills {
            return Err(Reader::refused(FILLS, &fills.word(), SEALED_FILLS));
        }
        if let Some(gets) = gets {
            return Err(Reader::refused(GETS, &gets.word(), SEALED_GETS));
        }
    }
    patched(&inputs.class, sets)?;
    let upward = |part| part == std::path::Component::ParentDir;
    if inputs.state.components().any(upward) {
        return Err(format!(
            "KESTRIKE_CELL_STATE: {}: the state directory is a path with no .. component",
            inputs.state.display()
        ));
    }
    let state = located(&inputs.state)
        .map_err(|error| Reader::misplaced(&inputs.state, Some(error.kind())))?;
    let given = [
        ("WC_MANIFEST", Some(&inputs.wc_manifest)),
        ("WORKLOAD", Some(&inputs.workload)),
        ("TOOLS", Some(&inputs.tools)),
        ("TOP", Some(&inputs.top)),
        ("TARGETS", inputs.targets.as_ref()),
        ("SHAPE", inputs.shape.as_ref()),
    ];
    for (name, path) in given {
        let Some(path) = path else { continue };
        let rule = match collides(&state, path) {
            Ok(false) => continue,
            Ok(true) => {
                "a path at or below no name this command keeps in the state directory".to_owned()
            }
            Err(error) => format!(
                "a path the check walks against the names this command keeps in the state directory: the walk gave {:?}",
                error.kind()
            ),
        };
        return Err(Reader::refused(name, &path.display().to_string(), &rule));
    }
    let limit_us = clock_us()
        .and_then(|first| first.checked_add(inputs.limit_s.checked_mul(1_000_000)?))
        .ok_or("the clock")?;
    let bytes =
        regular(&inputs.workload).map_err(|error| unread("WORKLOAD", &inputs.workload, &error))?;
    let named = |error: String| format!("KESTRIKE_CELL_WORKLOAD: {error}");
    let plain = binding::composed(var, &bytes).map_err(named)?;
    let text = plain.as_deref().map_or(&bytes[..], str::as_bytes);
    let workload = Workload::parse(text).map_err(named)?;
    let seeded = workload.seeds.contains(&inputs.seed);
    Reader::held(
        "SEED",
        inputs.seed,
        "one of the workload file's seeds",
        seeded,
    )?;
    let mut plan = workload.plan(&inputs.run, inputs.bytes, limit_us);
    plan.shape.cpus = Some(cpus);
    plan.full = plain.is_some();
    let volume = workload.volume_bytes();
    let rule = format!("the workload's volume size, {volume} bytes");
    Reader::held("BYTES", inputs.bytes, &rule, inputs.bytes == volume)?;
    // The storage of the product's owner takes the bytes that its run states.
    let budgeted = |record: Option<Record>, concurrency: u32| match budget {
        Some(bytes) => Some(Record::budgeted(record, concurrency, bytes)),
        None => record,
    };
    let mut owners = (0, 0);
    plan.shape.record = budgeted(None, plan.shape.concurrency);
    let stating = match budget {
        Some(_) => "KESTRIKE_CELL_ENGINE_BYTES, KESTRIKE_CELL_WORKLOAD",
        None => "KESTRIKE_CELL_WORKLOAD",
    };
    (plan.shape.prefix()).map_err(|error| format!("{stating}: {error}"))?;
    workload.held(&plan.shape)?;
    binding::head_form! {
        if arena == Arena::Cell {
            owners = super::counted::owner_planned(var, (&plan, inputs.bytes, &workload.kind))?;
        }
    }
    // A stated rate is judged here whether or not a shape record is named, under the reservation limits the
    // command's owner serves under: the plan's refusal of the rate, or of the table it derives, ends the run
    // ahead of the state directory.
    let limits = match arena {
        Arena::Cell => binding::bounded_limits(),
        #[cfg(test)]
        Arena::Stand => super::device::limits().map_err(|limits| limits.code)?,
    };
    let rated = granted(&workload.kind, inputs.volume_rates, limits)?;
    plan.shape.record = match arena {
        Arena::Cell => shaped(
            inputs.shape.as_deref(),
            &workload.kind,
            (clock, rated.as_ref()),
        )?,
        #[cfg(test)]
        Arena::Stand => inputs.shape.as_deref().map(recorded).transpose()?,
    };
    plan.shape.record = budgeted(plan.shape.record.take(), plan.shape.concurrency);
    journal_laid(journal, &mut plan, (&workload.kind, end))?;
    let planned = match (inputs.shape.as_deref(), arena) {
        (None, Arena::Cell) => (
            binding::gets(&workload.kind, rated.as_ref())?,
            binding::puts(&workload.kind, rated.as_ref())?,
        ),
        _ => (None, None),
    };
    apart(&mut plan, (gets, fills), &inputs.class, planned)?;
    fills_held(&plan)?;
    let packets = match bodies {
        arrival::Word::Fragments => arrival::packets(&plan.shape.classes, super::ops::RUN_BYTES),
        arrival::Word::Whole => None,
    };
    if let Some(packets) = packets {
        let record = plan.shape.record.take();
        plan.shape.record = Some(Record::lending(record, plan.shape.concurrency, packets));
    }
    let sized = plan.storing();
    super::shape::dry_checked(&sized, budget_of(&sized, &workload.kind), arena)?;
    let arrival = match arena {
        Arena::Cell => {
            let turn = binding::arrival_turn(&workload.kind);
            let checks = binding::body_checks(&workload.kind);
            arrival::asked(var, bodies, compare == Compare::Edges, (turn, checks))?
        }
        #[cfg(test)]
        Arena::Stand => None,
    };
    if arrival.is_some() && plan.shape.values().packets.is_none() {
        let (variable, word) = (arrival::Word::VARIABLE, bodies.word());
        return Err(Reader::refused(variable, word, arrival::HELD));
    }
    let tools = tools_of(&inputs)?;
    let targets = (inputs.targets.as_deref())
        .map(|targets| {
            let read = regular(targets).map_err(|error| unread("TARGETS", targets, &error))?;
            Pinned::of(&read).map_err(|error| {
                let kind = error.kind();
                let rule = format!(
                    "a file the check copies into a sealed memory file: the copy gave {kind:?}"
                );
                Reader::refused("TARGETS", &targets.display().to_string(), &rule)
            })
        })
        .transpose()?;
    // The judge is handed the sealed copy's path, so it reads the bytes this preflight read.
    let inputs = Inputs {
        targets: targets.as_ref().map(Pinned::path),
        composed: plan.full,
        ..inputs
    };
    let executable_sha256 =
        built().map_err(|error| format!("the test executable: {:?}", error.kind()))?;
    let read = inputs.shape.as_ref().and(plan.shape.record.as_ref());
    let shape = read.map(Record::json);
    let step = inputs.step.map(taken).transpose()?;
    let hugepages = hugepaged(
        inputs.hugepages,
        (arena.pools(&plan.shape), owners),
        free_pages,
    )?;
    Ok(Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        shape,
        compare,
        arrival,
        end,
        clock,
        journal,
        rated,
        cpus,
        step,
        hugepages,
        targets,
        bytes,
        limit_us,
    })
}

/// [`stepping`] validates that `go` reads from one pipe and `ready` writes to a different pipe.
pub(crate) struct StepEnds {
    go: PipeReader,
    ready: PipeWriter,
}

impl StepEnds {
    pub(crate) fn ends(self) -> (PipeReader, PipeWriter) {
        (self.go, self.ready)
    }
}

/// `stepping` requires open ends of distinct pipes: read-only `go` and write-only `ready`. It rejects `O_PATH` descriptors and preserves status flags. A call of `fstat` that returns 0 and wrote no record reads as no pipe end. On failure, it closes both descriptors.
pub(crate) fn stepping((go, ready): (OwnedFd, OwnedFd)) -> Result<StepEnds, String> {
    let piped = |fd: i32, mode: libc::c_int| {
        let mut found = std::mem::MaybeUninit::<libc::stat>::zeroed();
        // SAFETY: `found` is writable for one `stat` record.
        if unsafe { libc::fstat(fd, found.as_mut_ptr()) } != 0 {
            return None;
        }
        // SAFETY: all-zero bytes are a valid `stat` record, so the zeroed record is initialized whether or not the call wrote to it.
        let found = unsafe { found.assume_init() };
        // SAFETY: `F_GETFL` takes only the descriptor and command arguments.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        let end = found.st_mode & libc::S_IFMT == libc::S_IFIFO
            && flags >= 0
            && flags & (libc::O_ACCMODE | libc::O_PATH) == mode;
        end.then_some((found.st_dev, found.st_ino))
    };
    match (
        piped(go.as_raw_fd(), libc::O_RDONLY),
        piped(ready.as_raw_fd(), libc::O_WRONLY),
    ) {
        (Some(read), Some(written)) if read != written => Ok(StepEnds {
            go: PipeReader::from(go),
            ready: PipeWriter::from(ready),
        }),
        (Some(_), Some(_)) => {
            Err("KESTRIKE_CELL_STEP: go and ready are ends of one pipe".to_owned())
        }
        _ => Err(SIDE.to_owned()),
    }
}

const SIDE: &str = "KESTRIKE_CELL_STEP: a descriptor that is no open pipe end of its side";

/// `taken` uses close-on-exec duplicates for the [`Step`] and leaves `go` and `ready` open.
pub(crate) fn taken((go, ready): (i32, i32)) -> Result<Step, String> {
    let copied = |fd: i32| {
        // SAFETY: `F_DUPFD_CLOEXEC` takes only the descriptor, command and lowest-number arguments.
        let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
        // SAFETY: a result of 0 or above is a descriptor that the kernel opened for this call, and this value alone owns it.
        (copy >= 0).then(|| unsafe { OwnedFd::from_raw_fd(copy) })
    };
    let (Some(held_go), Some(held_ready)) = (copied(go), copied(ready)) else {
        return Err(SIDE.to_owned());
    };
    let ends = stepping((held_go, held_ready))?;
    Step::new(ends)
        .map_err(|error| format!("KESTRIKE_CELL_STEP: the gate's start: {:?}", error.kind()))
}

/// # Safety
///
/// `go` and `ready` are open descriptors, and the caller transfers sole ownership of both.
pub(crate) unsafe fn handed_closed((go, ready): (i32, i32)) {
    for fd in [go, ready] {
        // SAFETY: the caller transfers sole ownership of the open descriptor `fd`.
        drop(unsafe { OwnedFd::from_raw_fd(fd) });
    }
}

pub(crate) const FREE_PAGES: &str = "/sys/kernel/mm/hugepages/hugepages-2048kB/free_hugepages";
const NODE_PAGES: &str = "hugepages/hugepages-2048kB/free_hugepages";

fn free_pages(count: &Path) -> Option<u64> {
    free_pages_of(Path::new("/sys"), count)
}

/// `free_pages_of` reads `count` only through a sysfs descriptor on the same mount as `sys`.
pub(crate) fn free_pages_of(sys: &Path, count: &Path) -> Option<u64> {
    let sysfs = |file: &File| on(file, libc::SYSFS_MAGIC);
    let bytes = shown_where(sys, libc::SYSFS_MAGIC, count, ATTRIBUTE_BYTES, sysfs).ok()??;
    let count = String::from_utf8(bytes).ok()?;
    let count = count.trim();
    let canonical = count == "0" || !count.starts_with('0');
    let digits = !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit());
    (canonical && digits).then(|| count.parse().ok()).flatten()
}

/// All counts use 2 MiB pages. The rounded-up arena page count and `owners`, the pages of the owners' arenas, must together fit `share`. The arena's pages and `near`, those of the owners' on the same nodes, must fit the combined free count on the configured pool nodes. The host-wide free count must cover `share`. The returned `free` field reports the host-wide count. Arena bring-up binds the backing to the configured pool nodes and fails if any page lands on another node.
pub(crate) fn hugepaged(
    share: Option<u64>,
    (pools, (owners, near)): (
        Result<crate::storage::ValidatedBufferConfig, String>,
        (u64, u64),
    ),
    free: impl Fn(&Path) -> Option<u64>,
) -> Result<Option<serde_json::Value>, String> {
    let Some(share) = share else {
        return Ok(None);
    };
    let pools = pools.map_err(|why| format!("hugepages: {why}"))?;
    let arena = arena_pages(&pools);
    let (all, takes) = match owners {
        0 => (arena, "the arena takes"),
        owners => (
            arena.saturating_add(owners),
            "the command's arena and its owners' take",
        ),
    };
    if all > share {
        return Err(format!(
            "hugepages: {takes} {all} pages of 2 MiB, above the share of {share}"
        ));
    }
    let unread = "hugepages: the count of free pages of 2 MiB is unread";
    let free_host = free(Path::new(FREE_PAGES)).ok_or(unread)?;
    if free_host < share {
        return Err(format!(
            "hugepages: {free_host} free pages of 2 MiB, fewer than the share of {share}"
        ));
    }
    let (mut bound, mut named) = (0u64, Vec::new());
    for node in pools.nodes().nodes() {
        let count = format!("/sys/devices/system/node/node{node}/{NODE_PAGES}");
        let free = free(Path::new(&count)).ok_or_else(|| {
            format!("hugepages: the count of free pages of 2 MiB on node {node} is unread")
        })?;
        bound = bound.saturating_add(free);
        named.push(node.to_string());
    }
    let (all, take) = match near {
        0 => (arena, "the arena takes"),
        near => (
            arena.saturating_add(near),
            "the command's arena and its owner's take",
        ),
    };
    if bound < all {
        return Err(format!(
            "hugepages: {bound} free pages of 2 MiB on the arena's nodes ({}), fewer than the {all} {take}",
            named.join(",")
        ));
    }
    let figures = serde_json::json!({"share": share, "arena": arena, "free": free_host});
    Ok(Some(figures))
}

pub(crate) const PATTERN_BYTES: usize = 1 << 26;

pub(crate) const GENERATOR_RESERVE: Duration = Duration::from_secs(2);

/// `share_ppm` returns the floor of `compared_bytes * pattern_us * 1000000 / (PATTERN_BYTES * span_us)`. It returns `None` when `span_us` is 0 or the quotient exceeds `u64::MAX`.
pub(crate) fn share_ppm(compared_bytes: u64, pattern_us: u64, span_us: u64) -> Option<u64> {
    let wide = |value: u64| u128::from(value);
    let cost = wide(compared_bytes) * wide(pattern_us);
    let whole = wide(PATTERN_BYTES as u64) * wide(span_us);
    let share = cost.checked_div(whole)? * 1_000_000 + (cost % whole) * 1_000_000 / whole;
    u64::try_from(share).ok()
}

pub(crate) fn generator(
    samples: &Samples,
    buffer_bytes: u32,
    seed: u64,
    clock: Clock<'_>,
) -> serde_json::Value {
    generated(samples, buffer_bytes, seed, clock, Pattern::matches)
}

pub(crate) fn generator_timed(samples: &Samples) -> serde_json::Value {
    let null = serde_json::Value::Null;
    let Some(saturation) = samples.spanned("saturation") else {
        return null;
    };
    let span_us = saturation.end_us.saturating_sub(saturation.begin_us);
    let hit_bytes = saturation.hit_bytes;
    let (Some(compared_bytes), Some(compare_ns)) =
        (saturation.compared_bytes, samples.compare_ns())
    else {
        return null;
    };
    if span_us == 0 || hit_bytes == u64::MAX {
        return null;
    }
    let wide = |value: u64| u128::from(value);
    let pattern_ns = match compared_bytes {
        0 => 0,
        bytes => (wide(compare_ns) * wide(PATTERN_BYTES as u64)).div_ceil(wide(bytes)),
    };
    let Ok(pattern_us) = u64::try_from(pattern_ns.div_ceil(1_000).max(1)) else {
        return null;
    };
    match share_ppm(compared_bytes, pattern_us, span_us) {
        Some(share_ppm) => serde_json::json!({
            "pattern_bytes": PATTERN_BYTES,
            "pattern_us": pattern_us,
            "hit_bytes": hit_bytes,
            "compared_bytes": compared_bytes,
            "span_us": span_us,
            "share_ppm": share_ppm,
        }),
        None => null,
    }
}

pub(crate) fn generated(
    samples: &Samples,
    buffer_bytes: u32,
    seed: u64,
    (clock, limit_us): Clock<'_>,
    mut matches: impl FnMut(&mut Pattern, &[u8]) -> bool,
) -> serde_json::Value {
    let null = serde_json::Value::Null;
    let Some(saturation) = samples.spanned("saturation") else {
        return null;
    };
    let span_us = saturation.end_us.saturating_sub(saturation.begin_us);
    let hit_bytes = saturation.hit_bytes;
    let Some(compared_bytes) = saturation.compared_bytes else {
        return null;
    };
    if span_us == 0 || hit_bytes == u64::MAX {
        return null;
    }
    if until(clock(), limit_us) < GENERATOR_RESERVE {
        return null;
    }
    let piece = usize::try_from(buffer_bytes).unwrap_or(usize::MAX).max(1);
    let Some(bytes) = super::ops::try_content(seed, 0, 1, PATTERN_BYTES) else {
        return null;
    };
    let mut pattern = std::hint::black_box(Pattern::new(seed, 0, 1));
    let Some(first) = clock().filter(|&at| at < limit_us) else {
        return null;
    };
    let mut matched = true;
    for piece in bytes.chunks(piece) {
        matched &= matches(&mut pattern, piece);
    }
    let last = clock().filter(|&at| at < limit_us);
    let (Some(last), true) = (last, std::hint::black_box(matched)) else {
        return null;
    };
    let Some(pattern_us) = last.checked_sub(first).filter(|&elapsed| elapsed > 0) else {
        return null;
    };
    match share_ppm(compared_bytes, pattern_us, span_us) {
        Some(share_ppm) => serde_json::json!({
            "pattern_bytes": PATTERN_BYTES,
            "pattern_us": pattern_us,
            "hit_bytes": hit_bytes,
            "compared_bytes": compared_bytes,
            "span_us": span_us,
            "share_ppm": share_ppm,
        }),
        None => null,
    }
}

pub(crate) const SEALED_WHOLE: &str = "whole beside the classes candidate, baseline and noise, whose runs give a sealed row its values, and a sealed row is read under the whole compare";

pub(crate) const SEALED_FIVE: &str = "unset beside the classes candidate, baseline and noise, whose runs give a sealed row its values, and a sealed row is read from a run of five phases";

pub(crate) const FILLS: &str = "FILLS_IN_FLIGHT";

pub(crate) const GETS: &str = "GETS_IN_FLIGHT";

pub(crate) const FILLS_RULE: &str = "the word plan, or a whole number of digits alone, 1 to 1024";

pub(crate) const SEALED_GETS: &str = "unset beside the classes candidate, baseline and noise, whose runs give a sealed row its values, and a sealed row is read from requests under the workload's one count, rates.concurrency";

pub(crate) const PLANNED: &str = "a count beside a shape record or a workload of a kind the product selects no shape for: the word plan reads the host's plan for the workload's kind";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Count(u32),
    Plan,
}

impl Asked {
    pub(crate) fn word(self) -> String {
        match self {
            Self::Count(count) => count.to_string(),
            Self::Plan => "plan".to_owned(),
        }
    }

    pub(crate) fn count(self, name: &str, planned: Option<u32>) -> Result<u32, String> {
        match self {
            Self::Count(count) => Ok(count),
            Self::Plan => planned
                .filter(|&count| count > 0)
                .ok_or_else(|| Reader::refused(name, "plan", PLANNED)),
        }
    }
}

pub(crate) const SEALED_FILLS: &str = "unset beside the classes candidate, baseline and noise, whose runs give a sealed row its values, and a sealed row is read from fills at the workload's rates.concurrency";

pub(crate) const FILLS_SHAPED: &str =
    "a count beside a shape record or a workload of a kind the product selects a shape for";

pub(crate) fn paced(record: Record, kind: &str, clock: Provider) -> Record {
    match clock {
        Provider::Segment => record.shared(binding::share(kind)),
        Provider::Scripted => record,
    }
}

pub(crate) fn fills_of(
    word: Option<u32>,
    class: &str,
    slots: u32,
    puts: Option<u32>,
) -> Result<Option<u32>, String> {
    match (word, puts) {
        (Some(fills), Some(puts)) if fills > puts => {
            let rule = format!(
                "a count at or below the {puts} PUTs that the host's plan admits for the workload's kind"
            );
            Err(Reader::refused(FILLS, &fills.to_string(), &rule))
        }
        (Some(fills), _) => Ok(Some(fills)),
        (None, Some(puts)) if class == "characterization" && (1..slots).contains(&puts) => {
            Ok(Some(puts))
        }
        (None, _) => Ok(None),
    }
}

pub(crate) fn fills_named(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<Option<Asked>, String> {
    asked(var, FILLS)
}

pub(crate) fn gets_named(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<Option<Asked>, String> {
    asked(var, GETS)
}

fn asked(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    name: &str,
) -> Result<Option<Asked>, String> {
    let Some(word) = Reader(var).set(name)? else {
        return Ok(None);
    };
    if word == "plan" {
        return Ok(Some(Asked::Plan));
    }
    let plain = !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    let count = plain.then(|| word.parse::<u32>().ok()).flatten();
    let count = count.filter(|count| (1..=super::inputs::CONCURRENCY_MAX).contains(count));
    count
        .map(|count| Some(Asked::Count(count)))
        .ok_or_else(|| Reader::refused(name, &word, FILLS_RULE))
}

pub(crate) fn apart(
    plan: &mut Plan,
    (gets, fills): (Option<Asked>, Option<Asked>),
    class: &str,
    (planned_gets, puts): (Option<u32>, Option<u32>),
) -> Result<(), String> {
    let slots = plan.shape.concurrency;
    let stated = fills.map(|fills| fills.count(FILLS, puts)).transpose()?;
    plan.fills = fills_of(stated, class, slots, puts)?;
    let asked = gets
        .map(|gets| gets.count(GETS, planned_gets))
        .transpose()?;
    let (name, word) = match (gets, fills) {
        (None, None) => return Ok(()),
        (Some(gets), _) => (GETS, gets.word()),
        (None, Some(fills)) => (FILLS, fills.word()),
    };
    let Some(record) = plan.shape.record.as_ref() else {
        return match gets {
            Some(gets) => Err(Reader::refused(GETS, &gets.word(), FILLS_SHAPED)),
            None => Ok(()),
        };
    };
    let (hits, filling) = (asked.unwrap_or(slots), plan.fills.unwrap_or(slots));
    let read_ops = record.values().read_ops;
    if asked.is_some() && hits > read_ops {
        let rule = format!("a count at or below the {read_ops} read operations of the run's shape");
        return Err(Reader::refused(GETS, &hits.to_string(), &rule));
    }
    let limit = super::owner::lease_limit(hits.max(filling) as usize);
    let held = (hits as usize).saturating_add((filling as usize).saturating_mul(2));
    if held > limit {
        let rule = format!(
            "counts whose requests in flight hold at most the {limit} lease credits of the tenure's storage, twice the larger count and 16: {hits} gets hold one each and {filling} fills two each, {held} together"
        );
        return Err(Reader::refused(name, &word, &rule));
    }
    plan.shape.record = Some(record.hitting(hits));
    Ok(())
}

/// `fills_held` admits a plan whose `fills` is `None`. For `Some(count)` it requires a shape record on the plan, `count` fills of the largest class within `STAGED_LIMIT` bytes, and `Shape::admitted` to pass on the shape [`Plan::storing`] returns.
///
/// # Errors
///
/// Each refusal identifies the `FILLS` setting, the requested count, and the failed rule.
pub(crate) fn fills_held(plan: &Plan) -> Result<(), String> {
    let Some(fills) = plan.fills else {
        return Ok(());
    };
    let refused = |rule: &str| Reader::refused(FILLS, &fills.to_string(), rule);
    if plan.shape.record.is_none() {
        return Err(refused(FILLS_SHAPED));
    }
    let sizes = plan.shape.classes.iter().map(Class::staged);
    if let Some(largest) = super::ops::overstaged(fills as usize, sizes) {
        let bound = super::ops::STAGED_LIMIT;
        return Err(refused(&format!(
            "a count whose fills of {largest} bytes stage at most the owner's bound of {bound} bytes together"
        )));
    }
    let sized = plan.storing().admitted();
    sized.map(drop).map_err(|why| {
        refused(&format!(
            "a count whose fills the tenure's storage holds: {why}"
        ))
    })
}

pub(crate) const POOL_REFUSED: &str = "pool: no memory for the bodies of the edges compare";

pub(crate) const POOL_UNREAD: &str = "pool: no reading of MemAvailable in /proc/meminfo ahead of the draw of the bodies of the edges compare";

pub(crate) const POOL_SHORT: &str = "pool: the edges compare takes records of 128 bytes or more, a block of the pool and 64 bytes of its run";

/// Runs that supply sealed-row values require a trusted reading from the shipped clock provider before the first device command.
///
/// # Errors
///
/// If `class` differs from `characterization` and `clocks.ahead()` fails, `clock_ahead` returns a `KESTRIKE_CELL_CLOCK` error with the cause.
pub(crate) fn clock_ahead(class: &str, clocks: &Clocks) -> Result<(), String> {
    if class == "characterization" {
        return Ok(());
    }
    clocks.ahead().map_err(|cause| {
        let rule = format!(
            "a provider whose reading ahead of the load is trusted, since a run of the class {class} gives a sealed row its values: the reader gave {cause}"
        );
        Reader::refused(super::clocked::VARIABLE, "segment", &rule)
    })
}

pub(crate) fn clock_held(class: &str, clock: &str, cause: Option<&str>) -> Result<(), String> {
    if class == "characterization" || clock != "segment-untrusted" {
        return Ok(());
    }
    let cause = cause.unwrap_or("unread");
    Err(format!(
        "clock segment-untrusted ({cause}): a run of the class {class} gives a sealed row its values, and a MEASURE line states no clock"
    ))
}

pub(crate) fn short_held(mismatched: u64) -> Result<Vec<String>, String> {
    match mismatched {
        0 => Ok(Vec::new()),
        gets => Err(format!("{gets} gets ended mismatched")),
    }
}

pub(crate) fn pooled(
    compare: Compare,
    seed: u64,
    plan: &Plan,
    run: usize,
) -> Result<Option<Pool>, String> {
    pooled_within(compare, seed, plan, run, &mem_available)
}

pub(crate) fn mem_available() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    available_in(&text)
}

pub(crate) fn available_in(meminfo: &str) -> Option<u64> {
    let mut lines = meminfo
        .lines()
        .filter_map(|line| line.strip_prefix("MemAvailable:"));
    let (line, None) = (lines.next()?, lines.next()) else {
        return None;
    };
    let digits = line.trim_start().strip_suffix(" kB")?;
    let plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    let kilobytes = plain.then(|| digits.parse::<u64>().ok()).flatten()?;
    kilobytes.checked_mul(1024)
}

pub(crate) fn pooled_within(
    compare: Compare,
    seed: u64,
    plan: &Plan,
    run: usize,
    available: &dyn Fn() -> Option<u64>,
) -> Result<Option<Pool>, String> {
    match compare {
        Compare::Whole => Ok(None),
        Compare::Edges => {
            let longest = plan.shape.largest()?;
            let shortest = plan.shape.classes.iter().map(Class::staged).min();
            if shortest.is_some_and(|shortest| shortest < 2 * super::ops::BLOCK) {
                return Err(POOL_SHORT.to_owned());
            }
            let bytes = Pool::bytes(longest, run).ok_or(POOL_REFUSED)?;
            match available() {
                Some(free) if free >= bytes as u64 => {}
                Some(free) => {
                    return Err(format!(
                        "pool: the bodies of the edges compare take {bytes} bytes of memory and MemAvailable reads {free}"
                    ));
                }
                None => return Err(POOL_UNREAD.to_owned()),
            }
            let pool = Pool::drawn(seed, longest, run).ok_or(POOL_REFUSED)?;
            Ok(Some(pool))
        }
    }
}

pub(crate) fn parted(sealing: Option<OwnerLock>, unstopped: bool) {
    match unstopped {
        true => std::mem::forget(sealing),
        false => drop(sealing),
    }
}

pub(crate) fn kind_gate(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    host: Host,
    state: &Path,
    word: &str,
    kind: Kind<'_>,
) -> Result<Box<dyn Steps>, i32> {
    binding::without_eni(var)
        .and_then(|()| kind(Binder::new(host, state.to_owned())))
        .and_then(|binder| binder.attached(word).map(|()| binder))
        .map_err(|reason| usage(&reason))
}

/// `queued` runs `run` under one `Deferred` scope: each line that `run` sends through `said` waits in the queue, and the scope's drop writes the lines in order at the return.
pub(crate) fn queued<T>(run: impl FnOnce() -> T) -> T {
    let _said = super::said::Deferred::begin();
    run()
}

/// # Safety
///
/// If `var("KESTRIKE_CELL_STEP")` returns a value, the caller transfers sole ownership of both descriptors named by that value.
pub(crate) unsafe fn command(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    kind: Kind<'_>,
) -> i32 {
    // SAFETY: The installing thread has exclusive access to SPDK's log callback and DPDK's log stream during callback installation.
    let held = unsafe { binding::HeldLog::begin() };
    // SAFETY: the caller of `command` transfers the ownership that `measured` requires.
    let exit = queued(|| unsafe { measured(var, kind) });
    drop(held);
    exit
}

/// # Safety
///
/// If `var("KESTRIKE_CELL_STEP")` returns a value, the caller transfers sole ownership of both descriptors named by that value.
unsafe fn measured(var: &dyn Fn(&str) -> Option<std::ffi::OsString>, kind: Kind<'_>) -> i32 {
    if let Err(reason) = limits_as_errors().and_then(|()| children_awaited()) {
        return usage(&reason);
    }
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        shape,
        compare,
        arrival,
        end,
        clock,
        journal,
        rated,
        cpus,
        mut step,
        hugepages,
        targets,
        bytes,
        limit_us,
    } = match cell_checked(var) {
        Ok(checked) => checked,
        Err(reason) => return usage(&reason),
    };
    let late = Box::new(move || !inside(clock_us(), limit_us));
    let clocks = Clocks::under(clock, late).rated(rated);
    let host = Host::system();
    if let Some(handed) = inputs.step {
        // SAFETY: the caller transfers sole ownership of both descriptors, and `cell_checked` duplicated each while it was open.
        unsafe { handed_closed(handed) };
    }
    // SAFETY: The `geteuid` contract permits an unconditional call.
    if unsafe { libc::geteuid() } != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return usage("measure runs as root in the host's PID namespace");
    }
    let binder = match kind_gate(var, host, &inputs.state, &workload.kind, kind) {
        Ok(binder) => binder,
        Err(status) => return status,
    };
    let manifest = Manifest::read(&inputs.wc_manifest, 0);
    if let Err(reason) = clock_ahead(&inputs.class, &clocks) {
        return usage(&reason);
    }
    if let Err(reason) = settled(&inputs.state, 0) {
        return usage(&reason);
    }
    let (cycle, Admitted { device, lock, left }) = match admitted_alone(&inputs.base(), 0, |lock| {
        device_of(
            &inputs.base(),
            inputs.admitted_serial.as_deref(),
            &*binder,
            lock,
        )
    }) {
        Ok(admitted) => admitted,
        Err(reason) => return usage(&reason),
    };
    let began = begun(&binding::held_state(&lock), &device, left);
    let claim = match Claim::of(&lock) {
        Ok(claim) => claim,
        Err(error) => {
            let unread = format!("its directory is unread: {:?}", error.kind());
            return usage(&format!("KESTRIKE_CELL_STATE: the owner lock: {unread}"));
        }
    };
    let mut cycle = Some(cycle);
    let (mut pool_bytes, mut arrived) = (None, None);
    // Subsequent state-directory operations use the directory held by the admission lock.
    let inputs = Inputs {
        state: lock.0.state_dir().to_owned(),
        ..inputs
    };
    let workload_sha256 = sha256_of(&bytes);
    let mut provenance = Provenance {
        executable_sha256: Some(executable_sha256),
        tools_sha256: (tools.as_ref().ok()).map(|tools| tools.sha256().to_owned()),
        workload_sha256: workload_sha256.clone(),
        wc_manifest_sha256: (manifest.as_ref().ok()).map(|manifest| manifest.sha256().to_owned()),
        samples_sha256: None,
        targets_sha256: targets.as_ref().map(|targets| targets.sha256().to_owned()),
        load_start: load(),
        load_end: None,
        limit_reached: false,
        teardown: None,
        unstopped: false,
        install_run: warm_cycle::install_run(),
        io: None,
        shape,
        cpus,
        generator: serde_json::Value::Null,
        hugepages,
    };
    let mut now = clock_us;
    let mut custody: Option<OwnerLock> = None;
    let unbound = |why: String, standing: Standing| Concluded {
        ran: Err(why),
        released: unwound(&device, standing, &*binder, limit_us),
        teardown: None,
        unstopped: false,
        unproven: false,
    };
    let Concluded {
        ran,
        released,
        teardown,
        unstopped,
        unproven,
    } = match began
        .and_then(|()| timely(&mut now, limit_us, &device, lock))
        .and_then(|lock| {
            let tools = runnable(&tools, device.step)?;
            let manifest = approved(&manifest, device.step)?;
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            let binding = bind(&device, manifest, &*binder, lock, clock, &inputs.base())?;
            Ok((binding, tools))
        }) {
        Ok((binding, tools)) => {
            let tape = taped(
                (&inputs, tools),
                (&workload.kind, &workload_sha256),
                (workload.tape_rows(), workload.tape_bytes()),
                (&mut now, limit_us),
            );
            let tape = tape.and_then(|tape| tools.unchanged((&mut now, limit_us)).map(|()| tape));
            let ran = staged(tape, &mut now, limit_us, |tape| {
                let plan = workload.sized(&plan, tape).map_err(Untenured::refused)?;
                let budget = budget_of(&plan.shape, &workload.kind);
                super::shape::dry_checked(&plan.storing(), budget, Arena::Cell)
                    .map_err(Untenured::refused)?;
                fills_held(&plan).map_err(Untenured::refused)?;
                let pool = pooled(compare, tape.header().seed, &plan, super::ops::RUN_BYTES)
                    .map_err(Untenured::refused)?;
                pool_bytes = pool.as_ref().map(Pool::run_bytes);
                let stride = super::owner::BUFFER_BYTES as usize;
                let pool = arrival::over(pool, &plan.shape.classes, stride, arrival)
                    .map_err(Untenured::refused)?;
                let of = Tenures {
                    state: &inputs.state,
                    admitted: claim.dir(),
                    binding: &binding,
                    shape: &plan.shape,
                    scope: (&inputs.run, inputs.cycle),
                    limit_us: plan.limit_us,
                    boot: &device.boot,
                    binder: &*binder,
                };
                let generated = &mut provenance.generator;
                let run = |bench: &mut Bound<'_, '_>| {
                    drop(cycle.take());
                    let ran = gated_pooled(
                        bench.under(budget).bounded(),
                        &inputs.state,
                        &plan,
                        tape,
                        clock_us,
                        step.as_mut(),
                        (pool.as_ref(), end, Some(&clocks)),
                    );
                    let (buffer, seed) = (plan.shape.values().buffer_bytes, tape.header().seed);
                    let clock: Clock<'_> = (&mut clock_us, plan.limit_us);
                    *generated = match pool.as_ref() {
                        None => generator(&ran.samples, buffer, seed, clock),
                        Some(_) => generator_timed(&ran.samples),
                    };
                    ran
                };
                let last = |ran: &Ran| ran.opens.iter().filter_map(|open| open.session).max();
                let ran = tenures(&of, &mut provenance.io, &mut custody, run, last);
                let arrival = pool.as_ref().and_then(|pool| pool.arrival.as_ref());
                arrived = arrival.map(Arrival::record);
                ran
            });
            concluded(ran, || {
                release(&device.serial, Some(&binding), &*binder, || limit_us)
            })
        }
        Err((why, standing)) => unbound(why, standing),
    };
    drop(cycle);
    let mut ran = ran.map_err(|why| ended_behind(why, step.as_mut()));
    (provenance.teardown, provenance.unstopped) = (teardown, unstopped);
    let text = ran.as_mut().ok().map(|ran| ran.samples.taken_text());
    let (sealing, copy) = published_pinned(&inputs.state, &claim, &mut custody, text);
    let digest = copy.as_ref().ok().map(|copy| copy.sha256().to_owned());
    provenance.samples_sha256 = digest;
    let mismatched = ran.as_ref().map_or(0, |ran| ran.samples.mismatched());
    let ran = ran.map(shed);
    provenance.load_end = load();
    provenance.limit_reached = !inside(clock_us(), limit_us);
    let kept = copy.as_ref().map(drop).map_err(Clone::clone);
    let mut after = clock_us;
    let judge = || {
        let judge = || {
            clock_held(&inputs.class, clocks.word(), clocks.cause().as_deref())?;
            if end == End::Saturation {
                binding::state_held(sealing.as_ref(), &inputs.state)?;
                return short_held(mismatched);
            }
            let tools = tools.as_ref().map_err(Clone::clone)?;
            let judging = (&inputs, tools);
            let samples = copy.as_ref().map_err(Clone::clone)?.path();
            binding::state_held(sealing.as_ref(), &inputs.state)?;
            let lines = judged(judging, &workload.kind, &samples, (&mut now, limit_us))?;
            binding::state_held(sealing.as_ref(), &inputs.state)?;
            tools.unchanged((&mut now, limit_us)).map(|()| lines)
        };
        guarded(kept, judge, &mut after, limit_us)
    };
    let ended = cell_ended(
        (&inputs, &workload.kind),
        ran.as_ref().map_err(Clone::clone),
        released,
        judge,
        provenance,
        Attached {
            compare: compare.word(),
            end,
            clock: clocks.word(),
            clock_cause: clocks.cause(),
            shape_selected: clocks.selected(),
            compared: clocks.compared(),
            notes: clocks.notes(),
            serving: binding::serving_member(),
            pool_bytes,
            concurrency: Some(plan.shape.concurrency),
            fills_in_flight: Some(plan.fills.unwrap_or(plan.shape.concurrency)),
            gets_in_flight: plan.shape.values().gets,
            journal,
            bodies: (
                arrival.map_or(arrival::Word::Whole, |_| arrival::Word::Fragments),
                arrived,
            ),
            recovery_share: plan.shape.recovery_share().ok(),
        },
    );
    let locked = sealing.is_some();
    drop(copy);
    let ended = busy_relayed(ended, ran.as_ref().ok());
    let sealed_in = sealing_inputs(&inputs, sealing.as_ref());
    // When custody remains, the stop mark belongs in the directory where the driver ran under that lock.
    let stopped_in = stopped_in(custody.as_ref(), &sealed_in.state);
    let hold = || {
        if unproven {
            let boot = || Some(device.boot.clone());
            mark_written(&stopped_in, boot, || std::thread::sleep(MARK_PAUSE));
        }
    };
    let exit = finished_held(&sealed_in, ended, locked, &mut Printed, hold);
    parted(sealing.or(custody), unstopped);
    drop(tools);
    drop(targets);
    exit
}

/// The measured run on a bound EBS volume; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that is bound or bindable, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn measure() {
    run();
}

pub(crate) fn run() -> ! {
    super::said::entered();
    super::binding::head_form! {
        if let Err(why) = super::counted::ahead(&|name| std::env::var_os(name)) {
            std::process::exit(usage(&why));
        }
    }
    // SAFETY: If `KESTRIKE_CELL_STEP` is set, the starter transfers sole ownership of the two descriptors it names to this process. `run` calls `command` once and exits.
    let exit = unsafe { command(&|name| std::env::var_os(name), &ebs) };
    std::process::exit(exit);
}

#[test]
#[ignore = "started by the cell's recipe by exact name: passes only when built with KESTRIKE_MEASURE_INSTALL_RUN=shipped"]
pub(crate) fn built_at_the_shipped_tick() {
    let found = warm_cycle::install_run();
    assert!(found == SHIPPED_INSTALL_RUN, "install_run found {found}");
    let (lane, installed, pending, publishing) = warm_cycle::install_tick();
    let whole = lane > 16 && installed == lane && pending == 0 && publishing;
    assert!(
        whole,
        "one install tick of a lane of {lane} entries: {installed} installed and {pending} pending"
    );
}
