//! [`roster`] gives the runner's cases in the runner's order, from the listing of
//! [`crate::quint_check::listing`].

use std::io;
use std::path::Path;

use crate::genmc::refusal::Error;
use crate::json::{Integer, Object, Value};
use crate::quint_check::listing::{Unlisted, listed_fields};
use crate::quint_check::{Case, CaseFields, Command, Depth, Expected};

fn shaped(name: &str, member: &str) -> Error {
    Error::Type(format!(
        "the listed case {name:?} holds {member} in another form"
    ))
}

fn text(case: &Object, name: &str, member: &str) -> Result<String, Error> {
    match case.get(member) {
        Some(Value::String(text)) => text
            .to_str()
            .map(str::to_owned)
            .ok_or_else(|| shaped(name, member)),
        _ => Err(shaped(name, member)),
    }
}

fn optional(case: &Object, name: &str, member: &str) -> Result<Option<String>, Error> {
    match case.get(member) {
        Some(Value::Null) => Ok(None),
        _ => text(case, name, member).map(Some),
    }
}

fn integer(case: &Object, name: &str, member: &str) -> Result<Option<Integer>, Error> {
    match case.get(member) {
        Some(Value::Null) => Ok(None),
        Some(Value::Integer(integer)) => Ok(Some(integer.clone())),
        _ => Err(shaped(name, member)),
    }
}

fn texts(value: &Value, name: &str, member: &str) -> Result<Vec<String>, Error> {
    let Value::Array(items) = value else {
        return Err(shaped(name, member));
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => text
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| shaped(name, member)),
            _ => Err(shaped(name, member)),
        })
        .collect()
}

/// `case_of` builds the [`Case`] of one listed case from the members that carry the fields of
/// [`CaseFields`].
///
/// # Errors
///
/// `case_of` returns [`Error::Type`] for a member of another form than its field takes and
/// [`Error::Value`] with the refusal's text for fields that [`Case::try_from`] refuses.
pub(super) fn case_of(listed: &Value) -> Result<Case, Error> {
    let Value::Object(case) = listed else {
        return Err(Error::Type("a listed case is no object".to_owned()));
    };
    let name = text(case, "", "name")?;
    let mut fields = CaseFields::new(name.as_str());
    fields.command = match text(case, &name, "command")?.as_str() {
        "tlc" => Command::Tlc,
        "typecheck" => Command::Typecheck,
        "replay" => Command::Replay,
        "simulate" => Command::Simulate,
        _ => return Err(shaped(&name, "command")),
    };
    fields.expected = match text(case, &name, "expected")?.as_str() {
        "ok" => Expected::Ok,
        "violation" => Expected::Violation,
        _ => return Err(shaped(&name, "expected")),
    };
    match case.get("settings") {
        Some(Value::Object(settings)) => {
            for (key, value) in settings.iter() {
                let (Some(key), Value::String(value)) = (key.to_str(), value) else {
                    return Err(shaped(&name, "settings"));
                };
                let value = value.to_str().ok_or_else(|| shaped(&name, "settings"))?;
                fields.settings.insert(key.to_owned(), value.to_owned());
            }
        }
        _ => return Err(shaped(&name, "settings")),
    }
    fields.invariant = optional(case, &name, "invariant")?;
    fields.temporal = optional(case, &name, "temporal")?;
    fields.extra = text(case, &name, "extra")?;
    fields.lasso = match case.get("lasso") {
        Some(Value::Bool(lasso)) => *lasso,
        _ => return Err(shaped(&name, "lasso")),
    };
    fields.family = text(case, &name, "family")?;
    fields.recipe = texts(case.get("recipe").unwrap_or(&Value::Null), &name, "recipe")?;
    let Some(Value::Array(mutations)) = case.get("mutations") else {
        return Err(shaped(&name, "mutations"));
    };
    for mutation in mutations {
        match texts(mutation, &name, "mutations")?.as_slice() {
            [old, new] => fields.mutations.push((old.clone(), new.clone())),
            _ => return Err(shaped(&name, "mutations")),
        }
    }
    fields.step = optional(case, &name, "step")?;
    fields.trace = integer(case, &name, "trace")?;
    fields.depth = integer(case, &name, "depth")?.map(Depth::from);
    fields.after = integer(case, &name, "after")?;
    fields.deadline = integer(case, &name, "deadline")?;
    Case::try_from(fields).map_err(|refusal| Error::Value(refusal.to_string()))
}

/// `roster` lists the cases of the checkout at `top` once and returns them in the listing's order.
/// `roster` reads each case's fields from the listing; the judge reads a judged case's inputs from
/// its view.
///
/// # Errors
///
/// `roster` returns [`Error::Value`] with the runner's sentence for a listing the runner refuses,
/// [`Error::Os`] of kind `OutOfMemory` with that sentence for a listing whose read of a model
/// found no room, which says nothing of the runner's cases, [`Error::Os`] for a listing that
/// fails, and the errors of `case_of`.
pub fn roster(top: &Path) -> Result<Vec<Case>, Error> {
    let cases = listed_fields(top).map_err(|unlisted| match unlisted {
        Unlisted::Refused(sentence) => Error::Value(sentence),
        Unlisted::NoRoom(sentence) => {
            Error::Os(io::Error::new(io::ErrorKind::OutOfMemory, sentence))
        }
        Unlisted::Failed(reason) => Error::Os(io::Error::other(reason)),
    })?;
    cases.iter().map(case_of).collect()
}
