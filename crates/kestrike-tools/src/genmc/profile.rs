//! A profile names the cases a GenMC run judges. Every profile judges the `pr` cases, and a profile
//! other than `pr` adds its own.

use super::refusal::{Error, contains, listed, member, tool_failure};
use crate::json::Value;
use crate::python::{repr, same, sorted};

/// `profile_cases` returns the members of `profiles.pr` and of `profiles[profile]`, each once by
/// [`same`], in the order [`sorted`] gives them. `profile` is the text a run names, `null` for no
/// profile, or an empty array for a profile given as `--profile=--`. `listed` reads each member list:
/// an array's elements, an object's keys or a text's code points.
///
/// # Errors
///
/// `profile_cases` returns the tool failure `profile <repr> is not declared` where `contains` finds no
/// `profile` in `profiles`; [`Error::Key`] where `member` finds no `profiles` or no `pr`; and
/// [`Error::Type`] from `member`, `contains` and `listed`, for an array or an object among the members,
/// and for two members `sorted` cannot order.
pub fn profile_cases(expected: &Value, profile: &Value) -> Result<Vec<Value>, Error> {
    let profiles = member(expected, "profiles")?;
    if !contains(profiles, profile, "a profile", "the profiles")? {
        return Err(tool_failure(format!(
            "profile {} is not declared",
            repr(profile)
        )));
    }
    let pr = listed(member(profiles, "pr")?, "the pr profile")?;
    let named = match (profiles, profile) {
        (Value::Object(declared), Value::String(profile)) => declared.get_text(profile),
        _ => None,
    }
    .ok_or_else(|| Error::Key(repr(profile)))?;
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
    Ok(union.into_iter().cloned().collect())
}
