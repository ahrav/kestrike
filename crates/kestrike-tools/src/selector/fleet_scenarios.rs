//! `judge_fleet_scenarios` returns the reasons the fleet catalog's run lines disagree with the
//! `fleet-scenarios` row's `judged` and `hostile` tables or with the count line and the situations line
//! that close the run lines.
//!
//! A legal run names its group's verdicts in order, each with ` pass`, and requires its group's count of
//! situations. A hostile run ends under its entry's profile in its entry's credit, requires its entry's
//! count and names its entry's verdicts; under a credit that starts with `FAIL `, the first `FAIL ` word of
//! its verdicts equals the credit, and under any other credit no verdict's word starts with `FAIL `. Each
//! run reaches what it requires. Where one count line stands and its totals prefix reads, it counts the
//! legal and the hostile run lines, and each hostile scenario of the table runs once on each root number
//! of its range. Where one situations line stands, its counts sum to the situations the run lines
//! reached; an item it cannot read makes the sum `None`.
//!
//! The judge returns [`Error::Fault`] for a line that holds a lone surrogate before it reads the row. It
//! reads the row's `judged` table before it matches any run line, reads each other member where a line
//! needs it, and returns [`Error::Fault`] for a member it cannot read.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;

use super::Error;
use crate::classes::{NONSPACE, compiled};
use crate::json::{Integer, Object, Value};
use crate::python::{self, equal, repr};
use crate::text::{Text, text};

const FLEET_SCENARIO_LINE: &str = "fleet: scenario ";
const FLEET_SCENARIO_COUNT: &str = "fleet: scenarios: ";
const FLEET_SITUATIONS: &str = "fleet: situations reached: ";

static FLEET_SCENARIO: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\Afleet: scenario ([a-z0-9-]+) root ([0-9]{{1,9}}) profile ({NONSPACE}+): (.*); credit ([^;]*); situations ([0-9]{{1,9}}) of ([0-9]{{1,9}}); identity [0-9a-f]{{16}}\z"
    ))
});

static FLEET_VERDICT: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A([a-z ]+) (pass|unrun \[.*|FAIL \[.*)\z"));

static FLEET_SCENARIO_TOTALS: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\Afleet: scenarios: ([0-9]{1,9}) legal runs passed and ([0-9]{1,9}) hostile runs ended in their required outcome on roots ([0-9]{1,9}) to ([0-9]{1,9}), ",
    )
});

static COUNT_ITEM: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[a-z0-9-]+ ([0-9]{1,9})\z"));

/// `closing_line` returns the one line of `lines` that starts with `start`, or `None` where no line or
/// several do; for several it adds the reason `<count> lines start with <start as Text::repr writes it>`
/// to `reasons`.
pub(super) fn closing_line<'a>(
    lines: &'a [Text],
    start: &str,
    reasons: &mut Vec<Text>,
) -> Option<&'a Text> {
    let start = Text::from(start);
    let mut found = lines.iter().filter(|line| line.starts_with(&start));
    let first = found.next()?;
    match found.count() {
        0 => Some(first),
        more => {
            reasons.push(text!(more + 1, " lines start with ", start.repr()));
            None
        }
    }
}

/// `counts_of` drops as many code points from the front of `line` as `prefix` holds, splits the rest at
/// each `, ` and returns each item's count. It returns `None` where an item is other than a name of
/// `[a-z0-9-]` characters, a blank and one to nine ASCII digits.
pub(super) fn counts_of(line: &Text, prefix: &str) -> Option<Vec<u32>> {
    let bytes = line.as_bytes();
    let at = (0..bytes.len())
        .filter(|&at| bytes[at] & 0xc0 != 0x80)
        .nth(prefix.chars().count())
        .unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[at..])
        .ok()?
        .split(", ")
        .map(|item| COUNT_ITEM.captures(item).map(|found| digits(&found[1])))
        .collect()
}

/// `digits` reads a group of one to nine ASCII digits.
///
/// # Panics
///
/// `digits` panics where `group` is no decimal number that fits in a `u32`.
pub(super) fn digits(group: &str) -> u32 {
    group
        .parse()
        .expect("nine ASCII digits or fewer fit in a u32")
}

/// `judge_fleet_scenarios` returns the reasons that `lines`, the output lines of the row's own tests each
/// without its line break, disagree with `row`: those of each run line in order, then the count of
/// scenario lines outside the run line's form, then those of the count line and of the situations line.
/// A run line holds its form to its last code point, so one that ends in a line feed stands outside the
/// form. A count line or a situations line that is absent, and a count line outside its totals form, give
/// no reason, so for a `row` whose `judged` table the judge reads, empty `lines` give an empty list.
///
/// # Errors
///
/// [`Error::Fault`] names the line that holds a lone surrogate, by its number from 1, or the row or the
/// member of `row` the judge cannot read, and either that value's type or that it is absent: a row other
/// than an object or without a member the judge reads; a `judged` table other than a list or an empty
/// string or object; a group other than an object or without `scenarios`; `scenarios` that do not
/// iterate or that name a list or an object; a group without `verdicts` or `situations` where its
/// `scenarios` hold an item; a `hostile` table other than an object where a hostile line reads it, or
/// without a length where the count line reads it; and a hostile entry other than an object or null, or
/// without a member its line reads.
pub fn judge_fleet_scenarios(row: &Value, lines: &[Text]) -> Result<Vec<Text>, Error> {
    if let Some(at) = lines.iter().position(|line| line.to_str().is_none()) {
        return Err(Error::Fault(Text::from(format!(
            "the judge cannot read line {}: it holds a lone surrogate",
            at + 1
        ))));
    }
    let judged = judged_table(row)?;
    let mut reasons = Vec::new();
    let (mut legal, mut unread) = (0usize, 0usize);
    let mut hostile: BTreeMap<(String, u32), usize> = BTreeMap::new();
    let mut reached = 0u128;
    let start = Text::from(FLEET_SCENARIO_LINE);
    for line in lines.iter().filter(|line| line.starts_with(&start)) {
        let line = line.to_str().expect("each line passed the surrogate check");
        let Some(found) = FLEET_SCENARIO.captures(line) else {
            unread += 1;
            continue;
        };
        let (name, root, profile) = (&found[1], &found[2], &found[3]);
        let run = format!("{name} root {root}");
        let (hit, required) = (digits(&found[6]), digits(&found[7]));
        reached += u128::from(hit);
        if profile == "legal" {
            legal += 1;
            match judged.get(&Text::from(name)) {
                None => reasons.push(text!(run, " is no legal scenario of the row")),
                Some((verdicts, situations)) => {
                    let names =
                        found[4]
                            .split("; ")
                            .map(|verdict| match verdict.strip_suffix(" pass") {
                                Some(kept) => Value::String(Text::from(kept)),
                                None => Value::Null,
                            });
                    let names = Value::Array(names.collect());
                    if !equal(&names, verdicts) || !equal(&number(required), situations) {
                        reasons.push(text!(
                            run,
                            " judges ",
                            repr(&names),
                            " of ",
                            required.to_string(),
                            " situations, the row ",
                            python::str_of(verdicts),
                            " of ",
                            python::str_of(situations)
                        ));
                    }
                }
            }
        } else {
            *hostile.entry((name.to_owned(), digits(root))).or_default() += 1;
            let want = hostile_entry(row, name)?;
            reasons.extend(hostile_reason(
                want, name, &run, profile, &found[5], required, &found[4],
            )?);
        }
        if hit != required {
            reasons.push(Text::from(format!(
                "{run} reached {hit} of {required} situations"
            )));
        }
    }
    if unread > 0 {
        reasons.push(Text::from(format!(
            "{unread} scenario lines are outside the run line's form"
        )));
    }
    let count = closing_line(lines, FLEET_SCENARIO_COUNT, &mut reasons);
    if let Some(totals) = count.and_then(|line| {
        let line = line.to_str().expect("each line passed the surrogate check");
        FLEET_SCENARIO_TOTALS
            .captures(line)
            .map(|found| [1, 2, 3, 4].map(|at| digits(&found[at])))
    }) {
        count_reasons(row, totals, legal, &hostile, &mut reasons)?;
    }
    if let Some(line) = closing_line(lines, FLEET_SITUATIONS, &mut reasons) {
        let counted = counts_of(line, FLEET_SITUATIONS)
            .map(|counts| counts.into_iter().map(u128::from).sum::<u128>());
        if counted != Some(reached) {
            let counted = counted.map_or_else(|| "None".to_owned(), |sum| sum.to_string());
            reasons.push(Text::from(format!(
                "the situations line counts {counted}, the lines reached {reached}"
            )));
        }
    }
    Ok(reasons)
}

/// `hostile_reason` returns the reason a hostile run line disagrees with its entry `want`, or `None`
/// where it agrees; a `want` of `None` gives the reason of the required outcome.
fn hostile_reason(
    want: Option<&Object>,
    name: &str,
    run: &str,
    profile: &str,
    credit: &str,
    required: u32,
    verdicts: &str,
) -> Result<Option<Text>, Error> {
    let owner = Entry(name);
    let is = |value: &Value, text: &str| matches!(value, Value::String(found) if *found == text);
    let want = match want {
        Some(want)
            if is(member(want, "profile", &owner)?, profile)
                && is(member(want, "credit", &owner)?, credit) =>
        {
            want
        }
        _ => {
            return Ok(Some(Text::from(format!(
                "{run} ends in credit {credit} under {profile}, not its required outcome"
            ))));
        }
    };
    let situations = member(want, "situations", &owner)?;
    if !equal(&number(required), situations) {
        return Ok(Some(text!(
            run,
            " requires ",
            required.to_string(),
            " situations, the row ",
            python::str_of(situations)
        )));
    }
    let found: Vec<Option<(&str, &str)>> = verdicts
        .split("; ")
        .map(|verdict| {
            FLEET_VERDICT.captures(verdict).map(|found| {
                let (_, [name, word]) = found.extract();
                (name, word)
            })
        })
        .collect();
    let names = found
        .iter()
        .map(|verdict| verdict.map_or(Value::Null, |(name, _)| Value::String(Text::from(name))));
    let names = Value::Array(names.collect());
    let failed = found
        .iter()
        .flatten()
        .map(|(_, word)| *word)
        .find(|word| word.starts_with("FAIL "));
    let wanted = member(want, "verdicts", &owner)?;
    if !equal(&names, wanted) {
        return Ok(Some(text!(
            run,
            " judges ",
            repr(&names),
            ", the row ",
            python::str_of(wanted)
        )));
    }
    if failed == credit.starts_with("FAIL ").then_some(credit) {
        return Ok(None);
    }
    let fails = failed.map_or_else(
        || "no verdict".to_owned(),
        |word| format!("a verdict by {word}"),
    );
    Ok(Some(Text::from(format!(
        "{run} fails {fails}, not by its credit {credit}"
    ))))
}

/// `count_reasons` adds the reasons the count line's legal count, hostile count, first root and last root
/// disagree with the run lines: `legal` counts the legal lines, and `hostile` the hostile lines of each
/// scenario and root.
fn count_reasons(
    row: &Value,
    [named_legal, named_hostile, first, last]: [u32; 4],
    legal: usize,
    hostile: &BTreeMap<(String, u32), usize>,
    reasons: &mut Vec<Text>,
) -> Result<(), Error> {
    let runs = hostile.values().sum::<usize>();
    if (named_legal as usize, named_hostile as usize) != (legal, runs) {
        reasons.push(Text::from(format!(
            "the count line names {named_legal} legal and {named_hostile} hostile runs, the lines {legal} and {runs}"
        )));
    }
    let table = member_of(row, "hostile")?;
    // Each run of `hostile` passed `hostile_entry`, which faults on a `hostile` table other than an
    // object, so `listed` reads an object wherever `hostile` holds a run.
    let listed = |name: &str| matches!(table, Value::Object(object) if object.get(name).is_some());
    let stray: Vec<(&str, u32)> = hostile
        .iter()
        .filter(|((name, root), count)| {
            **count != 1 || !listed(name) || !(first..=last).contains(root)
        })
        .map(|((name, root), _)| (name.as_str(), *root))
        .take(8)
        .collect();
    let size = python::len(table).ok_or_else(|| unreadable("the row's `hostile`", Some(table)))?;
    let wanted = size as i128 * (i128::from(last) - i128::from(first) + 1);
    if !stray.is_empty() || hostile.len() as i128 != wanted {
        let shown = pairs(&stray);
        reasons.push(Text::from(format!(
            "{} hostile runs, {shown} among those repeated or outside roots {first} to {last}, where the row's hostile scenarios need {wanted}",
            hostile.len()
        )));
    }
    Ok(())
}

/// `judged_table` maps each scenario that a group of `judged` names by a string to the group's `verdicts`
/// and `situations`. A later group's scenario replaces an earlier group's; a scenario that is a number, a
/// boolean or null stands for no run line's scenario.
fn judged_table(row: &Value) -> Result<HashMap<Text, (&Value, &Value)>, Error> {
    let groups: &[Value] = match member_of(row, "judged")? {
        Value::Array(items) => items,
        Value::String(text) if text.is_empty() => &[],
        Value::Object(object) if object.is_empty() => &[],
        other => return Err(unreadable("the row's `judged`", Some(other))),
    };
    let mut table = HashMap::new();
    for group in groups {
        let Value::Object(group) = group else {
            return Err(unreadable("a group of `judged`", Some(group)));
        };
        let scenarios = member(group, "scenarios", "a group of `judged`")?;
        let names: Box<dyn Iterator<Item = Result<Option<Text>, &Value>>> = match scenarios {
            Value::Array(items) => Box::new(items.iter().map(|name| match name {
                Value::String(name) => Ok(Some(name.clone())),
                Value::Array(_) | Value::Object(_) => Err(name),
                _ => Ok(None),
            })),
            Value::Object(object) => Box::new(object.iter().map(|(key, _)| Ok(Some(key.clone())))),
            Value::String(text) => Box::new(
                text.code_points()
                    .map(|code| Ok(Text::from_code_points([code]))),
            ),
            other => return Err(unreadable("the `scenarios` of a group", Some(other))),
        };
        if !python::truthy(scenarios) {
            continue;
        }
        // `verdicts` and `situations` give the same value or the same fault for every name of the group,
        // so one read before its first name stands for a read at each name. The read stands ahead of the
        // refusal of a name: a group that lacks a member faults on the member whatever its first name is.
        let verdicts = member(group, "verdicts", "a group of `judged`")?;
        let situations = member(group, "situations", "a group of `judged`")?;
        for name in names {
            match name {
                Ok(Some(name)) => {
                    table.insert(name, (verdicts, situations));
                }
                Ok(None) => {}
                Err(name) => return Err(unreadable("a scenario of a group", Some(name))),
            }
        }
    }
    Ok(table)
}

fn hostile_entry<'a>(row: &'a Value, name: &str) -> Result<Option<&'a Object>, Error> {
    let table = member_of(row, "hostile")?;
    let Value::Object(entries) = table else {
        return Err(unreadable("the row's `hostile`", Some(table)));
    };
    match entries.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(entry)) => Ok(Some(entry)),
        Some(other) => Err(unreadable(&Entry(name).to_string(), Some(other))),
    }
}

/// `Entry` writes the owner of a hostile entry's members in a fault sentence.
struct Entry<'a>(&'a str);

impl fmt::Display for Entry<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the hostile entry {}", self.0)
    }
}

pub(super) fn member_of<'a>(row: &'a Value, key: &str) -> Result<&'a Value, Error> {
    match row {
        Value::Object(row) => member(row, key, "the row"),
        other => Err(unreadable("the row", Some(other))),
    }
}

pub(super) fn member<'a>(
    object: &'a Object,
    key: &str,
    owner: impl fmt::Display,
) -> Result<&'a Value, Error> {
    object
        .get(key)
        .ok_or_else(|| unreadable(&format!("`{key}` of {owner}"), None))
}

pub(super) fn unreadable(what: &str, found: Option<&Value>) -> Error {
    Error::Fault(match found {
        None => text!("the judge cannot read ", what, ": it is absent"),
        Some(value) => text!(
            "the judge cannot read ",
            what,
            ": it is of type ",
            python::type_name(value)
        ),
    })
}

fn number(count: u32) -> Value {
    Value::Integer(Integer::from(u64::from(count)))
}

/// `pairs` writes a list of pairs as Python writes a list of tuples: `[('foreign', 2), ('stall', 17)]`.
fn pairs(items: &[(&str, u32)]) -> String {
    let written: Vec<String> = items
        .iter()
        .map(|(name, root)| format!("({}, {root})", Text::from(*name).repr()))
        .collect();
    format!("[{}]", written.join(", "))
}

#[cfg(test)]
#[path = "fleet_scenarios_tests.rs"]
mod tests;
