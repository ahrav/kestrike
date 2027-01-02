//! The nine named states of the cache's write path, the two words of a gated command that name one, the
//! launch of a start whose owner holds at a state of its open, and the fill that prints a state's line.
//!
//! Invariants:
//!
//! - ONE-RULE-FOR-THE-LINE: a cell interrupts the host behind `INSTANT`, so a fill prints it only behind
//!   the last look ([`lined_behind`]), which is the one place the line is written from and holds no rule of
//!   its own on a record. It asks the records of the directory the fill holds what the cycle's next start
//!   and its check will ask of them, by their own functions ([`point::credited`], [`point::filled`]): no
//!   form of a takeover and no record of a crash exercise, the start history and the start record, the
//!   writes record with its held write, the trip record, the pattern record and the ledger. Beside the
//!   records stand what only the moment shows: a live owner of the line's start ([`Owned::living`]), the
//!   sync of the state directory behind those reads, a reading of the clock inside the end of the fill's
//!   wait, and the fill's word, which a failed act that the hold does not explain closes ([`held_fill`]).
//!   A fill prints its line once, through a writer whose write waits at most the exercise's limit
//!   ([`held_printed`]), and with no such hold it prints none and exits 1.
//! - HELD-IS-PROGRESS: `HELD` is a held start's own line of progress, written from the same place behind
//!   the same look at the records and a unit that a listing shows live in the start's wait
//!   ([`held_submitted`]). It gives a cell no leave to interrupt the host.
//! - ONE-EXERCISE: a fill at a state holds its cycle, ahead of any record and of any act, to no form of a
//!   takeover and to no record of a crash exercise ([`held_filled`]), as the gated check does.
//! - CELL'S-STEPS: the held launch ([`held_launched`]) takes the steps of the cell's launch ahead of the
//!   unit's submit, in their order, and submits the unit through the cell's own function. A case holds the
//!   restated steps to the cell's text. A start is held only where the unit it launches is handed a state
//!   whose write the open issues and no writes record stands ([`held_at`]); every other start is launched by
//!   the launch it was handed. The choice stands once, behind the composition that the two disk kinds'
//!   starts share ([`dispatched`]).
//! - POINT-WORDS: `KESTRIKE_CELL_POINT` names a state of [`Instant::POINTS`], and `KESTRIKE_CELL_INSTANT` a
//!   state of [`Instant::ALL`].
//! - EVENT-ALONE: The writes record's reader, [`named`], reads the instant's word under the event arm alone.
//!   Under the control arm it names no state of the write path, whatever the instant's word holds. The arm is
//!   that reader's: the crash's reader knows none and reads the word under either. The cell's reader of a
//!   command's exercise reads the arm's word too, so a gated command observes it once ([`once`]) and hands
//!   both readers the one value: the check, so that the cell's verdict was given under the arm the case
//!   judged by, and the start and the owner, behind the crash's read.
//! - ONE-WORD-TWO-READERS: The instant's variable also names the instant of a crash exercise's kill, which
//!   [`super::instants::Given::read`] reads, and that reader refuses a word outside its nine. The gated start
//!   and its owner observe the variable once ([`observed`]) and route that one value: they hand it to the
//!   crash's reader through [`crash_words`], where a word of the nine reads as absent, and
//!   [`named`] reads an empty word and a word of that reader's nine as no state. So a command arms by at most
//!   one of the two readers and hands its unit that reader's settings alone, and a word that neither takes is
//!   refused once, by the crash's reader, which both commands call first, with this module's text beside its
//!   line ([`beside`]).
//! - NO-CRASH-AT-CHECK: A gated check reads the instant's word through this module's reader alone, and reads
//!   no crash. Under the event arm it judges the reading of a cycle that holds a state of the write path, so
//!   it refuses a word of a crash's instant ([`Word::Crash`]): read as no instant, the word would leave the
//!   check with no hold and no reading, and the cell's pass would stand as an event check's verdict.

use std::cell::Cell;
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use super::super::cell::binding::{Host, Manifest, OwnerLock, Recorded};
use super::super::cell::channel::{Call, Reply};
use super::super::cell::commands::{
    self, BUSY, LIFECYCLE, Owner, PATTERN, Var, admitted_start, blank, exit_told, exited,
    held_or_kept, idle_with_room, inputs, last_open, launch_of, lifecycle, once_each, opened_by,
    outside_state, own_euid, patterned, pinned, prelaunch, released, roomed, spelled, state_held,
    stated_as, submitted, usage, within,
};
use super::super::cell::exercise::{
    self, Exercise, FILL_RESERVE, acted, last_start, opened_launch, record_name, reserved,
    start_record,
};
use super::super::cell::holds::Lined;
use super::super::cell::inputs::{Base, Launch, Reader};
use super::super::cell::ledger::{Book, Ledger, Line};
use super::super::cell::measure::{
    bind_by, carried, clock_us, handed_serial, held_to, inside, reused_under, tagged,
};
use super::super::cell::ops::Request;
use super::super::cell::pattern::{Act, Pattern};
use super::super::cell::rules::{Arm, Opening};
use super::super::cell::tools::{Clock, PrintedWithin, window};
use super::super::cell::units::{
    Live, Runner, Stopped, Systemd, Units, Unlaunched, prefix, unit_name,
};
use super::super::cell::{binding, measure, replace, returned, said, state};
use super::crash::{self, Ended, Shared, failed, unanswered};
use super::hold::{self, TRIP};
use super::point;

pub(crate) const ARM: &str = "ARM";
pub(crate) const INSTANT: &str = "INSTANT";

/// The text a refusal of the instant's word prints ahead of the cell's usage text.
pub(crate) const WORDS: &str = "\
The gated start and its owner also read:
  KESTRIKE_CELL_ARM          event, or unset, has them read KESTRIKE_CELL_INSTANT for a state of the write path;
                             under control they read no such state, the owner's unit gets neither word of the
                             writes record and the tenure runs unrecorded. The arm is the writes record's: a
                             crash's instant is read under either arm, and so is a word of neither list
  KESTRIKE_CELL_INSTANT      unset, or one of activation-write, root-slot-write, root-slot-landed, segment-write,
                             segment-landed, header-write, header-landed, suffix-write, suffix-landed; another word
                             exits 2, and so does root-slot-landed on the network-disk kind; an empty word and a
                             word of a crash's instant (payload-write-outstanding, suffix-write-outstanding,
                             streaming, walk-done, unit-written, units-verified, publish-submitted, publish-committed,
                             late) name no state here. suffix-write is a state of the write path, read under
                             the event arm alone; suffix-write-outstanding is a crash's instant, read under either.
                             The check of gated::commands reads the same two words and no crash: under event it
                             exits 2 for a word of a crash's instant, since it then judges a state's reading and
                             takes no pass on such a word. A crash exercise's cycle is judged by
                             gated::crash::check, which reads no instant's word and takes each interrupted
                             start's instant from its cell-armed.<ordinal> record under either arm
  KESTRIKE_CELL_POINT        unset or empty, or one of segment-write, segment-landed, header-write, header-landed,
                             suffix-write, suffix-landed, checkpoint-write, checkpoint-landed, invalidation-write,
                             invalidation-landed: the point of a crash exercise's kill, read under either arm.
                             Another word exits 2, and so does a point beside a nonempty KESTRIKE_CELL_INSTANT,
                             a point other than the one the cycle's cell-writes states, and checkpoint-write or
                             checkpoint-landed beside KESTRIKE_CELL_CEILING in the cycle's first tenure
With an instant, the cycle's first tenure writes cell-writes in the state directory: a header line, then,
where the tenure arms a hold, a line of the regions that hold was armed by, a
line behind each driver's attach that states the attach's facts and the persistence profile the cache
derives from them, a
synced line ahead of each write it passes to the device and of each write completion it hands to the cache, a
line ahead of each read of the cache's that starts in the root area and a line behind each write the device
refused. The gated attach makes no read of its own ahead of the cache, so each such read has a line. A
cell-writes of another run, cycle or instant, one that opens with no header and one that states a start whose
start record or tenure record does not stand, or whose start record is not the one its header states by its
digest, exit 2; so does, at the owner, one that states the owner's own
start or a later one. A start and an owner that find no cell-writes behind an earlier start's tenure record
exit 2 as well: the record of the cycle's first tenure is lost or was never begun, and a later start begins
none in its place. An owner that finds cell-writes and no cell-reading of its own start exits 2 ahead of its
first device command: its start read nothing of the device, as a start that reused a standing bind or read
its words ahead of the record, and a later tenure writes to no device that its own start did not read. A
start that finds its cycle's cell-writes and runs its bind step reads each piece a
completed write left on the device, ahead of its bind or, where the kernel's node gives no read, through its
owner's driver ahead of the cache, a road that gives no read on a cell while that driver stands under the
medium gate, and writes cell-reading. The gated check then prints a passing result of the
cell's check with ok false and check:reading where that reading does not stand whole, and with
check:completed-write where a piece read short or with other bytes, but for a failure that is the held
unit's alone, which reads check:held-unit.
With an instant the cycle's first tenure also holds the first write that the instant names: it reads the
write's range through its driver, keeps the write of a -write state from the device or withholds the
completion of a -landed state's, appends the hold's line to cell-writes, makes the mark cell-trip-pending
durable, replaces cell-trip, takes the mark away once that publish returned, and parks. Where the mark's
removal does not return, it parks where no entry is seen at the mark's name, and beside an entry there it
does not park and withdraws the cell-trip it published. A
cell-trip beside no cell-writes, one beside cell-trip-pending, one that is no trip record's line, and one
of another tenure than
cell-writes states, exit 2. The start that
finds its cycle's cell-writes reads the held unit behind the record's pieces, and the gated check prints
check:held-unit where that unit does not read whole as its hold requires, as it stood at the hold for a kept
write and as the write's for a landed one, and where the cycle held no unit.
A start whose word names a state of the write path takes that one exercise: beside a form of a takeover
and beside a point it exits 2 ahead of its launch.
A start whose unit holds at activation-write or root-slot-write, a state of its open, is a held start: once
the records of its own start and state stand as the cycle's next start and its check will ask them, and the
service manager lists its unit as active and as this start's, it syncs the state directory, reads its clock,
prints HELD with the state's name and exits 0, with its unit left at the hold, no device handed back and no
open record. HELD is the start's own line of progress: a cell starts the fill behind the start's exit 0, and
interrupts the host behind INSTANT alone. The cell's line on a unit that ended with no open record is of a
unit that ended, as one that ended behind its cell-trip; a held start's unit stays until the interruption or
a stop ends it. A start under segment-write or segment-landed exits 2 ahead of its bind where one class of
its workload gives a record no longer than the shape's buffer, and under header-write or header-landed where
no fill of its pattern gives a longer one: such a record is one write command.
The fill of gated::commands reads the same two words. With a state it takes the cycle of that one exercise:
it exits 2 ahead of any record and act over a cycle of a takeover or of a crash exercise. It prints INSTANT
with the state's name once, behind one last look: the records of the last start and of that state as the
cycle's next start and its check will ask them, cell-writes with the line of its held write among them, the
cycle's cell-pattern as the text of the fill's own exercise, the ledger as this cycle's with the acts the
fill wrote, a unit of that start that is listed as active and shown as that start's, a sync of the state
directory and a reading of the clock inside the end of the fill's wait. For a state of the open it sends no
act: its wait ends one limit behind its entry, it holds its seed and its key count to the held start's
cell-gated and lays cell-pattern itself. For a state of a fill it sends the pattern's acts, and its wait ends
one limit behind the end of those acts: behind the last acknowledgment it waits to that end, and behind a
call that ended with no reply or at its limit, the one failed act a hold explains, it looks once more at
once and waits for nothing further. Every other failed act fails the fill, ahead of the line or behind a
line that is whole. It exits 1 with no line where no look read a confirmed record of the hold, and where no
live unit of that start is shown; with no state it is the cell's fill.";

/// One named state of the write path. [`Instant::ALL`] and [`WORDS`] list the nine in one order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Instant {
    ActivationWrite,
    RootSlotWrite,
    RootSlotLanded,
    SegmentWrite,
    SegmentLanded,
    HeaderWrite,
    HeaderLanded,
    SuffixWrite,
    SuffixLanded,
    CheckpointWrite,
    CheckpointLanded,
    InvalidationWrite,
    InvalidationLanded,
}

impl Instant {
    pub(crate) const ALL: [Self; 9] = [
        Self::ActivationWrite,
        Self::RootSlotWrite,
        Self::RootSlotLanded,
        Self::SegmentWrite,
        Self::SegmentLanded,
        Self::HeaderWrite,
        Self::HeaderLanded,
        Self::SuffixWrite,
        Self::SuffixLanded,
    ];

    pub(crate) const POINTS: [Self; 10] = [
        Self::SegmentWrite,
        Self::SegmentLanded,
        Self::HeaderWrite,
        Self::HeaderLanded,
        Self::SuffixWrite,
        Self::SuffixLanded,
        Self::CheckpointWrite,
        Self::CheckpointLanded,
        Self::InvalidationWrite,
        Self::InvalidationLanded,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ActivationWrite => "activation-write",
            Self::RootSlotWrite => "root-slot-write",
            Self::RootSlotLanded => "root-slot-landed",
            Self::SegmentWrite => "segment-write",
            Self::SegmentLanded => "segment-landed",
            Self::HeaderWrite => "header-write",
            Self::HeaderLanded => "header-landed",
            Self::SuffixWrite => "suffix-write",
            Self::SuffixLanded => "suffix-landed",
            Self::CheckpointWrite => "checkpoint-write",
            Self::CheckpointLanded => "checkpoint-landed",
            Self::InvalidationWrite => "invalidation-write",
            Self::InvalidationLanded => "invalidation-landed",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        let stated = Self::ALL.into_iter().chain(Self::POINTS);
        stated.into_iter().find(|instant| instant.name() == name)
    }

    fn worded(word: &str) -> Option<Self> {
        Self::parse(word).filter(|instant| Self::ALL.contains(instant))
    }

    /// Whether the state keeps its write from the device, a `-write` state. A `-landed` state passes the
    /// write on and withholds its completion. The match names each state, so a new one states which it is.
    pub(crate) fn keeps(self) -> bool {
        match self {
            Self::ActivationWrite
            | Self::RootSlotWrite
            | Self::SegmentWrite
            | Self::HeaderWrite
            | Self::SuffixWrite
            | Self::CheckpointWrite
            | Self::InvalidationWrite => true,
            Self::RootSlotLanded
            | Self::SegmentLanded
            | Self::HeaderLanded
            | Self::SuffixLanded
            | Self::CheckpointLanded
            | Self::InvalidationLanded => false,
        }
    }

    /// Whether the state's write is one the open issues, so that the hold stands in the cycle's first
    /// `start` and that start is a held one: the activation record's and the root slot's. The six others
    /// are writes of a fill, behind the open.
    pub(crate) fn opens(self) -> bool {
        matches!(
            self,
            Self::ActivationWrite | Self::RootSlotWrite | Self::RootSlotLanded
        )
    }

    /// The two variables a gated start sets for its owner's unit.
    pub(crate) fn passed(self) -> [(String, String); 2] {
        [
            (Reader::name(ARM), Arm::Event.word().to_owned()),
            (Reader::name(INSTANT), self.name().to_owned()),
        ]
    }
}

/// The full names of the two variables the gated owner reads beside the cell's.
pub(crate) fn read_names() -> [String; 2] {
    [Reader::name(ARM), Reader::name(INSTANT)]
}

/// `refused` is the reason of a refused instant: the word's name, `rule` and the gated module's text of the words.
pub(crate) fn refused(rule: &str) -> String {
    format!("{}: {rule}\n{WORDS}", Reader::name(INSTANT))
}

/// What the instant's word names to the writes record's reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    /// No state: the control arm, an unset word or an empty one.
    Unset,
    /// A word of a crash's instant ([`super::instants::Instant`]), under the event arm: no state either. A
    /// start and an owner route it to the crash's reader; a check, which reads no crash, refuses it.
    Crash,
    /// One of the nine named states.
    State(Instant),
}

/// `named` reads the instant the command's words name: `None` under the control arm, where the instant's word is
/// unset or empty, and where it is a word of a crash's instant ([`super::instants::Instant`]).
///
/// # Errors
///
/// As [`worded`].
pub(crate) fn named(var: Var<'_>) -> Result<Option<Instant>, String> {
    worded(var).map(|word| match word {
        Word::State(instant) => Some(instant),
        Word::Unset | Word::Crash => None,
    })
}

/// `worded` reads what the instant's word names to the writes record's reader, with one read of each of the
/// two variables.
pub(crate) fn worded(var: Var<'_>) -> Result<Word, String> {
    let reader = Reader(var);
    let arm = reader.set(ARM)?;
    let arm = Arm::parse(arm.as_deref())
        .ok_or_else(|| Reader::refused(ARM, arm.as_deref().unwrap_or(""), Arm::WORDS))?;
    if arm == Arm::Control {
        return Ok(Word::Unset);
    }
    let rule = "one of the nine named states";
    let Some(word) = reader.set(INSTANT).map_err(|_| refused(rule))? else {
        return Ok(Word::Unset);
    };
    if word.is_empty() {
        return Ok(Word::Unset);
    }
    if super::instants::Instant::parse(&word).is_some() {
        return Ok(Word::Crash);
    }
    (Instant::worded(&word).map(Word::State)).ok_or_else(|| refused(rule))
}

/// `crash_words` is `var` as the crash's reader takes it ([`super::instants::Given::read`]): the instant's
/// variable reads as absent where its word is one of the nine names, whatever the arm's word holds, and every
/// other variable and word reads as `var` gives it. Each lookup reads `var` once.
pub(crate) fn crash_words(var: Var<'_>) -> impl Fn(&str) -> Option<OsString> + '_ {
    move |name| {
        let value = var(name)?;
        let state = name == Reader::name(INSTANT)
            && (value.to_str()).is_some_and(|word| Instant::worded(word).is_some());
        (!state).then_some(value)
    }
}

/// `observed` is `var` with the instant's variable read once, at this call. A gated start and a gated owner
/// route the one value they observed: both readers of the variable take it from here, whatever `var` gives
/// for the name later. Every other variable reads as `var` gives it.
pub(crate) fn observed(var: Var<'_>) -> impl Fn(&str) -> Option<OsString> + '_ {
    once(var, Reader::name(INSTANT))
}

/// `once` is `var` with the variable `name` read once, at this call: every reader of that name behind it gets
/// the value observed here, whatever `var` gives for the name later. Every other variable reads as `var`
/// gives it.
pub(crate) fn once(var: Var<'_>, name: String) -> impl Fn(&str) -> Option<OsString> + '_ {
    once_each(var, vec![name])
}

/// `beside` is the one refusal of a gated start and of a gated owner for what the crash's reader refused,
/// `crash`. Where that names the instant's variable, the word is one neither reader takes: the crash reader's
/// line, which lists its nine words, stands with this module's text of the two words beside it, which lists
/// the nine, so the refusal names every word the variable admits. A refusal of another variable stands alone.
pub(crate) fn beside(crash: &str) -> String {
    match crash.starts_with(&Reader::name(INSTANT)) {
        true => format!("{crash}\n{WORDS}"),
        false => crash.to_owned(),
    }
}

/// `held_at` is the state at which the owner of a start holds ahead of its open, which makes the start a
/// held one: the unit the start launches is handed a state whose write the open issues
/// ([`Instant::opens`]), and no writes record stands in `dir`, so that unit's tenure is the cycle's first
/// and arms the hold. `binder` is the start's owner object, whose pairs are the ones its unit takes. The
/// start read its words once to make that object, and this function reads no word again.
///
/// It is `None` for every other start: one whose unit is handed no state or a state of a fill, and one
/// that finds the cycle's writes record, whose tenure arms nothing.
pub(super) fn held_at(binder: &dyn Owner, dir: &Path) -> Option<Instant> {
    let word = Reader::name(INSTANT);
    let passed = binder.passed();
    let (_, state) = passed.iter().find(|(name, _)| *name == word)?;
    let instant = Instant::worded(state).filter(|instant| instant.opens())?;
    matches!(hold::standing(dir), Ok(None)).then_some(instant)
}

/// The readings a start's record states of the monotonic clock, the boot clock and the wall clock, in
/// microseconds, as the command read them at its entry.
type Clocks = (Option<u64>, Option<u64>, Option<u64>);

/// `launched` is the launch of a gated start, which every such start passes
/// ([`super::commands::hosted_over`]): [`held_launched`] for a held start and `cell`, the launch that start
/// was handed, for every other ([`dispatched`]).
pub(super) fn launched<U: Runner>(
    var: Var<'_>,
    held: &std::fs::File,
    binder: &dyn Owner,
    given: (&Exercise, &Manifest, &str),
    units: &mut U,
    clocks: (Clocks, bool),
    (caller, cell): ((u32, &Host), super::commands::Launched<'_, U>),
) -> i32 {
    dispatched(
        (binder, &pinned(held)),
        units,
        |units, instant| held_launched(var, held, binder, given, (units, instant), clocks, caller),
        |units| cell(var, held, binder, given, units, clocks, caller),
    )
}

/// `dispatched` gives the launch of a start over `units` to `holding` where the start is a held one, with
/// the state its owner holds at ([`held_at`] of its owner object `binder` over the state directory `dir`),
/// and to `cell` for every other start. It stands behind the road that the two disk kinds' starts share,
/// so neither kind's start passes it by.
pub(super) fn dispatched<U, T>(
    (binder, dir): (&dyn Owner, &Path),
    units: &mut U,
    holding: impl FnOnce(&mut U, Instant) -> T,
    cell: impl FnOnce(&mut U) -> T,
) -> T {
    match held_at(binder, dir) {
        Some(instant) => holding(units, instant),
        None => cell(units),
    }
}

/// `held_launched` launches the owner of a held start. Up to the unit's submit it takes the steps of the
/// cell's launch in their order: the lifecycle lock, the admission, the start record, the bind and the
/// custody. The cell's launch hands those steps to no caller, so they are stated again here, and a case
/// holds the two texts equal. The unit is then submitted by the cell's own [`submitted`] under the held
/// start's wait and ending ([`held_submitted`]), in the place of the cell's wait for an open record alone.
fn held_launched(
    var: Var<'_>,
    held: &std::fs::File,
    binder: &dyn Owner,
    (exercise, manifest, workload_sha256): (&Exercise, &Manifest, &str),
    (units, instant): (&mut impl Runner, Instant),
    ((first, booted, wall), host_time): (Clocks, bool),
    (owner, host): (u32, &Host),
) -> i32 {
    let Some(first) = first else {
        return usage("the clock");
    };
    let _said = said::Deferred::begin();
    let base = &exercise.base;
    let Some((_, boot)) = host.instance_and_boot() else {
        return usage("the host's boot id is unreadable");
    };
    let Some(executable) = spelled(std::env::current_exe()) else {
        return failed("the test executable's path is unreadable or not UTF-8");
    };
    let launch = match launch_of(held) {
        Ok(launch) => launch,
        Err(reason) => return failed(&reason),
    };
    let launched = Base {
        state: pinned(held),
        launch: Some(launch),
        ..base.clone()
    };
    let (base, dir) = (&launched, launched.state.as_path());
    let cycle = match lifecycle(&within(held)) {
        Ok(cycle) => cycle,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            return usage(BUSY);
        }
        Err(error) => return failed(&format!("{LIFECYCLE}: {:?}", error.kind())),
    };
    let cycle = match idle_with_room(cycle, units, base) {
        Ok(cycle) => cycle,
        Err(exit) => return exit,
    };
    #[cfg(test)]
    let replaced = std::cell::Cell::new(None);
    let probe = |lock: &OwnerLock| measure::device_started(base, binder, lock);
    let admission = admitted_start(base, owner, |lock| {
        let probed = probe(lock);
        #[cfg(not(test))]
        let probed = probed.and_then(|device| replace::unfinished(base).map(|()| device));
        #[cfg(test)]
        let probed = {
            let parks = (binder.case() == binding::PARKS, binder.stated_volume());
            let held = || binding::shard_held(&lock.0);
            replace::slotted(probed, (base, exercise.event), parks, &held, &replaced)
        };
        #[cfg(test)]
        let probed = returned::readmitted(probed, (base, exercise.event), &replaced);
        probed
    });
    #[cfg(test)]
    if let Some((exit, reason)) = replaced.take() {
        return exited(exit, &reason);
    }
    let (device, lock, ordinal) = match admission {
        Ok(admitted) => admitted,
        Err((1, reason)) => return failed(&reason),
        Err((_, reason)) => return usage(&reason),
    };
    let record = start_record(base, ordinal, &boot, (first, booted, wall), host_time);
    if let Err(error) = state::publish(dir, &record_name("start", ordinal), record.as_bytes()) {
        return failed(&format!("the start record: {:?}", error.kind()));
    }
    let Some(limit) = window(&mut clock_us, base.limit_s) else {
        return failed("the clock");
    };
    let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut clock_us, limit);
    let bound = bind_by(&device, manifest, binder, lock, clock, base, probe);
    let custody = || reused_under(carried(dir, &boot)?, device.clone()).map(drop);
    let handed = |serial: &str, whole: Option<&Recorded>| {
        window(&mut clock_us, base.limit_s).is_some_and(|limit| {
            released(binder, serial, whole, (&mut clock_us, limit), base.limit_s).0
        })
    };
    let wrote = held_to(device.step, device.bound.as_ref(), bound.as_ref().ok()).cloned();
    let release = |made: Option<&Recorded>| {
        let hand = |whole: Option<&Recorded>| handed(handed_serial(&device.serial, made), whole);
        held_or_kept(made.or(wrote.as_ref()), hand)
    };
    let admitted = match prelaunch(bound, custody, release) {
        Ok(admitted) => admitted,
        Err(reason) => {
            drop(cycle);
            return failed(&reason);
        }
    };
    let unopened = {
        let mut timed = clock_us;
        let out = &mut PrintedWithin {
            clock: &mut timed,
            limit_s: base.limit_s,
        };
        let release = |limit| {
            let clock: Clock<'_> = (&mut clock_us, limit);
            released(
                binder,
                admitted.serial(),
                Some(&admitted),
                clock,
                base.limit_s,
            )
            .0
        };
        let given = (base, ordinal, executable.as_str(), workload_sha256);
        held_submitted(
            var,
            binder,
            given,
            units,
            &clock_us,
            (instant, out, &state::sync_directory),
            release,
        )
    };
    drop(cycle);
    exit_told(unopened)
}

/// `held_submitted` submits the owner of the held start `ordinal` as the cell's [`submitted`] does, with one
/// wait and one ending more. While the wait for the open record runs, each listing of the units is taken
/// behind a read of the start's records ([`point::credited`]). Where those records stand as a hold's of that
/// start and of `instant`, and the listing shows the start's own unit live ([`own_row`], [`Runner::shows`]
/// with the state directory `var` names, the start's ordinal and its launch), the listing leaves that one
/// row out: the cell's wait takes a unit it does not list as ended and hands the ending no open record.
/// Every other row stays in the listing, a row that names no unit among them. The ending then writes `HELD`
/// with the state's name to `out`, behind the last look ([`lined_behind`]), the directory's sync `sync` and
/// a reading of `clock`, and leaves the unit at its hold, with no open record and nothing released, so the
/// start exits 0. Every other ending is the cell's ([`opened_by`]): an owner that opened with no hold prints
/// its `OPEN` line, and a unit that ended with neither record, or left none inside the limit, is stopped
/// and its device handed back by `release`, as at every start. A unit that published its trip record and is
/// in no listing ended with no open record, and is such a failed start. A queued job, a row with no state,
/// a unit that another start of the same name launched and a row that names no unit are no proof of the
/// start's own unit and stay in the listing. From the ending on, the units are listed as they stand, so the
/// unwind of a failed ending waits for the unit's real end.
///
/// `HELD` is the start's own line of progress: it tells that the start's wait ended at the hold. It gives a
/// cell no leave to interrupt the host; the fill's `INSTANT` alone does.
///
/// # Errors
///
/// As [`submitted`], [`point::credited`] and [`lined_behind`].
pub(super) fn held_submitted(
    var: Var<'_>,
    binder: &dyn Owner,
    given: (&Base, u64, &str, &str),
    units: &mut impl Runner,
    clock: Shared<'_>,
    (instant, out, sync): (Instant, &mut impl Write, Synced<'_>),
    release: impl FnOnce(u64) -> bool,
) -> Result<(), Vec<String>> {
    let (base, ordinal) = (given.0, given.1);
    let held = (base.state.as_path(), (base, ordinal), instant);
    let stands = || point::credited(held.0, held.1, instant);
    let (waiting, live) = (Cell::new(true), Cell::new(false));
    let stated = Reader(var).path("STATE");
    let mut parked = Parked {
        units,
        unit: unit_name(base, ordinal),
        own: (&stated, ordinal, base.launch.as_ref()),
        waiting: &waiting,
        stands: &stands,
        live: &live,
    };
    let write_open = |opened| {
        waiting.set(false);
        let look = Look {
            fill: None,
            live: None,
            sync,
            within: (&Mutex::new(None), clock),
            word: None,
        };
        let line = |out: &mut _| lined_behind("HELD", held, &look, out);
        held_or_opened(opened, live.get(), line, out)
    };
    let clock = || clock();
    submitted(var, binder, given, &mut parked, &clock, write_open, release)
}

/// `held_or_opened` is the ending of a held start's wait, which gave `opened`. Where the wait gave no open
/// record and `live` says that a listing showed the start's own unit live behind its trip record, it writes
/// the start's `HELD` line by `line`. Every other ending is the cell's ([`opened_by`]), a unit that ended
/// with no open record and no such listing among them.
///
/// # Errors
///
/// As [`opened_by`], and the error of `line`.
fn held_or_opened<W: Write>(
    opened: Result<Option<(Opening, String)>, String>,
    live: bool,
    line: impl FnOnce(&mut W) -> Result<bool, String>,
    out: &mut W,
) -> Result<(), Option<String>> {
    match opened {
        Ok(None) if live => match line(out) {
            Ok(true) => Ok(()),
            Ok(false) => opened_by(Ok(None), out),
            Err(why) => Err(Some(why)),
        },
        opened => opened_by(opened, out),
    }
}

/// The sync of a directory, as [`state::sync_directory`] gives it.
pub(super) type Synced<'s> = &'s (dyn Fn(&Path) -> std::io::Result<()> + Sync);

/// A look of a fill that stands beside the hold's own records and gives the reason where it fails: the
/// fill's pattern record and its ledger, or its live owner.
pub(super) type Beside<'l> = &'l (dyn Fn() -> Result<(), String> + Sync);

/// The word of a fill that sends acts, with the lock that a line in flight holds.
#[derive(Default)]
pub(super) struct Gate {
    /// The word: open, taken by the look that writes the line, or closed by a failed act and by the fill's
    /// end.
    pub(super) word: OnceLock<crash::Word>,
    /// The look holds this lock from its taking of the word to the end of the line's write, and a failed
    /// act takes it to close the word: the failure is told either ahead of the line, which is then not
    /// written, or behind a line that is whole.
    pub(super) line: Mutex<()>,
}

/// What the last look ahead of a line of a hold takes beside the hold's own records. None of it is a rule
/// on a record that the cycle's check or its next start reads: those stand in [`point::credited`] and
/// [`point::filled`].
pub(super) struct Look<'l> {
    /// For a fill's line, the fill's look at its pattern record and its ledger ([`point::filled`]) with
    /// what only that fill knows of them: that the ledger holds no act, or the acts it wrote.
    pub(super) fill: Option<Beside<'l>>,
    /// For a fill's line, the read of a live owner of the line's start ([`Owned::living`]). A held start
    /// takes that read in its own wait ([`Parked`]), and its look takes none.
    pub(super) live: Option<Beside<'l>>,
    /// The sync of the state directory.
    pub(super) sync: Synced<'l>,
    /// The end of the wait that the line stands inside, once that wait began, and the clock it is read by.
    pub(super) within: (&'l Mutex<Option<u64>>, Shared<'l>),
    /// The word of a fill that sends acts, which a failed act and the fill's end close.
    pub(super) word: Option<&'l Gate>,
}

/// `lined_behind` is the last look ahead of a line of a hold, and the one place such a line is written
/// from: the `HELD` of a held start and the `INSTANT` of a fill. It holds no rule of its own on a record.
/// It writes the line `tag` with the state's name to `out` and returns `true` only where each of these
/// holds, in this order:
///
/// - the records of the cycle stand as its check and its next start will ask them ([`point::credited`]),
///   and for a fill's line the fill's pattern record and ledger as well (`look.fill`);
/// - for a fill's line, the unit of the line's start is live, by a read taken behind those (`look.live`);
/// - the state directory is synced, behind those reads: the owner takes the mark of its pending publish
///   away and syncs the directory only then, so a line ahead of that sync could stand over a mark that a
///   power loss returns;
/// - the clock, read behind the sync, gives a reading, and that reading stands inside the end of the
///   fill's wait, once that wait began;
/// - the fill's word is open, and the look takes it under the lock of the line ([`Gate`]), which it holds
///   to the end of the line's write.
///
/// It returns `false`, with no line, where no trip record stands and where the fill's word is closed.
///
/// # Errors
///
/// As [`point::credited`] and the two looks of a fill; the failure of the sync; a clock that gives no
/// reading behind the sync; a trip record that was read at or behind the end of the fill's wait; and the
/// failure of the line's write. Each gives no line.
fn lined_behind(
    tag: &str,
    (dir, start, instant): (&Path, (&Base, u64), Instant),
    look: &Look<'_>,
    out: &mut impl Write,
) -> Result<bool, String> {
    if !point::credited(dir, start, instant)? {
        return Ok(false);
    }
    for beside in [look.fill, look.live].into_iter().flatten() {
        beside()?;
    }
    (look.sync)(dir).map_err(|error| format!("the state directory's sync: {:?}", error.kind()))?;
    let (end, now) = look.within;
    let end = end.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(reading) = now() else {
        return Err(format!(
            "the clock gave no reading behind the state directory's sync: {TRIP} of start {} is \
             placed against no end of a wait",
            start.1
        ));
    };
    if end.is_some_and(|end| !inside(Some(reading), end)) {
        return Err(format!(
            "{TRIP} of start {} was read at or behind the end of the fill's wait",
            start.1
        ));
    }
    let Some(gate) = look.word else {
        drop(end);
        return lined(tag, instant, out).map(|()| true);
    };
    let whole = gate.line.lock().unwrap_or_else(PoisonError::into_inner);
    if gate.word.set(crash::Word::Taken).is_err() {
        return Ok(false);
    }
    drop(end);
    let wrote = lined(tag, instant, out);
    drop(whole);
    wrote.map(|()| true)
}

/// `lined` writes the line `tag` with the state's name to `out`.
fn lined(tag: &str, instant: Instant, out: &mut impl Write) -> Result<(), String> {
    tagged(out, tag, instant.name()).map_err(|error| format!("standard output: {:?}", error.kind()))
}

/// The state that the service manager's listing gives a unit that runs.
const ACTIVE: &str = "active";

/// `own_row` is whether `rows`, a listing of a cycle's units, holds the row of a unit that runs under the
/// name `unit`: a row of the unit listing that names that unit and states it as [`ACTIVE`]. A queued job
/// states its job and no such state, and a row with no state column and a row that names no unit state
/// none.
pub(super) fn own_row(rows: &[Live], unit: &str) -> bool {
    let runs = |live: &Live| live.state.as_deref() == Some(ACTIVE);
    (rows.iter()).any(|live| live.named && live.unit == unit && runs(live))
}

/// The units of a held start's wait: `units`, with the start's own row left out of a listing while
/// `waiting` is set, `stands` read the start's records as a hold's ahead of that listing, the listing
/// shows the unit live ([`own_row`]) and the cell's read of the unit's environment holds it for the state
/// directory, the ordinal and the launch of `own` ([`Runner::shows`]). `live` is raised by such a listing.
/// Every other row stays in the listing.
struct Parked<'p, U> {
    units: &'p mut U,
    unit: String,
    own: (
        &'p Result<std::path::PathBuf, String>,
        u64,
        Option<&'p Launch>,
    ),
    waiting: &'p Cell<bool>,
    stands: &'p dyn Fn() -> Result<bool, String>,
    live: &'p Cell<bool>,
}

impl<U: Runner> Units for Parked<'_, U> {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        let held = self.waiting.get() && (self.stands)()?;
        let mut live = self.units.active(prefix, limit_us)?;
        if held && own_row(&live, &self.unit) {
            let (state, ordinal, launch) = self.own;
            let state = state.as_ref().map_err(Clone::clone)?;
            if self.units.shows(&self.unit, state, ordinal, launch)? {
                self.live.set(true);
                live.retain(|live| !(live.named && live.unit == self.unit));
            }
        }
        Ok(live)
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        self.units.stop(unit, limit_us)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        self.units.launched_over(unit, state, limit_us)
    }
}

impl<U: Runner> Runner for Parked<'_, U> {
    fn run(&mut self, words: &[String]) -> Result<(), Unlaunched> {
        self.units.run(words)
    }

    fn deadline(&self) -> Result<u64, String> {
        self.units.deadline()
    }

    fn shows(
        &mut self,
        unit: &str,
        state: &Path,
        ordinal: u64,
        launch: Option<&Launch>,
    ) -> Result<bool, String> {
        self.units.shows(unit, state, ordinal, launch)
    }
}

/// A held fill reads for the trip record once per `WATCH`.
const WATCH: Duration = Duration::from_millis(20);

/// The gated fill's command: [`fill_under`] as root on this host, over the cell's connection, under the
/// host's clock, the sync of the state directory and the service manager's units.
pub(super) fn fill_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    let seams: (Shared<'_>, Synced<'_>) = (&clock_us, &state::sync_directory);
    let units = |base: &Base| Systemd::new(base.limit_s);
    fill_under(var, caller, commands::remote, seams, units)
}

/// `fill_under` is the fill of a cycle of the gated owner under the two words of `var`, which it reads
/// once each. With no state, which the control arm, an unset or empty word and a word of a crash's
/// instant give ([`super::commands::named`]), it is the cell's fill ([`commands::fill_as`]) and prints
/// that fill's `FILLED` line. With a state it is [`held_printed`] for the exercise the cell's reader
/// admits for the caller.
///
/// It exits 2 for a word [`super::commands::named`] refuses and for an exercise or a caller the cell's
/// reader refuses, and as [`held_filled`] behind them.
fn fill_under<C: Call, U: Runner + Send>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    seams: (Shared<'_>, Synced<'_>),
    units: impl FnOnce(&Base) -> U,
) -> i32 {
    let var: Var<'_> = &once_each(var, read_names().to_vec());
    let instant = match super::commands::named(var) {
        Ok(Some(instant)) => instant,
        Ok(None) => return commands::fill_as(var, (owner, caller), connect),
        Err(why) => return usage(&why),
    };
    match stated_as(var, (owner, caller)) {
        Ok(exercise) => {
            let mut units = units(&exercise.base);
            held_printed((exercise, owner), instant, connect, seams, &mut units)
        }
        Err(why) => usage(&why),
    }
}

/// `held_printed` is [`held_filled`] with its line on standard output, through the writer of the cell's
/// fill ([`Lined`]), each write of which waits at most the exercise's limit for the descriptor to take
/// it: a standard output that takes no byte fails the fill, and does not hold it under the ledger's lock.
pub(super) fn held_printed<C: Call>(
    (exercise, owner): (Exercise, u32),
    instant: Instant,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (now, sync): (Shared<'_>, Synced<'_>),
    units: &mut (dyn Runner + Send),
) -> i32 {
    let mut out = Lined(exercise.base.limit_s);
    let fill = (exercise, owner);
    held_filled(fill, instant, connect, (&mut out, now), (sync, units))
}

/// The read of a fill's live owner: the cycle's units, the base of the fill's exercise in the directory
/// the fill holds, the state directory as the fill's words name it, which a unit's environment states,
/// the device and inode of the held directory, and the fill's clock.
pub(super) struct Owned<'o> {
    pub(super) units: Mutex<&'o mut (dyn Runner + Send)>,
    pub(super) base: &'o Base,
    pub(super) stated: &'o Path,
    pub(super) id: (u64, u64),
    pub(super) now: Shared<'o>,
}

impl Owned<'_> {
    /// `living` passes where a live owner holds the state of the start `ordinal`: one listing of the
    /// cycle's units, inside one limit of the fill's clock, shows the unit of that start as a unit that
    /// runs ([`own_row`]), and the cell's read of that unit's environment holds it for this start. Behind
    /// an open record, which states the start's launch, that read is [`Runner::shows`] with the state
    /// directory the fill's words name, the ordinal and that launch over the held directory. A held start
    /// leaves no record of its launch, so a fill at a state of the open reads by
    /// [`Units::launched_over`] that the unit's environment states the held directory, by its device and
    /// inode; the unit's name states the ordinal.
    ///
    /// # Errors
    ///
    /// A clock that gives no reading, a listing that does not read, a unit in no listing, a unit that the
    /// listing does not show as one that runs, an open record that does not read, and a unit whose
    /// environment does not read or is not this start's.
    fn living(&self, ordinal: u64) -> Result<(), String> {
        let base = self.base;
        let limit = window(&mut || (self.now)(), base.limit_s).ok_or("the clock")?;
        let unit = unit_name(base, ordinal);
        let mut units = self.units.lock().unwrap_or_else(PoisonError::into_inner);
        let rows = units.active(&prefix(base), limit)?;
        if !rows.iter().any(|live| live.named && live.unit == unit) {
            return Err(format!(
                "the unit {unit} is in no listing behind its {TRIP}: its owner ended, and no owner \
                 holds the state"
            ));
        }
        if !own_row(&rows, &unit) {
            return Err(format!(
                "the listing shows no running unit {unit} behind its {TRIP} ({}): no live owner is \
                 shown to hold the state",
                super::super::cell::units::named(&rows)
            ));
        }
        let own = match opened_launch(&base.state, ordinal, base)? {
            Some(id) => {
                let launch = Launch { id, state: self.id };
                units.shows(&unit, self.stated, ordinal, Some(&launch))?
            }
            None => {
                let shown = units.launched_over(&unit, self.id, limit);
                shown.map_err(|why| format!("the unit {unit}: {why}"))?;
                true
            }
        };
        match own {
            true => Ok(()),
            false => Err(format!(
                "the unit {unit} is not the unit that start {ordinal} of this state directory \
                 launched: no live owner of that start is shown to hold the state"
            )),
        }
    }
}

/// `held_filled` is the fill of `exercise` under the state `instant`, run by the user `owner`. It prints
/// `INSTANT` with the state's name to `out` behind the last look at the hold of the cycle's last start
/// and of that state ([`lined_behind`]), under the clock `now`, the directory's sync `sync` and the read
/// of a live owner over `units` ([`Owned::living`]): for a state whose write the open issues
/// ([`Instant::opens`]) it sends no act, lays the cycle's pattern record and looks once ([`at_open`]), and
/// for a state of a fill it sends the pattern through the cell's fill and reads for the record beside it
/// ([`held_fill`]). It reads the state directory through the directory it holds, whatever the configured
/// path names later.
///
/// A fill at a state takes the one exercise of a state of the write path: ahead of any record and of any
/// act it holds the cycle in that directory to no form of a takeover and to no record of a crash exercise,
/// a start's armed record among them, as the cycle's check does ([`super::check::unarmed_cycle`]).
///
/// It exits 2 for a state directory the cell's rules refuse, for such a cycle and as the cell's fill does
/// ahead of its acts, 1 with no line where no confirmed record of the hold was seen or no live owner of
/// the cycle's last start is shown, and 0 behind the line.
pub(super) fn held_filled<C: Call>(
    (mut exercise, owner): (Exercise, u32),
    instant: Instant,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (out, now): (&mut (impl Write + Send), Shared<'_>),
    (sync, units): (Synced<'_>, &mut (dyn Runner + Send)),
) -> i32 {
    let held = outside_state(&exercise.base.state, &inputs(&exercise))
        .and_then(|()| state_held(&exercise.base.state, owner));
    let held = match held {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    let stated = std::mem::replace(&mut exercise.base.state, pinned(&held));
    if let Err(why) = super::check::unarmed_cycle(&exercise.base) {
        return usage(&why);
    }
    let id = match held.metadata() {
        Ok(entry) => (entry.dev(), entry.ino()),
        Err(error) => return failed(&format!("the state directory: {:?}", error.kind())),
    };
    let owned = Owned {
        units: Mutex::new(units),
        base: &exercise.base,
        stated: &stated,
        id,
        now,
    };
    if instant.opens() {
        return match at_open(&exercise, instant, (out, now), (sync, &owned)) {
            Ok(()) => 0,
            Err((2, why)) => usage(&why),
            Err((_, why)) => failed(&why),
        };
    }
    let workload = match exercise.snapshot() {
        Ok(workload) => workload,
        Err(why) => return usage(&why),
    };
    let acts = |call: &mut C,
                book: &mut Book,
                (_, last, session): (&Opening, u64, u64),
                pattern: &Pattern| {
        let fill = (&exercise, workload.as_slice(), last, session);
        held_fill(
            call,
            book,
            fill,
            pattern,
            instant,
            (out, now),
            (sync, &owned, |scope, watcher| {
                std::thread::Builder::new().spawn_scoped(scope, watcher)
            }),
        )
    };
    commands::filled_by(&exercise, connect, acts)
}

/// `unseen` is the reason of a fill that prints no line: its looks saw no confirmed trip record of start
/// `ordinal` and of the state. It tells what the fill saw, and nothing of what the owner reached.
fn unseen(ordinal: u64, instant: Instant) -> String {
    format!(
        "no confirmed record was seen: no look of this fill read a confirmed {TRIP} of start {ordinal} \
         and of the state {}",
        instant.name()
    )
}

/// The refusal of a fill at a state of the open over a cycle whose pattern record stands.
const LAID: &str = "the cycle's pattern record stands: an earlier fill of the cycle laid it, and a \
                    cycle's fill prints its line once";

/// `sized_as` holds the seed and the key count of `exercise` to the ones the owner of the held start
/// `ordinal` sized its pattern by, as that start's own record states them: `cell-gated.<ordinal>`, which
/// a gated owner writes ahead of its first device command, read through the cell's reader of an owner's
/// record ([`exercise::held`]).
///
/// # Errors
///
/// The refusal of that reader, a start that left no such record, and a record of another seed or key
/// count than the fill's.
fn sized_as(exercise: &Exercise, ordinal: u64) -> Result<(), String> {
    let (base, name) = (&exercise.base, record_name("gated", ordinal));
    let Some(stated) = exercise::held(&base.state, "gated", ordinal, base)? else {
        return Err(format!(
            "no {name} stands: the held start's owner states there the seed and the key count it \
             sized its pattern by, and this fill holds its own to them"
        ));
    };
    let pattern = (stated["seed"].as_u64(), stated["keys"].as_u64());
    match pattern == (Some(exercise.seed), Some(exercise.keys)) {
        true => Ok(()),
        false => Err(format!(
            "{}: {name} states another seed or key count than this fill's: the held start's owner \
             sized another pattern",
            Reader::name("SEED")
        )),
    }
}

/// `at_open` is the fill of `exercise` at `instant`, a state whose hold stands in the cycle's first start.
/// The held start left its unit at that hold and no open record, so this fill connects to no owner and
/// sends no act. It takes the end of its wait at its entry, one limit of `now`, ahead of the workload and
/// the ledger. It judges its input as the cell's fill does ahead of its connection, by the steps of that
/// fill that read no open record: the room of the state directory, no unfinished replacement, the
/// workload with its shape and pattern, a ledger that holds no act and a pattern record that does not
/// stand. Where the hold of the state directory's last start and of that state stands
/// ([`point::credited`]), it holds its seed and its key count to the held start's ([`sized_as`]), lays the
/// cycle's pattern record durably, under the lifecycle lock and the reserve of the cell's fill, and then
/// writes the line behind the last look ([`lined_behind`]), still under that lifecycle lock. That look
/// reads the ledger again, read-only, as one of this cycle that holds no act ([`point::filled`]), and the
/// pattern record as the text this fill made from its exercise. The cycle's second start opens with
/// no fill ahead of it, and the cell's check refuses an open that it accepts beside no pattern record: the
/// record this fill lays is the one that check reads.
///
/// No record of a held start states its workload's digest, which the ready record of an opened start
/// states: this fill holds its workload to nothing of the held start, and the pattern record it lays is
/// of its own workload.
///
/// # Errors
///
/// With 2, the refusals of the cell's fill's steps named above, [`LAID`] and the refusal of [`sized_as`].
/// With 1, a clock that gives no reading, the start history that does not read, the errors of
/// [`point::credited`] and of [`lined_behind`], [`unseen`] where no confirmed trip record stands, and the
/// failure of the pattern record's publish.
fn at_open(
    exercise: &Exercise,
    instant: Instant,
    (out, now): (&mut impl Write, Shared<'_>),
    (sync, owned): (Synced<'_>, &Owned<'_>),
) -> Result<(), (i32, String)> {
    let (refusal, failure) = (|why: String| (2, why), |why: String| (1, why));
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let end = window(&mut || now(), base.limit_s).ok_or_else(|| failure("the clock".to_owned()))?;
    reserved(dir, "fill", FILL_RESERVE).map_err(refusal)?;
    replace::unfinished(base).map_err(refusal)?;
    let workload = exercise.snapshot().map_err(refusal)?;
    exercise.shaped(&workload, None).map_err(refusal)?;
    blank(dir, &exercise.header()).map_err(refusal)?;
    if patterned(exercise, &workload).map_err(refusal)?.1 {
        return Err(refusal(LAID.to_owned()));
    }
    let last = last_start(dir)
        .map_err(|error| failure(format!("the start history: {:?}", error.kind())))?;
    let held = (dir, (base, last), instant);
    if !point::credited(dir, held.1, instant).map_err(failure)? {
        return Err(failure(unseen(last, instant)));
    }
    sized_as(exercise, last).map_err(refusal)?;
    let admitted = roomed(base, "fill", FILL_RESERVE)?;
    let laid = patterned(exercise, &workload)
        .map_err(refusal)
        .and_then(|(record, stands)| {
            if stands {
                return Err(refusal(LAID.to_owned()));
            }
            state::publish(dir, PATTERN, record.as_bytes())
                .map_err(|error| failure(format!("the pattern record: {:?}", error.kind())))
        });
    if let Err(why) = laid {
        drop(admitted);
        return Err(why);
    }
    let unfilled = || match point::filled(exercise, &workload)? {
        Some(ledger) if !ledger.lines.is_empty() => {
            Err("the ledger holds acts, and a fill at a state of the open sent none".to_owned())
        }
        _ => Ok(()),
    };
    let living = || owned.living(last);
    let look = Look {
        fill: Some(&unfilled),
        live: Some(&living),
        sync,
        within: (&Mutex::new(Some(end)), now),
        word: None,
    };
    // The lifecycle lock stands from the pattern record's publish to the line: the look reads the ledger
    // under it, and no start and no check of the cycle runs between that read and the line.
    let lined = lined_behind("INSTANT", held, &look, out);
    drop(admitted);
    match lined.map_err(failure)? {
        true => Ok(()),
        false => Err(failure(unseen(last, instant))),
    }
}

/// `Cut` passes each request to the fill's connection and keeps the error of a call that ended with no
/// reply or at its limit, as the cell's channel words it ([`unanswered`]): the one failure of an act that
/// an owner parked at its hold explains.
struct Cut<'c> {
    call: &'c mut dyn Call,
    ended: bool,
}

impl Call for Cut<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.call.call(request);
        self.ended = reply.as_ref().is_err_and(|why| unanswered(why));
        reply
    }

    #[cfg(test)]
    fn refused_as(&self) -> Option<&str> {
        self.call.refused_as()
    }
}

/// `written_by` holds the rows of `ledger`, as a look read them, to the acts this fill wrote: row by row
/// they are the pattern's acts `acts` from the first on, under the fill's `session`, and their count
/// stands between the count of the acts the fill had written ahead of the look's read and the count
/// behind it. The fill counts a row behind its append, so one row more than the second count can stand.
///
/// # Errors
///
/// No ledger, a count of rows outside those two, and a row that is not the act this fill sent there.
fn written_by(
    ledger: Option<&Ledger>,
    acts: &[Act],
    session: u64,
    (before, behind): (usize, usize),
) -> Result<(), String> {
    let Some(ledger) = ledger else {
        return Err("no ledger stands beside the acts this fill sent".to_owned());
    };
    let rows = ledger.lines.len();
    if rows < before || rows > behind.saturating_add(1) || rows > acts.len() {
        return Err(format!(
            "the ledger holds {rows} rows, and this fill had written {before} ahead of its look and \
             {behind} behind it: a row of another writer stands, or a row of this fill is gone"
        ));
    }
    let own = |(at, (line, act)): (usize, (&Line, &Act))| {
        let sent = Line {
            seq: at as u64,
            op: act.op,
            key: act.key,
            version: act.version,
            session,
        };
        *line == sent
    };
    let mut rows = ledger.lines.iter().zip(acts).enumerate();
    match rows.position(|row| !own(row)) {
        None => Ok(()),
        Some(at) => Err(format!(
            "row {at} of the ledger is not the act that this fill sent there under its session"
        )),
    }
}

/// `held_fill` sends the pattern's acts as the cell's fill sends them, each row behind its
/// acknowledgment, while a second thread, which `spawn` starts, reads for the hold of start `ordinal`
/// and of `instant` and writes the line `INSTANT` with the state's name to `out` behind its last look
/// ([`watched`]). The owner parks at its hold and answers no act behind it, so the act in flight at the
/// hold ends with its channel or at its limit; the line is written while that call waits.
///
/// Each look reads beside the hold's records ([`point::credited`]) the open, ready and gated records of
/// the fill's start as the cell's fill and check read them ([`last_open`]), the pattern record as the
/// text this fill's exercise and `workload` make, the ledger, read-only, as one of this cycle whose rows
/// are the acts this fill wrote so far ([`point::filled`], [`written_by`]), and a live owner of the
/// start ([`Owned::living`]).
///
/// The fill's wait has one end, one limit of `now` behind the end of its acts, which the watcher reads
/// that clock against behind each look. Where every act was acknowledged with no line yet, the hold can
/// still come, at a suffix block behind the last acknowledgment, and `held_fill` waits to that end for
/// the line. Where the act in flight ended with no reply or at its limit ([`Cut`]), the one failure of an
/// act that a hold explains, the watcher looks once more, with the word still open, inside that end.
/// Only then does the fill say that no confirmed record was seen ([`unseen`]).
///
/// Every other failure of an act closes the fill's word under the lock of the line ([`Gate`]) and fails
/// the fill: an act that the owner refused, a reply under another session, and an acknowledged act whose
/// row the ledger did not take. The failure is told either ahead of the line, which is then not written,
/// or behind a line that is whole. The fill's end closes the word as well.
///
/// # Errors
///
/// The system's refusal of the watcher's thread, ahead of every act; the errors of the last look
/// ([`lined_behind`]); the failure of an act that is no call ended by the hold; both, where both failed;
/// and, with no line written, [`unseen`], behind the error of the act that failed where one did.
pub(super) fn held_fill(
    call: &mut dyn Call,
    book: &mut Book,
    (exercise, workload, ordinal, session): (&Exercise, &[u8], u64, u64),
    pattern: &Pattern,
    instant: Instant,
    (out, now): (&mut (impl Write + Send), Shared<'_>),
    (sync, owned, spawn): (
        Synced<'_>,
        &Owned<'_>,
        impl for<'s> FnOnce(
            &'s std::thread::Scope<'s, '_>,
            Box<dyn FnOnce() -> Result<bool, String> + Send + 's>,
        )
            -> std::io::Result<std::thread::ScopedJoinHandle<'s, Result<bool, String>>>,
    ),
) -> Result<(), String> {
    let base = &exercise.base;
    let held = (base.state.as_path(), (base, ordinal), instant);
    let (done, gate, end) = (AtomicBool::new(false), Gate::default(), Mutex::new(None));
    let (acts, wrote) = (pattern.acts(), AtomicUsize::new(0));
    let filled = || {
        let (last, _) = last_open(exercise, workload)?;
        if last != ordinal {
            return Err(format!(
                "the cycle's last start is {last}, and this fill sends its acts to start {ordinal}"
            ));
        }
        let before = wrote.load(Ordering::Acquire);
        let ledger = point::filled(exercise, workload)?;
        let behind = wrote.load(Ordering::Acquire);
        written_by(ledger.as_ref(), &acts, session, (before, behind))
    };
    let living = || owned.living(ordinal);
    let look = Look {
        fill: Some(&filled),
        live: Some(&living),
        sync,
        within: (&end, now),
        word: Some(&gate),
    };
    let mut call = Cut { call, ended: false };
    let (sent, printed) = std::thread::scope(|scope| {
        let watcher = spawn(scope, Box::new(|| watched(held, &done, &look, out)));
        let watcher = match watcher {
            Ok(watcher) => watcher,
            Err(error) => {
                let unstarted = format!("the fill's watcher: no thread: {:?}", error.kind());
                return (Ok(()), Err(unstarted));
            }
        };
        let ended = Ended(&done, &gate.word);
        let sent = acts.iter().try_for_each(|act| {
            acted(&mut call, book, session, pattern, *act)?;
            wrote.fetch_add(1, Ordering::AcqRel);
            Ok::<(), String>(())
        });
        let explained = sent.is_err() && call.ended;
        if sent.is_err() && !explained {
            // The failure closes the word behind a line in flight, which is then whole.
            let whole = gate.line.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = gate.word.set(crash::Word::Closed);
            drop(whole);
        } else {
            // The end stands under its lock from the reading of the wait's start: a look that finds
            // none there read its record ahead of this wait. A clock that gives no reading leaves an
            // end that is passed.
            let stop = window(&mut || now(), base.limit_s).unwrap_or(0);
            *end.lock().unwrap_or_else(PoisonError::into_inner) = Some(stop);
            while sent.is_ok() && !watcher.is_finished() && inside(now(), stop) {
                std::thread::sleep(WATCH);
            }
        }
        let printed = match explained {
            // The watcher looks once more behind the call that the hold ended, with the word open.
            true => {
                done.store(true, Ordering::Release);
                let printed = watcher.join();
                drop(ended);
                printed
            }
            false => {
                drop(ended);
                watcher.join()
            }
        };
        let printed = printed.map_err(|_| "the reader of the trip record panicked".to_owned());
        (sent, printed.and_then(|printed| printed))
    });
    let explained = call.ended;
    match (printed, sent) {
        (Ok(true), Ok(())) => Ok(()),
        (Ok(true), Err(_)) if explained => Ok(()),
        (Ok(true), Err(why)) => Err(why),
        (Ok(false), Ok(())) => Err(unseen(ordinal, instant)),
        (Ok(false), Err(why)) if explained => Err(format!("{why}; {}", unseen(ordinal, instant))),
        (Ok(false), Err(why)) => Err(format!("{why}; no line was written behind that failure")),
        (Err(look), Ok(())) => Err(look),
        (Err(look), Err(why)) => Err(format!("{why}; {look}")),
    }
}

/// `watched` looks for the hold `held`, its state directory, its start and its state, once per [`WATCH`]
/// until a look writes the line `INSTANT` ([`lined_behind`]) or `done` is raised, and looks once more
/// behind `done`. It returns `true` behind the line, and `false` where no look wrote one behind `done`.
///
/// # Errors
///
/// As [`lined_behind`].
pub(super) fn watched(
    held: (&Path, (&Base, u64), Instant),
    done: &AtomicBool,
    look: &Look<'_>,
    out: &mut impl Write,
) -> Result<bool, String> {
    loop {
        let last = done.load(Ordering::Acquire);
        if lined_behind("INSTANT", held, look, out)? {
            return Ok(true);
        }
        if last {
            return Ok(false);
        }
        std::thread::sleep(WATCH);
    }
}
