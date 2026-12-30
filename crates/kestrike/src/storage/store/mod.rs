//! The off-volume store: the record keys, the conditional writes a store class offers, and the one client every
//! store access goes through.
//!
//! - UNKNOWN-MAY-COMMIT: [`Outcome::Unknown`] and [`StoreError::Unknown`] mean that the write may have committed.
//!   The production class returns them only when a request byte of the write may have reached the service.
//!   The class returns [`Refusal::Unsent`] when the call ends before sending the write's first request byte.

mod client;
pub mod contract;
pub mod dynamo;
#[cfg(any(test, feature = "measure"))]
pub(crate) mod sim;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod sim_tests;
#[cfg(test)]
pub(crate) mod tally_tests;
mod watermark;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod watermark_presence_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod watermark_tests;

pub(crate) use client::Naming;
#[cfg(test)]
pub(crate) use client::plant;
#[cfg(test)]
pub(crate) use client::probe::volume_decodes;
pub use client::{
    Alarm, Bumped, Client, Enrolled, Flipped, Outgoing, Read, RecordClass, StoreError, Tallied,
    Tally, Tracked, Transferred, Watch,
};
pub(crate) use client::{Relost, Resends};
pub use contract::{
    AT_ONCE, Ask, CallTimes, ITEM_LIMIT, Instance, Item, Key, Outcome, Pace, ReadFailure, Refusal,
    SLOW_CALL_US, Store, Unavailable, Version, Write,
};
#[cfg(any(test, feature = "measure"))]
pub(crate) use watermark::Admitted;
pub(crate) use watermark::FORMAT as WATERMARK_FORMAT;
#[cfg(test)]
pub(crate) use watermark::LOAD_LIMIT;
pub(crate) use watermark::READS as WATERMARK_READS;
#[cfg(test)]
pub(crate) use watermark::{DECODED, OWNER_ERRNO, READ_ERRNO, SIZED};
pub use watermark::{
    FileLog, LogReading, Regression, Unloaded, UnreadFormat, Watermark, WatermarkLog,
};
pub(crate) use watermark::{Linked, unshared};
