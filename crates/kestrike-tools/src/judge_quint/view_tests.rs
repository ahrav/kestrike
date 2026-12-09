use std::path::{Path, PathBuf};

use super::result::RunnerView;
use super::view::ServedView;
use crate::environ::Environ;
use crate::genmc::refusal::Error;
use crate::json::{self, Integer, Value};
use crate::quint_check::{Case, CaseFields, Command};

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn environ() -> Environ {
    vec![("PATH".into(), "/usr/bin:/bin".into())]
}

fn case(name: &str, command: Command, invariant: Option<&str>) -> Case {
    let mut fields = CaseFields::new(name);
    fields.command = command;
    fields.invariant = invariant.map(str::to_owned);
    Case::try_from(fields).expect("the case validates")
}

#[test]
fn the_view_answers_for_a_case_of_the_checkout_as_the_runner_does() {
    let view = ServedView::start(&top(), &environ()).expect("the view starts");
    assert_eq!(view.replay_traces(), 60);
    assert_eq!(view.samples(), "400");
    assert_eq!(view.replay_actions().len(), 12);
    assert_eq!(view.witnesses().len(), 29);
    assert!(matches!(view.runner_constants(), Value::Object(_)));
    let safety = case("safety", Command::Tlc, Some("safety"));
    let argv = view
        .command(
            &safety,
            Path::new("/q/quint"),
            Path::new("/out/safety"),
            Some(7001),
        )
        .expect("the command of safety");
    let argv: Vec<String> = argv.iter().map(ToString::to_string).collect();
    assert_eq!(
        argv,
        [
            "/q/quint",
            "verify",
            "case.qnt",
            "--main",
            "q1case",
            "--backend",
            "tlc",
            "--server-endpoint",
            "127.0.0.1:7001",
            "--tlc-config",
            "/out/safety/tlc.json",
            "--invariant",
            "safety"
        ]
    );
    let inputs = view.inputs(&safety).expect("the inputs of safety");
    let names: Vec<&str> = inputs.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["session.qnt", "case.qnt"]);
    let constants = view.constants(&safety).expect("the constants of safety");
    assert_eq!(
        json::line(constants.get("FAULTS").expect("the constant FAULTS")),
        "\"3\""
    );
    assert!(!view.replays(&safety).expect("whether safety replays"));
    let replay = case("detect-replay", Command::Replay, None);
    assert!(
        view.replays(&replay)
            .expect("whether detect-replay replays")
    );
    assert!(!view.replays(&safety).expect("whether safety replays"));
    match view.judge(&safety, "no outcome\n", &Integer::from(0u64)) {
        Err(Error::Runtime(sentence)) => assert_eq!(
            sentence,
            "safety: expected a completed check without violation (exit 0)"
        ),
        other => panic!("{other:?}"),
    }
    let absent = case("absent", Command::Typecheck, None);
    assert!(matches!(view.constants(&absent), Err(Error::Key(_))));
}
