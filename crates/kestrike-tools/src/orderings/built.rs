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
//! and refuses a record whose lines disagree. [`Record::read`] accepts a record only if one output
//! is named `libkestrike-<hex>.rlib`. That name identifies the kind of output: a test build links an
//! executable and a check writes metadata alone, so [`Record::read`] refuses the record of either.
//! The caller must ensure the build's flags left `cfg(test)` off. The record speaks for the target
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
use std::io::Read;
use std::path::Path;

use super::sources::{CRATE, climbed};
use crate::ownership::{Opened, open_regular};
use crate::paths::{Outside, reached};
use crate::text::{Text, text};

/// The most bytes of a record that [`Record::read`] accepts.
pub const BOUND: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The file cannot be read whole, or is no record of a build of the kernel crate's library: the
    /// sentence, which names the file as the caller gave it.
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
    /// `Record::read` keeps the listed paths that resolve under the place the crate's source
    /// directory resolves to. When a listed path leaves the checkout, or its last component is a
    /// link loop, `Record::read` returns [`Refusal::Outside`] if the path's text starts with the
    /// crate's source directory, and skips the path otherwise.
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
        let home = reached(root, &root.join(CRATE)).ok();
        let home = home.as_deref().and_then(Path::to_str).unwrap_or(CRATE);
        let (spelled, inside) = (format!("{CRATE}/"), format!("{home}/"));
        let (mut sources, mut stale) = (BTreeSet::new(), None);
        for path in listed {
            let at = root.join(&path);
            let walked = reached(root, &at).and_then(|place| match fs::metadata(&at) {
                Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                    Err(Outside::textless(path.clone()))
                }
                status => Ok((place, status)),
            });
            let (place, status) = match walked {
                Ok(found) => found,
                Err(walked) if path.starts_with(&spelled) => {
                    let named = text!(given, ": the listed path ", path).to_string();
                    return Err(Refusal::Outside(climbed(&path, walked).named(named)));
                }
                Err(_) => continue,
            };
            let status = status.ok().filter(fs::Metadata::is_file);
            let changed = status.and_then(|status| status.modified().ok());
            if stale.is_none() && changed.is_none_or(|changed| changed > written) {
                stale = Some(place.to_string_lossy().into_owned());
            }
            let place = place.to_str().filter(|place| place.starts_with(&inside));
            sources.extend(place.map(str::to_owned));
        }
        if sources.is_empty() {
            return Err(refuse(&format!("lists no source under {CRATE}")));
        }
        let sources = stale.map_or(Sources::Listed(sources), Sources::Stale);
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
/// part before that `:`. A line that holds `: ` is an output's rule:
/// the output, `: ` and the per-file names, as written, joined by single spaces.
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
            Some(name) if !name.is_empty() => names.push(name),
            _ => return Err(unruled(at)),
        }
    }
    let files = format!(": {}", names.join(" "));
    let mut library = false;
    for (at, line) in rules().filter(|(_, line)| line.contains(": ")) {
        let output = line.strip_suffix(&files);
        let output = output.filter(|output| !output.is_empty());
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
