//! Each case of a start runs a script with `/bin/sh` in the supervisor's place, so the words
//! the supervisor receives and the ends it reports are the case's own. The case of the address
//! space bound runs the child in a process of its own, since the bound stays with its process.

use std::cell::RefCell;
use std::ffi::OsString;
use std::fs;
use std::num::NonZeroU32;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use super::{JUDGE, READ, Reading, Started, is_child, judged, receipt_digest, serve_child};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::verify_receipts::aggregate::Children;
use crate::verify_receipts::checker::{Checker, Run};
use crate::verify_receipts::credit::Refused;
use crate::verify_receipts::fault::Fault;
use crate::verify_receipts::rejudge::LaneJudges;
use crate::verify_receipts::shapes::Expected;
use crate::verify_receipts::shared::Crash;
use crate::verify_receipts::starts::{AT_CLOSE, Limit, REJUDGE, SLACK, Starts};

const ROLE: &str = "KESTRIKE_CHILD_ROLE";
const BRIEF: Limit = Limit::new(NonZeroU32::new(7).unwrap(), REJUDGE.bytes());

/// Judges that no case of this file reaches.
struct Unreached;

impl LaneJudges for Unreached {
    fn malformed_records(&self) -> Result<Vec<Refused>, Fault> {
        unreachable!("no case judges a lane's catalog")
    }

    fn derive(
        &self,
        _: &Checker,
        _: Option<&Text>,
        _: &Path,
        _: &Text,
        _: &Run,
    ) -> Result<(Value, bool), Crash> {
        unreachable!("no case derives a checker's receipt")
    }

    fn credit(
        &self,
        _: &Value,
        _: &Text,
        _: Option<&Text>,
        _: &Text,
        _: &Path,
    ) -> Result<Vec<Refused>, Fault> {
        unreachable!("no case credits a lane")
    }
}

/// `stand_in` starts `/bin/sh` on a script of `body` where a start would launch the supervisor.
fn stand_in(scratch: &Scratch, body: &str) -> Starts {
    let script = scratch.0.join("supervisor");
    fs::write(&script, body).unwrap();
    Starts::of(Path::new("/bin/sh"), &script)
}

fn started<T>(starts: &Starts, call: impl FnOnce(&mut Started<'_>) -> T) -> T {
    let [revision, run, attempt] = ["r1", "77", "2"].map(|text| Value::String(text.into()));
    let expected = Expected {
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    call(&mut Started::new(starts, expected).unwrap())
}

/// The reading of an event that leaves the barrier lane out.
const UNSELECTED: Reading = Reading {
    selected: false,
    judge: false,
};

fn read(starts: &Starts, evidence: &Path) -> Result<String, String> {
    started(starts, |children| {
        children.read(evidence, UNSELECTED, BRIEF)
    })
    .map(|value| json::line(&value))
    .map_err(|crash| crash.to_string())
}

#[test]
fn a_start_names_the_child_s_word_the_artifact_and_the_expected_run() {
    let scratch = Scratch::new("children");
    let starts = stand_in(
        &scratch,
        "printf '{\"value\": \"'; printf '[%s]' \"$@\"; printf '\"}'\n",
    );
    let evidence = scratch.0.join("evidence-x-77-2");
    let limits = "[bounded-start][--seconds][7][--bytes][67108864][--][verify-receipts-child]";
    let path = evidence.display();
    assert_eq!(
        read(&starts, &evidence).unwrap(),
        format!(r#""{limits}[read-artifact][{path}][r1][unselected][classify]""#)
    );
    let judging = Reading {
        selected: true,
        judge: true,
    };
    let read = started(&starts, |children| children.read(&evidence, judging, BRIEF));
    assert_eq!(
        json::line(&read.unwrap()),
        format!(r#""{limits}[read-artifact][{path}][r1][selected][judge]""#)
    );
    let Value::Object(receipt) = json::parse(r#"{"job": "x", "executions": 3}"#).unwrap() else {
        panic!("no receipt");
    };
    let digest = python::hexdigest(br#"{"executions":3,"job":"x"}"#);
    let judged = started(&starts, |children| {
        children.judge(&receipt, &evidence, BRIEF)
    })
    .unwrap();
    assert_eq!(
        json::line(&judged),
        format!(r#""{limits}[judge-lane][{path}][r1][77][2][{digest}]""#)
    );
}

#[test]
fn a_child_that_was_stopped_or_printed_no_result_is_a_crash_with_the_reason() {
    let scratch = Scratch::new("children");
    let evidence = scratch.0.join("evidence-x-77-2");
    let stopped = |reason: &str| format!("echo 'bounded-start: {reason}' >&2; exit 125\n");
    let cases = [
        (
            stopped("the limit of 7 seconds passed"),
            "reading evidence-x-77-2 ran past 7 s".to_owned(),
        ),
        (
            stopped("standard output passed 67108864 bytes"),
            "reading evidence-x-77-2 returned more than 67108864 bytes".to_owned(),
        ),
        (
            "printf '{\"fault\": \"KeyError: sites\"}'; exit 1\n".to_owned(),
            "reading evidence-x-77-2 failed: KeyError: sites".to_owned(),
        ),
        (
            "printf 'no document'; exit 3\n".to_owned(),
            "reading evidence-x-77-2 ended with wait status 768 and no result".to_owned(),
        ),
    ];
    for (body, wanted) in cases {
        let starts = stand_in(&scratch, &body);
        assert_eq!(read(&starts, &evidence).unwrap_err(), wanted, "{body}");
    }
    // A stop for another reason, and a limit other than the start's own, keep the start's words.
    for reason in ["took signal 15", "the limit of 8 seconds passed"] {
        let starts = stand_in(&scratch, &stopped(reason));
        let crash = read(&starts, &evidence).unwrap_err();
        assert!(
            crash.starts_with(
                "reading evidence-x-77-2 returned no result: verify-receipts-child read-artifact "
            ) && crash.ends_with(&format!(" was stopped: {reason}")),
            "{crash}"
        );
    }
}

/// A start that ran past its wait is a child past its limit, whether its supervisor ended at the
/// close of its standard input or at the SIGKILL. A supervisor left unreaped keeps the start's
/// words.
#[test]
fn a_start_past_its_wait_is_a_child_past_its_limit_however_its_supervisor_ended() {
    let slack = SLACK.as_secs();
    let late = format!("x ran past its 7 s and its supervisor past {slack} s more");
    let crash = |tail: &str| {
        let start = Crash::new(Text::from(format!("{late}{tail}")));
        super::stopped(&"reading e".into(), BRIEF, &start)
            .sentence()
            .to_string()
    };
    let killed = format!("; its supervisor ended at a SIGKILL {slack} s behind that close");
    for tail in [AT_CLOSE, killed.as_str()] {
        assert_eq!(crash(tail), "reading e ran past 7 s", "{tail}");
    }
    let unreaped = "; its supervisor is unreaped 5 s behind a SIGKILL";
    let kept = format!("reading e returned no result: {late}{unreaped}");
    assert_eq!(crash(unreaped), kept.as_str());
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

#[test]
fn a_judging_child_judges_the_receipt_the_aggregate_read_and_no_other() {
    let scratch = Scratch::new("children");
    let evidence = scratch.0.join("evidence-quint-77-2");
    fs::create_dir(&evidence).unwrap();
    let saved = r#"{"module": null, "job": "quint"}"#;
    fs::write(evidence.join("receipt.json"), saved).unwrap();
    fs::create_dir_all(scratch.0.join("scripts")).unwrap();
    fs::write(
        scratch.0.join("scripts/test-inventory.json"),
        r#"{"qualified": {}}"#,
    )
    .unwrap();
    let starts = Starts::of(Path::new("/bin/false"), &scratch.0);
    let path = evidence.to_str().unwrap();
    let judge = |digest: &str| {
        let words = words(&[JUDGE, path, "r1", "77", "2", digest]);
        judged(&scratch.0, &words, &starts, &Unreached)
            .map(|value| json::line(&value))
            .map_err(|fault| fault.to_string())
    };
    let digest = receipt_digest(&json::parse(saved).unwrap());
    assert_eq!(
        digest,
        python::hexdigest(br#"{"job":"quint","module":null}"#)
    );
    let refusals = judge(&digest).unwrap();
    assert!(
        refusals.starts_with(r#"[{"code": "saved-join-only", "record": null, "#),
        "{refusals}"
    );
    fs::write(
        evidence.join("receipt.json"),
        r#"{"module": null, "job": "quint", "executions": 9}"#,
    )
    .unwrap();
    assert_eq!(
        judge(&digest).unwrap_err(),
        "Crash: receipt.json holds another receipt than the aggregate read"
    );
    fs::remove_file(evidence.join("receipt.json")).unwrap();
    assert!(
        judge(&digest)
            .unwrap_err()
            .starts_with("Crash: unreadable ")
    );
    // A word with another count of words behind it is a fault of the child.
    for short in [
        &[READ, path][..],
        &[JUDGE, path, "r1", "77", "2"],
        &[READ, path, "r1"],
        &[READ, path, "r1", "unselected", "classify", "more"],
    ] {
        let fault = judged(&scratch.0, &words(short), &starts, &Unreached).unwrap_err();
        assert!(
            fault.to_string().starts_with("ValueError: the word "),
            "{fault}"
        );
    }
    // A reading child takes the two words of a reading and no other.
    for (selected, judge) in [
        ("selected", "scan"),
        ("yes", "judge"),
        ("classify", "selected"),
        ("", ""),
    ] {
        let unnamed = words(&[READ, path, "r1", selected, judge]);
        assert_eq!(
            judged(&scratch.0, &unnamed, &starts, &Unreached)
                .unwrap_err()
                .to_string(),
            "ValueError: the word read-artifact names no reading of an artifact",
            "{selected} {judge}"
        );
    }
    assert!(is_child(&words(&[READ])) && is_child(&words(&[JUDGE, "x"])));
    for other in [
        &[][..],
        &["aggregate"],
        &["--evidence", READ],
        &["read-artifacts"],
    ] {
        assert!(!is_child(&words(other)), "{other:?}");
    }
}

#[derive(Default)]
struct Noted(RefCell<Vec<String>>);

impl LaneJudges for Noted {
    fn malformed_records(&self) -> Result<Vec<Refused>, Fault> {
        Ok(Vec::new())
    }

    fn derive(
        &self,
        _: &Checker,
        _: Option<&Text>,
        _: &Path,
        _: &Text,
        _: &Run,
    ) -> Result<(Value, bool), Crash> {
        self.0.borrow_mut().push("derive".to_owned());
        Ok((json::parse(r#"{"job": "rc11"}"#).unwrap(), true))
    }

    fn credit(
        &self,
        receipt: &Value,
        _: &Text,
        _: Option<&Text>,
        _: &Text,
        _: &Path,
    ) -> Result<Vec<Refused>, Fault> {
        let Value::Object(receipt) = receipt else {
            panic!("credit is given {receipt:?}");
        };
        let ci = receipt.get("ci").map_or("none".to_owned(), json::line);
        self.0.borrow_mut().push(format!("credit under ci {ci}"));
        Ok(Vec::new())
    }
}

#[test]
fn a_judging_child_refuses_a_receipt_of_no_receipt_s_shape_ahead_of_every_judge() {
    let scratch = Scratch::new("children");
    let evidence = scratch.0.join("evidence-rc11-77-2");
    fs::create_dir(&evidence).unwrap();
    fs::create_dir_all(scratch.0.join("scripts")).unwrap();
    fs::write(
        scratch.0.join("scripts/test-inventory.json"),
        r#"{"qualified": {}}"#,
    )
    .unwrap();
    let starts = Starts::of(Path::new("/bin/false"), &scratch.0);
    let path = evidence.to_str().unwrap();
    let judge = |saved: &str| {
        fs::write(evidence.join("receipt.json"), saved).unwrap();
        let digest = receipt_digest(&json::parse(saved).unwrap());
        let words = words(&[JUDGE, path, "r1", "77", "2", &digest]);
        let judges = Noted::default();
        let refusals = judged(&scratch.0, &words, &starts, &judges)
            .map(|value| json::line(&value))
            .map_err(|fault| fault.to_string());
        (refusals, judges.0.take())
    };
    let shaped = r#"{"job": "rc11", "module": null, "ci": {"GITHUB_RUN_ID": "77"}}"#;
    let (refusals, calls) = judge(shaped);
    assert_eq!(
        refusals.unwrap(),
        r#"[{"code": "unbound-input", "record": null, "reason": "the receipt differs from the receipt derived from the evidence", "more": 0}]"#
    );
    assert_eq!(
        calls,
        ["derive", r#"credit under ci {"GITHUB_RUN_ID": "77"}"#]
    );
    for (saved, gap) in [
        (
            r#"{"job": "rc11", "ci": ["77"]}"#,
            "the receipt's ci is list, not dict",
        ),
        (
            r#"{"job": "rc11", "ci": {"GITHUB_RUN_ID": 77}}"#,
            "the receipt's ci holds a value that is no string or null",
        ),
        (
            r#"{"job": "rc11", "module": 7}"#,
            "the receipt's module is int, not str or NoneType",
        ),
        (
            r#"{"job": "rc11", "executed": ["a::one", 1]}"#,
            "the receipt's executed names hold a value that is no string",
        ),
        (
            r#"{"job": "rc11", "ci": {"GITHUB_RUN_ID": "77"}, "host": {}}"#,
            "the receipt names a host run beside a CI run, attempt or job",
        ),
        (r#"{"job": ""}"#, "the receipt names no job"),
        (r#"["rc11"]"#, "receipt.json holds list, no JSON object"),
    ] {
        let (refusals, calls) = judge(saved);
        assert_eq!(refusals, Err(format!("Crash: {gap}")), "{saved}");
        assert_eq!(calls, [] as [&str; 0], "{saved}");
    }
    // The digest comparison stands ahead of the shape check: a receipt that fails both, under
    // the digest of the shaped receipt, is refused as another receipt.
    fs::write(
        evidence.join("receipt.json"),
        r#"{"job": "rc11", "ci": ["77"]}"#,
    )
    .unwrap();
    let digest = receipt_digest(&json::parse(shaped).unwrap());
    let other = words(&[JUDGE, path, "r1", "77", "2", &digest]);
    let judges = Noted::default();
    let fault = judged(&scratch.0, &other, &starts, &judges).unwrap_err();
    assert_eq!(
        fault.to_string(),
        "Crash: receipt.json holds another receipt than the aggregate read"
    );
    assert_eq!(judges.0.take(), [] as [&str; 0]);
}

fn role_args() -> [String; 3] {
    [
        "--exact".to_owned(),
        "verify_receipts::children::tests::role_of_a_reading_child".to_owned(),
        "--test-threads=1".to_owned(),
    ]
}

/// The role runs when this executable is started with `role_args` and `ROLE`, the scratch
/// directory: it serves a reading child and notes the bound it then runs under.
#[test]
fn role_of_a_reading_child() {
    let started: Vec<String> = std::env::args().skip(1).collect();
    let Some(scratch) = std::env::var_os(ROLE).filter(|_| started == role_args()) else {
        return;
    };
    let scratch = Path::new(&scratch);
    let evidence = scratch.join("evidence-x-77-2");
    let starts = Starts::of(Path::new("/bin/false"), scratch);
    let mut out = Vec::new();
    let words = [
        OsString::from(READ),
        evidence.into_os_string(),
        "r1".into(),
        "unselected".into(),
        "classify".into(),
    ];
    let code = serve_child(scratch, &words, &starts, &Unreached, &mut out);
    fs::write(scratch.join("document"), out).unwrap();
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the one `rlimit` that `limit` names.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_AS, &raw mut limit) },
        0
    );
    let refused = Vec::<u8>::new().try_reserve_exact(8 << 30).is_err();
    let granted = Vec::<u8>::new().try_reserve_exact(1 << 30).is_ok();
    let bounded = limit.rlim_cur != libc::RLIM_INFINITY && limit.rlim_cur >= 4 << 30;
    fs::write(
        scratch.join("bound"),
        format!("exit {code}, bounded {bounded}, 8 GiB refused {refused}, 1 GiB granted {granted}"),
    )
    .unwrap();
}

#[test]
fn a_child_bounds_its_address_space_and_prints_one_document() {
    let scratch = Scratch::new("children");
    fs::create_dir(scratch.0.join("evidence-x-77-2")).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(role_args()).env(ROLE, &scratch.0);
    let output = crate::restart::bounded(command, Duration::from_secs(120));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(
        fs::read_to_string(scratch.0.join("document")).unwrap(),
        "{\"value\": {\"unread\": true}}\n"
    );
    assert_eq!(
        fs::read_to_string(scratch.0.join("bound")).unwrap(),
        "exit 0, bounded true, 8 GiB refused true, 1 GiB granted true"
    );
}

fn strict_args() -> [String; 3] {
    [
        "--exact".to_owned(),
        "verify_receipts::children::tests::role_of_a_child_under_a_soft_limit".to_owned(),
        "--test-threads=1".to_owned(),
    ]
}

fn address_space() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the one `rlimit` that `limit` names.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_AS, &raw mut limit) },
        0
    );
    limit
}

#[test]
fn role_of_a_child_under_a_soft_limit() {
    let started: Vec<String> = std::env::args().skip(1).collect();
    let Some(scratch) = std::env::var_os(ROLE).filter(|_| started == strict_args()) else {
        return;
    };
    let scratch = Path::new(&scratch);
    let statm = fs::read_to_string("/proc/self/statm").unwrap();
    let pages: u64 = statm.split(' ').next().unwrap().parse().unwrap();
    // SAFETY: `_SC_PAGESIZE` is a valid `sysconf` selector passed by value.
    let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap();
    let inherited = pages * page + (1 << 30);
    let mut limit = address_space();
    assert!(inherited < limit.rlim_max);
    limit.rlim_cur = inherited;
    // SAFETY: `setrlimit` reads the one initialized `rlimit` that `limit` names.
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_AS, &raw const limit) },
        0
    );
    let words = [
        OsString::from(READ),
        scratch.join("evidence-x-77-2").into_os_string(),
        "r1".into(),
        "unselected".into(),
        "classify".into(),
    ];
    let starts = Starts::of(Path::new("/bin/false"), scratch);
    let code = serve_child(scratch, &words, &starts, &Unreached, &mut Vec::new());
    let kept = address_space().rlim_cur == inherited;
    let refused = Vec::<u8>::new().try_reserve_exact(2 << 30).is_err();
    let noted = format!("exit {code}, soft limit kept {kept}, 2 GiB refused {refused}");
    fs::write(scratch.join("soft"), noted).unwrap();
}

#[test]
fn a_child_keeps_a_soft_limit_below_its_own_bound() {
    let scratch = Scratch::new("children");
    fs::create_dir(scratch.0.join("evidence-x-77-2")).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(strict_args()).env(ROLE, &scratch.0);
    let output = crate::restart::bounded(command, Duration::from_secs(120));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(
        fs::read_to_string(scratch.0.join("soft")).unwrap(),
        "exit 0, soft limit kept true, 2 GiB refused true"
    );
}
