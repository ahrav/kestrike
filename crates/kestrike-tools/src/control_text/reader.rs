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
use super::walk::{Declared, scopes_with};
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

/// `Reader` answers [`control_text`] and [`declares_test`] for one checkout whose sources stay
/// unchanged while it lives. It keeps the scopes of each module path and package selector once
/// it reads them, with each scope's masked code and inline module spans, so the ids of one
/// module share one walk. The module path of an id is its text before the last `::`, and an id
/// with no `::` has none, which differs from the empty path of an id that opens with `::`.
pub struct Reader<'a> {
    top: &'a Path,
    declared: Declared,
    scopes: HashMap<(Option<String>, OsString), Rc<[Prepared]>>,
}

impl<'a> Reader<'a> {
    pub fn new(top: &'a Path) -> Self {
        Self {
            top,
            declared: Declared::default(),
            scopes: HashMap::new(),
        }
    }

    fn scopes(&mut self, test: &str, crate_name: &OsStr) -> Result<Rc<[Prepared]>, PathError> {
        let path = test.rsplit_once("::").map(|(path, _)| path.to_owned());
        let key = (path, crate_name.to_owned());
        if let Some(scopes) = self.scopes.get(&key) {
            return Ok(Rc::clone(scopes));
        }
        let found: Rc<[Prepared]> = scopes_with(self.top, test, crate_name, &mut self.declared)?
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
        let scopes = self.scopes(test, crate_name)?;
        let name = test.rsplit("::").next().unwrap_or(test);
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
        let scopes = self.scopes(test, crate_name)?;
        let name = test.rsplit("::").next().unwrap_or(test);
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
/// defining package. The owned text describes this read; the next call consults the tree again.
///
/// # Errors
///
/// Propagates the path and error of a failed [module lookup](module_scopes).
pub fn control_text(top: &Path, test: &str, crate_name: &OsStr) -> Result<String, PathError> {
    let scopes = module_scopes(top, test, crate_name)?;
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
/// attribute lines above the signature holds the line `#[test]`.
///
/// # Errors
///
/// Propagates the path and error of a failed [module lookup](module_scopes).
pub fn declares_test(top: &Path, test: &str, crate_name: &OsStr) -> Result<bool, PathError> {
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
