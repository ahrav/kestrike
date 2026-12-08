//! `Checker` checks the ledger's shape, its fences, its invariant rows and each row's judge command.
//! Each method adds its findings through [`Checker::add`] in the order it reads the ledger.

use std::io;
use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;

use crate::chaos_contract::Checker;
use crate::chaos_contract::reads::Refusal;
use crate::chaos_contract::values::{
    Parameters, Table, as_dict, as_list, get, inside, names, number, row_id, text,
};
use crate::classes::compiled;
use crate::json::{Integer, Text, Value};
use crate::python::{equal, str_of};
use crate::text::text;

pub static ID: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[a-z0-9]+(-[a-z0-9]+)*\n?\z"));
pub const KINDS: [&str; 4] = ["history", "threshold", "recovery", "state"];
pub const CONTROLS: [&str; 2] = ["seeded-defect", "seeded-evidence"];
const SECTIONS: [(&str, &str); 3] = [
    ("fences", "no-fences"),
    ("invariants", "no-invariants"),
    ("scenarios", "no-scenarios"),
];

fn is_string(value: &Value, wanted: &str) -> bool {
    matches!(value, Value::String(found) if *found == wanted)
}

fn one_of(value: &Value, words: &[&str]) -> bool {
    words.iter().any(|word| is_string(value, word))
}

/// `is_file` follows links and holds for a regular file. A missing name, a name below a file, a link
/// loop and a path no file name encodes give false.
///
/// # Errors
///
/// `is_file` returns `Ok(false)` for `InvalidInput`, `ENOENT`, `ENOTDIR`, `EBADF` and `ELOOP`, and
/// returns every other error of the status call.
fn is_file(path: Option<PathBuf>) -> Result<bool, io::Error> {
    let Some(path) = path else {
        return Ok(false);
    };
    match std::fs::metadata(&path) {
        Ok(status) => Ok(status.is_file()),
        Err(error)
            if error.kind() == io::ErrorKind::InvalidInput
                || matches!(
                    error.raw_os_error(),
                    Some(libc::ENOENT | libc::ENOTDIR | libc::EBADF | libc::ELOOP)
                ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

impl Checker {
    /// `judge` checks a row's judge command: its first word, the script, is a path inside the
    /// repository and, when `root` is set, resolves to a regular file under `root`. `judge` flags the
    /// first later word that names an invariant or scenario other than `row`.
    ///
    /// # Errors
    ///
    /// `judge` returns a [`Refusal`] if [`is_file`] returns an error for the script.
    pub fn judge(&mut self, row: Option<&Text>, command: &Value) -> Result<(), Refusal> {
        let Value::String(command) = command.clone() else {
            self.add(
                row,
                "missing-judge",
                Text::from("the row needs the command that decides it"),
            );
            return Ok(());
        };
        let words = command.split();
        let Some((script, rest)) = words.split_first() else {
            self.add(
                row,
                "missing-judge",
                Text::from("the row needs the command that decides it"),
            );
            return Ok(());
        };
        if !inside(&Value::String(script.clone())) {
            let detail = text!(
                script.repr(),
                " must be a path inside the repository with no `..`"
            );
            self.add(row, "bad-judge-path", detail);
        } else if let Some(root) = self.root.clone() {
            let found = is_file(script.to_os().map(|script| root.join(script)))
                .map_err(|error| Refusal::failed(text!("OSError: ", error.to_string())))?;
            if !found {
                self.add(
                    row,
                    "missing-judge-script",
                    text!(script, " does not exist under --root"),
                );
            }
        }
        let other = rest.iter().find(|word| {
            row != Some(*word) && (self.invariants.contains(word) || self.scenarios.contains(word))
        });
        if let Some(other) = other.cloned() {
            let detail = text!(
                "the judge command names the row ",
                other,
                ", so its receipts can never be this row's"
            );
            self.add(row, "judge-names-another-row", detail);
        }
        Ok(())
    }

    /// `shape` checks the top level: its members, `schema` as the integer 1, `system`, the three
    /// sections, and each row's id across all three sections.
    pub fn shape(&mut self) {
        let doc = self.doc.clone();
        self.unknown(None, Table::Top, &doc);
        let schema = get(&doc, "schema");
        if !matches!(schema, Value::Integer(_))
            || !equal(schema, &Value::Integer(Integer::from(1u64)))
        {
            self.add(
                None,
                "bad-schema",
                Text::from("schema must be the integer 1"),
            );
        }
        if !text(get(&doc, "system")) {
            self.add(
                None,
                "bad-schema",
                Text::from("system must name the enrolled system"),
            );
        }
        for (section, code) in SECTIONS {
            if as_list(get(&doc, section)).is_empty() {
                self.add(None, code, text!(section, " must hold at least one row"));
            }
        }
        let mut seen: Vec<Text> = Vec::new();
        for (section, _) in SECTIONS {
            for row in as_list(get(&doc, section)) {
                let ident =
                    row_id(row).filter(|ident| ident.to_str().is_some_and(|id| ID.is_match(id)));
                match ident {
                    None => {
                        let label = str_of(get(as_dict(row), "id"));
                        let label = Text::from_code_points(label.code_points().take(40))
                            .expect("the code points of a text");
                        let detail = text!(
                            "a ",
                            section,
                            " id must be lowercase words joined by hyphens"
                        );
                        self.add(Some(&label), "bad-id", detail);
                    }
                    Some(ident) if seen.contains(ident) => {
                        self.add(
                            Some(ident),
                            "duplicate-id",
                            Text::from("the id is used by another row"),
                        );
                    }
                    Some(ident) => seen.push(ident.clone()),
                }
            }
        }
    }

    /// `fences` checks elements in document order and treats each non-object as an empty object.
    pub fn fences(&mut self) {
        for raw in as_list(get(&self.doc.clone(), "fences")) {
            let row = as_dict(raw);
            let ident = row_id(raw);
            self.unknown(ident, Table::Fence, row);
            let probe = as_dict(get(row, "probe"));
            self.unknown(ident, Table::Probe, probe);
            if !text(get(row, "text")) || !text(get(row, "enforced_by")) {
                let detail = "a fence states what is out of reach and which boundary enforces it";
                self.add(ident, "missing-fence", Text::from(detail));
            }
            if !["command", "expect", "identity"]
                .iter()
                .all(|key| text(get(probe, key)))
            {
                let detail = "a fence needs a probe: identity (a command that prints who the campaign runs as), \
                              command (the forbidden action) and expect (text of its refusal)";
                self.add(ident, "missing-fence-probe", Text::from(detail));
            }
        }
    }

    /// `invariant_rows` checks each invariant row of the checker's map in its order.
    ///
    /// # Errors
    ///
    /// `invariant_rows` stops and returns the first [`Refusal`] from [`Checker::judge`].
    pub fn invariant_rows(&mut self) -> Result<(), Refusal> {
        let used: Vec<Text> = self
            .scenarios
            .iter()
            .flat_map(|(_, row)| names(get(row, "invariants")).into_iter().cloned())
            .collect();
        for (ident, row) in self.invariants.clone().iter() {
            let at = Some(ident);
            self.unknown(at, Table::Invariant, row);
            let property = as_dict(get(row, "property"));
            let source = as_dict(get(property, "source"));
            self.unknown(at, Table::Property, property);
            self.unknown(at, Table::Source, source);
            if !text(get(property, "text")) {
                let detail = "the invariant needs its text in the owner's words";
                self.add(at, "missing-property", Text::from(detail));
            }
            if !is_string(get(property, "agreed"), "owner") {
                let detail = "an invariant enters the ledger when the owner agreed to it";
                self.add(at, "bad-agreed", Text::from(detail));
            }
            if !text(get(source, "kind")) || !text(get(source, "ref")) {
                let detail = "property.source needs kind and ref: where the agreement is recorded";
                self.add(at, "missing-source", Text::from(detail));
            }
            let kind = get(row, "kind");
            if !one_of(kind, &KINDS) {
                self.add(
                    at,
                    "bad-kind",
                    text!("kind must be one of ", KINDS.join(", ")),
                );
            }
            self.judge(at, get(row, "judge"))?;
            let threshold = as_dict(get(row, "threshold"));
            self.parameters(at, Parameters::Threshold, get(row, "threshold"));
            let measured = text(get(threshold, "measured"))
                && threshold.iter().any(|(_, value)| number(value));
            if one_of(kind, &["threshold", "recovery"]) && !measured {
                let detail = "a threshold or recovery invariant needs the owner's number and where it is measured";
                self.add(at, "missing-threshold", Text::from(detail));
            }
            if !text(get(row, "oracle")) {
                let detail =
                    "say where the expected result comes from, apart from the system under test";
                self.add(at, "missing-oracle", Text::from(detail));
            }
            let witness = as_dict(get(row, "witness"));
            self.parameters(at, Parameters::Witness, get(row, "witness"));
            if !text(get(witness, "check")) || !text(get(witness, "expect")) {
                let detail =
                    "witness needs check and expect: what shows the check ran on real data";
                self.add(at, "missing-witness", Text::from(detail));
            }
            let control = as_dict(get(row, "control"));
            self.unknown(at, Table::Control, control);
            let scenario = get(control, "scenario");
            let checks_this = match scenario {
                Value::String(scenario) => self
                    .scenarios
                    .get(scenario)
                    .is_some_and(|scenario| names(get(scenario, "invariants")).contains(&ident)),
                _ => false,
            };
            if !one_of(get(control, "kind"), &CONTROLS)
                || !["how", "expect"].iter().all(|key| text(get(control, key)))
            {
                let detail = "control needs kind (seeded-defect or seeded-evidence), how, scenario and expect: \
                              a known-bad case this judge must report as broken";
                self.add(at, "missing-control", Text::from(detail));
            } else if is_string(get(control, "kind"), "seeded-defect")
                && !text(get(control, "defect"))
            {
                let detail =
                    "a seeded-defect control names its defect, as the harness's switch spells it";
                self.add(at, "missing-control", Text::from(detail));
            } else if !checks_this {
                let detail = "control.scenario must name a scenario that checks this invariant";
                self.add(at, "bad-control-scenario", Text::from(detail));
            }
            if !used.contains(ident) {
                self.add(
                    at,
                    "unused-invariant",
                    Text::from("no scenario checks this invariant"),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;
