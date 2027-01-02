//! The rule by which a start behind a handoff serves exactly what the former held: over the former's ledger up to the
//! handoff's boundary, a key whose last row is a fill answers a hit with that version's exact bytes, and every other key of
//! the pattern misses.
//!
//! The rule holds for the first read of each key in the tenure that it judges, ahead of any refill. An answer that is
//! neither a hit nor a miss ends the reading: an error is no miss.

use serde::Serialize;

use super::super::super::cell::channel::{Call, Replied};
use super::super::super::cell::ledger::Line;
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::pattern::Pattern;

/// The keys that a reading found, by what the ledger asks of each. `held` counts the filled keys that answered their exact
/// bytes and `gone` the other keys that missed. `missed` are filled keys that missed, `altered` filled keys that answered
/// other bytes than their last version's, another version or an error of the owner's own judgement, and `kept` keys that
/// hit with no fill as their last row.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Membership {
    pub(super) held: u64,
    pub(super) gone: u64,
    pub(super) missed: Vec<u64>,
    pub(super) altered: Vec<u64>,
    pub(super) kept: Vec<u64>,
}

impl Membership {
    /// `read` asks the owner behind `call` for each key of `pattern` once, against the ledger's rows `inside` the boundary.
    ///
    /// # Errors
    ///
    /// The connection's error, and the first answer to a read that is neither a hit nor a miss.
    pub(super) fn read(
        pattern: &Pattern,
        inside: &[Line],
        call: &mut dyn Call,
    ) -> Result<Self, String> {
        let mut found = Self::default();
        for key in 0..pattern.keys {
            let last = inside.iter().rev().find(|line| line.key == key);
            let filled = last.filter(|line| line.op == Op::Fill);
            let request = Request {
                op: Op::Get,
                key,
                version: 0,
                class: pattern.class(key),
            };
            match (call.call(request)?.replied, filled) {
                (
                    Replied::Hit {
                        version,
                        bytes,
                        judged_error,
                        ..
                    },
                    Some(line),
                ) => {
                    // The gated owner states the version 0 in every hit.
                    let own = !judged_error && [0, line.version].contains(&version);
                    match own && pattern.intact(key, line.version, &bytes) {
                        true => found.held += 1,
                        false => found.altered.push(key),
                    }
                }
                (Replied::Hit { .. }, None) => found.kept.push(key),
                (Replied::Miss, Some(_)) => found.missed.push(key),
                (Replied::Miss, None) => found.gone += 1,
                (replied, _) => {
                    return Err(format!(
                        "the owner answered {replied:?} to the read of key {key}"
                    ));
                }
            }
        }
        Ok(found)
    }
}
