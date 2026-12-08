//! Each case plants the inputs a rule refuses beside the one it takes, so a rule that stopped
//! refusing fails here.

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::workspace::{
    GATE, Job, bound_bytes, bound_within, contract_passed, raw_gaps, structure_gaps,
};
use crate::json::{self, Integer, Text, Value};
use crate::paths::tests::Scratch;
use crate::python;

fn parsed(text: &str) -> Value {
    json::parse(text).expect("the case's JSON")
}

fn binding(name: &str, bytes: &[u8]) -> Value {
    parsed(&format!(r#"{{"{name}": "{}"}}"#, python::hexdigest(bytes)))
}

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that outlives the call, which keeps no pointer.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
}

#[test]
fn only_the_bytes_a_receipt_binds_are_read() {
    let scratch = Scratch::new("bound-bytes");
    let evidence = scratch.0.as_path();
    let bytes = b"test protocol::contract ... ok\n";
    fs::write(evidence.join("contract.txt"), bytes).unwrap();
    let inputs = binding("contract.txt", bytes);
    let read = |inputs: &Value, name: &str| bound_bytes(evidence, inputs, name).unwrap();
    assert_eq!(read(&inputs, "contract.txt").as_deref(), Some(&bytes[..]));

    assert_eq!(read(&inputs, "absent.txt"), None);
    assert_eq!(read(&parsed("{}"), "contract.txt"), None);
    assert_eq!(
        read(&binding("contract.txt", b"other"), "contract.txt"),
        None
    );
    let upper = python::hexdigest(bytes).to_uppercase();
    let shouted = parsed(&format!(r#"{{"contract.txt": "{upper}"}}"#));
    assert_eq!(read(&shouted, "contract.txt"), None);
    assert_eq!(
        read(&parsed(r#"{"contract.txt": 7}"#), "contract.txt"),
        None
    );

    fs::create_dir(evidence.join("held")).unwrap();
    assert_eq!(read(&binding("held", b""), "held"), None);
    symlink("contract.txt", evidence.join("linked.txt")).unwrap();
    assert_eq!(read(&binding("linked.txt", bytes), "linked.txt"), None);
    fifo(&evidence.join("pipe.txt"));
    assert_eq!(read(&binding("pipe.txt", b""), "pipe.txt"), None);

    fs::create_dir(evidence.join("inner")).unwrap();
    fs::write(evidence.join("inner/contract.txt"), bytes).unwrap();
    let inner = evidence.join("inner");
    for name in ["../contract.txt", "inner/contract.txt", "..", ""] {
        assert_eq!(bound_bytes(&inner, &binding(name, bytes), name), Ok(None));
    }

    let within = |limit: u64| bound_within(evidence, &inputs, "contract.txt", limit).unwrap();
    assert!(within(bytes.len() as u64).is_some());
    assert_eq!(within(bytes.len() as u64 - 1), None);

    let fault = bound_bytes(evidence, &parsed("[]"), "contract.txt").unwrap_err();
    assert_eq!(
        fault.to_string(),
        "AttributeError: 'list' object has no attribute 'get'"
    );
    assert_eq!(bound_bytes(evidence, &parsed("[]"), "absent.txt"), Ok(None));
}

#[test]
fn a_contract_output_without_the_case_s_passing_line_is_refused() {
    let scratch = Scratch::new("contract");
    let evidence = scratch.0.as_path();
    let case = "protocol::contract";
    let passed = |output: &[u8]| {
        fs::write(evidence.join("contract.txt"), output).unwrap();
        contract_passed(evidence, &binding("contract.txt", output), case).unwrap()
    };
    assert!(passed(b"test protocol::contract ... ok\n"));
    assert!(passed(b"running 1 test\ntest protocol::contract ... ok"));
    assert!(passed(b"\xff\ntest protocol::contract ... ok\n\xfe"));

    assert!(!passed(b"running 0 tests\n\ntest result: ok. 0 passed\n"));
    assert!(!passed(b"test protocol::contract ... FAILED\n"));
    assert!(!passed(b"test protocol::contract ... ok (cached)\n"));
    assert!(!passed(b"test protocol::contract_longer ... ok\n"));
    assert!(!passed(b"test protocol::contract ... ok\r\n"));
    assert!(!passed(b" test protocol::contract ... ok\n"));

    let output = b"test protocol::contract ... ok\n";
    fs::write(evidence.join("contract.txt"), output).unwrap();
    let unbound = binding("contract.txt", b"an earlier run");
    assert_eq!(contract_passed(evidence, &unbound, case), Ok(false));
    fs::remove_file(evidence.join("contract.txt")).unwrap();
    let inputs = binding("contract.txt", output);
    assert_eq!(contract_passed(evidence, &inputs, case), Ok(false));
}

fn gaps(receipt: &str) -> Vec<(&'static str, String)> {
    raw_gaps(&parsed(receipt))
        .unwrap()
        .into_iter()
        .map(|(code, reason)| (code, json::line(&reason)))
        .collect()
}

#[test]
fn a_saved_selection_is_refused_by_its_first_gap() {
    let credited = r#""report": {"credited": true, "reason": null, "differs": []}"#;
    let clean = format!(r#"{{"selection": {{"unbound": [], {credited}}}}}"#);
    assert_eq!(gaps(&clean), []);

    let unbound = |value: &str| gaps(&format!(r#"{{"selection": {{"unbound": {value}}}}}"#));
    assert_eq!(
        unbound(r#"["no list.txt", {"exit": "x"}]"#),
        [
            ("unbound-input", r#""no list.txt""#.to_owned()),
            ("unbound-input", r#""{'exit': 'x'}""#.to_owned()),
        ]
    );
    assert_eq!(
        unbound(r#""a text""#),
        [("unbound-input", r#""a text""#.into())]
    );
    assert_eq!(unbound("7"), [("unbound-input", r#""7""#.into())]);
    assert_eq!(unbound("true"), [("unbound-input", r#""True""#.into())]);
    let refused_too = r#"{"selection": {"unbound": ["x"], "report": {"credited": false}}}"#;
    assert_eq!(gaps(refused_too), [("unbound-input", r#""x""#.into())]);

    let unsaved = (
        "selection-refused",
        r#""the saved report.json is not credited""#.to_owned(),
    );
    for receipt in [
        "{}",
        r#"{"selection": null}"#,
        r#"{"selection": {"report": ["credited"]}}"#,
        r#"{"selection": {"unbound": [], "report": {"credited": 0, "reason": ""}}}"#,
    ] {
        assert_eq!(gaps(receipt), std::slice::from_ref(&unsaved), "{receipt}");
    }
    let reasoned = r#"{"selection": {"report": {"credited": false, "reason": ["two", 2]}}}"#;
    assert_eq!(
        gaps(reasoned),
        [("selection-refused", r#"["two", 2]"#.to_owned())]
    );

    let differing = |reason: &str| {
        gaps(&format!(
            r#"{{"selection": {{"reason": {reason}, "report": {{"credited": true, "differs": ["code", "rows"]}}}}}}"#
        ))
    };
    let head = "report.json differs from the selection judged again from the raw evidence in ['code', 'rows']: ";
    assert_eq!(
        differing("null"),
        [(
            "raw-selection-mismatch",
            format!(r#""{head}the judgment credits the run""#)
        )]
    );
    assert_eq!(
        differing(r#""a row ran no test""#),
        [(
            "raw-selection-mismatch",
            format!(r#""{head}a row ran no test""#)
        )]
    );

    let fault = raw_gaps(&parsed("[]")).unwrap_err();
    assert_eq!(fault.class(), "AttributeError");
}

#[test]
fn a_job_outside_the_gate_or_short_of_its_structure_is_refused() {
    let name = Text::from("miri");
    let needs = [Text::from("workspace"), Text::from("miri")];
    let whole = |digits: &str| Integer::from_digits(false, digits).unwrap();
    let budget = whole("50");
    let judged = |timeout: Option<&str>, upload: bool, credit: bool| {
        let timeout = timeout.map(whole);
        let job = Job {
            timeout: timeout.as_ref(),
            budget: &budget,
            upload,
            credit,
        };
        let gaps = structure_gaps(&name, job, &needs).unwrap();
        gaps.iter().map(Text::to_string).collect::<Vec<_>>()
    };
    assert_eq!(judged(Some("60"), true, true), [""; 0]);
    assert_eq!(judged(Some("61"), true, true), [""; 0]);
    let short = "job miri needs timeout-minutes at least 60";
    assert_eq!(judged(Some("59"), true, true), [short]);
    assert_eq!(judged(None, true, true), [short]);
    let upload = "job miri lacks an evidence upload with if: always() and if-no-files-found: error";
    let credit = "job miri lacks a verify-receipts.py credit step under if: always()";
    assert_eq!(judged(Some("60"), false, true), [upload]);
    assert_eq!(judged(Some("60"), true, false), [credit]);
    assert_eq!(judged(None, false, false), [short, upload, credit]);

    let job = Job {
        timeout: None,
        budget: &budget,
        upload: false,
        credit: false,
    };
    let outside = structure_gaps(&Text::from("asan"), job, &needs).unwrap();
    assert_eq!(GATE, "rust-gate");
    assert_eq!(
        outside.iter().map(Text::to_string).collect::<Vec<_>>(),
        ["job asan is outside rust-gate's needs ['workspace', 'miri']"]
    );

    let widest = whole(&"9".repeat(json::MAX_INTEGER_DIGITS));
    let wide = Job {
        timeout: Some(&widest),
        budget: &widest,
        upload: true,
        credit: true,
    };
    let fault = structure_gaps(&name, wide, &needs).unwrap_err();
    assert_eq!(
        fault.to_string(),
        "ValueError: the timeout floor of job miri holds more than 4300 digits"
    );
}
