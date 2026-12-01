//! The cases of the whole check run on a scratch repository of their own. For each anchor of the
//! frame a case gives, [`Tree::new`] writes a file at the anchor's path and replies for the
//! replaying stand-ins that declare the anchor's symbol there; the case's other files and rows stand
//! beside them.

use std::collections::BTreeSet;
use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::Sources;
pub(crate) use super::edits_support::name;
use super::edits_support::{apply, string};
use super::patterns::VARIANT;
use super::records::{RecordKind, Records, canonical};
use super::records_support::{build, committed, object};
use super::sources_support::{Replayed, replayed};
use super::test_support::{items, members};
use super::tracked_tree::{environ, tracked_tree};
pub(super) use super::vocabulary::string as text_value;
use super::vocabulary::{FAMILY, FIXED, READERS};
use crate::environ::remove;
use crate::hit_gate::test_support::top;
use crate::hit_gate::{Form, Kind, MANIFEST, Refusal, read_document};
use crate::json::{self, Integer, Object, Value};
use crate::paths::plain;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_frame.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

pub(crate) fn rows(section: &str) -> &'static [Value] {
    items(
        RECORDED
            .get(section)
            .unwrap_or_else(|| panic!("the recorded document holds {section}")),
    )
}

pub(crate) fn qualification() -> Value {
    let (document, _) = read_document(&top().join(MANIFEST), Form::Path)
        .unwrap_or_else(|refusal| panic!("the committed manifest reads: {refusal}"));
    members(&document)
        .get("qualification")
        .expect("the manifest holds its qualification")
        .clone()
}

fn member<'a>(value: &'a Value, path: &[Value]) -> &'a Value {
    path.iter().fold(value, |value, key| match (value, key) {
        (Value::Object(object), Value::String(key)) => object
            .get_text(key)
            .unwrap_or_else(|| panic!("the object holds {key:?}")),
        (value, key) => panic!("{key:?} names no member of {value:?}"),
    })
}

fn edit(operation: &str, path: Vec<Value>, argument: Option<Value>) -> Value {
    let mut edit = vec![Value::String(Text::from(operation)), Value::Array(path)];
    edit.extend(argument);
    Value::Array(vec![Value::Array(edit)])
}

/// `edited` applies `edits` to `document` in order. Beside the operations of [`apply`], `copy` sets
/// its path to a copy of the member at its second path in `document` as given, before any edit;
/// `remove` drops the first member of a list equal to its value, and `drop_each` drops its key from
/// each member of the object at its path.
pub(crate) fn edited(document: &mut Value, edits: &Value) {
    let given = document.clone();
    for parts in items(edits).iter().map(items) {
        let path = items(&parts[1]).to_vec();
        match string(&parts[0]).to_str().expect("an operation is UTF-8") {
            "copy" => {
                let copied = member(&given, items(&parts[2])).clone();
                apply(document, &edit("set", path, Some(copied)));
            }
            "remove" => {
                let at = items(member(document, &path))
                    .iter()
                    .position(|item| crate::python::equal(item, &parts[2]))
                    .expect("the list holds the removed value");
                let mut at_path = path;
                at_path.push(Value::Integer(Integer::from(at)));
                apply(document, &edit("drop", at_path, None));
            }
            "drop_each" => {
                let keys: Vec<Text> = members(member(document, &path))
                    .iter()
                    .map(|(key, _)| key.clone())
                    .collect();
                for key in keys {
                    let mut at_path = path.clone();
                    at_path.extend([Value::String(key), parts[2].clone()]);
                    apply(document, &edit("drop", at_path, None));
                }
            }
            _ => apply(document, &Value::Array(vec![Value::Array(parts.to_vec())])),
        }
    }
}

/// `records` builds the relogged records of `row`, each of its members `frame`, `statistics` and
/// `policy` editing that record by [`edited`]; its member `log` then edits the log by [`edited`].
pub(crate) fn records(row: &Value) -> (Records, Value) {
    let row = members(row);
    let edit = |name: &str| {
        row.get(name)
            .map(|edits| move |document: &mut Value| edited(document, edits))
    };
    let (frame, statistics, policy) = (edit("frame"), edit("statistics"), edit("policy"));
    let (records, mut log) = build(
        frame.as_ref().map(|edit| edit as &dyn Fn(&mut Value)),
        statistics.as_ref().map(|edit| edit as &dyn Fn(&mut Value)),
        policy.as_ref().map(|edit| edit as &dyn Fn(&mut Value)),
        true,
    );
    if let Some(edits) = row.get("log") {
        edited(&mut log, edits);
    }
    (records, log)
}

pub(crate) fn next_version(document: &mut Value) {
    let version = object(document)
        .get_mut("version")
        .expect("the record holds a version");
    let Value::Integer(current) = version else {
        panic!("a version is an integer, not {version:?}");
    };
    *version = Value::Integer(
        Integer::sum([&*current, &Integer::from(1_u64)]).expect("the next version is in range"),
    );
}

pub(crate) fn at_path<'a>(document: &'a mut Value, path: &[&str]) -> &'a mut Object {
    path.iter().fold(object(document), |parent, key| {
        object(
            parent
                .get_mut(key)
                .unwrap_or_else(|| panic!("the object holds {key}")),
        )
    })
}

pub(crate) fn float(value: f64) -> Value {
    Value::Float(value)
}

pub(crate) fn integer(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

pub(crate) const POPULATION: &str = "verification/measurement/policy.json";
pub(crate) const POPULATION_BYTES: &[u8] = b"the case's population\n";

/// `producer_at` returns an edit that sets the hardware source of `held_capacity` to a producer at
/// `path` that declares `symbol`.
pub(crate) fn producer_at(path: &str, symbol: &str) -> impl Fn(&mut Value) {
    let (path, symbol) = (path.to_owned(), symbol.to_owned());
    move |frame: &mut Value| {
        let mut source = Object::new();
        source.insert("kind", text_value("producer"));
        source.insert("path", text_value(&path));
        source.insert("symbol", text_value(&symbol));
        at_path(frame, &["fields", "held_capacity", "sources"])
            .insert("hardware", Value::Object(source));
    }
}

/// `scored` increments the statistics version, sets `familywise_alpha.status` and `power.status` to
/// `accepted`, `horizon.blocks` to 12, `drift_band` to 0.1 and `comparison_strata` to `strata`. In
/// the policy it increments the version, sets `smallest_effect` to 10.0 for each `FAMILY` member
/// outside `READERS`, `f.percentile` to 0.99, `readiness.fill_band` to 0.1,
/// `readiness.fill_window_s` to 1, `foreground_reservation` to 0.5 and `campaign_authority` to
/// approver `owner`, `budget_usd` 100 and `host_hours` 10, then passes the policy record to the
/// callback if `policy` is `Some`.
pub(crate) fn scored(policy: Option<&dyn Fn(&mut Value)>, strata: &[&str]) -> (Records, Value) {
    let revise_statistics = |statistics: &mut Value| {
        next_version(statistics);
        for name in ["familywise_alpha", "power"] {
            at_path(statistics, &[name]).insert("status", text_value("accepted"));
        }
        at_path(statistics, &["horizon"]).insert("blocks", integer(12));
        let record = object(statistics);
        record.insert("drift_band", float(0.1));
        record.insert(
            "comparison_strata",
            Value::Array(strata.iter().map(|stratum| text_value(stratum)).collect()),
        );
    };
    let revise_policy = |document: &mut Value| {
        next_version(document);
        for name in FAMILY.iter().filter(|name| !READERS.contains(name)) {
            at_path(document, &["outcomes", name]).insert("smallest_effect", float(10.0));
        }
        at_path(document, &["f"]).insert("percentile", float(0.99));
        let readiness = at_path(document, &["readiness"]);
        readiness.insert("fill_band", float(0.1));
        readiness.insert("fill_window_s", integer(1));
        let record = object(document);
        record.insert("foreground_reservation", float(0.5));
        let mut authority = Object::new();
        authority.insert("approver", text_value("owner"));
        authority.insert("budget_usd", integer(100));
        authority.insert("host_hours", integer(10));
        record.insert("campaign_authority", Value::Object(authority));
        if let Some(policy) = policy {
            policy(document);
        }
    };
    build(None, Some(&revise_statistics), Some(&revise_policy), true)
}

/// `Tree` keeps the repository at `root`, below the scratch directory that also holds the replaying
/// stand-ins and their replies.
pub(crate) struct Tree {
    _scratch: Scratch,
    root: PathBuf,
    stand_ins: Replayed,
    replied: Vec<String>,
}

fn made(directory: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
}

pub(crate) fn written(path: &Path, bytes: &[u8]) {
    made(path.parent().expect("a file has a directory"));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `anchors` collects the `path` and `symbol` of each source in `fields`, `stages` and
/// `calibration` that names both, grouped by path in the order the paths first appear.
pub(crate) fn anchors(frame: &Value) -> Vec<(String, Vec<String>)> {
    let mut found: Vec<(String, Vec<String>)> = Vec::new();
    let words = |value: Option<&Value>| match value {
        Some(Value::String(text)) => text.to_str().map(str::to_owned),
        _ => None,
    };
    let sections = ["fields", "stages", "calibration"]
        .into_iter()
        .filter_map(|section| members(frame).get(section));
    for section in sections {
        let Value::Object(terms) = section else {
            continue;
        };
        for (_, term) in terms.iter() {
            let Some(Value::Object(sources)) = members(term).get("sources") else {
                continue;
            };
            for (_, source) in sources.iter() {
                let Value::Object(source) = source else {
                    continue;
                };
                let (Some(path), Some(symbol)) =
                    (words(source.get("path")), words(source.get("symbol")))
                else {
                    continue;
                };
                let at = match found.iter().position(|(known, _)| *known == path) {
                    Some(at) => at,
                    None => {
                        found.push((path, Vec::new()));
                        found.len() - 1
                    }
                };
                if !found[at].1.contains(&symbol) {
                    found[at].1.push(symbol);
                }
            }
        }
    }
    found
}

fn declared_as(symbol: &str) -> &'static str {
    if VARIANT.fullmatch(&Text::from(symbol)) {
        "variant"
    } else {
        "item"
    }
}

impl Tree {
    /// `new` writes, below the directory `tree` of a fresh scratch directory, one file at each
    /// path that an anchor of `frame` or a member of `rows` names, whose text holds the path and the
    /// anchors' symbols, and a `Cargo.toml` beside each Rust file. The replies of the replaying
    /// stand-ins to that text declare each symbol and append the matching `rows`; only Rust replies
    /// label symbols matching `VARIANT` as `variant`. `new` then writes `files` and has Git track
    /// every file of the tree.
    pub(crate) fn new(frame: &Value, rows: &[(&str, &str)], files: &[(&str, &[u8])]) -> Self {
        let mut anchored = anchors(frame);
        for (path, _) in rows {
            if !anchored.iter().any(|(known, _)| known == path) {
                anchored.push(((*path).to_owned(), Vec::new()));
            }
        }
        for path in anchored
            .iter()
            .map(|(path, _)| path.as_str())
            .chain(files.iter().map(|(path, _)| *path))
        {
            assert!(
                !path.is_empty() && plain(Path::new(path)).is_ok(),
                "{path:?} names a file below the tree"
            );
        }
        let scratch = Scratch::new("frame");
        let root = scratch.0.join("tree");
        made(&root);
        let stand_ins = replayed(&scratch.0);
        let mut manifests = BTreeSet::new();
        let mut replied = Vec::new();
        for (path, symbols) in anchored {
            let mut content = format!("{path}\n");
            for symbol in &symbols {
                content.push_str(symbol);
                content.push('\n');
            }
            let digest = hexdigest(content.as_bytes());
            replied.push(digest.clone());
            let extra = rows
                .iter()
                .filter(|(at, _)| *at == path)
                .map(|(_, row)| *row);
            if path.ends_with(".py") {
                let mut reply = String::from("declared\n");
                for row in symbols.iter().map(String::as_str).chain(extra) {
                    reply.push_str(row);
                    reply.push('\n');
                }
                written(&scratch.0.join("python").join(&digest), reply.as_bytes());
            } else {
                let mut reply = String::new();
                for symbol in &symbols {
                    reply.push_str(&format!("production\t{}\t{symbol}\n", declared_as(symbol)));
                }
                for row in extra {
                    reply.push_str(row);
                    reply.push('\n');
                }
                written(&scratch.0.join("rust").join(&digest), reply.as_bytes());
                let directory = Path::new(&path)
                    .parent()
                    .expect("an anchor's path has a directory");
                if manifests.insert(directory.to_path_buf()) {
                    written(
                        &root.join(directory).join("Cargo.toml"),
                        b"[package]\nname = \"tree\"\n",
                    );
                }
            }
            written(&root.join(&path), content.as_bytes());
        }
        for (path, bytes) in files {
            written(&root.join(path), bytes);
        }
        tracked_tree(&root);
        Self {
            _scratch: scratch,
            root,
            stand_ins,
            replied,
        }
    }

    pub(crate) fn unread(&self) -> Vec<String> {
        let mut listed = String::new();
        for log in [&self.stand_ins.rust_log, &self.stand_ins.python_log] {
            match std::fs::read_to_string(log) {
                Ok(text) => listed.push_str(&text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("{}: {error}", log.display()),
            }
        }
        self.replied
            .iter()
            .filter(|digest| !listed.lines().any(|line| line == digest.as_str()))
            .cloned()
            .collect()
    }

    pub(crate) fn committed(rows: &[(&str, &str)], files: &[(&str, &[u8])]) -> Self {
        Self::new(committed().0.get(RecordKind::Frame).document(), rows, files)
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// `sources` configures `Sources` to use the Cargo and Python stand-ins, with the root as the
    /// build directory. It removes `PYTHONEXECUTABLE` and `__PYVENV_LAUNCHER__` from the
    /// environment.
    pub(crate) fn sources(&self) -> Sources {
        let mut environ = environ();
        for name in ["PYTHONEXECUTABLE", "__PYVENV_LAUNCHER__"] {
            remove(&mut environ, name);
        }
        Sources::new(self.root.clone(), self.root.clone(), environ)
            .with_cargo(self.stand_ins.cargo.clone().into_os_string())
            .with_python(self.stand_ins.python.clone().into_os_string())
    }
}

/// `expected` writes the row's recorded refusal with `{qualification}` as [`canonical`] of
/// `qualification`. A sentence that contains `{found}` takes the row's `found` there and the
/// [`FIXED`] digest of the one record the row edits at `{fixed}`.
pub(crate) fn expected(row: &Value, qualification: &Value) -> String {
    let members = members(row);
    let recorded = string(members.get("refusal").expect("a row records its refusal")).to_string();
    let mut sentence = recorded.replace("{qualification}", &canonical(qualification));
    if sentence.contains("{found}") {
        let kinds: Vec<RecordKind> = RecordKind::ALL
            .into_iter()
            .filter(|kind| members.get(kind.name()).is_some())
            .collect();
        let [kind] = kinds[..] else {
            panic!("{}: a row with a found digest edits one record", name(row));
        };
        let found = string(members.get("found").expect("the row records its digest")).to_string();
        sentence = sentence
            .replace("{found}", &found)
            .replace("{fixed}", FIXED[kind as usize].1);
    }
    sentence
}

/// `searched` asserts that the row's `search` pieces stand in `sentence` in their order, the last
/// one ending the sentence when the row's `end` is `true`.
pub(crate) fn searched(row: &Value, sentence: &str) {
    let members = members(row);
    let mut at = 0;
    for piece in items(members.get("search").expect("a row holds its search")) {
        let piece = string(piece).to_string();
        let found = sentence[at..]
            .find(&piece)
            .unwrap_or_else(|| panic!("{}: {piece:?} stands in {sentence:?}", name(row)));
        at += found + piece.len();
    }
    if matches!(members.get("end"), Some(Value::Bool(true))) {
        assert_eq!(
            at,
            sentence.len(),
            "{}: the search ends {sentence:?}",
            name(row)
        );
    }
}

pub(crate) fn refused<T: std::fmt::Debug>(found: Result<T, Refusal>, name: &str) -> String {
    match found {
        Err(refusal) if refusal.kind() == Kind::Refused => refusal.sentence().to_string(),
        other => panic!("{name}: refused, not {other:?}"),
    }
}
