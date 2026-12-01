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
    Constants, Context, Derived, Expression, LEVELS, admit, calibration_problem, check,
    check_values, malformed, malformed_inputs, receipt_problem,
};
use crate::decimal::Decimal;
use crate::hit_gate::Refusal;
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{RecordKind, Records, Sources, pin};
use crate::python::{equal, repr, repr_float};
use crate::text::{Text, text};

pub static ENVELOPE: LazyLock<Value> = LazyLock::new(|| {
    let mut envelope = Object::new();
    envelope.insert("version", Value::Integer(Integer::from(1_u64)));
    envelope.insert("section", string("sizing-worksheet"));
    Value::Object(envelope)
});

pub const PROVENANCE: &str = "the receipt's judgments and the inputs file's values, sample counts and censored counts are their producer's declarations; evaluate compares the receipt file and each evidence file with its referenced SHA-256, and the judge, manifest and record digests the receipt states with the committed ones";

pub const ESTIMATE: &str = "each measured input enters at the scenario's quantile and the rows combine them, so the time is no quantile of the recovery time, and a count times a per-unit quantile is no quantile or mean of the aggregate it sizes";

/// `evaluate` returns the output object of the worksheet for the inputs file `document`. Its tests
/// run in this order: `document` is an object of exactly the members `receipt` and `values`; [`check`]
/// of the worksheet, which gives the open items; [`check_values`] of the worksheet's inputs and the
/// values; [`receipt_problem`] of the receipt's reference; and [`calibration_problem`] where a
/// receipt came back. One [`Context`] then serves every [`admit`] of the evaluation.
///
/// The output holds `envelope` ([`ENVELOPE`]), `worksheet_sha256` and `inputs_sha256` as passed,
/// `judge_sha256` as the second text of `judges`, `records` with the pin of each record kind, the
/// document's `receipt` as it stands, `provenance` ([`PROVENANCE`]), `receipt_reasons` (the
/// receipt's `reasons`, or its problem alone), `open` and `scenarios` in document order. The first
/// text of `judges` is the measurement frame judge's SHA-256, which the receipt must state.
///
/// `sources`, `constants` and `counts` go to [`check`], with its conditions: one `Sources` and one
/// `Constants` for the checkout's root serve the whole evaluation, the root is an absolute, resolved
/// path, and `constants` is fresh or bound to that root. While the call runs, the caller keeps the
/// conditions [`check`] states for the children it can start: Cargo, the lister and the Python
/// command run under the limit of `sources`, and Git's listing of the tracked files waits under no
/// limit.
///
/// # Errors
///
/// `document` of other members gives the refusal `malformed inputs file: its keys are not receipt
/// and values`. A row that evaluates to a value that is not finite or is below zero, that rises with
/// a calibrated input or that falls as a measured input rises gives a refusal of `malformed sizing
/// worksheet`. The refusals and faults of [`check`], [`check_values`], [`receipt_problem`],
/// [`calibration_problem`], [`admit`] and [`Expression::derive`] pass through. A fault stands for a
/// member the evaluation reads that is absent or of another type, a step ratio that is an integer
/// past the range of a double, and a scenario with no scored step.
#[allow(clippy::too_many_arguments)]
pub fn evaluate(
    worksheet: &Value,
    records: &Records,
    document: &Value,
    worksheet_sha256: &Text,
    inputs_sha256: &Text,
    manifest_sha256: &Text,
    judges: (&Text, &Text),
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
    let sheet = Sheet::of(worksheet)?;
    check_values(sheet.inputs, values)?;
    let receipt = receipt_problem(reference, records, judges.0, manifest_sha256)?;
    let calibration = match &receipt {
        Ok(receipt) => {
            calibration_problem(receipt, records.get(RecordKind::Statistics).document())?
        }
        Err(_) => None,
    };
    let receipt_reasons = match &receipt {
        Ok(receipt) => member(receipt, "reasons", "the receipt")?.clone(),
        Err(problem) => Value::Array(vec![Value::String(problem.clone())]),
    };
    let mut pins = Object::new();
    for kind in RecordKind::ALL {
        pins.insert(kind.name(), pin(records, kind)?);
    }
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
    out.insert("judge_sha256", Value::String(judges.1.clone()));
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

fn name<'v>(value: &'v Value, what: &str) -> Result<&'v Text, Refusal> {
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
}

impl<'w> Sheet<'w> {
    fn of(worksheet: &'w Value) -> Result<Self, Refusal> {
        let worksheet = object(worksheet, "the worksheet")?;
        let table = |key: &str| object(member(worksheet, key, "the worksheet")?, key);
        Ok(Self {
            inputs: table("inputs")?,
            rows: table("rows")?,
            assumptions: table("assumptions")?,
            scenarios: table("scenarios")?,
        })
    }

    fn entry(table: &'w Object, kind: &str, name: &Text) -> Result<&'w Value, Refusal> {
        table
            .get_text(name)
            .ok_or_else(|| Refusal::fault(text!("the worksheet holds no ", kind, " ", name.repr())))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Status {
    Unscored,
    Unbounded,
    Conditional,
}

/// `Row` holds one row's output members and status, and for a conditional row its value and its
/// elasticities in the code point order of their names.
struct Row {
    out: Object,
    status: Status,
    value: f64,
    elasticity: Vec<(Text, f64)>,
}

impl Row {
    fn size(&self) -> f64 {
        match self.status {
            Status::Conditional => self.value,
            Status::Unscored | Status::Unbounded => f64::INFINITY,
        }
    }

    fn of(out: Object, status: Status) -> Self {
        Self {
            out,
            status,
            value: f64::INFINITY,
            elasticity: Vec::new(),
        }
    }
}

/// `evaluate_row` admits each name of the row's expression in code point order. A row with a missing
/// input is `unscored` with every reason. Otherwise `evaluate_row` adds the texts of the row's
/// assumptions to the conditions and derives the expression over the admitted values; `Overflow`
/// gives an infinite value with no partial.
fn evaluate_row(
    name: &Text,
    sheet: &Sheet<'_>,
    scenario: &Value,
    context: &mut Context<'_>,
) -> Result<Row, Refusal> {
    let row = object(Sheet::entry(sheet.rows, "row", name)?, "a row")?;
    let expression =
        Expression::read(self::name(member(row, "value", "a row")?, "a row's value")?)?;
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
    if !missing.is_empty() {
        out.insert("status", string("unscored"));
        out.insert("missing", Value::Array(missing));
        return Ok(Row::of(out, Status::Unscored));
    }
    if let Some(assumptions) = row.get("assumptions") {
        let Value::Array(assumptions) = assumptions else {
            return Err(Refusal::fault(text!(
                "row ",
                name,
                "'s assumptions are no list"
            )));
        };
        for assumption in assumptions {
            let assumption = self::name(assumption, "an assumption")?;
            conditions.push(Sheet::entry(sheet.assumptions, "assumption", assumption)?.clone());
        }
    }
    let (value, partials) = match expression.derive(&env)? {
        Derived::Unbounded => {
            out.insert("status", string("unbounded"));
            out.insert("conditions", Value::Array(conditions));
            return Ok(Row::of(out, Status::Unbounded));
        }
        Derived::Overflow => (f64::INFINITY, BTreeMap::new()),
        Derived::Value { value, partials } => (value, partials),
    };
    scored(name, sheet, value, &partials)?;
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
    Ok(Row {
        out,
        status: Status::Conditional,
        value,
        elasticity,
    })
}

/// `scored` refuses a row whose value is not finite or is below zero, then one whose partial is above
/// zero in a calibrated input, then one whose partial is below zero in a measured input. A negative
/// zero value passes the first test, and a NaN partial passes the other two.
fn scored(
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
/// nearest double with ties to even, and a boolean as 1.0 or 0.0.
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
fn find<'r>(rows: &'r [(Text, Row)], name: &Text) -> &'r Row {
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

fn names<'v>(items: &'v [Value], what: &str) -> Result<Vec<&'v Text>, Refusal> {
    items.iter().map(|item| name(item, what)).collect()
}

fn unscored(rows: &[(Text, Row)], names: &[&Text]) -> Vec<Value> {
    names
        .iter()
        .filter(|name| find(rows, name).status == Status::Unscored)
        .map(|name| Value::String(text!("row ", *name, " is unscored")))
        .collect()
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
    let mut order = Vec::new();
    for step in steps {
        order.extend(names(
            list(object(step, "a step")?, "rows", "a step")?,
            "a row",
        )?);
    }
    let capacity_names = names(capacity, "a capacity row")?;
    order.extend(capacity_names.iter().copied());
    let mut rows: Vec<(Text, Row)> = Vec::new();
    for name in order {
        if !rows.iter().any(|(held, _)| held == name) {
            let row = evaluate_row(name, sheet, scenario, context)?;
            rows.push((name.clone(), row));
        }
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
    let (steps, withheld, scored) = evaluate_steps(steps, sheet, scenario, context, &rows)?;
    out.insert("steps", Value::Array(steps));
    if withheld.is_empty() {
        for (key, value) in bind(&scored, &rows)? {
            out.insert(key, value);
        }
    } else {
        out.insert("binding", Value::Null);
        out.insert("withheld", Value::Array(withheld));
    }
    let mut unique: Vec<&Text> = Vec::new();
    for name in &capacity_names {
        if !unique.contains(name) {
            unique.push(name);
        }
    }
    for (name, row) in &mut rows {
        if unique.contains(&&*name) && row.status != Status::Unscored {
            let fits = row.status == Status::Conditional && row.value <= 1.0;
            row.out.insert("fits", Value::Bool(fits));
        }
    }
    let unfit = unique
        .iter()
        .filter(|name| find(&rows, name).out.get("fits") == Some(&Value::Bool(false)))
        .map(|name| Value::String((*name).clone()))
        .collect();
    out.insert("unfit", Value::Array(unfit));
    let mut held = Object::new();
    held.insert("rows", Value::Array(capacity.to_vec()));
    let withheld = unscored(&rows, &unique);
    if withheld.is_empty() {
        let sizes: Vec<f64> = unique.iter().map(|name| find(&rows, name).size()).collect();
        let tightest = first_largest(sizes.iter().copied());
        held.insert(
            "tightest",
            tightest.map_or(Value::Null, |at| Value::String(unique[at].clone())),
        );
        if let Some(at) = tightest {
            let tied: Vec<Value> = unique
                .iter()
                .zip(&sizes)
                .filter(|(_, size)| **size == sizes[at])
                .map(|(name, _)| Value::String((*name).clone()))
                .collect();
            if tied.len() > 1 {
                held.insert("tied", Value::Array(tied));
            }
        }
    } else {
        held.insert("withheld", Value::Array(withheld));
    }
    out.insert("capacity", Value::Object(held));
    let mut written = Object::new();
    for (name, row) in rows {
        written.insert(name, Value::Object(row.out));
    }
    out.insert("rows", Value::Object(written));
    Ok(Value::Object(out))
}

/// `assumptions` maps the scenario's own assumptions, then each row's in the rows' order, to their
/// texts, each name at its first place.
fn assumptions(fields: &Object, sheet: &Sheet<'_>, rows: &[(Text, Row)]) -> Result<Value, Refusal> {
    let mut named = names(list(fields, "assumptions", "a scenario")?, "an assumption")?;
    for (name, _) in rows {
        let row = object(Sheet::entry(sheet.rows, "row", name)?, "a row")?;
        if row.get("assumptions").is_some() {
            named.extend(names(list(row, "assumptions", "a row")?, "an assumption")?);
        }
    }
    let mut assumptions = Object::new();
    for name in named {
        let text = Sheet::entry(sheet.assumptions, "assumption", name)?;
        assumptions.insert(name.clone(), text.clone());
    }
    Ok(Value::Object(assumptions))
}

type Steps<'s> = (Vec<Value>, Vec<Value>, Vec<Scored<'s>>);

/// `evaluate_steps` returns each step's entry, the reasons of the withheld steps, and the scored
/// steps. `evaluate_steps` withholds a step where `admit` returns no ratio or a listed row is
/// unscored, and the step's entry then holds `rows` and a null `binding`. A scored step's `L_h` and
/// `L_S` are the largest size of its `host` and `shared` rows, or null for a level with no row, and
/// its time is the ratio as a double times its binding row's size.
fn evaluate_steps<'s>(
    steps: &'s [Value],
    sheet: &Sheet<'_>,
    scenario: &Value,
    context: &mut Context<'_>,
    rows: &'s [(Text, Row)],
) -> Result<Steps<'s>, Refusal> {
    let (mut entries, mut withheld, mut scored) = (Vec::new(), Vec::new(), Vec::new());
    for step in steps {
        let fields = object(step, "a step")?;
        let listed = list(fields, "rows", "a step")?;
        let (ratio_name, (ratio, notes)) = match fields.get("ratio") {
            None => (None, (Some(Value::Float(1.0)), Vec::new())),
            Some(ratio) => {
                let ratio = name(ratio, "a step's ratio")?;
                let entry = Sheet::entry(sheet.inputs, "input", ratio)?;
                (Some(ratio), admit(ratio, entry, scenario, context)?)
            }
        };
        let step_rows = names(listed, "a row")?;
        let unscored = unscored(rows, &step_rows);
        let mut entry = Object::new();
        entry.insert("rows", Value::Array(listed.to_vec()));
        let ratio = match ratio {
            Some(ratio) if unscored.is_empty() => ratio,
            ratio => {
                if ratio.is_none() {
                    withheld.extend(notes.into_iter().map(Value::String));
                }
                withheld.extend(unscored);
                entry.insert("binding", Value::Null);
                entries.push(Value::Object(entry));
                continue;
            }
        };
        let sizes: Vec<f64> = step_rows
            .iter()
            .map(|name| find(rows, name).size())
            .collect();
        for (key, level) in ["L_h", "L_S"].into_iter().zip(LEVELS) {
            let mut at_level = Vec::new();
            for (name, size) in step_rows.iter().zip(&sizes) {
                let row = find(rows, name);
                if equal(member(&row.out, "level", "a row")?, &string(level)) {
                    at_level.push(*size);
                }
            }
            let largest = first_largest(at_level.iter().copied()).map(|at| at_level[at]);
            entry.insert(key, finite(largest));
        }
        let at = first_largest(sizes.iter().copied())
            .ok_or_else(|| Refusal::fault(Text::from("a step holds no row")))?;
        let tied: Vec<Value> = step_rows
            .iter()
            .zip(&sizes)
            .filter(|(_, size)| **size == sizes[at])
            .map(|(name, _)| Value::String((*name).clone()))
            .collect();
        let time = double(&ratio)? * sizes[at];
        entry.insert("ratio", ratio);
        entry.insert("time", finite(Some(time)));
        entry.insert("binding", Value::String(step_rows[at].clone()));
        scored.push(Scored {
            ratio: ratio_name,
            binding: step_rows[at],
            time,
            tied: tied.len() > 1,
        });
        if tied.len() > 1 {
            entry.insert("tied", Value::Array(tied));
        }
        if !notes.is_empty() {
            entry.insert(
                "conditions",
                Value::Array(notes.into_iter().map(Value::String).collect()),
            );
        }
        entries.push(Value::Object(entry));
    }
    Ok((entries, withheld, scored))
}

fn bind(
    scored: &[Scored<'_>],
    rows: &[(Text, Row)],
) -> Result<Vec<(&'static str, Value)>, Refusal> {
    let longest = first_largest(scored.iter().map(|step| step.time))
        .ok_or_else(|| Refusal::fault(Text::from("a scenario holds no scored step")))?;
    let mut total = 0.0_f64;
    for step in scored {
        total += step.time;
    }
    let row = find(rows, scored[longest].binding);
    let mut binding = Object::new();
    binding.insert("row", Value::String(scored[longest].binding.clone()));
    for key in ["resource", "level"] {
        binding.insert(key, member(&row.out, key, "a row")?.clone());
    }
    let path = scored
        .iter()
        .map(|step| Value::String(step.binding.clone()))
        .collect();
    binding.insert("path", Value::Array(path));
    let tied: Vec<Value> = scored
        .iter()
        .filter(|step| step.time == scored[longest].time)
        .map(|step| Value::String(step.binding.clone()))
        .collect();
    if tied.len() > 1 {
        binding.insert("tied", Value::Array(tied));
    }
    let binding = ("binding", Value::Object(binding));
    if !total.is_finite() {
        return Ok(vec![("time", string("unbounded")), binding]);
    }
    let time = ("time", Value::Float(total));
    if total == 0.0 || scored.iter().any(|step| step.tied) {
        return Ok(vec![time, binding, ("sensitivity", Value::Null)]);
    }
    let mut sensitivity: BTreeMap<Text, f64> = BTreeMap::new();
    for step in scored {
        let row = find(rows, step.binding);
        if row.status != Status::Conditional {
            return Err(Refusal::fault(text!(
                "row ",
                step.binding,
                " binds a step and holds no elasticity"
            )));
        }
        let ratio = step.ratio.map(|ratio| (ratio, 1.0));
        let terms = row
            .elasticity
            .iter()
            .map(|(name, e)| (name, *e))
            .chain(ratio);
        for (name, e) in terms {
            let held = sensitivity.entry(name.clone()).or_insert(0.0);
            *held += e * step.time / total;
        }
    }
    let mut written = Object::new();
    for (name, value) in sensitivity {
        written.insert(name, Value::Float(value));
    }
    Ok(vec![time, binding, ("sensitivity", Value::Object(written))])
}

#[cfg(test)]
#[path = "evaluate_tests.rs"]
mod tests;
