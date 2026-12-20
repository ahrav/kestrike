//! The library that ships, built once for a test process.
//!
//! The crate's shipped library is the one the release command for the crate
//! alone builds, `cargo build --locked --release -p kestrike-c`. A build that
//! selects the workspace's test targets unifies the features of its members'
//! development dependencies too, a test feature of `kept-threads` that
//! defines `pthread_create` and `pthread_detach` among them, and so gives
//! another artifact: no test reads that one. Every test target of the crate
//! takes the library from [`library`], and so reads one file of one build.

use std::env;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Builds the shipped library on the first call of the process and returns
/// its path on every call.
///
/// The build is a child Cargo, the one that built this test, started in
/// [`crate_dir`], so the workspace's Cargo configuration applies as it does
/// to the command typed there. The child inherits this process's
/// environment, so the library is the release command's output under the
/// caller's variables: a caller that sets `RUSTFLAGS`, a
/// `CARGO_PROFILE_RELEASE_*` value or another build override gets the
/// library the command builds with it. The build's output is held back from
/// the test's own and shown only where the build fails.
///
/// The child's target directory and its build directory are both
/// [`target`]: a later test process of this checkout finds the build fresh
/// there and compiles nothing. The library is taken only where this
/// invocation names it among its artifacts ([`names`]), so a file that an
/// earlier build left at the path does not stand in for one this build did
/// not give.
///
/// # Panics
///
/// Panics on every call, with the first call's reason, where Cargo did not
/// start, the build failed, or the build named or left no library at the
/// path: a test that reads the library has nothing to read then, and no
/// call builds a second time.
pub fn library() -> &'static Path {
    static BUILT: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    match BUILT.get_or_init(build) {
        Ok(library) => library,
        Err(reason) => panic!("{reason}"),
    }
}

/// The crate's directory in the checkout under test: the one Cargo names to
/// the test process it starts, and the one the test was compiled in where
/// the executable is started by hand. Checkouts that share one target
/// directory can run a test executable that another of them built, since
/// Cargo keys a workspace member by its path below the workspace, so the
/// compile-time value alone could name another checkout.
pub fn crate_dir() -> PathBuf {
    env::var_os("CARGO_MANIFEST_DIR")
        .map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from)
}

/// Whether `messages`, the artifact messages a Cargo invocation printed,
/// name `library` as a file of one of its units. Cargo prints a unit's
/// message whether it compiled the unit or found it built. The path is
/// compared as Cargo writes it in JSON, so a path that JSON escapes, one
/// with a quote or a backslash, is not found.
pub fn names(messages: &str, library: &Path) -> bool {
    let file = format!("\"{}\"", library.display());
    messages.lines().any(|message| {
        message.contains("\"reason\":\"compiler-artifact\"") && message.contains(&file)
    })
}

/// The directory of the shipped library's build, under the tests' temporary
/// directory, which Cargo keeps inside the target directory of the test
/// run. Its name holds a digest of [`crate_dir`], so each checkout builds
/// into a directory of its own where several share one target directory: a
/// shared library's file name carries no hash, and two checkouts in one
/// directory would each read the library the other built last. A checkout
/// that is removed leaves its directory, a release build of the crate's
/// dependencies, until the target directory is cleaned.
fn target() -> PathBuf {
    let mut checkout = DefaultHasher::new();
    crate_dir().hash(&mut checkout);
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("shipped-{:016x}", checkout.finish()))
}

fn build() -> Result<PathBuf, String> {
    let target = target();
    let built = Command::new(env!("CARGO"))
        .args(["build", "--locked", "--release", "-p", "kestrike-c"])
        .arg("--message-format=json-render-diagnostics")
        .current_dir(crate_dir())
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_BUILD_BUILD_DIR", &target)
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
    if !names(&String::from_utf8_lossy(&built.stdout), &library) || !library.is_file() {
        return Err(format!(
            "the release build named or left no {}",
            library.display()
        ));
    }
    Ok(library)
}
