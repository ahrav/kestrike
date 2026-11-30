use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;

use super::lister::{Declaration, rust_declarations};
use super::manifest::{Roots, manifest_roots};
use super::patterns::PATHED;
use super::repository::{Sources, Tracked, tracked};
use crate::classes::compiled;
use crate::hit_gate::{Form, Kind, Refusal, read_file};
use crate::ownership::ignored;
use crate::paths::{normalize, root};
use crate::python::WORD;
use crate::text::{Text, text};

static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A(?:pub(?:\([^)]*\))? )?mod (?:r#)?{}+ = ((?s:.*))\z",
        WORD.as_str()
    ))
});

#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    anchor: &'static [u8],
    parts: Vec<Vec<u8>>,
}

impl Place {
    fn new(path: &[u8]) -> Self {
        let parts = path
            .split(|&byte| byte == b'/')
            .filter(|part| !part.is_empty() && *part != b".")
            .map(<[u8]>::to_vec)
            .collect();
        Self {
            anchor: root(path).as_bytes(),
            parts,
        }
    }

    fn joined(&self, tail: &[u8]) -> Self {
        debug_assert!(!tail.starts_with(b"/"), "a joined tail is relative");
        let mut joined = self.clone();
        joined.parts.extend(Self::new(tail).parts);
        joined
    }

    fn parent(&self) -> Self {
        let mut parent = self.clone();
        parent.parts.pop();
        parent
    }

    fn name(&self) -> &[u8] {
        self.parts.last().map_or(b"", Vec::as_slice)
    }

    fn stem(&self) -> &[u8] {
        let name = self.name();
        match name.iter().rposition(|&byte| byte == b'.') {
            Some(at) if at > 0 && at + 1 < name.len() => &name[..at],
            _ => name,
        }
    }

    fn under(&self, top: &Self) -> Option<Vec<u8>> {
        (self.anchor == top.anchor && self.parts.starts_with(&top.parts))
            .then(|| self.parts[top.parts.len()..].join(&b'/'))
    }

    fn below(&self, top: &Self) -> Option<Vec<u8>> {
        self.under(top)
            .filter(|_| self.parts.len() > top.parts.len())
    }

    fn bytes(&self) -> Vec<u8> {
        if self.anchor.is_empty() && self.parts.is_empty() {
            return b".".to_vec();
        }
        [self.anchor, &self.parts.join(&b'/')].concat()
    }

    fn path(&self) -> PathBuf {
        PathBuf::from(OsStr::from_bytes(&self.bytes()))
    }
}

/// The script raises `RecursionError` on a chain of 493 modules and answers on one of 492 (Python
/// 3.9.25, recursion limit 1000).
const DEPTH: usize = 512;

struct Trail<'t> {
    file: &'t Place,
    below: Option<&'t Trail<'t>>,
    depth: usize,
}

fn files<'t>(trail: Option<&'t Trail<'t>>) -> impl Iterator<Item = &'t Place> {
    std::iter::successors(trail, |trail| trail.below).map(|trail| trail.file)
}

struct Walk<'s> {
    sources: &'s mut Sources,
    listed: Arc<Tracked>,
    root: Place,
}

impl Walk<'_> {
    fn names(&self, directory: &Place) -> Option<&BTreeSet<Text>> {
        let key = directory.under(&self.root)?;
        self.listed.get(&Text::from_os(OsStr::from_bytes(&key)))
    }

    fn relative(&self, path: &Place) -> Result<Text, Refusal> {
        match path.under(&self.root) {
            Some(relative) if relative.is_empty() => Ok(Text::from(".")),
            Some(relative) => Ok(Text::from_os(OsStr::from_bytes(&relative))),
            None => Err(Refusal::fault(text!(
                Text::from_os(OsStr::from_bytes(&path.bytes())).repr(),
                " is not below the root ",
                Text::from_os(OsStr::from_bytes(&self.root.bytes())).repr()
            ))),
        }
    }

    /// `held` returns `Ok(false)` for `InvalidInput` without a raw OS code and for the OS codes
    /// `ENOENT`, `ENOTDIR`, `EBADF` and `ELOOP`. Other metadata errors produce a fault.
    fn held(&self, path: &Place) -> Result<bool, Refusal> {
        if path.below(&self.root).is_none() {
            return Ok(false);
        }
        match std::fs::symlink_metadata(path.path()) {
            Ok(status) if status.file_type().is_file() => {}
            Ok(_) => return Ok(false),
            Err(error) if absent(&error) => return Ok(false),
            Err(error) => {
                return Err(Refusal::fault(text!(
                    Text::from_os(OsStr::from_bytes(&path.bytes())).repr(),
                    ": ",
                    error.to_string()
                )));
            }
        }
        let name = Text::from_os(OsStr::from_bytes(path.name()));
        Ok(self
            .names(&path.parent())
            .is_some_and(|names| names.contains(&name)))
    }

    fn read(&self, path: &Place, what: &str) -> Result<Vec<u8>, Refusal> {
        read_file(
            &path.path(),
            Form::Path,
            &Text::from(what),
            Some(self.sources.blob_limit()),
        )
    }

    fn wrapped(&self, prefix: &str, path: &Place, error: Refusal) -> Refusal {
        match (error.kind(), self.relative(path)) {
            (Kind::Refused, Ok(place)) => {
                Refusal::refused(text!(prefix, place, ": ", error.sentence()))
            }
            (Kind::Refused, Err(fault)) => fault,
            (Kind::Fault, _) => error,
        }
    }
}

fn absent(error: &io::Error) -> bool {
    ignored(error)
        || (error.raw_os_error().is_none() && error.kind() == io::ErrorKind::InvalidInput)
}

fn is_crate_root(inner: &[u8]) -> bool {
    if inner == b"src/lib.rs" || inner == b"src/main.rs" {
        return true;
    }
    let Some(rest) = inner.strip_prefix(b"src/bin/") else {
        return false;
    };
    match rest.iter().position(|&byte| byte == b'/') {
        None => rest.len() > 3 && rest.ends_with(b".rs"),
        Some(at) => at > 0 && &rest[at..] == b"/main.rs",
    }
}

fn declares_module(text: &[u8], name: &[u8]) -> bool {
    let rest = if let Some(rest) = text.strip_prefix(b"pub ") {
        rest
    } else if let Some(scoped) = text.strip_prefix(b"pub(") {
        let Some(at) = scoped.iter().position(|&byte| byte == b')') else {
            return false;
        };
        let Some(rest) = scoped[at + 1..].strip_prefix(b" ") else {
            return false;
        };
        rest
    } else {
        text
    };
    let Some(rest) = rest.strip_prefix(b"mod ") else {
        return false;
    };
    rest == name || rest.strip_prefix(b"r#") == Some(name)
}

fn declares_path(text: &Text, name: &[u8]) -> bool {
    text.to_str()
        .and_then(|text| NAMED.captures(text))
        .is_some_and(|groups| normalize(groups[1].as_bytes()) == name)
}

impl Walk<'_> {
    fn roots(&self, directory: &Place) -> Result<Option<Roots>, Refusal> {
        let manifest = directory.joined(b"Cargo.toml");
        if !self.held(&manifest)? {
            return Ok(None);
        }
        let data = self
            .read(&manifest, "manifest")
            .map_err(|error| self.wrapped("its manifest ", &manifest, error))?;
        manifest_roots(&String::from_utf8_lossy(&data)).map(Some)
    }

    fn matched_once(&self, directory: &Place, places: &[String], inner: &[u8]) -> bool {
        let tracked = |place: &&String| {
            let place = directory.joined(place.as_bytes());
            let name = Text::from_os(OsStr::from_bytes(place.name()));
            self.names(&place.parent())
                .is_some_and(|names| names.contains(&name))
        };
        places.iter().any(|place| place.as_bytes() == inner)
            && places.iter().filter(tracked).count() == 1
    }

    fn rooted(&self, target: &Place) -> Result<bool, Refusal> {
        let folder = target.parent();
        let above = [
            folder.parent(),
            folder.parent().parent(),
            folder.parent().parent().parent(),
        ];
        for directory in &above {
            let inner = target.below(directory).unwrap_or_default();
            if !is_crate_root(&inner) {
                continue;
            }
            let roots = self.roots(directory)?.unwrap_or_else(Roots::none);
            let root = if inner == b"src/lib.rs" {
                roots.library()
            } else {
                let found = |places: &Vec<String>| self.matched_once(directory, places, &inner);
                roots.named().iter().any(|named| named.as_bytes() == inner)
                    || (!inner.starts_with(b"src/bin/.")
                        && (roots.autobins() || roots.inferred().iter().any(found)))
            };
            if root {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn declarations(&mut self, path: &Place, data: &[u8]) -> Result<Arc<[Declaration]>, Refusal> {
        rust_declarations(self.sources, &String::from_utf8_lossy(data))
            .map_err(|error| self.wrapped("its parent module ", path, error))
    }

    fn gates(&mut self, target: &Place, below: Option<&Trail<'_>>) -> Result<bool, Refusal> {
        if below.is_some_and(|trail| trail.depth >= DEPTH) {
            let start = files(below).last().unwrap_or(target);
            return Err(Refusal::fault(text!(
                "the walk above ",
                self.relative(start)?,
                " is deeper than ",
                DEPTH,
                " modules"
            )));
        }
        let mut seen: Vec<&Place> = files(below).collect();
        seen.reverse();
        let repeated = (0..seen.len()).any(|at| {
            seen[at] == target && seen[at..].iter().all(|file| seen[..at].contains(file))
        });
        drop(seen);
        if repeated {
            return Err(Refusal::fault(text!(
                "the walk meets ",
                self.relative(target)?,
                " again through the same files"
            )));
        }
        if self.rooted(target)? {
            return Ok(false);
        }
        let folder = target.parent();
        let (name, directory) = if target.name() == b"mod.rs" {
            (folder.name().to_vec(), folder.parent())
        } else {
            (target.stem().to_vec(), folder.clone())
        };
        let walked = Trail {
            file: target,
            below,
            depth: below.map_or(1, |trail| trail.depth + 1),
        };
        let candidates = [
            directory.joined(b"mod.rs"),
            directory.joined(b"lib.rs"),
            directory.joined(b"main.rs"),
            directory
                .parent()
                .joined(&[directory.name(), b".rs"].concat()),
        ];
        let mut parents = Vec::new();
        for candidate in candidates {
            if candidate != *target && self.held(&candidate)? {
                parents.push(candidate);
            }
        }
        let mut gates = Vec::new();
        for parent in &parents {
            let data = self
                .read(parent, "source")
                .map_err(|error| self.wrapped("its parent module ", parent, error))?;
            let rows = self.declarations(parent, &data)?;
            for row in rows.iter() {
                if *row.kind() != "module" || !declares_module(row.text().as_bytes(), &name) {
                    continue;
                }
                if *row.build() == "gated" {
                    gates.push(true);
                    continue;
                }
                gates.push(self.gates(parent, Some(&walked))?);
            }
        }
        if gates.iter().all(|gate| *gate)
            && target.name() != b"mod.rs"
            && !self.beside(target, &walked, below, &mut gates)?
        {
            return Ok(false);
        }
        let shown = Text::from_os(OsStr::from_bytes(&name));
        if !parents.is_empty() && gates.is_empty() {
            let mut places = Vec::new();
            for parent in &parents {
                places.push(self.relative(parent)?);
            }
            return Err(Refusal::refused(text!(
                "no `mod ",
                shown,
                ";` line in ",
                Text::join(" or ", &places),
                " declares ",
                self.relative(target)?
            )));
        }
        if parents.is_empty() && !self.held(&directory.joined(b"Cargo.toml"))? {
            return Err(Refusal::refused(text!(
                "no file above ",
                self.relative(target)?,
                " declares it, and it is no crate root"
            )));
        }
        Ok(!gates.is_empty() && gates.iter().all(|gate| *gate))
    }
}

impl Walk<'_> {
    fn beside(
        &mut self,
        target: &Place,
        walked: &Trail<'_>,
        below: Option<&Trail<'_>>,
        gates: &mut Vec<bool>,
    ) -> Result<bool, Refusal> {
        let folder = target.parent();
        let siblings: Vec<Text> = match (target.below(&self.root), self.names(&folder)) {
            (Some(_), Some(names)) => names
                .iter()
                .filter(|name| name.ends_with(&Text::from(".rs")))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        let mut unplaced = None;
        for sibling in siblings {
            let Some(sibling) = sibling.to_os() else {
                continue;
            };
            let beside = folder.joined(sibling.as_bytes());
            if beside == *target
                || files(below).any(|file| *file == beside)
                || !self.held(&beside)?
            {
                continue;
            }
            let read = self
                .read(&beside, "source")
                .map_err(|error| self.wrapped("its parent module ", &beside, error));
            let rows = match read {
                Ok(data) if PATHED.search(&data) => self.declarations(&beside, &data),
                Ok(_) => Ok(Arc::from([])),
                Err(error) => Err(error),
            };
            let rows = match rows {
                Ok(rows) => rows,
                Err(error) if error.kind() == Kind::Refused => {
                    unplaced.get_or_insert(error);
                    continue;
                }
                Err(error) => return Err(error),
            };
            let mut found = Vec::new();
            let mut refused = None;
            for row in rows.iter() {
                if *row.kind() != "path" || !declares_path(row.text(), target.name()) {
                    continue;
                }
                if *row.build() == "gated" {
                    found.push(true);
                    continue;
                }
                match self.gates(&beside, Some(walked)) {
                    Ok(gate) => found.push(gate),
                    Err(error) if error.kind() == Kind::Refused => {
                        refused = Some(error);
                        break;
                    }
                    Err(error) => return Err(error),
                }
            }
            match refused {
                Some(error) => {
                    unplaced.get_or_insert(error);
                }
                None => gates.extend(found),
            }
            if !gates.iter().all(|gate| *gate) {
                return Ok(false);
            }
        }
        unplaced.map_or(Ok(true), Err)
    }
}

pub fn parent_gates(sources: &mut Sources, target: &Path) -> Result<bool, Refusal> {
    std::thread::scope(|scope| {
        let walker = std::thread::Builder::new()
            .stack_size(WALK_STACK)
            .spawn_scoped(scope, || walked(sources, target))
            .map_err(|error| {
                Refusal::fault(text!(
                    "the walk's thread does not start: ",
                    error.to_string()
                ))
            })?;
        walker
            .join()
            .map_err(|panic| std::panic::resume_unwind(panic))?
    })
}

const WALK_STACK: usize = 16 << 20;

fn walked(sources: &mut Sources, target: &Path) -> Result<bool, Refusal> {
    let listed = tracked(sources)?;
    let root = Place::new(sources.root().as_os_str().as_bytes());
    let mut walk = Walk {
        sources,
        listed,
        root,
    };
    walk.gates(&Place::new(target.as_os_str().as_bytes()), None)
}

#[cfg(test)]
#[path = "gates_tests.rs"]
mod tests;
