//! `Reach` decides the required-event invariant on a sweep that [`sound`] accepts. The row's
//! `threshold.min_covered_passes` is the covered-pass floor at which the sweep's required-event gate is
//! armed; `threshold.min_reaching_passes` is 1.
//!
//! `decide` returns the first applicable verdict. Invalid: a malformed row, a control label that fails
//! to match `requires-<event>-of-<profile>`, a scenario profile without a table row, an `unreached`
//! entry that the profile's counts or the table contradict, and a required event with no reaching
//! pass that the status of a profile at the floor does not list. Broken: the status lists a profile
//! of the scenario under `unreached` or `no_pass`, and in a control it lists the planted pair.
//! Invalid: a reach key names only profiles outside the scenario. Incomplete: a profile of the
//! scenario is under the floor. Invalid: a control's sweep lists no planted pair. Held otherwise.

use crate::json::{Object, Text};
use crate::python::str_3_9 as named;
use crate::text::text;

use super::super::core::rows::is_name;
use super::super::core::values::{Count, count, fault, held, member, object, string};
use super::super::core::{
    BROKEN, Code, Evidence, Family, HELD, INCOMPLETE, Section, Verdict, distinct, minimum, reached,
    scenario_profiles,
};
use super::shared::{
    COVERAGE, SCOPE, counter, entries, excused, excused_reached, invalid, quoted, quoted_name,
    quoted_names, reach_counts, sound,
};

/// The judge of the required-event invariant on a run of a scenario that lists it.
pub struct Reach;

/// The profile and the event of the excused pair that a control's table requires.
type Plant = Option<(&'static str, &'static str)>;

/// `planted` reads the row's `control.defect` label, `requires-<event>-of-<profile>`, and gives the
/// pair as `(profile, event)` in the table's own names. A live run gives `None`.
///
/// # Errors
///
/// `planted` returns `INVALID` for a control run whose defect is not the row's `control.defect`, a
/// label of another form than `requires-<event>-of-<profile>`, and a pair that [`excused`] lacks.
fn planted(row: &Object, evidence: &Evidence) -> Result<Plant, Verdict> {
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
    let found = excused(profile).and_then(|(name, events)| {
        let event = events.iter().find(|excused| **excused == event)?;
        Some((name, *event))
    });
    found.map(Some).ok_or_else(|| {
        let pair = format!(": control.defect plants {profile}: {event}");
        let tail = ", and the committed table excuses no such pair";
        invalid(text!(id, pair, tail))
    })
}

/// `disagreement` says why the profile's counts or the table contradict an `unreached` entry: the
/// profile is under the floor, a covered pass reached the event, or the table excuses it.
fn disagreement(reached: &Count, armed: bool, required: bool) -> Option<String> {
    if !armed {
        let rule = "the profile is under the row's covered-pass floor, where the gate is not armed";
        return Some(rule.to_owned());
    }
    if *reached != 0 {
        return Some(format!("{reached} covered passes reached it"));
    }
    (!required).then(|| {
        "the committed table excuses it, and the run's table requires it only in the control that \
         plants it"
            .to_owned()
    })
}

/// `listed` writes one break clause. Where `plant` names `profile`, the clause opens with the planted
/// event, whether or not `events` holds it, so a control's detail starts with
/// `unreached <profile>: <event>`.
fn listed(profile: &str, events: &[Text], plant: Plant) -> String {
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

/// One profile of the scenario with the counts the decision reads. `armed` holds where `covered` is
/// at least the row's floor.
struct Swept<'a> {
    name: &'a str,
    reached: &'a [Count; COVERAGE.len()],
    covered: Count,
    armed: bool,
}

/// `agreement` holds the `unreached` events the status lists for one profile to that profile's counts
/// and to its row of the table, which requires `planted` beside the events it does not excuse.
///
/// # Errors
///
/// `agreement` returns `INVALID` for a listed event that [`disagreement`] contradicts and, for an
/// armed profile, for a required event with zero reaching passes that `events` lacks.
fn agreement(profile: &Swept<'_>, events: &[Text], planted: Option<&str>) -> Result<(), Verdict> {
    let name = profile.name;
    let excused_here = excused(name).map_or(&[][..], |(_, events)| events);
    let required = |event: &str| !excused_here.contains(&event) || planted == Some(event);
    for event in events {
        let at =
            counter(event).ok_or_else(|| fault("an unreached event is no coverage counter"))?;
        let contradiction =
            disagreement(&profile.reached[at], profile.armed, required(COVERAGE[at]));
        if let Some(contradiction) = contradiction {
            return Err(invalid(format!(
                "the status lists {name}: {event} under unreached, and {contradiction}"
            )));
        }
    }
    if !profile.armed {
        return Ok(());
    }
    let mut omitted = Vec::new();
    for (at, event) in COVERAGE.into_iter().enumerate() {
        let listed = events.iter().any(|listed| *listed == event);
        if required(event) && profile.reached[at] == 0 && !listed {
            omitted.push(event);
        }
    }
    if let Some(unshown) = omitted.iter().find(|event| planted == Some(**event)) {
        return Err(invalid(format!(
            "the control's sweep lists no unreached entry for its planted pair {name}: {unshown}, \
             which no covered pass reached, so the plant shows no effect"
        )));
    }
    if !omitted.is_empty() {
        return Err(invalid(format!(
            "no covered pass of {name} reached {}, which the committed table requires, and the status \
             lists no unreached entry for it",
            omitted.join(", ")
        )));
    }
    Ok(())
}

impl Family for Reach {
    fn section(&self) -> Section {
        Section::Invariants
    }

    /// `chaos/judges/reach/reach.py` first calls `Evidence.status` at depth 5 of the interpreter's call
    /// stack, so it reads a sweep status of 989 nested arrays.
    fn status_frame(&self) -> usize {
        5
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
        let names = distinct(&scenario_profiles(scenario)?);
        if let Some(unlisted) = names.iter().find(|name| excused(name).is_none()) {
            let head = "the committed required-event table has no row for the scenario's profile ";
            return Err(invalid(format!("{head}{unlisted}")));
        }
        let counts = reach_counts(&sweep.status, &names)?;
        let excused_pairs = excused_reached(&counts);
        let entries = entries(&sweep.status)?;
        let mut profiles = Vec::new();
        for (name, reached) in &counts {
            let what = text!("profile ", name);
            let covered = count(held(entries, name), "covered", &what)?;
            let armed = covered >= floor;
            profiles.push(Swept {
                name,
                reached,
                covered,
                armed,
            });
        }
        for profile in &profiles {
            let events = sweep.unreached_of(profile.name).unwrap_or_default();
            let planted_here = plant.filter(|(name, _)| *name == profile.name);
            agreement(profile, events, planted_here.map(|(_, event)| event))?;
        }
        let mut breaks = Vec::new();
        for profile in &profiles {
            if let Some(events) = sweep.unreached_of(profile.name) {
                breaks.push(listed(profile.name, events, plant));
            }
        }
        for profile in &profiles {
            if sweep.no_pass.iter().any(|name| *name == profile.name) {
                breaks.push(format!("no_pass {}", profile.name));
            }
        }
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
        let short: Vec<String> = profiles
            .iter()
            .filter(|profile| !profile.armed)
            .map(|profile| format!("{} {}", profile.name, profile.covered))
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
        let covered = |profile: &Swept<'_>| {
            Text::from(format!(
                "{} {} covered passes",
                profile.name, profile.covered
            ))
        };
        let mut parts: Vec<Text> = profiles.iter().map(covered).collect();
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
