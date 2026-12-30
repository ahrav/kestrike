//! The module checks a campaign's shape, derives its id, admits its hosts and checks, at its
//! commit, its registration and the target the commit registers.
//!
//! [`admit_hosts`] reads the outcome file each host names, and [`registration`] and
//! [`unregistered`] read blobs through the caller's `held`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use super::patterns::COMMIT;
use super::records::evidence_problem;
use super::values::{ValueTest, digest, is_pin, is_ref, text, texts};
use super::vocabulary::{
    CAMPAIGN_KEYS, CLAIMED_IMPROVEMENT, CONTRASTS, HEADER, KINDS, MAX_CELLS, MAX_HOSTS, ORDERS,
    RECORDS_PATH, SETS,
};
use crate::hit_gate::parse::decoded;
use crate::hit_gate::{Kind, PHASES, Refusal, integer};
use crate::json::{self, Integer, Object, Value};
use crate::python::{equal, hexdigest, repr, str_of};
use crate::text::{Text, text};

static ONE: LazyLock<Integer> = LazyLock::new(|| Integer::from(1_u64));

/// The stratum part of a campaign id whose target's stratum is none of [`PHASES`], and the stratum
/// a commit registers for such a target.
const ALL: &str = "all";

/// Whether `stratum` names one posture, a phase of [`PHASES`].
/// [`improvement`](super::improvement) reads that posture's bounds for such a stratum and the bounds
/// of every posture of the class for any other. [`campaign_id`] takes such a stratum as it stands and
/// `all` in the place of any other.
pub(super) fn is_phase(stratum: &Text) -> bool {
    PHASES.iter().any(|phase| *stratum == *phase)
}

/// The three parts of the term that a cell key's words name: the class and the field as they
/// stand, and the stratum where it is one of [`PHASES`] or `all` where it is not. `all` is the text
/// of [`ALL`], which the caller holds for as long as it holds the parts.
fn projected<'t>([class, field, stratum]: [&'t Text; 3], all: &'t Text) -> [&'t Text; 3] {
    [class, field, if is_phase(stratum) { stratum } else { all }]
}

/// Returns `measure-` and the first 16 hexadecimal digits of the SHA-256 of the UTF-8 bytes of the
/// parts joined by `/`: the three `digests` in the order of [`KINDS`], `commit`, `patch`, the
/// commit and patch digest of `baseline` when it is `Some`, and three parts for `target` when it is
/// `Some`.
///
/// `target` holds the class, the field and the stratum of the cell key that a campaign's target
/// names, as the key spells them. The class and the field are parts as they stand. The third part
/// is the stratum where it is one of [`PHASES`] and `all` where it is not: every stratum that is no
/// phase selects the same postures in [`improvement`](super::improvement), so those strata name one
/// term and give one id.
///
/// The caller passes `digests`, a `commit`, a `patch` and a `baseline` that hold no `/`, as
/// [`check_shape`] admits them, and a class of [`CLASSES`](super::CLASSES), which holds no `/` and is
/// no commit; `campaign_id` tests none of this. The joined text then reads one way: five or seven
/// parts stand ahead of the class, the third target part ends the text, and the field stands between
/// the two, also where it holds a `/`. Two joined texts can still share an id, which keeps 16 digits
/// of the hash.
///
/// The id seeds the order of every block. A campaign that lists its blocks in the order one target
/// seeds holds blocks off the order another target seeds wherever the two orders differ. The listed
/// order is the driver's declaration, so blocks in the seeded order do not show that they ran in
/// that order. For a campaign whose id takes its target, the tree of the measured commit fixes at
/// most one term, as `unregistered` states: a campaign that names another term there draws a
/// reason, also where its whole blocks are relisted in the order that term's id seeds. The
/// registered term can be one the commit inherits and no choice made anew, and it dates neither
/// the commit nor the blocks. A second commit that registers the other term gives no such reason,
/// and the bound verdict of a campaign at that commit leaves H undecided without gate runs of its
/// own.
///
/// # Errors
///
/// Returns a fault if any part holds a lone surrogate, which UTF-8 cannot encode. The stratum is
/// tested as `target` gives it, also where `all` takes its place.
pub fn campaign_id(
    digests: [&Text; 3],
    commit: &Text,
    patch: &Text,
    baseline: Option<[&Text; 2]>,
    target: Option<[&Text; 3]>,
) -> Result<Text, Refusal> {
    let revisions = move || {
        digests
            .into_iter()
            .chain([commit, patch])
            .chain(baseline.into_iter().flatten())
    };
    let lone = revisions()
        .chain(target.into_iter().flatten())
        .find(|part| part.to_str().is_none());
    if let Some(part) = lone {
        return Err(Refusal::fault(text!(
            "the campaign id's part ",
            part.repr(),
            " holds a lone surrogate, which has no UTF-8 form"
        )));
    }
    let all = Text::from(ALL);
    let term = target.map(|words| projected(words, &all));
    let parts = revisions().chain(term.into_iter().flatten());
    let mut id = hexdigest(Text::join("/", parts).as_bytes());
    id.truncate(16);
    Ok(text!("measure-", id))
}

/// The shape of a revision and of a baseline: `commit` is forty lowercase hexadecimal digits, the
/// spelling of a full commit id, `patch_sha256` a digest, and the object has exactly those two keys.
/// The spelling is that of every SHA-1 object id: an annotated tag's, a tree's and an id of no
/// object are spelled the same, so the shape establishes the spelling alone. `report` holds each
/// admitted id to a commit's own id, through [`held_show`](super::held_show) at the revision and
/// [`own_commit`](super::own_commit) at the baseline, before it credits a record at the revision,
/// reads the campaign as `retained`, decides a ticket or names two equal arms one build.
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

/// `check_shape` tests the value of each key the campaign holds; every key is optional.
///
/// # Errors
///
/// `check_shape` returns a [`Kind::Refused`] refusal if `campaign` is no object or holds a key outside
/// [`CAMPAIGN_KEYS`]. Otherwise the refusal lists the keys whose values fail their tests, in ascending
/// order.
pub fn check_shape(campaign: &Value) -> Result<(), Refusal> {
    let unkeyed = || {
        Refusal::refused(text!(
            "the campaign is not an object of the keys ",
            listed(&CAMPAIGN_KEYS)
        ))
    };
    let Value::Object(members) = campaign else {
        return Err(unkeyed());
    };
    let known = |key: &Text| CAMPAIGN_KEYS.iter().any(|name| *key == *name);
    if !members.iter().all(|(key, _)| known(key)) {
        return Err(unkeyed());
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
        ", hosts with distinct ids and instances)"
    )))
}

fn listed(keys: &[&str]) -> String {
    repr(&Value::Array(
        keys.iter()
            .map(|&key| Value::String(Text::from(key)))
            .collect(),
    ))
}

/// `exact` reads `object`'s keys as a set, since an [`Object`] holds each key once.
fn exact(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
}

/// Whether `value` is a text that equals one of `names`.
pub(super) fn among(value: &Value, names: &[&str]) -> bool {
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
/// commit and a repository path, `None` where the commit lacks the path; the report's `held`
/// refuses a `revision.commit` that does not resolve to itself as a commit, ahead of any blob, so
/// a record is credited to a commit's own id alone. `registration` asks it for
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

/// `unregistered` returns why `commit` does not register the term that a campaign's target names,
/// or `None` where it registers that term. `named` holds the class, the field and the stratum of
/// the target's cell key as the key spells them, or `None` for a key that names no term, which no
/// record registers. `held` returns the blob at a commit and a repository path, `None` where the
/// commit lacks the path; `unregistered` asks it once, for [`CLAIMED_IMPROVEMENT`] at `commit`, and
/// `held` keeps the bound on the blob's size.
///
/// The record is one JSON object of exactly the members `class`, `field` and `stratum`, each a
/// [`text()`] taken as written, the stratum one of [`PHASES`] or `all`. `unregistered` decodes the
/// bytes with [`decoded`], one byte order mark dropped and then UTF-8, and reads the text with
/// [`json::try_parse_unique`], so an object that repeats a member, at any depth, is off that form.
/// Bytes that are no UTF-8, a syntax error and a repeated member each give the one reason of a
/// record off its form: the reader's error is dropped as it stands, with no sentence built from
/// it, and the sentence of a few dozen bytes that [`decoded`] words for bytes that are no UTF-8 is
/// dropped with it. The commit registers the campaign's term where the record's three words equal
/// the key's class, its field and the projection of its stratum that [`campaign_id`] hashes. The
/// record's own stratum is compared as it stands, and its class is held to no list. The reasons:
/// a commit that holds no record; a [`Kind::Refused`] refusal of `held`, whose sentence opens the
/// reason; bytes off the record's form; and a record of another term, which the reason names.
///
/// The record is a file of the commit's tree like any other: a commit holds the one its parent
/// held until a change replaces or removes it, so a registered term shows neither that it was
/// chosen anew for this commit nor when, and it dates no block. A commit registers at most one
/// term: none where it holds no record or one off the form. The check binds each campaign that
/// measures the commit and names a target under a policy pin above
/// [`LAST_TARGETLESS`](super::vocabulary::LAST_TARGETLESS), for which naming another term takes
/// another commit; no other campaign reads the record.
///
/// # Errors
///
/// `unregistered` returns the fault a read of `held` returns, and [`Refusal::unfit`] where the
/// reader of the record's text is refused a reservation that [`json::try_parse_unique`] lists
/// under its errors.
pub(super) fn unregistered(
    commit: &Text,
    named: Option<[&Text; 3]>,
    mut held: impl FnMut(&Text, &Text) -> Result<Option<Vec<u8>>, Refusal>,
) -> Result<Option<Text>, Refusal> {
    let path = Text::from(CLAIMED_IMPROVEMENT);
    let data = match held(commit, &path) {
        Ok(Some(data)) => data,
        Ok(None) => {
            return Ok(Some(text!(
                "commit ",
                commit,
                " holds no ",
                path,
                ", so it registers no target"
            )));
        }
        Err(refusal) if refusal.kind() == Kind::Refused => {
            return Ok(Some(text!(
                refusal.sentence(),
                ", so the registered target is unestablished"
            )));
        }
        Err(fault) => return Err(fault),
    };
    let record = match decoded(&data, &path) {
        Ok((_, text)) => json::try_parse_unique(text)?.ok(),
        Err(refusal) if refusal.kind() == Kind::Refused => None,
        Err(fault) => return Err(fault),
    };
    let members = match &record {
        Some(Value::Object(members)) if exact(members, &["class", "field", "stratum"]) => {
            Some(members)
        }
        _ => None,
    };
    let word = |name: &str| match members?.get(name).filter(|word| text(word)) {
        Some(Value::String(word)) => Some(word),
        _ => None,
    };
    let stratum = word("stratum").filter(|stratum| is_phase(stratum) || **stratum == ALL);
    let (Some(class), Some(field), Some(stratum)) = (word("class"), word("field"), stratum) else {
        return Ok(Some(text!(
            "commit ",
            commit,
            " holds a ",
            path,
            " that is not one object of a class, a field and a stratum, so it registers no target"
        )));
    };
    let all = Text::from(ALL);
    if named.map(|words| projected(words, &all)) == Some([class, field, stratum]) {
        return Ok(None);
    }
    Ok(Some(text!(
        "commit ",
        commit,
        " registers the target ",
        class,
        "/",
        field,
        "/",
        stratum,
        ", which the campaign does not name"
    )))
}

#[cfg(test)]
#[path = "campaign_tests.rs"]
mod tests;
