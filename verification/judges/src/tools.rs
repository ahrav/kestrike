//! Tool lookup and file hashing for the judge flow and the model lanes.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::lanes::Environ;
use crate::{Judged, ledger, refuse};

/// `named` returns `name` for `PATH` lookup when `variable` is unset. A set `variable` must
/// contain an absolute UTF-8 path.
pub fn named(env: &Environ, variable: &str, name: &str) -> Judged<String> {
    match env(variable) {
        None => Ok(name.to_owned()),
        Some(value) => value
            .to_str()
            .filter(|path| Path::new(path).is_absolute())
            .map(str::to_owned)
            .ok_or_else(|| refuse(format!("{variable} holds no absolute UTF-8 path"))),
    }
}

pub fn search_path(env: &Environ) -> Judged<Option<String>> {
    env("PATH")
        .map(|path| path.into_string().map_err(|_| refuse("PATH is not UTF-8")))
        .transpose()
}

pub fn tool(env: &Environ, variable: &str, name: &str, executable: bool) -> Judged<String> {
    let named = named(env, variable, name)?;
    if named.contains('/') {
        return Ok(named);
    }
    let path = search_path(env)?;
    let Ok(found) = located(&named, path.as_deref().map(OsStr::new), executable) else {
        return Ok(named);
    };
    found
        .into_os_string()
        .into_string()
        .map_err(|_| refuse(format!("the {name} on PATH has no UTF-8 path")))
}

pub fn located(name: &str, path: Option<&OsStr>, executable: bool) -> Judged<PathBuf> {
    let fits = |candidate: &Path| {
        candidate.metadata().is_ok_and(|meta| {
            meta.is_file() && (!executable || meta.permissions().mode() & 0o111 != 0)
        })
    };
    if name.contains('/') {
        let given = PathBuf::from(name);
        return fits(&given)
            .then_some(given)
            .ok_or_else(|| refuse(format!("{name} is no {}", kind(executable))));
    }
    path.iter()
        .flat_map(std::env::split_paths)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| fits(candidate))
        .ok_or_else(|| refuse(format!("no {name} on PATH")))
}

fn kind(executable: bool) -> &'static str {
    if executable {
        "executable regular file"
    } else {
        "regular file"
    }
}

/// `digest` returns the hex sha256 of a regular file.
pub fn digest(path: &Path) -> Judged<String> {
    streamed(path, &mut io::sink(), path)
}

/// `copied` creates `to` exclusively, requesting mode 0600. It copies `path` to `to`, syncs `to`,
/// and returns the hex sha256 of the bytes it wrote.
pub fn copied(path: &Path, to: &Path) -> Judged<String> {
    let fail = |error: io::Error| refuse(format!("{}: {error}", to.display()));
    let mut copy = std::fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
        .map_err(fail)?;
    let digest = streamed(path, &mut copy, to)?;
    copy.sync_all().map_err(fail)?;
    Ok(digest)
}

fn streamed(path: &Path, to: &mut dyn Write, shown: &Path) -> Judged<String> {
    let fail = |error: io::Error| refuse(format!("{}: {error}", shown.display()));
    let mut file = ledger::regular(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = file.read(&mut buffer).map_err(fail)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        to.write_all(&buffer[..read]).map_err(fail)?;
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `first_line` reads up to 4096 bytes from a regular file and decodes the prefix before the
/// first LF as UTF-8.
pub fn first_line(path: &Path) -> Judged<String> {
    let shown = path.display();
    let mut bytes = Vec::new();
    ledger::regular(path)?
        .take(4096)
        .read_to_end(&mut bytes)
        .map_err(|error| refuse(format!("{shown}: {error}")))?;
    let line = bytes.split(|b| *b == b'\n').next().unwrap_or_default();
    String::from_utf8(line.to_vec())
        .map_err(|_| refuse(format!("{shown} opens with no UTF-8 line")))
}

/// `package` returns the nearest directory above `start`'s resolved file that holds a
/// `package.json`.
pub fn package(start: &Path) -> Judged<PathBuf> {
    let shown = start.display();
    let resolved = start
        .canonicalize()
        .map_err(|error| refuse(format!("{shown}: {error}")))?;
    resolved
        .ancestors()
        .skip(1)
        .find(|dir| dir.join("package.json").is_file())
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            refuse(format!(
                "{shown} stands in no directory with a package.json"
            ))
        })
}

/// `tree` returns the hex sha256 of a listing with one line `<sha256>  <path>` for each file
/// below `root`, the path relative to `root`, the lines in byte order of the paths. It requires
/// every entry below `root` to be a regular file or a directory.
pub fn tree(root: &Path) -> Judged<String> {
    let mut files = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(below) = pending.pop() {
        let dir = root.join(&below);
        let fail = |error: io::Error| refuse(format!("{}: {error}", dir.display()));
        for entry in std::fs::read_dir(&dir).map_err(fail)? {
            let entry = entry.map_err(fail)?;
            let kind = entry.file_type().map_err(fail)?;
            let path = below.join(entry.file_name());
            let shown = path
                .to_str()
                .filter(|shown| !shown.contains(char::is_control))
                .ok_or_else(|| {
                    let root = root.display();
                    refuse(format!(
                        "{root} holds a path that is not UTF-8 or holds a control character"
                    ))
                })?;
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                files.push(shown.to_owned());
            } else {
                return Err(refuse(format!(
                    "{} holds {shown}, a link or no regular file",
                    root.display()
                )));
            }
        }
    }
    files.sort_unstable();
    let mut listed = String::new();
    for file in &files {
        listed.push_str(&format!("{}  {file}\n", digest(&root.join(file))?));
    }
    Ok(format!("{:x}", Sha256::digest(listed.as_bytes())))
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
