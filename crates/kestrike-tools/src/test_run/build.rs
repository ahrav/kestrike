use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::run::{Run, decoded, exited, read};
use super::{BUILD_FAILURE, REJECTED, Stop};
use crate::json::{self, Integer, Object, Value};
use crate::python::{self, truthy};
use crate::text::{Text, text};

/// `build` runs `<cargo> test -p <package> --lib --no-run --message-format=json` through
/// [`supervise()`](super::supervise())
/// into `build.stdout` and `build.stderr` of the run directory, joins the record with the command and
/// the status, finds the one library test executable the output names, joins the record with its path
/// and the SHA-256 of its bytes, saves and returns the path.
///
/// A line of the output counts where it is JSON, its `reason` is `compiler-artifact`, its `executable`
/// and its `profile.test` are truthy and its `target.kind` holds `lib`: an item of a list, a part of a
/// text or a key of an object.
///
/// # Errors
///
/// A nonzero status yields `the build exited <status>` ([`BUILD_FAILURE`]) before `build` saves the
/// record. If the output names zero or multiple executables, or the sole path fails the regular-file
/// check, `build` returns `the build named <n> executables for lib: <list>` ([`REJECTED`]). A
/// non-object JSON value on an output line, a non-object `target` or `profile`, a `kind` of another
/// type, a sole non-string `executable`, a Cargo process that cannot start, a failed read and a failed
/// save are faults. When [`json::try_parse`] cannot reserve memory for a line of `build.stdout`,
/// `build` returns the fault `build: line <n> of build.stdout does not fit in memory` before it
/// saves. `build` copies each named executable's value with `clone`. Allocation failure in `clone`
/// ends the process.
pub fn build(run: &mut Run<'_>) -> Result<PathBuf, Stop> {
    let request = run.request();
    let package = request
        .package
        .to_os()
        .ok_or_else(|| Stop::Fault(text!("build: the package name holds a surrogate")))?;
    let argv: Vec<OsString> = [
        request.cargo.clone(),
        OsString::from("test"),
        OsString::from("-p"),
        package,
        OsString::from("--lib"),
        OsString::from("--no-run"),
        OsString::from("--message-format=json"),
    ]
    .into();
    let (status, out) = exited(run, "build", &argv)?;
    let mut entry = Object::new();
    entry.insert(
        "command",
        Value::Array(
            argv.iter()
                .map(|word| Value::String(Text::from_os(word)))
                .collect(),
        ),
    );
    entry.insert("exit", Value::Integer(integer(status)));
    run.record_mut().insert("build", Value::Object(entry));
    if status != 0 {
        return Err(Stop::refused(
            BUILD_FAILURE,
            text!("the build exited ", status),
        ));
    }
    let executables = named(&decoded(&read("build", &out)?))?;
    let listed = Value::Array(executables.clone());
    let refused = || {
        Stop::refused(
            REJECTED,
            text!(
                "the build named ",
                executables.len(),
                " executables for lib: ",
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
    executable.insert("path", Value::String(spelled));
    executable.insert("sha256", Value::String(Text::from(digest)));
    run.record_mut()
        .insert("executable", Value::Object(executable));
    run.save()?;
    Ok(encoded)
}

fn integer(value: i32) -> Integer {
    Integer::from_digits(value < 0, &value.unsigned_abs().to_string())
        .expect("the digits of an i32 form an integer")
}

/// `named` skips a line that is no JSON. When [`json::try_parse`] cannot reserve memory for a line,
/// `named` returns the fault `build: line <n> of build.stdout does not fit in memory`.
fn named(output: &Text) -> Result<Vec<Value>, Stop> {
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
        let wanted = match message.get("target") {
            None => false,
            Some(Value::Object(target)) => match target.get("kind") {
                None => false,
                Some(Value::Array(kinds)) => kinds
                    .iter()
                    .any(|kind| matches!(kind, Value::String(kind) if *kind == "lib")),
                Some(Value::String(kind)) => kind.contains(&Text::from("lib")),
                Some(Value::Object(kinds)) => kinds.get("lib").is_some(),
                Some(_) => {
                    return Err(Stop::Fault(text!(
                        "build: line ",
                        number + 1,
                        " of build.stdout names a kind that is no list, text or object"
                    )));
                }
            },
            Some(_) => return Err(fault("target")),
        };
        if wanted {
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
