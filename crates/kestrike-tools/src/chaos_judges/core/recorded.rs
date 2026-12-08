//! A run's records agree with each other and with the scenario row before a judge compares a count:
//! the recorded sweep command, the run record, the status, the history and the listed suspects name one
//! campaign, build, set of counts and run range for each swept profile.

use std::collections::{BTreeMap, BTreeSet};

use crate::json::{self, Integer, Object, Text, Value};
use crate::python::less;
use crate::text::text;

use super::evidence::Evidence;
use super::record::recorded_exit;
use super::rows::{distinct, is_count_key, is_decimal, scenario_counts, scenario_profiles};
use super::values::{
    count, counted, cut, equals, fault, held, member, natural, object, shown, string, total, whole,
};
use super::{INVALID, Verdict, finite, identity, same};

const SINGLES: [&str; 7] = [
    "--root",
    "--archive",
    "--campaign",
    "--profiles",
    "--workers",
    "--batch",
    "--for",
];

fn invalid(detail: Text) -> Verdict {
    Verdict::new(INVALID, detail)
}

/// `sweep_options` reads the recorded sweep command line as pairs of an option and its value: each
/// option of [`SINGLES`] once, and `--set <key>=<number>` once for each key.
///
/// # Errors
///
/// `sweep_options` returns `INVALID` for a value that is no list of strings, a list whose second word
/// is not `sweep` or whose length is odd, and a pair outside those forms.
pub fn sweep_options(argv: &Value) -> Result<(BTreeMap<&'static str, Text>, Object), Verdict> {
    let words: Option<Vec<&Text>> = match argv {
        Value::Array(words) => words.iter().map(string).collect(),
        _ => None,
    };
    let words = words.unwrap_or_default();
    if words.len() < 2 || *words[1] != "sweep" || !words.len().is_multiple_of(2) {
        let detail = "run.json records no sweep command line of option and value pairs";
        return Err(Verdict::new(INVALID, detail));
    }
    let (mut options, mut sets) = (BTreeMap::new(), Object::new());
    for pair in words[2..].chunks(2) {
        let (flag, value) = (pair[0], pair[1]);
        let (key, number) = value.partition(b'=');
        let set = key
            .to_str()
            .filter(|key| is_count_key(key))
            .zip(number.to_str());
        let single = SINGLES.iter().find(|single| *flag == **single);
        match (set, single) {
            (Some((key, number)), _)
                if *flag == "--set" && is_decimal(number) && sets.get(key).is_none() =>
            {
                let number = Integer::from_digits(false, number)
                    .ok_or_else(|| fault("a --set count of more digits than an integer holds"))?;
                sets.insert(key, Value::Integer(number));
            }
            (_, Some(single)) if !options.contains_key(single) => {
                options.insert(*single, value.clone());
            }
            _ => {
                let rule = "the recorded sweep command repeats or holds an option no run passes: ";
                return Err(invalid(text!(rule, flag, " ", cut(value, 80))));
            }
        }
    }
    Ok((options, sets))
}

/// # Errors
///
/// `swept_setup` returns `INVALID` naming the first of workers, batch, `--for`, deadline, counts,
/// profiles, campaign, root and archive on which the run record, the recorded sweep command and the
/// scenario row disagree.
pub fn swept_setup(scenario: &Object, evidence: &Evidence) -> Result<(), Verdict> {
    let run = evidence.run();
    let load = held(scenario, "load");
    let counts = Value::Object(scenario_counts(scenario)?);
    let profiles = scenario_profiles(scenario)?;
    let (options, sets) = sweep_options(member(held(run, "commands"), "sweep"))?;
    let option = |flag: &str| options.get(flag);
    let agrees = |key: &str, flag: &str| {
        let value = held(run, key);
        let written = whole(value).map(|number| Text::from(number.to_string()));
        written.is_some() && same(value, member(load, key)) && option(flag) == written.as_ref()
    };
    let names = |key: &str, flag: &str| {
        let value = string(held(run, key)).filter(|value| !value.is_empty());
        value.is_some() && option(flag) == value
    };
    let swept = evidence.profiles();
    let mut with_defect = profiles.clone();
    with_defect.extend(evidence.defect().to_str().map(str::to_owned));
    let allowed = swept == profiles || (!evidence.live() && swept == with_defect);
    let joined = Text::from(swept.join(","));
    let fields = [
        ("workers", agrees("workers", "--workers")),
        ("batch_s", agrees("batch_s", "--batch")),
        ("for_s", agrees("for_s", "--for")),
        (
            "deadline_s",
            same(held(run, "deadline_s"), held(scenario, "deadline_s")),
        ),
        (
            "counts",
            same(held(run, "counts"), &counts) && same(&Value::Object(sets), &counts),
        ),
        ("profiles", allowed && option("--profiles") == Some(&joined)),
        (
            "campaign",
            option("--campaign") == string(held(run, "campaign")),
        ),
        ("root", names("root", "--root")),
        ("archive", names("archive", "--archive")),
    ];
    match fields.iter().find(|(_, agreed)| !agreed) {
        None => Ok(()),
        Some((differs, _)) => {
            let head = "run.json or the sweep's command line records a ";
            Err(invalid(text!(
                head,
                *differs,
                " the scenario row does not set"
            )))
        }
    }
}

/// `entry_counts` holds a status entry to counts a sweep writes: `pass` and `caught` together at most
/// `runs`, `covered` at most `pass`, each `caught_rules` count and their sum at most `caught`, and each
/// reached event's `runs` at most `covered` and at most its `total`, which is at most `runs` times
/// 2^32 - 1.
///
/// # Errors
///
/// `entry_counts` returns `INVALID` for a member that is no count, a `caught_rules` or `reached` that is
/// no object, and counts outside those bounds.
pub fn entry_counts(profile: &Text, entry: &Object) -> Result<(), Verdict> {
    let what = text!("profile ", profile);
    let mut written = Object::new();
    for name in ["runs", "pass", "covered", "caught", "replays"] {
        if let Some(value) = entry.get(name) {
            counted(value, &Text::from(name), &what)?;
            written.insert(name, value.clone());
        }
    }
    let of = |name: &str| u128::from(natural(held(&written, name)).unwrap_or(0));
    let empty = Value::Object(Object::new());
    let rules = entry.get("caught_rules").unwrap_or(&empty);
    let Some(rules) = object(rules) else {
        return Err(invalid(text!(
            what,
            " records caught_rules as ",
            shown(rules)
        )));
    };
    let mut buckets = Vec::new();
    for (name, value) in rules.iter() {
        buckets.push(counted(value, name, &what)?);
    }
    let (caught, sum) = (of("caught"), total(buckets.iter().copied()));
    let over = buckets.iter().any(|&bucket| u128::from(bucket) > caught);
    if of("pass") + caught > of("runs") || of("covered") > of("pass") || over || sum > caught {
        let counts = json::line_sorted(&Value::Object(written.clone()));
        let detail = text!(
            profile,
            " records counts no sweep writes: ",
            counts,
            ", caught_rules summing to ",
            sum.to_string()
        );
        return Err(invalid(detail));
    }
    let reached = entry.get("reached").unwrap_or(&empty);
    let Some(reached) = object(reached) else {
        return Err(invalid(text!(what, " records reached as ", shown(reached))));
    };
    for (event, counts) in reached.iter() {
        let what = text!(profile, "'s reached.", event);
        let (got, times) = (
            count(counts, "runs", &what)?,
            count(counts, "total", &what)?,
        );
        if u128::from(got) > of("covered") {
            let rule = ", more than its covered passes";
            let got = got.to_string();
            let detail = text!(
                profile,
                " records ",
                got,
                " covered passes that reached ",
                event,
                rule
            );
            return Err(invalid(detail));
        }
        if got > times || u128::from(times) > u128::from(got) * u128::from(u32::MAX) {
            let (got, times) = (got.to_string(), times.to_string());
            let detail = text!(
                profile,
                " records ",
                got,
                " passes that reached ",
                event,
                " ",
                times,
                " times, which no sweep writes"
            );
            return Err(invalid(detail));
        }
    }
    Ok(())
}

/// `uncredited` sums the entry's `uncredited` counts, the runs that ended unsuccessful or inconclusive.
///
/// # Errors
///
/// `uncredited` returns `INVALID` for a member that is no object of counts.
pub fn uncredited(profile: &Text, entry: &Object) -> Result<u128, Verdict> {
    let rules = held(entry, "uncredited");
    let Some(counts) = object(rules) else {
        let detail = text!("profile ", profile, " records uncredited as ", shown(rules));
        return Err(invalid(detail));
    };
    let what = text!("profile ", profile, "'s uncredited");
    let mut sum = 0;
    for (rule, value) in counts.iter() {
        sum += u128::from(counted(value, rule, &what)?);
    }
    Ok(sum)
}

fn keys_of(entry: &Value) -> Result<&Object, Verdict> {
    object(member(entry, "suspect_keys"))
        .ok_or_else(|| fault("a status entry lost its suspect_keys"))
}

fn under(keys: &Object, key: &Text) -> u64 {
    keys.get_text(key).and_then(natural).unwrap_or(0)
}

/// `recorded` gives the status of a run whose records agree: the sweep returned by itself with exit 0
/// or 1 and ran at least `--for`; the root holds the archive's build, the archive verified and no
/// process was left; the sweep ran what the row sets; each status entry holds a control marker,
/// positive suspect key counts that sum to its suspects and counts a sweep writes; the controls totals
/// equal the sums over the control entries; the run ranges and the history agree with the status; each
/// listed suspect is a run of this campaign, build and counts under a key of its class that its profile
/// counts; no profile lists or counts a suspect of class `replay differs`, or counts more suspects
/// under `other` than it lists distinct lines; and the findings read.
///
/// # Errors
///
/// `recorded` returns the verdict of the first of those rules that fails.
pub fn recorded(scenario: &Object, evidence: &mut Evidence) -> Result<Object, Verdict> {
    recorded_exit(evidence)?;
    let run = evidence.run().clone();
    let get = |key: &str| held(&run, key);
    let build =
        string(get("system_build")).ok_or_else(|| fault("the run record lost its build"))?;
    if string(get("root_build")) != Some(build) {
        let root = shown(get("root_build"));
        let detail = text!(
            "the root names build ",
            root,
            " and the archive's build is ",
            build
        );
        return Err(invalid(detail));
    }
    let restored = get("restored");
    let verified = *member(restored, "archive_verified") == Value::Bool(true);
    let unchanged = string(get("archive_build_after")) == Some(build);
    if !equals(member(restored, "left_a_process"), 0) || !verified || !unchanged {
        let detail = text!(
            "restoration not shown: run.json records ",
            shown(restored),
            ", and a valid run left no process in a cgroup under its cgroup root and verified its \
             archive after its last run"
        );
        return Err(invalid(detail));
    }
    let (elapsed, asked) = (get("sweep_elapsed_s"), get("for_s"));
    if !(finite(elapsed) && whole(asked).is_some() && less(elapsed, asked) == Some(false)) {
        let detail = text!(
            "run.json marks the run complete and the sweep's status records ",
            shown(elapsed),
            " s against a --for of ",
            shown(asked),
            " s"
        );
        return Err(invalid(detail));
    }
    swept_setup(scenario, evidence)?;
    let status = evidence.status()?;
    let entries =
        object(held(&status, "profiles")).ok_or_else(|| fault("the status lost its profiles"))?;
    for (profile, entry) in entries.iter() {
        let marked = matches!(member(entry, "control"), Value::Bool(_));
        let keys = object(member(entry, "suspect_keys"));
        let positive = |keys: &Object| {
            keys.iter()
                .all(|(_, count)| natural(count).is_some_and(|n| n > 0))
        };
        let (Some(entry), true, Some(keys)) =
            (object(entry), marked, keys.filter(|keys| positive(keys)))
        else {
            let rule =
                " has no control marker true or false, or no suspect_keys counts of at least 1";
            return Err(invalid(text!("the status's entry for ", profile, rule)));
        };
        entry_counts(profile, entry)?;
        let what = text!("profile ", profile);
        let suspects = counted(held(entry, "suspects"), &Text::from("suspects"), &what)?;
        let keyed = total(keys.iter().filter_map(|(_, count)| natural(count)));
        if u128::from(suspects) != keyed {
            let (suspects, keyed) = (suspects.to_string(), keyed.to_string());
            let rule = " under its suspect_keys, and a sweep counts each suspect once in both";
            let detail = text!(profile, " counts ", suspects, " suspects and ", keyed, rule);
            return Err(invalid(detail));
        }
    }
    let controls: Vec<(&Text, &Value)> = entries
        .iter()
        .filter(|(_, entry)| *member(entry, "control") == Value::Bool(true))
        .map(|(profile, entry)| (profile, entry))
        .collect();
    let totals = held(&status, "controls");
    let what = Text::from("the status's controls");
    let width = u128::from(u64::MAX);
    let mut reported = Vec::new();
    for key in ["profiles", "runs", "caught", "missed"] {
        reported.push(u128::from(count(totals, key, &what)?));
    }
    let ended = [
        count(totals, "no_effect", &what)?,
        count(totals, "other", &what)?,
    ];
    reported.push(total(ended).min(width));
    let mut summed = vec![controls.len() as u128];
    for key in ["runs", "caught", "missed"] {
        let mut sum = 0;
        for (_, entry) in &controls {
            sum += u128::from(count(entry, key, &Text::from("a control"))?);
        }
        summed.push(sum.min(width));
    }
    let mut sum = 0;
    for (profile, entry) in &controls {
        sum += uncredited(
            profile,
            object(entry).ok_or_else(|| fault("a control entry is no object"))?,
        )?;
    }
    summed.push(sum.min(width));
    if reported != summed {
        let held: Vec<String> = summed.iter().map(u128::to_string).collect();
        let detail = format!(
            "the status's controls count {} profiles, {} runs, {} caught, {} missed and {} with no effect \
             or another ending, and its entries marked as controls hold {}",
            reported[0],
            reported[1],
            reported[2],
            reported[3],
            reported[4],
            held.join(", ")
        );
        return Err(Verdict::new(INVALID, detail));
    }
    ranges(&run, entries, evidence)?;
    let lines = evidence.suspects()?;
    suspects(&run, entries, &lines)?;
    evidence.findings()?;
    Ok(status)
}

/// The run record's run ranges and the history name each swept profile's campaign, counts and build,
/// start at run 0 and end at the status's next run number, which leaves room for the profile's runs.
fn ranges(run: &Object, entries: &Object, evidence: &mut Evidence) -> Result<(), Verdict> {
    let history = evidence.history()?;
    let swept = distinct(&evidence.profiles());
    let named: BTreeSet<Text> = swept
        .iter()
        .map(|profile| Text::from(profile.as_str()))
        .collect();
    let recorded = object(held(run, "runs"));
    let Some(recorded) = recorded.filter(|ranges| {
        let keys: BTreeSet<Text> = ranges.iter().map(|(key, _)| key.clone()).collect();
        keys == named
    }) else {
        let detail = "run.json's run ranges name other profiles than the swept ones";
        return Err(Verdict::new(INVALID, detail));
    };
    for profile in &swept {
        let line = history
            .get(profile)
            .ok_or_else(|| fault("the history lost a swept profile"))?;
        let entry = held(entries, profile);
        let spans = [held(line, "runs"), held(recorded, profile)];
        let what = text!("profile ", profile);
        let name = Text::from(profile.as_str());
        let cursor = count(entry, "next", &what)?;
        let mut first = true;
        for span in spans {
            first = first && object(span).is_some() && count(span, "first", &name)? == 0;
        }
        let mut next = true;
        for span in spans {
            let pair = |span: &Object| span.len() == 2 && span.get("first").is_some();
            next = next && count(span, "next", &name)? == cursor && object(span).is_some_and(pair);
        }
        let fields = [
            (
                "campaign",
                string(held(line, "campaign")) == string(held(run, "campaign")),
            ),
            ("counts", same(held(line, "counts"), held(run, "counts"))),
            (
                "build",
                string(held(line, "build")) == string(held(run, "system_build")),
            ),
            ("first run", first),
            ("next run", next),
            ("room for its runs", count(entry, "runs", &what)? <= cursor),
        ];
        if let Some((differs, _)) = fields.iter().find(|(_, agrees)| !agrees) {
            let head = "history.jsonl's line for ";
            let rule = " disagrees with the run record or the status on its ";
            return Err(invalid(text!(head, profile, rule, *differs)));
        }
    }
    Ok(())
}

/// Each listed suspect is a run of this campaign, build and counts inside its profile's run range, under
/// a key of its class that the profile's entry counts at least as often as the list holds it. A profile
/// counts at most as many suspects under `other` as the list holds distinct lines there, and the class
/// `replay differs` stands in no key and no line.
fn suspects(run: &Object, entries: &Object, lines: &[Value]) -> Result<(), Verdict> {
    let mut listed: BTreeMap<(&Text, &Text), u64> = BTreeMap::new();
    let mut others: BTreeMap<&Text, BTreeSet<String>> = BTreeMap::new();
    let lost = || fault("a suspect line lost a member");
    let mut differing = Vec::new();
    for line in lines {
        let text_at = |key: &str| string(member(line, key)).ok_or_else(lost);
        let (profile, key, class) = (text_at("profile")?, text_at("key")?, text_at("class")?);
        let number = whole(member(line, "run")).ok_or_else(lost)?;
        let entry = entries
            .get_text(profile)
            .filter(|entry| object(entry).is_some());
        let agrees = string(member(line, "campaign")) == string(held(run, "campaign"))
            && string(member(line, "build")) == string(held(run, "system_build"))
            && same(member(line, "counts"), held(run, "counts"));
        let inside = match entry.filter(|_| agrees) {
            None => false,
            Some(entry) => {
                let cursor = count(entry, "next", &text!("profile ", profile))?;
                *number < Integer::from(cursor)
            }
        };
        let Some(entry) = entry.filter(|_| inside) else {
            let rule = " under another campaign, build, counts or run range than this run's";
            let number = number.to_string();
            let detail = text!("suspects.jsonl lists run ", number, " of ", profile, rule);
            return Err(invalid(detail));
        };
        let held_here = listed.entry((profile, key)).or_insert(0);
        *held_here = held_here.saturating_add(1);
        let held_here = *held_here;
        if *key == "other" {
            others
                .entry(profile)
                .or_default()
                .insert(json::line_sorted(line));
        } else if identity(key).0 != *class {
            let (class, key) = (cut(class, 80).repr(), cut(key, 120).repr());
            let head = "suspects.jsonl lists a suspect of class ";
            let detail = text!(head, class, " under the key ", key, " of another class");
            return Err(invalid(detail));
        }
        let counted = under(keys_of(entry)?, key);
        if counted < held_here {
            let detail = text!(
                "suspects.jsonl lists ",
                held_here.to_string(),
                " suspects of ",
                profile,
                " under ",
                cut(key, 120).repr(),
                ", and the status counts ",
                counted.to_string()
            );
            return Err(invalid(detail));
        }
        if *class == "replay differs" {
            differing.push(text!(profile, ": ", key));
        }
    }
    let mut counted = Vec::new();
    for (profile, entry) in entries.iter() {
        for (key, _) in keys_of(entry)?.iter() {
            if identity(key).0 == "replay differs" {
                counted.push(text!(profile, ": ", key));
            }
        }
    }
    counted.sort();
    differing.sort();
    if let Some(first) = counted.first().or(differing.first()) {
        let head = "a run replayed with another ending in a fresh process, so the build's runs are not \
                    shown deterministic: ";
        return Err(invalid(text!(head, cut(first, 200))));
    }
    for (profile, entry) in entries.iter() {
        let lines = others.get(profile).map_or(0, BTreeSet::len);
        let counted = under(keys_of(entry)?, &Text::from("other"));
        if u128::from(counted) > lines as u128 {
            let detail = text!(
                profile,
                " counts ",
                counted.to_string(),
                " suspects under other and lists ",
                lines,
                ", so no record shows that none of them replayed with another ending"
            );
            return Err(invalid(detail));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "recorded_tests.rs"]
mod tests;
