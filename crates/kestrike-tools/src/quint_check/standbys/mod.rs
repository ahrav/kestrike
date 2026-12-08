//! `roots` supplies operation builders and recipe fragments for the standbys family, and `tables`
//! uses those builders and fragments.

mod cases;
pub(super) mod family;
pub(super) mod reduce;
pub mod roots;
mod tables;

#[cfg(test)]
mod roots_tests;
#[cfg(test)]
mod standbys_tests;
#[cfg(test)]
mod tables_tests;

pub(super) use family::FAMILY;
