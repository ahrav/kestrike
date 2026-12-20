//! [`control_text`] returns the source of the one `fn` a test id names in the scopes it reaches.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use crate::ownership::PathError;

use super::declarations::inline_spans;
use super::expected::{ExpectedPanic, expected_panic, own_text};
use super::items::{coded_spans, direct_items, headers};
use super::module_scopes;
use super::walk::{Declared, scopes_with};
use crate::rust_text;

struct Prepared {
    crate_name: OsString,
    text: String,
    code: String,
    modules: Vec<Range<usize>>,
    opens_file: bool,
}

impl Prepared {
    fn spans(&self, name: &str) -> Vec<Range<usize>> {
        coded_spans(&self.text, &self.code, &self.modules, name)
    }

    fn items(&self, name: &str) -> Vec<&str> {
        let spans = self.spans(name).into_iter();
        spans.map(|span| &self.text[span]).collect()
    }
}

/// The scopes an id reaches with each place of its one definition in them: a scope's index and
/// the item's span in that scope's text.
type Definition = (Rc<[Prepared]>, Rc<[(usize, Range<usize>)]>);

/// The text of the item at `place` of `scopes`.
fn text_at<'s>(scopes: &'s [Prepared], (scope, span): &(usize, Range<usize>)) -> &'s str {
    &scopes[*scope].text[span.clone()]
}

/// `places` gives each place of the one definition that `name` has in `scopes`, as a scope's
/// index and the item's span in its text; the places hold equal text. It gives none where the
/// id has no unique definition across the reached scopes of one defining package: no scope
/// holds an item, two items differ in text, a scope of the defining package holds none, or a
/// second package defines the name.
fn places(scopes: &[Prepared], name: &str) -> Vec<(usize, Range<usize>)> {
    let mut selected = Vec::new();
    let mut first = 0;
    for package in scopes.chunk_by(|a, b| a.crate_name == b.crate_name) {
        let mut missing = false;
        let mut found = Vec::new();
        for (offset, scope) in package.iter().enumerate() {
            let spans = scope.spans(name);
            missing |= spans.is_empty();
            for span in spans {
                let place = (first + offset, span);
                if found
                    .first()
                    .is_some_and(|seen| text_at(scopes, seen) != text_at(scopes, &place))
                {
                    return Vec::new();
                }
                found.push(place);
            }
        }
        first += package.len();
        if !found.is_empty() {
            if missing || !selected.is_empty() {
                return Vec::new();
            }
            selected = found;
        }
    }
    selected
}

/// `Reader` answers [`control_text`] and [`declares_test`] for one checkout whose sources stay
/// unchanged while it lives, and reads the expected panic text of the `fn` that
/// [`control_text`] selects. It keeps the scopes of each module path and package selector once
/// it reads them, with each scope's masked code and inline module spans, so the ids of one
/// module share one walk, and it keeps the definition it selects for an id, so the text and the
/// expected panic text of one id come from one selection. Its walks share one [`Declared`], so
/// each package's roots and each scope text's declarations are read once. The module path of an
/// id is its text before the last `::`, and an id with no `::` has none, which differs from the
/// empty path of an id that opens with `::`.
pub struct Reader<'a> {
    top: &'a Path,
    declared: Declared,
    scopes: HashMap<(Option<String>, OsString), Rc<[Prepared]>>,
    definitions: HashMap<(String, OsString), Definition>,
}

impl<'a> Reader<'a> {
    pub fn new(top: &'a Path) -> Self {
        Self {
            top,
            declared: Declared::default(),
            scopes: HashMap::new(),
            definitions: HashMap::new(),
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
                    opens_file: scope.opens_file,
                }
            })
            .collect();
        self.scopes.insert(key, Rc::clone(&found));
        Ok(found)
    }

    /// `definition` gives the scopes `test` reaches in `crate_name` with the [`places`] of its
    /// one definition there, selected on the id's first read.
    fn definition(&mut self, test: &str, crate_name: &OsStr) -> Result<Definition, PathError> {
        let key = (test.to_owned(), crate_name.to_owned());
        if let Some((scopes, places)) = self.definitions.get(&key) {
            return Ok((Rc::clone(scopes), Rc::clone(places)));
        }
        let scopes = self.scopes(test, crate_name)?;
        let name = test.rsplit("::").next().unwrap_or(test);
        let places: Rc<[_]> = places(&scopes, name).into();
        let found = (Rc::clone(&scopes), Rc::clone(&places));
        self.definitions.insert(key, found);
        Ok((scopes, places))
    }

    /// `control_text` gives [`control_text`]'s answer for `test` in `crate_name`.
    ///
    /// # Errors
    ///
    /// Propagates the path and error of a failed [module lookup](module_scopes).
    pub fn control_text(&mut self, test: &str, crate_name: &OsStr) -> Result<String, PathError> {
        let (scopes, places) = self.definition(test, crate_name)?;
        let place = places.first();
        Ok(place.map_or_else(String::new, |place| text_at(&scopes, place).to_owned()))
    }

    /// `own_text` gives the part of the item that [`Reader::control_text`] gives for `test` in
    /// `crate_name` which is the function's own: the whole item where the function's body
    /// opens in it, and the item up to the end of the declaration where the search for the body
    /// ends in it with none. The item of such a declaration runs on through
    /// the first block behind it, which is a later item's, and this text holds no part of that
    /// item. Behind macro syntax the end is not known and the item
    /// stays whole; [`Reader::expected_panic`] gives the unreadable answer for it.
    ///
    /// The item is masked on its own, where the reader selected it in the mask of its scope.
    /// The two differ where the item's first line opens with the end of a block comment or of
    /// a literal that opens above it, which the scope's mask blanks: the search could start in
    /// that text and pass the declaration's end. So the text is empty where the item's own
    /// mask does not show the function's header at the item's start, and a `violation` stands
    /// in no part of it; [`Reader::declares_test`] reads such an item as no test.
    ///
    /// # Errors
    ///
    /// Propagates the path and error of a failed [module lookup](super::module_scopes).
    pub fn own_text(&mut self, test: &str, crate_name: &OsStr) -> Result<String, PathError> {
        let item = self.control_text(test, crate_name)?;
        let name = test.rsplit("::").next().unwrap_or(test);
        Ok(own_text(item, name))
    }

    /// `expected_panic` reads the attributes of the one `fn` whose text
    /// [`Reader::control_text`] gives for `test` in `crate_name`, at each place where that
    /// definition stands: [`ExpectedPanic::NoText`] for an id with no such `fn`, and
    /// [`ExpectedPanic::Unreadable`] where the read gives two answers at two places.
    ///
    /// # Errors
    ///
    /// Propagates the path and error of a failed [module lookup](module_scopes).
    pub fn expected_panic(
        &mut self,
        test: &str,
        crate_name: &OsStr,
    ) -> Result<ExpectedPanic, PathError> {
        let (scopes, places) = self.definition(test, crate_name)?;
        let mut said = places.iter().map(|(scope, span)| {
            let scope = &scopes[*scope];
            expected_panic(&scope.text, &scope.code, span.clone(), scope.opens_file)
        });
        let Some(first) = said.next() else {
            return Ok(ExpectedPanic::NoText);
        };
        Ok(if said.all(|next| next == first) {
            first
        } else {
            ExpectedPanic::Unreadable
        })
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
