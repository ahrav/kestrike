use super::super::super::core::evidence_support::told;
use super::super::super::core::{Family as _, HELD, INVALID};
use super::super::sweep_support::{scenario, sweep};
use super::Validity;
use crate::json::Object;

fn judged(record: &str, status: &str) -> (super::Code, String) {
    let (_run, mut evidence) = sweep(record, status, "");
    let read = evidence.run().clone();
    let decided = Validity.decide(&Object::new(), &scenario(), &mut evidence);
    assert_eq!(*evidence.run(), read);
    match decided {
        Ok((code, detail)) => (code, detail.to_string()),
        Err(verdict) => told(&verdict),
    }
}

#[test]
fn a_sweep_of_the_controls_is_valid_on_each_control_s_own_counts() {
    let detail = "valid: order-1 10 runs of 2 required, 1 replays, 3 link faults; order-2 8 runs of 2 required, \
                  1 replays, 2 link faults";
    assert_eq!(judged("{}", "{}"), (HELD, detail.to_owned()));
}

#[test]
fn a_control_run_s_defect_is_a_label_that_no_swept_profile_carries() {
    let (code, detail) = judged(r#"{"mode": "control", "defect": "order-1-plant"}"#, "{}");
    let label = format!("; control order-1-plant on build {}", "a".repeat(64));
    assert_eq!(code, HELD, "{detail}");
    assert!(detail.ends_with(&label), "{detail}");
}

#[test]
fn each_control_has_the_row_s_runs_a_replay_no_suspect_and_a_delivered_link_fault() {
    let refused = |status: &str| {
        let (code, detail) = judged("{}", status);
        assert_eq!(code, INVALID, "{detail}");
        detail
    };
    let few = r#"{"profiles": {"order-2": {"runs": 1, "next": 1, "caught": 1, "uncredited": {"unsuccessful: the control's plant took no effect": 0}}}, "controls": {"runs": 11, "no_effect": 5}}"#;
    let (_run, mut evidence) = super::super::sweep_support::sweep_with(
        r#"{"runs": {"order-2": {"next": 1}}}"#,
        few,
        "",
        [10, 1],
    );
    let short = Validity
        .decide(&Object::new(), &scenario(), &mut evidence)
        .expect_err("under the minimum");
    assert_eq!(
        told(&short).1,
        "minimum unmet: order-2 has 1 runs, and the row requires 2"
    );
    let replay = refused(r#"{"profiles": {"order-1": {"replays": 0}}}"#);
    assert_eq!(
        replay,
        "order-1 has no replay, so no run of it was shown to replay in a fresh process"
    );
    let faults = refused(r#"{"profiles": {"order-2": {"faults_delivered": 0}}}"#);
    assert_eq!(
        faults,
        "order-2 delivered no link fault, so the row's injection oracle saw no fault"
    );
    let flags = refused(r#"{"no_window": ["order-1"]}"#);
    assert_eq!(
        flags,
        "the totals carry the flags ['no_window'], and the sweep of a valid run exits 0 with none"
    );
    let alarm = refused(r#"{"alarm": "1 control runs were missed"}"#);
    assert_eq!(
        alarm,
        r#"the totals carry {"alarm": "1 control runs were missed"}"#
    );
    let floor = refused(r#"{"profiles": {"order-1": {"faults_delivered": null}}}"#);
    assert_eq!(
        floor,
        "control order-1 records faults_delivered as None, which is no count"
    );
}

#[test]
fn a_control_with_a_listed_suspect_is_invalid_with_its_first_key() {
    let run = super::super::super::core::evidence_support::Run::new("r-one");
    let lines = format!(
        "{}{}",
        run.suspect("order-2", "violation: b", "violation", 3),
        run.suspect("order-2", "violation: a", "violation", 4)
    );
    let status = r#"{"profiles": {"order-2": {"suspects": 2, "suspect_keys": {"violation: b": 1, "violation: a": 1}}}}"#;
    let (_run, mut evidence) = sweep("{}", status, &lines);
    let refused = Validity
        .decide(&Object::new(), &scenario(), &mut evidence)
        .expect_err("a suspect");
    assert_eq!(
        told(&refused),
        (
            INVALID,
            "order-2 lists 2 suspects: ['violation: a']".to_owned()
        )
    );
}
