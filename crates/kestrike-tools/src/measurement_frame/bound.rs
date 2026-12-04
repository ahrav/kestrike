//! [`member_bound`] gives one family member's bound entry of a stratum, [`decide`] its verdict and
//! [`aa_control`] the A/A control over every entry. [`aa_control`] reads every entry's `aa` before it
//! tests any A/A bound, so a missing `aa` faults even where an earlier A/A bound excludes zero.
//!
//! Each public function returns a fault where a member it reads is missing or of another shape, at the
//! step that reads it, and passes on each fault of a function it calls. [`decide`] reads `bound` as a pair
//! before it reads `reasons`.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;

use super::moments::{median, stdev};
use super::numbers::{block_contrast, order_bound, order_rank, tolerance_of};
use super::power::{exceedance, pilot_floor, sign_power};
use super::vocabulary::{
    COLD, F, FAMILY, MAX_CELLS, PASS, READERS, REGRESSION, SETS, TIMING, UNDECIDED, UNITS,
    WARM_ONLY,
};
use crate::decimal::nearest_double;
use crate::hit_gate::Refusal;
use crate::json::{Integer, Object, Value};
use crate::python::{equal, format_general, iterated, less, repr, repr_float, str_of, truthy};
use crate::text::{Text, text};

/// An observed outcome of a control, or `None` where it stays unreached, and its reasons.
pub type Control = (Option<&'static str>, Vec<Text>);

/// The blocks of one stratum that the caller's screen admits as usable, for each kind of [`SETS`], in that
/// order, each beside whether an untrusted clock degrades it.
pub type Sets<'a> = [Vec<(&'a Value, bool)>; 3];

/// The stratum-wide arguments of [`member_bound`].
#[derive(Clone, Copy, Debug)]
pub struct Stratum<'a> {
    /// The statistics' horizon block count: null or a whole number from 0 to [`MAX_CELLS`]. The rank scan
    /// of the planning power runs once for each count up to it.
    pub horizon: &'a Value,
    /// The count of every held-out block of the stratum, those left out of [`Sets`] as unusable
    /// included.
    pub supplied: u64,
    /// The statistics' power, a number or a boolean wherever [`pilot_floor`] takes it.
    pub power: &'a Value,
    /// The stratum's label in the reasons.
    pub name: &'a Text,
    /// The reasons that open the entry's reasons: the comparison family's reasons, the stratum's
    /// host-pooling reason and the reasons [`inputs`] returns for the member, in that order.
    pub shared: &'a [Text],
}

const NULL: usize = 0;
const PILOT: usize = 1;
const HELD_OUT: usize = 2;

const FOUR: NonZeroUsize = NonZeroUsize::new(4).expect("4 is above 0");

pub(super) fn fault(sentence: Text) -> Refusal {
    Refusal::fault(sentence)
}

/// `value[key]` of a decoded object; `of` names the object in the fault.
pub(super) fn index<'a>(value: &'a Value, of: &str, key: &str) -> Result<&'a Value, Refusal> {
    object(value, of)?
        .get(key)
        .ok_or_else(|| fault(text!("the ", of, " holds no ", key)))
}

/// The members of a decoded object; `of` names it in the fault.
pub(super) fn object<'a>(value: &'a Value, of: &str) -> Result<&'a Object, Refusal> {
    match value {
        Value::Object(members) => Ok(members),
        _ => Err(fault(text!("the ", of, " is no object"))),
    }
}

/// Python's `left < right`, with a fault where the two values have no order.
pub(super) fn ordered(left: &Value, right: &Value) -> Result<bool, Refusal> {
    less(left, right).ok_or_else(|| {
        fault(text!(
            "the values ",
            repr(left),
            " and ",
            repr(right),
            " have no order"
        ))
    })
}

fn is_word(value: &Value, word: &str) -> bool {
    matches!(value, Value::String(text) if *text == word)
}

pub(super) fn texts(items: &[Text]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

/// Whether a value in `unit` may be read off a clock: false for a unit of [`UNITS`] outside [`TIMING`],
/// true for any other text, number, boolean or null; a fault for an array or an object.
pub fn timed(unit: &Value) -> Result<bool, Refusal> {
    match unit {
        Value::Array(_) | Value::Object(_) => Err(fault(Text::from(
            "a unit is an array or an object, which no set of units holds",
        ))),
        Value::String(unit) => {
            Ok(!(UNITS.iter().any(|name| *unit == *name)
                && !TIMING.iter().any(|name| *unit == *name)))
        }
        _ => Ok(true),
    }
}

/// The bound keys every stratum of `class` holds under `contrast`: each member of [`FAMILY`] in order
/// outside [`READERS`], and outside [`WARM_ONLY`] too where `class` equals [`COLD`] or `contrast` equals
/// the string `"class"`. A member whose field holds truthy `levels` gives `<member>/<level>` for each
/// level and the member alone for a null level; any other member gives itself.
pub fn member_keys(frame: &Value, class: &Value, contrast: &Value) -> Result<Vec<Text>, Refusal> {
    let fields = index(frame, "frame", "fields")?;
    let cold = is_word(class, COLD) || is_word(contrast, "class");
    let mut keys = Vec::new();
    for member in FAMILY {
        if READERS.contains(&member) || (cold && WARM_ONLY.contains(&member)) {
            continue;
        }
        let field = object(index(fields, "frame's fields", member)?, "frame's field")?;
        let Some(levels) = field.get("levels").filter(|levels| truthy(levels)) else {
            keys.push(Text::from(member));
            continue;
        };
        let levels = iterated(levels)
            .ok_or_else(|| fault(text!("the levels of ", member, " are not iterable")))?;
        for at in levels.iter() {
            keys.push(match at {
                Value::Null => Text::from(member),
                _ => text!(member, "/", str_of(at)),
            });
        }
    }
    Ok(keys)
}

/// The bound keys a position's `outcomes` names in [`member_keys`] form: `<member>/<level>` for each key of
/// an object under a member whose field in `fields` holds truthy `levels`, and the member otherwise.
pub fn outcome_keys(fields: &Value, outcomes: &Value) -> Result<BTreeSet<Text>, Refusal> {
    let mut keys = BTreeSet::new();
    for (member, value) in object(outcomes, "position's outcomes")?.iter() {
        let levels = match object(fields, "frame's fields")?.get_text(member) {
            Some(field) => object(field, "frame's field")?.get("levels"),
            None => None,
        };
        match value {
            Value::Object(table) if levels.is_some_and(truthy) => {
                keys.extend(table.iter().map(|(at, _)| text!(member, "/", at)));
            }
            _ => {
                keys.insert(member.clone());
            }
        }
    }
    Ok(keys)
}

/// The reasons the policy's open inputs keep `member`'s bound from deciding: a null `f.percentile` for
/// [`F`], and for `sustained_fill_readiness` a null `readiness.fill_band` and `readiness.fill_window_s`, in
/// that order.
pub fn inputs(member: &Text, policy: &Value) -> Result<Vec<Text>, Refusal> {
    if *member == F
        && matches!(
            index(index(policy, "policy", "f")?, "policy's f", "percentile")?,
            Value::Null
        )
    {
        return Ok(vec![Text::from(
            "the policy declares no F percentile, so fill_latency's measured value is undefined",
        )]);
    }
    if *member != "sustained_fill_readiness" {
        return Ok(Vec::new());
    }
    let mut reasons = Vec::new();
    for key in ["fill_band", "fill_window_s"] {
        let readiness = index(policy, "policy", "readiness")?;
        if matches!(index(readiness, "policy's readiness", key)?, Value::Null) {
            reasons.push(text!(
                "the policy declares no readiness ",
                key,
                ", so sustained fill readiness is undefined"
            ));
        }
    }
    Ok(reasons)
}

/// A horizon of null is `None`; a fault for any value other than null and a whole number from 0 to
/// [`MAX_CELLS`], since the rank scan of the planning power runs once for each count up to the horizon.
fn horizon_of(horizon: &Value) -> Result<Option<u64>, Refusal> {
    let refused = || {
        fault(text!(
            "the horizon block count ",
            repr(horizon),
            " is no whole number below 2^64"
        ))
    };
    let count: u64 = match horizon {
        Value::Null => return Ok(None),
        Value::Integer(count) => count.to_string().parse().map_err(|_| refused())?,
        _ => return Err(refused()),
    };
    if count > MAX_CELLS {
        return Err(fault(text!(
            "the horizon block count ",
            count.to_string(),
            " is above ",
            MAX_CELLS.to_string()
        )));
    }
    Ok(Some(count))
}

fn power_of(value: &Value) -> Result<f64, Refusal> {
    match value {
        Value::Bool(flag) => Ok(f64::from(u8::from(*flag))),
        Value::Integer(integer) => Ok(nearest_double(&integer.to_string())),
        Value::Float(x) => Ok(*x),
        _ => Err(fault(text!(
            "the declared power ",
            repr(value),
            " is no number"
        ))),
    }
}

fn interval(bound: [Option<f64>; 2]) -> Value {
    Value::Array(
        bound
            .map(|side| side.map_or(Value::Null, Value::Float))
            .to_vec(),
    )
}

/// One stratum's bound entry on `member` at level `at`, an object of `blocks` (the contrast count of each
/// kind of [`SETS`]), `bound` (the order bound of the held-out contrasts), `aa`, `tolerance`, `floor` and
/// `reasons`. `aa` is null without a null contrast, two nulls where fewer null contrasts than usable null
/// blocks stand, and the order bound of the null contrasts otherwise. `reasons` starts with
/// `stratum.shared`. A degraded block gives no contrast where the field's or the row's unit is [`timed`].
/// `tail` is the member's tail level: the comparison's per-tail level over its strata, divided by the count
/// of the field's levels.
///
/// # Errors
///
/// A fault where a member the steps read is missing or of another shape, where `stratum.horizon` is
/// neither null nor a whole number from 0 to [`MAX_CELLS`], where `stratum.power` is no number or boolean
/// at the call
/// of [`pilot_floor`], which follows a tolerance and two pilot contrasts, and each fault of a function it
/// calls.
pub fn member_bound(
    sets: &Sets<'_>,
    member: &Text,
    at: Option<&Value>,
    field: &Value,
    row: &Value,
    tail: f64,
    stratum: &Stratum<'_>,
) -> Result<Object, Refusal> {
    let mut contrasts: [Vec<(f64, f64)>; 3] = Default::default();
    let (mut values, mut censored) = (Vec::new(), false);
    let clocked =
        timed(index(field, "field", "unit")?)? || timed(index(row, "outcome row", "unit")?)?;
    for (kind, blocks) in sets.iter().enumerate() {
        for &(block, degraded) in blocks {
            if degraded && clocked {
                continue;
            }
            let direction = index(field, "field", "direction")?;
            let Some((side, arm_a, cut)) = block_contrast(block, member, at, direction)? else {
                continue;
            };
            contrasts[kind].push(side);
            if kind == PILOT {
                values.extend(arm_a);
                censored = censored || cut;
            }
        }
    }
    let mut reasons = stratum.shared.to_vec();
    let short: Vec<usize> = [NULL, PILOT]
        .into_iter()
        .filter(|&kind| contrasts[kind].len() < sets[kind].len())
        .collect();
    for &kind in &short {
        reasons.push(text!(
            contrasts[kind].len(),
            " of the ",
            sets[kind].len(),
            " usable ",
            SETS[kind],
            " blocks hold a usable value"
        ));
    }
    let held = &contrasts[HELD_OUT];
    let usable = u64::try_from(held.len()).expect("a length fits a u64");
    let horizon = horizon_of(stratum.horizon)?;
    match horizon {
        None => reasons.push(Text::from(
            "the statistics version declares no horizon block count",
        )),
        Some(horizon) if stratum.supplied != horizon => reasons.push(text!(
            stratum.name,
            " holds ",
            stratum.supplied.to_string(),
            " held-out blocks, not the fixed horizon's ",
            horizon.to_string()
        )),
        Some(horizon) if usable < horizon => reasons.push(text!(
            held.len(),
            " of the fixed horizon's ",
            horizon.to_string(),
            " held-out blocks hold a usable value"
        )),
        Some(_) => {}
    }
    let effect = index(row, "outcome row", "smallest_effect")?;
    let mut tolerance = None;
    if matches!(effect, Value::Null) {
        reasons.push(text!(
            "the policy declares no smallest effect for ",
            member,
            ", so its bound is unscored"
        ));
    } else if censored {
        reasons.push(Text::from(
            "a censored pilot value leaves the tolerance and the floor unsized",
        ));
    } else if values.is_empty() {
        reasons.push(Text::from("no exact pilot arm A value sets the tolerance"));
    } else {
        let center = median(&values)?;
        tolerance = tolerance_of(effect, center, index(field, "field", "direction")?)?;
        if tolerance.is_none() {
            reasons.push(text!(
                "the smallest effect ",
                str_of(effect),
                " makes no finite positive tolerance against the pilot's arm A median ",
                repr_float(center)
            ));
        }
    }
    let pilot = &contrasts[PILOT];
    let mut floor = None;
    if !censored && pilot.len() < 2 {
        reasons.push(Text::from(
            "fewer than two exact pilot contrasts size the floor",
        ));
    } else if let Some(tolerance) = tolerance {
        let lows: Vec<f64> = pilot.iter().map(|side| side.0).collect();
        let s = stdev(&lows)?;
        floor = pilot_floor(tail, power_of(stratum.power)?, s, tolerance)?;
        match (floor, horizon) {
            (None, _) => reasons.push(text!(
                "no horizon up to ",
                MAX_CELLS.to_string(),
                " blocks reaches the power"
            )),
            (Some(floor), Some(horizon)) if floor > horizon => reasons.push(text!(
                "the fixed horizon of ",
                horizon.to_string(),
                " blocks is under the pilot floor of ",
                floor.to_string()
            )),
            (Some(_), Some(horizon)) => {
                let reach = sign_power(
                    horizon,
                    order_rank(horizon, tail)?,
                    exceedance(s, tolerance),
                )?;
                if ordered(&Value::Float(reach), stratum.power)? {
                    reasons.push(text!(
                        "the fixed horizon of ",
                        horizon.to_string(),
                        " blocks reaches a planning power of ",
                        format_general(reach, FOUR),
                        ", under the declared ",
                        str_of(stratum.power)
                    ));
                }
            }
            (Some(_), None) => {}
        }
    }
    let aa = if contrasts[NULL].is_empty() {
        Value::Null
    } else if short.contains(&NULL) {
        interval([None, None])
    } else {
        interval(order_bound(&contrasts[NULL], tail)?)
    };
    let mut blocks = Object::new();
    for (kind, found) in SETS.iter().zip(&contrasts) {
        blocks.insert(*kind, Value::Integer(Integer::from(found.len())));
    }
    let mut entry = Object::new();
    entry.insert("blocks", Value::Object(blocks));
    entry.insert("bound", interval(order_bound(held, tail)?));
    entry.insert("aa", aa);
    entry.insert("tolerance", tolerance.map_or(Value::Null, Value::Float));
    entry.insert(
        "floor",
        floor.map_or(Value::Null, |floor| Value::Integer(Integer::from(floor))),
    );
    entry.insert("reasons", texts(&reasons));
    Ok(entry)
}

fn sides(bound: &Value, of: &str) -> Result<[Value; 2], Refusal> {
    let pair = match bound {
        Value::Array(items) => items.len() == 2,
        Value::Object(members) => members.len() == 2,
        Value::String(text) => text.code_points().take(3).count() == 2,
        _ => false,
    };
    match pair.then(|| iterated(bound)).flatten().as_deref() {
        Some([low, high]) => Ok([low.clone(), high.clone()]),
        _ => Err(fault(text!("the ", of, " is no pair"))),
    }
}

/// A bound entry's verdict: [`UNDECIDED`] while it holds a reason or no tolerance, [`REGRESSION`] for a
/// lower bound above the tolerance, [`PASS`] for an upper bound at or below it, else [`UNDECIDED`].
pub fn decide(entry: &Value) -> Result<&'static str, Refusal> {
    let [low, high] = sides(index(entry, "bound entry", "bound")?, "bound")?;
    if truthy(index(entry, "bound entry", "reasons")?) {
        return Ok(UNDECIDED);
    }
    let tolerance = index(entry, "bound entry", "tolerance")?;
    if matches!(tolerance, Value::Null) {
        return Ok(UNDECIDED);
    }
    if !matches!(low, Value::Null) && ordered(tolerance, &low)? {
        return Ok(REGRESSION);
    }
    Ok(
        if !matches!(high, Value::Null) && (ordered(&high, tolerance)? || equal(&high, tolerance)) {
            PASS
        } else {
            UNDECIDED
        },
    )
}

/// Each entry of `bounds`, an object of classes, postures and keys, under `<class>/<posture>/<key>` in
/// document order. A later entry of a key already taken replaces the earlier one's value in its place.
pub fn bound_entries(bounds: &Value) -> Result<Object, Refusal> {
    let mut table = Object::new();
    for (class, postures) in object(bounds, "bounds")?.iter() {
        for (posture, rows) in object(postures, "class's postures")?.iter() {
            for (key, entry) in object(rows, "posture's entries")?.iter() {
                table.insert(text!(class, "/", posture, "/", key), entry.clone());
            }
        }
    }
    Ok(table)
}

/// Python's `-value` of a number, a boolean counting as 0 or 1.
fn negated(value: &Value) -> Result<Value, Refusal> {
    let flipped = |digits: String| match digits.strip_prefix('-') {
        Some(magnitude) => Integer::from_digits(false, magnitude).map(Value::Integer),
        None => Integer::from_digits(true, &digits).map(Value::Integer),
    };
    match value {
        Value::Float(x) => Some(Value::Float(-x)),
        Value::Integer(integer) => flipped(integer.to_string()),
        Value::Bool(flag) => flipped(u8::from(*flag).to_string()),
        _ => None,
    }
    .ok_or_else(|| fault(text!("the tolerance ", repr(value), " is no number")))
}

fn is_null(value: &Value) -> bool {
    matches!(value, Value::Null)
}

fn held_out(entry: &Value) -> Result<bool, Refusal> {
    let blocks = index(entry, "bound entry", "blocks")?;
    Ok(truthy(index(blocks, "bound entry's blocks", "held-out")?))
}

fn listed(keys: &[&Text]) -> String {
    repr(&Value::Array(
        keys.iter()
            .map(|key| Value::String((*key).clone()))
            .collect(),
    ))
}

/// The A/A control over the entries of `bounds`: `not-null` where an A/A bound has a lower side above 0 or
/// an upper side below 0; unreached where no entry holds an A/A bound; unreached with one reason for each
/// nonempty list, in this order, of the entries with held-out contrasts and no A/A bound, of the A/A
/// bounds with a null side, and of the other A/A bounds of entries with held-out contrasts that reach past
/// the entry's tolerance or have none; `null` otherwise.
pub fn aa_control(bounds: &Value) -> Result<Control, Refusal> {
    let table = bound_entries(bounds)?;
    let mut entries = Vec::new();
    for (key, entry) in table.iter() {
        entries.push((key, entry, index(entry, "bound entry", "aa")?));
    }
    let zero = Value::Integer(Integer::from(0u64));
    let mut aa = Vec::new();
    for &(key, entry, side) in entries.iter().filter(|(_, _, side)| !is_null(side)) {
        let [low, high] = sides(side, "A/A bound")?;
        if (!is_null(&low) && ordered(&zero, &low)?) || (!is_null(&high) && ordered(&high, &zero)?)
        {
            return Ok((Some("not-null"), Vec::new()));
        }
        aa.push((key, entry, low, high));
    }
    if aa.is_empty() {
        return Ok((
            None,
            vec![Text::from(
                "the campaign holds no A/A null block with a usable value",
            )],
        ));
    }
    let mut absent = Vec::new();
    for &(key, entry, side) in &entries {
        if is_null(side) && held_out(entry)? {
            absent.push(key);
        }
    }
    let unbounded: Vec<&Text> = aa
        .iter()
        .filter(|(_, _, low, high)| is_null(low) || is_null(high))
        .map(|(key, ..)| *key)
        .collect();
    let mut wide = Vec::new();
    for (key, entry, low, high) in &aa {
        if is_null(low) || is_null(high) || !held_out(entry)? {
            continue;
        }
        let tolerance = index(entry, "bound entry", "tolerance")?;
        if is_null(tolerance) || ordered(low, &negated(tolerance)?)? || ordered(tolerance, high)? {
            wide.push(*key);
        }
    }
    let mut reasons = Vec::new();
    if !absent.is_empty() {
        reasons.push(text!(
            "the entries ",
            listed(&absent),
            " hold held-out contrasts but no A/A contrast"
        ));
    }
    if !unbounded.is_empty() {
        reasons.push(text!(
            "the A/A bounds on ",
            listed(&unbounded),
            " are unbounded"
        ));
    }
    if !wide.is_empty() {
        reasons.push(text!(
            "the A/A bounds on ",
            listed(&wide),
            " reach past their tolerance or hold none"
        ));
    }
    Ok(if reasons.is_empty() {
        (Some("null"), reasons)
    } else {
        (None, reasons)
    })
}

#[cfg(test)]
#[path = "bound_tests.rs"]
mod tests;
