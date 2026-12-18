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
//! tree and in no other. The rule gives the line only for a file whose text still reads
//! as the document the check loaded: a catalog that changed since the load is refused with no line
//! and is checked again, since no value of the text that took its place has been judged.
//!
//! The line is the cure only where it writes every value as the layout does. It keeps a number as
//! the file spells it, refuses a lone high surrogate or writes U+FFFD in the place of a lone low
//! one, and keeps the last of two
//! members of one name, so a text that holds one of those is refused for it, with no line: its
//! writer repairs the value first. Past [`MAX_REGISTRY_DEPTH`] levels of lists and maps, the depth
//! to which the check loads a catalog, a build of `jq` writes a marker in a value's place and
//! exits 0, so a text out of the form that nests deeper is refused for its depth, with no line.
//! A text out of the form whose form holds more bytes than the selector's reader takes of one
//! file is refused for that size, with no line: `check` would not read what the line writes.

use std::path::Path;

use super::check::at;
use super::input::read_raw_walked;
use super::registry::{MAX_REGISTRY_DEPTH, depth};
use super::{CATALOG, Error, READ_BYTES};
use crate::json::{self, Object, Value};
use crate::text::{Text, text, try_text};

/// The line that prints the catalog in its form. A writer sends its output to a separate new
/// file, never onto the line's own input, and moves that file into the catalog's place once `jq`
/// has exited 0. The line names its locale and takes no option that sorts keys: a record keeps
/// its members in the order it holds them. The rule's measure is the writing of
/// [`json::indented_in_order`], so the output of a `jq` that writes other bytes is refused at the
/// first line that differs.
pub(super) const REWRITE: &str =
    "LC_ALL=C jq --indent 2 -a '.records |= sort_by(.id)' verification/obligations.json";

/// The most code points that a refusal shows of a line, from the first one that differs, of a
/// record's id and of a member's name.
const SHOWN: usize = 48;

const NUMBER: &str = "a number, which `jq` 1.8.1 keeps as the file spells it where the layout \
                      writes its shortest spelling: the form holds texts, lists, maps, true, \
                      false and null";
const SURROGATE: &str = "a lone surrogate in a text or in a member's name: `jq` 1.8.1 refuses \
                         the file for a lone high surrogate that ends a text, and writes U+FFFD \
                         in the place of a lone low one";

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

/// The sentence of a fault whose own sentence finds no room: nine bytes, which a request may
/// still be granted where one of the sentence's length is refused.
const NO_MEMORY: &str = "no memory";

/// What stands outside the form in a text that holds every value as the line of [`REWRITE`]
/// writes it.
enum Outside<'a> {
    /// The record at this index, of the first id, stands behind the record of the second id,
    /// which sorts after the first. The refusal is written by [`Outside::refusal`] and so only
    /// where it is given: a text that a second reading refuses is refused in that reading's words.
    Order(usize, &'a Text, &'a Text),
    /// The refusal of the first line that differs from the layout's.
    Line(Text),
}

impl Outside<'_> {
    /// `refusal` shows an excerpt of each id, so its length does not grow with the ids', and the
    /// record's index, which tells two records apart whose ids begin alike.
    fn refusal(self) -> Text {
        match self {
            Self::Order(index, id, before) => text!(
                "the catalog's record ",
                index,
                ", ",
                shown(id.code_points()),
                ", stands behind ",
                shown(before.code_points()),
                ", whose id sorts after its own"
            ),
            Self::Line(found) => found,
        }
    }
}

/// `catalog_form` reads the catalog under the top with no change to its bytes, where the loaders
/// of [`Loaded`](super::check::Loaded) read `\r\n` and `\r` as `\n`, and judges those bytes against
/// the document the check loaded: a file that is not the layout of that document is refused, one
/// replaced since the load included. It reads through [`read_raw_walked`], which opens each
/// directory below the top with no link followed, as the load's reader does: a catalog that a
/// linked directory holds is refused for the link, a link made behind the load included, so the
/// rule judges no file that the load would not read. The refusal holds the line of [`REWRITE`]
/// only where the file's text still reads as that document, as a file with other line endings
/// does; a text that reads as another document, or as no JSON, is refused as a catalog that
/// changed since the load, with no line. A refusal that holds the line names the top, the tree
/// the line is run in.
///
/// # Errors
///
/// `catalog_form` returns the refusal or the fault of [`read_raw_walked`] for a catalog below a
/// linked directory or that is itself a link, whose open, status, read or close fails, or that is
/// no regular file of UTF-8 within the selector's bound, and the fault of [`judged`] for a layout
/// or a second reading that finds no room.
pub(super) fn catalog_form(loaded: &super::check::Loaded) -> Result<Vec<Text>, Error> {
    let text = read_raw_walked(loaded.top, &loaded.top.join(CATALOG))?;
    Ok(judged(&text, &loaded.catalog, Some(loaded.top))?
        .into_iter()
        .collect())
}

/// `form_problem`, compiled for the cases alone, reads `text` and gives the judgment of [`judged`]
/// for it and the document it holds, with no tree.
/// It returns `None` for a text that stands in the catalog's form, and otherwise the
/// first reason it does not, in this order: the text is no JSON or holds no list of records; a
/// record holds no text id to sort it by; a record, or a member outside the records, holds a
/// number or a lone surrogate; the text nests past [`MAX_REGISTRY_DEPTH`] levels of lists and
/// maps; an object repeats a member's name; a record stands behind a record whose id sorts after
/// its own; a line differs from the line the layout writes there. The last two hold the line of
/// `jq` that writes the catalog in its form, and the others hold no line, since the line would
/// change their value or leave it refused. `form_problem` knows no tree that holds `text`, so a
/// refusal that holds the line says that the line is run on the text that was judged. A refusal
/// shows at most 48 code points of a record's id, of a member's name and of a line, so its length
/// does not grow with the text's.
///
/// The line is given for a text of at most [`MAX_REGISTRY_DEPTH`] levels, the depth to which the
/// check loads a catalog: a build of `jq` writes a marker in the place of a value nested deeper
/// and exits 0. A text that is out of order or off the layout and nests deeper is refused for
/// its depth alone. A text in the form passes at every depth the reader takes.
///
/// The line is given for a catalog whose file in its form holds at most [`READ_BYTES`] bytes, the
/// most the selector's reader takes: a text that is out of order or off the layout and whose form
/// is larger is refused for that size, behind the depth and a repeated member.
///
/// The order is judged ahead of the layout: a text whose records stand in the order of their ids
/// equals the writing of its sorted document exactly when it equals the writing of the document
/// it holds. Records of one id stand in order either way round.
///
/// # Errors
///
/// `form_problem` returns [`Error::Fault`] where the document, its layout or its second reading
/// finds no room in memory. The fault's sentence names the bytes that found none; where the
/// sentence itself finds no room, the fault holds a shorter text or none.
#[cfg(test)]
pub(super) fn form_problem(text: &str) -> Result<Option<Text>, Error> {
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
/// The line is given only for a catalog whose form the selector's reader takes: one that holds
/// more than [`READ_BYTES`] bytes in its form is refused for its size, with no line.
/// `tree` is the top whose catalog `text` is, where the caller read it from one.
fn judged(text: &str, document: &Value, tree: Option<&Path>) -> Result<Option<Text>, Error> {
    judged_within(text, document, tree, READ_BYTES)
}

/// `judged_within` applies `bound` where [`judged`] applies [`READ_BYTES`], the most bytes of a
/// file that the selector's reader takes.
fn judged_within(
    text: &str,
    document: &Value,
    tree: Option<&Path>,
    bound: u64,
) -> Result<Option<Text>, Error> {
    let (Value::Object(members), Some(Value::Array(records))) =
        (document, at(document, &["records"]))
    else {
        return Ok(Some(Text::from("the catalog holds no list of records")));
    };
    if let Some(found) = unwritten(members, records) {
        return Ok(Some(found));
    }
    let found = match unordered(records) {
        Some((index, id, before)) => Outside::Order(index, id, before),
        None => {
            let layout = json::try_indented_in_order_by(document, 2).map_err(unfit)?;
            match differing_line(text, &layout) {
                Some(found) => Outside::Line(found),
                None => return Ok(None),
            }
        }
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
            shown(name.code_points()),
            " of one object; keep one of them by hand, since `jq` keeps the last and drops the \
             others"
        ),
        Ok(reread) if reread == *document => {
            if formed_within(document, bound) {
                cured(found.refusal(), tree)
            } else {
                text!(
                    "the catalog written in its form is too large: it holds more than ",
                    bound.to_string(),
                    " bytes, the most `check` reads of one file; bring it within that size by \
                     hand, since the line of `jq` would write a file that `check` refuses"
                )
            }
        }
        Ok(_) | Err(json::UniqueError::Syntax(_)) => Text::from(CHANGED),
    }))
}

fn unfit(unfit: json::Unfit) -> Error {
    no_room(unfit.bytes())
}

/// `formed_within` is whether the catalog's file in its form holds at most `bound` bytes: the
/// layout of `document` and its final line feed. The layout of a document holds as many bytes
/// with its records in the order of their ids as in the order it holds them, so the count is the
/// same behind a refusal of the order and behind one of the layout. `formed_within` counts as
/// [`json::indented_in_order`] writes, asks for no memory and stops at the first byte past
/// `bound`.
fn formed_within(document: &Value, bound: u64) -> bool {
    let mut left = bound;
    spend(&mut left, 1)
        .and_then(|()| written_within(document, 0, &mut left))
        .is_some()
}

/// `spend` takes `bytes` from `left`, or returns `None` where `left` holds fewer.
fn spend(left: &mut u64, bytes: u64) -> Option<()> {
    *left = left.checked_sub(bytes)?;
    Some(())
}

/// `written_within` takes from `left` the bytes that the layout writes for `value` whose line
/// stands `depth` levels deep, or returns `None` at the first byte that `left` does not hold. A
/// list or a map with an entry writes its brackets, each entry on a line of its own behind two
/// spaces a level, a comma between two entries and its closing bracket on a line of its own. A
/// number counts as past every bound: the form holds none, the rule refuses one ahead of the
/// measure, and the line is given for no text that holds one.
fn written_within(value: &Value, depth: u64, left: &mut u64) -> Option<()> {
    let entry = |at: usize, left: &mut u64| spend(left, u64::from(at > 0) + 1 + 2 * (depth + 1));
    match value {
        Value::Null | Value::Bool(true) => spend(left, 4),
        Value::Bool(false) => spend(left, 5),
        Value::Integer(_) | Value::Float(_) => None,
        Value::String(text) => quoted_within(text, left),
        Value::Array(items) => {
            spend(left, 2)?;
            for (at, item) in items.iter().enumerate() {
                entry(at, left)?;
                written_within(item, depth + 1, left)?;
            }
            spend(left, if items.is_empty() { 0 } else { 1 + 2 * depth })
        }
        Value::Object(members) => {
            spend(left, 2)?;
            for (at, (name, member)) in members.iter().enumerate() {
                entry(at, left)?;
                quoted_within(name, left)?;
                spend(left, 2)?;
                written_within(member, depth + 1, left)?;
            }
            spend(left, if members.is_empty() { 0 } else { 1 + 2 * depth })
        }
    }
}

/// `quoted_within` takes from `left` the bytes of `text` as the layout quotes it: its two quotes,
/// and between them two for a quote, a backslash and each control character that has a short
/// escape, one for each other code point from U+0020 to U+007E, and six for each escape of four
/// hexadecimal digits, of which a code point above U+FFFF takes two.
fn quoted_within(text: &Text, left: &mut u64) -> Option<()> {
    spend(left, 2)?;
    text.code_points().try_for_each(|code| {
        let bytes = match code {
            0x22 | 0x5c | 0x08 | 0x09 | 0x0a | 0x0c | 0x0d => 2,
            0x20..=0x7e => 1,
            ..0x1_0000 => 6,
            _ => 12,
        };
        spend(left, bytes)
    })
}

/// `no_room` is the fault of a judgment that finds no room for `bytes` more bytes. The fault's
/// sentence is built by requests that the allocator may refuse as well, and none of them can end
/// the process: where the sentence finds no room the fault says [`NO_MEMORY`], and where that
/// finds none it holds the empty text, which no request builds.
fn no_room(bytes: usize) -> Error {
    let sentence = try_text!(
        "the catalog's form is not judged: ",
        bytes,
        " more bytes do not fit in memory"
    );
    Error::Fault(
        sentence
            .or_else(|_| try_text!(NO_MEMORY))
            .unwrap_or_default(),
    )
}

/// `unwritten` names the first record with no text id, and then the first value the line of
/// [`REWRITE`] does not write as the layout does: in a record, or in a member beside the records.
/// `members` are the document's and `records` its list of records.
fn unwritten(members: &Object, records: &[Value]) -> Option<Text> {
    for (index, record) in records.iter().enumerate() {
        if text_id(record).is_none() {
            return Some(text!(
                "the catalog's record ",
                index,
                " holds no text id to sort it by"
            ));
        }
        if let Some(kind) = apart(record) {
            return Some(text!("the catalog's record ", index, " holds ", kind));
        }
    }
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

/// `text_id` is the id of `record` where the record holds a text as its id.
fn text_id(record: &Value) -> Option<&Text> {
    match at(record, &["id"]) {
        Some(Value::String(id)) => Some(id),
        _ => None,
    }
}

/// `unordered` finds the first record that stands behind a record whose id sorts after its own,
/// and returns its index, its id and the id before it. `records` hold text ids.
fn unordered(records: &[Value]) -> Option<(usize, &Text, &Text)> {
    records.windows(2).enumerate().find_map(|(index, pair)| {
        let (before, id) = (text_id(&pair[0])?, text_id(&pair[1])?);
        (before > id).then_some((index + 1, id, before))
    })
}

/// `differing_line` names the first line of `text` that is not the line of the form at its place,
/// with what each holds from the first code point that differs. The form is `layout`, the
/// writer's layout of the document, and one line feed behind its last line. The comparison reads
/// that line feed where it stands, so the layout is written once and no request grows it to hold
/// one byte more. A line counts with its line feed, and a text that ends before the other holds
/// an empty line there.
fn differing_line(text: &str, layout: &str) -> Option<Text> {
    let mut lines = text.split_inclusive('\n');
    let mut layouts = layout.split_inclusive('\n').peekable();
    let mut number = 1_usize;
    loop {
        let (held, written) = (lines.next(), layouts.next());
        // The layout ends with its last line and no line feed; the form writes one behind it.
        let last = written.is_some() && layouts.peek().is_none();
        let equal = match (held, written) {
            (None, None) => return None,
            (Some(held), Some(written)) if last => held.strip_suffix('\n') == Some(written),
            (held, written) => held == written,
        };
        if equal {
            number += 1;
            continue;
        }
        let held = held.unwrap_or_default();
        let written = || {
            written
                .unwrap_or_default()
                .chars()
                .chain(last.then_some('\n'))
        };
        let same = held
            .chars()
            .zip(written())
            .take_while(|(held, written)| held == written)
            .count();
        let rest = |line: &mut dyn Iterator<Item = char>| shown(line.skip(same).map(u32::from));
        return Some(text!(
            "the catalog's line ",
            number,
            " holds ",
            rest(&mut held.chars()),
            " where its layout writes ",
            rest(&mut written()),
            ", from character ",
            same + 1
        ));
    }
}

/// `shown` writes, as [`Text::repr`] does, the first [`SHOWN`] of `codes`, the code points of a
/// text, and three dots behind a text it cut.
fn shown(mut codes: impl Iterator<Item = u32>) -> String {
    let kept = Text::from_code_points(codes.by_ref().take(SHOWN))
        .expect("each code point of a text is at most U+10FFFF");
    let mut out = kept.repr();
    if codes.next().is_some() {
        out.push_str("...");
    }
    out
}

/// `cured` puts the form's rule and the line that restores it behind `found`, then the instruction
/// of [`CLEAN_HOME`], and then where the line is run: in `tree`, the top whose catalog the check
/// read, or on the text that was judged where the caller named no tree. The line names the
/// catalog by a path relative to the directory it runs in, so in another tree it reads that
/// tree's catalog, which no check has judged.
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
            ": run the line there and in no other tree, and where your own tree is another one, \
             run `check` in it first"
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
