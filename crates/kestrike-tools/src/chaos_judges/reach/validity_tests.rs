#![cfg(target_os = "linux")]

use super::super::super::core::evidence_support::object;
use super::super::super::core::{Family as _, HELD, INVALID, Section};
use super::super::shared::SCOPE;
use super::super::sweep_support::{CONTROL, judged, judged_on, row, scenario};
use super::Validity;

const PARTS: &str = "cluster-swarm 100 runs, 1 replays; cluster-broad 100 runs, 1 replays; cluster-pressure 100 runs, 1 replays";

#[test]
fn a_sound_sweep_is_valid_with_each_profile_s_runs_and_replays() {
    let detail = format!("valid: campaign sweep exited 0; {PARTS}");
    assert_eq!(
        judged(&mut Validity, &row(), "{}", "{}", ""),
        (HELD, detail)
    );
    assert_eq!(Validity.scope(), Some(SCOPE));
    assert_eq!(Validity.section(), Section::Scenarios);
    let other = r#"{"profiles": {"cluster-broad": {"runs": 90, "replays": 7}}}"#;
    let detail = "valid: campaign sweep exited 0; cluster-swarm 100 runs, 1 replays; cluster-broad 90 runs, 7 \
                  replays; cluster-pressure 100 runs, 1 replays";
    assert_eq!(
        judged(&mut Validity, &row(), "{}", other, ""),
        (HELD, detail.to_owned())
    );
}

#[test]
fn a_sweep_with_a_reach_verdict_stays_valid_and_names_its_keys() {
    let tail = "the sweep's reach verdict unreached is the reach invariant's";
    let detail = format!("valid: campaign sweep exited 1; {PARTS}; {tail}");
    let control = judged(&mut Validity, &row(), CONTROL.0, CONTROL.1, "");
    assert_eq!(control, (HELD, detail));
    let unpassed = r#"{"no_pass": ["cluster-broad"], "unreached": {"cluster-swarm": ["hits"]},
        "profiles": {"cluster-broad": {"pass": 0, "covered": 0, "reached": null}}}"#;
    let (code, detail) = judged(&mut Validity, &row(), r#"{"sweep_exit": 1}"#, unpassed, "");
    let tail = "; the sweep's reach verdict no_pass, unreached is the reach invariant's";
    assert_eq!(code, HELD, "{detail}");
    assert!(detail.ends_with(tail), "{detail}");
}

#[test]
fn a_weighted_row_gives_one_clause_for_each_name_of_its_sweep_list() {
    let mut weighted = scenario();
    let load = r#"{"reference": "cluster-swarm,cluster-swarm,cluster-broad,cluster-pressure; weighted",
        "workers": 2, "batch_s": 5, "for_s": 10, "count_restarts": 3}"#;
    weighted.insert("load", crate::json::Value::Object(object(load)));
    let record = r#"{"profiles": ["cluster-swarm", "cluster-swarm", "cluster-broad", "cluster-pressure"],
        "commands": {"sweep": ["/c", "sweep", "--root", "/roots/r", "--archive", "/a", "--campaign", "r-one",
            "--profiles", "cluster-swarm,cluster-swarm,cluster-broad,cluster-pressure", "--workers", "2",
            "--batch", "5", "--for", "10", "--set", "restarts=3"]}}"#;
    let (code, detail) = judged_on(&mut Validity, &row(), &weighted, [record, "{}", ""]);
    let expected =
        format!("valid: campaign sweep exited 0; cluster-swarm 100 runs, 1 replays; {PARTS}");
    assert_eq!((code, detail), (HELD, expected));
}

#[test]
fn a_sweep_that_is_not_sound_has_no_valid_run() {
    let alarm = r#"{"alarm": "1 control runs were missed"}"#;
    let (code, detail) = judged(&mut Validity, &row(), r#"{"sweep_exit": 1}"#, alarm, "");
    let expected = "the totals carry alarm \"1 control runs were missed\", the sweep's mark of a missed \
                    control or history run";
    assert_eq!((code, detail.as_str()), (INVALID, expected));
}

/// Under Python 3.9.25, `chaos/judges/reach/validity.py` reads a sweep status of 989 nested arrays:
/// 994 less the call depth the family names.
#[test]
fn the_reach_validity_names_the_call_depth_at_which_its_script_first_reads_the_status() {
    assert_eq!(Validity.status_frame(), 5);
}
