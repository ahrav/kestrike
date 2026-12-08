use super::super::evidence_support::{Run, object, scenario, told, value};
use super::super::{INCOMPLETE, INVALID};
use super::recorded_exit;

fn checked(changes: &str) -> Option<(super::super::Code, String)> {
    let run = Run::new("r-one");
    let evidence = run.opened(&run.record_with(changes));
    evidence
        .check(&scenario())
        .err()
        .map(|verdict| told(&verdict))
}

fn invalid(changes: &str) -> String {
    let (code, detail) = checked(changes).expect("the record is refused");
    assert_eq!(code, INVALID, "{detail}");
    detail
}

#[test]
fn the_complete_record_of_the_scenario_row_passes_the_check() {
    assert_eq!(checked("{}"), None);
}

#[test]
fn the_recorded_sweep_exit_is_0_or_1_and_every_other_value_has_its_verdict() {
    let run = Run::new("r-one");
    let mut evidence = run.opened(&run.record());
    let mut told_for = |exit: &str| {
        let record = run.record_with(&format!(r#"{{"sweep_exit": {exit}}}"#));
        evidence.judged_as(record, None, |held| {
            recorded_exit(held).map_err(|v| told(&v))
        })
    };
    assert_eq!(told_for("0"), Ok(0));
    assert_eq!(told_for("1"), Ok(1));
    for exit in ["3", "4"] {
        let sentence =
            format!("campaign sweep exited {exit}, so the root's records are no complete sweep");
        assert_eq!(told_for(exit), Err((INCOMPLETE, sentence)));
    }
    let signal = "campaign sweep was ended by signal 9".to_owned();
    assert_eq!(told_for("-9"), Err((INCOMPLETE, signal)));
    for (exit, shown) in [
        ("2", "2"),
        ("true", "True"),
        ("1.0", "1.0"),
        ("null", "None"),
        ("\"0\"", "'0'"),
    ] {
        let sentence =
            format!("campaign sweep exited {shown}: it refused its arguments or an input record");
        assert_eq!(told_for(exit), Err((INVALID, sentence)), "{exit}");
    }
}

#[test]
fn the_check_names_the_first_field_the_record_lacks() {
    let fields = [
        (r#"{"schema": true}"#, "schema 1"),
        (r#"{"schema": 1.0}"#, "schema 1"),
        (r#"{"scenario": ""}"#, "scenario"),
        (r#"{"system_build": "abc"}"#, "system_build"),
        (r#"{"campaign": "other"}"#, "campaign, which is the run id"),
        (r#"{"mode": "dry"}"#, "mode, live or control"),
        (r#"{"defect": "Not-A-Name"}"#, "defect"),
        (r#"{"defect": null}"#, "defect"),
        (r#"{"harness": {}}"#, "harness"),
        (r#"{"started": "2026-02-30T00:00:00Z"}"#, "started"),
        (r#"{"counts": []}"#, "counts"),
        (r#"{"profiles": []}"#, "profiles"),
        (r#"{"profiles": ["alpha", "a--b"]}"#, "profiles"),
        (r#"{"schema": 2, "profiles": []}"#, "schema 1"),
    ];
    for (changes, field) in fields {
        assert_eq!(
            invalid(changes),
            format!("run.json lacks its {field}"),
            "{changes}"
        );
    }
    let named = invalid(r#"{"run_id": "r-two"}"#);
    assert_eq!(named, "run.json names run 'r-two' and sits in 'r-one'");
}

#[test]
fn a_live_run_names_no_defect_and_a_control_names_one() {
    let live = invalid(r#"{"defect": "d-one"}"#);
    let rule = "; a live run names no defect and a control names one";
    assert_eq!(
        live,
        format!("run.json records mode live with the defect 'd-one'{rule}")
    );
    let control = invalid(r#"{"mode": "control"}"#);
    assert_eq!(
        control,
        format!("run.json records mode control with the defect ''{rule}")
    );
    assert_eq!(checked(r#"{"mode": "control", "defect": "d-one"}"#), None);
}

#[test]
fn a_run_that_did_not_end_by_itself_is_incomplete_ahead_of_a_changed_row() {
    let unmarked = "run.json does not mark the run complete: campaign sweep did not return by itself \
                    or the evidence was not written";
    for changes in [
        r#"{"complete": false, "scenario_row": "x"}"#,
        r#"{"complete": 1}"#,
    ] {
        assert_eq!(
            checked(changes),
            Some((INCOMPLETE, unmarked.to_owned())),
            "{changes}"
        );
    }
    let stopped = [
        (
            r#"{"deadline_fired": true}"#,
            "deadline fired True, signal None",
        ),
        (
            r#"{"deadline_fired": null}"#,
            "deadline fired None, signal None",
        ),
        (
            r#"{"signal": 15, "scenario_row": "x"}"#,
            "deadline fired False, signal 15",
        ),
    ];
    for (changes, words) in stopped {
        let sentence = format!("the run was stopped: {words}");
        assert_eq!(checked(changes), Some((INCOMPLETE, sentence)), "{changes}");
    }
    let exit = checked(r#"{"sweep_exit": 4, "scenario_row": "x"}"#).expect("refused");
    assert_eq!(exit.0, INCOMPLETE);
    let changed = invalid(r#"{"scenario_row": "x"}"#);
    assert_eq!(
        changed,
        "the scenario row differs from the row the run started with"
    );
}

#[test]
fn a_complete_record_names_each_command_s_exit_the_dispatch_and_one_binary_digest() {
    let head = "run.json marks the run complete and ";
    let rules = [
        (
            r#"{"listing_exit": 1}"#,
            "campaign sim capabilities exited 1",
        ),
        (
            r#"{"status_exit": null}"#,
            "campaign sweep-status exited None",
        ),
        (
            r#"{"confirm_exit": false}"#,
            "campaign confirm exited False",
        ),
        (
            r#"{"findings_exit": 2, "confirm_dispatch": "x"}"#,
            "campaign findings exited 2",
        ),
        (
            r#"{"confirm_dispatch": "held"}"#,
            "campaign confirm reported dispatch 'held'",
        ),
    ];
    for (changes, words) in rules {
        assert_eq!(invalid(changes), format!("{head}{words}"), "{changes}");
    }
    let hashed =
        "the campaign binary hashed otherwise after the last command than before the first";
    let digest = "a".repeat(64);
    let other = "b".repeat(64);
    let binaries = [
        "null".to_owned(),
        format!(
            r#"{{"sha256": "{digest}", "sha256_after": "{other}", "source_sha256_after": "{digest}"}}"#
        ),
        format!(
            r#"{{"sha256": "{digest}", "sha256_after": "{digest}", "source_sha256_after": "{other}"}}"#
        ),
        format!(r#"{{"sha256": "{digest}", "sha256_after": "{digest}"}}"#),
        r#"{"sha256": "abc", "sha256_after": "abc", "source_sha256_after": "abc"}"#.to_owned(),
    ];
    for binary in binaries {
        let changes = format!(r#"{{"campaign_binary": {binary}}}"#);
        assert_eq!(invalid(&changes), format!("{head}{hashed}"), "{changes}");
    }
}

fn with_file(name: &str, bytes: &str) -> (Run, super::Evidence) {
    let run = Run::new("r-one");
    run.write(name, bytes.as_bytes());
    let evidence = run.opened(&run.record());
    (run, evidence)
}

#[test]
fn the_status_loses_its_wall_clock_members_at_every_depth() {
    let document = r#"{"campaign": "r-one", "counts": {"restarts": 3}, "elapsed_s": 1.5,
        "profiles": {"alpha": {"runs": 2, "busy_us": 7, "inner": [{"runs_per_s": 1, "kept": 0}]}}}"#;
    let (_run, mut evidence) = with_file("sweep-status.json", document);
    let status = evidence.status().expect("the status reads");
    let kept = r#"{"campaign": "r-one", "counts": {"restarts": 3},
        "profiles": {"alpha": {"runs": 2, "inner": [{"kept": 0}]}}}"#;
    assert_eq!(status, object(kept));
}

#[test]
fn a_status_of_another_campaign_or_other_counts_is_invalid() {
    let unnamed = "sweep-status.json is unreadable: it names no campaign and no profiles";
    for document in [
        r#"{"campaign": "r-one", "profiles": []}"#,
        r#"{"campaign": 1, "profiles": {}}"#,
    ] {
        let (_run, mut evidence) = with_file("sweep-status.json", document);
        let refused = evidence.status().expect_err("refused");
        assert_eq!(told(&refused), (INVALID, unnamed.to_owned()), "{document}");
    }
    let (_run, mut evidence) = with_file(
        "sweep-status.json",
        r#"{"campaign": "r-one", "profiles": {}, "counts": {"restarts": 3.0}}"#,
    );
    let refused = evidence.status().expect_err("refused");
    let sentence = "the status names campaign 'r-one' with counts {'restarts': 3.0}, and the run swept \
                    'r-one' with {'restarts': 3}";
    assert_eq!(told(&refused), (INVALID, sentence.to_owned()));
}

#[test]
fn an_absent_status_names_the_recorded_exit_and_the_first_200_code_points_of_the_refusal() {
    let run = Run::new("r-one");
    let refusal = "x".repeat(300);
    let changes = format!(r#"{{"status_exit": 2, "status_refusal": "{refusal}"}}"#);
    let mut evidence = run.opened(&run.record_with(&changes));
    let refused = evidence.status().expect_err("refused");
    let head = "the run has no sweep-status.json; campaign sweep-status exited 2: ";
    assert_eq!(
        told(&refused),
        (INVALID, format!("{head}{}", "x".repeat(200)))
    );
}

#[test]
fn a_suspect_line_names_its_key_profile_class_run_and_seed() {
    let good = r#"{"key": "k", "profile": "alpha", "class": "violation", "run": 0, "seed": 18446744073709551616}"#;
    let (_run, mut evidence) = with_file("suspects.jsonl", &format!("{good}\n"));
    assert_eq!(*evidence.suspects().expect("a formed line"), [value(good)]);
    let lines = [
        r#"[1]"#,
        r#"{"key": 1, "profile": "alpha", "class": "violation", "run": 0, "seed": 0}"#,
        r#"{"key": "k", "profile": "alpha", "run": 0, "seed": 0}"#,
        r#"{"key": "k", "profile": "alpha", "class": "violation", "run": -1, "seed": 0}"#,
        r#"{"key": "k", "profile": "alpha", "class": "violation", "run": 0, "seed": true}"#,
    ];
    for line in lines {
        let (_run, mut evidence) = with_file("suspects.jsonl", &format!("{good}\n{line}\n"));
        let (code, detail) = told(&evidence.suspects().expect_err("refused"));
        assert_eq!(code, INVALID, "{line}");
        let head = "suspects.jsonl holds a line without its key, profile, class, run or seed: ";
        assert!(detail.starts_with(head), "{detail}");
        assert!(detail.chars().count() <= head.len() + 80, "{detail}");
    }
}

#[test]
fn a_finding_stands_in_the_verified_or_the_held_form_and_once_in_its_form() {
    let verified =
        r#"{"id": "f", "verified": {"kind": "violation"}, "resolved": false, "blocker": true}"#;
    let held = r#"{"id": "f", "held": "why", "held_code": "c", "blocker": true}"#;
    let (_run, mut evidence) = with_file(
        "findings.json",
        &format!(r#"{{"findings": [{verified}, {held}]}}"#),
    );
    assert_eq!(
        evidence.findings().expect("two forms of one id"),
        [value(verified), value(held)]
    );
    let neither = "findings.json holds the finding 'f' in neither the verified nor the held form";
    let rows = [
        (r#"{"findings": {}}"#.to_owned(), "findings.json holds no list of findings"),
        (r#"{"findings": [1]}"#.to_owned(), "findings.json holds no list of findings"),
        (r#"{"findings": [{"id": ""}]}"#.to_owned(), "findings.json holds a finding without its id"),
        (r#"{"findings": [{"id": "f", "verified": {"kind": "v"}, "resolved": 0, "blocker": true}]}"#.to_owned(), neither),
        (r#"{"findings": [{"id": "f", "verified": {"kind": "v"}, "resolved": true, "blocker": true, "held": "x"}]}"#.to_owned(), neither),
        (r#"{"findings": [{"id": "f", "held": "why", "held_code": "c", "blocker": false}]}"#.to_owned(), neither),
        (r#"{"findings": [{"id": "f", "held": "why", "held_code": "c", "blocker": true, "verified": null}]}"#.to_owned(), neither),
        (format!(r#"{{"findings": [{verified}, {verified}]}}"#), "findings.json holds two verified findings 'f'"),
        (format!(r#"{{"findings": [{held}, {verified}, {held}]}}"#), "findings.json holds two held findings 'f'"),
    ];
    for (document, sentence) in rows {
        let (_run, mut evidence) = with_file("findings.json", &document);
        let refused = evidence.findings().expect_err("refused");
        assert_eq!(told(&refused), (INVALID, sentence.to_owned()), "{document}");
    }
    let run = Run::new("r-one");
    let mut evidence =
        run.opened(&run.record_with(r#"{"confirm_exit": 1, "findings_exit": null}"#));
    let absent = evidence.findings().expect_err("absent");
    let sentence =
        "the run has no findings.json; campaign confirm exited 1 and campaign findings exited None";
    assert_eq!(told(&absent), (INVALID, sentence.to_owned()));
}

#[test]
fn the_history_holds_one_line_for_each_swept_profile() {
    let line = r#"{"profile": "alpha", "runs": {"first": 0, "next": 8}}"#;
    let (_run, mut evidence) = with_file("history.jsonl", &format!("{line}\n"));
    let history = evidence.history().expect("one line");
    assert_eq!(history.get("alpha"), Some(&object(line)));
    assert_eq!(history.len(), 1);
    let sentence = "history.jsonl does not hold one line for each swept profile";
    for lines in [
        "",
        "[]\n",
        &format!("{line}\n{line}\n"),
        &format!("{line}\n{{\"profile\": \"beta\"}}\n"),
        "{\"profile\": \"beta\"}\n",
    ] {
        let (_run, mut evidence) = with_file("history.jsonl", lines);
        let refused = evidence.history().expect_err("refused");
        assert_eq!(told(&refused), (INVALID, sentence.to_owned()), "{lines:?}");
    }
}
