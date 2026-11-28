//! The shape of a GenMC case name. A lane run names a directory of the kernel package and its evidence
//! files after each case, so a name is one plain file-name component: [`is_case_name`] admits a
//! lowercase ASCII letter followed by lowercase ASCII letters, digits, `_` and `-`, which leaves out the
//! empty name, `.`, `..`, a `/`, a NUL byte and a leading `-`.
//!
//! The shape holds a name to one component. It says nothing of the directory the component is joined
//! to, which its caller vouches for.

use crate::json::{Text, Value};
use crate::python::iterated;

/// Whether `name` has the shape of a case name.
pub fn is_case_name(name: &Text) -> bool {
    let mut codes = name.code_points();
    let lower = |code: u32| (u32::from(b'a')..=u32::from(b'z')).contains(&code);
    let digit = |code: u32| (u32::from(b'0')..=u32::from(b'9')).contains(&code);
    codes.next().is_some_and(lower)
        && codes.all(|code| {
            lower(code) || digit(code) || code == u32::from(b'_') || code == u32::from(b'-')
        })
}

/// The sentence that refuses `name`, which `holder` names as the place that holds it.
pub fn name_refusal(holder: &str, name: &Text) -> String {
    format!(
        "{holder} names the case {}, and a case name is a lowercase ASCII letter followed by lowercase \
         ASCII letters, digits, _ or -",
        name.repr()
    )
}

/// Holds each case name of the GenMC declaration `declared` to [`is_case_name`]: each key of its `cases`
/// object and, for each profile of its `profiles` object, each text among the members a Python iteration
/// gives, an array's elements, an object's keys or a text's code points. A member of another shape is
/// left to the rule that reads it.
///
/// # Errors
///
/// The sentence of [`name_refusal`] for the first name of another shape, the cases before the profiles.
pub fn check_names(declared: &Value) -> Result<(), String> {
    let Value::Object(declared) = declared else {
        return Ok(());
    };
    if let Some(Value::Object(cases)) = declared.get("cases") {
        for (name, _) in cases.iter() {
            if !is_case_name(name) {
                return Err(name_refusal("the GenMC declaration", name));
            }
        }
    }
    if let Some(Value::Object(profiles)) = declared.get("profiles") {
        for (profile, listed) in profiles.iter() {
            for member in iterated(listed).unwrap_or_default().iter() {
                if let Value::String(name) = member
                    && !is_case_name(name)
                {
                    let holder = format!("the GenMC declaration's profile {}", profile.repr());
                    return Err(name_refusal(&holder, name));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
