//! The corpus of the rule scan: the Rust sources under the crate's `src`,
//! and each file outside it that a module declaration of the corpus names,
//! with what that file's own declarations name in turn.
//!
//! The reader of the files outside `src` states no resolution of its own.
//! It takes each file's declarations from `index::parse`, the parse the
//! corpus uses, and each declaration's candidate keys from
//! `modules::candidates`, the function the module map uses. It decides by
//! the key: it follows every active out-of-line declaration whose
//! candidates stand outside `src`, with a `path` or without one, gated on
//! `test` or not. It follows no `include!`, reads no file that no
//! declaration names, and exempts no name, directory or path of its own.
//! It asks nothing of a source under `src` that the module map proves
//! dead, one that known-false declarations alone reach: ahead of the read
//! it builds the corpus of `src` alone, whose module map drops each such
//! source, and a dropped source's declarations are not followed, end no
//! read and give no file its lookup mode, since no build compiles them.
//! Every source that the map keeps is asked: a crate root, a source under
//! a `cfg` the scan cannot decide, one that a live declaration reaches
//! beside a known-false one, and one with no known owner.
//! The map over `src` alone proves dead the same sources of `src` as the
//! scan's own map over the corpus that this read returns, each read again
//! until its dead set holds, since in that corpus no file outside `src`
//! gives a source under `src` an owner, an include or a possible
//! declaration: a key that a declaration of a file outside `src` names
//! keeps each `..` of that file's key (`modules::reached`), so it is no
//! key of a source under `src`; the read ends at each `include!` that the
//! scan records in a followed file and at each macro of one that can
//! declare a module; and a file outside `src` that the corpus filter
//! omits stands in no map. The read ends where the map over `src` alone
//! did not settle its dead routes, so the reader takes no source as dead
//! that the map has not proved dead.
//! The corpus filter, the scan's rule for test files, omits a file by its
//! name, outside `src` as under it; the reader reads such a file outside
//! `src` and does not follow its declarations, and it parses such a file
//! under `src` only to end the read where a declaration of it names a key
//! outside `src`.
//!
//! A key outside `src` is the file's place against `src`: one or more `..`
//! and then names. The reader reads a file only under that one key. A key
//! that leaves the workspace, or that names again the directory it has
//! just left, is not read, so no file stands in the corpus twice and the
//! module map reports the declaration as it reports any path with no
//! scanned source.
//!
//! A bound of the read. The reader examines each directory of a key once
//! and then opens the file by its path, so a directory replaced by a link
//! between the two is followed, where the shared walk compares a
//! directory's identity around its listing.
//!
//! Where the reader cannot hold the corpus to what the build compiles, it
//! ends the read: at a link among the directories from the workspace's
//! root to `src`, against which a key outside `src` is taken by its text,
//! the directories above that root being taken as given; at a link or an
//! unreadable entry on the way to a file;
//! at a plain declaration that names no file outside `src`, which the
//! module map would pass by; at a macro of a followed file that can
//! declare a module; at a declaration `mod r#mod;` of a followed file,
//! whose flat file the module map reads as one that owns its directory
//! where the compiler looks for its children under `mod/`; at a
//! declaration inside an inline module of a followed file that has a
//! `path` of its own or on an inline module around it,
//! since the module map takes the directory of such a module from the
//! file's name where the compiler, for a module inside a function's
//! block, does not; at each
//! `include!` of a followed file that the scan
//! records, since the reader follows no include and the module map does
//! not fail on each; at an inline module of a file under `src` whose `path`
//! takes its children from outside `src`, where a macro can declare a file
//! that no declaration names; at a file outside `src` that one declaration
//! loads by a `path` and another by its name, since the module map merges
//! the two lookups of such a file's children and takes the one file it
//! finds where a child's path names a file under one lookup alone; at a
//! declaration whose key outside `src` the corpus filter omits and that
//! stands outside every `test` gate on one route of loads, since a build
//! without `test` compiles that file and the module map says nothing of
//! a plain declaration: a `test` gate on a declaration holds for the file
//! it loads and for each file loaded below that one, from the declaration
//! under `src` that leaves it on, and a file that one declaration loads
//! under such a gate and another outside every one is asked once more
//! for its declarations, without the gate; at a
//! declaration whose key stands outside `src` in a file under `src` that
//! the corpus filter omits, gated on `test` or not: the scan passes such
//! a file unread with what it declares, so the file that the key names
//! would stand in no corpus, and the reader does not judge which builds
//! compile it; at a
//! declaration whose key stands outside `src` and that writes a `..`
//! behind a name, in its own `path` or behind the name or `path` of an
//! inline module around it: the module map resolves such a path by its
//! text, and the directory that the `..` leaves can be a link that the
//! reader, which holds the directories of the key alone, never examines,
//! while under `src` that resolution stands as it is; at a declaration
//! whose key outside `src` holds a control character, since the parse
//! gives a raw literal as it is written and the compiler reads a line
//! break written as CR LF inside it as LF alone, so the key would name
//! another file than the build compiles; and at
//! a declaration of a file under `src`
//! whose keys outside it differ with how that file is loaded, which the
//! reader does not know.
//!
//! The corpus filter retains `*_tests.rs` harness files when their paths
//! contain no `/tests/` segment.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use super::{Corpus, index, modules};
use crate::oracle::guard_tests::SOURCE_MAX;

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;

pub(in super::super) fn read() -> Vec<(String, String)> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace = manifest
        .ancestors()
        .nth(2)
        .expect("a crate stands two directories below its workspace's root");
    read_from(workspace, &manifest.join("src"))
}

/// `read_from` returns the sources of `src` as [`read_within`] reads them,
/// and each file outside `src` and inside `workspace` that a module
/// declaration of those sources names, with what its own declarations
/// name in turn, sorted by key. `src` stands below `workspace`.
///
/// A source of `src` is parsed for its declarations where its text holds
/// the letters `path`: a declaration's key leaves `src` only through a
/// `path` attribute of its file. A source that the corpus filter omits is
/// parsed with the rest, and a declaration of it that names a key outside
/// `src` ends the read. A source that the module map of `src` proves dead
/// is not asked for its declarations.
///
/// # Panics
///
/// As [`read_within`] does; where `src` does not stand below `workspace`
/// or a directory's name between them is no text; where a directory from
/// `workspace` to `src` is a symbolic link or cannot be examined; as
/// [`regular`] does for a file outside `src`; and where the module
/// documentation has the reader end the read.
fn read_from(workspace: &Path, src: &Path) -> Vec<(String, String)> {
    let inside: Vec<&str> = src
        .strip_prefix(workspace)
        .expect("the source root stands below the workspace's root")
        .iter()
        .map(|part| part.to_str().expect("a directory's name is text"))
        .collect();
    // A key outside `src` leaves these directories by its text, which names
    // the compiler's file only where none of them is a link. `read_within`
    // holds `src` itself.
    let mut above = workspace.to_path_buf();
    for name in &inside[..inside.len().saturating_sub(1)] {
        above.push(name);
        let seen = fs::symlink_metadata(&above)
            .unwrap_or_else(|error| panic!("{}: {error}", above.display()));
        assert!(
            !seen.is_symlink(),
            "{}: a symbolic link on the way to the source root",
            above.display()
        );
    }
    let mut files = read_within(src);
    // A source that the module map proves dead stands in no build, so the
    // reader asks it for no declaration. The corpus of `src` alone holds a
    // label for each source that the filter keeps, less the sources that
    // its module map drops as dead.
    let kept: Vec<&(String, String)> = files.iter().filter(|(path, _)| !excluded(path)).collect();
    let unnamed = std::sync::Arc::new(index::Definitions::new());
    let parses = of_each(&kept, |path, text| vec![index::parse(path, text, &unnamed)]);
    let of_src = Corpus::of(parses, &files, false);
    // A map that gave up before its dead set held has proved no source dead.
    assert!(
        of_src.settled(),
        "the module map over the {} sources of the source root did not settle its dead routes",
        kept.len()
    );
    let built = of_src.modules;
    let parsed: Vec<&(String, String)> = files
        .iter()
        .filter(|(_, text)| text.contains("path"))
        .filter(|(path, _)| excluded(path) || built.contains_key(path))
        .collect();
    let mut pending = of_each(&parsed, |path, text| named(path, text, None));
    // Each key outside `src` that a declaration names, with the file's
    // text, or `None` for a key that names no file or that is not read;
    // and each followed key with the mode that loads it and whether each
    // load of it so far stands under a `test` gate.
    let mut texts: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut followed: BTreeMap<String, (bool, bool)> = BTreeMap::new();
    while let Some(declaration) = pending.pop() {
        let mut read = false;
        for key in &declaration.keys {
            let text = texts
                .entry(key.clone())
                .or_insert_with(|| regular(workspace, &inside, key));
            let Some(text) = text else { continue };
            read = true;
            if excluded(key) {
                // The corpus omits the file by its name. A build without `test`
                // compiles it where neither the declaration nor a load above it
                // on this route stands under a `test` gate, and the scan would
                // then pass it unread.
                assert!(
                    declaration.test_gated,
                    "{}: module {} names {key}, which the corpus filter omits, outside a `test` gate",
                    declaration.site, declaration.name
                );
                continue;
            }
            let gated = declaration.test_gated;
            // The file's declarations are asked at its first load, and once
            // more at its first load outside every `test` gate where each load
            // before it stood under one: a gate holds for the files below it on
            // its own route alone.
            let asked = match followed.get(key) {
                None => true,
                Some(&(mode, all_gated)) => {
                    assert!(
                        mode == declaration.by_path,
                        "{key}: a file outside the source root is loaded both by a `path` and by its name"
                    );
                    all_gated && !gated
                }
            };
            if asked {
                followed.insert(key.clone(), (declaration.by_path, gated));
                let below = named(key, text, Some(declaration.by_path)).into_iter();
                pending.extend(below.map(|below| Named {
                    test_gated: below.test_gated || gated,
                    ..below
                }));
            }
        }
        // The module map passes by a plain declaration with no file.
        assert!(
            read || declaration.by_path,
            "{}: module {} names no file outside the source root",
            declaration.site,
            declaration.name
        );
    }
    files.extend(
        texts
            .into_iter()
            .filter_map(|(key, text)| Some((key, text?))),
    );
    files.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
    files
}

/// An active out-of-line declaration whose candidate keys stand outside
/// the source root.
struct Named {
    /// The declaring file and the declaration's place.
    site: String,
    name: String,
    /// Whether the declaration carries a `path`: the lookup mode of the
    /// file it names, as the module map holds a file's modes.
    by_path: bool,
    /// Whether each build without `test` leaves the declaration out: by
    /// its own attributes, an inline module around it or its file, or, for
    /// a declaration of a followed file, by a `test` gate on the load that
    /// the file is asked under or on a load above that one.
    test_gated: bool,
    keys: Vec<String>,
}

/// `of` of each source of `sources`, by its path and its text, in their
/// order. The sources are parsed on the host's threads: the parse is most
/// of the read's time, and one source's parse reads nothing of another's.
#[expect(
    clippy::disallowed_methods,
    reason = "the corpus reader parses source text outside simulation, and its result keeps the sources' order"
)]
fn of_each<T: Send>(
    sources: &[&(String, String)],
    of: impl Fn(&str, &str) -> Vec<T> + Sync,
) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let share = sources.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = sources
            .chunks(share)
            .map(|sources| {
                let each = |(path, text): &&(String, String)| of(path, text);
                scope.spawn(move || sources.iter().flat_map(each).collect::<Vec<_>>())
            })
            .collect();
        let ended = |worker: std::thread::ScopedJoinHandle<'_, Vec<T>>| {
            worker
                .join()
                .unwrap_or_else(|ended| std::panic::resume_unwind(ended))
        };
        workers.into_iter().flat_map(ended).collect()
    })
}

/// The declarations of `source` that name a key outside the source root.
/// `by_path` is the mode by which a followed declaration loads `source`,
/// and `None` for a file under `src`, whose mode the reader does not hold.
///
/// # Panics
///
/// For a file outside `src`, where a macro of it can declare a module,
/// where it declares `mod r#mod;`, where a declaration inside an inline
/// module has a `path` of its own or on an inline module around it, and
/// where the scan records an `include!` of it. The reader follows no
/// include, and the module map does not fail on every include of such a
/// file: the include's join can give a key that is not the file the build
/// includes, and the map takes with no failure one that names a file under
/// `src`. For a file under `src`, where an inline module
/// takes its children from outside `src`, since the reader would follow the
/// plain declarations below it and not a module that a macro there
/// declares; where a declaration's keys outside `src` differ between
/// the two lookup modes; and, where the corpus filter omits the file,
/// where a declaration names a key outside `src`. For either, where a declaration whose keys stand
/// outside `src` writes a `..` behind a name, and where such a key holds
/// a control character.
fn named(source: &str, text: &str, by_path: Option<bool>) -> Vec<Named> {
    let parsed = index::parse(source, text, &std::sync::Arc::default());
    if by_path.is_some() {
        assert!(
            parsed.possible_modules.is_empty() && parsed.item_macros.is_empty(),
            "{source}: a macro of a file outside the source root can declare a module"
        );
        if let Some(key) = parsed.includes.first() {
            panic!("{source}: a file outside the source root holds an include, of {key}");
        }
        // A module can be named `mod` by the raw name alone. The module map
        // takes the flat file `mod.rs` of such a declaration as one that owns
        // its directory, and the compiler looks for its children under `mod/`.
        let raw = |declaration: &modules::Declaration| {
            !declaration.is_inline && declaration.active && declaration.external.name == "mod"
        };
        assert!(
            !parsed.modules.iter().any(raw),
            "{source}: a file outside the source root declares `mod r#mod;`"
        );
    } else if let Some(holder) = parsed.modules.iter().find(|declaration| {
        let outside = |mode| modules::children_outside(source, declaration, mode);
        declaration.is_inline && declaration.active && (outside(true) || outside(false))
    }) {
        panic!(
            "{source}:{}: an inline module of a file under the source root takes its children from outside it",
            holder.place
        );
    }
    let live = |declaration: &&modules::Declaration| !declaration.is_inline && declaration.active;
    let leaving = |declaration: &modules::Declaration| {
        let keys = outside(source, declaration, by_path.unwrap_or(true));
        let site = format!("{source}:{}", declaration.place);
        assert!(
            by_path.is_some() || keys.is_empty() || !excluded(source),
            "{site}: a file that the corpus filter omits names a module outside the source root"
        );
        assert!(
            by_path.is_some() || keys == outside(source, declaration, false),
            "{site}: a module path out of the source root depends on how its file is loaded"
        );
        // What the declaration writes on the way to its file: the path or the
        // name of each inline module around it, then its own path.
        let written = declaration
            .inline
            .iter()
            .map(|part| part.path.as_deref().unwrap_or(&part.name))
            .chain(declaration.external.path.as_deref());
        let mut behind = written
            .flat_map(|path| path.split('/'))
            .skip_while(|part| matches!(*part, "" | "." | ".."));
        assert!(
            keys.is_empty() || !behind.any(|part| part == ".."),
            "{site}: a module path out of the source root holds a `..` behind a name"
        );
        // The compiler reads a line break written as CR LF inside a literal as
        // LF alone, where the parse gives a raw literal as it is written.
        assert!(
            !keys.iter().any(|key| key.contains(char::is_control)),
            "{site}: a module path out of the source root holds a control character"
        );
        // Inside a function's block the compiler looks for such a module's file
        // under another directory than the module map does.
        let inline_path = declaration.inline.iter().any(|part| part.path.is_some());
        let by_a_path = declaration.external.path.is_some() || inline_path;
        assert!(
            by_path.is_none() || declaration.inline.is_empty() || !by_a_path,
            "{site}: a `path` on the way to a module inside an inline module of a file outside the source root"
        );
        (!keys.is_empty()).then(|| Named {
            site,
            name: declaration.external.name.clone(),
            by_path: declaration.external.path.is_some(),
            test_gated: declaration.test_gated,
            keys,
        })
    };
    parsed
        .modules
        .iter()
        .filter(live)
        .filter_map(leaving)
        .collect()
}

/// The candidate keys of `declaration` in `source` that stand outside the
/// source root, as `modules::candidates` gives them under the lookup mode
/// `loaded_by_path`; none for a path the module map refuses.
fn outside(source: &str, declaration: &modules::Declaration, loaded_by_path: bool) -> Vec<String> {
    modules::candidates(source, declaration, loaded_by_path)
        .unwrap_or_default()
        .iter()
        .filter(|key| key.starts_with(".."))
        .map(|key| key.to_str().expect("a key is text").to_owned())
        .collect()
}

/// The text of the file that `key` names, a key outside the source root
/// whose directories from the workspace's root are `inside`; `None` where
/// the key names no file, leaves `workspace`, or names again the directory
/// it has just left, under which the file has another key.
///
/// The read holds the checks of the shared walk
/// (`crate::oracle::guard_tests::sources_within`) for one file: no link, a
/// regular file that is the same file once opened, at most [`SOURCE_MAX`]
/// bytes, and text. It holds each directory from the workspace's root to
/// the file to a directory that is no link at the time it is examined,
/// since an open by path follows one.
///
/// # Panics
///
/// On a link, on an entry of another type than the read needs, on a file
/// above the bound or that is no text, and on any error but an entry that
/// is absent when it is examined: a file that is removed between that look
/// and its open ends the read.
fn regular(workspace: &Path, inside: &[&str], key: &str) -> Option<String> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let names: Vec<&str> = key.split('/').collect();
    let left = names.iter().take_while(|name| **name == "..").count();
    let kept = inside.len().checked_sub(left)?;
    if inside.get(kept) == names.get(left) {
        return None;
    }
    // The entry at `path`, or `None` for an absent one.
    let entry = |path: &Path| match fs::symlink_metadata(path) {
        Ok(seen) => {
            assert!(
                !seen.is_symlink(),
                "{key}: a symbolic link at {}",
                path.display()
            );
            Some(seen)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => panic!("{key}: {}: {error}", path.display()),
    };
    let mut path = workspace.to_path_buf();
    let (file, directories) = names[left..].split_last()?;
    for name in inside[..kept].iter().chain(directories) {
        path.push(name);
        assert!(
            entry(&path)?.is_dir(),
            "{key}: no directory at {}",
            path.display()
        );
    }
    path.push(file);
    let seen = entry(&path)?;
    assert!(seen.is_file(), "{key}: no regular file");
    let opened = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .unwrap_or_else(|error| panic!("{key}: {error}"));
    let meta = opened
        .metadata()
        .unwrap_or_else(|error| panic!("{key}: {error}"));
    let same = (seen.dev(), seen.ino()) == (meta.dev(), meta.ino());
    assert!(meta.is_file() && same, "{key}: replaced behind its type");
    let mut text = String::new();
    let read = opened.take(SOURCE_MAX + 1).read_to_string(&mut text);
    let len = read.unwrap_or_else(|error| panic!("{key}: {error}")) as u64;
    assert!(len <= SOURCE_MAX, "{key}: {len} bytes, above {SOURCE_MAX}");
    Some(text)
}

/// `read_within` returns Rust sources sorted by their paths relative to
/// `root`.
///
/// # Panics
///
/// `read_within` panics if metadata lookup fails, `root` has a file type
/// other than directory (including a symbolic link), or
/// `crate::oracle::guard_tests::sources` panics while walking `root`.
pub(in super::super) fn read_within(root: &Path) -> Vec<(String, String)> {
    let kind = std::fs::symlink_metadata(root).unwrap().file_type();
    assert!(!kind.is_symlink(), "{}: a symbolic link", root.display());
    assert!(kind.is_dir(), "{}: no directory", root.display());
    let mut paths = Vec::new();
    crate::oracle::guard_tests::sources(root, root, &mut paths);
    paths.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
    paths
}

pub(super) fn excluded(path: &str) -> bool {
    path == "tests.rs"
        || path.ends_with("/tests.rs")
        || path.starts_with("tests/")
        || path.contains("/tests/")
}
