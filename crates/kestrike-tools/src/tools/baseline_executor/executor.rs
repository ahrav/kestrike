//! The build of a kind's baseline executor, step for step. [`built`] makes the refusals of its two
//! paths, of its caller's environment, of a Git older than its children's settings need, of the
//! checkout and of the copy's name ahead of any write,
//! makes the start tree with the kind's overlay, whose own refusals come behind the worktree's making,
//! builds the library's test target there, and publishes the one executable the build names as the
//! copy a measured run starts. The settings of its children bind every Git it starts behind the
//! release check. Two probes run ahead of that check with the caller's home, the listing of Git's
//! local variables and `git version`: under a Git older than 2.32 those two read the caller's Git
//! configuration, and the tool then refuses and builds nothing.
//!
//! A refused run leaves no staged file and no entry under the copy's name that it did not link. It
//! leaves the start tree where it stands, and the next run takes a new `tree`.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::compiled::compiled;
use super::environment::{children, refused, supported};
use super::kind::Kind;
use super::overlay::laid;
use super::published::published;
use super::repository::{text, whole, words};
use crate::environ::{Environ, get};

/// What one run of the tool is given.
pub(super) struct Run<'a> {
    pub(super) kind: &'a Kind<'a>,
    /// The top level of the checkout whose `HEAD` holds the kind's module.
    pub(super) top: &'a Path,
    /// Where the start tree is made: an absolute path that names no entry, under a directory that
    /// only the caller writes. The caller keeps that path, each directory above it and the tree
    /// itself from every other writer, from before the run starts until it returns: the tool makes
    /// the tree, writes the overlay and checks it by each path's name.
    pub(super) tree: &'a OsStr,
    /// The directory that receives the copy: an absolute path of the characters [`PRINTED`] names.
    pub(super) into: &'a OsStr,
    /// The environment the tool was started in.
    pub(super) caller: &'a Environ,
}

/// The characters of an `into` beside letters and digits. The copy's path stands unquoted in the
/// printed line, and a path of these characters holds no white space and nothing a shell reads.
const PRINTED: &str = "/._-";

/// Cargo looks for a configuration file under these names in a `.cargo` directory and in its home.
const CONFIGURATION: [&str; 2] = ["config.toml", "config"];

/// `configured` returns the first entry matching a Cargo configuration path outside `tree`. The
/// search checks [`CONFIGURATION`] in the `.cargo` directory of each ancestor of `tree`, nearest
/// first, then in Cargo's home: `CARGO_HOME` where `children` holds it, else `.cargo` under their
/// `HOME`. The search starts at the nearest existing ancestor of `tree`, with links resolved. A
/// link counts as an entry, whatever its target.
///
/// # Errors
///
/// During ancestor resolution, `configured` skips `NotFound` and returns the path and error kind
/// for every other error. The lookup of a name skips `NotFound` and `NotADirectory` and returns
/// the path and error kind for every other error.
pub(super) fn configured(tree: &Path, children: &Environ) -> Result<Option<PathBuf>, String> {
    let failed = |path: &Path, error: &io::Error| format!("{}: {:?}", path.display(), error.kind());
    let mut above = tree.parent();
    let stood = loop {
        let Some(directory) = above else {
            break PathBuf::from("/");
        };
        match fs::canonicalize(directory) {
            Ok(stood) => break stood,
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => above = directory.parent(),
            Err(error) => return Err(failed(directory, &error)),
        }
    };
    let home = get(children, "CARGO_HOME").map(PathBuf::from);
    let home = home.or_else(|| get(children, "HOME").map(|home| Path::new(home).join(".cargo")));
    let places = stood.ancestors().map(|directory| directory.join(".cargo"));
    for place in places.chain(home) {
        for name in CONFIGURATION {
            let file = place.join(name);
            match fs::symlink_metadata(&file) {
                Ok(_) => return Ok(Some(file)),
                Err(absent)
                    if matches!(
                        absent.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) => {}
                Err(error) => return Err(failed(&file, &error)),
            }
        }
    }
    Ok(None)
}

/// Whether an entry stands at `path`, read with no link followed: `Ok(false)` for a path that names
/// no entry, and the path with the error's kind for a lookup that fails otherwise, since an entry
/// that cannot be read is not shown to be absent.
pub(super) fn stands(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("{}: {:?}", path.display(), error.kind())),
    }
}

/// `built` builds the baseline's executor of `run.kind` and returns the line a pass prints, without
/// its line feed: the copy's path, `sha256` and the copy's digest, `codegen-units=1`, and the
/// compiler's version.
///
/// # Errors
///
/// One refusal, the words behind the tool's name, for the first step that fails, in this order:
/// `tree and into are not both set`; `tree and into are not both absolute paths`; `TREE stands`,
/// or the path with the error's kind where its lookup fails otherwise than as absent;
/// `INTO is no directory`; `INTO holds a character outside A-Z a-z 0-9 / . _ -`; the refusals of
/// `environment::refused`; the refusals of `environment::supported`, of a Git older than the
/// release the children's settings need and of a Git whose version cannot be read; `TOP is no
/// checkout's root`; Git's refusal of a `HEAD` that names no
/// commit; `COPY stands`, or the path with the error's kind as for the tree; the status read's
/// command with Git's words where Git warns beside its status of the checkout;
/// `the checkout of HEAD is not clean`; `FILE is a Cargo configuration file outside the start tree`
/// when [`configured`] returns `Some(FILE)`, or the error from [`configured`]; and then the
/// refusals of `overlay::laid`, `compiled::compiled` and `published::published`.
pub(super) fn built(run: &Run<'_>, said: &mut dyn Write) -> Result<String, String> {
    let (kind, top) = (run.kind, run.top);
    if run.tree.is_empty() || run.into.is_empty() {
        return Err("tree and into are not both set".to_owned());
    }
    let (tree, receiving) = (Path::new(run.tree), Path::new(run.into));
    if !(tree.is_absolute() && receiving.is_absolute()) {
        return Err("tree and into are not both absolute paths".to_owned());
    }
    if stands(tree)? {
        return Err(format!("{} stands", tree.display()));
    }
    if !receiving.is_dir() {
        return Err(format!("{} is no directory", receiving.display()));
    }
    let printed = |byte: u8| byte.is_ascii_alphanumeric() || PRINTED.as_bytes().contains(&byte);
    let into = run.into.to_str().filter(|into| into.bytes().all(printed));
    let into = into.ok_or_else(|| {
        format!(
            "{} holds a character outside A-Z a-z 0-9 / . _ -",
            receiving.display()
        )
    })?;
    let children = children(run.caller);
    refused(run.caller, &children)?;
    supported(&children)?;
    let root = text(&children, top, &words(["rev-parse", "--show-toplevel"]));
    let rooted = root.is_ok_and(|root| {
        let named = Path::new(root.strip_suffix('\n').unwrap_or(&root));
        fs::canonicalize(top).is_ok_and(|top| top == named)
    });
    if !rooted {
        return Err(format!("{} is no checkout's root", top.display()));
    }
    let read = words(["rev-parse", "--verify", "HEAD^{commit}"]);
    let head = text(&children, top, &read)?;
    let head = head.trim_end();
    let copy = format!("{into}/{}{}-{head}", kind.copy, kind.start);
    if stands(Path::new(&copy))? {
        return Err(format!("{copy} stands"));
    }
    let read = words(["status", "--porcelain", "--untracked-files=all"]);
    if !whole(&children, top, &read)?.is_empty() {
        return Err(format!("the checkout of {head} is not clean"));
    }
    if let Some(file) = configured(tree, &children)? {
        return Err(format!(
            "{} is a Cargo configuration file outside the start tree",
            file.display()
        ));
    }
    laid(kind, top, head, tree, &children)?;
    let compiled = compiled(kind, tree, &children, said)?;
    let sum = published(
        kind,
        &compiled.executable,
        [into, &copy],
        tree,
        &children,
        said,
    )?;
    Ok(format!(
        "{copy} sha256 {sum} codegen-units=1 {}",
        compiled.version
    ))
}
