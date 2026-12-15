use super::*;

pub const PATH: &str =
    "index::geometry::tests::tiny_domain_geometry_matches_independent_arithmetic";

pub const FINISHED: &str =
    "    Finished `test` profile [optimized + debuginfo] target(s) in 0.31s\n";

pub const CAMPAIGN: &str =
    "     Running unittests src/lib.rs (target/debug/deps/campaign_monitor-0f6ecea98da38e0b)\n";

pub const KESTRIKE: &str =
    "     Running unittests src/lib.rs (target/debug/deps/kestrike-3c361fa4b6fa55d7)\n";

pub const SPDK: &str =
    "     Running unittests src/lib.rs (target/debug/deps/spdk_sys-2d50a5a638f1bf2e)\n";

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

pub fn killed(binary: &str) -> String {
    format!(
        "error: test failed, to rerun pass `--lib`\n\nCaused by:\n  process didn't exit \
         successfully: `/work/tree/target/debug/deps/{binary} --exact '{PATH}' \
         --test-threads=1 --show-output` (signal: 9, SIGKILL: kill)\n"
    )
}

pub fn out(mine: &str) -> String {
    format!("{EMPTY}{mine}{EMPTY}")
}

pub fn block_passed(printed: &str) -> String {
    format!(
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
    )
}

pub fn passed(printed: &str) -> String {
    out(&block_passed(printed))
}

pub fn block_failed(printed: &str) -> String {
    format!(
        "
running 1 test
test {PATH} ... FAILED

successes:

successes:

failures:

---- {PATH} stdout ----
{printed}

failures:
    {PATH}

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 5849 filtered out; finished in 0.01s

"
    )
}

pub const PANIC: &str = "
thread 'index::geometry::tests::tiny_domain_geometry_matches_independent_arithmetic' (101308) panicked at crates/kestrike/src/index/geometry.rs:621:25:
assertion `left == right` failed
  left: 28
 right: 14
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
";

pub fn failed() -> String {
    out(&block_failed(PANIC))
}

fn judged(out: &str, code: i32) -> Verdict {
    libtest(out, RAN, code, "kestrike", PATH)
}

fn expect(verdict: &Verdict, outcome: Outcome, shown: &str, case: &str) {
    assert_eq!(verdict.outcome, outcome, "{case}: {}", verdict.detail);
    assert!(
        verdict.detail.contains(shown),
        "{case}: {} lacks {shown}",
        verdict.detail
    );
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
test {PATH} ... ignored, needs a device

successes:

successes:

test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 5849 filtered out; finished in 0.00s

"
    ));
    let not_run = passed("not run: this user makes no directory under /run");
    let hidden = passed("---- setup ----\nnot run: the premise is absent");
    let skipped = passed("skipped: the owner's rows need the host's PID namespace");
    let guarded = passed(
        "thread 'case' panicked at crates/kestrike/src/bind/fixture.rs:1623:5:\nnot run where KESTRIKE_REQUIRE_BODY requires the case's body: the premise is absent",
    );
    let parent = passed(
        "thread 'case' panicked at crates/kestrike/src/bind/fixture.rs:900:9:\nbind::case in a fresh child: not run where KESTRIKE_REQUIRE_BODY requires the case's body: the premise",
    );
    let cases = [
        ("guarded", guarded, "not run where KESTRIKE_REQUIRE_BODY"),
        ("parent", parent, "in a fresh child: not run where"),
        ("zero", zero, "ran no test"),
        ("ignored", ignored, "ignored, needs a device"),
        ("not run", not_run, "not run: this user"),
        ("hidden", hidden, "not run: the premise"),
        ("skipped", skipped, "skipped: the owner's rows"),
    ];
    for (case, out, shown) in cases {
        let verdict = judged(&out, 0);
        expect(&verdict, Outcome::Mismatch, shown, case);
        assert!(verdict.detail.starts_with("unmet witness: "), "{case}");
    }
    let verdict = libtest(&passed("body ran"), RAN, 0, "kestrike_tools", PATH);
    expect(
        &verdict,
        Outcome::Mismatch,
        "no test binary kestrike_tools ran",
        "absent",
    );
}

#[test]
fn a_skip_line_on_the_runs_stderr_is_placed_by_its_running_line() {
    let marker = "not run: the premise is absent\n";
    let mine = format!("{FINISHED}{CAMPAIGN}{KESTRIKE}{marker}{SPDK}");
    let verdict = libtest(&passed("body ran"), &mine, 0, "kestrike", PATH);
    expect(&verdict, Outcome::Mismatch, "unmet witness: ", "in P's run");
    let later = format!("{RAN}{marker}");
    let verdict = libtest(&passed("body ran"), &later, 0, "kestrike", PATH);
    expect(
        &verdict,
        Outcome::ToolFailure,
        "not run: the premise",
        "later",
    );
    let before = format!("{marker}{RAN}");
    let verdict = libtest(&passed("body ran"), &before, 0, "kestrike", PATH);
    expect(
        &verdict,
        Outcome::ToolFailure,
        "not run: the premise",
        "before",
    );
    let mention = format!("{FINISHED}{CAMPAIGN}{KESTRIKE}a note on not run: lines\n{SPDK}");
    let verdict = libtest(&passed("body ran"), &mention, 0, "kestrike", PATH);
    assert_eq!(verdict.outcome, Outcome::Credited, "{}", verdict.detail);
}

#[test]
fn a_case_of_another_binary_is_a_mismatch_naming_it() {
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
    expect(
        &verdict,
        Outcome::Mismatch,
        "the test binary no_python ran",
        "six",
    );
    let under = format!("{EMPTY}{EMPTY}{}", block_passed("body ran"));
    let verdict = judged(&under, 0);
    expect(
        &verdict,
        Outcome::Mismatch,
        "the test binary spdk_sys ran",
        "under",
    );
    let first = format!(
        "{FINISHED}{CAMPAIGN}{}",
        killed("none").lines().next().unwrap()
    );
    let verdict = libtest(&block_failed(PANIC), &first, 101, "kestrike", PATH);
    expect(
        &verdict,
        Outcome::Mismatch,
        "the test binary campaign_monitor ran",
        "stopped ahead of P",
    );
    let cut = format!("\nrunning 1 test\ntest {PATH} ... FAILED\n\nsuccesses:\n");
    let verdict = libtest(&cut, &first, 101, "kestrike", PATH);
    assert_eq!(verdict.outcome, Outcome::ToolFailure, "{}", verdict.detail);
}

#[test]
fn captured_output_is_read_as_payload_and_never_as_framing() {
    let framing = format!(
        "running 2 tests\ntest {PATH} ... ok\ntest result: ok. 9 passed; 0 failed; 0 ignored; \
         0 measured; 0 filtered out; finished in 0.00s\n\nrunning 0 tests"
    );
    let verdict = judged(&passed(&framing), 0);
    assert_eq!(verdict.outcome, Outcome::Credited, "{}", verdict.detail);
    let child = format!("{framing}\n{PANIC}");
    let verdict = judged(&out(&block_failed(&child)), 101);
    expect(
        &verdict,
        Outcome::Mismatch,
        "panicked at crates/kestrike/src/index/geometry.rs:621:25",
        "child",
    );
    let other = block_passed(&format!("test {PATH} ... ok")).replace(PATH, "other::path");
    let other = other.replace(
        "---- other::path stdout ----\ntest other::path",
        &format!("---- other::path stdout ----\ntest {PATH}"),
    );
    let verdict = judged(&out(&other), 0);
    assert_eq!(verdict.outcome, Outcome::ToolFailure, "{}", verdict.detail);
    let head = block_passed("body ran").replacen(
        &format!("test {PATH} ... ok\n"),
        &format!("test {PATH} ... ok\nrunning 1 test\n"),
        1,
    );
    let verdict = judged(&out(&head), 0);
    assert_eq!(verdict.outcome, Outcome::ToolFailure, "{}", verdict.detail);
}

#[test]
fn should_panic_cases_and_slow_notices_read_as_their_test() {
    let labeled = format!("test {PATH} - should panic ... ");
    let passing = block_passed("body ran").replace(&format!("test {PATH} ... "), &labeled);
    let verdict = judged(&out(&passing), 0);
    assert_eq!(verdict.outcome, Outcome::Credited, "{}", verdict.detail);
    let note = "note: test did not panic as expected at src/lib.rs:15:8";
    let failing = block_failed(note).replace(&format!("test {PATH} ... "), &labeled);
    let verdict = judged(&out(&failing), 101);
    expect(
        &verdict,
        Outcome::Mismatch,
        "test did not panic as expected",
        "sp",
    );
    let slow = block_passed("body ran").replacen(
        &format!("test {PATH} ... ok\n"),
        &format!("test {PATH} has been running for over 60 seconds\ntest {PATH} ... ok\n"),
        1,
    );
    let verdict = judged(&out(&slow), 0);
    assert_eq!(verdict.outcome, Outcome::Credited, "{}", verdict.detail);
    let longer = block_passed("body ran").replace(
        &format!("test {PATH} ... "),
        &format!("test {PATH}_more ... "),
    );
    let verdict = judged(&out(&longer), 0);
    assert_eq!(verdict.outcome, Outcome::ToolFailure, "{}", verdict.detail);
}

#[test]
fn a_failure_with_several_panics_names_the_last_of_its_own_thread() {
    let caught = PANIC.replace("assertion `left == right` failed", "a caught panic");
    let verdict = judged(&out(&block_failed(&format!("{caught}{PANIC}"))), 101);
    expect(
        &verdict,
        Outcome::Mismatch,
        "assertion `left == right` failed",
        "two",
    );
    assert!(!verdict.detail.contains("caught"), "{}", verdict.detail);
    let helper = PANIC
        .replace(&format!("thread '{PATH}'"), "thread 'helper'")
        .replace("assertion `left == right` failed", "a helper's check");
    let verdict = judged(&out(&block_failed(&format!("{PANIC}{helper}"))), 101);
    expect(
        &verdict,
        Outcome::Mismatch,
        "geometry.rs:621:25: assertion",
        "helper after",
    );
    assert!(!verdict.detail.contains("helper"), "{}", verdict.detail);
    let other = helper.replace("a helper's check", "a second helper");
    let verdict = judged(&out(&block_failed(&format!("{helper}{other}"))), 101);
    expect(
        &verdict,
        Outcome::Mismatch,
        "2 panics recorded, none by the test's own thread",
        "helpers alone",
    );
    let noted = format!("note: test did not panic as expected at src/lib.rs:15:8\n{PANIC}");
    let verdict = judged(&out(&block_failed(&noted)), 101);
    expect(
        &verdict,
        Outcome::Mismatch,
        "geometry.rs:621:25: assertion",
        "printed note",
    );
    let printed = "the run panicked at the wrong place";
    let verdict = judged(&out(&block_failed(&format!("{printed}\n{PANIC}"))), 101);
    expect(&verdict, Outcome::Mismatch, "geometry.rs:621:25", "printed");
    let verdict = judged(&out(&block_failed("no header here")), 101);
    expect(&verdict, Outcome::Mismatch, "no panic recorded", "none");
    let absolute = PANIC.replace("crates/kestrike/src", "/work/tree/crates/kestrike/src");
    let verdict = judged(&out(&block_failed(&absolute)), 101);
    expect(
        &verdict,
        Outcome::Mismatch,
        "panicked at geometry.rs:621:25",
        "absolute",
    );
}

#[test]
fn output_outside_the_libtest_forms_is_a_tool_failure() {
    let body = passed("body ran");
    let row = format!("test {PATH} ... ok\n");
    let total = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5849 filtered out; finished in 0.02s";
    let result = |line: &str| body.replace(total, line);
    let cases = [
        ("twice", body.replacen(&row, &format!("{row}{row}"), 1), 0),
        ("stray", format!("stray line\n{body}"), 0),
        (
            "word",
            body.replace("test result: ok. 1 passed", "test result: ok. one passed"),
            0,
        ),
        (
            "cut after failed",
            result("test result: ok. 1 passed; 0 failed"),
            0,
        ),
        (
            "cut in time",
            result(
                "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5849 filtered out; finished in",
            ),
            0,
        ),
        ("extra field", result(&format!("{total}; 1 more")), 0),
        ("signed", result(&total.replace("1 passed", "+1 passed")), 0),
        ("padded", result(&total.replace("1 passed", "01 passed")), 0),
        (
            "two passed",
            result(&total.replace("1 passed", "2 passed")),
            0,
        ),
        (
            "one failed",
            result(&total.replace("0 failed", "1 failed")),
            0,
        ),
        (
            "one ignored",
            result(&total.replace("0 ignored", "1 ignored")),
            0,
        ),
        (
            "word disagrees",
            result(&total.replace("ok.", "FAILED.")),
            0,
        ),
        (
            "announced zero",
            body.replacen("running 1 test\ntest", "running 0 tests\ntest", 1),
            0,
        ),
        (
            "announced two",
            body.replacen("running 1 test\ntest", "running 2 tests\ntest", 1),
            0,
        ),
        (
            "not run beside one failed",
            result(&total.replace("0 failed", "1 failed")).replace("body ran", "not run: x"),
            0,
        ),
        (
            "empty sibling failed",
            body.replacen(
                "test result: ok. 0 passed",
                "test result: FAILED. 0 passed",
                1,
            ),
            0,
        ),
        (
            "sibling announced one",
            body.replacen("running 0 tests", "running 1 test", 1),
            0,
        ),
        (
            "crashed",
            format!("{EMPTY}\nrunning 1 test\ntest {PATH} ... "),
            101,
        ),
        ("short", format!("{EMPTY}{EMPTY}"), 0),
        ("exit 101 on a pass", passed("body ran"), 101),
        ("exit 0 on a failure", failed(), 0),
        ("exit 2", passed("body ran"), 2),
        ("exit 101 with no failure", out(EMPTY), 101),
    ];
    for (case, out, code) in cases {
        let verdict = judged(&out, code);
        assert_eq!(
            verdict.outcome,
            Outcome::ToolFailure,
            "{case}: {}",
            verdict.detail
        );
        let detailed = verdict.detail.starts_with("unparsed test output: ")
            || verdict.detail.starts_with("the run exited ");
        assert!(detailed, "{case}: {}", verdict.detail);
    }
    let announced = [
        ("announced zero", "running 0 tests\ntest"),
        ("announced two", "running 2 tests\ntest"),
    ];
    for (case, head) in announced {
        let verdict = judged(&body.replacen("running 1 test\ntest", head, 1), 0);
        expect(&verdict, Outcome::ToolFailure, "announced", case);
    }
    let contradicts = result(&total.replace("0 failed", "1 failed"));
    for (case, printed) in [("plain", "body ran"), ("not run", "not run: x")] {
        let verdict = judged(&contradicts.replace("body ran", printed), 0);
        expect(
            &verdict,
            Outcome::ToolFailure,
            "ended before its result",
            case,
        );
    }
}

#[test]
fn the_running_lines_name_each_binary_once() {
    let broken = format!("{RAN}     Running unittests src/lib.rs (target/debug/deps/broken)\n");
    let verdict = libtest(&passed("body ran"), &broken, 0, "kestrike", PATH);
    expect(&verdict, Outcome::ToolFailure, "Running line", "broken");
    let twice = format!("{RAN}{KESTRIKE}");
    let verdict = libtest(
        &format!("{}{EMPTY}", passed("body ran")),
        &twice,
        0,
        "kestrike",
        PATH,
    );
    expect(
        &verdict,
        Outcome::ToolFailure,
        "2 test binaries named kestrike",
        "twice",
    );
    let verdict = libtest(
        "",
        "error: could not compile `kestrike`\n",
        101,
        "kestrike",
        PATH,
    );
    expect(
        &verdict,
        Outcome::ToolFailure,
        "the run exited 101: error: could not compile",
        "build",
    );
    let verdict = libtest(
        &passed("body ran"),
        "error: no such command\n",
        2,
        "kestrike",
        PATH,
    );
    expect(
        &verdict,
        Outcome::ToolFailure,
        "the run exited 2: error: no such command",
        "exit 2",
    );
}

#[test]
fn a_sigkill_of_the_rows_binary_reported_by_cargo_is_incomplete() {
    let two = format!("{FINISHED}{CAMPAIGN}{KESTRIKE}");
    let mine = killed("kestrike-3c361fa4b6fa55d7");
    let open = format!("{EMPTY}\nrunning 1 test\ntest {PATH} ... ");
    let cases = [
        (
            "before its header",
            EMPTY.to_owned(),
            format!("{two}{mine}"),
        ),
        ("inside its block", open.clone(), format!("{two}{mine}")),
        (
            "after its result",
            format!("{EMPTY}{}", block_passed("body ran")),
            format!("{two}{mine}"),
        ),
    ];
    for (case, out, err) in cases {
        let verdict = libtest(&out, &err, 101, "kestrike", PATH);
        expect(&verdict, Outcome::Incomplete, "(137)", case);
    }
    let unkilled = [
        (
            "no report",
            open.clone(),
            two.clone(),
            "ended before its result",
        ),
        (
            "a quoted phrase",
            open.clone(),
            format!("{two}warning: (signal: 9, SIGKILL: kill)\n"),
            "ended before its result",
        ),
        (
            "another binary",
            open.clone(),
            format!("{two}{}", killed("campaign_monitor-0f6ecea98da38e0b")),
            "ended before its result",
        ),
        (
            "another signal",
            open,
            format!(
                "{two}{}",
                mine.replace(
                    "signal: 9, SIGKILL: kill",
                    "signal: 11, SIGSEGV: invalid memory reference"
                )
            ),
            "ended before its result",
        ),
    ];
    for (case, out, err, shown) in unkilled {
        let verdict = libtest(&out, &err, 101, "kestrike", PATH);
        expect(&verdict, Outcome::ToolFailure, shown, case);
    }
    let verdict = libtest(EMPTY, &format!("{two}{mine}"), 0, "kestrike", PATH);
    assert_eq!(verdict.outcome, Outcome::ToolFailure, "{}", verdict.detail);
}

#[test]
fn a_status_reads_only_its_own_forms() {
    let read = [
        ("exit 0\n", Some(Status::Exited(0))),
        ("exit 101\n", Some(Status::Exited(101))),
        ("exit 255\n", Some(Status::Exited(255))),
        ("signal 1\n", Some(Status::Signaled(1))),
        ("signal 9\n", Some(Status::Signaled(9))),
        ("signal 11\n", Some(Status::Signaled(11))),
        ("signal 64\n", Some(Status::Signaled(64))),
        ("sent 124\n", Some(Status::Sent(124))),
        ("sent 130\n", Some(Status::Sent(130))),
        ("sent 143\n", Some(Status::Sent(143))),
        ("unstarted\n", Some(Status::Unstarted)),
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
        "sent 0\n",
        "signal 65\n",
        "unstarted",
        " exit 0\n",
        "exit 0\n\n",
        "failed",
        "failed\n",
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

fn refused(out: &str, err: &str, code: i32, case: &str) {
    let verdict = libtest(out, err, code, "kestrike", PATH);
    assert_eq!(
        verdict.outcome,
        Outcome::ToolFailure,
        "{case}: {}",
        verdict.detail
    );
}

#[test]
fn blocks_pair_one_to_one_with_the_running_lines() {
    let one = format!("{FINISHED}{KESTRIKE}");
    let twice = format!("{}{}", block_passed("body ran"), block_passed("body ran"));
    refused(&twice, &one, 0, "two passing blocks for one launch");
    let failing = format!("{}{}", block_passed("body ran"), block_failed(PANIC));
    refused(
        &failing,
        &one,
        101,
        "a passing and a failing block for one launch",
    );
    let later = format!(
        "{RAN}     Running unittests src/lib.rs (target/debug/deps/sim_host-b91011a35e1d713b)\n"
    );
    refused(
        &passed("body ran"),
        &later,
        0,
        "a later launch with no block",
    );
    let verdict = libtest(&block_passed("body ran"), &one, 0, "kestrike", PATH);
    assert_eq!(verdict.outcome, Outcome::Credited, "{}", verdict.detail);
}

#[test]
fn a_block_cut_inside_its_last_line_is_refused() {
    let whole = passed("body ran");
    let cut = whole.trim_end_matches('\n');
    refused(cut, RAN, 0, "the last footer without its newline");
    let mine = block_passed("body ran");
    let cut = format!("{EMPTY}{}", mine.trim_end_matches('\n'));
    let two = format!("{FINISHED}{CAMPAIGN}{KESTRIKE}");
    refused(&cut, &two, 0, "P's footer without its newline");
}

#[test]
fn a_sibling_that_ran_the_test_is_read_whole_before_its_mismatch() {
    let sibling = block_passed("body ran").replace(
        "test result: ok. 1 passed; 0 failed",
        "test result: ok. 0 passed; 0 failed",
    );
    refused(
        &format!("{sibling}{}{EMPTY}", block_passed("x")),
        RAN,
        0,
        "a zero footer",
    );
    let contradicts = block_passed("body ran").replace(
        "test result: ok. 1 passed; 0 failed",
        "test result: FAILED. 0 passed; 0 failed",
    );
    refused(
        &format!("{contradicts}{}{EMPTY}", block_passed("x")),
        RAN,
        0,
        "FAILED with none",
    );
    let open = format!("\nrunning 1 test\ntest {PATH} ... FAILED\n\nsuccesses:\n");
    let two = format!("{FINISHED}{CAMPAIGN}{SPDK}");
    refused(&open, &two, 101, "an unfinished sibling with P absent");
    let failed_first = format!("{}{}{EMPTY}", block_failed(PANIC), block_passed("x"));
    refused(&failed_first, RAN, 101, "a run after a failed binary");
    let detail = libtest(&failed_first, RAN, 101, "kestrike", PATH).detail;
    assert!(detail.contains("ahead of a later run of it"), "{detail}");
    let whole = format!("{}{}{EMPTY}", block_passed("body ran"), block_passed("x"));
    expect(
        &judged(&whole, 0),
        Outcome::Mismatch,
        "the test binary campaign_monitor ran",
        "a whole sibling",
    );
}

#[test]
fn a_sigkill_reads_only_cargos_last_report_after_ps_running_line() {
    let two = format!("{FINISHED}{CAMPAIGN}{KESTRIKE}");
    let mine = killed("kestrike-3c361fa4b6fa55d7");
    let header = format!("{EMPTY}\nrunn");
    let verdict = libtest(&header, &format!("{two}{mine}"), 101, "kestrike", PATH);
    expect(
        &verdict,
        Outcome::Incomplete,
        "(137)",
        "cut inside its header",
    );
    let open = format!("{EMPTY}\nrunning 1 test\ntest {PATH} ... ");
    let early = format!("{FINISHED}{CAMPAIGN}{mine}{KESTRIKE}");
    refused(&open, &early, 101, "a report ahead of P's Running line");
    let segv = mine.replace(
        "signal: 9, SIGKILL: kill",
        "signal: 11, SIGSEGV: invalid memory reference",
    );
    refused(
        &open,
        &format!("{two}{mine}{segv}"),
        101,
        "a later report of another signal",
    );
    let spaced = mine.replace("/work/tree/", "/work/a tree/");
    refused(
        &open,
        &format!("{two}{spaced}"),
        101,
        "a relative path under a spaced prefix",
    );
    let exe = "/work/a tree/target/debug/deps/kestrike-3c361fa4b6fa55d7";
    let absolute = format!("{FINISHED}{CAMPAIGN}     Running unittests src/lib.rs ({exe})\n");
    let verdict = libtest(&open, &format!("{absolute}{spaced}"), 101, "kestrike", PATH);
    expect(
        &verdict,
        Outcome::Incomplete,
        "(137)",
        "an absolute path with a space",
    );
    let argument = format!(
        "error: test failed\n  process didn't exit successfully: `/usr/bin/other \
         --exact {exe}` (signal: 9, SIGKILL: kill)\n"
    );
    refused(
        &open,
        &format!("{absolute}{argument}"),
        101,
        "an argument naming P",
    );
}

#[test]
fn a_test_that_prints_its_own_whole_trailer_is_refused_as_ambiguous() {
    let nested = format!(
        "\nsuccesses:\n    {PATH}\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; \
         5849 filtered out; finished in 0.02s\n\nmore output"
    );
    let verdict = judged(&passed(&nested), 0);
    expect(
        &verdict,
        Outcome::ToolFailure,
        "unparsed test output",
        "nested",
    );
}

#[test]
fn a_failing_sibling_is_the_one_named_when_p_ran_no_block() {
    let ran = format!("{FINISHED}{CAMPAIGN}{SPDK}");
    let out = format!("{}{}", block_passed("x"), block_failed(PANIC));
    let verdict = libtest(&out, &ran, 101, "kestrike", PATH);
    expect(
        &verdict,
        Outcome::Mismatch,
        "the test binary spdk_sys ran",
        "the failed one",
    );
}

#[test]
fn a_long_capture_or_panic_message_is_read_without_an_entry_for_each_line() {
    let lines = "x\n".repeat(1 << 20);
    let long = passed(&lines);
    let (verdict, bytes) = crate::tests::allocated(|| judged(&long, 0));
    assert_eq!(verdict.outcome, Outcome::Credited, "{}", verdict.detail);
    assert!(bytes < long.len(), "{bytes} bytes for {} bytes", long.len());
    let message = PANIC.replace("  left: 28\n", &lines);
    let failing = out(&block_failed(&message));
    let (verdict, bytes) = crate::tests::allocated(|| judged(&failing, 101));
    assert_eq!(verdict.outcome, Outcome::Mismatch, "{}", verdict.detail);
    assert!(
        bytes < failing.len(),
        "{bytes} bytes for {} bytes",
        failing.len()
    );
    assert!(verdict.detail.len() < 512, "{}", verdict.detail.len());
    let many = EMPTY.repeat(1 << 16);
    let one = format!("{FINISHED}{KESTRIKE}");
    let (verdict, bytes) = crate::tests::allocated(|| libtest(&many, &one, 0, "kestrike", PATH));
    assert_eq!(verdict.outcome, Outcome::ToolFailure, "{}", verdict.detail);
    assert!(
        bytes < many.len() / 8,
        "{bytes} bytes for {} bytes",
        many.len()
    );
}

#[test]
fn an_end_the_status_reader_would_refuse_is_refused_here_too() {
    for status in [
        Status::Exited(256),
        Status::Exited(-1),
        Status::Sent(125),
        Status::Sent(i32::MAX),
        Status::Signaled(0),
        Status::Signaled(i32::MAX),
    ] {
        let verdict = ended("run", status).expect_err("an end of no known form");
        assert_eq!(verdict.outcome, Outcome::ToolFailure, "{status:?}");
        assert!(
            verdict.detail.contains("no known form"),
            "{}",
            verdict.detail
        );
        assert!(Status::parse(&status.line()).is_none(), "{status:?}");
    }
    let verdict = ended("run", Status::Sent(143)).expect_err("a termination");
    assert_eq!(verdict.outcome, Outcome::Incomplete);
    assert_eq!(ended("run", Status::Exited(101)).expect("an exit"), 101);
}

#[test]
fn a_test_that_prints_the_guards_words_without_its_colon_is_credited() {
    let out = passed("not run where KESTRIKE_REQUIRE_BODY requires the case's bodyguard");
    let verdict = judged(&out, 0);
    assert_eq!(verdict.outcome, Outcome::Credited, "{}", verdict.detail);
}

#[test]
fn a_failure_names_how_many_panics_its_thread_printed_and_a_wrong_message_names_both() {
    let caught = PANIC.replace("assertion `left == right` failed", "a caught panic");
    let verdict = judged(&out(&block_failed(&format!("{caught}{PANIC}"))), 101);
    assert!(
        verdict
            .detail
            .ends_with("(the last of 2 panics of the test's thread)"),
        "{}",
        verdict.detail
    );
    let verdict = judged(&out(&block_failed(PANIC)), 101);
    assert!(
        !verdict.detail.contains("the last of"),
        "{}",
        verdict.detail
    );
    let labeled = format!("test {PATH} - should panic ... ");
    let note = format!(
        "{PANIC}note: panic did not contain expected string\n      panic message: `a`\n expected substring: `b`"
    );
    let failing = block_failed(&note).replace(&format!("test {PATH} ... "), &labeled);
    let verdict = judged(&out(&failing), 101);
    assert_eq!(verdict.outcome, Outcome::Mismatch, "{}", verdict.detail);
    assert!(
        verdict.detail.contains("panic did not contain expected string; the test's thread panicked at crates/kestrike/src/index/geometry.rs:621:25"),
        "{}",
        verdict.detail
    );
}

#[test]
fn a_should_panic_test_whose_panic_is_no_string_is_named_by_libtests_note() {
    let labeled = format!("test {PATH} - should panic ... ");
    let note = format!(
        "{PANIC}note: expected panic with string value,\n found non-string value: `TypeId(0x1)`\n     expected substring: `b`"
    );
    let failing = block_failed(&note).replace(&format!("test {PATH} ... "), &labeled);
    let verdict = judged(&out(&failing), 101);
    assert_eq!(verdict.outcome, Outcome::Mismatch, "{}", verdict.detail);
    assert!(
        verdict
            .detail
            .contains("FAILED: expected panic with string value"),
        "{}",
        verdict.detail
    );
}

#[test]
fn a_whole_failed_block_outweighs_a_sigkill_shaped_line_on_stderr() {
    let two = format!("{FINISHED}{CAMPAIGN}{KESTRIKE}");
    let mine = killed("kestrike-3c361fa4b6fa55d7");
    let out = format!("{EMPTY}{}", block_failed(PANIC));
    let verdict = libtest(&out, &format!("{two}{mine}"), 101, "kestrike", PATH);
    expect(
        &verdict,
        Outcome::Mismatch,
        "FAILED: panicked at crates/kestrike/src/index/geometry.rs:621:25",
        "a whole failure",
    );
}

#[test]
fn a_sibling_block_whose_totals_show_a_test_run_is_refused() {
    let busy = EMPTY.replace("ok. 0 passed", "ok. 1 passed");
    let whole = format!("{busy}{}{EMPTY}", block_passed("body ran"));
    refused(&whole, RAN, 0, "a sibling's totals of 1 passed");
    let quiet = format!("{EMPTY}{}{EMPTY}", block_passed("body ran"));
    assert_eq!(judged(&quiet, 0).outcome, Outcome::Credited);
}

#[test]
fn a_binary_whose_stem_extends_the_rows_is_another_binary() {
    let tools =
        "     Running unittests src/lib.rs (target/debug/deps/kestrike_tools-5a1b2c3d4e5f6a7b)\n";
    let err = format!("{FINISHED}{tools}{KESTRIKE}");
    let out = format!("{EMPTY}{}", block_passed("body ran"));
    let verdict = libtest(&out, &err, 0, "kestrike", PATH);
    assert_eq!(verdict.outcome, Outcome::Credited, "{}", verdict.detail);
    let reversed = format!("{}{EMPTY}", block_passed("body ran"));
    let verdict = libtest(&reversed, &err, 0, "kestrike", PATH);
    expect(
        &verdict,
        Outcome::Mismatch,
        "the test binary kestrike_tools ran test",
        "the extended stem's block",
    );
    let skip = passed("  not run: an indented premise line");
    expect(
        &judged(&skip, 0),
        Outcome::Mismatch,
        "unmet witness: test",
        "an indented skip line",
    );
}

#[test]
fn a_detail_quotes_each_line_up_to_its_width() {
    let long = "é".repeat(50_000);
    let panic = PANIC.replace("assertion `left == right` failed", &long);
    let verdict = judged(&out(&block_failed(&panic)), 101);
    assert_eq!(verdict.outcome, Outcome::Mismatch, "{}", verdict.detail);
    assert!(
        verdict.detail.len() < 16 * 256 + 512,
        "{}",
        verdict.detail.len()
    );
    let skip = passed(&format!("not run: {long}"));
    let verdict = judged(&skip, 0);
    assert_eq!(verdict.outcome, Outcome::Mismatch, "{}", verdict.detail);
    assert!(verdict.detail.len() < 1024, "{}", verdict.detail.len());
}

#[test]
fn a_block_in_libtests_plain_form_is_refused() {
    let plain = format!(
        "\nrunning 1 test\ntest {PATH} ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5849 filtered out; finished in 0.02s\n\n"
    );
    refused(
        &out(&plain),
        RAN,
        0,
        "a block without the --show-output sections",
    );
}

#[test]
fn a_skip_notice_after_a_prefix_is_a_skip() {
    for (printed, shown) in [
        (
            "bind::case: not run: the premise is absent",
            "not run: the premise",
        ),
        (
            "[setup] owner: skipped: no PID namespace",
            "skipped: no PID",
        ),
    ] {
        let verdict = judged(&passed(printed), 0);
        expect(&verdict, Outcome::Mismatch, shown, printed);
    }
    let plain = judged(&passed("this case can not run: twice"), 0);
    assert_eq!(plain.outcome, Outcome::Credited, "{}", plain.detail);
}

#[test]
fn a_passing_test_that_prints_nothing_is_credited() {
    let silent = format!(
        "\nrunning 1 test\ntest {PATH} ... ok\n\nsuccesses:\n\nsuccesses:\n    {PATH}\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5849 filtered out; finished in 0.02s\n\n"
    );
    let verdict = judged(&out(&silent), 0);
    assert_eq!(verdict.outcome, Outcome::Credited, "{}", verdict.detail);
}

#[test]
fn each_condition_of_the_sigkill_reading_holds_on_its_own() {
    let mine = killed("kestrike-3c361fa4b6fa55d7");
    let open = format!("\nrunning 1 test\ntest {PATH} ... ");
    let alone = libtest(
        &open,
        &format!("{FINISHED}{KESTRIKE}{mine}"),
        101,
        "kestrike",
        PATH,
    );
    expect(
        &alone,
        Outcome::Incomplete,
        "(137)",
        "the row's binary alone",
    );
    let busy = format!("{}{open}", block_passed("a sibling ran it"));
    let verdict = libtest(
        &busy,
        &format!("{FINISHED}{CAMPAIGN}{KESTRIKE}{mine}"),
        101,
        "kestrike",
        PATH,
    );
    assert_ne!(verdict.outcome, Outcome::Incomplete, "{}", verdict.detail);
    let later = format!("{FINISHED}{KESTRIKE}{SPDK}{mine}");
    let verdict = libtest(&open, &later, 101, "kestrike", PATH);
    assert_ne!(verdict.outcome, Outcome::Incomplete, "{}", verdict.detail);
}

#[test]
fn a_lone_foreign_panic_and_a_header_without_its_thread_id_name_the_failure() {
    let bare = PANIC.replace(" (101308) panicked at", " panicked at");
    expect(
        &judged(&out(&block_failed(&bare)), 101),
        Outcome::Mismatch,
        "panicked at crates/kestrike/src/index/geometry.rs:621:25: assertion",
        "a header without a thread id",
    );
    let foreign = PANIC
        .replace(&format!("thread '{PATH}'"), "thread 'helper'")
        .replace("assertion `left == right` failed", "a helper's check");
    expect(
        &judged(&out(&block_failed(&foreign)), 101),
        Outcome::Mismatch,
        "a helper's check",
        "a lone foreign panic",
    );
}

#[test]
fn a_stdout_section_without_its_banner_or_with_a_lone_blank_line_is_refused() {
    let unbannered = block_passed("body ran").replace(&format!("---- {PATH} stdout ----\n"), "");
    refused(
        &out(&unbannered),
        RAN,
        0,
        "a stdout section without its banner",
    );
    let blank =
        block_passed("body ran").replace(&format!("---- {PATH} stdout ----\nbody ran\n"), "\n");
    refused(
        &out(&blank),
        RAN,
        0,
        "a lone blank line before the closing lines",
    );
}
