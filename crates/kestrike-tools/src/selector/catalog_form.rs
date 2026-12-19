//! The form of the obligation catalog's file. The catalog's text is what
//! [`json::indented_in_order`] writes for the document, with the records in the byte order of their
//! ids, and one line feed behind it: two spaces a level, each member and each item on a line of its
//! own, a document's and a record's members in the order the text holds them, and every code point
//! above U+007E as an escape. In that form a record stands at the place its id gives it and reads
//! as the lines of its own members, so two changes meet in the file only where they add at one
//! place of the order or change the same lines of one record.
//!
//! [`form_problem`] judges a text against the form, and [`catalog_form`] is the rule of `check`
//! that gives that judgment of the catalog under a checkout's top, on the file's bytes and the
//! document the check loaded. A text out of order or off the layout is refused at the first record
//! that stands behind a record of a larger id, or at the first line that differs from the writing,
//! and that refusal holds [`REWRITE`], the line that writes the file in its form, so its reader
//! needs no other text to cure it. `jq` reads a file `.jq` of its user's home directory ahead of
//! the line's program, where a definition of `sort_by/1` replaces the built-in while `jq` exits 0,
//! so a refusal that holds the line also says to run it with `HOME` set, for that one call, to a
//! directory that holds no `.jq`, and otherwise not to run it. The line names the catalog by a
//! path relative to the directory
//! it runs in, so the rule's refusal names the top whose catalog it read: the line is run in that
//! tree and in no other, on its catalog as the check read it, and where that tree is gone or is
//! not the reader's own tree, or its catalog has changed since, `check` runs first in the
//! reader's own tree. The rule gives the line only for a file whose text still reads
//! as the document the check loaded: a catalog that changed since the load is refused with no line
//! and is checked again, since no value of the text that took its place has been judged.
//!
//! The line is the cure only where it writes every value as the layout does. It keeps a number as
//! the file spells it, writes a lone surrogate as another character and keeps the last of two
//! members of one name, so a text that holds one of those is refused for it, with no line: its
//! writer repairs the value first. Past [`MAX_REGISTRY_DEPTH`] levels of lists and maps, the depth
//! to which the check loads a catalog, a build of `jq` writes a marker in a value's place and
//! exits 0, so a text out of the form that nests deeper is refused for its depth, with no line.

use std::path::Path;

use super::check::{at, fault};
use super::registry::{MAX_REGISTRY_DEPTH, depth};
use super::{CATALOG, Error};
use crate::json::{self, Value};
use crate::text::{Text, text};

/// The line that prints the catalog in its form. A writer sends its output to a separate new
/// file, never onto the line's own input, and moves that file into the catalog's place once `jq`
/// has exited 0. The line names its locale and takes no option that sorts keys: a record keeps
/// its members in the order it holds them. The rule's measure is the writing of
/// [`json::indented_in_order`], so the output of a `jq` that writes other bytes is refused at the
/// first line that differs.
pub(super) const REWRITE: &str =
    "LC_ALL=C jq --indent 2 -a '.records |= sort_by(.id)' verification/obligations.json";

/// The most code points of a line that a refusal shows from the first one that differs.
const SHOWN: usize = 48;

const NUMBER: &str = "a number, which `jq` keeps as the file spells it where the layout writes its \
                      shortest spelling: the form holds texts, lists, maps, true, false and null";
const SURROGATE: &str =
    "a lone surrogate in a text or in a member's name, which `jq` writes as another character";

/// The refusal of a text that is not the text the judged document was read from: the catalog
/// changed behind the check's load. It holds no line of [`REWRITE`], since no value of that text
/// has been judged against what the line writes.
const CHANGED: &str = "the catalog changed since `check` loaded it; run `check` again";

/// The instruction that every refusal holds beside the line of [`REWRITE`]. `jq` reads a file
/// `.jq` of its user's home directory ahead of the line's program: a definition of `sort_by/1`
/// there replaces the built-in while `jq` exits 0, and the line can then drop a record. The
/// instruction sets `HOME` for the one call and asks for no change to a file of that home.
const CLEAN_HOME: &str = "run this command with `HOME` set for this invocation to a directory \
                          containing no `.jq`; if you cannot ensure that, do not run it or \
                          install its output";

/// `catalog_form` reads the catalog under the top with no change to its bytes, where the loaders
/// of [`Loaded`](super::check::Loaded) read `\r\n` and `\r` as `\n`, and judges those bytes against
/// the document the check loaded: a file that is not the layout of that document is refused, one
/// replaced since the load included. The refusal holds the line of [`REWRITE`] only where the
/// file's text still reads as that document, as a file with other line endings does; a text that
/// reads as another document, or as no JSON, is refused as a catalog that changed since the load,
/// with no line. A refusal that holds the line names the top: the line is run in that tree and in
/// no other, on its catalog as the check read it, and where that tree is gone or is not the
/// reader's own tree, or its catalog has changed since, `check` runs first in the reader's own
/// tree.
///
/// # Errors
///
/// `catalog_form` returns the fault of [`read`](super::check::read) for a catalog whose open,
/// status or read fails, or that is no regular file of UTF-8 within the selector's bound, and the
/// fault of [`form_problem`] for a layout that finds no room.
pub(super) fn catalog_form(loaded: &super::check::Loaded) -> Result<Vec<Text>, Error> {
    let text = super::check::read(&loaded.top.join(CATALOG))?;
    Ok(judged(&text, &loaded.catalog, Some(loaded.top))?
        .into_iter()
        .collect())
}

/// `form_problem` returns `None` for a text that stands in the catalog's form, and otherwise the
/// first reason it does not, in this order: the text is no JSON or holds no list of records; a
/// record holds no text id to sort it by; a record, or a member outside the records, holds a
/// number or a lone surrogate; the text nests past [`MAX_REGISTRY_DEPTH`] levels of lists and
/// maps; an object repeats a member's name; a record stands behind a record whose id sorts after
/// its own; a line differs from the line the layout writes there. The last two hold the line of
/// `jq` that writes the catalog in its form, and the others hold no line, since the line would
/// change their value or leave it refused. `form_problem` knows no tree that holds `text`, so a
/// refusal that holds the line says that the line is run on the text that was judged.
///
/// The line is given for a text of at most [`MAX_REGISTRY_DEPTH`] levels, the depth to which the
/// check loads a catalog: a build of `jq` writes a marker in the place of a value nested deeper
/// and exits 0. A text that is out of order or off the layout and nests deeper is refused for
/// its depth alone. A text in the form passes at every depth the reader takes.
///
/// The order is judged ahead of the layout: a text whose records stand in the order of their ids
/// equals the writing of its sorted document exactly when it equals the writing of the document
/// it holds. Records of one id stand in order either way round.
///
/// # Errors
///
/// `form_problem` returns [`Error::Fault`] where the document, its layout or its second reading
/// finds no room in memory.
pub fn form_problem(text: &str) -> Result<Option<Text>, Error> {
    match json::try_parse(text).map_err(unfit)? {
        Ok(document) => judged(text, &document, None),
        Err(error) => Ok(Some(text!(
            "the catalog is no JSON at byte ",
            error.offset(),
            ": ",
            error.reason()
        ))),
    }
}

/// `judged` is the judgment of [`form_problem`] for `text` and `document`: the document read from
/// `text`, or the one the check loaded before the rule read `text`. The values that the line of
/// [`REWRITE`] does not keep are judged in `document`, so a refusal of the order or the layout
/// holds the line only where `text` nests at most [`MAX_REGISTRY_DEPTH`] levels and a second
/// reading of `text` gives `document`, members in their order. Where it gives another document
/// or no JSON, `text` is not the text `document` was read from, and the refusal is [`CHANGED`].
/// `tree` is the top whose catalog `text` is, where the caller read it from one.
fn judged(text: &str, document: &Value, tree: Option<&Path>) -> Result<Option<Text>, Error> {
    let Some(Value::Array(records)) = at(document, &["records"]) else {
        return Ok(Some(Text::from("the catalog holds no list of records")));
    };
    if let Some(found) = unwritten(document, records) {
        return Ok(Some(found));
    }
    let found = match unordered(records) {
        Some(found) => Some(found),
        None => {
            let mut layout = json::try_indented_in_order_by(document, 2).map_err(unfit)?;
            layout
                .try_reserve(1)
                .map_err(|error| fault(format!("the catalog's layout: {error}")))?;
            layout.push('\n');
            differing_line(text, &layout)
        }
    };
    let Some(found) = found else {
        return Ok(None);
    };
    if depth(text) > MAX_REGISTRY_DEPTH {
        return Ok(Some(text!(
            "the catalog nests past ",
            MAX_REGISTRY_DEPTH,
            " levels of lists and maps, the depth `check` loads; bring it within that depth by \
             hand, since a build of `jq` writes a marker in the place of a deeper value"
        )));
    }
    // A text in the form repeats no member, since the layout writes each member once. A text
    // outside it is read once more: a repeated member is refused for itself, and the line's cure
    // is given for the judged document alone.
    Ok(Some(match json::try_parse_unique(text).map_err(unfit)? {
        Err(json::UniqueError::Repeated(name, _)) => text!(
            "the catalog repeats the member ",
            name.repr(),
            " of one object; keep one of them by hand, since `jq` keeps the last and drops the \
             others"
        ),
        Ok(reread) if reread == *document => cured(found, tree),
        Ok(_) | Err(json::UniqueError::Syntax(_)) => Text::from(CHANGED),
    }))
}

fn unfit(unfit: json::Unfit) -> Error {
    fault(format!("the catalog's form is not judged: {unfit}"))
}

/// `unwritten` names the first record with no text id, and then the first value the line of
/// [`REWRITE`] does not write as the layout does: in a record, or in a member beside the records.
fn unwritten(document: &Value, records: &[Value]) -> Option<Text> {
    for (index, record) in records.iter().enumerate() {
        let Some(Value::String(_)) = at(record, &["id"]) else {
            return Some(text!(
                "the catalog's record ",
                index,
                " holds no text id to sort it by"
            ));
        };
        if let Some(kind) = apart(record) {
            return Some(text!("the catalog's record ", index, " holds ", kind));
        }
    }
    let Value::Object(members) = document else {
        return None;
    };
    members
        .iter()
        .filter(|(name, _)| *name != "records")
        .find_map(|(name, member)| lone(name).or_else(|| apart(member)))
        .map(|kind| text!("the catalog holds, beside its records, ", kind))
}

/// `apart` is the kind of the first value under `value`, in document order, that the line and the
/// layout can write apart.
fn apart(value: &Value) -> Option<&'static str> {
    match value {
        Value::Integer(_) | Value::Float(_) => Some(NUMBER),
        Value::String(text) => lone(text),
        Value::Array(items) => items.iter().find_map(apart),
        Value::Object(members) => members
            .iter()
            .find_map(|(name, member)| lone(name).or_else(|| apart(member))),
        Value::Bool(_) | Value::Null => None,
    }
}

fn lone(text: &Text) -> Option<&'static str> {
    text.to_str().is_none().then_some(SURROGATE)
}

/// `unordered` names the first record that stands behind a record whose id sorts after its own.
/// `records` hold text ids.
fn unordered(records: &[Value]) -> Option<Text> {
    let ids = records
        .iter()
        .filter_map(|record| match at(record, &["id"]) {
            Some(Value::String(id)) => Some(id),
            _ => None,
        });
    ids.clone().zip(ids.skip(1)).find_map(|(before, id)| {
        (before > id).then(|| {
            text!(
                "the catalog's record ",
                id.repr(),
                " stands behind ",
                before.repr(),
                ", whose id sorts after its own"
            )
        })
    })
}

/// `differing_line` names the first line of `text` that is not the line of `layout` at its place,
/// with what each holds from the first code point that differs. A line counts with its line feed,
/// and a text that ends before the other holds an empty line there.
fn differing_line(text: &str, layout: &str) -> Option<Text> {
    let mut held = text.split_inclusive('\n');
    let mut written = layout.split_inclusive('\n');
    let mut number = 1_usize;
    loop {
        let (held, written) = match (held.next(), written.next()) {
            (None, None) => return None,
            (held, written) if held == written => {
                number += 1;
                continue;
            }
            (held, written) => (held.unwrap_or_default(), written.unwrap_or_default()),
        };
        let same = held
            .chars()
            .zip(written.chars())
            .take_while(|(held, written)| held == written)
            .count();
        return Some(text!(
            "the catalog's line ",
            number,
            " holds ",
            shown(held, same),
            " where its layout writes ",
            shown(written, same),
            ", from character ",
            same + 1
        ));
    }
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

/// `cured` puts the form's rule and the line that restores it behind `found`, then the instruction
/// of [`CLEAN_HOME`], and then where the line is run: in `tree`, the top whose catalog the check
/// read, and in no other, on that catalog as the check read it, or on the text that was judged
/// where the caller named no tree. The line names the catalog by a path relative to the directory
/// it runs in, so in another tree it reads that tree's catalog, which no check has judged, and
/// in `tree` it reads whatever catalog stands there when it runs. Where `tree` is gone or is not
/// the reader's own tree, or its catalog has changed since the check read it, the refusal has
/// `check` run first in the reader's own tree.
fn cured(found: Text, tree: Option<&Path>) -> Text {
    let cured = text!(
        found,
        "; ",
        CATALOG,
        " holds its records in the order of their ids, each member and each item on a line of \
         its own: write the output of `",
        REWRITE,
        "` to a separate new file, never onto its own input and with no option that sorts keys, \
         and move that file into the catalog's place once `jq` has exited 0; ",
        CLEAN_HOME
    );
    match tree {
        Some(tree) => text!(
            cured,
            "; this check read the tree ",
            tree,
            ": run the line in that tree and in no other, on its catalog as this check read it; \
             where that tree is gone or is not your own tree, or its catalog has changed since, \
             run `check` in your own tree first"
        ),
        None => text!(
            cured,
            "; run the line on the text that was judged and on no other"
        ),
    }
}

#[cfg(test)]
#[path = "catalog_form_tests.rs"]
mod tests;
