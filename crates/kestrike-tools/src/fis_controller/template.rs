//! [`Template`] builds an FIS experiment template for one episode.
//! [`Binding::unbound`] compares the observed experiment with the template on its first call.

use std::cmp::Ordering;

use super::failure::Failure;
use super::operator::Operator;
use super::replies::object as fields;
use super::seconds::Seconds;
use super::section::Section;
use crate::json::{self, Object, Value};
use crate::python::{equal, iterated, str_of, truthy};
use crate::text::{Text, text};

const LATENCY_ACTION: &str = "aws:ebs:volume-io-latency";

fn string(text: impl Into<Text>) -> Value {
    Value::String(text.into())
}

fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

/// The experiment template of one episode: the contract, the profile, the profile's name and the
/// episode's name it is built from.
#[derive(Clone, Copy, Debug)]
pub struct Template<'a> {
    operator: &'a Operator,
    profile: &'a Value,
    name: &'a Text,
    episode: &'a Text,
}

impl<'a> Template<'a> {
    /// `name` is the profile's name, which the template's description holds before `episode`.
    pub fn new(
        operator: &'a Operator,
        profile: &'a Value,
        name: &'a Text,
        episode: &'a Text,
    ) -> Self {
        Self {
            operator,
            profile,
            name,
            episode,
        }
    }

    fn member(&self, key: &str) -> Result<&'a Value, Failure> {
        fields(self.profile)
            .and_then(|profile| profile.get(key))
            .ok_or_else(|| Failure::Unreadable(text!("the FIS profile holds no ", key)))
    }

    /// The target ARNs take the partition of the contract's role.
    /// For the latency action, each truthy `read` or `write` value selects 100 percent at `latency_ms` for that direction.
    /// Each falsy `read` or `write` value selects 0.1 percent at `least` for that direction.
    ///
    /// # Errors
    ///
    /// [`Failure::Unreadable`] for a profile without `duration_seconds` or `action`, and for a
    /// latency profile without `read`, `write` or `latency_ms`.
    pub fn document(&self, request: &Text, least: &Value) -> Result<Value, Failure> {
        let operator = self.operator;
        let partition = partition(operator.role_arn());
        let arns: Vec<Value> = operator
            .volumes()
            .iter()
            .map(|volume| {
                string(text!(
                    "arn:",
                    partition,
                    ":ec2:",
                    operator.region(),
                    ":",
                    operator.account(),
                    ":volume/",
                    volume
                ))
            })
            .collect();
        let duration = string(text!("PT", str_of(self.member("duration_seconds")?), "S"));
        let action = self.member("action")?;
        let parameters = if matches!(action, Value::String(action) if *action == LATENCY_ACTION) {
            let (read, write) = (truthy(self.member("read")?), truthy(self.member("write")?));
            let latency = str_of(self.member("latency_ms")?);
            let least = str_of(least);
            let percentage = |on: bool| string(if on { "100" } else { "0.1" });
            let milliseconds = |on: bool| string(if on { latency.clone() } else { least.clone() });
            object([
                ("readIOPercentage", percentage(read)),
                ("readIOLatencyMilliseconds", milliseconds(read)),
                ("writeIOPercentage", percentage(write)),
                ("writeIOLatencyMilliseconds", milliseconds(write)),
                ("duration", duration),
            ])
        } else {
            object([("duration", duration)])
        };
        let mut stops: Vec<Value> = operator
            .stop_alarms()
            .iter()
            .map(|alarm| {
                object([
                    ("source", string("aws:cloudwatch:alarm")),
                    ("value", string(alarm.clone())),
                ])
            })
            .collect();
        if stops.is_empty() {
            stops.push(object([("source", string("none"))]));
        }
        let volumes = object([
            ("resourceType", string("aws:ec2:ebs-volume")),
            ("resourceArns", Value::Array(arns)),
            ("selectionMode", string("ALL")),
        ]);
        let fault = object([
            ("actionId", action.clone()),
            ("parameters", parameters),
            ("targets", object([("Volumes", string("Volumes"))])),
        ]);
        let tags = object([
            ("episode", string(self.episode.clone())),
            ("request", string(request.clone())),
        ]);
        Ok(object([
            ("description", string(text!(self.name, " ", self.episode))),
            ("roleArn", string(operator.role_arn().clone())),
            ("targets", object([("Volumes", volumes)])),
            ("actions", object([("fault", fault)])),
            ("stopConditions", Value::Array(stops)),
            ("tags", tags),
        ]))
    }

    /// `bound` compares `experiment` with [`Template::document`] built at `least`: its `actions`
    /// must hold the `fault` action alone, with the document's `actionId`, `parameters` and
    /// `targets`; its `targets` must hold the `Volumes` group alone, equal to the document's once
    /// both drop their falsy members and sort `resourceArns`; its `roleArn` must equal the
    /// document's; and its `stopConditions`, each written as sorted one-line JSON, must equal the
    /// document's in sorted order. `resourceArns` iterates as Python iterates it, so an object's keys
    /// stand for its entries. The comparison reads those members alone.
    /// `bound` returns `false` for an experiment of another shape and where [`Template::document`]
    /// returns an error.
    pub fn bound(&self, least: &Value, experiment: &Value) -> bool {
        let Ok(expected) = self.document(&Text::new(), least) else {
            return false;
        };
        matches(&expected, experiment).unwrap_or(false)
    }
}

/// `role_arn` holds six fields separated by `:`; `partition` returns the second.
fn partition(role_arn: &Text) -> Text {
    let mut head = role_arn.clone();
    for _ in 0..4 {
        head = head.rpartition(b':').0;
    }
    head.rpartition(b':').1
}

fn get<'v>(value: &'v Value, key: &str) -> &'v Value {
    fields(value)
        .and_then(|fields| fields.get(key))
        .expect("the template document holds the member")
}

fn or_empty<'v>(value: Option<&'v Value>, empty: &'v Value) -> &'v Value {
    match value {
        Some(value) if truthy(value) => value,
        _ => empty,
    }
}

fn conditions(listed: &Value) -> Option<Vec<String>> {
    let mut written: Vec<String> = iterated(listed)?.iter().map(json::line_sorted).collect();
    written.sort();
    Some(written)
}

fn only<'o>(members: &'o Object, key: &str) -> Option<&'o Value> {
    members.get(key).filter(|_| members.len() == 1)
}

fn matches(expected: &Value, experiment: &Value) -> Option<bool> {
    let observed = fields(experiment)?;
    let (empty, null, none) = (
        Value::Object(Object::new()),
        Value::Null,
        Value::Array(Vec::new()),
    );
    let actions = fields(observed.get("actions").unwrap_or(&empty))?;
    let have = fields(actions.get("fault").unwrap_or(&empty))?;
    let want = get(get(expected, "actions"), "fault");
    let listed = conditions(observed.get("stopConditions").unwrap_or(&none))?;
    let targets = or_empty(observed.get("targets"), &empty);
    let Some(volumes) = only(fields(targets)?, "Volumes") else {
        return Some(false);
    };
    let theirs = group(volumes)?;
    let ours = group(get(get(expected, "targets"), "Volumes"))?;
    Some(
        only(actions, "fault").is_some()
            && equal(have.get("actionId").unwrap_or(&null), get(want, "actionId"))
            && equal(
                or_empty(have.get("parameters"), &empty),
                get(want, "parameters"),
            )
            && equal(have.get("targets").unwrap_or(&null), get(want, "targets"))
            && equal(&theirs, &ours)
            && equal(
                observed.get("roleArn").unwrap_or(&null),
                get(expected, "roleArn"),
            )
            && Some(listed) == conditions(get(expected, "stopConditions")),
    )
}

/// `group` retains truthy target-group members and sorts `resourceArns`.
fn group(group: &Value) -> Option<Value> {
    if !truthy(group) {
        return Some(Value::Object(Object::new()));
    }
    let members = fields(group)?;
    let mut kept = Object::new();
    for (key, value) in members.iter().filter(|(_, value)| truthy(value)) {
        let value = if *key == "resourceArns" {
            Value::Array(sorted(value)?)
        } else {
            value.clone()
        };
        kept.insert(key.clone(), value);
    }
    Some(Value::Object(kept))
}

/// `sorted` gives Python's `sorted(value)` over the members [`iterated`] gives: an array's
/// elements, an object's keys or a string's code points. Zero or one member returns as it stands;
/// two or more sort where all are strings, or all are numbers with no NaN among them.
/// `sorted` returns `None` for a value Python cannot iterate and for two or more members of any other
/// kind.
fn sorted(value: &Value) -> Option<Vec<Value>> {
    let mut items = iterated(value)?.into_owned();
    if items.len() < 2 {
        return Some(items);
    }
    if items.iter().all(|item| matches!(item, Value::String(_))) {
        items.sort_by(|left, right| match (left, right) {
            (Value::String(left), Value::String(right)) => left.cmp(right),
            _ => Ordering::Equal,
        });
        return Some(items);
    }
    let numbers: Vec<Seconds> = items.iter().map(Seconds::of).collect::<Option<_>>()?;
    for number in &numbers {
        number.order(number)?;
    }
    let mut paired: Vec<(Seconds, Value)> = numbers.into_iter().zip(items).collect();
    paired.sort_by(|(left, _), (right, _)| left.order(right).unwrap_or(Ordering::Equal));
    Some(paired.into_iter().map(|(_, item)| item).collect())
}

/// Whether an episode's binding comparison has run. One `Binding` serves one episode, handed the
/// same [`Section`] on every call from the first full observation on: the first call compares and
/// records, and every later call answers from that section's `unbound_targets`. A section that
/// another caller edits, or another section, gives another answer.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Binding {
    checked: bool,
}

impl Binding {
    /// A binding whose comparison has not run.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the comparison of [`Binding::unbound`] has run, whatever it found.
    pub fn checked(&self) -> bool {
        self.checked
    }

    /// The first call compares `experiment` with `template` through [`Template::bound`].
    /// A mismatch records the sorted `resourceArns` of the experiment's `Volumes` target group as
    /// `unbound_targets`, or an empty list for `resourceArns` that are absent or that do not sort.
    /// Every call returns whether `section` holds `unbound_targets`; calls after the first read `section` alone.
    pub fn unbound(
        &mut self,
        section: &mut Section,
        template: &Template<'_>,
        least: &Value,
        experiment: &Value,
    ) -> bool {
        if !self.checked {
            if !template.bound(least, experiment) {
                let arns = fields(experiment)
                    .and_then(|experiment| fields(experiment.get("targets")?))
                    .and_then(|targets| fields(targets.get("Volumes")?))
                    .and_then(|volumes| sorted(volumes.get("resourceArns")?))
                    .unwrap_or_default();
                section
                    .insert("unbound_targets", Value::Array(arns))
                    .expect("the section's rules own other keys than unbound_targets");
            }
            self.checked = true;
        }
        section.contains("unbound_targets")
    }
}
