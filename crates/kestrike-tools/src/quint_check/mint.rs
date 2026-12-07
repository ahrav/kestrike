//! Each mint model line beginning with `  val witness<word> =` contributes one reach case, in file order, where a
//! word character is one of Python 3.9's `\w` over Unicode 13.0.
//! Families whose instances import a single model by name share the model-copy and argument-vector builders.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::dispatch::{DISPATCH, Family, InputTexts, Module};
use super::{Case, CaseFields, Command, Depth, Expected, Refusal, Settings, forms};
use crate::fixtures::case::{module, turned};
use crate::json::Integer;
use crate::text::newlines;
use crate::{classes, python};

#[cfg(test)]
#[path = "mint_tests.rs"]
mod tests;

const BOUND: &str = "28";
const CONSTANTS: &[(&str, &str)] = &[("BOUND", BOUND), ("STARTS", "Set(0, 1)")];

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: Some("mint.qnt"),
        cases: |model| cases_with(model, MUTANTS),
    },
    inputs,
    argv: |case, quint, directory, port, _| {
        argv_of(case, quint, directory, port, "mint", step(case))
    },
    binds_traces: false,
};

static WITNESS: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"(?m)^  val (witness{}+) =", *python::WORD)));

/// `outcome` must hold after the last action in `recipe` when the run begins from `starts`.
struct Run {
    name: &'static str,
    recipe: &'static [&'static str],
    outcome: &'static str,
    starts: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Search<'a> {
    /// `after` must be in `1..=BOUND`.
    Free { after: u64 },
    /// `recipe` must hold one action or more, each nonempty, and `start` must be 0 or 1.
    Directed { recipe: &'a [&'a str], start: u64 },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Mutant<'a> {
    pub(super) name: &'a str,
    pub(super) invariant: &'a str,
    pub(super) mutation: (&'a str, &'a str),
    pub(super) search: Search<'a>,
}

#[rustfmt::skip]
const RUNS: &[Run] = &[
    Run {
        name: "mint-run-three-runs",
        recipe: &["read(1)", "ready(1)", "issue(1)", "stop(1)", "read(2)", "ready(2)", "decide(1)", "issue(2)",
                  "decide(2)", "deliver(2, 2)", "read(3)", "ready(3)", "issue(3)", "decide(3)", "deliver(3, 3)",
                  "mint(3)", "crossing(3)"],
        outcome: concat!(r#"st.rec == {e: 3, ver: 2, bind: 3} and st.incs.get(1).end == "Unknown" and "#,
                         r#"st.incs.get(2).end == "Refused" and st.commits == Set((1, 1), (3, 2)) and "#,
                         "st.acks == Set((3, 2)) and st.mints == Set((3, 6)) and st.crossings == Set((3, 6)) and ",
                         "st.quit == Set(1, 2) and st.incs.get(1).sent == 0"),
        starts: "Set(1)",
    },
    Run {
        name: "mint-run-three-runs-fresh",
        recipe: &["read(1)", "issue(1)", "stop(1)", "read(2)", "decide(1)", "issue(2)", "decide(2)", "deliver(2, 2)",
                  "read(3)", "ready(3)", "issue(3)", "decide(3)", "deliver(3, 3)", "mint(3)", "crossing(3)"],
        outcome: concat!(r#"st.rec == {e: 2, ver: 2, bind: 3} and st.incs.get(1).end == "Unknown" and "#,
                         r#"st.incs.get(2).end == "Refused" and st.commits == Set((1, 0), (3, 1)) and "#,
                         "st.acks == Set((3, 1)) and st.mints == Set((3, 4)) and st.crossings == Set((3, 4)) and ",
                         "st.quit == Set(1, 2) and st.incs.get(1).sent == 0"),
        starts: "Set(0)",
    },
    Run {
        name: "mint-run-stray-then-second-delivery",
        recipe: &["read(1)", "read(2)", "ready(1)", "ready(2)", "issue(1)", "issue(2)", "decide(1)", "decide(2)",
                  "deliver(1, 2)", "deliver(1, 1)", "deliver(2, 3)", "deliver(2, 2)"],
        outcome: concat!(
            r#"st.incs.get(1) == {phase: "issued", e: 1, ver: 0, ready: true, end: "", bump: "committed", sent: 2} and "#,
            r#"st.incs.get(2) == {phase: "issued", e: 1, ver: 0, ready: true, end: "", bump: "refused", sent: 2} and "#,
            r#"st.incs.get(3) == {phase: "idle", e: 0, ver: 0, ready: false, end: "", bump: "none", sent: 0} and "#,
            "st.rec == {e: 2, ver: 1, bind: 1} and not(st.wrote) and st.commits == Set((1, 1)) and ",
            "st.acks == Set() and st.quit == Set() and st.mints == Set() and st.crossings == Set()"),
        starts: "Set(1)",
    },
];

#[rustfmt::skip]
const ADOPTION: &[&str] = &["read(1)", "read(2)", "ready(1)", "ready(2)", "issue(1)", "issue(2)", "decide(1)",
                            "deliver(1, 1)", "mint(1)", "crossing(1)", "decide(2)", "stop(2)", "mint(2)", "crossing(2)"];
#[rustfmt::skip]
const REFUSAL: &[&str] = &["read(1)", "read(2)", "ready(1)", "ready(2)", "issue(1)", "issue(2)", "decide(1)",
                           "decide(2)", "deliver(2, 2)", "mint(2)"];
#[rustfmt::skip]
const HELD: &[&str] = &["NoEpochReuse", "MintAfterBump", "EndedMintsNothing", "CrossBehindMint", "InDomain"];
const ACCEPTED: &str = r#"val accepted = target == slot and i.phase == "issued" and i.sent == 0"#;
const CAN_MINT: &str = r#"pure def canMint(i: Inc): bool = i.phase == "acknowledged" and i.ready"#;
#[rustfmt::skip]
const LATE: (&str, &str) = (ACCEPTED,
    r#"val accepted = target == slot and (i.phase == "issued" or i.end == "Unknown") and i.sent == 0"#);
#[rustfmt::skip]
const BINDS: (&str, &str) = ("rec: {...st.rec, ver: st.rec.ver + 1}}}", "rec: {...st.rec, ver: st.rec.ver + 1, bind: 1}}}");

#[rustfmt::skip]
const fn free(name: &'static str, invariant: &'static str, after: u64, mutation: (&'static str, &'static str))
    -> Mutant<'static> { Mutant { name, invariant, mutation, search: Search::Free { after } } }

#[rustfmt::skip]
const fn directed(name: &'static str, invariant: &'static str, recipe: &'static [&'static str], start: u64,
    mutation: (&'static str, &'static str)) -> Mutant<'static> {
    Mutant { name, invariant, mutation, search: Search::Directed { recipe, start } }
}

#[rustfmt::skip]
const MUTANTS: &[Mutant<'static>] = &[
    free("mint-mutant-mint-from-the-read-phase", "MintAfterBump", 3, (CAN_MINT,
        r#"pure def canMint(i: Inc): bool = (i.phase == "acknowledged" or i.phase == "read") and i.ready"#)),
    directed("mint-mutant-lost-reply-adopts-the-record", "NoEpochReuse", ADOPTION, 1, ("held(st, slot, stopped(i))",
        r#"held(st, slot, if (i.phase == "issued" and st.rec.e > i.e) {...i, phase: "acknowledged"} else stopped(i))"#)),
    free("mint-mutant-late-reply-acknowledges", "EndedMintsNothing", 7, LATE),
    free("mint-mutant-late-reply-acknowledges-outside-the-flight", "MintAfterBump", 7, LATE),
    free("mint-mutant-stopped-slot-mints", "EndedMintsNothing", 7, (CAN_MINT, concat!(
        r#"pure def canMint(i: Inc): bool = (i.phase == "acknowledged" or i.end == "Stopped") and "#,
        r#"i.bump == "committed" and i.ready"#))),
    free("mint-mutant-reply-to-another-slot-acknowledges", "MintAfterBump", 6,
        (ACCEPTED, r#"val accepted = i.phase == "issued" and i.sent == 0"#)),
    free("mint-mutant-second-copy-acknowledges", "MintAfterBump", 7,
        (ACCEPTED, r#"val accepted = target == slot and i.phase == "issued""#)),
    directed("mint-mutant-refusal-acknowledges", "MintAfterBump", REFUSAL, 1,
        (r#"st' = if (accepted and i.bump == "committed")"#, "st' = if (accepted)")),
    free("mint-mutant-store-ignores-the-version", "NoEpochReuse", 14,
        ("val commits = st.rec.ver == i.ver", "val commits = true")),
    free("mint-mutant-commit-keeps-the-binding", "InDomain", 3,
        ("ver: st.rec.ver + 1, bind: slot}", "ver: st.rec.ver + 1, bind: st.rec.bind}")),
    free("mint-mutant-commit-keeps-the-first-binding", "InDomain", 7,
        ("bind: slot}", "bind: if (st.rec.bind > NOBODY) st.rec.bind else slot}")),
    free("mint-mutant-commit-keeps-the-value", "InDomain", 3,
        ("rec: {e: i.e + 1, ver: st.rec.ver + 1, bind: slot}", "rec: {...st.rec, ver: st.rec.ver + 1}")),
    free("mint-mutant-write-skips-a-version", "InDomain", 1,
        ("rec: {...st.rec, ver: st.rec.ver + 1}}}", "rec: {...st.rec, ver: st.rec.ver + 2}}}")),
    directed("mint-mutant-write-moves-the-binding", "InDomain", &["write"], 1, BINDS),
    directed("mint-mutant-write-moves-the-fresh-binding", "InDomain", &["write"], 0, BINDS),
    free("mint-mutant-epoch-off-the-rule", "InDomain", 6,
        ("pure def epoch(n: int): int = 2 * n + 2", "pure def epoch(n: int): int = 2 * n + 3")),
    free("mint-mutant-crossing-ahead-of-the-mint", "CrossBehindMint", 5,
        (r#"pure def canCross(i: Inc): bool = i.phase == "minted""#,
         r#"pure def canCross(i: Inc): bool = i.phase == "minted" or i.phase == "acknowledged""#)),
    free("mint-mutant-crossing-under-the-record", "CrossBehindMint", 11,
        ("crossings: st.crossings.union(Set((slot, epoch(i.e))))",
         "crossings: st.crossings.union(Set((slot, epoch(st.rec.e - 1))))")),
];

fn declaration(name: String) -> CaseFields {
    CaseFields {
        family: "mint".into(),
        ..CaseFields::new(name)
    }
}

/// Returns the typecheck, the safety check and the held invariants, `mint-bound`, one reach case for each witness
/// of `model` in file order, each directed run before its `-reached` twin, and one case for each row of `mutants`.
///
/// # Errors
///
/// Returns `Refusal` when `model` is `None`, when a row of `mutants` is outside its form (the refusal names the
/// row), or when a generated case fails its checks. The first refusal ends generation.
pub(super) fn cases_with(
    model: Option<&str>,
    mutants: &[Mutant<'_>],
) -> Result<Vec<Case>, Refusal> {
    let model =
        model.ok_or_else(|| Refusal("mint: the cases read the witnesses of mint.qnt".into()))?;
    let bound: u64 = BOUND.parse().expect("BOUND is a decimal literal");
    let depth = Depth::after(&Integer::from(bound));
    let mut cases = vec![forms::typecheck("mint")?];
    let mut safety = forms::safety("mint")?.fields().clone();
    safety.depth = Some(depth.clone());
    cases.push(Case::try_from(safety)?);
    for &name in HELD {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(name.into()),
            depth: Some(depth.clone()),
            ..declaration(format!("mint-holds-{name}"))
        })?);
    }
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), (bound + 1).to_string());
    cases.push(Case::try_from(CaseFields {
        invariant: Some("BoundCutsNoHistory".into()),
        settings,
        depth: Some(depth),
        extra: format!("  val BoundCutsNoHistory = turn <= {bound}\n"),
        ..declaration("mint-bound".into())
    })?);
    for found in WITNESS.captures_iter(model) {
        let mut reach = forms::reach("mint", &found[1])?.fields().clone();
        reach.after = Some(Integer::from(1u64));
        cases.push(Case::try_from(reach)?);
    }
    for run in RUNS {
        let len = run.recipe.len();
        let mut settings = Settings::default();
        settings.insert("STARTS".into(), run.starts.into());
        settings.insert("BOUND".into(), len.to_string());
        let [pass, reached] = forms::directed("mint", run.name, run.recipe, run.outcome)?;
        let mut pass = pass.fields().clone();
        pass.settings = settings.clone();
        cases.push(Case::try_from(pass)?);
        let mut reached = reached.fields().clone();
        reached.settings = settings;
        reached.trace = Some(Integer::from(len + 1));
        cases.push(Case::try_from(reached)?);
    }
    for m in mutants {
        cases.push(mutant_case(m, bound)?);
    }
    Ok(cases)
}

fn mutant_case(m: &Mutant<'_>, bound: u64) -> Result<Case, Refusal> {
    let valid = match m.search {
        Search::Free { after } => (1..=bound).contains(&after),
        Search::Directed { recipe, start } => {
            !recipe.is_empty() && recipe.iter().all(|action| !action.is_empty()) && start <= 1
        }
    };
    if !valid {
        return Err(Refusal(format!(
            "{}: a directed row holds invariant, mutation, a recipe of one action text or more and start, 0 or 1; \
             a free row holds invariant, mutation and after, 1 to {bound}",
            m.name
        )));
    }
    let (old, new) = m.mutation;
    let mut f = CaseFields {
        invariant: Some(m.invariant.into()),
        expected: Expected::Violation,
        mutations: vec![(old.into(), new.into())],
        ..declaration(m.name.into())
    };
    match m.search {
        Search::Free { after } => f.after = Some(Integer::from(after)),
        Search::Directed { recipe, start } => {
            f.recipe = recipe.iter().map(|&action| action.into()).collect();
            f.settings.insert("STARTS".into(), format!("Set({start})"));
            f.settings.insert("BOUND".into(), recipe.len().to_string());
        }
    }
    Case::try_from(f)
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let f = case.fields();
    let bindings = DISPATCH.constants(case)?;
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let extra = format!("{}{}", f.extra, turned(Some(&recipe)));
    model_inputs(case, source, "mint", &bindings, &extra)
}

fn step(case: &Case) -> Option<&'static str> {
    (!case.fields().recipe.is_empty()).then_some("recipe")
}

/// Returns `<model>.qnt` under `source`, read as UTF-8 with its line ends normalized and the case's mutations
/// applied, followed by `case.qnt`, which contains the generated `<model>Case` module.
///
/// # Errors
///
/// Open, read, and close errors include the model path. If both reading and closing fail, the close error
/// takes precedence. Each mutation requires exactly one match of its target in the text produced by the
/// earlier mutations; its refusal names the case.
pub(super) fn model_inputs(
    case: &Case,
    source: &Path,
    model: &str,
    bindings: &Settings,
    extra: &str,
) -> Result<InputTexts, Refusal> {
    let file = format!("{model}.qnt");
    let text = forms::mutate(
        case,
        read_model(&source.join(&file), crate::fixtures::close)?,
    )?;
    let bindings = bindings
        .entries()
        .iter()
        .map(|(name, value)| format!("{name} = {value}"))
        .collect::<Vec<_>>()
        .join(", ");
    let instance = module(&format!("{model}Case"), model, &bindings, extra);
    Ok(vec![(file, text), ("case.qnt".into(), instance)])
}

/// Reads `path` whole as UTF-8 through one descriptor, closes it with `close` and normalizes its line ends.
/// Open, read, and close errors are `<path>: <error>`; a failed close takes precedence over a failed read.
fn read_model(path: &Path, close: impl FnOnce(File) -> io::Result<()>) -> Result<String, Refusal> {
    let failed = |e: io::Error| Refusal(format!("{}: {e}", path.display()));
    let mut handle = File::open(path).map_err(failed)?;
    let mut text = String::new();
    let read = handle.read_to_string(&mut text);
    close(handle).map_err(failed)?;
    read.map_err(failed)?;
    Ok(newlines(text))
}

/// Returns arguments for typechecking `<model>.qnt` when `command` is `Typecheck`, or for verifying the case's
/// invariant on `<model>Case`.
///
/// # Errors
///
/// Verification requires `invariant`; `argv_of` returns `Refusal` when the field is `None`.
pub(super) fn argv_of(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    model: &str,
    step: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    if f.command == Command::Typecheck {
        return Ok(forms::typecheck_argv(quint, &format!("{model}.qnt")));
    }
    let invariant = f.invariant.as_deref().ok_or_else(|| {
        Refusal(format!(
            "{}: the {model} command names no invariant",
            f.name
        ))
    })?;
    Ok(forms::verify_argv(
        quint,
        directory,
        port,
        &format!("{model}Case"),
        invariant,
        step,
    ))
}
