//! What the tool refuses of its caller's environment and what its children start with.
//!
//! A child of the tool, Git, Cargo with the compiler it starts, `cp` and the built executable alike,
//! starts with the variables of [`children`] and no other: `PATH`, `HOME` and `TMPDIR` of the caller,
//! `CARGO_HOME`, `RUSTUP_HOME` and `SPDK_PKG_CONFIG_PATH` when set by the caller,
//! and `LANG`, `GIT_NO_REPLACE_OBJECTS`, `GIT_OPTIONAL_LOCKS` and the variables of [`GIT_APART`] as
//! the tool sets them. The build adds [`TICK`]. [`children`] limits inheritance from the caller to
//! [`KEPT`] and a nonempty `TMPDIR`, independently of [`refused`]. The tool requires Git 2.32 or
//! later ([`supported`]),
//! the first release that reads each of those settings, ahead of its first read of the repository,
//! so every Git child it starts behind that check reads them: it reads no configuration and no
//! attributes file of the system's or under the caller's home and no excludes file under that
//! home, it runs no hook of a hooks'
//! directory, and a `status` read takes no optional lock and so writes no index. Two probes run
//! ahead of that check, in the same environment with the caller's home: the listing of Git's local
//! variables ([`refused`]) and `git version`. Under a Git older than 2.32 those two read the
//! caller's Git configuration; the tool then refuses and builds nothing. The checkout's own
//! configuration, attributes and
//! filters are read as they stand, so the settings promise no tree equal byte for byte to the
//! start commit's blobs where the checkout itself converts a file.

use std::ffi::OsString;

use crate::environ::{Environ, get};
use crate::git::git;

/// The variables a child takes from the caller's environment, each where the caller holds it.
/// Children inherit `CARGO_HOME`, `RUSTUP_HOME` and `SPDK_PKG_CONFIG_PATH` when the caller sets them.
const KEPT: [&str; 5] = [
    "PATH",
    "HOME",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "SPDK_PKG_CONFIG_PATH",
];

/// The variables that keep a Git child apart from each file outside the checkout that sets its
/// configuration or its attributes: the system's configuration, the configuration under the
/// caller's home, the system's attributes file, and, by one configuration value of the environment,
/// the attributes file under the caller's home, which Git reads by default with no configuration
/// that names it. Such a file would convert tracked files of the start tree at its checkout, and the
/// overlay's checks read the tree through the same conversion. Git reads `GIT_CONFIG_GLOBAL` from
/// its release 2.32 on and the three variables of a configuration value from 2.31 on, and the tool
/// refuses an older Git ([`supported`]). The
/// checkout's own configuration, attributes and exclude rules are read as they stand, a file that
/// its configuration includes among them, but for the three keys the environment sets, whose
/// values stand above the checkout's own.
///
/// A second configuration value of the environment sets the hooks' path of every Git child
/// to `/dev/null`, over a path the checkout's configuration names: a read of
/// the tool that writes an
/// index, as a `diff` or a `status` that refreshes one does, would otherwise run the checkout's
/// `post-index-change` hook in the tree it reads, behind the entries it has collected. It turns off
/// the hooks of a hooks' directory alone: a command that the checkout's configuration names under
/// another key, a checkout filter among them, is the operator's.
///
/// A third configuration value names `/dev/null` as the excludes file, in the place of the one
/// under the caller's home, which Git reads by default at `.config/git/ignore` there with no
/// configuration that names it, and of one that the checkout's configuration names by
/// `core.excludesFile`. A `status` read of the tool then ignores a path by the checkout's
/// `.gitignore` files and its `.git/info/exclude` alone: a pattern of such a file that covers a
/// file of the overlay refuses no start tree at its status check, and an untracked file of the
/// checkout that only such a pattern covers refuses the checkout at the clean check.
pub(super) const GIT_APART: [(&str, &str); 10] = [
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_CONFIG_COUNT", "3"),
    ("GIT_CONFIG_KEY_0", "core.attributesFile"),
    ("GIT_CONFIG_VALUE_0", "/dev/null"),
    ("GIT_CONFIG_KEY_1", "core.hooksPath"),
    ("GIT_CONFIG_VALUE_1", "/dev/null"),
    ("GIT_CONFIG_KEY_2", "core.excludesFile"),
    ("GIT_CONFIG_VALUE_2", "/dev/null"),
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

/// The lowest release of Git the tool starts a child of behind its release check ([`supported`]),
/// as its major and its minor number: the
/// first release that reads every setting the children's environment keeps a Git apart by. Git
/// reads `GIT_CONFIG_GLOBAL` from 2.32 on, the three variables of a configuration value of the
/// environment, `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>`, from 2.31 on,
/// `GIT_OPTIONAL_LOCKS` from 2.15 on and the key `core.hooksPath` from 2.9 on, and each other
/// setting of [`children`] is older still. A Git that does not know a variable or a key ignores it
/// with no word, so under an older Git the tool would start children that read the caller's home
/// configuration, or run the checkout's hooks, with nothing to show it. The two probes ahead of
/// the check, the listing of Git's local variables and `git version`, are such children: under a
/// Git older than this release they read the caller's Git configuration, and the tool then refuses
/// and builds nothing.
pub(super) const GIT_FLOOR: (u32, u32) = (2, 32);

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

/// `children` returns the initial child environment: variables in [`KEPT`] that `caller` sets,
/// `TMPDIR` from `caller` (defaulting to `/tmp` when unset or empty),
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

/// `release` reads a Git's release from the text `git version` prints: `git version `, a major
/// number, a dot and a minor number, each of decimal digits alone, and behind the minor number
/// nothing or a text that opens with another byte than a digit. `None` for any other text.
fn release(printed: &str) -> Option<(u32, u32)> {
    let version = printed.strip_prefix("git version ")?;
    let (major, rest) = version.split_once('.')?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let whole = |text: &str| match text.bytes().all(|byte| byte.is_ascii_digit()) {
        true => text.parse::<u32>().ok(),
        false => None,
    };
    Some((whole(major)?, whole(&rest[..digits])?))
}

/// `supported` reads the release of the Git that the tool's children start, by `git version` in
/// `children`, and refuses one below [`GIT_FLOOR`]. It reads no repository and writes nothing, and
/// the tool calls it behind [`refused`] and ahead of its first read of the repository. Its own
/// `git version`, and the listing of [`refused`] ahead of it, run before the release is known:
/// under a Git older than the floor those two read the caller's Git configuration.
///
/// # Errors
///
/// `git's version cannot be read` where Git does not start, fails, or prints another text than
/// `git version` with a release's two numbers, and `git MAJOR.MINOR is older than 2.32, the first
/// release that reads every setting the tool keeps its Git children apart by` for an older release.
pub(super) fn supported(children: &Environ) -> Result<(), String> {
    let unread = || "git's version cannot be read".to_owned();
    let printed = git(children, &["version"]).map_err(|_| unread())?;
    let (major, minor) = release(&printed).ok_or_else(unread)?;
    if (major, minor) >= GIT_FLOOR {
        return Ok(());
    }
    let (least, least_minor) = GIT_FLOOR;
    Err(format!(
        "git {major}.{minor} is older than {least}.{least_minor}, the first release that reads every setting the tool keeps its Git children apart by"
    ))
}
