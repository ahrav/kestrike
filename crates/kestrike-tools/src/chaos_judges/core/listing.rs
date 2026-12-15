//! The worker's listing, which the run record holds for each swept profile, says whether the profile is
//! a history that declares its failure and whether it is a cluster profile. A status entry that is an
//! object agrees with the listing on its `failing_history` and `history` markers; the cluster flag
//! is the listing's alone.

use crate::json::{MAX_INTEGER_DIGITS, Object, Text, Value};
use crate::python;
use crate::text::{try_format, try_text};

use super::evidence::Evidence;
use super::rows::is_decimal;
use super::values::{fault, held, member, object, string, try_cut, try_quoted, try_shown};
use super::{INVALID, Verdict};

/// What a listing line holds at `fails`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fails<'a> {
    /// The line holds no `fails` member.
    Absent,
    /// The member is `null`: the profile declares no failure.
    Null,
    /// The fails line, which [`declaration`] parses.
    Line(&'a Text),
}

/// The listing line of one swept profile.
#[derive(Clone, Copy, Debug)]
pub struct Line<'a> {
    pub class: &'a Text,
    pub cluster: bool,
    pub fails: Fails<'a>,
}

/// The failure a history's listing line declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Declared {
    /// The obligation code, 1 through 255, and the rule text.
    Violation(u8, Text),
    /// The witness text.
    Unsuccessful(Text),
}

/// What the listing says of one swept profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kinds {
    /// Whether the profile is a history whose listing line declares a failure. It says nothing of
    /// how a run of the profile ended.
    pub failing: bool,
    /// The listing line's `cluster` flag.
    pub cluster: bool,
}

/// # Errors
///
/// `listing_line` returns `INVALID` unless the run record's listing holds for `profile` an object with a
/// string `class`, a boolean `cluster` and a `fails` that is absent, `null` or a string.
pub fn listing_line<'a>(evidence: &'a Evidence, profile: &str) -> Result<Line<'a>, Verdict> {
    let line = member(evidence.field("listing")?, profile);
    let fails = match object(line).and_then(|line| line.get("fails")) {
        None => Some(Fails::Absent),
        Some(Value::Null) => Some(Fails::Null),
        Some(fails) => string(fails).map(Fails::Line),
    };
    match (
        string(member(line, "class")),
        member(line, "cluster"),
        fails,
    ) {
        (Some(class), Value::Bool(cluster), Some(fails)) => Ok(Line {
            class,
            cluster: *cluster,
            fails,
        }),
        _ => {
            let rule = "run.json records no listing line for the swept profile ";
            Err(Verdict::new(INVALID, try_text!(rule, profile)?))
        }
    }
}

/// `declaration` parses the profile's `fails` line: `violation <code> <rule>` with a code of 1 through
/// 255 in decimal digits that begin with 1 to 9, or `unsuccessful <witness>`. A line whose `fails` is
/// `null` declares none.
///
/// # Errors
///
/// `declaration` returns the verdict of [`listing_line`], and `INVALID` for a `fails` line on a profile
/// whose class is not `history` and for a line in neither form. Two inputs give the `INVALID` verdict of
/// a judge fault: a listing line without a `fails` member, and a history's `violation` whose code is
/// decimal digits past [`MAX_INTEGER_DIGITS`], whatever follows the code.
pub fn declaration(evidence: &Evidence, profile: &str) -> Result<Option<Declared>, Verdict> {
    let line = listing_line(evidence, profile)?;
    let fails = match line.fails {
        Fails::Absent => return Err(fault("KeyError: 'fails'")),
        Fails::Null => return Ok(None),
        Fails::Line(fails) => fails,
    };
    let (word, rest) = fails.try_partition(b' ')?;
    let (code, rule) = rest.try_partition(b' ')?;
    if *line.class != "history" {
        let (class, rule) = (try_quoted(line.class)?, ", not history");
        let head = "the listing declares a failure of ";
        let detail = try_text!(head, profile, ", whose class is ", class, rule)?;
        return Err(Verdict::new(INVALID, detail));
    }
    let code = code.to_str().filter(|code| is_decimal(code));
    if word == "violation"
        && let Some(digits) = code
            .map(str::len)
            .filter(|&digits| digits > MAX_INTEGER_DIGITS)
    {
        let limit = try_format(format_args!(
            "ValueError: Exceeds the limit ({MAX_INTEGER_DIGITS}) for integer string conversion: \
             value has {digits} digits; use sys.set_int_max_str_digits() to increase the limit"
        ))?;
        return Err(fault(&limit));
    }
    let code = code
        .and_then(|code| code.parse::<u8>().ok())
        .filter(|&code| code > 0);
    match code {
        Some(code) if word == "violation" && !rule.is_empty() => {
            Ok(Some(Declared::Violation(code, rule)))
        }
        _ if word == "unsuccessful" && !rest.is_empty() => Ok(Some(Declared::Unsuccessful(rest))),
        _ => {
            let quoted = try_quoted(&try_cut(fails, 200)?)?;
            let forms = ", which is neither `violation <code> <rule>` nor `unsuccessful <witness>`";
            let detail = try_text!(
                "the listing declares ",
                profile,
                "'s failure as ",
                quoted,
                forms
            )?;
            Err(Verdict::new(INVALID, detail))
        }
    }
}

/// `kinds` gives the listing's two markers for `profile`. Where the status holds an object for the
/// profile, its markers agree with the listing: an entry that leaves `failing_history` out marks it
/// false, and one that leaves `history` out takes the listing's class. A status that holds no entry for
/// the profile, or one that is no object, is compared with nothing.
///
/// # Errors
///
/// `kinds` returns the verdict of [`listing_line`] or [`declaration`], then the `INVALID` verdict of a
/// judge fault for a status whose `profiles` is no object, then `INVALID` for an object entry whose
/// `failing_history` or `history` marker is not a boolean or contradicts the listing.
pub fn kinds(evidence: &Evidence, status: &Object, profile: &str) -> Result<Kinds, Verdict> {
    let line = listing_line(evidence, profile)?;
    let failing = declaration(evidence, profile)?.is_some();
    let history = *line.class == "history";
    let entries = match status.get("profiles") {
        None => return Err(fault("KeyError: 'profiles'")),
        Some(Value::Object(entries)) => entries,
        Some(other) => {
            let kind = python::type_name(other);
            let words = try_format(format_args!(
                "AttributeError: '{kind}' object has no attribute 'get'"
            ))?;
            return Err(fault(&words));
        }
    };
    if let Some(entry) = object(held(entries, profile)) {
        let agrees = |key: &str, listed: bool, absent: bool| match entry.get(key) {
            None => absent == listed,
            Some(marker) => *marker == Value::Bool(listed),
        };
        let marked = |key: &str| try_shown(held(entry, key));
        if !agrees("failing_history", failing, false) {
            let declares = if failing { "declares" } else { "declares no" };
            let detail = try_text!(
                "the status marks ",
                profile,
                "'s failing_history ",
                marked("failing_history")?,
                " and the worker's listing ",
                declares,
                " failure of it"
            )?;
            return Err(Verdict::new(INVALID, detail));
        }
        if !agrees("history", history, history) {
            let detail = try_text!(
                "the status marks ",
                profile,
                "'s history ",
                marked("history")?,
                " and the worker's listing gives it class ",
                try_quoted(line.class)?
            )?;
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
