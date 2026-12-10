//! A judge reads each number it compares a count with from a ledger row, and refuses a row whose load
//! names a parameter that a sweep ignores.

use crate::json::{Integer, Object, Text};
use crate::text::{strip_str, try_join_str, try_text};

use super::values::{
    Count, held, member, object, string, try_named, try_natural, try_shown, whole,
};
use super::{INVALID, Verdict};

pub const COUNT_PREFIX: &str = "count_";
/// `LOAD_KEYS` lists the scenario's timing, scaling, profile-selection and worker parameters in code
/// point order.
pub const LOAD_KEYS: [&str; 5] = ["batch_s", "for_s", "multiple", "reference", "workers"];

pub fn is_name(text: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    text.split('-')
        .all(|group| !group.is_empty() && group.bytes().all(plain))
}

pub fn is_count_key(text: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
    !text.is_empty() && text.bytes().all(plain)
}

pub fn is_decimal(text: &str) -> bool {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    text == "0" || (digits && !text.starts_with('0'))
}

pub fn is_digest(text: &Text) -> bool {
    let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    text.to_str()
        .is_some_and(|text| text.len() == 64 && text.bytes().all(hex))
}

/// `minimum` reads `row.<group>.<key>`. Every run meets a floor of 0, so the least floor is 1.
///
/// # Errors
///
/// `minimum` accepts integers of at least 1. For any other value, it returns an `INVALID` verdict
/// quoting the value.
pub fn minimum(row: &Object, group: &str, key: &str) -> Result<Count, Verdict> {
    minimum_under(row, group, &try_text!(key)?)
}

/// `minimum_under` is [`minimum`] for a key of any code points.
///
/// # Errors
///
/// As [`minimum`].
pub fn minimum_under(row: &Object, group: &str, key: &Text) -> Result<Count, Verdict> {
    let value = object(held(row, group)).and_then(|group| group.get_text(key));
    let value = value.unwrap_or(&crate::json::Value::Null);
    if let Some(floor) = try_natural(value)?.filter(|floor| *floor >= 1) {
        return Ok(floor);
    }
    let (id, value) = (try_named(held(row, "id"))?, try_shown(value)?);
    let rule = ": a minimum is an integer of at least 1";
    Err(Verdict::new(
        INVALID,
        try_text!(id, ": ", group, ".", key, " is ", value, rule)?,
    ))
}

/// A weighted row names a profile more than once, and `scenario_profiles` keeps every name of
/// `load.reference` up to its first `;`.
///
/// # Errors
///
/// `scenario_profiles` returns `INVALID` if `load.reference` is not a string or any name fails
/// [`is_name`].
pub fn scenario_profiles(scenario: &Object) -> Result<Vec<String>, Verdict> {
    let listed = string(member(held(scenario, "load"), "reference")).and_then(|reference| {
        let bytes = reference.as_bytes().split(|&byte| byte == b';').next()?;
        std::str::from_utf8(bytes).ok()
    });
    if let Some(listed) = listed {
        let names = listed.split(',').map(strip_str);
        if names.clone().all(is_name) {
            let mut profiles = Vec::new();
            for name in names {
                push_name(&mut profiles, name)?;
            }
            return Ok(profiles);
        }
    }
    let id = try_named(held(scenario, "id"))?;
    let rule = ": load.reference names no profile set before its first `;`";
    Err(Verdict::new(INVALID, try_text!(id, rule)?))
}

pub(super) fn push_name(names: &mut Vec<String>, name: &str) -> Result<(), Verdict> {
    let mut copy = String::new();
    names.try_reserve(1)?;
    copy.try_reserve_exact(name.len())?;
    copy.push_str(name);
    names.push(copy);
    Ok(())
}

pub fn distinct(profiles: &[String]) -> Vec<String> {
    let Ok(names) = distinct_with(profiles, |names, name| {
        names.push(name.to_owned());
        Ok::<(), std::convert::Infallible>(())
    });
    names
}

pub fn try_distinct(profiles: &[String]) -> Result<Vec<String>, Verdict> {
    distinct_with(profiles, push_name)
}

fn distinct_with<E>(
    profiles: &[String],
    mut append: impl FnMut(&mut Vec<String>, &str) -> Result<(), E>,
) -> Result<Vec<String>, E> {
    let mut kept = Vec::new();
    for profile in profiles {
        if !kept.contains(profile) {
            append(&mut kept, profile)?;
        }
    }
    Ok(kept)
}

/// `scenario_counts` maps each load parameter `count_<key>` to its value under `<key>`, in the row's
/// order.
///
/// # Errors
///
/// `scenario_counts` returns `INVALID` if `load` is not an object or if a parameter outside
/// [`LOAD_KEYS`] fails any requirement for a count: a `count_` prefix, a suffix satisfying
/// [`is_count_key`], and a nonnegative integer value.
pub fn scenario_counts(scenario: &Object) -> Result<Object, Verdict> {
    let id = || try_named(held(scenario, "id"));
    let Some(load) = object(held(scenario, "load")) else {
        return Err(Verdict::new(
            INVALID,
            try_text!(id()?, ": load is no object")?,
        ));
    };
    let mut counts = Object::new();
    for (name, value) in load.iter() {
        if LOAD_KEYS.iter().any(|key| *name == *key) {
            continue;
        }
        let key = name
            .to_str()
            .and_then(|name| name.strip_prefix(COUNT_PREFIX))
            .filter(|key| is_count_key(key));
        let amount = whole(value).filter(|&amount| *amount >= Integer::from(0u64));
        let (Some(key), Some(_)) = (key, amount) else {
            let (value, keys) = (try_shown(value)?, try_join_str(", ", LOAD_KEYS)?);
            let rule = " or count_<key> with a whole number of at least 0";
            let detail = try_text!(
                id()?,
                ": load.",
                name,
                " is ",
                value,
                "; a load parameter is one of ",
                keys,
                rule
            )?;
            return Err(Verdict::new(INVALID, detail));
        };
        counts.try_insert(try_text!(key)?, value.try_clone()?)?;
    }
    Ok(counts)
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
