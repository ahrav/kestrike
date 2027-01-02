//! The binding-end family declares its cases by root: each root is a number `ROOT` takes. A root's safety,
//! reach and blocked cases search to its row of `BOUNDS`, and a case with a recipe takes the recipe's length
//! as its `BOUND`. Its witnesses are predicates over the model's state that the cases state themselves, and
//! its committed traces bind to [`declaration`].

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::LazyLock;

use super::dispatch::{Family, Module};
use super::{
    Case, CaseFields, Command, Declaration, Expected, InputTexts, Refusal, Settings, Trace, Traces,
    forms,
};
use crate::fixtures;
use crate::json::{Integer, Object, Value};
use crate::text::Text;

#[cfg(test)]
#[path = "endbind_tests.rs"]
mod tests;

pub const NAME: &str = "endbind";
pub const MODEL: &str = "endbind.qnt";
pub const CONSTANTS: &[(&str, &str)] = &[("BOUND", "9"), ("ROOT", "1")];

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases: |_| cases(),
    },
    inputs,
    argv: |case, quint, directory, port, _| command(case, quint, directory, port),
    binds_traces: Traces::None,
};
#[rustfmt::skip]
const ROOTS: &[(&str, &str)] = &[("stuck", "1"), ("free", "2"), ("stored", "3"), ("ended", "4")];
// `free` and `stored` start with more entries that take an instance, so each step has more successors, and
// their searches take one step less.
#[rustfmt::skip]
const BOUNDS: &[(&str, &str)] = &[("stuck", "9"), ("free", "8"), ("stored", "8"), ("ended", "9")];

type Recipe = Vec<String>;
/// A mutation's target and replacement.
type Mutation = (String, String);
type Change = (&'static str, &'static str);

/// `row` panics where `key` names no row of `table`; every caller names a row its table holds.
fn row(table: &[(&str, &'static str)], key: &str) -> &'static str {
    table
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, value)| *value)
        .expect("the table holds the row its caller names")
}

/// `end` gives the steps of one end of `host`'s latest entry with the directory's instance `lookup`: its
/// `begin` and `requests` requests.
fn end(proc: u32, host: u32, lookup: u32, requests: usize) -> Recipe {
    let mut steps = vec![format!(r#"begin({proc}, "end", {host}, {lookup})"#)];
    steps.extend(std::iter::repeat_n(format!("request({proc})"), requests));
    steps
}

/// `gone` gives the steps of one gone mark of `host`'s latest entry: its `begin` and `requests` requests.
fn gone(proc: u32, host: u32, requests: usize) -> Recipe {
    let mut steps = vec![format!(r#"begin({proc}, "gone", {host}, 0)"#)];
    steps.extend(std::iter::repeat_n(format!("request({proc})"), requests));
    steps
}

fn ends(act: &str, operation: &str, res: &str) -> String {
    format!(r#"st.ev.act == "{act}" and st.ev.op == "{operation}" and st.ev.res == "{res}""#)
}

fn holds(entry: u32, host: u32, kind: &str, inst: u32) -> String {
    format!(r#"st.entries[{entry}] == {{host: {host}, kind: "{kind}", inst: {inst}}}"#)
}

fn steps(literal: &[&str]) -> Recipe {
    literal.iter().map(|&step| step.into()).collect()
}

const BOUND_NOW: &str = "st.was[e].inst == 0 and st.entries[e].inst != 0";
const NAMED: &str = "st.was[st.ev.seq]";
const SHARD: &str = r#"st.ev.key == "shard""#;

fn listed(kind: &str) -> String {
    format!(
        r#"st.entries.indices().exists(e => st.entries[e].kind == "{kind}" and st.entries[e].inst == st.ev.lookup)"#
    )
}

fn over(res: &str, kind: &str) -> String {
    format!(
        r#"st.ev.act == "bind" and st.ev.res == "{res}" and first(st.was, st.ev.seq) and st.was.indices().exists(o => st.was[o].kind == "{kind}" and st.was[o].inst == st.ev.inst)"#
    )
}

/// Witness names and predicates by root, in [`ROOTS`] order.
type Witnesses = Vec<(&'static str, Vec<(&'static str, String)>)>;

#[rustfmt::skip]
static WITNESSES: LazyLock<Witnesses> = LazyLock::new(|| {
    let bind = |res: &str, rest: &str| format!(r#"st.ev.act == "bind" and st.ev.res == "{res}" and {rest}"#);
    let ending = r#"st.ev.act == "write" and st.ev.op == "end" and "#;
    let stuck = vec![
        ("EndedAsItStands", format!(
            r#"{ending}st.ev.res == "" and st.entries == st.was.replaceAt(1, {{host: 2, kind: "ended", inst: 2}})"#)),
        ("BoundInTheEndingWrite", format!(
            r#"{ending}st.entries.indices().exists(e => {BOUND_NOW} and st.entries[e].kind == "ended")"#)),
        ("EndReturned", ends("write", "end", "ended")),
        ("WriteBackRefused", ends("write", "end", "conflict")),
        ("WriteBackUnknownCommitted", format!(r#"st.ev.act == "commit" and {SHARD} and st.shard == st.swas + 1"#)),
        ("HeldWriteBackCommitted", format!("{} and {SHARD}", ends("deliver", "end", "committed"))),
        ("HeldWriteBackRefused", format!("{} and {SHARD}", ends("deliver", "end", "refused"))),
        ("EndRefusedWithNoRow", ends("read", "end", "norow")),
        ("EndRefusedOverALiveAttachsInstance", format!("{} and {}", ends("read", "end", "taken"), listed("attach"))),
        ("EndRefusedForTheOwner", ends("read", "end", "named")),
        ("EndWriteRefused", ends("write", "end", "condition")),
        ("GoneRefusedWithNoWitness", ends("read", "gone", "nowitness")),
        ("UnknownCommitted", r#"st.ev.act == "commit" and st.entries != st.was"#.into()),
        ("UnknownLost", r#"st.ev.act == "lost""#.into()),
        ("Held", r#"st.ev.act == "hold""#.into()),
        ("DeliveryCommitted", r#"st.ev.act == "deliver" and st.ev.res == "committed""#.into()),
        ("DeliveryRefused", r#"st.ev.act == "deliver" and st.ev.res == "refused""#.into()),
        ("FirstInstanceAsItStaysAnAttach", bind("admitted", r#"st.ev.kind == "attach""#)),
        ("FirstInstanceInTheWriteThatEndsIt", bind("admitted", r#"st.ev.kind == "ended""#)),
        ("SecondInstanceRefused", bind("refused", &format!("{NAMED}.inst != 0 and st.ev.inst != 0"))),
        ("LostInstanceRefused", bind("refused", &format!("{NAMED}.inst != 0 and st.ev.inst == 0"))),
        ("FirstInstanceRefusedOverALiveAttachsInstance", over("refused", "attach")),
    ];
    let free = vec![
        ("BoundToAGoneEntrysInstance", format!(
            r#"{ending}st.entries.indices().exists(e => {BOUND_NOW} and st.entries.indices().exists(g => st.entries[g].kind == "gone" and st.entries[g].inst == st.entries[e].inst))"#)),
        ("FirstInstanceAGoneEntryHeld", over("admitted", "gone")),
    ];
    // `InstanceRefusedOnAHiddenAttach` also holds for a refused bind on host 3's live attach,
    // `EndFoundAStoredEntry` for a found end on host 3, and `HiddenAttachStaysAsTheLiveOneEnds` for an end
    // write refused on its condition.
    let stored = vec![
        ("InstanceRefusedOnAnEndedEntry", bind("refused", &format!(r#"{NAMED}.kind == "ended" and {NAMED}.inst == 0"#))),
        ("InstanceRefusedOnAHiddenAttach", bind("refused", &format!(r#"{NAMED}.kind == "attach" and {NAMED}.inst == 0"#))),
        ("EndFoundAStoredEntry", format!("{} and st.entries[1].inst == 0", ends("write", "end", "found"))),
        ("NoWitnessForAStoredEntry", format!("{} and st.ev.h == 2", ends("read", "gone", "nowitness"))),
        ("HiddenAttachStaysAsTheLiveOneEnds",
         format!("{ending}{} and {}", holds(4, 3, "ended", 3), holds(2, 3, "attach", 0))),
    ];
    let ended = vec![
        ("EndFoundTheEntryEnded", ends("write", "end", "found")),
        ("EndRefusedOverAnEndedEntrysInstance", format!("{} and {}", ends("read", "end", "taken"), listed("ended"))),
        ("EndRefusedWithNoLiveEntry", ends("read", "end", "nolive")),
        ("GoneMarked", ends("write", "gone", "gone")),
        ("GoneFound", ends("read", "gone", "found")),
        ("FirstInstanceRefusedOverAnEndedEntrysInstance", over("refused", "ended")),
        ("GoneWriteRefused", ends("write", "gone", "condition")),
    ];
    vec![("stuck", stuck), ("free", free), ("stored", stored), ("ended", ended)]
});

/// `witnesses` panics where `root` has no row of [`WITNESSES`]; every caller passes a root of [`ROOTS`].
fn witnesses(root: &str) -> &'static [(&'static str, String)] {
    WITNESSES
        .iter()
        .find(|(at, _)| *at == root)
        .map(|(_, rows)| rows.as_slice())
        .expect("every root holds witnesses")
}

/// `witness` panics where `root` holds no witness named `name`; every caller names a row of [`WITNESSES`].
fn witness(root: &str, name: &str) -> &'static str {
    witnesses(root)
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, reached)| reached.as_str())
        .expect("the witness stands under its root")
}

/// Each run is its name, its root, its recipe and the outcome its last step reaches.
type Runs = Vec<(&'static str, &'static str, Recipe, String)>;

#[rustfmt::skip]
static RUNS: LazyLock<Runs> = LazyLock::new(|| {
    let binding_end = [end(0, 3, 0, 2), end(0, 3, 2, 2), end(0, 2, 0, 4), end(0, 3, 2, 2), end(0, 3, 3, 4),
                       end(1, 3, 0, 3), gone(1, 3, 3)].concat();
    vec![
        ("endbind-run-binding-end", "stuck", binding_end, format!(
            r#"st.ev.res == "gone" and {} and {} and st.ver == 4"#, holds(1, 2, "ended", 2), holds(2, 3, "gone", 3))),
        ("endbind-run-racing-ends", "stuck",
         [end(0, 3, 3, 2), end(1, 3, 3, 2), steps(&["request(1)", "request(0)", "request(1)"]), end(0, 3, 3, 3)].concat(),
         format!(r#"st.ev.res == "found" and {} and st.ver == 2"#, holds(2, 3, "ended", 3))),
        ("endbind-run-gone-instance-is-free", "free", [end(0, 3, 2, 4), end(1, 2, 2, 2)].concat(), format!(
            r#"st.ev.res == "taken" and {} and {}"#, holds(3, 3, "ended", 2), holds(2, 2, "attach", 0))),
        ("endbind-run-stored-record", "stored",
         [steps(&[r#"bind(1, "ended", 2)"#, r#"bind(1, "gone", 2)"#]), gone(0, 2, 1), end(0, 2, 2, 3),
          steps(&[r#"bind(2, "attach", 3)"#, r#"bind(2, "ended", 3)"#]), end(1, 3, 3, 4)].concat(),
         format!(r#"st.ev.res == "ended" and {} and {} and {} and st.ver == 2"#,
                 holds(1, 2, "ended", 0), holds(2, 3, "attach", 0), holds(4, 3, "ended", 3))),
    ]
});

const FIRST: &str = "es[e].inst == 0 and live(es, es[e].host) == e";
const FREE: (&str, &str) = ("(first(es, e) and not(taken(es, inst)))", "first(es, e)");
const BINDS: &str = "    else {...seen, seq: last, kind: \"ended\", inst: p.lookup}\n";
const NO_ROW: (&str, &str) = (
    "    else if (p.lookup == 0) {...seen, res: \"norow\"}\n",
    "    else if (p.lookup == 0) {...seen, seq: last, kind: \"ended\", inst: 0}\n",
);
const FORWARD: &str = r#"was == kind or (was == "attach" and kind == "ended") or (was == "ended" and kind == "gone")"#;
const FOUND: (&str, &str) = (
    "    else if (p.kind == \"\") {...read, pc: 3}\n",
    "    else if (p.kind == \"\") ended(read, \"found\")\n",
);
const TAKEN: (&str, &str) = (
    "    else if (taken(es, p.lookup)) {...seen, res: \"taken\"}\n",
    "",
);

fn mutation((old, new): (&str, &str)) -> Mutation {
    (old.into(), new.into())
}

/// Each mutant is its name, its root, the invariant its recipe's last step violates, the recipe and the
/// mutation.
type MutantRows = Vec<(&'static str, &'static str, &'static str, Recipe, Mutation)>;

#[rustfmt::skip]
static MUTANTS: LazyLock<MutantRows> = LazyLock::new(|| {
    let unbound = BINDS.replace("inst: p.lookup", "inst: 0");
    let attached = BINDS.replace(r#"kind: "ended""#, r#"kind: "attach""#);
    vec![
        ("end-drops-the-binding", "stuck", "EndBinds", end(0, 3, 3, 3), mutation((BINDS, &unbound))),
        ("end-without-a-row-ends-unbound", "stuck", "EndBinds", end(0, 3, 0, 3), mutation(NO_ROW)),
        ("binding-ahead-of-the-end", "stuck", "BindsInTheEndingWrite", end(0, 3, 3, 3), mutation((BINDS, &attached))),
        ("end-binds-a-taken-instance-twice", "stuck", "EndBindsAFreeInstance", end(0, 3, 2, 3), mutation(TAKEN)),
        ("held-end-lands-on-a-moved-record", "free", "EndBindsAFreeInstance",
         [end(0, 3, 2, 2), steps(&[r#"unknown(0, "hold")"#, r#"bind(2, "attach", 2)"#, "deliver"])].concat(),
         mutation(("st' = {...(if (lands(st, st.held)) committed(st, st.held) else st), was:",
                   "st' = {...committed(st, st.held), was:"))),
        ("end-without-a-row", "stuck", "NoRowRefuses", end(0, 3, 0, 1), mutation(NO_ROW)),
        ("end-binds-a-taken-instance", "stuck", "TakenRefuses", end(0, 3, 2, 1), mutation(TAKEN)),
        ("rule-binds-an-ended-entry", "stored", "EndedTakesNone", steps(&[r#"bind(1, "ended", 2)"#]),
         mutation((FIRST, "es[e].inst == 0 and latest(es, es[e].host) == e"))),
        ("rule-binds-a-hidden-attach", "stored", "NoLiveAttachTakesNone", steps(&[r#"bind(2, "attach", 3)"#]),
         mutation((FIRST, r#"es[e].inst == 0 and es[e].kind == "attach""#))),
        ("rule-binds-a-second-instance", "stuck", "BoundTakesNoSecond", steps(&[r#"bind(1, "attach", 3)"#]),
         mutation((FIRST, "live(es, es[e].host) == e"))),
        ("rule-binds-an-ended-entrys-instance", "ended", "OneEntryBindsAnInstance",
         steps(&[r#"bind(2, "attach", 2)"#]), mutation(FREE)),
        ("rule-binds-a-live-attachs-instance", "stuck", "OneEntryBindsAnInstance",
         steps(&[r#"bind(2, "ended", 2)"#]), mutation(FREE)),
        ("rule-moves-a-witnessed-entry", "ended", "WitnessHolds",
         [gone(0, 2, 1), steps(&[r#"bind(2, "attach", 2)"#, "request(0)"])].concat(), mutation(FREE)),
        ("rule-rebinds-a-witnessed-entry", "ended", "WitnessHolds",
         [gone(0, 2, 1), steps(&[r#"bind(1, "ended", 3)"#, "request(0)"])].concat(),
         mutation((FIRST, "latest(es, es[e].host) == e"))),
        ("rule-moves-an-attach-to-gone", "stuck", "KindMovesForward", steps(&[r#"bind(2, "gone", 3)"#]),
         mutation((FORWARD, "true"))),
        ("end-returns-over-a-refused-write-back", "stuck", "EndReturnsBehindItsWriteBack",
         [end(0, 2, 0, 3), steps(&["touch", "request(0)"])].concat(), mutation((r#""conflict""#, r#""ended""#))),
        ("found-end-skips-the-write-back", "ended", "EndReturnsBehindItsWriteBack", end(0, 2, 0, 2), mutation(FOUND)),
        ("end-drops-its-refusal", "stuck", "RefusedWritesNothing", end(0, 3, 0, 2),
         mutation(("    else if (p.res != \"\") ended(read, p.res)\n",
                   "    else if (p.res != \"\") {...read, res: \"\", pc: 3}\n"))),
        ("witness-without-an-instance", "stored", "GoneNamesItsInstance", gone(0, 2, 3),
         mutation(("    else if (es[last].kind != \"ended\" or es[last].inst == 0) -1\n",
                   "    else if (es[last].kind != \"ended\") -1\n    else if (es[last].inst == 0) last\n"))),
    ]
});

/// A blocked mutant is its name, its root, the witnesses its search leaves unreached and the mutation.
#[rustfmt::skip]
const BLOCKED: &[(&str, &str, &[&str], Change)] = &[(
    "end-counts-a-gone-instance", "free", &["BoundToAGoneEntrysInstance", "FirstInstanceAGoneEntryHeld"],
    (r#"es[e].inst == inst and (es[e].kind == "attach" or es[e].kind == "ended"))"#, "es[e].inst == inst)"),
)];

fn rooted(bound: &str, root: &str) -> Settings {
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), bound.into());
    settings.insert("ROOT".into(), root.into());
    settings
}

fn declared(name: String, settings: Settings, invariant: &str, expected: Expected) -> CaseFields {
    CaseFields {
        family: NAME.into(),
        settings,
        invariant: Some(invariant.into()),
        expected,
        ..CaseFields::new(name)
    }
}

/// # Errors
///
/// `cases` propagates the first refusal of [`Case::try_from`].
pub fn cases() -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(NAME)?];
    for &(root, number) in ROOTS {
        let settings = rooted(row(BOUNDS, root), number);
        let name = format!("endbind-{root}-safety");
        let safety = declared(name, settings.clone(), "safety", Expected::Ok);
        cases.push(Case::try_from(safety)?);
        for (witness, reached) in witnesses(root) {
            let name = format!("endbind-{root}-reach-{witness}");
            let mut reach = declared(name, settings.clone(), "unreached", Expected::Violation);
            reach.extra = format!("  val unreached = not({reached})\n");
            cases.push(Case::try_from(reach)?);
        }
    }
    for (name, root, recipe, outcome) in RUNS.iter() {
        let recipe: Vec<&str> = recipe.iter().map(String::as_str).collect();
        for run in forms::directed(NAME, name, &recipe, outcome)? {
            let mut fields = run.fields().clone();
            fields
                .settings
                .insert("ROOT".into(), row(ROOTS, root).into());
            cases.push(Case::try_from(fields)?);
        }
    }
    for (name, root, invariant, recipe, change) in MUTANTS.iter() {
        let settings = rooted(&recipe.len().to_string(), row(ROOTS, root));
        let name = format!("endbind-mutant-{name}");
        let mut mutant = declared(name, settings, invariant, Expected::Violation);
        mutant.recipe.clone_from(recipe);
        mutant.mutations.push(change.clone());
        cases.push(Case::try_from(mutant)?);
    }
    for &(name, root, unreached, change) in BLOCKED {
        let settings = rooted(row(BOUNDS, root), row(ROOTS, root));
        let name = format!("endbind-mutant-{name}");
        let mut blocked = declared(name, settings, "unreached", Expected::Ok);
        blocked.mutations.push(mutation(change));
        let reached: Vec<_> = unreached
            .iter()
            .map(|w| format!("({})", witness(root, w)))
            .collect();
        blocked.extra = format!("  val unreached = not({})\n", reached.join(" or "));
        cases.push(Case::try_from(blocked)?);
    }
    Ok(cases)
}

/// A setting the case leaves unset takes its value from [`CONSTANTS`], which holds `BOUND` and `ROOT`.
fn setting<'c>(case: &'c Case, name: &str) -> &'c str {
    let given = case.fields().settings.entries();
    given
        .iter()
        .find(|(key, _)| key == name)
        .map_or_else(|| row(CONSTANTS, name), |(_, value)| value.as_str())
}

/// `inputs` gives `endbind.qnt` after the case's mutations and `case.qnt`, the module `endbindCase` that
/// imports the model under the case's `BOUND` and `ROOT` and adds the case's definitions and its recipe.
///
/// # Errors
///
/// A failed read or decode of `<source>/endbind.qnt` names that path; a mutation target that stands other
/// than once gives `<case>: mutation target is not unique`.
pub fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let model = forms::mutate(case, super::dispatch::read_model(&source.join(MODEL))?)?;
    let f = case.fields();
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let extra = format!("{}{}", f.extra, fixtures::case::grouped(Some(&recipe)));
    let instance = instance(setting(case, "BOUND"), setting(case, "ROOT"), &extra);
    Ok(vec![(MODEL.into(), model), ("case.qnt".into(), instance)])
}

fn instance(bound: &str, root: &str, extra: &str) -> String {
    let bindings = format!("BOUND = {bound}, ROOT = {root}");
    fixtures::case::module("endbindCase", NAME, &bindings, extra)
}

/// `command` gives the typecheck argv for a `Typecheck` case and the verify argv of `endbindCase` for a
/// `Tlc` or `Simulate` case, with `--step recipe` where the case holds a recipe.
///
/// # Errors
///
/// A replay case and a verify case whose invariant is `None` return a refusal that names the case; an
/// empty invariant stands as an empty argument after `--invariant`.
pub fn command(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    let refuse = |reason: &str| Refusal(format!("{}: {reason}", f.name));
    match f.command {
        Command::Replay => Err(refuse("the endbind replay has no declared command")),
        Command::Typecheck => Ok(forms::typecheck_argv(quint, MODEL)),
        Command::Tlc | Command::Simulate => {
            let invariant = f
                .invariant
                .as_deref()
                .ok_or_else(|| refuse("a verify names an invariant"))?;
            let step = (!f.recipe.is_empty()).then_some("recipe");
            let main = "endbindCase";
            Ok(forms::verify_argv(
                quint, directory, port, main, invariant, step,
            ))
        }
    }
}

pub const FIXTURES: &str = "crates/kestrike/src/failover/endbind_replay_fixtures";
const STEPS: usize = 24;
const SEED: usize = 0x3154;
const SEEDED: usize = 0x3155;

/// Each directed trace is its name, its root and its recipe.
type Recipes = Vec<(String, &'static str, Recipe)>;

#[rustfmt::skip]
static RECIPES: LazyLock<Recipes> = LazyLock::new(|| {
    let mut recipes: Recipes = RUNS
        .iter()
        .map(|(name, root, recipe, _)| {
            let name = name.strip_prefix("endbind-run-").unwrap_or(name);
            (name.replace('-', "_"), *root, recipe.clone())
        })
        .collect();
    let own = [
        ("unknown_outcomes_of_the_end", "stuck",
         [end(0, 3, 3, 2), steps(&[r#"unknown(0, "lost")"#]), end(0, 3, 3, 2), steps(&[r#"unknown(0, "commit")"#]),
          end(0, 3, 3, 3), end(1, 2, 0, 2), steps(&[r#"unknown(1, "hold")"#, "deliver"]), end(1, 2, 0, 3)].concat()),
        ("write_back_outcomes", "stuck",
         [end(0, 2, 0, 3), steps(&["touch", "request(0)"]), end(0, 2, 0, 2), steps(&[r#"unknown(0, "lost")"#]),
          end(0, 2, 0, 2), steps(&[r#"unknown(0, "commit")"#]), end(0, 2, 0, 2),
          steps(&[r#"unknown(0, "hold")"#, "deliver"]), end(0, 2, 0, 2),
          steps(&[r#"unknown(0, "hold")"#, "touch", "deliver"]), end(0, 2, 0, 3)].concat()),
        ("racing_write_backs", "stuck",
         [end(0, 3, 3, 3), end(1, 2, 0, 3), steps(&["request(0)", "request(1)"]), end(1, 2, 0, 3)].concat()),
        ("held_end_refused_after_a_binding", "stuck",
         [end(0, 3, 3, 2), steps(&[r#"unknown(0, "hold")"#, r#"bind(2, "attach", 3)"#, "deliver"]), end(0, 3, 0, 4)]
             .concat()),
        ("other_writers_proposals", "stuck",
         [steps(&[r#"bind(1, "attach", 3)"#, r#"bind(1, "ended", 3)"#, r#"bind(1, "attach", 0)"#, r#"bind(1, "ended", 0)"#,
                  r#"bind(2, "ended", 3)"#, r#"bind(2, "ended", 1)"#, r#"bind(2, "gone", 1)"#]),
          end(0, 1, 1, 2), gone(0, 3, 3), end(0, 3, 3, 2)].concat()),
        ("racing_gone_marks", "ended", [gone(0, 2, 1), gone(1, 2, 3), steps(&["request(0)"]), gone(0, 2, 1)].concat()),
        ("gone_mark_meets_a_shared_instance", "ended",
         [gone(0, 2, 1), steps(&[r#"bind(2, "attach", 2)"#, r#"bind(2, "ended", 2)"#, r#"bind(2, "attach", 1)"#,
                                 r#"bind(2, "ended", 1)"#, "request(0)", "request(0)", r#"bind(2, "attach", 2)"#]),
          gone(0, 2, 1)].concat()),
        ("gone_write_outcomes", "ended",
         [gone(0, 2, 2), steps(&[r#"unknown(0, "hold")"#, r#"bind(2, "attach", 3)"#, "deliver"]), gone(0, 2, 2),
          steps(&[r#"unknown(0, "lost")"#]), gone(0, 2, 2), gone(1, 2, 2),
          steps(&[r#"unknown(1, "hold")"#, "deliver", "request(0)"]), gone(1, 2, 1)].concat()),
        ("end_meets_an_ended_entrys_instance", "ended",
         [end(0, 3, 2, 2), end(0, 2, 0, 3), gone(0, 2, 3), end(0, 2, 0, 2), end(1, 3, 2, 4)].concat()),
    ];
    recipes.extend(own.into_iter().map(|(name, root, recipe)| (name.into(), root, recipe)));
    recipes
});

fn seeded() -> impl Iterator<Item = (String, &'static str, usize)> {
    ROOTS.iter().enumerate().flat_map(|(at, &(root, _))| {
        let first = SEEDED + 32 * at;
        (first..first + 4).map(move |seed| (format!("step_{root}_{seed:x}"), root, seed))
    })
}

pub fn traces() -> Vec<fixtures::Trace> {
    let trace = |name: String, root: &'static str, seed: usize, recipe: &[String]| {
        let recipe: Vec<&str> = recipe.iter().map(String::as_str).collect();
        fixtures::Trace::new(
            name,
            seed as u64,
            Some(&recipe),
            STEPS,
            |steps, recipe| {
                let extra = fixtures::case::grouped(recipe);
                instance(&steps.to_string(), row(ROOTS, root), &extra)
            },
            vec![("root", Value::String(Text::from(root)))],
        )
    };
    let directed = RECIPES
        .iter()
        .map(|(name, root, recipe)| trace(name.clone(), root, SEED, recipe));
    directed
        .chain(seeded().map(|(name, root, seed)| trace(name, root, seed, &[])))
        .collect()
}

fn metadata(root: &str, seed: usize, steps: usize) -> Object {
    let mut metadata = Object::new();
    metadata.insert("root", Value::String(Text::from(root)));
    metadata.insert("seed", Value::String(Text::from(format!("{seed:#x}"))));
    metadata.insert("steps", Value::Integer(Integer::from(steps)));
    metadata
}

/// `declaration` gives the traces under [`FIXTURES`] by the `#meta` key `endbind`: each directed trace under the seed `0x3154` with its recipe, then for the roots
/// `stuck`, `free`, `stored` and `ended` at index `at` the four seeded traces `step_<root>_<seed in hex>` from
/// the seed `0x3155 + 32 * at`, each of 24 steps.
///
/// # Errors
///
/// `declaration` propagates the refusals of [`Trace::new`] and [`Declaration::new`].
pub fn declaration() -> Result<Declaration, Refusal> {
    let mut traces = Vec::new();
    for (name, root, recipe) in RECIPES.iter() {
        let mut declared = metadata(root, SEED, recipe.len());
        let recipe = recipe
            .iter()
            .map(|step| Value::String(Text::from(step.as_str())));
        declared.insert("recipe", Value::Array(recipe.collect()));
        traces.push(Trace::new(name.clone(), MODEL, declared)?);
    }
    for (name, root, seed) in seeded() {
        traces.push(Trace::new(name, MODEL, metadata(root, seed, STEPS))?);
    }
    Declaration::new(FIXTURES, NAME, traces)
}
