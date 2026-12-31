//! The tool `release-descriptor`: `write` writes the stored descriptor of one release of
//! default builds, its id, its target and its whole list, from one build record, the records of
//! one deployment that serves no customer and the files laid on its hosts. [`command`] holds
//! the words, the help and the order of the steps; [`bound`] reads what the build record binds;
//! [`site`] reads the deployment's records; [`select`] selects the list and states each
//! refusal; [`form`] writes the descriptor's text. The inspector's word
//! `kestrike-inspect formats release` reads the descriptor.
//!
//! Invariants owned by this tool:
//!
//! - EXACT-LIST: a descriptor lists exactly the target, each digest a roster host reports and
//!   each digest a roster host can start, one entry a digest with every ground.
//! - BOUND-THROUGH-THE-RECORD: each digest and its set come through the one build record: the
//!   record's output of that digest and the print the record binds to it, for the default
//!   owner the inspector's, named by both digests. No other source supplies a row.
//! - NO DESCRIPTOR FOR A PART: a required entry that is missing, a digest with no bound set
//!   and two sets of one digest each leave no file, and so does every other refusal. The
//!   descriptor's name stands only behind a whole write.
//! - NOTHING DEFAULTED: the id is the one a deployment record states, and where none states
//!   one no file is written. A member behind the target that no record states is written as
//!   having no source and no value.
//! - A FILE FOR A PERSON'S READ: the tool reads files and writes one file. It reaches no gate,
//!   controller, store or pipeline, and each descriptor carries the five sentences that say
//!   what it does not show.

pub const NAME: &str = "release-descriptor";

#[cfg(target_os = "linux")]
mod bound;
#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
mod form;
#[cfg(target_os = "linux")]
mod select;
#[cfg(target_os = "linux")]
mod site;

#[cfg(target_os = "linux")]
pub use command::{USAGE, answer, run};

/// `run` refuses the tool on a host other than Linux, where the build record's write, which
/// the descriptor is written by, is built.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"release-descriptor: error: the tool needs Linux\n");
    2
}
