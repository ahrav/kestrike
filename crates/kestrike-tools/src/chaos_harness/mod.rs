//! The chaos harness: the credential fence's probe and the checked file opens the harness shares.

pub mod cgroup;
pub mod files;
pub mod listing;
pub mod reach;
pub mod settings;

pub use cgroup::{LOCK_HELD, RESERVED_GROUPS, Root, on_cgroup2};
pub use files::{
    RunError, TAIL_BYTES, create_new, open_at, open_regular, read_bounded, read_json, replace_file,
    sha256, text_of, write_new,
};
pub use listing::{Line, parse_listing, swept};
pub use settings::{Judge, Judged, Settings};

#[cfg(test)]
#[path = "support_tests.rs"]
pub(crate) mod tests;
