//! The module reports differences between a guest run's host and guest settings and the conditions
//! recorded in its measurement.

use crate::json::{Object, Value};
use crate::python::{equal, repr, same};
use crate::text::{Text, text};

use super::fault::Fault;
use super::measurement::{Basis, GUEST_RESOURCES, Kinds, positive};

/// `host_gaps` returns up to three sentences, in this order: the run's `machine` differs from the
/// measured host's, its `runner` falls outside the measured `runners`, its `accel` differs from the
/// measured one. An absent member of `host` reads as `None`.
///
/// # Errors
///
/// `host_gaps` returns [`Fault::Shape`] if the basis's `host` is not a record, lacks `machine` or
/// `accel`, or has a missing or non-list `runners` field. It checks the record, then `machine`, then
/// `runners`, then `accel`, and returns the fault of the first that fails.
pub fn host_gaps(basis: &Basis<'_>, host: &Object) -> Result<Vec<Text>, Fault> {
    let measured = basis.member("host");
    let Value::Object(taken) = measured else {
        return Err(Fault::shape(
            "the measurement's host",
            Some(measured),
            "a record",
        ));
    };
    let machine = taken
        .get("machine")
        .ok_or_else(|| Fault::shape("the measurement's host.machine", None, "a value"))?;
    let runners = taken.get("runners");
    let Some(listed @ Value::Array(names)) = runners else {
        return Err(Fault::shape(
            "the measurement's host.runners",
            runners,
            "a list",
        ));
    };
    let accel = taken
        .get("accel")
        .ok_or_else(|| Fault::shape("the measurement's host.accel", None, "a value"))?;
    let null = Value::Null;
    let run = |key: &str| host.get(key).unwrap_or(&null);
    let (run_machine, runner, run_accel) = (run("machine"), run("runner"), run("accel"));
    let mut gaps = Vec::new();
    if !equal(machine, run_machine) {
        gaps.push(text!(
            "the measurement was taken on machine ",
            repr(machine),
            ", this run is on ",
            repr(run_machine)
        ));
    }
    if !names.iter().any(|name| same(name, runner)) {
        gaps.push(text!(
            "the measurement was taken on runners ",
            repr(listed),
            ", this run is on ",
            repr(runner)
        ));
    }
    if !equal(accel, run_accel) {
        gaps.push(text!(
            "the measurement was taken under accelerator ",
            repr(accel),
            ", this run is under ",
            repr(run_accel)
        ));
    }
    Ok(gaps)
}

/// `guest_resource_gaps` returns one sentence for each resource whose value in `resources` fails the
/// positive-integer check or differs from the measured `guest` value. Sentences follow
/// [`GUEST_RESOURCES`] order. The measured seconds and memory hold for the guest's cpus, memory and
/// backing they were measured under, so a run under other values has no basis in them. If `measured`
/// lacks a `guest` record or `resources` is not a record, `guest_resource_gaps` returns only
/// `the measured or actual guest resources are missing`.
pub fn guest_resource_gaps(measured: &Value, resources: &Value) -> Vec<Text> {
    let expected = match measured {
        Value::Object(measured) => measured.get("guest"),
        _ => None,
    };
    let (Some(Value::Object(expected)), Value::Object(resources)) = (expected, resources) else {
        return vec![Text::from(
            "the measured or actual guest resources are missing",
        )];
    };
    let null = Value::Null;
    GUEST_RESOURCES
        .iter()
        .filter_map(|key| {
            let found = resources.get(key).unwrap_or(&null);
            let wanted = expected.get(key).unwrap_or(&null);
            (!positive(found, Kinds::Integers) || !equal(found, wanted)).then(|| {
                text!(
                    "guest ",
                    *key,
                    " ",
                    repr(found),
                    " differs from measured ",
                    repr(wanted)
                )
            })
        })
        .collect()
}
