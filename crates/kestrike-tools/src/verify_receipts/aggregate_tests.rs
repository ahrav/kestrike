//! Each case plants lane artifacts in a scratch directory and judges them with children that
//! answer from the planted receipts, under a clock the case sets. The two cases of the Quint
//! join's artifact, the case of the six states of its shard runs and the case of the lone
//! artifact, judge with children that run in the case's own process: they read an artifact
//! with `ingest`, and where the aggregate reaches a second judgment they judge with `recredit`.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::Duration;

use super::{AGGREGATE, Children, Verdict, aggregate};
use crate::json::{self, Object, Text, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::verify_receipts::checker::{Checker, Run};
use crate::verify_receipts::credit::{Refused, reply_rows};
use crate::verify_receipts::domains::{Domain, LaneKey};
use crate::verify_receipts::fault::Fault;
use crate::verify_receipts::ingest::{Reading, ingest};
use crate::verify_receipts::rejudge::{Expectation, LaneJudges, recredit};
use crate::verify_receipts::shapes::Expected;
use crate::verify_receipts::shared::Crash;
use crate::verify_receipts::starts::Limit;

/// Children that read `receipt.json` of an artifact as its document's receipt, and answer a
/// judgment with `refusals`. Each call advances the clock by `step`, and each reading of the
/// clock first advances it by the next of `pauses`. An artifact that holds a file `scan` is a
/// selected barrier lane's: a read that does not judge answers it as a scan. The children
/// answer so whatever the event selects, which the ordinary reader does not: under an
/// unselected barrier lane their scan is a faulty child's reply.
struct Planted {
    now: Duration,
    step: Duration,
    steps: Vec<Duration>,
    pauses: Vec<Duration>,
    refusals: &'static str,
    reads: Vec<(String, u32)>,
    readings: Vec<(String, Reading)>,
    judged: Vec<(String, u32)>,
}

impl Planted {
    fn new() -> Self {
        Self {
            now: Duration::ZERO,
            step: Duration::ZERO,
            steps: Vec::new(),
            pauses: Vec::new(),
            refusals: "[]",
            reads: Vec::new(),
            readings: Vec::new(),
            judged: Vec::new(),
        }
    }

    fn advance(&mut self) {
        let step = if self.steps.is_empty() {
            self.step
        } else {
            self.steps.remove(0)
        };
        self.now += step;
    }
}

fn name(path: &Path) -> String {
    path.file_name().unwrap().to_str().unwrap().to_owned()
}

impl Children for Planted {
    fn elapsed(&mut self) -> Duration {
        if !self.pauses.is_empty() {
            self.now += self.pauses.remove(0);
        }
        self.now
    }

    fn read(&mut self, evidence: &Path, reading: Reading, limit: Limit) -> Result<Value, Crash> {
        self.reads.push((name(evidence), limit.seconds()));
        self.readings.push((name(evidence), reading));
        self.advance();
        let planted = |file: &str| fs::read_to_string(evidence.join(file)).ok();
        if planted("scan").is_some() && !reading.judge {
            return Ok(json::parse(r#"{"scan": true}"#).unwrap());
        }
        if let Some(reason) = planted("crash") {
            return Err(Crash::new(Text::from(reason)));
        }
        Ok(
            json::parse(&match (planted("document"), planted("receipt.json")) {
                (Some(document), _) => document,
                (None, Some(receipt)) => format!(r#"{{"receipt": {receipt}, "refusals": null}}"#),
                (None, None) => r#"{"unread": true}"#.to_owned(),
            })
            .unwrap(),
        )
    }

    fn judge(&mut self, _: &Object, evidence: &Path, limit: Limit) -> Result<Value, Crash> {
        self.judged.push((name(evidence), limit.seconds()));
        self.advance();
        if self.refusals == "crash" {
            return Err(Crash::new(Text::from("judging ran past 300 s")));
        }
        Ok(json::parse(self.refusals).unwrap())
    }
}

fn receipt(job: &str, module: Option<&str>, executed: &[&str], executions: u64) -> String {
    let module = module.map_or_else(|| "null".to_owned(), |module| format!("{module:?}"));
    format!(
        r#"{{"job": "{job}", "module": {module}, "revision": "r1", "completion": "completed",
            "ci": {{"GITHUB_RUN_ID": "77", "GITHUB_RUN_ATTEMPT": "2", "GITHUB_JOB": "{job}"}},
            "executed": {executed:?}, "executions": {executions}}}"#
    )
}

/// A selected lane: its job, its module, its exact names and its exact count.
type Selected = (
    &'static str,
    Option<&'static str>,
    Option<&'static [&'static str]>,
    Option<u64>,
);

fn domains(lanes: &[Selected]) -> BTreeMap<LaneKey, Domain> {
    lanes
        .iter()
        .map(|(job, module, names, count)| {
            let domain = Domain {
                names: names.map(|names| names.iter().map(|name| Text::from(*name)).collect()),
                count: count.map(Into::into),
            };
            ((Text::from(*job), module.map(Text::from)), domain)
        })
        .collect()
}

fn plant(lanes: &Path, artifact: &str, files: &[(&str, &str)]) {
    fs::create_dir_all(lanes.join(artifact)).unwrap();
    for (file, text) in files {
        fs::write(lanes.join(artifact).join(file), text).unwrap();
    }
}

fn judged(
    lanes: &Path,
    domains: &BTreeMap<LaneKey, Domain>,
    children: &mut dyn Children,
) -> Result<Verdict, String> {
    let [revision, run, attempt] = ["r1", "77", "2"].map(|text| Value::String(text.into()));
    let expected = Expected {
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    let blocks = || Ok(Object::new());
    aggregate(lanes, "schedule", expected, domains, &blocks, children)
        .map_err(|fault| fault.to_string())
}

/// The reason of the lane `lane`, or `complete`.
fn reason(verdict: &Verdict, lane: &str) -> String {
    let entry = verdict
        .lanes
        .iter()
        .find(|entry| entry.lane == lane)
        .unwrap_or_else(|| panic!("no lane {lane}"));
    entry.reason.as_ref().map_or_else(
        || "complete".to_owned(),
        |reason| reason.to_str().unwrap().to_owned(),
    )
}

const NAMES: &[&str] = &["a::one", "a::two"];

#[test]
fn a_lane_is_complete_only_through_every_rule_in_order() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    let stale = receipt("search", None, NAMES, 2).replace("r1", "r0");
    let stopped = receipt("fuzz", None, &[], 9).replace("completed", "timeout");
    plant(
        lanes,
        "evidence-campaigns-77-2",
        &[("receipt.json", &receipt("campaigns", None, NAMES, 2))],
    );
    plant(lanes, "evidence-search-77-2", &[("receipt.json", &stale)]);
    plant(lanes, "evidence-fuzz-77-2", &[("receipt.json", &stopped)]);
    plant(
        lanes,
        "evidence-verus-77-2",
        &[("receipt.json", &receipt("verus", None, &[], 0))],
    );
    plant(
        lanes,
        "evidence-miri-77-2",
        &[(
            "receipt.json",
            &receipt("miri", None, &["a::one", "b::other"], 2),
        )],
    );
    plant(
        lanes,
        "evidence-sweep-77-2",
        &[("receipt.json", &receipt("sweep", None, NAMES, 5))],
    );
    plant(
        lanes,
        "evidence-loom-ring-77-2",
        &[("receipt.json", &receipt("loom", Some("ring"), NAMES, 2))],
    );
    plant(
        lanes,
        "evidence-loom-ring-again-77-2",
        &[("receipt.json", &receipt("loom", Some("ring"), NAMES, 2))],
    );
    plant(
        lanes,
        "evidence-kani-pr-77-2",
        &[("receipt.json", &receipt("kani", Some("pr"), NAMES, 2))],
    );
    plant(lanes, "evidence-tlc-77-2", &[]);
    plant(
        lanes,
        "evidence-tlc-other-77-2",
        &[("crash", "reading evidence-tlc-other-77-2 ran past 300 s")],
    );
    plant(lanes, "evidence-quint-77-2", &[]);
    plant(
        lanes,
        "evidence-qemu-77-2",
        &[(
            "receipt.json",
            &receipt("qemu", None, &["a::one", "a::two", "z::more"], 3),
        )],
    );
    fs::write(lanes.join("a-file"), "no artifact").unwrap();
    let domains = domains(&[
        ("campaigns", None, None, None),
        ("search", None, None, None),
        ("fuzz", None, None, None),
        ("verus", None, None, None),
        ("miri", None, Some(NAMES), None),
        ("sweep", None, Some(NAMES), Some(128)),
        ("loom", Some("ring"), Some(NAMES), None),
        ("tlc", Some("scheduled"), None, None),
        ("quint", None, Some(NAMES), None),
        ("qemu", None, Some(NAMES), None),
        ("workspace", None, None, None),
    ]);
    let mut children = Planted::new();
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    let reasons = [
        ("campaigns", "complete"),
        (
            "search",
            "the receipt records revision 'r0', not the expected 'r1'",
        ),
        ("fuzz", "completion timeout"),
        ("verus", "zero executions"),
        (
            "miri",
            "executed 2 names, missing ['a::two'], outside the domain ['b::other']",
        ),
        ("sweep", "5 executions, declared 128"),
        (
            "qemu",
            "executed 3 names, missing [], outside the domain ['z::more']",
        ),
        (
            "loom ring",
            "2 receipts: ['evidence-loom-ring-77-2', 'evidence-loom-ring-again-77-2']",
        ),
        (
            "kani pr",
            "a receipt for kani pr, which the schedule event does not select",
        ),
        (
            "tlc scheduled",
            "the lane's artifact evidence-tlc-other-77-2 is left unread: reading evidence-tlc-other-77-2 ran past 300 s",
        ),
        (
            "quint",
            "the lane ran, and its artifact evidence-quint-77-2 holds no receipt",
        ),
        (
            "workspace",
            "no receipt: the lane did not run (an unavailable runner, a skipped prerequisite or a missing artifact)",
        ),
    ];
    for (lane, wanted) in reasons {
        assert_eq!(reason(&verdict, lane), wanted, "{lane}");
    }
    assert!(!verdict.complete);
    // Credit judges again the lanes that pass the identity and completion rules, and no other.
    let judged: Vec<&str> = children
        .judged
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        judged,
        [
            "evidence-campaigns-77-2",
            "evidence-miri-77-2",
            "evidence-qemu-77-2",
            "evidence-sweep-77-2",
            "evidence-verus-77-2"
        ]
    );
    assert_eq!(children.reads.len(), 13);
}

#[test]
fn a_refusal_of_credit_or_of_the_artifacts_own_identity_leaves_the_lane_incomplete() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    let saved = receipt("campaigns", None, NAMES, 2);
    plant(
        lanes,
        "evidence-campaigns-77-2",
        &[("receipt.json", &saved)],
    );
    let domains = domains(&[("campaigns", None, None, None)]);
    let mut children = Planted::new();
    children.refusals = r#"[{"code": "unbound-input", "record": null, "reason": "x", "more": 1},
        {"code": "missing-result", "record": "R1", "reason": "y", "more": 0}]"#;
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "campaigns"),
        "credit refused: ['missing-result', 'unbound-input']"
    );
    let twice = r#"[{"code": "missing-result"}, {"code": "missing-result"}]"#;
    for refusals in [
        "crash",
        r#"{"code": "x"}"#,
        r#"[{"record": null}]"#,
        "null",
        twice,
    ] {
        let mut children = Planted::new();
        children.refusals = refusals;
        let verdict = judged(lanes, &domains, &mut children).unwrap();
        assert_eq!(
            reason(&verdict, "campaigns"),
            "credit refused: ['unbound-input']",
            "{refusals}"
        );
    }
    // An artifact named for another run than its receipt records is refused by itself.
    fs::rename(
        lanes.join("evidence-campaigns-77-2"),
        lanes.join("evidence-campaigns-78-2"),
    )
    .unwrap();
    let mut children = Planted::new();
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "campaigns"),
        "credit refused: ['identity']"
    );
    assert!(children.judged.is_empty());
    // The document's own refusals stand, and the lane is not judged again.
    let document = format!(
        r#"{{"receipt": {saved}, "refusals": [{{"code": "raw-failed", "record": null, "reason": "r"}}]}}"#
    );
    plant(lanes, "evidence-campaigns-78-2", &[("document", &document)]);
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "campaigns"),
        "credit refused: ['identity', 'raw-failed']"
    );
    assert!(children.judged.is_empty());
    // An empty list in that artifact gains `identity` ahead of the rule on an empty list: the
    // lane is refused by its identity alone and is not judged again.
    let document = format!(r#"{{"receipt": {saved}, "refusals": []}}"#);
    plant(lanes, "evidence-campaigns-78-2", &[("document", &document)]);
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "campaigns"),
        "credit refused: ['identity']"
    );
    assert!(children.judged.is_empty());
}

/// Judges the lanes of `artifacts`, each the job of a lane and the name of its one artifact,
/// each lane selected over `NAMES`. The children answer an artifact's read with a document
/// that holds a receipt of that job for run 77 and attempt 2, covering `NAMES`, and `refusals`
/// as its list, and refuse nothing where the aggregate starts a second judgment. A barrier
/// artifact, one of the job `barriers` or one whose name opens with `evidence-barriers-`,
/// holds a `scan` file as well, so its first read answers a scan and the read that judges
/// returns its document. The ordinary reader writes an empty list only in the barrier lane's
/// own receipt, so a receipt of another job with an empty list from that read is the test
/// children's alone. Returns the verdict and the children, which hold the judgments the
/// aggregate started.
fn judged_from_documents(artifacts: &[(&'static str, &str)], refusals: &str) -> (Verdict, Planted) {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    for (job, artifact) in artifacts {
        let document = format!(
            r#"{{"receipt": {}, "refusals": {refusals}}}"#,
            receipt(job, None, NAMES, 2)
        );
        plant(lanes, artifact, &[("document", &document)]);
        if *job == "barriers" || artifact.starts_with("evidence-barriers-") {
            plant(lanes, artifact, &[("scan", "")]);
        }
    }
    let selected: Vec<Selected> = artifacts
        .iter()
        .map(|(job, _)| (*job, None, Some(NAMES), None))
        .collect();
    let mut children = Planted::new();
    let verdict = judged(lanes, &domains(&selected), &mut children).unwrap();
    (verdict, children)
}

/// A lane other than the barrier lane is complete only behind a judgment. The read child
/// judges the barrier lane's scan alone, so its empty list is no judgment of a Quint receipt's
/// shard runs or of the cases of a lane that has no checker: each lane is refused under the
/// code of a judgment that returned no list, and no second judgment starts. A crashed second
/// judgment gives the same reason, so the case also holds that the aggregate asked for none.
/// The rule turns on the lane and not on what the event selects: with the barrier lane
/// selected beside the Quint lane, the barrier lane's empty list stands, since the helper's
/// `scan` file makes it the list of the read with `judge` set, and the Quint lane's is
/// refused. It turns on the receipt's lane and not on the artifact's name: with each artifact
/// named for the other lane, both hold a `scan` file and both lists come from a read with
/// `judge` set; the barrier lane's receipt in the artifact named for the Quint lane is
/// complete, and the Quint lane's receipt in the artifact named for the barrier lane is
/// refused.
#[test]
fn an_empty_list_of_the_read_child_leaves_a_lane_other_than_the_barrier_lane_incomplete() {
    for (job, artifact) in [
        ("quint", "evidence-quint-77-2"),
        ("campaigns", "evidence-campaigns-77-2"),
    ] {
        let (verdict, children) = judged_from_documents(&[(job, artifact)], "[]");
        assert_eq!(
            reason(&verdict, job),
            "credit refused: ['unbound-input']",
            "{job}"
        );
        assert!(!verdict.complete, "{job}");
        assert!(children.judged.is_empty(), "{job}");
    }
    let (verdict, children) = judged_from_documents(
        &[
            ("barriers", "evidence-barriers-77-2"),
            ("quint", "evidence-quint-77-2"),
        ],
        "[]",
    );
    assert_eq!(reason(&verdict, "barriers"), "complete");
    assert_eq!(
        reason(&verdict, "quint"),
        "credit refused: ['unbound-input']"
    );
    assert!(children.judged.is_empty());
    let (verdict, children) = judged_from_documents(
        &[
            ("barriers", "evidence-quint-77-2"),
            ("quint", "evidence-barriers-77-2"),
        ],
        "[]",
    );
    assert_eq!(reason(&verdict, "barriers"), "complete");
    assert_eq!(
        reason(&verdict, "quint"),
        "credit refused: ['unbound-input']"
    );
    assert!(children.judged.is_empty());
}

/// A null list marks a receipt that credit has yet to judge. The same Quint receipt in the
/// same artifact then reaches the lane's second judgment and is complete where that judgment
/// refuses nothing, so the refusal of the empty list rests on the list and on no other rule.
#[test]
fn a_null_list_of_the_read_child_starts_the_lanes_second_judgment() {
    let (verdict, children) = judged_from_documents(&[("quint", "evidence-quint-77-2")], "null");
    assert_eq!(reason(&verdict, "quint"), "complete");
    assert!(verdict.complete);
    assert_eq!(children.judged, [("evidence-quint-77-2".to_owned(), 300)]);
}

/// The helper plants a `scan` file in the barrier artifact, so its first read answers a scan
/// and the test children return its document to the read with `judge` set, the mark of the
/// read that judges a selected barrier lane's scan. An empty list of that read is the lane's
/// finished judgment: the lane is complete with no second judgment.
#[test]
fn an_empty_list_of_the_read_child_is_the_barrier_lanes_finished_judgment() {
    let (verdict, children) =
        judged_from_documents(&[("barriers", "evidence-barriers-77-2")], "[]");
    assert_eq!(reason(&verdict, "barriers"), "complete");
    assert!(verdict.complete);
    assert!(children.judged.is_empty());
}

/// An empty list in a read's document is a lane's judgment only from a read sent with `judge`
/// set. A barrier artifact with no `scan` file is read once, by the read that judges nothing,
/// so the empty list of its document is refused as any other lane's is: the selected barrier
/// lane is incomplete under the code of a judgment that returned no list, and no second
/// judgment starts.
#[test]
fn an_empty_list_of_a_read_that_judged_nothing_leaves_the_barrier_lane_incomplete() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    let document = format!(
        r#"{{"receipt": {}, "refusals": []}}"#,
        receipt("barriers", None, NAMES, 2)
    );
    plant(lanes, "evidence-barriers-77-2", &[("document", &document)]);
    let selected = domains(&[("barriers", None, Some(NAMES), None)]);
    let mut children = Planted::new();
    let verdict = judged(lanes, &selected, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "barriers"),
        "credit refused: ['unbound-input']"
    );
    assert!(!verdict.complete);
    assert!(children.judged.is_empty());
    let unjudged = Reading {
        selected: true,
        judge: false,
    };
    assert_eq!(
        children.readings,
        [("evidence-barriers-77-2".to_owned(), unjudged)]
    );
    // The mark is that of the receipt's own read. A second artifact answers a scan, and the
    // read with `judge` set returns from it a receipt of another selected lane: the barrier
    // lane's list is still that of a read with `judge` clear, and is refused as in the state
    // above.
    let other = format!(
        r#"{{"receipt": {}, "refusals": []}}"#,
        receipt("barriers", Some("ring"), NAMES, 2)
    );
    let files = [("scan", ""), ("document", other.as_str())];
    plant(lanes, "evidence-barriers-ring-77-2", &files);
    let selected = domains(&[
        ("barriers", None, Some(NAMES), None),
        ("barriers", Some("ring"), Some(NAMES), None),
    ]);
    let mut children = Planted::new();
    let verdict = judged(lanes, &selected, &mut children).unwrap();
    for lane in ["barriers", "barriers ring"] {
        assert_eq!(
            reason(&verdict, lane),
            "credit refused: ['unbound-input']",
            "{lane}"
        );
    }
    assert!(children.judged.is_empty());
    let readings: Vec<(&str, bool)> = children
        .readings
        .iter()
        .map(|(name, reading)| (name.as_str(), reading.judge))
        .collect();
    assert_eq!(
        readings,
        [
            ("evidence-barriers-77-2", false),
            ("evidence-barriers-ring-77-2", false),
            ("evidence-barriers-ring-77-2", true),
        ]
    );
}

/// The barrier lane is the job `barriers` with no module, and the rule compares the lane's
/// whole key. A receipt of that job with a module is another lane's, so its empty list is
/// refused from a read sent with `judge` set as well. Both lanes are selected and the artifact
/// holds a `scan` file: the first read answers a scan, the read that judges returns the
/// document, and no second judgment starts.
#[test]
fn an_empty_list_of_a_judging_read_leaves_a_barrier_job_with_a_module_incomplete() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    let document = format!(
        r#"{{"receipt": {}, "refusals": []}}"#,
        receipt("barriers", Some("ring"), NAMES, 2)
    );
    let files = [("scan", ""), ("document", document.as_str())];
    plant(lanes, "evidence-barriers-77-2", &files);
    let selected = domains(&[
        ("barriers", None, None, None),
        ("barriers", Some("ring"), Some(NAMES), None),
    ]);
    let mut children = Planted::new();
    let verdict = judged(lanes, &selected, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "barriers ring"),
        "credit refused: ['unbound-input']"
    );
    assert!(children.judged.is_empty());
    let readings: Vec<(bool, bool)> = children
        .readings
        .iter()
        .map(|(_, reading)| (reading.selected, reading.judge))
        .collect();
    assert_eq!(readings, [(true, false), (true, true)]);
}

/// A read sent with `judge` set returns the barrier lane's judgment, and a judgment that
/// refuses is no pass: a covering barrier receipt whose list holds a refusal leaves the lane
/// incomplete under that code. The artifact's own `identity` stands ahead of the rule on an
/// empty list for that read as for any other: an empty list in an artifact named for another
/// run reads `identity` alone. Neither starts a second judgment.
#[test]
fn a_refusal_of_a_judging_read_leaves_the_barrier_lane_incomplete() {
    let refused = r#"[{"code": "raw-failed", "record": null, "reason": "r"}]"#;
    let reading = |judge| Reading {
        selected: true,
        judge,
    };
    for (artifact, refusals, wanted) in [
        (
            "evidence-barriers-77-2",
            refused,
            "credit refused: ['raw-failed']",
        ),
        (
            "evidence-barriers-78-2",
            "[]",
            "credit refused: ['identity']",
        ),
    ] {
        let (verdict, children) = judged_from_documents(&[("barriers", artifact)], refusals);
        assert_eq!(reason(&verdict, "barriers"), wanted, "{artifact}");
        assert!(!verdict.complete, "{artifact}");
        assert!(children.judged.is_empty(), "{artifact}");
        assert_eq!(
            children.readings,
            [
                (artifact.to_owned(), reading(false)),
                (artifact.to_owned(), reading(true)),
            ],
            "{artifact}"
        );
    }
}

/// A barrier receipt that a read sent with `judge` set returns is held to the rules around
/// its list as any other receipt is. With an empty list, a receipt of another revision than
/// the expected one and a receipt whose completion is not `completed` each read that rule's
/// reason, ahead of the list, and a receipt that leaves the lane's domain uncovered reads the
/// domain's reason, behind it; none starts a second judgment. Null refusals of that read are
/// no list: the lane's second judgment starts, and the lane is complete where that judgment
/// refuses nothing.
#[test]
fn the_receipt_of_a_judging_read_is_held_to_the_rules_around_its_list() {
    const WIDER: &[&str] = &["a::one", "a::three", "a::two"];
    let name = "evidence-barriers-77-2";
    let scanned = |saved: &str, refusals: &str, names: &'static [&'static str]| {
        let scratch = Scratch::new("aggregate");
        let lanes = &scratch.0;
        let document = format!(r#"{{"receipt": {saved}, "refusals": {refusals}}}"#);
        plant(lanes, name, &[("scan", ""), ("document", &document)]);
        let selected = domains(&[("barriers", None, Some(names), None)]);
        let mut children = Planted::new();
        let verdict = judged(lanes, &selected, &mut children).unwrap();
        let marks: Vec<bool> = children
            .readings
            .iter()
            .map(|(_, reading)| reading.judge)
            .collect();
        assert_eq!(marks, [false, true]);
        (verdict, children.judged)
    };
    let saved = receipt("barriers", None, NAMES, 2);
    for (saved, names, wanted) in [
        (
            saved.replace("r1", "r0"),
            NAMES,
            "the receipt records revision 'r0', not the expected 'r1'",
        ),
        (
            saved.replace("completed", "timeout"),
            NAMES,
            "completion timeout",
        ),
        (
            saved.clone(),
            WIDER,
            "executed 2 names, missing ['a::three'], outside the domain []",
        ),
    ] {
        let (verdict, judgments) = scanned(&saved, "[]", names);
        assert_eq!(reason(&verdict, "barriers"), wanted);
        assert!(!verdict.complete, "{wanted}");
        assert!(judgments.is_empty(), "{wanted}");
    }
    let (verdict, judgments) = scanned(&saved, "null", NAMES);
    assert_eq!(reason(&verdict, "barriers"), "complete");
    assert_eq!(judgments, [(name.to_owned(), 300)]);
}

#[test]
fn a_receipt_of_another_attempt_is_listed_and_left_out() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    let earlier = receipt("campaigns", None, NAMES, 2).replace(
        r#""GITHUB_RUN_ATTEMPT": "2""#,
        r#""GITHUB_RUN_ATTEMPT": "1""#,
    );
    plant(
        lanes,
        "evidence-campaigns-77-1",
        &[("receipt.json", &earlier)],
    );
    let domains = domains(&[("campaigns", None, None, None)]);
    let mut children = Planted::new();
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    assert_eq!(
        verdict.other,
        [("evidence-campaigns-77-1".into(), "1".into())]
    );
    assert!(reason(&verdict, "campaigns").starts_with("no receipt: "));
    plant(
        lanes,
        "evidence-campaigns-77-2",
        &[("receipt.json", &receipt("campaigns", None, NAMES, 2))],
    );
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    assert_eq!(reason(&verdict, "campaigns"), "complete");
    assert!(verdict.complete);
    let report = verdict.report("schedule").unwrap();
    let lines: Vec<&str> = report
        .lines
        .iter()
        .map(|line| line.to_str().unwrap())
        .collect();
    assert_eq!(lines[0], "### Rust gate evidence: complete (schedule)");
    assert_eq!(
        lines[1],
        "- campaigns: 2 executions over 2 names, `evidence-campaigns-77-2`"
    );
    assert_eq!(
        lines[2],
        "- barriers: pending, no coverage credit, native AArch64 Linux runner is not provisioned"
    );
    assert_eq!(
        lines[6],
        "- `evidence-campaigns-77-1`: attempt 1, kept and not read"
    );
    assert!(report.refusals.is_empty());
    assert_eq!(
        json::line(report.extra.get("other_attempts").unwrap()),
        r#"[{"lane": "evidence-campaigns-77-1", "attempt": "1"}]"#
    );
}

#[test]
fn the_reads_and_the_judgments_share_the_aggregates_time() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    for job in ["campaigns", "fuzz", "search", "verus"] {
        let artifact = format!("evidence-{job}-77-2");
        plant(
            lanes,
            &artifact,
            &[("receipt.json", &receipt(job, None, NAMES, 2))],
        );
    }
    let domains = domains(&[
        ("campaigns", None, None, None),
        ("fuzz", None, None, None),
        ("search", None, None, None),
        ("verus", None, None, None),
    ]);
    // Two 199.5 s reads leave 201 s for the third read. Three leave 1.5 s for the fourth, whose
    // child limit rounds up to 2 s and whose reason rounds the 1.5 s share half to even. No
    // time is left for a judgment.
    let mut children = Planted::new();
    children.now = Duration::from_secs(1000);
    children.step = Duration::from_millis(199_500);
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    let limits: Vec<u32> = children.reads.iter().map(|(_, seconds)| *seconds).collect();
    assert_eq!(limits, [300, 300, 201, 2]);
    assert!(children.judged.is_empty());
    for lane in ["campaigns", "fuzz", "search"] {
        assert_eq!(
            reason(&verdict, lane),
            "credit refused: ['unbound-input']",
            "{lane}"
        );
    }
    assert_eq!(
        reason(&verdict, "verus"),
        "the lane's artifact evidence-verus-77-2 is left unread: reading evidence-verus-77-2 ran past 2 s"
    );
    // Two 199.75 s reads leave 200.5 s for the third. The timeout reason rounds the 200.5 s
    // share to 200 s, and the timeout check uses the full 200.5 s.
    for (third, reason_of_search) in [
        (
            200_750,
            "the lane's artifact evidence-search-77-2 is left unread: reading evidence-search-77-2 ran past 200 s",
        ),
        (200_250, "credit refused: ['unbound-input']"),
    ] {
        let mut children = Planted::new();
        children.step = Duration::from_millis(199_750);
        children.steps = vec![
            Duration::from_millis(199_750),
            Duration::from_millis(199_750),
            Duration::from_millis(third),
        ];
        let verdict = judged(lanes, &domains, &mut children).unwrap();
        assert_eq!(reason(&verdict, "search"), reason_of_search, "{third}");
    }
    // With 300 s for each read, the third artifact is reached with no time left and is left
    // unread by name, and the lanes read before it are refused for the judgment's time.
    let mut children = Planted::new();
    children.step = Duration::from_secs(300);
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    assert_eq!(children.reads.len(), 2);
    assert_eq!(
        reason(&verdict, "search"),
        "the lane's artifact evidence-search-77-2 is left unread: the aggregate's 600 s ran out before the artifact was read"
    );
    assert_eq!(
        reason(&verdict, "campaigns"),
        "credit refused: ['unbound-input']"
    );
    assert_eq!(AGGREGATE, Duration::from_secs(600));
}

/// The aggregate pauses for 400 s between two readings of its clock ahead of a child that then
/// runs for 250 s and ends 50 s past the aggregate's 600 s. The child's share starts at the
/// reading that set its limit, so a read that ends there leaves its artifact unread and a
/// judgment that ends there refuses the lane's credit.
#[test]
fn a_pause_ahead_of_a_child_counts_against_the_childs_share() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    plant(
        lanes,
        "evidence-campaigns-77-2",
        &[("receipt.json", &receipt("campaigns", None, NAMES, 2))],
    );
    let domains = domains(&[("campaigns", None, None, None)]);
    let (still, pause) = (Duration::ZERO, Duration::from_secs(400));
    let mut children = Planted::new();
    children.step = Duration::from_secs(250);
    children.pauses = vec![still, still, pause];
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    assert_eq!(
        children.reads,
        [("evidence-campaigns-77-2".to_owned(), 300)]
    );
    assert_eq!(
        reason(&verdict, "campaigns"),
        "the lane's artifact evidence-campaigns-77-2 is left unread: reading evidence-campaigns-77-2 ran past 300 s"
    );
    let mut children = Planted::new();
    children.steps = vec![still, Duration::from_secs(250)];
    children.pauses = vec![still, still, still, still, pause];
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    assert_eq!(
        children.judged,
        [("evidence-campaigns-77-2".to_owned(), 300)]
    );
    assert_eq!(
        reason(&verdict, "campaigns"),
        "credit refused: ['unbound-input']"
    );
}

#[test]
fn an_advisory_lane_and_a_pending_job_leave_the_aggregate_complete() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    plant(
        lanes,
        "evidence-campaigns-77-2",
        &[("receipt.json", &receipt("campaigns", None, NAMES, 2))],
    );
    plant(
        lanes,
        "evidence-asan-77-2",
        &[("receipt.json", &receipt("asan", None, NAMES, 0))],
    );
    let selected = domains(&[("campaigns", None, None, None), ("asan", None, None, None)]);
    let mut children = Planted::new();
    let verdict = judged(lanes, &selected, &mut children).unwrap();
    assert!(verdict.complete);
    assert_eq!(reason(&verdict, "asan"), "zero executions");
    let pending: Vec<&str> = verdict
        .lanes
        .iter()
        .filter(|entry| entry.pending)
        .map(|entry| entry.lane.to_str().unwrap())
        .collect();
    assert_eq!(
        pending,
        [
            "barriers",
            "isa-aarch64",
            "tag-compare-x86-64",
            "tag-compare-aarch64"
        ]
    );
    let report = verdict.report("schedule").unwrap();
    assert!(report.refusals.is_empty());
    let asan = verdict
        .lanes
        .iter()
        .find(|entry| entry.lane == "asan")
        .unwrap();
    assert_eq!(
        json::line(&asan.document()),
        r#"{"lane": "asan", "complete": false, "reason": "zero executions", "executions": 0, "executed": 2, "artifact": "evidence-asan-77-2", "advisory": true}"#
    );
    // An advisory job's receipt that the event does not select is no advisory lane, and a
    // pending job's receipt takes the place of its pending entry.
    plant(
        lanes,
        "evidence-barriers-77-2",
        &[("receipt.json", &receipt("barriers", None, NAMES, 2))],
    );
    let unselected = domains(&[("campaigns", None, None, None)]);
    let verdict = judged(lanes, &unselected, &mut children).unwrap();
    assert!(!verdict.complete);
    assert!(verdict.lanes.iter().all(|entry| !entry.advisory));
    assert_eq!(
        verdict.lanes.iter().filter(|entry| entry.pending).count(),
        3
    );
    let report = verdict.report("push").unwrap();
    let records: Vec<String> = report
        .refusals
        .iter()
        .map(|refusal| json::line(&refusal.record))
        .collect();
    assert_eq!(records, [r#""asan""#, r#""barriers""#]);
    assert!(
        report
            .refusals
            .iter()
            .all(|refusal| refusal.code == "incomplete")
    );
}

#[test]
fn a_linked_collection_is_a_fault_and_an_unshaped_document_is_its_artifacts_refusal() {
    let scratch = Scratch::new("aggregate");
    let lanes = scratch.0.join("lanes");
    let domains = domains(&[("campaigns", None, None, None)]);
    let mut children = Planted::new();
    // A collection that does not stand holds no artifact.
    let verdict = judged(&lanes, &domains, &mut children).unwrap();
    assert!(reason(&verdict, "campaigns").starts_with("no receipt: "));
    fs::create_dir(scratch.0.join("elsewhere")).unwrap();
    symlink(scratch.0.join("elsewhere"), &lanes).unwrap();
    let fault = judged(&lanes, &domains, &mut children).unwrap_err();
    assert!(
        fault.starts_with("Crash: the lane collection ") && fault.ends_with(" is a symbolic link"),
        "{fault}"
    );
    fs::remove_file(&lanes).unwrap();
    for (document, refused) in [
        (
            "[]",
            "reading evidence-campaigns-77-2 returned no artifact document",
        ),
        (
            r#"{"receipt": {"job": "campaigns"}}"#,
            "reading evidence-campaigns-77-2 returned no artifact document",
        ),
        (
            r#"{"receipt": {"job": "campaigns", "ci": []}, "refusals": null}"#,
            "reading evidence-campaigns-77-2 returned a receipt of no shape: the receipt's ci is list, not dict",
        ),
        (
            r#"{"refused": "the tree holds a link"}"#,
            "the tree holds a link",
        ),
    ] {
        plant(&lanes, "evidence-campaigns-77-2", &[("document", document)]);
        let verdict = judged(&lanes, &domains, &mut children).unwrap();
        let wanted =
            format!("the lane's artifact evidence-campaigns-77-2 is left unread: {refused}");
        assert_eq!(reason(&verdict, "campaigns"), wanted);
    }
}

#[test]
fn an_expected_identity_that_is_empty_is_a_fault() {
    let scratch = Scratch::new("aggregate");
    let [revision, run, attempt] = ["r1", "", "2"].map(|text| Value::String(text.into()));
    let expected = Expected {
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    let blocks = || Ok(Object::new());
    let fault = aggregate(
        &scratch.0,
        "push",
        expected,
        &BTreeMap::new(),
        &blocks,
        &mut Planted::new(),
    )
    .unwrap_err()
    .to_string();
    assert_eq!(
        fault,
        "ValueError: the aggregate needs a nonempty expected revision, run and attempt: {'revision': 'r1', 'run': '', 'attempt': '2'}"
    );
}

#[test]
fn an_entry_whose_status_cannot_be_read_is_a_fault() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("aggregate");
    let lanes = scratch.0.join("lanes");
    let domains = domains(&[("campaigns", None, None, None)]);
    plant(&lanes, "evidence-campaigns-77-2", &[("receipt.json", "{}")]);
    let mode = |bits: u32| fs::set_permissions(&lanes, fs::Permissions::from_mode(bits)).unwrap();
    mode(0o500);
    assert!(judged(&lanes, &domains, &mut Planted::new()).is_ok());
    mode(0o400);
    let denied = fs::metadata(lanes.join("evidence-campaigns-77-2")).is_err();
    let judgment = judged(&lanes, &domains, &mut Planted::new());
    mode(0o700);
    if denied {
        let fault = judgment.unwrap_err();
        assert!(
            fault.starts_with("PermissionError: [Errno 13] Permission denied: ")
                && fault.contains("evidence-campaigns-77-2"),
            "{fault}"
        );
    }
}

fn pending(verdict: &Verdict) -> Vec<&str> {
    verdict
        .lanes
        .iter()
        .filter(|entry| entry.pending)
        .map(|entry| entry.lane.to_str().unwrap())
        .collect()
}

#[test]
fn an_unselected_barrier_artifact_left_unread_is_the_lane_barriers_in_place_of_its_pending_entry() {
    let neither = r#"{"refused": "the barrier lane's artifact holds no report.json and no receipt.json", "barrier": true}"#;
    let unselected = domains(&[("campaigns", None, None, None)]);
    let complete = receipt("campaigns", None, NAMES, 2);
    // The mark and the name each make a refused artifact the barrier lane's; the first such
    // artifact in the order of the reads gives the lane its reason.
    for (artifacts, wanted) in [
        (
            &[("evidence-barriers-77-2", "document", neither)][..],
            "evidence-barriers-77-2: the barrier lane's artifact holds no report.json and no receipt.json",
        ),
        (
            &[(
                "evidence-other-77-2",
                "document",
                r#"{"refused": "the receipt's executions is bool, not int", "barrier": true}"#,
            )],
            "evidence-other-77-2: the receipt's executions is bool, not int",
        ),
        (
            &[(
                "evidence-barriers-77-2",
                "crash",
                "reading evidence-barriers-77-2 ran past 300 s",
            )],
            "evidence-barriers-77-2: reading evidence-barriers-77-2 ran past 300 s",
        ),
        (
            &[
                ("evidence-barriers-77-2", "document", neither),
                (
                    "evidence-a-77-2",
                    "document",
                    r#"{"refused": "first", "barrier": true}"#,
                ),
            ],
            "evidence-a-77-2: first",
        ),
    ] {
        let scratch = Scratch::new("aggregate");
        let lanes = &scratch.0;
        plant(
            lanes,
            "evidence-campaigns-77-2",
            &[("receipt.json", &complete)],
        );
        for (artifact, file, text) in artifacts {
            plant(lanes, artifact, &[(file, text)]);
        }
        let verdict = judged(lanes, &unselected, &mut Planted::new()).unwrap();
        assert_eq!(
            reason(&verdict, "barriers"),
            format!(
                "an artifact for barriers, which the schedule event does not select, is left unread: {wanted}"
            )
        );
        assert!(!verdict.complete, "{wanted}");
        assert_eq!(
            pending(&verdict),
            ["isa-aarch64", "tag-compare-x86-64", "tag-compare-aarch64"]
        );
        let barriers: Vec<_> = verdict
            .lanes
            .iter()
            .filter(|entry| entry.lane == "barriers")
            .collect();
        assert_eq!(barriers.len(), 1);
        assert!(barriers[0].held.is_none() && !barriers[0].advisory);
        let report = verdict.report("schedule").unwrap();
        let records: Vec<String> = report
            .refusals
            .iter()
            .map(|refusal| json::line(&refusal.record))
            .collect();
        assert_eq!(records, [r#""barriers""#]);
        // Under an event that selects the lane the artifact is the lane's own unread one, and
        // the pending entry stands beside the lane's.
        let selected = domains(&[
            ("campaigns", None, None, None),
            ("barriers", None, None, None),
        ]);
        let verdict = judged(lanes, &selected, &mut Planted::new()).unwrap();
        let own = reason(&verdict, "barriers");
        if artifacts
            .iter()
            .any(|(artifact, _, _)| artifact.starts_with("evidence-barriers-"))
        {
            assert!(
                own.starts_with("the lane's artifact evidence-barriers-77-2 is left unread: "),
                "{own}"
            );
        } else {
            assert!(own.starts_with("no receipt: "), "{own}");
        }
        assert_eq!(pending(&verdict).len(), 4);
    }
    // A refused artifact under no mark and another name is no lane's: the barrier lane stays
    // pending and the aggregate complete.
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    plant(
        lanes,
        "evidence-campaigns-77-2",
        &[("receipt.json", &complete)],
    );
    for document in [
        r#"{"refused": "the tree holds a link"}"#,
        r#"{"refused": "the receipt names no job", "barrier": false}"#,
    ] {
        plant(lanes, "evidence-other-77-2", &[("document", document)]);
        let verdict = judged(lanes, &unselected, &mut Planted::new()).unwrap();
        assert!(verdict.complete, "{document}");
        assert_eq!(pending(&verdict).len(), 4, "{document}");
        let judged: Vec<&str> = verdict
            .lanes
            .iter()
            .filter(|entry| !entry.pending)
            .map(|entry| entry.lane.to_str().unwrap())
            .collect();
        assert_eq!(judged, ["campaigns"], "{document}");
    }
    // A barrier receipt decides the lane ahead of an unread barrier artifact.
    plant(lanes, "evidence-barriers-b-77-2", &[("document", neither)]);
    plant(
        lanes,
        "evidence-barriers-77-2",
        &[("receipt.json", &receipt("barriers", None, NAMES, 2))],
    );
    let verdict = judged(lanes, &unselected, &mut Planted::new()).unwrap();
    assert_eq!(
        reason(&verdict, "barriers"),
        "a receipt for barriers, which the schedule event does not select"
    );
    assert_eq!(pending(&verdict).len(), 3);
}

/// Under an unselected barrier lane each lane's reason names a refusal of its own. The scan reply
/// is the barrier lane's, though its artifact's name opens with the prefix of `campaigns` and
/// stands ahead of that lane's own refused artifact: a match on the prefix alone gives `campaigns`
/// the scan's refusal and names it under two lanes.
#[test]
fn a_scan_under_an_unselected_barrier_lane_is_no_selected_lane_s_artifact_whatever_its_name() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    plant(lanes, "evidence-campaigns-a-77-2", &[("scan", "")]);
    let own = r#"{"refused": "the receipt names no job"}"#;
    plant(lanes, "evidence-campaigns-b-77-2", &[("document", own)]);
    let unselected = domains(&[("campaigns", None, None, None)]);
    let verdict = judged(lanes, &unselected, &mut Planted::new()).unwrap();
    assert_eq!(
        reason(&verdict, "barriers"),
        "an artifact for barriers, which the schedule event does not select, is left unread: evidence-campaigns-a-77-2: reading evidence-campaigns-a-77-2 returned no artifact document"
    );
    assert_eq!(
        reason(&verdict, "campaigns"),
        "the lane's artifact evidence-campaigns-b-77-2 is left unread: the receipt names no job"
    );
    assert!(!verdict.complete);
    assert_eq!(
        pending(&verdict),
        ["isa-aarch64", "tag-compare-x86-64", "tag-compare-aarch64"]
    );
}

/// A selected lane whose one refused artifact by name is the barrier lane's may have run: the
/// artifact holds a scan, or a malformed receipt that names `barriers`. Its reason says that no
/// receipt is attributable to it, and the barrier lane's entry keeps the refusal. The lane that
/// has no artifact at all still reads as one that did not run.
#[test]
fn a_lane_whose_one_artifact_is_the_barrier_lane_s_does_not_read_as_one_that_did_not_run() {
    let malformed = r#"{"refused": "the receipt's executions is bool, not int", "barrier": true}"#;
    let unanswered = "reading evidence-campaigns-77-2 returned no artifact document";
    for (file, refusal) in [
        (("scan", ""), unanswered),
        (
            ("document", malformed),
            "the receipt's executions is bool, not int",
        ),
    ] {
        let scratch = Scratch::new("aggregate");
        let lanes = &scratch.0;
        let unselected = domains(&[("campaigns", None, None, None)]);
        fs::create_dir_all(lanes).unwrap();
        let verdict = judged(lanes, &unselected, &mut Planted::new()).unwrap();
        let absent = reason(&verdict, "campaigns");
        assert!(absent.starts_with("no receipt: the lane did not run ("));
        plant(lanes, "evidence-campaigns-77-2", &[file]);
        let verdict = judged(lanes, &unselected, &mut Planted::new()).unwrap();
        assert_eq!(
            reason(&verdict, "campaigns"),
            "no receipt attributable to this lane: a refused artifact under its name is given to barriers"
        );
        let barred = format!(
            "an artifact for barriers, which the schedule event does not select, is left unread: evidence-campaigns-77-2: {refusal}"
        );
        assert_eq!(reason(&verdict, "barriers"), barred);
        assert!(!verdict.complete, "{refusal}");
    }
}

#[test]
fn an_unselected_barrier_artifact_reached_with_no_time_left_is_the_lane_barriers() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    for artifact in ["evidence-a-77-2", "evidence-b-77-2"] {
        plant(lanes, artifact, &[]);
    }
    plant(lanes, "evidence-barriers-77-2", &[]);
    let unselected = domains(&[("campaigns", None, None, None)]);
    let mut children = Planted::new();
    children.step = Duration::from_secs(300);
    let verdict = judged(lanes, &unselected, &mut children).unwrap();
    assert_eq!(children.reads.len(), 2);
    assert_eq!(
        reason(&verdict, "barriers"),
        "an artifact for barriers, which the schedule event does not select, is left unread: evidence-barriers-77-2: the aggregate's 600 s ran out before the artifact was read"
    );
    assert!(!pending(&verdict).contains(&"barriers"));
}

#[test]
fn a_selected_barrier_scan_is_read_once_more_with_the_judgment_behind_every_other_artifact() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    let earlier = |job: &str| {
        receipt(job, None, NAMES, 2).replace(
            r#""GITHUB_RUN_ATTEMPT": "2""#,
            r#""GITHUB_RUN_ATTEMPT": "1""#,
        )
    };
    let scanned = receipt("barriers", None, NAMES, 2);
    plant(
        lanes,
        "evidence-barriers-77-1",
        &[("scan", ""), ("receipt.json", &earlier("barriers"))],
    );
    plant(
        lanes,
        "evidence-barriers-77-2",
        &[("scan", ""), ("receipt.json", &scanned)],
    );
    plant(
        lanes,
        "evidence-campaigns-77-2",
        &[("receipt.json", &receipt("campaigns", None, NAMES, 2))],
    );
    plant(lanes, "evidence-other-77-2", &[("receipt.json", &scanned)]);
    plant(
        lanes,
        "evidence-zeta-77-1",
        &[("receipt.json", &earlier("search"))],
    );
    let selected = domains(&[
        ("barriers", None, None, None),
        ("campaigns", None, None, None),
    ]);
    let mut children = Planted::new();
    let verdict = judged(lanes, &selected, &mut children).unwrap();
    let readings: Vec<(&str, bool)> = children
        .readings
        .iter()
        .map(|(name, reading)| {
            assert!(reading.selected, "{name}");
            (name.as_str(), reading.judge)
        })
        .collect();
    assert_eq!(
        readings,
        [
            ("evidence-barriers-77-1", false),
            ("evidence-barriers-77-2", false),
            ("evidence-campaigns-77-2", false),
            ("evidence-other-77-2", false),
            ("evidence-zeta-77-1", false),
            ("evidence-barriers-77-1", true),
            ("evidence-barriers-77-2", true),
        ]
    );
    // The lane's receipts stand in the order of the reads that gave them, and the receipts of
    // another attempt in the order of their artifacts' names.
    assert_eq!(
        reason(&verdict, "barriers"),
        "2 receipts: ['evidence-other-77-2', 'evidence-barriers-77-2']"
    );
    assert_eq!(
        verdict.other,
        [
            ("evidence-barriers-77-1".into(), "1".into()),
            ("evidence-zeta-77-1".into(), "1".into())
        ]
    );
    // Under an event that leaves the lane out every artifact is read once, as unselected.
    let unselected = domains(&[("campaigns", None, None, None)]);
    let mut children = Planted::new();
    fs::remove_file(lanes.join("evidence-barriers-77-1/scan")).unwrap();
    fs::remove_file(lanes.join("evidence-barriers-77-2/scan")).unwrap();
    judged(lanes, &unselected, &mut children).unwrap();
    assert_eq!(children.readings.len(), 5);
    assert!(
        children
            .readings
            .iter()
            .all(|(_, reading)| !reading.selected && !reading.judge)
    );
}

/// A scan reply earns the read asked to judge only where the event selects the barrier lane.
/// The reader answers no scan under an unselected lane, so the scan that the test children
/// answer here is a faulty child's: the artifact is refused as no artifact document after its
/// one read, and the reply makes it the barrier lane's, though its name does not open with
/// `evidence-barriers-`. With 200 s a child, a second read of it would take the time of the
/// selected lane's judgment: that judgment runs, and the lane is complete.
#[test]
fn a_scan_reply_under_an_unselected_barrier_lane_earns_no_judging_read() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    plant(
        lanes,
        "evidence-campaigns-77-2",
        &[("receipt.json", &receipt("campaigns", None, NAMES, 2))],
    );
    plant(lanes, "evidence-other-77-2", &[("scan", "")]);
    let unselected = domains(&[("campaigns", None, Some(NAMES), None)]);
    let mut children = Planted::new();
    children.step = Duration::from_secs(200);
    let verdict = judged(lanes, &unselected, &mut children).unwrap();
    let classified = Reading {
        selected: false,
        judge: false,
    };
    assert_eq!(
        children.readings,
        [
            ("evidence-campaigns-77-2".to_owned(), classified),
            ("evidence-other-77-2".to_owned(), classified),
        ]
    );
    assert_eq!(
        children.judged,
        [("evidence-campaigns-77-2".to_owned(), 200)]
    );
    assert_eq!(reason(&verdict, "campaigns"), "complete");
    assert_eq!(
        reason(&verdict, "barriers"),
        "an artifact for barriers, which the schedule event does not select, is left unread: evidence-other-77-2: reading evidence-other-77-2 returned no artifact document"
    );
    assert!(!verdict.complete);
}

#[test]
fn a_second_read_shares_the_aggregates_time_and_a_scan_it_answers_is_no_document() {
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    let selected = domains(&[("barriers", None, None, None)]);
    // A child that answers every read as a scan is read twice and refused.
    plant(
        lanes,
        "evidence-barriers-77-2",
        &[("document", r#"{"scan": true}"#)],
    );
    let mut children = Planted::new();
    let verdict = judged(lanes, &selected, &mut children).unwrap();
    assert_eq!(children.reads.len(), 2);
    assert_eq!(
        reason(&verdict, "barriers"),
        "the lane's artifact evidence-barriers-77-2 is left unread: reading evidence-barriers-77-2 returned no artifact document"
    );
    // The second read takes the time the first reads left, and none where they left none.
    fs::remove_file(lanes.join("evidence-barriers-77-2/document")).unwrap();
    plant(
        lanes,
        "evidence-barriers-77-2",
        &[
            ("scan", ""),
            ("receipt.json", &receipt("barriers", None, NAMES, 2)),
        ],
    );
    plant(lanes, "evidence-campaigns-77-2", &[]);
    let mut children = Planted::new();
    children.step = Duration::from_secs(250);
    let verdict = judged(lanes, &selected, &mut children).unwrap();
    assert_eq!(
        children.reads,
        [
            ("evidence-barriers-77-2".to_owned(), 300),
            ("evidence-campaigns-77-2".to_owned(), 300),
            ("evidence-barriers-77-2".to_owned(), 100)
        ]
    );
    assert_eq!(
        reason(&verdict, "barriers"),
        "the lane's artifact evidence-barriers-77-2 is left unread: reading evidence-barriers-77-2 ran past 100 s"
    );
    let mut children = Planted::new();
    children.step = Duration::from_secs(300);
    let verdict = judged(lanes, &selected, &mut children).unwrap();
    assert_eq!(children.reads.len(), 2);
    assert_eq!(
        reason(&verdict, "barriers"),
        "the lane's artifact evidence-barriers-77-2 is left unread: the aggregate's 600 s ran out before the artifact was read"
    );
}

/// A read's reply is a scan only where its `scan` member is true, and tells of an artifact
/// with no receipt only where its `unread` member is true. A `scan` member of false, of null,
/// of 1 or of the text `true` makes the reply no artifact document whatever else it holds,
/// ahead of the reply's `refused` member and of its receipt. An `unread` member of each of
/// those values does so ahead of the receipt, in a reply that holds neither member that
/// decides ahead of it. Each artifact is refused after its one read, and no read is asked to
/// judge. A `refused` member decides ahead of an `unread` member that is not true: the
/// artifact is refused for the reply's own reason. A `scan` member of true earns the one read
/// asked to judge, and that read's covering receipt with an empty list completes the selected
/// barrier lane.
#[test]
fn a_scan_or_unread_member_other_than_true_is_no_artifact_document() {
    let selected = domains(&[("barriers", None, Some(NAMES), None)]);
    let saved = receipt("barriers", None, NAMES, 2);
    let name = "evidence-barriers-77-2".to_owned();
    let classified = Reading {
        selected: true,
        judge: false,
    };
    let judging = Reading {
        selected: true,
        judge: true,
    };
    let unshaped = "reading evidence-barriers-77-2 returned no artifact document";
    for (reply, refusal) in [
        (r#""scan": false, "refused": "another reason""#, unshaped),
        (r#""scan": null, "refused": "another reason""#, unshaped),
        (r#""scan": 1, "refused": "another reason""#, unshaped),
        (r#""scan": "true", "refused": "another reason""#, unshaped),
        (r#""unread": false"#, unshaped),
        (r#""unread": null"#, unshaped),
        (r#""unread": 1"#, unshaped),
        (r#""unread": "true""#, unshaped),
        (
            r#""unread": false, "refused": "another reason""#,
            "another reason",
        ),
    ] {
        let scratch = Scratch::new("aggregate");
        let lanes = &scratch.0;
        let document = format!(r#"{{{reply}, "receipt": {saved}, "refusals": []}}"#);
        plant(lanes, &name, &[("document", &document)]);
        let mut children = Planted::new();
        let verdict = judged(lanes, &selected, &mut children).unwrap();
        assert_eq!(children.readings, [(name.clone(), classified)], "{reply}");
        assert_eq!(
            reason(&verdict, "barriers"),
            format!("the lane's artifact evidence-barriers-77-2 is left unread: {refusal}"),
            "{reply}"
        );
        assert!(children.judged.is_empty(), "{reply}");
    }
    let scratch = Scratch::new("aggregate");
    let lanes = &scratch.0;
    let document = format!(r#"{{"receipt": {saved}, "refusals": []}}"#);
    plant(lanes, &name, &[("scan", ""), ("document", &document)]);
    let mut children = Planted::new();
    let verdict = judged(lanes, &selected, &mut children).unwrap();
    assert_eq!(
        children.readings,
        [(name.clone(), classified), (name, judging)]
    );
    assert_eq!(reason(&verdict, "barriers"), "complete");
    assert!(verdict.complete);
    assert!(children.judged.is_empty());
}

/// The directories of the two raw shard runs of run 77, attempt 2, under `shards/` of the Quint
/// join's artifact.
const SHARD_RUNS: [&str; 2] = ["quint-shard-0-77-2", "quint-shard-1-77-2"];

/// The name of the shard manifest in the Quint join's artifact.
const SHARD_MANIFEST: &str = "quint-shards.json";

/// The text of the shard manifest of a join whose two raw shard runs list `listed`, one text
/// of cases a run: one line a run, the run's directory and the cases it lists.
fn shard_manifest(listed: [&str; 2]) -> String {
    let line = |(run, cases): (&&str, &str)| {
        let cases: Vec<&str> = cases.lines().collect();
        format!("{run} {}\n", cases.join(" "))
    };
    SHARD_RUNS.iter().zip(listed).map(line).collect()
}

/// The receipt of a Quint join that executed `names` once each, with the digest of `manifest`,
/// the text of the artifact's shard manifest, bound among its `inputs`.
fn join_receipt(names: &[&str], manifest: &str) -> String {
    let bound = python::hexdigest(manifest.as_bytes());
    let inputs = format!(r#"{{"inputs": {{"{SHARD_MANIFEST}": "{bound}"}}, "#);
    receipt("quint", None, names, names.len().try_into().unwrap()).replacen('{', &inputs, 1)
}

/// Plants in `directory` of `lanes` the five files a passing Quint join saves: its shard
/// manifest, which is the manifest of two runs that list one name of `NAMES` each, its receipt
/// for the names of `NAMES`, which binds that manifest, its pins, and a report and a credit
/// that claim the pass with no refusal.
fn plant_join(lanes: &Path, directory: &str) {
    let report = r#"{"code": 0, "verdict": "credited", "credited": true}"#;
    let credit = r#"{"job": "quint", "module": null, "obligations": ["quint-one"], "executions": 2, "completion": "completed", "blocked": {}, "refusals": []}"#;
    let manifest = shard_manifest([NAMES[0], NAMES[1]]);
    plant(
        lanes,
        directory,
        &[
            ("report.json", report),
            ("receipt.json", &join_receipt(NAMES, &manifest)),
            ("credit.json", credit),
            ("pins.txt", "quint 0.0.0\n"),
            (SHARD_MANIFEST, &manifest),
        ],
    );
}

/// Plants under `shards` of `lanes` the two raw shard runs, each listing its one of `cases`,
/// in the shape the upload action's defaults leave of a run: its files, the empty ones among
/// them, and neither an empty directory nor an entry named with a leading dot, which the
/// action drops with everything below it. The runs are planted by hand and pass through no
/// artifact store.
fn plant_shard_runs(lanes: &Path, shards: &str, cases: [&str; 2]) {
    for (shard, case) in SHARD_RUNS.iter().zip(cases) {
        let run = format!("{shards}/{shard}");
        plant(lanes, &run, &[("cases.txt", &format!("{case}\n"))]);
        plant(lanes, &format!("{run}/logs"), &[("stderr.txt", "")]);
    }
}

/// Judges that stand in for the Quint judge and for credit. `derive` reads the cases each of
/// the two shard runs lists in its `cases.txt`, builds the shard manifest of those runs and
/// returns the receipt of both lists with that manifest's digest bound among its `inputs`. It
/// reads no saved manifest of the artifact, so the derived receipt is the saved one only where
/// the runs list the cases the join saved and the saved receipt binds the manifest of those
/// runs. It answers each time that the saved report is the derived one. Where it cannot read
/// the list of one of the two runs it derives no receipt and returns a crash. The crash is
/// this stand-in's choice: for a `shards/` that holds one of the two runs the Quint judge ends
/// at exit 0 and derives a receipt of no execution whose completion is `exhausted`. `credit`
/// refuses nothing, so no judge here holds the saved manifest's file to the digest a receipt
/// binds for it.
/// `derived` counts the calls of `derive`, and `completed` those of them that returned a
/// receipt.
struct ShardJudges {
    derived: Cell<usize>,
    completed: Cell<usize>,
}

impl ShardJudges {
    fn new() -> Self {
        Self {
            derived: Cell::new(0),
            completed: Cell::new(0),
        }
    }

    /// The calls of `derive` so far, and those of them that returned a receipt.
    fn counted(&self) -> (usize, usize) {
        (self.derived.get(), self.completed.get())
    }
}

impl LaneJudges for ShardJudges {
    fn malformed_records(&self) -> Result<Vec<Refused>, Fault> {
        Ok(Vec::new())
    }

    fn derive(
        &self,
        checker: &Checker,
        module: Option<&Text>,
        evidence: &Path,
        revision: &Text,
        run: &Run,
    ) -> Result<(Value, bool), Crash> {
        assert_eq!(
            (checker.job(), module, revision.to_str()),
            ("quint", None, Some("r1"))
        );
        assert_eq!(*run, Run::new(OsStr::new("77"), OsStr::new("2")));
        self.derived.set(self.derived.get() + 1);
        let mut listed = Vec::new();
        for shard in SHARD_RUNS {
            let cases = evidence.join("shards").join(shard).join("cases.txt");
            let read = fs::read_to_string(&cases);
            listed.push(read.map_err(|error| {
                Crash::new(Text::from(format!("{}: {error}", cases.display())))
            })?);
        }
        let names: Vec<&str> = listed.iter().flat_map(|cases| cases.lines()).collect();
        let manifest = shard_manifest([&listed[0], &listed[1]]);
        let derived = join_receipt(&names, &manifest);
        self.completed.set(self.completed.get() + 1);
        Ok((json::parse(&derived).unwrap(), true))
    }

    fn credit(
        &self,
        _: &Value,
        _: &Text,
        _: Option<&Text>,
        _: &Text,
        _: &Path,
    ) -> Result<Vec<Refused>, Fault> {
        Ok(Vec::new())
    }
}

/// Children that read an artifact with [`ingest`] and judge a lane again with [`recredit`] over
/// `judges`, both in the case's own process, for revision `r1`, run 77 and attempt 2, under a
/// clock that stands still.
struct InProcess<'a> {
    top: &'a Path,
    judges: &'a dyn LaneJudges,
}

impl Children for InProcess<'_> {
    fn elapsed(&mut self) -> Duration {
        Duration::ZERO
    }

    fn read(&mut self, evidence: &Path, reading: Reading, _: Limit) -> Result<Value, Crash> {
        let callers =
            |_: &[Text]| -> Result<Vec<Text>, Crash> { panic!("no barrier scan is judged") };
        ingest(self.top, evidence, &Text::from("r1"), reading, &callers)
            .map_err(|fault| Crash::new(Text::from(fault.to_string())))
    }

    fn judge(&mut self, receipt: &Object, evidence: &Path, _: Limit) -> Result<Value, Crash> {
        let inventory = Value::Object(Object::new());
        let [revision, run, attempt] = ["r1", "77", "2"].map(Text::from);
        let expected = Expectation {
            top: self.top,
            inventory: &inventory,
            revision: &revision,
            run: &run,
            attempt: &attempt,
        };
        recredit(self.judges, &expected, receipt, evidence)
            .map(|refusals| reply_rows(&refusals))
            .map_err(|fault| Crash::new(Text::from(fault.to_string())))
    }
}

/// Where several evidence artifacts match the attempt, the gate's download leaves the Quint
/// join's artifact as one directory of the lane collection, named for the lane, the run and
/// the attempt: the join's five saved files and, where the join received both shard runs and
/// uploads its `shards` directory, both raw shard runs under `shards/`. The gate credits the
/// lane from its own second judgment and from no saved claim: the saved report and the saved
/// credit claim a pass in every state, and the stand-in judges agree with the saved report and
/// refuse no credit. The stand-in judge builds the shard manifest from the runs it read, reads
/// no saved manifest, and binds the built manifest's digest in the receipt it derives, so the
/// six states turn on the shard runs and on the manifest the saved receipt binds. Without
/// `shards/` the lane is incomplete under `saved-join-only` and no judge derives a
/// receipt. The state of one shard run alone is the join's bundle planted with its second
/// shard directory missing; a join that received one run alone holds that run's files directly
/// under `shards/`, under no directory of the run's name. In that state the stand-in judge
/// derives no receipt and returns a crash, its own choice where the Quint judge derives an
/// exhausted receipt. With shard runs that derive another receipt than the saved one the two
/// receipts differ. The lane is incomplete under `unbound-input` in both. With the shard runs
/// the join judged, the derived receipt is the saved one and the lane is complete. The saved
/// receipt binds the manifest of those two runs among its `inputs`, by its SHA-256; the case
/// holds the manifest's text and that digest, each written out. The fifth state is the removal
/// behind the credited join: with one raw shard run removed from the credited artifact, the
/// artifact is in the state of one shard run alone again, and the lane is incomplete under
/// `unbound-input`. The sixth state holds a changed saved manifest to a refusal: both runs
/// stand again as the join judged them, the saved manifest is another join's and the saved
/// receipt binds it, and the lane is incomplete under `unbound-input` behind a completed
/// derive, since the derived receipt binds the manifest of the runs.
#[test]
fn the_quint_lane_is_credited_only_where_the_shard_runs_its_artifact_carries_derive_the_saved_receipt()
 {
    let scratch = Scratch::new("aggregate");
    let lanes = scratch.0.join("lanes");
    let artifact = "evidence-quint-77-2";
    plant_join(&lanes, artifact);
    // The manifest of the join's two runs, one line a run, and its SHA-256, each written out.
    let manifest = "quint-shard-0-77-2 a::one\nquint-shard-1-77-2 a::two\n";
    let planted = fs::read_to_string(lanes.join(artifact).join(SHARD_MANIFEST)).unwrap();
    assert_eq!(planted, manifest);
    let saved = fs::read_to_string(lanes.join(artifact).join("receipt.json")).unwrap();
    let Value::Object(saved) = json::parse(&saved).unwrap() else {
        panic!("the saved receipt is an object");
    };
    let Some(Value::Object(inputs)) = saved.get("inputs") else {
        panic!("the saved receipt binds inputs");
    };
    assert_eq!(
        inputs.get("quint-shards.json"),
        Some(&Value::String(
            "1f85984d15291421f96ad83edbeead12f4a19b6c68f3c9867d366f58413da7d9".into()
        ))
    );
    let domains = domains(&[("quint", None, Some(NAMES), None)]);
    let judges = ShardJudges::new();
    let mut children = InProcess {
        top: &scratch.0,
        judges: &judges,
    };
    let verdict = judged(&lanes, &domains, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "quint"),
        "credit refused: ['saved-join-only']"
    );
    assert_eq!(judges.counted(), (0, 0));
    let shards = format!("{artifact}/shards");
    let first = format!("{shards}/{}", SHARD_RUNS[0]);
    plant(&lanes, &first, &[("cases.txt", "a::one\n")]);
    let verdict = judged(&lanes, &domains, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "quint"),
        "credit refused: ['unbound-input']"
    );
    // The judge was called and returned no receipt.
    assert_eq!(judges.counted(), (1, 0));
    // The second run lists another case than the join saved.
    plant_shard_runs(&lanes, &shards, ["a::one", "a::other"]);
    let verdict = judged(&lanes, &domains, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "quint"),
        "credit refused: ['unbound-input']"
    );
    // The judge read both runs and returned a receipt, so the refusal is the comparison's.
    assert_eq!(judges.counted(), (2, 1));
    let second = format!("{shards}/{}", SHARD_RUNS[1]);
    plant(&lanes, &second, &[("cases.txt", "a::two\n")]);
    let verdict = judged(&lanes, &domains, &mut children).unwrap();
    let quint = verdict.lanes.iter().find(|entry| entry.lane == "quint");
    assert_eq!(
        json::line(&quint.expect("the quint lane has an entry").document()),
        r#"{"lane": "quint", "complete": true, "reason": null, "blocked": {}, "executions": 2, "executed": 2, "artifact": "evidence-quint-77-2"}"#
    );
    assert_eq!(judges.counted(), (3, 2));
    // One raw shard run leaves the credited artifact, and the judge derives no receipt again.
    fs::remove_dir_all(lanes.join(&second)).unwrap();
    let verdict = judged(&lanes, &domains, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "quint"),
        "credit refused: ['unbound-input']"
    );
    assert_eq!(judges.counted(), (4, 2));
    // Both runs stand again as the join judged them, and the saved manifest is another join's,
    // bound by the saved receipt: the judge derives a receipt that binds the manifest of the
    // runs it read, so the saved receipt is not the derived one.
    plant(&lanes, &second, &[("cases.txt", "a::two\n")]);
    let other = "quint-shard-0-77-2 a::one\nquint-shard-1-77-2 a::other\n";
    let rebound = join_receipt(NAMES, other);
    let files = [("receipt.json", rebound.as_str()), (SHARD_MANIFEST, other)];
    plant(&lanes, artifact, &files);
    let verdict = judged(&lanes, &domains, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "quint"),
        "credit refused: ['unbound-input']"
    );
    assert_eq!(judges.counted(), (5, 3));
}

/// Where one evidence artifact alone matches the attempt, the gate's download leaves its files
/// directly in the lane collection: the join's saved files beside `shards/`, under no
/// directory named for the artifact. The aggregate reads the directories of the collection
/// alone, so it reads `shards/` as an artifact that holds no receipt. No judge derives a
/// receipt and the Quint lane is not credited, although its shard runs derive the saved one.
#[test]
fn the_quint_lane_is_not_credited_from_a_lone_artifact_that_the_download_leaves_under_no_directory_of_its_name()
 {
    let scratch = Scratch::new("aggregate");
    plant_join(&scratch.0, "lanes");
    let lanes = scratch.0.join("lanes");
    plant_shard_runs(&lanes, "shards", ["a::one", "a::two"]);
    let domains = domains(&[("quint", None, Some(NAMES), None)]);
    let judges = ShardJudges::new();
    let mut children = InProcess {
        top: &scratch.0,
        judges: &judges,
    };
    let verdict = judged(&lanes, &domains, &mut children).unwrap();
    assert!(!verdict.complete);
    assert_eq!(
        reason(&verdict, "quint"),
        "no receipt: the lane did not run (an unavailable runner, a skipped prerequisite or a missing artifact)"
    );
    assert_eq!(judges.counted(), (0, 0));
}

/// Children that answer as the aggregate's own do: each does its work in the case's process,
/// [`ingest`] for a read and [`recredit`] over `judges` for a judgment, and hands the result
/// on through the document a child prints and the parent's read of it. So a fault of the work
/// reaches the aggregate as the crash that a child's fault gives it. A judgment reads
/// `inventory`, and the clock stands at `clock`: each read adds the first of `steps` to it
/// and each judgment the second.
struct Documented<'a> {
    top: &'a Path,
    judges: &'a dyn LaneJudges,
    inventory: &'a str,
    steps: (Duration, Duration),
    clock: Duration,
}

impl<'a> Documented<'a> {
    /// Children over an empty inventory, under a clock that stands still.
    fn new(top: &'a Path, judges: &'a dyn LaneJudges) -> Self {
        Self {
            top,
            judges,
            inventory: "{}",
            steps: (Duration::ZERO, Duration::ZERO),
            clock: Duration::ZERO,
        }
    }
}

fn handed(what: String, result: Result<Value, Fault>) -> Result<Value, Crash> {
    use crate::verify_receipts::contained::{child_document, child_value};
    let code = u8::from(result.is_err());
    let printed = json::line(&child_document(result));
    child_value(&Text::from(what), code, printed.as_bytes())
}

impl Children for Documented<'_> {
    fn elapsed(&mut self) -> Duration {
        self.clock
    }

    fn read(&mut self, evidence: &Path, reading: Reading, _: Limit) -> Result<Value, Crash> {
        let callers =
            |_: &[Text]| -> Result<Vec<Text>, Crash> { panic!("no barrier scan is judged") };
        let read = ingest(self.top, evidence, &Text::from("r1"), reading, &callers);
        self.clock += self.steps.0;
        handed(format!("reading {}", name(evidence)), read)
    }

    fn judge(&mut self, receipt: &Object, evidence: &Path, _: Limit) -> Result<Value, Crash> {
        let inventory = json::parse(self.inventory).unwrap();
        let [revision, run, attempt] = ["r1", "77", "2"].map(Text::from);
        let expected = Expectation {
            top: self.top,
            inventory: &inventory,
            revision: &revision,
            run: &run,
            attempt: &attempt,
        };
        let judged = recredit(self.judges, &expected, receipt, evidence);
        let rows = judged.map(|refusals| reply_rows(&refusals));
        self.clock += self.steps.1;
        handed(format!("judging {}", name(evidence)), rows)
    }
}

/// Judges that derive the saved receipt of the artifact they are given, so the saved receipt
/// is the derived one, and that credit it with no refusal behind a read of `wide` with the
/// verifier's JSON reader.
struct Crediting<'a> {
    wide: &'a Path,
}

impl LaneJudges for Crediting<'_> {
    fn malformed_records(&self) -> Result<Vec<Refused>, Fault> {
        Ok(Vec::new())
    }

    fn derive(
        &self,
        _: &Checker,
        _: Option<&Text>,
        evidence: &Path,
        _: &Text,
        _: &Run,
    ) -> Result<(Value, bool), Crash> {
        let saved = crate::verify_receipts::shared::read_json(&evidence.join("receipt.json"))?;
        Ok((saved, true))
    }

    fn credit(
        &self,
        _: &Value,
        _: &Text,
        _: Option<&Text>,
        _: &Text,
        _: &Path,
    ) -> Result<Vec<Refused>, Fault> {
        crate::verify_receipts::shared::read_json(self.wide)?;
        Ok(Vec::new())
    }
}

/// A refused reservation ends the aggregate as a fault behind a judgment and behind a read,
/// and refuses no lane and leaves no artifact unread for it. The children hand each result on
/// through a child's document, as the aggregate's own do. In the rows behind a judgment the
/// lane's second judgment reads a valid file of 16,384 numbers in its credit; in the rows
/// behind a read the artifact's own receipt holds such an array, so the read of the artifact
/// finds no room. Under the thread's limit the reader is refused the one reservation that
/// takes the array past 4,096 values, room for one more value, and the aggregate ends with the
/// crash that names the child's work, the file and that reservation. With the limit lifted
/// the same lane is complete. An aggregate that drops the mark behind a judgment reads the
/// lane `credit refused: ['unbound-input']`, and one that drops it behind a read reads the
/// lane's artifact as left unread; a second judgment that folds the fault into the lane's
/// refusal, and a document that carries no mark, read the first row as `unbound-input` as
/// well.
///
/// Each kind has a second row whose child also ran late: the clock reads 301 s behind the
/// child's work, past its share, which is the lesser of the aggregate's 600 s and a child's
/// bound of 300 s. The refused reservation still ends the aggregate, since the mark is read
/// ahead of the share. With the limit lifted the late read leaves its artifact unread and the
/// late judgment gives `unbound-input`, as a late child does. An aggregate that asks the
/// share first reads those two ends under the limit as well.
#[test]
fn a_refused_reservation_behind_a_judgment_or_a_read_ends_the_aggregate_and_refuses_no_lane() {
    use crate::heap::{limited, refusals};
    use crate::verify_receipts::test_support::{ROOM, no_room, wide};
    const STILL: Duration = Duration::ZERO;
    const LATE: Duration = Duration::from_secs(301);

    let scratch = Scratch::new("aggregate-no-room");
    let lanes = scratch.0.join("lanes");
    let artifact = "evidence-rc11-77-2";
    let saved = receipt("rc11", None, NAMES, 2);
    let document = format!(r#"{{"samples": {}}}"#, wide("0", "0"));
    let room = no_room(&document);
    let wide_file = scratch.0.join("wide.json");
    fs::write(&wide_file, &document).unwrap();
    let domains = domains(&[("rc11", None, Some(NAMES), None)]);
    let judges = Crediting { wide: &wide_file };
    let mut children = Documented::new(&scratch.0, &judges);
    let mut ended = |limit: Option<usize>, steps: (Duration, Duration)| {
        children.steps = steps;
        let mut judge = || {
            children.clock = STILL;
            let verdict = judged(&lanes, &domains, &mut children);
            verdict.map(|verdict| reason(&verdict, "rc11"))
        };
        match limit {
            Some(limit) => refusals(|| limited(limit, &mut judge)),
            None => (judge(), 0),
        }
    };
    let complete = || Ok("complete".to_owned());

    plant(&lanes, artifact, &[("receipt.json", &saved)]);
    let fault = format!(
        "Crash: judging {artifact} failed: Crash: unreadable {}: {room}",
        wide_file.display()
    );
    let under = ended(Some(ROOM), (STILL, STILL));
    assert_eq!(under, (Err(fault.clone()), 1), "behind a judgment");
    assert_eq!(ended(None, (STILL, STILL)), (complete(), 0));
    let under = ended(Some(ROOM), (STILL, LATE));
    assert_eq!(under, (Err(fault), 1), "behind a late judgment");
    let unbound = "credit refused: ['unbound-input']".to_owned();
    assert_eq!(ended(None, (STILL, LATE)), (Ok(unbound), 0));

    let widened = saved.replacen('{', &format!(r#"{{"samples": {}, "#, wide("0", "0")), 1);
    plant(&lanes, artifact, &[("receipt.json", &widened)]);
    let fault = format!(
        "Crash: reading {artifact} failed: Crash: unreadable {}: {room}",
        lanes.join(artifact).join("receipt.json").display()
    );
    let under = ended(Some(ROOM), (STILL, STILL));
    assert_eq!(under, (Err(fault.clone()), 1), "behind a read");
    assert_eq!(ended(None, (STILL, STILL)), (complete(), 0));
    let under = ended(Some(ROOM), (LATE, STILL));
    assert_eq!(under, (Err(fault), 1), "behind a late read");
    let unread =
        format!("the lane's artifact {artifact} is left unread: reading {artifact} ran past 300 s");
    assert_eq!(ended(None, (LATE, STILL)), (Ok(unread), 0));
}

/// Judges whose read of the catalog's records is a read of `wide` with the verifier's JSON
/// reader: behind it they name one malformed record, so a judgment that read the file gives
/// the code `malformed-record` and derives no receipt.
struct Unshaped<'a> {
    wide: &'a Path,
}

impl LaneJudges for Unshaped<'_> {
    fn malformed_records(&self) -> Result<Vec<Refused>, Fault> {
        crate::verify_receipts::shared::read_json(self.wide)?;
        Ok(vec![Refused {
            code: "malformed-record",
            record: Value::Null,
            reason: Value::String(Text::from("the case's one record")),
        }])
    }

    fn derive(
        &self,
        _: &Checker,
        _: Option<&Text>,
        _: &Path,
        _: &Text,
        _: &Run,
    ) -> Result<(Value, bool), Crash> {
        panic!("no receipt is derived behind a malformed record")
    }

    fn credit(
        &self,
        _: &Value,
        _: &Text,
        _: Option<&Text>,
        _: &Text,
        _: &Path,
    ) -> Result<Vec<Refused>, Fault> {
        panic!("no receipt is credited behind a malformed record")
    }
}

/// An advisory lane keeps its own entry behind a refused reservation, and the aggregate goes
/// on and stays complete: the lane is `asan`, which the event selects, and its artifact is
/// told by its name. The children hand each result on through a child's document. In the
/// first row the lane's second judgment reads a valid file of 16,384 numbers for the
/// catalog's records; in the second the artifact's own receipt holds such an array. Under the
/// thread's limit the reader is refused the one reservation that takes the array past 4,096
/// values, room for one more value. The judgment then gave no list of refusals, so the lane
/// reads `unbound-input`, and the read leaves the artifact unread in the crash's words, which
/// name the child's work, the file and that reservation. With the limit lifted the judgment
/// reads the file and names its malformed record in both rows. An aggregate that returns the
/// fault for every lane ends at the crash in each row.
#[test]
fn a_refused_reservation_behind_an_advisory_lane_is_the_lane_s_entry_and_ends_no_aggregate() {
    use crate::heap::{limited, refusals};
    use crate::verify_receipts::test_support::{ROOM, no_room, wide};

    let scratch = Scratch::new("aggregate-no-room-advisory");
    let lanes = scratch.0.join("lanes");
    let artifact = "evidence-asan-77-2";
    let saved = receipt("asan", None, NAMES, 2);
    let document = format!(r#"{{"samples": {}}}"#, wide("0", "0"));
    let room = no_room(&document);
    let wide_file = scratch.0.join("wide.json");
    fs::write(&wide_file, &document).unwrap();
    let domains = domains(&[("asan", None, Some(NAMES), None)]);
    let judges = Unshaped { wide: &wide_file };
    let mut children = Documented::new(&scratch.0, &judges);
    children.inventory = r#"{"qualified": {}}"#;
    let mut ended = |limit: Option<usize>| {
        let mut judge = || {
            let verdict = judged(&lanes, &domains, &mut children);
            verdict.map(|verdict| {
                let entry = verdict.lanes.iter().find(|entry| entry.lane == "asan");
                let advisory = entry.is_some_and(|entry| entry.advisory);
                (reason(&verdict, "asan"), advisory, verdict.complete)
            })
        };
        match limit {
            Some(limit) => refusals(|| limited(limit, &mut judge)),
            None => (judge(), 0),
        }
    };
    let entry = |reason: &str| Ok((reason.to_owned(), true, true));
    let malformed = "credit refused: ['malformed-record']";

    plant(&lanes, artifact, &[("receipt.json", &saved)]);
    let unbound = "credit refused: ['unbound-input']";
    assert_eq!(ended(Some(ROOM)), (entry(unbound), 1), "behind a judgment");
    assert_eq!(ended(None), (entry(malformed), 0));

    let widened = saved.replacen('{', &format!(r#"{{"samples": {}, "#, wide("0", "0")), 1);
    plant(&lanes, artifact, &[("receipt.json", &widened)]);
    let unread = format!(
        "the lane's artifact {artifact} is left unread: reading {artifact} failed: Crash: \
         unreadable {}: {room}",
        lanes.join(artifact).join("receipt.json").display()
    );
    assert_eq!(ended(Some(ROOM)), (entry(&unread), 1), "behind a read");
    assert_eq!(ended(None), (entry(malformed), 0));
}
