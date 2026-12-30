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
//!
//! `target-line RECORD [RECORD ...]` prints the target line of each RECORD, one a line in their
//! order: the record's first line that opens with `Target: `, and an empty line for a record
//! that holds none. The build of `spdk-sys` reads a record only where that line is words of the
//! bytes a word of the reader holds, parted by single spaces (`spaced` of
//! `crates/spdk-sys/native/select.rs`), and it refuses every record for one that holds another
//! line. The word holds each record's stored bytes to the same form and refuses a record outside
//! it by its path, so `crates/spdk-sys/native/install.sh record` and `scripts/rust-lane.sh`,
//! which take a target line from this word, read none that the build refuses.
//!
//! `header-digest RECORD` prints the header digest of the install record at RECORD: the value
//! of its first line that opens with `Header digest: `, as the build of `spdk-sys` takes it,
//! held to 64 lowercase hexadecimal digits, the form of the digest the build compares it with.
//! It reads the record's stored bytes and refuses a record with no such line and a value of
//! another form by the record's path, so `crates/spdk-sys/native/install.sh record`, which
//! compares the value with its install's digest, compares the bytes the build reads.
//!
//! The build decodes a whole record as UTF-8 ahead of any of its lines (`recorded` of
//! `crates/spdk-sys/native/select.rs`) and reads no record where one is no UTF-8. `target-line`
//! and `header-digest` therefore refuse a record that holds a byte sequence that is no UTF-8,
//! in any of its lines, by the record's path. `named-output` and `unnamed-outputs` read a
//! record's bytes as they stand.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::reader::word_byte;
use crate::tools::json_field::document::Stop;
use crate::verify_receipts::{Link, open_nowait};

const OUTPUT: &[u8] = b"Output: ";

const TARGET: &[u8] = b"Target: ";

const DIGEST: &[u8] = b"Header digest: ";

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
    name.len() == 16 && name.iter().all(digit)
}

fn digit(byte: &u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(byte)
}

/// The lines of a record: the bytes between its line feeds, each without the carriage return
/// that ends it ahead of its line feed, and the bytes behind the last line feed as they stand.
fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut pieces = bytes.split(|byte| *byte == b'\n');
    // The last piece ends at EOF, so a carriage return at its end stands ahead of no line feed.
    let last = pieces.next_back();
    let ended = pieces.map(|line| line.strip_suffix(b"\r").unwrap_or(line));
    ended.chain(last)
}

/// `named` requires exactly one `Output: ` line with a 16-digit lowercase hexadecimal value. A
/// carriage return anywhere in `bytes` must immediately precede a line feed.
pub(super) fn named(bytes: &[u8]) -> Option<&str> {
    let mut values = Vec::new();
    for line in lines(bytes) {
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

/// The bytes of the install record at `record`, or the refusal of an entry that [`read`] does
/// not read.
fn stored(record: &Path) -> Result<Vec<u8>, Stop> {
    let shown = record.display();
    read(record).map_err(|refused| match refused {
        Refused::Irregular => Stop::refused(format!("{shown} is no regular file")),
        Refused::Unread(error) => Stop::refused(format!("reading {shown} failed: {error}")),
    })
}

/// The bytes of the install record at `record` where they are UTF-8, as the build of `spdk-sys`
/// decodes a whole record ahead of any of its lines.
///
/// # Errors
///
/// The refusal of [`stored`], and of a record that is no UTF-8, by the record's path and the
/// offset of the first byte that is none.
fn decoded(record: &Path) -> Result<Vec<u8>, Stop> {
    let bytes = stored(record)?;
    match std::str::from_utf8(&bytes) {
        Ok(_) => Ok(bytes),
        Err(error) => Err(Stop::refused(format!(
            "{} is no UTF-8 at byte {}, and the build of spdk-sys reads no install record that \
             is none",
            record.display(),
            error.valid_up_to()
        ))),
    }
}

pub fn named_output(record: &OsStr) -> Result<String, Stop> {
    let record = Path::new(record);
    let shown = record.display();
    let bytes = stored(record)?;
    match named(&bytes) {
        Some(name) => Ok(format!("{name}\n")),
        None => Err(Stop::refused(format!(
            "{shown} is no install record: {RULE}"
        ))),
    }
}

/// `target_lines` returns the lines of the word `target-line`: the target line of each of
/// `records`, in their order, each ended by a line feed.
///
/// # Errors
///
/// The refusal of the first record that [`decoded`] does not give, and of the first whose target
/// line is other than words of the reader's word bytes parted by single spaces, by the
/// record's path and the line, its bytes escaped.
pub fn target_lines(records: &[OsString]) -> Result<String, Stop> {
    let mut printed = String::new();
    for record in records {
        let record = Path::new(record);
        let bytes = decoded(record)?;
        let found = lines(&bytes).find(|line| line.starts_with(TARGET));
        let target = found.unwrap_or_default();
        let word = |word: &[u8]| !word.is_empty() && word.iter().all(|byte| word_byte(*byte));
        if found.is_some() && !target.split(|byte| *byte == b' ').all(word) {
            return Err(Stop::refused(format!(
                "{} holds the target line `{}`, which is other than words of the bytes 0x21 to \
                 0x7e without the backslash, parted by single spaces",
                record.display(),
                target.escape_ascii()
            )));
        }
        printed.push_str(&String::from_utf8_lossy(target));
        printed.push('\n');
    }
    Ok(printed)
}

/// `header_digest` returns the line of the word `header-digest`: the header digest of the
/// install record at `record`, ended by a line feed.
///
/// # Errors
///
/// The refusal of a record that [`decoded`] does not give, of one that holds no line that opens
/// with `Header digest: `, and of one whose first such line holds another value than 64
/// lowercase hexadecimal digits, by the record's path and the value, its bytes escaped.
pub fn header_digest(record: &OsStr) -> Result<String, Stop> {
    let record = Path::new(record);
    let shown = record.display();
    let bytes = decoded(record)?;
    let Some(value) = lines(&bytes).find_map(|line| line.strip_prefix(DIGEST)) else {
        return Err(Stop::refused(format!(
            "{shown} holds no `Header digest: ` line"
        )));
    };
    if value.len() != 64 || !value.iter().all(digit) {
        return Err(Stop::refused(format!(
            "{shown} holds the header digest `{}`, which is other than 64 lowercase hexadecimal \
             digits",
            value.escape_ascii()
        )));
    }
    Ok(format!("{}\n", String::from_utf8_lossy(value)))
}

#[cfg(test)]
#[path = "outputs_tests.rs"]
mod tests;
