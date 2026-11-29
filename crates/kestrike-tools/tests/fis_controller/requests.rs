//! The template's document and the words of the creation and the start for a fixed tag and token,
//! against `requests.jsonl`: one line per profile, each the document and the two requests' words as
//! `scripts/fis-controller.py` composes them under the checked-in profiles with a duration of 1 s and
//! the base contract.

use std::ffi::OsString;
use std::fs;
use std::time::Duration;

use kestrike_tools::json::{Text, Value};

use crate::fis_support::calls::Reply;
use crate::fis_support::episode::{CREATED, STARTED, Scene};
use crate::fis_support::{tree, value};

const TAG: &str = "template-0123456789abcdef0123456789abcdef";
const TOKEN: &str = "start-fedcba9876543210fedcba9876543210";

fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.to_str().expect("UTF-8").to_owned(),
                other => panic!("a word is a string, not {other:?}"),
            })
            .collect(),
        other => panic!("the words are an array, not {other:?}"),
    }
}

fn reply(words: &[String], answer: &str) -> Reply {
    Reply {
        request: words.iter().map(OsString::from).collect(),
        value: Some(value(answer)),
        takes: Duration::ZERO,
        teardown: Duration::ZERO,
    }
}

/// For a fixed tag and token, the creation carries the script's document and the creation and the
/// start carry the script's words, byte for byte.
#[test]
fn the_template_document_and_the_requests_for_a_fixed_tag_and_token_are_the_scripts() {
    let path = tree().join("crates/kestrike-tools/tests/fis_controller/requests.jsonl");
    let lines = fs::read_to_string(&path).expect("the requests read");
    assert_eq!(lines.lines().count(), 3, "one line per profile");
    for line in lines.lines() {
        let Value::Object(row) = value(line) else {
            panic!("a row is an object");
        };
        let field = |key: &str| {
            row.get(key)
                .unwrap_or_else(|| panic!("the row holds {key}"))
        };
        let Value::String(profile) = field("profile") else {
            panic!("the row names its profile");
        };
        let profile = profile.to_str().expect("UTF-8").to_owned();
        let (created, started) = (strings(field("create")), strings(field("start")));
        let Value::String(document) = field("document") else {
            panic!("the row holds the document");
        };
        let mut scene = Scene::new("requests", &profile);
        scene.replies(vec![reply(&created, CREATED), reply(&started, STARTED)]);
        let (template, experiment) = scene.with_episode(|episode, plane, record| {
            let template = episode
                .create(plane, record, &Text::from(TAG))
                .expect("the creation runs");
            let experiment = episode
                .start_experiment(plane, record, &Text::from("EXT1"), &Text::from(TOKEN))
                .expect("the start runs");
            (template, experiment)
        });
        assert_eq!(template, Some(Text::from("EXT1")), "{profile}");
        assert_eq!(experiment, Some(Text::from("EXP1")), "{profile}");
        let sent: Vec<Vec<String>> = scene
            .plane
            .calls
            .log
            .iter()
            .map(|call| {
                call.words
                    .iter()
                    .map(|word| word.to_string_lossy().into_owned())
                    .collect()
            })
            .collect();
        assert_eq!(sent, [created.clone(), started], "{profile}");
        assert_eq!(created[3], document.to_str().expect("UTF-8"), "{profile}");
    }
}
