//! Builds the lister of the package `source-anchors` with Cargo and lists the declarations of a Rust
//! source with it. `Listed` holds the lister's path and the rows of each distinct source for the
//! `Sources` value that owns it. A refusal or fault leaves the corresponding cache entry vacant.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::Arc;

use super::child::{Ended, output_within};
use super::repository::{Sources, lossy};
use crate::environ::{self, Environ};
use crate::hit_gate::Refusal;
use crate::json::{self, Value};
use crate::text::{Text, text};

/// `--target host-tuple` overrides `build.target` and `CARGO_BUILD_TARGET` because the lister runs on the
/// build host.
const BUILD: [&str; 8] = [
    "build",
    "--quiet",
    "--release",
    "--message-format=json-render-diagnostics",
    "--package",
    "source-anchors",
    "--target",
    "host-tuple",
];

/// `Declaration` holds the three tab-separated fields of one row the lister prints: `build`, `kind` and
/// `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    build: Text,
    kind: Text,
    text: Text,
}

impl Declaration {
    pub fn build(&self) -> &Text {
        &self.build
    }

    pub fn kind(&self) -> &Text {
        &self.kind
    }

    pub fn text(&self) -> &Text {
        &self.text
    }
}

#[derive(Debug, Default)]
pub(super) struct Listed {
    lister: Option<PathBuf>,
    rows: HashMap<String, Arc<[Declaration]>>,
}

/// Each `Sources` caches the first successful listing for each distinct `content` string. The lister
/// reads `content` from standard input and writes three tab-separated fields per line. On a lister-path
/// cache miss, `rust_declarations` builds the lister with the Cargo program and build directory from
/// `sources`. Both Cargo and the lister run under `sources.limit()`.
///
/// Until the call returns, the caller keeps three conditions of [`output_within`]: the call is the
/// one waiter of each child; SIGCHLD stays at its default disposition or at a handler, with
/// `SA_NOCLDWAIT` clear in both cases; and SIGPIPE stays ignored, so that a write to a lister that
/// closed its input returns an error, which ends the input.
///
/// # Errors
///
/// `rust_declarations` refuses with `` `<command>` did not run: <reason> `` a Cargo or a lister that
/// does not start or passes the limit. For a Cargo or a lister that exits other than 0 it refuses
/// with the last line of the child's standard error, decoded with U+FFFD for each sequence that is
/// not UTF-8 and stripped, or with `source-anchors failed` when that leaves no line. It refuses
/// with a count a build that names other than one `source-anchors` executable. It returns a fault
/// for a compiler-artifact line whose `target` is present and no object, for an executable that
/// cannot be encoded as a path, for standard output that is not UTF-8 from a lister that exited 0
/// and for a row of other than three fields. A fault of [`output_within`] passes through.
/// `rust_declarations` returns a fault for a row whose build is neither `production` nor `gated`.
/// The build's count of executables takes each compiler-artifact line of `source-anchors` whose
/// `executable` is a non-empty text.
pub fn rust_declarations(
    sources: &mut Sources,
    content: &str,
) -> Result<Arc<[Declaration]>, Refusal> {
    if let Some(rows) = sources.listed().rows.get(content) {
        return Ok(Arc::clone(rows));
    }
    let lister = lister(sources)?;
    let named = Text::from_os(lister.as_os_str());
    let output = started(
        sources,
        lister.as_os_str(),
        &[],
        sources.environ(),
        Some(content.as_bytes()),
        &named,
    )?;
    let listed = String::from_utf8(output).map_err(|error| {
        Refusal::fault(text!(
            "`",
            named,
            "` listed output that is not UTF-8: ",
            error.utf8_error().to_string()
        ))
    })?;
    let mut rows = Vec::new();
    for line in Text::from(listed).splitlines() {
        let line = line.to_str().expect("a line cut from UTF-8 text is UTF-8");
        let mut fields = line.split('\t');
        let (Some(build), Some(kind), Some(text), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(Refusal::fault(text!(
                "`",
                named,
                "` listed a row of ",
                line.split('\t').count(),
                " fields: ",
                Text::from(line).repr()
            )));
        };
        if !matches!(build, "production" | "gated") {
            return Err(Refusal::fault(text!(
                "`",
                named,
                "` listed a row whose build is neither production nor gated: ",
                Text::from(line).repr()
            )));
        }
        rows.push(Declaration {
            build: build.into(),
            kind: kind.into(),
            text: text.into(),
        });
    }
    let rows: Arc<[Declaration]> = rows.into();
    sources
        .listed()
        .rows
        .insert(content.to_owned(), Arc::clone(&rows));
    Ok(rows)
}

fn lister(sources: &mut Sources) -> Result<PathBuf, Refusal> {
    if let Some(lister) = &sources.listed().lister {
        return Ok(lister.clone());
    }
    let mut environ = sources.environ().clone();
    // An empty `CARGO_ENCODED_RUSTFLAGS` overrides `RUSTFLAGS`, `build.rustflags` and
    // `target.*.rustflags`.
    environ::set(&mut environ, "CARGO_ENCODED_RUSTFLAGS", OsString::new());
    let command = text!(Text::from_os(sources.cargo()), " ", BUILD.join(" "));
    let output = started(sources, sources.cargo(), &BUILD, &environ, None, &command)?;
    let found = artifacts(&output, &command)?;
    let [executable] = &found[..] else {
        return Err(Refusal::refused(text!(
            "`",
            command,
            "` named ",
            found.len(),
            " source-anchors executables, not one"
        )));
    };
    let lister = executable
        .to_os()
        .filter(|path| !path.as_bytes().contains(&0))
        .map(PathBuf::from)
        .ok_or_else(|| {
            Refusal::fault(text!(
                "`",
                command,
                "` named the executable ",
                executable.repr(),
                ", which cannot be encoded as a path"
            ))
        })?;
    sources.listed().lister = Some(lister.clone());
    Ok(lister)
}

fn started(
    sources: &Sources,
    program: &OsStr,
    args: &[&str],
    environ: &Environ,
    input: Option<&[u8]>,
    named: &Text,
) -> Result<Vec<u8>, Refusal> {
    let limit = sources.limit();
    let unrun = |reason: String| Refusal::refused(text!("`", named, "` did not run: ", reason));
    let output = match output_within(program, args, sources.build(), environ, input, limit)? {
        Ended::Exited(output) => output,
        Ended::Unstarted(error) => return Err(unrun(error.to_string())),
        Ended::Passed(_) => {
            return Err(unrun(format!(
                "timed out after {} seconds",
                limit.as_secs_f64()
            )));
        }
    };
    if !output.status.success() {
        let last = lossy(&output.stderr).strip().splitlines().pop();
        return Err(Refusal::refused(
            last.unwrap_or_else(|| Text::from("source-anchors failed")),
        ));
    }
    Ok(output.stdout)
}

fn artifacts(stdout: &[u8], command: &Text) -> Result<Vec<Text>, Refusal> {
    let mut found = Vec::new();
    for line in lossy(stdout).splitlines() {
        let line = line.to_str().expect("a line cut from UTF-8 text is UTF-8");
        let Ok(Value::Object(message)) = json::parse(line) else {
            continue;
        };
        if !matches!(message.get("reason"), Some(Value::String(reason)) if *reason == "compiler-artifact")
        {
            continue;
        }
        let name = match message.get("target") {
            None => None,
            Some(Value::Object(target)) => target.get("name"),
            Some(_) => {
                return Err(Refusal::fault(text!(
                    "`",
                    command,
                    "` printed a compiler-artifact line whose target is no object"
                )));
            }
        };
        if !matches!(name, Some(Value::String(name)) if *name == "source-anchors") {
            continue;
        }
        if let Some(Value::String(executable)) = message.get("executable")
            && !executable.is_empty()
        {
            found.push(executable.clone());
        }
    }
    Ok(found)
}

#[cfg(test)]
#[path = "lister_tests.rs"]
mod tests;
