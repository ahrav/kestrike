//! `Checker` checks the ledger's shape, its fences, its invariant rows and each row's judge command.
//! Each method adds its findings through [`Checker::add`] in the order it reads the ledger.

use std::collections::HashSet;
use std::ffi::{CString, OsString};
use std::io;
use std::mem::MaybeUninit;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::chaos_contract::Checker;
use crate::chaos_contract::checker::given;
use crate::chaos_contract::locale;
use crate::chaos_contract::python_text;
use crate::chaos_contract::reads::Refusal;
use crate::chaos_contract::tools::{judge_files, judge_tool};
use crate::chaos_contract::values::{
    Parameters, Table, as_dict, as_list, get, inside, is_string, names, number, one_of, row_id,
    text,
};
use crate::classes::compiled;
use crate::json::{Integer, Text, Value};
use crate::ownership;
use crate::paths::pure_os;
use crate::python::{repr_3_9, str_3_9};
use crate::text::text;

/// `ID` matches one or more `[a-z0-9]+` segments joined by hyphens, with an optional final line feed;
/// an id with that line feed and the same segments without it are two ids.
pub static ID: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[a-z0-9]+(-[a-z0-9]+)*\n?\z"));
pub const KINDS: [&str; 4] = ["history", "threshold", "recovery", "state"];
pub const CONTROLS: [&str; 2] = ["seeded-defect", "seeded-evidence"];
const SECTIONS: [(&str, &str); 3] = [
    ("fences", "no-fences"),
    ("invariants", "no-invariants"),
    ("scenarios", "no-scenarios"),
];

/// `is_file` holds where the C library's `stat` finds a regular file at `path`, the call Python's
/// `Path.is_file` makes, which leaves an idle automount point unmounted. A path with a NUL and a
/// failure [`ownership::ignored`] names give `false`.
///
/// # Errors
///
/// `is_file` returns the `decided nothing` refusal for every other failure of `stat`.
fn is_file(path: &Path) -> Result<bool, Refusal> {
    let Ok(name) = CString::new(path.as_os_str().as_bytes()) else {
        return Ok(false);
    };
    let mut status = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is a NUL-terminated text that lives through the call, and `stat` writes one
    // `libc::stat` behind its second pointer, which points to storage of this frame.
    let failed = unsafe { libc::stat(name.as_ptr(), status.as_mut_ptr()) } != 0;
    if failed {
        let error = io::Error::last_os_error();
        return if ownership::ignored(&error) {
            Ok(false)
        } else {
            Err(Refusal::raised_by(&python_text::system_at(&error, path)))
        };
    }
    // SAFETY: `stat` returned 0, so it wrote the whole structure.
    let status = unsafe { status.assume_init() };
    Ok(status.st_mode & libc::S_IFMT == libc::S_IFREG)
}

/// `stands` holds where `file`, a relative path of ordinary components, names a regular file under
/// `root` through directories alone: `lstat` finds a directory at each component above the last
/// and a regular file at the last, as the build script requires of a file it hashes.
///
/// # Errors
///
/// `stands` returns the `decided nothing` refusal for a failure of `lstat` outside those
/// [`ownership::ignored`] names.
fn stands(root: &Path, file: &Text) -> Result<bool, Refusal> {
    let Some(file) = file.to_os() else {
        return Ok(false);
    };
    let below = Path::new(&file);
    let last = below.components().count().saturating_sub(1);
    let mut at = root.to_owned();
    for (index, component) in below.components().enumerate() {
        at.push(component);
        let kind = match std::fs::symlink_metadata(&at) {
            Ok(status) => status.file_type(),
            Err(error) if ownership::ignored(&error) => return Ok(false),
            Err(error) => return Err(Refusal::raised_by(&python_text::system_at(&error, &at))),
        };
        let fits = if index == last {
            kind.is_file()
        } else {
            kind.is_dir()
        };
        if !fits {
            return Ok(false);
        }
    }
    Ok(true)
}

impl Checker {
    /// Under `--root`, `judge` takes the first word of the command as a judge tool's name or as
    /// a path. A judge tool's name stands for the files of [`judge_files`]: `judge` appends the
    /// first of them that fails [`stands`] under the root, in parentheses, to the
    /// detail of `missing-judge-script`. If the first word is not a judge tool's name, `judge`
    /// treats that word as a repository-relative path: an invalid path produces `bad-judge-path`,
    /// and a valid path that fails the regular-file check produces `missing-judge-script`.
    ///
    /// # Errors
    ///
    /// `judge` returns the [`Refusal`] of [`is_file`] for the script or of [`stands`] for a file
    /// of the library.
    pub fn judge(&mut self, row: Option<&Text>, command: &Value) -> Result<(), Refusal> {
        let words = match command {
            Value::String(command) => command.split(),
            _ => Vec::new(),
        };
        let Some((script, rest)) = words.split_first() else {
            self.add(
                row,
                "missing-judge",
                Text::from("the row needs the command that decides it"),
            );
            return Ok(());
        };
        let tool = judge_tool(script);
        if !tool && !inside(&Value::String(script.clone())) {
            let detail = text!(
                repr_3_9(&Value::String(script.clone())),
                " must be a path inside the repository with no `..`"
            );
            self.add(row, "bad-judge-path", detail);
        } else if given(&self.args.root).is_some() {
            let mut detail = text!(script, " does not exist under --root");
            let missing = match (tool, self.root.as_ref()) {
                (true, root) => {
                    let mut absent = None;
                    for file in judge_files() {
                        let stands = match root {
                            Some(root) => stands(root, &file)?,
                            None => false,
                        };
                        if !stands {
                            absent = Some(file);
                            break;
                        }
                    }
                    absent.map(|file| detail = text!(detail, " (", file, ")"))
                }
                (false, Some(root)) => match locale::encode(script).ok() {
                    Some(script) => {
                        let script = OsString::from_vec(pure_os(script.as_bytes()));
                        (!is_file(&root.join(script))?).then_some(())
                    }
                    None => Some(()),
                },
                (false, None) => Some(()),
            };
            if missing.is_some() {
                self.add(row, "missing-judge-script", detail);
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
        let doc = std::mem::take(&mut self.doc);
        self.unknown(None, Table::Top, &doc);
        if !matches!(get(&doc, "schema"), Value::Integer(schema) if *schema == Integer::from(1u64))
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
        let mut seen: HashSet<Text> = HashSet::new();
        for (section, _) in SECTIONS {
            for row in as_list(get(&doc, section)) {
                let ident =
                    row_id(row).filter(|ident| ident.to_str().is_some_and(|id| ID.is_match(id)));
                match ident {
                    None => {
                        let label = str_3_9(get(as_dict(row), "id"));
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
                    Some(ident) => {
                        seen.insert(ident.clone());
                    }
                }
            }
        }
        self.doc = doc;
    }

    /// `fences` checks elements in document order and treats each non-object as an empty object.
    pub fn fences(&mut self) {
        let doc = std::mem::take(&mut self.doc);
        for raw in as_list(get(&doc, "fences")) {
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
        self.doc = doc;
    }

    /// `invariant_rows` checks each invariant row of the checker's map in its order.
    ///
    /// # Errors
    ///
    /// `invariant_rows` stops and returns the first [`Refusal`] from [`Checker::judge`].
    pub fn invariant_rows(&mut self) -> Result<(), Refusal> {
        let used: HashSet<Text> = self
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
