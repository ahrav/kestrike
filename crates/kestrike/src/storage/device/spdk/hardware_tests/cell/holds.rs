//! The fixture owner parks at one of six named states of a fill. `start` reads the state's word and passes it to
//! the owner, `fill` waits for the owner's hold record, and `check` evaluates the held cycle.
//!
//! Invariants:
//!
//! - WORD-OF-SIX: [`named`] accepts an unset word or one of [`Instant::ALL`]; any other word is an error under
//!   either arm. The control arm leaves the hooks unarmed for all six values.
//! - UNARMED-FREE: each hook reads [`ARMED`] first and returns at once while its thread has no installed hold.
//! - RECORD-BEFORE-PARK: at the named state the owner lodges `cell-hold.<ordinal>`, synced with its directory
//!   entry, and then parks its thread; a failed lodging parks the thread as well. A hook's probe reads the
//!   fill's progress through shared references.
//! - ROW-BEHIND-REPLY: the held `fill` appends the held act's ledger row after the owner's acknowledgment, and
//!   prints `INSTANT <name>` after it reads a record that names its run, cycle, start, instant, key and version.

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::channel::{Call, Replied, Reply};
use super::commands::{
    self, Kind, Owner, Publish, Put, Seam, Seen, Var, inputs, outside_state, pinned, state_held,
    told,
};
use super::exercise::{
    self, Exercise, OWNER_RESERVE, USAGE, last_start, opening, ordinals, record_name, reserved,
    started,
};
use super::inputs::{Base, Reader};
use super::ledger::{Book, Ledger};
use super::measure::{Ahead, Left, Reads, Steps, Unlocated, Untenured, tagged};
use super::ops::{Op, Outcome, Request};
use super::owner::{Cpus, Refused};
use super::pattern::{Act, Pattern};
use super::rules::{Arm, Composition, Opening};
use super::state;
use crate::storage::WriteProgress;

pub(crate) const INSTANT: &str = "INSTANT";
const ARM: &str = "ARM";
const HOLD: &str = "hold";
const HOLD_FORM: u64 = 1;
/// `fill` reads the hold record once per `WATCH`.
const WATCH: Duration = Duration::from_millis(20);

/// A refusal of the instant's word prints `WORDS` ahead of the cell's usage text.
pub(crate) const WORDS: &str = "\
The fixture owner's start, its owner, and fill and check behind a fixture owner's open record also read:
  KESTRIKE_CELL_INSTANT      unset, or one of data-begun, data-sent, data-written, published, ack-begun, acked:
                             the state of a fill at which the owner stands still. Another word exits 2, the
                             empty word and a word of the gated owner's lists included. Under
                             KESTRIKE_CELL_ARM=control nobody holds: the word is held to the six and arms
                             nothing. Behind a gated owner's open record fill and check leave the word unread
The owner of a cycle's first start under a word holds one fill: the pattern's first fill behind an invalidation
whose class stages the most bytes of the workload's classes, or the pattern's first fill behind an invalidation
where it holds none of that class. The owner reads the workload again for that act and exits 2 ahead of its
tenure where the bytes are not the ones it loaded, where the pattern holds no fill behind an invalidation,
where a cell-hold record of its own start or a later one stands, and where the state directory's entries and
its reserve with the record, 14, pass 16384. An owner that finds a cell-hold record of an earlier start holds
nothing. The six states:
  data-begun    the fill's first write is accepted by the driver's table, ahead of the next poll
  data-sent     behind a poll, a write of the fill is with the device and has not ended
  data-written  every write of the fill ended with success, ahead of the publish
  published     the index entry is committed in memory, ahead of the settled outcome
  ack-begun     the reply is queued and no byte of it is written
  acked         the owner wrote the whole reply line
At that state the owner lodges cell-hold.<ordinal>, one synced line that states the form, the run, the cycle,
the start's ordinal, the instant, the fill's key and version and the owner's reading of CLOCK_MONOTONIC in
microseconds, or null where the clock gave none, and then makes no call on the volume, the device or the
socket: its thread parks until the process ends, so a stop of its unit ends it by the unit's stop timeout.
A device that ends every write of the fill inside one poll passes data-sent unheld, and the owner then
acknowledges the fill.
fill under a word sends the acts as without one, and exits 2 ahead of its first act where the pattern holds
no fill behind an invalidation. It appends a row for the held act only behind the owner's acknowledgment,
which a held owner writes under acked alone, so under acked the ledger holds the held fill's row ahead of the
INSTANT line and under the five other words a held fill leaves no row. Once cell-hold.<ordinal> of the last start
reads whole and names the fill's run, cycle, start, instant, key and version, fill prints INSTANT <name> as
one flushed line, stays for one whole limit from that line and exits 1. It exits 1 with no INSTANT line where
the owner answers the held act under a word other than acked, where the record names another run, cycle,
start, instant, key or version or is no record's line, and where the channel ends with no record.
check under a word and the event arm prints the cell's RESULT with ok false where the cell's verdict passes
and, in this order: the open is not cold (check:cold-open); no start stands below the judged one, or that
start's cell-hold.<ordinal> is absent, is no record's line, is of another run, cycle or start or names another
instant than the word (check:hold-record); the two starts' records state one boot, or one states none
(check:same-boot); a key answered a read with a hit ahead of this check's refill of it
(check:hit-ahead-of-refill). It publishes cell-check.<ordinal> with that result, under the ledger's lock,
ahead of RESULT.";

/// One named state of a fill, in the order a fill passes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Instant {
    DataBegun,
    DataSent,
    DataWritten,
    Published,
    AckBegun,
    Acked,
}

impl Instant {
    pub(crate) const ALL: [Self; 6] = [
        Self::DataBegun,
        Self::DataSent,
        Self::DataWritten,
        Self::Published,
        Self::AckBegun,
        Self::Acked,
    ];

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::DataBegun => "data-begun",
            Self::DataSent => "data-sent",
            Self::DataWritten => "data-written",
            Self::Published => "published",
            Self::AckBegun => "ack-begun",
            Self::Acked => "acked",
        }
    }

    pub(crate) fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|instant| instant.word() == word)
    }
}

fn usage(why: &str) -> i32 {
    told(format_args!("{why}\n{USAGE}"));
    2
}

fn failed(why: &str) -> i32 {
    told(format_args!("{why}"));
    1
}

fn refused(rule: &str) -> String {
    format!("{}: {rule}\n{WORDS}", Reader::name(INSTANT))
}

/// `named` returns the instant that the command's words arm: `None` for an unset word and under the control arm.
///
/// # Errors
///
/// `named` returns the arm's name for an arm that is neither `event` nor `control`, and the instant's name with
/// [`WORDS`] for a word outside [`Instant::ALL`] or a value that is not UTF-8, under either arm.
pub(crate) fn named(var: Var<'_>) -> Result<Option<Instant>, String> {
    let reader = Reader(var);
    let arm = Arm::parse(reader.set(ARM)?.as_deref()).ok_or_else(|| Reader::name(ARM))?;
    let rule = "unset, or one of the six named states of a fill";
    let Some(word) = reader.set(INSTANT).map_err(|_| refused(rule))? else {
        return Ok(None);
    };
    let instant = Instant::parse(&word).ok_or_else(|| refused(rule))?;
    Ok((arm == Arm::Event).then_some(instant))
}

/// `Worded` is the owner object of a fixture start: the kind's own, with the two variables of a hold among the
/// names its unit reads and, for an armed start, among the words its unit gets. Every other call passes to
/// the kind's object unchanged.
pub(crate) struct Worded(Box<dyn Owner>, Option<Instant>);

/// `owning` wraps the owner object that `kind` makes with the instant `var` names.
///
/// # Errors
///
/// `owning` returns the errors of [`named`] and of `kind`.
pub(crate) fn owning<'k>(
    var: Var<'k>,
    kind: Kind<'k>,
) -> impl Fn(super::binding::Binder, Option<&str>) -> Result<Box<dyn Owner>, String> + 'k {
    move |binder, word| {
        let instant = named(var)?;
        Ok(Box::new(Worded(kind(binder, word)?, instant)))
    }
}

impl Reads for Worded {
    fn host(&self) -> &super::binding::Host {
        self.0.host()
    }

    fn held(
        &self,
        lock: &super::binding::OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(super::binding::Recorded, bool)>, String> {
        self.0.held(lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<super::binding::Resolved, String> {
        self.0.resolved(serial)
    }

    fn located(&self, serial: &str) -> Result<super::binding::Resolved, Unlocated> {
        self.0.located(serial)
    }
}

impl Steps for Worded {
    fn attached(&self, kind: &str) -> Result<(), String> {
        self.0.attached(kind)
    }

    fn state_dir(&self) -> &Path {
        self.0.state_dir()
    }

    fn bind(
        &self,
        serial: &str,
        manifest: &super::binding::Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<super::binding::Recorded>, super::binding::Unbound> {
        self.0.bind(serial, manifest, allow_no_iommu)
    }

    fn bound(
        &self,
        state: &Path,
        binding: &super::binding::Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(super::binding::OwnerLock, crate::native::Environment), Untenured> {
        self.0.bound(state, binding, boot, cpus)
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&super::binding::Recorded>,
        left: Left<'_>,
    ) -> Result<super::binding::Recorded, String> {
        self.0.release(serial, whole, left)
    }
}

impl Owner for Worded {
    fn admitted(
        &self,
        lock: &super::binding::OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&super::binding::Recorded>,
    ) -> Result<super::binding::Recorded, Refused> {
        self.0.admitted(lock, pair, serial, whole)
    }

    fn case(&self) -> &'static str {
        self.0.case()
    }

    fn passed(&self) -> Vec<(String, String)> {
        let mut passed = self.0.passed();
        if let Some(instant) = self.1 {
            passed.push((Reader::name(ARM), Arm::Event.word().to_owned()));
            passed.push((Reader::name(INSTANT), instant.word().to_owned()));
        }
        passed
    }

    fn read_names(&self) -> Vec<String> {
        let mut names = self.0.read_names();
        for name in [Reader::name(ARM), Reader::name(INSTANT)] {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        self.0.recorded_serial()
    }

    fn release_under(
        &self,
        lock: super::binding::OwnerLock,
        serial: &str,
        whole: Option<&super::binding::Recorded>,
        left: Left<'_>,
    ) -> Result<super::binding::Recorded, String> {
        self.0.release_under(lock, serial, whole, left)
    }

    fn release_within(
        &self,
        lock: super::binding::OwnerLock,
        serial: &str,
        whole: Option<&super::binding::Recorded>,
        left: Left<'_>,
        ahead: Ahead<'_>,
    ) -> Result<super::binding::Recorded, String> {
        self.0.release_within(lock, serial, whole, left, ahead)
    }

    fn waits_behind_its_bind(&self) -> bool {
        self.0.waits_behind_its_bind()
    }
}

/// The hold record of one start, `cell-hold.<ordinal>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub(crate) form: u64,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) ordinal: u64,
    pub(crate) instant: String,
    pub(crate) key: u64,
    pub(crate) version: u64,
    /// The owner's reading of `CLOCK_MONOTONIC` at the hold, in microseconds; `None` for an unreadable clock.
    pub(crate) at_us: Option<u64>,
}

impl Record {
    pub(crate) fn line(&self) -> String {
        let mut line = serde_json::to_string(self).unwrap_or_default();
        line.push('\n');
        line
    }

    /// `read` returns the record at `cell-hold.<ordinal>` in `dir`, or `None` where the name is absent.
    ///
    /// # Errors
    ///
    /// `read` returns the name with the error's kind for an entry it cannot read, and the name for text that is
    /// not the line [`Record::line`] writes for the record it decodes to.
    pub(crate) fn read(dir: &Path, ordinal: u64) -> Result<Option<Self>, String> {
        let name = record_name(HOLD, ordinal);
        let Some(text) =
            state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?
        else {
            return Ok(None);
        };
        let record = (text.strip_suffix('\n'))
            .and_then(|line| serde_json::from_str::<Self>(line).ok())
            .filter(|record| record.line() == text);
        record
            .map(Some)
            .ok_or_else(|| format!("{name} is no hold record"))
    }

    /// `of` returns `Ok` where the record is of `form`, `base`'s run and cycle, `ordinal` and `instant`.
    fn of(&self, base: &Base, ordinal: u64, instant: Instant) -> Result<(), String> {
        let own = self.form == HOLD_FORM
            && self.run == base.run
            && self.cycle == base.cycle
            && self.ordinal == ordinal;
        if !own {
            return Err(format!(
                "{} is of another form, run, cycle or start",
                record_name(HOLD, ordinal)
            ));
        }
        if self.instant != instant.word() {
            return Err(format!(
                "{} names the instant {:?}, and the command's word is {}",
                record_name(HOLD, ordinal),
                self.instant,
                instant.word()
            ));
        }
        Ok(())
    }
}

/// What the owner's park is handed: the record the hold lodged, whether the lodging succeeded, and at the two
/// states of the reply the count of reply bytes the server still owes its asker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Standing {
    pub(crate) record: Record,
    pub(crate) lodged: bool,
    pub(crate) owed: Option<usize>,
}

pub(crate) type Park = Box<dyn FnMut(&Standing)>;

/// The stage of an installed hold. `Waiting` holds whether the target key's invalidation was acknowledged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Waiting {
        invalidated: bool,
    },
    Target {
        id: u64,
        version: u64,
        replying: bool,
    },
    Over,
}

struct Hold {
    instant: Instant,
    dir: PathBuf,
    run: String,
    cycle: u64,
    ordinal: u64,
    key: u64,
    /// The id and the operation of the request the server last started.
    flight: Option<(u64, Request)>,
    stage: Stage,
    clock: Box<dyn FnMut() -> Option<u64>>,
    park: Option<Park>,
}

thread_local! {
    /// `ARMED` is true while [`HELD`] holds a hold on this thread.
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static HELD: RefCell<Option<Hold>> = const { RefCell::new(None) };
}

/// `Installed` removes its thread's hold at its drop, on return and on unwind.
#[must_use = "the thread's hold is removed when this guard drops"]
pub(crate) struct Installed(std::marker::PhantomData<*const ()>);

impl Drop for Installed {
    fn drop(&mut self) {
        ARMED.set(false);
        HELD.take();
    }
}

/// `installed` arms the calling thread's tenure of start `ordinal` to hold the fill of `key` at `instant`.
/// `park` runs once, at the hold, behind the record's lodging.
pub(crate) fn installed(
    (instant, key): (Instant, u64),
    (base, ordinal): (&Base, u64),
    clock: Box<dyn FnMut() -> Option<u64>>,
    park: Park,
) -> Installed {
    let hold = Hold {
        instant,
        dir: base.state.clone(),
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal,
        key,
        flight: None,
        stage: Stage::Waiting { invalidated: false },
        clock,
        park: Some(park),
    };
    HELD.set(Some(hold));
    ARMED.set(true);
    Installed(std::marker::PhantomData)
}

/// `parked` is the park of an owner that runs as a unit: it returns only with the process's end.
pub(crate) fn parked() -> Park {
    Box::new(|_| {
        loop {
            std::thread::park();
        }
    })
}

impl Hold {
    /// `stand` lodges the hold's record and returns what the park is handed with the park, once for a hold.
    fn stand(&mut self, version: u64, owed: Option<usize>) -> Option<(Standing, Park)> {
        let park = self.park.take()?;
        self.stage = Stage::Over;
        let record = Record {
            form: HOLD_FORM,
            run: self.run.clone(),
            cycle: self.cycle,
            ordinal: self.ordinal,
            instant: self.instant.word().to_owned(),
            key: self.key,
            version,
            at_us: (self.clock)(),
        };
        let name = record_name(HOLD, self.ordinal);
        let lodged = state::lodged_first(&self.dir, &name, record.line().as_bytes());
        if let Err(error) = &lodged {
            super::said::written(&format_args!("cell: {name}: {:?}", error.kind()));
        }
        let lodged = lodged.is_ok();
        Some((
            Standing {
                record,
                lodged,
                owed,
            },
            park,
        ))
    }

    /// `at` stands where `instant` is the hold's own and `id` is its target fill.
    fn at(&mut self, instant: Instant, id: u64) -> Option<(Standing, Park)> {
        match self.stage {
            Stage::Target {
                id: target,
                version,
                ..
            } if target == id && self.instant == instant => self.stand(version, None),
            _ => None,
        }
    }
}

/// `hooked` runs `act` on the thread's hold and parks behind a hold that `act` stood. It returns at once
/// where the thread holds no hold.
fn hooked(act: impl FnOnce(&mut Hold) -> Option<(Standing, Park)>) {
    if !ARMED.get() {
        return;
    }
    let stood = HELD.with_borrow_mut(|held| held.as_mut().and_then(act));
    if let Some((standing, mut park)) = stood {
        park(&standing);
    }
}

/// The server calls `asked` with each request it starts. A fill of the hold's key behind that key's
/// acknowledged invalidation becomes the target; a request behind the target ends the arming.
pub(crate) fn asked(id: u64, request: Request) {
    hooked(|hold| {
        hold.flight = Some((id, request));
        hold.stage = match hold.stage {
            Stage::Waiting { invalidated: true }
                if request.op == Op::Fill && request.key == hold.key =>
            {
                Stage::Target {
                    id,
                    version: request.version,
                    replying: false,
                }
            }
            Stage::Target { .. } => Stage::Over,
            stage => stage,
        };
        None
    });
}

/// The server calls `answered` with the outcome of the request `id` it started and with the count of reply
/// bytes it queued to the asker, or `None` where the asker left. `ack-begun` stands here.
pub(crate) fn answered(id: Option<u64>, outcome: Outcome, owed: Option<usize>) {
    hooked(|hold| {
        let (_, request) = hold.flight.take().filter(|(asked, _)| Some(*asked) == id)?;
        let acked = outcome == Outcome::Acked && owed.is_some();
        match hold.stage {
            Stage::Waiting { invalidated: false }
                if acked && request.op == Op::Invalidate && request.key == hold.key =>
            {
                hold.stage = Stage::Waiting { invalidated: true };
                None
            }
            Stage::Target {
                id: target,
                version,
                ..
            } if Some(target) == id => {
                if !acked {
                    hold.stage = Stage::Over;
                    return None;
                }
                hold.stage = Stage::Target {
                    id: target,
                    version,
                    replying: true,
                };
                match hold.instant {
                    Instant::AckBegun => hold.stand(version, owed),
                    _ => None,
                }
            }
            _ => None,
        }
    });
}

/// The server calls `written` behind the write that ends a queued reply. `acked` stands here.
pub(crate) fn written() {
    hooked(|hold| match hold.stage {
        Stage::Target {
            version,
            replying: true,
            ..
        } => match hold.instant {
            Instant::Acked => hold.stand(version, Some(0)),
            _ => {
                hold.stage = Stage::Over;
                None
            }
        },
        _ => None,
    });
}

/// The fill `id` calls `staged` behind a receive. `data-begun` stands once `progress` reads a submitted unit.
pub(crate) fn staged(id: u64, progress: impl FnOnce() -> WriteProgress) {
    hooked(|hold| {
        let target = matches!(hold.stage, Stage::Target { id: target, .. } if target == id);
        let begun = target && hold.instant == Instant::DataBegun && progress().submitted_units >= 1;
        match begun {
            true => hold.at(Instant::DataBegun, id),
            false => None,
        }
    });
}

/// The owner calls `polled` behind each poll with a reader of a pending fill's progress. `data-sent` stands
/// where the target fill has not failed and holds a write command outstanding.
pub(crate) fn polled(progress: impl FnOnce(u64) -> Option<WriteProgress>) {
    hooked(|hold| match hold.stage {
        Stage::Target { id, .. } if hold.instant == Instant::DataSent => {
            let sent = progress(id)
                .is_some_and(|progress| !progress.failed && progress.outstanding_commands >= 1);
            match sent {
                true => hold.at(Instant::DataSent, id),
                false => None,
            }
        }
        _ => None,
    });
}

/// The owner calls `ready` for the fill `id` whose writes all ended with success, ahead of its publish.
pub(crate) fn ready(id: u64) {
    hooked(|hold| hold.at(Instant::DataWritten, id));
}

/// The owner calls `published` for the fill `id` behind its publish.
pub(crate) fn published(id: u64) {
    hooked(|hold| hold.at(Instant::Published, id));
}

const NO_ACT: &str = "KESTRIKE_CELL_INSTANT: the pattern holds no fill behind an invalidation";

/// `held_act` returns the act a hold targets, with its place among the pattern's acts: the first fill behind
/// an invalidation whose class stages the most bytes of the pattern's classes, or the first fill behind an
/// invalidation where the pattern holds none of that class.
pub(crate) fn held_act(pattern: &Pattern) -> Option<(usize, Act)> {
    let largest = (pattern.classes().iter())
        .map(|class| class.staged())
        .max()?;
    let (mut invalidated, mut first) = (false, None);
    for (at, act) in pattern.steps().enumerate() {
        match act.op {
            Op::Invalidate => invalidated = true,
            Op::Fill if invalidated && pattern.length(act.key) == largest => {
                return Some((at, act));
            }
            Op::Fill if invalidated => {
                first.get_or_insert((at, act));
            }
            Op::Fill | Op::Get => {}
        }
    }
    first
}

/// `arm` installs the hold of the owner of start `ordinal` for the tenure that runs next on the calling thread.
/// It returns `None`, with nothing installed, where the owner's words name no instant and where a hold record
/// of an earlier start of the cycle stands. `loaded` is the SHA-256 of the workload the owner loaded.
///
/// # Errors
///
/// `arm` returns the errors of [`named`], a refusal of the hold records' listing, of a hold record of this
/// start or of a later one, of the state directory's room for one entry beyond the owner's reserve, of a
/// workload of another digest than `loaded`, and of a pattern with no fill behind an invalidation.
pub(crate) fn arm(
    var: Var<'_>,
    exercise: &Exercise,
    (ordinal, loaded): (u64, &str),
) -> Result<Option<Installed>, String> {
    let Some(instant) = named(var)? else {
        return Ok(None);
    };
    let dir = exercise.base.state.as_path();
    let held =
        ordinals(dir, HOLD).map_err(|error| format!("the hold records: {:?}", error.kind()))?;
    if held.iter().any(|&start| start >= ordinal) {
        return Err(format!(
            "a hold record of start {ordinal} or of a later start stands"
        ));
    }
    if !held.is_empty() {
        return Ok(None);
    }
    reserved(dir, "owner", OWNER_RESERVE + 1)?;
    let workload = commands::admitted_workload(exercise)?;
    if super::tools::sha256_of(&workload) != loaded {
        return Err(format!(
            "{}: the hold's read of the workload gave other bytes than the owner loaded",
            Reader::name("WORKLOAD")
        ));
    }
    let (pattern, _) = exercise.shaped(&workload, None)?;
    let (_, act) = held_act(&pattern).ok_or(NO_ACT)?;
    let clock = Box::new(super::measure::clock_us);
    Ok(Some(installed(
        (instant, act.key),
        (&exercise.base, ordinal),
        clock,
        parked(),
    )))
}

/// `held_by` returns the instant a `fill` or a `check` of `exercise` works under: `None` where the instant's
/// variable is unset, where the last start left no open record that reads, where that record names the gated
/// owner, and under the control arm.
///
/// # Errors
///
/// `held_by` returns the errors of [`named`] behind a fixture owner's open record.
pub(crate) fn held_by(var: Var<'_>, exercise: &Exercise) -> Result<Option<Instant>, String> {
    if var(&Reader::name(INSTANT)).is_none() {
        return Ok(None);
    }
    let (dir, base) = (exercise.base.state.as_path(), &exercise.base);
    let last = last_start(dir).ok().filter(|&last| last > 0);
    let open = last.and_then(|last| opening(dir, last, base).ok().flatten());
    match open {
        Some((open, _)) if open.composition == Composition::Fixture => named(var),
        _ => Ok(None),
    }
}

/// `filled` is the cell's `fill` for `exercise`: the fill of [`commands::filled`] where [`held_by`] names no
/// instant, and under an instant that fill up to the held act, with the wait of [`held_fill`] at it. `out`
/// takes the `INSTANT` line and `clock` bounds the waits.
pub(crate) fn filled<C: Call>(
    var: Var<'_>,
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (out, clock): (&mut (impl Write + Send), &mut dyn FnMut() -> Option<u64>),
) -> i32 {
    let instant = match held_by(var, exercise) {
        Ok(None) => return commands::filled(exercise, connect),
        Ok(Some(instant)) => instant,
        Err(reason) => return usage(&reason),
    };
    let held = outside_state(&exercise.base.state, &inputs(exercise))
        .and_then(|()| exercise.snapshot())
        .and_then(|workload| exercise.shaped(&workload, None))
        .and_then(|(pattern, _)| held_act(&pattern).ok_or_else(|| NO_ACT.to_owned()));
    let at = match held {
        Ok((at, _)) => at,
        Err(reason) => return usage(&reason),
    };
    commands::filled_by(exercise, connect, |call, book, (last, session), pattern| {
        let start = (&exercise.base, last, session);
        held_fill(call, book, start, (pattern, at), instant, (out, clock))
    })
}

/// `held_fill` sends the pattern's acts up to the held act, the act at place `at`, as the cell's fill sends
/// them, and then the held act. While that act's call waits for its reply, a second thread reads for the hold
/// record of start `ordinal` ([`watched`]). Under `acked` the call returns with the acknowledgment, the row is
/// appended, and `held_fill` waits one limit for that thread's line. Behind the `INSTANT` line it stays for
/// one whole limit.
///
/// # Errors
///
/// `held_fill` always returns an error: the refusal of an act ahead of the held one, the refusal of the hold
/// record or of the line's write, the held act's own error where no record stands behind it, and behind the
/// `INSTANT` line the statement that the hold stood for the limit.
fn held_fill(
    call: &mut dyn Call,
    book: &mut Book,
    (base, ordinal, session): (&Base, u64, u64),
    (pattern, at): (&Pattern, usize),
    instant: Instant,
    (out, clock): (&mut (impl Write + Send), &mut dyn FnMut() -> Option<u64>),
) -> Result<(), String> {
    let mut acts = pattern.steps();
    for act in acts.by_ref().take(at) {
        exercise::acted(call, book, session, pattern, act)?;
    }
    let act = acts
        .next()
        .ok_or("the pattern ends ahead of its held act")?;
    let expected = Record {
        form: HOLD_FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal,
        instant: instant.word().to_owned(),
        key: act.key,
        version: act.version,
        at_us: None,
    };
    let (dir, done) = (base.state.as_path(), AtomicBool::new(false));
    let (acted, printed) = std::thread::scope(|scope| {
        let watcher = scope.spawn(|| watched(dir, &expected, &done, out));
        let acted = exercise::acted(call, book, session, pattern, act);
        if acted.is_ok() && instant == Instant::Acked {
            let end = super::tools::window(clock, base.limit_s);
            while !watcher.is_finished()
                && end.is_some_and(|end| super::measure::inside(clock(), end))
            {
                std::thread::sleep(WATCH);
            }
        }
        done.store(true, Ordering::Release);
        let printed = watcher.join();
        (acted, printed)
    });
    let printed = printed.map_err(|_| "the reader of the hold record panicked")??;
    let word = instant.word();
    match (printed, acted) {
        (true, acted) => {
            stay(clock, base.limit_s);
            Err(match acted {
                Ok(()) if instant != Instant::Acked => {
                    format!("the owner acknowledged the held act behind its hold record at {word}")
                }
                _ => format!("the owner held at {word} for the fill's limit"),
            })
        }
        (false, Ok(())) => Err(format!(
            "the owner acknowledged the act it was to hold at {word}, and no hold record stands"
        )),
        (false, Err(why)) => Err(why),
    }
}

/// `watched` reads `cell-hold.<ordinal>` in `dir` once per [`WATCH`] until it stands or `done` is raised, and
/// reads it once more behind `done`. For a record that equals `expected` in every member but the clock's
/// reading it writes the line `INSTANT <word>` to `out`, flushed, and returns `true`. It returns `false` where
/// no record stands behind `done`.
///
/// # Errors
///
/// `watched` returns the refusal of [`Record::read`], a record that names another run, cycle, start, instant,
/// key or version than `expected`, and the failure of the line's write.
fn watched(
    dir: &Path,
    expected: &Record,
    done: &AtomicBool,
    out: &mut impl Write,
) -> Result<bool, String> {
    loop {
        let last = done.load(Ordering::Acquire);
        if let Some(record) = Record::read(dir, expected.ordinal)? {
            let stated = Record {
                at_us: None,
                ..record
            };
            if stated != *expected {
                return Err(format!(
                    "{} names another run, cycle, start, instant, key or version than the fill's held act",
                    record_name(HOLD, expected.ordinal)
                ));
            }
            return tagged(out, "INSTANT", &expected.instant)
                .map(|()| true)
                .map_err(|error| format!("standard output: {:?}", error.kind()));
        }
        if last {
            return Ok(false);
        }
        std::thread::sleep(WATCH);
    }
}

/// `stay` returns once `clock` reads one whole limit past its reading at the call, or gives no reading.
fn stay(clock: &mut dyn FnMut() -> Option<u64>, limit_s: u64) {
    let Some(end) = super::tools::window(clock, limit_s) else {
        return;
    };
    while super::measure::inside(clock(), end) {
        std::thread::sleep(WATCH);
    }
}

pub(crate) const COLD_OPEN: &str = "check:cold-open";
pub(crate) const HOLD_RECORD: &str = "check:hold-record";
pub(crate) const SAME_BOOT: &str = "check:same-boot";
pub(crate) const EARLY_HIT: &str = "check:hit-ahead-of-refill";

/// `Watched` passes each request to `call` and raises `early` for a read that answers a hit while this check
/// has sent no fill of the read's key.
struct Watched<'e, C> {
    call: C,
    refilled: std::collections::HashSet<u64>,
    early: &'e Cell<bool>,
}

impl<C: Call> Call for Watched<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if request.op == Op::Fill {
            self.refilled.insert(request.key);
        }
        let reply = self.call.call(request)?;
        let hit = matches!(reply.replied, Replied::Hit { .. });
        if request.op == Op::Get && hit && !self.refilled.contains(&request.key) {
            self.early.set(true);
        }
        Ok(reply)
    }
}

/// `verdict` names the first rule of a held cycle that the judged start `judged` fails, in the order of
/// [`WORDS`], or `None`. `open` is the word of the judged open and `early` whether a key answered a hit ahead
/// of its refill. A record or a listing that cannot be read fails its rule.
fn verdict(
    (dir, base): (&Path, &Base),
    judged: u64,
    instant: Instant,
    (open, early): (Option<&str>, bool),
) -> Option<&'static str> {
    if open != Some("cold") {
        return Some(COLD_OPEN);
    }
    let below = |starts: Vec<u64>| starts.into_iter().filter(|&start| start < judged).max();
    let Some(interrupted) = ordinals(dir, "start").ok().and_then(below) else {
        return Some(HOLD_RECORD);
    };
    match Record::read(dir, interrupted) {
        Ok(Some(record)) if record.of(base, interrupted, instant).is_ok() => {}
        _ => return Some(HOLD_RECORD),
    }
    let boot = |start: u64| {
        started(dir, start, base)
            .ok()
            .map(|started| started.boot_id)
    };
    let apart = (boot(interrupted).zip(boot(judged)))
        .is_some_and(|(before, now)| !before.is_empty() && !now.is_empty() && before != now);
    if !apart {
        return Some(SAME_BOOT);
    }
    early.then_some(EARLY_HIT)
}

/// `held_check` runs the cell's check with its report and its lines held back, judges the cycle by
/// [`verdict`] where the cell's result reads ok, publishes the report with the result it prints, under the
/// ledger's lock, and then writes `RESULT` and `CLOCK` to `out`. A status other than 0 of the cell's check
/// passes through with no line and no report.
pub(crate) fn held_check<C: Call>(
    mut exercise: Exercise,
    (owner, seen): (u32, &Seen),
    (listening, connect): (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
    instant: Instant,
) -> i32 {
    let configured = outside_state(&exercise.base.state, &inputs(&exercise));
    let held = match configured.and_then(|()| state_held(&exercise.base.state, owner)) {
        Ok(held) => held,
        Err(reason) => return usage(&reason),
    };
    exercise.base.state = pinned(&held);
    let (dir, base) = (exercise.base.state.as_path(), &exercise.base);
    let early = Cell::new(false);
    let watched = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        connect(exercise, pattern, opening).map(|call| Watched {
            call,
            refilled: std::collections::HashSet::new(),
            early: &early,
        })
    };
    let (mut report, mut kept, mut cell) = (None, None::<(Ledger, Book)>, Vec::new());
    let mut publisher = |_: &Path, _: &str, bytes: &[u8], _: Put| {
        report = Some(bytes.to_vec());
        Ok(())
    };
    let publish: Publish<'_> = &mut publisher;
    let seam = Seam::keeping(publish, &mut kept);
    let exit = commands::checked(
        &exercise,
        seen,
        (listening, watched),
        clock,
        &mut cell,
        seam,
    );
    if exit != 0 {
        return exit;
    }
    let judged = report
        .as_deref()
        .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        .and_then(|report| Some((report["ordinal"].as_u64()?, report)));
    let clock_line = std::str::from_utf8(&cell).ok().and_then(|text| {
        let mut lines = text.lines().filter_map(|line| line.strip_prefix("CLOCK "));
        lines.next().filter(|_| lines.next().is_none())
    });
    let (Some((ordinal, mut report)), Some(clock_line)) = (judged, clock_line) else {
        return failed("the cell's check left no report and CLOCK line to judge");
    };
    if report["result"]["ok"] == Value::Bool(true) {
        let open = report["result"]["open"].as_str().map(str::to_owned);
        let fact = verdict(
            (dir, base),
            ordinal,
            instant,
            (open.as_deref(), early.get()),
        );
        if let Some(fact) = fact {
            let result = &mut report["result"];
            (result["ok"], result["reason_code"]) = (false.into(), fact.into());
            if let Some(members) = result.as_object_mut() {
                members.remove("order");
            }
        }
    }
    let name = record_name("check", ordinal);
    if let Err(error) = state::publish(dir, &name, format!("{report}\n").as_bytes()) {
        return failed(&format!("the check report: {:?}", error.kind()));
    }
    let written = tagged(out, "RESULT", &report["result"].to_string())
        .and_then(|()| tagged(out, "CLOCK", clock_line));
    drop(kept);
    drop(held);
    match written {
        Ok(()) => 0,
        Err(error) => failed(&format!("standard output: {:?}", error.kind())),
    }
}
