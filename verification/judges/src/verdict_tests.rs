use super::*;

pub const PATH: &str =
    "index::geometry::tests::tiny_domain_geometry_matches_independent_arithmetic";

pub const RAN: &str = "\
    Finished `test` profile [optimized + debuginfo] target(s) in 0.31s
     Running unittests src/lib.rs (target/debug/deps/campaign_monitor-0f6ecea98da38e0b)
     Running unittests src/lib.rs (target/debug/deps/kestrike-3c361fa4b6fa55d7)
     Running unittests src/lib.rs (target/debug/deps/spdk_sys-2d50a5a638f1bf2e)
";

pub const EMPTY: &str = "
running 0 tests

successes:

successes:

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 285 filtered out; finished in 0.00s

";

pub fn out(mine: &str) -> String {
    format!("{EMPTY}{mine}{EMPTY}")
}

pub fn passed(printed: &str) -> String {
    out(&format!(
        "
running 1 test
test {PATH} ... ok

successes:

---- {PATH} stdout ----
{printed}

successes:
    {PATH}

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5849 filtered out; finished in 0.02s

"
    ))
}

pub fn failed() -> String {
    out(&format!(
        "
running 1 test
test {PATH} ... FAILED

successes:

successes:

failures:

---- {PATH} stdout ----

thread '{PATH}' (101308) panicked at crates/kestrike/src/index/geometry.rs:621:25:
assertion `left == right` failed
  left: 28
 right: 14
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    {PATH}

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 5849 filtered out; finished in 0.01s

"
    ))
}

fn judged(out: &str, code: i32) -> Verdict {
    libtest(out, RAN, code, "kestrike", PATH)
}

#[test]
fn a_passing_case_with_its_body_run_is_credited() {
    let verdict = judged(&passed("body ran"), 0);
    assert_eq!(verdict.outcome, Outcome::Credited, "{}", verdict.detail);
    assert_eq!(
        verdict.detail,
        format!("test {PATH} ... ok in kestrike: 1 passed; 0 failed")
    );
}

#[test]
fn a_failed_case_is_a_mismatch_naming_its_panic() {
    let verdict = judged(&failed(), 101);
    assert_eq!(verdict.outcome, Outcome::Mismatch);
    assert_eq!(
        verdict.detail,
        format!(
            "test {PATH} ... FAILED: panicked at crates/kestrike/src/index/geometry.rs:621:25: \
             assertion `left == right` failed left: 28 right: 14"
        )
    );
}

#[test]
fn each_unmet_witness_is_a_mismatch() {
    let zero = out(EMPTY);
    let ignored = out(&format!(
        "
running 1 test
test {PATH} ... ignored

successes:

successes:

test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 5849 filtered out; finished in 0.00s

"
    ));
    let not_run = passed("not run: this user makes no directory under /run");
    let hidden = passed("---- setup ----\nnot run: the premise is absent");
    let cases = [
        ("zero", zero),
        ("ignored", ignored),
        ("not run", not_run),
        ("hidden", hidden),
    ];
    for (case, out) in cases {
        let verdict = judged(&out, 0);
        assert_eq!(
            verdict.outcome,
            Outcome::Mismatch,
            "{case}: {}",
            verdict.detail
        );
        assert!(
            verdict.detail.starts_with("unmet witness: "),
            "{case}: {}",
            verdict.detail
        );
    }
    let verdict = libtest(&passed("body ran"), RAN, 0, "kestrike_tools", PATH);
    assert_eq!(verdict.outcome, Outcome::Mismatch, "{}", verdict.detail);
    assert!(verdict.detail.contains("no test binary kestrike_tools ran"));
}

#[test]
fn a_case_of_another_binary_is_a_mismatch() {
    let beside = format!("{}{}", passed("body ran"), passed("body ran"));
    let ran = format!(
        "{RAN}     Running unittests src/lib.rs (target/debug/deps/sim_host-b91011a35e1d713b)\n"
    );
    let ran = format!(
        "{ran}     Running unittests src/lib.rs (target/debug/deps/no_python-52ead7b21ea4cdc4)\n"
    );
    let ran = format!(
        "{ran}     Running unittests src/lib.rs (target/debug/deps/unit_test_attribute-8b69bcd4ef150172)\n"
    );
    let verdict = libtest(&beside, &ran, 0, "kestrike", PATH);
    assert_eq!(verdict.outcome, Outcome::Mismatch, "{}", verdict.detail);
    assert!(verdict.detail.contains("ran a test beside kestrike"));
}

#[test]
fn output_outside_the_libtest_forms_is_a_tool_failure() {
    let twice = passed("body ran").replacen(
        &format!("test {PATH} ... ok\n"),
        &format!("test {PATH} ... ok\ntest {PATH} ... ok\n"),
        1,
    );
    let stray = format!("stray line\n{}", passed("body ran"));
    let cut =
        passed("body ran").replace("test result: ok. 1 passed", "test result: ok. one passed");
    let crashed = format!("{EMPTY}\nrunning 1 test\ntest {PATH} ... ");
    let short = format!("{EMPTY}{EMPTY}");
    let cases = [
        ("twice", twice, 0),
        ("stray", stray, 0),
        ("cut", cut, 0),
        ("crashed", crashed, 101),
        ("short", short, 0),
        ("exit 101 on a pass", passed("body ran"), 101),
        ("exit 0 on a failure", failed(), 0),
        ("exit 2", passed("body ran"), 2),
    ];
    for (case, out, code) in cases {
        let verdict = judged(&out, code);
        assert_eq!(
            verdict.outcome,
            Outcome::ToolFailure,
            "{case}: {}",
            verdict.detail
        );
    }
}

#[test]
fn a_status_reads_only_its_own_forms() {
    let read = [
        ("exit 0\n", Some(Status::Exited(0))),
        ("exit 101\n", Some(Status::Exited(101))),
        ("signal 11\n", Some(Status::Signaled(11))),
        ("sent 124\n", Some(Status::Sent(124))),
        ("sent 130\n", Some(Status::Sent(130))),
        ("sent 143\n", Some(Status::Sent(143))),
        ("unstarted\n", Some(Status::Unstarted)),
        ("failed\n", Some(Status::Failed)),
    ];
    for (text, status) in read {
        assert_eq!(Status::parse(text), status, "{text:?}");
        assert_eq!(status.map(Status::line).as_deref(), Some(text));
    }
    for text in [
        "exit 01\n",
        "signal 009\n",
        "exit +1\n",
        "exit 0",
        "exit 256\n",
        "exit -1\n",
        "signal 0\n",
        "sent 137\n",
        " exit 0\n",
        "exit 0\n\n",
        "failed",
        "failed 0\n",
        "",
    ] {
        assert_eq!(Status::parse(text), None, "{text:?}");
    }
}

#[test]
fn each_stop_is_incomplete_and_each_unsent_signal_but_sigkill_a_tool_failure() {
    let cases = [
        (Status::Sent(124), Outcome::Incomplete, "(124)"),
        (Status::Sent(130), Outcome::Incomplete, "(130)"),
        (Status::Sent(143), Outcome::Incomplete, "(143)"),
        (
            Status::Signaled(libc::SIGKILL),
            Outcome::Incomplete,
            "(137)",
        ),
        (
            Status::Signaled(libc::SIGSEGV),
            Outcome::ToolFailure,
            "(139)",
        ),
        (
            Status::Signaled(libc::SIGTERM),
            Outcome::ToolFailure,
            "(143)",
        ),
        (Status::Unstarted, Outcome::ToolFailure, "did not start"),
        (Status::Failed, Outcome::ToolFailure, "failed their checks"),
    ];
    for (status, outcome, shown) in cases {
        let verdict = ended("run", status).expect_err("a stop gives no exit code");
        assert_eq!(verdict.outcome, outcome, "{status:?}");
        assert!(
            verdict.detail.contains(shown),
            "{status:?}: {}",
            verdict.detail
        );
    }
    assert_eq!(ended("run", Status::Exited(101)), Ok(101));
}
