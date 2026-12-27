//! Inputs of the module's tests: the tree's top, the held fixture, and JSON values changed at a path.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::constants::{
    CATALOG, COLLECTED, FILE_LIMIT, OBSERVATION_FILES, TBD, WRITTEN_GUARDRAILS,
};
use super::exact::{exact, shown};
use super::facts::{Facts, Observed, RuleResult, found_or_held};
use super::judge::{Evaluator, RULES, Rule, Span, encode, judged_by, parse_input};
use super::order::time;
use super::package::number;
use super::{Evidence, FleetBounds, Refusal, load_evidence, parsed};
use crate::json::{Object, Value, line, parse_strict, parse_unique, text_sorted};
use crate::python::{equal, hexdigest, str_of};
use crate::text::Text;

/// The checkout's top level.
pub(crate) fn tree() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `RECORDED` is `rules_recorded.json`, read with each object's keys distinct: under `recorded` the
/// recorder's account of its reference and the values of its direct calls, and under `rows` each
/// evidence the reference judged with its result.
pub(crate) static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    parse_strict(include_str!("rules_recorded.json")).expect("the recorded file is strict JSON")
});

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

/// If the 60-second wait expires, the caller panics and the worker can continue running `f`.
pub(crate) fn within_deadline<T: Send + 'static>(
    row: &str,
    f: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || send.send(f()));
    receive
        .recv_timeout(std::time::Duration::from_secs(60))
        .unwrap_or_else(|_| panic!("{row} returns within sixty seconds"))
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
    Watch,
    Seal,
}

/// `watch_for` builds a two-read watch mark from a stopped report of the target's instance. The
/// mark spans from the report's time to the later of that time and the run window's end plus
/// `clock_error_seconds`, and holds the report's `launch`. It returns `None` where the report is
/// absent, names another instance or state, or `watch_for` cannot read a required field or parse
/// `time`, `end`, or `clock_error_seconds` with `exact`.
pub(crate) fn watch_for(files: &BTreeMap<String, Value>) -> Option<Value> {
    let member = |rel: &str, key: &str| match files.get(rel)? {
        Value::Object(file) => file.get(key),
        _ => None,
    };
    let instance = match member("package.json", "target")? {
        Value::Object(target) => target.get("instance")?,
        _ => return None,
    };
    let stopped = "injection/stopped.json";
    if member(stopped, "instance")? != instance || *member(stopped, "state")? != text("stopped") {
        return None;
    }
    let from = member(stopped, "time")?;
    let launch = member(stopped, "launch")?;
    let end = match member("package.json", "run")? {
        Value::Object(run) => run.get("end")?,
        _ => return None,
    };
    let error = member("package.json", "clock_error_seconds")?;
    let reach = &exact(end)? + &exact(error)?;
    let to = if reach < exact(from)? {
        from.clone()
    } else {
        value(&shown(&reach))
    };
    let mut watch = Object::new();
    watch.insert("instance", instance.clone());
    watch.insert("state", text("stopped"));
    watch.insert("from", from.clone());
    watch.insert("to", to);
    watch.insert("reads", int(2));
    watch.insert("launch", launch.clone());
    Some(Value::Object(watch))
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

pub(crate) fn encoded(rel: &str, file: &Value) -> Vec<u8> {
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
    /// one and the span of an absent file dropped; `injection/watch.json`, set to the value
    /// [`watch_for`] returns and removed where it returns `None`; and the digests in
    /// `injection/collected.json`.
    pub(crate) fn bytes(&self) -> BTreeMap<Text, Vec<u8>> {
        self.refreshed()
            .1
            .into_iter()
            .map(|(rel, data)| (Text::from(rel), data))
            .collect()
    }

    pub(crate) fn refresh(&mut self) {
        self.files = self.refreshed().0;
    }

    fn refreshed(&self) -> (BTreeMap<String, Value>, BTreeMap<String, Vec<u8>>) {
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
        if !self.keep.contains(&Stale::Watch) {
            let watch = "injection/watch.json".to_owned();
            match watch_for(&files) {
                Some(mark) => drop(files.insert(watch, mark)),
                None => drop(files.remove(&watch)),
            }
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
            let sealed = Value::Object(sealed);
            out.insert(seal.to_owned(), self.encoded(seal, &sealed));
            files.insert(seal.to_owned(), sealed);
        }
        (files, out)
    }

    pub(crate) fn load(&self) -> Result<Evidence, Refusal> {
        let bounds = FleetBounds::new(&tree(), FILE_LIMIT).expect("the top holds no NUL");
        load_evidence(&self.bytes(), &bounds)
    }

    pub(crate) fn file(&mut self, rel: &str) -> &mut Value {
        self.files
            .get_mut(rel)
            .unwrap_or_else(|| panic!("{rel} stands"))
    }

    pub(crate) fn rows(&mut self, rel: &str) -> &mut Vec<Value> {
        list_mut(self.file(rel))
    }

    pub(crate) fn put(&mut self, rel: &str, file: Value) {
        self.files.insert(rel.to_owned(), file);
    }

    pub(crate) fn drop_file(&mut self, rel: &str) {
        self.files
            .remove(rel)
            .unwrap_or_else(|| panic!("{rel} stands"));
    }

    pub(crate) fn package(&mut self) -> &mut Value {
        self.file("package.json")
    }

    pub(crate) fn roles(&mut self) -> &mut Value {
        self.file("injection/roles.json")
    }

    pub(crate) fn records(&mut self, shard: &str) -> &mut Vec<Value> {
        self.rows(&format!("records/{shard}.jsonl"))
    }

    pub(crate) fn version(&mut self, shard: &str, at: i64, changes: &[(&str, Value)]) {
        let row = self
            .records(shard)
            .iter_mut()
            .find(|v| equal(field(v, "time"), &int(at)))
            .unwrap_or_else(|| panic!("{shard} holds a version at {at}"));
        update(row, changes);
    }

    pub(crate) fn role(&mut self, shard: &str, changes: &[(&str, Value)]) {
        let read = number(field(self.roles(), "time"));
        update(field_mut(field_mut(self.roles(), "shards"), shard), changes);
        for v in self.records(shard) {
            if number(field(v, "time")) <= read {
                update(v, changes);
            }
        }
    }

    pub(crate) fn activations(&mut self, host: &str) -> &mut Vec<Value> {
        let row = self
            .rows("activations.jsonl")
            .iter_mut()
            .find(|row| *field(row, "host") == text(host))
            .unwrap_or_else(|| panic!("{host} has an activations row"));
        list_mut(field_mut(row, "activations"))
    }

    pub(crate) fn give_away(&mut self, shards: &[&str]) {
        let theirs = |value: &Value| {
            shards
                .iter()
                .any(|shard| *field(value, "shard") == text(shard))
        };
        for shard in shards {
            self.role(shard, &[("owner", text("h2")), ("standby", text("h3"))]);
        }
        let moved: Vec<Value> = self
            .activations("h1")
            .iter()
            .filter(|a| theirs(a))
            .cloned()
            .collect();
        self.activations("h1").retain(|a| !theirs(a));
        self.activations("h2").extend(moved);
        let witness = list_mut(field_mut(self.package(), "witness"));
        let keys: Vec<Value> = witness
            .iter()
            .filter(|w| theirs(w))
            .map(|w| field(w, "key").clone())
            .collect();
        witness.retain(|w| !keys.contains(field(w, "key")));
        self.rows("witness.jsonl")
            .retain(|r| !keys.contains(field(r, "key")));
    }

    pub(crate) fn write(&self, root: &Path) {
        for (rel, data) in self.bytes() {
            let path = root.join(rel.to_str().expect("a fixture name is UTF-8"));
            let parent = path.parent().expect("a file has a parent");
            if !parent.exists() {
                DirBuilder::new()
                    .mode(0o700)
                    .create(parent)
                    .unwrap_or_else(|error| panic!("{}: {error}", parent.display()));
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            file.write_all(&data)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        }
    }
}

pub(crate) fn field<'v>(value: &'v Value, key: &str) -> &'v Value {
    object(value)
        .get(key)
        .unwrap_or_else(|| panic!("{value:?} holds {key}"))
}

pub(crate) fn field_mut<'v>(value: &'v mut Value, key: &str) -> &'v mut Value {
    match value {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("{key} stands")),
        other => panic!("{other:?} is an object"),
    }
}

pub(crate) fn list_mut(value: &mut Value) -> &mut Vec<Value> {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is a list"),
    }
}

pub(crate) fn update(value: &mut Value, changes: &[(&str, Value)]) {
    match value {
        Value::Object(object) => {
            for (key, new) in changes {
                object.insert(*key, new.clone());
            }
        }
        other => panic!("{other:?} is an object"),
    }
}

pub(crate) fn text(words: &str) -> Value {
    Value::String(Text::from(words))
}

pub(crate) fn int(at: i64) -> Value {
    value(&at.to_string())
}

pub(crate) type Plant<'p> = &'p dyn Fn(&mut Fixture);

pub(crate) fn planted(plants: &[Plant<'_>]) -> Fixture {
    let mut fixture = Fixture::held();
    for plant in plants {
        plant(&mut fixture);
    }
    fixture
}

pub(crate) fn edits(list: Vec<Edit>) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        for edit in &list {
            fixture.apply(*edit);
        }
    }
}

pub(crate) fn unwatched(fixture: &mut Fixture) {
    fixture.drop_file("injection/watch.json");
    fixture.apply(Edit::Keep(Stale::Watch));
}

pub(crate) const OUTSIDE_REASONS: [(&str, &str); 3] = [
    ("origin", "the simulated world runs no origin"),
    ("provider", "it runs no provider"),
    ("re-enrollment", "it runs no reconciler"),
];

pub(crate) fn simulation(fixture: &mut Fixture) {
    let mut outside = Object::new();
    for (name, reason) in OUTSIDE_REASONS {
        outside.insert(name, text(reason));
    }
    update(
        fixture.package(),
        &[
            ("kind", text("simulation")),
            ("outside", Value::Object(outside)),
        ],
    );
    for (_, rel) in OBSERVATION_FILES {
        fixture.drop_file(rel);
    }
}

pub(crate) fn flood(start: f64, count: u32, prefix: &str) -> impl Fn(&mut Fixture) + use<> {
    let prefix = prefix.to_owned();
    move |fixture: &mut Fixture| {
        let rows = fixture.rows("origin.jsonl");
        for i in 0..count {
            let mut row = Object::new();
            row.insert("time", Value::Float(start + f64::from(i) / 4.0));
            row.insert("key", text(&format!("img/{prefix}-{i}")));
            rows.push(Value::Object(row));
        }
        rows.sort_by_key(time);
    }
}

pub(crate) fn witness_rows(
    key: &str,
    rows: &[(&str, Value, &str)],
) -> impl Fn(&mut Fixture) + use<> {
    let key = key.to_owned();
    let rows: Vec<(String, Value, String)> = rows
        .iter()
        .map(|(host, at, outcome)| ((*host).to_owned(), at.clone(), (*outcome).to_owned()))
        .collect();
    move |fixture: &mut Fixture| {
        let witness = list_mut(field_mut(fixture.package(), "witness"));
        let digest = witness
            .iter()
            .find(|w| *field(w, "key") == text(&key))
            .map(|w| field(w, "sha256").clone())
            .expect("the key is a witness key");
        let kept = fixture.rows("witness.jsonl");
        kept.retain(|r| *field(r, "key") != text(&key));
        for (host, at, outcome) in &rows {
            let mut row = Object::new();
            row.insert("key", text(&key));
            row.insert("host", text(host));
            row.insert("time", at.clone());
            row.insert("outcome", text(outcome));
            let sha = if outcome == "hit" {
                digest.clone()
            } else {
                Value::Null
            };
            row.insert("sha256", sha);
            kept.push(Value::Object(row));
        }
        kept.sort_by_key(time);
    }
}

pub(crate) fn receipt(at: Value, principal: &str, shard: &str) -> impl Fn(&mut Fixture) + use<> {
    let mut row = Object::new();
    row.insert("time", at);
    row.insert("shard", text(shard));
    row.insert("principal", text(principal));
    let row = Value::Object(row);
    move |fixture: &mut Fixture| fixture.rows("records/receipts.jsonl").push(row.clone())
}

pub(crate) fn reviewed() -> Value {
    text(&hexdigest(b"the operator's record of the abort steps"))
}

pub(crate) fn aborted(
    cause: &str,
    guardrail: Option<&str>,
    at: i64,
) -> impl Fn(&mut Fixture) + use<> {
    let mut mark = Object::new();
    mark.insert("cause", text(cause));
    mark.insert("guardrail", guardrail.map_or(Value::Null, text));
    mark.insert("time", int(at));
    mark.insert("detail", Value::Null);
    let mark = Value::Object(mark);
    move |fixture: &mut Fixture| {
        fixture.put("injection/abort.json", mark.clone());
        update(
            fixture.file("injection/restoration.json"),
            &[("reviewed_sha256", reviewed())],
        );
    }
}

pub(crate) fn control(rule: &str) -> impl Fn(&mut Fixture) + use<> {
    let first = controls()
        .into_iter()
        .find(|control| control.rule == rule)
        .unwrap_or_else(|| panic!("{rule} has a control"));
    edits(first.edits)
}

pub(crate) fn at(
    shard: &str,
    versions: &[&[(&str, Value)]],
    before: Option<i64>,
) -> impl Fn(&mut Fixture) + use<> {
    let shard = shard.to_owned();
    let versions: Vec<Vec<(String, Value)>> = versions
        .iter()
        .map(|v| {
            v.iter()
                .map(|(k, x)| ((*k).to_owned(), x.clone()))
                .collect()
        })
        .collect();
    move |fixture: &mut Fixture| {
        let rows = fixture.records(&shard);
        let i = before.map_or(rows.len(), |before| {
            rows.iter()
                .position(|v| equal(field(v, "time"), &int(before)))
                .expect("a version stands at the time")
        });
        let base = rows[i.saturating_sub(1)].clone();
        let made: Vec<Value> = versions
            .iter()
            .map(|changes| {
                let mut v = base.clone();
                let changes: Vec<(&str, Value)> = changes
                    .iter()
                    .map(|(k, x)| (k.as_str(), x.clone()))
                    .collect();
                update(&mut v, &changes);
                v
            })
            .collect();
        rows.splice(i..i, made);
    }
}

pub(crate) fn unenrolled(fixture: &mut Fixture) {
    fixture.version("s1", 150, &[("standby", Value::Null)]);
}

pub(crate) fn restored(at: Value) -> impl Fn(&mut Fixture) + use<> {
    move |fixture: &mut Fixture| {
        update(
            fixture.file("injection/restoration.json"),
            &[("time", at.clone())],
        )
    }
}

pub(crate) fn collected(
    rel: &'static str,
    key: &'static str,
    new: Value,
) -> impl Fn(&mut Fixture) + use<> {
    move |fixture: &mut Fixture| {
        let span = field_mut(fixture.file("coverage.json"), rel);
        update(span, &[(key, new.clone())]);
        let end = number(field(span, "to"));
        fixture.rows(rel).retain(|r| time(r) <= end);
    }
}

pub(crate) fn clock_error(seconds: Value) -> impl Fn(&mut Fixture) + use<> {
    move |fixture: &mut Fixture| {
        update(
            fixture.package(),
            &[("clock_error_seconds", seconds.clone())],
        )
    }
}

pub(crate) const SET_BUDGETS: [(&str, i64); 2] = [("re-enrollment-drain", 100), ("origin-load", 2)];

pub(crate) fn input(rel: &str, what: &str) -> Value {
    let data = std::fs::read(tree().join(rel)).unwrap_or_else(|error| panic!("{rel}: {error}"));
    parse_input(&data, what).unwrap_or_else(|refusal| panic!("{refusal}"))
}

pub(crate) fn catalog() -> Value {
    input(CATALOG, "the game-day catalog")
}

pub(crate) fn profiles() -> Value {
    input("scripts/fis-profiles.json", "the fault-injection profiles")
}

fn budgets_set(catalog: &mut Value, values: &[(&str, Value)]) {
    let budgets = field_mut(catalog, "budgets");
    for (budget, new) in values {
        update(field_mut(budgets, budget), &[("value", new.clone())]);
    }
}

pub(crate) fn gd2(catalog: &mut Value) -> &mut Value {
    list_mut(field_mut(catalog, "entries"))
        .iter_mut()
        .find(|e| *field(e, "id") == text("GD-2"))
        .expect("the catalog holds GD-2")
}

pub(crate) fn blocked_catalog() -> Value {
    let mut catalog = catalog();
    let nulls: Vec<(&str, Value)> = SET_BUDGETS.iter().map(|(b, _)| (*b, Value::Null)).collect();
    budgets_set(&mut catalog, &nulls);
    catalog
}

pub(crate) fn set_catalog() -> Value {
    let mut catalog = catalog();
    let set: Vec<(&str, Value)> = SET_BUDGETS.iter().map(|(b, v)| (*b, int(*v))).collect();
    budgets_set(&mut catalog, &set);
    let entry = gd2(&mut catalog);
    let (tbd, met) = (
        Text::from(format!(": {TBD}")),
        Text::from(": met in the operator file"),
    );
    for prerequisite in list_mut(field_mut(entry, "prerequisites")) {
        if let Value::String(words) = prerequisite {
            *words = words.replace(&tbd, &met);
        }
    }
    update(entry, &[("runbooks", value(r#"["host-loss"]"#))]);
    catalog
}

pub(crate) struct Control {
    pub(crate) rule: &'static str,
    pub(crate) name: &'static str,
    pub(crate) edits: Vec<Edit>,
    pub(crate) guardrail: Option<&'static str>,
}

pub(crate) fn controls() -> Vec<Control> {
    let versions = super::version_controls::controls().iter().map(|c| Control {
        rule: c.rule,
        name: c.name,
        edits: c.edits.to_vec(),
        guardrail: c.guardrail,
    });
    let windows = super::window_controls::controls()
        .into_iter()
        .map(|c| Control {
            rule: c.rule,
            name: c.name,
            edits: c.edits,
            guardrail: c.guardrail,
        });
    let mut all: Vec<Control> = versions.chain(windows).collect();
    let place = |rule: &str| {
        RULES
            .iter()
            .position(|r| r.name == rule)
            .expect("a rule of the table")
    };
    all.sort_by_key(|control| place(control.rule));
    all
}

pub(crate) struct Judged {
    pub(crate) code: i32,
    pub(crate) record: Option<Value>,
    pub(crate) refusal: Option<String>,
}

pub(crate) struct Judging {
    pub(crate) catalog: Value,
    pub(crate) blocked: bool,
    profiles: Value,
}

impl Judging {
    pub(crate) fn blocked_alone() -> Self {
        Self {
            catalog: blocked_catalog(),
            blocked: true,
            profiles: profiles(),
        }
    }

    pub(crate) fn both() -> [Self; 2] {
        let profiles = profiles();
        [
            Self {
                catalog: blocked_catalog(),
                blocked: true,
                profiles: profiles.clone(),
            },
            Self {
                catalog: set_catalog(),
                blocked: false,
                profiles,
            },
        ]
    }

    pub(crate) fn judged(&self, fixture: &Fixture) -> Judged {
        self.judged_files(&fixture.bytes())
    }

    /// `judged_files` judges evidence using the derived values stored in `files`.
    pub(crate) fn judged_files(&self, files: &BTreeMap<Text, Vec<u8>>) -> Judged {
        let bounds = FleetBounds::new(&tree(), FILE_LIMIT).expect("the top holds no NUL");
        let judged = load_evidence(files, &bounds)
            .and_then(|evidence| crate::gameday::judge(&evidence, &self.catalog, &self.profiles));
        exit_and_record(judged)
    }

    pub(crate) fn judged_by(&self, rules: &[Rule], fixture: &Fixture) -> Judged {
        let judged = fixture
            .load()
            .and_then(|evidence| judged_by(rules, &evidence, &self.catalog, &self.profiles));
        exit_and_record(judged)
    }

    pub(crate) fn record(&self, fixture: &Fixture) -> (i32, Value) {
        recorded(self.judged(fixture))
    }

    pub(crate) fn record_by(&self, rules: &[Rule], fixture: &Fixture) -> (i32, Value) {
        recorded(self.judged_by(rules, fixture))
    }

    pub(crate) fn assert_pair(&self, fixture: &Fixture, status: &str, verdict: &str) -> Value {
        let (code, record) = self.record(fixture);
        let pair = (
            field(&record, "run_status").clone(),
            field(&record, "verdict").clone(),
        );
        assert_eq!(
            pair,
            (text(status), text(verdict)),
            "{}",
            str_of(field(&record, "result"))
        );
        assert_eq!(code, i32::from(verdict != "HELD"));
        record
    }

    pub(crate) fn assert_disproven(
        &self,
        fixture: &Fixture,
        rules: &[&str],
        status: &str,
    ) -> Value {
        let record = self.assert_pair(fixture, status, "DISPROVEN");
        assert_eq!(results(&record, "disproven"), names(rules));
        record
    }

    pub(crate) fn assert_refused(&self, fixture: &Fixture, words: &str, catalog: Option<&Value>) {
        let catalog = catalog.unwrap_or(&self.catalog);
        let judging = Self {
            catalog: catalog.clone(),
            blocked: self.blocked,
            profiles: self.profiles.clone(),
        };
        let judged = judging.judged(fixture);
        assert_eq!((judged.code, judged.record.is_none()), (2, true));
        let refusal = judged.refusal.unwrap_or_default();
        assert!(refusal.contains(words), "{refusal} holds {words}");
    }

    pub(crate) fn bound(&self, budget: &str) -> Value {
        let set = field(field(field(&self.catalog, "budgets"), budget), "value").clone();
        if set == Value::Null {
            let package = held("package.json");
            field(field(&package, "working_budgets"), budget).clone()
        } else {
            set
        }
    }
}

/// `exit_and_record` gives the exit code the self-test reads from a judgment: 0 for a HELD record, 1
/// for any other record, 2 for a refusal. `exit_and_record` asserts that each encoded record decodes to
/// its original value.
fn exit_and_record(judged: Result<Value, Refusal>) -> Judged {
    match judged {
        Ok(record) => {
            let data = encode(&record).expect("the record encodes");
            let written = std::str::from_utf8(&data).expect("the record is UTF-8");
            let decoded = parse_strict(written).expect("the record decodes");
            let same = text_sorted(&decoded) == text_sorted(&record);
            assert!(same, "the record's bytes decode to the record");
            let held = *field(&record, "verdict") == text("HELD");
            Judged {
                code: if held { 0 } else { 1 },
                record: Some(decoded),
                refusal: None,
            }
        }
        Err(refusal) => Judged {
            code: 2,
            record: None,
            refusal: Some(refusal.to_string()),
        },
    }
}

fn recorded(judged: Judged) -> (i32, Value) {
    match judged.record {
        Some(record) => (judged.code, record),
        None => panic!("the judge refused: {}", judged.refusal.unwrap_or_default()),
    }
}

pub(crate) fn entry<'r>(record: &'r Value, rule: &str) -> &'r Value {
    field(field(record, "rules"), rule)
}

pub(crate) fn result(record: &Value, rule: &str) -> Value {
    field(entry(record, rule), "result").clone()
}

pub(crate) fn strings(list: &Value) -> Vec<String> {
    match list {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(_) => str_of(item).to_string(),
                other => panic!("expected a string, got {other:?}"),
            })
            .collect(),
        other => panic!("expected a list, got {other:?}"),
    }
}

pub(crate) fn detail(record: &Value, rule: &str) -> Vec<String> {
    strings(field(entry(record, rule), "detail"))
}

pub(crate) fn names(rules: &[&str]) -> BTreeSet<String> {
    rules.iter().map(|rule| (*rule).to_owned()).collect()
}

pub(crate) fn results(record: &Value, word: &str) -> BTreeSet<String> {
    object(field(record, "rules"))
        .iter()
        .filter(|(_, v)| *field(v, "result") == text(word))
        .map(|(name, _)| name.to_string())
        .collect()
}

pub(crate) fn holds(_: &Observed<'_>, _: &Facts) -> RuleResult {
    found_or_held(
        Vec::new(),
        Text::from("stands in for the rule"),
        false,
        Vec::new(),
    )
}

pub(crate) fn replaced(rule: &str) -> Vec<Rule> {
    let mut rules = RULES.to_vec();
    let row = rules
        .iter_mut()
        .find(|row| row.name == rule)
        .unwrap_or_else(|| panic!("no rule is named {rule}"));
    *row = row.graded_by(Evaluator::new(holds, Span::Run));
    rules
}

const GUARDED: [(&str, usize); 8] = [
    ("no-generation-change", 0),
    ("no-volume-created", 1),
    ("no-replacement-receipt", 2),
    ("others-keep-owner", 3),
    ("changes-hands-once", 4),
    ("origin-load", 5),
    ("standby-again", 6),
    ("one-owner-per-tenure", 7),
];

pub(crate) fn guardrail(rule: &str) -> &'static str {
    let (_, at) = GUARDED
        .iter()
        .find(|(name, _)| *name == rule)
        .unwrap_or_else(|| panic!("{rule} names a guardrail"));
    WRITTEN_GUARDRAILS[*at]
}

pub(crate) fn origin_rows(rows: Vec<(f64, String)>) -> impl Fn(&mut Fixture) + use<> {
    let mut rows = rows;
    rows.sort_by(|a, b| {
        let by_time = a.0.partial_cmp(&b.0).expect("a finite time");
        by_time.then_with(|| a.1.cmp(&b.1))
    });
    let rows: Vec<Value> = rows
        .into_iter()
        .map(|(at, key)| {
            let mut row = Object::new();
            row.insert("time", Value::Float(at));
            row.insert("key", text(&key));
            Value::Object(row)
        })
        .collect();
    move |fixture: &mut Fixture| fixture.put("origin.jsonl", Value::Array(rows.clone()))
}
