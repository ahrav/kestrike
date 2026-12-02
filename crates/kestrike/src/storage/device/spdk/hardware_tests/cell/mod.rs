//! `owner` opens, clean-stops and zeroes one device's cache over a rig in the test build. `ops` runs fills, invalidations and gets over an open tenure.

mod cap;
mod cap_tests;
mod ops;
mod owner;
mod owner_tests;
mod sim;
mod state;
mod state_tests;
