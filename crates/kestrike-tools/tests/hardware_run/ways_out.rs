use std::fs;

use kestrike_tools::json::Value;

use super::fixture::{ROW, State, text};
use super::{RETAINED, first_case, member, package_lines, packages};
use crate::restart::executable;

const CHANNEL: &str = "spdk-containment";
const CHANNEL_CASE: &str = "storage::device::spdk::hardware_tests::\
    a_watchdog_expiry_during_a_pre_proof_stall_escalates_to_the_controller";

pub(super) fn runnable() -> (State, &'static str) {
    let mut state = State::new();
    let [reset, _] = packages();
    state.disposition(reset.profile, "runs");
    let [residual, persisted] = package_lines();
    state.plan(&reset.case, &[reset.fault, RETAINED, &residual, &persisted]);
    (state, reset.profile)
}

fn failure(section: &kestrike_tools::json::Object) -> String {
    match member(section, "first_failure") {
        Value::String(failure) => failure.to_string(),
        other => panic!("the section records a first failure, not {other:?}"),
    }
}

#[test]
fn a_refused_registry_ends_the_role_with_exit_2_ahead_of_its_run_directory() {
    let (mut state, profile) = runnable();
    let control = state.lane(profile, &[]);
    assert_eq!(control.code, 0, "{}{}", control.out, control.err);
    fs::remove_dir_all(state.at("artifacts")).expect("the control's artifacts go");
    let refusal = "the registry was refused: a fixed answer";
    fs::write(state.at("refusal"), refusal).expect("the refusal is written");
    let observer = state.at("observer");
    let observer = observer.to_str().expect("UTF-8");
    let ran = state.lane(profile, &["--observer", observer, "--episode", "refused"]);
    let line = format!("{profile}/owner: not credited: {refusal}\n");
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (2, line.as_str(), "")
    );
    assert!(!state.at("artifacts").exists(), "the role opens no run");
    let log = fs::read_to_string(state.at("observer/refused.jsonl")).expect("the log reads");
    let [end] = log.lines().collect::<Vec<_>>()[..] else {
        panic!("one event, not {log}")
    };
    let end = super::fixture::parsed(end);
    assert_eq!(member(&end, "kind"), text("end"));
    assert_eq!(member(&end, "status"), Value::Integer(2_u64.into()));
}

#[test]
fn a_modified_tree_and_a_stray_untracked_file_each_end_the_role_uncredited_ahead_of_the_build() {
    for (name, change, sentence) in [
        ("tracked", "edited\n", "the role ran from a modified tree"),
        (
            "stray",
            "new\n",
            "the tree holds untracked files ['stray'] outside the artifacts",
        ),
    ] {
        let (mut state, profile) = runnable();
        fs::write(state.at("checkout").join(name), change).expect("the tree is changed");
        let ran = state.lane(profile, &[]);
        let line = format!("{profile}/owner: not credited: {sentence}\n");
        assert_eq!(
            (ran.code, ran.out.as_str()),
            (1, line.as_str()),
            "{}",
            ran.err
        );
        let section = ran.section();
        assert_eq!(failure(&section), sentence);
        assert_eq!(member(&section, "credited"), Value::Bool(false));
        assert_eq!(member(&section, "executable"), Value::Null, "{name}");
        assert_eq!(member(&section, "cases"), Value::Array(Vec::new()));
    }
}

#[test]
fn a_failed_build_ends_the_role_with_exit_2_and_runs_no_case() {
    let (mut state, profile) = runnable();
    let cargo = fs::read_to_string(state.at("cargo")).expect("the stand-in reads");
    let failing = cargo.replacen("*) echo", "test) exit 7 ;;\n*) echo", 1);
    assert_ne!(failing, cargo, "the stand-in gains its failing arm");
    fs::remove_file(state.at("cargo")).expect("the stand-in goes");
    executable(&state.at("cargo"), &failing);
    let ran = state.lane(profile, &[]);
    let line = format!("{profile}/owner: not credited: the build exited 7\n");
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (2, line.as_str()),
        "{}",
        ran.err
    );
    let section = ran.section();
    assert_eq!(member(&section, "cases"), Value::Array(Vec::new()));
    assert_eq!(member(&section, "credited"), Value::Bool(false));
}

/// The role's two Cargo starts, `metadata` and the build, each carry `--locked`. A Cargo that refuses
/// the tree's lock at `metadata` ends the role with exit 2 ahead of the build and of every case.
#[test]
fn the_role_s_cargo_starts_are_locked_and_a_refused_lock_ends_the_role_at_metadata() {
    let (mut state, profile) = runnable();
    let cargo = fs::read_to_string(state.at("cargo")).expect("the stand-in reads");
    let log = state.at("cargo.log");
    let logged = format!(
        "[ \"$1\" = -V ] || echo \"$*\" >> '{}'\ncase \"$1\" in\n",
        log.to_str().expect("UTF-8")
    );
    let logging = cargo.replacen("case \"$1\" in\n", &logged, 1);
    assert_ne!(logging, cargo, "the stand-in gains its log");
    fs::remove_file(state.at("cargo")).expect("the stand-in goes");
    executable(&state.at("cargo"), &logging);
    let ran = state.lane(profile, &[]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let starts = fs::read_to_string(&log).expect("the log reads");
    let starts: Vec<Vec<&str>> = starts
        .lines()
        .map(|line| line.split(' ').collect())
        .collect();
    let firsts: Vec<&str> = starts.iter().map(|words| words[0]).collect();
    assert_eq!(firsts, ["metadata", "test"]);
    for words in &starts {
        assert!(words.contains(&"--locked"), "{words:?}");
    }

    let refusing = logging.replacen(
        "metadata) ",
        "metadata) case \" $* \" in *' --locked '*) exit 101 ;; esac; ",
        1,
    );
    assert_ne!(refusing, logging, "the stand-in gains its refusal");
    fs::remove_file(state.at("cargo")).expect("the stand-in goes");
    executable(&state.at("cargo"), &refusing);
    fs::remove_file(&log).expect("the log goes");
    let ran = state.lane(profile, &[]);
    let line = format!("{profile}/owner: not credited: cargo metadata exited 101\n");
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (2, line.as_str()),
        "{}",
        ran.err
    );
    let starts = fs::read_to_string(&log).expect("the log reads");
    assert_eq!(starts.lines().count(), 1, "{starts}");
    let section = ran.section();
    assert_eq!(member(&section, "cases"), Value::Array(Vec::new()));
    assert_eq!(member(&section, "credited"), Value::Bool(false));
}

/// `channel_state` returns a state whose containment profile runs on [`ROW`]. Its test executable
/// prints a census line, writes one request that names its mappings file to the requests FIFO,
/// reads the acknowledgement and prints the case's witnesses; its controller answers
/// `contain-endpoint` with the four lines that name the endpoint.
fn channel_state(requests: bool) -> State {
    let mut state = State::new();
    state.disposition(CHANNEL, "runs");
    let root = state.path.to_str().expect("UTF-8").to_owned();
    let listing = "if [ \"$1\" = --list ]; then\n    for last; do :; done\n    echo \"$last: test\"\n    exit 0\nfi\n";
    let exchange = if requests {
        "printf 'contain %s\\n' \"$KESTRIKE_MAPPINGS\" > \"$KESTRIKE_CONTROLLER_REQUESTS\"\n\
         read -r ack < \"$KESTRIKE_CONTROLLER_ACKS\"\n\
         [ \"$ack\" = \"contained $KESTRIKE_MAPPINGS\" ] || exit 3\n"
    } else {
        ""
    };
    let case = format!(
        "#!/bin/sh\n{listing}echo 'census before stall: holders 1'\necho 'stalled until the request'\n\
         {exchange}echo 'containment requests 1'\necho 'controller acknowledged true'\n\
         echo 'test {CHANNEL_CASE} ... ok'\necho\n\
         echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s'\n"
    );
    fs::remove_file(state.at("kestrike-stand-in")).expect("the stand-in goes");
    executable(&state.at("kestrike-stand-in"), &case);
    let controller = format!(
        "#!/bin/sh\n[ \"$1\" = contain-endpoint ] || exit 9\n\
         for word in fenced 'device contained' 'host contained' contained; do\n\
         echo \"$word {root}/mappings\"\ndone\n"
    );
    executable(&state.at("controller"), &controller);
    state
}

#[test]
fn a_channel_case_credits_with_one_acknowledged_exchange_and_is_unrun_with_no_controller() {
    let mut state = channel_state(true);
    let unrun = state.lane(CHANNEL, &[]);
    assert_eq!(unrun.code, 1, "{}{}", unrun.out, unrun.err);
    let sentence = format!(
        "{CHANNEL_CASE} unrun: no containment controller to fence the endpoint and contain the \
         device and host"
    );
    assert_eq!(failure(&unrun.section()), sentence);
    let controller = state.at("controller");
    let controller = controller.to_str().expect("UTF-8").to_owned();
    let ran = state.lane(CHANNEL, &["--controller", &controller, "--run-id", "ch"]);
    let verdict = format!("{CHANNEL}/owner: credited on platform row {ROW}\n");
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, verdict.as_str()),
        "{}",
        ran.err
    );
    let case = first_case(&ran.section());
    let Value::Array(channel) = member(&case, "channel") else {
        panic!("the case records its channel: {case:?}")
    };
    let [Value::Object(exchange)] = channel.as_slice() else {
        panic!("one exchange, not {channel:?}")
    };
    let root = state.path.to_str().expect("UTF-8").to_owned();
    assert_eq!(
        member(exchange, "request"),
        text(&format!("contain {root}/mappings"))
    );
    assert_eq!(member(exchange, "acknowledged"), Value::Bool(true));
    assert_eq!(
        member(exchange, "census"),
        Value::Array(vec![text("census before stall: holders 1")])
    );
    let run = ran.receipt_path();
    let run = run
        .parent()
        .expect("the receipt stands in the run directory");
    let fifos: Vec<_> = fs::read_dir(run)
        .expect("the run directory lists")
        .map(|entry| entry.expect("an entry").file_name())
        .filter(|name| {
            let name = name.to_string_lossy();
            name.ends_with(".requests") || name.ends_with(".acks")
        })
        .collect();
    assert_eq!(fifos, Vec::<std::ffi::OsString>::new(), "the FIFOs go");
}

#[test]
fn a_channel_case_that_sends_no_request_is_uncredited_for_its_missing_exchange() {
    let mut state = channel_state(false);
    let controller = state.at("controller");
    let controller = controller.to_str().expect("UTF-8").to_owned();
    let ran = state.lane(CHANNEL, &["--controller", &controller]);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    let sentence =
        format!("{CHANNEL_CASE} made 0 containment exchanges, not one acknowledged with a census");
    assert_eq!(failure(&ran.section()), sentence);
}
