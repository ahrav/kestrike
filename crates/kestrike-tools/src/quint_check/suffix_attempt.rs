//! `quint/attempt.qnt` models a stale write attempt at a payload unit that one tenure freed and reused.
//!
//! Each mutant's recipe targets a violation of its named invariant.

use std::path::Path;

use super::{Case, CaseFields, Command, Depth, Expected, FAMILY, InputTexts, Pairs, Recipe};
use super::{Refusal, forms, grouped, prefixed, read, settings};
use crate::fixtures::close;
use crate::json::Integer;

pub(super) const MODEL: &str = "attempt.qnt";
const PREFIX: &str = "suffix-attempt-";
const BOUND: usize = 18;
const REMOVED_TURNS: usize = 14;
const EARLY_TURNS: usize = 12;
const PROPERTY: &str = "StaleAttemptServesNoHit";

const BYTES_END: &str = r#"nondet c = commands.filter(c => c.part == "bytes").oneOf() terminal(c)"#;
const HEADER_END: &str =
    r#"nondet c = commands.filter(c => c.part == "header").oneOf() terminal(c)"#;
const OLD_BYTES_LAND: &str =
    r#"nondet c = ended.filter(c => c.part == "bytes" and c.id == 1).oneOf() land(c)"#;
const OLD_HEADER_LANDS: &str =
    r#"nondet c = ended.filter(c => c.part == "header" and c.id == 1).oneOf() land(c)"#;
const FILLED: &[&str] = &[
    "begin(1, 1)",
    "sendHeader",
    BYTES_END,
    HEADER_END,
    "publish",
];
const FREED_UNDER_COMMAND: &[&str] = &["begin(1, 1)", "abort", "giveBack(1)"];
const FREED_AT_FIRST_TERMINAL: &[&str] = &[
    "begin(1, 1)",
    "sendHeader",
    BYTES_END,
    "abort",
    "giveBack(1)",
];
const FREED: &[&str] = &["begin(1, 1)", "abort", BYTES_END, "giveBack(1)"];
const READ: &[&str] = &["take(1)", "answer"];
#[rustfmt::skip]
const FREED_WHOLE: &[&str] = &["begin(1, 1)", "sendHeader", BYTES_END, HEADER_END, "abort", "giveBack(1)"];
#[rustfmt::skip]
const REMOVED: Recipe = &[FILLED, &["seal", "blockDone", "remove(1)", "seal", "blockDone", "giveBack(1)"]];

const RECOVERED_REFUSED: &str = "neverRecoveredOldBytesRefused";
const WITNESSES: &[&str] = &[
    "neverFreshHit",
    "neverRecoveredHit",
    "neverOldBytesRefused",
    "neverOldHeaderRefused",
    RECOVERED_REFUSED,
];

const VISIT_UNASKED: (&str, &str) = ("val counted = right.contains(w.id)", "val counted = false");
/// The visit and the return each ask for the right, so a unit is freed under its command only where neither does.
const RIGHT_UNASKED: Pairs = &[
    VISIT_UNASKED,
    (
        "val countedAtReturn = right.contains(w.id)",
        "val countedAtReturn = false",
    ),
];
const RIGHT_ENDS_EARLY: Pairs = &[(
    "val last = commands.forall(o => o == c or o.id != c.id)",
    "val last = true",
)];
#[rustfmt::skip]
const MUTANTS: &[(&str, &str, Recipe, Pairs)] = &[
    ("visit-asks-no-right", "ReturnMeetsNoRight", &[FREED_UNDER_COMMAND], &[VISIT_UNASKED]),
    ("visit-and-return-ask-no-right", "FreeHoldsNoCommand", &[FREED_UNDER_COMMAND], RIGHT_UNASKED),
    ("right-ends-at-the-first-terminal", "FreeHoldsNoCommand", &[FREED_AT_FIRST_TERMINAL], RIGHT_ENDS_EARLY),
    ("right-ends-at-the-first-terminal-and-loses-the-entry", "KeptContractKeepsEntry",
     &[FREED_AT_FIRST_TERMINAL, &["begin(1, 1)", "sendHeader", BYTES_END,
                                  r#"nondet c = commands.filter(c => c.part == "header" and c.id == 2).oneOf() terminal(c)"#,
                                  "publish", HEADER_END]],
     RIGHT_ENDS_EARLY),
    ("read-asks-no-checksum", PROPERTY, &[FREED, FILLED, &[OLD_BYTES_LAND], READ],
     &[("val summed = read.header.sum == checksum(read.bytes)", "val summed = true")]),
    ("read-asks-the-key-alone", PROPERTY, &[FREED_WHOLE, FILLED, &[OLD_HEADER_LANDS, OLD_BYTES_LAND], READ],
     &[("val named = read.header.key == read.key and read.header.id == read.id",
        "val named = read.header.key == read.key")]),
    ("hand-off-reads-the-unit-again", PROPERTY, &[FREED, FILLED, &["take(1)", OLD_BYTES_LAND, "answer"]],
     &[("val handed = read.bytes", "val handed = bytes.get(read.unit)")]),
];

pub(super) fn owns(case: &Case) -> bool {
    case.fields().name.starts_with(PREFIX)
}

fn owned((old, new): (&str, &str)) -> (String, String) {
    (old.to_owned(), new.to_owned())
}

pub(super) fn cases() -> Result<Vec<Case>, Refusal> {
    let named = |name: &str| forms::declaration(FAMILY, format!("{PREFIX}{name}"));
    let searched = |name: &str, bound: usize| CaseFields {
        settings: settings(bound, &[]),
        ..named(name)
    };
    let depth = |bound: usize| Some(Depth::after(&Integer::from(bound)));
    let root: Vec<String> = REMOVED.concat().into_iter().map(String::from).collect();
    let removed = |name: &str| CaseFields {
        step: Some("prefixed".into()),
        extra: prefixed(&root, Some("step")),
        ..searched(name, root.len() + REMOVED_TURNS)
    };
    let mut cases = vec![
        CaseFields {
            command: Command::Typecheck,
            ..named("typecheck")
        },
        CaseFields {
            invariant: Some("attemptSafety".into()),
            depth: depth(BOUND),
            ..searched("safety", BOUND)
        },
        CaseFields {
            invariant: Some("attemptSafety".into()),
            depth: depth(root.len() + REMOVED_TURNS),
            ..removed("removed-safety")
        },
    ];
    cases.extend(WITNESSES.iter().map(|&witness| CaseFields {
        invariant: Some(witness.into()),
        expected: Expected::Violation,
        ..searched(&format!("reach-{witness}"), BOUND)
    }));
    cases.push(CaseFields {
        invariant: Some(RECOVERED_REFUSED.into()),
        expected: Expected::Violation,
        after: Some(Integer::from(root.len() + 1)),
        ..removed(&format!("removed-reach-{RECOVERED_REFUSED}"))
    });
    for &(name, property, recipe, mutations) in MUTANTS {
        let recipe = recipe.concat();
        cases.push(CaseFields {
            invariant: Some(property.into()),
            expected: Expected::Violation,
            trace: Some(Integer::from(recipe.len() + 1)),
            mutations: mutations.iter().copied().map(owned).collect(),
            settings: settings(recipe.len(), &[]),
            recipe: recipe.into_iter().map(String::from).collect(),
            ..named(&format!("mutant-{name}"))
        });
    }
    cases.push(CaseFields {
        invariant: Some(PROPERTY.into()),
        depth: depth(EARLY_TURNS),
        mutations: RIGHT_UNASKED.iter().copied().map(owned).collect(),
        ..searched("early-return-serves-no-hit", EARLY_TURNS)
    });
    cases.into_iter().map(Case::try_from).collect()
}

pub(super) fn inputs(case: &Case, source: &Path, suffix: String) -> Result<InputTexts, Refusal> {
    let f = case.fields();
    let path = forms::pure_joined(source, MODEL);
    let model =
        read(&path, close).map_err(|e| Refusal(format!("{}: {}: {e}", f.name, path.display())))?;
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let bound = BOUND.to_string();
    let text = format!(
        "module suffixCase {{\n  import suffixAttempt(BOUND = {}).* from \"./attempt\"\n{}{}}}\n",
        forms::setting(case, "BOUND", &bound),
        f.extra,
        grouped(Some(&recipe))
    );
    Ok(vec![
        (super::MODEL.into(), suffix),
        (MODEL.into(), forms::mutate(case, model)?),
        ("case.qnt".into(), text),
    ])
}
