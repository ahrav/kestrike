//! The module confines the parse of a Python source to a child process, so the caller's limit bounds
//! it.

use std::collections::BTreeSet;
use std::os::unix::ffi::OsStrExt;

use super::child::{Ended, output_within};
use super::repository::{Sources, lossy};
use crate::environ::get;
use crate::hit_gate::Refusal;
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

/// `python_declarations` returns the distinct declaration texts for functions, asynchronous functions
/// and classes directly in the module's body of `content` or in the body of a class found that way:
/// `def <name>` for a function of either kind and `class <name>` for a class. It starts the Python
/// command of `sources` in the build directory with the environment and time limit from `sources`.
/// The call must be the child's only waiter. The caller must keep SIGCHLD at its default disposition
/// or install a handler without `SA_NOCLDWAIT` until the call returns.
///
/// # Errors
///
/// For a `refused` header, `python_declarations` returns [`Refusal::refused`] with
/// `does not parse as Python: <message>`. `<message>` contains the text after the header's line,
/// excluding the final line feed. The function returns [`Refusal::fault`] for a Python command named
/// without a slash where the environment of `sources` holds no `PATH`, and for a child that did not
/// start, passed the limit or exited unsuccessfully. Invalid UTF-8 in standard output, a reply without
/// a final line feed, a reply header other than `declared` or `refused`, a `refused` header with no
/// line behind it and a row behind `declared` other than `def <name>` or `class <name>` produce a
/// fault. `python_declarations` propagates errors from `output_within` unchanged.
pub fn python_declarations(sources: &Sources, content: &str) -> Result<BTreeSet<Text>, Refusal> {
    let named = Text::from_os(sources.python());
    let fault = |tail: Text| Refusal::fault(text!("`", named, "` ", tail));
    if !sources.python().as_bytes().contains(&b'/') && get(sources.environ(), "PATH").is_none() {
        return Err(fault(Text::from(
            "did not run: a command named without a slash needs a PATH in the environment",
        )));
    }
    let limit = sources.limit();
    let started = output_within(
        sources.python(),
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

fn declares(row: &str) -> bool {
    row.strip_prefix("def ")
        .or_else(|| row.strip_prefix("class "))
        .is_some_and(|name| {
            !name.is_empty()
                && !name
                    .chars()
                    .any(|letter| letter.is_whitespace() || letter.is_control())
        })
}

#[cfg(test)]
#[path = "declarations_tests.rs"]
mod tests;
