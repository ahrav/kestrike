use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::execute::{Launch, POLL};
use super::super::halt::Halt;
use super::{Runner, Runs};
use crate::genmc::case::tests::{POSITIVE, POSITIVE_GRAPH, declaration, root as top};
use crate::json::{self, Text, Value};
use crate::orderings::check::{GENMC, Models};
use crate::orderings::sources::kernel_texts;
use crate::orderings::sources::tests::{LIB, SPLICE, WRAPPER, fifo};
use crate::orderings::verdicts::tests::Lane;
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::process::tests::{Held, open_record, pid_of, pin_of, released, waitable};
use crate::process_support::Pinned;

thread_local! {
    static DEADLINE: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

/// `lane_evidence` leaves the complete evidence of a positive `join-production` run, as the lane writes
/// it, in the evidence directory the call names, and records the call's deadline.
fn lane_evidence(
    launch: &Launch<'_>,
    env: Option<&[(OsString, OsString)]>,
    deadline: Duration,
    output: &Path,
) {
    assert_eq!(launch.grace, Duration::from_secs(45), "the stop's grace");
    DEADLINE.with(|held| held.set(Some(deadline)));
    std::fs::write(output, "").expect("the lane's output writes");
    let evidence = env
        .and_then(|env| env.iter().find(|(name, _)| name == "EVIDENCE"))
        .map(|(_, value)| PathBuf::from(value))
        .expect("the lane is given its evidence directory");
    Lane::new(POSITIVE, POSITIVE_GRAPH, "0").write(&evidence, &declaration());
}

/// The lane call's stand-in that leaves a positive case's evidence and reports the deadline.
fn expired(
    launch: &Launch<'_>,
    _: &[OsString],
    _: &Path,
    env: Option<&[(OsString, OsString)]>,
    deadline: Duration,
    output: &Path,
) -> Result<(Option<i32>, f64), Halt> {
    lane_evidence(launch, env, deadline, output);
    Ok((None, 1.0))
}

/// The lane call's stand-in that leaves the same evidence and reports the lane's exit 0.
fn finished(
    launch: &Launch<'_>,
    _: &[OsString],
    _: &Path,
    env: Option<&[(OsString, OsString)]>,
    deadline: Duration,
    output: &Path,
) -> Result<(Option<i32>, f64), Halt> {
    lane_evidence(launch, env, deadline, output);
    Ok((Some(0), 1.0))
}

/// `standing` is a runner over this checkout as its copy, with the declaration `change` gives, the run's
/// pins, an evidence directory under `scratch` and `execute` for each test's run.
fn standing<'l>(
    scratch: &Scratch,
    launch: &'l Launch<'l>,
    execute: super::Execute,
    change: impl FnOnce(&mut Value),
) -> Runner<'l> {
    let top = top();
    let mut declared = declaration();
    let Value::Object(object) = &declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::String(package)) = object.get("package") else {
        panic!("the declaration names its package");
    };
    let kernels = kernel_texts(&top.join(package.to_string()), &top).expect("the kernels read");
    change(&mut declared);
    let pins = [
        ("STABLE", "1.99.0"),
        ("NIGHTLY", "nightly-2026-07-27"),
        ("LOOM", "0.7.2"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .into();
    let evidence = scratch.0.join("evidence");
    std::fs::create_dir(&evidence).expect("made");
    Runner {
        work: scratch.0.clone(),
        copy: top,
        evidence,
        revision: "0".repeat(40),
        pins,
        environ: Vec::new(),
        launch,
        execute,
        serial: 0,
        rebuilt: None,
        declared,
        kernels,
        models: std::cell::RefCell::new(BTreeMap::new()),
        first: BTreeMap::new(),
    }
}

/// A lane call past its deadline gives every case of the call no verdict, whatever a case's own output
/// and exit, and each result keeps the exit the lane recorded for its case: the complete evidence of a
/// positive `join-production` that a finished call judges survived. The call's deadline is each case's
/// share of 1,200 seconds plus the lane's setup of 2,700, and its stop's grace the run's 45 seconds.
#[test]
fn a_genmc_lane_past_its_deadline_gives_no_verdict_for_every_case() {
    let field = |result: &Value, key: &str| match result {
        Value::Object(result) => result.get(key).cloned().expect("a member"),
        _ => panic!("a result is an object"),
    };
    let cases = [
        Text::from("join-production"),
        Text::from("credit-seq-empty"),
    ];
    let control = Scratch::new("weaken-lane-finished");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = standing(&control, &launch, finished, |_| {});
    let mut runs: Runs = BTreeMap::new();
    let judged = runner
        .genmc(
            &cases[..1],
            &Value::Null,
            Some(&Text::from("row00")),
            &mut runs,
        )
        .expect("the lane is judged");
    assert_eq!(
        field(&judged[0], "result"),
        Value::String(Text::from("survived")),
        "{judged:?}"
    );
    assert_eq!(
        DEADLINE.with(std::cell::Cell::get),
        Some(Duration::from_secs(3900)),
        "one fresh case"
    );
    let scratch = Scratch::new("weaken-lane-deadline");
    let mut runner = standing(&scratch, &launch, expired, |_| {});
    let mut runs: Runs = BTreeMap::new();
    let results = runner
        .genmc(&cases, &Value::Null, Some(&Text::from("row00")), &mut runs)
        .expect("the lane is judged");
    let deadline = DEADLINE.with(std::cell::Cell::get);
    assert_eq!(deadline, Some(Duration::from_secs(5100)), "two fresh cases");
    assert_eq!(POLL, Duration::from_millis(50));
    for result in &results {
        assert_eq!(field(result, "lane_exit"), Value::Null);
        assert_eq!(
            field(result, "result"),
            Value::String(Text::from("no verdict"))
        );
        assert_eq!(
            field(result, "reason"),
            Value::String(Text::from("the lane passed its deadline"))
        );
    }
    assert_eq!(results.len(), 2);
    assert_eq!(
        field(&results[0], "exit"),
        json::parse("0").expect("parses")
    );
}

/// How the `spelled` stand-in writes a lane call's cases: the cases whose graph option names the evidence
/// directory through the link `here`, the cases whose manifest names the checkout through the link
/// `checkout`, the case whose graph option names the evidence directory under the root `//`, the case
/// whose exit file holds no number, the case whose intrinsics are no UTF-8, the case whose output counts
/// its executions past the digit limit, and the case whose output file the lane leaves out.
#[derive(Clone, Copy)]
struct Spelling {
    graph: &'static [&'static str],
    checkout: &'static [&'static str],
    doubled: Option<&'static str>,
    unexited: Option<&'static str>,
    unread: Option<&'static str>,
    overflow: Option<&'static str>,
    absent: Option<&'static str>,
}

const PLAIN: Spelling = Spelling {
    graph: &[],
    checkout: &[],
    doubled: None,
    unexited: None,
    unread: None,
    overflow: None,
    absent: None,
};

thread_local! {
    static SPELLING: std::cell::Cell<Spelling> = const { std::cell::Cell::new(PLAIN) };
}

/// The lane call's stand-in that leaves a positive run's evidence for each case its command names, as
/// `SPELLING` says, and reports the lane's exit 0.
fn spelled(
    _: &Launch<'_>,
    argv: &[OsString],
    _: &Path,
    env: Option<&[(OsString, OsString)]>,
    _: Duration,
    output: &Path,
) -> Result<(Option<i32>, f64), Halt> {
    std::fs::write(output, "").expect("the lane's output writes");
    let evidence = env
        .and_then(|env| env.iter().find(|(name, _)| name == "EVIDENCE"))
        .map(|(_, value)| PathBuf::from(value))
        .expect("the lane is given its evidence directory");
    std::os::unix::fs::symlink(".", evidence.join("here")).expect("the link is made");
    std::os::unix::fs::symlink(top(), evidence.join("checkout")).expect("the link is made");
    let spelling = SPELLING.with(std::cell::Cell::get);
    for case in &argv[4..] {
        let case = case.to_str().expect("a case name is UTF-8");
        let named = |which: &[&str], linked: &str, plain: PathBuf| {
            if which.contains(&case) {
                evidence.join(linked)
            } else {
                plain
            }
        };
        let graph = if spelling.doubled == Some(case) {
            PathBuf::from(format!("/{}", evidence.display()))
        } else {
            named(spelling.graph, "here", evidence.clone())
        };
        let code = if spelling.unexited == Some(case) {
            "x"
        } else {
            "0"
        };
        Lane::new(POSITIVE, POSITIVE_GRAPH, code)
            .of(case)
            .write_under(
                &evidence,
                &declaration(),
                &graph,
                &named(spelling.checkout, "checkout", top()),
            );
        if spelling.unread == Some(case) {
            std::fs::write(evidence.join(format!("genmc-{case}.intrinsics")), b"\xff")
                .expect("the intrinsics write");
        }
        if spelling.overflow == Some(case) {
            let count = format!(
                "Number of complete executions explored: {}",
                "9".repeat(5000)
            );
            let text = POSITIVE.replace("Number of complete executions explored: 3", &count);
            std::fs::write(evidence.join(format!("genmc-{case}.txt")), text)
                .expect("the output writes");
        }
        if spelling.absent == Some(case) {
            std::fs::remove_file(evidence.join(format!("genmc-{case}.txt")))
                .expect("the output is removed");
        }
    }
    Ok((Some(0), 1.0))
}

/// The cases of one lane call's evidence directory are held to the roots of the first case with roots: a
/// case whose roots differ from them gets no verdict and no executions, also where it has no exit code,
/// and the cases before and behind it keep theirs, as every case does where all are spelled alike. In
/// each row but one the first case is spelled plainly and a later one names its graph directory or its
/// checkout through a link; where the lane left no output for the first case, the linked case behind it
/// gives the roots and the plain one is refused. A graph directory written under `//` gives other roots
/// than the same one under `/`. Two later cases under other roots, the same or each its own, both get
/// no verdict. A first case with no exit code gives the roots too, and a case the lane left no output
/// for gives none and keeps its own reason, first or between two cases with roots.
///
/// The runner holds a directory's first roots for each later call of `genmc`: in every row a later call
/// that names the middle case alone, and one that names the last two cases, give each case the result
/// the first call gave it, so a call that starts with a refused case refuses it again. A case of an
/// earlier lane call is held to its own call's roots alone, and the first case of a lane call that
/// starts in a later call of `genmc` gives that call's directory its roots, a linked case included,
/// which each later call then holds the directory's cases to.
///
/// A later call of `genmc` still refuses a case that an earlier call refused for its roots, even after
/// its recorded command names the first roots. For a case an earlier call judged, a recorded graph
/// option changed to a path through a link makes the next call refuse the case, and restoring the plain
/// path lets the next call judge it again.
///
/// The roots' refusal comes ahead of a case's judgment: a linked case whose intrinsics file is no UTF-8,
/// or whose output counts its executions past the digit limit, gets the roots' refusal between two
/// cases that keep their verdicts, while the same case under the first roots halts the run with the
/// judgment's error.
#[test]
fn a_case_under_other_roots_than_its_lane_calls_first_gets_no_verdict() {
    let fields = |result: &Value| match result {
        Value::Object(result) => (
            match result.get("result") {
                Some(Value::String(verdict)) => verdict.to_string(),
                other => panic!("a verdict, not {other:?}"),
            },
            match result.get("reason") {
                Some(Value::String(reason)) => reason.to_string(),
                other => panic!("a reason, not {other:?}"),
            },
            result.get("executions").cloned().expect("a count"),
        ),
        _ => panic!("a result is an object"),
    };
    let survived = |_: &str| {
        (
            "survived".to_owned(),
            "judge_case accepts the positive declaration".to_owned(),
            json::parse("3").expect("parses"),
        )
    };
    let moved = |case: &str| {
        (
            "no verdict".to_owned(),
            format!(
                "the lane's build or command is not the declared one: {case} ran under another \
                 evidence directory or checkout than the cases before it"
            ),
            Value::Null,
        )
    };
    let unexited = |_: &str| {
        (
            "no verdict".to_owned(),
            "no exit code".to_owned(),
            Value::Null,
        )
    };
    let absent = |_: &str| {
        (
            "no verdict".to_owned(),
            "the lane left no output".to_owned(),
            Value::Null,
        )
    };
    type Wanted = fn(&str) -> (String, String, Value);
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let row = Text::from("row00");
    let three = ["join-production", "credit-seq-empty", "terminal-own"];
    let judged = |runner: &mut Runner<'_>, runs: &mut Runs, cases: &[&str], spelling: Spelling| {
        SPELLING.with(|held| held.set(spelling));
        let cases: Vec<Text> = cases.iter().map(|&case| Text::from(case)).collect();
        runner.genmc(&cases, &Value::Null, Some(&row), runs)
    };
    let check = |label: &str, spelling: Spelling, wanted: [Wanted; 3]| {
        let scratch = Scratch::new(label);
        let mut runner = standing(&scratch, &launch, spelled, |_| {});
        let mut runs: Runs = BTreeMap::new();
        let results = judged(&mut runner, &mut runs, &three, spelling).expect("the lane is judged");
        let got: Vec<_> = results.iter().map(fields).collect();
        let wanted: Vec<_> = three
            .iter()
            .zip(wanted)
            .map(|(case, wanted)| wanted(case))
            .collect();
        assert_eq!(got, wanted, "{label}");
        for later in [&three[1..2], &three[1..]] {
            let again =
                judged(&mut runner, &mut runs, later, PLAIN).expect("the cases are judged again");
            let got: Vec<_> = again.iter().map(fields).collect();
            let count = later.len();
            assert_eq!(got, wanted[1..=count], "{label}: a later call of {count}");
        }
    };
    let middle = Some("credit-seq-empty");
    let linked: &[&str] = &["credit-seq-empty"];
    let last: &[&str] = &["terminal-own"];
    let both: &[&str] = &["credit-seq-empty", "terminal-own"];
    #[rustfmt::skip]
    let rows: [(&str, Spelling, [Wanted; 3]); 12] = [
        ("weaken-roots-plain", PLAIN, [survived, survived, survived]),
        ("weaken-roots-graph", Spelling { graph: linked, ..PLAIN }, [survived, moved, survived]),
        ("weaken-roots-checkout", Spelling { checkout: linked, ..PLAIN }, [survived, moved, survived]),
        ("weaken-roots-doubled", Spelling { doubled: middle, ..PLAIN }, [survived, moved, survived]),
        ("weaken-roots-twice", Spelling { graph: both, ..PLAIN }, [survived, moved, moved]),
        ("weaken-roots-two-others", Spelling { graph: linked, checkout: last, ..PLAIN }, [survived, moved, moved]),
        ("weaken-roots-unexited", Spelling { unexited: middle, ..PLAIN }, [survived, unexited, survived]),
        ("weaken-roots-unexited-graph", Spelling { graph: linked, unexited: middle, ..PLAIN }, [survived, moved, survived]),
        ("weaken-roots-first-unexited", Spelling { graph: linked, unexited: Some("join-production"), ..PLAIN },
         [unexited, moved, survived]),
        ("weaken-roots-first-unexited-checkout", Spelling { checkout: linked, unexited: Some("join-production"), ..PLAIN },
         [unexited, moved, survived]),
        ("weaken-roots-first-absent", Spelling { graph: linked, absent: Some("join-production"), ..PLAIN },
         [absent, survived, moved]),
        ("weaken-roots-middle-absent", Spelling { graph: last, absent: middle, ..PLAIN }, [survived, absent, moved]),
    ];
    for (label, spelling, wanted) in rows {
        check(label, spelling, wanted);
    }
    let scratch = Scratch::new("weaken-roots-calls");
    let mut runner = standing(&scratch, &launch, spelled, |_| {});
    let mut runs: Runs = BTreeMap::new();
    let graph = Spelling {
        graph: linked,
        ..PLAIN
    };
    judged(&mut runner, &mut runs, &three, graph).expect("the lane is judged");
    let again = judged(&mut runner, &mut runs, &three[1..], PLAIN).expect("the cases are judged");
    let got: Vec<_> = again.iter().map(fields).collect();
    assert_eq!(
        got,
        vec![moved("credit-seq-empty"), survived("")],
        "a later call"
    );
    let later = ["join-production", "credit-seq-pool1", "credit-seq-empty"];
    let other = judged(&mut runner, &mut runs, &later, PLAIN).expect("the second lane is judged");
    let got: Vec<_> = other.iter().map(fields).collect();
    #[rustfmt::skip]
    assert_eq!(got, vec![survived(""), survived(""), moved("credit-seq-empty")], "two lane calls");
    let unjudged = [
        "credit-fenced-empty",
        "credit-seq-empty",
        "credit-fenced-pool1",
        "join-production",
    ];
    let fenced = Spelling {
        graph: &["credit-fenced-empty"],
        ..PLAIN
    };
    let fresh =
        judged(&mut runner, &mut runs, &unjudged, fenced).expect("the third lane is judged");
    let got: Vec<_> = fresh.iter().map(fields).collect();
    let wanted = vec![
        survived(""),
        moved("credit-seq-empty"),
        moved("credit-fenced-pool1"),
        survived(""),
    ];
    assert_eq!(got, wanted, "a lane call no call has judged");
    let held = ["credit-fenced-pool1", "credit-fenced-empty"];
    let held = judged(&mut runner, &mut runs, &held, PLAIN).expect("the cases are judged");
    let got: Vec<_> = held.iter().map(fields).collect();
    assert_eq!(
        got,
        vec![moved("credit-fenced-pool1"), survived("")],
        "the later call's roots, held"
    );
    let rewrite = |runs: &Runs, case: &'static str, linked: bool| {
        let evidence = runs[&("genmc", Text::from(case))].evidence.clone();
        let graph = if linked {
            evidence.join("here")
        } else {
            evidence.clone()
        };
        Lane::new(POSITIVE, POSITIVE_GRAPH, "0")
            .of(case)
            .write_under(&evidence, &declaration(), &graph, &top());
    };
    let refused = Scratch::new("weaken-roots-rewritten-refused");
    let mut runner = standing(&refused, &launch, spelled, |_| {});
    let mut runs: Runs = BTreeMap::new();
    let wanted = [survived(""), moved("credit-seq-empty"), survived("")];
    let first = judged(&mut runner, &mut runs, &three, graph).expect("the lane is judged");
    assert_eq!(first.iter().map(fields).collect::<Vec<_>>(), wanted);
    rewrite(&runs, "credit-seq-empty", false);
    let again = judged(&mut runner, &mut runs, &three, PLAIN).expect("the cases are judged");
    let got: Vec<_> = again.iter().map(fields).collect();
    assert_eq!(got, wanted, "a refused case's command written again");
    let rewritten = Scratch::new("weaken-roots-rewritten");
    let mut runner = standing(&rewritten, &launch, spelled, |_| {});
    let mut runs: Runs = BTreeMap::new();
    let all = [survived(""), survived(""), survived("")];
    let first = judged(&mut runner, &mut runs, &three, PLAIN).expect("the lane is judged");
    assert_eq!(first.iter().map(fields).collect::<Vec<_>>(), all);
    for (linked, wanted) in [
        (true, [moved("join-production"), survived(""), survived("")]),
        (false, all.clone()),
    ] {
        rewrite(&runs, "join-production", linked);
        let again = judged(&mut runner, &mut runs, &three, PLAIN).expect("the cases are judged");
        let got: Vec<_> = again.iter().map(fields).collect();
        assert_eq!(
            got, wanted,
            "an admitted case's command written again, linked: {linked}"
        );
    }
    #[rustfmt::skip]
    let failing: [(&str, Spelling, [Wanted; 3]); 2] = [
        ("weaken-roots-unread", Spelling { graph: linked, unread: middle, ..PLAIN }, [survived, moved, survived]),
        ("weaken-roots-overflow", Spelling { graph: linked, overflow: middle, ..PLAIN }, [survived, moved, survived]),
    ];
    for (label, spelling, wanted) in failing {
        check(label, spelling, wanted);
    }
    let halted = |label: &str, spelling: Spelling| {
        let scratch = Scratch::new(label);
        let mut runner = standing(&scratch, &launch, spelled, |_| {});
        let mut runs: Runs = BTreeMap::new();
        match judged(&mut runner, &mut runs, &three, spelling) {
            Err(Halt::Failed(message)) => message,
            other => panic!("{label}: a failed step, not {other:?}"),
        }
    };
    assert_eq!(
        halted(
            "weaken-roots-unread-plain",
            Spelling {
                unread: middle,
                ..PLAIN
            }
        ),
        "invalid utf-8 sequence of 1 bytes from index 0"
    );
    let overflowed = halted(
        "weaken-roots-overflow-plain",
        Spelling {
            overflow: middle,
            ..PLAIN
        },
    );
    assert_eq!(
        overflowed,
        "a string of 5000 digits passes the limit of 4300 for integer conversion"
    );
}

static PROFILE: std::sync::Mutex<Vec<OsString>> = std::sync::Mutex::new(Vec::new());

/// The lane call's stand-in that records its command line and reports the deadline.
fn recording(
    launch: &Launch<'_>,
    argv: &[OsString],
    cwd: &Path,
    env: Option<&[(OsString, OsString)]>,
    deadline: Duration,
    output: &Path,
) -> Result<(Option<i32>, f64), Halt> {
    *PROFILE.lock().expect("unpoisoned") = argv.to_vec();
    expired(launch, argv, cwd, env, deadline, output)
}

/// The `pr` profile is a set as Python builds one of its JSON value: an object's keys name its cases, so a
/// case that is one of them runs under `pr`.
#[test]
fn a_pr_profile_that_is_an_object_names_its_keys() {
    let scratch = Scratch::new("weaken-profile");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = standing(&scratch, &launch, recording, |declared| {
        let Value::Object(declared) = declared else {
            panic!("the declaration is an object");
        };
        let Some(Value::Object(profiles)) = declared.get_mut("profiles") else {
            panic!("the declaration holds profiles");
        };
        profiles.insert(
            "pr",
            json::parse(r#"{"join-production": 1}"#).expect("parses"),
        );
    });
    let mut runs: Runs = BTreeMap::new();
    runner
        .genmc(
            &[Text::from("join-production")],
            &Value::Null,
            None,
            &mut runs,
        )
        .expect("the lane is judged");
    let argv = PROFILE.lock().expect("unpoisoned").clone();
    assert_eq!(argv[3], "pr", "{argv:?}");
}

/// The `LOOM_` names of a merged configuration's `env` table, sorted; other tables and names stay out.
#[test]
fn the_loom_entries_of_a_configuration_are_its_sorted_loom_names() {
    let parsed = json::parse(
        r#"{"env": {"LOOM_Z": "1", "PATH": "/bin", "LOOM_A": {"value": "2"}}, "build": {"LOOM_B": 1}}"#,
    )
    .expect("parses");
    assert_eq!(
        super::loom_entries(&parsed),
        [Text::from("LOOM_A"), Text::from("LOOM_Z")]
    );
    assert!(super::loom_entries(&json::parse("[]").expect("parses")).is_empty());
}

thread_local! {
    static OUTPUT: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static CODE: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(Some(101)) };
    static CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static NAMED: std::cell::RefCell<Option<OsString>> = const { std::cell::RefCell::new(None) };
}

/// The loom test's stand-in: it writes the thread's [`OUTPUT`] to the output, counts the call and gives
/// the thread's [`CODE`].
fn loom_output(
    _: &Launch<'_>,
    argv: &[OsString],
    _: &Path,
    _: Option<&[(OsString, OsString)]>,
    deadline: Duration,
    output: &Path,
) -> Result<(Option<i32>, f64), Halt> {
    assert_eq!(deadline, Duration::from_secs(3600), "the loom deadline");
    CALLS.with(|calls| calls.set(calls.get() + 1));
    NAMED.with(|named| *named.borrow_mut() = argv.get(7).cloned());
    std::fs::write(output, OUTPUT.with(|text| text.borrow().clone())).expect("written");
    Ok((CODE.with(std::cell::Cell::get), 1.0))
}

const MODEL: &str = "crates/kestrike/src/mod.rs";

/// `modeled` is a runner whose copy under `scratch` holds `model` as the crate's `mod.rs`, with each loom
/// test run by [`loom_output`].
fn modeled<'l>(scratch: &Scratch, launch: &'l Launch<'l>, model: &str) -> Runner<'l> {
    let mut runner = standing(scratch, launch, loom_output, |_| {});
    let copy = scratch.0.join("copy");
    std::fs::create_dir_all(copy.join("crates/kestrike/src")).expect("made");
    std::fs::write(copy.join(MODEL), model).expect("written");
    std::fs::write(copy.join(LIB), SPLICE).expect("written");
    runner.copy = copy;
    runner
}

/// A failed run of `test` whose panic at `line` of the model prints `message`.
fn failed_at(test: &str, line: usize, message: &str) -> String {
    format!(
        "   Compiling kestrike v0.1.0 (copy)\nrunning 1 test\ntest {test} ... FAILED\nthread '{test}' \
         panicked at {MODEL}:{line}:9:\n{message}\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; \
         0 measured; 0 filtered out\n"
    )
}

fn passed(test: &str) -> String {
    format!(
        "   Compiling kestrike v0.1.0 (copy)\nrunning 1 test\ntest {test} ... ok\ntest result: ok. 1 \
         passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
    )
}

fn judged(runner: &mut Runner<'_>, test: &str, failure: &str, output: &str) -> (String, String) {
    entry_judged(runner, &Text::from(test), failure, output).expect("judged")
}

/// `entry_judged` expects exactly one result for a single-test loom entry.
fn entry_judged(
    runner: &mut Runner<'_>,
    test: &Text,
    failure: &str,
    output: &str,
) -> Result<(String, String), Halt> {
    OUTPUT.with(|text| *text.borrow_mut() = output.to_owned());
    let code = if output.contains("test result: ok") {
        0
    } else {
        101
    };
    CODE.with(|held| held.set(Some(code)));
    let mut entry = json::Object::new();
    entry.insert("lane", Value::String(Text::from("loom")));
    entry.insert("tests", Value::Array(vec![Value::String(test.clone())]));
    entry.insert("failure", json::parse(failure).expect("parses"));
    let mut runs: Runs = BTreeMap::new();
    let mut results = Vec::new();
    runner.each(&entry, None, &mut runs, &mut |judged| {
        results.extend(judged);
        Ok(())
    })?;
    let [result] = results.as_slice() else {
        panic!("one test gives one result: {results:?}");
    };
    let member = |key: &str| match result {
        Value::Object(result) => json::line(result.get(key).expect("a member")),
        _ => panic!("a result is an object"),
    };
    Ok((member("result"), member("reason")))
}

const WITH_LITERAL: &str =
    "mod m {\n    fn t() {\n        assert!(held(), \"the record holds\");\n    }\n}\n";

/// A loom failure that is no text but that Python reads as true runs its test first; the judgment then
/// fails with the tool's sentence where the model source holds a message literal, and is made as for no
/// site where it holds none. A failure Python reads as false names no site and fails nothing.
#[test]
fn a_loom_failure_that_is_no_text_fails_after_its_run_where_its_model_holds_a_literal() {
    let scratch = Scratch::new("weaken-failure-type");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = modeled(&scratch, &launch, WITH_LITERAL);
    OUTPUT.with(|text| *text.borrow_mut() = failed_at("m::t", 3, "the record holds"));
    CALLS.with(|calls| calls.set(0));
    let mut runs: Runs = BTreeMap::new();
    let ran = runner.loom(
        &Text::from("m::t"),
        &json::parse("7").expect("parses"),
        None,
        &mut runs,
    );
    match ran {
        Err(Halt::Failed(message)) => assert_eq!(
            message,
            "a loom entry's failure is no text, so no message literal of its model can hold it"
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(CALLS.with(std::cell::Cell::get), 1, "the test ran first");
    assert!(runs.contains_key(&("loom", Text::from("m::t"))));
    let other = "another text or at another assertion";
    for falsy in ["0", "false", "[]", "{}", "\"\"", "null"] {
        let (result, reason) = judged(&mut runner, "m::t", falsy, &failed_at("m::t", 3, "x"));
        assert_eq!(result, "\"no verdict\"", "{falsy}");
        assert_eq!(reason, format!("\"failed with {other}\""), "{falsy}");
    }
    let scratch = Scratch::new("weaken-failure-type-bare");
    let mut bare = modeled(&scratch, &launch, "mod m {\n    fn t() {}\n}\n");
    let (result, _) = judged(&mut bare, "m::t", "7", &passed("m::t"));
    assert_eq!(result, "\"survived\"");
    let (result, reason) = judged(&mut bare, "m::t", "7", &failed_at("m::t", 2, "7"));
    assert_eq!(
        (result.as_str(), reason),
        ("\"no verdict\"", format!("\"failed with {other}\""))
    );
}

/// A loom failure whose text holds a lone surrogate is held by no message literal, so a panic whose
/// message prints the surrogate's escape at the literal's line kills nothing; the six-character escape
/// itself as the failure is held by that literal and kills.
#[test]
fn a_loom_failure_with_a_lone_surrogate_matches_no_literal() {
    let scratch = Scratch::new("weaken-surrogate");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let model = "mod m {\n    fn t() {\n        assert!(held(), r\"\\ud800\");\n    }\n}\n";
    let mut runner = modeled(&scratch, &launch, model);
    let output = failed_at("m::t", 3, "\\ud800");
    let (result, reason) = judged(&mut runner, "m::t", r#""\ud800""#, &output);
    assert_eq!(result, "\"no verdict\"");
    assert_eq!(
        reason,
        "\"failed with another text or at another assertion\""
    );
    let (result, _) = judged(&mut runner, "m::t", r#""\\ud800""#, &output);
    assert_eq!(result, "\"killed\"");
}

#[test]
fn a_model_source_that_is_no_rust_stops_the_run() {
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let output = failed_at("m::t", 3, "m");
    for (space, stopped) in [('\u{a0}', true), (' ', false)] {
        let scratch = Scratch::new("weaken-no-rust");
        let model =
            format!("mod m {{\n    fn t() {{\n        assert!(held(),{space}\"m\");\n    }}\n}}\n");
        let mut runner = modeled(&scratch, &launch, &model);
        let judged = entry_judged(&mut runner, &Text::from("m::t"), r#""m""#, &output);
        match judged {
            Err(Halt::Stop { code: 2, reason }) if stopped => assert_eq!(
                reason.to_string(),
                format!(
                    "{MODEL}:3: {}",
                    crate::rust_tokens::read(&model)
                        .expect_err("U+00A0 is no white space")
                        .reason()
                )
            ),
            Ok((result, _)) if !stopped => assert_eq!(result, "\"killed\""),
            other => panic!("{space:?}: {other:?}"),
        }
    }
}

/// A test the run looked up before any plant keeps the model text of that lookup, so its site is the
/// unplanted line even where a plant moves the assertion: a panic at the moved line gives no verdict and
/// one at the remembered line kills. A test first looked up at its judgment reads the planted text.
#[test]
fn a_model_looked_up_before_the_plant_keeps_its_line_and_a_later_one_reads_the_plant() {
    let scratch = Scratch::new("weaken-models");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let unplanted = "mod m {\n    fn t() {\n        assert!(a(), \"held at the check\");\n    }\n    fn u() {\n        assert!(b(), \"held under the plant\");\n    }\n}\n";
    let mut runner = modeled(&scratch, &launch, unplanted);
    assert!(
        runner
            .model(&Text::from("m::t"))
            .expect("the model stands in the copy")
            .is_some()
    );
    let planted = format!("// a planted line\n{unplanted}");
    std::fs::write(runner.copy.join(MODEL), &planted).expect("written");
    let line = |text: &str, held: &str| {
        text.lines()
            .position(|line| line.contains(held))
            .expect("the assertion stands")
            + 1
    };
    let (before, after) = (
        line(unplanted, "held at the check"),
        line(&planted, "held at the check"),
    );
    assert_eq!(after, before + 1);
    let failure = r#""held at the check""#;
    let moved = failed_at("m::t", after, "held at the check");
    assert_eq!(
        judged(&mut runner, "m::t", failure, &moved),
        (
            "\"no verdict\"".to_owned(),
            "\"failed with another text or at another assertion\"".to_owned()
        )
    );
    let kept = failed_at("m::t", before, "held at the check");
    assert_eq!(judged(&mut runner, "m::t", failure, &kept).0, "\"killed\"");
    let shifted = line(&planted, "held under the plant");
    let later = failed_at("m::u", shifted, "held under the plant");
    assert_eq!(
        judged(&mut runner, "m::u", r#""held under the plant""#, &later).0,
        "\"killed\""
    );
}

/// `held` is the model sources of a check that held each of `tests` to the file `name` with the text
/// `text`.
fn held(tests: &[&Text], name: &str, text: &str) -> Models {
    tests
        .iter()
        .map(|test| ((*test).clone(), (name.to_owned(), text.to_owned())))
        .collect()
}

/// The run remembers the model of each test of every `kill` and `unrun` loom entry of the catalog, the
/// rows the run does not select included, as the check held the test to it, and of no test that only a
/// `survives` entry names, though the models given hold one for it. A test of those entries that the
/// models lack ends the remembering with the refusal of exit 2 that names it.
#[test]
fn the_models_remembered_are_those_of_kill_and_unrun_loom_entries() {
    let scratch = Scratch::new("weaken-remembered");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let catalog = r#"{"rows": [
        {"id": "a", "kill": [{"lane": "loom", "tests": ["m::t"], "failure": "the record holds"}]},
        {"id": "b", "survives": {"passed": [{"lane": "loom", "tests": ["m::u"], "failure": "x"}], "reason": "r"}},
        {"id": "c", "unrun": {"needs": [{"lane": "loom", "tests": ["n::v"], "failure": "y"}]}},
        {"id": "d", "unrun": {"needs": [{"lane": "genmc", "tests": ["join-production"], "failure": "z"}]}}
    ]}"#;
    let catalog = json::parse(catalog).expect("parses");
    let [killed, survived, unrun] = ["m::t", "m::u", "n::v"].map(Text::from);
    let runner = modeled(&scratch, &launch, WITH_LITERAL);
    let models = held(&[&killed, &survived, &unrun], MODEL, WITH_LITERAL);
    runner
        .remember_models(&catalog, &models)
        .expect("remembered");
    let pair = Some((MODEL.to_owned(), WITH_LITERAL.to_owned()));
    let wanted: BTreeMap<Text, _> = [(killed.clone(), pair.clone()), (unrun, pair)].into();
    assert_eq!(*runner.models.borrow(), wanted);
    let beside = Scratch::new("weaken-remembered-lacking");
    let lacking = modeled(&beside, &launch, WITH_LITERAL);
    assert_eq!(
        refusal_of(lacking.remember_models(&catalog, &held(&[&killed, &survived], MODEL, ""))),
        "the copy's check held the loom test 'n::v' to no model source"
    );
}

/// A loom test a signal ended gives the negated signal number as its report's `exit`, a JSON integer.
#[test]
fn a_signal_ended_loom_test_reports_its_negated_number() {
    let scratch = Scratch::new("weaken-negative");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = modeled(&scratch, &launch, WITH_LITERAL);
    CODE.with(|code| code.set(Some(-9)));
    OUTPUT.with(|text| *text.borrow_mut() = String::new());
    let mut runs: Runs = BTreeMap::new();
    let result = runner
        .loom(&Text::from("m::t"), &Value::Null, None, &mut runs)
        .expect("judged");
    CODE.with(|code| code.set(Some(101)));
    let Value::Object(result) = result else {
        panic!("a result is an object");
    };
    assert_eq!(json::line(result.get("exit").expect("an exit")), "-9");
    assert_eq!(json::line(&super::code_value(Some(-9))), "-9");
}

/// The profile of a lane call: `pr` where the set Python builds of `profiles.pr` holds every fresh case,
/// from an array, an object's keys or a string's code points, else `scheduled`; a missing member is
/// Python's `KeyError`, and a scalar or a member that is an array or an object a failure.
#[test]
fn the_profile_is_pr_where_its_set_holds_each_fresh_case() {
    let (join, j) = (Text::from("join-production"), Text::from("j"));
    let chosen = |declared: &str, fresh: &[&Text]| match super::profile(
        &json::parse(declared).expect("parses"),
        fresh,
    ) {
        Ok(profile) => Ok(profile),
        Err(Halt::Failed(message)) => Err(message),
        Err(other) => panic!("{other:?}"),
    };
    const MEMBERS: &str =
        "the pr profile holds an array or an object, and its members must be names of cases";
    #[rustfmt::skip]
    let rows: [(&str, &[&Text], Result<&str, &str>); 12] = [
        (r#"{"profiles": {"pr": ["join-production"]}}"#, &[&join], Ok("pr")),
        (r#"{"profiles": {"pr": ["join-production"]}}"#, &[&join, &j], Ok("scheduled")),
        (r#"{"profiles": {"pr": {"join-production": 0}}}"#, &[&join], Ok("pr")),
        (r#"{"profiles": {"pr": "jx"}}"#, &[&j], Ok("pr")),
        (r#"{"profiles": {"pr": "join-production"}}"#, &[&join], Ok("scheduled")),
        (r#"{"cases": {}}"#, &[&join], Err("KeyError: 'profiles'")),
        (r#"{"profiles": {}}"#, &[&join], Err("KeyError: 'pr'")),
        (r#"{"profiles": ["pr"]}"#, &[&join], Err("the profiles member is no object")),
        (r#"{"profiles": "pr"}"#, &[&join], Err("the profiles member is no object")),
        (r#"{"profiles": {"pr": 7}}"#, &[&join], Err("the pr profile is not iterable")),
        (r#"{"profiles": {"pr": ["join-production", ["x"]]}}"#, &[&join], Err(MEMBERS)),
        (r#"{"profiles": {"pr": ["join-production", {"x": 1}]}}"#, &[&join], Err(MEMBERS)),
    ];
    for (declared, fresh, wanted) in rows {
        let found = chosen(declared, fresh);
        let found = found.as_ref().copied().map_err(String::as_str);
        assert_eq!(found, wanted, "{declared}");
    }
}

/// `m::t\udcff` resolves to the same model as `m::t`, and `m\udcff::t` resolves to no model.
#[test]
fn a_lone_surrogate_in_a_test_s_last_component_keeps_its_model_lookup() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("weaken-surrogate-name");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = modeled(&scratch, &launch, WITH_LITERAL);
    let named = |name: &str| match json::parse(name).expect("parses") {
        Value::String(name) => name,
        other => panic!("{other:?}"),
    };
    let no_text =
        "a loom entry's failure is no text, so no message literal of its model can hold it";
    for name in [r#""m::t""#, r#""m::t\udcff""#] {
        let test = named(name);
        let ended = entry_judged(&mut runner, &test, "7", &passed("m::t"));
        assert!(
            matches!(&ended, Err(Halt::Failed(message)) if message == no_text),
            "{name}: {ended:?}"
        );
        let killed = failed_at("m::t", 3, "the record holds");
        let (result, reason) =
            entry_judged(&mut runner, &test, r#""the record holds""#, &killed).expect("judged");
        assert_eq!(result, "\"killed\"", "{name}: {reason}");
        assert!(runner.models.borrow()[&test].is_some(), "{name}");
    }
    let argument = NAMED
        .with(|named| named.borrow().clone())
        .expect("a test ran");
    assert_eq!(argument.as_bytes(), b"m::t\xff");
    let module = named(r#""m\udcff::t""#);
    let other = failed_at("m::t", 3, "the record holds");
    let (result, reason) =
        entry_judged(&mut runner, &module, r#""the record holds""#, &other).expect("judged");
    assert_eq!(
        (result.as_str(), reason.as_str()),
        (
            "\"no verdict\"",
            "\"failed with another text or at another assertion\""
        )
    );
    assert!(runner.models.borrow()[&module].is_none());
}

/// The entries of the runner's evidence directory, by name.
fn evidence_names(runner: &Runner<'_>) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&runner.evidence)
        .expect("the evidence directory lists")
        .map(|entry| {
            entry
                .expect("an entry reads")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// The refusal of exit 2 that `halted` holds, its reason as text.
fn refusal_of<T: std::fmt::Debug>(halted: Result<T, Halt>) -> String {
    match halted {
        Err(Halt::Stop { code: 2, reason }) => reason.to_string(),
        other => panic!("a refusal of exit 2, not {other:?}"),
    }
}

/// A GenMC case name that is no one plain file-name component is refused before the lane call and
/// before a path is built from it: the call returns the refusal of exit 2 that names the case, makes no
/// evidence directory and starts no lane. In the control a case of a plain name makes the call's
/// evidence directory and starts the lane.
#[test]
fn a_genmc_case_name_of_another_shape_is_refused_before_any_path_or_lane() {
    let scratch = Scratch::new("weaken-case-name");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = standing(&scratch, &launch, finished, |_| {});
    DEADLINE.with(|held| held.set(None));
    for name in [
        "join/../../zq-outside",
        "",
        ".",
        "..",
        "/join-production",
        "join-production/",
        "-join",
        "join\0production",
        "Join",
    ] {
        let mut runs: Runs = BTreeMap::new();
        let cases = [Text::from("join-production"), Text::from(name)];
        let reason = refusal_of(runner.genmc(&cases, &Value::Null, None, &mut runs));
        assert_eq!(
            reason,
            format!(
                "a catalog entry names the case {}, and a case name is a lowercase ASCII letter \
                 followed by lowercase ASCII letters, digits, _ or -",
                Text::from(name).repr()
            )
        );
        assert!(runs.is_empty(), "{name:?}");
        assert_eq!(evidence_names(&runner), Vec::<String>::new(), "{name:?}");
        assert_eq!(
            DEADLINE.with(std::cell::Cell::get),
            None,
            "{name:?}: no lane"
        );
    }
    let mut runs: Runs = BTreeMap::new();
    runner
        .genmc(
            &[Text::from("join-production")],
            &Value::Null,
            None,
            &mut runs,
        )
        .expect("the lane is judged");
    assert_eq!(evidence_names(&runner), ["001-baseline-genmc"]);
    assert!(
        DEADLINE.with(std::cell::Cell::get).is_some(),
        "the lane ran"
    );
}

/// A loom test names its log, so a test whose log name holds a `/` or a NUL byte is refused before the
/// test starts and before the log's path is built: the call returns the refusal of exit 2 that names the
/// test, starts no test and leaves the evidence directory empty. In the control a test of a plain name
/// runs once and leaves its log under the name the test gives.
#[test]
fn a_loom_test_whose_log_name_is_no_one_component_is_refused_before_its_run() {
    let scratch = Scratch::new("weaken-loom-log");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = modeled(&scratch, &launch, WITH_LITERAL);
    OUTPUT.with(|text| *text.borrow_mut() = passed("m::t"));
    CODE.with(|held| held.set(Some(0)));
    let before = CALLS.with(std::cell::Cell::get);
    for test in ["m/../../../escaped::t", "/m::t", "m::t/", "m\0::t"] {
        let mut runs: Runs = BTreeMap::new();
        let reason = refusal_of(runner.loom(&Text::from(test), &Value::Null, None, &mut runs));
        assert_eq!(
            reason,
            format!(
                "the loom test {} names no log of its own: its name holds a / or a NUL byte",
                Text::from(test).repr()
            )
        );
        assert!(runs.is_empty(), "{test:?}");
        assert_eq!(evidence_names(&runner), Vec::<String>::new(), "{test:?}");
        assert_eq!(
            CALLS.with(std::cell::Cell::get),
            before,
            "{test:?}: no test"
        );
    }
    let mut runs: Runs = BTreeMap::new();
    runner
        .loom(&Text::from("m::t"), &Value::Null, None, &mut runs)
        .expect("judged");
    assert_eq!(evidence_names(&runner), ["001-baseline-loom-m.t.txt"]);
    assert_eq!(CALLS.with(std::cell::Cell::get), before + 1);
}

/// A loom test's model source that a path attribute places outside the copy, or that is a link out of
/// it, is refused with exit 2 before it is read: the file outside holds a message literal, which a read
/// would give the lookup. In the control the same declaration names that text inside the copy, and the
/// lookup gives it.
#[test]
fn a_model_source_outside_the_copy_is_refused_unread() {
    let scratch = Scratch::new("weaken-model-outside");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let runner = modeled(&scratch, &launch, "");
    let source = runner.copy.join("crates/kestrike/src");
    let outside = scratch.0.join("outside.rs");
    std::fs::write(&outside, WITH_LITERAL).expect("written");
    std::fs::write(source.join("inside.rs"), WITH_LITERAL).expect("written");
    std::os::unix::fs::symlink(&outside, source.join("linked.rs")).expect("linked");
    let absolute = outside.display().to_string();
    let rows = [
        (
            format!("#[path = \"{absolute}\"]\nmod a;\n"),
            "a::t",
            format!(
                "{MODEL}:1: the target {absolute} of the path attribute {} is absolute",
                Text::from(absolute.as_str()).repr()
            ),
        ),
        (
            "#[path = \"../../../../outside.rs\"]\nmod b;\n".to_owned(),
            "b::t",
            format!(
                "{MODEL}:1: the target ../outside.rs of the path attribute \
                 '../../../../outside.rs' holds a .. component"
            ),
        ),
        (
            "mod linked;\n".to_owned(),
            "linked::t",
            "crates/kestrike/src/linked.rs leaves the checkout through a link".to_owned(),
        ),
    ];
    for (model, test, sentence) in rows {
        std::fs::write(runner.copy.join(MODEL), model).expect("written");
        assert_eq!(
            refusal_of(runner.model(&Text::from(test))),
            format!("a path outside the checkout: {sentence}"),
            "{test}"
        );
        assert!(
            runner.models.borrow().is_empty(),
            "{test} is not remembered"
        );
    }
    std::fs::write(runner.copy.join(MODEL), "mod inside;\n").expect("written");
    assert_eq!(
        runner
            .model(&Text::from("inside::t"))
            .expect("the model stands in the copy"),
        Some((
            "crates/kestrike/src/inside.rs".to_owned(),
            WITH_LITERAL.to_owned()
        ))
    );
}

/// `prepare` holds the case names of the declaration it reads to the shape of a case name: a copy whose
/// declaration names a case with path parts ends with the refusal of exit 2 that names it, and the same
/// copy with a plain name in its place is prepared.
#[test]
fn a_declaration_read_again_with_a_case_name_of_another_shape_is_refused() {
    let scratch = Scratch::new("weaken-prepare-names");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = standing(&scratch, &launch, finished, |_| {});
    let copy = scratch.0.join("copy");
    std::fs::create_dir_all(copy.join("verification/genmc")).expect("made");
    std::fs::create_dir_all(copy.join("package/src")).expect("made");
    std::fs::write(copy.join("package/src/a_kernel.rs"), "// a kernel\n").expect("written");
    runner.copy = copy.clone();
    let declare = |name: &str| {
        std::fs::write(
            copy.join(GENMC),
            format!(
                r#"{{"package": "package", "cases": {{"{name}": {{}}}}, "profiles": {{"pr": []}}}}"#
            ),
        )
        .expect("written");
    };
    let read = |path: &str| crate::genmc::read_decoded(&copy, path);
    declare("join/../../x");
    assert_eq!(
        refusal_of(runner.prepare(&read)),
        "the GenMC declaration names the case 'join/../../x', and a case name is a lowercase ASCII \
         letter followed by lowercase ASCII letters, digits, _ or -"
    );
    declare("join-x");
    runner.prepare(&read).expect("a plain name is prepared");
    assert_eq!(
        runner.kernels.keys().collect::<Vec<_>>(),
        ["src/a_kernel.rs"]
    );
}

/// The copy is compared with the tree the archive copies, the revision's tree at the checkout's top: a
/// checkout that stands in a subdirectory of its repository is compared with that subdirectory's tree,
/// so a file the repository tracks beside it is no difference, a file of the subdirectory that the copy
/// lacks is, and so is a file the copy holds beyond the tree.
#[test]
fn the_copy_is_compared_with_the_tree_at_the_checkouts_top() {
    let scratch = Scratch::new("weaken-same-tree");
    let repo = scratch.0.join("repo");
    std::fs::create_dir_all(repo.join("project/src")).expect("made");
    std::fs::write(repo.join("beside.txt"), "beside\n").expect("written");
    std::fs::write(repo.join("project/a.txt"), "a\n").expect("written");
    std::fs::write(repo.join("project/src/b.txt"), "b\n").expect("written");
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .expect("git starts");
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).expect("UTF-8")
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "planted"]);
    let revision = git(&["rev-parse", "HEAD"]).trim().to_owned();
    let copy = scratch.0.join("copy");
    std::fs::create_dir_all(copy.join("src")).expect("made");
    std::fs::write(copy.join("a.txt"), "a\n").expect("written");
    std::fs::write(copy.join("src/b.txt"), "b\n").expect("written");
    let interrupt = Interrupt::new();
    let compared = || super::same_tree(&repo.join("project"), &revision, &copy, &interrupt);
    compared().expect("the copy is the subdirectory's tree");
    std::fs::remove_file(copy.join("a.txt")).expect("removed");
    assert_eq!(
        refusal_of(compared()),
        format!("the copy is not the tree of {revision}: it differs at 'a.txt'")
    );
    std::fs::write(copy.join("a.txt"), "a\n").expect("written");
    std::fs::write(copy.join("beside.txt"), "beside\n").expect("written");
    assert_eq!(
        refusal_of(compared()),
        format!("the copy is not the tree of {revision}: it differs at 'beside.txt'")
    );
}

/// The copy's children with a pidfd pin of each. The drop sends SIGKILL through each pin and,
/// when `pin.signal` returns `Ok(true)`, waits on the matching `Child`. The PID still identifies
/// the child during `wait` because the pin found the child unreaped and the test is its only
/// waiter.
#[derive(Default)]
struct Copies {
    children: Vec<std::process::Child>,
    pins: Vec<Pinned>,
}

impl Copies {
    fn start(&mut self, mut child: std::process::Child) {
        self.pins.push(pin_of(&mut child));
        self.children.push(child);
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        for (child, pin) in self.children.iter_mut().zip(&self.pins) {
            if matches!(pin.signal(libc::SIGKILL), Ok(true)) {
                let _ = child.wait();
            }
        }
    }
}

/// A signal recorded while the copy's two children run makes their wait kill and reap both and return
/// that signal's interruption. `waited` returns `Halt::Interrupted(SIGTERM)`, but each child's cached
/// status identifies SIGKILL as the terminating signal. That the wait reaped a child is read from the
/// child's own process record, opened while the child ran, which reads as released once the child is
/// reaped; in the control a child killed with no wait behind it has ended, is held unreaped and its
/// record still reads. Taking the snapshot before `Child::try_wait` and `Copies::drop` lets the
/// test attribute reaping to `waited`. Each child leads a process group, and `_seconds` holds a
/// second member of each group to the end of the test, which keeps each child's id in use.
#[test]
fn a_signal_during_the_copy_kills_and_reaps_both_children() {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    crate::process::refuse_ignored_sigchld().expect("SIGCHLD leaves an ended child waitable");
    let spawn = |group: libc::pid_t| {
        std::process::Command::new("sleep")
            .arg("120")
            .process_group(group)
            .spawn()
            .expect("the child starts")
    };
    let mut control = Held::new(spawn(0));
    let kept = open_record(pid_of(&control));
    control.kill().expect("killed");
    assert_eq!(waitable(pid_of(&control), true), Some(true));
    assert!(!released(&kept), "the control is unreaped");
    drop(control);
    assert!(released(&kept), "the guard reaped the control");
    let mut copies = Copies::default();
    copies.start(spawn(0));
    copies.start(spawn(0));
    let grouped = |child: &std::process::Child| Held::new(spawn(pid_of(child)));
    let _seconds: Vec<Held> = copies.children.iter().map(grouped).collect();
    let recorded = |child: &std::process::Child| open_record(pid_of(child));
    let records: Vec<std::fs::File> = copies.children.iter().map(recorded).collect();
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let waited = super::waited(&mut copies.children, &interrupt);
    let reaped: Vec<bool> = records.iter().map(released).collect();
    assert!(
        matches!(waited, Err(Halt::Interrupted(libc::SIGTERM))),
        "{waited:?}"
    );
    for (child, reaped) in copies.children.iter_mut().zip(reaped) {
        let pid = pid_of(child);
        assert!(reaped, "the wait reaped the child {pid}");
        let ended = child.try_wait().expect("the kept status reads");
        assert_eq!(
            ended.and_then(|status| status.signal()),
            Some(libc::SIGKILL),
            "the child {pid} ended by SIGKILL: {ended:?}"
        );
    }
}

/// The models the run remembers are the ones the check held its tests to, and no file of the copy is
/// read for them: the copy's model file holds a line more than the text the check read, and the cache
/// holds that file's text for the test ahead of the hand-over, which the checked model replaces. A
/// panic at the line of the check's text then kills and one at the line of the copy's file gives no
/// verdict. A test the check held to no model ends the remembering with the refusal that names it, and
/// nothing is remembered.
#[test]
fn the_models_remembered_come_from_the_texts_the_check_read() {
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let catalog = json::parse(
        r#"{"rows": [{"id": "a", "kill": [{"lane": "loom", "tests": ["m::t"], "failure": "the record holds"}]}]}"#,
    )
    .expect("parses");
    let shifted = format!("// a line the check did not read\n{WITH_LITERAL}");
    let failure = r#""the record holds""#;
    let test = Text::from("m::t");
    let scratch = Scratch::new("weaken-checked-models");
    let mut runner = modeled(&scratch, &launch, &shifted);
    assert_eq!(
        runner.model(&test).expect("the copy's model"),
        Some((MODEL.to_owned(), shifted.clone())),
        "the cache holds the copy's model ahead of the hand-over"
    );
    runner
        .remember_models(&catalog, &held(&[&test], MODEL, WITH_LITERAL))
        .expect("remembered");
    for (panicked, wanted) in [(3, "\"killed\""), (4, "\"no verdict\"")] {
        let output = failed_at("m::t", panicked, "the record holds");
        let (result, _) = judged(&mut runner, "m::t", failure, &output);
        assert_eq!(result, wanted, "a panic at line {panicked}");
    }
    let beside = Scratch::new("weaken-unchecked-models");
    let lacking = modeled(&beside, &launch, &shifted);
    assert_eq!(
        refusal_of(lacking.remember_models(&catalog, &Models::new())),
        "the copy's check held the loom test 'm::t' to no model source"
    );
    assert!(lacking.models.borrow().is_empty(), "nothing is remembered");
}

/// The test compares `source.text` with the original line endings intact, `source.exact` (true when
/// the text contains no `\r`), and `source.digest` with the digest of the original bytes. For invalid
/// UTF-8, `source` returns the same `InvalidData` error kind and message as `read`.
#[test]
fn a_source_holds_the_text_the_digest_and_the_exactness_of_one_read() {
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let scratch = Scratch::new("weaken-source");
    let runner = modeled(&scratch, &launch, "");
    let rows: [(&[u8], &str, bool); 4] = [
        (b"a\nb\n", "a\nb\n", true),
        (b"a\r\nb\rc\n", "a\r\nb\rc\n", false),
        (b"a\r\nb\r\n", "a\r\nb\r\n", false),
        (b"", "", true),
    ];
    for (bytes, text, exact) in rows {
        std::fs::write(runner.copy.join(MODEL), bytes).expect("written");
        let source = runner.source(MODEL).expect("reads");
        assert_eq!(source.text, runner.read(MODEL).expect("reads"));
        assert_eq!(
            (source.text.as_str(), source.exact, source.digest),
            (text, exact, crate::python::hexdigest(bytes))
        );
    }
    let failed = |result: std::io::Result<String>| {
        let error = result.expect_err("the read fails");
        (error.kind(), error.to_string())
    };
    std::fs::write(runner.copy.join(MODEL), b"a\xff\n").expect("written");
    let as_source = failed(runner.source(MODEL).map(|source| source.text));
    assert_eq!(as_source.0, std::io::ErrorKind::InvalidData);
    assert_eq!(as_source, failed(runner.read(MODEL)));
    let absent = "crates/kestrike/src/absent.rs";
    let as_source = failed(runner.source(absent).map(|source| source.text));
    assert_eq!(as_source.0, std::io::ErrorKind::NotFound);
    assert_eq!(as_source, failed(runner.read(absent)));
    std::fs::write(runner.copy.join(MODEL), "spelled\n").expect("written");
    let spelled = "./crates//kestrike/src/./mod.rs";
    let source = runner.source(spelled).expect("reads");
    assert_eq!(source.text, "spelled\n");
    assert_eq!(source.text, runner.read(spelled).expect("reads"));
}

/// The runner's own lookup, for a test that the run's check gave no model. Its copy brings in a sibling ahead
/// of `storage` under `#[macro_use]`. Where the sibling defines the wrapping macro with other tokens, the lookup
/// gives no source through a wrap, though the model file is present. Beside a valid call the wrap and a plain
/// Loom declaration both give their file.
#[test]
fn a_model_behind_a_wrap_is_found_only_where_the_macro_has_its_one_definition() {
    const SOURCES: &str = "crates/kestrike/src";
    let calls = "#[cfg(test)]\ntest_module! { mod held; }\n#[cfg(all(test, loom))]\nmod plain;\n";
    let other = "macro_rules! test_module { ($($all:tt)*) => {}; }\n";
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    for shadow in ["", other] {
        let scratch = Scratch::new("weaken-model-behind-a-wrap");
        let root = format!("{WRAPPER}#[macro_use]\nmod shadow;\npub mod storage;\n");
        let runner = modeled(&scratch, &launch, &root);
        let source = runner.copy.join(SOURCES);
        std::fs::create_dir(source.join("storage")).expect("made");
        for (file, text) in [
            ("shadow.rs", shadow),
            ("storage/mod.rs", calls),
            ("storage/held.rs", ""),
            ("storage/plain.rs", ""),
        ] {
            std::fs::write(source.join(file), text).expect("written");
        }
        for name in ["held", "plain"] {
            let found = match runner.model(&Text::from(format!("storage::{name}::t"))) {
                Ok(found) => found.map(|(file, _)| file),
                Err(halt) => panic!("{name}: the lookup ends: {halt:?}"),
            };
            let file = format!("{SOURCES}/storage/{name}.rs");
            assert_eq!(found, shadow.is_empty().then_some(file), "{shadow}");
        }
    }
}

/// The run's classification reads each source of the copy through [`Runner::source`]. In the place of the
/// crate's `mod.rs` a FIFO with no writer gives it the error that [`Runner::read`] gives, inside 30 seconds,
/// under a kind that does not say the file is absent.
#[test]
fn a_special_file_at_a_source_of_the_copy_gives_both_readers_one_error_with_no_wait() {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let interrupt = Interrupt::new();
        let launch = Launch::new(&interrupt);
        let scratch = Scratch::new("weaken-special-source");
        let runner = modeled(&scratch, &launch, "");
        std::fs::remove_file(runner.copy.join(MODEL)).expect("removed");
        fifo(&runner.copy.join(MODEL));
        let failed = |error: std::io::Error| (error.kind(), error.to_string());
        let source = runner.source(MODEL).map(|source| source.text);
        let read = runner.read(MODEL).map_err(failed);
        drop(sender.send((source.map_err(failed), read)));
    });
    let answers = receiver.recv_timeout(Duration::from_secs(30));
    let (source, read) = answers.expect("both reads answer with no writer");
    assert_eq!(source, read);
    let (kind, _) = source.expect_err("no text");
    assert_ne!(kind, std::io::ErrorKind::NotFound);
}

/// The reader of the check's recorded reads gives a failed read again as the failure it was, with its
/// kind and its text, and a model lookup through it finds no model where the module file's read
/// failed: the copy holds a readable model file there, which a read of the copy would find.
#[test]
fn a_recorded_failure_is_replayed_with_its_kind_and_text_and_no_file_is_read() {
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let scratch = Scratch::new("weaken-replayed-failure");
    let runner = modeled(&scratch, &launch, WITH_LITERAL);
    let recorded = (
        std::io::ErrorKind::PermissionDenied,
        "the module file was unreadable at the check".to_owned(),
    );
    let failed = super::Failure::Other(recorded.0, recorded.1.clone());
    let checked: super::Checked = [(MODEL.to_owned(), Err(failed))].into();
    let read = super::replaying(&checked);
    for request in 0..2 {
        let error = read(MODEL).expect_err("the recorded read failed");
        assert_eq!(
            (error.kind(), error.to_string()),
            recorded,
            "request {request}"
        );
    }
    let lookup = |read: &dyn Fn(&str) -> std::io::Result<String>| {
        crate::orderings::sources::module_file("m::", &runner.copy, read)
            .expect("inside the copy")
            .map(|(name, _)| name)
    };
    assert_eq!(lookup(&read), None, "the lookup read the copy");
    assert_eq!(
        lookup(&|path| runner.read(path)),
        Some(MODEL.to_owned()),
        "the copy's file holds the model"
    );
}

/// A `kill` entry's loom test whose last component holds a lone surrogate is remembered under its full
/// name with the model the check held it to. The check finds that model through the test's lookup
/// name: where a path attribute on that path places the module file outside the copy the lookup ends
/// with the refusal that names it, so the check holds the test to no model, and the remembering then
/// ends with the refusal of exit 2 that names the test, the test left unremembered. In the control the
/// same entry's declaration places the file inside the copy, and the test is remembered with that
/// file's name and text.
#[test]
fn a_surrogate_named_kill_test_with_a_model_outside_the_copy_is_refused() {
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let catalog = json::parse(
        r#"{"rows": [{"id": "a", "kill": [{"lane": "loom", "tests": ["b::t\udcff"], "failure": "the record holds"}]}]}"#,
    )
    .expect("parses");
    let test = match json::parse(r#""b::t\udcff""#).expect("parses") {
        Value::String(test) => test,
        other => panic!("{other:?}"),
    };
    assert!(test.to_str().is_none(), "the name is no UTF-8 text");
    let name = crate::orderings::check::lookup_name(&test).expect("a lookup name");
    let rows = [
        ("../../../../outside.rs", None),
        ("inside.rs", Some("crates/kestrike/src/inside.rs")),
    ];
    for (target, found) in rows {
        let scratch = Scratch::new("weaken-surrogate-outside");
        let declaration = format!("#[path = \"{target}\"]\nmod b;\n");
        let runner = modeled(&scratch, &launch, &declaration);
        std::fs::write(scratch.0.join("outside.rs"), WITH_LITERAL).expect("written");
        std::fs::write(
            runner.copy.join("crates/kestrike/src/inside.rs"),
            WITH_LITERAL,
        )
        .expect("written");
        let looked_up =
            crate::orderings::sources::module_file(&name, &runner.copy, &|path| runner.read(path));
        let models: Models = match (&looked_up, found) {
            (Ok(Some(model)), Some(_)) => [(test.clone(), model.clone())].into(),
            (Err(refused), None) => {
                assert_eq!(
                    refused.to_string(),
                    format!(
                        "{MODEL}:1: the target ../outside.rs of the path attribute \
                         '../../../../outside.rs' holds a .. component"
                    )
                );
                Models::new()
            }
            other => panic!("{target}: {other:?}"),
        };
        let remembered = runner.remember_models(&catalog, &models);
        match found {
            None => {
                assert_eq!(
                    refusal_of(remembered),
                    "the copy's check held the loom test 'b::t\\udcff' to no model source"
                );
                assert!(runner.models.borrow().is_empty(), "{target}");
            }
            Some(name) => {
                remembered.expect("remembered");
                assert_eq!(
                    runner.models.borrow().get(&test),
                    Some(&Some((name.to_owned(), WITH_LITERAL.to_owned()))),
                    "{target}"
                );
            }
        }
    }
}

#[test]
fn a_module_file_that_is_no_rust_stops_the_lookup() {
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let output = failed_at("m::t", 3, "m");
    for (opener, stopped) in [("/*", true), ("//", false)] {
        let scratch = Scratch::new("weaken-module-no-rust");
        let model = format!(
            "mod m {{\n    fn t() {{\n        assert!(held(), \"m\");\n    }}\n}}\n{opener} open\n"
        );
        let mut runner = modeled(&scratch, &launch, &model);
        match entry_judged(&mut runner, &Text::from("m::t"), r#""m""#, &output) {
            Err(Halt::Stop { code: 2, reason }) if stopped => assert_eq!(
                reason.to_string(),
                format!(
                    "{MODEL}:6: {}",
                    crate::rust_tokens::read(&model)
                        .expect_err("the comment stays open")
                        .reason()
                )
            ),
            Ok((result, _)) if !stopped => assert_eq!(result, "\"killed\""),
            other => panic!("{opener}: {other:?}"),
        }
    }
}

const LONE: &str = "a carriage return with no line feed behind it";

#[test]
fn a_model_the_run_looks_up_with_a_lone_carriage_return_stops_it_beside_its_crlf_control() {
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let test = Text::from("m::t");
    let failure = r#""the record holds""#;
    let last = WITH_LITERAL.matches('\n').count() + 1;
    let rows = [
        (
            "above the assertion the failure names",
            format!("// a\rb\n{WITH_LITERAL}"),
            1,
            5,
        ),
        (
            "between two tokens outside a comment",
            WITH_LITERAL.replacen("mod m", "mod\rm", 1),
            1,
            4,
        ),
        ("the file's last byte", format!("{WITH_LITERAL}\r"), last, 3),
    ];
    for (label, model, line, fed) in rows {
        let refusal = format!("{MODEL}:{line}: {LONE}");
        let scratch = Scratch::new("weaken-lone-model");
        let mut runner = modeled(&scratch, &launch, &model);
        assert_eq!(refusal_of(runner.model(&test)), refusal, "{label}");
        let output = failed_at("m::t", fed, "the record holds");
        assert_eq!(
            refusal_of(entry_judged(&mut runner, &test, failure, &output)),
            refusal,
            "{label}"
        );
        assert!(runner.models.borrow().is_empty(), "{label}");
        let results = ["\r\n", "\n"].map(|end| {
            let scratch = Scratch::new("weaken-fed-model");
            let mut runner = modeled(&scratch, &launch, &model.replace('\r', end));
            [fed - 1, fed].map(|panicked| {
                let output = failed_at("m::t", panicked, "the record holds");
                judged(&mut runner, "m::t", failure, &output).0
            })
        });
        let expected = ["\"no verdict\"", "\"killed\""].map(str::to_owned);
        assert_eq!(results, [expected.clone(), expected], "{label}'s control");
    }
}

#[test]
fn a_recorded_read_with_a_lone_carriage_return_is_refused_again_and_no_file_is_read() {
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let scratch = Scratch::new("weaken-replayed-return");
    let runner = modeled(&scratch, &launch, WITH_LITERAL);
    type Looked = Result<Option<(String, usize)>, String>;
    let lookup = |read: &dyn Fn(&str) -> std::io::Result<String>| -> Looked {
        crate::orderings::sources::module_file("m::t", &runner.copy, read)
            .map(|found| found.map(|(name, text)| (name, text.len())))
            .map_err(|unread| unread.to_string())
    };
    let found: Looked = Ok(Some((MODEL.to_owned(), WITH_LITERAL.len())));
    let rows: [(String, Looked); 3] = [
        (
            format!("// a\rb\n{WITH_LITERAL}"),
            Err(format!("{MODEL}:1: {LONE}")),
        ),
        (WITH_LITERAL.replace('\n', "\r\n"), found.clone()),
        (WITH_LITERAL.to_owned(), found.clone()),
    ];
    for (bytes, expected) in rows {
        let source = super::Source::of(bytes.as_bytes()).expect("UTF-8");
        assert_eq!(source.text, bytes);
        let wrapper = super::Source::of(SPLICE.as_bytes()).expect("UTF-8");
        let checked: super::Checked = [
            (MODEL.to_owned(), Ok(source)),
            (LIB.to_owned(), Ok(wrapper)),
        ]
        .into();
        let read = super::replaying(&checked);
        for request in 0..2 {
            assert_eq!(lookup(&read), expected, "{bytes:?}: request {request}");
        }
    }
    assert_eq!(
        lookup(&|path| runner.read(path)),
        found,
        "the copy's file holds the model"
    );
}

/// `site_of` gives the line of the one message literal that holds the failure. When a string literal
/// inside the assertion's macro repetition contains the failure too, `site_of` returns `Ok(None)`;
/// when that literal holds different text, the parsed message's line stands.
#[test]
fn a_failure_an_unsplit_assertion_also_holds_has_no_site() {
    let failure = Value::String(Text::from("the slot is held"));
    let site = |candidate: &str| {
        let text = format!(
            "fn f() {{\n    assert!(held, \"the slot is held\");\n    assert!(true $( && $b, \"{candidate}\")?);\n}}\n"
        );
        match super::site_of("m.rs", &text, &failure) {
            Ok(site) => site,
            Err(_) => panic!("site_of reads {candidate:?}"),
        }
    };
    assert_eq!(
        (site("the slot is held"), site("another text")),
        (None, Some(("m.rs".to_owned(), 2)))
    );
}

/// A failure that is no text fails where the model holds a message literal, and where it holds only
/// a candidate literal, which may be a message after expansion. A model with neither gives
/// `Ok(None)`.
#[test]
fn a_failure_that_is_no_text_fails_where_the_model_holds_only_a_candidate() {
    let failure = json::parse("7").expect("parses");
    let judged = |body: &str| {
        let text = format!("fn f() {{\n    {body}\n}}\n");
        super::site_of("m.rs", &text, &failure)
    };
    let no_text =
        "a loom entry's failure is no text, so no message literal of its model can hold it";
    for body in ["assert!(held, \"m\");", "assert!(true $( && $b, \"m\")?);"] {
        assert!(
            matches!(judged(body), Err(Halt::Failed(message)) if message == no_text),
            "{body}"
        );
    }
    assert!(matches!(judged("let _ = \"m\";"), Ok(None)));
}
