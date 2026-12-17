//! The `frozen_paths` list of a verification ledger's project file, read with the chaos
//! contract's list reader [`yaml_list`]. That reader opens the list at a line that holds the key
//! and nothing behind it and takes an item as written, where a YAML reader also opens it at a key
//! with a comment behind it and reads a quoted item without its quotes. [`frozen_paths`]
//! therefore takes an opening line with nothing behind the key and items that are paths of a
//! closed set of characters alone, and refuses every other form and a list that reads empty, so
//! that no comparison runs over a list one of the readers would not give. The same set of
//! characters keeps an item from being a pattern to Git.

use super::fault::Fault;
use super::pointer_ledgers::Ledger;
use super::pointer_sides::{Side, plain};
use crate::chaos_contract::yaml_list;
use crate::json::Text;
use crate::text::is_space;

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

/// `frozen_paths` reads the list of the project file `text`, each item as it is written, so
/// that an entry for a file and an entry for a directory of the same name are two entries.
///
/// # Errors
///
/// `frozen_paths` says why the list is none both readers give alike: a line opens with white
/// space other than a space, a top-level line holds a double-quoted key with a backslash, no
/// top-level line or several name the key, that line is not the
/// key alone, the list holds a line that is no item, an item is no [`plain_item`], or the list
/// reads empty or past the most items.
pub(super) fn frozen_paths(text: &str) -> Result<Vec<String>, String> {
    let source = Text::from(text);
    let lines = source.splitlines();
    let lines = lines.iter().filter_map(Text::to_str);
    let opener = format!("{KEY}:");
    let mut openers = Vec::new();
    for line in lines {
        let first = line.chars().next();
        if first.is_some_and(|c| spaced(c) && c != ' ') && !line.chars().all(spaced) {
            return Err(format!(
                "its line {line:?} opens with white space other than a space, which the list's two readers read differently"
            ));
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
        }
    }
    let count = openers.len();
    let [first] = openers[..] else {
        return Err(format!("it opens {KEY} on {count} lines, not one"));
    };
    let behind = first.strip_prefix(&opener);
    if !behind.is_some_and(|behind| behind.chars().all(|c| is_space(u32::from(c)))) {
        return Err(format!(
            "its line {first:?} holds text behind the key or spells it otherwise, which the list's two readers read differently"
        ));
    }
    let mut wrapped = Vec::new();
    let items = yaml_list(&source, KEY, Some(&mut wrapped));
    if let Some(line) = wrapped.first() {
        return Err(format!("its list holds a line that is no item: {line}"));
    }
    let most = MOST.0;
    if items.is_empty() || items.len() > most {
        return Err(format!(
            "its list {KEY} reads empty or holds over {most} items"
        ));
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

/// `frozen` reads the frozen paths of the project file beside `ledger` on `side`, which a
/// reason names as `whose`: the project file's path, with the list or why the file gives none.
pub(super) fn frozen(
    side: &Side,
    ledger: &Ledger,
    whose: &str,
) -> Result<(String, Result<Vec<String>, String>), Fault> {
    let project = ledger.beside(PROJECT);
    let listed = match side.file(&project)?.as_deref().map(str::from_utf8) {
        Some(Ok(text)) => frozen_paths(text),
        Some(Err(error)) => Err(format!("it is no UTF-8: {error}")),
        None => Err(format!("the {whose} holds no such file")),
    };
    Ok((project, listed))
}
