//! A wildcard orders matches by path component. Recursive descent visits real directories; an explicit component can select a link.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, compiled, is_word};
use crate::json::Value;
use crate::text::Text;

use super::{End, Store, pattern::Pattern};

enum Selector {
    Recursive,
    Name(OsString),
    Match(Pattern),
}

fn optional<T>(result: io::Result<T>) -> Result<Option<T>, End> {
    match result {
        Ok(item) => Ok(Some(item)),
        Err(e)
            if matches!(
                e.raw_os_error(),
                Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::EACCES | libc::EPERM)
            ) =>
        {
            Ok(None)
        }
        Err(_) => Err(End::GlobIo),
    }
}

fn expand(top: &Path, entry: &Text) -> Result<Vec<Text>, End> {
    let os = entry.to_os().ok_or(End::PathEncoding)?;
    let path = Path::new(&os);
    if path.is_absolute() {
        return Err(End::AbsoluteGlob);
    }
    let selectors = path
        .components()
        .filter(|p| p.as_os_str() != ".")
        .map(|p| {
            let name = p.as_os_str();
            let bytes = name.as_bytes();
            if bytes == b"**" {
                Ok(Selector::Recursive)
            } else if bytes.windows(2).any(|s| s == b"**") {
                Err(End::GlobPattern)
            } else if bytes.iter().any(|&b| matches!(b, b'*' | b'?' | b'[')) {
                Ok(Selector::Match(Pattern::new(&Text::from_os(name))))
            } else {
                Ok(Selector::Name(name.into()))
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut matches = BTreeSet::new();
    let mut pending = vec![(PathBuf::new(), 0)];
    let mut visited = HashSet::new();
    if !optional(fs::metadata(top))?.is_some_and(|m| m.is_dir()) {
        return Ok(Vec::new());
    }
    while let Some((rel, i)) = pending.pop() {
        if !visited.insert((rel.clone(), i)) {
            continue;
        }
        let dir = top.join(&rel);
        let Some(selector) = selectors.get(i) else {
            let name = dir.file_name().map(|s| s.as_bytes()).unwrap_or_default();
            let name = name.strip_suffix(b"\n").unwrap_or(name);
            if ![b"_tests.rs".as_slice(), b"_bench.rs", b"_model.rs"]
                .iter()
                .any(|s| name.ends_with(s))
            {
                matches.insert(
                    rel.components()
                        .map(|p| Text::from_os(p.as_os_str()))
                        .collect::<Vec<_>>(),
                );
            }
            continue;
        };
        let last = i + 1 == selectors.len();
        if let Selector::Name(name) = selector {
            if optional(fs::metadata(dir.join(name)))?.is_some_and(|m| last || m.is_dir()) {
                pending.push((rel.join(name), i + 1));
            }
            continue;
        }
        if matches!(selector, Selector::Recursive) {
            pending.push((rel.clone(), i + 1));
        }
        if let Some(entries) = optional(fs::read_dir(dir))? {
            for next in entries {
                let Some(next) = optional(next)? else {
                    continue;
                };
                let name = next.file_name();
                match selector {
                    Selector::Recursive
                        if optional(next.file_type())?.is_some_and(|t| t.is_dir()) =>
                    {
                        pending.push((rel.join(name), i))
                    }
                    Selector::Match(pat)
                        if pat.matches(&Text::from_os(&name))
                            && (last
                                || optional(fs::metadata(next.path()))?
                                    .is_some_and(|m| m.is_dir())) =>
                    {
                        pending.push((rel.join(name), i + 1))
                    }
                    _ => (),
                }
            }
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
    pub fn visible(&mut self, path: &Text, header: &str) -> Result<Vec<Text>, End> {
        let mut parts = path.as_bytes().split(|&b| b == b'/');
        if parts.next() != Some(b"crates")
            || !parts.next().is_some_and(|s| !s.is_empty())
            || parts.next() != Some(b"src")
            || parts.next().is_none()
        {
            return Ok(vec![path.clone()]);
        }
        let os = path.to_os().ok_or(End::PathEncoding)?;
        let module: PathBuf = Path::new(&os).components().collect();
        let name = module.file_name().map(|n| n.as_bytes()).unwrap_or_default();
        let stem = name
            .iter()
            .rposition(|&b| b == b'.')
            .filter(|&i| i != 0 && i + 1 < name.len())
            .map_or(name, |i| &name[..i]);
        let parent = module.parent().unwrap_or(Path::new(""));
        let tree = if [b"mod".as_slice(), b"lib", b"main"].contains(&stem) {
            parent.to_owned()
        } else if stem != name {
            parent.join(std::ffi::OsStr::from_bytes(stem))
        } else {
            module.clone()
        };
        let header = crate::text::strip_str(header);
        let public = header
            .strip_prefix("pub")
            .is_some_and(|tail| !tail.chars().next().is_some_and(is_word));
        let dir = if !public {
            tree
        } else if SUPER.is_match(header) {
            tree.parent().unwrap_or(Path::new("")).to_owned()
        } else {
            module.components().take(3).collect()
        };
        let files = self.globbed(&[Value::String(Text::from_os(
            dir.join("**/*.rs").as_os_str(),
        ))])?;
        if public {
            Ok(files)
        } else {
            Ok(std::iter::once(path.clone())
                .chain(files.into_iter().filter(|f| f != path))
                .collect())
        }
    }

    pub fn globbed(&mut self, entries: &[Value]) -> Result<Vec<Text>, End> {
        let names = entries
            .iter()
            .map(|v| match v {
                Value::String(s) => Ok(s.clone()),
                _ => Err(End::GlobEntry),
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(hit) = self.globs.get(&names) {
            return Ok(hit.clone());
        }
        let mut files = Vec::new();
        for name in &names {
            if name.code_points().any(|c| c == 42) {
                files.extend(expand(&self.top, name)?);
            } else {
                files.push(name.clone());
            }
        }
        self.globs.insert(names, files.clone());
        Ok(files)
    }
}
