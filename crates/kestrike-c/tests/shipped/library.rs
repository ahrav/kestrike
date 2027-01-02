//! The shipped library of a test process: built once under the lock of the
//! build's directory, and held there until the process ends.

use std::env;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use super::built;

/// The file name of the crate's shared library, which the build leaves it
/// under and the library records as its own.
pub const LIBRARY: &str = "libkestrike_c.so";

/// The name of the lock's file in the shared directory of a build.
pub const LOCK: &str = "shipped.lock";

/// How often [`held`] builds before it gives up: once, and again for each
/// time that another run's build came between its build and its hold.
pub const ROUNDS: usize = 3;

/// Builds the shipped library on the first call of the process and returns
/// its path on every call: the file where the build left it.
///
/// The build is a child Cargo, the one that built this test, started in
/// [`crate_dir`], so the workspace's Cargo configuration applies as it does
/// to the command typed there. The child inherits this process's
/// environment, so the library is the release command's output under the
/// caller's variables: a caller that sets `RUSTFLAGS`, a
/// `CARGO_PROFILE_RELEASE_*` value, a target triple or another build
/// override gets the library the command builds with it. The build's
/// output is held back from the test's own and shown only where the build
/// fails.
///
/// The child's target directory and its build directory are both
/// [`target`]: a later test process of this checkout finds the build fresh
/// there and compiles nothing. The build runs under that directory's lock
/// ([`held`]), which the process keeps, shared, until it ends: the path
/// returned is the one the build named.
///
/// # Panics
///
/// Panics on every call, with the first call's reason, where [`held`] or
/// [`built`] failed: a test that reads the library has nothing to read
/// then. The reason is a value the process keeps, so no call builds a
/// second time.
pub fn library() -> &'static Path {
    static HELD: OnceLock<Result<(PathBuf, File), String>> = OnceLock::new();
    let held = HELD.get_or_init(|| {
        let shared = target();
        let build = || {
            let mut build = Command::new(env!("CARGO"));
            build.args(["build", "--locked", "--release", "-p", "kestrike-c"]);
            build.env("CARGO_TARGET_DIR", &shared);
            build.env("CARGO_BUILD_BUILD_DIR", &shared);
            build.current_dir(crate_dir());
            built(&mut build, &crate_dir().join("Cargo.toml"), &shared)
        };
        held(&shared, build, File::lock_shared)
    });
    match held {
        Ok((library, _)) => library,
        Err(reason) => panic!("{reason}"),
    }
}

/// Holds the library that `build` builds into `shared`, the build's
/// directory, in its place: returns the path `build` names, with the
/// handle that holds the directory's lock, on the file [`LOCK`] there,
/// which the call makes where none stands and writes nothing to.
///
/// The lock is taken exclusively ahead of `build`, and `share` then
/// changes it to a shared one, which the returned handle keeps. The change
/// is not one act: the system lets the exclusive lock go and then takes
/// the shared one, and another run can build in between. So the call reads
/// the named file's device, number, length and time of change under each
/// lock, and where they differ it starts again from the exclusive one,
/// which then waits for that other run to end; it builds [`ROUNDS`] times
/// at most.
///
/// Fails where the lock cannot be made or taken, where `build` fails, with
/// its error, and where each round found another build's file. A failure
/// lets the lock go with the handle.
pub fn held(
    shared: &Path,
    mut build: impl FnMut() -> Result<PathBuf, String>,
    mut share: impl FnMut(&File) -> io::Result<()>,
) -> Result<(PathBuf, File), String> {
    let failed = |act: &str, error: io::Error| format!("{act} in {}: {error}", shared.display());
    let state = |library: &Path| {
        let file = fs::metadata(library).map_err(|error| failed("no built library", error))?;
        let changed = (file.ctime(), file.ctime_nsec());
        Ok::<_, String>((file.dev(), file.ino(), file.len(), changed))
    };
    let mut lock = File::options();
    lock.read(true).write(true).create(true).truncate(false);
    let lock = fs::create_dir_all(shared).and_then(|()| lock.open(shared.join(LOCK)));
    let lock = lock.map_err(|error| failed("no lock's file", error))?;
    for _ in 0..ROUNDS {
        let exclusive = lock.lock();
        exclusive.map_err(|error| failed("no exclusive lock on the build", error))?;
        let library = build()?;
        let built = state(&library)?;
        share(&lock).map_err(|error| failed("no shared lock on the build", error))?;
        if state(&library)? == built {
            return Ok((library, lock));
        }
    }
    Err(format!(
        "in {} another run's build replaced the library between this run's build and its shared lock, each of {ROUNDS} times: no library is held",
        shared.display()
    ))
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

/// The directory of the shipped library's build, under the tests' temporary
/// directory, which Cargo keeps inside the target directory of the test
/// run. Its name holds a digest of [`crate_dir`], so each checkout builds
/// into a directory of its own where several share one target directory: a
/// shared library's file name carries no hash, and two checkouts in one
/// directory would each read the library the other built last. A checkout
/// that is removed leaves its directory, a release build of the crate's
/// dependencies, until the target directory is cleaned.
pub fn target() -> PathBuf {
    let mut checkout = DefaultHasher::new();
    crate_dir().hash(&mut checkout);
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("shipped-{:016x}", checkout.finish()))
}
