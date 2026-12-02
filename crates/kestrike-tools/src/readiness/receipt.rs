//! The readiness receipt of an inputs file under a readiness record: [`judge`] checks the record
//! and the inputs, has the caller's judges re-derive each piece of evidence the inputs name, grades
//! every item, and returns the receipt. The digests of the judge and of the owning judges are
//! values the caller supplies through [`Caller`].

use std::sync::LazyLock;

use super::{
    Committed, Confirm, DOMAINS, GAMEDAY, Judges, RESOLVED, check, check_inputs, class_cells,
    grade_item, lift_contradictions, read_index, register, valid_until, verdict,
};
use crate::gameday::PACKAGE;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::{Sources, canonical};
use crate::python;
use crate::text::{Text, text};
use crate::tools::gameday_judge;

/// The receipt's `envelope` member, `{"version": 1, "section": "readiness"}`.
pub static ENVELOPE: LazyLock<Value> = LazyLock::new(|| {
    let mut envelope = Object::new();
    envelope.insert("version", Value::Integer(Integer::from(1_u64)));
    envelope.insert("section", Value::String(Text::from("readiness")));
    Value::Object(envelope)
});

const AUTHORIZATION: &str =
    "a recommendation only: a named human authorizes each wave in a separate artifact";

/// [`judge`] refuses the receipt where the map `again` returns behind every grade differs from
/// `owning`, and the receipt carries the map of that second read.
pub struct Caller<'a> {
    pub judge_sha256: &'a Text,
    pub owning: &'a Object,
    pub again: &'a mut dyn FnMut() -> Result<Object, Refusal>,
    /// The root of `sources` is the root of the context [`judge`] takes.
    pub sources: &'a mut Sources,
    pub deferred: &'a [(&'a str, &'a str)],
    pub owners: &'a [(&'a str, &'a str)],
    pub confirms: &'a [(&'a str, Confirm)],
}

pub type Shown = dyn Fn(&Object) -> Result<Value, Refusal>;

fn fault(sentence: Text) -> Refusal {
    Refusal::fault(sentence)
}

fn absent(key: &str, holder: &str) -> Refusal {
    fault(text!(holder, " holds no member ", Text::from(key).repr()))
}

fn no_object(holder: &str) -> Refusal {
    fault(text!(holder, " is no object"))
}

fn object<'a>(value: &'a Value, holder: &str) -> Result<&'a Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(no_object(holder)),
    }
}

fn member<'a>(object: &'a Object, key: &str, holder: &str) -> Result<&'a Value, Refusal> {
    object.get(key).ok_or_else(|| absent(key, holder))
}

fn subscript<'a>(value: &'a Value, key: &str, holder: &str) -> Result<&'a Value, Refusal> {
    member(object(value, holder)?, key, holder)
}

fn word<'a>(value: &'a Value, holder: &str) -> Result<&'a Text, Refusal> {
    match value {
        Value::String(text) => Ok(text),
        _ => Err(fault(text!(holder, " is no text"))),
    }
}

fn list<'a>(value: &'a Value, holder: &str) -> Result<&'a [Value], Refusal> {
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(fault(text!(holder, " is no list"))),
    }
}

/// Every call of a judge goes through `called`, so [`Judges::forget`] runs ahead of each call and
/// the `read` of a failed call holds the digests of that call's reads alone.
fn called(
    judges: &mut dyn Judges,
    call: impl FnOnce(&mut dyn Judges) -> Result<Value, Refusal>,
) -> Value {
    judges.forget();
    match call(&mut *judges) {
        Ok(value) => value,
        Err(refusal) => {
            let kind = match refusal.kind() {
                Kind::Refused => "Refusal",
                Kind::Fault => "Fault",
            };
            let mut missing = Object::new();
            missing.insert(
                "missing",
                Value::String(text!("refused: ", kind, ": ", refusal.sentence())),
            );
            missing.insert("read", Value::Object(judges.seen().clone()));
            Value::Object(missing)
        }
    }
}

/// `evidence_identity` gives null for evidence that Python reads as false, `refused` and `read`
/// (an empty object where `read` is absent) for an object that holds `missing`, and otherwise what
/// `shown` projects of the object, or its `identity` (null where absent) when `shown` is `None`.
///
/// # Errors
///
/// A fault for evidence that reads as true and is no object.
pub fn evidence_identity(
    v: &Value,
    shown: Option<&Shown>,
) -> Result<Value, Refusal> {
    if !python::truthy(v) {
        return Ok(Value::Null);
    }
    let v = object(v, "the evidence")?;
    if let Some(missing) = v.get("missing") {
        let mut refused = Object::new();
        refused.insert("refused", missing.clone());
        let read = v.get("read").cloned();
        refused.insert("read", read.unwrap_or_else(|| Value::Object(Object::new())));
        return Ok(Value::Object(refused));
    }
    match shown {
        Some(shown) => shown(v),
        None => Ok(v.get("identity").cloned().unwrap_or(Value::Null)),
    }
}

/// `objectives_of` gives the `objectives` of the run record a judged game-day entry holds under
/// `record`, or an empty map where the record names none or names no object.
///
/// # Errors
///
/// A fault where `ev` is no object, or its `record` is present and no object.
pub fn objectives_of(ev: &Value) -> Result<Object, Refusal> {
    let ev = object(ev, "the game-day evidence")?;
    let Some(record) = ev.get("record") else {
        return Ok(Object::new());
    };
    match object(record, "the game-day run record")?.get("objectives") {
        Some(Value::Object(objectives)) => Ok(objectives.clone()),
        _ => Ok(Object::new()),
    }
}

fn acceptance_shown(v: &Object) -> Result<Value, Refusal> {
    let identity = member(v, "identity", "the acceptance evidence")?;
    let mut shown = object(identity, "the acceptance identity")?.clone();
    let receipt = object(
        member(v, "receipt", "the acceptance evidence")?,
        "its receipt",
    )?;
    let evidence = receipt.get("evidence").cloned().unwrap_or(Value::Null);
    shown.insert("evidence", evidence);
    Ok(Value::Object(shown))
}

fn lane_shown(v: &Object) -> Result<Value, Refusal> {
    let mut shown = Object::new();
    for key in ["receipt_sha256", "judge_sha256", "revision"] {
        shown.insert(key, v.get(key).cloned().unwrap_or(Value::Null));
    }
    Ok(Value::Object(shown))
}

fn path_or_value(
    inputs: &Object,
    key: &str,
    judges: &mut dyn Judges,
    call: fn(&mut dyn Judges, &Text) -> Result<Value, Refusal>,
) -> Result<Value, Refusal> {
    let value = inputs.get(key).unwrap_or(&Value::Null);
    if !python::truthy(value) {
        return Ok(value.clone());
    }
    let path = word(value, key)?;
    Ok(called(judges, |judges| call(judges, path)))
}

fn same_map(one: &Object, other: &Object) -> bool {
    one.len() == other.len()
        && one.iter().all(|(name, value)| {
            other
                .get_text(name)
                .is_some_and(|found| python::equal(value, found))
        })
}

fn changed_names(owning: &Object, again: &Object) -> Result<Vec<Text>, Refusal> {
    let mut names = Vec::new();
    for (name, digest) in owning.iter() {
        let read = again
            .get_text(name)
            .ok_or_else(|| fault(text!("the second read names no owning judge ", name.repr())))?;
        if !python::equal(digest, read) {
            names.push(name.clone());
        }
    }
    names.sort();
    Ok(names)
}

fn index_entries(ctx: &Committed) -> Result<Vec<Value>, Refusal> {
    let (_, data) = ctx
        .context
        .files
        .iter()
        .find(|(key, _)| *key == "runbooks_sha256")
        .ok_or_else(|| fault(Text::from("the context's files hold no runbooks_sha256")))?;
    Ok(read_index(data.as_deref())?.0)
}

fn index_ids(entries: &[Value]) -> Result<std::collections::BTreeSet<Text>, Refusal> {
    let mut ids = std::collections::BTreeSet::new();
    for entry in entries {
        ids.insert(word(subscript(entry, "id", "an index entry")?, "an entry's id")?.clone());
    }
    Ok(ids)
}

fn lanes(
    inputs: &Object,
    revision: &Text,
    judges: &mut dyn Judges,
) -> Result<Vec<(Value, Value, Value)>, Refusal> {
    let mut judged = Vec::new();
    for lane in list(
        inputs.get("lanes").unwrap_or(&Value::Array(Vec::new())),
        "lanes",
    )? {
        let job = subscript(lane, "job", "a lane")?;
        let module = subscript(lane, "module", "a lane")?;
        let evidence = word(subscript(lane, "evidence", "a lane")?, "a lane's evidence")?;
        let job_text = word(job, "a lane's job")?;
        let module_text = match module {
            Value::Null => None,
            other => Some(word(other, "a lane's module")?),
        };
        let value = called(judges, |judges| {
            judges.lane(job_text, module_text, evidence, revision)
        });
        judged.push((job.clone(), module.clone(), value));
    }
    Ok(judged)
}

fn gamedays(inputs: &Object, judges: &mut dyn Judges) -> Result<Object, Refusal> {
    let mut judged = Object::new();
    for entry in list(
        inputs.get("gamedays").unwrap_or(&Value::Array(Vec::new())),
        "gamedays",
    )? {
        let id = word(subscript(entry, "id", "a game-day entry")?, "a game-day id")?;
        let path = word(
            subscript(entry, "record", "a game-day entry")?,
            "a record path",
        )?;
        let result = called(judges, |judges| judges.gameday(path));
        let Value::Object(result) = result else {
            return Err(fault(text!(
                "the game-day judge's result for ",
                id,
                " is no object"
            )));
        };
        let mut value = Object::new();
        value.insert("input", entry.clone());
        for (key, member) in result.into_members() {
            value.insert(key, member);
        }
        if *id == PACKAGE {
            let evidence = match subscript(entry, "evidence", "a game-day entry")? {
                Value::Null => None,
                other => Some(word(other, "an evidence directory")?),
            };
            value.insert("rerun", called(judges, |judges| judges.rerun(evidence)));
        }
        judged.insert(id.clone(), Value::Object(value));
    }
    Ok(judged)
}

/// `judge` returns the readiness receipt of `inputs` under `record`. It runs [`check`] with the
/// caller's sources, deferred gates and owning judges, reads the runbook index from the bytes `ctx`
/// holds for its pin, and runs [`check_inputs`] with the entries' ids. It then calls the judges in
/// order: `lane` for each lane, `acceptance` and `hit_gate` where the inputs name a file, `fis` for
/// each profile, `gameday` for each game-day entry, then `rerun` where that entry's `id` is
/// [`PACKAGE`], and `rehearsal` for each runbook. A judge's error becomes that evidence's `missing`
/// with the digests of that call's reads. [`grade_item`] grades each record item with the index's
/// entries and `caller.confirms`. `judge` calls `caller.again` after grading all items and before
/// assembling the receipt, and copies the receipt's `date` from `inputs`.
///
/// # Errors
///
/// `judge` passes on the first refusal or fault in call order. It returns a refusal naming the
/// owning judges, sorted, whose digests the second read changed, and a fault for an index entry
/// without `id`, a record item without a member the receipt reads, a game-day judge's result that
/// is no object, a second read that lacks a name of `caller.owning`, and an evidence value that
/// its projection cannot read.
pub fn judge(
    record: &Value,
    inputs: &Value,
    ctx: &Committed,
    judges: &mut dyn Judges,
    record_sha256: &Text,
    inputs_sha256: &Text,
    caller: &mut Caller<'_>,
) -> Result<Object, Refusal> {
    let report = check(record, ctx, caller.sources, caller.deferred, caller.owners)?;
    let record = object(record, "the record")?;
    let entries = index_entries(ctx)?;
    check_inputs(inputs, record, &ctx.context, &index_ids(&entries)?)?;
    let inputs = object(inputs, "the inputs")?;
    let revision = word(member(inputs, "revision", "the inputs")?, "the revision")?;
    let lanes = lanes(inputs, revision, judges)?;
    let acceptance = path_or_value(inputs, "acceptance", judges, |judges, path| {
        judges.acceptance(path)
    })?;
    let hit_gate = path_or_value(inputs, "hit_gate", judges, |judges, path| {
        judges.hit_gate(path)
    })?;
    let mut fis = Object::new();
    let no_profiles = Value::Object(Object::new());
    for (profile, files) in object(inputs.get("fis").unwrap_or(&no_profiles), "fis")?.iter() {
        let value = called(judges, |judges| judges.fis(profile, files, revision));
        fis.insert(profile.clone(), value);
    }
    let gamedays = gamedays(inputs, judges)?;
    let packages = member(&report, "gamedays", "the report")?.clone();
    let mut runbooks = Object::new();
    let no_runbooks = Value::Object(Object::new());
    for (name, path) in object(inputs.get("runbooks").unwrap_or(&no_runbooks), "runbooks")?.iter() {
        let path = word(path, "a rehearsal record path")?;
        runbooks.insert(
            name.clone(),
            called(judges, |judges| judges.rehearsal(path)),
        );
    }
    let open = object(member(&report, "open", "the report")?, "the report's open")?;
    let mut reviews = Object::new();
    for review in list(
        inputs.get("reviews").unwrap_or(&Value::Array(Vec::new())),
        "reviews",
    )? {
        let item = word(subscript(review, "item", "a review")?, "a review's item")?;
        reviews.insert(item.clone(), review.clone());
    }
    let mut ev = Object::new();
    ev.insert("acceptance", acceptance);
    ev.insert("acceptance_record", ctx.context.acceptance.clone());
    ev.insert(
        "lanes",
        Value::Array(lanes.iter().map(lane_entry).collect()),
    );
    ev.insert("hit_gate", hit_gate);
    ev.insert("fis", Value::Object(fis));
    ev.insert("gamedays", Value::Object(gamedays));
    ev.insert("packages", packages);
    ev.insert("runbooks", Value::Object(runbooks));
    ev.insert(
        "runbook_status",
        member(&report, "runbooks", "the report")?.clone(),
    );
    let runbook_open = open.get("runbooks").cloned();
    ev.insert(
        "runbook_open",
        runbook_open.unwrap_or_else(|| Value::Array(Vec::new())),
    );
    ev.insert("reviews", Value::Object(reviews));
    let judged = Judged {
        record,
        inputs,
        ctx,
        report: &report,
        entries: &entries,
        ev: &ev,
        lanes: &lanes,
        revision,
    };
    receipt(&judged, record_sha256, inputs_sha256, caller)
}

fn lane_entry((job, module, lane): &(Value, Value, Value)) -> Value {
    let mut entry = Object::new();
    entry.insert("job", job.clone());
    entry.insert("module", module.clone());
    entry.insert("lane", lane.clone());
    Value::Object(entry)
}

struct Judged<'a> {
    record: &'a Object,
    inputs: &'a Object,
    ctx: &'a Committed,
    report: &'a Object,
    entries: &'a [Value],
    ev: &'a Object,
    lanes: &'a [(Value, Value, Value)],
    revision: &'a Text,
}

const ITEM_MEMBERS: [&str; 6] = ["kind", "domain", "class", "floor", "source", "max_age_days"];

fn items(judged: &Judged<'_>, confirms: &[(&str, Confirm)]) -> Result<Object, Refusal> {
    let mut items = Object::new();
    for item in list(
        member(judged.record, "items", "the record")?,
        "the record's items",
    )? {
        let fields = object(item, "a record item")?;
        let id = word(member(fields, "id", "a record item")?, "an item's id")?;
        let mut graded = grade_item(
            fields,
            judged.record,
            judged.ctx,
            judged.ev,
            judged.inputs,
            judged.entries,
            confirms,
        )?;
        for key in ITEM_MEMBERS {
            graded.insert(key, member(fields, key, "a record item")?.clone());
        }
        items.insert(id.clone(), Value::Object(graded));
    }
    Ok(items)
}

fn packages(judged: &Judged<'_>) -> Result<Object, Refusal> {
    let record_items = list(
        member(judged.record, "items", "the record")?,
        "the record's items",
    )?;
    let gamedays = object(
        member(judged.ev, "gamedays", "the evidence")?,
        "the game days",
    )?;
    let mut packages = Object::new();
    for (id, v) in gamedays.iter() {
        let source = Value::String(text!(GAMEDAY, ":", id));
        let mut graded_by = Vec::new();
        for item in record_items {
            if python::equal(subscript(item, "source", "a record item")?, &source) {
                graded_by.push(subscript(item, "id", "a record item")?);
            }
        }
        let mut package = Object::new();
        package.insert("identity", evidence_identity(v, None)?);
        let mut refused = Vec::new();
        for (objective, _) in objectives_of(v)?.iter() {
            let name = Value::String(objective.clone());
            if !graded_by.iter().any(|id| python::equal(id, &name)) {
                refused.push(Value::String(text!(
                    "objective ",
                    objective,
                    " names an item ",
                    id,
                    " does not grade: a package grades only its own items, of its mode's kind"
                )));
            }
        }
        package.insert("refused", Value::Array(refused));
        if let Some(rerun) = object(v, "a game-day entry")?.get("rerun") {
            package.insert("rerun", evidence_identity(rerun, None)?);
        }
        packages.insert(id.clone(), Value::Object(package));
    }
    Ok(packages)
}

fn receipt(
    judged: &Judged<'_>,
    record_sha256: &Text,
    inputs_sha256: &Text,
    caller: &mut Caller<'_>,
) -> Result<Object, Refusal> {
    let (record, inputs, ev, revision) = (judged.record, judged.inputs, judged.ev, judged.revision);
    let items = items(judged, caller.confirms)?;
    let no_exceptions = Value::Array(Vec::new());
    let exceptions = list(
        inputs.get("exceptions").unwrap_or(&no_exceptions),
        "exceptions",
    )?;
    let date = inputs.get("date").unwrap_or(&Value::Null);
    let today = match date {
        Value::Null => None,
        other => Some(word(other, "the date")?),
    };
    let exceptions = register(exceptions, record, &items, today)?;
    let (recommended, reasons) = verdict(record, &items, &exceptions)?;
    let open = object(
        member(judged.report, "open", "the report")?,
        "the report's open",
    )?;
    let mut gates = Object::new();
    for name in list(
        member(judged.report, "gates", "the report")?,
        "the report's gates",
    )? {
        let name = word(name, "a gate's name")?;
        let reasons = open.get_text(name).cloned();
        gates.insert(
            name.clone(),
            reasons.unwrap_or_else(|| Value::Array(Vec::new())),
        );
    }
    let contradicted = lift_contradictions(record, &items, ev, revision)?;
    let packages = packages(judged)?;
    let owning = (caller.again)()?;
    if !same_map(&owning, caller.owning) {
        let names = changed_names(caller.owning, &owning)?;
        let names = Value::Array(names.into_iter().map(Value::String).collect());
        return Err(Refusal::refused(text!(
            "owning judges ",
            python::repr(&names),
            " changed while the judge ran"
        )));
    }
    let mut owning_judges = owning;
    owning_judges.insert(gameday_judge::NAME, image(ev)?);
    let mut out = Object::new();
    out.insert("envelope", ENVELOPE.clone());
    out.insert("record_sha256", Value::String(record_sha256.clone()));
    out.insert("inputs_sha256", Value::String(inputs_sha256.clone()));
    out.insert("judge_sha256", Value::String(caller.judge_sha256.clone()));
    out.insert("owning_judges_sha256", Value::Object(owning_judges));
    out.insert("pins", member(record, "pins", "the record")?.clone());
    out.insert("revision", Value::String(revision.clone()));
    out.insert("date", date.clone());
    out.insert("evidence", Value::Object(evidence(judged, packages)?));
    let domains = domains(&items)?;
    let classes = class_cells(record, &items, ev, revision)?;
    let digest = canonical(&Value::Array(exceptions.clone()));
    let until = valid_until(&items, &exceptions)?;
    let ready = recommended == "READY" && gates.is_empty() && contradicted.is_empty();
    out.insert("items", Value::Object(items));
    out.insert("domains", Value::Object(domains));
    out.insert("classes", Value::Object(classes));
    out.insert("gates", Value::Object(gates));
    out.insert("contradicted", Value::Object(contradicted));
    out.insert("exceptions", Value::Array(exceptions));
    out.insert(
        "exception_register_sha256",
        Value::String(Text::from(digest)),
    );
    out.insert(
        "recommended_verdict",
        Value::String(Text::from(recommended)),
    );
    out.insert(
        "reasons",
        Value::Array(reasons.into_iter().map(Value::String).collect()),
    );
    out.insert("ready", Value::Bool(ready));
    out.insert("valid_until", until.map_or(Value::Null, Value::String));
    out.insert("authorization", Value::String(Text::from(AUTHORIZATION)));
    Ok(out)
}

fn image(ev: &Object) -> Result<Value, Refusal> {
    let gamedays = object(member(ev, "gamedays", "the evidence")?, "the game days")?;
    let Some(entry) = gamedays.get(PACKAGE) else {
        return Ok(Value::Null);
    };
    let Some(rerun) = object(entry, "a game-day entry")?.get("rerun") else {
        return Ok(Value::Null);
    };
    let image = object(rerun, "the rerun")?.get("image_sha256").cloned();
    Ok(image.unwrap_or(Value::Null))
}

fn evidence(judged: &Judged<'_>, packages: Object) -> Result<Object, Refusal> {
    let ev = judged.ev;
    let mut evidence = Object::new();
    let acceptance = member(ev, "acceptance", "the evidence")?;
    evidence.insert(
        "acceptance",
        evidence_identity(acceptance, Some(&acceptance_shown))?,
    );
    let mut lanes = Object::new();
    for (job, module, lane) in judged.lanes {
        let key = json::line(&Value::Array(vec![job.clone(), module.clone()]));
        lanes.insert(key, evidence_identity(lane, Some(&lane_shown))?);
    }
    evidence.insert("lanes", Value::Object(lanes));
    let hit_gate = member(ev, "hit_gate", "the evidence")?;
    evidence.insert("hit_gate", evidence_identity(hit_gate, None)?);
    let mut fis = Object::new();
    for (profile, v) in object(member(ev, "fis", "the evidence")?, "the fis evidence")?.iter() {
        fis.insert(profile.clone(), evidence_identity(v, None)?);
    }
    evidence.insert("fis", Value::Object(fis));
    evidence.insert("gamedays", Value::Object(packages));
    Ok(evidence)
}

fn domains(items: &Object) -> Result<Object, Refusal> {
    let mut domains = Object::new();
    for domain in DOMAINS {
        let name = Value::String(Text::from(domain));
        let mut open = Vec::new();
        for (id, item) in items.iter() {
            let same = python::equal(subscript(item, "domain", "an item")?, &name);
            if same && !resolved(subscript(item, "grade", "an item")?) {
                open.push(Value::String(id.clone()));
            }
        }
        domains.insert(domain, Value::Array(open));
    }
    Ok(domains)
}

fn resolved(grade: &Value) -> bool {
    RESOLVED
        .iter()
        .any(|name| python::equal(grade, &Value::String(Text::from(*name))))
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
