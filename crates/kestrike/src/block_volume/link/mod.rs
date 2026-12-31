//! The transport between the members of a block volume: sealed frames on nonblocking streams, in memory that is booked once. Nothing here opens a socket or gives a member a vote.

pub mod caller;
pub mod frame;
#[cfg(test)]
mod frame_tests;
pub mod queue;
#[cfg(test)]
mod queue_tests;
