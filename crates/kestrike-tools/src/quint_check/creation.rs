//! Creation cases check safety, run the reconciler's creation replay test, and check the reach cases, one
//! `creation-beside-<witness>` case for each row of the beside table, three directed runs and one
//! mutant for each listed invariant. The cases of a first creation follow: the search of `firstSafety` under the
//! model's action `first`, its reach cases, one directed run and three mutants.

use std::iter::repeat_n;
use std::sync::LazyLock;

use super::dispatch::Module;
use super::{Case, Command, Declaration, Depth, Family, Refusal, Trace, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::{Integer, Object, Value};

#[cfg(test)]
#[path = "creation_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "creation";
const BOUND: &str = "14";

/// The `creation-replay` arguments select this ignored reconciler test.
const REPLAY_TEST: &str =
    "failover::reconcile_tests::creation_replay::generated_creation_traces_replay";

const PROC: &str = "st.procs.get(st.ev.proc)";

fn op(proc: u8, name: &str, arg: u8, requests: usize) -> Vec<String> {
    let mut steps = vec![format!(r#"begin({proc}, "{name}", {arg})"#)];
    steps.extend(repeat_n(format!("request({proc})"), requests));
    steps
}

fn ends(act: &str, operation: &str, key: &str, res: &str) -> String {
    format!(
        r#"st.ev.act == "{act}" and st.ev.op == "{operation}" and st.ev.key == "{key}" and st.ev.res == "{res}""#
    )
}

/// Each witness holds its name and the predicate of the state it names.
fn witnesses() -> Vec<(&'static str, String)> {
    let event = |act: &str| format!(r#"st.ev.act == "{act}""#);
    let at = |predicate: String, pc: u8| format!("{predicate} and {PROC}.pc == {pc}");
    vec![
        (
            "ShardCreated",
            ends("write", "createShard", "shard", "created"),
        ),
        (
            "ShardFoundAtTheFirstRead",
            at(ends("read", "createShard", "shard", "found"), 0),
        ),
        (
            "ShardConflictAtTheFirstRead",
            at(ends("read", "createShard", "shard", "conflict"), 0),
        ),
        (
            "PageCreateRefusedOnAnEmptyPage",
            at(ends("read", "createShard", "page0", ""), 3),
        ),
        (
            "RaceLostToTheSameCreation",
            at(ends("read", "createShard", "shard", "found"), 6),
        ),
        (
            "Provisioned",
            ends("write", "provision", "volume", "provisioned"),
        ),
        (
            "ProvisionFound",
            ends("read", "provision", "volume", "found"),
        ),
        (
            "ProvisionConflict",
            ends("read", "provision", "volume", "conflict"),
        ),
        ("Attached", ends("write", "attach", "volume", "recorded")),
        (
            "AttachReplayed",
            ends("read", "attach", "volume", "recorded"),
        ),
        (
            "AttachConflict",
            ends("read", "attach", "volume", "conflict"),
        ),
        ("AttachAbsent", ends("read", "attach", "volume", "absent")),
        (
            "AttachWriteRefused",
            ends("write", "attach", "volume", "condition"),
        ),
        ("UnknownCommitted", event("commit")),
        ("UnknownLost", event("lost")),
        ("Held", event("hold")),
        (
            "ReleaseCommitted",
            format!(r#"{} and st.ev.res == "committed""#, event("release")),
        ),
        (
            "ReleaseRefused",
            format!(r#"{} and st.ev.res == "refused""#, event("release")),
        ),
        ("Fenced", event("fence")),
        (
            "FencedPageUnderARetry",
            at(ends("read", "createShard", "page0", ""), 6)
                + " and st.pages.get(0).fenced and st.shard.id == st.ev.arg",
        ),
        (
            "HeldCreateAfterTheWinner",
            format!(
                r#"{} and st.ev.key == "shard" and st.ev.res == "refused""#,
                event("release")
            ),
        ),
    ]
}

/// Each witness of a first creation holds its name and the predicate of the state it names. The search steps
/// under the model's action `first`.
fn first_witnesses() -> Vec<(&'static str, String)> {
    let recorded = ends("write", "createFirst", "volume", "recorded");
    vec![
        (
            "FirstCreated",
            ends("write", "createFirst", "shard", "created"),
        ),
        (
            "SecondShardCreated",
            ends("write", "createFirst", "twin", "created"),
        ),
        (
            "FirstFoundAtTheFirstRead",
            format!(
                "{} and {PROC}.pc == 0",
                ends("read", "createFirst", "shard", "found")
            ),
        ),
        (
            "SecondShardRefusedBesideTheFirst",
            format!("{recorded} and st.ev.arg == 2 and st.shard.exists"),
        ),
        (
            "RetryMeetsItsOwnVolume",
            format!("{recorded} and st.vol.shard == st.ev.arg"),
        ),
        (
            "AttachReplayedOverAFirstVolume",
            format!(
                "{} and st.vol.shard != 0",
                ends("read", "attach", "volume", "recorded")
            ),
        ),
    ]
}

/// The cases of a first creation, which step under the model's action `first` for `BOUND` steps: the search of
/// `firstSafety`, a reach case for each row of [`first_witnesses`], the run of two shards over the one volume
/// with its reach twin, and three mutants, each with the invariant it breaks at its recipe's last action.
fn first_cases() -> Result<Vec<Case>, Refusal> {
    let bound: usize = BOUND
        .parse()
        .map_err(|_| Refusal(format!("{FAMILY_NAME}: BOUND is no count of steps")))?;
    let free: Vec<String> = repeat_n("first".to_owned(), bound).collect();
    let mut safety = forms::safety(FAMILY_NAME)?.fields().clone();
    safety.name = format!("{FAMILY_NAME}-first-safety");
    safety.invariant = Some("firstSafety".into());
    safety.recipe = free.clone();
    let mut cases = vec![Case::try_from(safety)?];
    for (witness, predicate) in first_witnesses() {
        let mut f = forms::reach(FAMILY_NAME, witness)?.fields().clone();
        f.name = format!("{FAMILY_NAME}-first-reach-{witness}");
        f.extra = format!("  val unreached = not({predicate})\n");
        f.recipe = free.clone();
        cases.push(Case::try_from(f)?);
    }
    let whole = op(0, "createFirst", 1, 6);
    let two = [whole.clone(), op(1, "createFirst", 2, 2)].concat();
    let outcome = concat!(
        r#"st.ev.res == "recorded" and st.ev.arg == 2 and st.shard.exists and not(st.twin.exists) and "#,
        "st.vol.shard == 1 and st.vol.host == 1",
    );
    let name = format!("{FAMILY_NAME}-first-run-two-shards-one-volume");
    let [run, reached] = forms::directed(FAMILY_NAME, &name, &steps(&two), outcome)?;
    let mut run = run.fields().clone();
    run.extra = run.extra.replacen("= safety and", "= firstSafety and", 1);
    cases.extend([Case::try_from(run)?, reached]);
    #[rustfmt::skip]
    let mutants: [(&str, &str, Vec<String>, forms::Mutation); 3] = [
        ("refused-volume-create-judged-as-a-replay", "OneShardPerVolume",
            [whole.clone(), op(1, "createFirst", 2, 6)].concat(),
            (r#"(if (p.pc == 1) ended(p, "recorded") else {...p, pc: p.pc + 1})"#, "{...p, pc: p.pc + 1}")),
        ("shard-creation-ahead-of-its-volume", "ShardNamesItsVolume", op(0, "createFirst", 1, 4),
            ("(if (shardOf(s, p.arg).exists) replayedFirst(s, p) else {...p, pc: 1})",
             "(if (shardOf(s, p.arg).exists) replayedFirst(s, p) else {...p, pc: 3})")),
        ("first-volume-provisioning", "ShardNamesItsVolume", whole,
            ("{...s, vol: {state: FRESH, host: w.arg, ver: 1, shard: w.arg}, hosts: s.hosts.union(Set(w.arg))}",
             "{...s, vol: {state: PROVISIONING, host: 0, ver: 1, shard: w.arg}}")),
    ];
    for (name, invariant, recipe, mutation) in mutants {
        let name = format!("{FAMILY_NAME}-first-mutant-{name}");
        let recipe = steps(&recipe);
        cases.push(forms::mutant(
            FAMILY_NAME,
            name,
            invariant,
            &[&recipe],
            mutation,
            None,
        )?);
    }
    Ok(cases)
}

fn row<'t, T>(table: &'t [(&str, T)], name: &str) -> Result<&'t T, Refusal> {
    let found = table.iter().find(|(row, _)| *row == name);
    found
        .map(|(_, value)| value)
        .ok_or_else(|| Refusal(format!("{FAMILY_NAME}: no row is named {name}")))
}

fn steps(recipe: &[String]) -> Vec<&str> {
    recipe.iter().map(String::as_str).collect()
}

type Recipe = Vec<String>;
type Run = (&'static str, (Recipe, &'static str));

struct Schedules {
    create: Recipe,
    attached: Recipe,
    runs: [Run; 3],
    raced: Recipe,
    met_fence: Recipe,
}

static SCHEDULES: LazyLock<Schedules> = LazyLock::new(|| {
    let create = op(0, "createShard", 1, 4);
    let attached = [op(0, "provision", 0, 1), op(0, "attach", 1, 2)].concat();
    let race: Vec<String> = [0, 1, 1, 0, 1, 0, 1, 1, 1]
        .iter()
        .map(|proc| format!("request({proc})"))
        .collect();
    #[rustfmt::skip]
    let runs = [
        ("creation-run-create-then-replay", (
            [create.clone(), op(1, "createShard", 1, 1), op(1, "createShard", 2, 1)].concat(),
            r#"st.ev.res == "conflict" and st.shard.id == 1 and st.returned == Set(1) and st.pages.get(1).exists"#)),
        ("creation-run-racing-creations", (
            [op(0, "createShard", 1, 1), op(1, "createShard", 2, 1), race.clone()].concat(),
            r#"st.ev.res == "conflict" and st.shard.id == 1 and st.returned == Set(1)"#)),
        ("creation-run-attach-once", (
            [attached.clone(), op(1, "attach", 2, 1), op(1, "attach", 1, 1), op(1, "provision", 0, 2)].concat(),
            r#"st.ev.res == "conflict" and st.vol.host == 1 and st.witnesses == Set(1) and st.hosts == Set(1)"#)),
    ];
    let raced = [op(0, "createShard", 1, 1), op(1, "createShard", 1, 1), race].concat();
    let met_fence = [
        op(1, "createShard", 1, 1),
        create.clone(),
        vec!["fence(0)".into(), "request(1)".into(), "request(1)".into()],
    ]
    .concat();
    Schedules {
        create,
        attached,
        runs,
        raced,
        met_fence,
    }
});

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let Schedules {
        create,
        attached,
        runs,
        raced,
        met_fence,
    } = &*SCHEDULES;
    let fence = vec!["fence(0)".into()];
    let witnesses = witnesses();
    let found = row(&witnesses, "ShardFoundAtTheFirstRead")?;
    #[rustfmt::skip]
    let beside = [
        ("ShardFoundAtTheFirstRead", raced.clone(), row(&witnesses, "RaceLostToTheSameCreation")?.clone()),
        ("ShardConflictAtTheFirstRead", row(runs, "creation-run-racing-creations")?.0.clone(),
            format!("{} and {PROC}.pc == 6", ends("read", "createShard", "shard", "conflict"))),
        ("PageCreateRefusedOnAnEmptyPage", met_fence.clone(), row(&witnesses, "FencedPageUnderARetry")?.clone()),
        ("RaceLostToTheSameCreation", [create.clone(), op(1, "createShard", 1, 1)].concat(), found.clone()),
        ("FencedPageUnderARetry", [create.clone(), fence, op(1, "createShard", 1, 1)].concat(),
            format!("{found} and st.pages.get(0).fenced")),
    ];
    #[rustfmt::skip]
    let mutants: [(&str, Vec<String>, forms::Mutation); 4] = [
        ("WitnessMeansRecorded",
            [op(0, "provision", 0, 1), op(0, "attach", 1, 1), vec![r#"unknown(0, "lost")"#.into()]].concat(),
            (r#"st' = {...stored, procs: st.procs.set(p, ended(proc, "unknown")), ev:"#,
             concat!(r#"st' = {...stored, procs: st.procs.set(p, ended(proc, "unknown")), witnesses: "#,
                     r#"if (proc.op == "attach") st.witnesses.union(Set(proc.arg)) else st.witnesses, ev:"#))),
        ("OneAttachForLife", [attached.clone(), op(1, "attach", 2, 2)].concat(),
            ("    else ended(p, \"conflict\")\n  pure def event", "    else {...p, pc: 1, vver: s.vol.ver}\n  pure def event")),
        ("CreationReturnsItsOwnRecord", [create.clone(), op(1, "createShard", 2, 1)].concat(),
            (r#"ended(p, if (s.shard.id == p.arg) "found" else "conflict")"#, r#"ended(p, "found")"#)),
        ("PagesBeforeTheShard", op(0, "createShard", 1, 2),
            ("(if (s.shard.exists) replayed(s, p) else {...p, pc: 1})", "(if (s.shard.exists) replayed(s, p) else {...p, pc: 5})")),
    ];
    let mut replay = forms::typecheck(FAMILY_NAME)?.fields().clone();
    replay.name = format!("{FAMILY_NAME}-replay");
    replay.command = Command::Replay;
    let mut cases = vec![
        forms::typecheck(FAMILY_NAME)?,
        forms::safety(FAMILY_NAME)?,
        Case::try_from(replay)?,
    ];
    for (witness, predicate) in &witnesses {
        let mut f = forms::reach(FAMILY_NAME, witness)?.fields().clone();
        f.extra = format!("  val unreached = not({predicate})\n");
        cases.push(Case::try_from(f)?);
    }
    for (witness, recipe, ending) in &beside {
        let name = format!("{FAMILY_NAME}-beside-{witness}");
        let [run, _] = forms::directed(FAMILY_NAME, &name, &steps(recipe), ending)?;
        let mut f = run.fields().clone();
        let len = recipe.len();
        let unmet = row(&witnesses, witness)?;
        f.invariant = Some("beside".into());
        f.depth = Some(Depth::after(&Integer::from(len)));
        f.extra = format!("  val beside = not({unmet}) and (turn == {len} implies ({ending}))\n");
        cases.push(Case::try_from(f)?);
    }
    for (name, (recipe, outcome)) in runs {
        cases.extend(forms::directed(FAMILY_NAME, name, &steps(recipe), outcome)?);
    }
    for (invariant, recipe, mutation) in mutants {
        let name = format!("{FAMILY_NAME}-mutant-{invariant}");
        let recipe = steps(&recipe);
        cases.push(forms::mutant(
            FAMILY_NAME,
            name,
            invariant,
            &[&recipe],
            mutation,
            None,
        )?);
    }
    cases.extend(first_cases()?);
    Ok(cases)
}

const FIXTURES: &str = "crates/kestrike/src/failover/creation_replay_fixtures";
const MODEL: &str = "creation.qnt";
const DIRECTED_SEED: u64 = 0x2184;
const STEPS: usize = 24;

type DirectedRecipes = Vec<(String, Recipe)>;

#[rustfmt::skip]
static DIRECTED: LazyLock<DirectedRecipes> = LazyLock::new(|| {
    let Schedules { runs, raced, met_fence, .. } = &*SCHEDULES;
    let actions = |steps: &[&str]| steps.iter().map(|step| (*step).into()).collect::<Recipe>();
    let mut directed: DirectedRecipes = runs.iter().map(|(name, (recipe, _))| {
        (name.strip_prefix("creation-run-").unwrap_or(name).replace('-', "_"), recipe.clone())
    }).collect();
    let mut fenced = met_fence.clone();
    fenced.push("request(1)".into());
    directed.extend([
        ("racing_creations_of_one_record", raced.clone()),
        ("fenced_page_under_a_retry", fenced),
        ("unknown_outcomes_and_retries", [op(0, "createShard", 1, 1), actions(&[r#"unknown(0, "commit")"#]),
            op(0, "createShard", 1, 4), actions(&[r#"unknown(0, "lost")"#]), op(0, "createShard", 1, 5),
            actions(&[r#"unknown(0, "hold")"#, "release"]), op(1, "createShard", 1, 1)].concat()),
        ("held_create_after_the_winner", [op(0, "createShard", 2, 3), actions(&[r#"unknown(0, "hold")"#]),
            op(1, "createShard", 1, 6), actions(&["release"]), op(0, "createShard", 2, 1), actions(&["fence(1)"])].concat()),
        ("volume_unknown_outcomes", [op(0, "attach", 1, 1), op(0, "provision", 0, 0), actions(&[r#"unknown(0, "commit")"#]),
            op(0, "provision", 0, 2), op(0, "attach", 1, 1), op(1, "attach", 2, 1), actions(&[r#"unknown(0, "lost")"#, "request(1)"]),
            op(0, "attach", 1, 1), op(1, "provision", 0, 2)].concat()),
        ("racing_attaches", [op(0, "provision", 0, 1), op(0, "attach", 1, 1), op(1, "attach", 2, 1),
            actions(&["request(1)", "request(0)"]), op(0, "attach", 1, 1)].concat()),
        ("held_attach_lands", [op(0, "provision", 0, 1), op(0, "attach", 1, 1),
            actions(&[r#"unknown(0, "hold")"#, "release"]), op(0, "attach", 1, 1)].concat()),
    ].map(|(name, recipe)| (name.into(), recipe)));
    directed
});

static ACTIONS: LazyLock<Vec<(&'static str, Vec<&'static str>)>> = LazyLock::new(|| {
    DIRECTED
        .iter()
        .map(|(name, recipe)| (name.as_str(), steps(recipe)))
        .collect()
});

pub(crate) struct ReplayTrace {
    pub name: String,
    pub seed: u64,
    pub steps: usize,
    pub recipe: Option<&'static [&'static str]>,
}

pub(crate) fn replay_traces() -> impl Iterator<Item = ReplayTrace> {
    let directed = ACTIONS.iter().map(|(name, recipe)| ReplayTrace {
        name: (*name).into(),
        seed: DIRECTED_SEED,
        steps: recipe.len(),
        recipe: Some(recipe),
    });
    let seeded = (0x2185..=0x2194).map(|seed| ReplayTrace {
        name: format!("step_{seed:x}"),
        seed,
        steps: STEPS,
        recipe: None,
    });
    directed.chain(seeded)
}

fn declaration(_: &Case) -> Result<Declaration, Refusal> {
    let traces = replay_traces()
        .map(|trace| {
            let mut metadata = Object::new();
            metadata.insert("seed", Value::String(format!("{:#x}", trace.seed).into()));
            metadata.insert("steps", Value::Integer(Integer::from(trace.steps)));
            if let Some(recipe) = trace.recipe {
                metadata.insert(
                    "recipe",
                    Value::Array(
                        recipe
                            .iter()
                            .map(|&action| Value::String(action.into()))
                            .collect(),
                    ),
                );
            }
            Trace::new(trace.name, MODEL, metadata)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Declaration::new(FIXTURES, FAMILY_NAME, traces)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        if case.fields().command == Command::Replay {
            return Ok(forms::replay_argv(REPLAY_TEST));
        }
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::Bound(declaration),
};
