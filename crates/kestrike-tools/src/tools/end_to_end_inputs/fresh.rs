//! The fresh build of the binary and its record. A shared target directory holds the records of
//! earlier builds under the same name, so the check reads none there: it makes a directory of
//! its own, names it to Cargo as the target directory and as the build directory, and takes the
//! record that the build's own artifact message names, where Cargo's word is that the compiler
//! ran. No sentence of this module holds a byte of Cargo's output, which can hold a credential.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use super::{BINARY, PACKAGE};
use crate::environ::Environ;
use crate::genmc::configuration::{NotTable, shapes_as_variable, shaping};
use crate::git::spawned;
use crate::temp_dir::make_temp_dir;
use crate::tools::cargo_config;
use crate::tools::lane_read::built::{Unit, unit_record};

/// The two variables that name a build's directories and that the check assigns itself: the
/// target directory, by Cargo's option, and the build directory, in the build's environment.
const ASSIGNED: [&str; 2] = ["CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"];

/// Whether `environ` leaves a build as the checkout states it: it holds no variable that
/// [`shapes_as_variable`] names, [`ASSIGNED`] aside. The look starts no process.
///
/// # Errors
///
/// A sentence that names the variables.
pub(crate) fn unshaped_variables(environ: &Environ) -> Result<(), String> {
    let names = environ.iter().filter_map(|(name, _)| name.to_str());
    let shapes = |name: &&str| shapes_as_variable(name) && !ASSIGNED.contains(name);
    let mut set: Vec<&str> = names.filter(shapes).collect();
    set.sort_unstable();
    set.dedup();
    match set.is_empty() {
        true => Ok(()),
        false => {
            let set = set.join(", ");
            Err(format!("the environment sets {set}, which shapes a build"))
        }
    }
}

/// Whether the environment and the Cargo configuration that a build at `top` reads leave the
/// build as the checkout states it: no variable of `environ` that [`shapes_as_variable`] names,
/// [`ASSIGNED`] aside, and no entry of the merged configuration that [`shaping`] names.
///
/// # Errors
///
/// A sentence that names the variables, or with none of them the configuration's entries, and
/// the sentence of a configuration that is not read or whose `build` or `env` is no table.
pub(crate) fn unshaped(environ: &Environ, top: &Path) -> Result<(), String> {
    unshaped_variables(environ)?;
    let config = cargo_config::merged(environ, top.as_os_str(), None, cargo_config::LIMIT)?;
    let entries = shaping(&config).map_err(|NotTable(key)| {
        format!("the cargo configuration's {key} is a value other than a table")
    })?;
    if !entries.is_empty() {
        let entries = entries.join(", ");
        return Err(format!(
            "the cargo configuration sets {entries}, which shapes a build"
        ));
    }
    Ok(())
}

/// What Cargo left of a run with `words` at `top`, with what `set` adds to the start.
///
/// # Errors
///
/// A sentence for a Cargo that does not start and for an end that is not read.
pub(crate) fn ran(
    environ: &Environ,
    top: &Path,
    words: &[&OsStr],
    set: &dyn Fn(&mut Command),
) -> Result<Output, String> {
    let started = spawned(environ, "cargo", |cargo| {
        cargo.args(words).current_dir(top);
        cargo.stdin(Stdio::null());
        cargo.stdout(Stdio::piped()).stderr(Stdio::piped());
        set(cargo);
        Ok(())
    });
    let child = started.map_err(|error| format!("cargo did not start: {error}"))?;
    let ended = child.wait_with_output();
    ended.map_err(|error| format!("cargo's end is not read: {error}"))
}

/// Cargo's list of the workspace's own packages and their targets at `top`, as
/// `cargo metadata --locked --no-deps --format-version 1` prints it.
///
/// # Errors
///
/// The sentences of a Cargo that does not start, and one for a run that ends otherwise than at
/// status 0.
pub(super) fn listed(environ: &Environ, top: &Path) -> Result<String, String> {
    let words = ["metadata", "--locked", "--no-deps", "--format-version", "1"];
    let listed = ran(environ, top, &words.map(OsStr::new), &|_| {})?;
    if !listed.status.success() {
        return Err(format!(
            "Cargo's list of targets is not read: cargo metadata ended with {}",
            listed.status
        ));
    }
    Ok(String::from_utf8_lossy(&listed.stdout).into_owned())
}

/// The record of the binary's unit that the build into `directory` left, where `messages` are
/// the JSON messages of that build: the dependency file beside the one artifact of the bin
/// target [`BINARY`] whose message reads `fresh` false, which is Cargo's word that the compiler
/// ran in this build. The record stands below `directory`, and its own directory holds no
/// other record of the unit's crate name.
///
/// # Errors
///
/// A sentence for messages that are not read, for another count than one of such artifacts, and
/// for another count than one of records of the crate name in the artifact's directory, a
/// directory outside `directory` or one that does not list among them.
pub(super) fn record(messages: String, directory: &Path) -> Result<PathBuf, String> {
    let unit = Unit {
        name: BINARY,
        kind: "bin",
        ending: ".rmeta",
        compiled: true,
    };
    let named = unit_record(messages, &unit)
        .map_err(|stop| format!("Cargo's messages are not read: {}", stop.stderr))?;
    let named = named.map_err(|count| match count {
        0 => format!("the build left no compiled unit of {BINARY}"),
        _ => format!("the build left {count} compiled units of {BINARY}, not one"),
    })?;
    let named = PathBuf::from(named.trim_end_matches('\n'));
    let stem = format!("{}-", BINARY.replace('-', "_"));
    let of_unit = |name: &OsStr| {
        let name = name.to_str();
        name.is_some_and(|name| name.starts_with(&stem) && name.ends_with(".d"))
    };
    let beside = named
        .parent()
        .filter(|beside| beside.starts_with(directory));
    let entries = beside.and_then(|beside| fs::read_dir(beside).ok());
    let mut records = Vec::new();
    for entry in entries.into_iter().flatten() {
        let unlisted = |error| format!("the build's records are not listed: {error}");
        let name = entry.map_err(unlisted)?.file_name();
        if of_unit(&name) {
            records.push(name);
        }
    }
    let stem = stem.trim_end_matches('-');
    match records.as_slice() {
        [record] if named.file_name() == Some(record) => Ok(named),
        [record] => Err(format!(
            "the fresh build's one record of {stem}, {}, is not the compiled unit's",
            record.to_string_lossy()
        )),
        _ => Err(format!(
            "the fresh build left {} records of {stem}, not one",
            records.len()
        )),
    }
}

/// The record of the binary's unit from a build that this call drives: a `cargo check` of the
/// one bin target, with the lock file held, into `directory` as the target directory and the
/// build directory.
///
/// # Errors
///
/// The sentences of a Cargo that does not start, one for a build that ends otherwise than at
/// status 0, and the sentences of [`record`].
fn compiled(environ: &Environ, top: &Path, directory: &Path) -> Result<PathBuf, String> {
    let words = ["check", "--locked", "--message-format=json", "-p", PACKAGE];
    let mut words = words.map(OsStr::new).to_vec();
    words.extend(["--bin", BINARY, "--target-dir"].map(OsStr::new));
    words.push(directory.as_os_str());
    let built = ran(environ, top, &words, &|cargo| {
        cargo.env(ASSIGNED[1], directory);
    })?;
    if !built.status.success() {
        return Err(format!(
            "the build of {BINARY} failed: cargo check ended with {}, and cargo check --locked \
             -p {PACKAGE} --bin {BINARY} prints its diagnostics",
            built.status
        ));
    }
    record(
        String::from_utf8_lossy(&built.stdout).into_owned(),
        directory,
    )
}

/// What `read` gives of the record of a fresh build of the binary at `top`. The build stands
/// in a new directory below the checkout's `target`, of mode 0700, which this call makes and
/// removes behind `read`, on a fault as well.
///
/// # Errors
///
/// A sentence for a directory that is not made, the sentences of the build and of its record,
/// the error of `read`, and, behind a `read` that gave its answer, a sentence for a directory
/// that is not removed.
pub(super) fn built<T>(
    environ: &Environ,
    top: &Path,
    read: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let target = top.join("target");
    let unmade = |error: &dyn std::fmt::Display| {
        format!(
            "no directory is made for the build below {}: {error}",
            target.display()
        )
    };
    fs::create_dir_all(&target).map_err(|error| unmade(&error))?;
    let directory = make_temp_dir("end-to-end-inputs.", &target).map_err(|error| unmade(&error))?;
    let read = compiled(environ, top, &directory).and_then(|record| read(&record));
    let removed = fs::remove_dir_all(&directory);
    match (read, removed) {
        (Ok(_), Err(error)) => Err(format!(
            "the build's directory {} is not removed: {error}",
            directory.display()
        )),
        (read, _) => read,
    }
}

#[cfg(test)]
#[path = "fresh_tests.rs"]
mod tests;
