//! [`module_files`] maps each `pub mod` of the package root `verification/verus/src/lib.rs` under a
//! top to one resolved candidate path, a missing file or a file outside the package included, and
//! [`check_items`] checks that each credited name of the declaration's `tests` matches a function's
//! text in its module's comment-blanked file, a match inside a string literal included. Both take
//! every text from the caller's [`Sources`] and resolve the root and each candidate file through the
//! file system.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, compiled};
use crate::genmc::evidence::resolved;
use crate::genmc::refusal::{Error, tool_failure};
use crate::json::Object;
use crate::paths::resolve;
use crate::python::{WORD, continues_identifier, is_word, starts_identifier};
use crate::rust_text::{ahead, masked_literals};
use crate::text::{Text, is_space};

const SRC: &str = "verification/verus/src";

/// `Sources` maps the exact bytes of each scanned source's resolved path to the file's
/// comment-blanked text.
pub type Sources = BTreeMap<OsString, String>;

/// Group 1 captures an attribute with no bracket inside it, and group 2 the name of a `pub mod`
/// declaration.
static ROOT_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    let word = &*WORD;
    compiled(&format!(
        r"\A{SPACE}*(?:(#!?\[[^\[\]]*\])|pub{SPACE}+mod{SPACE}+({word}+){SPACE}*;)"
    ))
});

/// Group 1 captures the value of `path = "<value>"`, a value with no quote, backslash or line feed.
static PATH_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"\A{SPACE}*path{SPACE}*={SPACE}*"([^"\\\n]+)"{SPACE}*\z"#
    ))
});

/// `module_files` maps each `pub mod` name of the package root to its resolved file, in the root's
/// order. The root is `verification/verus/src/lib.rs` under `top`, resolved, with the text `sources`
/// holds for that path. `module_files` matches [`ROOT_ITEM`] repeatedly from the start of the root's
/// text with its literals masked. It skips each inner attribute that passes its check and keeps each
/// outer attribute for the next module. `module_files` joins the module's [`PATH_ATTRIBUTE`] value to
/// `verification/verus/src` and resolves the result; a module with no path attribute has the
/// candidates `<name>.rs` and `<name>/mod.rs` there. The module's file is the candidate that
/// `sources` holds, or else the first candidate.
///
/// # Errors
///
/// `module_files` returns [`Error::Runtime`] where [`resolve`] of the root returns an error of kind
/// [`io::ErrorKind::Other`], as for a link loop at the final lookup or links nested past
/// [`crate::paths::DEPTH`], and [`Error::Os`] for each other error of that call, as for a link it
/// cannot read. It returns a tool failure where: `sources` has no key for the root; an attribute's
/// masked
/// text holds a `'`, or an inner attribute's holds the word `path`, `cfg` or `cfg_attr`; a kept
/// attribute other than a path attribute holds one of those words; a module has two path attributes
/// or a name the map holds; `resolved` of a path value returns an error, as for a NUL its walk reads
/// or its resolved path keeps, or [`resolve`] of a default candidate returns an error;
/// `sources` holds both candidates; text other than white space follows the last item; or a kept
/// attribute remains behind the last item.
pub fn module_files(top: &Path, sources: &Sources) -> Result<Vec<(String, PathBuf)>, Error> {
    let src = top.join(SRC);
    let root = resolve(&src.join("lib.rs")).map_err(|error| match error.kind() {
        io::ErrorKind::Other => Error::Runtime(error.to_string()),
        _ => Error::Os(error),
    })?;
    let Some(code) = sources.get(root.as_os_str()) else {
        return Err(tool_failure(format!(
            "the package root {} is outside the scanned sources",
            shown(&root)
        )));
    };
    let masked = masked_literals(code);
    let mut cursor = Cursor::new(code, &masked);
    let (mut position, mut attributes, mut modules) = (0, Vec::new(), Vec::new());
    let mut named = HashSet::new();
    while let Some(item) = ROOT_ITEM.captures(&masked[position..]) {
        let end = position + item.get_match().end();
        if let Some(attribute) = item.get(1) {
            let (start, stop) = (position + attribute.start(), position + attribute.end());
            let inner = attribute.as_str().starts_with("#!");
            let open = if inner { 3 } else { 2 };
            let (from, to) = (cursor.code_at(start), cursor.code_at(stop));
            let shape = &masked[start + open..stop - 1];
            if shape.contains('\'') || (inner && names_a_condition(shape)) {
                return Err(tool_failure(format!(
                    "the package root carries an attribute the module map cannot resolve: {}",
                    &code[from..to]
                )));
            }
            if !inner {
                attributes.push((&code[from + open..to - 1], shape));
            }
            position = end;
            continue;
        }
        let name = item.get(2).map_or("", |name| name.as_str());
        let file = module_file(name, &src, &attributes, &named, sources)?;
        attributes.clear();
        named.insert(name);
        modules.push((name.to_owned(), file));
        position = end;
    }
    let rest = masked[position..].trim_start_matches(spaced);
    if !rest.is_empty() {
        let first = masked.len() - rest.len();
        let line = masked[..first].matches('\n').count() + 1;
        return Err(tool_failure(format!(
            "{}:{line} holds an item other than an attribute or a `pub mod` declaration",
            shown(&root)
        )));
    }
    if !attributes.is_empty() {
        return Err(tool_failure(format!(
            "{} ends with an attribute that no `pub mod` declaration follows",
            shown(&root)
        )));
    }
    Ok(modules)
}

/// `attributes` holds the outer attributes kept ahead of module `name`, each as a pair of
/// comment-blanked text and masked text, and `named` holds the module names mapped before `name`.
fn module_file(
    name: &str,
    src: &Path,
    attributes: &[(&str, &str)],
    named: &HashSet<&str>,
    sources: &Sources,
) -> Result<PathBuf, Error> {
    let mut paths = Vec::new();
    for &(text, shape) in attributes {
        if let Some(plain) = PATH_ATTRIBUTE.captures(text) {
            paths.push(plain.get(1).map_or("", |value| value.as_str()));
        } else if names_a_condition(shape) {
            return Err(tool_failure(format!(
                "module {name} carries an attribute the module map cannot resolve: #[{text}]"
            )));
        }
    }
    if paths.len() > 1 || named.contains(name) {
        return Err(tool_failure(format!(
            "the package root maps module {name} to more than one file"
        )));
    }
    let unresolved = |error: io::Error| {
        tool_failure(format!(
            "module {name} names a path that does not resolve: {error}"
        ))
    };
    match paths.first() {
        Some(path) => resolved(&src.join(path)).map_err(|error| {
            tool_failure(format!(
                "module {name} names a path that does not resolve: {error}"
            ))
        }),
        None => {
            let first = resolve(&src.join(format!("{name}.rs"))).map_err(unresolved)?;
            let second = resolve(&src.join(name).join("mod.rs")).map_err(unresolved)?;
            match (
                sources.contains_key(first.as_os_str()),
                sources.contains_key(second.as_os_str()),
            ) {
                (true, true) => Err(tool_failure(format!(
                    "module {name} has both {} and {}",
                    shown(&first),
                    shown(&second)
                ))),
                (false, true) => Ok(second),
                _ => Ok(first),
            }
        }
    }
}

/// `check_items` checks each key of `tests`, in the object's order, against the map that
/// [`module_files`] returns for `top` and `sources`. The key's text ahead of its first `::` names a
/// module of the map, that module's file is a key of `sources`, and the text behind the `::` is a name
/// that [`declares`] finds in the file's text. A key with no `::` names its whole text as the module
/// and an empty name.
///
/// # Errors
///
/// `check_items` returns the errors of [`module_files`], and otherwise a tool failure for the first key
/// whose module the map lacks, whose module's file `sources` lacks, or whose name [`declares`] does not
/// find.
pub fn check_items(top: &Path, tests: &Object, sources: &Sources) -> Result<(), Error> {
    let modules = module_files(top, sources)?;
    let files: HashMap<&str, &Path> = modules
        .iter()
        .map(|(name, file)| (name.as_str(), file.as_path()))
        .collect();
    for (item, _) in tests.iter() {
        let (module, function) = partition(item);
        let Some(&path) = module.to_str().and_then(|module| files.get(module)) else {
            return Err(tool_failure(format!(
                "{item} names missing public module {module}"
            )));
        };
        let Some(code) = sources.get(path.as_os_str()) else {
            return Err(tool_failure(format!(
                "{item} names {}, outside the scanned sources",
                shown(path)
            )));
        };
        if !function
            .to_str()
            .is_some_and(|function| declares(code, function))
        {
            return Err(tool_failure(format!(
                "{} declares no function for {item}",
                shown(path)
            )));
        }
    }
    Ok(())
}

/// `partition` splits `item` at its first `::`, or returns the whole text and an empty text where
/// `item` holds no `::`.
fn partition(item: &Text) -> (Text, Text) {
    let (mut module, mut rest) = (Text::new(), item.clone());
    while rest.as_bytes().contains(&b':') {
        let (head, tail) = rest.partition(b':');
        module.push_text(&head);
        if tail.as_bytes().first() == Some(&b':') {
            return (module, tail.partition(b':').1);
        }
        module.push_str(":");
        rest = tail;
    }
    module.push_text(&rest);
    (module, Text::new())
}

/// `declares` returns whether `name` is an identifier of Python 3.9 and `code` holds `fn`, one or more
/// white space code points, `name`, optional white space and `(` or `<`, with no [`is_word`] code
/// point immediately before `fn`.
fn declares(code: &str, name: &str) -> bool {
    let mut chars = name.chars();
    if !chars.next().is_some_and(starts_identifier) || !chars.all(continues_identifier) {
        return false;
    }
    code.match_indices("fn").any(|(start, _)| {
        if code[..start].chars().next_back().is_some_and(is_word) {
            return false;
        }
        let behind = &code[start + 2..];
        let named = behind.trim_start_matches(spaced);
        named.len() != behind.len()
            && named
                .strip_prefix(name)
                .is_some_and(|tail| tail.trim_start_matches(spaced).starts_with(['(', '<']))
    })
}

fn names_a_condition(shape: &str) -> bool {
    shape
        .split(|c: char| !is_word(c))
        .any(|run| matches!(run, "path" | "cfg" | "cfg_attr"))
}

fn shown(path: &Path) -> Text {
    Text::from_os(path.as_os_str())
}

fn spaced(c: char) -> bool {
    is_space(u32::from(c))
}

/// `Cursor` turns a byte offset of the masked text into the byte offset of the same code point of the
/// comment-blanked text. [`masked_literals`] writes one code point for each code point of its input,
/// preserving code-point indices. [`Cursor::code_at`] counts on from the masked offset of its previous
/// call and takes an offset at or past that one.
struct Cursor<'t> {
    code: &'t str,
    masked: &'t str,
    code_offset: usize,
    masked_offset: usize,
}

impl<'t> Cursor<'t> {
    fn new(code: &'t str, masked: &'t str) -> Self {
        Self {
            code,
            masked,
            code_offset: 0,
            masked_offset: 0,
        }
    }

    fn code_at(&mut self, masked: usize) -> usize {
        let count = self.masked[self.masked_offset..masked].chars().count();
        self.code_offset = ahead(self.code, self.code_offset, count);
        self.masked_offset = masked;
        self.code_offset
    }
}

#[cfg(test)]
#[path = "modules_tests.rs"]
mod tests;
