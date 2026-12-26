#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use campaign_supervisor::record::{
    Admission, Artifact, Attempt, Binding, BoundEvidence, Class, Decision, Digest, Finding,
    FindingKind, Finished, Kernel, Summarized, Text, Worker,
};
use campaign_supervisor::store::{Name, Store};
use std::{fs, process::Command, time::Duration};

#[path = "findings/words.rs"]
mod words;

fn text(value: &str) -> Text {
    Text::new(value).unwrap()
}
fn name(value: &str) -> Name {
    Name::new(value).unwrap()
}
fn run(state: &std::path::Path, command: &str, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_campaign"))
        .arg(command)
        .arg("--state")
        .arg(state)
        .args(args)
        .output()
        .unwrap()
}

// Each caller seeds and runs the CLI in its own test process: a sibling's
// fork can keep the store's lock alive after the seeding code drops it.
fn state_with(
    label: &str,
    kinds: &[FindingKind],
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    Admission,
    Vec<String>,
) {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(label)
        .join(std::process::id().to_string());
    fs::create_dir_all(&root).unwrap();
    let state = root.join("state");
    fs::create_dir(&state).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let value: serde_json::Value =
        serde_json::from_slice(include_bytes!("../testdata/admission.json")).unwrap();
    let admission: Admission = serde_json::from_value(value["record"].clone()).unwrap();
    let keys = [
        "version",
        "profile",
        "root",
        "executable",
        "toolchain",
        "build",
        "platform",
        "cpu",
        "scenario",
        "bytes",
        "every",
        "pending",
        "records",
        "ring",
        "turns",
    ];
    let manifest = admission.job().manifest(&keys).unwrap();
    assert_eq!(
        Digest::of(manifest.as_bytes()),
        admission.job().manifest_sha256()
    );
    let store = Store::open(&state).unwrap();
    store.mkdir(store.root(), &name("findings")).unwrap();
    let findings = store
        .open_dir(store.root(), &name("findings"))
        .unwrap()
        .unwrap();
    let mut ids = Vec::new();
    for (index, kind) in kinds.iter().copied().enumerate() {
        let mut experiment = admission.job().experiment().clone();
        experiment.run = index as u64;
        let (job, manifest) = campaign_supervisor::record::Job::derive(experiment, &keys).unwrap();
        let admission =
            Admission::new(admission.archive().clone(), job, admission.purpose()).unwrap();
        let id = format!("{}-0001", admission.job().id());
        ids.push(id.clone());
        let manifest_digest = admission.job().manifest_sha256();
        let stdout: &[u8] = if kind == FindingKind::Panic {
            b"run: the run panicked at engine.rs:1:1\n"
        } else {
            b"stdout"
        };
        let terminal = match kind {
            FindingKind::Violation => "complete violation fired=03 required=03",
            FindingKind::Harness => "infrastructure defect",
            FindingKind::Truncated => "infrastructure truncated",
            _ => "complete pass fired=03 required=03",
        };
        let artifact = Artifact {
            archive: Digest::parse(admission.job().experiment().pins.build.as_str()),
            archive_path: None,
            bundle: Some(Digest::of(b"bundle")),
            class: text("incomplete"),
            command: text("run"),
            comparison: None,
            manifest: Some(manifest_digest),
            output: None,
            reason: text(if matches!(kind, FindingKind::Panic | FindingKind::Abort) {
                "the run panicked at engine.rs:1:1: a payload"
            } else {
                "failure"
            }),
            run_id: text(&id),
            session: None,
            session_original: None,
            summary: Some(Summarized {
                cause: None,
                counts: false,
                decisions: Some(1),
                digest: Digest::of(b"semantic"),
                first_failure: None,
                identity: (index >= 6).then(|| {
                    text(&format!(
                        "020101{}",
                        if index == 8 { "b" } else { "a" }.repeat(82)
                    ))
                }),
                ledger: None,
                terminal: text(terminal),
                unsuccessful: None,
            }),
            workers: [(
                text("run"),
                Worker {
                    ended: text(if kind == FindingKind::Truncated {
                        "oversized"
                    } else if kind == FindingKind::Abort {
                        "signaled"
                    } else {
                        "exited"
                    }),
                    exit: if matches!(kind, FindingKind::Abort | FindingKind::Truncated) {
                        None
                    } else {
                        Some(0)
                    },
                    signal: (kind == FindingKind::Abort).then_some(libc::SIGABRT as u64),
                    stdout: Digest::of(stdout),
                    stderr: Digest::of(b"stderr"),
                },
            )]
            .into(),
        };
        let attempt = Attempt {
            attempt: text(&id),
            file_bytes: 1024,
            job: admission.job().id().digest(),
            manifest: manifest_digest,
            number: 1,
        };
        let mut envelope =
            serde_json::json!({"format": 1, "kind": "artifact", "record": &artifact});
        envelope["sha256"] =
            serde_json::to_value(Digest::of(&serde_json::to_vec(&envelope).unwrap())).unwrap();
        let artifact_digest = Digest::of(&serde_json::to_vec(&envelope).unwrap());
        let finished = Finished {
            attempt: text(&id),
            binding: Binding::Matching,
            bound: Some(BoundEvidence {
                artifact: artifact_digest,
                attempt: text(&id),
                bundle: artifact.bundle,
            }),
            class: match kind {
                FindingKind::Violation => Class::Violation,
                FindingKind::Panic | FindingKind::Abort | FindingKind::Harness => {
                    Class::EngineFailure
                }
                FindingKind::Watchdog => Class::Watchdog,
                _ => Class::Incomplete,
            },
            exit: Some(4),
            interruption: None,
            kernel: Kernel::default(),
            residual_members: false,
            signal: None,
            watchdog: kind == FindingKind::Watchdog,
        };
        store.mkdir(&findings, &name(&id)).unwrap();
        let directory = store.open_dir(&findings, &name(&id)).unwrap().unwrap();
        store
            .create_once(&directory, &name("manifest"), manifest.as_bytes())
            .unwrap();
        store
            .create_once(&directory, &name("bundle"), b"bundle")
            .unwrap();
        store
            .create_once(&directory, &name("run.stdout"), stdout)
            .unwrap();
        store
            .create_once(&directory, &name("run.stderr"), b"stderr")
            .unwrap();
        store
            .create_record(
                &directory,
                &name("finding.json"),
                &Finding {
                    child: None,
                    parent_attempt: None,
                    calibration_root: None,
                    admission,
                    artifact: Some(artifact),
                    attempt,
                    finished,
                    kind,
                },
            )
            .unwrap();
    }
    drop(store);
    (root, state, admission, ids)
}

#[test]
fn binary_findings_lists_every_kind_and_dispose_preserves_history() {
    if !kept_threads::child::enters(
        "binary_findings_lists_every_kind_and_dispose_preserves_history",
        Duration::from_secs(60),
    ) {
        return;
    }
    let (root, state, admission, ids) = state_with(
        "findings-cli",
        &[
            FindingKind::Violation,
            FindingKind::Panic,
            FindingKind::Abort,
            FindingKind::Truncated,
            FindingKind::Watchdog,
            FindingKind::Harness,
            FindingKind::Violation,
            FindingKind::Violation,
            FindingKind::Violation,
        ],
    );
    let first = run(&state, "findings", &[]);
    assert_eq!(first.status.code(), Some(0));
    let listed: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    let shown = run(&state, "status", &[]);
    assert_eq!(shown.status.code(), Some(0));
    let shown: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(shown["format"], 1);
    assert_eq!(shown["findings"], listed["findings"]);
    assert_eq!(shown["release_blockers"], listed["release_blockers"]);
    let grouped: usize = shown["failure_groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["findings"].as_array().unwrap().len())
        .sum();
    assert_eq!(grouped, 9);
    let build = admission.job().experiment().pins.build.as_str();
    let joined = |kind: &str| -> Vec<serde_json::Value> {
        let groups = shown["failure_groups"].as_array().unwrap().iter();
        groups
            .filter(|group| group["kind"] == kind)
            .map(|group| serde_json::json!([group["place"], group["build"], group["reason"]]))
            .collect()
    };
    assert_eq!(
        joined("panic"),
        [serde_json::json!([
            "engine.rs:1:1",
            build,
            "the run panicked at engine.rs:1:1: a payload"
        ])]
    );
    assert_eq!(
        joined("watchdog"),
        [serde_json::json!([null, build, "failure"])]
    );
    for group in shown["failure_groups"].as_array().unwrap() {
        if group["kind"] != "panic" && group["kind"] != "watchdog" {
            assert!(
                group["place"].is_null() && group["build"].is_null() && group["reason"].is_null(),
                "{group}"
            );
        }
    }
    assert_eq!(run(&state, "status", &["--bogus"]).status.code(), Some(2));
    assert_eq!(listed["findings"].as_array().unwrap().len(), 9);
    let labels: std::collections::BTreeSet<_> = listed["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["verified"]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        labels,
        [
            "violation",
            "panic",
            "abort",
            "truncated",
            "watchdog",
            "harness"
        ]
        .into()
    );
    let blockers: Vec<_> = listed["release_blockers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect();
    assert_eq!(blockers.len(), 6);
    for id in &ids[..3] {
        assert!(blockers.contains(&id.as_str()));
    }
    let identity = |id: &str| {
        listed["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()["verified"]["artifact"]["summary"]["identity"]
            .clone()
    };
    assert_eq!(
        identity(&ids[6]),
        serde_json::json!(format!("020101{}", "a".repeat(82)))
    );
    assert_eq!(identity(&ids[6]), identity(&ids[7]));
    assert_ne!(identity(&ids[6]), identity(&ids[8]));
    for id in &ids[6..] {
        assert!(blockers.contains(&id.as_str()));
    }
    let id = &ids[0];
    let directory = state.join("findings").join(id);
    for evidence in ["", "  "] {
        assert_eq!(
            run(
                &state,
                "dispose",
                &[
                    "--finding",
                    id,
                    "--disposition",
                    "resolved",
                    "--evidence",
                    evidence
                ]
            )
            .status
            .code(),
            Some(2)
        );
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 5);
    }
    let collection = run(&state, "collect", &[]);
    assert_eq!(
        collection.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&collection.stderr)
    );
    assert_eq!(run(&state, "findings", &[]).stdout, first.stdout);
    for decision in [Decision::Harness, Decision::Resolved, Decision::Harness] {
        assert_eq!(
            run(
                &state,
                "dispose",
                &[
                    "--finding",
                    id,
                    "--disposition",
                    decision.name(),
                    "--evidence",
                    "fix and replay evidence"
                ]
            )
            .status
            .code(),
            Some(0)
        );
        let listed: serde_json::Value =
            serde_json::from_slice(&run(&state, "findings", &[]).stdout).unwrap();
        let blockers = listed["release_blockers"].as_array().unwrap();
        assert_eq!(
            blockers.iter().any(|entry| entry == id),
            decision != Decision::Resolved
        );
    }
    let first_disposition = fs::read(directory.join("0001.disposition.json")).unwrap();
    assert_eq!(
        run(
            &state,
            "dispose",
            &[
                "--finding",
                id,
                "--disposition",
                "resolved",
                "--evidence",
                "new evidence"
            ]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        fs::read(directory.join("0001.disposition.json")).unwrap(),
        first_disposition
    );
    let entries = || {
        let mut entries: Vec<_> = fs::read_dir(&directory)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                (path.clone(), fs::read(path).unwrap())
            })
            .collect();
        entries.sort();
        entries
    };
    let dispose = |decision: &str, evidence: &str| {
        let line = [
            "--finding",
            id,
            "--disposition",
            decision,
            "--evidence",
            evidence,
        ];
        let ended = run(&state, "dispose", &line);
        (
            ended.status.code(),
            String::from_utf8(ended.stderr).unwrap(),
        )
    };
    let before = entries();
    assert_eq!(
        dispose("resolved", "fixed in <commit>"),
        (
            Some(2),
            "campaign dispose: --evidence holds the placeholder <commit>; a resolved disposition \
             names the evidence itself\n"
                .to_owned()
        )
    );
    assert_eq!(
        dispose("fixed", "evidence"),
        (
            Some(2),
            "campaign dispose: unknown disposition fixed; a disposition is one of resolved, \
             harness, release-blocker\n"
                .to_owned()
        )
    );
    assert_eq!(entries(), before);
    assert_eq!(dispose("resolved", "the fix returns Vec<u8>").0, Some(0));
    assert_eq!(entries().len(), before.len() + 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn dispose_takes_the_call_of_sim_host_retire_and_lists_the_finding_resolved() {
    if !kept_threads::child::enters(
        "dispose_takes_the_call_of_sim_host_retire_and_lists_the_finding_resolved",
        Duration::from_secs(60),
    ) {
        return;
    }
    let (root, state, _, ids) = state_with("retire-call", &[FindingKind::Violation]);
    let listed = |wrong: &str| -> serde_json::Value {
        let listing = run(&state, "findings", &[]);
        assert_eq!(listing.status.code(), Some(0), "{wrong}");
        serde_json::from_slice(&listing.stdout).unwrap()
    };
    let open = listed("the state lists its finding");
    assert_eq!(open["findings"][0]["id"], ids[0].as_str());
    assert_eq!(open["findings"][0]["resolved"], false);
    assert_eq!(open["release_blockers"], serde_json::json!([ids[0]]));
    let moved = "b".repeat(64);
    let call: Vec<String> = include_str!("../testdata/retire-dispose.args")
        .lines()
        .map(|word| {
            word.replace("{state}", state.to_str().unwrap())
                .replace("{finding}", &ids[0])
                .replace("{build}", &moved)
        })
        .collect();
    let disposed = Command::new(env!("CARGO_BIN_EXE_campaign"))
        .args(&call)
        .output()
        .unwrap();
    assert_eq!(
        disposed.status.code(),
        Some(0),
        "dispose refuses the call that sim-host retire builds: {}",
        String::from_utf8_lossy(&disposed.stderr)
    );
    let resolved = listed("the state lists its finding behind the disposition");
    let row = &resolved["findings"][0];
    assert_eq!(row["resolved"], true, "{row}");
    assert_eq!(resolved["release_blockers"], serde_json::json!([]));
    let decisions = row["dispositions"].as_array().unwrap();
    assert_eq!(decisions.len(), 1, "{row}");
    let evidence = format!("the assignment moved to build {moved}");
    assert!(
        decisions[0].to_string().contains(&evidence),
        "the disposition holds the evidence of the call: {row}"
    );
    fs::remove_dir_all(root).unwrap();
}
