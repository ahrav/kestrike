//! `core` holds the definitions every judge and the contract validator share, and the core family's
//! invariant and validity judges. `ordering` holds the ordering family's record checks and its
//! validity judge. The library exposes `ordering` only on Linux targets.

pub mod core;
#[cfg(target_os = "linux")]
pub mod ordering;
