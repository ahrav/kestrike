//! `judge` holds each case's `sany.log` and `tlc.log` to the digests its result records and to the
//! outcome, coverage, state counts, pinned count and counterexample the runner's case declares.

use kestrike_tools::json::Value;

use super::fixture::{
    BACK_TO_STATE, Fixture, Row, checkout, completes, killed, member, member_mut, put,
    refused_rows, removed, text, texts,
};

fn logs<'f>(fixture: &'f mut Fixture, name: &str) -> &'f mut Value {
    member_mut(fixture.result(name), "logs")
}

/// A result's `logs` must name exactly `sany.log` and `tlc.log`, each file must exist, and each file's
/// bytes must hash to the recorded digest; a breach of any of these is a tool failure. The UTF-8 row
/// rebinds the digest to the changed bytes, so only the decoding fails.
#[test]
fn each_log_is_read_against_the_digest_its_result_records() {
    let no_digests = |fixture: &mut Fixture| removed(fixture.result("put"), "logs");
    let one_digest = |fixture: &mut Fixture| removed(logs(fixture, "put"), "sany.log");
    let third = |fixture: &mut Fixture| put(logs(fixture, "put"), "extra.log", text("00"));
    let missing = |log: &'static str| {
        move |fixture: &mut Fixture| {
            fixture.logs.get_mut("put").expect("put's logs").remove(log);
        }
    };
    let (no_sany, no_tlc) = (missing("sany.log"), missing("tlc.log"));
    let unbound = |log: &'static str| {
        move |fixture: &mut Fixture| {
            let files = fixture.logs.get_mut("put").expect("put's logs");
            files.get_mut(log).expect("the log").push(b'\n');
        }
    };
    let (other_sany, other_tlc) = (unbound("sany.log"), unbound("tlc.log"));
    let undecoded = |fixture: &mut Fixture| {
        let mut bytes = fixture.logs["put"]["tlc.log"].clone();
        bytes.extend_from_slice(b"\xff\n");
        fixture.rebind("put", "tlc.log", bytes);
    };
    let digests = "put records no per-case sany.log and tlc.log digests";
    let rows: [Row<'_>; 8] = [
        ("no log digests", &no_digests, 2, digests.into()),
        ("one log digest", &one_digest, 2, digests.into()),
        ("a third log", &third, 2, digests.into()),
        ("no sany.log", &no_sany, 2, "put has no sany.log: ".into()),
        ("no tlc.log", &no_tlc, 2, "put has no tlc.log: ".into()),
        (
            "other sany.log bytes",
            &other_sany,
            2,
            "put's sany.log differs from the digest results.json records".into(),
        ),
        (
            "other tlc.log bytes",
            &other_tlc,
            2,
            "put's tlc.log differs from the digest results.json records".into(),
        ),
        (
            "a tlc.log that is not UTF-8",
            &undecoded,
            2,
            "put's tlc.log is not UTF-8: the bytes are not UTF-8 from byte".into(),
        ),
    ];
    refused_rows(&rows);
}

/// `judge` decodes `sany.log` with replacement, so a byte that is not UTF-8 beside a clean parse is
/// credited, where `judge` refuses `tlc.log` holding the same byte.
#[test]
fn a_sany_log_that_is_not_utf_8_is_read_with_replacement() {
    let mut fixture = Fixture::new();
    let mut bytes = fixture.logs["put"]["sany.log"].clone();
    bytes.extend_from_slice(b"\xff\n");
    fixture.rebind("put", "sany.log", bytes);
    let judged = fixture.judge();
    assert_eq!(
        member(&judged.report, "code"),
        &super::fixture::int(0),
        "{}",
        judged.ran
    );
}

/// A clean parse, the declared outcome alone, coverage of each `coverage` action, the result's state
/// counts, the registry's pinned count, a step of a kill case's mutated actions and a last step of a
/// case's `ends` are each read from the logs; a log that breaks one is an outcome mismatch.
#[test]
fn each_log_reports_what_the_runner_s_case_declares() {
    let case = checkout().case("put");
    assert!(completes(case) && case.coverage.contains(&"CBegin".to_owned()));
    let (module, target) = (case.module.clone(), case.target.trim_end_matches(".tla"));
    let section = format!("<CBegin line 1, col 1 to line 1, col 2 of module {target}>: 3:");
    let pinned = checkout().pinned("put");
    let edit = |log: &'static str, from: String, to: String| {
        move |fixture: &mut Fixture| {
            assert!(fixture.log("put", log).contains(&from), "{from}");
            fixture.rewrite("put", log, |held| held.replacen(&from, &to, 1));
        }
    };
    let processed = format!("Semantic processing of module {module}");
    let unparsed = edit("sany.log", processed.clone(), format!("Parsing {module}"));
    let errors = edit(
        "sany.log",
        processed.clone(),
        format!("{processed}\n*** Errors: 1"),
    );
    let violated = "Error: Invariant Safe is violated.";
    let other = edit("tlc.log", case.expected.clone(), violated.to_owned());
    let second = edit(
        "tlc.log",
        case.expected.clone(),
        format!("{}\n{violated}", case.expected),
    );
    let uncovered = edit("tlc.log", section.clone(), section.replace("CBegin", "Zz"));
    let zero = edit("tlc.log", format!("{section}5"), format!("{section}0"));
    let generated = (pinned + 4).to_string();
    let counted = move |fixture: &mut Fixture| {
        let states = texts(&[&generated, &pinned.to_string()]);
        put(fixture.result("put"), "states", states);
    };
    let found = |count: u64| format!(", {count} distinct states found");
    let recount = edit("tlc.log", found(pinned), found(pinned + 1));
    let repinned = |fixture: &mut Fixture| {
        recount(fixture);
        let states = texts(&[&(pinned + 3).to_string(), &(pinned + 1).to_string()]);
        put(fixture.result("put"), "states", states);
    };
    let expected = case.expected.clone();
    let outcomes =
        |listed: &str| format!("put's tlc.log records outcomes {listed}, declared '{expected}'");
    let rows: [Row<'_>; 8] = [
        (
            "no semantic processing of the module",
            &unparsed,
            1,
            format!("put's sany.log records no clean parse of module {module}"),
        ),
        (
            "a parse with errors",
            &errors,
            1,
            format!("put's sany.log records no clean parse of module {module}"),
        ),
        (
            "another outcome",
            &other,
            1,
            outcomes(&format!("['{violated}']")),
        ),
        (
            "a second outcome",
            &second,
            1,
            outcomes(&format!("['{expected}', '{violated}']")),
        ),
        (
            "a coverage action without its section",
            &uncovered,
            1,
            "put's tlc.log records no coverage for ['CBegin']".into(),
        ),
        (
            "a coverage action with no generated state",
            &zero,
            1,
            "put's tlc.log records no coverage for ['CBegin']".into(),
        ),
        (
            "other recorded states",
            &counted,
            1,
            format!(
                "put's tlc.log records states ['{}', '{pinned}'], results.json ['{}', '{pinned}']",
                pinned + 3,
                pinned + 4
            ),
        ),
        (
            "another distinct count",
            &repinned,
            1,
            format!(
                "put's tlc.log records {} distinct states, the registry pins {pinned}",
                pinned + 1
            ),
        ),
    ];
    refused_rows(&rows);
}

/// A kill case's counterexample must take a step of an action of its mutated set, and a case with a
/// nonempty `ends` must end its counterexample with a step of an action that `ends` lists; a log that
/// breaks either rule is an outcome mismatch. A well-formed step of another action behind the declared
/// last step breaks the second rule.
#[test]
fn a_counterexample_steps_through_the_mutation_and_ends_as_declared() {
    let pr = checkout().tier("pr");
    let kill = pr
        .iter()
        .find(|case| killed(case) && case.ends.is_empty())
        .expect("a pr kill case without ends");
    let ending = pr
        .iter()
        .find(|case| !case.ends.is_empty() && !killed(case))
        .expect("a pr case with ends and no kill basis");
    let step = checkout().step(&kill.name).to_owned();
    let last = ending.ends[0].clone();
    let edit = |name: String, from: String| {
        move |fixture: &mut Fixture| {
            assert!(fixture.log(&name, "tlc.log").contains(&from), "{from}");
            fixture.rewrite(&name, "tlc.log", |held| {
                held.replacen(&from, "<Unrelated(", 1)
            });
        }
    };
    let stepless = edit(kill.name.clone(), format!("<{step}("));
    let unended = edit(ending.name.clone(), format!("<{last}(1) "));
    let named = format!("State 2: <{last}(1) line 1, col 1 to line 1, col 2 of module M>\n");
    let other = "State 3: <Unrelated(1) line 1, col 1 to line 1, col 2 of module M>\n";
    let overrun = {
        let name = ending.name.clone();
        move |fixture: &mut Fixture| {
            assert!(fixture.log(&name, "tlc.log").contains(&named), "{named}");
            fixture.rewrite(&name, "tlc.log", |held| {
                held.replacen(&named, &format!("{named}{other}"), 1)
            });
        }
    };
    let rows: [Row<'_>; 3] = [
        (
            "a counterexample without a step of the mutated actions",
            &stepless,
            1,
            format!(
                "{}'s tlc.log records a counterexample that takes no step of [",
                kill.name
            ),
        ),
        (
            "a counterexample that ends with another step",
            &unended,
            1,
            format!(
                "{}'s tlc.log records a counterexample that does not end with a step of [",
                ending.name
            ),
        ),
        (
            "a counterexample that takes the last step and then another",
            &overrun,
            1,
            format!(
                "{}'s tlc.log records a counterexample that does not end with a step of [",
                ending.name
            ),
        ),
    ];
    refused_rows(&rows);
}

/// A temporal violation of the loss fence or the reopen model credits only from a log whose trace closes with
/// TLC's back-to-state line, naming a state of that trace.
#[test]
fn loss_fence_and_reopen_temporal_outcomes_credit_only_from_a_lasso() {
    let edit = |name: &'static str, to: &'static str| {
        move |fixture: &mut Fixture| {
            assert!(
                fixture.log(name, "tlc.log").contains(BACK_TO_STATE),
                "{name}"
            );
            fixture.rewrite(name, "tlc.log", |held| held.replacen(BACK_TO_STATE, to, 1));
        }
    };
    let (restage, stage) = ("wait-without-restage", "ahead-without-stage-alarm");
    let (release, held) = ("reopen-hold-until-named", "reopen-held-name-stays");
    let (cut, second) = (edit(restage, ""), edit(stage, ""));
    let cut_release = edit(release, "");
    let stuttering_held = edit(held, "State 2: Stuttering\n");
    let stuttering = edit(restage, "State 2: Stuttering\n");
    let absent = edit(
        restage,
        "Back to state 2: <Tick line 1, col 1 to line 1, col 2 of module M>\n",
    );
    let words = |name: &str| {
        format!("{name}'s tlc.log records a temporal counterexample with no back-to-state line")
    };
    let rows: [Row<'_>; 6] = [
        (
            "a reopen control without its back edge",
            &cut_release,
            1,
            words(release),
        ),
        (
            "a reopen witness that stutters",
            &stuttering_held,
            1,
            words(held),
        ),
        (
            "a lasso cut ahead of its back edge",
            &cut,
            1,
            words(restage),
        ),
        ("the second control's lasso cut", &second, 1, words(stage)),
        ("a trace that stutters", &stuttering, 1, words(restage)),
        (
            "a back edge to no state of the trace",
            &absent,
            1,
            words(restage),
        ),
    ];
    refused_rows(&rows);
}
