//! The reader of the supervisor's record: what an operator's `status` and a starter's check take from the
//! lines the shell wrote (`record`).
//!
//! Invariants owned by this module:
//!
//! - BYTES-IN: [`read`] takes the record's bytes and reads no path, so a caller reads a record of this host's
//!   state directory ([`newest`]) or one carried from another host alike.
//! - NEWEST-BY-ORDER: the record is appended to, so the newest start and the newest end are the last `start`
//!   line and the last `end` line of the bytes. The reader compares no time and no incarnation: the record
//!   holds no mark between two boots' lines, and the times and incarnations of two lines compare only within
//!   one boot (`record`). Within one incarnation a `line` or a `cut` line ahead of the `end` line can carry a
//!   later time than it, since the end's time is the reading right behind the wait.
//! - WHOLE-LINES-ONLY: the reader splits the record at the line feed alone. A line counts only where it ends
//!   in its line feed, does not end in a carriage return, and reads as the record's writer writes it: the
//!   three fields every line carries, in their order, and its kind's own. A part of a line that a write left
//!   stands on a line that ends in a carriage return (LINES-WHOLE of `record`), whatever its text reads as,
//!   and is passed over. So are the part behind the last line feed and a line of a kind the reader does not
//!   read: a `line`, a `cut` and any kind a later writer adds.
//! - END-BY-FORM: every `end` line whose `label=` word matches the labels' form (`label_form` of `record`)
//!   is the end of its child. A word of [`LABELS`] reads as its label. Any other word of that form reads
//!   as [`EndLabel::Unknown`], which preserves the word, and its line is the newest end where it is the
//!   last `end` line (NEWEST-BY-ORDER).

use std::fmt;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use super::super::held_directory::HeldDirectory;
use super::record::{LABELS, RECORD_NAME, Waited, label_form, word};
use crate::failover::records::VolumeId;
use crate::failover::report::Ended;
use crate::host::link::Incarnation;

/// The most of a record's end that [`newest`] reads, 16 MiB.
const TAIL_BYTES: u64 = 1 << 24;

/// A `start` line: the child the shell started as `incarnation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Started {
    pub volume: VolumeId,
    pub incarnation: Incarnation,
    /// The boot clock's reading at which the shell wrote the line, in microseconds.
    pub at_us: u64,
    pub pid: u32,
}

/// An `end` line: the end of the child of `incarnation`, as the wait through its descriptor returned it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    pub volume: VolumeId,
    pub incarnation: Incarnation,
    /// The boot clock's reading right behind the wait that returned the end, in microseconds.
    pub at_us: u64,
    pub waited: Waited,
    /// The exit label that the line's `label=` word names.
    pub label: EndLabel,
}

/// What the `label=` word of an `end` line names (END-BY-FORM).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndLabel {
    /// A word of [`LABELS`]: the label of its row, and `None` for the word `none`.
    Known(Option<Ended>),
    /// Any other word of the labels' form, kept as the line holds it.
    Unknown(Unlisted),
}

impl EndLabel {
    fn of(word: &str) -> Option<Self> {
        match LABELS.iter().find(|(listed, _)| *listed == word) {
            Some((_, label)) => Some(Self::Known(*label)),
            None => label_form(word).then(|| Self::Unknown(Unlisted(word.to_owned()))),
        }
    }
}

/// A `label=` word of the labels' form outside [`LABELS`], as its `end` line holds it. Only [`read`]
/// makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unlisted(String);

impl Unlisted {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a record's bytes hold of its newest lines (NEWEST-BY-ORDER).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// The newest start, and `None` for a record with no `start` line.
    pub start: Option<Started>,
    /// The newest end with its exit label, and `None` for a record with no `end` line.
    pub end: Option<Finished>,
}

/// The three fields every line carries, behind its kind.
struct Head {
    volume: VolumeId,
    incarnation: Incarnation,
    at_us: u64,
}

/// The value of the next word of `words` where that word opens with `key`.
fn value<'l>(words: &mut impl Iterator<Item = &'l [u8]>, key: &str) -> Option<&'l str> {
    let word = words.next()?.strip_prefix(key.as_bytes())?;
    std::str::from_utf8(word).ok()
}

/// The head of a line whose kind has been read, from the words behind the kind.
fn head<'l>(words: &mut impl Iterator<Item = &'l [u8]>) -> Option<Head> {
    let volume = VolumeId::new(value(words, "volume=")?)?;
    let incarnation = Incarnation::new(value(words, "incarnation=")?.parse().ok()?)?;
    let at_us = value(words, "at_us=")?.parse().ok()?;
    Some(Head {
        volume,
        incarnation,
        at_us,
    })
}

/// Reads `record`, the bytes of a supervisor's record or of its end, for its newest start and its newest end
/// (BYTES-IN, NEWEST-BY-ORDER, WHOLE-LINES-ONLY).
pub fn read(record: &[u8]) -> Reading {
    let mut reading = Reading {
        start: None,
        end: None,
    };
    let mut lines: Vec<&[u8]> = record.split(|byte| *byte == b'\n').collect();
    // The part behind the last line feed is no line.
    lines.pop();
    for line in lines {
        // A part of a line that a write left ends in a carriage return.
        if line.ends_with(b"\r") {
            continue;
        }
        let mut words = line.split(|byte| *byte == b' ');
        match words.next() {
            Some(b"start") => {
                if let Some(start) = started(&mut words) {
                    reading.start = Some(start);
                }
            }
            Some(b"end") => {
                if let Some(end) = finished(&mut words) {
                    reading.end = Some(end);
                }
            }
            _ => {}
        }
    }
    reading
}

/// A `start` line from the words behind its kind. The fields behind the process ID, the tick the process
/// started in and its command line, are not read.
fn started<'l>(words: &mut impl Iterator<Item = &'l [u8]>) -> Option<Started> {
    let head = head(words)?;
    let pid = value(words, "pid=")?.parse().ok()?;
    Some(Started {
        volume: head.volume,
        incarnation: head.incarnation,
        at_us: head.at_us,
        pid,
    })
}

/// An `end` line requires its wait status followed by a final `label=` word accepted by [`EndLabel::of`].
fn finished<'l>(words: &mut impl Iterator<Item = &'l [u8]>) -> Option<Finished> {
    let head = head(words)?;
    let (kind, number) = std::str::from_utf8(words.next()?).ok()?.split_once('=')?;
    let number = number.parse().ok()?;
    let waited = match kind {
        "exit" => Waited::Exit(number),
        "signal" => Waited::Signal(number),
        _ => return None,
    };
    let label = EndLabel::of(value(words, "label=")?)?;
    words.next().is_none().then_some(Finished {
        volume: head.volume,
        incarnation: head.incarnation,
        at_us: head.at_us,
        waited,
        label,
    })
}

impl fmt::Display for Reading {
    /// Two lines, each with its line feed: the newest start, or `no start`, and the newest end, or `no end`,
    /// with the fields of the record's lines by their names.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.start {
            None => writeln!(f, "no start")?,
            Some(start) => {
                let (volume, incarnation) = (start.volume.as_str(), start.incarnation.get());
                let (at_us, pid) = (start.at_us, start.pid);
                writeln!(
                    f,
                    "start volume={volume} incarnation={incarnation} at_us={at_us} pid={pid}"
                )?;
            }
        }
        let Some(end) = &self.end else {
            return writeln!(f, "no end");
        };
        let (volume, incarnation, at_us) = (end.volume.as_str(), end.incarnation.get(), end.at_us);
        let waited = match end.waited {
            Waited::Exit(code) => format!("exit={code}"),
            Waited::Signal(signal) => format!("signal={signal}"),
        };
        let label = match &end.label {
            EndLabel::Known(label) => word(*label),
            EndLabel::Unknown(kept) => kept.as_str(),
        };
        writeln!(
            f,
            "end volume={volume} incarnation={incarnation} at_us={at_us} {waited} label={label}"
        )
    }
}

/// Reads the supervisor's record of the state directory `state` for its newest start and its newest end. It
/// takes no lock, so it reads beside a running supervisor, and follows no link at the record's name. It
/// reads the record's last [`TAIL_BYTES`] at the most: a tail that begins inside the record begins inside a
/// line, which is passed over.
///
/// # Errors
///
/// The error of the open, `NotFound` for a state directory with no record among them, of an entry there that
/// is no regular file, and of the read.
pub fn newest(state: &Path) -> io::Result<Reading> {
    within(state, TAIL_BYTES)
}

/// [`newest`] over the record's last `bound` bytes at the most.
pub(super) fn within(state: &Path, bound: u64) -> io::Result<Reading> {
    let mut record = HeldDirectory::regular_at(&state.join(RECORD_NAME), false)?;
    let from = record.metadata()?.len().saturating_sub(bound);
    record.seek(SeekFrom::Start(from))?;
    let mut tail = Vec::new();
    record.take(bound).read_to_end(&mut tail)?;
    let whole = match from {
        0 => &tail[..],
        _ => {
            let first = tail.iter().position(|byte| *byte == b'\n');
            first.map_or(&[][..], |feed| &tail[feed + 1..])
        }
    };
    Ok(read(whole))
}
