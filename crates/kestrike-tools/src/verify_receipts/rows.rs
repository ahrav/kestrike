//! The intake register's row rules that read a row's own members and the checkout's file names:
//! where a regression file stands in the workspace, and what an escape's cause, site and tally, a
//! disagreement and an exclusion file lack. Each rule returns its gaps as sentences in a fixed
//! order. `shown` formats values with [`python::repr_3_9`]; missing-evidence messages interpolate
//! the cause and key directly.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::register::Files;
use super::shared::{Crash, nonblank, positive, system};
use crate::json::{Integer, Object, Text, Value};
use crate::ownership;
use crate::python;
use crate::text::text;

/// The evidence keys each cause of an escape requires, in the order a sentence lists the causes.
const CAUSE_EVIDENCE: [(&str, [&str; 2]); 4] = [
    ("workload", ["steps", "sweep"]),
    ("environment", ["gap", "standing_check"]),
    ("ordering", ["constraint", "sweep"]),
    ("property", ["unjudged", "sweep"]),
];

fn filled(value: Option<&Value>) -> bool {
    value.is_some_and(nonblank)
}

fn shown(value: Option<&Value>) -> String {
    python::repr_3_9(value.unwrap_or(&Value::Null))
}

fn is_text(value: Option<&Value>, wanted: &str) -> bool {
    matches!(value, Some(Value::String(text)) if *text == wanted)
}

fn steps(path: &[u8]) -> impl Iterator<Item = &[u8]> {
    path.split(|&byte| byte == b'/')
        .filter(|name| !name.is_empty() && *name != b".")
}

#[must_use]
pub fn repo_relative(path: &Value) -> bool {
    let Value::String(written) = path else {
        return false;
    };
    let written = written.as_bytes();
    nonblank(path) && !written.starts_with(b"/") && steps(written).all(|name| name != b"..")
}

/// `repo_file` returns the canonical path of the regular file that the steps of `path` name under
/// `top`, where that path stands under the canonical `top`. When `roots` is nonempty, the first
/// step of `path` must be one of them and the file must stand under that step of the canonical
/// `top`. It returns `None` for a `path` that [`repo_relative`] refuses, that has no step or that
/// holds a surrogate with no byte form, and where either canonical path or the file's status
/// cannot be read.
#[must_use]
pub fn repo_file(top: &Path, path: &Value, roots: &[&str]) -> Option<PathBuf> {
    let Value::String(written) = path else {
        return None;
    };
    if !repo_relative(path) {
        return None;
    }
    let written = written.to_os()?;
    let mut names = steps(written.as_bytes());
    let first = names.next()?;
    if !roots.is_empty() && !roots.iter().any(|root| root.as_bytes() == first) {
        return None;
    }
    let mut joined = top.join(OsStr::from_bytes(first));
    joined.extend(names.map(OsStr::from_bytes));
    let mut under = top.canonicalize().ok()?;
    let file = joined.canonicalize().ok()?;
    if !roots.is_empty() {
        under.push(OsStr::from_bytes(first));
    }
    let regular = fs::metadata(&file).is_ok_and(|status| status.is_file());
    (file.starts_with(&under) && regular).then_some(file)
}

/// Where a regression file stands in the workspace: its canonical path, its package's directory
/// under the checkout's top as written, and the candidate crate roots that are regular files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub file: PathBuf,
    pub crate_dir: PathBuf,
    pub roots: Vec<PathBuf>,
}

fn is_file(path: &Path) -> Result<bool, Crash> {
    ownership::is_file(path).map_err(|error| {
        let name = python::repr_3_9(&Value::String(Text::from_os(path.as_os_str())));
        Crash::new(Text::from(system(error.error(), Some(&name))))
    })
}

/// `regression_target` looks up a target for `path`, written as `crates/<crate>/src/...` or
/// `crates/<crate>/tests/...` with four steps or more, where [`repo_file`] finds its file, the
/// file's canonical name ends in `.rs` behind one byte or more, and `crates/<crate>/Cargo.toml` is
/// a file by [`repo_file`]. Under `src` the roots are `src/lib.rs` and `src/main.rs` of the crate,
/// those that are regular files, in that order. A path of four steps under `tests` has the written
/// file as its root. A path under `tests/<name>/` has `tests/<name>/main.rs` and `tests/<name>.rs`,
/// those that are regular files. Under `tests`, a path with no such root has no target.
///
/// # Errors
///
/// If reading a candidate root's status fails with an error outside [`ownership::ignored`],
/// `regression_target` returns a `Crash` that holds the system's error and the root's path.
pub fn regression_target(top: &Path, path: &Value) -> Result<Option<Target>, Crash> {
    let (Some(file), Value::String(written)) = (repo_file(top, path, &[]), path) else {
        return Ok(None);
    };
    let Some(written) = written.to_os() else {
        return Ok(None);
    };
    let names: Vec<&[u8]> = steps(written.as_bytes()).collect();
    let [b"crates", package, kind, name, ..] = names.as_slice() else {
        return Ok(None);
    };
    let suffixed = file
        .file_name()
        .is_some_and(|name| name.len() > 3 && name.as_bytes().ends_with(b".rs"));
    let package = OsStr::from_bytes(package);
    let manifest = text!("crates/", package, "/Cargo.toml");
    if !matches!(*kind, b"src" | b"tests")
        || !suffixed
        || repo_file(top, &Value::String(manifest), &[]).is_none()
    {
        return Ok(None);
    }
    let crate_dir = top.join("crates").join(package);
    let candidates = if *kind == b"src" {
        vec![crate_dir.join("src/lib.rs"), crate_dir.join("src/main.rs")]
    } else if names.len() == 4 {
        vec![crate_dir.join("tests").join(OsStr::from_bytes(name))]
    } else {
        let mut sibling = OsString::from(OsStr::from_bytes(name));
        sibling.push(".rs");
        let tests = crate_dir.join("tests");
        vec![
            tests.join(OsStr::from_bytes(name)).join("main.rs"),
            tests.join(sibling),
        ]
    };
    let mut roots = Vec::new();
    for root in candidates {
        if is_file(&root)? {
            roots.push(root);
        }
    }
    if *kind == b"tests" && roots.is_empty() {
        return Ok(None);
    }
    Ok(Some(Target {
        file,
        crate_dir,
        roots,
    }))
}

fn alphanumeric_runs(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|byte| !byte.is_ascii_alphanumeric())
}

fn is_digest(run: &[u8]) -> bool {
    run.len() == 64
        && run
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// `cause_gaps` takes the `cause` member of the escape `row`. For a cause outside
/// [`CAUSE_EVIDENCE`] it returns one gap. For a listed cause it returns a gap for each evidence key
/// whose member of the row's `evidence` object fails [`nonblank`], then one gap when the cause
/// requires `sweep` and a nonblank `sweep` has no maximal run of ASCII letters and digits for which
/// `is_digest` holds.
#[must_use]
pub fn cause_gaps(cause: &Value, row: &Object) -> Vec<Text> {
    let listed = CAUSE_EVIDENCE
        .iter()
        .find(|(word, _)| is_text(Some(cause), word));
    let Some((word, keys)) = listed else {
        let words: Vec<&str> = CAUSE_EVIDENCE.iter().map(|(word, _)| *word).collect();
        let all = words.join(", ");
        return vec![text!("cause ", shown(Some(cause)), " is none of ", all)];
    };
    let evidence = match row.get("evidence") {
        Some(Value::Object(evidence)) => Some(evidence),
        _ => None,
    };
    let member = |key: &str| evidence.and_then(|evidence| evidence.get(key));
    let mut gaps: Vec<Text> = keys
        .iter()
        .filter(|key| !filled(member(key)))
        .map(|key| text!("cause ", *word, " lacks evidence key ", *key))
        .collect();
    if keys.contains(&"sweep")
        && let Some(sweep @ Value::String(digest)) = member("sweep")
        && nonblank(sweep)
        && !alphanumeric_runs(digest.as_bytes()).any(is_digest)
    {
        gaps.push("evidence.sweep names no archive digest of 64 hexadecimal characters".into());
    }
    gaps
}

/// `members` returns the value of each member `name` at any depth of `tally`. It visits the
/// pending values last in, first out: an object's values and an array's items join the pending
/// values in iteration order. For an object, `members` records any match for `name` in `found`
/// before queuing the object's values.
fn members<'a>(tally: &'a Object, name: &str) -> Vec<&'a Value> {
    let mut found: Vec<&Value> = tally.get(name).into_iter().collect();
    let mut pending: Vec<&Value> = tally.iter().map(|(_, member)| member).collect();
    while let Some(item) = pending.pop() {
        match item {
            Value::Object(object) => {
                found.extend(object.get(name));
                pending.extend(object.iter().map(|(_, member)| member));
            }
            Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    found
}

/// `ran` holds for an integer above 0 and for a text `<first>..<last>` of two runs of 1 to 18
/// ASCII digits where `first <= last`.
fn ran(runs: &Value) -> bool {
    let Value::String(range) = runs else {
        return positive(runs);
    };
    let count = |digits: &str| {
        let plain = (1..=18).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
        plain.then(|| digits.parse::<u64>().ok()).flatten()
    };
    let bounds = range.to_str().and_then(|range| range.split_once(".."));
    matches!(bounds.map(|(first, last)| (count(first), count(last))),
        Some((Some(first), Some(last))) if first <= last)
}

/// `tally_gaps` judges the `tally` member of `holder` under `label`; a holder with no `tally` has
/// no gap. A tally that is no object, or an empty object, is the one gap. Otherwise the gaps are,
/// in order: a `build` that is not a text for which `is_digest` holds; each `missed` at any depth
/// that is not the integer 0; a tally with no `missed` at any depth; and a tally with no `runs` at
/// any depth or with a `runs` that fails `ran`.
#[must_use]
pub fn tally_gaps(holder: &Object, label: &str) -> Vec<Text> {
    let tally = match holder.get("tally") {
        None => return Vec::new(),
        Some(Value::Object(tally)) if !tally.is_empty() => tally,
        Some(Value::Object(_)) => return vec![text!(label, ".tally is empty")],
        Some(_) => return vec![text!(label, ".tally is no object")],
    };
    let mut gaps = Vec::new();
    if !matches!(tally.get("build"), Some(Value::String(build)) if is_digest(build.as_bytes())) {
        gaps.push(text!(
            label,
            ".tally lacks its build digest: build holds 64 hexadecimal characters"
        ));
    }
    let (missed, runs) = (members(tally, "missed"), members(tally, "runs"));
    let zero = Value::Integer(Integer::from(0u64));
    for count in missed.iter().filter(|count| ***count != zero) {
        gaps.push(text!(
            label,
            ".tally holds missed ",
            shown(Some(count)),
            ": each missed count of a catch is 0"
        ));
    }
    if missed.is_empty() {
        gaps.push(text!(label, ".tally holds no missed count"));
    }
    if runs.is_empty() || !runs.iter().all(|count| ran(count)) {
        gaps.push(text!(
            label,
            ".tally records no run: each runs is a positive integer or first..last"
        ));
    }
    gaps
}

/// `site_gaps` takes the `site` member of the escape `row`. A site that is no object with a `path`
/// that passes [`repo_relative`] and a `function` that passes [`nonblank`] is the one gap.
/// Otherwise, where the row's `fix` is an object whose `state` is the text `not-delivered`, a
/// `path` for which [`repo_file`] finds no file under `top` is the one gap.
#[must_use]
pub fn site_gaps(top: &Path, site: &Value, row: &Object) -> Vec<Text> {
    let path = match site {
        Value::Object(site) if filled(site.get("function")) => site.get("path"),
        _ => None,
    };
    let Some(path) = path.filter(|path| repo_relative(path)) else {
        return vec!["site needs a path and a function, the path relative to the checkout".into()];
    };
    let undelivered = matches!(row.get("fix"),
        Some(Value::Object(fix)) if is_text(fix.get("state"), "not-delivered"));
    if undelivered && repo_file(top, path, &[]).is_none() {
        let path = shown(Some(path));
        return vec![text!("site.path ", path, " is no file of the repository")];
    }
    Vec::new()
}

/// `cited_sources` returns the `sources` of the disagreement `row` where they are two texts that
/// pass [`nonblank`] and differ once [`Text::strip`] has stripped each.
#[must_use]
pub fn cited_sources(row: &Object) -> Option<&[Value]> {
    match row.get("sources") {
        Some(Value::Array(sources)) => match sources.as_slice() {
            [Value::String(first), Value::String(second)]
                if sources.iter().all(nonblank) && first.strip() != second.strip() =>
            {
                Some(sources)
            }
            _ => None,
        },
        _ => None,
    }
}

/// `disagreement_gaps` returns, in order: a gap for `sources` that [`cited_sources`] refuses; for a
/// `holds` that fails [`nonblank`]; when `holds` is present and `corrected` is missing or fails
/// [`positive`]; and for a `corrected` in a row with no `holds`.
#[must_use]
pub fn disagreement_gaps(row: &Object) -> Vec<Text> {
    let mut gaps: Vec<Text> = Vec::new();
    if cited_sources(row).is_none() {
        gaps.push("sources needs two citations".into());
    }
    let holds = row.get("holds");
    if holds.is_some_and(|holds| !nonblank(holds)) {
        gaps.push("holds, when present, states the owner's answer".into());
    }
    if holds.is_some() && !row.get("corrected").is_some_and(positive) {
        gaps.push("holds and no corrected pull request by number".into());
    }
    if holds.is_none() && row.get("corrected").is_some() {
        gaps.push("holds corrected and no holds".into());
    }
    gaps
}

#[must_use]
pub fn covered_ids(exclusion: &Object) -> &[Value] {
    match exclusion.get("covers") {
        Some(Value::Array(covers)) => covers,
        _ => &[],
    }
}

/// `repeats` returns the texts that stand more than once in `values`, each once, in [`Text`] order.
#[must_use]
pub fn repeats(values: &[Value]) -> Vec<&Text> {
    let mut counted: HashMap<&Text, usize> = HashMap::new();
    for value in values {
        if let Value::String(text) = value {
            *counted.entry(text).or_default() += 1;
        }
    }
    let mut repeated: Vec<&Text> = counted
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(text, _)| text)
        .collect();
    repeated.sort_unstable();
    repeated
}

/// `exclusion_gaps` judges the exclusion file `name` against the register's `rows`. The gaps are,
/// in order: an `id` other than `name`; a `reason` that fails [`nonblank`]; an empty
/// [`covered_ids`], which ends the gaps; each text of [`repeats`]; each covered value that is no
/// text, names no row whose `kind` is `escape`, or names a row whose `exclusion` is another value
/// than `name`; and an `approval` that fails [`nonblank`].
#[must_use]
pub fn exclusion_gaps(name: &Text, exclusion: &Object, rows: &Files) -> Vec<Text> {
    let named = Value::String(name.clone());
    let is_name = |value: Option<&Value>| value.is_some_and(|value| python::equal(value, &named));
    let mut gaps = Vec::new();
    if !is_name(exclusion.get("id")) {
        let id = shown(exclusion.get("id"));
        gaps.push(text!("id ", id, " differs from its file name"));
    }
    if !filled(exclusion.get("reason")) {
        gaps.push("lacks reason".into());
    }
    let covers = covered_ids(exclusion);
    if covers.is_empty() {
        gaps.push("covers needs the escape ids it excludes".into());
        return gaps;
    }
    for escape in repeats(covers) {
        gaps.push(text!("covers ", escape.repr(), " more than once"));
    }
    for escape in covers {
        let row = match escape {
            Value::String(escape) => rows.get(escape),
            _ => None,
        };
        let covered = row
            .is_some_and(|row| is_text(row.get("kind"), "escape") && is_name(row.get("exclusion")));
        if !covered {
            let escape = shown(Some(escape));
            gaps.push(text!(
                "covers ",
                escape,
                ", which is no escape row naming ",
                name
            ));
        }
    }
    if exclusion
        .get("approval")
        .is_some_and(|approval| !nonblank(approval))
    {
        gaps.push("approval, when present, cites the owner's approval".into());
    }
    gaps
}
