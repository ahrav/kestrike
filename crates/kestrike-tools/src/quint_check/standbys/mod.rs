//! The `standbys` tables define 27 prefix roots. `projection_cases` expands those roots into 122 cases.
//! `roots` supplies operation builders and recipe fragments for the standbys family, and `tables`
//! uses those builders and fragments.

mod cases;
mod family;
mod fixtures;
pub(super) mod reduce;
pub mod roots;
mod tables;

#[cfg(test)]
mod fixtures_tests;
#[cfg(test)]
mod reduce_tests;
#[cfg(test)]
mod roots_tests;
#[cfg(test)]
mod standbys_tests;
#[cfg(test)]
mod tables_tests;

pub(super) use family::FAMILY;
pub use fixtures::{declaration, traces};
#[cfg(test)]
pub(super) use fixtures_tests::recorded_family_blob;
