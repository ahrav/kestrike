//! Each case runs a script with `/bin/sh` in the judge tool's place. The script writes the words
//! and the run variables it received beside itself and prints the case's document.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::num::NonZeroU32;
use std::path::Path;

use super::checker::{CHECKERS, Checker, Run, derive_checker_receipt};
use super::starts::{Limit, Starts};
use super::test_support::{ROOM, no_room, wide};
use crate::heap::{limited, refusals};
use crate::json;
use crate::paths::tests::Scratch;

const BRIEF: Limit = Limit::new(NonZeroU32::new(5).unwrap(), 1 << 16);

const RECORD: &str = "printf '[%s]' \"$@\" > \"$0.words\"; \
    printf '%s|%s|%s' \"${GITHUB_RUN_ID-none}\" \"${GITHUB_RUN_ATTEMPT-none}\" \
    \"${QUINT_HOST_RUN-none}\" > \"$0.run\"\n";

/// `Lane` holds an evidence directory with a `report.json` and a stand-in judge.
struct Lane {
    scratch: Scratch,
    starts: Starts,
}

impl Lane {
    /// The stand-in writes `printed` byte for byte to stdout.
    fn new(name: &str, printed: &[u8], report: &str) -> Self {
        let scratch = Scratch::new(name);
        let script = scratch.0.join("judge");
        fs::write(&script, format!("{RECORD}cat \"$0.printed\"\n")).expect("the script");
        fs::write(scratch.0.join("judge.printed"), printed).expect("the document");
        fs::create_dir(scratch.0.join("evidence")).expect("the evidence directory");
        fs::write(scratch.0.join("evidence/report.json"), report).expect("the report");
        let starts = Starts::of(Path::new("/bin/sh"), &script);
        Self { scratch, starts }
    }

    fn derive(&self, job: &str, run: Option<&Run>) -> Result<(String, bool), String> {
        let checker = Checker::of(job).expect("a checker job");
        let evidence = self.scratch.0.join("evidence");
        let (module, revision) = (OsStr::new("pr"), OsStr::new("abc123"));
        derive_checker_receipt(
            &self.starts,
            BRIEF,
            checker,
            Some(module),
            &evidence,
            Some(revision),
            run,
        )
        .map(|derived| (json::line(derived.receipt()), derived.reported()))
        .map_err(|crash| crash.to_string())
    }

    fn recorded(&self, name: &str) -> String {
        fs::read_to_string(self.scratch.0.join(name)).expect("the stand-in recorded its start")
    }
}

const PAIR: &[u8] = br#"{"report": {"code": 0}, "receipt": {"job": "genmc"}}"#;

#[test]
fn the_derived_receipt_is_the_judge_s_and_the_report_is_compared_with_the_lane_s() {
    let same = Lane::new("checker-same", PAIR, r#"{"code": 0}"#);
    assert_eq!(
        same.derive("genmc", None),
        Ok((r#"{"job": "genmc"}"#.to_owned(), true))
    );
    let typed = Lane::new("checker-typed", PAIR, r#"{"code": false}"#);
    assert_eq!(
        typed.derive("genmc", None),
        Ok((r#"{"job": "genmc"}"#.to_owned(), false))
    );
}

#[test]
fn the_judge_receives_the_evidence_the_revision_and_a_profiled_job_s_module() {
    let lane = Lane::new("checker-words", PAIR, "{}");
    let evidence = lane.scratch.0.join("evidence");
    let shared = format!(
        "[bounded-start][--seconds][5][--bytes][65536][--]{{tool}}[derive][--evidence={}]\
         [--revision=abc123]",
        evidence.display()
    );
    for (job, tool, profile) in [
        ("kani", "[judge-kani]", "[--profile=pr]"),
        ("rc11", "[judge-rc11]", ""),
        ("tag-compare-aarch64", "[scan-tag-compare]", ""),
    ] {
        lane.derive(job, None).expect("the judge derives");
        assert_eq!(
            lane.recorded("judge.words"),
            shared.replace("{tool}", tool) + profile,
            "{job}"
        );
    }
}

/// The TLC judge starts under its own bounds of 60 seconds and 64 MiB whatever the caller's
/// limit, and always takes a revision: the text `None` where the caller gives none.
#[test]
fn the_tlc_judge_starts_under_its_own_bounds_and_always_takes_a_revision() {
    let lane = Lane::new("checker-tlc", PAIR, "{}");
    let evidence = lane.scratch.0.join("evidence");
    let tlc = Checker::of("tlc").expect("a checker job");
    let module = Some(OsStr::new("pr"));
    for (revision, word) in [(Some(OsStr::new("abc123")), "abc123"), (None, "None")] {
        derive_checker_receipt(&lane.starts, BRIEF, tlc, module, &evidence, revision, None)
            .expect("the judge derives");
        assert_eq!(
            lane.recorded("judge.words"),
            format!(
                "[bounded-start][--seconds][60][--bytes][67108864][--][judge-tlc][derive]\
                 [--evidence={}][--revision={word}][--profile=pr]",
                evidence.display()
            )
        );
    }
}

#[test]
fn a_lane_with_no_revision_and_no_module_names_neither_to_its_judge() {
    let lane = Lane::new("checker-bare", PAIR, "{}");
    let evidence = lane.scratch.0.join("evidence");
    let genmc = Checker::of("genmc").expect("a checker job");
    derive_checker_receipt(&lane.starts, BRIEF, genmc, None, &evidence, None, None)
        .expect("the judge derives");
    let words = lane.recorded("judge.words");
    assert!(
        words.ends_with(&format!("[derive][--evidence={}]", evidence.display())),
        "{words}"
    );
}

/// A test process under a workflow holds the run variables itself, so the judge of a job other
/// than `quint` shows the test process's own values.
#[test]
fn a_given_run_reaches_the_quint_judge_s_environment_alone() {
    let lane = Lane::new("checker-run", PAIR, "{}");
    let run = Run::new(OsStr::new("17"), OsStr::new("2"));
    assert_eq!(
        run.variables()[2],
        ("QUINT_HOST_RUN", None),
        "a judge refuses a host run beside a workflow run"
    );
    lane.derive("quint", Some(&run)).expect("the judge derives");
    assert_eq!(lane.recorded("judge.run"), "17|2|none");
    let own = |name: &str| std::env::var(name).unwrap_or_else(|_| "none".to_owned());
    let inherited = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "QUINT_HOST_RUN"].map(own);
    for (job, run) in [("tlc", Some(&run)), ("quint", None)] {
        lane.derive(job, run).expect("the judge derives");
        assert_eq!(lane.recorded("judge.run"), inherited.join("|"), "{job}");
    }
}

#[test]
fn a_printed_document_other_than_one_report_and_one_receipt_is_a_crash() {
    let nested = format!("{}1{}", "[".repeat(257), "]".repeat(257));
    let deep = format!(r#"{{"report": {nested}, "receipt": 1}}"#);
    for (printed, reason) in [
        (&b""[..], "expected a value at byte 0"),
        (
            b"{\"report\": \xff}",
            "invalid utf-8 sequence of 1 bytes from index 11",
        ),
        (
            br#"[{"report": 1, "receipt": 2}]"#,
            "it holds no JSON object",
        ),
        (br#"{"report": 1}"#, "it lacks a receipt or a report"),
        (br#"{"receipt": 1}"#, "it lacks a receipt or a report"),
        (
            br#"{"report": 1, "receipt": 2, "credit": 3}"#,
            "it holds the member 'credit'",
        ),
        (
            br#"{"report": 1, "receipt": 2, "receipt": 3}"#,
            "repeats the member 'receipt'",
        ),
        (
            br#"{"report": NaN, "receipt": 2}"#,
            "holds NaN, which is no JSON value",
        ),
        (deep.as_bytes(), "it nests deeper than 256 levels"),
    ] {
        let lane = Lane::new("checker-planted", printed, "{}");
        assert_eq!(
            lane.derive("verus", None),
            Err(format!(
                "judge-verus derive printed no report and receipt: {reason}"
            )),
            "{}",
            String::from_utf8_lossy(printed)
        );
    }
}

#[test]
fn a_judge_that_refuses_and_a_lane_without_its_report_derive_no_receipt() {
    let lane = Lane::new("checker-refused", PAIR, "{}");
    let evidence = lane.scratch.0.join("evidence");
    fs::remove_file(evidence.join("report.json")).expect("the report is removed");
    let unread = lane.derive("rc11", None).expect_err("no report to compare");
    let head = format!("unreadable {}/report.json: ", evidence.display());
    assert!(unread.starts_with(&head), "{unread}");
    let refusing = "echo 'judge-rc11: the evidence holds no identity' >&2; exit 2\n";
    fs::write(lane.scratch.0.join("judge"), refusing).expect("the script");
    assert_eq!(
        lane.derive("rc11", None),
        Err(format!(
            "judge-rc11 derive --evidence={} --revision=abc123 ended with exit 2 and standard \
             error 'judge-rc11: the evidence holds no identity\\n'",
            evidence.display()
        ))
    );
}

/// The tools crate lies two levels below the top level of the checkout.
#[test]
fn every_checker_job_is_named_once_and_its_declaration_stands_in_the_checkout() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut jobs: Vec<OsString> = Vec::new();
    for checker in &CHECKERS {
        assert!(
            top.join(checker.declaration()).is_file(),
            "{}",
            checker.declaration()
        );
        assert_eq!(Checker::of(checker.job()), Some(checker));
        jobs.push(checker.job().into());
    }
    jobs.sort();
    jobs.dedup();
    assert_eq!(jobs.len(), CHECKERS.len());
    assert_eq!(Checker::of("workspace"), None);
}

/// A valid document of a judge's `derive` whose parse finds no room is a crash of the read,
/// which names the start and the reservation, and not a judge that printed no report and
/// receipt: under the thread's limit the reader is refused the one reservation of the
/// receipt's wide array, and with the limit lifted the same output derives the receipt. The
/// control is an output that is no JSON ahead of its wide array, which is the judge's own
/// crash under the limit, on no refused request, and without it.
#[test]
fn a_derived_document_whose_parse_finds_no_room_is_a_crash_of_the_read_and_no_other_document() {
    let pair = |first: &str| {
        format!(
            r#"{{"report": {{"code": 0}}, "receipt": {{"job": "genmc", "samples": {}}}}}"#,
            wide(first, "0")
        )
    };
    let lane = Lane::new("checker-no-room", pair("0").as_bytes(), r#"{"code": 0}"#);
    let derive = || lane.derive("genmc", None).map(|(_, reported)| reported);
    let evidence = lane.scratch.0.join("evidence");
    let fault = format!(
        "judge-genmc derive --evidence={} --revision=abc123 --profile=pr printed an output whose read found no room: {}",
        evidence.display(),
        no_room(&pair("0"))
    );
    assert_eq!(refusals(|| limited(ROOM, derive)), (Err(fault), 1));
    assert_eq!(derive(), Ok(true));

    let lane = Lane::new("checker-no-room-blamed", pair("NaN").as_bytes(), "{}");
    let derive = || lane.derive("genmc", None).map(|(_, reported)| reported);
    let blamed = Err(
        "judge-genmc derive printed no report and receipt: holds NaN, which is no JSON value"
            .to_owned(),
    );
    assert_eq!(refusals(|| limited(ROOM, derive)), (blamed.clone(), 0));
    assert_eq!(derive(), blamed);
}
