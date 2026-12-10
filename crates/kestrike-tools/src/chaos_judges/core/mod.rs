//! Changing only the status preserves the row digest and the receipt's identity.

pub mod forms;
pub use forms::{finite, nesting, row_digest, stamp};
