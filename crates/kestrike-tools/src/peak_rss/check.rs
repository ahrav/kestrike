//! An incomplete final row takes precedence over a malformed earlier row.

use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::{
    fd::AsFd,
    unix::{ffi::OsStrExt, fs::OpenOptionsExt},
};

use super::pattern;
use crate::{
    args,
    json::Integer,
    paths,
    plants::files::strerror,
    text::{Text, text},
};

fn fields(line: &str) -> Option<(u64, &str, &str)> {
    let (binary, rest) = line.split_once('\t')?;
    let (end, digits) = rest.split_once('\t')?;
    // A nonnegative c_long peak has at most 19 decimal digits.
    if !(1..=19).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((digits.parse().ok()?, binary, end))
}

/// `record` supplies a basename for diagnostics. NAME admits literal characters and positive
/// classes, each optionally followed by `?`, `*` or `+`. A refused NAME takes precedence (2).
/// Compilation uses an unrestricted size budget. Callers accepting an external pattern must
/// bound its size before compilation.
/// Every row must be valid. Among whole-name matches the greatest (peak KiB, basename, end)
/// decides: its peak rounded up to MiB at or below `bound` gives 0. Other judgments give 1.
/// An absent label means "the library's test process"; an empty label stays empty.
/// The caller supplies the line terminator.
pub fn verdict(
    data: &[u8],
    record: &OsStr,
    name: &OsStr,
    bound: &Integer,
    what: Option<&OsStr>,
) -> (u8, Text) {
    let pattern = match pattern::compile(name) {
        Ok(re) => re,
        Err(reason) => return (2, Text::from(reason)),
    };
    let rows = match str::from_utf8(data) {
        Ok(rows) => rows,
        Err(e) => return (1, text!(record, " is not UTF-8 text: ", e.to_string())),
    };
    let mut lines = rows.split('\n');
    if let Some(cut) = lines.next_back().filter(|s| !s.is_empty()) {
        return (
            1,
            text!(
                record,
                " line ",
                lines.count() + 1,
                " ends with no newline, as a row cut short does: ",
                Text::from(cut).repr()
            ),
        );
    }
    let mut largest = None;
    for (index, line) in lines.enumerate() {
        let Some(row) = fields(line) else {
            return (
                1,
                text!(
                    record,
                    " line ",
                    index + 1,
                    " is not a file name, an end and a peak in KiB parted by tabs: ",
                    Text::from(line).repr()
                ),
            );
        };
        if pattern.is_match(row.1) {
            largest = largest.max(Some(row));
        }
    }
    let Some((kib, binary, end)) = largest else {
        return (
            1,
            text!(
                "no peak resident memory recorded for a test process named ",
                name,
                " in ",
                record
            ),
        );
    };
    let mib = Integer::from(kib.div_ceil(1024));
    let above = mib > *bound;
    let relation = if above { "above" } else { "within" };
    (
        u8::from(above),
        text!(
            what.unwrap_or_else(|| OsStr::new("the library's test process")),
            " ",
            binary,
            " (",
            end,
            ") peaked at ",
            mib,
            " MiB resident, ",
            relation,
            " its bound of ",
            bound,
            " MiB"
        ),
    )
}

const RECORD_BYTES: u64 = 1 << 20;

fn record_bytes(path: &OsStr) -> io::Result<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    let status = file.metadata()?;
    if status.is_dir() {
        return Err(io::Error::from_raw_os_error(libc::EISDIR));
    }
    if !status.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut bytes = Vec::new();
    (&mut file).take(RECORD_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > RECORD_BYTES {
        return Err(io::Error::other(format!("over {RECORD_BYTES} bytes")));
    }
    Ok(bytes)
}

/// A closed stdout discards the line and preserves its verdict. A write failure on an open
/// stdout takes precedence over the verdict and returns 120.
pub(super) fn check(
    record: &OsStr,
    name: &OsStr,
    bound: &OsStr,
    what: Option<&OsString>,
) -> Result<u8, String> {
    let bound = args::integer(&Text::from_os(bound))?;
    // SAFETY: F_GETFD queries a descriptor number, including an unoccupied slot.
    let stdout_error = (unsafe { libc::fcntl(libc::STDOUT_FILENO, libc::F_GETFD) } < 0)
        .then(io::Error::last_os_error);
    let path = paths::pure_bytes(record.as_bytes());
    let (code, mut line) = match record_bytes(OsStr::from_bytes(&path)) {
        Ok(bytes) => verdict(
            &bytes,
            OsStr::from_bytes(paths::parts_os(&path).1.last().copied().unwrap_or_default()),
            name,
            &bound,
            what.map(OsString::as_os_str),
        ),
        Err(e) => (
            1,
            text!(
                "no peak resident memory recorded: ",
                strerror(&e),
                ": ",
                Text::from_os(OsStr::from_bytes(&path)).repr()
            ),
        ),
    };
    if let Some(error) = stdout_error {
        return Ok(if error.raw_os_error() == Some(libc::EBADF) {
            code
        } else {
            120
        });
    }
    line.push_str("\n");
    let bytes = line
        .to_os()
        .expect("verdict text consists of Unicode and escaped argument bytes");
    Ok(
        if crate::stream::Unbuffered(io::stdout().as_fd())
            .write_all(bytes.as_bytes())
            .is_err()
        {
            120
        } else {
            code
        },
    )
}
