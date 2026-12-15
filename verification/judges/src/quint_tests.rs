use std::fs;
use std::os::unix::fs::symlink;

use super::*;

pub const STATEMENTS_AT: &str = "verification/statements/";

pub const LOCK: &str = "verification/quint/package-lock.json";
use crate::phase::tests::{Scratch, fresh};
use crate::tlc::tests::selected as words;

pub const CASE: &str = "verification/statements/keyops-safety.qnt";

pub const KEYOPS: &str = "--case verification/statements/keyops-safety.qnt --main keyopsSafety \
     --invariant safety --seed 1 --max-samples 20 --max-steps 10";

pub const MODULE: &str = "module keyopsSafety {\n  val safety = true\n  val _safety = true\n}\n";

pub fn tree() -> Scratch {
    let scratch = fresh();
    let statements = scratch.path().join(STATEMENTS_AT);
    fs::create_dir_all(&statements).expect("the statements directory");
    fs::write(scratch.path().join(CASE), MODULE).expect("a case module");
    scratch
}

fn selected(text: &str) -> Selectors {
    let scratch = tree();
    Selectors::parse(&words(text), scratch.path(), STATEMENTS_AT).expect("the selectors")
}

fn refused(text: &str, reason: &str) {
    let scratch = tree();
    let detail = Selectors::parse(&words(text), scratch.path(), STATEMENTS_AT)
        .expect_err("refused selectors")
        .detail;
    assert_eq!(detail, reason, "{text}");
}

#[test]
fn a_case_module_under_the_statements_is_selected_with_the_lanes_command() {
    let keyops = selected(KEYOPS);
    assert_eq!(keyops.case, CASE);
    assert_eq!(keyops.invariant, "safety");
    let quint = "/npm dir/node_modules/.bin/quint";
    assert_eq!(
        keyops.run(quint).expect("the command"),
        [
            quint,
            "run",
            CASE,
            "--main",
            "keyopsSafety",
            "--backend",
            "typescript",
            "--seed",
            "1",
            "--max-samples",
            "20",
            "--max-steps",
            "10",
            "--invariant",
            "safety",
            "--witnesses",
            "safety",
            "--verbosity",
            "1",
        ]
    );
    for relative in ["bin/quint", "./quint", "@quint", ""] {
        let detail = keyops.run(relative).expect_err("a refused path").detail;
        assert!(detail.contains("is no tool path"), "{relative}: {detail}");
    }
    let bounded = KEYOPS
        .replace("--max-samples 20", "--max-samples 9007199254740991")
        .replace("--max-steps 10", "--max-steps 9007199254740991")
        .replace("--seed 1", "--seed 18446744073709551615");
    let widest = selected(&bounded);
    assert_eq!(widest.samples, 9_007_199_254_740_991);
    assert_eq!(widest.steps, "9007199254740991");
    assert_eq!(widest.seed, "18446744073709551615");
    let underscored = selected(&KEYOPS.replace("--invariant safety", "--invariant _safety"));
    assert_eq!(underscored.invariant, "_safety");
}

#[test]
fn a_case_outside_the_statements_or_a_malformed_selector_is_refused() {
    let with = |from: &str, to: &str| KEYOPS.replace(from, to);
    let outside = "is not a file verification/statements/<name>.qnt";
    let decimal = |option: &str, value: &str, most: &str| {
        format!(
            "{option} {value} is no decimal number from 0 to {most} without a sign or a leading zero"
        )
    };
    let safe = "9007199254740991";
    let cases = [
        (
            with(CASE, "quint/keyops.qnt"),
            format!("--case quint/keyops.qnt {outside}"),
        ),
        (
            with(CASE, "verification/statements/../../quint/keyops.qnt"),
            format!("--case verification/statements/../../quint/keyops.qnt {outside}"),
        ),
        (
            with(CASE, "verification/statements/deep/keyops.qnt"),
            format!("--case verification/statements/deep/keyops.qnt {outside}"),
        ),
        (
            with(CASE, "verification/statements/.qnt"),
            format!("--case verification/statements/.qnt {outside}"),
        ),
        (
            with(CASE, "verification/statements/absent.qnt"),
            "--case verification/statements/absent.qnt is no regular file of the tree".to_owned(),
        ),
        (
            with("keyopsSafety", "keyops.Safety"),
            "--main keyops.Safety is no Quint name other than a Boolean literal".to_owned(),
        ),
        (
            with("--invariant safety", "--invariant 1safety"),
            "--invariant 1safety is no Quint name other than a Boolean literal".to_owned(),
        ),
        (
            with("--invariant safety", "--invariant true"),
            "--invariant true is no Quint name other than a Boolean literal".to_owned(),
        ),
        (
            with("--invariant safety", "--invariant false"),
            "--invariant false is no Quint name other than a Boolean literal".to_owned(),
        ),
        (
            with("--seed 1", "--seed 0x1"),
            decimal("--seed", "0x1", "18446744073709551615"),
        ),
        (
            with("--seed 1", "--seed 18446744073709551616"),
            decimal("--seed", "18446744073709551616", "18446744073709551615"),
        ),
        (
            with("--max-samples 20", "--max-samples 020"),
            decimal("--max-samples", "020", safe),
        ),
        (
            with("--max-samples 20", "--max-samples 0"),
            "--max-samples 0 runs no sample".to_owned(),
        ),
        (
            with("--max-steps 10", "--max-steps -1"),
            decimal("--max-steps", "-1", safe),
        ),
    ];
    for (text, reason) in cases {
        refused(&text, &reason);
    }
    for value in ["9007199254740992", "9007199254740993"] {
        for option in ["--max-samples", "--max-steps"] {
            let current = if option == "--max-steps" { "10" } else { "20" };
            let text = with(&format!("{option} {current}"), &format!("{option} {value}"));
            refused(&text, &decimal(option, value, safe));
        }
    }
    let scratch = tree();
    let link = scratch.path().join("verification/statements/linked.qnt");
    symlink(scratch.path().join(CASE), &link).expect("a link");
    let linked = with(CASE, "verification/statements/linked.qnt");
    let detail = Selectors::parse(&words(&linked), scratch.path(), STATEMENTS_AT)
        .expect_err("a linked case")
        .detail;
    assert_eq!(
        detail,
        "--case verification/statements/linked.qnt is no regular file of the tree"
    );
}

#[test]
fn a_linked_statements_directory_is_refused() {
    let scratch = fresh();
    let elsewhere = scratch.path().join("elsewhere");
    fs::create_dir(&elsewhere).expect("a sibling");
    fs::write(
        elsewhere.join("keyops-safety.qnt"),
        "module keyopsSafety {}\n",
    )
    .expect("a case");
    let root = scratch.path().join("root");
    fs::create_dir_all(root.join("verification")).expect("the verification directory");
    symlink(&elsewhere, root.join(STATEMENTS_AT.trim_end_matches('/')))
        .expect("a linked directory");
    let detail = Selectors::parse(&words(KEYOPS), &root, STATEMENTS_AT)
        .expect_err("a linked directory")
        .detail;
    assert_eq!(
        detail,
        "verification/statements is no directory of the tree"
    );
    let linked = scratch.path().join("linked");
    fs::create_dir(&linked).expect("a root");
    symlink(root.join("verification"), linked.join("verification")).expect("a link");
    let detail = Selectors::parse(&words(KEYOPS), &linked, STATEMENTS_AT)
        .expect_err("a linked parent")
        .detail;
    assert_eq!(detail, "verification is no directory of the tree");
}

fn declared(case: &str, models: &[(&str, &str)], invariant: &str) -> Judged<Selectors> {
    let scratch = tree();
    fs::write(scratch.path().join(CASE), case).expect("a case module");
    if !models.is_empty() {
        fs::create_dir(scratch.path().join(MODELS)).expect("the models directory");
    }
    for (name, text) in models {
        fs::write(scratch.path().join(MODELS).join(name), text).expect("a model");
    }
    let text = KEYOPS.replace("--invariant safety", &format!("--invariant {invariant}"));
    Selectors::parse(&words(&text), scratch.path(), STATEMENTS_AT)
}

#[test]
fn an_invariant_declared_by_a_val_or_def_of_the_case_or_a_model_it_imports_is_selected() {
    let importing = "module keyopsSafety {\n  import keyops.* from \"../../quint/keyops\"\n}\n";
    let keyops = "module keyops {\n  import store.* from \"./store\"\n  val safety = held\n}\n";
    let store = "module store {\n  pure def held = true\n  def reached(n) = n > 0\n}\n";
    let models = [("keyops.qnt", keyops), ("store.qnt", store)];
    for invariant in ["safety", "held", "reached"] {
        let chosen = declared(importing, &models, invariant).expect("a declared invariant");
        assert_eq!(chosen.invariant, invariant);
        let read: Vec<(&str, String)> = chosen
            .read()
            .iter()
            .map(|(file, digest)| (file.as_str(), digest.clone()))
            .collect();
        let digest = |text: &str| crate::tree::sha256(text.as_bytes());
        assert_eq!(
            read,
            [
                (CASE, digest(importing)),
                ("quint/keyops.qnt", digest(keyops)),
                ("quint/store.qnt", digest(store)),
            ]
        );
    }
    let own = "module keyopsSafety {\n  /* action safety = x' = 1 */\n  val safety = \"var safety\" != \"\"\n}\n";
    assert_eq!(
        declared(own, &[], "safety").expect("a val").invariant,
        "safety"
    );
}

#[test]
fn an_invariant_declared_by_an_action_or_by_no_val_or_def_is_refused() {
    let file = CASE;
    let kinds = [
        ("action step = x' = x + 1", "step", "action"),
        ("temporal live = always(ok)", "live", "temporal"),
        ("run trial = init.then(step)", "trial", "run"),
        ("var x: int", "x", "var"),
        ("const N: int", "N", "const"),
        (
            "action step = { nondet pick = oneOf(S) x' = pick }",
            "pick",
            "nondet",
        ),
    ];
    for (declaration, invariant, kind) in kinds {
        let case =
            format!("module keyopsSafety {{\n  val {invariant}2 = true\n  {declaration}\n}}\n");
        let detail = declared(&case, &[], invariant)
            .expect_err("another kind")
            .detail;
        assert_eq!(
            detail,
            format!(
                "--invariant {invariant} is declared by {kind} in {file}, not by val or def alone"
            )
        );
    }
    let both = "module keyopsSafety {\n  val step = true\n  action step = x' = 1\n}\n";
    let detail = declared(both, &[], "step")
        .expect_err("a val beside an action")
        .detail;
    assert_eq!(
        detail,
        format!("--invariant step is declared by action in {file}, not by val or def alone")
    );
    let imported = "module keyopsSafety {\n  import keyops.* from \"../../quint/keyops\"\n}\n";
    let model = [("keyops.qnt", "module keyops {\n  action step = x' = 1\n}\n")];
    let detail = declared(imported, &model, "step")
        .expect_err("an imported action")
        .detail;
    assert_eq!(
        detail,
        "--invariant step is declared by action in quint/keyops.qnt, not by val or def alone"
    );
    let absent = "--invariant safety is declared by no val or def of \
                  verification/statements/keyops-safety.qnt or the files it imports";
    for case in [
        "module keyopsSafety {}\n",
        "module keyopsSafety {\n  // val safety = true\n}\n",
        "module keyopsSafety {\n  /* val safety = true */\n}\n",
        "module keyopsSafety {\n  val other = \"val safety\"\n}\n",
        "module keyopsSafety {\n  val other = safety\n}\n",
    ] {
        let detail = declared(case, &[], "safety")
            .expect_err("no declaration")
            .detail;
        assert_eq!(detail, absent, "{case}");
    }
    for (case, what) in [
        (
            "module keyopsSafety {\n  /* val safety = true\n",
            "block comment",
        ),
        ("module keyopsSafety {\n  val safety = \"true\n", "string"),
    ] {
        let detail = declared(case, &[], "safety")
            .expect_err("an unclosed text")
            .detail;
        assert_eq!(detail, format!("{file} holds an unclosed {what}"));
    }
}

#[test]
fn a_file_of_more_distinct_imports_than_the_bound_is_refused() {
    let lines = |count: usize| -> String {
        (0..count)
            .map(|index| format!("  import m{index}.* from \"../../quint/m{index}\"\n"))
            .collect()
    };
    let case = format!(
        "module keyopsSafety {{\n{}  val safety = true\n}}\n",
        lines(IMPORTS + 1)
    );
    let detail = declared(&case, &[], "safety")
        .expect_err("too many imports")
        .detail;
    assert_eq!(detail, format!("{CASE} imports more than {IMPORTS} files"));
    let repeated = format!(
        "module keyopsSafety {{\n{}  val safety = true\n}}\n",
        "  import m0.* from \"../../quint/m0\"\n".repeat(IMPORTS + 1)
    );
    let detail = declared(&repeated, &[], "safety")
        .expect_err("an absent model")
        .detail;
    assert!(!detail.contains("imports more than"), "{detail}");
}

#[test]
fn an_import_outside_the_models_directory_is_refused() {
    let importing = |from: &str| {
        format!(
            "module keyopsSafety {{\n  import helper.* from \"{from}\"\n  val safety = true\n}}\n"
        )
    };
    let file = CASE;
    let outside = |from: &str, resolved: &str| {
        format!(
            "{file} imports \"{from}\", which resolves to {resolved}, not a file quint/<name>.qnt"
        )
    };
    let cases = [
        (
            "./helper",
            outside("./helper", "verification/statements/helper.qnt"),
        ),
        ("../helper", outside("../helper", "verification/helper.qnt")),
        (
            "../../quint/deep/keyops",
            outside("../../quint/deep/keyops", "quint/deep/keyops.qnt"),
        ),
        (
            "../../quint/keyops.qnt",
            outside("../../quint/keyops.qnt", "quint/keyops.qnt.qnt"),
        ),
        (
            "../../../quint/keyops",
            format!("{file} imports \"../../../quint/keyops\", which leaves the tree"),
        ),
    ];
    for (from, reason) in cases {
        let detail = declared(&importing(from), &[], "safety")
            .expect_err("outside")
            .detail;
        assert_eq!(detail, reason, "{from}");
    }
    let long = "a".repeat(IMPORT + 1);
    let detail = declared(&importing(&long), &[], "safety")
        .expect_err("a long import")
        .detail;
    assert_eq!(
        detail,
        format!("{file} imports a path of more than {IMPORT} bytes")
    );
    let nested = [(
        "keyops.qnt",
        "module keyops {\n  import helper.* from \"../verification/statements/helper\"\n}\n",
    )];
    let detail = declared(&importing("../../quint/keyops"), &nested, "safety")
        .expect_err("a transitive import outside")
        .detail;
    assert_eq!(
        detail,
        "quint/keyops.qnt imports \"../verification/statements/helper\", which resolves to \
         verification/statements/helper.qnt, not a file quint/<name>.qnt"
    );
    let detail = declared(
        &importing("../../quint/absent"),
        &[("keyops.qnt", "")],
        "safety",
    )
    .expect_err("an absent model")
    .detail;
    assert_eq!(
        detail,
        format!("{file} imports quint/absent.qnt, which is no regular file of the tree")
    );
    let scratch = tree();
    fs::write(scratch.path().join(CASE), importing("../../quint/keyops")).expect("a case");
    fs::create_dir(scratch.path().join(MODELS)).expect("the models directory");
    fs::write(scratch.path().join("kept.qnt"), "module keyops {}\n").expect("a model");
    symlink(
        scratch.path().join("kept.qnt"),
        scratch.path().join("quint/keyops.qnt"),
    )
    .expect("a link");
    let detail = Selectors::parse(&words(KEYOPS), scratch.path(), STATEMENTS_AT)
        .expect_err("a linked model")
        .detail;
    assert_eq!(
        detail,
        format!("{file} imports quint/keyops.qnt, which is no regular file of the tree")
    );
    fs::remove_file(scratch.path().join("quint/keyops.qnt")).expect("the link");
    fs::remove_dir(scratch.path().join(MODELS)).expect("the models directory");
    symlink(
        scratch.path().join(STATEMENTS_AT),
        scratch.path().join("quint"),
    )
    .expect("a linked directory");
    let detail = Selectors::parse(&words(KEYOPS), scratch.path(), STATEMENTS_AT)
        .expect_err("a linked models directory")
        .detail;
    assert_eq!(detail, "quint is no directory of the tree");
}

#[test]
fn the_probes_read_one_version_line() {
    assert_eq!(node_version("v24.22.3\n"), Some(("v24.22.3", "24.22.3")));
    assert_eq!(quint_version("0.33.0\n"), Some(("0.33.0", "0.33.0")));
    for out in ["", "0.33.0", "0.33.0\n0.33.0\n", "quint 0.33.0\n", "\n"] {
        assert_eq!(quint_version(out), None, "{out:?}");
        assert_eq!(node_version(out), None, "{out:?}");
    }
    assert_eq!(node_version("24.22.3\n"), None);
    assert_eq!(
        search("/tools/node/bin/node", "/usr/bin:/bin").expect("a PATH"),
        "/tools/node/bin:/usr/bin:/bin"
    );
    assert_eq!(
        search("/tools/node/bin/node", "").expect("a PATH"),
        "/tools/node/bin"
    );
    let detail = search("/tools/node/bin/nodejs", "/bin")
        .expect_err("another name")
        .detail;
    assert_eq!(
        detail,
        "/tools/node/bin/nodejs is not named node, the name quint's #! line starts"
    );
    let detail = search("/a:b/node", "/bin").expect_err("a colon").detail;
    assert_eq!(detail, "/a:b/node has no absolute directory to put on PATH");
    for node in ["tools/node", "node"] {
        let detail = search(node, "/usr/bin")
            .expect_err("a relative node")
            .detail;
        assert_eq!(
            detail,
            format!("{node} has no absolute directory to put on PATH")
        );
    }
}

pub const EXAMPLE: &str = "An example execution:

[State 0]
{
  keyopsSafety::keyops::turn: 0
}

";

pub const PASSED_RUN: &str = "[ok] No violation found (84ms at 238 traces/second).
Trace length statistics: max=5, min=5, average=5.00
You may increase --max-samples and --max-steps.
Use --verbosity to produce more (or less) output.
Witnesses:
safety was witnessed in 20 trace(s) out of 20 explored (100.00%)
Use --seed=0x1 --backend=typescript to reproduce.
";

pub const VIOLATION_RUN: &str = "An example execution:
[violation] Found an issue (19ms at 53 traces/second).
Use --verbosity=3 to show executions.
Witnesses:
safety was witnessed in 1 trace(s) out of 1 explored (100.00%)
Use --seed=0x1 --backend=typescript to reproduce.
";

pub const TYPE_ERROR: &str = "
 Error [QNT000]: Incompatible tails for rows with disjoint fields: {} and { | tail__t1548 }

  at verification/statements/keyops-bad.qnt:3:16
  3:   val broken = st.clockk < 1
                    ^^^^^^^^^

error: typechecking failed
";

const PARSE_ERROR: &str = "
 Error [QNT000]: mismatched input '}' expecting {'{', 'val', 'pure'}

  at verification/statements/keyops-syn.qnt:4:1
  4: }
     ^

error: parsing failed
";

const RUNTIME_OUT: &str = "[error] Runtime error (5ms at 200 traces/second).\n";

const RUNTIME_ERR: &str = "
 Error [QNT503]: Division by zero

  at verification/statements/runtime.qnt:5:13
  5:   val inv = 1 / x > 0
                 ^^^^^

error: Runtime error
";

fn judged(code: i32, out: &str, err: &str) -> Verdict {
    verdict(code, out, err, &selected(KEYOPS))
}

#[test]
fn an_invariant_witnessed_in_every_sample_is_credited() {
    let credited = Verdict::new(
        Outcome::Credited,
        "Quint: safety was witnessed in 20 trace(s) out of 20 explored",
    );
    assert_eq!(judged(0, &format!("{EXAMPLE}{PASSED_RUN}"), ""), credited);
    let quoted = EXAMPLE.replace(
        "  keyopsSafety::keyops::turn: 0\n",
        "  keyopsSafety::keyops::turn: 0,\n  keyopsSafety::keyops::msg: \"job was witnessed in \
         staging\"\n",
    );
    assert_eq!(judged(0, &format!("{quoted}{PASSED_RUN}"), ""), credited);
}

#[test]
fn a_violation_is_a_mismatch_naming_the_rows_invariant() {
    assert_eq!(
        judged(1, VIOLATION_RUN, "error: Invariant violated\n"),
        Verdict::new(Outcome::Mismatch, "Quint: invariant safety is violated")
    );
    let bare = judged(1, "", "error: Invariant violated\n");
    assert_eq!(bare.outcome, Outcome::ToolFailure, "{}", bare.detail);
}

#[test]
fn a_run_short_of_its_samples_is_an_unmet_witness() {
    let explored = PASSED_RUN.replace(
        "in 20 trace(s) out of 20 explored",
        "in 19 trace(s) out of 19 explored",
    );
    let hit = PASSED_RUN.replace("in 20 trace(s)", "in 7 trace(s)");
    let cases = [
        (explored, "unmet witness: Quint explored 19 traces of 20"),
        (
            hit,
            "unmet witness: Quint's witness count is 7 of 20 traces",
        ),
    ];
    for (out, detail) in cases {
        let found = judged(0, &out, "");
        assert_eq!(found, Verdict::new(Outcome::Mismatch, detail));
        assert!(!found.detail.contains("safety"), "{}", found.detail);
    }
    for counts in [
        "in 21 trace(s) out of 20 explored",
        "in 21 trace(s) out of 21 explored",
    ] {
        let out = PASSED_RUN.replace("in 20 trace(s) out of 20 explored", counts);
        assert_eq!(
            judged(0, &out, "").outcome,
            Outcome::ToolFailure,
            "{counts}"
        );
    }
}

#[test]
fn a_quint_error_is_a_tool_failure_though_quint_exits_1() {
    let passed = format!("{EXAMPLE}{PASSED_RUN}");
    let cases = [
        (1, "", TYPE_ERROR, "Error [QNT000]: Incompatible tails"),
        (1, "", PARSE_ERROR, "Error [QNT000]: mismatched input"),
        (
            1,
            RUNTIME_OUT,
            RUNTIME_ERR,
            "Error [QNT503]: Division by zero",
        ),
        (
            1,
            "[DEBUG] generating undefined expr to fill hole in: st.clock<\n",
            PARSE_ERROR,
            "Error [QNT000]: mismatched input",
        ),
        (
            0,
            &format!("{passed} Error [QNT000]: a typed line\n"),
            "",
            "Error [QNT000]: a typed line",
        ),
        (
            1,
            VIOLATION_RUN,
            "error: Invariant violated\n Error [QNT000]: a typed line\n",
            "Error [QNT000]: a typed line",
        ),
    ];
    for (code, out, err, line) in cases {
        let found = judged(code, out, err);
        assert_eq!(found.outcome, Outcome::ToolFailure, "{out}");
        let expected = format!("Quint reported an error: {line}");
        assert!(found.detail.starts_with(&expected), "{}", found.detail);
    }
}

#[test]
fn output_outside_the_decision_lines_is_a_tool_failure() {
    let passed = format!("{EXAMPLE}{PASSED_RUN}");
    let other = PASSED_RUN.replace("safety was witnessed", "broken was witnessed");
    let doubled =
        format!("{PASSED_RUN}safety was witnessed in 20 trace(s) out of 20 explored (100.00%)\n");
    let unpassed = PASSED_RUN.replace("[ok] No violation found (84ms at 238 traces/second).\n", "");
    let both = format!("{PASSED_RUN}[violation] Found an issue (19ms at 53 traces/second).\n");
    let flagged = format!("{passed}[violation]\n");
    let twice = format!("{passed}[ok] No violation found (1ms at 1 traces/second).\n");
    let violated_twice = format!("{VIOLATION_RUN}[ok] No violation found (1ms).\n");
    let unknown = "error: [QNT404] Name 'safety' not found\nerror: Argument error\n";
    let outside = |code: i32, line: &str| {
        format!("Quint exited {code} with output outside its decision lines: {line}")
    };
    let cut = |code: i32| format!("Quint exited {code} with a result line cut before its end");
    let cases = [
        (0, other.as_str(), "", outside(0, "no error line")),
        (0, doubled.as_str(), "", outside(0, "no error line")),
        (0, both.as_str(), "", outside(0, "no error line")),
        (0, flagged.as_str(), "", cut(0)),
        (0, twice.as_str(), "", outside(0, "no error line")),
        (0, unpassed.as_str(), "", outside(0, "no error line")),
        (
            0,
            PASSED_RUN,
            "error: Invariant violated\n",
            outside(0, "error: Invariant violated"),
        ),
        (
            0,
            passed.as_str(),
            unknown,
            outside(0, "error: [QNT404] Name 'safety' not found"),
        ),
        (
            0,
            &format!("{passed}error: [QNT404] Name 'safety' not found\n"),
            "",
            outside(0, "no error line"),
        ),
        (0, passed.as_str(), "[violation]\n", cut(0)),
        (
            0,
            passed.as_str(),
            "[ok] No violation found (1ms).\n",
            outside(0, "no error line"),
        ),
        (1, PASSED_RUN, "", outside(1, "no error line")),
        (
            0,
            VIOLATION_RUN,
            "error: Invariant violated\n",
            outside(0, "error: Invariant violated"),
        ),
        (1, VIOLATION_RUN, "", outside(1, "no error line")),
        (
            1,
            violated_twice.as_str(),
            "error: Invariant violated\n",
            outside(1, "error: Invariant violated"),
        ),
        (
            1,
            &format!("{VIOLATION_RUN}error: Invariant violated\n"),
            "",
            outside(1, "no error line"),
        ),
        (
            1,
            VIOLATION_RUN,
            "error: Invariant violated\nerror: Argument error\n",
            outside(1, "error: Invariant violated"),
        ),
        (
            1,
            "",
            unknown,
            outside(1, "error: [QNT404] Name 'safety' not found"),
        ),
        (0, "", "", outside(0, "no error line")),
    ];
    for (code, out, err, reason) in cases {
        assert_eq!(judged(code, out, err), refuse(reason), "{out}\n{err}");
    }
}

#[test]
fn a_passing_run_beside_one_error_line_on_either_stream_is_a_tool_failure() {
    let passed = format!("{EXAMPLE}{PASSED_RUN}");
    let outside =
        |line: &str| format!("Quint exited 0 with output outside its decision lines: {line}");
    for line in [
        "error: [QNT404] Name 'safety' not found",
        "error: Argument error",
    ] {
        let printed = format!("{passed}{line}\n");
        let reported = format!("{line}\n");
        let on_out = judged(0, &printed, "");
        assert_eq!(on_out, refuse(outside("no error line")), "{line} on stdout");
        let on_err = judged(0, &passed, &reported);
        assert_eq!(on_err, refuse(outside(line)), "{line} on stderr");
    }
}

const RUNTIME_BANNER: &str = "[error] Runtime error (4ms at 250 traces/second).\n";

#[test]
fn an_error_result_banner_vetoes_a_pass_or_a_violation_on_either_stream() {
    let banner = refuse(format!(
        "Quint printed an error result: {}",
        RUNTIME_BANNER.trim_end()
    ));
    let passed = format!("{PASSED_RUN}{RUNTIME_BANNER}");
    let violated = format!("{VIOLATION_RUN}{RUNTIME_BANNER}");
    let err = "error: Invariant violated\n";
    assert_eq!(judged(0, &passed, ""), banner);
    assert_eq!(judged(0, PASSED_RUN, RUNTIME_BANNER), banner);
    assert_eq!(judged(1, &violated, err), banner);
    let both = format!("{RUNTIME_BANNER}{err}");
    assert_eq!(judged(1, VIOLATION_RUN, &both), banner);
}

#[test]
fn a_result_or_witness_line_cut_before_its_end_is_a_tool_failure() {
    let cut = |code: i32| {
        refuse(format!(
            "Quint exited {code} with a result line cut before its end"
        ))
    };
    let pass = "[ok] No violation found (84ms at 238 traces/second).";
    for short in [
        "[ok] No violation found (",
        "[ok] No violation found (84ms",
        "[ok]",
    ] {
        let out = PASSED_RUN.replace(pass, short);
        assert_eq!(judged(0, &out, ""), cut(0), "{short}");
    }
    let found = "[violation] Found an issue (19ms at 53 traces/second).";
    for short in [
        "[violation] Found an issue (",
        "[violation] Found an issue (19ms",
    ] {
        let out = VIOLATION_RUN.replace(found, short);
        let err = "error: Invariant violated\n";
        assert_eq!(judged(1, &out, err), cut(1), "{short}");
    }
    let bare = format!("{VIOLATION_RUN}[ok]\n");
    assert_eq!(judged(1, &bare, "error: Invariant violated\n"), cut(1));
    let witness = "explored (100.00%)";
    for short in ["explored (", "explored (100.00", "explored (%)"] {
        let out = PASSED_RUN.replace(witness, short);
        let found = judged(0, &out, "");
        assert_eq!(
            found.outcome,
            Outcome::ToolFailure,
            "{short}: {}",
            found.detail
        );
    }
}

#[test]
fn a_witness_line_on_standard_error_refuses_a_pass() {
    let line = "safety was witnessed in 20 trace(s) out of 20 explored (100.00%)";
    assert_eq!(
        judged(0, PASSED_RUN, &format!("{line}\n")),
        refuse(format!(
            "Quint printed a witness line on standard error: {line}"
        ))
    );
}

const MULTILINE_DEFAULT: &str = "An example execution:

[State 0]
{
  s:
    \"a
safety was witnessed in 1 trace(s) out of 1 explored (100.00%)
[ok] No violation found (1ms).
error: x\"
}

[ok] No violation found (5ms at 400 traces/second).
Trace length statistics: max=2, min=2, average=2.00
You may increase --max-samples and --max-steps.
Use --verbosity to produce more (or less) output.
Witnesses:
safety was witnessed in 2 trace(s) out of 2 explored (100.00%)
Use --seed=0x1 --backend=typescript to reproduce.
";

const MULTILINE_QUIET: &str = "[ok] No violation found (5ms at 400 traces/second).
Witnesses:
safety was witnessed in 2 trace(s) out of 2 explored (100.00%)
Use --seed=0x1 --backend=typescript to reproduce.
";

#[test]
fn a_multiline_state_value_decides_nothing_at_the_commands_verbosity() {
    let two = selected(&KEYOPS.replace("--max-samples 20", "--max-samples 2"));
    let quiet = verdict(0, MULTILINE_QUIET, "", &two);
    assert_eq!(quiet.outcome, Outcome::Credited, "{}", quiet.detail);
    let loud = verdict(0, MULTILINE_DEFAULT, "", &two);
    assert_eq!(loud.outcome, Outcome::ToolFailure, "{}", loud.detail);
    let command = two.run("/npm/quint").expect("the command");
    assert_eq!(command[command.len() - 2..], ["--verbosity", "1"]);
}

#[test]
fn a_main_module_that_the_case_file_does_not_declare_is_refused() {
    let importing = "module keyopsSafety {\n  import keyops.* from \"../../quint/keyops\"\n}\n";
    let keyops = "module keyops {\n  val safety = true\n}\n";
    let scratch = tree();
    fs::write(scratch.path().join(CASE), importing).expect("a case module");
    fs::create_dir(scratch.path().join(MODELS)).expect("the models directory");
    fs::write(scratch.path().join(MODELS).join("keyops.qnt"), keyops).expect("a model");
    let text = KEYOPS.replace("--main keyopsSafety", "--main keyops");
    let detail = Selectors::parse(&words(&text), scratch.path(), STATEMENTS_AT)
        .expect_err("a module of a model")
        .detail;
    assert_eq!(
        detail,
        format!("--main keyops is no module that {CASE} declares")
    );
    let quoted = "module keyopsSafety {\n  val safety = \"module keyops\" != \"\"\n}\n";
    fs::write(scratch.path().join(CASE), quoted).expect("a case module");
    assert!(Selectors::parse(&words(&text), scratch.path(), STATEMENTS_AT).is_err());
    assert!(Selectors::parse(&words(KEYOPS), scratch.path(), STATEMENTS_AT).is_ok());
}

#[test]
fn a_hash_bang_line_a_bare_carriage_return_or_a_glued_number_is_refused() {
    let cases = [
        (
            "#!/x /*\nmodule keyopsSafety {\n  action safety = true\n}\n*/\n",
            "opens with a #! line, which Quint reads as one token",
        ),
        (
            "module keyopsSafety {\n  // note\raction safety = true\n  val safety = true\n}\n",
            "holds a carriage return outside a CRLF line end, which Quint reads as a line end",
        ),
        (
            "module keyopsSafety {\n  val x = 1_0action safety = true\n  val safety = true\n}\n",
            "holds 1_0action, which is no Quint number and which Quint reads as a number and a \
             name",
        ),
    ];
    for (text, reason) in cases {
        let detail = declared(text, &[], "safety")
            .expect_err("a refused case")
            .detail;
        assert_eq!(detail, format!("{CASE} {reason}"), "{text:?}");
    }
    let importing = "module keyopsSafety {\n  import keyops.* from \"../../quint/keyops\"\n}\n";
    let keyops = "module keyops {\n  // note\raction safety = true\n  val safety = true\n}\n";
    let detail = declared(importing, &[("keyops.qnt", keyops)], "safety")
        .expect_err("a refused model")
        .detail;
    assert_eq!(
        detail,
        "quint/keyops.qnt holds a carriage return outside a CRLF line end, which Quint reads as \
         a line end"
    );
    for text in [
        "module keyopsSafety {\r\n  val x = 1_000 + 0x1F + 0\r\n  val safety = x > 0\r\n}\r\n",
        "module keyopsSafety {\n  val x = 10\n  val safety = x > 0\n}\n",
    ] {
        assert!(declared(text, &[], "safety").is_ok(), "{text:?}");
    }
}

#[test]
fn a_mutant_that_changes_the_declaration_or_imports_is_read_again_on_the_copy() {
    let scratch = tree();
    let chosen =
        Selectors::parse(&words(KEYOPS), scratch.path(), STATEMENTS_AT).expect("the selectors");
    chosen
        .prepare(scratch.path())
        .expect("the copy as the tree holds it");
    let mutants = [
        (
            MODULE.replace("val safety = true", "action safety = true"),
            "--invariant safety is declared by action in verification/statements/keyops-safety.qnt, \
             not by val or def alone",
        ),
        (
            MODULE.replace(
                "  val safety = true\n",
                "  import other.* from \"./other\"\n  val safety = true\n",
            ),
            "verification/statements/keyops-safety.qnt imports \"./other\", which resolves to \
             verification/statements/other.qnt, not a file quint/<name>.qnt",
        ),
    ];
    for (mutated, reason) in mutants {
        fs::write(scratch.path().join(CASE), &mutated).expect("a mutated copy");
        let detail = chosen.prepare(scratch.path()).expect_err("a mutant").detail;
        assert_eq!(detail, reason, "{mutated}");
    }
}

const NOT_BOOLEAN: &str = "/opt/npm/node_modules/@informalsystems/quint/dist/src/runtime/impl/runtimeValue.js:404
            throw new Error('Expected a Boolean value');
                  ^

Error: Expected a Boolean value
    at RuntimeValueInt.toBool (/opt/npm/node_modules/@informalsystems/quint/dist/src/runtime/impl/runtimeValue.js:404:19)
    at isTrue (/opt/npm/node_modules/@informalsystems/quint/dist/src/runtime/impl/evaluator.js:415:43)

Node.js v24.22.3
";

#[test]
fn an_integer_val_named_as_the_invariant_is_not_credited() {
    let scratch = tree();
    let module = "module keyopsSafety {\n  val safety = 1\n}\n";
    fs::write(scratch.path().join(CASE), module).expect("a case module");
    let chosen =
        Selectors::parse(&words(KEYOPS), scratch.path(), STATEMENTS_AT).expect("a declared val");
    let found = verdict(1, "", NOT_BOOLEAN, &chosen);
    assert_eq!(found.outcome, Outcome::ToolFailure, "{}", found.detail);
}
