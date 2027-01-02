//! The gated owner's record of the puts and invalidations it ends: `cell-endings.<start>` in the state
//! directory, one JSON line for each end. A line states what the end held ahead of its fold into the channel's
//! `acked`, `refused` or `error`: the ending's own word, a failed put's status number as the client took it
//! from the owner, and the stage the put had reached. When a line is written is the serving turn's to say:
//! LINE-BEHIND-CHANNEL of `owner`.
//!
//! Invariants:
//!
//! - ARMED-ONLY: a tenure whose start's words arm no record holds no [`Record`]: its serving turn builds no
//!   line and creates no file.
//! - LINE-AN-END: an armed serving turn hands [`Record::ended`] each fill and invalidation it settles, in the
//!   order of the ends, and one its poll ended where it returns the operations' fault ahead of the settle, and
//!   [`Record::written`] appends and syncs their lines at the turn's end. `seq` counts the lines from 0, and
//!   `arrival` counts the requests of one operation, key and version from 1.
//! - NULL-NOT-ZERO: a member with no value is `null`: `status` beside every ending but `failed`, `phase`
//!   beside every end but that of a put the client admitted, and `turn_us` where the cell's clock gave none.
//! - LATCH: behind a line that was not appended and synced the record takes no later line of its tenure, and
//!   [`Record::latched`] states the cause. A journal that unwinds latches the record as one that fails does.
//!   The file may end in the line that latched it: whole behind a sync that failed, in part behind an append
//!   that did. So a whole last line shows no sync that passed, and the file holds no mark of a latch.
//! - READ-AS-WRITTEN: [`read`] returns each whole line as written and says whether a cut line stands behind
//!   them. It refuses a line that holds a member outside [`Line`], and joins no line to anything. It takes a
//!   regular file of at most [`RECORD_LIMIT`] bytes, follows no link at the record's name and waits on no
//!   FIFO there.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::super::cell::exercise::record_name;
use super::super::cell::ops::Request;
use super::super::cell::owner::FORM;
use super::super::cell::state;
use super::hold::Journal;
use crate::net::UploadOutcome;

/// The kind of the record's name: the start of ordinal `n` writes `cell-endings.<n>`.
const KIND: &str = "endings";

/// How a fill or an invalidation ended, ahead of the fold into the channel's outcome. The first four are the
/// client's ends of a put and the next four the operations' own; `Acked` is an invalidation's, and `Unstarted`
/// is the end of a request at its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ending {
    Published,
    /// The owner refused the put with this status number.
    Failed(u16),
    NotStarted,
    Unknown,
    /// The wait passed ahead of the client's admission of a put, or over an invalidation with no acknowledgment.
    /// An invalidation's frames may have reached the owner: the word states no acknowledgment, not that the
    /// owner applied nothing.
    Late,
    /// The client refused the call. For a put it is the one call, so no frame of the put was sent. For an
    /// invalidation it is the last send, the first or a resend: an earlier send may have reached the owner.
    Unsent,
    /// The client still held the put one backstop past its wait.
    Cancelled,
    /// The client refused the put's prepare or supply.
    Shape,
    Acked,
    /// The request ended at its start, with no frame sent.
    Unstarted,
}

impl Ending {
    /// The client's end of a put, a failed put's status as its 16-bit number.
    pub(super) fn uploaded(outcome: UploadOutcome) -> Self {
        match outcome {
            UploadOutcome::Published => Self::Published,
            UploadOutcome::Failed(status) => Self::Failed(status as u16),
            UploadOutcome::NotStarted => Self::NotStarted,
            UploadOutcome::Unknown => Self::Unknown,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Published => "published",
            Self::Failed(_) => "failed",
            Self::NotStarted => "not-started",
            Self::Unknown => "unknown",
            Self::Late => "late",
            Self::Unsent => "unsent",
            Self::Cancelled => "cancelled",
            Self::Shape => "shape",
            Self::Acked => "acked",
            Self::Unstarted => "unstarted",
        }
    }

    fn status(self) -> Option<u16> {
        match self {
            Self::Failed(status) => Some(status),
            _ => None,
        }
    }
}

/// The stage a put the client admitted had reached at its end, by what the client had taken of it. A stage
/// states the client's side alone: `Reserve` does not show that the owner received the PREPARE, and `Data`
/// shows that the owner's READY reached the client, which takes no fragment ahead of it, and not that the
/// owner took a fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    /// No PREPARE taken.
    Begin,
    /// The PREPARE taken and no fragment: the owner's reservation or priming.
    Reserve,
    /// A fragment taken: the data or the publication.
    Data,
}

impl Phase {
    /// The stage of a fill by what the operations hold of it: whether the client admitted the put, whether it
    /// took the put's PREPARE, and the index of the fill's next fragment, which passes 0 once the client took
    /// one. `None` for a put the client did not admit, whose stage the operations cannot tell.
    pub(super) fn of(admitted: bool, prepared: bool, next: u32) -> Option<Self> {
        match (admitted, prepared, next) {
            (false, ..) => None,
            (true, false, _) => Some(Self::Begin),
            (true, true, 0) => Some(Self::Reserve),
            (true, true, _) => Some(Self::Data),
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Begin => "begin",
            Self::Reserve => "reserve",
            Self::Data => "data",
        }
    }
}

/// What the operations keep of one fill or invalidation at its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Ended {
    pub(super) request: Request,
    pub(super) ending: Ending,
    pub(super) phase: Option<Phase>,
}

/// One line of the record, its members in the order of the type. `session` is the tenure's, `seq` the line's
/// place in its record, `status` the owner's number beside `failed`, and `turn_us` the reading of the cell's
/// clock that the serving turn took behind its poll of the operations: on a cell `CLOCK_MONOTONIC` in
/// microseconds, one reading a turn that each end of the turn shares. It is no reading of the turn clock that
/// the open record's `first_publish` states under the same name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Line {
    pub(super) form: u64,
    pub(super) run: String,
    pub(super) cycle: u64,
    pub(super) start: u64,
    pub(super) session: u64,
    pub(super) seq: u64,
    pub(super) op: String,
    pub(super) key: u64,
    pub(super) version: u64,
    pub(super) arrival: u64,
    pub(super) ending: String,
    pub(super) status: Option<u16>,
    pub(super) phase: Option<String>,
    pub(super) turn_us: Option<u64>,
}

/// Creates the journal of a record at a name in a directory. A unit's tenure is given [`filed`].
pub(crate) type Create<'c> = dyn Fn(&Path, &str) -> io::Result<Box<dyn Journal>> + 'c;

/// The record's file. The writes record's file in `hold` is its twin, which holds its name to its file ahead
/// of each append; this one appends to the file it holds, whatever its name holds since.
pub(super) struct Appender(pub(super) File);

impl Journal for Appender {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.write_all(bytes)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.0.sync_data()
    }
}

/// `filed` creates the record `name` in `dir` at mode 0600 and syncs the directory, so the record's entry is on
/// stable storage ahead of its first line.
///
/// # Errors
///
/// `AlreadyExists` where an entry stands at the name, and the error of the open or of the directory's sync; a
/// file created ahead of a failed sync stays.
pub(super) fn filed(dir: &Path, name: &str) -> io::Result<Box<dyn Journal>> {
    let file = std::fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(dir.join(name))?;
    state::sync_directory(dir)?;
    Ok(Box::new(Appender(file)))
}

/// The record of one tenure's endings: what each line states of its tenure, the lines built since the last
/// write, and the journal that the tenure's first line creates.
pub(super) struct Record {
    dir: PathBuf,
    name: String,
    run: String,
    cycle: u64,
    start: u64,
    session: u64,
    seq: u64,
    /// The requests the tenure was handed of each operation, key and version.
    arrivals: BTreeMap<(&'static str, u64, u64), u64>,
    built: Vec<String>,
    journal: Option<Box<dyn Journal>>,
    latched: Option<String>,
}

impl Record {
    /// The record in `dir` of the start `start` of `run` and `cycle`, whose tenure serves under `session`. It
    /// creates no file: the tenure's first line does.
    pub(super) fn new(dir: &Path, (run, cycle): (&str, u64), start: u64, session: u64) -> Self {
        Self {
            dir: dir.to_path_buf(),
            name: record_name(KIND, start),
            run: run.to_owned(),
            cycle,
            start,
            session,
            seq: 0,
            arrivals: BTreeMap::new(),
            built: Vec::new(),
            journal: None,
            latched: None,
        }
    }

    /// `ended` builds the line of an end that a serving turn settled at the cell clock's reading `turn_us`,
    /// for the next [`Record::written`]. A latched record builds none.
    pub(super) fn ended(&mut self, ended: Ended, turn_us: Option<u64>) {
        if self.latched.is_some() {
            return;
        }
        let Request {
            op, key, version, ..
        } = ended.request;
        let arrival = self.arrivals.entry((op.word(), key, version)).or_insert(0);
        *arrival += 1;
        let line = Line {
            form: FORM,
            run: self.run.clone(),
            cycle: self.cycle,
            start: self.start,
            session: self.session,
            seq: self.seq,
            op: op.word().to_owned(),
            key,
            version,
            arrival: *arrival,
            ending: ended.ending.word().to_owned(),
            status: ended.ending.status(),
            phase: ended.phase.map(|phase| phase.word().to_owned()),
            turn_us,
        };
        self.seq += 1;
        self.built.push(super::instants::line(&line));
    }

    /// `written` appends the lines built since its last call, each synced ahead of the next, through the
    /// journal that `create` makes at the tenure's first line. A line that is not appended and synced, the
    /// first where its journal is not created, latches the record: the lines built behind it are dropped, and
    /// what the journal took of the line stands in the file. A creation, an append or a sync that unwinds
    /// latches the record as a failed one does, so the record's file ends no turn; an unwind out of a
    /// destructor during that unwind still ends the process.
    pub(super) fn written(&mut self, create: &Create<'_>) {
        for line in self.built.drain(..) {
            let journal = self.journal.take();
            let (dir, name) = (&self.dir, &self.name);
            let synced = crate::storage::contain(move || {
                let mut journal = match journal {
                    Some(journal) => journal,
                    None => create(dir, name)?,
                };
                journal.append(line.as_bytes())?;
                journal.sync().map(|()| journal)
            });
            let cause = match synced {
                Ok(Ok(journal)) => {
                    self.journal = Some(journal);
                    continue;
                }
                Ok(Err(error)) => format!("{:?}", error.kind()),
                Err(_) => "its journal unwound".to_owned(),
            };
            self.latched = Some(format!(
                "{name}: {cause}; the record takes no later line of this tenure"
            ));
            return;
        }
    }

    /// Why the record took no later line, and `None` for a record that took each line handed to it.
    pub(super) fn latched(&self) -> Option<&str> {
        self.latched.as_deref()
    }
}

/// A record as [`read`] takes it: its whole lines in the file's order, and whether bytes with no line feed
/// stand behind them: what a cut tenure or an append that failed left of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Read {
    pub(super) lines: Vec<Line>,
    pub(super) cut: bool,
}

/// The most bytes of a record that [`read`] takes: more than 700,000 lines of the longest form. The bound is
/// the reader's alone. The writer holds a record to no length, and a record past the bound is refused, not
/// read as a cut one.
const RECORD_LIMIT: usize = 256 << 20;

/// `read` reads the record of the start `start` in `dir`. It returns `None` where no entry stands at the
/// record's name: the start's words armed no record, its tenure ended no fill and no invalidation, or the
/// record's file was not created.
///
/// # Errors
///
/// `read` names the record and none of its text: for an entry that is no regular file of at most
/// [`RECORD_LIMIT`] bytes, a link and a FIFO among those, for one it cannot read, and for a whole line that
/// is no JSON object of [`Line`]'s members, a line with a member outside them among those.
pub(super) fn read(dir: &Path, start: u64) -> Result<Option<Read>, String> {
    read_within(dir, start, RECORD_LIMIT)
}

/// [`read`] under a bound of `limit` bytes.
pub(super) fn read_within(dir: &Path, start: u64, limit: usize) -> Result<Option<Read>, String> {
    let name = record_name(KIND, start);
    let bytes = match state::read_bounded(dir, &name, limit) {
        Ok(Some(bytes)) if bytes.len() <= limit => bytes,
        Ok(Some(_)) => return Err(format!("{name} passes {limit} bytes")),
        Ok(None) => return Ok(None),
        Err(error) => return Err(format!("{name}: {:?}", error.kind())),
    };
    let feed = |byte: &u8| *byte == b'\n';
    let whole = bytes.iter().rposition(feed).map_or(0, |last| last + 1);
    let lines = (bytes[..whole].split_inclusive(feed).enumerate())
        .map(|(at, line)| {
            // The typed decode alone would take an array of the members' values in their order as well.
            let object = line.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{');
            let line = object.then(|| serde_json::from_slice(line).ok()).flatten();
            line.ok_or_else(|| format!("{name}: line {} is no line of the record", at + 1))
        })
        .collect::<Result<Vec<Line>, String>>()?;
    Ok(Some(Read {
        lines,
        cut: whole < bytes.len(),
    }))
}
