use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::ownership::{PathError, ignored};
use crate::text::Text;

/// `receipts` lists `<root>/chaos/receipts/*/*.json`: each directory under `chaos/receipts`, a link to
/// one included, and in it each entry whose name ends in `.json`, of any kind. The paths are relative to
/// `root` and ordered by their components.
pub(super) fn receipts(root: &Path) -> Result<Vec<PathBuf>, PathError> {
    found(root, Path::new("chaos/receipts"), |directory| {
        let mut names = Vec::new();
        for entry in entries(directory)? {
            let name = entry.file_name();
            if name.as_bytes().ends_with(b".json") {
                names.push(name);
            }
        }
        Ok(names)
    })
}

/// `runs` lists `<root>/chaos/runs/*/run.json`: each directory under `chaos/runs`, a link to one
/// included, with its entry `run.json` wherever `fs::metadata` resolves that entry, whatever the
/// target's kind. The paths are relative to `root` and ordered by their components.
pub(super) fn runs(root: &Path) -> Result<Vec<PathBuf>, PathError> {
    found(root, Path::new("chaos/runs"), |directory| {
        let path = directory.join("run.json");
        match fs::metadata(&path) {
            Ok(_) => Ok(vec!["run.json".into()]),
            Err(error) if ignored(&error) || denied(&error) => Ok(Vec::new()),
            Err(error) => Err(PathError::new(&path, error)),
        }
    })
}

/// `found` gives `top/<directory>/<name>` for each directory under `root/top` and each name `names`
/// gives for it. A `root/top` that a status read finds missing or of another kind gives no path. A
/// denied listing of `root/top`, or a denied status read of one of its entries, ends the walk with the
/// paths found so far.
fn found(
    root: &Path,
    top: &Path,
    names: impl Fn(&Path) -> Result<Vec<OsString>, PathError>,
) -> Result<Vec<PathBuf>, PathError> {
    let start = root.join(top);
    match fs::metadata(&start) {
        Ok(status) if status.is_dir() => {}
        Ok(_) => return Ok(Vec::new()),
        Err(error) if ignored(&error) => return Ok(Vec::new()),
        Err(error) => return Err(PathError::new(&start, error)),
    }
    let mut paths = Vec::new();
    for entry in entries(&start)? {
        let path = entry.path();
        let kind = entry.file_type().and_then(|kind| {
            if kind.is_symlink() {
                fs::metadata(&path).map(|status| status.file_type())
            } else {
                Ok(kind)
            }
        });
        let directory = match kind {
            Ok(kind) => kind.is_dir(),
            Err(error) if ignored(&error) => false,
            Err(error) if denied(&error) => break,
            Err(error) => return Err(PathError::new(&path, error)),
        };
        if directory {
            let directory = top.join(entry.file_name());
            for name in names(&root.join(&directory))? {
                paths.push(directory.join(name));
            }
        }
    }
    paths.sort_by_cached_key(|path| {
        path.components()
            .map(|part| Text::from_os(part.as_os_str()))
            .collect::<Vec<_>>()
    });
    Ok(paths)
}

fn entries(directory: &Path) -> Result<Vec<fs::DirEntry>, PathError> {
    let listed =
        fs::read_dir(directory).and_then(|entries| entries.collect::<io::Result<Vec<_>>>());
    match listed {
        Ok(entries) => Ok(entries),
        Err(error) if denied(&error) => Ok(Vec::new()),
        Err(error) => Err(PathError::new(directory, error)),
    }
}

fn denied(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied
}

pub(super) fn run_of(path: &Path) -> &OsStr {
    path.parent().and_then(Path::file_name).unwrap_or_default()
}
