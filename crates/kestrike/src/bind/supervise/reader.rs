//! The reader of the supervisor's record: what an operator's `status` and a starter's check take from the
//! lines the shell wrote (`record`), and what an operator's `ends` takes from them and from the open file.
//!
//! Invariants owned by this module:
//!
//! - BYTES-IN: [`read`] and [`runs`] take the record's bytes and read no path, so a caller reads a record
//!   of this host's state directory ([`newest`], [`recorded`]) or one carried from another host alike.
//!   The bytes begin at the record's first byte or right behind a line feed: bytes that begin inside a
//!   line read the rest of that line as a line of its own.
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
//!   read.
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
//!   earlier start, and one that names another volume, is never returned.
//! - IMAGE-BY-PLACE: a start's digest is the one its own line states in the field's one place, the word
//!   behind `started=`, as 64 lowercase hexadecimal digits. A line with `unread` there, with another text
//!   there, or with no such field, as an earlier build wrote it, is a start with no digest. The command
//!   line's text neither supplies nor invalidates the digest: a line with no field whose command line
//!   holds the field's text is a start with no digest, and a line whose field states a digest reads as
//!   that digest whatever its command line holds. The reader carries no digest from one `start` line to
//!   another.
//! - RUNS-BY-ORDER: [`runs`] reads each `start` line as one child and gives it the `status` lines, the
//!   `line` lines under [`CUSTODY`] and the `end` line that stand behind it, ahead of the next whole `start`
//!   line, whether or not that line reads as a child, and name its volume and its incarnation. A child
//!   takes no line behind its `end` line.
//!   [`read`] takes a line behind a child's `end` line as it takes every line: a `status` or a `line`
//!   only where it names the newest start, an `end` whatever it names. [`runs`] compares no
//!   time and no two incarnations, as NEWEST-BY-ORDER states, so the child behind another in the list is
//!   the next whose `start` line reads, whatever boot wrote either line: a `start` line that does not
//!   read can stand between the two.
//! - ENDS-BY-ORDER: [`ends`] gives every `end` line of a record in the record's order, from the record's
//!   first byte to the length the record had at its open, as the line stands in the record, with no start
//!   asked for it and no time or incarnation compared between two of them. It reads the record as a stream
//!   and holds one line of it at a time, so a record of any length is read whole.
//! - CAUSE-BY-PLACE: a `cause` line is the text of the `end` line directly ahead of it, and of that line
//!   alone: the two stand with no line between them, a line the reader passes over among them, and state
//!   the same volume, incarnation and time. [`ends`] prints the text behind that end. A whole `end` line
//!   that does not read as the record's writer writes it, a whole `cause` line that does not, and a whole
//!   `cause` line that stands behind no such `end` line are refused with the byte they begin at: [`ends`]
//!   passes over none of them, where [`read`] and [`runs`] pass over each line they do not read.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fmt;
use std::fs::File;
use std::io::{self, BufRead, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::super::binder::{Trusted, escaped_path, owned};
use super::super::held_directory::HeldDirectory;
use super::child::LINE_BYTES;
use super::record::{LABELS, OPEN_NAME, RECORD_NAME, Waited, label_form, word};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, PHASES, Phase, WITHDRAWALS, Withdrawal};
use crate::host::incarnation::OPEN;
use crate::host::link::Incarnation;
use crate::version::{DIGEST, digest};

/// The most of a record's end that [`newest`] and [`recorded`] read, 16 MiB.
const TAIL_BYTES: u64 = 1 << 24;
/// The most kept lines of the newest start that a reading returns.
pub const KEPT_LINES: usize = 16;
/// The prefix of a custody line's text. A `line` line with it that names the newest start sets
/// [`Reading::custody`], and one that a child takes sets [`Run::custody`]. The two readers ask one
/// predicate of a line and take a start's lines by their own rules, so they differ over records that this
/// build's writer does not write. Behind a whole `start` line that [`read`] does not take as a start, it
/// goes on taking lines for the start ahead of it, and [`runs`] ends the child ahead at every whole
/// `start` line. Behind the `end` line of the newest start, [`read`] takes a custody line of that start
/// again, and [`runs`] gives a child no line behind its end.
pub const CUSTODY: &str = "custody ";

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

/// A `label=` word of the labels' form outside [`LABELS`], as its `end` line holds it. Only [`read`] and
/// [`runs`] make one.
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
    /// Whether a `line` line under [`CUSTODY`] names the newest start with no `end` line of that start
    /// behind it.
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
}

/// One child of a record (RUNS-BY-ORDER): what it keeps of its `start` line, which is the line's volume,
/// incarnation, time, process ID and digest (`start`), its tick and its command line, and what the lines
/// of that child behind it hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub start: Started,
    /// The clock tick since boot the child's process started in, and `None` where the line holds `none`.
    pub tick: Option<u64>,
    /// The child's command line as the line holds it, to the line's end.
    pub command: Vec<u8>,
    /// The phase of the child's last `status` line, and `None` for a child with none.
    pub phase: Option<Phase>,
    /// The time of the child's first `status` line, and `None` for a child with none.
    pub first_status_us: Option<u64>,
    /// The time of the child's last `status` line. The shell writes such a line for a first status and for
    /// a change, not for each status of a period, so this is the time of the child's last change of phase
    /// or of withdrawal label.
    pub last_status_us: Option<u64>,
    /// The time of the child's first `status` line of the phase `Serving`.
    pub serving_us: Option<u64>,
    /// Whether the child printed a line under [`CUSTODY`]: the record holds such a `line` line of the child
    /// behind its `start` line and ahead of its end. It stays set behind the child's `end` line, as the
    /// phase does, so a reader asks `end` for a child that still keeps its custody.
    pub custody: bool,
    /// The child's `end` line, and `None` while the record holds none behind its start.
    pub end: Option<Finished>,
}

/// The three fields every line carries, behind its kind.
struct Head {
    volume: VolumeId,
    incarnation: Incarnation,
    at_us: u64,
}

impl Head {
    /// Whether the line names the child of `start`: its volume and its incarnation.
    fn names(&self, start: &Started) -> bool {
        (start.volume, start.incarnation) == (self.volume, self.incarnation)
    }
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

/// The lines of `record` that count (WHOLE-LINES-ONLY): each line's kind, the three fields every line
/// carries, and the kind's own fields to the line's end. A line whose three fields do not read as the
/// writer writes them is given with no head and none of its own fields.
fn whole(record: &[u8]) -> impl Iterator<Item = (&[u8], Option<Head>, &[u8])> {
    record
        .split_inclusive(|byte| *byte == b'\n')
        .filter_map(|line| {
            // The part behind the last line feed is no line, and a part of a line that a write left ends in
            // a carriage return.
            let line = line.strip_suffix(b"\n")?;
            if line.ends_with(b"\r") {
                return None;
            }
            let mut parts = line.splitn(5, |byte| *byte == b' ');
            let kind = parts.next()?;
            let head = head(&mut parts);
            let own = match head {
                Some(_) => parts.next().unwrap_or_default(),
                None => &[],
            };
            Some((kind, head, own))
        })
}

/// Reads `record`, the bytes of a supervisor's record or of its end, which begin at the record's first
/// byte or right behind a line feed (BYTES-IN, NEWEST-BY-ORDER,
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
    };
    let mut kept = VecDeque::with_capacity(KEPT_LINES);
    // The label of the last tenure that withdrew so far, and whether a start stands behind the last end.
    let (mut withdrew, mut restarted) = (None, true);
    for (kind, head, own) in whole(record) {
        // A line whose three fields do not read is passed over.
        let Some(head) = head else {
            continue;
        };
        // Whether the line names the newest start so far.
        let names_start = reading.start.is_some_and(|start| head.names(&start));
        match kind {
            b"start" => {
                if let Some(start) = started(&head, own) {
                    reading.start = Some(start);
                    (reading.phase, reading.custody) = (None, false);
                    kept.clear();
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
                reading.custody |= keeps_custody(own);
                if let Some(text) = own.strip_prefix(b"text=") {
                    if kept.len() == KEPT_LINES {
                        kept.pop_front();
                    }
                    kept.push_back(Kept {
                        at_us: head.at_us,
                        text: text.to_vec(),
                    });
                }
            }
            b"end" => {
                if let Some(end) = finished(&head, own) {
                    reading.custody &= !names_start;
                    reading.end = Some(end);
                    reading.withdrawal = withdrew;
                    (reading.served, restarted) = (false, false);
                }
            }
            _ => {}
        }
    }
    reading.lines = kept.into();
    reading
}

/// Reads `record`, the bytes of a supervisor's record or of its end, which begin at the record's first
/// byte or right behind a line feed, for its children in the record's order
/// (BYTES-IN, RUNS-BY-ORDER, WHOLE-LINES-ONLY). Each whole line of the kind `start` ends the child ahead of
/// it, whether or not it reads: a `start` line whose three fields, process ID, start tick or command line
/// do not read as the writer writes them is no child, and the lines behind it are read for none. Between
/// the tick and the command a line holds the one field of its child's image digest, as the writer writes
/// it, or nothing, as an earlier build wrote it: a line with another word in that place is no child. A start
/// whose write left no whole line is no boundary: the lines behind that part are read for the child ahead
/// of it. A child takes no line behind its `end` line.
pub fn runs(record: &[u8]) -> Vec<Run> {
    children(record).0
}

/// [`runs`], and whether the record's last whole `start` line reads as the last child: false where that
/// line is no child, so that the children of the list are all older than the process that line started.
fn children(record: &[u8]) -> (Vec<Run>, bool) {
    let mut runs: Vec<Run> = Vec::new();
    // Whether the last whole `start` line is the last child of `runs`. The lines behind such a line are
    // read for that child while it has no end.
    let mut newest = true;
    for (kind, head, own) in whole(record) {
        if kind == b"start" {
            let begun = head.and_then(|head| begun(&head, own));
            newest = begun.is_some();
            runs.extend(begun);
            continue;
        }
        let Some(head) = head else {
            continue;
        };
        let open = |run: &&mut Run| newest && run.end.is_none() && head.names(&run.start);
        let Some(run) = runs.last_mut().filter(open) else {
            continue;
        };
        match kind {
            b"status" => {
                if let Some((phase, _)) = phased(own) {
                    run.first_status_us.get_or_insert(head.at_us);
                    run.last_status_us = Some(head.at_us);
                    run.phase = Some(phase);
                    if phase == Phase::Serving {
                        run.serving_us.get_or_insert(head.at_us);
                    }
                }
            }
            b"line" => run.custody |= keeps_custody(own),
            b"end" => {
                if let Some(end) = finished(&head, own) {
                    run.end = Some(end);
                }
            }
            _ => {}
        }
    }
    (runs, newest)
}

/// A `start` line as one child, from its head and its own fields: the process ID, the tick the process
/// started in or `none`, the digest's field where the line holds it, and the command line to the line's
/// end. The child's start holds the digest as [`started`] reads it (IMAGE-BY-PLACE). This read asks more
/// of a line than [`started`] does, so a line can be a start for [`read`] and no child for [`runs`]: the
/// tick is `none` or a number; the field's value is one of the two forms the writer writes, 64 lowercase
/// hexadecimal digits or the word `unread`, where [`started`] reads any other text there as no digest;
/// no other word stands between the tick and the command, and none is skipped; and the command holds
/// one byte or more. A line that fails one of them is no child, since the kill sends nothing over a line
/// that the record's writer does not write. A command of no bytes is refused for what the process table
/// shows: a command line of no bytes for a process that has ended and for a thread of the kernel, so the
/// kill's comparison of the command line would hold for either.
fn begun(head: &Head, own: &[u8]) -> Option<Run> {
    let start = started(head, own)?;
    let mut fields = own.splitn(3, |byte| *byte == b' ').skip(1);
    let tick = match value(&mut fields, "started=")? {
        "none" => None,
        tick => Some(tick.parse().ok()?),
    };
    let mut rest = fields.next()?;
    if let Some(stated) = rest.strip_prefix(DIGEST.as_bytes()) {
        let mut stated = stated.splitn(2, |byte| *byte == b' ');
        let image = std::str::from_utf8(stated.next()?).ok()?;
        if image != "unread" {
            digest(image)?;
        }
        rest = stated.next()?;
    }
    let command = rest.strip_prefix(b"command=")?.to_vec();
    if command.is_empty() {
        return None;
    }
    Some(Run {
        start,
        tick,
        command,
        phase: None,
        first_status_us: None,
        last_status_us: None,
        serving_us: None,
        custody: false,
        end: None,
    })
}

/// A `start` line from its head and its own fields: the process ID, and the digest where the line states
/// one in its place (IMAGE-BY-PLACE). The tick the process started in and the command line are not read.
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

/// Whether `own`, the own fields of a `line` line, are those of a child that keeps its custody: `text=` and
/// a text that opens with [`CUSTODY`]. [`read`] and [`runs`] both ask it, so the two say the same of one
/// line. Which lines a start takes is each reader's own rule, and [`CUSTODY`] states where the two differ.
fn keeps_custody(own: &[u8]) -> bool {
    let text = own.strip_prefix(b"text=");
    text.is_some_and(|text| text.starts_with(CUSTODY.as_bytes()))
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
    /// the last tenure that withdrew ahead of it, or `no end`; and the kept lines of the newest start. Each
    /// is one line with its line feed and the fields of the record's lines by their names; a phase and a
    /// label that the record does not state read `none`.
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
                let (waited, at_us) = (end.waited, end.at_us);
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

/// Reads the supervisor's record of the state directory `state` for its children ([`runs`]), as [`newest`]
/// reads it: with no lock, no link followed, and the record's last [`TAIL_BYTES`] at the most. It speaks
/// for those bytes alone: a child whose `start` line stands ahead of them is not given, and neither is one
/// whose `start` line is the first line of a tail that begins behind the record's first byte, which is
/// passed over whole or cut. Its caller runs
/// no reset of the state directory beside it.
///
/// # Errors
///
/// As [`newest`].
pub fn recorded(state: &Path) -> io::Result<Vec<Run>> {
    tail(state, TAIL_BYTES).map(|tail| runs(&tail))
}

/// [`newest`] over the record's last `bound` bytes at the most.
pub(super) fn within(state: &Path, bound: u64) -> io::Result<Reading> {
    tail(state, bound).map(|tail| read(&tail))
}

/// The newest child of the record in `state`, a hold of the state directory that `named` names. `None` for
/// a record with no
/// child ([`runs`]), and for one whose last whole `start` line reads as no child: the children ahead of
/// such a line are older than the process it started, and none of them is the newest. The record is the
/// directory's entry of the record's name, whatever the directory's path names by then, opened and read
/// as [`recorded`] opens and reads it: with no lock, no link followed at the name, and the record's last
/// [`TAIL_BYTES`] at the most, from behind the first line of a tail that begins behind the record's first
/// byte.
///
/// Behind the open and ahead of any byte read from it, the opened file is held to the rule of a state
/// directory's record ([`owned`], under the [`Trusted`] of the held directory): root or the directory's
/// owner owns it, and neither its group nor others can write it. The check reads the opened file's owner
/// and mode at that look, and no more: it says nothing of an owner or a mode the file had earlier, of
/// another name the file has, or of who wrote the bytes it holds. The caller signals the process this
/// record names, so it takes no record that fails the rule at the look. [`recorded`] and [`newest`]
/// hold no such rule: they read by the path and act on nothing.
///
/// # Errors
///
/// As [`newest`]; and `InvalidData` that carries [`Exposed`], with the record's path under `named`, its
/// owner and its mode, for a record that fails the rule.
pub(super) fn newest_run(state: &HeldDirectory, named: &Path) -> io::Result<Option<Run>> {
    let record = state.regular(OsStr::new(RECORD_NAME), false)?;
    let entry = record.metadata()?;
    if !owned(&entry, Trusted::of_held(state)?) {
        let (owner, mode) = (entry.uid(), entry.mode() & 0o7777);
        let path = named.join(RECORD_NAME);
        let exposed = Exposed { path, owner, mode };
        return Err(io::Error::new(io::ErrorKind::InvalidData, exposed));
    }
    let (mut runs, newest) = children(&last(record, TAIL_BYTES)?);
    Ok(runs.pop().filter(|_| newest))
}

/// The refusal of [`newest_run`] for a supervisor's record that fails the rule of a state directory's
/// record: the record's path under the name its caller gave the directory, its owner and its permission
/// bits. Its line is the tail of a line that names the supervisor's record, as the kill's refusal
/// prints it. The line is this module's own: the binder's refusal of the same rule names the mappings
/// record, which this record is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Exposed {
    pub(super) path: PathBuf,
    pub(super) owner: u32,
    pub(super) mode: u32,
}

impl fmt::Display for Exposed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { path, owner, mode } = self;
        let path = escaped_path(path);
        write!(
            f,
            "\"{path}\" is user {owner}'s, with mode {mode:04o}: a kill reads a record that root or its \
             state directory's owner owns and no other user can write"
        )
    }
}

impl std::error::Error for Exposed {}

/// The record's last `bound` bytes at the most. A tail that begins behind the record's first byte is given
/// from behind its first line feed: its first line is left out, a whole line among them where the tail
/// begins at a line's first byte, and a tail that holds no line feed gives nothing.
fn tail(state: &Path, bound: u64) -> io::Result<Vec<u8>> {
    last(
        HeldDirectory::regular_at(&state.join(RECORD_NAME), false)?,
        bound,
    )
}

/// [`tail`] over the opened `record`: one read of its last `bound` bytes and of no byte ahead of them, so
/// the read does not tell a first line that is whole from one that is cut.
fn last(mut record: File, bound: u64) -> io::Result<Vec<u8>> {
    let from = record.metadata()?.len().saturating_sub(bound);
    record.seek(SeekFrom::Start(from))?;
    let mut tail = Vec::new();
    record.take(bound).read_to_end(&mut tail)?;
    if from > 0 {
        let first = tail.iter().position(|byte| *byte == b'\n');
        tail.drain(..first.map_or(tail.len(), |feed| feed + 1));
    }
    Ok(tail)
}

/// The longest line of a record, with its line feed, that [`ends`] reads as an `end` line or as a `cause`
/// line: twice the bound of a line the shell takes from a child. The record's writer writes no longer one:
/// a cause's text is shorter than that bound, and the fields ahead of it are a volume's name and two
/// numbers.
const END_BYTES: usize = 2 * LINE_BYTES;

/// Why [`ends`] ended short of its last line. Its text names what was not read or not written: the
/// supervisor's record, the open file or the stream.
#[derive(Debug)]
pub enum Unshown {
    /// The state directory or the supervisor's record did not open or did not read, or the record holds a
    /// whole line that [`ends`] refuses (CAUSE-BY-PLACE).
    Record(io::Error),
    /// The open file did not open or did not read, or it does not hold one whole open line.
    Open(io::Error),
    /// The caller's stream refused a line. It can hold the lines ahead of that one.
    Output(io::Error),
}

impl fmt::Display for Unshown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Record(error) => write!(f, "the supervisor's record: {error}"),
            Self::Open(error) => write!(f, "the open file: {error}"),
            Self::Output(error) => write!(f, "standard output: {error}"),
        }
    }
}

impl std::error::Error for Unshown {}

/// Writes to `out` every `end` line of the supervisor's record in the state directory `state`, in the
/// record's order and as the record holds it, with ` cause=` and the text of the `cause` line directly
/// behind it where one stands there (ENDS-BY-ORDER, CAUSE-BY-PLACE), and behind them the open file's one
/// line: the newest open line that a child of the state directory printed, whichever child printed it and
/// whether its open was refused. A record with no `end` line gives none. A line of another kind, a line
/// that ends in a carriage return and the part behind the record's last line feed are passed over
/// (WHOLE-LINES-ONLY).
///
/// The call takes no lock and makes no entry. It holds the state directory by one descriptor and opens the
/// two entries in it for reading, each pinned and regular with no link followed
/// (`HeldDirectory::regular`), whatever the directory's path names by then. Both opens and the read of the
/// open file stand ahead of the first write to `out`, and the record is read behind them, to the length it
/// had at its open. The two are two reads and no one reading of the directory: a supervisor that runs
/// beside the call can have written an end or replaced the open file between them.
///
/// # Errors
///
/// [`Unshown`], which names the record, the open file or the stream. Behind [`Unshown::Open`] the call
/// wrote nothing; behind the other two `out` can hold the ends ahead of the fault.
pub fn ends(state: &Path, out: &mut dyn Write) -> Result<(), Unshown> {
    let held = HeldDirectory::open(state).map_err(Unshown::Record)?;
    let record = held.regular(OsStr::new(RECORD_NAME), false);
    let record = record.map_err(Unshown::Record)?;
    let open = held.regular(OsStr::new(OPEN_NAME), false).and_then(opened);
    let open = open.map_err(Unshown::Open)?;
    let length = record.metadata().map_err(Unshown::Record)?.len();
    let mut record = io::BufReader::new(record.take(length));
    // The `end` line that the next line can be the cause of, without its line feed, and its three fields.
    let mut last: Option<(Vec<u8>, Head)> = None;
    let (mut line, mut at) = (Vec::new(), 0_u64);
    loop {
        let began = at;
        let (took, longer) = taken(&mut record, &mut line).map_err(Unshown::Record)?;
        if took == 0 {
            break;
        }
        at += took;
        let refused = |what: &str| {
            let refused = format!("its line at byte {began} {what}");
            Unshown::Record(io::Error::new(io::ErrorKind::InvalidData, refused))
        };
        let unwritten = "does not read as the record's writer writes one";
        let read = match longer {
            None => whole(&line).next(),
            // A longer line counts where a shorter one does, and reads as no line of the writer's.
            Some([before, feed]) => (feed == b'\n' && before != b'\r').then(|| {
                let kind = line.split(|byte| *byte == b' ').next().unwrap_or_default();
                (kind, None, &[][..])
            }),
        };
        let ahead = last.take();
        match read {
            Some((b"end", head, own)) => {
                shown(out, ahead.as_ref(), None)?;
                let read = head.filter(|head| finished(head, own).is_some());
                let head =
                    read.ok_or_else(|| refused(&format!("is an `end` line and {unwritten}")))?;
                last = Some((line[..line.len() - 1].to_vec(), head));
            }
            Some((b"cause", head, own)) => {
                let text = own.strip_prefix(b"text=").filter(|text| !text.is_empty());
                let fields = |head: &Head| (head.volume, head.incarnation, head.at_us);
                let placed = match (&head, &ahead) {
                    (Some(head), Some((_, end))) => fields(end) == fields(head),
                    _ => false,
                };
                // The end ahead of a refused line is written as it stands, ahead of the refusal.
                shown(out, ahead.as_ref(), text.filter(|_| placed))?;
                if head.is_none() || text.is_none() {
                    return Err(refused(&format!("is a `cause` line and {unwritten}")));
                }
                if !placed {
                    let unplaced = "is a `cause` line directly behind no `end` line of its volume, its \
                                    incarnation and its time";
                    return Err(refused(unplaced));
                }
            }
            _ => shown(out, ahead.as_ref(), None)?,
        }
    }
    shown(out, last.as_ref(), None)?;
    out.write_all(&open).map_err(Unshown::Output)
}

/// Writes the `end` line `end`, which stands without its line feed, where there is one: with ` cause=` and
/// `cause` behind it where it has one, and its line feed.
fn shown(
    out: &mut dyn Write,
    end: Option<&(Vec<u8>, Head)>,
    cause: Option<&[u8]>,
) -> Result<(), Unshown> {
    let Some((end, _)) = end else {
        return Ok(());
    };
    let mut line = end.clone();
    if let Some(text) = cause {
        line.extend_from_slice(b" cause=");
        line.extend_from_slice(text);
    }
    line.push(b'\n');
    out.write_all(&line).map_err(Unshown::Output)
}

/// Takes the next line of `record` into `line`, with its line feed: its first [`END_BYTES`] bytes at the
/// most, with the rest of a longer line read and dropped. Returns the bytes the line took of the stream, 0
/// at the stream's end, and for a longer line its last two bytes.
fn taken(record: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<(u64, Option<[u8; 2]>)> {
    line.clear();
    let bound = u64::try_from(END_BYTES).unwrap_or(u64::MAX);
    record.by_ref().take(bound).read_until(b'\n', line)?;
    let mut took = u64::try_from(line.len()).unwrap_or(u64::MAX);
    if line.ends_with(b"\n") || line.len() < END_BYTES {
        return Ok((took, None));
    }
    let mut ends = [line[END_BYTES - 2], line[END_BYTES - 1]];
    loop {
        let rest = record.fill_buf()?;
        let feed = rest.iter().position(|byte| *byte == b'\n');
        let dropped = feed.map_or(rest.len(), |feed| feed + 1);
        for byte in &rest[..dropped] {
            ends = [ends[1], *byte];
        }
        record.consume(dropped);
        took += u64::try_from(dropped).unwrap_or(u64::MAX);
        if feed.is_some() || dropped == 0 {
            return Ok((took, Some(ends)));
        }
    }
}

/// The open file's bytes, where they are one whole open line as the record's writer puts it there
/// (OPEN-WHOLE of `record`): the open's tag, the volume and the incarnation as the incarnation's driver
/// writes them, text behind them, and one line feed as the file's last byte, inside the bound of a line
/// the shell takes.
///
/// # Errors
///
/// The read's error, and `InvalidData` for every other content, a file of no bytes among them.
fn opened(file: File) -> io::Result<Vec<u8>> {
    let mut whole = Vec::new();
    let bound = u64::try_from(LINE_BYTES + 2).unwrap_or(u64::MAX);
    file.take(bound).read_to_end(&mut whole)?;
    let line = whole.strip_suffix(b"\n");
    let line = line.filter(|line| line.len() <= LINE_BYTES && !line.contains(&b'\n'));
    let own = line.and_then(|line| line.strip_prefix(OPEN.as_bytes()));
    let formed = own.is_some_and(|own| {
        let mut words = own.splitn(3, |byte| *byte == b' ');
        let volume = value(&mut words, "volume=").and_then(VolumeId::new);
        let incarnation = value(&mut words, "incarnation=").and_then(|number| number.parse().ok());
        let incarnation = incarnation.and_then(Incarnation::new);
        let stated = words.next().is_some_and(|rest| !rest.is_empty());
        volume.is_some() && incarnation.is_some() && stated
    });
    match formed {
        true => Ok(whole),
        false => {
            let unformed = "it does not hold one whole open line";
            Err(io::Error::new(io::ErrorKind::InvalidData, unformed))
        }
    }
}
