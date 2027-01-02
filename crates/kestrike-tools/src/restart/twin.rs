//! A case holds one act to a limit of the wall clock in a process of its own, beside a twin.
//!
//! [`alone_beside_a_twin`] starts the calling case twice at one moment through the `reran` of
//! [`super::rerun`]: once as the act and once as its twin, each a process that runs that one case
//! on one thread. The act's process runs the case's body, which reports each span it bounds
//! through [`in_time`]. The twin's process runs an act of no work: it waits what the act waits by
//! its design, starts a program that exits at once, and holds the two together to the act's
//! tightest limit.
//!
//! [`judged`] owns the verdict. An act that passes holds whatever its twin did. An act that fails
//! by anything other than a line of [`in_time`] is a failure whatever its twin did. An act that
//! ran out of its time is a failure beside a twin that kept the limit, and gives no verdict
//! beside a twin that ran out of it as well: then the host took the time from both, and the case
//! writes one line to the process's own standard error, which the test harness does not keep.

use std::io::Write as _;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use super::{Start, case_id, decoded, reported, reran, rerun_failed, started_alone};

/// The words that open the line of a span at or past its limit, ahead of the span.
const LATE: &str = "ran out of its time: took ";

/// `in_time` holds a span that a role of [`alone_beside_a_twin`] measured to `limit`.
///
/// # Panics
///
/// `in_time` panics with one line of [`LATE`], `took` and `limit` unless `took` is less than
/// `limit`. [`judged`] reads that line as the role's time.
pub(crate) fn in_time(took: Duration, limit: Duration) {
    assert!(took < limit, "{LATE}{took:?} of {limit:?}");
}

/// The act of no work: `idle` sleeps `waits`, starts `/bin/true` and waits for its end, and holds
/// the whole to `limit` through [`in_time`]. The start names no hook, so the standard library
/// starts the program without the C library's `fork` and no fork handler of this crate runs.
fn idle(waits: Duration, limit: Duration) {
    let at = Instant::now();
    std::thread::sleep(waits);
    let status = Command::new("/bin/true").stdin(Stdio::null()).status();
    let took = at.elapsed();
    assert!(
        matches!(&status, Ok(status) if status.success()),
        "the program of no work ends with status 0: {status:?}"
    );
    in_time(took, limit);
}

/// How [`judged`] reads the act's run beside its twin's.
#[derive(Debug, PartialEq)]
enum Verdict {
    /// The act passed.
    Held,
    /// The act and its twin ran out of their time. The line names the case and both spans.
    Host(String),
    /// The case fails with this sentence.
    Failed(String),
}

/// `judged` reads one run of the act and one of its twin, each `Ok` for a run that passed its one
/// case and else the run's standard output. `test` is the case's ID.
fn judged(test: &str, act: Result<(), &str>, twin: Result<(), &str>) -> Verdict {
    let late = |stdout: &str| {
        let line = stdout.lines().find_map(|line| line.split_once(LATE));
        line.map(|(_, took)| took.to_owned())
    };
    let Err(act) = act else {
        return Verdict::Held;
    };
    let Some(took) = late(act) else {
        return Verdict::Failed(format!("{test}: the act failed apart from its time"));
    };
    match twin.map_err(late) {
        Ok(()) => Verdict::Failed(format!(
            "{test}: the act took {took}, and its twin of no work kept the limit"
        )),
        Err(Some(twin)) => Verdict::Host(format!(
            "{test}: the host: the act took {took}, and its twin of no work took {twin}"
        )),
        Err(None) => Verdict::Failed(format!(
            "{test}: the act took {took}, and its twin failed apart from its time"
        )),
    }
}

/// `alone_beside_a_twin` returns `true` in the process that claims the start the variable `act`
/// names, where the caller then runs its act once and reports each span it bounds through
/// [`in_time`]. In every other process it returns `false`, and the caller returns.
///
/// The process that claims the start `twin` names runs [`idle`] with `waits` and `limit`: the
/// time the act waits by its design, and the tightest limit the act reports a span against. A
/// process that claims neither starts the case `name` of `module` once under each variable at
/// one moment and reads both runs through [`judged`]. Where the host took the time from both, it
/// writes `not run: ` and the verdict's line to the process's own standard error. The test
/// harness keeps what a passing case prints and does not keep that stream, so the line stands in
/// the output of a run whose case passed with no verdict.
///
/// # Panics
///
/// `alone_beside_a_twin` panics as [`started_alone`] does for a role whose arguments are not the
/// words of one exact case on one thread. The starting process panics with the verdict's
/// sentence and the report of both runs for [`Verdict::Failed`], and for [`Verdict::Host`] where
/// `KESTRIKE_REQUIRE_BODY` is set, under which a case that does not run its body fails, or where
/// standard error refuses the line.
pub(crate) fn alone_beside_a_twin(
    module: &str,
    name: &str,
    [act, twin]: [&str; 2],
    waits: Duration,
    limit: Duration,
) -> bool {
    fn read((passed, stdout, _): &(bool, String, String)) -> Result<(), &str> {
        if *passed { Ok(()) } else { Err(stdout) }
    }
    let test = case_id(module, name);
    if started_alone(twin, &test).is_some() {
        idle(waits, limit);
        return false;
    }
    if started_alone(act, &test).is_some() {
        return true;
    }
    let own = || Command::new(std::env::current_exe().expect("the test executable"));
    let (acted, twinned) = std::thread::scope(|scope| {
        let twinned = scope.spawn(|| ran(reran(own(), module, name, twin)));
        let acted = ran(reran(own(), module, name, act));
        (acted, twinned.join().expect("the twin's run returns"))
    });
    let verdict = judged(&test, read(&acted), read(&twinned));
    let report = || format!("{}{}", acted.2, twinned.2);
    match verdict {
        Verdict::Held => {}
        Verdict::Host(line) => {
            assert!(
                std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {line}\n{}",
                report()
            );
            let written = writeln!(std::io::stderr().lock(), "not run: {line}");
            assert!(
                written.is_ok(),
                "standard error refused the line of no verdict: {line}: {written:?}"
            );
        }
        Verdict::Failed(sentence) => panic!("{sentence}\n{}", report()),
    }
    false
}

/// `ran` reads one run of `reran`: whether it passed its one case and took its start's token,
/// its standard output, and the report of its two streams.
fn ran((test, output, start): (String, Output, Start)) -> (bool, String, String) {
    let stdout = decoded(&output.stdout);
    let passed = output.status.success()
        && stdout.contains("test result: ok. 1 passed; 0 failed;")
        && start.taken();
    let report = reported(&test, &stdout, &decoded(&output.stderr));
    (passed, stdout, report)
}

/// Each row is one reading of the act's run and of its twin's. A run that failed stands as the
/// lines libtest prints for a case that panicked. An act that passed holds beside every twin. An
/// act with a wrong result fails beside a twin that ran out of its time as beside one that kept
/// it. An act that ran out of its time fails beside a twin that kept the limit and beside one
/// that failed otherwise, and gives no verdict beside a twin that ran out of its time: that line
/// names the case and both spans.
#[test]
fn an_act_out_of_its_time_gives_no_verdict_only_beside_a_twin_out_of_its_time() {
    const TEST: &str = "restart::a_timed_case";
    let failed = |line: &str| {
        format!(
            "\nrunning 1 test\ntest {TEST} ... FAILED\n\nfailures:\n\n---- {TEST} stdout ----\n\n\
             thread '{TEST}' (7) panicked at src/a.rs:1:5:\n{line}\nnote: run with \
             `RUST_BACKTRACE=1` environment variable to display a backtrace\n\n"
        )
    };
    let wrong = failed("assertion `left == right` failed\n  left: 143\n right: 124");
    let slow = failed("ran out of its time: took 15.2s of 10s");
    let stalled = failed("ran out of its time: took 11.5s of 10s");
    let passes = [Ok(()), Err(stalled.as_str()), Err(wrong.as_str())];
    for twin in passes {
        assert_eq!(judged(TEST, Ok(()), twin), Verdict::Held, "{twin:?}");
        assert_eq!(
            judged(TEST, Err(&wrong), twin),
            Verdict::Failed("restart::a_timed_case: the act failed apart from its time".into()),
            "{twin:?}"
        );
    }
    let rows = [
        (
            Ok(()),
            Verdict::Failed(
                "restart::a_timed_case: the act took 15.2s of 10s, and its twin of no work \
                 kept the limit"
                    .into(),
            ),
        ),
        (
            Err(stalled.as_str()),
            Verdict::Host(
                "restart::a_timed_case: the host: the act took 15.2s of 10s, and its twin of \
                 no work took 11.5s of 10s"
                    .into(),
            ),
        ),
        (
            Err(wrong.as_str()),
            Verdict::Failed(
                "restart::a_timed_case: the act took 15.2s of 10s, and its twin failed apart \
                 from its time"
                    .into(),
            ),
        ),
    ];
    for (twin, verdict) in rows {
        assert_eq!(judged(TEST, Err(&slow), twin), verdict);
    }
}

/// [`in_time`] passes a span below its limit and fails a span at it with the line that
/// [`judged`] reads.
#[test]
fn a_span_at_its_limit_fails_with_the_line_that_names_the_span_and_the_limit() {
    in_time(Duration::from_millis(9_999), Duration::from_secs(10));
    let at = std::panic::catch_unwind(|| in_time(Duration::from_secs(10), Duration::from_secs(10)));
    let line = at.expect_err("a span at its limit fails");
    let line = line.downcast_ref::<String>().expect("a message");
    assert_eq!(line, "ran out of its time: took 10s of 10s");
}

/// The pair of this case runs under a limit of nought, so its act and its twin both run out of
/// their time on every host. The process that starts the pair runs under the harness's capture,
/// passes its one case and writes the line of no verdict, with the case's name and both spans,
/// to its standard error: a line that went through the harness would stand in neither stream of
/// a run that passed. Under `KESTRIKE_REQUIRE_BODY` the same process fails with the line.
#[test]
fn a_pair_out_of_its_time_writes_its_line_past_the_harness_and_fails_where_a_body_is_required() {
    const NAME: &str = "a_pair_out_of_its_time_writes_its_line_past_the_harness_and_fails_where_a_body_is_required";
    const PAIR: &str = "KESTRIKE_RESTART_TWIN_PAIR";
    const REQUIRED: &str = "KESTRIKE_REQUIRE_BODY";
    let roles = ["KESTRIKE_RESTART_TWIN_ACT", "KESTRIKE_RESTART_TWIN_IDLE"];
    let test = case_id(module_path!(), NAME);
    if std::env::var_os(PAIR).is_some() {
        // The pair's process claims the start. Its act and its twin inherit the variable and
        // find the token gone.
        let _claimed_by_the_pair_s_process_alone = started_alone(PAIR, &test);
        if alone_beside_a_twin(module_path!(), NAME, roles, Duration::ZERO, Duration::ZERO) {
            in_time(Duration::ZERO, Duration::ZERO);
        }
        return;
    }
    let own = || Command::new(std::env::current_exe().expect("the test executable"));
    let mut plain = own();
    plain.env_remove(REQUIRED);
    let (_, output, start) = reran(plain, module_path!(), NAME, PAIR);
    let (stdout, stderr) = (decoded(&output.stdout), decoded(&output.stderr));
    let report = reported(&test, &stdout, &stderr);
    assert!(output.status.success(), "the pair's case passes:\n{report}");
    assert!(
        stdout.contains("test result: ok. 1 passed; 0 failed;"),
        "the pair's process ran its one case:\n{report}"
    );
    assert!(start.taken(), "the pair's process claimed its start");
    let line = format!("{test}: the host: the act took 0ns of 0ns, and its twin of no work took ");
    let unrun: Vec<&str> = stderr
        .lines()
        .filter_map(|line| line.strip_prefix("not run: "))
        .collect();
    assert!(
        matches!(unrun[..], [unrun] if unrun.starts_with(&line) && unrun.ends_with(" of 0ns")),
        "standard error holds the one line of no verdict:\n{report}"
    );
    assert!(
        !stdout.contains("not run: "),
        "the line stands on standard error alone:\n{report}"
    );
    let mut required = own();
    required.env(REQUIRED, "1");
    let (stdout, _, report) = rerun_failed(required, module_path!(), NAME, PAIR);
    let refusal = format!("not run where KESTRIKE_REQUIRE_BODY requires the case's body: {line}");
    assert!(
        stdout.contains(&refusal),
        "the pair's case fails with the line:\n{report}"
    );
}
