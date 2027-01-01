//! The compiler's record of a build of the kernel crate's library: the sources that build read, which
//! the catalog's check holds against the files its reading of the declarations excludes.
//!
//! The record is the dependency file rustc writes for one unit: one rule for each output,
//! `<output>: <file> <file> ...`, then one rule `<file>:` for each file the build read, and lines
//! that start with `# `. rustc escapes spaces in the source files' paths as `\ `, so a `<file>:` rule
//! holds no `: ` and an output's rule holds one. rustc writes paths relative to its
//! starting directory. For a build of the workspace the starting directory is the checkout's top.
//! Under its unstable options for binary dependency information and an external code generator,
//! rustc writes that backend's path with its spaces as they are, and [`listed`] refuses that record.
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
//! components, and reads the status of each inspected path by the path as listed. A path is
//! inspected when its text starts with the crate's source directory or stays under the checkout,
//! when `Walk::held` or `Walk::overlong` is set, or when [`placed`] returns `true` for it:
//! `fs::canonicalize` places
//! the path as listed under the canonical checkout root, or `fs::metadata` gives the path a status
//! and `fs::canonicalize` gives it no place, or, where `fs::metadata` fails for the path, a
//! canonical prefix from the listed path or the walk lies under the root, or its lexically
//! normalized extension by the remaining names does.
//! An
//! inspected path that is newer than the record
//! file, that is no regular file or whose status cannot be read makes the record stale, and so
//! does an inspected path that passes a link whose own modification time is later than the
//! record's. A stale record lists no file. The time compared is the record file's own, so the
//! caller supplies the file rustc wrote or a copy that keeps its time.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::sources::{CRATE, climbed};
use crate::ownership::{Opened, open_regular};
use crate::paths::{Outside, normalize, reached};
use crate::text::{Text, text};

/// The most bytes of a record that [`Record::read`] accepts.
pub const BOUND: u64 = 16 * 1024 * 1024;

/// The most links [`walked`] follows for one path, which is the most the Linux kernel follows in
/// one lookup.
const LINKS: usize = 40;

/// Linux `PATH_MAX` includes the terminating NUL; `placed` compares prefix lengths to this
/// limit before attempting canonicalization, and [`walked`] compares its own spelling to it where
/// the kernel refuses a status as a name too long.
const LONGEST: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `Record::read` uses `Unreadable` for read and format errors, for a record that names no
    /// crate source, and for a fresh record that lists no source under `CRATE`. The `Unreadable`
    /// message names the file as the caller gave it.
    Unreadable(Text),
    /// A listed path whose text starts with the crate's source directory leaves the checkout, or
    /// [`reached`], which takes each `..` by name, cannot follow it to a place under the checkout.
    Outside(Outside),
}

/// The sources of a record: the files it lists, or the first listed file that makes it stale.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Sources {
    Listed(BTreeSet<String>),
    Stale(String),
}

/// A build record with a rule for `libkestrike-<hex>.rlib`, as [`Record::read`] accepted it: its
/// path as the caller gave it, and either the first listed path that makes the record stale or the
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
    /// the path's text starts with the crate's source directory. Such a path that
    /// [`reached`] follows by its names and whose status the kernel then refuses, as one with
    /// `..` behind a directory that cannot be searched, makes the record stale; a status the
    /// kernel refuses for a link loop or for more than 40 links returns [`Refusal::Outside`].
    /// Every other
    /// listed path is
    /// inspected where the lexical normal form of `root.join(path)` lies inside `root`, where
    /// `Walk::held` or `Walk::overlong` is set, or where [`placed`] returns `true`:
    /// `fs::canonicalize` of the path as
    /// listed decides where its place starts with `top`, and where `fs::metadata` also gives
    /// the path a status. `fs::canonicalize` takes a `..` by the path's text, so it gives a
    /// place to a path whose `..` stands behind a directory that cannot be searched; where the
    /// kernel refuses the path's status, that place decides only under `top`. [`placed`]
    /// returns `true` for a path that `fs::metadata` gives a status and `fs::canonicalize` no
    /// place. If metadata fails, [`placed`] returns `true` immediately for a canonical path
    /// under `top`; otherwise it
    /// checks prefixes of the listed path, then prefixes of the walk's stop.
    /// Each check accepts a canonical prefix under `top` or a joined remainder that [`topped`]
    /// places under `top`. `Walk::overlong` is set where [`walked`] stopped because its own
    /// spelling of the path passes the kernel's path length limit: `Record::read` cannot decide
    /// where such a path leads, so it inspects the path, and the stopped walk makes the record
    /// stale. For an
    /// inspected path, the record is stale if the
    /// status as listed fails, names no regular file or is newer than the record, if [`reached`]
    /// reports that an inspection error stopped its walk, if `Walk::stale` is true, or if
    /// `fs::canonicalize(root)` fails. `Record::read` passes [`walked`] a relative path as listed
    /// from `root`, and an absolute path whose leading components match the absolute form of
    /// `root` from that leading part as the record spells it. It
    /// treats an empty `root` as `.` for [`walked`], for the lexical normal form and for
    /// `fs::canonicalize`.
    ///
    /// # Errors
    ///
    /// `Record::read` returns [`Refusal::Unreadable`] for a path that names no regular file, a file
    /// that cannot be read, one past [`BOUND`] bytes, an empty one, one that is no UTF-8 or holds a
    /// NUL, one that [`listed`] refuses, a fresh one with no listed path that resolves strictly under
    /// the place of `CRATE`, a stale one with no such path and none whose text starts with that
    /// directory. `Record::read` returns [`Refusal::Outside`] for a listed path whose text starts
    /// with the crate's source directory and that leaves `root`, by its `..` components where its
    /// normal form climbs out and else through a link, or that [`reached`] cannot follow. A path
    /// that [`reached`] follows and whose status the kernel then refuses, other than for a link
    /// loop or for more than 40 links, makes the record stale; for those two `Record::read`
    /// returns [`Refusal::Outside`].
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
        let given_top = if root.as_os_str().is_empty() {
            Path::new(".")
        } else {
            root
        };
        let base = std::path::absolute(given_top).unwrap_or_else(|_| given_top.to_owned());
        let top = fs::canonicalize(given_top);
        let lost = top.is_err();
        let top = top.unwrap_or_else(|_| base.clone());
        let (spelled, unseen) = (format!("{CRATE}/"), Outside::textless(String::new()));
        let (mut sources, mut stale, mut crated) = (BTreeSet::new(), None, false);
        let mut sourced = false;
        for path in listed {
            let at = root.join(&path);
            let homed = path.starts_with(&spelled);
            sourced |= homed;
            let listed = Path::new(&path);
            let (start, below) = match listed.strip_prefix(&base) {
                Ok(rest) => (listed.ancestors().nth(rest.components().count()), rest),
                Err(_) => (None, listed),
            };
            let start = start.unwrap_or(given_top);
            let walk = walked(start, below, &top, written);
            let asked = start.join(below);
            let inside = || walk.held || walk.overlong || placed(&top, &asked, &walk);
            if !homed && !topped(given_top, &asked) && !inside() {
                continue;
            }
            let refused = |outside: Outside| {
                let named = text!(given, ": the listed path ", path).to_string();
                Refusal::Outside(climbed(&path, outside).named(named))
            };
            let place = match reached(root, &at) {
                Ok(place) => Some(place),
                Err(outside) if homed => return Err(refused(outside)),
                Err(outside) => {
                    let hidden = outside.named(String::new()) == unseen;
                    if hidden && stale.is_none() {
                        stale = Some(path.clone());
                    }
                    None
                }
            };
            let status = fs::metadata(&at);
            let looped = |error: &io::Error| error.raw_os_error() == Some(libc::ELOOP);
            if homed && status.as_ref().is_err_and(looped) {
                return Err(refused(Outside::textless(path.clone())));
            }
            let status = status.ok().filter(fs::Metadata::is_file);
            let changed = status.and_then(|status| status.modified().ok());
            let moved = lost || walk.stale || changed.is_none_or(|changed| changed > written);
            if stale.is_none() && moved {
                stale = Some(path.clone());
            }
            let Some(place) = place else { continue };
            let below = place.strip_prefix(&home);
            if below.is_ok_and(|below| below.components().next().is_some()) {
                crated = true;
                sources.extend(place.to_str().map(str::to_owned));
            }
        }
        let sources = match stale {
            Some(stale) if crated || sourced => Sources::Stale(stale),
            None if crated => Sources::Listed(sources),
            _ => return Err(refuse(&format!("lists no source under {CRATE}"))),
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

/// `listed` returns the files of the record `text` in the order of its per-file rules, as
/// [`ruled`] reads them, for a record with a rule for the kernel crate's library.
///
/// # Errors
///
/// `listed` returns the error of [`ruled`], and an error if no output satisfies [`is_library`].
fn listed(text: &str) -> Result<Vec<String>, String> {
    let (outputs, files) = ruled(text)?;
    if !outputs.into_iter().any(is_library) {
        return Err(
            "holds no rule for libkestrike-<hex>.rlib, the output of a build of the kernel \
             crate's library"
                .to_owned(),
        );
    }
    Ok(files)
}

/// `ruled` returns the outputs of the record `text`, in the order of their rules, and its files
/// in the order of its per-file rules, with each
/// `\ ` as a space. `ruled` passes over an empty line, the line `#` and a line that starts with
/// `# `. A per-file rule is a line that holds no `: ` and ends in `:`, and the file's name is the
/// part before that `:`, with each space of it behind a backslash. A line that holds `: ` is an
/// output's rule: the output, which holds no `: `, then `: ` and the per-file names, as written,
/// joined by single spaces.
///
/// # Errors
///
/// `ruled` returns an error if a per-file rule has an empty name, if a line is of neither kind, or if
/// an output rule fails to match the required format.
pub(crate) fn ruled(text: &str) -> Result<(Vec<&str>, Vec<String>), String> {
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
    let mut outputs = Vec::new();
    for (at, line) in rules().filter(|(_, line)| line.contains(": ")) {
        let output = line.strip_suffix(&files);
        let output = output.filter(|output| !output.is_empty() && !output.contains(": "));
        outputs.push(output.ok_or_else(|| unruled(at))?);
    }
    let files = names.iter().map(|name| name.replace("\\ ", " ")).collect();
    Ok((outputs, files))
}

/// `topped` returns `true` if the lexical normal form of `at` lies under the lexical normal form
/// of `root`, by path components. A relative path stands under the working directory.
fn topped(root: &Path, at: &Path) -> bool {
    let form = |path: &Path| {
        let whole = std::path::absolute(path).ok()?.into_os_string().into_vec();
        Some(PathBuf::from(OsString::from_vec(normalize(&whole))))
    };
    form(root).is_some_and(|top| form(at).is_some_and(|at| at.starts_with(top)))
}

struct Walk {
    /// The listed path with each followed link replaced by the link's target, up to the entry
    /// at which [`walked`] stopped or to the path's end.
    spelled: PathBuf,
    /// The names behind `spelled`, set where [`walked`] stopped.
    rest: Option<PathBuf>,
    /// A link's own modification time is later than the record's or unreadable, and
    /// `fs::canonicalize` places the link's directory under `top`.
    held: bool,
    /// [`walked`] stopped where the kernel refused the status of `spelled` as a name too long
    /// and `spelled` holds at least [`LONGEST`] bytes: the walk's own spelling passes the
    /// kernel's path length limit, so the walk cannot decide where the path leads.
    /// [`Record::read`] inspects such a path, and its set `rest` makes the record stale.
    overlong: bool,
    /// `rest` is set, or a link's own modification time is later than the record's or
    /// unreadable.
    stale: bool,
}

/// `walked` joins the names of `listed` to `start` one at a time and reads the status of each
/// joined path without following its last name. The kernel resolves intermediate components,
/// including `..`, during each lookup. For a link, `walked` compares the link's own modification
/// time with `written`, the record's, and replaces the link's name with the names of its target,
/// so a relative target continues from the link's directory as spelled and an absolute target
/// from `/`. `walked` stops at an entry whose status the kernel refuses, at a link whose target
/// cannot be read and at the next link after following [`LINKS`] links. Replacing a link with
/// its target can lengthen `spelled`, and the expanded spelling can exceed the kernel's path
/// length limit even when the listed path fits. `walked` sets `Walk::overlong` where it stops at
/// a status the kernel refuses with `ENAMETOOLONG` for a spelling of at least [`LONGEST`] bytes.
/// For a shorter spelling, `walked` leaves `Walk::overlong` unset even if the kernel returns
/// `ENAMETOOLONG`; the length check measures the whole spelling.
fn walked(start: &Path, listed: &Path, top: &Path, written: SystemTime) -> Walk {
    let (mut spelled, mut listed) = (start.to_owned(), listed.iter());
    let mut targets: Vec<OsString> = Vec::new();
    let (mut links, mut held, mut stale) = (0, false, false);
    let mut overlong = false;
    loop {
        let name = targets.pop().map(Cow::Owned);
        let Some(name) = name.or_else(|| listed.next().map(Cow::Borrowed)) else {
            break;
        };
        spelled.push(&name);
        let target = match fs::symlink_metadata(&spelled) {
            Ok(status) if !status.is_symlink() => continue,
            Ok(status) => {
                if status.modified().map_or(true, |made| made > written) {
                    let directory = spelled.parent().map(fs::canonicalize);
                    held |=
                        directory.is_some_and(|place| place.is_ok_and(|at| at.starts_with(top)));
                    stale = true;
                }
                fs::read_link(&spelled).ok().filter(|_| links < LINKS)
            }
            Err(error) => {
                overlong = error.raw_os_error() == Some(libc::ENAMETOOLONG)
                    && spelled.as_os_str().len() >= LONGEST;
                None
            }
        };
        let Some(target) = target else {
            let behind = targets.iter().rev().map(OsString::as_os_str);
            return Walk {
                rest: Some(behind.chain(listed).collect()),
                spelled,
                held,
                overlong,
                stale: true,
            };
        };
        links += 1;
        spelled.pop();
        targets.extend(target.iter().rev().map(OsStr::to_owned));
    }
    Walk {
        spelled,
        rest: None,
        held,
        overlong,
        stale,
    }
}

/// `placed` returns whether `fs::canonicalize` places `asked`, the listed path as spelled from
/// the top, under `top`. When `fs::canonicalize` resolves `asked` outside `top`, `placed`
/// returns `false` immediately if `fs::metadata(asked)` succeeds. If metadata lookup fails, the
/// prefix checks determine the result: `fs::canonicalize` steps back over a `..` by the path's
/// text, so it resolves a path whose `..` stands behind a directory that cannot be searched,
/// where the kernel refuses the path's status. `placed` checks prefixes when
/// `fs::metadata(asked)` fails and `fs::canonicalize(asked)` either fails or resolves outside
/// `top`. If only canonicalization fails, `placed` returns `true` immediately. For the prefix
/// checks, `placed` takes the longest
/// prefix of `asked` that it places, and the longest prefix of `Walk::spelled` that it places,
/// starting at the directory of the entry where the walk stopped or at the whole path. It
/// returns `true` if either place lies under `top`, or if the lexical normal form of either
/// place joined with the names behind its prefix does. The joined names require lexical
/// handling because kernel resolution stops at the first unresolved component. `placed` skips
/// prefixes longer than `PATH_MAX` bytes. A walk that stopped where its own
/// spelling passes the path length limit names no entry the path leads to, so [`Record::read`]
/// inspects a path whose `Walk::overlong` is set whatever `placed` returns for it.
fn placed(top: &Path, asked: &Path, walk: &Walk) -> bool {
    let status = fs::metadata(asked).is_ok();
    match fs::canonicalize(asked) {
        Ok(place) if place.starts_with(top) => return true,
        Ok(_) if status => return false,
        Err(_) if status => return true,
        _ => {}
    }
    let under = |path: &Path, from: Option<&Path>, rest: &Path| {
        let prefixes = from.into_iter().flat_map(Path::ancestors);
        let mut placeable = prefixes.filter(|prefix| prefix.as_os_str().len() <= LONGEST);
        let place = placeable.find_map(|prefix| {
            let behind = path.strip_prefix(prefix).ok()?;
            Some((fs::canonicalize(prefix).ok()?, behind))
        });
        place.is_some_and(|(place, behind)| {
            place.starts_with(top) || topped(top, &place.join(behind).join(rest))
        })
    };
    let stop = match &walk.rest {
        Some(_) => walk.spelled.parent(),
        None => Some(walk.spelled.as_path()),
    };
    let rest = walk.rest.as_deref().unwrap_or(Path::new(""));
    under(asked, asked.parent(), Path::new("")) || under(&walk.spelled, stop, rest)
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
