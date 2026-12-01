//! [`check_inputs`] checks an acceptance inputs file against the record. [`judge`] passes each
//! lane, package, comparison and sizing input to the [`Judges`] its caller supplies, names each
//! piece of judged evidence by [`identities`] and builds the receipt with [`judge_class`] of each
//! class.
//!
//! The functions read decoded values alone: the caller reads and hashes the record and the inputs
//! file and supplies a digest that identifies the judge, and each judge reads the file at its path.
//! A judge's refusal becomes the evidence's `missing` reason. Other reads fail with a refusal of
//! kind [`Kind::Fault`](crate::hit_gate::Kind::Fault) when a required member is missing or has the
//! wrong kind.

use std::borrow::Cow;
use std::sync::LazyLock;

use super::record::{at, hashable, is, keys_are, mapping, word};
use super::{Context, Evidence, LaneEntry, check, combine, judge_class, lane_verdict, need};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::{COMMIT, RecordKind, canonical, text as nonempty};
use crate::python::{iterated, less, repr, same, truthy};
use crate::text::{Text, text};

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
/// in the receipt, and goes on to the next call. It reads an `Ok` value as the judged entry: an
/// entry with a truthy `missing` value reads as refused evidence, and a lane, package or comparison
/// entry that is no object, like a truthy sizing entry that is no object, ends [`judge`] with a
/// fault.
pub trait Judges {
    /// The credit of the lane of `job` and `module` whose evidence `evidence` names, at `revision`.
    fn lane(
        &mut self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal>;

    /// The package receipt of the campaign file `path`.
    fn package(&mut self, path: &Text) -> Result<Value, Refusal>;

    /// The comparison of the campaign file `path`: an object of its report `receipt`, the campaign's
    /// `revision` and its `patch`.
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
/// a path under each name, and `sizing` is the path of a sizing inputs file where one is named.
struct Checked<'v> {
    revision: &'v Text,
    lanes: Vec<Lane<'v>>,
    packages: Vec<(&'v Text, &'v Text)>,
    comparisons: Vec<(&'v Text, &'v Text)>,
    sizing: Option<&'v Text>,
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

/// `ordered` sorts `values` by insertion with [`less`], starting from input order, and faults
/// where two values it compares do not order.
fn ordered(mut values: Vec<Value>, what: &str) -> Result<Vec<Value>, Refusal> {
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

/// `packages` returns the non-`null` package values of `classes` in document order, keeping the
/// first occurrence under [`same`].
fn packages(classes: &Object) -> Result<Vec<Value>, Refusal> {
    let mut values: Vec<Value> = Vec::new();
    for (_, class) in classes.iter() {
        let value = match class {
            Value::Object(class) => class.get("package"),
            _ => None,
        }
        .ok_or_else(|| fault("a class's package"))?;
        hashable(value, "a class's package")?;
        if *value != Value::Null && !values.iter().any(|held| same(held, value)) {
            values.push(value.clone());
        }
    }
    Ok(values)
}

/// `framed` returns the name of each class of `classes` whose frame class is not `null`, in
/// document order.
fn framed(classes: &Object) -> Result<Vec<Value>, Refusal> {
    let mut names = Vec::new();
    for (name, class) in classes.iter() {
        let frame = match class {
            Value::Object(class) => class.get("frame"),
            _ => None,
        }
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
    allowed: &[Value],
) -> Option<Vec<(&'v Text, &'v Text)>> {
    let value = match inputs.get(key) {
        None => return Some(Vec::new()),
        Some(Value::Object(value)) => value,
        Some(_) => return None,
    };
    let mut held = Vec::new();
    for (name, path) in value.iter() {
        let among = allowed
            .iter()
            .any(|at| matches!(at, Value::String(at) if at == name));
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

/// `checked` returns the members of `inputs` that the rules of [`check_inputs`] read, refusing at
/// the first rule that fails. The sentence of the packages and comparisons rule lists the sorted
/// allowed names, and sorting the packages faults where two of them do not order, whether or not
/// the rule then passes.
fn checked<'v>(inputs: &'v Value, record: &Object) -> Result<Checked<'v>, Refusal> {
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
    let distinct = lanes.iter().enumerate().all(|(at, one)| {
        lanes[..at]
            .iter()
            .all(|other| (other.job, other.module) != (one.job, one.module))
    });
    ok(distinct, || Text::from("two lanes name one job and module"))?;
    let classes = match record.get("classes") {
        Some(Value::Object(classes)) => classes,
        _ => return Err(fault("the record's classes")),
    };
    let (allowed_packages, allowed_classes) = (packages(classes)?, framed(classes)?);
    let named_paths = |key: &str, allowed: Vec<Value>| {
        let allowed = ordered(allowed, "the allowed names")?;
        let found = paths(inputs, key, &allowed);
        let names = repr(&Value::Array(allowed));
        required(found, || text!(key, " name paths of ", names, " only"))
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
    })
}

/// # Errors
///
/// A refusal of kind [`Kind::Refused`](crate::hit_gate::Kind::Refused) under the subject
/// `inputs file` for the first rule of [`checked`] that fails, or a fault of [`checked`].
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
/// place and holds the last lane's identity.
///
/// # Errors
///
/// `identities` returns a fault when a lane, package or comparison entry is not an object, when a
/// package without a truthy `missing` lacks `campaign_sha256`, when a comparison without a truthy
/// `missing` lacks a `receipt` object containing `campaign_sha256`, or when a truthy sizing value
/// is not an object.
pub fn identities(evidence: &Evidence) -> Result<Object, Refusal> {
    let mut lanes = Object::new();
    for lane in &evidence.lanes {
        let module = lane.module.clone().map_or(Value::Null, Value::String);
        let lane_key = json::line(&Value::Array(vec![Value::String(lane.job.clone()), module]));
        let fields = entry(&lane.entry, "a lane entry")?;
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
fn judged(result: Result<Value, Refusal>) -> Value {
    match result {
        Ok(value) => value,
        Err(refusal) => {
            let kind = match refusal.kind() {
                Kind::Refused => "Refusal",
                Kind::Fault => "Fault",
            };
            let mut entry = Object::new();
            entry.insert(
                "missing",
                Value::String(text!("refused: ", kind, ": ", refusal.sentence())),
            );
            Value::Object(entry)
        }
    }
}

/// `evidence` calls the judges in order: `lane` for each lane, `package` for each package, then
/// `comparison` once for each distinct path at its first place among the comparisons, whose result
/// every class naming that path shares, and `sizing` where the inputs file names a sizing file.
fn evidence(checked: &Checked<'_>, judges: &mut dyn Judges) -> Evidence {
    let revision = checked.revision;
    let lanes = checked
        .lanes
        .iter()
        .map(|lane| LaneEntry {
            job: lane.job.clone(),
            module: lane.module.cloned(),
            entry: judged(judges.lane(lane.job, lane.module, lane.evidence, revision)),
        })
        .collect();
    let mut packages = Object::new();
    for &(name, path) in &checked.packages {
        packages.insert(name.clone(), judged(judges.package(path)));
    }
    let mut files: Vec<(&Text, Value)> = Vec::new();
    let mut comparisons = Object::new();
    for &(name, path) in &checked.comparisons {
        let place = match files.iter().position(|(judged, _)| *judged == path) {
            Some(place) => place,
            None => {
                files.push((path, judged(judges.comparison(path))));
                files.len() - 1
            }
        };
        comparisons.insert(name.clone(), files[place].1.clone());
    }
    let sizing = checked.sizing.map(|path| judged(judges.sizing(path)));
    Evidence {
        lanes,
        packages,
        comparisons,
        sizing,
    }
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

/// `closed` returns the reasons the reopen claim of `record` stays closed: for each requirement in
/// document order, `no <key> record` where it is `null`, and for each record a truthy requirement
/// lists whose [`lane_verdict`] is not `pass`, `<key> record <id> is uncredited: <reasons>`, with
/// `; ` between reasons.
fn closed(record: &Value, lanes: &[LaneEntry], catalog: &Object) -> Result<Vec<Value>, Refusal> {
    let reopen = at(record, "reopen", "the record")?;
    let requires = mapping(
        at(reopen, "requires", "the reopen claim")?,
        "the reopen requirements",
    )?;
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
/// `parent` and `records`, the frame's population manifest, the statistics' `familywise_alpha` and
/// `power`, the record's gates and unrun domains, its `assumptions`, `excluded` and `retention`,
/// its `reopen` claim with `verdict` and `reasons`, the evidence's [`identities`], [`judge_class`]
/// of each class in document order, `verdict`, which [`combine`] gives over the classes'
/// verdicts, and `accepted`, which holds where that verdict is `pass` and no gate stands. The three
/// digest members preserve the caller's values verbatim.
///
/// # Errors
///
/// The refusal or fault of [`check`], [`check_inputs`], [`lane_verdict`] in the reopen claim,
/// [`identities`] or [`judge_class`] propagates unchanged. `judge` returns a fault when a member the
/// receipt reads is absent or of another kind, or a reason the reopen claim joins is no text.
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
/// place of [`judge_class`].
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
    let evidence = evidence(&inputs, judges);
    let frame = ctx.records.get(RecordKind::Frame).document();
    let statistics = ctx.records.get(RecordKind::Statistics).document();
    let qualification = at(&ctx.document, "qualification", "the manifest")?;
    let preservation = at(qualification, "preservation", "the qualification")?;
    let preserved = matches!(
        at(preservation, "qualified", "the preservation")?,
        Value::Bool(true)
    );
    let closed = closed(record, &evidence.lanes, &ctx.catalog)?;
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
    out.insert("parent", copied(record, "parent")?);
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
    let mut reopen = mapping(at(record, "reopen", "the record")?, "the reopen claim")?.clone();
    let verdict = if closed.is_empty() { "open" } else { "closed" };
    reopen.insert("verdict", word(verdict));
    reopen.insert("reasons", Value::Array(closed));
    out.insert("reopen", Value::Object(reopen));
    out.insert("evidence", Value::Object(ids.clone()));
    let mut judged = Object::new();
    let listed = mapping(at(record, "classes", "the record")?, "the record's classes")?;
    for (name, class) in listed.iter() {
        let class = match class {
            Value::Object(class) => class,
            _ => return Err(fault("a class of the record")),
        };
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
        judged.insert(name.clone(), Value::Object(found));
    }
    let mut verdicts = Vec::new();
    for (_, found) in judged.iter() {
        verdicts.push(at(found, "verdict", "a class judgment")?.clone());
    }
    out.insert("classes", Value::Object(judged));
    let verdict = combine(&verdicts);
    out.insert("verdict", word(verdict));
    out.insert("accepted", Value::Bool(verdict == "pass" && !open_gates));
    Ok(out)
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
