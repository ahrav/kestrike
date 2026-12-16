//! Failure intake of a fuzz root: each distinct failure becomes one
//! directory and one line, and a repeat raises its key's count.
//!
//! A base is the directory intake files under: the fuzz root, or its
//! `control/` for the planted control. `failures/ID/` holds the first
//! failure of the key whose SHA-256 is `ID`, `findings.jsonl` one line
//! per key, and the root's `fuzz.json` each key's count.
//!
//! A key is known when its directory exists. A new key is written in the
//! order directory, line, count, and only then are the failing input's
//! corpus copies and the worker's files removed. A process kill at any
//! point therefore leaves a failure that kept a claim, an input or a file
//! libFuzzer wrote for it in the worker's files or in a complete directory, from
//! which [`repaired`] derives a missing line and count. A kill after a
//! new key's directory exists or a repeat's count is stored, and before
//! the removal ends, leaves the worker's files, which the next start
//! files as a repeat: each such kill raises the key's count one past its
//! failures, and the directory and the line stay exact.
//!
//! A corpus file of the failing input's length moves into a directory
//! of its own under `corpus.intake/` of the base, under the name it has
//! in its corpus, for comparison with the failing input's bytes. If the
//! bytes match, the corpus file stays there. [`Session::watched`] calls
//! [`Session::settled`] once its threads have joined: `settled` removes
//! a copy whose contents still have the input's length and digest, and
//! returns a copy with other contents to its corpus. An entry a killed
//! discard left there returns to its name in `corpus/` at the next
//! discard, and holds that discard where the name is taken.
//!
//! A filing removes the files of its own input and leaves the file
//! libFuzzer wrote for another, which a merge's processes can leave in
//! their shared directory. [`Session::drained`] files such a directory
//! once per failing input; the worker keeps a claim for the first alone,
//! so a later input's key is its libFuzzer file's.
//!
//! Intake reaches each entry by one name in a directory it holds open. A
//! base is the directory the run's claim holds, or the `control/` the
//! run makes in it, and `failures/`, `corpus/`, `corpus.new/`,
//! `corpus.intake/`, a run's directory and a worker's directory are each
//! opened once by name in the directory that holds them. Such an open
//! refuses a symlink at its name, so a link at one of those names holds
//! the intake that opens it, and each read, listing, rename and removal
//! behind the open acts on an entry of the opened directory, whatever
//! entry takes the directory's name later. A rerun's process takes
//! paths: its arguments, its working directory and its output file.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::super::pen::Pen;
use super::super::{Error, KEYS, OTHER, held, key};
use super::{Ended, Filing, Job, Session, Slot, entry, form, store, tail_of};
use crate::record::{Digest, Provenance, Text};
use crate::sim::input::{RECORD, Tag};
use crate::store::{HeldDir, Identity, Name, Opened, Unreadable};

/// How long a rerun, and the control worker, may run.
pub(super) const RERUN: Duration = Duration::from_secs(600);

/// The bytes of `findings.jsonl` and of one `record.json` a start reads.
const LIST_BOUND: u64 = 16 << 20;

/// The most bytes one worker file may hold for intake to read it.
const ARTIFACT_BOUND: u64 = 64 << 20;

/// The worker's files for a failing input, its bundle and its claim.
const KEPT: [&str; 3] = [
    "first-failure.input",
    "first-failure.bundle",
    "first-failure.claim",
];

/// A directory intake files under. `path` names it in a rerun's arguments
/// and in [`super::Filing::storing`]; every read and write goes through
/// `dir`.
pub(super) struct Base<'a> {
    pub dir: &'a HeldDir,
    pub path: &'a Path,
}

/// One ended process whose failure intake files.
pub(super) struct Failure<'a> {
    /// The fuzz target it ran and its arguments, which are empty for a
    /// killed run's process.
    pub target: &'a str,
    pub arguments: &'a [OsString],
    /// The directory that holds its artifact directory under `name` and
    /// its output file under `name.stderr`.
    pub beside: &'a HeldDir,
    pub name: &'a OsStr,
    /// The artifact directory as [`Failure::new`] opened it. Intake reads
    /// and removes its files through this handle.
    pub artifacts: HeldDir,
    /// The run killed its pen at a bound; the kernel killed it for memory.
    pub killed: bool,
    pub memory: bool,
}

/// The hold for a directory `name` whose open failed with `error`.
fn unopened(name: &OsStr, error: io::Error) -> Error {
    let name = name.to_string_lossy();
    Error::Held(format!("the directory {name}: {error}"))
}

/// The directory at the entry `name` of `dir`; `None` when `dir` has no
/// such entry.
///
/// # Errors
///
/// [`Error::Held`] naming `name` for a symlink or another entry that is
/// no directory, and for any other failed open.
fn directory(dir: &HeldDir, name: &OsStr) -> Result<Option<HeldDir>, Error> {
    dir.subdirectory(name)
        .map_err(|error| unopened(name, error))
}

/// As [`directory`], with a vacant `name` held as well.
fn entered(dir: &HeldDir, name: &OsStr) -> Result<HeldDir, Error> {
    directory(dir, name)?.ok_or_else(|| unopened(name, io::ErrorKind::NotFound.into()))
}

/// The directory `name` of `dir`, made when `dir` has none. Two callers
/// that make it at once both reach the one directory.
fn ensured(dir: &HeldDir, name: &str) -> Result<HeldDir, Error> {
    if let Some(found) = directory(dir, OsStr::new(name))? {
        return Ok(found);
    }
    match dir.create_dir(&entry(name)) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(held(error)),
        _ => entered(dir, OsStr::new(name)),
    }
}

impl<'a> Failure<'a> {
    /// The failure of a process that ran `target` with `arguments` and
    /// kept its files in the directory `name` of `beside`, with neither
    /// kill set.
    ///
    /// # Errors
    ///
    /// As [`entered`] for `name`: a link that took the directory's name
    /// holds the failure before any file is read.
    pub(super) fn new(
        target: &'a str,
        arguments: &'a [OsString],
        beside: &'a HeldDir,
        name: &'a OsStr,
    ) -> Result<Self, Error> {
        Ok(Self {
            target,
            arguments,
            beside,
            name,
            artifacts: entered(beside, name)?,
            killed: false,
            memory: false,
        })
    }

    /// The failure of `ended`, which ran `job` for `target`.
    ///
    /// # Errors
    ///
    /// As [`Failure::new`].
    pub(super) fn of(
        target: &'a str,
        beside: &'a HeldDir,
        name: &'a OsStr,
        job: &'a Job,
        ended: &Ended,
    ) -> Result<Self, Error> {
        Ok(Self {
            killed: ended.killed.is_some(),
            memory: ended.out_of_memory,
            ..Self::new(target, &job.arguments, beside, name)?
        })
    }

    /// The end of the process's output file, read by its name in
    /// `beside`; empty for a file that cannot be read.
    fn tail(&self) -> Vec<u8> {
        let mut log = self.name.to_owned();
        log.push(".stderr");
        let opened = self.beside.opened(&log).ok().flatten();
        let tail = opened.and_then(|opened| tail_of(&opened));
        tail.unwrap_or_default()
    }

    /// Holds the intake when the name in `beside` gives another entry
    /// than the directory intake opened, as a directory moved aside for a
    /// link does.
    fn standing(&self) -> Result<(), Error> {
        if self
            .beside
            .holds(self.name, &self.artifacts)
            .map_err(held)?
        {
            return Ok(());
        }
        let name = self.name.to_string_lossy();
        Err(Error::Held(format!(
            "the artifact directory {name} left its name during its intake"
        )))
    }
}

/// The run a failure came from and its archive's build. `provenance` is
/// that build's record, present when the current archive is that build.
pub(super) struct Origin<'a> {
    pub run: u64,
    pub build: &'a Text,
    pub provenance: Option<&'a Provenance>,
}

/// The key intake counted a failure under and, for the first failure of
/// a key, its rerun's result.
#[derive(Debug)]
pub(super) struct Filed {
    pub key: String,
    pub rerun: Option<&'static str>,
    /// A stop kept the rerun of a kept input from running to its end.
    /// Its stored result is `not run`, as for a failure with no input.
    pub cut: bool,
}

/// The directory name of `key`: its SHA-256.
pub(super) fn id(key: &str) -> String {
    Digest::of(key.as_bytes()).to_string()
}

struct Bytes(Vec<u8>);

impl Bytes {
    fn new(bytes: Vec<u8>) -> Self {
        #[cfg(test)]
        HELD.with(|held| held.set(held.get() + 1));
        Self(bytes)
    }
}

impl std::ops::Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

#[cfg(test)]
impl Drop for Bytes {
    fn drop(&mut self) {
        HELD.with(|held| held.set(held.get().saturating_sub(1)));
    }
}

#[cfg(test)]
thread_local! {
    static HELD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct Evidence {
    key: String,
    /// The worker's kept input, else, without a claim, the file
    /// libFuzzer wrote: a claim's input is the kept one alone, so a claim
    /// a cut removal left never takes another input's file.
    input: Option<OsString>,
    claim: Option<Bytes>,
    bytes: Option<Bytes>,
    /// The directory's files in the order intake removes those of the
    /// filed input: the file the key rests on last, so a removal a kill
    /// cut leaves the same key.
    files: Vec<OsString>,
    /// Each file intake read, by its name in the artifact directory,
    /// with the identity of the descriptor it was read from.
    read: Vec<(OsString, Identity)>,
}

/// The bytes of the worker file `name` of `dir` and the identity of the
/// descriptor they were read from; `None` when `dir` has no such entry.
/// The entry's own type is checked before a nonblocking open, so a FIFO
/// or a symlink a worker left ends the read at once.
///
/// # Errors
///
/// [`Error::Held`] for a symlink, a FIFO, a directory or a device, for a
/// failed read, and for a file whose length or modification time changed
/// during its read; [`Error::Unreadable`] for a file past
/// [`ARTIFACT_BOUND`] and for a failed open.
fn artifact(dir: &HeldDir, name: &OsStr) -> Result<Option<(Bytes, Identity)>, Error> {
    if !dir.regular(name).map_err(held)? {
        return Ok(None);
    }
    let vanished = || held(io::ErrorKind::NotFound.into());
    let mut opened = dir.opened(name)?.ok_or_else(vanished)?;
    let length = opened.len();
    if length > ARTIFACT_BOUND {
        return Err(Unreadable::Oversize.into());
    }
    let bytes = Bytes::new(whole(&mut opened).map_err(held)?);
    let name = name.to_string_lossy();
    if bytes.len() as u64 != length {
        return Err(Error::Held(format!(
            "the worker file {name} changed its length during its read"
        )));
    }
    if !opened.unwritten().map_err(held)? {
        return Err(Error::Held(format!(
            "the worker file {name} was written during its read"
        )));
    }
    Ok(Some((bytes, opened.identity())))
}

fn whole(opened: &mut Opened) -> io::Result<Vec<u8>> {
    let length = opened.len();
    let bound = length.saturating_add(1);
    let mut bytes = Vec::with_capacity(usize::try_from(bound).unwrap_or(0));
    io::Read::read_to_end(&mut io::Read::take(&mut *opened, bound), &mut bytes)?;
    if (bytes.len() as u64) < length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(bytes)
}

const ESCAPE: &str = "claim: ";

/// Escapes reserved claim keys so a claim named [`OTHER`] stays distinct
/// from the overflow key, and one that starts as a key [`evidence`]
/// derives from a process's end or a libFuzzer file from that key. A
/// claim that starts with [`ESCAPE`] is escaped too, so it stays distinct
/// from an escaped claim.
fn claimed(claim: &str) -> String {
    let text = key(claim.strip_suffix('\n').unwrap_or(claim));
    let reserved = [ESCAPE, "worker: ", "libfuzzer: "];
    if text == OTHER || reserved.iter().any(|prefix| text.starts_with(prefix)) {
        key(&format!("{ESCAPE}{text}")).to_owned()
    } else {
        text.to_owned()
    }
}

/// The kinds of file libFuzzer writes for an input that ends its process
/// and that have a key of their own.
const KINDS: [&str; 3] = ["timeout", "oom", "crash"];

/// The one key of a failed process, the first that applies: its claim's
/// text; an input kept without a claim; the kind of file libFuzzer wrote,
/// a [`KINDS`] file before any other and a `slow-unit-` file never; a kill
/// at a bound; a kill for memory; else an end without an input. A claim
/// that reads [`OTHER`] has the key `claim: other`, so the key [`OTHER`]
/// names only failures past the key bound. A bundle entry of another
/// type than a regular file holds the read.
fn evidence(artifacts: &HeldDir, killed: bool, memory: bool) -> Result<Evidence, Error> {
    let mut read = Vec::new();
    let bundle = OsStr::new(KEPT[1]);
    if artifacts.regular(bundle).map_err(held)?
        && let Some(opened) = artifacts.opened(bundle)?
    {
        read.push((bundle.to_owned(), opened.identity()));
    }
    let stated = OsStr::new(KEPT[2]);
    let claim = match artifact(artifacts, stated)? {
        Some((claim, identity)) => {
            read.push((stated.to_owned(), identity));
            Some(claim)
        }
        None => None,
    };
    let kept = artifacts
        .regular(OsStr::new(KEPT[0]))
        .map_err(held)?
        .then(|| OsString::from(KEPT[0]));
    let kind = |name: &str| {
        KINDS
            .iter()
            .position(|kind| name.starts_with(&format!("{kind}-")))
    };
    let mut written = Vec::new();
    // A name is read as text to rank it and kept as its bytes to address
    // its entry.
    for name in artifacts.names().map_err(held)? {
        let rank = {
            let text = name.to_string_lossy();
            if KEPT.contains(&&*text) {
                continue;
            }
            let slow = usize::from(text.starts_with("slow-unit-"));
            kind(&text).unwrap_or(KINDS.len() + slow)
        };
        written.push((rank, name));
    }
    written.sort();
    let ending = written.first().filter(|(kind, _)| *kind <= KINDS.len());
    let key = match (&claim, &kept, ending) {
        (Some(claim), ..) => claimed(&String::from_utf8_lossy(claim)),
        (None, Some(_), _) => "worker: input without a claim".to_owned(),
        (None, None, Some((kind, _))) => KINDS
            .get(*kind)
            .map_or("libfuzzer: other artifact".to_owned(), |kind| {
                format!("libfuzzer: {kind}")
            }),
        (None, None, None) if killed => "worker: killed at a bound".to_owned(),
        (None, None, None) if memory => "worker: out of memory".to_owned(),
        (None, None, None) => "worker: ended without an input".to_owned(),
    };
    let input = kept.or(ending
        .filter(|_| claim.is_none())
        .map(|(_, name)| name.clone()));
    let names = written.iter().rev().map(|(_, name)| name.clone());
    Ok(Evidence {
        key,
        files: names
            .chain([KEPT[1], KEPT[0], KEPT[2]].map(OsString::from))
            .collect(),
        input,
        claim,
        bytes: None,
        read,
    })
}

/// Whether `artifacts` holds a failure's file: a claim, a kept input or a
/// file libFuzzer wrote for an input that ended its process.
pub(super) fn failing(artifacts: &HeldDir) -> Result<bool, Error> {
    let found = evidence(artifacts, false, false)?;
    Ok(found.claim.is_some() || found.input.is_some())
}

/// Prints `line`; a closed standard output leaves the finding stored.
fn printed(line: &str) {
    let _ = io::Write::write_all(&mut io::stdout(), line.as_bytes());
}

/// The digest two runs of one input share: the SHA-256 of the records
/// of `bundle` other than checkpoints and diagnostics, as the worker
/// defines a bundle's semantic digest, then of any bytes after the last
/// whole record.
fn semantic(bundle: &[u8]) -> Digest {
    let mut hasher = Sha256::new();
    let mut kept = 0;
    for (index, record) in bundle.chunks(RECORD).enumerate() {
        if record.len() == RECORD && Tag::of(record[0]) == Tag::Skipped {
            let skipped = index * RECORD;
            hasher.update(&bundle[kept..skipped]);
            kept = skipped + RECORD;
        }
    }
    hasher.update(&bundle[kept..]);
    Digest::finish(hasher)
}

/// The `findings.jsonl` line of the failure directory `id`, built from
/// its `record.json` at intake and at a start's repair alike.
fn line(id: &str, record: &Value) -> String {
    let line = json!({
        "id": id,
        "key": record["key"],
        "build": record["build"],
        "revision": record["revision"],
        "run": record["run"],
        "directory": format!("failures/{id}"),
        "rerun": record["rerun"],
    });
    format!("{line}\n")
}

/// The IDs `findings.jsonl` under `base` lists.
fn listed(base: &HeldDir) -> Result<BTreeSet<String>, Error> {
    let bytes = base.read(&entry("findings.jsonl"), LIST_BOUND)?;
    Ok(String::from_utf8_lossy(&bytes.unwrap_or_default())
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|line| line["id"].as_str().map(str::to_owned))
        .collect())
}

/// Makes the records under `base` agree with its failure directories:
/// cuts a last line of `findings.jsonl` a kill left without its newline,
/// appends the line of each directory that has none, once `failures/` is
/// synced as [`published`] syncs it, and gives each directory's key the
/// count 1 in `keys` when it has none.
pub(super) fn repaired(base: &HeldDir, keys: &mut BTreeMap<String, u64>) -> Result<(), Error> {
    let list = entry("findings.jsonl");
    base.trim(&list, LIST_BOUND).map_err(held)?;
    let listed = listed(base)?;
    let Some(failures) = directory(base, OsStr::new("failures"))? else {
        return Ok(());
    };
    for found in failures.names().map_err(held)? {
        let name = found.to_string_lossy();
        if name.ends_with(".tmp") {
            continue;
        }
        let unread = || Error::Held(format!("failures/{name}/record.json is no record"));
        let record = match failures.subdirectory(&found).map_err(Unreadable::from)? {
            Some(stored) => stored.read(&entry("record.json"), LIST_BOUND)?,
            None => None,
        };
        let record: Value = record
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or_else(unread)?;
        let key = record["key"].as_str().filter(|key| id(key) == *name);
        let whole =
            record["build"].is_string() && record["rerun"].is_string() && record["run"].is_u64();
        let key = key.filter(|_| whole).ok_or_else(unread)?.to_owned();
        if !listed.contains(&*name) {
            failures.sync().map_err(held)?;
            let line = line(&name, &record);
            let appended = base
                .list(&list)
                .and_then(|mut list| list.append(line.as_bytes()));
            appended.map_err(held)?;
            printed(&line);
        }
        keys.entry(key).or_insert(1);
    }
    Ok(())
}

/// Whether `base` holds the stored first failure of `key`.
pub(super) fn known(base: &HeldDir, key: &str) -> Result<bool, Error> {
    let Some(failures) = directory(base, OsStr::new("failures"))? else {
        return Ok(false);
    };
    Ok(directory(&failures, OsStr::new(&id(key)))?.is_some())
}

/// Whether `filed`, the control's failure under `base`, is a complete
/// violation of the `planted` target, reproduced by its rerun and stored
/// with directory and line. The key holds the terminal's class and event
/// masks, and the stored bundle alone records the rule the run violated.
/// A caught control shows that a failure of the planted target reaches
/// its line through intake.
///
/// # Errors
///
/// [`Error::Held`] for a `failures/` or a key's directory that cannot be
/// opened for a cause other than its absence, and [`Error::Unreadable`]
/// for a `findings.jsonl` under `base` that cannot be read.
pub(super) fn caught(base: &HeldDir, filed: &Filed) -> Result<bool, Error> {
    if !filed.key.starts_with("planted: complete violation") || filed.rerun != Some("reproduced") {
        return Ok(false);
    }
    Ok(known(base, &filed.key)? && listed(base)?.contains(&id(&filed.key)))
}

/// The directory of a base that holds the corpus entries intake compares
/// and the copies of a filed input it keeps out of the corpus.
const ASIDE: &str = "corpus.intake";

/// A copy of a filed input that left its corpus: the entry `name` of the
/// directory `parked` of `kept`, which is `corpus.intake/`. `corpus` is
/// the directory the entry came from, as the discard that took it opened
/// it.
struct Aside {
    corpus: Arc<HeldDir>,
    name: OsString,
    kept: Arc<HeldDir>,
    parked: Name,
    length: u64,
    digest: Digest,
}

impl Aside {
    /// Removes the copy while it has the input's length and digest, and
    /// else returns it to its corpus as [`given`] does. The check, the
    /// removal and the return act on the entry `name` of the one opened
    /// directory `parked`.
    fn settled(&self, fresh: impl FnMut() -> OsString) -> Result<(), Error> {
        let parked = entered(&self.kept, OsStr::new(self.parked.as_str()))?;
        let gone = || held(io::ErrorKind::NotFound.into());
        let mut opened = parked.opened(&self.name)?.ok_or_else(gone)?;
        let bound = self.length.saturating_add(1);
        let unchanged = opened.len() == self.length
            && Digest::read(io::Read::take(&mut opened, bound)).map_err(held)? == self.digest;
        drop(opened);
        if unchanged {
            parked.unlink(&self.name).map_err(held)?;
        } else {
            given(&parked, &self.name, &self.corpus, fresh).map_err(held)?;
        }
        vacated(&self.kept, &self.parked)
    }
}

/// The names [`given`] and [`Hold::parked`] try before they give up.
const VACANT: usize = 1 << 16;

/// Moves the entry `name` of `parked` to `corpus` under `name`, or, while
/// `corpus` holds an entry of the name tried, under the next name of
/// `fresh`.
fn given(
    parked: &HeldDir,
    name: &OsStr,
    corpus: &HeldDir,
    mut fresh: impl FnMut() -> OsString,
) -> io::Result<()> {
    let mut to = name.to_owned();
    for _ in 0..VACANT {
        match parked.moved_into(name, corpus, &to) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => to = fresh(),
            moved => return moved,
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Removes the directory `parked` of `kept` once it is empty; one that
/// holds an entry stays.
fn vacated(kept: &HeldDir, parked: &Name) -> Result<(), Error> {
    let Some(dir) = kept.directory(parked).map_err(held)? else {
        return Ok(());
    };
    match kept.remove_empty(parked, &dir) {
        Err(error) if error.raw_os_error() == Some(libc::ENOTEMPTY) => Ok(()),
        removed => removed.map_err(held),
    }
}

/// The next name a session generates: for a directory of `corpus.intake/`
/// and for a corpus entry whose own name a worker took.
fn fresh(session: u64, taken: &mut u64) -> Name {
    let number = *taken;
    *taken = number.saturating_add(1);
    entry(&format!("intake-{session}-{number}"))
}

/// The copies of filed inputs a session keeps out of its corpus, with the
/// count that numbers its generated names.
#[derive(Default)]
pub(super) struct Discards {
    aside: Vec<Aside>,
    taken: u64,
    /// One handle for each corpus and each `corpus.intake/` a discard
    /// opened, by device and inode, so the copies of every discard share
    /// the handles of their directories.
    dirs: Vec<((u64, u64), Arc<HeldDir>)>,
}

impl Discards {
    /// The session's handle of the directory `dir` holds: the one an
    /// earlier discard kept for the same directory, else `dir`.
    fn shared(&mut self, dir: HeldDir) -> Result<Arc<HeldDir>, Error> {
        let identity = dir.identity().map_err(held)?;
        let known = self.dirs.iter().find(|(known, _)| *known == identity);
        if let Some((_, shared)) = known {
            return Ok(Arc::clone(shared));
        }
        let shared = Arc::new(dir);
        self.dirs.push((identity, Arc::clone(&shared)));
        Ok(shared)
    }
}

/// The directory of `corpus.intake/` in which one discard holds the
/// entries of one corpus, each under the name it has in that corpus.
struct Parked {
    kept: Arc<HeldDir>,
    name: Name,
    dir: HeldDir,
}

/// One discard's use of `corpus.intake/` under `base`.
struct Hold<'a> {
    base: &'a HeldDir,
    session: u64,
    discards: &'a mut Discards,
}

impl<'a> Hold<'a> {
    fn under(base: &'a HeldDir, session: u64, discards: &'a mut Discards) -> Self {
        Self {
            base,
            session,
            discards,
        }
    }

    /// Makes a new directory of `corpus.intake/`, which it makes first
    /// where the base has none.
    fn parked(&mut self) -> Result<Parked, Error> {
        let kept = self.discards.shared(ensured(self.base, ASIDE)?)?;
        for _ in 0..VACANT {
            let name = fresh(self.session, &mut self.discards.taken);
            match kept.make_dir(&name) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                made => {
                    let dir = made.map_err(held)?;
                    return Ok(Parked { kept, name, dir });
                }
            }
        }
        Err(held(io::ErrorKind::AlreadyExists.into()))
    }

    /// Returns to `corpus` each entry of `corpus.intake/` that the
    /// session holds no copy of, which is what a killed discard or a
    /// failed return left, under the name it has there, and removes each
    /// directory of `corpus.intake/` it leaves empty.
    ///
    /// # Errors
    ///
    /// [`Error::Held`] naming both entries where `corpus` holds an entry
    /// of the name; both stay. [`Error::Held`] for an entry of
    /// `corpus.intake/` that is no directory of a generated name.
    fn restored(&mut self, corpus: &HeldDir) -> Result<(), Error> {
        let Some(kept) = directory(self.base, OsStr::new(ASIDE))? else {
            return Ok(());
        };
        let mut found = kept.names().map_err(held)?;
        found.sort_unstable();
        for parked in found {
            let text = parked.to_string_lossy();
            let name = Name::new(&text)
                .ok_or_else(|| Error::Held(format!("{ASIDE}/{text} is no entry of an intake")))?;
            let dir = entered(&kept, &parked)?;
            let mut entries = dir.names().map_err(held)?;
            entries.sort_unstable();
            let aside = &self.discards.aside;
            let copy = |entry: &OsString| {
                let same = |aside: &Aside| aside.parked == name && aside.name == *entry;
                aside.iter().any(same)
            };
            for entry in entries.iter().filter(|entry| !copy(entry)) {
                match dir.moved_into(entry, corpus, entry) {
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        let entry = entry.to_string_lossy();
                        return Err(Error::Held(format!(
                            "{ASIDE}/{text}/{entry} and corpus/{entry} both stand: an entry a \
                             cut discard left returns to its name only where the name is vacant"
                        )));
                    }
                    moved => moved.map_err(held)?,
                }
            }
            vacated(&kept, &name)?;
        }
        Ok(())
    }
}

/// Moves out of `corpus/` and `corpus.new/` under `base` each file whose
/// contents match the failing input `bytes`, then removes `owned` in its
/// order. Each corpus is opened once, and every listing, open, rename
/// and comparison of its entries goes through that handle. A file of
/// other bytes stays: it is another input's, or no failure's. A corpus
/// file a running worker removed meanwhile and an absent corpus
/// directory are passed over; a corpus that is no directory or cannot be
/// listed, a corpus entry that cannot be read, or an artifact directory
/// that left its name holds the intake before it removes an artifact
/// file.
fn discarded(
    base: &HeldDir,
    failure: &Failure<'_>,
    owned: &[(OsString, Option<Identity>)],
    bytes: Option<&[u8]>,
    hold: &mut Hold<'_>,
) -> Result<(), Error> {
    failure.standing()?;
    let mut corpora = [None, None];
    for (corpus, name) in corpora.iter_mut().zip(["corpus", "corpus.new"]) {
        if let Some(opened) = directory(base, OsStr::new(name))? {
            *corpus = Some(hold.discards.shared(opened)?);
        }
    }
    if let Some(corpus) = &corpora[0] {
        hold.restored(corpus)?;
    }
    let present = corpora.iter().flatten();
    for (corpus, bytes) in present.filter_map(|corpus| Some((corpus, bytes?))) {
        let mut entries = corpus.names().map_err(held)?;
        entries.sort_unstable();
        let mut parked = None;
        for name in &entries {
            taken(corpus, name, bytes, &mut parked, hold)?;
        }
        if let Some(parked) = parked {
            vacated(&parked.kept, &parked.name)?;
        }
    }
    failure.standing()?;
    owned
        .iter()
        .try_for_each(|(file, read)| removed(&failure.artifacts, file, *read))
}

/// Removes the worker file `file` of `artifacts` while its name gives
/// the file intake read as `read`; a file intake found vacant, and one
/// another file replaced, stay.
fn removed(artifacts: &HeldDir, file: &OsStr, read: Option<Identity>) -> Result<(), Error> {
    let Some(read) = read else {
        return Ok(());
    };
    let standing = artifacts.opened(file).map_err(|error| {
        let name = file.to_string_lossy();
        Error::Held(format!("the worker file {name}: {error}"))
    })?;
    if standing.map(|opened| opened.identity()) != Some(read) {
        return Ok(());
    }
    artifacts.unlink(file).map_err(held)
}

/// Compares the entry `name` of `corpus`, when it has the length of
/// `bytes`, with `bytes`: moves it into `parked`, which the first such
/// entry of a corpus makes, and there keeps a match as a copy `hold`
/// records and returns another entry to `corpus` as [`given`] does. Every
/// step resolves `name` in the opened `corpus` or in `parked`.
fn taken(
    corpus: &Arc<HeldDir>,
    name: &OsStr,
    bytes: &[u8],
    parked: &mut Option<Parked>,
    hold: &mut Hold<'_>,
) -> Result<(), Error> {
    let length = bytes.len() as u64;
    let sized = corpus
        .opened(name)?
        .is_some_and(|opened| opened.len() == length);
    if !sized {
        return Ok(());
    }
    let parked = match parked {
        Some(parked) => parked,
        None => parked.insert(hold.parked()?),
    };
    match corpus.moved_into(name, &parked.dir, name) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        moving => moving.map_err(held)?,
    }
    let compared = same(&parked.dir, name, Some(bytes));
    if matches!(compared, Ok(true)) {
        hold.discards.aside.push(Aside {
            corpus: Arc::clone(corpus),
            name: name.to_owned(),
            kept: Arc::clone(&parked.kept),
            parked: parked.name.clone(),
            length,
            digest: Digest::of(bytes),
        });
        return Ok(());
    }
    let vacant = || {
        fresh(hold.session, &mut hold.discards.taken)
            .as_str()
            .into()
    };
    match (compared, given(&parked.dir, name, corpus, vacant)) {
        (Ok(_), back) => back.map_err(held),
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(back)) => Err(Error::Held(format!(
            "{error}; the corpus entry stays in {ASIDE}, since its move back failed: {back}"
        ))),
    }
}

/// `owned` selects the worker's files for the failing input in
/// [`Evidence::files`] order: its kept files, its input, and each file of
/// `artifacts` whose contents equal `bytes`.
fn owned(
    artifacts: &HeldDir,
    found: &Evidence,
    bytes: Option<&[u8]>,
) -> Result<Vec<(OsString, Option<Identity>)>, Error> {
    let mut owned = Vec::new();
    for file in &found.files {
        let kept = KEPT.iter().any(|kept| file.as_os_str() == OsStr::new(kept));
        if kept || found.input.as_ref() == Some(file) {
            owned.push((file.clone(), None));
        } else if let Some(identity) = matched(artifacts, file, bytes)? {
            owned.push((file.clone(), Some(identity)));
        }
    }
    Ok(owned)
}

/// `same` returns `Ok(true)` when the entry `name` of `dir` itself is a
/// regular file whose contents equal `bytes`, and `Ok(false)` for no
/// `bytes`, an open that finds no entry, or a file whose contents differ
/// from `bytes`.
fn same(dir: &HeldDir, name: &OsStr, bytes: Option<&[u8]>) -> Result<bool, Error> {
    Ok(matched(dir, name, bytes)?.is_some())
}

fn matched(dir: &HeldDir, name: &OsStr, bytes: Option<&[u8]>) -> Result<Option<Identity>, Error> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let Some(mut opened) = dir.opened(name)? else {
        return Ok(None);
    };
    if opened.len() != bytes.len() as u64 {
        return Ok(None);
    }
    let equal = whole(&mut opened).map_err(held)? == bytes;
    Ok(equal.then(|| opened.identity()))
}

/// Publishes the failure staged by [`Session::staged`] and appends its
/// record's line to `findings.jsonl`. The boolean is `true` once the
/// rename of the key's directory is synced to `failures/`, even where a
/// later step fails, and the `Result` holds the line on success.
/// The sync precedes the append, so
/// any line that survives a power loss names a durable directory entry.
/// Behind the rename, the finding's name must give `staged`, the
/// directory [`Session::staged`] filled: another entry there holds the
/// intake ahead of the sync, the line, the count and the removals.
fn published(
    base: &HeldDir,
    staged: &HeldDir,
    key: &str,
    record: &Value,
) -> (bool, Result<String, Error>) {
    let id = id(key);
    let renamed = entered(base, OsStr::new("failures")).and_then(|failures| {
        failures
            .moved(&entry(&format!("{id}.tmp")), &entry(&id))
            .map_err(held)?;
        if !failures.holds(OsStr::new(&id), staged).map_err(held)? {
            return Err(Error::Held(format!(
                "failures/{id} gives another entry than the directory intake staged"
            )));
        }
        failures.sync().map_err(held)
    });
    if let Err(error) = renamed {
        return (false, Err(error));
    }
    let line = line(&id, record);
    let list = entry("findings.jsonl");
    let appended = base.list(&list).and_then(|mut list| {
        list.trim(LIST_BOUND)
            .and_then(|()| list.append(line.as_bytes()))
    });
    (true, appended.map(|()| line).map_err(held))
}

struct First<'a> {
    key: &'a str,
    claimed: bool,
    bundle: Option<Digest>,
}

/// An intake's entry in [`super::Filing::storing`]. Its drop takes the
/// record lock, removes the entry and wakes the waiting intakes, so an
/// intake that returns an error or unwinds while it stages a key leaves
/// the key free for the next intake. [`Reserved::release`] releases the
/// reservation under the record lock the intake already holds, and the
/// drop then leaves `storing` as it is.
struct Reserved<'a> {
    session: &'a Session<'a>,
    entry: Option<(PathBuf, String)>,
}

impl Reserved<'_> {
    /// The caller holds the record lock through removal and notification.
    fn release(&mut self, filing: &mut Filing) {
        if let Some(entry) = self.entry.take() {
            filing.storing.remove(&entry);
            self.session.stored.notify_all();
        }
    }
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        let Some(entry) = self.entry.take() else {
            return;
        };
        let filing = self.session.filing.lock();
        let mut filing = filing.unwrap_or_else(std::sync::PoisonError::into_inner);
        filing.storing.remove(&entry);
        self.session.stored.notify_all();
    }
}

#[derive(Debug)]
enum Admitted {
    /// The key's directory exists under the base: the failure is a repeat.
    Known(String),
    /// The key is new, and [`Filing::storing`] now holds it for this intake.
    Reserved(String),
    /// Another intake stages `key`, or pending reservations fill the
    /// remaining root slots.
    Staged,
}

impl Filing {
    /// `admitted` selects the storage key under `base`: `key`, or [`OTHER`]
    /// for a new key at the fuzz root (`rooted`) whose `record` holds at
    /// least [`KEYS`] keys distinct from [`OTHER`]. `admitted` returns
    /// [`Admitted::Staged`] for a new root key while pending reservations
    /// fill the remaining slots.
    fn admitted(
        &mut self,
        base: &Base<'_>,
        rooted: bool,
        key: &str,
        fault: &mut Option<Error>,
    ) -> Result<Admitted, Error> {
        let entry = |key: &str| (base.path.to_owned(), key.to_owned());
        let keys = &self.record.keys;
        let counted = keys.keys().filter(|keyed| *keyed != OTHER).count();
        let staging = self.storing.iter().filter(|(at, staged)| {
            at == base.path && staged != OTHER && !keys.contains_key(staged)
        });
        let stored = self.storing.contains(&entry(key)) || known(base.dir, key)?;
        let bounded = rooted && !stored;
        if bounded && counted < KEYS && counted.saturating_add(staging.count()) >= KEYS {
            return Ok(Admitted::Staged);
        }
        let key = if bounded && counted >= KEYS {
            OTHER
        } else {
            key
        };
        if known(base.dir, key)? {
            return Ok(Admitted::Known(key.to_owned()));
        }
        if self.storing.contains(&entry(key)) {
            return Ok(Admitted::Staged);
        }
        if let Some(fault) = fault.take() {
            return Err(fault);
        }
        self.storing.insert(entry(key));
        Ok(Admitted::Reserved(key.to_owned()))
    }
}

impl Session<'_> {
    /// Files `failure` of run `origin` under `base`. A known key gains one
    /// count. A new key is rerun in `pen` when one is given and an input
    /// exists, then stored. A new key past [`KEYS`] keys is filed under
    /// [`OTHER`]: the first is stored as a new key is and stops the run,
    /// and a later one is counted with its files left in place. The
    /// record lock orders key selection, publication, and counting for
    /// each failure. Staging and rerunning a new key take place outside
    /// the lock. A failure equal to one being staged waits for its
    /// directory, so two equal failures give one line, and failures of
    /// other keys are filed during a rerun. Counts, the key bound with
    /// its stop, and the printed line of a new key are the root's: under
    /// another base `fuzz.json` and standard output stay as they are.
    /// [`Filing::admitted`] files a new root key under [`OTHER`] when
    /// `record.keys` holds at least [`KEYS`] keys distinct from [`OTHER`].
    /// Below that count, the intake of a new root key waits on
    /// [`Session::stored`] while those keys and the additional keys staged
    /// at the root total at least [`KEYS`], then calls `admitted` again.
    /// `intake` reads the failing input before acquiring the record lock
    /// and retains its bytes through cleanup. If the read fails, `intake`
    /// holds the failure before incrementing its count. It compares the
    /// worker's files with those bytes before acquiring the record lock. A
    /// failed comparison holds the failure before [`Filing::admitted`]
    /// reserves a new key and before a known key's count rises; a repeat
    /// under [`OTHER`] is counted with its files in place.
    pub(super) fn intake(
        &self,
        base: &Base<'_>,
        origin: &Origin<'_>,
        failure: &Failure<'_>,
        pen: Option<(&Arc<Pen>, &Slot)>,
    ) -> Result<Filed, Error> {
        let artifacts = &failure.artifacts;
        let mut found = evidence(artifacts, failure.killed, failure.memory)?;
        if let Some(input) = found.input.clone() {
            let vanished = || held(io::ErrorKind::NotFound.into());
            let (bytes, identity) = artifact(artifacts, &input)?.ok_or_else(vanished)?;
            found.bytes = Some(bytes);
            found.read.push((input, identity));
        }
        let (owned, mut fault) = match owned(artifacts, &found, found.bytes.as_deref()) {
            Ok(owned) => (owned, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let rooted = base.path == self.plan.root;
        let entry = |key: &str| (base.path.to_owned(), key.to_owned());
        // `reserved` is declared before the lock guard `filing`, so on
        // every path out of this function the guard is dropped first and
        // the drop of `reserved` can take the lock.
        let mut reserved = None;
        let mut filing = self.filing.lock().expect("no thread panics holding it");
        let key = loop {
            match filing.admitted(base, rooted, &found.key, &mut fault)? {
                Admitted::Known(key) => break key,
                Admitted::Reserved(key) => {
                    reserved = Some(Reserved {
                        session: self,
                        entry: Some(entry(&key)),
                    });
                    break key;
                }
                Admitted::Staged => {
                    filing = self
                        .stored
                        .wait(filing)
                        .expect("no thread panics holding it");
                }
            }
        };
        let repeat = reserved.is_none();
        if let Some(fault) = fault.filter(|_| !(repeat && key == OTHER)) {
            return Err(fault);
        }
        let rerun = if repeat {
            None
        } else {
            drop(filing);
            let (rerun, record, staged) =
                self.staged(base, origin, failure, &mut found, &key, pen)?;
            filing = self.filing.lock().expect("no thread panics holding it");
            // The record lock covers the reservation's release on both
            // publication success and failure, so the next admission sees
            // the release.
            let (synced, published) = published(base.dir, &staged, &key, &record);
            if let Some(reserved) = reserved.as_mut() {
                reserved.release(&mut filing);
            }
            let line = match published {
                Ok(line) => line,
                Err(error) => {
                    // Once a root directory's rename is synced, the key
                    // counts toward the bound even if publication returns
                    // an error.
                    if synced && rooted {
                        filing.record.keys.entry(key).or_insert(1);
                    }
                    return Err(error);
                }
            };
            if rooted {
                printed(&line);
            }
            Some(rerun)
        };
        if rooted {
            let keys = &mut filing.record.keys;
            // For a repeat missing from `keys`, syncing `failures/` makes
            // the directory entry durable.
            if repeat && !keys.contains_key(&key) {
                let failures = entered(base.dir, OsStr::new("failures"))?;
                failures.sync().map_err(held)?;
            }
            let count = keys.entry(key.clone()).or_insert(1);
            *count = if repeat { count.saturating_add(1) } else { 1 };
            store(base.dir, &filing.record).map_err(held)?;
        }
        drop(filing);
        drop(reserved);
        if key == OTHER {
            let _ = self.stop.set("key table full");
        }
        if !(repeat && key == OTHER) {
            let discarding = self.discarding.lock();
            let mut discarding = discarding.unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut hold = Hold::under(base.dir, self.number, &mut discarding);
            let read = |file: &OsString| found.read.iter().rev().find(|(name, _)| name == file);
            let owned: Vec<_> = owned
                .into_iter()
                .map(|(file, copy)| {
                    let identity = copy.or(read(&file).map(|(_, identity)| *identity));
                    (file, identity)
                })
                .collect();
            let input = found.bytes.as_deref();
            discarded(base.dir, failure, &owned, input, &mut hold)?;
        }
        // With a pen and an input, a stop alone leaves a rerun `not run`.
        let cut = rerun == Some("not run") && pen.is_some() && found.input.is_some();
        Ok(Filed { key, rerun, cut })
    }

    /// Settles each copy the session keeps out of its corpus, as
    /// [`Aside::settled`] does, once the processes that can write the
    /// corpus have ended. A copy whose settling fails stays recorded for
    /// the next call, and the first such error is returned.
    pub(super) fn settled(&self) -> Result<(), Error> {
        let discarding = self.discarding.lock();
        let mut discarding = discarding.unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut failed = None;
        let Discards { aside, taken, dirs } = &mut *discarding;
        let mut vacant = || fresh(self.number, taken).as_str().into();
        aside.retain(|aside| match aside.settled(&mut vacant) {
            Ok(()) => false,
            Err(error) => {
                failed.get_or_insert(error);
                true
            }
        });
        if aside.is_empty() {
            dirs.clear();
        }
        failed.map_or(Ok(()), Err)
    }

    /// Stages the first failure of `key` in `failures/ID.tmp`: its
    /// evidence, its rerun in `pen` and `record.json`. Returns the
    /// rerun's result, the record [`published`] takes and the staged
    /// directory.
    fn staged(
        &self,
        base: &Base<'_>,
        origin: &Origin<'_>,
        failure: &Failure<'_>,
        found: &mut Evidence,
        key: &str,
        pen: Option<(&Arc<Pen>, &Slot)>,
    ) -> Result<(&'static str, Value, HeldDir), Error> {
        let id = id(key);
        let stage = entry(&format!("{id}.tmp"));
        let (at, directory) = (
            base.path.join("failures").join(stage.as_str()),
            base.path.join("failures").join(&id),
        );
        let failures = ensured(base.dir, "failures")?;
        let staged = failures
            .remove_tree(&stage)
            .and_then(|()| failures.make_dir(&stage))
            .map_err(held)?;
        staged.make_dir(&entry("rerun")).map_err(held)?;
        let kept = OsStr::new(KEPT[1]);
        let bundle = match artifact(&failure.artifacts, kept)? {
            Some((bundle, identity)) => {
                found.read.push((kept.to_owned(), identity));
                Some(bundle)
            }
            None => {
                found.read.retain(|(name, _)| name != kept);
                None
            }
        };
        let claim = found.claim.take();
        for (bytes, name) in [
            (found.bytes.as_deref(), "input"),
            (bundle.as_deref(), "bundle"),
            (claim.as_deref(), "claim"),
        ] {
            if let Some(bytes) = bytes {
                staged.replace(&entry(name), bytes).map_err(held)?;
            }
        }
        let first = First {
            key: &found.key,
            claimed: claim.is_some(),
            bundle: bundle.as_deref().map(semantic),
        };
        drop((bundle, claim));
        let rerun = match pen.filter(|_| found.input.is_some()) {
            Some((pen, slot)) => self.rerun(failure.target, &staged, &at, &first, pen, slot)?,
            None => "not run",
        };
        let mut record = json!({
            "key": key,
            "run": origin.run,
            "build": origin.build.as_str(),
            "worker": failure.arguments.iter().map(|word| word.to_string_lossy()).collect::<Vec<_>>(),
            // The rerun's arguments as they read once the directory has
            // its name.
            "rerun_arguments": form(failure.target, &directory.join("rerun"), [directory.join("input").into()])
                .iter().map(|word| word.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            "rerun": rerun,
        });
        if let Some(build) = origin.provenance {
            record["revision"] = json!(build.revision);
            record["toolchain"] = json!(build.toolchain);
            record["cargo"] = json!(build.cargo);
            record["environment"] = json!(build.environment);
            record["dirty"] = json!(build.dirty);
            record["untracked"] = json!(build.untracked);
        }
        let bytes = serde_json::to_vec(&record).expect("the record encodes");
        staged
            .replace(&entry("stderr.tail"), &failure.tail())
            .and_then(|()| staged.replace(&entry("record.json"), &bytes))
            .map_err(held)?;
        Ok((rerun, record, staged))
    }

    /// Runs the staged input again, alone, in a fresh process in `pen`
    /// with the staged directory's empty `rerun/` as its artifact
    /// directory, for at most [`RERUN`]. The process takes the paths under
    /// `at`, the staged directory's path; its files are read through
    /// `staged`. The result is `unreproduced` for
    /// exit 0, `not run` for a rerun a stop ended or kept from starting,
    /// `reproduced` for the same key and, when both runs kept a bundle,
    /// bundles of one [`semantic`] digest, and else `diverged`. For a key without a claim,
    /// `reproduced` means the rerun ended nonzero without a claim. The
    /// input is the rerun's only libFuzzer argument, so libFuzzer's own
    /// time and memory limits apply in place of the worker's: an input
    /// that failed at a worker's limit can read `unreproduced`, and a
    /// claimed one that passes libFuzzer's memory limit `diverged`.
    fn rerun(
        &self,
        target: &str,
        staged: &HeldDir,
        at: &Path,
        first: &First<'_>,
        pen: &Arc<Pen>,
        slot: &Slot,
    ) -> Result<&'static str, Error> {
        let job = Job {
            arguments: form(target, &at.join("rerun"), [at.join("input").into()]),
            log: at.join("rerun.stderr"),
            limit: Instant::now() + RERUN,
        };
        let Some(ended) = self.waited(pen, &job, slot)?.filter(|ended| !ended.stopped) else {
            return Ok("not run");
        };
        if !ended.failed() {
            return Ok("unreproduced");
        }
        let artifacts = entered(staged, OsStr::new("rerun"))?;
        let Evidence { key, claim, .. } =
            evidence(&artifacts, ended.killed.is_some(), ended.out_of_memory)?;
        let unclaimed = claim.is_none();
        drop(claim);
        if !first.claimed || key != first.key {
            let reproduced = !first.claimed && unclaimed;
            return Ok(if reproduced { "reproduced" } else { "diverged" });
        }
        let again = artifact(&artifacts, OsStr::new(KEPT[1]))?.map(|(bytes, _)| semantic(&bytes));
        let same = match (first.bundle, again) {
            (Some(first), Some(second)) => first == second,
            _ => true,
        };
        Ok(if same { "reproduced" } else { "diverged" })
    }

    /// Files what a run killed between a failure and its intake left in
    /// its artifact directories: a claim, a kept input or a failing
    /// input's libFuzzer file. A failure of the current archive's build
    /// is rerun in `pen` when one is given; one of another build is
    /// stored with `not run` and that build's digest alone. A killed
    /// run's exits are recorded nowhere, so a directory without such a
    /// file stays as the run left it, with its process's output file
    /// beside it until the run's directory is pruned.
    pub(super) fn leftover(&self, pen: Option<(&Arc<Pen>, &Slot)>) -> Result<(), Error> {
        let filing = self.filing.lock().expect("no thread panics holding it");
        let last = filing.record.last.clone();
        drop(filing);
        let Some(last) = last else {
            return Ok(());
        };
        let Some(run) = self.run_dir(last.run)? else {
            return Ok(());
        };
        let same = last.build == self.worker.build;
        let origin = Origin {
            run: last.run,
            build: &last.build,
            provenance: same.then_some(&self.worker.provenance),
        };
        let mut names: Vec<OsString> = run.names().map_err(held)?;
        names.retain(|name| {
            let text = name.to_string_lossy();
            let worker = text.strip_prefix('w');
            worker.is_some_and(|number| number.parse::<u64>().is_ok()) || text == "merge"
        });
        names.sort();
        for name in names {
            // A worker's or the merge's name is opened once and filed where
            // it holds a directory. An entry of another type at such a
            // name is passed over.
            let artifacts = match run.subdirectory(&name) {
                Ok(Some(artifacts)) => artifacts,
                Ok(None) => continue,
                Err(error) if error.raw_os_error() == Some(libc::ENOTDIR) => continue,
                Err(error) => return Err(unopened(&name, error)),
            };
            let failure = Failure {
                target: "campaign",
                arguments: &[],
                beside: &run,
                name: &name,
                artifacts,
                killed: false,
                memory: false,
            };
            self.drained(&origin, &failure, pen.filter(|_| same))?;
        }
        Ok(())
    }

    /// Files `failure` under the root while its directory holds a
    /// failure's file, once per failing input, and returns the first
    /// filing. A filing under [`OTHER`] that left its files in place
    /// ends it.
    pub(super) fn drained(
        &self,
        origin: &Origin<'_>,
        failure: &Failure<'_>,
        pen: Option<(&Arc<Pen>, &Slot)>,
    ) -> Result<Option<Filed>, Error> {
        let mut first = None;
        while failing(&failure.artifacts)? {
            let filed = self.intake(&self.base(), origin, failure, pen)?;
            let left = filed.key == OTHER && filed.rerun.is_none();
            first.get_or_insert(filed);
            if left {
                break;
            }
        }
        Ok(first)
    }

    /// The fuzz root as a base.
    pub(super) fn base(&self) -> Base<'_> {
        Base {
            dir: self.root,
            path: &self.plan.root,
        }
    }

    /// The directory of run `number`, opened by `runs` and the number
    /// beneath the root; `None` when either name is vacant.
    ///
    /// # Errors
    ///
    /// As [`directory`] for each of the two names.
    fn run_dir(&self, number: u64) -> Result<Option<HeldDir>, Error> {
        let Some(runs) = directory(self.root, OsStr::new("runs"))? else {
            return Ok(None);
        };
        directory(&runs, OsStr::new(&number.to_string()))
    }

    /// The directory of this run, as [`Session::run_dir`] opens it.
    ///
    /// # Errors
    ///
    /// [`Error::Held`] for a run whose directory is absent, and each
    /// error of [`Session::run_dir`].
    pub(super) fn held_run(&self) -> Result<HeldDir, Error> {
        let run = self.run_dir(self.number)?;
        run.ok_or_else(|| Error::Held(format!("runs/{} is absent", self.number)))
    }
}

#[cfg(test)]
#[path = "intake_tests.rs"]
mod tests;
