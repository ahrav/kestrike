//! [`control_text`] returns the source of the one `fn` a test id names in the scopes it reaches.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use crate::ownership::PathError;

use super::declarations::{inline_spans, nested, outermost};
use super::items::{attributes, coded_spans, direct_items, header_behind};
use super::module_scopes;
use super::walk::{Declared, Start, scopes_from};
use crate::classes::is_word;
use crate::rust_text;

struct Prepared {
    crate_name: OsString,
    text: String,
    code: String,
    modules: Vec<Range<usize>>,
    groups: Option<Vec<Range<usize>>>,
}

impl Prepared {
    fn items(&self, name: &str) -> Vec<&str> {
        let mut spans = coded_spans(&self.text, &self.code, &self.modules, name);
        if let Some(groups) = &self.groups {
            spans.retain(|span| outermost(groups, span.start));
        }
        spans.into_iter().map(|span| &self.text[span]).collect()
    }
}

/// The key of one walk: an id's module path, the package selector and where the lookup starts.
type Walk = (Option<String>, OsString, Root);

/// A [`Start`] as a key holds it.
#[derive(PartialEq, Eq, Hash)]
enum Root {
    Each,
    First,
    Main,
    Target(String),
}

/// The name a test id's last segment holds, or `None` for an empty one, which names no function:
/// the matcher would find an empty name ahead of every function's own. The functions
/// [`control_text`] and [`declares_test`] refuse an id that ends at a separator the same way and
/// keep the matcher's answer for the empty id, which their recorded cases hold.
fn leaf(test: &str) -> Option<&str> {
    let name = test.rsplit("::").next().unwrap_or(test);
    (!name.is_empty()).then_some(name)
}

/// `Reader` answers [`control_text`] and [`declares_test`] for one checkout whose sources stay
/// unchanged while it lives. It keeps the scopes of each module path, package selector and
/// [`Start`] once it reads them, with each scope's masked code and inline module spans, so the ids
/// of one module share one walk, and a lookup from one root shares none with a lookup from the
/// package's roots. The module path of an id is its text before the last `::`, and an id with no
/// `::` has none, which differs from the empty path of an id that opens with `::`. An id whose
/// last segment is empty names no function.
///
/// A lookup starts at a package's `lib.rs` and `main.rs`, at the first of those two alone, at
/// its `main.rs`, or at the root of an integration target, `tests/<target>.rs` of the one
/// package named. A lookup from one root is the read of a test that a list places in one
/// target, and reads more strictly than the lookup over a package's roots, whose recorded
/// answers stand: each segment of its id is a Rust identifier; a module it follows and the
/// function it selects are declared at their module's outer depth, not inside a function's body
/// or a macro's definition; and a source with a carriage return that no line feed follows is
/// refused.
pub struct Reader<'a> {
    top: &'a Path,
    declared: Declared,
    scopes: HashMap<Walk, Rc<[Prepared]>>,
}

impl<'a> Reader<'a> {
    pub fn new(top: &'a Path) -> Self {
        Self {
            top,
            declared: Declared::default(),
            scopes: HashMap::new(),
        }
    }

    /// The scopes of a lookup from the roots of `crate_name`, which the reader's cases compare.
    #[cfg(test)]
    fn scopes(&mut self, test: &str, crate_name: &OsStr) -> Result<Rc<[Prepared]>, PathError> {
        self.rooted(test, crate_name, Start::Roots)
    }

    /// The scopes of `test`'s module path in `crate_name` from where `start` names.
    fn rooted(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
    ) -> Result<Rc<[Prepared]>, PathError> {
        let path = test.rsplit_once("::").map(|(path, _)| path.to_owned());
        let root = match start {
            Start::Roots => Root::Each,
            Start::Library => Root::First,
            Start::Binary => Root::Main,
            Start::Target(target) => Root::Target(target.to_owned()),
        };
        let key = (path, crate_name.to_owned(), root);
        if let Some(scopes) = self.scopes.get(&key) {
            return Ok(Rc::clone(scopes));
        }
        let found = scopes_from(self.top, test, crate_name, start, &mut self.declared)?;
        let found: Rc<[Prepared]> = found
            .into_iter()
            .map(|scope| {
                let code = rust_text::code(&scope.text);
                let modules = inline_spans(&code);
                let groups = (start != Start::Roots).then(|| nested(&code));
                Prepared {
                    crate_name: scope.crate_name,
                    text: scope.text,
                    code,
                    modules,
                    groups,
                }
            })
            .collect();
        self.scopes.insert(key, Rc::clone(&found));
        Ok(found)
    }

    /// `control_text` gives [`control_text`]'s answer for `test` in `crate_name`.
    ///
    /// # Errors
    ///
    /// Propagates the path and error of a failed [module lookup](module_scopes).
    pub fn control_text(&mut self, test: &str, crate_name: &OsStr) -> Result<String, PathError> {
        self.control_text_from(test, crate_name, Start::Roots)
    }

    /// `control_text_from` gives [`control_text`]'s answer for `test` over the scopes its module
    /// path reaches in `crate_name` from where `start` names: each root of the package, one of
    /// its roots alone, or the root of one integration target. From one root the answer is
    /// empty for an id with a segment that is no Rust identifier and for a function below its
    /// module's outer depth.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a start at one root beside a `crate_name` that is `*`, that holds a
    /// NUL or that is no one name of a directory entry, and for a target that holds a NUL or is
    /// no such name; `InvalidData` for a source read from one root that holds a carriage return
    /// with no line feed behind it; and the path and error of a failed
    /// [module lookup](module_scopes).
    pub fn control_text_from(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
    ) -> Result<String, PathError> {
        let scopes = self.rooted(test, crate_name, start)?;
        let Some(name) = leaf(test).filter(|_| start == Start::Roots || identifiers(test)) else {
            return Ok(String::new());
        };
        let mut selected = None;
        for package in scopes.chunk_by(|a, b| a.crate_name == b.crate_name) {
            let mut missing = false;
            let mut definition = None;
            for scope in package {
                let items = scope.items(name);
                missing |= items.is_empty();
                for item in items {
                    if definition.is_some_and(|seen| seen != item) {
                        return Ok(String::new());
                    }
                    definition = Some(item);
                }
            }
            if let Some(item) = definition {
                if missing || selected.is_some() {
                    return Ok(String::new());
                }
                selected = Some(item);
            }
        }
        Ok(selected.unwrap_or_default().to_owned())
    }

    /// `declares_test` gives [`declares_test`]'s answer for `test` in `crate_name`.
    ///
    /// # Errors
    ///
    /// Propagates the path and error of a failed [module lookup](module_scopes).
    pub fn declares_test(&mut self, test: &str, crate_name: &OsStr) -> Result<bool, PathError> {
        self.declares_test_from(test, crate_name, Start::Roots)
    }

    /// `declares_test_from` gives [`declares_test`]'s answer for `test` over the scopes that
    /// [`Self::control_text_from`] reads for `crate_name` and `start`.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::control_text_from`].
    pub fn declares_test_from(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
    ) -> Result<bool, PathError> {
        let scopes = self.rooted(test, crate_name, start)?;
        let Some(name) = leaf(test).filter(|_| start == Start::Roots || identifiers(test)) else {
            return Ok(false);
        };
        Ok(scopes
            .iter()
            .any(|scope| scope.items(name).iter().any(|item| is_test(item, name))))
    }
}

/// `is_test` returns true when `item` starts with a header that matches `name` in the original
/// text, including comments and literals, and the run of attributes at its head, each read to
/// its closing bracket on the item's masked code, holds the attribute `#[test]` on a line of its
/// own.
fn is_test(item: &str, name: &str) -> bool {
    let mask = rust_text::code(item);
    let word = !name.is_empty() && name.chars().all(is_word);
    let marked = |attribute: &Range<usize>| {
        item[attribute.clone()].trim_start_matches([' ', '\t']) == "#[test]"
    };
    header_behind(item, item, &mask, name, word).is_some() && attributes(&mask).iter().any(marked)
}

/// Whether each segment of `test` is a Rust identifier: a letter or `_`, then letters, digits
/// and `_`. A read from one root takes no other id, so the name of a macro's template, such as
/// `$case`, names no function there.
fn identifiers(test: &str) -> bool {
    test.split("::").all(|segment| {
        let mut letters = segment.chars();
        letters
            .next()
            .is_some_and(|first| first == '_' || first.is_alphabetic())
            && letters.all(|letter| letter == '_' || letter.is_alphanumeric())
    })
}

/// Reads a trusted checkout whose paths stay stable during the lookup. `*` searches all packages.
/// An empty result means the id has no unique definition across the reached scopes of one
/// defining package, or that it ends at a separator and so names no function. The owned text
/// describes this read; the next call consults the tree again.
///
/// # Errors
///
/// Propagates the path and error of a failed [module lookup](module_scopes).
pub fn control_text(top: &Path, test: &str, crate_name: &OsStr) -> Result<String, PathError> {
    let scopes = module_scopes(top, test, crate_name)?;
    if test.ends_with("::") {
        return Ok(String::new());
    }
    let name = test.rsplit("::").next().unwrap_or(test);
    let mut selected = None;
    for package in scopes.chunk_by(|a, b| a.crate_name == b.crate_name) {
        let mut missing = false;
        let mut definition = None;
        for scope in package {
            let items = direct_items(&scope.text, name);
            missing |= items.is_empty();
            for item in items {
                if definition.is_some_and(|seen| seen != item) {
                    return Ok(String::new());
                }
                definition = Some(item);
            }
        }
        if let Some(item) = definition {
            if missing || selected.is_some() {
                return Ok(String::new());
            }
            selected = Some(item);
        }
    }
    Ok(selected.unwrap_or_default().to_owned())
}

/// `declares_test` returns whether a scope that `test`'s module path reaches in `crate_name`
/// declares the test's name as a direct `fn` whose header starts its item text and whose run of
/// attribute lines above the signature holds the line `#[test]`. An id that ends at a separator
/// names no function.
///
/// # Errors
///
/// Propagates the path and error of a failed [module lookup](module_scopes).
pub fn declares_test(top: &Path, test: &str, crate_name: &OsStr) -> Result<bool, PathError> {
    let scopes = module_scopes(top, test, crate_name)?;
    if test.ends_with("::") {
        return Ok(false);
    }
    let name = test.rsplit("::").next().unwrap_or(test);
    Ok(scopes.iter().any(|scope| {
        direct_items(&scope.text, name)
            .iter()
            .any(|item| is_test(item, name))
    }))
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
