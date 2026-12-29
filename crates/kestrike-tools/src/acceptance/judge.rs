//! [`check_inputs`] checks an acceptance inputs file against the record. [`judge`] passes each
//! lane, package, comparison and sizing input to the [`Judges`] its caller supplies, names each
//! piece of judged evidence by [`identities`] and builds the receipt with [`judge_class`] of each
//! class.
//!
//! The functions read decoded values alone: the caller reads and hashes the record and the inputs
//! file and supplies a digest that identifies the judge, and each judge reads what its path names,
//! an evidence directory for a lane and a file for a package, a comparison and a sizing input.
//! A judge's refusal becomes the evidence's `missing` reason. A rule of [`check_inputs`] or of the
//! record's check that fails gives a refusal of kind
//! [`Kind::Refused`](crate::hit_gate::Kind::Refused), and a read that meets a required member
//! missing or of the wrong kind gives one of kind [`Kind::Fault`](crate::hit_gate::Kind::Fault).

use std::borrow::Cow;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use super::record::{at, hashable, is, keys_are, mapping, word};
use super::{Context, Evidence, LaneEntry, check, combine, judge_class, lane_verdict, need};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::{COMMIT, RecordKind, canonical, text as nonempty};
use crate::python::{iterated, less, repr, same, truthy};
use crate::text::{Text, text, try_text};

/// The receipt's `envelope` member, `{"version": 1, "section": "acceptance"}`.
pub static ENVELOPE: LazyLock<Value> = LazyLock::new(|| {
    let mut envelope = Object::new();
    envelope.insert("version", Value::Integer(Integer::from(1_u64)));
    envelope.insert("section", word("acceptance"));
    Value::Object(envelope)
});

/// The keys an inputs file may hold, in code point order. `revision` is the one it must hold.
pub const INPUT_KEYS: [&str; 5] = ["comparisons", "lanes", "packages", "revision", "sizing"];

const INPUTS: &str = "inputs file";

/// The judges that derive each piece of evidence an inputs file names. [`judge`] writes a
/// method's `Err` of either kind as that evidence's `missing` reason, with the refusal's sentence
/// in the receipt, and goes on to the next call. The fault of [`Refusal::unfit`] is such a reason
/// only where the reason finds room, and ends [`judge`] where it does not. [`judge`] reads an `Ok` value
/// as the judged entry. A
/// lane, package or comparison entry that holds a `missing` member of any value reads as refused
/// evidence in each citation of it, with that value as the one reason; [`identities`] names the
/// entry by a truthy `missing` value and by its own members otherwise, and a `missing` value that
/// is no text ends [`judge`] with a fault where the reopen claim joins it as a reason. A lane,
/// package or comparison entry that is no object, `null` included, like a truthy sizing entry that
/// is no object, ends [`judge`] with a fault.
///
/// Each `Ok` value nests within [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels: [`judge`]
/// copies and digests it by recursion, once per level.
pub trait Judges {
    /// The credit of the lane of `job` and `module` whose evidence `evidence` names, at `revision`:
    /// an object whose `receipt_sha256`, `judge_sha256`, `obligations` and `refusals`
    /// [`lane_verdict`] reads, with `blocked` where the lane holds one. [`identities`] writes its
    /// `credited`, `refusals`, `blocked`, `receipt_sha256` and `judge_sha256`.
    fn lane(
        &mut self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal>;

    /// The package receipt of the campaign file `path`.
    fn package(&mut self, path: &Text) -> Result<Value, Refusal>;

    /// The comparison of the campaign file `path`: an object of three members. `receipt` is the
    /// campaign's report, `revision` the commit the campaign's own `revision` object names and
    /// `patch` that object's patch digest; `revision` and `patch` are scalars, each `null` where
    /// the campaign names none.
    fn comparison(&mut self, path: &Text) -> Result<Value, Refusal>;

    /// The sizing evaluation of the inputs file `path`.
    fn sizing(&mut self, path: &Text) -> Result<Value, Refusal>;
}

struct Lane<'v> {
    job: &'v Text,
    module: Option<&'v Text>,
    evidence: &'v Text,
}

/// The members of an inputs file that [`checked`] passed: `packages` and `comparisons` each hold
/// a path under each name, `sizing` is the path of a sizing inputs file where one is named, and
/// `classes` holds each class of the record under its name, in document order.
struct Checked<'v> {
    revision: &'v Text,
    lanes: Vec<Lane<'v>>,
    packages: Vec<(&'v Text, &'v Text)>,
    comparisons: Vec<(&'v Text, &'v Text)>,
    sizing: Option<&'v Text>,
    classes: Vec<(&'v Text, &'v Object)>,
}

fn ok(condition: bool, message: impl FnOnce() -> Text) -> Result<(), Refusal> {
    need(condition, message, INPUTS)
}

fn a_text(value: &Value) -> Option<&Text> {
    match value {
        Value::String(text) if nonempty(value) => Some(text),
        _ => None,
    }
}

fn string(value: &Value) -> Option<&Text> {
    match value {
        Value::String(text) => Some(text),
        _ => None,
    }
}

fn set_form(names: &[&str]) -> String {
    let written: Vec<String> = names.iter().map(|&name| Text::from(name).repr()).collect();
    format!("{{{}}}", written.join(", "))
}

fn fault(what: &str) -> Refusal {
    Refusal::fault(text!(
        "the acceptance judgment reads ",
        what,
        ", which is absent or of another kind"
    ))
}

/// `ordered` sorts `values` under [`less`] into the order an insertion sort from input order gives,
/// and faults where two values it compares do not order.
fn ordered(mut values: Vec<Value>, what: &str) -> Result<Vec<Value>, Refusal> {
    if values.iter().all(|value| string(value).is_some()) {
        // [`less`] orders two texts as [`Text`] does, so a stable sort of texts alone gives the
        // insertion sort's order.
        values.sort_by(|left, right| string(left).cmp(&string(right)));
        return Ok(values);
    }
    for next in 1..values.len() {
        let mut at = next;
        while at > 0 {
            match less(&values[at], &values[at - 1]) {
                Some(true) => values.swap(at, at - 1),
                Some(false) => break,
                None => {
                    return Err(Refusal::fault(text!(
                        "the inputs check sorts ",
                        what,
                        ", whose members do not order"
                    )));
                }
            }
            at -= 1;
        }
    }
    Ok(values)
}

/// `class_objects` returns each class of `classes` under its name, in document order, and faults
/// where a class is no object.
fn class_objects(classes: &Object) -> Result<Vec<(&Text, &Object)>, Refusal> {
    classes
        .iter()
        .map(|(name, class)| match class {
            Value::Object(class) => Ok((name, class)),
            _ => Err(fault("a class of the record")),
        })
        .collect()
}

/// `packages` returns the non-`null` package values of `classes` in document order, keeping the
/// first occurrence under [`same`].
fn packages(classes: &[(&Text, &Object)]) -> Result<Vec<Value>, Refusal> {
    let mut values: Vec<Value> = Vec::new();
    let mut texts = BTreeSet::new();
    for (_, class) in classes {
        let value = class
            .get("package")
            .ok_or_else(|| fault("a class's package"))?;
        hashable(value, "a class's package")?;
        // A text is the same only as an equal text, so `texts` tells texts apart and [`same`]
        // compares the other values.
        let first = match value {
            Value::Null => false,
            Value::String(name) => texts.insert(name),
            _ => !values.iter().any(|held| same(held, value)),
        };
        if first {
            values.push(value.clone());
        }
    }
    Ok(values)
}

/// `framed` returns the name of each class of `classes` whose frame class is not `null`, in
/// document order.
fn framed(classes: &[(&Text, &Object)]) -> Result<Vec<Value>, Refusal> {
    let mut names = Vec::new();
    for &(name, class) in classes {
        let frame = class
            .get("frame")
            .ok_or_else(|| fault("a class's frame class"))?;
        if *frame != Value::Null {
            names.push(Value::String(name.clone()));
        }
    }
    Ok(names)
}

/// `required` returns the value `found` holds, and the refusal of `message` where it holds none.
fn required<T>(found: Option<T>, message: impl FnOnce() -> Text) -> Result<T, Refusal> {
    ok(found.is_some(), message)?;
    found.ok_or_else(|| fault("a value that a passing rule holds"))
}

/// `paths` returns the name and path of each member of `inputs[key]`, an empty list where `key` is
/// absent, and `None` where `inputs[key]` is no object, names a key outside `allowed` or holds a
/// path that is no text of at least one code point.
fn paths<'v>(
    inputs: &'v Object,
    key: &str,
    allowed: &BTreeSet<&Text>,
) -> Option<Vec<(&'v Text, &'v Text)>> {
    let value = match inputs.get(key) {
        None => return Some(Vec::new()),
        Some(Value::Object(value)) => value,
        Some(_) => return None,
    };
    let mut held = Vec::new();
    for (name, path) in value.iter() {
        let among = allowed.contains(name);
        held.push((name, a_text(path).filter(|_| among)?));
    }
    Some(held)
}

fn lane(value: &Value) -> Option<Lane<'_>> {
    let Value::Object(lane) = value else {
        return None;
    };
    if !keys_are(lane, &["job", "module", "evidence"]) {
        return None;
    }
    let module = match lane.get("module")? {
        Value::Null => None,
        module => Some(a_text(module)?),
    };
    Some(Lane {
        job: a_text(lane.get("job")?)?,
        module,
        evidence: a_text(lane.get("evidence")?)?,
    })
}

/// `checked` returns the members of `inputs` and the classes of `record` that [`check_inputs`]
/// reads, refusing at the first rule that fails.
fn checked<'v>(inputs: &'v Value, record: &'v Object) -> Result<Checked<'v>, Refusal> {
    let inputs = match inputs {
        Value::Object(held)
            if held
                .iter()
                .all(|(key, _)| INPUT_KEYS.iter().any(|at| key == at))
                && held.get("revision").is_some() =>
        {
            Some(held)
        }
        _ => None,
    };
    let inputs = required(inputs, || text!("keys within ", set_form(&INPUT_KEYS)))?;
    let revision = match inputs.get("revision") {
        Some(Value::String(revision)) if COMMIT.fullmatch(revision) => Some(revision),
        _ => None,
    };
    let revision = required(revision, || Text::from("no 40-hex revision"))?;
    let lanes = match inputs.get("lanes") {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => items.iter().map(lane).collect(),
        Some(_) => None,
    };
    let lanes = required(lanes, || {
        Text::from("a lane is not {job, module, evidence}")
    })?;
    let mut seen = BTreeSet::new();
    let distinct = lanes
        .iter()
        .all(|lane| seen.insert((lane.job, lane.module)));
    ok(distinct, || Text::from("two lanes name one job and module"))?;
    let classes = match record.get("classes") {
        Some(Value::Object(classes)) => class_objects(classes)?,
        _ => return Err(fault("the record's classes")),
    };
    let (allowed_packages, allowed_classes) = (packages(&classes)?, framed(&classes)?);
    let named_paths = |key: &str, allowed: Vec<Value>| {
        let allowed = ordered(allowed, "the allowed names")?;
        let found = {
            let names: BTreeSet<&Text> = allowed.iter().filter_map(string).collect();
            paths(inputs, key, &names)
        };
        required(found, || {
            text!(
                key,
                " name paths of ",
                repr(&Value::Array(allowed)),
                " only"
            )
        })
    };
    let packages = named_paths("packages", allowed_packages)?;
    let comparisons = named_paths("comparisons", allowed_classes)?;
    let sizing = match inputs.get("sizing") {
        None | Some(Value::Null) => Some(None),
        Some(sizing) => a_text(sizing).map(Some),
    };
    let sizing = required(sizing, || Text::from("sizing names an inputs file"))?;
    Ok(Checked {
        revision,
        lanes,
        packages,
        comparisons,
        sizing,
        classes,
    })
}

/// `check_inputs` applies the rules of an inputs file in order and stops at the first that fails:
/// `inputs` is an object of keys among [`INPUT_KEYS`] that holds `revision`; the revision is 40
/// lowercase hex digits; `lanes`, where present, is an array of objects of exactly `job`, `module`
/// and `evidence`, the module `null` or a text of at least one code point and the others such
/// texts; the lanes name each job and module once; `packages`, where present, is an object that
/// holds a path under names among the non-`null` packages of the record's classes; `comparisons`,
/// where present, is an object that holds a path under names among the classes whose frame class
/// is not `null`; `sizing` is absent, `null` or a path. A path is a text of at least one code
/// point. Each `packages` or `comparisons` refusal lists its allowed names in sorted order.
///
/// # Errors
///
/// A refusal of kind [`Kind::Refused`](crate::hit_gate::Kind::Refused) under the subject
/// `inputs file` for the first rule that fails. After checking lane uniqueness, `check_inputs`
/// reads the record's classes. It orders the allowed package names before checking `packages` and
/// orders the allowed comparison names only after `packages` passes. It returns a fault of kind
/// [`Kind::Fault`](crate::hit_gate::Kind::Fault) where `classes` is absent or no object, a class is
/// no object or lacks `package` or `frame`, a package is an array or an object, or two allowed
/// names do not order. It reads every class as an object before any class's `package`, so a later
/// class that is no object faults ahead of an earlier package that is an array or an object.
pub fn check_inputs(inputs: &Value, record: &Object) -> Result<(), Refusal> {
    checked(inputs, record).map(|_| ())
}

fn entry<'v>(value: &'v Value, what: &str) -> Result<&'v Object, Refusal> {
    match value {
        Value::Object(entry) => Ok(entry),
        _ => Err(Refusal::fault(text!(
            "the identities read ",
            what,
            " as an object"
        ))),
    }
}

fn held<'v>(entry: &'v Object, key: &str, what: &str) -> Result<&'v Value, Refusal> {
    entry.get(key).ok_or_else(|| {
        Refusal::fault(text!(
            "the identities read ",
            key,
            " of ",
            what,
            ", which it lacks"
        ))
    })
}

fn missing(entry: &Object) -> Option<&Value> {
    entry.get("missing").filter(|missing| truthy(missing))
}

/// `identities` returns the receipt identity of each piece of judged evidence, or its truthy
/// `missing` reason, under `lanes`, `packages`, `comparisons` and `sizing`, in that order. A lane
/// stands under the JSON line of the array of its job and its module or `null`, and gives its
/// `credited`, `refusals`, `blocked`, `receipt_sha256` and `judge_sha256`, each `null` where absent;
/// a package gives its `campaign_sha256` and the [`canonical`] digest of its entry; a comparison
/// gives its receipt's `campaign_sha256` and the receipt's digest. `sizing` is `null` when the
/// evidence holds none, the sizing value itself when falsy, and otherwise its truthy `missing`
/// reason or its digest. Of two lanes with one job and module, the key keeps the first lane's
/// place and holds the last lane's identity. Two pairs of job and module that write one JSON line,
/// as a job spelled with two surrogate code points beside the same job as one scalar, share that
/// key at the first pair's place. The pair that first appears later supplies the identity from its
/// own last lane. `identities` copies five members of a lane entry, a `campaign_sha256` and each
/// truthy `missing` value, and digests a package entry, a comparison receipt and a sizing value
/// whole, each by recursion, once per level, so each entry nests within
/// [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels. The result holds a copied value one to three
/// levels below its top, so a copied value nested to that bound gives a result that
/// [`json::parse`] refuses.
///
/// # Errors
///
/// `identities` returns a fault when a package or comparison entry, or the last lane entry of a
/// job and module, is not an object, `null` included, when a
/// package without a truthy `missing` lacks `campaign_sha256`, when a comparison without a truthy
/// `missing` lacks a `receipt` object containing `campaign_sha256`, or when a truthy sizing value
/// is not an object.
pub fn identities(evidence: &Evidence) -> Result<Object, Refusal> {
    let mut standing = BTreeMap::new();
    for (place, lane) in evidence.lanes.iter().enumerate() {
        standing.insert((&lane.job, lane.module.as_ref()), place);
    }
    let mut lanes = Object::new();
    for lane in &evidence.lanes {
        // At the first lane of each job and module, the loop removes the pair from `standing` and
        // writes the identity of the pair's last lane; the entries of its earlier lanes stay unread.
        let Some(place) = standing.remove(&(&lane.job, lane.module.as_ref())) else {
            continue;
        };
        let module = lane.module.clone().map_or(Value::Null, Value::String);
        let lane_key = json::line(&Value::Array(vec![Value::String(lane.job.clone()), module]));
        let fields = entry(&evidence.lanes[place].entry, "a lane entry")?;
        let identity = match missing(fields) {
            Some(missing) => missing.clone(),
            None => {
                let mut identity = Object::new();
                for key in [
                    "credited",
                    "refusals",
                    "blocked",
                    "receipt_sha256",
                    "judge_sha256",
                ] {
                    identity.insert(key, fields.get(key).cloned().unwrap_or(Value::Null));
                }
                Value::Object(identity)
            }
        };
        lanes.insert(lane_key, identity);
    }
    let mut packages = Object::new();
    for (name, value) in evidence.packages.iter() {
        let package = entry(value, "a package entry")?;
        let identity = match missing(package) {
            Some(missing) => missing.clone(),
            None => digests(held(package, "campaign_sha256", "a package entry")?, value),
        };
        packages.insert(name.clone(), identity);
    }
    let mut comparisons = Object::new();
    for (name, value) in evidence.comparisons.iter() {
        let comparison = entry(value, "a comparison entry")?;
        let identity = match missing(comparison) {
            Some(missing) => missing.clone(),
            None => {
                let receipt = held(comparison, "receipt", "a comparison entry")?;
                let campaign = held(
                    entry(receipt, "a comparison receipt")?,
                    "campaign_sha256",
                    "a comparison receipt",
                )?;
                digests(campaign, receipt)
            }
        };
        comparisons.insert(name.clone(), identity);
    }
    let sizing = match &evidence.sizing {
        None => Value::Null,
        Some(sizing) if !truthy(sizing) => sizing.clone(),
        Some(sizing) => match missing(entry(sizing, "the sizing evaluation")?) {
            Some(missing) => missing.clone(),
            None => word(&canonical(sizing)),
        },
    };
    let mut out = Object::new();
    out.insert("lanes", Value::Object(lanes));
    out.insert("packages", Value::Object(packages));
    out.insert("comparisons", Value::Object(comparisons));
    out.insert("sizing", sizing);
    Ok(out)
}

fn digests(campaign: &Value, receipt: &Value) -> Value {
    let mut identity = Object::new();
    identity.insert("campaign_sha256", campaign.clone());
    identity.insert("receipt_sha256", word(&canonical(receipt)));
    Value::Object(identity)
}

/// `judged` writes a judge's refusal as the evidence `{"missing": ...}`, naming its kind.
///
/// # Errors
///
/// For [`Refusal::unfit`] the entry is built by requests that can fail, and one that finds no room
/// returns the marked fault in the entry's place.
fn judged(result: Result<Value, Refusal>) -> Result<Value, Refusal> {
    let refusal = match result {
        Ok(value) => return Ok(value),
        Err(refusal) => refusal,
    };
    let kind = match refusal.kind() {
        Kind::Refused => "Refusal",
        Kind::Fault => "Fault",
    };
    let mut entry = Object::new();
    if refusal.is_unfit() {
        let unfit = |_| Refusal::unfit();
        let key = try_text!("missing").map_err(unfit)?;
        let words = try_text!("refused: ", kind, ": ").map_err(unfit)?;
        entry.try_insert(key, Value::String(words))?;
    } else {
        entry.insert(
            "missing",
            Value::String(text!("refused: ", kind, ": ", refusal.sentence())),
        );
    }
    Ok(Value::Object(entry))
}

/// `evidence` calls the judges in order: `lane` for each lane, `package` for each package, then
/// `comparison` once for each distinct path at its first place among the comparisons, whose result
/// every class naming that path shares, and `sizing` where the inputs file names a sizing file.
///
/// # Errors
///
/// `evidence` returns [`Refusal::unfit`] where [`judged`] returns it, where the roster of the
/// lanes or the copy of a lane's job or module finds no room, and where the copy that a class
/// takes of a shared comparison finds no room.
fn evidence(checked: &Checked<'_>, judges: &mut dyn Judges) -> Result<Evidence, Refusal> {
    let unfit = |_| Refusal::unfit();
    let revision = checked.revision;
    let mut lanes = Vec::new();
    lanes
        .try_reserve_exact(checked.lanes.len())
        .map_err(unfit)?;
    for lane in &checked.lanes {
        lanes.push(LaneEntry {
            job: lane.job.try_clone().map_err(unfit)?,
            module: match lane.module {
                Some(module) => Some(module.try_clone().map_err(unfit)?),
                None => None,
            },
            entry: judged(judges.lane(lane.job, lane.module, lane.evidence, revision))?,
        });
    }
    let mut packages = Object::new();
    for &(name, path) in &checked.packages {
        packages.insert(name.clone(), judged(judges.package(path))?);
    }
    let mut files: BTreeMap<&Text, Value> = BTreeMap::new();
    let mut comparisons = Object::new();
    for &(name, path) in &checked.comparisons {
        let shared = match files.entry(path) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(free) => free.insert(judged(judges.comparison(path))?),
        };
        comparisons.insert(name.clone(), shared.try_clone()?);
    }
    let sizing = checked
        .sizing
        .map(|path| judged(judges.sizing(path)))
        .transpose()?;
    Ok(Evidence {
        lanes,
        packages,
        comparisons,
        sizing,
    })
}

fn required_id(id: &Value) -> Result<&Text, Refusal> {
    match id {
        Value::String(id) => Ok(id),
        _ => Err(Refusal::fault(Text::from(
            "the reopen claim reads a required record that is no text",
        ))),
    }
}

fn joined(reasons: &[Value]) -> Result<Text, Refusal> {
    let texts = reasons
        .iter()
        .map(|reason| match reason {
            Value::String(reason) => Ok(reason),
            _ => Err(Refusal::fault(Text::from(
                "the reopen claim joins a reason that is no text",
            ))),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Text::join("; ", texts))
}

/// `closed` returns the reasons the claim `reopen` stays closed: for each requirement in
/// document order, `no <key> record` where it is `null`, and for each record a truthy requirement
/// lists whose [`lane_verdict`] is not `pass`, `<key> record <id> is uncredited: <reasons>`, with
/// `; ` between reasons.
fn closed(reopen: &Object, lanes: &[LaneEntry], catalog: &Object) -> Result<Vec<Value>, Refusal> {
    let requires = match reopen.get("requires") {
        Some(Value::Object(requires)) => requires,
        _ => return Err(fault("the reopen requirements")),
    };
    let mut closed = Vec::new();
    for (key, ids) in requires.iter() {
        if *ids == Value::Null {
            closed.push(Value::String(text!("no ", key, " record")));
        }
        let listed = if truthy(ids) {
            iterated(ids).ok_or_else(|| {
                Refusal::fault(Text::from(
                    "the reopen claim iterates a requirement that is no text, array or object",
                ))
            })?
        } else {
            Cow::Borrowed(&[][..])
        };
        for id in listed.iter() {
            let id = required_id(id)?;
            let (verdict, why, _) = lane_verdict(id, lanes, catalog)?;
            if !is(&verdict, "pass") {
                let why = joined(&why)?;
                closed.push(Value::String(text!(
                    key,
                    " record ",
                    id,
                    " is uncredited: ",
                    why
                )));
            }
        }
    }
    Ok(closed)
}

/// `judge` returns the acceptance receipt of `inputs` under `record` and `ctx`, with `judges`
/// deriving each piece of evidence. It runs [`check`] of the record, then [`check_inputs`], then
/// calls the judges: `lane` for each lane in the inputs file's order, `package` for each package
/// in document order, `comparison` once for each distinct path at its first place among the
/// comparisons, and `sizing` where a sizing file is named. A judge's refusal becomes that
/// evidence's `missing` reason, `refused: Refusal: ` and its sentence, or `refused: Fault: ` and the
/// sentence for a fault.
///
/// The receipt holds, in order, `envelope`, the caller's `record_sha256`, `inputs_sha256` and
/// `judge_sha256`, the context's manifest, catalog and Quint digests, `revision`, the record's
/// `records`, the frame's population manifest, the statistics' `familywise_alpha` and
/// `power`, the record's gates and unrun domains, its `assumptions`, `excluded` and `retention`,
/// its `reopen` claim with `verdict` and `reasons`, the evidence's [`identities`], [`judge_class`]
/// of each class in document order, `verdict`, which [`combine`] gives over the classes'
/// verdicts, and `accepted`, which holds where that verdict is `pass` and no gate stands. The three
/// digest members preserve the caller's values verbatim. `judge` meets the condition of
/// [`judge_class`] that the record passes [`check`] against the same `ctx`, since its first step
/// runs that check. It takes the frame's records of `ctx` and each judge's report as given beyond
/// the members the receipt reads, so the caller answers for a context that
/// [`context`](fn@super::context) did not build and for each judge's digests.
///
/// The record, the context and each judge's `Ok` value nest within
/// [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels: `judge` copies and digests them by
/// recursion, once per level.
///
/// # Errors
///
/// The refusal or fault of [`check`], [`check_inputs`], [`lane_verdict`] in the reopen claim,
/// [`identities`] or [`judge_class`] propagates unchanged. `judge` returns a fault when a member the
/// receipt reads is absent or of another kind, or a reason the reopen claim joins is no text. It
/// returns [`Refusal::unfit`] where the `missing` reason of a judge's marked fault, or the copy a
/// class takes of a shared comparison, finds no room.
pub fn judge(
    record: &Value,
    inputs: &Value,
    ctx: &Context,
    judges: &mut dyn Judges,
    record_sha256: &Text,
    inputs_sha256: &Text,
    judge_sha256: &Text,
) -> Result<Object, Refusal> {
    receipt(
        record,
        inputs,
        ctx,
        judges,
        record_sha256,
        inputs_sha256,
        judge_sha256,
        check,
        judge_class,
    )
}

fn copied(record: &Value, key: &str) -> Result<Value, Refusal> {
    at(record, key, "the record").cloned()
}

/// `receipt` builds the receipt of [`judge`] with `check` in place of [`check`] and `classes` in
/// place of [`judge_class`]. A caller that passes another `check` takes on the condition of
/// [`judge_class`] that the record passes [`check`] against `ctx`.
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is one input of the receipt or one of the two rules a case replaces"
)]
fn receipt(
    record: &Value,
    inputs: &Value,
    ctx: &Context,
    judges: &mut dyn Judges,
    record_sha256: &Text,
    inputs_sha256: &Text,
    judge_sha256: &Text,
    check: impl FnOnce(&Value, &Context) -> Result<(Vec<Text>, Vec<Text>), Refusal>,
    mut classes: impl FnMut(
        &Text,
        &Object,
        &Object,
        &Context,
        &Evidence,
        &Object,
        &Text,
        bool,
    ) -> Result<Object, Refusal>,
) -> Result<Object, Refusal> {
    let (gates, unrun) = check(record, ctx)?;
    let record_object = match record {
        Value::Object(record_object) => record_object,
        _ => return Err(fault("the record")),
    };
    let inputs = checked(inputs, record_object)?;
    let evidence = evidence(&inputs, judges)?;
    let frame = ctx.records.get(RecordKind::Frame).document();
    let statistics = ctx.records.get(RecordKind::Statistics).document();
    let qualification = at(&ctx.document, "qualification", "the manifest")?;
    let preservation = at(qualification, "preservation", "the qualification")?;
    let preserved = matches!(
        at(preservation, "qualified", "the preservation")?,
        Value::Bool(true)
    );
    let reopen = mapping(at(record, "reopen", "the record")?, "the reopen claim")?;
    let closed = closed(reopen, &evidence.lanes, &ctx.catalog)?;
    let ids = identities(&evidence)?;
    let mut out = Object::new();
    out.insert("envelope", ENVELOPE.clone());
    for (key, digest) in [
        ("record_sha256", record_sha256),
        ("inputs_sha256", inputs_sha256),
        ("judge_sha256", judge_sha256),
    ] {
        out.insert(key, Value::String(digest.clone()));
    }
    out.insert("manifest_sha256", word(&ctx.manifest_sha256));
    out.insert("catalog_sha256", word(&ctx.catalog_sha256));
    out.insert("quint_sha256", word(&ctx.quint_sha256));
    out.insert("revision", Value::String(inputs.revision.clone()));
    out.insert("records", copied(record, "records")?);
    let population = at(frame, "population", "the frame")?;
    out.insert(
        "population",
        at(population, "manifest", "the population")?.clone(),
    );
    let mut held_statistics = Object::new();
    for key in ["familywise_alpha", "power"] {
        held_statistics.insert(key, at(statistics, key, "the statistics")?.clone());
    }
    out.insert("statistics", Value::Object(held_statistics));
    let open_gates = !gates.is_empty();
    for (key, lines) in [("gates", gates), ("unrun", unrun)] {
        out.insert(
            key,
            Value::Array(lines.into_iter().map(Value::String).collect()),
        );
    }
    for key in ["assumptions", "excluded", "retention"] {
        out.insert(key, copied(record, key)?);
    }
    let mut claim = reopen.clone();
    let verdict = if closed.is_empty() { "open" } else { "closed" };
    claim.insert("verdict", word(verdict));
    claim.insert("reasons", Value::Array(closed));
    out.insert("reopen", Value::Object(claim));
    let mut judgments = Object::new();
    for &(name, class) in &inputs.classes {
        let found = classes(
            name,
            class,
            record_object,
            ctx,
            &evidence,
            &ids,
            inputs.revision,
            preserved,
        )?;
        judgments.insert(name.clone(), Value::Object(found));
    }
    let mut verdicts = Vec::new();
    for (_, found) in judgments.iter() {
        verdicts.push(at(found, "verdict", "a class judgment")?.clone());
    }
    out.insert("evidence", Value::Object(ids));
    out.insert("classes", Value::Object(judgments));
    let verdict = combine(&verdicts);
    out.insert("verdict", word(verdict));
    out.insert("accepted", Value::Bool(verdict == "pass" && !open_gates));
    Ok(out)
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
