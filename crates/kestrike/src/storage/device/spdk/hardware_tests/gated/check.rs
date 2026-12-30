//! The gated `check`: the cell's check, with its result's format version as text and, under an instant, the
//! verdict of the reading the cycle's second start made.
//!
//! Invariant:
//!
//! - ONE-RESULT: The case prints at most one `RESULT` line, the cell's object with its members. A status
//!   other than 0 of the cell's check passes through with no line. Under an instant, `ok` is true only where
//!   the cell's `ok` is true and [`reading::Report::verdict`] passes the reading of the start the cell
//!   judged: every fact of the reading passes, the unit the cycle's hold left reads as that hold
//!   requires, and no completed write under a landed hold stayed unjudged. A cycle that held no unit
//!   reads `check:held-unit`.
//! - ONE-DIRECTORY: Under an instant the case opens the state directory once, ahead of the cell's check, as
//!   the cell's check admits its own, and keeps that descriptor to the end of its judgment. It reads the last
//!   start, the cell's check report, the reading's report, the writes record, the trip record and the start
//!   and tenure records through that descriptor alone, whatever the configured path names later. It judges
//!   a reading only where
//!   the cell's own invocation was seen, by the seams the command hands it, to judge that directory and that
//!   start ([`Witness`]), and where [`tied`] ties both to the report the cell's check left; every other
//!   reading reads `check:reading`.
//! - ONE-ARM: The case observes the arm's word once ([`check_under`]) and hands that one value to the cell's
//!   check and to its own reader of the two words, so the verdict it prints was given under the arm it
//!   judged the reading by.
//! - CUT-PROVEN: A cycle that was cut inside its first start, at `activation-write` or `root-slot-write`,
//!   holds no pattern record, since its held owner opened nothing and no fill ran. The cell's check refuses
//!   a warm or cold open with no pattern record, and takes such a cycle only behind the proof this module
//!   hands it ([`held_ahead`]), read from the first start's records under the instant [`check_by`] admitted:
//!   the writes record of start 1, the trip record of its hold, that start's gated record as its owner
//!   writes it ahead of the open, no open of that start, and no record of it that states a serve. The proof
//!   reads the gated record once, and its answer is what that record states of the first start's store, its
//!   checkpoint note and whether its owner seeded it, by which the cell's check
//!   rules the second open. The proof reads those records through the directory the cell's check holds. The
//!   case's judgment reads the writes record, the trip record and the start and tenure records again through
//!   its own descriptor (ONE-DIRECTORY), and [`Witness`] and [`tied`] hold the two to one directory and
//!   start. The gated record, the status and the names the proof held empty are the proof's to establish: the
//!   case's judgment does not establish them again, and the cell's check reads some of those names for
//!   rules of its own, the earlier start's records for its clean stop among them.
//!   Behind the proof the cell's check credits no version of any key, so a hit fails the cycle,
//!   and the reading is judged as in every other cycle. Where the proof fails the cell's refusal stands,
//!   exit 2, and the case prints no line.

use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::Host;
use super::super::cell::commands::{
    self, Var, answering, own_euid, pinned, remote, state_held, told,
};
use super::super::cell::exercise::{Exercise, last_start, record_name, unpublished};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::measure::{clock_us, tagged};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::{Arm, Composition, Event, Opening};
use super::super::cell::state;
use super::super::cell::tools::Printed;
use super::commands::{judging, usage, written};
use super::hold::{Armed, PIECE};
use super::instant::{self, Instant};
use super::reading::{self, Start, UNREAD};
use super::status;
use super::takeover;

/// The gated check's command: [`check_for`] for the owner of the state directory that the cell's check
/// demands, root, and for the user and the host of the command's process, printing to standard output.
pub(crate) fn check_command(var: Var<'_>) -> i32 {
    check_for(var, (0, (own_euid(), &Host::system())), &mut Printed)
}

/// `check_for` is the wiring of the gated check's command, which the command and its cases run: [`check_under`]
/// over the cell's own check with its own seams, printing to `out`. `caller` is the user that must own the
/// state directory, then the effective user and the host of the caller, as the cell's check takes the three.
/// Each seam is the cell's own behind one note: from inside
/// the cell's invocation it notes the state directory that invocation holds ([`Witness::note`]), so the gated
/// check ties its judgment to the directory and the start the cell's check itself judged, and to no report
/// that another writer left. A cycle that a takeover's word arms is [`super::crash`]'s to judge: this wiring exits
/// 2 where the word is set, and where a start of the cycle was given a form ([`Witness::unarmed`]). The cell's
/// check also takes the instant that [`check_by`] admitted, as the
/// witness carries it, for the proof of a cycle that was cut inside its first start ([`held_ahead`]): the
/// wiring reads the instant's word no second time.
pub(crate) fn check_for(var: Var<'_>, caller: (u32, (u32, &Host)), out: &mut impl Write) -> i32 {
    if let Err(why) = takeover::unarmed(var) {
        return usage(&why);
    }
    let cell = |var: Var<'_>, printed: &mut Vec<u8>, seen: &Witness| {
        let base = Exercise::read(var).map(|exercise| exercise.base);
        let answers = listened(seen, base, answering);
        let calls = connected(seen, remote);
        let seams = (answers, calls);
        let instant = seen.instant;
        super::covered::checked(var, caller, seams, remote, instant, &mut clock_us, printed)
    };
    check_under(var, caller.0, cell, out)
}

/// `listened` puts two acts ahead of `listening`, the cell's seam behind a refused open. The cell's check runs that seam
/// or the one of [`connected`] behind its choice of the open and ahead of its first request and its report. The seam
/// notes the directory ([`Witness::note`]) and ends the check over a cycle of a takeover ([`Witness::unarmed`]).
pub(crate) fn listened(
    seen: &Witness,
    base: Result<Base, String>,
    listening: impl FnOnce(&Path) -> Result<bool, String>,
) -> impl FnOnce(&Path) -> Result<bool, String> {
    move |dir: &Path| {
        seen.note(dir);
        let state = dir.to_owned();
        seen.unarmed(base.map(|base| Base { state, ..base }))?;
        listening(dir)
    }
}

/// `connected` puts the two acts of [`listened`] ahead of `connect`, the cell's seam that gives its connection.
pub(crate) fn connected<C>(
    seen: &Witness,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
) -> impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String> {
    move |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        seen.note(&exercise.base.state);
        seen.unarmed(Ok(exercise.base.clone()))?;
        connect(exercise, pattern, opening)
    }
}

/// `check_under` is the one composition the command and its cases run: [`check_by`] over the cell's check
/// `cell`, with the arm's word observed once. The gated check reads the arm for what it judges by, a
/// reading or none ([`judging`]), and the cell's check reads it again for the rule of its verdict. Read
/// twice, the two could differ: under a control arm of the first read the case holds no directory and reads
/// no reading, and would print as its own the passing verdict that the cell's check gave under an event arm
/// of the second. So the composition observes the word here ([`instant::once`]) and hands the one value to
/// both: `cell` takes the words it reads from this function, and from no lookup of its own.
pub(crate) fn check_under(
    var: Var<'_>,
    owner: u32,
    cell: impl FnOnce(Var<'_>, &mut Vec<u8>, &Witness) -> i32,
    out: &mut impl Write,
) -> i32 {
    let var: Var<'_> = &instant::once(var, Reader::name(instant::ARM));
    check_by(var, owner, |printed, seen| cell(var, printed, seen), out)
}

/// What the cell's check of one invocation was seen to judge: the state directory it holds, by its device
/// and inode, and the last start that stood there with the digest of that start's record, as a seam of that
/// invocation found them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    dir: (u64, u64),
    ordinal: u64,
    launch: Option<String>,
}

/// The witness of one cell's check, which the seams the gated command hands that check fill from inside it.
/// `noted` holds nothing where no seam ran, and nothing an invocation can be tied by where two notes differ. `armed` is
/// the refusal of a cycle that a takeover arms. `instant` carries to the cell's check the instant the gated check
/// judges by, as [`check_by`] read it ahead of that check, so the command hands the one value on and reads the
/// instant's word no second time.
#[derive(Default)]
pub(crate) struct Witness {
    pub(crate) instant: Option<Instant>,
    noted: std::cell::RefCell<Option<Result<Seen, ()>>>,
    armed: std::cell::RefCell<Option<String>>,
}

impl Witness {
    /// `unarmed` holds the cycle in the directory of `base` to no form, up to its last start ([`takeover::judges`]). An
    /// owner states the form of its start ahead of its open record, so behind the check's choice of an open the form of
    /// that open's start stands. A refusal stays here, and [`check_by`] ends with 2 for it.
    ///
    /// # Errors
    ///
    /// The refusal of `base`, of the listing of the starts and of [`takeover::judges`].
    fn unarmed(&self, base: Result<Base, String>) -> Result<(), String> {
        let judged = base.and_then(|base| {
            let start = last_start(&base.state);
            let start = start.map_err(|error| format!("the starts: {:?}", error.kind()))?;
            takeover::judges(&base, start, None)
        });
        judged.inspect_err(|why| *self.armed.borrow_mut() = Some(why.clone()))
    }

    /// `note` notes what the cell's check judges through `dir`, the state directory its invocation holds:
    /// the directory's device and inode, its last start and the digest of that start's record. A note that
    /// does not read, and a second note that differs from the first, void the witness.
    pub(crate) fn note(&self, dir: &Path) {
        let noted = (std::fs::metadata(dir).ok())
            .zip(last_start(dir).ok())
            .map(|(meta, ordinal)| Seen {
                dir: (meta.dev(), meta.ino()),
                ordinal,
                launch: reading::launched(dir, ordinal),
            })
            .ok_or(());
        let mut held = self.noted.borrow_mut();
        *held = match held.take() {
            None => Some(noted),
            Some(first) if first == noted => Some(first),
            Some(_) => Some(Err(())),
        };
    }

    /// Whether the cell's check was seen to judge the directory and the start of `held`: the directory `held`
    /// keeps open, by its device and inode, with the start that stood last in it ahead of the cell's check
    /// and that start's record, by its digest.
    fn saw(&self, held: &Held) -> bool {
        let kept = held.dir.metadata().ok().map(|meta| Seen {
            dir: (meta.dev(), meta.ino()),
            ordinal: held.by.ordinal,
            launch: held.launch.clone(),
        });
        let noted = self.noted.borrow().clone().and_then(Result::ok);
        held.launch.is_some() && kept.is_some() && noted == kept
    }
}

/// `check_by` runs the cell's check `cell` with a buffer as its writer and prints the gated result to `out`.
/// It returns 2, with `cell` not run, for a word the check's reader of the instant refuses for this kind
/// ([`judging`]):
/// an arm's word that is neither of the two and, under the event arm, an instant's word that neither reader
/// takes, one that names no point of the kind, and a word of a crash's instant, which names no state for an
/// event check to judge by. Under the control arm that reader reads no instant's word, so a
/// word that ends a gated start there, by the crash's reader, ends no check. It returns 2 as well, with nothing printed,
/// where the witness found a cycle that a takeover arms, whatever `cell` returned. Elsewhere it returns the status of
/// `cell` where that is not 0, with nothing printed; and behind a status of 0 what [`judged`] returns. Under an
/// instant it holds the state directory of `owner` from ahead of `cell` to the end of its judgment
/// ([`Held::admitted`]). It hands `cell` a [`Witness`], which the cell's check fills from inside its own
/// invocation, and judges a reading only where that witness is of the held directory and start
/// ([`Witness::saw`]): a check report in the held directory shows that some check wrote there since the hold,
/// and the witness shows that this invocation judged there. The witness carries the instant read here to
/// `cell`.
pub(crate) fn check_by(
    var: Var<'_>,
    owner: u32,
    cell: impl FnOnce(&mut Vec<u8>, &Witness) -> i32,
    out: &mut impl Write,
) -> i32 {
    let instant = match judging(var) {
        Ok(instant) => instant,
        Err(why) => return usage(&why),
    };
    let held = instant.map(|instant| (instant, Held::admitted(var, owner)));
    let mut printed = Vec::new();
    let seen = Witness {
        instant,
        ..Witness::default()
    };
    let exit = cell(&mut printed, &seen);
    if let Some(why) = seen.armed.take() {
        return usage(&why);
    }
    match exit {
        0 => {
            let witnessed = |held: &&Held| seen.saw(held);
            let under = held
                .as_ref()
                .map(|(instant, held)| (*instant, held.as_ref().filter(witnessed)));
            judged(under, &printed, out)
        }
        exit => exit,
    }
}

/// `held_ahead` is the proof that the cycle's first start was held at `instant` ahead of its open, so that its
/// owner opened nothing and sent no act, as the records of the state directory of `exercise` give it: `None`
/// where they prove nothing, and with the proof what the first start's gated record states of that start's
/// store: the checkpoint note, which says whether the store named a checkpoint as the start began, and then
/// whether the start's owner seeded the store. The cell's check asks it where the
/// last start `last` left a warm or cold open record, `opening`, and no pattern record stands.
/// The proof is read from the first start's records, and from no missing record alone:
///
/// - the check's words name no event and the event arm, `instant` is a state whose write the open issues
///   and the hold keeps, `activation-write` or `root-slot-write`, and `last` is start 2 with a warm or cold
///   open of the gated owner;
/// - the writes record replays for start 2 ([`reading::record`]) under `instant`, under no point and with no
///   line past the exercise's bytes, as the record of start 1, whose start record stands with the digest
///   the header states and whose tenure record stands ([`written`]); its arming line states a payload that
///   begins inside the exercise's bytes, and it states no completed write, whole or failed, ahead of the
///   held one that covers a byte of that payload, which no start held ahead of its open issues;
/// - the trip record stands as a reader takes it, for the hold that the record's last line states
///   ([`reading::tripped`]), and the held write is a whole number of units: a shorter one is a part of the
///   unit its state names, which the proof does not credit as that unit;
/// - no entry stands at the name of start 1's open, ready, endings or check record, nor at the name of
///   start 2's endings record, where only a lookup that answers that no entry stands counts;
/// - the gated start's record of start 1 stands whole in the form its owner writes ahead of the open, by one
///   read: form 2 with a null `queue`, a `played` of the attachment listing's one word, no named checkpoint
///   beside a seeded store, the seed and the key count of the check's words and no first Publish
///   ([`unpublished`]);
///   and a status record of start 1, where one stands, reads, states no entry of the volume in either of
///   its two places and counts no answered request ([`status::unserved`]).
///
/// An endings record states ends. A tenure that its start's words arm for it writes a line for each fill and
/// invalidation it ends; an act in flight has none, and a latched writer can leave earlier lines or a part of
/// one. What the proof observes at start 2 is that no endings file stands, and no more: an armed tenure leaves
/// none where it ended no fill and no invalidation, where it was cut ahead of its first line and where it could
/// not create the file, and a tenure that was not armed leaves none.
///
/// The hold then stood ahead of the open, and the wrapper's record is latched from the hold's line on, so no
/// later command reached the device and no completion reached the cache. The took record, which the owner
/// writes behind its tenure record and ahead of the hold, and the end record of the interrupted unit may
/// stand.
pub(crate) fn held_ahead(
    instant: Instant,
    exercise: &Exercise,
    last: u64,
    opening: &Opening,
) -> Option<(bool, bool)> {
    let plain = (exercise.event, exercise.arm) == (Event::Plain, Arm::Event);
    let gated = matches!(opening.composition, Composition::Cache { .. });
    let opened = opening.open != Opened::Refused;
    if !(plain && gated && opened && last == 2 && instant.opens() && instant.keeps()) {
        return None;
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let by = Start {
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: last,
    };
    // No report ties this replay to a reading made under the exercise's bytes, so the proof holds the record's
    // lines to them itself.
    let Ok(replay) = reading::record(dir, &by, base.bytes) else {
        return None;
    };
    let writer = replay.header.ordinal;
    let recorded = replay.header.instant == instant
        && !replay.pointed
        && writer == 1
        && written(Armed::Later(instant, writer), base).is_ok();
    // No start held ahead of its open completed a write of the payload. Under an arming line whose payload
    // begins at or past the exercise's bytes no write of the exercise would be one, so that line proves nothing.
    let unfed = !replay.fed && (replay.regions).is_some_and(|(_, payload)| payload < base.bytes);
    let whole = |len: u32| len > 0 && (len as usize).is_multiple_of(PIECE);
    let absent = |kind: &str, ordinal: u64| {
        let entry = std::fs::symlink_metadata(dir.join(record_name(kind, ordinal)));
        matches!(entry, Err(error) if error.kind() == io::ErrorKind::NotFound)
    };
    // A status of start 1 may stand beside the cut, published ahead of the open. The proof reads it once.
    let unserved = status::unserved(dir, base, writer);
    let proven = recorded
        && unfed
        && matches!(reading::tripped(dir, &replay), Ok(Some(trip)) if whole(trip.len))
        && ["open", "ready", "endings", "check"]
            .into_iter()
            .all(|kind| absent(kind, writer))
        && absent("endings", last)
        && unserved;
    // The gated record is read once, here, and what it states of the store is the proof's answer.
    proven.then(|| unpublished(exercise, writer)).flatten()
}

/// The state directory a check under an instant holds across the cell's check and its own judgment, with the
/// start that stood last in it ahead of the cell's check, the digest of that start's record, and the file
/// that stood at that start's check report then.
pub(crate) struct Held {
    dir: File,
    by: Start,
    launch: Option<String>,
    report: Option<(u64, u64)>,
}

impl Held {
    /// `admitted` opens the state directory the words of `var` name, once, as the cell's check admits its own
    /// ([`state_held`]: a directory that is no link, of mode 0700, that `owner` owns), and reads through that
    /// descriptor the last start, the digest of its record and the file at its check report's name. `None`
    /// where the words that name the directory, the run and the cycle do not read, where the directory is not
    /// admitted, where its starts do not read, and where the lookup of the check report's name fails: a
    /// lookup that failed shows no absence.
    pub(crate) fn admitted(var: Var<'_>, owner: u32) -> Option<Self> {
        let reader = Reader(var);
        let dir = state_held(&reader.path("STATE").ok()?, owner).ok()?;
        let within = pinned(&dir);
        let by = Start {
            run: reader.run().ok()?,
            cycle: reader.number("CYCLE").ok()?,
            ordinal: last_start(&within).ok()?,
        };
        let launch = reading::launched(&within, by.ordinal);
        let report = filed(&within, by.ordinal).ok()?;
        Some(Self {
            dir,
            by,
            launch,
            report,
        })
    }
}

/// `filed` is the device and the inode of the regular file at the name of the check report of the start
/// `ordinal` in `dir`, or `None` where no entry stands there or the entry is no regular file.
///
/// # Errors
///
/// The lookup's error, where it is another than that no entry stands: it states nothing of the name.
pub(crate) fn filed(dir: &Path, ordinal: u64) -> io::Result<Option<(u64, u64)>> {
    match std::fs::symlink_metadata(dir.join(record_name("check", ordinal))) {
        Ok(meta) => Ok((meta.is_file()).then(|| (meta.dev(), meta.ino()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// `tied` holds the directory and the start of `held` to the ones the cell's check judged, by what that check
/// leaves: it judges the last start of the directory it holds and publishes the report `cell-check.<ordinal>`
/// there, with its run, its cycle, that ordinal and its result, ahead of its `RESULT` line. The tie stands
/// where the held directory's last start is still the one that stood ahead of the cell's check, by its
/// ordinal and by the digest of its start record, and that
/// start's check report there is another file than the one that stood then and states the held run, cycle
/// and ordinal with `result`, the object the cell's check printed. A publish replaces the entry with a file it
/// wrote while the earlier one stood, so a report that an earlier check left never passes as this check's.
/// A cell's check that judged another directory, or another start, leaves no such report in the held one, and
/// a start record put at the judged start's ordinal behind the hold is another start's.
fn tied(held: &Held, result: &Value) -> bool {
    let (dir, by) = (pinned(&held.dir), &held.by);
    if last_start(&dir).ok() != Some(by.ordinal) {
        return false;
    }
    if held.launch.is_none() || reading::launched(&dir, by.ordinal) != held.launch {
        return false;
    }
    let now = filed(&dir, by.ordinal).ok().flatten();
    let fresh = now.is_some_and(|file| Some(file) != held.report);
    let stated = (state::read(&dir, &record_name("check", by.ordinal)).ok())
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    fresh
        && stated.is_some_and(|report| {
            report["run"] == json!(by.run)
                && report["cycle"] == json!(by.cycle)
                && report["ordinal"] == json!(by.ordinal)
                && report["result"] == *result
        })
}

/// `judged` prints the gated result for the output `cell` of a cell's check that ended 0. A check under an
/// instant reads the cycle's reading in the directory it holds: `under` is its instant with what it held
/// ahead of the cell's check, or `None` under the control arm and with no instant, which read none. It returns
/// 0 for the lines printed and 1, with the reason told, where they are not.
pub(crate) fn judged(
    under: Option<(Instant, Option<&Held>)>,
    cell: &[u8],
    out: &mut impl Write,
) -> i32 {
    let read = under.map(|(instant, held)| match (held, stated(cell)) {
        (Some(held), Some(result)) => read(held, instant, &result),
        _ => Read::Missing,
    });
    match printed(cell, read.as_ref(), out) {
        Ok(()) => 0,
        Err(why) => {
            told(format_args!("{why}"));
            1
        }
    }
}

/// What a check under an instant reads of the cycle's reading.
pub(crate) enum Read {
    /// No report of a reading stands, the entry at its name does not read or is no report's line, the words
    /// that name the state directory, the run and the cycle do not read, the directory is not admitted, or
    /// the held directory and start are not tied to the ones the cell's check judged.
    Missing,
    /// The report that stands: its line, and the first fact of it that fails, or none.
    Stands {
        line: String,
        fact: Option<&'static str>,
    },
}

impl Read {
    fn fact(&self) -> Option<&'static str> {
        match self {
            Self::Missing => Some(UNREAD),
            Self::Stands { fact, .. } => *fact,
        }
    }
}

/// `read` reads the reading for the start the cell's check judged: the start of `held`, in the directory
/// `held` keeps, once [`tied`] ties both to the cell's check by its printed `result`. It reads the report
/// with the reads the reading kept behind its line, and replays the writes
/// record beside the report. The verdict is the report's own over that replay and the trip record of the
/// held directory ([`reading::Report::verdict`]): the comparison of the replay's plan with the kept reads,
/// the one the reading ran on them, with the report's line held to it, and behind it the fact of the unit
/// the cycle's hold left. A line
/// that states a whole reading over reads that show a piece of no admitted image reads
/// `check:completed-write`, and a report that keeps fewer reads than the replay's plan has pieces reads
/// `check:reading`. A failure of the completed writes reads `check:held-unit` only where it is the held
/// unit's alone: the unit does not read as its hold requires, and the comparison passes once each piece of
/// the unit is taken as that hold requires. Where those facts pass, a landed hold with a piece over a
/// completed write longer than that piece reads `check:completed-length`: the check judges
/// no such write. The record counts as one that does not
/// replay where the check does not admit it as the cycle's second start does, or where the report is not of
/// it: a record whose header states another instant than `instant`, the one the check's words name, or whose
/// writer left no start record or no tenure record, or another start record than the one the header states
/// by its digest, which both [`reading::record`] and [`written`] refuse; one that is not, by the digest of its
/// bytes, the record
/// the report states it replayed;
/// and a report that does not state the digest of the start
/// record that stands for its start, which another start of the same ordinal would have left. The kept
/// reads are bound to the same two digests by the report's own reader.
fn read(held: &Held, instant: Instant, result: &Value) -> Read {
    if !tied(held, result) {
        return Read::Missing;
    }
    let (dir, by) = (pinned(&held.dir), &held.by);
    let Ok(Some(report)) = reading::standing(&dir) else {
        return Read::Missing;
    };
    let base = Base {
        run: by.run.clone(),
        cycle: by.cycle,
        ..super::authority::based(dir.clone())
    };
    // The digest the report must state is the one the hold read ahead of the cell's check, which the tie has
    // just found standing still.
    let launch = &held.launch;
    // The reading that made the report held each line of the record to the bytes of its exercise; the check
    // holds the report to the record by its digest, and so takes the record's lines as that reading did.
    let replayed = reading::record(&dir, by, u64::MAX).ok().filter(|replay| {
        let writer = Armed::Later(instant, replay.header.ordinal);
        replay.header.instant == instant
            && !replay.pointed
            && written(writer, &base).is_ok()
            && report.writes.as_ref() == Some(&replay.sha256)
            && launch.is_some()
            && report.started == *launch
    });
    let fact = match &replayed {
        Some(replay) => report.verdict(by, &dir, replay),
        None => report.fact(by, None),
    };
    Read::Stands {
        line: report.line(),
        fact,
    }
}

/// The one line of `tag` in `text`, the output of the cell's check.
///
/// # Errors
///
/// The reason, where `text` holds no line of the tag or more than one.
fn lined<'t>(text: &'t str, tag: &str) -> Result<&'t str, String> {
    let mut lines = (text.lines()).filter_map(|line| line.strip_prefix(tag)?.strip_prefix(' '));
    let line = lines.next().filter(|_| lines.next().is_none());
    line.ok_or_else(|| format!("the cell's check printed no one {tag} line"))
}

/// `stated` is the result object of the one `RESULT` line in `cell`, the output of the cell's check, or `None`
/// where it holds no such line.
pub(super) fn stated(cell: &[u8]) -> Option<Value> {
    let result = lined(std::str::from_utf8(cell).ok()?, "RESULT").ok()?;
    serde_json::from_str(result).ok()
}

pub(crate) fn failed_as(result: &mut Value, rule: &str) {
    (result["ok"], result["reason_code"]) = (false.into(), rule.into());
    if let Some(members) = result.as_object_mut() {
        members.remove("order");
    }
}

/// `resulted` is the gated result for the cell's result object `cell`: the same members, with `format_version`
/// as its decimal text. Where the cell's `ok` is true and the reading has a failing `fact`, `ok` is false,
/// `reason_code` is that fact and `order` is left out. `None` for an object whose `format_version` is no whole
/// number or whose `ok` is no boolean.
pub(crate) fn resulted(cell: &Value, fact: Option<&str>) -> Option<Value> {
    let mut result = cell.clone();
    result["format_version"] = json!(cell["format_version"].as_u64()?.to_string());
    if let (true, Some(fact)) = (cell["ok"].as_bool()?, fact) {
        failed_as(&mut result, fact);
    }
    Some(result)
}

/// The tag of the line that states the report of the reading, `cell-reading`, behind a check's `CLOCK` line.
pub(crate) const READING_TAG: &str = "READING";

/// `printed` reads the `RESULT` and `CLOCK` lines of the cell's check from `cell` and writes the gated ones to
/// `out`: the `RESULT` line of [`resulted`], the cell's `CLOCK` line as it stands and, where a check under an
/// instant found a report, that report as one `READING` line.
/// `printed` copies each `INVALIDATED` line from `cell` to `out` after the `CLOCK` line.
///
/// # Errors
///
/// The reason, where `cell` holds no one line of each tag, where its result is no object [`resulted`] takes,
/// and where `out` fails.
pub(crate) fn printed(
    cell: &[u8],
    read: Option<&Read>,
    out: &mut impl Write,
) -> Result<(), String> {
    let text = std::str::from_utf8(cell).map_err(|_| "the cell's check printed no text")?;
    let (result, clock) = (lined(text, "RESULT")?, lined(text, "CLOCK")?);
    let result = (serde_json::from_str::<Value>(result).ok())
        .and_then(|cell| resulted(&cell, read.and_then(Read::fact)))
        .ok_or("the cell's result states no format version and verdict")?;
    let invalidated = super::super::cell::boundary::INVALIDATED;
    let mut stated =
        (text.lines()).filter_map(|line| line.strip_prefix(invalidated)?.strip_prefix(' '));
    let written = tagged(out, "RESULT", &result.to_string())
        .and_then(|()| tagged(out, "CLOCK", clock))
        .and_then(|()| stated.try_for_each(|line| tagged(out, invalidated, line)))
        .and_then(|()| match read {
            Some(Read::Stands { line, .. }) => tagged(out, READING_TAG, line.trim_end()),
            Some(Read::Missing) | None => Ok(()),
        });
    written.map_err(|error| format!("standard output: {:?}", error.kind()))
}
