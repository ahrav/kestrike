//! The library of this crate checks for macOS, whose writers check and edit it on their own host. The
//! launcher builds its tools on Linux alone, so no run of a tool shows that.

#![cfg(target_os = "linux")]

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::paths::tests::Scratch;
use crate::restart::bounded;
use crate::rust_lane::unrun;
use crate::rust_lane_build::{executable_by_user, pinned_stable};
use crate::scratch_support::scratch_root;

const TARGET: &str = "aarch64-apple-darwin";
/// A check of the library and its dependencies from nothing, on a host that runs other builds.
const LIMIT: Duration = Duration::from_secs(900);

/// `pinned` gives the whole paths of Cargo and of `rustc` in the toolchain `stable`, as `rustup` names
/// them, or the reason why the host has neither: no `rustup` on the search path, or no such toolchain in
/// its list. A `cargo` or a `rustc` of the search path can be another release, or a stand-in. The first
/// `rustup` there is trusted, with the toolchains that it holds.
///
/// # Panics
///
/// `rustup` fails, or what it names for a toolchain of its list is no file.
fn pinned(stable: &str) -> Result<[PathBuf; 2], String> {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let rustup = std::env::split_paths(&path)
        .map(|directory| directory.join("rustup"))
        .find(|found| found.is_file() && executable_by_user(found))
        .ok_or("no rustup on PATH")?;
    let asked = |words: &[&str]| {
        let mut command = Command::new(&rustup);
        command.args(words).env("RUSTUP_AUTO_INSTALL", "0");
        let ended = bounded(command, LIMIT);
        assert!(ended.status.success(), "rustup {words:?}: {ended:?}");
        String::from_utf8(ended.stdout).expect("rustup prints text")
    };
    let of_the_pin = |line: &str| {
        let name = line.split_whitespace().next().unwrap_or_default();
        let host = name.strip_prefix(stable);
        host.is_some_and(|host| host.is_empty() || host.starts_with('-'))
    };
    if !asked(&["toolchain", "list"]).lines().any(of_the_pin) {
        return Err(format!("rustup lists no toolchain {stable}"));
    }
    let cargo = asked(&["which", "--toolchain", stable, "cargo"]);
    let cargo = PathBuf::from(cargo.trim_end());
    let pair = [cargo.clone(), cargo.with_file_name("rustc")];
    for program in &pair {
        assert!(program.is_absolute() && program.is_file(), "{program:?}");
    }
    Ok(pair)
}

/// The case needs the target's `core` library in the workflow's pinned stable toolchain, which
/// `rustup target add --toolchain <STABLE> aarch64-apple-darwin` installs. Where the toolchain or that
/// library is not there the case tries to say so and passes, and it fails where `KESTRIKE_REQUIRE_BODY`
/// requires its body: a pass under that variable alone shows that the check ran. Every other end of a
/// program that it starts fails it. The check compiles the library and runs nothing of it.
#[test]
fn the_library_checks_for_macos_where_the_target_s_standard_library_is_installed() {
    let stable = pinned_stable();
    let [cargo, rustc] = match pinned(&stable) {
        Ok(pair) => pair,
        Err(reason) => return unrun(&reason),
    };
    let mut asked = Command::new(&rustc);
    asked.args(["--print", "target-libdir", "--target", TARGET]);
    let printed = bounded(asked, LIMIT);
    assert!(printed.status.success(), "{printed:?}");
    let place = String::from_utf8(printed.stdout).expect("a path of the toolchain");
    let place = Path::new(place.trim_end());
    assert!(place.is_absolute(), "{place:?}");
    let held: Vec<PathBuf> = match fs::read_dir(place) {
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        listed => listed
            .and_then(|entries| entries.map(|entry| Ok(entry?.path())).collect())
            .unwrap_or_else(|error| panic!("{place:?}: {error}")),
    };
    let core = held.iter().any(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        name.starts_with("libcore-") && name.ends_with(".rlib") && path.is_file()
    });
    if !core {
        return unrun(&format!(
            "the toolchain {stable} holds no standard library for {TARGET}"
        ));
    }
    let scratch = Scratch::within(scratch_root(), "macos-library");
    let mut check = Command::new(cargo);
    // `RUSTC` and the two empty wrappers outrank what a Cargo configuration of the host names.
    check
        .args(["check", "--quiet", "--locked", "--lib", "--target", TARGET])
        .args(["--message-format", "short"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("RUSTC", rustc)
        .env("RUSTC_WRAPPER", "")
        .env("RUSTC_WORKSPACE_WRAPPER", "")
        .env("CARGO_TARGET_DIR", scratch.0.join("target"))
        .env("CARGO_BUILD_BUILD_DIR", scratch.0.join("target"));
    let checked = bounded(check, LIMIT);
    if checked.status.success() {
        return;
    }
    let said = String::from_utf8_lossy(&checked.stderr);
    let errors = said
        .lines()
        .rev()
        .filter(|line| !line.contains(": warning"));
    let mut last: Vec<&str> = errors.take(40).collect();
    last.reverse();
    panic!("{}: {}", checked.status, last.join("\n"));
}
