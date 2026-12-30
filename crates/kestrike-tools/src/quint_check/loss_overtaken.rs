//! `quint/overtaken.qnt` models a second owner of one generation beside the seal of coverage page 0.

use std::path::Path;

use super::super::{Case, CaseFields, Command, Expected, InputTexts, Refusal, forms};
use super::{declaration, pair};

#[cfg(test)]
#[path = "loss_overtaken_tests.rs"]
mod tests;

pub(super) const MODEL: &str = "overtaken.qnt";
const PREFIX: &str = "loss-overtaken-";
const STATEMENT: &str = "OwnerAboveSeal";

pub(super) fn owns(case: &Case) -> bool {
    case.fields().name.starts_with(PREFIX)
}

#[derive(Clone, Copy)]
struct Instance {
    guard: bool,
    rule: bool,
    named: bool,
}

const NAMED: Instance = Instance {
    guard: true,
    rule: true,
    named: true,
};
const DESIGNATED: Instance = Instance {
    named: false,
    ..NAMED
};

impl Instance {
    fn imported(self) -> String {
        let Self { guard, rule, named } = self;
        format!(
            "  import overtaken(GUARD = {guard}, RULE = {rule}, NAMED = {named}).* from \"./overtaken\"\n"
        )
    }
}

const SAFETY: &[(&str, Instance)] = &[
    ("named", NAMED),
    ("designated", DESIGNATED),
    (
        "designated-unguarded",
        Instance {
            guard: false,
            ..DESIGNATED
        },
    ),
];

const WITNESSES: &[(&str, Instance)] = &[
    ("witnessSealed", DESIGNATED),
    ("witnessStandbyStopsSeal", NAMED),
    ("witnessFenceRefusesSeal", DESIGNATED),
    ("witnessSealRefusesNaming", DESIGNATED),
    ("witnessSuccessorServes", NAMED),
];

type Mutant = (&'static str, Instance, Option<(&'static str, &'static str)>);

const MUTANTS: &[Mutant] = &[
    (
        "seal-over-a-standby",
        Instance {
            guard: false,
            ..NAMED
        },
        None,
    ),
    (
        "name-over-an-unfenced-page",
        Instance {
            rule: false,
            ..DESIGNATED
        },
        None,
    ),
    (
        "seal-ignores-version",
        DESIGNATED,
        Some(("w' = if (p.page) loop(l", "w' = if (true) loop(l")),
    ),
];

pub(super) fn cases() -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![Case::try_from(CaseFields {
        command: Command::Typecheck,
        ..declaration(format!("{PREFIX}typecheck"))
    })?];
    for &(name, instance) in SAFETY {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(STATEMENT.into()),
            extra: instance.imported(),
            ..declaration(format!("{PREFIX}safety-{name}"))
        })?);
    }
    for &(witness, instance) in WITNESSES {
        cases.push(Case::try_from(CaseFields {
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            extra: instance.imported() + &format!("  val unreached = not({witness})\n"),
            ..declaration(format!("{PREFIX}reach-{witness}"))
        })?);
    }
    for &(name, instance, edit) in MUTANTS {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(STATEMENT.into()),
            expected: Expected::Violation,
            extra: instance.imported(),
            mutations: edit.iter().map(|&(old, new)| pair(old, new)).collect(),
            ..declaration(format!("{PREFIX}mutant-{name}"))
        })?);
    }
    Ok(cases)
}

pub(super) fn inputs(
    case: &Case,
    source: &Path,
    read: impl FnOnce(&Path) -> Result<String, Refusal>,
) -> Result<InputTexts, Refusal> {
    let model = forms::mutate(case, read(&forms::pure_joined(source, MODEL))?)?;
    let frame = format!("module lossCase {{\n{}}}\n", case.fields().extra);
    Ok(vec![(MODEL.into(), model), ("case.qnt".into(), frame)])
}
