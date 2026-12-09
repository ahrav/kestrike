//! A run's records agree with each other and with the scenario row before a judge compares a count:
//! the recorded sweep command, the run record, the status, the history and the listed suspects name one
//! campaign, build, set of counts and run range for each swept profile.
//!
//! Each function that takes an [`Evidence`] reads a run record that [`Evidence::check`] accepted against
//! the same scenario row. That check alone holds the record to its form, to its completion and stop
//! markers and to the scenario row's digest, so a caller runs it first, and a judge that installs a
//! view through [`Evidence::judged_as`] runs it on the record it read. A success here states that the
//! values the harness recorded agree with each other and with the row.
//!
//! When the status caps a sum at 2^64 - 1, the judge compares it with the saturating sum of the
//! entries' counts, each cut at 2^64 - 1 ([`Count::capped`]).

use std::collections::btree_map::Entry as Slot;
use std::collections::{BTreeMap, BTreeSet};

use crate::json::{self, Integer, Object, Text, Value};
use crate::python::less;
use crate::text::text;

use super::evidence::Evidence;
use super::record::recorded_exit;
use super::rows::{distinct, is_count_key, is_decimal, scenario_counts, scenario_profiles};
use super::values::{
    Count, Sum, count, counted, cut, equals, fault, held, member, natural, object, quoted, shown,
    string, total, whole,
};
use super::{INVALID, Verdict, finite, identity, nesting, same};

const SINGLES: [&str; 7] = [
    "--root",
    "--archive",
    "--campaign",
    "--profiles",
    "--workers",
    "--batch",
    "--for",
];

/// The number of each `--set` key of a recorded sweep command.
pub type Sets = BTreeMap<String, Integer>;

/// `sweep_options` reads the recorded sweep command line as pairs of an option and its value. Each of
/// `--root`, `--archive`, `--campaign`, `--profiles`, `--workers`, `--batch` and `--for` stands at most
/// once, with any value. `--set <key>=<number>` stands any number of times, once for a key: the key in
/// lowercase letters, digits and underscores, the number in decimal digits that begin with 1 to 9, or
/// the digit 0 alone.
///
/// # Errors
///
/// `sweep_options` returns `INVALID` for a value that is no list of strings, a list whose second word
/// is not `sweep` or whose length is odd, and the first pair outside those forms, a repeated option or
/// key included. A `--set` pair in its form whose number holds more than [`json::MAX_INTEGER_DIGITS`] digits
/// gives the `INVALID` verdict of a judge fault.
pub fn sweep_options(argv: &Value) -> Result<(BTreeMap<&'static str, Text>, Sets), Verdict> {
    let words: Option<Vec<&Text>> = match argv {
        Value::Array(words) => words.iter().map(string).collect(),
        _ => None,
    };
    let words = words.unwrap_or_default();
    if words.len() < 2 || *words[1] != "sweep" || !words.len().is_multiple_of(2) {
        let detail = "run.json records no sweep command line of option and value pairs";
        return Err(Verdict::new(INVALID, detail));
    }
    let (mut options, mut sets) = (BTreeMap::new(), BTreeMap::new());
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
                if *flag == "--set" && is_decimal(number) && !sets.contains_key(key) =>
            {
                let number = Integer::from_digits(false, number).ok_or_else(|| {
                    let digits = number.len();
                    fault(&format!(
                        "ValueError: Exceeds the limit ({}) for integer string conversion: value \
                         has {digits} digits; use sys.set_int_max_str_digits() to increase the limit",
                        json::MAX_INTEGER_DIGITS
                    ))
                })?;
                sets.insert(key.to_owned(), number);
            }
            (_, Some(single)) if !options.contains_key(single) => {
                options.insert(*single, value.clone());
            }
            _ => {
                let rule = "the recorded sweep command repeats or holds an option no run passes: ";
                let detail = text!(rule, flag, " ", cut(value, 80));
                return Err(Verdict::new(INVALID, detail));
            }
        }
    }
    Ok((options, sets))
}

/// `swept_setup` holds the run record, the recorded sweep command and the scenario row to one setup.
/// The recorded profile list is the row's list, name for name in its order, and for a control run
/// either that list or that list with the defect behind it.
///
/// # Errors
///
/// `swept_setup` returns the verdict of [`scenario_counts`], [`scenario_profiles`] or
/// [`sweep_options`] where one fails. Otherwise `INVALID` names the first field that fails its
/// comparison, in the order `workers`, `batch_s`, `for_s`, `deadline_s`, `counts`, `profiles`,
/// `campaign`, `root`, `archive`. A compared value nested past what the script's `same` encodes at
/// its depth is the `INVALID` verdict of a judge fault, ahead of the fields: `load.workers`,
/// `load.batch_s` and `load.for_s` beside a whole number of the record, then `deadline_s` of the
/// record and of the row, then the record's `counts`.
pub fn swept_setup(scenario: &Object, evidence: &Evidence) -> Result<(), Verdict> {
    let run = evidence.run();
    let load = held(scenario, "load");
    let counts = Value::Object(scenario_counts(scenario)?);
    let profiles = scenario_profiles(scenario)?;
    let (options, sets) = sweep_options(member(held(run, "commands"), "sweep"))?;
    // The script's `swept_setup` runs one call below `recorded`, its `agrees` one below that, and
    // `same` encodes 995 nested arrays and objects less the depth of its caller.
    let levels = 994usize.saturating_sub(evidence.frames.recorded);
    let loaded = ["workers", "batch_s", "for_s"]
        .into_iter()
        .filter(|key| whole(held(run, key)).is_some())
        .map(|key| (member(load, key), levels.saturating_sub(1)));
    let compared = [
        (held(run, "deadline_s"), levels),
        (held(scenario, "deadline_s"), levels),
        (held(run, "counts"), levels),
    ];
    if loaded
        .chain(compared)
        .any(|(value, levels)| nesting(value) > levels)
    {
        let words = "RecursionError: maximum recursion depth exceeded while encoding a JSON object";
        return Err(fault(words));
    }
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
    let set = |(key, count): &(Text, Value)| {
        let number = key.to_str().and_then(|key| sets.get(key));
        number.is_some() && number == whole(count)
    };
    let set_alike =
        object(&counts).is_some_and(|row| row.len() == sets.len() && row.iter().all(set));
    let swept = evidence.profiles();
    let named =
        matches!(held(run, "profiles"), Value::Array(listed) if listed.len() == swept.len());
    let mut with_defect = profiles.clone();
    with_defect.extend(evidence.defect().to_str().map(str::to_owned));
    let allowed = named && (swept == profiles || (!evidence.live() && swept == with_defect));
    let joined = Text::from(swept.join(","));
    let fields = [
        ("workers", agrees("workers", "--workers")),
        ("batch_s", agrees("batch_s", "--batch")),
        ("for_s", agrees("for_s", "--for")),
        (
            "deadline_s",
            same(held(run, "deadline_s"), held(scenario, "deadline_s")),
        ),
        ("counts", same(held(run, "counts"), &counts) && set_alike),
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
            let rule = " the scenario row does not set";
            Err(Verdict::new(INVALID, text!(head, *differs, rule)))
        }
    }
}

/// `entry_counts` holds a status entry to counts a sweep writes: `pass` and `caught` together at most
/// `runs`, `covered` at most `pass`, and the sum of the `caught_rules` counts at most `caught`. Each
/// reached event's `runs` is at most the entry's `covered` and at most that event's `total`, and that
/// `total` is at most that event's `runs` times (2^32 - 1). An absent count is 0.
///
/// # Errors
///
/// `entry_counts` returns `INVALID` for a present `runs`, `pass`, `covered`, `caught` or `replays`, a
/// `caught_rules` member or an event's `runs` or `total` that [`counted`] refuses, for a `caught_rules`
/// or `reached` that is no object, and for counts outside those bounds.
pub fn entry_counts(profile: &Text, entry: &Object) -> Result<(), Verdict> {
    let what = text!("profile ", profile);
    let mut written = Vec::new();
    for name in ["runs", "pass", "covered", "caught", "replays"] {
        if let Some(value) = entry.get(name) {
            written.push((name, counted(value, &Text::from(name), &what)?));
        }
    }
    let of = |name: &str| {
        let found = written.iter().find(|(written, _)| *written == name);
        found.map_or(Count::ZERO, |(_, number)| number.clone())
    };
    let empty = Value::Object(Object::new());
    let rules = entry.get("caught_rules").unwrap_or(&empty);
    let Some(rules) = object(rules) else {
        let detail = text!(what, " records caught_rules as ", shown(rules));
        return Err(Verdict::new(INVALID, detail));
    };
    let mut buckets = Vec::with_capacity(rules.len());
    for (name, value) in rules.iter() {
        buckets.push(counted(value, name, &what)?);
    }
    let sum = total(&buckets);
    let (runs, pass, caught, covered) = (of("runs"), of("pass"), of("caught"), of("covered"));
    if pass.plus(&caught) > runs || covered > pass || sum > caught {
        let mut counts = Object::new();
        for (name, count) in &written {
            counts.insert(*name, Value::Integer(count.integer()));
        }
        let detail = text!(
            profile,
            " records counts no sweep writes: ",
            json::line_sorted(&Value::Object(counts)),
            ", caught_rules summing to ",
            sum.printed()?.to_string()
        );
        return Err(Verdict::new(INVALID, detail));
    }
    let reached = entry.get("reached").unwrap_or(&empty);
    let Some(reached) = object(reached) else {
        let detail = text!(what, " records reached as ", shown(reached));
        return Err(Verdict::new(INVALID, detail));
    };
    for (event, counts) in reached.iter() {
        let what = text!(profile, "'s reached.", event);
        let (got, times) = (
            count(counts, "runs", &what)?,
            count(counts, "total", &what)?,
        );
        if got > covered {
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
            return Err(Verdict::new(INVALID, detail));
        }
        if got > times || !times.at_most_times(&got, u32::MAX) {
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
            return Err(Verdict::new(INVALID, detail));
        }
    }
    Ok(())
}

/// `uncredited` sums the entry's `uncredited` counts, the runs that ended unsuccessful or inconclusive.
/// An empty object sums to zero.
///
/// # Errors
///
/// `uncredited` returns `INVALID` for an `uncredited` that is absent or no object and for a member of
/// it that [`counted`] refuses.
pub fn uncredited(profile: &Text, entry: &Object) -> Result<Sum, Verdict> {
    let mut ended = Vec::new();
    each_uncredited(profile, entry, |count| ended.push(count))?;
    Ok(total(&ended))
}

/// `each_uncredited` gives `take` each count of the entry's `uncredited` object in document order.
fn each_uncredited(
    profile: &Text,
    entry: &Object,
    mut take: impl FnMut(Count),
) -> Result<(), Verdict> {
    let rules = held(entry, "uncredited");
    let Some(counts) = object(rules) else {
        let detail = text!("profile ", profile, " records uncredited as ", shown(rules));
        return Err(Verdict::new(INVALID, detail));
    };
    let what = text!("profile ", profile, "'s uncredited");
    for (rule, value) in counts.iter() {
        take(counted(value, rule, &what)?);
    }
    Ok(())
}

/// A status entry in the form [`Entries::read`] accepts, with its suspect key counts as numbers.
struct Entry<'a> {
    profile: &'a Text,
    entry: &'a Object,
    keys: BTreeMap<&'a Text, Count>,
}

impl Entry<'_> {
    fn under(&self, key: &Text) -> &Count {
        self.keys.get(key).unwrap_or(&Count::ZERO)
    }

    fn count(&self, key: &str) -> Result<Count, Verdict> {
        let what = text!("profile ", self.profile);
        counted(held(self.entry, key), &Text::from(key), &what)
    }
}

/// The status entries in document order, with the place of each profile's entry.
struct Entries<'a> {
    listed: Vec<Entry<'a>>,
    places: BTreeMap<&'a Text, usize>,
}

impl<'a> Entries<'a> {
    /// `read` holds each entry of the status, in document order, to a boolean control marker, suspect
    /// key counts of at least 1, the bounds of [`entry_counts`], and a `suspects` count that equals
    /// the sum of its suspect key counts.
    fn read(status: &'a Object) -> Result<Self, Verdict> {
        let profiles = object(held(status, "profiles"))
            .ok_or_else(|| fault("the status lost its profiles"))?;
        let mut listed = Vec::with_capacity(profiles.len());
        for (profile, entry) in profiles.iter() {
            let marked = matches!(member(entry, "control"), Value::Bool(_));
            let positive = |number: &Value| natural(number).filter(|number| *number > 0);
            let keys = object(member(entry, "suspect_keys")).and_then(|keys| {
                let counts = keys
                    .iter()
                    .map(|(key, number)| positive(number).map(|number| (key, number)));
                counts.collect::<Option<BTreeMap<_, _>>>()
            });
            let (Some(entry), true, Some(keys)) = (object(entry), marked, keys) else {
                let rule =
                    " has no control marker true or false, or no suspect_keys counts of at least 1";
                let detail = text!("the status's entry for ", profile, rule);
                return Err(Verdict::new(INVALID, detail));
            };
            entry_counts(profile, entry)?;
            let listed_sum = counted(
                held(entry, "suspects"),
                &Text::from("suspects"),
                &text!("profile ", profile),
            )?;
            let keyed = total(keys.values());
            if keyed != listed_sum {
                let (sum, keyed) = (listed_sum.to_string(), keyed.printed()?.to_string());
                let rule = " under its suspect_keys, and a sweep counts each suspect once in both";
                let detail = text!(profile, " counts ", sum, " suspects and ", keyed, rule);
                return Err(Verdict::new(INVALID, detail));
            }
            listed.push(Entry {
                profile,
                entry,
                keys,
            });
        }
        let places = listed.iter().enumerate();
        let places = places
            .map(|(place, entry)| (entry.profile, place))
            .collect();
        Ok(Self { listed, places })
    }

    fn of(&self, profile: &Text) -> Option<&Entry<'a>> {
        self.places.get(profile).map(|&place| &self.listed[place])
    }
}

/// The root holds the archive's build, the run left no process and verified its archive, whose build
/// after the last run is the system build, and the sweep's final elapsed time is finite and at least
/// `--for`. A sweep that an outside signal stopped within its last drain reports such a time too.
fn restored(run: &Object) -> Result<(), Verdict> {
    let get = |key: &str| held(run, key);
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
        return Err(Verdict::new(INVALID, detail));
    }
    let host = get("restored");
    let verified = *member(host, "archive_verified") == Value::Bool(true);
    let unchanged = string(get("archive_build_after")) == Some(build);
    if !equals(member(host, "left_a_process"), 0) || !verified || !unchanged {
        let detail = text!(
            "restoration not shown: run.json records ",
            shown(host),
            ", and a valid run left no process in a cgroup under its cgroup root and verified its \
             archive after its last run"
        );
        return Err(Verdict::new(INVALID, detail));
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
        return Err(Verdict::new(INVALID, detail));
    }
    Ok(())
}

/// `recorded` gives the status of a run whose records agree. Its rules run in this order:
///
/// 1. The sweep returned by itself with exit 0 or 1 ([`recorded_exit`]).
/// 2. The root holds the archive's build, the run restored its host, and the sweep's final elapsed
///    time is at least `--for`, which a sweep stopped within its last drain reports too.
/// 3. The sweep ran what the row sets ([`swept_setup`]).
/// 4. The status reads, and each of its entries holds a boolean control marker, suspect key counts of
///    at least 1 that sum to its `suspects`, and counts a sweep writes ([`entry_counts`]).
/// 5. The controls totals equal the entries marked as controls: `profiles` is their number; `runs`,
///    `caught` and `missed` are the sums of those counts, each sum capped at 2^64 - 1; and `no_effect`
///    plus `other`, one total capped at 2^64 - 1, is the sum of their `uncredited` counts under the
///    same cap.
/// 6. The run ranges and the history name each swept profile's campaign, counts and build, start at
///    run 0 and end at the status's next run number, which leaves room for the profile's runs.
/// 7. Each listed suspect is a run of this campaign, build and counts below its profile's next run
///    number. Its key is `other`, which takes a line of any class, or a key of the line's class. The
///    profile's entry counts each key at least as often as the list holds it.
/// 8. `recorded` refuses the class `replay differs` in a suspect key of any entry and in any listed
///    line, a line under `other` included.
/// 9. Each profile lists at least as many distinct lines under `other`, compared as whole records, as
///    its entry counts there.
/// 10. The findings read ([`Evidence::findings`]).
///
/// The status states that the recorded values agree; a judge's verdict rests on further rules.
///
/// # Errors
///
/// `recorded` returns the verdict of the first of those rules that fails.
pub fn recorded(scenario: &Object, evidence: &mut Evidence) -> Result<Object, Verdict> {
    recorded_exit(evidence)?;
    restored(evidence.run())?;
    swept_setup(scenario, evidence)?;
    let status = evidence.status()?;
    let entries = Entries::read(&status)?;
    controls(&status, &entries)?;
    ranges(&entries, evidence)?;
    let lines = evidence.suspects()?;
    suspects(evidence.run(), &entries, &lines)?;
    evidence.findings()?;
    drop(entries);
    Ok(status)
}

/// The status's `controls` totals equal the counts of the entries marked as controls, in the order
/// `profiles`, `runs`, `caught`, `missed` and the endings: `no_effect` plus `other` against the sum of
/// the entries' `uncredited` counts. Each sum over the entries and the total of the two endings is
/// capped at 2^64 - 1.
fn controls(status: &Object, entries: &Entries<'_>) -> Result<(), Verdict> {
    let is_control = |entry: &&Entry<'_>| *held(entry.entry, "control") == Value::Bool(true);
    let marked: Vec<&Entry<'_>> = entries.listed.iter().filter(is_control).collect();
    let totals = held(status, "controls");
    let what = Text::from("the status's controls");
    let total_of = |key: &str| count(totals, key, &what);
    let reported = [
        total_of("profiles")?,
        total_of("runs")?,
        total_of("caught")?,
        total_of("missed")?,
        Count::from(total_of("no_effect")?.plus(&total_of("other")?).capped()),
    ];
    let control = Text::from("a control");
    let sum_of = |key: &str| {
        let mut sum = 0_u64;
        for entry in &marked {
            let count = counted(held(entry.entry, key), &Text::from(key), &control)?;
            sum = sum.saturating_add(count.capped());
        }
        Ok::<u64, Verdict>(sum)
    };
    let ended = || {
        let mut sum = 0_u64;
        for entry in &marked {
            let add = |count: Count| sum = sum.saturating_add(count.capped());
            each_uncredited(entry.profile, entry.entry, add)?;
        }
        Ok::<u64, Verdict>(sum)
    };
    let summed = [
        marked.len() as u64,
        sum_of("runs")?,
        sum_of("caught")?,
        sum_of("missed")?,
        ended()?,
    ];
    if reported != summed {
        let sums = summed.map(|sum| sum.to_string());
        let detail = format!(
            "the status's controls count {} profiles, {} runs, {} caught, {} missed and {} with no effect \
             or another ending, and its entries marked as controls hold {}",
            reported[0],
            reported[1],
            reported[2],
            reported[3],
            reported[4],
            sums.join(", ")
        );
        return Err(Verdict::new(INVALID, detail));
    }
    Ok(())
}

/// For each swept profile, the run range of `run.json` and the range of its history line start at run 0
/// and end at the next run number of the profile's status entry, which is at least the entry's `runs`,
/// and the history line names the run's campaign, counts and build. The history holds one line for
/// each swept profile, and the range keys of `run.json` are exactly the history's profile names.
fn ranges(entries: &Entries<'_>, evidence: &mut Evidence) -> Result<(), Verdict> {
    let history = evidence.history()?;
    let run = evidence.run();
    let known = |profile: &str| history.contains_key(profile);
    let written = object(held(run, "runs")).filter(|ranges| ranges.len() == history.len());
    let written: Option<BTreeMap<&str, &Value>> = written.and_then(|ranges| {
        let named = ranges.iter().map(|(profile, span)| {
            let name = profile.to_str().filter(|name| known(name));
            name.map(|name| (name, span))
        });
        named.collect()
    });
    let Some(by_profile) = written else {
        let detail = "run.json's run ranges name other profiles than the swept ones";
        return Err(Verdict::new(INVALID, detail));
    };
    for profile in distinct(&evidence.profiles()) {
        let lost = || fault("the history lost a swept profile");
        let line = history.get(&profile).ok_or_else(lost)?;
        let range = *by_profile.get(profile.as_str()).ok_or_else(lost)?;
        let name = Text::from(profile.as_str());
        let what = text!("profile ", name);
        let entry = entries.of(&name).map(|entry| entry.entry);
        let of_entry = |key: &str| {
            let value = entry.map_or(&Value::Null, |entry| held(entry, key));
            counted(value, &Text::from(key), &what)
        };
        let spans = [held(line, "runs"), range];
        let cursor = of_entry("next")?;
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
            ("room for its runs", of_entry("runs")? <= cursor),
        ];
        if let Some((differs, _)) = fields.iter().find(|(_, agrees)| !agrees) {
            let head = "history.jsonl's line for ";
            let rule = " disagrees with the run record or the status on its ";
            return Err(Verdict::new(INVALID, text!(head, name, rule, *differs)));
        }
    }
    Ok(())
}

/// Each listed suspect is a run of this campaign, build and counts below its profile's next run number.
/// Its key is `other`, which takes a line of any class, or a key of the line's class, and the profile's
/// entry counts that key at least as often as the list holds it. The class `replay differs` in a
/// suspect key of any entry or in any listed line causes validation to fail. Each profile lists at
/// least as many distinct lines under `other`, compared as whole records, as its entry counts there.
fn suspects(run: &Object, entries: &Entries<'_>, lines: &[Value]) -> Result<(), Verdict> {
    let mut listed: BTreeMap<(&Text, &Text), u64> = BTreeMap::new();
    let mut others: BTreeMap<&Text, BTreeSet<String>> = BTreeMap::new();
    let mut cursors: BTreeMap<&Text, Count> = BTreeMap::new();
    let lost = || fault("a suspect line lost a member");
    let mut differing = Vec::new();
    for line in lines {
        let text_at = |key: &str| string(member(line, key)).ok_or_else(lost);
        let (profile, key, class) = (text_at("profile")?, text_at("key")?, text_at("class")?);
        let number = natural(member(line, "run")).ok_or_else(lost)?;
        let outside = || {
            let rule = " under another campaign, build, counts or run range than this run's";
            let number = number.to_string();
            let detail = text!("suspects.jsonl lists run ", number, " of ", profile, rule);
            Verdict::new(INVALID, detail)
        };
        let agrees = string(member(line, "campaign")) == string(held(run, "campaign"))
            && string(member(line, "build")) == string(held(run, "system_build"))
            && same(member(line, "counts"), held(run, "counts"));
        let entry = entries.of(profile).filter(|_| agrees).ok_or_else(outside)?;
        let cursor = match cursors.entry(profile) {
            Slot::Occupied(slot) => slot.into_mut(),
            Slot::Vacant(slot) => slot.insert(entry.count("next")?),
        };
        if number >= *cursor {
            return Err(outside());
        }
        let held_here = listed.entry((profile, key)).or_insert(0);
        *held_here = held_here.saturating_add(1);
        let held_here = *held_here;
        if *key == "other" {
            others
                .entry(profile)
                .or_default()
                .insert(json::line_sorted(line));
        } else if identity(key).0 != *class {
            let (class, key) = (quoted(&cut(class, 80)), quoted(&cut(key, 120)));
            let head = "suspects.jsonl lists a suspect of class ";
            let detail = text!(head, class, " under the key ", key, " of another class");
            return Err(Verdict::new(INVALID, detail));
        }
        let status_count = entry.under(key);
        if *status_count < held_here {
            let detail = text!(
                "suspects.jsonl lists ",
                held_here.to_string(),
                " suspects of ",
                profile,
                " under ",
                quoted(&cut(key, 120)),
                ", and the status counts ",
                status_count.to_string()
            );
            return Err(Verdict::new(INVALID, detail));
        }
        if *class == "replay differs" {
            differing.push(text!(profile, ": ", key));
        }
    }
    let mut replay_keys = Vec::new();
    for entry in &entries.listed {
        let differs = |key: &&&Text| identity(key).0 == "replay differs";
        let keys = entry.keys.keys().filter(differs);
        replay_keys.extend(keys.map(|key| text!(entry.profile, ": ", *key)));
    }
    replay_keys.sort();
    differing.sort();
    if let Some(first) = replay_keys.first().or(differing.first()) {
        let head = "a run replayed with another ending in a fresh process, so the build's runs are not \
                    shown deterministic: ";
        return Err(Verdict::new(INVALID, text!(head, cut(first, 200))));
    }
    let other = Text::from("other");
    for entry in &entries.listed {
        let distinct_lines = others.get(entry.profile).map_or(0, BTreeSet::len);
        let other_count = entry.under(&other);
        if *other_count > distinct_lines as u64 {
            let detail = text!(
                entry.profile,
                " counts ",
                other_count.to_string(),
                " suspects under other and lists ",
                distinct_lines,
                ", so no record shows that none of them replayed with another ending"
            );
            return Err(Verdict::new(INVALID, detail));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "recorded_tests.rs"]
mod tests;
