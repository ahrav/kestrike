use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::{
    LOOM_REBUILT, Outcome, Verdict, case_exit, checked_command, genmc_result, loom_result,
};
use crate::genmc::case::tests::{
    DEPARTURE, FREED, POSITIVE, POSITIVE_GRAPH, case_of, declaration, line_of, packaged, root,
    violation, violation_graph,
};
use crate::genmc::read_decoded;
use crate::json::{Integer, Text, Value};
use crate::orderings::sources::tests::loom_site;
use crate::paths::tests::Scratch;

const CASE: &str = "join-production";
const KERNEL: &str = "src/join_kernel.rs";
const RUN_FAILURE: &str = "a departed record whose owner had not ended";
const RUN_TEST: &str =
    "storage::fill_model::two_owners_on_one_key_and_a_servicer_observing_the_run";
const FILL_MODEL: &str = "crates/kestrike/src/storage/fill_model.rs";

/// The files the GenMC lane writes for one case, `join-production` unless `case` names another.
pub(crate) struct Lane<'a> {
    case: &'a str,
    text: &'a str,
    graph: &'a str,
    code: &'a str,
    check: bool,
    record: Option<&'a str>,
    config: Option<&'a str>,
    argv: Option<Vec<String>>,
    intrinsics: Option<&'a [&'a str]>,
}

impl<'a> Lane<'a> {
    pub(crate) fn new(text: &'a str, graph: &'a str, code: &'a str) -> Self {
        Self {
            case: CASE,
            text,
            graph,
            code,
            check: true,
            record: None,
            config: None,
            argv: None,
            intrinsics: None,
        }
    }

    /// The same files for the case `case`.
    pub(crate) fn of(self, case: &'a str) -> Self {
        Self { case, ..self }
    }

    pub(crate) fn write(&self, evidence: &Path, declared: &Value) {
        self.write_under(evidence, declared, evidence, &root());
    }

    /// `write_under` writes the files into `evidence` with a recorded command whose graph option names
    /// the directory `graph` and whose manifest stands under `checkout`.
    pub(crate) fn write_under(
        &self,
        evidence: &Path,
        declared: &Value,
        graph: &Path,
        checkout: &Path,
    ) {
        let case = self.case;
        let file = |name: &str, text: &str| {
            fs::write(evidence.join(name), text).expect("the lane's file writes");
        };
        file(&format!("genmc-{case}.txt"), self.text);
        file(&format!("genmc-{case}.exit"), &format!("{}\n", self.code));
        file(&format!("genmc-{case}.dot"), self.graph);
        let check = if self.check {
            "    Checking genmc-kernels v0.0.0\n"
        } else {
            ""
        };
        file(&format!("check-{case}.txt"), check);
        if let Some(intrinsics) = self.intrinsics {
            file(
                &format!("genmc-{case}.intrinsics"),
                &format!("{}\n", intrinsics.join("\n")),
            );
        }
        let record = r#"{"binary": {"path": "/genmc/build/bin/genmc"}, "rustc": {"name": "nightly-2026-07-27", "toolchain": "/toolchain"}}"#;
        file("identity.json", self.record.unwrap_or(record));
        file("cargo-config.json", self.config.unwrap_or("{}"));
        let argv = self
            .argv
            .clone()
            .unwrap_or_else(|| argv_under(graph, declared, case, checkout));
        file(
            &format!("genmc-{case}.argv"),
            &format!("{}\n", argv.join("\n")),
        );
        file(
            &format!("genmc-{case}.env"),
            &format!(
                "CASE={case}\nRUSTUP_TOOLCHAIN=nightly-2026-07-27\nRUSTC=/toolchain/bin/rustc\n\
                 RUSTC_WRAPPER=\nRUSTC_WORKSPACE_WRAPPER=\n"
            ),
        );
    }
}

fn default_argv(evidence: &Path, declared: &Value) -> Vec<String> {
    argv_under(evidence, declared, CASE, &root())
}

/// The lane's command for `case`, its graph option in the directory `evidence` and its manifest under
/// `checkout`.
fn argv_under(evidence: &Path, declared: &Value, case: &str, checkout: &Path) -> Vec<String> {
    let Value::Object(declared) = declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::Array(options)) = declared.get("options") else {
        panic!("the declaration holds options");
    };
    let manifest = checkout.join(format!("verification/genmc/packages/run-{case}/Cargo.toml"));
    let mut argv = vec!["/genmc/build/bin/genmc".to_owned()];
    argv.extend(options.iter().map(|option| match option {
        Value::String(option) => option.to_string(),
        _ => panic!("an option is a string"),
    }));
    argv.push(format!(
        "--dump-error-graph={}",
        evidence.join(format!("genmc-{case}.dot")).display()
    ));
    argv.push(manifest.display().to_string());
    argv
}

fn with_intrinsics(declared: &Value, intrinsics: &[&str]) -> Value {
    let mut declared = declared.clone();
    case_of(&mut declared, CASE).insert(
        "intrinsics",
        Value::Array(
            intrinsics
                .iter()
                .map(|&name| Value::String(name.into()))
                .collect(),
        ),
    );
    declared
}

type Judged = (Verdict, String);

/// A GenMC outcome as its verdict, its reason with the evidence directory written `<EV>`, and its
/// execution count.
type Counted = (Verdict, String, Option<u64>);

fn judged(lane: &Lane<'_>, declared: &Value, kernel: Option<&str>) -> Counted {
    judged_over(
        lane,
        declared,
        kernel.map(|kernel| (DEPARTURE, kernel)),
        &[],
        &[],
    )
    .expect("the evidence is judged")
}

/// The outcome of `lane` with each file of `written` written over and each of `removed` removed.
fn judged_over(
    lane: &Lane<'_>,
    declared: &Value,
    kill: Option<(&str, &str)>,
    written: &[(&str, &[u8])],
    removed: &[&str],
) -> Result<Counted, crate::genmc::refusal::Error> {
    judged_after(lane, declared, kill, |evidence| {
        for (name, bytes) in written {
            fs::write(evidence.join(name), bytes).expect("the file writes");
        }
        for name in removed {
            fs::remove_file(evidence.join(name)).expect("the file is removed");
        }
    })
}

/// The outcome of `lane` after `change` has changed the evidence directory the lane wrote.
fn judged_after(
    lane: &Lane<'_>,
    declared: &Value,
    kill: Option<(&str, &str)>,
    change: impl FnOnce(&Path),
) -> Result<Counted, crate::genmc::refusal::Error> {
    let scratch = Scratch::new("genmc-verdict");
    lane.write(&scratch.0, declared);
    change(&scratch.0);
    let code = case_exit(&scratch.0, CASE);
    let kill = kill.map(|(failure, kernel)| (Value::String(failure.into()), kernel));
    let outcome: Outcome = genmc_result(
        &root(),
        declared,
        CASE,
        kill.as_ref().map(|(failure, kernel)| (failure, *kernel)),
        &scratch.0,
        true,
        code.as_ref(),
        |_| true,
    )?;
    let evidence = scratch.0.display().to_string();
    Ok((
        outcome.verdict(),
        outcome.reason().replace(&evidence, "<EV>"),
        outcome.executions().map(|count| {
            count
                .to_string()
                .parse()
                .expect("a recorded count fits 64 bits")
        }),
    ))
}

fn named_violation(message: &str) -> (String, String) {
    let line = line_of(message);
    (violation(line), violation_graph(line))
}

#[test]
fn genmc_verdicts_come_from_judge_case() {
    let declared = declaration();
    let (killing, killing_graph) = named_violation(DEPARTURE);
    let (freed, freed_graph) = named_violation(FREED);
    let aborted = format!("LLVM ERROR: unsupported intrinsic\n{POSITIVE}");
    let manifest = root().join(format!("verification/genmc/packages/run-{CASE}/Cargo.toml"));
    let command = format!(
        "join-production ran ['/elsewhere/genmc', 'x'], not genmc -rc11 --disable-estimation \
         --dump-error-graph=<EV>/genmc-{CASE}.dot {}",
        manifest.display()
    );
    let shape = "the lane's build or command is not the declared one: the identity record lacks a \
                 binary path or a rustc name and toolchain";
    let (killed_line, freed_line) = (line_of(DEPARTURE), line_of(FREED));
    let judge = |lane: Lane<'_>| judged(&lane, &declared, Some(KERNEL));
    #[rustfmt::skip]
    let rows: Vec<(Counted, Counted)> = vec![
        (judge(Lane::new(POSITIVE, POSITIVE_GRAPH, "0")),
         (Verdict::Survived, "judge_case accepts the positive declaration".into(), Some(3))),
        (judge(Lane::new(&killing, &killing_graph, "42")),
         (Verdict::Killed, "judge_case accepts the violation declaration".into(), Some(0))),
        (judge(Lane::new(&freed, &freed_graph, "42")),
         (Verdict::NoVerdict, format!("join-production exited 42, declared positive; join-production failed at \
join_kernel.rs:{freed_line}, declared join_kernel.rs:{killed_line}"), None)),
        (judge(Lane::new(POSITIVE, POSITIVE_GRAPH, "124")),
         (Verdict::NoVerdict, "join-production was interrupted (exit 124); join-production was interrupted (exit 124)".into(), None)),
        (judge(Lane::new(&aborted, POSITIVE_GRAPH, "0")),
         (Verdict::NoVerdict, "join-production aborted: 'LLVM ERROR: unsupported intrinsic'; join-production aborted: \
'LLVM ERROR: unsupported intrinsic'".into(), None)),
        (judge(Lane { check: false, ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0") }),
         (Verdict::NoVerdict, "no evidence that the kernel rebuilt".into(), None)),
        (judge(Lane { config: Some(r#"{"build": {"rustflags": ["--cfg", "x"]}}"#), ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0") }),
         (Verdict::NoVerdict, "the lane's build or command is not the declared one: the cargo configuration sets \
build.rustflags".into(), None)),
        (judge(Lane { argv: Some(vec!["/elsewhere/genmc".into(), "x".into()]), ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0") }),
         (Verdict::NoVerdict, format!("the lane's build or command is not the declared one: {command}"), None)),
    ];
    for (found, wanted) in rows {
        assert_eq!(found, wanted);
    }
    let records = [
        r#"{"binary": null, "rustc": {"name": "n", "toolchain": "/t"}}"#,
        r#"["not", "an", "object"]"#,
        r#"{"binary": {"path": "/g"}}"#,
    ];
    for record in records {
        let lane = Lane {
            record: Some(record),
            ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0")
        };
        assert_eq!(
            judge(lane),
            (Verdict::NoVerdict, shape.to_owned(), None),
            "{record}"
        );
    }
}

#[test]
fn a_genmc_kill_keeps_the_case_declaration_and_needs_its_kernel() {
    let declared = declaration();
    let (named, graph) = named_violation(DEPARTURE);
    let pin = ["llvm.umin.i64"];
    let pinned = with_intrinsics(&declared, &pin);
    let lane = |intrinsics| Lane {
        intrinsics,
        ..Lane::new(&named, &graph, "42")
    };
    assert_eq!(
        judged(&lane(Some(&pin)), &pinned, Some(KERNEL)),
        (
            Verdict::Killed,
            "judge_case accepts the violation declaration".to_owned(),
            Some(0)
        )
    );
    let calls = "join-production's bitcode calls [], declared ['llvm.umin.i64']";
    assert_eq!(
        judged(&lane(Some(&[])), &pinned, Some(KERNEL)),
        (Verdict::NoVerdict, format!("{calls}; {calls}"), None)
    );
    let positive = "join-production exited 42, declared positive";
    assert_eq!(
        judged(&lane(None), &declared, None),
        (Verdict::NoVerdict, positive.to_owned(), None)
    );
    let (verdict, reason, _) = judged(&lane(None), &declared, Some("src/absent_kernel.rs"));
    assert_eq!(verdict, Verdict::NoVerdict);
    assert!(reason.starts_with(&format!("{positive}; ")), "{reason}");
}

#[test]
fn a_loom_kill_needs_the_named_assertion_at_its_location() {
    let failed = |location: &str, message: &str| {
        format!(
            "   Compiling kestrike v0.1.0\nrunning 1 test\ntest t ... FAILED\nthread 't' (12) panicked at \
             {location}:21:\n{message}\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 \
             filtered out\n"
        )
    };
    let named = "protection violated: a departed record whose owner had not ended";
    let site = (FILL_MODEL, 333);
    let verdict = |text: &str, site| {
        loom_result(text, Some(101), RUN_FAILURE, true, site)
            .expect("the panic lines are read")
            .0
    };
    let at = format!("{FILL_MODEL}:333");
    assert_eq!(verdict(&failed(&at, named), Some(site)), Verdict::Killed);
    for (location, message) in [
        (format!("{FILL_MODEL}:340"), named),
        ("crates/kestrike/src/storage/fill.rs:333".to_owned(), named),
        (at.clone(), "another assertion"),
    ] {
        assert_eq!(
            verdict(&failed(&location, message), Some(site)),
            Verdict::NoVerdict,
            "{location} {message}"
        );
    }
    assert_eq!(verdict(&failed(&at, named), None), Verdict::NoVerdict);
    let top = root();
    let read = |path: &str| read_decoded(&top, path);
    assert_eq!(
        loom_site(RUN_TEST, RUN_FAILURE, &read),
        Some((FILL_MODEL.to_owned(), 333))
    );
}

#[test]
fn a_loom_result_follows_the_order_of_its_rules() {
    let summary = |line: &str| format!("running 1 test\n{line}\n");
    let pass = summary("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured");
    let ignored = summary("test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured");
    let absent = summary("test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured");
    let failed = summary("test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured");
    let result = |text: &str, code, rebuilt| {
        loom_result(text, code, RUN_FAILURE, rebuilt, None).expect("the run is read")
    };
    #[rustfmt::skip]
    let rows: Vec<(Judged, (Verdict, &str))> = vec![
        (result(&pass, None, true), (Verdict::NoVerdict, "timeout")),
        (result(&pass, None, false), (Verdict::NoVerdict, "timeout")),
        (result(&pass, Some(0), false), (Verdict::NoVerdict, "no evidence that kestrike rebuilt")),
        (result(&pass, Some(0), true), (Verdict::Survived, "one executed test passed")),
        (result(&pass, Some(101), true), (Verdict::NoVerdict, "the test crashed: its run ended without a summary")),
        (result(&failed, Some(101), true), (Verdict::NoVerdict, "failed with another text or at another assertion")),
        (result(&ignored, Some(0), true), (Verdict::NoVerdict, "the test is ignored")),
        (result(&absent, Some(0), true), (Verdict::NoVerdict, "the test is absent: no test matched its name")),
        (result("error[E0425]: cannot find value\n", Some(101), true), (Verdict::NoVerdict, "a build failure")),
        (result(&format!("{absent}{ignored}"), Some(0), true), (Verdict::NoVerdict, "the test is ignored")),
        (result(&format!("{ignored}{absent}"), Some(0), true), (Verdict::NoVerdict, "the test is ignored")),
        (result(&format!("{failed}{ignored}"), Some(101), true), (Verdict::NoVerdict, "failed with another text or at another assertion")),
        (result(&format!("{ignored}{failed}"), Some(101), true), (Verdict::NoVerdict, "failed with another text or at another assertion")),
        (result(&format!("{ignored}{pass}"), Some(0), true), (Verdict::Survived, "one executed test passed")),
        (result(&format!("{pass}{failed}"), Some(101), true), (Verdict::NoVerdict, "failed with another text or at another assertion")),
        (result(&format!("{failed}{pass}"), Some(0), true), (Verdict::Survived, "one executed test passed")),
        (result(&ignored, Some(101), true), (Verdict::NoVerdict, "the test is ignored")),
        (result("test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured\n", Some(0), true),
         (Verdict::NoVerdict, "the test is absent: no test matched its name")),
    ];
    for (found, (verdict, reason)) in rows {
        assert_eq!(found, (verdict, reason.to_owned()));
    }
    let killed = format!("thread 't' panicked at {FILL_MODEL}:0333:9:\n{RUN_FAILURE}\n{failed}");
    assert_eq!(
        loom_result(
            &killed,
            Some(101),
            RUN_FAILURE,
            true,
            Some((FILL_MODEL, 333))
        )
        .expect("the run is read"),
        (
            Verdict::Killed,
            format!(
                "failed with 'a departed record whose owner had not ended' at {FILL_MODEL}:333"
            )
        )
    );
    let long = format!(
        "thread 't' panicked at {FILL_MODEL}:{}:9:\n{RUN_FAILURE}\n{failed}",
        "1".repeat(4301)
    );
    assert!(loom_result(&long, Some(101), RUN_FAILURE, true, Some((FILL_MODEL, 333))).is_err());
}

#[test]
fn an_exit_file_reads_as_an_integer_or_none() {
    let scratch = Scratch::new("case-exit");
    let exit = scratch.0.join(format!("genmc-{CASE}.exit"));
    assert_eq!(case_exit(&scratch.0, CASE), None);
    for (written, wanted) in [
        (" 42\n", Some("42")),
        ("\u{ff14}\u{ff12}\n", Some("42")),
        ("+\u{664}_\u{662}", Some("42")),
        ("+0_42", Some("42")),
        ("x\n", None),
        ("", None),
        ("\u{660}", Some("0")),
        ("-\u{663}", Some("-3")),
        ("\u{10d30}", Some("0")),
        ("\u{1fbf9}", Some("9")),
        ("\u{11f50}", None),
        ("\u{16ac0}", None),
        ("\u{1e4f0}", None),
        ("\u{11f54}\u{11f52}", None),
        ("4\u{11f52}", None),
        ("\u{11f50}4", None),
        ("\u{b2}", None),
    ] {
        fs::write(&exit, written).expect("the exit writes");
        assert_eq!(
            case_exit(&scratch.0, CASE).map(|code| code.to_string()),
            wanted.map(str::to_owned),
            "{written:?}"
        );
    }
    // Python 3.9.25's `int` reads 650 code points as one digit, the decimal digits of Unicode 13.0, in
    // 65 runs of ten from zero to nine, and refuses the 110 of the crate's tables that Unicode assigned
    // later. Each run's zero below is the code point `c` for which Python gives `int(chr(c)) == 0`.
    #[rustfmt::skip]
    let zeros: [u32; 65] = [
        0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
        0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
        0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
        0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0,
        0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x16a60, 0x16b50,
        0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e950, 0x1fbf0,
    ];
    let (mut read, mut refused) = (0, 0);
    for code in 0..=0x10_ffff_u32 {
        let Some(digit) = char::from_u32(code).filter(|&c| crate::classes::is_digit(c)) else {
            continue;
        };
        let wanted = zeros
            .iter()
            .find(|&&zero| (zero..zero + 10).contains(&code))
            .map(|zero| (code - zero).to_string());
        fs::write(&exit, digit.to_string()).expect("the exit writes");
        let found = case_exit(&scratch.0, CASE).map(|code| code.to_string());
        assert_eq!(found, wanted, "{digit:?}");
        match found {
            Some(_) => read += 1,
            None => refused += 1,
        }
    }
    assert_eq!((read, refused), (650, 110));
}

#[test]
fn a_lane_without_a_file_or_an_exit_code_gives_no_verdict() {
    let declared = declaration();
    let scratch = Scratch::new("genmc-missing");
    Lane::new(POSITIVE, POSITIVE_GRAPH, "0").write(&scratch.0, &declared);
    fs::remove_file(scratch.0.join("identity.json")).expect("the record is removed");
    let outcome = genmc_result(
        &root(),
        &declared,
        CASE,
        None,
        &scratch.0,
        true,
        None,
        |_| true,
    )
    .expect("the evidence is judged");
    assert_eq!(
        (outcome.verdict(), outcome.reason(), outcome.executions()),
        (Verdict::NoVerdict, "the lane left no output", None)
    );
    Lane::new(POSITIVE, POSITIVE_GRAPH, "x").write(&scratch.0, &declared);
    let code = case_exit(&scratch.0, CASE);
    let outcome = genmc_result(
        &root(),
        &declared,
        CASE,
        None,
        &scratch.0,
        true,
        code.as_ref(),
        |_| true,
    )
    .expect("the evidence is judged");
    assert_eq!(
        (outcome.verdict(), outcome.reason()),
        (Verdict::NoVerdict, "no exit code")
    );
    let survived = genmc_result(
        &root(),
        &declared,
        CASE,
        Some((&Value::String("".into()), KERNEL)),
        &scratch.0,
        false,
        Some(&Integer::from(0_u64)),
        |_| true,
    )
    .expect("the evidence is judged");
    assert_eq!(
        (survived.verdict(), survived.executions()),
        (Verdict::Survived, Some(&Integer::from(3_u64)))
    );
}

#[test]
fn each_file_the_lane_leaves_is_needed_for_a_verdict() {
    let declared = declaration();
    for name in [
        "genmc-join-production.txt",
        "genmc-join-production.exit",
        "genmc-join-production.argv",
        "genmc-join-production.env",
        "identity.json",
    ] {
        let scratch = Scratch::new("genmc-each-file");
        Lane::new(POSITIVE, POSITIVE_GRAPH, "0").write(&scratch.0, &declared);
        fs::remove_file(scratch.0.join(name)).expect("the file is removed");
        let outcome = genmc_result(
            &root(),
            &declared,
            CASE,
            Some((&Value::String(DEPARTURE.into()), KERNEL)),
            &scratch.0,
            true,
            Some(&Integer::from(0_u64)),
            |_| true,
        )
        .expect("the evidence is judged");
        assert_eq!(
            (outcome.verdict(), outcome.reason(), outcome.executions()),
            (Verdict::NoVerdict, "the lane left no output", None),
            "{name}"
        );
    }
}

#[test]
fn an_identity_record_of_another_shape_gives_no_verdict() {
    let declared = declaration();
    let lane = Lane {
        record: Some(r#"{"binary": {"path": 5}, "rustc": {"name": "x", "toolchain": "y"}}"#),
        ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0")
    };
    assert_eq!(
        judged(&lane, &declared, Some(KERNEL)),
        (
            Verdict::NoVerdict,
            "the lane's build or command is not the declared one: the identity record lacks a \
             binary path or a rustc name and toolchain"
                .to_owned(),
            None
        )
    );
}

#[test]
fn a_planted_run_needs_the_kernel_package_compiled_and_an_unplanted_run_does_not() {
    let declared = declaration();
    let scratch = Scratch::new("genmc-planted");
    let lane = Lane {
        check: false,
        ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0")
    };
    lane.write(&scratch.0, &declared);
    let code = Integer::from(0_u64);
    let judge = |planted| {
        genmc_result(
            &root(),
            &declared,
            CASE,
            None,
            &scratch.0,
            planted,
            Some(&code),
            |_| true,
        )
        .expect("the evidence is judged")
    };
    assert_eq!(judge(true).reason(), "no evidence that the kernel rebuilt");
    let unplanted = judge(false);
    assert_eq!(
        (unplanted.verdict(), unplanted.executions()),
        (Verdict::Survived, Some(&Integer::from(3_u64)))
    );
    fs::write(
        scratch.0.join("check-join-production.txt"),
        "   Compiling genmc-kernels v0.0.0\n",
    )
    .expect("the log writes");
    assert_eq!(judge(true).verdict(), Verdict::Survived);
}

#[test]
fn a_graph_path_that_loops_ends_the_judgment() {
    let declared = declaration();
    let scratch = Scratch::new("genmc-loop");
    Lane::new(POSITIVE, POSITIVE_GRAPH, "0").write(&scratch.0, &declared);
    let graph = scratch.0.join("genmc-join-production.dot");
    fs::remove_file(&graph).expect("the graph is removed");
    std::os::unix::fs::symlink(&graph, &graph).expect("the link is made");
    let result = genmc_result(
        &root(),
        &declared,
        CASE,
        None,
        &scratch.0,
        true,
        Some(&Integer::from(0_u64)),
        |_| true,
    );
    assert!(
        matches!(result, Err(crate::genmc::refusal::Error::Runtime(_))),
        "{result:?}"
    );
}

#[test]
fn verdicts_have_their_report_names_and_a_loom_rebuild_reads_its_status_line() {
    assert_eq!(
        [Verdict::Killed, Verdict::Survived, Verdict::NoVerdict].map(Verdict::name),
        ["killed", "survived", "no verdict"]
    );
    assert!(LOOM_REBUILT.is_match("running\n   Compiling kestrike v0.1.0 (/x)\n"));
    assert!(
        !LOOM_REBUILT.is_match("   Compiling kestrike-tools v0.1.0\n   Checking kestrike v0.1.0\n")
    );
}

const ENV: &str = "CASE=join-production\nRUSTUP_TOOLCHAIN=nightly-2026-07-27\nRUSTC=/toolchain/bin/rustc\n\
RUSTC_WRAPPER=\nRUSTC_WORKSPACE_WRAPPER=\n";

/// Each row changes the lane's files and gives the verdict, reason and count the rules read from them:
/// the rebuild line names the package and no checkout, the environment file keeps its lines with `=`
/// and the last of a repeated name, the identity record is checked for the fields the command reads,
/// the output and check log read with each ill-formed byte as U+FFFD, which keeps a line from matching
/// where the byte's removal would let it match, and with any line end, the checks stand in
/// their order, the kill attempt needs both its failure and its kernel, and an exit written in a digit
/// that Unicode assigned after 13.0 is no exit code.
#[test]
fn a_genmc_verdict_reads_each_lane_file_as_its_rules_read_it() {
    let declared = declaration();
    let (killing, killing_graph) = named_violation(DEPARTURE);
    let counted = killing.replace("explored: 0", "explored: 5");
    let crlf = format!("{}\u{fffd}\r\n", POSITIVE.replace('\n', "\r\n"));
    let mut crlf = crlf.into_bytes();
    crlf.splice(crlf.len() - 5..crlf.len() - 2, [0xff]);
    let mut counted_byte = POSITIVE.replace("explored: 3", "explored: 3?").into_bytes();
    let at = counted_byte
        .iter()
        .position(|&byte| byte == b'?')
        .expect("the mark stands after the count");
    counted_byte[at] = 0xff;
    let repeated = format!("junk line\nRUSTC=/other\n{ENV}");
    let equals = ENV.replace("RUSTC=/toolchain/bin/rustc", "RUSTC=/toolchain/bin/rustc=x");
    let record = r#"{"upstream": "other", "binary": {"path": "/genmc/build/bin/genmc", "x": 1}, "rustc": {"name": "nightly-2026-07-27", "toolchain": "/toolchain"}}"#;
    let txt = "genmc-join-production.txt";
    let log = "check-join-production.txt";
    let env = "genmc-join-production.env";
    let positive = Lane::new(POSITIVE, POSITIVE_GRAPH, "0");
    let kill = Some((DEPARTURE, KERNEL));
    let survived = (
        Verdict::Survived,
        "judge_case accepts the positive declaration".to_owned(),
        Some(3),
    );
    let unbuilt = (
        Verdict::NoVerdict,
        "no evidence that the kernel rebuilt".to_owned(),
        None,
    );
    let no_exit = (Verdict::NoVerdict, "no exit code".to_owned(), None);
    let command = |reason: &str| {
        (
            Verdict::NoVerdict,
            format!("the lane's build or command is not the declared one: {reason}"),
            None,
        )
    };
    let env_reason = "join-production ran with {'CASE': 'join-production', 'RUSTUP_TOOLCHAIN': \
'nightly-2026-07-27', 'RUSTC': '/toolchain/bin/rustc=x', 'RUSTC_WRAPPER': '', 'RUSTC_WORKSPACE_WRAPPER': ''}, \
not {'CASE': 'join-production', 'RUSTUP_TOOLCHAIN': 'nightly-2026-07-27', 'RUSTC': '/toolchain/bin/rustc', \
'RUSTC_WRAPPER': '', 'RUSTC_WORKSPACE_WRAPPER': ''}";
    let positive_42 = "join-production exited 42, declared positive";
    let judge = |lane: &Lane<'_>, kill, written: &[(&str, &[u8])], removed: &[&str]| {
        judged_over(lane, &declared, kill, written, removed).expect("the evidence is judged")
    };
    #[rustfmt::skip]
    let rows: Vec<(&str, Counted, Counted)> = vec![
        ("another checkout's log", judge(&positive, kill, &[(log, b"   Checking genmc-kernels v9.9.9 (/elsewhere)\n")], &[]), survived.clone()),
        ("another package", judge(&positive, kill, &[(log, b"   Compiling other v0.1.0\n    Checking kestrike v0.1.0\n")], &[]), unbuilt.clone()),
        ("no log", judge(&positive, kill, &[], &[log]), unbuilt.clone()),
        ("junk and a repeated name", judge(&positive, kill, &[(env, repeated.as_bytes())], &[]), survived.clone()),
        ("a value holding =", judge(&positive, kill, &[(env, equals.as_bytes())], &[]), command(env_reason)),
        ("an identity with other fields", judge(&Lane { record: Some(record), ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0") }, kill, &[], &[]),
         survived.clone()),
        ("replaced bytes and CRLF", judge(&positive, kill, &[(txt, &crlf), (log, b"\xfe\r\n    Checking genmc-kernels v0.0.0\r\n")], &[]),
         survived.clone()),
        ("a replaced byte before the version", judge(&positive, kill, &[(log, b"    Checking genmc-kernels \xffv0.0.0\n")], &[]), unbuilt.clone()),
        ("a replaced byte after the count", judge(&positive, kill, &[(txt, &counted_byte)], &[]),
         (Verdict::NoVerdict, "join-production prints 0 execution count lines; join-production prints 0 execution count lines".to_owned(), None)),
        ("lone CR", judge(&positive, kill, &[(txt, POSITIVE.replace('\n', "\r").as_bytes()), (log, b"x\r    Checking genmc-kernels v0.0.0\r")], &[]),
         survived.clone()),
        ("no rebuild before no exit", judge(&Lane { check: false, ..Lane::new(POSITIVE, POSITIVE_GRAPH, "x") }, kill, &[], &[]), unbuilt.clone()),
        ("configuration before rebuild", judge(&Lane { check: false, config: Some(r#"{"build": {"rustflags": []}}"#), ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0") }, kill, &[], &[]),
         command("the cargo configuration sets build.rustflags")),
        ("a kill without its graph", judge(&Lane::new(&killing, &killing_graph, "42"), kill, &[], &["genmc-join-production.dot"]),
         (Verdict::NoVerdict, format!("{positive_42}; join-production left no error graph"), None)),
        ("an empty failure", judge(&Lane::new(&killing, &killing_graph, "42"), Some(("", KERNEL)), &[], &[]),
         (Verdict::NoVerdict, positive_42.to_owned(), None)),
        ("an empty kernel", judge(&Lane::new(&killing, &killing_graph, "42"), Some((DEPARTURE, "")), &[], &[]),
         (Verdict::NoVerdict, positive_42.to_owned(), None)),
        ("a kill's count", judge(&Lane::new(&counted, &killing_graph, "42"), kill, &[], &[]),
         (Verdict::Killed, "judge_case accepts the violation declaration".to_owned(), Some(5))),
        ("an exit in Arabic-Indic digits", judge(&Lane::new(POSITIVE, POSITIVE_GRAPH, "\u{660}"), kill, &[], &[]), survived.clone()),
        ("an exit in a Kawi digit", judge(&Lane::new(POSITIVE, POSITIVE_GRAPH, "\u{11f50}"), kill, &[], &[]), no_exit.clone()),
        ("an exit in a Tangsa digit", judge(&Lane::new(POSITIVE, POSITIVE_GRAPH, "\u{16ac0}"), kill, &[], &[]), no_exit.clone()),
        ("an exit in a Nag Mundari digit", judge(&Lane::new(POSITIVE, POSITIVE_GRAPH, "\u{1e4f0}"), kill, &[], &[]), no_exit.clone()),
        ("a count in an Arabic-Indic digit", judge(&Lane::new(&POSITIVE.replace("explored: 3", "explored: \u{663}"), POSITIVE_GRAPH, "0"), kill, &[], &[]), survived.clone()),
        ("a count in a Kawi digit", judge(&Lane::new(&POSITIVE.replace("explored: 3", "explored: \u{11f53}"), POSITIVE_GRAPH, "0"), kill, &[], &[]),
         (Verdict::NoVerdict, "join-production prints 0 execution count lines; join-production prints 0 execution count lines".to_owned(), None)),
        ("an exit in two Kawi digits", judge(&Lane::new(POSITIVE, POSITIVE_GRAPH, "\u{11f54}\u{11f52}"), kill, &[], &[]), no_exit.clone()),
    ];
    for (row, found, wanted) in rows {
        assert_eq!(found, wanted, "{row}");
    }
    let long = POSITIVE.replace("explored: 3", &format!("explored: {}", "1".repeat(4301)));
    for (lane, written) in [
        (Lane::new(&long, POSITIVE_GRAPH, "0"), Vec::new()),
        (
            positive,
            vec![("genmc-join-production.intrinsics", b"\xff\n".as_slice())],
        ),
    ] {
        let result = judged_over(&lane, &declared, kill, &written, &[]);
        assert!(
            matches!(result, Err(crate::genmc::refusal::Error::Value(_))),
            "{result:?}"
        );
    }
}

/// A lane, its declaration, the command argument written over, that argument for an evidence directory,
/// and the outcome.
type CommandRow<'l, 'd> = (
    Lane<'l>,
    &'d Value,
    usize,
    Box<dyn Fn(&Path) -> String>,
    Counted,
);

/// A declaration without `options` gives no verdict with the missing key, a recorded path whose
/// resolution looks up a name with a NUL byte gives no verdict as a value error, a NUL in a component
/// the resolution leaves unread behind a self-link and a later `..` cancels leaves the command the
/// declared one, a declared package outside the checkout gives no verdict as a value error with the
/// manifest and the checkout root, and the kill attempt reads the package of the declaration file under
/// the root, apart from the package the command check reads from `declared`.
#[test]
fn a_genmc_command_check_quotes_its_key_and_value_errors() {
    let declared = declaration();
    let Value::Object(mut unoptioned) = declared.clone() else {
        panic!("the declaration is an object");
    };
    unoptioned.remove("options");
    let lane = Lane {
        argv: Some(vec!["/genmc/build/bin/genmc".into(), "x".into()]),
        ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0")
    };
    assert_eq!(
        judged(&lane, &Value::Object(unoptioned), Some(KERNEL)),
        (
            Verdict::NoVerdict,
            "the lane's build or command is not the declared one: 'options'".to_owned(),
            None
        )
    );
    let (killing, killing_graph) = named_violation(DEPARTURE);
    let Value::Object(mut moved) = declared.clone() else {
        panic!("the declaration is an object");
    };
    moved.insert(
        "package",
        Value::String("verification/genmc/other/kernels".into()),
    );
    let moved = Value::Object(moved);
    let other = root().join(format!("verification/genmc/other/run-{CASE}/Cargo.toml"));
    let written = |evidence: &Path, at: usize, argument: String, declared: &Value| {
        let mut argv = default_argv(evidence, declared);
        argv[at] = argument;
        fs::write(
            evidence.join(format!("genmc-{CASE}.argv")),
            format!("{}\n", argv.join("\n")),
        )
        .expect("the command writes");
    };
    let nul_graph = |evidence: &Path| {
        format!(
            "--dump-error-graph={}/bad\0/../genmc-{CASE}.dot",
            evidence.display()
        )
    };
    let nul_manifest = root()
        .join(format!(
            "verification/genmc/packages/bad\0/../run-{CASE}/Cargo.toml"
        ))
        .display()
        .to_string();
    let nul = "the lane's build or command is not the declared one: embedded null byte";
    let unread_nul = |evidence: &Path| {
        std::os::unix::fs::symlink("loop", evidence.join("loop")).expect("the link is made");
        format!(
            "--dump-error-graph={}/loop/bad\0/../../genmc-{CASE}.dot",
            evidence.display()
        )
    };
    let away = packaged("/kernels/pkg");
    let outside = format!(
        "the lane's build or command is not the declared one: '/kernels/run-{CASE}/Cargo.toml' is not \
         in the subpath of {} OR one path is relative and the other is absolute.",
        Text::from_os(root().as_os_str()).repr()
    );
    #[rustfmt::skip]
    let rows: Vec<CommandRow<'_, '_>> = vec![
        (Lane::new(POSITIVE, POSITIVE_GRAPH, "0"), &declared, 3, Box::new(nul_graph), (Verdict::NoVerdict, nul.to_owned(), None)),
        (Lane::new(POSITIVE, POSITIVE_GRAPH, "0"), &declared, 4, Box::new(move |_| nul_manifest.clone()),
         (Verdict::NoVerdict, nul.to_owned(), None)),
        (Lane::new(POSITIVE, POSITIVE_GRAPH, "0"), &declared, 3, Box::new(unread_nul),
         (Verdict::Survived, "judge_case accepts the positive declaration".to_owned(), Some(3))),
        (Lane::new(&killing, &killing_graph, "42"), &moved, 4, Box::new(move |_| other.display().to_string()),
         (Verdict::Killed, "judge_case accepts the violation declaration".to_owned(), Some(0))),
        (Lane::new(POSITIVE, POSITIVE_GRAPH, "0"), &away, 4, Box::new(|_| format!("/kernels/run-{CASE}/Cargo.toml")),
         (Verdict::NoVerdict, outside, None)),
    ];
    for (lane, declared, at, argument, wanted) in rows {
        let scratch = Scratch::new("genmc-command");
        lane.write(&scratch.0, declared);
        written(&scratch.0, at, argument(&scratch.0), declared);
        let code = case_exit(&scratch.0, CASE);
        let outcome = genmc_result(
            &root(),
            declared,
            CASE,
            Some((&Value::String(DEPARTURE.into()), KERNEL)),
            &scratch.0,
            true,
            code.as_ref(),
            |_| true,
        )
        .expect("the evidence is judged");
        assert_eq!(
            (
                outcome.verdict(),
                outcome.reason().to_owned(),
                outcome
                    .executions()
                    .map(|count| count.to_string().parse().expect("a count"))
            ),
            wanted
        );
    }
}

/// A row of the roots case: its name, the lane, the declaration, a file removed, whether the command
/// check gives roots, and the start of its reason.
type RootsRow<'l, 'd> = (&'l str, Lane<'l>, &'d Value, Option<&'l str>, bool, &'l str);

/// The reason of the roots' refusal for `CASE`.
fn moved_reason() -> String {
    format!(
        "the lane's build or command is not the declared one: {CASE} ran under another evidence \
         directory or checkout than the cases before it"
    )
}

/// A case whose command check passed carries its command's roots to the predicate whatever its outcome:
/// a verdict, no rebuild, no exit code and the judge's reasons. Each such row asks the predicate once
/// with the roots of the command check, and a predicate that refuses them turns the outcome into the
/// roots' refusal with no executions. A case whose command check refused it leaves the predicate
/// unasked, and so does a case the lane left no output for: its outcome is the same under a predicate
/// that would refuse. Each of those rows differs from the first in the one input it names.
#[test]
fn a_case_whose_command_check_passed_carries_its_roots_whatever_its_outcome() {
    let declared = declaration();
    let away = packaged("/kernels/pkg");
    let violated = violation(1);
    #[rustfmt::skip]
    let rows: [RootsRow<'_, '_>; 7] = [
        ("a verdict", Lane::new(POSITIVE, POSITIVE_GRAPH, "0"), &declared, None, true,
         "judge_case accepts the positive declaration"),
        ("no rebuild", Lane { check: false, ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0") }, &declared, None, true,
         "no evidence that the kernel rebuilt"),
        ("no exit code", Lane::new(POSITIVE, POSITIVE_GRAPH, "x"), &declared, None, true, "no exit code"),
        ("the judge's reasons", Lane::new(&violated, POSITIVE_GRAPH, "0"), &declared, None, true, "join-production "),
        ("a refused command", Lane { argv: Some(vec!["/elsewhere/genmc".into(), "x".into()]), ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0") },
         &declared, None, false, "the lane's build or command is not the declared one: join-production ran "),
        ("a package outside the checkout", Lane::new(POSITIVE, POSITIVE_GRAPH, "0"), &away, None, false,
         "the lane's build or command is not the declared one: '/kernels/run-join-production/Cargo.toml' "),
        ("no output", Lane::new(POSITIVE, POSITIVE_GRAPH, "0"), &declared, Some("genmc-join-production.txt"), false,
         "the lane left no output"),
    ];
    for (row, lane, declared, removed, carries, reason) in rows {
        let scratch = Scratch::new("genmc-roots");
        lane.write(&scratch.0, declared);
        if let Some(removed) = removed {
            fs::remove_file(scratch.0.join(removed)).expect("the file is removed");
        }
        let code = case_exit(&scratch.0, CASE);
        let judge = |admitted: bool| {
            let mut asked = Vec::new();
            let outcome = genmc_result(
                &root(),
                declared,
                CASE,
                None,
                &scratch.0,
                true,
                code.as_ref(),
                |roots| {
                    asked.push(roots.clone());
                    admitted
                },
            )
            .expect("the evidence is judged");
            (outcome, asked)
        };
        let (outcome, asked) = judge(true);
        assert!(
            outcome.reason().starts_with(reason),
            "{row}: {}",
            outcome.reason()
        );
        let wanted = carries.then(|| {
            checked_command(&root(), declared, CASE, &scratch.0).expect("the command check passes")
        });
        assert_eq!(asked, wanted.as_slice(), "{row}: the predicate's calls");
        let (refused, asked) = judge(false);
        assert_eq!(
            asked,
            wanted.as_slice(),
            "{row}: the refusing predicate's calls"
        );
        if carries {
            assert_eq!(
                (refused.verdict(), refused.reason(), refused.executions()),
                (Verdict::NoVerdict, moved_reason().as_str(), None),
                "{row}: moved"
            );
        } else {
            assert_eq!(refused, outcome, "{row}: an unasked predicate");
        }
    }
}

/// The predicate on the roots is asked once, with the roots of the passed command check, ahead of every
/// read of the judgment. The admitted controls establish that the roots' refusal takes precedence over
/// an observable failure of the judgment. The read-error control requires a failed probe, because root
/// can read the file despite its mode.
#[test]
fn a_case_whose_roots_the_predicate_refuses_gets_the_moved_outcome_ahead_of_its_judgment() {
    let declared = declaration();
    let unread = Scratch::new("genmc-admit");
    Lane::new(POSITIVE, POSITIVE_GRAPH, "0").write(&unread.0, &declared);
    fs::write(unread.0.join("genmc-join-production.intrinsics"), b"\xff\n")
        .expect("the intrinsics write");
    let unbuilt = Scratch::new("genmc-admit-unbuilt");
    let lane = Lane {
        check: false,
        ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0")
    };
    lane.write(&unbuilt.0, &declared);
    let judge = |evidence: &Path, admitted: bool| {
        let code = case_exit(evidence, CASE);
        let roots =
            checked_command(&root(), &declared, CASE, evidence).expect("the command check passes");
        let mut asked = Vec::new();
        let result = genmc_result(
            &root(),
            &declared,
            CASE,
            Some((&Value::String(DEPARTURE.into()), KERNEL)),
            evidence,
            true,
            code.as_ref(),
            |held| {
                asked.push(held.clone());
                admitted
            },
        );
        assert_eq!(asked, [roots], "the predicate's calls");
        result
    };
    for evidence in [&unread.0, &unbuilt.0] {
        let refused = judge(evidence, false).expect("the refused case is judged");
        assert_eq!(
            (refused.verdict(), refused.reason(), refused.executions()),
            (Verdict::NoVerdict, moved_reason().as_str(), None)
        );
    }
    let admitted = judge(&unread.0, true);
    assert!(
        matches!(admitted, Err(crate::genmc::refusal::Error::Value(_))),
        "{admitted:?}"
    );
    let admitted = judge(&unbuilt.0, true).expect("the admitted case is judged");
    assert_eq!(
        (admitted.verdict(), admitted.reason(), admitted.executions()),
        (
            Verdict::NoVerdict,
            "no evidence that the kernel rebuilt",
            None
        )
    );
    let denied = Scratch::new("genmc-admit-denied");
    Lane::new(POSITIVE, POSITIVE_GRAPH, "0").write(&denied.0, &declared);
    let output = denied.0.join("genmc-join-production.txt");
    fs::set_permissions(&output, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    if fs::read(&output).is_err() {
        let refused = judge(&denied.0, false).expect("the refused case is judged");
        assert_eq!(
            (refused.verdict(), refused.reason(), refused.executions()),
            (Verdict::NoVerdict, moved_reason().as_str(), None)
        );
        let admitted = judge(&denied.0, true);
        assert!(
            matches!(admitted, Err(crate::genmc::refusal::Error::Os(_))),
            "{admitted:?}"
        );
    }
}

/// The loom rules read the whole output: a summary counts without a `running` line, the first
/// summary that matches decides, a panic anywhere in the text kills where it reports the site, the
/// failure must stand in the first line of that same panic's message, a FAILED summary under exit 0 is
/// no kill, and an empty failure kills nothing.
#[test]
fn a_loom_result_reads_its_summary_and_panics_from_the_whole_output() {
    let summary = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured";
    let site = Some((FILL_MODEL, 333));
    let panic = |at: u32, message: &str| {
        format!("thread 't' panicked at {FILL_MODEL}:{at}:9:\n{message}\n")
    };
    let killed = (
        Verdict::Killed,
        format!("failed with '{RUN_FAILURE}' at {FILL_MODEL}:333"),
    );
    let other = (
        Verdict::NoVerdict,
        "failed with another text or at another assertion".to_owned(),
    );
    let passed = (Verdict::Survived, "one executed test passed".to_owned());
    let result = |text: &str, code, failure| {
        loom_result(text, Some(code), failure, true, site).expect("the run is read")
    };
    #[rustfmt::skip]
    let rows: Vec<(&str, Judged, Judged)> = vec![
        ("no running line", result("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured\n", 0, RUN_FAILURE), passed.clone()),
        ("two summaries", result("running 1 test\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n\
test result: FAILED. 0 passed; 1 failed; 0 ignored;\n", 0, RUN_FAILURE), passed),
        ("a panic before the run", result(&format!("{}running 1 test\n{summary}\n", panic(333, RUN_FAILURE)), 101, RUN_FAILURE), killed.clone()),
        ("a second panic", result(&format!("running 1 test\nthread 't' panicked at x.rs:1:1:\nother\n{}{summary}\n",
            panic(333, RUN_FAILURE)), 101, RUN_FAILURE), killed),
        ("site and failure apart", result(&format!("running 1 test\n{}{}{summary}\n", panic(333, "other"), panic(340, RUN_FAILURE)),
            101, RUN_FAILURE), other.clone()),
        ("the failure on a second line", result(&format!("running 1 test\n{}{RUN_FAILURE}\n{summary}\n", panic(333, "other")),
            101, RUN_FAILURE), other.clone()),
        ("exit 0", result(&format!("running 1 test\n{}{summary}\n", panic(333, RUN_FAILURE)), 0, RUN_FAILURE),
            (Verdict::NoVerdict, "the test crashed: its run ended without a summary".to_owned())),
        ("an empty failure", result(&format!("running 1 test\n{}{summary}\n", panic(333, RUN_FAILURE)), 101, ""), other),
    ];
    for (row, found, wanted) in rows {
        assert_eq!(found, wanted, "{row}");
    }
}

/// The kill attempt takes the entry's failure as its JSON value: a number Python reads as true is the one
/// check of the attempt, read as the text `7` and shown as Python's repr of the number in the reason,
/// and a number Python reads as false makes no attempt.
#[test]
fn a_genmc_failure_that_is_no_text_is_the_kill_attempt_s_check_as_it_stands() {
    let declared = declaration();
    let (killing, killing_graph) = named_violation(DEPARTURE);
    let scratch = Scratch::new("genmc-number");
    Lane::new(&killing, &killing_graph, "42").write(&scratch.0, &declared);
    let code = case_exit(&scratch.0, CASE);
    let judge = |failure: &str| {
        let failure = crate::json::parse(failure).expect("parses");
        genmc_result(
            &root(),
            &declared,
            CASE,
            Some((&failure, KERNEL)),
            &scratch.0,
            true,
            code.as_ref(),
            |_| true,
        )
        .expect("the evidence is judged")
    };
    let seven = judge("7");
    assert_eq!(seven.verdict(), Verdict::NoVerdict);
    assert!(
        seven
            .reason()
            .contains("the check 7 is the message of 0 check! invocations in "),
        "{}",
        seven.reason()
    );
    let zero = judge("0");
    assert_eq!(zero.verdict(), Verdict::NoVerdict);
    assert!(!zero.reason().contains("the check"), "{}", zero.reason());
    assert!(
        !zero.reason().contains(';'),
        "one attempt: {}",
        zero.reason()
    );
}

/// The graph, the check log and the intrinsics list are each the regular file the lookup of its path
/// names, and another entry there is no file and is not opened: a socket, whose open fails, a
/// directory, and a FIFO with no writer, whose open would wait. No graph refuses the kill, no check
/// log is no evidence of a rebuild, and no intrinsics list is an empty one, under which the positive
/// run survives.
#[test]
fn a_lane_entry_that_is_no_regular_file_reads_as_no_file() {
    use crate::genmc::case::tests::{in_time, socket_at};
    use crate::red_green::evidence::tests::mkfifo;
    let declared = declaration();
    let (killing, killing_graph) = named_violation(DEPARTURE);
    let kill = Some((DEPARTURE, KERNEL));
    let no_graph = (
        Verdict::NoVerdict,
        "join-production exited 42, declared positive; join-production left no error graph"
            .to_owned(),
        None,
    );
    let unbuilt = (
        Verdict::NoVerdict,
        "no evidence that the kernel rebuilt".to_owned(),
        None,
    );
    let survived = (
        Verdict::Survived,
        "judge_case accepts the positive declaration".to_owned(),
        Some(3),
    );
    let directory: fn(&Path) = |path| fs::create_dir(path).expect("the directory is made");
    type Plant = (&'static str, fn(&Path));
    let plants: [Plant; 3] = [
        ("a socket", socket_at),
        ("a directory", directory),
        ("a fifo", mkfifo),
    ];
    for (entry, plant) in plants {
        for (name, positive, wanted) in [
            ("genmc-join-production.dot", false, &no_graph),
            ("check-join-production.txt", true, &unbuilt),
            ("genmc-join-production.intrinsics", true, &survived),
        ] {
            let (declared, killing, killing_graph) =
                (declared.clone(), killing.clone(), killing_graph.clone());
            let found = in_time(move || {
                let lane = if positive {
                    Lane::new(POSITIVE, POSITIVE_GRAPH, "0")
                } else {
                    Lane::new(&killing, &killing_graph, "42")
                };
                judged_after(&lane, &declared, kill, |evidence| {
                    let path = evidence.join(name);
                    if path.exists() {
                        fs::remove_file(&path).expect("the lane's file is removed");
                    }
                    plant(&path);
                })
            });
            assert_eq!(
                found.expect("the evidence is judged"),
                *wanted,
                "{entry} at {name}"
            );
        }
    }
}

/// The exit file is opened by its name and read to its end, so a FIFO at its path holds the read until
/// a writer has opened and closed it: after a second with no writer the read still waits, it still
/// waits while a writer that has written `42` holds the FIFO open, and it gives 42 once that writer
/// closes. The empty text of a writer that writes nothing is no exit code.
#[test]
fn an_exit_file_that_is_a_fifo_is_read_once_a_writer_closes_it() {
    use crate::red_green::evidence::tests::mkfifo;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::{Duration, Instant};
    let scratch = Scratch::new("case-exit-fifo");
    let exit = scratch.0.join(format!("genmc-{CASE}.exit"));
    mkfifo(&exit);
    // A writer's open without blocking fails with ENXIO until a reader has the FIFO open.
    let writer = || {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let opened = fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&exit);
            match opened {
                Ok(writer) => return writer,
                Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {
                    assert!(Instant::now() < deadline, "a reader opens the FIFO in time");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("the FIFO opens for writing: {error}"),
            }
        }
    };
    for (written, wanted) in [("42\n", Some("42")), ("", None)] {
        let (sender, receiver) = channel();
        let evidence = scratch.0.clone();
        std::thread::spawn(move || {
            sender.send(case_exit(&evidence, CASE).map(|code| code.to_string()))
        });
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(1)),
            Err(RecvTimeoutError::Timeout),
            "the read waits for a writer"
        );
        let mut held = writer();
        held.write_all(written.as_bytes())
            .expect("the exit is written");
        assert_eq!(
            receiver.recv_timeout(Duration::from_millis(500)),
            Err(RecvTimeoutError::Timeout),
            "the read waits for the writer to close"
        );
        drop(held);
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(10)),
            Ok(wanted.map(str::to_owned)),
            "{written:?}"
        );
    }
}

/// A number of the judged texts is read in the decimal digits of Unicode 13.0. A count, an `ERROR`
/// line, an event's ids, a graph's error node and a panic's line, thread id and column match in
/// Arabic-Indic digits and do not match in Kawi digits, which Unicode assigned later: a line that does
/// not match is no count, no event and no panic, so the run it stands in earns no verdict from it, and
/// a text event or a graph node written in Kawi ids is no event of either set.
#[test]
fn a_digit_assigned_after_unicode_13_is_no_digit_of_a_judged_line() {
    let declared = declaration();
    let line = line_of(DEPARTURE);
    let (killing, graph) = named_violation(DEPARTURE);
    let digits = |zero: u32, number: usize| -> String {
        number
            .to_string()
            .bytes()
            .map(|digit| char::from_u32(zero + u32::from(digit - b'0')).expect("a digit"))
            .collect()
    };
    let (arabic, kawi) = (|n| digits(0x660, n), |n| digits(0x11f50, n));
    let at = format!("join_kernel.rs:{line}");
    let event = |zero: u32| format!("({}, {})", digits(zero, 0), digits(zero, 4));
    let extra = |zero: u32| format!("({}, {})", digits(zero, 1), digits(zero, 2));
    let with_text_event = |zero: u32| {
        killing.replace(
            "*** Verification unsuccesful.",
            &format!("\t{}: W x\n*** Verification unsuccesful.", extra(zero)),
        )
    };
    let killed = (
        Verdict::Killed,
        "judge_case accepts the violation declaration".to_owned(),
        Some(0),
    );
    let positive = "join-production exited 42, declared positive";
    let none = |reason: &str| (Verdict::NoVerdict, format!("{positive}; {reason}"), None);
    let judge =
        |text: &str, graph: &str| judged(&Lane::new(text, graph, "42"), &declared, Some(KERNEL));
    #[rustfmt::skip]
    let rows: Vec<(&str, Counted, Counted)> = vec![
        ("an ERROR line in Arabic-Indic digits", judge(&killing.replace(&at, &format!("join_kernel.rs:{}", arabic(line))), &graph), killed.clone()),
        ("an ERROR line in Kawi digits", judge(&killing.replace(&at, &format!("join_kernel.rs:{}", kawi(line))), &graph),
         none("join-production reports 0 ERROR events")),
        ("a graph's error node in Arabic-Indic digits", judge(&killing, &graph.replace(&at, &format!("join_kernel.rs:{}", arabic(line)))),
         none(&format!("join-production's graph marks errors [('0', '4', 'join_kernel.rs', '{}')], the run reported ('0', '4') at {at}", arabic(line)))),
        ("a graph's error node in Kawi digits", judge(&killing, &graph.replace(&at, &format!("join_kernel.rs:{}", kawi(line)))),
         none(&format!("join-production's graph marks errors [], the run reported ('0', '4') at {at}"))),
        ("event ids in Arabic-Indic digits", judge(&killing.replace("(0, 4): ERROR", &format!("{}: ERROR", event(0x660))),
            &graph.replace("\"(0, 4)\" [label", &format!("\"{}\" [label", event(0x660)))), killed.clone()),
        ("event ids in Kawi digits", judge(&killing.replace("(0, 4): ERROR", &format!("{}: ERROR", event(0x11f50))),
            &graph.replace("\"(0, 4)\" [label", &format!("\"{}\" [label", event(0x11f50)))),
         none("join-production reports 0 ERROR events")),
        ("a text event in Arabic-Indic ids that the graph lacks", judge(&with_text_event(0x660), &graph),
         none("join-production's graph holds other events than the run reported")),
        ("a text event in Kawi ids that the graph lacks", judge(&with_text_event(0x11f50), &graph), killed.clone()),
        ("a graph node in Kawi ids that the text lacks",
         judge(&killing, &graph.replace("}\n", &format!("\t\"{}\" [label=<W x>]\n}}\n", extra(0x11f50)))), killed.clone()),
    ];
    for (row, found, wanted) in rows {
        assert_eq!(found, wanted, "{row}");
    }
    // One field in Kawi digits, every other number in ASCII: each number of a pattern is read in the
    // digits of Unicode 13.0 on its own.
    let k = |n| kawi(n);
    let error_node = |first: &str, second: &str, number: &str| {
        graph.replace(
            "}\n",
            &format!(
                "\t\"({first}, {second})\" [label=<ERROR <FONT COLOR=\"gray\"> join_kernel.rs:{number}</FONT>>]\n}}\n"
            ),
        )
    };
    let text_event = |ids: &str| {
        killing.replace(
            "*** Verification unsuccesful.",
            &format!("\t({ids}): W x\n*** Verification unsuccesful."),
        )
    };
    let graph_event =
        |ids: &str| graph.replace("}\n", &format!("\t\"({ids})\" [label=<W x>]\n}}\n"));
    let no_error = || none("join-production reports 0 ERROR events");
    #[rustfmt::skip]
    let fields: Vec<(&str, Counted, Counted)> = vec![
        ("the first id of an ERROR line", judge(&killing.replace("(0, 4): ERROR", &format!("({}, 4): ERROR", k(0))), &graph), no_error()),
        ("the second id of an ERROR line", judge(&killing.replace("(0, 4): ERROR", &format!("(0, {}): ERROR", k(4))), &graph), no_error()),
        ("the first id of a text event", judge(&text_event(&format!("{}, 2", k(1))), &graph), killed.clone()),
        ("the second id of a text event", judge(&text_event(&format!("1, {}", k(2))), &graph), killed.clone()),
        ("a text event in ASCII ids that the graph lacks", judge(&text_event("1, 2"), &graph),
         none("join-production's graph holds other events than the run reported")),
        ("the first id of a graph node", judge(&killing, &graph_event(&format!("{}, 2", k(1)))), killed.clone()),
        ("the second id of a graph node", judge(&killing, &graph_event(&format!("1, {}", k(2)))), killed.clone()),
        ("a graph node in ASCII ids that the text lacks", judge(&killing, &graph_event("1, 2")),
         none("join-production's graph holds other events than the run reported")),
        ("the first id of a second error node", judge(&killing, &error_node(&k(0), "4", &line.to_string())), killed.clone()),
        ("the second id of a second error node", judge(&killing, &error_node("0", &k(4), &line.to_string())), killed.clone()),
        ("the line of a second error node", judge(&killing, &error_node("0", "4", &k(line))), killed.clone()),
        ("a second error node in ASCII", judge(&killing, &error_node("0", "4", &line.to_string())),
         none(&format!("join-production's graph marks errors [('0', '4', 'join_kernel.rs', '{line}'), ('0', '4', 'join_kernel.rs', '{line}')], \
the run reported ('0', '4') at {at}"))),
    ];
    for (row, found, wanted) in fields {
        assert_eq!(found, wanted, "{row}, alone in Kawi digits");
    }
    let failed = "running 1 test\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured\n";
    let site = Some((FILL_MODEL, 333));
    let loom = |text: &str| {
        loom_result(text, Some(101), RUN_FAILURE, true, site).expect("the run is read")
    };
    let kill = (
        Verdict::Killed,
        format!("failed with '{RUN_FAILURE}' at {FILL_MODEL}:333"),
    );
    let other = (
        Verdict::NoVerdict,
        "failed with another text or at another assertion".to_owned(),
    );
    for (zero, wanted) in [(0x30, &kill), (0x660, &kill), (0x11f50, &other)] {
        let number = digits(zero, 333);
        let at_line =
            format!("thread 't' panicked at {FILL_MODEL}:{number}:9:\n{RUN_FAILURE}\n{failed}");
        assert_eq!(loom(&at_line), *wanted, "a panic's line from U+{zero:X}");
        let beside = format!(
            "thread 't' ({number}) panicked at {FILL_MODEL}:333:{number}:\n{RUN_FAILURE}\n{failed}"
        );
        assert_eq!(
            loom(&beside),
            *wanted,
            "a panic's thread id and column from U+{zero:X}"
        );
        let thread = format!(
            "thread 't' ({number}) panicked at {FILL_MODEL}:333:9:\n{RUN_FAILURE}\n{failed}"
        );
        assert_eq!(
            loom(&thread),
            *wanted,
            "a panic's thread id alone from U+{zero:X}"
        );
        let column = format!(
            "thread 't' (7) panicked at {FILL_MODEL}:333:{number}:\n{RUN_FAILURE}\n{failed}"
        );
        assert_eq!(
            loom(&column),
            *wanted,
            "a panic's column alone from U+{zero:X}"
        );
    }
    for (zero, wanted) in [
        (0x30, "the test crashed: its run ended without a summary"),
        (0x660, "the test crashed: its run ended without a summary"),
        (0x11f50, "a build failure"),
    ] {
        let running = format!("running {} test\n", digits(zero, 1));
        assert_eq!(
            loom(&running),
            (Verdict::NoVerdict, wanted.to_owned()),
            "a running line from U+{zero:X}"
        );
    }
}

/// A graph argument that resolves to the declared graph's components under the root `//` is another
/// path than the declared graph, so the command is not the declared one and the positive run earns no
/// verdict.
#[test]
fn a_graph_argument_under_a_double_slash_root_gives_no_verdict() {
    let declared = declaration();
    let scratch = Scratch::new("genmc-root");
    let evidence = &scratch.0;
    let graph = evidence.join(format!("genmc-{CASE}.dot"));
    std::os::unix::fs::symlink("loop", evidence.join("loop")).expect("the link is made");
    std::os::unix::fs::symlink(
        format!("loop//{}", graph.display()),
        evidence.join("bridge"),
    )
    .expect("the link is made");
    let mut argv = default_argv(evidence, &declared);
    argv[3] = format!("--dump-error-graph={}/bridge", evidence.display());
    let lane = Lane {
        argv: Some(argv),
        ..Lane::new(POSITIVE, POSITIVE_GRAPH, "0")
    };
    lane.write(evidence, &declared);
    let code = case_exit(evidence, CASE);
    let outcome = genmc_result(
        &root(),
        &declared,
        CASE,
        None,
        evidence,
        true,
        code.as_ref(),
        |_| true,
    )
    .expect("the evidence is judged");
    let reason = format!(
        "the lane's build or command is not the declared one: join-production ran \
         ['/genmc/build/bin/genmc', '-rc11', '--disable-estimation', {}, ",
        Text::from(format!("--dump-error-graph={}/bridge", evidence.display())).repr()
    );
    assert_eq!(outcome.verdict(), Verdict::NoVerdict);
    assert!(
        outcome.reason().starts_with(&reason),
        "{}",
        outcome.reason()
    );
    assert_eq!(outcome.executions(), None);
}
