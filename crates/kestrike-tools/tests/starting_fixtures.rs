use std::fs::{self, OpenOptions};
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::tools::starting_fixtures::{RECIPE_SEED, RECIPES, SEEDS, STEPS};

use crate::pre_push_checks::push::fresh;
use crate::scratch_support::scratch_root;

const STATE: &str = "startingCase::starting::st";
const COMMITTED: &str = "crates/kestrike/src/host/starting_replay_fixtures";

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn committed() -> Vec<(String, Object)> {
    read(&top().join(COMMITTED))
}

fn declared() -> Vec<String> {
    let names = RECIPES.iter().map(|row| row.0);
    let names = names.chain(SEEDS.iter().map(|row| row.0));
    let mut declared: Vec<String> = names.map(|name| format!("{name}.itf.json")).collect();
    declared.sort();
    declared
}

fn read(directory: &Path) -> Vec<(String, Object)> {
    let declared = declared();
    let mut found: Vec<String> = fs::read_dir(directory)
        .expect("the fixture directory lists")
        .map(|entry| {
            let file = entry.expect("the fixture directory lists").file_name();
            file.into_string().expect("a fixture is named in UTF-8")
        })
        .collect();
    found.sort();
    assert_eq!(
        found, declared,
        "the fixture names differ from the declared names"
    );
    let mut traces: Vec<(String, Object)> = declared
        .iter()
        .map(|file| {
            let path = directory.join(file);
            let kind = fs::symlink_metadata(&path).expect("a fixture's type reads");
            assert!(kind.is_file(), "{file} is a regular file");
            let name = file
                .strip_suffix(".itf.json")
                .expect("a fixture ends in .itf.json");
            let text = fs::read_to_string(&path).expect("a committed trace reads");
            let Ok(Value::Object(trace)) = json::parse(&text) else {
                panic!("{file} holds no JSON object");
            };
            (name.to_owned(), trace)
        })
        .collect();
    traces.sort_by(|left, right| left.0.cmp(&right.0));
    traces
}

fn member<'a>(object: &'a Object, key: &str) -> &'a Object {
    match object.get(key) {
        Some(Value::Object(member)) => member,
        _ => panic!("{key} is a JSON object"),
    }
}

fn events(trace: &Object) -> Vec<(String, String)> {
    let Some(Value::Array(states)) = trace.get("states") else {
        panic!("a trace holds its states");
    };
    let text = |event: &Object, key: &str| match event.get(key) {
        Some(Value::String(text)) => text.to_string(),
        _ => panic!("an event holds {key}"),
    };
    states
        .iter()
        .map(|state| {
            let Value::Object(state) = state else {
                panic!("a state is a JSON object");
            };
            let event = member(member(state, STATE), "ev");
            (text(event, "act"), text(event, "res"))
        })
        .collect()
}

#[test]
fn the_committed_traces_are_the_writer_s_own_under_the_model_s_digest() {
    let model = fs::read(top().join("quint/starting.qnt")).expect("the model reads");
    let digest = kestrike_tools::python::hexdigest(&model);
    let directed = RECIPES
        .iter()
        .map(|&(name, recipe)| (name, recipe.to_vec(), format!("{RECIPE_SEED:#x}")));
    let seeded = SEEDS
        .iter()
        .map(|&(name, seed)| (name, Vec::new(), format!("{seed:#x}")));
    let mut declared: Vec<_> = directed.chain(seeded).collect();
    declared.sort_by(|left, right| left.0.cmp(right.0));
    let traces = committed();
    assert_eq!(traces.len(), RECIPES.len() + SEEDS.len());
    let names: Vec<&str> = traces.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, declared.iter().map(|row| row.0).collect::<Vec<_>>());
    for ((name, trace), (_, recipe, seed)) in traces.iter().zip(&declared) {
        let record = member(member(trace, "#meta"), "starting");
        let steps = if recipe.is_empty() {
            STEPS
        } else {
            recipe.len()
        };
        let wanted = format!(
            r#"{{"recipe":{},"seed":"{seed}","steps":{steps},"model_sha256":"{digest}"}}"#,
            json::text(&Value::Array(
                recipe
                    .iter()
                    .map(|&action| Value::String(action.into()))
                    .collect()
            ))
        );
        assert_eq!(json::text(&Value::Object(record.clone())), wanted, "{name}");
        assert_eq!(events(trace).len(), steps + 1, "{name}");
    }
}

#[test]
fn each_seeded_trace_starts_an_incarnation_ahead_of_its_first_stop_request() {
    let traces = committed();
    for (name, _) in SEEDS {
        let (_, trace) = traces
            .iter()
            .find(|(trace, _)| trace == name)
            .expect("the seeded trace is committed");
        let events = events(trace);
        let start = events
            .iter()
            .position(|(act, res)| act == "tick" && res == "Start");
        let stop = events.iter().position(|(act, _)| act == "stop");
        assert!(
            start.is_some_and(|start| stop.is_none_or(|stop| start < stop)),
            "{name}: {events:?}"
        );
    }
}

fn refusal(directory: &Path) -> String {
    let caught = std::panic::catch_unwind(|| read(directory));
    let caught = caught.expect_err("the reader refuses the directory");
    match caught.downcast::<String>() {
        Ok(message) => *message,
        Err(other) => (*other.downcast::<&str>().expect("a panic message")).to_owned(),
    }
}

/// Creates the empty file `path` anew.
///
/// # Errors
///
/// `leaf` fails where an entry stands at `path` already, a link among them: it writes through no entry
/// that stands, so it follows no link and empties no file.
fn leaf(path: &Path) -> io::Result<()> {
    let created = OpenOptions::new().write(true).create_new(true).open(path);
    created.map(drop)
}

/// A new directory of the crate's scratch root with an empty file, each a [`leaf`], for each of `files` but
/// `linked`.
fn scratch(files: &[String], linked: Option<&str>) -> PathBuf {
    let scratch = fresh(scratch_root(), "starting-fixtures-");
    for file in files.iter().filter(|file| Some(file.as_str()) != linked) {
        leaf(&scratch.join(file)).expect("a scratch entry is created");
    }
    scratch
}

/// Parsing an empty fixture would fail; opening the dangling stray link would also fail. The
/// name-mismatch panic distinguishes name validation from both failures. Following the declared link
/// would read its committed trace, and the reader would then fail on the next entry, an empty fixture.
#[cfg(unix)]
#[test]
fn an_undeclared_entry_and_a_declared_link_are_refused_ahead_of_every_open() {
    let declared = declared();
    let scratch = |linked: Option<&str>| scratch(&declared, linked);
    let extra = scratch(None);
    symlink("absent", extra.join("stray.itf.json")).expect("the stray link is made");
    let names = refusal(&extra);
    fs::remove_dir_all(&extra).expect("the scratch directory is removed");
    let first = declared[0].as_str();
    let link = scratch(Some(first));
    let target = top().join(COMMITTED).join(first);
    symlink(target, link.join(first)).expect("the declared link is made");
    let kind = refusal(&link);
    fs::remove_dir_all(&link).expect("the scratch directory is removed");
    assert!(
        names.contains("the fixture names differ from the declared names"),
        "{names}"
    );
    assert!(names.contains("stray.itf.json"), "{names}");
    assert_eq!(kind, format!("{first} is a regular file"));
}

/// A scratch directory is an entry of the crate's scratch root, and [`leaf`] makes no file through an entry
/// that stands: a file at the leaf's path keeps its bytes, and a dangling link there gains no target.
#[test]
fn a_scratch_leaf_is_created_anew_in_a_directory_of_the_crate_s_scratch_root() {
    let scratch = scratch(&[], None);
    assert_eq!(scratch.parent(), Some(scratch_root()));
    let (held, link) = (scratch.join("held"), scratch.join("link"));
    let target = scratch.join("target");
    fs::write(&held, "held").expect("the held file is written");
    symlink(&target, &link).expect("the dangling link is made");
    for path in [&held, &link] {
        let refused = leaf(path).expect_err("an entry that stands is not created again");
        let kind = refused.kind();
        assert_eq!(kind, io::ErrorKind::AlreadyExists, "{}", path.display());
    }
    let kept = fs::read_to_string(&held).expect("the held file reads");
    assert_eq!(kept, "held");
    let absent = fs::symlink_metadata(&target).expect_err("the link's target is not made");
    assert_eq!(absent.kind(), io::ErrorKind::NotFound);
    for made in [&held, &link] {
        fs::remove_file(made).expect("an entry the case made is removed");
    }
    fs::remove_dir(&scratch).expect("the scratch directory is removed");
}
