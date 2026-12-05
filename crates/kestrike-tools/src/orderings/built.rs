//! The compiler's record of a build of the kernel crate's library: the sources that build read, which
//! the catalog's check holds against the files its reading of the declarations excludes.
//!
//! The record is the dependency file rustc writes for one unit: Makefile rules, one for each output,
//! whose prerequisites are the files the build read, then one rule with no prerequisite for each of
//! those files, and `#` lines. rustc writes each path relative to its starting directory, which for
//! a build of the workspace is the checkout's top, with each space as `\ ` and every other byte as
//! it is. [`Record::read`] reads `\ ` as a space, so it reads a name that ends in a backslash ahead
//! of the next path as one name, and a name that holds a line feed breaks its line. Either
//! misreading can produce a path different from the ones rustc wrote.
//!
//! [`Record::read`] accepts a record only if one of its rules names the library,
//! `libkestrike-<hex>.rlib`, as its target, and takes the prerequisites of those rules as the record's
//! sources. A test build links an executable and a check writes metadata alone, so [`Record::read`]
//! refuses the record of either. The record speaks for the target and the features of the unit that
//! left it.
//!
//! The caller may supply a record anywhere. [`Record::read`] opens it once, checks that the
//! descriptor names a regular file, and reads up to `BOUND + 1` bytes through that descriptor to
//! detect records larger than [`BOUND`]. [`Record::read`] resolves each listed path under the
//! checkout using names and link targets, following links before processing subsequent `..`
//! components. For each retained source, [`Record::read`] checks its modification time. A source
//! whose time is later than the record's, or whose status cannot be read, makes the record stale, and
//! a stale record lists no file.

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;

use super::sources::{CRATE, normpath};
use crate::ownership::{Opened, open_regular};
use crate::paths::{Outside, plain, reached};
use crate::text::{Text, text};

/// The most bytes of a record that [`Record::read`] accepts.
pub const BOUND: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The file cannot be read whole, or is no record of a build of the kernel crate's library: the
    /// sentence, which names the file as the caller gave it.
    Unreadable(Text),
    /// A listed path whose text stands under the crate's source directory leaves the checkout.
    Outside(Outside),
}

/// The sources of a record: the files it lists, or the first source that makes it stale.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Sources {
    Listed(BTreeSet<String>),
    Stale(String),
}

/// A build record with a rule targeting `libkestrike-<hex>.rlib`, as [`Record::read`] accepted it:
/// its path as the caller gave it, and the crate sources it lists, each as a path relative to the
/// checkout's top with every link followed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    given: Text,
    sources: Sources,
}

impl Record {
    /// `Record::read` opens `given` as supplied and resolves listed paths relative to `root`.
    ///
    /// `Record::read` keeps the listed paths that resolve under the crate's source directory. When
    /// a listed path leaves the checkout, `Record::read` returns [`Refusal::Outside`] if the path's
    /// text starts with the crate's source directory, and skips the path otherwise.
    ///
    /// # Errors
    ///
    /// `Record::read` returns [`Refusal::Unreadable`] for a path that names no regular file, a file
    /// that cannot be read, one past [`BOUND`] bytes, an empty one, one that is no UTF-8 or holds a
    /// NUL, one with a line that is neither empty, a `#` line nor a rule, one with no rule whose
    /// target is the library, and one that lists no source under the crate's source directory.
    /// `Record::read`
    /// returns [`Refusal::Outside`] for a listed path whose text starts with the crate's source
    /// directory and that leaves `root`, by its `..` components where its normal form climbs out and
    /// else through a link.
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
        let listed = prerequisites(&text).map_err(|reason| refuse(&reason))?;
        let inside = format!("{CRATE}/");
        let mut sources = Vec::new();
        for path in listed {
            let place = match reached(root, &root.join(&path)) {
                Ok(place) => place,
                Err(walked) if path.starts_with(&inside) => {
                    let climbed = plain(Path::new(&normpath(&path))).err();
                    let named = text!(given, ": the listed path ", path).to_string();
                    return Err(Refusal::Outside(climbed.unwrap_or(walked).named(named)));
                }
                Err(_) => continue,
            };
            let place = place.to_str().filter(|place| place.starts_with(&inside));
            sources.extend(place.map(str::to_owned));
        }
        if sources.is_empty() {
            return Err(refuse(&format!("lists no source under {CRATE}")));
        }
        let stale = sources.iter().find(|source| {
            let changed = fs::metadata(root.join(source)).and_then(|status| status.modified());
            changed.map_or(true, |changed| changed > written)
        });
        let sources = match stale {
            Some(source) => Sources::Stale(source.clone()),
            None => Sources::Listed(sources.into_iter().collect()),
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
    /// `: stale and not used, since ` and names the first source that makes the record stale.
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

/// `prerequisites` returns the paths behind the targets that [`is_library`] accepts, in the order
/// written, with each `\ ` as a space.
///
/// A rule is a line with a target, `: ` and its prerequisites, or a target and `:` at the line's end.
///
/// # Errors
///
/// `prerequisites` returns the reason for a text with a line that is neither empty, a `#` line nor
/// a rule, and for a text in which no rule's target is the library.
fn prerequisites(text: &str) -> Result<Vec<String>, String> {
    let mut listed = None;
    for (at, line) in text.split('\n').enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let rule = line.split_once(": ");
        let rule = rule.or_else(|| Some((line.strip_suffix(':')?, "")));
        let Some((target, behind)) = rule.filter(|(target, _)| !target.is_empty()) else {
            return Err(format!("is no dependency file: line {} is no rule", at + 1));
        };
        if is_library(&target.replace("\\ ", " ")) {
            let names = behind.replace("\\ ", "\0");
            let names = names.split(' ').filter(|name| !name.is_empty());
            let names = names.map(|name| name.replace('\0', " "));
            listed.get_or_insert_with(Vec::new).extend(names);
        }
    }
    listed.ok_or_else(|| {
        "holds no rule whose target is libkestrike-<hex>.rlib, the kernel crate's library as a \
         build outside cfg(test) writes it"
            .to_owned()
    })
}

fn is_library(target: &str) -> bool {
    let name = target.rsplit('/').next().unwrap_or(target);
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
