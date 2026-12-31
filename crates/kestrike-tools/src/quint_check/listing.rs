//! `quint-check cases` writes one JSON array of the Quint cases of [`DISPATCH`] in its order. Each
//! case object holds the members of [`FIELDS`] in that order; `module` names the projection module
//! of a join case other than its typecheck, and `null` stands for every other `module` and for an
//! unset field. The operands behind `cases` select what the array holds: none lists every case
//! with its input texts and its module, `--fields` lists every case from its declaration alone,
//! with empty `inputs` and a null `module`, and `--case NAME` pairs list the named cases alone,
//! each with its input texts and its module. Behind the members of [`FIELDS`] the `--fields` form
//! alone holds the member [`STEPPED`]: what the case's site states of the step the runner passes
//! for it ([`Stepped`]), and `null` for a case of which no site states anything. Every form
//! refuses a listing that holds a case whose family the run table leaves out. A listing whose
//! read of a model's text or of a replay's trace is refused a reservation is no refusal: it
//! ends with [`NO_ROOM`], a status of its own.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use super::command::unknown;
use super::dispatch::{named, unreserved};
use super::stepped::Stepped;
use super::{Case, Command, DISPATCH, Expected, InputTexts, RUN_TABLE};
use crate::json::{self, Integer, Object, Text, Value};
use crate::python;
use crate::stream::emit;

#[cfg(test)]
#[path = "listing_tests.rs"]
mod tests;

/// The members of a listed case: the fields of a case declaration in their order, then `inputs` and
/// `module`.
const FIELDS: [&str; 18] = [
    "name",
    "command",
    "settings",
    "invariant",
    "temporal",
    "extra",
    "expected",
    "lasso",
    "family",
    "recipe",
    "mutations",
    "step",
    "trace",
    "depth",
    "after",
    "deadline",
    "inputs",
    "module",
];

/// The member that the `--fields` form holds behind those of [`FIELDS`].
const STEPPED: &str = "stepped";

/// The exit status of a listing that a read of a model's text or of a replay's trace ended,
/// where the allocator refused the read a reservation. It is neither success nor 2, the status
/// of a refusal: such a read says nothing of the file, so a caller that takes exit 2 as the
/// runner's answer about its cases takes this end as a failed start.
pub(crate) const NO_ROOM: u8 = 3;

#[derive(Debug, PartialEq)]
pub(crate) enum Unlisted {
    /// The text of the library's `Refusal`.
    Refused(String),
    /// The text of the library's `Refusal` of a read of a model's text or of a replay's trace
    /// that found no room.
    NoRoom(String),
    Failed(String),
}

/// The cases a listing holds and whether it reads their input texts.
#[derive(Debug, PartialEq)]
enum Listing<'a> {
    /// Every case, each with its input texts and its module.
    Whole,
    /// Every case, each with empty inputs, a null module and the member [`STEPPED`].
    Fields,
    /// The cases these names hold, each with its input texts and its module.
    Named(Vec<&'a OsStr>),
}

const OPERANDS: &str = "cases takes no operand, --fields, or --case NAME pairs";

/// `chosen` reads the operands behind `cases`: none, the one word `--fields`, or one or more
/// `--case NAME` pairs that name each case once.
fn chosen(operands: &[OsString]) -> Result<Listing<'_>, Unlisted> {
    match operands {
        [] => return Ok(Listing::Whole),
        [fields] if fields == "--fields" => return Ok(Listing::Fields),
        _ => {}
    }
    let mut names: Vec<&OsStr> = Vec::with_capacity(operands.len() / 2);
    for pair in operands.chunks(2) {
        let [option, name] = pair else {
            return Err(Unlisted::Failed(OPERANDS.into()));
        };
        if option != "--case" {
            return Err(Unlisted::Failed(OPERANDS.into()));
        }
        if names.contains(&name.as_os_str()) {
            let name = python::repr_3_9(&Value::String(Text::from_os(name)));
            return Err(Unlisted::Failed(format!("cases names {name} twice")));
        }
        names.push(name);
    }
    Ok(Listing::Named(names))
}

/// `run` writes the listing that `operands` select to standard output and returns 0. For
/// `Unlisted::Refused` it writes the text on standard error; for `Unlisted::Failed`, which
/// includes operands of another form, a name given twice and a name that no case holds, it
/// prefixes the reason with `quint-check: error:` there; both return 2. For
/// `Unlisted::NoRoom` it writes the text on standard error and returns [`NO_ROOM`]. A failed
/// write returns 120.
pub fn run(top: &Path, operands: &[OsString]) -> u8 {
    let listed = chosen(operands).and_then(|listing| gathered(top, RUN_TABLE, &listing));
    let (line, code) = match listed {
        Ok(cases) => {
            let text = json::dump(&Value::Array(cases));
            return emit(io::stdout().as_fd(), &text).map_or(120, |()| 0);
        }
        Err(Unlisted::Refused(sentence)) => (format!("{sentence}\n"), 2),
        Err(Unlisted::NoRoom(sentence)) => (format!("{sentence}\n"), NO_ROOM),
        Err(Unlisted::Failed(reason)) => (format!("quint-check: error: {reason}\n"), 2),
    };
    emit(io::stderr().as_fd(), &line).map_or(120, |()| code)
}

/// `listed` lists every case with its input texts and refuses a case whose family `run_table`
/// leaves out, naming the case and its family.
#[cfg(test)]
pub(crate) fn listed(top: &Path, run_table: &[&str]) -> Result<Vec<Value>, Unlisted> {
    gathered(top, run_table, &Listing::Whole)
}

/// Lists case fields with empty inputs, a null projection module and the member [`STEPPED`].
pub(crate) fn listed_fields(top: &Path) -> Result<Vec<Value>, Unlisted> {
    gathered(top, RUN_TABLE, &Listing::Fields)
}

/// `gathered` checks the family of every case against `run_table` in the cases' order. Behind a
/// case's own check it reads that case's input texts where `listing` holds the case with them.
/// A note that an earlier read left on this thread says nothing of this listing, so `gathered`
/// takes it at its entry, for each form and for each caller.
///
/// # Errors
///
/// `gathered` returns `Unlisted::Refused` with the library's sentence for cases it cannot load
/// and for input texts it refuses, `Unlisted::NoRoom` with that sentence where the thread's
/// note says that a read of a model's text or of a replay's trace found no room, which
/// `gathered` takes again where it turns a refusal into its error, and `Unlisted::Failed` for
/// a name of `Listing::Named` that no case holds, for a family the run table leaves out and
/// for a case that [`case_value`] or [`case_fields`] rejects.
fn gathered(top: &Path, run_table: &[&str], listing: &Listing<'_>) -> Result<Vec<Value>, Unlisted> {
    unreserved();
    let source = top.join("quint");
    let refused = |refusal: super::Refusal| match unreserved() {
        true => Unlisted::NoRoom(refusal.to_string()),
        false => Unlisted::Refused(refusal.to_string()),
    };
    let cases = DISPATCH.cases(&source).map_err(refused)?;
    if let Listing::Named(names) = listing
        && let Some(sentence) = unknown(names, &cases)
    {
        return Err(Unlisted::Failed(sentence));
    }
    let mut listed = Vec::with_capacity(cases.len());
    for case in &cases {
        let f = case.fields();
        if !run_table.contains(&f.family.as_str()) {
            let reason = format!(
                "{}: family {} is in no row of the run table",
                f.name, f.family
            );
            return Err(Unlisted::Failed(reason));
        }
        let row = match listing {
            Listing::Fields => case_fields(case, &InputTexts::new(), None).map(|mut listed| {
                let stated = Stepped::of(case).map(|stepped| stepped.member(case));
                listed.insert(STEPPED, stated.unwrap_or(Value::Null));
                Value::Object(listed)
            }),
            Listing::Named(names) if !names.iter().any(|name| named(case, name)) => continue,
            Listing::Whole | Listing::Named(_) => {
                let inputs = DISPATCH.inputs(case, &source).map_err(refused)?;
                case_value(case, &inputs)
            }
        };
        listed.push(row.map_err(Unlisted::Failed)?);
    }
    Ok(listed)
}

#[cfg(test)]
fn text_of<'v>(case: &'v Object, member: &str) -> &'v str {
    match case.get(member) {
        Some(Value::String(text)) => text.to_str().unwrap_or(""),
        _ => "",
    }
}

/// `case_value` writes `case` and its `inputs` as a listed case: [`Command`] and [`Expected`] as
/// their lower-case names, `settings` and `inputs` as objects in entry order, each mutation as a
/// two-text array. For a projected join case, `module` names the projection.
///
/// # Errors
///
/// `case_value` returns an error when `depth` has more digits than [`Integer`] can hold.
/// `case_value` rejects a join case that names an unknown projection.
fn case_value(case: &Case, inputs: &InputTexts) -> Result<Value, String> {
    let f = case.fields();
    let module = if f.family == "join" && f.command != Command::Typecheck {
        Some(super::join::projection_module(case).map_err(|error| error.to_string())?)
    } else {
        None
    };
    case_fields(case, inputs, module).map(Value::Object)
}

fn case_fields(case: &Case, inputs: &InputTexts, module: Option<&str>) -> Result<Object, String> {
    let f = case.fields();
    let text = |text: &str| Value::String(Text::from(text));
    let optional = |held: &Option<String>| held.as_deref().map_or(Value::Null, text);
    let integer = |held: &Option<Integer>| held.clone().map_or(Value::Null, Value::Integer);
    let depth = match &f.depth {
        Some(depth) => Integer::from_digits(false, depth.as_str())
            .map(Value::Integer)
            .ok_or_else(|| format!("the case {:?} holds a depth of too many digits", f.name))?,
        None => Value::Null,
    };
    let mut settings = Object::new();
    for (key, value) in f.settings.entries() {
        settings.insert(key.as_str(), text(value));
    }
    let mut texts = Object::new();
    for (name, value) in inputs {
        texts.insert(name.as_str(), text(value));
    }
    let command = f.command.name();
    let expected = match f.expected {
        Expected::Ok => "ok",
        Expected::Violation => "violation",
    };
    let values = [
        text(&f.name),
        text(command),
        Value::Object(settings),
        optional(&f.invariant),
        optional(&f.temporal),
        text(&f.extra),
        text(expected),
        Value::Bool(f.lasso),
        text(&f.family),
        Value::Array(f.recipe.iter().map(|action| text(action)).collect()),
        Value::Array(
            f.mutations
                .iter()
                .map(|(old, new)| Value::Array(vec![text(old), text(new)]))
                .collect(),
        ),
        optional(&f.step),
        integer(&f.trace),
        depth,
        integer(&f.after),
        integer(&f.deadline),
        Value::Object(texts),
        module.map_or(Value::Null, text),
    ];
    let mut listed = Object::new();
    for (field, value) in FIELDS.iter().zip(values) {
        listed.insert(*field, value);
    }
    Ok(listed)
}
