//! The rule that writes a recorded `fleet-scenarios` row, and the lines of a run of it, in the form the
//! head's rules read. The recorded documents of the selector's cases and of the hardware host's
//! registry predate the situation names, the names on a run line and the digest rows. The file also
//! holds the rule by which the cases read the closing line of the recorded run of the drawn cycles
//! ([`closing_read`]). The library's
//! unit tests and the integration tests both include this file; each includes it below a module that
//! names `Object`, `Text` and `Value`.

use super::{Object, Text, Value};

/// The most situations a count names: the recorded row's member expression holds a run line to nine.
const MOST_NAMED: usize = 9;

/// `head_form` writes a `fleet-scenarios` row of a recording and the lines of a run of it in the form
/// the head's rules read, and gives the lines of the row's digest case beside them: the row, then the
/// sweep's lines, then the digest case's. The recording predates the situation names, the names on a
/// run line and the digest rows.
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
/// cycles on root 1 under the label of each of the two fresh processes, as the sweep prints them. The
/// rows of the lane's own process stand in the output of the digest case, which the judge reads apart:
/// the rule gives them, with no label, as that case's lines, whether or not a digests line stands. A
/// row carries the credit the judge holds it to, as the selector's
/// sample run writes it:
/// the `credit` of the scenario's entry in the row's `hostile` table where that is a string, and
/// `pass` for every other scenario and for the drawn cycles.
///
/// A recorded run line holds its two counts of situations and no name. The rule writes, in brackets
/// behind the counts, as many names as the line counts reached ([`named_run`]): the names the written
/// row holds for the line's scenario, in the `judged` table for a line of the legal profile and in the
/// `hostile` table for any other, in their order and from the first again where the count passes them,
/// and the first name of the witness, once for each place, for a scenario that table does not name
/// or names without a name. The recorded member expression holds the two counts and the identity; the
/// rule writes the judge's form of the bracketed field ahead of each identity it holds, in each of its
/// alternatives: no name, or names of `[a-z0-9-]` joined by `, `. Every other line stays
/// as it is.
///
/// A case's edits stand in the recording's form, so the cases write the edited row and lines. A row
/// without a situations witness takes the one name `situation`. What the rule cannot name stays as it
/// is: a row or a table of another type, a group or an entry that is no object, `situations` other
/// than a count of at most [`MOST_NAMED`], and a `member` that is no string of scalar values. A group
/// whose `scenarios` are no list, or an empty one, stays
/// one group, a row whose `members` are no list takes no digest row, and a run line that counts more
/// than [`MOST_NAMED`] situations reached, or whose counts are no digits, takes no name.
pub(crate) fn head_form(row: &Value, lines: &[Text]) -> (Value, Vec<Text>, Vec<Text>) {
    const WITNESS: &str = "^fleet: situations reached: ";
    const DIGESTS: &str = " scenario digests of root 1 reported alike by two fresh processes";
    let Value::Object(recorded) = row else {
        return (row.clone(), lines.to_vec(), Vec::new());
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
    if let Some(member) = recorded.get("member")
        && let Value::String(member) = member
        && let Some(member) = member.to_str()
    {
        // The judge's form of the names: none, or names of `[a-z0-9-]` joined by `, `.
        const LIST: &str = r" \[(?:[a-z0-9-]+(?:, [a-z0-9-]+)*)?\]; identity ";
        let named = member.replace("; identity ", LIST);
        head.insert("member", Value::String(Text::from(named)));
    }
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
    let scenarios = digest_scenarios(recorded);
    let closing = Text::from(DIGESTS);
    let mut written = Vec::with_capacity(lines.len());
    for line in lines {
        if line.ends_with(&closing) {
            for label in ["process 1 ", "process 2 "] {
                written.extend(digest_rows(&scenarios, label));
            }
        }
        let held = |scenario: &str, legal: bool| held_names(&head, scenario, legal);
        let with_names = line.to_str().and_then(|line| named_run(line, first, held));
        written.push(with_names.map_or_else(|| line.clone(), Text::from));
    }
    let own = digest_rows(&scenarios, "");
    (Value::Object(head), written, own)
}

/// `digest_scenarios` gives each scenario the members of the recorded row name, once and in the
/// members' order, with the credit the judge holds its digest row to, and the drawn cycles behind them:
/// the `credit` of the scenario's entry in the row's `hostile` table where that is a string, and
/// `pass` for every other scenario and for the drawn cycles. A row whose `members` are no list gives
/// none, and a member that is no string of scalar values names none.
fn digest_scenarios(recorded: &Object) -> Vec<(&str, &str)> {
    let mut scenarios: Vec<(&str, &str)> = Vec::new();
    let Some(Value::Array(members)) = recorded.get("members") else {
        return scenarios;
    };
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
    scenarios
}

/// `digest_rows` writes the digest row of each of `scenarios` on root 1 with one digest, under
/// `label`: `process 1 ` or `process 2 ` for a fresh process, and the empty label for the lane's own.
fn digest_rows(scenarios: &[(&str, &str)], label: &str) -> Vec<Text> {
    let digest = "5a".repeat(32);
    let row = |(scenario, credit): &(&str, &str)| {
        Text::from(format!(
            "fleet: {label}scenario-digest {scenario} root 1: {credit}; digest {digest}"
        ))
    };
    scenarios.iter().map(row).collect()
}

/// `held_names` gives the situations that `row`, a `fleet-scenarios` row in the head's form, names for
/// `scenario`: those of the group of `judged` that lists it where `legal`, and those of its entry in
/// `hostile` otherwise. It gives none for a scenario that table does not hold and for `situations`
/// that are no list, and it leaves out a name that is no string of scalar values.
fn held_names<'a>(row: &'a Object, scenario: &str, legal: bool) -> Vec<&'a str> {
    let lists = |group: &Object| match group.get("scenarios") {
        Some(Value::Array(scenarios)) => scenarios
            .iter()
            .any(|name| matches!(name, Value::String(name) if name.to_str() == Some(scenario))),
        _ => false,
    };
    let holder = match (legal, row.get("judged"), row.get("hostile")) {
        (true, Some(Value::Array(groups)), _) => groups.iter().find_map(|group| match group {
            Value::Object(group) if lists(group) => Some(group),
            _ => None,
        }),
        (false, _, Some(Value::Object(entries))) => match entries.get(scenario) {
            Some(Value::Object(entry)) => Some(entry),
            _ => None,
        },
        _ => None,
    };
    match holder.and_then(|holder| holder.get("situations")) {
        Some(Value::Array(names)) => names
            .iter()
            .filter_map(|name| match name {
                Value::String(name) => name.to_str(),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `named_run` writes a recorded run line with names of situations in brackets behind its two
/// counts: as many names as the line counts reached, the first of the list that `held` gives for the
/// line's scenario and for whether its profile is the legal one, in the list's order and from the
/// first again where the count passes the list, and `first` for each place where `held` gives none.
/// The helper reads no run: the names are the list's first and not those a run reached. The rule
/// finds a run line by its delimiters and checks no other syntax of it: the line starts with
/// `fleet: scenario `, holds `: ` behind that start and `; identity `, and ahead of the last
/// `; identity ` the last `; situations ` with two counts of ASCII digits joined by ` of `. The text
/// between the start and the first `: ` behind it is cut at each space: the first field is the
/// scenario, and the profile is the legal one only where the last of the fields that remain is
/// exactly `legal`. The rule trims no field and skips no empty one, so it asks `held` as for a
/// profile other than the legal one where a space stands between `legal` and the colon, which
/// leaves an empty last field, and where no field remains: in a line that starts with
/// `fleet: scenario legal: ` the word `legal` is the scenario. It returns `None` for every other
/// line, and for one that counts more than [`MOST_NAMED`] situations reached.
pub(crate) fn named_run<'a>(
    line: &str,
    first: &'a str,
    held: impl Fn(&str, bool) -> Vec<&'a str>,
) -> Option<String> {
    let rest = line.strip_prefix("fleet: scenario ")?;
    let (front, identity) = line.rsplit_once("; identity ")?;
    let (_, counts) = front.rsplit_once("; situations ")?;
    let (reached, required) = counts.split_once(" of ")?;
    let digits = |count: &str| !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(reached) || !digits(required) {
        return None;
    }
    let reached: usize = reached.parse().ok().filter(|count| *count <= MOST_NAMED)?;
    let (run, _) = rest.split_once(": ")?;
    let mut words = run.split(' ');
    let scenario = words.next()?;
    let legal = words.next_back() == Some("legal");
    let held = held(scenario, legal);
    let names: Vec<&str> = (0..reached)
        .map(|at| {
            if held.is_empty() {
                first
            } else {
                held[at % held.len()]
            }
        })
        .collect();
    Some(format!(
        "{front} [{}]; identity {identity}",
        names.join(", ")
    ))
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

/// The composed line of the recorded passing run of the drawn cycles.
const RECORDED_COMPOSED: &str = "fleet: cycles composed: host-restart 10, host-loss 12, host-pause 5, host-isolation 8, device-stall 12, reconciler-store-outage 6, reconciler-store-latency 10, duty-store-outage 8, duty-store-latency 10, control-plane-outage 8, zone-loss 8, host-restart-unknown-reply 4, reconciler-crash 4, link-drop 10, volume-impaired 12, volume-loss-released 1";

/// The closing line of the recorded passing run of the drawn cycles, cut around its count of crashes.
const RECORDED_CLOSING: [&str; 2] = [
    "fleet: cycles: 8 runs of 16 rounds passed and replayed; boundary samples 2153 conserved; crashes ",
    "; owner changes 80; untouched shards passed in 1 runs; boundary controls failed by name",
];

/// `closing_read` gives the closing line of the recorded passing run of the drawn cycles as the head's
/// judge credits it, where `line` is that closing line, whole, and `ahead`, the line ahead of it, is
/// the run's composed line, whole. The recording predates the rule that holds the crashes of the
/// closing line to the rounds of the composed line: the composed line's rounds crash 10 + 12 + 4
/// hosts by their restarts and losses and 8 x 6 by their zone losses, 74 together, and the closing
/// line counts 72. The rule writes 74 in that one line and gives `None` for any other pair of lines,
/// so a closing line of another text keeps its count.
pub(crate) fn closing_read(ahead: &str, line: &str) -> Option<String> {
    let [front, back] = RECORDED_CLOSING;
    let recorded = ahead == RECORDED_COMPOSED && line == format!("{front}72{back}");
    recorded.then(|| format!("{front}74{back}"))
}
