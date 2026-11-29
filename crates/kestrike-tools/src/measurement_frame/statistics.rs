//! [`check_statistics`] returns the statistics record's open items.

use super::records::{RecordKind, fixed};
use super::values::{fraction, malformed, text, texts};
use super::vocabulary::{
    CLASSES, FAMILY, FIXED, MAX_CELLS, PROSE, PROVISIONAL, RULES, STATISTICS_KEYS,
};
use crate::hit_gate::{PHASES, Refusal, integer, positive};
use crate::json::{Integer, Object, Value};
use crate::python::{equal, repr, str_of};
use crate::text::{Text, text};

const PROSE_WRITTEN: &str =
    "('units', 'contrast', 'slopes', 'strata', 'pilot', 'aa', 'attempts', 'repeatability')";

const HORIZON: &str = "the horizon is not fixed without extension over a block count from 2 to \
                       4096, the most blocks a campaign holds";

const INPUTS: [&str; 5] = [
    "horizon block count",
    "sample size from the power target",
    "plateau bands",
    "calibration drift band",
    "comparison strata",
];

/// `check_statistics` returns one open item for each provisional value, one for each null input in
/// the order of [`INPUTS`], and the budget bound's item last.
pub fn check_statistics(statistics: &Value) -> Result<Vec<Text>, Refusal> {
    let Some(record) = named(statistics) else {
        return Err(refused("statistics keys, record name or version"));
    };
    for key in PROSE {
        if !text(member(record, key)?) {
            return Err(malformed(&text!(
                "statistics ",
                PROSE_WRITTEN,
                " are not all text"
            )));
        }
    }
    for (key, rule) in table(&RULES)?.iter() {
        if !equal(member_text(record, key)?, rule) {
            return Err(malformed(&text!(
                "the statistics ",
                key,
                " is not the rule this judge applies, ",
                repr(rule)
            )));
        }
    }
    let mut items = Vec::new();
    for (name, provisional) in table(&PROVISIONAL)?.iter() {
        let Some((value, accepted)) = choice(member_text(record, name)?) else {
            return Err(malformed(&text!(
                name,
                " is no fraction in (0, 1) with a provisional or accepted status"
            )));
        };
        if !accepted && !equal(value, provisional) {
            return Err(malformed(&text!(
                "provisional ",
                name,
                " is not ",
                str_of(provisional)
            )));
        }
        if !accepted {
            items.push(text!(
                name,
                " ",
                str_of(value),
                " is provisional, so every result is discovery, not powered confirmation"
            ));
        }
    }
    if alpha(record)? / (2 * FAMILY.len()) as f64 <= 0.0 {
        return Err(refused(
            "the familywise alpha's per-tail level underflows to zero",
        ));
    }
    let Some(blocks) = horizon(member(record, "horizon")?) else {
        return Err(refused(HORIZON));
    };
    let Some(sample) = sample_size(member(record, "sample_size")?) else {
        return Err(refused("the sample size is no positive count"));
    };
    let bands = member(record, "plateau_bands")?;
    if !(matches!(bands, Value::Null) || banded(bands)) {
        return Err(refused("plateau bands are no resource-to-band table"));
    }
    let drift = member(record, "drift_band")?;
    if !(matches!(drift, Value::Null) || positive(drift)) {
        return Err(refused("the drift band is not positive"));
    }
    if !matches!(member(record, "budget_bound")?, Value::Null) {
        return Err(refused(
            "this judge applies no budget bound; a version naming one needs a judge",
        ));
    }
    let strata = member(record, "comparison_strata")?;
    if !(matches!(strata, Value::Null) || stratified(strata)) {
        return Err(refused(
            "the comparison strata are no distinct class/posture names",
        ));
    }
    let found = fixed(RecordKind::Statistics, statistics)?;
    let expected = pinned()?;
    if found != expected {
        return Err(malformed(&text!(
            "the statistics change content this script fixes: they hash to ",
            found,
            ", not ",
            expected
        )));
    }
    for (label, value) in INPUTS
        .into_iter()
        .zip([blocks, sample, bands, drift, strata])
    {
        if matches!(value, Value::Null) {
            items.push(text!("the statistics version declares no ", label));
        }
    }
    items.push(Text::from(
        "the statistics version declares no budget bound",
    ));
    Ok(items)
}

fn refused(message: &str) -> Refusal {
    malformed(&Text::from(message))
}

fn named(statistics: &Value) -> Option<&Object> {
    let Value::Object(record) = statistics else {
        return None;
    };
    let keyed = record.len() == STATISTICS_KEYS.len()
        && STATISTICS_KEYS.iter().all(|key| record.get(key).is_some());
    let one = Integer::from(1_u64);
    let found = keyed
        && record
            .get("record")
            .is_some_and(|name| equal(name, &Value::String(Text::from("statistics"))))
        && record
            .get("version")
            .is_some_and(|version| integer(version, Some(&one), None));
    found.then_some(record)
}

fn member<'a>(record: &'a Object, key: &str) -> Result<&'a Value, Refusal> {
    record
        .get(key)
        .ok_or_else(|| Refusal::fault(text!("the statistics record lacks ", key)))
}

fn member_text<'a>(record: &'a Object, key: &Text) -> Result<&'a Value, Refusal> {
    record
        .get_text(key)
        .ok_or_else(|| Refusal::fault(text!("the statistics record lacks ", key)))
}

fn table(constant: &Value) -> Result<&Object, Refusal> {
    match constant {
        Value::Object(table) => Ok(table),
        _ => Err(Refusal::fault(Text::from(
            "a table of the statistics rules is no object",
        ))),
    }
}

fn choice(value: &Value) -> Option<(&Value, bool)> {
    let Value::Object(choice) = value else {
        return None;
    };
    let (Some(number), Some(Value::String(status))) = (choice.get("value"), choice.get("status"))
    else {
        return None;
    };
    let accepted = if *status == "accepted" {
        true
    } else if *status == "provisional" {
        false
    } else {
        return None;
    };
    (choice.len() == 2 && fraction(number)).then_some((number, accepted))
}

fn alpha(record: &Object) -> Result<f64, Refusal> {
    match member(record, "familywise_alpha")? {
        Value::Object(alpha) => match alpha.get("value") {
            Some(Value::Float(value)) => Ok(*value),
            _ => Err(Refusal::fault(Text::from(
                "the familywise alpha holds no float",
            ))),
        },
        _ => Err(Refusal::fault(Text::from(
            "the familywise alpha is no object",
        ))),
    }
}

fn horizon(horizon: &Value) -> Option<&Value> {
    let Value::Object(horizon) = horizon else {
        return None;
    };
    let (Some(Value::Bool(true)), Some(Value::Bool(false)), Some(blocks)) = (
        horizon.get("fixed"),
        horizon.get("extension"),
        horizon.get("blocks"),
    ) else {
        return None;
    };
    let (low, high) = (Integer::from(2_u64), Integer::from(MAX_CELLS));
    let counted = matches!(blocks, Value::Null) || integer(blocks, Some(&low), Some(&high));
    (horizon.len() == 3 && counted).then_some(blocks)
}

fn sample_size(sample: &Value) -> Option<&Value> {
    let Value::Object(sample) = sample else {
        return None;
    };
    let (Some(from), Some(value)) = (sample.get("from"), sample.get("value")) else {
        return None;
    };
    let one = Integer::from(1_u64);
    let counted = matches!(value, Value::Null) || integer(value, Some(&one), None);
    (sample.len() == 2 && text(from) && counted).then_some(value)
}

fn banded(bands: &Value) -> bool {
    matches!(bands, Value::Object(bands) if !bands.is_empty()
        && bands.iter().all(|(key, band)| !key.is_empty() && positive(band)))
}

fn stratified(strata: &Value) -> bool {
    texts(strata) && matches!(strata, Value::Array(strata) if strata.iter().all(stratum))
}

fn stratum(value: &Value) -> bool {
    let Value::String(name) = value else {
        return false;
    };
    let codes: Vec<u32> = name.code_points().collect();
    let (class, phase) = match codes.iter().position(|&code| code == u32::from(b'/')) {
        Some(at) => (&codes[..at], &codes[at + 1..]),
        None => (&codes[..], &[][..]),
    };
    CLASSES.iter().any(|(name, _)| spelled(class, name))
        && PHASES.iter().any(|name| spelled(phase, name))
}

fn spelled(codes: &[u32], name: &str) -> bool {
    codes.iter().copied().eq(name.chars().map(u32::from))
}

fn pinned() -> Result<&'static str, Refusal> {
    FIXED
        .iter()
        .find(|(kind, _)| *kind == RecordKind::Statistics.name())
        .map(|&(_, digest)| digest)
        .ok_or_else(|| Refusal::fault(Text::from("the fixed digests name no statistics")))
}

#[cfg(test)]
#[path = "statistics_tests.rs"]
mod tests;
