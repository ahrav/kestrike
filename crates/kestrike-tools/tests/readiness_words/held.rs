//! A failure line names the table, the row's index, its case, the document, the cut or key and the
//! word, identifying the row to edit after a document change.

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path};

use kestrike_tools::json::{self, Value};
use kestrike_tools::python;
use kestrike_tools::text::{self, Text};

use super::cuts::{Cut, Region, Step, cut_all, cut_from};
use super::read::{Form, Keys, Row};
use super::top;

/// `read_file` opens `path` once in nonblocking mode and rejects a symlink at the final component. It
/// checks that the opened file is regular and reads through the same descriptor.
pub(super) fn read_file(path: &Path) -> Result<String, String> {
    let mut file: File = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| format!("no regular file: {error}"))?;
    let status = file
        .metadata()
        .map_err(|error| format!("no regular file: {error}"))?;
    if !status.is_file() {
        return Err("no regular file".to_owned());
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| format!("the read fails: {error}"))?;
    String::from_utf8(bytes).map_err(|_| "no UTF-8".to_owned())
}

/// `document` reads `path` relative to the tree's top as UTF-8 and normalizes `\r\n` and `\r` to
/// `\n`.
///
/// # Errors
///
/// `document` returns `Err` for an absolute path, a `..` component, a non-regular file, and invalid
/// UTF-8.
pub(crate) fn document(path: &str) -> Result<String, String> {
    document_in(&top(), path)
}

pub(super) fn document_in(root: &Path, path: &str) -> Result<String, String> {
    let relative = Path::new(path);
    if relative.is_absolute() {
        return Err("the path is absolute".to_owned());
    }
    if relative
        .components()
        .any(|part| part == Component::ParentDir)
    {
        return Err("the path holds ..".to_owned());
    }
    read_file(&root.join(relative)).map(text::newlines)
}

/// `held` checks `row` against the documents of the tree. A hand row holds, since the reader
/// checked its form.
///
/// # Errors
///
/// `held` returns `Err` with one line per reported failure. Each line identifies the table, the row's
/// index, its case and its document.
pub(crate) fn held(row: &Row) -> Result<(), Vec<String>> {
    let failures = held_in(&top(), row);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures)
    }
}

pub(super) fn held_in(root: &Path, row: &Row) -> Vec<String> {
    let (document, failures) = match &row.form {
        Form::Hand { .. } => return Vec::new(),
        Form::Words {
            document,
            region,
            keys,
        } => (document, words(root, document, region, keys)),
        Form::Entries {
            document,
            each,
            region,
            marks,
            ids,
        } => (document, entries(root, document, each, region, marks, ids)),
    };
    failures
        .into_iter()
        .map(|failure| {
            format!(
                "{} row {} case {}: document {document}: {failure}",
                row.table, row.index, row.case
            )
        })
        .collect()
}

fn words(root: &Path, document: &str, region: &[Cut], keys: &Keys) -> Vec<String> {
    let region = match document_in(root, document).and_then(|text| cut_all(&text, region)) {
        Ok(region) => region,
        Err(failure) => return vec![failure],
    };
    let mut failures = Vec::new();
    if *keys == Keys::default() {
        match &region {
            Region::Text(text) if !text.is_empty() => {}
            Region::Text(_) => failures.push("the region is empty".to_owned()),
            Region::Value(_) => {
                failures.push("a row with no key asks a text, and the region is no text".to_owned())
            }
        }
    }
    for mark in &keys.within {
        match contains(&region, mark) {
            Ok(true) => {}
            Ok(false) => failures.push(format!("key in {mark:?}: absent from the region")),
            Err(failure) => failures.push(format!("key in {mark:?}: {failure}")),
        }
    }
    for mark in &keys.out {
        match contains(&region, mark) {
            Ok(false) => {}
            Ok(true) => failures.push(format!("key out {mark:?}: present in the region")),
            Err(failure) => failures.push(format!("key out {mark:?}: {failure}")),
        }
    }
    let text = match &region {
        Region::Text(text) => Some(text.as_str()),
        Region::Value(_) => None,
    };
    let textual = |key: &str, mark: &str| format!("key {key} {mark:?}: the region is no text");
    for (mark, asked) in &keys.count {
        match text.map(|text| text.matches(mark.as_str()).count()) {
            Some(stands) if stands == *asked => {}
            Some(stands) => failures.push(format!(
                "key count {mark:?}: stands {stands} times, and {asked} are asked"
            )),
            None => failures.push(textual("count", mark)),
        }
    }
    if let Some(asked) = &keys.equals {
        let found = match &region {
            Region::Text(text) => Value::String(Text::from(text.as_str())),
            Region::Value(value) => value.clone(),
        };
        if !python::equal(&found, asked) {
            failures.push(format!(
                "key equals {}: the region is {}",
                json::line(asked),
                json::line(&found)
            ));
        }
    }
    let mut last: Option<(usize, &str)> = None;
    for mark in &keys.order {
        match text.map(|text| text.find(mark.as_str())) {
            None => failures.push(textual("order", mark)),
            Some(None) => failures.push(format!("key order {mark:?}: absent from the region")),
            Some(Some(at)) => {
                if let Some((before, earlier)) = last
                    && at <= before
                {
                    failures.push(format!(
                        "key order {mark:?}: stands at {at}, and {earlier:?} stands at {before}"
                    ));
                }
                last = Some((at, mark));
            }
        }
    }
    for (key, mark, starts) in [("starts", &keys.starts, true), ("ends", &keys.ends, false)] {
        let Some(mark) = mark else { continue };
        match text {
            Some(text) if starts && text.starts_with(mark.as_str()) => {}
            Some(text) if !starts && text.ends_with(mark.as_str()) => {}
            Some(text) => failures.push(format!(
                "key {key} {mark:?}: the region is {:?}",
                shortened(text)
            )),
            None => failures.push(textual(key, mark)),
        }
    }
    failures
}

fn shortened(text: &str) -> String {
    if text.chars().count() <= 120 {
        return text.to_owned();
    }
    let head: String = text.chars().take(60).collect();
    let tail: Vec<char> = text.chars().rev().take(60).collect();
    format!("{head} ... {}", tail.iter().rev().collect::<String>())
}

fn contains(region: &Region, mark: &str) -> Result<bool, String> {
    match region {
        Region::Text(text) => Ok(text.contains(mark)),
        Region::Value(Value::Array(items)) => {
            let mark = Value::String(Text::from(mark));
            Ok(items.iter().any(|item| python::same(item, &mark)))
        }
        Region::Value(Value::Object(object)) => Ok(object.get(mark).is_some()),
        Region::Value(_) => Err("the region is no text, list or object".to_owned()),
    }
}

fn entries(
    root: &Path,
    document: &str,
    each: &[Step],
    region: &[Cut],
    marks: &[String],
    ids: &[String],
) -> Vec<String> {
    let each = Cut::Member(each.to_vec());
    let text = match document_in(root, document) {
        Ok(text) => text,
        Err(failure) => return vec![failure],
    };
    let items = match cut_all(&text, std::slice::from_ref(&each)) {
        Ok(Region::Value(Value::Array(items))) => items,
        Ok(_) => return vec![format!("each {each}: the region is no list")],
        Err(failure) => return vec![format!("each {failure}")],
    };
    let (mut holding, mut failures, mut given) = (Vec::new(), Vec::new(), 0);
    for (at, item) in items.iter().enumerate() {
        let Value::Object(object) = item else {
            failures.push(format!("each {each}: element {at} is no object"));
            continue;
        };
        let found = cut_from(Region::Value(item.clone()), region);
        given += usize::from(found.is_ok());
        let holds =
            found.is_ok_and(|found| marks.iter().all(|mark| contains(&found, mark) == Ok(true)));
        if holds {
            match object.get("id").and_then(|id| match id {
                Value::String(id) => id.to_str(),
                _ => None,
            }) {
                Some(id) => holding.push(id.to_owned()),
                None => failures.push(format!(
                    "each {each}: element {at} holds every mark and has no text id"
                )),
            }
        }
    }
    if failures.is_empty() && !items.is_empty() && given == 0 {
        let region: Vec<String> = region.iter().map(ToString::to_string).collect();
        failures.push(format!(
            "region [{}]: no element of the list gives it",
            region.join(", ")
        ));
    }
    if failures.is_empty() && holding != ids {
        failures.push(format!(
            "key ids {ids:?}: the elements that hold every mark of in {marks:?} are {holding:?}"
        ));
    }
    failures
}
