//! Each envelope must contain the committed measurement and the deadlines assigned by its lane.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::process::Command;

use super::command;
use crate::fis_support::{member, value};
use crate::pre_push_checks::push::{finished, top};
use crate::weaken_orderings::Scratch;
use kestrike_tools::json::{self, Value};

const GEN: &str = "crates/spdk-sys/src/generated";
const PORTABLE: &str = "x86_64-unknown-linux-gnu-x86-64-v2";

fn assigned(name: &str) -> String {
    let lane = fs::read_to_string(top().join("scripts/rust-lane.sh")).unwrap();
    let prefix = format!("{name}=");
    let mut lines = lane.lines().filter_map(|s| s.strip_prefix(&prefix));
    let minutes = lines.next().unwrap().parse::<u64>().unwrap();
    assert!(lines.next().is_none(), "{name}");
    minutes.to_string()
}

fn line<'a>(content: &'a str, prefix: &str) -> &'a str {
    content
        .split(['\r', '\n'])
        .find_map(|s| s.strip_prefix(prefix))
        .unwrap()
}

fn lineage(record: &str) -> String {
    let names = [
        "Source",
        "Patches",
        "Build inputs",
        "Compilers",
        "Configure",
        "Archive",
    ];
    if record
        .split(['\r', '\n'])
        .filter_map(|s| s.split_once(": "))
        .any(|(k, _)| names.contains(&k))
    {
        kestrike_tools::python::hexdigest(record.as_bytes())
    } else {
        "unrecorded".into()
    }
}

#[test]
fn carriage_returns_separate_record_fields_without_changing_the_digest() {
    let record = "Target: test\rSource: release\rOutput: output\r";
    assert_eq!(line(record, "Output: "), "output");
    assert_eq!(
        lineage(record),
        kestrike_tools::python::hexdigest(record.as_bytes())
    );
}

fn written(cmd: &mut Command) -> Value {
    let run = finished(cmd.spawn().unwrap().into());
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    value(&run.stdout)
}

fn budgets(envelope: &Value, measured: &Value, lane: &str, names: [&str; 2]) {
    assert_eq!(
        json::text_sorted(member(envelope, &["measured"])),
        json::text_sorted(measured)
    );
    for name in names {
        let minutes = assigned(&format!("{lane}_{}_MINUTES", name.to_uppercase()));
        assert_eq!(
            member(envelope, &["deadlines", &format!("{name}_minutes")]),
            &value(&minutes)
        );
    }
    let number = |key| json::text(member(measured, &[key])).parse::<f64>().unwrap();
    for peak in ["peak_rss_mib", "build_peak_rss_mib"] {
        assert!(number(peak) < number("memory_mib"), "{peak}");
    }
}

#[test]
fn the_committed_asan_measurement_supports_the_lane_scripts_deadlines() {
    let install = top().join(format!("{GEN}/installs/{PORTABLE}-asan"));
    let record = fs::read_to_string(&install).unwrap();
    let bindings = top()
        .join(GEN)
        .join("outputs")
        .join(line(&record, "Output: "))
        .join("bindings.rs");
    let mut cmd = command();
    cmd.args([
        "asan",
        "--target=x86_64-unknown-linux-gnu",
        "--rustflags=flags",
        "--sanitizer=address",
        "--compilers=cc",
        "--configure=c",
        "--archives=a",
        "--rustc=rustc",
        "--llvm=llvm",
        "--record",
    ])
    .arg(&install)
    .arg("--lineage")
    .arg(lineage(&record))
    .arg("--bindings")
    .arg(bindings)
    .arg("--runtime")
    .arg(&install)
    .arg("--build-minutes")
    .arg(assigned("ASAN_BUILD_MINUTES"))
    .arg("--run-minutes")
    .arg(assigned("ASAN_RUN_MINUTES"));
    let measured =
        value(&fs::read_to_string(top().join("verification/asan/measurement.json")).unwrap());
    assert_eq!(member(&measured, &["cpus"]), &value("4"));
    assert_eq!(member(&measured, &["memory_mib"]), &value("12288"));
    cmd.env("GITHUB_RUN_ID", "77")
        .env("GITHUB_RUN_ATTEMPT", "2");
    let envelope = written(&mut cmd);
    budgets(&envelope, &measured, "ASAN", ["build", "run"]);
    cmd.env_remove("GITHUB_RUN_ID")
        .env_remove("GITHUB_RUN_ATTEMPT");
    let local = written(&mut cmd);
    for (e, run, attempt) in [(envelope, "77", "2"), (local, "local", "local")] {
        assert_eq!(member(&e, &["run"]), &Value::String(run.into()));
        assert_eq!(member(&e, &["attempt"]), &Value::String(attempt.into()));
    }
}

#[test]
fn the_committed_qemu_measurement_moves_with_the_pending_job() {
    let dir = Scratch::new("envelope-guest");
    let source = fs::read_to_string(top().join("scripts/verify-receipts.py")).unwrap();
    let pending = source
        .split_once("\nPENDING_JOBS = {\n")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    let path = top().join("verification/qemu/measurement.json");
    let measured = match fs::read_to_string(&path) {
        Ok(text) => Some(value(&text)),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => panic!("{error}"),
    };
    let pending = format!("{{{}}}", pending.trim_end().trim_end_matches(','));
    let Value::Object(jobs) = json::parse_unique(&pending).expect("PENDING_JOBS string map") else {
        unreachable!()
    };
    assert_eq!(jobs.get("qemu").is_some(), measured.is_none());
    let install = top().join(GEN).join("installs").join(PORTABLE);
    let record = fs::read_to_string(&install).unwrap();
    let output = top()
        .join(GEN)
        .join("outputs")
        .join(line(&record, "Output: "));
    let bindings = fs::read_to_string(output.join("bindings.rs")).unwrap();
    let header = line(&record, "Header digest: ");
    let generator = line(&bindings, "// Generator digest: ");
    let reference = format!(
        r#"{{"target":"x86_64-unknown-linux-gnu","rustflags":"flags","generated":"{PORTABLE}","header_digest":"{header}","generator_digest":"{generator}","archives":"a","install":"i","source":"s"}}"#
    );
    let artifact = dir.0.join("artifact");
    File::create_new(&artifact)
        .unwrap()
        .write_all(reference.as_bytes())
        .unwrap();
    let mut cmd = command();
    cmd.args([
        "qemu",
        "--compilers=cc",
        "--configure=c",
        "--host-kernel=kernel",
    ])
    .arg("--lineage")
    .arg(lineage(&record))
    .arg("--artifact")
    .arg(&artifact);
    for key in ["--inputs", "--executable", "--initrd"] {
        cmd.arg(key).arg(&artifact);
    }
    cmd.arg("--handshake-minutes")
        .arg(assigned("QEMU_HANDSHAKE_MINUTES"))
        .arg("--run-minutes")
        .arg(assigned("QEMU_RUN_MINUTES"));
    let Some(measured) = measured else {
        cmd.args([
            "--host-machine=x",
            "--runner=x",
            "--accel=kvm",
            "--cpus=1",
            "--memory-mib=1",
            "--backing-mib=1",
        ]);
        let run = finished(cmd.spawn().unwrap().into());
        assert_eq!(run.code, Some(1));
        assert!(
            run.stderr
                .contains(&format!("unreadable measurement {}:", path.display()))
        );
        return;
    };
    let Value::Array(runners) = member(&measured, &["host", "runners"]) else {
        panic!("expected runners")
    };
    for (option, field) in [
        ("--host-machine", member(&measured, &["host", "machine"])),
        ("--runner", &runners[0]),
        ("--accel", member(&measured, &["host", "accel"])),
    ] {
        let Value::String(s) = field else {
            panic!("expected {option} text")
        };
        cmd.arg(option).arg(s.to_os().unwrap());
    }
    for key in ["cpus", "memory_mib", "backing_mib"] {
        cmd.arg(format!("--{}", key.replace('_', "-")))
            .arg(json::text(member(&measured, &["guest", key])));
    }
    let envelope = written(&mut cmd);
    budgets(&envelope, &measured, "QEMU", ["handshake", "run"]);
    let relative = install.strip_prefix(top()).unwrap().to_str().unwrap();
    for (key, expected) in [
        ("header_digest", header),
        ("generator_digest", generator),
        ("install", relative),
    ] {
        assert_eq!(
            member(&envelope, &[key]),
            &Value::String(expected.into()),
            "{key}"
        );
    }
}
