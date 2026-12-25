//! The cases on what a site states read the fields listing of the checkout this crate stands
//! in, whose root is two directories above `CARGO_MANIFEST_DIR`, and hold the member `stepped`
//! of a named case to a text written out by hand from the family's tables. The cases on
//! `pinned` and on what a site does not state hold `pinned` and `Stepped::of` to declarations
//! built by hand, or taken from a family's generator and changed in one text.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use super::{Stepped, pinned};
use crate::json::{self, Integer, Value};
use crate::quint_check::listing::listed_fields;
use crate::quint_check::tenure::{RECLAIM_MUTANTS, RECLAIM_ROOTS, RECLAIM_RUNS, reclaim_cases};
use crate::quint_check::{Case, CaseFields, Command, Depth};

/// The member `stepped` of each case of the fields listing, as one line of JSON, under the
/// case's name. Each name here stands once in the listing.
static STATED: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let top = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let listed = listed_fields(top).expect("the checkout's cases list");
    let stated = |case: &Value| {
        let Value::Object(case) = case else {
            panic!("a listed case is an object");
        };
        let Some(Value::String(name)) = case.get("name") else {
            panic!("a listed case holds its name");
        };
        let stepped = case
            .get("stepped")
            .expect("the fields form holds the member");
        assert_eq!(case.len(), 19, "{name}: the fields and the one member");
        (name.to_string(), json::line(stepped))
    };
    listed.iter().map(stated).collect()
});

fn stated(name: &str) -> &'static str {
    STATED.get(name).map_or("no such case", String::as_str)
}

/// `member` writes a member as the listing does, with `turns` as the texts of the scripted
/// actions and `flags` as `model_init`, `reduced` and `pinned`.
fn member(step: &str, turns: &[&str], action: &str, flags: [bool; 3]) -> String {
    let quoted: Vec<String> = turns
        .iter()
        .map(|turn| json::line(&Value::String((*turn).into())))
        .collect();
    let [model_init, reduced, pinned] = flags;
    format!(
        r#"{{"step": "{step}", "turns": [{}], "count": {}, "action": "{action}", "model_init": {model_init}, "reduced": {reduced}, "pinned": {pinned}}}"#,
        quoted.join(", "),
        turns.len()
    )
}

/// The loss family's `rooted` wrapper states the root's prefix as its turns ahead of the model's
/// `step`: none for the root with no prefix, the five actions of the root `opened`, and for a
/// mutant whose wrapper holds the root's stand one turn more, the stand ahead of `step`. Each
/// search starts at the model's own `init` on unreduced inputs, and a safety case pins its
/// depth at its bound and one more where a mutant, which expects a violation, declares none.
#[test]
fn the_rooted_wrapper_states_its_root_s_prefix_ahead_of_the_model_s_step() {
    let whole = [true, false, true];
    assert_eq!(
        stated("loss-safety-init"),
        member("rooted", &[], "step", whole)
    );
    let opened = [
        "lose(1)",
        r#"begin(1, "replacement", 1)"#,
        "request(1)",
        "request(1)",
        "request(1)",
    ];
    assert_eq!(
        stated("loss-safety-opened"),
        member("rooted", &opened, "step", whole)
    );
    let abandoned = [
        "lose(1)",
        r#"begin(1, "replacement", 1)"#,
        "request(1)",
        "request(1)",
        "request(1)",
        r#"begin(1, "create", 1)"#,
        "request(1)",
        "request(1)",
        "request(1)",
        r#"call(1, "make", true)"#,
        "request(1)",
        "request(1)",
        "lose(3)",
        r#"begin(1, "abandon", 1)"#,
        "request(1)",
        "request(1)",
        "request(1)",
        r#"st.procs.get(1).op == "abandon" and st.procs.get(1).pc == "retire" and st.procs.get(1).vol == 3, step"#,
    ];
    assert_eq!(
        stated("loss-mutant-next-attempt-opens-unheld"),
        member("rooted", &abandoned, "step", [true, false, false])
    );
}

/// The tenure family's reclaim wrapper states the reclaim root's prefix as its turns ahead of
/// `reclaimStep`, an action narrower than the model's `step`, and a start of the case's own:
/// The `serving` prefix takes zero turns, `takenOver` takes ten, `ended` takes twelve and `paused` takes
/// fourteen.
#[test]
fn the_reclaim_wrapper_states_its_root_s_prefix_a_narrower_action_and_a_start_of_its_own() {
    let own = [false, false, true];
    assert_eq!(
        stated("tenure-reclaim-serving-h3"),
        member("prefixed", &[], "reclaimStep", own)
    );
    let taken_over = [
        r#"fenceEnd("h1")"#,
        r#"fenceMark("h1")"#,
        r#"fenceEnd("h3")"#,
        r#"fenceMark("h3")"#,
        r#"takeoverStart("h2")"#,
        "decideAny",
        "reply(2)",
        "takeoverReport1(2)",
        "takeoverPreempt(2)",
        "restartReport2(2)",
    ];
    assert_eq!(
        stated("tenure-reclaim-takenOver-h3"),
        member("prefixed", &taken_over, "reclaimStep", own)
    );
    let ended = [&taken_over[..], &["reportPoll", "dropPair(1)"]].concat();
    assert_eq!(
        stated("tenure-reclaim-ended-h3"),
        member("prefixed", &ended, "reclaimStep", own)
    );
    let paused = [
        r#"fenceEnd("h1")"#,
        r#"fenceMark("h1")"#,
        r#"takeoverStart("h2")"#,
        "decideAny",
        "reply(2)",
        r#"nameStandby("h3")"#,
        r#"fenceEnd("h2")"#,
        r#"fenceMark("h2")"#,
        r#"takeoverStart("h3")"#,
        "decideAny",
        "reply(3)",
        "takeoverReport1(3)",
        "takeoverPreempt(3)",
        "restartReport2(3)",
    ];
    assert_eq!(
        stated("tenure-reclaim-paused-h3"),
        member("prefixed", &paused, "reclaimStep", own)
    );
    let roots: [(&str, &[&str]); 4] = [
        ("serving", &[]),
        ("takenOver", &taken_over),
        ("ended", &ended),
        ("paused", &paused),
    ];
    for (root, prefix) in roots {
        let name = format!("tenure-reclaim-{root}-h4");
        let four_hosts = member("prefixed", prefix, "reclaimStep", own);
        assert_eq!(stated(&name), four_hosts, "{name}");
    }
    let attach = [
        r#"recordAttach("h4")"#,
        "attachRequest(4, true)",
        "enroll(4)",
    ];
    let attached = [&taken_over[..], &attach].concat();
    assert_eq!(
        stated("tenure-reach-witnessFourthAttach"),
        member("prefixed", &attached, "reclaimStep", [false; 3])
    );
}

/// The detect family's command states the step it passes for a search whose case defines
/// nothing of its own: the case's step where it names one, and `fixedStep` for the case that
/// names a temporal property and no step. Each is an action of the model, narrower than its
/// `step`, behind no scripted turn, and neither case declares a depth.
#[test]
fn the_detect_command_states_the_step_it_passes_also_where_the_case_names_none() {
    let unpinned = [true, false, false];
    assert_eq!(
        stated("detect-declared-progress"),
        member("declareStep", &[], "declareStep", unpinned)
    );
    assert_eq!(
        stated("detect-progress"),
        member("fixedStep", &[], "fixedStep", unpinned)
    );
}

/// The join family's projections state the row's prefix as the turns of the generated wrapper
/// ahead of the row's step, and reduced inputs for the row that replaces a text of a source:
/// eight turns and a reduction for `capture-suffix`, for its safety case and for a mutant of
/// it, which declares no depth; five turns and none for
/// `coverage-preserve`, and for `prefix-saturation` the projection's `step` itself with no turn
/// and no reduction.
#[test]
fn the_join_projections_state_the_row_s_prefix_and_its_reduced_inputs() {
    let captured = [
        "bind(0, 1)",
        "publish(0)",
        "seal",
        "blockDone",
        "bind(1, 2)",
        "publish(1)",
        "seal",
        "blockDone",
    ];
    assert_eq!(
        stated("join-capture-suffix-safety"),
        member("component", &captured, "step", [true, true, true])
    );
    assert_eq!(
        stated("join-capture-suffix-mutant-release-ignores-hold"),
        member("component", &captured, "step", [true, true, false])
    );
    let preserved = ["fill(0)", "fill(1)", "capture", "publish", "settle"];
    assert_eq!(
        stated("join-coverage-preserve-safety"),
        member("component", &preserved, "step", [true, false, true])
    );
    assert_eq!(
        stated("join-prefix-saturation-safety"),
        member("step", &[], "step", [true, false, true])
    );
}

/// A case of any other site states nothing: a step that is a relation of the tenure model, a
/// tenure wrapper over another root than a reclaim root's, the detect family's own wrapper, a
/// detect run along a recipe, the wrappers of the standbys, suffix and preserve families, a
/// step of the preserve model, a run along a recipe, a search under no step, among them the
/// route family's, whose cases the detect family's command runs, a replay and a type check.
#[test]
fn a_case_of_a_site_that_states_nothing_holds_a_null_member() {
    for name in [
        "tenure-takeover-NoEpochReuse",
        "tenure-restart-NoEpochReuse",
        "tenure-handoff-serving",
        "tenure-takeover-afterArmReport1",
        "tenure-takeover-afterSupersededPreempt",
        "detect-safety-after-gray",
        "detect-mutant-healthy-flat-window-declares",
        "standbys-reserved-safety",
        "suffix-handoff-safety",
        "preserve-fallback-safety",
        "preserve-safety-damage",
        "binder-campaign",
        "detect-safety",
        "read-safety",
        "route-safety",
        "route-reach-witnessCandidate",
        "loss-replay",
        "typecheck",
    ] {
        assert_eq!(stated(name), "null", "{name}");
    }
}

/// A case pins its depth where it declares it as its own `BOUND` and one more, and nowhere
/// else: a depth at the bound or two past it, no depth, a depth beside no `BOUND` of the case's
/// own, a `BOUND` that is no decimal number, and a `BOUND` that spells its number with a sign
/// or an underscore are not pinned. A reading that takes any declared depth as pinned fails
/// the second and the third row, and a reading of the bound by the rules of Python's `int`,
/// as the projections' generator reads it, fails the last two.
#[test]
fn a_depth_is_pinned_only_as_the_case_s_own_bound_and_one_more() {
    let declared = |bound: Option<&str>, depth: Option<u64>| {
        let mut fields = CaseFields::new("stray");
        if let Some(bound) = bound {
            fields.settings.insert("BOUND".into(), bound.into());
        }
        fields.depth = depth.map(|depth| Depth::from(Integer::from(depth)));
        pinned(&fields)
    };
    assert!(declared(Some("13"), Some(14)));
    for (bound, depth) in [
        (Some("13"), Some(13)),
        (Some("13"), Some(15)),
        (Some("13"), None),
        (None, Some(14)),
        (Some("thirteen"), Some(14)),
        (Some("+13"), Some(14)),
        (Some("1_3"), Some(14)),
    ] {
        assert!(!declared(bound, depth), "{bound:?} {depth:?}");
    }
}

/// The join site states a member for the cases its rows' projections generate and for no other
/// case under a row's name. A case named under the row with no prefix that brings a wrapper of
/// its own, with a scripted turn, states nothing, where a site that reads the name alone would
/// state no turn and the row's step for it; and neither does a case under the safety case's
/// own name and step that adds a definition, where a site that reads names and steps would.
/// The row's own safety case, built by hand with the fields the projection gives it, states
/// its member.
#[test]
fn a_join_case_that_its_row_s_projection_does_not_generate_states_nothing() {
    let mut fields = CaseFields::new("join-prefix-saturation-scripted");
    fields.family = "join".into();
    fields.invariant = Some("safety".into());
    fields.settings.insert("BOUND".into(), "11".into());
    fields.depth = Some(Depth::from(Integer::from(12u64)));
    fields.step = Some("component".into());
    fields.extra =
        "  action component = any { all { turn == 0, seal }, all { turn >= 1, step } }\n".into();
    let scripted = Case::try_from(fields.clone()).expect("the declaration is valid");
    assert_eq!(Stepped::of(&scripted), None);

    fields.name = "join-prefix-saturation-safety".into();
    fields.step = Some("step".into());
    let redefined = Case::try_from(fields.clone()).expect("the declaration is valid");
    assert_eq!(Stepped::of(&redefined), None);

    fields.extra = String::new();
    let generated = Case::try_from(fields).expect("the declaration is valid");
    let stated = Stepped::of(&generated).expect("the row's own safety case");
    assert_eq!(
        json::line(&stated.member(&generated)),
        member("step", &[], "step", [true, false, true])
    );
}

/// The fields of the loss family's safety case over the root with no prefix, written out by
/// hand as the family's generator declares them.
fn loss_safety_init() -> CaseFields {
    let mut fields = CaseFields::new("loss-safety-init");
    fields.family = "loss".into();
    fields.invariant = Some("rootSafety".into());
    fields.settings.insert("BOUND".into(), "13".into());
    fields.depth = Some(Depth::from(Integer::from(14u64)));
    fields.step = Some("rooted".into());
    fields.extra =
        "  action rooted = any {\n    all { turn >= 0, step },\n  }\n  val rootSafety = safety\n"
            .into();
    fields
}

/// A case that is no search states nothing, whatever wrapper or step it carries: the loss
/// family's safety case over the root with no prefix, built by hand, states its member as a
/// search, and the same fields as a type check, which the runner passes no step, state none.
/// The loss site holds a case to its generator's list, which holds no type check, so that row
/// fails for no reading of the command. The rows that do are the detect site's, which states a
/// case by its fields alone: a declaration that names the action `declareStep` states it as a
/// search under `tlc` and under `simulate`, and states nothing as a type check or a replay. A
/// member stated without a look at the case's command states the step for those two.
#[test]
fn a_case_that_is_no_search_states_nothing_whatever_wrapper_it_carries() {
    let mut fields = loss_safety_init();
    let search = Case::try_from(fields.clone()).expect("the declaration is valid");
    let stated = Stepped::of(&search).expect("the search states its member");
    assert_eq!(
        json::line(&stated.member(&search)),
        member("rooted", &[], "step", [true, false, true])
    );

    fields.command = Command::Typecheck;
    let typed = Case::try_from(fields).expect("the declaration is valid");
    assert_eq!(Stepped::of(&typed), None);

    let declared = member("declareStep", &[], "declareStep", [true, false, false]);
    let stated = [
        Command::Tlc,
        Command::Simulate,
        Command::Typecheck,
        Command::Replay,
    ]
    .map(|command| {
        let mut fields = CaseFields::new("detect-stray");
        fields.family = "detect".into();
        fields.temporal = Some("declaredProgress".into());
        fields.step = Some("declareStep".into());
        fields.command = command;
        let case = Case::try_from(fields).expect("the declaration is valid");
        let stated = Stepped::of(&case).map(|stated| json::line(&stated.member(&case)));
        (command, stated)
    });
    let expected = [
        (Command::Tlc, Some(declared.clone())),
        (Command::Simulate, Some(declared)),
        (Command::Typecheck, None),
        (Command::Replay, None),
    ];
    assert_eq!(stated, expected);
}

/// The loss site states a member for the cases the family's generator holds and for no other
/// case, whatever its name and however its text opens. Under the safety case's own name and
/// fields, three declarations the generator does not write state nothing: a text that opens
/// with the generated wrapper and goes on to narrow the wrapper's action, where a site that
/// reads how the text opens states the whole search; a wrapper that scripts a turn no root's
/// prefix holds, where a site that finds the root by the case's name, or falls back to the
/// root with no prefix, states it too; and the property named as a temporal one, a case the
/// family's command refuses to run.
#[test]
fn a_loss_case_that_the_family_s_generator_does_not_hold_states_nothing() {
    let mut continued = loss_safety_init();
    continued.extra = "  action rooted = any {\n    all { turn >= 0, step },\n  }\n    .actionAll(st.hostLost == Set())\n  val rootSafety = safety\n".into();
    let mut strange = loss_safety_init();
    strange.extra = "  action rooted = any {\n    all { turn == 0, request(9) },\n    all { turn >= 1, step },\n  }\n  val rootSafety = safety\n".into();
    let mut temporal = loss_safety_init();
    temporal.temporal = temporal.invariant.take();
    let stated = [
        ("continued", continued),
        ("strange", strange),
        ("temporal", temporal),
    ]
    .map(|(kind, fields)| {
        let case = Case::try_from(fields).expect("the declaration is valid");
        (kind, Stepped::of(&case).is_some())
    });
    let none = [
        ("continued", false),
        ("strange", false),
        ("temporal", false),
    ];
    assert_eq!(stated, none);
}

/// The tenure site states a member for the cases the family's reclaim generator holds and for
/// no other case. The generator's case over the root `serving` states no turn, `reclaimStep`
/// and a start of its own. Its fields state nothing with a text that opens with the generated
/// wrapper and goes on to narrow the wrapper's action, where a site that reads how the text
/// opens states the root's turns, and with a wrapper that scripts a turn no reclaim root
/// holds, where a site that finds the root by the case's name states them too.
#[test]
fn a_reclaim_case_that_the_family_s_generator_does_not_hold_states_nothing() {
    let generated = reclaim_cases(&*RECLAIM_ROOTS, &*RECLAIM_RUNS, &*RECLAIM_MUTANTS)
        .expect("the family's reclaim cases generate");
    let named = |case: &&Case| case.fields().name == "tenure-reclaim-serving-h3";
    let serving = generated.iter().find(named).expect("the root's case");
    let stated = Stepped::of(serving).expect("the generated case states its member");
    assert_eq!(
        json::line(&stated.member(serving)),
        member("prefixed", &[], "reclaimStep", [false, false, true])
    );

    let (wrapper, safety) = ("  action prefixed = reclaimStep\n", "  val reclaimSafety");
    let rewritten = |old: &str, new: &str| {
        let mut fields = serving.fields().clone();
        fields.extra = fields.extra.replacen(old, new, 1);
        assert_ne!(fields.extra, serving.fields().extra, "{old}");
        Case::try_from(fields).expect("the declaration is valid")
    };
    let continued = rewritten(safety, &format!("    .actionAll(true)\n{safety}"));
    assert_eq!(Stepped::of(&continued), None);
    let strange = rewritten(
        wrapper,
        "  action prefixed = any { all { turn == 0, decideAny }, all { turn >= 1, reclaimStep } }\n",
    );
    assert_eq!(Stepped::of(&strange), None);
}
