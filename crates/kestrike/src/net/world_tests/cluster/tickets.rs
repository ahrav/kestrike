//! The tickets a cluster world's classes of candidates hold in a lottery
//! selection ([`crate::sim::lottery`]).
//!
//! In a profile that cancels, a fault phase offers a CANCEL of each key a
//! client holds an undecided GET of, from the instant that issued the GET
//! and while the phase's budget of generated operations lasts, and the
//! clock stands still while an event is runnable. A draw that gives a
//! CANCEL the share of any other candidate therefore cancels many GETs at
//! the instant that issued them, before the clock moves, and the phase's
//! budget buys fewer reads that run on to an outcome of their owner's. A
//! class of CANCELs holds one ticket and every other class [`COMMON`]: a
//! turn is [`COMMON`] times as likely to draw any other class it offers as
//! a class of CANCELs, and a CANCEL still takes a share of every turn that
//! offers it.

use std::num::NonZeroU32;

use crate::sim::choice::Domain;
use crate::sim::lottery::CLASS;

use super::CANCEL;

/// The tickets of a class that holds no CANCEL.
pub(super) const COMMON: NonZeroU32 = NonZeroU32::new(64).expect("a positive count");

/// The tickets of the class of cluster candidates that starts with
/// `class`: its domain, its event code, its partition and its client.
pub(super) fn tickets(class: [u8; CLASS]) -> NonZeroU32 {
    if class[0] == Domain::Workload as u8 && class[1] == CANCEL {
        NonZeroU32::MIN
    } else {
        COMMON
    }
}
