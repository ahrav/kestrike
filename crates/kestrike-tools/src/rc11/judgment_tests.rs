use std::fs;

use super::{Failure, check_command, judge, judge_test};
use crate::genmc::refusal::Code;
use crate::json::{Integer, Value};
use crate::rc11::reads::Reads;
use crate::rc11::test_support::{Top, declaration, declaration_of, field, tests};
use crate::rc11::{AARCH64, RC11};

const SOMETIMES: &str = "L2a-park-fence-dropped";
const NEVER: &str = "L1-both-fences";

struct Herd<'a> {
    header: &'a str,
    verdict: &'a str,
    states: &'a str,
    positive: u64,
    negative: u64,
}

fn herd(name: &str, condition: &str, run: &Herd<'_>) -> String {
    let (positive, negative) = (run.positive, run.negative);
    let observation = match (positive > 0, negative > 0) {
        (true, true) => "Sometimes",
        (false, _) => "Never",
        (true, false) => "Always",
    };
    format!(
        "Test {name} {}\nStates {}\n0:r0=0; 1:r0=0;\n{}\nWitnesses\nPositive: {positive} Negative: {negative}\n\
         Condition {condition}\nObservation {name} {observation} {positive} {negative}\nTime {name} 0.00\nHash=0123abcd\n",
        run.header, run.states, run.verdict
    )
}

fn declared(name: &str) -> Value {
    tests(&declaration())
        .get(name)
        .cloned()
        .expect("the test is declared")
}

fn outcome(name: &str, text: &str, exit: u64) -> Result<(), (Code, String, &'static str)> {
    match judge_test(name, &declared(name), text, &Integer::from(exit)) {
        Ok(_) => Ok(()),
        Err(Failure::Refused(refusal)) => Err((
            refusal.code(),
            refusal.reason().to_owned(),
            refusal.completion(),
        )),
        Err(failure) => panic!("{failure}"),
    }
}

#[test]
fn a_result_outside_its_declaration_is_refused_with_its_code_and_completion() {
    let (s, n) = (declared(SOMETIMES), declared(NEVER));
    let (sc, nc) = (field(&s, "condition"), field(&n, "condition"));
    let ok = Herd {
        header: "Allowed",
        verdict: "Ok",
        states: "4",
        positive: 1,
        negative: 3,
    };
    let no = Herd {
        verdict: "No",
        positive: 0,
        ..ok
    };
    let sometimes = |run: &Herd<'_>| herd(SOMETIMES, sc, run);
    let never = |run: &Herd<'_>| herd(NEVER, nc, run);
    let judged =
        judge_test(SOMETIMES, &s, &sometimes(&ok), &Integer::from(0u64)).expect("credited");
    assert_eq!(
        (
            judged.outcome.as_str(),
            judged.positive,
            judged.negative,
            judged.states
        ),
        (
            "Sometimes",
            Integer::from(1u64),
            Integer::from(3u64),
            Integer::from(4u64)
        )
    );
    let forged = |name: &str,
                  condition: &str,
                  verdict: &str,
                  outcome: &str,
                  positive: u64,
                  negative: u64| {
        format!(
            "Test {name} Allowed\nStates 4\n{verdict}\nWitnesses\nPositive: {positive} Negative: {negative}\n\
             Condition {condition}\nObservation {name} {outcome} {positive} {negative}\nHash=0123abcd\n"
        )
    };
    for (text, reason) in [
        (
            forged(SOMETIMES, sc, "Ok", "Sometimes", 0, 3),
            "Sometimes needs Ok with both counts above zero, not Ok 0 3",
        ),
        (
            forged(SOMETIMES, sc, "Ok", "Sometimes", 1, 0),
            "Sometimes needs Ok with both counts above zero, not Ok 1 0",
        ),
        (
            forged(NEVER, nc, "No", "Never", 1, 3),
            "Never needs No with zero positives over a nonempty domain, not No 1 3",
        ),
    ] {
        let name = if text.contains(SOMETIMES) {
            SOMETIMES
        } else {
            NEVER
        };
        let (code, words, _) = outcome(name, &text, 0).expect_err(reason);
        assert_eq!((code, words), (Code::Mismatch, format!("{name} {reason}")));
    }
    let looped = never(&Herd {
        verdict: "Loop No",
        ..no
    });
    assert_eq!(
        outcome(NEVER, &looped, 0),
        Err((
            Code::Incomplete,
            format!("{NEVER} reports Loop No: the unrolling bound cut the exploration"),
            "exhausted"
        ))
    );
    let unobserved: String = sometimes(&ok)
        .lines()
        .filter(|line| !line.starts_with("Observation"))
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(
        outcome(SOMETIMES, &unobserved, 0).map_err(|(code, words, _)| (code, words)),
        Err((
            Code::ToolFailure,
            format!("{SOMETIMES} prints 0 Observation lines")
        ))
    );
    let long = "a".repeat(1 << 20);
    let refused = judge_test(&long, &s, &sometimes(&ok), &Integer::from(0u64))
        .expect_err("another name's output is refused");
    assert!(refused.to_string().ends_with("prints 0 Test lines"));
    let twice = sometimes(&ok).replace("States 4\n", "States 4\nStates 4\n");
    assert_eq!(
        outcome(SOMETIMES, &twice, 0).map_err(|(_, words, _)| words),
        Err(format!("{SOMETIMES} prints 2 States lines"))
    );
    assert_eq!(
        outcome(SOMETIMES, &sometimes(&ok), 130).map_err(|(code, _, ended)| (code, ended)),
        Err((Code::Incomplete, "timeout"))
    );
    assert_eq!(outcome(NEVER, &never(&no), 0), Ok(()));
    assert_eq!(
        outcome(
            SOMETIMES,
            &sometimes(&ok).replace("States 4", "States \u{664}"),
            0
        ),
        Ok(())
    );
    let rows: Vec<(&str, String, u64, Code, &str, &str)> = vec![
        (
            SOMETIMES,
            sometimes(&Herd {
                header: "Forbidden",
                ..ok
            }),
            0,
            Code::Mismatch,
            "answers Forbidden",
            "completed",
        ),
        (
            SOMETIMES,
            sometimes(&no),
            0,
            Code::Mismatch,
            "is Never, declared Sometimes",
            "completed",
        ),
        (
            NEVER,
            never(&ok),
            0,
            Code::Mismatch,
            "is Sometimes, declared Never",
            "completed",
        ),
        (
            SOMETIMES,
            sometimes(&Herd { negative: 0, ..ok }),
            0,
            Code::Mismatch,
            "is Always, declared Sometimes",
            "completed",
        ),
        (
            NEVER,
            never(&Herd { negative: 0, ..no }),
            0,
            Code::Mismatch,
            "zero positives over a nonempty domain",
            "completed",
        ),
        (
            NEVER,
            never(&Herd { states: "0", ..no }),
            0,
            Code::Mismatch,
            "zero positives over a nonempty domain",
            "completed",
        ),
        (
            SOMETIMES,
            sometimes(&Herd {
                verdict: "No",
                ..ok
            }),
            0,
            Code::Mismatch,
            "Sometimes needs Ok",
            "completed",
        ),
        (
            SOMETIMES,
            sometimes(&Herd {
                verdict: "Loop Ok",
                ..ok
            }),
            0,
            Code::Incomplete,
            "reports Loop Ok",
            "exhausted",
        ),
        (
            SOMETIMES,
            format!(
                "Warning: File \"x.litmus\": unrolling limit exceeded.\n{}",
                sometimes(&ok)
            ),
            0,
            Code::Incomplete,
            "warns 'Warning:",
            "exhausted",
        ),
        (
            SOMETIMES,
            sometimes(&Herd {
                verdict: "Ok No",
                ..ok
            }),
            0,
            Code::ToolFailure,
            "prints 0 verdict lines",
            "tool failure",
        ),
        (
            SOMETIMES,
            sometimes(&ok).repeat(2),
            0,
            Code::ToolFailure,
            "prints 2 Test lines",
            "tool failure",
        ),
        (
            SOMETIMES,
            sometimes(&ok).replace("Hash=0123abcd", ""),
            0,
            Code::ToolFailure,
            "prints 0 Hash lines",
            "tool failure",
        ),
        (
            SOMETIMES,
            sometimes(&ok).replace(sc, "exists (0:r0=1)"),
            0,
            Code::ToolFailure,
            "checks 'exists (0:r0=1)'",
            "tool failure",
        ),
        (
            SOMETIMES,
            sometimes(&ok).replace(
                &format!("{SOMETIMES} Sometimes 1 3"),
                &format!("{SOMETIMES} Sometimes 2 3"),
            ),
            0,
            Code::ToolFailure,
            "observation counts differ from its witnesses",
            "tool failure",
        ),
        (
            SOMETIMES,
            sometimes(&ok),
            2,
            Code::ToolFailure,
            "exited 2",
            "tool failure",
        ),
        (
            SOMETIMES,
            sometimes(&ok),
            124,
            Code::Incomplete,
            "was interrupted (exit 124)",
            "timeout",
        ),
        (
            SOMETIMES,
            sometimes(&ok),
            143,
            Code::Incomplete,
            "was interrupted (exit 143)",
            "timeout",
        ),
    ];
    for (name, text, exit, code, reason, completion) in rows {
        let (got, words, ended) = outcome(name, &text, exit).expect_err(reason);
        assert_eq!((got, ended), (code, completion), "{words}");
        assert!(
            words.starts_with(&format!("{name} ")) && words.contains(reason),
            "{words}"
        );
    }
}

fn judged(top: &Top, host: bool) -> Result<usize, String> {
    let expected = crate::json::parse(
        &fs::read_to_string(top.path.join(crate::rc11::EXPECTED)).expect("reads"),
    )
    .expect("parses");
    judge(
        &top.path,
        &RC11,
        &top.evidence,
        &expected,
        host,
        &mut Reads::new(),
    )
    .map(|results| results.len())
    .map_err(|failure| failure.to_string())
}

#[test]
fn a_complete_matching_run_credits_every_declared_test_and_a_gap_in_it_is_refused() {
    let top = Top::new("rc11-judge");
    top.evidence_for(&|_, text| text);
    assert_eq!(judged(&top, true), Ok(tests(&declaration()).len()));
    let first = "C0-cutoff-production-pin-first";
    fs::write(
        top.evidence.join("herd-L8-extra.txt"),
        "Test L8-extra Allowed\n",
    )
    .expect("writes");
    assert_eq!(
        judged(&top, true),
        Err("outputs for undeclared tests ['L8-extra']".to_owned())
    );
    fs::remove_file(top.evidence.join("herd-L8-extra.txt")).expect("removes");
    for kind in ["txt", "exit", "argv"] {
        let path = top.evidence.join(format!("herd-{first}.{kind}"));
        let held = fs::read(&path).expect("reads");
        fs::remove_file(&path).expect("removes");
        assert_eq!(
            judged(&top, true),
            Err(format!("{first} has no recorded run"))
        );
        fs::write(&path, held).expect("writes");
    }
    for (exit, words) in [
        ("+7", Some(format!("{first} exited 7"))),
        ("\u{667}", Some(format!("{first} exited 7"))),
        (
            "seven",
            Some(format!(
                "{first} records no exit code: invalid literal for int() with base 10: 'seven'"
            )),
        ),
        (" 0 ", None),
        (
            "\u{667}x",
            Some(format!(
                "{first} records no exit code: invalid literal for int() with base 10: '\u{667}x'"
            )),
        ),
    ] {
        fs::write(top.evidence.join(format!("herd-{first}.exit")), exit).expect("writes");
        assert_eq!(judged(&top, true).err(), words, "{exit}");
    }
    fs::write(top.evidence.join(format!("herd-{first}.exit")), b"\xff").expect("writes");
    let refused = judged(&top, true).expect_err("an exit record outside UTF-8 is refused");
    assert!(
        refused.starts_with(&format!("{first} records no exit code: ")),
        "{refused}"
    );
}

#[test]
fn the_identity_and_the_relation_rules_are_checked_before_any_run_is_read() {
    let top = Top::new("rc11-order");
    top.evidence_for(&|_, text| text);
    let identity = top.evidence.join("identity.json");
    let held = fs::read_to_string(&identity).expect("reads");
    for (from, to, reason) in [
        (
            "7.58, Rev",
            "7.57, Rev",
            "herd7 reports '7.57, Rev: exported', declared 7.58",
        ),
        ("\"cos.cat\":\"", "\"cos.cat\":\"f", "the model closure "),
    ] {
        fs::write(&identity, held.replacen(from, to, 1)).expect("writes");
        fs::write(
            top.evidence
                .join("herd-C0-cutoff-production-pin-first.exit"),
            "2\n",
        )
        .expect("writes");
        let refused = judged(&top, true).expect_err(reason);
        assert!(refused.starts_with(reason), "{refused}");
    }
    fs::write(
        top.evidence
            .join("herd-C0-cutoff-production-pin-first.exit"),
        "0\n",
    )
    .expect("writes");
    fs::write(
        &identity,
        held.replacen("\"version\": \"7.58, Rev: exported\", ", "", 1),
    )
    .expect("writes");
    assert_eq!(
        judged(&top, true),
        Err("herd7 reports None, declared 7.58".to_owned())
    );
    let extra = top.litmus("Z9-extra");
    fs::write(&extra, "C Z9-extra\n").expect("writes");
    let digest = crate::python::hexdigest(b"C Z9-extra\n");
    fs::write(
        &identity,
        held.replacen(
            "\"tests\": {",
            &format!("\"tests\": {{\"Z9-extra\":\"{digest}\","),
            1,
        ),
    )
    .expect("writes");
    let refused = judged(&top, true).expect_err("an undeclared litmus file is refused");
    assert!(
        refused.starts_with("the litmus files ['C0-cutoff-production-pin-first',"),
        "{refused}"
    );
    assert!(
        refused.contains("'Z9-extra'] differ from the declared tests ["),
        "{refused}"
    );
    fs::remove_file(&extra).expect("removes");
    let mut widened = declaration();
    if let Value::Object(expected) = &mut widened
        && let Some(Value::Array(options)) = expected.get_mut("options")
    {
        options.push(Value::String("-skipcheck".into()));
    }
    let record = crate::json::parse(&held).expect("parses");
    let refused = super::check_identity(&widened, &record, &mut || {
        unreachable!("the options refuse first")
    })
    .expect_err("a widening option is refused")
    .to_string();
    assert_eq!(
        refused,
        "the declared options ['-model', 'rc11.cat', '-speedcheck', 'false', '-skipcheck'] widen or skip checks"
    );
    fs::write(&identity, &held).expect("writes");
    fs::write(
        top.litmus("L1-both-fences"),
        fs::read_to_string(top.litmus("L1-both-fences")).expect("reads") + "\n",
    )
    .expect("writes");
    assert_eq!(
        judged(&top, true),
        Err("the litmus files changed since the identity was taken".to_owned())
    );
    let mut expected = declaration();
    if let Value::Object(expected) = &mut expected
        && let Some(Value::Object(tests)) = expected.get_mut("tests")
        && let Some(Value::Object(test)) = tests.get_mut("G15-composite-pin-fence-dropped")
    {
        test.remove("drops_from");
    }
    top.write_declaration(&expected);
    fs::remove_dir_all(&top.evidence).expect("removes");
    assert_eq!(
        judged(&top, true),
        Err("relation defect: no variant of G10-composite-all-fences drops its P0 fence at statement 5 alone; \
             G15-composite-pin-fence-dropped is G10-composite-all-fences with fence lines removed and names no drops_from"
            .to_owned())
    );
}

#[test]
fn a_command_other_than_the_declared_one_is_refused_on_the_host_and_away_from_it() {
    let top = Top::new("rc11-command");
    let expected = declaration();
    let record = crate::json::parse("{\"binary\": {\"path\": \"/bin/herd7\"}}").expect("parses");
    let name = NEVER;
    let litmus = top.litmus(name).display().to_string();
    let base = ["/bin/herd7", "-model", "rc11.cat", "-speedcheck", "false"];
    let display = ["-show", "prop", "-o", "/e/graphs"];
    let argv = |parts: &[&[&str]]| {
        parts
            .concat()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let check = |argv: &[String], host: bool| {
        check_command(&top.path, &RC11, name, &expected, &record, argv, host)
    };
    let held = argv(&[&base, &display, &[&litmus]]);
    assert_eq!(
        check(&held, true).map_err(|failure| failure.to_string()),
        Ok((
            "/e/graphs".to_owned(),
            super::path_parts(&top.path.display().to_string())
        ))
    );
    let other = top.litmus("L0-no-fences").display().to_string();
    for refused in [
        argv(&[&base, &["-through", "invalid"], &display, &[&litmus]]),
        argv(&[&base, &["-skipchecks", "sc"], &display, &[&litmus]]),
        argv(&[
            &["/bin/herd7", "-model", "sc.cat", "-speedcheck", "false"],
            &display,
            &[&litmus],
        ]),
        argv(&[&base, &display, &[&other]]),
        argv(&[&base, &display, &["/elsewhere/L1-both-fences.litmus"]]),
        argv(&[&["/usr/local/bin/herd7"], &base[1..], &display, &[&litmus]]),
        argv(&[&["/bin/herd7"]]),
    ] {
        let words = check(&refused, true).expect_err("refused").to_string();
        assert!(words.starts_with(&format!("{name} ran [")), "{words}");
        assert!(words.ends_with(&format!(
            "not herd7 -model rc11.cat -speedcheck false -show prop -o DIR {name}.litmus"
        )));
    }
    let nul = format!("{litmus}\0x");
    assert_eq!(
        check(&argv(&[&base, &display, &[&nul]]), true).map_err(|failure| failure.to_string()),
        Err("ValueError('embedded null byte')".to_owned())
    );
    let away = format!("/srv/another-checkout/verification/rc11/litmus/{name}.litmus");
    let parts = ["/", "srv", "another-checkout"].map(str::to_owned).to_vec();
    assert_eq!(
        check(&argv(&[&base, &display, &[&away]]), false).map_err(|failure| failure.to_string()),
        Ok(("/e/graphs".to_owned(), parts))
    );
    assert!(check(&argv(&[&base, &display, &[&away]]), true).is_err());
    assert!(
        check(
            &argv(&[&base, &display, &["/srv/elsewhere/L1-both-fences.litmus"]]),
            false
        )
        .is_err()
    );
    let run = Top::new("rc11-away");
    run.evidence_for(&|_, text| text);
    for entry in fs::read_dir(&run.evidence).expect("lists") {
        let path = entry.expect("lists").path();
        if path.extension().is_some_and(|kind| kind == "argv") {
            let text = fs::read_to_string(&path).expect("reads");
            let moved = text.replace(&run.path.display().to_string(), "/srv/another-checkout");
            fs::write(&path, moved).expect("writes");
        }
    }
    assert_eq!(judged(&run, false), Ok(tests(&declaration()).len()));
    assert!(judged(&run, true).is_err());
    let graphs = run.evidence.join(format!("herd-{NEVER}.argv"));
    let text = fs::read_to_string(&graphs).expect("reads");
    fs::write(&graphs, text.replace("/e/graphs", "/e/other-graphs")).expect("writes");
    let refused = judged(&run, false).expect_err("refused");
    assert!(
        refused.ends_with("ran under another graph directory or checkout than the tests before it"),
        "{refused}"
    );
}

const K0: &str = "K0-clock-writer-fenced";

#[test]
fn a_run_of_the_aarch64_set_is_credited_with_the_outcomes_its_own_declaration_states() {
    let top = Top::of(&AARCH64, "rc11-aarch64-judge");
    let flagged = |text: String| {
        text.replace(
            "\nCondition ",
            "\nFlag Assuming-common-inner-shareable-domain\nCondition ",
        )
    };
    top.evidence_for(&|_, text| flagged(text));
    let expected = declaration_of(&AARCH64);
    let judge_in = |set| {
        judge(
            &top.path,
            set,
            &top.evidence,
            &expected,
            true,
            &mut Reads::new(),
        )
    };
    let outcomes: Vec<(String, String)> = judge_in(&AARCH64)
        .unwrap_or_else(|failure| panic!("{failure}"))
        .into_iter()
        .map(|(name, judged)| (name, judged.outcome))
        .collect();
    let wanted = [
        (K0, "Never"),
        ("K1-clock-writer-fence-dropped", "Sometimes"),
        ("K2-clock-opening-barrier-dropped", "Sometimes"),
        ("K3-clock-closing-barrier-dropped", "Sometimes"),
        ("K4-clock-even-store-plain", "Sometimes"),
        ("K5-clock-writer-load-fence", "Sometimes"),
        ("K6-clock-writer-fenced-two-updates", "Never"),
        ("K7-clock-second-update-load-fence", "Sometimes"),
    ]
    .map(|(name, outcome)| (name.to_owned(), outcome.to_owned()));
    assert_eq!(outcomes, wanted);
    let other = judge_in(&RC11).expect_err("the litmus files stand in another directory");
    assert!(
        other.to_string().starts_with(&format!(
            "relation defect: {K0} has no readable litmus program: "
        )),
        "{other}"
    );
    top.evidence_for(&|name, text| match name {
        K0 => flagged(text)
            .replace("\nNo\n", "\nOk\n")
            .replace("Positive: 0 ", "Positive: 1 ")
            .replace("Never 0 3", "Sometimes 1 3"),
        _ => flagged(text),
    });
    assert_eq!(
        judge_in(&AARCH64)
            .expect_err("the base reaches its condition")
            .to_string(),
        format!("{K0} is Sometimes, declared Never")
    );
}

#[test]
fn a_command_of_the_aarch64_set_is_held_to_that_set_s_options_and_litmus_directory() {
    let top = Top::of(&AARCH64, "rc11-aarch64-command");
    let expected = declaration_of(&AARCH64);
    let record = crate::json::parse("{\"binary\": {\"path\": \"/bin/herd7\"}}").expect("parses");
    let litmus = top.litmus(K0).display().to_string();
    let argv = |model: &str, file: &str| {
        [
            "/bin/herd7",
            "-model",
            model,
            "-speedcheck",
            "false",
            "-show",
            "prop",
            "-o",
            "/e/graphs",
            file,
        ]
        .map(str::to_owned)
        .to_vec()
    };
    let check = |set, argv: &[String], host| {
        check_command(&top.path, set, K0, &expected, &record, argv, host)
            .map_err(|failure| failure.to_string())
    };
    assert_eq!(
        check(&AARCH64, &argv("aarch64.cat", &litmus), true),
        Ok((
            "/e/graphs".to_owned(),
            super::path_parts(&top.path.display().to_string())
        ))
    );
    let declared_command =
        format!("not herd7 -model aarch64.cat -speedcheck false -show prop -o DIR {K0}.litmus");
    let away = |set: &str| format!("/srv/checkout/verification/{set}/litmus/{K0}.litmus");
    for (set, argv, host) in [
        (&AARCH64, argv("rc11.cat", &litmus), true),
        (&AARCH64, argv("aarch64.cat", &away("rc11")), false),
        (&RC11, argv("aarch64.cat", &away("aarch64")), false),
    ] {
        let words = check(set, &argv, host).expect_err("refused");
        assert!(
            words.starts_with(&format!("{K0} ran [")) && words.ends_with(&declared_command),
            "{words}"
        );
    }
    assert_eq!(
        check(&AARCH64, &argv("aarch64.cat", &away("aarch64")), false),
        Ok((
            "/e/graphs".to_owned(),
            ["/", "srv", "checkout"].map(str::to_owned).to_vec()
        ))
    );
}

#[test]
fn a_sometimes_result_over_fewer_than_two_final_states_is_refused() {
    let declared = declared(SOMETIMES);
    let run = |states| {
        let ok = Herd {
            header: "Allowed",
            verdict: "Ok",
            states,
            positive: 1,
            negative: 3,
        };
        herd(SOMETIMES, field(&declared, "condition"), &ok)
    };
    for states in ["1", "0"] {
        assert_eq!(
            outcome(SOMETIMES, &run(states), 0),
            Err((
                Code::Mismatch,
                format!("{SOMETIMES} Sometimes needs two final states, not States {states}"),
                "completed"
            ))
        );
    }
    assert_eq!(outcome(SOMETIMES, &run("2"), 0), Ok(()));
}

type Change<'a> = &'a dyn Fn(&mut crate::json::Object);

fn rewritten(top: &Top, set: &crate::rc11::Set, change: Change<'_>) {
    let mut expected = declaration_of(set);
    let Value::Object(members) = &mut expected else {
        panic!("the declaration is an object");
    };
    change(members);
    top.write_declaration(&expected);
    top.evidence_for(&|_, text| text);
}

fn judged_in(top: &Top, set: &crate::rc11::Set) -> Result<usize, String> {
    let expected =
        crate::json::parse(&fs::read_to_string(top.path.join(set.expected)).expect("reads"))
            .expect("parses");
    judge(
        &top.path,
        set,
        &top.evidence,
        &expected,
        true,
        &mut Reads::new(),
    )
    .map(|results| results.len())
    .map_err(|failure| failure.to_string())
}

/// The run and the declaration agree on the other model, and the closure, the litmus files and
/// every outcome pass, so the options alone refuse the run.
#[test]
fn options_that_name_another_model_than_the_one_whose_closure_is_pinned_are_refused() {
    for (set, declared, other) in [
        (&RC11, "rc11.cat", "sc.cat"),
        (&AARCH64, "aarch64.cat", "rc11.cat"),
    ] {
        let top = Top::of(set, "rc11-other-model");
        let options = |words: &[&str]| {
            Value::Array(
                words
                    .iter()
                    .map(|word| Value::String((*word).into()))
                    .collect(),
            )
        };
        rewritten(&top, set, &|members| {
            members.insert(
                "options",
                options(&["-model", other, "-speedcheck", "false"]),
            );
        });
        let reason = format!(
            "the declared options ['-model', '{other}', '-speedcheck', 'false'] are not -model, \
             the declared model '{declared}', -speedcheck and false"
        );
        assert_eq!(judged_in(&top, set), Err(reason.clone()), "{}", set.name);
        let derived = crate::rc11::report::derive(
            &top.path,
            set,
            &top.evidence,
            None,
            true,
            &crate::environ::Environ::new(),
        )
        .unwrap_or_else(|failure| panic!("{failure}"));
        assert_eq!(
            (derived.code, derived.reason),
            (2, Some(reason)),
            "{}",
            set.name
        );
        for (words, shown) in [
            (
                &["-model", declared, "-speedcheck", "false", "-cat", "sc.cat"][..],
                format!("['-model', '{declared}', '-speedcheck', 'false', '-cat', 'sc.cat']"),
            ),
            (
                &["-speedcheck", "false"][..],
                "['-speedcheck', 'false']".to_owned(),
            ),
            (
                &["-model", declared, "-speedcheck", "true"][..],
                format!("['-model', '{declared}', '-speedcheck', 'true']"),
            ),
        ] {
            rewritten(&top, set, &|members| {
                members.insert("options", options(words));
            });
            assert_eq!(
                judged_in(&top, set),
                Err(format!(
                    "the declared options {shown} are not -model, the declared model \
                     '{declared}', -speedcheck and false"
                )),
                "{}",
                set.name
            );
        }
        rewritten(&top, set, &|_| {});
        assert!(judged_in(&top, set).is_ok(), "{}", set.name);
    }
}

/// The recorded identity equals each malformed declared closure, so the comparison of the two
/// passes and the declared closure's own form refuses the run.
#[test]
fn a_declared_closure_without_the_declared_model_s_digest_is_refused_beside_an_equal_record() {
    for set in [&RC11, &AARCH64] {
        let top = Top::of(set, "rc11-closure");
        let model = format!("{}.cat", set.name);
        let without = |members: &mut crate::json::Object, name: &str| {
            if let Some(Value::Object(closure)) = members.get_mut("closure") {
                closure.remove(name);
            }
        };
        let held = |members: &mut crate::json::Object, name: &str, value: Value| {
            if let Some(Value::Object(closure)) = members.get_mut("closure") {
                closure.insert(name, value);
            }
        };
        let of_model = " holds no digest of the declared model".to_owned();
        let under = |name: &str| format!(" holds no SHA-256 digest under '{name}'");
        let short = Value::String("0".repeat(63).into());
        let upper = Value::String("A".repeat(64).into());
        let rows: [(Change<'_>, &str, String); 7] = [
            (
                &|members| members.insert("closure", Value::Null),
                "None",
                of_model.clone(),
            ),
            (
                &|members| members.insert("closure", Value::Object(crate::json::Object::new())),
                "{}",
                of_model.clone(),
            ),
            (&|members| without(members, &model), "{", of_model),
            (
                &|members| without(members, "stdlib.cat"),
                "{",
                " holds no digest of stdlib.cat".to_owned(),
            ),
            (
                &|members| held(members, &model, Value::Null),
                "{",
                under(&model),
            ),
            (
                &|members| held(members, "stdlib.cat", short.clone()),
                "{",
                under("stdlib.cat"),
            ),
            (
                &|members| held(members, &model, upper.clone()),
                "{",
                under(&model),
            ),
        ];
        for (change, shown, lack) in rows {
            rewritten(&top, set, change);
            if shown == "None" {
                let identity = top.evidence.join("identity.json");
                let held = fs::read_to_string(&identity).expect("reads");
                let record = held.replacen("\"closure\": null, ", "", 1);
                assert_ne!(record, held);
                fs::write(&identity, record).expect("writes");
            }
            let refused = judged_in(&top, set).expect_err("refused");
            assert!(
                refused.starts_with(&format!("the declared closure {shown}"))
                    && refused.ends_with(&lack),
                "{}: {refused}",
                set.name
            );
        }
        rewritten(&top, set, &|_| {});
        assert!(judged_in(&top, set).is_ok(), "{}", set.name);
    }
}
