//! A file of declared format sets, and the word `format-set` of each program beside the inspector.
//!
//! A program's word `format-set` prints the build it runs and the [`FormatSet`](super::FormatSet) that build
//! declares, in the form [`set_text`](crate::version::set_text) writes, each line ended by a line feed:
//!
//! ```text
//! format-set=1
//! executable-sha256=<the executable's SHA-256 as 64 lowercase hexadecimal digits>
//! family=<the family's name> reads=<low>-<high> writes=<low>-<high>
//! ```
//!
//! [`word`] is that word for the binder, the hosted client, the soak program, the reconciler, the decoder of a
//! store record and a lab build
//! of the owner's program. The inspector holds its own, `kestrike-inspect format-set`, and [`word`] prints
//! what that one prints, under the digest of the file the kernel started.
//!
//! [`entries`] takes a file of such sets, none, one or several, for a comparison row by row. It reads no
//! set through [`Declared::read`](crate::version::Declared::read), which takes one build's whole set of this
//! build's families from a text that [`Declared::text`](crate::version::Declared::text) holds to 64 KiB:
//! [`entries`] knows no family and judges no set, so an entry may lack a family or
//! hold one beyond [`Family::ALL`](super::Family::ALL), and a file may hold as many entries as its reader's
//! bound takes.
//!
//! ENTRY-LINES: [`entries`] takes a form line, a digest line and a family row through the parsers of
//! [`crate::version`], the ones `Declared::read` takes a set's lines through, so the two agree on the form of
//! each line; `Declared::read` also refuses a name that is no family of this build. A row's name is one or
//! more ASCII letters and digits, and a name in another case is another family. [`entries`] alone takes a
//! text whose last line has no line feed; `Declared::read` refuses it.
//!
//! The digest of a set is the SHA-256 of the file the kernel started, which it names as the process's
//! executable at the link `/proc/self/exe`. That file is the program's own where the program is started by
//! its path: a start through another program that loads it, the ELF loader by its name among them, states
//! that program's digest. On a host whose `/proc` does not show the kernel's process files, the set states the
//! digest of whatever regular file stands at that path, or the word prints no set. The read does not wait for
//! a pipe's writer; a regular file on a filesystem that stalls can still hold it.

use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;

use super::formats::Versions;
use crate::failover::report::BuildIdentity;
use crate::version;

/// One set of a file: the build its digest line states and the family rows under that line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The digest the entry's digest line states.
    pub digest: [u8; 32],
    /// Each family's name with its ranges, in the file's order. In an entry [`entries`] returns no name stands
    /// twice and each range runs low to high.
    pub rows: Vec<(String, Versions)>,
}

impl Entry {
    /// The entry's digest line, with no line feed: `executable-sha256=` and the digest's 64 lowercase
    /// hexadecimal digits.
    pub fn digest_line(&self) -> String {
        let mut line = String::from(version::DIGEST);
        for byte in self.digest {
            line.push_str(&format!("{byte:02x}"));
        }
        line
    }
}

impl fmt::Display for Entry {
    /// The entry in the form it was read in: its form line, its digest line and its rows, each ended by a
    /// line feed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", version::form_line())?;
        writeln!(f, "{}", self.digest_line())?;
        for (family, versions) in &self.rows {
            writeln!(f, "{}", version::family_row(family, *versions))?;
        }
        Ok(())
    }
}

/// Why [`entries`] took no list from a text. Each names its line, counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowRefusal {
    /// The line is no line of an entry in its place: a line that is neither a form line, a digest line nor a
    /// family row; a line behind a form line that is no digest line; a digest line with no form line ahead of
    /// it; or a row ahead of every entry. A form line that ends the text is refused at the line its digest
    /// line would stand at.
    Line(usize),
    /// A range of the row runs high to low.
    Range(usize),
    /// The row names a family that an earlier row of its entry names.
    Repeated(usize),
}

impl fmt::Display for RowRefusal {
    /// The refusal as a sentence that names its line and, for a line out of place, the lines of an entry
    /// with the two rules of a row that its form does not show: the name's bytes and how a bound is written
    /// (ENTRY-LINES).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Line(number) => write!(
                f,
                "line {number} is no line of an entry in its place: an entry is the line {}, then {} with 64 \
                 lowercase hexadecimal digits, then its rows family=<name> reads=<low>-<high> \
                 writes=<low>-<high>, with a name of one or more ASCII letters and digits and each bound \
                 written in ASCII decimal digits, at most {}, with no leading zero but for 0",
                version::form_line(),
                version::DIGEST,
                u32::MAX
            ),
            Self::Range(number) => write!(f, "line {number} states a range that runs high to low"),
            Self::Repeated(number) => write!(
                f,
                "line {number} names a family that an earlier row of its entry names"
            ),
        }
    }
}

/// A line of a file of sets, read by itself (ENTRY-LINES).
enum Line<'a> {
    Form,
    Digest([u8; 32]),
    Row(&'a str, Versions),
}

fn line_of(line: &str) -> Option<Line<'_>> {
    if line == version::form_line() {
        return Some(Line::Form);
    }
    if let Some(stated) = line.strip_prefix(version::DIGEST) {
        return version::digest(stated).map(Line::Digest);
    }
    let (family, versions) = version::row(line)?;
    let named = !family.is_empty() && family.bytes().all(|byte| byte.is_ascii_alphanumeric());
    named.then_some(Line::Row(family, versions))
}

/// The entries of a file of sets, in the file's order (ENTRY-LINES). A form line with the digest line behind
/// it opens an entry, and each family row belongs to the entry opened last. An entry may hold any families:
/// fewer than [`Family::ALL`](super::Family::ALL), or one beyond them. Two entries may state one digest, and
/// one family may stand in two entries. A text that holds no line gives no entry.
///
/// # Errors
///
/// [`RowRefusal`] for the first line that is refused; a row under an entry with a range that runs high to
/// low is refused for the range, also where its family stands in its entry already.
pub fn entries(text: &str) -> Result<Vec<Entry>, RowRefusal> {
    let mut entries: Vec<Entry> = Vec::new();
    // Whether the line ahead is a form line, whose digest line the next line must be.
    let mut opened = false;
    // The text's lines and then its end, which a form line may not stand directly ahead of.
    let lines = text.split_terminator('\n').map(Some).chain([None]);
    for (at, line) in lines.enumerate() {
        let number = at + 1;
        let placed = match line.map(line_of) {
            None => (!opened).then_some(None),
            Some(Some(Line::Digest(digest))) => opened.then_some(Some(Line::Digest(digest))),
            Some(Some(Line::Form)) => (!opened).then_some(Some(Line::Form)),
            Some(Some(row)) => (!opened && !entries.is_empty()).then_some(Some(row)),
            Some(None) => None,
        };
        match placed.ok_or(RowRefusal::Line(number))? {
            None => {}
            Some(Line::Form) => opened = true,
            Some(Line::Digest(digest)) => {
                opened = false;
                entries.push(Entry {
                    digest,
                    rows: Vec::new(),
                });
            }
            Some(Line::Row(family, versions)) => {
                if versions.reads.0 > versions.reads.1 || versions.writes.0 > versions.writes.1 {
                    return Err(RowRefusal::Range(number));
                }
                // A row is placed only under an entry, so the list holds one.
                let Some(entry) = entries.last_mut() else {
                    continue;
                };
                if entry.rows.iter().any(|(held, _)| held == family) {
                    return Err(RowRefusal::Repeated(number));
                }
                entry.rows.push((family.to_owned(), versions));
            }
        }
    }
    Ok(entries)
}

/// A program's word `format-set`, for the program named `program`: the set of the running build, as
/// [`set_text`](crate::version::set_text) writes it under the digest of this process's executable
/// ([`BuildIdentity::running`]), on the process's standard output, and the word's status. It returns 0 where
/// it printed the set whole. It returns 2 and prints no set where the executable could not be read, and 2
/// where the set could not be written. The status stands in each case. A line on standard error,
/// `<program>: format-set: ` and the cause, says which where it goes out, as the inspector's own word says
/// it, and it is attempted, not owed: it goes through [`complain`](crate::soak::complain), whose writer is a
/// thread of its own under a bound, so a process that cannot prepare that writer prints none, and one whose
/// standard error does not take the line whole within the bound prints no whole line: the bytes that the
/// stream took ahead of its refusal stay. The inspector writes its own line directly.
///
/// The set goes out through a duplicate of the descriptor, whose write returns the error that the process's
/// own handle hides for a descriptor open for reading alone, and behind
/// [`limits_as_errors`](crate::soak::limits_as_errors), so a write at the process's file size limit is that
/// write's error and no signal ends the run. A limit that cannot be taken as an error ends 2 with no line.
/// The word is a program's entry point: where the limit's signal was taken as an error it stays ignored in
/// the whole process behind the call.
pub fn word(program: &str) -> u8 {
    if crate::soak::limits_as_errors().is_err() {
        return 2;
    }
    let refused = |cause: fmt::Arguments<'_>| {
        crate::soak::complain(format_args!("{program}: format-set: {cause}"));
        2
    };
    let Some(digest) = BuildIdentity::running().digest else {
        return refused(format_args!("reading /proc/self/exe failed: no set"));
    };
    let written = (io::stdout().as_fd().try_clone_to_owned())
        .map(File::from)
        .and_then(|mut out| out.write_all(version::set_text(&digest).as_bytes()));
    match written {
        Ok(()) => 0,
        Err(error) => refused(format_args!("writing the answer: {error}")),
    }
}
