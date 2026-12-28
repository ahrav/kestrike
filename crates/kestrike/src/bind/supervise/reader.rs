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
//!   tell whose a `status` line, a `line` line or an `end` line is: the record holds no mark between two
//!   boots' lines, and the times and incarnations of two lines compare only within one boot (`record`).
//!   Within one incarnation a `line` or a `cut` line ahead of the `end` line can carry a later time than
//!   it, since the end's time is the reading right behind the wait.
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
//!   earlier start, and one that names another volume, is never returned.
//! - CHILD-BY-ID-AND-TICK: the record's writer can end ahead of its child's `end` line, and a phase is the
//!   last one a child published, so neither a phase nor a missing end says that a child runs.
//!   [`Reading::child`] says the newest start's child ended only where the newest end stands behind that
//!   start and names it, and says it runs only where a process table shows a process under the process ID
//!   and the start tick of that start's line. An ID and a tick compare within one boot, as the record's
//!   times do: the reading holds for a record that the table's host wrote in its present boot.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use super::super::held_directory::HeldDirectory;
use super::super::walk::leader_start_tick;
use super::record::{LABELS, RECORD_NAME, Waited, label_form, word};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, PHASES, Phase, WITHDRAWALS, Withdrawal};
use crate::host::link::Incarnation;

/// The most of a record's end that [`newest`] reads, 16 MiB.
const TAIL_BYTES: u64 = 1 << 24;
/// The most kept lines of the newest start that a reading returns.
pub const KEPT_LINES: usize = 16;

/// A `start` line: the child the shell started as `incarnation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Started {
    pub volume: VolumeId,
    pub incarnation: Incarnation,
    /// The boot clock's reading at which the shell wrote the line, in microseconds.
    pub at_us: u64,
    pub pid: u32,
    /// The clock tick since boot the child's process started in, and `None` where the line holds no tick:
    /// the shell writes `none` where the process table did not show the child.
    pub started: Option<u64>,
}

/// What a process table and the newest end say of the newest start's child (CHILD-BY-ID-AND-TICK).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Child {
    /// The table shows a process under the start's process ID and start tick.
    Runs,
    /// The newest end stands behind the start and names it: its supervisor read the child's end.
    Ended,
    /// The table shows no such process, and the newest end is none of the start's: no end of the child is
    /// recorded.
    Gone,
    /// The table does not say: the start's line holds no start tick, or the table does not show the process
    /// that reads it.
    Unread,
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
    /// Whether the newest end stands behind the newest start and names it: the end of that start's child.
    pub ended: bool,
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

/// Reads `record`, the bytes of a supervisor's record or of its end (BYTES-IN, NEWEST-BY-ORDER,
/// WHOLE-LINES-ONLY, KEPT-LINES-OF-THE-NEWEST-START).
pub fn read(record: &[u8]) -> Reading {
    let mut reading = Reading {
        start: None,
        phase: None,
        lines: Vec::new(),
        end: None,
        withdrawal: None,
        served: false,
        ended: false,
    };
    let mut kept = VecDeque::with_capacity(KEPT_LINES);
    // The label of the last tenure that withdrew so far, and whether a start stands behind the last end.
    let (mut withdrew, mut restarted) = (None, true);
    let mut lines: Vec<&[u8]> = record.split(|byte| *byte == b'\n').collect();
    // The part behind the last line feed is no line.
    lines.pop();
    for line in lines {
        // A part of a line that a write left ends in a carriage return.
        if line.ends_with(b"\r") {
            continue;
        }
        // The kind, the three fields every line carries, and the kind's own fields to the line's end.
        let mut parts = line.splitn(5, |byte| *byte == b' ');
        let kind = parts.next();
        let Some(head) = head(&mut parts) else {
            continue;
        };
        let own = parts.next().unwrap_or_default();
        // Whether the line names the newest start so far: its volume and its incarnation.
        let names_start = reading.start.is_some_and(|start| {
            start.volume == head.volume && start.incarnation == head.incarnation
        });
        match kind {
            Some(b"start") => {
                if let Some(start) = started(&head, own) {
                    reading.start = Some(start);
                    reading.phase = None;
                    reading.ended = false;
                    kept.clear();
                    restarted = true;
                }
            }
            Some(b"status") if names_start => {
                if let Some((phase, withdrawal)) = phased(own) {
                    reading.phase = Some(phase);
                    reading.served |= restarted && phase == Phase::Serving;
                    if phase == Phase::Withdrawn {
                        withdrew = withdrawal;
                    }
                }
            }
            Some(b"line") if names_start => {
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
            Some(b"end") => {
                if let Some(end) = finished(&head, own) {
                    reading.end = Some(end);
                    reading.withdrawal = withdrew;
                    reading.ended = names_start;
                    (reading.served, restarted) = (false, false);
                }
            }
            _ => {}
        }
    }
    reading.lines = kept.into();
    reading
}

/// A `start` line from its head and its own fields: the process ID, and the tick the process started in
/// where the next word holds one. The command line behind them is not read.
fn started(head: &Head, own: &[u8]) -> Option<Started> {
    let mut words = own.split(|byte| *byte == b' ');
    let pid = value(&mut words, "pid=")?.parse().ok()?;
    let started = value(&mut words, "started=").and_then(|tick| tick.parse().ok());
    Some(Started {
        volume: head.volume,
        incarnation: head.incarnation,
        at_us: head.at_us,
        pid,
        started,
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

impl Reading {
    /// What `table`, the root of a process table, and the newest end say of the newest start's child, and
    /// `None` for a record with no start (CHILD-BY-ID-AND-TICK). The start's own end is read ahead of the
    /// table. The table is read twice at the most: for the calling process's own entry, without
    /// which the table says nothing of another process, and for the child's. A process that has ended and
    /// that no parent has reaped still stands in the table.
    pub fn child(&self, table: &Path) -> Option<Child> {
        let start = self.start.as_ref()?;
        if self.ended {
            return Some(Child::Ended);
        }
        let Some(tick) = start.started else {
            return Some(Child::Unread);
        };
        if leader_start_tick(table, std::process::id()).is_none() {
            return Some(Child::Unread);
        }
        let shown = leader_start_tick(table, start.pid) == Some(tick);
        Some(if shown { Child::Runs } else { Child::Gone })
    }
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
                let phase = spelled(self.phase.as_ref().map(|phase| phase as &dyn fmt::Debug));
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
