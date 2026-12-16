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
//! A filing removes the files of its own input and leaves the file
//! libFuzzer wrote for another, which a merge's processes can leave in
//! their shared directory. [`Session::drained`] files such a directory
//! once per failing input; the worker keeps a claim for the first alone,
//! so a later input's key is its libFuzzer file's.
//!
//! Intake reaches each entry by one name in a directory it holds open. A
//! base is the directory the run's claim holds, or the `control/` the
//! run makes in it, and `failures/`, `corpus/`, `corpus.new/`, a run's
//! directory and a worker's directory are each opened by name in the
//! directory that holds them. Such an open refuses a symlink at its
//! name, so a link at one of those names holds the intake that opens it,
//! and each read, listing, write and removal acts on an entry under the
//! root. A rerun's process takes paths: its arguments, its working
//! directory and its output file.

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
use super::{Ended, Job, Session, Slot, entry, form, store, tail_of};
use crate::record::{Digest, Provenance, Text};
use crate::sim::input::{RECORD, Tag};
use crate::store::{Found, HeldDir, Name, Unreadable};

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

/// The `failures/` of `base`, made when `base` has none. Two intakes
/// that stage their first keys at once both reach the one directory.
fn stored(base: &HeldDir) -> Result<HeldDir, Error> {
    let name = OsStr::new("failures");
    if let Some(failures) = directory(base, name)? {
        return Ok(failures);
    }
    match base.create_dir(&entry("failures")) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(held(error)),
        _ => entered(base, name),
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

struct Evidence {
    key: String,
    /// The worker's kept input, else, without a claim, the file
    /// libFuzzer wrote: a claim's input is the kept one alone, so a claim
    /// a cut removal left never takes another input's file.
    input: Option<OsString>,
    claimed: bool,
    /// The directory's files in the order intake removes those of the
    /// filed input: the file the key rests on last, so a removal a kill
    /// cut leaves the same key.
    files: Vec<OsString>,
}

/// The bytes of the worker file `name` of `dir`; `None` when `dir` has no
/// such entry. The entry's own type is checked before a nonblocking
/// open, so a FIFO or a symlink a worker left ends the read at once.
///
/// # Errors
///
/// [`Error::Held`] for a symlink, a FIFO, a directory or a device and
/// for a failed read; [`Error::Unreadable`] for a file past
/// [`ARTIFACT_BOUND`] and for a failed open.
fn artifact(dir: &HeldDir, name: &OsStr) -> Result<Option<Vec<u8>>, Error> {
    if !dir.regular(name).map_err(held)? {
        return Ok(None);
    }
    let vanished = || Unreadable::Io(io::ErrorKind::NotFound.into());
    let opened = dir.opened(name)?.ok_or_else(vanished)?;
    if opened.len() > ARTIFACT_BOUND {
        return Err(Unreadable::Oversize.into());
    }
    let mut bytes = vec![0; opened.len() as usize];
    opened.read_exact_at(&mut bytes, 0).map_err(held)?;
    Ok(Some(bytes))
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
    artifacts.regular(OsStr::new(KEPT[1])).map_err(held)?;
    let claim = artifact(artifacts, OsStr::new(KEPT[2]))?
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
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
        (Some(claim), ..) => claimed(claim),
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
        claimed: claim.is_some(),
    })
}

/// Whether `artifacts` holds a failure's file: a claim, a kept input or a
/// file libFuzzer wrote for an input that ended its process.
pub(super) fn failing(artifacts: &HeldDir) -> Result<bool, Error> {
    let found = evidence(artifacts, false, false)?;
    Ok(found.claimed || found.input.is_some())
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
    base.trim(&list).map_err(held)?;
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
            base.append(&list, line.as_bytes()).map_err(held)?;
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

/// Removes each file of `corpus/` and `corpus.new/` under `base` whose
/// bytes equal the failing input of `found`, which would fail every
/// worker that loads it, then the worker's kept files and each file of
/// `artifacts` with those bytes, in the order of [`Evidence::files`]. A
/// file of other bytes stays: it is another input's, or no failure's. A
/// corpus file a running worker removed meanwhile and an absent corpus
/// directory are passed over; a corpus that is no directory or cannot be
/// listed, a corpus entry that cannot be read, or an artifact directory
/// that left its name holds the intake before it removes an artifact
/// file.
fn discarded(
    base: &HeldDir,
    failure: &Failure<'_>,
    found: &Evidence,
    bytes: Option<&[u8]>,
) -> Result<(), Error> {
    failure.standing()?;
    // Whether the file `name` of `dir` holds the input's bytes; a vacant
    // name does not.
    let same = |dir: &HeldDir, name: &OsStr| {
        let Some(bytes) = bytes else {
            return Ok(false);
        };
        let Some(opened) = dir.opened(name)? else {
            return Ok(false);
        };
        if opened.len() != bytes.len() as u64 {
            return Ok(false);
        }
        let mut read = vec![0; bytes.len()];
        opened.read_exact_at(&mut read, 0).map_err(held)?;
        Ok::<_, Error>(read == bytes)
    };
    for corpus in ["corpus", "corpus.new"].iter().filter(|_| bytes.is_some()) {
        let Some(corpus) = directory(base, OsStr::new(corpus))? else {
            continue;
        };
        for name in corpus.names().map_err(held)? {
            if same(&corpus, &name)? {
                corpus.unlink(&name).map_err(held)?;
            }
        }
    }
    failure.standing()?;
    let artifacts = &failure.artifacts;
    let own = |file: &&OsString| {
        KEPT.iter().any(|kept| file.as_os_str() == OsStr::new(kept))
            || found.input.as_ref() == Some(*file)
            || same(artifacts, file).unwrap_or(false)
    };
    let removed = found
        .files
        .iter()
        .filter(own)
        .try_for_each(|file| artifacts.unlink(file));
    removed.map_err(held)
}

/// Publishes the failure staged by [`Session::staged`], appends its
/// record's line to `findings.jsonl` and returns that line. The rename is synced to `failures/` before
/// the append, so the directory a line names outlasts a power loss with
/// the line. The caller holds the record lock across trim and append so
/// [`HeldDir::trim`] only removes partial lines from failed appends.
/// Behind the rename, the finding's name must give `staged`, the
/// directory [`Session::staged`] filled: another entry there holds the
/// intake ahead of the sync, the line, the count and the removals.
fn published(base: &HeldDir, staged: &HeldDir, key: &str, record: &Value) -> Result<String, Error> {
    let id = id(key);
    let failures = entered(base, OsStr::new("failures"))?;
    failures
        .moved(&entry(&format!("{id}.tmp")), &entry(&id))
        .map_err(held)?;
    if !failures.holds(OsStr::new(&id), staged).map_err(held)? {
        return Err(Error::Held(format!(
            "failures/{id} gives another entry than the directory intake staged"
        )));
    }
    failures.sync().map_err(held)?;
    let line = line(&id, record);
    let list = entry("findings.jsonl");
    base.trim(&list)
        .and_then(|()| base.append(&list, line.as_bytes()))
        .map_err(held)?;
    Ok(line)
}

/// An intake's entry in [`super::Filing::storing`]. Its drop takes the
/// record lock, removes the entry and wakes the waiting intakes, so an
/// intake that returns an error or unwinds while it stages a key leaves
/// the key free for the next intake.
struct Reserved<'a> {
    session: &'a Session<'a>,
    entry: (PathBuf, String),
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        let filing = self.session.filing.lock();
        let mut filing = filing.unwrap_or_else(std::sync::PoisonError::into_inner);
        filing.storing.remove(&self.entry);
        self.session.stored.notify_all();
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
    /// `intake` reads the failing input before acquiring the record lock
    /// and retains its bytes through cleanup. If the read fails, `intake`
    /// holds the failure before incrementing its count.
    pub(super) fn intake(
        &self,
        base: &Base<'_>,
        origin: &Origin<'_>,
        failure: &Failure<'_>,
        pen: Option<(&Arc<Pen>, &Slot)>,
    ) -> Result<Filed, Error> {
        let found = evidence(&failure.artifacts, failure.killed, failure.memory)?;
        let input = match &found.input {
            Some(input) => Some(
                artifact(&failure.artifacts, input)?
                    .ok_or_else(|| held(io::ErrorKind::NotFound.into()))?,
            ),
            None => None,
        };
        let rooted = base.path == self.plan.root;
        let entry = |key: &str| (base.path.to_owned(), key.to_owned());
        // `reserved` is declared before the lock guard `filing`, so on
        // every path out of this function the guard is dropped first and
        // the drop of `reserved` can take the lock.
        let mut reserved = None;
        let mut filing = self.filing.lock().expect("no thread panics holding it");
        let key = loop {
            let keys = &filing.record.keys;
            let staging = filing.storing.iter().filter(|(at, _)| at == base.path);
            let pending = staging.filter_map(|(_, key)| (!keys.contains_key(key)).then_some(key));
            let keyed = keys.keys().chain(pending).filter(|key| *key != OTHER);
            let admitted = !rooted || keyed.count() < KEYS;
            let stored =
                filing.storing.contains(&entry(&found.key)) || known(base.dir, &found.key)?;
            let key = if admitted || stored {
                found.key.clone()
            } else {
                OTHER.to_owned()
            };
            if known(base.dir, &key)? {
                break key;
            }
            if filing.storing.insert(entry(&key)) {
                reserved = Some(Reserved {
                    session: self,
                    entry: entry(&key),
                });
                break key;
            }
            filing = self
                .stored
                .wait(filing)
                .expect("no thread panics holding it");
        };
        let repeat = reserved.is_none();
        let rerun = if repeat {
            None
        } else {
            drop(filing);
            let (rerun, record, staged) = self.staged(base, origin, failure, &found, &key, pen)?;
            filing = self.filing.lock().expect("no thread panics holding it");
            let line = published(base.dir, &staged, &key, &record)?;
            if rooted {
                printed(&line);
            }
            Some(rerun)
        };
        if rooted {
            let keys = &mut filing.record.keys;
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
            discarded(base.dir, failure, &found, input.as_deref())?;
        }
        // With a pen and an input, a stop alone leaves a rerun `not run`.
        let cut = rerun == Some("not run") && pen.is_some() && found.input.is_some();
        Ok(Filed { key, rerun, cut })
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
        found: &Evidence,
        key: &str,
        pen: Option<(&Arc<Pen>, &Slot)>,
    ) -> Result<(&'static str, Value, HeldDir), Error> {
        let id = id(key);
        let stage = entry(&format!("{id}.tmp"));
        let (at, directory) = (
            base.path.join("failures").join(stage.as_str()),
            base.path.join("failures").join(&id),
        );
        let failures = stored(base.dir)?;
        let staged = failures
            .remove_tree(&stage)
            .and_then(|()| failures.make_dir(&stage))
            .map_err(held)?;
        staged.make_dir(&entry("rerun")).map_err(held)?;
        let input = found.input.as_deref().unwrap_or(OsStr::new(KEPT[0]));
        for (source, name) in [
            (input, "input"),
            (OsStr::new(KEPT[1]), "bundle"),
            (OsStr::new(KEPT[2]), "claim"),
        ] {
            if let Some(bytes) = artifact(&failure.artifacts, source)? {
                staged.replace(&entry(name), &bytes).map_err(held)?;
            }
        }
        let rerun = match pen.filter(|_| found.input.is_some()) {
            Some((pen, slot)) => self.rerun(failure.target, &staged, &at, found, pen, slot)?,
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
    /// directory, for at most [`RERUN`]. The result is `unreproduced` for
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
        found: &Evidence,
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
        let again = evidence(&artifacts, ended.killed.is_some(), ended.out_of_memory)?;
        if !found.claimed || again.key != found.key {
            let reproduced = !found.claimed && !again.claimed;
            return Ok(if reproduced { "reproduced" } else { "diverged" });
        }
        // Each bundle is hashed and dropped before the next is read, so
        // threads that rerun at once hold one bundle each, beside the
        // input [`Session::intake`] retains.
        let digest = |dir: &HeldDir, bundle: &str| {
            let bytes = artifact(dir, OsStr::new(bundle))?;
            Ok::<_, Error>(bytes.map(|bytes| semantic(&bytes)))
        };
        let same = match (digest(staged, "bundle")?, digest(&artifacts, KEPT[1])?) {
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
        // A worker's or the merge's name that holds a directory is filed.
        // An entry of another type at such a name is passed over.
        let mut directories = Vec::new();
        for name in run.names().map_err(held)? {
            let text = name.to_string_lossy();
            let worker = text
                .strip_prefix('w')
                .is_some_and(|number| number.parse::<u64>().is_ok());
            let known = (worker || text == "merge").then(|| Name::new(&text));
            let Some(known) = known.flatten() else {
                continue;
            };
            if let Found::Directory(_) = run.found(&known).map_err(held)? {
                directories.push(name);
            }
        }
        directories.sort();
        for name in directories {
            let failure = Failure::new("campaign", &[], &run, &name)?;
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
