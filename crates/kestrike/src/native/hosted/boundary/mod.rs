//! The C boundary of the hosted client: the records of `kestrike.h`, the checks of what a C caller passes, the token tables and one function for each exported call. The C interface's crate holds the exported items alone, each one guarded call of a function here.
//!
//! The boundary adds no meaning to the handle's calls. A call returns [`OK`], [`REFUSED`] for an argument the boundary itself refused, or [`PANICKED`]; a start alone returns more, its start error's number. What else a call of the handle answers is a member of the call's out-record: an optional value under a presence member, an enumeration under its number. Each submodule states the invariants it owns: the layouts and the numbers, the checks, the build of the handle's configuration, the tables and the calls.
//!
//! A refusal of a configuration record whose two head words are not the library's own rests on the specification's comment of 19 December 2026 on the C record's two head words: it reads as the configuration's start error, under [`START_CONFIG_RECORD`], and the boundary writes no other number for that mismatch.

mod abi;
mod calls;
#[cfg(all(test, not(loom)))]
mod calls_tests;
mod checks;
mod configuration;
#[cfg(all(test, not(loom)))]
mod configuration_tests;
mod reads;
mod requests;
#[cfg(all(test, not(loom)))]
mod requests_tests;
mod tables;
#[cfg(kani)]
mod verification;

pub use abi::{
    ABSENT, CANCEL_ENDED, CANCEL_NOTHING, Client, Completion, Config, CountersRecord, HandleToken,
    LIST_CAP, LendResult, LoanToken, OK, PANICKED, PATH_CAP, PRESENT, Peer, Pool, Put, REFUSED,
    RuntimeToken, START_CONFIG_RECORD, START_STARTED, StartResult, StopReport, SubmitResult,
    TAKEN_DONE, TAKEN_GONE, TAKEN_PENDING, Taken, Ticket, VERSION, cancelled, cause, no_iommu,
    no_iommu_of, outcome, page, page_of, pool_kind, pool_kind_of, presence, release_stage,
    start_error, taken,
};
pub use calls::{Guarded, counters, guarded, handle, now_us, start, stop, version};
pub use requests::{
    cancel, completion_release, get, invalidate, lend, lent_put, lent_release, lent_write, take,
    wait,
};
