//! `judge_fleet_scenarios` returns the reasons the fleet catalog's run lines disagree with the
//! `fleet-scenarios` row's `judged` and `hostile` tables or with the count line and the situations line
//! that close the run lines.
//!
//! The judge reads each member of the row where a line needs it and returns [`Error::Fault`] for a member
//! it cannot read. A lone surrogate of a line reaches the patterns as U+FFFD, which each of their classes
//! holds where it holds a surrogate.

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

/// `closing_line` returns the one line of `lines` that starts with `start`. Where several do, it returns
/// `None` and adds the reason `<count> lines start with <start as Text::repr writes it>` to `reasons`.
pub(super) fn closing_line<'a>(
    lines: &'a [Text],
    start: &str,
    reasons: &mut Vec<Text>,
) -> Option<&'a Text> {
    let start = Text::from(start);
    let found: Vec<&Text> = lines
        .iter()
        .filter(|line| line.starts_with(&start))
        .collect();
    if found.len() > 1 {
        reasons.push(text!(found.len(), " lines start with ", start.repr()));
    }
    match found[..] {
        [line] => Some(line),
        _ => None,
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

/// `judge_fleet_scenarios` returns the reasons that `lines` disagree with `row`, in the order of the lines
/// and then of the count line and the situations line.
///
/// # Errors
///
/// [`Error::Fault`] names the member of `row` the judge cannot read and that member's type: a row other
/// than an object, a `judged` table, a group or a group's `scenarios` that does not iterate, a scenario
/// that is a list or an object, a group without its `verdicts` or `situations`, a `hostile` table other
/// than an object where a hostile line reads it, a hostile entry other than an object or null, an entry
/// without a member a line reads, and a `hostile` table with no length where the count line reads it.
pub fn judge_fleet_scenarios(row: &Value, lines: &[Text]) -> Result<Vec<Text>, Error> {
    let judged = judged_table(row)?;
    let mut reasons = Vec::new();
    let (mut legal, mut unread) = (0usize, 0usize);
    let mut hostile: BTreeMap<(String, u32), usize> = BTreeMap::new();
    let mut reached = 0u128;
    for text in lines {
        let line = Line::new(text);
        let Some(found) = FLEET_SCENARIO.captures(&line.scalars) else {
            unread += usize::from(text.starts_with(&Text::from(FLEET_SCENARIO_LINE)));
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
                match line.scalars[verdict.clone()].ends_with(" pass") {
                    true => Value::String(line.piece(verdict.start..verdict.end - 5)),
                    false => Value::Null,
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
            if let Some(reason) = hostile_reason(
                want,
                &line,
                &run,
                &profile,
                &credit,
                required,
                group(4).range(),
            )? {
                reasons.push(reason);
            }
        }
        if hit != required {
            reasons.push(text!(
                run,
                " reached ",
                hit.to_string(),
                " of ",
                required.to_string(),
                " situations"
            ));
        }
    }
    if unread > 0 {
        reasons.push(text!(
            unread,
            " scenario lines are outside the run line's form"
        ));
    }
    let runs = hostile.values().sum::<usize>();
    if let Some(totals) = closing_line(lines, FLEET_SCENARIO_COUNT, &mut reasons).and_then(|line| {
        FLEET_SCENARIO_TOTALS
            .captures(&Line::new(line).scalars)
            .map(|found| [1, 2, 3, 4].map(|at| digits(&found[at])))
    }) {
        count_reasons(row, totals, (legal, runs), &hostile, &mut reasons)?;
    }
    if let Some(line) = closing_line(lines, FLEET_SITUATIONS, &mut reasons) {
        let counted = counts_of(line, FLEET_SITUATIONS)
            .map(|counts| counts.into_iter().map(u128::from).sum::<u128>());
        if counted != Some(reached) {
            let counted = counted.map_or_else(|| "None".to_owned(), |sum| sum.to_string());
            reasons.push(text!(
                "the situations line counts ",
                counted,
                ", the lines reached ",
                reached.to_string()
            ));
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
    let outcome = match want {
        None => false,
        Some(want) => {
            equal(
                &Value::String(profile.clone()),
                member(want, "profile", run)?,
            ) && equal(&Value::String(credit.clone()), member(want, "credit", run)?)
        }
    };
    let Some(want) = want.filter(|_| outcome) else {
        return Ok(Some(text!(
            run,
            " ends in credit ",
            credit,
            " under ",
            profile,
            ", not its required outcome"
        )));
    };
    let situations = member(want, "situations", run)?;
    if !equal(&number(required), situations) {
        return Ok(Some(text!(
            run,
            " requires ",
            required.to_string(),
            " situations, the row ",
            python::str_of(situations)
        )));
    }
    let mut words = Vec::new();
    let names = line.verdicts(verdicts).map(|verdict| {
        match FLEET_VERDICT.captures(&line.scalars[verdict.clone()]) {
            Some(found) => {
                let word = found.get(2).expect("the word group takes part").range();
                words.push(line.piece(verdict.start + word.start..verdict.start + word.end));
                Value::String(Text::from(&found[1]))
            }
            None => Value::Null,
        }
    });
    let names = Value::Array(names.collect());
    let failed = words
        .into_iter()
        .find(|word| word.starts_with(&Text::from("FAIL ")));
    let wanted = member(want, "verdicts", run)?;
    if !equal(&names, wanted) {
        return Ok(Some(text!(
            run,
            " judges ",
            repr(&names),
            ", the row ",
            python::str_of(wanted)
        )));
    }
    let owed = credit.starts_with(&Text::from("FAIL ")).then_some(credit);
    if failed.as_ref() == owed {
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
/// disagree with the run lines: `runs` holds the counts of legal and hostile lines, and `hostile` the count
/// of each hostile scenario and root.
fn count_reasons(
    row: &Value,
    [legal, hostiles, first, last]: [u32; 4],
    runs: (usize, usize),
    hostile: &BTreeMap<(String, u32), usize>,
    reasons: &mut Vec<Text>,
) -> Result<(), Error> {
    if (legal as usize, hostiles as usize) != runs {
        reasons.push(text!(
            "the count line names ",
            legal.to_string(),
            " legal and ",
            hostiles.to_string(),
            " hostile runs, the lines ",
            runs.0,
            " and ",
            runs.1
        ));
    }
    let table = member_of(row, "hostile")?;
    let listed = |name: &str| matches!(table, Value::Object(object) if object.get(name).is_some());
    let stray: Vec<(&str, u32)> = hostile
        .iter()
        .filter(|((name, root), count)| {
            **count != 1 || !listed(name) || !(first..=last).contains(root)
        })
        .map(|((name, root), _)| (name.as_str(), *root))
        .collect();
    let size = python::len(table).ok_or_else(|| unreadable("the row's `hostile`", Some(table)))?;
    let wanted = i128::try_from(size).expect("a length fits in an i128")
        * (i128::from(last) - i128::from(first) + 1);
    if !stray.is_empty()
        || i128::try_from(hostile.len()).expect("a length fits in an i128") != wanted
    {
        reasons.push(text!(
            hostile.len(),
            " hostile runs, ",
            pairs(&stray[..stray.len().min(8)]),
            " among those repeated or outside roots ",
            first.to_string(),
            " to ",
            last.to_string(),
            ", where the row's hostile scenarios need ",
            wanted.to_string()
        ));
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
    let Value::Object(table) = member_of(row, "hostile")? else {
        return Err(unreadable(
            "the row's `hostile`",
            member_of(row, "hostile").ok(),
        ));
    };
    match table.get(name) {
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
        .map(|(name, root)| format!("({}, {root})", repr(&Value::String(Text::from(*name)))))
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
