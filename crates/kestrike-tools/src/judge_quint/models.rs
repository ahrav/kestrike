//! The files a Quint judgment binds and their digests. A caller lists once with [`model_files`],
//! reads once with [`model_digests`] and hands the one [`Listing`] to every rule that binds the
//! files, so each rule names the bytes of the same read.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::read_below;
use crate::environ::Environ;
use crate::genmc::refusal::Error;
use crate::json::{Object, Value};
use crate::judges;
use crate::kani::compiled_sources;
use crate::ownership::ignored;
use crate::text::Text;

/// The directory below the checkout's top that holds the models and their scripts.
pub const MODELS: &str = "quint";
/// The endings of the names under [`MODELS`] that a judgment binds.
pub const ENDINGS: [&str; 2] = [".qnt", ".py"];
/// A judgment binds the tracked files that match these pathspecs in addition to those under
/// `crates/kestrike` and `crates/spdk-sys`.
pub const WRITER: [&str; 7] = [
    "crates/kestrike-tools",
    "crates/kept-threads",
    "crates/unit-test-attribute",
    "scripts/tool.sh",
    "Cargo.lock",
    ".cargo/config.toml",
    ".github/workflows/agent-checks.yml",
];

/// The judge whose compiled sources a judgment binds, by its name in [`judges::NAMES`].
pub const JUDGE: &str = "judge_quint";

/// The package directory below the checkout's top that [`judges::files`] names its paths under.
const PACKAGE: &str = "crates/kestrike-tools";

/// `judge_files` returns the checkout-relative source paths of [`JUDGE`] in the order
/// [`judges::files`] gives them.
pub fn judge_files() -> Vec<PathBuf> {
    judges::files(JUDGE)
        .expect("JUDGE stands in judges::NAMES")
        .iter()
        .map(|path| Path::new(PACKAGE).join(path))
        .collect()
}

pub fn bound_files(top: &Path, environ: &Environ) -> Result<Vec<PathBuf>, Error> {
    let mut files = model_files(top, environ)?;
    files.extend(judge_files());
    Ok(files)
}

/// `with_judge` gives the identity record's `models`: the digests of the listing of
/// [`model_files`] and then the member [`JUDGE`] with [`judges::digest`] of the sources this binary
/// was built from.
pub fn with_judge(models: &Object) -> Object {
    let mut bound = models.clone();
    let digest = judges::digest(JUDGE).expect("JUDGE stands in judges::NAMES");
    bound.insert(JUDGE, Value::String(Text::from(digest)));
    bound
}

/// The digest of each distinct listed path, in the order of its first place, with the error of a
/// read that failed in place of its digest.
#[derive(Debug)]
pub struct Listing {
    entries: Vec<(Text, Result<String, Error>)>,
}

impl Listing {
    /// Each entry's repository path with the SHA-256 of its read as 64 lowercase hexadecimal digits,
    /// or with the error that read ended with.
    pub fn entries(&self) -> impl Iterator<Item = (&Text, Result<&str, &Error>)> {
        self.entries
            .iter()
            .map(|(name, read)| (name, read.as_ref().map(String::as_str)))
    }

    /// Whether the listing holds an entry for the repository path `name`, read or failed.
    pub fn holds(&self, name: &Text) -> bool {
        self.entries.iter().any(|(held, _)| held == name)
    }

    /// `digests` returns the object of each entry's repository path and digest, in the listing's
    /// order.
    ///
    /// # Errors
    ///
    /// `digests` returns the error of the first failed read in the listing's order, built anew from
    /// the one the listing holds: its class, its system error code or kind and its words.
    pub fn digests(&self) -> Result<Object, Error> {
        let mut digests = Object::new();
        for (name, read) in &self.entries {
            match read {
                Ok(digest) => {
                    digests.insert(name.clone(), Value::String(Text::from(digest.as_str())))
                }
                Err(error) => return Err(rebuilt(error)),
            }
        }
        Ok(digests)
    }
}

/// `model_files` returns the paths below `top` a judgment binds: each entry directly under
/// `<top>/quint` whose name ends in one of [`ENDINGS`], of any kind, sorted by name, and then what
/// [`compiled_sources`] lists: the workspace manifest and both crate manifests, followed by the
/// tracked paths under `crates/kestrike` and `crates/spdk-sys` and those matching the pathspecs in
/// [`WRITER`]. A `quint` that is absent, no directory, a link loop or a
/// directory that may not be listed gives no entry.
///
/// # Errors
///
/// `model_files` returns the refusal of [`compiled_sources`] as it stands, ahead of the listing of
/// `quint`. It returns [`Error::Os`] for lookup errors of `quint` other than `ENOENT`, `ENOTDIR`,
/// `EBADF` or `ELOOP`, for `read_dir` errors other than `PermissionDenied`, and for every error
/// met while iterating the directory's entries.
pub fn model_files(top: &Path, environ: &Environ) -> Result<Vec<PathBuf>, Error> {
    let sources = compiled_sources(top, environ, &WRITER)?;
    let mut names = quint_names(top)?;
    names.sort_by_cached_key(|name| Text::from_os(name));
    Ok(names
        .into_iter()
        .map(|name| Path::new(MODELS).join(name))
        .chain(sources)
        .collect())
}

/// `quint_names` lists the names under `<top>/quint` that end in one of [`ENDINGS`].
fn quint_names(top: &Path) -> Result<Vec<OsString>, Error> {
    let directory = top.join(MODELS);
    match fs::metadata(&directory) {
        Ok(status) if status.is_dir() => {}
        Ok(_) => return Ok(Vec::new()),
        Err(error) if ignored(&error) => return Ok(Vec::new()),
        Err(error) => return Err(Error::Os(error)),
    }
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok(Vec::new()),
        Err(error) => return Err(Error::Os(error)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let name = entry.map_err(Error::Os)?.file_name();
        if ENDINGS
            .iter()
            .any(|ending| name.as_bytes().ends_with(ending.as_bytes()))
        {
            names.push(name);
        }
    }
    Ok(names)
}

/// `model_digests` reads each distinct path of `files` once with [`read_below`] under `top`, in
/// the order of its first place, and returns the [`Listing`] of its repository path with the
/// SHA-256 of the bytes read or with the read's error.
pub fn model_digests(top: &Path, files: &[PathBuf]) -> Listing {
    digests_by(files, &mut |path| {
        read_below(top, path).map(|read| read.digest().to_owned())
    })
}

/// `digests_by` is [`model_digests`] with `read` in place of the read through [`read_below`].
pub(super) fn digests_by(
    files: &[PathBuf],
    read: &mut dyn FnMut(&Path) -> Result<String, Error>,
) -> Listing {
    let mut seen: HashSet<&Path> = HashSet::new();
    let entries = files
        .iter()
        .filter(|path| seen.insert(path.as_path()))
        .map(|path| (Text::from_os(path.as_os_str()), read(path)))
        .collect();
    Listing { entries }
}

/// `rebuilt` gives an error of the class, the words and, for [`Error::Os`], the system error code or
/// the kind of `error`.
pub(super) fn rebuilt(error: &Error) -> Error {
    match error {
        Error::Refusal(refusal) => Error::Refusal(refusal.clone()),
        Error::Os(error) => Error::Os(match error.raw_os_error() {
            Some(code) => io::Error::from_raw_os_error(code),
            None => io::Error::new(error.kind(), error.to_string()),
        }),
        Error::Value(words) => Error::Value(words.clone()),
        Error::Key(words) => Error::Key(words.clone()),
        Error::Type(words) => Error::Type(words.clone()),
        Error::Runtime(words) => Error::Runtime(words.clone()),
        Error::Loop(words) => Error::Loop(words.clone()),
        Error::Index(words) => Error::Index(words.clone()),
    }
}
