use std::ffi::OsString;
use std::fs;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::links::{Outcome, check};
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;

pub(crate) const REGISTRY: &str = "verification/models/links.json";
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

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object.get(key).unwrap_or_else(|| panic!("no member {key}")),
        _ => panic!("{key} of a value that is no object"),
    }
}

pub(crate) fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

pub(crate) const ALL: [&str; 3] = ["Lifecycle", "Identity", "Recovery"];

pub(crate) fn object(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        _ => panic!("an object"),
    }
}

pub(crate) struct Scratch(pub(crate) PathBuf);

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
    load: String,
    exchanges: Vec<(String, String)>,
    pub(crate) env: Vec<(OsString, OsString)>,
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
    pub(crate) fn new(label: &str) -> Self {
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

    pub(crate) fn write_registry(&self, data: &Value) {
        fs::write(self.path(REGISTRY), json::line(data)).expect("the registry is written");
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

    pub(super) fn cases(&mut self, runner: &str, name: &str) {
        let entry = record(runner)[1..]
            .iter()
            .find(|entry| *member(member(entry, "request"), "name") == string(name))
            .unwrap_or_else(|| panic!("{runner} answers no cases of {name}"));
        let number = self.exchanges.len() + 1;
        let answered = (
            line(number, member(entry, "request")),
            line(number, member(entry, "answer")),
        );
        self.exchanges.push(answered);
    }

    pub(crate) fn models(&mut self, runner: &str, names: &[&str]) {
        for name in names {
            self.model(name);
            self.cases(runner, &format!("{name}.tla"));
        }
    }

    pub(super) fn raw(&mut self, record_name: &str, ask: &str, answer: &str) {
        let entry = record(record_name)[1..]
            .iter()
            .find(|entry| *member(member(entry, "request"), "ask") == string(ask))
            .unwrap_or_else(|| panic!("{record_name} asks no {ask}"));
        let number = self.exchanges.len() + 1;
        let request = line(number, member(entry, "request"));
        self.exchanges.push((request, answer.to_owned()));
    }

    /// `file` writes the planted text of the record `name` at its request's resolved path under the
    /// root and appends a `file` exchange: the record's `cited` path and `self.root.join(resolved)`,
    /// answered with the record's answer, where `<root>` stands for the tree's root. A planted byte
    /// that is no UTF-8 stands in the record as the surrogate that `Text::to_os` turns back into that
    /// byte. A file that stands at the path already must hold the planted bytes.
    pub(super) fn file(&mut self, name: &str) {
        let [_, entry] = record(name) else {
            panic!("{name} holds a load and one exchange");
        };
        let request = member(entry, "request");
        assert_eq!(*member(request, "ask"), string("file"), "{name}");
        let os = |value: &Value| match value {
            Value::String(text) => text.to_os().expect("a recorded text names bytes"),
            _ => panic!("a recorded text"),
        };
        let resolved = os(member(request, "resolved"));
        assert!(
            Path::new(&resolved)
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "{name} plants its file under the tree's root"
        );
        let path = self.root.join(resolved);
        let parent = path.parent().expect("a planted file has a directory");
        fs::create_dir_all(parent).expect("the planted file's directory is made");
        let planted = os(member(entry, "planted"));
        assert!(
            !planted
                .as_encoded_bytes()
                .windows(6)
                .any(|window| window == b"<root>"),
            "{name} plants the text that stands for the root"
        );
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
                "{name} plants other bytes over {}",
                path.display()
            ),
            Err(error) => panic!("{}: {error}", path.display()),
        }
        let mut asked = Object::new();
        asked.insert("ask", string("file"));
        asked.insert("cited", member(request, "cited").clone());
        asked.insert("resolved", Value::String(Text::from_os(path.as_os_str())));
        let root = json::line(&Value::String(Text::from_os(self.root.as_os_str())));
        let number = self.exchanges.len() + 1;
        let answer =
            line(number, member(entry, "answer")).replace("<root>", &root[1..root.len() - 1]);
        self.exchanges
            .push((line(number, &Value::Object(asked)), answer));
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

pub(super) const OUTSIDE: &str = ": an enrolled model must be named tla/<file> and lie in tla/ of the tree, where tla/check.py reads its models";

pub(super) fn models_of(data: &mut Value) -> &mut Vec<Value> {
    match object(data).get_mut("models") {
        Some(Value::Array(models)) => models,
        _ => panic!("the registry holds models"),
    }
}

pub(super) fn rows(data: &mut Value) -> &mut Vec<Value> {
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
    pub(crate) fn write_answers(&self) {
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

    pub(crate) fn ended_at_input_end(&self) -> bool {
        self.scratch.0.join("eof").exists()
    }

    pub(crate) fn started(&self) -> bool {
        self.scratch.0.join("pid").exists()
    }

    pub(crate) fn requests(&self) -> Vec<String> {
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

    pub(crate) fn asked(&self) {
        assert!(self.started(), "the child started");
        assert_eq!(self.requests(), self.expected());
    }

    pub(crate) fn unstarted(&self) {
        assert!(!self.started(), "a registry breach starts no child");
        assert!(self.requests().is_empty());
    }
}

pub(super) fn passing_control(label: &str) {
    let mut control = Tree::new(label);
    control.models("runner", &ALL);
    assert_eq!(control.check(), lines(&[]));
    control.asked();
}

pub(super) fn text(pieces: &[&str], code: u32) -> Text {
    let mut codes: Vec<u32> = pieces[0].chars().map(u32::from).collect();
    codes.push(code);
    codes.extend(pieces[1].chars().map(u32::from));
    Text::from_code_points(codes).expect("each code point is at most U+10FFFF")
}
