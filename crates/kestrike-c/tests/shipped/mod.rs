//! The library that ships, built once for a test process and read from a
//! copy of that process's own.
//!
//! The crate's shipped library is the one the release command for the crate
//! alone builds, `cargo build --locked --release -p kestrike-c`. A build that
//! selects the workspace's test targets unifies the features of its members'
//! development dependencies too, a test feature of `kept-threads` that
//! defines `pthread_create` and `pthread_detach` among them, and so gives
//! another artifact: no test reads that one. Every test target of the crate
//! takes the library from [`library`].
//! The test targets share helpers for building and running programs against
//! the shipped library.
//!
//! The build's directory is shared by the runs of one checkout, so the
//! file a build leaves there can be replaced by the next run's build. A
//! test process therefore reads the shipped library from no file that a
//! build writes there. [`snapshot`]
//! holds one lock on a file of the directory from ahead of the build to
//! behind the copy, copies the file that the build's own artifact message
//! names ([`named`]) into a directory of the process's own below the
//! shared one, and the process reads that copy: its listings and its
//! digest, a load by the copy's path, and a program linked against it,
//! which [`program`] holds to the copy by the name it needs and by the
//! file its loader maps. A run that waits for the lock
//! builds behind the run that holds it, so its copy is of the file that its
//! own Cargo invocation names, as that invocation built it or found it
//! fresh.
//!
//! What the lock shows, and what it does not. It orders the runs that take
//! the library through this module: of two, one builds and copies ahead of
//! the other's build. It proves nothing about a build's inputs: Cargo finds
//! a build fresh by its own record of its inputs, so where a run changes an
//! input that the record does not hold, its copy is of the earlier build,
//! and the copy is of the library alone, beside a checkout that a process
//! reads as it stands at each reading. And it proves nothing about a
//! writer that takes no lock, as a Cargo started in the shared directory by
//! hand: a copy taken while such a writer writes can be of its file.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::sync::OnceLock;

/// Runs `command` to its end and returns its standard output, or, where it
/// does not start, exits other than 0 or prints bytes that are no UTF-8,
/// a line that names the command and the fault, with its standard error.
pub fn read(command: &mut Command) -> Result<String, String> {
    let run = command.output();
    let run = run.map_err(|error| format!("{command:?} did not start: {error}"))?;
    if !run.status.success() {
        let written = String::from_utf8_lossy(&run.stderr);
        return Err(format!("{command:?} ended with {}: {written}", run.status));
    }
    String::from_utf8(run.stdout).map_err(|error| format!("{command:?} printed no UTF-8: {error}"))
}

/// Runs `command` to its end and returns its standard output.
///
/// # Panics
///
/// Panics, naming the command, where it does not start, exits other than 0,
/// with its standard error, or prints bytes that are no UTF-8.
pub fn output(command: &mut Command) -> String {
    read(command).unwrap_or_else(|fault| panic!("{fault}"))
}

/// Claims a directory of the calling probe's own under `target`, a
/// directory of one test target under the tests' temporary directory,
/// which it makes where none stands.
///
/// # Panics
///
/// Panics, naming the directory, where it cannot be made or claimed.
pub fn own_dir(target: &str) -> PathBuf {
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(target);
    let claimed = fs::create_dir_all(&scratch).and_then(|()| claimed(&scratch));
    claimed.unwrap_or_else(|error| panic!("no directory in {}: {error}", scratch.display()))
}

/// Claims a directory of the caller's own in `scratch`, a directory that
/// stands: the first name of this process's id and a count that one
/// exclusive `create_dir` makes. Test processes that share a target
/// directory, and
/// the cases of one process, so neither run nor replace each other's probe,
/// also where two of them hold one process id in two namespaces. Fails with
/// the error of a name that could not be made for another reason than that
/// it stands.
pub fn claimed(scratch: &Path) -> io::Result<PathBuf> {
    let claim = |attempt: u32| {
        let claimed = scratch.join(format!("{}-{attempt}", process::id()));
        match fs::create_dir(&claimed) {
            Ok(()) => Some(Ok(claimed)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => None,
            Err(error) => Some(Err(error)),
        }
    };
    (0u32..).find_map(claim).expect("one of the names is free")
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

/// The names between the brackets of the lines of `dynamic`, `readelf -d`'s
/// listing of an object, that hold `tag`: the soname of its `(SONAME)`
/// line, the libraries of its `(NEEDED)` lines.
pub fn entries<'a>(dynamic: &'a str, tag: &str) -> Vec<&'a str> {
    let named = |line: &'a str| line.split_once('[')?.1.trim_end().strip_suffix(']');
    let tagged = dynamic.lines().filter(|line| line.contains(tag));
    tagged.filter_map(named).collect()
}

/// The device and the number of the file at `path`, which name one file
/// whatever path leads to it.
fn identity(path: &Path) -> Result<(u64, u64), String> {
    let file = fs::metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok((file.dev(), file.ino()))
}

/// Holds `binary`, a program linked against `library`, to that file. The
/// program needs the library under its own name, [`LIBRARY`], which
/// `readelf -d` of the program lists: a library whose recorded name is
/// another leaves the program needing that other name. And the loader,
/// started for the program with an empty environment but for
/// `LD_TRACE_LOADED_OBJECTS`, under which it lists what it maps and runs
/// nothing, maps for that name a file of the library's device and number.
/// A run path alone shows neither: the loader takes a needed name from
/// wherever it finds it first.
pub fn answers(binary: &Path, library: &Path) -> Result<(), String> {
    let dynamic = read(
        Command::new("readelf")
            .arg("-d")
            .arg(binary)
            .env("LC_ALL", "C"),
    )?;
    let needed = entries(&dynamic, "(NEEDED)");
    if !needed.contains(&LIBRARY) {
        let program = binary.display();
        return Err(format!("{program} needs {needed:?} and no `{LIBRARY}`"));
    }
    let mut loader = Command::new(binary);
    let listed = read(loader.env_clear().env("LD_TRACE_LOADED_OBJECTS", "1"))?;
    let mapped = |line: &str| {
        let (name, file) = line.trim_start().split_once(" => ")?;
        let (file, _) = file.rsplit_once(" (0x")?;
        (name == LIBRARY).then(|| PathBuf::from(file))
    };
    let mapped: Vec<PathBuf> = listed.lines().filter_map(mapped).collect();
    match &mapped[..] {
        [file] if identity(file)? == identity(library)? => Ok(()),
        _ => Err(format!(
            "the loader maps {mapped:?} for `{LIBRARY}`, and not the file {}: {listed}",
            library.display()
        )),
    }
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
/// a run path. A program that `link` links against the library is held to
/// that file ahead of its run ([`answers`]), so what it prints is of no
/// other library's call. The binary stands in a directory of this call's own
/// ([`own_dir`] under `target`), which a run that passes removes.
///
/// # Panics
///
/// Panics where the compiler or the program fails, and where a linked
/// program needs or maps another file than `library`.
pub fn program(
    library: &Path,
    target: &str,
    name: &str,
    compile: &mut Command,
    link: &[&str],
) -> String {
    let (own, binary) = compiled(library, target, name, compile, link);
    let linked = link.contains(&"-lkestrike_c");
    let held = if linked {
        answers(&binary, library)
    } else {
        Ok(())
    };
    let printed = held.and_then(|()| read(Command::new(&binary).env_clear()));
    let printed = printed.unwrap_or_else(|fault| panic!("{fault}"));
    fs::remove_dir_all(&own).expect("the program's directory is removed");
    printed
}

/// The file name of the crate's shared library, which the build leaves it
/// under, the library records as its own and its copy stands under: a
/// program that names the copy's directory to its linker and as its run
/// path finds the copy there.
pub const LIBRARY: &str = "libkestrike_c.so";

/// The name of the lock's file in the shared directory of a build.
pub const LOCK: &str = "shipped.lock";

/// The name of the file that marks a directory below a build's directory
/// of copies as one [`snapshot`] made.
pub const MARK: &str = "snapshot.mark";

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
/// start, the build failed, its messages named no one library, the library
/// stands or is recorded under another name than [`LIBRARY`], or the copy
/// was not claimed, made or held: a test that reads the library has nothing
/// to read then. Each of these is a value the process keeps, so no call
/// builds a second time.
pub fn library() -> &'static Path {
    static TAKEN: OnceLock<Result<(PathBuf, File), String>> = OnceLock::new();
    let taken = TAKEN.get_or_init(|| {
        let shared = target();
        let mut build = Command::new(env!("CARGO"));
        build.args(["build", "--locked", "--release", "-p", "kestrike-c"]);
        build.env("CARGO_TARGET_DIR", &shared);
        build.env("CARGO_BUILD_BUILD_DIR", &shared);
        build.current_dir(crate_dir());
        let manifest = crate_dir().join("Cargo.toml");
        let built = || built(&mut build, &manifest);
        snapshot(&shared, built, |from, to| fs::copy(from, to))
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

/// Runs `cargo`, a Cargo build of the crate's shared library from the
/// manifest `manifest`, which it names to the command, with the command's
/// messages as JSON, and returns the library's path as the build's own
/// artifact message names it ([`named`]). No path is composed, so a build
/// under a named target triple, whose files stand below a directory of the
/// triple's name, is found. The file the build names stands, and the name
/// it records as its own, its `SONAME` in `readelf -d`, is [`LIBRARY`], as
/// its file's name is: a library under another recorded name, copied under
/// [`LIBRARY`], would link and leave its programs needing that other name.
///
/// Fails with Cargo's error stream where the build failed; where its
/// messages name no one library of that name or name a file that does not
/// stand; and where the library records another name or none.
pub fn built(cargo: &mut Command, manifest: &Path) -> Result<PathBuf, String> {
    cargo.arg("--manifest-path").arg(manifest);
    cargo.arg("--message-format=json-render-diagnostics");
    let run = cargo.output();
    let run = run.map_err(|error| format!("Cargo did not start: {error}"))?;
    if !run.status.success() {
        let written = String::from_utf8_lossy(&run.stderr);
        return Err(format!("{cargo:?} failed with {}: {written}", run.status));
    }
    let library = named(&String::from_utf8_lossy(&run.stdout), manifest)?;
    if !library.is_file() {
        return Err(format!("the build left no {}", library.display()));
    }
    recorded(&library).map(|()| library)
}

/// Whether the shared object at `library` records [`LIBRARY`] as its own
/// name, and what it records where not.
pub fn recorded(library: &Path) -> Result<(), String> {
    let mut listing = Command::new("readelf");
    let dynamic = read(listing.arg("-d").arg(library).env("LC_ALL", "C"))?;
    match entries(&dynamic, "(SONAME)")[..] {
        [LIBRARY] => Ok(()),
        ref other => Err(format!(
            "{} records {other:?} as its own name, and not `{LIBRARY}`",
            library.display()
        )),
    }
}

/// A value of JSON as this module reads one of Cargo's messages: a string,
/// a list, a record of named members in their order, or another value, a
/// number, a truth value or `null`, which it keeps as the word written.
#[derive(Debug, PartialEq)]
enum Json {
    Text(String),
    List(Vec<Json>),
    Record(Vec<(String, Json)>),
    Word(String),
}

impl Json {
    /// The member `name` of a record, and nothing of another value or of a
    /// record that holds the name twice or not at all.
    fn member(&self, name: &str) -> Option<&Json> {
        let Json::Record(members) = self else {
            return None;
        };
        let mut named = members.iter().filter(|(member, _)| member == name);
        let (_, value) = named.next()?;
        named.next().is_none().then_some(value)
    }

    /// The text of a record's member `name` that is a string.
    fn text(&self, name: &str) -> Option<&str> {
        match self.member(name)? {
            Json::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// The value of JSON that `line` is from its first byte to its last, and
/// nothing where it is none: a value that does not close, as a list cut
/// short of its `]`, a second value behind the first, or a string that
/// [`decoded`] does not read.
fn parsed(line: &str) -> Option<Json> {
    let (value, rest) = value(line)?;
    spaced(rest).is_empty().then_some(value)
}

/// `rest` behind the white space JSON allows between its tokens.
fn spaced(rest: &str) -> &str {
    rest.trim_start_matches([' ', '\t', '\n', '\r'])
}

/// The value of JSON at the head of `rest` and what stands behind it.
fn value(rest: &str) -> Option<(Json, &str)> {
    let rest = spaced(rest);
    if let Some(text) = rest.strip_prefix('"') {
        return decoded(text).map(|(text, rest)| (Json::Text(text), rest));
    }
    let (close, listed) = match rest.chars().next()? {
        '[' => (']', true),
        '{' => ('}', false),
        _ => {
            let end = rest.find([',', ']', '}', ' ', '\t', '\n', '\r']);
            let (word, rest) = rest.split_at(end.unwrap_or(rest.len()));
            return (!word.is_empty()).then(|| (Json::Word(word.to_owned()), rest));
        }
    };
    let (mut items, mut members) = (Vec::new(), Vec::new());
    let whole = |items, members| match listed {
        true => Json::List(items),
        false => Json::Record(members),
    };
    let mut rest = spaced(&rest[1..]);
    if let Some(rest) = rest.strip_prefix(close) {
        return Some((whole(items, members), rest));
    }
    loop {
        if listed {
            let (item, behind) = value(rest)?;
            items.push(item);
            rest = spaced(behind);
        } else {
            let (name, behind) = decoded(rest.strip_prefix('"')?)?;
            let (member, behind) = value(spaced(behind).strip_prefix(':')?)?;
            members.push((name, member));
            rest = spaced(behind);
        }
        if let Some(rest) = rest.strip_prefix(close) {
            return Some((whole(items, members), rest));
        }
        rest = spaced(rest.strip_prefix(',')?);
    }
}

/// Whether `message` is the artifact message of the crate's own library:
/// a `compiler-artifact` whose `manifest_path` is `manifest` and whose
/// `target` is of the kind `cdylib` alone and of the name `kestrike_c`.
fn artifact(message: &Json, manifest: &Path) -> bool {
    let target = message.member("target");
    let kinds = target.and_then(|target| target.member("kind"));
    message.text("reason") == Some("compiler-artifact")
        && message.text("manifest_path").map(Path::new) == Some(manifest)
        && target.and_then(|target| target.text("name")) == Some("kestrike_c")
        && kinds == Some(&Json::List(vec![Json::Text("cdylib".to_owned())]))
}

/// The path of the crate's shared library as `messages` name it, the lines
/// a Cargo invocation for the manifest `manifest` printed as JSON. Each
/// line is read whole as one value of JSON, so a list cut short names
/// nothing and two names of a list are two, however they are spaced. The
/// library is the one file whose name ends in `.so` among the `filenames`
/// of the messages that are the crate's own ([`artifact`]), and that file's
/// name is [`LIBRARY`]: a build that leaves the library under another name
/// is refused here, since a copy under the right name would hide it. Cargo
/// prints a unit's message whether it compiled the unit or found it built.
///
/// Fails, with the line, where a line is no value of JSON; and, with the
/// crate's own messages, where they name no such file or more than one,
/// and where the one file's name is another than [`LIBRARY`].
pub fn named(messages: &str, manifest: &Path) -> Result<PathBuf, String> {
    let other = |named: &str, lines: &[&str]| {
        let lines = lines.join("\n");
        format!("the build's messages name {named} as the shared library: {lines}")
    };
    let (mut own, mut libraries) = (Vec::new(), Vec::new());
    for line in messages.lines().filter(|line| !line.is_empty()) {
        let message = parsed(line).ok_or_else(|| other("a line that is no JSON", &[line]))?;
        if !artifact(&message, manifest) {
            continue;
        }
        own.push(line);
        let Some(Json::List(files)) = message.member("filenames") else {
            return Err(other("no list of files", &own));
        };
        for file in files {
            let Json::Text(file) = file else {
                return Err(other("a file that is no string", &own));
            };
            libraries.extend(file.ends_with(".so").then(|| PathBuf::from(file)));
        }
    }
    match <[PathBuf; 1]>::try_from(libraries) {
        Ok([library]) if library.file_name() == Some(LIBRARY.as_ref()) => Ok(library),
        Ok([library]) => {
            let named = format!(
                "{}, a file of another name than `{LIBRARY}`,",
                library.display()
            );
            Err(other(&named, &own))
        }
        Err(libraries) => Err(other(&format!("{} files", libraries.len()), &own)),
    }
}

/// The number of the four hexadecimal digits at the head of `letters`,
/// which it passes; nothing where four such digits do not stand there.
fn unit(letters: &mut std::str::Chars) -> Option<u32> {
    let digits = letters.as_str().get(..4)?;
    let number = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
    let number = number.then(|| u32::from_str_radix(digits, 16).ok())??;
    *letters = letters.as_str()[4..].chars();
    Some(number)
}

/// The text of the JSON string that `rest` continues behind its opening
/// quote, and what stands behind its closing quote. A `\u` names its
/// character by itself or, where it is the first half of a surrogate pair,
/// with the second half's `\u` directly behind it: such a pair is read as
/// the one character it names. Gives nothing where the string does not
/// close, holds an escape that JSON does not define, or holds a half of a
/// pair with no other half beside it: the reader guesses no character.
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
                'u' => match unit(&mut letters)? {
                    first @ 0xD800..0xDC00 => {
                        let paired = letters.next()? == '\\' && letters.next()? == 'u';
                        let second = paired.then(|| unit(&mut letters))??;
                        let second = (0xDC00..0xE000).contains(&second).then_some(second)?;
                        char::from_u32(0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00))?
                    }
                    alone => char::from_u32(alone)?,
                },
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

/// `O_NOFOLLOW` of Linux on the architecture of this build, one of the two
/// the crate's targets are built for: an open of a path whose last entry is
/// a link fails. The sweep's cases hold the number: under another one a
/// link at a copy's name is followed.
#[cfg(target_arch = "aarch64")]
const NOFOLLOW: i32 = 0o100000;
#[cfg(target_arch = "x86_64")]
const NOFOLLOW: i32 = 0o400000;

/// `O_NONBLOCK` of Linux on both: an open of a FIFO that no writer holds
/// returns at once.
const NONBLOCK: i32 = 0o4000;

/// Opens the file at `path` for the lock it is to carry, and makes it
/// where `made` says so and none stands, truncating nothing. The open
/// follows no link at the path's last entry and waits for nothing, and the
/// opened file is a regular one by its own handle, ahead of any lock: a
/// link is not followed to a file of another place, and a FIFO at the name
/// holds no run.
fn opened(path: &Path, made: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(!made).write(made).create(made);
    let file = options.custom_flags(NOFOLLOW | NONBLOCK).open(path)?;
    match file.metadata()?.is_file() {
        true => Ok(file),
        false => Err(io::Error::other("no regular file")),
    }
}

/// Takes the caller's copy of the library that `build` builds into
/// `shared`, the build's directory, and returns the copy's path with the
/// handle that holds the copy.
///
/// One exclusive lock on the file [`LOCK`] of `shared` is held from ahead
/// of `build` to the call's end. Under it `build` names the library's
/// file, `copy` copies that file under [`LIBRARY`] into a snapshot, a
/// directory of the caller's own below `shared/read` that carries the
/// file [`MARK`], and the returned handle takes a shared lock on the copy,
/// so a process holds its copy before the build's lock is let go. Under
/// the same lock the call removes each snapshot that no process holds
/// ([`swept`]): the snapshots of one checkout's runs do not pile up, and a
/// copy stays while its handle is open. `shared/read` is a directory of
/// its own and no link, and the lock's file and the copy are opened as
/// [`opened`] opens them.
///
/// Fails where the directory of copies is none of its own, where the lock
/// cannot be taken, where `build` fails, and where the snapshot cannot be
/// claimed or marked or the copy cannot be made or held.
pub fn snapshot(
    shared: &Path,
    build: impl FnOnce() -> Result<PathBuf, String>,
    copy: impl FnOnce(&Path, &Path) -> io::Result<u64>,
) -> Result<(PathBuf, File), String> {
    let read = shared.join("read");
    let failed = |act: &str, error: io::Error| format!("{act} in {}: {error}", shared.display());
    let made = fs::create_dir_all(shared).and_then(|()| match fs::create_dir(&read) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(error),
        _ => fs::symlink_metadata(&read),
    });
    let made = made.map_err(|error| failed("no directory of copies", error))?;
    if !made.is_dir() {
        return Err(format!("{} is no directory of its own", read.display()));
    }
    let lock = opened(&shared.join(LOCK), true).and_then(|lock| lock.lock().map(|()| lock));
    let _lock = lock.map_err(|error| failed("no lock on the build", error))?;
    let built = build()?;
    let own = claimed(&read).and_then(|own| File::create_new(own.join(MARK)).map(|_| own));
    let taken = own.map_err(|error| failed("no snapshot of the caller's own", error))?;
    let taken = taken.join(LIBRARY);
    copy(&built, &taken).map_err(|error| failed("no copy of the library", error))?;
    let held = opened(&taken, false).and_then(|held| held.lock_shared().map(|()| held));
    let held = held.map_err(|error| failed("no hold on the copy", error))?;
    swept(&read);
    Ok((taken, held))
}

/// Removes each snapshot below `read`, a directory of copies, that no
/// process holds, and nothing else. A snapshot is an entry directly below
/// `read` that is a directory itself and no link, under a name that is
/// letter for letter what [`claimed`] writes for its two numbers, and
/// that carries the file [`MARK`]. It is held while a process keeps a
/// lock on its library, which [`snapshot`] takes for the copy it made
/// ahead of this call. Of a snapshot that is free the call removes the
/// library, the mark and then the directory, which goes only where it is
/// empty by then: a file that something else left in a snapshot stays
/// with its directory. Each other entry stays as it is, and so does a
/// snapshot of which one of these readings fails, for a later call.
fn swept(read: &Path) {
    let free = |entry: fs::DirEntry| {
        let (name, own) = (entry.file_name(), entry.path());
        let (id, count) = name.to_str()?.split_once('-')?;
        let written = format!("{}-{}", id.parse::<u32>().ok()?, count.parse::<u32>().ok()?);
        let claimed = written == name.to_str()? && entry.file_type().ok()?.is_dir();
        let marked = claimed && fs::symlink_metadata(own.join(MARK)).ok()?.is_file();
        let library = own.join(LIBRARY);
        let copy = marked.then(|| opened(&library, false).ok())??;
        copy.try_lock().ok()?;
        fs::remove_file(&library).ok()?;
        fs::remove_file(own.join(MARK)).ok()?;
        fs::remove_dir(&own).ok()
    };
    for entry in fs::read_dir(read).into_iter().flatten().flatten() {
        free(entry);
    }
}
