//! A profile names the cases a GenMC run judges. Every profile judges the `pr` cases, and a profile
//! other than `pr` adds its own.

use super::refusal::{Error, listed, member, text, tool_failure};
use crate::json::Value;
use crate::python::{equal, repr, same, sorted};
use crate::text::Text;

/// `profile_cases` returns the members of `profiles.pr` and of `profiles.<profile>`, each once, in the
/// order [`sorted`] gives them. A `profile` of `None` matches `null` in an array `profiles` and no key
/// of an object. `listed` reads each member list: an array's elements, an object's keys or a text's
/// code points.
///
/// # Errors
///
/// `profile_cases` returns the tool failure `profile <repr> is not declared`, with `None` for no
/// profile, where `holds` returns false; [`Error::Key`] where `member` finds no `profiles` or no `pr`;
/// and [`Error::Type`] from `member`, `holds` and `listed`, for an array or an object among the
/// members, for two members `sorted` cannot order, and for a member that is no text.
pub fn profile_cases(expected: &Value, profile: Option<&Text>) -> Result<Vec<Text>, Error> {
    let profiles = member(expected, "profiles")?;
    if !holds(profiles, profile)? {
        let quoted = profile.map_or_else(|| "None".to_owned(), Text::repr);
        return Err(tool_failure(format!("profile {quoted} is not declared")));
    }
    let pr = listed(member(profiles, "pr")?, "the pr profile")?;
    let named = match (profiles, profile) {
        (Value::Object(declared), Some(profile)) => declared.get_text(profile),
        _ => None,
    }
    .ok_or_else(|| Error::Type("profiles holds no member for the profile".to_owned()))?;
    let named = listed(named, "the profile")?;
    let mut union: Vec<&Value> = Vec::new();
    for name in pr.iter().chain(named.iter()) {
        if matches!(name, Value::Array(_) | Value::Object(_)) {
            return Err(Error::Type(format!(
                "the case {} is unhashable",
                repr(name)
            )));
        }
        if !union.iter().any(|kept| same(kept, name)) {
            union.push(name);
        }
    }
    let union = sorted(union).map_err(|unordered| {
        Error::Type(format!(
            "the cases cannot be sorted: {} and {} have no order",
            repr(unordered.later),
            repr(unordered.earlier)
        ))
    })?;
    union
        .into_iter()
        .map(|name| text(name, "a case name").cloned())
        .collect()
}

/// `holds` evaluates Python's `profile in profiles`, treating `None` as `null`.
///
/// # Errors
///
/// `holds` returns [`Error::Type`] for `None` in a text and for a number, a boolean or `null`.
fn holds(profiles: &Value, profile: Option<&Text>) -> Result<bool, Error> {
    let item = profile.map_or(Value::Null, |profile| Value::String(profile.clone()));
    match (profiles, profile) {
        (Value::Object(declared), Some(profile)) => Ok(declared.get_text(profile).is_some()),
        (Value::Object(_), None) => Ok(false),
        (Value::Array(elements), _) => Ok(elements.iter().any(|element| equal(element, &item))),
        (Value::String(text), Some(profile)) => Ok(text.contains(profile)),
        (Value::String(_), None) => Err(Error::Type(
            "'in <string>' requires string as left operand, not NoneType".to_owned(),
        )),
        _ => Err(Error::Type(
            "profiles is a value that holds no members".to_owned(),
        )),
    }
}
