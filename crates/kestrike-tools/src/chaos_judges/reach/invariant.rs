//! `Reach` decides the required-event invariant on a sweep that [`sound`] accepts. The row's
//! `threshold.min_covered_passes` is the covered-pass floor at which the sweep's required-event gate is
//! armed; `threshold.min_reaching_passes` is 1.
//!
//! The verdict is broken when the status lists a profile of the scenario under `unreached` or
//! `no_pass`; held when each profile of the scenario has the floor of covered passes and a reaching
//! pass for each counter its table row requires; incomplete when a profile is under the floor and the
//! status lists none of the scenario's profiles; and invalid otherwise. A control run's row names in
//! `control.defect` the excused pair its table requires, as `requires-<event>-of-<profile>`.

use crate::json::{Object, Text};
use crate::text::text;

use super::super::core::rows::is_name;
use super::super::core::values::{count, fault, held, member, named, object, string};
use super::super::core::{
    BROKEN, Code, Evidence, Family, HELD, INCOMPLETE, Section, Verdict, distinct, minimum, reached,
    scenario_profiles,
};
use super::shared::{
    COVERAGE, ROWS, SCOPE, counter, entries, excused, excused_reached, invalid, quoted,
    quoted_name, quoted_names, reach_counts, sound,
};

pub struct Reach;

/// # Errors
///
/// `planted` returns `INVALID` for a control run whose defect is not the row's `control.defect`, a
/// label of another form than `requires-<event>-of-<profile>`, and a pair that [`excused`] lacks.
pub fn planted(
    row: &Object,
    evidence: &Evidence,
) -> Result<Option<(&'static str, &'static str)>, Verdict> {
    if evidence.live() {
        return Ok(None);
    }
    let (defect, label) = (evidence.defect(), member(held(row, "control"), "defect"));
    if string(label) != Some(&defect) {
        return Err(invalid(format!(
            "the control run's defect {} is not the row's control {}",
            quoted_name(&defect),
            quoted(label)
        )));
    }
    let id = named(held(row, "id"));
    let pair = defect.to_str().and_then(|label| {
        let rest = label.strip_prefix("requires-")?;
        let (event, profile) = rest.split_once("-of-")?;
        let lower = !event.is_empty() && event.bytes().all(|byte| byte.is_ascii_lowercase());
        (lower && is_name(profile)).then_some((event, profile))
    });
    let Some((event, profile)) = pair else {
        let tail = ": control.defect names no pair as requires-<event>-of-<profile>";
        return Err(invalid(text!(id, tail)));
    };
    let row_of = ROWS.iter().find(|row| **row == profile);
    let found =
        excused(profile).and_then(|events| events.iter().find(|excused| **excused == event));
    match (row_of, found) {
        (Some(profile), Some(event)) => Ok(Some((*profile, *event))),
        _ => {
            let pair = format!(": control.defect plants {profile}: {event}");
            let tail = ", and the committed table excuses no such pair";
            Err(invalid(text!(id, pair, tail)))
        }
    }
}

/// `disagreement` says why the profile's counts or the table contradict an `unreached` entry: the
/// profile is under the floor, a covered pass reached the event, or the table excuses it.
pub fn disagreement(reached: u64, armed: bool, required: bool) -> Option<String> {
    if !armed {
        let rule = "the profile is under the row's covered-pass floor, where the gate is not armed";
        return Some(rule.to_owned());
    }
    if reached != 0 {
        return Some(format!("{reached} covered passes reached it"));
    }
    (!required).then(|| {
        "the committed table excuses it, and the run's table requires it only in the control that \
         plants it"
            .to_owned()
    })
}

/// `listed` writes one break clause with the profile's planted event first, so a control's detail
/// starts with `unreached <profile>: <event>`.
pub fn listed(profile: &str, events: &[Text], plant: Option<(&str, &str)>) -> String {
    let first = plant
        .filter(|(planted, _)| *planted == profile)
        .map(|(_, event)| event);
    let rest = events
        .iter()
        .filter(|event| first.is_none_or(|first| **event != first));
    let named: Vec<String> = first
        .map(str::to_owned)
        .into_iter()
        .chain(rest.map(Text::to_string))
        .collect();
    format!("unreached {profile}: {}", named.join(", "))
}

impl Family for Reach {
    fn section(&self) -> Section {
        Section::Invariants
    }

    fn decide(
        &mut self,
        row: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        let sweep = sound(scenario, evidence)?;
        let id = named(held(row, "id"));
        let floor = minimum(row, "threshold", "min_covered_passes")?;
        let reaching = minimum(row, "threshold", "min_reaching_passes")?;
        if reaching != 1 {
            let stated = format!(": threshold.min_reaching_passes is {reaching}");
            let tail = ", and the gate reads one covered pass as reaching an event";
            return Err(invalid(text!(id, stated, tail)));
        }
        let stated = minimum(scenario, "load_delivery", "min_covered_per_profile")?;
        if stated != floor {
            let tail = format!(
                ": load_delivery.min_covered_per_profile is {stated}, and the row's covered-pass floor \
                 is {floor}"
            );
            return Err(invalid(text!(named(held(scenario, "id")), tail)));
        }
        let rule = string(member(held(row, "property"), "text")).filter(|rule| !rule.is_empty());
        let Some(rule) = rule else {
            return Err(invalid(text!(id, ": the row holds no property text")));
        };
        let plant = planted(row, evidence)?;
        let profiles = distinct(&scenario_profiles(scenario)?);
        if let Some(unlisted) = profiles.iter().find(|profile| excused(profile).is_none()) {
            let head = "the committed required-event table has no row for the scenario's profile ";
            return Err(invalid(format!("{head}{unlisted}")));
        }
        let counts = reach_counts(&sweep.status, &profiles)?;
        let excused_pairs = excused_reached(&counts);
        let entries = entries(&sweep.status)?;
        let mut covered = Vec::new();
        for profile in &profiles {
            let what = text!("profile ", profile);
            covered.push(count(held(entries, profile), "covered", &what)?);
        }
        for ((profile, reached), covered) in counts.iter().zip(&covered) {
            let armed = *covered >= floor;
            let events = sweep.unreached_of(profile).unwrap_or_default();
            let planted_here = plant
                .filter(|(name, _)| *name == profile.as_str())
                .map(|(_, event)| event);
            let excused_here = excused(profile).unwrap_or_default();
            let required =
                |event: &str| !excused_here.contains(&event) || planted_here == Some(event);
            for event in events {
                let at = counter(event)
                    .ok_or_else(|| fault("an unreached event is no coverage counter"))?;
                let contradiction = disagreement(reached[at], armed, required(COVERAGE[at]));
                if let Some(contradiction) = contradiction {
                    return Err(invalid(format!(
                        "the status lists {profile}: {event} under unreached, and {contradiction}"
                    )));
                }
            }
            let mut omitted = Vec::new();
            for (at, event) in COVERAGE.into_iter().enumerate() {
                let listed = events.iter().any(|listed| *listed == event);
                if required(event) && reached[at] == 0 && !listed {
                    omitted.push(event);
                }
            }
            let unshown = omitted.iter().find(|event| planted_here == Some(**event));
            if let (true, Some(unshown)) = (armed, unshown) {
                return Err(invalid(format!(
                    "the control's sweep lists no unreached entry for its planted pair {profile}: \
                     {unshown}, which no covered pass reached, so the plant shows no effect"
                )));
            }
            if armed && !omitted.is_empty() {
                return Err(invalid(format!(
                    "no covered pass of {profile} reached {}, which the committed table requires, and \
                     the status lists no unreached entry for it",
                    omitted.join(", ")
                )));
            }
        }
        let mut breaks = Vec::new();
        for profile in &profiles {
            if let Some(events) = sweep.unreached_of(profile) {
                breaks.push(listed(profile, events, plant));
            }
        }
        let unpassed = |profile: &&String| {
            let named = |name: &Text| *name == profile.as_str();
            sweep.no_pass.iter().any(named)
        };
        let unpassed = profiles.iter().filter(unpassed);
        breaks.extend(unpassed.map(|profile| format!("no_pass {profile}")));
        let shown = |(profile, event): &(&str, &str)| {
            let events = sweep.unreached_of(profile);
            events.is_some_and(|events| events.iter().any(|listed| *listed == *event))
        };
        let missing = plant
            .filter(|pair| !shown(pair))
            .map(|(profile, event)| format!("{profile}: {event}"));
        let listed_breaks = breaks.join("; ");
        if let (false, Some(missing)) = (breaks.is_empty(), &missing) {
            return Err(invalid(format!(
                "the control's sweep lists {listed_breaks} and not its planted pair {missing}, so the \
                 break is no effect of the plant"
            )));
        }
        if !breaks.is_empty() {
            let head = "; the row's property: \"";
            let detail = text!(listed_breaks, head, rule, "\"; ", excused_pairs);
            return Ok((BROKEN, detail));
        }
        if !sweep.unreached.is_empty() || !sweep.no_pass.is_empty() {
            let mut unreached: Vec<&Text> =
                sweep.unreached.iter().map(|(profile, _)| profile).collect();
            unreached.sort();
            return Err(invalid(format!(
                "campaign sweep exited {} on unreached {} and no_pass {}, which name no profile of the \
                 scenario",
                sweep.code,
                quoted_names(unreached),
                quoted_names(&sweep.no_pass)
            )));
        }
        let under = profiles.iter().zip(&covered);
        let short: Vec<String> = under
            .filter(|(_, covered)| **covered < floor)
            .map(|(profile, covered)| format!("{profile} {covered}"))
            .collect();
        if !short.is_empty() {
            let detail = format!(
                "covered passes under the row's floor of {floor}: {}, so the required-event gate was \
                 not armed for each profile; {excused_pairs}",
                short.join(", ")
            );
            return Err(Verdict::new(INCOMPLETE, detail));
        }
        if let Some(missing) = missing {
            return Err(invalid(format!(
                "the control's sweep lists no unreached entry, so its planted pair {missing} shows no \
                 effect"
            )));
        }
        let mut parts: Vec<Text> = profiles
            .iter()
            .zip(&covered)
            .map(|(profile, covered)| Text::from(format!("{profile} {covered} covered passes")))
            .collect();
        parts.extend(reached(scenario, evidence, &sweep.status)?);
        let witness = object(held(row, "witness")).and_then(|witness| witness.get("expect"));
        let witness = witness.map_or_else(Text::new, named);
        let head = format!(
            ": no unreached, no_pass or alarm; each profile has at least {floor} covered passes and, \
             for each coverage counter outside the excused pairs, a covered pass that reached it: "
        );
        let parts = Text::join("; ", &parts);
        Ok((HELD, text!(witness, head, parts, "; ", excused_pairs)))
    }

    fn scope(&self) -> Option<&'static str> {
        Some(SCOPE)
    }
}

#[cfg(test)]
#[path = "invariant_tests.rs"]
mod tests;
