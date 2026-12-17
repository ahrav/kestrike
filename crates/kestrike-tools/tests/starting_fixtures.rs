use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::tools::starting_fixtures::{RECIPE_SEED, RECIPES, SEEDS, STEPS};

const STATE: &str = "startingCase::starting::st";

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn committed() -> Vec<(String, Object)> {
    let directory = top().join("crates/kestrike/src/host/starting_replay_fixtures");
    let mut traces: Vec<(String, Object)> = fs::read_dir(&directory)
        .expect("the fixture directory lists")
        .map(|entry| {
            let path = entry.expect("the fixture directory lists").path();
            let file = path.file_name().unwrap().to_str().unwrap().to_owned();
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
