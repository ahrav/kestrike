use super::*;

fn lane_call(module: &str, evidence: &str) -> String {
    format!("lane 'workspace' Some('{module}') '{evidence}' '{REV}'")
}

/// The inputs file names `a` ahead of `z`, so a judge that called the paths in descending order or
/// in the order of the class names would log `z` first.
#[test]
fn two_comparison_paths_are_called_in_the_order_the_inputs_file_first_names_them() {
    let row = row("judge/two-paths-in-order");
    assert_eq!(stated(row), Some("order"));
    let (result, fake) = replayed(row);
    assert_eq!(fake.log, ["comparison 'a'", "comparison 'z'"]);
    let receipt = Value::Object(result.expect("the two comparisons are judged"));
    for (class, wanted) in [("same-host-restart", "fail"), ("host-loss", "pass")] {
        let found = verdict(kind(&receipt, class, "progress", "hardware"));
        assert_eq!(found, wanted, "{class}");
    }
}

#[test]
fn an_uncredited_requirement_ahead_of_a_null_one_gives_its_reasons_first() {
    let turned = receipt_of("judge/reopen-order-turned");
    let requires = read(&turned, &["reopen", "requires"]);
    assert_eq!(keys(requires), ["namespace", "coverage"]);
    assert_eq!(verdict(read(&turned, &["reopen"])), "closed");
    let unrun = |record: &str| {
        format!("namespace record {record} is uncredited: no lane evidence for job workspace")
    };
    assert_eq!(
        reasons(&turned, &["reopen", "reasons"]),
        [
            unrun("store-namespace-fixture"),
            unrun(COVERAGE_RECORD),
            "no coverage record".to_owned()
        ]
    );
}

/// A shared evidence path still requires separate package and comparison calls.
#[test]
fn each_judge_is_called_with_the_job_module_and_path_its_entry_names() {
    assert_eq!(log_of("judge/reopen-apart"), [lane_call("reopen", "w")]);
    let (modules, calls) = run_of("judge/one-job-two-modules");
    assert_eq!(calls, ["w1", "w2"]);
    assert_eq!(
        log_of("judge/one-job-two-modules"),
        [lane_call("m", "w1"), lane_call("n", "w2")]
    );
    assert_eq!(
        keys(read(&modules, &["evidence", "lanes"])),
        [r#"["workspace", "m"]"#, r#"["workspace", "n"]"#]
    );
    let (result, fake) = replayed(row("judge/one-path-two-methods"));
    assert_eq!(fake.log, ["package 'p'", "comparison 'p'"]);
    assert_eq!(result.map_err(|refusal| refusal.kind()), Err(Kind::Fault));
    let (refused, fake) = replayed(row("judge/sizing-behind-refusals"));
    assert_eq!(fake.log, ["package 'cr'", "comparison 'cmp'", "sizing 's'"]);
    let refused = Value::Object(refused.expect("the refusals leave a receipt"));
    let sizing = word(read(&refused, &["evidence", "sizing"]));
    assert!(hex(sizing, 64), "the sizing evaluation is identified");
}
