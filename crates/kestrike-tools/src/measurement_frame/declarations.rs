//! The module parses a Python source in a child process that runs under the time limit of a
//! `Sources` value.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::Metadata;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

use super::child::{Ended, output_within};
use super::repository::{Sources, lossy};
use crate::environ::get;
use crate::hit_gate::Refusal;
use crate::ownership::execute_access;
use crate::python::returncode;
use crate::text::{Text, text};

/// The program that `python_declarations` runs as `<python> -I -B -c PROGRAM`, with the source's
/// bytes on standard input.
///
/// It decodes standard input as UTF-8 and writes one reply as UTF-8 to standard output. The walk
/// starts with the module, scans each body in source order and visits pending classes newest first;
/// for each function, asynchronous function and class directly in a visited body it writes the line
/// `def <name>` or `class <name>` behind the first line `declared`. If `ast.parse` raises
/// `SyntaxError` or `ValueError`, the program writes `refused` and then the exception's text. It
/// exits 0 after either reply. A source that starts with U+FEFF keeps that code point in the decoded
/// text, so `ast.parse` refuses it.
const PROGRAM: &str = r#"import ast, sys
source = sys.stdin.buffer.read().decode('utf-8')
try:
    pending = [ast.parse(source)]
except (SyntaxError, ValueError) as error:
    reply = f'refused\n{error}\n'
else:
    found = []
    while pending:
        for node in pending.pop().body:
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                found.append(f'def {node.name}\n')
            elif isinstance(node, ast.ClassDef):
                found.append(f'class {node.name}\n')
                pending.append(node)
    reply = 'declared\n' + ''.join(found)
sys.stdout.buffer.write(reply.encode('utf-8'))
"#;

const ARGS: [&str; 4] = ["-I", "-B", "-c", PROGRAM];

/// Python 3.11 and later take the interpreter's location from these variables under `-I` as well,
/// and look for a virtual environment's configuration beside it.
const LAUNCHERS: [&str; 2] = ["PYTHONEXECUTABLE", "__PYVENV_LAUNCHER__"];

/// `python_declarations` returns the distinct declaration texts for functions, asynchronous functions
/// and classes directly in the module's body of `content` or in the body of a class found that way:
/// `def <name>` for a function of either kind and `class <name>` for a class. It starts the Python
/// command of `sources` by the absolute path its lookup selects, in the build directory, with the environment and
/// the time limit of `sources`. The limit counts from the spawn's return over the write of the input,
/// the end of both output streams and the child's exit; the wait for the child after its kill at the
/// limit has no bound.
///
/// The call trusts the interpreter it starts. `-I` ignores `PYTHONPATH`, `PYTHONHOME` and
/// `PYTHONWARNINGS`; the interpreter's installation, its standard library and its site initialization
/// run as installed.
///
/// The call must be the child's only waiter until the child is reaped. Until the call returns, the
/// caller keeps SIGCHLD at its default disposition or at a handler without `SA_NOCLDWAIT`, and keeps
/// SIGPIPE ignored, as Rust's runtime sets it before `main`, so that a child that closes its input
/// early ends the write of the input.
///
/// # Errors
///
/// For a `refused` header, `python_declarations` returns [`Refusal::refused`] with
/// `does not parse as Python: <message>`. `<message>` contains the text after the header's line,
/// excluding the final line feed. The function returns [`Refusal::fault`] before any start where the
/// environment of `sources` sets `PYTHONEXECUTABLE` or `__PYVENV_LAUNCHER__` to a value that is not
/// empty, and where the lookup gives no path: sources that name no Python command, a command without a slash with no `PATH` in the
/// environment or with no candidate the lookup takes, a path that cannot be made absolute, a path
/// that ends in `/` or `/.`, and a path
/// with a `..` part that ends in `..` or whose directory does not resolve. The launch attempt reports
/// any execution error. `python_declarations` returns a fault for a child that did not start, passed
/// the limit or exited unsuccessfully; for SIGCHLD ignored or carrying `SA_NOCLDWAIT` at the start;
/// for a failed poll, read or write of a pipe, output that cannot be held in memory, a failed kill or
/// a failed wait; and for a malformed reply: output that is not UTF-8, a reply that does not end with
/// a line feed, a first line other than `declared` and `refused`, `refused` with no line behind it,
/// and a row behind `declared` other than `def <name>` or `class <name>`. A name holds one or more
/// characters: an ASCII character of it is a letter, `_` or, past the first, a digit, and a
/// character outside ASCII is neither white space nor a control. A fault of this function names the
/// Python command as `sources` holds it, and a fault of the runner names the path the lookup selected.
pub fn python_declarations(sources: &Sources, content: &str) -> Result<BTreeSet<Text>, Refusal> {
    let named = Text::from_os(sources.python().unwrap_or_default());
    let fault = |tail: Text| Refusal::fault(text!("`", named, "` ", tail));
    let launcher = LAUNCHERS
        .into_iter()
        .find(|name| get(sources.environ(), name).is_some_and(|value| !value.is_empty()));
    if let Some(launcher) = launcher {
        return Err(fault(text!("did not run: the environment sets ", launcher)));
    }
    let program = located(sources).map_err(|reason| fault(text!("did not run: ", reason)))?;
    let limit = sources.limit();
    let started = output_within(
        program.as_os_str(),
        &ARGS,
        sources.build(),
        sources.environ(),
        Some(content.as_bytes()),
        limit,
    )?;
    let output = match started {
        Ended::Exited(output) => output,
        Ended::Unstarted(error) => return Err(fault(text!("did not run: ", error.to_string()))),
        Ended::Passed(_) => {
            return Err(fault(text!(
                "did not run: timed out after ",
                limit.as_secs_f64().to_string(),
                " seconds"
            )));
        }
    };
    if !output.status.success() {
        let mut ended = text!("exited ", returncode(output.status));
        if let Some(last) = lossy(&output.stderr).strip().splitlines().pop() {
            ended.push_str(": ");
            ended.push_text(&last);
        }
        return Err(fault(ended));
    }
    let reply = String::from_utf8(output.stdout).map_err(|error| {
        fault(text!(
            "replied with output that is not UTF-8: ",
            error.utf8_error().to_string()
        ))
    })?;
    replied(&reply, &fault)
}

/// `located` returns the path the child starts, which is absolute and holds no `..` component; the
/// interpreter places its installation by this path, its `argv[0]`. A Python command that holds a
/// slash is the one candidate. For a command without a slash, each entry of the environment's `PATH`
/// joined with the command is a candidate, in order, and the lookup takes the first that passes. A
/// `PATH` candidate passes when its status shows a regular file with an execute bit, or the status
/// read fails for a reason other than a failed lookup, and its access probe succeeds or fails with
/// an error other than a denial (`EACCES`) and a failed lookup (`ENOENT`, `ENOTDIR`, `ELOOP`,
/// `ENAMETOOLONG`, a NUL byte in the path). `ENOSYS` or `EPERM` from a host that refuses the probe
/// leaves execute permission unknown, and the start attempt reports any execution error. `searched`
/// resolves a relative command containing a slash and each empty or relative `PATH` entry against
/// the build directory, where the child starts. For a candidate without a `..` component, `placed`
/// preserves symbolic links and uses the process's working directory only for relative paths. For
/// a candidate ending in `/` or `/.`, or whose final component is `..`, `placed` returns an error.
/// For a candidate with a `..` component ahead of a final file name, `placed` resolves the parent
/// directory in the calling process and appends the file's own name, so Python uses the interpreter
/// link's location to find its installation. A link on the way to that directory that is relative
/// to the process, such as `/proc/self/cwd`, resolves to the calling process's target, and the
/// child starts the file under that target. The kernel resolves a kept link again at the start, in the child: an
/// entry such as `/proc/self/cwd` names the calling process's directory to the probe and the build
/// directory to the start.
fn located(sources: &Sources) -> Result<PathBuf, Text> {
    searched(sources, execute_access)
}

/// `searched` is [`located`] with `probe` as the access probe of a candidate.
fn searched(sources: &Sources, probe: impl Fn(&Path) -> io::Result<()>) -> Result<PathBuf, Text> {
    let python = sources
        .python()
        .ok_or("the sources name no Python command")?;
    let build = sources.build();
    if python.as_bytes().contains(&b'/') {
        return placed(&build.join(python));
    }
    let path = get(sources.environ(), "PATH")
        .ok_or("a command named without a slash needs a PATH in the environment")?;
    let found = std::env::split_paths(path)
        .map(|entry| build.join(entry).join(python))
        .find(|candidate| runnable(candidate.metadata(), || probe(candidate)))
        .ok_or(
            "no directory of the PATH in the environment holds an executable file of that name",
        )?;
    placed(&found)
}

fn runnable(status: io::Result<Metadata>, probe: impl FnOnce() -> io::Result<()>) -> bool {
    match status {
        Ok(status) if !status.is_file() || status.permissions().mode() & 0o111 == 0 => false,
        Err(error) if unfound(&error) => false,
        _ => admitted(probe()),
    }
}

fn placed(path: &Path) -> Result<PathBuf, Text> {
    let shown = || Text::from_os(path.as_os_str()).repr();
    let raw = path.as_os_str().as_bytes();
    if raw.ends_with(b"/") || raw.ends_with(b"/.") {
        return Err(text!(
            "the path ",
            shown(),
            " ends in `/` or `/.` and names a directory"
        ));
    }
    if !path.components().any(|part| part == Component::ParentDir) {
        return std::path::absolute(path).map_err(|error| {
            text!(
                "the path ",
                shown(),
                " cannot be made absolute: ",
                error.to_string()
            )
        });
    }
    match (path.parent(), path.file_name()) {
        (Some(directory), Some(name)) => physical(directory, name),
        _ => Err(text!(
            "the path ",
            shown(),
            " ends in `..` and names no file"
        )),
    }
}

/// `physical` returns `name` under the path `directory` resolves to in the file system, which is
/// absolute and holds no `..` and no link. `name` stays as given.
fn physical(directory: &Path, name: &OsStr) -> Result<PathBuf, Text> {
    match directory.canonicalize() {
        Ok(resolved) => Ok(resolved.join(name)),
        Err(error) => Err(text!(
            "the directory ",
            Text::from_os(directory.as_os_str()).repr(),
            " of the file to start does not resolve: ",
            error.to_string()
        )),
    }
}

/// `unfound` holds for the error of a lookup that reaches no file, a path with a NUL byte included.
fn unfound(error: &io::Error) -> bool {
    match error.raw_os_error() {
        Some(code) => {
            matches!(
                code,
                libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::ENAMETOOLONG
            )
        }
        None => error.kind() == io::ErrorKind::InvalidInput,
    }
}

/// `admitted` treats inconclusive probe errors such as `ENOSYS` and `EPERM` as permission to attempt
/// execution.
fn admitted(probe: io::Result<()>) -> bool {
    match probe {
        Ok(()) => true,
        Err(error) => !(unfound(&error) || error.raw_os_error() == Some(libc::EACCES)),
    }
}

/// `replied` reads the reply of the child: `declared` and one row for each declaration, or `refused`
/// and the parser's message, each line ending with a line feed. Every other form is a fault.
fn replied(reply: &str, fault: &dyn Fn(Text) -> Refusal) -> Result<BTreeSet<Text>, Refusal> {
    let Some(body) = reply.strip_suffix('\n') else {
        return Err(fault(Text::from("replied with no final line feed")));
    };
    let (first, rest) = match body.split_once('\n') {
        Some((first, rest)) => (first, Some(rest)),
        None => (body, None),
    };
    match (first, rest) {
        ("declared", None) => Ok(BTreeSet::new()),
        ("declared", Some(rows)) => rows
            .split('\n')
            .map(|row| {
                if declares(row) {
                    Ok(Text::from(row))
                } else {
                    Err(fault(text!(
                        "replied the row ",
                        Text::from(row).repr(),
                        ", which names no def or class"
                    )))
                }
            })
            .collect(),
        ("refused", Some(message)) => Err(Refusal::refused(text!(
            "does not parse as Python: ",
            message
        ))),
        ("refused", None) => Err(fault(Text::from("replied refused with no message"))),
        (other, _) => Err(fault(text!(
            "replied ",
            Text::from(other).repr(),
            ", which is neither declared nor refused"
        ))),
    }
}

/// `declares` holds for `def <name>` and `class <name>`, where an ASCII character of the name is a
/// letter, `_` or, past the first, a digit, and any other character is neither whitespace nor a
/// control. A letter or a number outside ASCII passes whatever Unicode release the interpreter holds.
fn declares(row: &str) -> bool {
    row.strip_prefix("def ")
        .or_else(|| row.strip_prefix("class "))
        .is_some_and(|name| {
            name.chars().enumerate().all(|(at, letter)| {
                if letter.is_ascii() {
                    letter == '_'
                        || letter.is_ascii_alphabetic()
                        || (at > 0 && letter.is_ascii_digit())
                } else {
                    !(letter.is_whitespace() || letter.is_control())
                }
            }) && !name.is_empty()
        })
}

#[cfg(test)]
#[path = "declarations_tests.rs"]
mod tests;
