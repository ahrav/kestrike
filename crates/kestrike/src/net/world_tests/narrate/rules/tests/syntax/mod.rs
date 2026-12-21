//! The rule-catalog scan over Rust syntax trees: `index` records each
//! source file's rule events, `modules` labels each file with its module,
//! and `resolve` attributes rules across files.
//!
//! The rule scan keeps each recorded event's source location for diagnostics.

mod config;
mod facts;
mod index;
mod modules;
mod resolve;
mod sources;

use facts::*;
pub(super) use resolve::{Corpus, Report};
pub(super) use sources::{read, read_within};
