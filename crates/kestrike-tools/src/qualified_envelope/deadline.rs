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

const SECONDS_PER_MINUTE: u32 = 60;

/// The caller selects `name` from the deadline kinds in `FACTORS`.
pub(super) fn factor(name: &str) -> u32 {
    FACTORS
        .iter()
        .find(|(deadline, _)| *deadline == name)
        .map(|(_, factor)| *factor)
        .expect("each deadline and step kind names a factor")
}

/// `unmeasured_seconds` returns the seconds to add after scaling the measured seconds: 0 for every
/// deadline but the guest lane's run, and for that run the sum, over the inventory entry's
/// `namespace_cases`, of each case's `deadline_seconds` plus the entry's `member_drain_seconds`.
/// Only the guest lane's `run` deadline calls `inventory`, which returns the `qemu` entry. The guest
/// lane's run starts each namespace member behind the checks whose seconds the measurement holds, and
/// the inventory declares each member's budget as a deadline and a drain allowance, so the caller adds
/// these seconds to the scaled seconds unscaled. A negative member adds with its sign and lowers the
/// sum.
///
/// # Errors
///
/// `unmeasured_seconds` returns the error of `inventory` as [`Fault::Inventory`]. It returns
/// [`Fault::Shape`] if the entry is not a record, `namespace_cases` is not a list, a case is not a
/// record, or `deadline_seconds` or `member_drain_seconds` is missing or has a non-integer value. It
/// checks the cases in order, each case's record and `deadline_seconds` ahead of
/// `member_drain_seconds`, and checks `member_drain_seconds` alone for an empty list. It returns
/// [`Fault::Unbounded`] if the sum exceeds the digit capacity of [`Integer`], where the magnitude of
/// every least bound exceeds `f64::MAX`.
pub fn unmeasured_seconds(
    domain: Domain,
    name: &'static str,
    mut inventory: impl FnMut() -> Result<Value, Text>,
) -> Result<Integer, Fault> {
    if (domain, name) != (Domain::Qemu, "run") {
        return Ok(Integer::from(0_u64));
    }
    let entry = inventory().map_err(Fault::Inventory)?;
    let Value::Object(qemu) = &entry else {
        return Err(Fault::shape(
            "the inventory's qemu entry",
            Some(&entry),
            "a record",
        ));
    };
    let written = qemu.get("member_drain_seconds");
    let drain = || match written {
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
    let mut members = Vec::new();
    for (at, case) in cases.iter().enumerate() {
        let member =
            |suffix: &str| format!("the inventory's qemu entry.namespace_cases[{at}]{suffix}");
        let Value::Object(case) = case else {
            return Err(Fault::shape(member(""), Some(case), "a record"));
        };
        match case.get("deadline_seconds") {
            Some(Value::Integer(seconds)) => members.push(seconds),
            other => {
                return Err(Fault::shape(
                    member(".deadline_seconds"),
                    other,
                    "an integer",
                ));
            }
        }
        members.push(drain()?);
    }
    if cases.is_empty() {
        drain()?;
    }
    exact_sum(members).ok_or(Fault::Unbounded { name })
}

/// `exact_sum` returns the sum of `members`, or `None` if the sum itself exceeds the digit capacity of
/// [`Integer`]. While both partitions contain members, a negative total takes a nonnegative member
/// and a nonnegative total takes a negative member. The largest member magnitude bounds the total's
/// magnitude; the remaining nonzero members share one sign and move the total monotonically to the sum.
fn exact_sum(members: Vec<&Integer>) -> Option<Integer> {
    let zero = Integer::from(0_u64);
    let (mut negative, mut rest): (Vec<&Integer>, Vec<&Integer>) =
        members.into_iter().partition(|member| **member < zero);
    let mut total = zero.clone();
    while !negative.is_empty() && !rest.is_empty() {
        let side = if total < zero {
            &mut rest
        } else {
            &mut negative
        };
        let member = side.pop().expect("the loop holds a member of each sign");
        total = Integer::sum([&total, member])
            .expect("a partial sum is no larger in magnitude than the largest member");
    }
    Integer::sum(std::iter::once(&total).chain(negative).chain(rest))
}

/// `deadline_gaps` reports one sentence per gap between `deadlines` and `basis`, in the order of the
/// domain's deadlines. For each name it reports a factor other than the one [`FACTORS`] holds first,
/// then a deadline that is no positive integer of minutes, or else one below its least bound. A value
/// that is no record gives the one sentence `the deadlines are not a record`.
///
/// `inventory` returns the inventory's `qemu` entry, or the caller's reason for having none.
/// `deadline_gaps` calls `inventory` at most once, when the basis domain is `qemu` and the
/// `run_minutes` field in `deadlines` is a positive integer.
///
/// # Errors
///
/// `deadline_gaps` returns the faults of [`unmeasured_seconds`], the caller's reason among them as
/// [`Fault::Inventory`], and [`Fault::Unbounded`] when the computation of a least bound overflows a
/// double; a fault replaces the gaps of the deadlines ahead of it.
pub fn deadline_gaps(
    basis: &Basis<'_>,
    deadlines: &Value,
    mut inventory: impl FnMut() -> Result<Value, Text>,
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
        let bound = match minutes {
            Value::Integer(bound) if positive(minutes, Kinds::Integers) => bound,
            _ => {
                gaps.push(text!(
                    "the ",
                    name,
                    " deadline ",
                    str_of(minutes),
                    "m is no positive bound"
                ));
                continue;
            }
        };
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
/// `None` if the exact numerator exceeds the digit capacity of [`Integer`] or the quotient is infinite,
/// as it is where `added` converts to an infinity in the float branch. `seconds` must be a positive
/// integer or float below 2⁵³.
pub(super) fn least(seconds: &Value, factor: u32, added: &Integer) -> Option<Integer> {
    let quotient = match seconds {
        Value::Integer(seconds) => {
            let product = Integer::sum(std::iter::repeat_n(seconds, factor as usize))
                .expect("seconds below 2^53 times a factor of at most 10 fit an Integer");
            nearest_minutes(&Integer::sum([&product, added])?)
        }
        Value::Float(seconds) => {
            let added: f64 = added
                .to_string()
                .parse()
                .expect("an integer's digits parse as a double");
            (seconds * f64::from(factor) + added) / f64::from(SECONDS_PER_MINUTE)
        }
        _ => panic!("seconds must be an integer or a float"),
    };
    if quotient.is_infinite() {
        return None;
    }
    Some(int(&Value::Float(quotient.ceil())).expect("a finite double truncates to an integer"))
}

/// `nearest_minutes` rounds `numerator / 60` to the nearest `f64`, breaking ties to even. A
/// magnitude just above `f64::MAX` can still round to `f64::MAX`. The long division writes the
/// quotient's whole digits and [`FRACTION_DIGITS`] digits behind the point, and the float parser rounds
/// that decimal once.
pub(super) fn nearest_minutes(numerator: &Integer) -> f64 {
    let written = numerator.to_string();
    let (sign, digits) = match written.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", written.as_str()),
    };
    let mut quotient = String::with_capacity(sign.len() + digits.len() + FRACTION_DIGITS + 1);
    quotient.push_str(sign);
    let mut remainder = 0_u32;
    let whole = digits.chars().map(|digit| {
        digit
            .to_digit(10)
            .expect("an integer writes decimal digits")
    });
    for (at, digit) in whole
        .chain(std::iter::repeat_n(0, FRACTION_DIGITS))
        .enumerate()
    {
        if at == digits.len() {
            quotient.push('.');
        }
        let partial = remainder * 10 + digit;
        quotient.push(
            char::from_digit(partial / SECONDS_PER_MINUTE, 10)
                .expect("a partial quotient is a digit"),
        );
        remainder = partial % SECONDS_PER_MINUTE;
    }
    quotient
        .parse()
        .expect("a decimal quotient parses as a double")
}
