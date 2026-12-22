//! [`check`] validates a sizing worksheet against the committed measurement records and returns the
//! worksheet's open items, or the refusal of the first rule the worksheet breaks. [`load`] reads a
//! worksheet file.
//!
//! The rules run in a fixed order: keys and pins, properties, assumptions and tables, each input,
//! each input's `at` and `floor`, each row, each scenario, and the cover of rows and inputs by the
//! scenarios. A conjunction stops at its first false part, and values compare by [`equal`].

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use super::input::listed;
use super::{Constants, check_input, malformed, names};
use crate::hit_gate::{Form, QUANTILES, Refusal, integer, parse, read_file};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{
    CLASSES, COLD as FRAME_COLD, COLUMNS, RecordKind, Records, Sources, pin, text as is_text,
};
use crate::python::{equal, less, repr, str_of, truthy, type_name};
use crate::text::{Piece, Text, text};

/// The worksheet's path under the checkout's top.
pub const WORKSHEET: &str = "verification/measurement/sizing.json";

/// The record kinds the worksheet pins, in the order [`check`] compares them.
pub const PINNED: [&str; 2] = ["frame", "statistics"];

/// A refusal lists these keys in code point order.
const KEYS: [&str; 9] = [
    "assumptions",
    "frame",
    "inputs",
    "properties",
    "record",
    "rows",
    "scenarios",
    "statistics",
    "version",
];

const PROPERTIES: [&str; 2] = ["R14", "R17"];

/// Every row that reads an input marked `store` carries these four assumptions.
pub const STORE: [&str; 4] = [
    "store-qualification",
    "store-outage",
    "store-restore",
    "store-throttle",
];

/// Every scenario outside the frame's cold class carries this assumption.
const WARM: &str = "host-loss-keeps-volume";

/// Every scenario of the frame's cold class carries this assumption.
const COLD: &str = "actual-volume-loss";

/// An `at` value names an input of one of these kinds.
const AT: [&str; 3] = ["envelope", "structural", "owner"];

/// A row's `level` is one of these.
pub const LEVELS: [&str; 2] = ["host", "shared"];

const RESOURCES: [&str; 15] = [
    "attachments",
    "census",
    "cpu",
    "extents",
    "io-share",
    "iops",
    "journal",
    "link",
    "quota",
    "ram",
    "stage",
    "store",
    "volume-bandwidth",
    "volume-bytes",
    "volume-iops",
];

/// Every row requires all keys of [`ROW_KEYS`] and permits the keys of [`ROW_OPTIONAL`] beside
/// them.
const ROW_KEYS: [&str; 5] = ["level", "meaning", "resource", "unit", "value"];

/// `assumptions` lists worksheet assumption names; `life` names the owner duration over which a
/// ratio row's occupancy accrues.
const ROW_OPTIONAL: [&str; 2] = ["assumptions", "life"];

/// A refusal lists these keys in code point order.
const SCENARIO_KEYS: [&str; 6] = [
    "assumptions",
    "capacity",
    "class",
    "quantile",
    "steps",
    "trigger",
];

/// `check` returns the worksheet's open items: one for each scenario whose `quantile` is `null`, in
/// the scenarios' document order, then one for each owner input with value `null`, each handoff
/// input, and each envelope input that the frame's envelope sets to `null`, in the inputs' document
/// order. `records` supplies the committed records for the worksheet's pins and the frame's rules.
/// `check` compares the pins with `records` and reads the frame record's members as they stand;
/// `measurement_frame::check` validates the records.
///
/// `check` passes `sources`, `constants` and `counts` to [`check_input`] for each input, so one
/// `Sources` and one `Constants` for the checkout's root serve the whole check. The root of
/// `sources` is the checkout's absolute, resolved path, and `constants` is fresh or bound to that
/// root and to the blob limit of `sources`. The structural rule can start Git, Cargo to build the
/// lister, and the lister; each of these children runs under the limit of `sources`,
/// and [`tracked`](crate::measurement_frame::tracked) refuses a Git listing that passes it.
/// While the call runs, the caller keeps the conditions of [`check_input`]: the call is each
/// child's only waiter until the call reaps the child, SIGCHLD stays at its default disposition or
/// at a handler without `SA_NOCLDWAIT`, and SIGPIPE stays ignored.
///
/// `worksheet` and the frame record nest at most [`json::MAX_DEPTH`](crate::json::MAX_DEPTH)
/// levels, the JSON reader's limit, which a worksheet from [`load`] keeps: a fault's sentence writes
/// an offending array or object by [`repr`], and the floor rule's refusal writes an owner input's
/// `floor` by [`str_of`], which writes an array or an object as [`repr`] does; [`repr`] recurses
/// once for each level of a value's nesting.
///
/// # Errors
///
/// A broken rule returns the refusal `malformed` makes from its sentence, and [`repr`] writes each
/// list in that sentence. `check` returns a fault for an array or an object where a rule looks the
/// value up in a set or a table: a row's `resource`, a member of a row's or a scenario's
/// `assumptions`, a scenario's `class` or `quantile`, a member of a step's `rows`, a step's `ratio`
/// and a member of `capacity`. The refusals and faults of [`check_input`], [`pin`] and [`names`]
/// pass through.
pub fn check(
    worksheet: &Value,
    records: &Records,
    sources: &mut Sources,
    constants: &mut Constants,
    counts: &[&str],
) -> Result<Vec<Text>, Refusal> {
    let tables = tables(worksheet, records)?;
    for (name, entry) in tables.inputs.iter() {
        check_input(name, entry, tables.frame, sources, constants, counts)?;
    }
    for (name, entry) in tables.inputs.iter() {
        let entry = object(name, entry)?;
        measured_at(&tables, name, entry)?;
        floor(&tables, name, entry)?;
    }
    let rows = row_reads(&tables)?;
    let mut cover = Cover::default();
    let mut open = Vec::new();
    for (name, scenario) in tables.scenarios.iter() {
        if scenario_check(&tables, &rows, name, scenario, &mut cover)? {
            open.push(text!("scenario ", name, " records no quantile"));
        }
    }
    cover.check(&tables)?;
    for (name, entry) in tables.inputs.iter() {
        if let Some(item) = open_item(&tables, name, object(name, entry)?)? {
            open.push(item);
        }
    }
    Ok(open)
}

/// # Errors
///
/// The refusals of [`read_file`] and [`parse`] pass through, each naming `sizing worksheet`; a
/// refusal of [`read_file`] also names the path as `form` writes it.
pub fn load(path: &Path, form: Form) -> Result<Value, Refusal> {
    let what = Text::from("sizing worksheet");
    parse(&read_file(path, form, &what, None)?, &what)
}

type Index<'w> = HashMap<&'w Text, &'w Value>;

struct Tables<'w> {
    assumptions: &'w Object,
    /// The assumptions' names, built at the first lookup of an assumption's name.
    assumed: OnceCell<HashSet<&'w Text>>,
    inputs: &'w Object,
    /// The inputs by name, built at the first lookup of an input by its name.
    input_index: OnceCell<Index<'w>>,
    rows: &'w Object,
    scenarios: &'w Object,
    frame: &'w Value,
}

impl<'w> Tables<'w> {
    fn input_index(&self) -> &Index<'w> {
        self.input_index.get_or_init(|| {
            self.inputs
                .iter()
                .map(|(name, input)| (name, input))
                .collect()
        })
    }

    /// # Errors
    ///
    /// `input` returns a fault where the worksheet holds no input `name` or the input is no object.
    fn input(&self, name: &Text) -> Result<&'w Object, Refusal> {
        match self.input_index().get(name) {
            Some(entry) => object(name, entry),
            None => Err(Refusal::fault(text!("the worksheet holds no input ", name))),
        }
    }

    /// `lookup` returns the input that `value` names, under the worksheet's own text of its name,
    /// or `None` where `value` is no text or names no input.
    ///
    /// # Errors
    ///
    /// `lookup` returns a fault where the input it names is no object.
    fn lookup(&self, value: &Value) -> Result<Option<(&'w Text, &'w Object)>, Refusal> {
        let Value::String(name) = value else {
            return Ok(None);
        };
        match self.input_index().get_key_value(name) {
            Some((name, entry)) => Ok(Some((*name, object(name, entry)?))),
            None => Ok(None),
        }
    }

    fn assumes(&self, name: &Text) -> bool {
        self.assumed
            .get_or_init(|| self.assumptions.iter().map(|(name, _)| name).collect())
            .contains(name)
    }
}

fn object<'v>(name: &Text, entry: &'v Value) -> Result<&'v Object, Refusal> {
    match entry {
        Value::Object(entry) => Ok(entry),
        _ => Err(Refusal::fault(text!("input ", name, " is no object"))),
    }
}

/// The holder of a member a rule reads. A fault's sentence writes it as its kind, a space and its
/// name.
#[derive(Clone, Copy)]
struct Subject<'a>(&'static str, &'a Text);

impl Piece for Subject<'_> {
    fn push_to(&self, text: &mut Text) {
        text.push_str(self.0);
        text.push_str(" ");
        text.push_text(self.1);
    }
}

fn tables<'w>(worksheet: &'w Value, records: &'w Records) -> Result<Tables<'w>, Refusal> {
    let one = Integer::from(1_u64);
    let keyed = match worksheet {
        Value::Object(members)
            if keys_are(members, &KEYS)
                && spells(members.get("record"), &["sizing"])
                && members
                    .get("version")
                    .is_some_and(|version| integer(version, Some(&one), None)) =>
        {
            members
        }
        _ => return refused(text!("the worksheet keys are not ", listed(&KEYS))),
    };
    for pinned in PINNED {
        let kind = RecordKind::ALL
            .into_iter()
            .find(|kind| kind.name() == pinned)
            .ok_or_else(|| Refusal::fault(text!("no record kind is named ", pinned)))?;
        if !equal(key(THE_WORKSHEET, keyed, pinned)?, &pin(records, kind)?) {
            return refused(text!(
                "the worksheet pins another ",
                pinned,
                " than the committed one"
            ));
        }
    }
    if !matches!(key(THE_WORKSHEET, keyed, "properties")?, Value::Object(properties) if keys_are(properties, &PROPERTIES))
    {
        return refused(text!(
            "the property map does not name ",
            listed(&PROPERTIES)
        ));
    }
    let assumptions = match key(THE_WORKSHEET, keyed, "assumptions")? {
        Value::Object(assumptions)
            if STORE
                .iter()
                .chain(&[WARM, COLD])
                .all(|key| assumptions.get(key).is_some())
                && assumptions.iter().all(|(_, value)| is_text(value)) =>
        {
            assumptions
        }
        _ => {
            return refused(Text::from(
                "the assumptions omit a store, host-loss or volume-loss text",
            ));
        }
    };
    let label = COLUMNS
        .iter()
        .find_map(|(column, label)| (*column == "store").then_some(*label))
        .ok_or_else(|| Refusal::fault(Text::from("the frame's columns hold no store label")))?;
    if !equal(
        key("the assumptions table", assumptions, "store-qualification")?,
        &Value::String(Text::from(label)),
    ) {
        return refused(Text::from(
            "the store-qualification assumption is not the frame's store column label",
        ));
    }
    let (Value::Object(inputs), Value::Object(rows), Value::Object(scenarios)) = (
        key(THE_WORKSHEET, keyed, "inputs")?,
        key(THE_WORKSHEET, keyed, "rows")?,
        key(THE_WORKSHEET, keyed, "scenarios")?,
    ) else {
        return refused(Text::from("the inputs, rows or scenarios are no objects"));
    };
    Ok(Tables {
        assumptions,
        assumed: OnceCell::new(),
        inputs,
        input_index: OnceCell::new(),
        rows,
        scenarios,
        frame: records.get(RecordKind::Frame).document(),
    })
}

/// `measured_at` holds each value of the input's `at` to the name of an input whose kind is one of
/// [`AT`]. It runs behind [`check_input`], which refuses a measured input whose `at` is present
/// and no object, so `measured_at` reads the values of an object alone.
fn measured_at(tables: &Tables<'_>, name: &Text, entry: &Object) -> Result<(), Refusal> {
    let Some(Value::Object(at)) = entry.get("at") else {
        return Ok(());
    };
    for (_, at) in at.iter() {
        let kind = tables.lookup(at)?.and_then(|(_, input)| input.get("kind"));
        if !spells(kind, &AT) {
            return refused(text!(
                "input ",
                name,
                " is measured at no ",
                AT.join("/"),
                " input"
            ));
        }
    }
    Ok(())
}

fn floor(tables: &Tables<'_>, name: &Text, entry: &Object) -> Result<(), Refusal> {
    let Some(floor) = entry.get("floor") else {
        return Ok(());
    };
    let low = tables.lookup(floor)?;
    let subject = Subject("input", name);
    let unit = key(subject, entry, "unit")?;
    let held = match low {
        Some((low_name, low))
            if spells(low.get("kind"), &["structural"])
                && low.get("unit").is_some_and(|low| equal(low, unit)) =>
        {
            let value = key(subject, entry, "value")?;
            *value == Value::Null
                || at_least(name, value, key(Subject("input", low_name), low, "value")?)?
        }
        _ => false,
    };
    if held {
        return Ok(());
    }
    refused(text!(
        "owner input ",
        name,
        " is below its floor ",
        str_of(floor),
        " or names no structural input of its unit"
    ))
}

/// `at_least` is `value >= low` over exact values: [`less`] or [`equal`], so an integer and a
/// double compare without rounding.
///
/// # Errors
///
/// `at_least` returns a fault where [`less`] cannot order the two values.
fn at_least(name: &Text, value: &Value, low: &Value) -> Result<bool, Refusal> {
    match less(low, value) {
        Some(below) => Ok(below || equal(value, low)),
        None => Err(Refusal::fault(text!(
            "owner input ",
            name,
            " holds the value ",
            repr(value),
            ", which orders against no floor value ",
            repr(low)
        ))),
    }
}

/// A row that keeps the rows' rules, with the names of the inputs its expression reads.
struct Row<'w> {
    members: &'w Object,
    reads: BTreeSet<Text>,
}

type Rows<'w> = HashMap<&'w Text, Row<'w>>;

/// `of_unit` holds where each member of `listed` is a text that names a row of `rows` whose
/// `unit` is `unit`.
///
/// # Errors
///
/// `of_unit` returns a fault naming `what` if the first member that fails the row test is an array
/// or object.
fn of_unit(
    rows: &Rows<'_>,
    subject: Subject<'_>,
    what: &str,
    unit: &str,
    listed: &[Value],
) -> Result<bool, Refusal> {
    for row in listed {
        hashable(subject, what, row)?;
        let held = matches!(row, Value::String(name)
            if rows.get(name).is_some_and(|row| spells(row.members.get("unit"), &[unit])));
        if !held {
            return Ok(false);
        }
    }
    Ok(true)
}

fn row_reads<'w>(tables: &Tables<'w>) -> Result<Rows<'w>, Refusal> {
    let mut rows = Rows::new();
    for (name, row) in tables.rows.iter() {
        let Some((row, value)) = shaped(name, row)? else {
            return refused(text!("row ", name, " breaks the row shape"));
        };
        let read = names(value)?;
        let missing: Vec<&Text> = read
            .iter()
            .filter(|input| !tables.input_index().contains_key(input))
            .collect();
        if !missing.is_empty() {
            return refused(text!(
                "row ",
                name,
                " reads undeclared inputs ",
                listed_texts(missing)
            ));
        }
        let held = match row.get("assumptions") {
            None => &[] as &[Value],
            Some(Value::Array(held)) if known(tables, Subject("row", name), held)? => {
                held.as_slice()
            }
            Some(_) => return refused(text!("row ", name, " names an unknown assumption")),
        };
        if any_marked(tables, &read, "store")?
            && !STORE
                .iter()
                .all(|store| held.iter().any(|held| spells(Some(held), &[store])))
        {
            return refused(text!(
                "row ",
                name,
                " reads a store input without every store assumption ",
                listed(&STORE)
            ));
        }
        if spells(row.get("resource"), &["ram"]) && any_marked(tables, &read, "persisted")? {
            return refused(text!(
                "row ",
                name,
                " sizes RAM from persisted extent rows, which are no runtime memory estimate"
            ));
        }
        if let Some(life) = row.get("life")
            && !lasting(tables, row, &read, life)?
        {
            return refused(text!(
                "row ",
                name,
                " names as its life no owner input in s that its ratio reads"
            ));
        }
        if let Some(life) = row.get("life")
            && spent(tables, life)?
        {
            return refused(text!(
                "row ",
                name,
                " names a life whose recorded value is not above zero"
            ));
        }
        rows.insert(
            name,
            Row {
                members: row,
                reads: read,
            },
        );
    }
    Ok(rows)
}

/// `shaped` returns the row and its expression where `row` is an object of the keys of
/// [`ROW_KEYS`], with the keys of [`ROW_OPTIONAL`] as the only optional keys, a `level` of
/// [`LEVELS`], a `resource` of [`RESOURCES`], a `unit` of `s` or `ratio`, a non-empty text as
/// `meaning` and a text as `value`.
///
/// # Errors
///
/// `shaped` returns a fault where the keys and the `level` hold and `resource` is an array or an
/// object.
fn shaped<'r>(name: &Text, row: &'r Value) -> Result<Option<(&'r Object, &'r Text)>, Refusal> {
    let Value::Object(row) = row else {
        return Ok(None);
    };
    let keyed = ROW_KEYS.iter().all(|key| row.get(key).is_some())
        && row.iter().all(|(key, _)| {
            ROW_OPTIONAL.iter().any(|optional| *key == *optional)
                || ROW_KEYS.iter().any(|row_key| *key == *row_key)
        });
    if !keyed || !spells(row.get("level"), &LEVELS) {
        return Ok(None);
    }
    let subject = Subject("row", name);
    let resource = key(subject, row, "resource")?;
    hashable(subject, "its resource", resource)?;
    if !spells(Some(resource), &RESOURCES)
        || !spells(row.get("unit"), &["s", "ratio"])
        || !row.get("meaning").is_some_and(is_text)
    {
        return Ok(None);
    }
    match row.get("value") {
        Some(Value::String(value)) => Ok(Some((row, value))),
        _ => Ok(None),
    }
}

/// `lasting` holds for a `ratio` row whose `life` names an owner input of unit `s` among `read`,
/// the inputs the row's expression reads.
///
/// # Errors
///
/// `lasting` returns the fault of [`Tables::lookup`].
fn lasting(
    tables: &Tables<'_>,
    row: &Object,
    read: &BTreeSet<Text>,
    life: &Value,
) -> Result<bool, Refusal> {
    let Some((name, input)) = tables.lookup(life)? else {
        return Ok(false);
    };
    Ok(spells(row.get("unit"), &["ratio"])
        && read.contains(name)
        && spells(input.get("kind"), &["owner"])
        && spells(input.get("unit"), &["s"]))
}

fn spent(tables: &Tables<'_>, life: &Value) -> Result<bool, Refusal> {
    let Some((_, input)) = tables.lookup(life)? else {
        return Ok(false);
    };
    let zero = Value::Integer(Integer::from(0_u64));
    Ok(match input.get("value") {
        None | Some(Value::Null) => false,
        Some(value) => less(&zero, value) != Some(true),
    })
}

/// `known` holds where every member of `held` is a text that names an assumption of the worksheet.
///
/// # Errors
///
/// `known` returns a fault for the first array or object in `held` before it tests any name.
fn known(tables: &Tables<'_>, subject: Subject<'_>, held: &[Value]) -> Result<bool, Refusal> {
    for member in held {
        hashable(subject, "an assumption", member)?;
    }
    Ok(held
        .iter()
        .all(|member| matches!(member, Value::String(member) if tables.assumes(member))))
}

fn any_marked(tables: &Tables<'_>, read: &BTreeSet<Text>, mark: &str) -> Result<bool, Refusal> {
    for input in read {
        if tables.input(input)?.get(mark).is_some_and(truthy) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `Cover` gathers, across the scenarios, the rows they place, the inputs they read and, for each
/// row, whether it serves a scenario of the frame's cold class, another class, or both.
#[derive(Default)]
struct Cover {
    placed: BTreeSet<Text>,
    used: BTreeSet<Text>,
    families: BTreeMap<Text, BTreeSet<bool>>,
}

/// `scenario_check` returns whether the scenario's `quantile` is `null`, once the scenario keeps
/// every rule, and adds its rows and inputs to `cover`. A scenario reads the inputs its rows read
/// and its steps' ratios, and the `at` inputs and `floor` of those inputs, to a depth of one.
///
/// # Errors
///
/// `scenario_check` returns the refusal of the scenario's first broken rule, and a fault for an
/// array or an object as the scenario's `class` or `quantile`, a member of a step's `rows`, a
/// step's `ratio`, or a member of the scenario's `capacity` or `assumptions`.
fn scenario_check(
    tables: &Tables<'_>,
    rows: &Rows<'_>,
    name: &Text,
    scenario: &Value,
    cover: &mut Cover,
) -> Result<bool, Refusal> {
    let scenario = match scenario {
        Value::Object(scenario) if keys_are(scenario, &SCENARIO_KEYS) => scenario,
        _ => {
            return refused(text!(
                "scenario ",
                name,
                " keys are not ",
                listed(&SCENARIO_KEYS)
            ));
        }
    };
    let subject = Subject("scenario", name);
    let class = key(subject, scenario, "class")?;
    hashable(subject, "its class", class)?;
    let classes = CLASSES.map(|(class, _)| class);
    let class_name = match class {
        Value::String(class_name)
            if spells(Some(class), &classes) && is_text(key(subject, scenario, "trigger")?) =>
        {
            class_name
        }
        _ => {
            return refused(text!(
                "scenario ",
                name,
                " names no frame class or no trigger"
            ));
        }
    };
    let quantile = key(subject, scenario, "quantile")?;
    if *quantile != Value::Null {
        hashable(subject, "its quantile", quantile)?;
        let quantiles = QUANTILES.map(|(quantile, _)| quantile);
        if !spells(Some(quantile), &quantiles) {
            return refused(text!(
                "scenario ",
                name,
                " quantile is none of ",
                listed(&quantiles)
            ));
        }
    }
    let Some(steps) = steps(rows, subject, key(subject, scenario, "steps")?)? else {
        return refused(text!(
            "scenario ",
            name,
            " has a step that is no list of time rows with an optional ratio input"
        ));
    };
    let ratios = ratios(tables, name, steps)?;
    let capacity = match key(subject, scenario, "capacity")? {
        Value::Array(capacity) if of_unit(rows, subject, "a capacity row", "ratio", capacity)? => {
            capacity
        }
        _ => {
            return refused(text!(
                "scenario ",
                name,
                " has a capacity row that is no ratio row"
            ));
        }
    };
    let cold = *class_name == FRAME_COLD;
    let carried = match key(subject, scenario, "assumptions")? {
        Value::Array(carried) if known(tables, subject, carried)? => carried,
        _ => return refused(text!("scenario ", name, " names an unknown assumption")),
    };
    let needed = if cold { COLD } else { WARM };
    if !carried
        .iter()
        .any(|carried| spells(Some(carried), &[needed]))
    {
        return refused(text!("scenario ", name, " does not carry ", needed));
    }
    let mut mine = BTreeSet::new();
    for row in steps.parts().flat_map(|(rows, _)| rows).chain(capacity) {
        mine.insert(named(subject, row)?);
    }
    let mut needs = BTreeSet::new();
    for row in &mine {
        let read = &rows
            .get(row)
            .ok_or_else(|| Refusal::fault(text!("row ", row, " holds no reads")))?
            .reads;
        needs.extend(read.iter().cloned());
        cover.families.entry(row.clone()).or_default().insert(cold);
    }
    needs.extend(ratios.into_iter().cloned());
    let mut reached = Vec::new();
    for input in &needs {
        let entry = tables.input(input)?;
        if let Some(Value::Object(at)) = entry.get("at") {
            for (_, at) in at.iter() {
                reached.push(named(subject, at)?);
            }
        }
        reached.push(match entry.get("floor") {
            Some(floor) => named(subject, floor)?,
            None => input.clone(),
        });
    }
    needs.extend(reached);
    for input in &needs {
        if let Some(bound) = tables.input(input)?.get("class")
            && !equal(bound, class)
        {
            return refused(text!(
                "scenario ",
                name,
                " of class ",
                class_name,
                " reads ",
                input,
                ", bound to ",
                str_of(bound)
            ));
        }
    }
    cover.placed.extend(mine);
    cover.used.extend(needs);
    Ok(*quantile == Value::Null)
}

/// `steps` returns the scenario's steps where they are a non-empty list of objects, each with a
/// non-empty `rows` list of rows with unit `s` and at most one other key, `ratio`.
fn steps<'s>(
    rows: &Rows<'_>,
    subject: Subject<'_>,
    steps: &'s Value,
) -> Result<Option<Steps<'s>>, Refusal> {
    let Value::Array(steps) = steps else {
        return Ok(None);
    };
    if steps.is_empty() {
        return Ok(None);
    }
    for held in steps {
        let Some((held, _)) = step(held) else {
            return Ok(None);
        };
        if held.is_empty() || !of_unit(rows, subject, "a step's row", "s", held)? {
            return Ok(None);
        }
    }
    Ok(Some(Steps(steps)))
}

/// `step` returns the rows and the ratio of a step that is an object with a list under `rows` and
/// `ratio` as its only optional key.
fn step(step: &Value) -> Option<(&[Value], Option<&Value>)> {
    let Value::Object(step) = step else {
        return None;
    };
    if !step
        .iter()
        .all(|(key, _)| *key == "rows" || *key == "ratio")
    {
        return None;
    }
    match step.get("rows") {
        Some(Value::Array(rows)) => Some((rows.as_slice(), step.get("ratio"))),
        _ => None,
    }
}

/// [`steps`] alone makes a `Steps`, so each of its members decodes by [`step`].
#[derive(Clone, Copy)]
struct Steps<'s>(&'s [Value]);

impl<'s> Steps<'s> {
    fn parts(self) -> impl Iterator<Item = (&'s [Value], Option<&'s Value>)> {
        self.0.iter().filter_map(step)
    }
}

/// `ratios` returns the names of the steps' `ratio` inputs. It checks each ratio's kind and unit in
/// step order, and then each ratio's `store`.
fn ratios<'w>(
    tables: &Tables<'w>,
    name: &Text,
    steps: Steps<'_>,
) -> Result<Vec<&'w Text>, Refusal> {
    let mut ratios = Vec::new();
    for ratio in steps.parts().filter_map(|(_, ratio)| ratio) {
        hashable(Subject("scenario", name), "a step's ratio", ratio)?;
        match tables.lookup(ratio)? {
            Some((input, entry))
                if spells(entry.get("kind"), &["measured"])
                    && spells(
                        Some(key(Subject("input", input), entry, "unit")?),
                        &["ratio"],
                    ) =>
            {
                ratios.push((input, entry));
            }
            _ => {
                return refused(text!(
                    "scenario ",
                    name,
                    " scales a step by no measured ratio input"
                ));
            }
        }
    }
    if ratios
        .iter()
        .any(|(_, entry)| entry.get("store").is_some_and(truthy))
    {
        return refused(text!(
            "scenario ",
            name,
            " scales a step by a store input, whose store assumptions no row carries"
        ));
    }
    Ok(ratios.into_iter().map(|(input, _)| input).collect())
}

impl Cover {
    fn check(&self, tables: &Tables<'_>) -> Result<(), Refusal> {
        let unplaced = absent(tables.rows, &self.placed);
        if !unplaced.is_empty() {
            return refused(text!(
                "rows ",
                listed_texts(unplaced),
                " belong to no scenario"
            ));
        }
        let unread = absent(tables.inputs, &self.used);
        if !unread.is_empty() {
            return refused(text!(
                "inputs ",
                listed_texts(unread),
                " are read by no scenario"
            ));
        }
        let mixed: Vec<&Text> = self
            .families
            .iter()
            .filter(|(_, families)| families.len() > 1)
            .map(|(row, _)| row)
            .collect();
        if !mixed.is_empty() {
            return refused(text!(
                "rows ",
                listed_texts(mixed),
                " serve both a host-loss scenario and the volume-loss control"
            ));
        }
        Ok(())
    }
}

fn absent<'o>(object: &'o Object, seen: &BTreeSet<Text>) -> BTreeSet<&'o Text> {
    object
        .iter()
        .map(|(key, _)| key)
        .filter(|key| !seen.contains(*key))
        .collect()
}

fn open_item(tables: &Tables<'_>, name: &Text, entry: &Object) -> Result<Option<Text>, Refusal> {
    let subject = Subject("input", name);
    let kind = entry.get("kind");
    if spells(kind, &["owner"]) && *key(subject, entry, "value")? == Value::Null {
        return Ok(Some(text!(
            "owner input ",
            name,
            " is unrecorded (",
            str_of(key(subject, entry, "owner")?),
            ")"
        )));
    }
    if spells(kind, &["handoff"]) {
        return Ok(Some(text!(
            "input ",
            name,
            " has no measured source: ",
            str_of(key(subject, entry, "owner")?),
            ": ",
            str_of(key(subject, entry, "draft")?)
        )));
    }
    if spells(kind, &["envelope"]) {
        let declared = match tables.frame {
            Value::Object(frame) => match frame.get("envelope") {
                Some(Value::Object(envelope)) => envelope.get_text(name),
                _ => None,
            },
            _ => None,
        }
        .ok_or_else(|| Refusal::fault(text!("the frame's envelope holds no ", name)))?;
        if *declared == Value::Null {
            return Ok(Some(text!("the frame envelope declares no ", name)));
        }
    }
    Ok(None)
}

fn refused<T>(message: Text) -> Result<T, Refusal> {
    Err(malformed(&message))
}

fn keys_are(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
}

fn spells(value: Option<&Value>, set: &[&str]) -> bool {
    matches!(value, Some(Value::String(spelled)) if set.iter().any(|member| *spelled == *member))
}

/// The subject of a fault for a member the worksheet's top level holds.
const THE_WORKSHEET: &str = "the worksheet";

/// # Errors
///
/// `key` returns the fault `<subject> holds no member <key>` where `object` holds no member `key`.
fn key<'v>(subject: impl Piece, object: &'v Object, key: &str) -> Result<&'v Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| Refusal::fault(text!(subject, " holds no member ", key)))
}

/// `hashable` returns a fault naming `what` of `subject` where `value` is an array or an object,
/// the values a set or a table of texts cannot look up.
fn hashable(subject: Subject<'_>, what: &str, value: &Value) -> Result<(), Refusal> {
    match value {
        Value::Array(_) | Value::Object(_) => Err(Refusal::fault(text!(
            subject,
            " names ",
            what,
            " by the ",
            type_name(value),
            " ",
            repr(value)
        ))),
        _ => Ok(()),
    }
}

/// An earlier rule checks that `value` names an input or a row; `named` returns that name.
fn named(subject: Subject<'_>, value: &Value) -> Result<Text, Refusal> {
    match value {
        Value::String(name) => Ok(name.clone()),
        other => Err(Refusal::fault(text!(
            subject,
            " names an input or a row by the ",
            type_name(other),
            " ",
            repr(other)
        ))),
    }
}

fn listed_texts<'t>(names: impl IntoIterator<Item = &'t Text>) -> String {
    repr(&Value::Array(
        names.into_iter().cloned().map(Value::String).collect(),
    ))
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
