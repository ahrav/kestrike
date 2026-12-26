//! An incomplete final row takes precedence over a malformed earlier row.

use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::ops::RangeInclusive;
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

pub(super) fn kib(digits: &str) -> Option<u64> {
    // A nonnegative c_long peak has at most 19 decimal digits.
    if !(1..=19).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn numbered(end: &str, kind: &str, numbers: RangeInclusive<i32>) -> bool {
    end.strip_prefix(kind).is_some_and(|digits| {
        digits
            .parse()
            .is_ok_and(|number: i32| numbers.contains(&number) && number.to_string() == digits)
    })
}

fn exited(end: &str) -> bool {
    numbered(end, "exit ", 0..=255)
}

fn ended(end: &str) -> bool {
    exited(end) || numbered(end, "signal ", 1..=libc::SIGRTMAX())
}

fn fields(line: &str) -> Option<(u64, &str, &str)> {
    let (binary, rest) = line.split_once('\t')?;
    let (end, digits) = rest.split_once('\t')?;
    let peak = kib(digits)?;
    ended(end).then_some((peak, binary, end))
}

fn both(line: &str) -> Option<(u64, Option<u64>, &str, &str)> {
    let (binary, rest) = line.split_once('\t')?;
    let (end, peaks) = rest.split_once('\t')?;
    let Some((tree, own)) = peaks.split_once('\t') else {
        let tree = kib(peaks)?;
        return ended(end).then_some((tree, None, binary, end));
    };
    let (tree, own) = (kib(tree)?, kib(own)?);
    (own <= tree && exited(end)).then_some((tree, Some(own), binary, end))
}

fn resident(kib: u64, bound: &Integer) -> (bool, Text) {
    let mib = Integer::from(kib.div_ceil(1024));
    let above = mib > *bound;
    let relation = if above { "above" } else { "within" };
    (above, text!(mib, " MiB resident, ", relation))
}

const ONE_PEAK: &str = " is not a file name, an end and a peak in KiB parted by tabs: ";
const TWO_PEAKS: &str = " is not a file name, an end and a tree's peak in KiB, alone or, where the end is exit N, \
                         ahead of an own peak at most as large, parted by tabs: ";

fn matching<'a, R>(
    data: &'a [u8],
    record: &OsStr,
    name: &OsStr,
    (row, shape): (impl Fn(&'a str) -> Option<R>, &str),
    binary: impl Fn(&R) -> &'a str,
    mut matched: impl FnMut(R),
) -> Result<regex::Regex, (u8, Text)> {
    let pattern = pattern::compile(name).map_err(|reason| (2, Text::from(reason)))?;
    let rows = str::from_utf8(data)
        .map_err(|e| (1, text!(record, " is not UTF-8 text: ", e.to_string())))?;
    let mut lines = rows.split('\n');
    if let Some(cut) = lines.next_back().filter(|s| !s.is_empty()) {
        let refusal = text!(
            record,
            " line ",
            lines.count() + 1,
            " ends with no newline, as a row cut short does: ",
            Text::from(cut).repr()
        );
        return Err((1, refusal));
    }
    let mut any = false;
    for (index, line) in lines.enumerate() {
        let Some(row) = row(line) else {
            let refusal = text!(record, " line ", index + 1, shape, Text::from(line).repr());
            return Err((1, refusal));
        };
        if pattern.is_match(binary(&row)) {
            any = true;
            matched(row);
        }
    }
    if !any {
        let refusal = text!(
            "no peak resident memory recorded for a test process named ",
            name,
            " in ",
            record
        );
        return Err((1, refusal));
    }
    Ok(pattern)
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
    let mut largest = None;
    let scanned = matching(
        data,
        record,
        name,
        (fields, ONE_PEAK),
        |row| row.1,
        |row| largest = largest.max(Some(row)),
    );
    if let Err(refusal) = scanned {
        return refusal;
    }
    let (kib, binary, end) = largest.expect("a passed scan holds a match");
    let (above, peak) = resident(kib, bound);
    (
        u8::from(above),
        text!(
            what.unwrap_or_else(|| OsStr::new("the library's test process")),
            " ",
            binary,
            " (",
            end,
            ") peaked at ",
            peak,
            " its bound of ",
            bound,
            " MiB"
        ),
    )
}

/// Both `own_verdict` and [`verdict`] return refusals from `matching` unchanged.
pub fn own_verdict(
    data: &[u8],
    record: &OsStr,
    name: &OsStr,
    bound: &Integer,
    tree_bound: &Integer,
) -> (u8, Text) {
    let (mut largest, mut missing, mut owned) = (None, None, None);
    let scanned = matching(
        data,
        record,
        name,
        (both, TWO_PEAKS),
        |row| row.2,
        |row| {
            largest = largest.max(Some(row));
            match row.1 {
                None => missing = missing.max(Some(row)),
                Some(own) => owned = owned.max(Some((own, row.0, row.2, row.3))),
            }
        },
    );
    if let Err(refusal) = scanned {
        return refusal;
    }
    let largest = largest.expect("a passed scan holds a match");
    if let Some((tree, _, binary, end)) = missing {
        let refusal = text!(
            "the library's test process ",
            binary,
            " (",
            end,
            ") has no own peak in its row beside the ",
            Integer::from(tree.div_ceil(1024)),
            " MiB resident of its tree's largest process; the runner records none for a process \
             that a signal ended or that ran no exit handler, or where it made or read no file \
             for the figure"
        );
        return (1, refusal);
    }
    let (peak, beside, binary, end) = owned.expect("each match holds an own peak");
    let (over, own) = resident(peak, bound);
    let (tree_over, tree) = resident(largest.0, tree_bound);
    let of = if largest == (beside, Some(peak), binary, end) {
        text!("its tree")
    } else if (largest.2, largest.3) == (binary, end) {
        text!(
            "the tree of another run of ",
            largest.2,
            " (",
            largest.3,
            ")"
        )
    } else {
        text!("the tree of ", largest.2, " (", largest.3, ")")
    };
    (
        u8::from(over || tree_over),
        text!(
            "the library's test process ",
            binary,
            " (",
            end,
            ") peaked at ",
            own,
            " its bound of ",
            bound,
            " MiB, and the largest process of ",
            of,
            " at ",
            tree,
            " that tree's bound of ",
            tree_bound,
            " MiB"
        ),
    )
}

pub fn unrun(data: &[u8], record: &OsStr, name: &OsStr, ran: &[&str]) -> Option<Text> {
    let (mut rows, mut failed) = (Vec::new(), None);
    let scanned = matching(
        data,
        record,
        name,
        (both, TWO_PEAKS),
        |row| row.2,
        |row| {
            rows.push(row.2);
            if row.3 != "exit 0" {
                failed.get_or_insert((row.2, row.3));
            }
        },
    );
    let pattern = match scanned {
        Ok(pattern) => pattern,
        Err((_, refusal)) => return Some(refusal),
    };
    if let Some((binary, end)) = failed {
        return Some(text!(
            record,
            " holds a row of ",
            binary,
            " (",
            end,
            "), which did not exit 0"
        ));
    }
    if let Some(row) = rows.iter().find(|row| !ran.contains(row)) {
        return Some(text!(
            record,
            " holds a row of ",
            *row,
            ", which no Running line of the run names"
        ));
    }
    let mut started = ran.iter().filter(|name| pattern.is_match(name));
    if let Some(name) = started.find(|name| !rows.contains(name)) {
        return Some(text!(
            record,
            " holds no row of ",
            *name,
            ", which a Running line of the run names"
        ));
    }
    let count = |names: &[&str], name: &str| names.iter().filter(|other| **other == name).count();
    rows.iter().find_map(|row| {
        let (held, named) = (count(&rows, row), count(ran, row));
        (held != named).then(|| {
            text!(
                record,
                " names ",
                *row,
                " in ",
                held,
                " rows, and the Running lines of the run name it ",
                named,
                " times"
            )
        })
    })
}

pub(super) fn record(path: &OsStr, limit: u64) -> Result<Vec<u8>, String> {
    let said = |error: &io::Error| strerror(error).to_string();
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| said(&e))?;
    let kind = file.metadata().map_err(|e| said(&e))?.file_type();
    if kind.is_dir() {
        return Err(said(&io::Error::from_raw_os_error(libc::EISDIR)));
    }
    if !kind.is_file() {
        return Err("it is no regular file".into());
    }
    let mut data = Vec::new();
    let read = (&file).take(limit.saturating_add(1)).read_to_end(&mut data);
    crate::fixtures::close(file)
        .and(read)
        .map_err(|e| said(&e))?;
    if u64::try_from(data.len()).is_ok_and(|read| read <= limit) {
        Ok(data)
    } else {
        Err(format!("it holds more than {limit} bytes"))
    }
}

fn judged(record: &OsStr, verdict: impl FnOnce(&[u8], &OsStr) -> (u8, Text)) -> Result<u8, String> {
    // SAFETY: F_GETFD queries a descriptor number, including an unoccupied slot.
    let stdout_error = (unsafe { libc::fcntl(libc::STDOUT_FILENO, libc::F_GETFD) } < 0)
        .then(io::Error::last_os_error);
    let path = paths::pure_bytes(record.as_bytes());
    let read = self::record(OsStr::from_bytes(&path), crate::verify_receipts::READ_LIMIT);
    let (code, mut line) = match read {
        Ok(bytes) => verdict(
            &bytes,
            OsStr::from_bytes(paths::parts_os(&path).1.last().copied().unwrap_or_default()),
        ),
        Err(reason) => (
            1,
            text!(
                "no peak resident memory recorded: ",
                reason.as_str(),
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

/// A closed stdout discards the line and preserves its verdict. A write failure on an open
/// stdout takes precedence over the verdict and returns 120.
pub(super) fn check(
    record: &OsStr,
    name: &OsStr,
    bound: &OsStr,
    what: Option<&OsString>,
) -> Result<u8, String> {
    let bound = args::integer(&Text::from_os(bound))?;
    judged(record, |data, record| {
        verdict(data, record, name, &bound, what.map(OsString::as_os_str))
    })
}

pub(super) fn own(
    record: &OsStr,
    name: &OsStr,
    bound: &OsStr,
    tree_bound: &OsStr,
) -> Result<u8, String> {
    let bound = args::integer(&Text::from_os(bound))?;
    let tree_bound = args::integer(&Text::from_os(tree_bound))?;
    judged(record, |data, record| {
        own_verdict(data, record, name, &bound, &tree_bound)
    })
}
