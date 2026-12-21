//! Each case reads the fields listing of the checkout this crate stands in, whose root is two
//! directories above `CARGO_MANIFEST_DIR`, and holds the member `stepped` of a named case to a
//! text written out by hand from the family's tables.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use crate::json::{self, Value};
use crate::quint_check::listing::listed_fields;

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
/// no turn for the root `serving` and the six actions of the root `takenOver`.
#[test]
fn the_reclaim_wrapper_states_its_root_s_prefix_a_narrower_action_and_a_start_of_its_own() {
    let own = [false, false, true];
    assert_eq!(
        stated("tenure-reclaim-serving-h3"),
        member("prefixed", &[], "reclaimStep", own)
    );
    let taken_over = [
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
/// eight turns and a reduction for `capture-suffix`, five turns and none for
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
/// tenure wrapper over another root than a reclaim root's, the detect family's own wrapper, the
/// wrappers of the standbys, suffix and preserve families, a step of the preserve model, a run
/// along a recipe, a search under no step, a replay and a type check.
#[test]
fn a_case_of_a_site_that_states_nothing_holds_a_null_member() {
    for name in [
        "tenure-takeover-NoEpochReuse",
        "tenure-restart-NoEpochReuse",
        "tenure-handoff-serving",
        "tenure-takeover-afterArmReport1",
        "tenure-takeover-afterSupersededPreempt",
        "detect-safety-after-gray",
        "standbys-reserved-safety",
        "suffix-handoff-safety",
        "preserve-fallback-safety",
        "preserve-safety-damage",
        "binder-campaign",
        "detect-safety",
        "read-safety",
        "loss-replay",
        "typecheck",
    ] {
        assert_eq!(stated(name), "null", "{name}");
    }
}
