//! The library that ships, built once for a test process.
//!
//! The crate's shipped library is the one the release command for the crate
//! alone builds, `cargo build --locked --release -p kestrike-c`. A build that
//! selects the workspace's test targets unifies the features of its members'
//! development dependencies too, a test feature of `kept-threads` that
//! defines `pthread_create` and `pthread_detach` among them, and so gives
//! another artifact: no test reads that one. Every test target of the crate
//! takes the library from [`library`], and so reads one file of one build.
//! The targets share four more steps here: [`output`], which runs a child
//! process to its end, [`own_dir`], which claims a directory for the
//! program a case compiles, [`built`], which compiles a program against the
//! shipped library and hands its binary to the case, and [`program`], which
//! runs that binary to a clean end and gives what it printed.

use std::env;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::sync::OnceLock;

/// Runs `command` to its end and returns its standard output.
///
/// # Panics
///
/// Panics, naming the command, where it does not start, exits other than 0,
/// with its standard error, or prints bytes that are no UTF-8.
pub fn output(command: &mut Command) -> String {
    let run = command
        .output()
        .unwrap_or_else(|error| panic!("{command:?} did not start: {error}"));
    assert!(
        run.status.success(),
        "{command:?} ended with {}: {}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8(run.stdout)
        .unwrap_or_else(|error| panic!("{command:?} printed no UTF-8: {error}"))
}

/// Claims a directory of the calling probe's own under `target`, a
/// directory of one test target under the tests' temporary directory: the
/// first name of this process's id and a count that one exclusive
/// `create_dir` makes. Test processes that share a target directory, and
/// the cases of one process, so neither run nor replace each other's probe,
/// also where two of them hold one process id in two namespaces.
pub fn own_dir(target: &str) -> PathBuf {
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(target);
    fs::create_dir_all(&scratch).expect("the probes' directory is made");
    (0u32..)
        .map(|attempt| scratch.join(format!("{}-{attempt}", process::id())))
        .find(|claimed| match fs::create_dir(claimed) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
            Err(error) => panic!("{} could not be made: {error}", claimed.display()),
        })
        .expect("one of the names is free")
}

/// Compiles a program as `name` with `compile`, a compiler with its words
/// and its source, and `link`'s words behind them, and returns what the
/// program's run prints.
///
/// The program is built and its directory removed as [`built`] states, and
/// it runs with an empty environment: Cargo gives a test process a library
/// search path that holds the workspace's own builds, which the loader
/// would search ahead of a run path.
pub fn program(
    library: &Path,
    target: &str,
    name: &str,
    compile: &mut Command,
    link: &[&str],
) -> String {
    built(library, target, name, compile, link, |binary| {
        output(Command::new(binary).env_clear())
    })
}

/// Compiles a program as `name` with `compile`, a compiler with its words
/// and its source, and `link`'s words behind them, and returns what `run`
/// makes of the binary.
///
/// The run path names the library's directory, so the loader finds the
/// library there for a needed entry and for a `dlopen` by file name alike.
/// The loader reads `:` and `$` in a run path as its own syntax, so a
/// directory whose path holds either is refused. The binary stands in a
/// directory of this call's own ([`own_dir`] under `target`), which is
/// removed once `run` has returned.
pub fn built<T>(
    library: &Path,
    target: &str,
    name: &str,
    compile: &mut Command,
    link: &[&str],
    run: impl FnOnce(&Path) -> T,
) -> T {
    let directory = library.parent().expect("the library has a directory");
    assert!(
        directory
            .to_str()
            .is_some_and(|path| !path.contains([':', '$'])),
        "{} is no run path the loader reads as one directory",
        directory.display()
    );
    let own = own_dir(target);
    let binary = own.join(name);
    output(
        compile
            .arg("-o")
            .arg(&binary)
            .arg("-L")
            .arg(directory)
            .args(["-Xlinker", "-rpath", "-Xlinker"])
            .arg(directory)
            .args(link),
    );
    let ran = run(&binary);
    fs::remove_dir_all(&own).expect("the program's directory is removed");
    ran
}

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
