//! The record of a provisioned GenMC toolchain and the commands its lines come from.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::NAME;
use crate::genmc::identity::tree;
use crate::json::{self, Object, Value};
use crate::python::{hexdigest, returncode};
use crate::text::{Text, newlines};
use crate::tools::json_field::document::{Stop, backslashed, finish};

pub const USAGE: &str =
    "usage: genmc-record PREFIX RECIPE COMMIT TOOLCHAIN NAME LLVM_CONFIG CLANG CXX";

/// How a started command ended: its exit code, or a signal's number below zero, its standard
/// output and its standard error.
pub type Ended = io::Result<(i32, Vec<u8>, Vec<u8>)>;

/// The surroundings of a record: the directory relative paths start from and the start of a
/// command.
pub struct Host<'h> {
    pub top: &'h Path,
    pub start: &'h dyn Fn(&[&OsStr]) -> Ended,
}

/// `started` runs `words` in `top` with this process's environment and standard input and
/// captures its standard output and its standard error.
///
/// # Errors
///
/// `started` returns the error of a program that cannot start or of a failed wait.
pub fn started(top: &Path, words: &[&OsStr]) -> Ended {
    let output = Command::new(words[0])
        .args(&words[1..])
        .current_dir(top)
        .stdin(Stdio::inherit())
        .output()?;
    Ok((returncode(output.status), output.stdout, output.stderr))
}

/// `path` in the form Python's `pathlib` writes, with `below` joined behind it.
fn joined(path: &OsStr, below: &str) -> PathBuf {
    let bytes = path.as_bytes();
    let root: &[u8] = match bytes.iter().take_while(|&&byte| byte == b'/').count() {
        0 => b"",
        2 => b"//",
        _ => b"/",
    };
    let parts: Vec<&[u8]> = bytes
        .split(|&byte| byte == b'/')
        .chain(below.as_bytes().split(|&byte| byte == b'/'))
        .filter(|part| !part.is_empty() && *part != b".")
        .collect();
    let mut pure = root.to_vec();
    pure.extend_from_slice(&parts.join(&b'/'));
    if pure.is_empty() {
        pure.push(b'.');
    }
    PathBuf::from(OsStr::from_bytes(&pure))
}

fn shown(path: &Path) -> String {
    backslashed(&Text::from_os(path.as_os_str()))
}

fn text(path: &Path) -> Value {
    Value::String(Text::from_os(path.as_os_str()))
}

/// The SHA-256 of the file at `path`, in hex.
fn sha256(path: &Path) -> Result<Value, Stop> {
    let bytes =
        fs::read(path).map_err(|error| Stop::refused(format!("{}: {error}", shown(path))))?;
    Ok(Value::String(Text::from(hexdigest(&bytes).as_str())))
}

/// The standard output of the command `words`, as UTF-8 with `\r\n` and a lone `\r` read as
/// `\n`.
///
/// # Errors
///
/// `output` refuses a command that cannot start or exits other than 0, and a standard output
/// or a standard error that is no UTF-8.
fn output(host: &Host<'_>, words: &[&OsStr]) -> Result<String, Stop> {
    let named = shown(Path::new(words[0]));
    let (code, stdout, stderr) = (host.start)(words)
        .map_err(|error| Stop::refused(format!("{named} cannot start: {error}")))?;
    if code != 0 {
        return Err(Stop::refused(format!("{named} exited {code}")));
    }
    let decoded = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .map_err(|_| Stop::refused(format!("{named} printed bytes that are no UTF-8")))
    };
    decoded(stderr)?;
    decoded(stdout).map(newlines)
}

/// The first line a command prints, without the white space around it.
fn first_line(host: &Host<'_>, program: &OsStr, option: &str) -> Result<Value, Stop> {
    let printed = output(host, &[program, OsStr::new(option)])?;
    let lines = Text::from(printed.as_str()).splitlines();
    let first = lines
        .first()
        .ok_or_else(|| Stop::refused(format!("{} printed no line", shown(Path::new(program)))))?;
    Ok(Value::String(first.strip()))
}

/// The resolved path of the libLLVM that `ldd` reports for `binary`: the target of the first
/// line whose name opens with `libLLVM`, without the address behind its last ` (`.
///
/// # Errors
///
/// `loaded_llvm` ends with exit 1 and `provision: <binary> loads no libLLVM` where no line
/// names one, and refuses what [`output`] refuses of `ldd` and a target that does not resolve.
fn loaded_llvm(host: &Host<'_>, binary: &Path) -> Result<PathBuf, Stop> {
    let printed = output(host, &[OsStr::new("ldd"), binary.as_os_str()])?;
    for line in Text::from(printed.as_str()).splitlines() {
        let line = line.strip();
        let line = line.to_str().expect("a line of UTF-8 text");
        let (name, target) = line.split_once(" => ").unwrap_or((line, ""));
        if name.starts_with("libLLVM") {
            let target = target
                .rsplit_once(" (")
                .map_or(target, |(target, _)| target);
            return fs::canonicalize(host.top.join(target))
                .map_err(|error| Stop::refused(format!("{target}: {error}")));
        }
    }
    Err(Stop::exit(
        1,
        &format!("provision: {} loads no libLLVM", shown(binary)),
    ))
}

/// The entries of `directory`, or none for a directory that is absent, is no directory or
/// refuses its listing by permission.
///
/// # Errors
///
/// `listed` refuses a listing that fails another way.
pub(crate) fn listed(directory: &Path) -> Result<Vec<OsString>, Stop> {
    let failed = |error: io::Error| Stop::refused(format!("{}: {error}", shown(directory)));
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::NotADirectory
                    | io::ErrorKind::PermissionDenied
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(error) => return Err(failed(error)),
    };
    listing
        .map(|entry| entry.map(|entry| entry.file_name()).map_err(failed))
        .collect()
}

/// The patches of the recipe: each entry of its `patches` directory whose name ends in
/// `.patch`, with its digest, in the order of the names.
fn patches(recipe: &Path) -> Result<Value, Stop> {
    let directory = recipe.join("patches");
    let mut names: Vec<OsString> = listed(&directory)?
        .into_iter()
        .filter(|name| name.as_bytes().ends_with(b".patch"))
        .collect();
    names.sort_by_key(|name| Text::from_os(name));
    let mut digests = Object::new();
    for name in names {
        digests.insert(Text::from_os(&name), sha256(&directory.join(&name))?);
    }
    Ok(Value::Object(digests))
}

/// The record of the toolchain under `prefix`, built by the recipe at `recipe` from the upstream
/// commit `commit` with the Rust toolchain at `toolchain`, which rustup names `name`.
///
/// # Errors
///
/// `recorded` refuses a file of the record that cannot be read, a command that fails or
/// prints no line, a `rustc -vV` without `release`, `commit-hash` or `LLVM version`, and what
/// [`loaded_llvm`] refuses.
pub fn recorded(host: &Host<'_>, args: &[OsString; 8]) -> Result<Value, Stop> {
    let [
        prefix,
        recipe,
        commit,
        toolchain,
        name,
        llvm_config,
        clang,
        cxx,
    ] = args;
    let (recipe, compiler) = (joined(recipe, ""), joined(toolchain, "bin/rustc"));
    let printed = output(host, &[compiler.as_os_str(), OsStr::new("-vV")])?;
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in Text::from(printed.as_str()).splitlines() {
        let line = line.to_str().expect("a line of UTF-8 text").to_owned();
        if let Some((field, value)) = line.split_once(": ") {
            fields.retain(|(held, _)| held != field);
            fields.push((field.to_owned(), value.to_owned()));
        }
    }
    let field = |wanted: &str| {
        fields
            .iter()
            .find(|(held, _)| held == wanted)
            .map(|(_, value)| Value::String(Text::from(value.as_str())))
            .ok_or_else(|| Stop::refused(format!("rustc -vV names no {wanted}")))
    };
    let std = joined(prefix, "src/lli/runtime-include/rust/rust/genmc-std");
    let binary = joined(prefix, "build/bin/genmc");
    let library = loaded_llvm(host, &binary)?;
    let pair = |first: (&str, Value), second: (&str, Value)| {
        let mut object = Object::new();
        object.insert(first.0, first.1);
        object.insert(second.0, second.1);
        Value::Object(object)
    };
    let mut identity = Object::new();
    identity.insert("upstream", Value::String(Text::from_os(commit)));
    identity.insert("patches", patches(&recipe)?);
    identity.insert("recipe", sha256(&recipe.join("provision.sh"))?);
    identity.insert(
        "binary",
        pair(("path", text(&binary)), ("sha256", sha256(&binary)?)),
    );
    identity.insert(
        "libllvm",
        pair(("path", text(&library)), ("sha256", sha256(&library)?)),
    );
    let digest = tree(&std).map_err(|error| Stop::refused(format!("{}: {error}", shown(&std))))?;
    identity.insert(
        "genmc_std",
        pair(
            ("path", text(&std)),
            ("tree", Value::String(Text::from(digest.as_str()))),
        ),
    );
    identity.insert("llvm", first_line(host, llvm_config, "--version")?);
    identity.insert("clang", first_line(host, clang, "--version")?);
    identity.insert("cxx", first_line(host, cxx, "--version")?);
    let mut rustc = Object::new();
    rustc.insert("release", field("release")?);
    rustc.insert("commit", field("commit-hash")?);
    rustc.insert("llvm", field("LLVM version")?);
    rustc.insert("name", Value::String(Text::from_os(name)));
    rustc.insert("toolchain", text(&joined(toolchain, "")));
    rustc.insert("sha256", sha256(&compiler)?);
    identity.insert("rustc", Value::Object(rustc));
    Ok(Value::Object(identity))
}

/// The standard output of `genmc-record` for `args`: the record on one line with its keys in
/// order, behind the write of the same record, indented by two spaces, to `identity.json`
/// under the prefix.
///
/// # Errors
///
/// `answer` returns exit 2 with the usage for another count of operands, and refuses what
/// [`recorded`] refuses and a record file that cannot be written.
pub fn answer(args: &[OsString], host: &Host<'_>) -> Result<String, Stop> {
    let Ok(args) = <&[OsString; 8]>::try_from(args) else {
        return Err(Stop::exit(2, USAGE));
    };
    let identity = recorded(host, args)?;
    let file = joined(&args[0], "identity.json");
    let indented = json::indented(&identity)
        .map_err(|error| Stop::refused(format!("the record holds {error}")))?;
    fs::write(&file, format!("{indented}\n"))
        .map_err(|error| Stop::refused(format!("{}: {error}", shown(&file))))?;
    Ok(format!("{}\n", json::line_sorted(&identity)))
}

/// `run` ends as [`finish`] ends [`answer`] on `args` and the commands of this process's
/// `PATH`.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let top = Path::new(".");
    let host = Host {
        top,
        start: &|words| started(top, words),
    };
    finish(NAME, || answer(args, &host))
}
