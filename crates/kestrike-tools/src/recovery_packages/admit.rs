//! This module admits one repeat of a recovery package from its lane receipt and the two raw artifacts
//! the lane writes beside it.
//!
//! [`admit`] takes its inputs from three files, the receipt and then the raw standard output and
//! standard error. It reads each file once; the file's digest, decoded text and checks all come from
//! the bytes of that read. [`admit`] calls the caller's receipt check at most once. The checks run in a
//! fixed order, and the first refusal or fault ends the admission: [`Kind::Refused`] carries a sentence
//! of the admission's rules, and [`Kind::Fault`] carries the text of the receipt check's `Err`, a failed
//! status, read or close of an opened file, or an absent or mistyped member of
//! the receipt, the manifest or the package. A reservation that fails, for a file's bytes or for a
//! text of the admission, is a [`Refusal::unfit`], a fault that carries no sentence.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ops::Range;

#[cfg(doc)]
use super::Kind;
use super::{Injection, Line, Lines, Refusal, WITNESS, measure, verdicts};
use crate::hardware_lane::artifact_name;
use crate::hit_gate::binding::{got, member, object, read_named, under, within};
use crate::hit_gate::parse::decoded;
use crate::hit_gate::statistics::{fault, room, shown};
use crate::hit_gate::{DIGEST, Lane, integer};
use crate::json::{self, Integer, Object, UniqueError, Value};
use crate::paths;
use crate::python;
use crate::text::{Text, is_line_break, strip_str, text};

/// `parse` skips one leading UTF-8 byte order mark if present, then decodes one JSON value as
/// [`json::parse_unique`] reads it, with `NaN`, `Infinity` and `-Infinity` taken as non-finite floats.
/// The parser checks each object for duplicate keys at its closing `}`, so it reports a duplicate
/// before a later syntax error. It takes an integer token of at most [`json::MAX_INTEGER_DIGITS`]
/// digits, 4,300, where the script takes one up to the digit limit its interpreter runs under.
///
/// # Errors
///
/// `parse` returns a refusal with `<what> repeats an object key` for a duplicate key or
/// `<what> is not JSON: <reason>` for invalid UTF-8, a JSON syntax error, nesting past
/// [`json::MAX_DEPTH`] levels or an integer token of more than [`json::MAX_INTEGER_DIGITS`] digits.
/// The reason for invalid UTF-8 ends with ` from byte <offset>` and each other reason with
/// ` at byte <offset>`; the offset counts the byte order mark. `parse` returns [`Refusal::unfit`]
/// where a reservation for a container, a text or an object's keys fails.
pub fn parse(data: &[u8], what: &Text) -> Result<Value, Refusal> {
    let (skipped, decoded) = decoded(data, what)?;
    json::try_parse_unique(decoded)?.map_err(|error| match error {
        UniqueError::Repeated(..) => Refusal::refused(text!(what, " repeats an object key")),
        UniqueError::Syntax(error) => Refusal::refused(text!(
            what,
            " is not JSON: ",
            error.reason(),
            " at byte ",
            skipped + error.offset()
        )),
    })
}

/// `complete` yields the byte range of each complete line of `text`, in order and without its break:
/// the lines of [`Text::line_ranges`] whose break stands in the text up to and with its last line
/// feed. An empty line yields an empty range, and a text with no line feed yields nothing.
fn complete(text: &Text) -> impl Iterator<Item = Range<usize>> + '_ {
    let last = text.as_bytes().iter().rposition(|&byte| byte == b'\n');
    let end = last.map_or(0, |at| at + 1);
    text.line_ranges().take_while(move |line| line.end < end)
}

/// `filled` returns the bytes `range` of `text` as a text that keeps `space`, an empty buffer, as its
/// own. A buffer with capacity of at least `range.len()` needs no further allocation for the copy.
fn filled(space: Vec<u8>, text: &Text, range: Range<usize>) -> Text {
    let mut copy = Text::from(String::from_utf8(space).expect("an empty buffer is UTF-8"));
    copy.push_range(text, range);
    copy
}

/// `complete_lines` splits `text` up to and with its last line feed at each line break that
/// [`Text::splitlines`] takes, treating CR LF as one break. A text with no line feed has no line.
pub fn complete_lines(text: &Text) -> Vec<Text> {
    complete(text)
        .map(|line| filled(Vec::with_capacity(line.len()), text, line))
        .collect()
}

/// `copied` returns a copy of `text`'s byte range `range`, which starts and ends between two code
/// points, in space reserved for exactly those bytes.
///
/// # Errors
///
/// `copied` returns a [`Refusal::unfit`] if the reservation fails.
fn copied(text: &Text, range: &Range<usize>) -> Result<Text, Refusal> {
    let mut space = Vec::new();
    room(&mut space, range.len())?;
    Ok(filled(space, text, range.clone()))
}

fn prefix(name: &str) -> Text {
    Text::from(format!("observe: {name} "))
}

/// What one stream holds of one name: the count of its complete lines that start with the name's
/// prefix, and the first of them by its index among the stream's complete lines and the byte range of
/// the text behind its prefix.
#[derive(Default)]
struct Seen {
    count: usize,
    first: Option<(usize, Range<usize>)>,
}

fn scan(text: &Text, prefixes: &[Text; 4]) -> [Seen; 4] {
    let mut found: [Seen; 4] = Default::default();
    for (position, line) in complete(text).enumerate() {
        let bytes = &text.as_bytes()[line.clone()];
        for (seen, prefix) in found.iter_mut().zip(prefixes) {
            if bytes.starts_with(prefix.as_bytes()) {
                let behind = line.start + prefix.as_bytes().len()..line.end;
                seen.count += 1;
                seen.first.get_or_insert((position, behind));
            }
        }
    }
    found
}

fn observed(
    entry: &Object,
    stderr: &Text,
    name: &str,
    on_stderr: &Seen,
    on_stdout: &Seen,
) -> Result<Line, Refusal> {
    let count = on_stderr.count;
    let (Some((position, behind)), 1) = (&on_stderr.first, count) else {
        return Err(Refusal::refused(Text::from(format!(
            "the raw stderr artifact holds {count} {name} lines, not one"
        ))));
    };
    if on_stdout.count > 0 {
        return Err(Refusal::refused(Text::from(format!(
            "the raw stdout artifact holds a {name} line"
        ))));
    }
    let detail = copied(stderr, behind)?;
    let position = *position;
    let events: &[Value] = match entry.get("observed") {
        Some(Value::Array(events)) => events,
        // Iterating a text or an object yields texts, none of which is an event object.
        None | Some(Value::String(_) | Value::Object(_)) => &[],
        Some(value) => {
            return Err(fault(format!(
                "the receipt's case entry holds observed events that are no list: {}",
                shown(value)
            )));
        }
    };
    let named = Value::String(Text::from(name));
    let mut events = events.iter().filter_map(|event| match event {
        Value::Object(event) if python::equal(got(event, "name"), &named) => Some(event),
        _ => None,
    });
    let first = events.next();
    let count = usize::from(first.is_some()) + events.count();
    match (first, count) {
        (Some(event), 1) if matches!(got(event, "detail"), Value::String(recorded) if *recorded == detail) => {
            Ok(Line { detail, position })
        }
        _ => Err(Refusal::refused(Text::from(format!(
            "the receipt records {count} {name} lines, not the one the raw stderr artifact holds"
        )))),
    }
}

/// `lines` returns the line of each name of [`WITNESS`] and then of `injection`'s label, from the
/// [complete lines](complete_lines) of `stdout` and `stderr` and the receipt's case `entry`. A line's
/// position is its index among the complete lines of `stderr`. An `entry` without `observed` holds no
/// event. `lines` searches each stream backward once for its last line feed and then walks that
/// stream's lines once, keeping a count and one byte range for each name, so the storage of that
/// walk stays the same whatever the count of lines or of matches; it copies the text behind the
/// prefix of each name's one line of `stderr` once that name's stream checks pass.
///
/// # Errors
///
/// For each name in turn, `lines` returns the first applicable refusal: `stderr` holds other than one
/// complete line that starts with `observe: <name> `; a complete line of `stdout` starts with it;
/// `observed` holds other than one object of that `name`, or that object's `detail` differs from the
/// text behind the prefix. If the stream checks of a name pass, `lines` returns a [`Refusal::unfit`]
/// where the reservation for the bytes of that text fails, and then a [`Kind::Fault`] where `observed`
/// is a number, a boolean or `null`.
pub fn lines(
    entry: &Object,
    stdout: &Text,
    stderr: &Text,
    injection: Injection,
) -> Result<Lines, Refusal> {
    let [retained, residual, persisted] = WITNESS;
    let names = [retained, residual, persisted, injection.label()];
    let prefixes = names.map(prefix);
    let (on_stderr, on_stdout) = (scan(stderr, &prefixes), scan(stdout, &prefixes));
    let line = |at: usize| observed(entry, stderr, names[at], &on_stderr[at], &on_stdout[at]);
    Ok(Lines {
        retained: line(0)?,
        residual: line(1)?,
        persisted: line(2)?,
        injection: line(3)?,
    })
}

/// `Repeat` holds an admitted repeat's record, host instance and volume bindings, and build identity.
#[derive(Clone, Debug, PartialEq)]
pub struct Repeat {
    record: Object,
    bound: BTreeSet<Text>,
    identity: Object,
    receipt_digest: Text,
    stderr_digest: Text,
    authority: Text,
    coverage: Text,
}

impl Repeat {
    /// `record` holds `receipt`, `artifacts`, `measurements` and `verdicts`, in that order; `verdicts`
    /// holds the five verdicts of [`verdicts`], each `pass`, `fail <rule>` or `inconclusive`.
    pub fn record(&self) -> &Object {
        &self.record
    }

    /// `bound` holds the host instance and the volume, one member where the two are equal.
    pub fn bound(&self) -> &BTreeSet<Text> {
        &self.bound
    }

    /// `identity` holds `row`, `toolchain`, `dependencies` and `build_environment`, each `null` where
    /// the receipt records none.
    pub fn identity(&self) -> &Object {
        &self.identity
    }

    pub fn receipt_digest(&self) -> &Text {
        &self.receipt_digest
    }

    pub fn stderr_digest(&self) -> &Text {
        &self.stderr_digest
    }

    pub fn authority(&self) -> &Text {
        &self.authority
    }

    pub fn coverage(&self) -> &Text {
        &self.coverage
    }
}

fn key(name: &str) -> Value {
    Value::String(Text::from(name))
}

/// `position` is the index an integer or boolean `key` names among `count` items, counted from the end
/// where `key` is negative.
fn position(key: &Value, count: usize) -> Option<usize> {
    let index: i64 = match key {
        Value::Integer(index) => index.to_string().parse().ok()?,
        Value::Bool(flag) => i64::from(*flag),
        _ => return None,
    };
    let count = i64::try_from(count).ok()?;
    let at = if index < 0 {
        index.checked_add(count)?
    } else {
        index
    };
    usize::try_from(at).ok().filter(|_| at < count)
}

/// `subscript` reads `value[key]` as Python indexes a decoded value: an object by a text key, and an
/// array's item or a text's code point by [`position`].
///
/// # Errors
///
/// `subscript` returns a [`Kind::Fault`] naming `path` if lookup of `key` in `value` fails.
fn subscript<'a>(value: &'a Value, key: &Value, path: &str) -> Result<Cow<'a, Value>, Refusal> {
    let item = match value {
        Value::Object(object) => match key {
            Value::String(name) => object.get_text(name).map(Cow::Borrowed),
            _ => None,
        },
        Value::Array(items) => position(key, items.len()).map(|at| Cow::Borrowed(&items[at])),
        Value::String(text) => position(key, text.len()).and_then(|at| {
            let code = text.code_points().nth(at)?;
            Text::from_code_points([code]).map(|text| Cow::Owned(Value::String(text)))
        }),
        _ => None,
    };
    item.ok_or_else(|| {
        fault(format!(
            "{path} has no item {}: {}",
            python::repr(key),
            shown(value)
        ))
    })
}

const SLASH: u32 = b'/' as u32;

/// `components` splits a path's code points into the count of slashes of its root and its names. The
/// root is two slashes where exactly two lead the path, and one slash for one or three or more.
/// `components` skips empty names and `.`.
fn components(path: &[u32]) -> (usize, Vec<&[u32]>) {
    let root = if path.starts_with(&[SLASH, SLASH]) && !path.starts_with(&[SLASH, SLASH, SLASH]) {
        2
    } else {
        usize::from(path.first() == Some(&SLASH))
    };
    let names = path
        .split(|&code| code == SLASH)
        .filter(|name| !name.is_empty() && *name != [u32::from(b'.')])
        .collect();
    (root, names)
}

/// `stem` is the pure POSIX parent of `path` joined with `name`, where an absolute `name` stands alone,
/// as [`paths::joined`] and [`paths::parent`] form it. If either input contains a lone surrogate,
/// `stem` joins both inputs as code points under the same rules.
fn stem(path: &Text, name: &Text) -> Text {
    if let (Some(path), Some(name)) = (path.to_str(), name.to_str()) {
        return Text::from(paths::joined(&paths::parent(path), name));
    }
    let path: Vec<u32> = path.code_points().collect();
    let name: Vec<u32> = name.code_points().collect();
    let (root, names) = if name.first() == Some(&SLASH) {
        components(&name)
    } else {
        let (root, mut names) = components(&path);
        names.pop();
        names.extend(components(&name).1);
        (root, names)
    };
    let mut joined = vec![SLASH; root];
    for (at, part) in names.iter().enumerate() {
        if at > 0 {
            joined.push(SLASH);
        }
        joined.extend_from_slice(part);
    }
    if joined.is_empty() {
        joined.push(u32::from(b'.'));
    }
    Text::from_code_points(joined).expect("the code points of two texts are each at most U+10FFFF")
}

const REPLACEMENT: &str = "\u{fffd}";

/// `assembled` joins the texts `pieces` yields in space reserved for exactly their bytes. Its first
/// call to `pieces` computes the total byte length, and its second supplies the texts to join, whose
/// total must match the first call's.
///
/// # Errors
///
/// `assembled` returns a [`Refusal::unfit`] if the reservation fails. It returns a [`Kind::Fault`]
/// naming `what` if the byte lengths of the first call sum past a `usize`, which is arithmetic and
/// asks nothing of the allocator, or if the second call yields a different total byte length than
/// the first.
fn assembled<'a, I>(pieces: impl Fn() -> I, what: &str) -> Result<String, Refusal>
where
    I: Iterator<Item = &'a str>,
{
    let length = pieces()
        .try_fold(0_usize, |length, piece| length.checked_add(piece.len()))
        .ok_or_else(|| fault(format!("{what} do not fit in memory")))?;
    let mut joined = Vec::new();
    room(&mut joined, length)?;
    for piece in pieces() {
        if piece.len() > length - joined.len() {
            return Err(fault(format!(
                "{what} outgrow their reserved {length} bytes"
            )));
        }
        joined.extend_from_slice(piece.as_bytes());
    }
    if joined.len() != length {
        return Err(fault(format!(
            "{what} fill {} of their reserved {length} bytes",
            joined.len()
        )));
    }
    Ok(String::from_utf8(joined).expect("UTF-8 texts join to UTF-8"))
}

/// `lossy` decodes `raw` as [`String::from_utf8_lossy`] does, replacing each nonempty invalid part of
/// `utf8_chunks()` with U+FFFD, in space reserved through [`assembled`] under `what`.
fn lossy(raw: &[u8], what: &str) -> Result<String, Refusal> {
    assembled(
        || {
            raw.utf8_chunks().flat_map(|chunk| {
                let replaced = if chunk.invalid().is_empty() {
                    ""
                } else {
                    REPLACEMENT
                };
                [chunk.valid(), replaced]
            })
        },
        what,
    )
}

fn output(stdout: &str, stderr: &str) -> Result<String, Refusal> {
    let (head, tail) = (strip_str(stdout), strip_str(stderr));
    assembled(
        || [head, "\n", tail].into_iter(),
        "the joined raw artifacts",
    )
}

/// `occurrences` counts the matches of `witness` in `output` that do not overlap; an empty witness
/// matches before each code point and at the end. A witness with a lone surrogate matches nowhere in
/// UTF-8.
fn occurrences(output: &str, witness: &Text) -> usize {
    witness
        .to_str()
        .map_or(0, |witness| output.matches(witness).count())
}

/// `start` compares five members of `entry`'s start event, an absent member read as `null`: the
/// `kind` with the text `start`, the `episode` with `run`, and the `profile`, the `role` and the
/// `case` with `profile`, `role` and the package's case. It then requires an integer `ordinal` of 1
/// and returns the package's case. `profile` is the package's profile name, which `admit` has read as
/// a text.
fn start<'p>(
    entry: &Object,
    run: &Value,
    package: &'p Object,
    profile: &Text,
    role: &Value,
) -> Result<&'p Value, Refusal> {
    let Value::Object(start) = got(entry, "start") else {
        return Err(Refusal::refused(Text::from(
            "the receipt records no start event, which the lane writes only under an observer log \
             (hardware-lane.py run --observer DIR --episode <run identity>, with a fresh log)",
        )));
    };
    let case = member(package, "case", "the package")?;
    let expected = [
        ("kind", key("start")),
        ("episode", run.clone()),
        ("profile", Value::String(profile.clone())),
        ("role", role.clone()),
        ("case", case.clone()),
    ];
    if expected
        .iter()
        .any(|(name, value)| !python::equal(got(start, name), value))
    {
        let named = expected.iter().map(|(name, _)| got(start, name).clone());
        let wanted = expected.iter().map(|(_, value)| value.clone());
        return Err(Refusal::refused(Text::from(format!(
            "the start event names {}, not {}",
            python::repr(&Value::Array(named.collect())),
            python::repr(&Value::Array(wanted.collect()))
        ))));
    }
    let ordinal = got(start, "ordinal");
    let first = Value::Integer(Integer::from(1_u64));
    if !(integer(ordinal, None, None) && python::equal(ordinal, &first)) {
        return Err(Refusal::refused(Text::from(format!(
            "the case's start is event {} of its episode's log, not its first, so the log holds an \
             earlier event of that episode",
            python::repr(ordinal)
        ))));
    }
    Ok(case)
}

/// `bound` returns the host instance and the volume, after it holds the mappings digest to one value
/// before and after the case.
fn bound(section: &Object, entry: &Object) -> Result<BTreeSet<Text>, Refusal> {
    let mappings = dict(entry, "mappings");
    let before = within(mappings, "sha256");
    let kept = matches!(before, Value::String(digest) if DIGEST.fullmatch(digest))
        && python::equal(got(entry, "mappings_after"), before);
    if !kept {
        return Err(Refusal::refused(Text::from(
            "the mappings file has another digest at the case's end than before it, or none",
        )));
    }
    let host = under(got(section, "host"), "the receipt's host")?;
    let mut bound = BTreeSet::new();
    for (value, what) in [
        (within(host, "instance"), "host instance"),
        (within(mappings, "volume"), "bound volume"),
    ] {
        match value {
            Value::String(value) if !value.is_empty() => bound.insert(value.clone()),
            _ => return Err(Refusal::refused(text!("the receipt records no ", what))),
        };
    }
    Ok(bound)
}

fn zero() -> Value {
    Value::Integer(Integer::from(0_u64))
}

struct Artifacts {
    digests: Object,
    stderr_digest: Text,
    stdout: String,
    stderr: String,
}

/// `artifacts` reads the raw standard output and then the raw standard error at the stem that `stem`
/// forms from `path` and the case's artifact name, and takes each digest and decoded text from the
/// bytes of that one read.
fn artifacts(path: &Text, case_id: &Text) -> Result<Artifacts, Refusal> {
    let stem = stem(path, &artifact_name(case_id));
    let read = |kind: &str| {
        let named = Value::String(text!(stem, ".", kind));
        read_named(&named, &format!("raw {kind} artifact"))
    };
    let stdout = read("stdout")?;
    let stderr = read("stderr")?;
    let mut digests = Object::new();
    let stderr_digest = Text::from(python::hexdigest(&stderr));
    digests.insert(
        "stdout",
        Value::String(Text::from(python::hexdigest(&stdout))),
    );
    digests.insert("stderr", Value::String(stderr_digest.clone()));
    let stdout = {
        let raw = stdout;
        lossy(&raw, "the decoded bytes of the raw stdout artifact")?
    };
    let stderr = lossy(&stderr, "the decoded bytes of the raw stderr artifact")?;
    Ok(Artifacts {
        digests,
        stderr_digest,
        stdout,
        stderr,
    })
}

/// `counted` holds the count of each declared witness in `output` to the receipt's `witness_counts`,
/// where a count of 0 refuses, and returns the witnesses in their declared order.
fn counted<'w>(
    entry: &Object,
    output: &str,
    witnesses: &'w [Value],
) -> Result<Vec<&'w Text>, Refusal> {
    let counts = dict(entry, "witness_counts");
    let mut declared = Vec::new();
    for witness in witnesses {
        let Value::String(witness) = witness else {
            return Err(fault(format!(
                "a declared witness is no text: {}",
                shown(witness)
            )));
        };
        let count = occurrences(output, witness);
        let counted = counts
            .and_then(|counts| counts.get_text(witness))
            .unwrap_or(&Value::Null);
        if !(count > 0 && python::equal(counted, &Value::Integer(Integer::from(count)))) {
            return Err(Refusal::refused(text!(
                "the raw artifacts hold ",
                count,
                " of the declared witness ",
                witness.repr(),
                " and the receipt counts ",
                python::repr(counted)
            )));
        }
        declared.push(witness);
    }
    Ok(declared)
}

/// `carried` refuses the first line whose name a declared witness begins with, `observe: <name> `,
/// where the printed line `observe: <name> <detail>` does not begin with that witness.
fn carried(found: &Lines, injection: Injection, declared: &[&Text]) -> Result<(), Refusal> {
    for (name, line) in named(found, injection) {
        let prefix = prefix(name);
        // A witness that begins with the prefix begins the printed line where the detail begins with
        // the witness's bytes behind the prefix.
        let lacks = |witness: &&&Text| {
            let behind = witness.as_bytes().strip_prefix(prefix.as_bytes());
            behind.is_some_and(|behind| !line.detail.as_bytes().starts_with(behind))
        };
        if let Some(witness) = declared.iter().find(lacks) {
            return Err(Refusal::refused(text!(
                "the ",
                name,
                " line does not carry the declared witness ",
                witness.repr()
            )));
        }
    }
    Ok(())
}

fn dict<'a>(entry: &'a Object, key: &str) -> Option<&'a Object> {
    match entry.get(key) {
        Some(Value::Object(object)) => Some(object),
        _ => None,
    }
}

fn named(found: &Lines, injection: Injection) -> [(&'static str, &Line); 4] {
    let [retained, residual, persisted] = WITNESS;
    [
        (retained, &found.retained),
        (residual, &found.residual),
        (persisted, &found.persisted),
        (injection.label(), &found.injection),
    ]
}

fn summarized(entry: &Object, output: &str) -> Result<(), Refusal> {
    let printed = output
        .split(|code: char| is_line_break(u32::from(code)))
        .filter(|line| line.starts_with("test result:"));
    let same = match got(entry, "summary") {
        Value::Array(recorded) => recorded
            .iter()
            .map(|item| match item {
                Value::String(item) => item.to_str(),
                _ => None,
            })
            .eq(printed.map(Some)),
        _ => false,
    };
    if same {
        Ok(())
    } else {
        Err(Refusal::refused(Text::from(
            "the receipt's libtest summary is not the one its raw artifacts give",
        )))
    }
}

fn injection_of(package: &Object) -> Result<Injection, Refusal> {
    let injection = member(package, "injection", "the package")?;
    match injection {
        Value::String(name) => Injection::named(name),
        _ => None,
    }
    .ok_or_else(|| {
        fault(format!(
            "the package names no known injection: {}",
            python::repr(injection)
        ))
    })
}

fn identity(section: &Object) -> Result<Object, Refusal> {
    let platform = under(got(section, "platform"), "the receipt's platform")?;
    let mut identity = Object::new();
    identity.insert("row", within(platform, "row").clone());
    for member in ["toolchain", "dependencies", "build_environment"] {
        identity.insert(member, got(section, member).clone());
    }
    Ok(identity)
}

/// `admit` admits the repeat whose lane receipt stands at `path`, under the run identity `run`, for
/// `package` of the manifest `document` with digest `digest`, at `revision`. It reads the raw artifacts
/// at the pure POSIX parent of `path` joined with [`artifact_name`] of the package's case, followed by
/// `.stdout` and `.stderr`. After the receipt parses and the profile and the manifest's `platforms` are
/// read, it calls `lane` once with the manifest's `platforms`, the package's profile name and profile, a
/// one-element slice holding the receipt, `digest` and `revision`; `lane` alone binds the receipt to
/// `digest` and `revision`. The caller passes as `document` a manifest that [`check`](super::check)
/// took, as `digest` the SHA-256 of the manifest bytes `document` was parsed from, as `package` a
/// package of that `document`, as `run` the identity it derives from the campaign, the package and the
/// repeat, and as `revision` the campaign's revision. `document` must satisfy the JSON reader's nesting
/// limit of [`json::MAX_DEPTH`] levels.
///
/// `admit` opens three files by name and follows a link at each name: the receipt at `path`, and the
/// two raw artifacts at the paths above, which can resolve outside the receipt's directory when the
/// case's artifact name is absolute or holds `..`. The caller must trust every directory those three
/// paths lead through. `admit` reads and hashes the bytes a link's target holds; the record keeps
/// `path` as given and the digests of the two artifacts.
///
/// An admitted repeat's record holds its verdicts, each `pass`, `fail <rule>` or `inconclusive`.
///
/// # Errors
///
/// `admit` returns the first failure it meets, in this order: the refusals and faults of the receipt's
/// read and the refusals of [`parse`]; a [`Kind::Fault`] with the text of an `Err` of `lane`, and
/// `uncredited: <reason>` with the lane's first reason; the refusals of the receipt's episode, start
/// event, mappings digest, host instance and volume; the refusals and faults of the two raw artifacts'
/// reads; the refusals of the libtest summary and of the declared witnesses' counts; those of
/// [`lines`]; a declared witness its line lacks; those of [`measure`]; and a retained line of another
/// episode. `admit` also returns a [`Kind::Fault`] at the step that reads a member of the receipt, of
/// the manifest or of `package` that fails a checked lookup or type check, and at the step whose
/// reservation for a decoded artifact, for the joined text of both or for a line's detail fails.
pub fn admit(
    lane: &Lane<'_>,
    document: &Value,
    digest: &Text,
    package: &Object,
    run: &Text,
    path: &Text,
    revision: &Text,
) -> Result<Repeat, Refusal> {
    let data = read_named(&Value::String(path.clone()), "receipt")?;
    let receipt = parse(&data, &text!("receipt ", path))?;
    let receipt_digest = Text::from(python::hexdigest(&data));
    drop(data);
    let profiles = subscript(document, &key("profiles"), "the manifest")?;
    let profile_name = member(package, "profile", "the package")?;
    let profile = subscript(&profiles, profile_name, "the manifest's profiles")?;
    let Value::String(name) = profile_name else {
        return Err(fault(format!(
            "the package's profile is no text: {}",
            shown(profile_name)
        )));
    };
    let platforms = subscript(document, &key("platforms"), "the manifest")?;
    let receipts = std::slice::from_ref(&receipt);
    let reasons =
        lane(&platforms, name, &profile, receipts, digest, revision).map_err(Refusal::fault)?;
    if let Some(reason) = reasons.first() {
        return Err(Refusal::refused(text!("uncredited: ", reason)));
    }
    let section = subscript(&receipt, &key("hardware"), "the receipt")?;
    let section = object(&section, "the receipt's hardware section")?;
    let episode = got(section, "episode");
    let run_value = Value::String(run.clone());
    if !python::equal(episode, &run_value) {
        return Err(Refusal::refused(text!(
            "ran in episode ",
            python::repr(episode),
            ", not ",
            run
        )));
    }
    let cases = member(section, "cases", "the receipt's hardware section")?;
    let entry = subscript(cases, &zero(), "the receipt's cases")?;
    let roles = subscript(&profile, &key("roles"), "the package's profile")?;
    let role = member(package, "role", "the package")?;
    let role_entry = subscript(&roles, role, "the profile's roles")?;
    let role_cases = subscript(&role_entry, &key("cases"), "the package's role")?;
    let case = subscript(&role_cases, &zero(), "the role's cases")?;
    let entry = object(&entry, "the receipt's first case")?;
    let case_id = start(entry, &run_value, package, name, role)?;
    let bound = bound(section, entry)?;
    let Value::String(case_id) = case_id else {
        return Err(fault(format!(
            "the package's case is no text: {}",
            shown(case_id)
        )));
    };
    let artifacts = artifacts(path, case_id)?;
    let output = output(&artifacts.stdout, &artifacts.stderr)?;
    summarized(entry, &output)?;
    let witness_list = subscript(&case, &key("witnesses"), "the package's case")?;
    let witnesses = python::iterated(&witness_list).ok_or_else(|| {
        fault(format!(
            "the case's witnesses are no list: {}",
            shown(&witness_list)
        ))
    })?;
    let declared = counted(entry, &output, &witnesses)?;
    drop(output);
    let injection = injection_of(package)?;
    let (stdout, stderr) = (Text::from(artifacts.stdout), Text::from(artifacts.stderr));
    let found = lines(entry, &stdout, &stderr, injection)?;
    carried(&found, injection, &declared)?;
    let measurements = measure(injection, &found)?;
    if *measurements.episode() != *run {
        return Err(Refusal::refused(text!(
            "the retained line names episode ",
            measurements.episode().repr(),
            ", not ",
            run
        )));
    }
    let restoration = subscript(&case, &key("restoration"), "the package's case")?;
    let verdicts = verdicts(
        injection,
        &found,
        &measurements,
        got(entry, "restoration"),
        &restoration,
    );
    let identity = identity(section)?;
    let mut receipt_record = Object::new();
    receipt_record.insert("path", Value::String(path.clone()));
    receipt_record.insert("sha256", Value::String(receipt_digest.clone()));
    let mut record = Object::new();
    record.insert("receipt", Value::Object(receipt_record));
    record.insert("artifacts", Value::Object(artifacts.digests));
    record.insert("measurements", measurements.value());
    record.insert("verdicts", Value::Object(verdicts));
    Ok(Repeat {
        record,
        bound,
        identity,
        receipt_digest,
        stderr_digest: artifacts.stderr_digest,
        authority: measurements.authority().clone(),
        coverage: measurements.coverage().clone(),
    })
}

#[cfg(test)]
#[path = "admit_tests.rs"]
mod tests;
