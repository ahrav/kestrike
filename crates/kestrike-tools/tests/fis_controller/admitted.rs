use kestrike_tools::fis_controller::check_operator;
use kestrike_tools::json::{self, Text, Value};

use crate::fis_support::process::{Fixture, Run};
use crate::fis_support::{VOLUME, operator};

/// Raw JSON preserves duplicate members so `json::parse` and `json::parse_unique` receive the same input.
fn contract_with(first: &str) -> String {
    format!(
        r#"{{{first}, "account": "111122223333", "region": "us-east-1",
            "role_arn": "arn:aws:iam::1:role/fis", "volumes": ["{VOLUME}"],
            "attachments": {{"{VOLUME}": ["i-1"]}}, "effect_timeout_seconds": 2, "stop_alarms": []}}"#
    )
}

#[test]
fn a_contract_member_given_twice_is_admitted_under_its_last_value() {
    let alarm = "arn:aws:cloudwatch:us-east-1:111122223333:alarm:a";
    let text = contract_with(&format!(r#""stop_alarms": ["{alarm}"]"#));
    let document = json::parse(&text).expect("the reader takes the repeated member");
    let admitted = check_operator(&document).expect("the contract is admitted");
    assert_eq!(
        admitted.stop_alarms(),
        &[] as &[Text],
        "the first stop alarm is dropped"
    );
    let text = contract_with(r#""role_arn": "arn:aws:iam::2:role/other""#);
    let document = json::parse(&text).expect("the reader takes the repeated member");
    let admitted = check_operator(&document).expect("the contract is admitted");
    assert_eq!(
        admitted.role_arn(),
        &Text::from("arn:aws:iam::1:role/fis"),
        "the first role is dropped"
    );
    assert!(
        json::parse_unique(&text).is_err(),
        "the reader of distinct keys refuses the same text"
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_effect_timeout_no_longer_than_the_poll_starts_the_fault_and_halts_the_episode() {
    let poll = || Run {
        extra: vec!["--poll".into(), "2".into()],
        ..Run::default()
    };
    let mut fixture = Fixture::new("effect-at-poll");
    fixture.operator = operator("2");
    let ran = fixture.run_episode(poll());
    assert_eq!(ran.code, Some(1), "{}", ran.out());
    assert_eq!(ran.text("status"), "HALTED", "{}", ran.out());
    assert_eq!(ran.text("verdict"), "INCONCLUSIVE", "{}", ran.out());
    assert_eq!(
        ran.get("first_failure"),
        Some(&Value::String(Text::from(
            "the experiment ran without an observed timeout"
        ))),
        "{}",
        ran.out()
    );
    assert_eq!(fixture.count("fis start-experiment"), 1, "{}", ran.out());
    assert_eq!(fixture.count("fis stop-experiment"), 1, "{}", ran.out());

    fixture.operator = operator("3");
    fixture.clear_calls();
    let ran = fixture.run_episode(poll());
    assert_eq!(ran.code, Some(0), "{}", ran.out());
    assert_eq!(ran.text("verdict"), "HELD", "{}", ran.out());
    assert_eq!(fixture.count("fis stop-experiment"), 0, "{}", ran.out());
}
