//! For a healthy run, `judge` reports the bounds of every case of the profile and lists the fixture's
//! one unreached span, and the receipt binds the report `judge` wrote. `derive` judges evidence moved
//! off the lane's host alike, and the host's own resolution of the recorded paths refuses the moved
//! evidence.

use std::fs;
use std::os::unix::fs::symlink;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;

use super::fixture::{
    Fixture, JAR, REPORT_END, checkout, completes, copied, get, int, killed, member, object,
    parsed, put, ran, text, texts,
};

/// `unreached` is the span report of the healthy fixture: only `put` lists line 2 of
/// `tla/Lifecycle.tla`, which opens a comment, under `CBegin` with the count 0.
fn unreached() -> Value {
    object(vec![
        ("tla/Recovery.tla", Value::Array(Vec::new())),
        ("tla/Identity.tla", Value::Array(Vec::new())),
        (
            "tla/Lifecycle.tla",
            Value::Array(vec![object(vec![
                ("section", text("CBegin")),
                ("at", text("2:1-2:3")),
                ("text", text("(*")),
            ])]),
        ),
    ])
}

/// `read_counts` is the healthy fixture's `unreached_read` over `models`. `cases` counts the completing
/// `pr` cases without a mutation that target one of `models`; `span_lines` counts one line for each
/// action of such a case's `coverage`, or for its `Tick`, and one more for `put`'s unreached span.
fn read_counts(models: &[&str]) -> Value {
    let read: Vec<_> = checkout()
        .tier("pr")
        .into_iter()
        .filter(|case| models.contains(&case.target.as_str()))
        .filter(|case| completes(case) && case.mutation.is_none())
        .collect();
    let lines: usize = read
        .iter()
        .map(|case| case.coverage.len().max(1) + usize::from(case.name == "put"))
        .sum();
    object(vec![
        ("cases", int(read.len() as u64)),
        ("span_lines", int(lines as u64)),
    ])
}

const SPAN_MODELS: [&str; 3] = ["Recovery.tla", "Lifecycle.tla", "Identity.tla"];
const SPAN_REFUSAL: &str =
    "identity: span Identity 9999:1-9999:2 lies outside the text of tla/Identity.tla";

fn sorted(value: &Value) -> String {
    json::line_sorted(value)
}

/// A kill case's bounds name its passing baseline and the actions that reach its mutation, among them
/// the action its log steps through. Only kill cases' bounds hold `baseline` and `mutated`.
fn assert_bounds(bounds: &Value) {
    let checkout = checkout();
    let mut kills = 0;
    for case in checkout.tier("pr") {
        let held = member(bounds, &case.name);
        let distinct = if completes(case) {
            checkout.pinned(&case.name)
        } else {
            7
        };
        assert_eq!(member(held, "distinct"), &int(distinct), "{}", case.name);
        assert_eq!(member(held, "seconds"), &Value::Float(1.0), "{}", case.name);
        assert_eq!(
            member(held, "liveness"),
            &Value::Bool(case.liveness),
            "{}",
            case.name
        );
        if killed(case) {
            kills += 1;
            assert!(matches!(member(held, "baseline"), Value::String(_)));
            let Value::Array(mutated) = member(held, "mutated") else {
                panic!("{}'s mutated actions are a list", case.name);
            };
            assert!(
                mutated.contains(&text(checkout.step(&case.name))),
                "{}",
                case.name
            );
        } else {
            assert_eq!(
                (get(held, "baseline"), get(held, "mutated")),
                (None, None),
                "{}",
                case.name
            );
        }
    }
    assert_eq!(kills, 110);
    let basis = |name: &str| {
        let held = member(bounds, name);
        (
            member(held, "baseline").clone(),
            member(held, "mutated").clone(),
        )
    };
    let (baseline, mutated) = basis("publish-missing-range");
    assert_eq!(baseline, text("put"));
    let Value::Array(actions) = &mutated else {
        panic!("a list");
    };
    assert!(actions.contains(&text("OPublish")));
    assert!(!actions.contains(&text("Next")) && !actions.contains(&text("Spec")));
    for (name, baseline, mutated) in [
        (
            "admit-over-share",
            "identity-share-of-one",
            &["Admit", "Refuse"][..],
        ),
        (
            "admit-over-put-cap",
            "identity-put-caps",
            &["Admit", "Refuse"],
        ),
        (
            "admit-over-peer-put-cap",
            "identity-peer-put-cap",
            &["Admit", "Refuse"],
        ),
        ("replay-without-watermark", "identity", &["Replay"]),
        (
            "replay-without-epoch",
            "identity",
            &["Conflict", "Replay", "UnknownAnswer"],
        ),
        ("result-after-replacement", "identity", &["End"]),
    ] {
        assert_eq!(basis(name), (text(baseline), texts(mutated)), "{name}");
    }
}

/// The healthy `pr` run exits 0 with an empty standard error. The report credits every `pr` case with
/// its bounds and lists the one unreached span; the receipt records the executed case names in order,
/// binds the digest of the `report.json` `judge` wrote, and carries the lane's pins as its provenance.
#[test]
fn a_complete_pr_run_is_credited_with_every_case_s_bounds() {
    let mut fixture = Fixture::new();
    let judged = fixture.judge();
    let (report, receipt) = (&judged.report, &judged.receipt);
    assert_eq!(
        (judged.ran.code, judged.ran.err()),
        (Some(0), String::new())
    );
    assert_eq!(
        (member(report, "code"), member(report, "reason")),
        (&int(0), &Value::Null)
    );
    assert_eq!(
        (member(report, "verdict"), member(report, "credited")),
        (&text("credited"), &Value::Bool(true))
    );
    let names = checkout().names("pr");
    let listed: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(member(receipt, "executed"), &texts(&listed));
    assert_eq!(member(receipt, "executions"), &int(names.len() as u64));
    for (key, value) in [
        ("job", "tlc"),
        ("module", "pr"),
        ("completion", "completed"),
        ("revision", super::fixture::REVISION),
    ] {
        assert_eq!(member(receipt, key), &text(value), "{key}");
    }
    let bounds = member(member(receipt, "bounds"), "cases");
    assert_eq!(sorted(member(report, "cases")), sorted(bounds));
    assert_bounds(bounds);
    assert_eq!(sorted(member(report, "unreached")), sorted(&unreached()));
    assert_eq!(
        sorted(member(report, "unreached_read")),
        sorted(&read_counts(&SPAN_MODELS))
    );
    let inputs = member(receipt, "inputs");
    for name in ["report.json", "identity.json", "tlc.argv", "results.json"] {
        let bytes = fs::read(fixture.evidence.join(name)).expect("the evidence file reads");
        assert_eq!(member(inputs, name), &text(&hexdigest(&bytes)), "{name}");
    }
    for name in kestrike_tools::judges::files("tla_check").expect("runner is enrolled") {
        let path = format!("crates/kestrike-tools/{name}");
        let bytes = fs::read(checkout().top.join(&path)).expect("the runner source reads");
        assert_eq!(member(inputs, &path), &text(&hexdigest(&bytes)), "{path}");
    }
    assert_eq!(
        member(member(receipt, "tool"), "provenance"),
        &texts(&["- tla2tools.jar"])
    );
}

/// A `scheduled` run includes the `pr` cases. When the results hold only the scheduled tier's cases,
/// `judge` refuses the run with code 2 and names the first missing `pr` case.
#[test]
fn a_scheduled_run_judges_the_pr_cases_and_is_refused_without_them() {
    let mut fixture = Fixture::new();
    fixture.scheduled();
    let judged = fixture.judge();
    assert_eq!(member(&judged.report, "code"), &int(0), "{}", judged.ran);
    let mut names = checkout().names("pr");
    names.extend(checkout().names("scheduled"));
    names.sort();
    let listed: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(
        (
            member(&judged.receipt, "module"),
            member(&judged.receipt, "executed")
        ),
        (&text("scheduled"), &texts(&listed))
    );
    let scheduled = checkout().names("scheduled");
    fixture.results.retain(|(name, _)| scheduled.contains(name));
    let first = &checkout().names("pr")[0];
    fixture.refused(2, &format!("miss ['{first}'"));
}

/// `derive` on a copy of the credited evidence under another directory prints the report and the
/// receipt `judge` wrote. It refuses a recorded jar in another directory or of another name, an output
/// directory of another name, and an output line that names another directory. `judge` on the copy
/// resolves the recorded output to the original evidence and refuses the command, and `judge` on the
/// original evidence refuses an output line that names another directory.
#[test]
fn evidence_moved_off_the_lane_is_judged_alike_only_away_from_its_host() {
    let mut fixture = Fixture::new();
    let judged = fixture.judge();
    assert_eq!(member(&judged.report, "code"), &int(0), "{}", judged.ran);
    let moved = fixture.scratch("moved").join("evidence-tlc-7-1");
    copied(&fixture.evidence, &moved);
    let derived = |fixture: &Fixture| {
        let saved = ["report.json", "receipt.json"]
            .map(|name| fs::read(moved.join(name)).expect("the saved document reads"));
        let ran = ran(&mut fixture.command(&fixture.words_at("derive", &moved)));
        assert_eq!(ran.code, Some(0), "{ran}");
        for (name, bytes) in ["report.json", "receipt.json"].iter().zip(&saved) {
            let after = fs::read(moved.join(name)).expect("the saved document reads");
            assert_eq!(&after, bytes, "{name}");
        }
        parsed(&ran.stdout)
    };
    let pair = derived(&fixture);
    assert_eq!(sorted(member(&pair, "report")), sorted(&judged.report));
    assert_eq!(sorted(member(&pair, "receipt")), sorted(&judged.receipt));
    let argv: Vec<String> = fs::read_to_string(moved.join("tlc.argv"))
        .expect("tlc.argv reads")
        .lines()
        .map(str::to_owned)
        .collect();
    let output = std::path::Path::new(&argv[10]);
    for (position, value) in [
        (4, "/gone/link/tla2tools.jar".to_owned()),
        (4, "/opt/tlc/other.jar".to_owned()),
        (10, output.with_file_name("out").display().to_string()),
    ] {
        let mut changed = argv.clone();
        changed[position] = value;
        fs::write(moved.join("tlc.argv"), changed.join("\n") + "\n").expect("tlc.argv writes");
        let report = member(&derived(&fixture), "report").clone();
        let reason = kestrike_tools::python::str_of(member(&report, "reason")).to_string();
        assert_eq!(member(&report, "code"), &int(2), "{reason}");
        assert!(
            reason.contains("not bash scripts/tool.sh tla-check"),
            "{reason}"
        );
    }
    fs::write(moved.join("tlc.argv"), argv.join("\n") + "\n").expect("tlc.argv writes");
    let printed = fs::read_to_string(moved.join("tlc.txt")).expect("tlc.txt reads");
    let elsewhere = printed.replacen(
        &format!("Evidence: {}", argv[10]),
        "Evidence: /elsewhere/tlc",
        1,
    );
    fs::write(moved.join("tlc.txt"), elsewhere).expect("tlc.txt writes");
    let report = member(&derived(&fixture), "report").clone();
    let reason = kestrike_tools::python::str_of(member(&report, "reason")).to_string();
    assert!(reason.contains("the runner's output names"), "{reason}");
    fs::write(moved.join("tlc.txt"), printed).expect("tlc.txt writes");
    let mut on_host = fixture.command(&fixture.words_at("judge", &moved));
    let ran = ran(&mut on_host);
    let report = super::fixture::read(&moved.join("report.json"));
    let reason = kestrike_tools::python::str_of(member(&report, "reason")).to_string();
    assert_eq!(
        (ran.code, member(&report, "code")),
        (Some(2), &int(2)),
        "{reason}"
    );
    assert!(
        reason.contains("not bash scripts/tool.sh tla-check"),
        "{reason}"
    );
    fixture.write();
    let own = fs::read_to_string(fixture.evidence.join("tlc.txt")).expect("tlc.txt reads");
    let named = own.replacen("Evidence: ", "Evidence: /elsewhere", 1);
    fs::write(fixture.evidence.join("tlc.txt"), named).expect("tlc.txt writes");
    fixture.judged().refused(2, "the runner's output names");
}

/// `credited` asserts exit 0 with an empty standard error, a report of code 0 with a null reason, and a
/// receipt that lists every `pr` case as executed.
fn credited(judged: &super::fixture::Judged) {
    assert_eq!(
        (judged.ran.code, judged.ran.err()),
        (Some(0), String::new())
    );
    assert_eq!(
        (
            member(&judged.report, "code"),
            member(&judged.report, "reason")
        ),
        (&int(0), &Value::Null)
    );
    let names = checkout().names("pr");
    let listed: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(member(&judged.receipt, "executed"), &texts(&listed));
    assert_eq!(
        member(&judged.receipt, "executions"),
        &int(names.len() as u64)
    );
}

#[test]
fn a_kill_credits_from_a_step_of_a_later_action_of_its_mutated_set() {
    let mut fixture = Fixture::new();
    assert_eq!(checkout().step("admit-over-share"), "Admit");
    fixture.rewrite("admit-over-share", "tlc.log", |log| {
        assert!(log.contains("State 2: <Admit("), "{log}");
        log.replacen("State 2: <Admit(", "State 2: <Refuse(", 1)
    });
    let log = fixture.log("admit-over-share", "tlc.log");
    assert!(
        !log.contains("<Admit(") && log.contains("<Refuse("),
        "{log}"
    );
    credited(&fixture.judge());
}

/// The span report runs behind the credit decision, so a span it refuses changes one model's member of
/// `unreached` and leaves the run credited.
#[test]
fn a_refused_span_read_leaves_the_run_credited() {
    let mut fixture = Fixture::new();
    let past = "  line 9999, col 1 to line 9999, col 2 of module Identity: 0\n";
    fixture.rewrite("identity", "tlc.log", |log| {
        assert!(log.contains(REPORT_END), "{log}");
        log.replacen(REPORT_END, &format!("{past}{REPORT_END}"), 1)
    });
    let judged = fixture.judge();
    credited(&judged);
    let mut wanted = unreached();
    put(&mut wanted, "tla/Identity.tla", text(SPAN_REFUSAL));
    let report = &judged.report;
    assert_eq!(sorted(member(report, "unreached")), sorted(&wanted));
    let others = ["Recovery.tla", "Lifecycle.tla"];
    assert_eq!(
        sorted(member(report, "unreached_read")),
        sorted(&read_counts(&others))
    );
}

#[test]
fn the_host_credits_recorded_paths_that_resolve_to_the_judged_ones() {
    let mut fixture = Fixture::new();
    let linked = fixture.scratch("linked.jar");
    symlink(JAR, &linked).expect("the jar's link is made");
    let alias = fixture.scratch("alias");
    symlink(&fixture.evidence, &alias).expect("the evidence's link is made");
    let named = |fixture: &mut Fixture, at: usize, path: &std::path::Path| {
        let argv = fixture
            .argv
            .as_mut()
            .expect("the fixture records a command");
        argv[at] = path.to_str().expect("UTF-8").to_owned();
    };
    named(&mut fixture, 4, &linked);
    named(&mut fixture, 10, &alias.join("tlc"));
    credited(&fixture.judge());
    let other = fixture.scratch("other.jar");
    symlink("/opt/tlc/other.jar", &other).expect("the other jar's link is made");
    named(&mut fixture, 4, &other);
    fixture.refused(2, "the lane ran");
}

/// On the host an output named with two leading slashes, through a link's target or as written,
/// resolves to the evidence's `tlc`. The host credits that run and refuses a run whose output
/// resolves elsewhere.
#[test]
fn the_host_credits_an_output_spelled_with_two_leading_slashes() {
    let mut fixture = Fixture::new();
    let output = fixture.evidence.join("tlc");
    let twice = format!("/{}", output.to_str().expect("UTF-8"));
    let linked = fixture.scratch("twice");
    symlink(&twice, &linked).expect("the output's link is made");
    let mut named = |path: &str| {
        let argv = fixture
            .argv
            .as_mut()
            .expect("the fixture records a command");
        argv[kestrike_tools::judge_tlc::OUTPUT] = path.to_owned();
        fixture.judge()
    };
    credited(&named(linked.to_str().expect("UTF-8")));
    credited(&named(&twice));
    let elsewhere = fixture.scratch("elsewhere");
    symlink(fixture.scratch("other"), &elsewhere).expect("the other link is made");
    let argv = fixture
        .argv
        .as_mut()
        .expect("the fixture records a command");
    argv[kestrike_tools::judge_tlc::OUTPUT] = elsewhere.to_str().expect("UTF-8").to_owned();
    fixture.refused(2, "the lane ran");
}
