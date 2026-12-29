//! The judge of the record's files: the two rules of the boundary, held to the files the paths
//! lead to. The record lists each file the compiler opened for the binary's own unit by the path
//! the compiler opened it by, from the checkout's top. A path is judged through the kernel's own
//! lookup, which follows each link before the `..` behind it, as the compiler's open did.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::{ROOT, SOURCES};
use crate::orderings::built::ruled;

/// The device and the inode of a file: what tells one file from another, whatever names it.
type Identity = (u64, u64);

/// Every file that a name under [`SOURCES`] of the checkout at `top` leads to, each link
/// followed, by its identity, with the first such name in the order of the names' bytes. The
/// set holds the files that the orderings check and the atomics check classify, which both list
/// from that directory, and more: every file there, whatever its name ends in. A directory is
/// listed once, also where a link leads to it again, so a link back to a directory of the walk
/// ends there.
///
/// # Errors
///
/// A sentence that names the first entry whose status or whose listing is refused: a link that
/// leads to no file or back to itself, and a directory that does not list.
pub fn candidates(top: &Path) -> Result<BTreeMap<Identity, String>, String> {
    let unwalked = |name: &Path, error: &std::io::Error| {
        format!("{SOURCES} is not walked whole: {}: {error}", name.display())
    };
    let (mut found, mut listed) = (BTreeMap::<Identity, String>::new(), BTreeSet::new());
    let mut pending = vec![PathBuf::from(SOURCES)];
    while let Some(name) = pending.pop() {
        let at = top.join(&name);
        let status = fs::metadata(&at).map_err(|error| unwalked(&name, &error))?;
        let identity = (status.dev(), status.ino());
        if status.is_dir() {
            if listed.insert(identity) {
                for entry in fs::read_dir(&at).map_err(|error| unwalked(&name, &error))? {
                    let entry = entry.map_err(|error| unwalked(&name, &error))?;
                    pending.push(name.join(entry.file_name()));
                }
            }
        } else if status.is_file() {
            let name = name.display().to_string();
            let held = found.entry(identity).or_insert_with(|| name.clone());
            if name < *held {
                *held = name;
            }
        }
    }
    Ok(found)
}

/// The refusals of the inputs that the record at `record` lists, for the checkout at `top`:
/// one line for each input whose place, with each link followed, stands under the place that
/// [`SOURCES`] leads to, and one for each other input that is the same file as a member of
/// [`candidates`], which names both. An input is read from `top` by its path as listed.
///
/// # Errors
///
/// A sentence for a record that is not read or is no whole set of rules, that lists no input or
/// does not list [`ROOT`]; for an input whose path leads to no regular file, a link loop and a
/// refused status among them; and the sentence of [`candidates`].
pub(super) fn refusals(top: &Path, record: &Path) -> Result<Vec<String>, String> {
    let named = record.file_name().unwrap_or(record.as_os_str());
    let named = named.to_string_lossy();
    let unread = |reason: &str| format!("the record {named} {reason}, so it is not read");
    let text = fs::read_to_string(record);
    let text = text.map_err(|error| unread(&format!("cannot be read: {error}")))?;
    let (_, inputs) = ruled(&text).map_err(|reason| unread(&reason))?;
    if inputs.is_empty() {
        return Err(unread("lists no input"));
    }
    if !inputs.iter().any(|input| input == ROOT) {
        return Err(unread(&format!("does not list the root {ROOT}")));
    }
    let candidates = candidates(top)?;
    let sources = fs::canonicalize(top.join(SOURCES));
    let sources = sources.map_err(|error| format!("{SOURCES} is not walked whole: {error}"))?;
    let mut lines = Vec::new();
    for input in &inputs {
        let at = top.join(input);
        let unjudged = |error: &dyn std::fmt::Display| {
            format!("the input {input} leads to no file, so it is not judged: {error}")
        };
        let status = fs::metadata(&at).map_err(|error| unjudged(&error))?;
        if !status.is_file() {
            return Err(unjudged(&"the path leads to no regular file"));
        }
        let place = fs::canonicalize(&at).map_err(|error| unjudged(&error))?;
        if place.starts_with(&sources) {
            lines.push(format!("refused: an input under {SOURCES}: {input}"));
        } else if let Some(candidate) = candidates.get(&(status.dev(), status.ino())) {
            lines.push(format!(
                "refused: the input {input} is the same file as the candidate {candidate}"
            ));
        }
    }
    Ok(lines)
}

#[cfg(test)]
#[path = "inputs_tests.rs"]
mod tests;
