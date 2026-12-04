//! A lane's deadlines cover a basis when each deadline holds the factor `FACTORS` assigns to its name
//! and a positive whole number of minutes no shorter than its least bound,
//! `ceil((seconds * factor + added) / 60)`.
//!
//! The bound follows Python's rounding rules. Integer seconds give an exact numerator, and the quotient
//! is the double nearest the exact quotient; float seconds give three double operations. The ceiling of
//! the rounded quotient can fall one below the exact ceiling.

use crate::json::{Integer, Value};
use crate::python::{equal, int, repr, str_of};
use crate::text::{Text, text};

use super::fault::Fault;
use super::measurement::{Basis, Domain, Kinds, positive};

/// `FACTORS` maps each deadline name to the multiplier for its measured seconds.
pub const FACTORS: [(&str, u32); 3] = [("build", 4), ("handshake", 4), ("run", 10)];

/// `FRACTION_DIGITS` counts the decimal places retained in the quotient. Each midpoint between two
/// doubles of at least 1/60 is a multiple of 2⁻⁵⁹, which 59 decimal places write exactly, and a quotient
/// `n / 60` other than such a midpoint lies at least 1/(60 × 2⁵⁹) from it, so the quotient cut at 64
/// places rounds identically to the exact quotient.
const FRACTION_DIGITS: usize = 64;

fn factor(name: &str) -> u32 {
    FACTORS
        .iter()
        .find(|(deadline, _)| *deadline == name)
        .map(|(_, factor)| *factor)
        .expect("FACTORS holds a factor for each name of DEADLINES")
}

/// `unmeasured_seconds` returns the seconds to add after scaling the measured seconds: 0 for every
/// deadline but the guest lane's run, and for that run the sum, over the inventory entry's
/// `namespace_cases`, of each case's `deadline_seconds` plus the entry's `member_drain_seconds`.
/// Only the guest lane's `run` deadline calls `inventory`, which returns the `qemu` entry.
///
/// # Errors
///
/// `unmeasured_seconds` propagates `inventory` errors. It returns [`Fault::Shape`] if the entry is not
/// a record, `namespace_cases` is not a list, a case is not a record, or `deadline_seconds` or
/// `member_drain_seconds` is missing or has a non-integer value. It returns [`Fault::Unbounded`] if the
/// sum exceeds the digit capacity of [`Integer`], past which every least bound exceeds `f64::MAX`.
pub fn unmeasured_seconds(
    domain: Domain,
    name: &'static str,
    inventory: &mut impl FnMut() -> Result<Value, Fault>,
) -> Result<Integer, Fault> {
    if (domain, name) != (Domain::Qemu, "run") {
        return Ok(Integer::from(0_u64));
    }
    let entry = inventory()?;
    let Value::Object(qemu) = &entry else {
        return Err(Fault::shape(
            "the inventory's qemu entry",
            Some(&entry),
            "a record",
        ));
    };
    let drain = || match qemu.get("member_drain_seconds") {
        Some(Value::Integer(drain)) => Ok(drain),
        other => Err(Fault::shape(
            "the inventory's qemu entry.member_drain_seconds",
            other,
            "an integer",
        )),
    };
    let cases = match qemu.get("namespace_cases") {
        Some(Value::Array(cases)) => cases,
        other => {
            return Err(Fault::shape(
                "the inventory's qemu entry.namespace_cases",
                other,
                "a list",
            ));
        }
    };
    let mut members = Vec::with_capacity(2 * cases.len());
    for (at, case) in cases.iter().enumerate() {
        let member = format!("the inventory's qemu entry.namespace_cases[{at}]");
        let Value::Object(case) = case else {
            return Err(Fault::shape(member, Some(case), "a record"));
        };
        match case.get("deadline_seconds") {
            Some(Value::Integer(seconds)) => members.push(seconds),
            other => {
                return Err(Fault::shape(
                    format!("{member}.deadline_seconds"),
                    other,
                    "an integer",
                ));
            }
        }
        members.push(drain()?);
    }
    drain()?;
    Integer::sum(members).ok_or(Fault::Unbounded { name })
}

/// `deadline_gaps` reports one sentence per gap between `deadlines` and `basis`, in the order of the
/// domain's deadlines. For each name it reports a mismatch with `factor(name)` first, then a deadline
/// that is no positive integer of minutes, or else one below its least bound. A value that is no
/// record gives the one sentence `the deadlines are not a record`.
///
/// # Errors
///
/// `deadline_gaps` propagates faults from [`unmeasured_seconds`] and returns [`Fault::Unbounded`] when
/// `least` returns `None`; a fault replaces the gaps of the deadlines ahead of it.
pub fn deadline_gaps(
    basis: &Basis<'_>,
    deadlines: &Value,
    mut inventory: impl FnMut() -> Result<Value, Fault>,
) -> Result<Vec<Text>, Fault> {
    let Value::Object(deadlines) = deadlines else {
        return Ok(vec![Text::from("the deadlines are not a record")]);
    };
    let null = Value::Null;
    let mut gaps = Vec::new();
    for name in basis.domain().deadlines() {
        let factor = factor(name);
        let written = deadlines.get(&format!("{name}_factor")).unwrap_or(&null);
        let minutes = deadlines.get(&format!("{name}_minutes")).unwrap_or(&null);
        let seconds = basis.member(&format!("{name}_seconds"));
        if !equal(written, &Value::Integer(Integer::from(u64::from(factor)))) {
            gaps.push(text!(
                "the ",
                name,
                " factor ",
                repr(written),
                " is not the lane's factor ",
                factor.to_string()
            ));
        }
        let Value::Integer(bound) = minutes else {
            gaps.push(text!(
                "the ",
                name,
                " deadline ",
                str_of(minutes),
                "m is no positive bound"
            ));
            continue;
        };
        if !positive(minutes, Kinds::Integers) {
            gaps.push(text!(
                "the ",
                name,
                " deadline ",
                bound,
                "m is no positive bound"
            ));
            continue;
        }
        let added = unmeasured_seconds(basis.domain(), name, &mut inventory)?;
        let least = least(seconds, factor, &added).ok_or(Fault::Unbounded { name })?;
        if *bound < least {
            let members = if added == Integer::from(0_u64) {
                Text::new()
            } else {
                text!(" plus the namespace members' ", added, " s")
            };
            gaps.push(text!(
                "the ",
                name,
                " deadline ",
                bound,
                "m is below ",
                factor.to_string(),
                " times the measured ",
                str_of(seconds),
                " s",
                members,
                " (",
                least,
                "m)"
            ));
        }
    }
    Ok(gaps)
}

/// `least` returns the ceiling of the floating-point quotient `(seconds * factor + added) / 60`, or
/// `None` if an integer sum fails, `added` converts to infinity in the float branch, or the quotient
/// is infinite. `seconds` must be a positive integer or float below 2⁵³, as a basis holds.
fn least(seconds: &Value, factor: u32, added: &Integer) -> Option<Integer> {
    let quotient = match seconds {
        Value::Integer(seconds) => {
            let product = Integer::sum(std::iter::repeat_n(seconds, factor as usize))?;
            nearest_quotient(&Integer::sum([&product, added])?, 60)
        }
        Value::Float(seconds) => {
            let added: f64 = added
                .to_string()
                .parse()
                .expect("an integer's digits parse as a double");
            if added.is_infinite() {
                return None;
            }
            (seconds * f64::from(factor) + added) / 60.0
        }
        _ => panic!("a figure of a basis is an integer or a float"),
    };
    if quotient.is_infinite() {
        return None;
    }
    Some(int(&Value::Float(quotient.ceil())).expect("a finite double truncates to an integer"))
}

/// `nearest_quotient` rounds `numerator / divisor` to the nearest `f64`, breaking ties to even. A
/// magnitude just above `f64::MAX` can still round to `f64::MAX`. The long division writes the
/// quotient's whole digits and [`FRACTION_DIGITS`] digits behind the point, and the float parser rounds
/// that decimal once.
fn nearest_quotient(numerator: &Integer, divisor: u32) -> f64 {
    let written = numerator.to_string();
    let (sign, digits) = match written.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", written.as_str()),
    };
    let mut quotient = String::with_capacity(sign.len() + digits.len() + FRACTION_DIGITS + 1);
    quotient.push_str(sign);
    let mut remainder = 0_u32;
    let mut step = |digit: u32, quotient: &mut String| {
        let partial = remainder * 10 + digit;
        quotient
            .push(char::from_digit(partial / divisor, 10).expect("a partial quotient is a digit"));
        remainder = partial % divisor;
    };
    for digit in digits.chars() {
        step(
            digit
                .to_digit(10)
                .expect("an integer writes decimal digits"),
            &mut quotient,
        );
    }
    quotient.push('.');
    for _ in 0..FRACTION_DIGITS {
        step(0, &mut quotient);
    }
    quotient
        .parse()
        .expect("a decimal quotient parses as a double")
}
