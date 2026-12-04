//! [`load`] decodes and hashes the same bytes from a single read of each measurement file.

use std::path::{Path, PathBuf};

use super::spelled::{components, resolved};
use super::values::is_ref;
use super::vocabulary::{F, H, KINDS, PARENTS, RETIRED};
use crate::hit_gate::{Form, Kind, Refusal, parse, read_file};
use crate::json::{self, Object, Value};
use crate::plants::files::strerror;
use crate::python::hexdigest;
use crate::text::{Text, text};

const SURROGATE: &str = "surrogates not allowed";

/// Each `RecordKind` discriminant indexes its name in [`KINDS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    Frame,
    Statistics,
    Policy,
}

impl RecordKind {
    pub const ALL: [Self; 3] = [Self::Frame, Self::Statistics, Self::Policy];

    pub fn name(self) -> &'static str {
        KINDS[self as usize]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    document: Value,
    sha256: String,
}

impl Record {
    #[cfg(test)]
    pub(crate) fn of(document: Value, sha256: String) -> Self {
        Self { document, sha256 }
    }

    pub fn document(&self) -> &Value {
        &self.document
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// `Records` holds one [`Record`] of each [`RecordKind`], at the kind's index.
#[derive(Clone, Debug, PartialEq)]
pub struct Records([Record; 3]);

impl Records {
    #[cfg(test)]
    pub(crate) fn of(records: [Record; 3]) -> Self {
        Self(records)
    }

    pub fn get(&self, kind: RecordKind) -> &Record {
        &self.0[kind as usize]
    }
}

/// `canonical` hashes the value in sorted key order, so formatting whitespace and object key order
/// leave the digest unchanged.
pub fn canonical(value: &Value) -> String {
    hexdigest(json::text_sorted(value).as_bytes())
}

/// `load` reads `frame.json`, `statistics.json`, `policy.json` and `revisions.json` of `directory`
/// in that order. Read and parse refusals use the kind name for a record and `revision log` for
/// `revisions.json`.
///
/// # Errors
///
/// `load` propagates the first refusal from [`read_file`] or [`parse`].
pub fn load(directory: &Path) -> Result<(Records, Value), Refusal> {
    let read = |name: &str, what: &Text| read_file(&directory.join(name), Form::Path, what, None);
    let record = |kind: &str| {
        let what = Text::from(kind);
        let data = read(&format!("{kind}.json"), &what)?;
        Ok::<_, Refusal>(Record {
            document: parse(&data, &what)?,
            sha256: hexdigest(&data),
        })
    };
    let records = Records([record(KINDS[0])?, record(KINDS[1])?, record(KINDS[2])?]);
    let what = Text::from("revision log");
    let log = parse(&read("revisions.json", &what)?, &what)?;
    Ok((records, log))
}

/// `pin` returns an object with `version` from the record's document followed by `sha256` from the
/// record.
pub fn pin(records: &Records, kind: RecordKind) -> Result<Value, Refusal> {
    let record = records.get(kind);
    let version = match &record.document {
        Value::Object(document) => document.get("version"),
        _ => None,
    }
    .ok_or_else(|| Refusal::fault(text!("the ", kind.name(), " record holds no version")))?;
    let mut pinned = Object::new();
    pinned.insert("version", version.clone());
    pinned.insert("sha256", Value::String(Text::from(record.sha256.as_str())));
    Ok(Value::Object(pinned))
}

fn as_object<'a>(
    kind: RecordKind,
    value: &'a mut Value,
    path: &Text,
) -> Result<&'a mut Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(Refusal::fault(text!(
            "the ",
            kind.name(),
            " record's ",
            path,
            " is not an object"
        ))),
    }
}

fn member<'a>(
    kind: RecordKind,
    object: &'a mut Object,
    key: &str,
    path: &Text,
) -> Result<&'a mut Object, Refusal> {
    let value = object
        .get_mut(key)
        .ok_or_else(|| Refusal::fault(text!("the ", kind.name(), " record lacks ", path)))?;
    as_object(kind, value, path)
}

fn each(
    kind: RecordKind,
    object: &Object,
    prefix: &str,
    step: impl Fn(&Text, &mut Object),
) -> Result<Object, Refusal> {
    let mut rebuilt = Object::new();
    for (key, value) in object.iter() {
        let mut value = value.clone();
        step(key, as_object(kind, &mut value, &text!(prefix, ".", key))?);
        rebuilt.insert(key.clone(), value);
    }
    Ok(rebuilt)
}

fn nulled(object: &Object) -> Object {
    let mut keys = Object::new();
    for (key, _) in object.iter() {
        keys.insert(key.clone(), Value::Null);
    }
    keys
}

fn null(object: &mut Object, keys: &[&str]) {
    for key in keys {
        object.insert(*key, Value::Null);
    }
}

/// `fixed` returns [`canonical`] of a copy of `document` with the owner inputs of `kind` set to null.
///
/// # Errors
///
/// `fixed` returns a [`Refusal::fault`] naming the member when a member it reads as an object is
/// absent or holds another value.
pub fn fixed(kind: RecordKind, document: &Value) -> Result<String, Refusal> {
    let mut copy = document.clone();
    let Value::Object(d) = &mut copy else {
        return Err(Refusal::fault(text!(
            "the ",
            kind.name(),
            " record is not an object"
        )));
    };
    d.insert("version", Value::Null);
    match kind {
        RecordKind::Frame => frame(d)?,
        RecordKind::Statistics => statistics(d)?,
        RecordKind::Policy => policy(d)?,
    }
    Ok(canonical(&copy))
}

fn frame(d: &mut Object) -> Result<(), Refusal> {
    let kind = RecordKind::Frame;
    let envelope = member(kind, d, "envelope", &Text::from("envelope"))?;
    let mut kept = Object::new();
    for (key, value) in envelope.iter() {
        let value = if *key == "e_max" {
            value.clone()
        } else {
            Value::Null
        };
        kept.insert(key.clone(), value);
    }
    d.insert("envelope", Value::Object(kept));
    null(
        member(kind, d, "population", &Text::from("population"))?,
        &["manifest"],
    );
    let parent = member(kind, d, "parent", &Text::from("parent"))?;
    for (part, _) in PARENTS {
        null(
            member(kind, parent, part, &text!("parent.", part))?,
            &["body_sha256"],
        );
    }
    let sections = ["fields", "stages", "calibration"];
    for section in sections {
        member(kind, d, section, &Text::from(section))?;
    }
    for section in sections {
        let terms = member(kind, d, section, &Text::from(section))?;
        *terms = each(kind, terms, section, |_, term| null(term, &["sources"]))?;
    }
    null(
        member(kind, d, "hit_gate", &Text::from("hit_gate"))?,
        &["qualification_sha256"],
    );
    Ok(())
}

fn statistics(d: &mut Object) -> Result<(), Refusal> {
    let kind = RecordKind::Statistics;
    null(
        member(kind, d, "horizon", &Text::from("horizon"))?,
        &["blocks"],
    );
    null(
        member(kind, d, "sample_size", &Text::from("sample_size"))?,
        &["value"],
    );
    null(
        d,
        &[
            "plateau_bands",
            "drift_band",
            "familywise_alpha",
            "power",
            "comparison_strata",
        ],
    );
    Ok(())
}

fn policy(d: &mut Object) -> Result<(), Refusal> {
    let kind = RecordKind::Policy;
    null(
        d,
        &[
            "frame",
            "statistics",
            "class_list",
            "foreground_reservation",
            "campaign_authority",
        ],
    );
    let outcomes = member(kind, d, "outcomes", &Text::from("outcomes"))?;
    *outcomes = each(kind, outcomes, "outcomes", |name, row| {
        null(row, &["unit", "normalization", "smallest_effect"]);
        if *name != H && *name != F {
            null(row, &["boundary"]);
        }
    })?;
    null(
        member(kind, d, "f", &Text::from("f"))?,
        &["percentile", "budget_ms"],
    );
    let h = member(kind, d, "h", &Text::from("h"))?;
    null(
        member(kind, h, "edge", &Text::from("h.edge"))?,
        &["p50", "p999"],
    );
    for key in ["readiness", "request_tail_edge_ms"] {
        let keys = nulled(member(kind, d, key, &Text::from(key))?);
        d.insert(key, Value::Object(keys));
    }
    let budgets = member(kind, d, "budgets", &Text::from("budgets"))?;
    *budgets = each(kind, budgets, "budgets", |_, rows| *rows = nulled(rows))?;
    Ok(())
}

/// `spelled_path` returns the path of the file that `path` names and the text [`resolved`] gives
/// for it: a component of `path` that survives the resolution keeps its spelling, and a link gives
/// its target's decoded text. The target lies inside the repository when the components of that
/// text start with the components of the root's text and hold at least one more. The caller supplies
/// `root` as an absolute, resolved path.
///
/// # Errors
///
/// `spelled_path` reports `path <path> does not resolve: <reason>` on conversion or resolution
/// failure. It reports `path <path> is outside the repository` when the target's text equals the
/// root's or does not start with its components, as for an absolute `path` whose resolved text
/// still spells the UTF-8 bytes of a character of the root as surrogate escapes.
pub(crate) fn spelled_path(root: &Path, path: &Text) -> Result<(PathBuf, Text), Text> {
    let unresolved = |reason: &str| text!("path ", path, " does not resolve: ", reason);
    if path.to_os().is_none() {
        return Err(unresolved(SURROGATE));
    }
    let target = resolved(root, path).map_err(|error| unresolved(&strerror(&error)))?;
    let file = target.to_os().ok_or_else(|| unresolved(SURROGATE))?;
    let root_text = Text::from_os(root.as_os_str());
    let above: Vec<Text> = components(&root_text).collect();
    let below: Vec<Text> = components(&target).collect();
    if root.is_absolute() && below.len() > above.len() && below.starts_with(&above) {
        Ok((PathBuf::from(file), target))
    } else {
        Err(text!("path ", path, " is outside the repository"))
    }
}

/// `repository_path` returns the resolved target only if it is a strict descendant of `root`, which
/// the caller must supply as an absolute, resolved path. The test compares the components of the
/// text returned by [`resolved`] with the components of `root`'s text.
///
/// # Errors
///
/// `repository_path` reports `path <path> does not resolve: <reason>` on conversion or resolution
/// failure. It reports `path <path> is outside the repository` when the target equals `root` or lies
/// outside it.
pub fn repository_path(root: &Path, path: &Text) -> Result<PathBuf, Text> {
    spelled_path(root, path).map(|(file, _)| file)
}

/// `evidence_problem` returns the bytes of the file `reference` names, read once, when their SHA-256
/// equals the reference's `sha256`.
///
/// # Errors
///
/// `evidence_problem` returns `Ok(Err(problem))` for an invalid reference, a path conversion
/// failure, a refused read, or a SHA-256 mismatch. It returns `Err` for the read's fault.
pub fn evidence_problem(reference: &Value, what: &Text) -> Result<Result<Vec<u8>, Text>, Refusal> {
    let unnamed = || Ok(Err(text!(what, " names no path and SHA-256")));
    let (true, Value::Object(members)) = (is_ref(reference), reference) else {
        return unnamed();
    };
    let (Some(Value::String(path)), Some(Value::String(sha256))) =
        (members.get("path"), members.get("sha256"))
    else {
        return unnamed();
    };
    let Some(name) = path.to_os() else {
        return Ok(Err(text!(
            what,
            " ",
            path.repr(),
            " is unreadable: ",
            SURROGATE
        )));
    };
    match read_file(Path::new(&name), Form::Text, what, None) {
        Ok(data) if *sha256 == hexdigest(&data).as_str() => Ok(Ok(data)),
        Ok(_) => Ok(Err(text!(
            what,
            " ",
            path.repr(),
            " is not the file its SHA-256 names"
        ))),
        Err(refusal) if refusal.kind() == Kind::Refused => Ok(Err(refusal.sentence().clone())),
        Err(fault) => Err(fault),
    }
}

const SEPARATORS: [char; 3] = ['_', '-', '.'];

/// `retired` matches a lowercased `name` when splitting it on `_`, `-` and `.` yields a name from
/// `RETIRED["names"]` as adjacent tokens, or a token starting with a prefix from `RETIRED["prefixes"]`.
pub fn retired(name: &str) -> bool {
    let lowered = name.to_lowercase();
    let tokens: Vec<&str> = lowered.split(SEPARATORS).collect();
    let listed = |key: &str| -> Vec<&'static str> {
        let Value::Object(table) = &*RETIRED else {
            return Vec::new();
        };
        let Some(Value::Array(entries)) = table.get(key) else {
            return Vec::new();
        };
        entries
            .iter()
            .filter_map(|entry| match entry {
                Value::String(text) => text.to_str(),
                _ => None,
            })
            .collect()
    };
    let prefixes = listed("prefixes");
    listed("names").into_iter().any(|retired| {
        let run: Vec<&str> = retired.split(SEPARATORS).collect();
        tokens.windows(run.len()).any(|window| window == run)
    }) || tokens
        .iter()
        .any(|token| prefixes.iter().any(|prefix| token.starts_with(prefix)))
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
