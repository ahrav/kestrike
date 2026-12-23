//! The module checks a campaign's shape, derives its id, admits its hosts and checks its registration
//! at its commit.
//!
//! [`admit_hosts`] reads the outcome file each host names, and [`registration`] reads blobs through the
//! caller's `held`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use super::patterns::COMMIT;
use super::records::evidence_problem;
use super::values::{ValueTest, digest, is_pin, is_ref, text, texts};
use super::vocabulary::{
    CAMPAIGN_KEYS, CONTRASTS, HEADER, KINDS, MAX_CELLS, MAX_HOSTS, ORDERS, RECORDS_PATH, SETS,
};
use crate::hit_gate::{Kind, PHASES, Refusal, integer};
use crate::json::{Integer, Object, Value};
use crate::python::{equal, hexdigest, repr, str_of};
use crate::text::{Text, text};

static ONE: LazyLock<Integer> = LazyLock::new(|| Integer::from(1_u64));

/// Returns `measure-` and the first 16 hexadecimal digits of the SHA-256 of the UTF-8 bytes of the
/// parts joined by `/`: the three `digests` in the order of [`KINDS`], `commit`, `patch`, and the
/// commit and patch digest of `baseline` when it is `Some`.
///
/// # Errors
///
/// Returns a fault if any part holds a lone surrogate, which UTF-8 cannot encode.
pub fn campaign_id(
    digests: [&Text; 3],
    commit: &Text,
    patch: &Text,
    baseline: Option<[&Text; 2]>,
) -> Result<Text, Refusal> {
    let parts = move || {
        digests
            .into_iter()
            .chain([commit, patch])
            .chain(baseline.into_iter().flatten())
    };
    if let Some(part) = parts().find(|part| part.to_str().is_none()) {
        return Err(Refusal::fault(text!(
            "the campaign id's part ",
            part.repr(),
            " holds a lone surrogate, which has no UTF-8 form"
        )));
    }
    let mut id = hexdigest(Text::join("/", parts()).as_bytes());
    id.truncate(16);
    Ok(text!("measure-", id))
}

/// The shape of a revision and of a baseline: `commit` names a full commit id, `patch_sha256` a
/// digest, and the object has exactly those two keys.
pub fn is_revision(value: &Value) -> bool {
    let Value::Object(members) = value else {
        return false;
    };
    exact(members, &["commit", "patch_sha256"])
        && matches!(members.get("commit"), Some(Value::String(commit)) if COMMIT.fullmatch(commit))
        && members.get("patch_sha256").is_some_and(digest)
}

const SHAPES: [(&str, ValueTest); 16] = [
    ("campaign", text),
    ("frame", pinned),
    ("statistics", pinned),
    ("policy", pinned),
    ("revision", is_revision),
    ("baseline", is_revision),
    ("contrast", contrast),
    ("safety", object),
    ("calibration", calibration_shape),
    ("blocks", blocks),
    ("target", target),
    ("header", object),
    ("hit_gate", is_ref),
    ("controls", controls),
    ("cells", cells),
    ("hosts", hosts),
];

/// The lists of a campaign and the shape of one element of each, in ascending order of their keys.
/// A list holds up to [`MAX_CELLS`] or [`MAX_HOSTS`] elements, so [`check_shape`] names the first
/// one that is off its shape.
const ELEMENTS: [(&str, ValueTest); 3] = [
    ("blocks", block_shape),
    ("cells", cell_shape),
    ("hosts", host_shape),
];

/// `check_shape` tests the value of each key the campaign holds; every key is optional.
///
/// # Errors
///
/// `check_shape` returns a [`Kind::Refused`] refusal if `campaign` is no object or holds a key outside
/// [`CAMPAIGN_KEYS`]; for an object the refusal goes on with the keys [`beside`] gives. Otherwise
/// the refusal lists the keys whose values fail their tests, in ascending order, and goes on with
/// [`first_off`], the first element off its shape of each such list of [`ELEMENTS`]. A list that
/// fails by its length or by two hosts of one id or instance alone has no such element.
pub fn check_shape(campaign: &Value) -> Result<(), Refusal> {
    let unkeyed = |held: &str| {
        Refusal::refused(text!(
            "the campaign is not an object of the keys ",
            listed(&CAMPAIGN_KEYS),
            held
        ))
    };
    let Value::Object(members) = campaign else {
        return Err(unkeyed(""));
    };
    let known = |key: &Text| CAMPAIGN_KEYS.iter().any(|name| *key == *name);
    if let Some(held) = beside(members, known) {
        return Err(unkeyed(&format!(": it holds {held} beside them")));
    }
    let mut bad: Vec<&str> = SHAPES
        .iter()
        .filter(|(key, test)| members.get(key).is_some_and(|value| !test(value)))
        .map(|&(key, _)| key)
        .collect();
    if bad.is_empty() {
        return Ok(());
    }
    bad.sort_unstable();
    Err(Refusal::refused(text!(
        "the campaign's ",
        listed(&bad),
        " are off their types (hosts and cells at most ",
        MAX_HOSTS.to_string(),
        " and ",
        MAX_CELLS.to_string(),
        ", hosts with distinct ids and instances)",
        first_off(members, &bad)
    )))
}

/// `first_off` is the end of the refusal of the keys `bad`: for each key of [`ELEMENTS`] among them
/// whose value in `members` is a list with an element off its shape, the key and the index of the
/// first such element, as `blocks[27]`; an empty text where no key has one.
fn first_off(members: &Object, bad: &[&str]) -> String {
    let places: Vec<String> = ELEMENTS
        .iter()
        .filter(|(key, _)| bad.contains(key))
        .filter_map(|(key, shape)| match members.get(key) {
            Some(Value::Array(elements)) => elements
                .iter()
                .position(|element| !shape(element))
                .map(|index| format!("{key}[{index}]")),
            _ => None,
        })
        .collect();
    match places.as_slice() {
        [] => String::new(),
        [place] => format!(": the first element off its type is {place}"),
        places => format!(
            ": the first elements off their types are {}",
            places.join(", ")
        ),
    }
}

fn listed(keys: &[&str]) -> String {
    repr(&Value::Array(
        keys.iter()
            .map(|&key| Value::String(Text::from(key)))
            .collect(),
    ))
}

/// `beside` is the list, written as [`repr`] writes it, of the keys of `members` that `known`
/// rejects, in ascending order, or `None` where `known` takes every key. A refusal that names the
/// keys an object may hold names with it the keys the object holds beside them, so its reader
/// compares no two lists.
pub(super) fn beside(members: &Object, known: impl Fn(&Text) -> bool) -> Option<String> {
    let mut held: Vec<&Text> = members
        .iter()
        .map(|(key, _)| key)
        .filter(|&key| !known(key))
        .collect();
    if held.is_empty() {
        return None;
    }
    held.sort();
    Some(repr(&Value::Array(
        held.into_iter().cloned().map(Value::String).collect(),
    )))
}

/// `exact` reads `object`'s keys as a set, since an [`Object`] holds each key once.
fn exact(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
}

fn among(value: &Value, names: &[&str]) -> bool {
    matches!(value, Value::String(found) if names.iter().any(|name| *found == *name))
}

fn at_most(items: &[Value], bound: u64) -> bool {
    u64::try_from(items.len()).is_ok_and(|count| count <= bound)
}

fn pinned(value: &Value) -> bool {
    matches!(value, Value::Null) || is_pin(value)
}

fn contrast(value: &Value) -> bool {
    among(value, &CONTRASTS)
}

fn object(value: &Value) -> bool {
    matches!(value, Value::Object(_))
}

const CLOCKS: [&str; 2] = ["trusted", "untrusted"];

fn host_shape(host: &Value) -> bool {
    matches!(host, Value::Object(host) if Host::of(host).is_ok())
}

fn cell_shape(cell: &Value) -> bool {
    let Value::Object(cell) = cell else {
        return false;
    };
    let named = ["class", "field", "stratum", "evidence", "host"]
        .iter()
        .all(|key| cell.get(key).is_some_and(text));
    if !named {
        return false;
    }
    let Some(evidence) = cell.get("evidence") else {
        return false;
    };
    let Value::Object(header_kinds) = &*HEADER else {
        return false;
    };
    let held = |key: &Text| matches!(header_kinds.get_text(key), Some(Value::Array(kinds)) if kinds.contains(evidence));
    cell.get("samples").is_none_or(is_ref)
        && cell.get("header").is_none_or(|header| {
            matches!(header, Value::Object(header) if header.iter().all(|(key, _)| held(key)))
        })
}

fn block_shape(block: &Value) -> bool {
    let Value::Object(block) = block else {
        return false;
    };
    let keys = [
        "set",
        "class",
        "posture",
        "order",
        "hosts",
        "volumes",
        "positions",
    ];
    exact(block, &keys)
        && block.get("set").is_some_and(|set| among(set, &SETS))
        && block.get("class").is_some_and(text)
        && block
            .get("posture")
            .is_some_and(|posture| among(posture, &PHASES))
        && block
            .get("order")
            .is_some_and(|order| among(order, &ORDERS))
        && block.get("hosts").is_some_and(texts)
        && block.get("volumes").is_some_and(texts)
        && matches!(block.get("positions"), Some(Value::Array(positions))
            if positions.len() <= 4 && positions.iter().all(position_shape))
}

fn position_shape(position: &Value) -> bool {
    let Value::Object(position) = position else {
        return false;
    };
    exact(position, &["arm", "run", "evidence", "outcomes"])
        && position
            .get("arm")
            .is_some_and(|arm| among(arm, &["A", "B"]))
        && position.get("run").is_some_and(text)
        && position.get("evidence").is_some_and(is_ref)
        && position.get("outcomes").is_some_and(object)
}

fn calibration_shape(value: &Value) -> bool {
    let Value::Object(phases) = value else {
        return false;
    };
    exact(phases, &["start", "end"])
        && phases.iter().all(|(_, phase)| {
            matches!(phase, Value::Object(phase)
                if exact(phase, &["host", "volumes", "evidence", "values"])
                    && phase.get("host").is_some_and(text)
                    && phase.get("volumes").is_some_and(texts)
                    && phase.get("evidence").is_some_and(is_ref)
                    && phase.get("values").is_some_and(object))
        })
}

fn blocks(value: &Value) -> bool {
    matches!(value, Value::Array(blocks) if at_most(blocks, MAX_CELLS) && blocks.iter().all(block_shape))
}

fn target(value: &Value) -> bool {
    matches!(value, Value::Object(target)
        if exact(target, &["receipt", "cell"])
            && target.get("receipt").is_some_and(is_ref)
            && target.get("cell").is_some_and(text))
}

fn controls(value: &Value) -> bool {
    let Value::Object(controls) = value else {
        return false;
    };
    controls.iter().all(|(_, control)| {
        matches!(control, Value::Object(control)
            if matches!(control.get("observed"), Some(Value::String(_)))
                && control.get("evidence").is_some_and(is_ref))
    })
}

fn cells(value: &Value) -> bool {
    matches!(value, Value::Array(cells) if at_most(cells, MAX_CELLS) && cells.iter().all(cell_shape))
}

fn hosts(value: &Value) -> bool {
    matches!(value, Value::Array(hosts)
        if at_most(hosts, MAX_HOSTS)
            && hosts.iter().all(host_shape)
            && distinct(hosts, "id")
            && distinct(hosts, "instance"))
}

fn distinct(hosts: &[Value], key: &str) -> bool {
    let mut seen = BTreeSet::new();
    hosts.iter().all(|host| {
        matches!(host, Value::Object(host)
            if matches!(host.get(key), Some(Value::String(name)) if seen.insert(name)))
    })
}

struct Host<'a> {
    id: &'a Text,
    instance: &'a Text,
    cpu_family: &'a Text,
    clock: &'a Text,
    reference: bool,
    members: &'a Object,
}

impl<'a> Host<'a> {
    /// `of` returns the host that `members` holds, or the sentence for the first member that fails: a
    /// member of another kind, in the order `id`, `instance`, `cpu_family`, `clock` and `reference`,
    /// comes before an empty text or a clock other than `trusted` and `untrusted`.
    fn of(members: &'a Object) -> Result<Self, &'static str> {
        let named = |key: &str, off: &'static str| match members.get(key) {
            Some(Value::String(name)) => Ok(name),
            _ => Err(off),
        };
        let id = named("id", "holds no text under id")?;
        let instance = named("instance", "holds no text under instance")?;
        let cpu_family = named("cpu_family", "holds no text under cpu_family")?;
        let clock = named("clock", "holds no text under clock")?;
        let Some(Value::Bool(reference)) = members.get("reference") else {
            return Err("holds no boolean under reference");
        };
        let empty = [
            (id, "holds an empty text under id"),
            (instance, "holds an empty text under instance"),
            (cpu_family, "holds an empty text under cpu_family"),
        ];
        if let Some((_, off)) = empty.into_iter().find(|(name, _)| name.is_empty()) {
            return Err(off);
        }
        if !CLOCKS.iter().any(|word| *clock == *word) {
            return Err("holds a text under clock other than trusted and untrusted");
        }
        Ok(Self {
            id,
            instance,
            cpu_family,
            clock,
            reference: *reference,
            members,
        })
    }

    fn read(at: usize, host: &'a Value) -> Result<Self, Refusal> {
        let off =
            |what: &str| Refusal::fault(text!("the campaign's host at index ", at, " ", what));
        let Value::Object(members) = host else {
            return Err(off("is no object"));
        };
        Self::of(members).map_err(off)
    }
}

struct Entry<'h, 'a> {
    host: &'h Host<'a>,
    digest: Option<&'a Text>,
    reasons: Vec<Text>,
}

/// `admit_hosts` returns each host's admission under its `id`, in list order: an object of
/// `instance`, `cpu_family`, `clock`, `reasons` and `admitted`. `hosts` are those [`check_shape`]
/// passed, and `family` is the header's `cpu_family`, null while undeclared.
///
/// A host's own reasons come first, in order: jobs and physical cores that are not both integers from
/// 1 to 2⁶⁴ − 1, or more jobs than cores; a declared `family` other than the host's under [`equal`];
/// and the problem [`evidence_problem`] gives for the host's `outcome`. A second pass adds at most one
/// reason per host, from the first pass's reasons and digests: a CPU family with other than one
/// reference host, a reference host with a reason of its own, or an outcome digest other than the
/// reference's. Each host's outcome file receives one read, in list order. A later host with an
/// earlier host's `id` replaces that host's entry and digest at the entry's position. `admitted` is
/// true for a host with no reason after the second pass.
///
/// # Errors
///
/// `admit_hosts` returns a fault before reading any file if a host is no object, lacks a text under
/// `id`, `instance`, `cpu_family` or `clock`, lacks a boolean under `reference`, holds an empty `id`,
/// `instance` or `cpu_family`, or holds a `clock` other than `trusted` and `untrusted`. It also returns
/// the fault of an outcome file's read.
pub fn admit_hosts(hosts: &[Value], family: &Value) -> Result<Object, Refusal> {
    let hosts = hosts
        .iter()
        .enumerate()
        .map(|(at, host)| Host::read(at, host))
        .collect::<Result<Vec<_>, _>>()?;
    let mut places: BTreeMap<&Text, usize> = BTreeMap::new();
    let mut entries: Vec<Entry<'_, '_>> = Vec::new();
    let mut place_of = Vec::with_capacity(hosts.len());
    for host in &hosts {
        let (reasons, digest) = own_reasons(host, family)?;
        let entry = Entry {
            host,
            digest,
            reasons,
        };
        let at = *places.entry(host.id).or_insert(entries.len());
        if at == entries.len() {
            entries.push(entry);
        } else {
            entries[at] = entry;
        }
        place_of.push(at);
    }
    let alone: Vec<bool> = entries
        .iter()
        .map(|entry| entry.reasons.is_empty())
        .collect();
    let mut references: BTreeMap<&Text, Vec<usize>> = BTreeMap::new();
    for (host, &at) in hosts.iter().zip(&place_of) {
        if host.reference {
            references.entry(host.cpu_family).or_default().push(at);
        }
    }
    for (host, &at) in hosts.iter().zip(&place_of) {
        let found = references
            .get(host.cpu_family)
            .map_or(&[][..], Vec::as_slice);
        let reason = match *found {
            [first] if !alone[first] => Some(text!(
                "reference host ",
                entries[first].host.id,
                " is not admitted on its own"
            )),
            [first] if entries[at].digest != entries[first].digest => Some(text!(
                "host ",
                host.id,
                "'s outcome digest differs from reference host ",
                entries[first].host.id,
                "'s"
            )),
            [_] => None,
            _ => Some(text!(
                "CPU family ",
                host.cpu_family,
                " has ",
                found.len(),
                " reference hosts, not one"
            )),
        };
        if let Some(reason) = reason {
            entries[at].reasons.push(reason);
        }
    }
    Ok(admissions(entries))
}

fn own_reasons<'a>(
    host: &Host<'a>,
    family: &Value,
) -> Result<(Vec<Text>, Option<&'a Text>), Refusal> {
    let mut reasons = Vec::new();
    let counted = |key| {
        host.members
            .get(key)
            .filter(|count| integer(count, Some(&ONE), None))
    };
    match (counted("jobs"), counted("physical_cores")) {
        (Some(Value::Integer(jobs)), Some(Value::Integer(cores))) => {
            if jobs > cores {
                reasons.push(text!(
                    "host ",
                    host.id,
                    " runs more jobs than its physical cores"
                ));
            }
        }
        _ => reasons.push(text!(
            "host ",
            host.id,
            " declares no positive jobs and physical_cores"
        )),
    }
    let declared = Value::String(host.cpu_family.clone());
    if *family != Value::Null && !equal(&declared, family) {
        reasons.push(text!(
            "host ",
            host.id,
            "'s CPU family ",
            host.cpu_family,
            " is not the header's ",
            str_of(family)
        ));
    }
    let outcome = host.members.get("outcome").unwrap_or(&Value::Null);
    let what = text!("host ", host.id, " outcome file");
    let digest = match evidence_problem(outcome, &what)? {
        Ok(_) => text_at(outcome, "sha256"),
        Err(problem) => {
            reasons.push(problem);
            None
        }
    };
    Ok((reasons, digest))
}

fn member_at<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(members) => members.get(key),
        _ => None,
    }
}

fn text_at<'a>(value: &'a Value, key: &str) -> Option<&'a Text> {
    match member_at(value, key) {
        Some(Value::String(text)) => Some(text),
        _ => None,
    }
}

fn admissions(entries: Vec<Entry<'_, '_>>) -> Object {
    let mut out = Object::new();
    for entry in entries {
        let admitted = entry.reasons.is_empty();
        let mut admission = Object::new();
        admission.insert("instance", Value::String(entry.host.instance.clone()));
        admission.insert("cpu_family", Value::String(entry.host.cpu_family.clone()));
        admission.insert("clock", Value::String(entry.host.clock.clone()));
        admission.insert(
            "reasons",
            Value::Array(entry.reasons.into_iter().map(Value::String).collect()),
        );
        admission.insert("admitted", Value::Bool(admitted));
        out.insert(entry.host.id.clone(), Value::Object(admission));
    }
    out
}

/// `registration` returns why the campaign's commit does not show that the records it names preceded
/// its runs, one reason for each kind whose blob is absent or whose SHA-256 differs from the
/// campaign's pin; an empty list means the commit holds all three. `held` returns the blob at a
/// commit and a repository path, `None` where the commit lacks the path. `registration` asks it for
/// `verification/measurement/<kind>.json` at `revision.commit`, for each kind in the order of
/// [`KINDS`], and compares the digests after the three reads. `held` keeps the bound on a blob's size,
/// and `registration` hashes each blob before its next read.
///
/// # Errors
///
/// `registration` returns a fault if the campaign's `revision` lacks a text `commit`, the fault a read
/// of `held` returns, and a fault if a kind's pin lacks an integer `version` or a text `sha256`. A
/// [`Kind::Refused`] refusal of `held` ends the call with one reason, which starts with the refusal's
/// sentence.
pub fn registration(
    campaign: &Value,
    mut held: impl FnMut(&Text, &Text) -> Result<Option<Vec<u8>>, Refusal>,
) -> Result<Vec<Text>, Refusal> {
    let Some(commit) = commit_of(campaign) else {
        return Err(Refusal::fault(Text::from(
            "the campaign's revision holds no text commit",
        )));
    };
    let mut digests = Vec::with_capacity(KINDS.len());
    for kind in KINDS {
        match held(commit, &text!(RECORDS_PATH, "/", kind, ".json")) {
            Ok(blob) => digests.push(blob.map(|data| hexdigest(&data))),
            Err(refusal) if refusal.kind() == Kind::Refused => {
                return Ok(vec![text!(
                    refusal.sentence(),
                    ", so nothing shows the records preceded the runs"
                )]);
            }
            Err(fault) => return Err(fault),
        }
    }
    let mut reasons = Vec::new();
    for (kind, found) in KINDS.into_iter().zip(digests) {
        let Some((version, sha256)) = pin_of(campaign, kind) else {
            return Err(Refusal::fault(text!(
                "the campaign's ",
                kind,
                " holds no integer version and text sha256"
            )));
        };
        if found.is_none_or(|found| *sha256 != found.as_str()) {
            reasons.push(text!(
                "commit ",
                commit,
                " does not hold ",
                kind,
                " version ",
                version,
                ", so nothing shows it preceded the runs"
            ));
        }
    }
    Ok(reasons)
}

fn commit_of(campaign: &Value) -> Option<&Text> {
    text_at(member_at(campaign, "revision")?, "commit")
}

fn pin_of<'a>(campaign: &'a Value, kind: &str) -> Option<(&'a Integer, &'a Text)> {
    let pin = member_at(campaign, kind)?;
    match (member_at(pin, "version"), text_at(pin, "sha256")) {
        (Some(Value::Integer(version)), Some(sha256)) => Some((version, sha256)),
        _ => None,
    }
}

#[cfg(test)]
#[path = "campaign_tests.rs"]
mod tests;
