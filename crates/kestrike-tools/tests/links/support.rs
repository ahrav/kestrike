use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::links::{Outcome, check};
use kestrike_tools::text::Text;
use kestrike_tools::tla_check::{Case, cases, completes};

use crate::paths::tests::Scratch;

pub(crate) const REGISTRY: &str = "verification/models/links.json";
/// The digests of the actions' definitions, by model and then by action.
pub(crate) const DEFINITIONS: &str = "verification/models/definitions.json";
pub(super) const MODEL: &str = "tla/Lifecycle.tla";

fn here() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/links")
}

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    let text = fs::read_to_string(here().join("recorded.json")).expect("the records read");
    match json::parse_unique(&text) {
        Ok(Value::Object(records)) => records,
        Ok(_) => panic!("the records are an object"),
        Err(error) => panic!("recorded.json: {error}"),
    }
});

fn record(name: &str) -> &'static [Value] {
    match RECORDED.get(name) {
        Some(Value::Array(entries)) => entries,
        _ => panic!("no record {name}"),
    }
}

/// `FILES` holds the head, generated input rows, and the registry's files by blob.
pub(super) static FILES: LazyLock<Value> = LazyLock::new(|| {
    let text = fs::read_to_string(here().join("files_recorded.json")).expect("the rows read");
    json::parse_unique(&text).unwrap_or_else(|error| panic!("files_recorded.json: {error}"))
});

pub(super) fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    match member(value, key) {
        Value::Array(items) => items,
        _ => panic!("{key} is a list"),
    }
}

pub(super) fn os(value: &Value) -> std::ffi::OsString {
    match value {
        Value::String(text) => text.to_os().expect("a recorded text names bytes"),
        _ => panic!("a recorded text"),
    }
}

pub(super) fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object.get(key).unwrap_or_else(|| panic!("no member {key}")),
        _ => panic!("{key} of a value that is no object"),
    }
}

#[test]
fn runner_definitions_and_identifiers_match_the_recorded_answers() {
    use kestrike_tools::tla_check::{definitions, identifiers};

    fn read(value: &Value) -> &str {
        match value {
            Value::String(text) => text.to_str().expect("a Unicode string"),
            _ => panic!("a recorded string"),
        }
    }
    let mut counts = (0, 0);
    for name in [
        "Lifecycle",
        "Identity",
        "Recovery",
        "fresh",
        "bounds",
        "never-ends",
        "removed",
        "no-next",
        "edges",
        "disjunct-0",
        "disjunct-1",
        "disjunct-2",
        "disjunct-3",
        "disjunct-4",
        "disjunct-5",
        "braces",
        "step-only",
    ] {
        for entry in &record(name)[1..] {
            let request = member(entry, "request");
            let expected = member(member(entry, "answer"), "ok");
            match read(member(request, "ask")) {
                "definitions" => {
                    let found = definitions(read(member(request, "text"))).expect("a module");
                    if let Some(next) = found.get("Next") {
                        assert_eq!(string(&next.body), *member(expected, "next"), "{name}");
                        let found = found.ordered().iter().map(|d| string(&d.name)).collect();
                        assert_eq!(Value::Array(found), *member(expected, "names"), "{name}");
                    } else {
                        assert_eq!(Value::Null, *member(expected, "next"), "{name}");
                    }
                    counts.0 += 1;
                }
                "identifiers" => {
                    let Value::Array(texts) = member(request, "texts") else {
                        panic!("a list of texts");
                    };
                    let lists = texts
                        .iter()
                        .map(|text| Value::Array(identifiers(read(text)).map(string).collect()));
                    assert_eq!(Value::Array(lists.collect()), *expected, "{name}");
                    counts.1 += 1;
                }
                ask => panic!("unexpected request {ask} in {name}"),
            }
        }
    }
    assert_eq!(counts, (17, 15));
}

pub(crate) fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

pub(crate) const ALL: [&str; 3] = ["Lifecycle", "Identity", "Recovery"];

/// `MODEL_PROBES` counts probe calls for all three models with zero cited Rust paths.
pub(super) const MODEL_PROBES: usize = 1 + 3 * ALL.len();

pub(crate) fn object(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        _ => panic!("an object"),
    }
}

pub(super) fn scratch(label: &str) -> Scratch {
    Scratch::new(&format!("links-{label}"))
}

fn copied(from: &Path, to: &Path) {
    fs::create_dir(to).unwrap_or_else(|error| panic!("{}: {error}", to.display()));
    for entry in fs::read_dir(from).expect("the tree lists") {
        let entry = entry.expect("the tree lists");
        let target = to.join(entry.file_name());
        let kind = entry.file_type().expect("the entry's type reads");
        if kind.is_dir() {
            copied(&entry.path(), &target);
        } else if kind.is_file() {
            fs::copy(entry.path(), &target).expect("the file copies");
        } else {
            panic!("{} is no file or directory", entry.path().display());
        }
    }
}

pub(crate) struct Tree {
    pub(crate) scratch: Scratch,
    pub(crate) root: PathBuf,
    pub(super) runner_cases: Vec<Case>,
}

pub(crate) fn abstraction_row(model: &str, action: &str) -> Value {
    let mut row = Object::new();
    for (key, value) in [
        ("model", model),
        ("kind", "action"),
        ("name", action),
        ("note", "fixture"),
        ("abstraction", "fixture"),
    ] {
        row.insert(key, string(value));
    }
    Value::Object(row)
}

/// The digest of `definitions` by the rule of the tool's help: each is written with one blank between two tokens, and
/// they stand in the order of their names.
pub(crate) fn digest(definitions: &[&str]) -> String {
    let written = definitions
        .iter()
        .map(|text| text.replace(' ', "\n") + "\n\n");
    kestrike_tools::python::hexdigest(written.collect::<String>().as_bytes())
}

/// Lays the entry of the action that `row` cites in `recorded`, with the [`digest`] of `definitions` and that of the
/// row's [`words`].
pub(crate) fn entry(recorded: &mut Value, row: &Value, definitions: &[&str]) {
    let (model, action) = named(row).expect("a row names its model and its action");
    let recorded = object(recorded);
    if recorded.get(model).is_none() {
        recorded.insert(model, Value::Object(Object::new()));
    }
    let mut entry = Object::new();
    entry.insert("digest", string(&digest(definitions)));
    entry.insert("words", string(&words(row)));
    let entries = recorded.get_mut(model).expect("the model's entries");
    object(entries).insert(action, Value::Object(entry));
}

/// The model and the action of `row`, where both are texts.
fn named(row: &Value) -> Option<(&str, &str)> {
    let Value::Object(row) = row else {
        return None;
    };
    match (row.get("model"), row.get("name")) {
        (Some(Value::String(model)), Some(Value::String(name))) => {
            Some((model.to_str()?, name.to_str()?))
        }
        _ => None,
    }
}

/// The digest of a row's words: the SHA-256 of the row as one line of JSON with sorted members, where no anchor holds
/// the digest of its item.
fn words(row: &Value) -> String {
    let mut row = row.clone();
    if let Value::Object(row) = &mut row
        && let Some(Value::Array(anchors)) = row.get_mut("anchors")
    {
        for anchor in anchors {
            if let Value::Object(anchor) = anchor {
                anchor.remove("digest");
            }
        }
    }
    kestrike_tools::python::hexdigest(json::line_sorted(&row).as_bytes())
}

pub(crate) fn declared_models(
    cited: &str,
    quote: &str,
    recorded_action: Option<&str>,
) -> (std::collections::BTreeMap<String, String>, String) {
    use std::collections::BTreeMap;
    use std::fmt::Write;

    fn fields<const N: usize>(items: [(&str, Value); N]) -> Object {
        let mut object = Object::new();
        for (name, value) in items {
            object.insert(name, value);
        }
        object
    }
    let mut coverage: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for case in cases() {
        let counts = completes(&case).expect("a declared exit");
        let target = coverage.entry(case.target).or_default();
        if counts && case.mutation.is_none() {
            target.extend(case.coverage);
        }
    }
    let lifecycle = &coverage["Lifecycle.tla"];
    let cited_action =
        recorded_action.unwrap_or_else(|| lifecycle.first().expect("Lifecycle has coverage"));
    assert!(
        lifecycle.contains(cited_action),
        "the cited action is in Lifecycle's coverage"
    );
    let mut sources = BTreeMap::new();
    let mut recorded = Value::Object(Object::new());
    let mut models = Vec::new();
    let mut rows = Vec::new();
    for (name, actions) in &coverage {
        let path = format!("tla/{name}");
        let module_name = name.strip_suffix(".tla").expect("a declared model file");
        let mut module = format!("---- MODULE {module_name} ----\n");
        models.push(Value::Object(fields([
            ("path", string(&path)),
            ("kinds", Value::Array(vec![string("action")])),
        ])));
        for action in actions {
            writeln!(module, "{action} == TRUE").expect("a definition is written");
            let mut row = abstraction_row(&path, action);
            if path == MODEL && action == cited_action {
                let anchor = fields([("path", string(cited)), ("quote", string(quote))]);
                object(&mut row).remove("abstraction");
                object(&mut row).insert("anchors", Value::Array(vec![Value::Object(anchor)]));
            }
            entry(&mut recorded, &row, &[&format!("{action} == TRUE")]);
            rows.push(row);
        }
        writeln!(
            module,
            "Next == {}\n====",
            actions
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" \\/ ")
        )
        .expect("Next is written");
        sources.insert(path, module);
    }
    sources.insert(DEFINITIONS.to_owned(), json::line(&recorded));
    let registry = fields([
        ("models", Value::Array(models)),
        ("rows", Value::Array(rows)),
    ]);
    (sources, json::line(&Value::Object(registry)))
}

fn made_cases(runner: &str, target: &str) -> Vec<Case> {
    let coverage: &[&[&str]] = match target {
        "Lifecycle.tla" => &[
            &[
                "CBegin",
                "CSend",
                "CNicReturn",
                "CExpire",
                "CAbandon",
                "CClose",
            ],
            &["DTerminal", "Done"],
            &["RChunk", "RDone"],
        ],
        "Identity.tla" => &[&["Admit", "Tick", "Done"]],
        "Recovery.tla" => &[&["Fill", "Land", "Crash"]],
        _ => panic!("no made cases of {target}"),
    };
    let mut made: Vec<_> = coverage
        .iter()
        .enumerate()
        .map(|(n, names)| Case::new(&format!("made-{n}"), "Base.cfg", "Base.tla", target, names))
        .collect();
    if target == "Lifecycle.tla" {
        match runner {
            "runner" => (),
            "runner-fresh" => made[1].coverage.push("Fresh".into()),
            "runner-omits" => made[0].coverage.retain(|name| name != "CNicReturn"),
            "runner-omits-two" => made[0]
                .coverage
                .retain(|name| !matches!(name.as_str(), "CExpire" | "CAbandon")),
            "runner-ghost" => made[2].coverage.push("Ghost".into()),
            _ => panic!("no case variation {runner}"),
        }
    }
    made
}

impl Tree {
    pub(crate) fn new(label: &str) -> Self {
        let scratch = scratch(label);
        let root = scratch.0.join("root");
        copied(&here().join("tree"), &root);
        Self {
            scratch,
            root,
            runner_cases: ALL
                .into_iter()
                .flat_map(|name| made_cases("runner", &format!("{name}.tla")))
                .collect(),
        }
    }

    pub(crate) fn declared(label: &str) -> Self {
        let mut tree = Self::new(label);
        let (models, registry) = declared_models("crates/planted/item.rs", "fn braces(", None);
        for (path, model) in models {
            fs::write(tree.path(&path), model).expect("the model is written");
        }
        fs::write(tree.path(REGISTRY), registry).expect("the registry is written");
        tree.file("file-item");
        tree
    }

    pub(crate) fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    pub(super) fn edit(&self, relative: &str, old: &str, new: &str) {
        let text = fs::read_to_string(self.path(relative)).expect("the file reads");
        assert_eq!(text.matches(old).count(), 1, "{old:?} in {relative}");
        fs::write(self.path(relative), text.replacen(old, new, 1)).expect("the file is written");
    }

    pub(crate) fn registry(&self) -> Value {
        let text = fs::read_to_string(self.path(REGISTRY)).expect("the registry reads");
        json::parse_unique(&text).unwrap_or_else(|error| panic!("the registry: {error}"))
    }

    /// Writes `data` as the registry and lays the digest of each row's [`words`] in the entry that its action has.
    pub(crate) fn write_registry(&self, data: &Value) {
        fs::write(self.path(REGISTRY), json::line(data)).expect("the registry is written");
        let rows = match data {
            Value::Object(registry) => registry.get("rows"),
            _ => None,
        };
        let Some(Value::Array(rows)) = rows else {
            return;
        };
        self.change_entries(|entries| {
            for (row, (model, action)) in rows.iter().filter_map(|row| Some((row, named(row)?))) {
                let entries = object(entries).get_mut(model).map(object);
                if let Some(entry) = entries.and_then(|entries| entries.get_mut(action)) {
                    object(entry).insert("words", string(&words(row)));
                }
            }
        });
    }

    /// Rewrites the entries of [`DEFINITIONS`] through `change`.
    pub(super) fn change_entries(&self, change: impl FnOnce(&mut Value)) {
        let text = fs::read_to_string(self.path(DEFINITIONS)).expect("the entries read");
        let mut recorded = json::parse_unique(&text).expect("the entries parse");
        change(&mut recorded);
        fs::write(self.path(DEFINITIONS), json::line(&recorded)).expect("the entries are written");
    }

    pub(super) fn index(&self, name: &str) -> usize {
        rows(&mut self.registry())
            .iter()
            .position(|row| is_row(row, MODEL, name))
            .expect("the row stands")
    }

    pub(crate) fn change_row(&self, name: &str, change: impl FnOnce(&mut Vec<Value>, usize)) {
        let mut data = self.registry();
        let rows = rows(&mut data);
        let at = rows
            .iter()
            .position(|row| is_row(row, MODEL, name))
            .expect("the row stands");
        change(rows, at);
        self.write_registry(&data);
    }

    pub(super) fn cases(&mut self, runner: &str, name: &str) {
        self.runner_cases.retain(|case| case.target != name);
        self.runner_cases.extend(made_cases(runner, name));
    }

    pub(super) fn file(&mut self, name: &str) {
        let row = list(&FILES, "rows")
            .iter()
            .find(|row| *member(row, "name") == string(name))
            .unwrap_or_else(|| panic!("no row {name}"));
        self.plant(row);
    }

    /// `plant` writes the row's `planted` bytes at its `resolved` path under the root. For each
    /// invalid UTF-8 byte, the row stores a surrogate that `Text::to_os` decodes into that byte. An
    /// existing file at that path must hold the planted bytes.
    pub(super) fn plant(&mut self, row: &Value) {
        let name = member(row, "name");
        let resolved = os(member(row, "resolved"));
        assert!(
            Path::new(&resolved)
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "{name:?} plants its file under the tree's root"
        );
        let path = self.root.join(resolved);
        let parent = path.parent().expect("a planted file has a directory");
        fs::create_dir_all(parent).expect("the planted file's directory is made");
        let planted = os(member(row, "planted"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => std::io::Write::write_all(&mut file, planted.as_encoded_bytes())
                .expect("the planted file is written"),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => assert_eq!(
                fs::read(&path).expect("the planted file reads"),
                planted.as_encoded_bytes(),
                "{name:?} plants other bytes over {}",
                path.display()
            ),
            Err(error) => panic!("{}: {error}", path.display()),
        }
    }

    pub(super) fn check(&self) -> Outcome {
        self.check_with(&mut || false)
    }

    pub(super) fn check_with(&self, stop: &mut (dyn FnMut() -> bool + Send)) -> Outcome {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, || check(&self.root, &self.runner_cases, stop))
                .expect("the check's thread starts")
                .join()
                .expect("the check returns")
        })
    }

    /// `probed` returns the outcome and the probe's call count. The probe returns `false` on each
    /// call. The check calls the probe once after reading the registry, three times per model it reads,
    /// and once before reading each cited Rust path.
    pub(super) fn probed(&self) -> (Outcome, usize) {
        let mut asks = 0_usize;
        let outcome = self.check_with(&mut || {
            asks += 1;
            false
        });
        (outcome, asks)
    }

    pub(super) fn enroll(&self, path: Value, first: bool) {
        let mut data = self.registry();
        let mut enrolled = Object::new();
        enrolled.insert("path", path);
        enrolled.insert("kinds", Value::Array(vec![string("action")]));
        let models = models_of(&mut data);
        let at = if first { 0 } else { models.len() };
        models.insert(at, Value::Object(enrolled));
        self.write_registry(&data);
    }
}

pub(super) const OUTSIDE: &str = ": an enrolled model must be named tla/<file> or quint/<family>.qnt and lie in that directory of the tree, where its runner reads its models";

pub(super) fn models_of(data: &mut Value) -> &mut Vec<Value> {
    match object(data).get_mut("models") {
        Some(Value::Array(models)) => models,
        _ => panic!("the registry holds models"),
    }
}

pub(crate) fn rows(data: &mut Value) -> &mut Vec<Value> {
    match data {
        Value::Object(object) => match object.get_mut("rows") {
            Some(Value::Array(rows)) => rows,
            _ => panic!("the registry holds rows"),
        },
        _ => panic!("the registry is an object"),
    }
}

fn is_row(row: &Value, model: &str, name: &str) -> bool {
    *member(row, "model") == string(model) && *member(row, "name") == string(name)
}

pub(super) fn lines(lines: &[&str]) -> Outcome {
    Outcome::Refused(lines.iter().copied().map(Text::from).collect())
}

pub(super) fn ended(line: &str) -> Outcome {
    Outcome::Ended(Text::from(line))
}

pub(super) fn passing_control(label: &str) {
    let control = Tree::new(label);
    assert_eq!(control.check(), lines(&[]));
}

pub(super) fn text(pieces: &[&str], code: u32) -> Text {
    let mut codes: Vec<u32> = pieces[0].chars().map(u32::from).collect();
    codes.push(code);
    codes.extend(pieces[1].chars().map(u32::from));
    Text::from_code_points(codes).expect("each code point is at most U+10FFFF")
}
