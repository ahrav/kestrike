//! The library that ships, built once for a test process.
//!
//! The crate's shipped library is the one the release command for the crate
//! alone builds, `cargo build --locked --release -p kestrike-c`. A build of
//! the whole workspace unifies features across its members, a test feature
//! that defines `pthread_create` and `pthread_detach` among them, and so
//! gives another artifact: no test reads that one. Every test target of the
//! crate takes the library from [`library`], and so reads one file of one
//! build.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Builds the shipped library on the first call of the process and returns
/// its path on every call.
///
/// The build is a child Cargo, the one that built this test, started in the
/// crate's directory, so the workspace's Cargo configuration applies as it
/// does to the command typed there. Its target directory is `shipped` under
/// the tests' temporary directory, which Cargo keeps inside the target
/// directory of the test run: a later test process finds the build fresh
/// there and compiles nothing. The build's output is held back from the
/// test's own and shown only where the build fails.
///
/// # Panics
///
/// Panics on every call, with the first call's reason, where Cargo did not
/// start, the build failed or the build left no library: a test that reads
/// the library has nothing to read then, and no call builds a second time.
pub fn library() -> &'static Path {
    static BUILT: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    match BUILT.get_or_init(build) {
        Ok(library) => library,
        Err(reason) => panic!("{reason}"),
    }
}

fn build() -> Result<PathBuf, String> {
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("shipped");
    let built = Command::new(env!("CARGO"))
        .args(["build", "--locked", "--release", "-p", "kestrike-c"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("CARGO_TARGET_DIR", &target)
        .output()
        .map_err(|error| format!("Cargo did not start: {error}"))?;
    if !built.status.success() {
        return Err(format!(
            "the release build of kestrike-c alone failed with {}: {}",
            built.status,
            String::from_utf8_lossy(&built.stderr)
        ));
    }
    let library = target.join("release").join("libkestrike_c.so");
    if !library.is_file() {
        return Err(format!("the release build left no {}", library.display()));
    }
    Ok(library)
}
