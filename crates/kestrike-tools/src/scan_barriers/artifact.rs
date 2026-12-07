//! Selection counts every matching message before consulting the filesystem. Only a unique match
//! requires an executable of string type and a regular file at that name.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use super::judge::repr;
use super::{Class, End, Fault, Refusal};
use crate::json::{self, Object, Value};
use crate::{genmc, paths, python};

fn object<'a>(value: &'a Value, field: &str) -> Result<&'a Object, Fault> {
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(Fault::new(
            Class::AttributeError,
            format!("{field} is not an object"),
        )),
    }
}

fn named(value: Option<&Value>, name: &str) -> bool {
    matches!(value, Some(Value::String(text)) if text == &name)
}

fn counts(message: &Object) -> Result<bool, Fault> {
    if !named(message.get("reason"), "compiler-artifact")
        || !message.get("executable").is_some_and(python::truthy)
    {
        return Ok(false);
    }
    let Some(profile) = message.get("profile") else {
        return Ok(false);
    };
    if !object(profile, "profile")?
        .get("test")
        .is_some_and(python::truthy)
    {
        return Ok(false);
    }
    let Some(target) = message.get("target") else {
        return Ok(false);
    };
    let target = object(target, "target")?;
    if !named(target.get("name"), "kestrike") {
        return Ok(false);
    }
    Ok(match target.get("kind") {
        None => false,
        Some(Value::Array(items)) => items.iter().any(|item| named(Some(item), "lib")),
        Some(Value::String(kind)) => kind.contains(&"lib".into()),
        Some(Value::Object(kind)) => kind.get("lib").is_some(),
        Some(_) => {
            return Err(Fault::new(
                Class::TypeError,
                "target kind is not a container",
            ));
        }
    })
}

pub(super) struct Selected {
    pub message: Object,
    pub path: PathBuf,
    pure: PathBuf,
}

pub(super) fn selected(lines: &[&str]) -> Result<Selected, End> {
    let mut names = Vec::new();
    let mut last = None;
    for line in lines {
        let message = match json::parse(line) {
            Ok(value) => value,
            Err(e) if e.reason() == json::DEPTH_REASON => {
                return Err(Fault::new(
                    Class::RecursionError,
                    "build message exceeds the JSON nesting limit",
                )
                .into());
            }
            Err(_) => continue,
        };
        let Value::Object(message) = message else {
            return Err(Fault::new(Class::AttributeError, "build message is not an object").into());
        };
        if counts(&message)? {
            names.push(
                message
                    .get("executable")
                    .expect("a counted message names an executable")
                    .clone(),
            );
            last = Some(message);
        }
    }
    if let [value] = names.as_slice() {
        let Value::String(name) = value else {
            return Err(Fault::new(Class::TypeError, "executable is not a path string").into());
        };
        if let Some(path) = name.to_os() {
            let pure = PathBuf::from(OsString::from_vec(paths::pure_bytes(path.as_bytes())));
            if genmc::is_file(&pure).map_err(|e| Refusal::new(e.to_string()))? {
                return Ok(Selected {
                    message: last.expect("one counted message"),
                    path: path.into(),
                    pure,
                });
            }
        }
    }
    Err(Refusal::new(format!(
        "the build named {} kestrike library-test executables: {}",
        names.len(),
        repr(&Value::Array(names))
    ))
    .into())
}

/// Returns the complete Cargo message, including fields outside the selection predicate.
pub fn artifact(lines: &[&str]) -> Result<Object, End> {
    Ok(selected(lines)?.message)
}

/// The selected path drops empty and `.` components; `..` still traverses the filesystem.
pub fn select(lines: &[&str]) -> Result<PathBuf, End> {
    Ok(selected(lines)?.pure)
}
