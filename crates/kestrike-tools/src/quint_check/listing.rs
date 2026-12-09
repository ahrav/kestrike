//! `quint-check cases` writes one JSON array containing every Quint case in runner order. Each case
//! object holds the members of [`FIELDS`] in that order; `module` names the projection module of a
//! join case other than its typecheck, and `null` stands for every other `module` and for an unset
//! field. A case
//! whose family appears in [`RUN_TABLE`] comes from [`DISPATCH`]; all other cases come from
//! [`bridge::made`]. The listing keeps each family's cases at its group's position in [`ORDER`],
//! whichever side made them.

use std::io;
use std::num::NonZero;
use std::os::fd::AsFd;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use super::dispatch::ORDER;
use super::{Case, Command, DISPATCH, Expected, InputTexts, RUN_TABLE, bridge};
use crate::json::{self, Integer, Object, Text, Value};
use crate::stream::emit;

#[cfg(test)]
#[path = "listing_tests.rs"]
mod tests;

/// The JSON type a member of a listed case holds.
#[derive(Clone, Copy, Debug)]
enum Kind {
    Text,
    TextOrNull,
    IntegerOrNull,
    Bool,
    Texts,
    /// An array of two-text arrays.
    Pairs,
    /// An object whose values are texts.
    Table,
}

/// The members of a listed case: the fields of the script's `Case` in their order, then `inputs` and
/// `module`.
const FIELDS: [(&str, Kind); 18] = [
    ("name", Kind::Text),
    ("command", Kind::Text),
    ("settings", Kind::Table),
    ("invariant", Kind::TextOrNull),
    ("temporal", Kind::TextOrNull),
    ("extra", Kind::Text),
    ("expected", Kind::Text),
    ("lasso", Kind::Bool),
    ("family", Kind::Text),
    ("recipe", Kind::Texts),
    ("mutations", Kind::Pairs),
    ("step", Kind::TextOrNull),
    ("trace", Kind::IntegerOrNull),
    ("depth", Kind::IntegerOrNull),
    ("after", Kind::IntegerOrNull),
    ("deadline", Kind::IntegerOrNull),
    ("inputs", Kind::Table),
    ("module", Kind::TextOrNull),
];

#[derive(Debug, PartialEq)]
pub(crate) enum Unlisted {
    /// The refusal's text from the script's `ValueError` or the library's `Refusal`.
    Refused(String),
    Failed(String),
}

/// `run` writes the listing to standard output and returns 0. For `Unlisted::Refused` it writes the
/// text on standard error; for `Unlisted::Failed` it prefixes the reason with `quint-check: error:`
/// there; both return 2. A failed write returns 120.
pub fn run(top: &Path) -> u8 {
    let (line, code) = match listed(top) {
        Ok(cases) => {
            let text = json::dump(&Value::Array(cases));
            return emit(io::stdout().as_fd(), &text).map_or(120, |()| 0);
        }
        Err(Unlisted::Refused(sentence)) => (format!("{sentence}\n"), 2),
        Err(Unlisted::Failed(reason)) => (format!("quint-check: error: {reason}\n"), 2),
    };
    emit(io::stderr().as_fd(), &line).map_or(120, |()| code)
}

/// `listed` returns every case of the checkout at `top` in runner order, each with its `inputs`.
pub(crate) fn listed(top: &Path) -> Result<Vec<Value>, Unlisted> {
    gathered(top, |case, source| DISPATCH.inputs(case, source))
}

/// `listed_fields` returns the cases of [`listed`] in the same order for a caller that reads a
/// case's fields alone. A case of a [`RUN_TABLE`] family holds an empty `inputs`: the call computes
/// no input text for it, so it returns no refusal of [`DISPATCH`]'s `inputs`.
pub(crate) fn listed_fields(top: &Path) -> Result<Vec<Value>, Unlisted> {
    gathered(top, |_, _| Ok(InputTexts::new()))
}

/// `each_inputs` returns `inputs` of each case of `cases`, in their order. The caller's thread and
/// helper threads take the cases one at a time, with at most one thread for each processor and for
/// each case; a helper that cannot start leaves its cases to the others. A panic of `inputs` on a
/// helper resumes on the caller's thread.
fn each_inputs(
    cases: &[&Case],
    source: &Path,
    inputs: &(impl Fn(&Case, &Path) -> Result<InputTexts, super::Refusal> + Sync),
) -> Vec<Result<InputTexts, super::Refusal>> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(case) = cases.get(at) else {
                return done;
            };
            done.push((at, inputs(case, source)));
        }
    };
    let threads = thread::available_parallelism()
        .map_or(1, NonZero::get)
        .min(cases.len());
    let mut done = thread::scope(|scope| {
        let helpers: Vec<_> = (1..threads)
            .filter_map(|_| thread::Builder::new().spawn_scoped(scope, work).ok())
            .collect();
        let mut done = work();
        for helper in helpers {
            done.extend(
                helper
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            );
        }
        done
    });
    done.sort_by_key(|&(at, _)| at);
    done.into_iter().map(|(_, texts)| texts).collect()
}

/// `gathered` merges the bridge's cases with the library's, taking each library case's `inputs`
/// from `inputs`. It returns the refusal or the failure of the first library case, in the cases'
/// order, that has one.
fn gathered(
    top: &Path,
    inputs: impl Fn(&Case, &Path) -> Result<InputTexts, super::Refusal> + Sync,
) -> Result<Vec<Value>, Unlisted> {
    let script = if super::run_table::all_native(RUN_TABLE) {
        Vec::new()
    } else {
        match bridge::made(top, RUN_TABLE).map_err(Unlisted::Failed)? {
            bridge::Made::Cases(cases) => cases,
            bridge::Made::Refused(sentence) => return Err(Unlisted::Refused(sentence)),
        }
        .into_iter()
        .map(checked)
        .collect::<Result<Vec<_>, _>>()
        .map_err(Unlisted::Failed)?
    };
    let mut library = Vec::new();
    if !RUN_TABLE.is_empty() {
        let source = top.join("quint");
        let refused = |refusal: super::Refusal| Unlisted::Refused(refusal.to_string());
        let cases = DISPATCH.cases(&source).map_err(refused)?;
        let cases: Vec<&Case> = cases
            .iter()
            .filter(|case| RUN_TABLE.contains(&case.fields().family.as_str()))
            .collect();
        for (case, inputs) in cases.iter().zip(each_inputs(&cases, &source, &inputs)) {
            let inputs = inputs.map_err(refused)?;
            library.push(case_value(case, &inputs).map_err(Unlisted::Failed)?);
        }
    }
    merged(script, library, RUN_TABLE).map_err(Unlisted::Failed)
}

fn text_of<'v>(case: &'v Object, member: &str) -> &'v str {
    match case.get(member) {
        Some(Value::String(text)) => text.to_str().unwrap_or(""),
        _ => "",
    }
}

/// `checked` returns `case` when its object members match [`FIELDS`] exactly in name and order, each
/// of its [`Kind`].
fn checked(case: Value) -> Result<Value, String> {
    let Value::Object(members) = &case else {
        return Err("a listed case is no object".into());
    };
    let name = text_of(members, "name");
    let named = members.len() == FIELDS.len()
        && members
            .iter()
            .zip(FIELDS)
            .all(|((key, _), (field, _))| key.to_str() == Some(field));
    if !named {
        let fields = FIELDS.map(|(field, _)| field).join(", ");
        return Err(format!(
            "the case {name:?} holds other members than {fields}, in that order"
        ));
    }
    let text = |value: &Value| matches!(value, Value::String(_));
    for ((field, kind), (_, value)) in FIELDS.iter().zip(members.iter()) {
        let fits = match kind {
            Kind::Text => text(value),
            Kind::TextOrNull => text(value) || *value == Value::Null,
            Kind::IntegerOrNull => matches!(value, Value::Integer(_) | Value::Null),
            Kind::Bool => matches!(value, Value::Bool(_)),
            Kind::Texts => matches!(value, Value::Array(items) if items.iter().all(text)),
            Kind::Pairs => matches!(value, Value::Array(items) if items.iter().all(|item| {
                matches!(item, Value::Array(pair) if pair.len() == 2 && pair.iter().all(text))
            })),
            Kind::Table => {
                matches!(value, Value::Object(table) if table.iter().all(|(_, value)| text(value)))
            }
        };
        if !fits {
            return Err(format!("the case {name:?} holds {field} as another kind"));
        }
    }
    Ok(case)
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
    for ((field, _), value) in FIELDS.iter().zip(values) {
        listed.insert(*field, value);
    }
    Ok(Value::Object(listed))
}

/// `group` indexes the [`ORDER`] group containing `family`.
struct Ranked<T> {
    group: usize,
    family: String,
    case: T,
}

/// `ranked` requires each case's [`ORDER`] group to match or follow the preceding case's group.
fn ranked<T>(cases: Vec<T>, key: impl Fn(&T) -> (&str, &str)) -> Result<Vec<Ranked<T>>, String> {
    let mut last = 0;
    let mut ranked = Vec::with_capacity(cases.len());
    for case in cases {
        let (name, family) = key(&case);
        let Some(group) = ORDER.iter().position(|group| group.contains(&family)) else {
            return Err(format!(
                "the case {name:?} names the family {family:?}, which no group of the runner's order holds"
            ));
        };
        if group < last {
            return Err(format!(
                "the case {name:?} of the family {family} comes behind a later group of the runner's order"
            ));
        }
        last = group;
        let family = family.to_owned();
        ranked.push(Ranked {
            group,
            family,
            case,
        });
    }
    Ok(ranked)
}

/// `merged` drops script cases from `registered` families and places library cases, all from
/// `registered` families, before same-group script cases and after those of earlier groups.
fn merged(
    script: Vec<Value>,
    library: Vec<Value>,
    registered: &[&str],
) -> Result<Vec<Value>, String> {
    merged_by(script, library, registered, listed_key)
}

fn listed_key(case: &Value) -> (&str, &str) {
    match case {
        Value::Object(members) => (text_of(members, "name"), text_of(members, "family")),
        _ => ("", ""),
    }
}

pub(super) fn merged_by<T>(
    script: Vec<T>,
    library: Vec<T>,
    registered: &[&str],
    key: impl Copy + Fn(&T) -> (&str, &str),
) -> Result<Vec<T>, String> {
    let mut script = ranked(script, key)?
        .into_iter()
        .filter(|case| !registered.contains(&case.family.as_str()))
        .peekable();
    let mut listed = Vec::new();
    for case in ranked(library, key)? {
        if !registered.contains(&case.family.as_str()) {
            return Err(format!(
                "the library lists a case of the family {}, which the run table leaves out",
                case.family
            ));
        }
        while let Some(earlier) = script.next_if(|earlier| earlier.group < case.group) {
            listed.push(earlier.case);
        }
        listed.push(case.case);
    }
    listed.extend(script.map(|case| case.case));
    Ok(listed)
}
