//! What the tool refuses of its caller's environment and what its children start with.
//!
//! A child of the tool, Git, Cargo with the compiler it starts, `cp` and the built executable alike,
//! starts with the variables of [`children`] and no other: `PATH`, `HOME` and `TMPDIR` of the caller,
//! and `LANG`, `GIT_NO_REPLACE_OBJECTS`, `GIT_OPTIONAL_LOCKS` and the variables of [`GIT_APART`] as
//! the tool sets them. The build adds [`TICK`]. So no variable of the caller's reaches a build but
//! those three, whatever [`refused`] names, a Git child reads no configuration and no attributes
//! file of the system's or under the caller's home, a Git child that reads a configuration value
//! from its environment runs no hook of a hooks' directory, and a `status` read takes no optional
//! lock and so writes no index.

use std::ffi::OsString;

use crate::environ::{Environ, get};
use crate::git::git;

/// The variables a child takes from the caller's environment, each where the caller holds it.
const KEPT: [&str; 2] = ["PATH", "HOME"];

/// The variables that keep a Git child apart from each file outside the checkout that sets its
/// configuration or its attributes: the system's configuration, the configuration under the
/// caller's home, the system's attributes file, and, by one configuration value of the environment,
/// the attributes file under the caller's home, which Git reads by default with no configuration
/// that names it. Such a file would convert tracked files of the start tree at its checkout, and the
/// overlay's checks read the tree through the same conversion. Git reads `GIT_CONFIG_GLOBAL` from
/// its release 2.32 on and the three variables of a configuration value from 2.31 on. The
/// checkout's own configuration, attributes and exclude rules are read as they stand, a file that
/// its configuration includes among them, but for the two keys the environment sets, whose values
/// stand above the checkout's own.
///
/// A second configuration value of the environment sets the hooks' path of every Git child that
/// reads such a value to `/dev/null`, over a path the checkout's configuration names: a read of
/// the tool that writes an
/// index, as a `diff` or a `status` that refreshes one does, would otherwise run the checkout's
/// `post-index-change` hook in the tree it reads, behind the entries it has collected. It turns off
/// the hooks of a hooks' directory alone: a command that the checkout's configuration names under
/// another key, a checkout filter among them, is the operator's.
pub(super) const GIT_APART: [(&str, &str); 8] = [
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_CONFIG_COUNT", "2"),
    ("GIT_CONFIG_KEY_0", "core.attributesFile"),
    ("GIT_CONFIG_VALUE_0", "/dev/null"),
    ("GIT_CONFIG_KEY_1", "core.hooksPath"),
    ("GIT_CONFIG_VALUE_1", "/dev/null"),
];

/// The variable and the value that keep a Git child from an optional lock: a `status` read then
/// writes no index, in the checkout and in the start tree alike, where it would otherwise write
/// the entries it refreshed behind its read. A `diff` refreshes and writes an index under a
/// setting of its own, which this variable does not reach: the hooks' path of [`GIT_APART`] is
/// what keeps a hook from that write.
pub(super) const UNLOCKED: (&str, &str) = ("GIT_OPTIONAL_LOCKS", "0");

/// The variable and the value that make a test build compile the install tick a shipped build
/// compiles.
pub(super) const TICK: (&str, &str) = ("KESTRIKE_MEASURE_INSTALL_RUN", "shipped");

/// The build variables the tool refuses in its caller's environment by their whole names.
const BUILD: [&str; 17] = [
    TICK.0,
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "CARGO_BUILD_RUSTFLAGS",
    "CARGO_INCREMENTAL",
    "CARGO_BUILD_INCREMENTAL",
    "CARGO_BUILD_TARGET",
    "CARGO_TARGET_DIR",
    "CARGO_BUILD_TARGET_DIR",
    "CARGO_BUILD_BUILD_DIR",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTC",
    "CARGO_BUILD_RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
    "RUSTUP_TOOLCHAIN",
];

/// The build variables the tool refuses by an opening and an ending, with any text between the two.
const BUILD_FAMILIES: [(&str, &str); 4] = [
    ("CARGO_PROFILE_", ""),
    ("CARGO_TARGET_", "_RUSTFLAGS"),
    ("CARGO_TARGET_", "_LINKER"),
    ("CARGO_TARGET_", "_RUNNER"),
];

/// `children` returns the environment each child of the tool starts with: `PATH` and `HOME` where
/// `caller` holds them, `TMPDIR` as `caller` holds it or `/tmp` where it holds none or an empty one,
/// `LANG=C.UTF-8`, `GIT_NO_REPLACE_OBJECTS=1`, [`UNLOCKED`] and the variables of [`GIT_APART`].
pub(super) fn children(caller: &Environ) -> Environ {
    let mut environ: Environ = KEPT
        .iter()
        .filter_map(|name| Some((OsString::from(name), get(caller, name)?.clone())))
        .collect();
    let scratch = get(caller, "TMPDIR").filter(|value| !value.is_empty());
    environ.push((
        "TMPDIR".into(),
        scratch.cloned().unwrap_or_else(|| "/tmp".into()),
    ));
    environ.push(("LANG".into(), "C.UTF-8".into()));
    environ.push(("GIT_NO_REPLACE_OBJECTS".into(), "1".into()));
    environ.push((UNLOCKED.0.into(), UNLOCKED.1.into()));
    environ.extend(GIT_APART.map(|(name, value)| (name.into(), value.into())));
    environ
}

fn is_build_variable(name: &str) -> bool {
    BUILD.contains(&name)
        || BUILD_FAMILIES.iter().any(|(opening, ending)| {
            name.len() >= opening.len() + ending.len()
                && name.starts_with(opening)
                && name.ends_with(ending)
        })
}

/// `refused` returns the refusal of the first variable of `caller`, in its order, that is a build
/// variable, and then of the first variable that `git rev-parse --local-env-vars` lists and `caller`
/// holds. It starts Git in `children` and reads no repository.
///
/// # Errors
///
/// `the environment holds NAME` for such a variable, and `git's local variables cannot be listed`
/// where Git does not start, fails or lists no name.
pub(super) fn refused(caller: &Environ, children: &Environ) -> Result<(), String> {
    let held = |name: &str| format!("the environment holds {name}");
    let build = caller
        .iter()
        .filter_map(|(name, _)| name.to_str())
        .find(|name| is_build_variable(name));
    if let Some(name) = build {
        return Err(held(name));
    }
    let listed = git(children, &["rev-parse", "--local-env-vars"]).unwrap_or_default();
    if listed.trim().is_empty() {
        return Err("git's local variables cannot be listed".to_owned());
    }
    match listed.lines().find(|name| get(caller, name).is_some()) {
        Some(name) => Err(held(name)),
        None => Ok(()),
    }
}
