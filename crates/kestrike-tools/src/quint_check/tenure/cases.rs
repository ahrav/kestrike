use super::family::HANDOFF_REPLAY;
use super::reclaim_cases::bounded;
use super::*;
use crate::json::Integer;
use crate::quint_check::{Case, CaseFields, Command, Expected, Refusal, forms};

/// A checked run: its name, its recipe and the end its last state must satisfy.
pub(super) type Run = (&'static str, Vec<String>, &'static str);
/// A run's name and the model edits its case applies in order.
pub(super) type RunEdits = (&'static str, &'static [Replacement]);

fn edits(replacements: &[Replacement]) -> Vec<(String, String)> {
    replacements.iter().copied().map(edit).collect()
}

fn init_of(run: &str) -> &'static str {
    if RECLAIM_ROOTED_RUNS.contains(&run) {
        RECLAIM_INIT
    } else {
        ""
    }
}

pub(super) fn scheduled(mut f: CaseFields, schedule: Option<Schedule>) -> CaseFields {
    if let Some(Schedule { step, settings }) = schedule {
        f.step = Some(step.into());
        for &(name, value) in settings {
            f.settings.insert(name.into(), value.into());
        }
    }
    f
}

fn at(recipe: &[String], case: &str, action: &str, from: usize) -> Result<usize, Refusal> {
    let found = recipe.iter().skip(from).position(|a| a == action);
    let refusal = || Refusal(format!("{case}: its recipe holds no action {action}"));
    found.map(|found| found + from).ok_or_else(refusal)
}

pub(super) fn control(
    name: &str,
    invariant: &str,
    recipe: &[String],
    mutations: Vec<(String, String)>,
    extra: String,
) -> Result<Case, Refusal> {
    let f = declared(format!("tenure-run-{name}"), invariant, mutations, extra);
    violated(directed(f, recipe), recipe.len() + 1)
}

/// `behind_fence` searches the takeover step for `turns` turns behind the fresh owner's activation and the fence of
/// `hosts`.
fn behind_fence(mut f: CaseFields, hosts: &[&str], turns: usize) -> Result<Case, Refusal> {
    let prefix = [&FRESH_H1[..], &fence(hosts)].concat();
    f.extra = format!("{}{}", prefixed(&prefix, Some(TAKEOVER_STEP.step)), f.extra);
    f.step = Some("prefixed".into());
    let bound = bounded(&f.name, prefix.len(), turns)?;
    f.settings.insert("BOUND".into(), bound.to_string());
    f.after = Some(Integer::from(prefix.len() + 1));
    Case::try_from(f)
}

pub(super) fn cases(
    runs: &[Run],
    run_edits: &[RunEdits],
    mutants: &[ModelMutant],
) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck("tenure")?, forms::safety("tenure")?];
    for name in INVARIANTS {
        let f = declared(format!("tenure-{name}"), name, Vec::new(), String::new());
        let schedule = RESTART_ONLY.contains(&name).then_some(RESTART_STEP);
        cases.push(Case::try_from(scheduled(f, schedule))?);
    }
    for name in TAKEOVER_INVARIANTS
        .into_iter()
        .filter(|&name| name != "ArmFbConfirmed")
    {
        let f = declared(
            format!("tenure-takeover-{name}"),
            name,
            Vec::new(),
            String::new(),
        );
        cases.push(Case::try_from(scheduled(f, Some(TAKEOVER_STEP)))?);
    }
    for witness in WITNESSES {
        let mut reach = forms::reach("tenure", witness)?.fields().clone();
        if witness == FENCED_REACH.0 {
            reach.mutations.push(edit(OWNER_ALONE));
            cases.push(behind_fence(reach, &["h1"], FENCED_REACH.1)?);
            continue;
        }
        if let Some(&(_, run, behind, action)) = RUN_REACHES.iter().find(|row| row.0 == witness) {
            let name = reach.name.as_str();
            let (_, recipe, _) = found(runs, |run| run.0, name, "checked runs", run)?;
            let trace = at(recipe, name, action, at(recipe, name, behind, 0)?)? + 2;
            let mutations = run_edits
                .iter()
                .find(|row| row.0 == run)
                .map_or_else(Vec::new, |row| edits(row.1));
            let f = declared(name, "unreached", mutations, reach.extra.clone());
            cases.push(violated(directed(f, recipe), trace)?);
            continue;
        }
        cases.push(Case::try_from(scheduled(reach, schedule(witness)))?);
    }
    for (name, recipe, end) in runs {
        let mutations = run_edits
            .iter()
            .find(|row| row.0 == *name)
            .map_or_else(Vec::new, |row| edits(row.1));
        let init = init_of(name);
        let safety = format!(
            "{init}  val runSafety = safety and (turn == {} implies {end})\n",
            recipe.len()
        );
        let f = declared(format!("tenure-run-{name}"), "runSafety", mutations, safety);
        cases.push(Case::try_from(directed(f, recipe))?);
    }
    cases.extend(controls(runs, run_edits, mutants)?);
    cases.extend(arm_root_cases(
        ARM_ROOT,
        ARM_TURNS,
        &ARM_CONSTANTS,
        &ARM_WITNESSES,
        &*ARM_ROOT_MUTANTS,
    )?);
    let name = "tenure-reach-witnessRerunAfterRecordedRefusal";
    let (_, recipe, _) = found(
        runs,
        |run| run.0,
        name,
        "checked runs",
        "recordedRefusalRerun",
    )?;
    let timeout = at(recipe, name, "timeout(3)", 0)?;
    let trace = at(recipe, name, r#"restartRecords("h2")"#, timeout)? + 2;
    let unreached = "  val unreached = not(witnessRerunAfterRecordedRefusal)\n".to_owned();
    let f = declared(name, "unreached", vec![edit(EMAX_FOUR)], unreached);
    cases.push(violated(directed(f, recipe), trace)?);
    for name in RESTART_ALSO {
        let f = declared(
            format!("tenure-restart-{name}"),
            name,
            Vec::new(),
            String::new(),
        );
        cases.push(Case::try_from(scheduled(f, Some(RESTART_STEP)))?);
    }
    for mutant in mutants {
        let (name, replacements) = (mutant.name(), edits(mutant.replacements()));
        let mut f = declared(
            format!("tenure-mutant-{name}"),
            mutant.invariant(),
            replacements,
            String::new(),
        );
        f.expected = Expected::Violation;
        if FENCED_MUTANTS.contains(&name) {
            cases.push(behind_fence(f, &["h1", "h3"], FENCED_TURNS)?);
            continue;
        }
        if name == UNNAMED_STANDBY.0 {
            let recipe = UNNAMED_STANDBY.1.map(String::from);
            f.extra = RECLAIM_INIT.into();
            cases.push(violated(directed(f, &recipe), recipe.len() + 1)?);
            continue;
        }
        cases.push(Case::try_from(scheduled(f, schedule(name)))?);
    }
    cases.extend(reclaim_cases(
        &*RECLAIM_ROOTS,
        &*RECLAIM_RUNS,
        &*RECLAIM_MUTANTS,
    )?);
    cases.extend(handoff_cases(
        &*HANDOFF_ROOTS,
        &HANDOFF_REACHES,
        &*HANDOFF_RUNS,
        &*HANDOFF_MUTANTS,
        &*RECLAIM_MUTANTS,
        mutants,
    )?);
    let replay = CaseFields {
        command: Command::Replay,
        family: "tenure".into(),
        ..CaseFields::new("tenure-replay")
    };
    cases.push(Case::try_from(replay)?);
    Ok(cases)
}

pub(super) fn family_cases() -> Result<Vec<Case>, Refusal> {
    let mut cases = cases(&*RUNS, &RUN_MUTATIONS, &MUTANTS)?;
    let last = "tenure-reach-witnessEndedPreemptMovesHolder";
    let at = cases.iter().position(|case| case.fields().name == last);
    let at = at.ok_or_else(|| Refusal(format!("tenure: the reclaim cases hold no case {last}")))?;
    cases.splice(at + 1..at + 1, ready_cases()?);
    cases.extend(resume_cases(&*RESUME_RUNS, &RESUME_CONTROLS)?);
    cases.extend(mark_cases()?);
    cases.extend(settle_cases()?);
    cases.extend(again_cases()?);
    cases.extend(pause_cases()?);
    cases.extend(doubt_cases()?);
    cases.extend(held_cases()?);
    cases.extend(asked_cases()?);
    cases.push(Case::try_from(CaseFields {
        command: Command::Replay,
        family: "tenure".into(),
        ..CaseFields::new(HANDOFF_REPLAY)
    })?);
    Ok(cases)
}

#[rustfmt::skip]
fn controls(runs: &[Run], run_edits: &[RunEdits], mutants: &[ModelMutant]) -> Result<Vec<Case>, Refusal> {
    let run = |case: &str, name: &str| found(runs, |run| run.0, &format!("tenure-run-{case}"), "checked runs", name);
    let edits_of = |case: &str, name: &str| {
        let case = format!("tenure-run-{case}");
        found(run_edits, |row| row.0, &case, "run mutations", name).map(|row| edits(row.1))
    };
    let pair = |old: &str, new: &str| edit((old, new));
    let mut cases = Vec::new();

    let recipe = mid_tenure("reset", true);
    let len = recipe.len();
    let drops = first_edit(mutants, "tenure-run-midTenureReset-drop-report-2", "restart-drops-report-2")?;
    cases.push(control("midTenureReset-drop-report-2", "NoPredecessorEffectAfterFB", &recipe, vec![drops], String::new())?);
    let name = "midTenureResetUnregisters-keeps-registration";
    let (_, _, end) = run(name, "midTenureResetUnregisters")?;
    let keeps = pair(SELF_PREEMPT_UNREGISTERS, "rc' = if (issuerKept and holder != q.key)");
    let released = format!("  val releasedEnd = turn == {len} implies ({end})\n");
    cases.push(control(name, "releasedEnd", &recipe, vec![keeps], released)?);

    let polled = acts(&["planDrain(1)", r#"foreignAttach("v1", false)"#, "poll", "any { planResume(1), sparePoll }"]);
    let recipe = [&FRESH_H1[..], &polled].concat();
    let len = recipe.len();
    let end = format!(concat!(
        r#"ev.act == "sparePoll" and retired == Set("v1") and procs.get(1).phase == "withdrawn" "#,
        r#"and observations == Set((1, "trigger", {})) and commands == Set()"#,
    ), len - 1);
    let name = "drainingPollRetiredWithdraws";
    let safety = format!("  val runSafety = safety and (turn == {len} implies ({end}))\n");
    cases.push(Case::try_from(directed(declared(format!("tenure-run-{name}"), "runSafety", Vec::new(), safety), &recipe))?);
    let witness = format!("  val runWitness = not(turn == {len} and ({end}))\n");
    cases.push(control(&format!("{name}-reached"), "runWitness", &recipe, Vec::new(), witness)?);
    let owning = concat!(
        "    val owning = procs.keys().filter(p => UNENDED.contains(procs.get(p).phase)\n",
        "      and procs.get(p).host == rec.owner and procs.get(p).g == rec.g)\n    all {\n",
        "      not(retired.contains(rec.active)), tick(if (inside)",
    );
    let spares = (owning.to_owned(), owning.replace("UNENDED.contains(", r#"Set("active", "sent").contains("#));
    let drain = format!("  val drainEnd = turn == {len} implies ({end})\n");
    cases.push(control(&format!("{name}-spares-draining"), "drainEnd", &recipe, vec![spares], drain)?);

    let name = "takeoverLosesToRestart-ignores-e";
    let (_, recipe, _) = run(name, "takeoverLosesToRestart")?;
    let trace = at(recipe, &format!("tenure-run-{name}"), "reply(3)", 0)? + 2;
    let f = declared(format!("tenure-run-{name}"), "NoEpochReuse", vec![edit(TAKEOVER_IGNORES_E)], String::new());
    cases.push(violated(directed(f, recipe), trace)?);
    let landed = DEVICE_FAIL_RERUN.iter().filter(|action| *action != "land").cloned();
    let recipe: Vec<String> = landed.chain(["land".to_owned()]).collect();
    let skips = pair("val skipsDrainAfterHold = false", "val skipsDrainAfterHold = true");
    let name = "deviceFailThenRerunReachesFb-skips-drain";
    cases.push(control(name, "NoPredecessorEffectAfterFB", &recipe, vec![skips], String::new())?);
    let name = "postBumpFailRetires-DeviceFailureRetainsVolume";
    let (_, recipe, _) = run(name, "postBumpFailThenRerunReachesFb")?;
    let cut = at(recipe, &format!("tenure-run-{name}"), "restartDeviceFail(2)", 0)?;
    let recipe = [&recipe[..=cut], &acts(&["restartRetire(2)"])].concat();
    for prop in ["DeviceFailureRetainsVolume", "RestartRetiresOnlyOnObservation"] {
        let retires = edits(&[DEVICE_FAILURE_RETIRES, DEVICE_FAILURE_TARGET]);
        cases.push(control(&format!("postBumpFailRetires-{prop}"), prop, &recipe, retires, String::new())?);
    }

    let current = pair(TENURE_CHECK, "val current = true");
    let recipe = [&PAUSED_SUCCESSOR[..], &acts(&["takeoverPreempt(2)"])].concat();
    let name = "pausedSuccessorRefusesLaterHolder-skips-tenure-check";
    let alone = vec![current.clone(), edit(OWNER_ALONE)];
    cases.push(control(name, "NoPreemptOfForeignKey", &recipe, alone, String::new())?);
    let recipe = &*REVISIT;
    let name = "revisitLaterHolder-skips-tenure-check";
    let skips = vec![edit(EMAX_FIVE), edit(HOSTS_FOUR), current.clone(), edit(OWNER_ALONE)];
    cases.push(control(name, "NoPreemptOfForeignKey", recipe, skips, String::new())?);
    let unordered =
        vec![edit(EMAX_FIVE), edit(HOSTS_FOUR), pair("b._6 == r._1 and b._5 < r._2", "b._6 == r._1"), current, edit(OWNER_ALONE)];
    let f = declared(format!("tenure-run-{name}-without-e-order"), "NoPreemptOfForeignKey", unordered, String::new());
    cases.push(Case::try_from(directed(f, recipe))?);
    let name = "threeHopFreshHostRecovers-one-level";
    let recipe = but_last(&run(name, "threeHopFreshHostRecovers")?.1).to_vec();
    for (suffix, rounds) in [("one-level", 0), ("one-round", 1)] {
        let fold = pair("1.to(REQUESTS).fold(", &format!("1.to({rounds}).fold("));
        let folds = vec![edit(EMAX_FOUR), edit(HOSTS_FOUR), fold, edit(OWNER_ALONE)];
        let name = format!("threeHopFreshHostRecovers-{suffix}");
        cases.push(control(&name, "NoPreemptOfForeignKey", &recipe, folds, String::new())?);
    }
    let name = "interruptedTakeoverFreshHostRecovers-one-round";
    let (_, recipe, end) = run(name, "interruptedTakeoverFreshHostRecovers")?;
    let safety = format!("  val runSafety = safety and (turn == {} implies {end})\n", recipe.len());
    let fold = vec![edit(HOSTS_FOUR), pair("1.to(REQUESTS).fold(", "1.to(1).fold(")];
    cases.push(Case::try_from(directed(declared(format!("tenure-run-{name}"), "runSafety", fold, safety), recipe))?);

    let opened = [fence(&["h1"]), acts(&[r#"takeoverStart("h2")"#, "decideAny", "reply(2)"])].concat();
    let prefix = [&FRESH_H1[..], &opened, &CHAIN, &acts(&["takeoverPreempt(3)"])].concat();
    let bound = prefix.len() + 5;
    let invariants = TAKEOVER_INVARIANTS.join(" and ");
    let extra = format!("{}  val takeoverSafety = {invariants}\n", prefixed(&prefix, Some(TAKEOVER_STEP.step)));
    let searched = |mut f: CaseFields| {
        f.step = Some("prefixed".into());
        f.settings.insert("BOUND".into(), bound.to_string());
        f
    };
    let name = "tenure-takeover-afterSupersededPreempt";
    let chained = vec![edit(EMAX_FOUR), edit(OWNER_ALONE)];
    let f = declared(name, "takeoverSafety", chained.clone(), extra.clone());
    cases.push(Case::try_from(searched(f))?);
    let preempted = format!(r#"  val unreached = not(turn == {bound} and preempts.contains(("h3", "h1", true)))"#);
    let f = declared(format!("{name}-reached"), "unreached", chained, format!("{extra}{preempted}\n"));
    cases.push(violated(searched(f), prefix.len() + 6)?);

    for (name, mutation, trace) in REUSED_KEY_CONTROLS.iter() {
        let mutations = [edits_of(name, "reusedAttachmentKey")?, vec![edit(*mutation)]].concat();
        let init = init_of("reusedAttachmentKey");
        let f = declared(format!("tenure-run-{name}"), "StalePreemptRetainsVolume", mutations, init.into());
        cases.push(violated(directed(f, &REUSED_KEY), *trace)?);
    }

    let bumped = [&UNKNOWN_RESTART[..], &acts(&[
        "restartBump(3)", "decideAny", "reply(3)", "restartRegister(3)", "restartReread(3)",
    ])].concat();
    let then = |recipe: &[String], actions: &[&str]| [recipe, &acts(actions)].concat();
    let serves = pair("val deviceFailureServes = false", "val deviceFailureServes = true");
    let own_key = pair(
        "Set((q.host, q.prkey, rc.rereads.contains((p, true))",
        "Set((q.host, q.key, rc.rereads.contains((p, true))",
    );
    let on_read = first_edit(mutants, "tenure-run-armPreemptsBeforeBump", "target-activates-on-read")?;
    let armed = [&UNKNOWN_RESTART[..], &arm(3)].concat();
    let arms = [
        ("armRereadRefusesMovedRecord-skips-reread", "NoPreemptOfForeignKey",
         then(&ARM_MOVED, &["restartLineagePreempt(3)"]), vec![edit(SKIPS_REREAD), edit(OWNER_ALONE)]),
        ("armAdmitsUnrecordedHolder", "NoPreemptOfForeignKey", UNRECORDED_ARM.clone(), vec![pair(
            "val lineageHolder = holding and holder != q.key and paired(holder) and keyHost(holder) != q.host",
            "val lineageHolder = holding and holder != q.key and keyHost(holder) != q.host",
        ), pair(ARMED, "val armed = lineageHolder")]),
        ("armPreemptsUnshownKey", "NoPreemptOfForeignKey", then(&bumped, &["restartLineagePreempt(3)"]), vec![pair(
            r#"prkey: if (armed) holder else "","#, r#"prkey: if (armed) "h3" else "","#,
        )]),
        ("armPreemptsBeforeBump", "NoPreemptOfForeignKey",
         then(&UNKNOWN_RESTART, &["restartRegister(3)", "restartReread(3)", "restartLineagePreempt(3)"]),
         vec![on_read, edit(ON_READ)]),
        ("armFailedPreemptNamesUnshownKey", "NoPreemptOfForeignKey", then(&bumped, &["restartDeviceFail(3)"]), vec![pair(
            r#"deviceStep(p, q.phase, if (deviceFailureServes) "active" else "refusedDevice", q.prkey,"#,
            concat!(
                r#"deviceStep(p, q.phase, if (deviceFailureServes) "active" else "refusedDevice", "#,
                r#"if (q.phase == "reread") "h3" else q.prkey,"#,
            ),
        )]),
        ("armServesWithoutPreempt", "ArmFbConfirmed", then(&bumped, &["restartDeviceFail(3)"]), vec![serves.clone()]),
        ("armServesWithoutReport2", "ArmFbConfirmed",
         then(&bumped, &["restartLineagePreempt(3)", "restartDeviceFail(3)"]), vec![serves]),
        ("armServesWithoutCapturedKeyPreempt", "ArmFbConfirmed", armed.clone(), vec![own_key]),
        ("armRereadRefusesMovedRecord-skips-reread-preempt-fails", "NoPreemptOfForeignKey",
         then(&ARM_MOVED, &["restartDeviceFail(3)"]), vec![edit(SKIPS_REREAD), edit(OWNER_ALONE)]),
        ("armServesWithoutReport2Read", "ArmFbConfirmed", armed, vec![edit(REPORT2_UNRECORDED)]),
    ];
    for (name, prop, recipe, mutations) in arms {
        let mutations = [vec![edit(EMAX_FOUR)], mutations].concat();
        cases.push(control(name, prop, &recipe, mutations, String::new())?);
    }
    let registers = [
        ("armIssuesNoRegisterOverListedKey-registers", "armIssuesNoRegisterOverListedKey", REGISTERS_ALWAYS),
        ("armIssuesNoRegisterOverListedKey-register-fails", "armIssuesNoRegisterOverListedKey", LISTED_REGISTER_FAILS),
        ("armRegistersOverUnlistedKey-inverted", "armRegistersOverUnlistedKey", REGISTER_INVERTED),
    ];
    for (name, checked, mutation) in registers {
        let (_, recipe, end) = run(name, checked)?;
        let register = format!("  val registerEnd = turn == {} implies ({end})\n", recipe.len());
        cases.push(control(name, "registerEnd", recipe, vec![edit(mutation)], register)?);
    }
    let cas = r_fenced_cas(&["h1", "h3"], "h2", 2);
    let recipe = [&FRESH_H1[..], &cas, &acts(&["takeoverReport1(2)", "restartBump(2)"])].concat();
    let bumps = vec![edit(TAKEOVER_BUMPS)];
    cases.push(control("takeoverBumpsAfterReport1", "TakeoverIssuesNoBump", &recipe, bumps, String::new())?);
    let name = "armPausedAcrossTakeoverRefusesWrongHolder-skips-holder-check";
    let (_, recipe, _) = run(name, "armPausedAcrossTakeoverRefusesWrongHolder")?;
    let holder = edits(&[&ARM_CONSTANTS[..], &[REPORT2_SKIPS_HOLDER]].concat());
    cases.push(control(name, "ArmFbConfirmed", recipe, holder, String::new())?);
    let name = "armPausedPreemptRefusesAtReport2-skips-tenure-check";
    let tenure = [edits_of(name, "armPausedPreemptRefusesAtReport2")?, vec![edit(*ARM_REPORT2_SKIPS_TENURE)]].concat();
    cases.push(control(name, "ArmFbConfirmed", &ARM_PAUSED, tenure, String::new())?);
    Ok(cases)
}
