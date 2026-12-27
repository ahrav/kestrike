use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::run::{Run, decoded, exited, read};
use super::select::spelling;
use super::{BUILD_FAILURE, REJECTED, Stop};
use crate::json::{self, Integer, Object, Value};
use crate::python::{self, truthy};
use crate::text::{Text, text};

/// `build` runs `<cargo> test -p <package>`, then `--lib` for the target `lib` and
/// `--test <target>` for another, then `--release` for a release run, then
/// `--no-run --message-format=json`, through [`supervise()`](super::supervise())
/// into `build.stdout` and `build.stderr` of the run directory, records the command and the status,
/// selects the target's sole test executable from the output, records its path and the SHA-256 of its
/// bytes, saves and returns the path. A run of [`Run::workspace`] names `--workspace` in the place of
/// `-p <package>`: Cargo then builds the target of every package of the workspace that holds one,
/// each package with the features that the workspace's members ask of it, and the output names a
/// test executable for each.
///
/// A line of the output counts where it is JSON, its `reason` is `compiler-artifact`, its `executable`
/// and its `profile.test` are truthy, and, for the target `lib`, its `target.kind` holds `lib`, or, for
/// another target, its `target.name` is the target's text and its `target.kind` holds `test`: an item of
/// a list, a part of a text or a key of an object. For targets other than `lib`, `build` reads
/// `target.kind` only after `target.name` matches. In a run of [`Run::workspace`] a line counts only
/// where, beside those, its `package_id` is the text that `cargo metadata` states as the `id` of the
/// run's package: the executable is taken by the package's identity and the target, never by its
/// place among the lines.
///
/// # Errors
///
/// A run of [`Run::workspace`] whose package holds no `id`, as ahead of [`Run::resolve`] or where
/// `cargo metadata` states none as a text, yields `cargo metadata states no id of the package <repr>`
/// ([`REJECTED`]) before the build starts.
/// A nonzero status yields `the build exited <status>` ([`BUILD_FAILURE`]) before `build` saves the
/// record. If the output names zero or multiple executables, or the sole path fails the regular-file
/// check, `build` returns `the build named <n> executables for <target>: <list>` ([`REJECTED`]). A
/// package or target name that holds a surrogate outside U+DC80 to U+DCFF, a
/// non-object JSON value on an output line, a non-object `target` or `profile`, a `kind` of another
/// type, a sole non-string `executable`, a Cargo process that cannot start, a failed read and a failed
/// save are faults. When [`json::try_parse`] cannot reserve memory for a line of `build.stdout`,
/// `build` returns the fault `build: line <n> of build.stdout does not fit in memory` before it
/// saves. `build` copies each named executable's value with `clone`. Allocation failure in `clone`
/// ends the process.
pub fn build(run: &mut Run<'_>) -> Result<PathBuf, Stop> {
    let argv = command(run)?;
    let workspace = run.is_workspace();
    let package = match (workspace, run.package_id()) {
        (false, _) => None,
        (true, Some(id)) => Some(id.clone()),
        (true, None) => {
            return Err(Stop::refused(
                REJECTED,
                text!(
                    "cargo metadata states no id of the package ",
                    run.request().package.repr(),
                    ", by which a build of the workspace's packages names its test executable"
                ),
            ));
        }
    };
    let (status, out) = exited(run, "build", &argv)?;
    // `build` records the package and the `--test` target as the run's texts: decoding their
    // encoded bytes would join two surrogates that spell a UTF-8 sequence. The package stands at
    // index 3 behind `-p`, and the target one word behind the word at `selects`, which stands
    // behind the package, or behind `--workspace` at index 2.
    let mut shown: Vec<Text> = argv.iter().map(|word| Text::from_os(word)).collect();
    let selects = if workspace { 3 } else { 4 };
    if !workspace {
        shown[3] = run.request().package.clone();
    }
    if run.is_binary() || *run.target() != "lib" {
        shown[selects + 1] = run.target().clone();
    }
    shown[0] = run.public(&shown[0]);
    let mut entry = Object::new();
    entry.insert(
        "command",
        Value::Array(shown.into_iter().map(Value::String).collect()),
    );
    entry.insert("exit", Value::Integer(integer(status)));
    run.record_mut().insert("build", Value::Object(entry));
    if status != 0 {
        return Err(Stop::refused(
            BUILD_FAILURE,
            text!("the build exited ", status),
        ));
    }
    let target = run.target().clone();
    let listed = decoded(&read("build", &out)?);
    let executables = named(&listed, &target, run.is_binary(), package.as_ref())?;
    let listed = Value::Array(executables.clone());
    let refused = || {
        Stop::refused(
            REJECTED,
            text!(
                "the build named ",
                executables.len(),
                " executables for ",
                &target,
                ": ",
                python::repr(&listed)
            ),
        )
    };
    let path = match executables.as_slice() {
        [Value::String(path)] => path,
        [other] => {
            return Err(Stop::Fault(text!(
                "build: the build named the executable ",
                python::repr(other),
                ", which is no text"
            )));
        }
        _ => return Err(refused()),
    };
    let spelled = pure(path);
    let Some(encoded) = spelled.to_os().map(PathBuf::from) else {
        return Err(refused());
    };
    let Some(digest) = digested(&encoded)
        .map_err(|error| Stop::Fault(text!("build: ", &spelled, ": ", error.to_string())))?
    else {
        return Err(refused());
    };
    let mut executable = Object::new();
    executable.insert("path", Value::String(run.public(&spelled)));
    executable.insert("sha256", Value::String(Text::from(digest)));
    run.record_mut()
        .insert("executable", Value::Object(executable));
    run.set_executable(spelled);
    run.save()?;
    Ok(encoded)
}

pub(super) fn unchanged(run: &Run<'_>, executable: &Path) -> Result<(), Stop> {
    let spelled = spelling(run, executable);
    let recorded = match run.record().get("executable") {
        Some(Value::Object(named)) => named.get("sha256"),
        _ => None,
    };
    let Some(Value::String(recorded)) = recorded else {
        return Err(Stop::Fault(text!(
            "the record holds no digest of the test executable ",
            &spelled
        )));
    };
    let found = digested(executable)
        .map_err(|error| Stop::Fault(text!("build: ", &spelled, ": ", error.to_string())))?;
    if found.as_deref().is_some_and(|found| *recorded == found) {
        return Ok(());
    }
    let now = match &found {
        Some(found) => text!(" behind the build and is ", found.as_str()),
        None => text!(" behind the build, and no regular file stands at the path"),
    };
    Err(Stop::refused(
        REJECTED,
        text!(
            "another build wrote the test executable ",
            &spelled,
            " during the run: its SHA-256 was ",
            recorded,
            now,
            " behind the last start"
        ),
    ))
}

fn command(run: &Run<'_>) -> Result<Vec<OsString>, Stop> {
    let encoded = |text: &Text, what: &str| {
        text.to_os()
            .ok_or_else(|| Stop::Fault(text!("build: the ", what, " holds a surrogate")))
    };
    let request = run.request();
    let mut argv = vec![request.cargo.clone(), OsString::from("test")];
    if run.is_workspace() {
        argv.push(OsString::from("--workspace"));
    } else {
        argv.push(OsString::from("-p"));
        argv.push(encoded(&request.package, "package name")?);
    }
    if !run.is_binary() && *run.target() == "lib" {
        argv.push(OsString::from("--lib"));
    } else {
        let selector = if run.is_binary() { "--bin" } else { "--test" };
        argv.push(OsString::from(selector));
        argv.push(encoded(run.target(), "target name")?);
    }
    if run.release() {
        argv.push(OsString::from("--release"));
    }
    if run.is_locked() {
        argv.push(OsString::from("--locked"));
    }
    argv.push(OsString::from("--no-run"));
    argv.push(OsString::from("--message-format=json"));
    Ok(argv)
}

pub(super) fn integer(value: i32) -> Integer {
    Integer::from_digits(value < 0, &value.unsigned_abs().to_string())
        .expect("the digits of an i32 form an integer")
}

/// `named` skips a line that is no JSON. With `package`, the `id` of the run's package, a line
/// counts only where its `package_id` is that text: a line of another package's target of the
/// same kind or name, and a line that states no `package_id` as a text, name no executable of
/// the run. When [`json::try_parse`] cannot reserve memory for a line,
/// `named` returns the fault `build: line <n> of build.stdout does not fit in memory`.
fn named(
    output: &Text,
    target: &Text,
    binary: bool,
    package: Option<&Text>,
) -> Result<Vec<Value>, Stop> {
    let library = !binary && *target == "lib";
    let kind = if binary { "bin" } else { "test" };
    let mut executables = Vec::new();
    let whole = output
        .to_str()
        .expect("a decoded output holds no surrogate");
    for (number, range) in output.line_ranges().enumerate() {
        let line = &whole[range];
        let fault = |what: &str| {
            Stop::Fault(text!(
                "build: line ",
                number + 1,
                " of build.stdout is JSON whose ",
                what,
                " is no object"
            ))
        };
        let message = match json::try_parse(line) {
            Ok(Ok(message)) => message,
            Ok(Err(_)) => continue,
            Err(_) => {
                return Err(Stop::Fault(text!(
                    "build: line ",
                    number + 1,
                    " of build.stdout does not fit in memory"
                )));
            }
        };
        let Value::Object(message) = message else {
            return Err(fault("value"));
        };
        let artifact = matches!(
            message.get("reason"),
            Some(Value::String(reason)) if *reason == "compiler-artifact"
        );
        let Some(executable) = message.get("executable").filter(|found| truthy(found)) else {
            continue;
        };
        if !artifact {
            continue;
        }
        match message.get("profile") {
            None => continue,
            Some(Value::Object(profile)) if profile.get("test").is_some_and(truthy) => {}
            Some(Value::Object(_)) => continue,
            Some(_) => return Err(fault("profile")),
        }
        let holds = |found: &Object, word: &str| match found.get("kind") {
            None => Ok(false),
            Some(Value::Array(kinds)) => Ok(kinds
                .iter()
                .any(|kind| matches!(kind, Value::String(kind) if *kind == word))),
            Some(Value::String(kind)) => Ok(kind.contains(&Text::from(word))),
            Some(Value::Object(kinds)) => Ok(kinds.get(word).is_some()),
            Some(_) => Err(Stop::Fault(text!(
                "build: line ",
                number + 1,
                " of build.stdout names a kind that is no list, text or object"
            ))),
        };
        let wanted = match message.get("target") {
            None => false,
            Some(Value::Object(found)) if library => holds(found, "lib")?,
            Some(Value::Object(found)) => {
                matches!(found.get("name"), Some(Value::String(name)) if name == target)
                    && holds(found, kind)?
            }
            Some(_) => return Err(fault("target")),
        };
        let own = package.is_none_or(
            |id| matches!(message.get("package_id"), Some(Value::String(found)) if found == id),
        );
        if wanted && own {
            executables.push(executable.clone());
        }
    }
    Ok(executables)
}

/// `digested` opens `path` once, following links, checks that the opened file is a regular file and
/// returns the SHA-256 of the bytes read through that descriptor. `O_NONBLOCK` makes the open of a FIFO
/// return immediately, and `O_NOCTTY` keeps a terminal from becoming the caller's controlling terminal.
/// `digested` returns `None` where the opened descriptor identifies a non-regular file.
///
/// # Errors
///
/// `digested` returns `Ok(None)` for open errors `InvalidInput`, `ENOENT`, `ENOTDIR`, and `ELOOP`, and
/// for another open error where the entry, links followed, is absent or no regular file. It propagates
/// other open errors.
fn digested(path: &Path) -> io::Result<Option<String>> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let mut file = match opened {
        Ok(file) => file,
        Err(error)
            if error.kind() == io::ErrorKind::InvalidInput
                || matches!(
                    error.raw_os_error(),
                    Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)
                ) =>
        {
            return Ok(None);
        }
        Err(error) => {
            return match fs::metadata(path) {
                Ok(status) if !status.is_file() => Ok(None),
                Err(missing) if missing.kind() == io::ErrorKind::NotFound => Ok(None),
                _ => Err(error),
            };
        }
    };
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    let mut digest = Sha256::new();
    let mut block = vec![0; 1 << 20];
    loop {
        match file.read(&mut block) {
            Ok(0) => break,
            Ok(count) => digest.update(&block[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(Some(python::hex(&digest.finalize())))
}

/// `pure` spells `path` as Python's `str(Path(path))` does: empty and `.` components dropped, exactly two
/// leading slashes kept as `//`, one or three or more written as `/`, and `.` for a relative path with
/// no component left.
fn pure(path: &Text) -> Text {
    let bytes = path.as_bytes();
    let mut spelled = Text::from(crate::paths::root(bytes));
    let mut first = true;
    let mut at = 0;
    for piece in bytes.split(|&byte| byte == b'/') {
        let range = at..at + piece.len();
        at = range.end + 1;
        if piece.is_empty() || piece == b"." {
            continue;
        }
        if !first {
            spelled.push_str("/");
        }
        spelled.push_range(path, range);
        first = false;
    }
    if spelled.is_empty() {
        spelled.push_str(".");
    }
    spelled
}

#[cfg(test)]
#[path = "build_tests.rs"]
mod tests;
