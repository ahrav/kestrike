//! `unnamed-outputs GENERATED RECORD` prints the name of each directory under
//! `GENERATED/outputs` that the install records under `GENERATED/installs` leave unnamed, in
//! byte order.
//!
//! `unnamed-outputs` prints names only when the tree has this form:
//!
//! - GENERATED, `GENERATED/installs` and `GENERATED/outputs` are directories on one device and
//!   one mount, which [`tree`] checks.
//! - Every entry in `installs`, including each dot-prefixed entry, is an install record: a
//!   regular file that holds exactly one `Output: ` line with a 16-digit lowercase hexadecimal
//!   value, and in which every carriage return immediately precedes a line feed. RECORD is one
//!   of the entries.
//! - Every entry in `outputs` is a directory on the device and mount of `outputs`, named by 16
//!   lowercase hexadecimal digits. Each of its entries is a regular file named `bindings.rs`,
//!   `layout.inc` or `layout_table.rs`.
//! - Each directory that a record names stands in `outputs` and holds all three files.
//!
//! For a tree of any other form, or a failed listing or read, `unnamed-outputs` returns a
//! refusal that names the entry.
//!
//! `named-output RECORD` prints the output name of the install record at RECORD, or returns a
//! refusal.
//!
//! `tree GENERATED` prints nothing for a GENERATED of that form, or returns a refusal that names
//! the entry.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::prefix::entry;
use crate::tools::json_field::document::Stop;

const OUTPUT: &[u8] = b"Output: ";

const FILES: [&str; 3] = ["bindings.rs", "layout.inc", "layout_table.rs"];

const STAYS: &str = ", so every output stays";

const RULE: &str = "a record holds one `Output: ` line of 16 lowercase hexadecimal digits and a \
                    carriage return only before a line feed";

#[derive(Debug)]
pub(super) enum Refused {
    Irregular,
    Unread(io::Error),
}

fn digits(name: &[u8]) -> bool {
    let digit = |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte);
    name.len() == 16 && name.iter().all(digit)
}

/// `named` requires exactly one `Output: ` line with a 16-digit lowercase hexadecimal value. A
/// carriage return anywhere in `bytes` must immediately precede a line feed.
pub(super) fn named(bytes: &[u8]) -> Option<&str> {
    let mut lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
    // The last piece ends at EOF, so a trailing carriage return there fails validation.
    let last = lines.pop()?;
    let ended = lines
        .into_iter()
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line));
    let mut values = Vec::new();
    for line in ended.chain([last]) {
        if line.contains(&b'\r') {
            return None;
        }
        values.extend(line.strip_prefix(OUTPUT));
    }
    let [value] = values[..] else {
        return None;
    };
    if !digits(value) {
        return None;
    }
    std::str::from_utf8(value).ok()
}

/// `read` returns the bytes of the regular file at `entry`. `O_NOFOLLOW` makes opening a
/// symbolic-link entry fail with `ELOOP`, which `read` reports as [`Refused::Irregular`].
/// `O_NONBLOCK` makes opening a FIFO return without a writer.
pub(super) fn read(entry: &Path) -> Result<Vec<u8>, Refused> {
    let mut opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(entry)
        .map_err(|error| match error.raw_os_error() {
            Some(libc::ELOOP) => Refused::Irregular,
            _ => Refused::Unread(error),
        })?;
    if !opened.metadata().map_err(Refused::Unread)?.is_file() {
        return Err(Refused::Irregular);
    }
    let mut bytes = Vec::new();
    opened.read_to_end(&mut bytes).map_err(Refused::Unread)?;
    Ok(bytes)
}

fn unlisted(directory: &Path, stays: &str) -> impl Fn(io::Error) -> String {
    move |error| format!("{} cannot be listed{stays}: {error}", directory.display())
}

type Mounted<'a> = &'a dyn Fn(&Path) -> io::Result<Option<u64>>;

fn mounted(path: &Path) -> io::Result<Option<u64>> {
    Ok(entry(path)?.mount)
}

fn placed(path: &Path, kind: &Metadata, mounted: Mounted) -> io::Result<(u64, u64)> {
    match mounted(path)? {
        Some(mount) => Ok((kind.dev(), mount)),
        None => Err(io::Error::other("the kernel's statx reports no mount ID")),
    }
}

pub(super) fn tree(generated: &Path, stays: &str) -> Result<(), String> {
    tree_by(generated, stays, &mounted)
}

fn tree_by(generated: &Path, stays: &str, mounted: Mounted) -> Result<(), String> {
    let mut root = None;
    for directory in [
        generated.to_path_buf(),
        generated.join("installs"),
        generated.join("outputs"),
    ] {
        let unlisted = unlisted(&directory, stays);
        let kind = fs::symlink_metadata(&directory).map_err(&unlisted)?;
        if !kind.is_dir() {
            return Err(format!("{} is no directory{stays}", directory.display()));
        }
        let place = placed(&directory, &kind, mounted).map_err(&unlisted)?;
        if *root.get_or_insert(place) != place {
            return Err(format!(
                "{} stands on another mount than {}{stays}",
                directory.display(),
                generated.display()
            ));
        }
    }
    Ok(())
}

fn entries(directory: &Path) -> io::Result<impl Iterator<Item = io::Result<PathBuf>>> {
    Ok(fs::read_dir(directory)?.map(|entry| entry.map(|entry| entry.path())))
}

/// `recorded` maps each output name in `installs` to one record that names it.
///
/// # Errors
///
/// `recorded` returns a sentence naming the first entry it refuses, or `installs` when the
/// listing fails or lacks `record`.
pub(super) fn recorded(
    installs: &Path,
    record: &Path,
) -> Result<BTreeMap<String, PathBuf>, String> {
    recorded_in(installs, record, entries(installs))
}

fn recorded_in(
    installs: &Path,
    record: &Path,
    listing: io::Result<impl Iterator<Item = io::Result<PathBuf>>>,
) -> Result<BTreeMap<String, PathBuf>, String> {
    let unlisted = unlisted(installs, STAYS);
    let mut names = BTreeMap::new();
    let mut found = false;
    for entry in listing.map_err(&unlisted)? {
        let entry = entry.map_err(&unlisted)?;
        let shown = entry.display();
        let bytes = read(&entry).map_err(|refused| match refused {
            Refused::Irregular => {
                format!("the install record {shown} is no regular file{STAYS}")
            }
            Refused::Unread(error) => {
                format!("reading the install record {shown} failed{STAYS}: {error}")
            }
        })?;
        let name = named(&bytes)
            .ok_or_else(|| format!("the install record {shown} names no output{STAYS}: {RULE}"))?;
        found |= entry == record;
        names.insert(name.to_owned(), entry);
    }
    if !found {
        return Err(format!(
            "{} lists no install record {}{STAYS}",
            installs.display(),
            record.display()
        ));
    }
    Ok(names)
}

fn other_entries(output: &Path) -> String {
    format!(
        "the output {} holds other entries than the regular files {}{STAYS}",
        output.display(),
        FILES.join(", ")
    )
}

/// # Errors
///
/// `standing` returns a sentence naming the first entry of `outputs` that breaks the module's
/// form, or the directory whose listing fails.
pub(super) fn standing(outputs: &Path) -> Result<BTreeMap<String, bool>, String> {
    standing_by(outputs, &mounted)
}

fn standing_by(outputs: &Path, mounted: Mounted) -> Result<BTreeMap<String, bool>, String> {
    let place = fs::symlink_metadata(outputs)
        .and_then(|kind| placed(outputs, &kind, mounted))
        .map_err(unlisted(outputs, STAYS))?;
    let mut names = BTreeMap::new();
    for entry in entries(outputs).map_err(unlisted(outputs, STAYS))? {
        let entry = entry.map_err(unlisted(outputs, STAYS))?;
        let shown = entry.display();
        let unread =
            |error: io::Error| format!("reading the output {shown} failed{STAYS}: {error}");
        let name = entry.file_name().unwrap_or_default().as_bytes();
        let kind = fs::symlink_metadata(&entry).map_err(unread)?;
        let placed = placed(&entry, &kind, mounted).map_err(unread)?;
        if !digits(name) || !kind.is_dir() || placed != place {
            return Err(format!(
                "the entry {shown} is no output{STAYS}: an output is a directory of the mount \
                 of {}, named by 16 lowercase hexadecimal digits",
                outputs.display()
            ));
        }
        let mut files = 0;
        for file in entries(&entry).map_err(unlisted(&entry, STAYS))? {
            let file = file.map_err(unlisted(&entry, STAYS))?;
            let regular = fs::symlink_metadata(&file).map_err(unread)?.is_file();
            let listed = file.file_name().and_then(OsStr::to_str);
            if !regular || !listed.is_some_and(|name| FILES.contains(&name)) {
                return Err(other_entries(&entry));
            }
            files += 1;
        }
        let whole = files == FILES.len();
        names.extend(
            std::str::from_utf8(name)
                .ok()
                .map(|name| (name.to_owned(), whole)),
        );
    }
    Ok(names)
}

pub(super) fn unnamed(generated: &Path, record: &Path) -> Result<BTreeSet<String>, String> {
    tree(generated, STAYS)?;
    let (installs, outputs) = (generated.join("installs"), generated.join("outputs"));
    let recorded = recorded(&installs, record)?;
    let mut standing = standing(&outputs)?;
    for (name, record) in recorded {
        match standing.remove(&name) {
            Some(true) => {}
            Some(false) => return Err(other_entries(&outputs.join(name))),
            None => {
                return Err(format!(
                    "the install record {} names the output {name}, which {} lacks{STAYS}",
                    record.display(),
                    outputs.display()
                ));
            }
        }
    }
    Ok(standing.into_keys().collect())
}

/// # Errors
///
/// `unnamed_outputs` refuses with the sentence of [`unnamed`] at exit 1.
pub fn unnamed_outputs(generated: &OsStr, record: &OsStr) -> Result<String, Stop> {
    let names = unnamed(Path::new(generated), Path::new(record)).map_err(Stop::refused)?;
    Ok(names.into_iter().map(|name| name + "\n").collect())
}

pub fn tree_word(generated: &OsStr) -> Result<String, Stop> {
    tree(Path::new(generated), "")
        .map(|()| String::new())
        .map_err(Stop::refused)
}

pub fn named_output(record: &OsStr) -> Result<String, Stop> {
    let record = Path::new(record);
    let shown = record.display();
    let bytes = read(record).map_err(|refused| match refused {
        Refused::Irregular => Stop::refused(format!("{shown} is no regular file")),
        Refused::Unread(error) => Stop::refused(format!("reading {shown} failed: {error}")),
    })?;
    match named(&bytes) {
        Some(name) => Ok(format!("{name}\n")),
        None => Err(Stop::refused(format!(
            "{shown} is no install record: {RULE}"
        ))),
    }
}

#[cfg(test)]
#[path = "outputs_tests.rs"]
mod tests;
