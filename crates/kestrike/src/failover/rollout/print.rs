//! A build's print: the text in which a program states the build it runs and the [`FormatSet`] that build
//! declares, and the two readers of that text.
//!
//! [`text`] writes one build line and one family row for each [`Family`] in [`Family::ALL`] order, each line
//! ended by a line feed:
//!
//! ```text
//! build=<the executable's SHA-256 as 64 lowercase hexadecimal digits, or the word unread>
//! family=<the family's name> reads=<low>-<high> writes=<low>-<high>
//! ```
//!
//! A family's name is its variant's name, and each bound is a decimal number with no sign and no leading zero.
//!
//! EXACT-LINES: both readers take a line only in the bytes [`build_line`] or [`row`] writes for the value they
//! read from it, so a line that differs from those bytes in a space, a sign, a leading zero or the case of a
//! letter of a keyword or of the digest is no line of a print. The last line's line feed may be absent.
//! [`read`] takes a row only under the name of a family of [`Family::ALL`], letter for letter. [`entries`]
//! takes a row under any name of one or more ASCII letters and digits, and a name in another case is another
//! family to it.
//!
//! [`read`] takes one build's own print back into the [`FormatSet`] it states, through [`FormatSet::new`], and
//! refuses every other text than [`text`] writes, the absent last line feed apart. [`entries`] takes a file of
//! prints, none, one or several, for a comparison row by row: it knows no family and judges no set, so an entry
//! may lack a family or hold one beyond [`Family::ALL`].
//!
//! [`report`] writes the running build's print, and [`word`] is the word `build` of each program that has it.
//! The digest of that print is the SHA-256 of the file the kernel names as the process's executable, the link
//! `/proc/self/exe`: on a host whose `/proc` does not show the kernel's process files, the print states the
//! digest of whatever file stands at that path, or `build=unread`.

use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;

use super::formats::{Family, FormatRefusal, FormatSet, Versions};
use crate::failover::report::BuildIdentity;

/// The word a build line holds in the digest's place where the executable could not be read.
const UNREAD: &str = "unread";

/// The build line of `digest`, with no line feed: `build=` and the digest's 64 lowercase hexadecimal digits, or
/// `build=unread` for none.
pub fn build_line(digest: Option<&[u8; 32]>) -> String {
    let mut line = String::from("build=");
    match digest {
        Some(digest) => {
            for byte in digest {
                line.push_str(&format!("{byte:02x}"));
            }
        }
        None => line.push_str(UNREAD),
    }
    line
}

/// The family row of `family` with `versions`, with no line feed. The caller gives the family's name, which is
/// written as given and not checked.
pub fn row(family: &str, versions: Versions) -> String {
    let Versions { reads, writes } = versions;
    format!(
        "family={family} reads={}-{} writes={}-{}",
        reads.0, reads.1, writes.0, writes.1
    )
}

/// The digest `line` states where it is a build line (EXACT-LINES): `Some(None)` for `build=unread`.
fn build_of(line: &str) -> Option<Option<[u8; 32]>> {
    let stated = line.strip_prefix("build=")?;
    let digest = if stated == UNREAD {
        None
    } else {
        let mut digest = [0; 32];
        let pairs = stated.as_bytes().chunks(2);
        if pairs.len() != digest.len() {
            return None;
        }
        for (byte, pair) in digest.iter_mut().zip(pairs) {
            *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }
        Some(digest)
    };
    (build_line(digest.as_ref()) == line).then_some(digest)
}

/// The family's name and the ranges `line` states where it is a family row (EXACT-LINES). A name is one or more
/// ASCII letters and digits. A range is read as written, also one that runs high to low.
fn row_of(line: &str) -> Option<(&str, Versions)> {
    let range = |stated: &str| {
        let (low, high) = stated.split_once('-')?;
        Some((low.parse().ok()?, high.parse().ok()?))
    };
    let mut words = line.split(' ');
    let family = words.next()?.strip_prefix("family=")?;
    let versions = Versions {
        reads: range(words.next()?.strip_prefix("reads=")?)?,
        writes: range(words.next()?.strip_prefix("writes=")?)?,
    };
    let named = !family.is_empty() && family.bytes().all(|byte| byte.is_ascii_alphanumeric());
    (named && row(family, versions) == line).then_some((family, versions))
}

/// One print of a file: the build its build line states and the family rows under that line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The digest the build line states, or none for `build=unread`.
    pub build: Option<[u8; 32]>,
    /// Each family's name with its ranges, in the file's order. In an entry [`entries`] returns no name stands
    /// twice and each range runs low to high.
    pub rows: Vec<(String, Versions)>,
}

impl fmt::Display for Entry {
    /// The entry as a print: its build line and its rows, each ended by a line feed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", build_line(self.build.as_ref()))?;
        for (family, versions) in &self.rows {
            writeln!(f, "{}", row(family, *versions))?;
        }
        Ok(())
    }
}

/// The print of a build with `digest` that declares `set`.
pub fn text(digest: Option<&[u8; 32]>, set: &FormatSet) -> String {
    let rows = Family::ALL.map(|family| (format!("{family:?}"), set.versions(family)));
    let entry = Entry {
        build: digest.copied(),
        rows: rows.into(),
    };
    entry.to_string()
}

/// Why [`read`] took no set from a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintRefusal {
    /// The line with this number, counted from 1, is no line of a print in its place: a first line that is no
    /// build line, or a later line that is no row of a family of [`Family::ALL`]. An empty text is refused at
    /// line 1.
    Line(usize),
    /// The text holds no row of the family.
    Missing(Family),
    /// The text holds two rows of the family.
    Repeated(Family),
    /// Every family has its one row, and the family's row stands at another place than [`Family::ALL`] gives it.
    Misplaced(Family),
    /// [`FormatSet::new`] refused the rows.
    Set(FormatRefusal),
}

/// The digest and the set that one build's own print states: `text` as [`text`] writes it (EXACT-LINES).
///
/// # Errors
///
/// The lines are judged in order, and the first that is refused ends the read: [`PrintRefusal::Line`] for a
/// line that is no line of a print in its place, and [`PrintRefusal::Repeated`] for a row that names a family
/// a second time. Behind the last line, the first of these that holds: [`PrintRefusal::Missing`] for the first
/// family of [`Family::ALL`] with no row; [`PrintRefusal::Misplaced`] for the family of the first row out of
/// its place; and [`PrintRefusal::Set`] with the refusal of [`FormatSet::new`].
pub fn read(text: &str) -> Result<(Option<[u8; 32]>, FormatSet), PrintRefusal> {
    let mut lines = text.split_terminator('\n');
    let build = lines
        .next()
        .and_then(build_of)
        .ok_or(PrintRefusal::Line(1))?;
    // A family with no row keeps this row and is refused as missing, so the constructor reads no such row.
    let mut rows = [Versions::one(0); Family::COUNT];
    let mut held = [false; Family::COUNT];
    let mut misplaced = None;
    for (at, line) in lines.enumerate() {
        let known = row_of(line).and_then(|(name, versions)| {
            let named = |family: &Family| format!("{family:?}") == name;
            Some((Family::ALL.into_iter().find(named)?, versions))
        });
        let (family, versions) = known.ok_or(PrintRefusal::Line(at + 2))?;
        if std::mem::replace(&mut held[family.position()], true) {
            return Err(PrintRefusal::Repeated(family));
        }
        rows[family.position()] = versions;
        if family.position() != at {
            misplaced = misplaced.or(Some(family));
        }
    }
    if let Some(family) = Family::ALL
        .into_iter()
        .find(|family| !held[family.position()])
    {
        return Err(PrintRefusal::Missing(family));
    }
    if let Some(family) = misplaced {
        return Err(PrintRefusal::Misplaced(family));
    }
    FormatSet::new(rows)
        .map(|set| (build, set))
        .map_err(PrintRefusal::Set)
}

/// Why [`entries`] took no list from a text. Each names its line, counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowRefusal {
    /// The line is neither a build line nor a family row under one.
    Line(usize),
    /// A range of the row runs high to low.
    Range(usize),
    /// The row names a family that an earlier row of its entry names.
    Repeated(usize),
}

/// The entries of a file of prints, in the file's order (EXACT-LINES). A build line opens an entry, and each
/// family row belongs to the entry opened last. An entry may hold any families: fewer than [`Family::ALL`],
/// or one beyond them. Two entries may state one build, and one family may stand in two entries. A text that
/// holds no line gives no entry.
///
/// # Errors
///
/// [`RowRefusal`] for the first line that is refused; a row under a build line with a range that runs high to
/// low is refused for the range, also where its family stands in its entry already, and a row ahead of every
/// build line is refused as [`RowRefusal::Line`], whatever its ranges.
pub fn entries(text: &str) -> Result<Vec<Entry>, RowRefusal> {
    let mut entries: Vec<Entry> = Vec::new();
    for (at, line) in text.split_terminator('\n').enumerate() {
        let number = at + 1;
        if let Some(build) = build_of(line) {
            entries.push(Entry {
                build,
                rows: Vec::new(),
            });
            continue;
        }
        let ((family, versions), entry) = row_of(line)
            .zip(entries.last_mut())
            .ok_or(RowRefusal::Line(number))?;
        if versions.reads.0 > versions.reads.1 || versions.writes.0 > versions.writes.1 {
            return Err(RowRefusal::Range(number));
        }
        if entry.rows.iter().any(|(held, _)| held == family) {
            return Err(RowRefusal::Repeated(number));
        }
        entry.rows.push((family.to_owned(), versions));
    }
    Ok(entries)
}

/// Writes the print of the running build to `out`: the digest of this process's executable, as
/// [`BuildIdentity::running`] reads it, and [`FormatSet::current`]. Returns the status of a program's word
/// `build`: 0, or 1 where the executable could not be read, so that the print states `build=unread`, or where
/// `out` refused a byte of the print or its flush.
pub fn report(out: &mut dyn Write) -> u8 {
    let build = BuildIdentity::running();
    let print = text(build.digest.as_ref(), &FormatSet::current());
    let wrote = out.write_all(print.as_bytes()).and_then(|()| out.flush());
    u8::from(build.digest.is_none() || wrote.is_err())
}

/// A program's word `build`: [`report`] on the process's standard output, and its status. The print goes out
/// through a duplicate of the descriptor, whose write returns the error that the process's own handle hides
/// for a descriptor open for reading alone, and behind [`limits_as_errors`](crate::soak::limits_as_errors), so
/// a write at the process's file size limit is that write's error and no signal ends the run. A descriptor
/// that cannot be duplicated and a limit that cannot be taken as an error end 1. The word is a program's entry
/// point: where the limit's signal was taken as an error it stays ignored in the whole process behind the
/// call, behind a status 1 as well, and a caller that goes on running calls [`report`] with a writer of its
/// own.
pub fn word() -> u8 {
    let out =
        crate::soak::limits_as_errors().and_then(|()| io::stdout().as_fd().try_clone_to_owned());
    match out {
        Ok(descriptor) => report(&mut File::from(descriptor)),
        Err(_) => 1,
    }
}
