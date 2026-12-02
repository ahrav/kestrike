//! This module turns a readiness judgment's graded items into what the receipt reports beside them:
//! each class row's cells by evidence kind, the exception register, the recommended verdict with its
//! reasons, the lifted gates the graded evidence contradicts, and the last day the recommendation
//! stands. Each function reads its arguments in the order the judgment's rules read them, and every
//! error here is a [`Refusal::fault`] at the first read that the rules cannot take. The module
//! compares the date texts of the input files by code point.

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

/// Day counts above `MOST_DAYS` overflow under the judgment's rules.
const MOST_DAYS: i64 = 999_999_999;

fn fault(sentence: &str) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, Refusal> {
    match value {
        Value::Object(object) => object.get(key).ok_or_else(|| absent(&Text::from(key))),
        _ => Err(no_object(&Text::from(key))),
    }
}

fn keyed<'a>(value: &'a Value, key: &Text) -> Result<&'a Value, Refusal> {
    match value {
        Value::Object(object) => object.get_text(key).ok_or_else(|| absent(key)),
        _ => Err(no_object(key)),
    }
}

fn got<'a>(value: &'a Value, key: &str) -> Result<Option<&'a Value>, Refusal> {
    match value {
        Value::Object(object) => Ok(object.get(key)),
        _ => Err(no_object(&Text::from(key))),
    }
}

fn absent(key: &Text) -> Refusal {
    Refusal::fault(text!("the member ", key.repr(), " is absent"))
}

fn no_object(key: &Text) -> Refusal {
    Refusal::fault(text!("the member ", key.repr(), " is read from no object"))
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

fn members(value: &Value) -> Result<std::borrow::Cow<'_, [Value]>, Refusal> {
    python::iterated(value).ok_or_else(|| fault("a number, a boolean or null is iterated"))
}

/// `day_number` counts `YYYY-MM-DD` dates from the first day of the year 1, which is day 1, and
/// returns `None` where [`dated`] rejects the text.
pub(super) fn day_number(date: &Text) -> Option<i64> {
    if !dated(&Value::String(date.clone())) {
        return None;
    }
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

fn record_field<'a>(record: &'a Object, key: &str) -> Result<&'a Value, Refusal> {
    record.get(key).ok_or_else(|| absent(&Text::from(key)))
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
/// includes two lists, each only when nonempty: `ungraded` (citations that grade zero items and count
/// as `MISSING`) and `unjudged` (the cited items marked `unjudged`). A citation that opens with
/// [`DELEGATE`] and a colon grades each column that `ev.acceptance_record` cites for the class and
/// kind using [`acceptance_cell`]; any other citation grades each item of that source, class and
/// kind. A row delegated to [`DELEGATE`] adds `acceptance_verdict`: the grade and reason of
/// [`acceptance_stop`], or the grade that [`CELL_GRADES`] assigns to the receipt's class verdict,
/// defaulting to `UNVERIFIED`.
///
/// # Errors
///
/// `class_cells` returns a `Refusal` if a required field is missing or a field lookup encounters a
/// non-object, if the citations or columns are non-iterable, if a citation has a non-text type, if a
/// grade falls outside `ORDER`, if an exclusion list or text holds the kind, or if the class verdict
/// is a list or an object.
pub fn class_cells(
    record: &Object,
    items: &Object,
    ev: &Object,
    revision: &Text,
) -> Result<Object, Refusal> {
    let Value::Object(classes) = record_field(record, "classes")? else {
        return Err(fault("the record's classes are no object"));
    };
    let mut cells = Object::new();
    for (name, class) in classes.iter() {
        let mut row = Object::new();
        for kind in KINDS {
            if let Some(exclusion) = exclusion(field(class, "excluded")?, kind)? {
                let mut cell = Object::new();
                cell.insert("grade", Value::String(Text::from("EXCLUDED")));
                cell.insert("reason", field(exclusion, "reason")?.clone());
                row.insert(kind, Value::Object(cell));
            } else {
                let cell = cell(class, name, kind, items, ev, revision)?;
                row.insert(kind, Value::Object(cell));
            }
        }
        if is(field(class, "delegated")?, DELEGATE) {
            let verdict = class_verdict(ev, name, revision)?;
            row.insert("acceptance_verdict", Value::Object(verdict));
        }
        cells.insert(name.clone(), Value::Object(row));
    }
    Ok(cells)
}

/// For an object, `exclusion` returns `Ok(Some(value))` for a matching key and `Ok(None)` for a
/// missing key. For an array or string, `exclusion` returns `Err` if an array element matches `kind`
/// or the string contains `kind` as a substring; otherwise it returns `Ok(None)`.
fn exclusion<'a>(excluded: &'a Value, kind: &str) -> Result<Option<&'a Value>, Refusal> {
    let held = match excluded {
        Value::Object(excluded) => return Ok(excluded.get(kind)),
        Value::Array(names) => names.iter().any(|name| is(name, kind)),
        Value::String(names) => names.contains(&Text::from(kind)),
        _ => return Err(fault("the excluded kinds are no container")),
    };
    if held {
        return Err(fault("an excluded kind is read from no object"));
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
    let citations = got(field(class, "evidence")?, kind)?.unwrap_or(&none);
    let delegated = Text::from(format!("{DELEGATE}:"));
    let (mut grades, mut ungraded, mut unjudged) = (Vec::new(), Vec::new(), Vec::new());
    for cite in members(citations)?.iter() {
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
    let classes = field(record_field(ev, "acceptance_record")?, "classes")?;
    let evidence = field(keyed(classes, name)?, "evidence")?;
    let none = Value::Object(Object::new());
    let columns = got(evidence, kind)?.unwrap_or(&none);
    let kind = Text::from(kind);
    let mut grades = Vec::new();
    for column in members(columns)?.iter() {
        let accepted = Some(record_field(ev, "acceptance")?);
        let graded = match column {
            Value::String(column) => acceptance_cell(accepted, name, column, &kind, revision)?,
            _ => acceptance_stop(accepted, revision)?
                .ok_or_else(|| fault("an acceptance column is no text"))?,
        };
        grades.push(grade_text(record_field(&graded, "grade")?)?);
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
        let cited = matches!(field(item, "source")?, Value::String(source) if source == cite)
            && matches!(field(item, "class")?, Value::String(class) if class == name)
            && is(field(item, "kind")?, kind);
        if cited {
            grades.push(grade_text(field(item, "grade")?)?);
            if got(item, "unjudged")?.is_some_and(python::truthy) {
                unjudged.push(Value::String(id.clone()));
            }
        }
    }
    Ok(grades)
}

fn class_verdict(ev: &Object, name: &Text, revision: &Text) -> Result<Object, Refusal> {
    let accepted = record_field(ev, "acceptance")?;
    let mut verdict = Object::new();
    if let Some(stopped) = acceptance_stop(Some(accepted), revision)? {
        verdict.insert("grade", record_field(&stopped, "grade")?.clone());
        verdict.insert("reason", record_field(&stopped, "reason")?.clone());
        return Ok(verdict);
    }
    let classes = field(field(accepted, "receipt")?, "classes")?;
    let raw = field(keyed(classes, name)?, "verdict")?;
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
/// `register` returns a `Refusal` if the record lacks `items` or `authority`, if the items cannot be
/// iterated, if an item lacks `floor` or a floor item lacks `id` or has a list or object `id`, if an
/// exception is no object, or if a named item lacks `grade`.
pub fn register(
    exceptions: &[Value],
    record: &Object,
    items: &Object,
    today: Option<&Text>,
) -> Result<Vec<Value>, Refusal> {
    let mut floors = Vec::new();
    for item in members(record_field(record, "items")?)?.iter() {
        if python::truthy(field(item, "floor")?) {
            match field(item, "id")? {
                Value::String(id) => floors.push(id.clone()),
                Value::Array(_) | Value::Object(_) => {
                    return Err(fault("a floor item's id is a list or an object"));
                }
                _ => {}
            }
        }
    }
    let authority = record_field(record, "authority")?;
    let (risk, launch) = (field(authority, "risk")?, field(authority, "launch")?);
    let mut out = Vec::new();
    for exception in exceptions {
        let Value::Object(exception) = exception else {
            return Err(fault("an exception is no object"));
        };
        let texts: Vec<Option<&Text>> = EXCEPTION_KEYS
            .iter()
            .map(|key| match exception.get(key) {
                Some(value @ Value::String(text)) if filled(value) => Some(text),
                _ => None,
            })
            .collect();
        let state = match texts.iter().copied().collect::<Option<Vec<&Text>>>() {
            None => {
                let lacking = EXCEPTION_KEYS
                    .iter()
                    .zip(&texts)
                    .filter(|(_, text)| text.is_none());
                let lacking: Vec<Text> = lacking.map(|(key, _)| Text::from(*key)).collect();
                text!("rejected: incomplete, it lacks ", listed(&lacking))
            }
            Some(texts) => match texts.as_slice() {
                [approver, _, expiry, item, _, risk_owner] => {
                    let judged = Judged {
                        exception,
                        approver,
                        expiry,
                        item,
                        risk_owner,
                    };
                    judged.state(items, &floors, today, risk, launch)?
                }
                _ => return Err(fault("an exception holds other keys than six")),
            },
        };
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

/// A complete exception: each text is one of its [`filled`] members of [`EXCEPTION_KEYS`].
struct Judged<'a> {
    exception: &'a Object,
    approver: &'a Text,
    expiry: &'a Text,
    item: &'a Text,
    risk_owner: &'a Text,
}

impl Judged<'_> {
    fn state(
        &self,
        items: &Object,
        floors: &[Text],
        today: Option<&Text>,
        risk: &Value,
        launch: &Value,
    ) -> Result<Text, Refusal> {
        let mut outside: Vec<&Text> = self
            .exception
            .iter()
            .map(|(key, _)| key)
            .filter(|key| !EXCEPTION_KEYS.iter().any(|name| **key == *name))
            .collect();
        outside.sort();
        outside.dedup();
        if !outside.is_empty() {
            let keys: Vec<Text> = EXCEPTION_KEYS.iter().map(|key| Text::from(*key)).collect();
            return Ok(text!(
                "rejected: it holds keys ",
                listed(outside),
                " outside ",
                listed(&keys)
            ));
        }
        if !dated(&Value::String(self.expiry.clone())) {
            return Ok(Text::from("rejected: its expiry is no YYYY-MM-DD"));
        }
        let Some(item) = items.get_text(self.item) else {
            return Ok(Text::from("rejected: it names no item"));
        };
        if floors.contains(self.item) {
            return Ok(Text::from(
                "rejected: the item is a floor, which no exception covers",
            ));
        }
        if resolved(field(item, "grade")?) {
            return Ok(Text::from("rejected: the item is resolved"));
        }
        let Some(today) = today else {
            return Ok(Text::from(
                "rejected: the inputs name no date to check its expiry by",
            ));
        };
        if self.expiry < today {
            return Ok(text!("rejected: it expired on ", self.expiry));
        }
        if !python::equal(&Value::String(self.approver.clone()), risk) {
            return Ok(Text::from(
                "rejected: its approver is not the risk authority",
            ));
        }
        if same_person(self.approver, self.risk_owner) {
            return Ok(Text::from("rejected: its approver approves its own risk"));
        }
        if let Value::String(launch) = launch
            && filled(&Value::String(launch.clone()))
            && same_person(self.approver, launch)
        {
            return Ok(Text::from(
                "rejected: its approver is the launch authority, who may not be the only accepter of the risk",
            ));
        }
        Ok(Text::from("accepted"))
    }
}

/// `verdict` returns `NOT READY` with its reasons, in order: the unresolved floor items, the other
/// unresolved items, each role of the record's `authority` that is null, and each failure class of
/// `unmapped` rendered by [`python::str_of`]. An item is unresolved if its grade falls outside
/// [`RESOLVED`] and no accepted exception names it. Both item lists preserve `items` order. If none
/// of these blocking conditions hold, `verdict` returns `READY WITH EXPLICIT EXCEPTIONS` with one
/// reason listing the distinct items named by accepted exceptions, sorted by [`python::less`], or
/// `READY` with no reason when no exception is accepted.
///
/// # Errors
///
/// `verdict` returns a `Refusal` if an exception lacks `state`, if an accepted exception lacks `item`
/// or names a list or an object, if an item lacks `grade` or an unresolved item lacks `floor`, if the
/// record lacks `authority` or `unmapped` or either field has a non-object value, or if the sort
/// compares items that [`python::less`] cannot order.
pub fn verdict(
    record: &Object,
    items: &Object,
    exceptions: &[Value],
) -> Result<(&'static str, Vec<Text>), Refusal> {
    let mut covered: Vec<&Value> = Vec::new();
    for exception in exceptions {
        if is(field(exception, "state")?, "accepted") {
            let item = field(exception, "item")?;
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
        if !resolved(field(item, "grade")?) && !named {
            unresolved.push((id, item));
        }
    }
    let (mut floors, mut others) = (Vec::new(), Vec::new());
    for (id, item) in unresolved {
        if python::truthy(field(item, "floor")?) {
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
    let Value::Object(authority) = record_field(record, "authority")? else {
        return Err(fault("the record's authority is no object"));
    };
    for (role, holder) in authority.iter() {
        if matches!(holder, Value::Null) {
            reasons.push(text!("the authority gate is open: role ", role, " is null"));
        }
    }
    let Value::Object(unmapped) = record_field(record, "unmapped")? else {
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
    let sentence = text!(
        "accepted exceptions cover ",
        python::repr(&Value::Array(sorted))
    );
    Ok(("READY WITH EXPLICIT EXCEPTIONS", vec![sentence]))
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
    match field(item, "source")? {
        source if !python::truthy(source) => Ok(false),
        Value::String(source) => Ok(source.starts_with(&Text::from(prefix))),
        _ => Err(fault("a true item source is no text")),
    }
}

fn gameday_item(_: &Text, item: &Value) -> Result<bool, Refusal> {
    prefixed(item, &format!("{GAMEDAY}:"))
}

fn monitor_item(_: &Text, item: &Value) -> Result<bool, Refusal> {
    Ok(is(field(item, "domain")?, "observability") || is(field(item, "floor")?, "safety-alarms"))
}

fn runbook_item(id: &Text, item: &Value) -> Result<bool, Refusal> {
    Ok(*id == "operator-procedures" || prefixed(item, "runbook:")?)
}

fn hit_gate_item(_: &Text, item: &Value) -> Result<bool, Refusal> {
    Ok(is(field(item, "source")?, "hit-gate"))
}

/// `lift_contradictions` maps each gate of [`LIFT_EVIDENCE`], in its order, that the record lifts
/// while an item the gate selects has a grade outside [`RESOLVED`], to a sentence that lists those
/// items in `items` order. It then maps `acceptance` where that gate is lifted and
/// [`acceptance_stop`] gives a grade for `ev.acceptance` or its identity's `accepted` is false by
/// [`python::truthy`].
///
/// # Errors
///
/// `lift_contradictions` returns a `Refusal` if an item lacks a member a gate reads, if an item's
/// truthy `source` has a non-string value, if the record's `gates` lack a gate or its `lifted`, if
/// `ev` lacks `acceptance`, if [`acceptance_stop`] faults, or if the `acceptance` gate is lifted,
/// [`acceptance_stop`] returns `None`, and the receipt lacks `identity.accepted`.
pub fn lift_contradictions(
    record: &Object,
    items: &Object,
    ev: &Object,
    revision: &Text,
) -> Result<Object, Refusal> {
    let gates = record_field(record, "gates")?;
    let mut found = Object::new();
    for (gate, selects) in LIFT_EVIDENCE {
        let mut unresolved = Vec::new();
        for (id, item) in items.iter() {
            if selects(id, item)? && !resolved(field(item, "grade")?) {
                unresolved.push(id);
            }
        }
        if python::truthy(field(field(gates, gate)?, "lifted")?) && !unresolved.is_empty() {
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
    let accepted = record_field(ev, "acceptance")?;
    if python::truthy(field(field(gates, "acceptance")?, "lifted")?)
        && (acceptance_stop(Some(accepted), revision)?.is_some()
            || !python::truthy(field(field(accepted, "identity")?, "accepted")?))
    {
        let sentence = "gate acceptance is lifted while no acceptance receipt bound to the revision is accepted";
        found.insert("acceptance", Value::String(Text::from(sentence)));
    }
    Ok(found)
}

/// `valid_until` returns the least, as texts, of the `expiry` of each accepted exception and, for each
/// `VERIFIED` item with a non-null `max_age_days`, a [`dated_source`] and an identity `date` true by
/// [`python::truthy`], the day `max_age_days` days after that date, an inclusive bound; `None` where
/// neither limit applies. A sum outside the calendar of [`date_of`] gives its last day.
///
/// # Errors
///
/// `valid_until` returns a `Refusal` if an exception lacks `state` or an accepted one lacks a text
/// `expiry`, if an item or its truthy `identity` is not an object, if an item lacks `grade`, or if a
/// `VERIFIED` item lacks `max_age_days` or has a non-null `max_age_days` but lacks `source`. It also
/// returns one if [`dated_source`] faults, if a date is no text or [`day_number`] rejects it, or if an
/// age has a type other than integer, Boolean, or float, or is `NaN`.
pub fn valid_until(items: &Object, exceptions: &[Value]) -> Result<Option<Text>, Refusal> {
    let mut limits = Vec::new();
    for exception in exceptions {
        if is(field(exception, "state")?, "accepted") {
            let Value::String(expiry) = field(exception, "expiry")? else {
                return Err(fault("an accepted exception's expiry is no text"));
            };
            limits.push(expiry.clone());
        }
    }
    for (_, item) in items.iter() {
        let when = match got(item, "identity")? {
            Some(identity) if python::truthy(identity) => got(identity, "date")?,
            _ => None,
        };
        if !is(field(item, "grade")?, "VERIFIED") {
            continue;
        }
        let age = field(item, "max_age_days")?;
        if matches!(age, Value::Null) || !dated_source(field(item, "source")?)? {
            continue;
        }
        if let Some(when) = when.filter(|when| python::truthy(when)) {
            limits.push(aged(when, age)?);
        }
    }
    Ok(limits.into_iter().min())
}

fn aged(when: &Value, age: &Value) -> Result<Text, Refusal> {
    let Value::String(when) = when else {
        return Err(fault("an evidence date is no text"));
    };
    let day = day_number(when).ok_or_else(|| fault("an evidence date is no calendar date"))?;
    let counted = -MOST_DAYS..=MOST_DAYS;
    let days = match age {
        Value::Integer(days) => days.to_string().parse::<i64>().ok(),
        Value::Bool(days) => Some(i64::from(*days)),
        Value::Float(days) if days.is_nan() => return Err(fault("an age is NaN")),
        Value::Float(days) => {
            let days = days.floor();
            (days.abs() <= MOST_DAYS as f64).then_some(days as i64)
        }
        _ => return Err(fault("an age is no number")),
    };
    let limit = days
        .filter(|days| counted.contains(days))
        .and_then(|days| date_of(day + days))
        .or_else(|| date_of(LAST_DAY));
    limit.ok_or_else(|| fault("the calendar holds no last day"))
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod tests;
