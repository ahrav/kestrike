//! `judge` evaluates one GenMC lane run on the lane's host and writes its report and the receipt that
//! the report supports; [`derived`] judges a run away from the lane's host and returns the two. It
//! reads each entry of the evidence directory once and judges those bytes.
//! Each rule reads the declaration, litmus tests, recipe, patches and declared sources it names;
//! [`inputs`] reads them again to hash them.
//!
//! `judge` trusts the directories that `--evidence` and `--toolchain` name, their ancestors and the
//! records it reads there: it looks entries up, reads and writes them by name, so a writer of one of
//! those directories can change what a later step finds.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::case::{EXPECTED, Graph, Judged, judge_run};
use super::correspondence::{LITMUS, check_correspondence};
use super::evidence::{Roots, Site, check_command, config_held, lookup_error, resolved};
use super::identity::{Host, PATCHES, RECIPE, check_identity, joined, pin_lines, refuse, write};
use super::profile::profile_cases;
use super::refusal::{
    DRIFT, Error, lines, listed, member, parse_json, read_json, string, tool_failure,
};
use super::sources::package_sources;
use super::transcription::check_transcription;
use crate::environ::{Environ, get};
use crate::git::GitError;
use crate::json::{self, Integer, Object, Value};
use crate::ownership::{Opened, PathError, is_dir, open_regular, status};
use crate::python::{ascii_digits, hexdigest, int, repr};
use crate::text::{Text, newlines};

/// The entries of the evidence directory that the receipt hashes ahead of its `genmc-*` entries.
const FIXED: [&str; 4] = [
    "identity.json",
    "pins.txt",
    "report.json",
    "cargo-config.json",
];

/// The committed records the receipt hashes ahead of the declarations.
const RECORDS: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

const ASSUMPTIONS: [&str; 2] = [
    "finite RC11 exploration of the standalone cases under GenMC's experimental Rust frontend",
    "no exploration bound and no loop unrolling option; loops run as compiled",
];

const CI: [&str; 3] = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"];

const NO_UTF8: &str = "the evidence holds an entry whose name is no UTF-8";

pub(super) fn verdict(code: u8) -> &'static str {
    match code {
        0 => "credited",
        1 => "outcome mismatch",
        2 => "tool failure",
        _ => "incomplete",
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Inode(u64, u64),
    Path(PathBuf),
}

/// The first [`Bytes::load`] call caches the read error or the bytes and their computed digest.
enum Bytes {
    Unread,
    Read(Vec<u8>, String),
    /// [`Bytes::release`] drops the bytes and retains their digest.
    Released(String),
    Failed(io::Error),
}

impl Bytes {
    fn load(&mut self, read: impl FnOnce() -> io::Result<Vec<u8>>) {
        if matches!(self, Self::Unread) {
            *self = match read() {
                Ok(bytes) => {
                    let digest = hexdigest(&bytes);
                    Self::Read(bytes, digest)
                }
                Err(error) => Self::Failed(error),
            };
        }
    }

    fn bytes(
        &mut self,
        name: &str,
        read: impl FnOnce() -> io::Result<Vec<u8>>,
    ) -> Result<&[u8], Error> {
        self.load(read);
        match self {
            Self::Read(bytes, _) => Ok(bytes),
            Self::Released(_) => Err(released(name)),
            Self::Failed(error) => Err(Error::Os(again(error))),
            Self::Unread => unreachable!("load reads an unread entry"),
        }
    }

    fn digest(&mut self, read: impl FnOnce() -> io::Result<Vec<u8>>) -> Result<String, Error> {
        self.load(read);
        match self {
            Self::Read(_, digest) | Self::Released(digest) => Ok(digest.clone()),
            Self::Failed(error) => Err(Error::Os(again(error))),
            Self::Unread => unreachable!("load reads an unread entry"),
        }
    }

    fn release(&mut self) {
        if let Self::Read(_, digest) = self {
            *self = Self::Released(std::mem::take(digest));
        }
    }
}

/// An entry of the evidence directory as [`looked`] found it, links followed.
enum Found {
    Absent,
    /// A regular file and its length at the lookup.
    File(u64, Bytes),
    Directory,
    /// A FIFO, a socket or a device.
    Special(Bytes),
    /// A lookup that failed for a reason other than an absent path.
    Unknown(io::Error),
    /// An entry for which [`escapes`] holds.
    Outside,
}

fn lossy(bytes: &[u8]) -> String {
    newlines(String::from_utf8_lossy(bytes).into_owned())
}

fn over_pins(bound: String) -> Error {
    tool_failure(format!("pins.txt holds {bound}"))
}

fn again(error: &io::Error) -> io::Error {
    error.raw_os_error().map_or_else(
        || io::Error::new(error.kind(), error.to_string()),
        io::Error::from_raw_os_error,
    )
}

/// With `Some(base)`, `looked` checks [`escapes`] against the canonical evidence directory before it
/// calls [`status`]; with `None`, it calls `status` directly. A regular file is keyed by its device and
/// inode, so two names of one file share one read, and every other entry by its path, so that each
/// name of a FIFO, a socket or a device is opened on its own.
fn looked(path: &Path, base: Option<&Path>) -> (Key, Found) {
    let own = || Key::Path(path.to_owned());
    if base.is_some_and(|base| escapes(base, path)) {
        return (own(), Found::Outside);
    }
    match status(path) {
        Err(error) => (own(), Found::Unknown(error.into_error())),
        Ok(None) => (own(), Found::Absent),
        Ok(Some(found)) if found.is_file() => (
            Key::Inode(found.dev(), found.ino()),
            Found::File(found.len(), Bytes::Unread),
        ),
        Ok(Some(found)) if found.is_dir() => (own(), Found::Directory),
        Ok(Some(_)) => (own(), Found::Special(Bytes::Unread)),
    }
}

fn regular(path: &Path) -> io::Result<Vec<u8>> {
    match open_regular(path).map_err(PathError::into_error)? {
        Opened::File(mut file) => {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            Ok(bytes)
        }
        Opened::Absent => Err(io::Error::from_raw_os_error(libc::ENOENT)),
        Opened::Other => Err(io::Error::from_raw_os_error(libc::EISDIR)),
    }
}

fn escapes(base: &Path, path: &Path) -> bool {
    match fs::canonicalize(path) {
        Ok(target) => !target.starts_with(base) && !target.is_dir(),
        Err(_) => fs::metadata(path).is_ok(),
    }
}

fn linked_out(name: &str) -> Error {
    tool_failure(format!(
        "{name} is a symbolic link out of the evidence directory"
    ))
}

/// `listing` returns the names in `directory`: none where it is no directory or its listing is
/// refused, and the error of any other failed listing.
fn listing(directory: &Path) -> Result<Vec<OsString>, Error> {
    if !is_dir(directory).map_err(|error| Error::Os(error.into_error()))? {
        return Ok(Vec::new());
    }
    let listed = fs::read_dir(directory).and_then(|entries| {
        entries
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<Vec<_>>>()
    });
    match listed {
        Ok(names) => Ok(names),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(Vec::new()),
        Err(error) => Err(Error::Os(error)),
    }
}

fn released(name: &str) -> Error {
    tool_failure(format!(
        "{name} was read after the judgment released its bytes"
    ))
}

fn case_files(name: &str) -> [String; 6] {
    ["argv", "env", "txt", "exit", "intrinsics", "dot"].map(|kind| format!("genmc-{name}.{kind}"))
}

/// The evidence directory of one judgment.
struct Evidence {
    directory: Vec<u8>,
    /// The canonical path where `canonicalize` succeeds, and `None` where it fails and `is_dir` returns
    /// `false`.
    base: Option<PathBuf>,
    /// The `genmc-*` entries in byte order.
    listed: Vec<String>,
    /// The names among [`FIXED`] and `listed` whose entry is [`Found::Outside`] and leads to a regular
    /// file.
    outside: Vec<String>,
    refusal: Option<String>,
    /// The keys of the names of [`FIXED`], whose bytes [`Evidence::release`] keeps.
    kept: Vec<Key>,
    /// The key of each name at its first lookup.
    names: RefCell<BTreeMap<String, Key>>,
    found: RefCell<BTreeMap<Key, Found>>,
}

impl Evidence {
    /// `new` sorts the UTF-8 `genmc-*` names from [`listing`] in byte order and looks up each name of
    /// [`FIXED`] and of `listed`. If a `genmc-*` name is no UTF-8, `refusal` holds [`NO_UTF8`];
    /// otherwise it holds the [`linked_out`] message for the first name of `outside`, checking
    /// [`FIXED`] before `listed`, or `None` if none qualifies.
    ///
    /// # Errors
    ///
    /// The errors of [`listing`], and [`Error::Os`] where the path names a directory that
    /// `canonicalize` cannot resolve.
    fn new(directory: &OsStr) -> Result<Self, Error> {
        let directory = directory.as_bytes().to_vec();
        let path = joined(&directory, "");
        let mut listed = Vec::new();
        let mut refusal = None;
        for name in listing(&path)? {
            if !name.as_bytes().starts_with(b"genmc-") {
                continue;
            }
            match name.to_str() {
                Some(name) => listed.push(name.to_owned()),
                None => refusal = Some(NO_UTF8.to_owned()),
            }
        }
        listed.sort_unstable();
        let base = match fs::canonicalize(&path) {
            Ok(base) => Some(base),
            Err(error) if is_dir(&path).map_err(|error| Error::Os(error.into_error()))? => {
                return Err(Error::Os(error));
            }
            Err(_) => None,
        };
        let mut evidence = Self {
            directory,
            base,
            listed,
            outside: Vec::new(),
            refusal,
            kept: Vec::new(),
            names: RefCell::new(BTreeMap::new()),
            found: RefCell::new(BTreeMap::new()),
        };
        evidence.kept = FIXED.iter().map(|name| evidence.key(name)).collect();
        let named: Vec<&str> = FIXED
            .iter()
            .copied()
            .chain(evidence.listed.iter().map(String::as_str))
            .collect();
        let outside: Vec<String> = named
            .into_iter()
            .filter(|name| {
                evidence.read(name, |found| matches!(found, Found::Outside))
                    && fs::metadata(evidence.path(name)).is_ok_and(|found| found.is_file())
            })
            .map(str::to_owned)
            .collect();
        evidence.outside = outside;
        if evidence.refusal.is_none() {
            evidence.refusal = evidence
                .outside
                .first()
                .map(|name| linked_out(name).to_string());
        }
        Ok(evidence)
    }
    fn path(&self, name: &str) -> PathBuf {
        joined(&self.directory, name)
    }

    fn admitted(&self) -> Result<(), Error> {
        self.refusal
            .clone()
            .map_or(Ok(()), |reason| Err(tool_failure(reason)))
    }

    fn is_outside(&self, name: &str) -> bool {
        self.outside.iter().any(|link| link == name)
    }

    /// `key` looks `name` up at its first call and returns the key of that lookup at every later call,
    /// so that a name keeps the entry it first led to. An entry already found under the same key keeps
    /// its state.
    fn key(&self, name: &str) -> Key {
        if let Some(key) = self.names.borrow().get(name) {
            return key.clone();
        }
        let (key, found) = looked(&self.path(name), self.base.as_deref());
        self.found.borrow_mut().entry(key.clone()).or_insert(found);
        self.names.borrow_mut().insert(name.to_owned(), key.clone());
        key
    }

    fn read<R>(&self, name: &str, then: impl FnOnce(&mut Found) -> R) -> R {
        let key = self.key(name);
        let mut found = self.found.borrow_mut();
        then(
            found
                .get_mut(&key)
                .expect("key inserts the entry of each key it returns"),
        )
    }

    /// `exists` returns `false` for an absent entry, the error of a failed lookup, and `true` for a
    /// regular file, a directory and a special entry. For [`Found::Outside`] it returns
    /// `Err(linked_out(name))` where the target is a regular file and `true` otherwise, so the refusal
    /// of a FIFO, a socket or a device outside stays with its read.
    fn exists(&self, name: &str) -> Result<bool, Error> {
        let path = self.path(name);
        self.read(name, |found| match found {
            Found::Absent => Ok(false),
            Found::Unknown(error) => Err(Error::Os(again(error))),
            Found::Outside if fs::metadata(&path).is_ok_and(|target| target.is_file()) => {
                Err(linked_out(name))
            }
            _ => Ok(true),
        })
    }

    /// `present` is [`Evidence::exists`] with `false` for an entry of [`Found::Outside`].
    fn present(&self, name: &str) -> Result<bool, Error> {
        self.read(name, |found| match found {
            Found::Absent | Found::Outside => Ok(false),
            Found::Unknown(error) => Err(Error::Os(again(error))),
            _ => Ok(true),
        })
    }

    fn is_file(&self, name: &str) -> Result<bool, Error> {
        self.read(name, |found| match found {
            Found::File(..) => Ok(true),
            Found::Unknown(error) => Err(Error::Os(again(error))),
            _ => Ok(false),
        })
    }

    /// `release` drops the bytes of the entry of `name` unless its key is one of `kept`; a regular file's
    /// digest stays.
    fn release(&self, name: &str) {
        let key = self.key(name);
        if self.kept.contains(&key) {
            return;
        }
        if let Some(Found::File(_, bytes) | Found::Special(bytes)) =
            self.found.borrow_mut().get_mut(&key)
        {
            bytes.release();
        }
    }

    /// `with_bytes` calls `then` on the bytes of `name`, which the first call for its key reads: a
    /// regular file through [`open_regular`], a FIFO, a socket or a device by name.
    ///
    /// # Errors
    ///
    /// [`Error::Os`] for a failed lookup or read and for an absent entry or a directory, the
    /// [`linked_out`] tool failure for an entry of [`Found::Outside`], and the [`released`] tool failure
    /// once [`Evidence::release`] has dropped the bytes.
    fn with_bytes<R>(&self, name: &str, then: impl FnOnce(&[u8]) -> R) -> Result<R, Error> {
        let path = self.path(name);
        self.read(name, |found| match found {
            Found::File(_, bytes) => bytes.bytes(name, || regular(&path)).map(then),
            Found::Special(bytes) => bytes.bytes(name, || fs::read(&path)).map(then),
            Found::Unknown(error) => Err(Error::Os(again(error))),
            Found::Absent => Err(Error::Os(io::Error::from_raw_os_error(libc::ENOENT))),
            Found::Directory => Err(Error::Os(io::Error::from_raw_os_error(libc::EISDIR))),
            Found::Outside => Err(linked_out(name)),
        })
    }
    /// `strict` decodes the entry's bytes as UTF-8 and converts `\r\n` and a lone `\r` to `\n`.
    fn strict(&self, name: &str) -> Result<String, Error> {
        self.with_bytes(name, |bytes| {
            std::str::from_utf8(bytes).map(|text| newlines(text.to_owned()))
        })?
        .map_err(|_| Error::Value("stream did not contain valid UTF-8".to_owned()))
    }

    fn replaced(&self, name: &str) -> Result<String, Error> {
        self.with_bytes(name, lossy)
    }

    /// `digest` reads a regular file only if its key is unread; it then releases the bytes unless
    /// `kept` contains the key, and returns the digest or the error.
    fn digest(&self, name: &str) -> Result<String, Error> {
        let path = self.path(name);
        let digest = self.read(name, |found| match found {
            Found::File(_, bytes) => bytes.digest(|| regular(&path)),
            _ => Err(Error::Os(io::Error::from_raw_os_error(libc::EISDIR))),
        });
        self.release(name);
        digest
    }

    /// `graph` decodes nonempty file contents with [`lossy`]. It returns `None` for absent entries,
    /// directories, special files and empty contents; a zero length at lookup skips the read.
    ///
    /// # Errors
    ///
    /// [`Error::Os`] for a failed lookup or read, and the tool failures of [`Evidence::with_bytes`].
    fn graph(&self, name: &str) -> Result<Option<String>, Error> {
        let path = self.path(name);
        self.read(name, |found| match found {
            Found::File(0, _) | Found::Absent | Found::Directory | Found::Special(_) => Ok(None),
            Found::File(_, bytes) => bytes
                .bytes(name, || regular(&path))
                .map(|bytes| (!bytes.is_empty()).then(|| lossy(bytes))),
            Found::Unknown(error) => Err(Error::Os(again(error))),
            Found::Outside => Err(linked_out(name)),
        })
    }

    /// `schedule` maps the key of each file of the cases to the index of the last case whose files lead
    /// to it; a case that is `None` adds nothing. The bytes of an entry stay held from their read to
    /// the end of that case, so the bytes held at once are those of the current case, of the earlier
    /// cases' entries that a later case also leads to, and of the names of [`FIXED`].
    fn schedule(&self, cases: &[Option<&str>]) -> BTreeMap<Key, usize> {
        let mut last = BTreeMap::new();
        for (at, name) in cases.iter().enumerate() {
            for file in name.iter().flat_map(|name| case_files(name)) {
                last.insert(self.key(&file), at);
            }
        }
        last
    }

    fn judged(&self, last: &BTreeMap<Key, usize>, at: usize, name: &str) {
        for file in case_files(name) {
            if last.get(&self.key(&file)) == Some(&at) {
                self.release(&file);
            }
        }
    }

    /// `provisioned` parses the regular file at `path` from the bytes of the entry of this directory
    /// that has its device and inode, as [`read_json`] parses a file; `None` where no looked-up entry
    /// has them.
    fn provisioned(&self, path: &Path) -> Option<Result<Value, Error>> {
        let found = fs::metadata(path).ok()?;
        let key = Key::Inode(found.dev(), found.ino());
        if !matches!(self.found.borrow().get(&key), Some(Found::File(..))) {
            return None;
        }
        let name = self
            .names
            .borrow()
            .iter()
            .find(|(_, named)| **named == key)
            .map(|(name, _)| name.clone())?;
        let unreadable =
            |error: &Error| tool_failure(format!("unreadable {}: {error}", path.display()));
        Some(match self.strict(&name) {
            Err(error) => Err(unreadable(&error)),
            Ok(text) => match parse_json(&text) {
                Err(error @ Error::Value(_)) => Err(unreadable(&error)),
                parsed => parsed,
            },
        })
    }

    /// `record` parses `identity.json`. It reports a read, UTF-8 or JSON value error as a tool failure
    /// that names the path, and returns the [`linked_out`] tool failure as it stands.
    fn record(&self) -> Result<Value, Error> {
        let path = self.path("identity.json");
        let unreadable =
            |error: &Error| tool_failure(format!("unreadable {}: {error}", path.display()));
        let text = match self.strict("identity.json") {
            Ok(text) => text,
            Err(error @ Error::Refusal(_)) => return Err(error),
            Err(error) => return Err(unreadable(&error)),
        };
        match parse_json(&text) {
            Err(error @ Error::Value(_)) => Err(unreadable(&error)),
            parsed => parsed,
        }
    }
}

/// `Lane` holds the checkout's top, the command's arguments as spelled and the environment that its
/// children start with and that the receipt's `ci` member reads. `site` selects the rules of
/// [`check_command`] and of the identity check; only a judgment under [`Site::Lane`] reads
/// `toolchain`.
pub(super) struct Lane<'a> {
    pub(super) top: &'a Path,
    pub(super) profile: &'a OsStr,
    pub(super) toolchain: &'a OsStr,
    pub(super) evidence: &'a OsStr,
    pub(super) environ: &'a Environ,
    pub(super) site: Site,
}

/// `judgment` returns the result of each case of the profile. It checks, in order, the evidence's
/// names and links, the declaration, `identity.json`, the transcription, the correspondence, the
/// identity, the pins, the recorded configuration, the profile's cases, the outputs outside the
/// profile, and then each case.
fn judgment(lane: &Lane<'_>, evidence: &Evidence) -> Result<Object, Error> {
    evidence.admitted()?;
    let expected = read_json(&lane.top.join(EXPECTED))?;
    let record = evidence.record()?;
    check_transcription(lane.top, &expected)?;
    check_correspondence(lane.top, &expected)?;
    identified(lane, evidence, &expected, &record)?;
    let pins = evidence.replaced("pins.txt")?;
    let pins = crate::verify_receipts::pin_lines(&pins, false, over_pins)?;
    if pins != pin_lines(&record)? {
        return refuse("pins.txt is not the provenance identity.json records".to_owned());
    }
    config_held(match evidence.is_file("cargo-config.json")? {
        true => Some(evidence.strict("cargo-config.json")),
        false => None,
    })?;
    let profile = Text::from_os(lane.profile);
    let names = profile_cases(&expected, &Value::String(profile.clone()))?;
    let mut outputs: Vec<&str> = evidence
        .listed
        .iter()
        .filter_map(|name| output(name))
        .collect();
    outputs.sort_unstable();
    let extra: Vec<Value> = outputs
        .into_iter()
        .filter(|output| {
            !names
                .iter()
                .any(|name| matches!(name, Value::String(name) if name.to_str() == Some(*output)))
        })
        .map(|output| Value::String(output.into()))
        .collect();
    if !extra.is_empty() {
        return refuse(format!(
            "outputs for cases outside the {profile} profile {}",
            repr(&Value::Array(extra))
        ));
    }
    let mut results = Object::new();
    let mut first: Option<Roots> = None;
    let cases: Vec<Option<&str>> = names
        .iter()
        .map(|name| string(name, "a case name").ok())
        .collect();
    let last = evidence.schedule(&cases);
    let path = joined(&evidence.directory, "");
    for (at, name) in names.iter().enumerate() {
        let declared = member(member(&expected, "cases")?, string(name, "a case name")?)?;
        let name = string(name, "a case name")?;
        let [argv, env, txt, exit, called, dot] = case_files(name);
        for file in [&argv, &env, &txt, &exit] {
            if !evidence.exists(file)? {
                return refuse(format!("{name} has no recorded run"));
            }
        }
        let mut recorded = Object::new();
        for line in lines(&evidence.strict(&env)?) {
            if let Some((key, value)) = line.split_once('=') {
                recorded.insert(key, Value::String(value.into()));
            }
        }
        let argv = lines(&evidence.strict(&argv)?);
        let roots = check_command(
            lane.top, name, &expected, &record, &argv, &recorded, &path, lane.site,
        )?;
        match &first {
            None => first = Some(roots),
            Some(kept) if *kept != roots => {
                return refuse(format!(
                    "{name} ran under another evidence directory or checkout than the cases before it"
                ));
            }
            Some(_) => {}
        }
        let code = exit_code(name, evidence.strict(&exit))?;
        let text = evidence.replaced(&txt)?;
        let mut intrinsics: Vec<String> = if evidence.exists(&called)? {
            let called = evidence.strict(&called)?;
            Text::from(called.as_str())
                .split()
                .iter()
                .map(ToString::to_string)
                .collect()
        } else {
            Vec::new()
        };
        intrinsics.sort_unstable();
        intrinsics.dedup();
        let graph = || evidence.graph(&dot);
        let judged = judge_run(
            lane.top,
            name,
            declared,
            &text,
            &code,
            Graph::Read(&graph),
            &intrinsics,
        )?;
        results.insert(name, result(&judged));
        evidence.judged(&last, at, name);
    }
    Ok(results)
}

fn output(name: &str) -> Option<&str> {
    name.strip_suffix(".txt")?.strip_prefix("genmc-")
}

/// `exit_code` reads the integer of the exit file: a decode error of `read` and digits `int` refuses give
/// the tool failure `<name> records no exit code: <words>`, and every other error of `read` stands.
fn exit_code(name: &str, read: Result<String, Error>) -> Result<Integer, Error> {
    let unread = |words: &str| tool_failure(format!("{name} records no exit code: {words}"));
    let text = match read {
        Ok(text) => text,
        Err(Error::Value(words)) => return Err(unread(&words)),
        Err(error) => return Err(error),
    };
    let digits = ascii_digits(&text);
    int(&Value::String(Text::from(digits.as_str()).strip())).map_err(|words| unread(&words))
}

fn result(judged: &Judged) -> Value {
    let mut result = Object::new();
    result.insert("result", Value::String(judged.result().into()));
    if let Some(at) = judged.at() {
        result.insert("at", Value::String(at.into()));
    }
    result.insert("executions", Value::Integer(judged.executions().clone()));
    Value::Object(result)
}

/// `identified` checks `record` against the declaration under [`Host::Away`] where `lane.site` is
/// [`Site::Away`]. On the lane's host it checks `record` first against `Value::Null` as the
/// provisioned record. Only a refusal whose reason equals `differs` leads to a second check:
/// `identified` reads the provisioned record once, through [`Evidence::provisioned`] where
/// `<toolchain>/identity.json` matches a looked-up regular file by device and inode and through
/// [`read_json`] otherwise, and checks `record` against it.
fn identified(
    lane: &Lane<'_>,
    evidence: &Evidence,
    expected: &Value,
    record: &Value,
) -> Result<(), Error> {
    if lane.site == Site::Away {
        return check_identity(lane.top, expected, record, &Host::Away);
    }
    let toolchain = Text::from_os(lane.toolchain);
    let host = |provisioned| Host::Lane {
        toolchain: &toolchain,
        provisioned,
        environ: lane.environ,
    };
    let differs =
        format!("the toolchain record differs from the identity provisioned at {toolchain}");
    match check_identity(lane.top, expected, record, &host(&Value::Null)) {
        Err(Error::Refusal(refusal)) if refusal.reason() == differs => {}
        checked => return checked,
    }
    let path = joined(lane.toolchain.as_bytes(), "identity.json");
    let provisioned = match evidence.provisioned(&path) {
        Some(read) => read?,
        None => read_json(&path)?,
    };
    check_identity(lane.top, expected, record, &host(&provisioned))
}

/// The receipt records `completion` and `reason`; `results` holds the result of each case, which a
/// judgment that ends short of its last case leaves empty.
struct Ended {
    code: u8,
    verdict: &'static str,
    completion: &'static str,
    reason: Option<String>,
    results: Object,
}

impl Ended {
    fn credited(results: Object) -> Self {
        Self {
            code: 0,
            verdict: verdict(0),
            completion: "completed",
            reason: None,
            results,
        }
    }

    /// A refusal gives its own code, reason and completion, and `correspondence drift` as the verdict of
    /// a drift. `Error::Os(error)` gives code 2 and the reason `the judgment cannot read an input:
    /// {error}`, and every other error gives code 2 and the reason `malformed evidence: {error}`.
    fn refused(error: Error) -> Self {
        let failed = |reason: String| Self {
            code: 2,
            verdict: verdict(2),
            completion: "tool failure",
            reason: Some(reason),
            results: Object::new(),
        };
        match error {
            Error::Refusal(refusal) => {
                let code = refusal.code().exit();
                Self {
                    code,
                    verdict: if refusal.is_drift() {
                        DRIFT
                    } else {
                        verdict(code)
                    },
                    completion: refusal.completion(),
                    reason: Some(refusal.reason().to_owned()),
                    results: Object::new(),
                }
            }
            Error::Os(error) => failed(format!("the judgment cannot read an input: {error}")),
            error => failed(format!("malformed evidence: {error}")),
        }
    }

    fn reason(&self) -> Value {
        self.reason
            .as_deref()
            .map_or(Value::Null, |reason| Value::String(reason.into()))
    }

    fn report(&self, profile: &OsStr) -> Value {
        let mut report = Object::new();
        report.insert("code", Value::Integer(Integer::from(u64::from(self.code))));
        report.insert("verdict", Value::String(self.verdict.into()));
        report.insert("credited", Value::Bool(self.code == 0));
        report.insert("reason", self.reason());
        report.insert("profile", Value::String(Text::from_os(profile)));
        report.insert("cases", Value::Object(self.results.clone()));
        Value::Object(report)
    }
}

/// `derive` propagates [`Error::Loop`], which ends `judge` before it writes either `report.json` or
/// `receipt.json`.
fn derive(lane: &Lane<'_>, evidence: &Evidence) -> Result<Ended, Error> {
    match judgment(lane, evidence) {
        Ok(results) => Ok(Ended::credited(results)),
        Err(error @ Error::Loop(_)) => Err(error),
        Err(error) => Ok(Ended::refused(error)),
    }
}

fn digest_of(path: &Path) -> Result<String, Error> {
    fs::read(path)
        .map(|bytes| hexdigest(&bytes))
        .map_err(Error::Os)
}

fn source_error(error: io::Error) -> Error {
    if error.kind() == io::ErrorKind::InvalidData {
        Error::Value(error.to_string())
    } else {
        lookup_error(error)
    }
}

fn named_path(value: &Value, what: &str) -> Result<PathBuf, Error> {
    crate::genmc::input::text(value, what)?
        .to_os()
        .map(PathBuf::from)
        .ok_or_else(|| Error::Value(format!("{what} holds a surrogate outside U+DC80 to U+DCFF")))
}

/// `declared_sources` returns the files of the package `declared` names with the production files its
/// `#[path]` attributes include, then its transcribed files, each resolved and each once. Each member
/// names its path using [`Text::to_os`], which maps surrogate escapes to their original bytes.
///
/// # Errors
///
/// `declared_sources` returns [`Error::Value`] for a member whose text holds a surrogate outside
/// U+DC80 to U+DCFF, the errors of [`member`] and [`listed`], and those of the walk and of each
/// resolution.
pub(super) fn declared_sources(top: &Path, declared: &Value) -> Result<Vec<PathBuf>, Error> {
    let package = named_path(member(declared, "package")?, "the declared package")?;
    let mut sources = package_sources(&top.join(package), top).map_err(source_error)?;
    for path in listed(member(declared, "transcribed")?, "the transcribed files")?.iter() {
        sources.push(top.join(named_path(path, "a transcribed file")?));
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for source in sources {
        let source = resolved(&source)?;
        if !unique.contains(&source) {
            unique.push(source);
        }
    }
    Ok(unique)
}

/// `inputs` returns the digest of each regular file among [`FIXED`] and the listed `genmc-*` entries,
/// by name, and of each committed file, by its path under `top`, whether or not a rule read it.
/// `inputs` skips the names `Evidence::outside` holds ahead of their lookup.
fn inputs(top: &Path, evidence: &Evidence) -> Result<Object, Error> {
    let declared = read_json(&top.join(EXPECTED))?;
    let mut digests = Object::new();
    let names = FIXED
        .iter()
        .copied()
        .chain(evidence.listed.iter().map(String::as_str));
    for name in names.filter(|name| !evidence.is_outside(name)) {
        if evidence.is_file(name)? {
            digests.insert(name, Value::String(evidence.digest(name)?.into()));
        }
    }
    let mut committed: Vec<(Text, PathBuf)> = Vec::new();
    for path in RECORDS.iter().chain(&[EXPECTED, LITMUS, RECIPE]) {
        committed.push((Text::from(*path), top.join(path)));
    }
    let mut patches = listing(&top.join(PATCHES))?;
    patches.retain(|name| name.as_bytes().ends_with(b".patch"));
    patches.sort_by_cached_key(|name| Text::from_os(name));
    for name in patches {
        let path = Path::new(PATCHES).join(&name);
        committed.push((Text::from_os(path.as_os_str()), top.join(path)));
    }
    let root = resolved(top)?;
    let sources = declared_sources(top, &declared)?;
    for (name, path) in committed {
        digests.insert(name, Value::String(digest_of(&path)?.into()));
    }
    for source in sources {
        let digest = digest_of(&source)?;
        let Ok(below) = source.strip_prefix(&root) else {
            return Err(Error::Value(format!(
                "{} is not in the subpath of {} OR one path is relative and the other is absolute.",
                Text::from_os(source.as_os_str()).repr(),
                Text::from_os(root.as_os_str()).repr()
            )));
        };
        digests.insert(
            Text::from_os(below.as_os_str()),
            Value::String(digest.into()),
        );
    }
    Ok(digests)
}

/// `counted` is the receipt's `executions`: the sum [`executions`] gives for a credited judgment, and 0
/// for every other code.
fn counted(ended: &Ended) -> Result<Integer, Error> {
    match ended.code {
        0 => executions(&ended.results),
        _ => Ok(Integer::from(0_u64)),
    }
}

/// `executions` sums `max(count, 1)` over the cases' `executions` counts.
fn executions(results: &Object) -> Result<Integer, Error> {
    let one = Integer::from(1_u64);
    let mut counts = Vec::new();
    for (_, result) in results.iter() {
        let Value::Object(result) = result else {
            unreachable!("result gives each case an object");
        };
        let Some(Value::Integer(count)) = result.get("executions") else {
            unreachable!("result gives each case an integer count of executions");
        };
        counts.push(count.max(&one).clone());
    }
    Integer::sum(&counts)
        .ok_or_else(|| Error::Value("the sum of the executions passes the digit limit".to_owned()))
}

fn receipt(
    lane: &Lane<'_>,
    evidence: &Evidence,
    revision: &Value,
    ended: &Ended,
) -> Result<Object, Error> {
    let profile = Text::from_os(lane.profile);
    let text = |words: &str| Value::String(words.into());
    let reason = ended.reason();
    let credited = ended.code == 0;
    let mut receipt = Object::new();
    receipt.insert("job", text("genmc"));
    receipt.insert("module", Value::String(profile.clone()));
    receipt.insert(
        "lane",
        Value::String(crate::text::text!("genmc ", profile.clone())),
    );
    receipt.insert("revision", revision.clone());
    receipt.insert("inputs", Value::Object(inputs(lane.top, evidence)?));
    let provenance = if evidence.present("pins.txt")? {
        let pins = evidence.with_bytes("pins.txt", lossy)?;
        match crate::verify_receipts::pin_lines(&pins, true, over_pins) {
            Ok(lines) => lines.into_iter().map(Value::String).collect(),
            Err(_) if !credited => Vec::new(),
            Err(error) => return Err(error),
        }
    } else {
        Vec::new()
    };
    let mut tool = Object::new();
    tool.insert("name", text("genmc"));
    tool.insert("provenance", Value::Array(provenance));
    receipt.insert("tool", Value::Object(tool));
    receipt.insert("assumptions", Value::Array(ASSUMPTIONS.map(text).to_vec()));
    let mut bounds = Object::new();
    bounds.insert(
        "options",
        member(&read_json(&lane.top.join(EXPECTED))?, "options")?.clone(),
    );
    bounds.insert("cases", Value::Object(ended.results.clone()));
    receipt.insert("bounds", Value::Object(bounds));
    receipt.insert("completion", text(ended.completion));
    receipt.insert("violation", Value::Null);
    receipt.insert("detail", reason.clone());
    let mut selection = Object::new();
    selection.insert("credited", Value::Bool(credited));
    selection.insert("reason", reason);
    receipt.insert("selection", Value::Object(selection));
    let mut executed = Vec::new();
    if credited {
        executed = ended.results.iter().map(|(name, _)| name.clone()).collect();
    }
    receipt.insert(
        "executed",
        Value::Array(executed.into_iter().map(Value::String).collect()),
    );
    receipt.insert("failed", Value::Array(Vec::new()));
    receipt.insert(
        "replay",
        Value::String(crate::text::text!(
            "bash scripts/rust-lane.sh genmc ",
            profile
        )),
    );
    let mut ci = Object::new();
    for name in CI {
        let value = get(lane.environ, name)
            .map_or(Value::Null, |value| Value::String(Text::from_os(value)));
        ci.insert(name, value);
    }
    receipt.insert("ci", Value::Object(ci));
    Ok(receipt)
}

/// `revision` is the object id that `git -C <top> rev-parse --verify --quiet HEAD^{commit}` prints
/// where Git exits 0, both of its streams are UTF-8 and its output, white space stripped, is 40 or 64
/// lowercase hexadecimal digits, and `null` where Git exits otherwise or prints no such id.
///
/// # Errors
///
/// A tool failure where SIGCHLD is ignored, [`Error::Os`] for a Git that cannot start, and
/// [`Error::Value`] for standard output or standard error that is no UTF-8, whatever Git's exit.
fn revision(top: &Path, environ: &Environ) -> Result<Value, Error> {
    crate::process::refuse_ignored_sigchld().map_err(tool_failure)?;
    let args = [
        OsStr::new("-C"),
        top.as_os_str(),
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--quiet"),
        OsStr::new("HEAD^{commit}"),
    ];
    let output = crate::git::output(environ, &args).map_err(|error| match error {
        GitError::Start(error) => Error::Os(error),
        error => tool_failure(error.to_string()),
    })?;
    let printed = String::from_utf8(output.stdout)
        .map_err(|error| Error::Value(format!("Git's output is no UTF-8: {error}")))?;
    String::from_utf8(output.stderr)
        .map_err(|error| Error::Value(format!("Git's standard error is no UTF-8: {error}")))?;
    let printed = Text::from(printed.as_str()).strip();
    let object = printed.to_str().is_some_and(crate::git::is_object_id);
    Ok(if output.status.success() && object {
        Value::String(printed)
    } else {
        Value::Null
    })
}

/// `derived` returns the report and the receipt, in that order, for `lane.evidence`, with `revision` as
/// the receipt's revision, and leaves the evidence directory unchanged. The receipt's `report.json`
/// digest is that of the entry `report.json` as the judgment found it.
///
/// # Errors
///
/// `derived` propagates the errors of the evidence's listing, of a link loop met by the judgment, of
/// the receipt's construction and of a sum of executions past the digit limit.
pub(super) fn derived(lane: &Lane<'_>, revision: &Value) -> Result<(Value, Value), Error> {
    let evidence = Evidence::new(lane.evidence)?;
    let ended = derive(lane, &evidence)?;
    let mut receipt = receipt(lane, &evidence, revision, &ended)?;
    receipt.insert("executions", Value::Integer(counted(&ended)?));
    Ok((ended.report(lane.profile), Value::Object(receipt)))
}

/// The end of the command `judge`: `line` is the report with sorted keys and the line feed `judge`
/// prints, `reason` the report's reason and `code` its exit.
pub(super) struct Report {
    pub(super) line: Vec<u8>,
    pub(super) reason: Option<String>,
    pub(super) code: u8,
}

/// `judge` evaluates the evidence in `lane.evidence` and writes `report.json` and then `receipt.json`
/// in that directory, each with sorted keys at an indent of two and a final line feed. The receipt's
/// `report.json` digest covers the report's written bytes. `revision` is the receipt's revision where
/// it is nonempty and no `--`; [`revision`] gives it otherwise, ahead of the judgment.
///
/// # Errors
///
/// `judge` propagates the errors of [`revision`], of the evidence's listing, of a link loop and of the
/// receipt's construction, and returns a tool failure for a refused write. An error ahead of the first
/// write leaves the evidence as it stood. If the written report does not open, the second write fails
/// or the count of executions exceeds the digit limit, `judge` leaves the new report in place beside
/// the earlier receipt.
pub(super) fn judge(lane: &Lane<'_>, revision: Option<&OsStr>) -> Result<Report, Error> {
    let revision = match revision.filter(|given| !given.is_empty() && *given != "--") {
        Some(given) => Value::String(Text::from_os(given)),
        None => self::revision(lane.top, lane.environ)?,
    };
    let evidence = Evidence::new(lane.evidence)?;
    let ended = derive(lane, &evidence)?;
    let report = ended.report(lane.profile);
    let mut receipt = receipt(lane, &evidence, &revision, &ended)?;
    let mut text = json::indented_by_nonfinite(&report, 2);
    text.push('\n');
    write(&evidence.path("report.json"), &text)?;
    fs::File::open(evidence.path("report.json")).map_err(Error::Os)?;
    receipt.insert("executions", Value::Integer(counted(&ended)?));
    let Some(Value::Object(inputs)) = receipt.get_mut("inputs") else {
        unreachable!("the receipt holds its inputs");
    };
    inputs.insert(
        "report.json",
        Value::String(hexdigest(text.as_bytes()).into()),
    );
    let mut written = json::indented_by_nonfinite(&Value::Object(receipt), 2);
    written.push('\n');
    write(&evidence.path("receipt.json"), &written)?;
    let mut line = json::line_sorted(&report).into_bytes();
    line.push(b'\n');
    Ok(Report {
        line,
        reason: ended.reason,
        code: ended.code,
    })
}

#[cfg(test)]
#[path = "judgment_tests.rs"]
mod tests;
