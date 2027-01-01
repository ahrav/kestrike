//! The comparison of one run's `MEASURE` lines with the record, row by row, and its report.
//!
//! COMPARED: a row of the record takes the first of five words that holds. `no-target`: the
//! targets file holds no row of its target. `no-line`: the run printed no line for it.
//! `head-lead`: the recorded spread stands above the row's noise floor, so the floor is no
//! tolerance for the row, which goes to the head lead and is not judged clear. `worse`: for a
//! `below` row the run's value less the figure, and for an `above` row the figure less the
//! run's value, is above the floor. `clear`: every other row, so equality passes. Each
//! difference and each order is exact, over the decimals that the files' tokens state. A run
//! fails unless every row of the record is `clear`.

use super::record::{Number, Record, held, list, number, refused, text};
use crate::measure::reader::{self, Value};
use crate::measure::tape::quoted;

/// The two marks of a line that the comparison refuses: the pair program's mark of a writer
/// that linked no native install, and its mark of a samples file whose form states no digests.
pub(super) const REFUSED_MARKS: [&str; 2] = ["no_install", "no_digests"];

/// The pair program's mark of a line whose run states no patches of its owner, which is noted.
pub(super) const NOTED_MARK: &str = "owner_unstated";

/// The words of a row, in the order of the closing line's counts.
const WORDS: [&str; 5] = ["clear", "worse", "no-line", "no-target", "head-lead"];

/// What a comparison prints, and whether a row of the record failed or was not judged.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Compared {
    /// The `COMPARE` lines in the record's order, and the closing line.
    pub(super) out: String,
    /// One note for each line whose target the record lacks, then one for each line that carries
    /// [`NOTED_MARK`].
    pub(super) notes: Vec<String>,
    pub(super) failed: bool,
}

/// A row of the targets file: its direction, `above` or `below`, and its noise floor.
struct Sealed {
    id: String,
    above: bool,
    floor: Number,
}

/// The value of the member `name` among `members`.
fn member<'v>(members: &'v [(String, Value)], name: &str) -> Option<&'v Value> {
    let found = members.iter().find(|(key, _)| key == name);
    found.map(|(_, value)| value)
}

/// Whether `target` names a measure of the device kind `kind`.
fn of_kind(target: &str, kind: &str) -> Result<(), &'static str> {
    let rest = target.strip_prefix(kind);
    match rest.is_some_and(|rest| rest.starts_with('.')) {
        true => Ok(()),
        false => Err("names another kind than the record's"),
    }
}

/// The rows of the targets file `bytes`, whose kind is `kind`.
fn sealed(bytes: &[u8], kind: &str) -> Result<Vec<Sealed>, String> {
    let root = reader::parse(bytes).map_err(|fault| fault.to_string())?;
    let file = held(&root, "")?;
    let missing = |name: &str| refused(name, "the member is missing");
    let stated = member(file, "kind").ok_or_else(|| missing("kind"))?;
    if text(stated, "kind")? != kind {
        return Err(refused("kind", "names another kind than the record's"));
    }
    let rows = member(file, "targets").ok_or_else(|| missing("targets"))?;
    let mut read: Vec<Sealed> = Vec::new();
    for (at, row) in list(rows, "targets")?.iter().enumerate() {
        let path = format!("targets[{at}]");
        let row = held(row, &path)?;
        let stated = |name: &str| {
            let value = member(row, name);
            value.ok_or_else(|| refused(&path, &format!("states no {name}")))
        };
        let id = text(stated("id")?, &path)?;
        of_kind(id, kind).map_err(|why| refused(&path, why))?;
        if read.iter().any(|row| row.id == id) {
            return Err(refused(&path, "repeats an earlier row's id"));
        }
        let above = match stated("direction")? {
            Value::Text(direction) if direction == "below" => false,
            Value::Text(direction) if direction == "above" => true,
            _ => {
                return Err(refused(
                    &path,
                    "states a direction other than below and above",
                ));
            }
        };
        let floor = number(stated("noise_floor")?, &format!("{path}.noise_floor"))?;
        let id = id.to_owned();
        read.push(Sealed { id, above, floor });
    }
    Ok(read)
}

/// A line's target, its value and whether it carries [`NOTED_MARK`].
type Line = (String, Number, bool);

/// The `MEASURE` lines of `bytes` under the kind `kind`. A line is the word `MEASURE` and one
/// JSON object that holds a text `target`, a `value` and, where it holds `members`, an object: a
/// line whose marks cannot be read is no `MEASURE` line, and a line with no `members` carries no
/// mark. A `value` that [`number`] refuses is refused by its own path and reason.
fn lines(bytes: &[u8], kind: &str) -> Result<Vec<Line>, String> {
    let all = std::str::from_utf8(bytes).map_err(|_| "the file is no UTF-8 text")?;
    let mut read: Vec<Line> = Vec::new();
    for (at, line) in all.lines().enumerate() {
        let path = format!("line {}", at + 1);
        let object = line.strip_prefix("MEASURE ");
        let object = object.and_then(|object| reader::parse(object.as_bytes()).ok());
        let measured = object.as_ref().and_then(|object| {
            let members = held(object, &path).ok()?;
            let target = text(member(members, "target")?, &path).ok()?;
            let value = member(members, "value")?;
            let marks = match member(members, "members") {
                Some(marks) => held(marks, &path).ok()?,
                None => &[],
            };
            Some((target, value, marks))
        });
        let (target, value, marks) =
            measured.ok_or_else(|| refused(&path, "is no MEASURE line"))?;
        let value = number(value, &format!("{path}.value"))?;
        of_kind(target, kind).map_err(|why| refused(&path, why))?;
        if read.iter().any(|(earlier, ..)| earlier == target) {
            return Err(refused(&path, "repeats the target of an earlier line"));
        }
        let carried = |mark: &str| member(marks, mark).is_some();
        if let Some(mark) = REFUSED_MARKS.into_iter().find(|mark| carried(mark)) {
            return Err(refused(&path, &format!("carries the mark {mark}")));
        }
        read.push((target.to_owned(), value, carried(NOTED_MARK)));
    }
    Ok(read)
}

/// The token of `number`, and `null` where a file gives none.
fn token(number: Option<&Number>) -> &str {
    number.map_or("null", |number| &number.token)
}

/// The report of the run whose lines are `lines` against the record `record` under the targets
/// file `targets`, as COMPARED holds it.
///
/// # Errors
///
/// For an input that cannot be judged, its place among the three arguments and its refusal.
pub(super) fn compared(
    lines: &[u8],
    record: &[u8],
    targets: &[u8],
) -> Result<Compared, (usize, String)> {
    let record = Record::read(record).map_err(|why| (1, why))?;
    let sealed = sealed(targets, &record.kind).map_err(|why| (2, why))?;
    let lines = self::lines(lines, &record.kind).map_err(|why| (0, why))?;
    let (mut out, mut counts) = (String::new(), [0_usize; 5]);
    for row in &record.rows {
        let sealed = sealed.iter().find(|sealed| sealed.id == row.target);
        let line = lines.iter().find(|(target, ..)| *target == row.target);
        let value = line.map(|(_, value, _)| value);
        let word = match (sealed, value) {
            (None, _) => 3,
            (Some(_), None) => 2,
            (Some(sealed), Some(_)) if row.spread.value > sealed.floor.value => 4,
            (Some(sealed), Some(value)) => {
                let past = match sealed.above {
                    false => &value.value - &row.figure.value,
                    true => &row.figure.value - &value.value,
                };
                usize::from(past > sealed.floor.value)
            }
        };
        counts[word] += 1;
        let direction = sealed.map_or("null", |sealed| match sealed.above {
            false => "\"below\"",
            true => "\"above\"",
        });
        out += &format!(
            "COMPARE {{\"target\": {}, \"direction\": {direction}, \"value\": {}, \"figure\": {}, \
             \"noise_floor\": {}, \"spread\": {}, \"floors_read_on\": {}, \"word\": \"{}\"}}\n",
            quoted(&row.target),
            token(value),
            row.figure.token,
            token(sealed.map(|sealed| &sealed.floor)),
            row.spread.token,
            quoted(&record.floors_read_on),
            WORDS[word],
        );
    }
    let [clear, worse, no_line, no_target, head_lead] = counts;
    out += &format!(
        "COMPARED {{\"rows\": {}, \"clear\": {clear}, \"worse\": {worse}, \"no_line\": {no_line}, \
         \"no_target\": {no_target}, \"head_lead\": {head_lead}}}\n",
        record.rows.len(),
    );
    let extra = |(target, ..): &&Line| !record.rows.iter().any(|row| row.target == *target);
    let lacking = |(target, ..): &Line| format!("the record holds no row for {target}");
    let unstated = |(target, ..): &Line| {
        format!(
            "the line of {target} carries the mark {NOTED_MARK}: its run states no patches of the owner"
        )
    };
    let mut notes: Vec<String> = lines.iter().filter(extra).map(lacking).collect();
    notes.extend(lines.iter().filter(|(.., noted)| *noted).map(unstated));
    Ok(Compared {
        out,
        notes,
        failed: clear != record.rows.len(),
    })
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
