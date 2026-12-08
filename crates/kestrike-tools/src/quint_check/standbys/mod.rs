//! The `standbys` tables define 27 prefix roots. `projection_cases` expands those roots into 122 cases.
//! `roots` supplies operation builders and recipe fragments for the standbys family, and `tables`
//! uses those builders and fragments.

mod fixtures;
pub mod roots;
#[cfg_attr(not(test), expect(dead_code))]
mod tables;

#[cfg(test)]
mod fixtures_tests;
#[cfg(test)]
mod roots_tests;
#[cfg(test)]
mod tables_tests;

pub use fixtures::{declaration, traces};
#[cfg(test)]
pub(super) use fixtures_tests::recorded_family_blob;
