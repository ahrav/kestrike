//! The sampled record of a loaded tenure's command table, `cell-table.<ordinal>` in the state directory, and
//! its judgment. A takeover's detach comes from the provider at no turn the owner chooses, so the owner of a
//! tenure whose load fills the table states the table as its turns read it, a line a period, and the judge
//! holds the last lines to the detach.
//!
//! Invariants:
//!
//! - LINE-AHEAD: a sample line is one whole append of a turn that read no end of the tenure. It reaches the
//!   file ahead of whatever ends the tenure behind that turn, and the owner does not sync it: the state
//!   directory stands on the host's system disk, which a detach of the volume does not reach, and the file's
//!   bytes outlive the owner's process. A host that loses its power may lose the last lines.
//! - CLOSING-BEFORE-END: the first turn that reads the tenure ending appends the closing line: its own
//!   reading, whether a stop was requested, and the window of the turns ahead of it, the ending turn's own
//!   reading left out. The record takes no line behind it.
//! - WINDOW: a line states, of the turns since the line before it, the lowest and the highest count of
//!   pending read commands and payload writes together, and the last turn's commands by kind with the free
//!   slots.
//! - BOUNDED: the record takes at most [`LINES`] sample lines and one closing line, so its text stays inside
//!   what its readers take.
//! - FULL-OR-VOID: [`judged`] returns `Ok` only for a record of the judged start whose closing line states no
//!   requested stop, a window that reached the count of the record's head, and an end at most [`AGE_US`]
//!   behind the window's last turn. Every other record is void: its reason opens with [`VOID`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::super::cell::exercise::record_name;
use super::super::cell::inputs::Base;
use super::super::cell::owner::FORM;
use super::super::cell::state;
use super::endings::Create;
use super::hold::Journal;
use super::load::Tally;
pub(crate) use super::point::VOID;
use crate::storage::VolumeReport;

/// The kind of the record's name: the start of ordinal `n` writes `cell-table.<n>`.
pub(crate) const KIND: &str = "table";
/// The turn clock's microseconds between two sample lines.
pub(crate) const PERIOD_US: u64 = 10_000;
/// The most microseconds of the turn clock between the closing window's last turn and the tenure's end that
/// [`judged`] admits: two periods.
pub(crate) const AGE_US: u64 = 2 * PERIOD_US;
/// The most sample lines a record takes ahead of its closing line: 20 s of a load. A window that falls due
/// behind them is dropped, and the closing line still states the last one.
pub(crate) const LINES: u32 = 2_000;

/// The record's first line: the tenure, and the count its table reads full at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Head {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(crate) session: u64,
    /// The read commands of the attach shape's read share, the writes its PUTs hold open, and the table's
    /// depth.
    pub(crate) reads: u32,
    pub(crate) writes: u32,
    pub(crate) depth: u32,
    period_us: u64,
}

/// The commands one turn read as issued and not ended: the read commands, the payload writes and the metadata
/// commands of the volume's report, the command table's pending and abandoned commands, and the table's
/// depth less those.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pending {
    pub(crate) reads: u64,
    pub(crate) writes: u64,
    pub(crate) metadata: u64,
    pub(crate) commands: u64,
    pub(crate) free: u64,
}

impl Pending {
    pub(super) fn of(report: &VolumeReport, commands: u64, depth: u32) -> Self {
        let left = |submitted: u64, done: u64, failed: u64| {
            submitted.saturating_sub(done.saturating_add(failed))
        };
        Self {
            reads: left(
                report.reads_submitted,
                report.reads_done,
                report.reads_failed,
            ),
            writes: left(
                report.writes_submitted,
                report.writes_done,
                report.writes_failed,
            ),
            metadata: left(
                report.metadata_submitted,
                report.metadata_done,
                report.metadata_failed,
            ),
            commands,
            free: u64::from(depth).saturating_sub(commands),
        }
    }

    /// The pending read commands and payload writes together, which the count is held to.
    fn held(&self) -> u64 {
        self.reads.saturating_add(self.writes)
    }
}

/// One line behind the head (WINDOW). The closing line holds `closing`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sample {
    /// The turn clock's readings of the window's first and last turn, and the count of its turns.
    pub(crate) from_us: u64,
    pub(crate) to_us: u64,
    pub(crate) turns: u64,
    pub(crate) low: u64,
    pub(crate) high: u64,
    pub(crate) last: Pending,
    pub(crate) load: Tally,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) closing: Option<Closing>,
}

/// What the turn that read the tenure ending states: its reading of the turn clock, and whether a stop of
/// the tenure was requested by then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Closing {
    pub(crate) ended_us: u64,
    pub(crate) stop_requested: bool,
}

/// What a serving turn shows the sampler.
pub(super) struct Seen {
    pub(super) now_us: u64,
    pub(super) pending: Pending,
    pub(super) load: Tally,
    /// Whether the turn read the tenure ending, and whether a stop of it was requested.
    pub(super) ending: bool,
    pub(super) stop_requested: bool,
}

/// The sampler of one loaded tenure. It creates the record at its first line.
pub(super) struct Sampler {
    dir: PathBuf,
    name: String,
    head: Head,
    journal: Option<Box<dyn Journal>>,
    window: Option<Sample>,
    /// The sample lines appended (BOUNDED).
    lines: u32,
    /// Whether the record takes no further line: its closing line stands, or a line did not append.
    done: bool,
}

impl Sampler {
    pub(super) fn new(
        dir: &Path,
        (run, cycle, ordinal, session): (&str, u64, u64, u64),
        (reads, writes, depth): (u32, u32, u32),
    ) -> Self {
        Self {
            dir: dir.to_path_buf(),
            name: record_name(KIND, ordinal),
            head: Head {
                form: FORM,
                run: run.to_owned(),
                cycle,
                ordinal,
                session,
                reads,
                writes,
                depth,
                period_us: PERIOD_US,
            },
            journal: None,
            window: None,
            lines: 0,
            done: false,
        }
    }

    /// One turn of a tenure whose load began (LINE-AHEAD, CLOSING-BEFORE-END, WINDOW).
    pub(super) fn turn(&mut self, seen: &Seen, create: &Create<'_>) {
        if self.done {
            return;
        }
        if seen.ending {
            let closing = Closing {
                ended_us: seen.now_us,
                stop_requested: seen.stop_requested,
            };
            if let Some(window) = self.window.take() {
                self.append(
                    &Sample {
                        closing: Some(closing),
                        ..window
                    },
                    create,
                );
            }
            self.done = true;
            return;
        }
        let held = seen.pending.held();
        let window = match self.window.take() {
            None => Sample {
                from_us: seen.now_us,
                to_us: seen.now_us,
                turns: 1,
                low: held,
                high: held,
                last: seen.pending,
                load: seen.load,
                closing: None,
            },
            Some(window) => Sample {
                to_us: seen.now_us,
                turns: window.turns.saturating_add(1),
                low: window.low.min(held),
                high: window.high.max(held),
                last: seen.pending,
                load: seen.load,
                ..window
            },
        };
        if window.to_us.saturating_sub(window.from_us) >= PERIOD_US {
            if self.lines < LINES {
                self.lines += 1;
                self.append(&window, create);
            }
            return;
        }
        self.window = Some(window);
    }

    /// `append` writes `sample` as one line, behind the head where the record has none yet. A line that
    /// does not append ends the record: the judge then finds no closing line.
    fn append(&mut self, sample: &Sample, create: &Create<'_>) {
        let journal = self.journal.take();
        let (dir, name, head) = (&self.dir, &self.name, &self.head);
        let line = super::instants::line(sample);
        let appended = crate::storage::contain(move || {
            let mut journal = match journal {
                Some(journal) => journal,
                None => {
                    let mut journal = create(dir, name)?;
                    journal.append(super::instants::line(head).as_bytes())?;
                    journal
                }
            };
            journal.append(line.as_bytes()).map(|()| journal)
        });
        match appended {
            Ok(Ok(journal)) => self.journal = Some(journal),
            Ok(Err(_)) | Err(_) => self.done = true,
        }
    }
}

/// `reached` is the first sample line of the record of the start `ordinal` in `dir` whose window reached
/// `count` pending read commands and payload writes, as its text, or `None` where no such line stands yet: no
/// record, a record of a head alone, and lines that all stand under the count.
///
/// # Errors
///
/// The reason, for a record that does not read, a line that is no sample, and a closing line with no such
/// window ahead of it: the tenure ended, and no later line comes.
pub(crate) fn reached(dir: &Path, ordinal: u64, count: u64) -> Result<Option<String>, String> {
    let name = record_name(KIND, ordinal);
    let text = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let text = text.unwrap_or_default();
    for line in text.split_inclusive('\n').skip(1) {
        // A line whose line feed is not written yet is read at the next look.
        let Some(whole) = line.strip_suffix('\n') else {
            break;
        };
        let sample: Sample = serde_json::from_str(whole)
            .map_err(|_| format!("{name} holds a line that is no sample"))?;
        if sample.high >= count {
            return Ok(Some(whole.to_owned()));
        }
        if sample.closing.is_some() {
            return Err(format!(
                "{name} is closed: the tenure ended ahead of a window that reached {count}"
            ));
        }
    }
    Ok(None)
}

/// What [`judged`] read of a record that shows a full table: the head, and the closing line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) head: Head,
    pub(crate) closing: Sample,
}

impl Shown {
    /// The microseconds of the turn clock between the closing window's last turn and the tenure's end.
    pub(crate) fn age_us(&self) -> u64 {
        let ended = self.closing.closing.map_or(0, |closing| closing.ended_us);
        ended.saturating_sub(self.closing.to_us)
    }
}

/// `judged` reads the record of the start `ordinal` in `dir` and holds it to FULL-OR-VOID, with `count` the
/// reads and the writes at which the rule's table reads full under the judging command's own words.
///
/// # Errors
///
/// A reason that opens with [`VOID`]: for no record, one that does not read, a first line that is no head
/// of this run, cycle and start or that states another count than `count`, a line that is no sample, no
/// closing line at the record's end, a closing line behind a requested stop, a closing window whose highest
/// count stands under the count, and an end more than [`AGE_US`] behind the window's last turn.
pub(crate) fn judged(
    dir: &Path,
    (base, ordinal): (&Base, u64),
    count: (u32, u32),
) -> Result<Shown, String> {
    let name = record_name(KIND, ordinal);
    let void = |why: String| format!("{VOID}: {name}: {why}");
    let text = state::read(dir, &name)
        .map_err(|error| void(format!("{:?}", error.kind())))?
        .ok_or_else(|| void("no record stands: the tenure's load never began".to_owned()))?;
    let mut lines = text.split_inclusive('\n');
    // A line counts where its line feed stands: a cut append is no line.
    fn stated(line: Option<&str>) -> Option<&str> {
        line.filter(|line| line.ends_with('\n'))
    }
    let head: Head = stated(lines.next())
        .and_then(|line| serde_json::from_str(line).ok())
        .ok_or_else(|| void("its first line is no head".to_owned()))?;
    let own = (head.form, head.run.as_str(), head.cycle, head.ordinal)
        == (FORM, base.run.as_str(), base.cycle, ordinal);
    if !own {
        return Err(void(
            "its head states another form, run, cycle or start".to_owned(),
        ));
    }
    if (head.reads, head.writes) != count {
        return Err(void(format!(
            "its head states a count of {} reads and {} writes, and the rule's count under this command's \
             words is {} and {}",
            head.reads, head.writes, count.0, count.1
        )));
    }
    let mut last = None;
    for line in lines {
        let sample: Option<Sample> =
            stated(Some(line)).and_then(|line| serde_json::from_str(line).ok());
        let sample =
            sample.ok_or_else(|| void("a line behind its head is no sample".to_owned()))?;
        if last
            .as_ref()
            .is_some_and(|before: &Sample| before.closing.is_some())
        {
            return Err(void("a line stands behind its closing line".to_owned()));
        }
        last = Some(sample);
    }
    let closing = last.filter(|sample| sample.closing.is_some());
    let Some((sample, closing)) =
        closing.and_then(|sample| Some((sample.clone(), sample.closing?)))
    else {
        return Err(void(
            "no closing line stands: the owner read no end of its tenure, or was ended ahead of the line"
                .to_owned(),
        ));
    };
    if closing.stop_requested {
        return Err(void(
            "its closing line states a requested stop: the tenure ended by no detach".to_owned(),
        ));
    }
    let full = u64::from(head.reads).saturating_add(u64::from(head.writes));
    if sample.high < full {
        return Err(void(format!(
            "its closing window states at most {} pending reads and payload writes, under the {full} at \
             which the table of {} slots reads full",
            sample.high, head.depth
        )));
    }
    let shown = Shown {
        head,
        closing: sample,
    };
    if shown.age_us() > AGE_US {
        return Err(void(format!(
            "the tenure's end stands {} us behind its closing window's last turn, past {AGE_US} us",
            shown.age_us()
        )));
    }
    Ok(shown)
}
