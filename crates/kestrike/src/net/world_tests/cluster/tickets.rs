//! The tickets a cluster world's classes of candidates hold in a lottery
//! selection ([`crate::sim::lottery`]): one count for each kind of event,
//! its domain and its code, whatever its partition and client.
//!
//! A count decides how often a turn that offers the kind runs it, against
//! the other kinds offered at the same instant, and the clock stands still
//! while an event is runnable. The counts are powers of four between 1 and
//! 1,024, and a kind [`TABLE`] does not name holds [`COMMON`].
//!
//! [`TABLE`] is the best vector of a cross-entropy search over the kinds'
//! counts: the search runs a population of vectors, keeps the best and
//! draws the next population from them (Rubinstein, *The Cross-Entropy
//! Method for Combinatorial and Continuous Optimization*, Methodology and
//! Computing in Applied Probability 1(2), 1999). A vector's score is the
//! geometric mean, over six controls of the cluster profiles, of the runs
//! that end in the control's failure for each turn the control's runs
//! take, lowered where fewer than four in five runs of `cluster-broad`
//! count as a pass. The six are the three ordering controls of the `order`
//! module and the wrong-owner, stale-read and late-stale controls. A mean
//! over controls of several premises matters: the three ordering controls
//! share one premise, a GET of the hot key accepted before the key's first
//! publication and decided after it, and a vector scored on them alone
//! serves that premise at the cost of the late-stale control and of the
//! profile's passes.
//!
//! The counts are the search's and carry no reason of their own, with one
//! exception the search finds in every vector it keeps: a CANCEL holds one
//! ticket. A fault phase of a profile that cancels offers a CANCEL of each
//! key a client can cancel a GET of, so a draw that gives a CANCEL another
//! candidate's share cancels GETs before their reads run.
//!
//! Every kind holds a ticket, so every runnable candidate keeps a positive
//! share of each turn: the table orders the events of one instant,
//! excludes no order of them and holds none back past it.

use std::num::NonZeroU32;

use crate::sim::choice::Domain;
use crate::sim::lottery::CLASS;
use crate::storage::device::sim::Stage;

use super::{CANCEL, CLIENT_POLL, COVER, OWNER_POLL, PREPARE, PROBE, PUT, SERVICE, SUPPLY};

const fn count(tickets: u32) -> NonZeroU32 {
    NonZeroU32::new(tickets).expect("a positive count")
}

/// The tickets of a kind [`TABLE`] does not name.
pub(super) const COMMON: NonZeroU32 = count(64);

/// The kinds of candidate whose tickets differ from [`COMMON`]: a kind's
/// domain, its code and its count.
const TABLE: [(Domain, u8, NonZeroU32); 11] = [
    (Domain::Workload, OWNER_POLL, count(4)),
    (Domain::Workload, CLIENT_POLL, count(256)),
    (Domain::Workload, SERVICE, count(4)),
    (Domain::Workload, PREPARE, count(16)),
    (Domain::Workload, SUPPLY, count(16)),
    (Domain::Workload, PROBE, count(1)),
    (Domain::Workload, COVER, count(1_024)),
    (Domain::Workload, PUT, count(16)),
    (Domain::Workload, CANCEL, count(1)),
    (Domain::Disk, Stage::Post as u8, count(4)),
    (Domain::Disk, Stage::Admit as u8, count(4)),
];

/// The tickets of the class of cluster candidates that starts with
/// `class`: its domain, its event code, its partition and its client.
pub(super) fn tickets(class: [u8; CLASS]) -> NonZeroU32 {
    TABLE
        .iter()
        .find(|(domain, code, _)| class[0] == *domain as u8 && class[1] == *code)
        .map_or(COMMON, |(_, _, held)| *held)
}
