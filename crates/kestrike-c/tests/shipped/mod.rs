//! The library that ships, built once for a test process and read from a
//! copy of that process's own.
//!
//! The crate's shipped library is the one the release command for the crate
//! alone builds, `cargo build --locked --release -p kestrike-c`. A build that
//! selects the workspace's test targets unifies the features of its members'
//! development dependencies too, a test feature of `kept-threads` that
//! defines `pthread_create` and `pthread_detach` among them, and so gives
//! another artifact: no test reads that one. Every test target of the crate
//! takes the library from [`library`], and so reads one file of one build.
//! The test targets share helpers for building and running programs against
//! the shipped library.
//!
//! The build's directory is shared by every run of one checkout, so the
//! file a build leaves there can be replaced by the next run's build. A
//! test process therefore reads no file of that directory. [`snapshot`]
//! holds one lock on a file of the directory from ahead of the build to
//! behind the copy, copies the file that the build's own artifact message
//! names ([`named`]) into a directory of the process's own, and every
//! reading of the process is of that copy. A run that waits for the lock
//! builds behind the run that holds it, so its copy is of the file that its
//! own Cargo invocation names, as that invocation built it or found it
//! fresh. The lock orders the runs that
//! take the library through this module. A writer that builds into the
//! shared directory with no lock, as a Cargo started there by hand, is not
//! held off, and a copy taken while it writes can be of its file.

use std::env;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, ErrorKind};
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
/// directory of one test target under the tests' temporary directory.
pub fn own_dir(target: &str) -> PathBuf {
    claimed(&Path::new(env!("CARGO_TARGET_TMPDIR")).join(target))
}

/// Claims a directory of the caller's own in `scratch`, which it makes
/// where none stands: the
/// first name of this process's id and a count that one exclusive
/// `create_dir` makes. Test processes that share a target directory, and
/// the cases of one process, so neither run nor replace each other's probe,
/// also where two of them hold one process id in two namespaces.
pub fn claimed(scratch: &Path) -> PathBuf {
    fs::create_dir_all(scratch).expect("the probes' directory is made");
    (0u32..)
        .map(|attempt| scratch.join(format!("{}-{attempt}", process::id())))
        .find(|claimed| match fs::create_dir(claimed) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
            Err(error) => panic!("{} could not be made: {error}", claimed.display()),
        })
        .expect("one of the names is free")
}

/// The caller supplies the source in `compile`; [`compiled`] appends `link`
/// after the run-path arguments. It returns the directory made for the
/// program and the program's path in it.
pub fn compiled(
    library: &Path,
    target: &str,
    name: &str,
    compile: &mut Command,
    link: &[&str],
) -> (PathBuf, PathBuf) {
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
    (own, binary)
}

/// Compiles a program as `name` with `compile`, a compiler with its words
/// and its source, and `link`'s words behind them, and returns what the
/// program's run prints.
///
/// The run path names the library's directory, so the loader finds the
/// library there for a needed entry and for a `dlopen` by file name alike.
/// The loader reads `:` and `$` in a run path as its own syntax, so a
/// directory whose path holds either is refused. The program runs with an
/// empty environment: Cargo gives a test process a library search path that
/// holds the workspace's own builds, which the loader would search ahead of
/// a run path. The binary stands in a directory of this call's own
/// ([`own_dir`] under `target`), which a run that passes removes.
pub fn program(
    library: &Path,
    target: &str,
    name: &str,
    compile: &mut Command,
    link: &[&str],
) -> String {
    let (own, binary) = compiled(library, target, name, compile, link);
    let printed = output(Command::new(&binary).env_clear());
    fs::remove_dir_all(&own).expect("the program's directory is removed");
    printed
}

/// The file name of the crate's shared library, which its copy stands
/// under: a program that names the copy's directory to its linker and as
/// its run path finds the copy there.
pub const LIBRARY: &str = "libkestrike_c.so";

/// The name of the lock's file in the shared directory of a build.
pub const LOCK: &str = "shipped.lock";

/// Builds the shipped library on the first call of the process, copies it
/// into a directory of the process's own and returns the copy's path on
/// every call.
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
/// there and compiles nothing. The build and the copy are one act of
/// [`snapshot`], under that directory's lock, and the path returned is the
/// copy's, so no reading of this process is of a file that another run's
/// build can replace.
///
/// # Panics
///
/// Panics on every call, with the first call's reason, where Cargo did not
/// start, the build failed, its messages named no one library, or the copy
/// was not made: a test that reads the library has nothing to read then,
/// and no call builds a second time.
pub fn library() -> &'static Path {
    static TAKEN: OnceLock<Result<(PathBuf, File), String>> = OnceLock::new();
    let taken = TAKEN.get_or_init(|| {
        let shared = target();
        let mut build = Command::new(env!("CARGO"));
        build.args(["build", "--locked", "--release", "-p", "kestrike-c"]);
        build.env("CARGO_TARGET_DIR", &shared);
        build.env("CARGO_BUILD_BUILD_DIR", &shared);
        build.current_dir(crate_dir());
        snapshot(&shared, || built(&mut build), |from, to| fs::copy(from, to))
    });
    match taken {
        Ok((library, _)) => library,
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

/// Runs `cargo`, a Cargo build of the crate's shared library, with its
/// messages as JSON, and returns the library's path as the build's own
/// artifact message names it ([`named`]). No path is composed, so a build
/// under a named target triple, whose files stand below a directory of the
/// triple's name, is found.
///
/// Fails with Cargo's error stream where the build failed, and where its
/// messages name no one library or name a file that does not stand.
pub fn built(cargo: &mut Command) -> Result<PathBuf, String> {
    cargo.arg("--message-format=json-render-diagnostics");
    let run = cargo.output();
    let run = run.map_err(|error| format!("Cargo did not start: {error}"))?;
    if !run.status.success() {
        let written = String::from_utf8_lossy(&run.stderr);
        return Err(format!("{cargo:?} failed with {}: {written}", run.status));
    }
    let library = named(&String::from_utf8_lossy(&run.stdout))?;
    match library.is_file() {
        true => Ok(library),
        false => Err(format!("the build left no {}", library.display())),
    }
}

/// The path of the crate's shared library as `messages` name it, the lines
/// a Cargo invocation printed as JSON: the one file whose name ends in
/// `.so` among the `filenames` of the `compiler-artifact` messages of the
/// `cdylib` target `kestrike_c`, decoded as JSON writes a string. Cargo
/// prints a unit's message whether it compiled the unit or found it built.
///
/// Fails, with those messages, where they name no such file or more than
/// one, and where a file's name is a string this reader does not decode.
pub fn named(messages: &str) -> Result<PathBuf, String> {
    let artifact = |message: &&str| {
        let marks = [
            "\"reason\":\"compiler-artifact\"",
            "\"kind\":[\"cdylib\"]",
            "\"name\":\"kestrike_c\"",
        ];
        marks.iter().all(|mark| message.contains(mark))
    };
    let artifacts: Vec<&str> = messages.lines().filter(artifact).collect();
    let other = |named: &str| {
        let artifacts = artifacts.join("\n");
        format!("the build's messages name {named} as the shared library: {artifacts}")
    };
    let mut libraries = Vec::new();
    for message in &artifacts {
        let files = message.split_once("\"filenames\":[");
        let (_, mut rest) = files.ok_or_else(|| other("no list of files"))?;
        while let Some(file) = rest.strip_prefix('"') {
            let file = decoded(file).ok_or_else(|| other("a file of a name it does not decode"));
            let (file, behind) = file?;
            libraries.extend(file.ends_with(".so").then(|| PathBuf::from(file)));
            rest = behind.strip_prefix(',').unwrap_or(behind);
        }
    }
    match <[PathBuf; 1]>::try_from(libraries) {
        Ok([library]) => Ok(library),
        Err(libraries) => Err(other(&format!("{} files", libraries.len()))),
    }
}

/// The text of the JSON string that `rest` continues behind its opening
/// quote, and what stands behind its closing quote. Gives nothing where the
/// string does not close, holds an escape that JSON does not define, or
/// holds a `\u` that names no character by itself, as each half of a
/// surrogate pair does: the reader guesses no character.
fn decoded(rest: &str) -> Option<(String, &str)> {
    let (mut text, mut letters) = (String::new(), rest.chars());
    loop {
        let letter = match letters.next()? {
            '"' => return Some((text, letters.as_str())),
            '\\' => match letters.next()? {
                'b' => '\u{8}',
                'f' => '\u{c}',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'u' => {
                    let digits = letters.as_str().get(..4)?;
                    let number = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
                    let number = number.then(|| u32::from_str_radix(digits, 16).ok());
                    letters = letters.as_str()[4..].chars();
                    char::from_u32(number.flatten()?)?
                }
                plain @ ('"' | '\\' | '/') => plain,
                _ => return None,
            },
            plain => plain,
        };
        text.push(letter);
    }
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

/// Takes the caller's copy of the library that `build` builds into
/// `shared`, the build's directory, and returns the copy's path with the
/// handle that holds the copy.
///
/// One exclusive lock on the file [`LOCK`] of `shared` is held from ahead
/// of `build` to the call's end. Under it `build` names the library's
/// file, `copy` copies that file under [`LIBRARY`] into a directory of the
/// caller's own below `shared/read`, and the returned handle takes a shared
/// lock on the copy, so a process holds its copy before the build's lock is
/// let go. Under the same lock the call removes each copy that no process
/// holds ([`swept`]): the copies of one checkout's runs do not pile up, and
/// a copy stays while its handle is open.
///
/// Fails where the lock cannot be taken, where `build` fails, and where
/// the copy cannot be made or held.
pub fn snapshot(
    shared: &Path,
    build: impl FnOnce() -> Result<PathBuf, String>,
    copy: impl FnOnce(&Path, &Path) -> io::Result<u64>,
) -> Result<(PathBuf, File), String> {
    let read = shared.join("read");
    let failed = |act: &str, error: io::Error| format!("{act} in {}: {error}", shared.display());
    fs::create_dir_all(&read).map_err(|error| failed("no directory of copies", error))?;
    let lock = File::create(shared.join(LOCK)).and_then(|lock| lock.lock().map(|()| lock));
    let _lock = lock.map_err(|error| failed("no lock on the build", error))?;
    let built = build()?;
    let taken = claimed(&read).join(LIBRARY);
    copy(&built, &taken).map_err(|error| failed("no copy of the library", error))?;
    let held = File::open(&taken).and_then(|held| held.lock_shared().map(|()| held));
    let held = held.map_err(|error| failed("no hold on the copy", error))?;
    swept(&read);
    Ok((taken, held))
}

/// Removes each copy below `read`, a directory of copies, that no process
/// holds. A copy's directory is an entry directly below `read` that is a
/// directory itself and no link, under a name of the form [`claimed`]
/// writes. It is held while a process keeps a lock on its library, a plain
/// file, which [`snapshot`] takes for the copy it made ahead of this call.
/// Every other entry stays as it is, and so does a copy whose removal
/// fails, for a later call.
fn swept(read: &Path) {
    let number = |part: &str| !part.is_empty() && part.bytes().all(|digit| digit.is_ascii_digit());
    for entry in fs::read_dir(read).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let parts = name.to_str().and_then(|name| name.split_once('-'));
        let claimed = parts.is_some_and(|(id, count)| number(id) && number(count));
        let directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
        let library = entry.path().join(LIBRARY);
        let plain = fs::symlink_metadata(&library).is_ok_and(|file| file.is_file());
        let free = File::open(&library).is_ok_and(|copy| copy.try_lock().is_ok());
        if claimed && directory && (!plain || free) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}
