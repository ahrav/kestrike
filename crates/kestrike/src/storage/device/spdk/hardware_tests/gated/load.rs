//! The load of a gated tenure: the reads and the refills its wire keeps open at once, so that the command
//! table of an owner under the attach shape's rule reads full.
//!
//! Invariants:
//!
//! - RESENDS-ROWS: a target is a key with the version and the class of the last fill of that key the owner
//!   acknowledged to the tenure's wire, and it stays one only while no later fill or invalidation of the key
//!   ended otherwise than acknowledged. A refill so carries the bytes of an acknowledged fill, and a read
//!   expects them: the load opens no version that the ledger's rows lack.
//! - ONE-REFILL-A-KEY: at most one refill of a key is open, so each open refill replaces one object.
//! - BOUNDED: the load keeps at most `gets` reads and `puts` refills open and sends at most `refills` refills.

use serde::{Deserialize, Serialize};

use super::super::cell::ops::{Op, Outcome, Request};

/// What a tenure's load is sized by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The reads the load keeps open: the GETs of the rule's result.
    pub(crate) gets: u32,
    /// The refills the load keeps open: the PUTs of the rule's result.
    pub(crate) puts: u32,
    /// The refills the load sends at the most.
    pub(crate) refills: u64,
    /// The fills and invalidations of the pattern. The load begins once the wire took that many acts and the
    /// owner acknowledged each.
    pub(crate) acts: u64,
}

/// A key the load reads and refills, as the owner last acknowledged it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) key: u64,
    pub(super) version: u64,
    pub(super) class: usize,
}

impl Target {
    pub(super) fn request(&self, op: Op) -> Request {
        Request {
            op,
            key: self.key,
            version: self.version,
            class: self.class,
        }
    }
}

/// The targets of one tenure, in the order of their first acknowledgment, with the place of the next read and
/// of the next refill.
#[derive(Debug, Default)]
pub(super) struct Targets {
    keys: Vec<Target>,
    read: usize,
    refill: usize,
}

impl Targets {
    /// `settled` takes the end of a fill or an invalidation the wire sent for its channel (RESENDS-ROWS): an
    /// acknowledged fill makes its key a target at its version and class, and every other end of a fill or an
    /// invalidation takes the key out.
    pub(super) fn settled(&mut self, request: Request, outcome: Outcome) {
        if request.op == Op::Get {
            return;
        }
        let at = self.keys.iter().position(|held| held.key == request.key);
        let filled = request.op == Op::Fill && outcome == Outcome::Acked;
        let target = Target {
            key: request.key,
            version: request.version,
            class: request.class,
        };
        match (at, filled) {
            (Some(at), true) => self.keys[at] = target,
            (None, true) => self.keys.push(target),
            (Some(at), false) => drop(self.keys.remove(at)),
            (None, false) => {}
        }
    }

    pub(super) fn len(&self) -> usize {
        self.keys.len()
    }

    /// The target of the next read, in turn.
    pub(super) fn next_read(&mut self) -> Option<Target> {
        let target = *self.keys.get(self.read % self.keys.len().max(1))?;
        self.read = self.read.wrapping_add(1);
        Some(target)
    }

    /// The target of the next refill, in turn: the next key of which `open` reads no refill open
    /// (ONE-REFILL-A-KEY), or `None` where each key has one.
    pub(super) fn next_refill(&mut self, open: impl Fn(u64) -> bool) -> Option<Target> {
        let keys = self.keys.len();
        for step in 0..keys {
            let at = self.refill.wrapping_add(step) % keys;
            if !open(self.keys[at].key) {
                self.refill = at.wrapping_add(1);
                return Some(self.keys[at]);
            }
        }
        None
    }
}

/// What a tenure's load sent and what came of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tally {
    /// Reads that ended, and those of them that ended a hit with the bytes of their key's row.
    pub(crate) reads: u64,
    pub(crate) hits: u64,
    /// Refills the load sent, and those the owner acknowledged.
    pub(crate) refills: u64,
    pub(crate) acked: u64,
}
