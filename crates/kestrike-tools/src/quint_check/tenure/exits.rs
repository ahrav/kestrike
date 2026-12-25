//! Tenure cases in which a restart opens on an unheld table after `h2`'s committed takeover.

use super::reclaim_cases::bounded;
use super::*;
use crate::json::Integer;
use crate::quint_check::{Case, CaseFields, Refusal};

const EXIT_STEP: &str = "unheldStep";
const EXIT_TURNS: usize = 20;
const EXIT_PROPERTIES: [&str; 3] = [
    "UnheldExitBehindFence",
    "UnheldExitBehindOwnTakeover",
    "UnheldExitFbConfirmed",
];
const REQUESTS_FIVE: Replacement = ("pure val REQUESTS = 4", "pure val REQUESTS = 5");
const DEVICE_FAILURE_SERVES: Replacement = (
    "val deviceFailureServes = false",
    "val deviceFailureServes = true",
);
const MARK_ENDS_COMMANDS: Replacement = (
    r#"advance("fenceMark", i), unchangedRestart, unchangedShard,"#,
    concat!(
        r#"advance("fenceMark", i), unchangedShard, holding' = holding, holder' = holder, preempts' = preempts, "#,
        "landed' = landed, fb' = fb, recordsRead' = recordsRead, deviceActs' = deviceActs, fencing' = fencing, ",
        "writes' = writes, held' = if (endedAt(a.host)) 0 else held, ",
        "queued' = if (endedAt(a.host)) 0 else queued,",
    ),
);
const ENDED_AT: Replacement = (
    "  action fenceMark(h: str): bool = {",
    concat!(
        "  def endedAt(h: str): bool = procs.keys().exists(p => procs.get(p).host == h ",
        "and procs.get(p).phase == \"ended\")\n",
        "  action fenceMark(h: str): bool = {",
    ),
);
const EXIT_DRAINS: Replacement = (
    "or procs.get(p).prkey == NOBODY or procs.get(p).phase",
    "or procs.get(p).phase",
);
const LANDING_STEP: &str = "any { unheldStep, land, landQueued }";
const LANDING_TURNS: usize = 16;
const REPORT_SKIPS_MARK: Replacement = (
    "carries(p), known, fencedBeside(q.host),",
    r#"carries(p), known, rc.attaches.keys().forall(i => newest(q.host) == i or not(live(rc.attaches.get(i).host))),"#,
);
const REPORT_SKIPS_CARRIER: Replacement = (
    "carries(p), known, fencedBeside(q.host),",
    "known, fencedBeside(q.host),",
);
const REREAD_SKIPS_FENCE: Replacement = (
    "val goesOn = bumpStands and fencedBeside(q.host)",
    "val goesOn = bumpStands",
);

fn committed() -> Vec<String> {
    let activated = acts(&[r#"start("h1")"#, "decideAny", "reply(1)"]);
    let taken = acts(&[r#"takeoverStart("h2")"#, "decideAny", "reply(2)"]);
    [activated, fence(&["h1", "h3"]), taken].concat()
}

fn then(recipe: &[String], actions: &[&str]) -> Vec<String> {
    [recipe, &acts(actions)].concat()
}

pub(super) fn cases() -> Result<Vec<Case>, Refusal> {
    let refused = then(&committed(), &["takeoverReport1(2)"]);
    let restarts = [
        r#"restartRecords("h2")"#,
        "restartReady(3)",
        "restartReport1Exits(3)",
    ];
    let reported = then(&refused, &restarts);
    let bumped = then(&reported, &["restartBump(3)", "decideAny", "reply(3)"]);
    let exited = then(
        &bumped,
        &[
            "restartUnheldReread(3)",
            "restartAcquire(3)",
            "restartReport2(3)",
        ],
    );
    let unconfirmed = then(
        &bumped,
        &[
            "restartUnheldReread(3)",
            "restartAcquire(3)",
            "restartDeviceFail(3)",
        ],
    );
    let attach = r#"recordAttach("h4")"#;
    let reread = then(&bumped, &["restartUnheldReread(3)"]);
    let second = [
        &then(
            &reread,
            &[
                attach,
                "attachRequest(4, true)",
                "enroll(4)",
                r#"nameStandby("h4")"#,
            ],
        )[..],
        &fence(&["h2"]),
        &acts(&[
            r#"takeoverStart("h4")"#,
            "decideAny",
            "reply(4)",
            "takeoverReport1(4)",
        ]),
        &acts(&[
            r#"restartRecords("h4")"#,
            "restartReady(5)",
            "restartReport1Exits(5)",
        ]),
        &acts(&[
            "restartBump(5)",
            "decideAny",
            "reply(5)",
            "restartUnheldReread(5)",
        ]),
        &acts(&[
            "restartAcquire(5)",
            "restartReport2(5)",
            "restartAcquire(3)",
        ]),
    ]
    .concat();
    let unmarked = [
        attach,
        "attachRequest(4, true)",
        "endRead(4)",
        "endWrite(4)",
    ];
    let unmarked = then(&then(&refused, &unmarked), &restarts);
    let moved = then(
        &then(&reported, &[attach]),
        &[
            "restartBump(3)",
            "decideAny",
            "reply(3)",
            "restartUnheldReread(3)",
        ],
    );
    let crashed = then(&then(&committed(), &["takeoverCrash(2)"]), &restarts);

    let four = || vec![edit(HOSTS_FOUR)];
    let wider = || vec![edit(HOSTS_FOUR), edit(EMAX_FIVE), edit(REQUESTS_FIVE)];
    let mut cases = Vec::new();
    let runs = [
        (
            "unheldTakeoverSuccessorExits",
            &exited,
            concat!(
                r#"fb.keys().contains(3) and holder == "h2" and preempts == Set() and rec.owner == "h2" "#,
                r#"and rec.e == 3 and not(retired.contains("v1"))"#,
            ),
            four(),
        ),
        (
            "unheldExitRereadRefusesALaterAttach",
            &moved,
            concat!(
                r#"procs.get(3).phase == "refused" and not(fencing.contains(3)) and not(holding) "#,
                r#"and rec.owner == "h2" and rec.e == 3 and not(retired.contains("v1"))"#,
            ),
            four(),
        ),
        (
            "unheldExitMeetsASecondSuccessorsHolding",
            &second,
            concat!(
                r#"procs.get(3).phase == "refusedDevice" and not(fb.keys().contains(3)) "#,
                r#"and fb.keys().contains(5) and holder == "k4" and rec.owner == "h4" and rec.e == 5 "#,
                r#"and preempts == Set() and not(retired.contains("v1"))"#,
            ),
            wider(),
        ),
    ];
    let safety = [&TAKEOVER_INVARIANTS[..], &EXIT_PROPERTIES]
        .concat()
        .join(" and ");
    for (name, recipe, end, edits) in runs {
        let len = recipe.len();
        let ends = format!("  val runSafety = {safety} and (turn == {len} implies ({end}))\n");
        let f = declared(
            format!("tenure-run-{name}"),
            "runSafety",
            edits.clone(),
            ends,
        );
        cases.push(Case::try_from(directed(f, recipe))?);
        let reached = format!("  val runWitness = not(turn == {len} and ({end}))\n");
        let f = declared(
            format!("tenure-run-{name}-reached"),
            "runWitness",
            edits,
            reached,
        );
        cases.push(violated(directed(f, recipe), len + 1)?);
    }

    let searched = |name: &str, invariant: &str, extra: String| -> Result<CaseFields, Refusal> {
        let opened = format!("{}{extra}", prefixed(&refused, Some(EXIT_STEP)));
        let mut f = declared(name, invariant, wider(), opened);
        f.step = Some("prefixed".into());
        let bound = bounded(name, refused.len(), EXIT_TURNS)?;
        f.settings.insert("BOUND".into(), bound.to_string());
        Ok(f)
    };
    let extra = format!("  val exitSafety = {safety}\n");
    let f = searched("tenure-unheldExit-safety", "exitSafety", extra)?;
    cases.push(Case::try_from(f)?);
    let unreached = "  val unreached = not(witnessUnheldExitFb)\n".to_owned();
    let mut f = searched("tenure-reach-witnessUnheldExitFb", "unreached", unreached)?;
    f.expected = crate::quint_check::Expected::Violation;
    f.after = Some(Integer::from(refused.len() + 1));
    cases.push(Case::try_from(f)?);

    let mutants = [
        (
            "unheld-exit-skips-mark",
            EXIT_PROPERTIES[0],
            &unmarked,
            REPORT_SKIPS_MARK,
        ),
        (
            "unheld-exit-reread-skips-fence",
            EXIT_PROPERTIES[0],
            &moved,
            REREAD_SKIPS_FENCE,
        ),
        (
            "unheld-exit-without-carrier",
            EXIT_PROPERTIES[1],
            &crashed,
            REPORT_SKIPS_CARRIER,
        ),
        (
            "unheld-exit-serves-without-report2",
            EXIT_PROPERTIES[2],
            &unconfirmed,
            DEVICE_FAILURE_SERVES,
        ),
    ];
    for (name, property, recipe, mutation) in mutants {
        let edits = vec![edit(HOSTS_FOUR), edit(mutation)];
        let f = declared(
            format!("tenure-mutant-{name}"),
            property,
            edits,
            String::new(),
        );
        cases.push(violated(directed(f, recipe), recipe.len() + 1)?);
    }

    let drains = "NoPredecessorEffectAfterFB";
    let ended = acts(&[r#"midTenure(1, "reset", false)"#]);
    let ends = then(&ended, &[r#"fenceEnd("h1")"#, r#"fenceEnd("h3")"#]);
    let premised = [MARK_ENDS_COMMANDS, ENDED_AT];
    let unreached = "  val unreached = not(witnessUnheldExitFb)\n";
    for (name, invariant, extra, mutations) in [
        (
            "tenure-unheldExit-exclusion",
            drains,
            "",
            [&premised[..], &[EXIT_DRAINS]].concat(),
        ),
        (
            "tenure-unheldExit-exclusion-reach-witnessUnheldExitFb",
            "unreached",
            unreached,
            premised.to_vec(),
        ),
    ] {
        let edits = mutations.into_iter().map(edit).collect();
        let opened = format!(
            "{RECLAIM_INIT}{}{extra}",
            prefixed(&ends, Some(LANDING_STEP))
        );
        let mut f = declared(name, invariant, edits, opened);
        f.step = Some("prefixed".into());
        let bound = bounded(name, ends.len(), LANDING_TURNS)?;
        f.settings.insert("BOUND".into(), bound.to_string());
        if invariant != drains {
            f.expected = crate::quint_check::Expected::Violation;
            f.after = Some(Integer::from(ends.len() + 1));
        }
        cases.push(Case::try_from(f)?);
    }
    let taken = acts(&[
        r#"takeoverStart("h2")"#,
        "decideAny",
        "reply(2)",
        "takeoverReport1(2)",
    ]);
    let landed = then(&ended, &["land"]);
    let landed = [
        &landed[..],
        &fence(&["h1", "h3"]),
        &taken,
        &exited[refused.len()..],
    ]
    .concat();
    let landed = then(&landed, &["landQueued"]);
    let name = "tenure-mutant-unheld-exit-without-exclusion";
    let f = declared(name, drains, vec![edit(EXIT_DRAINS)], RECLAIM_INIT.into());
    cases.push(violated(directed(f, &landed), landed.len() + 1)?);
    Ok(cases)
}
