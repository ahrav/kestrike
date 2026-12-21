//! The `frozen_paths` list of a verification ledger's project file, read with the chaos
//! contract's list reader [`yaml_list`]. That reader opens the list at a line that holds the key
//! and nothing behind it and takes an item as written, where a YAML reader also opens it at a key
//! with a comment behind it and reads a quoted item without its quotes, and takes a dash line of
//! any indentation as an item, where a YAML reader folds one that stands deeper than the item
//! above into that item's text. [`frozen_paths`]
//! therefore takes an opening line with nothing behind the key and items that are paths of a
//! closed set of characters alone, each at the first item's indentation, and refuses every other
//! form and a list that reads empty, so
//! that no comparison runs over a list one of the readers would not give. The chaos contract's
//! reader takes each character of [`spaced`] as a blank ahead of an item's dash, behind it and
//! at an item's end, where a YAML reader takes a space alone as indentation and reads another
//! such character as a part of a text, so a line of the list holds no such character but a
//! space; and that reader gives an item that is a dash alone as the path `-`, where a YAML
//! reader reads a list inside the list, so no item is one. A top-level line is
//! taken as a plain key with its colon and in no other form, so that no line spells the list's
//! key a second time to one reader alone. The same set of
//! characters keeps an item from being a pattern to Git. The chaos contract's reader parts the
//! file's lines with [`Text::splitlines`], which ends a line at each code point of
//! [`is_line_break`], where YAML 1.2 (its specification, section 5.4) ends one at a line feed
//! and a carriage return alone, so the file holds no other line break: behind one a part of a
//! YAML line is a line of its own to that reader, a key that ends the list among them.

use super::fault::Fault;
use super::pointer_ledgers::Ledger;
use super::pointer_sides::{Side, plain};
use crate::chaos_contract::yaml_list;
use crate::json::Text;
use crate::text::{is_line_break, is_space};

/// The name of a verification ledger's project file, which stands beside the ledger.
const PROJECT: &str = "project.yaml";
const KEY: &str = "frozen_paths";
/// The most items a list holds and the most bytes an item holds: together they bound the
/// command line of the comparison that names each path.
const MOST: (usize, usize) = (512, 1024);

/// `pathspec` is the path a list item names: the item without the one `/` behind a directory.
pub(super) fn pathspec(item: &str) -> &str {
    item.strip_suffix('/').unwrap_or(item)
}

/// `plain_item` holds for a list item both readers give alike: its [`pathspec`] is a [`plain`]
/// path of ASCII letters, digits, `.`, `_`, `-`, `+`, `@` and `/`.
fn plain_item(item: &str) -> bool {
    let path = pathspec(item);
    let lettered = |c: char| c.is_ascii_alphanumeric() || "._-+@/".contains(c);
    plain(path) && path.len() <= MOST.1 && path.chars().all(lettered)
}

/// `spaced` holds for a character that one of the list's readers takes as white space.
fn spaced(c: char) -> bool {
    c.is_whitespace() || is_space(u32::from(c))
}

/// `plain_key` holds for a top-level line that opens with a key both readers read as it is
/// written, with its colon directly behind it: a word of ASCII letters, digits, `_`, `-` and
/// `.` that opens with none of the last two, a text in single quotes, or a text in double
/// quotes with no backslash.
fn plain_key(line: &str) -> bool {
    let worded = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
    let behind = match line.chars().next() {
        Some(quote @ ('\'' | '"')) => {
            let closed = line[1..].find(quote);
            let read = closed.map(|at| (&line[1..=at], &line[at + 2..]));
            let escaped = |key: &str| quote == '"' && key.contains('\\');
            read.filter(|(key, _)| !escaped(key)).map(|read| read.1)
        }
        Some(first) if first.is_ascii_alphanumeric() || first == '_' => {
            Some(line.trim_start_matches(worded))
        }
        _ => None,
    };
    behind.is_some_and(|behind| behind.starts_with(':'))
}

/// `frozen_paths` reads the list of the project file `text`, each item as it is written, so
/// that an entry for a file and an entry for a directory of the same name are two entries.
///
/// # Errors
///
/// `frozen_paths` says why the list is none both readers give alike: the file holds a line
/// break of [`is_line_break`] other than a line feed and a carriage return, which the sentence
/// names by its code point, a line opens with white
/// space other than a space, a line that is white space throughout among them, where it holds
/// such a character, a top-level line holds a double-quoted key with a backslash, a
/// top-level line that does not name the key is no [`plain_key`], no
/// top-level line or several name the key, that line is not the
/// key alone with nothing but spaces behind it, the list holds a line that is no item, a line of the list, a blank line and a
/// comment among them, holds white space other than a space, an item stands at another
/// indentation than the list's first, an item is a dash alone or no [`plain_item`], or the list
/// reads empty or past the most items.
///
/// Beside these it still takes, where a YAML reader gives none: an item that
/// opens with `@`, which YAML keeps for itself and the chaos contract's reader gives as a
/// path.
pub(super) fn frozen_paths(text: &str) -> Result<Vec<String>, String> {
    // Every check below reads the file by the lines of `splitlines`, so a line break that YAML
    // does not take is refused ahead of them all.
    let parts = |c: &char| is_line_break(u32::from(*c)) && !matches!(c, '\n' | '\r');
    if let Some(code) = text.chars().find(parts) {
        return Err(format!(
            "it holds U+{:04X}, which ends a line for one of the list's two readers alone",
            u32::from(code)
        ));
    }
    let source = Text::from(text);
    let lines = source.splitlines();
    let lines = lines.iter().filter_map(Text::to_str);
    let opener = format!("{KEY}:");
    let opens = |line: &str| {
        format!(
            "its line {line:?} opens with white space other than a space, which the list's two readers read differently"
        )
    };
    let mut openers = Vec::new();
    for line in lines.clone() {
        let first = line.chars().next();
        if first.is_some_and(|c| spaced(c) && c != ' ') && !line.chars().all(spaced) {
            return Err(opens(line));
        }
        let key = line.split(':').next().unwrap_or(line).trim_matches(spaced);
        let named = [KEY, "\"frozen_paths\"", "'frozen_paths'"].contains(&key);
        let keyed = first.is_some_and(|c| c != ' ' && c != '#') && line.contains(':');
        // A double-quoted key reads its escapes, so one with a backslash may spell the list's
        // key to a YAML reader, a second list by its count, where this reader finds no key in
        // it: whatever its escapes spell, the line is refused.
        if keyed && key.starts_with('"') && key.contains('\\') {
            return Err(format!(
                "its line {line:?} holds a double-quoted key with a backslash, whose escapes may spell {KEY} to one of the list's two readers"
            ));
        }
        if keyed && named {
            openers.push(line);
            continue;
        }
        // A key behind a tag or an anchor, an alias, the explicit-key indicator, a merge key, a
        // flow collection and a document marker may each give a YAML reader a second list
        // under the list's key where this reader finds no key in the line: a top-level line
        // that is no plain key with its colon is refused, whatever it spells.
        let top = first.is_some_and(|c| c != ' ' && c != '#') && !line.chars().all(spaced);
        if top && !plain_key(line) {
            return Err(format!(
                "its top-level line {line:?} is no plain key with its colon directly behind it, a word or a quoted text with no backslash, and may spell {KEY} to one of the list's two readers"
            ));
        }
    }
    let count = openers.len();
    let [first] = openers[..] else {
        return Err(format!("it opens {KEY} on {count} lines, not one"));
    };
    // A YAML reader takes the key's colon only with a blank or the line's end behind it, and
    // reads another white space there as a part of a text, so the line names no key to it;
    // the chaos contract's reader takes each such character as a blank. Spaces alone stand
    // behind the key.
    let behind = first.strip_prefix(&opener);
    if !behind.is_some_and(|behind| behind.chars().all(|c| c == ' ')) {
        return Err(format!(
            "its line {first:?} holds text behind the key or spells it otherwise, which the list's two readers read differently"
        ));
    }
    let mut wrapped = Vec::new();
    let items = yaml_list(&source, KEY, Some(&mut wrapped));
    if let Some(line) = wrapped.first() {
        return Err(format!("its list holds a line that is no item: {line}"));
    }
    // Behind the check above, each line of the list that is neither blank nor a comment is an
    // item. The list ends where the chaos contract's reader ends it: ahead of the first line
    // behind the key's that is not blank and opens with neither a space nor `#`.
    let listed = lines.clone().skip_while(|line| *line != first).skip(1);
    let listed = listed.take_while(|line| line.chars().all(spaced) || line.starts_with([' ', '#']));
    // A YAML reader takes a space alone as indentation and as the blank behind a dash, and
    // reads a no-break space as the first character of a text; the chaos contract's reader
    // takes each as a blank and strips it from an item's end. No line of the list holds one.
    let marked = |line: &&str| line.chars().any(|c| spaced(c) && c != ' ');
    if let Some(line) = listed.clone().find(marked) {
        return Err(format!(
            "its list's line {line:?} holds white space other than a space, which the list's two readers read differently"
        ));
    }
    // A line that is white space throughout reads blank to the chaos contract's reader. A
    // YAML reader takes one that holds a character other than a space or a tab as a text, and
    // then finds no mapping with the list's key where the line stands at the top level or
    // ahead of the first key; a tab is refused with such a character, as in a line of the
    // list. The lines of the list are held above, so a line found here stands outside it,
    // and all of it is the white space it opens with.
    let blank = |line: &&str| line.chars().all(spaced) && line.chars().any(|c| c != ' ');
    if let Some(line) = lines.clone().find(blank) {
        return Err(opens(line));
    }
    let mut leads = listed.filter_map(|line| {
        let item = line.trim_start_matches(spaced);
        let lead = &line[..line.len() - item.len()];
        (!item.is_empty() && !item.starts_with('#')).then_some((lead, line))
    });
    let lead = leads.next().map(|(lead, _)| lead);
    if let Some((_, line)) = leads.find(|(other, _)| Some(*other) != lead) {
        return Err(format!(
            "its item line {line:?} stands at another indentation than the list's first item, which the list's two readers read differently"
        ));
    }
    let most = MOST.0;
    if items.is_empty() || items.len() > most {
        return Err(format!(
            "its list {KEY} reads empty or holds over {most} items"
        ));
    }
    if items.iter().any(|item| item.to_str() == Some("-")) {
        let nested = "its list holds an item that is a dash alone, which one of the list's two readers reads as a list inside the list";
        return Err(nested.into());
    }
    let path = |item: &Text| match item.to_str().filter(|item| plain_item(item)) {
        Some(item) => Ok(item.to_owned()),
        None => Err(format!(
            "its item {} takes a form the list's two readers read differently: write a path below the checkout's top in ASCII letters, digits and `._-+@/`, with no quote and no comment",
            item.repr_prefix(80)
        )),
    };
    items.iter().map(path).collect()
}

/// `project_beside` is the project file that stands beside `ledger`, which a judge that names
/// no project file reads.
pub(super) fn project_beside(ledger: &Ledger) -> String {
    ledger.beside(PROJECT)
}

/// `frozen` reads the frozen paths of the project file at `project` on `side`, which a reason
/// names as `whose`: the list, or why the file gives none. `project` is the file
/// [`project_beside`] a ledger or one that a row's judge names.
pub(super) fn frozen(
    side: &Side,
    project: &str,
    whose: &str,
) -> Result<Result<Vec<String>, String>, Fault> {
    Ok(match side.file(project)?.as_deref().map(str::from_utf8) {
        Some(Ok(text)) => frozen_paths(text),
        Some(Err(error)) => Err(format!("it is no UTF-8: {error}")),
        None => Err(format!("the {whose} holds no such file")),
    })
}
