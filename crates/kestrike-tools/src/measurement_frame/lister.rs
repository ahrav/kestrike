use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use super::child::{Ended, output_within};
use super::repository::{Sources, lossy};
use crate::environ;
use crate::hit_gate::Refusal;
use crate::json::{self, Value};
use crate::text::{Text, text};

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
/// reads `content` on standard input and prints one row of three tab-separated fields a line.
pub fn rust_declarations(
    sources: &mut Sources,
    content: &str,
) -> Result<Arc<[Declaration]>, Refusal> {
    if let Some(rows) = sources.listed().rows.get(content) {
        return Ok(Arc::clone(rows));
    }
    let lister = lister(sources)?;
    let named = Text::from_os(lister.as_os_str());
    let ended = output_within(
        lister.as_os_str(),
        &[] as &[&str],
        sources.build(),
        sources.environ(),
        Some(content.as_bytes()),
        sources.limit(),
    )?;
    let output = ran(ended, &named, sources)?;
    let listed = std::str::from_utf8(&output).map_err(|error| {
        Refusal::fault(text!(
            "`",
            named,
            "` listed output that is not UTF-8: ",
            error.to_string()
        ))
    })?;
    let mut rows = Vec::new();
    for line in Text::from(listed).splitlines() {
        let line = line.to_str().expect("a line cut from UTF-8 text is UTF-8");
        let fields: Vec<&str> = line.split('\t').collect();
        let [build, kind, text] = fields[..] else {
            return Err(Refusal::fault(text!(
                "`",
                named,
                "` listed a row of ",
                fields.len(),
                " fields: ",
                Text::from(line).repr()
            )));
        };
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
    environ::set(&mut environ, "CARGO_ENCODED_RUSTFLAGS", OsString::new());
    let mut command = Text::from_os(sources.cargo());
    for arg in BUILD {
        command.push_str(" ");
        command.push_str(arg);
    }
    let ended = output_within(
        sources.cargo(),
        &BUILD,
        sources.build(),
        &environ,
        None,
        sources.limit(),
    )?;
    let output = ran(ended, &command, sources)?;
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
    let lister = PathBuf::from(executable.to_os().ok_or_else(|| {
        Refusal::fault(text!(
            "`",
            command,
            "` named the executable ",
            executable.repr(),
            ", which cannot be encoded as a path"
        ))
    })?);
    sources.listed().lister = Some(lister.clone());
    Ok(lister)
}

fn ran(ended: Ended, named: &Text, sources: &Sources) -> Result<Vec<u8>, Refusal> {
    let unrun = |reason: String| Refusal::refused(text!("`", named, "` did not run: ", reason));
    let output = match ended {
        Ended::Exited(output) => output,
        Ended::Unstarted(error) => return Err(unrun(error.to_string())),
        Ended::Passed(_) => {
            return Err(unrun(format!(
                "timed out after {} seconds",
                sources.limit().as_secs_f64()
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
