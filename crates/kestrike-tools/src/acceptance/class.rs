//! This module judges one failure class of the acceptance record from judged evidence.
//! [`judge_class`] gives, for each of the five [`COLUMNS`], each evidence kind's verdict with its
//! citations, the column's structural verdict and its quantitative members, then the class's budget
//! row, sizing scenarios and verdict. [`member_row`] gives one quantitative member's row, and
//! [`quantitative_gaps`] the open owner inputs that keep every quantitative column from passing.
//!
//! The functions read only decoded values. A missing member or a value of the wrong kind gives a
//! refusal of kind [`Kind::Fault`](crate::hit_gate::Kind::Fault), and a called reader's refusal
//! passes through. A quantitative member, the package a package citation reads and the frame class
//! a comparison citation reads must each be a text, or the read faults. A `null` frame class gives
//! each member row `unscored`, and a frame class that is not truthy gives a `null` budget row; a
//! member row faults on any other frame class that is no text, and the budget row on a truthy one.

use super::record::{is, word};
use super::{
    COLUMNS, Context, LaneEntry, combine, comparison_read, demoted, lane_verdict, package_verdict,
};
use crate::hit_gate::{Refusal, worst};
use crate::json::{Object, Value};
use crate::measurement_frame::{
    F, H, RETAINED, RecordKind, WARM_ONLY, canonical, frame_gaps, inputs,
};
use crate::python::{equal, iterated, str_of, truthy};
use crate::text::{Text, text};
use std::borrow::Cow;

/// A row of any `RETAINS` member adds the preservation handoff once to its column's quantitative
/// reasons where the manifest's preservation is unqualified and the class is warm.
pub const RETAINS: [&str; 2] = [RETAINED, "origin_demand"];

/// The judged evidence of one acceptance run. `packages` holds each package entry under its
/// package's name and `comparisons` each comparison entry under its class's name; a `null` member
/// stands for no entry. `sizing` is `None` where the run names no sizing inputs. A `sizing` that is
/// `None` or not truthy, or an object without `scenarios`, gives each class an empty `sizing` list.
/// A truthy non-object `sizing` or a present non-object `scenarios` value faults, and a class
/// whose frame class is `null` gets an empty list once both read as objects.
#[derive(Clone, Debug, PartialEq)]
pub struct Evidence {
    pub lanes: Vec<LaneEntry>,
    pub packages: Object,
    pub comparisons: Object,
    pub sizing: Option<Value>,
}

fn absent(what: &str, key: &Text) -> Refusal {
    Refusal::fault(text!(
        "the class judgment reads member ",
        key.repr(),
        " of ",
        what,
        ", which is no object or holds no such member"
    ))
}

fn lookup<'v>(value: &'v Value, key: &Text, what: &str) -> Result<&'v Value, Refusal> {
    match value {
        Value::Object(object) => object.get_text(key).ok_or_else(|| absent(what, key)),
        _ => Err(absent(what, key)),
    }
}

fn judgment_at<'v>(value: &'v Value, key: &str, what: &str) -> Result<&'v Value, Refusal> {
    match value {
        Value::Object(object) => field(object, key, what),
        _ => Err(absent(what, &Text::from(key))),
    }
}

fn field<'v>(object: &'v Object, key: &str, what: &str) -> Result<&'v Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| absent(what, &Text::from(key)))
}

fn judgment_object<'v>(value: &'v Value, what: &str) -> Result<&'v Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(Refusal::fault(text!(
            "the class judgment reads ",
            what,
            " as an object"
        ))),
    }
}

/// `keyed` returns the member of `holder` under a text `key` and `None` for any other hashable key,
/// since every key of `holder` is a text. An array or an object key cannot be hashed and faults.
fn keyed<'v>(holder: &'v Object, key: &Value, what: &str) -> Result<Option<&'v Value>, Refusal> {
    match key {
        Value::String(key) => Ok(holder.get_text(key)),
        Value::Array(_) | Value::Object(_) => Err(Refusal::fault(text!(
            "the class judgment looks up an array or an object among the keys of ",
            what
        ))),
        _ => Ok(None),
    }
}

/// `key_text` returns a text unchanged. Its fault names an array or an object by its kind alone, so
/// building the fault reads none of the value's members, and writes any other scalar with
/// [`str_of`].
fn key_text<'v>(value: &'v Value, what: &str) -> Result<&'v Text, Refusal> {
    let written = match value {
        Value::String(text) => return Ok(text),
        Value::Array(_) => Text::from("an array"),
        Value::Object(_) => Text::from("an object"),
        scalar => str_of(scalar),
    };
    Err(Refusal::fault(text!(
        "the class judgment reads ",
        what,
        " as a text: ",
        written
    )))
}

/// `quantitative_gaps` returns the reasons no quantitative column can pass under `ctx`'s records, in
/// order: a policy whose `class_list` is `null`, the frame's gaps that [`frame_gaps`] gives, then
/// `familywise_alpha` and `power` where their `status` is other than `accepted`.
pub fn quantitative_gaps(ctx: &Context) -> Result<Vec<Text>, Refusal> {
    let document = |kind| ctx.records.get(kind).document();
    let (frame, statistics) = (
        document(RecordKind::Frame),
        document(RecordKind::Statistics),
    );
    let mut gaps = Vec::new();
    if *judgment_at(document(RecordKind::Policy), "class_list", "the policy")? == Value::Null {
        gaps.push(Text::from(
            "the policy names no readiness-review class list, so no class is accepted for scoring",
        ));
    }
    gaps.extend(frame_gaps(frame)?);
    for key in ["familywise_alpha", "power"] {
        let held = judgment_at(statistics, key, "the statistics")?;
        if !is(judgment_at(held, "status", key)?, "accepted") {
            let value = str_of(judgment_at(held, "value", key)?);
            gaps.push(text!(key, " ", value, " is provisional"));
        }
    }
    Ok(gaps)
}

/// `member_row` returns the row of the quantitative `member` for `class`. Where the class's frame
/// class is `null` the row reads `unscored`. Otherwise it holds the member's budget, under
/// `budget_ms` for [`F`] and `budget` for any other member, and the verdict and reasons that
/// [`comparison_read`] reads for the member's outcome in `entry`; its extra reasons are one for a
/// `null` budget of a member other than [`H`], then those of [`inputs`]. The row of [`H`] adds its
/// source, ceilings, boundary, qualification digest and hit-gate identity, and that of [`F`] its
/// boundary and percentile.
///
/// In the row of [`H`] the hit-gate identity is `null` where `entry` is absent or `null`. Any other
/// `entry` has passed [`comparison_read`] as an object, and the identity is its `receipt` where that
/// is not truthy, then the receipt's `hit_gate` where that is not truthy, each `null` where absent
/// and else kept as given, such as `false`, `0` or an empty object. A truthy gate holds `verdict`,
/// or the row faults, and the identity is an object of that `verdict` and the gate's
/// `receipt_sha256`, `null` where absent.
pub fn member_row(
    member: &Text,
    class: &Object,
    entry: Option<&Value>,
    policy: &Value,
    frame: &Value,
    revision: &Text,
) -> Result<Object, Refusal> {
    let budget_key = if *member == F { "budget_ms" } else { "budget" };
    let mut row = Object::new();
    let frame_class = match field(class, "frame", "the class")? {
        Value::Null => {
            row.insert(budget_key, Value::Null);
            row.insert("verdict", word("unscored"));
            let reason = word("no frame stratum or policy budget row for this class");
            row.insert("reasons", Value::Array(vec![reason]));
            return Ok(row);
        }
        held => key_text(held, "the class's frame class")?,
    };
    let budget = if *member == F {
        judgment_at(
            judgment_at(policy, "f", "the policy")?,
            "budget_ms",
            "the policy's f",
        )?
    } else {
        let budgets = judgment_at(policy, "budgets", "the policy")?;
        let budgets = lookup(budgets, frame_class, "the policy's budgets")?;
        lookup(budgets, member, "the class's budget row")?
    };
    let mut extra = Vec::new();
    if *budget == Value::Null && *member != H {
        extra.push(text!(member, " declares no accepted budget"));
    }
    extra.extend(inputs(member, policy)?);
    let (verdict, reasons) = comparison_read(entry, revision, frame_class, member, false, &extra)?;
    row.insert(budget_key, budget.clone());
    row.insert("verdict", verdict);
    row.insert("reasons", Value::Array(reasons));
    if *member == H {
        let h = judgment_at(policy, "h", "the policy")?;
        let mut ceilings = Object::new();
        for key in ["nominal", "large_object"] {
            ceilings.insert(key, judgment_at(h, key, "the policy's h")?.clone());
        }
        row.insert("source", word("#137"));
        row.insert("ceilings", Value::Object(ceilings));
        row.insert(
            "boundary",
            judgment_at(h, "boundary", "the policy's h")?.clone(),
        );
        let gate = judgment_at(frame, "hit_gate", "the frame")?;
        let digest = judgment_at(gate, "qualification_sha256", "the frame's hit_gate")?;
        row.insert("qualification_sha256", digest.clone());
        row.insert("hit_gate", hit_gate(entry)?);
    } else if *member == F {
        let f = judgment_at(policy, "f", "the policy")?;
        for key in ["boundary", "percentile"] {
            row.insert(key, judgment_at(f, key, "the policy's f")?.clone());
        }
    }
    Ok(row)
}

/// `hit_gate` returns `null` where `entry` is absent or not truthy. Otherwise it returns the
/// entry's `receipt` where that is not truthy, then the receipt's `hit_gate` where that is not
/// truthy, each `null` where absent, and else an object of the hit gate's `verdict` and its
/// `receipt_sha256`, `null` where absent. A truthy entry, receipt or hit gate that is no object
/// faults.
fn hit_gate(entry: Option<&Value>) -> Result<Value, Refusal> {
    let Some(entry) = entry.filter(|entry| truthy(entry)) else {
        return Ok(Value::Null);
    };
    let receipt = judgment_object(entry, "the comparison entry")?
        .get("receipt")
        .unwrap_or(&Value::Null);
    if !truthy(receipt) {
        return Ok(receipt.clone());
    }
    let gate = judgment_object(receipt, "the comparison receipt")?
        .get("hit_gate")
        .unwrap_or(&Value::Null);
    if !truthy(gate) {
        return Ok(gate.clone());
    }
    let mut identity = Object::new();
    identity.insert(
        "verdict",
        judgment_at(gate, "verdict", "the receipt's hit_gate")?.clone(),
    );
    let digest = judgment_object(gate, "the receipt's hit_gate")?.get("receipt_sha256");
    identity.insert("receipt_sha256", digest.cloned().unwrap_or(Value::Null));
    Ok(Value::Object(identity))
}

struct Judging<'e> {
    name: &'e Text,
    class: &'e Object,
    record: &'e Object,
    catalog: &'e Object,
    lanes: &'e [LaneEntry],
    revision: &'e Text,
    package: Option<&'e Value>,
    package_identity: Option<&'e Value>,
    comparison: Option<&'e Value>,
    comparison_identity: Option<&'e Value>,
}

fn identity(found: Option<&Value>) -> Option<&Value> {
    found.filter(|found| matches!(found, Value::Object(_)))
}

fn judged(verdict: &str, key: &str, value: Value) -> Value {
    let mut judged = Object::new();
    judged.insert("verdict", word(verdict));
    judged.insert(key, value);
    Value::Object(judged)
}

/// `citation` reads one citation `source:item` of the class `name` by its source's judge:
/// [`lane_verdict`] for `obligation`, [`package_verdict`] over the class's package entry for
/// `package` and [`comparison_read`] of the hardware row over the class's comparison entry for
/// `comparison`. A judge that is none of the three faults.
fn citation(cite: &Value, judging: &Judging) -> Result<Value, Refusal> {
    let (class, revision) = (judging.class, judging.revision);
    let (source, item) = key_text(cite, "a citation")?.partition(b':');
    let sources = field(judging.record, "sources", "the record")?;
    let cited = lookup(sources, &source, "the record's sources")?;
    let judge = judgment_at(cited, "judge", "the cited source")?;
    let (verdict, reasons, identity) = if is(judge, "obligation") {
        lane_verdict(&item, judging.lanes, judging.catalog)?
    } else if is(judge, "package") {
        let package = key_text(field(class, "package", "the class")?, "the class's package")?;
        let (verdict, reasons) =
            package_verdict(judging.package, &item, revision, package, judging.name)?;
        (
            verdict,
            reasons,
            judging.package_identity.cloned().unwrap_or(Value::Null),
        )
    } else if is(judge, "comparison") {
        let frame = key_text(
            field(class, "frame", "the class")?,
            "the class's frame class",
        )?;
        let (verdict, reasons) =
            comparison_read(judging.comparison, revision, frame, &item, true, &[])?;
        (
            verdict,
            reasons,
            judging.comparison_identity.cloned().unwrap_or(Value::Null),
        )
    } else {
        return Err(Refusal::fault(text!(
            "the source ",
            source,
            " names a judge that is none of obligation, package and comparison"
        )));
    };
    let mut out = Object::new();
    out.insert("source", Value::String(source));
    out.insert(
        "issue",
        judgment_at(cited, "issue", "the cited source")?.clone(),
    );
    out.insert("item", Value::String(item));
    out.insert("verdict", verdict);
    out.insert("reasons", Value::Array(reasons));
    out.insert("identity", identity);
    Ok(Value::Object(out))
}

fn verdict_of(judged: &Value) -> &Value {
    match judged {
        Value::Object(judged) => judged
            .get("verdict")
            .expect("each kind and row this module builds holds a verdict"),
        _ => unreachable!("each kind and row this module builds is an object"),
    }
}

/// `judge_class` returns the judgment of the class `name`, whose entry in `record` is `class`, from
/// `evidence` at `revision`. `ids` holds the evidence's identities under `packages` and
/// `comparisons`, where an identity that is no object reads `null`, and `preserved` is whether the
/// manifest's preservation is qualified. The object holds `frame`, `cold`, `package`, `meaning`,
/// `columns`, `budgets`, `sizing` and `verdict`, in that order, and `verdict` is [`combine`] of
/// each column part's verdict other than `not claimed` and `none`. `budgets` holds under `row` the
/// policy's budget row of the frame class, `null` where the frame class is not truthy, and under
/// `sha256` the row's [`canonical`] digest where the row is truthy and the row itself otherwise.
///
/// The caller runs the record's whole check, [`check`](fn@super::check), on `record` against the
/// same `ctx` before the call and passes that record's entry of the class as `class`. `judge_class`
/// reads each citation by its source's judge alone. For a record that check passes, each citation
/// names a source and an item that its judge's reader takes. The call faults where `ids` holds no
/// object under `packages` or `comparisons`, and returns each fault of [`lane_verdict`],
/// [`package_verdict`], [`comparison_read`] and [`member_row`] over `evidence` and the catalog.
/// When [`check`](fn@super::check) refuses a record, [`judge`](fn@super::judge) returns that
/// refusal ahead of every class judgment.
#[allow(clippy::too_many_arguments)]
pub fn judge_class(
    name: &Text,
    class: &Object,
    record: &Object,
    ctx: &Context,
    evidence: &Evidence,
    ids: &Object,
    revision: &Text,
    preserved: bool,
) -> Result<Object, Refusal> {
    let frame = ctx.records.get(RecordKind::Frame).document();
    let policy = ctx.records.get(RecordKind::Policy).document();
    let package = field(class, "package", "the class")?;
    let identities =
        |key: &str| judgment_object(field(ids, key, "the identities")?, "the identities");
    let judging = Judging {
        name,
        class,
        record,
        catalog: &ctx.catalog,
        lanes: &evidence.lanes,
        revision,
        package: keyed(&evidence.packages, package, "the packages")?,
        package_identity: identity(keyed(identities("packages")?, package, "the identities")?),
        comparison: evidence.comparisons.get_text(name),
        comparison_identity: identity(identities("comparisons")?.get_text(name)),
    };
    let document = &ctx.document;
    let preservation = judgment_at(
        judgment_at(document, "qualification", "the manifest")?,
        "preservation",
        "the qualification",
    )?;
    let handoff = judgment_at(preservation, "handoff", "the preservation")?;
    let gaps: Vec<Value> = quantitative_gaps(ctx)?
        .into_iter()
        .map(Value::String)
        .collect();
    let mut out = Object::new();
    for key in ["frame", "cold", "package", "meaning"] {
        out.insert(key, field(class, key, "the class")?.clone());
    }
    let frame_class = field(class, "frame", "the class")?;
    let cold = truthy(field(class, "cold", "the class")?);
    let unrun = judgment_object(field(class, "unrun", "the class")?, "the class's unrun")?;
    let cites = judgment_object(
        field(class, "evidence", "the class")?,
        "the class's evidence",
    )?;
    let quantitative = field(record, "quantitative", "the record")?;
    let (mut columns, mut verdicts) = (Object::new(), Vec::new());
    for column in COLUMNS {
        let mut kinds = Object::new();
        for (kind, why) in unrun.iter() {
            kinds.insert(kind.clone(), judged("unrun", "reason", why.clone()));
        }
        for (kind, by_column) in cites.iter() {
            let by_column = judgment_object(by_column, "a kind's citations")?;
            let listed: Cow<[Value]> = match by_column.get(column) {
                None => Cow::Borrowed(&[]),
                Some(listed) => iterated(listed).ok_or_else(|| no_list("a column's citations"))?,
            };
            let mut cited = Vec::new();
            for cite in listed.iter() {
                cited.push(citation(cite, &judging)?);
            }
            let entry = if cited.is_empty() {
                let reason = text!("no ", kind, " citation for this column");
                judged("unrun", "reason", Value::String(reason))
            } else {
                let found: Vec<Value> = cited.iter().map(|cite| verdict_of(cite).clone()).collect();
                judged(combine(&found), "citations", Value::Array(cited))
            };
            kinds.insert(kind.clone(), entry);
        }
        let found: Vec<Value> = kinds
            .iter()
            .map(|(_, kind)| verdict_of(kind).clone())
            .collect();
        let mut structural_verdict = word(combine(&found));
        let mut structural_reasons = Vec::new();
        if column == "retention" && cold {
            structural_verdict = word("not claimed");
            structural_reasons.push(word(
                "actual volume loss starts cold; its retention of S is no claim and certifies no host-loss recovery",
            ));
        } else if column == "retention" && !preserved {
            structural_reasons.push(handoff.clone());
            structural_verdict = demoted(&structural_verdict, &structural_reasons);
        }
        let listed = judgment_at(quantitative, column, "the record's quantitative")?;
        let listed = iterated(listed).ok_or_else(|| no_list("a column's quantitative members"))?;
        let mut members = Object::new();
        for member in listed.iter() {
            if cold && WARM_ONLY.iter().any(|&only| is(member, only)) {
                continue;
            }
            let member = key_text(member, "a quantitative member")?;
            let row = member_row(member, class, judging.comparison, policy, frame, revision)?;
            members.insert(member.clone(), Value::Object(row));
        }
        let (quantitative_verdict, quantitative_reasons) = if members.is_empty() {
            (word("none"), Vec::new())
        } else {
            let mut reasons = gaps.clone();
            let retains = RETAINS
                .iter()
                .any(|&retained| members.get(retained).is_some());
            if retains && !preserved && !cold {
                reasons.push(handoff.clone());
            }
            let found: Vec<Value> = members
                .iter()
                .map(|(_, row)| verdict_of(row).clone())
                .collect();
            (demoted(&word(worst(&found)), &reasons), reasons)
        };
        for part_verdict in [&structural_verdict, &quantitative_verdict] {
            if !is(part_verdict, "not claimed") && !is(part_verdict, "none") {
                verdicts.push(part_verdict.clone());
            }
        }
        let mut structural = Object::new();
        structural.insert("verdict", structural_verdict);
        structural.insert("kinds", Value::Object(kinds));
        structural.insert("reasons", Value::Array(structural_reasons));
        let mut part = Object::new();
        part.insert("verdict", quantitative_verdict);
        part.insert("members", Value::Object(members));
        part.insert("reasons", Value::Array(quantitative_reasons));
        let mut parts = Object::new();
        parts.insert("structural", Value::Object(structural));
        parts.insert("quantitative", Value::Object(part));
        columns.insert(column, Value::Object(parts));
    }
    out.insert("columns", Value::Object(columns));
    let row = if truthy(frame_class) {
        let budgets = judgment_at(policy, "budgets", "the policy")?;
        lookup(
            budgets,
            key_text(frame_class, "the class's frame class for its budget row")?,
            "the policy's budgets",
        )?
        .clone()
    } else {
        Value::Null
    };
    let sha256 = if truthy(&row) {
        Value::String(Text::from(canonical(&row)))
    } else {
        row.clone()
    };
    let mut budgets = Object::new();
    budgets.insert("row", row);
    budgets.insert("sha256", sha256);
    out.insert("budgets", Value::Object(budgets));
    out.insert("sizing", Value::Array(sizing(evidence, frame_class)?));
    out.insert("verdict", word(combine(&verdicts)));
    Ok(out)
}

fn no_list(what: &str) -> Refusal {
    Refusal::fault(text!(
        "the class judgment iterates ",
        what,
        ", which is no text, array or object"
    ))
}

/// `sizing` returns an entry of each scenario of the sizing evaluation's `scenarios` whose `class`
/// equals `frame_class`, with the scenario's `label`, `probability`, `binding` and `withheld`, each
/// `null` where absent. A `null` frame class gives no entry and reads no scenario.
fn sizing(evidence: &Evidence, frame_class: &Value) -> Result<Vec<Value>, Refusal> {
    let Some(held) = evidence.sizing.as_ref().filter(|held| truthy(held)) else {
        return Ok(Vec::new());
    };
    let Some(scenarios) = judgment_object(held, "the sizing evaluation")?.get("scenarios") else {
        return Ok(Vec::new());
    };
    let scenarios = judgment_object(scenarios, "the sizing scenarios")?;
    if *frame_class == Value::Null {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for (scenario, held) in scenarios.iter() {
        let held = judgment_object(held, "a sizing scenario")?;
        if !equal(field(held, "class", "a sizing scenario")?, frame_class) {
            continue;
        }
        let mut entry = Object::new();
        entry.insert("scenario", Value::String(scenario.clone()));
        for key in ["label", "probability", "binding", "withheld"] {
            entry.insert(key, held.get(key).cloned().unwrap_or(Value::Null));
        }
        entry.insert("verdict", word("none"));
        entries.push(Value::Object(entry));
    }
    Ok(entries)
}

#[cfg(test)]
#[path = "class_tests.rs"]
mod tests;
