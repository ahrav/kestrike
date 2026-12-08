//! Recorded rows bind the runner to its results on committed directories, on scratch copies with one
//! file changed, and on directories the tests create.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::LazyLock;

use super::super::case_tests::{array, fields, object, text};
use super::super::dispatch::Module;
use super::super::{CaseFields, DISPATCH, Family, InputTexts, recorded_tests};
use super::*;
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("traces_recorded.json");
const SCRIPT: &[u8] = include_bytes!("../../../../quint/check.py");
const MALFORMED: &str = ": fixture is malformed: ";

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn source() -> PathBuf {
    top().join("quint")
}

fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, &blob_id::<sha1::Sha1>(SCRIPT), member).unwrap()
}

fn get<'a>(row: &'a Value, key: &str) -> &'a Value {
    object(row).get(key).unwrap()
}

fn declared(entries: &Value) -> Vec<Trace> {
    array(entries)
        .iter()
        .map(|entry| {
            let entry = array(entry);
            Trace::new(text(&entry[0]), text(&entry[1]), object(&entry[2]).clone()).unwrap()
        })
        .collect()
}

fn outcome(result: Result<(), Refusal>) -> String {
    result.map_or_else(|refusal| refusal.to_string(), |()| "ok".into())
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
fn the_recording_names_the_blob_of_each_file_it_read() {
    let blobs: BTreeMap<_, _> = recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .collect();
    for (path, id) in &blobs {
        let bytes = fs::read(top().join(path)).unwrap();
        assert_eq!(&blob_id::<sha1::Sha1>(&bytes), id, "{path}");
    }
    let mut traces = 0;
    let mut models = BTreeSet::new();
    for declared in DECLARED.values() {
        for entry in fs::read_dir(top().join(declared.directory())).unwrap() {
            let name = entry.unwrap().file_name();
            if name.as_bytes().ends_with(ENDING.as_bytes()) {
                let path = format!("{}/{}", declared.directory(), name.to_str().unwrap());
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
    let modules = blobs
        .keys()
        .filter(|path| path.starts_with("quint/") && path.ends_with(".py"))
        .count();
    assert_eq!(modules, 48);
    assert_eq!(traces + models.len() + modules, blobs.len());
}

fn changed(original: &str, key: &str, change: &Object) -> Option<String> {
    assert_eq!(change.len(), 1, "{change:?}");
    if let Some(written) = change.get("text") {
        return Some(text(written).to_owned());
    }
    if let Some(extra) = change.get("extra") {
        assert_eq!(text(extra), "extra");
        return None;
    }
    let mut data = json::parse(original).unwrap();
    let Value::Object(trace) = &mut data else {
        panic!("a committed trace is an object")
    };
    if let Some(set) = change.get("meta") {
        let set = array(set);
        assert_eq!(set.len(), 2, "{change:?}");
        let Some(Value::Object(meta)) = trace.get_mut("#meta") else {
            panic!("a committed trace holds #meta")
        };
        let Some(Value::Object(recorded)) = meta.get_mut(key) else {
            panic!("a committed trace holds its key")
        };
        recorded.insert(text(&set[0]), set[1].clone());
    } else if let Some(cut) = change.get("states") {
        assert_eq!(cut, &Value::Integer(Integer::from(1u64)), "{change:?}");
        let Some(Value::Array(states)) = trace.get_mut("states") else {
            panic!("a committed trace holds states")
        };
        states.truncate(1);
    } else {
        panic!("unknown change {change:?}");
    }
    Some(json::line(&data))
}

fn sentence(label: &str, trace: &str, change: &Object) -> String {
    match change
        .iter()
        .next()
        .map(|(kind, _)| kind.to_string())
        .as_deref()
    {
        Some("meta") => format!("{trace}: fixture model, recipe or bounds drifted"),
        Some("states") => format!("{trace}: fixture stopped before its final action"),
        Some("text") => format!("{trace}{MALFORMED}"),
        Some("extra") => format!("{label}: fixture names differ from the declaration"),
        kind => panic!("unknown change {kind:?}"),
    }
}

#[test]
fn a_directory_binds_or_is_refused_at_its_first_fault() {
    let declarations = rows("declarations");
    assert_eq!(declarations.len(), 10);
    for row in &declarations {
        let declared = &DECLARED[text(get(row, "label"))];
        let directory = top().join(declared.directory());
        let found = verify_fixtures(&directory, &source(), declared.key(), declared.traces());
        assert_eq!(outcome(found), "ok", "{row:?}");
        assert_eq!(text(get(row, "result")), "ok", "{row:?}");
    }
    let scratch = Scratch::new("traces-refusals");
    let refusals = rows("refusals");
    assert_eq!(refusals.len(), 121);
    for row in &refusals {
        let label = text(get(row, "label"));
        let declared = &DECLARED[label];
        let directory = scratch.0.join(label);
        if !directory.exists() {
            DirBuilder::new().mode(0o700).create(&directory).unwrap();
            for trace in declared.traces() {
                let name = format!("{}{ENDING}", trace.name());
                let committed = top().join(declared.directory()).join(&name);
                fs::write(directory.join(&name), fs::read(committed).unwrap()).unwrap();
            }
        }
        let trace = text(get(row, "trace"));
        let path = directory.join(format!("{trace}{ENDING}"));
        let original = fs::read_to_string(&path).unwrap();
        let extra = directory.join(format!("extra{ENDING}"));
        let change = object(get(row, "change"));
        let written = changed(&original, declared.key(), change);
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
        assert!(
            found.starts_with(&sentence(label, trace, change)),
            "{found} for {row:?}"
        );
        assert_agrees(text(get(row, "result")), &found, row);
    }
}

thread_local! {
    static PATCH: RefCell<Option<(String, Object)>> = const { RefCell::new(None) };
    static READS: Cell<usize> = const { Cell::new(0) };
    pub(super) static OPENED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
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

fn bound(name: &str, patch: Option<(String, Object)>) -> Result<InputTexts, Refusal> {
    PATCH.set(patch);
    let before = READS.get();
    let found = MADE.inputs(&replay(name), &source());
    PATCH.set(None);
    assert_eq!(READS.get(), before + usize::from(found.is_ok()), "{name}");
    found
}

#[test]
fn a_replay_s_inputs_bind_its_traces_first() {
    let inputs = rows("inputs");
    assert_eq!(inputs.len(), 16);
    let mut patched = BTreeMap::new();
    for row in &inputs {
        let name = text(get(row, "case"));
        let label = text(get(row, "label"));
        assert_eq!(REPLAYS[name].1.as_deref(), Some(label));
        let changed = array(get(row, "changed"));
        assert!(changed.len() <= 1);
        let patch = changed.first().map(|entry| {
            let entry = array(entry);
            (text(&entry[0]).to_owned(), object(&entry[1]).clone())
        });
        let result = text(get(row, "result"));
        match &patch {
            None => assert_eq!(result, "ok", "{row:?}"),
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
            Ok(texts) => {
                assert_eq!(result, "ok", "{row:?}");
                assert_eq!(texts, [("seen".into(), name.to_owned())]);
            }
            Err(refusal) => assert_eq!(refusal.to_string(), result),
        }
    }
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
fn a_replay_counts_the_steps_of_its_own_model() {
    let replays = rows("replays");
    assert_eq!(replays.len(), 10);
    for row in &replays {
        let name = text(get(get(row, "fields"), "name"));
        let case = replay(name);
        let f = case.fields();
        let expected = REPLAYS[name]
            .1
            .as_deref()
            .map(|label| DECLARED[label].clone());
        assert_eq!(MADE.replay_traces(&case).unwrap(), expected);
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
        let entry = array(entry);
        let path = directory.join(text(&entry[0]));
        let content = &entry[2];
        match text(&entry[1]) {
            "dir" => DirBuilder::new().mode(0o700).create(&path).unwrap(),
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
        OPENED.with_borrow_mut(Vec::clear);
        let found = self.verify_with(traces);
        let opened = OPENED.take().into_iter().map(|path| {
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
    assert_eq!(states.len(), 50);
    let mut held = 0;
    for row in &states {
        if let (Some(result), None) = (object(row).get("result"), difference(row)) {
            assert_agrees(text(result), &Made::new(row).verify(), row);
            held += 1;
        }
    }
    assert_eq!(held, 41);
    let made = Made::new(&state("the declared traces"));
    assert_eq!(made.verify(), "ok");
    let stray = made.fixtures().join(OsStr::from_bytes(b"\xffv.itf.json"));
    fs::write(&stray, "{}").unwrap();
    assert_eq!(
        made.verify(),
        "fixtures: fixture names differ from the declaration"
    );
}

const BOUND_BYTES: u64 = 67_108_864;

const ENDS: [(&str, &str, &str); 8] = [
    (
        "a declared model missing ahead of a malformed trace",
        "quint/b.qnt",
        " cannot be read: ",
    ),
    (
        "a declared model that is a directory",
        "quint/b.qnt",
        " is no regular file",
    ),
    (
        "a declared model that is a link",
        "quint/b.qnt",
        " cannot be read: ",
    ),
    (
        "a declared trace that is a directory",
        "fixtures/t.itf.json",
        " is no regular file",
    ),
    (
        "a declared trace that is a link",
        "fixtures/t.itf.json",
        " cannot be read: ",
    ),
    (
        "a declared trace that is a dangling link",
        "fixtures/t.itf.json",
        " cannot be read: ",
    ),
    (
        "a declared trace that is unreadable",
        "fixtures/t.itf.json",
        " cannot be read: ",
    ),
    ("a trace nested 1001 deep", "fixtures/t.itf.json", ": "),
];

/// The unreadable cases probe read access because a privileged process can read a mode-000 file.
fn denied(path: &Path) -> bool {
    match File::open(path) {
        Ok(_) => false,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => true,
        Err(e) => panic!("{}: {e}", path.display()),
    }
}

#[test]
fn each_end_is_refused_by_its_path() {
    let mut ends = 0;
    for row in &rows("states") {
        let label = text(get(row, "label"));
        if difference(row) == Some("ok") {
            assert_eq!(Made::new(row).verify(), "ok", "{row:?}");
            continue;
        }
        let Some((_, file, reason)) = ENDS.iter().find(|(l, _, _)| *l == label) else {
            assert!(object(row).get("result").is_some(), "{row:?}");
            continue;
        };
        assert!(object(row).get("result").is_none() || difference(row).is_some());
        let made = Made::new(row);
        let path = made.scratch.0.join(file);
        let found = made.verify();
        if label.ends_with("unreadable") && !denied(&path) {
            assert_eq!(found, "ok", "{row:?}");
        } else {
            let head = format!("{}{reason}", path.display());
            assert!(found.starts_with(&head), "{found} for {row:?}");
        }
        assert_eq!(
            found.contains(json::DEPTH_REASON),
            label.contains("nested"),
            "{found}"
        );
        ends += 1;
    }
    assert_eq!(ends, 8);
}

#[test]
fn a_trace_or_a_model_past_the_bound_is_refused_by_its_path() {
    assert_eq!(LIMIT, BOUND_BYTES);
    #[cfg(target_os = "linux")]
    assert_eq!(crate::gameday::FILE_LIMIT, BOUND_BYTES);
    let refused = |path: &Path| format!("{} holds more than {BOUND_BYTES} bytes", path.display());
    let made = Made::new(&state("the declared traces"));
    let trace = made.fixtures().join("t.itf.json");
    let file = File::options().write(true).open(&trace).unwrap();
    file.set_len(BOUND_BYTES).unwrap();
    assert!(made.verify().starts_with(&format!("t{MALFORMED}")));
    file.set_len(BOUND_BYTES + 1).unwrap();
    assert_eq!(made.verify(), refused(&trace));
    let made = Made::new(&state("the declared traces"));
    let model = made.scratch.0.join("quint/a.qnt");
    let file = File::options().write(true).open(&model).unwrap();
    file.set_len(BOUND_BYTES).unwrap();
    assert_eq!(made.verify(), "t: fixture model, recipe or bounds drifted");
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
    let refused = |text: &str| steps(text).unwrap_err().to_string();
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
}

#[test]
fn each_file_opens_once_in_the_runner_s_order() {
    let all = ["quint/a.qnt", "quint/b.qnt", "fixtures/t.itf.json"];
    let made = Made::new(&state("the declared traces"));
    let (found, opened) = made.opened(&made.traces);
    assert_eq!(found, "ok");
    assert_eq!(opened, [&all[..], &["fixtures/u.itf.json"]].concat());
    let shared = [
        made.traces[0].clone(),
        Trace::new("u", "a.qnt", made.traces[1].metadata().clone()).unwrap(),
    ];
    let (found, opened) = made.opened(&shared);
    assert_eq!(found, "u: fixture model, recipe or bounds drifted");
    assert_eq!(opened, [all[0], all[2], "fixtures/u.itf.json"]);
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
    fs::write(&trace, "[]").unwrap();
    let (found, opened) = made.opened(&made.traces);
    assert!(found.starts_with(&format!("t{MALFORMED}")), "{found}");
    assert_eq!(opened, all);
    let made = Made::new(&state("the declared traces"));
    let renamed = made.fixtures().join("v.itf.json");
    fs::rename(made.fixtures().join("u.itf.json"), renamed).unwrap();
    fs::remove_file(made.scratch.0.join("quint/b.qnt")).unwrap();
    let names = "fixtures: fixture names differ from the declaration";
    assert_eq!(made.opened(&made.traces), (names.into(), vec![]));
}

#[test]
fn a_declared_digest_and_a_null_member_read_as_the_runner_reads_them() {
    let made = Made::new(&state("the declared traces"));
    let with = |field: &str, value: &str| {
        let mut metadata = made.traces[0].metadata().clone();
        metadata.insert(field, json::parse(value).unwrap());
        [
            Trace::new("t", "a.qnt", metadata).unwrap(),
            made.traces[1].clone(),
        ]
    };
    assert_eq!(made.verify_with(&with("model_sha256", r#""00""#)), "ok");
    assert_eq!(made.verify_with(&with("root", "null")), "ok");
    assert_eq!(
        made.verify_with(&with("root", r#""serving""#)),
        "t: fixture model, recipe or bounds drifted"
    );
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
fn a_listing_lists_nothing_or_is_refused_as_the_runner_s_glob() {
    let made = Made::new(&state("the declared traces"));
    let source = made.scratch.0.join("quint");
    let names = "fixtures: fixture names differ from the declaration";
    let fixtures = made.fixtures();
    fs::set_permissions(&fixtures, Permissions::from_mode(0o300)).unwrap();
    let scan_denied = fs::read_dir(&fixtures).is_err();
    let found = made.verify();
    fs::set_permissions(&fixtures, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(found, if scan_denied { names } else { "ok" });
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
}

#[test]
fn an_unreadable_model_is_refused_ahead_of_every_trace() {
    let made = Made::new(&state("the declared traces"));
    fs::write(made.fixtures().join("t.itf.json"), "[]").unwrap();
    let model = made.scratch.0.join("quint/b.qnt");
    fs::set_permissions(&model, Permissions::from_mode(0o000)).unwrap();
    let found = made.verify();
    if denied(&model) {
        let head = format!("{} cannot be read: ", model.display());
        assert!(found.starts_with(&head), "{found}");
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

#[test]
fn a_bound_replay_binds_the_traces_beside_its_source_and_then_reads_its_texts() {
    let made = Made::new(&state("the declared traces"));
    let source = made.scratch.0.join("quint");
    let declaration = Declaration::new("fixtures", "k", made.traces.clone()).unwrap();
    BESIDE_DECLARATION.set(Some(declaration));
    let case = replay("loss-replay");
    OPENED.with_borrow_mut(Vec::clear);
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
    let opened: Vec<_> = opened
        .iter()
        .map(|path| made.scratch.0.join(path))
        .collect();
    assert_eq!(OPENED.take(), opened);
    fs::write(made.fixtures().join("u.itf.json"), "[]").unwrap();
    let refused = BESIDE_ROWS.inputs(&case, &source).unwrap_err().to_string();
    assert!(refused.starts_with(&format!("u{MALFORMED}")), "{refused}");
    assert_eq!(READS.get(), before + 1);
}
