//! `KESTRIKE_CELL_CLOCK` selects the gated owner's physical clock provider.
//!
//! Invariants:
//!
//! - NAMED-PROVIDER: An unset `KESTRIKE_CELL_CLOCK` or `scripted` selects the scripted clock; `segment` selects
//!   the shipped provider. A shipped provider that fails to open ends the tenure with a refused open before any
//!   store or device write.
//! - ONE-CLOCK-A-DIRECTORY: All tenures of one state directory use one provider. An owner under `segment` lodges
//!   [`CLOCK_MARK`] before its tenure, and [`held`] refuses a command whose provider differs from the
//!   directory's.
//! - PRODUCTION-ARGUMENTS: [`CONTRACT`], [`READ_ATTEMPTS`] and [`BRACKET_NS`] equal the soak volume's clock
//!   contract and reader bounds.

use std::path::Path;

use serde_json::Value;

use super::super::cell::commands::Var;
use super::super::cell::exercise::clock_marked;
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::owner::Opened;
use super::super::cell::rules::{CLOCK_MARK, Clock, Load, Said};
use super::super::cell::state;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::portable::{DEFAULT_MARKER, DEFAULT_SEGMENT};
use crate::storage::{ClockReport, PhysicalClock, RecoveryReport, Storage, Trust};

pub(crate) const CLOCK: &str = "CLOCK";

pub(crate) use super::super::cell::binding::{
    CLOCK as CONTRACT, CLOCK_BRACKET_NS as BRACKET_NS, CLOCK_READ_ATTEMPTS as READ_ATTEMPTS,
};

pub(crate) const WORDS: &str = "\
The gated start and its owner also read:
  KESTRIKE_CELL_CLOCK        unset, or scripted: the owner's volume reads the cases' clock, which reports each
                             reading trusted, under the sizing's clock contract. segment: the owner opens the
                             shipped clock provider over the clock segment (/run/kestrike-clock/shm0 on
                             AArch64, /var/run/clockbound/shm0 elsewhere) and /dev/vmclock0 with the
                             soak's arguments (smeared UTC, 4 read attempts, a bracket of 1 ms), and its volume
                             takes the soak's clock contract (10 ms, 200 ppm). Another word, an empty one
                             included, exits 2 ahead of every write. start hands its owner's unit the word
                             segment and no other; fill, stop and check read no word and take the provider
                             from the open record
Under segment the owner lodges cell-clock, one line, in the state directory ahead of its tenure, and the
record stands until a wipe. A start and an owner under segment exit 2 over a state directory that holds no
cell-clock and in which an earlier start entered a tenure or the soak store's directory stands: an owner
under the scripted clock wrote that volume. A start and an owner under scripted exit 2 over a state
directory that holds cell-clock. An entry at that name of other bytes exits 2 under either word.
Under segment a provider whose segment or marker device does not open ends the tenure with a refused open
of the reason code clock-provider, ahead of every store and device write.
Under segment the owner reads the provider once ahead of its first write to the state directory. A reading
that is not trusted exits 2 with the reader's cause, with no tenure entered and nothing written.
Under segment the open record holds two members more. clock is an object of provider (segment), reading
(trusted, untrusted or unread) and reason (the reader's cause beside untrusted, else null): the volume's
report of the provider's last reading at the turn that submits the record, which behind a warm load is that
load's sample; a refused open states unread, also one that the owner's command layer writes. load is null beside a cold or refused open and, beside a warm
open, an object of installed and omitted, the counts of the warm load's report, and cause and reason, that
report's refusal class and clock reason, each null where the report holds none. fill and check exit 2 for an
open record that names segment over a state directory with no cell-clock, and for one that names no
provider over a state directory that holds it.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Provider {
    Scripted,
    Segment,
}

#[derive(Clone, Copy)]
pub(crate) struct Source<'s> {
    pub(crate) provider: Provider,
    pub(crate) open: &'s dyn Fn() -> Result<Box<dyn PhysicalClock>, String>,
}

impl Provider {
    fn parse(word: Option<&str>) -> Option<Self> {
        match word {
            None | Some("scripted") => Some(Self::Scripted),
            Some(Clock::SEGMENT) => Some(Self::Segment),
            Some(_) => None,
        }
    }

    pub(crate) fn source(self) -> Source<'static> {
        let open: &dyn Fn() -> Result<Box<dyn PhysicalClock>, String> = match self {
            Self::Scripted => &|| Ok(ScriptedClock::trusted()),
            Self::Segment => &|| opened_at(Path::new(DEFAULT_SEGMENT), Path::new(DEFAULT_MARKER)),
        };
        Source {
            provider: self,
            open,
        }
    }

    pub(crate) fn passed(self) -> Option<(String, String)> {
        (self == Self::Segment).then(|| (Reader::name(CLOCK), Clock::SEGMENT.to_owned()))
    }

    pub(crate) fn contracted(self, mut storage: Storage<TestPlatform>) -> Storage<TestPlatform> {
        if self == Self::Segment {
            storage.clock = CONTRACT;
        }
        storage
    }

    pub(crate) fn members(self, open: Opened, stated: Option<&Stated>) -> Option<(Value, Value)> {
        if self == Self::Scripted {
            return None;
        }
        let said = stated.map_or(Said::Unread, |stated| stated.said.clone());
        let load = stated
            .filter(|_| open == Opened::Warm)
            .map(|stated| stated.load.clone());
        Clock::Segment(said, load).members()
    }
}

pub(crate) fn opened_at(segment: &Path, marker: &Path) -> Result<Box<dyn PhysicalClock>, String> {
    let mut clock = super::super::cell::binding::segment_at(segment, marker, &|| false)?;
    if !clock.inputs().opened {
        return Err(format!(
            "the shipped clock provider: the segment {} or the marker device {} did not open",
            segment.display(),
            marker.display()
        ));
    }
    Ok(Box::new(clock))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stated {
    said: Said,
    load: Load,
}

impl Stated {
    pub(crate) fn of(clock: &ClockReport, recovery: &RecoveryReport) -> Self {
        let said = match clock.trust {
            None => Said::Unread,
            Some(Trust::Trusted) => Said::Trusted,
            Some(Trust::Untrusted(cause)) => Said::Untrusted(format!("{cause:?}")),
        };
        let warm = &recovery.warm;
        let load = Load {
            installed: warm.installed,
            omitted: warm.omitted,
            cause: warm.cause.map(|cause| format!("{cause:?}")),
            reason: warm.reason.map(|reason| format!("{reason:?}")),
        };
        Self { said, load }
    }
}

fn refused(rule: &str) -> String {
    format!("{}: {rule}\n{WORDS}", Reader::name(CLOCK))
}

/// On provider open failure, `ahead` returns `Ok(())` so the tenure can report a refused open with reason code `clock-provider`.
///
/// # Errors
///
/// For `Trust::Untrusted(cause)`, `ahead` returns a `KESTRIKE_CELL_CLOCK` refusal that states `cause`.
pub(crate) fn ahead(source: Source<'_>) -> Result<(), String> {
    let Ok(mut clock) = (source.open)() else {
        return Ok(());
    };
    match clock.read().trust {
        Trust::Trusted => Ok(()),
        Trust::Untrusted(cause) => Err(refused(&format!(
            "a provider whose reading ahead of the tenure is trusted: the reader gave {cause:?}"
        ))),
    }
}

pub(crate) fn named(var: Var<'_>) -> Result<Provider, String> {
    let rule = "it admits scripted or segment";
    let word = Reader(var).set(CLOCK).map_err(|_| refused(rule))?;
    Provider::parse(word.as_deref()).ok_or_else(|| refused(rule))
}

pub(crate) fn held(
    provider: Provider,
    dir: &Path,
    base: &Base,
    ordinal: u64,
) -> Result<(), String> {
    let (shipped, scripted) = ("the shipped clock provider", "the scripted clock");
    let other = |found: &str, wrote: &str, named: &str| {
        refused(&format!(
            "{found}: an owner under {wrote} wrote this state directory's volume, and this command names \
             {named}; a wipe of the state directory begins a cycle under the other clock"
        ))
    };
    match (provider, clock_marked(dir).map_err(|why| refused(&why))?) {
        (Provider::Segment, true) | (Provider::Scripted, false) => Ok(()),
        (Provider::Scripted, true) => {
            Err(other(&format!("{CLOCK_MARK} stands"), shipped, scripted))
        }
        (Provider::Segment, false) => match unmarked(dir, base, ordinal)? {
            None => Ok(()),
            Some(found) => {
                let found = format!("no {CLOCK_MARK} stands and {found}");
                Err(other(&found, scripted, shipped))
            }
        },
    }
}

fn unmarked(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<String>, String> {
    let store = crate::soak::STORE_DIR;
    match std::fs::symlink_metadata(dir.join(store)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => return Ok(Some(format!("{store} stands"))),
        Err(error) => return Err(refused(&format!("{store}: {:?}", error.kind()))),
    }
    let earlier = super::hold::preceded(dir, base, ordinal).map_err(|why| refused(&why))?;
    Ok(earlier.map(|earlier| format!("start {earlier} entered a tenure")))
}

pub(crate) fn entered(
    provider: Provider,
    dir: &Path,
    base: &Base,
    ordinal: u64,
) -> Result<(), String> {
    held(provider, dir, base, ordinal)?;
    if provider == Provider::Scripted {
        return Ok(());
    }
    match state::lodged_first(dir, CLOCK_MARK, Clock::mark().as_bytes()) {
        Ok(()) => Ok(()),
        Err(error) if state::replaced(&error) => match clock_marked(dir) {
            Ok(true) => Ok(()),
            Ok(false) => Err(refused(&format!(
                "{CLOCK_MARK} left its name behind its lookup"
            ))),
            Err(why) => Err(refused(&why)),
        },
        Err(error) => Err(refused(&format!("{CLOCK_MARK}: {:?}", error.kind()))),
    }
}
