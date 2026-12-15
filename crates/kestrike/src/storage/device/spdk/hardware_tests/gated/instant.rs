//! The nine named states of the cache's write path and the two words of a gated command that arm one.
//!
//! Invariants:
//!
//! - EVENT-ALONE: The instant's word is read under the event arm alone. Under the control arm a command arms
//!   nothing, whatever the instant's word holds.
//! - ONE-RECORD-A-CYCLE: A command arms only beside no writes record or the writes record of its own run and
//!   cycle. A writes record of another run or cycle, or one whose header does not read, is a refused input.

use std::path::Path;

use super::super::cell::commands::Var;
use super::super::cell::inputs::Reader;
use super::super::cell::rules::Arm;
use super::hold;

pub(crate) const ARM: &str = "ARM";
pub(crate) const INSTANT: &str = "INSTANT";

/// The text a gated refusal of the two words prints ahead of the cell's usage text.
pub(crate) const WORDS: &str = "\
The gated start and its owner also read:
  KESTRIKE_CELL_ARM          event, or unset, has them read KESTRIKE_CELL_INSTANT; under control they read no
                             instant, the owner's unit gets neither word and the tenure runs unrecorded
  KESTRIKE_CELL_INSTANT      unset, or one of activation-write, root-slot-write, root-slot-landed, segment-write,
                             segment-landed, header-write, header-landed, suffix-write, suffix-landed; another word
                             exits 2, and so does root-slot-landed on the network-disk kind, whose write path
                             holds no such point
With an instant, the cycle's first tenure writes cell-writes in the state directory: a header line, then a
synced line ahead of each write it passes to the device and of each write completion it hands to the cache. A
cell-writes of another run or cycle exits 2.";

/// One named state of the write path, in the order the exercise sweeps them with `root-slot-landed` behind
/// `root-slot-write`.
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
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|instant| instant.name() == name)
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

/// `refused` is the reason of a refused word: the word's name, `rule` and the gated module's text of the words.
pub(crate) fn refused(short: &str, rule: &str) -> String {
    format!("{}: {rule}\n{WORDS}", Reader::name(short))
}

/// `named` reads the instant the command's words name: `None` under the control arm and where the instant's word is
/// unset.
///
/// # Errors
///
/// The arm's name for a word that is neither `event` nor `control`, and [`refused`] for an instant's word outside
/// the nine names or one that is not UTF-8.
pub(crate) fn named(var: Var<'_>) -> Result<Option<Instant>, String> {
    let reader = Reader(var);
    let arm = Arm::parse(reader.set(ARM)?.as_deref()).ok_or_else(|| Reader::name(ARM))?;
    if arm == Arm::Control {
        return Ok(None);
    }
    let rule = "one of the nine named states";
    let Some(word) = (reader.set(INSTANT)).map_err(|_| refused(INSTANT, rule))? else {
        return Ok(None);
    };
    Instant::parse(&word)
        .map(Some)
        .ok_or_else(|| refused(INSTANT, rule))
}

/// What the words of a gated command arm in its state directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Armed {
    /// The control arm, or no instant: the base's composition, with no record.
    Nothing,
    /// No writes record stands: the tenure of this start is the cycle's first under the instant, and records.
    First(Instant),
    /// The cycle's writes record stands: a later tenure of the cycle, which runs the base's composition.
    Later(Instant),
}

impl Armed {
    pub(crate) fn instant(self) -> Option<Instant> {
        match self {
            Self::Nothing => None,
            Self::First(instant) | Self::Later(instant) => Some(instant),
        }
    }
}

/// `armed` reads what the command's words arm beside the writes record of `dir`, for the command's `(run, cycle)`.
///
/// # Errors
///
/// As [`named`], and [`refused`] where `dir` holds a writes record of another run or cycle or one whose header
/// does not read.
pub(crate) fn armed(var: Var<'_>, dir: &Path, scope: (&str, u64)) -> Result<Armed, String> {
    let Some(instant) = named(var)? else {
        return Ok(Armed::Nothing);
    };
    match hold::standing(dir, scope) {
        Ok(false) => Ok(Armed::First(instant)),
        Ok(true) => Ok(Armed::Later(instant)),
        Err(why) => Err(refused(INSTANT, &why)),
    }
}
