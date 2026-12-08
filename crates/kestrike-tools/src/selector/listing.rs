//! [`parse_listing`] reads the text of `cargo test -- --list` into its targets, each with the names of its
//! tests.
//!
//! [`Text::splitlines`] splits the text, and the current target starts as `<listing>`. For each line the
//! first rule that holds decides. A line longer than `: test` that ends with it names a test of the
//! current target, and [`parse_listing`] keeps the whole prefix, blanks included, as the name. A line that
//! [`FOOTER`] matches records the current target and adds the footer's test count to the target's total;
//! for a second footer of a target whose name lacks the `doc:` prefix, [`parse_listing`] refuses the
//! listing. A stripped line that [`target_of`] reads as a header records that target and makes it the
//! current one. [`parse_listing`] records each target at its first line and returns the targets in that
//! order.
//!
//! After the last line, [`parse_listing`] refuses the listing if it recorded `<listing>`. Otherwise it
//! checks the targets in order, and the first failure decides: a missing footer, a footer count other
//! than the count of names, and a name that recurs.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use super::summaries::{
    DEFAULT_TARGET, DOC_PREFIX, Error, INVENTORY_MISMATCH, Refusal, TOOL_FAILURE, target_of,
};
use crate::classes::compiled;
use crate::json::{Integer, MAX_INTEGER_DIGITS, Value};
use crate::python::{self, DIGIT};
use crate::text::{Text, strip_str, text};

const LISTED: &str = ": test";

/// libtest's `N tests, M benchmarks` footer, which ends the listing of each target.
static FOOTER: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A({d}+) tests?, {d}+ benchmarks?\z", d = *DIGIT)));

/// `parse_listing` returns the targets in the order of their first line, each with its test names in
/// listing order. Where every line decodes as UTF-8 and none is a test line, a footer or a header,
/// `parse_listing` returns an empty vector: the checks judge the targets that the text's lines name.
///
/// # Errors
///
/// [`Error::Refused`] with [`TOOL_FAILURE`] for `<source> prints two test count footers for <target>`,
/// `<source> lists <names> before any Running header`, `<source> lacks the test count footer for
/// <target>` and `<source> counts <footer count> tests in <target> but lists <count of names>`, and with
/// [`INVENTORY_MISMATCH`] for `<source> lists <sorted repeated names> twice in <target>`; each list of
/// names uses [`python::repr`]. [`Error::Fault`] for a line that holds a lone surrogate, a footer count
/// past [`MAX_INTEGER_DIGITS`] digits, and a `doc:` target whose summed footer count passes that limit,
/// once the checks reach that target.
pub fn parse_listing(text: &Text, source: &str) -> Result<Vec<(String, Vec<String>)>, Error> {
    let mut listing = Listing::default();
    let mut at: Option<usize> = None;
    for range in text.line_ranges() {
        let Ok(line) = std::str::from_utf8(&text.as_bytes()[range.clone()]) else {
            let current = at.map_or(DEFAULT_TARGET, |at| listing.targets[at].name.as_str());
            return Err(Error::Fault(text!(
                source,
                " holds a lone surrogate in ",
                current,
                ": ",
                line_at(text.code_points(), range).repr()
            )));
        };
        if line.len() > LISTED.len()
            && let Some(name) = line.strip_suffix(LISTED)
        {
            let place = *at.get_or_insert_with(|| listing.place(DEFAULT_TARGET));
            listing.targets[place].names.push(name.to_owned());
        } else if let Some(footer) = FOOTER.captures(line) {
            let place = *at.get_or_insert_with(|| listing.place(DEFAULT_TARGET));
            let target = &mut listing.targets[place];
            if !matches!(target.footer, Footer::Missing) && !target.name.starts_with(DOC_PREFIX) {
                return Err(refused(
                    TOOL_FAILURE,
                    text!(source, " prints two test count footers for ", target.name),
                ));
            }
            let count = python::decimal(&footer[1]).map_err(|error| {
                Error::Fault(text!(
                    source,
                    " counts the tests of ",
                    target.name,
                    " in no integer: ",
                    error
                ))
            })?;
            target.footer = target.footer.add(&count);
        } else if let Some(header) = target_of(strip_str(line)) {
            at = Some(listing.place(&header));
        }
    }
    listing.judged(source)
}

fn refused(code: i32, reason: Text) -> Error {
    Error::Refused(Refusal::new(code, reason))
}

/// `line_at` builds the line at the byte `range` from `codes`, the code points of a text, each counted by
/// the length that [`Text`] encodes it in: a scalar value's UTF-8 length and 3 bytes for a surrogate. The
/// walk ends at the first code point whose byte offset is at least `range.end`, or at the end of `codes`.
fn line_at(codes: impl Iterator<Item = u32>, range: Range<usize>) -> Text {
    let mut at = 0;
    let codes = codes
        .map(move |code| {
            let start = at;
            at += char::from_u32(code).map_or(3, char::len_utf8);
            (start, code)
        })
        .take_while(|&(start, _)| start < range.end)
        .filter(|&(start, _)| start >= range.start)
        .map(|(_, code)| code);
    Text::from_code_points(codes).unwrap_or_default()
}

fn names(names: &[&str]) -> String {
    python::repr(&Value::Array(
        names
            .iter()
            .map(|name| Value::String(Text::from(*name)))
            .collect(),
    ))
}

enum Footer {
    Missing,
    Counted(Integer),
    /// The sum of the footer counts has more than [`MAX_INTEGER_DIGITS`] digits.
    Past,
}

impl Footer {
    fn add(&self, count: &Integer) -> Self {
        match self {
            Self::Missing => Self::Counted(count.clone()),
            Self::Counted(held) => Integer::sum([held, count]).map_or(Self::Past, Self::Counted),
            Self::Past => Self::Past,
        }
    }
}

struct Target {
    name: String,
    names: Vec<String>,
    footer: Footer,
}

#[derive(Default)]
struct Listing {
    targets: Vec<Target>,
    /// `index` maps each target's name to its position in `targets`.
    index: HashMap<String, usize>,
}

impl Listing {
    /// `place` returns the position in `targets` of the entry for `name`. On the first lookup of `name`,
    /// `place` appends the entry to `targets`.
    fn place(&mut self, name: &str) -> usize {
        match self.index.get(name).copied() {
            Some(at) => at,
            None => {
                self.index.insert(name.to_owned(), self.targets.len());
                self.targets.push(Target {
                    name: name.to_owned(),
                    names: Vec::new(),
                    footer: Footer::Missing,
                });
                self.targets.len() - 1
            }
        }
    }

    fn judged(self, source: &str) -> Result<Vec<(String, Vec<String>)>, Error> {
        if let Some(&at) = self.index.get(DEFAULT_TARGET) {
            let listed: Vec<&str> = self.targets[at].names.iter().map(String::as_str).collect();
            return Err(refused(
                TOOL_FAILURE,
                text!(
                    source,
                    " lists ",
                    names(&listed),
                    " before any Running header"
                ),
            ));
        }
        for target in &self.targets {
            let name = &target.name;
            match &target.footer {
                Footer::Missing => {
                    return Err(refused(
                        TOOL_FAILURE,
                        text!(source, " lacks the test count footer for ", name),
                    ));
                }
                Footer::Past => {
                    return Err(Error::Fault(text!(
                        source,
                        " counts the tests of ",
                        name,
                        " in a sum past ",
                        MAX_INTEGER_DIGITS,
                        " digits"
                    )));
                }
                Footer::Counted(count) if *count != Integer::from(target.names.len()) => {
                    return Err(refused(
                        TOOL_FAILURE,
                        text!(
                            source,
                            " counts ",
                            count,
                            " tests in ",
                            name,
                            " but lists ",
                            target.names.len()
                        ),
                    ));
                }
                Footer::Counted(_) => {}
            }
            let mut counts = BTreeMap::new();
            for listed in &target.names {
                *counts.entry(listed.as_str()).or_insert(0usize) += 1;
            }
            let repeated: Vec<&str> = counts
                .into_iter()
                .filter(|&(_, count)| count > 1)
                .map(|(listed, _)| listed)
                .collect();
            if !repeated.is_empty() {
                return Err(refused(
                    INVENTORY_MISMATCH,
                    text!(source, " lists ", names(&repeated), " twice in ", name),
                ));
            }
        }
        Ok(self
            .targets
            .into_iter()
            .map(|target| (target.name, target.names))
            .collect())
    }
}

#[cfg(test)]
#[path = "listing_tests.rs"]
mod tests;
