//! The checker compares the ledger with its freeze: the rows with a frozen ledger, and for a freeze
//! commit, the frozen paths' files and the receipts' judge and harness members with that commit's
//! blobs: a file with its blob, a chaos tool with the blobs of its library.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use crate::chaos_contract::Checker;
use crate::chaos_contract::locale;
use crate::chaos_contract::project::yaml_list;
use crate::chaos_contract::python_text;
use crate::chaos_contract::reads::{
    BLOB_DEPTH, FROZEN_DEPTH, Refusal, blob_document, git, load_under, memory,
};
use crate::chaos_contract::tools::{PACKAGE, digest_line, library};
use crate::chaos_contract::values::{as_dict, as_list, get, inside, row_id, rows_by_id, under};
use crate::chaos_judges::core::row_digest;
use crate::environ::Environ;
use crate::json::{self, Object, Text, Value};
use crate::ownership;
use crate::paths::pure_os;
use crate::python::{equal, hexdigest, repr_3_9};
use crate::text::text;

fn system(error: ownership::PathError) -> Refusal {
    Refusal::raised_by(&python_text::system_at(error.error(), error.path()))
}

fn os(text: &Text) -> Result<OsString, Refusal> {
    locale::encode(text).map_err(|raised| Refusal::raised_by(&raised))
}

/// `below` joins the locale-encoded `path` to the pure-form `root`. An absolute `path` replaces
/// `root`.
///
/// # Errors
///
/// If locale encoding fails, `below` returns a `Refusal` reporting the `UnicodeEncodeError` for
/// the text the script encodes. For `root` equal to `.`, the script encodes `path` alone.
/// Otherwise it prefixes `path` with the decoded root, adding `/` only if the root lacks a
/// trailing `/`. The error's position counts the code points of that text.
fn below(root: &Path, path: &Text) -> Result<PathBuf, Refusal> {
    let raised = match locale::encode(path) {
        Ok(name) => return Ok(root.join(name)),
        Err(raised) => raised,
    };
    let above = root.as_os_str();
    let joined = if above == "." {
        path.clone()
    } else if above.as_bytes().ends_with(b"/") {
        text!(locale::decode(above), path)
    } else {
        text!(locale::decode(above), "/", path)
    };
    let raised = locale::encode(&joined).err().unwrap_or(raised);
    Err(Refusal::raised_by(&raised))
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

/// The frozen script under Python 3.9.25 walks a directory that stands this many levels below a
/// frozen entry where the directory holds no directory, and ends in a `RecursionError` where it
/// holds a directory or a link to one.
const WALK_DEPTH: usize = 992;

fn walked(
    directory: &Path,
    relative: &Text,
    level: usize,
    found: &mut BTreeSet<Text>,
) -> Result<(), Refusal> {
    let Ok(listing) = std::fs::read_dir(directory) else {
        return Ok(());
    };
    let Ok(entries) = listing.collect::<Result<Vec<_>, _>>() else {
        return Ok(());
    };
    let mut folders = Vec::new();
    for entry in entries {
        let path = entry.path();
        let name = locale::decode(&entry.file_name());
        let inner = if *relative == "." {
            name
        } else {
            text!(relative, "/", name)
        };
        let folder = entry.file_type().is_ok_and(|kind| {
            kind.is_dir()
                || (kind.is_symlink()
                    && std::fs::metadata(&path).is_ok_and(|status| status.is_dir()))
        });
        if folder && level >= WALK_DEPTH {
            return Err(Refusal::failed(Text::from(
                "RecursionError: maximum recursion depth exceeded while calling a Python object",
            )));
        }
        if folder && !ownership::is_link(&path).map_err(system)? {
            folders.push((path, inner));
        } else {
            found.insert(inner);
        }
    }
    for (path, inner) in folders {
        if !std::fs::symlink_metadata(&path).is_ok_and(|status| status.is_symlink()) {
            walked(&path, &inner, level + 1, found)?;
        }
    }
    Ok(())
}

/// `Listed` holds the mode and the object id of one path of the freeze commit's tree listing.
struct Listed {
    mode: Text,
    id: Text,
}

impl Checker {
    /// `freeze` reads the baseline from the file `frozen` names when the argument is nonempty.
    /// Otherwise it reads and parses the ledger at the freeze commit and then compares the frozen
    /// paths with that commit, so a refusal of the ledger's read comes before every frozen-path
    /// finding. It then compares the ledger's rows and exclusions with the baseline.
    ///
    /// # Errors
    ///
    /// `freeze` propagates refusals from baseline reads, Git, [`Checker::relative`], and the status
    /// calls and reads of the frozen paths' comparison.
    pub fn freeze(&mut self, environ: &Environ) -> Result<(), Refusal> {
        let baseline = match self.args.frozen.clone().filter(|frozen| !frozen.is_empty()) {
            Some(frozen) => load_under(&frozen, FROZEN_DEPTH)?.0,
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
        self.args
            .freeze_commit
            .clone()
            .unwrap_or_else(|| Text::from("None"))
    }

    fn git_root(&self) -> Result<PathBuf, Refusal> {
        self.root.clone().ok_or_else(|| {
            Refusal::failed(Text::from("UnicodeEncodeError: surrogates not allowed"))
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
        let absent = || {
            Refusal::failed(Text::from(
                "TypeError: expected str, bytes or os.PathLike object, not NoneType",
            ))
        };
        let ledger = self.relative(self.args.ledger.as_ref().ok_or_else(absent)?)?;
        let project = self.relative(self.args.project.as_ref().ok_or_else(absent)?)?;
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
        if resolved != commit || why.is_some() {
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
        let baseline = match blob_document(&blob, BLOB_DEPTH).map_err(memory)? {
            Ok(Value::Object(baseline)) => baseline,
            Ok(_) => Object::new(),
            Err(error) => {
                return Err(Refusal::fatal(text!(
                    ledger,
                    " at ",
                    commit,
                    " is not JSON: ",
                    error.class
                )));
            }
        };
        self.frozen_paths(environ, &root, &ledger, &project)?;
        Ok(baseline)
    }

    /// `frozen_paths` compares the files on disk under the freeze commit's frozen paths with the
    /// commit's blobs and modes, passing over the ledger and each entry reached through a symbolic
    /// link, and compares each judge and harness digest a usable run's receipt records with the
    /// SHA-256 of the commit's blob at its path, or for a chaos tool's name with the digest
    /// [`frozen_build`] computes from the commit's blobs of the tool's library. It returns after the
    /// `no-frozen-paths` finding where
    /// every path of the commit's project file lies outside the repository. [`Checker::baseline`]
    /// calls it with `ledger` and `project` relative to `root` after it checks the commit's id.
    ///
    /// # Errors
    ///
    /// `frozen_paths` refuses a project file Git cannot show, a tab-containing listing record of
    /// fewer than three words and a path no file name encodes, and propagates refusals from Git, a
    /// status call and the reads of [`Files`].
    ///
    /// [`Files`]: crate::chaos_contract::Files
    fn frozen_paths(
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
        let blobs = parsed(&listing)?;
        for entry in &paths {
            if !blobs
                .keys()
                .any(|path| under(path, std::slice::from_ref(entry)))
            {
                let detail = text!(
                    "the entry matches no file at ",
                    commit,
                    ", so it freezes nothing"
                );
                self.add(Some(entry), "frozen-path-empty", detail);
            }
        }
        let mut every: BTreeSet<Text> = blobs.keys().cloned().collect();
        let mut unread: Vec<Text> = Vec::new();
        for (entry, encoded) in paths.iter().zip(&entries) {
            let pure = pure_os(encoded.as_bytes());
            let parts: Vec<&[u8]> = if pure == b"." {
                Vec::new()
            } else {
                pure.split(|&byte| byte == b'/').collect()
            };
            // `names` and `parts` use the same component indices. Findings use `entry`'s
            // spelling for displayed paths. Both `git ls-tree` and filesystem lookups use the
            // encoded paths.
            let spelled = entry.to_os().unwrap_or_default();
            let named = pure_os(spelled.as_bytes());
            let names: Vec<&[u8]> = named.split(|&byte| byte == b'/').collect();
            let mut through = None;
            for at in 1..parts.len() {
                let above = parts[..at].join(&b'/');
                if ownership::is_link(&root.join(OsStr::from_bytes(&above))).map_err(system)? {
                    let shown = names[..at.min(names.len())].join(&b'/');
                    through = Some(Text::from_os(OsStr::from_bytes(&shown)));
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
            let target = if pure == b"." {
                root.to_path_buf()
            } else {
                root.join(OsStr::from_bytes(&pure))
            };
            let bytes = spelled.as_bytes();
            let kept = &bytes[..bytes
                .iter()
                .rposition(|&byte| byte != b'/')
                .map_or(0, |at| at + 1)];
            let stripped = Text::from_os(OsStr::from_bytes(kept));
            let link = ownership::is_link(&target).map_err(system)?;
            if link && !blobs.contains_key(&stripped) {
                let detail = text!(
                    "the frozen directory is now a symbolic link, so it differs from ",
                    commit
                );
                self.add(Some(&stripped), "frozen-path-changed", detail);
                unread.push(entry.clone());
                continue;
            }
            if link || ownership::is_file(&target).map_err(system)? {
                every.insert(stripped);
                continue;
            }
            walked(
                &target,
                &Text::from_os(OsStr::from_bytes(&named)),
                0,
                &mut every,
            )?;
        }
        for path in every {
            if path == *ledger || under(&path, &unread) {
                continue;
            }
            let file = below(root, &path)?;
            let frozen = blobs.get(&path);
            let like = frozen.map_or_else(Text::new, |frozen| frozen.id.clone());
            let wanted = frozen.map_or_else(
                || Text::from("absent at the freeze"),
                |frozen| frozen.id.clone(),
            );
            let differs = Text::from(self.files.blob_id(&file, &like)?) != wanted
                || Some(Text::from(self.files.tree_mode(&file)?))
                    != frozen.map(|frozen| frozen.mode.clone());
            if differs {
                let detail = text!("the file differs from ", commit);
                self.add(Some(&path), "frozen-path-changed", detail);
            }
        }
        let mut digests: BTreeMap<Text, Value> = BTreeMap::new();
        let mut builds: BTreeMap<&'static str, Option<Value>> = BTreeMap::new();
        let mut unfrozen: BTreeSet<(Text, &str)> = BTreeSet::new();
        let mut stale: Vec<(Text, Text)> = Vec::new();
        for run in self.runs.iter().filter(|run| run.usable) {
            for (stem, receipt) in run.receipts.iter() {
                for kind in ["judge", "harness"] {
                    for (path, digest) in as_dict(get(receipt, kind)).iter() {
                        let known = match (digests.get(path), library(path), blobs.get(path)) {
                            (Some(known), _, _) => known.clone(),
                            (None, Some(library), _) => {
                                let built = match builds.get(library) {
                                    Some(built) => built.clone(),
                                    None => {
                                        let built = frozen_build(
                                            environ, root, &commit_os, &blobs, library,
                                        )?;
                                        builds.insert(library, built.clone());
                                        built
                                    }
                                };
                                let Some(known) = built else {
                                    unfrozen.insert((path.clone(), kind));
                                    continue;
                                };
                                known
                            }
                            (None, None, None) => {
                                unfrozen.insert((path.clone(), kind));
                                continue;
                            }
                            (None, None, Some(frozen)) => {
                                let id = os(&frozen.id)?;
                                let words =
                                    [OsStr::new("cat-file"), OsStr::new("blob"), id.as_os_str()];
                                let known = match git(environ, root, &words)? {
                                    Ok(data) => Value::String(Text::from(hexdigest(&data))),
                                    Err(_) => Value::Null,
                                };
                                digests.insert(path.clone(), known.clone());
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

/// `parsed` reads the records of an `ls-tree -r -z` listing into a map from each path to its mode
/// and object id. It passes over a record that holds no tab, and a later record of a path takes
/// the place of an earlier one.
///
/// # Errors
///
/// `parsed` propagates the refusal [`listed`] gives for a record of fewer than three words.
fn parsed(listing: &[u8]) -> Result<BTreeMap<Text, Listed>, Refusal> {
    let mut blobs = BTreeMap::new();
    for record in listing.split(|&byte| byte == 0) {
        let record = Text::from_os(OsStr::from_bytes(record));
        if !record.contains(&Text::from("\t")) {
            continue;
        }
        let (path, mode, id) = listed(&record)?;
        blobs.insert(path, Listed { mode, id });
    }
    Ok(blobs)
}

/// `frozen_build` computes the build digest of `library` at the freeze `commit`. It lists the whole
/// package at that commit, so the hashed files are those [`listed_files`] selects from the commit's
/// own entries, a regular file being an entry whose mode starts with `100`. It reads each selected
/// file's blob by the object id `blobs` holds for it, the listing under the frozen paths, at the
/// file's path below the repository's top, and hashes it before it reads the next: the lock file's
/// blob as the closure of the tools package and the workflow's as the launcher's pin line, by
/// [`digest_line`], and every other blob whole. It gives `None`
/// where the commit holds no hashed file in the library's directory or `blobs` holds no entry of a
/// selected file, and `null` where Git cannot list the package, the listing holds an entry the
/// build script stops at, the commit holds an entry at or below a path of `judges::absent`, the
/// entry of a selected file in `blobs` is no regular file, Git cannot read a blob or the
/// projection refuses the lock file's or the workflow's blob.
///
/// [`listed_files`]: crate::judges::listed_files
fn frozen_build(
    environ: &Environ,
    root: &Path,
    commit: &OsStr,
    blobs: &BTreeMap<Text, Listed>,
    library: &str,
) -> Result<Option<Value>, Refusal> {
    let absent: Vec<Text> = crate::judges::absent(library)
        .unwrap_or_default()
        .iter()
        .map(|path| Text::from(crate::judges::below_top(path)))
        .collect();
    let places: Vec<OsString> = absent.iter().map(os).collect::<Result<_, _>>()?;
    let mut words = vec![
        OsStr::new("ls-tree"),
        OsStr::new("-r"),
        OsStr::new("-z"),
        commit,
        OsStr::new("--"),
        OsStr::new(PACKAGE),
    ];
    words.extend(places.iter().map(OsString::as_os_str));
    let Ok(listing) = git(environ, root, &words)? else {
        return Ok(Some(Value::Null));
    };
    let package = parsed(&listing)?;
    if package.keys().any(|listed| under(listed, &absent)) {
        return Ok(Some(Value::Null));
    }
    let files = match frozen_files(&package, library) {
        Ok(files) => files,
        Err(error) if error.unhashed() => return Ok(None),
        Err(_) => return Ok(Some(Value::Null)),
    };
    let mut lines = String::new();
    for path in &files {
        let named = Text::from(crate::judges::below_top(path));
        let Some(frozen) = blobs.get(&named) else {
            return Ok(None);
        };
        if !frozen.mode.as_bytes().starts_with(b"100") {
            return Ok(Some(Value::Null));
        }
        let id = os(&frozen.id)?;
        let words = [OsStr::new("cat-file"), OsStr::new("blob"), id.as_os_str()];
        let Some(line) = git(environ, root, &words)?
            .ok()
            .and_then(|data| digest_line(path, &data))
        else {
            return Ok(Some(Value::Null));
        };
        lines.push_str(&line);
    }
    Ok(Some(Value::String(Text::from(hexdigest(lines.as_bytes())))))
}

/// `frozen_files` gives the hashed paths of `library` in `package`, the listing of the whole
/// package at the freeze commit, relative to the package's directory.
fn frozen_files(
    package: &BTreeMap<Text, Listed>,
    library: &str,
) -> Result<Vec<String>, crate::judges::TreeError> {
    let prefix = format!("{PACKAGE}/");
    let tree = package.iter().filter_map(|(path, listed)| {
        let below = path.as_bytes().strip_prefix(prefix.as_bytes())?;
        Some((below, listed.mode.as_bytes().starts_with(b"100")))
    });
    crate::judges::listed_files(library, tree)
}

#[cfg(test)]
#[path = "freeze_tests.rs"]
mod tests;
