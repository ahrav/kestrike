//! `arm-part FILE` decodes an Arm main ID register in the text form Linux gives `MIDR_EL1` in
//! sysfs: `0x`, 1 to 16 hexadecimal digits and at most one line feed. Bits 31:24 of the value
//! are the implementer and bits 15:4 the part.
//!
//! `arm-part` treats FILE as absent, and prints nothing, when both `open` and `symlink_metadata`
//! fail with `ENOENT` or `ENOTDIR`. Every other failed lookup, open or read is a refusal.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::tools::json_field::document::Stop;

/// The byte length of the longest register text: `0x`, 16 digits and a line feed.
const LONGEST: u64 = 19;

/// `decoded` returns `(implementer, part)` for valid MIDR text.
pub fn decoded(text: &[u8]) -> Option<(u64, u64)> {
    let text = text.strip_suffix(b"\n").unwrap_or(text);
    let digits = text.strip_prefix(b"0x")?;
    if !(1..=16).contains(&digits.len()) || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let value = u64::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
    Some((value >> 24 & 0xff, value >> 4 & 0xfff))
}

fn absent(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR))
}

/// `regular` reads the file type from the descriptor it returns, so an entry that replaces
/// `file` behind the open leaves the checked object as the one the caller reads.
pub(super) fn regular(file: &Path) -> io::Result<File> {
    // With `O_NONBLOCK` the open of a FIFO returns without a writer.
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(file)?;
    if !opened.metadata()?.is_file() {
        return Err(io::Error::other("the entry is no regular file"));
    }
    Ok(opened)
}

/// `head` returns up to `LONGEST + 1` bytes from `open(file)`, and `None` where `file` is
/// absent. The byte past [`LONGEST`] makes a longer text fail [`decoded`]. A failed read returns
/// its error even after a partial read.
fn head<R: Read>(
    file: &Path,
    open: impl FnOnce(&Path) -> io::Result<R>,
) -> io::Result<Option<Vec<u8>>> {
    let opened = match open(file) {
        Ok(opened) => opened,
        Err(error) if absent(&error) => {
            // The open of a link whose target is missing fails with `ENOENT`, and
            // `symlink_metadata` finds the link.
            return match fs::symlink_metadata(file) {
                Err(lookup) if absent(&lookup) => Ok(None),
                Err(lookup) => Err(lookup),
                Ok(_) => Err(error),
            };
        }
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    opened.take(LONGEST + 1).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

/// `arm_part` formats `(implementer, part)` as two space-separated `0x`-prefixed lowercase
/// hexadecimal fields with two and three digits respectively, followed by a line feed. It
/// returns the empty text where FILE is absent.
///
/// # Errors
///
/// `arm_part` refuses every read or metadata error on an opened file, each lookup and open
/// error outside the absence case of [`head`], an entry that is no regular file, and a text for
/// which [`decoded`] returns `None`. The last refusal shows the bytes read, `LONGEST + 1` at
/// most.
pub fn arm_part(file: &OsStr) -> Result<String, Stop> {
    part_by(file, regular)
}

fn part_by<R: Read>(
    file: &OsStr,
    open: impl FnOnce(&Path) -> io::Result<R>,
) -> Result<String, Stop> {
    let shown = Path::new(file).display();
    let text = head(Path::new(file), open)
        .map_err(|error| Stop::refused(format!("reading {shown} failed: {error}")))?;
    let Some(text) = text else {
        return Ok(String::new());
    };
    let (implementer, part) = decoded(&text).ok_or_else(|| {
        Stop::refused(format!(
            "{shown} reads `{}`, not `0x` followed by 1 to 16 hexadecimal digits",
            text.escape_ascii()
        ))
    })?;
    Ok(format!("{implementer:#04x} {part:#05x}\n"))
}

#[cfg(test)]
#[path = "register_tests.rs"]
mod tests;
