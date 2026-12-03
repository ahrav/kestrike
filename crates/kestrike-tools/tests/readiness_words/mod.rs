//! Word tables store a case's expectations for a committed document as JSON rows under `tables/`.
//!
//! A table is `tables/<name>.json`, an object `{"rows": [...]}`. A word row names a `document` by its
//! path from the tree's top, a `region` as a list of cuts, and keys that the region must meet; an
//! entries row applies its region and its `in` marks to each element of a list and holds the `id`s of
//! the elements that meet every mark; a hand row holds `words` that a hand-written case reads. The
//! walking cases read every table in name order and print one line for each failure; a row's failure
//! against its document names the table, the row's index, its case, the document, the cut or key and
//! the word.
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

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use kestrike_tools::json::Value;

pub(crate) use cuts::{Cut, Region, Step};
pub(crate) use held::{document, held};
pub(crate) use read::{Row, Table, hand, hand_rows, table};
pub(crate) use texts::{links, passages, sentences, table_lines};

pub(crate) fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `cut` reads `cuts`, a JSON list of cut objects in the form of a row's `region`, and applies them
/// in order to the whole of `text`.
///
/// # Errors
///
/// `cut` returns the reader's refusal of an unknown cut, and otherwise the first failure of a cut as
/// `{cut}: {reason}`, for example `cut after "x": the mark is absent`.
pub(crate) fn cut(text: &str, cuts: &Value) -> Result<Region, String> {
    cuts::cut_all(text, &read::cuts(cuts)?)
}

fn tables() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/readiness_words/tables")
}

/// `shown` keeps each failure line on one line: it returns `text` unchanged, or quoted with Rust's
/// escapes where `text` holds a control character, U+2028 or U+2029.
fn shown(text: &str) -> Cow<'_, str> {
    if text
        .chars()
        .any(|each| each.is_control() || matches!(each, '\u{2028}' | '\u{2029}'))
    {
        Cow::Owned(format!("{text:?}"))
    } else {
        Cow::Borrowed(text)
    }
}
