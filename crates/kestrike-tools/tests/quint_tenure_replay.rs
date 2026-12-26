#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Stdio;

use kestrike_tools::json::{self, Value};

use crate::quint_check::{ended, head_read, scratch, tool, tree};
use crate::quint_family_cli::{
    Refusal, Sources, array, authority, check_with, comparison, exclusive, member, object, text,
};
use crate::restart::{executable, waitable};

const SOURCES: Sources<'static> = Sources {
    module_path: "quint/tenure_check.py",
    module_blob: "58142041de519358e8daf0b15e22077888bfc561",
    model_path: "quint/tenure.qnt",
    model_blob: "29c7c198df39204cba72e216f2932c93fa49ab6b",
};
const REPLAY: &str = include_str!("quint_tenure_replay_recorded.json");
const TRACES: &str = "crates/kestrike/src/failover/tenure_replay_fixtures";

const REFUSALS: [Refusal<'static>; 5] = [
    runtime_error("typecheck-error"),
    runtime_error("child-nonzero"),
    runtime_error("unordered-violation"),
    runtime_error("short-search"),
    runtime_error("replay-wrong-action-total"),
];

const fn runtime_error(id: &str) -> Refusal<'_> {
    Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    }
}

#[test]
fn tenure_replays_every_frozen_case_and_refusal() {
    check_with("tenure", 500, SOURCES, &REFUSALS, REPLAY);
}

fn changed_trace(kind: &str, bytes: &[u8]) -> Option<String> {
    match kind {
        "missing" => return None,
        "malformed" => return Some("{}\n".into()),
        _ => (),
    }
    let Value::Object(mut trace) = json::parse_unique(std::str::from_utf8(bytes).unwrap()).unwrap()
    else {
        panic!("expected a trace object")
    };
    match kind {
        "drifted" => {
            let Some(Value::Object(meta)) = trace.get_mut("#meta") else {
                panic!("missing #meta")
            };
            let Some(Value::Object(tenure)) = meta.get_mut("tenure") else {
                panic!("missing tenure")
            };
            let digest = Value::String("0".repeat(64).into());
            assert_ne!(member(tenure, "model_sha256"), &digest);
            tenure.insert("model_sha256", digest);
        }
        "short" => {
            let Some(Value::Array(states)) = trace.get_mut("states") else {
                panic!("missing states")
            };
            assert!(states.pop().is_some());
        }
        _ => panic!("unknown trace fault {kind}"),
    }
    Some(json::line(&Value::Object(trace)))
}

fn prepare(top: &Path, leaf: &str, kind: &str) {
    let source = tree();
    fs::create_dir_all(top.join(TRACES)).unwrap();
    let models = top.join("quint");
    fs::create_dir(&models).unwrap();
    crate::quint_check::pinned(top);
    for entry in fs::read_dir(source.join("quint")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "qnt") {
            exclusive(
                &models.join(path.file_name().unwrap()),
                &fs::read(&path).unwrap(),
            );
        }
    }
    let mut faulted = false;
    for entry in fs::read_dir(source.join(TRACES)).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if !name
            .to_str()
            .is_some_and(|name| name.ends_with(".itf.json"))
        {
            continue;
        }
        let bytes = fs::read(entry.path()).unwrap();
        let destination = top.join(TRACES).join(&name);
        if name == leaf {
            assert!(!faulted);
            faulted = true;
            if let Some(changed) = changed_trace(kind, &bytes) {
                exclusive(&destination, changed.as_bytes());
            }
        } else {
            exclusive(&destination, &bytes);
        }
    }
    assert!(faulted, "the committed trace {leaf} is present");
}

#[test]
fn tenure_refuses_each_trace_fault_before_cargo_starts() {
    let frozen = include_str!("quint_tenure_trace_refusals_recorded.json");
    let python_reason = "fixture is malformed: '#meta'";
    assert_eq!(frozen.matches(python_reason).count(), 2);
    let native = frozen.replace(
        python_reason,
        "fixture is malformed: the trace holds no #meta object",
    );
    let parsed = json::parse_unique(&native).unwrap();
    let record = object(&parsed);
    assert!(authority(record, SOURCES));
    assert_eq!(
        text(member(record, "trace_tree")),
        "facfe18e2d911c6a3fe99f9e15edbebb368ca074"
    );
    let leaf = text(member(record, "trace"));
    assert_eq!(leaf, "fresh_activates.itf.json");
    let replay = json::parse_unique(REPLAY).unwrap();
    let git = text(member(object(&replay), "git"));
    let rows = array(member(record, "rows"));
    let kinds = ["missing", "drifted", "malformed", "short"];
    assert_eq!(rows.len(), kinds.len());
    for (value, kind) in rows.iter().zip(kinds) {
        let row = object(value);
        assert_eq!(text(member(row, "id")), kind);
        assert_eq!(text(member(row, "python_exception")), "ValueError");
        assert_eq!(member(row, "cargo_started"), &Value::Bool(false));
        let dir = scratch("#!/bin/sh\n[ \"$*\" = --version ] || exit 99\necho 0.33.0\n");
        let root = &dir.0;
        let top = root.join("checkout");
        prepare(&top, leaf, kind);
        executable(&root.join("bin/git"), &head_read(git));
        executable(&root.join("bin/python3"), "#!/bin/sh\nexit 99\n");
        executable(
            &root.join("bin/cargo"),
            "#!/bin/sh\nprintf started > \"${0%/*}/../cargo-started\"\nexit 99\n",
        );
        waitable().unwrap();
        let child = tool(&top)
            .arg("--quint")
            .arg(root.join("quint"))
            .args(["--workers", "2", "--case", "tenure-replay", "--output"])
            .arg(root.join("out"))
            .current_dir(root)
            .env_clear()
            .env("PATH", root.join("bin"))
            .env("LC_ALL", "C.UTF-8")
            .env("QUINT_HOME", root)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let found = ended(child, root);
        assert!(
            !root.join("cargo-started").try_exists().unwrap(),
            "{kind}: Cargo started"
        );
        assert_eq!(found.code, Some(1), "{kind}: {found:?}");
        comparison(row, &found, false)
            .unwrap_or_else(|reason| panic!("{kind}: {reason}: {found:?}"));
    }
}
