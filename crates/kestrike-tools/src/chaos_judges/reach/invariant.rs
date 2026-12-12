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

use super::super::ordering::storage::{formatted, joined, slots, write};
use crate::json::{Object, Text};
use crate::text::try_text;
use std::borrow::Cow;

use super::super::core::rows::is_name;
use super::super::core::values::{Count, count, fault, held, member, object, string, try_named};
use super::super::core::{
    BROKEN, Code, Evidence, Family, HELD, INCOMPLETE, Section, Verdict, minimum, reached,
    scenario_profiles, try_distinct,
};
use super::shared::{
    COVERAGE, FRAMES, SCOPE, counter, entries, excused, excused_reached, invalid, quoted,
    quoted_name, quoted_names, reach_counts, sound,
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
    let (defect, label) = (
        evidence.try_defect()?,
        member(held(row, "control"), "defect"),
    );
    if string(label) != Some(&defect) {
        return Err(invalid(formatted(format_args!(
            "the control run's defect {} is not the row's control {}",
            quoted_name(&defect)?,
            quoted(label)?
        ))?));
    }
    let id = try_named(held(row, "id"))?;
    let pair = defect.to_str().and_then(|label| {
        let rest = label.strip_prefix("requires-")?;
        let (event, profile) = rest.split_once("-of-")?;
        let lower = !event.is_empty() && event.bytes().all(|byte| byte.is_ascii_lowercase());
        (lower && is_name(profile)).then_some((event, profile))
    });
    let Some((event, profile)) = pair else {
        let tail = ": control.defect names no pair as requires-<event>-of-<profile>";
        return Err(invalid(try_text!(id, tail)?));
    };
    let found = excused(profile).and_then(|(name, events)| {
        let event = events.iter().find(|excused| **excused == event)?;
        Some((name, *event))
    });
    if found.is_none() {
        let pair = formatted(format_args!(": control.defect plants {profile}: {event}"))?;
        let tail = ", and the committed table excuses no such pair";
        return Err(invalid(try_text!(id, pair, tail)?));
    }
    Ok(found)
}

/// `disagreement` says why the profile's counts or the table contradict an `unreached` entry: the
/// profile is under the floor, a covered pass reached the event, or the table excuses it.
fn disagreement(
    reached: &Count,
    armed: bool,
    required: bool,
) -> Result<Option<Cow<'static, str>>, Verdict> {
    if !armed {
        let rule = "the profile is under the row's covered-pass floor, where the gate is not armed";
        return Ok(Some(Cow::Borrowed(rule)));
    }
    if *reached != 0 {
        return Ok(Some(Cow::Owned(formatted(format_args!(
            "{reached} covered passes reached it"
        ))?)));
    }
    Ok((!required).then_some(Cow::Borrowed(
        "the committed table excuses it, and the run's table requires it only in the control that \
         plants it",
    )))
}

/// `listed` writes one break clause. Where `plant` names `profile`, the clause opens with the planted
/// event, whether or not `events` holds it, so a control's detail starts with
/// `unreached <profile>: <event>`.
fn listed(profile: &str, events: &[Text], plant: Plant) -> Result<String, Verdict> {
    let first = plant
        .filter(|(planted, _)| *planted == profile)
        .map(|(_, event)| event);
    let rest = events
        .iter()
        .filter(|event| first.is_none_or(|first| **event != first));
    let mut out = formatted(format_args!("unreached {profile}: "))?;
    let mut separator = "";
    if let Some(event) = first {
        write(&mut out, format_args!("{event}"))?;
        separator = ", ";
    }
    for event in rest {
        write(&mut out, format_args!("{separator}{event}"))?;
        separator = ", ";
    }
    Ok(out)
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
            disagreement(&profile.reached[at], profile.armed, required(COVERAGE[at]))?;
        if let Some(contradiction) = contradiction {
            return Err(invalid(formatted(format_args!(
                "the status lists {name}: {event} under unreached, and {contradiction}"
            ))?));
        }
    }
    if !profile.armed {
        return Ok(());
    }
    let mut omitted = slots(COVERAGE.len())?;
    for (at, event) in COVERAGE.into_iter().enumerate() {
        let listed = events.iter().any(|listed| *listed == event);
        if required(event) && profile.reached[at] == 0 && !listed {
            omitted.push(event);
        }
    }
    if let Some(unshown) = omitted.iter().find(|event| planted == Some(**event)) {
        return Err(invalid(formatted(format_args!(
            "the control's sweep lists no unreached entry for its planted pair {name}: {unshown}, \
             which no covered pass reached, so the plant shows no effect"
        ))?));
    }
    if !omitted.is_empty() {
        return Err(invalid(formatted(format_args!(
            "no covered pass of {name} reached {}, which the committed table requires, and the status \
             lists no unreached entry for it",
            joined(", ", &omitted)?
        ))?));
    }
    Ok(())
}

impl Family for Reach {
    fn section(&self) -> Section {
        Section::Invariants
    }

    fn frames(&self) -> super::super::core::Frames {
        FRAMES
    }

    fn decide(
        &mut self,
        row: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        let sweep = sound(scenario, evidence)?;
        let id = try_named(held(row, "id"))?;
        let floor = minimum(row, "threshold", "min_covered_passes")?;
        let reaching = minimum(row, "threshold", "min_reaching_passes")?;
        if reaching != 1 {
            let stated = formatted(format_args!(
                ": threshold.min_reaching_passes is {reaching}"
            ))?;
            let tail = ", and the gate reads one covered pass as reaching an event";
            return Err(invalid(try_text!(id, stated, tail)?));
        }
        let stated = minimum(scenario, "load_delivery", "min_covered_per_profile")?;
        if stated != floor {
            let tail = formatted(format_args!(
                ": load_delivery.min_covered_per_profile is {stated}, and the row's covered-pass floor \
                 is {floor}"
            ))?;
            let id = try_named(held(scenario, "id"))?;
            return Err(invalid(try_text!(id, tail)?));
        }
        let rule = string(member(held(row, "property"), "text")).filter(|rule| !rule.is_empty());
        let Some(rule) = rule else {
            return Err(invalid(try_text!(id, ": the row holds no property text")?));
        };
        let plant = planted(row, evidence)?;
        let names = try_distinct(&scenario_profiles(scenario)?)?;
        if let Some(unlisted) = names.iter().find(|name| excused(name).is_none()) {
            let head = "the committed required-event table has no row for the scenario's profile ";
            return Err(invalid(formatted(format_args!("{head}{unlisted}"))?));
        }
        let counts = reach_counts(&sweep.status, &names)?;
        let excused_pairs = excused_reached(&counts)?;
        let entries = entries(&sweep.status)?;
        let mut profiles = slots(counts.len())?;
        for (name, reached) in &counts {
            let what = try_text!("profile ", name)?;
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
        let mut listed_breaks = String::new();
        for profile in &profiles {
            if let Some(events) = sweep.unreached_of(profile.name) {
                let sep = if listed_breaks.is_empty() { "" } else { "; " };
                write(
                    &mut listed_breaks,
                    format_args!("{sep}{}", listed(profile.name, events, plant)?),
                )?;
            }
        }
        for profile in &profiles {
            if sweep.no_pass.iter().any(|name| *name == profile.name) {
                let sep = if listed_breaks.is_empty() { "" } else { "; " };
                write(
                    &mut listed_breaks,
                    format_args!("{sep}no_pass {}", profile.name),
                )?;
            }
        }
        let shown = |(profile, event): &(&str, &str)| {
            let events = sweep.unreached_of(profile);
            events.is_some_and(|events| events.iter().any(|listed| *listed == *event))
        };
        let missing = plant
            .filter(|pair| !shown(pair))
            .map(|(profile, event)| formatted(format_args!("{profile}: {event}")))
            .transpose()?;
        if let (false, Some(missing)) = (listed_breaks.is_empty(), &missing) {
            return Err(invalid(formatted(format_args!(
                "the control's sweep lists {listed_breaks} and not its planted pair {missing}, so the \
                 break is no effect of the plant"
            ))?));
        }
        if !listed_breaks.is_empty() {
            let head = "; the row's property: \"";
            let detail = try_text!(listed_breaks, head, rule, "\"; ", excused_pairs)?;
            return Ok((BROKEN, detail));
        }
        if !sweep.unreached.is_empty() || !sweep.no_pass.is_empty() {
            let mut unreached = slots(sweep.unreached.len())?;
            unreached.extend(sweep.unreached.iter().map(|(profile, _)| profile));
            unreached.sort_unstable();
            return Err(invalid(formatted(format_args!(
                "campaign sweep exited {} on unreached {} and no_pass {}, which name no profile of the \
                 scenario",
                sweep.code,
                quoted_names(unreached)?,
                quoted_names(&sweep.no_pass)?
            ))?));
        }
        let mut short = String::new();
        for profile in profiles.iter().filter(|profile| !profile.armed) {
            let sep = if short.is_empty() { "" } else { ", " };
            write(
                &mut short,
                format_args!("{sep}{} {}", profile.name, profile.covered),
            )?;
        }
        if !short.is_empty() {
            let detail = formatted(format_args!(
                "covered passes under the row's floor of {floor}: {short}, so the required-event gate was \
                 not armed for each profile; {excused_pairs}"
            ))?;
            return Err(Verdict::new(INCOMPLETE, detail));
        }
        if let Some(missing) = missing {
            return Err(invalid(formatted(format_args!(
                "the control's sweep lists no unreached entry, so its planted pair {missing} shows no \
                 effect"
            ))?));
        }
        let mut parts = Text::new();
        for profile in profiles {
            if !parts.is_empty() {
                parts.try_push_str("; ")?;
            }
            let covered = formatted(format_args!(
                "{} {} covered passes",
                profile.name, profile.covered
            ))?;
            parts.try_push_str(&covered)?;
        }
        for part in reached(scenario, evidence, &sweep.status)? {
            parts.try_push_str("; ")?;
            parts.try_push_text(&part)?;
        }
        let witness = object(held(row, "witness")).and_then(|witness| witness.get("expect"));
        let witness = witness.map(try_named).transpose()?.unwrap_or_default();
        let head = formatted(format_args!(
            ": no unreached, no_pass or alarm; each profile has at least {floor} covered passes and, \
             for each coverage counter outside the excused pairs, a covered pass that reached it: "
        ))?;
        Ok((HELD, try_text!(witness, head, parts, "; ", excused_pairs)?))
    }

    fn scope(&self) -> Option<&'static str> {
        Some(SCOPE)
    }
}

#[cfg(test)]
#[path = "invariant_tests.rs"]
mod tests;
