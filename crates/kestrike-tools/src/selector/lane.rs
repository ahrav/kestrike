//! `selection_of` and `members_of` read a lane or a row, and `unbuilt` a target's witnesses, that the
//! inventory's schema check has passed; each returns [`Error::Fault`] for a member of another shape.

use super::Error;
use crate::json::Value;
use crate::text::{Text, text};

/// `selection_of` returns the exact IDs the lane `declared` runs: the `tests` of each of its `rows`, in
/// the rows' order.
///
/// # Errors
///
/// [`Error::Fault`] for `rows` or a row's `tests` other than a list, and for a test other than a string.
pub fn selection_of(declared: &Value) -> Result<Vec<Text>, Error> {
    let mut tests = Vec::new();
    for row in list(declared, "rows")? {
        for test in list(row, "tests")? {
            tests.push(string(test, "tests")?.clone());
        }
    }
    Ok(tests)
}

/// `members_of` returns the names `row`'s member lines must name: each of its `members` followed by
/// ` seed N` for each `N` below its `seeds` where the row declares `seeds`, member by member, and the
/// `members` alone otherwise.
///
/// # Errors
///
/// [`Error::Fault`] for `members` other than a list of strings and for `seeds` other than a count that
/// fits in a `u64`.
pub fn members_of(row: &Value) -> Result<Vec<Text>, Error> {
    let members = list(row, "members")?
        .iter()
        .map(|member| string(member, "members").cloned())
        .collect::<Result<Vec<_>, _>>()?;
    let Some(seeds) = member(row, "seeds") else {
        return Ok(members);
    };
    let Value::Integer(seeds) = seeds else {
        return Err(Error::Fault(Text::from("a row's seeds are no integer")));
    };
    let seeds: u64 = seeds
        .to_string()
        .parse()
        .map_err(|_| Error::Fault(text!("a row's seeds ", seeds, " are no count")))?;
    let mut named = Vec::new();
    for name in &members {
        for seed in 0..seeds {
            named.push(text!(name, " seed ", seed.to_string()));
        }
    }
    Ok(named)
}

/// `unbuilt` returns the name prefixes, each module of `witnesses`' `unbuilt` list for `arch` followed by
/// `::`, of the modules a build for `arch` does not compile; with no `arch`, or no list for it, none.
///
/// # Errors
///
/// [`Error::Fault`] for `unbuilt` other than an object, or its list for `arch` other than a list of
/// strings.
pub fn unbuilt(witnesses: &Value, arch: Option<&str>) -> Result<Vec<Text>, Error> {
    let Some(arch) = arch else {
        return Ok(Vec::new());
    };
    let modules = match member(witnesses, "unbuilt") {
        None => return Ok(Vec::new()),
        Some(Value::Object(by_arch)) => match by_arch.get(arch) {
            None => return Ok(Vec::new()),
            Some(Value::Array(modules)) => modules,
            Some(_) => {
                return Err(Error::Fault(text!(
                    "the unbuilt modules of ",
                    arch,
                    " are no list"
                )));
            }
        },
        Some(_) => {
            return Err(Error::Fault(Text::from(
                "a target's unbuilt modules are no object",
            )));
        }
    };
    modules
        .iter()
        .map(|module| Ok(text!(string(module, "unbuilt")?, "::")))
        .collect()
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
}

fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], Error> {
    match member(value, key) {
        Some(Value::Array(items)) => Ok(items),
        _ => Err(Error::Fault(text!("a lane's ", key, " are no list"))),
    }
}

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a Text, Error> {
    match value {
        Value::String(name) => Ok(name),
        _ => Err(Error::Fault(text!("an item of ", key, " is no string"))),
    }
}
