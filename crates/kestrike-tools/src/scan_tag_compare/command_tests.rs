//! The tests run commands on evidence generated from committed fixtures in a scratch checkout. The
//! checkout contains the receipt-bound inputs and the test case's declaration. The tests inspect
//! each command's output streams, files and exit status.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};

use super::command::command;
use super::run::{BARRIER_SCRIPT, COMMITTED, DECLARATION, JUDGES, LIMITS, load_declaration};
use super::walk_tests::fixture;
use crate::fixtures::tests::script;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::scan_barriers::End as Stop;
use crate::scan_barriers::test_support::{Planted, Shape, elf};

const CALLER: &str =
    "net::tag_compare_tests::the_tag_callers_decide_equal_tags_and_every_mismatch_position";

fn made(directory: &Path) {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .unwrap();
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn declaration() -> Value {
    let text = fs::read_to_string(checkout().join(DECLARATION)).unwrap();
    let Value::Object(mut declared) = json::parse(&text).unwrap() else {
        panic!("the declaration is an object")
    };
    let Some(Value::Object(callees)) = declared.get_mut("callees") else {
        panic!("the declaration maps its callees")
    };
    for name in ["tcx::accepted", "tcx::rejected"] {
        callees.insert(name, Value::Integer(0u64.into()));
    }
    Value::Object(declared)
}

/// `top` copies the other `COMMITTED` files, and `BARRIER_SCRIPT` where the checkout holds it, into
/// the scratch checkout and writes `declared` as JSON at `DECLARATION`.
fn top(scratch: &Scratch, declared: &Value) -> PathBuf {
    let top = scratch.0.join("top");
    for name in COMMITTED {
        let to = top.join(name);
        made(to.parent().unwrap());
        if name != DECLARATION {
            fs::copy(checkout().join(name), &to).unwrap();
        }
    }
    fs::write(top.join(DECLARATION), json::text(declared)).unwrap();
    if checkout().join(BARRIER_SCRIPT).is_file() {
        fs::copy(checkout().join(BARRIER_SCRIPT), top.join(BARRIER_SCRIPT)).unwrap();
    }
    top
}

fn identity() -> Object {
    let text = r#"{"revision": "abc", "ci": {"GITHUB_RUN_ID": "1"}, "executable": "x",
        "sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
        "profile": "release", "cargo_profile": {"opt_level": "3", "debug_assertions": false, "test": true},
        "lto": "false", "codegen_units": "16",
        "profile_env": {"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16", "CARGO_PROFILE_RELEASE_LTO": "false"},
        "rustflags": "-C symbol-mangling-version=v0", "target_features": ["neon"], "native_build": ["- pin"]}"#;
    let Value::Object(record) = json::parse(text).unwrap() else {
        panic!("the identity is an object")
    };
    record
}

fn extents(machine: &str, decision: &str, control: &str) -> Value {
    let site = |name: &str| {
        let mut site = Object::new();
        site.insert("address", Value::String("0x0".into()));
        site.insert("size", Value::Integer(4u64.into()));
        site.insert("disassembly", Value::String(fixture(name)));
        Value::Object(site)
    };
    let mut sites = Object::new();
    sites.insert("tag-decision", site(decision));
    sites.insert("early-return-control", site(control));
    let mut extents = Object::new();
    extents.insert("machine", Value::String(machine.into()));
    extents.insert("sha256", Value::String("d".repeat(64).into()));
    extents.insert("objdump", Value::Object(Object::new()));
    extents.insert("sites", Value::Object(sites));
    Value::Object(extents)
}

fn callers(evidence: &Path, names: &[&str], code: &str, passed: usize) {
    let mut text: String = names
        .iter()
        .map(|name| format!("test {name} ... ok\n"))
        .collect();
    text.push_str(&format!(
        "\ntest result: ok. {passed} passed; 0 failed; 0 ignored; 0 measured\n"
    ));
    fs::write(evidence.join("callers.txt"), text).unwrap();
    fs::write(evidence.join("exit.txt"), format!("{code}\n")).unwrap();
}

fn evidence(scratch: &Scratch, extents: &Value, identity: &Object) -> PathBuf {
    let evidence = scratch.0.join("evidence");
    made(&evidence);
    fs::write(evidence.join("extents.json"), json::text(extents)).unwrap();
    fs::write(
        evidence.join("identity.json"),
        json::text(&Value::Object(identity.clone())),
    )
    .unwrap();
    fs::write(evidence.join("pins.txt"), "- pin\n").unwrap();
    callers(&evidence, &[CALLER], "0", 1);
    evidence
}

struct Ran {
    code: u8,
    out: String,
    err: String,
}

fn environ(extra: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    let mut environ: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| {
            let name = name.as_encoded_bytes();
            !name.starts_with(b"CARGO_PROFILE_") && !name.starts_with(b"GITHUB_")
        })
        .collect();
    environ.extend(
        extra
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into())),
    );
    environ
}

fn ran(top: &Path, args: &[&dyn AsRef<OsStr>], extra: &[(&str, &str)]) -> Ran {
    let args: Vec<OsString> = args.iter().map(|arg| arg.as_ref().to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(top, &args, &environ(extra), &mut out, &mut err);
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

fn read(path: &Path) -> Object {
    let Value::Object(object) = json::parse(&fs::read_to_string(path).unwrap()).unwrap() else {
        panic!("{path:?} holds an object")
    };
    object
}

fn text_of(object: &Object, key: &str) -> String {
    match object.get(key) {
        Some(Value::String(text)) => text.to_string(),
        other => panic!("{key}: {other:?}"),
    }
}

fn judged(top: &Path, evidence: &Path, revision: &str) -> Ran {
    ran(
        top,
        &[&"judge", &"--evidence", &evidence, &"--revision", &revision],
        &[],
    )
}

#[test]
fn an_identity_gap_quotes_an_unassigned_code_point_as_python_3_9_does() {
    let scratch = Scratch::new("tag-unassigned");
    let top = top(&scratch, &declaration());
    let made = extents("aarch64", "aarch64-decision", "aarch64-early-return");
    let mut bound = identity();
    bound.insert("revision", Value::String("\u{378}".into()));
    let evidence = evidence(&scratch, &made, &bound);
    let run = judged(&top, &evidence, "abc");
    let gap = "the identity binds revision '\\u0378', the judgment is for 'abc'";
    assert_eq!(run.code, 2, "{}", run.err);
    assert!(run.err.contains(gap), "{}", run.err);
    assert!(text_of(&read(&evidence.join("report.json")), "reason").contains(gap));
    assert!(text_of(&read(&evidence.join("receipt.json")), "detail").contains(gap));
}

#[test]
fn a_run_credits_where_the_decision_passes_and_the_control_is_flagged_on_both_targets() {
    for machine in ["x86-64", "aarch64"] {
        let scratch = Scratch::new("tag-credit");
        let top = top(&scratch, &declaration());
        let made = extents(
            machine,
            &format!("{machine}-decision"),
            &format!("{machine}-early-return"),
        );
        let evidence = evidence(&scratch, &made, &identity());
        let run = judged(&top, &evidence, "abc");
        assert_eq!(run.code, 0, "{machine}: {}", run.err);
        let lines: Vec<&str> = run.err.lines().collect();
        assert_eq!(
            lines[0],
            "scan-tag-compare: tag-decision: pass, expected pass"
        );
        assert!(
            lines[1]
                .starts_with("scan-tag-compare: early-return-control: flagged, expected control (")
                && lines[1].contains("falsifier: a branch on a partial comparison"),
            "{machine}: {}",
            run.err
        );
        assert_eq!(lines.len(), 2, "{machine}: {}", run.err);
        let report = read(&evidence.join("report.json"));
        assert_eq!(
            report.get("credited"),
            Some(&Value::Bool(true)),
            "{machine}"
        );
        let receipt = read(&evidence.join("receipt.json"));
        assert_eq!(text_of(&receipt, "job"), format!("tag-compare-{machine}"));
        assert_eq!(text_of(&receipt, "completion"), "completed");
        assert_eq!(
            receipt.get("executed"),
            Some(&json::parse(r#"["early-return-control", "tag-decision"]"#).unwrap())
        );
        let Some(Value::Object(tool)) = receipt.get("tool") else {
            panic!("the receipt names its tool")
        };
        let Some(Value::Object(judges)) = tool.get("judges") else {
            panic!("the receipt names its judges")
        };
        let named: Vec<(String, String)> = judges
            .iter()
            .map(|(name, digest)| (name.to_string(), json::text(digest)))
            .collect();
        let built: Vec<(String, String)> = JUDGES
            .iter()
            .map(|name| {
                let digest = crate::judges::digest(name).unwrap();
                ((*name).to_owned(), format!("\"{digest}\""))
            })
            .collect();
        assert_eq!(named, built);
        let Some(Value::Object(inputs)) = receipt.get("inputs") else {
            panic!("the receipt binds its inputs")
        };
        let mut keys: Vec<String> = inputs.iter().map(|(name, _)| name.to_string()).collect();
        keys.sort();
        let barriers = keys.iter().position(|key| key == BARRIER_SCRIPT);
        assert_eq!(
            barriers.is_some(),
            checkout().join(BARRIER_SCRIPT).is_file()
        );
        keys.retain(|key| key != BARRIER_SCRIPT);
        assert_eq!(
            keys,
            [
                "callers.txt",
                "exit.txt",
                "extents.json",
                "identity.json",
                "pins.txt",
                "report.json",
                "scripts/test-inventory.json",
                "scripts/test-registry.json",
                "verification/obligations.json",
                "verification/tag-compare/expected.json",
            ]
        );
        let digest = crate::python::hexdigest(&fs::read(evidence.join("report.json")).unwrap());
        assert_eq!(
            inputs.get("report.json"),
            Some(&Value::String(digest.into()))
        );
    }
}

#[test]
fn a_control_that_passes_or_an_unfolded_decision_is_off_its_expectation() {
    for (decision, control, off) in [
        (
            "aarch64-decision",
            "aarch64-decision",
            "early-return-control pass, expected control",
        ),
        (
            "aarch64-unfolded",
            "aarch64-early-return",
            "tag-decision flagged, expected pass",
        ),
    ] {
        let scratch = Scratch::new("tag-off");
        let top = top(&scratch, &declaration());
        let evidence = evidence(
            &scratch,
            &extents("aarch64", decision, control),
            &identity(),
        );
        let run = judged(&top, &evidence, "abc");
        assert_eq!(run.code, 1, "{}", run.err);
        let report = read(&evidence.join("report.json"));
        assert_eq!(report.get("credited"), Some(&Value::Bool(false)));
        assert!(text_of(&report, "reason").contains(off), "{report:?}");
        let receipt = read(&evidence.join("receipt.json"));
        assert_eq!(text_of(&receipt, "completion"), "completed");
        assert_eq!(receipt.get("executed"), Some(&Value::Array(Vec::new())));
    }
}

#[test]
fn an_identity_gap_refuses_the_run_before_any_site_is_judged() {
    let cases: [(&str, &str, &str); 9] = [
        ("the identity lacks lto", "lto", r#""""#),
        ("not the release profile", "profile", r#""test""#),
        (
            "debug_assertions off",
            "cargo_profile",
            r#"{"opt_level": "3", "debug_assertions": true}"#,
        ),
        (
            "pins CARGO_PROFILE_RELEASE_LTO=false",
            "profile_env",
            r#"{"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16"}"#,
        ),
        (
            "the identity binds '1' codegen units",
            "codegen_units",
            r#""1""#,
        ),
        (
            "CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16",
            "profile_env",
            r#"{"CARGO_PROFILE_RELEASE_LTO": "false"}"#,
        ),
        ("the executable is dddd", "sha256", r#""eeee""#),
        ("the identity lacks native_build", "native_build", "[]"),
        (
            "the identity binds revision 'abc', the judgment is for 'def'",
            "revision",
            r#""abc""#,
        ),
    ];
    for (reason, key, value) in cases {
        let scratch = Scratch::new("tag-identity");
        let top = top(&scratch, &declaration());
        let mut record = identity();
        record.insert(key, json::parse(value).unwrap());
        let made = extents("aarch64", "aarch64-decision", "aarch64-early-return");
        let evidence = evidence(&scratch, &made, &record);
        let revision = if key == "revision" { "def" } else { "abc" };
        let run = judged(&top, &evidence, revision);
        assert_eq!(run.code, 2, "{reason}: {}", run.err);
        let report = read(&evidence.join("report.json"));
        assert!(
            text_of(&report, "reason").contains(reason),
            "{reason}: {report:?}"
        );
        assert!(report.get("sites").is_none(), "{reason}");
        let receipt = read(&evidence.join("receipt.json"));
        assert_eq!(text_of(&receipt, "completion"), "tool failure", "{reason}");
    }
}

#[test]
fn the_callers_run_must_show_each_declared_caller_passing_once() {
    let other = format!("{CALLER}_other");
    type Recorded<'a> = Option<(&'a [&'a str], &'a str, usize)>;
    let cases: [(&str, Recorded); 4] = [
        ("no recorded callers' run: [Errno 2]", None),
        ("the callers exited 101", Some((&[CALLER], "101", 1))),
        ("does not report 1 passed", Some((&[CALLER], "0", 2))),
        ("no ok line for", Some((&[other.as_str()], "0", 1))),
    ];
    for (reason, run) in cases {
        let scratch = Scratch::new("tag-callers");
        let top = top(&scratch, &declaration());
        let made = extents("aarch64", "aarch64-decision", "aarch64-early-return");
        let evidence = evidence(&scratch, &made, &identity());
        match run {
            None => {
                fs::remove_file(evidence.join("exit.txt")).unwrap();
                fs::remove_file(evidence.join("callers.txt")).unwrap();
            }
            Some((names, code, passed)) => callers(&evidence, names, code, passed),
        }
        let run = judged(&top, &evidence, "abc");
        assert_eq!(run.code, 2, "{reason}");
        let report = read(&evidence.join("report.json"));
        assert!(
            text_of(&report, "reason").contains(reason),
            "{reason}: {report:?}"
        );
        assert!(report.get("sites").is_none());
    }
}

#[test]
fn derive_prints_the_judgment_a_judge_writes_and_writes_no_file() {
    let scratch = Scratch::new("tag-derive");
    let top = top(&scratch, &declaration());
    let made = extents("aarch64", "aarch64-decision", "aarch64-early-return");
    let evidence = evidence(&scratch, &made, &identity());
    let derived = ran(
        &top,
        &[&"derive", &"--evidence", &evidence, &"--revision", &"abc"],
        &[],
    );
    assert_eq!((derived.code, derived.err.as_str()), (0, ""));
    assert!(!evidence.join("report.json").exists());
    assert!(!evidence.join("receipt.json").exists());
    let Value::Object(document) = json::parse(&derived.out).unwrap() else {
        panic!("derive prints an object")
    };
    assert_eq!(judged(&top, &evidence, "abc").code, 0);
    let sorted = |value: &Value| json::indented_by_nonfinite(value, 2);
    let report = read(&evidence.join("report.json"));
    assert!(sorted(document.get("report").unwrap()) == sorted(&Value::Object(report)));
    let Some(Value::Object(mut receipt)) = document.get("receipt").cloned() else {
        panic!("derive prints the receipt")
    };
    let mut written = read(&evidence.join("receipt.json"));
    for receipt in [&mut receipt, &mut written] {
        let Some(Value::Object(inputs)) = receipt.get_mut("inputs") else {
            panic!("a receipt binds its inputs")
        };
        inputs.remove("report.json");
    }
    assert!(sorted(&Value::Object(receipt)) == sorted(&Value::Object(written)));
}

#[test]
fn derive_refuses_a_pins_txt_past_its_lines_or_its_bytes() {
    let scratch = Scratch::new("tag-derive-pins");
    let top = top(&scratch, &declaration());
    let made = extents("aarch64", "aarch64-decision", "aarch64-early-return");
    let evidence = evidence(&scratch, &made, &identity());
    let derive = |pins: &str| {
        fs::write(evidence.join("pins.txt"), pins).unwrap();
        let words: [&dyn AsRef<OsStr>; 5] =
            [&"derive", &"--evidence", &evidence, &"--revision", &"abc"];
        let derived = ran(&top, &words, &[]);
        (derived.code, derived.err)
    };
    let at = "- pin\n".repeat(4096);
    assert_eq!(derive(&at).1, "");
    for (pins, bound) in [
        (format!("{at}- pin\n"), "more than 4096 lines"),
        ("\u{1}".repeat((1 << 20) + 1), "more than 1048576 bytes"),
    ] {
        assert_eq!(
            derive(&pins),
            (
                2,
                format!("scan-tag-compare: refused: pins.txt holds {bound}\n")
            )
        );
    }
}

#[test]
fn derive_refuses_an_evidence_file_whose_status_is_denied() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: `geteuid` takes no argument and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let scratch = Scratch::new("tag-derive-denied");
    let top = top(&scratch, &declaration());
    let made = extents("aarch64", "aarch64-decision", "aarch64-early-return");
    let evidence = evidence(&scratch, &made, &identity());
    let closed = scratch.0.join("closed");
    fs::DirBuilder::new().mode(0o700).create(&closed).unwrap();
    fs::remove_file(evidence.join("pins.txt")).unwrap();
    symlink(closed.join("pins.txt"), evidence.join("pins.txt")).unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let derived = ran(
        &top,
        &[&"derive", &"--evidence", &evidence, &"--revision", &"abc"],
        &[],
    );
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!((derived.code, derived.out.as_str()), (2, ""));
    assert!(
        derived
            .err
            .starts_with("scan-tag-compare: refused: [Errno 13] Permission denied: '")
            && derived.err.ends_with("/pins.txt'\n"),
        "{}",
        derived.err
    );
}

#[test]
fn derive_refuses_an_unreadable_committed_input_and_faults_on_extents_that_are_no_object() {
    let scratch = Scratch::new("tag-derive-ends");
    let top = top(&scratch, &declaration());
    let made = extents("aarch64", "aarch64-decision", "aarch64-early-return");
    let evidence = evidence(&scratch, &made, &identity());
    let args: [&dyn AsRef<OsStr>; 5] = [&"derive", &"--evidence", &evidence, &"--revision", &"abc"];
    fs::remove_file(top.join("scripts/test-registry.json")).unwrap();
    let refused = ran(&top, &args, &[]);
    assert_eq!(refused.code, 2);
    assert_eq!(refused.out, "");
    assert!(
        refused
            .err
            .starts_with("scan-tag-compare: refused: [Errno 2] No such file or directory: '"),
        "{}",
        refused.err
    );
    let top = scratch.0.join("top");
    fs::copy(
        checkout().join("scripts/test-registry.json"),
        top.join("scripts/test-registry.json"),
    )
    .unwrap();
    fs::write(evidence.join("extents.json"), "[1]").unwrap();
    let fault = ran(&top, &args, &[]);
    assert_eq!(
        (fault.code, fault.out.as_str(), fault.err.as_str()),
        (
            1,
            "",
            "scan-tag-compare: 'list' object has no attribute 'get'\n"
        )
    );
}

#[test]
fn an_undecodable_input_names_the_bytes_of_its_fault() {
    let scratch = Scratch::new("tag-decode");
    let pins = scratch.0.join("pins.txt");
    let cases: [(&[u8], &str); 5] = [
        (b"\xe2\x82", "bytes in position 0-1: unexpected end of data"),
        (
            b"ab\xe2\x82A",
            "bytes in position 2-3: invalid continuation byte",
        ),
        (
            b"\xf0\x90\x80A",
            "bytes in position 0-2: invalid continuation byte",
        ),
        (
            b"\xed\xa0\x80",
            "byte 0xed in position 0: invalid continuation byte",
        ),
        (b"\xff", "byte 0xff in position 0: invalid start byte"),
    ];
    for (bytes, words) in cases {
        fs::write(&pins, bytes).unwrap();
        let unread = super::run::read_text(&pins).unwrap_err().sentence();
        assert_eq!(unread, format!("'utf-8' codec can't decode {words}"));
    }
}

#[test]
fn select_prints_the_executable_path_as_its_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("tag-select-bytes");
    let executable = scratch.0.join(OsStr::from_bytes(b"test-\xff"));
    fs::write(&executable, "").unwrap();
    let quoted = json::text(&Value::String(crate::text::Text::from_os(
        executable.as_os_str(),
    )));
    let messages = scratch.0.join("build.json");
    fs::write(
        &messages,
        format!(
            r#"{{"reason":"compiler-artifact","executable":{quoted},"profile":{{"test":true}},"target":{{"name":"kestrike","kind":["lib"]}}}}"#
        ),
    )
    .unwrap();
    let args: Vec<OsString> = vec!["select".into(), "--cargo-json".into(), messages.into()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(&checkout(), &args, &environ(&[]), &mut out, &mut err);
    let mut expected = executable.as_os_str().as_bytes().to_vec();
    expected.push(b'\n');
    assert_eq!((code, out, err), (0, expected.clone(), Vec::new()));
    let spelled = scratch.0.join(".").join("build.json/");
    let args: Vec<OsString> = vec!["select".into(), "--cargo-json".into(), spelled.into()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(&checkout(), &args, &environ(&[]), &mut out, &mut err);
    assert_eq!((code, out, err), (0, expected, Vec::new()));
}

#[test]
fn callers_gaps_prints_the_gaps_for_the_names_given() {
    let scratch = Scratch::new("tag-gaps");
    let evidence = scratch.0.join("evidence");
    made(&evidence);
    callers(&evidence, &[CALLER], "0", 1);
    let top = checkout();
    let gaps = |names: &[&str]| {
        let mut args: Vec<&dyn AsRef<OsStr>> =
            vec![&"callers-gaps", &"--evidence", &evidence, &"--"];
        args.extend(names.iter().map(|name| name as &dyn AsRef<OsStr>));
        ran(&top, &args, &[])
    };
    let none = gaps(&[CALLER]);
    assert_eq!((none.code, none.out.as_str()), (0, "[]\n"));
    let two = gaps(&[CALLER, "other"]);
    assert_eq!(
        (two.code, two.out.as_str()),
        (
            0,
            "[\"no ok line for other\",\"the callers' run does not report 2 passed, 0 failed, 0 ignored\"]\n"
        )
    );
    fs::write(evidence.join("exit.txt"), b"\xff").unwrap();
    let refused = gaps(&[CALLER]);
    assert_eq!(refused.code, 2);
    assert_eq!(refused.out, "");
    assert!(
        refused
            .err
            .starts_with("scan-tag-compare: refused: 'utf-8' codec")
    );
}

#[test]
fn a_word_spelled_callers_gaps_in_another_command_keeps_its_trailing_words() {
    let scratch = Scratch::new("tag-gaps-word");
    let evidence = scratch.0.join("evidence");
    made(&evidence);
    fs::write(evidence.join("report.json"), "kept\n").unwrap();
    fs::write(evidence.join("receipt.json"), "kept\n").unwrap();
    let args: [&dyn AsRef<OsStr>; 7] = [
        &"judge",
        &"--evidence",
        &evidence,
        &"--revision",
        &"callers-gaps",
        &"--",
        &"stray",
    ];
    let fault = ran(&checkout(), &args, &[]);
    assert_eq!((fault.code, fault.out.as_str()), (2, ""));
    assert!(
        fault.err.contains("unrecognized arguments:") && fault.err.ends_with("stray\n"),
        "{}",
        fault.err
    );
    for name in ["report.json", "receipt.json"] {
        assert_eq!(fs::read_to_string(evidence.join(name)).unwrap(), "kept\n");
    }
}

#[test]
fn a_caller_name_past_the_pattern_compiler_s_size_is_matched_as_a_line() {
    let scratch = Scratch::new("tag-gaps-long");
    let evidence = scratch.0.join("evidence");
    made(&evidence);
    let long = format!("{}(.*)", "n".repeat(330_000));
    callers(&evidence, &[&long], "0", 1);
    let passed = super::run::callers_gaps(&evidence, &[long.as_str().into()]);
    assert!(passed.as_ref().is_ok_and(Vec::is_empty), "{passed:?}");
    let other = format!("{long}x");
    let missed = super::run::callers_gaps(&evidence, &[other.as_str().into()]).unwrap();
    assert_eq!(
        missed.first().map(ToString::to_string),
        Some(format!("no ok line for {other}"))
    );
}

#[test]
fn a_report_that_is_a_link_is_refused_and_its_target_keeps_its_bytes() {
    let scratch = Scratch::new("tag-link");
    let top = top(&scratch, &declaration());
    let made = extents("aarch64", "aarch64-decision", "aarch64-early-return");
    let evidence = evidence(&scratch, &made, &identity());
    let target = scratch.0.join("target");
    fs::write(&target, "kept\n").unwrap();
    symlink(&target, evidence.join("report.json")).unwrap();
    let run = judged(&top, &evidence, "abc");
    assert_eq!(run.code, 2);
    assert!(
        run.err
            .contains("names an existing entry that is not a regular file"),
        "{}",
        run.err
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "kept\n");
    assert!(!evidence.join("receipt.json").exists());
}

#[test]
fn the_declaration_needs_a_pass_site_and_a_control_naming_its_falsifier() {
    let pass = r#"{"site": "a", "symbol": "s", "expect": "pass"}"#;
    let control = r#"{"site": "b", "symbol": "t", "expect": "control", "flags": "x"}"#;
    let cases = [
        (
            format!(r#"{{"sites": [{pass}], "callees": {{}}, "callers": ["c"]}}"#),
            "a pass site and a control site",
        ),
        (
            format!(
                r#"{{"sites": [{pass}, {{"site": "b", "symbol": "t", "expect": "control"}}], "callees": {{}}, "callers": ["c"]}}"#
            ),
            "a control, and only a control",
        ),
        (
            format!(
                r#"{{"sites": [{pass}, {{"site": "b", "symbol": "s", "expect": "control", "flags": "x"}}], "callees": {{}}, "callers": ["c"]}}"#
            ),
            "two sites share a symbol",
        ),
        (
            format!(
                r#"{{"sites": [{pass}, {{"site": "a", "symbol": "t", "expect": "control", "flags": "x"}}], "callees": {{}}, "callers": ["c"]}}"#
            ),
            "two sites share a name",
        ),
        (
            format!(
                r#"{{"sites": [{pass}, {control}], "callees": {{"memcmp": "three"}}, "callers": ["c"]}}"#
            ),
            "callees must map each callee to its argument count",
        ),
        (
            format!(r#"{{"sites": [{pass}, {control}], "callees": {{}}, "callers": ["c", "c"]}}"#),
            "each declared caller test once",
        ),
        (
            format!(r#"{{"sites": [{pass}, {control}], "callees": {{}}}}"#),
            "unreadable declaration",
        ),
        (
            format!(
                r#"{{"sites": [{pass}, {{"site": "b", "symbol": "t", "expect": "either"}}], "callees": {{}}, "callers": ["c"]}}"#
            ),
            "expects 'either', not pass or control",
        ),
    ];
    let scratch = Scratch::new("tag-declaration");
    for (text, reason) in cases {
        let path = scratch.0.join("declaration.json");
        fs::write(&path, text).unwrap();
        match load_declaration(&path) {
            Err(Stop::Refused(refusal)) => {
                assert!(refusal.sentence().to_string().contains(reason), "{refusal}")
            }
            other => panic!("{reason}: {:?}", other.map(|_| ())),
        }
    }
    fs::write(
        scratch.0.join("declaration.json"),
        format!(r#"{{"sites": [{pass}, {control}], "callees": {{"f": 1, "g": true}}, "callers": ["c"]}}"#),
    )
    .unwrap();
    let admitted = load_declaration(&scratch.0.join("declaration.json")).unwrap();
    assert_eq!(admitted.callees.len(), 2);
    assert_eq!(admitted.callees[1].1, 1);
}

/// `objdump` writes a disassembler stand-in that answers `--version` with three lines, and on any
/// other start appends its words to `words.txt` and prints the fixture `name`.
fn objdump(scratch: &Scratch, name: &str) -> PathBuf {
    let listing = scratch.0.join("listing.txt");
    fs::write(&listing, fixture(name).to_string()).unwrap();
    let words = scratch.0.join("words.txt");
    let path = scratch.0.join("objdump");
    script(
        &path,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'LLVM version 22.1.8'; echo second; echo third; exit 0; fi\n\
             printf '%s\\n' \"$@\" >> '{}'\ncat '{}'\n",
            words.display(),
            listing.display()
        ),
    );
    path
}

fn image(scratch: &Scratch, machine: u16, functions: &[Planted]) -> PathBuf {
    let path = scratch.0.join("kestrike");
    let shape = Shape {
        machine,
        ..Shape::default()
    };
    fs::write(&path, elf(functions, shape)).unwrap();
    path
}

fn scanned(top: &Path, scratch: &Scratch, executable: &Path, objdump: &Path) -> Ran {
    let evidence = scratch.0.join("evidence");
    made(&evidence);
    ran(
        top,
        &[
            &"scan",
            &"--executable",
            &executable,
            &"--evidence",
            &evidence,
            &"--objdump",
            &objdump,
            &"--demangler",
            &"cat",
        ],
        &[],
    )
}

#[test]
fn a_scan_admits_both_machines_and_decodes_each_site_s_one_symbol_whole() {
    let functions = [
        Planted::new("tag_compare_decision", &[0; 4]),
        Planted::new("tag_compare_early_return", &[0; 4]),
    ];
    for (machine, name) in [(62, "x86-64"), (183, "aarch64")] {
        let scratch = Scratch::new("tag-scan");
        let top = top(&scratch, &declaration());
        let executable = image(&scratch, machine, &functions);
        let stand_in = objdump(&scratch, &format!("{name}-decision"));
        let run = scanned(&top, &scratch, &executable, &stand_in);
        assert!(run.code <= 2, "{name}: {}", run.err);
        let recorded = read(&scratch.0.join("evidence/extents.json"));
        assert_eq!(text_of(&recorded, "machine"), name);
        let Some(Value::Object(sites)) = recorded.get("sites") else {
            panic!("the record holds its sites")
        };
        let Some(Value::Object(decision)) = sites.get("tag-decision") else {
            panic!("the decision site is recorded")
        };
        assert_eq!(decision.get("size"), Some(&Value::Integer(16u64.into())));
        assert_eq!(text_of(decision, "address"), "0x1000");
        assert_eq!(
            text_of(decision, "disassembly"),
            fixture(&format!("{name}-decision")).to_string()
        );
        let words = fs::read_to_string(scratch.0.join("words.txt")).unwrap();
        let first: Vec<&str> = words
            .lines()
            .take_while(|word| !word.ends_with("kestrike"))
            .collect();
        let mut expected = vec!["-d", "-z", "-C", "--no-show-raw-insn"];
        if machine == 62 {
            expected.push("--x86-asm-syntax=intel");
        }
        expected.extend(["--start-address=0x1000", "--stop-address=0x1010"]);
        assert_eq!(first, expected, "{name}");
        let Some(Value::Object(command)) = recorded.get("objdump") else {
            panic!("the record names its disassembler")
        };
        assert_eq!(
            command.get("version"),
            Some(&json::parse(r#"["LLVM version 22.1.8", "second"]"#).unwrap())
        );
    }
}

#[test]
fn a_scan_refuses_another_machine_and_records_a_missing_twice_named_or_outside_symbol() {
    let scratch = Scratch::new("tag-scan-refused");
    let top = top(&scratch, &declaration());
    let stand_in = objdump(&scratch, "aarch64-decision");
    let executable = image(&scratch, 40, &[Planted::new("tag_compare_decision", &[0])]);
    let other = scanned(&top, &scratch, &executable, &stand_in);
    assert_eq!(
        (other.code, other.err.as_str()),
        (
            2,
            "scan-tag-compare: refused: machine 40, not one of [62, 183]\n"
        )
    );
    fs::remove_dir(scratch.0.join("evidence")).unwrap();
    let executable = image(
        &scratch,
        183,
        &[
            Planted::new("tag_compare_decision", &[0; 4]),
            Planted::new("tag_compare_decision", &[0; 4]),
            Planted::new("tag_compare_early_return", &[0]).at(0x9000, 16),
        ],
    );
    scanned(&top, &scratch, &executable, &stand_in);
    let recorded = read(&scratch.0.join("evidence/extents.json"));
    let Some(Value::Object(sites)) = recorded.get("sites") else {
        panic!("the record holds its sites")
    };
    assert_eq!(
        sites.get("tag-decision"),
        Some(
            &json::parse(r#"{"refused": "2 function symbols named tag_compare_decision"}"#)
                .unwrap()
        )
    );
    assert_eq!(
        sites.get("early-return-control"),
        Some(
            &json::parse(r#"{"refused": "an extent outside one executable PROGBITS section"}"#)
                .unwrap()
        )
    );
}

#[test]
fn identity_binds_the_pinned_build_and_refuses_an_unpinned_one() {
    let scratch = Scratch::new("tag-identity-command");
    let executable = scratch.0.join("kestrike-1");
    fs::write(&executable, b"\x7fELF").unwrap();
    let line = format!(
        r#"{{"reason": "compiler-artifact", "executable": "{}", "profile": {{"opt_level": "3", "debug_assertions": false, "test": true}}, "target": {{"name": "kestrike", "kind": ["lib"]}}}}"#,
        executable.display()
    );
    let build = scratch.0.join("build.json");
    fs::write(&build, format!("noise\n{line}\n")).unwrap();
    let pins = scratch.0.join("pins.txt");
    fs::write(&pins, "- one\n- two\n").unwrap();
    let output = scratch.0.join("identity.json");
    let args = |features: &'static str| -> Vec<Box<dyn AsRef<OsStr>>> {
        vec![
            Box::new("identity"),
            Box::new("--cargo-json"),
            Box::new(build.clone()),
            Box::new("--target-features"),
            Box::new(features),
            Box::new("--pins"),
            Box::new(pins.clone()),
            Box::new("--output"),
            Box::new(output.clone()),
        ]
    };
    let identity = |features: &'static str, pinned: &[(&str, &str)]| {
        let owned = args(features);
        let borrowed: Vec<&dyn AsRef<OsStr>> = owned.iter().map(AsRef::as_ref).collect();
        ran(&checkout(), &borrowed, pinned)
    };
    let pinned = [
        ("CARGO_PROFILE_RELEASE_LTO", "false"),
        ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16"),
        ("GITHUB_RUN_ID", "7"),
    ];
    let run = identity("neon,,aes", &pinned);
    assert_eq!((run.code, run.err.as_str(), run.out.as_str()), (0, "", ""));
    let written = fs::read_to_string(&output).unwrap();
    let record = read(&output);
    let keys: Vec<String> = record.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, super::run::IDENTITY_FIELDS);
    assert_eq!(
        written,
        format!(
            "{}\n",
            json::indented_in_order(&Value::Object(record.clone()))
        )
    );
    assert_eq!(
        text_of(&record, "sha256"),
        crate::python::hexdigest(b"\x7fELF")
    );
    assert_eq!(
        record.get("target_features"),
        Some(&json::parse(r#"["neon", "aes"]"#).unwrap())
    );
    assert_eq!(
        record.get("ci"),
        Some(
            &json::parse(
                r#"{"GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": null, "GITHUB_JOB": null}"#
            )
            .unwrap()
        )
    );
    assert_eq!(
        record.get("profile_env"),
        Some(&json::parse(r#"{"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16", "CARGO_PROFILE_RELEASE_LTO": "false"}"#).unwrap())
    );
    for (sentence, features, environment) in [
        ("CARGO_PROFILE_RELEASE_LTO is unset", "neon", &pinned[1..]),
        (
            "CARGO_PROFILE_RELEASE_CODEGEN_UNITS is unset",
            "neon",
            &pinned[..1],
        ),
        ("the compiler reported no target features", ",", &pinned[..]),
    ] {
        let run = identity(features, environment);
        assert_eq!(run.code, 2, "{sentence}");
        assert!(
            run.err.starts_with("scan-tag-compare: refused: "),
            "{sentence}: {}",
            run.err
        );
        assert!(run.err.contains(sentence), "{sentence}: {}", run.err);
    }
}

#[test]
fn limits_prints_each_limit_and_a_usage_fault_exits_2() {
    let run = ran(&checkout(), &[&"limits"], &[]);
    assert_eq!(run.code, 0);
    assert_eq!(run.out.lines().collect::<Vec<_>>(), LIMITS);
    let fault = ran(&checkout(), &[&"limits", &"--bogus"], &[]);
    assert_eq!(fault.code, 2);
    assert!(
        fault
            .err
            .ends_with("scan-tag-compare: error: unrecognized arguments: --bogus\n"),
        "{}",
        fault.err
    );
    let help = ran(&checkout(), &[&"-h"], &[]);
    assert_eq!(help.code, 0);
    assert!(
        help.out
            .starts_with("usage: scan-tag-compare [-h] {limits,"),
        "{}",
        help.out
    );
}
