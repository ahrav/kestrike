//! The builders use caller-supplied tables to construct rooted lineage-arm cases and reclaim-schedule cases.
//! A `Refusal` discards all cases accumulated by the builder.

use crate::fixtures::case::turned;
use crate::json::Integer;
#[cfg(target_os = "linux")]
use crate::quint_check::stepped::Stepped;
use crate::quint_check::{Case, CaseFields, Depth, Expected, Refusal};
#[cfg(target_os = "linux")]
use std::sync::LazyLock;

use super::*;

/// A reclaim root: its name, its prefix, and the turns its search runs past the prefix.
pub type ReclaimRoot = (&'static str, Vec<String>, usize);
/// An arm root mutant: its name, the property its check must violate, and its model edit.
pub type ArmRootMutant = (&'static str, &'static str, Replacement);

/// The action a reclaim search runs behind its prefix where its case names no other.
const RECLAIM_STEP: &str = "reclaimStep";

/// The generated `prefixed` action admits only `prefix[n]` at each zero-based prefix turn `n`, then admits `step`
/// (default: [`RECLAIM_STEP`]).
pub fn prefixed(prefix: &[String], step: Option<&str>) -> String {
    let step = step.unwrap_or(RECLAIM_STEP);
    if prefix.is_empty() {
        return format!("  action prefixed = {step}\n");
    }
    let actions: Vec<&str> = prefix.iter().map(String::as_str).collect();
    let picks = turned(Some(&actions));
    let picks = picks
        .strip_prefix("  action recipe = ")
        .expect("turned opens with the action recipe");
    let prefix_action = format!("  action prefix = {picks}");
    let after = prefix.len();
    format!(
        "{prefix_action}  action prefixed = any {{ prefix, all {{ turn >= {after}, {step} }} }}\n"
    )
}

/// The cases [`reclaim_cases`] gives over the family's tables, generated once a process, and
/// none where the builder refuses them, so that [`stepped`] then states nothing.
#[cfg(target_os = "linux")]
static RECLAIM_CASES: LazyLock<Vec<Case>> = LazyLock::new(|| {
    reclaim_cases(&*RECLAIM_ROOTS, &*RECLAIM_RUNS, &*RECLAIM_MUTANTS).unwrap_or_default()
});

/// `stepped` states what the reclaim wrapper of the search `case` scripts: the prefix of the
/// reclaim root whose wrapper the case's `extra` opens with behind [`RECLAIM_INIT`], as
/// [`prefixed`] writes it. Behind those turns runs [`RECLAIM_STEP`], an action narrower than the
/// model's `step`, from the start that [`RECLAIM_INIT`] defines for the case in the place of the
/// model's own `init`. The family writes its model pruned to the definitions the case reaches
/// and rewrites none of them, so the inputs are not reduced. A case the command runs under
/// another step or under none states nothing, and neither does a case that carries no reclaim
/// root's wrapper: a root of an arm, a takeover or a handoff. Nor does a case that is none of
/// [`RECLAIM_CASES`], whatever its text opens with.
#[cfg(target_os = "linux")]
pub(in crate::quint_check) fn stepped(case: &Case) -> Option<Stepped> {
    let f = case.fields();
    if f.step.as_deref() != Some("prefixed") || !RECLAIM_CASES.contains(case) {
        return None;
    }
    let carried = |prefix: &Vec<String>| {
        let wrapper = format!("{RECLAIM_INIT}{}", prefixed(prefix, None));
        f.extra.starts_with(&wrapper)
    };
    let (_, taken_over, _) = root(&*RECLAIM_ROOTS, &f.name, "takenOver").ok()?;
    let fourth_attach = [taken_over.as_slice(), &r_attach("h4", 4)].concat();
    let rooted = RECLAIM_ROOTS.iter().map(|(_, prefix, _)| prefix.clone());
    let prefix = rooted.chain([fourth_attach]).find(carried)?;
    Some(Stepped {
        step: "prefixed".into(),
        turns: prefix,
        action: RECLAIM_STEP.into(),
        model_init: false,
        reduced: false,
    })
}

fn declared(
    name: impl Into<String>,
    invariant: &str,
    mutations: Vec<(String, String)>,
) -> CaseFields {
    CaseFields {
        family: "tenure".into(),
        invariant: Some(invariant.into()),
        mutations,
        ..CaseFields::new(name)
    }
}

fn searched(mut f: CaseFields, bound: usize, extra: String) -> CaseFields {
    f.step = Some("prefixed".into());
    f.settings.insert("BOUND".into(), bound.to_string());
    f.extra = extra;
    f
}

fn passing(mut f: CaseFields, bound: usize) -> Result<Case, Refusal> {
    f.depth = Some(Depth::after(&Integer::from(bound)));
    Case::try_from(f)
}

/// The violating trace must exceed `prefix + 1` states, which puts the violation past the prefix.
fn beyond(mut f: CaseFields, prefix: usize) -> Result<Case, Refusal> {
    f.expected = Expected::Violation;
    f.after = Some(Integer::from(prefix + 1));
    Case::try_from(f)
}

fn directed(
    name: impl Into<String>,
    invariant: &str,
    recipe: &[String],
    mutations: Vec<(String, String)>,
    extra: &str,
) -> CaseFields {
    let mut f = declared(name, invariant, mutations);
    f.recipe = recipe.to_vec();
    f.settings.insert("BOUND".into(), recipe.len().to_string());
    f.extra = format!("{RECLAIM_INIT}{extra}");
    f
}

fn violated(mut f: CaseFields) -> Result<Case, Refusal> {
    f.expected = Expected::Violation;
    f.trace = Some(Integer::from(f.recipe.len() + 1));
    Case::try_from(f)
}

fn ending(name: &str, len: usize, end: &str) -> String {
    format!("  val {name} = turn == {len} implies ({end})\n")
}

/// The run passes under `invariant`; its `-reached` companion must violate `runWitness` at the last turn, so the
/// recipe reaches `end`.
fn reached(
    name: &str,
    invariant: &str,
    recipe: &[String],
    mutations: &[(String, String)],
    extra: &str,
    end: &str,
) -> Result<[Case; 2], Refusal> {
    let len = recipe.len();
    let witness = format!("  val runWitness = not(turn == {len} and ({end}))\n");
    let witnessed = directed(
        format!("{name}-reached"),
        "runWitness",
        recipe,
        mutations.to_vec(),
        &witness,
    );
    let run = directed(name, invariant, recipe, mutations.to_vec(), extra);
    Ok([Case::try_from(run)?, violated(witnessed)?])
}

pub fn arm_root_cases(
    root: &[String],
    turns: usize,
    constants: &[Replacement],
    witnesses: &[&str],
    mutants: &[ArmRootMutant],
) -> Result<Vec<Case>, Refusal> {
    let bound = bounded("tenure-takeover-afterArmReport1", root.len(), turns)?;
    let extra = prefixed(root, Some(TAKEOVER_STEP.step));
    let constants: Vec<(String, String)> = constants.iter().copied().map(edit).collect();
    let mut cases = Vec::new();
    for (name, invariant) in [
        ("afterArmReport1", "safety"),
        ("ArmFbConfirmed", "ArmFbConfirmed"),
    ] {
        let f = declared(
            format!("tenure-takeover-{name}"),
            invariant,
            constants.clone(),
        );
        cases.push(passing(searched(f, bound, extra.clone()), bound)?);
    }
    for witness in witnesses {
        let name = format!("tenure-takeover-afterArmReport1-reach-{witness}");
        let reach = format!("{extra}  val unreached = not({witness})\n");
        let f = declared(name, "unreached", constants.clone());
        cases.push(beyond(searched(f, bound, reach), root.len())?);
    }
    for &(name, invariant, mutation) in mutants {
        let name = format!("tenure-takeover-afterArmReport1-mutant-{name}");
        let f = declared(
            name,
            invariant,
            [constants.as_slice(), &[edit(mutation)]].concat(),
        );
        cases.push(beyond(searched(f, bound, extra.clone()), root.len())?);
    }
    Ok(cases)
}

pub(super) fn bounded(case: &str, prefix: usize, turns: usize) -> Result<usize, Refusal> {
    let bound = prefix.checked_add(turns);
    bound.ok_or_else(|| Refusal(format!("{case}: its bound overflows")))
}

fn run<'t>(runs: &'t [ReclaimRun], case: &str, name: &str) -> Result<&'t ReclaimRun, Refusal> {
    let found = runs.iter().find(|run| run.0 == name);
    found.ok_or_else(|| Refusal(format!("{case}: the reclaim runs hold no run {name}")))
}

fn root<'t>(roots: &'t [ReclaimRoot], case: &str, name: &str) -> Result<&'t ReclaimRoot, Refusal> {
    let found = roots.iter().find(|root| root.0 == name);
    found.ok_or_else(|| Refusal(format!("{case}: the reclaim roots hold no root {name}")))
}

fn through<'r>(recipe: &'r [String], case: &str, action: &str) -> Result<&'r [String], Refusal> {
    let at = recipe.iter().position(|a| a == action);
    let refusal = || Refusal(format!("{case}: its recipe holds no action {action}"));
    at.map(|at| &recipe[..=at]).ok_or_else(refusal)
}

pub fn reclaim_cases(
    roots: &[ReclaimRoot],
    runs: &[ReclaimRun],
    mutants: &[ReclaimMutant],
) -> Result<Vec<Case>, Refusal> {
    let safety = reclaim_safety();
    let mut cases = Vec::new();
    for (name, prefix, turns) in roots {
        let bound = bounded(&format!("tenure-reclaim-{name}-h3"), prefix.len(), *turns)?;
        let extra = format!("{RECLAIM_INIT}{}{safety}", prefixed(prefix, None));
        let alone = if ALONE_ROOTS.contains(name) {
            owner_alone()
        } else {
            Vec::new()
        };
        for n in [3, 4] {
            let hosts = if n > 3 { vec![hosts(n)] } else { Vec::new() };
            let mutations = [hosts, alone.clone()].concat();
            let f = declared(
                format!("tenure-reclaim-{name}-h{n}"),
                "reclaimSafety",
                mutations,
            );
            cases.push(passing(searched(f, bound, extra.clone()), bound)?);
        }
    }
    for (name, recipe, end, mutations) in runs {
        let len = recipe.len();
        let run_safety = format!(
            "{safety}  val runSafety = reclaimSafety and (turn == {len} implies ({end}))\n"
        );
        let name = format!("tenure-run-{name}");
        cases.extend(reached(
            &name,
            "runSafety",
            recipe,
            mutations,
            &run_safety,
            end,
        )?);
    }
    for (name, invariant, recipe, mutations) in mutants {
        let f = directed(
            format!("tenure-mutant-{name}"),
            invariant,
            recipe,
            mutations.clone(),
            "",
        );
        cases.push(violated(f)?);
    }
    cases.extend(written(roots, runs)?);
    Ok(cases)
}

type Control<'t> = (&'t str, &'t str, &'t str, Ending, Model, (&'t str, &'t str));

/// Whether a control's edit applies to the run's own model edits or to the plain model.
#[derive(Clone, Copy)]
enum Model {
    Run,
    Plain,
}

#[derive(Clone, Copy)]
enum Ending {
    Run,
    Of(&'static str),
    Bare,
}

fn control(
    runs: &[ReclaimRun],
    &(name, suffix, invariant, end, model, mutation): &Control<'_>,
) -> Result<Case, Refusal> {
    let at = format!("tenure-run-{name}-{suffix}");
    let (_, recipe, run_end, mutations) = run(runs, &at, name)?;
    let kept = match model {
        Model::Run => mutations.clone(),
        Model::Plain => Vec::new(),
    };
    let extra = match end {
        Ending::Run => ending(invariant, recipe.len(), run_end),
        Ending::Of(end) => ending(invariant, recipe.len(), end),
        Ending::Bare => String::new(),
    };
    let mutations = [kept, vec![edit(mutation)]].concat();
    violated(directed(at, invariant, recipe, mutations, &extra))
}

fn written(roots: &[ReclaimRoot], runs: &[ReclaimRun]) -> Result<Vec<Case>, Refusal> {
    let mut cases = Vec::new();
    let recipe = but_last(&REKEYED_POLL);
    let end = ending(
        "pollEnd",
        recipe.len(),
        "rc.endedPolls == Set() and kept.size() == 1",
    );
    let rekeys = vec![edit((TENURE_KEY_REKEYS, ""))];
    let name = "tenure-mutant-reclaim-tenure-key-ignores-bump";
    cases.push(violated(directed(name, "pollEnd", recipe, rekeys, &end))?);

    let recipe = [r_fenced_cas(&["h1", "h3"], "h2", 2), FOREIGN_POLL.clone()].concat();
    let len = recipe.len();
    let end = format!(
        "ev.act == \"pollRetired\" and retired.contains(\"v1\") and procs.get(2).phase == \"withdrawn\" \
         and observations.contains((2, \"trigger\", {len}))"
    );
    let extra = format!(
        "  val pollEnd = DetectedLossWithdraws and EndedOwnerServesNothing and (turn == {len} implies ({end}))\n"
    );
    let name = "tenure-run-foreignPollWithdrawsBumpedTakeover";
    cases.extend(reached(name, "pollEnd", &recipe, &[], &extra, &end)?);

    let later = (
        "deviceStep(p, \"reported\", if (registered) \"preempted\" else \"refused\", q.prkey, true),",
        "deviceStep(p, \"reported\", if (registered) \"preempted\" else \"refused\", \
         if (registered) q.prkey else \"h3\", true),",
    );
    let unshown = (
        "deviceStep(p, \"reread\", if (issuerRegistered) \"preempted\" else \"refused\", q.prkey, true),",
        "deviceStep(p, \"reread\", if (issuerRegistered) \"preempted\" else \"refused\", \
         if (issuerRegistered) q.prkey else \"h3\", true),",
    );
    let active = "val recorded = if (own and owning.exists(p => procs.get(p).phase == \"active\"))";
    let superseded = (
        "rc.poller != \"\", pollCurrent, not(retired.contains(rec.active)),",
        "rc.poller != \"\", not(retired.contains(rec.active)),",
    );
    let tenure_check = TENURE_CHECK.replace(" and liveKey(q.key)", "");
    let registered = (
        "    val registered = rc.regs.contains(q.key)\n",
        "    val registered = true\n",
    );
    let kept = (
        "    val issuerKept = rc.regs.contains(q.key)\n",
        "    val issuerKept = true\n",
    );
    let issuer = (
        "val issuerRegistered = rc.regs.contains(q.key)",
        "val issuerRegistered = true",
    );
    #[rustfmt::skip]
    let before_rejudged = [
        ("preemptAfterOwnKeyRemovedRefuses", "ignores-issuer", "refusedEnd", Ending::Of(UNREGISTERED_END),
         Model::Run, registered),
        ("preemptAfterOwnKeyRemovedRefuses", "names-later-key", "NoPreemptOfForeignKey", Ending::Bare,
         Model::Run, later),
        ("selfPreemptAfterOwnKeyRemovedRefuses", "ignores-issuer", "refusedEnd", Ending::Of(SELF_PREEMPT_END),
         Model::Plain, kept),
        ("nonHolderSelfPreemptEndsOwnRegistration", "keeps-registration", "preemptedEnd", Ending::Run,
         Model::Run, (SELF_PREEMPT_UNREGISTERS, "rc' = if (issuerKept and unregisters)")),
        ("unregisteringSelfPreemptAfterOwnKeyRemovedRefuses", "releases-unheld", "refusedEnd", Ending::Run,
         Model::Plain, (SELF_PREEMPT_RELEASES, "val releases = unregisters")),
        ("unregisteringSelfPreemptByNonHolderKeepsHolder", "releases-unheld", "heldEnd", Ending::Run,
         Model::Run, (SELF_PREEMPT_RELEASES, "val releases = issuerKept and unregisters")),
        ("drainingReportRecordsAbsence", "active-alone", "absentEnd", Ending::Run, Model::Plain, (RECORDED, active)),
    ];
    #[rustfmt::skip]
    let after_rejudged = [
        ("armPreemptAfterOwnKeyRemovedRefuses", "ignores-issuer", "refusedEnd", Ending::Run, Model::Run, issuer),
        ("armPreemptAfterOwnKeyRemovedRefuses", "names-unshown-key", "NoPreemptOfForeignKey", Ending::Bare,
         Model::Run, unshown),
        ("armOwnKeyRemovedAfterReport1Refuses", "reads-table", "refusedEnd", Ending::Run, Model::Run,
         REGISTER_READS_TABLE),
        ("pollSupersededAtLaterE", "judges", "supersededEnd", Ending::Run, Model::Plain, superseded),
        ("designationRacesEndAfterCas", "skips-reread", "rereadEnd", Ending::Run, Model::Run,
         (TENURE_CHECK, tenure_check.as_str())),
    ];
    for row in &before_rejudged {
        cases.push(control(runs, row)?);
    }

    let recipe = &*REJUDGED_HOLDER;
    let len = recipe.len();
    let extra = format!(
        "  val rejudgeEnd = EndOrder and (turn == {len} implies ({REJUDGED_HOLDER_END}))\n"
    );
    let name = "tenure-run-rejudgedHolderReportRecordsNoAbsence";
    cases.extend(reached(
        name,
        "rejudgeEnd",
        recipe,
        &takeover_unwaited(),
        &extra,
        REJUDGED_HOLDER_END,
    )?);
    for row in &after_rejudged {
        cases.push(control(runs, row)?);
    }

    let closures = [
        ("takeoverChainDepthFive", 5, "one-level", 0),
        ("takeoverChainDepthFive", 5, "one-round", 1),
        ("takeoverChainDepthFive", 5, "three-rounds", 3),
        ("ownerLostTwiceThenStandbyLost", 4, "two-rounds", 2),
    ];
    for (name, depth, suffix, rounds) in closures {
        let at = format!("tenure-run-{name}-{suffix}");
        let recipe = but_last(&run(runs, &at, name)?.1);
        let fold = (
            "1.to(REQUESTS).fold(".to_owned(),
            format!("1.to({rounds}).fold("),
        );
        let mutations = [chain_settings(depth), vec![fold]].concat();
        cases.push(violated(directed(
            at,
            "NoPreemptOfForeignKey",
            recipe,
            mutations,
            "",
        ))?);
    }

    let name = "tenure-mutant-reclaim-takeover-refuses-ended-holder";
    let recipe = through(
        &run(runs, name, "endedPredecessorFreshHostRecovers")?.1,
        name,
        "takeoverReport1(3)",
    )?;
    let len = recipe.len();
    let refuses = vec![edit(*REFUSES_ENDED_HOLDER), edit(OWNER_ALONE)];
    let stops = ending(
        "stopsShort",
        len,
        "procs.get(3).phase == \"refused\" and preempts == Set() and not(fb.keys().contains(3))",
    );
    cases.push(Case::try_from(directed(
        name,
        "stopsShort",
        recipe,
        refuses.clone(),
        &stops,
    ))?);
    let refused =
        format!("  val refused = not(turn == {len} and procs.get(3).phase == \"refused\")\n");
    cases.push(violated(directed(
        format!("{name}-reached"),
        "refused",
        recipe,
        refuses,
        &refused,
    ))?);

    let attached = r_attach("h4", 4);
    let bounds = [
        (
            "witnessFourthEntry",
            "serving",
            &[][..],
            Some([NO_END, NO_FENCE]),
        ),
        ("witnessFourthAttach", "takenOver", &attached[..], None),
    ];
    for (witness, root_name, suffix, no_end) in bounds {
        let at = format!("tenure-reach-{witness}");
        let (_, rooted, turns) = root(roots, &at, root_name)?;
        let prefix = &[rooted.as_slice(), suffix].concat();
        let bound = bounded(&at, prefix.len(), *turns)?;
        let extra = format!(
            "{RECLAIM_INIT}{}  val unreached = not({witness})\n",
            prefixed(prefix, None)
        );
        let f = searched(
            declared(at, "unreached", FOUR.clone()),
            bound,
            extra.clone(),
        );
        cases.push(beyond(f, prefix.len())?);
        if let Some(mutations) = no_end {
            let f = declared(
                "tenure-mutant-reclaim-no-end",
                "unreached",
                [FOUR.clone(), mutations.map(edit).to_vec()].concat(),
            );
            cases.push(passing(searched(f, bound, extra), bound)?);
        }
    }

    let attach = |host: &str| format!("recordAttach(\"{host}\")");
    let closed_at_events = [
        r_end(3),
        vec![attach("h4"), "attachRequest(4, true)".into()],
        r_end(4),
        vec![attach("h5")],
    ];
    let ended_preempt = ["endedPreempt(\"h2\")", "endedPreemptLands(true)"].map(String::from);
    let kept_beside = [r_end(3), vec!["readListing".into(), "pollEntries".into()]].concat();
    let reattach = through(&REPLACED, "tenure-reach-witnessReattach", &attach("h2"))?;
    #[rustfmt::skip]
    let witnesses = [
        ("witnessClosedAtLive", vec![attach("h4")], FOUR.clone()),
        ("witnessClosedAtEvents", closed_at_events.concat(), vec![hosts(5)]),
        ("witnessEndedRegistrantKept", LATE_REGISTER.clone(), [stale_register(), owner_alone()].concat()),
        ("witnessEndedPreemptRemoves", [REGISTERED_ENDED.as_slice(), &ended_preempt].concat(), owner_alone()),
        ("witnessReattach", reattach.to_vec(), FOUR.clone()),
        ("witnessKeptBesideEnded", kept_beside, Vec::new()),
        ("witnessOwnerEntryEnded", OWNER_ENDED.clone(), Vec::new()),
        ("witnessReclaimPollRetires", FOREIGN_POLL.clone(), Vec::new()),
        ("witnessEndedPreemptMovesHolder", ENDED_PREEMPT_MOVES.clone(), takeover_unwaited()),
    ];
    for (witness, recipe, mutations) in witnesses {
        let unreached = format!("  val unreached = not({witness})\n");
        cases.push(violated(directed(
            format!("tenure-reach-{witness}"),
            "unreached",
            &recipe,
            mutations,
            &unreached,
        ))?);
    }
    Ok(cases)
}

/// The family appends these cases after the reclaim cases, preserving their listed order.
pub fn ready_cases() -> Result<Vec<Case>, Refusal> {
    let safety = reclaim_safety();
    let run = |name: &str, recipe: &[String], constants: &[(String, String)], end: &str| {
        let len = recipe.len();
        let extra = format!(
            "{safety}  val runSafety = reclaimSafety and (turn == {len} implies ({end}))\n"
        );
        let name = format!("tenure-run-{name}");
        reached(&name, "runSafety", recipe, constants, &extra, end)
    };
    let dropped =
        |constants: &[(String, String)], wait: Replacement| [constants, &[edit(wait)]].concat();
    let mutant = |name: &str, recipe: &[String], mutations: Vec<(String, String)>| {
        let name = format!("tenure-mutant-reclaim-{name}");
        let f = directed(name, "EndedPreemptSparesLiveAttach", recipe, mutations, "");
        violated(f)
    };
    let mut cases = Vec::new();

    let own_fence = processes(6);
    let recipe = offered(&RESTART_BEHIND_DECISION, "restartReady(5)");
    let end = waited(5, "records");
    cases.extend(run(
        "readyWaitsOutDecidedPreempt",
        &recipe,
        &own_fence,
        &end,
    )?);
    let name = "tenure-run-readyWaitsOutDecidedPreempt-ignores-preempt";
    let extra = ending("waitEnd", recipe.len(), &end);
    let mutations = dropped(&own_fence, READY_WAITS);
    cases.push(violated(directed(
        name, "waitEnd", &recipe, mutations, &extra,
    ))?);

    let landed = acts(&[
        "endedPreemptLands(true)",
        "restartReady(5)",
        "restartReport1(5)",
    ]);
    let recipe = [RESTART_BEHIND_DECISION.clone(), landed, arm(5)].concat();
    let end = concat!(
        "fb.keys().contains(5) and holder == \"h1\" and rc.regs == Set(\"h1\") ",
        "and rc.spared == Set((\"h2\", false, false)) and rec.owner == \"h1\" and rec.e == 6 ",
        "and preempts.contains((\"h1\", \"h2\", true)) and not(retired.contains(\"v1\"))",
    );
    cases.extend(run(
        "restartBehindLandedPreemptReachesFb",
        &recipe,
        &own_fence,
        end,
    )?);

    let moves = acts(&["endedPreemptLands(true)"]);
    let recipe = [
        RESTART_BEHIND_DECISION.clone(),
        acts(&TO_ARM_REGISTER),
        moves.clone(),
    ]
    .concat();
    let unwaited = dropped(&own_fence, PREEMPT_STANDS);
    cases.push(mutant("no-wait-on-decided-preempt", &recipe, unwaited)?);
    let recipe = [RESTART_BEHIND_DECISION.clone(), moves.clone()].concat();
    let unchecked = dropped(&own_fence, LANDING_ISSUER);
    cases.push(mutant("landing-ignores-issuer", &recipe, unchecked)?);

    let unfenced = unfenced_processes(5);
    let recipe = offered(&TAKEOVER_BEHIND_DECISION, "takeoverReport1(3)");
    let end = waited(3, "bumped");
    cases.extend(run(
        "takeoverRegisterWaitsOutDecidedPreempt",
        &recipe,
        &unfenced,
        &end,
    )?);
    let mutations = dropped(&unfenced, TAKEOVER_REGISTER_WAITS);
    let name = "takeover-register-ignores-decided-preempt";
    cases.push(mutant(name, &ENDED_PREEMPT_MOVES, mutations)?);

    let unfenced = unfenced_processes(7);
    let recipe = offered(
        &ARM_BEHIND_DECISION,
        "restartRegister(5), restartDeviceFail(5)",
    );
    let end = waited(5, "bumped");
    cases.extend(run(
        "armRegisterWaitsOutDecidedPreempt",
        &recipe,
        &unfenced,
        &end,
    )?);
    let name = "tenure-run-armRegisterWaitsOutDecidedPreempt-fails-ahead-of-landing";
    let extra = ending("waitEnd", recipe.len(), &end);
    let mutations = dropped(&unfenced, ARM_FAILED_REGISTER_WAITS);
    cases.push(violated(directed(
        name, "waitEnd", &recipe, mutations, &extra,
    ))?);
    let recipe = [
        ARM_BEHIND_DECISION.clone(),
        acts(&["restartRegister(5)"]),
        moves,
    ]
    .concat();
    let mutations = dropped(&unfenced, ARM_REGISTER_WAITS);
    cases.push(mutant(
        "arm-register-ignores-decided-preempt",
        &recipe,
        mutations,
    )?);

    let unfenced = unfenced_processes(5);
    let prefix = DECIDED_PREEMPT.as_slice();
    let name = "tenure-reclaim-afterDecidedPreempt";
    let bound = bounded(name, prefix.len(), SEARCH_TURNS)?;
    let extra = format!("{RECLAIM_INIT}{}{safety}", prefixed(prefix, None));
    let unwaited = dropped(&unfenced, PREEMPT_STANDS);
    let f = declared(name, "reclaimSafety", unfenced);
    cases.push(passing(searched(f, bound, extra.clone()), bound)?);
    let name = format!("{name}-mutant-no-wait-on-decided-preempt");
    let f = declared(name, "EndedPreemptSparesLiveAttach", unwaited);
    cases.push(beyond(searched(f, bound, extra), prefix.len())?);

    let name = "tenure-reach-witnessEndedPreemptMovesHolder-registerAheadOfDecision";
    let unreached = "  val unreached = not(witnessEndedPreemptMovesHolder)\n";
    cases.push(violated(directed(
        name,
        "unreached",
        &REGISTER_AHEAD_OF_DECISION,
        unfenced_processes(7),
        unreached,
    ))?);

    let moving = |edits: &[Replacement]| {
        let edits = edits.iter().copied().map(edit).collect();
        [takeover_unwaited(), edits].concat()
    };
    let name = "tenure-mutant-reclaim-landing-leaves-holder";
    let leaves = moving(&[LANDING_LEAVES_HOLDER]);
    let f = directed(name, "unreached", &ENDED_PREEMPT_MOVES, leaves, unreached);
    cases.push(Case::try_from(f)?);
    let name = "landing-moves-holder-unrecorded";
    let unrecorded = moving(&[LANDING_MOVES_UNRECORDED]);
    cases.push(mutant(name, &ENDED_PREEMPT_MOVES, unrecorded)?);

    let two = unfenced_processes(6);
    let recipe = [
        FIRST_LANDED.clone(),
        acts(&["any { restartReady(5), besideLands(true) }"]),
    ]
    .concat();
    let end = concat!(
        "ev.act == \"endedPreemptLands\" and ev.id == 1 and procs.get(5).phase == \"records\" ",
        "and rc.due == \"\" and st.beside == Set() and rc.spared == Set((\"h2\", false, false)) ",
        "and holder == \"h1\" and rc.regs == Set(\"h1\") and not(retired.contains(\"v1\"))",
    );
    cases.extend(run("readyWaitsOutTheLaterLanding", &recipe, &two, end)?);
    let name = "tenure-run-readyWaitsOutTheLaterLanding-first-landing-ends-both";
    let extra = ending("waitEnd", recipe.len(), end);
    let mutations = dropped(&two, FIRST_LANDING_ENDS_BOTH);
    cases.push(violated(directed(
        name, "waitEnd", &recipe, mutations, &extra,
    ))?);

    let recipe = offered(&BESIDE_LANDED, "takeoverReport1(5)");
    let end = concat!(
        "ev.act == \"endedPreemptLands\" and ev.id == 0 and procs.get(5).phase == \"bumped\" ",
        "and rc.due == \"\" and st.beside == Set() and rc.spared == Set((\"h2\", false, false)) ",
        "and holder == \"h1\" and rc.regs == Set(\"h1\") and not(retired.contains(\"v1\"))",
    );
    cases.extend(run("registerWaitsOutTheLaterLanding", &recipe, &two, end)?);
    let name = "tenure-run-registerWaitsOutTheLaterLanding-first-landing-ends-both";
    let extra = ending("waitEnd", recipe.len(), end);
    let mutations = dropped(&two, BESIDE_LANDING_ENDS_BOTH);
    cases.push(violated(directed(
        name, "waitEnd", &recipe, mutations, &extra,
    ))?);

    let prefix = TWO_ISSUERS_ON_OWN_FENCE.as_slice();
    let name = "tenure-reclaim-afterTwoDecisions";
    let bound = bounded(name, prefix.len(), BESIDE_TURNS)?;
    let extra = format!(
        "{RECLAIM_INIT}{}{safety}{ISSUERS_WAIT}",
        prefixed(prefix, Some("besideStep"))
    );
    let own = processes(5);
    let f = declared(name, "issuerSafety", own.clone());
    cases.push(passing(searched(f, bound, extra.clone()), bound)?);
    for (suffix, wait) in [
        ("no-wait-on-decided-preempt", PREEMPT_STANDS),
        ("first-landing-ends-both", FIRST_LANDING_ENDS_BOTH),
        ("beside-landing-ends-both", BESIDE_LANDING_ENDS_BOTH),
    ] {
        let name = format!("{name}-mutant-{suffix}");
        let f = declared(name, "IssuersWait", dropped(&own, wait));
        cases.push(beyond(searched(f, bound, extra.clone()), prefix.len())?);
    }
    Ok(cases)
}
