//! The cases hold the text of `.github/workflows/agent-checks.yml` and `.github/workflows/hardware.yml`,
//! with the files a case names beside them, to the rules of each lane's step and deadlines, the jobs'
//! runners, the gate's steps and the events that start a run. The cases read the checkout's files in the
//! test's own process. On Linux, these cases also run child processes, with a lane's scratch
//! directory for their files:
//!
//! - `each_revision_step_reads_a_revision_that_holds_no_launcher`,
//!   `each_revision_step_refuses_a_relative_home_or_search_path_entry_ahead_of_the_launcher`,
//!   `each_revision_step_keeps_every_file_of_the_revision` and
//!   `the_gate_s_build_reads_no_cargo_configuration_of_the_revision` run the revision step of each
//!   device job of `.github/workflows/hardware.yml`, `hardware` and `fis`, under `bash`, and the
//!   last of the four then runs Cargo with an alias in the revision's top;
//! - `each_device_job_empties_its_workspace_ahead_of_its_checkouts` runs the first step of each of
//!   those jobs under `bash` and `unshare`;
//! - `a_tlc_startup_failure_clears_the_previous_run` and `a_refused_tlc_start_keeps_the_previous_evidence`
//!   run `scripts/rust-lane.sh tlc` from the checkout's top with stand-ins for its tools;
//! - `software_jobs_use_only_dedicated_build_runner_roles` runs the literal `run` block of the FIS
//!   process-cases step under `bash` with a stand-in `cargo` first on `PATH`.
//!
//! A case that names a missing job fails with the job's name.

mod event_policy;
mod run_reader;
pub mod selector;
pub mod workflow;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use kestrike_tools::classes::{SPACE, WORD, captures_bounded, compiled};
use kestrike_tools::json::{self, Value};
use kestrike_tools::judge_quint::SHARDS;
use regex::{Captures, Regex};

use selector::Selector;
use workflow::{
    ADDED_STEPS, HARDWARE_WORKFLOW, HOSTED, LANES, MARGIN_MINUTES, NAME, RUST_LANES, WORKFLOW,
    lane_calls, lane_commands, pinned_runner, read, run_values, runner, rust_jobs, workflow_jobs,
};

const EVENTS: [&str; 4] = ["pull_request", "push", "schedule", "workflow_dispatch"];

/// A workflow step may start these `scripts/rust-lane.sh` commands besides the lanes and [`ADDED_STEPS`].
const AUXILIARY: [&str; 3] = ["herdtools", "summary", "toolchains"];

fn matched<'h>(pattern: &str, text: &'h str) -> Captures<'h> {
    captured(&compiled(pattern), text)
}

fn captured<'h>(pattern: &Regex, text: &'h str) -> Captures<'h> {
    pattern
        .captures(text)
        .unwrap_or_else(|| panic!("{pattern} matched nothing in {text}"))
}

fn search(pattern: &str, text: &str) -> bool {
    compiled(pattern).is_match(text)
}

fn find_all<'h>(pattern: &str, text: &'h str) -> Vec<&'h str> {
    groups(&compiled(pattern), text)
}

fn groups<'h>(pattern: &Regex, text: &'h str) -> Vec<&'h str> {
    pattern
        .captures_iter(text)
        .map(|found| found.get(1).expect("the pattern has a group").as_str())
        .collect()
}

/// # Panics
///
/// `number` panics on digits outside ASCII and on a value past the range of `u64`.
fn number(digits: &str) -> i128 {
    digits
        .parse::<u64>()
        .map(i128::from)
        .unwrap_or_else(|error| panic!("{digits} reads as a u64: {error}"))
}

fn sorted<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut names: Vec<&str> = names.into_iter().collect();
    names.sort_unstable();
    names
}

#[track_caller]
fn assert_in(needle: &str, haystack: &str) {
    assert!(
        haystack.contains(needle),
        "{needle:?} not found in {haystack}"
    );
}

#[track_caller]
fn assert_not_in(needle: &str, haystack: &str) {
    assert!(!haystack.contains(needle), "{needle:?} found in {haystack}");
}

fn first<T>(items: &[T], count: usize) -> &[T] {
    &items[..items.len().min(count)]
}

const CALLS: &str = "\
on:
  push:
    paths:
      - scripts/rust-lane.sh
jobs:
  herd:
    steps:
      # scripts/rust-lane.sh has the lanes
      - name: Herd tools
        run: >-
          exec timeout --kill-after=60s 5m
          bash scripts/rust-lane.sh herdtools
         # scripts/rust-lane.sh stands in a comment
      - name: Loom
        run: bash scripts/rust-lane.sh toolchains && bash scripts/rust-lane.sh loom \"$MODULE\"
      - run: bash scripts/rust-lane.sh summary workspace
      - name: Sanitizer
        run: |
          grep -c lane scripts/rust-lane.sh
          bash scripts/rust-lane.sh tsan; echo done
      - name: Litmus
        run: bash scripts/rust-lane.sh  litmus
";

/// `unknown_calls` returns the first argument of each `scripts/rust-lane.sh` call of `text` that names no
/// lane of [`LANES`], step of [`ADDED_STEPS`] or command of [`AUXILIARY`]. A call is the script's path,
/// spaces or tabs, and an argument that runs to white space or one of the shell's `;&|()<>`.
/// `unknown_calls` searches each line whose first character behind its spaces is not `#`, and takes the
/// first call of each [`run_values`] value, where a folded block's line break between the path and the
/// argument reads as a space.
fn unknown_calls(text: &str) -> BTreeSet<String> {
    let call = compiled(r"scripts/rust-lane\.sh[ \t]+([^\s;&|()<>]+)");
    let added: Vec<&str> = ADDED_STEPS
        .iter()
        .flat_map(|(_, steps)| steps.iter().map(|(step, _)| *step))
        .collect();
    assert_eq!(
        workflow::foreign(text),
        None,
        "the text holds a character the run reader refuses"
    );
    let values = run_values(text);
    if let Some(hidden) = values.iter().find(|value| value.hides()) {
        panic!("the run reader cannot tell which lane a value starts: {hidden:?}");
    }
    let firsts = values
        .iter()
        .filter_map(|value| groups(&call, &value.text).into_iter().next());
    text.lines()
        .filter(|line| !line.trim_start_matches(' ').starts_with('#'))
        .flat_map(|line| groups(&call, line))
        .chain(firsts)
        .filter(|word| !(LANES.contains(word) || added.contains(word) || AUXILIARY.contains(word)))
        .map(str::to_owned)
        .collect()
}

#[test]
fn every_lane_step_execs_its_deadline() {
    let text = read(WORKFLOW) + &read(HARDWARE_WORKFLOW);
    let commands = workflow::checkout_lane_commands();
    assert_eq!(sorted(commands.names()), sorted(LANES));
    for (lane, command) in commands.iter() {
        let step = compiled(&format!(
            r"^exec timeout --kill-after=\d+s \d+m bash scripts/rust-lane\.sh {}",
            regex::escape(lane)
        ));
        assert!(
            captures_bounded(&step, command, 0).is_some(),
            "lane {lane}: {command}"
        );
    }
    assert_eq!(
        unknown_calls(&text),
        BTreeSet::new(),
        "a workflow starts scripts/rust-lane.sh with a first argument that names no lane, step or helper command"
    );
    assert_eq!(unknown_calls(CALLS), BTreeSet::new());
    for delimiter in [';', '&', '|', '(', ')', '<', '>'] {
        let line = format!("run: bash scripts/rust-lane.sh summary{delimiter} workspace");
        assert_eq!(unknown_calls(&line), BTreeSet::new(), "{line}");
    }
    for (stands, changed, unknown) in [
        ("summary workspace", "lane-typo", "lane-typo"),
        ("rust-lane.sh tsan", "rust-lane.sh lane-typo", "lane-typo"),
        (
            "rust-lane.sh  litmus",
            "rust-lane.sh  lane-typo",
            "lane-typo",
        ),
        (
            "rust-lane.sh herdtools",
            "rust-lane.sh herdtools.bak",
            "herdtools.bak",
        ),
        (
            "rust-lane.sh toolchains",
            "rust-lane.sh lane-typo",
            "lane-typo",
        ),
        ("rust-lane.sh loom", "rust-lane.sh lane-typo", "lane-typo"),
        (
            "rust-lane.sh herdtools",
            "rust-lane.sh\n          lane-typo",
            "lane-typo",
        ),
        (
            "summary workspace",
            "summary workspace # scripts/rust-lane.sh old",
            "old",
        ),
        ("loom \"$MODULE\"", "\"$MODULE\"", "\"$MODULE\""),
    ] {
        assert_eq!(CALLS.matches(stands).count(), 1, "{stands}");
        assert_eq!(
            unknown_calls(&CALLS.replace(stands, changed)),
            BTreeSet::from([unknown.to_owned()]),
            "{changed}"
        );
    }
}

/// Only a leg that names a native install replaces the pinned `SPDK_PKG_CONFIG_PATH`, and the
/// install's line stands behind the pins, where the later assignment of a name wins.
#[cfg(target_os = "linux")]
fn native_install_replaces_the_pinned_path() {
    use kestrike_tools::tools::hardware_gate::{Job, revision};
    use std::ffi::OsString;

    let lane = crate::rust_lane::Lane::new();
    let root = lane.path("revision");
    crate::pre_push_checks::push::directory(&root.join(".github/workflows"), 0o700);
    let workflow = "env:\n  STABLE: \"1.99.0\"\n  SPDK_PKG_CONFIG_PATH: /portable\n\njobs:\n";
    fs::write(root.join(".github/workflows/agent-checks.yml"), workflow).expect("the workflow");
    for (native, written) in [
        ("", "STABLE=1.99.0\nSPDK_PKG_CONFIG_PATH=/portable\n"),
        (
            "/usr/local/lib/pkgconfig",
            "STABLE=1.99.0\nSPDK_PKG_CONFIG_PATH=/portable\nSPDK_PKG_CONFIG_PATH=/usr/local/lib/pkgconfig\n",
        ),
    ] {
        let pins = root.join(format!("env-{}", native.len()));
        let env = |name: &str| match name {
            "GITHUB_ENV" => Some(OsString::from(&pins)),
            "GITHUB_OUTPUT" => Some(OsString::from(root.join("output"))),
            "NATIVE_SPDK" => Some(OsString::from(native)),
            _ => None,
        };
        revision(Job::Hardware, &root, &env).expect("the revision reads");
        assert_eq!(
            fs::read_to_string(&pins).expect("the pins"),
            written,
            "{native:?}"
        );
    }
}

/// The line of a hardware workflow step that installs the stable toolchain `agent-checks.yml` of the
/// checkout pins, which the launcher builds the step's tool with.
pub(crate) const REVISION_TOOLCHAIN: &str = "\n          rustup toolchain install \"$(sed -n 's/^  STABLE: \"\\([^\"]*\\)\".*/\\1/p' .github/workflows/agent-checks.yml)\" --profile minimal\n";

pub(crate) fn revision_lines(job: &str) -> String {
    format!(
        "\n          case ${{CARGO_HOME:-/}} in /*) ;; *) echo \"CARGO_HOME is a relative path\" >&2; exit 1 ;; esac\n          case ${{RUSTUP_HOME:-/}} in /*) ;; *) echo \"RUSTUP_HOME is a relative path\" >&2; exit 1 ;; esac\n          case :${{PATH-/}}: in *::* | *:[!/]*) echo \"PATH holds an empty or a relative entry\" >&2; exit 1 ;; esac\n          rustup toolchain install \"$(sed -n 's/^  STABLE: \"\\([^\"]*\\)\".*/\\1/p' ../gate/.github/workflows/agent-checks.yml)\" --profile minimal\n          bash ../gate/scripts/tool.sh hardware-gate revision {job}\n          rm -rf ../gate\n"
    )
}

/// The device job's step that checks out `actions/checkout`'s default `ref` into `gate`.
pub(crate) const GATE_CHECKOUT: &str = "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1\n        with:\n          path: gate\n          persist-credentials: false\n";

const EMPTY_WORKSPACE: &str = "Empty workspace";
const REVISION_STEP: &str = "Pins and workflow shape of the checked-out revision";

/// `checkouts` returns the `with` mapping of each `actions/checkout` step of `job`, in the job's
/// order.
fn checkouts(job: &str) -> Vec<workflow::Keyed> {
    let steps = workflow::steps(job).expect("the job's steps read");
    let checkout = |step: &&workflow::Keyed| {
        step.find("uses")
            .is_some_and(|uses| uses.starts_with("actions/checkout@"))
    };
    steps
        .iter()
        .filter(checkout)
        .map(|step| members(step.find("with").unwrap_or(""), 10))
        .collect()
}

/// `members` returns the keys of the mapping `nested`: the value that [`workflow::steps`] or
/// [`workflow::job_keys`] gives a key whose members stand on the lines below it, `indent`
/// blanks deep. A line without a character stays a line, so a literal block of the mapping
/// keeps its blank lines.
///
/// # Panics
///
/// `members` panics with the line that holds a character behind fewer than `indent` blanks, and
/// where the lines read as no mapping.
fn members(nested: &str, indent: usize) -> workflow::Keyed {
    let blanks = " ".repeat(indent);
    let lines: Vec<&str> = nested
        .lines()
        .map(|line| match line {
            "" => line,
            _ => line
                .strip_prefix(blanks.as_str())
                .unwrap_or_else(|| panic!("{line:?} is no member of the mapping")),
        })
        .collect();
    workflow::workflow_keys(&lines.join("\n")).expect("the mapping's members read")
}

fn checkout_paths(job: &str) -> Result<(String, String), String> {
    use std::ffi::OsStr;
    use std::path::{Component, Path};

    let placed = checkouts(job);
    let [revision, gate] = placed.as_slice() else {
        return Err(format!("the job has {} checkout steps", placed.len()));
    };
    let path = |with: &workflow::Keyed| with.find("path").unwrap_or("").to_owned();
    let (revision, gate) = (path(revision), path(gate));
    for path in [&revision, &gate] {
        let mut parts = Path::new(path).components();
        let one = matches!(
            (parts.next(), parts.next()),
            (Some(Component::Normal(part)), None) if part == OsStr::new(path)
        );
        if !one {
            return Err(format!(
                "the checkout path {path:?} is no directory of the workspace's top"
            ));
        }
    }
    if revision == gate {
        return Err(format!("both checkouts share the directory {revision:?}"));
    }
    let (at, _) = named_step(job, REVISION_STEP);
    if at != revision {
        return Err(format!(
            "the revision step runs in {at:?} and the revision's checkout is {revision:?}"
        ));
    }
    Ok((revision, gate))
}

/// `keyed_step` returns the keys of the step of `job` named `name`.
///
/// # Panics
///
/// `keyed_step` panics with the name where `job` holds no such step.
fn keyed_step(job: &str, name: &str) -> workflow::Keyed {
    workflow::steps(job)
        .expect("the job's steps read")
        .into_iter()
        .find(|step| step.find("name") == Some(name))
        .unwrap_or_else(|| panic!("the job has no step {name}"))
}

/// `step_names` returns the name of each step of `job`, in the job's order, and for a step
/// without one the action it uses, without the `@` and the pin behind it.
///
/// # Panics
///
/// `step_names` panics where a step holds neither a name nor an action.
fn step_names(job: &str) -> Vec<String> {
    workflow::steps(job)
        .expect("the job's steps read")
        .iter()
        .map(|step| {
            let action = || step.find("uses").map(|uses| before(uses, "@"));
            step.find("name")
                .or_else(action)
                .expect("a step without a name uses an action")
                .to_owned()
        })
        .collect()
}

/// `named_step` returns the `working-directory` of the step of `job` named `name`, the empty
/// string for a step without one, and the lines of the step's `run` value.
///
/// # Panics
///
/// `named_step` panics with the name where `job` holds no such step.
fn named_step(job: &str, name: &str) -> (String, String) {
    let step = keyed_step(job, name);
    let run = step.find("run").expect("the step has a run value");
    let script = match run.strip_prefix("|\n") {
        Some(block) => block
            .lines()
            .map(|line| format!("{}\n", line.strip_prefix("          ").unwrap_or(line)))
            .collect(),
        None => format!("{run}\n"),
    };
    (
        step.find("working-directory").unwrap_or("").to_owned(),
        script,
    )
}

/// `revision_bound` returns `timeout-minutes` from `job`'s revision step.
///
/// # Panics
///
/// `revision_bound` panics when `job` has no revision step or the step has no `timeout-minutes`.
pub(crate) fn revision_bound(job: &str) -> i128 {
    let steps = workflow::steps(job).expect("the job's steps read");
    let step = steps
        .iter()
        .find(|step| step.find("name") == Some(REVISION_STEP))
        .unwrap_or_else(|| panic!("the job has no step {REVISION_STEP}"));
    number(
        step.find("timeout-minutes")
            .expect("the revision step has a timeout-minutes key"),
    )
}

/// For commands other than `toolchain install`, the stand-in resolves `rustup` on the test process's
/// `PATH`, which [`device_lane`] substitutes for `@REAL_PATH@`.
#[cfg(target_os = "linux")]
const RECORDING_RUSTUP: &str = r#"#!/bin/sh
if [ "$1 $2" = "toolchain install" ]; then
  printf '%s\n' "$*" >> "$INSTALLS"
  exit 0
fi
PATH=@REAL_PATH@
export PATH
exec rustup "$@"
"#;

/// Cargo resolves this alias from the fixture revision's `.cargo/config.toml` when it starts in
/// the revision's top or below it.
#[cfg(target_os = "linux")]
const REVISION_ALIAS: &str = "revision-configuration";

/// `tracked` lists the paths [`revision_step`] wrote relative to `revision`, and `files` holds
/// the step's `env`, `output`, `installs` and `cargo`.
#[cfg(target_os = "linux")]
struct Stepped {
    revision: std::path::PathBuf,
    gate: std::path::PathBuf,
    tracked: Vec<std::path::PathBuf>,
    files: std::path::PathBuf,
    run: crate::pre_push_checks::push::Run,
}

#[cfg(target_os = "linux")]
fn device_lane() -> crate::rust_lane::Lane {
    let lane = crate::rust_lane::Lane::new();
    let path = crate::rust_lane::own_path();
    let path = path
        .to_str()
        .expect("the test process's PATH reads as UTF-8");
    let path = crate::restart::shell_word(std::path::Path::new(path));
    crate::restart::executable(
        &lane.bin().join("rustup"),
        &RECORDING_RUSTUP.replace("@REAL_PATH@", &path),
    );
    lane
}

#[cfg(target_os = "linux")]
fn revision_step(
    lane: &crate::rust_lane::Lane,
    name: &str,
    set: &[(&str, &std::ffi::OsStr)],
) -> Stepped {
    use crate::pre_push_checks::push::{directory, top};
    use crate::restart::shell_word;

    let jobs = workflow_jobs(&read(HARDWARE_WORKFLOW));
    let job = jobs.get(name);
    let (revision, gate) =
        checkout_paths(job).unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
    let (at, script) = named_step(job, REVISION_STEP);
    let workspace = lane.path(&format!("{name}-workspace"));
    let files = lane.path(&format!("{name}-files"));
    directory(&files, 0o700);
    let (revision, gate) = (workspace.join(revision), workspace.join(gate));
    for held in [&revision, &gate] {
        directory(&held.join(".github/workflows"), 0o700);
        directory(&held.join("scripts"), 0o700);
    }
    let named = gate.file_name().expect("the gate's checkout has a name");
    let kept = std::path::Path::new(named).join("kept");
    let tracked = [
        (
            WORKFLOW.into(),
            "env:\n  STABLE: \"1.0.0\"\n\njobs:\n  workspace:\n".to_owned(),
        ),
        ("scripts/rust-lane.sh".into(), "  fis) run ;;\n".to_owned()),
        (
            ".cargo/config.toml".into(),
            format!("[alias]\n{REVISION_ALIAS} = \"version\"\n"),
        ),
        (kept, String::new()),
    ];
    for (file, text) in &tracked {
        let file: &std::path::PathBuf = file;
        let path = revision.join(file);
        directory(path.parent().expect("a file has a directory"), 0o700);
        fs::write(&path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
    fs::copy(top().join(WORKFLOW), gate.join(WORKFLOW)).expect("the gate's workflow");
    let launcher = format!(
        "top=$(CDPATH='' cd -P -- \"${{0%/*}}/..\" && pwd -P) || exit 1\ncode=0\n(cd \"$top\" && \"$REAL_CARGO\" {REVISION_ALIAS} > /dev/null 2>&1) || code=$?\nprintf '%s\\n' \"$code\" > \"$GATE_CARGO\"\nexec bash {} \"$@\"\n",
        shell_word(&top().join("scripts/tool.sh"))
    );
    fs::write(gate.join("scripts/tool.sh"), launcher).expect("the gate's launcher");
    fs::write(files.join("step.sh"), script).expect("the step's script");
    let mut shell = lane.command("bash");
    shell
        .args(["--noprofile", "--norc", "-eo", "pipefail"])
        .arg(files.join("step.sh"))
        .current_dir(workspace.join(at))
        .envs(crate::rust_lane::tool::homes())
        .env("PATH", absolute_search_path(lane))
        .env("GITHUB_WORKSPACE", &workspace)
        .env("GITHUB_ENV", files.join("env"))
        .env("GITHUB_OUTPUT", files.join("output"))
        .env("NATIVE_SPDK", "")
        .env("INSTALLS", files.join("installs"))
        .env("REAL_CARGO", own_cargo())
        .env("GATE_CARGO", files.join("cargo"))
        .envs(set.iter().copied());
    let run = lane.run(shell);
    Stepped {
        tracked: tracked.into_iter().map(|(file, _)| file).collect(),
        revision,
        gate,
        files,
        run,
    }
}

#[cfg(target_os = "linux")]
fn own_cargo() -> std::ffi::OsString {
    std::env::var_os("CARGO").expect("Cargo names itself to the cases")
}

#[cfg(target_os = "linux")]
fn absolute_search_path(lane: &crate::rust_lane::Lane) -> std::ffi::OsString {
    let entries = std::env::split_paths(&crate::rust_lane::led_by(&lane.bin()))
        .filter(|entry| entry.is_absolute())
        .collect::<Vec<_>>();
    std::env::join_paths(entries).expect("a search path")
}

/// The revision step of each device job, run as the workflow's shell runs it in a revision that
/// holds neither the launcher nor the tool: the revision's own pins and its split reach the job,
/// the install names the pin of the default branch's checkout, and that checkout is gone.
#[cfg(target_os = "linux")]
#[test]
fn each_revision_step_reads_a_revision_that_holds_no_launcher() {
    let lane = device_lane();
    let pin = matched("(?m)^  STABLE: \"([^\"]+)\"", &read(WORKFLOW))[1].to_owned();
    for name in ["hardware", "fis"] {
        let stepped = revision_step(&lane, name, &[]);
        let run = &stepped.run;
        assert_eq!(run.code, Some(0), "{name}: {}\n{}", run.stdout, run.stderr);
        let read =
            |file: &str| fs::read_to_string(stepped.files.join(file)).expect("the step's file");
        assert_eq!(read("output"), "split=true\n", "{name}");
        assert_eq!(read("env"), "STABLE=1.0.0\n", "{name}");
        assert!(!stepped.gate.exists(), "{name}: the gate's checkout stays");
        assert_eq!(
            read("installs"),
            format!("toolchain install {pin} --profile minimal\n"),
            "{name}"
        );
    }
}

#[test]
fn each_device_job_checks_the_revision_and_the_default_branch_out_side_by_side() {
    let jobs = workflow_jobs(&read(HARDWARE_WORKFLOW));
    let keys = |with: &workflow::Keyed| -> Vec<String> {
        sorted(with.names())
            .into_iter()
            .map(str::to_owned)
            .collect()
    };
    let gate_job = checkouts(jobs.get("gate"));
    assert_eq!(
        gate_job.iter().map(keys).collect::<Vec<_>>(),
        [["persist-credentials"]],
        "the gate job checks out the default branch alone, into the workspace's top"
    );
    for name in ["hardware", "fis"] {
        let placed = checkouts(jobs.get(name));
        let [revision, gate] = placed.as_slice() else {
            panic!("{name}: the job has {} checkout steps", placed.len());
        };
        assert_eq!(
            keys(revision),
            ["path", "persist-credentials", "ref"],
            "{name}: the first checkout is the revision's"
        );
        assert_eq!(
            revision.find("ref"),
            Some("${{ github.event.workflow_run.head_sha }}"),
            "{name}"
        );
        assert_eq!(
            keys(gate),
            ["path", "persist-credentials"],
            "{name}: the second checkout takes the default branch of this repository"
        );
        assert_eq!(
            checkout_paths(jobs.get(name)).map(|_| ()),
            Ok(()),
            "{name}: the two checkouts stand side by side under the workspace's top"
        );
    }
}

#[test]
fn the_checkout_reader_refuses_paths_that_nest_or_coincide_and_a_step_outside_the_revision() {
    let job = |revision: &str, gate: &str, at: &str| {
        format!(
            "    steps:\n      - uses: actions/checkout@0\n        with:\n          ref: head\n          path: {revision}\n      - uses: actions/checkout@0\n        with:\n          path: {gate}\n      - name: {REVISION_STEP}\n        working-directory: {at}\n        run: true\n"
        )
    };
    assert_eq!(
        checkout_paths(&job("revision", "gate", "revision")),
        Ok(("revision".to_owned(), "gate".to_owned()))
    );
    let top = "is no directory of the workspace's top";
    for (revision, gate, at, refusal) in [
        ("revision/inner", "gate", "revision/inner", top),
        ("revision", "revision/gate", "revision", top),
        ("..", "gate", "..", top),
        (".", "gate", ".", top),
        ("/revision", "gate", "/revision", top),
        ("revision/", "gate", "revision/", top),
        ("gate", "gate", "gate", "both checkouts share the directory"),
        ("revision", "gate", "gate", "the revision step runs in"),
        (
            "revision",
            "gate",
            "revision/inner",
            "the revision step runs in",
        ),
    ] {
        let refused = checkout_paths(&job(revision, gate, at)).expect_err("the paths are refused");
        assert!(
            refused.contains(refusal),
            "{revision} {gate} {at}: {refused}"
        );
    }
    let single =
        "    steps:\n      - uses: actions/checkout@0\n        with:\n          path: revision\n";
    assert_eq!(
        checkout_paths(single),
        Err("the job has 1 checkout steps".to_owned())
    );
}

#[cfg(target_os = "linux")]
#[test]
fn each_revision_step_refuses_a_relative_home_or_search_path_entry_ahead_of_the_launcher() {
    use std::ffi::{OsStr, OsString};

    let absolute = absolute_search_path(&device_lane());
    let joined = |tail: &str| {
        let mut path = absolute.clone();
        path.push(tail);
        path
    };
    let arms: [(&str, OsString); 5] = [
        ("CARGO_HOME", OsString::from("cargo-home")),
        ("RUSTUP_HOME", OsString::from("rustup-home")),
        ("PATH", joined(":bin")),
        ("PATH", joined(":")),
        ("PATH", joined("::/usr/bin")),
    ];
    for name in ["hardware", "fis"] {
        for (variable, value) in &arms {
            let lane = device_lane();
            let set: [(&str, &OsStr); 1] = [(variable, value)];
            let stepped = revision_step(&lane, name, &set);
            let run = &stepped.run;
            assert_eq!(
                run.code,
                Some(1),
                "{name} {variable}={value:?}: {}",
                run.stderr
            );
            assert!(
                run.stderr.starts_with(variable),
                "{name} {variable}={value:?}: {}",
                run.stderr
            );
            for started in ["installs", "cargo", "env", "output"] {
                assert!(
                    !stepped.files.join(started).exists(),
                    "{name} {variable}={value:?}: the step wrote {started}"
                );
            }
            assert!(
                stepped.gate.is_dir(),
                "{name} {variable}={value:?}: the gate's checkout is gone"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_gate_s_build_reads_no_cargo_configuration_of_the_revision() {
    let lane = device_lane();
    for name in ["hardware", "fis"] {
        let stepped = revision_step(&lane, name, &[]);
        let run = &stepped.run;
        assert_eq!(run.code, Some(0), "{name}: {}\n{}", run.stdout, run.stderr);
        let mut aliased = lane.command(own_cargo());
        aliased.arg(REVISION_ALIAS).current_dir(&stepped.revision);
        let aliased = lane.run(aliased);
        assert_eq!(
            aliased.code,
            Some(0),
            "{name}: Cargo in the revision's top runs its alias: {}",
            aliased.stderr
        );
        assert_eq!(
            fs::read_to_string(stepped.files.join("cargo")).expect("the gate's Cargo exit"),
            "101\n",
            "{name}: Cargo in the gate checkout's top knows no alias of the revision"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn each_revision_step_keeps_every_file_of_the_revision() {
    let lane = device_lane();
    for name in ["hardware", "fis"] {
        let stepped = revision_step(&lane, name, &[]);
        let run = &stepped.run;
        assert_eq!(run.code, Some(0), "{name}: {}\n{}", run.stdout, run.stderr);
        assert!(!stepped.gate.exists(), "{name}: the gate's checkout stays");
        for file in &stepped.tracked {
            assert!(
                stepped.revision.join(file).is_file(),
                "{name}: the step removed the revision's {}",
                file.display()
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn each_device_job_empties_its_workspace_ahead_of_its_checkouts() {
    use crate::pre_push_checks::push::directory;

    let lane = crate::rust_lane::Lane::new();
    let jobs = workflow_jobs(&read(HARDWARE_WORKFLOW));
    for name in ["hardware", "fis"] {
        let job = jobs.get(name);
        let steps = workflow::steps(job).expect("the job's steps read");
        assert_eq!(steps[0].find("name"), Some(EMPTY_WORKSPACE), "{name}");
        let (at, script) = named_step(job, EMPTY_WORKSPACE);
        assert_eq!(at, "", "{name}: the step runs in the workspace's top");
        let workspace = lane.path(&format!("{name}-workspace"));
        let outside = lane.path(&format!("{name}-outside"));
        let sealed = workspace.join("revision/sealed");
        for held in [
            workspace.join(".cargo"),
            workspace.join("revision/target"),
            sealed.clone(),
            outside.clone(),
        ] {
            directory(&held, 0o700);
        }
        for file in [
            workspace.join(".cargo/config.toml"),
            workspace.join("revision/target/built"),
            sealed.join("built"),
            outside.join("kept"),
        ] {
            fs::write(&file, "").unwrap_or_else(|error| panic!("{}: {error}", file.display()));
        }
        let unwritable = <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o500);
        fs::set_permissions(&sealed, unwritable).expect("a directory its owner cannot write");
        std::os::unix::fs::symlink(&outside, workspace.join("link")).expect("a link");
        let step = lane.path(&format!("{name}-empty.sh"));
        fs::write(&step, &script).expect("the step's script");
        let mut shell = lane.command("bash");
        shell
            .args(["--noprofile", "--norc", "-eo", "pipefail"])
            .arg(&step)
            .current_dir(&workspace);
        let run = lane.run(shell);
        assert_eq!(run.code, Some(0), "{name}: {}\n{}", run.stdout, run.stderr);
        let left: Vec<_> = fs::read_dir(&workspace)
            .expect("the workspace lists")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert!(left.is_empty(), "{name}: the workspace holds {left:?}");
        assert!(
            outside.join("kept").is_file(),
            "{name}: the step removed a file outside the workspace"
        );
        let mounted = lane.path(&format!("{name}-mounted"));
        let held = mounted.join("held");
        directory(&held, 0o700);
        fs::write(mounted.join("kept"), "").expect("a file beside the mount point");
        let probe = lane.run(lane.under_mounts(&held, &["-c".as_ref(), "true".as_ref()]));
        if probe.code != Some(0) {
            eprintln!(
                "skipped: {name}: no mount in a user namespace: {}",
                probe.stderr
            );
            continue;
        }
        for (list, lines, printed, reads) in crate::rust_lane::MOUNT_LISTS {
            fs::write(&step, format!("{lines}{script}")).expect("the step's script");
            let options = ["--noprofile", "--norc", "-eo", "pipefail"].map(AsRef::as_ref);
            let mut shell = lane.under_mounts(&held, &options);
            shell.arg(&step).current_dir(&mounted);
            let run = lane.run(shell);
            let refused = if reads {
                "a mount point stands below the workspace"
            } else {
                "/proc/self/mountinfo did not read"
            };
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.lines().last()),
                (Some(1), printed, Some(refused)),
                "{name}: {list}: {run:?}"
            );
            assert!(
                mounted.join("kept").is_file(),
                "{name}: {list}: the step removed a file beside a mount point"
            );
        }
    }
}

/// The hardware workflow runs from the default branch, so a step of its job imports the `env` block of
/// `agent-checks.yml` from the checkout into the job environment before the toolchains install: the
/// step starts the tool `hardware-gate`, whose recorded rows hold the block's reading.
#[test]
fn the_hardware_workflow_reads_its_pins_from_the_checked_out_revision() {
    let text = read(HARDWARE_WORKFLOW);
    assert!(
        !search("(?m)^env:", before(&text, "\njobs:\n")),
        "no pin lives in two workflows"
    );
    let jobs = workflow_jobs(&text);
    let job = jobs.get("hardware");
    let steps = find_all("(?m)^      - (?:name|uses): (.+)$", job);
    assert_eq!(
        first(&steps, 5),
        [
            EMPTY_WORKSPACE,
            "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
            "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
            REVISION_STEP,
            "Pinned toolchains",
        ]
    );
    assert_in(GATE_CHECKOUT, job);
    assert_in(&revision_lines("hardware"), job);
    assert_not_in("bash scripts/tool.sh hardware-gate", job);
    assert_eq!(
        job.matches("if: steps.revision.outputs.split == 'true'")
            .count(),
        2,
        "toolchains and the lane wait on the split"
    );
    assert_in(
        "if: always() && steps.revision.outputs.split == 'true'",
        job,
    );
    let legs: BTreeMap<String, String> = compiled(&format!(
        "(?m)^          - arch: ({WORD}+)\n            spdk: (.*)$"
    ))
    .captures_iter(job)
    .map(|found| (found[1].to_owned(), found[2].to_owned()))
    .collect();
    assert_eq!(
        legs,
        BTreeMap::from([
            ("x64".to_owned(), "\"\"".to_owned()),
            ("arm64".to_owned(), "/usr/local/lib/pkgconfig".to_owned()),
        ])
    );
    let machines = platform_machines(&read("scripts/hardware-profiles.json"));
    assert_eq!(machines, legs.keys().map(String::as_str).collect());
    assert_in("          NATIVE_SPDK: ${{ matrix.spdk }}\n", job);
    // The step hands the leg's install to the tool, which writes it behind the revision's pins
    // and only where the leg names one.
    let revision = job
        .find("\n          bash ../gate/scripts/tool.sh hardware-gate revision hardware\n")
        .expect("the job starts the tool");
    let handed = job
        .find("          NATIVE_SPDK: ${{ matrix.spdk }}\n")
        .expect("the step names the leg's install");
    assert!(
        handed < revision,
        "the tool's step carries the leg's install"
    );
    #[cfg(target_os = "linux")]
    native_install_replaces_the_pinned_path();
    assert!(
        job.contains("    strategy:\n      fail-fast: false\n"),
        "one leg's failure leaves the other leg's cases running"
    );
    assert_in(
        "evidence-hardware-${{ matrix.arch }}-${{ github.run_id",
        job,
    );
    let guide = read("docs/agents/ci.md");
    assert_in("`[self-hosted, linux, arm64, kestrike-hardware]`", &guide);
    assert_in("native install under `/usr/local`", &guide);
}

fn platform_machines(profiles: &str) -> BTreeSet<&'static str> {
    let Value::Object(profiles) = json::parse(profiles).expect("the hardware profiles are JSON")
    else {
        panic!("the hardware profiles are an object");
    };
    let Some(Value::Object(platforms)) = profiles.get("platforms") else {
        panic!("the hardware profiles' platforms are an object");
    };
    platforms
        .iter()
        .map(|(name, row)| {
            let machine = match row {
                Value::Object(row) => row.get("machine"),
                _ => None,
            };
            match machine {
                Some(Value::String(machine)) if *machine == "x86_64" => "x64",
                Some(Value::String(machine)) if *machine == "aarch64" => "arm64",
                other => panic!("the platform {name} names the machine {other:?}"),
            }
        })
        .collect()
}

#[test]
fn every_rust_job_installs_toolchains_before_its_lane() {
    let jobs = rust_jobs(&read(WORKFLOW)).union(rust_jobs(&read(HARDWARE_WORKFLOW)));
    assert_eq!(sorted(jobs.names()), sorted(RUST_LANES.iter().copied()));
    for (lane, body) in jobs.iter() {
        assert_eq!(
            lane_calls(body).take(2).collect::<Vec<_>>(),
            ["toolchains", lane],
            "lane {lane}"
        );
        assert_not_in("needs.preflight.outputs.target-dir", body);
    }
}

#[test]
fn the_quint_join_judges_the_evidence_of_every_shard_that_ran() {
    const MODELS: &str = "Quint models under the pinned JDK, Node.js, Apalache and Quint";
    const JUDGE: &str = "Judge all Quint shards";
    let jobs = workflow_jobs(&read(WORKFLOW));
    let (shard, join) = (jobs.get(runner("quint")), jobs.get("quint"));
    // The matrix runs the shards whose runs the Quint judge asks under `shards/` and no other
    // leg, and one shard's failure leaves the other's cases running.
    let keys = workflow::job_keys(shard).expect("the shard job's keys read");
    let strategy = members(keys.get("strategy"), 6);
    assert_eq!(strategy.get("fail-fast"), "false");
    let indices = format!("{SHARDS:?}");
    assert_eq!(
        members(strategy.get("matrix"), 2)
            .iter()
            .collect::<Vec<_>>(),
        [("shard", indices.as_str())]
    );
    // The shard job's first step makes one directory and hands it on as the lane's `EVIDENCE`
    // and as its own output `path`. The models' step runs the matrix's shard into `EVIDENCE`,
    // and the upload stands behind it and takes the output's directory, so each raw run holds
    // the cases of the shard its name gives. The first step holds its id, the shard's index
    // and its command, the models' step the index and its command, and neither a key more, so
    // each runs its command under no condition and in the runner's own shell.
    assert_eq!(
        step_names(shard),
        [
            "Prepare shard evidence",
            "actions/checkout",
            "Pinned toolchains",
            MODELS,
            "Raw shard evidence"
        ]
    );
    assert_eq!(
        prepared(
            shard,
            "Prepare shard evidence",
            &["env", "id", "name", "run"]
        ),
        format!(
            "umask 077\nevidence=$(mktemp -d \"$RUNNER_TEMP/quint-shard-$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT-$QUINT_SHARD.XXXXXXXX\")\n{HANDED_ON}"
        )
    );
    let models = keyed_step(shard, MODELS);
    assert_eq!(sorted(models.names()), ["env", "name", "run"]);
    for step in ["Prepare shard evidence", MODELS] {
        assert_eq!(
            members(keyed_step(shard, step).get("env"), 10)
                .iter()
                .collect::<Vec<_>>(),
            [("QUINT_SHARD", "${{ matrix.shard }}")],
            "{step}"
        );
    }
    assert!(
        models
            .get("run")
            .ends_with(" bash scripts/rust-lane.sh quint \"$QUINT_SHARD\""),
        "{models:?}"
    );
    // The shard job's upload names each raw run for its shard's index, the run and the attempt
    // and takes the shard's one evidence directory, so the join's download matches both runs
    // and gives each the directory name the Quint judge asks under `shards/`.
    assert_in(
        "      - name: Raw shard evidence\n        if: always() && steps.prepare.outputs.path != ''\n        \
         uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9\n        \
         with:\n          name: >-\n            \
         quint-shard-${{ matrix.shard }}-${{ github.run_id\n            \
         }}-${{ github.run_attempt }}\n          \
         path: ${{ steps.prepare.outputs.path }}\n",
        shard,
    );
    assert_in(
        "    if: >-\n      always() && needs.quint-shard.result != 'skipped' &&\n      \
         (github.event_name == 'schedule' ||\n      github.event_name == 'workflow_dispatch')\n    \
         needs: quint-shard\n",
        join,
    );
    assert_eq!(
        lane_calls(join).collect::<Vec<_>>(),
        ["summary"],
        "the join runs no case"
    );
    // The join's first step makes one directory with `shards` in it and hands it on the same
    // way, so the download and the two uploads, which read the output, and the judge, which
    // reads `EVIDENCE`, stand in one directory. The first step holds its id and its command
    // and the judge its command alone, so no condition, shell or environment of a step stands
    // between either command and that directory. The download stands ahead of the judge,
    // which reads the directories it fills, and the upload behind the judge and the credit
    // step, which write the files it lists.
    assert_eq!(
        step_names(join),
        [
            "Prepare Quint receipt",
            "actions/checkout",
            "This attempt's Quint shards",
            "Pinned toolchain",
            JUDGE,
            "Summary",
            "Obligation receipt and credit",
            "Evidence",
            "Raw shards of a refused judgment"
        ]
    );
    assert_eq!(
        prepared(join, "Prepare Quint receipt", &["id", "name", "run"]),
        format!(
            "umask 077\nevidence=$(mktemp -d \"$RUNNER_TEMP/quint-receipt-$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT.XXXXXXXX\")\nmkdir \"$evidence/shards\"\n{HANDED_ON}"
        )
    );
    assert_in(
        "rustup toolchain install \"$STABLE\" --profile minimal",
        keyed_step(join, "Pinned toolchain").get("run"),
    );
    assert_eq!(sorted(keyed_step(join, JUDGE).names()), ["name", "run"]);
    assert_eq!(
        named_step(join, JUDGE).1,
        "bash scripts/tool.sh judge-quint judge --evidence \"$EVIDENCE\"\n"
    );
    assert_eq!(find_all(r"timeout-minutes: (\d+)", join).len(), 1, "{join}");
    let refused = "      - name: Raw shards of a refused judgment\n        if: failure() && steps.prepare.outputs.path != ''\n";
    assert_in(refused, join);
    let (_, behind) = join.split_once(refused).expect("the join holds the step");
    let step = behind
        .split_once("\n      - ")
        .map_or(behind, |(step, _)| step);
    assert!(search(
        &format!(
            r"name: >-\n{SPACE}+quint-refused-\$\{{\{{ github\.run_id{SPACE}+\}}\}}-\$\{{\{{ github\.run_attempt \}}\}}\n"
        ),
        step
    ));
    assert_in("path: ${{ steps.prepare.outputs.path }}/shards\n", step);
    assert_in("retention-days: 90\n", step);
    // The join's download takes the shard runs of this run and attempt alone and merges none, so
    // the pinned action gives each of the two a directory of its name under `shards/`, the
    // names the Quint judge asks there.
    let download = keyed_step(join, "This attempt's Quint shards");
    assert_eq!(sorted(download.names()), ["name", "uses", "with"]);
    assert_eq!(download.get("uses"), DOWNLOAD);
    assert_eq!(
        members(download.get("with"), 10).iter().collect::<Vec<_>>(),
        [
            (
                "pattern",
                "quint-shard-*-${{ github.run_id }}-${{ github.run_attempt }}"
            ),
            ("path", "${{ steps.prepare.outputs.path }}/shards"),
            ("merge-multiple", "false"),
            ("digest-mismatch", "error")
        ]
    );
    // Where the gate judges the lane a second time, it reads the join's artifact, so the
    // upload lists the join's five saved files and the directory of both raw shard runs, in
    // the `with` mapping the action reads.
    let upload = keyed_step(join, "Evidence");
    let with = members(upload.get("with"), 10);
    let carried = [
        "report.json",
        "receipt.json",
        "credit.json",
        "pins.txt",
        "quint-shards.json",
        "shards",
    ]
    .map(|name| format!("${{{{ steps.prepare.outputs.path }}}}/{name}"));
    assert_eq!(path_list(&with), carried, "{with:?}");
    // A blank line ends no literal block, and the upload action reads an entry behind one, so
    // the committed mapping with a blank line and an exclusion behind the line of its shards
    // entry reads as the six paths, the blank and the exclusion.
    let excluded = "!${{ steps.prepare.outputs.path }}/shards/**";
    let mut planted = String::new();
    for line in upload.get("with").lines() {
        planted.push_str(line);
        planted.push('\n');
        if line.trim() == carried[5] {
            let blanks = &line[..line.len() - line.trim_start().len()];
            planted.push_str(&format!("\n{blanks}{excluded}\n"));
        }
    }
    let mut read = carried.to_vec();
    read.extend([String::new(), excluded.to_owned()]);
    assert_eq!(path_list(&members(&planted, 10)), read, "{planted}");
    // The mapping holds the list beside three inputs and no other. The gate's download matches
    // the join's artifact by its whole name, and the aggregate reads the lane from the
    // directory of that name.
    assert_eq!(
        sorted(with.names()),
        ["if-no-files-found", "name", "path", "retention-days"]
    );
    assert_eq!(
        with.get("name"),
        "evidence-quint-${{ github.run_id }}-${{ github.run_attempt }}"
    );
    assert_eq!(
        with.get("retention-days"),
        "${{ job.status == 'success' && 14 || 90 }}"
    );
    assert_eq!(with.get("if-no-files-found"), "error");
    // The step holds its guard, the action and that mapping, and no key beside them. It runs
    // wherever the first step made the directory, so a join whose judge refused uploads what
    // it holds. The action at this commit roots the listed paths at the directory they share
    // and uploads files alone, so the artifact holds the five files beside `shards/`.
    assert_eq!(sorted(upload.names()), ["if", "name", "uses", "with"]);
    assert_eq!(
        upload.get("if"),
        "always() && steps.prepare.outputs.path != ''"
    );
    assert_eq!(
        upload.get("uses"),
        "actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9"
    );
}

/// The lines by which a job's first step hands its directory `$evidence` on: as `EVIDENCE` to
/// the commands of the job's later steps, and as the step's output `path` to the expressions
/// of the job's upload and download steps.
const HANDED_ON: &str = "printf 'EVIDENCE=%s\\n' \"$evidence\" >> \"$GITHUB_ENV\"\nprintf 'path=%s\\n' \"$evidence\" >> \"$GITHUB_OUTPUT\"\n";

/// `prepared` returns the lines of the `run` value of the step of `job` named `name`, the step
/// that makes the job's evidence directory.
///
/// # Panics
///
/// `prepared` panics where the step's keys, in the order of their names, are not `keys`, and
/// where its `id` is not `prepare`, the id under which the job's expressions read the step's
/// output.
fn prepared(job: &str, name: &str, keys: &[&str]) -> String {
    let step = keyed_step(job, name);
    assert_eq!(sorted(step.names()), keys, "{name}");
    assert_eq!(step.get("id"), "prepare", "{name}");
    named_step(job, name).1
}

/// `path_list` is the entries of the literal block under `path` in `with`, the members of an
/// upload step's `with` mapping, each without the blanks around it, as the upload action reads
/// a listed line. A line without a character ends no literal block, so it is an entry of its
/// own, the empty one, and the entries behind it are read.
///
/// # Panics
///
/// `path_list` panics where `with` holds no literal block under `path`, and with a line that
/// holds a character and stands less deep than the block's first line, which is no line of
/// the block.
fn path_list(with: &workflow::Keyed) -> Vec<&str> {
    let block = with
        .get("path")
        .strip_prefix("|\n")
        .expect("the path is a literal block");
    let depth = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let first = block.lines().find(|line| !line.is_empty()).map_or(0, depth);
    block
        .lines()
        .map(|line| {
            assert!(
                line.is_empty() || depth(line) >= first,
                "{line:?} stands less deep than the block's first line"
            );
            line.trim()
        })
        .collect()
}

#[test]
fn only_the_tlc_run_step_receives_the_repository_token() {
    let workflow = read(WORKFLOW);
    assert_eq!(workflow.matches("github.token").count(), 1);
    assert_not_in("secrets.", &workflow);
    assert_in(
        "      - name: TLC profile under the pinned JDK and TLA+ tools\n        env:\n          \
         GH_TOKEN: ${{ github.token }}\n        run: >-\n",
        workflow_jobs(&workflow).get("tlc"),
    );
}

/// Each lane's job has two `--kill-after` budgets plus one per `scripts/rust-lane.sh` call of a step of its
/// [`ADDED_STEPS`], one per step that installs the pinned stable with `rustup` and one per step that starts
/// `bash scripts/tool.sh` under `exec timeout`. The job's `timeout-minutes` is at least
/// [`MARGIN_MINUTES`] above the sum of those budgets and of its steps' `timeout-minutes`.
#[test]
fn every_lane_keeps_its_prerequisite_and_run_deadlines() {
    let jobs = both_workflow_jobs();
    let budget = compiled(r"--kill-after=\d+s (\d+)m");
    let timeout = compiled(r"(?m)^    timeout-minutes: (\d+)$");
    let bound = compiled(r"(?m)^        timeout-minutes: (\d+)$");
    for lane in LANES {
        let body = jobs.get(runner(lane));
        let budgets: Vec<i128> = groups(&budget, body).into_iter().map(number).collect();
        let installs = body
            .matches("rustup toolchain install \"$STABLE\" --profile minimal\n")
            .count();
        let added: usize = ADDED_STEPS
            .iter()
            .filter(|(job, _)| *job == lane)
            .flat_map(|(_, steps)| steps.iter())
            .map(|(step, _)| {
                body.matches(&format!("scripts/rust-lane.sh {step}\n"))
                    .count()
            })
            .sum();
        let tools = find_all(r"--kill-after=\d+s (\d+)m\n +bash scripts/tool\.sh ", body).len();
        assert_eq!(
            budgets.len(),
            2 + added + installs + tools,
            "lane {lane}: {body}"
        );
        let timeouts = groups(&timeout, body);
        assert_eq!(timeouts.len(), 1, "lane {lane}: {body}");
        let bounds = groups(&bound, body);
        assert_eq!(
            find_all(r"timeout-minutes: (\d+)", body).len(),
            1 + bounds.len(),
            "lane {lane}: a timeout-minutes key stands at another depth than the job's or a step's"
        );
        let margin = number(timeouts[0])
            - budgets.iter().sum::<i128>()
            - bounds.into_iter().map(number).sum::<i128>();
        assert!(
            margin >= MARGIN_MINUTES,
            "lane {lane}: {margin} minutes of margin"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_tlc_startup_failure_clears_the_previous_run() {
    for fail_lock in [false, true] {
        tlc_startup_failure(fail_lock, &[]);
    }
    tlc_startup_failure(true, &["+B"]);
}

#[cfg(target_os = "linux")]
#[test]
fn a_refused_tlc_start_keeps_the_previous_evidence() {
    use std::{fs, os::unix::fs::symlink, time::Duration};

    use crate::{
        judge_tlc::fixture::top, restart::executable, rust_lane::Lane, verify_tlc::capture,
    };

    for (kind, expected) in [
        ("profile", "usage:"),
        ("extra", "usage:"),
        ("pin", "tlc needs the pinned toolchain"),
        ("link", "not a plain directory"),
        ("directory", "not a regular file"),
        ("record", "an old evidence record is not a regular file"),
        ("mount", "is a mount point"),
    ] {
        let lane = Lane::new();
        let root = lane.path("evidence");
        fs::create_dir_all(root.join("tlc")).unwrap();
        fs::write(root.join("tlc/results.json"), b"previous").unwrap();
        fs::write(root.join("report.json"), b"previous").unwrap();
        let top = top();
        let words: &[&str] = match kind {
            "profile" => &["tlc"],
            "extra" => &["tlc", "pr", "extra"],
            _ => &["tlc", "pr"],
        };
        let mut command = lane.lane(&top, &top.join("scripts/rust-lane.sh"), words);
        if kind == "link" {
            let link = lane.path("link");
            symlink(&root, &link).unwrap();
            command.env("EVIDENCE", link.join("./"));
        } else if kind == "directory" {
            fs::create_dir(root.join("receipt.json")).unwrap();
            fs::write(root.join("receipt.json/kept"), b"previous").unwrap();
        } else if kind == "record" {
            fs::create_dir(root.join("commit.txt")).unwrap();
            fs::write(root.join("commit.txt/kept"), b"previous").unwrap();
        } else if kind == "pin" {
            command.env_remove("STABLE");
        } else if kind == "mount" {
            executable(
                &lane.bin().join("mountpoint"),
                "#!/bin/sh\n[ \"$1\" = -q ] && [ \"$2\" = -- ] && [ -d \"$3\" ]",
            );
        }
        let run = capture(command, Duration::from_secs(10));
        assert_ne!(run.code, Some(0), "{kind}: {run}");
        assert!(run.err().contains(expected), "{kind}: {run}");
        for name in ["tlc/results.json", "report.json"] {
            assert_eq!(
                fs::read(root.join(name)).unwrap(),
                b"previous",
                "{kind}: {name}"
            );
        }
        if kind == "directory" {
            assert_eq!(
                fs::read(root.join("receipt.json/kept")).unwrap(),
                b"previous"
            );
        }
        if kind == "record" {
            assert_eq!(run.code, Some(2), "{kind}: {run}");
            assert_eq!(fs::read(root.join("commit.txt/kept")).unwrap(), b"previous");
        }
        assert!(!root.join("failure.txt").exists(), "{kind}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_tlc_start_keeps_the_entries_of_a_mount_at_its_old_output_where_mountpoint_fails() {
    use std::{fs, time::Duration};

    use crate::{
        judge_tlc::fixture::top, restart::executable, rust_lane::Lane, verify_tlc::capture,
    };

    let lane = Lane::new();
    let held = lane.path("evidence/tlc");
    fs::create_dir_all(&held).unwrap();
    executable(&lane.bin().join("mountpoint"), "#!/bin/sh\nexit 1\n");
    let script = "mount -t tmpfs tmpfs \"$HELD\" || exit 0\n\
                  : > \"$HELD/kept\" || exit 97\n\
                  code=0\n\
                  bash scripts/rust-lane.sh tlc pr > /dev/null || code=$?\n\
                  [ -e \"$HELD/kept\" ] && echo \"kept $code\" || echo \"lost $code\"\n";
    let mut command = lane.command("unshare");
    command
        .args(["--user", "--map-root-user", "--mount", "bash", "-c", script])
        .current_dir(top())
        .env("HELD", &held);
    let run = capture(command, Duration::from_secs(30));
    if run.out().is_empty() {
        assert!(
            std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
            "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {run}"
        );
        eprintln!("not run: no tmpfs mounts in a user and mount namespace here: {run}");
        return;
    }
    assert_eq!(run.out(), "kept 2\n", "{run}");
    let line = format!(
        "tlc: the old TLC output holds an entry the lane could not remove: {}\n",
        held.display()
    );
    assert!(run.err().ends_with(&line), "{run}");
}

#[cfg(target_os = "linux")]
const EARLIER_TLC_RUN: [&str; 15] = [
    "tlc/results.json",
    "results.json",
    "tlc.argv",
    "tlc.exit",
    "tlc.txt",
    "identity.json",
    "pins.txt",
    "report.json",
    "receipt.json",
    "credit.json",
    "exit.txt",
    "failure.txt",
    "tlctools.txt",
    "identity.txt",
    "commit.txt",
];

#[cfg(target_os = "linux")]
const ENDS_AT_IDENTITY: &str = "#!/bin/sh\ncase \"$1 ${2:-} ${3:-}\" in\n  'scripts/tool.sh judge-tlc installed') exit 0 ;;\n  'scripts/tool.sh judge-tlc identity') printf 'identity reached\\n'; exit 19 ;;\nesac\nexec /bin/bash \"$@\"\n";

#[cfg(target_os = "linux")]
fn earlier_tlc_run(lane: &crate::rust_lane::Lane) -> (std::path::PathBuf, std::path::PathBuf) {
    use crate::judge_tlc::fixture::{member, parsed, top};

    let declared = parsed(&fs::read(top().join("verification/tlc/expected.json")).unwrap());
    let [java, jar] = ["java", "jar"].map(|item| {
        kestrike_tools::python::str_of(member(member(&declared, item), "sha256")).to_string()
    });
    let home = lane.path("home");
    let cache = home
        .join(".cache/kestrike-tlc")
        .join(format!("{}-{}", &java[..16], &jar[..16]));
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("tla2tools.jar"), b"unused jar").unwrap();
    let evidence = lane.path("evidence");
    fs::create_dir_all(evidence.join("tlc")).unwrap();
    for name in EARLIER_TLC_RUN {
        fs::write(evidence.join(name), b"previous run\n").unwrap();
    }
    (home, evidence)
}

#[cfg(target_os = "linux")]
fn tlc_startup_failure(fail_lock: bool, options: &[&str]) {
    use crate::judge_tlc::fixture::top;
    use crate::restart::executable;
    use crate::rust_lane::{LIMIT, Lane};
    use crate::verify_tlc::capture;

    let lane = Lane::new();
    let top = top();
    let (home, evidence) = earlier_tlc_run(&lane);
    let old = EARLIER_TLC_RUN;
    let expected = if fail_lock {
        executable(&lane.bin().join("sha256sum"), "#!/bin/sh\nexit 19\n");
        "sha256sum cannot read Cargo.lock"
    } else {
        executable(&lane.bin().join("bash"), ENDS_AT_IDENTITY);
        "identity reached"
    };
    let mut command = lane.command("bash");
    command
        .args(options)
        .arg(top.join("scripts/rust-lane.sh"))
        .args(["tlc", "pr"])
        .current_dir(&top)
        .env("HOME", home);
    // The lane cases' own limit must not pass: the lane fails at its start-up, and the limit
    // stops a lane that hangs where it should fail.
    let run = capture(command, LIMIT);
    assert_ne!(run.code, Some(0), "{options:?}: {run}");
    assert!(run.out().contains(expected), "{options:?}: {run}");
    for name in old {
        let path = evidence.join(name);
        let rewritten = matches!(name, "tlctools.txt" | "identity.txt" | "commit.txt");
        if name == "failure.txt" || (!fail_lock && rewritten) {
            if path.exists() {
                assert_ne!(
                    fs::read(path).unwrap(),
                    b"previous run\n",
                    "{options:?}: {name}"
                );
            }
        } else {
            assert!(!path.exists(), "{options:?}: {name} from the previous run");
        }
    }
}

/// Under `nocasematch`, Bash matches the patterns of `case` and `[[` without regard to case.
/// Lane selection stays case-sensitive under an inherited `nocasematch`: `TLC` and
/// `KANI-COMPARE` must end at the usage line on standard error with exit status 2, and each
/// record of the earlier run must keep its bytes.
#[cfg(target_os = "linux")]
#[test]
fn a_lane_name_or_a_tlc_profile_in_capitals_ends_at_a_usage_line_under_an_inherited_nocasematch() {
    use std::time::Duration;

    use crate::judge_tlc::fixture::top;
    use crate::restart::executable;
    use crate::rust_lane::Lane;
    use crate::verify_tlc::capture;

    const LANES: &str = "usage: rust-lane.sh toolchains|";
    for (words, usage) in [
        (["TLC", "pr"], LANES),
        (["KANI-COMPARE", "a_harness"], LANES),
        (["tlc", "PR"], "usage: rust-lane.sh tlc pr|scheduled\n"),
    ] {
        let lane = Lane::new();
        let top = top();
        let (home, evidence) = earlier_tlc_run(&lane);
        executable(&lane.bin().join("bash"), ENDS_AT_IDENTITY);
        let mut command = lane.command("bash");
        command
            .arg(top.join("scripts/rust-lane.sh"))
            .args(words)
            .current_dir(&top)
            .env("HOME", home)
            .env("BASHOPTS", "nocasematch")
            .env_remove("GITHUB_STEP_SUMMARY");
        let run = capture(command, Duration::from_secs(60));
        assert_eq!(run.code, Some(2), "{words:?}: {run}");
        assert!(run.err().contains(usage), "{words:?}: {run}");
        for name in EARLIER_TLC_RUN {
            assert_eq!(
                fs::read(evidence.join(name)).ok().as_deref(),
                Some(&b"previous run\n"[..]),
                "{words:?}: {name}"
            );
        }
        assert!(
            !evidence.join("summary.md").exists(),
            "{words:?}: the script wrote a summary"
        );
    }
}

#[test]
fn the_gate_aggregates_this_attempts_lane_evidence() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let gate = jobs.get("rust-gate");
    let steps: Vec<&str> = gate.split("\n      - ").collect();
    let names: Vec<&str> = steps[1..]
        .iter()
        .map(|step| step.split_once('\n').map_or(*step, |(name, _)| name))
        .collect();
    assert_eq!(
        names,
        [
            "name: Fork pull requests run no lanes",
            "uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
            "name: Pinned toolchain",
            "name: Every selected Rust lane succeeded",
            "name: This attempt's lane evidence",
            "name: Every selected lane credited its declared domain",
            "name: The Verus trust inventory matches its sources",
        ]
    );
    let guard = "always() && (github.event_name != 'pull_request' ||\n          \
                 github.event.pull_request.head.repo.full_name == github.repository)";
    assert!(
        [steps[2], steps[3]]
            .iter()
            .chain(&steps[5..])
            .all(|step| step.contains(guard)),
        "{steps:?}"
    );
    assert_in("    timeout-minutes: 25\n    steps:", gate);
    let [install, reconcile] = [steps[3], steps[7]];
    for step in [install, reconcile] {
        assert_in(
            &format!("\n        if: >-\n          {guard}\n        run:"),
            step,
        );
    }
    assert_in(
        "run: >-\n          exec timeout --kill-after=30s 5m\n          \
         rustup toolchain install \"$STABLE\" --profile minimal",
        install,
    );
    assert!(
        reconcile
            .trim_end()
            .ends_with("\n        run: bash scripts/tool.sh judge-verus reconcile"),
        "{reconcile}"
    );
    // The download merges no artifact, so the pinned action gives each of several matched
    // artifacts a directory of its name under `lanes`, where the aggregate reads the lanes.
    let download = keyed_step(gate, "This attempt's lane evidence");
    assert_eq!(download.get("uses"), DOWNLOAD);
    assert_eq!(
        members(download.get("with"), 10).iter().collect::<Vec<_>>(),
        [
            (
                "pattern",
                "evidence-*-${{ github.run_id }}-${{ github.run_attempt }}"
            ),
            ("path", "lanes"),
            ("digest-mismatch", "error")
        ]
    );
    // The step holds its guard and its command and no other key, so the runner's own shell
    // runs the command and the step ends as the command does. The command is the aggregate
    // alone, over the directory the download fills and for the revision, the run and the
    // attempt of this workflow run.
    let aggregate = "Every selected lane credited its declared domain";
    assert_eq!(
        sorted(keyed_step(gate, aggregate).names()),
        ["if", "name", "run"]
    );
    assert_eq!(
        named_step(gate, aggregate).1,
        "bash scripts/tool.sh verify-receipts aggregate --lanes lanes \
         --event \"$GITHUB_EVENT_NAME\" --revision \"$GITHUB_SHA\" \
         --run \"$GITHUB_RUN_ID\" --run-attempt \"$GITHUB_RUN_ATTEMPT\"\n"
    );
}

/// Release 8.0.0 of the download action, by its commit, which each download step pins: the oldest
/// release whose step fails where the SHA-256 of a downloaded archive differs from the digest
/// that the artifact store gives for its artifact. The release ahead of it warns there and
/// passes the step, and it reads no input that asks for more.
const DOWNLOAD: &str = "actions/download-artifact@70fc10c6e5e1ce46ad2ea6f2b72d43f7d47b13c3";

/// Each step of the two workflows that downloads an artifact feeds a judge that credits or the
/// gate, so each uses the release [`DOWNLOAD`] and sets that release's input `digest-mismatch`
/// to `error`: behind its last download the action then fails the step where an archive's
/// digest differed, and the step rests on no default of the action. The action compares an
/// archive only where the store gives a digest for its artifact, so the setting fails no step
/// over an artifact that the store lists without one.
#[test]
fn each_download_step_fails_where_an_archive_differs_from_the_digest_the_store_gives() {
    let mut places = Vec::new();
    for path in [WORKFLOW, HARDWARE_WORKFLOW] {
        for (job, body) in workflow_jobs(&read(path)).iter() {
            for step in workflow::steps(body).expect("the job's steps read") {
                let uses = step.find("uses").unwrap_or("");
                if !uses.starts_with("actions/download-artifact@") {
                    continue;
                }
                let name = step.find("name").unwrap_or(uses).to_owned();
                assert_eq!(uses, DOWNLOAD, "{job}: {name}");
                assert_eq!(
                    members(step.find("with").unwrap_or(""), 10).find("digest-mismatch"),
                    Some("error"),
                    "{job}: {name}"
                );
                places.push((job.to_owned(), name));
            }
        }
    }
    // The two downloads are the Quint join's, of its shards, and the gate's, of the lanes'
    // evidence. A run that found no download would hold nothing, and a further download enters
    // this list with the setting.
    let places: Vec<(&str, &str)> = places
        .iter()
        .map(|(job, name)| (job.as_str(), name.as_str()))
        .collect();
    assert_eq!(
        places,
        [
            ("quint", "This attempt's Quint shards"),
            ("rust-gate", "This attempt's lane evidence")
        ]
    );
}

fn after<'a>(text: &'a str, separator: &str) -> &'a str {
    text.split_once(separator).map_or("", |(_, rest)| rest)
}

fn before<'a>(text: &'a str, separator: &str) -> &'a str {
    text.split_once(separator).map_or(text, |(ahead, _)| ahead)
}

fn both_workflow_jobs() -> workflow::Keyed {
    workflow_jobs(&read(WORKFLOW)).union(workflow_jobs(&read(HARDWARE_WORKFLOW)))
}

#[test]
fn jobs_use_the_runner_pool_without_a_shared_job_lock() {
    let text = read(WORKFLOW);
    let concurrency = compiled("(?m)^    concurrency:");
    for (name, body) in workflow_jobs(&text).iter() {
        assert!(!concurrency.is_match(body), "job {name}");
    }
    let workflow = before(&text, "\njobs:\n");
    assert_not_in("kestrike-singlehost", workflow);
    assert_in(
        "${{ github.workflow }}-${{ github.event_name }}-${{",
        workflow,
    );
    assert_in(
        "github.event.pull_request.number || github.ref }}",
        workflow,
    );
    assert_in(
        "cancel-in-progress: ${{ github.event_name == 'pull_request' }}",
        workflow,
    );
    let hardware = read(HARDWARE_WORKFLOW);
    assert_not_in("concurrency:", before(&hardware, "\njobs:\n"));
    let hardware_jobs = workflow_jobs(&hardware);
    assert!(!concurrency.is_match(hardware_jobs.get("gate")));
    assert_in(
        "    if: needs.gate.outputs.admitted == 'true'\n",
        hardware_jobs.get("hardware"),
    );
    assert!(
        hardware_jobs.get("hardware").contains(
            "    concurrency:\n      group: ${{ github.workflow }}-${{ matrix.arch }}-${{ \
             github.event.workflow_run.head_branch }}\n      cancel-in-progress: false\n"
        ),
        "an admitted hardware run holds back only the next one of its architecture on its branch"
    );
}

fn assert_runner_roles(jobs: &workflow::Keyed) {
    let short = [
        "preflight",
        "workspace",
        "campaigns",
        "search",
        "fuzz-smoke",
    ];
    let runs_on = compiled(r"(?m)^    runs-on: \[self-hosted, linux, x64, (.+)\]$");
    for (name, body) in jobs.iter() {
        if let Some(selector) = pinned_runner(name) {
            assert_in(&format!("    runs-on: {selector}\n"), body);
            continue;
        }
        if HOSTED.contains(&name) {
            assert_in("    runs-on: ubuntu-24.04\n", body);
            assert_not_in("self-hosted", body);
            continue;
        }
        let found = captured(&runs_on, body);
        let selector =
            Selector::read(&found[1]).unwrap_or_else(|reason| panic!("job {name}: {reason}"));
        for event in EVENTS
            .into_iter()
            .chain((name == "gate").then_some("workflow_run"))
        {
            let expected = if matches!(event, "pull_request" | "push") && short.contains(&name) {
                "kestrike-vm-build"
            } else {
                "kestrike-ci-heavy"
            };
            assert_eq!(selector.label(event), expected, "job {name}, event {event}");
        }
    }
}

#[test]
fn runner_labels_route_short_build_and_heavy_jobs_for_each_event() {
    assert_runner_roles(&both_workflow_jobs());
    let review = read(".github/workflows/claude-code-review.yml");
    assert_in("runs-on: ubuntu-24.04\n", &review);
    assert!(!search("kestrike-(?:ci|vm)", &review));
}

#[test]
fn software_jobs_use_only_dedicated_build_runner_roles() {
    use workflow::{CHECKER_LANES, RUNNERS};

    let text = read(WORKFLOW);
    let software = workflow_jobs(&text);
    let hardware = workflow_jobs(&read(HARDWARE_WORKFLOW));
    let hardware_jobs = BTreeSet::from(["gate", "hardware", "fis"]);
    let expected = LANES
        .into_iter()
        .chain(HOSTED)
        .chain(RUNNERS.map(|(_, job)| job))
        .chain(["fis-controller"])
        .filter(|job| !hardware_jobs.contains(job))
        .collect::<BTreeSet<_>>();
    assert_eq!(software.names().collect::<BTreeSet<_>>(), expected);
    assert_eq!(hardware.names().collect::<BTreeSet<_>>(), hardware_jobs);
    let jobs = software.union(hardware);
    assert_runner_roles(&jobs);
    let controller_dependency = compiled(r"needs:.*fis-controller");
    for (name, body) in jobs.iter() {
        assert!(
            !controller_dependency.is_match(body),
            "{name} waits on the controller suite"
        );
    }
    for name in ["comment-policy", "lane-script", "rust-format", "preflight"]
        .into_iter()
        .chain(CHECKER_LANES)
    {
        assert_in(
            "github.event.pull_request.head.repo.full_name == github.repository",
            jobs.get(name),
        );
    }
    let controller = jobs.get("fis-controller");
    assert_in(
        "github.event_name == 'schedule' ||\n      github.event_name == 'workflow_dispatch'",
        controller,
    );
    assert_in("needs: workspace", controller);
    assert_not_in("--ignored fis_controller::", jobs.get("lane-script"));
    assert_in("if: always()", jobs.get("rust-gate"));
    assert_in(
        "bash scripts/tool.sh verify-receipts gate",
        jobs.get("rust-gate"),
    );
    assert_in("CARGO_BUILD_JOBS: \"4\"", &text);
    assert_in("RUST_TEST_THREADS: \"4\"", &text);
    controller_process_cases(controller);
}

const FIS_PROCESS_COMMAND: &str =
    "test --locked -p kestrike-tools --test tools -- --ignored fis_controller::";

fn controller_process_cases(controller: &str) {
    use crate::pre_push_checks::push::top;
    use std::fs;

    let sources = top().join("crates/kestrike-tools/tests/fis_controller");
    assert!(sources.join("mod.rs").is_file());
    let count: usize = fs::read_dir(&sources)
        .expect("the FIS controller tests directory lists")
        .map(|entry| entry.expect("the directory entry lists").path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.as_encoded_bytes().ends_with(b".rs"))
        })
        .map(|path| {
            fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
                .matches("#[ignore = \"a process case of the FIS controller")
                .count()
        })
        .sum();
    assert!(count > 0, "the FIS filter names ignored process cases");

    let (ahead, tail) = controller
        .split_once("\n      - name: FIS controller process cases\n")
        .expect("the FIS controller job has a process-cases step");
    let (before_toolchains, _) = ahead
        .split_once("bash scripts/rust-lane.sh toolchains")
        .expect("the toolchains step precedes the FIS process cases");
    assert_not_in(FIS_PROCESS_COMMAND, before_toolchains);
    let step = before(tail, "\n      - ");
    let block = step
        .strip_prefix("        run: |\n")
        .or_else(|| {
            step.split_once("\n        run: |\n")
                .map(|(_, block)| block)
        })
        .expect("the process-cases step has a literal run block");
    let first = block
        .lines()
        .find(|line| !line.trim_matches(' ').is_empty())
        .expect("the literal block has commands");
    let indentation = first.len() - first.trim_start_matches(' ').len();
    assert!(
        indentation > 8,
        "run block contents indent deeper than the run key"
    );
    let prefix = &first[..indentation];
    let script = block
        .lines()
        .map_while(|line| {
            line.strip_prefix(prefix)
                .or_else(|| line.trim_matches(' ').is_empty().then_some(""))
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_in(FIS_PROCESS_COMMAND, &script);
    #[cfg(target_os = "linux")]
    run_controller_cases(&script);
}

#[cfg(target_os = "linux")]
fn run_controller_cases(script: &str) {
    use crate::restart::executable;
    use crate::rust_lane::{Lane, led_by};
    use std::{fs, os::unix::fs::DirBuilderExt, time::Duration};
    for (passed, status, want, keep_log) in [
        (0, 0, 1, false),
        (48, 0, 0, false),
        (48, 101, 101, false),
        (48, 0, 0, true),
    ] {
        let lane = Lane::new();
        let scratch = lane.path("step-work");
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&scratch)
            .expect("step scratch is fresh");
        executable(
            &scratch.join("cargo"),
            &format!(
                "#!/bin/sh\n[ \"$#\" -eq 10 ] && [ \"$*\" = '+0 {FIS_PROCESS_COMMAND}' ] || exit 98\necho 'test result: ok. {passed} passed; 0 failed; 0 ignored;'\nexit {status}\n"
            ),
        );
        let kept;
        let program = if keep_log {
            kept = script.replace("trap 'rm -f \"$log\"' EXIT\n", "");
            assert_ne!(kept, script, "the step installs its log removal trap");
            kept.as_str()
        } else {
            script
        };
        let mut shell = lane.command("bash");
        shell
            .args(["-e", "-c", program])
            .current_dir(&scratch)
            .env("PATH", led_by(&scratch))
            .env("STABLE", "0")
            .env("TMPDIR", &scratch);
        let result = lane.run_within(shell, Duration::from_secs(30));
        assert_eq!(
            result.code,
            Some(want),
            "passed={passed}, cargo status={status}: {result:?}"
        );
        let entries: Vec<_> = fs::read_dir(&scratch)
            .expect("step scratch lists")
            .map(|entry| entry.expect("step entry lists").file_name())
            .collect();
        if keep_log {
            assert_eq!(
                entries.len(),
                2,
                "without the exit trap, the log remains: {entries:?}"
            );
        } else {
            assert_eq!(entries, ["cargo"], "the step removes its temporary log");
        }
    }
}

#[test]
fn each_qualified_job_spells_its_own_lane_in_every_step() {
    let text = read(WORKFLOW);
    let aliases = compiled(&format!(r"(?m)^{SPACE}*(?:- )?(?:{NAME}+: )?[*&]{NAME}+$"));
    assert!(
        !aliases.is_match(&text),
        "workflow uses a YAML anchor or alias"
    );
    assert_not_in("github.job", &text);
    let jobs = workflow_jobs(&text);
    for job in ["campaigns", "search", "fuzz-smoke", "search-nightly"] {
        let body = jobs.get(job);
        assert_eq!(
            lane_calls(body).collect::<Vec<_>>(),
            ["toolchains", job, "summary"],
            "{job}"
        );
        assert_in(
            &format!("run: bash scripts/rust-lane.sh summary {job}\n"),
            body,
        );
        assert_in(
            &format!("bash scripts/tool.sh verify-receipts credit --job {job} --evidence evidence"),
            body,
        );
        assert_in(&format!("evidence-{job}-${{{{ github.run_id"), body);
    }
}

#[test]
fn the_barrier_scan_runs_on_every_event_with_its_evidence() {
    let text = read(WORKFLOW);
    let jobs = workflow_jobs(&text);
    let body = jobs.get("barriers");
    assert_eq!(
        lane_calls(body).collect::<Vec<_>>(),
        ["toolchains", "barriers"]
    );
    assert_in("needs: [comment-policy, lane-script, rust-format]", body);
    assert_not_in("github.event_name == 'schedule'", body);
    assert_in(
        "github.event.pull_request.head.repo.full_name == github.repository",
        body,
    );
    assert_in("- name: Evidence\n        if: always()", body);
    assert_in(
        "retention-days: ${{ job.status == 'success' && 14 || 90 }}",
        body,
    );
    assert_in("if-no-files-found: error", body);
}

#[test]
fn the_runner_label_reader_refuses_a_selector_of_another_shape() {
    let accepted =
        "(github.event_name == 'pull_request') && 'kestrike-vm-build' || 'kestrike-ci-heavy'";
    let wrapped = |expression: &str| format!("\"${{{{ {expression} }}}}\"");
    let pull_request = [
        "kestrike-vm-build",
        "kestrike-ci-heavy",
        "kestrike-ci-heavy",
        "kestrike-ci-heavy",
    ];
    for (expression, labels) in [
        (accepted.to_owned(), pull_request),
        (
            "(github.event_name=='pull_request')&&'kestrike-vm-build'||'kestrike-ci-heavy'".to_owned(),
            pull_request,
        ),
        (
            "(github.event_name\t==\u{c}'pull_request')\t&&\u{c}'kestrike-vm-build' || 'kestrike-ci-heavy'\t\u{c}"
                .to_owned(),
            pull_request,
        ),
        (format!("\u{c}{accepted}"), pull_request),
        (format!(" \u{c}{accepted}"), pull_request),
        (
            accepted.replacen("'pull_request'", "'Pull_Request'", 1),
            pull_request,
        ),
        (
            accepted.replacen(
                "'pull_request')",
                "'pull_request' || github.event_name == 'push')",
                1,
            ),
            [
                "kestrike-vm-build",
                "kestrike-vm-build",
                "kestrike-ci-heavy",
                "kestrike-ci-heavy",
            ],
        ),
    ] {
        let selector = Selector::read(&wrapped(&expression)).expect(&expression);
        assert_eq!(
            EVENTS.map(|event| selector.label(event)),
            labels,
            "{expression:?}"
        );
    }
    for (refused, reason) in [
        (
            wrapped(&accepted.replacen(
                "github.event_name == 'pull_request'",
                "contains(github.event_name, 'pull_request')",
                1,
            )),
            "the name contains is not github.event_name",
        ),
        (
            wrapped(&accepted.replacen("github.event_name", "github.ref", 1)),
            "the name github.ref is not github.event_name",
        ),
        (
            wrapped(&accepted.replacen("==", "!=", 1)),
            "no token that opens with '!'",
        ),
        (
            wrapped(&accepted.replacen("(", "", 1)),
            "no opening parenthesis",
        ),
        (
            wrapped(&accepted.replacen(" == 'pull_request'", "", 1)),
            "a comparison other than github.event_name == '<word>'",
        ),
        (
            wrapped(&accepted.replacen(")", " ||)", 1)),
            "a comparison other than github.event_name == '<word>'",
        ),
        (
            wrapped(&accepted.replacen(")", "", 1)),
            "a comparison followed by neither || nor )",
        ),
        (
            wrapped(&format!("{accepted} || 'kestrike-vm-build'")),
            "a tail other than && '<word>' || '<word>'",
        ),
        (
            wrapped(
                &accepted
                    .replacen("&&", "@", 1)
                    .replacen("||", "&&", 1)
                    .replacen('@', "||", 1),
            ),
            "a tail other than && '<word>' || '<word>'",
        ),
        (
            wrapped(&accepted.replacen("'pull_request'", "'pull request'", 1)),
            "no quoted word opens",
        ),
        (
            wrapped(&format!(" {accepted}")),
            "the expression opens with white space",
        ),
        (
            wrapped(&format!("\u{c} {accepted}")),
            "the expression opens with white space",
        ),
        (
            wrapped(&accepted.replacen("==", "=", 1)),
            "no token that opens with '='",
        ),
        (
            wrapped(&accepted.replacen("&&", "&", 1)),
            "no token that opens with '&'",
        ),
        (
            wrapped(&accepted.replacen("||", "|", 1)),
            "no token that opens with '|'",
        ),
        (
            wrapped(&accepted.replacen("'pull_request'", "''", 1)),
            "no quoted word opens",
        ),
        (
            wrapped("(github.event_name == 'pull_request'"),
            "a comparison followed by neither || nor )",
        ),
        (
            wrapped(&accepted.replacen(
                "'pull_request')",
                "'pull_request'||github.event_name == 'push')",
                1,
            )),
            "an operator joins the name behind it",
        ),
        (format!("\"${{{{ {accepted} }}}}"), "does not end with"),
    ] {
        let refusal = Selector::read(&refused).expect_err(&refused);
        assert!(refusal.contains(reason), "{refused}: {refusal}");
    }
}

#[test]
fn the_lane_script_job_s_timeout_holds_the_toolchain_step_and_ten_minutes_of_margin() {
    let jobs = both_workflow_jobs();
    let job = jobs.get("lane-script");
    assert_eq!(job.matches("exec timeout ").count(), 1, "{job}");
    let step = matched(
        r#"(?m)exec timeout --kill-after=(\d+)s (\d+)m\n +rustup toolchain install "\$STABLE" --profile minimal$"#,
        job,
    );
    let (kill_after, minutes) = (number(&step[1]), number(&step[2]));
    let timeout = number(&matched(r"timeout-minutes: (\d+)", job)[1]);
    assert!(
        60 * (timeout - minutes) - kill_after >= 600,
        "{timeout} - {minutes} - {kill_after} / 60 holds less than ten minutes"
    );
}

#[test]
fn early_format_uses_only_pinned_stable_and_remains_bounded() {
    let jobs = both_workflow_jobs();
    let job = jobs.get("rust-format");
    assert_in("timeout-minutes: 12", job);
    assert_in(
        "rustup toolchain install \"$STABLE\" --profile minimal --component rustfmt",
        job,
    );
    assert_in("git ls-files -z '*.rs' > \"$RUNNER_TEMP/rust-files\"", job);
    assert_in("test -s \"$RUNNER_TEMP/rust-files\"", job);
    assert_in(
        "xargs -0 -a \"$RUNNER_TEMP/rust-files\" \\\n            rustup run \"$STABLE\" rustfmt --check",
        job,
    );
    assert_not_in("cargo", job);
    assert_eq!(job.matches("exec timeout --kill-after=30s 5m").count(), 2);
    assert_not_in("$NIGHTLY", job);
    assert_not_in("rust-lane.sh toolchains", job);
    assert_in("persist-credentials: false", job);
}

/// The test compares the entire `on:` block, so an added event, activity type or branch filter fails the
/// case.
#[test]
fn build_workflow_starts_on_a_main_push_a_pull_request_the_daily_schedule_and_a_dispatch() {
    let text = read(WORKFLOW);
    assert_eq!(
        before(after(&text, "\non:\n"), "\npermissions:"),
        "  push:\n    branches: [main]\n  pull_request:\n  schedule:\n    - cron: \"17 6 * * *\"\n  \
         workflow_dispatch:\n"
    );
}

/// The test compares the entire `on:` block, so a second event or a branch filter fails the case.
#[test]
fn closed_signal_matches_pr_group_without_running_a_job_or_gate() {
    let text = read(".github/workflows/agent-checks-cancel-closed.yml");
    let (header, jobs) = text
        .split_once("\njobs:\n")
        .expect("the close workflow holds its jobs");
    assert_eq!(
        before(after(header, "\non:\n"), "\npermissions:"),
        "  pull_request:\n    types: [closed]\n"
    );
    for trigger in [
        "pull_request_target:",
        "push:",
        "schedule:",
        "workflow_dispatch:",
    ] {
        assert_not_in(trigger, header);
    }
    assert_in("permissions: {}", header);
    assert_in(
        "group: agent-checks-pull_request-${{ github.event.pull_request.number }}",
        header,
    );
    assert_in("cancel-in-progress: true", header);
    let workflow = read(WORKFLOW);
    assert!(search("^name: agent-checks\n", &workflow));
    assert_eq!(
        find_all(&format!("(?m)^  ({NAME}+):"), jobs),
        ["agent-checks-close-signal"]
    );
    assert_in("if: github.event.action != 'closed'", jobs);
    assert_in("runs-on: ubuntu-24.04\n", jobs);
    assert_in("timeout-minutes: 5", jobs);
    assert_in("      - run: \":\"", jobs);
    for forbidden in [
        "uses:",
        "secrets.",
        "self-hosted",
        "rust-gate:",
        "    concurrency:",
        "    permissions:",
    ] {
        assert_not_in(forbidden, &text);
    }
    assert_not_in("closed", before(&workflow, "\njobs:\n"));
}

const SYNTHETIC: &str = concat!(
    "name: synthetic\n",
    "on:\n",
    "  push:\n",
    "  pull_request:\n",
    "jobs:\n",
    "  # note\n",
    "  quint-shard:\n",
    "    steps:\n",
    "      - name: first\n",
    "        run: bash scripts/rust-lane.sh workspace first\n",
    "      - name: lane\n",
    "        run: bash scripts/rust-lane.sh miri\n",
    "  miri:\n",
    "    steps:\n",
    "      - name: dropped\n",
    "        run: bash scripts/rust-lane.sh summary miri\n",
    "  rc11:\n",
    "    steps:\n",
    "      - name: other words\n",
    "        run: bash scripts/rust-lane.sh toolchains && bash scripts/rust-lane.sh loom\n",
    "      - run: bash scripts/rust-lane.sh fuzz\n",
    "      - name: literal\n",
    "        run: |\n",
    "          bash scripts/rust-lane.sh loom\n",
    "  miri:\n",
    "    steps:\n",
    "      - name: folded\n",
    "        run: >-\n",
    "          exec timeout --kill-after=60s 5m\n",
    "\n",
    "           \tbash scripts/rust-lane.sh workspace\n",
    "        env:\n",
    "          A: b\n",
);

const STR_RULES: &str = concat!(
    "x\n",
    "jobs:\n",
    "  a:\n",
    "    one\u{c}  b:\n",
    "  c: d\n",
    "\t run: >-\n",
    "\t   bash scripts/rust-lane.sh miri\u{1f}\n",
    "\t done\n",
    "jobs:\n",
    "  e:\n",
    "    tail\n",
);

#[test]
fn the_jobs_follow_python_s_line_rules_and_the_runs_stand_on_step_items_of_a_synthetic_workflow() {
    let shard = concat!(
        "    steps:\n",
        "      - name: first\n",
        "        run: bash scripts/rust-lane.sh workspace first\n",
        "      - name: lane\n",
        "        run: bash scripts/rust-lane.sh miri",
    );
    let miri = concat!(
        "    steps:\n",
        "      - name: folded\n",
        "        run: >-\n",
        "          exec timeout --kill-after=60s 5m\n",
        "\n",
        "           \tbash scripts/rust-lane.sh workspace\n",
        "        env:\n",
        "          A: b",
    );
    let rc11 = concat!(
        "    steps:\n",
        "      - name: other words\n",
        "        run: bash scripts/rust-lane.sh toolchains && bash scripts/rust-lane.sh loom\n",
        "      - run: bash scripts/rust-lane.sh fuzz\n",
        "      - name: literal\n",
        "        run: |\n",
        "          bash scripts/rust-lane.sh loom",
    );
    assert!(workflow_jobs("name: x\n  push:\n").iter().next().is_none());
    assert_eq!(
        workflow_jobs(SYNTHETIC).iter().collect::<Vec<_>>(),
        [("quint-shard", shard), ("miri", miri), ("rc11", rc11)]
    );
    assert_eq!(
        lane_commands(SYNTHETIC).err().as_deref(),
        Some("a run value calls the lane loom behind its first call")
    );
    let value = |job: &str, step: &str, text: &str, refusal| workflow::RunValue {
        job: job.to_owned(),
        step: step.to_owned(),
        text: text.to_owned(),
        refusal,
    };
    assert_eq!(
        run_values(SYNTHETIC),
        [
            value(
                "quint-shard",
                "first",
                "bash scripts/rust-lane.sh workspace first",
                None
            ),
            value(
                "quint-shard",
                "lane",
                "bash scripts/rust-lane.sh miri",
                None
            ),
            value(
                "miri",
                "dropped",
                "bash scripts/rust-lane.sh summary miri",
                None
            ),
            value(
                "rc11",
                "other words",
                "bash scripts/rust-lane.sh toolchains && bash scripts/rust-lane.sh loom",
                None,
            ),
            value("rc11", "", "bash scripts/rust-lane.sh fuzz", None),
            value(
                "rc11",
                "literal",
                "bash scripts/rust-lane.sh loom",
                Some("the run block is no `>-` block"),
            ),
            value(
                "miri",
                "folded",
                "exec timeout --kill-after=60s 5m bash scripts/rust-lane.sh workspace",
                Some("a blank line stands inside the run block"),
            ),
        ]
    );
    let literal = "        run: |\n          bash scripts/rust-lane.sh loom\n";
    let broken = "\n\n           \tbash scripts/rust-lane.sh workspace\n";
    let chained = "rust-lane.sh toolchains && bash scripts/rust-lane.sh loom";
    let sound = SYNTHETIC
        .replacen(chained, "rust-lane.sh toolchains", 1)
        .replacen(literal, "        run: bash scripts/rust-lane.sh loom\n", 1)
        .replacen(
            broken,
            "\n          bash scripts/rust-lane.sh workspace\n",
            1,
        );
    assert_eq!(
        lane_commands(&sound).err().as_deref(),
        Some("two run values start the lane workspace")
    );
    let once = sound.replacen("rust-lane.sh workspace first", "rust-lane.sh tlc first", 1);
    let commands = lane_commands(&once).expect("each lane has one sound step");
    assert_eq!(
        commands.iter().collect::<Vec<_>>(),
        [
            ("tlc", "bash scripts/rust-lane.sh tlc first"),
            ("miri", "bash scripts/rust-lane.sh miri"),
            ("fuzz", "bash scripts/rust-lane.sh fuzz"),
            ("loom", "bash scripts/rust-lane.sh loom"),
            (
                "workspace",
                "exec timeout --kill-after=60s 5m bash scripts/rust-lane.sh workspace",
            ),
        ]
    );
    assert_eq!(
        rust_jobs(SYNTHETIC).iter().collect::<Vec<_>>(),
        [("miri", miri), ("quint", shard)]
    );
    assert_eq!(
        workflow_jobs(STR_RULES).iter().collect::<Vec<_>>(),
        [
            ("a", "    one"),
            (
                "b",
                "  c: d\n\t run: >-\n\t   bash scripts/rust-lane.sh miri\u{1f}\n\t done\njobs:",
            ),
            ("e", "    tail"),
        ]
    );
    assert_eq!(
        lane_commands(STR_RULES).err().as_deref(),
        Some("a step the run reader cannot place, a line of a form the reader cannot place: x")
    );
    let stripped = "jobs:\n  a:\n    steps:\n      - run: >-\n          bash scripts/rust-lane.sh miri\u{1f}\n";
    assert_eq!(
        lane_commands(stripped).err().as_deref(),
        Some("the workflow holds U+001F, a character the run reader refuses")
    );
    let mut left = workflow::Keyed::default();
    left.insert("a".to_owned(), "1".to_owned());
    left.insert("s".to_owned(), "2".to_owned());
    let mut right = workflow::Keyed::default();
    right.insert("s".to_owned(), "3".to_owned());
    right.insert("n".to_owned(), "4".to_owned());
    assert_eq!(
        left.union(right).iter().collect::<Vec<_>>(),
        [("a", "1"), ("s", "3"), ("n", "4")]
    );
}

/// The FIS step's `>-` block, its two lines, and the command the block folds to.
const OPEN: &str = "        run: >-";
const FIRST: &str = "          exec timeout --kill-after=900s 225m";
const SECOND: &str = "          bash scripts/rust-lane.sh fis";
const FOLDED: &str = "exec timeout --kill-after=900s 225m bash scripts/rust-lane.sh fis";

/// `fis` returns the command that [`lane_commands`] reads for the lane `fis` from a job of two
/// steps, whose first step holds a name line and then the lines of `run`.
fn fis(run: &[&str]) -> Result<Option<String>, String> {
    let head = "jobs:\n  fis:\n    steps:\n      - name: FIS qualification episodes\n";
    let job = format!("{head}{}\n      - name: Evidence\n", run.join("\n"));
    lane_commands(&job).map(|commands| commands.find("fis").map(str::to_owned))
}

#[test]
fn a_run_value_of_a_form_other_than_a_plain_value_or_an_even_folded_block_is_refused() {
    for sound in [
        &[OPEN, FIRST, SECOND][..],
        &[OPEN, FIRST, SECOND, "", "   "],
        &[&format!("        run: {FOLDED}")],
        &[&format!("        'run': {FOLDED}")],
        &[&format!("        run: {FOLDED}  \t")],
        &[&format!("        \"run\": {FOLDED}")],
    ] {
        assert_eq!(fis(sound), Ok(Some(FOLDED.to_owned())), "{sound:?}");
    }
    let deeper = format!("  {SECOND}");
    let quoted = format!("        run: \"{FOLDED}\"");
    let single = format!("        run: '{FOLDED}'");
    let tagged = format!("        run: !!str {FOLDED}");
    let commented = format!("        run: # {FOLDED}");
    let spaced = format!("        run:  \"{FOLDED}\"");
    let dashed = format!("        run: - {FOLDED}");
    let marked: Vec<String> = [",", "]", "}", "?", ":"]
        .iter()
        .map(|mark| format!("        run: {mark} {FOLDED}"))
        .collect();
    let trailed = "        run: >- ";
    for (refused, refusal) in [
        (
            &[OPEN, FIRST, "", SECOND][..],
            "a blank line stands inside the run block",
        ),
        (
            &[OPEN, FIRST, "   ", SECOND],
            "a blank line stands inside the run block",
        ),
        (
            &[OPEN, FIRST, &deeper],
            "a continuation line is indented other than the block's first line",
        ),
        (
            &[OPEN, FIRST, &SECOND[1..]],
            "a continuation line is indented other than the block's first line",
        ),
        (
            &[OPEN, FIRST, "          \tbash scripts/rust-lane.sh fis"],
            "a content line opens with whitespace behind the block's spaces",
        ),
        (
            &[OPEN, FIRST, "          \u{a0}bash scripts/rust-lane.sh fis"],
            "a content line opens with whitespace behind the block's spaces",
        ),
        (
            &["        run: exec timeout --kill-after=900s 225m", SECOND],
            "the run value continues on a deeper line",
        ),
        (
            &[
                "        run: exec timeout --kill-after=900s 225m",
                "",
                "         bash scripts/rust-lane.sh fis",
            ],
            "the run value continues on a deeper line",
        ),
        (
            &[&format!("        run: {FOLDED}"), "         true"],
            "the run value continues on a deeper line",
        ),
        (
            &["        run:", FIRST, SECOND],
            "the run value continues on a deeper line",
        ),
        (
            &["        run: |", FIRST, SECOND],
            "the run block is no `>-` block",
        ),
        (
            &["        run: >", FIRST, SECOND],
            "the run block is no `>-` block",
        ),
        (
            &[
                "        run: >",
                "          exec timeout --kill-after=900s 225m bash scripts/rust-lane.sh",
                "          fis",
            ],
            "the run block is no `>-` block",
        ),
        (&[&quoted], "the run value opens with a YAML indicator"),
        (&[&single], "the run value opens with a YAML indicator"),
        (&[&tagged], "the run value opens with a YAML indicator"),
        (&[&commented], "the run value opens with a YAML indicator"),
        (&[&spaced], "the run value opens with a YAML indicator"),
        (&[&dashed], "the run value opens with a YAML indicator"),
        (&[&marked[0]], "the run value opens with a YAML indicator"),
        (&[&marked[1]], "the run value opens with a YAML indicator"),
        (&[&marked[2]], "the run value opens with a YAML indicator"),
        (&[&marked[3]], "the run value opens with a YAML indicator"),
        (&[&marked[4]], "the run value opens with a YAML indicator"),
        (&[trailed, FIRST, SECOND], "the run block is no `>-` block"),
    ] {
        assert_eq!(
            fis(refused),
            Err(format!("the step of the lane fis: {refusal}")),
            "{refused:?}"
        );
    }
    let other = [
        OPEN,
        FIRST,
        "          bash scripts/rust-lane.sh toolchains",
    ];
    assert_eq!(fis(&other), Ok(None));
    assert_eq!(
        fis(&[OPEN, FIRST, SECOND, OPEN, FIRST, SECOND]),
        Err("two run values start the lane fis".to_owned())
    );
    let chained = [
        OPEN,
        FIRST,
        SECOND,
        "      - run: bash scripts/rust-lane.sh toolchains && bash scripts/rust-lane.sh fis",
    ];
    assert_eq!(
        fis(&chained),
        Err("a run value calls the lane fis behind its first call".to_owned())
    );
}

#[test]
fn a_run_key_nested_under_a_step_s_key_is_no_command_and_white_space_outside_ascii_is_refused() {
    let nested = [
        OPEN,
        FIRST,
        SECOND,
        "        env:",
        "          run: bash scripts/rust-lane.sh fis --planted",
    ];
    assert_eq!(fis(&nested), Ok(Some(FOLDED.to_owned())));
    let listed = [
        OPEN,
        FIRST,
        SECOND,
        "        with:",
        "          - run: bash scripts/rust-lane.sh fis --planted",
    ];
    assert_eq!(fis(&listed), Ok(Some(FOLDED.to_owned())));
    let fis_of = |text: &str| {
        lane_commands(&format!("jobs:\n  fis:\n{text}"))
            .expect("the steps are sound")
            .find("fis")
            .map(str::to_owned)
    };
    let command = Some("bash scripts/rust-lane.sh fis".to_owned());
    for (form, text) in [
        (
            "a key behind the dash",
            "    steps:\n      - run: bash scripts/rust-lane.sh fis\n",
        ),
        (
            "spaces behind the dash",
            "    steps:\n      -   run: bash scripts/rust-lane.sh fis\n",
        ),
        (
            "a bare dash",
            "    steps:\n      -\n        run: bash scripts/rust-lane.sh fis\n",
        ),
        (
            "items at the key's column",
            "    steps:\n    - run: bash scripts/rust-lane.sh fis\n",
        ),
        (
            "a comment line between two steps",
            "    steps:\n      - name: one\n  # note\n      - run: bash scripts/rust-lane.sh fis\n",
        ),
        (
            "a quoted steps key",
            "    \"steps\":\n      - run: bash scripts/rust-lane.sh fis\n",
        ),
    ] {
        assert_eq!(fis_of(text), command, "{form}");
    }
    let unkeyed = "a step the run reader cannot place, a line of a form the reader cannot place";
    for (text, line) in [
        (
            "    steps:\n      - name: one\n    - run: bash scripts/rust-lane.sh fis\n",
            "- run: bash scripts/rust-lane.sh fis",
        ),
        (
            "    steps:\n      - name: one\n    - name: two\n        run: bash scripts/rust-lane.sh fis\n",
            "- name: two",
        ),
    ] {
        assert_eq!(
            lane_commands(&format!("jobs:\n  fis:\n{text}")).err(),
            Some(format!("{unkeyed}: {line}")),
            "{text}"
        );
    }
    let noted = "    steps: # the lane\n      - run: bash scripts/rust-lane.sh fis\n";
    assert_eq!(fis_of(noted), command);
    let second = "two run values start the lane fis";
    let behind = "a run value calls the lane fis behind its first call";
    for (line, refusal) in [
        (
            "      - run : bash scripts/rust-lane.sh fis --planted",
            second.to_owned(),
        ),
        (
            "      - run:\tbash scripts/rust-lane.sh fis --planted",
            second.to_owned(),
        ),
        (
            "      - run: bash scripts/rust-lane.sh  fis --planted",
            second.to_owned(),
        ),
        (
            "      - run: bash scripts/rust-lane.sh\tfis --planted",
            second.to_owned(),
        ),
        (
            "      - run: bash scripts/rust-lane.sh toolchains && bash scripts/rust-lane.sh  fis",
            behind.to_owned(),
        ),
        (
            "      - {run: bash scripts/rust-lane.sh fis --planted}",
            "a step the run reader cannot place, a step of a flow or alias form: \
             {run: bash scripts/rust-lane.sh fis --planted}"
                .to_owned(),
        ),
        (
            "      - *first",
            "a step the run reader cannot place, a step of a flow or alias form: *first".to_owned(),
        ),
        (
            "      - [run, x]",
            "a step the run reader cannot place, a step of a flow or alias form: [run, x]"
                .to_owned(),
        ),
        (
            "      - &two {run: x}",
            "a step the run reader cannot place, a step of a flow or alias form: {run: x}"
                .to_owned(),
        ),
        (
            "      - &two run: bash scripts/rust-lane.sh fis",
            second.to_owned(),
        ),
        (
            "      - !!map run: bash scripts/rust-lane.sh fis",
            second.to_owned(),
        ),
        (
            "      - # note\n        run: bash scripts/rust-lane.sh fis",
            second.to_owned(),
        ),
        (
            "      -   # note\n        run: bash scripts/rust-lane.sh fis",
            second.to_owned(),
        ),
        (
            "      - &two\n        run: bash scripts/rust-lane.sh fis",
            second.to_owned(),
        ),
        (
            "      - !!map\n        run: bash scripts/rust-lane.sh fis",
            second.to_owned(),
        ),
        (
            "      - name: two\n        &key run: bash scripts/rust-lane.sh fis",
            second.to_owned(),
        ),
    ] {
        assert_eq!(fis(&[OPEN, FIRST, SECOND, line]), Err(refusal), "{line:?}");
    }
    let unread = "a step the run reader cannot place, a steps key with a value behind its colon";
    for (tail, below) in [
        ("&steps", "\n      - run: bash scripts/rust-lane.sh fis"),
        ("!!seq", "\n      - run: bash scripts/rust-lane.sh fis"),
        ("[{run: bash scripts/rust-lane.sh fis}]", ""),
    ] {
        assert_eq!(
            lane_commands(&format!("jobs:\n  fis:\n    steps: {tail}{below}\n")).err(),
            Some(format!("{unread}: {tail}")),
            "{tail}"
        );
    }
    let edge = "a line of the run value holds white space outside ASCII";
    for refused in [
        &[OPEN, FIRST, "          bash scripts/rust-lane.sh fis\u{a0}"][..],
        &[
            OPEN,
            FIRST,
            "          bash scripts/rust-lane.sh fis\u{a0} ",
        ],
        &[
            OPEN,
            FIRST,
            "          bash scripts/rust-lane.sh fis\u{a0}\t",
        ],
        &[
            OPEN,
            FIRST,
            "          bash scripts/rust-lane.sh fis\u{2028}",
        ],
        &[
            OPEN,
            "          exec timeout --kill-after=900s 225m\u{3000}",
            SECOND,
        ],
        &[&format!("        run: {FOLDED}\u{a0}")],
        &[&format!("        run: {FOLDED}\u{a0} ")],
        &[&format!("        run: {FOLDED}\u{85}")],
        &[&format!("        run: \u{a0}{FOLDED}")],
        &[&format!("        run:  \u{a0}{FOLDED}")],
        &[&format!("        run: {FOLDED}\u{a0}--planted")],
        &[
            OPEN,
            FIRST,
            "          bash scripts/rust-lane.sh fis\u{a0}--planted",
        ],
    ] {
        assert_eq!(
            fis(refused),
            Err(format!("the step of the lane fis: {edge}")),
            "{refused:?}"
        );
    }
}
