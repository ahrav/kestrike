use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::configuration::from_text;
use super::definitions::safety_conjuncts;
use super::{Case, checked, completes, definitions, statements};
use crate::json::{Object, Value};
use crate::text::{Text, newlines};

const SOURCE_BYTES: u64 = 8 << 20;

fn source(path: &Path, root: &Path) -> Result<(PathBuf, Vec<u8>), String> {
    let failed =
        |reason: &dyn std::fmt::Display| format!("{} cannot be read: {reason}", path.display());
    let file = path.canonicalize().map_err(|e| failed(&e))?;
    if !file.starts_with(root) {
        return Err(failed(&format_args!(
            "it resolves outside {}",
            root.display()
        )));
    }
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&file)
        .map_err(|e| failed(&e))?;
    if !opened.metadata().map_err(|e| failed(&e))?.is_file() {
        return Err(failed(&"it is not a regular file"));
    }
    let mut bytes = Vec::new();
    opened
        .take(SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| failed(&e))?;
    if bytes.len() as u64 > SOURCE_BYTES {
        return Err(failed(&format_args!("larger than {SOURCE_BYTES} bytes")));
    }
    Ok((file, bytes))
}

fn unreadable(reason: String) -> Value {
    let mut value = Object::new();
    value.insert("unreadable", Value::String(Text::from(reason)));
    Value::Object(value)
}

pub(super) fn document(top: &Path, name: &OsStr, cases: &[Case]) -> Result<Value, String> {
    if !crate::paths::single(name) || Path::new(name).extension() != Some(OsStr::new("tla")) {
        return Err("properties needs one .tla file name".to_owned());
    }
    let directory = top.join("tla");
    let root = match directory.canonicalize() {
        Ok(root) => root,
        Err(error) => {
            return Ok(unreadable(format!(
                "{} cannot be read: {error}",
                directory.display()
            )));
        }
    };
    let (file, bytes) = match source(&root.join(name), &root) {
        Ok(held) if held.0.parent() == Some(root.as_path()) => held,
        Ok(_) => return Err("properties needs a model directly in tla/".to_owned()),
        Err(error) => return Ok(unreadable(error)),
    };
    let model = match std::str::from_utf8(&bytes) {
        Ok(model) => model,
        Err(error) => {
            return Ok(unreadable(format!(
                "{} cannot be read: {error}",
                file.display()
            )));
        }
    };
    let model = newlines(model.to_owned());
    let defined = definitions(&model).map_err(|e| e.to_string())?;
    let mut found = BTreeSet::new();
    let mut conjuncts = None;
    for case in cases {
        if case.mutation.is_some()
            || !completes(case).map_err(|e| e.to_string())?
            || ![case.target.as_str(), &format!("{}.tla", case.module)]
                .iter()
                .any(|name| file.file_name() == Some(OsStr::new(name)))
        {
            continue;
        }
        let base = match source(&root.join(&case.base), &root) {
            Ok((_, bytes)) => match String::from_utf8(bytes) {
                Ok(base) => newlines(base),
                Err(error) => {
                    return Ok(unreadable(format!(
                        "{} cannot be read: {error}",
                        root.join(&case.base).display()
                    )));
                }
            },
            Err(error) => return Ok(unreadable(error)),
        };
        let config = from_text(case, base).map_err(|e| e.to_string())?;
        let held = checked(&config).map_err(|e| e.to_string())?;
        let rebound: BTreeSet<_> = statements(&config)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|(keyword, _)| matches!(keyword.as_str(), "CONSTANT" | "CONSTANTS"))
            .flat_map(|(_, operands)| {
                operands
                    .windows(2)
                    .filter(|pair| pair[1] == "<-")
                    .map(|pair| pair[0].clone())
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut names: BTreeSet<_> = held
            .invariants
            .into_iter()
            .chain(held.properties)
            .filter(|name| !rebound.contains(name))
            .collect();
        if names.contains("Safety")
            && let Some(def) = defined.get("Safety")
        {
            if conjuncts.is_none() {
                conjuncts = Some(safety_conjuncts(&def.body).map_err(|e| e.to_string())?);
            }
            names.extend(
                conjuncts
                    .iter()
                    .flatten()
                    .filter(|name| !rebound.contains(*name))
                    .cloned(),
            );
        }
        found.extend(names.into_iter().filter(|name| defined.get(name).is_some()));
    }
    let mut answer = Object::new();
    answer.insert(
        "properties",
        Value::Array(
            found
                .into_iter()
                .map(|name| Value::String(Text::from(name)))
                .collect(),
        ),
    );
    answer.insert(
        "sha256",
        Value::String(Text::from(crate::python::hexdigest(&bytes))),
    );
    Ok(Value::Object(answer))
}

#[cfg(test)]
#[path = "properties_tests.rs"]
mod tests;
