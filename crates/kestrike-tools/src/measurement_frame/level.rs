//! `level` gives the per-tail level of a family of tests, and `wilson` the Wilson score interval of
//! an exceedance count.

use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::normal::inv_cdf;
use crate::python::{repr, repr_float, type_name};
use crate::text::text;

/// `level` returns the policy's `family` member count `m`, the per-tail level
/// `familywise_alpha.value / (2 m)` of the statistics record, and `z`, the negated [`inv_cdf`] of
/// that level.
///
/// `level` requires a nonempty `family` list and a float `value` that yields a per-tail level strictly
/// between 0.0 and 1.0, and returns a fault when either requirement fails. The fault message reports
/// numbers, booleans and null by value and all other values by kind.
pub fn level(statistics: &Value, policy: &Value) -> Result<(usize, f64, f64), Refusal> {
    let family = match member(record(policy, "policy")?, "policy", "family")? {
        Value::Array(family) if family.is_empty() => {
            return Err(Refusal::fault(text!("the policy family is an empty list")));
        }
        Value::Array(family) => family,
        other => {
            return Err(Refusal::fault(text!(
                "the policy family is no list: ",
                found(other)
            )));
        }
    };
    let value = familywise_alpha(statistics)?;
    let m = family.len();
    let tail = value / (2 * m) as f64;
    let Some(quantile) = inv_cdf(tail) else {
        return Err(Refusal::fault(text!(
            "the per-tail level ",
            repr_float(tail),
            " of the statistics familywise_alpha value ",
            repr_float(value),
            " over ",
            m,
            " family members has no normal quantile"
        )));
    };
    Ok((m, tail, -quantile))
}

/// The float `familywise_alpha.value` of the statistics record; a fault where the record, the member or
/// its `value` is missing or of another type, in the words [`level`] gives.
pub(super) fn familywise_alpha(statistics: &Value) -> Result<f64, Refusal> {
    let statistics = record(statistics, "statistics")?;
    let alpha = match member(statistics, "statistics", "familywise_alpha")? {
        Value::Object(alpha) => alpha,
        other => {
            return Err(Refusal::fault(text!(
                "the statistics familywise_alpha is no object: ",
                found(other)
            )));
        }
    };
    match member(alpha, "statistics familywise_alpha", "value")? {
        Value::Float(value) => Ok(*value),
        other => Err(Refusal::fault(text!(
            "the statistics familywise_alpha value is no float: ",
            found(other)
        ))),
    }
}

/// `wilson` returns the Wilson score interval of `k` exceedances in `n` requests at the normal
/// quantile `z`.
///
/// `wilson` returns a fault if `n == 0`, `k > n`, or `k * (n - k) >= 2^53`; below 2^53 the product
/// is exact as a double.
///
/// `low` is 0.0 where `center - half` is NaN or at most 0.0, and `high` is 1.0 where `center + half`
/// is NaN or at least 1.0. Each clamp acts on one side, so a negative `z` can give a `low` above 1.0
/// or a `high` below 0.0.
pub fn wilson(k: u64, n: u64, z: f64) -> Result<(f64, f64), Refusal> {
    let interval = || {
        text!(
            "the Wilson interval of ",
            k.to_string(),
            " in ",
            n.to_string()
        )
    };
    if n == 0 {
        return Err(Refusal::fault(text!(interval(), " requests has no value")));
    }
    if k > n {
        return Err(Refusal::fault(text!(
            interval(),
            " requests counts more exceedances than requests"
        )));
    }
    let product = u128::from(k) * u128::from(n - k);
    if product >= 1 << 53 {
        return Err(Refusal::fault(text!(
            interval(),
            " requests has a product k (n - k) of 2^53 or more"
        )));
    }
    let (k, n, product) = (k as f64, n as f64, product as f64);
    let center = (k + z * z / 2.0) / (n + z * z);
    let half = z * (product / n + z * z / 4.0).sqrt() / (n + z * z);
    let low = center - half;
    let high = center + half;
    Ok((
        if low > 0.0 { low } else { 0.0 },
        if high < 1.0 { high } else { 1.0 },
    ))
}

fn record<'a>(value: &'a Value, name: &str) -> Result<&'a Object, Refusal> {
    match value {
        Value::Object(record) => Ok(record),
        other => Err(Refusal::fault(text!(
            "the ",
            name,
            " is no object: ",
            found(other)
        ))),
    }
}

fn member<'a>(record: &'a Object, of: &str, key: &str) -> Result<&'a Value, Refusal> {
    record
        .get(key)
        .ok_or_else(|| Refusal::fault(text!("the ", of, " lacks ", key)))
}

fn found(value: &Value) -> String {
    match value {
        Value::String(_) | Value::Array(_) | Value::Object(_) => type_name(value).to_owned(),
        scalar => repr(scalar),
    }
}

#[cfg(test)]
#[path = "level_tests.rs"]
mod tests;
