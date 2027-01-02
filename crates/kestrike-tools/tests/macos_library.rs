//! The library of this crate cross-checks on Linux for macOS, whose writers check and edit it on their own
//! host. The launcher builds its tools on Linux alone, so no run of a tool shows that.

#![cfg(target_os = "linux")]

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::paths::tests::Scratch;
use crate::restart::bounded;
use crate::rust_lane::unrun;
use crate::rust_lane_build::{BUILD_LIMIT, pinned, pinned_stable};
use crate::scratch_support::scratch_root;

const TARGET: &str = "aarch64-apple-darwin";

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
    let printed = bounded(asked, BUILD_LIMIT);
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
    let checked = bounded(check, BUILD_LIMIT);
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
