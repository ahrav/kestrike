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
mod sim_tests;
#[cfg(test)]
pub(crate) mod tally_tests;
mod watermark;
#[cfg(test)]
mod watermark_tests;

pub(crate) use client::Naming;
#[cfg(test)]
pub(crate) use client::plant;
#[cfg(test)]
pub(crate) use client::probe::volume_decodes;
pub use client::{
    Alarm, Bumped, Client, Enrolled, Flipped, Outgoing, Read, RecordClass, StoreError, Tallied,
    Tally, Tracked, Transferred,
};
pub use contract::{
<<<<<<< HEAD
    ITEM_LIMIT, Item, Key, Outcome, ReadFailure, Refusal, Store, Unavailable, Version, Write,
||||||| merged common ancestors
pub use contract::{ITEM_LIMIT, Item, Key, Outcome, Refusal, Store, Unavailable, Version, Write};
=======
    ITEM_LIMIT, Instance, Item, Key, Outcome, Refusal, Store, Unavailable, Version, Write,
>>>>>>> c3a8048656e545897d734f6150d7ac3e873f31c0
};
pub(crate) use watermark::FORMAT as WATERMARK_FORMAT;
#[cfg(test)]
pub(crate) use watermark::LOAD_LIMIT;
pub(crate) use watermark::Linked;
pub(crate) use watermark::READS as WATERMARK_READS;
#[cfg(test)]
pub(crate) use watermark::{DECODED, OWNER_ERRNO, READ_ERRNO};
pub use watermark::{FileLog, Regression, Unloaded, UnreadFormat, Watermark, WatermarkLog};
