//! The nine named states of the cache's write path and the two words of a gated command that name one.
//!
//! Invariants:
//!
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

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use super::super::cell::binding::{Host, Manifest};
use super::super::cell::channel::Call;
use super::super::cell::commands::{
    self, Owner, Var, once_each, opened_by, own_euid, stated_as, submitted, usage,
};
use super::super::cell::exercise::{Exercise, acted};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::Book;
use super::super::cell::measure::clock_us;
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::{Arm, Opening};
use super::super::cell::tools::Printed;
use super::super::cell::units::Runner;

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
write and as the write's for a landed one, and where the cycle held no unit.";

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
/// held one. No start is one.
pub(super) fn held_at(_: &dyn Owner, _: &Path) -> Option<Instant> {
    None
}

/// The readings a start's record states of the monotonic clock, the boot clock and the wall clock, in
/// microseconds, as the command read them at its entry.
type Clocks = (Option<u64>, Option<u64>, Option<u64>);

/// `launched` is the launch of a gated start of the network-disk kind: the cell's launch
/// ([`commands::launched`]).
pub(super) fn launched<U: Runner>(
    var: Var<'_>,
    held: &std::fs::File,
    binder: &dyn Owner,
    given: (&Exercise, &Manifest, &str),
    units: &mut U,
    clocks: (Clocks, bool),
    caller: (u32, &Host),
) -> i32 {
    commands::launched(var, held, binder, given, units, clocks, caller)
}

/// `held_submitted` submits the owner of the start `ordinal` as the cell's [`submitted`] does, and ends as
/// the cell's start does ([`opened_by`]).
///
/// # Errors
///
/// As [`submitted`].
pub(super) fn held_submitted(
    var: Var<'_>,
    binder: &dyn Owner,
    given: (&Base, u64, &str, &str),
    units: &mut impl Runner,
    clock: &dyn Fn() -> Option<u64>,
    (_, out): (Instant, &mut impl Write),
    release: impl FnOnce(u64) -> bool,
) -> Result<(), Vec<String>> {
    let write_open = |opened| opened_by(opened, out);
    submitted(var, binder, given, units, clock, write_open, release)
}

/// The gated fill's command: [`fill_under`] as root on this host, over the cell's connection.
pub(super) fn fill_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    fill_under(var, caller, commands::remote, (&mut Printed, &mut clock_us))
}

/// `fill_under` is the fill of a cycle of the gated owner under the two words of `var`, which it reads
/// once each. With no state, which the control arm, an unset or empty word and a word of a crash's
/// instant give ([`super::commands::named`]), it is the cell's fill ([`commands::fill_as`]) and prints
/// that fill's `FILLED` line. With a state it is [`held_filled`] for the exercise the cell's reader
/// admits for the caller.
///
/// It exits 2 for a word [`super::commands::named`] refuses and for an exercise or a caller the cell's
/// reader refuses, and as [`held_filled`] behind them.
fn fill_under<C: Call>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    out: (&mut (impl Write + Send), &mut dyn FnMut() -> Option<u64>),
) -> i32 {
    let var: Var<'_> = &once_each(var, read_names().to_vec());
    let instant = match super::commands::named(var) {
        Ok(Some(instant)) => instant,
        Ok(None) => return commands::fill_as(var, (owner, caller), connect),
        Err(why) => return usage(&why),
    };
    match stated_as(var, (owner, caller)) {
        Ok(exercise) => held_filled((exercise, owner), instant, connect, out),
        Err(why) => usage(&why),
    }
}

/// `held_filled` is the fill of `exercise` under the state `instant`: the cell's fill, whose acts
/// [`held_fill`] sends.
pub(super) fn held_filled<C: Call>(
    (exercise, _): (Exercise, u32),
    instant: Instant,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    out: (&mut (impl Write + Send), &mut dyn FnMut() -> Option<u64>),
) -> i32 {
    let acts = |call: &mut C,
                book: &mut Book,
                (_, last, session): (&Opening, u64, u64),
                pattern: &Pattern| {
        let start = (&exercise.base, last, session);
        held_fill(call, book, start, pattern, instant, out)
    };
    commands::filled_by(&exercise, connect, acts)
}

/// `held_fill` sends the pattern's acts as the cell's fill sends them, each row behind its
/// acknowledgment, and writes no line.
///
/// # Errors
///
/// The error of the act that failed.
pub(super) fn held_fill(
    call: &mut dyn Call,
    book: &mut Book,
    (_, _, session): (&Base, u64, u64),
    pattern: &Pattern,
    _: Instant,
    _: (&mut (impl Write + Send), &mut dyn FnMut() -> Option<u64>),
) -> Result<(), String> {
    (pattern.acts().into_iter()).try_for_each(|act| acted(call, book, session, pattern, act))
}
