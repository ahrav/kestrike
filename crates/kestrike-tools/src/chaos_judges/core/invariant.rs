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
//! [`Validity`] delegates to [`validity`] for a scenario row. A refused reservation while deciding
//! either kind of row returns an invalid verdict with a `MemoryError` detail.

use std::collections::HashSet;

use crate::json::{Integer, Object, Text, Value};
use crate::python;
use crate::text::{try_format, try_join_str, try_text};

use super::evidence::{Evidence, Frames};
use super::forms::{try_identity, try_rule_digest};
use super::judge::{Family, Section};
use super::listing::{Declared, declaration, kinds};
use super::rows::{scenario_profiles, try_distinct};
use super::values::{
    Count, count, counted, fault, held, member, object, string, try_cut, try_named, try_natural,
    try_quoted, try_shown, try_total, whole,
};
use super::verdicts::{held_run, trusted, validity};
use super::{BROKEN, Code, HELD, INVALID, Verdict};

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
    let code = try_natural(member(held(row, "witness"), "obligation"))?;
    let code = code
        .and_then(|code| code.narrow())
        .and_then(|code| u8::try_from(code).ok())
        .filter(|&code| code > 0);
    let Some(pair) = rule.zip(code) else {
        let rule = ": the row needs its rule text as control.expect and its obligation code, 1 to 255, as \
                    witness.obligation";
        return Err(invalid(try_text!(try_named(held(row, "id"))?, rule)?));
    };
    Ok(pair)
}

/// `caught_under` gives how many caught runs the entry's `caught_rules` counts under `rule`, with the
/// map. The map's counts sum to at most the entry's caught runs, which are at most its runs.
fn caught_under<'a>(
    entry: &'a Value,
    rule: &Text,
    what: &Text,
) -> Result<(Count, &'a Object), Verdict> {
    let Some(rules) = object(member(entry, "caught_rules")) else {
        return Err(invalid(try_text!(what, " records no caught_rules")?));
    };
    let mut counts = Vec::new();
    counts.try_reserve_exact(rules.len())?;
    for (name, value) in rules.iter() {
        counts.push(counted(value, name, what)?);
    }
    let (caught, runs) = (count(entry, "caught", what)?, count(entry, "runs", what)?);
    let sum = try_total(&counts)?;
    if sum > caught || caught > runs {
        let sum = sum.printed()?;
        let detail = try_format(format_args!(
            "{what} counts {sum} caught runs under its rules, {caught} caught runs and {runs} runs"
        ))?;
        return Err(Verdict::new(INVALID, detail));
    }
    let under = rules.get_text(rule).map(try_natural).transpose()?.flatten();
    Ok((under.unwrap_or(Count::ZERO), rules))
}

/// `reproduced` gives the ids of the verified findings of kind violation whose job is one of the listed
/// suspects `lines`: the run's campaign, the suspect's profile, run number, build and seed, each count
/// the run overrides at the run's value, and an observed identity that is the suspect's key. The lines
/// form an index keyed by profile and run number; each finding reads the lines for its pair.
fn reproduced<'a>(
    campaign_name: &Value,
    run_counts: &Value,
    lines: &[&Value],
    findings: &'a [Value],
) -> Result<Vec<&'a Text>, Verdict> {
    let mut by_run = Vec::new();
    by_run.try_reserve_exact(lines.len())?;
    for line in lines {
        let job = string(member(line, "profile")).zip(whole(member(line, "run")));
        if let Some(job) = job {
            by_run.push((job, *line));
        }
    }
    by_run.sort_unstable_by_key(|(job, _)| *job);
    let mut found = Vec::new();
    'finding: for finding in findings {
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
        if !violation || campaign.is_none() || campaign != string(campaign_name) {
            continue;
        }
        let Some(set) = object(run_counts) else {
            continue;
        };
        for (key, value) in set.iter() {
            let Some(held) = counts.get_text(key).filter(|held| whole(held).is_some()) else {
                continue 'finding;
            };
            if !python::try_equal(held, value)? {
                continue 'finding;
            }
        }
        let key = try_text!("violation: ", observed)?;
        let confirms = |line: &Value| {
            string(member(line, "build"))
                .is_some_and(|build| string(held(pins, "build")) == Some(build))
                && whole(member(line, "seed")) == Some(seed)
                && string(member(line, "key")) == Some(&key)
        };
        let job = (profile, number);
        let start = by_run.partition_point(|(pair, _)| *pair < job);
        let mut candidates = by_run[start..].iter().take_while(|(pair, _)| *pair == job);
        if candidates.any(|(_, line)| confirms(line))
            && let Some(id) = string(member(finding, "id"))
        {
            found.try_reserve(1)?;
            found.push(id);
        }
    }
    Ok(found)
}

/// `known_issues` gives `#<issue>` for each known-findings row of the status that lists a matched key
/// under its profile and holds a positive integer issue.
fn known_issues(status: &Object, matched: &HashSet<(&str, &Text)>) -> Result<Vec<String>, Verdict> {
    let rows = match held(status, "known") {
        Value::Array(rows) => rows.as_slice(),
        _ => &[],
    };
    let zero = Integer::from_digits(false, "0").expect("zero is a decimal integer");
    let mut issues = Vec::new();
    for row in rows {
        let keys = member(row, "keys");
        let issue = whole(member(row, "issue")).filter(|issue| **issue > zero);
        let explains = |(profile, key): &(&str, &Text)| match member(keys, profile) {
            Value::Array(listed) => listed.iter().any(|listed| string(listed) == Some(key)),
            _ => false,
        };
        if let Some(issue) =
            issue.filter(|_| object(keys).is_some() && matched.iter().any(explains))
        {
            issues.try_reserve(1)?;
            issues.push(try_format(format_args!("#{issue}"))?);
        }
    }
    Ok(issues)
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
        for profile in try_distinct(&evidence.try_profiles()?)? {
            kinds(evidence, &status, &profile)?;
        }
        let quoted = try_text!("\"", rule, "\" (obligation ", i32::from(code), ")")?;
        let expected = Some(Declared::Violation(code, rule.try_clone()?));
        if !evidence.live() {
            let defect = evidence.try_defect()?;
            let name = defect
                .to_str()
                .ok_or_else(|| fault("the control's name is no name"))?;
            let declared = declaration(evidence, name)?;
            let fails = string(member(member(evidence.field("listing")?, name), "fails"));
            if let Some(fails) = fails.filter(|_| declared != expected) {
                let fails = try_quoted(&try_cut(fails, 300)?)?;
                let head = try_text!("the control ", defect, " declares ", fails)?;
                return Err(invalid(try_text!(
                    head,
                    ", and the row checks the violation ",
                    quoted
                )?));
            }
            let what = try_text!("the control ", defect)?;
            let (caught, rules) = caught_under(entry(name)?, rule, &what)?;
            if caught > 0 {
                let times = try_format(format_args!(
                    " was caught {caught} times under the row's rule "
                ))?;
                return Ok((BROKEN, try_text!(what, times, quoted)?));
            }
            let mut values = Vec::new();
            values.try_reserve_exact(rules.len())?;
            for (name, _) in rules.iter() {
                values.push(Value::String(name.try_clone()?));
            }
            values.sort_unstable_by(|left, right| string(left).cmp(&string(right)));
            let head = try_text!(what, " has no caught run under the row's rule ", quoted)?;
            let detail = try_text!(
                head,
                "; it was caught under ",
                try_shown(&Value::Array(values))?
            )?;
            return Err(invalid(try_cut(&detail, 600)?));
        }
        let profiles = try_distinct(&scenario_profiles(scenario)?)?;
        let Some(digest) = try_rule_digest(rule)? else {
            return Err(fault(&unencodable(rule)?));
        };
        let mut matched = HashSet::new();
        // Each pending reason refuses held, and either path below that shows a break comes first. The
        // highest-priority pending reason supplies the invalid verdict's detail: the unreproduced
        // suspects, then the first unreadable key in profile and key order, then the first history
        // caught under other texts alone.
        let mut pending = None;
        let mut suspects = Vec::new();
        for profile in &profiles {
            let keys = object(member(entry(profile)?, "suspect_keys"))
                .ok_or_else(|| fault("a status entry lost its suspect_keys"))?;
            for (key, counted) in keys.iter() {
                match try_identity(key)? {
                    (class, None, _) if class == "violation" => {
                        let head = " counts a violation whose rule the judge cannot read: ";
                        if pending.is_none() {
                            pending =
                                Some(try_text!(profile, head, try_quoted(&try_cut(key, 200)?)?)?);
                        }
                    }
                    (class, Some(obligation), Some(hash))
                        if class == "violation"
                            && obligation == u32::from(code)
                            && hash == digest =>
                    {
                        matched.try_reserve(1)?;
                        matched.insert((profile.as_str(), key));
                        if let Some(count) = try_natural(counted)? {
                            suspects.try_reserve(1)?;
                            suspects.push(count);
                        }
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
                place.is_some_and(|(profile, key)| matched.contains(&(profile, key)))
            };
            let mut lines = Vec::new();
            for line in listed.iter().filter(of_key) {
                lines.try_reserve(1)?;
                lines.push(line);
            }
            let findings = evidence.findings()?;
            let found = reproduced(
                evidence.field("campaign")?,
                evidence.field("counts")?,
                &lines,
                &findings,
            )?;
            let mut names = Vec::new();
            names.try_reserve_exact(matched.len())?;
            for &(profile, _) in &matched {
                names.push(profile);
            }
            names.sort_unstable();
            names.dedup();
            let names = try_join_str(", ", names)?;
            let suspects = try_total(&suspects)?;
            let suspects = suspects.printed()?;
            let head = try_format(format_args!("{suspects} suspects of {names}"))?;
            if !found.is_empty() {
                let issues = known_issues(&status, &matched)?;
                let cited = match issues.is_empty() {
                    true => String::new(),
                    false => try_format(format_args!(
                        "; the known-findings rows of {} explain them",
                        try_join_str(", ", issues)?
                    ))?,
                };
                let ids = try_cut(&Text::try_join(", ", found.iter().copied())?, 300)?;
                let confirmed = try_format(format_args!(
                    "; campaign confirm reproduced {} as findings ",
                    found.len()
                ))?;
                let rule = " ended in the violation of the row's rule ";
                return Ok((
                    BROKEN,
                    try_text!(head, rule, quoted, confirmed, ids, cited)?,
                ));
            }
            let none = try_format(format_args!(
                ", and campaign confirm reproduced none of their {} listed runs as a finding",
                lines.len()
            ))?;
            pending = Some(try_text!(head, " carry the row's rule ", quoted, none)?);
        }
        for profile in &profiles {
            if declaration(evidence, profile)? == expected {
                let what = try_text!("history ", profile)?;
                let (caught, _) = caught_under(entry(profile)?, rule, &what)?;
                if caught > 0 {
                    let head = try_format(format_args!(
                        "the history {profile} of the scenario declares the row's violation and was caught \
                         {caught} times under the row's rule "
                    ))?;
                    return Ok((BROKEN, try_text!(head, quoted)?));
                }
                let caught = count(entry(profile)?, "caught", &what)?;
                if caught > 0 && pending.is_none() {
                    let head = try_format(format_args!(
                        "the history {profile} declares the row's violation "
                    ))?;
                    let tail = try_format(format_args!(
                        " and has {caught} caught runs, none of which caught_rules counts under the row's text"
                    ))?;
                    pending = Some(try_text!(head, quoted, tail)?);
                }
            }
        }
        if let Some(first) = pending {
            return Err(invalid(first));
        }
        let detail = held_run(scenario, evidence, &status)?;
        let head = try_format(format_args!(
            "no violation under the row's rule: no violation suspect of {} carries the rule ",
            try_join_str(", ", &profiles)?
        ))?;
        Ok((HELD, try_text!(head, quoted, "; ", detail)?))
    }
}

/// `unencodable` gives the class and words of the `UnicodeEncodeError` that Python 3.9 raises when it
/// encodes `text` as UTF-8: the first run of surrogates, by its code point offsets.
fn unencodable(text: &Text) -> Result<String, Verdict> {
    let mut codes = text.code_points().enumerate();
    let surrogate = |(_, code): &(usize, u32)| (0xd800..0xe000).contains(code);
    let (start, code) = codes
        .find(surrogate)
        .expect("text without UTF-8 contains a surrogate");
    let place = match codes.take_while(surrogate).last() {
        None => try_format(format_args!(
            "character '\\u{code:04x}' in position {start}"
        ))?,
        Some((end, _)) => try_format(format_args!("characters in position {start}-{end}"))?,
    };
    Ok(try_format(format_args!(
        "UnicodeEncodeError: 'utf-8' codec can't encode {place}: surrogates not allowed"
    ))?)
}

#[cfg(test)]
#[path = "invariant_tests.rs"]
mod tests;
