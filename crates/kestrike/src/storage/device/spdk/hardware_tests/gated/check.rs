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
//! - ONE-DIRECTORY: The case opens the state directory once, ahead of the cell's check, as the cell's check
//!   admits its own, and under an instant it keeps that descriptor to the end of its judgment. It reads the last
//!   start, the cell's check report, the reading's report, the writes record, the trip record and the start
//!   and tenure records through that descriptor alone, whatever the configured path names later. It judges
//!   a reading only where
//!   the cell's own invocation was seen, by the seams the command hands it, to judge that directory and that
//!   start ([`Witness`]), and where [`tied`] ties both to the report the cell's check left; every other
//!   reading reads `check:reading`.
//! - ONE-ARM: The case observes the arm's word once ([`check_under`]) and hands that one value to the cell's
//!   check and to its own reader of the two words, so the verdict it prints was given under the arm it
//!   judged the reading by.
//! - NO-CRASH-CYCLE: The case gives no verdict over a cycle whose state directory holds a record of a crash
//!   exercise at a start's ordinal ([`crashless`]). Under either arm and with each word of an instant, or
//!   none, it lists those records through the descriptor of ONE-DIRECTORY ahead of the cell's check, so ahead
//!   of the ledger's open, of a refill, of a report and of a line, and exits 2 where one stands and where a
//!   listing does not read. The cell's check opens its state directory itself, so the seams the command hands
//!   it list the records once more, through the directory that the cell's own invocation holds and ahead of
//!   that check's first request ([`Witness::unarmed`]): a directory that the first look could not open or did
//!   not admit, and that the cell's check then holds, ends the case with 2 as well, behind the ledger's open
//!   and ahead of a refill, of a report and of a line.
//!   A directory with no such record passes this rule, which then states nothing of the cycle.
//! - ACKED-READ-BACK: Under the word `publication` of [`instant::BEHIND`] the case passes only where each put
//!   that the owner acknowledged ahead of the cut answered the cell's check with a hit ([`promised`]). Behind
//!   the cell's own failure and the facts of the reading, in their order, `ok` is false with `check:reading`
//!   where the record's hold was armed in another form than the words name ([`Held::formed`]), where the
//!   ledger holds a row that neither the tenure ahead of the cut nor this invocation wrote, and where no key's
//!   last row of that tenure is a fill: a cycle in which nothing was promised shows nothing. It is false with
//!   `check:missed-fill` where the check report that this invocation is tied to counts a missed fill. The
//!   count is that report's `missed_fills`, the cell's own, and no second one. The case prints what it found
//!   in one line `READBACK` behind its other lines; the `RESULT` object keeps the cell's members.

use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Reply};
use super::super::cell::commands::{
    self, Var, answering, own_euid, pinned, remote, state_held, told,
};
use super::super::cell::exercise::{Exercise, last_start, opening, record_name};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{self, Book, Ledger};
use super::super::cell::measure::{clock_us, tagged};
use super::super::cell::ops::Request;
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Pattern};
use super::super::cell::rules::{Opening, unwritten};
use super::super::cell::state;
use super::super::cell::tools::Printed;
use super::commands::{judging, usage, written};
use super::crash::{self, Reads, Tap};
use super::hold::{self, Armed, Form};
use super::instant::{self, Instant};
use super::instants::crashless;
use super::reading::{self, Start, UNREAD};
use super::takeover;

/// The gated check's command: [`check_under`] over the cell's own check with its own seams, for the owner of
/// the state directory that the cell's check demands. Each seam is the cell's own behind one note: from inside
/// the cell's invocation it notes the state directory that invocation holds ([`Witness::note`]), so the gated
/// check ties its judgment to the directory and the start the cell's check itself judged, and to no report
/// that another writer left. A cycle that a takeover's word arms is [`super::crash`]'s to judge: this command exits
/// 2 where the word is set, and where a start of the cycle was given a form ([`Witness::unarmed`]). A cycle
/// that holds a record of a crash exercise is that module's as well, and the command exits 2 ahead of the
/// cell's check where its state directory holds one ([`crashless`]), and from inside that check, ahead of its
/// first request, where the directory that the cell's check holds does ([`Witness::unarmed`]). The connection
/// that the cell's check reads through stands under the witness's tap ([`heard`]), which a check behind a
/// publication reads for what each key answered.
pub(crate) fn check_command(var: Var<'_>) -> i32 {
    checked_for(var, (0, (own_euid(), &Host::system())), &mut Printed)
}

/// `checked_for` is [`check_command`] for `caller`: the owner that the state directory must have, the user that runs the
/// command and its host. `out` takes the lines.
pub(crate) fn checked_for(var: Var<'_>, caller: (u32, (u32, &Host)), out: &mut impl Write) -> i32 {
    if let Err(why) = takeover::unarmed(var) {
        return usage(&why);
    }
    let cell = |var: Var<'_>, printed: &mut Vec<u8>, seen: &Witness| {
        let base = Exercise::read(var).map(|exercise| exercise.base);
        let answers = listened(seen, base, answering);
        let calls = heard(seen, connected(seen, remote));
        let seams = (answers, calls);
        super::covered::checked(var, caller, seams, remote, &mut clock_us, printed)
    };
    check_under(var, caller.0, cell, out)
}

/// `listened` puts two acts ahead of `listening`, the cell's seam behind a refused open. The cell's check runs that seam
/// or the one of [`connected`] behind its choice of the open and ahead of its first request and its report. The seam
/// notes the directory ([`Witness::note`]) and ends the check over a cycle of a takeover and over a cycle that holds a
/// record of a crash exercise ([`Witness::unarmed`]).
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

/// `heard` puts the witness's tap on the connection that `connect` gives the cell's check
/// ([`Witness::tapped`]). The tap hands each request on and each reply back unchanged.
pub(crate) fn heard<'w, C: Call>(
    seen: &'w Witness,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
) -> impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<Heard<'w, C>, String> {
    move |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        let call = connect(exercise, pattern, opening)?;
        Ok(seen.tapped(call, exercise.header(), (pattern, opening)))
    }
}

/// The connection of the cell's check under the witness's tap: the crash exercise's own ([`Tap`]), which
/// notes what each key answered its first read and each refill that the owner acknowledged.
pub(crate) struct Heard<'w, C>(Tap<'w, C>);

impl<C: Call> Call for Heard<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.0.call(request)
    }

    #[cfg(test)]
    fn refused_as(&self) -> Option<&str> {
        self.0.tapped().refused_as()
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
/// the refusal of a cycle that a takeover arms or that holds a record of a crash exercise.
#[derive(Default)]
pub(crate) struct Witness {
    noted: std::cell::RefCell<Option<Result<Seen, ()>>>,
    armed: std::cell::RefCell<Option<String>>,
    /// What the connection of the cell's check answered, as the tap on it noted ([`Witness::tapped`]).
    reads: std::cell::RefCell<Reads>,
    /// What that connection was made under: the ledger's header, the pattern, and the session of the judged
    /// start's open, or none behind a refused open.
    under: std::cell::RefCell<Option<(ledger::Header, Pattern, Option<u64>)>>,
}

impl Witness {
    /// `tapped` is `call`, the connection that the cell's check reads through, under the witness's tap, with
    /// what the connection was made under noted: the `header` of the exercise's ledger, the pattern and the
    /// open. The command's seam calls it once the cell's check has its connection ([`heard`]).
    pub(crate) fn tapped<'w, C: Call>(
        &'w self,
        call: C,
        header: ledger::Header,
        (pattern, opening): (&Pattern, &Opening),
    ) -> Heard<'w, C> {
        let session = (opening.session).filter(|_| opening.open != Opened::Refused);
        *self.under.borrow_mut() = Some((header, pattern.clone(), session));
        Heard(Tap::over(call, &self.reads, (pattern, opening)))
    }

    /// `unarmed` holds the cycle in the directory of `base` to no form, up to its last start ([`takeover::judges`]), and
    /// to no record of a crash exercise ([`crashless`]). An
    /// owner states the form of its start ahead of its open record, so behind the check's choice of an open the form of
    /// that open's start stands. The directory is the one that the cell's own invocation holds, so the listing of the
    /// crash exercise's records reads there what the cell's check judges, also where the first look of
    /// [`Held::admitted`] opened no directory. A refusal stays here, and [`check_by`] ends with 2 for it.
    ///
    /// # Errors
    ///
    /// The refusal of `base`, of the listing of the starts, of [`takeover::judges`] and of [`crashless`].
    fn unarmed(&self, base: Result<Base, String>) -> Result<(), String> {
        let judged = base.and_then(|base| {
            let start = last_start(&base.state);
            let start = start.map_err(|error| format!("the starts: {:?}", error.kind()))?;
            takeover::judges(&base, start, None)?;
            crashless(&base.state)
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
/// word that ends a gated start there, by the crash's reader, ends no check. Behind that reader it opens the
/// state directory of `owner` under either arm, with an instant or none, and returns 2, with `cell` not run,
/// where that directory holds a record of a crash exercise or a listing of those records does not read
/// ([`crashless`]). A directory that it cannot open is left to `cell`, whose own admission refuses it; where
/// `cell` opens and holds one all the same, its seams hold that directory to the same rule ahead of its first
/// request, and the witness keeps the refusal.
/// It returns 2 as well, with nothing printed,
/// where the witness found a cycle that a takeover arms or that holds a record of a crash exercise, whatever `cell`
/// returned. Elsewhere it returns the status of
/// `cell` where that is not 0, with nothing printed; and behind a status of 0 what [`judged`] returns. Under an
/// instant it holds the state directory of `owner` from ahead of `cell` to the end of its judgment
/// ([`Held::admitted`]). It hands `cell` a [`Witness`], which the cell's check fills from inside its own
/// invocation, and judges a reading only where that witness is of the held directory and start
/// ([`Witness::saw`]): a check report in the held directory shows that some check wrote there since the hold,
/// and the witness shows that this invocation judged there.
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
    // The word of a state's second form is refused here where it names no cycle, ahead of the look at the
    // state directory and of the cell's check.
    let behind = match instant::behind(var) {
        Ok(behind) => behind.is_some(),
        Err(why) => return usage(&why),
    };
    let held = match Held::admitted(var, owner) {
        Ok(held) => held.map(|held| Held { behind, ..held }),
        Err(why) => return usage(&why),
    };
    let held = instant.map(|instant| (instant, held));
    let mut printed = Vec::new();
    let seen = Witness::default();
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
            match behind {
                false => judged(under, &printed, out),
                true => judged_behind(under, &seen, &printed, out),
            }
        }
        exit => exit,
    }
}

/// The state directory a check under an instant holds across the cell's check and its own judgment, with the
/// start that stood last in it ahead of the cell's check, the digest of that start's record, and the file
/// that stood at that start's check report then.
pub(crate) struct Held {
    dir: File,
    by: Start,
    launch: Option<String>,
    report: Option<(u64, u64)>,
    /// Whether the check's words name a state behind a publication ([`instant::behind`]): the form the
    /// cycle's record has to state for its reading to be judged.
    behind: bool,
}

impl Held {
    /// Whether a record whose hold was armed as `form` states is one this check judges: a state's, or
    /// one that states no arming, where the words name a state alone; a state's behind a publication
    /// where the words name that; and never a point's, which the crash exercise's check judges.
    fn formed(&self, form: Option<Form>) -> bool {
        match form {
            Some(Form::Point) => false,
            Some(Form::Behind) => self.behind,
            Some(Form::State) | None => !self.behind,
        }
    }

    /// `admitted` opens the state directory the words of `var` name, once, as the cell's check admits its own
    /// ([`state_held`]: a directory that is no link, of mode 0700, that `owner` owns), holds the cycle in it
    /// to no record of a crash exercise ([`crashless`]), and reads through that
    /// descriptor the last start and the digest of its record ([`sampled`]) and the file at its check report's name. `None`
    /// where the words that name the directory, the run and the cycle do not read, where the directory is not
    /// admitted, where its starts do not read, and where the lookup of the check report's name fails: a
    /// lookup that failed shows no absence.
    ///
    /// # Errors
    ///
    /// The refusal of [`crashless`] for a directory that is admitted, whatever the other words read.
    pub(crate) fn admitted(var: Var<'_>, owner: u32) -> Result<Option<Self>, String> {
        let reader = Reader(var);
        let dir = (reader.path("STATE").ok()).and_then(|path| state_held(&path, owner).ok());
        let Some(dir) = dir else {
            return Ok(None);
        };
        let within = pinned(&dir);
        crashless(&within)?;
        let held = || {
            let (run, cycle) = (reader.run().ok()?, reader.number("CYCLE").ok()?);
            let sampled = sampled(dir).ok()?;
            let (dir, ordinal, launch) = (sampled.dir, sampled.start, sampled.launch);
            let report = filed(&within, ordinal).ok()?;
            let by = Start {
                run,
                cycle,
                ordinal,
            };
            Some(Self {
                dir,
                by,
                launch,
                report,
                behind: false,
            })
        };
        Ok(held())
    }
}

/// What a check of a cycle holds of its state directory across the cell's check: the directory's descriptor
/// with what stood last in that directory ahead of the cell's check, the last start's number and the digest
/// of that start's record, or none where no record reads there.
pub(crate) struct Sampled {
    pub(crate) dir: File,
    pub(crate) start: u64,
    pub(crate) launch: Option<String>,
}

/// `sampled` takes the hold `dir` of a state directory and samples the last start through that descriptor.
/// The gated check and the crash exercise's check both take their hold and their sample by it, ahead of the
/// cell's check. Each then holds the start that the cell's check judged to the sample by its own rule: the
/// gated check asks a digest that stands, and the crash exercise's check takes two absent digests as equal.
///
/// # Errors
///
/// The listing's error, where the starts of the directory do not read.
pub(crate) fn sampled(dir: File) -> io::Result<Sampled> {
    let within = pinned(&dir);
    let start = last_start(&within)?;
    let launch = reading::launched(&within, start);
    Ok(Sampled { dir, start, launch })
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
    reported(held, result).is_some()
}

/// `reported` is the check report that ties `held` to the cell's check that printed `result`, as [`tied`]
/// states the tie, or `None` where the tie does not stand.
fn reported(held: &Held, result: &Value) -> Option<Value> {
    let (dir, by) = (pinned(&held.dir), &held.by);
    if last_start(&dir).ok() != Some(by.ordinal) {
        return None;
    }
    if held.launch.is_none() || reading::launched(&dir, by.ordinal) != held.launch {
        return None;
    }
    let now = filed(&dir, by.ordinal).ok().flatten();
    let fresh = now.is_some_and(|file| Some(file) != held.report);
    let stated = (state::read(&dir, &record_name("check", by.ordinal)).ok())
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    stated.filter(|report| {
        fresh
            && report["run"] == json!(by.run)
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

/// `judged_behind` is [`judged`] for a check whose words name a state behind a publication: behind the
/// reading's facts it holds the cycle to what the owner acknowledged ahead of the cut ([`promised`]), and
/// behind its other lines it prints what it found as one line [`READBACK`]. `seen` is the witness of the cell's
/// check, whose tap noted what each key answered.
pub(crate) fn judged_behind(
    under: Option<(Instant, Option<&Held>)>,
    seen: &Witness,
    cell: &[u8],
    out: &mut impl Write,
) -> i32 {
    let result = stated(cell);
    let held = under.and_then(|(_, held)| held).zip(result.as_ref());
    let read = under.map(|(instant, _)| match held {
        Some((held, result)) => read(held, instant, result),
        None => Read::Missing,
    });
    let promise = match held {
        Some((held, result)) => promised(held, result, seen),
        None => Promise::unread("the cell's check was not seen to judge the held directory"),
    };
    match printed_with(cell, read.as_ref(), Some(&promise), out) {
        Ok(()) => 0,
        Err(why) => {
            told(format_args!("{why}"));
            1
        }
    }
}

/// The code of an acknowledged put that is gone, which the crash exercise's check reads for a missed fill
/// that a recovery owes.
pub(crate) const MISSED: &str = "check:missed-fill";

/// What a check under the word `publication` found of the puts that the owner acknowledged ahead of the
/// cut.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Promise {
    /// The count of the keys whose last row of the tenure ahead of the cut is a fill: the puts that a
    /// client was told are stored.
    pub(crate) acked: Option<u64>,
    /// The cell's own count of the filled keys whose first read missed, as the tied check report states it.
    pub(crate) missed: Option<u64>,
    /// The first of those keys that missed, with the version of its fill.
    pub(crate) put: Option<(u64, u64)>,
    /// The first act of the pattern with no row of the tenure ahead of the cut, and how its key answered
    /// its first read. The act was under way at the cut, or its acknowledgment was lost with its row.
    pub(crate) unrowed: Option<(Act, Option<&'static str>)>,
    /// Why nothing could be read of what was promised, where that is so.
    pub(crate) unread: Option<String>,
    /// The code that fails the cycle, or none.
    pub(crate) fact: Option<&'static str>,
}

impl Promise {
    fn unread(why: &str) -> Self {
        Self {
            unread: Some(why.to_owned()),
            fact: Some(UNREAD),
            ..Self::default()
        }
    }

    /// The object of the line [`READBACK`]: `acked`, `missed`, `put` and `unrowed`, each null where it was
    /// not read or names nothing, and `unread` with the reason where nothing was read.
    pub(crate) fn line(&self) -> String {
        let put = (self.put).map(|(key, version)| json!({"key": key, "version": version}));
        let unrowed = self.unrowed.map(|(act, answer)| {
            json!({"op": act.op.word(), "key": act.key, "version": act.version, "answer": answer})
        });
        let mut line = json!({
            "acked": self.acked, "missed": self.missed, "put": put, "unrowed": unrowed,
        });
        if let Some(why) = &self.unread {
            line["unread"] = why.clone().into();
        }
        line.to_string()
    }
}

/// `promised` holds the cycle in the directory of `held` to what its owner acknowledged ahead of the cut,
/// for a check that [`tied`] ties to the cell's check by `result` and whose connection `seen` tapped.
///
/// A key is an acknowledged put where its last row in the ledger, among the rows of the tenure ahead of
/// the cut, is a fill: the sender writes a row only behind the owner's acknowledgment, and a later row of
/// an invalidation takes the key out. That tenure is the one the writes record states, and its rows stand
/// under the session of its open record. The cell's check reads each key once, refills each filled key
/// that missed where its rules admit a refill, under the judged start's session, and counts the filled
/// keys that missed in its report as `missed_fills`.
/// So the ledger may hold rows of those two sessions alone, and of the judged start's exactly the refills
/// that this invocation's tap saw acknowledged: a row of another session, and a row of the judged
/// session that this invocation did not write, as an earlier check's refill is, mean that this check's
/// first read of a key was not the first behind the cut, and the cycle reads `check:reading`. It reads
/// the same where no key is an acknowledged put: nothing was promised. Else it reads `check:missed-fill`
/// where the report counts a missed fill, and passes where it counts none. The count is the report's:
/// the tap names the first such key and says how the key of the first act with no row answered, and
/// decides nothing.
fn promised(held: &Held, result: &Value, seen: &Witness) -> Promise {
    let (dir, by) = (pinned(&held.dir), &held.by);
    let Some(report) = reported(held, result) else {
        return Promise::unread("no check report ties this check to the cell's");
    };
    let Some(missed) = report["missed_fills"].as_u64() else {
        return Promise::unread("the check report states no count of missed fills");
    };
    let under = seen.under.borrow();
    let Some((header, pattern, Some(judged))) = under.as_ref() else {
        return Promise::unread(
            "the cell's check read through no connection under a session of the judged start",
        );
    };
    let base = Base {
        run: by.run.clone(),
        cycle: by.cycle,
        ..super::authority::based(dir.clone())
    };
    let writer = hold::standing(&dir).ok().flatten();
    let wrote = writer
        .and_then(|header| opening(&dir, header.ordinal, &base).ok().flatten())
        .and_then(|(open, _)| open.session);
    let Some(wrote) = wrote else {
        return Promise::unread(
            "the open record of the start that the writes record states names no session",
        );
    };
    let ledger = match Book::open(&dir, header) {
        Ok(Some((ledger, _))) => ledger,
        Ok(None) => return Promise::unread("no ledger stands"),
        Err(why) => return Promise::unread(&why),
    };
    let reads = seen.reads.borrow();
    let own = |line: &&ledger::Line| line.session == *judged;
    let foreign = |line: &ledger::Line| line.session != wrote && line.session != *judged;
    let refilled = ledger.lines.iter().filter(own).count();
    if wrote == *judged || ledger.lines.iter().any(foreign) || refilled != reads.refills() {
        return Promise::unread(
            "the ledger holds a row that neither the tenure ahead of the cut nor this check wrote: \
             this check's first read of a key is not the first behind the cut",
        );
    }
    let ahead = Ledger {
        header: ledger.header.clone(),
        lines: (ledger.lines.iter().copied())
            .filter(|line| line.session == wrote)
            .collect(),
    };
    let acked = crash::filled(&ahead);
    let gone = |(key, _): &(u64, u64)| reads.missed.contains(key);
    let fact = match (acked.len(), missed) {
        (0, _) => Some(UNREAD),
        (_, 0) => None,
        _ => Some(MISSED),
    };
    Promise {
        acked: Some(acked.len() as u64),
        missed: Some(missed),
        put: acked.iter().copied().filter(gone).min(),
        unrowed: unwritten(pattern, &ahead).map(|act| (act, reads.answered(act.key))),
        unread: None,
        fact,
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
            && held.formed(replay.form)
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

/// The tag of the line in which a check under the word `publication` says what it found of the puts that
/// the owner acknowledged ahead of the cut ([`Promise::line`]). The fill's line of what it was told has
/// another tag, `ACKED`, so no reader of a cycle's lines takes one for the other.
pub(crate) const READBACK: &str = "READBACK";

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
    printed_with(cell, read, None, out)
}

/// `printed_with` is [`printed`] with what a check under the word `publication` found ([`Promise`]): the
/// `RESULT` line fails by the promise's code where the cell's check passed and every fact of the reading
/// passes, and the promise is printed as one line [`READBACK`] behind every other line.
///
/// # Errors
///
/// As [`printed`].
pub(crate) fn printed_with(
    cell: &[u8],
    read: Option<&Read>,
    promise: Option<&Promise>,
    out: &mut impl Write,
) -> Result<(), String> {
    let text = std::str::from_utf8(cell).map_err(|_| "the cell's check printed no text")?;
    let (result, clock) = (lined(text, "RESULT")?, lined(text, "CLOCK")?);
    let fact = (read.and_then(Read::fact)).or(promise.and_then(|promise| promise.fact));
    let result = (serde_json::from_str::<Value>(result).ok())
        .and_then(|cell| resulted(&cell, fact))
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
        })
        .and_then(|()| match promise {
            Some(promise) => tagged(out, READBACK, &promise.line()),
            None => Ok(()),
        });
    written.map_err(|error| format!("standard output: {:?}", error.kind()))
}
