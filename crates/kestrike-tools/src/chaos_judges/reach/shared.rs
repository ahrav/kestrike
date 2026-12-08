//! What both reach judges share: the scope sentence, their copy of the supervisor's required-event
//! table and the check of a sound sweep.
//!
//! `campaign sweep` exits 1 when its totals carry `alarm` (a missed control or history run), `no_pass`
//! (a profile outside the controls with at least [`NO_PASS_RUNS`] runs and none counted under pass or
//! caught) or `unreached` (a required event with no reaching pass on a profile at the table's
//! covered-pass floor). The last two are the sweep's verdict on reach, which the required-event
//! invariant judges, so [`sound`] checks the rest of the run with those two keys set aside. Of the two
//! keys it checks their form and the entries they name; whether an `unreached` entry agrees with the
//! profile's counts and the table is the reach judge's to decide.

use std::collections::BTreeSet;

use crate::json::{self, Integer, Object, Text, Value};
use crate::text::text;

use super::super::core::values::{count, cut, fault, held, member, object, string};
use super::super::core::{
    Evidence, INVALID, SWEEP_FLAGS, Verdict, distinct, identity, recorded_exit, scenario_profiles,
    trusted,
};

/// The suspect classes of a control or history run that let its planted defect or declared failure
/// through, which the supervisor counts under `missed`.
pub use super::super::ordering::records::MISSED;

/// The sentence that ends the detail of every verdict line and receipt of a reach judge.
pub const SCOPE: &str = "A reach count is evidence about the simulated environment only: it shows that a passing run of \
     the named profile reached the event on this build at these counts, and it shows neither \
     that a check judged the event nor that production reaches it.";
const _: () = assert!(!SCOPE.trim_ascii().is_empty());

/// The profiles of the supervisor's required-event table, each with the events its row excuses. A row
/// requires every other counter of [`COVERAGE`].
pub const EXCUSED: [(&str, &[&str]); 3] = [
    ("cluster-swarm", &[]),
    ("cluster-broad", &[]),
    ("cluster-pressure", &["invalidated", "cancelled"]),
];
/// The profiles that hold a row of the required-event table.
pub const ROWS: [&str; EXCUSED.len()] = {
    let mut rows = [""; EXCUSED.len()];
    let mut at = 0;
    while at < rows.len() {
        rows[at] = EXCUSED[at].0;
        at += 1;
    }
    rows
};
/// The coverage counters a passing run prints, in the supervisor's order.
pub const COVERAGE: [&str; 10] = [
    "published",
    "hits",
    "misses",
    "refused",
    "invalidated",
    "cancelled",
    "cross",
    "reused",
    "healthy",
    "faults",
];
/// The totals keys that hold the sweep's verdict on reach.
pub const REACH_KEYS: [&str; 2] = [SWEEP_FLAGS[1], SWEEP_FLAGS[2]];
/// The sweep lists a profile outside the controls under `no_pass` when it has at least `NO_PASS_RUNS`
/// runs and zero runs counted under `pass` or `caught`.
pub const NO_PASS_RUNS: u64 = 64;

/// The status's `unreached`: each listed profile with its events, in the document's order.
pub type Unreached = Vec<(Text, Vec<Text>)>;
/// Each profile with its reaching covered passes by coverage counter, in the order of [`COVERAGE`].
pub type Counts = Vec<(String, [u64; COVERAGE.len()])>;

pub struct Sweep {
    /// The whole status document, the two reach keys included.
    pub status: Object,
    /// The recorded sweep exit, 0 or 1.
    pub code: u8,
    pub unreached: Unreached,
    pub no_pass: Vec<Text>,
}

impl Sweep {
    pub fn unreached_of(&self, profile: &str) -> Option<&[Text]> {
        let listed = self.unreached.iter().find(|(name, _)| *name == profile);
        listed.map(|(_, events)| events.as_slice())
    }
}

pub(super) fn invalid(detail: impl Into<Text>) -> Verdict {
    Verdict::new(INVALID, detail)
}

pub(super) fn entries(status: &Object) -> Result<&Object, Verdict> {
    object(held(status, "profiles")).ok_or_else(|| fault("the status lost its profiles"))
}

/// A row that excuses no event requires every counter of [`COVERAGE`]; a profile without a row gives
/// `None`.
pub fn excused(profile: &str) -> Option<&'static [&'static str]> {
    let row = EXCUSED.iter().find(|(name, _)| *name == profile);
    row.map(|(_, events)| *events)
}

/// The returned index selects the count of `event` in each [`Counts`] row.
pub(super) fn counter(event: &Text) -> Option<usize> {
    COVERAGE.iter().position(|name| *event == *name)
}

/// `quoted` writes `value` as one line of JSON with every code point above ASCII escaped, cut at 200
/// characters.
pub fn quoted(value: &Value) -> String {
    json::line(value).chars().take(200).collect()
}

pub(super) fn quoted_name(name: &Text) -> String {
    quoted(&Value::String(name.clone()))
}

pub(super) fn quoted_names<'a>(names: impl IntoIterator<Item = &'a Text>) -> String {
    let names = names.into_iter().map(|name| Value::String(name.clone()));
    quoted(&Value::Array(names.collect()))
}

/// `names` returns the strings in input order when `value` is a nonempty array of distinct strings;
/// otherwise it returns `None`.
pub fn names(value: &Value) -> Option<Vec<Text>> {
    let Value::Array(items) = value else {
        return None;
    };
    let listed: Vec<Text> = items
        .iter()
        .map(|item| string(item).cloned())
        .collect::<Option<_>>()?;
    let once: BTreeSet<&Text> = listed.iter().collect();
    (!listed.is_empty() && once.len() == listed.len()).then_some(listed)
}

/// `wide` finds the first integer above `most` in `members`, in document order at every depth, and
/// leaves in `path` the object keys that lead to it, including keys inside array elements.
fn wide<'a>(members: &'a Object, most: &Integer, path: &mut Vec<&'a Text>) -> Option<&'a Integer> {
    fn within<'a>(
        value: &'a Value,
        most: &Integer,
        path: &mut Vec<&'a Text>,
    ) -> Option<&'a Integer> {
        match value {
            Value::Integer(number) if number > most => Some(number),
            Value::Object(members) => wide(members, most, path),
            Value::Array(items) => items.iter().find_map(|item| within(item, most, path)),
            _ => None,
        }
    }
    members.iter().find_map(|(key, item)| {
        path.push(key);
        let found = within(item, most, path);
        if found.is_none() {
            path.pop();
        }
        found
    })
}

/// # Errors
///
/// `bounded` returns `INVALID` for the first integer in `status` above 2^64 - 1, the maximum value of
/// a count the sweep prints. The diagnostic truncates the dotted object path to 200 characters.
pub fn bounded(status: &Object) -> Result<(), Verdict> {
    let mut path = Vec::new();
    let Some(number) = wide(status, &Integer::from(u64::MAX), &mut path) else {
        return Ok(());
    };
    let mut place = Text::from("the status");
    for key in path {
        place = text!(place, ".", key);
    }
    let tail = ", above 2^64 - 1, the width of the sweep's counts";
    Err(invalid(text!(cut(&place, 200), " records ", number, tail)))
}

/// The supervisor counts a missed run under its profile's `missed` and under the `missed` of the
/// controls or histories totals, both of which every status prints, and records it as a suspect of a
/// class of [`MISSED`].
///
/// # Errors
///
/// `missed_runs` returns `INVALID` for an invalid `missed` count or when a profile entry, the
/// controls or histories totals, a suspect key or a listed suspect shows a missed run. [`sound`]
/// rejects statuses containing `alarm` before calling `missed_runs`.
pub fn missed_runs(status: &Object, entries: &Object, lines: &[Value]) -> Result<(), Verdict> {
    let mut missed: Vec<String> = Vec::new();
    for (profile, entry) in entries.iter() {
        let name = quoted_name(profile);
        let runs = count(entry, "missed", &text!("profile ", name))?;
        if runs > 0 {
            missed.push(format!("{name} {runs}"));
        }
    }
    for group in ["controls", "histories"] {
        let what = text!("the status's ", group);
        let runs = count(held(status, group), "missed", &what)?;
        if runs > 0 {
            missed.push(format!("{group} {runs}"));
        }
    }
    let is_missed = |class: &Text| MISSED.iter().any(|missed| *class == *missed);
    for (profile, entry) in entries.iter() {
        let keys = object(member(entry, "suspect_keys"));
        for (key, _) in keys.into_iter().flat_map(Object::iter) {
            if is_missed(&identity(key).0) {
                missed.push(format!("{} {}", quoted_name(profile), quoted_name(key)));
            }
        }
    }
    for line in lines {
        let (profile, class) = (member(line, "profile"), member(line, "class"));
        if string(class).is_some_and(is_missed) {
            missed.push(format!("{} {}", quoted(profile), quoted(class)));
        }
    }
    if missed.is_empty() {
        return Ok(());
    }
    let listed: String = missed.join(", ").chars().take(300).collect();
    let tail = ", so the totals disagree with their records";
    Err(invalid(format!(
        "missed runs without alarm: {listed}{tail}"
    )))
}

/// `reach_entries` reads the status's `unreached` and `no_pass`.
///
/// # Errors
///
/// `reach_entries` returns `INVALID` when `unreached` is present and is not a nonempty map from a
/// profile to a nonempty array of distinct strings; when [`names`] returns `None` for a present
/// `no_pass`; when either key stands beside a recorded exit other than 1; when a listed profile has
/// no entry with `control` false; when `no_pass` differs from the entries with `control` false that
/// count at least [`NO_PASS_RUNS`] runs and zero under `pass` and `caught`; and when `unreached`
/// names a profile outside [`ROWS`] or an event outside [`COVERAGE`].
pub fn reach_entries(
    status: &Object,
    entries: &Object,
    code: u8,
) -> Result<(Unreached, Vec<Text>), Verdict> {
    let events_of = |(profile, events): &(Text, Value)| Some((profile.clone(), names(events)?));
    let unreached = match status.get("unreached") {
        None => Vec::new(),
        Some(value) => {
            let map = object(value).filter(|map| !map.is_empty());
            let listed =
                map.and_then(|map| map.iter().map(events_of).collect::<Option<Unreached>>());
            listed.ok_or_else(|| {
                let head = "the status's unreached is no map from a profile to distinct events: ";
                invalid(format!("{head}{}", quoted(value)))
            })?
        }
    };
    let no_pass = match status.get("no_pass") {
        None => Vec::new(),
        Some(value) => names(value).ok_or_else(|| {
            let head = "the status's no_pass is no list of distinct profiles: ";
            invalid(format!("{head}{}", quoted(value)))
        })?,
    };
    let present: Vec<&str> = REACH_KEYS
        .into_iter()
        .filter(|key| status.get(key).is_some())
        .collect();
    if !present.is_empty() && code != 1 {
        let tail = ", so the exit disagrees with the totals";
        return Err(invalid(format!(
            "the status carries {} and campaign sweep exited {code}{tail}",
            present.join(", ")
        )));
    }
    let outside_controls = |entry: &Value| *member(entry, "control") == Value::Bool(false);
    let unreached_profiles = unreached.iter().map(|(profile, _)| profile);
    let under = |key: &'static str| move |profile| (key, profile);
    let listed = no_pass.iter().map(under("no_pass"));
    for (key, profile) in listed.chain(unreached_profiles.map(under("unreached"))) {
        if !entries.get_text(profile).is_some_and(outside_controls) {
            let tail = ", and it is no profile of the root outside the controls";
            return Err(invalid(format!(
                "the status lists {} under {key}{tail}",
                quoted_name(profile)
            )));
        }
    }
    let listed: BTreeSet<&Text> = no_pass.iter().collect();
    for (profile, entry) in entries.iter().filter(|(_, entry)| outside_controls(entry)) {
        let name = quoted_name(profile);
        let what = text!("profile ", name);
        let (runs, passes) = (count(entry, "runs", &what)?, count(entry, "pass", &what)?);
        let caught = count(entry, "caught", &what)?;
        let unpassed = runs >= NO_PASS_RUNS && passes == 0 && caught == 0;
        let named = listed.contains(profile);
        if named && !unpassed {
            return Err(invalid(format!(
                "the status lists {name} under no_pass, and it counts {runs} runs, {passes} passes and \
                 {caught} caught runs"
            )));
        }
        if unpassed && !named {
            return Err(invalid(format!(
                "{name} has {runs} runs and none counted under pass or caught, and the status lists no \
                 no_pass entry for it"
            )));
        }
    }
    for (profile, events) in &unreached {
        let name = quoted_name(profile);
        if !ROWS.iter().any(|row| *profile == *row) {
            let tail = ", and the committed required-event table has no row for it";
            return Err(invalid(format!(
                "the status lists {name} under unreached{tail}"
            )));
        }
        let outside = events.iter().filter(|event| counter(event).is_none());
        let outside: Vec<&Text> = outside.collect();
        if !outside.is_empty() {
            let tail = " under unreached, and they are no coverage counters";
            return Err(invalid(format!(
                "the status lists {name}: {}{tail}",
                quoted_names(outside)
            )));
        }
    }
    Ok((unreached, no_pass))
}

/// `sound` validates sweep records independently of the reach verdict. The core's rules run on the
/// status without [`REACH_KEYS`], on a recorded exit of 0 where the status carries one of them, and in
/// `live` mode with an empty `defect` when `evidence.live()` is false and `evidence.defect()` matches
/// no swept profile.
///
/// # Errors
///
/// `sound` propagates the first failure of [`recorded_exit`], the status read, [`bounded`], the
/// `entries` lookup, the suspects read, [`missed_runs`], [`reach_entries`], [`trusted`] and
/// [`scenario_profiles`]. It returns `INVALID` for a status that carries `alarm` or an entry that is
/// no object, and for a profile of the scenario that is not swept or has no entry with `control`
/// false, has zero runs or zero replays, or holds a suspect key other than `other` or a listed
/// suspect whose class is not `violation`.
pub fn sound(scenario: &Object, evidence: &mut Evidence) -> Result<Sweep, Verdict> {
    let code = recorded_exit(evidence)?;
    let status = evidence.status()?;
    bounded(&status)?;
    if let Some(alarm) = status.get("alarm") {
        let tail = ", the sweep's mark of a missed control or history run";
        return Err(invalid(format!(
            "the totals carry alarm {}{tail}",
            quoted(alarm)
        )));
    }
    let entries = entries(&status)?;
    if let Some((odd, _)) = entries.iter().find(|(_, entry)| object(entry).is_none()) {
        return Err(invalid(format!(
            "the status's entry for {} is no object",
            quoted_name(odd)
        )));
    }
    let lines = evidence.suspects()?;
    missed_runs(&status, entries, &lines)?;
    let (unreached, no_pass) = reach_entries(&status, entries, code)?;
    let (mut run, mut unjudged) = (evidence.run().clone(), status.clone());
    let carried = REACH_KEYS.map(|key| unjudged.remove(key).is_some());
    if carried.contains(&true) {
        run.insert("sweep_exit", Value::Integer(0_u64.into()));
    }
    let (swept, defect) = (evidence.profiles(), evidence.defect());
    if !evidence.live() && !swept.iter().any(|profile| defect == profile.as_str()) {
        run.insert("mode", Value::String(Text::from("live")));
        run.insert("defect", Value::String(Text::new()));
    }
    evidence.judged_as(run, Some(unjudged), |evidence| trusted(scenario, evidence))?;
    for profile in distinct(&scenario_profiles(scenario)?) {
        let outside_controls = |entry: &&Value| {
            swept.contains(&profile) && *member(entry, "control") == Value::Bool(false)
        };
        let Some(entry) = entries.get(&profile).filter(outside_controls) else {
            let head = "the status holds no entry outside the controls for the scenario's profile ";
            return Err(invalid(format!("{head}{profile}")));
        };
        let what = text!("profile ", profile);
        let (runs, replays) = (
            count(entry, "runs", &what)?,
            count(entry, "replays", &what)?,
        );
        if runs == 0 || replays == 0 {
            return Err(invalid(format!(
                "{profile} has {runs} runs and {replays} replays; a sound sweep ran each profile and \
                 replayed a run of it in a fresh process"
            )));
        }
        let keys = object(member(entry, "suspect_keys"))
            .ok_or_else(|| fault("a status entry lost its suspect_keys"))?;
        let ended = |key: &&Text| **key != "other" && identity(key).0 != "violation";
        let key = keys.iter().map(|(key, _)| key).filter(ended).min();
        let of_profile = |line: &&Value| {
            string(member(line, "profile")).is_some_and(|name| *name == profile.as_str())
        };
        let classes = lines.iter().filter(of_profile);
        let classes = classes.filter_map(|line| string(member(line, "class")));
        let class = classes.filter(|class| **class != "violation").min();
        if let Some(first) = key.or(class) {
            let head = " has a suspect of another class than violation: ";
            return Err(invalid(format!("{profile}{head}{}", quoted_name(first))));
        }
    }
    Ok(Sweep {
        status,
        code,
        unreached,
        no_pass,
    })
}

/// `reach_counts` reads each profile's `reached` map. Each counter's entry holds `runs`, the profile's
/// covered passes that reached it. A counter the map leaves out has 0 reaching passes.
///
/// # Errors
///
/// `reach_counts` returns `INVALID` for a `reached` that is no object or holds a key outside
/// [`COVERAGE`], and for a `runs` that is no count.
pub fn reach_counts(status: &Object, profiles: &[String]) -> Result<Counts, Verdict> {
    let entries = entries(status)?;
    let mut counts = Vec::new();
    for profile in profiles {
        let events = member(held(entries, profile), "reached");
        fn place((event, value): &(Text, Value)) -> Option<(usize, &Value)> {
            Some((counter(event)?, value))
        }
        let places: Option<Vec<(usize, &Value)>> =
            object(events).and_then(|events| events.iter().map(place).collect());
        let Some(places) = places else {
            let head = " records no reached map of coverage counters: ";
            return Err(invalid(format!(
                "profile {profile}{head}{}",
                quoted(events)
            )));
        };
        let mut reached = [0; COVERAGE.len()];
        for (at, value) in places {
            let what = text!(profile, "'s reached.", COVERAGE[at]);
            reached[at] = count(value, "runs", &what)?;
        }
        counts.push((profile.clone(), reached));
    }
    Ok(counts)
}

/// `excused_reached` lists the excused pairs of the table that a covered pass reached, in the order of
/// `counts` and of each row's excused events.
pub fn excused_reached(counts: &Counts) -> String {
    let mut found = Vec::new();
    for (profile, reached) in counts {
        for event in excused(profile).unwrap_or_default() {
            let at = COVERAGE.iter().position(|name| name == event);
            let passes = at.map_or(0, |at| reached[at]);
            if passes > 0 {
                found.push(format!("{profile}: {event} by {passes} covered passes"));
            }
        }
    }
    let found = match found.is_empty() {
        true => "none".to_owned(),
        false => found.join(", "),
    };
    format!("excused pairs reached: {found}")
}

#[cfg(test)]
#[path = "shared_tests.rs"]
mod tests;
