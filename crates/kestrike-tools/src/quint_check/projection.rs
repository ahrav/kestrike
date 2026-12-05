//! [`projection_cases`] gives the cases of one prefix-rooted projection: the projection's module stepped by
//! its `step` action after the actions of its `prefix`.

use std::fmt::Write;

use super::{Case, Error, Expected, Fields, Pairs, refused};
use crate::json::{Integer, Value};
use crate::python::{ascii_digits, int};
use crate::text::Text;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutant {
    pub name: String,
    pub property: String,
    pub witness: String,
    pub mutations: Pairs,
}

/// `settings` holds `BOUND`, the count of every action from the initial state, the prefix's included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Projection {
    pub prefix: Vec<String>,
    pub step: String,
    pub settings: Pairs,
    pub witnesses: Vec<String>,
    pub mutants: Vec<Mutant>,
}

/// `projection_cases` gives the `safety` case, one reach case for each witness and one case for each
/// mutant, or the first refusal and no case.
///
/// # Errors
///
/// [`Error::Refused`] for a `BOUND` that leaves no step after the prefix, two mutants of one property
/// and one mutation list, a mutant whose witness the projection does not declare and a case
/// [`Case::new`] refuses; for settings without `BOUND`, a `BOUND` that `int()` refuses or whose depth
/// passes `usize`, and a mutant name given twice.
pub fn projection_cases(
    family: &str,
    name: &str,
    projection: &Projection,
) -> Result<Vec<Case>, Error> {
    let base = format!("{family}-{name}");
    let bound = bound(&base, &projection.settings)?;
    let prefix = &projection.prefix;
    if bound <= Integer::from(prefix.len()) {
        return Err(refused(format!(
            "{base}: BOUND {bound} leaves no step after its prefix"
        )));
    }
    let depth = bound
        .to_string()
        .parse::<usize>()
        .ok()
        .and_then(|bound| bound.checked_add(1))
        .ok_or_else(|| refused(format!("{base}: BOUND {bound} passes the largest depth")))?;
    let mut extra = String::new();
    let mut step = projection.step.clone();
    if !prefix.is_empty() {
        extra.push_str("  action component = any {\n");
        for (at, action) in prefix.iter().enumerate() {
            writeln!(extra, "    all {{ turn == {at}, {action} }},")
                .expect("a String takes every write");
        }
        writeln!(
            extra,
            "    all {{ turn >= {}, {step} }},\n  }}",
            prefix.len()
        )
        .expect("a String takes every write");
        step = "component".to_owned();
    }
    let mutants = &projection.mutants;
    for (at, mutant) in mutants.iter().enumerate() {
        if mutants[..at].iter().any(|known| known.name == mutant.name) {
            return Err(refused(format!(
                "{base}: the mutant {} is named twice",
                Text::from(mutant.name.as_str()).repr()
            )));
        }
    }
    let identity = |mutant: &Mutant| (mutant.property.clone(), mutant.mutations.clone());
    if mutants.iter().any(|mutant| {
        mutants
            .iter()
            .filter(|other| identity(other) == identity(mutant))
            .count()
            > 1
    }) {
        return Err(refused(format!(
            "{base}: two mutants check one property under one mutation list"
        )));
    }
    let after = prefix.len() + 1;
    let rooted = |name: String, invariant: &str| Fields {
        invariant: Some(invariant.to_owned()),
        family: family.to_owned(),
        settings: projection.settings.clone(),
        step: Some(step.clone()),
        extra: extra.clone(),
        ..Fields::named(&name)
    };
    let mut cases = vec![Case::new(Fields {
        depth: Some(depth),
        ..rooted(format!("{base}-safety"), "safety")
    })?];
    for witness in &projection.witnesses {
        cases.push(Case::new(Fields {
            expected: Expected::Violation,
            after: Some(after),
            extra: format!("{extra}  val unreached = not({witness})\n"),
            ..rooted(format!("{base}-reach-{witness}"), "unreached")
        })?);
    }
    for mutant in mutants {
        let name = format!("{base}-mutant-{}", mutant.name);
        if !projection.witnesses.contains(&mutant.witness) {
            return Err(refused(format!(
                "{name}: its trigger {} is not a witness of the projection",
                mutant.witness
            )));
        }
        cases.push(Case::new(Fields {
            expected: Expected::Violation,
            mutations: mutant.mutations.clone(),
            after: Some(after),
            ..rooted(name, &mutant.property)
        })?);
    }
    Ok(cases)
}

/// `bound` reads `BOUND` as `int()` reads a text, each decimal digit of Unicode 13.0 taken at its value.
fn bound(base: &str, settings: &Pairs) -> Result<Integer, Error> {
    let Some((_, text)) = settings.iter().find(|(setting, _)| setting == "BOUND") else {
        return Err(refused(format!("{base}: the settings name no BOUND")));
    };
    int(&Value::String(Text::from(ascii_digits(text)))).map_err(|_| {
        refused(format!(
            "{base}: BOUND {} is no integer",
            Text::from(text.as_str()).repr()
        ))
    })
}
