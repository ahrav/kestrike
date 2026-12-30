//! The recording of the detect witness writer at the freeze commit holds the committed witness
//! traces: one row a trace, in the declaration's order, each with the SHA-256 of the trace with its
//! Quint creation date taken out.
//!
//! Each trace holds the SHA-256 of the model it was written from, so the digests hold only while
//! `quint/detect.qnt` is the blob the recording names. Under another model the cases print a notice
//! and pass over the digests; the rows' names and the listing of the fixtures hold under any model.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::bytes::Regex;

use super::case_tests::{array, text};
use super::dispatch::DETECT_WITNESS_REPLAY;
use super::recorded_tests::{noticed, other_blob, stands};
use super::{DISPATCH, sweep_tests};
use crate::json::{self, Value};
use crate::paths::tests::{Scratch, names_in};
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("detect_witness_fixtures_recorded.json");
/// The freeze commit, at which the writer ran.
const COMMIT: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
/// The writer's blob at [`COMMIT`].
const WRITER: &str = "001ea763e15441107e6c1e4b1f620d97e8dcaee2";
const WRITER_PATH: &str = "quint/detect_witness_fixtures.py";
const MODEL_PATH: &str = "quint/detect.qnt";
/// Quint writes the date of each run into a trace's `#meta`.
static CREATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""description":"Created by Quint on [^"]*","timestamp":[0-9]+,"#).unwrap()
});

fn top() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// `digest` is the SHA-256 of `bytes` with the one match of [`CREATED`] taken out, and `Err` for
/// another count of matches.
fn digest(name: &str, bytes: &[u8]) -> Result<String, String> {
    let found = CREATED.find_iter(bytes).count();
    if found != 1 {
        return Err(format!("{name}: the trace holds {found} creation dates"));
    }
    Ok(hexdigest(&CREATED.replace(bytes, &b""[..])))
}

/// `held` checks the recording's head, its rows' names against the declared traces and against the
/// listing of `fixtures`, and each trace's digest against its row. Where the blob of `model`
/// differs from the blob the recording names, `held` passes over the trace digests and reports the
/// skip through `say`.
fn held(
    document: &str,
    fixtures: &Path,
    model: &Path,
    say: &dyn Fn(&str),
) -> Result<usize, String> {
    let Ok(Value::Object(document)) = json::parse_unique(document) else {
        return Err("the recording is no JSON object".into());
    };
    let Some(Value::Object(head)) = document.get("recorded") else {
        return Err("the recording holds no head".into());
    };
    let field = |key| head.get(key).map(text);
    if field("commit") != Some(COMMIT) || field("python") != Some("3.9.25") {
        return Err("the head names another commit or interpreter".into());
    }
    let blobs: Vec<_> = match head.get("blobs") {
        Some(Value::Object(blobs)) => blobs
            .iter()
            .map(|(path, id)| (path.to_str().unwrap_or_default(), text(id)))
            .collect(),
        _ => return Err("the head holds no blobs".into()),
    };
    let frozen = [
        (MODEL_PATH, sweep_tests::frozen_blob(MODEL_PATH)),
        (WRITER_PATH, WRITER),
    ];
    if blobs != frozen {
        return Err(format!("the head names the blobs {blobs:?}"));
    }
    if document.get("exit") != Some(&Value::Integer(0u64.into())) {
        return Err("the writer's recorded exit is not 0".into());
    }
    let rows = match document.get("traces") {
        Some(Value::Array(rows)) if !rows.is_empty() => rows,
        _ => return Err("the recording holds no trace".into()),
    };
    let replay = DISPATCH
        .cases(&top().join("quint"))
        .map_err(|refusal| refusal.to_string())?
        .into_iter()
        .find(|case| case.fields().name == DETECT_WITNESS_REPLAY)
        .ok_or("no case replays the detect witnesses")?;
    let declared = DISPATCH
        .replay_traces(&replay)
        .map_err(|refusal| refusal.to_string())?
        .ok_or("the witness replay binds no traces")?;
    let names: Vec<_> = declared.traces().iter().map(|trace| trace.name()).collect();
    let recorded: Vec<_> = rows.iter().map(|row| text(&array(row)[0])).collect();
    if recorded != names {
        return Err(format!("the rows name {recorded:?}"));
    }
    let files = names_in(fixtures);
    let mut wanted: Vec<_> = names
        .iter()
        .map(|name| format!("{name}.itf.json"))
        .collect();
    wanted.sort();
    if files != wanted {
        return Err(format!("the fixtures hold {files:?}"));
    }
    let recorded = sweep_tests::frozen_blob(MODEL_PATH);
    let other = other_blob(model, recorded);
    if let Some(tree) = &other {
        say(&format!(
            "{MODEL_PATH} is blob {tree}, recorded {recorded}: passed over are the digests of the \
             witness traces"
        ));
    }
    for row in rows {
        let [name, id] = array(row) else {
            return Err("a row holds other than a name and a digest".into());
        };
        if other.is_some() {
            continue;
        }
        let path = fixtures.join(format!("{}.itf.json", text(name)));
        let bytes = sweep_tests::path_bytes(&path)?;
        if digest(text(name), &bytes)? != text(id) {
            return Err(format!(
                "{}: the trace differs from the recording",
                text(name)
            ));
        }
    }
    Ok(rows.len())
}

fn fixtures() -> PathBuf {
    top().join("crates/kestrike/src/failover/detect_witness_fixtures")
}

fn model() -> PathBuf {
    top().join(MODEL_PATH)
}

/// Whether the tree's model is the blob the recording names, under which the digests hold.
static RECORDED_MODEL: LazyLock<bool> = LazyLock::new(|| {
    let same = other_blob(&model(), sweep_tests::frozen_blob(MODEL_PATH)).is_none();
    stands("detect-witness", "detect.qnt", same).unwrap();
    same
});

fn copied(change: impl FnOnce(&Path)) -> Scratch {
    let scratch = Scratch::new("detect-witness-recorded");
    for entry in fs::read_dir(fixtures()).unwrap() {
        let entry = entry.unwrap();
        sweep_tests::staged(&fixtures(), entry.file_name(), &scratch.0).unwrap();
    }
    change(&scratch.0);
    scratch
}

#[test]
fn the_recording_holds_each_committed_witness_trace() {
    assert_eq!(held(DOCUMENT, &fixtures(), &model(), &noticed), Ok(32));
}

#[test]
fn another_commit_writer_or_interpreter_is_refused() {
    let refused = |from: &str, to: &str| {
        let changed = DOCUMENT.replacen(from, to, 1);
        assert_ne!(changed, DOCUMENT, "{from}");
        held(&changed, &fixtures(), &model(), &noticed).unwrap_err()
    };
    let other = "the head names another commit or interpreter";
    assert_eq!(refused(COMMIT, &"0".repeat(40)), other);
    assert_eq!(refused("\"3.9.25\"", "\"3.12.0\""), other);
    let blob = refused(WRITER, &"0".repeat(40));
    assert!(blob.starts_with("the head names the blobs "), "{blob}");
    assert_eq!(
        refused("\"exit\": 0", "\"exit\": 1"),
        "the writer's recorded exit is not 0"
    );
}

#[test]
fn a_missing_row_no_row_a_missing_trace_and_a_changed_trace_are_refused() {
    let Ok(Value::Object(mut document)) = json::parse_unique(DOCUMENT) else {
        panic!("the recording is an object");
    };
    let Some(Value::Array(rows)) = document.get_mut("traces") else {
        panic!("the recording holds traces");
    };
    let removed = rows.remove(0);
    let short = json::text(&Value::Object(document.clone()));
    assert!(
        held(&short, &fixtures(), &model(), &noticed)
            .unwrap_err()
            .starts_with("the rows name ")
    );
    let Some(Value::Array(rows)) = document.get_mut("traces") else {
        panic!("the recording holds traces");
    };
    rows.clear();
    let none = json::text(&Value::Object(document));
    assert_eq!(
        held(&none, &fixtures(), &model(), &noticed),
        Err("the recording holds no trace".into())
    );

    let name = text(&array(&removed)[0]).to_owned();
    let missing = copied(|dir| fs::remove_file(dir.join(format!("{name}.itf.json"))).unwrap());
    assert!(
        held(DOCUMENT, &missing.0, &model(), &noticed)
            .unwrap_err()
            .starts_with("the fixtures hold ")
    );
    let changed = copied(|dir| {
        let path = dir.join(format!("{name}.itf.json"));
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.iter().rposition(|byte| *byte == b']').unwrap();
        bytes.insert(last, b' ');
        fs::write(path, bytes).unwrap();
    });
    if *RECORDED_MODEL {
        assert_eq!(
            held(DOCUMENT, &changed.0, &model(), &noticed),
            Err(format!("{name}: the trace differs from the recording"))
        );
    }
}

/// Under a model that is another blob than the recorded one, a trace that differs from its row is
/// passed over, and a missing trace and a missing row are still refused.
#[test]
fn another_model_passes_over_the_digests_and_keeps_the_names_and_the_listing() {
    let scratch = Scratch::new("detect-witness-model");
    let edited = scratch.0.join("detect.qnt");
    let mut source = sweep_tests::read_bytes(top(), MODEL_PATH).unwrap();
    source.extend_from_slice(b"// edited\n");
    fs::write(&edited, source).unwrap();
    let Ok(Value::Object(mut document)) = json::parse_unique(DOCUMENT) else {
        panic!("the recording is an object");
    };
    let Some(Value::Array(rows)) = document.get_mut("traces") else {
        panic!("the recording holds traces");
    };
    let name = text(&array(&rows.remove(0))[0]).to_owned();
    let short = json::text(&Value::Object(document));
    let changed = copied(|dir| {
        let path = dir.join(format!("{name}.itf.json"));
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.iter().rposition(|byte| *byte == b']').unwrap();
        bytes.insert(last, b' ');
        fs::write(path, bytes).unwrap();
    });
    let said = RefCell::new(Vec::new());
    let say = |line: &str| said.borrow_mut().push(line.to_owned());
    assert_eq!(held(DOCUMENT, &changed.0, &edited, &say), Ok(32));
    let missing = copied(|dir| fs::remove_file(dir.join(format!("{name}.itf.json"))).unwrap());
    assert!(
        held(DOCUMENT, &missing.0, &edited, &say)
            .unwrap_err()
            .starts_with("the fixtures hold ")
    );
    assert!(
        held(&short, &fixtures(), &edited, &say)
            .unwrap_err()
            .starts_with("the rows name ")
    );
    let tree = blob_id::<sha1::Sha1>(&fs::read(&edited).unwrap());
    let recorded = sweep_tests::frozen_blob(MODEL_PATH);
    assert_eq!(
        said.take(),
        [format!(
            "{MODEL_PATH} is blob {tree}, recorded {recorded}: passed over are the digests of the \
             witness traces"
        )]
    );
}

/// The guard below runs this case in its child and requires the child's standard error empty,
/// so `noticed` has to write where libtest captures the line.
#[test]
fn a_notice_is_written_where_libtest_captures_it() {
    noticed("a notice");
}

#[cfg(target_os = "linux")]
#[test]
fn the_cases_of_the_detect_witness_recording_leave_the_standard_error_of_their_process_empty() {
    use crate::restart::case_id;
    const NAME: &str =
        "the_cases_of_the_detect_witness_recording_leave_the_standard_error_of_their_process_empty";
    let notices = [
        "another_model_passes_over_the_digests_and_keeps_the_names_and_the_listing",
        "a_notice_is_written_where_libtest_captures_it",
    ]
    .map(|name| case_id(module_path!(), name));
    let cases: Vec<&str> = notices.iter().map(String::as_str).collect();
    crate::restart::quiet(
        &case_id(module_path!(), ""),
        &case_id(module_path!(), NAME),
        &cases,
    );
}
