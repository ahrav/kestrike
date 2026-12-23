//! [`evaluate`] evaluates a sizing worksheet for an inputs file: each scenario's rows, steps, time,
//! binding rows, capacity and sensitivity, under the receipt the inputs file names.
//!
//! Every double of the output comes from addition, subtraction, multiplication, division and `ceil`.
//! A sum is a fold from positive zero in the order of its terms, and the largest of several values
//! is the first of the equal largest. A row's size is its value, or infinity for a row that is
//! unbounded or unscored.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use super::{
    Constants, Context, Derived, Expression, Lines, admit, calibration_problem, check,
    check_values, malformed, malformed_inputs, receipt_problem,
};
use crate::decimal::Decimal;
use crate::hit_gate::Refusal;
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{RecordKind, Records, Sources, pin};
use crate::python::{equal, repr, repr_float};
use crate::text::{Text, text};

/// The output's `envelope` member, which names the output's format and its version.
pub static ENVELOPE: LazyLock<Value> = LazyLock::new(|| {
    let mut envelope = Object::new();
    envelope.insert("version", Value::Integer(Integer::from(1_u64)));
    envelope.insert("section", string("sizing-worksheet"));
    Value::Object(envelope)
});

/// The output's `provenance` member.
pub const PROVENANCE: &str = "the receipt's judgments and the inputs file's values, sample counts and censored counts are their producer's declarations; evaluate compares the receipt file and each evidence file with its referenced SHA-256, and the judge, manifest and record digests the receipt states with the committed ones";

/// Each scenario's `estimate` member.
pub const ESTIMATE: &str = "each measured input enters at the scenario's quantile and the rows combine them, so the time is no quantile of the recovery time, and a count times a per-unit quantile is no quantile or mean of the aggregate it sizes";

const DAY_S: f64 = 86_400.0;

/// The two judges' SHA-256 digests that the caller of [`evaluate`] holds, each as lowercase
/// hexadecimal.
#[derive(Clone, Copy, Debug)]
pub struct Judges<'a> {
    /// The measurement frame judge's digest, which the receipt must state as its `judge_sha256`.
    pub frame: &'a Text,
    /// The worksheet judge's digest, which the output writes as its `judge_sha256`.
    pub worksheet: &'a Text,
}

/// `evaluate` returns the output object of the worksheet for the inputs file `document`. Its tests
/// run in this order: `document` is an object of exactly the members `receipt` and `values`; [`check`]
/// of the worksheet, which gives the open items; [`check_values`] of the worksheet's inputs and the
/// values; [`receipt_problem`] of the receipt's reference; and [`calibration_problem`] where a
/// receipt came back. One [`Context`] then serves every [`admit`] of the evaluation.
///
/// The output holds `envelope` ([`ENVELOPE`]), `worksheet_sha256` and `inputs_sha256` as passed,
/// `judge_sha256` as `judges.worksheet`, `records` with the pin of each record kind, the
/// document's `receipt` as it stands, `provenance` ([`PROVENANCE`]), `receipt_reasons` (the
/// receipt's `reasons`, or its problem alone), `open` and `scenarios` in document order.
/// `judges.frame` is the measurement frame judge's SHA-256 and `manifest_sha256` the manifest's;
/// the receipt must state both, and a receipt that states another digest gives a receipt problem.
///
/// A scenario whose steps all score holds `time`, `binding` and, for a finite time, `sensitivity`,
/// which is null for a time of zero or where a step's largest rows tie; a time that is not finite is
/// written `unbounded`, as is a step's `time`, `L_h` or `L_S` that is not finite. A scenario with a
/// withheld step holds a null `binding`, and `withheld` in place of `time` and `sensitivity`.
/// `capacity` and `unfit` hold the fit of the capacity rows whatever the time: `unfit` lists each
/// scored or unbounded capacity row whose value is above 1, `tightest` is null for an empty capacity
/// list, and a capacity with an unscored row holds `withheld` in place of `tightest`. A scored row's
/// elasticity and a scenario's sensitivity can hold a NaN or an infinity, and a row's value and
/// elasticity and a step's `L_h`, `L_S` and `time` a negative zero, which
/// [`crate::hit_gate::render`] writes in the output's text.
///
/// `sources`, `constants` and `counts` go to [`check`], with its conditions: one `Sources` and one
/// `Constants` for the checkout's root serve the whole evaluation, the root is an absolute, resolved
/// path, and `constants` is fresh or bound to that root and to the blob limit of `sources`. While
/// the call runs, the caller keeps the
/// conditions [`check`] states for the children it can start: each of them runs under the limit of
/// `sources`, and [`tracked`](crate::measurement_frame::tracked) refuses a Git listing that passes
/// it.
///
/// `evaluate` and [`check`] read the documents of `records` as supplied; `measurement_frame::check`
/// validates the records, and a caller runs it ahead of `evaluate`. The caller passes a
/// `worksheet`, a frame record and a `document` that nest at most
/// [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels: formatting an offending array or object by
/// [`repr`] in a fault's sentence, and writing the document's `receipt` into the output, each
/// recurse once per level of nesting.
///
/// # Errors
///
/// `document` of other members gives the refusal `malformed inputs file: its keys are not receipt
/// and values`. A row that evaluates to a value that is not finite or is below zero, that rises with
/// a calibrated input or that falls as a measured input rises gives a refusal of `malformed sizing
/// worksheet`. The refusals and faults of [`check`], [`check_values`], [`receipt_problem`],
/// [`calibration_problem`], [`admit`], [`Expression::derive`] and [`pin`] pass through, and
/// [`check`] refuses a scenario with no step and a step with no row. A scored step's ratio that is
/// an integer past the range of a double gives a fault.
#[allow(clippy::too_many_arguments)]
pub fn evaluate(
    worksheet: &Value,
    lines: &Lines,
    records: &Records,
    document: &Value,
    worksheet_sha256: &Text,
    inputs_sha256: &Text,
    manifest_sha256: &Text,
    judges: Judges<'_>,
    sources: &mut Sources,
    constants: &mut Constants,
    counts: &[&str],
) -> Result<Value, Refusal> {
    let (reference, values) = match document {
        Value::Object(document) if document.len() == 2 => {
            match (document.get("receipt"), document.get("values")) {
                (Some(reference), Some(values)) => (reference, values),
                _ => return Err(unkeyed()),
            }
        }
        _ => return Err(unkeyed()),
    };
    let open = check(worksheet, records, sources, constants, counts)?;
    let sheet = Sheet::of(worksheet, lines)?;
    check_values(sheet.inputs, values)?;
    let receipt = receipt_problem(reference, records, judges.frame, manifest_sha256)?;
    let calibration = match &receipt {
        Ok(receipt) => {
            calibration_problem(receipt, records.get(RecordKind::Statistics).document())?
        }
        Err(_) => None,
    };
    let mut pins = Object::new();
    for kind in RecordKind::ALL {
        pins.insert(kind.name(), pin(records, kind)?);
    }
    let receipt_reasons = match &receipt {
        Ok(receipt) => member(receipt, "reasons", "the receipt")?.clone(),
        Err(problem) => Value::Array(vec![Value::String(problem.clone())]),
    };
    let mut context = Context::new(
        records.get(RecordKind::Frame).document(),
        sheet.inputs,
        values,
        receipt.as_ref().map_err(Clone::clone),
        calibration,
    );
    let mut scenarios = Object::new();
    for (name, scenario) in sheet.scenarios.iter() {
        scenarios.insert(
            name.clone(),
            evaluate_scenario(scenario, &sheet, &mut context)?,
        );
    }
    let mut out = Object::new();
    out.insert("envelope", ENVELOPE.clone());
    out.insert("worksheet_sha256", Value::String(worksheet_sha256.clone()));
    out.insert("inputs_sha256", Value::String(inputs_sha256.clone()));
    out.insert("judge_sha256", Value::String(judges.worksheet.clone()));
    out.insert("records", Value::Object(pins));
    out.insert("receipt", reference.clone());
    out.insert("provenance", string(PROVENANCE));
    out.insert("receipt_reasons", receipt_reasons);
    out.insert(
        "open",
        Value::Array(open.into_iter().map(Value::String).collect()),
    );
    out.insert("scenarios", Value::Object(scenarios));
    Ok(Value::Object(out))
}

fn unkeyed() -> Refusal {
    malformed_inputs(&Text::from("its keys are not receipt and values"))
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn object<'v>(value: &'v Value, what: &str) -> Result<&'v Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(Refusal::fault(text!(what, " is no object"))),
    }
}

fn member<'v>(object: &'v Object, key: &str, what: &str) -> Result<&'v Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| Refusal::fault(text!(what, " holds no ", key)))
}

fn list<'v>(object: &'v Object, key: &str, what: &str) -> Result<&'v [Value], Refusal> {
    match member(object, key, what)? {
        Value::Array(items) => Ok(items),
        _ => Err(Refusal::fault(text!(what, "'s ", key, " is no list"))),
    }
}

fn text_of<'v>(value: &'v Value, what: &str) -> Result<&'v Text, Refusal> {
    match value {
        Value::String(name) => Ok(name),
        other => Err(Refusal::fault(text!(what, " ", repr(other), " is no text"))),
    }
}

/// The worksheet's tables, which [`check`] has found to be objects.
struct Sheet<'w> {
    inputs: &'w Object,
    rows: &'w Object,
    assumptions: &'w Object,
    scenarios: &'w Object,
    lines: &'w Lines,
}

impl<'w> Sheet<'w> {
    fn of(worksheet: &'w Value, lines: &'w Lines) -> Result<Self, Refusal> {
        let worksheet = object(worksheet, "the worksheet")?;
        let table = |key: &str| object(member(worksheet, key, "the worksheet")?, key);
        Ok(Self {
            inputs: table("inputs")?,
            rows: table("rows")?,
            assumptions: table("assumptions")?,
            scenarios: table("scenarios")?,
            lines,
        })
    }

    fn entry(table: &'w Object, kind: &str, name: &Text) -> Result<&'w Value, Refusal> {
        table
            .get_text(name)
            .ok_or_else(|| Refusal::fault(text!("the worksheet holds no ", kind, " ", name.repr())))
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Status {
    Unscored,
    Unbounded,
    /// A scored row's value, with its elasticities in the code point order of their names.
    Conditional {
        value: f64,
        elasticity: Vec<(Text, f64)>,
    },
}

struct Row<'w> {
    level: &'w Value,
    resource: &'w Value,
    out: Object,
    status: Status,
}

impl Row<'_> {
    fn size(&self) -> f64 {
        match self.status {
            Status::Conditional { value, .. } => value,
            Status::Unscored | Status::Unbounded => f64::INFINITY,
        }
    }
}

/// `evaluate_row` admits each name of the row's expression in code point order. A row with a missing
/// input is `unscored` with every reason. Otherwise `evaluate_row` adds the texts of the row's
/// assumptions to the conditions and derives the expression over the admitted values; `Overflow`
/// gives an infinite value with no partial.
fn evaluate_row<'w>(
    name: &Text,
    sheet: &Sheet<'w>,
    scenario: &Value,
    context: &mut Context<'_>,
) -> Result<Row<'w>, Refusal> {
    let row = object(Sheet::entry(sheet.rows, "row", name)?, "a row")?;
    let expression = Expression::read(text_of(member(row, "value", "a row")?, "a row's value")?)?;
    let (mut missing, mut conditions, mut env) = (Vec::new(), Vec::new(), BTreeMap::new());
    for input in expression.names() {
        let entry = Sheet::entry(sheet.inputs, "input", &input)?;
        let (value, notes) = admit(&input, entry, scenario, context)?;
        let notes = notes.into_iter().map(Value::String);
        match value {
            None => missing.extend(notes),
            Some(_) => conditions.extend(notes),
        }
        env.insert(input, value.unwrap_or(Value::Null));
    }
    let mut out = Object::new();
    for key in ["level", "resource", "unit", "meaning"] {
        out.insert(key, member(row, key, "a row")?.clone());
    }
    let level = member(row, "level", "a row")?;
    let resource = member(row, "resource", "a row")?;
    let life = match row.get("life") {
        Some(life) => Some(text_of(life, "a row's life")?),
        None => None,
    };
    if !missing.is_empty() {
        out.insert("status", string("unscored"));
        out.insert("missing", Value::Array(missing));
        if life.is_some() {
            out.insert("life_days", Value::Null);
        }
        return Ok(Row {
            level,
            resource,
            out,
            status: Status::Unscored,
        });
    }
    if row.get("assumptions").is_some() {
        for assumption in texts_of(list(row, "assumptions", "a row")?, "an assumption")? {
            conditions.push(Sheet::entry(sheet.assumptions, "assumption", assumption)?.clone());
        }
    }
    let (value, partials) = match expression.derive(&env)? {
        Derived::Unbounded => {
            out.insert("status", string("unbounded"));
            out.insert("conditions", Value::Array(conditions));
            out.insert("inputs", read(sheet, &env)?);
            if life.is_some() {
                out.insert("life_days", Value::Null);
            }
            return Ok(Row {
                level,
                resource,
                out,
                status: Status::Unbounded,
            });
        }
        Derived::Overflow => (f64::INFINITY, BTreeMap::new()),
        Derived::Value { value, partials } => (value, partials),
    };
    refuse_unsound(name, sheet, value, &partials)?;
    let mut elasticity = Vec::new();
    for (input, d) in &partials {
        if value != 0.0 && *d != 0.0 {
            let x = double(env.get(input).unwrap_or(&Value::Null))?;
            elasticity.push((input.clone(), (d * x) / value));
        }
    }
    let mut written = Object::new();
    for (input, e) in &elasticity {
        written.insert(input.clone(), Value::Float(*e));
    }
    out.insert("status", string("conditional"));
    out.insert("value", Value::Float(value));
    out.insert("elasticity", Value::Object(written));
    out.insert("conditions", Value::Array(conditions));
    out.insert("inputs", read(sheet, &env)?);
    if let Some(life) = life {
        let over = double(env.get(life).unwrap_or(&Value::Null))?;
        out.insert("life_days", finite(Some(over / value / DAY_S)));
    }
    Ok(Row {
        level,
        resource,
        out,
        status: Status::Conditional { value, elasticity },
    })
}

fn read(sheet: &Sheet<'_>, env: &BTreeMap<Text, Value>) -> Result<Value, Refusal> {
    let mut read = Object::new();
    for (name, value) in env {
        let entry = object(Sheet::entry(sheet.inputs, "input", name)?, "an input")?;
        let mut shown = Object::new();
        shown.insert("kind", member(entry, "kind", "an input")?.clone());
        shown.insert("value", value.clone());
        shown.insert("unit", member(entry, "unit", "an input")?.clone());
        if let Some(line) = sheet.lines.get(name) {
            shown.insert("line", Value::Integer(Integer::from(*line)));
        }
        read.insert(name.clone(), Value::Object(shown));
    }
    Ok(Value::Object(read))
}

/// `refuse_unsound` refuses a row whose value is not finite or is below zero, then one whose partial
/// is above zero in a calibrated input, then one whose partial is below zero in a measured input. A
/// negative zero value passes the first test, and a NaN partial passes the other two.
fn refuse_unsound(
    name: &Text,
    sheet: &Sheet<'_>,
    value: f64,
    partials: &BTreeMap<Text, f64>,
) -> Result<(), Refusal> {
    if !(value.is_finite() && value >= 0.0) {
        return Err(malformed(&text!(
            "row ",
            name,
            " evaluates to ",
            repr_float(value),
            ", no finite non-negative number"
        )));
    }
    let rising = of_kind(sheet, partials, "calibrated", |d| d > 0.0)?;
    if !rising.is_empty() {
        return Err(malformed(&text!(
            "row ",
            name,
            " rises with calibrated inputs ",
            repr(&Value::Array(rising)),
            ", whose floor is conservative only for a capacity"
        )));
    }
    let falling = of_kind(sheet, partials, "measured", |d| d < 0.0)?;
    if !falling.is_empty() {
        return Err(malformed(&text!(
            "row ",
            name,
            " falls as measured inputs ",
            repr(&Value::Array(falling)),
            " rise, so an upper quantile of them is no conservative cost"
        )));
    }
    Ok(())
}

/// `of_kind` lists in code point order each name whose input's kind is `kind` and whose partial
/// passes `test`, reading the kind of every name ahead of its partial.
fn of_kind(
    sheet: &Sheet<'_>,
    partials: &BTreeMap<Text, f64>,
    kind: &str,
    test: impl Fn(f64) -> bool,
) -> Result<Vec<Value>, Refusal> {
    let mut found = Vec::new();
    for (input, d) in partials {
        let entry = object(Sheet::entry(sheet.inputs, "input", input)?, "an input")?;
        if equal(member(entry, "kind", "an input")?, &string(kind)) && test(*d) {
            found.push(Value::String(input.clone()));
        }
    }
    Ok(found)
}

/// `double` reads a number as [`Expression::derive`] reads it: a float as itself, an integer as the
/// nearest double with ties to even, and a boolean as 1.0 or 0.0. An integer whose nearest double is
/// infinite gives a fault here, where `derive` gives `Derived::Overflow`.
fn double(value: &Value) -> Result<f64, Refusal> {
    let nearest = match value {
        Value::Float(value) => *value,
        Value::Integer(integer) => Decimal::from_integer(integer).nearest(),
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        other => {
            return Err(Refusal::fault(text!(
                "the value ",
                repr(other),
                " is no number"
            )));
        }
    };
    if nearest.is_infinite() && !matches!(value, Value::Float(_)) {
        return Err(Refusal::fault(text!(
            "the integer ",
            repr(value),
            " is past the range of a double"
        )));
    }
    Ok(nearest)
}

/// `Scored` holds a step whose rows all scored and whose ratio `admit` returned: the ratio's name
/// where the step names one, its binding row, its time, and whether two or more rows hold its
/// largest size.
struct Scored<'s> {
    ratio: Option<&'s Text>,
    binding: &'s Text,
    time: f64,
    tied: bool,
}

/// `find` returns the evaluated row of `name`; `evaluate_scenario` evaluates every row its steps and
/// its capacity name before it looks one up.
fn find<'r, 'w>(rows: &'r [(Text, Row<'w>)], name: &Text) -> &'r Row<'w> {
    rows.iter()
        .find(|(held, _)| held == name)
        .map(|(_, row)| row)
        .expect("every row of a step or of the capacity is evaluated")
}

fn finite(size: Option<f64>) -> Value {
    match size {
        None => Value::Null,
        Some(size) if size.is_finite() => Value::Float(size),
        Some(_) => string("unbounded"),
    }
}

fn first_largest(sizes: impl IntoIterator<Item = f64>) -> Option<usize> {
    let mut largest: Option<(usize, f64)> = None;
    for (at, size) in sizes.into_iter().enumerate() {
        if largest.is_none_or(|(_, held)| size > held) {
            largest = Some((at, size));
        }
    }
    largest.map(|(at, _)| at)
}

fn texts_of<'v>(items: &'v [Value], what: &str) -> Result<Vec<&'v Text>, Refusal> {
    items.iter().map(|item| text_of(item, what)).collect()
}

fn first_places<'v>(names: impl IntoIterator<Item = &'v Text>) -> Vec<&'v Text> {
    let mut unique: Vec<&Text> = Vec::new();
    for name in names {
        if !unique.contains(&name) {
            unique.push(name);
        }
    }
    unique
}

fn unscored(rows: &[(Text, Row<'_>)], names: &[&Text]) -> Vec<Value> {
    names
        .iter()
        .filter(|name| find(rows, name).status == Status::Unscored)
        .map(|name| Value::String(text!("row ", *name, " is unscored")))
        .collect()
}

fn tied(names: &[&Text], sizes: &[f64], at: usize) -> Option<Value> {
    let ties: Vec<Value> = names
        .iter()
        .zip(sizes)
        .filter(|(_, size)| **size == sizes[at])
        .map(|(name, _)| Value::String((*name).clone()))
        .collect();
    (ties.len() > 1).then_some(Value::Array(ties))
}

/// `evaluate_scenario` evaluates the rows of the scenario's steps in order, then those of its
/// capacity, each name once at its first place, before it reads the scenario's other members.
fn evaluate_scenario(
    scenario: &Value,
    sheet: &Sheet<'_>,
    context: &mut Context<'_>,
) -> Result<Value, Refusal> {
    let fields = object(scenario, "a scenario")?;
    let steps = list(fields, "steps", "a scenario")?;
    let capacity = list(fields, "capacity", "a scenario")?;
    let mut views = Vec::new();
    for step in steps {
        let step = object(step, "a step")?;
        let listed = list(step, "rows", "a step")?;
        views.push(Step {
            fields: step,
            listed,
            names: texts_of(listed, "a row")?,
        });
    }
    let mut order: Vec<&Text> = views
        .iter()
        .flat_map(|step| step.names.iter().copied())
        .collect();
    let capacity_names = texts_of(capacity, "a capacity row")?;
    order.extend(capacity_names.iter().copied());
    let mut rows: Vec<(Text, Row<'_>)> = Vec::new();
    for name in first_places(order) {
        let row = evaluate_row(name, sheet, scenario, context)?;
        rows.push((name.clone(), row));
    }
    let mut out = Object::new();
    for key in ["class", "trigger"] {
        out.insert(key, member(fields, key, "a scenario")?.clone());
    }
    out.insert("label", string("conditional scenario"));
    out.insert("probability", string("not identified"));
    out.insert(
        "quantile",
        member(fields, "quantile", "a scenario")?.clone(),
    );
    out.insert("estimate", string(ESTIMATE));
    out.insert("assumptions", assumptions(fields, sheet, &rows)?);
    out.insert("rows", Value::Null);
    let Steps {
        entries,
        withheld,
        scored,
    } = evaluate_steps(&views, sheet, scenario, context, &rows)?;
    out.insert("steps", Value::Array(entries));
    if withheld.is_empty() {
        bind(&scored, &rows, &mut out)?;
    } else {
        out.insert("binding", Value::Null);
        out.insert("withheld", Value::Array(withheld));
    }
    let unique = first_places(capacity_names);
    let (unfit, held) = fit(capacity, &unique, &mut rows);
    out.insert("unfit", unfit);
    out.insert("capacity", held);
    let mut written = Object::new();
    for (name, row) in rows {
        written.insert(name, Value::Object(row.out));
    }
    out.insert("rows", Value::Object(written));
    Ok(Value::Object(out))
}

/// `fit` writes `fits` into each conditional or unbounded capacity row, true for a conditional row
/// whose value is at most 1, and returns the `unfit` list and the scenario's `capacity` member.
/// `unique` holds each name of `listed` once, at its first place.
fn fit(listed: &[Value], unique: &[&Text], rows: &mut [(Text, Row<'_>)]) -> (Value, Value) {
    let mut unfit = Vec::new();
    for name in unique {
        let (_, row) = rows
            .iter_mut()
            .find(|entry| entry.0 == **name)
            .expect("every row of the capacity is evaluated");
        if row.status == Status::Unscored {
            continue;
        }
        let fits = matches!(row.status, Status::Conditional { value, .. } if value <= 1.0);
        row.out.insert("fits", Value::Bool(fits));
        if !fits {
            unfit.push(Value::String((*name).clone()));
        }
    }
    let mut capacity = Object::new();
    capacity.insert("rows", Value::Array(listed.to_vec()));
    let withheld = unscored(rows, unique);
    if withheld.is_empty() {
        let sizes: Vec<f64> = unique.iter().map(|name| find(rows, name).size()).collect();
        let tightest = first_largest(sizes.iter().copied());
        capacity.insert(
            "tightest",
            tightest.map_or(Value::Null, |at| Value::String(unique[at].clone())),
        );
        if let Some(ties) = tightest.and_then(|at| tied(unique, &sizes, at)) {
            capacity.insert("tied", ties);
        }
    } else {
        capacity.insert("withheld", Value::Array(withheld));
    }
    (Value::Array(unfit), Value::Object(capacity))
}

/// `assumptions` maps the scenario's own assumptions, then each row's in the rows' order, to their
/// texts, each name at its first place.
fn assumptions(
    fields: &Object,
    sheet: &Sheet<'_>,
    rows: &[(Text, Row<'_>)],
) -> Result<Value, Refusal> {
    let mut named = texts_of(list(fields, "assumptions", "a scenario")?, "an assumption")?;
    for (name, _) in rows {
        let row = object(Sheet::entry(sheet.rows, "row", name)?, "a row")?;
        if row.get("assumptions").is_some() {
            named.extend(texts_of(
                list(row, "assumptions", "a row")?,
                "an assumption",
            )?);
        }
    }
    let mut written = Object::new();
    for name in named {
        if written.get_text(name).is_none() {
            let text = Sheet::entry(sheet.assumptions, "assumption", name)?;
            written.insert(name.clone(), text.clone());
        }
    }
    Ok(Value::Object(written))
}

struct Step<'s> {
    fields: &'s Object,
    listed: &'s [Value],
    names: Vec<&'s Text>,
}

struct Steps<'s> {
    entries: Vec<Value>,
    withheld: Vec<Value>,
    scored: Vec<Scored<'s>>,
}

/// `evaluate_steps` returns each step's entry, the reasons of the withheld steps, and the scored
/// steps. `evaluate_steps` withholds a step where `admit` returns no ratio or a listed row is
/// unscored, and the step's entry then holds `rows` and a null `binding`. A scored step's `L_h` and
/// `L_S` are the largest size of its `host` and `shared` rows, or null for a level with no row, and
/// its time is the ratio as a double times its binding row's size.
fn evaluate_steps<'s>(
    steps: &[Step<'s>],
    sheet: &Sheet<'_>,
    scenario: &Value,
    context: &mut Context<'_>,
    rows: &[(Text, Row<'_>)],
) -> Result<Steps<'s>, Refusal> {
    let (mut entries, mut withheld, mut scored) = (Vec::new(), Vec::new(), Vec::new());
    for step in steps {
        let (ratio_name, (admitted, notes)) = match step.fields.get("ratio") {
            None => (None, (Some(Value::Float(1.0)), Vec::new())),
            Some(named) => {
                let named = text_of(named, "a step's ratio")?;
                let entry = Sheet::entry(sheet.inputs, "input", named)?;
                (Some(named), admit(named, entry, scenario, context)?)
            }
        };
        let step_rows = &step.names;
        let unscored_rows = unscored(rows, step_rows);
        let mut entry = Object::new();
        entry.insert("rows", Value::Array(step.listed.to_vec()));
        let ratio = match admitted {
            Some(ratio) if unscored_rows.is_empty() => ratio,
            admitted => {
                if admitted.is_none() {
                    withheld.extend(notes.into_iter().map(Value::String));
                }
                withheld.extend(unscored_rows);
                entry.insert("binding", Value::Null);
                entries.push(Value::Object(entry));
                continue;
            }
        };
        let sizes: Vec<f64> = step_rows
            .iter()
            .map(|name| find(rows, name).size())
            .collect();
        for (key, level) in [("L_h", "host"), ("L_S", "shared")] {
            entry.insert(key, largest_at(rows, step_rows, &sizes, level));
        }
        let at = first_largest(sizes.iter().copied())
            .ok_or_else(|| Refusal::fault(Text::from("a step holds no row")))?;
        let ties = tied(step_rows, &sizes, at);
        let time = double(&ratio)? * sizes[at];
        entry.insert("ratio", ratio);
        entry.insert("time", finite(Some(time)));
        entry.insert("binding", Value::String(step_rows[at].clone()));
        scored.push(Scored {
            ratio: ratio_name,
            binding: step_rows[at],
            time,
            tied: ties.is_some(),
        });
        if let Some(ties) = ties {
            entry.insert("tied", ties);
        }
        if !notes.is_empty() {
            entry.insert(
                "conditions",
                Value::Array(notes.into_iter().map(Value::String).collect()),
            );
        }
        entries.push(Value::Object(entry));
    }
    Ok(Steps {
        entries,
        withheld,
        scored,
    })
}

fn largest_at(rows: &[(Text, Row<'_>)], step_rows: &[&Text], sizes: &[f64], level: &str) -> Value {
    let mut at_level = Vec::new();
    for (name, size) in step_rows.iter().zip(sizes) {
        if equal(find(rows, name).level, &string(level)) {
            at_level.push(*size);
        }
    }
    let largest = first_largest(at_level.iter().copied()).map(|at| at_level[at]);
    finite(largest)
}

fn bind(scored: &[Scored<'_>], rows: &[(Text, Row<'_>)], out: &mut Object) -> Result<(), Refusal> {
    let times: Vec<f64> = scored.iter().map(|step| step.time).collect();
    let longest = first_largest(times.iter().copied())
        .ok_or_else(|| Refusal::fault(Text::from("a scenario holds no step")))?;
    let mut total = 0.0_f64;
    for time in &times {
        total += time;
    }
    let row = find(rows, scored[longest].binding);
    let mut binding = Object::new();
    binding.insert("row", Value::String(scored[longest].binding.clone()));
    binding.insert("resource", row.resource.clone());
    binding.insert("level", row.level.clone());
    let path: Vec<&Text> = scored.iter().map(|step| step.binding).collect();
    binding.insert(
        "path",
        Value::Array(
            path.iter()
                .map(|name| Value::String((*name).clone()))
                .collect(),
        ),
    );
    if let Some(ties) = tied(&path, &times, longest) {
        binding.insert("tied", ties);
    }
    if !total.is_finite() {
        out.insert("time", string("unbounded"));
        out.insert("binding", Value::Object(binding));
        return Ok(());
    }
    out.insert("time", Value::Float(total));
    out.insert("binding", Value::Object(binding));
    if total == 0.0 || scored.iter().any(|step| step.tied) {
        out.insert("sensitivity", Value::Null);
        return Ok(());
    }
    let mut sensitivity: BTreeMap<&Text, f64> = BTreeMap::new();
    for step in scored {
        let Status::Conditional { elasticity, .. } = &find(rows, step.binding).status else {
            return Err(Refusal::fault(text!(
                "row ",
                step.binding,
                " binds a step and holds no elasticity"
            )));
        };
        let ratio = step.ratio.map(|name| (name, 1.0));
        let terms = elasticity.iter().map(|(name, e)| (name, *e)).chain(ratio);
        for (name, e) in terms {
            let sum = sensitivity.entry(name).or_insert(0.0);
            *sum += e * step.time / total;
        }
    }
    let mut written = Object::new();
    for (name, value) in sensitivity {
        written.insert(name.clone(), Value::Float(value));
    }
    out.insert("sensitivity", Value::Object(written));
    Ok(())
}

#[cfg(test)]
#[path = "evaluate_missing_tests.rs"]
mod missing;
#[cfg(test)]
#[path = "evaluate_tests.rs"]
mod tests;
