//! `judge_fleet_scenarios` returns the reasons the fleet catalog's run lines disagree with the
//! `fleet-scenarios` row's `judged` and `hostile` tables or with the count line and the situations line
//! that close the run lines.
//!
//! The judge reads the row's `judged` table before any line and each other member where a line needs it,
//! and returns [`Error::Fault`] for a member it cannot read. A lone surrogate of a line reaches the
//! patterns as U+FFFD, which each of their classes holds where it holds a surrogate.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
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
    let rest: String = Line::new(line)
        .scalars
        .chars()
        .skip(prefix.chars().count())
        .collect();
    rest.split(", ")
        .map(|item| COUNT_ITEM.captures(item).map(|found| digits(&found[1])))
        .collect()
}

/// `digits` reads a group of one to nine ASCII digits.
fn digits(group: &str) -> u32 {
    group
        .parse()
        .expect("nine ASCII digits or fewer fit in a u32")
}

/// `judge_fleet_scenarios` returns the reasons that `lines` disagree with `row`: those of each run line in
/// order, then the count of scenario lines outside the run line's form, then those of the count line and
/// of the situations line. A run line holds its form to its last code point, so one that ends in a line
/// feed stands outside the form. A count line or a situations line that is absent gives no reason, so the
/// returned list is empty for empty `lines`.
///
/// # Errors
///
/// [`Error::Fault`] names the row or the member of `row` the judge cannot read, and either that value's
/// type or that it is absent: a row other
/// than an object or without a member the judge reads; a `judged` table other than a list or an empty
/// string or object; a group other than an object or without `scenarios`; `scenarios` that do not
/// iterate or that name a list or an object; a group without `verdicts` or `situations` where it names a
/// scenario; a `hostile` table other than an object where a hostile line reads it, or without a length
/// where the count line reads it; and a hostile entry other than an object or null, or without a member
/// its line reads.
pub fn judge_fleet_scenarios(row: &Value, lines: &[Text]) -> Result<Vec<Text>, Error> {
    let judged = judged_table(row)?;
    let mut reasons = Vec::new();
    let (mut legal, mut unread) = (0usize, 0usize);
    let mut hostile: BTreeMap<(String, u32), usize> = BTreeMap::new();
    let mut reached = 0u128;
    for text in lines {
        let line = Line::new(text);
        let Some(found) = FLEET_SCENARIO.captures(&line.scalars) else {
            unread += usize::from(line.scalars.starts_with(FLEET_SCENARIO_LINE));
            continue;
        };
        let group = |at: usize| {
            found
                .get(at)
                .expect("each group of the run line takes part")
        };
        let (name, root) = (group(1).as_str(), group(2).as_str());
        let run = format!("{name} root {root}");
        let (hit, required) = (digits(group(6).as_str()), digits(group(7).as_str()));
        let credit = line.piece(group(5).range());
        reached += u128::from(hit);
        if group(3).as_str() == "legal" {
            legal += 1;
            let names = line.verdicts(group(4).range()).map(|verdict| {
                match line.scalars[verdict.clone()].strip_suffix(" pass") {
                    Some(kept) => {
                        Value::String(line.piece(verdict.start..verdict.start + kept.len()))
                    }
                    None => Value::Null,
                }
            });
            let names = Value::Array(names.collect());
            match judged.get(&Text::from(name)) {
                None => reasons.push(text!(run, " is no legal scenario of the row")),
                Some((verdicts, situations)) => {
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
            let profile = line.piece(group(3).range());
            let want = hostile_entry(row, name)?;
            reasons.extend(hostile_reason(
                want,
                &line,
                &run,
                &profile,
                &credit,
                required,
                group(4).range(),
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
        FLEET_SCENARIO_TOTALS
            .captures(&Line::new(line).scalars)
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
    line: &Line<'_>,
    run: &str,
    profile: &Text,
    credit: &Text,
    required: u32,
    verdicts: Range<usize>,
) -> Result<Option<Text>, Error> {
    let owner = format!(
        "the hostile entry {}",
        run.split_once(" root ").map_or(run, |(name, _)| name)
    );
    let want = match want {
        Some(want)
            if equal(
                &Value::String(profile.clone()),
                member(want, "profile", &owner)?,
            ) && equal(
                &Value::String(credit.clone()),
                member(want, "credit", &owner)?,
            ) =>
        {
            want
        }
        _ => {
            return Ok(Some(text!(
                run,
                " ends in credit ",
                credit,
                " under ",
                profile,
                ", not its required outcome"
            )));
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
    let found: Vec<Option<(Text, Text)>> = line
        .verdicts(verdicts)
        .map(|verdict| {
            FLEET_VERDICT
                .captures(&line.scalars[verdict.clone()])
                .map(|found| {
                    let word = found.get(2).expect("the word group takes part").range();
                    let word = line.piece(verdict.start + word.start..verdict.start + word.end);
                    (Text::from(&found[1]), word)
                })
        })
        .collect();
    let names = found.iter().map(|verdict| {
        verdict
            .as_ref()
            .map_or(Value::Null, |(name, _)| Value::String(name.clone()))
    });
    let names = Value::Array(names.collect());
    let fail = Text::from("FAIL ");
    let failed = found
        .iter()
        .flatten()
        .map(|(_, word)| word)
        .find(|word| word.starts_with(&fail));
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
    if failed == credit.starts_with(&fail).then_some(credit) {
        return Ok(None);
    }
    let fails = match failed {
        Some(word) => text!("a verdict by ", word),
        None => Text::from("no verdict"),
    };
    Ok(Some(text!(
        run,
        " fails ",
        fails,
        ", not by its credit ",
        credit
    )))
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
        other if python::iterated(other).is_some_and(|items| items.is_empty()) => &[],
        other => return Err(unreadable("the row's `judged`", Some(other))),
    };
    let mut table = HashMap::new();
    for group in groups {
        let Value::Object(group) = group else {
            return Err(unreadable("a group of `judged`", Some(group)));
        };
        let scenarios = member(group, "scenarios", "a group of `judged`")?;
        let names = python::iterated(scenarios)
            .ok_or_else(|| unreadable("the `scenarios` of a group", Some(scenarios)))?;
        for name in names.iter() {
            let verdicts = member(group, "verdicts", "a group of `judged`")?;
            let situations = member(group, "situations", "a group of `judged`")?;
            match name {
                Value::String(name) => {
                    table.insert(name.clone(), (verdicts, situations));
                }
                Value::Array(_) | Value::Object(_) => {
                    return Err(unreadable("a scenario of a group", Some(name)));
                }
                _ => {}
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
        Some(other) => Err(unreadable(
            &format!("the hostile entry {name}"),
            Some(other),
        )),
    }
}

fn member_of<'a>(row: &'a Value, key: &str) -> Result<&'a Value, Error> {
    match row {
        Value::Object(row) => member(row, key, "the row"),
        other => Err(unreadable("the row", Some(other))),
    }
}

fn member<'a>(object: &'a Object, key: &str, owner: &str) -> Result<&'a Value, Error> {
    object
        .get(key)
        .ok_or_else(|| unreadable(&format!("`{key}` of {owner}"), None))
}

fn unreadable(what: &str, found: Option<&Value>) -> Error {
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

/// `scalars` holds each lone surrogate of `text` as U+FFFD. U+FFFD and a surrogate each take three bytes,
/// so a byte range of `scalars` names the code points of `text` at the same offsets.
struct Line<'a> {
    text: &'a Text,
    scalars: Cow<'a, str>,
}

impl<'a> Line<'a> {
    fn new(text: &'a Text) -> Self {
        let scalars = match text.to_str() {
            Some(scalars) => Cow::Borrowed(scalars),
            None => Cow::Owned(
                text.code_points()
                    .map(|code| char::from_u32(code).unwrap_or('\u{fffd}'))
                    .collect(),
            ),
        };
        Self { text, scalars }
    }

    /// `piece` is the code points of `text` that the byte range `range` of `scalars` names.
    fn piece(&self, range: Range<usize>) -> Text {
        if let Cow::Borrowed(scalars) = &self.scalars {
            return Text::from(&scalars[range]);
        }
        let mut at = 0;
        let codes = self.text.code_points().filter(|&code| {
            let start = at;
            at += char::from_u32(code).map_or(3, char::len_utf8);
            range.contains(&start)
        });
        Text::from_code_points(codes).expect("each code point of a text is at most U+10FFFF")
    }

    /// `verdicts` returns ranges in byte offsets of `scalars`.
    fn verdicts(&self, range: Range<usize>) -> impl Iterator<Item = Range<usize>> + '_ {
        self.scalars[range.clone()]
            .split("; ")
            .scan(range.start, |at, verdict| {
                let start = *at;
                *at += verdict.len() + 2;
                Some(start..start + verdict.len())
            })
    }
}

#[cfg(test)]
#[path = "fleet_scenarios_tests.rs"]
mod tests;
