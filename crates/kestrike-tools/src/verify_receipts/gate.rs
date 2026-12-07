//! Compare job states to the event policy. A missing job and a job with a missing
//! result both have state null in a refusal.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;

use super::policy::{
    ADVISORY_JOBS, ADVISORY_RESULTS, EVENT_HEAVY, FAST_JOBS, HEAVY_JOBS, PENDING_JOBS,
    PULL_REQUEST_ACTIONS, selected_jobs,
};
use super::report::{Output, Refusal, string};
use super::results;
use crate::json::{Object, Text, Value};
use crate::{python, text::text};

fn unsupported(reason: String) -> Output {
    Output::report(
        vec![Refusal {
            code: "unsupported-event",
            record: Value::Null,
            reason: reason.into(),
        }],
        Object::new(),
    )
}

pub(super) fn judge(
    event: Option<&OsStr>,
    action: Option<&OsStr>,
    results: Option<&[u8]>,
) -> Output {
    let Some(bytes) = results else {
        return Output::crash("KeyError: 'RESULTS'".into());
    };
    let Some(&(event, heavy)) = EVENT_HEAVY
        .iter()
        .find(|(name, _)| event == Some(OsStr::new(name)))
    else {
        let word = event.map_or_else(|| "None".into(), |s| Text::from_os(s).repr());
        return unsupported(format!("unsupported CI event {word}"));
    };
    let action = action.unwrap_or_default();
    if event == "pull_request" && !PULL_REQUEST_ACTIONS.iter().any(|a| action == *a) {
        return unsupported(format!(
            "unsupported pull request action {}",
            Text::from_os(action).repr()
        ));
    }
    match results::jobs(bytes) {
        Ok(jobs) => lanes(event, heavy, jobs),
        Err(output) => output,
    }
}

fn lanes(event: &str, heavy: bool, jobs: Object) -> Output {
    let selected: HashSet<_> = selected_jobs(heavy).collect();
    let mut expected = Object::new();
    let mut actual = Object::new();
    let mut pending = Object::new();
    for &(name, reason) in PENDING_JOBS {
        pending.insert(name, string(reason));
    }
    let mut states = BTreeMap::new();
    for name in FAST_JOBS
        .iter()
        .chain(HEAVY_JOBS)
        .copied()
        .chain(PENDING_JOBS.iter().map(|&(n, _)| n))
    {
        let state = if selected.contains(name) {
            "success"
        } else {
            "skipped"
        };
        expected.insert(name, string(state));
        states.insert(Text::from(name), (Some(state), None));
    }
    for (name, member) in jobs.into_members() {
        let result = match member {
            Value::Object(mut row) => row.remove("result"),
            _ => None,
        };
        states.entry(name).or_default().1 = Some(result.unwrap_or(Value::Null));
    }
    let mut refused = vec![];
    for (name, (want, present)) in states {
        let result = present.as_ref().unwrap_or(&Value::Null);
        // Policy jobs require a hashable state; an unlisted job gets a refusal for any value.
        if want.is_some() && matches!(result, Value::Object(_) | Value::Array(_)) {
            return Output::ended(format_args!(
                "unhashable result of type '{}'",
                python::type_name(result)
            ));
        }
        let admissible = match (want, result) {
            (Some(_), Value::String(s))
                if name
                    .to_str()
                    .is_some_and(|n| selected.contains(n) && ADVISORY_JOBS.contains(&n)) =>
            {
                s.to_str().is_some_and(|r| ADVISORY_RESULTS.contains(&r))
            }
            (Some(expected), Value::String(s)) => s == &expected,
            _ => false,
        };
        if !admissible {
            let need = want.map_or_else(|| "None".into(), |s| Text::from(s).repr());
            let reason = text!(
                name,
                " is ",
                python::repr(result),
                ", the ",
                event,
                " policy needs ",
                need
            );
            refused.push(Refusal {
                code: "lane-result",
                record: Value::String(name.clone()),
                reason,
            });
        }
        if let Some(result) = present {
            actual.insert(name, result);
        }
    }
    let mut extra = Object::new();
    extra.insert("event", string(event));
    extra.insert("expected", Value::Object(expected));
    extra.insert("actual", Value::Object(actual));
    extra.insert("pending", Value::Object(pending));
    Output::report(refused, extra)
}
