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
//! For a document whose path ends in `.md`, a comment stands on lines of its own. `document` drops
//! the lines of HTML comment blocks and each line outside a fenced block that holds comments and
//! nothing else, and the cuts and the keys evaluate the remaining text. Every other line outside a
//! fenced block that holds `<!--` refuses the document, and so does a line that holds the opening
//! tag of `<textarea>`, `<xmp>` or `<plaintext>`: `held::document_in` returns an error that names
//! the line, and `held` reports it for each row of the document.
//!
//! `source` preserves Markdown comments. A case that compares its result with a result of the judge
//! (`stated_effect`, `routed`, `cited_anchors`) passes that function the text from `source`. A case
//! that checks which anchors a page defines for a hand row or a link reads the text from `document`.
//! A comment on a heading's own line refuses its document, so the two texts give the same anchors
//! wherever `document` returns a text.
//!
//! The reader, the cuts and the text functions are `pub(crate)` so that other case modules read their
//! own tables through them.

#![cfg(target_os = "linux")]

mod controls;
mod controls_comments;
mod controls_texts;
mod cuts;
mod held;
mod read;
mod texts;
mod walking;

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use kestrike_tools::json::{self, Value};
use kestrike_tools::text::Text;

pub(crate) use cuts::{Cut, Region, Step};
pub(crate) use held::{document, held, source, without_comments};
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

/// `shown` keeps failure messages on one line. It returns `text` as a JSON string if it contains a
/// control character, U+2028 or U+2029; otherwise it returns `text` unchanged.
fn shown(text: &str) -> Cow<'_, str> {
    if text
        .chars()
        .any(|each| each.is_control() || matches!(each, '\u{2028}' | '\u{2029}'))
    {
        Cow::Owned(json::line(&Value::String(Text::from(text))))
    } else {
        Cow::Borrowed(text)
    }
}
