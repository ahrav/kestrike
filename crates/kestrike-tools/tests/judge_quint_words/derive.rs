//! `derive` on each evidence of [`super::scenarios`] that the judgment refuses.

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;

use super::observed::{Observed, Passed, Stated, laid, observed, parsed, quoted, verdict};
use super::scenarios::{Scenario, cases, identities, joins, records, shards};

/// `refused` holds a start of `derive` on refused evidence to its scenario: exit 0, one object of
/// the receipt and the report with the judgment's code, verdict and reason on standard output,
/// an empty standard error and no entry changed.
pub(super) fn refused(seen: &Observed, scenario: &Scenario, passed: &Passed) {
    let of = scenario.name;
    let reason = seen.filled(scenario.derived.as_ref().unwrap_or(&scenario.reason));
    assert_eq!(
        (seen.ended.code, seen.ended.err.as_str()),
        (Some(0), ""),
        "{of}"
    );
    assert_eq!(seen.changed(), Vec::<&str>::new(), "{of}");
    let shards = match seen.joined {
        true => format!("\"shards\": {}, ", passed.manifest),
        false => String::new(),
    };
    let report = format!(
        "{{\"cases\": {{}}, \"code\": {}, \"credited\": false, \"reason\": {}, \
         {shards}\"verdict\": \"{}\"}}",
        scenario.code,
        quoted(&reason),
        verdict(scenario.code)
    );
    let line = seen.ended.out.strip_suffix('\n').expect("one line");
    let pair = parsed(line, of);
    let Some(Value::Object(receipt)) = pair.get("receipt") else {
        panic!("{of}: the document holds no receipt");
    };
    let printed = json::line_sorted(&Value::Object(receipt.clone()));
    assert_eq!(
        line,
        format!("{{\"receipt\": {printed}, \"report\": {report}}}"),
        "{of}"
    );
    let mut evidence = seen.evidence_files(&seen.before);
    let provenance = if seen.joined {
        evidence.insert("pins.txt".into(), hexdigest(passed.pins().as_bytes()));
        evidence.insert(
            "quint-shards.json".into(),
            hexdigest(passed.written().as_bytes()),
        );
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
    let stated = Stated {
        reason: Some(&reason),
        completion: scenario.completion,
        cases: "{}".into(),
        executed: Vec::new(),
        provenance,
        revision: scenario.revision,
        evidence,
    };
    seen.receipt_holds(of, receipt, &scenario.environment, &stated);
}

fn refuses(scenarios: Vec<Scenario>) {
    for scenario in scenarios
        .iter()
        .filter(|held| held.words.contains(&"derive"))
    {
        let scratch = laid(scenario);
        refused(
            &observed(&scratch, scenario, "derive"),
            scenario,
            &Passed::none(),
        );
    }
}

#[test]
fn derive_reports_each_identity_the_judgment_refuses() {
    refuses(identities());
}

#[test]
fn derive_reports_each_lane_file_and_record_the_judgment_refuses() {
    refuses(records());
}

#[test]
fn derive_reports_each_case_the_judgment_refuses() {
    refuses(cases());
}

#[test]
fn derive_reports_each_join_the_judgment_refuses() {
    refuses(joins());
}

#[test]
fn derive_reports_each_shard_the_judgment_refuses() {
    refuses(shards());
}
