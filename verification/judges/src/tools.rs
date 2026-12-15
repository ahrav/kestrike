//! Tool lookup and file hashing for the judge flow and the model lanes.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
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
    let shown = path.display();
    let fail = |error: io::Error| refuse(format!("{shown}: {error}"));
    let mut file = ledger::regular(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = file.read(&mut buffer).map_err(fail)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
