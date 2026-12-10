//! Each test reads the runner's listing through a script that `/bin/sh` runs in the supervisor's
//! place: it appends one line to `supervisor.starts` and prints `supervisor.cases`.

use std::fs;

use super::quint_cases::{LISTING, Runner};
use super::starts_tests::stand_in;
use crate::paths::tests::Scratch;

pub(super) fn listing(scratch: &Scratch, cases: &str) -> Runner {
    fs::write(scratch.0.join("supervisor.cases"), cases).expect("the listing is written");
    let body = "echo \"$*\" >> \"$0.starts\"\ncat \"$0.cases\"\n";
    Runner::new(stand_in(scratch, body))
}

/// `case` supplies defaults for fields whose quoted names followed by `:` are absent from
/// `members`.
pub(super) fn case(name: &str, family: &str, members: &str) -> String {
    let defaults = [
        ("command", "\"tlc\""),
        ("expected", "\"ok\""),
        ("invariant", "null"),
        ("temporal", "null"),
        ("extra", "\"\""),
        ("mutations", "[]"),
        ("inputs", "{}"),
        ("module", "null"),
    ];
    let mut case = format!(r#"{{"name": "{name}", "family": "{family}""#);
    for (member, value) in defaults {
        if !members.contains(&format!("\"{member}\":")) {
            case.push_str(&format!(", \"{member}\": {value}"));
        }
    }
    if !members.is_empty() {
        case.push_str(", ");
        case.push_str(members);
    }
    case + "}"
}

fn starts(scratch: &Scratch) -> Vec<String> {
    let started = fs::read_to_string(scratch.0.join("supervisor.starts")).unwrap_or_default();
    started.lines().map(str::to_owned).collect()
}

/// On the first read, the runner starts `quint-check cases` with limits of 300 seconds and
/// 536870912 bytes and caches the listing. Each case's outcome is its expected result and its
/// invariant, its temporal property when the invariant is null or empty, or `None`. For a
/// repeated name, `outcomes()` uses the last case's outcome; `cases()` retains both entries.
#[test]
fn the_runner_lists_its_cases_once_and_gives_each_its_outcome() {
    let scratch = Scratch::new("quint-cases");
    let cases = [
        case("a-safe", "a", r#""invariant": "Safe""#),
        case("a-live", "a", r#""invariant": "", "temporal": "Live""#),
        case("a-typed", "a", r#""command": "typecheck""#),
        case("a-twice", "a", r#""invariant": "First""#),
        case(
            "a-twice",
            "a",
            r#""invariant": "Last", "expected": "violation""#,
        ),
    ];
    let runner = listing(&scratch, &format!("[{}]", cases.join(", ")));
    assert!(starts(&scratch).is_empty(), "no read, no start");
    let mut outcomes: Vec<_> = runner.outcomes().unwrap().into_iter().collect();
    outcomes.sort();
    let expected = [
        ("a-live", "ok Live"),
        ("a-safe", "ok Safe"),
        ("a-twice", "violation Last"),
        ("a-typed", "ok None"),
    ];
    let expected = expected.map(|(name, outcome)| (name.to_owned(), outcome.to_owned()));
    assert_eq!(outcomes, expected);
    assert_eq!(runner.cases().unwrap().len(), 5);
    let words = format!(
        "bounded-start --seconds {} --bytes {} -- quint-check cases",
        LISTING.seconds(),
        LISTING.bytes()
    );
    assert_eq!(starts(&scratch), [words]);
    assert_eq!((LISTING.seconds(), LISTING.bytes()), (300, 1 << 29));
}

/// A passing case keeps the texts it checks: a `tlc` or `simulate` case that expects `ok` and
/// applies no mutation. A case that expects a violation, applies a mutation or runs another
/// command keeps none.
#[test]
fn a_case_keeps_its_texts_where_it_passes_on_the_committed_model() {
    let scratch = Scratch::new("quint-cases");
    let texts = r#""extra": "  val x = y\n", "inputs": {"a.qnt": "module a {}\n"}, "module": "m""#;
    let cases = [
        case("kept", "a", texts),
        case(
            "simulated",
            "a",
            &format!(r#""command": "simulate", {texts}"#),
        ),
        case(
            "violated",
            "a",
            &format!(r#""expected": "violation", {texts}"#),
        ),
        case(
            "mutated",
            "a",
            &format!(r#""mutations": [["a", "b"]], {texts}"#),
        ),
        case("typed", "a", &format!(r#""command": "typecheck", {texts}"#)),
    ];
    let runner = listing(&scratch, &format!("[{}]", cases.join(", ")));
    let kept: Vec<_> = runner
        .cases()
        .unwrap()
        .iter()
        .map(|case| (case.name.as_str(), case.passing.is_some()))
        .collect();
    let expected = [
        ("kept", true),
        ("simulated", true),
        ("violated", false),
        ("mutated", false),
        ("typed", false),
    ];
    assert_eq!(kept, expected);
    let passing = runner.cases().unwrap()[0].passing.as_ref().unwrap();
    assert_eq!(passing.extra, "  val x = y\n");
    assert_eq!(
        passing.inputs,
        [("a.qnt".to_owned(), "module a {}\n".to_owned())]
    );
    assert_eq!(passing.module.as_deref(), Some("m"));
}

/// An output that is no array of cases, and a case that lacks a member or holds it as another
/// kind, ends the listing as a crash that names the command and the reason. A start that fails
/// is the start's own crash.
#[test]
fn an_output_that_lists_no_cases_is_a_crash() {
    let head = "Crash: quint-check cases printed no list of cases: ";
    let rows = [
        ("{}", "it holds no JSON array"),
        ("[7]", "a case is no object"),
        (r#"[{"name": "a"}]"#, "a case holds no mutations"),
        (
            &case("a", "a", r#""command": 7"#),
            "a case's command is no text",
        ),
        (
            &case("a", "a", r#""inputs": {"a.qnt": 7}"#),
            "a case's inputs hold a value that is no text",
        ),
    ];
    for (cases, reason) in rows {
        let scratch = Scratch::new("quint-cases");
        let cases = if cases.starts_with('{') && cases.len() > 2 {
            format!("[{cases}]")
        } else {
            cases.to_owned()
        };
        let fault = listing(&scratch, &cases).cases().err().expect(reason);
        assert_eq!(fault.to_string(), format!("{head}{reason}"), "{cases}");
    }
    let scratch = Scratch::new("quint-cases");
    let failing = Runner::new(stand_in(&scratch, "echo refused >&2; exit 2\n"));
    assert_eq!(
        failing.cases().err().expect("a crash").to_string(),
        "Crash: quint-check cases ended with exit 2 and standard error 'refused\\n'"
    );
}
