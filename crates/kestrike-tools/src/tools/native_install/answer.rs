//! `answer METADATA ARGUMENT [ARGUMENT ...]` starts `pkg-config` with the ARGUMENTs, restricted to
//! the metadata directories METADATA names and under the tool's `PATH` alone of its variables, and
//! prints the words of its answer, one a line. The
//! word answers a query of the reader's list alone and an answer inside the reader's closed form
//! alone; for every other it prints nothing on standard output and one refusal line that names
//! the query and the row of the form, at exit 1. A query that answers by its exit status alone
//! prints no line at exit 0.
//!
//! The reader is the module `reader` beside this one: the
//! list of the queries, the table of an answer's closed form, the check and the start of
//! `pkg-config` stand in that one file. The build script of `spdk-sys` includes the same file
//! by its path,
//! so `crates/spdk-sys/native/install.sh record`, `crates/spdk-sys/regenerate.sh` and
//! `scripts/rust-lane.sh`, which start this
//! word, take an answer's words by the rule the build takes them by, and a script splits no
//! answer itself: a word holds no white space, so each line of the word's output is one word.

use std::ffi::{OsStr, OsString};

use super::reader;
use crate::tools::json_field::document::Stop;

/// `words` returns the lines of the word: each word of the answer that `pkg-config` gives the
/// query `query` over `metadata`, ended by a line feed.
///
/// # Errors
///
/// `words` refuses a `query` that is none of the reader's, and an answer that the reader's
/// check refuses, each with the reader's line.
pub fn words(metadata: &OsStr, query: &[OsString]) -> Result<String, Stop> {
    let listed = reader::listed(query).map_err(Stop::refused)?;
    let [answer] = reader::asked(metadata, &[*listed]);
    let words = answer.map_err(Stop::refused)?;
    Ok(words.iter().map(|word| format!("{word}\n")).collect())
}

#[cfg(test)]
#[path = "answer_tests.rs"]
mod tests;
