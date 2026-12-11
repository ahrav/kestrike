//! The rule scan keeps each recorded event's source location for diagnostics.

mod config;
mod facts;
mod index;
mod modules;
mod resolve;
mod sources;

use facts::*;
pub(super) use resolve::{Corpus, Report};
pub(super) use sources::read;
