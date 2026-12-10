//! A verdict rests on records that agree, a sweep that exited 0 with no verdict flag in its totals and
//! no missed run, and a run that meets its scenario row: each profile's witness minimum, a replay,
//! suspects of class violation alone, the row's reach minimums and a caught control where the root
//! holds controls.

use crate::json::{self, Object, Text, Value};
use crate::text::text;

use super::evidence::Evidence;
use super::listing::kinds;
use super::record::recorded_exit;
use super::recorded::recorded;
use super::rows::{distinct, minimum, minimum_under, scenario_profiles};
use super::values::{count, cut, fault, held, member, named, object, quoted, string};
use super::{INVALID, Verdict, identity};

/// The totals keys that [`trusted`] refuses whenever one is present. A sweep exits 1 for each of them
/// and for `no_window`, which the ordering family checks itself.
pub const SWEEP_FLAGS: [&str; 3] = ["alarm", "no_pass", "unreached"];

fn invalid(detail: impl Into<Text>) -> Verdict {
    Verdict::new(INVALID, detail)
}

fn entries(status: &Object) -> Result<&Object, Verdict> {
    object(held(status, "profiles")).ok_or_else(|| fault("the status lost its profiles"))
}

/// The smallest suspect key of `entry`, in code point order, whose class is not `violation`.
fn ended(entry: &Value) -> Result<Option<&Text>, Verdict> {
    let keys = object(member(entry, "suspect_keys"))
        .ok_or_else(|| fault("a status entry lost its suspect_keys"))?;
    let other = |key: &&Text| identity(key).0 != "violation";
    Ok(keys.iter().map(|(key, _)| key).filter(other).min())
}

/// `trusted` gives the status of a run whose records a verdict can rest on: they agree
/// ([`recorded`]), the totals carry none of [`SWEEP_FLAGS`] whatever its value, the sweep exited 0, a
/// control run swept its defect with runs, a replay, no miss and suspects of class violation alone, and
/// every entry counts zero missed runs.
///
/// The run record of `evidence` has passed [`Evidence::check`] for `scenario`, as
/// [`super::judge::judge`] checks it ahead of a family's decision. A family that judges under another
/// run record calls `check` on the original record first.
///
/// # Errors
///
/// `trusted` returns the verdict of [`recorded`], or `INVALID` for the first of those rules that fails.
pub fn trusted(scenario: &Object, evidence: &mut Evidence) -> Result<Object, Verdict> {
    let status = recorded(scenario, evidence)?;
    let code = recorded_exit(evidence)?;
    let mut flags = Object::new();
    for flag in SWEEP_FLAGS {
        if let Some(value) = status.get(flag) {
            flags.insert(flag, value.clone());
        }
    }
    if !flags.is_empty() {
        let carried: String = json::line_sorted(&Value::Object(flags))
            .chars()
            .take(300)
            .collect();
        return Err(invalid(text!("the totals carry ", carried)));
    }
    if code != 0 {
        let rule = " and its totals carry none of ";
        let detail = text!(
            "campaign sweep exited ",
            i32::from(code),
            rule,
            SWEEP_FLAGS.join(", ")
        );
        return Err(invalid(detail));
    }
    let entries = entries(&status)?;
    if !evidence.live() {
        let defect = evidence.defect();
        let swept = evidence
            .profiles()
            .iter()
            .any(|profile| defect == profile.as_str());
        let Some(entry) = entries.get_text(&defect).filter(|_| swept) else {
            let rule = " is the run's label and no swept profile";
            return Err(invalid(text!("the control ", defect, rule)));
        };
        let runs = count(entry, "runs", &defect)?;
        let replays = count(entry, "replays", &defect)?;
        let missed = count(entry, "missed", &defect)?;
        if runs == 0 || replays == 0 || missed != 0 {
            let detail = format!(
                "the control {defect} has {runs} runs, {replays} replays and {missed} missed; a valid \
                 control run has runs, a replay and no miss"
            );
            return Err(invalid(detail));
        }
        if let Some(first) = ended(entry)? {
            let class = quoted(&cut(&identity(first).0, 120));
            let rule = ": a run or replay of it ended other than by its own exit, so it is no replay \
                        of the control";
            let detail = text!(
                "the control ",
                defect,
                " has a suspect of class ",
                class,
                rule
            );
            return Err(invalid(detail));
        }
    }
    for (profile, entry) in entries.iter() {
        let missed = count(entry, "missed", &text!("profile ", profile))?;
        if missed > 0 {
            let rule = " missed runs: a control's plant met no check, or a history that declares its \
                        failure passed";
            return Err(invalid(text!(
                profile,
                " counts ",
                missed.to_string(),
                rule
            )));
        }
    }
    Ok(status)
}

/// `witnessed` gives one clause for each profile of the scenario: the profile met its witness minimum
/// (`caught` for a history that declares its failure, `covered` for a cluster profile, `pass`
/// otherwise), was replayed in a fresh process and lists suspects of class violation alone.
///
/// # Errors
///
/// `witnessed` returns `INVALID` for the first profile and rule that fails.
pub fn witnessed(
    scenario: &Object,
    evidence: &Evidence,
    status: &Object,
) -> Result<Vec<Text>, Verdict> {
    let (entries, swept) = (entries(status)?, evidence.profiles());
    let mut parts = Vec::new();
    for profile in distinct(&scenario_profiles(scenario)?) {
        let Some(entry) = entries.get(&profile).filter(|_| swept.contains(&profile)) else {
            let head = "the status holds no entry for the scenario's profile ";
            return Err(invalid(text!(head, profile)));
        };
        let kinds = kinds(evidence, status, &profile)?;
        let (field, key) = match (kinds.failing, kinds.cluster) {
            (true, _) => ("caught", "min_caught_per_profile"),
            (false, true) => ("covered", "min_covered_per_profile"),
            (false, false) => ("pass", "min_passes_per_profile"),
        };
        let what = text!("profile ", profile);
        let need = minimum(scenario, "load_delivery", key)?;
        let got = count(entry, field, &what)?;
        if got < need {
            let detail = format!(
                "minimum unmet: {profile} has {got} runs under {field}, and the row requires {need}"
            );
            return Err(invalid(detail));
        }
        let replays = count(entry, "replays", &what)?;
        if replays == 0 {
            let rule = " has no replay, so no run of it was shown to replay in a fresh process";
            return Err(invalid(text!(profile, rule)));
        }
        if let Some(first) = ended(entry)? {
            let head = " has a suspect of another class than violation: ";
            return Err(invalid(text!(profile, head, cut(first, 200))));
        }
        let part = format!("{profile} {got} {field} of {need} required, {replays} replays");
        parts.push(Text::from(part));
    }
    Ok(parts)
}

/// `reached` gives the clause of the row's reach minimums, which each cluster profile of the scenario
/// meets. A row with a fault names a reach event, and a row of link faults names `faults`, so a held run
/// of a faulted row shows the fault delivered.
///
/// # Errors
///
/// `reached` returns `INVALID` for a row whose `reach` is no object or whose fault names no kind or no
/// reach event, a row with events and no cluster profile, and a profile under a minimum.
pub fn reached(
    scenario: &Object,
    evidence: &Evidence,
    status: &Object,
) -> Result<Vec<Text>, Verdict> {
    let id = named(held(scenario, "id"));
    let empty = Value::Object(Object::new());
    let reach = object(scenario.get("reach").unwrap_or(&empty));
    let kind = string(member(held(scenario, "fault"), "kind"));
    let (Some(reach), Some(kind)) = (reach, kind) else {
        return Err(invalid(text!(
            id,
            ": reach is no object or fault names no kind"
        )));
    };
    let mut events: Vec<&Text> = reach.iter().map(|(key, _)| key).collect();
    events.retain(|key| **key != "text");
    events.sort();
    let faults = events.iter().any(|event| **event == "faults");
    if *kind != "none" && (events.is_empty() || (*kind == "link-faults" && !faults)) {
        let rule = " names no reach event the core judge counts, so no run of it shows the fault \
                    delivered";
        return Err(invalid(text!(id, ": the row's fault ", kind, rule)));
    }
    if events.is_empty() {
        return Ok(Vec::new());
    }
    let mut clusters = Vec::new();
    for profile in distinct(&scenario_profiles(scenario)?) {
        if kinds(evidence, status, &profile)?.cluster {
            clusters.push(profile);
        }
    }
    if clusters.is_empty() {
        let detail = "the row's reach names coverage events and no profile of the scenario is a \
                      cluster profile";
        return Err(invalid(detail));
    }
    let entries = entries(status)?;
    for event in &events {
        let need = minimum_under(scenario, "reach", event)?;
        for profile in &clusters {
            let entry = entries
                .get(profile)
                .ok_or_else(|| fault("the status lost a profile"))?;
            let events_of = object(member(entry, "reached"));
            let counts = events_of.and_then(|events_of| events_of.get_text(event));
            let what = text!(profile, "'s reached.", event);
            let got = count(counts.unwrap_or(&Value::Null), "runs", &what)?;
            if got < need {
                let detail = text!(
                    "reach unmet: ",
                    got.to_string(),
                    " covered passes of ",
                    profile,
                    " reached ",
                    event,
                    ", and the row requires ",
                    need.to_string()
                );
                return Err(invalid(detail));
            }
        }
    }
    Ok(vec![text!(
        "reached ",
        Text::join(", ", events.iter().copied())
    )])
}

/// `held_run` gives the detail of a valid run from the status [`trusted`] returned for it: the clauses of
/// [`witnessed`] and [`reached`], and where the root holds controls or its controls totals record runs,
/// their runs and at least one caught run. The status counts control runs for the whole root.
///
/// `status` is the status [`trusted`] returned for the same `evidence` and `scenario`.
///
/// # Errors
///
/// `held_run` returns the verdict of [`witnessed`] or [`reached`], or `INVALID` for controls without runs
/// or without a caught run.
pub fn held_run(scenario: &Object, evidence: &Evidence, status: &Object) -> Result<Text, Verdict> {
    let mut parts = witnessed(scenario, evidence, status)?;
    parts.extend(reached(scenario, evidence, status)?);
    let (totals, what) = (
        held(status, "controls"),
        Text::from("the status's controls"),
    );
    let controls = count(totals, "runs", &what)?;
    let entries = entries(status)?;
    let marked = |(_, entry): &(Text, Value)| *member(entry, "control") == Value::Bool(true);
    if controls > 0 || entries.iter().any(marked) {
        let caught = count(totals, "caught", &what)?;
        if controls == 0 {
            let detail =
                "the root holds controls of the scenario's profiles and controls.runs is 0";
            return Err(invalid(detail));
        }
        if caught == 0 {
            let detail = format!(
                "the root's {controls} control runs caught none, so no check of this build was shown to \
                 fail on a planted defect"
            );
            return Err(invalid(detail));
        }
        parts.push(Text::from(format!(
            "{controls} control runs, {caught} caught"
        )));
    }
    if !evidence.live() {
        let defect = evidence.defect();
        let entry = entries
            .get_text(&defect)
            .ok_or_else(|| fault("the status lost the control"))?;
        let (runs, replays) = (
            named(member(entry, "runs")),
            named(member(entry, "replays")),
        );
        let clause = text!(
            "control ",
            defect,
            " ",
            runs,
            " runs, ",
            replays,
            " replays, none missed"
        );
        parts.push(clause);
    }
    Ok(text!("valid: ", Text::join("; ", &parts)))
}

/// `validity` checks the run record of `evidence` against `scenario` ([`Evidence::check`]) ahead of
/// [`trusted`] and [`held_run`], so a call outside a judge's run rests on a checked record too.
///
/// # Errors
///
/// `validity` returns `INCOMPLETE` when the first failing rule in [`Evidence::check`] finds that the
/// run lacks a completion mark, was stopped, or has a sweep exit that `recorded_exit` classifies as
/// incomplete. A run that fails another rule gets that rule's verdict.
pub fn validity(scenario: &Object, evidence: &mut Evidence) -> Result<Text, Verdict> {
    evidence.check(scenario)?;
    let status = trusted(scenario, evidence)?;
    held_run(scenario, evidence, &status)
}

#[cfg(test)]
#[path = "verdicts_tests.rs"]
mod tests;
