//! Reachability cases follow the witness declarations in source order, including repeated declarations.

use std::sync::LazyLock;

use regex::Regex;

use super::{Case, CaseFields, Command, Expected, Refusal};
use crate::{classes, python};

const SAFETY_SECONDS: u64 = 5400;
static WITNESS: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"(?m)^  val (witness{}+) =", *python::WORD)));

pub(super) fn witnesses(model: Option<&str>) -> Result<impl Iterator<Item = &str>, Refusal> {
    let text = model.ok_or_else(|| Refusal("session.qnt: witness model is required".into()))?;
    Ok(WITNESS.captures_iter(text).map(|c| c.extract::<1>().1[0]))
}

pub(super) fn cases(model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut typecheck = CaseFields::new("typecheck");
    typecheck.command = Command::Typecheck;
    let mut replay = CaseFields::new("connect-replay");
    replay.command = Command::Replay;
    let mut simulation = CaseFields::new("simulation");
    simulation.command = Command::Simulate;
    simulation.invariant = Some("safety".into());
    let mut cases = vec![typecheck, replay, simulation];
    for name in witnesses(model)? {
        let mut reach = CaseFields::new(format!("reach-{name}"));
        reach.invariant = Some("unreached".into());
        reach.extra = format!("  val unreached = not({name})\n");
        reach.expected = Expected::Violation;
        cases.push(reach);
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
            "      else if (f.seq != c.sent) (st, { ...ev, verdict: \"stale\" })\n"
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
