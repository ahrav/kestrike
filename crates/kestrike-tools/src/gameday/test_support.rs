//! Inputs of the module's tests: the tree's top, the held fixture, and JSON values changed at a path.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::constants::{COLLECTED, FILE_LIMIT};
use super::{Evidence, FleetBounds, Refusal, load_evidence};
use crate::json::{Object, Value, line, parse_strict};
use crate::python::hexdigest;
use crate::text::Text;

/// The checkout's top level.
pub(crate) fn tree() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

pub(crate) fn value(text: &str) -> Value {
    parse_strict(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

/// The file `rel` of the held fixture, decoded.
pub(crate) fn held(rel: &str) -> Value {
    let path = tree().join("scripts/gameday-fixtures/held").join(rel);
    let data = std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    value(std::str::from_utf8(&data).expect("the fixture is UTF-8"))
}

pub(crate) fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        _ => panic!("{value:?} is an object"),
    }
}

/// `patched` is `value` with each `(path, new)` applied in turn: the member or item at the `/`-separated
/// path takes the JSON value `new`, or is removed when `new` is `None`.
pub(crate) fn patched(value: &Value, patches: &[(&str, Option<&str>)]) -> Value {
    let mut value = value.clone();
    for &(path, new) in patches {
        let mut steps: Vec<&str> = path.split('/').collect();
        let last = steps.pop().expect("a path has a step");
        let mut at = &mut value;
        for step in steps {
            at = match at {
                Value::Object(object) => object.get_mut(step).expect("the path exists"),
                Value::Array(items) => &mut items[step.parse::<usize>().expect("an index")],
                _ => panic!("{path} passes through a container"),
            };
        }
        match (at, new) {
            (Value::Object(object), Some(new)) => object.insert(Text::from(last), self::value(new)),
            (Value::Object(object), None) => {
                object.remove(last).expect("the member exists");
            }
            (Value::Array(items), Some(new)) => {
                items[last.parse::<usize>().expect("an index")] = self::value(new)
            }
            (Value::Array(items), None) => {
                items.remove(last.parse::<usize>().expect("an index"));
            }
            _ => panic!("{path} ends in a container"),
        }
    }
    value
}

/// Both `:` and `/` separate steps in `patches` paths.
pub(crate) fn budgets(patches: &[(&str, Option<&str>)]) -> Object {
    let path = tree().join("verification/readiness/gamedays.json");
    let text = std::fs::read_to_string(path).expect("the catalog reads");
    let budgets = object(&value(&text))
        .get("budgets")
        .expect("the catalog holds budgets")
        .clone();
    let paths: Vec<(String, Option<&str>)> = patches
        .iter()
        .map(|(path, new)| (path.replace(':', "/"), *new))
        .collect();
    let paths: Vec<(&str, Option<&str>)> = paths
        .iter()
        .map(|(path, new)| (path.as_str(), *new))
        .collect();
    object(&patched(&budgets, &paths)).clone()
}

/// `f` run on a thread of its own, whose result must come within ten seconds.
pub(crate) fn within_deadline<T: Send + 'static>(
    row: &str,
    f: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || send.send(f()));
    receive
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("{row} returns within ten seconds"))
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Edit {
    Set(&'static str, &'static str, &'static str),
    Remove(&'static str, &'static str),
    Insert(&'static str, &'static str, usize, &'static str),
    Keep(Stale),
}

/// [`Edit::Keep`] selects the derived value that stays stale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stale {
    Digest,
    Coverage,
    Seal,
}

fn step<'v>(value: &'v mut Value, key: &str) -> &'v mut Value {
    match value {
        Value::Object(object) => object.get_mut(key).expect("the path exists"),
        Value::Array(items) => &mut items[index(key)],
        _ => panic!("{key} steps into no container"),
    }
}

fn index(key: &str) -> usize {
    key.parse().expect("an index")
}

fn walk<'v>(value: &'v mut Value, path: &str) -> &'v mut Value {
    path.split(':')
        .filter(|key| !key.is_empty())
        .fold(value, |value, key| step(value, key))
}

fn decoded(rel: &str, data: &[u8]) -> Value {
    let text = std::str::from_utf8(data).expect("the fixture is UTF-8");
    if !rel.ends_with(".jsonl") {
        return value(text);
    }
    let mut lines: Vec<&str> = text.split('\n').collect();
    assert_eq!(lines.pop(), Some(""), "{rel} ends in a newline");
    Value::Array(lines.into_iter().map(value).collect())
}

fn encoded(rel: &str, file: &Value) -> Vec<u8> {
    let rows = match file {
        Value::Array(rows) if rel.ends_with(".jsonl") => rows.iter().collect(),
        _ => vec![file],
    };
    rows.into_iter()
        .map(|row| line(row) + "\n")
        .collect::<String>()
        .into_bytes()
}

/// `Fixture` is the held fixture as JSON values, each `.jsonl` file a list of its lines, with edits
/// applied in memory.
pub(crate) struct Fixture {
    held: BTreeMap<String, (Vec<u8>, Value)>,
    files: BTreeMap<String, Value>,
    keep: Vec<Stale>,
}

impl Fixture {
    pub(crate) fn held() -> Self {
        let root = tree().join("scripts/gameday-fixtures/held");
        let mut held = BTreeMap::new();
        for dir in ["", "injection", "records"] {
            for entry in std::fs::read_dir(root.join(dir)).expect("the fixture lists") {
                let entry = entry.expect("the fixture lists");
                if !entry.file_type().expect("the type reads").is_file() {
                    continue;
                }
                let name = entry
                    .file_name()
                    .into_string()
                    .expect("a fixture name is UTF-8");
                let rel = if dir.is_empty() {
                    name
                } else {
                    format!("{dir}/{name}")
                };
                let data = std::fs::read(entry.path()).expect("the fixture reads");
                let file = decoded(&rel, &data);
                held.insert(rel, (data, file));
            }
        }
        let files = held
            .iter()
            .map(|(rel, (_, file))| (rel.clone(), file.clone()))
            .collect();
        Self {
            held,
            files,
            keep: Vec::new(),
        }
    }

    pub(crate) fn with(edits: &[Edit]) -> Self {
        let mut fixture = Self::held();
        for edit in edits {
            fixture.apply(*edit);
        }
        fixture
    }

    /// `apply` changes file `rel` at a path of object keys and list indices joined by `:`; the empty path
    /// names the whole file. `Set(rel, path, json)` assigns the parsed JSON value at `path` in `rel`.
    /// `Remove(rel, path)` removes the value at `path`. `Insert(rel, path, at, json)` inserts the parsed
    /// JSON value into the list at `path` at index `at`.
    pub(crate) fn apply(&mut self, edit: Edit) {
        match edit {
            Edit::Keep(stale) => self.keep.push(stale),
            Edit::Set(rel, "", new) => {
                self.files.insert(rel.to_owned(), value(new));
            }
            Edit::Remove(rel, "") => {
                self.files.remove(rel).expect("the file stands");
            }
            Edit::Set(rel, path, _) | Edit::Remove(rel, path) => {
                let new = match edit {
                    Edit::Set(_, _, new) => Some(value(new)),
                    _ => None,
                };
                let (parent, last) = path.rsplit_once(':').unwrap_or(("", path));
                let parent = walk(self.files.get_mut(rel).expect("the file stands"), parent);
                match (parent, new) {
                    (Value::Object(object), Some(new)) => {
                        assert!(object.get(last).is_some(), "{path} names a member of {rel}");
                        object.insert(last, new);
                    }
                    (Value::Object(object), None) => {
                        object.remove(last).expect("the member exists");
                    }
                    (Value::Array(items), Some(new)) => items[index(last)] = new,
                    (Value::Array(items), None) => {
                        items.remove(index(last));
                    }
                    _ => panic!("{path} ends in no container"),
                }
            }
            Edit::Insert(rel, path, at, new) => {
                match walk(self.files.get_mut(rel).expect("the file stands"), path) {
                    Value::Array(items) => items.insert(at, value(new)),
                    other => panic!("{path} names no list: {other:?}"),
                }
            }
        }
    }

    /// `encoded` preserves the original bytes when `file` equals the held value for `rel`.
    fn encoded(&self, rel: &str, file: &Value) -> Vec<u8> {
        match self.held.get(rel) {
            Some((data, held)) if held == file => data.clone(),
            _ => encoded(rel, file),
        }
    }

    /// `bytes` returns encoded files after refreshing, in order, each derived value that `self.keep`
    /// leaves out: the package digest in `injection/roles.json`; the line count of each span in
    /// `coverage.json`, with a span from 0 to the run window's end added for a collected file that lacks
    /// one and the span of an absent file dropped; and the digests in `injection/collected.json`.
    pub(crate) fn bytes(&self) -> BTreeMap<Text, Vec<u8>> {
        let mut files = self.files.clone();
        let package = self.encoded("package.json", &files["package.json"]);
        if !self.keep.contains(&Stale::Digest) {
            let digest = Value::String(Text::from(hexdigest(&package)));
            let roles = files
                .get_mut("injection/roles.json")
                .expect("the roles stand");
            if let Value::Object(roles) = roles {
                roles.insert("package_sha256", digest);
            }
        }
        if !self.keep.contains(&Stale::Coverage) {
            let counts: BTreeMap<&str, usize> = files
                .iter()
                .filter(|(rel, _)| rel.starts_with("records/") || COLLECTED.contains(&rel.as_str()))
                .map(|(rel, rows)| match rows {
                    Value::Array(rows) => (rel.as_str(), rows.len()),
                    other => panic!("{rel} holds lines, not {other:?}"),
                })
                .collect();
            let end = object(
                object(&files["package.json"])
                    .get("run")
                    .expect("a run window"),
            )
            .get("end")
            .expect("a run window's end")
            .clone();
            let mut spans = Object::new();
            for (rel, span) in object(&files["coverage.json"]).iter() {
                let Some(count) = rel.to_str().and_then(|rel| counts.get(rel)) else {
                    continue;
                };
                let mut span = object(span).clone();
                span.insert("lines", Value::Integer((*count).into()));
                spans.insert(rel.clone(), Value::Object(span));
            }
            for (rel, count) in &counts {
                if spans.get(rel).is_none() {
                    let mut span = Object::new();
                    span.insert("from", Value::Integer(0_u64.into()));
                    span.insert("to", end.clone());
                    span.insert("lines", Value::Integer((*count).into()));
                    spans.insert(*rel, Value::Object(span));
                }
            }
            files.insert("coverage.json".to_owned(), Value::Object(spans));
        }
        let mut out: BTreeMap<String, Vec<u8>> = files
            .iter()
            .map(|(rel, file)| (rel.clone(), self.encoded(rel, file)))
            .collect();
        let seal = "injection/collected.json";
        if !self.keep.contains(&Stale::Seal) {
            let mut digests = Object::new();
            for (rel, data) in out
                .iter()
                .filter(|(rel, _)| *rel != "package.json" && *rel != seal)
            {
                digests.insert(rel.as_str(), Value::String(Text::from(hexdigest(data))));
            }
            let mut sealed = object(&files[seal]).clone();
            sealed.insert("files", Value::Object(digests));
            out.insert(seal.to_owned(), self.encoded(seal, &Value::Object(sealed)));
        }
        out.into_iter()
            .map(|(rel, data)| (Text::from(rel), data))
            .collect()
    }

    pub(crate) fn load(&self) -> Result<Evidence, Refusal> {
        let bounds = FleetBounds::new(&tree(), FILE_LIMIT).expect("the top holds no NUL");
        load_evidence(&self.bytes(), &bounds)
    }
}
