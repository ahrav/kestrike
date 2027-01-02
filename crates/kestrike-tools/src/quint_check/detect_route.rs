//! The detect and route families check `quint/detect.qnt` and `quint/route.qnt`. One generator
//! interleaves detect and route cases. The reach cases read `recipes`; the declaration shared by
//! `detect-replay` and `route-replay` reads `fixture_recipes`; the witness declaration reads
//! `witness_recipes`, which replaces `NotSuspect` with `ExhaustedThenSilent` and keeps the other
//! detect rows of `recipes`. The mutants and the prefixed cases compose their schedules from the
//! named prefix constants, so an edit of a `recipes` row leaves them unchanged.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::dispatch::{DETECT_WITNESS_REPLAY as WITNESS_REPLAY, Family, InputTexts, Module};
#[cfg(target_os = "linux")]
use super::stepped::Stepped;
use super::traces::{Declaration, Trace, Traces};
use super::{Case, CaseFields, Command, Expected, Refusal, forms};
use crate::fixtures;
use crate::json::{Integer, Object, Value};

#[cfg(test)]
#[path = "detect_route_tests.rs"]
mod tests;

/// The default action bound of both models.
pub const BOUND: &str = "7";

/// `WITNESS_REPLAY` binds the witness traces of `WITNESS_FIXTURES`. `detect-replay` and
/// `route-replay` both bind the whole declaration of `FIXTURES`, the traces of both models; each
/// counts the steps of its own model's traces, runs its own family's replay test and lists the
/// other family's model behind its own inputs.
const WITNESS_REPLAY_TEST: &str =
    "failover::detect_route_replay_tests::witness::generated_detect_witness_traces_replay";
const WITNESS_FIXTURES: &str = "crates/kestrike/src/failover/detect_witness_fixtures";
const FIXTURES: &str = "crates/kestrike/src/failover/detect_route_fixtures";
const RESTART_REPLAY: &str = "detect-restart-replay";
const RESTART_REPLAY_TEST: &str =
    "failover::detect_route_replay_tests::generated_detect_restart_traces_replay";
const RESTART_FIXTURES: &str = "crates/kestrike/src/failover/detect_restart_fixtures";

/// The scheduler gets `FREE` turns after each prefix.
const FREE: usize = 3;
const WINDOW: &str = "closeWindow(true, false)";
const EXHAUSTED: &str = "closeWindow(true, true)";
const fn join<const N: usize>(head: &[&'static str], tail: &[&'static str]) -> [&'static str; N] {
    assert!(head.len() + tail.len() == N, "N is the joined length");
    let mut joined = [""; N];
    let mut at = 0;
    while at < N {
        joined[at] = if at < head.len() {
            head[at]
        } else {
            tail[at - head.len()]
        };
        at += 1;
    }
    joined
}

const SUSPECT: [&str; 3] = [WINDOW; 3];
const PROBED: [&str; 5] = join(&SUSPECT, &[r#"probe("a")"#, r#"probe("b")"#]);
const NOMINATE: [&str; 6] = join(&PROBED, &[r#"nominate("a", ready)"#]);
/// Three observed windows after new-peer grace, each holding one heartbeat that reports the
/// sender unhealthy.
#[rustfmt::skip]
const DECLARED: [&str; 6] = ["beat(1, 1, false)", WINDOW, "beat(2, 1, false)", WINDOW, "beat(3, 1, false)", WINDOW];
/// A window that progressed, two windows with no heartbeat and one with a healthy flat heartbeat:
/// three stalled windows read gray. The prefix ends at sequence 1, so the free scheduler can
/// admit a heartbeat of sequence 2, 3 or 4 after it.
#[rustfmt::skip]
const GRAY: [&str; 6] = ["beat(0, 1, true)", WINDOW, WINDOW, WINDOW, "beat(1, 1, true)", WINDOW];
/// The gray peer after two declaring windows, one short of the onset count, so a heartbeat of
/// sequence 4 that reports the sender unhealthy and a close promote it to declared.
const GRAY_DECLARING: [&str; 10] = join(
    &GRAY,
    &["beat(2, 1, false)", WINDOW, "beat(3, 1, false)", WINDOW],
);
const PREFIXES: [(&str, &[&str]); 3] = [
    ("declared", &DECLARED),
    ("gray", &GRAY),
    ("gray-declaring", &GRAY_DECLARING),
];
#[rustfmt::skip]
const HEALTHY: [&str; 8] = [
    "beat(1, 1, true)", WINDOW, "beat(2, 1, true)", WINDOW, "beat(3, 1, true)", WINDOW, "beat(4, 1, true)", WINDOW,
];
/// A gray nomination requires a second class of evidence.
const GRAY_RULE: &str =
    r#"else if ((p.kind == "Gray" or e.grayVotes) and not(e.second)) "GrayNeedsSecondClass""#;
/// Each fault's name and the fields its nomination overrides in `ready`.
#[rustfmt::skip]
const FAULTS: [(&str, &str); 13] = [
    ("Bounds", "boundsValid: false"), ("Dwell", "dwellValid: false"), ("StaleSuspicion", "suspicionFresh: false"),
    ("Time", "age: -1"), ("ProbeBound", "roundsValid: false"), ("ObserverUnhealthy", "healthy: false"),
    ("HolderGrace", "age: 2"), ("SelfSuspect", "answers: 0"), ("Alive", "alive: true"),
    ("Unknown", "dead: 1, unknown: true"), ("Quorum", "distinct: false"), ("GrayNeedsSecondClass", "second: false"),
    ("ClockUntrusted", "clock: false"),
];

struct Frame {
    g: u8,
    a: u8,
    x: u8,
    bound: bool,
    dark: bool,
}

/// `receive` and `response` take these values for each field a recipe leaves unset.
const F: Frame = Frame {
    g: 1,
    a: 2,
    x: 1,
    bound: true,
    dark: false,
};

fn frame(f: Frame) -> String {
    let Frame {
        g,
        a,
        x,
        bound,
        dark,
    } = f;
    format!("{{ g: {g}, a: {a}, x: {x}, bound: {bound}, dark: {dark} }}")
}

fn receive(f: Frame) -> String {
    format!("receive({})", frame(f))
}

fn response(f: Frame) -> String {
    format!(
        "response({})",
        frame(Frame {
            bound: true,
            dark: false,
            ..f
        })
    )
}

fn owned(actions: &[&str]) -> Vec<String> {
    actions.iter().map(|&action| action.to_owned()).collect()
}

fn nominate(fields: &str) -> String {
    format!(r#"nominate("a", {{ ...ready, {fields} }})"#)
}

pub(crate) type Recipes = Vec<(&'static str, Vec<String>)>;

/// `recipes` returns the reach recipes for `family` in case order, keyed by witness name.
#[rustfmt::skip]
fn recipes(family: &str) -> Recipes {
    if family == "route" {
        return route_recipes();
    }
    let with = |head: &[&str], tail: &[&str]| owned(&[head, tail].concat());
    let declared_votes = nominate("declaredVotes: true, second: false");
    let mut rows = vec![
        ("Heartbeat", owned(&["beat(1, 1, true)"])),
        ("Duplicate", owned(&["beat(1, 1, true)"; 2])),
        ("Silent", owned(&SUSPECT)),
        ("Gray", owned(&HEALTHY)),
        ("UnknownWindow", owned(&[EXHAUSTED])),
        ("AliveWindow", owned(&[WINDOW])),
        ("Gap", owned(&["closeWindow(false, false)"])),
        ("Probe", owned(&PROBED)),
        ("Nominate", owned(&NOMINATE)),
        ("Retracked", owned(&["beat(7, 4, true)", "retrack", "beat(7, 99, true)"])),
        ("Declared", owned(&DECLARED)),
        ("DeclaredAged", with(&DECLARED, &[WINDOW])),
        ("DeclaredDemoted", with(&DECLARED, &["beat(4, 1, true)", WINDOW])),
        ("GrayPromoted", with(&HEALTHY, &[
            "beat(5, 1, false)", WINDOW, "beat(6, 1, false)", WINDOW, "beat(7, 1, false)", WINDOW,
        ])),
        ("DeclaredNominate", [with(&DECLARED, &[r#"probe("a")"#, r#"probe("b")"#]), vec![declared_votes.clone()]].concat()),
        ("GrayKindDeclaredVotes", [owned(&HEALTHY), vec![declared_votes]].concat()),
        ("DeclaredKindGrayVotes", [
            owned(&DECLARED), vec![nominate("declaredVotes: true, grayVotes: true, second: false")],
        ].concat()),
        ("SilentExitAcrossUnhealthy", with(&SUSPECT, &[
            "beat(1, 1, true)", WINDOW, "beat(2, 1, false)", WINDOW, "beat(3, 2, true)", WINDOW,
        ])),
    ];
    for (name, fields) in FAULTS {
        let prefix: &[&str] = if name == "GrayNeedsSecondClass" { &HEALTHY } else { &SUSPECT };
        rows.push((name, [owned(prefix), vec![nominate(fields)]].concat()));
    }
    rows.push(("NotSuspect", owned(&[r#"nominate("a", ready)"#])));
    rows
}

#[rustfmt::skip]
fn restart_recipes() -> Recipes {
    let behind = |tail: &[&str]| owned(&[&DECLARED[..], &["reattempt", "beat(4, 1, false)", WINDOW], tail].concat());
    let nominated = nominate("declaredVotes: true, observation: 2, second: false");
    vec![
        ("Reattempted", owned(&["beat(1, 1, false)", WINDOW, "beat(2, 1, true)", "reattempt", WINDOW])),
        ("DeclaredAfterReattempt", behind(&[])),
        ("NominateAfterReattempt", [behind(&[r#"probe("a")"#, r#"probe("b")"#]), vec![nominated]].concat()),
    ]
}

pub(crate) fn fixture_model(set: &str) -> &str {
    match set {
        "restart" => "detect",
        model => model,
    }
}

#[rustfmt::skip]
fn route_recipes() -> Recipes {
    let r = receive;
    let bound = vec![r(F)];
    let candidate = vec![r(Frame { bound: false, ..F })];
    let opened = [candidate.clone(), owned(&["ready(1, 1)"])].concat();
    let conflict = [bound.clone(), vec![r(Frame { x: 2, ..F })]].concat();
    let then = |head: &[String], tail: &[String]| [head, tail].concat();
    vec![
        ("Candidate", candidate.clone()),
        ("Bound", bound.clone()),
        ("ConflictAB", conflict.clone()),
        ("ConflictBA", vec![r(Frame { x: 2, ..F }), r(F)]),
        ("Dark", vec![r(Frame { dark: true, ..F })]),
        ("DarkKept", vec![r(Frame { dark: true, ..F }), r(F)]),
        ("DarkBelow", vec![r(Frame { a: 3, ..F }), r(Frame { dark: true, ..F })]),
        ("Stale", then(&bound, &[r(Frame { a: 1, ..F })])),
        ("Flip", vec![r(Frame { a: 3, ..F }), r(Frame { g: 2, a: 1, ..F })]),
        ("Duplicate", then(&bound, &bound)),
        ("Request", then(&bound, &owned(&["request"]))),
        ("RequestWithheld", then(&conflict, &owned(&["request"]))),
        ("Accepted", then(&bound, &[response(F)])),
        ("Rejected", then(&bound, &[response(Frame { a: 1, ..F })])),
        ("ConflictExit", then(&conflict, &[r(Frame { a: 3, ..F })])),
        ("Withdrawn", then(&opened, &owned(&["withdraw(1, 2)"]))),
        ("WithdrawalOvertaken", then(&candidate, &owned(&["ready(1, 2)", "withdraw(1, 1)"]))),
        ("ReadyOnBound", then(&opened, &owned(&["ready(2, 3)"]))),
        ("WithdrawalAfterOtherReady", then(&opened, &owned(&["ready(2, 3)", "withdraw(1, 4)"]))),
        ("ReopenedWithdraws", then(&opened, &owned(&["ready(2, 2)", "withdraw(2, 3)"]))),
        ("Rebound", then(&opened, &owned(&["withdraw(1, 2)", "ready(2, 3)"]))),
    ]
}

#[rustfmt::skip]
pub(crate) fn fixture_recipes(family: &str) -> Recipes {
    if family == "restart" {
        return restart_recipes();
    }
    if family == "detect" {
        let incident = [&NOMINATE[..], &[
            r#"nominate("a", { ...ready, answers: 0 })"#, r#"nominate("b", ready)"#,
            r#"nominate("b", { ...ready, clock: false })"#, "beat(7, 4, true)", "retrack", "beat(7, 99, true)",
        ], &SUSPECT, &[
            WINDOW, r#"nominate("a", ready)"#, r#"probe("a")"#, r#"probe("b")"#,
            r#"nominate("a", { ...ready, observation: 2 })"#,
        ]].concat();
        let gray = [&HEALTHY[..], &[
            "beat(5, 1, true)", WINDOW, "closeWindow(false, false)", "beat(5, 1, true)", WINDOW,
            "beat(6, 2, true)", WINDOW, "beat(7, 3, true)", WINDOW,
        ]].concat();
        return vec![("incident", owned(&incident)), ("gray", owned(&gray))];
    }
    let r = |g, a, x, dark| receive(Frame { g, a, x, bound: true, dark });
    let p = |g, a, x| response(Frame { g, a, x, ..F });
    let q = || "request".to_owned();
    let conflict_ab = vec![
        r(1, 2, 1, false), r(1, 2, 2, false), q(), p(1, 2, 1), r(1, 2, 1, false), r(1, 3, 1, false),
        r(1, 1, 1, false), r(1, 3, 1, false), p(1, 2, 1), r(1, 3, 1, true), q(), r(2, 1, 1, false),
        p(2, 1, 1), r(1, 3, 1, false), r(1, 3, 1, true), p(2, 1, 1), r(2, 3, 1, false), r(2, 2, 1, true), q(),
    ];
    let conflict_ba = vec![
        r(1, 2, 2, false), r(1, 2, 1, false), q(), p(1, 2, 2), receive(Frame { a: 3, bound: false, ..F }), q(),
        r(1, 3, 1, false), p(1, 3, 1), r(2, 1, 1, true), r(2, 1, 1, false), q(), r(2, 3, 2, false), q(),
        r(3, 1, 2, true), r(3, 2, 2, false), r(2, 3, 1, false), q(),
    ];
    vec![("conflict_ab", conflict_ab), ("conflict_ba", conflict_ba)]
}

/// `witness_recipes` keeps the detect reach recipes in order and replaces the final `NotSuspect` row
/// with `ExhaustedThenSilent`.
pub(crate) fn witness_recipes() -> Recipes {
    let mut rows: Recipes = recipes("detect")
        .into_iter()
        .filter(|(name, _)| *name != "NotSuspect")
        .collect();
    rows.push((
        "ExhaustedThenSilent",
        owned(&[EXHAUSTED, EXHAUSTED, EXHAUSTED, WINDOW]),
    ));
    rows
}

fn fields(family: &str, name: String) -> CaseFields {
    CaseFields {
        family: family.into(),
        ..CaseFields::new(name)
    }
}

fn bounded(mut f: CaseFields, bound: usize) -> CaseFields {
    f.settings.insert("BOUND".into(), bound.to_string());
    f
}

fn pairs(mutations: &[(&str, &str)]) -> Vec<(String, String)> {
    mutations
        .iter()
        .map(|&(old, new)| (old.to_owned(), new.to_owned()))
        .collect()
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = Vec::new();
    for family in ["detect", "route"] {
        cases.push(forms::typecheck(family)?);
        cases.push(forms::safety(family)?);
        let replays = if family == "detect" {
            cases.push(Case::try_from(CaseFields {
                invariant: Some("safety".into()),
                step: Some("restartStep".into()),
                ..fields(family, "detect-safety-restart".into())
            })?);
            vec![
                format!("{family}-replay"),
                WITNESS_REPLAY.into(),
                RESTART_REPLAY.into(),
            ]
        } else {
            vec![format!("{family}-replay")]
        };
        for name in replays {
            cases.push(Case::try_from(CaseFields {
                command: Command::Replay,
                ..fields(family, name)
            })?);
        }
        let mut reached = recipes(family);
        if family == "detect" {
            reached.extend(restart_recipes());
        }
        for (witness, recipe) in reached {
            let prop = format!("witness{witness}");
            let mut f = forms::reach(family, &prop)?.fields().clone();
            let fault = FAULTS.iter().any(|&(name, _)| name == witness);
            if family == "detect" && (fault || witness == "NotSuspect") {
                f.extra = format!(
                    "  val {prop} = ev.act == \"nominate\" and ev.res == \"{witness}\"\n{}",
                    f.extra
                );
            }
            let len = recipe.len();
            f.recipe = recipe;
            cases.push(Case::try_from(bounded(f, len + 1))?);
        }
    }
    cases.extend(temporal()?);
    cases.extend(mutants()?);
    cases.extend(after_prefixes()?);
    cases.extend(held_observer()?);
    Ok(cases)
}

const HEARING_RULE: &str = r#"else if (not(e.healthy) or e.held) "ObserverUnhealthy""#;
const CLOCK_RULE: &str =
    r#"else if (not(e.clock) or e.clockAge > 3 or e.clockAge < 0) "ClockUntrusted""#;
const QUORUM_RULE: &str = r#"else if (e.dead < 2 or not(e.distinct)) "Quorum""#;
const ANSWER_RULE: &str = r#"pure def answer(held: bool): str = if (held) "Unknown" else "Dead""#;
const BRAKE_RULE: &str = "pure def braked(e: Evidence): bool = e.declarations >= 3";

fn held_observer() -> Result<Vec<Case>, Refusal> {
    let probed = owned(&[&DECLARED[..], &[r#"probe("a")"#, r#"probe("b")"#]].concat());
    let silent = |fields: &str| [owned(&PROBED), vec![nominate(fields)]].concat();
    let declared = |fields: &str| [probed.clone(), vec![nominate(fields)]].concat();
    let one_vote = [
        owned(&SUSPECT),
        vec![r#"probe("a")"#.to_owned(), nominate("dead: 1, answers: 1")],
    ]
    .concat();
    let one_class = "held: true, declaredVotes: true, second: false";
    let held_answer = [
        owned(&SUSPECT),
        vec![
            r#"probe("a")"#.to_owned(),
            r#"answered("b", true)"#.to_owned(),
        ],
    ]
    .concat();
    let braked = "declarations: 3, declaredVotes: true, second: false";
    let reach = |witness: &str, recipe: Vec<String>| {
        let mut f = forms::reach("detect", witness)?.fields().clone();
        let len = recipe.len();
        f.recipe = recipe;
        Ok::<_, Refusal>(bounded(f, len + 1))
    };
    let mutant = |name: &str, invariant: &str, recipe: Vec<String>, mutation: (&str, &str)| {
        let len = recipe.len();
        let f = CaseFields {
            invariant: Some(invariant.into()),
            expected: Expected::Violation,
            recipe,
            mutations: pairs(&[mutation]),
            ..fields("detect", format!("detect-mutant-{name}"))
        };
        bounded(f, len + 1)
    };
    let rows = [
        reach("witnessHeldDeclinesSilent", silent("held: true"))?,
        reach("witnessHeldDeclinesDeclared", declared(one_class))?,
        reach("witnessHeldAnswersUnknown", held_answer.clone())?,
        reach("witnessBrakedDeclaration", declared(braked))?,
        mutant(
            "suspecting-observer-nominates",
            "NominationNeedsHearing",
            silent("healthy: false"),
            (HEARING_RULE, r#"else if (e.held) "ObserverUnhealthy""#),
        ),
        mutant(
            "held-observer-nominates",
            "OwnHealthBarsNominationAndDeadVote",
            silent("held: true"),
            (
                HEARING_RULE,
                r#"else if (not(e.healthy)) "ObserverUnhealthy""#,
            ),
        ),
        mutant(
            "held-prober-votes-dead",
            "OwnHealthBarsNominationAndDeadVote",
            held_answer,
            (ANSWER_RULE, r#"pure def answer(held: bool): str = "Dead""#),
        ),
        mutant(
            "untrusted-clock-nominates",
            "NominationNeedsTrustedClock",
            silent("clock: false"),
            (CLOCK_RULE, r#"else if (false) "ClockUntrusted""#),
        ),
        mutant(
            "one-vote-nominates",
            "NominationNeedsQuorum",
            one_vote,
            (QUORUM_RULE, r#"else if (e.dead < 1) "Quorum""#),
        ),
        mutant(
            "declarations-brake-nothing",
            "BrakedDeclarationNeedsSecondClass",
            declared(braked),
            (BRAKE_RULE, "pure def braked(e: Evidence): bool = false"),
        ),
    ];
    rows.into_iter().map(Case::try_from).collect()
}

fn temporal() -> Result<Vec<Case>, Refusal> {
    let progress = bounded(
        CaseFields {
            temporal: Some("progress".into()),
            ..fields("detect", "detect-progress".into())
        },
        100,
    );
    let declared = CaseFields {
        name: "detect-declared-progress".into(),
        temporal: Some("declaredProgress".into()),
        step: Some("declareStep".into()),
        ..progress.clone()
    };
    let broken = |f: &CaseFields, mutation: (&str, &str)| CaseFields {
        name: f.name.replacen("detect-", "detect-broken-", 1),
        expected: Expected::Violation,
        mutations: pairs(&[mutation]),
        ..f.clone()
    };
    let wider = GRAY_RULE.replace(
        r#"p.kind == "Gray" or"#,
        r#"p.kind == "Gray" or p.kind == "Declared" or"#,
    );
    let rows = [
        progress.clone(),
        broken(
            &progress,
            (r#"), weakFair(probe("b"), "#, r#"), weakFair(probe("a"), "#),
        ),
        declared.clone(),
        broken(&declared, (GRAY_RULE, &wider)),
    ];
    rows.into_iter().map(Case::try_from).collect()
}

#[rustfmt::skip]
fn mutants() -> Result<Vec<Case>, Refusal> {
    let mutant = |family: &str, name: &str, invariant: &str, recipe: Vec<String>, mutations: &[(&str, &str)]| {
        let len = recipe.len();
        let f = CaseFields {
            invariant: Some(invariant.into()),
            expected: Expected::Violation,
            recipe,
            mutations: pairs(mutations),
            ..fields(family, format!("{family}-mutant-{name}"))
        };
        bounded(f, len + 1)
    };
    let gray = |tail: &[&str]| owned(&[&HEALTHY[..], tail].concat());
    let detect = |name, invariant, recipe, mutations: &[(&str, &str)]| mutant("detect", name, invariant, recipe, mutations);
    let route = |name, invariant, recipe, mutations: &[(&str, &str)]| mutant("route", name, invariant, recipe, mutations);
    let monotonic = |name, recipe, mutation| route(name, "RouteMonotonic", recipe, &[mutation]);
    let ordered = |name, tail: &[&str], mutation| {
        let recipe = [vec![receive(Frame { bound: false, ..F })], owned(tail)].concat();
        route(name, "WithdrawalOrdered", recipe, &[mutation])
    };
    let r = receive;
    let kept_on_older = "else if (below({ g: f.g, a: f.a }, { g: old.g, a: old.a })) old";
    let gray_masked = GRAY_RULE.replace("e.grayVotes", "(e.grayVotes and not(e.declaredVotes))");
    let ordered_binder = "val ordered = newest and s == binder";
    vec![
        // The mutant declares on the third healthy flat window.
        detect("healthy-flat-window-declares", "HealthyWindowNeverDeclares", owned(&HEALTHY[..6]), &[
            ("pure def declaring(p: Peer): bool = p.seen and not(p.affirmed)", "pure def declaring(p: Peer): bool = p.seen"),
            ("val kept = if (p.affirmed) 0 else p.declared", "val kept = p.declared"),
        ]),
        // The mutant declares after two declaring windows, one window before the onset count.
        detect("early-declared-onset", "DeclaredNeedsOnsetCount", owned(&DECLARED[..4]), &[
            ("val declares = declaring(p) and declared >= 3", "val declares = declaring(p) and declared >= 2"),
        ]),
        // The mutant resets the declared count when an observed window closes with no heartbeat.
        detect("empty-close-resets-declared", "DeclaredCountFollowsWindows", owned(&["beat(1, 1, false)", WINDOW, WINDOW]), &[(
            "val declared = if (declaring(p)) cap(kept + 1, 3) else kept",
            "val declared = if (declaring(p)) cap(kept + 1, 3) else if (observed and not(p.seen)) 0 else kept",
        )]),
        detect("retrack-keeps-declared", "DeclaredCountFollowsWindows", owned(&["beat(1, 1, false)", WINDOW, "retrack"]), &[(
            "{ ...fresh, generation: 2, trackedSince: now, seq: peer.seq, progress: peer.progress }",
            "{ ...fresh, generation: 2, trackedSince: now, seq: peer.seq, progress: peer.progress, declared: peer.declared }",
        )]),
        detect("reattempt-ends-declared", "DeclaredCountFollowsWindows", owned(&["beat(1, 1, false)", WINDOW, "reattempt"]), &[(
            "declared: if (peer.affirmed) 0 else peer.declared }",
            "declared: 0 }",
        )]),
        detect("reattempt-keeps-declared-on-healthy", "DeclaredCountFollowsWindows",
            owned(&["beat(1, 1, false)", WINDOW, "beat(2, 1, true)", "reattempt"]), &[(
            "declared: if (peer.affirmed) 0 else peer.declared }",
            "declared: peer.declared }",
        )]),
        // The mutant reads an unobserved window after a declaration as declared.
        detect("gap-reads-declared", "DeclaredReadingIsFresh",
            owned(&[&DECLARED[..], &["beat(4, 1, false)", "closeWindow(false, false)"]].concat()),
            &[(r#"not(declaring(peer) and observed)) "Gray""#, r#"not(declaring(peer))) "Gray""#)]),
        detect("unhealthy-window-restarts-silent-exit", "UnhealthyWindowKeepsSilentExit",
            owned(&[&SUSPECT[..], &["beat(1, 1, true)", WINDOW, "beat(2, 1, false)", WINDOW]].concat()),
            &[(r#"val keptExit = if (held == "Silent" and declaring(p)) p.exit else 0"#, "val keptExit = 0")]),
        detect("declared-vote-masks-gray", "GrayNominationHasSecondClass",
            [owned(&PROBED), vec![nominate("declaredVotes: true, grayVotes: true, second: false")]].concat(),
            &[(GRAY_RULE, &gray_masked)]),
        detect("stalled-resets-gray", "GrayPreserved", gray(&["beat(5, 1, true)"]), &[(
            "else { ...p, seq: seq, seen: true, affirmed: p.affirmed or healthy, empty: 0,",
            r#"else { ...p, seq: seq, seen: true, affirmed: p.affirmed or healthy, empty: 0, kind: "Alive","#,
        )]),
        detect("gray-exits-on-seen", "GrayExitNeedsProgress", gray(&["beat(5, 1, true)", WINDOW, "beat(6, 1, true)", WINDOW]), &[(
            r#"val nonempty = if (held == "Gray") p.progressed else if (held == "Declared") false else p.seen and p.affirmed"#,
            "val nonempty = p.seen",
        )]),
        monotonic("latest-arrival-merge", vec![r(F), r(Frame { a: 1, ..F })], (kept_on_older,
            r#"else if (below({ g: f.g, a: f.a }, { g: old.g, a: old.a })) { g: f.g, a: f.a, x: f.x, kind: "Bound" }"#)),
        monotonic("accept-below-high-water", vec![r(F), response(Frame { a: 1, ..F })],
            ("f.g == h.g and f.a == h.a and f.x == h.x", "f.g == h.g and f.a <= h.a and f.x == h.x")),
        monotonic("order-on-epoch-alone", vec![r(Frame { g: 2, a: 1, ..F }), r(Frame { a: 3, ..F })], (
            "pure def below(f: { g: int, a: int }, h: { g: int, a: int }): bool = f.g < h.g or (f.g == h.g and f.a < h.a)",
            "pure def below(f: { g: int, a: int }, h: { g: int, a: int }): bool = f.a < h.a",
        )),
        monotonic("retired-generation-rebinds", vec![r(Frame { dark: true, ..F }), r(Frame { a: 3, ..F })],
            ("    if (old.kind == \"Dark\" and f.g <= old.g) old\n    else if", "    if")),
        monotonic("stale-retirement-darkens", vec![r(Frame { g: 2, a: 1, ..F }), r(Frame { a: 3, dark: true, ..F })], (kept_on_older,
            r#"else if (below({ g: f.g, a: f.a }, { g: old.g, a: old.a })) (if (f.dark) { ...old, kind: "Dark" } else old)"#)),
        monotonic("lower-retirement-ignored", vec![r(Frame { a: 3, ..F }), r(Frame { dark: true, ..F })],
            ("    else if (f.dark and f.g == old.g) { g: f.g, a: if (f.a > old.a) f.a else old.a, x: 0, kind: \"Dark\" }\n", "")),
        monotonic("dark-absorbs-later-generations", vec![r(Frame { dark: true, ..F }), r(Frame { g: 2, a: 1, dark: true, ..F })],
            ("    if (old.kind == \"Dark\" and f.g <= old.g) old\n", "    if (old.kind == \"Dark\") old\n")),
        monotonic("dark-sends-requests", vec![r(Frame { dark: true, ..F }), "request".into()],
            (r#"sent: Set("Candidate", "Bound").contains(hw.kind)"#, r#"sent: Set("Candidate", "Bound", "Dark").contains(hw.kind)"#)),
        monotonic("candidate-keeps-any-binding", vec![r(F), r(Frame { a: 3, bound: false, ..F })],
            (r#"else if (tie and old.kind == "Bound") "Bound""#, r#"else if (old.kind == "Bound") "Bound""#)),
        ordered("overtaken-withdrawal-unbinds", &["ready(1, 2)", "withdraw(1, 1)"], (ordered_binder, "val ordered = s == binder")),
        ordered("withdrawal-ignores-binder", &["ready(1, 1)", "ready(2, 3)", "withdraw(1, 2)"], (ordered_binder, "val ordered = newest")),
        ordered("ready-on-bound-keeps-binder", &["ready(1, 1)", "ready(2, 3)", "withdraw(1, 2)"],
            ("turn' = turn + 1, binder' = s,", "turn' = turn + 1, binder' = if (binds(hw, merged)) s else binder,")),
    ]
    .into_iter()
    .map(Case::try_from)
    .collect()
}

fn after_prefixes() -> Result<Vec<Case>, Refusal> {
    let scheduled = |name: String, prefix: &[&str], invariant: &str, scheduler: &str| {
        let f = CaseFields {
            invariant: Some(invariant.into()),
            step: Some("prefixed".into()),
            extra: prefixed(prefix, scheduler)?,
            ..fields("detect", name)
        };
        Ok::<_, Refusal>(bounded(f, prefix.len() + FREE))
    };
    let run =
        |name: String, prefix: &[&str], invariant: &str| scheduled(name, prefix, invariant, "step");
    let reach = |name: String, prefix: &[&str], reached: &str| {
        let mut f = run(name, prefix, "unreached")?;
        f.expected = Expected::Violation;
        f.after = Some(Integer::from(prefix.len() + 1));
        f.extra.push_str(&format!(
            "  val unreached = not(turn > {} and {reached})\n",
            prefix.len()
        ));
        Ok::<_, Refusal>(f)
    };
    let mut rows = Vec::new();
    for (name, prefix) in PREFIXES {
        rows.push(run(
            format!("detect-safety-after-{name}"),
            prefix,
            "safety",
        )?);
        rows.push(reach(
            format!("detect-reach-heartbeat-after-{name}"),
            prefix,
            r#"ev.act == "window" and prior.seen"#,
        )?);
    }
    rows.push(reach(
        "detect-reach-promotion-after-gray-declaring".into(),
        &GRAY_DECLARING,
        "witnessGrayPromoted",
    )?);
    rows.push(CaseFields {
        expected: Expected::Violation,
        after: Some(Integer::from(DECLARED.len())),
        mutations: pairs(&[(
            r#"val held = if (p.kind == "Declared" and p.affirmed) "Gray" else p.kind"#,
            "val held = p.kind",
        )]),
        ..run(
            "detect-mutant-declared-kept-on-healthy".into(),
            &DECLARED,
            "HealthyWindowNeverDeclares",
        )?
    });
    rows.push(scheduled(
        "detect-safety-restart-after-declared".into(),
        &DECLARED,
        "safety",
        "restartStep",
    )?);
    rows.push(CaseFields {
        expected: Expected::Violation,
        after: Some(Integer::from(DECLARED.len())),
        mutations: pairs(&[(
            "val declares = declaring(p) and declared >= 3",
            "val declares = declared >= 3",
        )]),
        ..scheduled(
            "detect-mutant-empty-window-declares-behind-reattempt".into(),
            &DECLARED,
            "DeclaredNeedsOnsetCount",
            "restartStep",
        )?
    });
    rows.into_iter().map(Case::try_from).collect()
}

/// `prefixed` schedules each action of `prefix` at its turns and the model's `scheduler` action from the
/// prefix's end on. It returns a `Refusal` when the recipe text of a nonempty prefix lacks the
/// `recipe` frame it strips.
fn prefixed(prefix: &[&str], scheduler: &str) -> Result<String, Refusal> {
    let grouped = fixtures::case::grouped(Some(prefix));
    let branches = if prefix.is_empty() {
        ""
    } else {
        grouped
            .strip_prefix("  action recipe = any {\n")
            .and_then(|body| body.strip_suffix("  }\n"))
            .ok_or_else(|| Refusal(format!("the recipe text lacks its frame: {grouped:?}")))?
    };
    Ok(format!(
        "  action prefixed = any {{\n{branches}    all {{ turn >= {}, {scheduler} }},\n  }}\n",
        prefix.len()
    ))
}

pub(crate) fn trace_case(family: &str, recipe: &[&str]) -> String {
    let bindings = format!("BOUND = {}", recipe.len() + 1);
    let extra = fixtures::case::grouped(Some(recipe));
    fixtures::case::module("coreCase", family, &bindings, &extra)
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let family = &case.fields().family;
    let bindings = format!("BOUND = {}", forms::setting(case, "BOUND", BOUND));
    let mut texts = forms::instance_as(
        case,
        source,
        family,
        "coreCase",
        &bindings,
        fixtures::case::grouped,
        super::dispatch::read_model,
    )?;
    // A replay's result rests on each model that a trace it binds names, since the committed
    // traces are held to those models' digests. So a replay lists each such model, whole, behind
    // its own inputs.
    if case.fields().command == Command::Replay {
        let declared = declaration(case)?;
        for model in declared.traces().iter().map(Trace::model) {
            if texts.iter().all(|(file, _)| file != model) {
                let text = super::dispatch::read_model(&forms::pure_joined(source, model))?;
                texts.push((model.to_owned(), text));
            }
        }
    }
    Ok(texts)
}

fn set(value: &Option<String>) -> Option<String> {
    value.clone().filter(|text| !text.is_empty())
}

/// `passed` is the step the command passes to the checker for `f`: `recipe` for a case with a
/// recipe, otherwise the step the case names, and `fixedStep` for a case that names a temporal
/// property and no step.
fn passed(f: &CaseFields) -> Option<String> {
    if !f.recipe.is_empty() {
        return Some("recipe".to_owned());
    }
    set(&f.step).or_else(|| set(&f.temporal).map(|_| "fixedStep".to_owned()))
}

/// `stepped` states the step the command passes for a search whose case defines nothing of its
/// own. With an empty `extra` and no recipe the case's instance module holds the model's import
/// alone, so the step is an action the model defines: it scripts no turn and runs at every turn
/// from the model's own `init`. A case that brings a definition, as a case under the `prefixed`
/// wrapper or along a recipe does, states nothing here, and neither does a search the command
/// passes no step. The command serves the detect and the route family alike, and so does this
/// site: the route family's cases name no step and no temporal property, so each states
/// nothing.
#[cfg(target_os = "linux")]
pub(super) fn stepped(case: &Case) -> Option<Stepped> {
    let f = case.fields();
    if !f.extra.is_empty() || !f.recipe.is_empty() {
        return None;
    }
    let step = passed(f)?;
    Some(Stepped {
        action: step.clone(),
        step,
        turns: Vec::new(),
        model_init: true,
        reduced: false,
    })
}

fn command(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    match f.command {
        Command::Replay => {
            let test = match f.name.as_str() {
                WITNESS_REPLAY => WITNESS_REPLAY_TEST.to_owned(),
                RESTART_REPLAY => RESTART_REPLAY_TEST.to_owned(),
                _ => format!(
                    "failover::detect_route_replay_tests::generated_{}_traces_replay",
                    f.family
                ),
            };
            return Ok(forms::replay_argv(&test));
        }
        Command::Typecheck => {
            return Ok(forms::typecheck_argv(quint, &format!("{}.qnt", f.family)));
        }
        Command::Tlc | Command::Simulate => {}
    }
    let temporal = set(&f.temporal);
    let Some(property) = temporal.clone().or_else(|| f.invariant.clone()) else {
        return Err(Refusal(format!(
            "{}: the {} command checks an invariant or a temporal property, and the case names neither",
            f.name, f.family
        )));
    };
    let step = passed(f);
    let verify = if temporal.is_some() {
        forms::temporal_argv
    } else {
        forms::verify_argv
    };
    Ok(verify(
        quint,
        directory,
        port,
        "coreCase",
        &property,
        step.as_deref(),
    ))
}

fn declaration(case: &Case) -> Result<Declaration, Refusal> {
    let trace = |(name, recipe): (&str, Vec<String>), model: &str| {
        let mut metadata = Object::new();
        let actions = recipe
            .into_iter()
            .map(|a| Value::String(a.into()))
            .collect();
        metadata.insert("recipe", Value::Array(actions));
        Trace::new(name, model, metadata)
    };
    let (directory, sets) = match case.fields().name.as_str() {
        WITNESS_REPLAY => (WITNESS_FIXTURES, vec![("detect", witness_recipes())]),
        RESTART_REPLAY => (RESTART_FIXTURES, vec![("restart", restart_recipes())]),
        _ => {
            let both = ["detect", "route"].map(|family| (family, fixture_recipes(family)));
            (FIXTURES, both.to_vec())
        }
    };
    let mut traces = Vec::new();
    for (set, rows) in sets {
        let model = format!("{}.qnt", fixture_model(set));
        for row in rows {
            traces.push(trace(row, &model)?);
        }
    }
    Declaration::new(directory, "cores", traces)
}

static MODULE: Module = Module {
    witness_model: None,
    cases,
};

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &MODULE,
    inputs,
    argv: command,
    binds_traces: Traces::Bound(declaration),
};
