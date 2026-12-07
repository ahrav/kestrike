//! Selection counts every matching message before consulting the filesystem. Only a unique match
//! requires an executable of string type and a regular file at that name.

use std::path::{Path, PathBuf};

use super::judge::repr;
use super::{Class, End, Fault, Refusal};
use crate::json::{self, Object, Value};
use crate::{genmc, paths, python, text::Text};

fn shape(line: usize, class: Class, field: &str, wanted: &str, value: &Value) -> Fault {
    Fault::new(
        class,
        format!(
            "build line {line}: {field} is {}, expected {wanted}",
            python::type_name(value)
        ),
    )
}

fn object<'a>(line: usize, value: &'a Value, field: &str) -> Result<&'a Object, Fault> {
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(shape(
            line,
            Class::AttributeError,
            field,
            "an object",
            value,
        )),
    }
}

fn named(value: Option<&Value>, name: &str) -> bool {
    matches!(value, Some(Value::String(text)) if text == &name)
}

fn counts(line: usize, message: &Object) -> Result<bool, Fault> {
    if !named(message.get("reason"), "compiler-artifact")
        || !message.get("executable").is_some_and(python::truthy)
    {
        return Ok(false);
    }
    let Some(profile) = message.get("profile") else {
        return Ok(false);
    };
    if !object(line, profile, "profile")?
        .get("test")
        .is_some_and(python::truthy)
    {
        return Ok(false);
    }
    let Some(target) = message.get("target") else {
        return Ok(false);
    };
    let target = object(line, target, "target")?;
    if !named(target.get("name"), "kestrike") {
        return Ok(false);
    }
    Ok(match target.get("kind") {
        None => false,
        Some(Value::Array(items)) => items.iter().any(|item| named(Some(item), "lib")),
        Some(Value::String(kind)) => kind.contains(&"lib".into()),
        Some(Value::Object(kind)) => kind.get("lib").is_some(),
        Some(value) => {
            return Err(shape(
                line,
                Class::TypeError,
                "target kind",
                "a container",
                value,
            ));
        }
    })
}

pub(super) struct Selected {
    pub message: Object,
    pub path: PathBuf,
    pure: Text,
}

fn pure(name: &Text) -> Text {
    let mut result = Text::from(paths::root(name.as_bytes()));
    let mut offset = 0;
    let mut first = true;
    for piece in name.as_bytes().split(|&c| c == b'/') {
        let end = offset + piece.len();
        if !piece.is_empty() && piece != b"." {
            if !first {
                result.push_str("/");
            }
            result.push_range(name, offset..end);
            first = false;
        }
        offset = end + 1;
    }
    if result.is_empty() {
        result.push_str(".");
    }
    result
}

pub(super) fn selected(lines: &[&str]) -> Result<Selected, End> {
    let mut names = Vec::new();
    let mut last = None;
    for (i, line) in lines.iter().enumerate() {
        let number = i + 1;
        let message = match json::parse(line) {
            Ok(value) => value,
            Err(e) if e.reason() == json::DEPTH_REASON => {
                return Err(Fault::new(
                    Class::RecursionError,
                    format!(
                        "build line {number} exceeds the JSON nesting limit of {}",
                        json::MAX_DEPTH
                    ),
                )
                .into());
            }
            Err(_) => continue,
        };
        let Value::Object(message) = message else {
            return Err(shape(
                number,
                Class::AttributeError,
                "message",
                "an object",
                &message,
            )
            .into());
        };
        if counts(number, &message)?
            && let Some((mut earlier, _)) = last.replace((message, number))
        {
            names.push(earlier.remove("executable").expect("a counted executable"));
        }
    }
    if let Some((mut message, number)) = last {
        if names.is_empty() {
            let value = message.get("executable").expect("a counted executable");
            let Value::String(name) = value else {
                return Err(shape(
                    number,
                    Class::TypeError,
                    "executable",
                    "a path string",
                    value,
                )
                .into());
            };
            let pure = pure(name);
            if let Some(os) = pure.to_os()
                && genmc::is_file(Path::new(&os)).map_err(|e| Refusal::new(e.to_string()))?
            {
                let path = name
                    .to_os()
                    .expect("only ASCII components were removed")
                    .into();
                return Ok(Selected {
                    message,
                    path,
                    pure,
                });
            }
        }
        names.push(message.remove("executable").expect("a counted executable"));
    }
    Err(Refusal::new(format!(
        "the build named {} kestrike library-test executables: {}",
        names.len(),
        repr(&Value::Array(names))
    ))
    .into())
}

/// Relative executable names resolve against the caller's working directory. The complete Cargo
/// message survives selection, including fields outside the predicate.
///
/// # Errors
///
/// Non-depth parse errors skip a line. Excessive nesting, a non-object message, or a wrong field
/// type reached by the predicate is a fault. A count other than one refuses before the sole
/// executable's string type is checked. A missing regular file or a failed lookup refuses.
pub fn artifact(lines: &[&str]) -> Result<Object, End> {
    Ok(selected(lines)?.message)
}

/// The selected path drops empty and `.` components and retains the code points of each other
/// component, including surrogate escapes that together encode a UTF-8 sequence.
///
/// # Errors
///
/// Selection uses the working directory and returns the errors of [`artifact`].
pub fn select(lines: &[&str]) -> Result<Text, End> {
    Ok(selected(lines)?.pure)
}
