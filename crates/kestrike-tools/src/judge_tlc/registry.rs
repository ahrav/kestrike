//! The TLC judge reads JSON files, the registry [`REGISTRY`] and the committed models under `tla/`. It
//! checks the registry's `cases` map against the runner's cases.
//!
//! [`read_json`], [`registry`] and [`model_digests`] open each file once below the caller's top. The top
//! follows a link; every component below it opens with `O_NOFOLLOW`, so a link there refuses the read.
//! The readers require a regular file and read through the same descriptor up to [`READ_BOUND`] bytes,
//! and the digest, the text and the value come from those bytes. [`model_files`] lists `tla` by its
//! path and follows a link there. [`entry`] and [`check_entries`] read each case's base through
//! [`tla_check::configuration`], by its path, once for each case reached: `source` is the start of a
//! relative base and an absolute base replaces it, and the read follows a link, takes the whole file and
//! waits at the open of a FIFO. A setting name or a nonempty invariant outside `[A-Za-z_][A-Za-z0-9_]*`
//! causes [`entry`] and [`check_entries`] to return [`Error::Runtime`].
//!
//! The judge's own refusals are tool failures, and a missing entry of the `cases` map is
//! [`Error::Key`]. An error of the runner's library keeps its class: a refusal is [`Error::Value`], a
//! failed open or read of a base [`Error::Os`] with the text `[Errno N] <text>: '<path>'`, a case of
//! another shape [`Error::Type`], and an outcome with no exit status or a name outside the identifier
//! class [`Error::Runtime`].

use std::collections::BTreeMap;
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use crate::chaos_replay::opened_at;
use crate::fis_controller::SystemError;
use crate::genmc::refusal::{Error, tool_failure};
use crate::json::{self, Integer, Object, UniqueError, Value};
use crate::paths::pure_os;
use crate::python;
use crate::text::{self, Text};
use crate::tla_check::{self, Case, Checked};

/// A read refuses a file larger than 1 GiB.
pub const READ_BOUND: u64 = 1 << 30;

/// A read refuses JSON nested deeper than 256 levels, a depth a Python reader of the same document
/// also takes.
pub const NESTING_BOUND: usize = 256;

/// The registry's path below the top.
pub const REGISTRY: &str = "verification/tlc/expected.json";

const MODELS: &str = "tla";

/// [`model_files`] lists `tla/check.py` even where the file is missing.
const RUNNER: &str = "check.py";

/// The JSON type a registry section holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Object,
    List,
}

/// One committed file under `tla/` with the bytes its one read gave and their SHA-256 digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub name: Text,
    pub digest: String,
    pub bytes: Vec<u8>,
}

/// Sentences name a file by the pure form of `top.join(below)`.
fn shown(top: &Path, below: &Path) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(&pure_os(
        top.join(below).as_os_str().as_bytes(),
    )))
}

/// `read_below` opens the pure form of `top` as a directory, then each folder of `below` as a path
/// descriptor on the one above it with `O_NOFOLLOW`, then the file with `O_NOFOLLOW | O_NONBLOCK`. It
/// returns the bytes of a regular file of at most `bound` bytes, read through the file's descriptor. Its
/// error is the words of the refusal: a link below the top, an entry that is no regular file, a file of
/// more than `bound` bytes, or the system's error, which names the file for a failed open or status and
/// names no file for a failed read.
fn read_below(top: &Path, below: &Path, bound: u64) -> Result<Vec<u8>, String> {
    let whole = shown(top, below);
    let system = |error: &io::Error| SystemError::of(error, &[&whole]).to_string();
    let parts: Vec<&OsStr> = below.iter().collect();
    let Some((file, folders)) = parts.split_last() else {
        return Err(system(&io::Error::from_raw_os_error(libc::EINVAL)));
    };
    let mut folder = opened_top(top).map_err(|error| system(&error))?;
    let mut reached = PathBuf::new();
    for part in folders {
        reached.push(part);
        let flags = libc::O_PATH | libc::O_NOFOLLOW;
        let opened = retried(|| opened_at(folder.as_fd(), &named(part)?, flags))
            .map(File::from)
            .map_err(|error| system(&error))?;
        let kind = opened
            .metadata()
            .map_err(|error| system(&error))?
            .file_type();
        if kind.is_symlink() {
            return Err(linked(&reached));
        }
        if !kind.is_dir() {
            return Err(system(&io::Error::from_raw_os_error(libc::ENOTDIR)));
        }
        folder = opened.into();
    }
    reached.push(file);
    read_leaf(folder.as_fd(), file, &reached, &whole, bound)
}

fn opened_top(top: &Path) -> io::Result<OwnedFd> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open(shown(top, Path::new("")))
        .map(OwnedFd::from)
}

fn linked(reached: &Path) -> String {
    format!("{} is a symbolic link", Text::from_os(reached.as_os_str()))
}

fn read_leaf(
    folder: BorrowedFd<'_>,
    name: &OsStr,
    reached: &Path,
    whole: &Path,
    bound: u64,
) -> Result<Vec<u8>, String> {
    let system = |error: &io::Error| SystemError::of(error, &[whole]).to_string();
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    let opened = match retried(|| opened_at(folder, &named(name)?, flags)) {
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return Err(linked(reached)),
        Err(error) => return Err(system(&error)),
        Ok(opened) => File::from(opened),
    };
    let status = opened.metadata().map_err(|error| system(&error))?;
    if status.is_dir() {
        return Err(system(&io::Error::from_raw_os_error(libc::EISDIR)));
    }
    if !status.is_file() {
        return Err(format!(
            "{} is no regular file",
            Text::from_os(reached.as_os_str())
        ));
    }
    let larger = format!("larger than {bound} bytes");
    if status.len() > bound {
        return Err(larger);
    }
    match bounded(&opened, bound, status.len()) {
        Ok(Some(bytes)) => Ok(bytes),
        Ok(None) => Err(larger),
        Err(error) => Err(SystemError::of(&error, &[]).to_string()),
    }
}

fn named(part: &OsStr) -> io::Result<CString> {
    CString::new(part.as_bytes()).map_err(io::Error::from)
}

/// `read_evidence` returns the bytes of the regular file at `below` under the directory `top`, read as
/// [`read_json`] reads its file, up to [`READ_BOUND`] bytes, or the words of the refusal.
pub(super) fn read_evidence(top: &Path, below: &Path) -> Result<Vec<u8>, String> {
    read_below(top, below, READ_BOUND)
}

fn retried(open: impl Fn() -> io::Result<OwnedFd>) -> io::Result<OwnedFd> {
    loop {
        match open() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            outcome => return outcome,
        }
    }
}

/// `bounded` returns `None` where more than `bound` bytes remain from the file's offset, and otherwise
/// the remaining bytes. `expected` affects only the initial reservation: `bounded` requests
/// `min(expected, bound) + 1` bytes, capped at the smaller of `u64::MAX` and `usize::MAX`.
fn bounded(file: &File, bound: u64, expected: u64) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    let room = usize::try_from(expected.min(bound).saturating_add(1)).unwrap_or(usize::MAX);
    let _ = bytes.try_reserve_exact(room);
    file.take(bound.saturating_add(1)).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= bound).then_some(bytes))
}

/// `read_json` reads the file at the relative path `below` under `top` and returns its JSON value with
/// the SHA-256 digest of the bytes read. It decodes the bytes as strict UTF-8, reads `\r\n` and `\r` as
/// `\n`, and parses the text with [`json::parse_unique`].
///
/// # Errors
///
/// `read_json` reports `unreadable <path>: <words>`, with the path from `shown(top, below)`. For a
/// repeated member the words are `the object repeats [<names>]`, the repeated names of the first object
/// to close that repeats one, sorted and each written as `repr` writes a text; for a link below the top
/// `<path below the top> is a symbolic link`; for an entry that is neither a regular file nor a directory
/// `<path below the top> is no regular file`; for a file past [`READ_BOUND`] `larger than <bound>
/// bytes`; for a document that [`json::parse_unique`] takes and that nests arrays and objects deeper
/// than [`NESTING_BOUND`] `nesting deeper than the reader takes, 256 levels`; for a failed open the
/// system's error as `[Errno N] <text>: '<path>'`, and for a failed read as `[Errno N] <text>`. Bytes
/// that are no UTF-8 give `the bytes are not UTF-8 from byte <offset>`, and a text that
/// [`json::parse_unique`] refuses, one nested past [`json::MAX_DEPTH`] among them, gives that reader's
/// words.
/// `read_json` returns [`Error::Value`] when `below` is empty or holds a component other than a name.
pub fn read_json(top: &Path, below: &Path) -> Result<(Value, String), Error> {
    read_bounded(top, below, READ_BOUND)
}

fn read_bounded(top: &Path, below: &Path, bound: u64) -> Result<(Value, String), Error> {
    if below.as_os_str().is_empty()
        || !below
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(Error::Value(format!(
            "{} is no path below the top",
            Text::from_os(below.as_os_str())
        )));
    }
    let path = Text::from_os(shown(top, below).as_os_str());
    let unreadable = |words: String| tool_failure(format!("unreadable {path}: {words}"));
    let bytes = read_below(top, below, bound).map_err(unreadable)?;
    let digest = python::hexdigest(&bytes);
    let decoded = String::from_utf8(bytes).map_err(|error| {
        unreadable(format!(
            "the bytes are not UTF-8 from byte {}",
            error.utf8_error().valid_up_to()
        ))
    })?;
    let value = json::parse_unique(&text::newlines(decoded)).map_err(|error| {
        unreadable(match error {
            UniqueError::Syntax(error) => error.to_string(),
            UniqueError::Repeated(_, keys) => format!("the object repeats {}", repeated(&keys)),
        })
    })?;
    if deeper_than(&value, NESTING_BOUND) {
        return Err(unreadable(format!(
            "{}, {NESTING_BOUND} levels",
            json::DEPTH_REASON
        )));
    }
    Ok((value, digest))
}

/// `deeper_than` tells whether `value` nests arrays and objects more than `bound` levels, `[]` being one
/// level. `open` holds one iterator over the members of each container entered and not yet left, so its
/// length is the level of the innermost one.
fn deeper_than(value: &Value, bound: usize) -> bool {
    let Some(first) = members(value) else {
        return false;
    };
    if bound == 0 {
        return true;
    }
    let mut open = vec![first];
    while let Some(innermost) = open.last_mut() {
        let Some(member) = innermost.next() else {
            open.pop();
            continue;
        };
        let Some(inner) = members(member) else {
            continue;
        };
        if open.len() == bound {
            return true;
        }
        open.push(inner);
    }
    false
}

fn members(value: &Value) -> Option<impl Iterator<Item = &Value>> {
    let (items, object) = match value {
        Value::Array(items) => (items.as_slice(), None),
        Value::Object(object) => (&[][..], Some(object)),
        _ => return None,
    };
    Some(
        items.iter().chain(
            object
                .into_iter()
                .flat_map(|object| object.iter().map(|(_, member)| member)),
        ),
    )
}

/// `repeated` returns the names whose counts in `keys` sum to more than one, sorted by code point, as
/// `repr` writes a list of texts.
fn repeated(keys: &[(Text, usize)]) -> String {
    let mut counts: BTreeMap<&Text, usize> = BTreeMap::new();
    for (name, count) in keys {
        *counts.entry(name).or_default() += count;
    }
    let names = counts
        .into_iter()
        .filter(|&(_, count)| count > 1)
        .map(|(name, _)| name.clone());
    sorted_names(names)
}

fn sorted_names(names: impl Iterator<Item = Text>) -> String {
    let mut names: Vec<Text> = names.collect();
    names.sort();
    python::repr(&Value::Array(
        names.into_iter().map(Value::String).collect(),
    ))
}

/// `registry` reads [`REGISTRY`] under `top` through [`read_json`] and returns its object with the digest
/// of its bytes.
///
/// # Errors
///
/// `registry` returns each error of [`read_json`], and reports `<path> holds <type name>, not a JSON
/// object` for other JSON values, using Python's type name.
pub fn registry(top: &Path) -> Result<(Object, String), Error> {
    match read_json(top, Path::new(REGISTRY))? {
        (Value::Object(declared), digest) => Ok((declared, digest)),
        (other, _) => Err(tool_failure(format!(
            "{} holds {}, not a JSON object",
            Text::from_os(shown(top, Path::new(REGISTRY)).as_os_str()),
            python::type_name(&other)
        ))),
    }
}

/// `model_files` returns the paths `<top>/tla/<name>` of the entries of `<top>/tla` whose names end in
/// `.tla` or `.cfg`, regardless of entry type. The result always includes `<top>/tla/check.py` and is
/// sorted by name. A `tla` that is absent, is no directory, or whose listing is denied gives `check.py`
/// alone.
///
/// # Errors
///
/// `model_files` returns [`Error::Os`] when the metadata lookup for `tla` fails with an error other than
/// `ENOENT`, `ENOTDIR`, `EBADF` or `ELOOP`, or its listing fails with an error other than `EACCES` or
/// `EPERM`; its text is `[Errno N] <text>: '<top>/tla'`.
pub fn model_files(top: &Path) -> Result<Vec<PathBuf>, Error> {
    let folder = top.join(MODELS);
    let names = match fs::metadata(&folder) {
        Ok(status) if status.is_dir() => listed(&folder),
        Ok(_) => Ok(Vec::new()),
        Err(error) if missing(&error) => Ok(Vec::new()),
        Err(error) => Err(error),
    }
    .map_err(|error| os_error(&error, &shown(top, Path::new(MODELS))))?;
    Ok(with_runner(names)
        .into_iter()
        .map(|name| folder.join(name))
        .collect())
}

/// `os_error` is an [`Error::Os`] of the kind of `error` whose text is Python's `str` of the `OSError`
/// of a call on `path`, `[Errno N] <text>: '<path>'`. The returned error's `raw_os_error` is `None`;
/// its payload is the [`SystemError`], whose `errno` gives the number.
fn os_error(error: &io::Error, path: &Path) -> Error {
    Error::Os(io::Error::new(
        error.kind(),
        SystemError::of(error, &[path]),
    ))
}

pub(super) fn missing(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::ENOENT | libc::ENOTDIR | libc::EBADF | libc::ELOOP)
    )
}

fn with_runner(mut names: Vec<OsString>) -> Vec<OsString> {
    names.push(OsStr::new(RUNNER).to_owned());
    names.sort_by_cached_key(|name| Text::from_os(name));
    names
}

/// `listed` returns the names in `folder` that end in `.tla` or `.cfg`, and none where the listing is
/// denied at its start or at an entry.
fn listed(folder: &Path) -> io::Result<Vec<OsString>> {
    let denied = |error: &io::Error| error.kind() == io::ErrorKind::PermissionDenied;
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if denied(&error) => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut names = Vec::new();
    for entry in entries {
        let name = match entry {
            Ok(entry) => entry.file_name(),
            Err(error) if denied(&error) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        if name.as_bytes().ends_with(b".tla") || name.as_bytes().ends_with(b".cfg") {
            names.push(name);
        }
    }
    Ok(names)
}

/// `model_digests` reads each file [`model_files`] lists, in that order, once, and returns a [`Model`]
/// for each file with its name, SHA-256 digest and bytes. When `tla` opens as a directory,
/// `model_digests` keeps its descriptor for the listing and the file reads, so the names and the bytes
/// come from one folder. The listing reads `/proc/thread-self/fd/<fd>`, where `<fd>` is that descriptor;
/// on a host without `/proc` the status of that path fails, and `model_digests` reports `a committed
/// model is unreadable: [Errno 2] No such file or directory: '/proc/thread-self/fd/<fd>'`.
///
/// # Errors
///
/// `model_digests` reports `a committed model is unreadable: <words>`. `<words>` is `tla is a symbolic
/// link` for a link at `tla`, the same reason as [`read_json`] for a failed read, a link, an entry that
/// is no regular file or a file past [`READ_BOUND`]. Where the lookup of `tla` fails with `ENOENT`,
/// `ENOTDIR`, `EBADF` or `ELOOP`, or finds no directory, the words are that error, or `ENOTDIR`,
/// written for `<top>/tla/check.py`, the one file the listing then holds. A listing its permissions deny
/// leaves `tla/check.py` alone to read; another error of the lookup or the listing names `<top>/tla`.
/// Each file opens on the descriptor of `tla`, so where `<top>` is within the system's limit of 4,095
/// bytes and `<top>/tla/<name>` passes it, `model_digests` reads the file, or reports `[Errno 2]` for a
/// missing `tla`.
pub fn model_digests(top: &Path) -> Result<Vec<Model>, Error> {
    digests(top, READ_BOUND)
}

fn digests(top: &Path, bound: u64) -> Result<Vec<Model>, Error> {
    let unreadable =
        |words: String| tool_failure(format!("a committed model is unreadable: {words}"));
    let folder = shown(top, Path::new(MODELS));
    let system = |error: &io::Error| unreadable(SystemError::of(error, &[&folder]).to_string());
    let opened = opened_top(top).and_then(|above| {
        retried(|| opened_at(above.as_fd(), c"tla", libc::O_PATH | libc::O_NOFOLLOW))
    });
    let models = match opened {
        Err(error) if missing(&error) => return Err(runner_alone(top, error.raw_os_error())),
        Err(error) => return Err(system(&error)),
        Ok(opened) => {
            let models = File::from(opened);
            let kind = models
                .metadata()
                .map_err(|error| system(&error))?
                .file_type();
            if kind.is_symlink() {
                return Err(unreadable(linked(Path::new(MODELS))));
            }
            if !kind.is_dir() {
                return Err(runner_alone(top, Some(libc::ENOTDIR)));
            }
            models
        }
    };
    held_models(top, &models, bound)
}

/// `runner_alone` reports a read error for `tla/check.py`, the sole entry [`model_files`] lists when
/// `tla` is missing or is not a directory. A missing lookup supplies its errno (`ENOENT` by default); a
/// successful lookup of a non-directory supplies `ENOTDIR`. The error names `<top>/tla/check.py`.
fn runner_alone(top: &Path, errno: Option<i32>) -> Error {
    let path = shown(top, &Path::new(MODELS).join(RUNNER));
    let error = io::Error::from_raw_os_error(errno.unwrap_or(libc::ENOENT));
    tool_failure(format!(
        "a committed model is unreadable: {}",
        SystemError::of(&error, &[&path])
    ))
}

/// `held_models` lists the folder `models` holds and reads each model through that descriptor. The
/// listing opens `/proc/thread-self/fd/<fd>`. If the metadata lookup of that path fails, `held_models`
/// returns an error that names it; a listing its permissions deny gives `tla/check.py` alone.
fn held_models(top: &Path, models: &File, bound: u64) -> Result<Vec<Model>, Error> {
    let unreadable =
        |words: String| tool_failure(format!("a committed model is unreadable: {words}"));
    let listing = PathBuf::from(format!("/proc/thread-self/fd/{}", models.as_raw_fd()));
    fs::metadata(&listing)
        .map_err(|error| unreadable(SystemError::of(&error, &[&listing]).to_string()))?;
    let names = listed(&listing).map_err(|error| {
        unreadable(SystemError::of(&error, &[&shown(top, Path::new(MODELS))]).to_string())
    })?;
    with_runner(names)
        .iter()
        .map(|name| {
            let below = Path::new(MODELS).join(name);
            let bytes = read_leaf(models.as_fd(), name, &below, &shown(top, &below), bound);
            model(name, bytes)
        })
        .collect::<Result<_, _>>()
        .map_err(unreadable)
}

fn model(name: &OsStr, bytes: Result<Vec<u8>, String>) -> Result<Model, String> {
    let bytes = bytes?;
    Ok(Model {
        name: Text::from_os(name),
        digest: python::hexdigest(&bytes),
        bytes,
    })
}

/// `section` returns the member `name` of `registry` where it is a value of `kind`.
///
/// # Errors
///
/// `section` reports `the registry's <name> is <repr>, not a JSON <kind>` on a kind mismatch, using
/// `object` or `list` for `<kind>` and `None` for a missing member.
pub fn section<'r>(registry: &'r Object, name: &str, kind: Kind) -> Result<&'r Value, Error> {
    let value = registry.get(name);
    match (kind, value) {
        (Kind::Object, Some(found @ Value::Object(_)))
        | (Kind::List, Some(found @ Value::Array(_))) => Ok(found),
        _ => Err(tool_failure(format!(
            "the registry's {name} is {}, not a JSON {}",
            value.map_or_else(|| "None".to_owned(), python::repr),
            if kind == Kind::Object {
                "object"
            } else {
                "list"
            }
        ))),
    }
}

/// `entry` returns the registry entry `case` declares: `outcome`, the `invariants` of the configuration
/// the runner generates from `source`, its `properties` where it has any, and `distinct` where one is
/// given, in that order.
///
/// # Errors
///
/// `entry` returns the runner's errors in these classes: a refusal as [`Error::Value`], a failed open or
/// read of the base as [`Error::Os`] with the text `[Errno N] <text>: '<path>'`, a case of another shape
/// as [`Error::Type`], and a setting's name or a nonempty invariant outside `[A-Za-z_][A-Za-z0-9_]*` as
/// [`Error::Runtime`]. It reads the base by its path, once: `source`
/// starts a relative base and an absolute base replaces it, and the read follows a link, takes the
/// whole file and waits at the open of a FIFO.
pub fn entry(case: &Case, source: &Path, distinct: Option<Integer>) -> Result<Object, Error> {
    Ok(entry_of(case, &generated(case, source)?, distinct))
}

fn generated(case: &Case, source: &Path) -> Result<Checked, Error> {
    tla_check::configuration(case, source)
        .and_then(|config| tla_check::checked(&config))
        .map_err(runner)
}

fn entry_of(case: &Case, names: &Checked, distinct: Option<Integer>) -> Object {
    let mut entry = Object::new();
    entry.insert("outcome", text_value(&case.expected));
    entry.insert("invariants", texts(&names.invariants));
    if !names.properties.is_empty() {
        entry.insert("properties", texts(&names.properties));
    }
    if let Some(count) = distinct {
        entry.insert("distinct", Value::Integer(count));
    }
    entry
}

fn text_value(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn texts(items: &[String]) -> Value {
    Value::Array(items.iter().map(|item| text_value(item)).collect())
}

/// `runner` maps `Refused` to [`Error::Value`], `Type` to [`Error::Type`], and `NoStatus` and `Pattern`
/// to [`Error::Runtime`], and a failed read of `path` through [`os_error`].
pub(super) fn runner(error: tla_check::Error) -> Error {
    match error {
        tla_check::Error::Refused(sentence) => Error::Value(sentence.to_string()),
        tla_check::Error::Os { path, error } => os_error(&error, &path),
        tla_check::Error::Type(sentence) => Error::Type(sentence.to_string()),
        other @ (tla_check::Error::NoStatus(_) | tla_check::Error::Pattern(_)) => {
            Error::Runtime(other.to_string())
        }
    }
}

/// `check_entries` looks up each case of `cases` in `declared` by name, in the order of `cases`, in two
/// passes: first every entry's type, outcome and count, then every entry's lists and members against
/// [`entry`] of its case. Values compare by [`python::equal`], and a count is a JSON integer above zero.
///
/// # Errors
///
/// `check_entries` returns [`Error::Key`] when `declared` lacks a case name. It returns the errors of
/// [`entry`] in their classes, and an error of [`tla_check::completes`] in the same classes. It prefixes
/// the first tool
/// failure with `<case>: `: `the registry's entry <repr> is no JSON object`; `the registry declares
/// outcome <repr>, the runner <repr>`; `the registry pins a count on a violation` or `the registry pins
/// no count on a case that completes`; `the registry pins the count <repr>, not a positive integer`;
/// `the registry's lists <invariants> and <properties> differ from the generated configuration's
/// <invariants> and <properties>`, the registry's two values as Python's `str` writes them; and `the
/// registry's entry holds the members <names>, the generated configuration's <names>`, each list of
/// names sorted.
pub fn check_entries(declared: &Object, cases: &[Case], source: &Path) -> Result<(), Error> {
    let pins = cases
        .iter()
        .map(|case| pinned(declared, case))
        .collect::<Result<Vec<_>, _>>()?;
    for (case, pin) in cases.iter().zip(pins) {
        matches_generated(case, pin, source)?;
    }
    Ok(())
}

fn drift(case: &Case, words: String) -> Error {
    tool_failure(format!("{}: {words}", case.name))
}

/// `pinned` returns the entry of `case` in `declared` where its type, outcome and count pass, the first
/// pass of [`check_entries`].
fn pinned<'d>(declared: &'d Object, case: &Case) -> Result<&'d Object, Error> {
    let pin = declared
        .get(&case.name)
        .ok_or_else(|| Error::Key(Text::from(case.name.as_str()).repr()))?;
    let Value::Object(pin) = pin else {
        return Err(drift(
            case,
            format!(
                "the registry's entry {} is no JSON object",
                python::repr(pin)
            ),
        ));
    };
    let outcome = pin.get("outcome").unwrap_or(&Value::Null);
    if !python::equal(outcome, &text_value(&case.expected)) {
        return Err(drift(
            case,
            format!(
                "the registry declares outcome {}, the runner {}",
                python::repr(outcome),
                Text::from(case.expected.as_str()).repr()
            ),
        ));
    }
    let count = pin.get("distinct");
    if count.is_some() != tla_check::completes(case).map_err(runner)? {
        return Err(drift(
            case,
            format!(
                "the registry pins {}",
                if count.is_some() {
                    "a count on a violation"
                } else {
                    "no count on a case that completes"
                }
            ),
        ));
    }
    if let Some(count) = count
        && !matches!(count, Value::Integer(whole) if *whole > Integer::from(0u64))
    {
        return Err(drift(
            case,
            format!(
                "the registry pins the count {}, not a positive integer",
                python::repr(count)
            ),
        ));
    }
    Ok(pin)
}

/// `matches_generated` compares the lists of `pin`, then its members other than `distinct`, with the
/// entry the runner generates for `case`, the second pass of [`check_entries`].
fn matches_generated(case: &Case, pin: &Object, source: &Path) -> Result<(), Error> {
    let names = generated(case, source)?;
    let derived = entry_of(case, &names, None);
    let empty = Value::Array(Vec::new());
    let invariants = pin.get("invariants").unwrap_or(&Value::Null);
    let properties = pin.get("properties").unwrap_or(&empty);
    let generated_invariants = derived.get("invariants").unwrap_or(&empty);
    let generated_properties = derived.get("properties").unwrap_or(&empty);
    if !(python::equal(invariants, generated_invariants)
        && python::equal(properties, generated_properties))
    {
        return Err(drift(
            case,
            format!(
                "the registry's lists {} and {} differ from the generated configuration's {} and {}",
                python::str_of(invariants),
                python::str_of(properties),
                python::repr(generated_invariants),
                python::repr(generated_properties)
            ),
        ));
    }
    let held = || pin.iter().filter(|(name, _)| *name != "distinct");
    let alike = held().count() == derived.len()
        && held().all(|(name, value)| {
            name.to_str()
                .and_then(|name| derived.get(name))
                .is_some_and(|made| python::same(value, made))
        });
    if !alike {
        return Err(drift(
            case,
            format!(
                "the registry's entry holds the members {}, the generated configuration's {}",
                sorted_names(held().map(|(name, _)| name.clone())),
                sorted_names(derived.iter().map(|(name, _)| name.clone()))
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
