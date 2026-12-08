//! The chaos judges' library: the definitions every judge and the contract validator share.

pub mod core;
#[cfg(target_os = "linux")]
pub mod ordering;
#[cfg(target_os = "linux")]
pub mod reach;
