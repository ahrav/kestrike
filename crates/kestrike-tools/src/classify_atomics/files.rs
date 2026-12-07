//! Directory lookup uses filesystem bytes. Matching and ordering use the code points of each path component.

use super::{End, Store, pattern::Pattern};
use crate::classes::{SPACE, compiled, is_word};
use crate::json::Value;
use crate::text::Text;
use regex::Regex;
use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::LazyLock;
use std::{fs, io};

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

static EXCLUDED: LazyLock<Regex> = LazyLock::new(|| compiled(r"_(?:tests|bench|model)\.rs\n?\z"));
fn expand(top: &Path, entry: &Text) -> Result<Vec<Text>, End> {
    if entry.as_bytes().starts_with(b"/") {
        return Err(End::AbsoluteGlob);
    }
    let selectors = components(entry)
        .into_iter()
        .filter(|p| !p.is_empty() && p != &".")
        .map(|p| {
            let bytes = p.as_bytes();
            if bytes == b"**" {
                Ok(Selector::Recursive)
            } else if bytes.windows(2).any(|s| s == b"**") {
                Err(End::GlobPattern)
            } else if bytes.iter().any(|&b| matches!(b, b'*' | b'?' | b'[')) {
                Ok(Selector::Match(Pattern::new(&p)))
            } else {
                Ok(Selector::Name(p))
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    if !optional(fs::metadata(top))?.is_some_and(|m| m.is_dir()) {
        return Ok(Vec::new());
    }
    let mut matches = BTreeSet::new();
    let mut pending = vec![(Vec::<Text>::new(), 0)];
    let mut visited = HashSet::new();
    while let Some((rel, i)) = pending.pop() {
        if !visited.insert((rel.clone(), i)) {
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
        let dir = top.join(
            Text::join("/", &rel)
                .to_os()
                .expect("each selected component names a directory entry"),
        );
        let last = i + 1 == selectors.len();
        if let Selector::Name(name) = selector {
            if let Some(os) = name.to_os().filter(|_| !name.as_bytes().contains(&0))
                && optional(fs::metadata(dir.join(os)))?.is_some_and(|m| last || m.is_dir())
            {
                let mut child = rel;
                child.push(name.clone());
                pending.push((child, i + 1));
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
                let name = Text::from_os(&next.file_name());
                let step = match selector {
                    Selector::Recursive
                        if optional(next.file_type())?.is_some_and(|t| t.is_dir()) =>
                    {
                        i
                    }
                    Selector::Match(pat)
                        if pat.matches(&name)
                            && (last
                                || optional(fs::metadata(next.path()))?
                                    .is_some_and(|m| m.is_dir())) =>
                    {
                        i + 1
                    }
                    _ => continue,
                };
                let mut child = rel.clone();
                child.push(name);
                pending.push((child, step));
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
        let parts = components(path);
        let [crates, name, src, _, ..] = parts.as_slice() else {
            return Ok(vec![path.clone()]);
        };
        if crates != &"crates" || name.is_empty() || src != &"src" {
            return Ok(vec![path.clone()]);
        }
        let header = crate::text::strip_str(header);
        let public = header
            .strip_prefix("pub")
            .is_some_and(|tail| !tail.chars().next().is_some_and(is_word));
        let mut tree = if public && !SUPER.is_match(header) {
            parts[..3].to_vec()
        } else {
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
            if public {
                tree.pop();
            }
            tree
        };
        tree.push(Text::from("**/*.rs"));
        let files = self.globbed(&[Value::String(Text::join("/", &tree))])?;
        if public {
            Ok(files)
        } else {
            Ok(std::iter::once(path.clone())
                .chain(files.into_iter().filter(|f| f != path))
                .collect())
        }
    }

    pub fn globbed(&mut self, entries: &[Value]) -> Result<Vec<Text>, End> {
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
        self.globs
            .insert(key.expect("every expanded entry is text"), files.clone());
        Ok(files)
    }
}
