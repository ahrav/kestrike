//! The library of this crate checks for macOS, whose writers check and edit it on their own host. The
//! launcher builds its tools on Linux alone, so no run of a tool shows that.

#![cfg(target_os = "linux")]

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::paths::tests::Scratch;
use crate::restart::bounded;
use crate::rust_lane::unrun;
use crate::rust_lane_build::{pinned_cargo, pinned_stable};
use crate::scratch_support::scratch_root;

const TARGET: &str = "aarch64-apple-darwin";
/// A check of the library and its dependencies from nothing, on a host that runs other builds.
const LIMIT: Duration = Duration::from_secs(900);

/// The case needs the target's standard library beside the workflow's pinned stable compiler, which
/// `rustup target add --toolchain <STABLE> aarch64-apple-darwin` installs. Where either is not there the
/// case says so and passes, and it fails where `KESTRIKE_REQUIRE_BODY` requires its body. The check
/// compiles the library and runs nothing of it.
#[test]
fn the_library_checks_for_macos_where_the_target_s_standard_library_is_installed() {
    let stable = pinned_stable();
    let Some((cargo, _)) = pinned_cargo(&stable, "the library is not checked for macOS") else {
        return unrun(&format!("no cargo and rustc {stable} on PATH"));
    };
    // `RUSTC` takes the place of a compiler that a Cargo configuration names, so the check has the
    // compiler that is asked for its libraries.
    let started = |program: &Path, words: &[&str]| {
        let mut command = Command::new(program);
        command
            .args(words)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env("RUSTUP_TOOLCHAIN", &stable)
            .env("RUSTUP_AUTO_INSTALL", "0")
            .env("RUSTC", "rustc");
        command
    };
    let asked = ["--print", "target-libdir", "--target", TARGET];
    let printed = bounded(started(Path::new("rustc"), &asked), LIMIT);
    assert!(printed.status.success(), "{printed:?}");
    let place = String::from_utf8(printed.stdout).expect("a path of the toolchain");
    let core = match fs::read_dir(place.trim_end()) {
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        listed => listed
            .and_then(|entries| {
                entries
                    .map(|entry| Ok(entry?.file_name()))
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap_or_else(|error| panic!("{place}: {error}"))
            .iter()
            .any(|name| name.to_string_lossy().starts_with("libcore-")),
    };
    if !core {
        return unrun(&format!(
            "the toolchain {stable} holds no standard library for {TARGET}"
        ));
    }
    let scratch = Scratch::within(scratch_root(), "macos-library");
    let words = ["check", "--quiet", "--locked", "--lib", "--target", TARGET];
    let mut check = started(&cargo, &words);
    check
        .args(["--message-format", "short"])
        .env("CARGO_TARGET_DIR", scratch.0.join("target"))
        .env("CARGO_BUILD_BUILD_DIR", scratch.0.join("target"));
    let checked = bounded(check, LIMIT);
    let said = String::from_utf8_lossy(&checked.stderr);
    let lines: Vec<&str> = said
        .lines()
        .filter(|line| !line.contains(": warning"))
        .collect();
    let last = &lines[lines.len().saturating_sub(40)..];
    assert!(
        checked.status.success(),
        "{}: {}",
        checked.status,
        last.join("\n")
    );
}
