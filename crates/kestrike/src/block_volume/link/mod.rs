//! The transport between the members of a block volume: sealed frames on nonblocking streams, in memory that is booked once, and the one connection of each peer that carries its route. Nothing here opens a socket or gives a member a vote.

pub mod caller;
pub mod frame;
#[cfg(test)]
mod frame_tests;
pub mod peer;
#[cfg(test)]
mod peer_tests;
pub mod queue;
#[cfg(test)]
mod queue_tests;
