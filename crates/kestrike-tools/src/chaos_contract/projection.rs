//! A chaos digest hashes the lock file's closure of the tools package and the workflow's pin line.
//!
//! The closure is the lock file's `version` line, then a line feed and the entry's bytes for each
//! entry reached from `kestrike-tools` through `dependencies` lists, in the file's order. An
//! entry's bytes run from `[[package]]` to its last line feed. A lock file lists a package's
//! dev-dependencies and build-dependencies in the same list, so the walk keeps them.
//!
//! The pin line is the workflow line that holds the pin `scripts/tool.sh` reads, then a line feed.
//!
//! [`closure`] and [`pin`] state the lines each reader takes; each refuses any other input. The
//! build script compiles this file as its own module and the library as
//! `chaos_contract::projection`, so the build's digest, `judges::tree_digest` and the validator's
//! digest of a freeze commit share one reader.

use std::ops::Range;

use sha2::{Digest as _, Sha256};

const LOCK: &str = "../../Cargo.lock";
const WORKFLOW: &str = "../../.github/workflows/agent-checks.yml";
/// The closure starts at this entry, the one reached entry that may lack a checksum.
const START: &[u8] = b"kestrike-tools";
/// The byte bound of a projected input, which is the bound of one judge file.
const MOST: usize = 1 << 22;

/// A build input that a chaos digest hashes as a projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Lock,
    Pin,
}

/// A refused input: the reason and the line, counted from 1. Line 0 names the whole input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused {
    line: usize,
    reason: &'static str,
}

impl Refused {
    pub fn line(&self) -> usize {
        self.line
    }

    pub fn reason(&self) -> &'static str {
        self.reason
    }
}

const LONG: &str = "a projected build input holds more than 2^22 bytes";
const UNENDED: &str = "the lock file's last line has no line feed";
const HEADER: &str = "the lock file holds no single `version` line ahead of its entries";
const VERSION: &str = "the lock file's version is neither 3 nor 4";
const METADATA: &str = "the lock file holds a `[metadata]` table";
const TABLE: &str = "the lock file holds a table other than `[[package]]`";
const FORM: &str = "a line of the lock file has none of the forms Cargo writes for it";
const NAMELESS: &str = "an entry of the lock file lacks its name or its version";
const TWICE: &str = "two entries of the lock file have one name, version and source";
const ROOT: &str = "the lock file holds no single `kestrike-tools` entry";
const UNNAMED: &str = "a dependency string of the lock file names no entry";
const AMBIGUOUS: &str = "a dependency string of the lock file is ambiguous: it names several \
                         entries, or is no name, name and version, or name, version and source";
const UNCHECKED: &str = "a reached entry of the lock file has no checksum";
const UNPINNED: &str = "the workflow pins no single STABLE toolchain of ASCII graphic bytes";

impl Input {
    /// `of` gives the projection of a hashed path relative to the package's directory. `None`
    /// marks a path the digest hashes whole.
    pub fn of(path: &str) -> Option<Self> {
        match path {
            LOCK => Some(Self::Lock),
            WORKFLOW => Some(Self::Pin),
            _ => None,
        }
    }

    /// `sha256` gives the SHA-256 of the projection of `bytes`, the input's whole content.
    ///
    /// # Errors
    ///
    /// `sha256` refuses an input above 2^22 bytes and each input [`closure`] or [`pin`] refuses.
    pub fn sha256(self, bytes: &[u8]) -> Result<[u8; 32], Refused> {
        let mut hasher = Sha256::new();
        self.project(bytes, &mut |part| hasher.update(part))?;
        Ok(hasher.finalize().into())
    }

    /// `project` passes `sink` the projection of `bytes` in order.
    fn project(self, bytes: &[u8], sink: &mut dyn FnMut(&[u8])) -> Result<(), Refused> {
        if bytes.len() > MOST {
            return Err(refused(0, LONG));
        }
        match self {
            Self::Lock => closure(bytes, sink),
            Self::Pin => pin(bytes, sink),
        }
    }
}

fn refused(line: usize, reason: &'static str) -> Refused {
    Refused { line, reason }
}

/// One `[[package]]` entry. `block` and `dependencies` are byte ranges of the lock file: the
/// entry's lines, and the lines between `dependencies = [` and `]`, the first of which is line
/// `listed`.
struct Entry<'a> {
    line: usize,
    name: &'a [u8],
    version: &'a [u8],
    source: Option<&'a [u8]>,
    checksum: bool,
    block: Range<usize>,
    dependencies: Range<usize>,
    listed: usize,
}

/// `closure` passes `sink` the lock file's `version` line, then a line feed and the entry's bytes
/// for each reached entry, in the file's order.
///
/// The reader takes these lines. Ahead of the `version` line: comment lines that start with `#`.
/// At the top level: blank lines, one line `version = 3` or `version = 4` ahead of every entry,
/// and `[[package]]`. In an entry, which a blank line or the file's end closes: `name`, `version`,
/// `source` and `checksum` as `key = "value"`, then `dependencies = [`, one line ` "string",` for
/// each dependency, and `]`; each key at most once and in that order. A value and a dependency
/// string hold printable ASCII with no `"` and no `\`, and a value holds no space.
///
/// # Errors
///
/// `closure` refuses a last line with no line feed, a missing, repeated or late `version` line,
/// a version other than 3 and 4, a `[metadata]` table, any other table, any other line, an entry
/// with no name or version, and two entries of one name, version and source. It refuses a lock
/// file with no entry or several entries named `kestrike-tools`. Of every entry, reached or
/// unreached, it refuses a dependency string that names no entry, one that names several, and one
/// of more than three words or with a third word outside parentheses. Of a reached entry it
/// refuses a missing checksum, except at the start entry.
/// When a dependency string with no source matches several entries of one version, [`named`]
/// selects the one entry with no source. A string's source matches a `git+` entry by the
/// entry's source up to its last `#`.
fn closure(bytes: &[u8], sink: &mut dyn FnMut(&[u8])) -> Result<(), Refused> {
    let (header, entries) = entries(bytes)?;
    for entry in &entries {
        listed(bytes, entry, &entries).try_for_each(|named| named.map(drop))?;
    }
    let reached = reached(bytes, &entries)?;
    sink(&bytes[header]);
    for (entry, _) in entries
        .iter()
        .zip(&reached)
        .filter(|(_, reached)| **reached)
    {
        sink(b"\n");
        sink(&bytes[entry.block.clone()]);
    }
    Ok(())
}

/// The entry `entries` is reading: its first line and offset, the values read so far, the rank
/// behind its last key, and the offset and line behind `dependencies = [` while the list is open.
struct Open<'a> {
    line: usize,
    start: usize,
    name: Option<&'a [u8]>,
    version: Option<&'a [u8]>,
    source: Option<&'a [u8]>,
    checksum: bool,
    dependencies: Range<usize>,
    listed: usize,
    rank: usize,
    listing: bool,
}

/// `plain` holds for printable ASCII with no `"` and no `\`, and with no space unless `spaced`.
fn plain(text: &[u8], spaced: bool) -> bool {
    !text.is_empty()
        && text.iter().all(|byte| {
            matches!(byte, b' '..=b'~')
                && !matches!(byte, b'"' | b'\\')
                && (spaced || *byte != b' ')
        })
}

/// `value` reads `key = "value"` for the given key.
fn value<'a>(line: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let rest = line.strip_prefix(key)?.strip_prefix(b" = \"")?;
    rest.strip_suffix(b"\"").filter(|value| plain(value, false))
}

/// `dependency` reads the string of a dependency line, ` "string",`, with or without its line feed.
fn dependency(line: &[u8]) -> Option<&[u8]> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let rest = line.strip_prefix(b" \"")?.strip_suffix(b"\",")?;
    Some(rest).filter(|string| plain(string, true))
}

/// `entries` reads the lock file whole: the byte range of its `version` line and its entries in
/// the file's order.
fn entries(bytes: &[u8]) -> Result<(Range<usize>, Vec<Entry<'_>>), Refused> {
    let mut header = None;
    let mut entries = Vec::new();
    let mut open: Option<Open<'_>> = None;
    let (mut at, mut number) = (0, 0);
    for whole in bytes.split_inclusive(|byte| *byte == b'\n') {
        number += 1;
        let start = at;
        at += whole.len();
        let Some(line) = whole.strip_suffix(b"\n") else {
            return Err(refused(number, UNENDED));
        };
        let Some(mut entry) = open.take() else {
            match line {
                b"" => {}
                b"[[package]]" if header.is_some() => {
                    open = Some(Open {
                        line: number,
                        start,
                        name: None,
                        version: None,
                        source: None,
                        checksum: false,
                        dependencies: at..at,
                        listed: number,
                        rank: 0,
                        listing: false,
                    });
                }
                b"[[package]]" => return Err(refused(number, HEADER)),
                b"[metadata]" => return Err(refused(number, METADATA)),
                _ if line.starts_with(b"[") => return Err(refused(number, TABLE)),
                _ if line.starts_with(b"#") && header.is_none() => {}
                _ => {
                    let Some(version) = line.strip_prefix(b"version = ") else {
                        return Err(refused(number, FORM));
                    };
                    if header.is_some() || !entries.is_empty() {
                        return Err(refused(number, HEADER));
                    }
                    if !matches!(version, b"3" | b"4") {
                        return Err(refused(number, VERSION));
                    }
                    header = Some(start..at);
                }
            }
            continue;
        };
        if entry.listing {
            if line == b"]" {
                entry.listing = false;
                entry.dependencies.end = start;
            } else if dependency(line).is_none() {
                return Err(refused(number, FORM));
            }
            open = Some(entry);
            continue;
        }
        if line.is_empty() {
            entries.push(close(entry, start, &entries)?);
            continue;
        }
        let keys: [&[u8]; 4] = [b"name", b"version", b"source", b"checksum"];
        let read = keys
            .iter()
            .enumerate()
            .find_map(|(rank, key)| Some((rank, value(line, key)?)));
        let rank = match read {
            Some((rank, _)) => rank,
            None if line == b"dependencies = [" => keys.len(),
            None => return Err(refused(number, FORM)),
        };
        if rank < entry.rank {
            return Err(refused(number, FORM));
        }
        entry.rank = rank + 1;
        match (rank, read) {
            (0, Some((_, name))) => entry.name = Some(name),
            (1, Some((_, version))) => entry.version = Some(version),
            (2, Some((_, source))) => entry.source = Some(source),
            (3, Some(_)) => entry.checksum = true,
            _ => {
                entry.listing = true;
                entry.dependencies = at..at;
                entry.listed = number + 1;
            }
        }
        open = Some(entry);
    }
    match open {
        Some(entry) if entry.listing => return Err(refused(number, FORM)),
        Some(entry) => entries.push(close(entry, at, &entries)?),
        None => {}
    }
    let header = header.ok_or_else(|| refused(0, HEADER))?;
    Ok((header, entries))
}

/// `close` ends the entry `open` at offset `end` and refuses it without a name or a version, or
/// beside an entry of `before` with its name, version and source.
fn close<'a>(open: Open<'a>, end: usize, before: &[Entry<'a>]) -> Result<Entry<'a>, Refused> {
    let (Some(name), Some(version)) = (open.name, open.version) else {
        return Err(refused(open.line, NAMELESS));
    };
    let same = |entry: &Entry<'_>| {
        entry.name == name && entry.version == version && entry.source == open.source
    };
    if before.iter().any(same) {
        return Err(refused(open.line, TWICE));
    }
    Ok(Entry {
        line: open.line,
        name,
        version,
        source: open.source,
        checksum: open.checksum,
        block: open.start..end,
        dependencies: open.dependencies,
        listed: open.listed,
    })
}

fn listed<'a>(
    bytes: &'a [u8],
    entry: &'a Entry<'_>,
    entries: &'a [Entry<'_>],
) -> impl Iterator<Item = Result<usize, Refused>> + 'a {
    let lines = bytes[entry.dependencies.clone()].split_inclusive(|byte| *byte == b'\n');
    let numbered = lines.zip(entry.listed..);
    numbered.map(|(line, number)| named(line, entries).map_err(|reason| refused(number, reason)))
}

/// `reached` marks the entries reachable from the `kestrike-tools` entry through their
/// dependency strings, that entry included.
fn reached(bytes: &[u8], entries: &[Entry<'_>]) -> Result<Vec<bool>, Refused> {
    let mut starts = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.name == START);
    let (Some((start, _)), None) = (starts.next(), starts.next()) else {
        return Err(refused(0, ROOT));
    };
    let mut reached = vec![false; entries.len()];
    reached[start] = true;
    let mut pending = vec![start];
    while let Some(at) = pending.pop() {
        let entry = &entries[at];
        if at != start && !entry.checksum {
            return Err(refused(entry.line, UNCHECKED));
        }
        for named in listed(bytes, entry, entries) {
            let named = named?;
            if !reached[named] {
                reached[named] = true;
                pending.push(named);
            }
        }
    }
    Ok(reached)
}

/// `stated` gives an entry's source as a dependency string holds it: a `git+` source up to its
/// last `#`, which the commit follows, and every other source whole.
fn stated(source: &[u8]) -> &[u8] {
    match source.iter().rposition(|byte| *byte == b'#') {
        Some(end) if source.starts_with(b"git+") => &source[..end],
        _ => source,
    }
}

/// `named` resolves a dependency line to the index of the one entry its string names: by name,
/// by name and version, or by name, version and the entry's [`stated`] source in parentheses.
/// When a string with no source matches several entries of one version, `named` selects the
/// one entry with no source, the path package.
fn named(line: &[u8], entries: &[Entry<'_>]) -> Result<usize, &'static str> {
    let string = dependency(line).ok_or(FORM)?;
    let mut words = string.split(|byte| *byte == b' ');
    let (name, version, source) = (words.next(), words.next(), words.next());
    let source = match source {
        None => None,
        Some(source) => {
            let inner = source
                .strip_prefix(b"(")
                .and_then(|rest| rest.strip_suffix(b")"));
            Some(inner.ok_or(AMBIGUOUS)?)
        }
    };
    let empty = |word: Option<&[u8]>| word.is_some_and(<[u8]>::is_empty);
    if words.next().is_some() || empty(name) || empty(version) || empty(source) {
        return Err(AMBIGUOUS);
    }
    let of_string = |entry: &Entry<'_>| {
        Some(entry.name) == name
            && version.is_none_or(|version| entry.version == version)
            && source.is_none_or(|source| entry.source.map(stated) == Some(source))
    };
    let matches = || {
        let entries = entries.iter().enumerate();
        entries.filter(|(_, entry)| of_string(entry))
    };
    let mut all = matches();
    match (all.next(), all.next()) {
        (Some((index, _)), None) => Ok(index),
        (None, _) => Err(UNNAMED),
        (Some((_, first)), Some(_)) => {
            let one_version = matches().all(|(_, entry)| entry.version == first.version);
            let mut local = matches().filter(|(_, entry)| entry.source.is_none());
            match (local.next(), local.next()) {
                (Some((index, _)), None) if one_version => Ok(index),
                _ => Err(AMBIGUOUS),
            }
        }
    }
}

/// `pin` passes `sink` the line of the workflow's one pin, without its line end, and a line feed.
///
/// `pin` finds a pin as `scripts/tool.sh` does. The text splits into fields at each `"`. A pin is
/// a field that a `"` follows, of one byte or more and with no line feed or carriage return,
/// behind a field that ends in `STABLE: ` with spaces and tabs alone between that and the line's
/// start. A line starts at the text's start and behind each line feed and carriage return.
///
/// # Errors
///
/// `pin` refuses a text with no pin or several, and a pin with a byte outside 0x21 to 0x7E, the
/// ASCII graphic bytes.
fn pin(bytes: &[u8], sink: &mut dyn FnMut(&[u8])) -> Result<(), Refused> {
    let quote = |from: usize| Some(from + bytes[from..].iter().position(|byte| *byte == b'"')?);
    let ends = |byte: &u8| matches!(byte, b'\n' | b'\r');
    let (mut field, mut found, mut pins) = (0, None, 0_usize);
    while let Some(end) = quote(field) {
        let Some(close) = quote(end + 1) else { break };
        let lead = bytes[field..end].strip_suffix(b"STABLE: ");
        let start = lead.and_then(|lead| match lead.iter().rposition(ends) {
            Some(last) => Some(field + last + 1),
            None => (field == 0).then_some(0),
        });
        let blank = |start: &usize| {
            let lead = &bytes[*start..end - b"STABLE: ".len()];
            lead.iter().all(|byte| matches!(byte, b' ' | b'\t'))
        };
        let pinned = &bytes[end + 1..close];
        if let Some(start) = start.filter(blank)
            && !pinned.is_empty()
            && !pinned.iter().any(ends)
        {
            pins += 1;
            found = Some((start, end + 1..close));
        }
        field = end + 1;
    }
    let Some((start, pinned)) = found.filter(|_| pins == 1) else {
        return Err(refused(0, UNPINNED));
    };
    if !bytes[pinned.clone()].iter().all(u8::is_ascii_graphic) {
        return Err(refused(0, UNPINNED));
    }
    let rest = &bytes[pinned.end..];
    let end = pinned.end + rest.iter().position(ends).unwrap_or(rest.len());
    sink(&bytes[start..end]);
    sink(b"\n");
    Ok(())
}

#[cfg(test)]
#[path = "projection_tests.rs"]
mod tests;
