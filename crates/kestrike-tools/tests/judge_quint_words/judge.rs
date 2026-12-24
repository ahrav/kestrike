//! `judge` on each evidence of [`super::scenarios`] that it refuses, and on a report's name that
//! holds a link.

use kestrike_tools::json::{self, Value};

use super::observed::{
    Observed, Passed, Stated, head_commit, indented, laid, observed, parsed, quoted, verdict,
};
use super::scenarios::{Scenario, cases, identities, joins, records, shards};

/// `refused` holds a refusing start of `judge` to its scenario: the judgment's code as the exit
/// status, the report as one line of standard output, the reason on standard error, and the
/// report and the receipt written, with the manifest and the pins of a join.
pub(super) fn refused(seen: &Observed, scenario: &Scenario, passed: &Passed) {
    let of = scenario.name;
    let reason = seen.filled(&scenario.reason);
    assert_eq!(seen.ended.code, Some(i32::from(scenario.code)), "{of}");
    assert_eq!(seen.ended.err, format!("judge-quint: {reason}\n"), "{of}");
    let members = [
        "\"cases\": {}".to_owned(),
        format!("\"code\": {}", scenario.code),
        "\"credited\": false".to_owned(),
        format!("\"reason\": {}", quoted(&reason)),
        format!("\"shards\": {}", passed.manifest),
        format!("\"verdict\": \"{}\"", verdict(scenario.code)),
    ];
    let members: Vec<&str> = members
        .iter()
        .map(String::as_str)
        .filter(|member| seen.joined || !member.starts_with("\"shards\""))
        .collect();
    let line = format!("{{{}}}", members.join(", "));
    assert_eq!(seen.ended.out, format!("{line}\n"), "{of}");
    let text = seen.read("report.json");
    if passed.manifest == "{}" {
        assert_eq!(
            text,
            format!("{{\n  {}\n}}\n", members.join(",\n  ")),
            "{of}"
        );
    } else {
        assert_eq!(indented(&text, of), line, "{of}");
    }
    let mut written = vec!["evidence/receipt.json", "evidence/report.json"];
    if seen.joined {
        written = vec![
            "evidence/pins.txt",
            "evidence/quint-shards.json",
            "evidence/receipt.json",
            "evidence/report.json",
        ];
        assert_eq!(seen.read("pins.txt"), passed.pins(), "{of}");
        assert_eq!(
            indented(&seen.read("quint-shards.json"), of),
            passed.manifest,
            "{of}"
        );
    }
    assert_eq!(seen.changed(), written, "{of}");
    let mut evidence = seen.evidence_files(&seen.after);
    let provenance = if seen.joined {
        let manifest = &seen.after["evidence/quint-shards.json"];
        let digest = manifest.strip_prefix("file ").expect("a file");
        evidence.insert("quint-shards.json".into(), digest.to_owned());
        passed.provenance.clone()
    } else if evidence.contains_key("pins.txt") {
        seen.read("pins.txt")
            .trim()
            .lines()
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    };
    let text = seen.read("receipt.json");
    let receipt = parsed(&text, of);
    assert_eq!(
        indented(&text, of),
        json::line_sorted(&Value::Object(receipt.clone())),
        "{of}"
    );
    let stated = Stated {
        reason: Some(&reason),
        completion: scenario.completion,
        cases: "{}".into(),
        executed: Vec::new(),
        provenance,
        revision: Some(scenario.revision.unwrap_or(head_commit())),
        evidence,
    };
    seen.receipt_holds(of, &receipt, &scenario.environment, &stated);
}

fn refuses(scenarios: Vec<Scenario>) {
    for scenario in scenarios
        .iter()
        .filter(|held| held.words.contains(&"judge"))
    {
        let scratch = laid(scenario);
        refused(
            &observed(&scratch, scenario, "judge"),
            scenario,
            &Passed::none(),
        );
    }
}

#[test]
fn judge_reports_each_identity_it_refuses() {
    refuses(identities());
}

#[test]
fn judge_reports_each_lane_file_and_record_it_refuses() {
    refuses(records());
}

#[test]
fn judge_reports_each_case_it_refuses() {
    refuses(cases());
}

#[test]
fn judge_reports_each_join_it_refuses() {
    refuses(joins());
}

#[test]
fn judge_reports_each_shard_it_refuses() {
    refuses(shards());
}

/// The refusal to write precedes every other write: the link, the receipt's name and the link's
/// target stay as they were.
#[test]
fn judge_refuses_a_report_at_a_link_and_writes_no_file() {
    let lay: super::scenarios::Lay = Box::new(|scratch| {
        super::evidence::Run::single(scratch).write();
        let report = scratch.join("evidence/report.json");
        std::os::unix::fs::symlink("elsewhere.json", report).expect("the link is made");
    });
    let reason = "--output '<scratch>/evidence/report.json' names an existing entry that is not a \
                  regular file";
    let scenario = super::scenarios::refused("a_report_at_a_link_is_not_written", 2, reason, lay);
    let scratch = laid(&scenario);
    let seen = observed(&scratch, &scenario, "judge");
    assert_eq!((seen.ended.code, seen.ended.out.as_str()), (Some(2), ""));
    assert_eq!(
        seen.ended.err,
        format!("judge-quint: {}\n", seen.filled(reason))
    );
    assert_eq!(seen.changed(), Vec::<&str>::new());
}
