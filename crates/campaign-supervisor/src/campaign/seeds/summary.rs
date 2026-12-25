//! `campaign sweep-status --summary` reports the totals of one sweep root
//! as text lines.
//!
//! [`lines`] derives each line from the status value [`super::status`]
//! returns for the root. A zero count prints as 0, and a root without
//! `alarm`, `no_pass`, `unreached` and `no_window` prints
//! `verdict keys: none`. [`lines`] returns [`Error::Held`] when the status
//! lacks a member a line reads. A control character of a name or a rule
//! text prints as its escape, so each fact stays on the line that states
//! it.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde_json::Value;

use super::{Error, Totals};

const LISTED: usize = 8;

const VERDICTS: [&str; 4] = ["alarm", "no_pass", "unreached", "no_window"];

fn lacks(what: &str) -> Error {
    Error::Held(format!("the sweep status lacks {what}"))
}

fn member<'a>(value: &'a Value, path: &[&str]) -> Result<&'a Value, Error> {
    path.iter()
        .try_fold(value, |value, key| value.get(key))
        .ok_or_else(|| lacks(&path.join(".")))
}

fn count(value: &Value, path: &[&str]) -> Result<u64, Error> {
    member(value, path)?
        .as_u64()
        .ok_or_else(|| lacks(&format!("a count at {}", path.join("."))))
}

fn listed<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.into_iter().collect();
    if names.is_empty() {
        return String::new();
    }
    let mut text = format!(": {}", names[..names.len().min(LISTED)].join(", "));
    if names.len() > LISTED {
        let _ = write!(text, " and {} more", names.len() - LISTED);
    }
    text
}

fn names_of(value: &Value) -> Vec<&str> {
    match value {
        Value::Array(entries) => entries.iter().filter_map(Value::as_str).collect(),
        Value::Object(entries) => entries.keys().map(String::as_str).collect(),
        _ => Vec::new(),
    }
}

fn root_line(status: &Value) -> Result<String, Error> {
    let counts = member(status, &["counts"])?
        .as_object()
        .ok_or_else(|| lacks("counts"))?;
    let counts = if counts.is_empty() {
        "none".to_owned()
    } else {
        let pairs: Vec<String> = counts.iter().map(|(k, v)| format!("{k}={v}")).collect();
        pairs.join(", ")
    };
    Ok(format!(
        "root: campaign {}, counts {counts}, {} runs in {:.0} s, {} replays",
        member(status, &["campaign"])?,
        count(status, &["runs"])?,
        member(status, &["elapsed_s"])?
            .as_f64()
            .ok_or_else(|| lacks("elapsed_s"))?,
        count(status, &["replays"])?,
    ))
}

fn verdict_lines(status: &Value, out: &mut Vec<String>) {
    let carried: Vec<&str> = VERDICTS
        .into_iter()
        .filter(|key| status.get(key).is_some())
        .collect();
    if carried.is_empty() {
        out.push("verdict keys: none".to_owned());
        return;
    }
    out.push(format!("verdict keys: {}", carried.join(", ")));
    for key in carried {
        match &status[key] {
            Value::Object(rows) => {
                for (profile, entries) in rows {
                    let entries = names_of(entries);
                    out.push(format!("{key}: profile {profile}{}", listed(entries)));
                }
            }
            Value::Array(names) => {
                let names = names.iter().filter_map(Value::as_str);
                out.push(format!("{key}{}", listed(names)));
            }
            Value::String(reason) => out.push(format!("{key}: {reason}")),
            other => out.push(format!("{key}: {other}")),
        }
    }
}

fn uncredited_lines(
    status: &Value,
    profiles: &BTreeMap<String, Totals>,
    out: &mut Vec<String>,
) -> Result<(), Error> {
    let mut rules: BTreeMap<&str, (u64, usize)> = BTreeMap::new();
    for totals in profiles.values() {
        for (rule, runs) in &totals.uncredited {
            let entry = rules.entry(rule).or_default();
            entry.0 = entry.0.saturating_add(*runs);
            entry.1 += 1;
        }
    }
    let mut rules: Vec<(&str, (u64, usize))> = rules.into_iter().collect();
    rules.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(b.0)));
    out.push(format!(
        "uncredited: {} runs under {} rules",
        count(status, &["uncredited"])?,
        rules.len()
    ));
    for (rule, (runs, profiles)) in rules.iter().take(LISTED) {
        out.push(format!(
            "uncredited rule: runs {runs}, profiles {profiles}: {rule}"
        ));
    }
    if rules.len() > LISTED {
        out.push(format!(
            "uncredited rule: {} more rules",
            rules.len() - LISTED
        ));
    }
    Ok(())
}

fn history_lines(
    status: &Value,
    profiles: &BTreeMap<String, Totals>,
    out: &mut Vec<String>,
) -> Result<(), Error> {
    let total = |key: &str| count(status, &["histories", key]);
    out.push(format!(
        "histories: {} of {} ran, {} runs: {} pass, {} caught, {} missed, {} uncredited, {} suspects",
        total("ran")?,
        total("profiles")?,
        total("runs")?,
        total("pass")?,
        total("caught")?,
        total("missed")?,
        total("uncredited")?,
        total("suspects")?,
    ));
    let named = |keep: fn(&Totals) -> bool| -> Vec<&str> {
        profiles
            .iter()
            .filter(|(_, totals)| totals.history == Some(true) && keep(totals))
            .map(|(name, _)| name.as_str())
            .collect()
    };
    let unrun = named(|totals| totals.runs == 0);
    out.push(format!(
        "histories with no run: {}{}",
        unrun.len(),
        listed(unrun)
    ));
    let unearned = named(|totals| totals.runs > 0 && totals.pass == 0 && totals.caught == 0);
    out.push(format!(
        "histories with runs and none under pass or caught: {}{}",
        unearned.len(),
        listed(unearned)
    ));
    Ok(())
}

fn control_lines(
    status: &Value,
    profiles: &BTreeMap<String, Totals>,
    out: &mut Vec<String>,
) -> Result<(), Error> {
    let total = |key: &str| count(status, &["controls", key]);
    let controls = || profiles.iter().filter(|(_, totals)| totals.control);
    out.push(format!(
        "controls: {} of {} ran, {} runs: {} caught, {} missed, {} with no effect, {} other uncredited",
        controls().filter(|(_, totals)| totals.runs > 0).count(),
        total("profiles")?,
        total("runs")?,
        total("caught")?,
        total("missed")?,
        total("no_effect")?,
        total("other")?,
    ));
    let uncaught: Vec<String> = controls()
        .filter(|(_, totals)| totals.runs > 0 && totals.caught == 0)
        .map(|(name, totals)| format!("{name} (runs {})", totals.runs))
        .collect();
    out.push(format!(
        "controls with runs and none caught: {}{}",
        uncaught.len(),
        listed(uncaught.iter().map(String::as_str))
    ));
    let unrun: Vec<&str> = controls()
        .filter(|(_, totals)| totals.runs == 0)
        .map(|(name, _)| name.as_str())
        .collect();
    out.push(format!(
        "controls with no run: {}{}",
        unrun.len(),
        listed(unrun)
    ));
    Ok(())
}

fn profile_lines(status: &Value, profiles: &BTreeMap<String, Totals>, out: &mut Vec<String>) {
    let swept = profiles.iter().filter(|(_, totals)| {
        !totals.control && totals.history != Some(true) && (totals.runs > 0 || totals.next > 0)
    });
    for (name, totals) in swept {
        let uncredited = totals
            .uncredited
            .values()
            .fold(0u64, |sum, runs| sum.saturating_add(*runs));
        let mut text = format!(
            "profile {name}: {} runs, {} pass, {uncredited} uncredited, {} suspects",
            totals.runs, totals.pass, totals.suspects
        );
        let reach = status.get("reach").and_then(|reach| reach.get(name));
        if let Some(covered) = reach.and_then(|reach| reach.get("covered")) {
            let _ = write!(text, "; {covered} covered passes");
            if totals.covered > 0 && totals.reached.is_empty() {
                text.push_str(" with no event count");
            } else if let Some(zero) = reach.and_then(|reach| reach.get("zero")) {
                let zero = names_of(zero);
                let _ = write!(text, ", {} events unreached{}", zero.len(), listed(zero));
            }
            let rare = status.get("rare").and_then(|rare| rare.get(name));
            if let Some(rare) = rare.and_then(Value::as_object) {
                let few: Vec<String> = rare
                    .iter()
                    .map(|(event, runs)| format!("{event} in {runs}"))
                    .collect();
                let few = listed(few.iter().map(String::as_str));
                let _ = write!(text, ", {} required events rare{few}", rare.len());
            }
        }
        if totals.windows.is_empty() {
            text.push_str("; no crash window counted");
        } else {
            let zero: Vec<&str> = totals
                .windows
                .iter()
                .filter(|(_, cuts)| **cuts == 0)
                .map(|(window, _)| window.as_str())
                .collect();
            let _ = write!(
                text,
                "; {} crash windows, {} at zero{}",
                totals.windows.len(),
                zero.len(),
                listed(zero)
            );
        }
        out.push(text);
    }
}

fn rule_lines(
    status: &Value,
    profiles: &BTreeMap<String, Totals>,
    out: &mut Vec<String>,
) -> Result<(), Error> {
    let scopes = member(status, &["rules", "scopes"])?
        .as_object()
        .ok_or_else(|| lacks("rules.scopes"))?;
    let mut caught = Vec::new();
    for (scope, row) in scopes {
        caught.push(format!(
            "{scope} {} of {}",
            count(row, &["caught"])?,
            count(row, &["rules"])?
        ));
    }
    if caught.is_empty() {
        caught.push("no rule catalog recorded".to_owned());
    }
    out.push(format!("rule texts caught by scope: {}", caught.join(", ")));
    let line = match status.get("unlisted_uncaught") {
        Some(Value::Object(unlisted)) => {
            let by_scope: Vec<String> = unlisted
                .iter()
                .map(|(scope, texts)| format!("{scope} {}", names_of(texts).len()))
                .collect();
            format!("unlisted uncaught texts: {}", by_scope.join(", "))
        }
        Some(_) => return Err(lacks("a map at unlisted_uncaught")),
        None => {
            let histories = || {
                profiles
                    .values()
                    .filter(|totals| totals.history == Some(true))
            };
            let waiting = histories()
                .filter(|totals| totals.pass == 0 && totals.caught == 0)
                .count();
            let unmarked = profiles
                .values()
                .filter(|totals| totals.history.is_none())
                .count();
            if waiting != 0 || unmarked != 0 {
                format!(
                    "unlisted uncaught texts: not judged, {waiting} histories have no run under pass or caught and {unmarked} profiles carry no history mark"
                )
            } else if scopes.is_empty() {
                "unlisted uncaught texts: not judged, the root records no rule catalog".to_owned()
            } else {
                "unlisted uncaught texts: 0".to_owned()
            }
        }
    };
    out.push(line);
    Ok(())
}

/// The summary of the root whose status is `status`, one fact a line.
///
/// # Errors
///
/// [`lines`] returns [`Error::Held`] when `status` lacks a member a line
/// reads or `status.profiles` differs in shape from the sweep's totals.
pub(super) fn lines(status: &Value) -> Result<String, Error> {
    let profiles: BTreeMap<String, Totals> =
        serde_json::from_value(member(status, &["profiles"])?.clone())
            .map_err(|error| lacks(&format!("readable profiles: {error}")))?;
    let mut out = vec![root_line(status)?];
    verdict_lines(status, &mut out);
    let suspects = count(status, &["suspects"])?;
    let new = count(status, &["new_suspects"])?;
    out.push(format!(
        "suspects: {suspects}, {new} new, {} under known rows",
        suspects.saturating_sub(new)
    ));
    uncredited_lines(status, &profiles, &mut out)?;
    history_lines(status, &profiles, &mut out)?;
    control_lines(status, &profiles, &mut out)?;
    profile_lines(status, &profiles, &mut out);
    rule_lines(status, &profiles, &mut out)?;
    Ok(out
        .iter()
        .map(|line| crate::store::Plain(line).to_string())
        .collect::<Vec<_>>()
        .join("\n"))
}

#[cfg(test)]
#[path = "summary_tests.rs"]
mod tests;
