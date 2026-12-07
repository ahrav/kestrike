//! The TLC judge reads JSON files, the registry [`REGISTRY`] and the committed models under `tla/`. It
//! checks the registry's `cases` map against the runner's cases.
//!
//! Each read opens its file once below the caller's top. The top follows a link; every component below
//! it opens with `O_NOFOLLOW`, so a link there refuses the read. The read takes at most [`READ_BOUND`]
//! bytes through that one descriptor, and the digest, the text and the value come from those bytes.
//! The judge's own refusals are tool failures, and a missing entry of the `cases` map is
//! [`Error::Key`]. An error of the runner's library keeps its class: a refusal is [`Error::Value`], a
//! failed read [`Error::Os`], a case of another shape [`Error::Type`], and an outcome with no exit
//! status or a setting name that is an invalid pattern [`Error::Runtime`].

use std::collections::BTreeMap;
use std::ffi::{CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsFd, OwnedFd};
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
use crate::tla_check::{self, Case};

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

enum Unread {
    /// The entry at this path below the top is a symbolic link.
    Link(PathBuf),
    /// The file holds more than this many bytes.
    Bound(u64),
    System(SystemError),
}

impl Unread {
    fn words(&self) -> String {
        match self {
            Self::Link(path) => format!("{} is a symbolic link", Text::from_os(path.as_os_str())),
            Self::Bound(bound) => format!("larger than {bound} bytes"),
            Self::System(error) => error.to_string(),
        }
    }
}

/// Sentences name a file by the pure form of `top.join(below)`.
fn shown(top: &Path, below: &Path) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(&pure_os(
        top.join(below).as_os_str().as_bytes(),
    )))
}

/// `read_below` opens `top` as a directory, then each component of `below` on the descriptor of the one
/// above it with `O_NOFOLLOW`: a middle component as a path descriptor, the last for reading with
/// `O_NONBLOCK`. It reads through the last descriptor. A middle component that is a link, or a last one
/// whose open fails with `ELOOP`, gives [`Unread::Link`] with the path up to it, and a file of more than
/// `bound` bytes gives [`Unread::Bound`].
fn read_below(top: &Path, below: &Path, bound: u64) -> Result<Vec<u8>, Unread> {
    let whole = shown(top, below);
    let system = |error: &io::Error| Unread::System(SystemError::of(error, &[&whole]));
    let mut folder: OwnedFd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open(top)
        .map_err(|error| system(&error))?
        .into();
    let parts: Vec<&OsStr> = below.iter().collect();
    let mut reached = PathBuf::new();
    for (at, part) in parts.iter().enumerate() {
        reached.push(part);
        let name = CString::new(part.as_bytes()).map_err(|error| system(&error.into()))?;
        let last = at + 1 == parts.len();
        let flags = if last {
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY
        } else {
            libc::O_PATH | libc::O_NOFOLLOW
        };
        let opened = match retried(|| opened_at(folder.as_fd(), &name, flags)) {
            Err(error) if last && error.raw_os_error() == Some(libc::ELOOP) => {
                return Err(Unread::Link(reached));
            }
            Err(error) => return Err(system(&error)),
            Ok(opened) => File::from(opened),
        };
        if !last {
            let kind = opened
                .metadata()
                .map_err(|error| system(&error))?
                .file_type();
            if kind.is_symlink() {
                return Err(Unread::Link(reached));
            }
            if !kind.is_dir() {
                return Err(system(&io::Error::from_raw_os_error(libc::ENOTDIR)));
            }
        }
        folder = opened.into();
    }
    match bounded(&File::from(folder), bound) {
        Ok(Some(bytes)) => Ok(bytes),
        Ok(None) => Err(Unread::Bound(bound)),
        Err(error) => Err(system(&error)),
    }
}

fn retried(open: impl Fn() -> io::Result<OwnedFd>) -> io::Result<OwnedFd> {
    loop {
        match open() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            outcome => return outcome,
        }
    }
}

/// `bounded` returns the bytes of `file`, or `None` for a file of more than `bound` bytes. Linux opens a
/// directory for reading, and `bounded` returns `EISDIR` for one.
fn bounded(file: &File, bound: u64) -> io::Result<Option<Vec<u8>>> {
    let status = file.metadata()?;
    if status.is_dir() {
        return Err(io::Error::from_raw_os_error(libc::EISDIR));
    }
    if status.is_file() && status.len() > bound {
        return Ok(None);
    }
    let mut bytes = Vec::new();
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
/// `<path below the top> is a symbolic link`; for a file past [`READ_BOUND`] `larger than <bound>
/// bytes`; for another failed read the system's error as `[Errno N] <text>: '<path>'`. `read_json`
/// returns [`Error::Value`] when `below` is empty or holds a component other than a name.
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
    let bytes = read_below(top, below, bound).map_err(|unread| unreadable(unread.words()))?;
    let digest = python::hexdigest(&bytes);
    let decoded = std::str::from_utf8(&bytes).map_err(|error| {
        unreadable(format!(
            "the bytes are not UTF-8 from byte {}",
            error.valid_up_to()
        ))
    })?;
    let value = json::parse_unique(&text::newlines(decoded.to_owned())).map_err(|error| {
        unreadable(match error {
            UniqueError::Syntax(error) => error.to_string(),
            UniqueError::Repeated(_, keys) => format!("the object repeats {}", repeated(&keys)),
        })
    })?;
    if depth(&value) > NESTING_BOUND {
        return Err(unreadable(format!(
            "{}, {NESTING_BOUND} levels",
            json::DEPTH_REASON
        )));
    }
    Ok((value, digest))
}

/// `depth` counts the levels of arrays and objects in `value`: `[]` is one level, a scalar none.
fn depth(value: &Value) -> usize {
    let mut deepest = 0;
    let mut open = vec![(value, 1)];
    while let Some((value, level)) = open.pop() {
        let members: Box<dyn Iterator<Item = &Value>> = match value {
            Value::Array(items) => Box::new(items.iter()),
            Value::Object(object) => Box::new(object.iter().map(|(_, member)| member)),
            _ => continue,
        };
        deepest = deepest.max(level);
        open.extend(members.map(|member| (member, level + 1)));
    }
    deepest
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
/// `EPERM`.
pub fn model_files(top: &Path) -> Result<Vec<PathBuf>, Error> {
    let folder = top.join(MODELS);
    let mut names = match fs::metadata(&folder) {
        Ok(status) if status.is_dir() => listed(&folder).map_err(Error::Os)?,
        Ok(_) => Vec::new(),
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(libc::ENOENT | libc::ENOTDIR | libc::EBADF | libc::ELOOP)
            ) =>
        {
            Vec::new()
        }
        Err(error) => return Err(Error::Os(error)),
    };
    names.push(OsStr::new(RUNNER).to_owned());
    names.sort_by_key(|name| Text::from_os(name));
    Ok(names.into_iter().map(|name| folder.join(name)).collect())
}

/// `listed` returns the names in `folder` that end in `.tla` or `.cfg`, and none where the listing is
/// denied at its start or at an entry.
fn listed(folder: &Path) -> io::Result<Vec<std::ffi::OsString>> {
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

/// `model_digests` reads each file [`model_files`] lists, in that order, once through the walk of
/// [`read_json`], and returns a [`Model`] for each file with its name, SHA-256 digest and bytes.
///
/// # Errors
///
/// `model_digests` reports `a committed model is unreadable: <words>`. `<words>` gives the same reason
/// as [`read_json`] for a failed read, a link or a file past [`READ_BOUND`], and the system's error
/// naming `<top>/tla` for an [`Error::Os`] of [`model_files`].
pub fn model_digests(top: &Path) -> Result<Vec<Model>, Error> {
    digests(top, READ_BOUND)
}

fn digests(top: &Path, bound: u64) -> Result<Vec<Model>, Error> {
    let unreadable =
        |words: String| tool_failure(format!("a committed model is unreadable: {words}"));
    let files = model_files(top).map_err(|error| match error {
        Error::Os(error) => {
            unreadable(SystemError::of(&error, &[&shown(top, Path::new(MODELS))]).to_string())
        }
        other => other,
    })?;
    files
        .iter()
        .map(|path| {
            let name = path.file_name().unwrap_or_default();
            let bytes = read_below(top, &Path::new(MODELS).join(name), bound)
                .map_err(|unread| unreadable(unread.words()))?;
            Ok(Model {
                name: Text::from_os(name),
                digest: python::hexdigest(&bytes),
                bytes,
            })
        })
        .collect()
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
/// `entry` maps errors from [`tla_check::configuration`] and [`tla_check::checked`] through `runner`.
/// [`tla_check::configuration`] reads the base by its path under `source`.
pub fn entry(case: &Case, source: &Path, distinct: Option<Integer>) -> Result<Object, Error> {
    let names = tla_check::configuration(case, source)
        .and_then(|config| tla_check::checked(&config))
        .map_err(runner)?;
    let mut entry = Object::new();
    entry.insert("outcome", text_value(&case.expected));
    entry.insert("invariants", texts(&names.invariants));
    if !names.properties.is_empty() {
        entry.insert("properties", texts(&names.properties));
    }
    if let Some(count) = distinct {
        entry.insert("distinct", Value::Integer(count));
    }
    Ok(entry)
}

fn text_value(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn texts(items: &[String]) -> Value {
    Value::Array(items.iter().map(|item| text_value(item)).collect())
}

fn runner(error: tla_check::Error) -> Error {
    match error {
        tla_check::Error::Refused(sentence) => Error::Value(sentence.to_string()),
        tla_check::Error::Os { error, .. } => Error::Os(error),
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
/// `check_entries` returns [`Error::Key`] when `declared` lacks a case name. It propagates errors from
/// [`entry`] and maps errors from [`tla_check::completes`] through `runner`. It prefixes the first tool
/// failure with `<case>: `: `the registry's entry <repr> is no JSON object`; `the registry declares
/// outcome <repr>, the runner <repr>`; `the registry pins a count on a violation` or `the registry pins
/// no count on a case that completes`; `the registry pins the count <repr>, not a positive integer`;
/// `the registry's lists <invariants> and <properties> differ from the generated configuration's
/// <invariants> and <properties>`, the registry's two values as Python's `str` writes them; and `the
/// registry's entry holds the members <names>, the generated configuration's <names>`, each list of
/// names sorted.
pub fn check_entries(declared: &Object, cases: &[Case], source: &Path) -> Result<(), Error> {
    let drift = |case: &Case, words: String| tool_failure(format!("{}: {words}", case.name));
    let zero = Integer::from(0u64);
    let mut pins = Vec::with_capacity(cases.len());
    for case in cases {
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
            && !matches!(count, Value::Integer(whole) if *whole > zero)
        {
            return Err(drift(
                case,
                format!(
                    "the registry pins the count {}, not a positive integer",
                    python::repr(count)
                ),
            ));
        }
        pins.push(pin);
    }
    let empty = Value::Array(Vec::new());
    for (case, pin) in cases.iter().zip(pins) {
        let derived = entry(case, source, None)?;
        let invariants = pin.get("invariants").unwrap_or(&Value::Null);
        let properties = pin.get("properties").unwrap_or(&empty);
        let generated = derived.get("invariants").unwrap_or(&empty);
        let generated_properties = derived.get("properties").unwrap_or(&empty);
        if !(python::equal(invariants, generated)
            && python::equal(properties, generated_properties))
        {
            return Err(drift(
                case,
                format!(
                    "the registry's lists {} and {} differ from the generated configuration's {} and {}",
                    python::str_of(invariants),
                    python::str_of(properties),
                    python::repr(generated),
                    python::repr(generated_properties)
                ),
            ));
        }
        let mut listed = pin.clone();
        listed.remove("distinct");
        let (held, generated) = (member_names(&listed), member_names(&derived));
        if !python::equal(&Value::Object(listed), &Value::Object(derived)) {
            return Err(drift(
                case,
                format!(
                    "the registry's entry holds the members {held}, the generated configuration's {generated}"
                ),
            ));
        }
    }
    Ok(())
}

fn member_names(object: &Object) -> String {
    sorted_names(object.iter().map(|(name, _)| name.clone()))
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
