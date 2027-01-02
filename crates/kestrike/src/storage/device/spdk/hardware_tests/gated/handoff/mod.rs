//! The exercise "planned handoff" on the host pair: the first host's owner hands its shard to the second host by the
//! cache's own transfer, and the second host starts over the store that the first one left.
//!
//! The first host's own process names the standby ([`acts`]), states the boundary and delivers the sealed request to its
//! own inbox ([`tenure`]), since no other process can open the store of a serving owner and no production command sends
//! the request. The command `handoff` asks for it and returns once the transfer landed and the owner's unit is gone
//! ([`commands`]). The second host then restarts as the owner that the shard record names ([`standby`]), and its check holds
//! it to exactly the membership at the boundary ([`check`], [`membership`]).
//!
//! In the exercise "planned handoff refused" the store refuses the transfer's write, or commits it and gives no answer
//! ([`faults`]). `resolve` then names the one host that the shard record lets serve, and the start of the other host has to
//! be refused as waiting ([`resolve`]).
//!
//! A tenure of any other start holds none of this: each seam reads one thread-local that is empty there.

mod acts;
mod acts_tests;

pub(super) mod check;

pub(super) mod commands;

mod fault_tests;
mod faults;

mod limits;

mod membership;

mod own_end_tests;

mod pair_tests;

mod records;

mod resolve;

mod standby;

mod tenure;

pub(super) use standby::Standing;
pub(super) use tenure::{Turn, next_start, requests, turned, withdrew};
