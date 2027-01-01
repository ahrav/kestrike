//! The library of this crate checks for macOS, whose writers check and edit it on their own host. The
//! launcher builds its tools on Linux alone, so no run of a tool shows that.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::restart::bounded;

const TARGET: &str = "aarch64-apple-darwin";
/// A check of the library and its dependencies from nothing, on a host that runs other builds.
const LIMIT: Duration = Duration::from_secs(900);

/// The case needs the target's standard library beside the compiler that builds the cases, which
/// `rustup target add aarch64-apple-darwin` installs. Where it is not there the case says so and passes,
/// and it fails where `KESTRIKE_REQUIRE_BODY` requires its body.
#[test]
fn the_library_checks_for_macos_where_the_target_s_standard_library_is_installed() {
    let mut asked = Command::new("rustc");
    asked.args(["--print", "target-libdir", "--target", TARGET]);
    asked.current_dir(env!("CARGO_MANIFEST_DIR"));
    let printed = bounded(asked, LIMIT);
    let place = String::from_utf8(printed.stdout).expect("a path of the toolchain");
    if !printed.status.success() || !Path::new(place.trim_end()).is_dir() {
        let premise = format!("the toolchain holds no standard library for {TARGET}");
        assert!(
            std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
            "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {premise}"
        );
        eprintln!("not run: {premise}");
        return;
    }
    let mut check =
        Command::new(std::env::var_os("CARGO").expect("Cargo names itself to the cases"));
    let words = ["check", "--quiet", "--locked", "--lib", "--target", TARGET];
    check.args(words).args(["--message-format", "short"]);
    check.current_dir(env!("CARGO_MANIFEST_DIR"));
    let built = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("macos-library");
    check.env("CARGO_TARGET_DIR", built);
    let checked = bounded(check, LIMIT);
    let said = String::from_utf8_lossy(&checked.stderr);
    let errors: Vec<&str> = said
        .lines()
        .filter(|line| line.contains(": error"))
        .collect();
    assert!(checked.status.success(), "{}", errors.join("\n"));
}
