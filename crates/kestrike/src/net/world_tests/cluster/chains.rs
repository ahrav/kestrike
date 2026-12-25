//! The chains of a cluster world's candidates for a priority selection
//! ([`crate::sim::pct`]): one chain a process, whatever the count of
//! candidates the process offers.
//!
//! A cluster world's processes are the workload generator, each
//! partition's owner, each logical client's sessions at each partition and
//! each partition's device:
//!
//! - The generator issues the fault phases' operations, a GET, an upload,
//!   an INVALIDATE or a CANCEL at any partition, and the healthy phases'
//!   probe steps. It offers one candidate for every operation it could
//!   issue, by key, slot, client and size, and takes one chain.
//! - A partition's owner polls, services its disk and covers its held
//!   invalidations.
//! - A client at a partition polls and collects its reads, and client 0
//!   also prepares its upload, supplies its fragments and collects its
//!   outcome.
//! - A partition's device runs the stages of its commands.
//!
//! Every candidate of a cluster world belongs to one of them: a candidate
//! of the workload domain carries its code, its partition and its client,
//! and a candidate of any other domain carries its partition in the byte
//! the workload's carries it in, as the partition's `runnable` writes it.

use crate::sim::choice::{Candidate, Domain};

use super::{COVER, GET, OWNER_POLL, PROBE, SERVICE};

/// The generator's chain.
const GENERATOR: u64 = 0;
/// The first number of the owners' chains, of the clients' and of the
/// devices'; a chain's partition and client stand below it.
const OWNER: u64 = 1 << 32;
const CLIENT: u64 = 2 << 32;
const DEVICE: u64 = 3 << 32;

/// The chain of `candidate`: the generator's, its partition's owner's, its
/// client's at its partition, or its partition's device's.
pub(super) fn chain(candidate: &Candidate) -> u64 {
    let bytes = candidate.0;
    let cell = u64::from(bytes[2]) << 8;
    if bytes[0] != Domain::Workload as u8 {
        return DEVICE | cell;
    }
    match bytes[1] {
        PROBE => GENERATOR,
        code if code >= GET => GENERATOR,
        OWNER_POLL | SERVICE | COVER => OWNER | cell,
        _ => CLIENT | cell | u64::from(bytes[3]),
    }
}
