//! The lock of a row whose start commit tracks none. The start tree takes the `Cargo.lock` that
//! `HEAD` tracks at the checkout's top, Cargo adapts it once to the start tree's manifests, and the
//! row's build is then held to the adapted file by `--locked`. The adapted lock may leave packages
//! of `HEAD`'s out; a package it adds, or holds at another version, source or checksum, refuses the
//! row, since the build would then compile a dependency that `HEAD`'s lock does not name.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use crate::environ::Environ;
use crate::git::{failed, output, spawned};

/// A package of a lock: its name, version, source and checksum, each as the lock quotes it, and
/// empty where the lock states none.
type Package = [String; 4];

const MEMBERS: [&str; 4] = ["name", "version", "source", "checksum"];

/// `packages` returns the packages of a lock's text in ascending order: one for each `[[package]]`
/// table, with the members of [`MEMBERS`] that the table states on a line of their own.
pub(super) fn packages(lock: &str) -> Vec<Package> {
    let mut rows: Vec<Package> = Vec::new();
    let mut open = false;
    for line in lock.lines() {
        if line.starts_with('[') {
            open = line == "[[package]]";
            if open {
                rows.push(Package::default());
            }
            continue;
        }
        let Some(row) = rows.last_mut().filter(|_| open) else {
            continue;
        };
        for (member, held) in MEMBERS.iter().zip(row.iter_mut()) {
            let quoted = line
                .strip_prefix(member)
                .and_then(|rest| rest.strip_prefix(" = \""))
                .and_then(|rest| rest.strip_suffix('"'));
            if let Some(value) = quoted {
                value.clone_into(held);
            }
        }
    }
    rows.sort();
    rows
}

/// `adapted` writes `head`'s `Cargo.lock` into the start tree at `tree`, which holds none, runs
/// `cargo metadata` there once in `children`, which rewrites the lock for the start tree's
/// manifests, and holds the rewritten lock to `head`'s packages.
///
/// # Errors
///
/// Git's refusal where `head` tracks no `Cargo.lock`; the path and the error's kind for a lock
/// that cannot be written or read, an entry that stands at the lock's name among them; `Cargo does
/// not adapt HEAD's lock: LINE`, with the last line of Cargo's standard error, for a Cargo that
/// does not start or fails; and `Cargo adds or moves the package NAME VERSION in the lock it
/// adapts from HEAD's` for the first package of the adapted lock that `head`'s lock does not hold
/// with the same version, source and checksum.
pub(super) fn adapted(
    top: &Path,
    head: &str,
    tree: &Path,
    children: &Environ,
) -> Result<(), String> {
    let blob = format!("{head}:Cargo.lock");
    let read = [
        "-C".as_ref(),
        top.as_os_str(),
        "cat-file".as_ref(),
        "blob".as_ref(),
        blob.as_ref(),
    ];
    let tracked = output(children, &read).map_err(|error| error.to_string())?;
    if !tracked.status.success() {
        return Err(failed(&read, &tracked.stderr).to_string());
    }
    let path = tree.join("Cargo.lock");
    let unwritten = |error: std::io::Error| format!("{}: {:?}", path.display(), error.kind());
    let mut lock = OpenOptions::new().write(true).create_new(true).open(&path);
    let written = lock.as_mut().map_err(|error| error.kind()).map(|lock| {
        lock.write_all(&tracked.stdout)
            .and_then(|()| lock.sync_all())
    });
    match written {
        Ok(Ok(())) => drop(lock),
        Ok(Err(error)) => return Err(unwritten(error)),
        Err(kind) => return Err(format!("{}: {kind:?}", path.display())),
    }
    let started = spawned(children, "cargo", |cargo| {
        cargo.args(["metadata", "--format-version", "1"]);
        cargo.current_dir(tree).stdin(Stdio::null());
        cargo.stdout(Stdio::null()).stderr(Stdio::piped());
        Ok(())
    });
    let ran = started.and_then(|cargo| cargo.wait_with_output());
    let said = match &ran {
        Ok(ran) if ran.status.success() => None,
        Ok(ran) => Some(String::from_utf8_lossy(&ran.stderr).into_owned()),
        Err(error) => Some(format!("cargo: {:?}", error.kind())),
    };
    if let Some(said) = said {
        let last = said.lines().last().unwrap_or_default();
        return Err(format!("Cargo does not adapt HEAD's lock: {last}"));
    }
    let own = fs::read_to_string(&path).map_err(unwritten)?;
    let held = packages(&String::from_utf8_lossy(&tracked.stdout));
    match packages(&own)
        .into_iter()
        .find(|row| held.binary_search(row).is_err())
    {
        None => Ok(()),
        Some([name, version, ..]) => Err(format!(
            "Cargo adds or moves the package {name} {version} in the lock it adapts from HEAD's"
        )),
    }
}
