//! The reader of the supervisor's record: what an operator's `status` and a starter's check take from the
//! lines the shell wrote (`record`).
//!
//! Invariants owned by this module:
//!
//! - BYTES-IN: [`read`] takes the record's bytes and reads no path, so a caller reads a record of this host's
//!   state directory ([`newest`]) or one carried from another host alike.
//! - NEWEST-BY-ORDER: the record is appended to, so the newest start and the newest end are the last `start`
//!   line and the last `end` line of the bytes, and what the reader says of a start or of an end it takes
//!   from the lines behind or ahead of that line. The reader compares no time, and an incarnation only to
//!   tell whose a `status` line or a `line` line is: the record holds no mark between two boots' lines, and
//!   the times and incarnations of two lines compare only within one boot (`record`). Within one
//!   incarnation a `line` or a `cut` line ahead of the `end` line can carry a later time than it, since the
//!   end's time is the reading right behind the wait.
//! - WHOLE-LINES-ONLY: the reader splits the record at the line feed alone. A line counts only where it ends
//!   in its line feed, does not end in a carriage return, and reads as the record's writer writes it: the
//!   three fields every line carries, in their order, and its kind's own. A part of a line that a write left
//!   stands on a line that ends in a carriage return (LINES-WHOLE of `record`), whatever its text reads as,
//!   and is passed over. So are the part behind the last line feed and a line of a kind the reader does not
//!   read: a `cut` and any kind a later writer adds.
//! - END-BY-FORM: every `end` line whose `label=` word matches the labels' form (`label_form` of `record`)
//!   is the end of its child. A word of [`LABELS`] reads as its label. Any other word of that form reads
//!   as [`EndLabel::Unknown`], which preserves the word, and its line is the newest end where it is the
//!   last `end` line (NEWEST-BY-ORDER).
//! - STATUS-BY-TABLE: a `status` line counts only where its phase, and its withdrawal label where it
//!   carries one, are names of the report's two tables as the reading build holds them. END-BY-FORM does
//!   not reach it: a `status` line under a name that a later build added is passed over, so the reading
//!   then holds the phase and the withdrawal label of the lines ahead of it. A record is therefore read
//!   with the build that wrote it or a later one.
//! - KEPT-LINES-OF-THE-NEWEST-START: the kept lines a reading returns are `line` lines that stand behind the
//!   newest start and name its volume and its incarnation, the newest [`KEPT_LINES`] of them. A line of an
//!   earlier start, and one that names another volume, is never returned among them.
//! - LAST-LINE-OF-THE-NEWEST-END: the line a reading returns beside the newest end ([`Reading::said`]) is
//!   the last `line` line under [`ENDED`] that stands between the `start` line of that end's child and its
//!   `end` line and names that child. So it is the line of that end and of no earlier one: a child that
//!   printed none, as one that a signal ended and one of a build before the copy, has none, whatever an
//!   earlier child printed. The reading prints it behind the `end` line where a later start stands, since
//!   the kept lines are then that later start's.
//! - IMAGE-BY-PLACE: a start's digest is the one its own line states in the field's one place, the word
//!   behind `started=`, as 64 lowercase hexadecimal digits. A line with `unread` there, with another text
//!   there, or with no such field, as an earlier build wrote it, is a start with no digest. The command
//!   line's text neither supplies nor invalidates the digest: a line with no field whose command line
//!   holds the field's text is a start with no digest, and a line whose field states a digest reads as
//!   that digest whatever its command line holds. The reader carries no digest from one `start` line to
//!   another.
//! - COMMAND-BY-PLACE: a start's command line is the text behind `command=` to the line's end, where that
//!   field stands in its one place: behind `pid=` and `started=`, and behind the digest's field where the
//!   line states one. The text is returned as the line holds it, the program and its words with a blank
//!   between each two, so it does not tell a blank inside a word from one between two words, and a line
//!   feed or a carriage return of a word stands in it as a blank (LINES-WHOLE of `record`). A `command=`
//!   in another place, as inside a command line, is no field.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use super::super::held_directory::HeldDirectory;
use super::record::{LABELS, RECORD_NAME, Waited, label_form, word};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, PHASES, Phase, WITHDRAWALS, Withdrawal};
use crate::host::link::Incarnation;
use crate::version::{DIGEST, digest};

/// The most of a record's end that [`newest`] reads, 16 MiB.
const TAIL_BYTES: u64 = 1 << 24;
/// The most kept lines of the newest start that a reading returns.
pub const KEPT_LINES: usize = 16;
/// A line with this prefix makes the reading report `KeepsCustody` for the rest of the start.
pub const CUSTODY: &str = "custody ";
/// The tag of the copy of its last line that a supervised `run` writes to its standard output: the line that
/// names its end, as its standard error took it (LAST-LINE-OF-THE-NEWEST-END).
pub const ENDED: &str = "ended ";

/// A `start` line: the child the shell started as `incarnation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Started {
    pub volume: VolumeId,
    pub incarnation: Incarnation,
    /// The boot clock's reading at which the shell wrote the line, in microseconds.
    pub at_us: u64,
    pub pid: u32,
    /// The SHA-256 of the image the child ran when its supervisor read it, as its line states it
    /// (IMAGE-BY-PLACE); `None` for a line that states `unread` or holds no such field.
    pub image: Option<[u8; 32]>,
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

/// A `line` line: a line of a child's standard output that the shell kept unread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// The boot clock's reading at which the shell wrote the line, in microseconds.
    pub at_us: u64,
    /// The line as the shell wrote it into the record, without its line feed.
    pub text: Vec<u8>,
}

/// What a record's bytes hold of its newest lines (NEWEST-BY-ORDER).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// The newest start, and `None` for a record with no `start` line.
    pub start: Option<Started>,
    /// The phase of the newest start's last `status` line, and `None` for a start with none.
    pub phase: Option<Phase>,
    /// Whether the newest start printed a line under [`CUSTODY`] and no `end` line names that start.
    pub custody: bool,
    /// The kept lines of the newest start, oldest first (KEPT-LINES-OF-THE-NEWEST-START).
    pub lines: Vec<Kept>,
    /// The newest end with its exit label, and `None` for a record with no `end` line.
    pub end: Option<Finished>,
    /// The withdrawal label of the last `status` line of the phase `Withdrawn` ahead of the newest end: the
    /// label of the last tenure that withdrew ahead of that end. `None` where no tenure withdrew ahead of it,
    /// where that status carried no label, and for a record with no end.
    pub withdrawal: Option<Withdrawal>,
    /// Whether a start behind the newest end reached the phase `Serving`: a `status` line of that phase
    /// stands behind that start and names it. A record with no end reads the same of its starts.
    pub served: bool,
    /// The copy of its last line that the newest end's child printed (LAST-LINE-OF-THE-NEWEST-END), and
    /// `None` where that child printed none and for a record with no end.
    pub said: Option<Kept>,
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

/// The label of `table` whose name, as the report's label table spells its variants, is `name`.
fn named<T: Copy + fmt::Debug>(table: &[T], name: &str) -> Option<T> {
    let spelled = |label: &&T| format!("{label:?}") == name;
    table.iter().find(spelled).copied()
}

/// The lines of `record` that count (WHOLE-LINES-ONLY), oldest first: each as its kind, the three fields
/// every line carries and the kind's own fields to the line's end.
fn lines(record: &[u8]) -> impl DoubleEndedIterator<Item = (&[u8], Head, &[u8])> {
    let mut lines: Vec<&[u8]> = record.split(|byte| *byte == b'\n').collect();
    // The part behind the last line feed is no line.
    lines.pop();
    lines.into_iter().filter_map(|line| {
        // A part of a line that a write left ends in a carriage return.
        if line.ends_with(b"\r") {
            return None;
        }
        let mut parts = line.splitn(5, |byte| *byte == b' ');
        let kind = parts.next()?;
        let head = head(&mut parts)?;
        Some((kind, head, parts.next().unwrap_or_default()))
    })
}

/// The newest start of `record` and its command line, by the rules [`read`] reads a start by (BYTES-IN,
/// NEWEST-BY-ORDER, WHOLE-LINES-ONLY, COMMAND-BY-PLACE): the last `start` line that counts, and the text
/// behind its `command=`, `None` for a line with no such field in its place.
pub fn read_start(record: &[u8]) -> Option<(Started, Option<&[u8]>)> {
    let starts = lines(record).filter(|(kind, ..)| *kind == b"start");
    let mut starts =
        starts.filter_map(|(_, head, own)| Some((started(&head, own)?, commanded(own))));
    starts.next_back()
}

/// Reads `record`, the bytes of a supervisor's record or of its end (BYTES-IN, NEWEST-BY-ORDER,
/// WHOLE-LINES-ONLY, KEPT-LINES-OF-THE-NEWEST-START).
pub fn read(record: &[u8]) -> Reading {
    let mut reading = Reading {
        start: None,
        phase: None,
        custody: false,
        lines: Vec::new(),
        end: None,
        withdrawal: None,
        served: false,
        said: None,
    };
    let mut kept = VecDeque::with_capacity(KEPT_LINES);
    // The copy of its last line that the newest start's child has printed so far.
    let mut last = None;
    // The label of the last tenure that withdrew so far, and whether a start stands behind the last end.
    let (mut withdrew, mut restarted) = (None, true);
    for (kind, head, own) in lines(record) {
        // Whether the line names the newest start so far: its volume and its incarnation.
        let names_start = reading.start.is_some_and(|start| {
            start.volume == head.volume && start.incarnation == head.incarnation
        });
        match kind {
            b"start" => {
                if let Some(start) = started(&head, own) {
                    reading.start = Some(start);
                    (reading.phase, reading.custody) = (None, false);
                    kept.clear();
                    last = None;
                    restarted = true;
                }
            }
            b"status" if names_start => {
                if let Some((phase, withdrawal)) = phased(own) {
                    reading.phase = Some(phase);
                    reading.served |= restarted && phase == Phase::Serving;
                    if phase == Phase::Withdrawn {
                        withdrew = withdrawal;
                    }
                }
            }
            b"line" if names_start => {
                if let Some(text) = own.strip_prefix(b"text=") {
                    reading.custody |= text.starts_with(CUSTODY.as_bytes());
                    let line = Kept {
                        at_us: head.at_us,
                        text: text.to_vec(),
                    };
                    if text.starts_with(ENDED.as_bytes()) {
                        last = Some(line.clone());
                    }
                    if kept.len() == KEPT_LINES {
                        kept.pop_front();
                    }
                    kept.push_back(line);
                }
            }
            b"end" => {
                if let Some(end) = finished(&head, own) {
                    reading.custody &= !names_start;
                    reading.end = Some(end);
                    reading.withdrawal = withdrew;
                    // An end that names another child than the newest start's has no line of its own here.
                    reading.said = last.take().filter(|_| names_start);
                    (reading.served, restarted) = (false, false);
                }
            }
            _ => {}
        }
    }
    reading.lines = kept.into();
    reading
}

/// A `start` line from its head and its own fields: the process ID, and the digest where the line states
/// one in its place (IMAGE-BY-PLACE). The tick the process started in is not read, and the command line is
/// [`commanded`]'s.
fn started(head: &Head, own: &[u8]) -> Option<Started> {
    let mut words = own.split(|byte| *byte == b' ');
    let pid = value(&mut words, "pid=")?.parse().ok()?;
    let ticked = value(&mut words, "started=");
    let stated = ticked.and_then(|_| value(&mut words, DIGEST));
    Some(Started {
        volume: head.volume,
        incarnation: head.incarnation,
        at_us: head.at_us,
        pid,
        image: stated.and_then(digest),
    })
}

/// The command line of a `start` line, from the line's own fields (COMMAND-BY-PLACE): the text behind
/// `command=` to the line's end, where that field is the third of them, or the fourth behind the digest's
/// field.
fn commanded(own: &[u8]) -> Option<&[u8]> {
    let mut fields = own.splitn(3, |byte| *byte == b' ');
    fields.next()?.strip_prefix(b"pid=")?;
    fields.next()?.strip_prefix(b"started=")?;
    let rest = fields.next()?;
    let rest = match rest.strip_prefix(DIGEST.as_bytes()) {
        Some(_) => rest.splitn(2, |byte| *byte == b' ').nth(1)?,
        None => rest,
    };
    rest.strip_prefix(b"command=")
}

/// The own fields of a `status` line: its phase, then the withdrawal label where the line carries one, each
/// by its name in the report's label table, and nothing behind them.
fn phased(own: &[u8]) -> Option<(Phase, Option<Withdrawal>)> {
    let mut words = own.split(|byte| *byte == b' ');
    let phase = named(PHASES, value(&mut words, "phase=")?)?;
    let withdrawal = match words.next() {
        None => None,
        Some(word) => {
            let name = std::str::from_utf8(word.strip_prefix(b"withdrawal=")?).ok()?;
            Some(named(WITHDRAWALS, name)?)
        }
    };
    words.next().is_none().then_some((phase, withdrawal))
}

/// An `end` line from its head and its own fields: its wait status, then a final `label=` word that
/// [`EndLabel::of`] accepts, and nothing behind them.
fn finished(head: &Head, own: &[u8]) -> Option<Finished> {
    let mut words = own.split(|byte| *byte == b' ');
    let (kind, number) = std::str::from_utf8(words.next()?).ok()?.split_once('=')?;
    let number = number.parse().ok()?;
    let waited = match kind {
        "exit" => Waited::Exit(number),
        "signal" => Waited::Signal(number),
        _ => return None,
    };
    let label = EndLabel::of(value(&mut words, "label=")?)?;
    words.next().is_none().then_some(Finished {
        volume: head.volume,
        incarnation: head.incarnation,
        at_us: head.at_us,
        waited,
        label,
    })
}

impl fmt::Display for Reading {
    /// The newest start with its latest phase, or `no start`; the newest end with the withdrawal label of
    /// the last tenure that withdrew ahead of it, or `no end`; behind an end whose child is not the newest
    /// start's, the copy of its last line that this child printed, where it printed one; and the kept lines
    /// of the newest start. Each is one line with its line feed and the fields of the record's lines by
    /// their names; a phase and a label that the record does not state read `none`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let spelled = |label: Option<&dyn fmt::Debug>| match label {
            Some(label) => format!("{label:?}"),
            None => "none".to_owned(),
        };
        match &self.start {
            None => writeln!(f, "no start")?,
            Some(start) => {
                let (volume, incarnation) = (start.volume.as_str(), start.incarnation.get());
                let (at_us, pid) = (start.at_us, start.pid);
                let phase = match self.custody {
                    true => "KeepsCustody".to_owned(),
                    false => spelled(self.phase.as_ref().map(|phase| phase as &dyn fmt::Debug)),
                };
                writeln!(
                    f,
                    "start volume={volume} incarnation={incarnation} at_us={at_us} pid={pid} phase={phase}"
                )?;
            }
        }
        match &self.end {
            None => writeln!(f, "no end")?,
            Some(end) => {
                let (volume, incarnation) = (end.volume.as_str(), end.incarnation.get());
                let waited = match end.waited {
                    Waited::Exit(code) => format!("exit={code}"),
                    Waited::Signal(signal) => format!("signal={signal}"),
                };
                let at_us = end.at_us;
                let label = match &end.label {
                    EndLabel::Known(label) => word(*label),
                    EndLabel::Unknown(kept) => kept.as_str(),
                };
                let withdrawal = self.withdrawal.as_ref();
                let withdrawal = spelled(withdrawal.map(|label| label as &dyn fmt::Debug));
                writeln!(
                    f,
                    "end volume={volume} incarnation={incarnation} at_us={at_us} {waited} label={label} \
                     withdrawal={withdrawal}"
                )?;
                // Behind a later start the kept lines are that start's, so the end's own line stands here.
                let later = (self.start).is_none_or(|start| {
                    start.volume != end.volume || start.incarnation != end.incarnation
                });
                if let Some(said) = self.said.as_ref().filter(|_| later) {
                    let (at_us, text) = (said.at_us, String::from_utf8_lossy(&said.text));
                    writeln!(
                        f,
                        "line volume={volume} incarnation={incarnation} at_us={at_us} text={text}"
                    )?;
                }
            }
        }
        let Some(start) = &self.start else {
            return Ok(());
        };
        let (volume, incarnation) = (start.volume.as_str(), start.incarnation.get());
        for kept in &self.lines {
            let (at_us, text) = (kept.at_us, String::from_utf8_lossy(&kept.text));
            writeln!(
                f,
                "line volume={volume} incarnation={incarnation} at_us={at_us} text={text}"
            )?;
        }
        Ok(())
    }
}

/// Reads the supervisor's record of the state directory `state` ([`read`]). It
/// takes no lock, so it reads beside a running supervisor, and follows no link at the record's name. It
/// reads the record's last [`TAIL_BYTES`] at the most. A tail that begins behind the record's first byte
/// is examined from behind its first line feed: its first line is passed over, a whole line among them
/// where the tail begins at a line's first byte, and a tail that holds no line feed gives no line.
///
/// # Errors
///
/// The error of the open, `NotFound` for a state directory with no record among them, of an entry there that
/// is no regular file, and of the read.
pub fn newest(state: &Path) -> io::Result<Reading> {
    within(state, TAIL_BYTES)
}

/// The newest start of the supervisor's record of the state directory `state`, with its command line
/// ([`read_start`]), over the part of the record that [`newest`] examines and by one read of it.
///
/// # Errors
///
/// As [`newest`].
pub fn newest_start(state: &Path) -> io::Result<Option<(Started, Option<Vec<u8>>)>> {
    let (tail, from) = examined(state, TAIL_BYTES)?;
    let newest = read_start(&tail[from..]);
    Ok(newest.map(|(start, command)| (start, command.map(<[u8]>::to_vec))))
}

/// [`newest`] over the record's last `bound` bytes at the most.
pub(super) fn within(state: &Path, bound: u64) -> io::Result<Reading> {
    let (tail, from) = examined(state, bound)?;
    Ok(read(&tail[from..]))
}

/// The record's last `bound` bytes at the most, and the place in them that a read examines them from: their
/// first byte where they begin at the record's first byte, and behind their first line feed, or their end
/// where they hold none, where they begin behind it.
fn examined(state: &Path, bound: u64) -> io::Result<(Vec<u8>, usize)> {
    let mut record = HeldDirectory::regular_at(&state.join(RECORD_NAME), false)?;
    let from = record.metadata()?.len().saturating_sub(bound);
    record.seek(SeekFrom::Start(from))?;
    let mut tail = Vec::new();
    record.take(bound).read_to_end(&mut tail)?;
    let whole = match from {
        0 => 0,
        _ => {
            let first = tail.iter().position(|byte| *byte == b'\n');
            first.map_or(tail.len(), |feed| feed + 1)
        }
    };
    Ok((tail, whole))
}
