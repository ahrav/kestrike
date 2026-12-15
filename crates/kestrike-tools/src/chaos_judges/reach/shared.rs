//! What both reach judges share: the scope sentence, their copy of the supervisor's required-event
//! table and the check of a sound sweep.
//!
//! `campaign sweep` exits 1 when its totals carry `alarm` (a missed control or history run), `no_pass`
//! (a profile outside the controls with at least [`NO_PASS_RUNS`] runs and none counted under pass or
//! caught), `unreached` (a required event with no reaching pass on a profile at the table's
//! covered-pass floor) or `no_window`. `no_pass` and `unreached` are the sweep's verdict on reach,
//! which the required-event invariant judges, so [`sound`] checks the rest of the run with those two
//! keys set aside. Of the two keys it checks their form and the entries they name; whether an
//! `unreached` entry agrees with the profile's counts and the table is the reach judge's to decide.
//! Of the four keys [`sound`] reads `alarm`, `no_pass` and `unreached`.
//! A refused reservation for records or verdict text returns an invalid memory-fault verdict.

use super::super::ordering::storage::{formatted, joined, push, put, run_override, slots, write};
use crate::text::try_text;

use super::super::core::forms::identity_class_is;
use crate::json::{self, Integer, Object, Text, Value};

use super::super::core::values::{Count, count, fault, held, member, object, string, try_cut};
use super::super::core::{
    Evidence, Frames, INVALID, Verdict, recorded_exit, scenario_profiles, trusted, try_distinct,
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
/// The depths at which a reach judge's script first makes each read: its `sound` calls
/// `Evidence.status` and `Evidence.suspects` ahead of `trusted`.
pub const FRAMES: Frames = Frames {
    status: 5,
    recorded: 6,
    history: 7,
    suspects: 5,
};
/// The totals keys that hold the sweep's verdict on reach.
pub const REACH_KEYS: [&str; 2] = ["no_pass", "unreached"];
/// The sweep lists a profile outside the controls under `no_pass` when it has at least `NO_PASS_RUNS`
/// runs and zero runs counted under `pass` or `caught`.
pub const NO_PASS_RUNS: u64 = 64;
/// The most characters of a quoted value that a detail holds.
const QUOTED: usize = 200;

/// The status's `unreached`: each listed profile with its events, in the document's order.
pub type Unreached = Vec<(Text, Vec<Text>)>;
/// Each profile with its reaching covered passes by coverage counter, in the order of [`COVERAGE`].
pub type Counts = Vec<(String, [Count; COVERAGE.len()])>;

/// The records of a sweep that [`sound`] accepted.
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

/// `excused` gives the row of `profile` in [`EXCUSED`]: the profile's name as the table holds it and
/// the events the row excuses. A row that excuses no event requires every counter of [`COVERAGE`]; a
/// profile without a row gives `None`.
pub fn excused(profile: &str) -> Option<(&'static str, &'static [&'static str])> {
    EXCUSED.iter().find(|(name, _)| *name == profile).copied()
}

pub fn reach_keys(status: &Object) -> Result<Vec<&'static str>, Verdict> {
    let mut keys = Vec::new();
    for key in REACH_KEYS {
        if status.get(key).is_some() {
            push(&mut keys, key)?;
        }
    }
    Ok(keys)
}

/// The returned index selects the count of `event` in each [`Counts`] row.
pub(super) fn counter(event: &Text) -> Option<usize> {
    COVERAGE.iter().position(|name| *event == *name)
}

/// `push_name` appends `name` as a JSON string with every code point above ASCII escaped. It quotes
/// the first [`QUOTED`] code points of `name`, which fill the cut of any line that holds them.
fn push_name(name: &Text, line: &mut String) -> Result<(), Verdict> {
    push_scalar(&Value::String(try_cut(name, QUOTED)?), line)
}

/// Indentation affects containers alone. The scalar writer gives ASCII JSON even for
/// surrogates and nonfinite numbers. Its input is one number, literal, or bounded name.
fn push_scalar(value: &Value, line: &mut String) -> Result<(), Verdict> {
    let encoded = json::try_indented_in_order_by(value, 0).map_err(|_| fault("MemoryError: "))?;
    fragment(line, &encoded);
    Ok(())
}

/// Every fragment is ASCII, and the caller reserved the complete prefix.
fn fragment(line: &mut String, ascii: &str) {
    line.push_str(&ascii[..ascii.len().min(QUOTED - line.len())]);
}

fn prefix() -> Result<String, Verdict> {
    let mut line = String::new();
    line.try_reserve_exact(QUOTED)?;
    Ok(line)
}

/// `push_quoted` stops visiting members once the prefix is full.
fn push_quoted(value: &Value, line: &mut String) -> Result<(), Verdict> {
    let full = |line: &String| line.len() >= QUOTED;
    let separator = |at: usize| if at > 0 { ", " } else { "" };
    match value {
        _ if full(line) => {}
        Value::Array(items) => {
            fragment(line, "[");
            for (at, item) in items.iter().enumerate() {
                if full(line) {
                    break;
                }
                fragment(line, separator(at));
                push_quoted(item, line)?;
            }
            fragment(line, "]");
        }
        Value::Object(members) => {
            fragment(line, "{");
            for (at, (key, member)) in members.iter().enumerate() {
                if full(line) {
                    break;
                }
                fragment(line, separator(at));
                push_name(key, line)?;
                fragment(line, ": ");
                push_quoted(member, line)?;
            }
            fragment(line, "}");
        }
        Value::String(text) => push_name(text, line)?,
        scalar => push_scalar(scalar, line)?,
    }
    Ok(())
}

/// `quoted` writes `value` as one line of JSON with every code point above ASCII escaped, cut at 200
/// characters.
pub fn quoted(value: &Value) -> Result<String, Verdict> {
    let mut line = prefix()?;
    push_quoted(value, &mut line)?;
    Ok(line)
}

pub(super) fn quoted_name(name: &Text) -> Result<String, Verdict> {
    let mut line = prefix()?;
    push_name(name, &mut line)?;
    Ok(line)
}

/// `quoted_names` writes `names` as [`quoted`] writes an array of those strings.
pub(super) fn quoted_names<'a>(
    names: impl IntoIterator<Item = &'a Text>,
) -> Result<String, Verdict> {
    let mut line = prefix()?;
    fragment(&mut line, "[");
    for (at, name) in names.into_iter().enumerate() {
        if line.len() >= QUOTED {
            break;
        }
        fragment(&mut line, if at > 0 { ", " } else { "" });
        push_name(name, &mut line)?;
    }
    fragment(&mut line, "]");
    Ok(line)
}

/// `Ok(Some(names))` holds a nonempty array's distinct strings in input order. Other forms
/// give `Ok(None)`; a refused reservation for the names or sort order returns a judge fault.
pub fn names(value: &Value) -> Result<Option<Vec<Text>>, Verdict> {
    let Value::Array(items) = value else {
        return Ok(None);
    };
    if items.is_empty() {
        return Ok(None);
    }
    let mut listed = slots(items.len())?;
    for item in items {
        let Some(name) = string(item) else {
            return Ok(None);
        };
        listed.push(name.try_clone()?);
    }
    let mut order = slots(listed.len())?;
    order.extend(&listed);
    order.sort_unstable();
    Ok(order
        .windows(2)
        .all(|pair: &[&Text]| pair[0] != pair[1])
        .then_some(listed))
}

/// `wide` finds the first integer above `most` in `members`, in document order at every depth. On the way
/// back it appends each enclosing key to `path`, innermost first.
fn wide<'a>(
    members: &'a Object,
    most: &Integer,
    path: &mut Vec<&'a Text>,
) -> Result<Option<&'a Integer>, Verdict> {
    fn within<'a>(
        value: &'a Value,
        most: &Integer,
        path: &mut Vec<&'a Text>,
    ) -> Result<Option<&'a Integer>, Verdict> {
        match value {
            Value::Integer(number) if number > most => Ok(Some(number)),
            Value::Object(members) => wide(members, most, path),
            Value::Array(items) => {
                for item in items {
                    if let Some(n) = within(item, most, path)? {
                        return Ok(Some(n));
                    }
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }
    for (key, item) in members.iter() {
        if let Some(number) = within(item, most, path)? {
            push(path, key)?;
            return Ok(Some(number));
        }
    }
    Ok(None)
}

/// # Errors
///
/// `bounded` returns `INVALID` for the first integer in `status` above 2^64 - 1, the maximum value of
/// a count the sweep prints. The diagnostic truncates the dotted object path to 200 characters.
pub fn bounded(status: &Object) -> Result<(), Verdict> {
    let mut path = Vec::new();
    let most = Count::from(u64::MAX).try_integer()?;
    let Some(number) = wide(status, &most, &mut path)? else {
        return Ok(());
    };
    let mut place = try_text!("the status")?;
    for key in path.into_iter().rev() {
        if place.len() >= QUOTED {
            break;
        }
        let key = try_cut(key, QUOTED)?;
        place = try_text!(place, ".", key)?;
    }
    let tail = ", above 2^64 - 1, the width of the sweep's counts";
    let place = try_cut(&place, QUOTED)?;
    let number = formatted(format_args!("{number}"))?;
    Err(invalid(try_text!(place, " records ", number, tail)?))
}

const LISTED: usize = 300;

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
    fn add(listed: &mut String, shown: String) {
        if !listed.is_empty() {
            listed.push_str(&", "[..2.min(LISTED - listed.len())]);
        }
        listed.push_str(&shown[..shown.len().min(LISTED - listed.len())]);
    }
    let full = |listed: &String| listed.len() >= LISTED;
    let mut listed = String::new();
    listed.try_reserve_exact(LISTED)?;
    for (profile, entry) in entries.iter() {
        let name = quoted_name(profile)?;
        let runs = count(entry, "missed", &try_text!("profile ", name)?)?;
        if runs > 0 && !full(&listed) {
            add(&mut listed, formatted(format_args!("{name} {runs}"))?);
        }
    }
    for group in ["controls", "histories"] {
        let what = try_text!("the status's ", group)?;
        let runs = count(held(status, group), "missed", &what)?;
        if runs > 0 && !full(&listed) {
            add(&mut listed, formatted(format_args!("{group} {runs}"))?);
        }
    }
    let is_missed = |class: &Text| MISSED.iter().any(|missed| *class == *missed);
    let keys = entries.iter().flat_map(|(profile, entry)| {
        let keys = object(member(entry, "suspect_keys"));
        let keys = keys.into_iter().flat_map(Object::iter);
        keys.map(move |(key, _)| (profile, key))
    });
    for (profile, key) in keys {
        if full(&listed) {
            break;
        }
        if MISSED.iter().any(|class| identity_class_is(key, class)) {
            let shown = formatted(format_args!(
                "{} {}",
                quoted_name(profile)?,
                quoted_name(key)?
            ))?;
            add(&mut listed, shown);
        }
    }
    for line in lines {
        if full(&listed) {
            break;
        }
        let (profile, class) = (member(line, "profile"), member(line, "class"));
        if string(class).is_some_and(is_missed) {
            add(
                &mut listed,
                formatted(format_args!("{} {}", quoted(profile)?, quoted(class)?))?,
            );
        }
    }
    if listed.is_empty() {
        return Ok(());
    }
    let tail = ", so the totals disagree with their records";
    Err(invalid(formatted(format_args!(
        "missed runs without alarm: {listed}{tail}"
    ))?))
}

/// `reach_entries` reads the status's `unreached` and `no_pass`.
///
/// # Errors
///
/// `reach_entries` returns `INVALID` when `unreached` is present and is not a nonempty map from a
/// profile to a nonempty array of distinct strings; when [`names`] returns `Ok(None)` for a present
/// `no_pass`; when either key stands beside a recorded exit other than 1; when a listed profile has
/// no entry with `control` false; when an entry with `control` false records `runs`, `pass` or
/// `caught` as no count; when `no_pass` differs from the entries with `control` false that count at
/// least [`NO_PASS_RUNS`] runs and zero under `pass` and `caught`; and when `unreached` names a
/// profile without a row of [`EXCUSED`] or an event outside [`COVERAGE`].
pub fn reach_entries(
    status: &Object,
    entries: &Object,
    code: u8,
) -> Result<(Unreached, Vec<Text>), Verdict> {
    fn malformed<T>(head: &str, value: &Value) -> Result<T, Verdict> {
        let shown = quoted(value)?;
        Err(invalid(try_text!(head, shown)?))
    }
    let unreached = match status.get("unreached") {
        None => Vec::new(),
        Some(value) => {
            let reason = "the status's unreached is no map from a profile to distinct events: ";
            let Some(map) = object(value).filter(|map| !map.is_empty()) else {
                return malformed(reason, value);
            };
            let mut rows = slots(map.len())?;
            for (profile, events) in map.iter() {
                let Some(events) = names(events)? else {
                    return malformed(reason, value);
                };
                rows.push((profile.try_clone()?, events));
            }
            rows
        }
    };
    let no_pass = match status.get("no_pass") {
        None => Vec::new(),
        Some(value) => match names(value)? {
            Some(names) => names,
            None => {
                return malformed(
                    "the status's no_pass is no list of distinct profiles: ",
                    value,
                );
            }
        },
    };
    let present = reach_keys(status)?;
    if !present.is_empty() && code != 1 {
        let tail = ", so the exit disagrees with the totals";
        return Err(invalid(formatted(format_args!(
            "the status carries {} and campaign sweep exited {code}{tail}",
            joined(", ", &present)?
        ))?));
    }
    let outside_controls = |entry: &Value| *member(entry, "control") == Value::Bool(false);
    let mut outside = Vec::new();
    for (name, entry) in entries.iter() {
        if outside_controls(entry) {
            push(&mut outside, name)?;
        }
    }
    outside.sort_unstable();
    let unpassed = no_pass.iter().map(|profile| ("no_pass", profile));
    let unreaching = unreached.iter().map(|(profile, _)| ("unreached", profile));
    for (key, profile) in unpassed.chain(unreaching) {
        if outside.binary_search(&profile).is_err() {
            let tail = ", and it is no profile of the root outside the controls";
            return Err(invalid(formatted(format_args!(
                "the status lists {} under {key}{tail}",
                quoted_name(profile)?
            ))?));
        }
    }
    let mut no_pass_names = slots(no_pass.len())?;
    no_pass_names.extend(&no_pass);
    no_pass_names.sort_unstable();
    for (profile, entry) in entries.iter().filter(|(_, entry)| outside_controls(entry)) {
        let name = quoted_name(profile)?;
        let what = try_text!("profile ", name)?;
        let (runs, passes) = (count(entry, "runs", &what)?, count(entry, "pass", &what)?);
        let caught = count(entry, "caught", &what)?;
        let unpassed = runs >= NO_PASS_RUNS && passes == 0 && caught == 0;
        let named = no_pass_names.binary_search(&profile).is_ok();
        if named && !unpassed {
            return Err(invalid(formatted(format_args!(
                "the status lists {name} under no_pass, and it counts {runs} runs, {passes} passes and \
                 {caught} caught runs"
            ))?));
        }
        if unpassed && !named {
            return Err(invalid(formatted(format_args!(
                "{name} has {runs} runs and none counted under pass or caught, and the status lists no \
                 no_pass entry for it"
            ))?));
        }
    }
    for (profile, events) in &unreached {
        let name = quoted_name(profile)?;
        if profile.to_str().and_then(excused).is_none() {
            let tail = ", and the committed required-event table has no row for it";
            return Err(invalid(formatted(format_args!(
                "the status lists {name} under unreached{tail}"
            ))?));
        }
        let mut strangers = events
            .iter()
            .filter(|event| counter(event).is_none())
            .peekable();
        if strangers.peek().is_some() {
            let tail = " under unreached, and they are no coverage counters";
            return Err(invalid(formatted(format_args!(
                "the status lists {name}: {}{tail}",
                quoted_names(strangers)?
            ))?));
        }
    }
    Ok((unreached, no_pass))
}

/// `sound` validates sweep records independently of the reach verdict. Its caller passes a run record
/// that [`Evidence::check`] accepted, as the core's `judge` does ahead of every decision.
///
/// `sound` removes [`REACH_KEYS`] from the status copy it passes to the core. When the status carries
/// a reach key, [`reach_entries`] has required the recorded exit 1, and the core reads that exit as
/// 0. A control run whose defect matches no swept profile is the scenario's own sweep under another
/// campaign binary, so the core reads its record in `live` mode with an empty `defect`. The core
/// bounds the count under the suspect key `other` by the distinct lines listed under it and the lines
/// under a key by its count, so each suspect under `other` has a line that supplies its class.
///
/// # Errors
///
/// `sound` propagates the first failure of [`recorded_exit`], the status read, [`bounded`], the
/// `entries` lookup, the suspects read, [`missed_runs`], [`reach_entries`], [`trusted`] and
/// [`scenario_profiles`]. It returns `INVALID` for a status that carries `alarm` or an entry that is
/// no object, and for a profile of the scenario that has no entry with `control` false, has zero
/// runs or zero replays, or holds a suspect whose class is not `violation`, read from each suspect
/// key other than `other` and from each listed line.
pub fn sound(scenario: &Object, evidence: &mut Evidence) -> Result<Sweep, Verdict> {
    let code = recorded_exit(evidence)?;
    let status = evidence.status()?;
    bounded(&status)?;
    if let Some(alarm) = status.get("alarm") {
        let tail = ", the sweep's mark of a missed control or history run";
        return Err(invalid(formatted(format_args!(
            "the totals carry alarm {}{tail}",
            quoted(alarm)?
        ))?));
    }
    let entries = entries(&status)?;
    if let Some((odd, _)) = entries.iter().find(|(_, entry)| object(entry).is_none()) {
        return Err(invalid(formatted(format_args!(
            "the status's entry for {} is no object",
            quoted_name(odd)?
        ))?));
    }
    let lines = evidence.suspects()?;
    missed_runs(&status, entries, &lines)?;
    let (unreached, no_pass) = reach_entries(&status, entries, code)?;
    let mut run = run_override(evidence)?;
    let mut unjudged = status.try_clone()?;
    for key in reach_keys(&status)? {
        unjudged.remove(key);
        put(
            &mut run,
            "sweep_exit",
            Value::Integer(Count::ZERO.try_integer()?),
        )?;
    }
    let (swept, defect) = (evidence.try_profiles()?, evidence.try_defect()?);
    if !evidence.live() && !swept.iter().any(|profile| defect == profile.as_str()) {
        put(&mut run, "mode", Value::String(try_text!("live")?))?;
        put(&mut run, "defect", Value::String(Text::new()))?;
    }
    evidence.judged_as(run, Some(unjudged), |evidence| trusted(scenario, evidence))?;
    for profile in try_distinct(&scenario_profiles(scenario)?)? {
        let outside_controls = |entry: &&Value| *member(entry, "control") == Value::Bool(false);
        let Some(entry) = entries.get(&profile).filter(outside_controls) else {
            let head = "the status holds no entry outside the controls for the scenario's profile ";
            return Err(invalid(formatted(format_args!("{head}{profile}"))?));
        };
        let what = try_text!("profile ", profile)?;
        let (runs, replays) = (
            count(entry, "runs", &what)?,
            count(entry, "replays", &what)?,
        );
        if runs == 0 || replays == 0 {
            return Err(invalid(formatted(format_args!(
                "{profile} has {runs} runs and {replays} replays; a sound sweep ran each profile and \
                 replayed a run of it in a fresh process"
            ))?));
        }
        let keys = object(member(entry, "suspect_keys"))
            .ok_or_else(|| fault("a status entry lost its suspect_keys"))?;
        let ended = |key: &&Text| **key != "other" && !identity_class_is(key, "violation");
        let key = keys.iter().map(|(key, _)| key).filter(ended).min();
        let of_profile = |line: &&Value| {
            string(member(line, "profile")).is_some_and(|name| *name == profile.as_str())
        };
        let classes = lines.iter().filter(of_profile);
        let classes = classes.filter_map(|line| string(member(line, "class")));
        let class = classes.filter(|class| **class != "violation").min();
        if let Some(first) = key.or(class) {
            let head = " has a suspect of another class than violation: ";
            return Err(invalid(formatted(format_args!(
                "{profile}{head}{}",
                quoted_name(first)?
            ))?));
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
    let mut counts = slots(profiles.len())?;
    for profile in profiles {
        let events = member(held(entries, profile), "reached");
        let counters =
            object(events).filter(|events| events.iter().all(|(key, _)| counter(key).is_some()));
        let Some(counters) = counters else {
            let head = " records no reached map of coverage counters: ";
            return Err(invalid(formatted(format_args!(
                "profile {profile}{head}{}",
                quoted(events)?
            ))?));
        };
        let mut reached = [const { Count::ZERO }; COVERAGE.len()];
        for (event, value) in counters.iter() {
            let at = counter(event).expect("each key names a coverage counter");
            let what = try_text!(profile, "'s reached.", COVERAGE[at])?;
            reached[at] = count(value, "runs", &what)?;
        }
        counts.push((formatted(format_args!("{profile}"))?, reached));
    }
    Ok(counts)
}

/// `excused_reached` lists the excused pairs of the table that a covered pass reached, in the order of
/// `counts` and of each row's excused events.
pub fn excused_reached(counts: &Counts) -> Result<String, Verdict> {
    let mut out = formatted(format_args!("excused pairs reached: "))?;
    let mut separator = "";
    for (profile, reached) in counts {
        let events = excused(profile).map_or(&[][..], |(_, events)| events);
        for event in events {
            let at = COVERAGE.iter().position(|name| name == event);
            if let Some(passes) = at.map(|at| &reached[at]).filter(|n| **n > 0) {
                write(
                    &mut out,
                    format_args!("{separator}{profile}: {event} by {passes} covered passes"),
                )?;
                separator = ", ";
            }
        }
    }
    if separator.is_empty() {
        write(&mut out, format_args!("none"))?;
    }
    Ok(out)
}

#[cfg(test)]
#[path = "shared_tests.rs"]
mod tests;
