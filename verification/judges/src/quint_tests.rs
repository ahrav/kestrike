use std::collections::BTreeMap;
use std::fs;

use super::*;
use crate::phase::tests::{Scratch, fresh};

pub fn words(text: &str) -> BTreeMap<String, String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    words
        .chunks(2)
        .map(|pair| (pair[0].to_owned(), pair[1].to_owned()))
        .collect()
}

pub const CASE: &str = "verification/statements/keyops-safety.qnt";

pub const KEYOPS: &str = "--case verification/statements/keyops-safety.qnt --main keyopsSafety \
     --invariant safety --seed 1 --max-samples 20 --max-steps 10";

pub fn tree() -> Scratch {
    let scratch = fresh();
    let statements = scratch.path().join(STATEMENTS);
    fs::create_dir_all(&statements).expect("the statements directory");
    fs::write(scratch.path().join(CASE), "module keyopsSafety {}\n").expect("a case module");
    scratch
}

fn selected(text: &str) -> Selectors {
    let scratch = tree();
    Selectors::parse(&words(text), scratch.path()).expect("the selectors")
}

fn refused(text: &str, reason: &str) {
    let scratch = tree();
    let detail = Selectors::parse(&words(text), scratch.path())
        .expect_err("refused selectors")
        .detail;
    assert_eq!(detail, reason, "{text}");
}

#[test]
fn a_case_module_under_the_statements_is_selected_with_the_lanes_command() {
    let keyops = selected(KEYOPS);
    assert_eq!(keyops.case(), CASE);
    assert_eq!(keyops.invariant(), "safety");
    assert_eq!(
        keyops.run("/npm/node_modules/.bin/quint").join(" "),
        "/npm/node_modules/.bin/quint run verification/statements/keyops-safety.qnt --main \
         keyopsSafety --backend typescript --seed 1 --max-samples 20 --max-steps 10 --invariant \
         safety --witnesses safety"
    );
}

#[test]
fn a_case_outside_the_statements_or_a_malformed_selector_is_refused() {
    let with = |from: &str, to: &str| KEYOPS.replace(from, to);
    let outside = "is not a file verification/statements/<name>.qnt";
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
            "--main keyops.Safety is no Quint name".to_owned(),
        ),
        (
            with("--invariant safety", "--invariant 1safety"),
            "--invariant 1safety is no Quint name".to_owned(),
        ),
        (
            with("--seed 1", "--seed 0x1"),
            "--seed 0x1 is no decimal number".to_owned(),
        ),
        (
            with("--max-samples 20", "--max-samples 020"),
            "--max-samples 020 is no decimal number".to_owned(),
        ),
        (
            with("--max-samples 20", "--max-samples 0"),
            "--max-samples 0 runs no sample".to_owned(),
        ),
        (
            with("--max-steps 10", "--max-steps -1"),
            "--max-steps -1 is no decimal number".to_owned(),
        ),
    ];
    for (text, reason) in cases {
        refused(&text, &reason);
    }
    let scratch = tree();
    let link = scratch.path().join("verification/statements/linked.qnt");
    std::os::unix::fs::symlink(scratch.path().join(CASE), &link).expect("a link");
    let linked = with(CASE, "verification/statements/linked.qnt");
    let detail = Selectors::parse(&words(&linked), scratch.path())
        .expect_err("a linked case")
        .detail;
    assert_eq!(
        detail,
        "--case verification/statements/linked.qnt is no regular file of the tree"
    );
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
    assert_eq!(detail, "/a:b/node has no directory to put on PATH");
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

fn judged(code: i32, out: &str, err: &str) -> Verdict {
    verdict(code, out, err, &selected(KEYOPS))
}

#[test]
fn an_invariant_witnessed_in_every_sample_is_credited() {
    assert_eq!(
        judged(0, &format!("{EXAMPLE}{PASSED_RUN}"), ""),
        Verdict::new(
            Outcome::Credited,
            "Quint: safety was witnessed in 20 trace(s) out of 20 explored"
        )
    );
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
    assert_eq!(
        judged(0, &explored, ""),
        Verdict::new(Outcome::Mismatch, "Quint explored 19 traces of 20")
    );
    let hit = PASSED_RUN.replace("in 20 trace(s)", "in 7 trace(s)");
    assert_eq!(
        judged(0, &hit, ""),
        Verdict::new(
            Outcome::Mismatch,
            "Quint: safety was witnessed in 7 traces of 20"
        )
    );
}

#[test]
fn a_parse_or_type_error_is_a_tool_failure_though_quint_exits_1() {
    for (err, line) in [
        (TYPE_ERROR, "Error [QNT000]: Incompatible tails"),
        (PARSE_ERROR, "Error [QNT000]: mismatched input"),
    ] {
        let found = judged(1, "", err);
        assert_eq!(found.outcome, Outcome::ToolFailure);
        let expected = format!("Quint reported a parse or type error: {line}");
        assert!(found.detail.starts_with(&expected), "{}", found.detail);
    }
    let found = judged(
        1,
        "[DEBUG] generating undefined expr to fill hole in: st.clock<\n",
        PARSE_ERROR,
    );
    assert_eq!(found.outcome, Outcome::ToolFailure);
}

#[test]
fn output_outside_the_decision_lines_is_a_tool_failure() {
    let other = PASSED_RUN.replace("safety was witnessed", "broken was witnessed");
    let doubled =
        format!("{PASSED_RUN}safety was witnessed in 20 trace(s) out of 20 explored (100.00%)\n");
    let unpassed = PASSED_RUN.replace("[ok] No violation found (84ms at 238 traces/second).\n", "");
    let both = format!("{PASSED_RUN}[violation] Found an issue (19ms at 53 traces/second).\n");
    let unknown = "error: [QNT404] Name 'safety' not found\nerror: Argument error\n";
    let cases = [
        (
            0,
            other.as_str(),
            "",
            "Quint exited 0 with no verdict line: no error line",
        ),
        (
            0,
            doubled.as_str(),
            "",
            "Quint exited 0 with no verdict line: no error line",
        ),
        (
            0,
            both.as_str(),
            "",
            "Quint exited 0 with no verdict line: no error line",
        ),
        (
            0,
            unpassed.as_str(),
            "",
            "Quint exited 0 with no verdict line: no error line",
        ),
        (
            0,
            PASSED_RUN,
            "error: Invariant violated\n",
            "Quint exited 0 with no verdict line: error: Invariant violated",
        ),
        (
            1,
            PASSED_RUN,
            "",
            "Quint exited 1 with no verdict line: no error line",
        ),
        (
            0,
            VIOLATION_RUN,
            "error: Invariant violated\n",
            "Quint exited 0 with no verdict line: error: Invariant violated",
        ),
        (
            1,
            VIOLATION_RUN,
            "",
            "Quint exited 1 with no verdict line: no error line",
        ),
        (
            1,
            "",
            unknown,
            "Quint exited 1 with no verdict line: error: [QNT404] Name 'safety' not found",
        ),
        (
            0,
            "",
            "",
            "Quint exited 0 with no verdict line: no error line",
        ),
    ];
    for (code, out, err, reason) in cases {
        assert_eq!(judged(code, out, err), refuse(reason), "{out}");
    }
}
