//! Holds the joins' trace writer to its committed traces over a stand-in Quint, and to the text of every file it lays.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use kestrike_tools::json::{self, Value};

use crate::fixture_writers::{BINARY, top, write_script};
use crate::paths::tests::Scratch;

/// One projection that the writer makes traces of.
struct Projection {
    /// The words that select it.
    mode: &'static [&'static str],
    fixtures: &'static str,
    witnesses: &'static [&'static str],
    files: [&'static str; 3],
}

const CAPTURE_SUFFIX: Projection = Projection {
    mode: &[],
    fixtures: "crates/kestrike/src/storage/join_replay_fixtures",
    witnesses: &[
        "witnessSavedExcluded",
        "witnessSavedKept",
        "witnessReuseAfterDurable",
        "witnessLostMidPass",
        "witnessRefusedInPass",
    ],
    files: ["joins.qnt", "capture.qnt", "suffix.qnt"],
};

const COVERAGE_PRESERVE: Projection = Projection {
    mode: &["--coverage-preserve"],
    fixtures: "crates/kestrike/src/net/takeover_history_tests/join_replay_fixtures",
    witnesses: &[
        "witnessAckedExcludedRetained",
        "witnessSuccessorRefusesAcked",
        "witnessFailedCasRetained",
        "witnessLostReplyExcluded",
    ],
    files: ["joins.qnt", "coverage.qnt", "preserve.qnt"],
};

/// The recipe of `witnessLostMidPass`, as its case text ends.
const LOST_MID_PASS: &str = "  action recipe = any {
    all { turn == 0, bind(0, 1) },
    all { turn == 1, publish(0) },
    all { turn == 2, seal },
    all { turn == 3, blockDone },
    all { turn == 4, bind(1, 2) },
    all { turn == 5, publish(1) },
    all { turn == 6, seal },
    all { turn == 7, blockDone },
    all { turn == 8, start },
    all { turn == 9, lose },
    all { turn == 10, recover },
  }
}
";

/// Replies with the committed trace of the work directory's name, less the writer's own record.
const STAND_IN: &str = r#"#!/bin/sh
set -eu
root=$(dirname "$0")
printf '%s\n' "${PWD##*/} $*" >> "$root/calls"
cat "$root/${PWD##*/}.reply" > quint.itf.json
"#;

fn write(top: &Path, projection: &Projection, quint: &OsStr, output: &Path) -> Output {
    let mut command = Command::new(BINARY);
    command.arg(top).arg("joins_fixtures").args(projection.mode);
    command.arg("--quint").arg(quint);
    command.arg("--output").arg(output);
    command.args(["--jobs", "1"]).output().unwrap()
}

fn committed(projection: &Projection, witness: &str) -> String {
    let leaf = format!("{witness}.itf.json");
    fs::read_to_string(top().join(projection.fixtures).join(leaf)).unwrap()
}

/// `text`, a committed trace, as Quint wrote it: its `#meta` holds the format and a member the writer drops.
fn raw(text: &str) -> String {
    let Value::Object(mut trace) = json::parse_unique(text).unwrap() else {
        panic!("a trace is an object")
    };
    let Some(Value::Object(meta)) = trace.get_mut("#meta") else {
        panic!("a trace holds its #meta")
    };
    assert!(meta.remove("joins").is_some());
    meta.insert("description", Value::Bool(true));
    json::dump(&Value::Object(trace))
}

/// Writes the traces of `projection`, holds each to its committed bytes and each run's directory to its three models, and
/// returns the scratch directory with the runs' output under `out` and the calls of Quint.
fn written(projection: &Projection) -> (Scratch, Vec<String>) {
    let scratch = Scratch::new("joins-writer");
    let (quint, output) = (scratch.0.join("quint"), scratch.0.join("out"));
    write_script(&quint, STAND_IN);
    for witness in projection.witnesses {
        let reply = scratch.0.join(format!("{witness}.reply"));
        fs::write(reply, raw(&committed(projection, witness))).unwrap();
    }
    let done = write(&top(), projection, quint.as_os_str(), &output);
    assert_eq!(
        done.status.code(),
        Some(0),
        "{}",
        done.stderr.escape_ascii()
    );
    assert!(done.stdout.is_empty() && done.stderr.is_empty());
    for witness in projection.witnesses {
        let written = fs::read_to_string(output.join(format!("{witness}.itf.json"))).unwrap();
        assert!(
            written == committed(projection, witness),
            "{witness} differs from its committed trace"
        );
        for file in projection.files {
            let laid = fs::read(output.join(witness).join(file)).unwrap();
            assert!(
                laid == model(file),
                "{witness}: {file} differs from the model's"
            );
        }
    }
    let calls = fs::read_to_string(scratch.0.join("calls")).unwrap();
    let calls: Vec<String> = calls.lines().map(Into::into).collect();
    assert_eq!(calls.len(), projection.witnesses.len());
    (scratch, calls)
}

fn model(file: &str) -> Vec<u8> {
    fs::read(top().join("quint").join(file)).unwrap()
}

#[test]
fn each_committed_joint_trace_is_written_byte_for_byte_beside_its_three_models() {
    let (_, calls) = written(&COVERAGE_PRESERVE);
    assert_eq!(
        calls[3],
        "witnessLostReplyExcluded run case.qnt --main joinsCase --step recipe --backend typescript --mbt \
         --invariant safety --seed 0x1015 --max-samples 1 --max-steps 18 --n-traces 1 --out-itf quint.itf.json"
    );
    let (scratch, calls) = written(&CAPTURE_SUFFIX);
    let output = scratch.0.join("out");
    assert_eq!(
        calls[3],
        "witnessLostMidPass run case.qnt --main joinsCase --step recipe --backend typescript --mbt \
         --invariant safety --seed 0x1015 --max-samples 1 --max-steps 11 --n-traces 1 --out-itf quint.itf.json"
    );
    // The case text is the projection's module of `joins.qnt` under another name and with its bound set, with the recipe
    // ahead of its closing brace.
    let joins = String::from_utf8(model("joins.qnt")).unwrap();
    let from = joins.find("module captureSuffix {\n").unwrap();
    let end = from + joins[from..].find("\n}\n").unwrap() + 1;
    let module = joins[from..end]
        .replacen("module captureSuffix {", "module joinsCase {", 1)
        .replacen("  const BOUND: int\n", "  pure val BOUND = 11\n", 1);
    let case = fs::read_to_string(output.join("witnessLostMidPass/case.qnt")).unwrap();
    assert!(case == module + LOST_MID_PASS, "{case}");
}

/// A source that the checkout lacks, or a text of `joins.qnt` without the projection's module, ends the writer ahead of
/// its first run of Quint.
#[test]
fn a_missing_source_or_projection_module_starts_no_quint() {
    for (absent, error) in [
        (
            "suffix.qnt",
            "quint/suffix.qnt: No such file or directory (os error 2)\n",
        ),
        (
            "capture.qnt",
            "quint/capture.qnt: No such file or directory (os error 2)\n",
        ),
        (
            "module",
            "joins_fixtures: joins.qnt declares no module captureSuffix\n",
        ),
    ] {
        let scratch = Scratch::new("joins-writer-absent");
        let (quint, output) = (scratch.0.join("stand-in"), scratch.0.join("out"));
        write_script(&quint, STAND_IN);
        fs::create_dir(scratch.0.join("quint")).unwrap();
        for file in CAPTURE_SUFFIX.files.iter().filter(|file| **file != absent) {
            let mut text = fs::read_to_string(top().join("quint").join(file)).unwrap();
            if absent == "module" {
                text = text.replace("module captureSuffix {", "module other {");
            }
            fs::write(scratch.0.join("quint").join(file), text).unwrap();
        }
        let refused = write(&scratch.0, &CAPTURE_SUFFIX, quint.as_os_str(), &output);
        assert_eq!(refused.status.code(), Some(1), "{absent}");
        let told = String::from_utf8(refused.stderr).unwrap();
        assert!(told.ends_with(error), "{absent}: {told}");
        assert!(!scratch.0.join("calls").exists(), "{absent}: Quint ran");
    }
}
