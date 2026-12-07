//! [`parent_gates`] decides whether a Rust file is test-only: every `mod` line that declares it
//! carries a `test` gate, on the line or on a module above it. The walk takes each declaring
//! line's gate independently from that row's build: a chain of lines whose rows the lister leaves
//! ungated answers ungated where it reaches a crate root, whatever `cfg` conditions the lines of
//! the chain carry.
//!
//! The walk reads the tracked files above the target (`mod.rs`, `lib.rs`, `main.rs` and the file
//! named for the directory) and the tracked Rust files beside it, and recurses into each file whose
//! ungated line declares the target. A crate root ends a walk as ungated. Each recursive call adds
//! a distinct file to the trail, and a trail of [`DEPTH`] files ends the walk with a fault.
//!
//! The walk above a declaring file can return a refusal, whatever its reason: no file declares that
//! file, or a file on its own walk cannot be read or listed. Such a file places nothing. The walk
//! keeps the first such refusal it meets and reads on: one ungated line of a placed file answers
//! ungated, and where none is found the kept refusal is the answer. A file directly above the target
//! that cannot itself be read or listed refuses the target at once; the refusal of a file beside the
//! target that cannot is kept the same way.
//!
//! A [`Place`] holds a path's text as its caller spelled it. The walk compares places, looks names
//! up among the tracked names, matches a module's name against the lister's rows and writes its
//! sentences by that text, and encodes a place to bytes for `lstat` and the open alone. A tracked
//! name is the text [`Text::from_os`] decodes from Git's listing: a character for each UTF-8
//! sequence and a surrogate escape for each other byte. A place finds a tracked name where the two
//! texts are equal, so a place that spells the UTF-8 bytes of a character as surrogate escapes
//! finds no tracked name.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;

use super::lister::{Declaration, rust_declarations};
use super::manifest::{Roots, manifest_roots, on_stack};
use super::patterns::PATHED;
use super::repository::{Sources, Tracked, tracked};
use super::spelled::components;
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

/// A path's root and components, each component the text its caller spelled. Two places are equal
/// when their texts are.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    anchor: &'static str,
    parts: Vec<Text>,
}

impl Place {
    fn new(path: &Text) -> Self {
        Self {
            anchor: root(path.as_bytes()),
            parts: components(path).collect(),
        }
    }

    fn joined(&self, tail: &Text) -> Self {
        debug_assert!(
            !tail.as_bytes().starts_with(b"/"),
            "a joined tail is relative"
        );
        let mut joined = self.clone();
        joined.parts.extend(components(tail));
        joined
    }

    fn parent(&self) -> Self {
        let mut parent = self.clone();
        parent.parts.pop();
        parent
    }

    fn name(&self) -> Text {
        self.parts.last().cloned().unwrap_or_default()
    }

    fn stem(&self) -> Text {
        let name = self.name();
        match name.rpartition(b'.') {
            (before, after) if !before.is_empty() && !after.is_empty() => before,
            _ => name,
        }
    }

    fn under(&self, top: &Self) -> Option<Text> {
        (self.anchor == top.anchor && self.parts.starts_with(&top.parts))
            .then(|| Text::join("/", &self.parts[top.parts.len()..]))
    }

    fn below(&self, top: &Self) -> Option<Text> {
        self.under(top)
            .filter(|_| self.parts.len() > top.parts.len())
    }

    fn text(&self) -> Text {
        if self.anchor.is_empty() && self.parts.is_empty() {
            return Text::from(".");
        }
        text!(self.anchor, Text::join("/", &self.parts))
    }

    /// `file` returns the bytes of the place's text as a path, or `None` where the text holds a
    /// surrogate outside U+DC80 to U+DCFF, which encodes to no byte.
    fn file(&self) -> Option<PathBuf> {
        self.text().to_os().map(PathBuf::from)
    }
}

const DEPTH: usize = 512;

struct Trail<'t> {
    file: &'t Place,
    below: Option<&'t Trail<'t>>,
}

fn files<'t>(trail: Option<&'t Trail<'t>>) -> impl Iterator<Item = &'t Place> {
    std::iter::successors(trail, |trail| trail.below).map(|trail| trail.file)
}

struct Walk<'s> {
    sources: &'s mut Sources,
    listed: Arc<Tracked>,
    root: Place,
    reader: Reader,
}

/// The function a walk calls with the text of each manifest it has read.
type Reader = fn(&str) -> Result<Roots, Refusal>;

impl Walk<'_> {
    fn entered(&self, below: Option<&Trail<'_>>) -> Result<(), Refusal> {
        match files(below).skip(DEPTH - 1).last() {
            Some(first) => Err(Refusal::fault(text!(
                "the walk above ",
                self.relative(first)?,
                " is deeper than ",
                DEPTH,
                " modules"
            ))),
            None => Ok(()),
        }
    }

    fn names(&self, directory: &Place) -> Option<&BTreeSet<Text>> {
        names_in(&self.listed, &self.root, directory)
    }

    fn relative(&self, path: &Place) -> Result<Text, Refusal> {
        match path.under(&self.root) {
            Some(relative) if relative.is_empty() => Ok(Text::from(".")),
            Some(relative) => Ok(relative),
            None => Err(Refusal::fault(text!(
                path.text().repr(),
                " is not below the root ",
                self.root.text().repr()
            ))),
        }
    }

    /// `held` returns the path that opens `path` when the place stands below the root, `lstat` reads
    /// that path as a regular file, and the place's name is a tracked name of the place's directory.
    /// It returns `Ok(None)` for a text that encodes to no path, for `InvalidInput` without a raw OS
    /// code and for the OS codes `ENOENT`, `ENOTDIR`, `EBADF` and `ELOOP`. Other metadata errors
    /// produce a fault.
    fn held(&self, path: &Place) -> Result<Option<PathBuf>, Refusal> {
        if path.below(&self.root).is_none() {
            return Ok(None);
        }
        let Some(file) = path.file() else {
            return Ok(None);
        };
        match std::fs::symlink_metadata(&file) {
            Ok(status) if status.file_type().is_file() => {}
            Ok(_) => return Ok(None),
            Err(error) if absent(&error) => return Ok(None),
            Err(error) => {
                return Err(Refusal::fault(text!(
                    path.text().repr(),
                    ": ",
                    error.to_string()
                )));
            }
        }
        let tracked = self
            .names(&path.parent())
            .is_some_and(|names| names.contains(&path.name()));
        Ok(tracked.then_some(file))
    }

    fn read(&self, file: &Path, what: &'static str) -> Result<Vec<u8>, Refusal> {
        #[cfg(test)]
        READS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((self.sources.root().to_path_buf(), file.to_path_buf(), what));
        read_file(
            file,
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

fn names_in<'l>(
    listed: &'l Tracked,
    root: &Place,
    directory: &Place,
) -> Option<&'l BTreeSet<Text>> {
    let key = directory.under(root)?;
    listed.get(&key)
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

/// A walk's ending without an answer, as [`stopped_gates`] returns it.
///
/// `Absent` holds the refusal of the walk's own target at one of its two absence ends: the files
/// above it hold no `mod` line that declares it, or no file stands above it and it is no crate
/// root. `gates` builds `Absent` at those two ends alone and only for the target that no trail
/// stands below, after `gates` has listed the tracked regular files above that target, scanned
/// the tracked regular `.rs` files beside a target other than `mod.rs`, and kept no refusal of
/// the walk above a declaring file or of that scan. A kept refusal is the answer in place of an
/// absence end, as `Other`.
/// `Undecoded` holds the
/// refusal `decoded` wraps when a file above a walked file, or beside one where [`PATHED`] matches,
/// is not UTF-8. The walk propagates `Undecoded` immediately from any depth: the loop over the
/// declaring files above and the scan of the files beside, which each retain a parent-walk
/// refusal, return `Undecoded` instead.
/// `Other` holds every other refusal and every fault. Either absence end yields `Other` when the
/// walk is recursive.
///
/// A target whose only ungated declaring line stands in a file for which the walk above found no
/// placement ends as `Other`: the walk of the target refuses, and a build can compile the target.
/// A compiled target can end as `Absent` when the walk skips its declaration and retains no
/// refusal. Among those targets are one that an inline module declares, one that a `#[path]` line
/// of a file in another directory declares, a `mod.rs` that a `#[path]` line of a file in its own
/// directory declares, and one whose declaring file is a tracked symbolic link, which `held`
/// passes over.
#[derive(Debug)]
pub(super) enum Stopped {
    Absent(Refusal),
    Undecoded(Refusal),
    Other(Refusal),
}

impl Stopped {
    fn refusal(self) -> Refusal {
        match self {
            Self::Absent(refusal) | Self::Undecoded(refusal) | Self::Other(refusal) => refusal,
        }
    }
}

impl From<Refusal> for Stopped {
    fn from(refusal: Refusal) -> Self {
        Self::Other(refusal)
    }
}

impl Walk<'_> {
    /// `roots` returns the crate roots selected by the tracked `Cargo.toml` in `directory`, or
    /// `Roots::none()` when `held` returns `Ok(None)`. It decodes the manifest's bytes as UTF-8 with
    /// U+FFFD for each ill-formed sequence and calls `self.reader` with that text.
    ///
    /// # Errors
    ///
    /// `roots` prefixes a refusal of the manifest's read with `its manifest <path>: `, where `<path>`
    /// is the manifest's path below the walk's root. A fault of `held`, of the read or of
    /// `self.reader` passes through.
    fn roots(&self, directory: &Place) -> Result<Roots, Refusal> {
        let manifest = directory.joined(&Text::from("Cargo.toml"));
        let Some(file) = self.held(&manifest)? else {
            return Ok(Roots::none());
        };
        let data = self
            .read(&file, "manifest")
            .map_err(|error| self.wrapped("its manifest ", &manifest, error))?;
        (self.reader)(&String::from_utf8_lossy(&data))
    }

    fn matched_once(&self, directory: &Place, places: &[String], inner: &Text) -> bool {
        let tracked = |place: &&String| {
            let place = directory.joined(&Text::from(place.as_str()));
            self.names(&place.parent())
                .is_some_and(|names| names.contains(&place.name()))
        };
        places
            .iter()
            .filter(tracked)
            .map(|place| place.as_bytes())
            .eq([inner.as_bytes()])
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
            if !is_crate_root(inner.as_bytes()) {
                continue;
            }
            let roots = self.roots(directory)?;
            let root = if inner == "src/lib.rs" {
                roots.library()
            } else {
                let found = |places: &Vec<String>| self.matched_once(directory, places, &inner);
                roots
                    .named()
                    .iter()
                    .any(|named| named.as_bytes() == inner.as_bytes())
                    || (!inner.as_bytes().starts_with(b"src/bin/.")
                        && (roots.autobins() || roots.inferred().iter().any(found)))
            };
            if root {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `decoded` returns `data`, the bytes the walk read from `path`, a file above or beside the
    /// file it walks, as UTF-8 text.
    ///
    /// # Errors
    ///
    /// `decoded` refuses `data` that is not UTF-8 with `its parent module <path>: the bytes are
    /// not UTF-8 from byte <offset>`, where `<path>` is the file's path below the walk's root and
    /// the offset is the length of the longest UTF-8 prefix of `data`. The refusal is a
    /// [`Stopped::Undecoded`], which `gates` and `beside` each return at once.
    fn decoded<'d>(&self, path: &Place, data: &'d [u8]) -> Result<&'d str, Stopped> {
        std::str::from_utf8(data).map_err(|error| {
            let offset = error.valid_up_to();
            let undecoded = Refusal::refused(text!("the bytes are not UTF-8 from byte ", offset));
            Stopped::Undecoded(self.wrapped("its parent module ", path, undecoded))
        })
    }

    /// `declarations` lists the declarations of `path` from `content`, its decoded text. It
    /// prefixes a refusal of the lister with `its parent module <path>: `, and a fault of the
    /// lister passes through.
    fn declarations(&mut self, path: &Place, content: &str) -> Result<Arc<[Declaration]>, Refusal> {
        rust_declarations(self.sources, content)
            .map_err(|error| self.wrapped("its parent module ", path, error))
    }

    fn gates(&mut self, target: &Place, below: Option<&Trail<'_>>) -> Result<bool, Stopped> {
        self.entered(below)?;
        if self.rooted(target)? {
            return Ok(false);
        }
        let folder = target.parent();
        let (name, directory) = if target.name() == "mod.rs" {
            (folder.name(), folder.parent())
        } else {
            (target.stem(), folder.clone())
        };
        let walked = Trail {
            file: target,
            below,
        };
        let candidates = [
            directory.joined(&Text::from("mod.rs")),
            directory.joined(&Text::from("lib.rs")),
            directory.joined(&Text::from("main.rs")),
            directory.parent().joined(&text!(directory.name(), ".rs")),
        ];
        let mut parents = Vec::new();
        for candidate in candidates {
            if candidate == *target {
                continue;
            }
            if let Some(file) = self.held(&candidate)? {
                parents.push((candidate, file));
            }
        }
        let mut gates = Vec::new();
        let mut unplaced = None;
        for (parent, file) in &parents {
            if files(below).any(|passed| passed == parent) {
                continue;
            }
            let rows = {
                let data = self
                    .read(file, "source")
                    .map_err(|error| self.wrapped("its parent module ", parent, error))?;
                let content = self.decoded(parent, &data)?;
                self.declarations(parent, content)?
            };
            let declares = |row: &Declaration| {
                *row.kind() == "module" && declares_module(row.text().as_bytes(), name.as_bytes())
            };
            self.placed(parent, &walked, &rows, declares, &mut gates, &mut unplaced)?;
        }
        if !gates.iter().all(|gate| *gate) {
            return Ok(false);
        }
        if target.name() != "mod.rs" && !self.beside(&walked, &mut gates, &mut unplaced)? {
            return Ok(false);
        }
        if let Some(error) = unplaced {
            return Err(error.into());
        }
        let absent = |refusal| match below {
            None => Stopped::Absent(refusal),
            Some(_) => Stopped::Other(refusal),
        };
        if !parents.is_empty() && gates.is_empty() {
            let mut places = Vec::new();
            for (parent, _) in &parents {
                places.push(self.relative(parent)?);
            }
            return Err(absent(Refusal::refused(text!(
                "no `mod ",
                name,
                ";` line in ",
                Text::join(" or ", &places),
                " declares ",
                self.relative(target)?
            ))));
        }
        let manifest = directory.joined(&Text::from("Cargo.toml"));
        if parents.is_empty() && self.held(&manifest)?.is_none() {
            return Err(absent(Refusal::refused(text!(
                "no file above ",
                self.relative(target)?,
                " declares it, and it is no crate root"
            ))));
        }
        Ok(!gates.is_empty())
    }
}

impl Walk<'_> {
    /// `placed` appends to `gates` one gate for each row of `rows` that `declares` selects: `true`
    /// for a row whose build is `gated`, and the answer of the walk above `file` for every other
    /// row. `rows` are the declarations of `file`. When that walk returns
    /// `Err(Stopped::Other(error))` with `error.kind() == Kind::Refused`, `placed` leaves `gates`
    /// unchanged and stores the refusal in `unplaced` if `unplaced` is empty.
    ///
    /// # Errors
    ///
    /// `placed` propagates every other `Stopped` error from the walk above `file`.
    fn placed(
        &mut self,
        file: &Place,
        walked: &Trail<'_>,
        rows: &[Declaration],
        declares: impl Fn(&Declaration) -> bool,
        gates: &mut Vec<bool>,
        unplaced: &mut Option<Refusal>,
    ) -> Result<(), Stopped> {
        let mut found = Vec::new();
        for row in rows.iter().filter(|row| declares(row)) {
            if *row.build() == "gated" {
                found.push(true);
                continue;
            }
            match self.gates(file, Some(walked)) {
                Ok(gate) => found.push(gate),
                Err(Stopped::Other(error)) if error.kind() == Kind::Refused => {
                    unplaced.get_or_insert(error);
                    return Ok(());
                }
                Err(stopped) => return Err(stopped),
            }
        }
        gates.extend(found);
        Ok(())
    }

    fn beside(
        &mut self,
        walked: &Trail<'_>,
        gates: &mut Vec<bool>,
        unplaced: &mut Option<Refusal>,
    ) -> Result<bool, Stopped> {
        let target = walked.file;
        let folder = target.parent();
        let listed = Arc::clone(&self.listed);
        let names = target
            .below(&self.root)
            .and_then(|_| names_in(&listed, &self.root, &folder));
        let rust = Text::from(".rs");
        let file_name = target.name();
        for sibling in names
            .into_iter()
            .flatten()
            .filter(|name| name.ends_with(&rust))
        {
            let beside = folder.joined(sibling);
            if beside == *target || files(walked.below).any(|file| *file == beside) {
                continue;
            }
            let Some(file) = self.held(&beside)? else {
                continue;
            };
            let read = self
                .read(&file, "source")
                .map_err(|error| self.wrapped("its parent module ", &beside, error));
            let rows = match read {
                Ok(data) if PATHED.search(&data) => {
                    let content = self.decoded(&beside, &data)?;
                    self.declarations(&beside, content)
                }
                Ok(_) => Ok(Arc::from([])),
                Err(error) => Err(error),
            };
            let rows = match rows {
                Ok(rows) => rows,
                Err(error) if error.kind() == Kind::Refused => {
                    unplaced.get_or_insert(error);
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            let declares = |row: &Declaration| {
                *row.kind() == "path" && declares_path(row.text(), file_name.as_bytes())
            };
            self.placed(&beside, walked, &rows, declares, gates, unplaced)?;
            if !gates.iter().all(|gate| *gate) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// `parent_gates` returns `Ok(true)` when every `mod` line that declares `target` is gated out of a
/// build without `test`, on the line itself or on a module above it. It returns `Ok(false)` when
/// `target` is a crate root or a chain of ungated lines reaches one.
///
/// A file that a binary's name alone places (automatic discovery off, and a `bin` table with that
/// name and without a `path`) is a crate root when it is the only tracked file the name matches.
/// The walk skips a declaring file that is already on its current trail. A file with no tracked
/// regular file above it answers `Ok(false)` at the end of its walk when the directory of its
/// module holds a tracked regular `Cargo.toml`, which the walk leaves unread, and the scan of the
/// files beside it added no gate, kept no refusal and returned no error.
///
/// `target` is a path below `sources.root()`, and the walk takes it by the text its bytes decode to.
/// The call lists the tracked files through `sources`, builds and starts the lister for the sources
/// it lists, and runs the walk on a thread of its own, for which it requests a stack of 16 MiB.
/// After a manifest's read returns, the walk decodes the manifest's bytes as UTF-8 with U+FFFD for
/// each ill-formed sequence and reads the roots from that text on a further thread, for which it
/// requests a stack of 64 MiB.
///
/// # Errors
///
/// `parent_gates` returns a refusal when neither a line nor a crate root places `target`, and when
/// the tracked files, a manifest or a source on the walk cannot be read or listed. It returns the
/// refusal `its parent module <path>: the bytes are not UTF-8 from byte <offset>` for a Rust source
/// that is not UTF-8 among the sources the walk decodes. For `target` and each declaring file it recurses
/// into, the walk decodes every tracked candidate above that file, declaring or not, and each file
/// beside it that [`PATHED`] matches; the walk reads the files beside a file other than `mod.rs`
/// while every declaring line above it is gated. A refusal of the read or of the lister of a file
/// above ends that file's walk at once. A file that is not UTF-8 ends the whole walk at once,
/// whether the target's own walk decodes it, the walk above a declaring file does or the walk
/// above a file beside does, ahead of any refusal the walk kept. The walk keeps the first other
/// refusal it meets of the walk above a declaring file, of the read or the lister of a file
/// beside, or of the walk above a file beside, and reads on: an ungated line of a placed file
/// answers `Ok(false)`, and the walk returns the kept refusal when it finishes with every
/// placement gated. If the walk encounters a fault first, it returns the fault. `<path>` is the
/// file's path below `sources.root()`, and `<offset>` is the length of its longest UTF-8 prefix.
/// It returns a fault when `target` is outside the root, when the walk is deeper than [`DEPTH`]
/// modules, when `lstat` fails with an error other than `ENOENT`, `ENOTDIR`, `EBADF`, `ELOOP` or a
/// NUL byte in the path, when the lister or the runner of Git's listing faults, and when the walk's
/// thread or the thread that selects roots from a manifest fails to start.
pub fn parent_gates(sources: &mut Sources, target: &Path) -> Result<bool, Refusal> {
    spelled_gates(sources, &Text::from_os(target.as_os_str()))
}

/// `spelled_gates` is [`parent_gates`] for a target given as text. The walk compares the folders
/// and the file name of `target` with the tracked names as `target` spells them, so a name in which
/// `target` spells the UTF-8 bytes of a character as surrogate escapes equals no tracked name.
///
/// # Errors
///
/// `spelled_gates` returns the refusals and the faults of [`parent_gates`].
pub(super) fn spelled_gates(sources: &mut Sources, target: &Text) -> Result<bool, Refusal> {
    stopped_gates(sources, target).map_err(Stopped::refusal)
}

/// `stopped_gates` is [`spelled_gates`] with each refusal and each fault in a [`Stopped`], which
/// says whether the walk completed its search and found no placement for `target` among the
/// declarations and crate roots it checks.
pub(super) fn stopped_gates(sources: &mut Sources, target: &Text) -> Result<bool, Stopped> {
    started(WALK_STACK, manifest_roots, sources, target)
}

/// `started` runs the walk for `target` on a thread for which it requests a stack of `walk` bytes.
/// The walk lists the tracked files on that thread and calls `reader` with the text of each
/// manifest it reads.
///
/// # Errors
///
/// `started` returns the fault `the walk's thread does not start: <reason>` when the thread does
/// not start, and each refusal and fault of the walk.
fn started(
    walk: usize,
    reader: Reader,
    sources: &mut Sources,
    target: &Text,
) -> Result<bool, Stopped> {
    on_stack(walk, "the walk's thread", || {
        let listed = tracked(sources)?;
        let root = Place::new(&Text::from_os(sources.root().as_os_str()));
        let mut walk = Walk {
            sources,
            listed,
            root,
            reader,
        };
        walk.gates(&Place::new(target), None)
    })?
}

/// The stack size that [`stopped_gates`] requests for the walk's thread. That thread holds the
/// walk's deepest nesting: [`DEPTH`] files on a trail. `started` calls `gates` for the target;
/// recursive calls to `gates` pass through `placed` and, for a file beside, through `beside`.
const WALK_STACK: usize = 16 << 20;

#[cfg(test)]
static READS: std::sync::Mutex<Vec<(PathBuf, PathBuf, &'static str)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
#[path = "gates_tests.rs"]
mod tests;
