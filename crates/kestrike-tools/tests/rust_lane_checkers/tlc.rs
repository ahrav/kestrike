//! These cases check the TLC lane's run limit and reported durations. Each case runs the `pr`
//! profile of `tlc` over a cached tool entry. A stand-in launcher delays `judge-tlc` identity and
//! judgment, runs a shell command in place of `tla-check`, and records the limit and the start second
//! of each command the lane starts through the tool `lane-supervise`.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};

use kestrike_tools::classes::NONSPACE;
use regex::Regex;

use super::{checkout, lane_run, made, member, parsed, quoted, read_file, string, written};
use crate::pre_push_checks::push::{Run, top, which};
use crate::restart::executable;
use crate::rust_lane::Lane;
use crate::rust_lane_text::{measured_comment, measured_run, tlc_allowance};
use crate::rust_lane_workflows::workflow::{WORKFLOW, read, workflow_jobs};

/// One finished run of the lane. `began` holds the modification time of `timer`, in whole seconds,
/// from before the lane starts.
struct Tlc {
    lane: Lane,
    step: Run,
    limits: Vec<String>,
    began: i64,
    elapsed: Duration,
}

fn tool(name: &str) -> String {
    quoted(&which(name))
}

/// `tlc_lane` runs the lane with an identity of `identity` seconds, the shell text `run` in place of
/// the model check and a judgment of `judgment` seconds. Cases that inspect the limit keep `run`
/// alive until the timer appends to `STUB_LIMITS`, which takes no limit of a Git read. The lane's shell
/// takes its first clock reading after this function writes `timer`.
fn tlc_lane(identity: u32, run: &str, judgment: u32) -> Tlc {
    let tlc = tlc_run(identity, run, judgment);
    assert_eq!(tlc.step.code, Some(0), "{}", tlc.step.stderr);
    tlc
}

fn tlc_run(identity: u32, run: &str, judgment: u32) -> Tlc {
    let lane = Lane::new();
    let declared = parsed(&checkout("verification/tlc/expected.json"));
    let short = |tool: &str| {
        string(member(member(&declared, tool), "sha256"))
            .chars()
            .take(16)
            .collect::<String>()
    };
    let entry = lane.path(&format!(
        "home/.cache/kestrike-tlc/{}-{}",
        short("java"),
        short("jar")
    ));
    made(&entry);
    written(&entry.join("tla2tools.jar"), "");
    let sleep = tool("sleep");
    let launcher = format!(
        "#!/bin/sh\ncase \"${{1:-}} ${{2:-}} ${{3:-}}\" in\n  'scripts/tool.sh judge-tlc installed') exit 0 ;;\n  'scripts/tool.sh judge-tlc identity') exec {sleep} {identity} ;;\n  'scripts/tool.sh judge-tlc judge') exec {sleep} {judgment} ;;\n  'scripts/tool.sh tla-check '*) {run} ;;\n  *'/scripts/tool.sh lane-supervise '*)\n    if [ \"${{4:-}}\" != git ]; then\n      {date} +%s >> \"$STUB_TIMER\"\n      printf \"%s\\n\" \"$3\" >> \"$STUB_LIMITS\"\n    fi\n    shift\n    exec {supervisor} . \"$@\" ;;\nesac\nexec {} \"$@\"\n",
        tool("bash"),
        date = tool("date"),
        supervisor = quoted(Path::new(env!("CARGO_BIN_EXE_kestrike-tools"))),
    );
    executable(&lane.bin().join("bash"), &launcher);
    written(&lane.path("timer"), "");
    let began = fs::metadata(lane.path("timer"))
        .expect("the timer file stands")
        .mtime();
    let home = lane.path("home");
    let (limits, stamps) = (lane.path("limits"), lane.path("timer"));
    let no_repository = lane.path("no-repository");
    let env: [(&str, &OsStr); 4] = [
        ("HOME", home.as_os_str()),
        ("GIT_DIR", no_repository.as_os_str()),
        ("STUB_LIMITS", limits.as_os_str()),
        ("STUB_TIMER", stamps.as_os_str()),
    ];
    let started = Instant::now();
    let step = lane_run(&lane, top(), &["tlc", "pr"], &env, Duration::from_secs(60));
    let elapsed = started.elapsed();
    assert!(
        !lane.path("evidence/commit.txt").exists(),
        "the lane read the checkout's own repository"
    );
    let limits = read_file(&limits)
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    Tlc {
        lane,
        step,
        limits,
        began,
        elapsed,
    }
}

fn took_lines(step: &Run) -> Vec<&str> {
    step.stdout
        .lines()
        .filter(|line| line.contains(" took "))
        .collect()
}

/// `tlc_seconds` returns four whole-second durations in order: `tlctools`, `identity`, `tlc` and
/// `tlc-lane`. Each is a difference of the shell's `SECONDS`.
fn tlc_seconds(step: &Run) -> [i64; 4] {
    let lines = took_lines(step);
    let names: Vec<&str> = lines
        .iter()
        .map(|line| line.split(' ').next().unwrap_or_default())
        .collect();
    assert_eq!(
        names,
        ["tlctools", "identity", "tlc", "tlc-lane"],
        "{}",
        step.stdout
    );
    let pattern =
        Regex::new(&format!(r"\A{NONSPACE}+ took (\d+) s(?: |\z)")).expect("the pattern compiles");
    let figures: Vec<i64> = lines
        .iter()
        .map(|line| {
            let found = pattern
                .captures(line)
                .unwrap_or_else(|| panic!("{line:?} states no seconds: {}", step.stdout));
            found[1].parse().expect("the seconds are a count")
        })
        .collect();
    figures.try_into().expect("four figures")
}

/// `tlc_spent` returns the tighter of two upper bounds on elapsed lane time when the lane set the run
/// limit. The first is the `tlc-lane` duration less the `tlc` duration. The second runs from `began`
/// to the first timestamp the timer stand-in records.
fn tlc_spent(tlc: &Tlc) -> i64 {
    let [_, _, run, lane] = tlc_seconds(&tlc.step);
    let timed: i64 = tlc
        .lane
        .read("timer")
        .split_whitespace()
        .next()
        .expect("the timer recorded its start")
        .parse()
        .expect("the timer's start is a count of seconds");
    (lane - run).min(timed - tlc.began)
}

/// `timed` returns a shell text that waits until `STUB_LIMITS` holds the timer's limit and then runs
/// the host's `sleep` for `seconds`, so the lane's timer has started before the model's run ends.
/// The lane run's own bound of 60 seconds ends a wait that never sees the limit.
fn timed(seconds: u32) -> String {
    let sleep = tool("sleep");
    format!("until [ -s \"$STUB_LIMITS\" ]; do {sleep} 0.01; done; exec {sleep} {seconds}")
}

/// `waiting` returns a shell text that polls `STUB_LIMITS` up to 500 times and exits 0 even if the
/// file stays empty.
fn waiting() -> String {
    format!(
        "for _ in {{1..500}}; do [ ! -s \"$STUB_LIMITS\" ] || break; {} 0.01; done; exit 0",
        tool("sleep")
    )
}

fn script() -> String {
    read("scripts/rust-lane.sh")
}

fn seconds_of_limit(limit: &str) -> i64 {
    let found = Regex::new(r"^(\d+)([sm])$")
        .expect("the pattern compiles")
        .captures(limit)
        .unwrap_or_else(|| panic!("{limit:?} is no limit of seconds or minutes"));
    let amount: i64 = found[1].parse().expect("the amount is a count");
    amount * if &found[2] == "m" { 60 } else { 1 }
}

/// An identity of two seconds leaves the run's limit at least two seconds under the allowance, and
/// the run receives at least the allowance less [`tlc_spent`].
#[test]
fn the_tlc_run_deadline_is_what_the_tool_check_and_identity_left() {
    let tlc = tlc_lane(2, &waiting(), 0);
    assert_eq!(tlc.limits.len(), 1, "{:?}", tlc.limits);
    let seconds = seconds_of_limit(&tlc.limits[0]);
    let allowance = i64::try_from(tlc_allowance(&script())).expect("the allowance fits");
    assert!(
        seconds <= allowance - 2,
        "the identity's two seconds left the run's limit: {seconds} of {allowance}"
    );
    assert!(
        seconds >= allowance - tlc_spent(&tlc),
        "{:?} {}",
        tlc.limits,
        tlc.step.stdout
    );
}

/// The reported run and identity durations sum to at most the lane duration, and the run duration
/// exceeds `mtime(tlc.exit) - mtime(tlc.argv)` by at most one second, the precision of whole seconds.
#[test]
fn the_tlc_run_states_the_seconds_it_took_beside_the_limit_it_ran_under() {
    let tlc = tlc_lane(4, &timed(3), 0);
    assert_eq!(tlc.limits.len(), 1, "{:?}", tlc.limits);
    let [_, identity, _, lane] = tlc_seconds(&tlc.step);
    let lines = took_lines(&tlc.step);
    let found = Regex::new(&format!(
        r"\Atlc took (\d+) s of its ({NONSPACE}+) deadline\z"
    ))
    .expect("the pattern compiles")
    .captures(lines[2])
    .unwrap_or_else(|| panic!("{:?} is no run line: {}", lines[2], tlc.step.stdout));
    let seconds: i64 = found[1].parse().expect("the seconds are a count");
    assert_eq!(
        &found[2], tlc.limits[0],
        "the line names the limit the run's timer was given"
    );
    assert!(seconds >= 3, "the figure holds the run's three seconds");
    assert!(
        identity >= 4,
        "the identity's figure holds its four seconds"
    );
    assert!(
        seconds + identity <= lane,
        "the figure leaves out the identity's four seconds ahead of the run"
    );
    let time = |name: &str| {
        fs::metadata(tlc.lane.path(&format!("evidence/{name}")))
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .mtime()
    };
    let (ahead, behind) = (time("tlc.argv"), time("tlc.exit"));
    assert!(
        seconds <= behind - ahead + 1,
        "the figure holds the seconds between the lane's two records"
    );
}

#[test]
fn the_tlc_lane_states_its_seconds_from_its_start_to_the_end_of_its_judgment_beside_its_allowance()
{
    let tlc = tlc_lane(2, &timed(1), 3);
    tlc_seconds(&tlc.step);
    let lines = took_lines(&tlc.step);
    let found = Regex::new(r"\Atlc-lane took (\d+) s of its (\d+)s allowance\z")
        .expect("the pattern compiles")
        .captures(lines[3])
        .unwrap_or_else(|| panic!("{:?} is no lane line: {}", lines[3], tlc.step.stdout));
    let seconds: i64 = found[1].parse().expect("the seconds are a count");
    let allowance: i128 = found[2].parse().expect("the allowance is a count");
    assert!(
        seconds >= 6,
        "the figure holds the identity, the run and the judgment"
    );
    let bound = i64::try_from(tlc.elapsed.as_secs()).expect("the seconds fit") + 1;
    assert!(
        seconds <= bound,
        "the figure of {seconds} s fits the lane's run of {:?}",
        tlc.elapsed
    );
    let script = script();
    assert_eq!(allowance, 2 * measured_run(&script, "TLC"));
    assert_eq!(allowance, tlc_allowance(&script));
}

/// `assert_names_the_class_of` requires exactly one `runs-on` label of `job` to start with
/// `kestrike-`, and `said` to contain that label in backticks.
pub(super) fn assert_names_the_class_of(job: &str, said: &str) {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let body = jobs.get(job);
    let found = Regex::new(r"(?m)^    runs-on: \[(.*)\]$")
        .expect("the pattern compiles")
        .captures(body)
        .unwrap_or_else(|| panic!("the job {job} names no runner labels"));
    let labels: Vec<&str> = found[1].split(", ").collect();
    let classes: Vec<&&str> = labels
        .iter()
        .filter(|label| label.starts_with("kestrike-"))
        .collect();
    assert_eq!(classes.len(), 1, "{labels:?}");
    let named = format!("`{}`", classes[0]);
    assert!(said.contains(&named), "{said:?} names {named}");
}

/// After a two-second identity the run limit is at most `2 * measure - 2` seconds and at least
/// `2 * measure - tlc_spent(&tlc)` seconds.
#[test]
fn the_tlc_allowance_holds_twice_the_longest_scheduled_run_of_the_class_its_job_runs_on() {
    let script = script();
    let measure = i64::try_from(measured_run(&script, "TLC")).expect("the measure fits");
    let said = measured_comment(&script, "TLC");
    let tlc = tlc_lane(2, &waiting(), 0);
    assert_eq!(tlc.limits.len(), 1, "{:?}", tlc.limits);
    let given: i64 = Regex::new(r"\A(\d+)s\z")
        .expect("the pattern compiles")
        .captures(&tlc.limits[0])
        .unwrap_or_else(|| panic!("{:?} is no limit in seconds", tlc.limits[0]))[1]
        .parse()
        .expect("the limit is a count");
    assert!(
        given <= 2 * measure - 2,
        "the allowance holds no more than twice the measure"
    );
    assert!(
        given >= 2 * measure - tlc_spent(&tlc),
        "the allowance holds twice the measure"
    );
    assert_names_the_class_of("tlc", &said);
}

/// An exit of 125 signals an unread model-check exit status or an incomplete stop, and an exit of
/// 129 or 137 a stop by SIGHUP or SIGKILL. At each code the lane fails before the judgment emits
/// its `tlc-lane` line.
#[test]
fn a_model_check_that_exits_125_129_or_137_fails_the_lane_ahead_of_its_judgment() {
    let unread = "the exit of the model check was not read, or its stop did not complete (125)";
    let stopped = "a stop by SIGHUP (129) or SIGKILL (137)";
    for (code, said) in [
        (125, unread.to_owned()),
        (129, format!("the model check ended with 129, {stopped}")),
        (137, format!("the model check ended with 137, {stopped}")),
    ] {
        let tlc = tlc_run(0, &format!("exit {code}"), 0);
        assert_eq!(tlc.step.code, Some(1), "{code}: {}", tlc.step.stderr);
        assert_eq!(tlc.lane.read("evidence/tlc.exit"), format!("{code}\n"));
        assert_eq!(tlc.lane.read("evidence/exit.txt"), format!("{code}\n"));
        assert_eq!(
            tlc.lane.read("evidence/failure.txt"),
            format!("{said}; the lane judges no run behind it; see tlc.txt\n")
        );
        let names: Vec<&str> = took_lines(&tlc.step)
            .iter()
            .map(|line| line.split(' ').next().unwrap_or_default())
            .collect();
        assert_eq!(
            names,
            ["tlctools", "identity", "tlc"],
            "{code}: {}",
            tlc.step.stdout
        );
    }
}

#[test]
fn a_model_check_that_exits_130_reaches_its_judgment() {
    let tlc = tlc_lane(0, "exit 130", 0);
    assert_eq!(tlc.lane.read("evidence/tlc.exit"), "130\n");
    tlc_seconds(&tlc.step);
}
