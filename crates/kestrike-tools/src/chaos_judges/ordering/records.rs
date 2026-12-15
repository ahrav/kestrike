//! The record checks both ordering judges make beside the core's: the swept profiles are the scenario's
//! controls, each a control in the worker's listing and in the status; every other profile that ran is
//! a history the status's totals count; each control's run range, runs, build, campaign and counts
//! agree across the run record, the status and the history; and the control totals and the alarm equal
//! what the entries call for.

use super::storage::{formatted, joined, push, put, slots, write};
use crate::chaos_judges::core::forms::identity_class_is;
use crate::text::try_text;

use crate::chaos_judges::core::values::{
    Count, count, counted, fault, held, member, object, string, try_cut, try_natural, try_quoted,
    try_shown as shown,
};
use crate::chaos_judges::core::{
    Evidence, INVALID, SWEEP_FLAGS, Verdict, kinds, scenario_profiles, try_distinct,
};
use crate::json::{Object, Text, Value};
use crate::python;

/// The suspect classes of a missed control run.
pub const MISSED: [&str; 2] = ["control passed", "control met no check"];

/// The `uncredited` key of a control run whose plant took no effect.
pub const NO_EFFECT: &str = "unsuccessful: the control's plant took no effect";
/// The totals keys that give a sweep its exit 1: each of [`SWEEP_FLAGS`], then `no_window`.
pub const FLAGS: [&str; SWEEP_FLAGS.len() + 1] = {
    let mut flags = ["no_window"; SWEEP_FLAGS.len() + 1];
    let mut at = 0;
    while at < SWEEP_FLAGS.len() {
        flags[at] = SWEEP_FLAGS[at];
        at += 1;
    }
    flags
};

fn invalid(detail: Text) -> Verdict {
    Verdict::new(INVALID, detail)
}

fn entries(status: &Object) -> Result<&Object, Verdict> {
    object(held(status, "profiles")).ok_or_else(|| fault("the status lost its profiles"))
}

pub fn listed<'a>(names: impl IntoIterator<Item = &'a Text>) -> Result<String, Verdict> {
    let mut out = String::new();
    write(&mut out, format_args!("["))?;
    for (at, name) in names.into_iter().enumerate() {
        let sep = if at == 0 { "" } else { ", " };
        write(&mut out, format_args!("{sep}{}", try_quoted(name)?))?;
    }
    write(&mut out, format_args!("]"))?;
    Ok(out)
}

/// The names in `FLAGS` are plain ASCII identifiers.
pub(super) fn flag_detail(flags: &[&str]) -> Result<String, Verdict> {
    if flags.is_empty() {
        return formatted(format_args!("[]"));
    }
    formatted(format_args!("['{}']", joined("', '", flags)?))
}

/// `flags` gives the keys of [`FLAGS`] that the status's totals carry, whatever their values, in code
/// point order.
pub fn flags(status: &Object) -> Result<Vec<&'static str>, Verdict> {
    let mut carried = Vec::new();
    for name in FLAGS {
        if status.get(name).is_some() {
            push(&mut carried, name)?;
        }
    }
    carried.sort_unstable();
    Ok(carried)
}

/// `controls` gives the scenario's sweep list once the run swept exactly those profiles, each is a
/// control in the listing and the status with `history` and `failing_history` markers that agree with
/// its listing line ([`kinds`]), every other profile that ran is marked a history and no control, and
/// the status's `histories` totals equal the number of profiles so marked, the number of them with runs
/// and the sum of their runs, capped at 2^64 - 1. The run record lists the swept profiles alone, so an
/// unswept profile's history marker is the status's own word, held to those totals.
///
/// The evidence has passed [`Evidence::check`], which holds the run record's profile list to names.
///
/// # Errors
///
/// `controls` returns `INVALID` for the first of those rules that fails, for a `runs` or a `histories`
/// member that is no count, and for a `next` that is no count on an entry without runs that is no
/// history. It passes on the verdict of [`scenario_profiles`] and of [`kinds`].
pub fn controls(
    scenario: &Object,
    evidence: &Evidence,
    status: &Object,
) -> Result<Vec<String>, Verdict> {
    let names = scenario_profiles(scenario)?;
    fn texts<'a>(names: impl Iterator<Item = &'a String>) -> Result<Vec<Text>, Verdict> {
        let mut items = slots(names.size_hint().0)?;
        for name in names {
            let mut text = Text::new();
            text.try_push_str(name)?;
            push(&mut items, text)?;
        }
        Ok(items)
    }
    let swept = evidence.try_profiles()?;
    fn sorted(names: &[String]) -> Result<Vec<&String>, Verdict> {
        let mut order = slots(names.len())?;
        order.extend(names);
        order.sort_unstable();
        Ok(order)
    }
    let sorted_swept = sorted(&swept)?;
    let sorted_names = sorted(&names)?;
    if sorted_swept != sorted_names {
        let (swept, names) = (
            listed(&texts(swept.iter())?)?,
            listed(&texts(names.iter())?)?,
        );
        let detail = try_text!(
            "run.json records the swept profiles ",
            swept,
            ", and the scenario sweeps ",
            names
        )?;
        return Err(invalid(try_cut(&detail, 600)?));
    }
    let entries = entries(status)?;
    for name in &names {
        let (entry, line) = (
            held(entries, name),
            member(evidence.field("listing")?, name),
        );
        if object(entry).is_none() {
            let head = "the status holds no entry for the scenario's control ";
            return Err(invalid(try_text!(head, name)?));
        }
        let control = string(member(line, "class")).is_some_and(|class| *class == "control");
        if object(line).is_none() || !control {
            let line = shown(line)?;
            let detail = try_text!(
                "run.json's listing does not list ",
                name,
                " as a control: ",
                line
            )?;
            return Err(invalid(try_cut(&detail, 300)?));
        }
        if *member(entry, "control") != Value::Bool(true) {
            let marker = shown(member(entry, "control"))?;
            let detail = try_text!(
                "the status does not count ",
                name,
                " as a control: control ",
                marker
            )?;
            return Err(invalid(try_cut(&detail, 300)?));
        }
        kinds(evidence, status, name)?;
    }
    let mut runs = slots(entries.len())?;
    for (profile, entry) in entries.iter().filter(|(_, entry)| object(entry).is_some()) {
        runs.push((
            profile,
            entry,
            count(entry, "runs", &try_text!("profile ", profile)?)?,
        ));
    }
    let history = |entry: &Value| {
        *member(entry, "history") == Value::Bool(true)
            && *member(entry, "control") == Value::Bool(false)
    };
    let mut ran = Vec::new();
    let mut outside = false;
    for (profile, entry, runs) in runs.iter().filter(|(_, entry, _)| !history(entry)) {
        if *runs > 0 || count(entry, "next", &try_text!("profile ", *profile)?)? > 0 {
            outside |= profile.to_str().is_none_or(|s| {
                sorted_names
                    .binary_search_by(|name| name.as_str().cmp(s))
                    .is_err()
            });
            push(&mut ran, *profile)?;
        }
    }
    if outside {
        let named = texts(names.iter())?;
        for name in &named {
            push(&mut ran, name)?;
        }
        ran.sort_unstable();
        ran.dedup();
        let (ran, swept) = (listed(ran)?, listed(&texts(sorted_swept.into_iter())?)?);
        let detail = try_text!(
            "scope: the status shows the profiles ",
            ran,
            " ran, and run.json records ",
            swept
        )?;
        return Err(invalid(try_cut(&detail, 600)?));
    }
    let what = try_text!("the status's histories")?;
    let totals = held(status, "histories");
    let reported = [
        count(totals, "profiles", &what)?,
        count(totals, "ran", &what)?,
        count(totals, "runs", &what)?,
    ];
    let mut summed = [0_u64; 3];
    for (_, entry, runs) in runs {
        if history(entry) {
            summed[0] += 1;
            summed[1] += u64::from(runs > 0);
            summed[2] = summed[2].saturating_add(runs.capped());
        }
    }
    if reported != summed {
        let detail = formatted(format_args!(
            "scope: the status's histories count {} profiles, {} with runs and {} runs, and its entries \
             marked as histories hold {}, {} and {}",
            reported[0], reported[1], reported[2], summed[0], summed[1], summed[2]
        ))?;
        return Err(Verdict::new(INVALID, detail));
    }
    Ok(names)
}

/// `span` reads a run range: an object of exactly `first` and `next`, each a run number.
fn span(value: &Value, what: &Text) -> Result<Object, Verdict> {
    let pair = |span: &&Object| {
        span.len() == 2 && span.get("first").is_some() && span.get("next").is_some()
    };
    if object(value).filter(pair).is_none() {
        let rule = ", which is no pair of run numbers first and next";
        let shown = shown(value)?;
        return Err(invalid(try_cut(
            &try_text!("scope: ", what, " is ", shown, rule)?,
            600,
        )?));
    }
    let what = try_text!("scope: ", what)?;
    range(
        &count(value, "first", &what)?,
        &count(value, "next", &what)?,
    )
}

fn range(first: &Count, next: &Count) -> Result<Object, Verdict> {
    let mut range = Object::new();
    for (key, count) in [("first", first), ("next", next)] {
        let value = Value::Integer(count.try_integer()?);
        put(&mut range, key, value)?;
    }
    Ok(range)
}

/// `ranges` holds the status and the history to what replays the run in the run record: the root holds
/// the run's build, each swept profile's run range starts at 0 and ends at the status's next run number,
/// the profile's runs are that range's length, and each history line names the run's build, campaign,
/// counts and that range.
///
/// The evidence has passed [`Evidence::check`], which holds the run record's profile list to names.
///
/// # Errors
///
/// `ranges` returns `INVALID` unless each run range is an object containing exactly the `first` and
/// `next` counts. It also returns `INVALID` for invalid `runs` or `next` counts, runs that differ from
/// the range's length, and the first field on which the evidence and the run record differ; a
/// malformed range or runs of another length in any profile stand ahead of a field that differs. It
/// passes on the verdict of [`Evidence::history`].
pub fn ranges(evidence: &mut Evidence, status: &Object) -> Result<(), Verdict> {
    let history = evidence.history()?;
    let entries = entries(status)?;
    let mut differs: Option<Text> = None;
    let mut hold = |field: &dyn Fn() -> Result<Text, Verdict>, seen: &Value, recorded: &Value| {
        if differs.is_none() && !python::try_equal(seen, recorded)? {
            let (seen, recorded) = (shown(seen)?, shown(recorded)?);
            let field = field()?;
            let head = try_text!("scope: the evidence shows ", field, " ", seen)?;
            differs = Some(try_cut(
                &try_text!(head, " and run.json records ", recorded)?,
                600,
            )?);
        }
        Ok::<_, Verdict>(())
    };
    hold(
        &|| Ok(try_text!("root build")?),
        evidence.field("root_build")?,
        evidence.field("system_build")?,
    )?;
    // A weighted scenario repeats a name, and each repeat holds the same fields.
    for profile in try_distinct(&evidence.try_profiles()?)? {
        let line = history
            .get(&profile)
            .ok_or_else(|| fault("the history lost a swept profile"))?;
        let entry = held(entries, &profile);
        let what = try_text!("profile ", profile)?;
        let next = count(entry, "next", &what)?;
        let recorded = member(evidence.field("runs")?, &profile);
        let recorded = span(recorded, &try_text!("run.json's run range of ", profile)?)?;
        let listed = span(
            held(line, "runs"),
            &try_text!("history line's run range of ", profile)?,
        )?;
        let runs = count(entry, "runs", &what)?;
        if runs != next {
            let detail = formatted(format_args!(
                "scope: the status counts {runs} runs of {profile}, and its run range holds {next}"
            ))?;
            return Err(Verdict::new(INVALID, detail));
        }
        let seen = Value::Object(range(&Count::ZERO, &next)?);
        hold(
            &|| Ok(try_text!("run range of ", profile)?),
            &seen,
            &Value::Object(recorded),
        )?;
        let name = || Ok(try_text!("history line's run range of ", profile)?);
        hold(&name, &Value::Object(listed), &seen)?;
        for (key, member) in [
            ("build", "system_build"),
            ("campaign", "campaign"),
            ("counts", "counts"),
        ] {
            let name = || Ok(try_text!("history line's ", key, " of ", profile)?);
            hold(&name, held(line, key), evidence.field(member)?)?;
        }
    }
    differs.map_or(Ok(()), |detail| Err(invalid(detail)))
}

/// `totals` holds the status's totals of missed, no-effect and other-ending control runs to the sums
/// over its entries marked as controls, each sum capped at 2^64 - 1. The caller passes a status that
/// the core's `recorded` returned, which holds every entry to a boolean control marker; `totals` sums
/// the entries whose marker is `true`.
///
/// # Errors
///
/// `totals` returns `INVALID` for a control entry without an `uncredited` object, a member that is no
/// count, and totals that differ from the sums.
pub fn totals(status: &Object) -> Result<(), Verdict> {
    let (mut missed, mut no_effect, mut other) = (0_u64, 0_u64, 0_u64);
    for (profile, entry) in entries(status)?.iter() {
        if *member(entry, "control") != Value::Bool(true) {
            continue;
        }
        let Some(endings) = object(member(entry, "uncredited")) else {
            return Err(invalid(try_text!(profile, " records no uncredited map")?));
        };
        let what = try_text!("control ", profile)?;
        missed = missed.saturating_add(count(entry, "missed", &what)?.capped());
        for (key, value) in endings.iter() {
            let ended = counted(value, key, &what)?.capped();
            match *key == NO_EFFECT {
                true => no_effect = no_effect.saturating_add(ended),
                false => other = other.saturating_add(ended),
            }
        }
    }
    let held_sums = [missed, no_effect, other];
    let (controls, what) = (
        held(status, "controls"),
        try_text!("the status's controls")?,
    );
    let reported = [
        count(controls, "missed", &what)?,
        count(controls, "no_effect", &what)?,
        count(controls, "other", &what)?,
    ];
    if reported != held_sums {
        let detail = formatted(format_args!(
            "the status's controls count {} missed, {} with no effect and {} under other endings, and its \
             entries marked as controls hold {} missed, {} with no effect and {} under other endings",
            reported[0], reported[1], reported[2], held_sums[0], held_sums[1], held_sums[2]
        ))?;
        return Err(Verdict::new(INVALID, detail));
    }
    Ok(())
}

/// `alarm` gives the alarm a sweep writes for the status's missed runs, of controls and histories alike,
/// and `None` where no profile missed a run. The alarm names the sum of the profiles' `missed` counts,
/// capped at 2^64 - 1.
///
/// # Errors
///
/// `alarm` returns `INVALID` for an entry whose `missed` is no count.
pub fn alarm(status: &Object) -> Result<Option<Text>, Verdict> {
    let mut missed = 0_u64;
    for (profile, entry) in entries(status)?.iter() {
        let count = count(entry, "missed", &try_text!("profile ", profile)?)?;
        missed = missed.saturating_add(count.capped());
    }
    if missed == 0 {
        Ok(None)
    } else {
        Ok(Some(try_text!(missed, " control runs were missed")?))
    }
}

/// # Errors
///
/// `alarmed` returns `INVALID` unless the status's `alarm` is the one [`alarm`] gives, an absent member
/// and `null` where it gives none.
pub fn alarmed(status: &Object) -> Result<(), Verdict> {
    let expected = alarm(status)?.map_or(Value::Null, Value::String);
    let carried = held(status, "alarm");
    if !python::try_equal(carried, &expected)? {
        let (expected, carried) = (shown(&expected)?, shown(carried)?);
        let detail = try_text!(
            "the status's profiles call for the alarm ",
            expected,
            ", and its totals carry the alarm ",
            carried
        )?;
        return Err(invalid(try_cut(&detail, 400)?));
    }
    Ok(())
}

/// # Errors
///
/// `missed_shown` returns `INVALID` unless the control's `suspect_keys` count a suspect of a class of
/// [`MISSED`], as a sweep records each missed run.
pub fn missed_shown(status: &Object, control: &str) -> Result<(), Verdict> {
    let keys = object(member(held(entries(status)?, control), "suspect_keys"));
    for (key, count) in keys.into_iter().flat_map(Object::iter) {
        if MISSED.iter().any(|missed| identity_class_is(key, missed))
            && try_natural(count)?.is_some_and(|count| count > 0)
        {
            return Ok(());
        }
    }
    let names = || keys.into_iter().flat_map(Object::iter).map(|(key, _)| key);
    let first = names().min();
    let second = first.and_then(|first| names().filter(|key| *key > first).min());
    let first = listed(first.into_iter().chain(second))?;
    let head = try_text!(
        control,
        " counts missed runs, and its suspect_keys count no suspect of the classes "
    )?;
    let classes = joined(", ", &MISSED)?;
    Err(invalid(try_cut(
        &try_text!(head, classes, ": ", first)?,
        400,
    )?))
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
