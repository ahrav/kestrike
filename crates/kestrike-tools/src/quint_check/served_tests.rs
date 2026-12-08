use std::path::{Path, PathBuf};
use std::time::Duration;

use super::served::Served;
use crate::environ::Environ;
use crate::genmc::refusal::Error;
use crate::json::{self, Integer, Value};
use crate::text::Text;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn environ() -> Environ {
    vec![("PATH".into(), "/usr/bin:/bin".into())]
}

fn served() -> Served {
    Served::start(&top(), &environ()).expect("the runner's child starts")
}

fn line(value: &Value) -> String {
    json::line(value)
}

#[test]
fn the_runners_constants_stand_under_their_five_names() {
    let constants = served().constants().expect("the constants");
    let Value::Object(constants) = constants else {
        panic!("{constants:?} is no object");
    };
    let names: Vec<String> = constants.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(
        names,
        [
            "CONSTANTS",
            "REPLAY_TRACES",
            "REPLAY_ACTIONS",
            "SAMPLES",
            "WITNESSES"
        ]
    );
    assert_eq!(line(constants.get("REPLAY_TRACES").unwrap()), "60");
    assert_eq!(line(constants.get("SAMPLES").unwrap()), "\"400\"");
    assert!(matches!(constants.get("CONSTANTS"), Some(Value::Object(_))));
    for (key, count) in [("REPLAY_ACTIONS", 12), ("WITNESSES", 29)] {
        match constants.get(key) {
            Some(Value::Array(items)) => assert_eq!(items.len(), count, "{key}"),
            other => panic!("{key}: {other:?}"),
        }
    }
}

#[test]
fn a_tlc_case_takes_its_port_and_directory_and_a_typecheck_neither() {
    let mut served = served();
    let quint = Text::from("/q/quint");
    let command = served
        .command("safety", &quint, &Text::from("/out/safety"), Some(7001))
        .expect("the command of safety");
    assert_eq!(
        line(&command),
        "[\"/q/quint\", \"verify\", \"case.qnt\", \"--main\", \"q1case\", \"--backend\", \"tlc\", \
         \"--server-endpoint\", \"127.0.0.1:7001\", \"--tlc-config\", \"/out/safety/tlc.json\", \
         \"--invariant\", \"safety\"]"
    );
    let command = served
        .command("typecheck", &quint, &Text::from("/out/typecheck"), None)
        .expect("the command of typecheck");
    assert_eq!(
        line(&command),
        "[\"/q/quint\", \"typecheck\", \"session.qnt\"]"
    );
}

#[test]
fn a_case_gives_its_constants_and_whether_it_replays_committed_traces() {
    let mut served = served();
    let safety = served.case("safety").expect("the case safety");
    assert_eq!(
        line(&safety),
        "{\"constants\": {\"CLIENTS\": \"Set(\\\"c1\\\", \\\"c2\\\")\", \"BOOTS\": \"2\", \
         \"REKEYS\": \"1\", \"FAULTS\": \"3\", \"CAP_TO_OWNER\": \"2\", \"CAP_TO_CLIENT\": \"1\", \
         \"COPIES\": \"2\", \"REPEATS\": \"2\"}, \"replays\": false}"
    );
    let replay = served
        .case("detect-replay")
        .expect("the case detect-replay");
    let Value::Object(replay) = replay else {
        panic!("{replay:?} is no object");
    };
    assert_eq!(replay.get("replays"), Some(&Value::Bool(true)));
    let connect = served
        .case("connect-replay")
        .expect("the case connect-replay");
    let Value::Object(connect) = connect else {
        panic!("{connect:?} is no object");
    };
    assert_eq!(connect.get("replays"), Some(&Value::Bool(false)));
}

#[test]
fn the_runners_refusal_of_a_log_keeps_its_class_and_sentence() {
    let mut served = served();
    let refused = served.judge("safety", "no outcome\n", &Integer::from(0u64));
    match refused {
        Err(Error::Runtime(sentence)) => assert_eq!(
            sentence,
            "safety: expected a completed check without violation (exit 0)"
        ),
        other => panic!("{other:?}"),
    }
    let passed = served
        .judge("typecheck", "", &Integer::from(0u64))
        .expect("a typecheck with an empty log passes");
    assert_eq!(line(&passed), "{}");
    assert!(matches!(served.case("absent"), Err(Error::Key(key)) if key == "'absent'"));
    assert!(
        served.case("safety").is_ok(),
        "an error leaves the child serving"
    );
}

#[test]
fn an_answer_past_the_limit_stops_the_child_for_every_later_request() {
    assert!(served().case("safety").is_ok());
    let mut late = Served::start_within(&top(), &environ(), Duration::from_nanos(1))
        .expect("the child starts");
    for _ in 0..2 {
        match late.case("safety") {
            Err(Error::Refusal(refusal)) => {
                assert_eq!(refusal.code().exit(), 2);
                assert!(refusal.reason().contains("the runner's child"));
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_top_without_the_script_answers_each_request_with_the_loaders_error() {
    let mut served =
        Served::start(Path::new("/nonexistent-top"), &environ()).expect("the child starts");
    for _ in 0..2 {
        let Err(Error::Refusal(refusal)) = served.constants() else {
            panic!("the load is refused");
        };
        assert_eq!(
            refusal.reason(),
            "/nonexistent-top/quint/check.py fails to load: FileNotFoundError(2, 'No such file or directory')"
        );
    }
}

#[test]
fn a_case_gives_its_checked_texts_by_file_name_in_the_runners_order() {
    let inputs = served().inputs("safety").expect("the inputs of safety");
    let Value::Array(pairs) = inputs else {
        panic!("{inputs:?} is no array");
    };
    let names: Vec<String> = pairs
        .iter()
        .map(|pair| match pair {
            Value::Array(pair) if pair.len() == 2 => line(&pair[0]),
            other => panic!("{other:?} is no pair"),
        })
        .collect();
    assert_eq!(names, ["\"session.qnt\"", "\"case.qnt\""]);
    let model = std::fs::read_to_string(top().join("quint/session.qnt")).expect("the model reads");
    match &pairs[0] {
        Value::Array(pair) => assert_eq!(pair[1], Value::String(Text::from(model))),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_models_checked_properties_come_with_the_digest_of_the_text_read() {
    let mut served = served();
    for (model, names) in [
        (
            "session.qnt",
            "[\"activationBinds\", \"agreement\", \"bounded\", \"dataNamesActive\", \
             \"distinctEpochs\", \"progress\", \"safety\", \"staleChangesNothing\"]",
        ),
        (
            "joins.qnt",
            "[\"AcksAgree\", \"ExclusionCovered\", \"FloorBelowReachable\", \
             \"InvalidationNotReinstated\", \"ReachableHistoryIntact\", \"safety\"]",
        ),
    ] {
        let answer = served.properties(model).expect("the properties");
        let Value::Object(answer) = answer else {
            panic!("{answer:?} is no object");
        };
        assert_eq!(
            line(answer.get("properties").expect("properties")),
            names,
            "{model}"
        );
        let bytes = std::fs::read(top().join("quint").join(model)).expect("the model reads");
        let digest = crate::python::hexdigest(&bytes);
        assert_eq!(
            answer.get("sha256"),
            Some(&Value::String(digest.into())),
            "{model}"
        );
    }
    let absent = served.properties("absent.qnt").expect("an answer");
    let Value::Object(absent) = absent else {
        panic!("{absent:?} is no object");
    };
    let keys: Vec<String> = absent.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["unreadable"]);
}
