//! The invariant judge reports a break only through the row's rule, its text in `control.expect` and its
//! obligation code in `witness.obligation`, and only on records a verdict can rest on.
//!
//! A control run is broken when its defect counts a caught run under the rule's text; a defect whose
//! listing declares a failure declares exactly the row's violation, and any other declaration leaves
//! the row invalid. A live run is
//! broken when a suspect key of a scenario profile carries the row's obligation and the digest of its
//! rule and a finding of campaign confirm reproduced one of the key's listed runs, or when a history of
//! the scenario declares exactly the row's violation and counts a caught run under the text. A suspect
//! under the rule that confirm did not reproduce, a violation key whose rule is unreadable and a
//! declared violation with caught runs under other texts each leave the row invalid where no break is
//! shown.
//!
//! [`Validity`] delegates to [`validity`] for a scenario row.

use std::collections::{BTreeMap, BTreeSet};

use crate::json::{Integer, Object, Text, Value};
use crate::python;
use crate::text::text;

use super::evidence::{Evidence, Frames};
use super::judge::{Family, Section};
use super::listing::{Declared, declaration, kinds};
use super::rows::{distinct, scenario_profiles};
use super::values::{
    self, Count, count, counted, cut, fault, held, member, named, natural, object, string, total,
    whole,
};
use super::verdicts::{held_run, trusted, validity};
use super::{BROKEN, Code, HELD, INVALID, Verdict, identity, rule_digest};

/// The judge of a history or state invariant on a run of a scenario that lists it.
pub struct Invariant;

/// The judge of a run's validity for its scenario row. It gives held for a valid run, invalid for a run
/// that shows nothing about the scenario and incomplete for one that stopped early.
pub struct Validity;

impl Family for Validity {
    fn section(&self) -> Section {
        Section::Scenarios
    }

    fn decide(
        &mut self,
        _: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        Ok((HELD, validity(scenario, evidence)?))
    }
}

fn invalid(detail: Text) -> Verdict {
    Verdict::new(INVALID, detail)
}

/// # Errors
///
/// `rule_of` returns `INVALID` for a row without a rule text that is a string with content, or without
/// an obligation code that is an integer from 1 through 255.
fn rule_of(row: &Object) -> Result<(&Text, u8), Verdict> {
    let rule = string(member(held(row, "control"), "expect")).filter(|rule| !rule.is_empty());
    let code = natural(member(held(row, "witness"), "obligation"));
    let code = code
        .and_then(|code| code.narrow())
        .and_then(|code| u8::try_from(code).ok())
        .filter(|&code| code > 0);
    rule.zip(code).ok_or_else(|| {
        let rule = ": the row needs its rule text as control.expect and its obligation code, 1 to 255, as \
                    witness.obligation";
        invalid(text!(named(held(row, "id")), rule))
    })
}

/// `caught_under` gives how many caught runs the entry's `caught_rules` counts under `rule`, with the
/// map. The map's counts sum to at most the entry's caught runs, which are at most its runs.
fn caught_under<'a>(
    entry: &'a Value,
    rule: &Text,
    what: &Text,
) -> Result<(Count, &'a Object), Verdict> {
    let Some(rules) = object(member(entry, "caught_rules")) else {
        return Err(invalid(text!(what, " records no caught_rules")));
    };
    let mut counts = Vec::new();
    for (name, value) in rules.iter() {
        counts.push(counted(value, name, what)?);
    }
    let (caught, runs) = (count(entry, "caught", what)?, count(entry, "runs", what)?);
    let sum = total(&counts);
    if sum > caught || caught > runs {
        let sum = sum.printed()?;
        let detail = format!(
            "{what} counts {sum} caught runs under its rules, {caught} caught runs and {runs} runs"
        );
        return Err(Verdict::new(INVALID, detail));
    }
    let under = rules.get_text(rule).and_then(natural);
    Ok((under.unwrap_or(Count::ZERO), rules))
}

/// `reproduced` gives the ids of the verified findings of kind violation whose job is one of the listed
/// suspects `lines`: the run's campaign, the suspect's profile, run number, build and seed, each count
/// the run overrides at the run's value, and an observed identity that is the suspect's key. The lines
/// form an index keyed by profile and run number; each finding reads the lines for its pair.
fn reproduced(run: &Object, lines: &[&Value], findings: &[Value]) -> Vec<Text> {
    let mut by_run: BTreeMap<(&Text, &Integer), Vec<&Value>> = BTreeMap::new();
    for line in lines {
        let job = string(member(line, "profile")).zip(whole(member(line, "run")));
        if let Some(job) = job {
            by_run.entry(job).or_default().push(line);
        }
    }
    let mut found = Vec::new();
    for finding in findings {
        let verified = member(finding, "verified");
        let job = member(member(verified, "admission"), "job");
        let experiment = member(job, "experiment");
        let observed = string(member(
            member(member(verified, "artifact"), "summary"),
            "identity",
        ));
        let (profile, number) = (
            string(member(experiment, "profile")),
            whole(member(experiment, "run")),
        );
        let (pins, counts) = (
            object(member(experiment, "pins")),
            object(member(experiment, "counts")),
        );
        let seed = whole(member(job, "seed"));
        let parts = (observed, profile, number, seed, pins, counts);
        let (Some(observed), Some(profile), Some(number), Some(seed), Some(pins), Some(counts)) =
            parts
        else {
            continue;
        };
        let campaign = string(member(experiment, "campaign"));
        let violation = string(member(verified, "kind")).is_some_and(|kind| *kind == "violation");
        if !violation || campaign.is_none() || campaign != string(held(run, "campaign")) {
            continue;
        }
        let overridden = object(held(run, "counts")).is_some_and(|set| {
            let same = |(key, value): &(Text, Value)| {
                let held = counts.get_text(key).filter(|held| whole(held).is_some());
                held.is_some_and(|held| python::equal(held, value))
            };
            set.iter().all(same)
        });
        let key = text!("violation: ", observed);
        let confirms = |line: &&Value| {
            string(member(line, "build"))
                .is_some_and(|build| string(held(pins, "build")) == Some(build))
                && whole(member(line, "seed")) == Some(seed)
                && string(member(line, "key")) == Some(&key)
        };
        let listed = || by_run.get(&(profile, number));
        if overridden && listed().is_some_and(|lines| lines.iter().any(confirms)) {
            found.extend(string(member(finding, "id")).cloned());
        }
    }
    found
}

/// `known_issues` gives `#<issue>` for each known-findings row of the status that lists a matched key
/// under its profile and holds a positive integer issue.
fn known_issues(status: &Object, matched: &BTreeSet<(String, Text)>) -> Vec<String> {
    let rows = match held(status, "known") {
        Value::Array(rows) => rows.as_slice(),
        _ => &[],
    };
    let mut issues = Vec::new();
    for row in rows {
        let keys = member(row, "keys");
        let issue = whole(member(row, "issue")).filter(|issue| **issue > Integer::from(0u64));
        let explains = |(profile, key): &(String, Text)| match member(keys, profile) {
            Value::Array(listed) => listed.iter().any(|listed| string(listed) == Some(key)),
            _ => false,
        };
        if let Some(issue) =
            issue.filter(|_| object(keys).is_some() && matched.iter().any(explains))
        {
            issues.push(format!("#{issue}"));
        }
    }
    issues
}

impl Family for Invariant {
    fn section(&self) -> Section {
        Section::Invariants
    }

    /// `chaos/judges/core/invariant.py` calls `trusted` from `decide`, so its `recorded` runs at
    /// depth 5 of the interpreter's call stack.
    fn frames(&self) -> Frames {
        Frames::under(5)
    }

    fn footprint(&self) -> crate::chaos_judges::core::interpreter::Footprint {
        crate::chaos_judges::core::interpreter::INVARIANT
    }

    fn decide(
        &mut self,
        row: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        let (rule, code) = rule_of(row)?;
        let status = trusted(scenario, evidence)?;
        let entries = object(held(&status, "profiles"))
            .ok_or_else(|| fault("the status lost its profiles"))?;
        let entry = |profile: &str| {
            entries
                .get(profile)
                .ok_or_else(|| fault("the status lost a swept profile"))
        };
        for profile in distinct(&evidence.profiles()) {
            kinds(evidence, &status, &profile)?;
        }
        let quoted = text!("\"", rule, "\" (obligation ", i32::from(code), ")");
        let expected = Some(Declared::Violation(code, rule.clone()));
        if !evidence.live() {
            let defect = evidence.defect();
            let name = defect
                .to_str()
                .ok_or_else(|| fault("the control's name is no name"))?;
            let declared = declaration(evidence, name)?;
            let fails = string(member(
                member(held(evidence.run(), "listing"), name),
                "fails",
            ));
            if let Some(fails) = fails.filter(|_| declared != expected) {
                let fails = values::quoted(&cut(fails, 300));
                let head = text!("the control ", defect, " declares ", fails);
                return Err(invalid(text!(
                    head,
                    ", and the row checks the violation ",
                    quoted
                )));
            }
            let what = text!("the control ", defect);
            let (caught, rules) = caught_under(entry(name)?, rule, &what)?;
            if caught > 0 {
                let times = format!(" was caught {caught} times under the row's rule ");
                return Ok((BROKEN, text!(what, times, quoted)));
            }
            let mut names: Vec<&Text> = rules.iter().map(|(name, _)| name).collect();
            names.sort();
            let names = Value::Array(
                names
                    .into_iter()
                    .map(|name| Value::String(name.clone()))
                    .collect(),
            );
            let head = text!(what, " has no caught run under the row's rule ", quoted);
            let detail = text!(head, "; it was caught under ", python::repr_3_9(&names));
            return Err(invalid(cut(&detail, 600)));
        }
        let profiles = distinct(&scenario_profiles(scenario)?);
        let digest = rule_digest(rule).ok_or_else(|| fault(&unencodable(rule)))?;
        let mut matched: BTreeSet<(String, Text)> = BTreeSet::new();
        // Each pending reason refuses held, and either path below that shows a break comes first. The
        // highest-priority pending reason supplies the invalid verdict's detail: the unreproduced
        // suspects, then the first unreadable key in profile and key order, then the first history
        // caught under other texts alone.
        let mut pending: Vec<Text> = Vec::new();
        let mut suspects = Vec::new();
        for profile in &profiles {
            let keys = object(member(entry(profile)?, "suspect_keys"))
                .ok_or_else(|| fault("a status entry lost its suspect_keys"))?;
            for (key, counted) in keys.iter() {
                match identity(key) {
                    (class, None, _) if class == "violation" => {
                        let head = " counts a violation whose rule the judge cannot read: ";
                        pending.push(text!(profile, head, values::quoted(&cut(key, 200))));
                    }
                    (class, Some(obligation), Some(hash))
                        if class == "violation"
                            && obligation == u32::from(code)
                            && hash == digest =>
                    {
                        matched.insert((profile.clone(), key.clone()));
                        suspects.extend(natural(counted));
                    }
                    _ => {}
                }
            }
        }
        if !matched.is_empty() {
            let listed = evidence.suspects()?;
            let of_key = |line: &&Value| {
                let place = string(member(line, "profile"))
                    .and_then(Text::to_str)
                    .zip(string(member(line, "key")));
                place.is_some_and(|(profile, key)| {
                    matched.contains(&(profile.to_owned(), key.clone()))
                })
            };
            let lines: Vec<&Value> = listed.iter().filter(of_key).collect();
            let findings = evidence.findings()?;
            let found = reproduced(evidence.run(), &lines, &findings);
            let names: BTreeSet<&str> = matched
                .iter()
                .map(|(profile, _)| profile.as_str())
                .collect();
            let names = names.into_iter().collect::<Vec<_>>().join(", ");
            let suspects = total(&suspects);
            let suspects = suspects.printed()?;
            let head = format!("{suspects} suspects of {names}");
            if !found.is_empty() {
                let issues = known_issues(&status, &matched);
                let cited = match issues.is_empty() {
                    true => String::new(),
                    false => format!(
                        "; the known-findings rows of {} explain them",
                        issues.join(", ")
                    ),
                };
                let ids = cut(&Text::join(", ", &found), 300);
                let confirmed =
                    format!("; campaign confirm reproduced {} as findings ", found.len());
                let rule = " ended in the violation of the row's rule ";
                return Ok((BROKEN, text!(head, rule, quoted, confirmed, ids, cited)));
            }
            let none = format!(
                ", and campaign confirm reproduced none of their {} listed runs as a finding",
                lines.len()
            );
            pending.insert(0, text!(head, " carry the row's rule ", quoted, none));
        }
        for profile in &profiles {
            if declaration(evidence, profile)? == expected {
                let what = text!("history ", profile);
                let (caught, _) = caught_under(entry(profile)?, rule, &what)?;
                if caught > 0 {
                    let head = format!(
                        "the history {profile} of the scenario declares the row's violation and was caught \
                         {caught} times under the row's rule "
                    );
                    return Ok((BROKEN, text!(head, quoted)));
                }
                let caught = count(entry(profile)?, "caught", &what)?;
                if caught > 0 {
                    let head = format!("the history {profile} declares the row's violation ");
                    let tail = format!(
                        " and has {caught} caught runs, none of which caught_rules counts under the row's text"
                    );
                    pending.push(text!(head, quoted, tail));
                }
            }
        }
        if let Some(first) = pending.into_iter().next() {
            return Err(invalid(first));
        }
        let detail = held_run(scenario, evidence, &status)?;
        let head = format!(
            "no violation under the row's rule: no violation suspect of {} carries the rule ",
            profiles.join(", ")
        );
        Ok((HELD, text!(head, quoted, "; ", detail)))
    }
}

/// `unencodable` gives the class and words of the `UnicodeEncodeError` that Python 3.9 raises when it
/// encodes `text` as UTF-8: the first run of surrogates, by its code point offsets.
fn unencodable(text: &Text) -> String {
    let surrogate = |code: &u32| (0xd800..0xe000).contains(code);
    let codes: Vec<u32> = text.code_points().collect();
    let start = codes.iter().position(surrogate).unwrap_or(0);
    let run = codes[start..]
        .iter()
        .take_while(|code| surrogate(code))
        .count();
    let place = match run {
        0 | 1 => {
            let code = codes.get(start).copied().unwrap_or(0);
            format!("character '\\u{code:04x}' in position {start}")
        }
        _ => format!("characters in position {start}-{}", start + run - 1),
    };
    format!("UnicodeEncodeError: 'utf-8' codec can't encode {place}: surrogates not allowed")
}

#[cfg(test)]
#[path = "invariant_tests.rs"]
mod tests;
