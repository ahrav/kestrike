//! The checker reads a receipt directory containing one directory of receipts per run and `fences/`.
//! The checker compares each run with the evidence directory of the same name under `runs/` beside the
//! receipt directory.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::chaos_contract::Checker;
use crate::chaos_contract::project::resolved;
use crate::chaos_contract::reads::{Refusal, memory, parsed, regular};
use crate::chaos_contract::run::Run;
use crate::chaos_contract::values::{Rows, as_dict, get, is_string, text};
use crate::chaos_judges::core::row_digest;
use crate::json::{self, Object, Text, Value};
use crate::ownership::{self, PathError};
use crate::python::{equal, hexdigest, str_of};
use crate::text::text;

/// The receipt reader reports errors of these classes as `cannot read receipts under`.
const CAUGHT: [&str; 6] = [
    "OSError",
    "ValueError",
    "UnicodeEncodeError",
    "UnicodeDecodeError",
    "JSONDecodeError",
    "RecursionError",
];

fn failed(error: io::Error) -> Refusal {
    Refusal::failed(text!("OSError: ", error.to_string()))
}

fn path_failed(error: PathError) -> Refusal {
    Refusal::failed(text!("OSError: ", error.error().to_string()))
}

fn is_link(path: &Path) -> Result<bool, Refusal> {
    ownership::is_link(path).map_err(path_failed)
}

fn is_dir(path: &Path) -> Result<bool, Refusal> {
    ownership::is_dir(path).map_err(path_failed)
}

fn is_file(path: &Path) -> Result<bool, Refusal> {
    ownership::is_file(path).map_err(path_failed)
}

/// `listing` gives a directory's entries in code point order of their names.
fn listing(directory: &Path) -> Result<Vec<(Text, PathBuf)>, Refusal> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(directory).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        entries.push((Text::from_os(&entry.file_name()), entry.path()));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(entries)
}

fn json_stem(name: &Text) -> Option<Text> {
    let (stem, suffix) = name.rpartition(b'.');
    (!stem.is_empty() && suffix == "json").then_some(stem)
}

/// `receipt_of` gives the file's `key` object with `run_id`, `started` and `judged` set from its `run`
/// object, `null` where `run` lacks the member.
fn receipt_of(doc: &Object) -> Object {
    let mut receipt = as_dict(get(doc, "key")).clone();
    let run = as_dict(get(doc, "run"));
    for name in ["run_id", "started", "judged"] {
        receipt.insert(name, get(run, name).clone());
    }
    receipt
}

fn caught(words: &Text) -> bool {
    let (class, _) = words.partition(b':');
    CAUGHT.iter().any(|name| class == *name)
}

impl Checker {
    /// `read_receipts` gives each run directory's run in the order of its name and the fence probes by
    /// stem, and marks duplicate usable live runs unusable, keeping the first run for each operation
    /// history in `str_of(started)` order.
    ///
    /// # Errors
    ///
    /// `read_receipts` reports `cannot read receipts under <argument>: <class>: <detail>` when
    /// `receipt_tree` raises an error whose class appears in [`CAUGHT`], with up to 200 code points of
    /// its detail. `read_receipts` propagates other refusals unchanged.
    pub fn read_receipts(&mut self) -> Result<(Vec<Run>, Rows), Refusal> {
        let given = self.args.receipts.clone().unwrap_or_default();
        let Some(name) = given.to_os() else {
            return Err(Refusal::failed(Text::from(
                "UnicodeEncodeError: the path holds a surrogate that no file name encodes",
            )));
        };
        let base = resolved(Path::new(&name))?;
        let (mut runs, probes) = self.receipt_tree(&base).map_err(|refusal| {
            match refusal.raised().filter(|words| caught(words)) {
                Some(words) => {
                    let (class, said) = words.partition(b':');
                    let said = Text::from_code_points(said.code_points().skip(1).take(200))
                        .expect("the code points of a text");
                    Refusal::fatal(text!(
                        "cannot read receipts under ",
                        given,
                        ": ",
                        class,
                        ": ",
                        said
                    ))
                }
                None => refusal,
            }
        })?;
        let mut order: Vec<usize> = (0..runs.len()).collect();
        order.sort_by_cached_key(|&at| str_of(&runs[at].started));
        let mut seen: HashMap<Text, Text> = HashMap::new();
        for at in order {
            let run = &mut runs[at];
            if !run.usable || !is_string(&run.mode, "live") {
                continue;
            }
            if let Some(first) = seen.get(&run.records) {
                let detail = text!(
                    "its operation history equals that of live run ",
                    first,
                    "; one run counts once"
                );
                run.usable = false;
                let id = run.id.clone();
                self.add(Some(&id), "duplicate-evidence", detail);
            }
            let run = &runs[at];
            seen.entry(run.records.clone())
                .or_insert_with(|| run.id.clone());
        }
        Ok((runs, probes))
    }

    fn receipt_tree(&mut self, base: &Path) -> Result<(Vec<Run>, Rows), Refusal> {
        let mut grouped: Vec<(Text, Vec<(Text, Object)>)> = Vec::new();
        let mut probes = Rows::default();
        for (name, entry) in listing(base)? {
            if is_link(&entry)? || !is_dir(&entry)? {
                let detail = "the receipt directory holds one directory per run and fences/";
                self.add(Some(&name), "unexpected-receipt-file", Text::from(detail));
                continue;
            }
            let fences = name == "fences";
            let mut found = Vec::new();
            for (file, path) in listing(&entry)? {
                let accepted = !is_link(&path)? && is_file(&path)?;
                let Some(stem) = json_stem(&file).filter(|_| accepted) else {
                    let detail =
                        "a receipt directory holds one <row>.json per judged row and nothing else";
                    let label = text!(name, "/", file);
                    self.add(Some(&label), "unexpected-receipt-file", Text::from(detail));
                    continue;
                };
                let data = regular(&path).map_err(Refusal::failed)?;
                let doc = match parsed(&data).map_err(memory)? {
                    Ok(Value::Object(doc)) => doc,
                    Ok(_) => Object::new(),
                    Err(error) => {
                        return Err(Refusal::failed(text!(
                            error.class(),
                            ": ",
                            error.to_string()
                        )));
                    }
                };
                found.push((stem, if fences { doc } else { receipt_of(&doc) }));
            }
            if fences {
                probes = found.into_iter().collect();
            } else {
                grouped.push((name, found));
            }
        }
        let mut runs = Vec::new();
        for (name, receipts) in grouped {
            runs.push(self.run_of(&name, receipts)?);
        }
        let parent = base.parent().unwrap_or(base);
        self.evidence(&parent.join("runs"), &mut runs)?;
        Ok((runs, probes))
    }

    /// `evidence` compares each run with the directory of its name under `directory`: the run's
    /// `run.json` with its scenario row, the directory's files with the run's evidence map, and the
    /// record's members with the run's. A run that passes takes the SHA-256 of its canonical history as
    /// its identity; `run-without-receipts` goes to each directory that no run names.
    ///
    /// # Errors
    ///
    /// `evidence` propagates listing and status errors and refusals from [`Files`] reads.
    ///
    /// [`Files`]: crate::chaos_contract::Files
    pub fn evidence(&mut self, directory: &Path, runs: &mut [Run]) -> Result<(), Refusal> {
        let mut present = HashMap::new();
        if is_dir(directory)? && !is_link(directory)? {
            for (name, path) in listing(directory)? {
                if is_dir(&path)? && !is_link(&path)? {
                    present.insert(name, path);
                }
            }
        }
        for run in runs.iter_mut() {
            run.records = Text::from(json::line_sorted(&run.evidence));
            let id = run.id.clone();
            let Some(folder) = present.get(&id) else {
                let detail = text!(
                    "no evidence directory runs/",
                    id,
                    "; a receipt counts with the evidence it names"
                );
                self.add(Some(&id), "receipts-without-run", detail);
                run.usable = false;
                continue;
            };
            let record = self
                .files
                .read_object(&folder.join("run.json"))?
                .map(|(record, _)| record);
            let named = record
                .as_ref()
                .map_or(Value::Null, |record| get(record, "scenario").clone());
            let row = self.scenarios.get(&str_of(&named)).cloned();
            if let (Some(record), Some(row)) = (&record, &row) {
                let digest = get(record, "scenario_row");
                if !text(digest) {
                    let detail = "run.json holds no scenario_row, the digest of the scenario row the run started with";
                    self.add(Some(&id), "malformed-run", Text::from(detail));
                    run.usable = false;
                } else if !equal(digest, &Value::String(Text::from(row_digest(row)))) {
                    let detail = text!(
                        "the row ",
                        str_of(get(row, "id")),
                        " differs from the row this run started with; a row that has a run \
                         changes only in status, so restore the row or retire the run with the owner"
                    );
                    self.add(Some(&id), "row-changed-after-run", detail);
                    run.usable = false;
                }
            }
            if !run.usable {
                continue;
            }
            let mut files = Object::new();
            for (name, path) in listing(folder)? {
                if is_link(&path)? || is_file(&path)? {
                    let digest = self.files.sha256_file(&path)?;
                    files.insert(
                        name,
                        digest.map_or(Value::Null, |digest| Value::String(Text::from(digest))),
                    );
                }
            }
            if !equal(&Value::Object(files), &run.evidence) {
                let detail = text!(
                    "the files under runs/",
                    id,
                    " differ from the evidence its receipts name"
                );
                self.add(Some(&id), "stale-receipt", detail);
                run.usable = false;
                continue;
            }
            let harness = run
                .receipts
                .iter()
                .next()
                .map_or(Value::Null, |(_, first)| get(first, "harness").clone());
            let named = [
                ("run_id", Value::String(id.clone())),
                ("scenario", run.scenario.clone()),
                ("mode", run.mode.clone()),
                ("defect", run.defect.clone()),
                ("system_build", run.system_build.clone()),
                ("started", run.started.clone()),
                ("harness", harness),
            ];
            let mut differs: Vec<&str> = named
                .iter()
                .filter(|(key, value)| {
                    record
                        .as_ref()
                        .is_none_or(|record| !equal(get(record, key), value))
                })
                .map(|(key, _)| *key)
                .collect();
            differs.sort_unstable();
            if !differs.is_empty() {
                let detail = text!(
                    "the receipts disagree with runs/",
                    id,
                    "/run.json on ",
                    differs.join(", ")
                );
                self.add(Some(&id), "inconsistent-receipts", detail);
                run.usable = false;
                continue;
            }
            if let Some(records) = self.history(&folder.join("history.jsonl"))? {
                run.records = records;
            }
        }
        let named: HashSet<&Text> = runs.iter().map(|run| &run.id).collect();
        let mut left: Vec<&Text> = present
            .keys()
            .filter(|name| !named.contains(name))
            .collect();
        left.sort();
        for name in left {
            let detail = "the evidence directory has no receipts; judge it, and remove a run only with the owner";
            self.add(Some(name), "run-without-receipts", Text::from(detail));
        }
        Ok(())
    }

    /// `history` hashes the history's nonblank lines with SHA-256 after serializing each in the compact
    /// sorted JSON form, joined by line feeds. `history` returns `None` if `Files::bytes` returns
    /// `None`, the file contains invalid UTF-8, or a nonblank line contains invalid JSON. It parses each
    /// nonblank line separately.
    ///
    /// # Errors
    ///
    /// `history` propagates errors from `Files::bytes` and returns a `Refusal` if the JSON reader fails
    /// to allocate memory.
    fn history(&mut self, path: &Path) -> Result<Option<Text>, Refusal> {
        let Some(data) = self.files.bytes(path)? else {
            return Ok(None);
        };
        let Ok(decoded) = String::from_utf8(data) else {
            return Ok(None);
        };
        let mut canonical = Vec::new();
        for line in Text::from(decoded).splitlines() {
            if line.strip().is_empty() {
                continue;
            }
            match parsed(line.as_bytes()).map_err(memory)? {
                Ok(value) => canonical.push(json::text_sorted(&value)),
                Err(_) => return Ok(None),
            }
        }
        Ok(Some(Text::from(hexdigest(canonical.join("\n").as_bytes()))))
    }
}

#[cfg(test)]
#[path = "receipt_files_tests.rs"]
mod tests;
