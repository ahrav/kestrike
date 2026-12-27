//! [`check_targets`] checks the contract's volumes against the profile and makes at most one
//! `ec2 describe-volumes` call. Before that call, [`check_targets`] checks for an empty target list, an unreadable mappings file, a mappings record that `mapped_volume` refuses, and a target other than the mapped volume, in that order.
//! It then checks each described volume in the reply's order.

use std::cmp::Ordering;
use std::ffi::OsStr;

use super::aws::words;
use super::constants::MULTI_ATTACH_ONE;
use super::deadline::{Deadlines, now};
use super::failure::Failure;
use super::mappings::mapped_volume;
use super::operator::Operator;
use super::replies::{ask, readable};
use super::seam::Seam;
use super::seconds::Seconds;
use super::section::Verdict;
use crate::host_stop::Record;
use crate::host_stop_controller::list_repr;
use crate::json::{Object, Value};
use crate::python::{iterated, repr, str_of};
use crate::text::{Text, text};

/// The answer of one target check.
#[must_use]
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Every described volume passed every check; the one answer that makes the targets eligible.
    Eligible,
    /// The verdict and the reason the caller records.
    Refused(Verdict, Text),
    /// The describe gave no reply and the phase's deadline stood spent at the reading behind it. The
    /// targets stand unverified, and the answer holds no refusal to record.
    Cut,
}

/// `operator` supplies the admitted contract, `profiles` the decoded FIS profiles file, and `profile` the profile to check.
#[derive(Clone, Copy, Debug)]
pub struct Targets<'a> {
    operator: &'a Operator,
    profiles: &'a Value,
    profile: &'a Value,
}

impl<'a> Targets<'a> {
    pub fn new(operator: &'a Operator, profiles: &'a Value, profile: &'a Value) -> Self {
        Self {
            operator,
            profiles,
            profile,
        }
    }
}

/// The least latency an episode holds before any target check: the profiles file's
/// `bounds.latency_min_ms.default`.
///
/// # Errors
///
/// [`least_latency`] returns [`Failure::Unreadable`] if a lookup along `bounds.latency_min_ms.default` fails.
pub fn least_latency(profiles: &Value) -> Result<Value, Failure> {
    let bounds = member(profiles, "bounds", "the FIS profiles file")?;
    let minimum = member(bounds, "latency_min_ms", "bounds")?;
    Ok(member(minimum, "default", "bounds.latency_min_ms")?.clone())
}

/// The member `key` of the object `value`, which a failure's sentence names as `of`.
///
/// # Errors
///
/// [`Failure::Unreadable`] where `value` is no object or holds no member `key`.
pub(super) fn member<'v>(value: &'v Value, key: &str, of: &str) -> Result<&'v Value, Failure> {
    match value {
        Value::Object(members) => members.get(key),
        _ => None,
    }
    .ok_or_else(|| Failure::Unreadable(text!(of, " holds no ", key)))
}

fn index<'v>(container: &'v Value, key: &Value) -> Option<&'v Value> {
    match (container, key) {
        (Value::Object(members), Value::String(key)) => members.get_text(key),
        (Value::Array(items), Value::Integer(_) | Value::Bool(_)) => {
            let at = position(key, items.len())?;
            items.get(at)
        }
        _ => None,
    }
}

fn position(key: &Value, length: usize) -> Option<usize> {
    let at: i128 = match key {
        Value::Integer(whole) => whole.to_string().parse().ok()?,
        Value::Bool(flag) => i128::from(*flag),
        _ => return None,
    };
    let length = i128::try_from(length).ok()?;
    let at = if at < 0 { at.checked_add(length)? } else { at };
    if (0..length).contains(&at) {
        usize::try_from(at).ok()
    } else {
        None
    }
}

fn refused(reason: Text) -> Target {
    Target::Refused(Verdict::Invalid, reason)
}

/// Holds `mapped`, the volume one read of the mappings file gave, or none where that read gave no
/// volume, to the contract's `volumes`: none where `mapped` is a volume that every one of them
/// equals, and else the refusal's reason, `unexpected targets ` and the list of the contract's
/// volumes in ascending order. [`check_targets`] passes the volume `mapped_volume` returned, and
/// the launch the `volume` of the facts it read for the launch identity, so one equality and one
/// sentence hold both reads to the contract.
pub(super) fn unexpected_targets(volumes: &[Text], mapped: Option<&Text>) -> Option<Text> {
    if mapped.is_some_and(|mapped| volumes.iter().all(|volume| volume == mapped)) {
        return None;
    }
    Some(text!(
        "unexpected targets ",
        list_repr(sorted(volumes.iter()))
    ))
}

/// After the target list and mappings pass validation, [`check_targets`] asks for all target volumes in one `ec2 describe-volumes` call under `deadline`.
/// `mappings` is the value of `KESTRIKE_MAPPINGS`.
/// A describe with no reply, a spent limit or words no argument can carry included, is
/// [`Target::Cut`] where `deadline` is given and the clock reads at or past it behind the call, and
/// otherwise a [`Verdict::Inconclusive`] refusal; a reply of an unreadable shape is that refusal too.
/// Behind that clock reading [`check_targets`] reads `record`, so a signal stored up to the reading
/// ends the check under an armed record, ahead of the reading's error, the refusal and the cut.
/// [`least_latency`] supplies the initial value of `least` for the episode.
/// Under a profile with `latency_ms`, each volume that reaches the latency step writes its type's floor to `least` before the bounds are compared.
/// After the check, `least` holds the floor the last volume to reach that step wrote, whatever a later
/// volume, refusal or failure gave; where no volume reached it, `least` holds the caller's value.
///
/// # Errors
///
/// A clock read can report a system error and a call a signal from the [`Record`].
/// [`check_targets`] propagates the errors of [`call`](super::call) for the describe: the failure
/// of [`Seam::command`] and timeout overflow when `starts` returns `true` and the call limit exceeds 2,147,483,647 ms.
/// [`Failure::Unreadable`] identifies a failed member lookup: an absent key, a container that is not an object, or an array of eligible types read at a position outside it.
/// [`Failure::Unreadable`] also reports eligible types that are not iterable and latency bounds that are not two numbers.
pub fn check_targets(
    seam: &mut impl Seam,
    deadlines: &Deadlines,
    record: &mut Record<'_>,
    targets: &Targets<'_>,
    mappings: Option<&OsStr>,
    deadline: Option<f64>,
    least: &mut Value,
) -> Result<Target, Failure> {
    let volumes = targets.operator.volumes();
    if volumes.is_empty() {
        return Ok(refused(Text::from("empty target list")));
    }
    let mapped = match mapped_volume(mappings) {
        Ok(mapped) => mapped,
        Err(rejected) => return Ok(refused(rejected.sentence().clone())),
    };
    if let Some(reason) = unexpected_targets(volumes, Some(&mapped)) {
        return Ok(refused(reason));
    }
    let (ec2, describe, ids) = (
        Text::from("ec2"),
        Text::from("describe-volumes"),
        Text::from("--volume-ids"),
    );
    let mut request: Vec<&Text> = vec![&ec2, &describe, &ids];
    request.extend(volumes);
    let request = words(&request, targets.operator);
    let described = ask(seam, deadlines, record, request.as_deref(), deadline)?;
    let Some(described) = described else {
        let standing = match deadline {
            None => Ok(true),
            Some(deadline) => now(seam.clocks()).map(|now| now < deadline),
        };
        record.read()?;
        return Ok(if standing? {
            Target::Refused(
                Verdict::Inconclusive,
                Text::from("the volumes could not be described"),
            )
        } else {
            Target::Cut
        });
    };
    if !readable(&described) {
        return Ok(Target::Refused(
            Verdict::Inconclusive,
            Text::from("the volumes were described in an unreadable shape"),
        ));
    }
    let described = described_volumes(&described);
    let ids = sorted(described.iter().map(|volume| string(volume, "VolumeId")));
    if ids != sorted(volumes.iter()) {
        return Ok(refused(text!(
            "a target volume was not described: the reply names ",
            list_repr(ids)
        )));
    }
    Holding::new(targets)?.hold(&described, least)
}

fn described_volumes(described: &Value) -> Vec<&Object> {
    let Value::Object(reply) = described else {
        unreachable!("a readable reply is an object");
    };
    let Some(Value::Array(volumes)) = reply.get("Volumes") else {
        unreachable!("a readable reply holds an array of volumes");
    };
    volumes.iter().map(fields).collect()
}

fn fields(value: &Value) -> &Object {
    match value {
        Value::Object(fields) => fields,
        _ => unreachable!("a readable reply's volumes, attachments and tags are objects"),
    }
}

fn string<'v>(fields: &'v Object, key: &str) -> &'v Text {
    match fields.get(key) {
        Some(Value::String(text)) => text,
        _ => unreachable!("a readable reply holds the string {key}"),
    }
}

fn sorted<'t>(items: impl Iterator<Item = &'t Text>) -> Vec<&'t Text> {
    let mut items: Vec<&Text> = items.collect();
    items.sort();
    items
}

fn items<'v>(fields: &'v Object, key: &str) -> &'v [Value] {
    match fields.get(key) {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}

struct Holding<'a> {
    targets: &'a Targets<'a>,
    eligible: &'a Value,
    mode: &'a Value,
}

impl<'a> Holding<'a> {
    fn new(targets: &'a Targets<'a>) -> Result<Self, Failure> {
        let types = member(targets.profiles, "eligible_types", "the FIS profiles file")?;
        let action = member(targets.profile, "action", "the FIS profile")?;
        let eligible = index(types, action).ok_or_else(|| {
            Failure::Unreadable(text!(
                "the FIS profiles file's eligible_types ",
                repr(types),
                " holds no member for the action ",
                repr(action)
            ))
        })?;
        let mode = member(targets.profile, "attachment", "the FIS profile")?;
        Ok(Self {
            targets,
            eligible,
            mode,
        })
    }

    fn hold(&self, volumes: &[&Object], least: &mut Value) -> Result<Target, Failure> {
        for volume in volumes {
            if let Some(reason) = self.volume(volume, least)? {
                return Ok(refused(reason));
            }
        }
        Ok(Target::Eligible)
    }

    fn volume(&self, volume: &Object, least: &mut Value) -> Result<Option<Text>, Failure> {
        let vid = string(volume, "VolumeId");
        let kind = string(volume, "VolumeType");
        let attachments: Vec<&Object> = items(volume, "Attachments").iter().map(fields).collect();
        let attached = sorted(attachments.iter().map(|one| string(one, "InstanceId")));
        if !self.lists(kind)? {
            return Ok(Some(text!(
                vid,
                " is ",
                kind,
                ", ineligible for the action"
            )));
        }
        let unknown = Text::from("unknown");
        let transitional = sorted(attachments.iter().filter_map(|one| match one.get("State") {
            Some(Value::String(state)) if *state == "attached" => None,
            Some(Value::String(state)) => Some(state),
            _ => Some(&unknown),
        }));
        if let Some(first) = transitional.first() {
            return Ok(Some(text!(
                vid,
                " has an attachment in state ",
                first.repr(),
                ", not attached"
            )));
        }
        if !disposable(volume) {
            return Ok(Some(text!(vid, " is not tagged disposable")));
        }
        if let Some(reason) = self.mode_refusal(volume, vid, attached.len()) {
            return Ok(Some(reason));
        }
        let declared = self
            .targets
            .operator
            .attachments()
            .iter()
            .find(|(declared, _)| declared == vid)
            .map_or_else(Vec::new, |(_, instances)| sorted(instances.iter()));
        if declared != attached {
            return Ok(Some(text!(
                vid,
                " attachments ",
                list_repr(attached),
                " are not the declared set"
            )));
        }
        self.latency(kind, least)
    }

    /// Python's `kind in eligible` for the eligible types of the profile's action.
    fn lists(&self, kind: &Text) -> Result<bool, Failure> {
        match self.eligible {
            Value::Object(types) => Ok(types.get_text(kind).is_some()),
            Value::String(types) => Ok(types.contains(kind)),
            other => match iterated(other) {
                Some(types) => Ok(types
                    .iter()
                    .any(|listed| matches!(listed, Value::String(listed) if listed == kind))),
                None => Err(Failure::Unreadable(text!(
                    "the eligible types ",
                    repr(other),
                    " of the profile's action list no volume type"
                ))),
            },
        }
    }

    fn mode_refusal(&self, volume: &Object, vid: &Text, count: usize) -> Option<Text> {
        let multi = volume.get("MultiAttachEnabled");
        match self.mode {
            Value::String(mode) if *mode == "single" => {
                if count > 1 {
                    Some(text!(
                        vid,
                        " has ",
                        count,
                        " attachments under a single-attachment profile"
                    ))
                } else if matches!(multi, Some(Value::Bool(true))) {
                    Some(text!(
                        vid,
                        " has Multi-Attach enabled under a single-attachment profile"
                    ))
                } else {
                    None
                }
            }
            Value::String(mode) if *mode == MULTI_ATTACH_ONE => {
                if !matches!(multi, Some(Value::Bool(true))) {
                    Some(text!(
                        vid,
                        " has Multi-Attach disabled or unreported under a Multi-Attach profile"
                    ))
                } else if count != 1 {
                    Some(text!(
                        vid,
                        " has ",
                        count,
                        " attachments under a Multi-Attach profile, which admits exactly one"
                    ))
                } else {
                    None
                }
            }
            other => Some(text!(
                vid,
                " is checked under the attachment mode ",
                repr(other),
                ", which no target check implements"
            )),
        }
    }

    fn latency(&self, kind: &Text, least: &mut Value) -> Result<Option<Text>, Failure> {
        let Value::Object(profile) = self.targets.profile else {
            unreachable!("a profile that names an action is an object");
        };
        let Some(latency) = profile.get("latency_ms") else {
            return Ok(None);
        };
        let bounds = member(self.targets.profiles, "bounds", "the FIS profiles file")?;
        let Value::Object(minimum) = member(bounds, "latency_min_ms", "bounds")? else {
            return Err(Failure::Unreadable(Text::from(
                "bounds.latency_min_ms is no object to look a volume type up in",
            )));
        };
        let default = minimum.get("default").ok_or_else(|| {
            Failure::Unreadable(Text::from("bounds.latency_min_ms holds no default"))
        })?;
        let floor = minimum.get_text(kind).unwrap_or(default);
        *least = floor.clone();
        let above = at_most(floor, latency)?;
        let most = member(bounds, "latency_max_ms", "bounds")?;
        if above && at_most(latency, most)? {
            return Ok(None);
        }
        Ok(Some(text!(
            "latency ",
            str_of(latency),
            " ms outside ",
            str_of(floor),
            " to ",
            str_of(most),
            " ms"
        )))
    }
}

fn disposable(volume: &Object) -> bool {
    let mut value = None;
    for tag in items(volume, "Tags").iter().map(fields) {
        if matches!(tag.get("Key"), Some(Value::String(key)) if *key == "disposable") {
            value = tag.get("Value");
        }
    }
    matches!(value, Some(Value::String(value)) if *value == "true")
}

fn at_most(left: &Value, right: &Value) -> Result<bool, Failure> {
    match (Seconds::of(left), Seconds::of(right)) {
        (Some(left), Some(right)) => Ok(matches!(
            left.order(&right),
            Some(Ordering::Less | Ordering::Equal)
        )),
        _ => Err(Failure::Unreadable(text!(
            "the latency bound ",
            repr(left),
            " and ",
            repr(right),
            " are no two numbers to compare"
        ))),
    }
}
