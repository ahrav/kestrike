//! The routing scans read the alarm catalog's rows, the runbook index's entries and the text of each
//! guide that an entry of kind `investigation` names, and give each row a rule finds as
//! `(alarm id, why)` for [`unrouted`] and `(alarm id, file)` for the other four.
//!
//! A scan reads each member of a row or an entry at the step its rule needs it, so a test row needs
//! only the members its scan reads. A member that a scan compares with a word reads as unequal where
//! it is no text. A missing member refuses the scan with the member's name, and so does a non-string
//! member that the scan uses as a key, a path or a text of a finding, with two exceptions. Outside
//! [`unrouted`], a `runbook` that is a number, a boolean or null names no guide, and a `runbook` that
//! is a list or an object refuses the scan. An entry of kind `investigation` whose `file` is null is
//! a guide with no path: the four scans that read a guide by its path pass each row that names it by
//! with no read, and [`unrouted`] refuses a row that names it. [`unrouted`] reads a link whose `read`
//! gives an error as no file; every other read that gives an error refuses the scan with the path.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::LazyLock;

use kestrike_tools::classes::compiled;
use kestrike_tools::json::{self, Value};
use kestrike_tools::python;
use kestrike_tools::readiness::{self, TBD};
use kestrike_tools::text::{self, Text};
use regex::Regex;

use crate::readiness_words::{Region, cut, links, passages, sentences, table_lines};

pub(super) type Read<'a> = dyn Fn(&str) -> Result<String, String> + 'a;

pub(super) type Found = Vec<(String, String)>;

/// The guides of an index by id, each with the path of its file, or `None` for an entry whose
/// `file` is null.
pub(super) type Guides<'a> = HashMap<&'a str, Option<&'a str>>;

pub(super) const STORE_ALARM: &str = "zones.store.alarm";
pub(super) const JOURNAL_LINE: &str = "`ClientWithdrawn`";
pub(super) const WARM_UP_FLAG: &str = "zones.flags.warm-up";
pub(super) const SEALED_WORDS: &str = "`status.sealed`";
pub(super) const PART_WORDS: &str = "`part.";
const PRINTED_LABELS: &str = "zones.gate.";

static NAMED_ID: LazyLock<Regex> = LazyLock::new(|| compiled(r"`([a-z0-9][a-z0-9-]*)`"));
static CODE_SPAN: LazyLock<Regex> = LazyLock::new(|| compiled(r"`[^`]*`"));
static SEALED_LABEL: LazyLock<Regex> = LazyLock::new(|| compiled(r"`(zones\.[a-z0-9_.*-]+)`"));
static DEVIATION: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(r#"[{"step": "G1", "field": "Deviation"}]"#)
        .unwrap_or_else(|error| panic!("the cut of step G1's Deviation reads as JSON: {error}"))
});

/// `cells_of` strips `line`, trims its leading and trailing `|` characters, cuts the rest at each `|`
/// whose byte before is no backslash and trims white space from each cell, so `\|` stays inside its
/// cell, inside a code span too.
pub(super) fn cells_of(line: &str) -> Vec<String> {
    let inner = text::strip_str(line).trim_matches('|');
    let bytes = inner.as_bytes();
    let (mut cells, mut start) = (Vec::new(), 0);
    for (at, byte) in bytes.iter().enumerate() {
        if *byte == b'|' && (at == 0 || bytes[at - 1] != b'\\') {
            cells.push(text::strip_str(&inner[start..at]).to_owned());
            start = at + 1;
        }
    }
    cells.push(text::strip_str(&inner[start..]).to_owned());
    cells
}

/// A page resolves a link from the directory its file lies in, so `linked_path` joins `name` to the
/// directory of `holder` and resolves `.`, `..` and empty components: an absolute `name` replaces the
/// directory, a path that opens with exactly two slashes keeps both, and a `..` above a relative
/// path's start stays in the result.
pub(super) fn linked_path(name: &str, holder: &str) -> String {
    let mut directory = &holder[..holder.rfind('/').map_or(0, |at| at + 1)];
    if directory.bytes().any(|byte| byte != b'/') {
        directory = directory.trim_end_matches('/');
    }
    let joined = if name.starts_with('/') {
        name.to_owned()
    } else if directory.is_empty() || directory.ends_with('/') {
        format!("{directory}{name}")
    } else {
        format!("{directory}/{name}")
    };
    let slashes = match joined.bytes().take_while(|&byte| byte == b'/').count() {
        0 => 0,
        2 => 2,
        _ => 1,
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." if (slashes == 0 && parts.is_empty()) || parts.last() == Some(&"..") => {
                parts.push(part);
            }
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let path = format!("{}{}", "/".repeat(slashes), parts.join("/"));
    if path.is_empty() {
        ".".to_owned()
    } else {
        path
    }
}

/// A page shows a link inside a code span as code, so `linked_files` reads links outside the spans.
pub(super) fn linked_files(text: &str, holder: &str) -> BTreeSet<String> {
    links(&unspanned(text))
        .into_iter()
        .filter(|(name, _)| !name.is_empty())
        .map(|(name, _)| linked_path(&name, holder))
        .collect()
}

fn unspanned(text: &str) -> String {
    let (mut kept, mut at) = (String::with_capacity(text.len()), 0);
    for span in readiness::spans(text) {
        kept.push_str(&text[at..span.start]);
        at = span.end;
    }
    kept.push_str(&text[at..]);
    kept
}

pub(super) fn member<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    match value {
        Value::Object(object) => object
            .get(key)
            .ok_or_else(|| format!("the member {key:?} is absent from {}", json::line(value))),
        _ => Err(format!(
            "{} is no object, so it holds no {key:?}",
            json::line(value)
        )),
    }
}

pub(super) fn word<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    match member(value, key)? {
        Value::String(text) => text
            .to_str()
            .ok_or_else(|| format!("the member {key:?} of {} is no UTF-8", json::line(value))),
        _ => Err(format!(
            "the member {key:?} of {} is no text",
            json::line(value)
        )),
    }
}

pub(super) fn equals(value: &Value, key: &str, word: &str) -> Result<bool, String> {
    Ok(matches!(member(value, key)?, Value::String(text) if *text == word))
}

/// `slug_of` returns `Ok(Some(slug))` for a UTF-8 `runbook` string, `Ok(None)` for a non-UTF-8
/// string, a number, a boolean or null, and `Err` for a list or an object.
fn slug_of(row: &Value) -> Result<Option<&str>, String> {
    Ok(match member(row, "runbook")? {
        Value::String(slug) => slug.to_str(),
        Value::Array(_) | Value::Object(_) => {
            return Err(format!(
                "the member \"runbook\" of {} is a list or an object",
                json::line(row)
            ));
        }
        _ => None,
    })
}

/// `guide_of` gives the path of the guide whose id is the row's `runbook`: `Ok(None)` for a guide
/// with no path and wherever [`slug_of`] gives no id of a guide, and `Err` where [`slug_of`] does.
fn guide_of<'a>(guides: &Guides<'a>, row: &Value) -> Result<Option<&'a str>, String> {
    Ok(slug_of(row)?.and_then(|slug| guides.get(slug).copied().flatten()))
}

/// `names_guide` says whether the row's `runbook` is the id of a guide, with a path or with none,
/// and gives `Err` where [`slug_of`] does.
pub(super) fn names_guide(guides: &Guides, row: &Value) -> Result<bool, String> {
    Ok(slug_of(row)?.is_some_and(|slug| guides.contains_key(slug)))
}

pub(super) fn read_or_refuse(read: &Read, path: &str) -> Result<String, String> {
    read(path).map_err(|reason| format!("{path}: {reason}"))
}

/// `warm_up_guarded` iterates the row's `guard` as a JSON value: an array's elements, an object's
/// keys or a string's characters, so an empty object or string holds no guard. A guard that is no
/// object, or holds no `field`, refuses, and so does a `guard` that is a number, a boolean or null.
pub(super) fn warm_up_guarded(row: &Value) -> Result<bool, String> {
    let guards = python::iterated(member(row, "guard")?).ok_or_else(|| {
        format!(
            "the member \"guard\" of {} is no list, object or text",
            json::line(row)
        )
    })?;
    for guard in guards.iter() {
        if equals(guard, "field", WARM_UP_FLAG)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Where two entries of kind `investigation` share an id, the later entry's file stands. An entry
/// whose `file` is null maps to `None`. For every other `file`, `guides` requires UTF-8 text or
/// refuses.
pub(super) fn guides(entries: &[Value]) -> Result<Guides<'_>, String> {
    let mut guides = HashMap::new();
    for entry in entries {
        if equals(entry, "kind", "investigation")? {
            let id = word(entry, "id")?;
            let file = match member(entry, "file")? {
                Value::Null => None,
                _ => Some(word(entry, "file")?),
            };
            guides.insert(id, file);
        }
    }
    Ok(guides)
}

/// `decision_cells` strips the line, trims leading and trailing `|` characters and splits at each
/// remaining `|`. It returns `None` unless exactly one line matches.
pub(super) fn decision_cells(text: &str, alarm: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = table_lines(text)
        .into_iter()
        .filter(|(found, _)| found == alarm)
        .map(|(_, line)| line)
        .collect();
    let [line] = lines[..] else {
        return None;
    };
    Some(
        text::strip_str(line)
            .trim_matches('|')
            .split('|')
            .map(|cell| text::strip_str(cell).to_owned())
            .collect(),
    )
}

fn first_read(text: &str, alarm: &str) -> String {
    decision_cells(text, alarm)
        .and_then(|cells| cells.into_iter().nth(3))
        .unwrap_or_default()
}

fn named_ids(text: &str) -> Vec<&str> {
    NAMED_ID
        .captures_iter(text)
        .map(|found| found.get(1).map_or("", |id| id.as_str()))
        .collect()
}

/// `unrouted` finds a row whose `runbook` has no index entry. For a row whose entry is a guide, it
/// requires exactly one decision line for the row's id, with five cells and the row's severity in the
/// second, and finds each link of that line to a file `read` cannot give or to an anchor the target
/// lacks. For a paging row it finds a procedure cell whose case-folded text, behind its leading
/// characters outside `[A-Za-z]`, starts with `observation`, a sentence of the cell that links no file
/// of a procedure entry, and a cell that holds [`TBD`].
pub(super) fn unrouted(rows: &[Value], entries: &[Value], read: &Read) -> Result<Found, String> {
    let mut by_id = HashMap::new();
    for entry in entries {
        by_id.insert(word(entry, "id")?, entry);
    }
    let mut procedure_files = HashSet::new();
    for entry in entries {
        if equals(entry, "kind", "procedure")? {
            procedure_files.insert(word(entry, "file")?.to_owned());
        }
    }
    let mut texts: HashMap<String, Rc<str>> = HashMap::new();
    let mut text = |path: &str| -> Result<Rc<str>, String> {
        if let Some(text) = texts.get(path) {
            return Ok(Rc::clone(text));
        }
        let text: Rc<str> = read(path)?.into();
        texts.insert(path.to_owned(), Rc::clone(&text));
        Ok(text)
    };
    let mut found = Vec::new();
    for row in rows {
        let slug = word(row, "runbook")?;
        let Some(entry) = by_id.get(slug) else {
            found.push((
                word(row, "id")?.to_owned(),
                format!("runbook {slug} has no index entry"),
            ));
            continue;
        };
        if !equals(entry, "kind", "investigation")? {
            continue;
        }
        let file = word(entry, "file")?;
        let id = word(row, "id")?;
        let guide = text(file).map_err(|reason| format!("{file}: {reason}"))?;
        let lines: Vec<&str> = table_lines(&guide)
            .into_iter()
            .filter(|(alarm, _)| alarm == id)
            .map(|(_, line)| line)
            .collect();
        let [line] = lines[..] else {
            found.push((
                id.to_owned(),
                format!("{file} holds {} decision table lines for it", lines.len()),
            ));
            continue;
        };
        let cells = cells_of(line);
        let severity = word(row, "severity")?;
        if cells.len() != 5 || cells[1] != severity {
            found.push((
                id.to_owned(),
                format!("{file} reads no severity {severity} in a five-cell line"),
            ));
            continue;
        }
        for (name, anchor) in links(&unspanned(line)) {
            let path = if name.is_empty() {
                file.to_owned()
            } else {
                linked_path(&name, file)
            };
            let outside = path.starts_with('/') || path.split('/').next() == Some("..");
            let target = if outside { None } else { text(&path).ok() };
            let Some(target) = target else {
                found.push((
                    id.to_owned(),
                    format!("{file} links {name}, which is no file"),
                ));
                continue;
            };
            if !anchor.is_empty() && !readiness::anchors(&target).contains(&anchor) {
                found.push((
                    id.to_owned(),
                    format!("{file} links {name}#{anchor}, which is no anchor of it"),
                ));
            }
        }
        let parts = match sentences(&cells[4]) {
            parts if parts.is_empty() => vec![String::new()],
            parts => parts,
        };
        let unlinked = parts.iter().any(|part| {
            linked_files(part, file)
                .iter()
                .all(|linked| !procedure_files.contains(linked))
        });
        let watched = readiness::casefold(&Text::from(
            cells[4].trim_start_matches(|c: char| !c.is_ascii_alphabetic()),
        ))
        .to_str()
        .is_some_and(|folded| folded.starts_with("observation"));
        if severity == "page" && (watched || unlinked) {
            found.push((
                id.to_owned(),
                format!("{file} links no procedure entry for it"),
            ));
        }
        if severity == "page" && cells[4].contains(TBD) {
            found.push((
                id.to_owned(),
                format!("{file} ends a branch of it at a blocked act"),
            ));
        }
    }
    Ok(found)
}

/// `still_counts` finds a row on a rise of a count (`condition.op` is `delta`) whose guide's step G1
/// Deviation field names no code span of the row's id; a step or a field that is absent or stands
/// twice is a finding.
pub(super) fn still_counts(
    rows: &[Value],
    entries: &[Value],
    read: &Read,
) -> Result<Found, String> {
    let guides = guides(entries)?;
    let mut found = Vec::new();
    for row in rows {
        let Some(path) = guide_of(&guides, row)? else {
            continue;
        };
        if !equals(member(row, "condition")?, "op", "delta")? {
            continue;
        }
        let id = word(row, "id")?;
        let named = match cut(&read_or_refuse(read, path)?, &DEVIATION) {
            Ok(Region::Text(deviation)) => named_ids(&deviation).contains(&id),
            Ok(Region::Value(_)) | Err(_) => false,
        };
        if !named {
            found.push((id.to_owned(), path.to_owned()));
        }
    }
    Ok(found)
}

pub(super) fn part_unnamed(
    rows: &[Value],
    entries: &[Value],
    read: &Read,
) -> Result<Found, String> {
    let guides = guides(entries)?;
    let mut found = Vec::new();
    for row in rows {
        let Some(path) = guide_of(&guides, row)? else {
            continue;
        };
        let first = first_read(&read_or_refuse(read, path)?, word(row, "id")?);
        let unnamed = SEALED_LABEL
            .captures_iter(&first)
            .filter_map(|label| label.get(1))
            .map(|label| label.as_str())
            .filter(|label| !label.starts_with(PRINTED_LABELS))
            .any(|label| {
                let path = label.strip_prefix("zones.").unwrap_or(label);
                !first.contains(&format!("{PART_WORDS}{path}`"))
            });
        let blocked = first.contains(SEALED_WORDS) && first.contains(TBD);
        if unnamed || blocked {
            found.push((word(row, "id")?.to_owned(), path.to_owned()));
        }
    }
    Ok(found)
}

/// `journal_unread` finds a row on [`STORE_ALARM`] whose first-read cell opens its first code span
/// with anything but [`JOURNAL_LINE`], an absent cell included.
pub(super) fn journal_unread(
    rows: &[Value],
    entries: &[Value],
    read: &Read,
) -> Result<Found, String> {
    let guides = guides(entries)?;
    let mut found = Vec::new();
    for row in rows {
        let Some(path) = guide_of(&guides, row)? else {
            continue;
        };
        if !equals(row, "signal", STORE_ALARM)? {
            continue;
        }
        let first = first_read(&read_or_refuse(read, path)?, word(row, "id")?);
        if CODE_SPAN.find(&first).map(|span| span.as_str()) != Some(JOURNAL_LINE) {
            found.push((word(row, "id")?.to_owned(), path.to_owned()));
        }
    }
    Ok(found)
}

/// `unheld` finds a row guarded on [`WARM_UP_FLAG`] whose guide holds no passage naming the row's id
/// beside `this tree`, or holds one such passage with no sentence that says both `warm-up` and
/// `quiet`.
pub(super) fn unheld(rows: &[Value], entries: &[Value], read: &Read) -> Result<Found, String> {
    let guides = guides(entries)?;
    let mut found = Vec::new();
    for row in rows {
        let Some(path) = guide_of(&guides, row)? else {
            continue;
        };
        if !warm_up_guarded(row)? {
            continue;
        }
        let id = word(row, "id")?;
        let told: Vec<String> = passages(&read_or_refuse(read, path)?)
            .into_iter()
            .filter(|passage| passage.contains("this tree") && named_ids(passage).contains(&id))
            .collect();
        let quiet = told.iter().all(|passage| {
            sentences(passage)
                .iter()
                .any(|part| part.contains("warm-up") && part.contains("quiet"))
        });
        if told.is_empty() || !quiet {
            found.push((id.to_owned(), path.to_owned()));
        }
    }
    Ok(found)
}
