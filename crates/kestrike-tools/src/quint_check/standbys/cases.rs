use super::roots::{CONSTANTS, WITNESSES, fenced_cases, root_cases};
use super::tables::{MUTANTS, MutantRecipeRow, RECIPES, RUNS, RecipeRow, RunRow};
use crate::json::Integer;
use crate::quint_check::{Case, CaseFields, Command, Depth, Expected, Refusal, Settings, forms};

const FAMILY: &str = "standbys";

fn fields(name: String) -> CaseFields {
    CaseFields {
        family: FAMILY.into(),
        ..CaseFields::new(name)
    }
}

fn directed(name: String, recipe: &[String], instance: Option<&Settings>) -> CaseFields {
    let mut settings = instance.cloned().unwrap_or_default();
    settings.insert("BOUND".into(), recipe.len().to_string());
    CaseFields {
        recipe: recipe.to_vec(),
        settings,
        ..fields(name)
    }
}

fn violation(mut f: CaseFields) -> Result<Case, Refusal> {
    f.expected = Expected::Violation;
    f.trace = Some(Integer::from(f.recipe.len() + 1));
    Case::try_from(f)
}

pub(super) fn cases(
    runs: &[RunRow],
    mutants: &[MutantRecipeRow],
    recipes: &[RecipeRow],
) -> Result<Vec<Case>, Refusal> {
    let bound = CONSTANTS
        .entries()
        .iter()
        .find(|(name, _)| name == "BOUND")
        .and_then(|(_, text)| text.parse::<usize>().ok())
        .expect("the family's constants bind BOUND to a decimal count");
    let mut cases = vec![forms::typecheck(FAMILY)?];
    cases.push(Case::try_from(CaseFields {
        depth: Some(Depth::after(&Integer::from(bound))),
        ..forms::safety(FAMILY)?.fields().clone()
    })?);
    cases.push(Case::try_from(CaseFields {
        command: Command::Replay,
        ..fields(format!("{FAMILY}-replay"))
    })?);
    for witness in WITNESSES {
        cases.push(Case::try_from(CaseFields {
            after: Some(Integer::from(1u64)),
            ..forms::reach(FAMILY, witness)?.fields().clone()
        })?);
    }
    for (name, recipe, outcome, checks, instance) in runs {
        let name = format!("{FAMILY}-run-{name}");
        let len = recipe.len();
        let inside = |at: i64| usize::try_from(at).is_ok_and(|at| (1..=len).contains(&at));
        if checks.iter().any(|&(at, _)| !inside(at)) {
            return Err(Refusal(format!(
                "{name}: a check names a turn outside its recipe"
            )));
        }
        let mut sorted = checks.to_vec();
        sorted.sort_unstable();
        let clauses: String = sorted
            .iter()
            .map(|(at, check)| format!(" and (turn == {at} implies ({check}))"))
            .collect();
        let run = directed(name.clone(), recipe, instance.as_ref());
        let reached = CaseFields {
            invariant: Some("runWitness".into()),
            extra: format!("  val runWitness = not(turn == {len} and ({outcome}))\n"),
            ..directed(format!("{name}-reached"), recipe, instance.as_ref())
        };
        cases.push(Case::try_from(CaseFields {
            invariant: Some("runSafety".into()),
            extra: format!(
                "  val runSafety = safety and (turn == {len} implies ({outcome})){clauses}\n"
            ),
            ..run
        })?);
        cases.push(violation(reached)?);
    }
    for (name, property, recipe, mutations, instance) in mutants {
        cases.push(violation(CaseFields {
            invariant: Some((*property).into()),
            mutations: mutations
                .iter()
                .map(|&(old, new)| (old.into(), new.into()))
                .collect(),
            ..directed(format!("{FAMILY}-mutant-{name}"), recipe, instance.as_ref())
        })?);
    }
    for (name, recipe, outcome, instance) in recipes {
        cases.push(violation(CaseFields {
            invariant: Some("unreached".into()),
            extra: format!("  val unreached = not({outcome})\n"),
            ..directed(format!("{FAMILY}-recipe-{name}"), recipe, instance.as_ref())
        })?);
    }
    Ok(cases)
}

pub(super) fn family_cases() -> Result<Vec<Case>, Refusal> {
    let mut all = cases(&RUNS, &MUTANTS, &RECIPES)?;
    all.extend(root_cases()?);
    all.extend(fenced_cases()?);
    Ok(all)
}
