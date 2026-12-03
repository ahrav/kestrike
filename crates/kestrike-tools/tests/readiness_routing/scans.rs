//! The routing scans read the alarm catalog's rows, the runbook index's entries and the text of each
//! guide that an entry of kind `investigation` names, and give each row a rule finds as
//! `(alarm id, why)` for [`unrouted`] and `(alarm id, file)` for the other four.
//!
//! A scan reads each member of a row or an entry at the step its rule needs it, so a test row needs
//! only the members its scan reads. A member that a scan compares with a word reads as unequal where
//! it is no text. A missing member, or a non-string member that the scan uses as a key, a path or a
//! text of a finding, refuses the scan with the member's name. [`unrouted`] reads a link whose `read`
//! gives an error as no file; every other read that gives an error refuses the scan with the path.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use kestrike_tools::classes::compiled;
use kestrike_tools::json::{self, Value};
use kestrike_tools::readiness::{self, TBD};
use kestrike_tools::text::{self, Text};
use regex::Regex;

use crate::readiness_words::{Region, cut, links, passages, sentences, table_lines};

pub(super) type Read<'a> = dyn Fn(&str) -> Result<String, String> + 'a;

pub(super) type Found = Vec<(String, String)>;

pub(super) const STORE_ALARM: &str = "zones.store.alarm";
pub(super) const JOURNAL_LINE: &str = "`ClientWithdrawn`";
pub(super) const WARM_UP_FLAG: &str = "zones.flags.warm-up";
pub(super) const SEALED_WORDS: &str = "`status.sealed`";
const PRINTED_LABELS: &str = "zones.gate.";

static NAMED_ID: LazyLock<Regex> = LazyLock::new(|| compiled(r"`([a-z0-9][a-z0-9-]*)`"));
static CODE_SPAN: LazyLock<Regex> = LazyLock::new(|| compiled(r"`[^`]*`"));
static SEALED_LABEL: LazyLock<Regex> = LazyLock::new(|| compiled(r"`(zones\.[a-z0-9_.*-]+)`"));
static DEVIATION: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(r#"[{"step": "G1", "field": "Deviation"}]"#)
        .unwrap_or_else(|error| panic!("the cut of step G1's Deviation reads as JSON: {error}"))
});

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

fn guide_of<'a>(guides: &HashMap<&str, &'a str>, row: &Value) -> Result<Option<&'a str>, String> {
    Ok(match member(row, "runbook")? {
        Value::String(slug) => slug.to_str().and_then(|slug| guides.get(slug).copied()),
        _ => None,
    })
}

fn read_or_refuse(read: &Read, path: &str) -> Result<String, String> {
    read(path).map_err(|reason| format!("{path}: {reason}"))
}

/// Where two entries of kind `investigation` share an id, the later entry's file stands.
pub(super) fn guides(entries: &[Value]) -> Result<HashMap<&str, &str>, String> {
    let mut guides = HashMap::new();
    for entry in entries {
        if equals(entry, "kind", "investigation")? {
            guides.insert(word(entry, "id")?, word(entry, "file")?);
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
    let mut texts: HashMap<String, String> = HashMap::new();
    let mut text = |path: &str| -> Result<String, String> {
        if let Some(text) = texts.get(path) {
            return Ok(text.clone());
        }
        let text = read(path)?;
        texts.insert(path.to_owned(), text.clone());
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

pub(super) fn sealed_unmarked(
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
        let sealed = SEALED_LABEL
            .captures_iter(&first)
            .filter_map(|label| label.get(1))
            .any(|label| !label.as_str().starts_with(PRINTED_LABELS));
        if sealed && !(first.contains(SEALED_WORDS) && first.contains(TBD)) {
            found.push((word(row, "id")?.to_owned(), path.to_owned()));
        }
    }
    Ok(found)
}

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

pub(super) fn unheld(rows: &[Value], entries: &[Value], read: &Read) -> Result<Found, String> {
    let guides = guides(entries)?;
    let mut found = Vec::new();
    for row in rows {
        let Some(path) = guide_of(&guides, row)? else {
            continue;
        };
        let Value::Array(guards) = member(row, "guard")? else {
            return Err(format!(
                "the member \"guard\" of {} is no list",
                json::line(row)
            ));
        };
        let mut held = false;
        for guard in guards {
            if equals(guard, "field", WARM_UP_FLAG)? {
                held = true;
                break;
            }
        }
        if !held {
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
