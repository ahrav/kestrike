#![cfg(target_os = "linux")]

//! The test harness makes `python3` exit with status 99 to expose unexpected bridge calls.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::Path;

use kestrike_tools::json::{self, Value};
use kestrike_tools::red_green::tree::blob_id;

use crate::quint_check::{scratch, tree};
use crate::quint_family_cli::{Refusal, Sources, check_with};

const DOCUMENT: &str = include_str!("../src/quint_check/loss_cli_recorded.json");
const MISSING_CARGO: &str =
    "loss-replay requires a recorded Cargo stand-in: `#!/bin/sh`, a line feed and a body";
const SOURCES: Sources<'_> = Sources {
    module_path: "quint/loss_check.py",
    module_blob: "47e32e7f68c9d1109f5c1d6a5da2e90470361a27",
    model_path: "quint/loss.qnt",
    model_blob: "e053180de18c8f7d23685331719eb6c6ba670652",
};

const REFUSALS: &[(&str, i32)] = &[
    ("self-test-76-loss-replay", 1),
    ("self-test-77-loss-replay", 1),
    ("self-test-78-loss-replay", 1),
    ("self-test-79-loss-replay", 1),
    ("self-test-80-loss-replay", 1),
    ("self-test-117-loss-replay", 1),
    ("self-test-119-loss-replay", 124),
    ("self-test-120-loss-replay", 1),
    ("self-test-121-loss-replay", 1),
    ("self-test-236-loss-mutant-host-loss-flips", 1),
    ("self-test-237-loss-mutant-token-omits-shard", 1),
    ("typecheck-error-text", 1),
    ("typecheck-exit-one", 1),
    ("checked-exit-one", 1),
    ("checked-no-ok-marker", 1),
    ("checked-two-terminals", 1),
    ("checked-no-states", 1),
    ("checked-zero-distinct", 1),
    ("checked-queued-states", 1),
    ("checked-wrong-depth", 1),
    ("recipe-wrong-depth", 1),
    ("violation-zero-exit", 1),
    ("violation-no-marker", 1),
    ("violation-wrong-terminal", 1),
    ("violation-initial-state", 1),
    ("violation-misordered-states", 1),
    ("violation-at-prefix-end", 1),
    ("violation-beyond-bound", 1),
    ("violation-short-recipe", 1),
    ("child-incomplete-exit", 124),
];

fn regular(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("the opened file is no regular file"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn check_model(root: &Path) -> Result<(), String> {
    let path = SOURCES.model_path;
    let model = regular(&root.join(path)).map_err(|error| format!("{path}: {error}"))?;
    let actual = blob_id::<sha1::Sha1>(&model);
    let recorded = SOURCES.model_blob;
    if actual != recorded {
        return Err(format!(
            "{path} is blob {actual}, recorded {recorded}: the loss recording is the frozen Python record, and the model differs from it"
        ));
    }
    Ok(())
}

#[test]
fn loss_cli_refuses_a_changed_live_model_before_starting_a_case() {
    let root = scratch("#!/bin/sh\nexit 99\n");
    let top = root.0.join("top");
    fs::create_dir_all(top.join("quint")).unwrap();
    let model = b"module loss {}\n";
    fs::write(top.join(SOURCES.model_path), model).unwrap();
    let actual = blob_id::<sha1::Sha1>(model);
    assert_eq!(
        replay(&top, DOCUMENT, |_, _| panic!("model drift started a case")),
        Err(format!(
            "{} is blob {actual}, recorded {}: the loss recording is the frozen Python record, and the model differs from it",
            SOURCES.model_path, SOURCES.model_blob
        ))
    );
}

#[test]
fn loss_cli_refuses_a_linked_live_model_before_starting_a_case() {
    let root = scratch("#!/bin/sh\nexit 99\n");
    let top = root.0.join("top");
    fs::create_dir_all(top.join("quint")).unwrap();
    symlink(
        tree().join(SOURCES.model_path),
        top.join(SOURCES.model_path),
    )
    .unwrap();
    let refused = io::Error::from_raw_os_error(libc::ELOOP);
    assert_eq!(
        replay(&top, DOCUMENT, |_, _| panic!(
            "a linked model started a case"
        )),
        Err(format!("{}: {refused}", SOURCES.model_path))
    );
}

#[test]
fn loss_cli_compares_under_the_root_whose_model_it_checked() {
    let root = scratch("#!/bin/sh\nexit 99\n");
    let top = root.0.join("top");
    fs::create_dir_all(top.join("quint")).unwrap();
    fs::copy(
        tree().join(SOURCES.model_path),
        top.join(SOURCES.model_path),
    )
    .unwrap();
    let mut compared = None;
    let count = replay(&top, DOCUMENT, |root, _| {
        compared = Some(root.to_path_buf());
        7
    });
    assert_eq!(count, Ok(7));
    assert_eq!(compared, Some(top));
}

fn startable(script: &str) -> bool {
    script
        .strip_prefix("#!/bin/sh\n")
        .is_some_and(|body| !body.trim().is_empty())
}

/// `replay` gives `compare` the root whose model it checked and returns the number of rows that
/// `compare` reports as compared.
fn replay(
    root: &Path,
    document: &str,
    compare: impl FnOnce(&Path, &str) -> usize,
) -> Result<usize, String> {
    let Value::Object(record) = json::parse_unique(document).map_err(|error| error.to_string())?
    else {
        return Err("expected a loss CLI recording object".into());
    };
    if !matches!(record.get("cargo"), Some(Value::String(script)) if script.to_str().is_some_and(startable))
    {
        return Err(MISSING_CARGO.into());
    }
    check_model(root)?;
    Ok(compare(root, document))
}

#[test]
fn loss_cli_requires_a_startable_cargo_stand_in_before_launch() {
    let Value::Object(mut record) = json::parse_unique(DOCUMENT).unwrap() else {
        panic!("expected a loss CLI recording object");
    };
    let Some(Value::String(recorded)) = record.remove("cargo") else {
        panic!("expected a recorded Cargo stand-in");
    };
    let recorded = recorded.to_str().unwrap();
    assert!(startable(recorded));
    let body = recorded.strip_prefix("#!/bin/sh\n").unwrap();
    let mut documents = vec![json::indented_in_order(&Value::Object(record.clone()))];
    for script in [
        String::new(),
        format!("#!/bin/sh\r\n{body}"),
        "#!/bin/sh\n \n\t\n".to_owned(),
        format!("#!/bin/bash\n{body}"),
        body.to_owned(),
    ] {
        record.insert("cargo", Value::String(script.as_str().into()));
        documents.push(json::indented_in_order(&Value::Object(record.clone())));
    }
    for document in documents {
        assert_eq!(
            replay(&tree(), &document, |_, _| panic!(
                "loss replay reached the launch tripwire"
            )),
            Err(MISSING_CARGO.into())
        );
    }
}

#[test]
fn loss_cases_match_the_recorded_cli() {
    assert_eq!(
        replay(&tree(), DOCUMENT, compare_cases),
        Ok(158 + REFUSALS.len())
    );
}

#[test]
#[should_panic(expected = "the checked root is the compared checkout")]
fn loss_cli_compares_the_checkout_alone() {
    let root = scratch("#!/bin/sh\nexit 99\n");
    compare_cases(&root.0, DOCUMENT);
}

fn compare_cases(top: &Path, document: &str) -> usize {
    assert_eq!(top, tree(), "the checked root is the compared checkout");
    let refusals: Vec<_> = REFUSALS
        .iter()
        .map(|&(id, exit)| Refusal {
            id,
            exit,
            python_exception: (exit == 1).then_some("RuntimeError"),
        })
        .collect();
    check_with("loss", 158, SOURCES, &refusals, document);
    158 + refusals.len()
}
