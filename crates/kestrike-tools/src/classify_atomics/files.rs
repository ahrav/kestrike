//! Directory lookup uses filesystem bytes. Matching and ordering use the code points of each path component.

use super::{End, Store, pattern::Pattern};
use crate::classes::{SPACE, compiled, is_word};
use crate::json::Value;
use crate::text::Text;
use regex::Regex;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::{fs, io};

const GLOB_DEPTH: usize = 128;

fn depth_end(entry: &Text) -> End {
    End::GlobDepth(crate::text::text!(
        "glob ",
        entry,
        " reaches the depth limit of ",
        GLOB_DEPTH.to_string()
    ))
}

enum Selector {
    Recursive,
    Name(Text),
    Match(Pattern),
}

fn components(path: &Text) -> Vec<Text> {
    let mut parts = Vec::new();
    let mut name = Text::new();
    for code in path.code_points() {
        if code == 47 {
            parts.push(std::mem::take(&mut name));
        } else {
            name.push_code_point(code).expect("an input code point");
        }
    }
    parts.push(name);
    parts
}

fn io_end(path: &Path, error: io::Error) -> End {
    End::GlobIo {
        path: path.to_owned(),
        kind: error.kind(),
        errno: error.raw_os_error(),
    }
}

pub(super) fn status<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(item) => Ok(Some(item)),
        Err(e)
            if matches!(
                e.raw_os_error(),
                Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::EBADF)
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

static EXCLUDED: LazyLock<Regex> = LazyLock::new(|| compiled(r"_(?:tests|bench|model)\.rs\n?\z"));
fn selectors(entry: &Text) -> Result<Vec<Selector>, End> {
    if entry.as_bytes().starts_with(b"/") {
        return Err(End::AbsoluteGlob);
    }
    components(entry)
        .into_iter()
        .filter(|p| !p.is_empty() && p != &".")
        .enumerate()
        .map(|(i, p)| {
            if i + 1 >= GLOB_DEPTH {
                return Err(depth_end(entry));
            }
            let bytes = p.as_bytes();
            if bytes == b"**" {
                Ok(Selector::Recursive)
            } else if bytes.windows(2).any(|s| s == b"**") {
                Err(End::GlobPattern)
            } else if bytes.iter().any(|&b| matches!(b, b'*' | b'?' | b'[')) {
                Pattern::new(&p).map(Selector::Match)
            } else {
                Ok(Selector::Name(p))
            }
        })
        .collect()
}

fn step(
    selector: &Selector,
    path: &Path,
    kind: io::Result<Option<fs::FileType>>,
    name: &Text,
    i: usize,
    last: bool,
) -> io::Result<Option<usize>> {
    if let Selector::Match(pat) = selector
        && last
    {
        return Ok(pat.matches(name).then_some(i + 1));
    }
    let Some(kind) = kind? else {
        return Ok(None);
    };
    let dir = if kind.is_symlink() {
        status(fs::metadata(path))?.is_some_and(|m| m.is_dir())
    } else {
        kind.is_dir()
    };
    Ok(match selector {
        Selector::Recursive if dir && !kind.is_symlink() => Some(i),
        Selector::Match(pat) if dir && pat.matches(name) => Some(i + 1),
        _ => None,
    })
}

struct Listed {
    path: PathBuf,
    kind: io::Result<Option<fs::FileType>>,
}

/// Pending siblings retain names and type results so descent releases the parent listing's descriptor.
fn listing(dir: &Path, probe_type: bool) -> io::Result<std::vec::IntoIter<Listed>> {
    let entries = fs::read_dir(dir)?
        .map(|entry| {
            let entry = entry?;
            Ok(Listed {
                path: entry.path(),
                kind: if probe_type {
                    status(entry.file_type())
                } else {
                    Ok(None)
                },
            })
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(entries.into_iter())
}

enum Work {
    Select(Vec<Text>, PathBuf, usize),
    Open(Vec<Text>, PathBuf, usize),
    Entries(Vec<Text>, usize, std::vec::IntoIter<Listed>),
}

fn next_entry(
    entries: &mut std::vec::IntoIter<Listed>,
    selectors: &[Selector],
    i: usize,
) -> Result<Option<(Text, PathBuf, usize)>, End> {
    for Listed { path, kind } in entries {
        let name = Text::from_os(path.file_name().expect("a directory entry has a basename"));
        match step(
            &selectors[i],
            &path,
            kind,
            &name,
            i,
            i + 1 == selectors.len(),
        ) {
            Ok(Some(index)) => return Ok(Some((name, path, index))),
            Ok(None) => (),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => break,
            Err(e) => return Err(io_end(&path, e)),
        }
    }
    Ok(None)
}

fn expand(top: &Path, entry: &Text) -> Result<Vec<Text>, End> {
    let selectors = selectors(entry)?;
    if !status(fs::metadata(top))
        .map_err(|e| io_end(top, e))?
        .is_some_and(|m| m.is_dir())
    {
        return Ok(Vec::new());
    }
    let mut matches = BTreeSet::new();
    let mut pending = vec![Work::Select(Vec::new(), top.to_owned(), 0)];
    // Multiple recursive selectors can reach one directory at the same selector by several paths.
    let mut visited = (selectors
        .iter()
        .filter(|s| matches!(s, Selector::Recursive))
        .count()
        > 1)
    .then(HashSet::new);
    while let Some(work) = pending.pop() {
        let (rel, dir, i) = match work {
            Work::Select(rel, dir, i) => (rel, dir, i),
            Work::Open(rel, dir, i) => {
                let probe_type =
                    i + 1 < selectors.len() || matches!(selectors[i], Selector::Recursive);
                match listing(&dir, probe_type) {
                    Ok(entries) => pending.push(Work::Entries(rel, i, entries)),
                    Err(e) if e.kind() == io::ErrorKind::PermissionDenied => (),
                    Err(e) => return Err(io_end(&dir, e)),
                }
                continue;
            }
            Work::Entries(rel, i, mut entries) => {
                if let Some((name, path, index)) = next_entry(&mut entries, &selectors, i)? {
                    let mut child = rel.clone();
                    child.push(name);
                    pending.push(Work::Entries(rel, i, entries));
                    pending.push(Work::Select(child, path, index));
                }
                continue;
            }
        };
        if i < selectors.len() && rel.len() >= GLOB_DEPTH {
            return Err(depth_end(entry));
        }
        if visited
            .as_mut()
            .is_some_and(|v| !v.insert((rel.clone(), i)))
        {
            continue;
        }
        let Some(selector) = selectors.get(i) else {
            let excluded = rel.last().map_or_else(
                || Text::from_os(top.file_name().unwrap_or_default()),
                Clone::clone,
            );
            if !EXCLUDED.is_match(&excluded.to_string()) {
                matches.insert(rel);
            }
            continue;
        };
        let last = i + 1 == selectors.len();
        if let Selector::Name(name) = selector {
            let Some(os) = name.to_os().filter(|_| !name.as_bytes().contains(&0)) else {
                continue;
            };
            let path = dir.join(os);
            let found = match status(fs::metadata(&path)) {
                Ok(found) => found,
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => continue,
                Err(e) => return Err(io_end(&path, e)),
            };
            if found.is_some_and(|m| last || m.is_dir()) {
                let mut child = rel;
                child.push(name.clone());
                pending.push(Work::Select(child, path, i + 1));
            }
            continue;
        }
        if matches!(selector, Selector::Recursive) {
            // The suffix at this directory can fail before the first child directory is probed.
            pending.push(Work::Open(rel.clone(), dir.clone(), i));
            pending.push(Work::Select(rel, dir, i + 1));
        } else {
            pending.push(Work::Open(rel, dir, i));
        }
    }
    Ok(matches
        .into_iter()
        .map(|parts| {
            if parts.is_empty() {
                Text::from(".")
            } else {
                Text::join("/", &parts)
            }
        })
        .collect())
}

static SUPER: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"^pub{SPACE}*\({SPACE}*super{SPACE}*\)")));

impl Store {
    /// Private declarations reach their module tree, `pub(super)` the parent tree, and other public forms the crate.
    pub fn visible(&mut self, path: &Text, header: &str) -> Result<Vec<Text>, End> {
        let parts = components(path);
        let [crates, name, src, _, ..] = parts.as_slice() else {
            return Ok(vec![path.clone()]);
        };
        if crates != &"crates" || name.is_empty() || src != &"src" {
            return Ok(vec![path.clone()]);
        }
        let header = crate::text::strip_str(header);
        let parent = SUPER.is_match(header);
        if !parent
            && header
                .strip_prefix("pub")
                .is_some_and(|tail| !tail.chars().next().is_some_and(is_word))
        {
            let mut tree = parts[..3].to_vec();
            tree.push(Text::from("**/*.rs"));
            return Ok(self
                .globbed(&[Value::String(Text::join("/", &tree))])?
                .to_vec());
        }
        let mut tree = {
            let mut tree: Vec<_> = parts
                .into_iter()
                .filter(|s| !s.is_empty() && s != &".")
                .collect();
            let leaf = tree.pop().expect("the crate source path has a component");
            let (prefix, ext) = leaf.rpartition(b'.');
            let stem = if prefix.is_empty() || ext.is_empty() {
                leaf
            } else {
                prefix
            };
            if !["mod", "lib", "main"].iter().any(|s| stem == *s) {
                tree.push(stem);
            }
            tree
        };
        if parent {
            tree.pop();
        }
        tree.push(Text::from("**/*.rs"));
        let files = self.globbed(&[Value::String(Text::join("/", &tree))])?;
        if parent {
            Ok(files.to_vec())
        } else {
            Ok(std::iter::once(path.clone())
                .chain(files.iter().filter(|f| *f != path).cloned())
                .collect())
        }
    }

    /// Stars expand in component order. A lookup assumes stable directory entries between a status check
    /// and a directory open by name. The store caches a successful listing for the life of the census.
    pub fn globbed(&mut self, entries: &[Value]) -> Result<Arc<[Text]>, End> {
        if entries
            .iter()
            .any(|v| matches!(v, Value::Object(_) | Value::Array(_)))
        {
            return Err(End::GlobEntry);
        }
        let key: Option<Vec<_>> = entries
            .iter()
            .map(|v| match v {
                Value::String(s) => Some(s.clone()),
                _ => None,
            })
            .collect();
        if let Some(names) = &key
            && names.iter().all(|s| !s.as_bytes().contains(&b'*'))
        {
            return Ok(key.expect("all entries are literal names").into());
        }
        if let Some(hit) = key.as_ref().and_then(|k| self.globs.get(k)) {
            return Ok(hit.clone());
        }
        let mut files = Vec::new();
        for entry in entries {
            let Value::String(name) = entry else {
                return Err(End::GlobEntry);
            };
            if name.as_bytes().contains(&b'*') {
                files.extend(expand(&self.top, name)?);
            } else {
                files.push(name.clone());
            }
        }
        let files: Arc<[Text]> = files.into();
        self.globs.insert(
            key.expect("every expanded entry is text"),
            Arc::clone(&files),
        );
        Ok(files)
    }
}
