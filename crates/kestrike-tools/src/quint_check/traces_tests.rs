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
use super::super::{CaseFields, DISPATCH, Family, recorded_tests};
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
            found.starts_with(&format!("{name}{MALFORMED}")) && found.len() > name.len() + 24,
            "{found} for {row:?}"
        ),
        None => assert_eq!(found, script, "{row:?}"),
    }
}

struct Recorded {
    directory: String,
    key: String,
    traces: Vec<Trace>,
}

static DECLARED: LazyLock<BTreeMap<String, Recorded>> = LazyLock::new(|| {
    rows("declarations")
        .iter()
        .map(|row| {
            let recorded = Recorded {
                directory: text(get(row, "directory")).into(),
                key: text(get(row, "key")).into(),
                traces: declared(get(row, "declared")),
            };
            (text(get(row, "label")).to_owned(), recorded)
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
    let mut named = 0;
    for recorded in DECLARED.values() {
        for entry in fs::read_dir(top().join(&recorded.directory)).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if name.ends_with(ENDING) {
                let path = format!("{}/{name}", recorded.directory);
                assert!(blobs.contains_key(&path), "{path}");
                named += 1;
            }
        }
        for trace in &recorded.traces {
            assert!(blobs.contains_key(&format!("quint/{}", trace.model())));
        }
    }
    for entry in fs::read_dir(source()).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.ends_with(".py") && name != "check.py" {
            assert!(blobs.contains_key(&format!("quint/{name}")), "{name}");
            named += 1;
        }
    }
    let models = blobs.keys().filter(|path| path.ends_with(".qnt")).count();
    assert_eq!(named + models, blobs.len());
}

fn changed(original: &str, key: &str, change: &Object) -> Option<String> {
    if let Some(written) = change.get("text") {
        return Some(text(written).to_owned());
    }
    let mut data = json::parse(original).unwrap();
    let Value::Object(trace) = &mut data else {
        panic!("a committed trace is an object")
    };
    if let Some(set) = change.get("meta") {
        let set = array(set);
        let Some(Value::Object(meta)) = trace.get_mut("#meta") else {
            panic!("a committed trace holds #meta")
        };
        let Some(Value::Object(recorded)) = meta.get_mut(key) else {
            panic!("a committed trace holds its key")
        };
        recorded.insert(text(&set[0]), set[1].clone());
    } else if change.get("states").is_some() {
        let Some(Value::Array(states)) = trace.get_mut("states") else {
            panic!("a committed trace holds states")
        };
        states.truncate(1);
    } else {
        return None;
    }
    Some(json::line(&data))
}

#[test]
fn a_directory_binds_or_is_refused_at_its_first_fault() {
    let declarations = rows("declarations");
    assert_eq!(declarations.len(), 10);
    for row in &declarations {
        let recorded = &DECLARED[text(get(row, "label"))];
        let directory = top().join(&recorded.directory);
        let found = verify_fixtures(&directory, &source(), &recorded.key, &recorded.traces);
        assert_eq!(outcome(found), text(get(row, "result")), "{row:?}");
    }
    let scratch = Scratch::new("traces-refusals");
    let refusals = rows("refusals");
    assert_eq!(refusals.len(), 121);
    for row in &refusals {
        let label = text(get(row, "label"));
        let recorded = &DECLARED[label];
        let directory = scratch.0.join(label);
        if !directory.exists() {
            fs::create_dir(&directory).unwrap();
            for entry in fs::read_dir(top().join(&recorded.directory)).unwrap() {
                let entry = entry.unwrap();
                fs::copy(entry.path(), directory.join(entry.file_name())).unwrap();
            }
        }
        let path = directory.join(format!("{}{ENDING}", text(get(row, "trace"))));
        let original = fs::read_to_string(&path).unwrap();
        let extra = directory.join(format!("extra{ENDING}"));
        let written = changed(&original, &recorded.key, object(get(row, "change")));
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
            &recorded.key,
            &recorded.traces,
        ));
        fs::write(&path, &original).unwrap();
        if written.is_none() {
            fs::remove_file(&extra).unwrap();
        }
        assert_agrees(text(get(row, "result")), &found, row);
    }
}

thread_local! {
    static PATCH: RefCell<Option<(String, Object)>> = const { RefCell::new(None) };
    static READS: Cell<usize> = const { Cell::new(0) };
}

fn recorded(case: &Case) -> Result<Declaration, Refusal> {
    let label = REPLAYS[&case.fields().name].1.as_deref().unwrap();
    let recorded = &DECLARED[label];
    let mut traces = recorded.traces.clone();
    PATCH.with_borrow(|patch| {
        if let Some((name, metadata)) = patch {
            let at = traces.iter().position(|t| t.name() == name).unwrap();
            traces[at] = Trace::new(name, traces[at].model(), metadata.clone()).unwrap();
        }
    });
    Declaration::new(&recorded.directory, &recorded.key, traces)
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
const FAMILIES: [&str; 8] = [
    "binder", "creation", "detect", "keyops", "loss", "route", "standbys", "tenure",
];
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
const PENDING_ROWS: Dispatch = Dispatch(&[
    ("binder", &PENDING),
    ("creation", &PENDING),
    ("detect", &PENDING),
    ("keyops", &PENDING),
    ("loss", &PENDING),
    ("route", &PENDING),
    ("standbys", &PENDING),
    ("tenure", &PENDING),
]);
const NONE_ROWS: Dispatch = Dispatch(&[
    ("binder", &NONE),
    ("creation", &NONE),
    ("detect", &NONE),
    ("keyops", &NONE),
    ("loss", &NONE),
    ("route", &NONE),
    ("standbys", &NONE),
    ("tenure", &NONE),
]);

#[test]
fn a_replay_s_inputs_bind_its_traces_first() {
    let inputs = rows("inputs");
    assert_eq!(inputs.len(), 16);
    for row in &inputs {
        let name = text(get(row, "case"));
        assert_eq!(REPLAYS[name].1.as_deref(), Some(text(get(row, "label"))));
        let changed = array(get(row, "changed"));
        assert!(changed.len() <= 1);
        PATCH.set(changed.first().map(|entry| {
            let entry = array(entry);
            (text(&entry[0]).to_owned(), object(&entry[1]).clone())
        }));
        let before = READS.get();
        let found = MADE.inputs(&replay(name), &source());
        PATCH.set(None);
        match text(get(row, "result")) {
            "ok" => {
                assert_eq!(found.unwrap(), [("seen".into(), name.to_owned())]);
                assert_eq!(READS.get(), before + 1);
            }
            refusal => {
                assert_eq!(found.unwrap_err().to_string(), refusal);
                assert_eq!(READS.get(), before);
            }
        }
    }
    for family in FAMILIES {
        let name = REPLAYS
            .iter()
            .find(|(_, (f, _))| f.family == family)
            .unwrap()
            .0;
        let case = replay(name);
        let pending = format!("{name}: the {family} replay requires committed traces");
        let before = READS.get();
        assert_eq!(
            PENDING_ROWS
                .inputs(&case, &source())
                .unwrap_err()
                .to_string(),
            pending
        );
        assert_eq!(
            PENDING_ROWS.replay_traces(&case).unwrap_err().to_string(),
            pending
        );
        assert_eq!(
            PENDING_ROWS.replay_steps(&case).unwrap_err().to_string(),
            pending
        );
        assert_eq!(READS.get(), before);
        assert_eq!(
            NONE_ROWS.inputs(&case, &source()).unwrap(),
            [("seen".into(), name.clone())]
        );
        assert_eq!(READS.get(), before + 1);
        assert_eq!(NONE_ROWS.replay_traces(&case).unwrap(), None);
        assert_eq!(NONE_ROWS.replay_steps(&case).unwrap(), None);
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
        let expected = REPLAYS[name].1.as_deref().map(|label| {
            let recorded = &DECLARED[label];
            Declaration::new(&recorded.directory, &recorded.key, recorded.traces.clone()).unwrap()
        });
        assert_eq!(MADE.replay_traces(&case).unwrap(), expected);
        let steps = MADE
            .replay_steps(&case)
            .unwrap()
            .map(|steps| Value::Array(steps.into_iter().map(Value::Integer).collect()));
        assert_eq!(steps.as_ref().unwrap_or(&Value::Null), get(row, "steps"));
        if f.family == "session" {
            assert_eq!(DISPATCH.replay_traces(&case).unwrap(), None);
            assert_eq!(DISPATCH.replay_steps(&case).unwrap(), None);
        } else {
            let refusal = format!("{name}: family {} is not registered", f.family);
            assert_eq!(
                DISPATCH.replay_traces(&case).unwrap_err().to_string(),
                refusal
            );
            assert_eq!(
                DISPATCH.replay_steps(&case).unwrap_err().to_string(),
                refusal
            );
            assert_eq!(
                DISPATCH.inputs(&case, &source()).unwrap_err().to_string(),
                refusal
            );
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
        let source = self.scratch.0.join("quint");
        outcome(verify_fixtures(
            &self.fixtures(),
            &source,
            "k",
            &self.traces,
        ))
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

#[test]
fn each_end_is_refused_by_its_path() {
    let mut ends = 0;
    for row in &rows("states") {
        let made = Made::new(row);
        match (object(row).get("result"), difference(row)) {
            (_, Some("ok")) => assert_eq!(made.verify(), "ok", "{row:?}"),
            (None, None) | (_, Some(_)) => {
                let found = made.verify();
                let at = made.scratch.0.display().to_string();
                assert!(found.starts_with(&at), "{found} for {row:?}");
                ends += 1;
            }
            (Some(_), None) => {}
        }
    }
    assert_eq!(ends, 8);
    let made = Made::new(&state("the declared traces"));
    let trace = made.fixtures().join("t.itf.json");
    File::options()
        .write(true)
        .open(&trace)
        .unwrap()
        .set_len(FILE_LIMIT)
        .unwrap();
    assert!(made.verify().starts_with(&format!("t{MALFORMED}")));
    fs::OpenOptions::new()
        .write(true)
        .open(&trace)
        .unwrap()
        .set_len(FILE_LIMIT + 1)
        .unwrap();
    assert_eq!(
        made.verify(),
        format!("{} holds more than {FILE_LIMIT} bytes", trace.display())
    );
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
