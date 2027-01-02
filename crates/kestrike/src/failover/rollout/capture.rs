//! The capture of a table's build entries, which `kestrike-reconciler builds-capture` writes and
//! `kestrike-record builds` reads, and the list a capture gives.
//!
//! CAPTURE-LINES: a capture is text, each line ended by a line feed:
//!
//! ```text
//! build-capture=1
//! table=<the table's name> table-id=<its TableId>
//! page=<n> behind=<key> next=<key> keys=<count> builds=<count> read=<stamp>
//! item pk=<key> ver=<version> val=<value>
//! gone pk=<key>
//! end pages=<count> keys=<count> builds=<count>
//! ```
//!
//! A page line stands for one page of the table's keys, numbered from 1: the key it was read behind and
//! the key the next page is read behind, each in lowercase hexadecimal digits or `-` for none; the count
//! of keys the page held; the count of those that open with `build#`; and the writer's wall clock at the
//! read, `YYYYMMDDTHHMMSSZ`. Behind it stands one line for each such key, in the page's order: `item` with
//! the key, the item's `ver` and its `val`, both byte strings in lowercase hexadecimal digits, or `gone`
//! for a key whose item was absent when it was read. The end line holds the count of pages and the sums of
//! the two counts.
//!
//! WHOLE: [`read`] takes a capture only where its pages are one reading of the table from its start to its
//! end: the first page was read behind no key, each further page behind the key the page ahead of it
//! names, the last page names none, every page holds the lines its count states, the end line states the
//! sums, no key stands twice and no item was gone. A capture that lost a page, a line or its end is
//! refused by the line that shows it. The pages of one reading are no one moment: an entry put while
//! they were read stands in the capture or not, and a capture shows nothing of a build that started
//! behind it.
//!
//! [`list`] is the word's whole answer for a text: each entry's set for standard output, in the form
//! [`entries`](super::print::entries) reads, and for standard error one line an entry, the count and the
//! verdict. The verdict reads `whole` only where the capture is whole, every `build#` item decodes and the
//! origin stands and names the capture's table (ORIGIN of [`super::builds`]). `whole` says that the table was
//! read whole, and never that every writer is named: a build that wrote to the table and put no entry stands
//! in no list, and the verdict's own line says so.

use std::fmt;

use super::builds::{self, Entry, Origin};
use crate::bind::canonical_number;

const FORM: &str = "build-capture=1";

/// The verdict of a whole list, which says in its own line what it leaves unsaid: the table was read whole,
/// and a build that wrote to it and put no entry stands in no list.
const WHOLE: &str = "whole: the table was read whole, every entry decodes and the origin is this table's; a \
                     build that wrote to the table and put no entry is not named";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let nibble = |digit: u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    };
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    let bytes = pairs
        .iter()
        .map(|[high, low]| Some(nibble(*high)? << 4 | nibble(*low)?));
    rest.is_empty().then(|| bytes.collect()).flatten()
}

fn key(key: Option<&str>) -> String {
    key.map_or_else(|| "-".to_owned(), |key| hex(key.as_bytes()))
}

fn unkey(text: &str) -> Option<Option<String>> {
    match text {
        "-" => Some(None),
        text => String::from_utf8(unhex(text).filter(|key| !key.is_empty())?)
            .ok()
            .map(Some),
    }
}

fn is_stamp(text: &str) -> bool {
    let shaped = |(at, byte): (usize, u8)| match at {
        8 => byte == b'T',
        15 => byte == b'Z',
        _ => byte.is_ascii_digit(),
    };
    text.len() == 16 && text.bytes().enumerate().all(shaped)
}

/// The two lines that open a capture of the table `table` with `table_id`, each ended by a line feed.
pub fn head(table: &str, table_id: &str) -> String {
    format!("{FORM}\ntable={table} table-id={table_id}\n")
}

/// The line of page `number`, ended by a line feed: read behind `behind`, with `keys` keys of which
/// `builds` open with `build#`, naming `next` for the page behind it, at the wall clock reading `stamp`.
pub fn page(
    number: usize,
    (behind, next): (Option<&str>, Option<&str>),
    (keys, builds): (usize, usize),
    stamp: &str,
) -> String {
    let (behind, next) = (key(behind), key(next));
    format!("page={number} behind={behind} next={next} keys={keys} builds={builds} read={stamp}\n")
}

/// The line of the item `pk` at `version` with `value`, ended by a line feed, or of a key whose item was
/// absent at its read for `None`.
pub fn item(pk: &str, read: Option<(u64, &[u8])>) -> String {
    let pk = hex(pk.as_bytes());
    match read {
        Some((version, value)) => format!("item pk={pk} ver={version} val={}\n", hex(value)),
        None => format!("gone pk={pk}\n"),
    }
}

/// The line that ends a capture of `pages` pages with `keys` keys, `builds` of them `build#` keys.
pub fn end(pages: usize, keys: usize, builds: usize) -> String {
    format!("end pages={pages} keys={keys} builds={builds}\n")
}

/// A whole capture (WHOLE).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub table: String,
    pub table_id: String,
    /// The stamps of the first and of the last page.
    pub read: (String, String),
    /// Each `build#` item in the capture's order: its `pk`, its `ver` and its `val`.
    pub items: Vec<(String, u64, Vec<u8>)>,
}

/// Why a text is no whole capture. Each names its line, counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unwhole {
    /// The first line is not this form's: the text is no capture, or one of another form.
    Form,
    /// The line is no line of a capture in its place.
    Line(usize),
    /// The page of this line was not read behind the key the page ahead of it names: a first page read
    /// behind a key, a page read behind another key, or a page behind the one that ended the table.
    Gap(usize),
    /// The page or end line states counts that the capture's lines do not hold.
    Count(usize),
    /// The line holds a key that an earlier line holds.
    Twice(usize),
    /// The line's item was listed by its page and absent at its read.
    Gone(usize),
    /// The text ends at this line, ahead of the end line or inside a line.
    Cut(usize),
}

impl fmt::Display for Unwhole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Form => write!(
                f,
                "line 1 is not {FORM}: no capture of a form this build knows"
            ),
            Self::Line(number) => write!(f, "line {number} is no line of a capture in its place"),
            Self::Gap(number) => write!(
                f,
                "the page of line {number} was not read behind the key the page ahead of it names: a page is \
                 missing or the pages are of two readings"
            ),
            Self::Count(number) => write!(
                f,
                "line {number} states counts that the capture's lines do not hold"
            ),
            Self::Twice(number) => {
                write!(f, "line {number} holds a key that an earlier line holds")
            }
            Self::Gone(number) => write!(
                f,
                "the item of line {number} was listed and absent at its read: the table changed under the \
                 capture"
            ),
            Self::Cut(number) => write!(
                f,
                "the capture ends at line {number}, ahead of its end line"
            ),
        }
    }
}

/// The value of `name=` at the head of `words`.
fn word<'a>(words: &mut std::str::Split<'a, char>, name: &str) -> Option<&'a str> {
    words.next()?.strip_prefix(name)?.strip_prefix('=')
}

fn number(words: &mut std::str::Split<'_, char>, name: &str) -> Option<usize> {
    canonical_number(word(words, name)?.as_bytes())
}

struct Page {
    behind: Option<String>,
    next: Option<String>,
    keys: usize,
    builds: usize,
    stamp: String,
}

fn page_of(line: &str, place: usize) -> Option<Page> {
    let mut words = line.split(' ');
    let stated: usize = number(&mut words, "page")?;
    let behind = unkey(word(&mut words, "behind")?)?;
    let next = unkey(word(&mut words, "next")?)?;
    let keys = number(&mut words, "keys")?;
    let builds = number(&mut words, "builds")?;
    let stamp = word(&mut words, "read").filter(|stamp| is_stamp(stamp))?;
    let placed = stated == place && words.next().is_none();
    placed.then(|| Page {
        behind,
        next,
        keys,
        builds,
        stamp: stamp.to_owned(),
    })
}

/// The item of an `item` line: its key, which opens with `build#`, its version and its value.
fn item_of(line: &str) -> Option<(String, u64, Vec<u8>)> {
    let mut words = line.strip_prefix("item ")?.split(' ');
    let pk = unkey(word(&mut words, "pk")?)??;
    let version = canonical_number(word(&mut words, "ver")?.as_bytes())?;
    let value = unhex(word(&mut words, "val")?)?;
    (words.next().is_none() && pk.starts_with(builds::PREFIX)).then_some((pk, version, value))
}

/// The whole capture `text` holds (WHOLE).
///
/// # Errors
///
/// The first line that shows the text is no whole capture.
pub fn read(text: &str) -> Result<Capture, Unwhole> {
    let all: Vec<&str> = text.split('\n').collect();
    // A line feed ends the text's last line where the last piece is empty; else the text ends inside a line.
    let (rest, whole) = all
        .split_last()
        .map_or(("", &[][..]), |(rest, whole)| (*rest, whole));
    let ends = Unwhole::Cut(whole.len() + usize::from(!rest.is_empty()));
    let mut lines = (1usize..).zip(whole.iter().copied());
    if lines.next().map(|(_, line)| line) != Some(FORM) {
        return Err(Unwhole::Form);
    }
    let (_, named) = lines.next().ok_or(ends)?;
    let mut words = named.split(' ');
    let table = word(&mut words, "table").filter(|table| !table.is_empty());
    let table_id = word(&mut words, "table-id").filter(|id| builds::is_table_id(id));
    let (Some(table), Some(table_id), None) = (table, table_id, words.next()) else {
        return Err(Unwhole::Line(2));
    };
    let mut items: Vec<(String, u64, Vec<u8>)> = Vec::new();
    let mut stamps: Option<(String, String)> = None;
    let (mut pages, mut keys) = (0usize, 0usize);
    // The key the next page is read behind: `None` ahead of the first page and behind the table's end.
    let mut behind: Option<String> = None;
    loop {
        let (at, line) = lines.next().ok_or(ends)?;
        if let (Some(read), None) = (&stamps, &behind) {
            if line.starts_with("page=") {
                return Err(Unwhole::Gap(at));
            }
            let mut words = line
                .strip_prefix("end ")
                .ok_or(Unwhole::Line(at))?
                .split(' ');
            let stated = ["pages", "keys", "builds"].map(|name| number(&mut words, name));
            if words.next().is_some() || stated.contains(&None) {
                return Err(Unwhole::Line(at));
            }
            if stated != [Some(pages), Some(keys), Some(items.len())] {
                return Err(Unwhole::Count(at));
            }
            return match lines.next() {
                Some((number, _)) => Err(Unwhole::Line(number)),
                None if !rest.is_empty() => Err(Unwhole::Line(all.len())),
                None => Ok(Capture {
                    table: table.to_owned(),
                    table_id: table_id.to_owned(),
                    read: read.clone(),
                    items,
                }),
            };
        }
        let page = page_of(line, pages + 1).ok_or(Unwhole::Line(at))?;
        if page.behind != behind {
            return Err(Unwhole::Gap(at));
        }
        if page.builds > page.keys {
            return Err(Unwhole::Count(at));
        }
        for _ in 0..page.builds {
            let (number, line) = lines.next().ok_or(ends)?;
            let gone = line.strip_prefix("gone pk=");
            if gone.is_some_and(|pk| unkey(pk).flatten().is_some()) {
                return Err(Unwhole::Gone(number));
            }
            let Some(item) = item_of(line) else {
                let counted = line.starts_with("page=") || line.starts_with("end ");
                return Err(if counted {
                    Unwhole::Count(at)
                } else {
                    Unwhole::Line(number)
                });
            };
            if items.iter().any(|(pk, ..)| *pk == item.0) {
                return Err(Unwhole::Twice(number));
            }
            items.push(item);
        }
        pages += 1;
        keys = keys.checked_add(page.keys).ok_or(Unwhole::Count(at))?;
        let first = stamps.map_or_else(|| page.stamp.clone(), |(first, _)| first);
        stamps = Some((first, page.stamp));
        behind = page.next;
    }
}

/// What `kestrike-record builds` prints for a capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// For standard output: the set of each entry that decoded, in the capture's order, as its value
    /// holds it. The text is a file of sets that [`entries`](super::print::entries) reads.
    pub sets: String,
    /// For standard error: one line for each `build#` item but the origin, then for a whole capture the
    /// count of the entries that decoded, then the verdict.
    pub lines: Vec<String>,
    /// Whether the verdict reads `whole`.
    pub whole: bool,
}

/// The list that the capture `text` gives, with its verdict and the first cause of a verdict that is not
/// `whole`: the capture's refusal; else the first `build#` item that is no entry of a form this build
/// knows; else the origin, absent, unread or of another table.
pub fn list(text: &str) -> Listed {
    let capture = match read(text) {
        Ok(capture) => capture,
        Err(unwhole) => {
            return Listed {
                sets: String::new(),
                lines: vec![format!("not whole: {unwhole}")],
                whole: false,
            };
        }
    };
    let (mut sets, mut lines) = (String::new(), Vec::new());
    let (mut count, mut unread, mut origin) = (0usize, None, None);
    for (pk, _, value) in &capture.items {
        if pk == builds::ORIGIN {
            origin = Some(Origin::decode(value));
            continue;
        }
        match Entry::decode(pk, value) {
            Ok(entry) => {
                let key = entry.key();
                let digest = hex(key.digest());
                let revision = entry.revision().unwrap_or(crate::version::UNRECORDED);
                lines.push(format!(
                    "build entry {pk}: kind={} zone={} executable-sha256={digest} revision={revision}",
                    key.kind(),
                    key.zone().0
                ));
                sets.push_str(entry.set());
                count += 1;
            }
            Err(refusal) => {
                lines.push(format!(
                    "build entry {}: not read: {refusal}",
                    pk.escape_debug()
                ));
                unread
                    .get_or_insert_with(|| format!("the entry {} is not read", pk.escape_debug()));
            }
        }
    }
    lines.push(format!("entries={count}"));
    let Capture {
        table,
        table_id,
        read: (first, last),
        ..
    } = &capture;
    let place = format!("table {table:?}, TableId {table_id}, pages read from {first} to {last}");
    let cause = match (unread, origin) {
        (Some(unread), _) => Some(format!("not whole: {unread}")),
        (None, None) => Some(format!(
            "not whole from the start: the capture holds no {}, so the list says nothing of the builds that \
             wrote to the table before its first entry",
            builds::ORIGIN
        )),
        (None, Some(Err(refusal))) => Some(format!(
            "not whole: {} is not read: {refusal}",
            builds::ORIGIN
        )),
        (None, Some(Ok(origin))) if origin.table_id() != table_id => Some(format!(
            "not whole from the start: {} names the table {}, so it was made in another table than this one",
            builds::ORIGIN,
            origin.table_id()
        )),
        (None, Some(Ok(_))) => None,
    };
    let whole = cause.is_none();
    lines.push(match cause {
        Some(cause) => format!("{cause}; {place}"),
        None => format!("{WHOLE}; {place}"),
    });
    Listed { sets, lines, whole }
}
