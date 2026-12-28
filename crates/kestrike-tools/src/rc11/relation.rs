//! The relation rules hold a declaration's bases and variants to their litmus programs. Each defect is
//! one line, and a judgment refuses a declaration that has one.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::Set;
use super::reader::{Fence, Form, Program, compact, dropped, fence_lines, program};
use crate::genmc::read_text;
use crate::json::{Object, Value};
use crate::text::Text;

const STRINGS: [&str; 6] = [
    "header",
    "condition",
    "outcome",
    "drops_from",
    "joint",
    "redundant",
];

static TEST_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_][A-Za-z0-9_.+-]*\z").expect("a valid pattern"));

/// `read_litmus` reads `<name>.litmus` under the litmus directory of `set` below `top` as UTF-8, with
/// `\r\n` and a lone `\r` read as `\n`.
///
/// # Errors
///
/// `read_litmus` returns the error of the open or the read, and one of kind
/// [`io::ErrorKind::InvalidData`] for bytes outside UTF-8.
pub fn read_litmus(top: &Path, set: &Set, name: &str) -> io::Result<String> {
    read_text(&top.join(set.litmus).join(format!("{name}.litmus")))
}

fn nonempty(value: &Value) -> bool {
    matches!(value, Value::String(text) if !text.strip().is_empty())
}

/// `field_defects` gives the defects of one declared test's name and members. A name outside
/// [`TEST_NAME`] gives its one line alone, so a name in any other line is ASCII and one path
/// component.
pub fn field_defects(name: &Text, declared: &Object) -> Vec<String> {
    let Some(name) = name.to_str().filter(|name| TEST_NAME.is_match(name)) else {
        return vec![format!(
            "{} is no test name: an ASCII word character, then word characters, `.`, `+` and `-`",
            name.repr()
        )];
    };
    let mut defects: Vec<String> = ["header", "condition", "outcome"]
        .into_iter()
        .filter(|key| declared.get(key).is_none())
        .map(|key| format!("{name} declares no {key}"))
        .collect();
    let malformed: Vec<&str> = STRINGS
        .into_iter()
        .filter(|key| declared.get(key).is_some_and(|value| !nonempty(value)))
        .collect();
    defects.extend(
        malformed
            .iter()
            .map(|key| format!("{name} declares a {key} that is no nonempty string")),
    );
    if let Some(Value::String(outcome)) = declared.get("outcome")
        && !malformed.contains(&"outcome")
        && *outcome != "Sometimes"
        && *outcome != "Never"
    {
        defects.push(format!(
            "{name} declares outcome {}, not Sometimes or Never",
            outcome.repr()
        ));
    }
    if declared
        .get("base")
        .is_some_and(|base| *base != Value::Bool(true))
    {
        defects.push(format!("{name} declares a base that is not true"));
    }
    defects
}

/// One declared test whose name and members pass [`field_defects`].
struct Declared<'d> {
    condition: &'d Text,
    outcome: &'d Text,
    base: bool,
    drops_from: Option<&'d Text>,
    joint: Option<&'d Text>,
    redundant: bool,
}

impl<'d> Declared<'d> {
    fn new(declared: &'d Object) -> Self {
        let string = |key| match declared.get(key) {
            Some(Value::String(text)) => Some(text),
            _ => None,
        };
        Self {
            condition: string("condition").expect("field_defects found a condition"),
            outcome: string("outcome").expect("field_defects found an outcome"),
            base: declared.get("base").is_some(),
            drops_from: string("drops_from"),
            joint: string("joint"),
            redundant: declared.get("redundant").is_some(),
        }
    }

    fn never(&self) -> bool {
        *self.outcome == "Never"
    }

    fn sometimes(&self) -> bool {
        *self.outcome == "Sometimes"
    }
}

/// `relation_defects` gives the defects of `expected`'s tests, where `read(name)` returns a test's
/// litmus text in `form` or an error message. `relation_defects` returns one line for a malformed or
/// empty test
/// set, and all [`field_defects`] lines where field validation fails, before calling `read`.
/// Otherwise it returns the lines of each check in this order: the programs, each variant against its
/// base, each base and its variants in sorted order, a `joint` or `redundant` on a test that is no
/// `Never` variant, and a test without `drops_from` whose program is another test's with fence lines
/// removed. Sorted order is the order of the names' code points.
/// [`relation_defects`] reports one line per litmus condition mismatch.
pub fn relation_defects(
    expected: &Value,
    form: Form,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Vec<String> {
    let tests = match expected {
        Value::Object(expected) => expected.get("tests"),
        _ => None,
    };
    let Some(Value::Object(tests)) = tests else {
        return vec!["the declaration's tests are no object of test objects".to_owned()];
    };
    let mut objects = Vec::new();
    for (name, declared) in tests.iter() {
        let Value::Object(declared) = declared else {
            return vec!["the declaration's tests are no object of test objects".to_owned()];
        };
        objects.push((name, declared));
    }
    if objects.is_empty() {
        return vec!["the declaration declares no tests".to_owned()];
    }
    let defects: Vec<String> = objects
        .iter()
        .flat_map(|(name, declared)| field_defects(name, declared))
        .collect();
    if !defects.is_empty() {
        return defects;
    }
    let tests: Vec<(&str, Declared)> = objects
        .iter()
        .map(|(name, declared)| {
            let name = name.to_str().expect("field_defects found an ASCII name");
            (name, Declared::new(declared))
        })
        .collect();
    Relations::new(&tests).defects(form, read)
}

struct Relations<'t, 'd> {
    order: &'t [(&'t str, Declared<'d>)],
    tests: BTreeMap<&'t str, &'t Declared<'d>>,
    defects: Vec<String>,
}

impl<'t, 'd> Relations<'t, 'd> {
    fn new(order: &'t [(&'t str, Declared<'d>)]) -> Self {
        Self {
            order,
            tests: order.iter().map(|(name, test)| (*name, test)).collect(),
            defects: Vec::new(),
        }
    }

    fn declared(&self, name: &Text) -> Option<(&'t str, &'t Declared<'d>)> {
        let name = name.to_str()?;
        self.tests
            .get_key_value(name)
            .map(|(name, test)| (*name, *test))
    }

    fn defects(
        mut self,
        form: Form,
        read: &mut dyn FnMut(&str) -> Result<String, String>,
    ) -> Vec<String> {
        let mut programs: BTreeMap<&str, Program> = BTreeMap::new();
        for (name, declared) in self.order {
            let read =
                read(name).and_then(|text| program(&text, form).map_err(|error| error.to_string()));
            match read {
                Ok(read) => {
                    let wanted = declared.condition.to_str().map(compact);
                    if wanted.as_deref() != Some(read.condition.as_str()) {
                        self.defects.push(format!(
                            "{name} declares another condition than its litmus file states"
                        ));
                    }
                    programs.insert(name, read);
                }
                Err(error) => self
                    .defects
                    .push(format!("{name} has no readable litmus program: {error}")),
            }
        }
        let variants = self.variants(&programs);
        self.bases(&programs, &variants);
        self.strays(&variants);
        self.unnamed(&programs);
        self.defects
    }

    /// `variants` gives each base's variants, each with its dropped fences, that pass the variant
    /// rules.
    fn variants(
        &mut self,
        programs: &BTreeMap<&str, Program>,
    ) -> BTreeMap<&'t str, BTreeMap<&'t str, BTreeSet<Fence>>> {
        let mut variants: BTreeMap<&str, BTreeMap<&str, BTreeSet<Fence>>> = BTreeMap::new();
        for (name, declared) in self.order {
            let Some(base) = declared.drops_from else {
                continue;
            };
            if !programs.contains_key(name) {
                continue;
            }
            let Some((base, held)) = self.declared(base) else {
                self.defects.push(format!(
                    "{name} drops_from {}, which is no declared test",
                    base.repr()
                ));
                continue;
            };
            if !held.base {
                self.defects
                    .push(format!("{name} drops_from {base}, which declares no base"));
                continue;
            }
            let Some(base_program) = programs.get(base) else {
                continue;
            };
            if declared.condition != held.condition {
                self.defects.push(format!(
                    "{name} declares another condition than its base {base}"
                ));
                continue;
            }
            let Some(fences) = dropped(base_program, &programs[name]) else {
                self.defects
                    .push(format!("{name} is not {base} with fence lines removed"));
                continue;
            };
            variants.entry(base).or_default().insert(name, fences);
        }
        variants
    }

    fn bases(
        &mut self,
        programs: &BTreeMap<&str, Program>,
        variants: &BTreeMap<&str, BTreeMap<&str, BTreeSet<Fence>>>,
    ) {
        let empty = BTreeMap::new();
        for (base, base_program) in programs {
            let declared = self.tests[base];
            if !declared.base {
                continue;
            }
            let found = variants.get(base).unwrap_or(&empty);
            if !declared.never() {
                self.defects.push(format!(
                    "{base} is a base declared {}, not Never",
                    declared.outcome
                ));
            }
            let alone: BTreeSet<&Fence> = found
                .values()
                .filter(|drop| drop.len() == 1)
                .flatten()
                .collect();
            for (thread, position) in fence_lines(base_program) {
                if !alone.contains(&(thread.clone(), position)) {
                    self.defects.push(format!(
                        "no variant of {base} drops its {thread} fence at statement {position} alone"
                    ));
                }
            }
            if found.keys().all(|name| !self.tests[name].sometimes()) {
                self.defects
                    .push(format!("{base} has no Sometimes variant"));
            }
            for (name, drop) in found {
                let test = self.tests[name];
                if !test.never() {
                    continue;
                }
                if !test.redundant {
                    self.defects.push(format!(
                        "{name} is a Never variant with no redundant reason"
                    ));
                }
                let Some(joint) = test.joint else {
                    continue;
                };
                let held = joint.to_str().and_then(|joint| found.get_key_value(joint));
                let holds = held.is_some_and(|(joint, fences)| {
                    self.tests[joint].sometimes() && drop.is_subset(fences)
                });
                if !holds {
                    self.defects.push(format!(
                        "{name} names joint {}, which is no Sometimes variant of {base} dropping its fences",
                        joint.repr()
                    ));
                }
            }
        }
    }

    fn strays(&mut self, variants: &BTreeMap<&str, BTreeMap<&str, BTreeSet<Fence>>>) {
        let linked: BTreeSet<&str> = variants
            .values()
            .flat_map(BTreeMap::keys)
            .copied()
            .collect();
        for (name, declared) in &self.tests {
            let stray: Vec<&str> = [
                ("joint", declared.joint.is_some()),
                ("redundant", declared.redundant),
            ]
            .into_iter()
            .filter_map(|(key, held)| held.then_some(key))
            .collect();
            let unlinked = declared.drops_from.is_none();
            let sometimes_variant = linked.contains(name) && !declared.never();
            if !stray.is_empty() && (unlinked || sometimes_variant) {
                self.defects.push(format!(
                    "{name} declares {}, which only a Never variant carries",
                    stray.join(" and ")
                ));
            }
        }
    }

    fn unnamed(&mut self, programs: &BTreeMap<&str, Program>) {
        for (name, declared) in &self.tests {
            let Some(read) = programs.get(name).filter(|_| declared.drops_from.is_none()) else {
                continue;
            };
            let other = programs.iter().find(|(other, base)| {
                *other != name
                    && self.tests[*other].condition == declared.condition
                    && dropped(base, read).is_some()
            });
            if let Some((other, _)) = other {
                self.defects.push(format!(
                    "{name} is {other} with fence lines removed and names no drops_from"
                ));
            }
        }
    }
}

#[cfg(test)]
#[path = "relation_tests.rs"]
mod tests;
