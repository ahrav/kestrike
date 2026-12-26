//! `answer METADATA ARGUMENT [ARGUMENT ...]` starts `pkg-config` with the ARGUMENTs, restricted to
//! the metadata directories METADATA names, and prints the words of its answer, one a line. The
//! word answers a query of the reader's list alone and an answer inside the reader's closed form
//! alone; for every other it prints nothing on standard output and one refusal line that names
//! the query and the row of the form, at exit 1. A query that answers by its exit status alone
//! prints no line at exit 0.
//!
//! The reader is `crates/spdk-sys/native/answer.rs`, which this module includes by its path: the
//! list of the queries, the table of an answer's closed form, the check and the start of
//! `pkg-config` stand in that one file. The build script of `spdk-sys` includes the same file,
//! so `crates/spdk-sys/native/install.sh record` and `scripts/rust-lane.sh`, which start this
//! word, take an answer's words by the rule the build takes them by, and a script splits no
//! answer itself: a word holds no white space, so each line of the word's output is one word.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use crate::tools::json_field::document::Stop;

#[path = "../../../../spdk-sys/native/answer.rs"]
mod reader;

/// `words` returns the lines of the word: each word of the answer that `pkg-config` gives the
/// query `query` over `metadata`, ended by a line feed.
///
/// # Errors
///
/// `words` refuses a `query` that is none of the reader's, and an answer that the reader's
/// check refuses, with the reader's line.
pub fn words(metadata: &OsStr, query: &[OsString]) -> Result<String, Stop> {
    let Some(listed) = reader::listed(query) else {
        let shown: Vec<String> = query
            .iter()
            .map(|word| Path::new(word).display().to_string())
            .collect();
        return Err(Stop::refused(format!(
            "pkg-config {} is no query of the reader (row A1 of {})",
            shown.join(" "),
            reader::TABLE
        )));
    };
    let [answer] = reader::asked(metadata, &[*listed]);
    let words = answer.map_err(Stop::refused)?;
    Ok(words.iter().map(|word| format!("{word}\n")).collect())
}
