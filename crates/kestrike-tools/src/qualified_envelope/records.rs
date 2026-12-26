//! The readers of the install record, its output's bindings file and the artifact reference.
//!
//! Readers decode both files as UTF-8, treating `\r\n` and a lone `\r` as line ends, and a pattern
//! counts its first match, with `^` and `$` at each line's edges. A reader opens a path in pathlib's
//! pure form, which drops empty and `.` components and keeps `..`, and writes the path into its
//! sentence as its caller gave it.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{NONSPACE, compiled};
use crate::fixtures::close;
use crate::json::{self, Object, Value};
use crate::measure::sha256::is_hex;
use crate::ownership;
use crate::paths;
use crate::python::{hexdigest, repr, type_name};
use crate::text::{Text, newlines, text};

use super::refusal::{Refusal, WriterFault};

/// The members an artifact reference holds, in the order of the `lacks` sentence and of the reference
/// [`artifact_reference`] returns.
pub(super) const ARTIFACT_FIELDS: [&str; 8] = [
    "target",
    "rustflags",
    "generated",
    "header_digest",
    "generator_digest",
    "archives",
    "install",
    "source",
];

/// The patterns of the lines an install record and its bindings file record, each whose first capture
/// gives the field of [`Recorded`] of its name.
struct Patterns {
    target: Regex,
    header_digest: Regex,
    generator_digest: Regex,
    generator: Regex,
}

static RECORDED: LazyLock<Patterns> = LazyLock::new(|| Patterns {
    target: compiled(&format!(r"(?m)^Target: ({NONSPACE}+)\.")),
    header_digest: compiled(r"(?m)^Header digest: ([0-9a-f]{64})$"),
    generator_digest: compiled(r"(?m)^// Generator digest: ([0-9a-f]{64})$"),
    generator: compiled(r"(?m)^// (bindgen [^\n]*)$"),
});

/// The line of an install record that names its generated output.
static OUTPUT: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?m)^Output: ({NONSPACE}+)$")));

/// A line of the controlled native build's lineage in an install record.
pub(super) static LINEAGE_LINE: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?m)^(Source|Patches): (.*)$"));

/// Each matching line measures a single build.
static MEASUREMENT_LINE: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?m)^(Build inputs|Compilers|Configure|Archive): "));

const INSTALLS: &str = "crates/spdk-sys/src/generated/installs";
const OUTPUTS: &str = "crates/spdk-sys/src/generated/outputs";

/// The member of an artifact reference that holds the SHA-256 of its install's archive rows.
const ARCHIVE_ROWS_DIGEST: &str = "archives_sha256";

/// The target and header digest an install record records, and the generator digest and generator
/// line its output's bindings file records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Recorded {
    pub(super) target: Text,
    pub(super) header_digest: Text,
    pub(super) generator_digest: Text,
    pub(super) generator: Text,
}

/// An artifact reference whose members are each a nonempty text, with the committed install record it
/// names under the top's installs directory and the bindings file of the output that record's
/// `Output` line names, both as pure paths. The output's name joins the outputs directory as written,
/// so an absolute name or a `..` step can place the bindings file outside the top. `rows` holds the
/// reference's optional `archives_sha256` digest.
#[derive(Clone, Debug)]
pub(super) struct Artifact {
    reference: Object,
    record: Text,
    bindings: Text,
    rows: Option<Text>,
}

impl Artifact {
    /// The members of [`ARTIFACT_FIELDS`], in that order.
    pub(super) fn into_reference(self) -> Object {
        self.reference
    }

    pub(super) fn record(&self) -> &Text {
        &self.record
    }

    pub(super) fn bindings(&self) -> &Text {
        &self.bindings
    }

    pub(super) fn archive_rows_digest(&self) -> Option<&Text> {
        self.rows.as_ref()
    }

    /// # Panics
    ///
    /// `member` panics if `reference` lacks `name` or its value is not a `Value::String`;
    /// [`artifact_reference`] fills each name of [`ARTIFACT_FIELDS`] with a text.
    pub(super) fn member(&self, name: &str) -> &Text {
        match self.reference.get(name) {
            Some(Value::String(member)) => member,
            _ => panic!("an artifact reference holds the text {name}"),
        }
    }
}

/// The root of `path` and its components, with empty and `.` components dropped.
fn parts(path: &Text) -> (&'static str, Vec<Text>) {
    let mut names = vec![Text::new()];
    for code in path.code_points() {
        if code == u32::from(b'/') {
            names.push(Text::new());
        } else if let Some(name) = names.last_mut() {
            name.push_code_point(code)
                .expect("a code point of a text lies at or below U+10FFFF");
        }
    }
    names.retain(|name| !name.is_empty() && *name != ".");
    (paths::root(path.as_bytes()), names)
}

fn assembled(root: &str, names: &[Text]) -> Text {
    match (root, names) {
        ("", []) => Text::from("."),
        ("", names) => Text::join("/", names),
        (root, names) => {
            let mut assembled = Text::from(root);
            assembled.push_text(&Text::join("/", names));
            assembled
        }
    }
}

pub(super) fn pure(path: &Text) -> Text {
    let (root, names) = parts(path);
    assembled(root, &names)
}

fn joined(base: &Text, name: &Text) -> Text {
    if name.as_bytes().first() == Some(&b'/') {
        return pure(name);
    }
    let (root, mut names) = parts(base);
    names.extend(parts(name).1);
    assembled(root, &names)
}

pub(super) fn parent(path: &Text) -> Text {
    let (root, mut names) = parts(path);
    names.pop();
    assembled(root, &names)
}

/// The directory of the committed install records under `top`.
fn installs(top: &Path) -> Text {
    joined(&Text::from_os(top.as_os_str()), &Text::from(INSTALLS))
}

/// The directory of the generated outputs under `top`.
fn outputs(top: &Path) -> Text {
    joined(&Text::from_os(top.as_os_str()), &Text::from(OUTPUTS))
}

/// The bytes of `path` as a file system path, or `None` where `path` holds a NUL or a surrogate that
/// [`Text::to_os`] refuses.
fn os_path(path: &Text) -> Option<PathBuf> {
    let os = path.to_os()?;
    (!os.as_bytes().contains(&0)).then(|| PathBuf::from(os))
}

pub(super) enum Unread {
    Os(io::Error),
    Unencodable,
    /// An allocation failure of the read's buffer, which carries no errno.
    Exhausted,
}

impl Unread {
    pub(super) fn of(error: io::Error) -> Self {
        if exhausted(&error) {
            Self::Exhausted
        } else {
            Self::Os(error)
        }
    }

    /// The sentence `unreadable [<kind> ]<path>: <error>` for a failed read, or the fault of a path the
    /// file system cannot encode or of a buffer it could not allocate.
    pub(super) fn refusal(self, path: &Text, kind: Option<&str>) -> Refusal {
        match self {
            Self::Os(error) => unreadable(kind, path, &error.to_string()),
            Self::Unencodable => WriterFault::Unencodable { path: path.clone() }.into(),
            Self::Exhausted => WriterFault::Exhausted { path: path.clone() }.into(),
        }
    }
}

fn unreadable(kind: Option<&str>, path: &Text, reason: &str) -> Refusal {
    let head = match kind {
        Some(kind) => text!("unreadable ", kind, " "),
        None => Text::from("unreadable "),
    };
    Refusal::Sentence(text!(head, path, ": ", reason))
}

/// An allocation failure of a read's buffer carries no errno, where the system's `ENOMEM` carries one
/// and reads as an ordinary failed read.
pub(super) fn exhausted(error: &io::Error) -> bool {
    error.raw_os_error().is_none() && error.kind() == io::ErrorKind::OutOfMemory
}

/// `read_whole` reads the file at `path` through one descriptor and closes it once; a failed close
/// takes the place of the read's outcome.
pub(super) fn read_whole(path: &Path) -> io::Result<Vec<u8>> {
    read_closed(path, close)
}

pub(super) fn read_closed(
    path: &Path,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut read = Vec::new();
    let outcome = file.read_to_end(&mut read).map(|_| read);
    close(file)?;
    outcome
}

fn read_bytes(path: &Text) -> Result<Vec<u8>, Unread> {
    let opened = os_path(&pure(path)).ok_or(Unread::Unencodable)?;
    read_whole(&opened).map_err(Unread::of)
}

/// `read_text` returns `None` where the bytes are no UTF-8 and translates the line ends of the rest.
fn read_text(path: &Text) -> Result<Option<String>, Unread> {
    Ok(String::from_utf8(read_bytes(path)?).map(newlines).ok())
}

/// The JSON value at `path`, or the sentence `unreadable <what> <path>: <reason>` where the read fails
/// with an OS error, the path is unencodable, or the bytes are no UTF-8 or no JSON. A buffer of the
/// read or a reservation of the JSON reader that finds no room gives [`WriterFault::Exhausted`].
pub(super) fn read_json(path: &Text, what: &str) -> Result<Value, Refusal> {
    read_json_bounded(path, what, None)
}

pub(super) fn read_json_bounded(
    path: &Text,
    what: &str,
    limit: Option<usize>,
) -> Result<Value, Refusal> {
    let unreadable = |reason: &str| unreadable(Some(what), path, reason);
    let exhausted = || WriterFault::Exhausted { path: path.clone() }.into();
    let read = match read_text(path) {
        Ok(Some(read)) => read,
        Ok(None) => return Err(unreadable("the bytes are no UTF-8")),
        Err(Unread::Os(error)) => return Err(unreadable(&error.to_string())),
        Err(Unread::Unencodable) => {
            return Err(unreadable(
                "the path holds a code point the file system cannot encode",
            ));
        }
        Err(Unread::Exhausted) => return Err(exhausted()),
    };
    let parsed = json::try_parse(&read).map_err(|_| exhausted())?;
    if let Some(limit) = limit
        && match &parsed {
            Ok(_) => exceeds_depth(&read, limit),
            Err(error) => error.reason() == json::DEPTH_REASON,
        }
    {
        let path = crate::text::escaped(&path.to_string());
        return Err(Refusal::Sentence(Text::from(format!(
            "unreadable {what} {path}: JSON nesting exceeds {limit} levels"
        ))));
    }
    parsed.map_err(|error| unreadable(&error.to_string()))
}

/// The validated text includes every value of a repeated key.
fn exceeds_depth(valid: &str, limit: usize) -> bool {
    let mut bytes = valid.bytes();
    let (mut depth, mut quoted) = (0, false);
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' if quoted => {
                bytes.next();
            }
            b'"' => quoted = !quoted,
            b'[' | b'{' if !quoted => {
                depth += 1;
                if depth > limit {
                    return true;
                }
            }
            b']' | b'}' if !quoted => depth -= 1,
            _ => (),
        }
    }
    false
}

/// `read_record` refuses with `unreadable <kind> <path>: <error>` where the read fails. A path the
/// file system cannot encode, a buffer it could not allocate and bytes that are no UTF-8 give
/// [`WriterFault::Unencodable`], [`WriterFault::Exhausted`] and [`WriterFault::Undecoded`].
fn read_record(path: &Text, kind: &str) -> Result<String, Refusal> {
    match read_text(path) {
        Ok(Some(read)) => Ok(read),
        Ok(None) => Err(WriterFault::Undecoded { path: path.clone() }.into()),
        Err(unread) => Err(unread.refusal(path, Some(kind))),
    }
}

/// The SHA-256 of the bytes of `path`, read whole, as 64 lowercase hexadecimal digits.
///
/// # Errors
///
/// `sha256` refuses with `unreadable <path>: <error>` where the read fails, and faults for a path the
/// file system cannot encode and for a buffer it could not allocate.
pub(super) fn sha256(path: &Text) -> Result<Text, Refusal> {
    read_bytes(path)
        .map(|bytes| Text::from(hexdigest(&bytes)))
        .map_err(|unread| unread.refusal(path, None))
}

/// Whether `path` in pure form, links followed, names a regular file. `is_file` returns `false` for a
/// path the file system cannot encode and for a lookup that fails with `ENOENT`, `ENOTDIR`, `EBADF` or
/// `ELOOP`; another lookup error gives [`WriterFault::Unchecked`].
pub(super) fn is_file(path: &Text) -> Result<bool, Refusal> {
    let Some(looked_up) = os_path(&pure(path)) else {
        return Ok(false);
    };
    ownership::is_file(&looked_up).map_err(|error| {
        WriterFault::Unchecked {
            path: path.clone(),
            error: error.error().to_string(),
        }
        .into()
    })
}

/// The first capture of `pattern` in `read`, or the sentence `<path> records no <name> line`.
fn captured(read: &str, path: &Text, pattern: &Regex, name: &str) -> Result<Text, Refusal> {
    match pattern.captures(read) {
        Some(found) => Ok(Text::from(&found[1])),
        None => Err(Refusal::Sentence(text!(
            path,
            " records no ",
            name,
            " line"
        ))),
    }
}

/// The lines of [`RECORDED`] in the install record at `record` and the bindings file at `bindings`,
/// read in that order: the target and the header digest of the record, then the generator digest and
/// the generator of the bindings.
///
/// # Errors
///
/// `recorded` refuses with `unreadable <kind> <path>: <error>` where a read fails and with
/// `<path> records no <name> line` for the first line it misses, and returns the faults of
/// [`read_record`]: [`WriterFault::Unencodable`], [`WriterFault::Exhausted`] and
/// [`WriterFault::Undecoded`].
pub(super) fn recorded(record: &Text, bindings: &Text) -> Result<Recorded, Refusal> {
    let patterns = &*RECORDED;
    let read = read_record(record, "record")?;
    let target = captured(&read, record, &patterns.target, "target")?;
    let header_digest = captured(&read, record, &patterns.header_digest, "header digest")?;
    let read = read_record(bindings, "bindings")?;
    Ok(Recorded {
        target,
        header_digest,
        generator_digest: captured(
            &read,
            bindings,
            &patterns.generator_digest,
            "generator digest",
        )?,
        generator: captured(&read, bindings, &patterns.generator, "generator")?,
    })
}

/// `lineage` returns `identity` if it matches the install record's lineage identity: the SHA-256 of
/// the record's bytes if its text matches [`LINEAGE_LINE`], or `unrecorded` otherwise.
/// `lineage` rejects [`MEASUREMENT_LINE`] lines because they measure a single build. A record with a
/// lineage line must hold `Source` and `Patches` once each, with a value other than `unrecorded` or
/// `stale`.
pub(super) fn lineage(record: &Text, identity: &Text) -> Result<Text, Refusal> {
    let bytes = read_bytes(record).map_err(|unread| unread.refusal(record, Some("record")))?;
    let digest = hexdigest(&bytes);
    let Ok(read) = String::from_utf8(bytes).map(newlines) else {
        return Err(WriterFault::Undecoded {
            path: record.clone(),
        }
        .into());
    };
    if let Some(found) = MEASUREMENT_LINE.captures(&read) {
        let kind: &str = &found[1];
        return Err(Refusal::Sentence(text!(
            record,
            " holds a line that starts with ",
            kind,
            ", which measures one build; a record's lineage holds Source and Patches alone"
        )));
    }
    let mut held = [(0_usize, ""); 2];
    for found in LINEAGE_LINE.captures_iter(&read) {
        let (_, [kind, value]) = found.extract();
        let (count, first) = &mut held[usize::from(kind == "Patches")];
        if *count == 0 {
            *first = value;
        }
        *count = count.saturating_add(1);
    }
    let recorded = held.iter().any(|(count, _)| *count > 0);
    for (kind, (count, first)) in ["Source", "Patches"].iter().zip(held) {
        let held = match (count, first) {
            _ if !recorded => break,
            (1, "" | "unrecorded" | "stale") => text!("a ", *kind, " line that names no value"),
            (1, _) => continue,
            _ => text!(count.to_string(), " lines that start with ", *kind),
        };
        return Err(Refusal::Sentence(text!(
            record,
            " holds ",
            held,
            "; a record's lineage holds Source and Patches once each"
        )));
    }
    let expected = if recorded {
        Text::from(digest)
    } else {
        Text::from("unrecorded")
    };
    if *identity != expected {
        return Err(Refusal::Sentence(text!(
            "the lineage ",
            identity,
            " is not ",
            expected,
            ", the identity of ",
            record,
            "; the record is stale"
        )));
    }
    Ok(expected)
}

/// The bindings file of the output that the `Output` line of the install record at `record` names,
/// joined to `outputs` as written. An absolute name or a `..` component can resolve outside `outputs`.
///
/// # Errors
///
/// `output_bindings` refuses with `<record> records no output line` and with
/// `<record> names the output <name>, which <outputs> lacks` where the joined path names no regular
/// file, and returns the faults of [`read_record`] and of [`is_file`].
fn output_bindings(record: &Text, outputs: &Text) -> Result<Text, Refusal> {
    let read = read_record(record, "record")?;
    let Some(line) = OUTPUT.captures(&read) else {
        return Err(Refusal::Sentence(text!(record, " records no output line")));
    };
    let output = Text::from(&line[1]);
    let bindings = joined(&joined(outputs, &output), &Text::from("bindings.rs"));
    if !is_file(&bindings)? {
        return Err(Refusal::Sentence(text!(
            record,
            " names the output ",
            output,
            ", which ",
            outputs,
            " lacks"
        )));
    }
    Ok(bindings)
}

/// `artifact_reference` checks the reference at `path` against the committed install record its
/// `generated` names under `top` and that record's output: every member of [`ARTIFACT_FIELDS`] a
/// nonempty text, `generated` one file name of a regular file, and `header_digest` and
/// `generator_digest` equal to the ones [`recorded`] reads.
///
/// # Errors
///
/// `artifact_reference` reports the first failure in this order:
///
/// 1. `unreadable artifact reference <path>: <reason>` if [`reference_document`] refuses the
///    file.
/// 2. `the artifact reference <path> lacks <names>`.
/// 3. `the artifact reference names install record <name>, which <installs> lacks`.
/// 4. The refusals of [`output_bindings`] and then of [`recorded`].
/// 5. `the artifact's <member> <value> differs from the committed <digest> in <file>`.
/// 6. `the artifact reference <path> holds an archives_sha256 that is no SHA-256 digest` when
///    `archives_sha256` is present and its value fails the 64-digit lowercase hexadecimal check.
///
/// `artifact_reference` faults if the JSON root is an array, a string, a number, a boolean or null,
/// and propagates the faults of the readers it calls.
pub(super) fn artifact_reference(path: &Text, top: &Path) -> Result<Artifact, Refusal> {
    let document = reference_document(path)?;
    let Value::Object(mut document) = document else {
        return Err(WriterFault::Reference {
            path: path.clone(),
            found: type_name(&document),
        }
        .into());
    };
    let missing: Vec<Value> = ARTIFACT_FIELDS
        .iter()
        .filter(|name| field(&document, name).is_none())
        .map(|name| Value::String(Text::from(*name)))
        .collect();
    if !missing.is_empty() {
        return Err(Refusal::Sentence(text!(
            "the artifact reference ",
            path,
            " lacks ",
            repr(&Value::Array(missing))
        )));
    }
    let filled = |name: &str| {
        field(&document, name).expect("every member is a nonempty text behind the check")
    };
    let name = filled("generated");
    let installs = installs(top);
    let lacked = || {
        Refusal::Sentence(text!(
            "the artifact reference names install record ",
            name.repr(),
            ", which ",
            installs,
            " lacks"
        ))
    };
    if *name == "." || *name == ".." || name.as_bytes().contains(&b'/') {
        return Err(lacked());
    }
    let record = joined(&installs, name);
    if !is_file(&record)? {
        return Err(lacked());
    }
    let bindings = output_bindings(&record, &outputs(top))?;
    let found = recorded(&record, &bindings)?;
    for (member, committed, source) in [
        ("header_digest", &found.header_digest, &record),
        ("generator_digest", &found.generator_digest, &bindings),
    ] {
        let written = filled(member);
        if written != committed {
            return Err(Refusal::Sentence(text!(
                "the artifact's ",
                member,
                " ",
                written,
                " differs from the committed ",
                committed,
                " in ",
                source
            )));
        }
    }
    let rows = rows_digest(&document, path)?;
    let mut reference = Object::new();
    for name in ARTIFACT_FIELDS {
        let member = document
            .remove(name)
            .expect("every member stands behind the check");
        reference.insert(name, member);
    }
    Ok(Artifact {
        reference,
        record,
        bindings,
        rows,
    })
}

/// `document` supplies the artifact reference; `path` identifies it in diagnostics.
///
/// # Errors
///
/// `rows_digest` refuses with
/// `the artifact reference <path> holds an archives_sha256 that is no SHA-256 digest` when
/// `archives_sha256` is present and its value fails the 64-digit lowercase hexadecimal check.
fn rows_digest(document: &Object, path: &Text) -> Result<Option<Text>, Refusal> {
    match document.get(ARCHIVE_ROWS_DIGEST) {
        None => Ok(None),
        Some(Value::String(digest)) if digest.to_str().is_some_and(is_hex) => {
            Ok(Some(digest.clone()))
        }
        Some(_) => Err(Refusal::Sentence(text!(
            "the artifact reference ",
            path,
            " holds an archives_sha256 that is no SHA-256 digest"
        ))),
    }
}

/// Archive-rows files and artifact references share a 1 GiB size limit.
const REGULAR_BYTES_MAX: u64 = 1 << 30;

/// `O_NONBLOCK` lets `read_regular` open a FIFO without waiting for a writer. The descriptor
/// check applies to the file actually opened.
pub(super) fn read_regular(path: &Text, limit: u64) -> Result<Vec<u8>, Unread> {
    let named = os_path(&pure(path)).ok_or(Unread::Unencodable)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(&named)
        .map_err(Unread::of)?;
    let other = |words: String| Unread::Os(io::Error::other(words));
    if !file.metadata().map_err(Unread::of)?.is_file() {
        return Err(other("it is no regular file".to_owned()));
    }
    let mut read = Vec::new();
    let taken = (&file).take(limit.saturating_add(1)).read_to_end(&mut read);
    close(file).map_err(Unread::of)?;
    taken.map_err(Unread::of)?;
    if u64::try_from(read.len()).is_ok_and(|held| held <= limit) {
        Ok(read)
    } else {
        Err(other(format!("it holds more than {limit} bytes")))
    }
}

/// `reference_document` parses the artifact reference at `path` as JSON.
fn reference_document(path: &Text) -> Result<Value, Refusal> {
    let what = Some("artifact reference");
    let unreadable = |reason: &str| unreadable(what, path, reason);
    let bytes = read_regular(path, REGULAR_BYTES_MAX).map_err(|unread| match unread {
        Unread::Unencodable => {
            unreadable("the path holds a code point the file system cannot encode")
        }
        other => other.refusal(path, what),
    })?;
    let Ok(read) = String::from_utf8(bytes).map(newlines) else {
        return Err(unreadable("the bytes are no UTF-8"));
    };
    let exhausted = || WriterFault::Exhausted { path: path.clone() };
    json::try_parse(&read)
        .map_err(|_| exhausted())?
        .map_err(|error| unreadable(&error.to_string()))
}

pub(super) fn reference_rows_digest(path: &Text) -> Result<Option<Text>, Refusal> {
    match reference_document(path)? {
        Value::Object(document) => rows_digest(&document, path),
        other => Err(WriterFault::Reference {
            path: path.clone(),
            found: type_name(&other),
        }
        .into()),
    }
}

/// `row_name` returns the archive name of a row: `Archive: `, an optional backslash, a SHA-256
/// digest, two spaces and a nonempty name that holds no carriage return.
fn row_name(line: &[u8]) -> Option<&[u8]> {
    let sum = line.strip_prefix(b"Archive: ")?;
    let sum = sum.strip_prefix(b"\\").unwrap_or(sum);
    let (digest, rest) = sum.split_at_checked(64)?;
    let name = rest.strip_prefix(b"  ")?;
    let digest = std::str::from_utf8(digest).is_ok_and(is_hex);
    (digest && !name.is_empty() && !name.contains(&b'\r')).then_some(name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowsGap {
    Empty,
    Unended,
    NoRow(usize),
    Repeated(usize),
}

impl RowsGap {
    pub fn sentence(self, what: &Text) -> Text {
        match self {
            Self::Empty => text!(what, " holds no Archive row"),
            Self::Unended => text!(what, " ends in a line without its line feed"),
            Self::NoRow(at) => text!("line ", at, " of ", what, " is no Archive row"),
            Self::Repeated(at) => text!(
                "line ",
                at,
                " of ",
                what,
                " names an archive that an earlier row names"
            ),
        }
    }
}

/// An archive-rows file holds one or more rows of [`row_name`]'s form, each ended by one line
/// feed and each naming a distinct archive. A line number of a [`RowsGap`] counts from 1.
pub fn archive_rows_gap(bytes: &[u8]) -> Option<RowsGap> {
    if bytes.is_empty() {
        return Some(RowsGap::Empty);
    }
    let Some(rows) = bytes.strip_suffix(b"\n") else {
        return Some(RowsGap::Unended);
    };
    let mut names = HashSet::new();
    for (index, line) in rows.split(|byte| *byte == b'\n').enumerate() {
        let at = index.saturating_add(1);
        let Some(name) = row_name(line) else {
            return Some(RowsGap::NoRow(at));
        };
        if !names.insert(name) {
            return Some(RowsGap::Repeated(at));
        }
    }
    None
}

pub(super) fn archive_rows(path: &Text, measured: &Text) -> Result<Text, Refusal> {
    if !measured.to_str().is_some_and(is_hex) {
        return Err(Refusal::Sentence(text!(
            "the run measured the archive rows as ",
            measured,
            ", which is no SHA-256 digest"
        )));
    }
    let bytes = read_regular(path, REGULAR_BYTES_MAX)
        .map_err(|unread| unread.refusal(path, Some("archive rows")))?;
    let digest = Text::from(hexdigest(&bytes));
    if digest != *measured {
        return Err(Refusal::Sentence(text!(
            "the archive rows in ",
            path,
            " have the SHA-256 ",
            digest,
            ", and the run measured ",
            measured
        )));
    }
    match archive_rows_gap(&bytes) {
        Some(gap) => Err(Refusal::Sentence(gap.sentence(path))),
        None => Ok(digest),
    }
}

fn field<'a>(document: &'a Object, name: &str) -> Option<&'a Text> {
    match document.get(name) {
        Some(Value::String(field)) if !field.is_empty() => Some(field),
        _ => None,
    }
}

/// `checkout_path` returns the resolution of `path` relative to `top` where it lies under `top`, `.`
/// for `top` itself, and `path` as given otherwise. The resolution reads `path` in pure form and
/// follows links as [`paths::resolve_spelled_text`] does, keeping each component's spelling, and
/// `checkout_path` compares its root and components with those of `top` code point for code point.
///
/// # Errors
///
/// `checkout_path` faults for a path the file system cannot encode and if the resolution fails.
pub(super) fn checkout_path(path: &Text, top: &Path) -> Result<Text, Refusal> {
    let spelled = pure(path);
    if os_path(&spelled).is_none() {
        return Err(WriterFault::Unencodable { path: path.clone() }.into());
    }
    let resolved =
        paths::resolve_spelled_text(&spelled).map_err(|error| WriterFault::Unresolved {
            path: path.clone(),
            error: error.to_string(),
        })?;
    let top = Text::from_os(top.as_os_str());
    let ((root, names), (top_root, top_names)) = (parts(&resolved), parts(&top));
    Ok(match names.strip_prefix(top_names.as_slice()) {
        Some(inside) if root == top_root => assembled("", inside),
        _ => path.clone(),
    })
}
