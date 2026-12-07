use crate::genmc::refusal::{Error, tool_failure};
use crate::json::{Object, Value};
use crate::paths::root;
use crate::python;
use crate::text::Text;

#[cfg(doc)]
use super::declaration::check_declaration;

/// `check_identity` judges `record` against the `verus` pins of `expected`, a declaration that
/// [`check_declaration`] admits, in order: the record is an object; its `install` is an object whose
/// `sha256` is the declared `install`; its `version`, `commit`, `toolchain` and `platform` each equal
/// their pins by [`python::equal`]; its `z3` is a text that opens with `Z3 version <pin> `; it names a
/// verifier path, absolute; and its `z3_path` is the file `z3` beside that path.
///
/// # Errors
///
/// `check_identity` returns a tool failure for the first check that `record` fails, [`Error::Key`]
/// where `expected` lacks a pin that a check reads, and [`Error::Type`] where `expected` or its
/// `verus` is no object.
pub fn check_identity(expected: &Value, record: &Value) -> Result<(), Error> {
    let pinned = pins(expected)?;
    let Value::Object(record) = record else {
        return Err(tool_failure(
            "the identity record must be a JSON object".to_owned(),
        ));
    };
    let member = |key: &str| record.get(key).unwrap_or(&Value::Null);
    let install = pin(pinned, "install")?;
    let held = |found: &Object| python::equal(found.get("sha256").unwrap_or(&Value::Null), install);
    if !matches!(member("install"), Value::Object(found) if held(found)) {
        return Err(tool_failure(format!(
            "the Verus install tree differs from the declared sha256 {}",
            python::str_of(install)
        )));
    }
    for key in ["version", "commit", "toolchain", "platform"] {
        let declared = pin(pinned, key)?;
        if !python::equal(member(key), declared) {
            return Err(tool_failure(format!(
                "verus {key} {}, declared {}",
                python::repr(member(key)),
                python::repr(declared)
            )));
        }
    }
    let declared = python::str_of(pin(pinned, "z3")?);
    let mut opening = Text::from("Z3 version ");
    opening.push_text(&declared);
    opening.push_str(" ");
    if !matches!(member("z3"), Value::String(z3) if z3.starts_with(&opening)) {
        return Err(tool_failure(format!(
            "the solver reports {}, declared Z3 {declared}",
            python::repr(member("z3"))
        )));
    }
    let path = match member("binary") {
        Value::Object(binary) => binary.get("path"),
        _ => None,
    };
    let path = match path {
        Some(Value::String(path)) if !path.is_empty() => path,
        _ => {
            return Err(tool_failure(
                "the identity record names no verifier path".to_owned(),
            ));
        }
    };
    if path.as_bytes().first() != Some(&b'/') {
        return Err(tool_failure(format!(
            "the verifier path {} is not absolute, so its solver would resolve from PATH",
            path.repr()
        )));
    }
    let solver = solver_beside(path);
    if !python::equal(member("z3_path"), &Value::String(solver.clone())) {
        return Err(tool_failure(format!(
            "the verifier's solver path VERUS_Z3_PATH={} is not the identified solver {solver}",
            python::repr(member("z3_path"))
        )));
    }
    Ok(())
}

pub(super) fn pins(expected: &Value) -> Result<&Object, Error> {
    let Value::Object(expected) = expected else {
        return Err(Error::Type("the declaration is no object".to_owned()));
    };
    match expected.get("verus") {
        Some(Value::Object(pins)) => Ok(pins),
        Some(_) => Err(Error::Type("the declared verus is no object".to_owned())),
        None => Err(Error::Key("'verus'".to_owned())),
    }
}

pub(super) fn pin<'a>(pins: &'a Object, key: &str) -> Result<&'a Value, Error> {
    pins.get(key)
        .ok_or_else(|| Error::Key(Text::from(key).repr()))
}

/// `solver_beside` is Python's `str(Path(path).parent / "z3")`, read over the code points of a text
/// that can hold a surrogate no file name spells.
fn solver_beside(path: &Text) -> Text {
    let mut names = vec![Text::new()];
    for code in path.code_points() {
        if code == u32::from(b'/') {
            names.push(Text::new());
        } else if let Some(name) = names.last_mut() {
            let _ = name.push_code_point(code);
        }
    }
    names.retain(|name| !name.is_empty() && *name != ".");
    names.pop();
    names.push(Text::from("z3"));
    let mut solver = Text::from(root(path.as_bytes()));
    solver.push_text(&Text::join("/", &names));
    solver
}
