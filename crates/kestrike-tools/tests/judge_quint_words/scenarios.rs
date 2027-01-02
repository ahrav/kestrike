//! [`identities`], [`records`], [`cases`], [`joins`] and [`shards`] list evidence that the judge
//! refuses, each with the exit code, the completion and the reason that `judge`, `pins` and
//! `derive` report for it.

use std::os::unix::fs::symlink;
use std::path::Path;

use kestrike_tools::quint_check::Command as Form;

use super::evidence::{
    GITHUB, HOST, JOINED, JOINED_BOUNDS, Made, Run, ZERO, argv, declared, head, identity, make,
    put, runner, shard_name, shards_of,
};

pub(super) type Variables = &'static [(&'static str, &'static str)];
pub(super) type Lay = Box<dyn Fn(&Path) + Send + Sync>;

pub(super) const WORDS: [&str; 3] = ["judge", "pins", "derive"];
const ZEROS: &str = "\"0000000000000000000000000000000000000000000000000000000000000000\"";
const HOST_NAME: &str = "host-20261204T112307Z-9f2c61ab";

pub(super) struct Scenario {
    pub name: &'static str,
    pub environment: Vec<(&'static str, &'static str)>,
    /// `None` starts `judge` and `pins` without `--revision` and `derive` with an empty one.
    pub revision: Option<&'static str>,
    /// The start names the evidence as `evidence` from the scratch directory.
    pub relative: bool,
    pub lay: Lay,
    pub code: u8,
    pub completion: &'static str,
    /// `<scratch>` stands for the scenario's directory and `<head>` for the checkout's commit.
    pub reason: String,
    /// The reason `derive` reports where it differs from `reason`.
    pub derived: Option<String>,
    pub words: &'static [&'static str],
}

pub(super) fn refused(
    name: &'static str,
    code: u8,
    reason: impl Into<String>,
    lay: Lay,
) -> Scenario {
    let completion = match code {
        1 => "completed",
        2 => "tool failure",
        _ => "exhausted",
    };
    Scenario {
        name,
        environment: Vec::new(),
        revision: Some(ZERO),
        relative: false,
        lay,
        code,
        completion,
        reason: reason.into(),
        derived: None,
        words: &WORDS,
    }
}

impl Scenario {
    pub(super) fn under(mut self, variables: &[(&'static str, &'static str)]) -> Self {
        self.environment.extend_from_slice(variables);
        self
    }

    fn timed_out(mut self) -> Self {
        self.completion = "timeout";
        self
    }
}

fn single(change: impl Fn(&mut Run) + Send + Sync + 'static) -> Lay {
    Box::new(move |scratch| {
        let mut run = Run::single(scratch);
        change(&mut run);
        run.write();
    })
}

pub(super) fn shards_directory(scratch: &Path) {
    make(&scratch.join("evidence"));
    make(&scratch.join("evidence/shards"));
}

/// A join of each shard of `run`, the two of a GitHub run or the eight of a host run, with empty
/// `quint` directories; `change` edits shard 0.
fn joined(run: Variables, change: impl Fn(&mut Run) + Send + Sync + 'static) -> Lay {
    Box::new(move |scratch| {
        shards_directory(scratch);
        let mut first = Run::shard(scratch, 0, run);
        change(&mut first);
        first.write();
        for index in 1..shards_of(run) {
            Run::shard(scratch, index, run).write();
        }
    })
}

fn with_identity(edits: &'static [(&'static str, Option<&'static str>)]) -> Lay {
    single(move |run| run.identity = Some(identity(None, edits)))
}

fn with_head(edits: &'static [(&'static str, Option<&'static str>)]) -> Lay {
    single(move |run| run.head = Some(head(None, edits)))
}

fn shard_identity(run: Variables, edits: &'static [(&'static str, Option<&'static str>)]) -> Lay {
    joined(run, move |shard| {
        shard.identity = Some(identity(Some((0, run)), edits))
    })
}

fn shard_head(run: Variables, edits: &'static [(&'static str, Option<&'static str>)]) -> Lay {
    joined(run, move |shard| shard.head = Some(head(Some(run), edits)))
}

/// The first case in name order that violates an invariant with no loop.
fn violation() -> &'static Made {
    runner().first(None, |case| {
        case.log.contains("Invariant q_inv") && !case.tail.contains("lasso")
    })
}

/// The first case in name order whose violation holds more than four states with no loop, by
/// its declared exact length (`exact`) or by its declared floor.
fn long_trace(exact: bool) -> &'static Made {
    runner().first(None, |case| {
        let held = if exact {
            case.trace
        } else {
            case.after.filter(|_| case.trace.is_none())
        };
        held.is_some_and(|states| states > 4) && !case.tail.contains("lasso")
    })
}

/// `shortened` lays a single run in which `case`'s log and result hold a trace of four states.
fn shortened(run: &mut Run, case: &Made) {
    run.one(&case.name, &[("trace", Some("4"))]);
    let kept = |line: &&str| {
        let state = line
            .strip_prefix("State ")
            .and_then(|rest| rest.split_once(':'));
        state.is_none_or(|(at, _)| at.parse::<usize>().is_ok_and(|at| at <= 4))
    };
    let log: String = case
        .log
        .lines()
        .filter(kept)
        .map(|line| format!("{line}\n"))
        .collect();
    run.texts.push((case.name.clone(), "quint.log".into(), log));
}

fn connect() -> &'static Made {
    runner().first(None, |case| {
        case.form == Form::Replay && case.tail.contains("per_action")
    })
}

fn simulation() -> &'static Made {
    runner().first(None, |case| case.form == Form::Simulate)
}

const ABSENT: &str =
    "unreadable <scratch>/evidence/identity.json: No such file or directory (os error 2)";

/// A single run whose identity record the judge refuses.
pub(super) fn identities() -> Vec<Scenario> {
    let java = declared("java", "version");
    let quint = declared("quint", "version");
    let unreadable = |words: &str| format!("unreadable <scratch>/evidence/identity.json: {words}");
    let tree = |name: &str, tool: &str| {
        let install = declared(tool, "install");
        format!("the {name} install tree differs from the declared sha256 {install}")
    };
    let other_quint = |ran: &str| {
        format!("quint '{ran}' or its node_modules tree differs from the declared {quint} install")
    };
    let mut relative = refused(
        "a_relative_evidence_path_is_named_as_given",
        2,
        "unreadable evidence/identity.json: No such file or directory (os error 2)",
        single(|run| run.identity = None),
    );
    relative.relative = true;
    let mut absent = refused(
        "an_absent_evidence_directory_is_a_tool_failure",
        2,
        ABSENT,
        Box::new(|_| ()),
    );
    // `judge_writes_the_report_and_the_receipt_and_exits_with_the_reports_code` of
    // `tests/judge_quint.rs` holds `judge` on an absent directory.
    absent.words = &["pins", "derive"];
    vec![
        absent,
        refused(
            "a_missing_identity_is_a_tool_failure",
            2,
            ABSENT,
            single(|run| run.identity = None),
        ),
        relative,
        refused(
            "an_identity_that_repeats_a_name_is_a_tool_failure",
            2,
            unreadable("the object repeats ['java']"),
            single(|run| run.identity = Some("{\"java\": 1, \"java\": 2}\n".into())),
        ),
        refused(
            "an_identity_whose_root_is_no_object_is_a_tool_failure",
            2,
            unreadable("the JSON root is not an object"),
            single(|run| run.identity = Some("[]\n".into())),
        ),
        refused(
            "an_identity_nested_past_the_reader_s_depth_is_a_tool_failure",
            2,
            unreadable("nesting deeper than the reader takes at byte 1000"),
            single(|run| {
                run.identity = Some(format!("{}{}\n", "[".repeat(2000), "]".repeat(2000)))
            }),
        ),
        refused(
            "another_java_version_is_a_tool_failure",
            2,
            format!("java reports 'openjdk version \"17.0.1\"', declared {java}"),
            with_identity(&[("java.version", Some("\"openjdk version \\\"17.0.1\\\"\""))]),
        ),
        refused(
            "another_jdk_tree_is_a_tool_failure",
            2,
            tree("JDK", "java"),
            with_identity(&[("java.install.sha256", Some(ZEROS))]),
        ),
        refused(
            "another_node_version_is_a_tool_failure",
            2,
            format!(
                "node reports 'v20.0.0', declared {}",
                declared("node", "version")
            ),
            with_identity(&[("node.version", Some("\"v20.0.0\""))]),
        ),
        refused(
            "another_node_tree_is_a_tool_failure",
            2,
            tree("Node.js", "node"),
            with_identity(&[("node.install.sha256", Some(ZEROS))]),
        ),
        refused(
            "another_apalache_tree_is_a_tool_failure",
            2,
            tree("Apalache", "apalache"),
            with_identity(&[("apalache.install.sha256", Some(ZEROS))]),
        ),
        refused(
            "another_quint_version_is_a_tool_failure",
            2,
            other_quint("0.1.0"),
            with_identity(&[("quint.version", Some("\"0.1.0\""))]),
        ),
        refused(
            "another_quint_tree_is_a_tool_failure",
            2,
            other_quint(&quint),
            with_identity(&[("quint.install.sha256", Some(ZEROS))]),
        ),
        refused(
            "another_launched_apalache_is_a_tool_failure",
            2,
            format!(
                "quint launches Apalache '0.1.0', declared {}",
                declared("apalache", "version")
            ),
            with_identity(&[("quint.apalache", Some("\"0.1.0\""))]),
        ),
        refused(
            "other_models_are_a_tool_failure",
            2,
            "the model, runner or replay source changed since the identity was taken",
            with_identity(&[("models", Some("{}"))]),
        ),
        refused(
            "an_identity_without_a_tool_is_malformed_evidence",
            2,
            "malformed evidence: KeyError('apalache')",
            with_identity(&[("apalache", None)]),
        ),
    ]
}

fn failure() -> String {
    format!(
        "{{\"case\": \"{}\", \"reason\": \"made refusal\"}}",
        violation().name
    )
}
const OTHER_COMMAND: &str = "the lane's runner command differs from its declared Quint argv";

/// A single run whose lane files or results record the judge refuses ahead of its cases.
pub(super) fn records() -> Vec<Scenario> {
    let java = declared("java", "version");
    let ones = "1".repeat(40);
    let named = &violation().name;
    let revised = move |receipt: &str| {
        format!("runner revision '{ZERO}' differs from receipt revision {receipt}")
    };
    let mut headless = refused(
        "the_revision_is_the_checkout_s_head_where_none_is_given",
        2,
        revised("'<head>'"),
        single(|_| ()),
    );
    headless.revision = None;
    headless.derived = Some(revised("None"));
    vec![
        refused(
            "a_missing_runner_command_is_a_tool_failure",
            2,
            "the lane recorded no runner command or exit: No such file or directory (os error 2)",
            single(|run| run.argv = None),
        ),
        refused(
            "an_exit_that_is_no_number_is_a_tool_failure",
            2,
            "the lane recorded no runner command or exit: invalid literal for int() with base 10: 'x'",
            single(|run| run.exit = Some("x\n".into())),
        ),
        refused(
            "another_runner_command_is_a_tool_failure",
            2,
            OTHER_COMMAND,
            Box::new(|scratch| {
                let mut run = Run::single(scratch);
                let output = format!("{}/evidence/quint", scratch.display());
                run.argv = Some(argv(&output, Some(9), None, "bash"));
                run.write();
            }),
        ),
        refused(
            "a_runner_started_by_another_program_is_a_tool_failure",
            2,
            OTHER_COMMAND,
            Box::new(|scratch| {
                let mut run = Run::single(scratch);
                let output = format!("{}/evidence/quint", scratch.display());
                run.argv = Some(argv(&output, None, None, "sh"));
                run.write();
            }),
        ),
        refused(
            "an_interrupted_run_is_incomplete",
            3,
            "the run was interrupted (exit 124)",
            single(|run| run.exit = Some("124\n".into())),
        )
        .under(&GITHUB)
        .under(&[("GITHUB_JOB", "quint")])
        .timed_out(),
        refused(
            "a_failed_run_without_a_record_is_a_tool_failure",
            2,
            "the runner exited 1 before recording a case outcome",
            single(|run| (run.exit, run.head) = (Some("1\n".into()), None)),
        ),
        refused(
            "a_failed_run_that_names_its_case_is_a_mismatch",
            1,
            format!("the runner exited 1: it refused {named} by its outcome: made refusal"),
            single(|run| {
                run.exit = Some("1\n".into());
                let failure = failure();
                let edits = [
                    ("complete", Some("false")),
                    ("failure", Some(failure.as_str())),
                ];
                run.head = Some(head(None, &edits));
            }),
        ),
        refused(
            "a_missing_record_is_a_tool_failure",
            2,
            "unreadable <scratch>/evidence/results.json: No such file or directory (os error 2)",
            single(|run| run.head = None),
        ),
        refused(
            "another_revision_is_a_tool_failure",
            2,
            format!("runner revision '{ones}' differs from receipt revision '{ZERO}'"),
            with_head(&[(
                "revision",
                Some("\"1111111111111111111111111111111111111111\""),
            )]),
        ),
        headless,
        refused(
            "a_named_failure_is_a_mismatch",
            1,
            format!(
                "the runner's record names a failure: {{'case': '{named}', 'reason': 'made refusal'}}"
            ),
            single(|run| run.head = Some(head(None, &[("failure", Some(failure().as_str()))]))),
        ),
        refused(
            "an_incomplete_record_is_a_mismatch",
            1,
            "the runner's record is incomplete",
            with_head(&[("complete", Some("false"))]),
        ),
        refused(
            "a_dirty_worktree_is_a_mismatch",
            1,
            "the runner ran on a worktree with modified tracked files: ['quint/session.qnt']",
            with_head(&[("dirty", Some("[\"quint/session.qnt\"]"))]),
        ),
        refused(
            "another_runtime_is_a_tool_failure",
            2,
            format!("the runner ran under 'openjdk version \"17.0.1\"\\n', declared java {java}"),
            with_head(&[("runtime", Some("\"openjdk version \\\"17.0.1\\\"\\n\""))]),
        ),
        refused(
            "another_quint_in_the_record_is_a_tool_failure",
            2,
            format!(
                "the runner ran quint '0.1.0', declared {}",
                declared("quint", "version")
            ),
            with_head(&[("quint", Some("\"0.1.0\""))]),
        ),
        refused(
            "a_record_that_repeats_a_name_is_a_tool_failure",
            2,
            "unreadable <scratch>/evidence/results.json: the object repeats ['quint']",
            single(|run| run.head = Some(format!("\"quint\": \"0.0.0\", {}", head(None, &[])))),
        ),
    ]
}

/// A single run in which the judge refuses one case's evidence or the cases' directory.
pub(super) fn cases() -> Vec<Scenario> {
    let first = &violation().name;
    let actions: Vec<String> = connect()
        .tail
        .split_once("\"per_action\": {")
        .and_then(|(_, rest)| rest.split_once('}'))
        .expect("the Connect replay's result counts each action")
        .0
        .split(", ")
        .map(|pair| pair.replace('"', "'"))
        .collect();
    let (twin, reach) = (long_trace(true), long_trace(false));
    let (length, floor) = (
        twin.trace.unwrap_or_default(),
        reach.after.unwrap_or_default(),
    );
    // A trace holds at most one state more than the case's `BOUND`, or its own count of states
    // where the case has no such constant.
    let bound = reach.stated.split_once("\"BOUND\": \"");
    let limit = bound.map_or(4, |(_, rest)| {
        let digits = rest.split('"').next().unwrap_or_default();
        digits.parse::<usize>().expect("a bound counts") + 1
    });
    vec![
        refused(
            "a_trace_shorter_than_its_declared_length_is_a_mismatch",
            1,
            format!(
                "{0}: raw evidence refused: {0}: the violation's trace holds 4 states, not states \
                 1 to {length} in order",
                twin.name
            ),
            single(|run| shortened(run, long_trace(true))),
        ),
        refused(
            "a_trace_at_or_below_its_declared_floor_is_a_mismatch",
            1,
            format!(
                "{0}: raw evidence refused: {0}: the violation's trace holds 4 states labelled \
                 ['1', '2', '3', '4'], not states 1 to N in order with {floor} < N <= {limit}",
                reach.name
            ),
            single(|run| shortened(run, long_trace(false))),
        ),
        refused(
            "a_log_the_runner_refuses_is_a_mismatch",
            1,
            format!(
                "{first}: raw evidence refused: {first}: expected 'Error: Invariant q_inv is \
                 violated.' (exit 1)"
            ),
            single(|run| {
                let name = &violation().name;
                run.one(name, &[]);
                run.texts
                    .push((name.clone(), "quint.log".into(), "no outcome\n".into()));
            }),
        ),
        refused(
            "a_connect_replay_of_fewer_traces_is_a_mismatch",
            1,
            format!(
                "connect-replay: raw evidence refused: connect-replay: the replay ran 59 traces of \
                 2050 actions reaching {{{}}}",
                actions.join(", ")
            ),
            single(|run| {
                let case = connect();
                let members = [("traces", Some("59"))];
                run.one(&case.name, &members);
                let log = case.log.replace("traces=60", "traces=59");
                run.texts.push((case.name.clone(), "quint.log".into(), log));
            }),
        ),
        refused(
            "a_joint_replay_that_states_no_bounds_is_a_mismatch",
            1,
            format!("{JOINED}: result trace bounds differ from the declaration"),
            single(|run| run.one(JOINED, &[("trace_bounds", None)])),
        ),
        refused(
            "a_joint_replay_that_states_another_bound_is_a_mismatch",
            1,
            format!("{JOINED}: result trace bounds differ from the declaration"),
            single(|run| {
                let other = JOINED_BOUNDS.replace("25", "12");
                let (_, other) = other.split_once(": ").expect("a member");
                run.one(JOINED, &[("trace_bounds", Some(other))]);
            }),
        ),
        refused(
            "a_joint_replay_that_states_constants_beside_its_bounds_is_a_mismatch",
            1,
            format!("{JOINED}: result trace bounds differ from the declaration"),
            single(|run| run.one(JOINED, &[("constants", Some(r#"{"BOUND": "12"}"#))])),
        ),
        refused(
            "a_suffix_replay_that_states_no_bounds_is_a_mismatch",
            1,
            "suffix-replay: result trace bounds differ from the declaration",
            single(|run| run.one("suffix-replay", &[("trace_bounds", None)])),
        ),
        refused(
            "an_average_that_is_not_finite_is_malformed_evidence",
            2,
            "malformed evidence: simulation records an average trace length of inf, not a finite \
             number at or above zero",
            single(|run| {
                let case = simulation();
                let lengths = "{\"max\": 41, \"min\": 41, \"average\": Infinity}";
                let members = [("lengths", Some(lengths))];
                run.one(&case.name, &members);
                let average = format!("average=1{}", "0".repeat(309));
                let log = case.log.replace("average=41.0", &average);
                run.texts.push((case.name.clone(), "quint.log".into(), log));
            }),
        ),
        refused(
            "a_case_directory_that_cannot_be_resolved_is_a_tool_failure",
            2,
            "<scratch>/evidence/quint cannot be resolved: symlink loop from <scratch>/evidence/quint",
            Box::new(|scratch| {
                let mut run = Run::single(scratch);
                run.cases = None;
                run.write();
                let quint = scratch.join("evidence/quint");
                symlink(&quint, &quint).expect("the link is made");
            }),
        ),
    ]
}

const NO_RUN: &str = "Quint shards require a GitHub run and attempt in GITHUB_RUN_ID and \
    GITHUB_RUN_ATTEMPT, or a host run's name in QUINT_HOST_RUN, which `bash scripts/tool.sh \
    judge-quint host-run` mints";
const OTHER_RUN: &str = "Quint shard 0's results record another run or attempt";
const OTHER_SHARD: &str = "Quint shard 0 records another shard, run or attempt";
const FOREIGN: &str = "Quint shard 0 has a foreign output or Quint executable";
const LATER: Variables = &[("GITHUB_RUN_ID", "42"), ("GITHUB_RUN_ATTEMPT", "4")];

fn needs(attempt: u8) -> String {
    format!(
        "Quint needs precisely this attempt's shard artifacts: ['quint-shard-0-42-{attempt}', \
         'quint-shard-1-42-{attempt}']"
    )
}

/// The refusal of a host run's join whose entries are not the names of its eight shards.
fn host_needs() -> String {
    let names: Vec<String> = [0, 1, 2, 3, 4, 5, 6, 7]
        .iter()
        .map(|index| format!("'quint-shard-{index}-{HOST_NAME}'"))
        .collect();
    format!(
        "Quint needs precisely this attempt's shard artifacts: [{}]",
        names.join(", ")
    )
}

/// A join that holds the shards `indices` under the names `run` gives them, each with an empty
/// `quint` directory.
fn holding(run: Variables, indices: std::ops::Range<usize>) -> Lay {
    Box::new(move |scratch| {
        shards_directory(scratch);
        for index in indices.clone() {
            Run::shard(scratch, index, run).write();
        }
    })
}

/// A join of `run` whose first shard a run of `other` made, as that run writes its shard 0: its
/// identity, its command and its results are the other run's, and its directory stands under the
/// name that `run` gives its shard 0. Every further shard is `run`'s own.
fn first_made_by(run: Variables, other: Variables) -> Lay {
    Box::new(move |scratch| {
        shards_directory(scratch);
        let mut first = Run::shard(scratch, 0, other);
        first.directory = scratch.join("evidence/shards").join(shard_name(0, run));
        first.write();
        for index in 1..shards_of(run) {
            Run::shard(scratch, index, run).write();
        }
    })
}

/// A join whose environment, shard directories or shard records the judge refuses.
pub(super) fn joins() -> Vec<Scenario> {
    let light = |run: Variables| joined(run, |_| ());
    vec![
        refused(
            "shards_under_no_run_are_a_tool_failure",
            2,
            NO_RUN,
            light(&GITHUB),
        ),
        refused(
            "a_host_run_beside_a_github_run_is_a_tool_failure",
            2,
            "Quint shards name one run: QUINT_HOST_RUN is set beside GITHUB_RUN_ID and \
             GITHUB_RUN_ATTEMPT",
            light(&GITHUB),
        )
        .under(&GITHUB)
        .under(&HOST),
        refused(
            "a_host_variable_of_another_form_is_a_tool_failure",
            2,
            "QUINT_HOST_RUN holds '42', which is no host run's name",
            light(&GITHUB),
        )
        .under(&[("QUINT_HOST_RUN", "42")]),
        refused(
            "a_host_run_s_name_in_a_ci_variable_is_a_tool_failure",
            2,
            NO_RUN,
            light(&GITHUB),
        )
        .under(&[("GITHUB_RUN_ID", HOST_NAME), ("GITHUB_RUN_ATTEMPT", "3")]),
        refused(
            "a_missing_shard_is_incomplete",
            3,
            needs(3),
            Box::new(|scratch| {
                shards_directory(scratch);
                Run::shard(scratch, 0, &GITHUB).write();
            }),
        )
        .under(&GITHUB),
        refused(
            "a_shard_of_another_attempt_is_incomplete",
            3,
            needs(4),
            light(&GITHUB),
        )
        .under(LATER),
        refused(
            "a_host_join_of_the_two_shards_a_host_run_had_is_incomplete",
            3,
            host_needs(),
            holding(&HOST, 0..2),
        )
        .under(&HOST),
        refused(
            "a_host_join_that_lacks_its_last_shard_is_incomplete",
            3,
            host_needs(),
            holding(&HOST, 0..7),
        )
        .under(&HOST),
        refused(
            "a_github_join_of_eight_directories_under_its_run_s_names_is_incomplete",
            3,
            needs(3),
            holding(&GITHUB, 0..8),
        )
        .under(&GITHUB),
        refused(
            "a_shard_extracted_flat_is_incomplete",
            3,
            needs(3),
            Box::new(|scratch| {
                make(&scratch.join("evidence"));
                let mut flat = Run::shard(scratch, 0, &GITHUB);
                flat.directory = scratch.join("evidence/shards");
                flat.write();
            }),
        )
        .under(&GITHUB),
        refused(
            "an_interrupted_shard_is_incomplete",
            3,
            "the run was interrupted (exit 124)",
            joined(&GITHUB, |shard| shard.exit = Some("124\n".into())),
        )
        .under(&GITHUB)
        .timed_out(),
        refused(
            "a_shard_record_of_both_kinds_of_run_is_a_tool_failure",
            2,
            OTHER_RUN,
            shard_head(
                &GITHUB,
                &[(
                    "host",
                    Some("{\"QUINT_HOST_RUN\": \"host-20261204T112307Z-9f2c61ab\"}"),
                )],
            ),
        )
        .under(&GITHUB),
        refused(
            "a_host_shard_record_without_its_host_member_is_a_tool_failure",
            2,
            OTHER_RUN,
            shard_head(&HOST, &[("host", None)]),
        )
        .under(&HOST),
        refused(
            "a_shard_that_is_a_file_is_a_tool_failure",
            2,
            "Quint shard 0 is not an artifact directory",
            Box::new(|scratch| {
                shards_directory(scratch);
                let shards = scratch.join("evidence/shards");
                put(&shards.join(shard_name(0, &GITHUB)), "made\n");
                Run::shard(scratch, 1, &GITHUB).write();
            }),
        )
        .under(&GITHUB),
        refused(
            "a_link_among_a_shard_s_files_is_a_tool_failure",
            2,
            "Quint shard 0 contains a symbolic link",
            Box::new(|scratch| {
                shards_directory(scratch);
                let mut first = Run::shard(scratch, 0, &GITHUB);
                first.text = None;
                first.write();
                symlink("quint.exit", first.directory.join("quint.txt")).expect("the link is made");
                Run::shard(scratch, 1, &GITHUB).write();
            }),
        )
        .under(&GITHUB),
        refused(
            "a_shard_without_its_case_directory_is_a_tool_failure",
            2,
            "Quint shard 0 has no raw case directory",
            joined(&GITHUB, |shard| shard.cases = None),
        )
        .under(&GITHUB),
    ]
}

/// A join in which the judge refuses shard 0's identity, command, record or one case.
pub(super) fn shards() -> Vec<Scenario> {
    let first = &runner().first(Some((0, 2)), |_| true).name;
    vec![
        refused(
            "a_shard_of_another_index_is_a_tool_failure",
            2,
            OTHER_SHARD,
            shard_identity(&GITHUB, &[("shard.index", Some("1"))]),
        )
        .under(&GITHUB),
        refused(
            "a_shard_without_its_marker_is_a_tool_failure",
            2,
            OTHER_SHARD,
            joined(&GITHUB, |shard| shard.identity = Some(identity(None, &[]))),
        )
        .under(&GITHUB),
        refused(
            "a_github_shard_under_a_host_run_is_a_tool_failure",
            2,
            OTHER_SHARD,
            Box::new(|scratch| {
                shards_directory(scratch);
                for index in 0..shards_of(&HOST) {
                    let mut shard = Run::shard(scratch, index, &GITHUB);
                    shard.directory = scratch
                        .join("evidence/shards")
                        .join(shard_name(index, &HOST));
                    shard.write();
                }
            }),
        )
        .under(&HOST),
        refused(
            "a_host_join_whose_first_shard_a_github_run_made_is_a_tool_failure",
            2,
            OTHER_SHARD,
            first_made_by(&HOST, &GITHUB),
        )
        .under(&HOST),
        refused(
            "a_github_join_whose_first_shard_a_host_run_made_is_a_tool_failure",
            2,
            OTHER_SHARD,
            first_made_by(&GITHUB, &HOST),
        )
        .under(&GITHUB),
        refused(
            "a_host_shard_of_another_registry_is_a_tool_failure",
            2,
            format!(
                "Quint shard 0 records another registry than this checkout's \
                 verification/quint/expected.json: '{}'",
                "0".repeat(64)
            ),
            shard_identity(&HOST, &[("shard.registry", Some(ZEROS))]),
        )
        .under(&HOST),
        refused(
            "a_producer_path_that_is_not_normalized_is_a_tool_failure",
            2,
            "Quint producer path is not normalized: '/producer/../0/quint'",
            shard_identity(
                &GITHUB,
                &[("shard.output", Some("\"/producer/../0/quint\""))],
            ),
        )
        .under(&GITHUB),
        refused(
            "a_producer_path_that_is_no_text_is_a_tool_failure",
            2,
            "Quint producer path is invalid: 5",
            shard_identity(&GITHUB, &[("shard.output", Some("5"))]),
        )
        .under(&GITHUB),
        refused(
            "a_foreign_output_is_a_tool_failure",
            2,
            FOREIGN,
            shard_identity(&GITHUB, &[("shard.output", Some("\"/producer/0/other\""))]),
        )
        .under(&GITHUB),
        refused(
            "a_foreign_executable_is_a_tool_failure",
            2,
            FOREIGN,
            shard_identity(
                &GITHUB,
                &[("shard.executable", Some("\"/elsewhere/quint\""))],
            ),
        )
        .under(&GITHUB),
        refused(
            "another_shard_command_is_a_tool_failure",
            2,
            OTHER_COMMAND,
            joined(&GITHUB, |shard| {
                shard.argv = Some(argv("/producer/0/quint", None, None, "bash"));
            }),
        )
        .under(&GITHUB),
        refused(
            "a_shard_record_of_another_run_is_a_tool_failure",
            2,
            OTHER_RUN,
            joined(&GITHUB, |shard| shard.head = Some(head(Some(LATER), &[]))),
        )
        .under(&GITHUB),
        refused(
            "a_host_shard_started_outside_its_window_is_a_tool_failure",
            2,
            format!(
                "Quint shard 0's runner started at 2026-12-05T11:24:07+00:00, outside the 600 \
                 minutes behind the second its run's name {HOST_NAME} states and the 5-minute \
                 clock slack"
            ),
            shard_head(&HOST, &[("date", Some("\"2026-12-05T11:24:07+00:00\""))]),
        )
        .under(&HOST),
        refused(
            "a_host_shard_start_without_an_offset_is_a_tool_failure",
            2,
            "Quint shard 0's results record the start '2026-12-04T11:24:07', no time with a UTC \
             offset",
            shard_head(&HOST, &[("date", Some("\"2026-12-04T11:24:07\""))]),
        )
        .under(&HOST),
        refused(
            "a_link_in_a_shard_s_case_is_a_tool_failure",
            2,
            format!("{first}: a case artifact contains a symbolic link"),
            joined(&GITHUB, |shard| {
                let name = &runner().first(Some((0, 2)), |_| true).name;
                shard.one(name, &[]);
                shard
                    .links
                    .push((name.clone(), "quint.log".into(), "elsewhere.log".into()));
            }),
        )
        .under(&GITHUB),
        refused(
            "a_written_join_without_its_shards_is_judged_as_a_single_run",
            2,
            ABSENT,
            Box::new(|scratch| {
                let evidence = scratch.join("evidence");
                make(&evidence);
                put(&evidence.join("quint-shards.json"), "{}\n");
                put(&evidence.join("pins.txt"), "- Quint shard 0: made\n");
                let report = "{\"code\": 0, \"credited\": true, \"shards\": {}}\n";
                put(&evidence.join("report.json"), report);
            }),
        )
        .under(&GITHUB),
    ]
}
