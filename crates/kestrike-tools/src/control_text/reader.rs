//! [`control_text`] returns the source of the one `fn` a test id names in the scopes it reaches.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use crate::ownership::PathError;

use super::declarations::inline_spans;
use super::items::{coded_items, direct_items, headers};
use super::module_scopes;
use super::walk::{Declared, Start, scopes_from};
use crate::rust_text;

struct Prepared {
    crate_name: OsString,
    text: String,
    code: String,
    modules: Vec<Range<usize>>,
}

impl Prepared {
    fn items(&self, name: &str) -> Vec<&str> {
        coded_items(&self.text, &self.code, &self.modules, name)
    }
}

/// The key of one walk: an id's module path, the package selector and where the lookup starts.
type Walk = (Option<String>, OsString, Root);

/// A [`Start`] as a key holds it.
#[derive(PartialEq, Eq, Hash)]
enum Root {
    Each,
    First,
    Target(String),
}

impl<'t> From<Option<&'t str>> for Start<'t> {
    fn from(target: Option<&'t str>) -> Self {
        target.map_or(Self::Roots, Self::Target)
    }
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
/// A lookup starts at a package's `lib.rs` and `main.rs`, at the first of those two alone, or at
/// the root of an integration target, `tests/<target>.rs` of the one package named.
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
                Prepared {
                    crate_name: scope.crate_name,
                    text: scope.text,
                    code,
                    modules,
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
    /// path reaches in `crate_name` from where `start` names: each root of the package, its
    /// first root alone, or the root of one integration target.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a [`Start::Library`] or a [`Start::Target`] beside a `crate_name` that
    /// is `*`, that holds a NUL or that is no one name of a directory entry, and for a target
    /// that holds a NUL or is no such name; and the path and error of a failed
    /// [module lookup](module_scopes).
    pub fn control_text_from<'t>(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: impl Into<Start<'t>>,
    ) -> Result<String, PathError> {
        let Some(name) = leaf(test) else {
            return Ok(String::new());
        };
        let scopes = self.rooted(test, crate_name, start.into())?;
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
    pub fn declares_test_from<'t>(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: impl Into<Start<'t>>,
    ) -> Result<bool, PathError> {
        let Some(name) = leaf(test) else {
            return Ok(false);
        };
        let scopes = self.rooted(test, crate_name, start.into())?;
        Ok(scopes
            .iter()
            .any(|scope| scope.items(name).iter().any(|item| is_test(item, name))))
    }
}

/// `is_test` returns true when `item` starts with a header that matches `name` in the original
/// text, including comments and literals, and the leading run of attribute lines holds the line
/// `#[test]`.
fn is_test(item: &str, name: &str) -> bool {
    headers(item, item, name)
        .first()
        .is_some_and(|header| header.start == 0)
        && item
            .split('\n')
            .map(|line| line.trim_start_matches([' ', '\t']))
            .take_while(|line| line.starts_with("#[") && line.ends_with(']'))
            .any(|line| line == "#[test]")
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
    if test.ends_with("::") {
        return Ok(String::new());
    }
    let name = test.rsplit("::").next().unwrap_or(test);
    let scopes = module_scopes(top, test, crate_name)?;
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
    if test.ends_with("::") {
        return Ok(false);
    }
    let name = test.rsplit("::").next().unwrap_or(test);
    Ok(module_scopes(top, test, crate_name)?.iter().any(|scope| {
        direct_items(&scope.text, name)
            .iter()
            .any(|item| is_test(item, name))
    }))
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
