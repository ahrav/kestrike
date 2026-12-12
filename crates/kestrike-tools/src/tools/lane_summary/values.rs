//! The Python operations the step summary applies to the JSON values it reads: a value's text
//! in a formatted line, membership, an integer index, the items of an object in key order, and
//! sums, sign changes, comparisons and fixed-point formats of numbers. Each refuses the operand
//! Python raises on.

use std::cmp::Ordering;

use crate::genmc::input::contains;
use crate::json::{Integer, Object, Value};
use crate::python::{less, repr_float, str_3_9, type_name};
use crate::text::Text;
use crate::tools::json_field::document::{Stop, object};

/// The text an f-string writes for a member: the value as `str` gives it, or `None` for an
/// absent one.
pub(super) fn shown(value: Option<&Value>) -> Text {
    value.map_or_else(|| Text::from("None"), str_3_9)
}

/// Python's `key in container`.
///
/// # Errors
///
/// `holds` refuses a container that is a number, a boolean or null.
pub(super) fn holds(container: &Value, key: &str) -> Result<bool, Stop> {
    let key = Value::String(Text::from(key));
    contains(container, "the value", &key, "the key")
        .map_err(|error| Stop::refused(error.to_string()))
}

/// Python's `value[index]` for an integer index at or above zero: a list's item or a string's
/// character.
///
/// # Errors
///
/// `item` refuses an index past the end, and a value that is neither a list nor a string.
pub(super) fn item(value: &Value, index: usize) -> Result<Value, Stop> {
    let past = || Stop::refused(format!("no item {index}"));
    match value {
        Value::Array(items) => items.get(index).cloned().ok_or_else(past),
        Value::String(text) => {
            let code = text.code_points().nth(index).ok_or_else(past)?;
            let one = Text::from_code_points([code]).expect("a code point of a text");
            Ok(Value::String(one))
        }
        other => Err(Stop::refused(format!(
            "the item {index} of a {}",
            type_name(other)
        ))),
    }
}

/// Python's `sorted(value.items())`: the members of an object in the order of their keys' code
/// points.
///
/// # Errors
///
/// `sorted_items` refuses a value that is no object.
pub(super) fn sorted_items<'v>(value: &'v Value, of: &str) -> Result<Vec<&'v (Text, Value)>, Stop> {
    let mut items: Vec<&(Text, Value)> = members_of(value, of)?.iter().collect();
    items.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(items)
}

/// The object whose `items` or `values` the caller reads; `of` names it in a refusal.
///
/// # Errors
///
/// `members_of` refuses a value that is no object.
pub(super) fn members_of<'v>(value: &'v Value, of: &str) -> Result<&'v Object, Stop> {
    object(value, &format!("the members of {of}"))
}

/// A number as Python's arithmetic holds it: an integer of any size, with `false` as 0 and
/// `true` as 1, or a float.
#[derive(Clone, Debug)]
pub(super) enum Number {
    Whole(Integer),
    Real(f64),
}

impl Number {
    /// The number `value` is; `what` names the value in a refusal.
    ///
    /// # Errors
    ///
    /// `of` refuses a value that is no integer, float or boolean.
    pub(super) fn of(value: &Value, what: &str) -> Result<Self, Stop> {
        match value {
            Value::Integer(integer) => Ok(Self::Whole(integer.clone())),
            Value::Bool(flag) => Ok(Self::Whole(Integer::from(u64::from(*flag)))),
            Value::Float(float) => Ok(Self::Real(*float)),
            other => Err(Stop::refused(format!(
                "{what} is a {}, not a number",
                type_name(other)
            ))),
        }
    }

    /// The float Python converts the number to.
    ///
    /// # Errors
    ///
    /// `real` refuses an integer past the largest finite float.
    pub(super) fn real(&self) -> Result<f64, Stop> {
        match self {
            Self::Real(float) => Ok(*float),
            Self::Whole(integer) => {
                let float: f64 = integer.to_string().parse().expect("digits read as a float");
                if float.is_finite() {
                    Ok(float)
                } else {
                    Err(Stop::refused("an integer too large for a float"))
                }
            }
        }
    }

    /// Python's `self + other`.
    ///
    /// # Errors
    ///
    /// `plus` refuses an integer sum past the reader's digits, and what [`Number::real`]
    /// refuses of an integer beside a float.
    pub(super) fn plus(&self, other: &Self) -> Result<Self, Stop> {
        match (self, other) {
            (Self::Whole(left), Self::Whole(right)) => Integer::sum([left, right])
                .map(Self::Whole)
                .ok_or_else(|| Stop::refused("a sum of more digits than the reader takes")),
            _ => Ok(Self::Real(self.real()? + other.real()?)),
        }
    }

    /// The JSON value of the number, for a comparison or a formatted line.
    pub(super) fn value(&self) -> Value {
        match self {
            Self::Whole(integer) => Value::Integer(integer.clone()),
            Self::Real(float) => Value::Float(*float),
        }
    }

    /// Python's `format(self, ".<digits>f")`.
    ///
    /// # Errors
    ///
    /// `fixed` refuses what [`Number::real`] refuses.
    pub(super) fn fixed(&self, digits: usize) -> Result<String, Stop> {
        let float = self.real()?;
        if float.is_finite() {
            Ok(format!("{float:.digits$}"))
        } else {
            Ok(repr_float(float))
        }
    }
}

/// Python's `sum(values)`: the numbers added in order from the integer zero.
///
/// # Errors
///
/// `sum` refuses a value that is no number and what [`Number::plus`] refuses.
pub(super) fn sum<'v>(values: impl IntoIterator<Item = &'v Value>) -> Result<Number, Stop> {
    let mut total = Number::Whole(Integer::from(0u64));
    for value in values {
        total = total.plus(&Number::of(value, "a summed value")?)?;
    }
    Ok(total)
}

/// Python's `left <= right` for two numbers.
///
/// # Errors
///
/// `at_most` refuses a value that is no number.
pub(super) fn at_most(left: &Value, right: &Value) -> Result<bool, Stop> {
    let (left, right) = (
        Number::of(left, "a compared value")?,
        Number::of(right, "a compared value")?,
    );
    Ok(match order(&left, &right) {
        Some(order) => order != Ordering::Greater,
        None => false,
    })
}

/// The order of two numbers by value, or `None` where one is `NaN`.
pub(super) fn order(left: &Number, right: &Number) -> Option<Ordering> {
    let (left, right) = (left.value(), right.value());
    if less(&left, &right)? {
        Some(Ordering::Less)
    } else if less(&right, &left)? {
        Some(Ordering::Greater)
    } else {
        let nan = |value: &Value| matches!(value, Value::Float(float) if float.is_nan());
        (!nan(&left) && !nan(&right)).then_some(Ordering::Equal)
    }
}
