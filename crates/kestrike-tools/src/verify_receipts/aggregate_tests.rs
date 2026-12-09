//! Each case plants lane artifacts in a scratch directory and judges them with children that
//! answer from the planted receipts, under a clock the case sets.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::Duration;

use super::{AGGREGATE, Children, Verdict, aggregate};
use crate::json::{self, Object, Text, Value};
use crate::paths::tests::Scratch;
use crate::verify_receipts::domains::{Domain, LaneKey};
use crate::verify_receipts::shapes::Expected;
use crate::verify_receipts::shared::Crash;
use crate::verify_receipts::starts::Limit;

/// Children that read `receipt.json` of an artifact as its document's receipt, and answer a
/// judgment with `refusals`. Each call advances the clock by `step`, and each reading of the
/// clock first advances it by the next of `pauses`.
struct Planted {
    now: Duration,
    step: Duration,
    steps: Vec<Duration>,
    pauses: Vec<Duration>,
    refusals: &'static str,
    reads: Vec<(String, u32)>,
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

    fn read(&mut self, evidence: &Path, limit: Limit) -> Result<Value, Crash> {
        self.reads.push((name(evidence), limit.seconds()));
        self.advance();
        let planted = |file: &str| fs::read_to_string(evidence.join(file)).ok();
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
    children: &mut Planted,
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
    children.refusals = r#"[{"code": "unbound-input", "record": null, "reason": "x"},
        {"code": "missing-result", "record": "R1", "reason": "y"},
        {"code": "unbound-input", "record": null, "reason": "z"}]"#;
    let verdict = judged(lanes, &domains, &mut children).unwrap();
    assert_eq!(
        reason(&verdict, "campaigns"),
        "credit refused: ['missing-result', 'unbound-input']"
    );
    for refusals in ["crash", r#"{"code": "x"}"#, r#"[{"record": null}]"#, "null"] {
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
