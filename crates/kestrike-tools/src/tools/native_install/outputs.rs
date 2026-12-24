//! `unnamed-outputs GENERATED RECORD` prints the name of each directory under
//! `GENERATED/outputs` that the install records under `GENERATED/installs` leave unnamed, in
//! byte order.
//!
//! `unnamed-outputs` prints names only when the tree has this form:
//!
//! - `GENERATED/installs` and `GENERATED/outputs` are directories.
//! - Every entry in `installs`, including each dot-prefixed entry, is an install record: a
//!   regular file that holds exactly one `Output: ` line with a 16-digit lowercase hexadecimal
//!   value, and in which every carriage return immediately precedes a line feed. RECORD is one
//!   of the entries.
//! - Every entry in `outputs` is a directory on the device of `outputs`, named by 16 lowercase
//!   hexadecimal digits, whose entries are the regular files `bindings.rs`, `layout.inc` and
//!   `layout_table.rs`.
//! - `outputs` holds each directory that a record names.
//!
//! For a tree of any other form, or a failed listing or read, `unnamed-outputs` returns a
//! refusal that names the entry.
//!
//! `named-output RECORD` prints the output name of the install record at RECORD, or returns a
//! refusal.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::tools::json_field::document::Stop;
use crate::verify_receipts::{Link, open_nowait};

const OUTPUT: &[u8] = b"Output: ";

const FILES: [&str; 3] = ["bindings.rs", "layout.inc", "layout_table.rs"];

const STAYS: &str = "so every output stays";

const RULE: &str = "a record holds one `Output: ` line of 16 lowercase hexadecimal digits and a \
                    carriage return only before a line feed";

/// [`read`] refuses install records larger than 1 MiB.
const RECORD_BYTES: usize = 1 << 20;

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
    let opened = open_nowait(entry, Link::Refused).map_err(|error| match error.raw_os_error() {
        Some(libc::ELOOP) => Refused::Irregular,
        _ => Refused::Unread(error),
    })?;
    if !opened.metadata().map_err(Refused::Unread)?.is_file() {
        return Err(Refused::Irregular);
    }
    capped(opened).map_err(Refused::Unread)
}

fn capped(source: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source
        .take(RECORD_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > RECORD_BYTES {
        return Err(io::Error::other(format!(
            "it holds more than {RECORD_BYTES} bytes"
        )));
    }
    Ok(bytes)
}

fn unlisted(directory: &Path) -> impl Fn(io::Error) -> String {
    move |error| format!("{} cannot be listed, {STAYS}: {error}", directory.display())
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
    let mut names = BTreeMap::new();
    let mut found = false;
    for entry in fs::read_dir(installs).map_err(unlisted(installs))? {
        let entry = entry.map_err(unlisted(installs))?.path();
        let shown = entry.display();
        let bytes = read(&entry).map_err(|refused| match refused {
            Refused::Irregular => {
                format!("the install record {shown} is no regular file, {STAYS}")
            }
            Refused::Unread(error) => {
                format!("reading the install record {shown} failed, {STAYS}: {error}")
            }
        })?;
        let name = named(&bytes).ok_or_else(|| {
            format!("the install record {shown} names no output, {STAYS}: {RULE}")
        })?;
        found |= entry == record;
        names.insert(name.to_owned(), entry);
    }
    if !found {
        return Err(format!(
            "{} lists no install record {}, {STAYS}",
            installs.display(),
            record.display()
        ));
    }
    Ok(names)
}

/// # Errors
///
/// `standing` returns a sentence naming the first entry of `outputs` that breaks the module's
/// form, or the directory whose listing fails.
pub(super) fn standing(outputs: &Path) -> Result<BTreeSet<String>, String> {
    let device = fs::metadata(outputs).map_err(unlisted(outputs))?.dev();
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(outputs).map_err(unlisted(outputs))? {
        let entry = entry.map_err(unlisted(outputs))?.path();
        let shown = entry.display();
        let unread =
            |error: io::Error| format!("reading the output {shown} failed, {STAYS}: {error}");
        let name = entry.file_name().unwrap_or_default().as_bytes();
        let kind = fs::symlink_metadata(&entry).map_err(unread)?;
        if !digits(name) || !kind.is_dir() || kind.dev() != device {
            return Err(format!(
                "the entry {shown} is no output, {STAYS}: an output is a directory of the file \
                 system of {}, named by 16 lowercase hexadecimal digits",
                outputs.display()
            ));
        }
        let mut files = Vec::new();
        for file in fs::read_dir(&entry).map_err(unlisted(&entry))? {
            let file = file.map_err(unlisted(&entry))?;
            let regular = fs::symlink_metadata(file.path()).map_err(unread)?.is_file();
            files.push(file.file_name().into_string().ok().filter(|_| regular));
        }
        files.sort_unstable();
        if !files.iter().map(Option::as_deref).eq(FILES.map(Some)) {
            return Err(format!(
                "the output {shown} holds other entries than the regular files {}, {STAYS}",
                FILES.join(", ")
            ));
        }
        names.extend(std::str::from_utf8(name).ok().map(str::to_owned));
    }
    Ok(names)
}

/// # Errors
///
/// `unnamed` returns the sentence of [`recorded`] or of [`standing`], or a sentence naming a
/// record whose output `GENERATED/outputs` lacks.
pub(super) fn unnamed(generated: &Path, record: &Path) -> Result<BTreeSet<String>, String> {
    let (installs, outputs) = (generated.join("installs"), generated.join("outputs"));
    for directory in [&installs, &outputs] {
        let kind = fs::symlink_metadata(directory).map_err(unlisted(directory))?;
        if !kind.is_dir() {
            return Err(format!("{} is no directory, {STAYS}", directory.display()));
        }
    }
    let recorded = recorded(&installs, record)?;
    let mut standing = standing(&outputs)?;
    for (name, record) in recorded {
        if !standing.remove(&name) {
            return Err(format!(
                "the install record {} names the output {name}, which {} lacks, {STAYS}",
                record.display(),
                outputs.display()
            ));
        }
    }
    Ok(standing)
}

/// # Errors
///
/// `unnamed_outputs` refuses with the sentence of [`unnamed`] at exit 1.
pub fn unnamed_outputs(generated: &OsStr, record: &OsStr) -> Result<String, Stop> {
    let names = unnamed(Path::new(generated), Path::new(record)).map_err(Stop::refused)?;
    Ok(names.into_iter().map(|name| name + "\n").collect())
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
