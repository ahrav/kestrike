use std::ffi::OsString;
use std::fs;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::links::{Outcome, check};
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;

pub(super) const REGISTRY: &str = "verification/models/links.json";
pub(super) const MODEL: &str = "tla/Lifecycle.tla";

fn here() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/links")
}

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    let text = fs::read_to_string(here().join("recorded.json")).expect("the records read");
    match json::parse(&text).expect("the records are JSON") {
        Value::Object(records) => records,
        _ => panic!("the records are an object"),
    }
});

fn record(name: &str) -> &'static [Value] {
    match RECORDED.get(name) {
        Some(Value::Array(entries)) => entries,
        _ => panic!("no record {name}"),
    }
}

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object.get(key).unwrap_or_else(|| panic!("no member {key}")),
        _ => panic!("{key} of a value that is no object"),
    }
}

pub(super) fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

/// Each `Case` stands for one entry of the runner's `cases()`.
pub(super) struct Case {
    pub(super) target: &'static str,
    pub(super) completes: bool,
    pub(super) coverage: Vec<&'static str>,
}

/// The fourth case and the last are violations.
pub(super) fn runner() -> Vec<Case> {
    let case = |target, completes, coverage: &[&'static str]| Case {
        target,
        completes,
        coverage: coverage.to_vec(),
    };
    vec![
        case(
            "Lifecycle.tla",
            true,
            &[
                "CBegin",
                "CSend",
                "CNicReturn",
                "CExpire",
                "CAbandon",
                "CClose",
            ],
        ),
        case("Lifecycle.tla", true, &["DTerminal", "Done"]),
        case("Lifecycle.tla", true, &["RChunk", "RDone"]),
        case("Lifecycle.tla", false, &["CBegin"]),
        case("Identity.tla", true, &["Admit", "Tick", "Done"]),
        case("Recovery.tla", true, &["Fill", "Land", "Crash"]),
        case("Recovery.tla", false, &["Fill"]),
    ]
}

fn cases_answer(cases: &[Case], name: &str) -> Value {
    let rows = cases
        .iter()
        .map(|case| {
            if case.target == name && case.completes {
                Value::Array(case.coverage.iter().map(|action| string(action)).collect())
            } else {
                Value::Null
            }
        })
        .collect();
    let mut answer = Object::new();
    answer.insert("ok", Value::Array(rows));
    Value::Object(answer)
}

pub(super) struct Scratch(pub(super) PathBuf);

impl Scratch {
    pub(super) fn new(label: &str) -> Self {
        let parent = std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory resolves");
        let prefix = format!("kestrike-tools-links-{label}-");
        Self(make_temp_dir(&prefix, &parent).expect("the scratch directory is made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copied(from: &Path, to: &Path) {
    fs::create_dir(to).unwrap_or_else(|error| panic!("{}: {error}", to.display()));
    for entry in fs::read_dir(from).expect("the tree lists") {
        let entry = entry.expect("the tree lists");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("the entry's type reads").is_dir() {
            copied(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("the file copies");
        }
    }
}

pub(super) struct Tree {
    pub(super) scratch: Scratch,
    pub(super) root: PathBuf,
    load: String,
    exchanges: Vec<(String, String)>,
    pub(super) env: Vec<(OsString, OsString)>,
}

fn line(number: usize, entry: &Value) -> String {
    let mut object = Object::new();
    object.insert(
        "n",
        Value::Integer(u64::try_from(number).expect("a small number").into()),
    );
    if let Value::Object(members) = entry {
        for (key, value) in members.iter() {
            object.insert(key.clone(), value.clone());
        }
    }
    json::line(&Value::Object(object))
}

impl Tree {
    pub(super) fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
        let root = scratch.0.join("root");
        copied(&here().join("tree"), &root);
        let path = here().into_os_string();
        assert!(
            !path.as_encoded_bytes().contains(&b':'),
            "the stand-in's directory is one PATH entry"
        );
        let env = vec![
            ("PATH".into(), path),
            ("LINKS_CASE".into(), scratch.0.clone().into_os_string()),
        ];
        Self {
            scratch,
            root,
            load: "{\"n\": 0, \"ok\": null}".to_owned(),
            exchanges: Vec::new(),
            env,
        }
    }

    pub(super) fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    pub(super) fn edit(&self, relative: &str, old: &str, new: &str) {
        let text = fs::read_to_string(self.path(relative)).expect("the file reads");
        assert_eq!(text.matches(old).count(), 1, "{old:?} in {relative}");
        fs::write(self.path(relative), text.replacen(old, new, 1)).expect("the file is written");
    }

    pub(super) fn registry(&self) -> Value {
        json::parse(&fs::read_to_string(self.path(REGISTRY)).expect("the registry reads"))
            .expect("the registry is JSON")
    }

    pub(super) fn write_registry(&self, data: &Value) {
        fs::write(self.path(REGISTRY), json::line(data)).expect("the registry is written");
    }

    pub(super) fn index(&self, name: &str) -> usize {
        rows(&mut self.registry())
            .iter()
            .position(|row| is_row(row, MODEL, name))
            .expect("the row stands")
    }

    pub(super) fn change_row(&self, name: &str, change: impl FnOnce(&mut Vec<Value>, usize)) {
        let mut data = self.registry();
        let rows = rows(&mut data);
        let at = rows
            .iter()
            .position(|row| is_row(row, MODEL, name))
            .expect("the row stands");
        change(rows, at);
        self.write_registry(&data);
    }

    pub(super) fn load(&mut self, name: &str) {
        self.load = line(0, member(&record(name)[0], "load"));
    }

    pub(super) fn exchange(&mut self, name: &str, asks: &[&str]) {
        for entry in &record(name)[1..] {
            let request = member(entry, "request");
            if asks
                .iter()
                .any(|ask| *member(request, "ask") == string(ask))
            {
                let number = self.exchanges.len() + 1;
                let answered = (line(number, request), line(number, member(entry, "answer")));
                self.exchanges.push(answered);
            }
        }
    }

    pub(super) fn model(&mut self, name: &str) {
        self.exchange(name, &["definitions", "identifiers"]);
    }

    pub(super) fn cases(&mut self, cases: &[Case], name: &str) {
        let number = self.exchanges.len() + 1;
        let mut request = Object::new();
        request.insert("ask", string("cases"));
        request.insert("name", string(name));
        let answered = (
            line(number, &Value::Object(request)),
            line(number, &cases_answer(cases, name)),
        );
        self.exchanges.push(answered);
    }

    pub(super) fn models(&mut self, cases: &[Case], names: &[&str]) {
        for name in names {
            self.model(name);
            self.cases(cases, &format!("{name}.tla"));
        }
    }
}

fn rows(data: &mut Value) -> &mut Vec<Value> {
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

pub(super) fn null() -> OwnedFd {
    fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("the null device opens")
        .into()
}

pub(super) fn lines(lines: &[&str]) -> Outcome {
    Outcome::Refused(lines.iter().copied().map(Text::from).collect())
}

pub(super) fn ended(line: &str) -> Outcome {
    Outcome::Ended(Text::from(line))
}

impl Tree {
    fn write_answers(&self) {
        let mut answers = format!("{}\n", self.load);
        for (_, answer) in &self.exchanges {
            answers.push_str(answer);
            answers.push('\n');
        }
        fs::write(self.scratch.0.join("answers"), answers).expect("the answers are written");
    }

    pub(super) fn check(&self) -> Outcome {
        self.check_with(&mut || false)
    }

    pub(super) fn check_with(&self, stop: &mut (dyn FnMut() -> bool + Send)) -> Outcome {
        self.write_answers();
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, || check(&self.root, &self.env, null(), stop))
                .expect("the check's thread starts")
                .join()
                .expect("the check returns")
        })
    }

    pub(super) fn started(&self) -> bool {
        self.scratch.0.join("pid").exists()
    }

    pub(super) fn requests(&self) -> Vec<String> {
        match fs::read_to_string(self.scratch.0.join("requests")) {
            Ok(text) => text.lines().map(str::to_owned).collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("the requests read: {error}"),
        }
    }

    pub(super) fn expected(&self) -> Vec<String> {
        self.exchanges
            .iter()
            .map(|(request, _)| request.clone())
            .collect()
    }

    pub(super) fn asked(&self) {
        assert!(self.started(), "the child started");
        assert_eq!(self.requests(), self.expected());
    }

    pub(super) fn unstarted(&self) {
        assert!(!self.started(), "a registry breach starts no child");
        assert!(self.requests().is_empty());
    }
}
