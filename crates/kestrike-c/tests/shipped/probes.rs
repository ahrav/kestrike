//! A program of a test against the library: its directory, its build, the
//! file its loader maps and its run.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

use super::{LIBRARY, entries, output, read};

/// Claims a directory of the calling probe's own under `target`, a
/// directory of one test target under the tests' temporary directory: the
/// first name of this process's id and a count that one exclusive
/// `create_dir` makes. Test processes that share a target directory, and
/// the cases of one process, so neither run nor replace each other's probe,
/// also where two of them hold one process id in two namespaces.
pub fn own_dir(target: &str) -> PathBuf {
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(target);
    fs::create_dir_all(&scratch).expect("the probes' directory is made");
    claimed(&scratch)
}

/// Claims a directory of the caller's own in `scratch`, a directory that
/// stands, under the name [`own_dir`] gives one.
pub fn claimed(scratch: &Path) -> PathBuf {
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
