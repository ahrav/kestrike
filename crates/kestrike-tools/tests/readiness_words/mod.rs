//! Word tables store a case's expectations for a committed document as JSON rows under `tables/`.
//!
//! A table is `tables/<name>.json`, an object `{"rows": [...]}`. A word row names a `document` by its
//! path from the tree's top, a `region` as a list of cuts, and keys that the region must meet; an
//! entries row applies its region and its `in` marks to each element of a list and holds the `id`s of
//! the elements that meet every mark; a hand row holds `words` that a hand-written case reads. The
//! walking cases read every table in name order and print one line for each failure, naming the
//! table, the row's index, its case, the document, the cut or key and the word.
//!
//! The reader, the cuts and the text functions are `pub(crate)` so that other case modules read their
//! own tables through them.

#![cfg(target_os = "linux")]

mod controls;
mod controls_texts;
mod cuts;
mod held;
mod read;
mod texts;
mod walking;

use std::path::{Path, PathBuf};

pub(crate) use cuts::{Cut, Region, Step, cut};
pub(crate) use held::{document, held};
pub(crate) use read::{Row, Table, hand, hand_rows, table};
pub(crate) use texts::{links, passages, sentences, table_lines};

pub(crate) fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const TABLES: &str = "crates/kestrike-tools/tests/readiness_words/tables";
