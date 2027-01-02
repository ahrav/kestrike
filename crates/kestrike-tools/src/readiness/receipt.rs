//! The readiness receipt of an inputs file under a readiness record: [`judge`] checks the record
//! and the inputs, has the caller's judges re-derive each piece of evidence the inputs name, grades
//! every item, and returns the receipt. The digests of the judge and of the owning judges are
//! values the caller supplies through [`Caller`].

use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::{
    Committed, Confirm, DOMAINS, GAMEDAY, Judges, RESOLVED, check, check_inputs, class_cells,
    entry_place, grade_item, lift_contradictions, misplaced, read_index, register, valid_until,
    verdict,
};
use crate::gameday::PACKAGE;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::{Sources, canonical};
use crate::python;
use crate::text::{Text, text, try_text};
use crate::tools::gameday_judge;

/// The receipt's `envelope` member, `{"version": 1, "section": "readiness"}`.
pub static ENVELOPE: LazyLock<Value> = LazyLock::new(|| {
    let mut envelope = Object::new();
    envelope.insert("version", Value::Integer(Integer::from(1_u64)));
    envelope.insert("section", Value::String(Text::from("readiness")));
    Value::Object(envelope)
});

const AUTHORIZATION_NOTICE: &str =
    "a recommendation only: a named human authorizes each wave in a separate artifact";

/// [`judge`] refuses the receipt where the map `again` returns behind every grade differs from
/// `owning`. The receipt's `owning_judges_sha256` is the map of that second read with the rerun's
/// `image_sha256`, or null, set under [`gameday_judge::NAME`].
pub struct Caller<'a> {
    /// The receipt's `judge_sha256`.
    pub judge_sha256: &'a Text,
    /// Each owning judge's name with its digest.
    pub owning: &'a Object,
    /// [`judge`] calls `again` at most once, behind the grades and the packages' projection and
    /// ahead of the receipt's members; an error at an earlier step returns before that call.
    /// `again` returns each owning judge's name with its digest as read at the call. [`judge`]
    /// compares that map with `owning` as the members of decoded JSON compare: in any order of
    /// the names, with a `NaN` under one name in both maps the same.
    pub again: &'a mut dyn FnMut() -> Result<Object, Refusal>,
    /// The root of `sources` is the root of the context [`judge`] takes.
    pub sources: &'a mut Sources,
    /// The deferred gates with their reasons, passed to [`check`].
    pub deferred: &'a [(&'a str, &'a str)],
    /// Each game-day package with its owning judge, passed to [`check`]. [`judge`] takes each
    /// judge's name as given; the caller holds it to a key of `owning` or [`gameday_judge::NAME`].
    pub owners: &'a [(&'a str, &'a str)],
    /// Each game-day package with its confirming function, passed to [`grade_item`]. [`judge`]
    /// faults where a package here is absent from `owners`.
    pub confirms: &'a [(&'a str, Confirm)],
}

/// A projection that [`evidence_identity`] applies to evidence that reads as true and holds no
/// `missing`: an object without the key `missing`, a list without the element `"missing"`, or a
/// text without the substring `missing`. It returns what the receipt shows of that evidence.
pub type Shown<'a> = dyn Fn(&Value) -> Result<Value, Refusal> + 'a;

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

fn listed<'a>(inputs: &'a Object, key: &str) -> Result<&'a [Value], Refusal> {
    inputs.get(key).map_or(Ok(&[]), |value| list(value, key))
}

fn mapped<'a>(inputs: &'a Object, key: &str) -> Result<Vec<&'a (Text, Value)>, Refusal> {
    inputs.get(key).map_or(Ok(Vec::new()), |value| {
        Ok(object(value, key)?.iter().collect())
    })
}

/// Every call of a judge whose error is evidence goes through `called`, so [`Judges::forget`] runs
/// ahead of each call and the `read` of a failed call holds the digests of that call's reads alone.
/// The rehearsal judge's error is a refusal of [`supplied`], which calls [`Judges::forget`] itself.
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

/// `evidence_identity` gives null for evidence that Python reads as false, and `refused` and
/// `read` (an empty object where `read` is absent) for an object that holds `missing`. Other
/// evidence gives what `shown` projects of it, or the `identity` of an object (null where absent)
/// when `shown` is `None`.
///
/// # Errors
///
/// `evidence_identity` returns a fault for a number or a boolean that reads as true, for a list or
/// a text that holds `missing`, and for nonempty lists or text when `shown` is `None`.
/// `evidence_identity` propagates errors from `shown`.
pub fn evidence_identity(v: &Value, shown: Option<&Shown<'_>>) -> Result<Value, Refusal> {
    if !python::truthy(v) {
        return Ok(Value::Null);
    }
    let missing = Text::from("missing");
    match v {
        Value::Object(fields) => {
            if let Some(marker) = fields.get("missing") {
                let mut refused = Object::new();
                refused.insert("refused", marker.clone());
                let read = fields.get("read").cloned();
                refused.insert("read", read.unwrap_or_else(|| Value::Object(Object::new())));
                return Ok(Value::Object(refused));
            }
        }
        Value::Array(items) => {
            let missing = Value::String(missing);
            if items.iter().any(|item| python::same(item, &missing)) {
                return Err(fault(Text::from(
                    "the evidence is a list that holds missing",
                )));
            }
        }
        Value::String(v) => {
            if v.contains(&missing) {
                return Err(fault(Text::from(
                    "the evidence is a text that holds missing",
                )));
            }
        }
        _ => return Err(fault(Text::from("the evidence is a number or a boolean"))),
    }
    match shown {
        Some(shown) => shown(v),
        None => Ok(object(v, "the evidence")?
            .get("identity")
            .cloned()
            .unwrap_or(Value::Null)),
    }
}

/// `objectives_of` gives the `objectives` of the run record a judged game-day entry holds under
/// `record`, or an empty map where the record names none or names no object.
///
/// # Errors
///
/// A fault where `ev` is no object, or its `record` is present and no object.
pub fn objectives_of(ev: &Value) -> Result<Object, Refusal> {
    Ok(objectives(ev)?.cloned().unwrap_or_else(Object::new))
}

fn objectives(ev: &Value) -> Result<Option<&Object>, Refusal> {
    let ev = object(ev, "the game-day evidence")?;
    let Some(record) = ev.get("record") else {
        return Ok(None);
    };
    match object(record, "the game-day run record")?.get("objectives") {
        Some(Value::Object(objectives)) => Ok(Some(objectives)),
        _ => Ok(None),
    }
}

fn acceptance_shown(v: &Value) -> Result<Value, Refusal> {
    let v = object(v, "the evidence")?;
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

fn lane_shown(v: &Value) -> Result<Value, Refusal> {
    let v = object(v, "the evidence")?;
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

/// `same_map` compares the two reads as two dicts of decoded JSON compare. A name is a text, and
/// two names are equal when their code points match. A digest is any JSON value and compares by
/// [`python::same`], the equality of the members of two containers, under which a `NaN` in both
/// reads is the same. [`changed_names`] compares by [`python::equal`], which holds a digest that
/// is itself `NaN` unequal to every value.
fn same_map(owning: &Object, again: &Object) -> bool {
    owning.len() == again.len()
        && owning.iter().all(|(name, digest)| {
            again
                .get_text(name)
                .is_some_and(|read| python::same(digest, read))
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

/// `index_ids` returns the ids of `entries` and, beside them, the ids of the entries that record a
/// rehearsal: those whose `rehearsal` is not null.
fn index_ids(entries: &[Value]) -> Result<[BTreeSet<Text>; 2], Refusal> {
    let (mut ids, mut rehearsed) = (BTreeSet::new(), BTreeSet::new());
    for entry in entries {
        let id = word(subscript(entry, "id", "an index entry")?, "an entry's id")?;
        ids.insert(id.clone());
        if object(entry, "an index entry")?
            .get("rehearsal")
            .is_some_and(|held| *held != Value::Null)
        {
            rehearsed.insert(id.clone());
        }
    }
    Ok([ids, rehearsed])
}

/// The words by which a refusal of [`supplied`] names the record, ahead of the runbook's name.
const SUPPLIED: &str = "the rehearsal record supplied for runbook ";

/// Why [`judge`] gives no receipt.
#[derive(Debug, PartialEq, Eq)]
pub enum Unjudged {
    /// A rehearsal record that its judge could not read, as [`unread`] gives the refusal. It is no
    /// refusal of the runbook index or of the inputs check, so neither [`index_place`] nor
    /// [`inputs_place`] has a place for it, and a caller looks none up.
    Unread(Refusal),
    /// Every other refusal of [`judge`].
    Refused(Refusal),
}

impl From<Refusal> for Unjudged {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

/// `unread` is the refusal of a record the rehearsal judge cannot read, for the runbook `name`:
/// the words of [`SUPPLIED`], `name`, ` does not read: ` and the sentence of `refusal`, the judge's.
/// The judge's refusal can stand behind a reservation the allocator has just refused. So `unread`
/// returns [`Refusal::unfit`] as it came, ahead of any request; it reserves its sentence fallibly
/// and returns `refusal` as it came where the allocator refuses it; and a fault of a refused
/// reservation ([`Refusal::found_no_room`]) stays that fault under the new sentence. [`supplied`]
/// gives each of these as [`Unjudged::Unread`], which the command returns with no lookup of a
/// place.
pub(super) fn unread(name: &Text, refusal: Refusal) -> Refusal {
    if refusal.is_unfit() {
        return refusal;
    }
    match try_text!(SUPPLIED, name, " does not read: ", refusal.sentence()) {
        Err(_) => refusal,
        Ok(named) if refusal.found_no_room() => refusal.fault_saying(named),
        Ok(named) => Refusal::refused(named),
    }
}

/// `supplied` returns what the rehearsal judge reads of the record at `path`, which the inputs
/// supply for the entry `name` of `entries`, an entry that records a rehearsal.
///
/// # Errors
///
/// `supplied` refuses, naming `name`, a record the judge cannot read, with the judge's sentence, as
/// [`unread`] writes it, and a record whose `record_sha256` is not the one the entry's rehearsal
/// records, with both digests. It returns a fault where the judge's read met a reservation the
/// allocator refused, as [`unread`] states, where no entry of `entries` is named `name` and where
/// the entry's rehearsal or the judge's reading holds no `record_sha256`. The refusal of a record
/// the judge cannot read is [`Unjudged::Unread`], of either kind, and each other one
/// [`Unjudged::Refused`].
fn supplied(
    name: &Text,
    path: &Text,
    entries: &[Value],
    judges: &mut dyn Judges,
) -> Result<Value, Unjudged> {
    let record = || text!(SUPPLIED, name);
    judges.forget();
    let read = judges
        .rehearsal(path)
        .map_err(|refusal| Unjudged::Unread(unread(name, refusal)))?;
    let id = Value::String(name.clone());
    let named =
        |entry: &&Value| matches!(entry, Value::Object(entry) if entry.get("id") == Some(&id));
    let entry = entries.iter().find(named);
    let entry = entry.ok_or_else(|| fault(text!("no index entry names ", name.repr())))?;
    let rehearsal = subscript(entry, "rehearsal", "an index entry")?;
    let recorded = subscript(rehearsal, "record_sha256", "the rehearsal")?;
    let digest = subscript(&read, "record_sha256", "the supplied record")?;
    if !python::equal(digest, recorded) {
        return Err(Refusal::refused(text!(
            record(),
            " has the SHA-256 ",
            python::str_of(digest),
            ", and the entry's rehearsal records ",
            python::str_of(recorded)
        ))
        .into());
    }
    Ok(read)
}

/// `inputs_place` returns the path from [`misplaced`] when `refusal` matches the error from
/// [`check_inputs`] for `inputs` under `record` and the runbook index ids in `ctx`. It returns
/// `Some(path)` only when `record` is an object, the index yields ids, and [`misplaced`] supplies
/// a path for the matching refusal. Otherwise it returns `None`.
pub fn inputs_place(
    refusal: &Refusal,
    record: &Value,
    inputs: &Value,
    ctx: &Committed,
) -> Option<Text> {
    let Value::Object(record) = record else {
        return None;
    };
    let [ids, rehearsed] = index_ids(&index_entries(ctx).ok()?).ok()?;
    let own = check_inputs(inputs, record, &ctx.context, &ids, &rehearsed).err()?;
    let found = misplaced(inputs, record, &ctx.context, &ids, &rehearsed).ok()??;
    (own == *refusal).then(|| found.place().clone())
}

/// `index_place` returns the place [`entry_place`] gives `refusal` among the entries of the runbook
/// index that `ctx` holds for its pin, and `None` where the index does not read.
pub fn index_place(refusal: &Refusal, ctx: &Committed) -> Option<Text> {
    entry_place(&index_entries(ctx).ok()?, refusal)
}

fn lanes(inputs: &Object, revision: &Text, judges: &mut dyn Judges) -> Result<Vec<Value>, Refusal> {
    let mut judged = Vec::new();
    for lane in listed(inputs, "lanes")? {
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
        let mut entry = Object::new();
        entry.insert("job", job.clone());
        entry.insert("module", module.clone());
        entry.insert("lane", value);
        judged.push(Value::Object(entry));
    }
    Ok(judged)
}

fn gamedays(inputs: &Object, judges: &mut dyn Judges) -> Result<Object, Refusal> {
    let mut judged = Object::new();
    for entry in listed(inputs, "gamedays")? {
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

/// `judge` returns the readiness receipt of `inputs` under `record`. It runs [`check`] with
/// `caller.sources`, `caller.deferred` and `caller.owners`, reads the runbook index from the bytes
/// `ctx` holds for its pin, and runs [`check_inputs`] with the entries' ids and the ids of the
/// entries that record a rehearsal. It then calls the
/// judges in order: `lane` for each lane, `acceptance` and `hit_gate` where the inputs name a file,
/// `fis` for each profile, `gameday` for each game-day entry, then `rerun` where that entry's `id`
/// is [`PACKAGE`], and `rehearsal` for each runbook. The error of a judge other than the rehearsal
/// judge becomes that evidence's
/// `missing`, `refused: Refusal: ` or `refused: Fault: ` by the error's kind and then its
/// sentence, with `read`, the digests of that call's reads; `judge` refuses a rehearsal record
/// that its judge cannot read or whose digest is not the entry's, naming the entry. [`grade_item`] grades each record item
/// with the index's entries and `caller.confirms`. `judge` calls `caller.again` after grading all
/// items and projecting the packages, and before assembling the receipt.
///
/// The receipt's members, in order: `envelope` ([`ENVELOPE`]), `record_sha256`, `inputs_sha256`
/// and `judge_sha256` as the caller passes them, `owning_judges_sha256`, `pins`, `revision`, `date`
/// (the inputs' own), `evidence`, `items`, `domains`, `classes`, `gates`, `contradicted`,
/// `exceptions`, `exception_register_sha256`, `recommended_verdict`, `reasons`, `ready`,
/// `valid_until` and `authorization`. `gates` maps each gate of the report's `gates` to
/// `{owner, lifts_when, reasons}`: the two members the record holds for the gate, null for one it
/// lacks, and the reasons the report's `open` holds for it, or an empty list.
///
/// Precondition: `record`, `inputs` and the values of `ctx` nest within [`json::MAX_DEPTH`]
/// levels, the acceptance record within [`json::MAX_DEPTH`] less one, and each judge's result
/// within [`json::MAX_DEPTH`] less three, so a result that wraps a parsed file under one object
/// holds that file within [`json::MAX_DEPTH`] less four. `ev` holds the acceptance record one
/// level below its top and each judge's result up to three levels below, and the graders recurse
/// over `ev`. `caller.owning` and the map `caller.again` returns nest within
/// [`json::MAX_DEPTH`] less one: the receipt holds the second read's map, with
/// [`gameday_judge::NAME`] set in it, one level below its top, and the first read is the same as
/// the second wherever `judge` returns the receipt. `judge` compares the two maps on the heap.
///
/// # Errors
///
/// `judge` propagates the errors of the checks, the graders and `caller.again`, and records the
/// error of each judge other than the rehearsal judge as evidence. The refusal of a rehearsal
/// record that its judge cannot read is [`Unjudged::Unread`], and each other error is
/// [`Unjudged::Refused`]. It returns a fault where a package of `caller.confirms` is absent
/// from `caller.owners`; `caller.owners` may include packages without confirming functions.
/// `judge` returns a refusal where the two reads of the owning judges' digests differ as maps. The
/// refusal names, sorted, each name of `caller.owning` whose two digests are unequal by
/// [`python::equal`]; a digest that is itself `NaN` in both reads is unequal by that comparison,
/// so the refusal of another changed digest names it too. `judge` returns a fault for a game-day
/// judge's result that is no object, a second read that differs and lacks a name of
/// `caller.owning`, and an evidence value that its projection cannot read. [`check`]
/// refuses an index entry without `id` and a record item without a member the receipt reads.
pub fn judge(
    record: &Value,
    inputs: &Value,
    ctx: &Committed,
    judges: &mut dyn Judges,
    record_sha256: &Text,
    inputs_sha256: &Text,
    caller: &mut Caller<'_>,
) -> Result<Object, Unjudged> {
    for (package, _) in caller.confirms {
        if !caller.owners.iter().any(|(owned, _)| owned == package) {
            return Err(fault(text!(
                "the confirming function of ",
                Text::from(*package).repr(),
                " names a package of no owning judge"
            ))
            .into());
        }
    }
    let mut report = check(record, ctx, caller.sources, caller.deferred, caller.owners)?;
    let record = object(record, "the record")?;
    let entries = index_entries(ctx)?;
    let [ids, rehearsed] = index_ids(&entries)?;
    check_inputs(inputs, record, &ctx.context, &ids, &rehearsed)?;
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
    for (profile, files) in mapped(inputs, "fis")? {
        let value = called(judges, |judges| judges.fis(profile, files, revision));
        fis.insert(profile.clone(), value);
    }
    let gamedays = gamedays(inputs, judges)?;
    let packages = report
        .remove("gamedays")
        .ok_or_else(|| absent("gamedays", "the report"))?;
    let mut runbooks = Object::new();
    for (name, path) in mapped(inputs, "runbooks")? {
        let path = word(path, "a rehearsal record path")?;
        runbooks.insert(name.clone(), supplied(name, path, &entries, judges)?);
    }
    let runbook_status = report
        .remove("runbooks")
        .ok_or_else(|| absent("runbooks", "the report"))?;
    let open = object(member(&report, "open", "the report")?, "the report's open")?;
    let mut reviews = Object::new();
    for review in listed(inputs, "reviews")? {
        let item = word(subscript(review, "item", "a review")?, "a review's item")?;
        reviews.insert(item.clone(), review.clone());
    }
    let mut ev = Object::new();
    ev.insert("acceptance", acceptance);
    ev.insert("acceptance_record", ctx.context.acceptance.clone());
    ev.insert("lanes", Value::Array(lanes));
    ev.insert("hit_gate", hit_gate);
    ev.insert("fis", Value::Object(fis));
    ev.insert("gamedays", Value::Object(gamedays));
    ev.insert("packages", packages);
    ev.insert("runbooks", Value::Object(runbooks));
    ev.insert("runbook_status", runbook_status);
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
        open,
        entries: &entries,
        ev: &ev,
        revision,
    };
    Ok(receipt(&judged, record_sha256, inputs_sha256, caller)?)
}

struct Judged<'a> {
    record: &'a Object,
    inputs: &'a Object,
    ctx: &'a Committed,
    report: &'a Object,
    open: &'a Object,
    entries: &'a [Value],
    ev: &'a Object,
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

fn packages(record: &Object, ev: &Object) -> Result<Object, Refusal> {
    let record_items = list(member(record, "items", "the record")?, "the record's items")?;
    let gamedays = object(member(ev, "gamedays", "the evidence")?, "the game days")?;
    let mut packages = Object::new();
    for (id, v) in gamedays.iter() {
        let source = Value::String(text!(GAMEDAY, ":", id));
        let mut graded_by = std::collections::BTreeSet::new();
        for item in record_items {
            if python::equal(subscript(item, "source", "a record item")?, &source)
                && let Value::String(id) = subscript(item, "id", "a record item")?
            {
                graded_by.insert(id);
            }
        }
        let mut package = Object::new();
        package.insert("identity", evidence_identity(v, None)?);
        let mut refused = Vec::new();
        for (objective, _) in objectives(v)?.into_iter().flat_map(Object::iter) {
            if !graded_by.contains(&objective) {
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
    let exceptions = listed(inputs, "exceptions")?;
    let date = inputs.get("date").unwrap_or(&Value::Null);
    let today = match date {
        Value::Null => None,
        other => Some(word(other, "the date")?),
    };
    let exceptions = register(exceptions, record, &items, today)?;
    let (recommended, reasons) = verdict(record, &items, &exceptions)?;
    let stated = object(member(record, "gates", "the record")?, "the record's gates")?;
    let mut gates = Object::new();
    for name in list(
        member(judged.report, "gates", "the report")?,
        "the report's gates",
    )? {
        let name = word(name, "a gate's name")?;
        let held = |key: &str| match stated.get_text(name) {
            Some(Value::Object(gate)) => gate.get(key).cloned().unwrap_or(Value::Null),
            _ => Value::Null,
        };
        let reasons = judged.open.get_text(name).cloned();
        let mut gate = Object::new();
        gate.insert("owner", held("owner"));
        gate.insert("lifts_when", held("lifts_when"));
        gate.insert(
            "reasons",
            reasons.unwrap_or_else(|| Value::Array(Vec::new())),
        );
        gates.insert(name.clone(), Value::Object(gate));
    }
    let contradicted = lift_contradictions(record, &items, ev, revision)?;
    let packages = packages(record, ev)?;
    // An owning judge's changed digest takes precedence over errors from `image`, `evidence`,
    // `domains`, `class_cells` and `valid_until`.
    let owning = (caller.again)()?;
    if !same_map(caller.owning, &owning) {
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
    out.insert("evidence", Value::Object(evidence(ev, packages)?));
    let domains = domains(&items)?;
    let classes = class_cells(record, &items, ev, revision)?;
    let until = valid_until(&items, &exceptions)?;
    let exceptions = Value::Array(exceptions);
    let digest = canonical(&exceptions);
    let ready = recommended == "READY" && gates.is_empty() && contradicted.is_empty();
    out.insert("items", Value::Object(items));
    out.insert("domains", Value::Object(domains));
    out.insert("classes", Value::Object(classes));
    out.insert("gates", Value::Object(gates));
    out.insert("contradicted", Value::Object(contradicted));
    out.insert("exceptions", exceptions);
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
    out.insert(
        "authorization",
        Value::String(Text::from(AUTHORIZATION_NOTICE)),
    );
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

fn evidence(ev: &Object, packages: Object) -> Result<Object, Refusal> {
    let mut evidence = Object::new();
    let acceptance = member(ev, "acceptance", "the evidence")?;
    evidence.insert(
        "acceptance",
        evidence_identity(acceptance, Some(&acceptance_shown))?,
    );
    let mut lanes = Object::new();
    for lane in list(member(ev, "lanes", "the evidence")?, "the lanes")? {
        let job = subscript(lane, "job", "a judged lane")?;
        let module = subscript(lane, "module", "a judged lane")?;
        let pair = Value::Array(vec![job.clone(), module.clone()]);
        let judged = subscript(lane, "lane", "a judged lane")?;
        lanes.insert(
            json::line(&pair),
            evidence_identity(judged, Some(&lane_shown))?,
        );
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
            if same && !grade_resolved(subscript(item, "grade", "an item")?) {
                open.push(Value::String(id.clone()));
            }
        }
        domains.insert(domain, Value::Array(open));
    }
    Ok(domains)
}

fn grade_resolved(grade: &Value) -> bool {
    RESOLVED
        .iter()
        .any(|name| python::equal(grade, &Value::String(Text::from(*name))))
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
