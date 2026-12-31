//! The transport between the members of a block volume: sealed frames on nonblocking streams. Nothing here opens a socket or gives a member a vote.

pub mod frame;
#[cfg(test)]
mod frame_tests;
