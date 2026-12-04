//! This module turns a readiness judgment's graded items into what the receipt reports beside them:
//! each class row's cells by evidence kind, the exception register, the recommended verdict with its
//! reasons, the lifted gates the graded evidence contradicts, and the last day the recommendation
//! stands. Every error here is a [`Refusal::fault`] for arguments that the rules cannot read. The
//! module compares the date texts of the input files by code point.

use std::collections::BTreeSet;

use super::{
    CELL_GRADES, DELEGATE, EXCEPTION_KEYS, GAMEDAY, KINDS, REAL_PATH, RESOLVED, acceptance_cell,
    acceptance_stop, dated, dated_source, filled, same_person, worst,
};
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::measurement_frame::text as nonempty;
use crate::python;
use crate::text::{Text, text};

/// The largest day number: the last day of the year 9999.
const LAST_DAY: i64 = 3_652_059;

/// The day number at which the count of [`civil_days`] is zero.
const EPOCH_DAY: i64 = 719_163;

/// The microseconds of one day, the unit in which [`aged`] counts a float age.
const DAY_MICROSECONDS: i64 = 86_400_000_000;

const AN_ITEM: &str = "an item";
const THE_RECORD: &str = "the record";
const AN_EXCEPTION: &str = "an exception";
const A_CLASS_ROW: &str = "a class row";
const THE_EVIDENCE: &str = "the evidence";

fn fault(sentence: &str) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

fn field<'a>(value: &'a Value, key: &str, holder: &str) -> Result<&'a Value, Refusal> {
    match value {
        Value::Object(object) => member(object, key, holder),
        _ => Err(no_object(&Text::from(key), holder)),
    }
}

fn keyed<'a>(value: &'a Value, key: &Text, holder: &str) -> Result<&'a Value, Refusal> {
    match value {
        Value::Object(object) => object.get_text(key).ok_or_else(|| absent(key, holder)),
        _ => Err(no_object(key, holder)),
    }
}

fn got<'a>(value: &'a Value, key: &str, holder: &str) -> Result<Option<&'a Value>, Refusal> {
    match value {
        Value::Object(object) => Ok(object.get(key)),
        _ => Err(no_object(&Text::from(key), holder)),
    }
}

fn absent(key: &Text, holder: &str) -> Refusal {
    Refusal::fault(text!(holder, " holds no member ", key.repr()))
}

fn no_object(key: &Text, holder: &str) -> Refusal {
    Refusal::fault(text!(
        holder,
        " is no object, so its member ",
        key.repr(),
        " is unread"
    ))
}

fn is(value: &Value, expected: &str) -> bool {
    matches!(value, Value::String(found) if *found == expected)
}

fn resolved(grade: &Value) -> bool {
    RESOLVED.iter().any(|name| is(grade, name))
}

fn listed<'a>(texts: impl IntoIterator<Item = &'a Text>) -> String {
    python::repr(&Value::Array(
        texts.into_iter().cloned().map(Value::String).collect(),
    ))
}

fn iterated<'a>(value: &'a Value, what: &str) -> Result<std::borrow::Cow<'a, [Value]>, Refusal> {
    python::iterated(value).ok_or_else(|| {
        Refusal::fault(text!(
            what,
            " are a number, a boolean or null, so they are not iterated"
        ))
    })
}

/// `day_number` counts `YYYY-MM-DD` dates from the first day of the year 1, which is day 1, and
/// returns `None` where [`dated`] rejects the text.
pub(super) fn day_number(date: &Text) -> Option<i64> {
    if !dated(&Value::String(date.clone())) {
        return None;
    }
    // `dated` holds only for a `YYYY-MM-DD` text of ASCII digits, so each `?` below finds its part.
    let date = date.to_str()?;
    let part = |at: std::ops::Range<usize>| date.get(at).and_then(|part| part.parse::<i64>().ok());
    let (year, month, day) = (part(0..4)?, part(5..7)?, part(8..10)?);
    Some(civil_days(year, month, day) + EPOCH_DAY)
}

/// `date_of` inverts [`day_number`], returning a `YYYY-MM-DD` date for `day` in `1..=LAST_DAY` and
/// `None` otherwise.
pub(super) fn date_of(day: i64) -> Option<Text> {
    if !(1..=LAST_DAY).contains(&day) {
        return None;
    }
    let (year, month, day) = civil_date(day - EPOCH_DAY);
    Some(Text::from(format!("{year:04}-{month:02}-{day:02}")))
}

/// `civil_days` counts proleptic Gregorian days from the epoch identified by [`EPOCH_DAY`], using
/// eras of 400 years that start on 1 March (Hinnant, *chrono-Compatible Low-Level Date Algorithms*,
/// `days_from_civil`).
fn civil_days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// `civil_date` converts a day offset from the epoch identified by [`EPOCH_DAY`] to `(year, month,
/// day)` (Hinnant, *chrono-Compatible Low-Level Date Algorithms*, `civil_from_days`).
fn civil_date(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn member<'a>(object: &'a Object, key: &str, holder: &str) -> Result<&'a Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| absent(&Text::from(key), holder))
}

fn grade_text(grade: &Value) -> Result<Text, Refusal> {
    match grade {
        Value::String(grade) => Ok(grade.clone()),
        _ => Err(fault("a grade is no text, so it stands outside ORDER")),
    }
}

/// `class_cells` maps each class row of `record`, in its order, to a cell for each kind of [`KINDS`].
/// An excluded kind's cell holds grade `EXCLUDED` and the exclusion's reason. Otherwise the cell
/// holds the [`worst`] grade of the kind's citations and the citations in row order. The cell also
/// includes two lists, each only when nonempty: `ungraded` (citations that produce zero grades and
/// count as `MISSING`: a citation of a source that grades zero items, or an acceptance citation
/// under which the acceptance record cites zero columns) and `unjudged` (the cited items marked
/// `unjudged`). A citation that opens with [`DELEGATE`] and a colon grades each column that
/// `ev.acceptance_record` cites for the class and kind: a text column using [`acceptance_cell`], and
/// a column of another type with the grade that [`acceptance_stop`] gives. Any other citation
/// grades each item of that source, class and kind. A row delegated to [`DELEGATE`] adds
/// `acceptance_verdict`: the grade and reason of [`acceptance_stop`], or the grade that
/// [`CELL_GRADES`] assigns to the receipt's class verdict, defaulting to `UNVERIFIED`. `record`,
/// `items` and `ev` nest within [`crate::json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `class_cells` returns a `Refusal` if the record's `classes` is no object, if a required field is
/// missing or a field lookup encounters a non-object, if an exclusion list or text holds the kind,
/// or if the excluded kinds are a number, a Boolean or null. It returns one if the grade of an item
/// that a citation selects, or of an acceptance cell, falls outside `ORDER`. `class_cells` reads
/// citations only for the kinds that remain after a row's exclusions. It returns a `Refusal` if
/// those citations are non-iterable or a citation has a non-text type. `class_cells` reads columns
/// only for citations that start with [`DELEGATE`] and a colon. It returns a `Refusal` if those
/// columns are non-iterable, whatever [`acceptance_stop`] returns, or if a column has a non-text
/// type while [`acceptance_stop`] returns `None`. `class_cells` reads the class verdict only for
/// rows delegated to [`DELEGATE`] when [`acceptance_stop`] returns `None`. It returns a `Refusal`
/// if that verdict is a list or an object. It passes on each fault of [`acceptance_cell`],
/// [`acceptance_stop`] and [`worst`].
pub fn class_cells(
    record: &Object,
    items: &Object,
    ev: &Object,
    revision: &Text,
) -> Result<Object, Refusal> {
    let Value::Object(classes) = member(record, "classes", THE_RECORD)? else {
        return Err(fault("the record's classes are no object"));
    };
    let mut cells = Object::new();
    for (name, class) in classes.iter() {
        let mut row = Object::new();
        for kind in KINDS {
            let excluded = field(class, "excluded", A_CLASS_ROW)?;
            if let Some(exclusion) = exclusion(excluded, kind)? {
                let mut cell = Object::new();
                cell.insert("grade", Value::String(Text::from("EXCLUDED")));
                let reason = field(exclusion, "reason", "an exclusion")?;
                cell.insert("reason", reason.clone());
                row.insert(kind, Value::Object(cell));
            } else {
                let cell = cell(class, name, kind, items, ev, revision)?;
                row.insert(kind, Value::Object(cell));
            }
        }
        if is(field(class, "delegated", A_CLASS_ROW)?, DELEGATE) {
            let verdict = class_verdict(ev, name, revision)?;
            row.insert("acceptance_verdict", Value::Object(verdict));
        }
        cells.insert(name.clone(), Value::Object(row));
    }
    Ok(cells)
}

/// For an object, `exclusion` returns `Ok(Some(value))` for a matching key and `Ok(None)` for a
/// missing key. For an array or string, `exclusion` returns `Err` if an array element matches `kind`
/// or the string contains `kind` as a substring; otherwise it returns `Ok(None)`. For a number, a
/// Boolean or null, `exclusion` returns `Err`.
fn exclusion<'a>(excluded: &'a Value, kind: &str) -> Result<Option<&'a Value>, Refusal> {
    let held = match excluded {
        Value::Object(excluded) => return Ok(excluded.get(kind)),
        Value::Array(names) => names.iter().any(|name| is(name, kind)),
        Value::String(names) => names.contains(&Text::from(kind)),
        _ => return Err(fault("a class row's excluded kinds are no container")),
    };
    if held {
        return Err(Refusal::fault(text!(
            "the excluded kind ",
            Text::from(kind).repr(),
            " is read from a list or a text"
        )));
    }
    Ok(None)
}

fn cell(
    class: &Value,
    name: &Text,
    kind: &str,
    items: &Object,
    ev: &Object,
    revision: &Text,
) -> Result<Object, Refusal> {
    let none = Value::Array(Vec::new());
    let evidence = field(class, "evidence", A_CLASS_ROW)?;
    let citations = got(evidence, kind, "a class row's evidence")?.unwrap_or(&none);
    let delegated = Text::from(format!("{DELEGATE}:"));
    let (mut grades, mut ungraded, mut unjudged) = (Vec::new(), Vec::new(), Vec::new());
    for cite in iterated(citations, "a class row's citations")?.iter() {
        let Value::String(cite) = cite else {
            return Err(fault("a citation is no text"));
        };
        let found = if cite.starts_with(&delegated) {
            acceptance_grades(ev, name, kind, revision)?
        } else {
            item_grades(items, cite, name, kind, &mut unjudged)?
        };
        if found.is_empty() {
            grades.push(Text::from("MISSING"));
            ungraded.push(Value::String(cite.clone()));
        } else {
            grades.extend(found);
        }
    }
    let mut cell = Object::new();
    cell.insert("grade", Value::String(worst(&grades)?));
    cell.insert("citations", citations.clone());
    if !ungraded.is_empty() {
        cell.insert("ungraded", Value::Array(ungraded));
    }
    if !unjudged.is_empty() {
        cell.insert("unjudged", Value::Array(unjudged));
    }
    Ok(cell)
}

fn acceptance_grades(
    ev: &Object,
    name: &Text,
    kind: &str,
    revision: &Text,
) -> Result<Vec<Text>, Refusal> {
    let record = member(ev, "acceptance_record", THE_EVIDENCE)?;
    let classes = field(record, "classes", "the acceptance record")?;
    let class = keyed(classes, name, "the acceptance record's classes")?;
    let evidence = field(class, "evidence", "an acceptance record's class")?;
    let none = Value::Object(Object::new());
    let columns = got(evidence, kind, "an acceptance record's evidence")?.unwrap_or(&none);
    let kind = Text::from(kind);
    let mut grades = Vec::new();
    for column in iterated(columns, "an acceptance record's columns")?.iter() {
        let accepted = Some(member(ev, "acceptance", THE_EVIDENCE)?);
        // Column lookup requires a text key. A receipt's stop grade takes precedence over a
        // column-type fault.
        let graded = match column {
            Value::String(column) => acceptance_cell(accepted, name, column, &kind, revision)?,
            _ => acceptance_stop(accepted, revision)?
                .ok_or_else(|| fault("an acceptance column is no text"))?,
        };
        let grade = member(&graded, "grade", "a graded acceptance cell")?;
        grades.push(grade_text(grade)?);
    }
    Ok(grades)
}

fn item_grades(
    items: &Object,
    cite: &Text,
    name: &Text,
    kind: &str,
    unjudged: &mut Vec<Value>,
) -> Result<Vec<Text>, Refusal> {
    let mut grades = Vec::new();
    for (id, item) in items.iter() {
        let read = |key| field(item, key, AN_ITEM);
        let cited = matches!(read("source")?, Value::String(source) if source == cite)
            && matches!(read("class")?, Value::String(class) if class == name)
            && is(read("kind")?, kind);
        if cited {
            grades.push(grade_text(read("grade")?)?);
            if got(item, "unjudged", AN_ITEM)?.is_some_and(python::truthy) {
                unjudged.push(Value::String(id.clone()));
            }
        }
    }
    Ok(grades)
}

fn class_verdict(ev: &Object, name: &Text, revision: &Text) -> Result<Object, Refusal> {
    let accepted = member(ev, "acceptance", THE_EVIDENCE)?;
    let mut verdict = Object::new();
    if let Some(stopped) = acceptance_stop(Some(accepted), revision)? {
        let read = |key| member(&stopped, key, "the acceptance stop");
        let (grade, reason) = (read("grade")?.clone(), read("reason")?.clone());
        verdict.insert("grade", grade);
        verdict.insert("reason", reason);
        return Ok(verdict);
    }
    let receipt = field(accepted, "receipt", "the acceptance evidence")?;
    let classes = field(receipt, "classes", "the acceptance receipt")?;
    let class = keyed(classes, name, "the acceptance receipt's classes")?;
    let raw = field(class, "verdict", "an acceptance receipt's class")?;
    let grade = match raw {
        Value::Array(_) | Value::Object(_) => {
            return Err(fault("an acceptance class verdict is a list or an object"));
        }
        Value::String(raw) => CELL_GRADES
            .iter()
            .find(|(verdict, _)| *raw == *verdict)
            .map_or("UNVERIFIED", |(_, grade)| grade),
        _ => "UNVERIFIED",
    };
    verdict.insert("grade", Value::String(Text::from(grade)));
    let reason = text!("the acceptance class reads ", python::str_of(raw));
    verdict.insert("reason", Value::String(reason));
    Ok(verdict)
}

/// `register` returns one object per exception, in input order. Each object lists its keys from
/// [`EXCEPTION_KEYS`] in sorted order, each value where [`nonempty`] holds and null otherwise, then
/// `state`: the first of eleven rejections that holds, or `accepted`. `register` rejects an
/// exception if any key in [`EXCEPTION_KEYS`] lacks a [`filled`] string value, the exception
/// contains an extra key, [`dated`] rejects its `expiry`, or it names an item that `items` lacks, a
/// floor item or a resolved item. `register` also rejects an exception if `today` is `None`,
/// `expiry` precedes `today` in text order, or the approver differs from the record's risk authority
/// by [`python::equal`], matches the `risk_owner`, or matches a [`filled`] launch authority; the last
/// two comparisons use [`same_person`].
///
/// # Errors
///
/// `register` returns a `Refusal` if the record lacks `items` or `authority`, if the record's items
/// cannot be iterated, if one of them is no object or lacks `floor`, if a floor item of the record
/// lacks `id` or has a list or object `id`, if `authority` is no object or lacks `risk` or `launch`,
/// if an exception is no object, or if an item of `items` that an exception names is no object or
/// lacks `grade` once the rejections ahead of the resolved check pass.
pub fn register(
    exceptions: &[Value],
    record: &Object,
    items: &Object,
    today: Option<&Text>,
) -> Result<Vec<Value>, Refusal> {
    let listed_items = iterated(member(record, "items", THE_RECORD)?, "the record's items")?;
    let mut floors = BTreeSet::new();
    for item in listed_items.iter() {
        if python::truthy(field(item, "floor", "a record item")?) {
            match field(item, "id", "a record item")? {
                Value::String(id) => {
                    floors.insert(id);
                }
                Value::Array(_) | Value::Object(_) => {
                    return Err(fault("a floor item's id is a list or an object"));
                }
                _ => {}
            }
        }
    }
    let authority = member(record, "authority", THE_RECORD)?;
    let read = |role| field(authority, role, "the record's authority");
    let (risk, launch) = (read("risk")?, read("launch")?);
    let mut out = Vec::new();
    for exception in exceptions {
        let Value::Object(exception) = exception else {
            return Err(fault("an exception is no object"));
        };
        let state = state(exception, items, &floors, today, risk, launch)?;
        let mut entry = Object::new();
        for key in EXCEPTION_KEYS {
            if let Some(value) = exception.get(key) {
                let shown = if nonempty(value) {
                    value.clone()
                } else {
                    Value::Null
                };
                entry.insert(key, shown);
            }
        }
        entry.insert("state", Value::String(state));
        out.push(Value::Object(entry));
    }
    Ok(out)
}

fn state(
    exception: &Object,
    items: &Object,
    floors: &BTreeSet<&Text>,
    today: Option<&Text>,
    risk: &Value,
    launch: &Value,
) -> Result<Text, Refusal> {
    let reads = EXCEPTION_KEYS.map(|key| match exception.get(key) {
        Some(value @ Value::String(text)) if filled(value) => Some((value, text)),
        _ => None,
    });
    let read = |key: &str| {
        let at = EXCEPTION_KEYS.iter().position(|name| *name == key);
        at.and_then(|at| reads[at])
    };
    let lacking: Vec<Text> = EXCEPTION_KEYS
        .iter()
        .zip(&reads)
        .filter(|(_, found)| found.is_none())
        .map(|(key, _)| Text::from(*key))
        .collect();
    let (
        true,
        Some((approver_value, approver)),
        Some((expiry_value, expiry)),
        Some((_, named)),
        Some((_, risk_owner)),
    ) = (
        lacking.is_empty(),
        read("approver"),
        read("expiry"),
        read("item"),
        read("risk_owner"),
    )
    else {
        return Ok(text!("rejected: incomplete, it lacks ", listed(&lacking)));
    };
    let mut outside: Vec<&Text> = exception
        .iter()
        .map(|(key, _)| key)
        .filter(|key| !EXCEPTION_KEYS.iter().any(|name| **key == *name))
        .collect();
    outside.sort();
    if !outside.is_empty() {
        let keys: Vec<Text> = EXCEPTION_KEYS.iter().map(|key| Text::from(*key)).collect();
        return Ok(text!(
            "rejected: it holds keys ",
            listed(outside),
            " outside ",
            listed(&keys)
        ));
    }
    if !dated(expiry_value) {
        return Ok(Text::from("rejected: its expiry is no YYYY-MM-DD"));
    }
    let Some(item) = items.get_text(named) else {
        return Ok(Text::from("rejected: it names no item"));
    };
    if floors.contains(named) {
        return Ok(Text::from(
            "rejected: the item is a floor, which no exception covers",
        ));
    }
    if resolved(field(item, "grade", AN_ITEM)?) {
        return Ok(Text::from("rejected: the item is resolved"));
    }
    let Some(today) = today else {
        return Ok(Text::from(
            "rejected: the inputs name no date to check its expiry by",
        ));
    };
    if expiry < today {
        return Ok(text!("rejected: it expired on ", expiry));
    }
    if !python::equal(approver_value, risk) {
        return Ok(Text::from(
            "rejected: its approver is not the risk authority",
        ));
    }
    if same_person(approver, risk_owner) {
        return Ok(Text::from("rejected: its approver approves its own risk"));
    }
    if filled(launch)
        && let Value::String(launch) = launch
        && same_person(approver, launch)
    {
        return Ok(Text::from(
            "rejected: its approver is the launch authority, who may not be the only accepter of the risk",
        ));
    }
    Ok(Text::from("accepted"))
}

/// `verdict` returns `NOT READY` with its reasons, in order: the unresolved floor items, the other
/// unresolved items, each role of the record's `authority` that is null, and each failure class of
/// `unmapped` rendered by [`python::str_of`]. An item is unresolved if its grade falls outside
/// [`RESOLVED`] and no accepted exception names it. Both item lists preserve `items` order. If none
/// of these blocking conditions hold, `verdict` returns `READY WITH EXPLICIT EXCEPTIONS` with one
/// reason listing the distinct items named by accepted exceptions, sorted by [`python::less`], or
/// `READY` with no reason when no exception is accepted. `exceptions` are the entries [`register`]
/// returns for the same judgment, and `verdict` takes each entry's `state` as given. `record` nests
/// within [`crate::json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `verdict` returns a `Refusal` if an exception is no object or lacks `state`, if an accepted
/// exception lacks `item` or names a list or an object, if an item is no object or lacks `grade`, if
/// an unresolved item lacks `floor`, if the record lacks `authority` or `unmapped` or either field
/// has a non-object value, or if, once no reason blocks, the sort compares items that
/// [`python::less`] cannot order.
pub fn verdict(
    record: &Object,
    items: &Object,
    exceptions: &[Value],
) -> Result<(&'static str, Vec<Text>), Refusal> {
    let mut covered: Vec<&Value> = Vec::new();
    for exception in exceptions {
        if is(field(exception, "state", AN_EXCEPTION)?, "accepted") {
            let item = field(exception, "item", AN_EXCEPTION)?;
            if matches!(item, Value::Array(_) | Value::Object(_)) {
                return Err(fault("an accepted exception names a list or an object"));
            }
            if !covered.iter().any(|seen| python::same(seen, item)) {
                covered.push(item);
            }
        }
    }
    let mut unresolved = Vec::new();
    for (id, item) in items.iter() {
        let named = covered
            .iter()
            .any(|seen| matches!(seen, Value::String(seen) if seen == id));
        if !resolved(field(item, "grade", AN_ITEM)?) && !named {
            unresolved.push((id, item));
        }
    }
    let (mut floors, mut others) = (Vec::new(), Vec::new());
    for (id, item) in unresolved {
        if python::truthy(field(item, "floor", AN_ITEM)?) {
            floors.push(id);
        } else {
            others.push(id);
        }
    }
    let mut reasons = Vec::new();
    if !floors.is_empty() {
        reasons.push(text!("floor items ", listed(floors), " are unresolved"));
    }
    if !others.is_empty() {
        reasons.push(text!(
            "items ",
            listed(others),
            " are unresolved and no accepted exception covers them"
        ));
    }
    let Value::Object(authority) = member(record, "authority", THE_RECORD)? else {
        return Err(fault("the record's authority is no object"));
    };
    for (role, holder) in authority.iter() {
        if matches!(holder, Value::Null) {
            reasons.push(text!("the authority gate is open: role ", role, " is null"));
        }
    }
    let Value::Object(unmapped) = member(record, "unmapped", THE_RECORD)? else {
        return Err(fault("the record's unmapped classes are no object"));
    };
    for (class, why) in unmapped.iter() {
        let why = python::str_of(why);
        reasons.push(text!("failure class ", class, " has no class row: ", why));
    }
    if !reasons.is_empty() {
        return Ok(("NOT READY", reasons));
    }
    if covered.is_empty() {
        return Ok(("READY", reasons));
    }
    let sorted = ordered(covered)?;
    let sentence = text!(
        "accepted exceptions cover ",
        python::repr(&Value::Array(sorted))
    );
    Ok(("READY WITH EXPLICIT EXCEPTIONS", vec![sentence]))
}

fn ordered(covered: Vec<&Value>) -> Result<Vec<Value>, Refusal> {
    let mut sorted: Vec<Value> = Vec::new();
    for item in covered {
        let mut at = sorted.len();
        for (place, earlier) in sorted.iter().enumerate() {
            let before = python::less(item, earlier)
                .ok_or_else(|| fault("the covered items hold values that do not order"))?;
            if before {
                at = place;
                break;
            }
        }
        sorted.insert(at, item.clone());
    }
    Ok(sorted)
}

type Selects = fn(&Text, &Value) -> Result<bool, Refusal>;

/// `LIFT_EVIDENCE` pairs each gate name with a predicate that selects the items whose grades can
/// contradict its lift.
const LIFT_EVIDENCE: [(&str, Selects); 4] = [
    ("gamedays", gameday_item),
    ("monitors", monitor_item),
    ("runbooks", runbook_item),
    (REAL_PATH, hit_gate_item),
];

fn prefixed(item: &Value, prefix: &str) -> Result<bool, Refusal> {
    match field(item, "source", AN_ITEM)? {
        source if !python::truthy(source) => Ok(false),
        Value::String(source) => Ok(source.starts_with(&Text::from(prefix))),
        _ => Err(fault("a true item source is no text")),
    }
}

fn gameday_item(_: &Text, item: &Value) -> Result<bool, Refusal> {
    prefixed(item, &format!("{GAMEDAY}:"))
}

fn monitor_item(_: &Text, item: &Value) -> Result<bool, Refusal> {
    let read = |key| field(item, key, AN_ITEM);
    Ok(is(read("domain")?, "observability") || is(read("floor")?, "safety-alarms"))
}

fn runbook_item(id: &Text, item: &Value) -> Result<bool, Refusal> {
    Ok(*id == "operator-procedures" || prefixed(item, "runbook:")?)
}

fn hit_gate_item(_: &Text, item: &Value) -> Result<bool, Refusal> {
    Ok(is(field(item, "source", AN_ITEM)?, "hit-gate"))
}

/// `lift_contradictions` maps each of the gates `gamedays`, `monitors`, `runbooks` and `real-path`,
/// in that order, that the record lifts while an item the gate selects has a grade outside
/// [`RESOLVED`], to a sentence that lists those items in `items` order. It then maps `acceptance`
/// where that gate is lifted and [`acceptance_stop`] gives a grade for `ev.acceptance` or its
/// identity's `accepted` is false by [`python::truthy`]. `ev` nests within
/// [`crate::json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `lift_contradictions` returns a `Refusal` if an item is no object, lacks a member a gate's
/// selection reads, or is selected and lacks `grade`, if an item's truthy `source` has a non-string
/// value, if the record lacks `gates`, if `gates` or one of the five gates named above is no object,
/// if `gates` lack one of those gates or one of them lacks `lifted`, or if `ev` lacks `acceptance`.
/// With the `acceptance` gate lifted, it also returns one if [`acceptance_stop`] faults, or if
/// [`acceptance_stop`] returns `None` and `ev.acceptance` lacks `identity`, the `identity` is no
/// object or it lacks `accepted`.
pub fn lift_contradictions(
    record: &Object,
    items: &Object,
    ev: &Object,
    revision: &Text,
) -> Result<Object, Refusal> {
    let mut found = Object::new();
    for (gate, selects) in LIFT_EVIDENCE {
        let mut unresolved = Vec::new();
        for (id, item) in items.iter() {
            if selects(id, item)? && !resolved(field(item, "grade", AN_ITEM)?) {
                unresolved.push(id);
            }
        }
        if lifted(record, gate)? && !unresolved.is_empty() {
            let sentence = text!(
                "gate ",
                gate,
                " is lifted while its items ",
                listed(unresolved),
                " are unresolved"
            );
            found.insert(gate, Value::String(sentence));
        }
    }
    let accepted = member(ev, "acceptance", THE_EVIDENCE)?;
    if lifted(record, "acceptance")?
        && (acceptance_stop(Some(accepted), revision)?.is_some() || !accepts(accepted)?)
    {
        let sentence = "gate acceptance is lifted while no acceptance receipt bound to the revision is accepted";
        found.insert("acceptance", Value::String(Text::from(sentence)));
    }
    Ok(found)
}

fn lifted(record: &Object, gate: &str) -> Result<bool, Refusal> {
    let gates = member(record, "gates", THE_RECORD)?;
    let gate = field(gates, gate, "the record's gates")?;
    Ok(python::truthy(field(gate, "lifted", "a gate")?))
}

fn accepts(accepted: &Value) -> Result<bool, Refusal> {
    let identity = field(accepted, "identity", "the acceptance evidence")?;
    let accepted = field(identity, "accepted", "the acceptance evidence's identity")?;
    Ok(python::truthy(accepted))
}

/// `valid_until` returns the least, as texts, of the `expiry` of each accepted exception and, for each
/// `VERIFIED` item with a non-null `max_age_days`, a [`dated_source`] and an identity `date` true by
/// [`python::truthy`], the day `max_age_days` days after that date, an inclusive bound; `None` where
/// neither limit applies. A sum outside the calendar of [`date_of`] gives its last day. A sole limit
/// that is a null `expiry` gives `None`. `exceptions` are the entries [`register`] returns for the
/// same judgment, and `valid_until` takes each entry's `state` as given.
///
/// # Errors
///
/// `valid_until` returns a `Refusal` if an exception is no object or lacks `state`, if an accepted
/// one lacks `expiry`, if an accepted `expiry` is neither text nor a sole null limit, if an item or
/// its truthy `identity` is not an object, if an item lacks `grade`, or if a `VERIFIED` item lacks
/// `max_age_days` or has a non-null `max_age_days` but lacks `source`. It also returns one if
/// [`dated_source`] faults. For items that qualify for an age limit, `valid_until` returns a
/// `Refusal` if the date has a non-string value or [`dated`] rejects it, or, for a date that passes,
/// if the age has a type other than integer, Boolean, or float, or is `NaN`.
pub fn valid_until(items: &Object, exceptions: &[Value]) -> Result<Option<Text>, Refusal> {
    let mut expiries = Vec::new();
    for exception in exceptions {
        if is(field(exception, "state", AN_EXCEPTION)?, "accepted") {
            expiries.push(field(exception, "expiry", AN_EXCEPTION)?);
        }
    }
    let mut limits = Vec::new();
    for (_, item) in items.iter() {
        let when = match got(item, "identity", AN_ITEM)? {
            Some(identity) if python::truthy(identity) => {
                got(identity, "date", "an item's identity")?
            }
            _ => None,
        };
        let read = |key| field(item, key, AN_ITEM);
        if !is(read("grade")?, "VERIFIED") {
            continue;
        }
        let age = read("max_age_days")?;
        if matches!(age, Value::Null) || !dated_source(read("source")?)? {
            continue;
        }
        if let Some(when) = when.filter(|when| python::truthy(when)) {
            limits.push(aged(when, age)?);
        }
    }
    if let [Value::Null] = expiries.as_slice()
        && limits.is_empty()
    {
        return Ok(None);
    }
    for expiry in expiries {
        let Value::String(expiry) = expiry else {
            return Err(fault("an accepted exception's expiry is no text"));
        };
        limits.push(expiry.clone());
    }
    Ok(limits.into_iter().min())
}

/// `aged` counts a float age as the interpreter's day arithmetic does: the whole days, then the
/// fraction in microseconds with its own fraction rounded half to even, floored to whole days. A sum
/// outside the calendar of [`date_of`] gives its last day.
fn aged(when: &Value, age: &Value) -> Result<Text, Refusal> {
    let Value::String(when) = when else {
        return Err(fault("an evidence date is no text"));
    };
    let day = day_number(when).ok_or_else(|| fault("an evidence date is no calendar date"))?;
    let days = match age {
        Value::Integer(days) => days.to_string().parse::<i64>().ok(),
        Value::Bool(days) => Some(i64::from(*days)),
        Value::Float(days) if days.is_nan() => return Err(fault("an age is NaN")),
        Value::Float(days) => float_days(*days),
        _ => return Err(fault("an age is no number")),
    };
    let limit = days
        .and_then(|days| day.checked_add(days))
        .and_then(date_of);
    Ok(limit.unwrap_or_else(|| Text::from("9999-12-31")))
}

fn float_days(age: f64) -> Option<i64> {
    let whole = age.trunc();
    if whole.abs() > LAST_DAY as f64 {
        return None;
    }
    let microseconds = ((age - whole) * DAY_MICROSECONDS as f64).round_ties_even() as i64;
    Some(whole as i64 + microseconds.div_euclid(DAY_MICROSECONDS))
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod tests;
