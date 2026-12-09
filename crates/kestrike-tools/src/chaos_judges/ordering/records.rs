//! The record checks both ordering judges make beside the core's: the swept profiles are the scenario's
//! controls, each a control in the worker's listing and in the status; every other profile that ran is
//! a history the status's totals count; each control's run range, runs, build, campaign and counts
//! agree across the run record, the status and the history; and the control totals and the alarm equal
//! what the entries call for.

use std::collections::BTreeSet;

use crate::chaos_judges::core::values::{
    Count, count, counted, cut, fault, held, member, natural, object, string,
};
use crate::chaos_judges::core::{
    Evidence, INVALID, SWEEP_FLAGS, Verdict, distinct, identity, kinds, scenario_profiles,
};
use crate::json::{Object, Text, Value};
use crate::python;
use crate::text::text;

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

/// `shown` writes `value` as Python 3.9's `repr` writes it, with each code point that Unicode 13.0
/// leaves unassigned as its `\u` or `\U` escape.
pub(super) fn shown(value: &Value) -> String {
    python::repr_3_9(value)
}

/// `named` writes a string as it stands and every other value as [`shown`] writes it, which is Python
/// 3.9's `str` of the value.
pub(super) fn named(value: &Value) -> Text {
    python::str_3_9(value)
}

pub fn listed<'a>(names: impl IntoIterator<Item = &'a Text>) -> String {
    let names = names.into_iter().map(|name| Value::String(name.clone()));
    shown(&Value::Array(names.collect()))
}

/// `flags` gives the keys of [`FLAGS`] that the status's totals carry, whatever their values, in code
/// point order.
pub fn flags(status: &Object) -> Vec<&'static str> {
    let mut carried: Vec<&str> = FLAGS
        .into_iter()
        .filter(|flag| status.get(flag).is_some())
        .collect();
    carried.sort_unstable();
    carried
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
    let texts = |names: &[String]| {
        names
            .iter()
            .map(|name| Text::from(name.as_str()))
            .collect::<Vec<_>>()
    };
    let swept = evidence.profiles();
    let sorted = |names: &[String]| {
        let mut names = names.to_vec();
        names.sort();
        names
    };
    if sorted(&swept) != sorted(&names) {
        let (swept, names) = (listed(&texts(&swept)), listed(&texts(&names)));
        let detail = text!(
            "run.json records the swept profiles ",
            swept,
            ", and the scenario sweeps ",
            names
        );
        return Err(invalid(cut(&detail, 600)));
    }
    let entries = entries(status)?;
    for name in &names {
        let (entry, line) = (
            held(entries, name),
            member(held(evidence.run(), "listing"), name),
        );
        if object(entry).is_none() {
            let head = "the status holds no entry for the scenario's control ";
            return Err(invalid(text!(head, name)));
        }
        let control = string(member(line, "class")).is_some_and(|class| *class == "control");
        if object(line).is_none() || !control {
            let detail = text!(
                "run.json's listing does not list ",
                name,
                " as a control: ",
                shown(line)
            );
            return Err(invalid(cut(&detail, 300)));
        }
        if *member(entry, "control") != Value::Bool(true) {
            let marker = shown(member(entry, "control"));
            let detail = text!(
                "the status does not count ",
                name,
                " as a control: control ",
                marker
            );
            return Err(invalid(cut(&detail, 300)));
        }
        kinds(evidence, status, name)?;
    }
    let mut runs: Vec<(&Text, &Value, Count)> = Vec::new();
    for (profile, entry) in entries.iter().filter(|(_, entry)| object(entry).is_some()) {
        runs.push((
            profile,
            entry,
            count(entry, "runs", &text!("profile ", profile))?,
        ));
    }
    let history = |entry: &Value| {
        *member(entry, "history") == Value::Bool(true)
            && *member(entry, "control") == Value::Bool(false)
    };
    let mut ran: BTreeSet<Text> = BTreeSet::new();
    for (profile, entry, runs) in runs.iter().filter(|(_, entry, _)| !history(entry)) {
        if *runs > 0 || count(entry, "next", &text!("profile ", *profile))? > 0 {
            ran.insert((*profile).clone());
        }
    }
    let named: BTreeSet<Text> = texts(&names).into_iter().collect();
    if !ran.is_subset(&named) {
        let (ran, swept) = (listed(ran.union(&named)), listed(&texts(&sorted(&swept))));
        let detail = text!(
            "scope: the status shows the profiles ",
            ran,
            " ran, and run.json records ",
            swept
        );
        return Err(invalid(cut(&detail, 600)));
    }
    let what = Text::from("the status's histories");
    let totals = held(status, "histories");
    let mut reported = Vec::new();
    for key in ["profiles", "ran", "runs"] {
        reported.push(count(totals, key, &what)?);
    }
    let marked: Vec<&Count> = runs
        .iter()
        .filter(|(_, entry, _)| history(entry))
        .map(|(_, _, runs)| runs)
        .collect();
    let with_runs = marked.iter().filter(|runs| ***runs > 0).count();
    let runs = marked.iter().map(|runs| runs.capped());
    let summed = [
        marked.len() as u64,
        with_runs as u64,
        runs.fold(0, u64::saturating_add),
    ];
    if reported != summed {
        let detail = format!(
            "scope: the status's histories count {} profiles, {} with runs and {} runs, and its entries \
             marked as histories hold {}, {} and {}",
            reported[0], reported[1], reported[2], summed[0], summed[1], summed[2]
        );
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
        return Err(invalid(cut(
            &text!("scope: ", what, " is ", shown(value), rule),
            600,
        )));
    }
    let what = text!("scope: ", what);
    Ok(range(
        &count(value, "first", &what)?,
        &count(value, "next", &what)?,
    ))
}

fn range(first: &Count, next: &Count) -> Object {
    let mut range = Object::new();
    range.insert("first", Value::Integer(first.integer()));
    range.insert("next", Value::Integer(next.integer()));
    range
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
    let run = evidence.run();
    let entries = entries(status)?;
    let mut differs: Option<Text> = None;
    let mut hold = |field: &dyn Fn() -> Text, seen: &Value, recorded: &Value| {
        if differs.is_none() && !python::equal(seen, recorded) {
            let (seen, recorded) = (shown(seen), shown(recorded));
            let head = text!("scope: the evidence shows ", field(), " ", seen);
            differs = Some(cut(&text!(head, " and run.json records ", recorded), 600));
        }
    };
    hold(
        &|| Text::from("root build"),
        held(run, "root_build"),
        held(run, "system_build"),
    );
    // A weighted scenario repeats a name, and each repeat holds the same fields.
    for profile in distinct(&evidence.profiles()) {
        let line = history
            .get(&profile)
            .ok_or_else(|| fault("the history lost a swept profile"))?;
        let entry = held(entries, &profile);
        let what = text!("profile ", profile);
        let next = count(entry, "next", &what)?;
        let recorded = member(held(run, "runs"), &profile);
        let recorded = span(recorded, &text!("run.json's run range of ", profile))?;
        let listed = span(
            held(line, "runs"),
            &text!("history line's run range of ", profile),
        )?;
        let runs = count(entry, "runs", &what)?;
        if runs != next {
            let detail = format!(
                "scope: the status counts {runs} runs of {profile}, and its run range holds {next}"
            );
            return Err(Verdict::new(INVALID, detail));
        }
        let seen = Value::Object(range(&Count::ZERO, &next));
        hold(
            &|| text!("run range of ", profile),
            &seen,
            &Value::Object(recorded),
        );
        let name = || text!("history line's run range of ", profile);
        hold(&name, &Value::Object(listed), &seen);
        for (key, member) in [
            ("build", "system_build"),
            ("campaign", "campaign"),
            ("counts", "counts"),
        ] {
            let name = || text!("history line's ", key, " of ", profile);
            hold(&name, held(line, key), held(run, member));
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
            return Err(invalid(text!(profile, " records no uncredited map")));
        };
        let what = text!("control ", profile);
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
        Text::from("the status's controls"),
    );
    let mut reported = Vec::new();
    for key in ["missed", "no_effect", "other"] {
        reported.push(count(controls, key, &what)?);
    }
    if reported != held_sums {
        let detail = format!(
            "the status's controls count {} missed, {} with no effect and {} under other endings, and its \
             entries marked as controls hold {} missed, {} with no effect and {} under other endings",
            reported[0], reported[1], reported[2], held_sums[0], held_sums[1], held_sums[2]
        );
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
        let count = count(entry, "missed", &text!("profile ", profile))?;
        missed = missed.saturating_add(count.capped());
    }
    Ok((missed > 0).then(|| Text::from(format!("{missed} control runs were missed"))))
}

/// # Errors
///
/// `alarmed` returns `INVALID` unless the status's `alarm` is the one [`alarm`] gives, an absent member
/// and `null` where it gives none.
pub fn alarmed(status: &Object) -> Result<(), Verdict> {
    let expected = alarm(status)?.map_or(Value::Null, Value::String);
    let carried = held(status, "alarm");
    if !python::equal(carried, &expected) {
        let head = text!(
            "the status's profiles call for the alarm ",
            shown(&expected)
        );
        let detail = text!(head, ", and its totals carry the alarm ", shown(carried));
        return Err(invalid(cut(&detail, 400)));
    }
    Ok(())
}

/// # Errors
///
/// `missed_shown` returns `INVALID` unless the control's `suspect_keys` count a suspect of a class of
/// [`MISSED`], as a sweep records each missed run.
pub fn missed_shown(status: &Object, control: &str) -> Result<(), Verdict> {
    let keys = object(member(held(entries(status)?, control), "suspect_keys"));
    let missed = |(key, count): &(Text, Value)| {
        let class = identity(key).0;
        MISSED.iter().any(|missed| class == *missed)
            && natural(count).is_some_and(|count| count > 0)
    };
    if keys.is_some_and(|keys| keys.iter().any(missed)) {
        return Ok(());
    }
    let mut names: Vec<&Text> =
        keys.map_or_else(Vec::new, |keys| keys.iter().map(|(key, _)| key).collect());
    names.sort();
    let first = listed(names.into_iter().take(2));
    let head = text!(
        control,
        " counts missed runs, and its suspect_keys count no suspect of the classes "
    );
    Err(invalid(cut(
        &text!(head, MISSED.join(", "), ": ", first),
        400,
    )))
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
