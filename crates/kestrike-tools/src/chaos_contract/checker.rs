//! The state of one check of a chaos contract: the ledger, the arguments, the findings in the order they
//! are added, and the rows each later check reads.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::PathBuf;

use crate::chaos_contract::locale;
use crate::chaos_contract::reads::Files;
use crate::chaos_contract::run::{Clock, Run, system_clock};
use crate::chaos_contract::values::{
    Parameters, Rows, Table, as_dict, get, number, out_of_range, rows_by_id, text,
};
use crate::json::{Object, Text, Value};
use crate::paths::pure_os;
use crate::python::repr_3_9;
use crate::text::text;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arguments {
    pub ledger: Option<Text>,
    pub root: Option<Text>,
    pub project: Option<Text>,
    pub receipts: Option<Text>,
    pub build: Option<Text>,
    pub freeze_commit: Option<Text>,
    pub frozen: Option<Text>,
}

pub(super) fn given(value: &Option<Text>) -> Option<&Text> {
    value.as_ref().filter(|value| !value.is_empty())
}

#[derive(Debug)]
pub struct Checker {
    pub(super) doc: Object,
    pub(super) args: Arguments,
    /// `root` is the argument in the pure POSIX form [`pure_os`] gives, and holds `None` for an absent or
    /// empty argument and for an argument that no file name encodes.
    pub(super) root: Option<PathBuf>,
    pub(super) findings: Vec<Text>,
    pub(super) invariants: Rows,
    pub(super) scenarios: Rows,
    /// A scenario's id and its summary, in the order the summaries are written.
    pub(super) summaries: Vec<(Text, Text)>,
    pub(super) frozen: Vec<Text>,
    /// The runs the receipts give, in the order they are read.
    pub(super) runs: Vec<Run>,
    /// The [`Files`] the checks ask for each digest, mode and record of the tree.
    pub(super) files: Files,
    /// The clock [`Checker::stamp`] reads.
    pub(super) clock: Clock,
}

impl Checker {
    pub fn new(doc: Object, args: Arguments) -> Self {
        let root = given(&args.root)
            .and_then(|root| locale::encode(root).ok())
            .map(|root| PathBuf::from(OsString::from_vec(pure_os(root.as_bytes()))));
        let invariants = rows_by_id(get(&doc, "invariants"));
        let scenarios = rows_by_id(get(&doc, "scenarios"));
        Self {
            doc,
            args,
            root,
            findings: Vec::new(),
            invariants,
            scenarios,
            summaries: Vec::new(),
            frozen: Vec::new(),
            runs: Vec::new(),
            files: Files::new(),
            clock: system_clock,
        }
    }

    pub fn findings(&self) -> &[Text] {
        &self.findings
    }

    pub fn doc(&self) -> &Object {
        &self.doc
    }

    pub fn args(&self) -> &Arguments {
        &self.args
    }

    pub fn root(&self) -> Option<&PathBuf> {
        self.root.as_ref()
    }

    pub fn invariants(&self) -> &Rows {
        &self.invariants
    }

    pub fn scenarios(&self) -> &Rows {
        &self.scenarios
    }

    pub fn summaries(&self) -> &[(Text, Text)] {
        &self.summaries
    }

    pub fn frozen(&self) -> &[Text] {
        &self.frozen
    }

    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    pub fn add(&mut self, row: Option<&Text>, code: &str, detail: Text) {
        let row = row
            .filter(|row| !row.is_empty())
            .cloned()
            .unwrap_or_else(|| Text::from("ledger"));
        self.findings.push(text!(row, ": ", code, ": ", detail));
    }

    /// `unknown` adds one `unknown-field` finding for each member of `value` that `table` does not name,
    /// in code point order of the names.
    pub fn unknown(&mut self, row: Option<&Text>, table: Table, value: &Object) {
        let mut extra: Vec<&Text> = value
            .iter()
            .map(|(name, _)| name)
            .filter(|name| !table.fields().iter().any(|field| **name == *field))
            .collect();
        extra.sort();
        for name in extra {
            let detail = text!(
                table.name(),
                " field ",
                repr_3_9(&Value::String(name.clone())),
                " is not part of the schema"
            );
            self.add(row, "unknown-field", detail);
        }
    }

    /// `parameters` checks a parameter object in document order: a member that
    /// [`Parameters::text_keys`] names holds [`text()`], and every other member is a [`number`] that
    /// satisfies the key's range check. For any other non-null `value`, `parameters` adds one
    /// `bad-parameter` finding.
    pub fn parameters(&mut self, row: Option<&Text>, which: Parameters, value: &Value) {
        let name = which.name();
        if !matches!(value, Value::Null | Value::Object(_)) {
            self.add(row, "bad-parameter", text!(name, " must be an object"));
        }
        for (key, item) in as_dict(value).iter() {
            let detail = if which.text_keys().iter().any(|text_key| *key == *text_key) {
                (!text(item)).then(|| text!(name, ".", key, " must be text"))
            } else if !number(item) {
                let keys = match which.text_keys() {
                    [] => "no field".to_owned(),
                    keys => keys.join(", "),
                };
                Some(text!(
                    name,
                    ".",
                    key,
                    " must be a number; only ",
                    keys,
                    " may hold text"
                ))
            } else {
                out_of_range(key, item).map(|sentence| text!(name, ".", key, " ", sentence))
            };
            if let Some(detail) = detail {
                self.add(row, "bad-parameter", detail);
            }
        }
    }
}

#[cfg(test)]
#[path = "checker_tests.rs"]
mod tests;
