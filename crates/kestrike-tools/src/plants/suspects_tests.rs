//! For class `panic` and a key starting with `panic: `, `test_source_panic` recognizes `tests` and
//! `*_tests` directories anywhere in the path, checkout ancestors included, and the file names `tests.rs`
//! and `*_tests.rs`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use super::{CATCH_CLASSES, REPLAY_DIFFERS, test_source_panic};
use crate::json::{self, Value};
use crate::rust_tokens::{Kind, LiteralKind};
use crate::text::Text;

const ROWS: &[(&str, &str, bool)] = &[
    (
        "panic",
        "panic: crates/kestrike-tools/tests/plant_runner/fixture.rs:10:5",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike-tools/src/plant_runner/fixture.rs:10:5",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/takeover_history_tests/fleet/cycles.rs:1631:9",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/takeover_history/fleet/cycles.rs:1631:9",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/sim/tests.rs:12:3",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/sim/unwind.rs:12:3",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_tests.rs:130:39",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put.rs:130:39",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/storage/owner_fixture.rs:482:10",
        false,
    ),
    (
        "panic",
        "panic: /home/tests/checkout/crates/kestrike/src/net/put.rs:130:39",
        true,
    ),
    (
        "panic",
        "panic: /srv/a_tests/checkout/crates/kestrike/src/net/put.rs:130:39",
        true,
    ),
    ("panic", "panic: crates/kestrike/src/contests.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/contests/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/testsuite/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests_of/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_tests.rs.bak:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests.rs.bak:1:1",
        false,
    ),
    ("panic", "panic: tests/put.rs:1:1", true),
    ("panic", "panic: a_tests/put.rs:1:1", true),
    ("panic", "panic: tests.rs:1:1", true),
    ("panic", "panic: put_tests.rs:1:1", true),
    (
        "panic",
        "panic: crates/kestrike/src/put_tests_data/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests.rs/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/put_tests.rs/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_test.rs:1:1",
        false,
    ),
    ("panic", "panic: crates/kestrike/src/test.rs:1:1", false),
    ("panic", "panic: crates/kestrike/test/put.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/put_test/put.rs:1:1",
        false,
    ),
    ("panic", "panic: crates/kestrike/Tests/put.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/Put_Tests/put.rs:1:1",
        false,
    ),
    ("panic", "panic: crates/kestrike/src/Tests.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_Tests.rs:1:1",
        false,
    ),
    (
        "panic",
        "crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    ("panic", "tests/put.rs:1:1", false),
    ("panic", "panic: /build:ci/tests/check.rs:17:4", false),
    ("panic", "panic: an unknown location", false),
    ("panic", "panic: h", false),
    ("panic", "panic: ", false),
    ("panic", "panic: crates/kestrike/src/net/", false),
    ("panic", "panic: crates/kestrike-tools/", false),
    ("panic", "panic: crates/kestrike-tools/te", false),
    ("panic", "panic: crates/kestrike-tools/tests", false),
    ("panic", "panic: crates/kestrike-tools/tests/", true),
    ("panic", "panic: crates/kestrike/src/net/put_tests.rs", true),
    ("panic", "panic: crates/kestrike/src/net/put_te", false),
    ("panic", "panic: crates/kestrike/src/net/put_tests", false),
    ("panic", "panic: crates/kestrike/src/net/put_tests.r", false),
    ("panic", "panic: crates/kestrike/src/tests.r", false),
    ("panic", "other", false),
    (
        "panic",
        "violation: crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    (
        "violation",
        "panic: crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    (
        "violation",
        "violation: crates/kestrike-tools/tests/plants.rs",
        false,
    ),
    ("violation", "violation: reads stale bytes", false),
];

#[test]
fn each_key_reads_its_source() {
    for &(class, key, test_source) in ROWS {
        assert_eq!(
            test_source_panic(class.as_bytes(), key.as_bytes()),
            test_source,
            "{class} {key}"
        );
    }
}

fn caught_in_a_test_source(score: &str) -> Vec<Text> {
    let Ok(Value::Object(score)) = json::parse_unique(score) else {
        panic!("the score is one JSON object");
    };
    let Some(Value::Array(plants)) = score.get("plants") else {
        panic!("the score lists its plants");
    };
    let mut ids = Vec::new();
    for plant in plants {
        let Value::Object(plant) = plant else {
            panic!("each entry is an object");
        };
        if !matches!(plant.get("result"), Some(Value::String(result)) if *result == "caught") {
            continue;
        }
        let Some(Value::Object(suspect)) = plant.get("suspect") else {
            panic!("a caught entry holds its suspect");
        };
        let (Some(Value::String(id)), Some(Value::String(key))) =
            (plant.get("id"), suspect.get("key"))
        else {
            panic!("a caught entry holds its id and its suspect's key");
        };
        let class_ahead_of_colon = key
            .as_bytes()
            .split(|byte| *byte == b':')
            .next()
            .unwrap_or_default();
        if test_source_panic(class_ahead_of_colon, key.as_bytes()) {
            ids.push(id.clone());
        }
    }
    ids
}

#[test]
fn no_stored_catch_is_a_panic_in_a_test_source() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/plants/score.json");
    let stored = fs::read_to_string(&path).expect("the stored score reads");
    assert_eq!(caught_in_a_test_source(&stored), Vec::<Text>::new());
    let caught = |id: &str, key: &str| {
        format!(r#"{{"id": "{id}", "result": "caught", "suspect": {{"key": "{key}"}}}}"#)
    };
    let planted = format!(
        r#"{{"plants": [{}, {}, {}, {{"id": "missed", "result": "missed"}}]}}"#,
        caught(
            "fixture",
            "panic: crates/kestrike/src/net/put_tests.rs:130:39"
        ),
        caught("production", "panic: crates/kestrike/src/net/put.rs:130:39"),
        caught(
            "violation",
            "violation: crates/kestrike/src/net/put_tests.rs:130:39"
        ),
    );
    assert_eq!(caught_in_a_test_source(&planted), [Text::from("fixture")]);
}

#[test]
fn each_class_word_stands_as_the_literal_by_which_the_supervisor_makes_its_class() {
    const SEEDS: &str = "crates/campaign-supervisor/src/campaign/seeds.rs";
    const ROW: &str = "the row of crates/kestrike-tools/src/plants/suspects.rs under \"Rules held \
                       twice\" in docs/agents/tools.md names both files";
    const ARMS: [&str; 2] = ["Some(Run::Panicked(_))", "Outcome::Violation"];
    const REPLAY_SITES: usize = 2;
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = fs::read_to_string(top.join(SEEDS))
        .unwrap_or_else(|error| panic!("{SEEDS} does not read: {error}; {ROW}"));
    let tokens = crate::rust_tokens::read(&text)
        .unwrap_or_else(|refusal| panic!("{SEEDS} does not lex at line {}; {ROW}", refusal.line()));
    let entries = tokens.entries();
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (at, entry) in entries.iter().enumerate() {
        children.entry(entry.group()).or_default().push(at);
    }
    let text_at = |at: usize| -> String {
        let piece = &text[entries[at].range()];
        piece.split_whitespace().collect()
    };
    let literal = |at: usize| match entries[at].kind() {
        Kind::Literal {
            kind: LiteralKind::Str | LiteralKind::RawStr,
            content: Some(content),
        } => Some(&text[content.clone()]),
        _ => None,
    };
    let inside = |at: usize| children.get(&Some(at)).map_or(&[][..], Vec::as_slice);
    let (mut suspects, mut replays) = (Vec::new(), Vec::new());
    for siblings in children.values() {
        let words: Vec<String> = siblings.iter().map(|&at| text_at(at)).collect();
        for (place, &at) in siblings.iter().enumerate() {
            let made =
                words[place..].starts_with(&["Ending".into(), "::".into(), "Suspect".into()]);
            if let Some(&call) = siblings.get(place + 3).filter(|_| made) {
                let argument = inside(call);
                let class = argument.first().and_then(|&first| literal(first));
                let into = argument.len() == 4
                    && [text_at(argument[1]), text_at(argument[2])] == [".", "into"];
                let mut back = place;
                if back > 0 && words[back - 1] == "return" {
                    back -= 1;
                }
                if let Some(class) = class.filter(|_| into && back > 0 && words[back - 1] == "=>") {
                    let start = words[..back - 1]
                        .iter()
                        .rposition(|word| word == ",")
                        .map_or(0, |comma| comma + 1);
                    suspects.push((entries[at].line(), words[start..back - 1].concat(), class));
                }
            }
            let outer = (words[place] == "Some")
                .then(|| siblings.get(place + 1))
                .flatten();
            let Some(&tuple) = outer.and_then(|&outer| inside(outer).first()) else {
                continue;
            };
            let mut parts = inside(tuple);
            if parts.last().is_some_and(|&last| text_at(last) == ",") {
                parts = &parts[..parts.len() - 1];
            }
            let tail: Vec<String> = parts.iter().rev().take(3).map(|&at| text_at(at)).collect();
            if parts.len() >= 4 && tail[1] == "Some" && tail[2] == "," && tail[0].starts_with('(') {
                let head = &parts[..parts.len() - 3];
                let class = match head {
                    [only] => literal(*only),
                    _ => None,
                };
                replays.push((entries[at].line(), class));
            }
        }
    }
    let alone = |word: &str, form: &str| {
        format!(
            "{word:?} stands in crates/kestrike-tools/src/plants/suspects.rs and {SEEDS} makes no \
             class {form}; {ROW}"
        )
    };
    let mut made = Vec::new();
    for arm in ARMS {
        let sites: Vec<_> = suspects.iter().filter(|(_, at, _)| at == arm).collect();
        assert_eq!(
            sites.len(),
            1,
            "{SEEDS} makes a suspect class as Ending::Suspect(\"..\".into()) at the arm {arm} \
             {} times where crates/kestrike-tools/src/plants/suspects.rs reads it once: {sites:?}; \
             {ROW}",
            sites.len()
        );
        made.push(sites[0].2);
    }
    for class in CATCH_CLASSES {
        let form = format!("as Ending::Suspect({class:?}.into()) at the arm {ARMS:?}");
        assert!(made.contains(&class), "{}", alone(class, &form));
    }
    for (class, arm) in made.iter().zip(ARMS) {
        assert!(
            CATCH_CLASSES.contains(class),
            "{SEEDS} makes the class {class:?} at the arm {arm} and \
             crates/kestrike-tools/src/plants/suspects.rs holds no such word in CATCH_CLASSES; {ROW}"
        );
    }
    let form = format!("as Some(({REPLAY_DIFFERS:?}, Some(..)))");
    assert_eq!(
        replays.len(),
        REPLAY_SITES,
        "{SEEDS} holds {} tuples Some((.., Some(..))) where the case reads {REPLAY_SITES}: \
         {replays:?}; {}",
        replays.len(),
        alone(REPLAY_DIFFERS, &form)
    );
    for (line, class) in replays {
        let class = class.unwrap_or_else(|| {
            panic!(
                "line {line} of {SEEDS} heads a tuple Some((.., Some(..))) with no string literal \
                 where crates/kestrike-tools/src/plants/suspects.rs reads {REPLAY_DIFFERS:?}; {ROW}"
            )
        });
        assert_eq!(
            class, REPLAY_DIFFERS,
            "line {line} of {SEEDS} makes the class {class:?} as Some(({class:?}, Some(..))) where \
             crates/kestrike-tools/src/plants/suspects.rs reads {REPLAY_DIFFERS:?}; {ROW}"
        );
    }
}
