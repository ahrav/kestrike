//! Saturation cases check each part of `INDUCTIVE` in one step from that part's initial action, the
//! reach cases, and one mutant for each row of `MUTANTS`. The verify argv ends with `--init` and the
//! case's initial action. The replay case comes last and binds the committed traces of
//! [`REPLAY_TRACES`], which the replay against the suffix log and the possibly-named set drives.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::dispatch::Module;
use super::{Case, Command, Family, Refusal, Traces, forms};
use crate::json::Integer;

#[cfg(test)]
#[path = "saturation_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "saturation";
const BOUND: &str = "8";
const INIT: &str = "init";
const FIXTURES: &str = "crates/kestrike/src/storage/saturation_replay_fixtures";
const REPLAY_TEST: &str =
    "storage::checkpoint::tests::saturation_replay::generated_saturation_traces_replay";

/// Each part holds its name, its initial action and its inductive invariant.
const INDUCTIVE: [(&str, &str, &str); 2] = [
    ("log", "initLog", "LogInductive"),
    ("slots", "initSlots", "SlotInductive"),
];

#[rustfmt::skip]
const WITNESSES: [&str; 16] = [
    "witnessRefusedChain", "witnessRefusedQueue", "witnessRefusedReserved", "witnessRefusedSlot",
    "witnessChainCleared", "witnessWrapped", "witnessQuarantined", "witnessSettled",
    "witnessTakeoverNamed", "witnessWriteBesideNamed", "witnessAbandonedPending",
    "witnessSettledByWrite", "witnessWriteBesideStep", "witnessSecondLap", "witnessReservedAgain",
    "witnessStrayBesideStep",
];

/// Each mutant holds its name, the part of [`INDUCTIVE`] whose invariant rejects it and its one
/// mutation.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, forms::Mutation); 18] = [
    ("grace-release", "slots", ("    settle,\n", "    settle,\n    nondet k = SLOTS.oneOf() graceRelease(k),\n")),
    ("abandon-frees-pending", "slots",
        (r#"slotStep("abandonPending", { ...slots, status: slots.status.set(k, left(slots, k)) })"#,
         r#"slotStep("abandonPending", { ...slots, status: slots.status.set(k, "free") })"#)),
    ("abandon-unknown", "slots",
        ("    slots.status.get(k) == \"submitted\",\n    slotStep(\"abandonPending\"",
         "    slots.status.get(k) == \"pending\",\n    slotStep(\"abandonPending\"")),
    ("left-frees-exposed", "slots", (r#"if (s.exposed.contains(k)) "quarantined" else "free""#, r#""free""#)),
    ("reserve-pending", "slots",
        (r#"count(slots, "reserved") == 0, slots.status.get(k) == "free","#,
         r#"count(slots, "reserved") == 0, slots.status.get(k) != "reserved","#)),
    ("wrap-before-floor", "log", ("capacity: minOf(log.floor, log.reserved) + J }", "capacity: log.reserved + J }")),
    ("chain-uncapped", "log", ("all { not(log.own), log.chain < CHAIN,", "all { not(log.own),")),
    ("queue-uncapped", "log",
        ("all { log.own, log.head < log.reserved, log.head - log.durable < QUEUE,",
         "all { log.own, log.head < log.reserved,")),
    ("append-past-reserved", "log",
        ("all { log.own, log.head < log.reserved, log.head - log.durable < QUEUE,",
         "all { log.own, log.head < log.capacity, log.head - log.durable < QUEUE,")),
    ("extend-past-capacity", "log", ("log.own, log.reserved < end, end <= log.capacity,", "log.own, log.reserved < end,")),
    ("write-moves-the-reserved-slot", "slots",
        (r#"else if (Set("named", "pending").contains(s.status.get(k))) left(s, k)"#,
         r#"else if (Set("named", "pending", "reserved").contains(s.status.get(k))) left(s, k)"#)),
    ("stage-ends-beside-a-step", "slots",
        ("slots.step == -2, slots.status.get(k) == \"reserved\",\n    slotStep(\"abandon\"",
         "slots.status.get(k) == \"reserved\",\n    slotStep(\"abandon\"")),
    ("room-over-a-sent-block", "log",
        ("val base = if (log.turns) log.durable else log.origin", "val base = if (log.turns) log.head else log.origin")),
    ("publish-keeps-the-start", "log",
        ("start: if (log.turns and log.own and c > log.start) c else log.start,", "start: log.start,")),
    ("stray-keeps-the-ring", "log",
        ("log' = { ...log, turns: false, stop: if (log.turns) log.durable else log.stop },",
         "log' = { ...log, stop: if (log.turns) log.durable else log.stop },")),
    ("reserve-ignores-the-flag", "slots",
        (r#"slots.status.get(k) == "quarantined", slots.reuses,"#, r#"slots.status.get(k) == "quarantined","#)),
    ("write-beside-a-step-skips-the-flag", "slots",
        ("    slots.reuses or not(slots.again),\n", "    slots.step != -2 or slots.reuses or not(slots.again),\n")),
    ("stray-leaves-the-flag", "slots",
        ("slots' = { ...slots, reuses: false, late:", "slots' = { ...slots, late:")),
];

/// Each row holds a mutant's name, the part of [`INDUCTIVE`] whose initial action it starts from, the one clause
/// that rejects it and its one mutation. A clause joined to the part's invariant shows here that it can fail.
#[rustfmt::skip]
const CLAUSES: [(&str, &str, &str, forms::Mutation); 4] = [
    ("refused-step-drops-the-reservation", "slots", "StepKeepsReservation",
        (r#"slotStep("stepRefused", { ...slots, step: -2 })"#,
         r#"slotStep("stepRefused", { ...slots, step: -2, status: SLOTS.mapBy(k => if (k == slots.step) "quarantined" else slots.status.get(k)) })"#)),
    ("second-reserve-ignores-the-flag", "slots", "SecondUseIsSettled",
        (r#"slots.status.get(k) == "quarantined", slots.reuses,"#, r#"slots.status.get(k) == "quarantined","#)),
    ("write-takes-the-named-slot", "slots", "WriteMissesNamed",
        (r#"if (slots.step == -2) slots.status.get(k) == "reserved" else"#,
         r#"if (slots.step == -2) slots.status.get(k) != "free" else"#)),
    ("refusal-moves-the-head", "log", "RefusalChangesNothing",
        ("= all { log' = log, slots' = slots, advance(name) }",
         "= all { log' = { ...log, head: log.head + 1 }, slots' = slots, advance(name) }")),
];

/// The log part's refusals, its second lap, its cleared chain and a cut above the durable end. Each reservation stands
/// where the head lies at the cut that the publication behind it names: 0, 1, 2, 4 and 5.
#[rustfmt::skip]
const LOG: &[&str] = &[
    "reserve(0)", "writeUnit(0)", "submit(0)", "send(0)", "commit(0)", "settle",
    "recordSuffix(1)", "appendBlock", "appendBlock", "extend(2)", "appendBlock", "written",
    "reserve(1)", "appendBlock", "written",
    "writeUnit(1)", "submit(1)", "send(1)", "commit(1)", "settle", "publish(1)",
    "reserve(0)", "extend(3)", "appendBlock", "written",
    "writeUnit(0)", "submit(0)", "send(0)", "commit(0)", "settle", "publish(2)",
    "takeover", "appendBlock", "recordSuffix(1)",
    "takeover", "recordSuffix(1)",
    "reserve(1)", "writeUnit(1)", "submit(1)", "send(1)", "commit(1)", "settle", "publish(4)",
    "recordSuffix(2)", "appendBlock",
    "reserve(0)", "writeUnit(0)", "submit(0)", "send(0)", "commit(0)", "settle", "publish(5)",
];
/// The slot part's quarantine and refusal, and a parked Publish that stays eligible behind the refused end of a suffix
/// step, goes stale at the committed unknown one, and has left the pending set at the acknowledged one.
#[rustfmt::skip]
const SLOTS: &[&str] = &[
    "reserve(0)", "writeUnit(0)", "submit(0)", "send(0)", "commit(0)", "settle", "recordSuffix(1)",
    "reserve(1)", "writeUnit(1)", "submit(1)", "abandonPending(1)",
    "reserve(1)", "writeUnit(1)", "submit(1)", "send(1)",
    "reserve(2)", "writeUnit(2)", "abandonStage(2)", "reserve(2)",
    "stepOut", "stepEnd", "stepOut", "writeUnit(2)", "stray(-1)", "stepEnd",
    "abandonStage(2)", "reserve(2)", "stepOut", "stepEnd", "takeover",
];
const SETTLED_BY_WRITE: &[&str] = &[
    "reserve(0)",
    "writeUnit(0)",
    "submit(0)",
    "send(0)",
    "settleByWrite",
];
/// A Publish behind a stray, whose cut gives no room and leaves the start of the tenure's suffix.
#[rustfmt::skip]
const STOPPED: &[&str] = &[
    "reserve(0)", "writeUnit(0)", "submit(0)", "send(0)", "commit(0)", "settle",
    "recordSuffix(2)", "appendBlock", "written", "stray(-1)",
    "reserve(1)", "writeUnit(1)", "submit(1)", "send(1)", "commit(1)", "settle", "publish(1)",
];
/// Each committed replay trace's name with its recipe.
pub(crate) const REPLAY_TRACES: [(&str, &[&str]); 4] = [
    ("log", LOG),
    ("slots", SLOTS),
    ("settledByWrite", SETTLED_BY_WRITE),
    ("stopped", STOPPED),
];
/// The writer's seed for the four traces. A recipe gives every action its pick but `stepEnd`, which chooses the end of
/// the step itself: under this seed the three steps of `SLOTS` end refused, unknown and acknowledged, in this order.
pub(crate) const REPLAY_SEED: u64 = 0xe;

/// Inductive cases and their mutants take `BOUND` 1, one step from the part's initial action `init`.
fn stepped(case: Case, init: &str) -> Result<Case, Refusal> {
    let mut f = case.fields().clone();
    f.settings.insert("BOUND".into(), "1".into());
    f.settings.insert("INIT".into(), init.into());
    Case::try_from(f)
}

fn inductive<'t>(
    table: &[(&str, &'t str, &'t str)],
    name: &str,
    part: &str,
) -> Result<(&'t str, &'t str), Refusal> {
    let row = table.iter().find(|(row, ..)| *row == part);
    row.map(|&(_, init, invariant)| (init, invariant))
        .ok_or_else(|| Refusal(format!("{name}: {part} names no inductive part")))
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for (part, init, invariant) in INDUCTIVE {
        let mut f = forms::safety(FAMILY_NAME)?.fields().clone();
        f.name = format!("{FAMILY_NAME}-inductive-{part}");
        f.invariant = Some(invariant.into());
        cases.push(stepped(Case::try_from(f)?, init)?);
    }
    for witness in WITNESSES {
        cases.push(forms::reach(FAMILY_NAME, witness)?);
    }
    let inductive_mutants = MUTANTS
        .iter()
        .map(|&(name, part, mutation)| (name, part, None, mutation));
    let clauses = CLAUSES
        .iter()
        .map(|&(name, part, clause, mutation)| (name, part, Some(clause), mutation));
    for (name, part, clause, mutation) in inductive_mutants.chain(clauses) {
        let name = format!("{FAMILY_NAME}-mutant-{name}");
        let (init, invariant) = inductive(&INDUCTIVE, &name, part)?;
        let trace = Some(Integer::from(2usize));
        let invariant = clause.unwrap_or(invariant);
        let mutant = forms::mutant(FAMILY_NAME, name, invariant, &[], mutation, trace)?;
        cases.push(stepped(mutant, init)?);
    }
    let mut replay = forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-replay"));
    replay.command = Command::Replay;
    cases.push(Case::try_from(replay)?);
    Ok(cases)
}

/// A typecheck checks `saturation.qnt`, and a replay runs its test. Every other case first needs an `INIT` setting, or the
/// default `init`, that names `init`, `initLog` or `initSlots`, then an invariant.
fn argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    if f.command == Command::Typecheck {
        return Ok(forms::typecheck_argv(quint, "saturation.qnt"));
    }
    if f.command == Command::Replay {
        let target = ["--test", "storage_unit"];
        return Ok(forms::target_replay_argv(&target, REPLAY_TEST));
    }
    let init = f
        .settings
        .entries()
        .iter()
        .find(|(key, _)| key == "INIT")
        .map_or(INIT, |(_, value)| value.as_str());
    if !["init", "initLog", "initSlots"].contains(&init) {
        return Err(Refusal(format!(
            "{}: unknown initial action {init}",
            f.name
        )));
    }
    let main = format!("{FAMILY_NAME}Case");
    let invariant = f.invariant.as_deref().unwrap_or_default();
    let mut argv = forms::verify_argv(quint, directory, port, &main, invariant, None);
    argv.extend(["--init".into(), init.into()]);
    if f.invariant.is_none() {
        let tlc = f.command == Command::Tlc;
        let given = argv
            .windows(2)
            .find(|pair| pair[0] == "--step")
            .map(|pair| pair[1].as_os_str());
        let reason = match f.step.as_deref().filter(|step| !step.is_empty()) {
            Some(step) if tlc && given != Some(OsStr::new(step)) => {
                format!("drops the case's step {step}")
            }
            _ if tlc && !f.recipe.is_empty() && given != Some(OsStr::new("recipe")) => {
                "drops the case's recipe".into()
            }
            _ => "needs an invariant".into(),
        };
        return Err(Refusal(format!(
            "{}: the {FAMILY_NAME} command {reason}",
            f.name
        )));
    }
    Ok(argv)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND), ("INIT", INIT)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, |_| String::new()),
    argv,
    binds_traces: Traces::Bound(|_| {
        forms::recipe_traces((FIXTURES, FAMILY_NAME, "saturation.qnt"), REPLAY_TRACES)
    }),
};
