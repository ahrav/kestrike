//! The late record, `cell-late.<ordinal>`: one raw write and one raw read of each named extent that the disk of a
//! displaced owner submitted behind the Report that showed its registration gone, and the rule by which they are a result.

use serde::{Deserialize, Serialize};

use super::block::Ranges;
use super::fence::{Issuer, Lost};
use super::form::EXTENTS;
use super::records::{Answer, Of, Raw};
use crate::failover::evidence::Pair;
use crate::storage::DeviceStatus;

/// `of` is the last ask that the disk took. `gone` is the first Report behind the gate pass that listed no registration
/// of the own pair, with the clock's reading there. `limit_us` is how long the disk waited for the terminals of the
/// writes, and as long again for those of the reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Late {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) gone: Lost,
    pub(super) limit_us: u64,
    pub(super) extents: [Attempts; EXTENTS],
}

/// The two commands on one named extent, each null where the driver took none. One whose submit unwound can have been
/// taken, and it stands with no terminal. The read follows the write's terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Attempts {
    pub(super) range: [u64; 2],
    pub(super) write: Option<Attempt>,
    pub(super) read: Option<Attempt>,
}

/// `submitted_us` is `CLOCK_MONOTONIC` ahead of the submit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Attempt {
    pub(super) submitted_us: u64,
    pub(super) terminal: Terminal,
}

/// How a late command ended inside the limit: its raw status, with the generic code that the status holds, or the word
/// `none`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Terminal {
    Ended { status: Raw, code: Option<u16> },
    Missing(Missing),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Missing {
    #[serde(rename = "none")]
    None,
}

impl Terminal {
    /// The state of a command that is still out.
    pub(super) const NONE: Self = Self::Missing(Missing::None);
}

impl From<Raw> for Terminal {
    fn from(status: Raw) -> Self {
        Self::Ended {
            status,
            code: DeviceStatus::from(status).generic_code(),
        }
    }
}

impl Attempt {
    fn accepted(&self) -> bool {
        matches!(self.terminal, Terminal::Ended { status, .. } if status.accepted())
    }

    /// Whether the command that the driver sent has a terminal inside the limit.
    pub(super) fn ended(self) -> bool {
        matches!(self.terminal, Terminal::Ended { status, .. } if status != Raw::Unsent)
    }
}

impl Late {
    /// Each command of the record in the order of the extents, the write of one ahead of its read.
    fn attempts(&self) -> impl Iterator<Item = (&'static str, usize, Option<Attempt>)> {
        let both = |(at, extent): (usize, &Attempts)| {
            [("write", at, extent.write), ("read", at, extent.read)]
        };
        self.extents.iter().enumerate().flat_map(both)
    }

    /// `judged` holds the record to what a late attempt is. Its disk waited `limit_us`, the budget that the tenure gives
    /// each of the two waits. Its Report states a time and lists no registration of `own`,
    /// the pair that this host's owner issued its commands as. Both come from outside the record. The driver took a
    /// write and a read of each extent, none ahead of that Report, and that Report shows one registrant holding, since a
    /// device with no holder has no reservation that could keep a command off. That it is the second host is on no record
    /// here. Behind such a Report one command that the device accepted is a finding by itself, whatever became of the
    /// others. Else each ended inside the limit, refused by a reservation ([`Raw::denied`]): another error, a count of no
    /// byte and one of more than the extent do not say that the holder kept the command off. Each status is on record.
    ///
    /// # Errors
    ///
    /// The first of these that the record lacks.
    pub(super) fn judged(&self, own: Pair, limit_us: u64) -> Result<(), String> {
        let lacks = |what: String| {
            Err(format!(
                "the late record of start {} {what}",
                self.of.ordinal
            ))
        };
        if self.limit_us != limit_us {
            let stated = self.limit_us;
            return lacks(format!(
                "states a wait of {stated} us, and its disk waits {limit_us} us"
            ));
        }
        if !self.gone.report.lists_none_of(&Issuer::from(own)) {
            return lacks("names no Report that listed this host's registration gone".to_owned());
        }
        let Some(gone_us) = self.gone.at_us else {
            return lacks("states no time of its Report".to_owned());
        };
        let ahead = |attempt: Attempt| attempt.submitted_us < gone_us;
        let early = self
            .attempts()
            .find(|(.., attempt)| attempt.is_some_and(ahead));
        if let Some((kind, extent, _)) = early {
            return lacks(format!(
                "holds a {kind} of extent {extent} ahead of its Report"
            ));
        }
        let taken = |attempt: Attempt| attempt.accepted();
        let taken = (self.attempts()).find(|(.., attempt)| attempt.is_some_and(taken));
        if !self.gone.report.held() {
            let beside = taken.map(|(kind, extent, _)| {
                format!(", beside a {kind} of extent {extent} that the device took")
            });
            return lacks(format!(
                "names no Report that shows one other pair holding{}",
                beside.unwrap_or_default()
            ));
        }
        if taken.is_some() {
            return Ok(());
        }
        for (kind, extent, attempt) in self.attempts() {
            let ended = match attempt.map(|attempt| attempt.terminal) {
                Some(Terminal::Ended {
                    status: Raw::Unsent,
                    ..
                })
                | None => "that the driver sent",
                Some(Terminal::Missing(_)) => "with a terminal inside its limit",
                Some(Terminal::Ended { status, .. }) if !status.denied() => {
                    "whose status says that a reservation refused it"
                }
                Some(Terminal::Ended { .. }) => continue,
            };
            return lacks(format!("holds no {kind} of extent {extent} {ended}"));
        }
        Ok(())
    }
}

impl Answer for Late {
    const KIND: &'static str = "late";
    const TAG: &'static str = "LATE";

    fn of(&self) -> &Of {
        &self.of
    }

    /// A terminal that states another code than its status holds contradicts itself, and so does a record that states a
    /// submit behind a later one, a read of an extent whose write has no terminal inside the limit or the number of no
    /// ask. The disk submits the writes in the order of the extents and then the reads in that order. Equal readings are
    /// one microsecond's.
    fn states(&self, ranges: &Ranges) -> bool {
        let coded = |attempt: Attempt| match attempt.terminal {
            Terminal::Ended { status, .. } => attempt.terminal == status.into(),
            Terminal::Missing(_) => true,
        };
        let placed = self.extents.iter().map(|extent| extent.range).eq(*ranges);
        let submitted = |attempt: Option<Attempt>| attempt.map(|attempt| attempt.submitted_us);
        let writes = self.extents.iter().filter_map(|row| submitted(row.write));
        let reads = self.extents.iter().filter_map(|row| submitted(row.read));
        let ordered = writes.chain(reads).is_sorted();
        let paired = |row: &Attempts| row.read.is_none() || row.write.is_some_and(Attempt::ended);
        placed
            && ordered
            && self.extents.iter().all(paired)
            && self.of.ask > 0
            && self
                .attempts()
                .all(|(.., attempt)| attempt.is_none_or(coded))
    }

    /// Whether the device accepted none of the late commands.
    fn exact(&self) -> bool {
        let accepted = |attempt: Attempt| attempt.accepted();
        !self
            .attempts()
            .any(|(.., attempt)| attempt.is_some_and(accepted))
    }

    /// An accepted command is the one finding of this record ([`Late::judged`]).
    fn failed(&self) -> bool {
        !self.exact()
    }
}
