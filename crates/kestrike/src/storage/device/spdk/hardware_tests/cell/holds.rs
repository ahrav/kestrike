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
use super::ledger::{Book, Ledger, Line};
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
where a cell-hold record of its own start or a later one stands, where a cell-hold record of an earlier start
is no hold record of this run and cycle, where cell-hold.<ordinal>.tmp stands, and where the state
directory's entries and its reserve with the record, 14, pass 16384. An owner that finds a whole cell-hold
record of an earlier start holds nothing, whatever its words name. The hold stands for the pattern's fill
alone: a fill of the held key at another version or of another class is served as any request. The six states:
  data-begun    the fill's first write is accepted by the driver's table, ahead of the next poll
  data-sent     behind a poll, a write of the fill is with the device and has not ended; a volume that is lost
                or a rig that read a failure stands none
  data-written  every write of the fill ended with success, ahead of the publish
  published     the index entry is committed in memory, ahead of the settled outcome
  ack-begun     the reply is queued and no byte of it is written
  acked         the owner wrote the whole reply line
At that state the owner lodges cell-hold.<ordinal>, one synced line that states the form, the run, the cycle,
the start's ordinal, the instant, the fill's key and version and the owner's reading of CLOCK_MONOTONIC in
microseconds, or null where the clock gave none, and then makes no call on the volume, the device or the
socket: its thread parks until the process ends, so a stop of its unit ends it by the unit's stop timeout.
A device that ends every write of the fill inside one poll passes data-sent unheld, and the owner then
acknowledges the fill. An asker that leaves ahead of the reply's last byte ends the arming.
fill with the variable set holds the state directory open and reads and writes through that directory,
whatever its path names later, and reads the word by the open record of that directory's last start. It sends
the acts as without a word, and exits 2 ahead of its first act where the state directory is not a directory of
mode 0700 that its user owns and, under a word of the event arm, where the pattern holds no fill behind an
invalidation. It judges the word again behind the open record it admits and ahead of its connection, and
exits 2 there with no ledger and no pattern record written. It appends a row for the held act only behind
the owner's acknowledgment,
which a held owner writes under acked alone. Once cell-hold.<ordinal> of the last start reads whole and names
the fill's run, cycle, start, instant, key and version, fill syncs the state directory, so that the record's
entry is on disk, and prints INSTANT <name> as one flushed line; standard output has one limit to take it.
Under acked it prints the line only behind the synced append of the held fill's row, so the ledger holds that
row ahead of the line; under the five other words a held fill leaves no row. Behind the line fill stays for
one whole limit, counted from the return of the held act's call, and exits 1. It exits 1 with no INSTANT line
where the owner answers the held act under a word other than acked, where the record names another run,
cycle, start, instant, key or version or is no record's line, where the directory's sync fails, and where
the channel ends with no record.
check under a word and the event arm prints the cell's RESULT with ok false where the cell's verdict passes
and, in this order: the open is not cold (check:cold-open); no interrupted start is found, or that start's
cell-hold.<ordinal> is absent, is no record's line, is of another run, cycle or start, or names another
instant than the word or another key or version than the pattern's held act (check:hold-record); the ledger,
as it stood ahead of this check's refills, holds other rows than those of the pattern's acts ahead of the
held one, with the held fill's row under acked alone, or a row under another session than the interrupted
start's open record states (check:held-ledger); the interrupted start's record states the boot id that check
reads of its host, the judged start's record states another than that reading,
or one of the three is unread or has another form than a boot id's (check:same-boot); a key answered a read
with a hit ahead of this check's refill of it (check:hit-ahead-of-refill). It publishes cell-check.<ordinal>
with that result and a member hold, under the ledger's lock, ahead of RESULT. The member states what the
check judged: the instant,
the interrupted start's ordinal, the boot ids of both starts' records and of the check's host, and the held
act's key and version, each null where it was not read. A cycle is checked once: check lodges its report only
at a free name, and exits 2 ahead of its first request where cell-check.<ordinal> of the last start stands.
The interrupted start is the latest start below the judged one whose open record reads warm or cold. The
search for it passes a start with a refused open and a start with no owner's record, and finds none at a
start with a tenure record and no open record, at one with an owner's record and no tenure record and at a
record that does not read.
A passed start whose open record names a session or the reason code publication, or does not read, reached
the disk, and check then reads check:hold-record.
check chooses between these rules and the cell's own by the open record of the last start, ahead of its
first request, and holds that choice to the open it judges: where the two differ it refuses its connection,
sends no request, adds no row and exits 1 with no RESULT. Behind a fixture owner's open record, a check with
no word or under the control arm exits 2 where the state directory holds a cell-hold record. Behind
another owner's open record than the fixture's, check exits 2 where the state directory holds a cell-hold
record, under either arm and whatever its word, ahead of its first request and at the open it judges.
An owner behind an earlier start's whole hold record refuses a medium that reads unformatted, with the open's
reason code Unformatted, whatever its own words name: a format there would hand check an empty cache that
reads as a cold open. On a disk that one host reaches, the blank medium's code is BlankDevice.
What the states and the check leave unshown: at data-sent the owner has collected no end of a write, and the
disk normally ends the write ahead of the reset, so a pass is no evidence of a write in flight at the cut.
The two boot ids say that another boot was read. They say nothing of the host's name, of the way the host went
down, or of a stop ahead of it: the controller's own record of the reset holds these. A hit behind a refill
has the old tenure's key, version and bytes, so a pass says nothing of hits behind the refills.";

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

/// `worded` reads the arm and the instant's word, each held to its own words under either arm.
///
/// # Errors
///
/// `worded` returns the arm's name for an arm that is neither `event` nor `control`, and the instant's name
/// with [`WORDS`] for a word outside [`Instant::ALL`] or a value that is not UTF-8.
fn worded(var: Var<'_>) -> Result<(Arm, Option<Instant>), String> {
    let reader = Reader(var);
    let arm = Arm::parse(reader.set(ARM)?.as_deref()).ok_or_else(|| Reader::name(ARM))?;
    let rule = "unset, or one of the six named states of a fill";
    let Some(word) = reader.set(INSTANT).map_err(|_| refused(rule))? else {
        return Ok((arm, None));
    };
    let instant = Instant::parse(&word).ok_or_else(|| refused(rule))?;
    Ok((arm, Some(instant)))
}

/// `named` returns the instant that the command's words arm: `None` for an unset word and under the control arm.
///
/// # Errors
///
/// `named` returns the errors of [`worded`].
pub(crate) fn named(var: Var<'_>) -> Result<Option<Instant>, String> {
    worded(var).map(|(arm, word)| word.filter(|_| arm == Arm::Event))
}

/// `Worded` is the owner object of a fixture start: the kind's own, with the two variables of a hold, the
/// exercise's word and the clock's words among the names its unit reads. Its unit gets the hold's two for an
/// armed start, the exercise's for a start that [`commands::in_service`] admits, and the clock's and the
/// lifetime's as [`super::hosted::starting`] gives them. Every other call passes to the kind's object
/// unchanged.
pub(crate) struct Worded(Box<dyn Owner>, Option<Instant>, bool, Vec<(String, String)>);

/// `owning` wraps the owner object that `kind` makes with the instant, the exercise and the clock `var` names.
///
/// # Errors
///
/// `owning` returns the errors of [`named`], of `kind`, of [`commands::in_service`] and of
/// [`super::hosted::starting`].
pub(crate) fn owning<'k>(
    var: Var<'k>,
    kind: Kind<'k>,
) -> impl Fn(super::binding::Binder, Option<&str>) -> Result<Box<dyn Owner>, String> + 'k {
    move |binder, word| {
        let (instant, owner) = (named(var)?, kind(binder, word)?);
        let in_service = commands::in_service(var, &*owner)?;
        let clocked = super::hosted::starting(var, owner.state_dir())?;
        Ok(Box::new(Worded(owner, instant, in_service, clocked)))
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
        if self.2 {
            let word = commands::IN_SERVICE.to_owned();
            passed.push((Reader::name(commands::EXERCISE), word));
        }
        passed.extend(self.3.iter().cloned());
        passed
    }

    fn read_names(&self) -> Vec<String> {
        let mut names = self.0.read_names();
        let clock = [
            super::clocked::VARIABLE,
            super::hosted::LIFETIME,
            super::hosted::RESTART,
        ];
        for name in [ARM, INSTANT, commands::EXERCISE]
            .into_iter()
            .chain(clock)
            .map(Reader::name)
        {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        self.0.recorded_serial()
    }

    #[cfg(test)]
    fn stated_volume(&self) -> Option<String> {
        self.0.stated_volume()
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

    fn owned(&self, base: &Base, ordinal: u64) -> bool {
        self.form == HOLD_FORM
            && self.run == base.run
            && self.cycle == base.cycle
            && self.ordinal == ordinal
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
    /// The held act as the pattern sends it: operation, key, version and class.
    fill: Request,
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
    static BEHIND: Cell<bool> = const { Cell::new(false) };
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

/// `installed` arms the calling thread's tenure of start `ordinal` to hold the request `fill` at `instant`.
/// `park` runs once, at the hold, behind the record's lodging.
pub(crate) fn installed(
    (instant, fill): (Instant, Request),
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
        fill,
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
            key: self.fill.key,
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

/// The server calls `asked` with each request it starts. The hold's fill, equal in key, version and class, behind its key's
/// acknowledged invalidation becomes the target; a request behind the target ends the arming.
pub(crate) fn asked(id: u64, request: Request) {
    hooked(|hold| {
        hold.flight = Some((id, request));
        hold.stage = match hold.stage {
            Stage::Waiting { invalidated: true } if request == hold.fill => Stage::Target {
                id,
                version: request.version,
                replying: false,
            },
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
                if acked && request.op == Op::Invalidate && request.key == hold.fill.key =>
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

/// The server calls `left` when it closes the connection. If closing the connection discards the target's
/// queued reply, `left` ends the arming.
pub(crate) fn left() {
    hooked(|hold| {
        if matches!(hold.stage, Stage::Target { replying: true, .. }) {
            hold.stage = Stage::Over;
        }
        None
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

/// The owner calls `polled` behind each poll with a reader of a pending fill's progress, which reads nothing
/// where the rig read a failure or the volume is lost. `data-sent` stands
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

/// What [`arm`] leaves on the owner's thread for its tenure: an installed hold, or the mark of an owner that
/// stands behind an earlier start's hold record.
#[must_use = "the thread's hold or mark is removed when this value drops"]
pub(crate) enum Armed {
    Hold(Installed),
    Behind(Behind),
}

/// `Behind` clears its thread's mark at its drop, on return and on unwind.
pub(crate) struct Behind(std::marker::PhantomData<*const ()>);

impl Drop for Behind {
    fn drop(&mut self) {
        BEHIND.set(false);
    }
}

/// `formats` is false on the thread of an owner behind an earlier start's hold record. Its cold open then
/// refuses an unformatted medium with `Unformatted`: a format behind the cut would hand the check an empty
/// cache that reads as a cold open.
pub(crate) fn formats() -> bool {
    !BEHIND.get()
}

/// `arm` installs the hold of the owner of start `ordinal` for the tenure that runs next on the calling thread.
/// It returns [`Armed::Behind`] where a whole hold record of an earlier start of the cycle stands, whatever the
/// owner's words name, and `None` where no such record stands and the words name no instant.
/// `loaded` is the SHA-256 of the workload the owner loaded.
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
) -> Result<Option<Armed>, String> {
    let instant = named(var)?;
    let dir = exercise.base.state.as_path();
    let held =
        ordinals(dir, HOLD).map_err(|error| format!("the hold records: {:?}", error.kind()))?;
    if held.iter().any(|&start| start >= ordinal) {
        return Err(format!(
            "a hold record of start {ordinal} or of a later start stands"
        ));
    }
    for &start in &held {
        let whole =
            Record::read(dir, start)?.is_some_and(|record| record.owned(&exercise.base, start));
        if !whole {
            let name = record_name(HOLD, start);
            return Err(format!(
                "{name} is no hold record of this run, cycle and start"
            ));
        }
    }
    if !held.is_empty() {
        BEHIND.set(true);
        return Ok(Some(Armed::Behind(Behind(std::marker::PhantomData))));
    }
    let Some(instant) = instant else {
        return Ok(None);
    };
    let name = record_name(HOLD, ordinal);
    if state::staged(dir, &name) {
        return Err(format!(
            "{name}.tmp stands, and the hold's record could not be lodged"
        ));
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
    let fill = Request {
        op: act.op,
        key: act.key,
        version: act.version,
        class: pattern.class(act.key),
    };
    let clock = Box::new(super::measure::clock_us);
    Ok(Some(Armed::Hold(installed(
        (instant, fill),
        (&exercise.base, ordinal),
        clock,
        parked(),
    ))))
}

/// `held_under` returns the instant a fill's words arm behind `open`: what [`named`] reads behind a fixture
/// owner's open record, and `None` behind a gated owner's, whose commands read the word themselves.
fn held_under(var: Var<'_>, open: &Opening) -> Result<Option<Instant>, String> {
    match open.composition {
        Composition::Fixture => named(var),
        Composition::Cache { .. } => Ok(None),
    }
}

const UNNAMED: &str =
    "KESTRIKE_CELL_INSTANT: the cycle holds a hold record, and the check's words arm no instant";
const OTHER_CHECK: &str =
    "the open the check judges asks for another check than the one under its word";
const REOPENED: &str = "KESTRIKE_CELL_INSTANT: the cycle holds a hold record, and the open the check judges is no fixture owner's";
const UNPUBLISHED: &str = "publication";

/// `judged_under` returns the instant a check judges the open `open` of the state directory `dir` under: the
/// word's instant behind a fixture owner's open record under the event arm. If `dir` has no hold record,
/// `judged_under` returns `None` for a gated owner's record. For a fixture owner's record, it returns `None`
/// under the control arm or when the event arm supplies no instant.
///
/// # Errors
///
/// `judged_under` returns the errors of [`worded`] and the error kind of the hold records' listing. Where the
/// directory holds a hold record it returns [`REOPENED`] behind a gated owner's record, and [`UNNAMED`] behind
/// a fixture owner's record under the control arm or with no word under the event arm.
fn judged_under(var: Var<'_>, dir: &Path, open: &Opening) -> Result<Option<Instant>, String> {
    let held = || {
        let held = ordinals(dir, HOLD);
        let held = held.map_err(|error| format!("the hold records: {:?}", error.kind()))?;
        Ok::<_, String>(!held.is_empty())
    };
    if open.composition != Composition::Fixture {
        return match held()? {
            true => Err(REOPENED.to_owned()),
            false => Ok(None),
        };
    }
    match worded(var)? {
        (Arm::Event, Some(instant)) => Ok(Some(instant)),
        (Arm::Control, _) | (Arm::Event, None) => match held()? {
            true => Err(UNNAMED.to_owned()),
            false => Ok(None),
        },
    }
}

/// `ahead` reads the open record of the state directory's last start and returns `choose` for it. It returns
/// `None` where the directory holds no start and where the last start left no open record: the cell's own
/// command then reads the directory and refuses it in its own words.
///
/// # Errors
///
/// `ahead` returns the listing's error kind, the refusal of an open record that stands and does not read,
/// and the errors of `choose`.
fn ahead(
    exercise: &Exercise,
    choose: impl FnOnce(&Opening) -> Result<Option<Instant>, String>,
) -> Result<Option<Instant>, String> {
    let (dir, base) = (exercise.base.state.as_path(), &exercise.base);
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    if last == 0 {
        return Ok(None);
    }
    match opening(dir, last, base)? {
        Some((open, _)) => choose(&open),
        None => Ok(None),
    }
}

/// `filled_ahead` is the instant a fill of `exercise` would run under by the last start's open record, read
/// ahead of the fill's own reads so that a refused word exits 2 with no record added.
///
/// # Errors
///
/// As [`ahead`] with [`held_under`].
pub(crate) fn filled_ahead(var: Var<'_>, exercise: &Exercise) -> Result<Option<Instant>, String> {
    if var(&Reader::name(INSTANT)).is_none() {
        return Ok(None);
    }
    ahead(exercise, |open| held_under(var, open))
}

/// `checked_ahead` is the instant a check of `exercise` would judge under by the last start's open record, read
/// ahead of the check's own reads so that a refused or missing word exits 2 ahead of any request. The check
/// holds its choice to the open it judges: [`plainly`] and [`held_check`] read [`judged_under`] again for the
/// open record the cell's check connects under.
///
/// # Errors
///
/// As [`ahead`] with [`judged_under`].
pub(crate) fn checked_ahead(var: Var<'_>, exercise: &Exercise) -> Result<Option<Instant>, String> {
    ahead(exercise, |open| {
        judged_under(var, &exercise.base.state, open)
    })
}

/// `plainly` holds the cell's own check to the open it judges: it returns `Ok` where [`judged_under`] reads
/// no instant for `opening`. A check that [`checked_ahead`] sent to the cell's own check calls it at its
/// connection, ahead of any request.
///
/// # Errors
///
/// `plainly` returns the errors of [`judged_under`], and a refusal where that open asks for the held check.
pub(crate) fn plainly(var: Var<'_>, exercise: &Exercise, opening: &Opening) -> Result<(), String> {
    match judged_under(var, &exercise.base.state, opening)? {
        None => Ok(()),
        Some(instant) => Err(format!(
            "the judged open asks for the check under {}, and the check read no such open ahead of it",
            instant.word()
        )),
    }
}

pub(crate) type Plain<'a, C> =
    Box<dyn FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String> + 'a>;

pub(crate) fn plain_check<'a, C: Call + 'a, L: 'a>(
    var: Var<'a>,
    (listening, connect): (
        L,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String> + 'a,
    ),
    check: impl FnOnce((L, Plain<'a, C>)) -> i32,
) -> i32 {
    let reopened = std::rc::Rc::new(Cell::new(false));
    let noted = std::rc::Rc::clone(&reopened);
    let plain: Plain<'a, C> = Box::new(
        move |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
            if let Err(reason) = plainly(var, exercise, opening) {
                noted.set(reason == REOPENED);
                return Err(match noted.get() {
                    true => format!("{reason}\n{USAGE}"),
                    false => reason,
                });
            }
            connect(exercise, pattern, opening)
        },
    );
    let exit = check((listening, plain));
    match reopened.get() {
        true => 2,
        false => exit,
    }
}

/// `filled` is the cell's `fill` for `exercise`, run by the user `owner`.
/// Ahead of its connection it exits 2 for a word [`filled_ahead`] refuses, for a state directory
/// [`state_held`] refuses and for a pattern with no act to hold. Behind the connection the open record the
/// fill admitted decides: with no instant behind it the acts go as [`exercise::filled`] sends them, and under
/// an instant [`held_fill`] sends them. `out` takes the `INSTANT` line and `clock` bounds the waits.
pub(crate) fn filled<C: Call>(
    var: Var<'_>,
    (exercise, owner): (&Exercise, u32),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (out, clock): (&mut (impl Write + Send), &mut dyn FnMut() -> Option<u64>),
) -> i32 {
    let held = match var(&Reader::name(INSTANT)) {
        None => Ok(None),
        Some(_) => outside_state(&exercise.base.state, &inputs(exercise))
            .and_then(|()| state_held(&exercise.base.state, owner))
            .map(Some),
    };
    let held = match held {
        Ok(held) => held,
        Err(reason) => return usage(&reason),
    };
    let within = held.as_ref().map(|held| {
        let mut exercise = exercise.clone();
        exercise.base.state = pinned(held);
        exercise
    });
    let exercise = within.as_ref().unwrap_or(exercise);
    let ahead = filled_ahead(var, exercise).and_then(|held| match held {
        None => Ok(()),
        Some(_) => exercise
            .snapshot()
            .and_then(|workload| exercise.shaped(&workload, None))
            .and_then(|(pattern, _)| held_act(&pattern).map(drop).ok_or(NO_ACT.to_owned())),
    });
    if let Err(reason) = ahead {
        return usage(&reason);
    }
    filled_behind(var, exercise, connect, (out, clock))
}

pub(crate) fn filled_behind<C: Call>(
    var: Var<'_>,
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (out, clock): (&mut (impl Write + Send), &mut dyn FnMut() -> Option<u64>),
) -> i32 {
    let refused = Cell::new(false);
    let connect = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        if let Err(reason) = held_under(var, opening) {
            refused.set(true);
            return Err(format!("{reason}\n{USAGE}"));
        }
        connect(exercise, pattern, opening)
    };
    let exit = commands::filled_by(
        exercise,
        connect,
        |call, book, (open, last, session), pattern| match held_under(var, open)? {
            None => commands::filled_line(call, book, session, pattern, out),
            Some(instant) => {
                let (at, _) = held_act(pattern).ok_or(NO_ACT)?;
                let start = (&exercise.base, last, session);
                held_fill(call, book, start, (pattern, at), instant, (out, clock))
            }
        },
    );
    match refused.get() {
        true => 2,
        false => exit,
    }
}

/// `Ended` raises its flag at its drop, so the reader of the hold record ends where the fill's scope unwinds.
struct Ended<'f>(&'f AtomicBool);

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// `held_fill` sends the pattern's acts up to the held act, the act at place `at`, as the cell's fill sends
/// them, and then the held act. While that act's call waits for its reply, a second thread reads for the hold
/// record of start `ordinal` ([`watched`]). Under `acked` that thread prints only behind the append of the
/// held act's row, and `held_fill` waits one limit for its line. Behind the `INSTANT` line `held_fill` stays
/// for one whole limit, counted from the return of the held act's call.
///
/// # Errors
///
/// `held_fill` always returns an error: the refusal of an act ahead of the held one, the refusal of the hold
/// record, of its directory's sync or of the line's write, the held act's own error where no line was
/// printed, and behind the `INSTANT` line the statement that the hold stood for the limit.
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
    let dir = base.state.as_path();
    let (done, appended) = (AtomicBool::new(false), AtomicBool::new(false));
    let gate = (instant == Instant::Acked).then_some(&appended);
    let (acted, printed) = std::thread::scope(|scope| {
        let watcher =
            scope.spawn(|| watched(dir, &expected, (&done, gate), &state::sync_directory, out));
        let _ended = Ended(&done);
        let acted = exercise::acted(call, book, session, pattern, act);
        if acted.is_ok() && instant == Instant::Acked {
            appended.store(true, Ordering::Release);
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

/// `watched` reads `cell-hold.<ordinal>` in `dir` once per [`WATCH`] until it prints or `done` is raised, and
/// reads it once more behind `done`. A record that stands must equal `expected` in every member but the
/// clock's reading. Where `gate` is given, the record counts only once `gate` is raised. For a record that
/// counts, `watched` runs `sync` on `dir`, so the record's entry is on disk, writes the line `INSTANT <word>`
/// to `out`, flushed, and returns `true`. It returns `false` where no record counts behind `done`.
///
/// # Errors
///
/// `watched` returns the refusal of [`Record::read`], a record that names another run, cycle, start, instant,
/// key or version than `expected`, the failure of `sync` and the failure of the line's write.
pub(crate) fn watched(
    dir: &Path,
    expected: &Record,
    (done, gate): (&AtomicBool, Option<&AtomicBool>),
    sync: &(dyn Fn(&Path) -> std::io::Result<()> + Sync),
    out: &mut impl Write,
) -> Result<bool, String> {
    let name = record_name(HOLD, expected.ordinal);
    loop {
        let last = done.load(Ordering::Acquire);
        let open = gate.is_none_or(|gate| gate.load(Ordering::Acquire));
        if let Some(record) = Record::read(dir, expected.ordinal)? {
            let stated = Record {
                at_us: None,
                ..record
            };
            if stated != *expected {
                return Err(format!(
                    "{name} names another run, cycle, start, instant, key or version than the fill's held act"
                ));
            }
            if open {
                sync(dir).map_err(|error| format!("{name}: its directory: {:?}", error.kind()))?;
                return tagged(out, "INSTANT", &expected.instant)
                    .map(|()| true)
                    .map_err(|error| format!("standard output: {:?}", error.kind()));
            }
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

/// Standard output for the `INSTANT` line. Each write waits at most its limit, in seconds of `CLOCK_MONOTONIC`, for
/// the descriptor to take it, as the cell's other lines do.
pub(crate) struct Lined(pub(crate) u64);

impl Write for Lined {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut clock = super::measure::clock_us;
        let mut printed = super::tools::PrintedWithin {
            clock: &mut clock,
            limit_s: self.0,
        };
        printed.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) const COLD_OPEN: &str = "check:cold-open";
pub(crate) const HOLD_RECORD: &str = "check:hold-record";
pub(crate) const HELD_LEDGER: &str = "check:held-ledger";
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

struct Judged {
    act: Option<Act>,
    rows: Vec<(Op, u64, u64)>,
}

impl Judged {
    fn of(instant: Instant, pattern: &Pattern) -> Self {
        let held = held_act(pattern);
        let acked = instant == Instant::Acked;
        let sent = held.map_or(0, |(at, _)| at + usize::from(acked));
        let rows = pattern.steps().take(sent);
        Self {
            act: held.map(|(_, act)| act),
            rows: rows.map(|act| (act.op, act.key, act.version)).collect(),
        }
    }
}

/// What a held check read of its cycle, which it states in its report as the member `hold`.
struct Read<'r> {
    open: Option<&'r str>,
    /// The boot id the check read of its host.
    boot: Option<&'r str>,
    /// The check compares [`Judged::rows`] with the pre-refill ledger in order.
    asked: Option<&'r [(Op, u64, u64)]>,
    rows: &'r [Line],
    early: bool,
}

/// `verdict` names the first rule of a held cycle that the judged start `judged` fails, in the order of
/// [`WORDS`], or `None`, with the member `hold` of the check's report: the instant, the interrupted start, the
/// boot ids of both starts' records and of the check's host, and the held act's key and version. A record, a
/// listing or a boot id that cannot be read fails its rule and reads `null` in the member.
fn verdict(
    (dir, base): (&Path, &Base),
    judged: u64,
    (instant, act): (Instant, Option<Act>),
    read: &Read<'_>,
) -> (Option<&'static str>, Value) {
    let interrupted = exercise::preceding(dir, judged, base).ok().flatten();
    let interrupted = interrupted.map(|(start, _)| start);
    let stated = |start: u64| {
        let started = started(dir, start, base).ok()?;
        Some(started.boot_id).filter(|boot| super::binding::boot_id(boot))
    };
    let (before, opened) = (interrupted.and_then(stated), stated(judged));
    let now = read.boot.filter(|boot| super::binding::boot_id(boot));
    let hold = serde_json::json!({
        "instant": instant.word(),
        "interrupted": interrupted,
        "interrupted_boot_id": before,
        "judged_boot_id": opened,
        "boot_id": now,
        "key": act.map(|act| act.key),
        "version": act.map(|act| act.version),
    });
    let recorded = interrupted.is_some_and(|start| {
        let record = Record::read(dir, start).ok().flatten();
        let dry = ordinals(dir, "open").ok().is_some_and(|opens| {
            let mut between = (opens.into_iter()).filter(|&open| start < open && open < judged);
            between.all(|open| {
                let open = opening(dir, open, base).ok().flatten();
                open.is_some_and(|(open, _)| {
                    open.session.is_none() && open.reason_code != UNPUBLISHED
                })
            })
        });
        dry && record.is_some_and(|record| {
            record.owned(base, start)
                && record.instant == instant.word()
                && Some((record.key, record.version)) == act.map(|act| (act.key, act.version))
        })
    });
    let apart = match (&before, &opened, now) {
        (Some(before), Some(opened), Some(now)) => before != now && opened == now,
        _ => false,
    };
    let session = interrupted
        .and_then(|start| opening(dir, start, base).ok().flatten())
        .and_then(|(open, _)| open.session);
    let ledgered = read.asked.zip(session).is_some_and(|(asked, session)| {
        let rows = read.rows.iter();
        asked.len() == read.rows.len()
            && rows.zip(asked).all(|(row, asked)| {
                (row.op, row.key, row.version, row.session) == (asked.0, asked.1, asked.2, session)
            })
    });
    let fact = match () {
        () if read.open != Some("cold") => Some(COLD_OPEN),
        () if !recorded => Some(HOLD_RECORD),
        () if !ledgered => Some(HELD_LEDGER),
        () if !apart => Some(SAME_BOOT),
        () if read.early => Some(EARLY_HIT),
        () => None,
    };
    (fact, hold)
}

/// `held_check` runs the cell's check with its report and its lines held back, judges the cycle by
/// [`verdict`] where the cell's result reads ok, publishes the report with the result it prints and the
/// member `hold`, under the ledger's lock, and then writes `RESULT` and `CLOCK` to `out`.
pub(crate) fn held_check<C: Call>(
    var: Var<'_>,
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
    let _said = super::said::Deferred::begin();
    let configured = outside_state(&exercise.base.state, &inputs(&exercise));
    let held = match configured.and_then(|()| state_held(&exercise.base.state, owner)) {
        Ok(held) => held,
        Err(reason) => return usage(&reason),
    };
    exercise.base.state = pinned(&held);
    let (dir, base) = (exercise.base.state.as_path(), &exercise.base);
    let standing = last_start(dir).map(|last| record_name("check", last));
    let standing = standing.and_then(|name| match std::fs::symlink_metadata(dir.join(&name)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        entry => entry.map(|_| Some(name)),
    });
    match standing {
        Ok(None) => {}
        Ok(Some(name)) => return usage(&format!("{name} stands: a held cycle is checked once")),
        Err(error) => return usage(&format!("the check report: {:?}", error.kind())),
    }
    let (early, noted) = (Cell::new(false), RefCell::new(None));
    let reopened = Cell::new(false);
    let watched = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        match judged_under(var, &exercise.base.state, opening) {
            Ok(Some(judged)) if judged == instant => {}
            Err(reason) if reason == REOPENED => {
                reopened.set(true);
                return Err(format!("{reason}\n{USAGE}"));
            }
            _ => return Err(OTHER_CHECK.to_owned()),
        }
        *noted.borrow_mut() = Some(Judged::of(instant, pattern));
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
        return match reopened.get() {
            true => 2,
            false => exit,
        };
    }
    let noted = noted.take();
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
    let rows: &[Line] = kept.as_ref().map_or(&[], |(ledger, _)| &ledger.lines);
    let open = report["result"]["open"].as_str().map(str::to_owned);
    let read = Read {
        open: open.as_deref(),
        boot: seen.boot.as_deref(),
        asked: noted.as_ref().map(|judged| judged.rows.as_slice()),
        rows,
        early: early.get(),
    };
    let act = noted.as_ref().and_then(|judged| judged.act);
    let (fact, hold) = verdict((dir, base), ordinal, (instant, act), &read);
    report["hold"] = hold;
    if let (true, Some(fact)) = (report["result"]["ok"] == Value::Bool(true), fact) {
        let result = &mut report["result"];
        (result["ok"], result["reason_code"]) = (false.into(), fact.into());
        if let Some(members) = result.as_object_mut() {
            members.remove("order");
        }
    }
    let name = record_name("check", ordinal);
    if let Err(error) = state::lodged_first(dir, &name, format!("{report}\n").as_bytes()) {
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
