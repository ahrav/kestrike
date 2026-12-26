//! The rule that writes a recorded `fleet-scenarios` row, and the lines of a run of it, in the form the
//! head's rules read. The recorded documents of the selector's cases and of the hardware host's
//! registry predate the situation names and the digest rows. The library's unit tests and the
//! integration tests both include this file; each includes it below a module that names `Object`,
//! `Text` and `Value`.

use super::{Object, Text, Value};

/// The most situations a count names: the recorded row's member expression holds a run line to nine.
const MOST_NAMED: usize = 9;

/// `head_form` writes a `fleet-scenarios` row of a recording and the lines of a run of it in the form
/// the head's rules read. The recording predates the situation names and the digest rows.
///
/// The recorded row holds one count of situations for a group and for a hostile entry. Each scenario
/// of a group of `judged` takes a group of its own with its group's other members, and each scenario of
/// either table takes as many names as its count: the names of the row's situations witness behind the
/// first, each given once in the tables' order, and the first name for every count left once those are
/// given. A run of the recorded row on 16 roots then requires each name behind the first 16 times and
/// the first name for the rest, which is what the recorded passing run's situations line counts.
///
/// The recorded lines hold the digests line and no digest row. Ahead of each digests line the rule
/// writes, with one digest, the digest row of each scenario the row's members name and of the drawn
/// cycles on root 1: as the lane's own process prints it, and under the label of each of the two fresh
/// processes. A row carries the credit the judge holds it to, as the selector's sample run writes it:
/// the `credit` of the scenario's entry in the row's `hostile` table where that is a string, and
/// `pass` for every other scenario and for the drawn cycles. Every other line stays as it is.
///
/// A case's edits stand in the recording's form, so the cases write the edited row and lines. A row
/// without a situations witness takes the one name `situation`. What the rule cannot name stays as it
/// is: a row or a table of another type, a group or an entry that is no object, and `situations` other
/// than a count of at most [`MOST_NAMED`]. A group whose `scenarios` are no list, or an empty one, stays
/// one group, and a row whose `members` are no list takes no digest row.
pub(crate) fn head_form(row: &Value, lines: &[Text]) -> (Value, Vec<Text>) {
    const WITNESS: &str = "^fleet: situations reached: ";
    const DIGESTS: &str = " scenario digests of root 1 reported alike by two fresh processes";
    let Value::Object(recorded) = row else {
        return (row.clone(), lines.to_vec());
    };
    let witness = match recorded.get("witnesses") {
        Some(Value::Array(witnesses)) => witnesses.iter().find_map(|witness| match witness {
            Value::String(witness) => witness.to_str()?.strip_prefix(WITNESS),
            _ => None,
        }),
        _ => None,
    };
    let mut names = witness
        .unwrap_or("situation")
        .split(", ")
        .map(|item| item.split(' ').next().expect("a split gives an item"));
    let first = names.next().expect("a split gives an item");
    let mut named = |holder: &Object| {
        let count = match holder.get("situations") {
            Some(Value::Integer(count)) => count.to_string().parse::<usize>().ok(),
            _ => None,
        };
        let mut own = holder.clone();
        if let Some(count) = count.filter(|count| *count <= MOST_NAMED) {
            let taken = (0..count).map(|_| Text::from(names.next().unwrap_or(first)));
            own.insert(
                "situations",
                Value::Array(taken.map(Value::String).collect()),
            );
        }
        own
    };
    let mut head = recorded.clone();
    if let Some(Value::Array(groups)) = recorded.get("judged") {
        let mut judged = Vec::new();
        for group in groups {
            match group {
                Value::Object(group) => match group.get("scenarios") {
                    Some(Value::Array(scenarios)) if !scenarios.is_empty() => {
                        for scenario in scenarios {
                            let mut own = named(group);
                            own.insert("scenarios", Value::Array(vec![scenario.clone()]));
                            judged.push(Value::Object(own));
                        }
                    }
                    _ => judged.push(Value::Object(named(group))),
                },
                other => judged.push(other.clone()),
            }
        }
        head.insert("judged", Value::Array(judged));
    }
    if let Some(Value::Object(entries)) = recorded.get("hostile") {
        let mut hostile = Object::new();
        for (name, entry) in entries.iter() {
            let entry = match entry {
                Value::Object(entry) => Value::Object(named(entry)),
                other => other.clone(),
            };
            hostile.insert(name.clone(), entry);
        }
        head.insert("hostile", Value::Object(hostile));
    }
    let mut scenarios: Vec<(&str, &str)> = Vec::new();
    if let Some(Value::Array(members)) = recorded.get("members") {
        for member in members {
            let Value::String(member) = member else {
                continue;
            };
            let Some(member) = member.to_str() else {
                continue;
            };
            let scenario = member
                .rsplit_once(" root ")
                .map_or(member, |(name, _)| name);
            if scenarios.iter().any(|(held, _)| *held == scenario) {
                continue;
            }
            let credit = match recorded.get("hostile") {
                Some(Value::Object(entries)) => match entries.get(scenario) {
                    Some(Value::Object(entry)) => match entry.get("credit") {
                        Some(Value::String(credit)) => credit.to_str(),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            };
            scenarios.push((scenario, credit.unwrap_or("pass")));
        }
        scenarios.push(("cycles", "pass"));
    }
    let (closing, digest) = (Text::from(DIGESTS), "5a".repeat(32));
    let mut written = Vec::with_capacity(lines.len());
    for line in lines {
        if line.ends_with(&closing) {
            for label in ["", "process 1 ", "process 2 "] {
                written.extend(scenarios.iter().map(|(scenario, credit)| {
                    Text::from(format!(
                        "fleet: {label}scenario-digest {scenario} root 1: {credit}; digest {digest}"
                    ))
                }));
            }
        }
        written.push(line.clone());
    }
    (Value::Object(head), written)
}

/// `head_inventory` is `inventory` with each `fleet-scenarios` row of its qualified lanes as
/// [`head_form`] writes it. An inventory, a qualified entry, a lane or a rows member of another type
/// stays as it is.
pub(crate) fn head_inventory(inventory: Value) -> Value {
    let mut top = match inventory {
        Value::Object(top) => top,
        other => return other,
    };
    let Some(Value::Object(lanes)) = top.get("qualified") else {
        return Value::Object(top);
    };
    let scenarios = Value::String(Text::from("fleet-scenarios"));
    let mut named = Object::new();
    for (name, lane) in lanes.iter() {
        let lane = match lane {
            Value::Object(lane) => match lane.get("rows") {
                Some(Value::Array(rows)) => {
                    let rows = rows.iter().map(|row| match row {
                        Value::Object(held) if held.get("id") == Some(&scenarios) => {
                            head_form(row, &[]).0
                        }
                        _ => row.clone(),
                    });
                    let mut lane = lane.clone();
                    lane.insert("rows", Value::Array(rows.collect()));
                    Value::Object(lane)
                }
                _ => Value::Object(lane.clone()),
            },
            other => other.clone(),
        };
        named.insert(name.clone(), lane);
    }
    top.insert("qualified", Value::Object(named));
    Value::Object(top)
}
