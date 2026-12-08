//! The checker compares the ledger with its freeze: the rows with a frozen ledger, and for a freeze
//! commit, the frozen paths' files and the receipts' judge and harness files with that commit's blobs.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use crate::chaos_contract::Checker;
use crate::chaos_contract::project::yaml_list;
use crate::chaos_contract::reads::{Refusal, git, load, memory, parsed};
use crate::chaos_contract::values::{as_dict, as_list, get, inside, row_id, rows_by_id, under};
use crate::chaos_judges::core::row_digest;
use crate::environ::Environ;
use crate::json::{self, Object, Text, Value};
use crate::ownership;
use crate::paths::pure_os;
use crate::python::{equal, hexdigest, repr_3_9};
use crate::text::text;

fn system(error: ownership::PathError) -> Refusal {
    Refusal::failed(text!("OSError: ", error.error().to_string()))
}

fn os(text: &Text) -> Result<OsString, Refusal> {
    text.to_os().ok_or_else(|| {
        Refusal::failed(Text::from(
            "UnicodeEncodeError: the path holds a surrogate that no file name encodes",
        ))
    })
}

/// `listed` reads one record of `ls-tree -z` as the path behind its first tab, its first word as the
/// mode and its third word as the object id, words cut at Python's white space over the whole record.
///
/// # Errors
///
/// `IndexError` for a record of fewer than three words.
fn listed(record: &Text) -> Result<(Text, Text, Text), Refusal> {
    let words = record.split();
    let (_, path) = record.partition(b'\t');
    match words.as_slice() {
        [mode, _, id, ..] => Ok((path, mode.clone(), id.clone())),
        _ => Err(Refusal::failed(Text::from(
            "IndexError: list index out of range",
        ))),
    }
}

/// `walked` appends relative paths to `found` for non-directory entries and directory symlinks. It
/// recurses only into non-symlink directories. Directories that `read_dir` cannot open contribute
/// nothing.
fn walked(directory: &Path, relative: &[u8], found: &mut Vec<Vec<u8>>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let path = entry.path();
        let mut inner = if relative == b"." {
            Vec::new()
        } else {
            [relative, b"/"].concat()
        };
        inner.extend_from_slice(name.as_bytes());
        let is_dir = std::fs::metadata(&path).is_ok_and(|status| status.is_dir());
        let is_link = std::fs::symlink_metadata(&path).is_ok_and(|status| status.is_symlink());
        if !is_dir || is_link {
            found.push(inner.clone());
        }
        if is_dir && !is_link {
            walked(&path, &inner, found);
        }
    }
}

impl Checker {
    /// `freeze` reads the baseline from the file named by `frozen` when the argument is nonempty, or
    /// otherwise from the ledger at the freeze commit after [`Checker::frozen_paths`], and compares the
    /// ledger's rows and exclusions with it.
    ///
    /// # Errors
    ///
    /// `freeze` propagates refusals from baseline reads, Git, and [`Checker::relative`].
    pub fn freeze(&mut self, environ: &Environ) -> Result<(), Refusal> {
        let baseline = match self.args.frozen.clone().filter(|frozen| !frozen.is_empty()) {
            Some(frozen) => load(&frozen)?.0,
            None => self.baseline(environ)?,
        };
        for key in ["schema", "system"] {
            if !equal(get(&baseline, key), get(&self.doc, key)) {
                self.add(
                    None,
                    "frozen-ledger-changed",
                    text!(key, " differs from the frozen ledger"),
                );
            }
        }
        for section in ["fences", "invariants", "scenarios"] {
            let mut now: Vec<Option<(Text, Object)>> = rows_by_id(get(&self.doc, section))
                .iter()
                .cloned()
                .map(Some)
                .collect();
            for raw in as_list(get(&baseline, section)) {
                let old = as_dict(raw);
                let ident = row_id(raw).cloned();
                let key = ident.clone().unwrap_or_default();
                let new = now
                    .iter_mut()
                    .find(|slot| slot.as_ref().is_some_and(|(name, _)| *name == key))
                    .and_then(Option::take);
                match new {
                    None => {
                        let detail = text!("the ", section, " row existed at the freeze");
                        self.add(ident.as_ref(), "frozen-row-removed", detail);
                    }
                    Some((_, new)) if row_digest(old) != row_digest(&new) => {
                        let detail = Text::from("a frozen row changes only in status");
                        self.add(ident.as_ref(), "frozen-row-changed", detail);
                    }
                    Some(_) => {}
                }
            }
            for (ident, row) in now.into_iter().flatten() {
                if section != "scenarios" || row.get("parent").is_none() {
                    let detail = text!(
                        "a ",
                        section,
                        " row added after the freeze goes to the owner; only a derived scenario with a parent may be added"
                    );
                    self.add(Some(&ident), "unfrozen-row", detail);
                }
            }
        }
        let kept: Vec<String> = as_list(get(&self.doc, "excluded"))
            .iter()
            .map(json::line_sorted)
            .collect();
        for entry in as_list(get(&baseline, "excluded")) {
            if !kept.contains(&json::line_sorted(entry)) {
                let detail = text!(
                    repr_3_9(get(as_dict(entry), "property")),
                    " was listed at the freeze"
                );
                self.add(
                    Some(&Text::from("excluded")),
                    "frozen-exclusion-removed",
                    detail,
                );
            }
        }
        Ok(())
    }

    fn commit(&self) -> Text {
        self.args.freeze_commit.clone().unwrap_or_default()
    }

    fn git_root(&self) -> Result<PathBuf, Refusal> {
        self.root.clone().ok_or_else(|| {
            Refusal::failed(Text::from(
                "UnicodeEncodeError: the path holds a surrogate that no file name encodes",
            ))
        })
    }

    /// # Errors
    ///
    /// `baseline` stops at the first refusal. In order, it checks for a missing root, a ledger or
    /// project file outside the root, a commit Git does not name by the same full id, a ledger Git
    /// cannot show, and a ledger blob that is no JSON.
    fn baseline(&mut self, environ: &Environ) -> Result<Object, Refusal> {
        if !self.args.root.as_ref().is_some_and(|root| !root.is_empty()) {
            return Err(Refusal::fatal(Text::from("--freeze-commit needs --root")));
        }
        let ledger = self.relative(&self.args.ledger.clone().unwrap_or_default())?;
        let project = self.relative(&self.args.project.clone().unwrap_or_default())?;
        if ledger.is_empty() || project.is_empty() {
            return Err(Refusal::fatal(Text::from(
                "--freeze-commit needs the ledger and the project file inside --root",
            )));
        }
        let commit = self.commit();
        let root = self.git_root()?;
        let wanted = os(&text!(commit, "^{commit}"))?;
        let words = [
            OsStr::new("rev-parse"),
            OsStr::new("--verify"),
            OsStr::new("--end-of-options"),
            wanted.as_os_str(),
        ];
        let (resolved, why) = match git(environ, &root, &words)? {
            Ok(out) => (Text::from_os(OsStr::from_bytes(&out)).strip(), None),
            Err(reason) => (Text::new(), Some(reason)),
        };
        if resolved != commit {
            let mut line = text!(commit, " is no commit of this repository");
            if let Some(why) = why {
                line = text!(line, ": ", why);
            }
            return Err(Refusal::fatal(line));
        }
        let shown = os(&text!(commit, ":./", ledger))?;
        let Ok(blob) = git(environ, &root, &[OsStr::new("show"), shown.as_os_str()])? else {
            return Err(Refusal::fatal(text!(
                "cannot read ",
                ledger,
                " at ",
                commit
            )));
        };
        let baseline = match parsed(&blob).map_err(memory)? {
            Ok(Value::Object(baseline)) => baseline,
            Ok(_) => Object::new(),
            Err(error) => {
                return Err(Refusal::fatal(text!(
                    ledger,
                    " at ",
                    commit,
                    " is not JSON: ",
                    error.class()
                )));
            }
        };
        self.frozen_paths(environ, &root, &ledger, &project)?;
        Ok(baseline)
    }

    /// `frozen_paths` compares the files on disk under the freeze commit's frozen paths with the
    /// commit's blobs and modes, and each judge and harness file a usable run's receipt names with the
    /// SHA-256 of the commit's blob at its path.
    ///
    /// # Errors
    ///
    /// `frozen_paths` propagates refusals from Git, a status call and the reads of [`Files`].
    ///
    /// [`Files`]: crate::chaos_contract::Files
    pub fn frozen_paths(
        &mut self,
        environ: &Environ,
        root: &Path,
        ledger: &Text,
        project: &Text,
    ) -> Result<(), Refusal> {
        let commit = self.commit();
        let shown = os(&text!(commit, ":./", project))?;
        let Ok(blob) = git(environ, root, &[OsStr::new("show"), shown.as_os_str()])? else {
            return Err(Refusal::fatal(text!(
                "cannot read ",
                project,
                " at ",
                commit
            )));
        };
        let mut paths = Vec::new();
        for entry in yaml_list(
            &Text::from_os(OsStr::from_bytes(&blob)),
            "frozen_paths",
            None,
        ) {
            if inside(&Value::String(entry.clone())) {
                paths.push(entry);
            } else {
                let detail = text!(
                    project,
                    " at ",
                    commit,
                    " lists a path outside the repository"
                );
                self.add(Some(&entry), "frozen-path-outside-root", detail);
            }
        }
        if paths.is_empty() {
            let detail = text!(project, " at ", commit, " lists no frozen path");
            self.add(Some(&Text::from("project")), "no-frozen-paths", detail);
            return Ok(());
        }
        let commit_os = os(&commit)?;
        let entries: Vec<OsString> = paths.iter().map(os).collect::<Result<_, _>>()?;
        let mut words = vec![
            OsStr::new("ls-tree"),
            OsStr::new("-r"),
            OsStr::new("-z"),
            commit_os.as_os_str(),
            OsStr::new("--"),
        ];
        words.extend(entries.iter().map(OsString::as_os_str));
        let listing = git(environ, root, &words)?.unwrap_or_default();
        let mut blobs: Vec<(Text, Text, Text)> = Vec::new();
        for record in listing.split(|&byte| byte == 0) {
            let record = Text::from_os(OsStr::from_bytes(record));
            if !record.contains(&Text::from("\t")) {
                continue;
            }
            let (path, mode, id) = listed(&record)?;
            match blobs.iter_mut().find(|(name, _, _)| *name == path) {
                Some(slot) => *slot = (path, mode, id),
                None => blobs.push((path, mode, id)),
            }
        }
        let listed_at = |path: &Text| blobs.iter().find(|(name, _, _)| name == path);
        for entry in &paths {
            if !blobs
                .iter()
                .any(|(path, _, _)| under(path, std::slice::from_ref(entry)))
            {
                let detail = text!(
                    "the entry matches no file at ",
                    commit,
                    ", so it freezes nothing"
                );
                self.add(Some(entry), "frozen-path-empty", detail);
            }
        }
        let mut present: Vec<Text> = Vec::new();
        let mut unread: Vec<Text> = Vec::new();
        for entry in &paths {
            let pure = pure_os(os(entry)?.as_bytes());
            let parts: Vec<&[u8]> = if pure == b"." {
                Vec::new()
            } else {
                pure.split(|&byte| byte == b'/').collect()
            };
            let mut through = None;
            for at in 1..parts.len() {
                let above = parts[..at].join(&b'/');
                if ownership::is_link(&root.join(OsStr::from_bytes(&above))).map_err(system)? {
                    through = Some(Text::from_os(OsStr::from_bytes(&above)));
                    break;
                }
            }
            if let Some(through) = through {
                let detail = text!(
                    through,
                    " is a symbolic link, so the entry is no longer the frozen tree"
                );
                self.add(Some(entry), "frozen-path-changed", detail);
                unread.push(entry.clone());
                continue;
            }
            let target = root.join(OsStr::from_bytes(&pure));
            let bytes = entry.as_bytes();
            let kept = &bytes[..bytes
                .iter()
                .rposition(|&byte| byte != b'/')
                .map_or(0, |at| at + 1)];
            let stripped = Text::from_os(OsStr::from_bytes(kept));
            let link = ownership::is_link(&target).map_err(system)?;
            if link && listed_at(&stripped).is_none() {
                let detail = text!(
                    "the frozen directory is now a symbolic link, so it differs from ",
                    commit
                );
                self.add(Some(&stripped), "frozen-path-changed", detail);
                unread.push(entry.clone());
                continue;
            }
            if link || ownership::is_file(&target).map_err(system)? {
                present.push(stripped);
                continue;
            }
            let mut found = Vec::new();
            walked(&target, &pure, &mut found);
            present.extend(
                found
                    .iter()
                    .map(|path| Text::from_os(OsStr::from_bytes(path))),
            );
        }
        let mut every: Vec<Text> = blobs
            .iter()
            .map(|(path, _, _)| path.clone())
            .chain(present)
            .collect();
        every.sort();
        every.dedup();
        for path in every {
            if path == *ledger || under(&path, &unread) {
                continue;
            }
            let file = root.join(os(&path)?);
            let (like, mode) = listed_at(&path).map_or((Text::new(), None), |(_, mode, id)| {
                (id.clone(), Some(mode.clone()))
            });
            let wanted = listed_at(&path).map_or_else(
                || Text::from("absent at the freeze"),
                |(_, _, id)| id.clone(),
            );
            let differs = Text::from(self.files.blob_id(&file, &like)?) != wanted
                || Some(Text::from(self.files.tree_mode(&file)?)) != mode;
            if differs {
                let detail = text!("the file differs from ", commit);
                self.add(Some(&path), "frozen-path-changed", detail);
            }
        }
        let mut digests: Vec<(Text, Value)> = Vec::new();
        let mut unfrozen: Vec<(Text, &str)> = Vec::new();
        let mut stale: Vec<(Text, Text)> = Vec::new();
        for run in self.runs.iter().filter(|run| run.usable) {
            for (stem, receipt) in run.receipts.iter() {
                for kind in ["judge", "harness"] {
                    for (path, digest) in as_dict(get(receipt, kind)).iter() {
                        let Some((_, _, id)) = listed_at(path) else {
                            unfrozen.push((path.clone(), kind));
                            continue;
                        };
                        let known = match digests.iter().find(|(name, _)| name == path) {
                            Some((_, known)) => known.clone(),
                            None => {
                                let id = os(id)?;
                                let words =
                                    [OsStr::new("cat-file"), OsStr::new("blob"), id.as_os_str()];
                                let known = match git(environ, root, &words)? {
                                    Ok(data) => Value::String(Text::from(hexdigest(&data))),
                                    Err(_) => Value::Null,
                                };
                                digests.push((path.clone(), known.clone()));
                                known
                            }
                        };
                        if !equal(&known, digest) {
                            let detail = text!(
                                stem,
                                ": ",
                                path,
                                " differed from ",
                                commit,
                                " when it produced the receipt"
                            );
                            stale.push((run.id.clone(), detail));
                        }
                    }
                }
            }
        }
        for (id, detail) in stale {
            self.add(Some(&id), "stale-receipt", detail);
        }
        unfrozen.sort();
        unfrozen.dedup();
        for (path, kind) in unfrozen {
            let detail = text!(
                "a receipt names this file as its ",
                kind,
                " and ",
                commit,
                " froze no such file"
            );
            self.add(Some(&path), &format!("{kind}-not-frozen"), detail);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "freeze_tests.rs"]
mod tests;
