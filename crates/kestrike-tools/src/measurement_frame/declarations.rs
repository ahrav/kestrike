//! The module confines the parse of a Python source to a child process, so the caller's limit bounds
//! it.

use std::collections::BTreeSet;

use super::child::{Ended, output_within};
use super::repository::{Sources, lossy};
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
/// exits 0 after either reply.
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

/// `python_declarations` returns the declarations that [`PROGRAM`] lists for `content`, each as the
/// text of its line. It starts the Python command of `sources` in their build directory, with their
/// environment and under their limit, once a call.
///
/// # Errors
///
/// For a `refused` header, `python_declarations` returns [`Refusal::refused`] with
/// `does not parse as Python: <message>`. `<message>` contains the text after the header, excluding
/// the final line feed. The function returns [`Refusal::fault`] for a child that did not start,
/// passed the limit or exited unsuccessfully. Invalid UTF-8 in standard output, a reply without a
/// final line feed or a reply header other than `declared` or `refused` produces a fault.
/// `python_declarations` propagates errors from `output_within` unchanged.
pub fn python_declarations(sources: &Sources, content: &str) -> Result<BTreeSet<Text>, Refusal> {
    let named = Text::from_os(sources.python());
    let fault = |tail: Text| Refusal::fault(text!("`", named, "` ", tail));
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
    let (first, rest) = body.split_once('\n').unwrap_or((body, ""));
    match first {
        "declared" if rest.is_empty() => Ok(BTreeSet::new()),
        "declared" => Ok(rest.split('\n').map(Text::from).collect()),
        "refused" => Err(Refusal::refused(text!("does not parse as Python: ", rest))),
        other => Err(fault(text!(
            "replied ",
            Text::from(other).repr(),
            ", which is neither declared nor refused"
        ))),
    }
}

#[cfg(test)]
#[path = "declarations_tests.rs"]
mod tests;
