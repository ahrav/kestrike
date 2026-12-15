//! A profile names the cases a GenMC run judges. Every profile judges the `pr` cases, and a profile
//! other than `pr` adds its own.

use super::refusal::{Error, contains, listed, member, tool_failure, unordered};
use crate::json::Value;
use crate::python::{repr, same, sorted};

/// `profile_cases` returns the members of `profiles.pr` and of `profiles[profile]`, each once by
/// [`same`], in the order [`sorted`] gives them. `profile` is the text a run names, `null` for no
/// profile, or an empty array for a profile given as `--profile=--`. `listed` reads each member list:
/// an array's elements, an object's keys or a text's code points. `profile_cases` rejects an
/// unhashable `pr` member before looking up `profiles[profile]`.
///
/// [`sorted`] receives the distinct members in first-occurrence order, `pr` first. For members that
/// hold `NaN`, which compares unequal to every number, its order can differ from the one Python's
/// `sorted` gives for a set's iteration order.
///
/// # Errors
///
/// `profile_cases` returns the tool failure `profile <repr> is not declared` where `contains` finds no
/// `profile` in `profiles`; [`Error::Key`] where `member` finds no `profiles` or no `pr`; and
/// [`Error::Type`] from `member`, `contains` and `listed`, for an array or an object among the members,
/// and for two members `sorted` cannot order.
pub fn profile_cases(expected: &Value, profile: &Value) -> Result<Vec<Value>, Error> {
    let profiles = member(expected, "profiles")?;
    if !contains(profiles, "the profiles", profile, "a profile")? {
        return Err(tool_failure(format!(
            "profile {} is not declared",
            repr(profile)
        )));
    }
    let pr = listed(member(profiles, "pr")?, "the pr profile")?;
    hashable(&pr)?;
    let named = match (profiles, profile) {
        (Value::Object(declared), Value::String(profile)) => declared.get_text(profile),
        _ => None,
    }
    .ok_or_else(|| Error::Key(repr(profile)))?;
    let named = listed(named, "the profile")?;
    hashable(&named)?;
    let mut union: Vec<&Value> = Vec::new();
    for name in pr.iter().chain(named.iter()) {
        if !union.iter().any(|kept| same(kept, name)) {
            union.push(name);
        }
    }
    let union = sorted(union).map_err(|pair| unordered("the cases", &pair))?;
    Ok(union.into_iter().cloned().collect())
}

fn hashable(names: &[Value]) -> Result<(), Error> {
    match names
        .iter()
        .find(|name| matches!(name, Value::Array(_) | Value::Object(_)))
    {
        Some(name) => Err(Error::Type(format!(
            "the case {} is unhashable",
            repr(name)
        ))),
        None => Ok(()),
    }
}
