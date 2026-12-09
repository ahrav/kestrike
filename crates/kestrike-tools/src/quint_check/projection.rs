//! Projection declarations share a root prefix. Depth counts the initial state as well as each action.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use super::{Case, CaseFields, Depth, Expected, ProjectionSettings, Refusal};
use crate::json::{Integer, Value};
use crate::python;

/// A mutant's identity is its property and its ordered replacements, independent of its trigger.
#[derive(Clone, Debug)]
pub struct Mutant {
    pub name: String,
    pub property: String,
    pub witness: String,
    pub mutations: Vec<(String, String)>,
}

/// A later declaration of the same mutant name takes its original position.
#[derive(Clone, Debug, Default)]
pub struct Mutants(Vec<Mutant>);

impl FromIterator<Mutant> for Mutants {
    fn from_iter<I: IntoIterator<Item = Mutant>>(iter: I) -> Self {
        let mut positions = HashMap::new();
        let mut mutants = Vec::new();
        for mutant in iter {
            match positions.entry(mutant.name.clone()) {
                Entry::Occupied(entry) => mutants[*entry.get()] = mutant,
                Entry::Vacant(entry) => {
                    entry.insert(mutants.len());
                    mutants.push(mutant);
                }
            }
        }
        Self(mutants)
    }
}

/// Witness and mutant cases follow declaration order.
#[derive(Clone, Debug)]
pub struct Projection {
    pub settings: ProjectionSettings,
    pub prefix: Vec<String>,
    pub step: String,
    pub witnesses: Vec<String>,
    pub mutants: Mutants,
}

/// Returns the safety case, then each witness and mutant. A refusal anywhere discards the whole list.
///
/// # Errors
///
/// `BOUND` must exceed the prefix length and fit the 4,300-digit decimal conversion limit.
/// Each (`property`, `mutations`) pair must be unique across mutants, each mutant's `witness`
/// must name a declared witness, and every resulting case must pass validation.
pub fn projection_cases(family: &str, name: &str, p: &Projection) -> Result<Vec<Case>, Refusal> {
    let base = format!("{family}-{name}");
    let bound = python::int(&Value::String(
        python::ascii_digits(p.settings.bound()).into(),
    ))
    .map_err(|_| {
        Refusal(format!(
            "{base}: BOUND is not a decimal integer within the digit limit"
        ))
    })?;
    let len = p.prefix.len();
    if bound <= Integer::from(len) {
        return Err(Refusal(format!(
            "{base}: BOUND {bound} leaves no step after its prefix"
        )));
    }
    let mut extra = String::new();
    let mut step = p.step.as_str();
    if len > 0 {
        extra.push_str("  action component = any {\n");
        for (at, action) in p.prefix.iter().enumerate() {
            writeln!(extra, "    all {{ turn == {at}, {action} }},").expect("writing a string");
        }
        writeln!(extra, "    all {{ turn >= {len}, {step} }},\n  }}").expect("writing a string");
        step = "component";
    }
    let mut identities = HashSet::new();
    for m in &p.mutants.0 {
        if !identities.insert((&m.property, &m.mutations)) {
            return Err(Refusal(format!(
                "{base}: two mutants check one property under one mutation list"
            )));
        }
    }
    let fields = CaseFields {
        family: family.into(),
        settings: p.settings.settings().clone(),
        step: Some(step.into()),
        extra,
        ..CaseFields::new(format!("{base}-safety"))
    };
    let mut cases = vec![Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        depth: Some(Depth::after(&bound)),
        ..fields.clone()
    })?];
    let violation = CaseFields {
        expected: Expected::Violation,
        after: Some((len + 1).into()),
        ..fields
    };
    for witness in &p.witnesses {
        cases.push(Case::try_from(CaseFields {
            name: format!("{base}-reach-{witness}"),
            invariant: Some("unreached".into()),
            extra: format!("{}  val unreached = not({witness})\n", violation.extra),
            ..violation.clone()
        })?);
    }
    for m in &p.mutants.0 {
        let name = format!("{base}-mutant-{}", m.name);
        if !p.witnesses.contains(&m.witness) {
            return Err(Refusal(format!(
                "{name}: its trigger {} is not a witness of the projection",
                m.witness
            )));
        }
        cases.push(Case::try_from(CaseFields {
            name,
            invariant: Some(m.property.clone()),
            mutations: m.mutations.clone(),
            ..violation.clone()
        })?);
    }
    Ok(cases)
}
