//! The template's document and the words of the creation and the start, against `requests.jsonl`:
//! one line per profile, each the document and the two requests' words that
//! `scripts/fis-controller.py` composes for the tag [`TAG`] and the token [`TOKEN`] under the
//! checked-in profiles with a duration of 1 s and the base contract. A run draws its tag and its
//! token at random, so the case writes the fixture's tag and token in place of the run's own, which
//! the section names, and compares every byte.

use std::fs;

use kestrike_tools::json::Value;

use crate::fis_support::episode::{CREATED, STARTED, Scene, T0, create, describes, start, volume};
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

/// With the run's tag and token written as the fixture's, the creation carries the script's document
/// and the creation and the start carry the script's words, byte for byte, for each profile.
#[test]
fn the_template_document_and_the_requests_for_a_fixed_tag_and_token_are_the_scripts() {
    let path = tree().join("crates/kestrike-tools/tests/fis_controller/requests.jsonl");
    let lines = fs::read_to_string(&path).expect("the requests read");
    assert_eq!(lines.lines().count(), 3, "one line per profile");
    let mut awaited = vec!["fis-read-latency", "fis-write-latency", "fis-family-stop"];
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
        let at = awaited
            .iter()
            .position(|name| *name == profile)
            .unwrap_or_else(|| panic!("{profile} is a profile of the comparison, named once"));
        awaited.remove(at);
        let (created, started) = (strings(field("create")), strings(field("start")));
        let Value::String(document) = field("document") else {
            panic!("the row holds the document");
        };
        let mut scene = Scene::new("requests", &profile);
        let eligible = volume(&[]);
        scene.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(Some(CREATED), 0.0),
            describes(&eligible),
            start(Some(STARTED), 0.0),
        ]);
        scene.ready_at(T0 + 0.01, 1);
        let ran = scene.run();
        assert_eq!(ran.stopped, None, "{profile}");
        let (tag, token) = (ran.text("template_token"), ran.text("start_token"));
        assert_ne!(tag, TAG);
        assert_ne!(token, TOKEN);
        let fixed = |verb: &str| -> Vec<String> {
            let call = scene
                .plane
                .calls
                .log
                .iter()
                .find(|call| call.words[1] == verb)
                .unwrap_or_else(|| panic!("{profile} sends {verb}"));
            call.words
                .iter()
                .map(|word| {
                    word.to_string_lossy()
                        .replace(&tag, TAG)
                        .replace(&token, TOKEN)
                })
                .collect()
        };
        let sent = fixed("create-experiment-template");
        assert_eq!(sent, created, "{profile}");
        assert_eq!(sent[3], document.to_str().expect("UTF-8"), "{profile}");
        assert_eq!(fixed("start-experiment"), started, "{profile}");
    }
    assert!(awaited.is_empty(), "no row for {awaited:?}");
}
