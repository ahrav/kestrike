//! The checker reads a receipt directory containing one directory of receipts per run and `fences/`.
//! The checker compares each run with the evidence directory of the same name under `runs/` beside the
//! receipt directory.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::chaos_contract::Checker;
use crate::chaos_contract::locale;
use crate::chaos_contract::python_text::{SYSTEM_CLASSES, system_at};
use crate::chaos_contract::reads::{
    CHECK_LINKS, EVIDENCE_ROW_DEPTH, RECEIPT_DEPTH, RECORD_DEPTH, Refusal, document, memory,
    resolved, row_digest_under, text_at, unread,
};
use crate::chaos_contract::run::Run;
use crate::chaos_contract::values::{Rows, as_dict, get, is_string, text};
use crate::json::{self, Object, Text, Value};
use crate::ownership::{self, PathError};
use crate::python::{equal, hex, str_3_9};
use crate::text::{strip_str, text};
use sha2::{Digest as _, Sha256};

pub(crate) fn evidence_root(receipts: &Path) -> std::path::PathBuf {
    receipts.parent().unwrap_or(receipts).join("runs")
}

/// The receipt reader reports errors of these classes and of [`SYSTEM_CLASSES`] as `cannot read
/// receipts under`.
const CAUGHT: [&str; 5] = [
    "ValueError",
    "UnicodeEncodeError",
    "UnicodeDecodeError",
    "JSONDecodeError",
    "RecursionError",
];

fn failed(path: &Path, error: &io::Error) -> Refusal {
    Refusal::raised_by(&system_at(error, path))
}

fn path_failed(error: PathError) -> Refusal {
    failed(error.path(), error.error())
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

fn entries(directory: &Path) -> Result<Vec<(Text, PathBuf)>, Refusal> {
    let mut entries = Vec::new();
    let failed = |error: io::Error| failed(directory, &error);
    for entry in fs::read_dir(directory).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        // Python addresses a listed entry by the bytes its codec encodes the decoded name to.
        // Every status call, digest and read of the entry uses that one path, and the listed
        // bytes where the codec refuses the name.
        let name = locale::decode(&entry.file_name());
        let path = match locale::encode(&name) {
            Ok(spelled) => directory.join(spelled),
            Err(_) => entry.path(),
        };
        entries.push((name, path));
    }
    Ok(entries)
}

/// `listing` gives a directory's entries in code point order of their names.
fn listing(directory: &Path) -> Result<Vec<(Text, PathBuf)>, Refusal> {
    let mut entries = entries(directory)?;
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

fn caught(words: &Text) -> Option<(Text, Text)> {
    let (class, said) = words.partition(b':');
    CAUGHT
        .iter()
        .chain(&SYSTEM_CLASSES)
        .any(|name| class == *name)
        .then_some((class, said))
}

impl Checker {
    /// `read_receipts` gives each run directory's run in the order of its name and the fence probes by
    /// stem, and marks duplicate usable live runs unusable, keeping the first run for each operation
    /// history in the order of Python's `str` of `started`.
    ///
    /// # Errors
    ///
    /// `read_receipts` reports `cannot read receipts under <argument>: <class>: <detail>` when
    /// `receipt_tree` raises an error whose class appears in [`CAUGHT`] or in [`SYSTEM_CLASSES`],
    /// with up to 200 code points of its detail. `read_receipts` propagates other refusals unchanged.
    pub fn read_receipts(&mut self) -> Result<(Vec<Run>, Rows), Refusal> {
        let given = self.args.receipts.clone().unwrap_or_default();
        let name = locale::encode(&given).map_err(|raised| Refusal::raised_by(&raised))?;
        let base = resolved(Path::new(&name), CHECK_LINKS)?;
        // The script holds the resolved base as text, so each system call under it names the
        // bytes the codec encodes that text to, which differ from a link target's own bytes where
        // the codec decodes two byte sequences to one text.
        let spelled = locale::encode(&locale::decode(base.as_os_str()))
            .map_err(|raised| Refusal::raised_by(&raised));
        let read = spelled.and_then(|base| self.receipt_tree(Path::new(&base)));
        let (mut runs, probes) =
            read.map_err(|refusal| match refusal.raised().and_then(caught) {
                Some((class, said)) => {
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
            })?;
        let mut order: Vec<usize> = (0..runs.len()).collect();
        order.sort_by_cached_key(|&at| str_3_9(&runs[at].started));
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
                self.add(Some(&run.id), "duplicate-evidence", detail);
            } else {
                seen.insert(run.records.clone(), run.id.clone());
            }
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
                let raised = |raised| Refusal::raised_by(&raised);
                let source = text_at(path.as_os_str()).map_err(raised)?;
                let doc = match document(&source, RECEIPT_DEPTH).map_err(memory)? {
                    Ok(Value::Object(doc)) => doc,
                    Ok(_) => Object::new(),
                    Err(error) => return Err(raised(error)),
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
        self.evidence(&evidence_root(base), &mut runs)?;
        Ok((runs, probes))
    }

    /// `evidence` compares each run with the directory of its name under `directory`, the evidence root
    /// `runs` that its findings name: the run's `run.json` with its scenario row, the directory's files
    /// with the run's evidence map, and the record's members with the run's. Each run's identity is the
    /// sorted JSON text of its evidence map, and a run that passes takes the SHA-256 of its canonical
    /// history in its place where [`history`] gives one; `run-without-receipts` goes to each directory
    /// that no run names.
    ///
    /// # Errors
    ///
    /// `evidence` propagates listing and status errors and refusals from [`Files`] reads.
    ///
    /// [`Files`]: crate::chaos_contract::Files
    fn evidence(&mut self, directory: &Path, runs: &mut [Run]) -> Result<(), Refusal> {
        let mut present = HashMap::new();
        if is_dir(directory)? && !is_link(directory)? {
            for (name, path) in entries(directory)? {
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
            let scenario = record
                .as_ref()
                .map_or(Value::Null, |record| get(record, "scenario").clone());
            let row = self.scenarios.get(&str_3_9(&scenario)).cloned();
            if let (Some(record), Some(row)) = (&record, &row) {
                let digest = get(record, "scenario_row");
                if !text(digest) {
                    let detail = "run.json holds no scenario_row, the digest of the scenario row the run started with";
                    self.add(Some(&id), "malformed-run", Text::from(detail));
                    run.usable = false;
                } else if !equal(
                    digest,
                    &Value::String(Text::from(row_digest_under(row, EVIDENCE_ROW_DEPTH)?)),
                ) {
                    let detail = text!(
                        "the row ",
                        str_3_9(get(row, "id")),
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
            let members = [
                ("run_id", Value::String(id.clone())),
                ("scenario", run.scenario.clone()),
                ("mode", run.mode.clone()),
                ("defect", run.defect.clone()),
                ("system_build", run.system_build.clone()),
                ("started", run.started.clone()),
                ("harness", harness),
            ];
            let mut differs: Vec<&str> = members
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
            if let Some(records) = history(&folder.join("history.jsonl"))? {
                run.records = records;
            }
        }
        let claimed: HashSet<&Text> = runs.iter().map(|run| &run.id).collect();
        let mut left: Vec<&Text> = present
            .keys()
            .filter(|name| !claimed.contains(name))
            .collect();
        left.sort();
        for name in left {
            let detail = "the evidence directory has no receipts; judge it, and remove a run only with the owner";
            self.add(Some(name), "run-without-receipts", Text::from(detail));
        }
        Ok(())
    }
}

/// `history` reads the file `path` names, following links, and hashes its nonblank lines with
/// SHA-256 after serializing each in the compact sorted JSON form, joined by line feeds. `history`
/// returns `None` for a failed read, for invalid UTF-8, and for a nonblank line that [`document`]
/// refuses under [`RECORD_DEPTH`].
///
/// # Errors
///
/// `history` returns a `Refusal` if the file's read or the JSON reader fails to allocate memory.
fn history(path: &Path) -> Result<Option<Text>, Refusal> {
    let decoded = match text_at(path.as_os_str()).map_err(unread) {
        Ok(decoded) => decoded,
        Err(Ok(refusal)) => return Err(refusal),
        Err(Err(_)) => return Ok(None),
    };
    let decoded = Text::from(decoded);
    let whole = decoded.to_str().unwrap_or_default();
    let mut digest = Sha256::new();
    let mut separator: &[u8] = b"";
    for range in decoded.line_ranges() {
        let line = &whole[range];
        if strip_str(line).is_empty() {
            continue;
        }
        let Ok(value) = document(line, RECORD_DEPTH).map_err(memory)? else {
            return Ok(None);
        };
        digest.update(separator);
        digest.update(json::text_sorted(&value));
        separator = b"\n";
    }
    Ok(Some(Text::from(hex(&digest.finalize()))))
}

#[cfg(test)]
#[path = "receipt_files_tests.rs"]
mod tests;
