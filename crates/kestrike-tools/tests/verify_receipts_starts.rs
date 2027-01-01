#![cfg(target_os = "linux")]
//! The verifier's starts run against the built tools binary: its tool `bounded-start` supervises
//! `hit-gate -h`, which writes help to standard output and exits 0 when it stays within the
//! limit.

use std::ffi::OsString;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use kestrike_tools::verify_receipts::{Checker, Limit, REJUDGE, Starts, checker_inputs};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

const MINUTE: NonZeroU32 = NonZeroU32::new(60).unwrap();

fn starts() -> Starts {
    let top: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves");
    Starts::of(Path::new(BINARY), &top)
}

fn help() -> [OsString; 1] {
    [OsString::from("-h")]
}

#[test]
fn the_supervisor_passes_on_the_output_of_a_tool_that_ends_inside_its_limit() {
    let printed = starts()
        .output("hit-gate", &help(), Limit::new(MINUTE, 1 << 20), &[])
        .expect("the help ends at exit 0");
    let text = String::from_utf8(printed).expect("the help is UTF-8");
    assert!(text.starts_with("usage: hit-gate "), "{text}");
}

#[test]
fn the_supervisor_s_stop_at_the_limit_s_bytes_is_a_crash_with_its_reason() {
    let crash = starts()
        .run("hit-gate", &help(), Limit::new(MINUTE, 16), &[])
        .expect_err("the help holds more than 16 bytes");
    assert_eq!(
        crash.to_string(),
        "hit-gate -h was stopped: standard output passed 16 bytes"
    );
}

#[test]
fn the_supervisor_s_refusal_to_start_itself_is_a_crash_with_its_reason() {
    let crash = starts()
        .run("bounded-start", &[], Limit::new(MINUTE, 16), &[])
        .expect_err("the supervisor starts no supervisor");
    assert_eq!(
        crash.to_string(),
        "bounded-start was stopped: the tool bounded-start would start itself"
    );
}

/// `started` runs the built binary as `tool` with `words` in the checkout and returns its exit,
/// standard output and standard error.
fn started(tool: &str, words: &[&str]) -> (Option<i32>, String, String) {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ran = std::process::Command::new(BINARY)
        .arg(&top)
        .arg(tool)
        .args(words)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the binary starts");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the output is UTF-8");
    (ran.status.code(), text(ran.stdout), text(ran.stderr))
}

/// `verify-receipts` refuses the aggregate's child word `read-artifact` as a word outside its
/// six commands, and `verify-receipts-child` serves the same words with the child's one
/// document on standard output.
#[test]
fn the_aggregate_s_child_words_start_under_the_child_tool_alone() {
    let scratch =
        std::env::temp_dir().join(format!("verify-receipts-child-{}", std::process::id()));
    let missing = scratch.join("absent-lane");
    let missing = missing.to_str().expect("the scratch path is UTF-8");
    let words = ["read-artifact", missing, "r1", "unselected", "classify"];
    let (code, out, err) = started("verify-receipts", &words);
    assert_eq!((code, out.as_str()), (Some(2), ""), "{err}");
    assert!(
        err.ends_with("error: argument command: invalid choice: 'read-artifact' (choose from 'admit', 'receipt', 'credit', 'aggregate', 'gate', 'row')\n"),
        "{err}"
    );
    let (code, out, err) = started("verify-receipts-child", &words);
    assert_eq!(out.lines().count(), 1, "{out}{err}");
    assert!(
        code == Some(0)
            && out.starts_with(r#"{"value": {"refused": "lane evidence 'absent-lane' "#),
        "{out}{err}"
    );
}

/// The verifier reads the list the built `judge-quint model-files` prints: the Quint lane binds
/// its declaration, the TLC registry and then each printed path below the checkout, in the printed order.
#[test]
fn the_quint_lane_binds_each_path_the_built_judge_lists() {
    let (code, out, err) = started("judge-quint", &["model-files"]);
    assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
    let starts = starts();
    let listed: Vec<PathBuf> = out.lines().map(|path| starts.top().join(path)).collect();
    assert!(listed.len() > 1, "{out}");
    let quint = Checker::of("quint").expect("a checker job");
    let inputs = checker_inputs(&starts, REJUDGE, quint, Path::new("evidence"))
        .expect("the verifier reads the list");
    let declared = ["quint", "tlc"].map(|lane| {
        starts
            .top()
            .join(format!("verification/{lane}/expected.json"))
    });
    let expected: Vec<PathBuf> = declared.into_iter().chain(listed).collect();
    assert_eq!(inputs, expected);
}
