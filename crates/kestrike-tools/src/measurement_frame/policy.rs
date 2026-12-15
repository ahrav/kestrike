use super::records::{RecordKind, Records, fixed, pin};
use super::values::{fraction, is_pin, malformed, text};
use super::vocabulary::{
    CLASSES, COLD, F, FAMILY, FIXED, H, POLICY_KEYS, R6, READINESS, RETAINED, WARM_ONLY,
};
use crate::hit_gate::{QUANTILES, Refusal, integer, positive};
use crate::json::{self, Integer, Object, Value};
use crate::python::{equal, repr};
use crate::text::{Text, text};

const INCONCLUSIVE: &str = "inconclusive";
const UNSCORED: &str = "unscored";

const ROW_KEYS: [&str; 4] = ["unit", "normalization", "boundary", "smallest_effect"];
const F_KEYS: [&str; 3] = ["boundary", "percentile", "budget_ms"];
const AUTHORITY_KEYS: [&str; 3] = ["approver", "budget_usd", "host_hours"];
const COUNTED_BY: [&str; 3] = [
    "takeover-comparison",
    "reset-and-reboot-packages",
    "warm-recovery-acceptance",
];

const FAMILY_TEXT: &str = "('first_safe_hit', 'retained_hit_recovery', 'sustained_fill_readiness', \
'rto', 'request_tail', 'origin_demand', 'goodput', 'held_capacity', 'peak_ram', 'hit_latency', \
'fill_latency')";
const R6_TEXT: &str = "{'nominal': {'p90_ms': 1.0, 'p99_ms': 3.0}, 'large_object': {'p90_ms': 1.0, \
'p99_ms': 5.0}}";
const READINESS_TEXT: &str =
    "('fill_band', 'fill_window_s', 'full_load_window_s', 'request_deadline_ms')";
const CLASSES_TEXT: &str = "['warm-takeover', 'same-host-restart', 'volume-loss-control']";
const COLD_TEXT: &str = "{'volume-loss-control': 0}";

fn need(condition: bool, message: impl FnOnce() -> Text) -> Result<(), Refusal> {
    if condition {
        Ok(())
    } else {
        Err(malformed(&message()))
    }
}

fn said(message: &str) -> impl FnOnce() -> Text + '_ {
    move || Text::from(message)
}

fn needed<T>(value: Option<T>, message: impl FnOnce() -> Text) -> Result<T, Refusal> {
    value.ok_or_else(|| malformed(&message()))
}

fn r6() -> &'static Object {
    object(&R6).expect("R6 is an object of two ceiling rows")
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&Value::Null)
}

fn object(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

fn keys_are(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
}

fn keys_in_order<'a>(object: &Object, keys: impl ExactSizeIterator<Item = &'a str>) -> bool {
    object.len() == keys.len() && object.iter().zip(keys).all(|((key, _), want)| *key == want)
}

fn quantiles() -> impl ExactSizeIterator<Item = &'static str> {
    QUANTILES.iter().map(|(name, _)| *name)
}

fn classes() -> impl ExactSizeIterator<Item = &'static str> {
    CLASSES.iter().map(|(name, _)| *name)
}

fn is_null(value: &Value) -> bool {
    matches!(value, Value::Null)
}

fn null_or(value: &Value, test: fn(&Value) -> bool) -> bool {
    is_null(value) || test(value)
}

fn is_text(value: &Value, want: &str) -> bool {
    matches!(value, Value::String(found) if *found == want)
}

fn texts(items: &[&str]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(Text::from(*item)))
            .collect(),
    )
}

fn field_unit<'a>(frame: &'a Value, member: &Text) -> Result<&'a Value, Refusal> {
    object(frame)
        .and_then(|frame| object(at(frame, "fields")))
        .and_then(|fields| fields.get_text(member))
        .and_then(object)
        .and_then(|field| field.get("unit"))
        .ok_or_else(|| Refusal::fault(text!("the frame record holds no fields.", member, ".unit")))
}

fn is_row(row: &Object) -> bool {
    keys_are(row, &ROW_KEYS)
        && text(at(row, "unit"))
        && ["normalization", "boundary"]
            .iter()
            .all(|key| null_or(at(row, key), text))
        && null_or(at(row, "smallest_effect"), positive)
}

fn ceilings_are_r6(h: &Object) -> bool {
    r6().iter().all(|(key, ceiling)| {
        h.get_text(key)
            .is_some_and(|found| json::line_sorted(found) == json::line_sorted(ceiling))
    })
}

fn h_keys() -> Vec<&'static str> {
    let mut keys = vec!["boundary"];
    keys.extend(r6().iter().filter_map(|(key, _)| key.to_str()));
    keys.extend(["reported", "strata", "edge"]);
    keys
}

fn edge_is_rated(edge: &Value) -> bool {
    object(edge).is_some_and(|edge| {
        keys_in_order(edge, quantiles())
            && is_text(at(edge, "p90"), "p90_ms")
            && is_text(at(edge, "p99"), "p99_ms")
            && edge.iter().all(|(_, value)| {
                is_null(value) || is_text(value, "p90_ms") || is_text(value, "p99_ms")
            })
    })
}

fn positive_or_null_in_order<'a>(
    value: &Value,
    keys: impl ExactSizeIterator<Item = &'a str>,
) -> bool {
    object(value).is_some_and(|object| {
        keys_in_order(object, keys) && object.iter().all(|(_, value)| null_or(value, positive))
    })
}

fn is_class_list(value: &Value) -> bool {
    matches!(value, Value::Array(items) if items.len() == CLASSES.len()
        && classes().all(|class| items.iter().any(|item| is_text(item, class))))
}

fn is_cold_zero(value: &Value) -> bool {
    object(value).is_some_and(|cold| {
        keys_in_order(cold, [COLD].into_iter())
            && integer(at(cold, COLD), None, None)
            && equal(at(cold, COLD), &Value::Integer(Integer::from(0_u64)))
    })
}

fn budget_rows_are_keyed(budgets: &Object) -> bool {
    keys_in_order(budgets, classes())
        && budgets.iter().all(|(_, rows)| {
            object(rows).is_some_and(|rows| keys_in_order(rows, FAMILY.into_iter()))
        })
}

fn is_authority(value: &Value) -> bool {
    object(value).is_some_and(|authority| {
        keys_are(authority, &AUTHORITY_KEYS)
            && text(at(authority, "approver"))
            && positive(at(authority, "budget_usd"))
            && positive(at(authority, "host_hours"))
    })
}

pub fn check_policy(records: &Records) -> Result<Vec<Text>, Refusal> {
    let document = records.get(RecordKind::Policy).document();
    let frame = records.get(RecordKind::Frame).document();
    let one = Integer::from(1_u64);
    let policy = needed(
        object(document).filter(|policy| {
            keys_are(policy, &POLICY_KEYS)
                && is_text(at(policy, "record"), "policy")
                && integer(at(policy, "version"), Some(&one), None)
        }),
        said("policy keys, record name or version"),
    )?;
    for kind in [RecordKind::Frame, RecordKind::Statistics] {
        let committed = pin(records, kind)?;
        let named = at(policy, kind.name());
        need(is_pin(named) && equal(named, &committed), || {
            text!(
                "the policy names another ",
                kind.name(),
                " version than the committed one, ",
                repr(&committed)
            )
        })?;
    }
    need(equal(at(policy, "family"), &texts(&FAMILY)), || {
        text!("the family is not ", FAMILY_TEXT)
    })?;
    let outcomes = needed(
        object(at(policy, "outcomes"))
            .filter(|outcomes| keys_in_order(outcomes, FAMILY.into_iter())),
        said("the outcomes are not one row per member"),
    )?;
    for (member, row) in outcomes.iter() {
        let row = needed(object(row).filter(|row| is_row(row)), || {
            text!(
                "outcome ",
                member,
                " is no row of a unit, text or null normalization and boundary and a positive or \
                 null smallest effect"
            )
        })?;
        let unit = at(row, "unit");
        let field = field_unit(frame, member)?;
        need(
            !is_null(at(row, "normalization")) || equal(unit, field),
            || {
                text!(
                    "outcome ",
                    member,
                    "'s unit ",
                    repr(unit),
                    " is not its field's ",
                    repr(field),
                    ", yet it names no normalization"
                )
            },
        )?;
    }
    let h_row = object(at(outcomes, H));
    need(
        h_row.is_some_and(|row| {
            is_null(at(row, "normalization")) && is_null(at(row, "smallest_effect"))
        }),
        said(
            "H's row holds a normalization or smallest effect, but H follows the hit gate's protocol",
        ),
    )?;
    let h = needed(
        object(at(policy, "h")).filter(|h| keys_are(h, &h_keys()) && ceilings_are_r6(h)),
        || {
            text!(
                "H is not R6's ",
                R6_TEXT,
                " with its boundary, reports and edge thresholds"
            )
        },
    )?;
    need(
        edge_is_rated(at(h, "edge")),
        said(
            "H's edge thresholds do not rate p90 at p90_ms and p99 at p99_ms, or name another ceiling",
        ),
    )?;
    let f = needed(
        object(at(policy, "f")).filter(|f| {
            keys_are(f, &F_KEYS)
                && null_or(at(f, "percentile"), fraction)
                && null_or(at(f, "budget_ms"), positive)
        }),
        said("F is no boundary with a percentile in (0, 1) and a positive budget, each or null"),
    )?;
    for (member, boundary, message) in [
        (
            H,
            at(h, "boundary"),
            "H's boundary differs from its outcome row",
        ),
        (
            F,
            at(f, "boundary"),
            "F's boundary differs from its outcome row",
        ),
    ] {
        let row = object(at(outcomes, member)).map_or(&Value::Null, |row| at(row, "boundary"));
        need(text(boundary) && equal(boundary, row), said(message))?;
    }
    need(
        positive_or_null_in_order(at(policy, "readiness"), READINESS.into_iter()),
        || {
            text!(
                "the readiness inputs are not ",
                READINESS_TEXT,
                ", each positive or null"
            )
        },
    )?;
    need(
        positive_or_null_in_order(at(policy, "request_tail_edge_ms"), quantiles()),
        said(
            "the request tail's edge thresholds are not one positive or null millisecond value per quantile",
        ),
    )?;
    need(null_or(at(policy, "class_list"), is_class_list), || {
        text!("the class list is not the classes ", CLASSES_TEXT)
    })?;
    need(is_cold_zero(at(policy, "cold_retained_hits")), || {
        text!("the cold class's retained hits are not ", COLD_TEXT)
    })?;
    let budgets = needed(
        object(at(policy, "budgets")).filter(|budgets| budget_rows_are_keyed(budgets)),
        said("the budgets are not one row per class and family member"),
    )?;
    let budget = |class: &str, member: &str| {
        object(at(budgets, class)).map_or(&Value::Null, |rows| at(rows, member))
    };
    let mut bad = Vec::new();
    for (class, rows) in budgets.iter() {
        for (member, value) in object(rows).into_iter().flat_map(Object::iter) {
            if !null_or(value, positive) {
                bad.push(Value::String(text!(class, ".", member)));
            }
        }
    }
    need(bad.is_empty(), || {
        text!(
            "budget rows ",
            repr(&Value::Array(bad)),
            " are neither positive nor null"
        )
    })?;
    need(
        classes().all(|class| is_null(budget(class, H)) && is_null(budget(class, F))),
        said("H's and F's budget rows hold a value, but their ceilings and budget live in h and f"),
    )?;
    need(
        is_null(budget(COLD, RETAINED)),
        said("the cold class holds a retained-hit recovery budget, but it retains no hit"),
    )?;
    need(
        is_null(budget(COLD, "held_capacity")),
        said("the cold class holds a held-capacity budget, but it restores no capacity"),
    )?;
    need(
        equal(at(policy, "counted_by"), &texts(&COUNTED_BY)),
        said(
            "the policy counts for other tickets than takeover-comparison, reset-and-reboot-packages and warm-recovery-acceptance",
        ),
    )?;
    need(
        null_or(at(policy, "foreground_reservation"), fraction),
        said("the foreground reservation is no fraction in (0, 1)"),
    )?;
    need(
        null_or(at(policy, "campaign_authority"), is_authority),
        said("the campaign authority is no approver with a positive budget_usd and host_hours"),
    )?;
    let found = fixed(RecordKind::Policy, document)?;
    let pinned = FIXED[RecordKind::Policy as usize].1;
    need(found == pinned, || {
        text!(
            "the policy changes content this script fixes: it hashes to ",
            found,
            ", not ",
            pinned
        )
    })?;
    open_items(document, policy, outcomes, h, f)
}

fn nulls(value: &Value) -> impl Iterator<Item = &Text> {
    object(value)
        .into_iter()
        .flat_map(Object::iter)
        .filter(|(_, value)| is_null(value))
        .map(|(key, _)| key)
}

fn open_items(
    document: &Value,
    policy: &Object,
    outcomes: &Object,
    h: &Object,
    f: &Object,
) -> Result<Vec<Text>, Refusal> {
    let mut open = Vec::new();
    for key in ["percentile", "budget_ms"] {
        if is_null(at(f, key)) {
            open.push(text!("F declares no accepted ", key));
        }
    }
    for key in nulls(at(policy, "readiness")) {
        open.push(text!("the policy declares no ", key));
    }
    for name in nulls(at(h, "edge")) {
        open.push(text!("H declares no edge threshold for ", name));
    }
    for name in nulls(at(policy, "request_tail_edge_ms")) {
        open.push(text!(
            "the request tail declares no edge threshold for ",
            name
        ));
    }
    for (key, item) in [
        (
            "class_list",
            "the policy names no readiness-review class list",
        ),
        (
            "foreground_reservation",
            "the policy declares no foreground reservation for the calibration's worker slots",
        ),
        (
            "campaign_authority",
            "the policy names no campaign authority, budget or host-hour limit",
        ),
    ] {
        if is_null(at(policy, key)) {
            open.push(Text::from(item));
        }
    }
    for (member, row) in outcomes.iter().filter(|(member, _)| *member != H) {
        for key in nulls(row) {
            open.push(text!(member, " declares no ", key));
        }
    }
    let mut unscored = 0_usize;
    for class in classes() {
        for member in FAMILY.into_iter().filter(|member| *member != F) {
            if outcome(document, class, member)? == UNSCORED {
                unscored += 1;
            }
        }
    }
    if unscored > 0 {
        open.push(text!(
            unscored,
            " budget rows hold no accepted budget and read unscored"
        ));
    }
    Ok(open)
}

pub fn outcome(policy: &Value, class: &str, member: &str) -> Result<&'static str, Refusal> {
    if member == H || class == COLD && WARM_ONLY.contains(&member) {
        return Ok(INCONCLUSIVE);
    }
    let policy = object(policy);
    let budget = if member == F {
        policy
            .and_then(|policy| object(at(policy, "f")))
            .and_then(|f| f.get("budget_ms"))
            .ok_or_else(|| Refusal::fault(text!("the policy record holds no f.budget_ms")))
    } else {
        policy
            .and_then(|policy| object(at(policy, "budgets")))
            .and_then(|budgets| object(at(budgets, class)))
            .and_then(|rows| rows.get(member))
            .ok_or_else(|| {
                Refusal::fault(text!(
                    "the policy record holds no budgets.",
                    class,
                    ".",
                    member
                ))
            })
    }?;
    Ok(if is_null(budget) {
        UNSCORED
    } else {
        INCONCLUSIVE
    })
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
