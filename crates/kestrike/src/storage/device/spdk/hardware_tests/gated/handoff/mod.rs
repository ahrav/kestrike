//! The places where an owner's tenure asks whether a planned handoff between two hosts runs on it: where its duties are
//! built, in each serving turn and where its serving closes. No command of this tree arms a handoff, so each answers as
//! for an owner without one.

mod seams_tests;

use crate::bind::OwnerLock;
use crate::failover::planned::{Deadline, RequestKey};
use crate::host::duties::Composes;
use crate::host::{Inputs, Link};
use crate::net;

/// What one serving turn of the owner shows a handoff.
#[expect(dead_code, reason = "no handoff of this tree reads a turn")]
pub(crate) struct Turn<'t> {
    /// The turn's reading of the turn clock, in microseconds.
    pub(crate) now_us: u64,
    /// The views that the duties submitted.
    pub(crate) views: u64,
    /// Whether a planned exit of the duties runs.
    pub(crate) exits: bool,
    /// Where the owner's transfer stands.
    pub(crate) transfer: Option<net::Handoff>,
    /// The session of the accepted open.
    pub(crate) session: Option<u64>,
    pub(crate) lock: &'t OwnerLock,
    pub(crate) inputs: &'t Inputs,
    pub(crate) link: &'t Link,
}

/// The request intake that a handoff gives the duties.
pub(crate) fn requests() -> Option<(RequestKey, Deadline)> {
    None
}

/// The composition that the duties ask for beside a request intake.
pub(crate) fn next_start() -> Option<Box<dyn Composes>> {
    None
}

/// `turned` is a handoff's part of a serving turn, behind the duties' own. With no handoff it builds no view of the turn.
pub(crate) fn turned<'t>(_: impl FnOnce() -> Turn<'t>) {}

/// Whether the tenure ended by the transfer that a handoff asked it for, with no stop request ahead of it.
pub(crate) fn withdrew() -> bool {
    false
}
