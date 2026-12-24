//! Reachability cases follow the witness declarations in source order. A witness declaration is a line
//! `  val witness<word> =` of the model, as [`forms::witnesses`] reads it, and no other spelling. Each
//! case holds the least trace of its witness as a floor, and [`cases`] holds the names of [`LEAST`] and
//! the model's witness declarations to each other, one declaration a name.

use super::{Case, CaseFields, Command, Expected, Refusal, forms};
use crate::json::Integer;

#[cfg(test)]
#[path = "session_cases_tests.rs"]
mod tests;

/// Budget for the exhaustive search with three faults.
const SAFETY_SECONDS: u64 = 5400;

/// The states of a shortest trace to each reach witness under the family's constants, the initial state
/// among them. Each count is the trace of the first violation of `not(<witness>)` that the pinned checker
/// reports in a breadth-first search with one worker, which takes states in the order of their distance
/// from the initial state. The checker keeps the states it has seen by fingerprint, so a count is a
/// shortest trace up to a fingerprint collision of its run. A search with more workers can report a
/// longer trace first, so a reach case holds its count as a floor and no exact length.
#[rustfmt::skip]
pub(super) const LEAST: &[(&str, u64)] = &[
    ("witnessHello", 3), ("witnessStaleHello", 5), ("witnessChallenge", 4), ("witnessChallengeMismatch", 5),
    ("witnessChallengeStale", 5), ("witnessOwnerActivation", 5), ("witnessConfirmMismatch", 8),
    ("witnessConfirmRepeat", 7), ("witnessConfirmStale", 7), ("witnessReadyRepeat", 8),
    ("witnessReadyBehindRepeat", 7), ("witnessClientActivation", 6), ("witnessReadyMismatch", 7),
    ("witnessOwnerData", 8), ("witnessClientData", 8), ("witnessStaleData", 7), ("witnessOwnerStaleData", 12),
    ("witnessReplacement", 10), ("witnessDisplacement", 11), ("witnessPendingDisplaced", 6),
    ("witnessRestart", 12), ("witnessDisplacedRestart", 12), ("witnessLose", 3), ("witnessDuplicate", 3),
    ("witnessReboot", 2), ("witnessRekey", 2), ("witnessReopen", 7), ("witnessReopenWindow", 10),
    ("witnessAllActive", 12),
];

// No witness holds in the initial state, so a trace to one holds that state and one more.
const _: () = {
    let mut at = 0;
    while at < LEAST.len() {
        assert!(LEAST[at].1 >= 2);
        at += 1;
    }
};

pub(super) fn witness_model(model: Option<&str>) -> Result<&str, Refusal> {
    model.ok_or_else(|| Refusal("session.qnt: witness model is required".into()))
}

#[rustfmt::skip]
pub(super) const ACTS: &[(&str, &str)] = &[
    ("witnessOwnerData", "deliverToOwner"), ("witnessClientData", "deliverToClient"),
    ("witnessStaleData", "deliverToClient"), ("witnessOwnerStaleData", "deliverToOwner"),
    ("witnessLose", "lose"), ("witnessDuplicate", "duplicate"), ("witnessReboot", "reboot"),
    ("witnessRekey", "rekey"), ("witnessReopen", "reopen"),
];

pub(super) fn reach_action(case: &Case) -> Option<(&str, &'static str)> {
    let f = case.fields();
    let unreached = f.invariant.as_deref() == Some("unreached");
    let reach = f.family == "session" && f.expected == Expected::Violation && unreached;
    let definition = f.extra.strip_prefix("  val unreached = not(")?;
    let witness = definition.strip_suffix(")\n")?;
    let (_, action) = ACTS.iter().find(|(held, _)| reach && *held == witness)?;
    Some((witness, action))
}

/// `cases` returns the family's cases for the witness declarations of `model`. A reach case's `after` is
/// its witness's count in [`LEAST`] less one, so the judge refuses a violation's trace of fewer states
/// than that count and passes a longer one.
///
/// # Errors
///
/// `cases` returns the refusal of [`witness_model`] for no model. It returns `session.qnt: the reach
/// witness <name> has no least trace` for a declared witness that [`LEAST`] does not name, `duplicate
/// case reach-<name>` for a witness the model declares a second time, the runner's sentence for two
/// cases of one name, and `session.qnt: the least trace of <name> names no witness of the model` for a
/// name of [`LEAST`] that the model does not declare.
pub(super) fn cases(model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut typecheck = CaseFields::new("typecheck");
    typecheck.command = Command::Typecheck;
    let mut replay = CaseFields::new("connect-replay");
    replay.command = Command::Replay;
    let mut simulation = CaseFields::new("simulation");
    simulation.command = Command::Simulate;
    simulation.invariant = Some("safety".into());
    let mut cases = vec![typecheck, replay, simulation];
    let mut declared = [false; LEAST.len()];
    for name in forms::witnesses(witness_model(model)?) {
        let Some(at) = LEAST.iter().position(|(held, _)| *held == name) else {
            let reason = format!("session.qnt: the reach witness {name} has no least trace");
            return Err(Refusal(reason));
        };
        if declared[at] {
            return Err(Refusal(format!("duplicate case reach-{name}")));
        }
        declared[at] = true;
        let mut reach = CaseFields::new(format!("reach-{name}"));
        reach.invariant = Some("unreached".into());
        reach.extra = format!("  val unreached = not({name})\n");
        reach.expected = Expected::Violation;
        reach.after = Some(Integer::from(LEAST[at].1 - 1));
        cases.push(reach);
    }
    if let Some(at) = declared.iter().position(|declared| !declared) {
        let name = LEAST[at].0;
        let reason =
            format!("session.qnt: the least trace of {name} names no witness of the model");
        return Err(Refusal(reason));
    }
    let mut safety = CaseFields::new("safety");
    safety.invariant = Some("safety".into());
    safety.settings.insert("FAULTS".into(), "3".into());
    safety.deadline = Some(SAFETY_SECONDS.into());
    let mut progress = CaseFields::new("progress");
    progress.temporal = Some("progress".into());
    let mut broken = progress.clone();
    broken.name = "broken-progress".into();
    broken.settings.insert("REPEATS".into(), "-1".into());
    broken.expected = Expected::Violation;
    broken.lasso = true;
    cases.extend([safety, progress, broken]);
    cases.extend(mutants());
    cases.into_iter().map(Case::try_from).collect()
}

fn mutant(name: &str, prop: &str, old: &str, new: &str) -> CaseFields {
    let mut f = CaseFields::new(format!("mutant-{name}"));
    f.expected = Expected::Violation;
    f.invariant = Some(prop.into());
    f.mutations.push((old.into(), new.into()));
    f
}

fn mutants() -> [CaseFields; 8] {
    let mut ready = mutant(
        "ready-skips-pending",
        "activationBinds",
        concat!(
            "      else if (not(names(c.pending, f))) (st, { ...ev, verdict: \"mismatch\" })\n",
            "      else if (f.seq == 0 or f.seq < c.first or f.seq > c.sent) (st, { ...ev, verdict: \"stale\" })\n"
        ),
        "      else if (not(isSome(c.pending))) (st, { ...ev, verdict: \"mismatch\" })\n",
    );
    ready.settings.insert("FAULTS".into(), "3".into());
    let mut reboot = mutant(
        "step-drops-reboot",
        "unreached",
        "          reboot(peer), reopen(peer) },",
        "          reopen(peer) },",
    );
    reboot.extra = "  val unreached = not(witnessReboot)\n".into();
    // Removing the reboot action makes `unreached` hold throughout the search.
    reboot.expected = Expected::Ok;
    [
        mutant(
            "reuse-epoch",
            "distinctEpochs",
            "val epoch = raised.issued + 1",
            "val epoch = raised.issued",
        ),
        mutant(
            "data-ignores-epoch",
            "dataNamesActive",
            "val admitted = names(c.active, f)",
            "val admitted = handshake(c.active).client == f.client and isSome(c.active)",
        ),
        mutant(
            "hello-drops-active",
            "agreement",
            "pending: Some(h) }",
            "pending: Some(h), active: None }",
        ),
        mutant(
            "reopen-untracked",
            "agreement",
            "sendHello(s, peer, { ...c, opening: true })",
            "sendHello(s, peer, c)",
        ),
        mutant(
            "mismatch-drops-pending",
            "staleChangesNothing",
            r#"if (f.client != c.nonce) (st, { ...ev, verdict: "mismatch" })"#,
            r#"if (f.client != c.nonce) ({ ...st, clients: st.clients.set(f.peer, { ...c, pending: None }) }, { ...ev, verdict: "mismatch" })"#,
        ),
        mutant(
            "confirm-shifts-epoch",
            "activationBinds",
            "val h = { epoch: f.epoch, client: f.client }",
            "val h = { epoch: f.epoch + 1, client: f.client }",
        ),
        ready,
        reboot,
    ]
}
