//! The tests exercise `fuzz_completion` with accepted and rejected lane states.

use std::fs::{self, File};
use std::os::unix::fs::symlink;

use super::completion::Completion;
use super::fault::Fault;
use super::fuzz::fuzz_completion;
use crate::json::{self, Integer, Text};
use crate::paths::tests::Scratch;

const WORKER: &str = r#"{"seeds": 2, "runs": 400, "seconds": 61, "executed": 400, "pass": 390, "unsuccessful": 10, "invalid": 0, "incomplete": 0, "unsupported": 0, "failure": 0, "nonseed_pass": 388}"#;

const COUNTS: &str = "executed=400 pass=390 unsuccessful=10 invalid=0 incomplete=0 unsupported=0 failure=0 nonseed_pass=388";

const SEEDED: &str = "executed=2 pass=2 unsuccessful=0 invalid=0 incomplete=0 unsupported=0 failure=0 nonseed_pass=0";

const CONTROL: &str = "fuzz: audited and tore down planted: planted: complete violation\n==7== ERROR: libFuzzer: deadly signal\n";

pub(super) const ROWS: &str = r#"[
    {"id": "fuzz-frame", "target": "frame", "executions": 100, "seconds": 60},
    {"id": "fuzz-campaign", "target": "campaign", "executions": 100, "seconds": 60},
    {"id": "fuzz-record", "target": "record", "executions": 100, "seconds": 60},
    {"id": "fuzz-wire", "target": "wire", "executions": 100, "seconds": 60}
]"#;

const WORKERS: [&str; 3] = ["campaign", "record", "wire"];

fn record() -> String {
    format!(
        r#"{{"seeds": 3, "runs": 500, "seconds": 60, "campaign": {WORKER}, "parsers": {{"record": {WORKER}, "wire": {WORKER}}}}}"#
    )
}

fn worker_log(target: &str, counts: &str) -> String {
    format!(
        "INFO: seed corpus: files: 2 min: 1b max: 9b\nDone 400 runs in 61 second(s)\nfuzz: {target} {counts}\n"
    )
}

/// `Lane` holds one fuzz lane's evidence directory.
pub(super) struct Lane(pub(super) Scratch);

impl Lane {
    /// `honest` plants the record, the logs and the control of a completed fuzz lane.
    pub(super) fn honest() -> Self {
        let lane = Self(Scratch::new("fuzz"));
        lane.write("fuzz.json", &record());
        let frame = "INFO: seed corpus: files: 3 min: 1b max: 9b\nDone 500 runs in 60 second(s)\n";
        lane.write("run.txt", frame);
        for target in WORKERS {
            lane.write(&format!("{target}.txt"), &worker_log(target, COUNTS));
            let seeded = format!("fuzz: {target} {SEEDED}\n");
            lane.write(&format!("{target}-seeded.txt"), &seeded);
        }
        lane.write("campaign-control.txt", CONTROL);
        lane
    }

    pub(super) fn write(&self, name: &str, text: &str) {
        fs::write(self.0.0.join(name), text).unwrap();
    }

    fn remove(&self, name: &str) {
        fs::remove_file(self.0.0.join(name)).unwrap();
    }

    fn ended(
        &self,
        failure: Option<&str>,
        exit: Option<u64>,
        rows: &str,
    ) -> Result<(Completion, String), Fault> {
        let failure = failure.map(Text::from);
        let exit = exit.map(Integer::from);
        let rows = json::parse(rows).expect("the case's rows");
        fuzz_completion(&self.0.0, failure.as_ref(), exit.as_ref(), &rows).map(
            |(completion, detail)| (completion, detail.map_or(String::new(), |d| d.to_string())),
        )
    }

    fn judged(&self) -> (Completion, String) {
        self.ended(None, Some(0), ROWS).unwrap()
    }

    fn refused(&self, from: &str, to: &str) -> String {
        let changed = record().replacen(from, to, 1);
        assert_ne!(changed, record(), "{from}");
        self.write("fuzz.json", &changed);
        let (completion, detail) = self.judged();
        assert_eq!(completion, Completion::ToolFailure, "{to}: {detail}");
        detail
    }
}

#[test]
fn a_failure_is_a_violation_named_by_its_retained_files() {
    let lane = Lane::honest();
    let root = lane.0.0.as_path();
    assert_eq!(lane.judged(), (Completion::Completed, String::new()));

    fs::create_dir(root.join("artifacts")).unwrap();
    fs::write(root.join("campaign-artifacts"), "a file").unwrap();
    fs::create_dir(root.join("wire-artifacts")).unwrap();
    fs::write(root.join("wire-artifacts/slow-unit-1"), "").unwrap();
    fs::create_dir(root.join("other-artifacts")).unwrap();
    fs::write(root.join("other-artifacts/crash-9"), "").unwrap();
    assert_eq!(lane.judged().0, Completion::Completed);

    let interrupted = |failure, exit| lane.ended(failure, Some(exit), ROWS).unwrap();
    for exit in [124, 130, 143] {
        let exited = format!("the fuzz run exited {exit}");
        assert_eq!(
            interrupted(None, exit),
            (Completion::Timeout, exited.clone())
        );
        assert_eq!(interrupted(Some(""), exit).1, exited);
        assert_eq!(
            interrupted(Some("the lane stopped"), exit),
            (Completion::Timeout, "the lane stopped".to_owned())
        );
    }
    let failed = |failure, exit| lane.ended(failure, exit, ROWS).unwrap();
    for exit in [None, Some(0), Some(1)] {
        assert_eq!(
            failed(Some("no corpus"), exit),
            (Completion::ToolFailure, "no corpus".to_owned())
        );
        assert_eq!(
            failed(Some(""), exit),
            (Completion::ToolFailure, String::new())
        );
    }
    assert_eq!(
        failed(None, Some(1)),
        (Completion::ToolFailure, "the fuzz run exited 1".to_owned())
    );
    assert_eq!(failed(None, None).0, Completion::Completed);

    fs::write(root.join("wire-artifacts/oom-2"), "").unwrap();
    fs::write(root.join("artifacts/timeout-b"), "").unwrap();
    fs::write(root.join("artifacts/crash-a"), "").unwrap();
    let violation = (
        Completion::Violation,
        "crash inputs ['crash-a', 'timeout-b', 'oom-2']".to_owned(),
    );
    assert_eq!(lane.judged(), violation);
    assert_eq!(interrupted(Some("the lane stopped"), 124), violation);

    let skipped = Lane::honest();
    skipped.remove("fuzz.json");
    let unwritten = (
        Completion::Skipped,
        "the fuzz lane wrote no fuzz.json".to_owned(),
    );
    assert_eq!(skipped.judged(), unwritten);
    symlink("nothing.json", skipped.0.0.join("fuzz.json")).unwrap();
    assert_eq!(skipped.judged(), unwritten);
    skipped.remove("fuzz.json");
    skipped.write("held.json", &record());
    symlink("held.json", skipped.0.0.join("fuzz.json")).unwrap();
    assert_eq!(skipped.judged().0, Completion::Completed);
    skipped.write("held.json", "{");
    let crash = skipped.ended(None, Some(0), ROWS).unwrap_err();
    assert_eq!(crash.class(), "Crash");
    assert!(crash.to_string().contains("fuzz.json"), "{crash}");
}

#[test]
fn a_run_without_its_campaign_record_did_not_finish() {
    let lane = Lane::honest();
    assert_eq!(
        lane.refused(r#""runs": 500, "#, ""),
        "the run reported no executions"
    );
    let campaign = format!(r#""campaign": {WORKER}, "#);
    assert_eq!(
        lane.refused(&campaign, ""),
        "the campaign run did not finish"
    );
    let parsers = format!(r#", "parsers": {{"record": {WORKER}, "wire": {WORKER}}}"#);
    let unfinished = "the parser runs did not finish";
    assert_eq!(lane.refused(&parsers, ""), unfinished);
    assert_eq!(lane.refused(&parsers, r#", "parsers": {}"#), unfinished);
    let wire = format!(r#", "wire": {WORKER}"#);
    assert_eq!(lane.refused(&wire, ""), unfinished);
    assert_eq!(
        lane.refused(&wire, &format!(r#"{wire}, "frame": {{}}"#)),
        unfinished
    );
    assert_eq!(lane.refused(r#""wire": "#, r#""wired": "#), unfinished);
}

#[test]
fn a_count_outside_its_range_is_no_fuzz_record() {
    let lane = Lane::honest();
    for (text, gap) in [
        ("[]", "fuzz.json holds no JSON object"),
        ("7", "fuzz.json holds no JSON object"),
        (r#"{"parsers": []}"#, "fuzz.json's parsers is no object"),
        (
            r#"{"campaign": [], "parsers": {"a": 1}}"#,
            "fuzz.json's campaign entry is no object",
        ),
        (
            r#"{"parsers": {"b": {}, "a": 1}}"#,
            "fuzz.json's a entry is no object",
        ),
        (
            r#"{"seconds": -1, "seeds": true, "campaign": []}"#,
            "fuzz.json's frame counts ['seeds', 'seconds'] are no integers from 0 below 4611686018427387904",
        ),
    ] {
        lane.write("fuzz.json", text);
        assert_eq!(
            lane.judged(),
            (Completion::ToolFailure, gap.to_owned()),
            "{text}"
        );
    }
    let bad = |field: &str| {
        format!(
            "fuzz.json's campaign counts ['{field}'] are no integers from 0 below 4611686018427387904"
        )
    };
    for odd in ["4611686018427387904", "true", "1.0", "-1", r#""1""#, "null"] {
        assert_eq!(
            lane.refused(r#""invalid": 0"#, &format!(r#""invalid": {odd}"#)),
            bad("invalid"),
            "{odd}"
        );
    }
    assert_eq!(
        lane.refused(r#""failure": 0"#, r#""failure": 0, "extra": "x""#),
        bad("extra")
    );
    let widest = lane.refused(r#""seconds": 60"#, r#""seconds": 4611686018427387903"#);
    assert!(
        widest.starts_with("the raw fuzz logs disagree: run.txt shows"),
        "{widest}"
    );
}

#[test]
fn a_zero_input_fuzz_target_blocks_its_row() {
    let lane = Lane::honest();
    let blocked = |rows: &str| lane.ended(None, Some(0), rows).unwrap();
    let rows = r#"[
        {"id": "a", "target": "frame", "executions": 497, "seconds": 61},
        {"id": "b", "target": "campaign", "executions": 397, "seconds": 61},
        {"id": "c", "target": "wire", "executions": 398, "seconds": 62},
        {"id": "d", "target": "other", "executions": 1, "seconds": 1},
        {"id": "e", "target": 7, "executions": 0, "seconds": 0.5}
    ]"#;
    assert_eq!(
        blocked(rows),
        (
            Completion::ToolFailure,
            "blocked fuzz rows: a ran 496 inputs past its seeds, declared at least 497 | \
             c ran 397 inputs past its seeds, declared at least 398 | \
             d ran 0 inputs past its seeds, declared at least 1 | \
             a ran 60 seconds, declared at least 61 | c ran 61 seconds, declared at least 62 | \
             d ran 0 seconds, declared at least 1 | e ran 0 seconds, declared at least 0.5"
                .to_owned()
        )
    );
    assert_eq!(blocked("[]").0, Completion::Completed);
    assert_eq!(blocked("{}").0, Completion::Completed);

    let unrun = record().replacen(r#""runs": 500"#, r#""runs": 0"#, 1);
    lane.write("fuzz.json", &unrun);
    let below = r#"[{"id": "a", "target": "frame", "executions": -3, "seconds": 0}]"#;
    assert_eq!(
        blocked(below).1,
        "blocked fuzz rows: a ran 0 inputs past its seeds, declared at least -3"
    );

    for (rows, class) in [
        ("7", "TypeError"),
        (r#"{"id": "a"}"#, "TypeError"),
        (r#"["frame"]"#, "TypeError"),
        (
            r#"[{"id": "a", "executions": 1, "seconds": 1}]"#,
            "KeyError",
        ),
        (
            r#"[{"id": "a", "target": ["frame"], "executions": 1, "seconds": 1}]"#,
            "TypeError",
        ),
        (
            r#"[{"id": "a", "target": "frame", "seconds": 1}]"#,
            "KeyError",
        ),
        (
            r#"[{"id": "a", "target": "frame", "executions": "1", "seconds": 1}]"#,
            "TypeError",
        ),
        (
            r#"[{"id": "a", "target": "frame", "executions": 1, "seconds": null}]"#,
            "TypeError",
        ),
        (
            r#"[{"target": "frame", "executions": 9000, "seconds": 1}]"#,
            "KeyError",
        ),
    ] {
        let fault = lane.ended(None, Some(0), rows).unwrap_err();
        assert_eq!(fault.class(), class, "{rows}");
    }
}

#[test]
fn a_target_without_a_generated_pass_blocks_the_lane() {
    let lane = Lane::honest();
    let unmet = |from: &str, to: &str| {
        lane.refused(from, to)
            .strip_prefix("unmet fuzz checkpoints: ")
            .expect("unmet checkpoints")
            .to_owned()
    };
    assert_eq!(
        unmet(r#""nonseed_pass": 388"#, r#""nonseed_pass": 0"#),
        "no generated input passed the oracle for campaign"
    );
    assert_eq!(
        unmet(r#""nonseed_pass": 388"#, r#""nonseed_pass": 391"#),
        "campaign reports 391 generated passes, 390 passes and 400 executed"
    );
    assert_eq!(
        unmet(r#""pass": 390"#, r#""pass": 401"#),
        "campaign reports 388 generated passes, 401 passes and 400 executed"
    );
    assert_eq!(
        unmet(r#""failure": 0"#, r#""failure": 2"#),
        "campaign reports 2 failures"
    );
    assert_eq!(
        unmet(r#""executed": 400"#, r#""executed": 3"#),
        "campaign executed 3 inputs, not past its 2 seeds and the empty input | \
         campaign reports 388 generated passes, 390 passes and 3 executed"
    );
    let unseeded = r#""seeds": 2, "runs": 400, "seconds": 61, "executed": 400"#;
    assert_eq!(
        unmet(unseeded, r#""runs": 400, "seconds": 61, "executed": 1"#),
        "campaign executed 1 inputs, not past its 0 seeds and the empty input | \
         campaign reports 388 generated passes, 390 passes and 1 executed"
    );
    assert_eq!(
        unmet(r#", "failure": 0, "nonseed_pass": 388"#, ""),
        "campaign reports no ['failure', 'nonseed_pass'] counts"
    );
    let both = record().replace(r#""failure": 0"#, r#""failure": 1"#);
    lane.write("fuzz.json", &both);
    assert_eq!(
        lane.judged().1,
        "unmet fuzz checkpoints: campaign reports 1 failures | record reports 1 failures | \
         wire reports 1 failures"
    );
}

fn disagreed(lane: &Lane) -> String {
    let (completion, detail) = lane.judged();
    assert_eq!(completion, Completion::ToolFailure, "{detail}");
    detail
        .strip_prefix("the raw fuzz logs disagree: ")
        .expect("log gaps")
        .to_owned()
}

#[test]
fn the_logs_hold_the_counts_shape_and_the_seed_pass() {
    let lane = Lane::honest();
    let stated = "{'seeds': 2, 'runs': 400, 'seconds': 61, 'executed': 400, 'pass': 390, 'unsuccessful': 10, 'invalid': 0, 'incomplete': 0, 'unsupported': 0, 'failure': 0, 'nonseed_pass': 388}";
    let underived = format!("wire.txt shows None, fuzz.json records {stated} for wire");
    for counts in [
        format!("{COUNTS} more=1"),
        COUNTS.replace(" invalid=0", " invalid=0 invalid=0"),
        COUNTS.replace("pass=390", "pass=390.0"),
        COUNTS.replace("pass=390", "pass=1234567890123456789"),
        COUNTS.replace(" failure=0", ""),
        COUNTS.replace("executed=", "executed= "),
        format!("{COUNTS}\nfuzz: wire stopped"),
    ] {
        lane.write("wire.txt", &worker_log("wire", &counts));
        assert_eq!(disagreed(&lane), underived, "{counts}");
    }
    let shifted = COUNTS.replace("pass=390", "pass=389");
    lane.write("wire.txt", &worker_log("wire", &shifted));
    let derived = stated.replace("'pass': 390", "'pass': 389");
    assert_eq!(
        disagreed(&lane),
        format!("wire.txt shows {derived}, fuzz.json records {stated} for wire")
    );
    let earlier = format!(
        "fuzz: wire {shifted}\nDone 9 runs in 9 second(s)\r\n{}\u{2028}fuzz: other x\n",
        worker_log("wire", COUNTS).trim_end()
    );
    lane.write("wire.txt", &earlier);
    assert_eq!(lane.judged().0, Completion::Completed);

    let frame = "fuzz.json records {'seeds': 3, 'runs': 500, 'seconds': 60} for frame";
    for log in [
        "seed corpus: files: 3 \rDone 500 runs in 60 second",
        "seed corpus: files: 3 \n Done 500 runs in 60 second",
        "seed corpus: files: 3 \nDone 500 runs in 60 minute",
        "seed corpus: files: 3 \nDone 500 runs in 0000000000000000060 second",
        "seed corpus: files: 3\nDone 500 runs in 60 second",
        "seed corpus: files: 0000000000000000003 \nDone 500 runs in 60 second",
    ] {
        lane.write("run.txt", log);
        assert_eq!(
            disagreed(&lane),
            format!("run.txt shows None, {frame}"),
            "{log:?}"
        );
    }
    lane.write(
        "run.txt",
        "seed corpus: files: 9 \nDone 1 runs in 1 second\nseed corpus: files: 3 \n\
         Done 500 runs in 60 second\nDone 7 runs in x second\nseed corpus: files: 8\n",
    );
    assert_eq!(lane.judged().0, Completion::Completed);
    lane.write(
        "run.txt",
        "seed corpus: files: 3 \nDone 500 runs in 61 second\n",
    );
    assert_eq!(
        disagreed(&lane),
        format!("run.txt shows {{'seeds': 3, 'runs': 500, 'seconds': 61}}, {frame}")
    );
    lane.write(
        "run.txt",
        "seed corpus: files: 3 \nDone 500 runs in 60 second\n",
    );

    let seeded = |counts: &str| {
        lane.write("record-seeded.txt", &format!("fuzz: record {counts}\n"));
        disagreed(&lane)
    };
    let shown = |counts: &str| {
        format!("record-seeded.txt shows {counts}, not every one of the 2 seeds passing")
    };
    let zeros = "'unsuccessful': 0, 'invalid': 0, 'incomplete': 0, 'unsupported': 0";
    assert_eq!(
        seeded(&SEEDED.replace("executed=2 pass=2", "executed=1 pass=1")),
        shown(&format!(
            "{{'executed': 1, 'pass': 1, {zeros}, 'failure': 0, 'nonseed_pass': 0}}"
        ))
    );
    assert_eq!(
        seeded(&SEEDED.replace("pass=2", "pass=1")),
        shown(&format!(
            "{{'executed': 2, 'pass': 1, {zeros}, 'failure': 0, 'nonseed_pass': 0}}"
        ))
    );
    assert_eq!(
        seeded(&SEEDED.replace("failure=0", "failure=1")),
        shown(&format!(
            "{{'executed': 2, 'pass': 2, {zeros}, 'failure': 1, 'nonseed_pass': 0}}"
        ))
    );
    assert_eq!(seeded("executed=2"), shown("None"));
    lane.write("record-seeded.txt", &format!("fuzz: record {SEEDED}\n"));

    let unaudited = "campaign-control.txt holds no audit before the planted control's abort";
    let (audit, abort) = CONTROL.split_once('\n').unwrap();
    for control in [
        String::new(),
        audit.to_owned(),
        abort.to_owned(),
        format!("{abort}{audit}"),
    ] {
        lane.write("campaign-control.txt", &control);
        assert_eq!(disagreed(&lane), unaudited, "{control:?}");
    }
    lane.write("campaign-control.txt", CONTROL);
    assert_eq!(lane.judged().0, Completion::Completed);
}

#[test]
fn a_log_is_read_once_under_its_bound_with_no_link_followed() {
    let lane = Lane::honest();
    let root = lane.0.0.as_path();
    let stated = "fuzz.json records {'seeds': 3, 'runs': 500, 'seconds': 60} for frame";
    let empty = format!("run.txt shows None, {stated}");

    lane.remove("run.txt");
    assert_eq!(disagreed(&lane), empty);
    symlink("nothing.txt", root.join("run.txt")).unwrap();
    assert_eq!(disagreed(&lane), empty);
    lane.remove("run.txt");
    fs::create_dir(root.join("run.txt")).unwrap();
    assert_eq!(disagreed(&lane), empty);
    fs::remove_dir(root.join("run.txt")).unwrap();
    lane.write("run.txt", "");
    assert_eq!(disagreed(&lane), empty);
    lane.remove("run.txt");

    let frame = "seed corpus: files: 3 \nDone 500 runs in 60 second\n";
    lane.write("held.txt", frame);
    symlink("held.txt", root.join("run.txt")).unwrap();
    let fault = lane.ended(None, Some(0), ROWS).unwrap_err();
    assert_eq!(fault.class(), "OSError");
    assert!(fault.to_string().contains("run.txt"), "{fault}");
    lane.remove("run.txt");

    let mut bytes = b"\xff\xfe ".to_vec();
    bytes.extend_from_slice(frame.as_bytes());
    fs::write(root.join("run.txt"), bytes).unwrap();
    assert_eq!(lane.judged().0, Completion::Completed);

    let log = File::options()
        .append(true)
        .open(root.join("run.txt"))
        .unwrap();
    log.set_len(256 << 20).unwrap();
    assert_eq!(lane.judged().0, Completion::Completed);
    log.set_len((256 << 20) + 1).unwrap();
    let fault = lane.ended(None, Some(0), ROWS).unwrap_err();
    assert_eq!(fault.class(), "ValueError");
    assert!(
        fault
            .to_string()
            .ends_with("run.txt: it holds more than 268435456 bytes"),
        "{fault}"
    );
}
