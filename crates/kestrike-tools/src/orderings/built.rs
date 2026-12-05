//! The compiler's record of a build of the kernel crate's library: the sources that build read, which
//! the catalog's check holds against the files its reading of the declarations excludes.
//!
//! The record is the dependency file rustc writes for one unit: one rule for each output,
//! `<output>: <file> <file> ...`, then one rule `<file>:` for each file the build read, and lines
//! that start with `# `. rustc escapes spaces in the files' paths as `\ `, so a `<file>:` rule
//! holds no `: ` and an output's rule holds one. rustc writes paths relative to its
//! starting directory. For a build of the workspace the starting directory is the checkout's top.
//!
//! [`listed`] takes the record's files from the `<file>:` rules and reads `\ ` in a name as a space.
//! It requires each output's rule to be the output, `: ` and those names joined by single spaces,
//! and refuses a record whose lines disagree, an output whose path holds `: ` and a `<file>:` rule
//! whose name holds a space with no backslash ahead of it. [`Record::read`] accepts a record only if one output
//! is named `libkestrike-<hex>.rlib`. That name shows the crate's library name and the kind of
//! output: a test build links an executable and a check writes metadata alone, so
//! [`Record::read`] refuses the record of either. The caller vouches for the package and the
//! checkout, and must ensure the build used those sources with `cfg(test)` disabled. The record
//! speaks for the target
//! and the features of the unit that left it.
//!
//! The caller may supply a record anywhere. [`Record::read`] opens it once, checks that the
//! descriptor names a regular file, and reads up to `BOUND + 1` bytes through that descriptor to
//! detect records larger than [`BOUND`]. [`Record::read`] resolves each listed path under the
//! checkout using names and link targets, following links before processing subsequent `..`
//! components, and reads the status of each path that leads into the checkout by the path as
//! listed. A listed file that is newer than the record file, that is no regular file or whose status
//! cannot be read makes the record stale, and a stale record lists no file. The time compared is the
//! record file's own, so the caller supplies the file rustc wrote or a copy that keeps its time.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::sources::{CRATE, climbed};
use crate::ownership::{Opened, open_regular};
use crate::paths::{Outside, reached};
use crate::text::{Text, text};

/// The most bytes of a record that [`Record::read`] accepts.
pub const BOUND: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `Record::read` uses `Unreadable` for read and format errors and for a non-stale library
    /// record that lists no source under `CRATE`: the sentence, which names the file as the caller
    /// gave it.
    Unreadable(Text),
    /// A listed path whose text starts with the crate's source directory leaves the checkout, or
    /// its walk cannot be followed to a place under the checkout.
    Outside(Outside),
}

/// The sources of a record: the files it lists, or the first listed file that makes it stale.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Sources {
    Listed(BTreeSet<String>),
    Stale(String),
}

/// A build record with a rule for `libkestrike-<hex>.rlib`, as [`Record::read`] accepted it: its
/// path as the caller gave it, and either the first listed file that makes the record stale or the
/// crate sources, each as a path relative to the checkout's top with every link followed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    given: Text,
    sources: Sources,
}

impl Record {
    /// `Record::read` opens `given` as supplied and resolves listed paths relative to `root`.
    ///
    /// `Record::read` keeps the listed paths that resolve strictly under the place the crate's
    /// source directory resolves to. When a listed path leaves the checkout, ends in a link loop or
    /// has a walk that an inspection error stops, `Record::read` returns [`Refusal::Outside`] if
    /// the path's text starts with the crate's source directory. For every other listed path, a
    /// proven checkout escape or a link loop makes `Record::read` skip the path, and a walk or a
    /// status that an inspection error stops makes the record stale where the path's text stays
    /// inside the checkout.
    ///
    /// # Errors
    ///
    /// `Record::read` returns [`Refusal::Unreadable`] for a path that names no regular file, a file
    /// that cannot be read, one past [`BOUND`] bytes, an empty one, one that is no UTF-8 or holds a
    /// NUL, one that [`listed`] refuses, and one that lists no source under the crate's source
    /// directory. `Record::read` returns [`Refusal::Outside`] for a listed path whose text starts
    /// with the crate's source directory and that leaves `root`, by its `..` components where its
    /// normal form climbs out and else through a link, or whose walk cannot be followed.
    pub fn read(root: &Path, given: &Path) -> Result<Self, Refusal> {
        let refuse = |reason: &str| Refusal::Unreadable(text!(given, " ", reason));
        let failed = |error: &std::io::Error| refuse(&format!("cannot be read: {error}"));
        let mut file = match open_regular(given) {
            Ok(Opened::File(file)) => file,
            Ok(_) => return Err(refuse("is no regular file")),
            Err(error) => return Err(failed(error.error())),
        };
        let status = file.metadata().map_err(|error| failed(&error))?;
        let written = status.modified().map_err(|error| failed(&error))?;
        let mut bytes = Vec::new();
        let read = file.by_ref().take(BOUND + 1).read_to_end(&mut bytes);
        read.map_err(|error| failed(&error))?;
        if bytes.len() as u64 > BOUND {
            return Err(refuse(&format!("is larger than {BOUND} bytes")));
        }
        if bytes.is_empty() {
            return Err(refuse("is empty"));
        }
        let text = String::from_utf8(bytes).ok();
        let Some(text) = text.filter(|text| !text.contains('\0')) else {
            return Err(refuse("is no UTF-8 text without a NUL"));
        };
        let listed = listed(&text).map_err(|reason| refuse(&reason))?;
        let home = reached(root, &root.join(CRATE)).unwrap_or_else(|_| PathBuf::from(CRATE));
        let (spelled, unseen) = (format!("{CRATE}/"), Outside::textless(String::new()));
        let (mut sources, mut stale, mut crated) = (BTreeSet::new(), None, false);
        for path in listed {
            let at = root.join(&path);
            let refused = |walked: Outside| {
                let named = text!(given, ": the listed path ", path).to_string();
                Refusal::Outside(climbed(&path, walked).named(named))
            };
            let place = match reached(root, &at) {
                Ok(place) => place,
                Err(walked) if path.starts_with(&spelled) => return Err(refused(walked)),
                Err(walked) => {
                    let hidden = walked.clone().named(String::new()) == unseen;
                    if hidden && stale.is_none() && climbed(&path, walked.clone()) == walked {
                        stale = Some(path.clone());
                    }
                    continue;
                }
            };
            let status = fs::metadata(&at);
            let looped = |error: &io::Error| error.raw_os_error() == Some(libc::ELOOP);
            if status.as_ref().is_err_and(looped) {
                if path.starts_with(&spelled) {
                    return Err(refused(Outside::textless(path.clone())));
                }
                if linked(root, &place) {
                    continue;
                }
            }
            let status = status.ok().filter(fs::Metadata::is_file);
            let changed = status.and_then(|status| status.modified().ok());
            if stale.is_none() && changed.is_none_or(|changed| changed > written) {
                stale = Some(place.to_string_lossy().into_owned());
            }
            let below = place.strip_prefix(&home);
            if below.is_ok_and(|below| below.components().next().is_some()) {
                crated = true;
                sources.extend(place.to_str().map(str::to_owned));
            }
        }
        let sources = match stale {
            Some(stale) => Sources::Stale(stale),
            None if crated => Sources::Listed(sources),
            None => return Err(refuse(&format!("lists no source under {CRATE}"))),
        };
        let given = Text::from_os(given.as_os_str());
        Ok(Self { given, sources })
    }

    /// Whether the build read `file`, a path relative to the checkout's top with every link followed.
    /// A stale record lists no file.
    pub fn lists(&self, file: &str) -> bool {
        matches!(&self.sources, Sources::Listed(listed) if listed.contains(file))
    }

    /// The report shows the record's path as given. For a stale record, the report appends
    /// `: stale and not used, since ` and names the first listed file that makes the record stale.
    pub fn line(&self) -> Text {
        match &self.sources {
            Sources::Listed(_) => self.given.clone(),
            Sources::Stale(source) => text!(
                self.given,
                ": stale and not used, since ",
                source,
                " is newer than the record or cannot be inspected"
            ),
        }
    }
}

/// `listed` returns the files of the record `text` in the order of its per-file rules, with each
/// `\ ` as a space. `listed` passes over an empty line, the line `#` and a line that starts with
/// `# `. A per-file rule is a line that holds no `: ` and ends in `:`, and the file's name is the
/// part before that `:`, with each space of it behind a backslash. A line that holds `: ` is an
/// output's rule: the output, which holds no `: `, then `: ` and the per-file names, as written,
/// joined by single spaces.
///
/// # Errors
///
/// `listed` returns an error if a per-file rule has an empty name, if a line is of neither kind, if
/// an output rule fails to match the required format, or if no output satisfies [`is_library`].
fn listed(text: &str) -> Result<Vec<String>, String> {
    let rules = || {
        let lines = text.split('\n').enumerate();
        lines.filter(|(_, line)| !line.is_empty() && *line != "#" && !line.starts_with("# "))
    };
    let unruled = |at: usize| {
        format!(
            "is no dependency file of one build: line {} is no rule",
            at + 1
        )
    };
    let mut names = Vec::new();
    for (at, line) in rules().filter(|(_, line)| !line.contains(": ")) {
        match line.strip_suffix(':') {
            Some(name) if !name.is_empty() && !name.replace("\\ ", "").contains(' ') => {
                names.push(name);
            }
            _ => return Err(unruled(at)),
        }
    }
    let files = format!(": {}", names.join(" "));
    let mut library = false;
    for (at, line) in rules().filter(|(_, line)| line.contains(": ")) {
        let output = line.strip_suffix(&files);
        let output = output.filter(|output| !output.is_empty() && !output.contains(": "));
        library |= is_library(output.ok_or_else(|| unruled(at))?);
    }
    if !library {
        return Err(
            "holds no rule for libkestrike-<hex>.rlib, the output of a build of the kernel \
             crate's library"
                .to_owned(),
        );
    }
    Ok(names.iter().map(|name| name.replace("\\ ", " ")).collect())
}

/// `linked` returns `true` if a component of `place` under `root` is a symbolic link. A full
/// resolution by [`reached`] follows every such link.
fn linked(root: &Path, place: &Path) -> bool {
    let mut at = root.to_owned();
    place.components().any(|part| {
        at.push(part);
        at.is_symlink()
    })
}

fn is_library(output: &str) -> bool {
    let name = output.rsplit_once('/').map_or(output, |(_, name)| name);
    let digits = name.strip_prefix("libkestrike-");
    let digits = digits.and_then(|behind| behind.strip_suffix(".rlib"));
    digits.is_some_and(|digits| {
        !digits.is_empty()
            && digits
                .bytes()
                .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
    })
}

#[cfg(test)]
#[path = "built_tests.rs"]
mod tests;
