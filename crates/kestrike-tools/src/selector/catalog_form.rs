//! The form of the obligation catalog's file. The catalog's text is what
//! [`json::indented_in_order`] writes for the document, with the records in the byte order of their
//! ids, and one line feed behind it: two spaces a level, each member and each item on a line of its
//! own, a record's members in the order the record holds them, and every code point above U+007E as
//! an escape. One order and one layout give a text exactly one way to hold a set of records, so two
//! changes that add records elsewhere in the order merge without a conflict, and a record's change
//! reads as the lines of that record.
//!
//! [`form_problem`] judges a text against that form and names the first record that stands behind a
//! record of a larger id, or the first line that differs from the writing. [`catalog_form`] is the
//! rule of `check` that reads the catalog under a checkout's top byte for byte and gives that
//! judgment. A refusal of the form ends in [`REWRITE`], the line that writes the file in its form,
//! so its reader needs no other text to cure it.

use super::check::{Loaded, read};
use super::{CATALOG, Error};
use crate::json::{self, Value};
use crate::text::{Text, text};

/// The line that prints the catalog in its form. A writer sends its output to a new file and moves
/// that file into the catalog's place. The rule compares the catalog with the writing of
/// [`json::indented_in_order`] and not with this line's output, so a `jq` that writes other bytes
/// is refused at the first line that differs.
pub(super) const REWRITE: &str =
    "jq --indent 2 -a '.records |= sort_by(.id)' verification/obligations.json";

/// The most code points of a line that a refusal shows from the first one that differs.
const SHOWN: usize = 48;

/// `catalog_form` reads the catalog under the top with no change to its bytes, where the loaders
/// of [`Loaded`] read `\r\n` and `\r` as `\n`, and returns the problem of [`form_problem`].
///
/// # Errors
///
/// `catalog_form` returns the fault of [`read`] for a catalog that is no regular file of UTF-8
/// within the selector's bound.
pub(super) fn catalog_form(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let text = read(&loaded.top.join(CATALOG))?;
    Ok(form_problem(&text).into_iter().collect())
}

/// `form_problem` returns `None` for a text that stands in the catalog's form, and otherwise the
/// first reason it does not: the text is no JSON or holds no list of records, a record holds no
/// text id to sort it by, a record stands behind a record whose id sorts after its own, or a line
/// differs from the line the layout writes there. The last two end in the cure of [`REWRITE`].
///
/// The order is judged first: a text whose records stand in the order of their ids equals the
/// writing of its sorted document exactly when it equals the writing of the document it holds.
/// Records of one id stand in order either way round.
pub(super) fn form_problem(text: &str) -> Option<Text> {
    let document = match json::parse(text) {
        Ok(document) => document,
        Err(error) => {
            return Some(text!(
                "the catalog is no JSON at byte ",
                error.offset(),
                ": ",
                error.reason()
            ));
        }
    };
    let Value::Object(members) = &document else {
        return Some(Text::from("the catalog holds no list of records"));
    };
    let Some(Value::Array(records)) = members.get("records") else {
        return Some(Text::from("the catalog holds no list of records"));
    };
    let mut before: Option<&Text> = None;
    for (index, record) in records.iter().enumerate() {
        let Value::Object(record) = record else {
            return Some(unsortable(index));
        };
        let Some(Value::String(id)) = record.get("id") else {
            return Some(unsortable(index));
        };
        if let Some(before) = before.filter(|before| *before > id) {
            return Some(cured(text!(
                "the catalog's record ",
                id.repr(),
                " stands behind ",
                before.repr(),
                ", whose id sorts after its own"
            )));
        }
        before = Some(id);
    }
    let mut layout = json::indented_in_order(&document);
    layout.push('\n');
    let mut held = text.split_inclusive('\n');
    let mut written = layout.split_inclusive('\n');
    let mut number = 0_usize;
    loop {
        number += 1;
        let (held, written) = match (held.next(), written.next()) {
            (None, None) => return None,
            (held, written) if held == written => continue,
            (held, written) => (held.unwrap_or_default(), written.unwrap_or_default()),
        };
        let same = held
            .chars()
            .zip(written.chars())
            .take_while(|(held, written)| held == written)
            .count();
        return Some(cured(text!(
            "the catalog's line ",
            number,
            " holds ",
            shown(held, same),
            " where its layout writes ",
            shown(written, same),
            ", from character ",
            same + 1
        )));
    }
}

fn unsortable(index: usize) -> Text {
    text!(
        "the catalog's record ",
        index,
        " holds no text id to sort it by"
    )
}

/// `shown` writes, as [`Text::repr`] does, at most [`SHOWN`] code points of `line` behind its
/// first `skipped`, and three dots behind a text it cut.
fn shown(line: &str, skipped: usize) -> String {
    let mut rest = line.chars().skip(skipped);
    let kept: String = rest.by_ref().take(SHOWN).collect();
    let mut out = Text::from(kept).repr();
    if rest.next().is_some() {
        out.push_str("...");
    }
    out
}

/// `cured` puts the form's rule and the line that restores it behind `found`.
fn cured(found: Text) -> Text {
    text!(
        found,
        "; ",
        CATALOG,
        " holds its records in the order of their ids, each member and each item on a line of \
         its own: write the output of `",
        REWRITE,
        "` to a new file and move that file into its place"
    )
}

#[cfg(test)]
#[path = "catalog_form_tests.rs"]
mod tests;
