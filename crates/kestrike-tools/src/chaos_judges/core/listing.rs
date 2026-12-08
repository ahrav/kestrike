//! The worker's listing, which the run record holds for each swept profile, says whether the profile is
//! a history that declares its failure and whether it is a cluster profile. A status entry agrees with
//! the listing on both markers.

use crate::json::{Object, Text, Value};
use crate::text::text;

use super::evidence::Evidence;
use super::rows::is_decimal;
use super::values::{cut, fault, held, member, object, string};
use super::{INVALID, Verdict};

/// The listing line of one swept profile.
pub struct Line<'a> {
    pub class: &'a Text,
    pub cluster: bool,
    pub fails: Option<&'a Text>,
    /// Whether the line holds a `fails` member, `null` included.
    pub stated: bool,
}

/// The failure a history's listing line declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Declared {
    /// The obligation code, 1 through 255, and the rule text.
    Violation(u8, Text),
    /// The witness text.
    Unsuccessful(Text),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kinds {
    pub failing: bool,
    pub cluster: bool,
}

/// # Errors
///
/// `listing_line` returns `INVALID` unless the run record's listing holds for `profile` an object with a
/// string `class`, a boolean `cluster` and a `fails` that is `null` or a string.
pub fn listing_line<'a>(evidence: &'a Evidence, profile: &str) -> Result<Line<'a>, Verdict> {
    let line = member(held(evidence.run(), "listing"), profile);
    let fails = member(line, "fails");
    match (string(member(line, "class")), member(line, "cluster")) {
        (Some(class), Value::Bool(cluster)) if *fails == Value::Null || string(fails).is_some() => {
            let stated = object(line).is_some_and(|line| line.get("fails").is_some());
            Ok(Line {
                class,
                cluster: *cluster,
                fails: string(fails),
                stated,
            })
        }
        _ => {
            let rule = "run.json records no listing line for the swept profile ";
            Err(Verdict::new(INVALID, text!(rule, profile)))
        }
    }
}

/// `declaration` parses the profile's `fails` line: `violation <code> <rule>` with a code of 1 through
/// 255 in decimal digits that begin with 1 to 9, or `unsuccessful <witness>`.
///
/// # Errors
///
/// `declaration` returns `INVALID` for a `fails` line on a profile whose class is not `history`, for a
/// line in neither form, and as a judge fault for a listing line without a `fails` member.
pub fn declaration(evidence: &Evidence, profile: &str) -> Result<Option<Declared>, Verdict> {
    let line = listing_line(evidence, profile)?;
    if !line.stated {
        return Err(fault("a listing line holds no fails member"));
    }
    let Some(fails) = line.fails else {
        return Ok(None);
    };
    let (word, rest) = fails.partition(b' ');
    let (code, rule) = rest.partition(b' ');
    if *line.class != "history" {
        let (class, rule) = (line.class.repr(), ", not history");
        let head = "the listing declares a failure of ";
        let detail = text!(head, profile, ", whose class is ", class, rule);
        return Err(Verdict::new(INVALID, detail));
    }
    let code = code.to_str().filter(|code| is_decimal(code));
    let code = code
        .and_then(|code| code.parse::<u8>().ok())
        .filter(|&code| code > 0);
    match code {
        Some(code) if word == "violation" && !rule.is_empty() => {
            Ok(Some(Declared::Violation(code, rule)))
        }
        _ if word == "unsuccessful" && !rest.is_empty() => Ok(Some(Declared::Unsuccessful(rest))),
        _ => {
            let shown = cut(fails, 200).repr();
            let forms = ", which is neither `violation <code> <rule>` nor `unsuccessful <witness>`";
            let detail = text!(
                "the listing declares ",
                profile,
                "'s failure as ",
                shown,
                forms
            );
            Err(Verdict::new(INVALID, detail))
        }
    }
}

/// A status entry that leaves `failing_history` out marks it false, and one that leaves `history` out
/// takes the listing's class.
///
/// # Errors
///
/// `kinds` returns the verdict of [`listing_line`] or [`declaration`], and `INVALID` for a status entry
/// whose `failing_history` or `history` marker is not a boolean or contradicts the listing.
pub fn kinds(evidence: &Evidence, status: &Object, profile: &str) -> Result<Kinds, Verdict> {
    let line = listing_line(evidence, profile)?;
    let failing = declaration(evidence, profile)?.is_some();
    let history = *line.class == "history";
    if let Some(entry) = object(member(held(status, "profiles"), profile)) {
        let agrees = |key: &str, listed: bool, absent: bool| match entry.get(key) {
            None => absent == listed,
            Some(marker) => *marker == Value::Bool(listed),
        };
        let marked = |key: &str| super::values::shown(held(entry, key));
        if !agrees("failing_history", failing, false) {
            let declares = if failing { "declares" } else { "declares no" };
            let detail = text!(
                "the status marks ",
                profile,
                "'s failing_history ",
                marked("failing_history"),
                " and the worker's listing ",
                declares,
                " failure of it"
            );
            return Err(Verdict::new(INVALID, detail));
        }
        if !agrees("history", history, history) {
            let detail = text!(
                "the status marks ",
                profile,
                "'s history ",
                marked("history"),
                " and the worker's listing gives it class ",
                line.class.repr()
            );
            return Err(Verdict::new(INVALID, detail));
        }
    }
    Ok(Kinds {
        failing,
        cluster: line.cluster,
    })
}

#[cfg(test)]
#[path = "listing_tests.rs"]
mod tests;
