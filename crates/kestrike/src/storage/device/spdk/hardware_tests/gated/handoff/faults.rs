//! The two scripted faults of a handoff's transfer: the store refuses the write, or commits it and loses its answer.
//!
//! OWN-WRITE: the hook of the lane's thread arms the store's one-shot fault at [`Point::TransferSubmitted`], where the next
//! store write of that thread is the transfer's own, and takes an unused one away at [`Point::Transferred`]. So no other
//! write of the tenure takes the fault.
//!
//! TAKEN-ONLY: the hook publishes the record `cell-handoff-fault.<ordinal>` behind the transfer's return, and only where the
//! fault is gone then. So a transfer that never left, or that the client refused ahead of its write, leaves no record. The
//! record does not show what the store committed: the shard record does.
//!
//! QUIET-LANE: the hook tells no error of its own, since a stalled error stream would hold the lane's thread and the
//! owner's stop behind it. It keeps the error of a record that did not publish for the owner's thread.

use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use super::super::super::cell::exercise::record_name;
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::state;
use super::super::instants::line;
use super::records::Of;
use crate::host::lane::{LANE_HOOK, Point};
use crate::soak::{FAULT, Fault};

/// The kind of the fault's record's name.
pub(super) const TAKEN: &str = "handoff-fault";

/// The short name of the variable that gives `handoff` the fault of its transfer.
pub(super) const TRANSFER: &str = "TRANSFER";

/// A fault of the transfer's store write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Instant {
    /// The store refuses the write, so the shard record still names the former.
    #[serde(rename = "transfer-refused")]
    Refused,
    /// The store commits the write and gives no answer, so the shard record names the second host.
    #[serde(rename = "transfer-unknown")]
    Unknown,
}

impl Instant {
    pub(super) const ALL: [Self; 2] = [Self::Refused, Self::Unknown];

    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Refused => "transfer-refused",
            Self::Unknown => "transfer-unknown",
        }
    }

    /// The cause that the former's end record states behind the fault: its product exit.
    pub(super) fn cause(self) -> &'static str {
        match self {
            Self::Refused => "Exit::Rerun(Planned)",
            Self::Unknown => "Exit::Deposed",
        }
    }

    /// Whether the store committed the transfer's write, so the shard record names the second host.
    pub(super) fn lands(self) -> bool {
        match self {
            Self::Refused => false,
            Self::Unknown => true,
        }
    }

    fn fault(self) -> Fault {
        match self {
            Self::Refused => Fault::WriteRefused,
            Self::Unknown => Fault::WriteUnanswered,
        }
    }

    /// The fault that `reader` names, or `None` for a variable that is unset or empty.
    ///
    /// # Errors
    ///
    /// Another word.
    pub(super) fn read(reader: &Reader<'_>) -> Result<Option<Self>, String> {
        let Some(word) = reader.set(TRANSFER)?.filter(|word| !word.is_empty()) else {
            return Ok(None);
        };
        let found = Self::ALL.into_iter().find(|instant| instant.word() == word);
        let rule = "transfer-refused or transfer-unknown, or unset";
        found
            .map(Some)
            .ok_or_else(|| Reader::refused(TRANSFER, &word, rule))
    }
}

/// That the transfer's store write took the fault `transfer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Taken {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) transfer: Instant,
}

#[derive(Default)]
struct Standing {
    given: Option<Taken>,
    reached: bool,
    unpublished: Option<String>,
}

/// What an armed tenure shares with the hook of its lane's thread.
#[derive(Default)]
pub(super) struct Faults(Mutex<Standing>);

impl Faults {
    fn standing(&self) -> std::sync::MutexGuard<'_, Standing> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hands the hook the fault of the one transfer that the tenure is about to be asked for.
    pub(super) fn give(&self, taken: Taken) {
        self.standing().given = Some(taken);
    }

    /// Whether the lane reached the store write of a transfer whose fault was given ahead of it, behind the exit's drain
    /// and the owner's withdrawal.
    pub(super) fn reached(&self) -> bool {
        self.standing().reached
    }

    /// Why the fault's record did not publish, once behind the lane.
    pub(super) fn unpublished(&self) -> Option<String> {
        self.standing().unpublished.take()
    }

    fn submitted(&self) {
        let mut standing = self.standing();
        standing.reached |= standing.given.is_some();
        if let Some(taken) = &standing.given {
            FAULT.set(Some(taken.transfer.fault()));
        }
    }

    /// The lane tells the transfer's return for one whose enrollment it refused as well, which armed nothing.
    fn transferred(&self, base: &Base) {
        let mut standing = self.standing();
        let Some(taken) = standing.given.take().filter(|_| standing.reached) else {
            return;
        };
        if FAULT.take().is_some() {
            return;
        }
        let name = record_name(TAKEN, taken.of.ordinal);
        let published = state::publish(&base.state, &name, line(&taken).as_bytes());
        standing.unpublished = published
            .err()
            .map(|error| format!("{name}: {:?}", error.kind()));
    }
}

/// The hook stays allocated for the process's life, one for an armed tenure. The calling thread holds none ahead of it.
pub(super) fn planted(base: &Base) -> Arc<Faults> {
    let faults = Arc::new(Faults::default());
    let (shared, base) = (Arc::clone(&faults), base.clone());
    let hook = move |point| match point {
        Point::TransferSubmitted => shared.submitted(),
        Point::Transferred => shared.transferred(&base),
        _ => {}
    };
    LANE_HOOK.set(Some(Box::leak(Box::new(hook))));
    faults
}
