//! `roots` supplies operation builders and recipe fragments for the standbys family, and `tables`
//! uses those builders and fragments.

pub mod roots;
#[cfg_attr(not(test), expect(dead_code))]
mod tables;

#[cfg(test)]
mod roots_tests;
#[cfg(test)]
mod tables_tests;
