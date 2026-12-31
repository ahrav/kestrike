//! Recorded rows bind the runner to its results on committed directories, on scratch copies with one
//! file changed, and on directories the tests create.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::{self, DirBuilder, File, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::mpsc;
use std::time::Duration;

use super::super::case_tests::{array, fields, object, text};
use super::super::dispatch::Module;
use super::super::{
    CaseFields, DISPATCH, Family, InputTexts, Refused, SessionModel, judge, recorded_tests,
};
use super::*;
use crate::paths::tests::Scratch;
use crate::restart::{Start, started_again};

const DOCUMENT: &str = include_str!("traces_recorded.json");
const MALFORMED: &str = ": fixture is malformed: ";

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn source() -> PathBuf {
    top().join("quint")
}

fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, member).unwrap()
}

fn get<'a>(row: &'a Value, key: &str) -> &'a Value {
    object(row).get(key).unwrap()
}

fn declared(entries: &Value) -> Vec<Trace> {
    array(entries)
        .iter()
        .map(|entry| {
            let [name, model, metadata] = array(entry) else {
                panic!("expected [name, model, metadata]: {entry:?}");
            };
            Trace::new(text(name), text(model), object(metadata).clone()).unwrap()
        })
        .collect()
}

fn outcome(result: Result<(), Refusal>) -> String {
    match result {
        Ok(()) => "ok".into(),
        Err(refusal) => {
            let shown = refusal.to_string();
            assert_ne!(shown, "ok", "a refusal reads as the success sentence");
            shown
        }
    }
}

fn assert_agrees(script: &str, found: &str, row: &Value) {
    match script.split_once(MALFORMED) {
        Some((name, _)) => assert!(
            found
                .strip_prefix(&format!("{name}{MALFORMED}"))
                .is_some_and(|reason| !reason.is_empty()),
            "{found} for {row:?}"
        ),
        None => assert_eq!(found, script, "{row:?}"),
    }
}

static DECLARED: LazyLock<BTreeMap<String, Declaration>> = LazyLock::new(|| {
    rows("declarations")
        .iter()
        .map(|row| {
            let declaration = Declaration::new(
                text(get(row, "directory")),
                text(get(row, "key")),
                declared(get(row, "declared")),
            )
            .unwrap();
            (text(get(row, "label")).to_owned(), declaration)
        })
        .collect()
});

static REPLAYS: LazyLock<BTreeMap<String, (CaseFields, Option<String>)>> = LazyLock::new(|| {
    rows("replays")
        .iter()
        .map(|row| {
            let label = match get(row, "label") {
                Value::Null => None,
                label => Some(text(label).to_owned()),
            };
            let f = fields(get(row, "fields"));
            (f.name.clone(), (f, label))
        })
        .collect()
});

fn replay(name: &str) -> Case {
    Case::try_from(REPLAYS[name].0.clone()).unwrap()
}

#[test]
fn the_recording_names_the_blob_of_each_trace_model_and_loaded_module() {
    let blobs: BTreeMap<_, _> = recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .collect();
    for (path, id) in &blobs {
        let found = crate::quint_check::sweep_tests::source_blob(&top(), path).unwrap();
        assert_eq!(&found, id, "{path}");
    }
    let mut traces = 0;
    let mut models = BTreeSet::new();
    for declared in DECLARED.values() {
        let directory = declared.directory();
        let listing =
            fs::read_dir(top().join(directory)).unwrap_or_else(|e| panic!("{directory}: {e}"));
        for entry in listing {
            let name = entry
                .unwrap_or_else(|e| panic!("{directory}: {e}"))
                .file_name();
            if name.as_bytes().ends_with(ENDING.as_bytes()) {
                let path = format!("{directory}/{}", name.to_str().unwrap());
                assert!(blobs.contains_key(&path), "{path}");
                traces += 1;
            }
        }
        for trace in declared.traces() {
            let path = format!("quint/{}", trace.model());
            assert!(blobs.contains_key(&path), "{path}");
            models.insert(path);
        }
    }
    assert!(!blobs.contains_key("quint/check.py"));
    let modules = blobs
        .keys()
        .filter(|path| path.starts_with("quint/") && path.ends_with(".py"))
        .count();
    assert_eq!(modules, 48, "the count of modules the recorder loaded");
    assert_eq!(traces + models.len() + modules, blobs.len());
}

fn changed(
    original: &str,
    key: &str,
    (label, trace): (&str, &str),
    change: &Object,
) -> (Option<String>, String) {
    let [(kind, value)] = change.iter().collect::<Vec<_>>()[..] else {
        panic!("a change holds one member: {change:?}");
    };
    let edit = |edit: &dyn Fn(&mut Object)| {
        let mut data = json::parse(original).unwrap();
        let Value::Object(fixture) = &mut data else {
            panic!("a committed trace is an object")
        };
        edit(fixture);
        Some(json::line(&data))
    };
    match kind.to_string().as_str() {
        "text" => (Some(text(value).to_owned()), format!("{trace}{MALFORMED}")),
        "extra" => {
            assert_eq!(text(value), "extra");
            let names = format!("{label}: fixture names differ from the declaration");
            (None, names)
        }
        "meta" => {
            let [field, set] = array(value) else {
                panic!("{change:?}")
            };
            let written = edit(&|fixture| {
                let Some(Value::Object(meta)) = fixture.get_mut("#meta") else {
                    panic!("a committed trace holds #meta")
                };
                let Some(Value::Object(recorded)) = meta.get_mut(key) else {
                    panic!("a committed trace holds its key")
                };
                recorded.insert(text(field), set.clone());
            });
            let drifted = format!("{trace}: fixture model, recipe or bounds drifted");
            (written, drifted)
        }
        "states" => {
            assert_eq!(value, &Value::Integer(Integer::from(1u64)), "{change:?}");
            let written = edit(&|fixture| {
                let Some(Value::Array(states)) = fixture.get_mut("states") else {
                    panic!("a committed trace holds states")
                };
                states.truncate(1);
            });
            let short = format!("{trace}: fixture stopped before its final action");
            (written, short)
        }
        kind => panic!("unknown change {kind}"),
    }
}

fn copied(from: &Path, to: &Path) {
    let committed = crate::quint_check::sweep_tests::path_bytes(from)
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    let mut copy = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
        .unwrap();
    std::io::Write::write_all(&mut copy, &committed).unwrap();
}

#[test]
fn a_recorded_tuple_with_an_extra_element_is_refused_at_its_decoding() {
    let entry = r#"[["t", "a.qnt", {"steps": 1}, "extra"]]"#;
    let extended = json::parse(entry).unwrap();
    assert!(std::panic::catch_unwind(|| declared(&extended)).is_err());
    let entry = json::parse(r#"[["t", "a.qnt", {"steps": 1}]]"#).unwrap();
    assert_eq!(declared(&entry).len(), 1);
    let made = json::parse(r#"[["v", "dir", null, "extra"]]"#).unwrap();
    let scratch = Scratch::new("traces-decoding");
    let directory = scratch.0.join("made");
    assert!(std::panic::catch_unwind(|| make(&directory, array(&made))).is_err());
    let made = json::parse(r#"[["v", "dir", "content"]]"#).unwrap();
    let directory = scratch.0.join("carried");
    assert!(std::panic::catch_unwind(|| make(&directory, array(&made))).is_err());
    let change = json::parse(r#"{"meta": ["seed", "0x0", "extra"]}"#).unwrap();
    let original = r##"{"#meta": {"k": {}}, "states": []}"##;
    let refused = std::panic::catch_unwind(|| changed(original, "k", ("d", "t"), object(&change)));
    assert!(refused.is_err());
}

#[test]
fn a_directory_binds_or_is_refused_at_its_first_fault() {
    let declarations = rows("declarations");
    assert_eq!(declarations.len(), 10);
    for row in &declarations {
        let declared = &DECLARED[text(get(row, "label"))];
        let directory = top().join(declared.directory());
        let found = verify_fixtures(&directory, &source(), declared.key(), declared.traces());
        assert_eq!(found, Ok(()), "{row:?}");
        assert_eq!(text(get(row, "result")), "ok", "{row:?}");
    }
    let scratch = Scratch::new("traces-refusals");
    let refusals = rows("refusals");
    assert_eq!(refusals.len(), 121);
    let distinct: BTreeSet<_> = refusals.iter().map(json::line).collect();
    assert_eq!(distinct.len(), refusals.len());
    for row in &refusals {
        let label = text(get(row, "label"));
        let declared = &DECLARED[label];
        let directory = scratch.0.join(label);
        if !directory.exists() {
            DirBuilder::new().mode(0o700).create(&directory).unwrap();
            for trace in declared.traces() {
                let name = format!("{}{ENDING}", trace.name());
                let committed = top().join(declared.directory()).join(&name);
                copied(&committed, &directory.join(&name));
            }
        }
        let trace = text(get(row, "trace"));
        assert!(crate::paths::single(trace.as_ref()), "{row:?}");
        let path = directory.join(format!("{trace}{ENDING}"));
        let original = fs::read_to_string(&path).unwrap();
        let extra = directory.join(format!("extra{ENDING}"));
        let change = object(get(row, "change"));
        let (written, head) = changed(&original, declared.key(), (label, trace), change);
        let digest = match get(row, "sha256") {
            Value::Null => None,
            digest => Some(text(digest).to_owned()),
        };
        assert_eq!(
            written.as_deref().map(|w| python::hexdigest(w.as_bytes())),
            digest
        );
        match &written {
            Some(written) => fs::write(&path, written).unwrap(),
            None => fs::write(&extra, &original).unwrap(),
        }
        let found = outcome(verify_fixtures(
            &directory,
            &source(),
            declared.key(),
            declared.traces(),
        ));
        fs::write(&path, &original).unwrap();
        if written.is_none() {
            fs::remove_file(&extra).unwrap();
        }
        assert!(found.starts_with(&head), "{found} for {row:?}");
        assert_agrees(text(get(row, "result")), &found, row);
    }
}

#[test]
fn a_trace_requires_unique_members_and_an_array_of_state_objects() {
    let scratch = Scratch::new("quint-trace-shape");
    let model = b"module sample {}\n";
    fs::write(scratch.0.join("sample.qnt"), model).unwrap();
    let mut metadata = Object::new();
    metadata.insert("steps", Value::Integer(1u64.into()));
    let trace = Trace::new("case", "sample.qnt", metadata).unwrap();
    let path = scratch.0.join("case.itf.json");
    File::create_new(&path).unwrap();
    let digest = python::hexdigest(model);
    let head = format!(r##""#meta":{{"k":{{"steps":1,"model_sha256":"{digest}"}}}}"##);
    let verify = |fields: &str| {
        fs::write(&path, format!("{{{head},{fields}}}")).unwrap();
        verify_fixtures(&scratch.0, &scratch.0, "k", std::slice::from_ref(&trace))
    };
    assert_eq!(verify(r#""states":[{},{}]"#), Ok(()));
    for (fields, reason) in [
        (
            r#""states":"xx","states":[{},{}]"#,
            "repeated member states",
        ),
        (r#""states":[{"x":0,"x":1},{}]"#, "repeated member x"),
        (r#""states":"xx""#, "states is no array"),
        (r#""states":[{},true]"#, "a state is no object"),
    ] {
        assert_eq!(
            verify(fields),
            Err(Refusal(format!("case: fixture is malformed: {reason}")))
        );
    }
}

thread_local! {
    static PATCH: RefCell<Option<(String, Object)>> = const { RefCell::new(None) };
    static READS: Cell<usize> = const { Cell::new(0) };
}

fn recorded(case: &Case) -> Result<Declaration, Refusal> {
    let label = REPLAYS[&case.fields().name].1.as_deref().unwrap();
    let declared = &DECLARED[label];
    let mut traces = declared.traces().to_vec();
    PATCH.with_borrow(|patch| {
        if let Some((name, metadata)) = patch {
            let at = traces.iter().position(|t| t.name() == name).unwrap();
            traces[at] = Trace::new(name, traces[at].model(), metadata.clone()).unwrap();
        }
    });
    Declaration::new(declared.directory(), declared.key(), traces)
}

const BOUND: Family = Family {
    constants: &[],
    module: &Module {
        witness_model: None,
        cases: |_| Ok(Vec::new()),
    },
    inputs: |case, _| {
        READS.set(READS.get() + 1);
        Ok(vec![("seen".into(), case.fields().name.clone())])
    },
    argv: |_, _, _, _, _| Ok(Vec::new()),
    binds_traces: Traces::Bound(recorded),
};
const NONE: Family = Family {
    binds_traces: Traces::None,
    ..BOUND
};
const PENDING: Family = Family {
    binds_traces: Traces::Pending,
    ..BOUND
};
const MADE: Dispatch = Dispatch(&[
    ("binder", &BOUND),
    ("creation", &BOUND),
    ("detect", &BOUND),
    ("keyops", &BOUND),
    ("loss", &BOUND),
    ("route", &BOUND),
    ("session", &NONE),
    ("standbys", &BOUND),
    ("tenure", &BOUND),
]);
const PENDING_ROWS: Dispatch = Dispatch(&[("loss", &PENDING)]);
const NONE_ROWS: Dispatch = Dispatch(&[("loss", &NONE)]);
const SESSION_ALONE: Dispatch = Dispatch(&[("session", &NONE)]);
const FIRST: Family = Family {
    binds_traces: Traces::Bound(|_| Err(Refusal("the first declaration is refused".into()))),
    ..BOUND
};
const SECOND: Family = Family {
    binds_traces: Traces::Bound(|_| Err(Refusal("the second declaration is refused".into()))),
    ..BOUND
};
const REFUSING: Dispatch = Dispatch(&[("binder", &FIRST), ("creation", &SECOND)]);
/// Two traces of three steps each, of which the replay drives the leading two of `cut` and all of `whole`.
const PARTIAL: Family = Family {
    binds_traces: Traces::Bound(|_| {
        let mut metadata = Object::new();
        metadata.insert("steps", Value::Integer(Integer::from(3u64)));
        let cut = Trace::new("cut", "loss.qnt", metadata.clone())?.driven(2)?;
        let whole = Trace::new("whole", "loss.qnt", metadata)?;
        Declaration::new("fixtures", "loss", vec![cut, whole])
    }),
    ..BOUND
};
const PARTIAL_ROWS: Dispatch = Dispatch(&[("loss", &PARTIAL)]);

/// A replay's steps are those its traces declare as driven, and each trace keeps its own count. The judge takes a
/// report of the driven steps and refuses one that counts every step the traces hold.
#[test]
fn a_replay_that_drives_leading_steps_reports_those_and_no_others() {
    let case = replay("loss-replay");
    let of = |count: u64| Integer::from(count);
    let driven = PARTIAL_ROWS.replay_steps(&case).unwrap();
    assert_eq!(driven, Some(vec![of(2), of(3)]));
    let declared = PARTIAL_ROWS.replay_traces(&case).unwrap().unwrap();
    assert!(declared.traces().iter().all(|t| *t.steps() == of(3)));
    let judged = |actions: u64| {
        let report = format!("core replay: traces=2 actions={actions} agreement=all");
        let log = format!("{report}\ntest result: ok. 1 passed;\n");
        let session = SessionModel::no_session();
        judge(&PARTIAL_ROWS, &case, &log, &Value::Integer(of(0)), &session)
    };
    let facts = judged(5).unwrap();
    assert_eq!(facts.get("actions"), Some(&Value::Integer(of(5))));
    let refused = "loss-replay: core replay failed or reported no agreement";
    assert_eq!(judged(6), Err(Refused::Mismatch(refused.into())));
}

fn bound(name: &str, patch: Option<(String, Object)>) -> Result<InputTexts, Refusal> {
    let healthy = patch.is_none();
    PATCH.set(patch);
    let before = READS.get();
    let found = MADE.inputs(&replay(name), &source());
    PATCH.set(None);
    assert_eq!(READS.get(), before + usize::from(healthy), "{name}");
    assert_eq!(found.is_ok(), healthy, "{name}: {found:?}");
    found
}

#[test]
fn a_replay_s_inputs_bind_its_traces_first() {
    let inputs = rows("inputs");
    assert_eq!(inputs.len(), 16);
    let mut healthy: BTreeSet<_> = REPLAYS
        .iter()
        .filter(|(_, (_, label))| label.is_some())
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(healthy.len(), 9);
    let mut patched = BTreeMap::new();
    for row in &inputs {
        let name = text(get(row, "case"));
        let label = text(get(row, "label"));
        assert_eq!(REPLAYS[name].1.as_deref(), Some(label));
        let changed = array(get(row, "changed"));
        assert!(changed.len() <= 1);
        let patch = changed.first().map(|entry| {
            let [trace, metadata] = array(entry) else {
                panic!("expected [trace, metadata]: {entry:?}");
            };
            (text(trace).to_owned(), object(metadata).clone())
        });
        let result = text(get(row, "result"));
        match &patch {
            None => {
                assert_eq!(result, "ok", "{row:?}");
                assert!(healthy.remove(name), "a second healthy row of {name}");
            }
            Some((trace, metadata)) => {
                let declared = DECLARED[label].traces().iter();
                let at = declared.clone().find(|t| t.name() == trace).unwrap();
                assert_ne!(at.metadata(), metadata, "{row:?}");
                let drifted = format!("{trace}: fixture model, recipe or bounds drifted");
                assert_eq!(result, drifted, "{row:?}");
                patched.insert(name.to_owned(), (trace.clone(), metadata.clone()));
            }
        }
        match bound(name, patch) {
            Ok(texts) => assert_eq!(texts, [("seen".into(), name.to_owned())]),
            Err(refusal) => assert_eq!(refusal.to_string(), result),
        }
    }
    assert!(healthy.is_empty(), "no healthy row of {healthy:?}");
    assert_eq!(patched.len(), 7);
    for (name, other) in [
        ("detect-replay", "route-replay"),
        ("route-replay", "detect-replay"),
    ] {
        let (trace, metadata) = patched[other].clone();
        let drifted = format!("{trace}: fixture model, recipe or bounds drifted");
        let found = bound(name, Some((trace, metadata)));
        assert_eq!(found.unwrap_err().to_string(), drifted, "{name}");
    }
    let case = replay("loss-replay");
    let pending = "loss-replay: the loss replay requires committed traces";
    let before = READS.get();
    let refused = PENDING_ROWS.inputs(&case, &source()).unwrap_err();
    assert_eq!(refused.to_string(), pending);
    let refused = PENDING_ROWS.replay_traces(&case).unwrap_err();
    assert_eq!(refused.to_string(), pending);
    let refused = PENDING_ROWS.replay_steps(&case).unwrap_err();
    assert_eq!(refused.to_string(), pending);
    assert_eq!(READS.get(), before);
    assert_eq!(
        NONE_ROWS.inputs(&case, &source()).unwrap(),
        [("seen".into(), "loss-replay".into())]
    );
    assert_eq!(READS.get(), before + 1);
    assert_eq!(NONE_ROWS.replay_traces(&case).unwrap(), None);
    assert_eq!(NONE_ROWS.replay_steps(&case).unwrap(), None);
    let mut f = case.fields().clone();
    f.name = DETECT_WITNESS_REPLAY.into();
    let reserved = Case::try_from(f).unwrap();
    let pending = "detect-witness-replay: the loss replay requires committed traces";
    for rows in [&NONE_ROWS, &PENDING_ROWS] {
        let refused = rows.inputs(&reserved, &source()).unwrap_err();
        assert_eq!(refused.to_string(), pending);
        let refused = rows.replay_traces(&reserved).unwrap_err();
        assert_eq!(refused.to_string(), pending);
        let refused = rows.replay_steps(&reserved).unwrap_err();
        assert_eq!(refused.to_string(), pending);
    }
    assert_eq!(READS.get(), before + 1);
}

#[test]
fn a_replay_takes_the_declaration_of_its_own_family() {
    let rows = [
        ("binder", "the first declaration is refused"),
        ("creation", "the second declaration is refused"),
    ];
    for (family, refusal) in rows {
        for name in ["binder-replay", "creation-replay"] {
            let mut f = REPLAYS[name].0.clone();
            f.family = family.into();
            let case = Case::try_from(f).unwrap();
            let before = READS.get();
            let refused = REFUSING.inputs(&case, &source()).unwrap_err();
            assert_eq!(refused.to_string(), refusal);
            let refused = REFUSING.replay_traces(&case).unwrap_err();
            assert_eq!(refused.to_string(), refusal);
            let refused = REFUSING.replay_steps(&case).unwrap_err();
            assert_eq!(refused.to_string(), refusal);
            assert_eq!(READS.get(), before);
        }
    }
}

#[test]
fn an_altered_replay_named_for_the_detect_witnesses_is_refused_whatever_family_owns_it() {
    let altered = |recorded: &str, name: &str| {
        let mut f = REPLAYS[recorded].0.clone();
        f.name = name.into();
        f.extra = "  val more = true\n".into();
        Case::try_from(f).unwrap()
    };
    let command = |rows: &Dispatch, case: &Case| {
        rows.command(case, OsStr::new("quint"), Path::new("/run"), None, None)
    };
    let sentence = format!(
        "{DETECT_WITNESS_REPLAY}: a replay of committed traces applies no mutation, recipe or extra text"
    );
    for rows in [&MADE, &DISPATCH] {
        for owner in ["connect-replay", DETECT_WITNESS_REPLAY] {
            let case = altered(owner, DETECT_WITNESS_REPLAY);
            let refused = rows.inputs(&case, &source()).unwrap_err();
            assert_eq!(refused.to_string(), sentence, "{owner}");
            assert_eq!(rows.replay_traces(&case), Err(refused.clone()), "{owner}");
            assert_eq!(rows.replay_steps(&case), Err(refused.clone()), "{owner}");
            assert_eq!(command(rows, &case), Err(refused), "{owner}");
        }
        let unbound = altered("connect-replay", "connect-replay");
        assert_eq!(rows.replay_traces(&unbound), Ok(None));
    }
}

#[test]
fn a_replay_counts_the_steps_of_its_own_model() {
    let replays = rows("replays");
    assert_eq!(replays.len(), 10);
    assert_eq!(REPLAYS.len(), replays.len());
    let raw: BTreeMap<_, _> = rows("declarations")
        .into_iter()
        .map(|row| (text(get(&row, "label")).to_owned(), row))
        .collect();
    for row in &replays {
        let name = text(get(get(row, "fields"), "name"));
        let case = replay(name);
        let f = case.fields();
        let expected = REPLAYS[name]
            .1
            .as_deref()
            .map(|label| DECLARED[label].clone());
        let found = MADE.replay_traces(&case).unwrap();
        assert_eq!(found, expected);
        if let Some(found) = &found {
            let raw = &raw[text(get(row, "label"))];
            let directory = (found.directory(), found.key());
            assert_eq!(
                directory,
                (text(get(raw, "directory")), text(get(raw, "key")))
            );
            let entries = array(get(raw, "declared"));
            assert_eq!(found.traces().len(), entries.len());
            for (trace, entry) in found.traces().iter().zip(entries) {
                let [name, model, metadata] = array(entry) else {
                    panic!("{entry:?}")
                };
                let held = (trace.name(), trace.model(), trace.metadata());
                assert_eq!(held, (text(name), text(model), object(metadata)));
            }
        }
        let steps = MADE
            .replay_steps(&case)
            .unwrap()
            .map(|steps| Value::Array(steps.into_iter().map(Value::Integer).collect()));
        assert_eq!(steps.as_ref().unwrap_or(&Value::Null), get(row, "steps"));
        if f.family == "session" {
            assert_eq!(DISPATCH.replay_traces(&case).unwrap(), None);
            assert_eq!(DISPATCH.replay_steps(&case).unwrap(), None);
            assert_eq!(SESSION_ALONE.replay_traces(&case).unwrap(), None);
        } else {
            let refusal = format!("{name}: family {} is not registered", f.family);
            let refused = SESSION_ALONE.replay_traces(&case).unwrap_err();
            assert_eq!(refused.to_string(), refusal);
            let refused = SESSION_ALONE.replay_steps(&case).unwrap_err();
            assert_eq!(refused.to_string(), refusal);
            let refused = SESSION_ALONE.inputs(&case, &source()).unwrap_err();
            assert_eq!(refused.to_string(), refusal);
        }
        let mut other = f.clone();
        other.command = Command::Typecheck;
        other.family = "nope".into();
        let other = Case::try_from(other).unwrap();
        assert_eq!(DISPATCH.replay_traces(&other).unwrap(), None);
        assert_eq!(DISPATCH.replay_steps(&other).unwrap(), None);
    }
}

fn make(directory: &Path, entries: &[Value]) {
    DirBuilder::new().mode(0o700).create(directory).unwrap();
    for entry in entries {
        let [name, kind, content] = array(entry) else {
            panic!("expected [name, kind, content]: {entry:?}");
        };
        let path = directory.join(text(name));
        match text(kind) {
            "dir" => {
                assert_eq!(content, &Value::Null, "{entry:?}");
                DirBuilder::new().mode(0o700).create(&path).unwrap();
            }
            "link" => symlink(text(content), &path).unwrap(),
            "bytes" => fs::write(&path, bytes(text(content))).unwrap(),
            "text" => fs::write(&path, text(content)).unwrap(),
            "unreadable" => {
                fs::write(&path, text(content)).unwrap();
                fs::set_permissions(&path, Permissions::from_mode(0o000)).unwrap();
            }
            kind => panic!("unknown kind {kind}"),
        }
    }
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect()
}

struct Made {
    scratch: Scratch,
    traces: Vec<Trace>,
}

impl Made {
    fn new(row: &Value) -> Self {
        let scratch = Scratch::new("traces-states");
        make(&scratch.0.join("quint"), array(get(row, "models")));
        let fixtures = scratch.0.join("fixtures");
        match get(row, "files") {
            Value::Array(entries) => make(&fixtures, entries),
            files if text(files) == "file" => drop(File::create(&fixtures).unwrap()),
            files => assert_eq!(text(files), "absent"),
        }
        Self {
            scratch,
            traces: declared(get(row, "declared")),
        }
    }

    fn fixtures(&self) -> PathBuf {
        self.scratch.0.join("fixtures")
    }

    fn verify(&self) -> String {
        self.verify_with(&self.traces)
    }

    fn verify_with(&self, traces: &[Trace]) -> String {
        let source = self.scratch.0.join("quint");
        outcome(verify_fixtures(&self.fixtures(), &source, "k", traces))
    }

    fn opened(&self, traces: &[Trace]) -> (String, Vec<String>) {
        OPENED.set(Some(Vec::new()));
        let found = self.verify_with(traces);
        let opened = OPENED.take().unwrap().into_iter().map(|path| {
            let path = path.strip_prefix(&self.scratch.0).unwrap();
            path.display().to_string()
        });
        (found, opened.collect())
    }
}

const DIFFERENT: [(&str, &str); 3] = [
    ("a declared model that is a link", "end"),
    ("a declared trace that is a link", "end"),
    ("a trace nested 1000 deep", "ok"),
];

fn difference(row: &Value) -> Option<&'static str> {
    let label = text(get(row, "label"));
    DIFFERENT.iter().find(|(l, _)| *l == label).map(|(_, d)| *d)
}

fn state(label: &str) -> Value {
    rows("states")
        .into_iter()
        .find(|row| text(get(row, "label")) == label)
        .unwrap()
}

#[test]
fn each_state_of_a_made_directory_gives_the_runner_s_result() {
    let states = rows("states");
    assert_eq!(states.len(), 55);
    let labels: BTreeSet<_> = states.iter().map(|row| text(get(row, "label"))).collect();
    assert_eq!(labels.len(), states.len());
    let mut held = 0;
    for row in &states {
        if let (Some(result), None) = (object(row).get("result"), difference(row)) {
            let actual = Made::new(row).verify();
            match text(get(row, "label")) {
                "states that are an object" | "states that are a text" => {
                    assert_eq!(text(result), "ok");
                    assert_eq!(actual, "t: fixture is malformed: states is no array");
                }
                "a repeated key takes its last value" => {
                    assert_eq!(text(result), "ok");
                    assert_eq!(actual, "t: fixture is malformed: repeated member k");
                }
                _ => assert_agrees(text(result), &actual, row),
            }
            held += 1;
        }
    }
    assert_eq!(held, 46);
    let mut made = Made::new(&state("the declared traces"));
    let fixtures = made.fixtures();
    made.traces[1] = Trace::new("\u{fffd}v", "b.qnt", made.traces[1].metadata().clone()).unwrap();
    let spelled = fixtures.join("\u{fffd}v.itf.json");
    fs::rename(fixtures.join("u.itf.json"), &spelled).unwrap();
    assert_eq!(made.verify(), "ok");
    fs::rename(spelled, fixtures.join(OsStr::from_bytes(b"\xffv.itf.json"))).unwrap();
    let names = "fixtures: fixture names differ from the declaration";
    assert_eq!(made.opened(&made.traces), (names.into(), vec![]));
}

const BOUND_BYTES: u64 = 67_108_864;

const ENDS: [(&str, &str, &str, &str); 8] = [
    (
        "a declared model missing ahead of a malformed trace",
        "quint/b.qnt",
        " cannot be read: ",
        "FileNotFoundError",
    ),
    (
        "a declared model that is a directory",
        "quint/b.qnt",
        " is no regular file",
        "IsADirectoryError",
    ),
    (
        "a declared model that is a link",
        "quint/b.qnt",
        " cannot be read: ",
        "ok",
    ),
    (
        "a declared trace that is a directory",
        "fixtures/t.itf.json",
        " is no regular file",
        "IsADirectoryError",
    ),
    (
        "a declared trace that is a link",
        "fixtures/t.itf.json",
        " cannot be read: ",
        "ok",
    ),
    (
        "a declared trace that is a dangling link",
        "fixtures/t.itf.json",
        " cannot be read: ",
        "FileNotFoundError",
    ),
    (
        "a declared trace that is unreadable",
        "fixtures/t.itf.json",
        " cannot be read: ",
        "PermissionError",
    ),
    (
        "a trace nested 1001 deep",
        "fixtures/t.itf.json",
        ": ",
        "RecursionError",
    ),
];

/// The unreadable cases probe read access because a privileged process can read a mode-000 file.
fn denied(path: &Path) -> bool {
    match File::open(path) {
        Ok(_) => false,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => true,
        Err(e) => panic!("{}: {e}", path.display()),
    }
}

fn probed(path: &Path) -> String {
    let refused = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .unwrap_err();
    let code = refused.raw_os_error().unwrap();
    let shown = refused.to_string();
    let suffix = format!(" (os error {code})");
    shown.strip_suffix(&suffix).unwrap().to_owned()
}

#[test]
fn each_end_is_refused_by_its_path() {
    let mut reached = BTreeSet::new();
    let states = rows("states");
    for row in &states {
        let label = text(get(row, "label"));
        if difference(row) == Some("ok") {
            assert_eq!(Made::new(row).verify(), "ok", "{row:?}");
            continue;
        }
        let Some((_, file, reason, script)) = ENDS.iter().find(|(l, ..)| *l == label) else {
            assert!(object(row).get("result").is_some(), "{row:?}");
            continue;
        };
        let recorded = object(row).get("end").or_else(|| object(row).get("result"));
        assert_eq!(recorded.map(text), Some(*script), "{row:?}");
        let made = Made::new(row);
        let path = made.scratch.0.join(file);
        let found = made.verify();
        let head = format!("{}{reason}", path.display());
        if label.ends_with("unreadable") && !denied(&path) {
            assert_eq!(found, "ok", "{row:?}");
        } else if *reason == " cannot be read: " {
            assert_eq!(found, format!("{head}{}", probed(&path)), "{row:?}");
        } else if *reason == ": " {
            let shown = found
                .strip_prefix(&head)
                .unwrap_or_else(|| panic!("{found}"));
            assert!(shown.contains(json::DEPTH_REASON), "{found}");
        } else {
            assert_eq!(found, head, "{row:?}");
        }
        assert!(!found.contains("(os error"), "{found}");
        assert!(reached.insert(label), "a second row of {label}");
    }
    assert_eq!(reached.len(), ENDS.len());
}

#[test]
fn a_trace_or_a_model_past_the_bound_is_refused_by_its_path() {
    assert_eq!(LIMIT, BOUND_BYTES);
    #[cfg(target_os = "linux")]
    assert_eq!(crate::gameday::FILE_LIMIT, BOUND_BYTES);
    let bound = usize::try_from(BOUND_BYTES).unwrap();
    let refused = |path: &Path| format!("{} holds more than {BOUND_BYTES} bytes", path.display());
    let made = Made::new(&state("the declared traces"));
    let trace = made.fixtures().join("t.itf.json");
    let committed = fs::read(&trace).unwrap();
    let padded = [vec![b' '; bound - committed.len()], committed.clone()].concat();
    fs::write(&trace, &padded).unwrap();
    assert_eq!(made.verify(), "ok");
    let file = File::options().write(true).open(&trace).unwrap();
    file.set_len(BOUND_BYTES + 1).unwrap();
    assert_eq!(made.verify(), refused(&trace));
    let made = Made::new(&state("the declared traces"));
    let model = made.scratch.0.join("quint/a.qnt");
    let file = File::options().write(true).open(&model).unwrap();
    file.set_len(BOUND_BYTES).unwrap();
    assert_eq!(made.verify(), "t: fixture model, recipe or bounds drifted");
    let trace = made.fixtures().join("t.itf.json");
    let committed = fs::read_to_string(&trace).unwrap();
    let digest = python::hexdigest(b"module a {}\n");
    let whole = python::hexdigest(&fs::read(&model).unwrap());
    assert!(committed.contains(&digest));
    fs::write(&trace, committed.replace(&digest, &whole)).unwrap();
    assert_eq!(made.verify(), "ok");
    file.set_len(BOUND_BYTES + 1).unwrap();
    assert_eq!(made.verify(), refused(&model));
}

#[test]
fn a_declaration_gives_each_trace_its_steps() {
    let metadata = |text: &str| {
        let Value::Object(metadata) = json::parse(text).unwrap() else {
            panic!("{text}")
        };
        metadata
    };
    let steps = |text: &str| Trace::new("t", "a.qnt", metadata(text)).map(|t| t.steps().clone());
    assert_eq!(steps(r#"{"recipe": ["x", "y"]}"#), Ok(Integer::from(2u64)));
    assert_eq!(steps(r#"{"recipe": "xyz"}"#), Ok(Integer::from(3u64)));
    assert_eq!(
        steps(r#"{"recipe": [], "steps": 24}"#),
        Ok(Integer::from(24u64))
    );
    assert_eq!(steps(r#"{"steps": 0}"#), Ok(Integer::from(0u64)));
    let refused = |text: &str| steps(text).unwrap_err().to_string();
    assert_eq!(
        refused(r#"{"steps": -1}"#),
        "t: declared steps must not be negative"
    );
    assert_eq!(
        refused(r#"{"seed": "0x1"}"#),
        "t: a declaration gives steps or a recipe"
    );
    assert_eq!(
        refused(r#"{"steps": 24.0}"#),
        "t: declared steps must be an integer"
    );
    assert_eq!(
        refused(r#"{"recipe": 2}"#),
        "t: a declared recipe needs a length"
    );
    let trace = Trace::new("t", "a.qnt", metadata(r#"{"steps": 1}"#)).unwrap();
    assert!(trace.clone().driven(1).is_ok());
    assert_eq!(
        trace.clone().driven(2).unwrap_err(),
        Refusal("t: a replay drives 2 steps of a trace of 1".into())
    );
    assert_eq!(
        Declaration::new("d", "k", vec![trace.clone(), trace.clone()]).unwrap_err(),
        Refusal("t: declared twice".into())
    );
    let declaration = Declaration::new("d", "k", vec![trace.clone()]).unwrap();
    assert_eq!(
        (
            declaration.directory(),
            declaration.key(),
            declaration.traces()
        ),
        ("d", "k", &[trace][..])
    );
    let [held] = declaration.traces() else {
        panic!("{declaration:?}")
    };
    let raw = ("t", "a.qnt", &metadata(r#"{"steps": 1}"#));
    assert_eq!((held.name(), held.model(), held.metadata()), raw);
}

#[test]
fn each_file_opens_once_in_the_runner_s_order() {
    let all = ["quint/a.qnt", "quint/b.qnt", "fixtures/t.itf.json"];
    let made = Made::new(&state("the declared traces"));
    let (found, opened) = made.opened(&made.traces);
    assert_eq!(found, "ok");
    assert_eq!(opened, [&all[..], &["fixtures/u.itf.json"]].concat());
    let reversed = [made.traces[1].clone(), made.traces[0].clone()];
    let (found, opened) = made.opened(&reversed);
    assert_eq!(found, "ok");
    let backwards = [all[1], all[0], "fixtures/u.itf.json", all[2]];
    assert_eq!(opened, backwards);
    let shared = [
        made.traces[0].clone(),
        Trace::new("u", "a.qnt", made.traces[1].metadata().clone()).unwrap(),
    ];
    let (found, opened) = made.opened(&shared);
    assert_eq!(found, "u: fixture model, recipe or bounds drifted");
    assert_eq!(opened, [all[0], all[2], "fixtures/u.itf.json"]);
    // `b.qnt` is a source of `t`, pinned whole, and the model of `u`, pinned by its first module.
    let pinned = [vec![made.traces[0].clone()], vec![made.traces[1].clone()]];
    let [beside, alone] = pinned.map(|traces| Declaration::new("", "k", traces).unwrap());
    let beside = beside.beside(&[Source {
        file: "b.qnt",
        member: "b_sha256",
    }]);
    let pinned = [beside.traces(), alone.traces()].concat();
    let (found, opened) = made.opened(&pinned);
    assert_eq!(found, "t: fixture model, recipe or bounds drifted");
    assert_eq!(opened, all);
    let twice = [made.traces[0].clone(), made.traces[0].clone()];
    assert_eq!(made.opened(&twice), ("t: declared twice".into(), vec![]));
    let trace = made.fixtures().join("t.itf.json");
    let committed = fs::read_to_string(&trace).unwrap();
    let u = made.fixtures().join("u.itf.json");
    fs::remove_file(&u).unwrap();
    DirBuilder::new().mode(0o700).create(&u).unwrap();
    fs::write(&trace, committed.replace(r#"["x", "y"]"#, r#"["x", "z"]"#)).unwrap();
    let (found, opened) = made.opened(&made.traces);
    assert_eq!(found, "t: fixture model, recipe or bounds drifted");
    assert_eq!(opened, all);
    let short = r#""states": [{}, {}]"#;
    fs::write(
        &trace,
        committed.replace(r#""states": [{}, {}, {}]"#, short),
    )
    .unwrap();
    assert!(fs::read_to_string(&trace).unwrap().contains(short));
    let (found, opened) = made.opened(&made.traces);
    assert_eq!(found, "t: fixture stopped before its final action");
    assert_eq!(opened, all);
    fs::write(&trace, "[]").unwrap();
    let (found, opened) = made.opened(&made.traces);
    assert!(found.starts_with(&format!("t{MALFORMED}")), "{found}");
    assert_eq!(opened, all);
    let source = made.scratch.0.join("quint/b.qnt");
    fs::remove_file(&source).unwrap();
    fs::remove_dir(&u).unwrap();
    let (found, opened) = made.opened(beside.traces());
    let head = format!("{} cannot be read: ", source.display());
    assert!(found.starts_with(&head), "{found}");
    assert_eq!(opened, all[..2]);
    let made = Made::new(&state("the declared traces"));
    let renamed = made.fixtures().join("v.itf.json");
    fs::rename(made.fixtures().join("u.itf.json"), renamed).unwrap();
    fs::remove_file(made.scratch.0.join("quint/b.qnt")).unwrap();
    let names = "fixtures: fixture names differ from the declaration";
    assert_eq!(made.opened(&made.traces), (names.into(), vec![]));
}

#[test]
fn a_trace_is_read_as_strict_utf_8_and_a_failed_reservation_names_its_path() {
    let made = Made::new(&state("the declared traces"));
    let trace = made.fixtures().join("t.itf.json");
    let committed = fs::read(&trace).unwrap();
    let padded = |pad: &[u8]| [b"{\"pad\": \"".as_slice(), pad, b"\", ", &committed[1..]].concat();
    fs::write(&trace, padded(b"a")).unwrap();
    assert_eq!(made.verify(), "ok");
    fs::write(&trace, padded(b"\xff")).unwrap();
    assert!(made.verify().starts_with(&format!("t{MALFORMED}")));
    let zeros = vec!["0"; 50_000].join(", ");
    let wide = format!("{{\"pad\": [{zeros}], ");
    fs::write(&trace, [wide.as_bytes(), &committed[1..]].concat()).unwrap();
    assert_eq!(made.verify(), "ok");
    let found = crate::heap::limited(1 << 19, || made.verify());
    assert!(
        found.starts_with(&format!("{}: ", trace.display()))
            && found.ends_with("do not fit in memory"),
        "{found}"
    );
}

#[test]
fn a_listing_lists_nothing_or_is_refused_with_its_directory() {
    let made = Made::new(&state("the declared traces"));
    let source = made.scratch.0.join("quint");
    let fixtures = made.fixtures();
    let denied = format!("{}: Permission denied", fixtures.display());
    fs::set_permissions(&fixtures, Permissions::from_mode(0o300)).unwrap();
    let scan_denied = fs::read_dir(&fixtures).is_err();
    let found = made.verify();
    fs::set_permissions(&fixtures, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(found, if scan_denied { &denied } else { "ok" });
    assert_eq!(made.verify(), "ok");
    let outer = made.scratch.0.join("outer");
    DirBuilder::new().mode(0o700).create(&outer).unwrap();
    let inner = outer.join("fixtures");
    DirBuilder::new().mode(0o700).create(&inner).unwrap();
    let empty = || outcome(verify_fixtures(&inner, &source, "k", &[]));
    assert_eq!(empty(), "ok");
    fs::set_permissions(&outer, Permissions::from_mode(0o600)).unwrap();
    let status_denied = fs::metadata(&inner).is_err();
    let found = empty();
    fs::set_permissions(&outer, Permissions::from_mode(0o700)).unwrap();
    if status_denied {
        let head = format!("{}: ", inner.display());
        assert!(found.starts_with(&head), "{found}");
    } else {
        assert_eq!(found, "ok");
    }
    let looped = made.scratch.0.join("looped");
    symlink("looped", &looped).unwrap();
    let listed = |traces: &[Trace]| outcome(verify_fixtures(&looped, &source, "k", traces));
    assert_eq!(listed(&[]), "ok");
    let names = "looped: fixture names differ from the declaration";
    assert_eq!(listed(&made.traces), names);
    let nul = Path::new(OsStr::from_bytes(b"fix\0tures"));
    assert_eq!(outcome(verify_fixtures(nul, &source, "k", &[])), "ok");
    let below = source.join("a.qnt/fixtures");
    let status = fs::metadata(&below).unwrap_err();
    assert_eq!(status.raw_os_error(), Some(libc::ENOTDIR));
    assert_eq!(outcome(verify_fixtures(&below, &source, "k", &[])), "ok");
    let below = outcome(verify_fixtures(&below, &source, "k", &made.traces));
    assert_eq!(below, "fixtures: fixture names differ from the declaration");
}

fn system(e: &io::Error) -> String {
    let code = e.raw_os_error().unwrap();
    let shown = e.to_string();
    let suffix = format!(" (os error {code})");
    shown.strip_suffix(&suffix).unwrap().to_owned()
}

fn unreached() -> io::Result<Vec<OsString>> {
    panic!("the scan runs behind a failed or absent status")
}

#[test]
fn a_listing_classifies_each_status_and_scan_error() {
    let raw = io::Error::from_raw_os_error;
    for code in [libc::ENOENT, libc::ENOTDIR, libc::EBADF, libc::ELOOP] {
        assert!(ownership::ignored(&raw(code)), "{code}");
    }
    for code in [libc::EINVAL, libc::EACCES, libc::EIO] {
        assert!(!ownership::ignored(&raw(code)), "{code}");
        let refused = Refusal(format!("d: {}", system(&raw(code))));
        let found = classified(Path::new("d"), Err(raw(code)), unreached);
        assert_eq!(found, Err(refused));
    }
    assert_eq!(classified(Path::new("d"), Ok(None), unreached), Ok(vec![]));
    let file = classified(Path::new("d"), Ok(Some(false)), unreached);
    assert_eq!(file, Ok(vec![]));
    for code in [libc::EACCES, libc::EIO] {
        let failed = classified(Path::new("d"), Ok(Some(true)), || Err(raw(code)));
        assert_eq!(failed, Err(Refusal(format!("d: {}", system(&raw(code))))));
    }
    let names = classified(Path::new("d"), Ok(Some(true)), || Ok(vec!["t".into()]));
    assert_eq!(names, Ok(vec![OsString::from("t")]));
    assert_eq!(spelled(Path::new("")), Path::new("."));
    assert_eq!(spelled(Path::new("d")), Path::new("d"));
    assert_eq!(listed(Path::new("")), listed(Path::new(".")));
}

#[test]
fn the_reader_refuses_a_pipe_a_nul_byte_a_grown_file_and_a_failed_close() {
    let made = Made::new(&state("the declared traces"));
    let source = made.scratch.0.join("quint");
    let fixtures = made.fixtures();
    let fifo = |path: &Path| {
        fs::remove_file(path).unwrap();
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a NUL-terminated path that outlives the call, which reads it alone.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    };
    let bounded = |traces: Vec<Trace>| {
        let (fixtures, source) = (fixtures.clone(), source.clone());
        let (sent, received) = mpsc::channel();
        std::thread::spawn(move || {
            sent.send(outcome(verify_fixtures(&fixtures, &source, "k", &traces)))
                .unwrap();
        });
        received.recv_timeout(Duration::from_secs(30)).unwrap()
    };
    let model = source.join("b.qnt");
    fifo(&model);
    let piped = format!("{} is no regular file", model.display());
    assert_eq!(bounded(made.traces.clone()), piped);
    let trace = fixtures.join("u.itf.json");
    fifo(&trace);
    let mut traces = made.traces.clone();
    traces[1] = Trace::new("u", "a.qnt", traces[1].metadata().clone()).unwrap();
    assert_eq!(
        bounded(traces),
        format!("{} is no regular file", trace.display())
    );
    let mut traces = made.traces.clone();
    traces[0] = Trace::new("t", "a\0.qnt", traces[0].metadata().clone()).unwrap();
    let nul = source.join("a\0.qnt");
    let held = format!("{}: the path holds a NUL byte", nul.display());
    assert_eq!(made.verify_with(&traces), held);
    let path = Path::new("p");
    let mut grown = io::Cursor::new(vec![7u8; 10]);
    let found = sized(&mut grown, 4, path).unwrap_err();
    assert_eq!(found, Refusal("p grew while it was read".into()).into());
    assert_eq!(grown.position(), 5);
    assert_eq!(
        sized(io::Cursor::new(vec![7u8; 4]), 4, path),
        Ok(vec![7; 4])
    );
    let mut shrunk = io::Cursor::new(vec![7u8; 3]);
    let found = sized(&mut shrunk, 4, path).unwrap_err();
    assert_eq!(found, Refusal("p shrank while it was read".into()).into());
    assert_eq!(shrunk.position(), 3);
    assert_eq!(sized(io::Cursor::new(Vec::new()), 0, path), Ok(Vec::new()));
    #[cfg(target_os = "linux")]
    if fs::metadata("/proc/self/status").is_ok_and(|status| status.len() == 0) {
        let status = Path::new("/proc/self/status");
        let found = read(status).unwrap_err();
        assert_eq!(
            found,
            Refusal("/proc/self/status grew while it was read".into())
        );
    }
    let eio = || io::Error::from_raw_os_error(libc::EIO);
    let close = Refusal(format!("p: {}", system(&eio())));
    assert_eq!(closed(Ok(vec![1]), Err(eio()), path), Err(close.clone()));
    let earlier = Refusal("earlier".into());
    let unfilled = || Err(earlier.clone().into());
    assert_eq!(closed(unfilled(), Err(eio()), path), Err(close));
    assert_eq!(closed(unfilled(), Ok(()), path), Err(earlier.clone()));
    assert_eq!(closed(Ok(vec![1]), Ok(()), path), Ok(vec![1]));
    let missing = source.join("c.qnt");
    let found = read(&missing).unwrap_err().to_string();
    let enoent = system(&io::Error::from_raw_os_error(libc::ENOENT));
    assert_eq!(
        found,
        format!("{} cannot be read: {enoent}", missing.display())
    );
}

/// The binder's read leaves the thread's note only where it returns its refused reservation,
/// behind a close that succeeded. Under the thread's limit the reader is refused its one
/// reservation of the file's size and one byte. With a close that succeeds the read returns
/// that refusal and leaves the note, which one call takes. Where the close fails, the read
/// returns the close's refusal and leaves no note, and the listing tells a read that found
/// no room from a refusal by that note alone, so it ends on the close's refusal with the
/// status of a refusal. A binder that sets the note at the reservation leaves it behind the
/// failed close, for a sentence that is the close's.
#[cfg(target_os = "linux")]
#[test]
fn a_read_whose_reservation_is_refused_leaves_its_note_only_behind_a_good_close() {
    use super::super::dispatch::unreserved;
    const SIZE: u64 = 1 << 13;
    let path = Path::new("p");
    let read = |close: io::Result<()>| {
        let outcome = crate::heap::limited(1 << 12, || sized(io::empty(), SIZE, path));
        closed(outcome, close, path)
    };
    unreserved();
    let room = Refusal(format!("p: {} more bytes do not fit in memory", SIZE + 1));
    assert_eq!(read(Ok(())), Err(room));
    assert!(unreserved(), "the refused reservation leaves the note");
    assert!(!unreserved(), "taking the note clears it");
    let eio = io::Error::from_raw_os_error(libc::EIO);
    let close = Refusal(format!("p: {}", system(&eio)));
    assert_eq!(read(Err(eio)), Err(close));
    assert!(!unreserved(), "a failed close leaves no note");
}

#[test]
fn an_unreadable_model_is_refused_ahead_of_every_trace() {
    let made = Made::new(&state("the declared traces"));
    fs::write(made.fixtures().join("t.itf.json"), "[]").unwrap();
    let model = made.scratch.0.join("quint/b.qnt");
    fs::set_permissions(&model, Permissions::from_mode(0o000)).unwrap();
    let found = made.verify();
    if denied(&model) {
        let head = format!("{} cannot be read: {}", model.display(), probed(&model));
        assert_eq!(found, head);
    } else {
        assert!(found.starts_with(&format!("t{MALFORMED}")), "{found}");
    }
}

thread_local! {
    static BESIDE_DECLARATION: RefCell<Option<Declaration>> = const { RefCell::new(None) };
}

const BESIDE: Family = Family {
    inputs: |_, source| {
        READS.set(READS.get() + 1);
        let model = fs::read_to_string(source.join("a.qnt")).unwrap();
        Ok(vec![("a.qnt".into(), model)])
    },
    binds_traces: Traces::Bound(|_| Ok(BESIDE_DECLARATION.with_borrow(Clone::clone).unwrap())),
    ..BOUND
};
const BESIDE_ROWS: Dispatch = Dispatch(&[("loss", &BESIDE)]);

const EMPTY_DIRECTORY_ROLE: &str = "KESTRIKE_TRACES_EMPTY_DIRECTORY_ROLE";

const EMPTY: Family = Family {
    binds_traces: Traces::Bound(|_| Declaration::new("", "k", Vec::new())),
    ..BOUND
};
const EMPTY_ROWS: Dispatch = Dispatch(&[("loss", &EMPTY)]);

fn empty_directory_case() -> String {
    module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::an_empty_trace_directory_beside_a_one_component_source_lists_the_working_directory"
}

#[test]
fn an_empty_trace_directory_beside_a_one_component_source_lists_the_working_directory() {
    if started_again(EMPTY_DIRECTORY_ROLE).is_some() {
        let names = ": fixture names differ from the declaration";
        let found = EMPTY_ROWS.inputs(&replay("loss-replay"), Path::new("quint"));
        let code = match found {
            Err(refusal) if refusal.to_string() == names => 0,
            Ok(_) => 4,
            Err(_) => 3,
        };
        std::process::exit(code);
    }
    let name = empty_directory_case();
    let role = |stray: bool| {
        let scratch = Scratch::new("traces-empty-directory");
        DirBuilder::new()
            .mode(0o700)
            .create(scratch.0.join("quint"))
            .unwrap();
        if stray {
            fs::write(scratch.0.join("v.itf.json"), "{}").unwrap();
        }
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([name.as_str(), "--exact", "--test-threads=1"])
            .current_dir(&scratch.0)
            .stdin(std::process::Stdio::null());
        let start = Start::of(&mut command, EMPTY_DIRECTORY_ROLE);
        let output = command.output().unwrap();
        start.expect_taken();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        (output.status.code(), stderr)
    };
    let (code, stderr) = role(true);
    assert_eq!(code, Some(0), "{stderr}");
    let (code, stderr) = role(false);
    assert_eq!(code, Some(4), "{stderr}");
}

/// With the starter's PID in `EMPTY_DIRECTORY_ROLE`, the child runs the case's own rows, and each
/// of the two children it starts claims its token.
#[cfg(target_os = "linux")]
#[test]
fn a_child_given_its_starter_s_process_id_as_the_role_runs_the_empty_directory_case_s_own_rows() {
    let working = Scratch::new("traces-empty-directory-starter");
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            empty_directory_case().as_str(),
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(EMPTY_DIRECTORY_ROLE, std::process::id().to_string())
        .current_dir(&working.0)
        .stdin(std::process::Stdio::null());
    let output = crate::restart::bounded(command, Duration::from_secs(120));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!("{stdout}{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{shown}");
    assert!(stdout.contains("test result: ok. 1 passed"), "{shown}");
    let claimed = format!("the child claimed the start that {EMPTY_DIRECTORY_ROLE} names");
    assert_eq!(stdout.matches(&claimed).count(), 2, "{shown}");
}

#[test]
fn a_bound_replay_binds_the_traces_beside_its_source_and_then_reads_its_texts() {
    let made = Made::new(&state("the declared traces"));
    let source = made.scratch.0.join("quint");
    let declaration = Declaration::new("fixtures", "k", made.traces.clone()).unwrap();
    BESIDE_DECLARATION.set(Some(declaration));
    let case = replay("loss-replay");
    OPENED.set(Some(Vec::new()));
    let before = READS.get();
    let texts = BESIDE_ROWS.inputs(&case, &source).unwrap();
    assert_eq!(texts, [("a.qnt".into(), "module a {}\n".into())]);
    assert_eq!(READS.get(), before + 1);
    let opened = [
        "quint/a.qnt",
        "quint/b.qnt",
        "fixtures/t.itf.json",
        "fixtures/u.itf.json",
    ];
    let joined = |opened: &[&str]| -> Vec<_> {
        opened
            .iter()
            .map(|path| made.scratch.0.join(path))
            .collect()
    };
    assert_eq!(OPENED.take(), Some(joined(&opened)));
    let reversed = vec![made.traces[1].clone(), made.traces[0].clone()];
    BESIDE_DECLARATION.set(Some(Declaration::new("fixtures", "k", reversed).unwrap()));
    OPENED.set(Some(Vec::new()));
    assert_eq!(BESIDE_ROWS.inputs(&case, &source).unwrap(), texts);
    let backwards = [opened[1], opened[0], opened[3], opened[2]];
    assert_eq!(OPENED.take(), Some(joined(&backwards)));
    assert_eq!(READS.get(), before + 2);
    fs::write(made.fixtures().join("u.itf.json"), "[]").unwrap();
    let refused = BESIDE_ROWS.inputs(&case, &source).unwrap_err().to_string();
    assert!(refused.starts_with(&format!("u{MALFORMED}")), "{refused}");
    assert_eq!(READS.get(), before + 2);
}

#[test]
fn each_committed_trace_and_model_holds_at_most_a_hundredth_of_the_limit() {
    let mut pending = vec![top().join("crates"), source()];
    let (mut traces, mut models) = (0, 0);
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if entry.file_type().unwrap().is_dir() {
                pending.push(entry.path());
                continue;
            }
            let count = match (name.ends_with(ENDING), name.ends_with(".qnt")) {
                (true, _) => &mut traces,
                (false, true) => &mut models,
                (false, false) => continue,
            };
            *count += 1;
            let size = entry.metadata().unwrap().len();
            let path = entry.path();
            assert!(size <= LIMIT / 100, "{}: {size} bytes", path.display());
        }
    }
    assert!(traces > 0 && models > 0, "{traces} traces, {models} models");
}
