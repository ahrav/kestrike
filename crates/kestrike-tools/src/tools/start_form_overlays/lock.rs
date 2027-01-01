//! The lock of a row whose start commit tracks none. The start tree takes the `Cargo.lock` that
//! `HEAD` tracks at the checkout's top, Cargo adapts it once to the start tree's manifests, and the
//! row's build is then held to the adapted file by `--locked`. The adapted lock may leave packages
//! of `HEAD`'s out; a package it adds, or holds at another version, source or checksum, refuses the
//! row, since the build would then compile a dependency that `HEAD`'s lock does not name.
//!
//! The reader takes a lock as Cargo writes one. It refuses a lock in which it finds no package and
//! one that opens a table other than `[[package]]`, `[metadata]` and `[[patch.unused]]`, so a
//! package under another opening text is not passed uncompared; the last two tables hold no
//! package of the build.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use super::check::ended;
use crate::environ::Environ;
use crate::git::{failed, output, spawned};
use crate::process::Interrupt;

/// A package of a lock: its name, version, source and checksum, each as the lock quotes it, and
/// empty where the lock states none.
type Package = [String; 4];

const MEMBERS: [&str; 4] = ["name", "version", "source", "checksum"];

/// The header of a package's table.
const PACKAGE: &str = "[[package]]";

/// The other table headers that Cargo writes in a lock. Neither opens a package of the build:
/// `[metadata]` holds the checksums of a lock of the first format, and `[[patch.unused]]` a patch
/// that the resolution did not use.
const PASSED: [&str; 2] = ["[metadata]", "[[patch.unused]]"];

/// `packages` returns the packages of a lock's text in ascending order: one for each `[[package]]`
/// table, with the members of [`MEMBERS`] that the table states on a line of their own. A table
/// header is a line whose first character that is no space and no tab is `[`. The lines of a
/// `[metadata]` and of a `[[patch.unused]]` table are passed over, and so is each line of a
/// package that states no member of [`MEMBERS`], its dependencies among them.
///
/// # Errors
///
/// The words that follow the lock's name. `: line N opens the table TEXT, which is none of
/// [[package]], [metadata] and [[patch.unused]]` for each other header, with the line counted
/// from 1 and `TEXT` the line as it stands: a header that is indented, one with a space inside its
/// brackets and one with a comment behind it, none of which Cargo writes, and `[root]`, which
/// Cargo reads as a package. ` holds no package` for a lock with no `[[package]]` table.
pub(super) fn packages(lock: &str) -> Result<Vec<Package>, String> {
    let mut rows: Vec<Package> = Vec::new();
    let mut open = false;
    for (at, line) in lock.lines().enumerate() {
        if line.trim_start_matches([' ', '\t']).starts_with('[') {
            open = line == PACKAGE;
            if open {
                rows.push(Package::default());
            } else if !PASSED.contains(&line) {
                return Err(format!(
                    ": line {} opens the table {line}, which is none of [[package]], [metadata] \
                     and [[patch.unused]]",
                    at + 1
                ));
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
    if rows.is_empty() {
        return Err(" holds no package".to_owned());
    }
    rows.sort();
    Ok(rows)
}

/// `adapted` writes `head`'s `Cargo.lock` into the start tree at `tree`, which holds none, runs
/// `cargo metadata` there once in `children`, which rewrites the lock for the start tree's
/// manifests, and holds the rewritten lock to `head`'s packages. The Git read of `head`'s lock
/// runs to its end. Behind it the record of signals, `interrupt`, is read, and Cargo, which can
/// wait on a registry, is waited for under that record ([`ended`]): a signal recorded by then
/// starts no Cargo, and one recorded while Cargo runs ends it.
///
/// # Errors
///
/// Git's refusal where `head` tracks no `Cargo.lock`; the path and the error's kind for a lock
/// that cannot be written or read, an entry that stands at the lock's name among them; `a signal
/// ended the row` for a signal recorded ahead of Cargo's start; `Cargo does
/// not adapt HEAD's lock: LINE`, with the last line of Cargo's standard error, for a Cargo that
/// does not start or fails, and with `cargo: Interrupted` for one that a recorded signal ended; the refusal of [`packages`] for either lock, behind `HEAD's Cargo.lock`
/// for the tracked one and `the lock Cargo adapts from HEAD's` for the adapted one; and `Cargo adds
/// or moves the package NAME VERSION in the lock it
/// adapts from HEAD's` for the first package of the adapted lock that `head`'s lock does not hold
/// with the same version, source and checksum.
pub(super) fn adapted(
    top: &Path,
    head: &str,
    tree: &Path,
    children: &Environ,
    interrupt: &Interrupt,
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
    if interrupt.recorded().is_some() {
        return Err("a signal ended the row".to_owned());
    }
    let started = spawned(children, "cargo", |cargo| {
        cargo.args(["metadata", "--format-version", "1"]);
        cargo.current_dir(tree).stdin(Stdio::null());
        cargo.stdout(Stdio::null()).stderr(Stdio::piped());
        Ok(())
    });
    let ran = started.and_then(|cargo| ended(cargo, interrupt));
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
    let held = packages(&String::from_utf8_lossy(&tracked.stdout))
        .map_err(|words| format!("HEAD's Cargo.lock{words}"))?;
    let own =
        packages(&own).map_err(|words| format!("the lock Cargo adapts from HEAD's{words}"))?;
    match own.into_iter().find(|row| held.binary_search(row).is_err()) {
        None => Ok(()),
        Some([name, version, ..]) => Err(format!(
            "Cargo adds or moves the package {name} {version} in the lock it adapts from HEAD's"
        )),
    }
}
