//! [`check`] validates a sizing worksheet against the committed measurement records and returns the
//! worksheet's open items, or the refusal of the first rule the worksheet breaks. [`load`] reads a
//! worksheet file.
//!
//! The rules run in a fixed order: keys and pins, properties, assumptions and tables, each input,
//! each input's `at` and `floor`, each row, each scenario, and the cover of rows and inputs by the
//! scenarios. A conjunction stops at its first false part, and values compare by [`equal`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use super::{Constants, check_input, malformed, names};
use crate::hit_gate::{Form, QUANTILES, Refusal, integer, parse, read_file};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{
    CLASSES, COLD as FRAME_COLD, COLUMNS, RecordKind, Records, Sources, pin, text as is_text,
};
use crate::python::{equal, less, repr, str_of, truthy, type_name};
use crate::text::{Text, text};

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

const RESOURCES: [&str; 14] = [
    "attachments",
    "census",
    "cpu",
    "extents",
    "io-share",
    "iops",
    "link",
    "quota",
    "ram",
    "stage",
    "store",
    "volume-bandwidth",
    "volume-bytes",
    "volume-iops",
];

/// A row holds these keys and may hold `assumptions` beside them.
const ROW_KEYS: [&str; 5] = ["level", "meaning", "resource", "unit", "value"];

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
/// lister, the lister, and the Python command where a path resolves to a file whose name ends in
/// `.py`; each of these children runs under the limit of `sources`,
/// and [`tracked`](crate::measurement_frame::tracked) refuses a Git listing that passes it.
/// While the call runs, the caller keeps the conditions of [`check_input`]: the call is each
/// child's only waiter until the call reaps the child, SIGCHLD stays at its default disposition or
/// at a handler without `SA_NOCLDWAIT`, and SIGPIPE stays ignored.
///
/// `worksheet` and the frame record nest at most [`json::MAX_DEPTH`](crate::json::MAX_DEPTH)
/// levels, the JSON reader's limit, which a worksheet from [`load`] keeps: a fault's sentence writes
/// an offending array or object by [`repr`], which recurses once for each level of its nesting.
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
    for (name, _) in tables.inputs.iter() {
        let entry = tables.input(name)?;
        measured_at(&tables, name, entry)?;
        floor(&tables, name, entry)?;
    }
    let reads = row_reads(&tables)?;
    let mut cover = Cover::default();
    let mut open = Vec::new();
    for (name, scenario) in tables.scenarios.iter() {
        if scenario_check(&tables, &reads, name, scenario, &mut cover)? {
            open.push(text!("scenario ", name, " records no quantile"));
        }
    }
    cover.check(&tables)?;
    for (name, _) in tables.inputs.iter() {
        if let Some(item) = open_item(&tables, name)? {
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

struct Tables<'w> {
    assumptions: &'w Object,
    inputs: &'w Object,
    input_index: HashMap<&'w Text, &'w Value>,
    rows: &'w Object,
    row_index: HashMap<&'w Text, &'w Value>,
    scenarios: &'w Object,
    frame: &'w Value,
}

impl Tables<'_> {
    /// # Errors
    ///
    /// `input` returns a fault where the worksheet holds no input `name` or the input is no object.
    fn input(&self, name: &Text) -> Result<&Object, Refusal> {
        match self.input_index.get(name) {
            Some(Value::Object(entry)) => Ok(entry),
            Some(_) => Err(Refusal::fault(text!("input ", name, " is no object"))),
            None => Err(Refusal::fault(text!("the worksheet holds no input ", name))),
        }
    }

    /// `unit_of` holds where `name` is a text that names a row whose `unit` is `unit`.
    ///
    /// # Errors
    ///
    /// `unit_of` returns a fault where the row it names is no object.
    fn unit_of(&self, name: &Value, unit: &str) -> Result<bool, Refusal> {
        let Value::String(name) = name else {
            return Ok(false);
        };
        match self.row_index.get(name) {
            None => Ok(false),
            Some(Value::Object(row)) => Ok(spells(row.get("unit"), &[unit])),
            Some(_) => Err(Refusal::fault(text!("row ", name, " is no object"))),
        }
    }

    fn lookup(&self, value: &Value) -> Result<Option<&Object>, Refusal> {
        match value {
            Value::String(name) if self.input_index.contains_key(name) => {
                self.input(name).map(Some)
            }
            _ => Ok(None),
        }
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
        if !equal(member(keyed, pinned)?, &pin(records, kind)?) {
            return refused(text!(
                "the worksheet pins another ",
                pinned,
                " than the committed one"
            ));
        }
    }
    if !matches!(member(keyed, "properties")?, Value::Object(properties) if keys_are(properties, &PROPERTIES))
    {
        return refused(text!(
            "the property map does not name ",
            listed(&PROPERTIES)
        ));
    }
    let assumptions = match member(keyed, "assumptions")? {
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
        member(assumptions, "store-qualification")?,
        &Value::String(Text::from(label)),
    ) {
        return refused(Text::from(
            "the store-qualification assumption is not the frame's store column label",
        ));
    }
    let (Value::Object(inputs), Value::Object(rows), Value::Object(scenarios)) = (
        member(keyed, "inputs")?,
        member(keyed, "rows")?,
        member(keyed, "scenarios")?,
    ) else {
        return refused(Text::from("the inputs, rows or scenarios are no objects"));
    };
    Ok(Tables {
        assumptions,
        inputs,
        input_index: inputs.iter().map(|(name, input)| (name, input)).collect(),
        rows,
        row_index: rows.iter().map(|(name, row)| (name, row)).collect(),
        scenarios,
        frame: records.get(RecordKind::Frame).document(),
    })
}

fn measured_at(tables: &Tables<'_>, name: &Text, entry: &Object) -> Result<(), Refusal> {
    let Some(Value::Object(at)) = entry.get("at") else {
        return Ok(());
    };
    for (_, at) in at.iter() {
        let kind = tables.lookup(at)?.and_then(|input| input.get("kind"));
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
    let subject = text!("input ", name);
    let unit = key(&subject, entry, "unit")?;
    let held = match low {
        Some(low)
            if spells(low.get("kind"), &["structural"])
                && low.get("unit").is_some_and(|low| equal(low, unit)) =>
        {
            let value = key(&subject, entry, "value")?;
            *value == Value::Null
                || at_least(
                    name,
                    value,
                    key(&text!("input ", str_of(floor)), low, "value")?,
                )?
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

fn row_reads(tables: &Tables<'_>) -> Result<BTreeMap<Text, BTreeSet<Text>>, Refusal> {
    let mut reads = BTreeMap::new();
    for (name, row) in tables.rows.iter() {
        let Some((row, value)) = shaped(name, row)? else {
            return refused(text!("row ", name, " breaks the row shape"));
        };
        let read = names(value)?;
        let missing: Vec<&Text> = read
            .iter()
            .filter(|input| !tables.input_index.contains_key(input))
            .collect();
        if !missing.is_empty() {
            return refused(text!(
                "row ",
                name,
                " reads undeclared inputs ",
                listed_texts(missing)
            ));
        }
        let owner = text!("row ", name);
        let held = match row.get("assumptions") {
            None => &[] as &[Value],
            Some(Value::Array(held)) if known(tables, &owner, held)? => held.as_slice(),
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
        reads.insert(name.clone(), read);
    }
    Ok(reads)
}

/// `shaped` returns the row and its expression where `row` is an object of the keys of
/// [`ROW_KEYS`], with `assumptions` as the only optional key, a `level` of [`LEVELS`], a
/// `resource` of [`RESOURCES`], a `unit` of `s` or `ratio`, a non-empty text as `meaning` and a
/// text as `value`.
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
            *key == "assumptions" || ROW_KEYS.iter().any(|row_key| *key == *row_key)
        });
    if !keyed || !spells(row.get("level"), &LEVELS) {
        return Ok(None);
    }
    let subject = text!("row ", name);
    let resource = key(&subject, row, "resource")?;
    hashable(&subject, "its resource", resource)?;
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

/// `known` holds where every member of `held` is a text that names an assumption of the worksheet.
///
/// # Errors
///
/// `known` returns a fault for the first array or object in `held` before it tests any name.
fn known(tables: &Tables<'_>, owner: &Text, held: &[Value]) -> Result<bool, Refusal> {
    for member in held {
        hashable(owner, "an assumption", member)?;
    }
    Ok(held.iter().all(|member| {
        matches!(member, Value::String(member) if tables.assumptions.get_text(member).is_some())
    }))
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
    reads: &BTreeMap<Text, BTreeSet<Text>>,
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
    let owner = text!("scenario ", name);
    let class = key(&owner, scenario, "class")?;
    hashable(&owner, "its class", class)?;
    let classes = CLASSES.map(|(class, _)| class);
    let class_name = match class {
        Value::String(class_name)
            if spells(Some(class), &classes) && is_text(key(&owner, scenario, "trigger")?) =>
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
    let quantile = key(&owner, scenario, "quantile")?;
    if *quantile != Value::Null {
        hashable(&owner, "its quantile", quantile)?;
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
    let Some(steps) = steps(tables, &owner, key(&owner, scenario, "steps")?)? else {
        return refused(text!(
            "scenario ",
            name,
            " has a step that is no list of time rows with an optional ratio input"
        ));
    };
    let ratios = ratios(tables, name, &steps)?;
    let capacity = match key(&owner, scenario, "capacity")? {
        Value::Array(capacity) if ratio_rows(tables, &owner, capacity)? => capacity,
        _ => {
            return refused(text!(
                "scenario ",
                name,
                " has a capacity row that is no ratio row"
            ));
        }
    };
    let cold = *class_name == FRAME_COLD;
    let carried = match key(&owner, scenario, "assumptions")? {
        Value::Array(carried) if known(tables, &owner, carried)? => carried,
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
    for row in steps
        .iter()
        .flat_map(|(rows, _)| rows.iter())
        .chain(capacity)
    {
        mine.insert(named(&owner, row)?);
    }
    let mut needs = BTreeSet::new();
    for row in &mine {
        let read = reads
            .get(row)
            .ok_or_else(|| Refusal::fault(text!("row ", row, " holds no reads")))?;
        needs.extend(read.iter().cloned());
        cover.families.entry(row.clone()).or_default().insert(cold);
    }
    needs.extend(ratios);
    let mut reached = Vec::new();
    for input in &needs {
        let entry = tables.input(input)?;
        if let Some(Value::Object(at)) = entry.get("at") {
            for (_, at) in at.iter() {
                reached.push(named(&owner, at)?);
            }
        }
        reached.push(match entry.get("floor") {
            Some(floor) => named(&owner, floor)?,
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

type Step<'s> = (&'s [Value], Option<&'s Value>);

fn steps<'s>(
    tables: &Tables<'_>,
    owner: &Text,
    steps: &'s Value,
) -> Result<Option<Vec<Step<'s>>>, Refusal> {
    let Value::Array(steps) = steps else {
        return Ok(None);
    };
    if steps.is_empty() {
        return Ok(None);
    }
    let mut parts = Vec::new();
    for step in steps {
        let Value::Object(step) = step else {
            return Ok(None);
        };
        if !step
            .iter()
            .all(|(key, _)| *key == "rows" || *key == "ratio")
        {
            return Ok(None);
        }
        let Some(Value::Array(rows)) = step.get("rows") else {
            return Ok(None);
        };
        if rows.is_empty() {
            return Ok(None);
        }
        for row in rows {
            hashable(owner, "a step's row", row)?;
            if !tables.unit_of(row, "s")? {
                return Ok(None);
            }
        }
        parts.push((rows.as_slice(), step.get("ratio")));
    }
    Ok(Some(parts))
}

/// `ratios` returns the names of the steps' `ratio` inputs. It checks each ratio's kind and unit in
/// step order, and then each ratio's `store`.
fn ratios(tables: &Tables<'_>, name: &Text, steps: &[Step<'_>]) -> Result<Vec<Text>, Refusal> {
    let owner = text!("scenario ", name);
    let mut ratios = Vec::new();
    for ratio in steps.iter().filter_map(|(_, ratio)| *ratio) {
        hashable(&owner, "a step's ratio", ratio)?;
        let measured = match tables.lookup(ratio)? {
            Some(input) => {
                spells(input.get("kind"), &["measured"])
                    && spells(
                        Some(key(&text!("input ", str_of(ratio)), input, "unit")?),
                        &["ratio"],
                    )
            }
            None => false,
        };
        if !measured {
            return refused(text!(
                "scenario ",
                name,
                " scales a step by no measured ratio input"
            ));
        }
        ratios.push(named(&owner, ratio)?);
    }
    for ratio in &ratios {
        if tables.input(ratio)?.get("store").is_some_and(truthy) {
            return refused(text!(
                "scenario ",
                name,
                " scales a step by a store input, whose store assumptions no row carries"
            ));
        }
    }
    Ok(ratios)
}

fn ratio_rows(tables: &Tables<'_>, owner: &Text, capacity: &[Value]) -> Result<bool, Refusal> {
    for row in capacity {
        hashable(owner, "a capacity row", row)?;
        if !tables.unit_of(row, "ratio")? {
            return Ok(false);
        }
    }
    Ok(true)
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

fn open_item(tables: &Tables<'_>, name: &Text) -> Result<Option<Text>, Refusal> {
    let entry = tables.input(name)?;
    let subject = text!("input ", name);
    let kind = entry.get("kind");
    if spells(kind, &["owner"]) && *key(&subject, entry, "value")? == Value::Null {
        return Ok(Some(text!(
            "owner input ",
            name,
            " is unrecorded (",
            str_of(key(&subject, entry, "owner")?),
            ")"
        )));
    }
    if spells(kind, &["handoff"]) {
        return Ok(Some(text!(
            "input ",
            name,
            " has no measured source: ",
            str_of(key(&subject, entry, "owner")?),
            ": ",
            str_of(key(&subject, entry, "draft")?)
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

fn member<'v>(object: &'v Object, key: &str) -> Result<&'v Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| Refusal::fault(text!("the worksheet holds no member ", key)))
}

fn key<'v>(subject: &Text, object: &'v Object, key: &str) -> Result<&'v Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| Refusal::fault(text!(subject, " holds no member ", key)))
}

/// `hashable` returns a fault naming `what` of `owner` where `value` is an array or an object, the
/// values a set or a table of texts cannot look up.
fn hashable(owner: &Text, what: &str, value: &Value) -> Result<(), Refusal> {
    match value {
        Value::Array(_) | Value::Object(_) => Err(Refusal::fault(text!(
            owner,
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
fn named(owner: &Text, value: &Value) -> Result<Text, Refusal> {
    match value {
        Value::String(name) => Ok(name.clone()),
        other => Err(Refusal::fault(text!(
            owner,
            " names an input or a row by the ",
            type_name(other),
            " ",
            repr(other)
        ))),
    }
}

fn listed(names: &[&str]) -> String {
    listed_texts(
        names
            .iter()
            .map(|name| Text::from(*name))
            .collect::<Vec<_>>()
            .iter(),
    )
}

fn listed_texts<'t>(names: impl IntoIterator<Item = &'t Text>) -> String {
    repr(&Value::Array(
        names.into_iter().cloned().map(Value::String).collect(),
    ))
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
