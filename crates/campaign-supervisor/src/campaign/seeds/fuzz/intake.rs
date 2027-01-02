//! Failure intake of a fuzz root: each distinct failure becomes one
//! directory and one line. A repeat raises its key's count, except where
//! [`Stored::replays`] returns `false` for the stored failure: that
//! repeat keeps its files, and the count stays.
//!
//! A base is the directory intake files under: the fuzz root, or its
//! `control/` for the planted control. `failures/ID/` holds the first
//! failure of the key whose SHA-256 is `ID`, `findings.jsonl` one line
//! per key, and the root's `fuzz.json` each key's count.
//!
//! A key is known when the `record.json` in its directory is a whole
//! record of the key. Intake writes a new key in the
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
//! A corpus file of the failing input's length moves into `corpus.intake/`
//! under the base for comparison with the failing input's bytes.
//! If the bytes match, the corpus file stays in `corpus.intake/`.
//! [`Session::watched`] calls
//! [`Session::settled`] once its threads have joined: `settled` removes
//! a copy whose contents still have the input's length and digest, and
//! returns a copy with other contents to its corpus.
//!
//! A filing removes the files of its own input and leaves the file
//! libFuzzer wrote for another, which a merge's processes can leave in
//! their shared directory. [`Session::drained`] files such a directory
//! once per failing input, or once per kind where files of several
//! [`KINDS`] hold its bytes and no kept input does. The worker records
//! the first failing input's claim in `first-failure.claim`.
//!
//! A rerun's process takes paths as its arguments. The rerun keeps
//! its output in the staged directory even when a symlink replaces
//! `failures/` after staging.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::super::pen::Pen;
use super::super::{Error, KEY_BOUND, KEYS, OTHER, escaped, held, key};
use super::{BOUNDS, Ended, Filing, Job, Session, Slot, entry, form, opening, store, tail_of};
use crate::record::{Digest, Provenance, Text};
use crate::sim::input::{RECORD, Tag};
use crate::store::{
    Found, HeldDir, Identity, ListFile, Name, NewDir, Opened, Unreadable, not_a_directory,
};

mod report;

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

pub(super) struct Base<'a> {
    pub dir: &'a HeldDir,
    pub path: &'a Path,
}

/// One ended process whose failure intake files.
pub(super) struct Failure<'a> {
    pub target: &'a str,
    pub arguments: &'a [OsString],
    pub beside: &'a HeldDir,
    pub name: &'a OsStr,
    /// The artifact directory as [`Failure::new`] opened it. Intake reads
    /// and removes its files through this handle.
    pub artifacts: HeldDir,
    /// The run killed its pen at a bound; the kernel killed it for memory.
    pub killed: bool,
    pub memory: bool,
    log: Option<&'a Opened>,
    reports: OnceLock<Reports>,
    above: Option<(&'a HeldDir, Vec<String>)>,
    skipped: RefCell<BTreeSet<OsString>>,
}

/// `Reports` maps file names to (place, error type) pairs and claims,
/// respectively.
type Reports = (BTreeMap<String, (String, String)>, BTreeMap<String, String>);

fn unopened(name: &OsStr, error: io::Error) -> Error {
    let name = name.to_string_lossy();
    Error::Held(format!("the directory {name}: {error}"))
}

/// The directory at the entry `name` of `dir`; `None` when `dir` has no
/// such entry.
pub(super) fn directory(dir: &HeldDir, name: &OsStr) -> Result<Option<HeldDir>, Error> {
    dir.subdirectory(name)
        .map_err(|error| unopened(name, error))
}

fn entered(dir: &HeldDir, name: &OsStr) -> Result<HeldDir, Error> {
    directory(dir, name)?.ok_or_else(|| unopened(name, io::ErrorKind::NotFound.into()))
}

/// `still` returns `Ok` if the entry `name` of `dir` gives the directory
/// `kept` at the time of the check and returns [`Error::Held`] otherwise.
pub(super) fn still(
    dir: &HeldDir,
    name: &OsStr,
    kept: &HeldDir,
    refusal: impl FnOnce() -> String,
) -> Result<(), Error> {
    match dir.holds(name, kept).map_err(held)? {
        true => Ok(()),
        false => Err(Error::Held(refusal())),
    }
}

pub(super) fn standing_under(base: &HeldDir, path: &[&str], dir: &HeldDir) -> Result<(), Unhanded> {
    let refusal = || {
        let path = path.join("/");
        let refusal = format!("{path} gives another entry than the directory the run holds");
        Unhanded::Another(Error::Held(refusal))
    };
    let Some((name, parents)) = path.split_last() else {
        return Err(refusal());
    };
    let mut parent = None;
    for name in parents {
        let above = parent.as_ref().unwrap_or(base);
        let Some(next) = opened_under(above, OsStr::new(name))? else {
            return Err(refusal());
        };
        parent = Some(next);
    }
    let above = parent.as_ref().unwrap_or(base);
    match above.holds(OsStr::new(name), dir) {
        Ok(true) => Ok(()),
        Ok(false) => Err(refusal()),
        Err(error) => Err(Unhanded::Fault(held(error))),
    }
}

/// When a concurrent caller creates `name` first, `made` opens that
/// directory.
pub(super) fn made(base: &HeldDir, name: &str) -> Result<HeldDir, Error> {
    let spelled = OsStr::new(name);
    if let Some(dir) = directory(base, spelled)? {
        return Ok(dir);
    }
    match base.create_dir(&entry(name)) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(held(error)),
        _ => entered(base, spelled),
    }
}

#[derive(Debug)]
pub(super) enum Unhanded {
    /// `Another` covers a missing artifact entry, a `NotADirectory` or `ELOOP`
    /// open error, or a directory identity mismatch.
    Another(Error),
    Fault(Error),
}

impl From<Unhanded> for Error {
    fn from(unhanded: Unhanded) -> Self {
        match unhanded {
            Unhanded::Another(error) | Unhanded::Fault(error) => error,
        }
    }
}

/// `opened_under` classifies a refusal that [`not_a_directory`] accepts as
/// another entry (`Unhanded::Another`) and every other open error as a host
/// fault (`Unhanded::Fault`).
fn opened_under(dir: &HeldDir, name: &OsStr) -> Result<Option<HeldDir>, Unhanded> {
    dir.subdirectory(name).map_err(|error| {
        let other = not_a_directory(&error);
        let refusal = unopened(name, error);
        match other {
            true => Unhanded::Another(refusal),
            false => Unhanded::Fault(refusal),
        }
    })
}

fn handed(beside: &HeldDir, name: &OsStr, job: &Job) -> Result<HeldDir, Unhanded> {
    let Some(artifacts) = opened_under(beside, name)? else {
        let absent = unopened(name, io::ErrorKind::NotFound.into());
        return Err(Unhanded::Another(absent));
    };
    let identity = artifacts.identity();
    let identity = identity.map_err(|error| Unhanded::Fault(held(error)))?;
    if identity == job.artifacts.identity() {
        return Ok(artifacts);
    }
    let name = name.to_string_lossy();
    Err(Unhanded::Another(Error::Held(format!(
        "the artifact directory {name} is another directory than the one the run created"
    ))))
}

impl<'a> Failure<'a> {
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
            log: None,
            reports: OnceLock::new(),
            above: None,
            skipped: RefCell::default(),
        })
    }

    pub(super) fn of(
        target: &'a str,
        beside: &'a HeldDir,
        name: &'a OsStr,
        job: &'a Job,
        ended: &Ended,
        log: &'a Opened,
    ) -> Result<Self, Unhanded> {
        Ok(Self {
            target,
            arguments: &job.arguments,
            beside,
            name,
            artifacts: handed(beside, name, job)?,
            killed: ended.killed.is_some(),
            memory: ended.out_of_memory,
            log: Some(log),
            reports: OnceLock::new(),
            above: None,
            skipped: RefCell::default(),
        })
    }

    pub(super) fn under(mut self, root: &'a HeldDir, path: &[&str]) -> Self {
        let path = path.iter().map(|name| (*name).to_owned()).collect();
        self.above = Some((root, path));
        self
    }

    /// `output` applies `read` to the process's output: the log the run handed in, or the entry
    /// `<name>.stderr` beside the artifact directory. If that lookup finds no entry, `output`
    /// returns `Ok(None)`.
    ///
    /// # Errors
    ///
    /// [`Error::Held`] when the entry fails to open or `read` fails.
    fn output<T>(&self, read: impl FnOnce(&Opened) -> io::Result<T>) -> Result<Option<T>, Error> {
        let mut name = self.name.to_owned();
        name.push(".stderr");
        let failed = |error: Unreadable| unread(&name, &error);
        let opened;
        let log = match self.log {
            Some(log) => log,
            None => match self.beside.opened(&name).map_err(failed)? {
                Some(found) => {
                    opened = found;
                    &opened
                }
                None => return Ok(None),
            },
        };
        read(log).map(Some).map_err(|error| failed(error.into()))
    }

    fn tail(&self) -> Vec<u8> {
        let read = self.output(tail_of);
        read.ok().flatten().unwrap_or_default()
    }

    /// `reported` returns the place and the error type of the report
    /// whose `Test unit written to` line names `file`. It reads a worker's
    /// reports from the tail of its output. A merge's inner processes
    /// share one output, so it reads a merge's reports from the output's
    /// start up to `BOUNDS.output`.
    ///
    /// # Errors
    ///
    /// As [`Failure::output`].
    fn reported(&self, file: &OsStr) -> Result<Option<&(String, String)>, Error> {
        let (placed, _) = self.reports()?;
        Ok(file.to_str().and_then(|file| placed.get(file)))
    }

    fn claimed(&self, file: &OsStr) -> Result<Option<&str>, Error> {
        let (_, claimed) = self.reports()?;
        let claim = file.to_str().and_then(|file| claimed.get(file));
        Ok(claim.map(String::as_str))
    }

    fn reports(&self) -> Result<&Reports, Error> {
        if let Some(reports) = self.reports.get() {
            return Ok(reports);
        }
        let output = if self.name == OsStr::new("merge") {
            self.output(|log| opening(log, BOUNDS.output))?
        } else {
            let tail = self.output(tail_of)?;
            tail.map(|tail| String::from_utf8_lossy(&tail).into_owned())
        };
        let read = output.map_or_else(Reports::default, |output| {
            (report::paired(&output), report::claimed(&output))
        });
        Ok(self.reports.get_or_init(|| read))
    }

    fn standing(&self) -> Result<(), Error> {
        if let Some((root, path)) = &self.above {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            standing_under(root, &path, self.beside)?;
        }
        still(self.beside, self.name, &self.artifacts, || {
            let name = self.name.to_string_lossy();
            format!("the artifact directory {name} left its name during its intake")
        })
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
    /// Intake left the failure's files in its artifact directory.
    pub kept: bool,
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
    /// The identity each name gave at its capture, or `None` for a name
    /// found vacant.
    read: Vec<(OsString, Option<Identity>)>,
}

/// Crash, timeout and leak reports can identify the stack location and
/// error type for the failure key.
const PLACED: [&str; 3] = ["libfuzzer: crash", "libfuzzer: timeout", "libfuzzer: leak"];

const UNCLAIMED: &str = "worker: input without a claim";

impl Evidence {
    /// # Errors
    ///
    /// As [`Failure::reported`].
    fn placed(
        &mut self,
        failure: &Failure<'_>,
        owned: &[(OsString, Option<Identity>)],
    ) -> Result<(), Error> {
        let own = self.input.as_deref();
        if self.claim.is_none() && matches!(self.key.as_str(), UNCLAIMED | "libfuzzer: crash") {
            let same = owned.iter().filter(|(_, matched)| matched.is_some());
            let files = own
                .into_iter()
                .chain(same.map(|(file, _)| file.as_os_str()));
            for file in files {
                if let Some(claim) = failure.claimed(file)? {
                    self.key = claimed(claim);
                    self.claim = Some(Bytes::new(format!("{claim}\n").into_bytes()));
                    return Ok(());
                }
            }
            if let Some(bytes) = self.bytes.as_deref().filter(|_| self.key == UNCLAIMED) {
                self.key = format!("{UNCLAIMED}: {}", Digest::of(bytes));
            }
        }
        let Some(input) = own.filter(|_| PLACED.contains(&self.key.as_str())) else {
            return Ok(());
        };
        if let Some((place, error)) = failure.reported(input)? {
            let fixed = format!("{} in : {error}", self.key);
            let mut room = KEY_BOUND.saturating_sub(fixed.chars().map(escaped).sum());
            let fits = |character: &char| {
                let taken = escaped(*character);
                let fits = taken <= room;
                room = room.saturating_sub(taken);
                fits
            };
            let place: String = place.chars().take_while(fits).collect();
            self.key = key(&format!("{} in {place}: {error}", self.key)).to_owned();
        }
        Ok(())
    }

    fn capture(&mut self, name: &OsStr, identity: Option<Identity>) {
        match self.read.iter_mut().find(|(read, _)| read == name) {
            Some((_, captured)) => *captured = identity,
            None => self.read.push((name.to_owned(), identity)),
        }
    }

    fn captured(&self, name: &OsStr) -> Option<Identity> {
        let read = self.read.iter().find(|(read, _)| read == name);
        read.and_then(|(_, identity)| *identity)
    }

    /// # Errors
    ///
    /// `standing` returns [`Error::Held`] when a captured name refers to a
    /// different file.
    fn standing(&self, artifacts: &HeldDir) -> Result<(), Error> {
        stood(artifacts, &self.read)
    }

    /// # Errors
    ///
    /// `bundle` returns [`Error::Held`] when the captured bundle name
    /// refers to a different file at read time.
    fn bundle(&self, artifacts: &HeldDir) -> Result<Option<Bytes>, Error> {
        let name = OsStr::new(KEPT[1]);
        if !self.read.iter().any(|(read, _)| read == name) {
            return Ok(None);
        }
        let (bytes, identity) = artifact(artifacts, name)?.unzip();
        if identity != self.captured(name) {
            return Err(changed(name));
        }
        Ok(bytes)
    }
}

fn stood(artifacts: &HeldDir, read: &[(OsString, Option<Identity>)]) -> Result<(), Error> {
    for (name, captured) in read {
        let standing = artifacts.opened(name);
        let standing = standing.map_err(|error| unread(name, &error))?;
        if standing.map(|opened| opened.identity()) != *captured {
            return Err(changed(name));
        }
    }
    Ok(())
}

fn unread(file: &OsStr, error: &Unreadable) -> Error {
    let name = file.to_string_lossy();
    Error::Held(format!("the worker file {name}: {error}"))
}

fn changed(file: &OsStr) -> Error {
    let name = file.to_string_lossy();
    Error::Held(format!(
        "the worker file {name} changed behind intake's read of it"
    ))
}

/// `artifact` returns `None` when `dir` has no entry named `name`. It
/// checks the entry's own type before a nonblocking open, so a FIFO or a
/// symlink a worker left ends the read at once.
///
/// # Errors
///
/// [`Error::Held`] for a symlink, a FIFO, a directory or a device, for a
/// failed read and for a file written during its read;
/// [`Error::Unreadable`] for a file past [`ARTIFACT_BOUND`] and for a
/// failed open.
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

const PANICKED: &str = "the run panicked at ";

/// A panic key uses this marker for message values.
const VALUE: char = '#';

/// The first line of a panic's `message`. The worker writes the whole message on one line, with each control
/// character and each backslash as Rust escapes it, so a line of it ends at an escaped newline.
fn head_line(message: &str) -> &str {
    let mut escaped = false;
    for (at, character) in message.char_indices() {
        if escaped && character == 'n' {
            return &message[..at - 1];
        }
        escaped = !escaped && character == '\\';
    }
    message
}

/// For a claim of the form `the run panicked at FILE:LINE:COLUMN:
/// MESSAGE`, the key preserves the location and normalizes only the
/// first line of `MESSAGE`.
fn sited(claim: &str) -> Cow<'_, str> {
    let located = claim.strip_prefix(PANICKED);
    let Some((at, message)) = located.and_then(|panic| panic.split_once(": ")) else {
        return claim.into();
    };
    let mut parts = at.rsplitn(3, ':');
    let number = |part: Option<&str>| {
        part.is_some_and(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    };
    let numbered = number(parts.next()) && number(parts.next());
    if !numbered || parts.next().is_none_or(str::is_empty) {
        return claim.into();
    }
    let mut key = claim[..claim.len() - message.len()].to_owned();
    let mut rest = head_line(message);
    let mut valued = None;
    while let Some(first) = rest.chars().next() {
        let word = first.is_alphanumeric();
        let end = rest.find(|next: char| next.is_alphanumeric() != word);
        let (run, behind) = rest.split_at(end.unwrap_or(rest.len()));
        rest = behind;
        match (word && run.contains(char::is_numeric), valued) {
            (true, Some(length)) => key.truncate(length),
            (true, None) => {
                key.push(VALUE);
                valued = Some(key.len());
            }
            (false, _) => {
                key.push_str(run);
                valued = valued.filter(|_| !word);
            }
        }
    }
    key.into()
}

/// Escapes reserved claim keys so a claim named [`OTHER`] stays distinct
/// from the overflow key, and one that starts as a key [`evidence`]
/// derives from a process's end or a libFuzzer file from that key. A
/// claim that starts with [`ESCAPE`] is escaped too, so it stays distinct
/// from an escaped claim.
fn claimed(claim: &str) -> String {
    let sited = sited(claim.strip_suffix('\n').unwrap_or(claim));
    let text = key(&sited);
    let reserved = [ESCAPE, "worker: ", "libfuzzer: "];
    if text == OTHER || reserved.iter().any(|prefix| text.starts_with(prefix)) {
        key(&format!("{ESCAPE}{text}")).to_owned()
    } else {
        text.to_owned()
    }
}

/// The kinds of file libFuzzer writes for an input that ends its process
/// and that have a key of their own.
const KINDS: [&str; 4] = ["timeout", "oom", "crash", "leak"];

fn kind(name: &OsStr) -> Option<usize> {
    let name = name.to_string_lossy();
    KINDS
        .iter()
        .position(|kind| name.starts_with(&format!("{kind}-")))
}

/// The one key of a failed process, the first that applies: its claim's
/// text; an input kept without a claim; the kind of file libFuzzer wrote,
/// a [`KINDS`] file before any other and a `slow-unit-` file never; a kill
/// at a bound; a kill for memory; else an end without an input. A claim
/// that reads [`OTHER`] has the key `claim: other`.
fn evidence(
    artifacts: &HeldDir,
    skipped: &BTreeSet<OsString>,
    killed: bool,
    memory: bool,
) -> Result<Evidence, Error> {
    let mut read = Vec::new();
    let [input, bundle, stated] = KEPT.map(OsStr::new);
    if !skipped.contains(bundle) {
        let captured = match artifacts.regular(bundle).map_err(held)? {
            true => artifacts.opened(bundle)?.map(|opened| opened.identity()),
            false => None,
        };
        read.push((bundle.to_owned(), captured));
    }
    let mut claim = None;
    if !skipped.contains(stated) {
        let (bytes, identity) = artifact(artifacts, stated)?.unzip();
        read.push((stated.to_owned(), identity));
        claim = bytes.filter(|claim| !claim.is_empty());
    }
    let mut kept = None;
    if !skipped.contains(input) {
        match artifacts.regular(input).map_err(held)? {
            true => kept = Some(input.to_owned()),
            false => read.push((input.to_owned(), None)),
        }
    }
    let mut written = Vec::new();
    for name in artifacts.names_within(crate::scan_bound()).map_err(held)? {
        let rank = {
            let text = name.to_string_lossy();
            if KEPT.contains(&&*text) || skipped.contains(&name) {
                continue;
            }
            let slow = usize::from(text.starts_with("slow-unit-"));
            kind(&name).unwrap_or(KINDS.len() + slow)
        };
        written.push((rank, name));
    }
    written.sort();
    let ending = written.first().filter(|(kind, _)| *kind <= KINDS.len());
    let key = match (&claim, &kept, ending) {
        (Some(claim), ..) => claimed(&String::from_utf8_lossy(claim)),
        (None, Some(_), _) => UNCLAIMED.to_owned(),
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
pub(super) fn failing(artifacts: &HeldDir, skipped: &BTreeSet<OsString>) -> Result<bool, Error> {
    let found = evidence(artifacts, skipped, false, false)?;
    Ok(found.claim.is_some() || found.input.is_some())
}

/// Prints `line`; a closed standard output leaves the finding stored.
fn printed(line: &str) {
    let _ = crate::step::last(crate::step::Step::Print, || {
        crate::output::print(|out| out.write_all(line.as_bytes()));
        Ok(())
    });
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

fn row(id: &str, record: &Value) -> Value {
    json!({
        "id": id,
        "key": record["key"],
        "build": record["build"],
        "revision": record["revision"],
        "run": record["run"],
        "directory": format!("failures/{id}"),
        "rerun": record["rerun"],
    })
}

/// The `findings.jsonl` line of the failure directory `id`, built from
/// its `record.json` at intake and at a start's repair alike.
fn line(id: &str, record: &Value) -> String {
    format!("{}\n", row(id, record))
}

type Rows = BTreeMap<String, Vec<Value>>;

fn listed(base: &HeldDir) -> Result<Rows, Error> {
    let list = base.listed(&entry("findings.jsonl"));
    let Some(list) = list.map_err(Unreadable::from)? else {
        return Ok(Rows::new());
    };
    let rows = rows(&list)?;
    list.sync().map_err(held)?;
    Ok(rows)
}

fn rows(list: &ListFile<'_>) -> Result<Rows, Error> {
    let bytes = list.read(LIST_BOUND)?;
    let mut rows = Rows::new();
    let whole = bytes.split_inclusive(|byte| *byte == b'\n');
    let whole = whole.filter_map(|line| line.strip_suffix(b"\n"));
    for row in whole.filter_map(object) {
        let id = row["id"].as_str().filter(|id| formed(id, &row));
        if let Some(id) = id.map(str::to_owned) {
            rows.entry(id).or_default().push(row);
        }
    }
    Ok(rows)
}

fn formed(name: &str, row: &Value) -> bool {
    let key = row["key"].as_str().is_some_and(|key| id(key) == name);
    let build = row["build"].as_str().and_then(Digest::parse).is_some();
    let rerun = row["rerun"].as_str();
    let rerun = rerun.is_some_and(|rerun| RERUNS.contains(&rerun));
    let placed = row["directory"] == format!("failures/{name}");
    let revision = row.get("revision").is_some_and(revised);
    key && build && rerun && placed && revision && row["run"].is_u64()
}

fn revised(revision: &Value) -> bool {
    let bounded = |text: &str| text.len() <= REVISION;
    revision.is_null() || revision.as_str().is_some_and(bounded)
}

fn object(bytes: &[u8]) -> Option<Value> {
    struct Members;
    impl<'de> serde::de::Visitor<'de> for Members {
        type Value = serde_json::Map<String, Value>;

        fn expecting(&self, text: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            text.write_str("an object that holds each member once")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut members = serde_json::Map::new();
            while let Some((name, value)) = map.next_entry::<String, Value>()? {
                if members.insert(name, value).is_some() {
                    return Err(serde::de::Error::custom("a member stands twice"));
                }
            }
            Ok(members)
        }
    }
    let mut source = serde_json::Deserializer::from_slice(bytes);
    let members = serde::Deserializer::deserialize_map(&mut source, Members).ok()?;
    source.end().ok()?;
    Some(Value::Object(members))
}

fn stands(
    base: &HeldDir,
    failures: &HeldDir,
    name: &str,
    read: &Stored,
    reader: &str,
) -> Result<(), Error> {
    let named = directory(failures, OsStr::new(name))?;
    let named = read.standing(named.as_ref())?;
    still(base, OsStr::new("failures"), failures, || {
        format!("failures gives another entry than the directory {reader} read")
    })?;
    match named {
        true => Ok(()),
        false => Err(Error::Held(format!(
            "failures/{name} changed behind the read of {reader}"
        ))),
    }
}

fn holds(rows: &Rows, id: &str, record: &Value) -> bool {
    rows.get(id)
        .is_some_and(|rows| rows.contains(&row(id, record)))
}

fn withheld(key: &str, failure: &Failure<'_>) -> String {
    let name = id(key);
    let above = failure.above.as_ref();
    let mut repeat = above.map_or_else(Vec::new, |(_, path)| path.clone());
    repeat.push(failure.name.to_string_lossy().into_owned());
    let row = json!({
        "id": name,
        "key": key,
        "directory": format!("failures/{name}"),
        "stored_input": format!("differs from {STAGED}"),
        "repeat": repeat.join("/"),
    });
    format!("{row}\n")
}

/// Makes the records under `base` agree with its failure directories:
/// cuts a last line of `findings.jsonl` a kill left without its newline,
/// appends the line of each directory that has none, once `failures/` is
/// synced as [`published`] syncs it, and gives each directory's key the
/// count 1 in `keys` when it has none.
pub(super) fn repaired(base: &HeldDir, keys: &mut BTreeMap<String, u64>) -> Result<(), Error> {
    let file = entry("findings.jsonl");
    let mut list = base.listed(&file).map_err(held)?;
    let mut listed = match list.as_mut() {
        Some(list) => {
            list.trim(LIST_BOUND).map_err(held)?;
            list.sync().map_err(held)?;
            rows(list)?
        }
        None => Rows::new(),
    };
    let within = |union: usize| match union > KEYS {
        false => Ok(()),
        true => Err(Error::Held(format!(
            "fuzz.json and failures/ hold more than the {KEYS} keys of a root; keep the \
             root as the record and start a new root with its corpus"
        ))),
    };
    within(bounded(keys.keys()))?;
    let Some(failures) = directory(base, OsStr::new("failures"))? else {
        return Ok(());
    };
    let mut stored = Vec::new();
    for found in failures.names_within(crate::scan_bound()).map_err(held)? {
        let name = found.to_string_lossy();
        if name.ends_with(".tmp") {
            continue;
        }
        let mut read = Stored::read(&failures, &name)?.ok_or_else(|| unrecorded(&name))?;
        read.record = row(&name, &read.record);
        stored.push((name.into_owned(), read));
        let read = stored.iter().map(|(_, read)| &read.key);
        within(bounded(keys.keys().chain(read)))?;
    }
    let standing = |name: &str, read: &Stored| stands(base, &failures, name, read, "the repair");
    for (name, read) in &stored {
        standing(name, read)?;
    }
    if stored.is_empty() {
        still(base, OsStr::new("failures"), &failures, || {
            "failures gives another entry than the directory the repair listed".into()
        })?;
    } else {
        failures.sync().map_err(held)?;
    }
    let mut appended = Vec::new();
    let repair = (|| -> Result<(), Error> {
        for (name, read) in stored {
            standing(&name, &read)?;
            let line = line(&name, &read.record);
            if !holds(&listed, &name, &read.record) {
                let list = match &mut list {
                    Some(list) => list,
                    vacant => {
                        let mut opened = base.list(&file).map_err(held)?;
                        opened.trim(LIST_BOUND).map_err(held)?;
                        opened.sync().map_err(held)?;
                        listed = rows(&opened)?;
                        vacant.insert(opened)
                    }
                };
                let relisted = listed.contains_key(&name) && keys.contains_key(&read.key);
                if !relisted && !holds(&listed, &name, &read.record) {
                    list.append_within(line.as_bytes(), LIST_BOUND)
                        .map_err(held)?;
                    appended.push(line);
                }
            }
            keys.entry(read.key).or_insert(1);
        }
        Ok(())
    })();
    drop(list);
    for line in &appended {
        printed(line);
    }
    repair
}

const RERUNS: [&str; 4] = ["reproduced", "unreproduced", "diverged", "not run"];

/// A SHA-256 Git object name uses 64 lowercase hexadecimal digits.
pub(super) const REVISION: usize = 64;

/// The number of distinct keys among `keys` that count against [`KEYS`]:
/// every key but [`OTHER`].
fn bounded<'a>(keys: impl Iterator<Item = &'a String>) -> usize {
    let counted: std::collections::BTreeSet<_> = keys.filter(|key| *key != OTHER).collect();
    counted.len()
}

fn unrecorded(name: &str) -> Error {
    Error::Held(format!("failures/{name}/record.json is no record"))
}

#[derive(Debug)]
struct Stored {
    dir: HeldDir,
    key: String,
    record: Value,
    file: Identity,
    input: Option<Digest>,
}

/// The member of `record.json` that holds the SHA-256 of the `input`
/// intake staged.
const STAGED: &str = "input_sha256";

impl Stored {
    fn read(failures: &HeldDir, name: &str) -> Result<Option<Self>, Error> {
        let Some(dir) = directory(failures, OsStr::new(name))? else {
            return Ok(None);
        };
        let file = OsStr::new("record.json");
        let mut opened = dir.opened(file)?.ok_or_else(|| unrecorded(name))?;
        if opened.len() > LIST_BOUND {
            return Err(Unreadable::Oversize.into());
        }
        let bytes = whole(&mut opened).map_err(held)?;
        let read = opened.identity();
        let behind = dir.opened(file)?.map(|opened| opened.identity());
        if bytes.len() as u64 != opened.len() || behind != Some(read) {
            return Err(Error::Held(format!(
                "failures/{name}/record.json changed during its read"
            )));
        }
        let record = object(&bytes).ok_or_else(|| unrecorded(name))?;
        let stored = record["key"].as_str();
        let stored = stored.filter(|stored| id(stored) == *name && key(stored) == *stored);
        let build = record["build"].as_str().and_then(Digest::parse);
        let rerun = record["rerun"].as_str();
        let rerun = rerun.filter(|rerun| RERUNS.contains(rerun));
        let revision = record.get("revision").is_none_or(revised);
        let texts = |member: &str| {
            let words = record[member].as_array();
            words.is_some_and(|words| words.iter().all(Value::is_string))
        };
        let whole = build.is_some() && rerun.is_some() && revision && record["run"].is_u64();
        let whole = whole && texts("worker") && texts("rerun_arguments");
        let input = match record.get(STAGED) {
            None => None,
            Some(digest) => {
                let digest = digest.as_str().and_then(Digest::parse);
                Some(digest.ok_or_else(|| unrecorded(name))?)
            }
        };
        let key = stored.filter(|_| whole).ok_or_else(|| unrecorded(name))?;
        let key = key.to_owned();
        Ok(Some(Self {
            dir,
            key,
            record,
            file: read,
            input,
        }))
    }

    fn standing(&self, named: Option<&HeldDir>) -> Result<bool, Error> {
        let Some(named) = named else {
            return Ok(false);
        };
        if named.identity().map_err(held)? != self.dir.identity().map_err(held)? {
            return Ok(false);
        }
        let file = self.dir.opened(OsStr::new("record.json"))?;
        Ok(file.map(|file| file.identity()) == Some(self.file))
    }

    /// `replays` returns whether the stored `input` matches the record.
    /// For a record with the [`STAGED`] member, `input` is a regular file
    /// within [`ARTIFACT_BOUND`] whose bytes have that digest. For a
    /// record without the member, the rerun is `not run` or `input` is a
    /// regular file that opens.
    ///
    /// # Errors
    ///
    /// `replays` returns [`Error::Held`] for a record without the member
    /// whose rerun ran and whose `input` is absent or another kind of
    /// file. `replays` propagates other open errors and maps read errors
    /// through [`held`].
    fn replays(&self) -> Result<bool, Error> {
        let name = OsStr::new("input");
        if self.input.is_none() && self.record["rerun"] == "not run" {
            return Ok(true);
        }
        let regular = || match self.dir.regular(name) {
            Err(error) if error.kind() == io::ErrorKind::InvalidData => Ok(false),
            regular => regular.map_err(held),
        };
        let Some(staged) = self.input else {
            if regular()? && self.dir.opened(name)?.is_some() {
                return Ok(true);
            }
            return Err(Error::Held(format!(
                "failures/{}/input is no regular file that opens, and the record's rerun ran \
                 on it",
                id(&self.key)
            )));
        };
        if !regular()? {
            return Ok(false);
        }
        let at_input = |error: Error| error.about(format_args!("failures/{}/input", id(&self.key)));
        let copy = match copied(&self.dir, name, None, staged) {
            Err(_) if !regular()? => return Ok(false),
            copy => copy.map_err(at_input)?,
        };
        let Copied::Same(input) = copy else {
            return Ok(false);
        };
        let synced = input.sync().and_then(|()| self.dir.sync());
        synced.map_err(|error| at_input(held(error)))?;
        Ok(true)
    }
}

fn named(base: &HeldDir, key: &str) -> Result<Option<HeldDir>, Error> {
    let Some(failures) = directory(base, OsStr::new("failures"))? else {
        return Ok(None);
    };
    directory(&failures, OsStr::new(&id(key)))
}

fn stored(base: &HeldDir, key: &str) -> Result<Option<Stored>, Error> {
    let Some(failures) = directory(base, OsStr::new("failures"))? else {
        return Ok(None);
    };
    Stored::read(&failures, &id(key))
}

/// Whether `filed`, the control's failure under `base`, is a complete
/// violation of the `planted` target, reproduced by its rerun and stored
/// with directory and line. The key holds the terminal's class and event
/// masks.
/// A caught control shows that a failure of the planted target reaches
/// its line through intake.
pub(super) fn caught(base: &HeldDir, filed: &Filed) -> Result<bool, Error> {
    if !filed.key.starts_with("planted: complete violation") || filed.rerun != Some("reproduced") {
        return Ok(false);
    }
    let name = id(&filed.key);
    let Some(failures) = directory(base, OsStr::new("failures"))? else {
        return Ok(false);
    };
    let Some(stored) = Stored::read(&failures, &name)? else {
        return Ok(false);
    };
    if stored.record["rerun"].as_str() != filed.rerun {
        return Err(Error::Held(format!(
            "failures/{name}/record.json holds another rerun than the control's filing"
        )));
    }
    if !holds(&listed(base)?, &name, &stored.record) {
        return Ok(false);
    }
    if !stored.replays()? {
        return Err(Error::Held(format!(
            "failures/{name}/input holds other bytes than the control's filing staged"
        )));
    }
    if stored.input.is_none() {
        return Err(Error::Held(format!(
            "failures/{name}/record.json names no {STAGED} for the input the control's rerun ran on"
        )));
    }
    stands(base, &failures, &name, &stored, "the control's judgment").map(|()| true)
}

const ASIDE: &str = "corpus.intake";

const MERGED: &str = "new";

struct Aside {
    corpus: Arc<HeldDir>,
    name: OsString,
    kept: Arc<HeldDir>,
    entry: OsString,
    slot: HeldDir,
    length: u64,
    digest: Digest,
}

impl Aside {
    fn settled(&self, fresh: impl FnMut() -> OsString) -> Result<(), Error> {
        let left = match copied(&self.slot, &self.name, Some(self.length), self.digest)? {
            Copied::Vacant => Ok(()),
            Copied::Same(_) => self.slot.unlink(&self.name),
            Copied::Other => {
                let own = self.entry.to_string_lossy();
                let own = OsStr::new(own.split('.').next().unwrap_or_default());
                given(&self.slot, &self.name, &self.corpus, own, fresh)
            }
        };
        left.map_err(held)?;
        vacated(&self.kept, &self.entry, &self.slot)
    }
}

enum Copied {
    Vacant,
    Same(Opened),
    Other,
}

fn copied(
    slot: &HeldDir,
    name: &OsStr,
    length: Option<u64>,
    digest: Digest,
) -> Result<Copied, Error> {
    let Some(mut opened) = slot.opened(name)? else {
        return Ok(Copied::Vacant);
    };
    if opened.len() != length.unwrap_or(opened.len()) || opened.len() > ARTIFACT_BOUND {
        return Ok(Copied::Other);
    }
    let bound = opened.len().saturating_add(1);
    let same = Digest::read(io::Read::take(&mut opened, bound)).map_err(held)? == digest;
    Ok(
        match slot.opened(name)?.map(|standing| standing.identity()) {
            None => Copied::Vacant,
            Some(standing) if same && standing == opened.identity() => Copied::Same(opened),
            Some(_) => Copied::Other,
        },
    )
}

enum Mark {
    Plain,
    Merged,
    Filed(Digest),
}

fn marked(entry: &OsStr) -> Option<Mark> {
    let text = entry.to_str()?;
    let (stem, mark) = match text.split_once('.') {
        Some((stem, mark)) => (stem, Some(mark)),
        None => (text, None),
    };
    let canonical = |number: &str| number.parse::<u64>().is_ok_and(|n| n.to_string() == number);
    let (run, slot) = stem.strip_prefix("intake-")?.split_once('-')?;
    if !canonical(run) || !canonical(slot) {
        return None;
    }
    match mark {
        None => Some(Mark::Plain),
        Some(MERGED) => Some(Mark::Merged),
        Some(mark) => Digest::parse(mark.strip_prefix("filed-")?).map(Mark::Filed),
    }
}

fn slotted(dir: &HeldDir, entry: &OsStr, slot: &HeldDir) -> Result<(), Error> {
    still(dir, entry, slot, || {
        let entry = entry.to_string_lossy();
        format!("{ASIDE}/{entry} gives another entry than the directory intake made there")
    })
}

fn vacated(dir: &HeldDir, entry: &OsStr, slot: &HeldDir) -> Result<(), Error> {
    slotted(dir, entry, slot)?;
    dir.rmdir(entry).map_err(held)
}

const VACANT: usize = 1 << 16;

const COPIES: usize = 256;

fn given(
    slot: &HeldDir,
    name: &OsStr,
    corpus: &HeldDir,
    own: &OsStr,
    mut fresh: impl FnMut() -> OsString,
) -> io::Result<()> {
    let mut to = name.to_owned();
    let mut own = Some(own).filter(|own| *own != name);
    for _ in 0..VACANT {
        match slot.moved_to(name, corpus, &to) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                to = own.take().map_or_else(&mut fresh, OsStr::to_owned);
            }
            moved => return moved,
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

fn fresh(session: u64, taken: &mut u64) -> OsString {
    let number = *taken;
    *taken = number.saturating_add(1);
    OsString::from(format!("intake-{session}-{number}"))
}

#[derive(Default)]
pub(super) struct Discards {
    aside: Vec<Aside>,
    taken: u64,
}

struct Hold<'a> {
    base: &'a HeldDir,
    /// `dir` caches the open handle to [`ASIDE`] under `base`.
    dir: Option<Arc<HeldDir>>,
    session: u64,
    discards: &'a mut Discards,
}

impl<'a> Hold<'a> {
    fn under(base: &'a HeldDir, session: u64, discards: &'a mut Discards) -> Self {
        Self {
            base,
            dir: None,
            session,
            discards,
        }
    }

    /// `dir` creates [`ASIDE`] under `base` if absent.
    fn dir(&mut self) -> Result<Arc<HeldDir>, Error> {
        if let Some(dir) = &self.dir {
            return Ok(Arc::clone(dir));
        }
        let dir = Arc::new(made(self.base, ASIDE)?);
        self.dir = Some(Arc::clone(&dir));
        Ok(dir)
    }

    fn restored(&mut self, corpus: &HeldDir) -> Result<(), Error> {
        let Some(dir) = directory(self.base, OsStr::new(ASIDE))? else {
            return Ok(());
        };
        let mut budget = crate::scan_bound();
        let entries = dir.names_within(budget).map_err(held)?;
        budget = budget.saturating_sub(entries.len());
        let aside = &self.discards.aside;
        let recorded = |entry: &OsString| aside.iter().any(|aside| aside.entry == *entry);
        let mut live = None;
        for entry in entries.iter().filter(|entry| !recorded(entry)) {
            match dir.subdirectory(entry) {
                Ok(Some(slot)) => {
                    let held_slots = match &live {
                        Some(live) => live,
                        None => {
                            let slots = aside.iter().map(|aside| aside.slot.identity());
                            live.insert(slots.collect::<io::Result<Vec<_>>>().map_err(held)?)
                        }
                    };
                    let opened = slot.identity().map_err(held)?;
                    if let Some(at) = held_slots.iter().position(|live| *live == opened) {
                        let (entry, live) =
                            (entry.to_string_lossy(), aside[at].entry.to_string_lossy());
                        return Err(Error::Held(format!(
                            "{ASIDE}/{entry} gives the directory this run holds as {live}"
                        )));
                    }
                    let mark = marked(entry).unwrap_or(Mark::Plain);
                    let names = slot.names_within(budget).map_err(held)?;
                    budget = budget.saturating_sub(names.len());
                    for name in names {
                        let within = |error: Error| {
                            let (entry, name) = (entry.to_string_lossy(), name.to_string_lossy());
                            error.about(format_args!("{ASIDE}/{entry}/{name}"))
                        };
                        let unlinked = match &mark {
                            Mark::Filed(digest) => {
                                match copied(&slot, &name, None, *digest).map_err(within)? {
                                    Copied::Vacant => continue,
                                    copy => matches!(copy, Copied::Same(_)),
                                }
                            }
                            Mark::Plain | Mark::Merged => {
                                let opened = slot.opened(&name);
                                match opened.map_err(|error| within(error.into()))? {
                                    None => continue,
                                    Some(_) => matches!(mark, Mark::Merged),
                                }
                            }
                        };
                        match unlinked {
                            true => slot.unlink(&name).map_err(held)?,
                            false => returned(&slot, &name, corpus)?,
                        }
                    }
                    vacated(&dir, entry, &slot)?;
                }
                Ok(None) => {}
                Err(error) if error.kind() == io::ErrorKind::NotADirectory => {
                    let special = |error: io::Error| {
                        let entry = entry.to_string_lossy();
                        Error::Held(format!(
                            "{ASIDE}/{entry} is no regular file and no directory: {error}"
                        ))
                    };
                    if dir.regular(entry).map_err(special)? {
                        returned(&dir, entry, corpus)?;
                    }
                }
                Err(error) => return Err(unopened(entry, error)),
            }
        }
        self.dir = Some(Arc::new(dir));
        Ok(())
    }

    fn slot(&mut self, dir: &HeldDir, merged: bool) -> Result<(OsString, HeldDir), Error> {
        for _ in 0..VACANT {
            let mut entry = fresh(self.session, &mut self.discards.taken);
            if merged {
                entry.push(format!(".{MERGED}"));
            }
            let named = entry.to_str().and_then(Name::new);
            let named = named.ok_or_else(|| held(io::ErrorKind::InvalidInput.into()))?;
            match dir.make_dir(&named) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                made => return made.map(|slot| (entry, slot)).map_err(held),
            }
        }
        Err(held(io::ErrorKind::AlreadyExists.into()))
    }
}

pub(super) fn restored(base: &HeldDir) -> Result<(), Error> {
    let Some(corpus) = directory(base, OsStr::new("corpus"))? else {
        return Ok(());
    };
    Hold::under(base, 0, &mut Discards::default()).restored(&corpus)
}

fn returned(from: &HeldDir, name: &OsStr, corpus: &HeldDir) -> Result<(), Error> {
    match from.moved_to(name, corpus, name) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let name = name.to_string_lossy();
            Err(Error::Held(format!(
                "{ASIDE} holds the entry {name} an interrupted discard left, and the corpus \
                 holds an entry {name}; both stay"
            )))
        }
        moved => moved.map_err(held),
    }
}

/// Moves into `hold` each file of `corpus/` and `corpus.new/` under `base` whose
/// contents match the failing input `bytes`, then removes `owned` in its
/// order. A
/// file of other bytes stays: it is another input's, or no failure's. A
/// corpus file a running worker removed meanwhile and an absent corpus
/// directory: `discarded` skips those entries.
fn discarded(
    base: &HeldDir,
    failure: &Failure<'_>,
    owned: &[(OsString, Option<Identity>)],
    bytes: Option<&[u8]>,
    hold: &mut Hold<'_>,
) -> Result<(), Error> {
    failure.standing()?;
    let corpus = directory(base, OsStr::new("corpus"))?.map(Arc::new);
    if let Some(corpus) = &corpus {
        hold.restored(corpus)?;
    }
    if let Some(bytes) = bytes {
        let merged = directory(base, OsStr::new("corpus.new"))?.map(Arc::new);
        for (corpus, merged) in [(corpus, false), (merged, true)] {
            let Some(corpus) = corpus else {
                continue;
            };
            let mut entries = corpus.names().map_err(held)?;
            entries.sort_unstable();
            for name in &entries {
                taken(&corpus, name, bytes, merged, hold)?;
            }
        }
    }
    failure.standing()?;
    let mut unlinked = Vec::new();
    for (file, read) in owned {
        unlinked.extend(removed(&failure.artifacts, file, *read, &unlinked)?);
    }
    Ok(())
}

fn removed(
    artifacts: &HeldDir,
    file: &OsStr,
    read: Option<Identity>,
    unlinked: &[(Identity, Identity)],
) -> Result<Option<(Identity, Identity)>, Error> {
    let Some(read) = read else {
        return Ok(None);
    };
    let opened = artifacts
        .opened(file)
        .map_err(|error| unread(file, &error))?;
    let Some(opened) = opened else {
        return Ok(None);
    };
    let standing = opened.identity();
    // Unlinking a hard link updates the shared inode's status-change time,
    // so the comparison permits a status-change time mismatch when this
    // pass has unlinked another link to the same inode.
    let sibling = |(gone, left): &(Identity, Identity)| gone.relinked(&read) && *left == standing;
    if standing != read && !(standing.relinked(&read) && unlinked.iter().any(sibling)) {
        return Ok(None);
    }
    artifacts.unlink(file).map_err(held)?;
    Ok(Some((read, opened.current().map_err(held)?)))
}

fn taken(
    corpus: &Arc<HeldDir>,
    name: &OsStr,
    bytes: &[u8],
    merged: bool,
    hold: &mut Hold<'_>,
) -> Result<(), Error> {
    let length = bytes.len() as u64;
    let sized = corpus.opened(name)?;
    let Some(sized) = sized.filter(|opened| opened.len() == length) else {
        return Ok(());
    };
    if hold.discards.aside.len() >= COPIES {
        let copy = same(corpus, name, Some(bytes))?;
        let standing = corpus.opened(name)?.map(|opened| opened.identity());
        let name = name.to_string_lossy();
        return match (copy, standing) {
            (_, None) => Ok(()),
            (false, Some(standing)) if standing == sized.identity() => Ok(()),
            (false, Some(_)) => Err(Error::Held(format!(
                "the corpus entry {name} changed during its comparison with {COPIES} copies held"
            ))),
            (true, Some(_)) => Err(Error::Held(format!(
                "{ASIDE} holds {COPIES} corpus copies, the most a run holds at once; the next \
                 start files what this intake left"
            ))),
        };
    }
    drop(sized);
    let dir = hold.dir()?;
    let (mut entry, slot) = hold.slot(&dir, merged)?;
    match corpus.moved_to(name, &slot, name) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return vacated(&dir, &entry, &slot);
        }
        moving => moving.map_err(held)?,
    }
    let compared = same(&slot, name, Some(bytes));
    if matches!(compared, Ok(true)) {
        let digest = Digest::of(bytes);
        let mut marking = Ok(());
        if !merged {
            let marked = format!("{}.filed-{digest}", entry.to_string_lossy());
            let names = [entry.to_str(), Some(&*marked)].map(|name| name.and_then(Name::new));
            let renamed = slotted(&dir, &entry, &slot).and_then(|()| match names {
                [Some(from), Some(to)] => dir.moved(&from, &to).map_err(held),
                _ => Err(held(io::ErrorKind::InvalidInput.into())),
            });
            if renamed.is_ok() {
                entry = marked.into();
            }
            let marked = renamed.and_then(|()| slotted(&dir, &entry, &slot));
            marking = marked.and_then(|()| dir.sync().map_err(held));
        }
        hold.discards.aside.push(Aside {
            corpus: Arc::clone(corpus),
            name: name.to_owned(),
            kept: dir,
            entry,
            slot,
            length,
            digest,
        });
        return marking;
    }
    let vacant = || fresh(hold.session, &mut hold.discards.taken);
    let back = given(&slot, name, corpus, &entry, vacant)
        .map_err(held)
        .and_then(|()| vacated(&dir, &entry, &slot));
    match (compared, back) {
        (Ok(_), back) => back,
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(back)) => Err(Error::Held(format!(
            "{error}; the corpus entry stays in {ASIDE}, since its move back failed: {back}"
        ))),
    }
}

/// `owned` selects the worker's files for the failing input in
/// [`Evidence::files`] order: its kept files, its input, and each file of
/// `artifacts` whose contents equal `bytes`. Where the input is a file of
/// one of the [`KINDS`], a file of another kind stays for its own filing:
/// the same bytes failed a second way.
fn owned(
    artifacts: &HeldDir,
    found: &Evidence,
    bytes: Option<&[u8]>,
) -> Result<Vec<(OsString, Option<Identity>)>, Error> {
    let filed = found.input.as_deref().and_then(kind);
    let mut owned = Vec::new();
    for file in &found.files {
        let kept = KEPT.iter().any(|kept| file.as_os_str() == OsStr::new(kept));
        let other = filed.is_some() && kind(file).is_some_and(|kind| Some(kind) != filed);
        if kept || found.input.as_ref() == Some(file) {
            owned.push((file.clone(), None));
        } else if other {
            continue;
        } else if let Some(identity) = matched(artifacts, file, bytes)? {
            owned.push((file.clone(), Some(identity)));
        }
    }
    Ok(owned)
}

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
/// rename of the key's directory is synced to `failures/` and
/// `failures/ID` under the base names the staged directory after the
/// sync. A failed append leaves the boolean `true`. The `Result` holds
/// the line on success.
/// The sync precedes the append, so
/// any line that survives a power loss names a durable directory entry.
fn published(
    base: &HeldDir,
    staged: &HeldDir,
    key: &str,
    record: &Value,
    relisted: bool,
) -> (Renamed, Result<Option<String>, Error>) {
    let id = id(key);
    let mut reached = Renamed::Unmoved;
    let mut renamed = || {
        let stage = format!("{id}.tmp");
        let failures = entered(base, OsStr::new("failures"))?;
        still(&failures, OsStr::new(&stage), staged, || {
            format!("failures/{stage} gives another entry than the directory the run holds")
        })?;
        failures.moved(&entry(&stage), &entry(&id)).map_err(held)?;
        reached = Renamed::Moved;
        let named = || {
            still(&failures, OsStr::new(&id), staged, || {
                format!("failures/{id} gives another entry than the directory intake staged")
            })
        };
        named()?;
        failures.sync().map_err(held)?;
        still(base, OsStr::new("failures"), &failures, || {
            "failures gives another entry than the directory the publication synced".into()
        })?;
        named()?;
        reached = Renamed::Synced;
        Ok(())
    };
    if let Err(error) = renamed() {
        return (reached, Err(error));
    }
    let line = line(&id, record);
    let appended = || {
        let mut list = base.list(&entry("findings.jsonl")).map_err(held)?;
        list.trim(LIST_BOUND).map_err(held)?;
        if relisted && rows(&list)?.contains_key(&id) {
            list.sync().map_err(held)?;
            return Ok(None);
        }
        list.append_within(line.as_bytes(), LIST_BOUND)
            .map_err(held)?;
        Ok(Some(line))
    };
    (Renamed::Synced, appended())
}

/// How far a publication's rename went: `Moved` once the staged
/// directory has the name `failures/ID`, and `Synced` once `failures/` is
/// synced and that name gives the staged directory beneath the base.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Renamed {
    Unmoved,
    Moved,
    Synced,
}

struct First<'a> {
    key: &'a str,
    claimed: bool,
    bundle: Option<Digest>,
}

fn unchanged(staged: &HeldDir, written: &[(&str, Option<Digest>)]) -> Result<(), Error> {
    for (name, digest) in written {
        let standing = artifact(staged, OsStr::new(name))?;
        if standing.map(|(bytes, _)| Digest::of(&bytes)) != *digest {
            return Err(Error::Held(format!(
                "the staged file {name} changed during its rerun"
            )));
        }
    }
    Ok(())
}

/// A key's staged directory and the names that reach it.
struct Stage<'a> {
    base: &'a HeldDir,
    /// `ID.tmp`, the directory's name under the base's `failures/`.
    name: &'a str,
    dir: &'a HeldDir,
    /// `base.path/failures/ID.tmp`, the path to the directory held by
    /// `dir`.
    at: &'a Path,
    artifacts: &'a NewDir,
}

/// An intake's entry in [`super::Filing::storing`]. Its drop takes the
/// record lock, removes the entry from `storing`, inserts the entry in
/// [`super::Filing::refused`] and wakes the waiting intakes.
/// [`Reserved::release`] releases the
/// reservation under the record lock the intake already holds, and the
/// drop then leaves `storing` and `refused` as they are.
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
        filing.refused.insert(entry);
        self.session.stored.notify_all();
    }
}

#[derive(Debug)]
enum Admitted {
    /// The `record.json` in the key's directory under the base is a whole
    /// record of the key: the failure is a repeat.
    Known(String, Stored),
    /// The key is new, and [`Filing::storing`] now holds it for this intake.
    Reserved(String),
    /// Another intake stages `key`, or pending reservations fill the
    /// remaining root slots.
    Staged,
    /// The caller's reading no longer matches `failures/ID`.
    Unread,
}

type Reading = Result<Option<Stored>, Error>;

/// `Seen` holds the readings an intake takes before it locks the record:
/// the stored failure of its key and, if that name is vacant at the fuzz
/// root, the stored failure of [`OTHER`].
struct Seen {
    own: Reading,
    other: Reading,
}

impl Seen {
    fn read(base: &HeldDir, key: &str, rooted: bool) -> Self {
        let own = stored(base, key);
        let other = match &own {
            Ok(None) if rooted => stored(base, OTHER),
            _ => Ok(None),
        };
        Self { own, other }
    }
}

impl Filing {
    /// `looked` resolves `failures/ID` of `key` under `base` once. It
    /// returns `read` if that name matches `read`: the same directory and
    /// record file, or no entry. It returns `None` for a mismatch.
    ///
    /// # Errors
    ///
    /// `looked` returns [`Error::Held`] if a directory stands at the name
    /// of a key whose `(base.path, key)` pair appears in
    /// [`Filing::refused`].
    fn looked(&self, base: &Base<'_>, key: &str, read: Reading) -> Result<Option<Reading>, Error> {
        let named = named(base.dir, key)?;
        if named.is_some()
            && self
                .refused
                .contains(&(base.path.to_owned(), key.to_owned()))
        {
            return Err(Error::Held(format!(
                "this run did not publish failures/{}: its staging or its publication \
                 ended with an error, and an entry stands at that name",
                id(key)
            )));
        }
        let standing = match (&read, &named) {
            (Ok(Some(stored)), named) => stored.standing(named.as_ref())?,
            (Ok(None), named) => named.is_none(),
            (Err(_), _) => true,
        };
        Ok(standing.then_some(read))
    }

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
        seen: Seen,
        fault: &mut Option<Error>,
    ) -> Result<Admitted, Error> {
        let entry = |key: &str| (base.path.to_owned(), key.to_owned());
        if self.storing.contains(&entry(key)) {
            return Ok(Admitted::Staged);
        }
        let Some(own) = self.looked(base, key, seen.own)? else {
            return Ok(Admitted::Unread);
        };
        let (key, stored) = match own? {
            Some(stored) => (key, Some(stored)),
            None if !rooted || self.record.keys.contains_key(key) || self.charged.contains(key) => {
                (key, None)
            }
            None => {
                let keys = &self.record.keys;
                let counted = bounded(keys.keys().chain(&self.charged));
                let staging = self.storing.iter().filter(|(at, staged)| {
                    let held = keys.contains_key(staged) || self.charged.contains(staged);
                    at == base.path && staged != OTHER && !held
                });
                if counted < KEYS && counted.saturating_add(staging.count()) >= KEYS {
                    return Ok(Admitted::Staged);
                }
                if counted < KEYS {
                    (key, None)
                } else if self.storing.contains(&entry(OTHER)) {
                    return Ok(Admitted::Staged);
                } else {
                    let Some(other) = self.looked(base, OTHER, seen.other)? else {
                        return Ok(Admitted::Unread);
                    };
                    (OTHER, other?)
                }
            }
        };
        if let Some(stored) = stored {
            return Ok(Admitted::Known(key.to_owned(), stored));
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
    /// count, except where [`Stored::replays`] returns `false`: the count
    /// and the repeat's files then stay. A new key is rerun in `pen` when
    /// one is given and an input exists, then stored. A new key past
    /// [`KEYS`] keys is filed under [`OTHER`]: the first is stored as a
    /// new key is and stops the run,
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
        let mut found = evidence(
            &failure.artifacts,
            &failure.skipped.borrow(),
            failure.killed,
            failure.memory,
        )?;
        if let Some(input) = found.input.clone() {
            let vanished = || held(io::ErrorKind::NotFound.into());
            let (bytes, identity) = artifact(&failure.artifacts, &input)?.ok_or_else(vanished)?;
            found.bytes = Some(bytes);
            found.capture(&input, Some(identity));
        }
        found.standing(&failure.artifacts)?;
        let compared = owned(&failure.artifacts, &found, found.bytes.as_deref());
        let (owned, mut fault) = match compared {
            Ok(owned) => (owned, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        for (file, matched) in owned.iter().filter(|(_, matched)| matched.is_some()) {
            found.capture(file, *matched);
        }
        found.placed(failure, &owned)?;
        let rooted = base.path == self.plan.root;
        let entry = |key: &str| (base.path.to_owned(), key.to_owned());
        // `reserved` is declared before the lock guard `filing`, so on
        // every path out of this function the guard is dropped first and
        // the drop of `reserved` can take the lock.
        let mut reserved = None;
        let mut reads = 0;
        let (mut filing, key, stored) = loop {
            let seen = Seen::read(base.dir, &found.key, rooted);
            let mut filing = self.filing.lock().expect("no thread panics holding it");
            match filing.admitted(base, rooted, &found.key, seen, &mut fault)? {
                Admitted::Known(key, stored) => break (filing, key, Some(stored)),
                Admitted::Reserved(key) => {
                    reserved = Some(Reserved {
                        session: self,
                        entry: Some(entry(&key)),
                    });
                    break (filing, key, None);
                }
                Admitted::Staged => {
                    let woken = self.stored.wait(filing);
                    drop(woken.expect("no thread panics holding it"));
                }
                // Either the intake key or `OTHER` can change between
                // `Seen::read` and acquisition of `self.filing`.
                Admitted::Unread if reads < 2 => reads += 1,
                Admitted::Unread => {
                    return Err(Error::Held(format!(
                        "failures/{} or the overflow key's directory changed behind each \
                         of three readings",
                        id(&found.key)
                    )));
                }
            }
        };
        let repeat = reserved.is_none();
        if let Some(fault) = fault.filter(|_| !(repeat && key == OTHER)) {
            return Err(fault);
        }
        found.standing(&failure.artifacts)?;
        failure.standing()?;
        let stale = match stored.as_ref().filter(|_| key != OTHER) {
            Some(stored) => !stored.replays()?,
            None => false,
        };
        let mut line = None;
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
            let relisted = rooted && filing.record.keys.contains_key(&key);
            let (renamed, published) = published(base.dir, &staged, &key, &record, relisted);
            let synced = renamed == Renamed::Synced;
            if let Some(reserved) = reserved.as_mut() {
                reserved.release(&mut filing);
            }
            let stands =
                synced || standing_under(base.dir, &["failures", &id(&key)], &staged).is_ok();
            if stands {
                filing.refused.remove(&entry(&key));
            } else {
                filing.refused.insert(entry(&key));
            }
            let published = match published {
                Ok(line) => line,
                Err(error) => {
                    // Once a root directory's rename is synced, the key
                    // counts toward the bound even if publication returns
                    // an error.
                    if synced && rooted {
                        filing.record.keys.entry(key).or_insert(1);
                    } else if renamed == Renamed::Moved && rooted {
                        filing.charged.insert(key);
                    }
                    return Err(error);
                }
            };
            line = published.filter(|_| rooted);
            Some(rerun)
        };
        let counted = (|| -> Result<(), Error> {
            if !rooted || stale {
                return Ok(());
            }
            let charged = filing.charged.contains(&key);
            let keys = &mut filing.record.keys;
            // For a repeat missing from `keys`, syncing `failures/` makes
            // the directory entry durable.
            if let Some(stored) = &stored {
                let failures = entered(base.dir, OsStr::new("failures"))?;
                let name = id(&key);
                let standing = || stands(base.dir, &failures, &name, stored, "the repeat");
                standing()?;
                if charged || !keys.contains_key(&key) {
                    failures.sync().map_err(held)?;
                    standing()?;
                }
            }
            let count = keys.entry(key.clone()).or_insert(u64::from(repeat));
            *count = count.saturating_add(1);
            store(base.dir, &filing.record).map_err(held)
        })();
        drop(filing);
        drop(reserved);
        if let Some(line) = line {
            printed(&line);
        }
        counted?;
        if key == OTHER {
            let _ = self.stop.set("key table full");
        }
        let overflow = repeat && key == OTHER;
        let mut owned: Vec<_> = owned
            .into_iter()
            .map(|(file, copy)| {
                let identity = copy.or(found.captured(&file));
                (file, identity)
            })
            .collect();
        if stale {
            failure.artifacts.sync_filesystem().map_err(held)?;
            owned.retain(|(_, read)| read.is_some());
            stood(&failure.artifacts, &owned)?;
            let kept = owned.drain(..);
            failure
                .skipped
                .borrow_mut()
                .extend(kept.map(|(file, _)| file));
        }
        if stale && rooted {
            printed(&withheld(&key, failure));
        }
        if !overflow {
            let discarding = self.discarding.lock();
            let mut discarding = discarding.unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut hold = Hold::under(base.dir, self.number, &mut discarding);
            let input = found.bytes.as_deref();
            discarded(base.dir, failure, &owned, input, &mut hold)?;
        }
        // With a pen and an input, a stop alone leaves a rerun `not run`.
        let cut = rerun == Some("not run") && pen.is_some() && found.input.is_some();
        let kept = overflow || stale;
        Ok(Filed {
            key,
            rerun,
            cut,
            kept,
        })
    }

    pub(super) fn settled(&self) -> Result<(), Error> {
        let discarding = self.discarding.lock();
        let mut discarding = discarding.unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut failed = None;
        let Discards { aside, taken } = &mut *discarding;
        aside.retain(|aside| match aside.settled(|| fresh(self.number, taken)) {
            Ok(()) => false,
            Err(error) => {
                failed.get_or_insert(error);
                true
            }
        });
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
        let bundle = found.bundle(&failure.artifacts)?;
        found.standing(&failure.artifacts)?;
        let failures = made(base.dir, "failures")?;
        let staged = failures
            .remove_tree(&stage)
            .and_then(|()| failures.make_dir(&stage))
            .map_err(held)?;
        let artifacts = staged.new_dir(&entry("rerun")).map_err(held)?;
        let claim = found.claim.take();
        let mut written = Vec::new();
        for (bytes, name) in [
            (found.bytes.as_deref(), "input"),
            (bundle.as_deref(), "bundle"),
            (claim.as_deref(), "claim"),
        ] {
            if let Some(bytes) = bytes {
                staged.replace(&entry(name), bytes).map_err(held)?;
            }
            written.push((name, bytes.map(Digest::of)));
        }
        let first = First {
            key: &found.key,
            claimed: claim.is_some(),
            bundle: bundle.as_deref().map(semantic),
        };
        drop((bundle, claim));
        let rerun = match pen.filter(|_| found.input.is_some()) {
            Some((pen, slot)) => {
                let stage = Stage {
                    base: base.dir,
                    name: stage.as_str(),
                    dir: &staged,
                    at: &at,
                    artifacts: &artifacts,
                };
                let rerun = self.rerun(failure.target, &stage, &first, pen, slot)?;
                unchanged(&staged, &written)?;
                staged.sync_filesystem().map_err(held)?;
                rerun
            }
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
        if let Some((_, Some(input))) = written.iter().find(|(name, _)| *name == "input") {
            record[STAGED] = json!(input.to_string());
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
        stage: &Stage<'_>,
        first: &First<'_>,
        pen: &Arc<Pen>,
        slot: &Slot,
    ) -> Result<&'static str, Error> {
        let (staged, at) = (stage.dir, stage.at);
        let job = Job {
            arguments: form(target, &at.join("rerun"), [at.join("input").into()]),
            log: at.join("rerun.stderr"),
            beside: staged,
            artifacts: stage.artifacts,
            limit: Instant::now() + RERUN,
        };
        let Some((ended, _)) = self.waited(pen, &job, slot)? else {
            return Ok("not run");
        };
        standing_under(stage.base, &["failures", stage.name], staged)?;
        let artifacts = handed(staged, OsStr::new("rerun"), &job)?;
        if ended.stopped {
            return Ok("not run");
        }
        if !ended.failed() {
            return Ok("unreproduced");
        }
        let mut again = evidence(
            &artifacts,
            &BTreeSet::new(),
            ended.killed.is_some(),
            ended.out_of_memory,
        )?;
        let unclaimed = again.claim.take().is_none();
        let same = if !first.claimed || again.key != first.key {
            !first.claimed && unclaimed
        } else {
            let second = again.bundle(&artifacts)?.map(|bytes| semantic(&bytes));
            match (first.bundle, second) {
                (Some(first), Some(second)) => first == second,
                _ => true,
            }
        };
        again.standing(&artifacts)?;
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
        let refused = |name: &str| last.refused.iter().any(|refused| refused == name);
        let number = last.run.to_string();
        if refused(&number) {
            return Ok(());
        }
        let Some(run) = self.run_dir(last.run)? else {
            return Ok(());
        };
        let same = last.build == self.worker.build;
        let origin = Origin {
            run: last.run,
            build: &last.build,
            provenance: same.then_some(&self.worker.provenance),
        };
        let directories = artifact_directories(&run, &number, |name| !refused(name))?;
        for (name, listed) in directories {
            let failure = Failure::new("campaign", &[], &run, &name)?;
            if failure.artifacts.identity().map_err(held)? != listed {
                let name = name.to_string_lossy();
                return Err(Error::Held(format!(
                    "runs/{number}/{name} gives another directory than the one the start listed"
                )));
            }
            let failure = failure.under(self.root, &["runs", &number]);
            self.drained(&origin, &failure, pen.filter(|_| same))?;
        }
        standing_under(self.root, &["runs", &number], &run)?;
        Ok(())
    }

    /// Files `failure` under the root while its directory holds a
    /// failure's file, once for each failing input and once more for each
    /// further kind of file that [`owned`] leaves, and returns the first
    /// filing. The loop ends at a filing under [`OTHER`] that left its
    /// files in place. At a directory that holds no failure's file, the
    /// loop ends once [`Failure::standing`] finds the directory at its
    /// name.
    pub(super) fn drained(
        &self,
        origin: &Origin<'_>,
        failure: &Failure<'_>,
        pen: Option<(&Arc<Pen>, &Slot)>,
    ) -> Result<Option<Filed>, Error> {
        let mut first = None;
        loop {
            if !failing(&failure.artifacts, &failure.skipped.borrow())? {
                failure.standing()?;
                break;
            }
            let filed = self.intake(&self.base(), origin, failure, pen)?;
            self.settled()?;
            let overflow = filed.kept && filed.key == OTHER;
            first.get_or_insert(filed);
            if overflow {
                break;
            }
        }
        Ok(first)
    }

    pub(super) fn base(&self) -> Base<'_> {
        Base {
            dir: self.root,
            path: &self.plan.root,
        }
    }

    /// # Errors
    ///
    /// As [`directory`].
    pub(super) fn run_dir(&self, number: u64) -> Result<Option<HeldDir>, Error> {
        let Some(runs) = directory(self.root, OsStr::new("runs"))? else {
            return Ok(None);
        };
        directory(&runs, OsStr::new(&number.to_string()))
    }

    pub(super) fn held_run(&self) -> Result<HeldDir, Error> {
        let run = self.run_dir(self.number)?;
        run.ok_or_else(|| Error::Held(format!("runs/{} is absent", self.number)))
    }

    /// `standing_run` checks whether the root's `runs/N` entry names the
    /// directory held by `run`.
    ///
    /// # Errors
    ///
    /// `standing_run` records only entry refusals under the run's number.
    pub(super) fn standing_run(&self, run: &HeldDir) -> Result<(), Error> {
        let number = self.number.to_string();
        let standing = || {
            standing_under(self.root, &["runs", &number], run)?;
            let made = self.run.get().map(NewDir::identity);
            let named = run.identity();
            if made == Some(named.map_err(|error| Unhanded::Fault(held(error)))?) {
                return Ok(());
            }
            Err(Unhanded::Another(Error::Held(format!(
                "runs/{number} gives another entry than the directory this run made"
            ))))
        };
        standing().map_err(|unhanded| self.unhanded(number.clone(), unhanded))
    }
}

fn canonical(number: &str) -> bool {
    let parsed = number.parse::<u64>();
    parsed.is_ok_and(|parsed| parsed.to_string() == number)
}

type Directories = Vec<(OsString, (u64, u64))>;

fn artifact_directories(
    run: &HeldDir,
    number: &str,
    admits: impl Fn(&str) -> bool,
) -> Result<Directories, Error> {
    let mut directories = Vec::new();
    for name in run.names_within(crate::scan_bound()).map_err(held)? {
        let text = name.to_string_lossy();
        let worker = text.strip_prefix('w').is_some_and(canonical);
        let known = (worker || text == "merge") && admits(&text);
        let known = known.then(|| Name::new(&text));
        let Some(known) = known.flatten() else {
            continue;
        };
        match run.found(&known).map_err(held)? {
            Found::Directory(listed) => directories.push((name, listed.identity())),
            Found::Other => {}
            Found::Vacant => {
                return Err(Error::Held(format!(
                    "runs/{number}/{text} left its name behind the run directory's listing"
                )));
            }
        }
    }
    directories.sort();
    Ok(directories)
}

/// `unfiled` returns, as `runs/N/NAME` in sorted order, each artifact
/// directory under `root` that holds a failure's file.
pub(super) fn unfiled(root: &HeldDir) -> Result<Vec<String>, Error> {
    let Some(runs) = directory(root, OsStr::new("runs"))? else {
        return Ok(Vec::new());
    };
    let mut holding = Vec::new();
    for number in runs.names().map_err(held)? {
        let text = number.to_string_lossy();
        let run = Name::new(&text).filter(|_| canonical(&text));
        let Some(Found::Directory(_)) =
            run.map(|run| runs.found(&run)).transpose().map_err(held)?
        else {
            continue;
        };
        let run = entered(&runs, &number)?;
        for (name, _) in artifact_directories(&run, &text, |_| true)? {
            if failing(&entered(&run, &name)?, &BTreeSet::new())? {
                holding.push(format!("runs/{text}/{}", name.to_string_lossy()));
            }
        }
    }
    holding.sort();
    Ok(holding)
}

#[cfg(test)]
#[path = "intake_tests.rs"]
mod tests;
