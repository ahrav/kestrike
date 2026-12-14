#![cfg(target_os = "linux")]

use super::super::INVALID;
use super::super::evidence_support::{Run, object, told};
use super::{Declared, Kinds, declaration, kinds};
use crate::json::Text;

fn listed(line: &str) -> (Run, super::Evidence) {
    let run = Run::new("r-one");
    let changes = format!(r#"{{"listing": {{"alpha": {line}}}}}"#);
    let evidence = run.opened(&run.record_with(&changes));
    (run, evidence)
}

fn declared(class: &str, fails: &str) -> Result<Option<Declared>, (super::super::Code, String)> {
    let line = format!(r#"{{"class": "{class}", "cluster": false, "fails": {fails}}}"#);
    let (_run, evidence) = listed(&line);
    declaration(&evidence, "alpha").map_err(|verdict| told(&verdict))
}

#[test]
fn a_listing_line_holds_a_class_a_cluster_marker_and_a_fails_line_or_none() {
    let sentence = "run.json records no listing line for the swept profile alpha";
    let lines = [
        "null",
        r#"{"class": 1, "cluster": true, "fails": null}"#,
        r#"{"class": "history", "cluster": 1, "fails": null}"#,
        r#"{"class": "history", "cluster": true, "fails": 7}"#,
        r#"{"class": "history", "fails": null}"#,
    ];
    for line in lines {
        let (_run, evidence) = listed(line);
        let refused = declaration(&evidence, "alpha").expect_err("no line");
        assert_eq!(told(&refused), (INVALID, sentence.to_owned()), "{line}");
    }
    let (_run, evidence) = listed(r#"{"class": "history", "cluster": true}"#);
    let unstated = declaration(&evidence, "alpha").expect_err("a judge fault");
    let sentence = "judge fault: KeyError: 'fails'";
    assert_eq!(told(&unstated), (INVALID, sentence.to_owned()));
    let other = declaration(&evidence, "beta").expect_err("no line");
    assert_eq!(
        told(&other).1,
        "run.json records no listing line for the swept profile beta"
    );
}

#[test]
fn a_declaration_is_a_violation_with_a_code_of_1_to_255_or_an_unsuccessful_witness() {
    let violation = |code: u8, rule: &str| Ok(Some(Declared::Violation(code, Text::from(rule))));
    assert_eq!(
        declared("history", r#""violation 7 a rule  text""#),
        violation(7, "a rule  text")
    );
    assert_eq!(
        declared("history", r#""violation 255 r""#),
        violation(255, "r")
    );
    let witness = Ok(Some(Declared::Unsuccessful(Text::from("the  witness"))));
    assert_eq!(
        declared("history", r#""unsuccessful the  witness""#),
        witness
    );
    assert_eq!(declared("cluster", "null"), Ok(None));
    let forms = ", which is neither `violation <code> <rule>` nor `unsuccessful <witness>`";
    for fails in [
        "violation 0 r",
        "violation 256 r",
        "violation 07 r",
        "violation +7 r",
        "violation 7",
        "violation 7 ",
        "unsuccessful",
        "unsuccessful ",
        "caught 7 r",
        "",
    ] {
        let refused = declared("history", &format!(r#""{fails}""#));
        let sentence = format!("the listing declares alpha's failure as '{fails}'{forms}");
        assert_eq!(refused, Err((INVALID, sentence)), "{fails}");
    }
    let long = format!("violation 0 {}", "r".repeat(300));
    let (_, detail) = declared("history", &format!(r#""{long}""#)).expect_err("refused");
    assert_eq!(
        detail,
        format!(
            "the listing declares alpha's failure as '{}'{forms}",
            &long[..200]
        )
    );
    let class = "the listing declares a failure of alpha, whose class is 'cluster', not history";
    assert_eq!(
        declared("cluster", r#""violation 7 r""#),
        Err((INVALID, class.to_owned()))
    );
}

#[test]
fn a_violation_code_past_the_integer_digit_limit_is_a_judge_fault() {
    let (most, past) = ("9".repeat(4300), "9".repeat(4301));
    let forms = ", which is neither `violation <code> <rule>` nor `unsuccessful <witness>`";
    let fault = "judge fault: ValueError: Exceeds the limit (4300) for integer string conversion: \
                 value has 4301 digits; use sys.set_int_max_str_digits() to increase the limit";
    let refused = declared("history", &format!(r#""violation {most} r""#));
    let shown = &format!("violation {most} r")[..200];
    let sentence = format!("the listing declares alpha's failure as '{shown}'{forms}");
    assert_eq!(refused, Err((INVALID, sentence)));
    for fails in [format!("violation {past} r"), format!("violation {past}")] {
        let refused = declared("history", &format!(r#""{fails}""#));
        assert_eq!(refused, Err((INVALID, fault.to_owned())));
    }
    let class = "the listing declares a failure of alpha, whose class is 'cluster', not history";
    let other = declared("cluster", &format!(r#""violation {past} r""#));
    assert_eq!(other, Err((INVALID, class.to_owned())));
    let zero = format!("violation 0{past} r");
    let refused = declared("history", &format!(r#""{zero}""#));
    let sentence = format!(
        "the listing declares alpha's failure as '{}'{forms}",
        &zero[..200]
    );
    assert_eq!(refused, Err((INVALID, sentence)));
    let witness = Text::from(format!("{past} w").as_str());
    assert_eq!(
        declared("history", &format!(r#""unsuccessful {past} w""#)),
        Ok(Some(Declared::Unsuccessful(witness)))
    );
}

#[test]
fn a_status_entry_s_markers_agree_with_the_listing() {
    let judged = |line: &str, entry: &str| {
        let (_run, evidence) = listed(line);
        let status = object(&format!(r#"{{"profiles": {{"alpha": {entry}}}}}"#));
        kinds(&evidence, &status, "alpha").map_err(|verdict| {
            let (code, detail) = told(&verdict);
            assert_eq!(code, INVALID, "{detail}");
            detail
        })
    };
    let history = r#"{"class": "history", "cluster": false, "fails": "violation 7 r"}"#;
    let quiet = r#"{"class": "history", "cluster": true, "fails": null}"#;
    let cluster = r#"{"class": "cluster", "cluster": true, "fails": null}"#;
    let live = r#"{"class": "live", "cluster": false, "fails": null}"#;
    let plain = Kinds {
        failing: false,
        cluster: false,
    };
    assert_eq!(judged(live, "{}"), Ok(plain));
    let failing = Kinds {
        failing: true,
        cluster: false,
    };
    let passing = Kinds {
        failing: false,
        cluster: true,
    };
    assert_eq!(
        judged(history, r#"{"failing_history": true, "history": true}"#),
        Ok(failing)
    );
    assert_eq!(judged(history, r#"{"failing_history": true}"#), Ok(failing));
    assert_eq!(judged(history, "7"), Ok(failing));
    assert_eq!(judged(quiet, "{}"), Ok(passing));
    assert_eq!(
        judged(cluster, r#"{"failing_history": false, "history": false}"#),
        Ok(passing)
    );
    let marker = |shown: &str, declares: &str| {
        Err(format!(
            "the status marks alpha's failing_history {shown} and the worker's listing {declares} failure of it"
        ))
    };
    assert_eq!(judged(history, "{}"), marker("None", "declares"));
    assert_eq!(
        judged(history, r#"{"failing_history": 1}"#),
        marker("1", "declares")
    );
    assert_eq!(
        judged(quiet, r#"{"failing_history": true}"#),
        marker("True", "declares no")
    );
    assert_eq!(
        judged(quiet, r#"{"failing_history": null}"#),
        marker("None", "declares no")
    );
    let class = |shown: &str, class: &str| {
        Err(format!(
            "the status marks alpha's history {shown} and the worker's listing gives it class '{class}'"
        ))
    };
    assert_eq!(
        judged(quiet, r#"{"history": false}"#),
        class("False", "history")
    );
    assert_eq!(
        judged(cluster, r#"{"history": true}"#),
        class("True", "cluster")
    );
    assert_eq!(
        judged(cluster, r#"{"history": null}"#),
        class("None", "cluster")
    );
}

#[test]
fn a_status_without_a_profiles_object_is_a_judge_fault_behind_the_listing_s_verdicts() {
    let cluster = r#"{"class": "cluster", "cluster": true, "fails": null}"#;
    for (status, fault) in [
        ("{}", "judge fault: KeyError: 'profiles'"),
        (
            r#"{"profiles": null}"#,
            "judge fault: AttributeError: 'NoneType' object has no attribute 'get'",
        ),
        (
            r#"{"profiles": []}"#,
            "judge fault: AttributeError: 'list' object has no attribute 'get'",
        ),
    ] {
        let (_run, evidence) = listed(cluster);
        let refused = kinds(&evidence, &object(status), "alpha").expect_err("a judge fault");
        assert_eq!(told(&refused), (INVALID, fault.to_owned()), "{status}");
    }
    let (_run, evidence) = listed(r#"{"class": "cluster", "cluster": true, "fails": "x"}"#);
    let refused = kinds(&evidence, &object("{}"), "alpha").expect_err("the declaration's verdict");
    let sentence = "the listing declares a failure of alpha, whose class is 'cluster', not history";
    assert_eq!(told(&refused), (INVALID, sentence.to_owned()));
}
