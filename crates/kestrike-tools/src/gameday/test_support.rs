//! Inputs of the module's tests: the tree's top, the held fixture, and JSON values changed at a path.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::constants::{COLLECTED, FILE_LIMIT};
use super::{Evidence, FleetBounds, Refusal, load_evidence, parsed};
use crate::json::{Object, Value, line, parse_strict, parse_unique};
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
    patched_by(value, patches, &['/'], self::value)
}

fn patched_by(
    value: &Value,
    patches: &[(&str, Option<&str>)],
    separators: &[char],
    decode: fn(&str) -> Value,
) -> Value {
    let mut value = value.clone();
    for &(path, new) in patches {
        let mut steps: Vec<&str> = path.split(separators).collect();
        let last = steps.pop().expect("a path has a step");
        let at = walk(&mut value, &steps);
        place(at, last, new.map(decode), Missing::Add);
    }
    value
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Missing {
    Add,
    Refuse,
}

fn place(parent: &mut Value, last: &str, new: Option<Value>, missing: Missing) {
    match (parent, new) {
        (Value::Object(object), Some(new)) => {
            assert!(
                missing == Missing::Add || object.get(last).is_some(),
                "{last} names a member"
            );
            object.insert(Text::from(last), new);
        }
        (Value::Object(object), None) => {
            object.remove(last).expect("the member exists");
        }
        (Value::Array(items), Some(new)) => items[index(last)] = new,
        (Value::Array(items), None) => {
            items.remove(index(last));
        }
        (other, _) => panic!("{last} ends in no container: {other:?}"),
    }
}

fn unique(text: &str) -> Value {
    parse_unique(text).unwrap_or_else(|error| panic!("{text}: {error:?}"))
}

/// The catalog's `budgets` object with each [`BUDGETS`](super::BUDGETS) value set to null, then each
/// patch applied in order. Both `:` and `/` separate path steps. [`parse_unique`] parses the catalog and
/// each replacement value.
pub(crate) fn budgets(patches: &[(&str, Option<&str>)]) -> Object {
    let path = tree().join("verification/readiness/gamedays.json");
    let text = std::fs::read_to_string(path).expect("the catalog reads");
    let mut budgets = object(&unique(&text))
        .get("budgets")
        .expect("the catalog holds budgets")
        .clone();
    for name in super::BUDGETS {
        let at = step(&mut budgets, name);
        place(at, "value", Some(Value::Null), Missing::Refuse);
    }
    object(&patched_by(&budgets, patches, &[':', '/'], unique)).clone()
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

fn walk<'v>(value: &'v mut Value, steps: &[&str]) -> &'v mut Value {
    steps.iter().fold(value, |value, key| step(value, key))
}

fn steps(path: &str) -> Vec<&str> {
    if path.is_empty() {
        Vec::new()
    } else {
        path.split(':').collect()
    }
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
                let file = parsed(&data, &Text::from(rel.as_str()))
                    .unwrap_or_else(|refusal| panic!("the held fixture parses: {refusal}"));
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
                let mut steps = steps(path);
                let last = steps.pop().expect("a path has a step");
                let parent = walk(self.files.get_mut(rel).expect("the file stands"), &steps);
                place(parent, last, new, Missing::Refuse);
            }
            Edit::Insert(rel, path, at, new) => {
                let file = self.files.get_mut(rel).expect("the file stands");
                match walk(file, &steps(path)) {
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
        let stands = |files: &BTreeMap<String, Value>, rels: &[&str]| {
            rels.iter().all(|rel| files.contains_key(*rel))
        };
        let roles = "injection/roles.json";
        if !self.keep.contains(&Stale::Digest) && stands(&files, &["package.json", roles]) {
            let package = self.encoded("package.json", &files["package.json"]);
            let digest = Value::String(Text::from(hexdigest(&package)));
            if let Some(Value::Object(roles)) = files.get_mut(roles) {
                roles.insert("package_sha256", digest);
            }
        }
        if !self.keep.contains(&Stale::Coverage)
            && stands(&files, &["package.json", "coverage.json"])
            && let Value::Object(coverage) = &files["coverage.json"]
        {
            let counts: BTreeMap<&str, usize> = files
                .iter()
                .filter(|(rel, _)| rel.starts_with("records/") || COLLECTED.contains(&rel.as_str()))
                .map(|(rel, rows)| match rows {
                    Value::Array(rows) => (rel.as_str(), rows.len()),
                    _ => (rel.as_str(), 1),
                })
                .collect();
            let end = match &files["package.json"] {
                Value::Object(package) => match package.get("run") {
                    Some(Value::Object(run)) => run.get("end").cloned(),
                    _ => None,
                },
                _ => None,
            };
            let mut spans = Object::new();
            for (rel, span) in coverage.iter() {
                let Some(count) = rel.to_str().and_then(|rel| counts.get(rel)) else {
                    continue;
                };
                let span = match span {
                    Value::Object(span) => {
                        let mut span = span.clone();
                        span.insert("lines", Value::Integer((*count).into()));
                        Value::Object(span)
                    }
                    other => other.clone(),
                };
                spans.insert(rel.clone(), span);
            }
            for (rel, count) in &counts {
                if let Some(end) = &end
                    && spans.get(rel).is_none()
                {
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
        if !self.keep.contains(&Stale::Seal)
            && let Some(Value::Object(sealed)) = files.get(seal)
        {
            let mut digests = Object::new();
            for (rel, data) in out
                .iter()
                .filter(|(rel, _)| *rel != "package.json" && *rel != seal)
            {
                digests.insert(rel.as_str(), Value::String(Text::from(hexdigest(data))));
            }
            let mut sealed = sealed.clone();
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
