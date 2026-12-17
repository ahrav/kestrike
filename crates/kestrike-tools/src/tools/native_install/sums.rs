//! `archives LIBDIR` prints the checksum line of each `LIBDIR/*.a`. `patches ROOT` prints the
//! SHA-256 of the concatenated checksum lines for `ROOT/patches/*.patch`, with each filename
//! rendered as `patches/<name>`.
//!
//! Both commands skip dot-prefixed names and sort selected names by byte value. Both commands
//! refuse on directory listing errors, invalid UTF-8 in a selected name, or failure to open a
//! selected entry as a regular file or read its contents.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::register::regular;
use crate::python::{hex, hexdigest};
use crate::tools::json_field::document::Stop;

fn selected(
    directory: &Path,
    suffix: &str,
    listing: io::Result<impl Iterator<Item = io::Result<OsString>>>,
) -> Result<Vec<String>, String> {
    let shown = directory.display();
    let unlisted = |error: io::Error| format!("{shown} cannot be listed: {error}");
    let mut names = Vec::new();
    for name in listing.map_err(unlisted)? {
        let name = name.map_err(unlisted)?;
        let bytes = name.as_bytes();
        if bytes.starts_with(b".") || !bytes.ends_with(suffix.as_bytes()) {
            continue;
        }
        let name = name.into_string().map_err(|name| {
            format!(
                "{shown} holds the entry `{}`, whose name is not UTF-8",
                name.as_bytes().escape_ascii()
            )
        })?;
        if name.contains('\r') {
            return Err(format!(
                "{shown} holds the entry `{}`, whose name holds a carriage return",
                name.escape_default()
            ));
        }
        names.push(name);
    }
    names.sort_unstable();
    Ok(names)
}

fn names(directory: &Path, suffix: &str) -> Result<Vec<String>, String> {
    let listing = fs::read_dir(directory);
    let named = |entries: fs::ReadDir| entries.map(|entry| entry.map(|entry| entry.file_name()));
    selected(directory, suffix, listing.map(named))
}

/// The digest covers exactly the bytes `sink` accepts, including on short writes.
struct Hashed<W> {
    hasher: Sha256,
    sink: W,
}

impl<W: Write> Write for Hashed<W> {
    fn write(&mut self, block: &[u8]) -> io::Result<usize> {
        let copied = |error: io::Error| {
            io::Error::new(error.kind(), format!("writing its copy failed: {error}"))
        };
        let taken = self.sink.write(block).map_err(copied)?;
        self.hasher.update(&block[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.sink.flush()
    }
}

fn hashed(file: &Path, sink: impl Write) -> Result<String, String> {
    let mut writer = Hashed {
        hasher: Sha256::new(),
        sink,
    };
    regular(file)
        .and_then(|mut opened| io::copy(&mut opened, &mut writer))
        .map_err(|error| format!("{} cannot be hashed: {error}", file.display()))?;
    Ok(hex(&writer.hasher.finalize()))
}

/// When `name` contains a backslash or line feed, `line` prefixes the checksum line with a
/// backslash and escapes those characters as `\\` and `\n`, respectively.
pub(super) fn line(digest: &str, name: &str) -> String {
    if !name.contains(['\\', '\n']) {
        return format!("{digest}  {name}\n");
    }
    let escaped = name.replace('\\', "\\\\").replace('\n', "\\n");
    format!("\\{digest}  {escaped}\n")
}

/// `sink(name)` supplies the writer for that patch's hashed bytes. The digest is the SHA-256 of
/// the patches' lines in the byte order of their names.
pub(super) fn patch_set<W: Write>(
    root: &Path,
    mut sink: impl FnMut(&str) -> Result<W, String>,
) -> Result<(Vec<String>, String), String> {
    let directory = root.join("patches");
    let names = names(&directory, ".patch")?;
    let mut lines = String::new();
    for name in &names {
        let digest = hashed(&directory.join(name), sink(name)?)?;
        lines.push_str(&line(&digest, &format!("patches/{name}")));
    }
    Ok((names, hexdigest(lines.as_bytes())))
}

pub fn patches(root: &OsStr) -> Result<String, Stop> {
    let (_, digest) = patch_set(Path::new(root), |_| Ok(io::sink())).map_err(Stop::refused)?;
    Ok(format!("{digest}\n"))
}

pub fn archives(libdir: &OsStr) -> Result<String, Stop> {
    let libdir = Path::new(libdir);
    let mut lines = String::new();
    for name in names(libdir, ".a").map_err(Stop::refused)? {
        let digest = hashed(&libdir.join(&name), io::sink()).map_err(Stop::refused)?;
        lines.push_str(&line(&digest, &name));
    }
    Ok(lines)
}

#[cfg(test)]
#[path = "sums_tests.rs"]
mod tests;
