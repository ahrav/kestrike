//! Cargo's dependency record lists the file inputs to the `kestrike` library build. The lane keeps
//! one in the evidence for each build: [`LISTED`] for the listing and `<stem>.d` for each batch.
//!
//! The record is one rule and a line feed: the library's path and a colon, then a space and an
//! absolute path for each input. A backslash and a space encode a space inside a path.
//!
//! [`Built::read`] requires that form. [`Built::below`] returns the paths below the checkout's
//! top, relative to it. Stripping the [`ROOT`] suffix from the unique matching input path yields
//! the checkout top, so a judgment on another host reads the same names.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use super::evidence::{Entry, Evidence};
use super::judge::decode_error;
use super::surface::{COMPILED, folded, linked};
use crate::genmc::refusal::{Error, tool_failure};
use crate::text::Text;

/// The evidence name of the listing build's record.
pub const LISTED: &str = "kani-list.d";

pub fn batch_record(stem: &str) -> String {
    format!("{stem}.d")
}

pub fn is_batch_record(name: &str) -> bool {
    name.strip_suffix(".d").is_some_and(|stem| {
        stem == "kani"
            || stem.strip_prefix("kani-").is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            })
    })
}

/// The byte length above which [`Built::read`] refuses a record.
pub const BOUND: usize = 16 << 20;

/// The library's root file, below the checkout's top.
const ROOT: [&str; 2] = [COMPILED[0], "src/lib.rs"];

/// One record: its evidence name and its input paths in order, decoded.
#[derive(Debug, PartialEq, Eq)]
pub struct Built {
    name: String,
    paths: Vec<String>,
}

impl Built {
    /// `read` returns the record named `name`, or `None` for an absent entry.
    ///
    /// # Errors
    ///
    /// `read` returns the errors of [`Evidence::entry`], and a tool failure that opens with `name`
    /// for an irregular or digest-only entry and for file bytes that fail validation. Valid bytes
    /// encode UTF-8 text of one line and a line feed: a path and a colon, then one or more
    /// distinct absolute paths free of NUL, each behind one space.
    pub fn read(evidence: &Evidence, name: &str) -> Result<Option<Self>, Error> {
        let entry = evidence.entry(OsStr::new(name))?;
        let refused = |words: String| tool_failure(format!("{name} {words}"));
        let bytes = match &*entry {
            Entry::Absent => return Ok(None),
            Entry::Irregular => return Err(refused("is no regular file".to_owned())),
            Entry::Digest { .. } => return Err(refused("was taken".to_owned())),
            Entry::File { bytes, .. } => bytes,
        };
        if bytes.len() > BOUND {
            return Err(refused(format!("is larger than {BOUND} bytes")));
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|error| refused(format!("is not UTF-8: {}", decode_error(bytes, &error))))?;
        let paths = named(text).map_err(refused)?;
        Ok(Some(Self {
            name: name.to_owned(),
            paths,
        }))
    }

    pub fn paths(&self) -> &[String] {
        &self.paths
    }

    /// `below` returns the record's paths below the checkout's top, relative to it, with `.` and
    /// `..` folded, sorted and distinct. `top` is the judge's checkout. When a checkout path
    /// compares unequal to its folded form, `below` requires each prefix of the written path to
    /// pass the symbolic-link check in `top`: the kernel resolves `..` from a link's target, and
    /// the fold resolves it by name.
    ///
    /// # Errors
    ///
    /// `below` returns a tool failure that opens with the record's name for a path whose `..`
    /// steps pass `/`, for zero or multiple distinct folded paths ending in [`ROOT`], for a
    /// symbolic link at such a prefix, and for a path that enters the top only after folding.
    pub fn below(&self, top: &Path) -> Result<Vec<String>, Error> {
        let refused = |words: String| tool_failure(format!("{} {words}", self.name));
        let shown = |path: &str| Text::from(path).repr();
        let mut placed = Vec::with_capacity(self.paths.len());
        for path in &self.paths {
            let written = Path::new(&path[1..]);
            let Some(folded) = folded(written) else {
                return Err(refused(format!(
                    "names {}, which climbs above the root",
                    shown(path)
                )));
            };
            placed.push((path, written, folded));
        }
        let root: PathBuf = ROOT.iter().collect();
        let roots: BTreeSet<&Path> = placed
            .iter()
            .filter(|(_, _, folded)| folded.ends_with(&root))
            .map(|(_, _, folded)| folded.as_path())
            .collect();
        let depth = root.components().count();
        let lane = match roots.len() {
            1 => roots.first().and_then(|path| path.ancestors().nth(depth)),
            0 => None,
            count => {
                return Err(refused(format!(
                    "names {count} files {}, so it does not state the checkout's top",
                    root.display()
                )));
            }
        };
        let Some(lane) = lane else {
            return Err(refused(format!(
                "names no {}, the root of the library the lane builds",
                root.display()
            )));
        };
        let mut below = BTreeSet::new();
        for (path, written, placed) in &placed {
            let relative = match written.strip_prefix(lane) {
                Ok(inside) => {
                    let Some(relative) = folded(inside) else {
                        return Err(refused(format!(
                            "names {}, which steps above the checkout's top from below it, so \
                             the judge cannot place the file",
                            shown(path)
                        )));
                    };
                    if inside != relative.as_path() {
                        if let Some(link) = linked(top, inside) {
                            return Err(refused(format!(
                                "names {}, which passes through the symbolic link {}, so the \
                                 judge cannot place the file",
                                shown(path),
                                link.display()
                            )));
                        }
                        if let Some(plain) = stepped(top, inside) {
                            return Err(refused(format!(
                                "names {}, which steps up from {}, no directory of the \
                                 checkout, so the judge cannot place the file",
                                shown(path),
                                plain.display()
                            )));
                        }
                    }
                    relative
                }
                Err(_) if placed.starts_with(lane) => {
                    return Err(refused(format!(
                        "names {}, which reaches the checkout through a step outside it, so the \
                         judge cannot place the file",
                        shown(path)
                    )));
                }
                Err(_) => continue,
            };
            below.insert(relative.to_string_lossy().into_owned());
        }
        Ok(below.into_iter().collect())
    }
}

/// `named` returns the input paths of one LF-terminated Cargo rule in record order.
fn named(text: &str) -> Result<Vec<String>, String> {
    let rule = match text.strip_suffix('\n') {
        Some(rule) if !rule.is_empty() && !rule.contains('\n') => rule,
        _ => {
            return Err(
                "is no one rule that ends in a line feed: Cargo writes `<library>: <path> ...` \
                 on one line"
                    .to_owned(),
            );
        }
    };
    if rule.contains("\\ /") {
        return Err(
            "holds a backslash, a space and a slash in a row, which one name with a space \
             and two names both spell"
                .to_owned(),
        );
    }
    let mut words = parted(rule);
    let library = words.next().unwrap_or_default();
    if library.len() < 2 || !library.ends_with(':') {
        return Err(format!(
            "opens with {}, where Cargo writes the library's path and a colon",
            Text::from(library.as_str()).repr()
        ));
    }
    let mut paths = Vec::new();
    let mut seen = BTreeSet::new();
    for path in words {
        let shown = || Text::from(path.as_str()).repr();
        if path.is_empty() {
            return Err("holds an empty name: Cargo parts its paths by one space".to_owned());
        }
        if !path.starts_with('/') {
            return Err(format!(
                "names {}, which is not absolute: Cargo writes absolute paths unless its \
                 configuration sets a base directory for them",
                shown()
            ));
        }
        if path.contains('\0') {
            return Err(format!("names {}, which holds a NUL", shown()));
        }
        if !seen.insert(path.clone()) {
            return Err(format!("names {} twice", shown()));
        }
        paths.push(path);
    }
    if paths.is_empty() {
        return Err("names no file".to_owned());
    }
    Ok(paths)
}

/// `parted` treats a backslash immediately followed by a space as one literal space. All other
/// spaces separate words, and `parted` preserves every other backslash.
fn parted(rule: &str) -> impl Iterator<Item = String> + '_ {
    let mut characters = rule.chars().peekable();
    let mut ended = false;
    std::iter::from_fn(move || {
        if ended {
            return None;
        }
        let mut word = String::new();
        loop {
            match characters.next() {
                None => {
                    ended = true;
                    return Some(word);
                }
                Some('\\') if characters.peek() == Some(&' ') => {
                    characters.next();
                    word.push(' ');
                }
                Some(' ') => return Some(word),
                Some(other) => word.push(other),
            }
        }
    })
}

fn stepped(top: &Path, written: &Path) -> Option<PathBuf> {
    let mut prefix = PathBuf::new();
    for component in written.components() {
        if component == Component::ParentDir {
            let held = std::fs::symlink_metadata(top.join(&prefix));
            if !held.is_ok_and(|entry| entry.is_dir()) {
                return Some(prefix);
            }
        }
        prefix.push(component);
    }
    None
}

#[cfg(test)]
#[path = "built_tests.rs"]
mod tests;
