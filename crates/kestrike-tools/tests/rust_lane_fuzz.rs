//! The fuzz lane drives a stand-in Cargo and worker. A build record in a fresh lane shows
//! that Cargo reached the instrumented build, even if the worker subsequently fails.

#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;
use std::time::Duration;

use kestrike_tools::json::{self, Value};
use kestrike_tools::text::newlines;

use crate::fis_support::member;
use crate::pre_push_checks::push::{Run, top};
use crate::restart::executable;
use crate::rust_lane::{Lane, cancelled_workflow_pins};
use crate::rust_lane_hosts::{lane_copy, uname};
use crate::rust_lane_loom::{library_test_lto, library_test_units, record_lines};
use crate::rust_lane_text::function;

const LIMIT: Duration = Duration::from_secs(120);

/// The opening words of the step `doctests` in the lane function `fuzz`, with the step's
/// deadline of six minutes.
const DOCTESTS_STEP: &str = "  step doctests deadline 6m ";

/// A target's optional `.seeds` file supplies one name per line; its `.line` file
/// supplies the timed count. Seed enumeration defaults to the single name `one`.
const PLANNED: &str = r#"#!/usr/bin/env bash
set -eu
if [[ $1 == --seeds ]]; then
  names=(one)
  if [[ -f $STUB_FUZZ_PLAN/$2.seeds ]]; then mapfile -t names < "$STUB_FUZZ_PLAN/$2.seeds"; fi
  for name in "${names[@]}"; do printf %s "$name" > "$3/$name.input"; done
  exit 0
fi
target=$2
while [[ $1 != -- ]]; do shift; done
shift
if [[ $target == planted ]]; then
  printf '%s\n' 'fuzz: audited and tore down planted: planted: complete violation' '==1== ERROR: libFuzzer: deadly signal' >&2
  if [[ ${STUB_PLANTED_EXIT:-1} == term-to-parent ]]; then
    kill -TERM "$PPID"
    exec sleep 60
  fi
  if [[ ${STUB_PLANTED_EXIT:-1} == kill-to-parent ]]; then
    kill -KILL "$PPID"
    exec sleep 60
  fi
  if [[ ${STUB_PLANTED_EXIT:-1} == kill-to-self ]]; then
    kill -KILL "$$"
  fi
  exit "${STUB_PLANTED_EXIT:-1}"
fi
for arg do
  if [[ $arg == -max_total_time=* ]]; then
    : >> "$STUB_FUZZ_PLAN/timed"
    corpus=${!#}
    [[ -d $corpus ]] || exit 1
    entries=$(find -H "$corpus" -mindepth 1 -maxdepth 1 -printf x) || exit 1
    printf 'INFO: seed corpus: files: %s min: 1b max: 1b\nDone 500 runs in 20 second(s)\n' "${#entries}" >&2
    cat "$STUB_FUZZ_PLAN/$target.line" >&2
    exit 0
  fi
done
printf 'fuzz: %s executed=%s pass=%s unsuccessful=0 invalid=0 incomplete=0 unsupported=0 failure=0\n' "$target" "$#" "$#" >&2
"#;

#[derive(Default)]
struct Answers {
    build_exit: u8,
    worker_exit: u8,
    fuzz_exit: u8,
    frame_exit: u8,
    doctests_exit: u8,
    fetch_exit: u8,
    seeds_only: bool,
    /// The lane is `fuzz-smoke` in place of `fuzz`.
    smoke: bool,
    /// A supplied worker sets its own statuses; `worker_exit` and `fuzz_exit` configure the default.
    worker: Option<&'static str>,
    /// The lane runs a copy of its script whose step `doctests` starts no command. A lane takes one
    /// such campaign: the copy stands in a directory that the campaign makes.
    without_doctests: bool,
    /// The lane runs a copy of its script in which these words stand in the place of the opening
    /// words of its step `doctests`, [`DOCTESTS_STEP`]. A lane takes one such campaign.
    doctests_opening: Option<&'static str>,
    /// [`Lane::over_mount`] bind-mounts `outside` over `held`.
    held: Option<&'static str>,
}

/// A missing build record returns an empty string. Each campaign uses the caller's evidence
/// directory; Git and the lane each receive the full time limit.
fn campaign(lane: &Lane, answers: Answers, env: &[(&str, &OsStr)]) -> (Run, String) {
    let mut git = lane.command("git");
    git.current_dir(top())
        .args(["-C", "crates/kestrike/fuzz", "ls-files", "corpus/frame"]);
    let listed = lane.run_within(git, LIMIT);
    assert_eq!(listed.code, Some(0), "{listed:?}");
    let seeds = record_lines(listed.stdout).len();
    let runs = if answers.seeds_only { seeds + 1 } else { 1000 };
    let run = lane.path("run");
    fs::write(
        &run,
        format!(
            "INFO: seed corpus: files: {seeds} min: 1b max: 1b\nDone {runs} runs in 61 second(s)\n"
        ),
    )
    .unwrap();
    let worker = lane.bin().join("sim_worker");
    let default = format!(
        "#!/usr/bin/env bash\ncase \"$1\" in\n  --seeds) touch \"$3/upload.input\"; exit {} ;;\n  --fuzz) exit {} ;;\nesac\nexit 0\n",
        answers.worker_exit, answers.fuzz_exit
    );
    executable(&worker, answers.worker.unwrap_or(&default));
    let path = json::line(&Value::String(worker.to_str().unwrap().into())).replace('\'', "'\\''");
    let cargo = format!(
        r#"#!/usr/bin/env bash
case " $* " in
  *" fuzz --version "*) echo "cargo-fuzz $CARGO_FUZZ"; exit 0 ;;
  *" --test sim_worker "*)
    if [ -n "${{CARGO_ENCODED_RUSTFLAGS+set}}" ]; then echo "encoded=[$CARGO_ENCODED_RUSTFLAGS] RUSTFLAGS=[$RUSTFLAGS]"; else echo "encoded unset RUSTFLAGS=[$RUSTFLAGS]"; fi > "$STUB_BUILD_ENV"
    echo "units=[${{CARGO_PROFILE_RELEASE_CODEGEN_UNITS-unset}}] lto=[${{CARGO_PROFILE_RELEASE_LTO-unset}}]" >> "$STUB_BUILD_ENV"
    printf '%s\n' "$@" > "$STUB_BUILD_ENV.args"
    echo '{{"reason": "compiler-artifact", "target": {{"name": "sim_worker"}}, "executable": {path}}}'; exit {} ;;
  *" fuzz run "*" frame "*)
    if [ -n "${{STUB_FRAME_ARGS:-}}" ]; then
      printf '%s\n' "$@" > "$STUB_FRAME_ARGS"
      printf 'encoded=[%s] RUSTFLAGS=[%s]\n' "${{CARGO_ENCODED_RUSTFLAGS-unset}}" "${{RUSTFLAGS-unset}}" > "$STUB_FRAME_ARGS.env"
    fi
    cat "$STUB_RUN"; exit {} ;;
  *" fetch "*) printf '%s\n' "$*" > "$STUB_BUILD_ENV.fetch"; exit {} ;;
  *" --doc "*)
    if [ -n "${{STUB_DOCTESTS:-}}" ]; then
      printf '%s\n' "$@" > "$STUB_DOCTESTS"
      printf '%s\n' "${{CARGO_TARGET_DIR-}}" > "$STUB_DOCTESTS.target"
    fi
    if [ -n "${{STUB_DOCTESTS_SECONDS:-}}" ]; then
      sleep "$STUB_DOCTESTS_SECONDS"
      : > "$STUB_DOCTESTS.done"
    fi
    exit {} ;;
  *) cat "$STUB_RUN"; exit 0 ;;
esac
"#,
        answers.build_exit, answers.frame_exit, answers.fetch_exit, answers.doctests_exit
    );
    executable(&lane.bin().join("cargo"), &cargo);
    executable(
        &lane.bin().join("nm"),
        "#!/usr/bin/env bash\nprintf '0000 T __asan_init\\n0000 T LLVMFuzzerRunDriver\\n'\n",
    );
    let record = lane.path("campaign-build-env.txt");
    let word = if answers.smoke { "fuzz-smoke" } else { "fuzz" };
    // The copy stands in the lane's directory and reads the checkout from the working directory, as
    // the script does; `:` in the place of the step's opening words takes the step's command as its
    // arguments and runs nothing.
    let replaced = match answers.doctests_opening {
        Some(opening) => Some((DOCTESTS_STEP, opening)),
        None if answers.without_doctests => Some(("  step doctests deadline ", "  : ")),
        None => None,
    };
    let script = if let Some((step, opening)) = replaced {
        let committed = fs::read_to_string(top().join("scripts/rust-lane.sh")).unwrap();
        let live = |line: &&str| line.starts_with(step);
        assert!(
            committed.matches(step).count() == 1
                && function(&committed, "fuzz").lines().filter(live).count() == 1,
            "premise: the lane script holds the step doctests once, on a line of the function fuzz"
        );
        let root = lane.path("root");
        lane_copy(&root, &[(step, opening)]);
        root.join("scripts/rust-lane.sh")
    } else {
        "scripts/rust-lane.sh".into()
    };
    let mut command = lane.lane(top(), &script, &[word]);
    command
        .envs(env.iter().copied())
        .env("STUB_RUN", run)
        .env("STUB_BUILD_ENV", &record);
    if let Some(held) = answers.held {
        command = lane.over_mount(&command, held);
    }
    let step = lane.run_within(command, LIMIT);
    let recorded = match fs::read_to_string(&record) {
        Ok(text) => newlines(text),
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => panic!("{}: {e}", record.display()),
    };
    (step, recorded)
}

/// The stop reaches each fuzz lane in its frame run, the lane's first long command, under a bare
/// `deadline`: the frame run's redirect makes `run.txt`, and the doctest step ahead of it has
/// passed.
#[test]
fn cancelled_fuzz_step_leaves_no_process() {
    for job in ["fuzz", "fuzz-smoke"] {
        let lane = Lane::new();
        let pins = cancelled_workflow_pins(&lane, job);
        assert!(pins.contains("cargo-fuzz 0.13.2"), "{job}: {pins}");
        assert!(
            lane.path("evidence/run.txt").exists(),
            "{job}: the lane was stopped ahead of its frame run"
        );
    }
}

#[test]
fn a_worker_target_credits_only_with_a_generated_pass() {
    for (changed, checkpoint) in [
        ("", ""),
        ("campaign", " nonseed_pass=0"),
        ("record", " nonseed_pass=0"),
        ("wire", ""),
    ] {
        let lane = Lane::new();
        let plan = lane.path("plan");
        fs::DirBuilder::new().mode(0o700).create(&plan).unwrap();
        for (target, whole) in [
            ("campaign", " nonseed_pass=3"),
            ("record", " nonseed_pass=7"),
            ("wire", " nonseed_pass=9"),
        ] {
            let suffix = if target == changed { checkpoint } else { whole };
            fs::write(plan.join(format!("{target}.line")), format!("fuzz: {target} executed=500 pass=300 unsuccessful=0 invalid=200 incomplete=0 unsupported=0 failure=0{suffix}\n")).unwrap();
        }
        let (step, _) = campaign(
            &lane,
            Answers {
                worker: Some(PLANNED),
                ..Default::default()
            },
            &[("STUB_FUZZ_PLAN", plan.as_os_str())],
        );
        if changed.is_empty() {
            assert_eq!(step.code, Some(0), "{step:?}");
            let record = json::parse(&lane.read("evidence/fuzz.json")).unwrap();
            assert_eq!(
                member(&record, &["campaign", "nonseed_pass"]),
                &Value::Integer(3_u64.into())
            );
            assert_eq!(
                member(&record, &["parsers", "record", "nonseed_pass"]),
                &Value::Integer(7_u64.into())
            );
        } else {
            assert_eq!(step.code, Some(1), "{changed}: {step:?}");
            assert_eq!(
                newlines(lane.read("evidence/failure.txt")),
                format!(
                    "the {changed} run earned no credit: no generated input passed the oracle\n"
                )
            );
        }
    }
}

/// The pinned nightly's rustdoc fails a `compile_fail` block whose stated error code the compiler
/// does not give, and the pinned stable's checks only that the block fails. Each fuzz lane
/// therefore hands the doctests of the crates that hold such blocks to the Cargo of its
/// `NIGHTLY` pin, one argument a word, under the step's 6-minute deadline and in the fuzz lanes'
/// target directory, whose name ends in `-fuzz`: the directory the lane holds ahead of
/// `target_dir fuzz` carries no suffix. A failing run ends the lane ahead of the frame run, behind
/// the pins' record and the seeds-only `fuzz.json`. A pull request runs `fuzz-smoke` and the
/// schedule runs `fuzz`, so the case holds the step in both. With `without_doctests` a lane runs from
/// a copy of its script whose step starts no command.
fn a_failing_doctest_run_ends_each_fuzz_lane_ahead_of_the_frame_run(without_doctests: bool) {
    for smoke in [false, true] {
        let doctests = |lane: &Lane, doctests_exit| {
            campaign(
                lane,
                Answers {
                    doctests_exit,
                    smoke,
                    without_doctests,
                    ..Default::default()
                },
                &[
                    ("STUB_DOCTESTS", lane.path("doctests-call.txt").as_os_str()),
                    ("STUB_FRAME_ARGS", lane.path("frame-args.txt").as_os_str()),
                ],
            )
        };
        let lane = Lane::new();
        let (step, recorded) = doctests(&lane, 101);
        let took = step
            .stdout
            .lines()
            .find(|line| line.starts_with("doctests took "))
            .unwrap_or_else(|| {
                let called = lane.path("doctests-call.txt").exists();
                let framed = lane.path("frame-args.txt").exists();
                panic!(
                    "smoke={smoke}: the step states no seconds, with a doctest call recorded: {called} and \
                     the frame run started: {framed}: {step:?}"
                )
            });
        assert!(
            took.ends_with(" s of its 6m deadline"),
            "smoke={smoke}: {took:?}"
        );
        assert_eq!(step.code, Some(1), "smoke={smoke}: {step:?}");
        assert_eq!(
            newlines(lane.read("doctests-call.txt")),
            "+nightly-2026-07-27\ntest\n--locked\n--doc\n-p\nkestrike\n-p\ncampaign-supervisor\n-p\nkestrike-reconciler\n-p\nkestrike-aws\n",
            "smoke={smoke}"
        );
        let target = newlines(lane.read("doctests-call.txt.target"));
        assert!(
            target.trim_end().ends_with("-fuzz"),
            "smoke={smoke}: the doctests ran outside the fuzz lanes' target directory: {target:?}"
        );
        assert_eq!(
            newlines(lane.read("evidence/failure.txt")),
            "doctests failed; see doctests.txt in the evidence\n",
            "smoke={smoke}"
        );
        let pins = lane.read("evidence/pins.txt");
        assert!(pins.contains("cargo-fuzz 0.13.2"), "smoke={smoke}: {pins}");
        let record = newlines(lane.read("evidence/fuzz.json"));
        assert!(
            record.starts_with("{\"seeds\": ") && !record.contains("runs"),
            "smoke={smoke}: {record}"
        );
        assert!(
            !lane.path("frame-args.txt").exists(),
            "smoke={smoke}: the frame run started behind the failed doctests: {step:?}"
        );
        assert_eq!(recorded, "", "smoke={smoke}");
        let control = Lane::new();
        let (step, recorded) = doctests(&control, 0);
        assert!(
            control.path("frame-args.txt").exists(),
            "smoke={smoke}, doctests_exit=0: {step:?}"
        );
        assert!(
            !recorded.is_empty(),
            "smoke={smoke}, doctests_exit=0: {step:?}"
        );
    }
}

#[test]
fn a_failing_doctest_run_under_the_pinned_nightly_ends_each_fuzz_lane_ahead_of_the_frame_run() {
    a_failing_doctest_run_ends_each_fuzz_lane_ahead_of_the_frame_run(false);
}

/// The step `doctests` of each fuzz lane runs under its deadline: a run that passes the
/// deadline is stopped there. The lane runs a copy of its script in which `opening` stands in
/// the place of the step's opening words, which hold the deadline of six minutes, and the
/// stand-in Cargo's doctest run sleeps six seconds and then makes a file. Under the opening
/// words `  step doctests deadline 2s ` the run starts and is stopped ahead of that file: the
/// lane ends at exit 1 with the stopped step's 124 in `exit.txt`, the step's line names the
/// deadline it ran under, and no frame run starts. The committed script's words differ from the
/// copy's in the deadline alone, which the premise of the copy holds.
fn a_doctest_run_that_outlasts_its_step(opening: &'static str) {
    for smoke in [false, true] {
        let lane = Lane::new();
        let (step, _) = campaign(
            &lane,
            Answers {
                smoke,
                doctests_opening: Some(opening),
                ..Default::default()
            },
            &[
                ("STUB_DOCTESTS", lane.path("doctests-call.txt").as_os_str()),
                ("STUB_DOCTESTS_SECONDS", OsStr::new("6")),
                ("STUB_FRAME_ARGS", lane.path("frame-args.txt").as_os_str()),
            ],
        );
        assert!(
            lane.path("doctests-call.txt").exists(),
            "smoke={smoke}: the doctest run did not start: {step:?}"
        );
        let ended = lane.path("doctests-call.txt.done").exists();
        let framed = lane.path("frame-args.txt").exists();
        assert!(
            !ended && !framed,
            "smoke={smoke}: the doctest run outlasted its step: it ended: {ended}, the frame run \
             started: {framed}: {step:?}"
        );
        assert_eq!(step.code, Some(1), "smoke={smoke}: {step:?}");
        assert_eq!(
            newlines(lane.read("evidence/exit.txt")),
            "124\n",
            "smoke={smoke}: {step:?}"
        );
        let took = |line: &&str| {
            line.starts_with("doctests took ") && line.ends_with(" s of its 2s deadline")
        };
        assert!(step.stdout.lines().any(|line| took(&line)), "{step:?}");
        assert_eq!(
            newlines(lane.read("evidence/failure.txt")),
            "doctests failed; see doctests.txt in the evidence\n",
            "smoke={smoke}"
        );
    }
}

#[test]
fn a_doctest_run_that_outlasts_the_step_s_deadline_is_stopped_there() {
    a_doctest_run_that_outlasts_its_step("  step doctests deadline 2s ");
}

/// The planted mutation: the lane's text with no deadline in its step `doctests`. The step runs
/// the stand-in's doctest run to its end, six seconds on, and the lane goes on to its frame run,
/// so the assertion of [`a_doctest_run_that_outlasts_its_step`] fails with both facts.
#[test]
#[should_panic(
    expected = "smoke=false: the doctest run outlasted its step: it ended: true, the frame run started: true: "
)]
fn negative_control_a_doctest_step_with_no_deadline_runs_a_long_doctest_run_to_its_end() {
    a_doctest_run_that_outlasts_its_step("  step doctests ");
}

/// The planted mutation: the lane's text with a command that does nothing in the place of its step
/// `doctests`. The copy starts no doctest run, so the failing run that the stand-in Cargo holds ready
/// ends no lane: the lane `fuzz` records no doctest call, goes on to its frame run and prints no line
/// of the step's seconds. The assertion of
/// [`a_failing_doctest_run_ends_each_fuzz_lane_ahead_of_the_frame_run`] on the step's line fails with
/// both facts.
#[test]
#[should_panic(
    expected = "smoke=false: the step states no seconds, with a doctest call recorded: false and the frame run started: true: "
)]
fn negative_control_a_lane_script_without_its_doctest_step_runs_on_behind_a_failing_doctest_run() {
    a_failing_doctest_run_ends_each_fuzz_lane_ahead_of_the_frame_run(true);
}

/// A fuzz lane's receipt reads `fuzz.json` and `exit.txt` of the evidence. The doctest step stands
/// behind the lane's seeds-only `fuzz.json` and behind the removal of a former `exit.txt`, so a
/// failing doctest run in an evidence directory that an earlier attempt filled leaves neither that
/// attempt's runs nor its output nor its exit status.
#[test]
fn a_failing_doctest_run_leaves_no_runs_and_no_exit_of_an_earlier_attempt_in_the_evidence() {
    let lane = Lane::new();
    let (first, _) = campaign(&lane, Answers::default(), &[]);
    let earlier = newlines(lane.read("evidence/fuzz.json"));
    assert!(earlier.contains("\"runs\": "), "{earlier}: {first:?}");
    assert!(lane.path("evidence/exit.txt").exists(), "{first:?}");
    assert!(lane.path("evidence/run.txt").exists(), "{first:?}");
    let (step, _) = campaign(
        &lane,
        Answers {
            doctests_exit: 101,
            ..Default::default()
        },
        &[],
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    assert_eq!(
        newlines(lane.read("evidence/failure.txt")),
        "doctests failed; see doctests.txt in the evidence\n"
    );
    let record = newlines(lane.read("evidence/fuzz.json"));
    assert!(
        record.starts_with("{\"seeds\": ") && !record.contains("runs"),
        "{record}: {step:?}"
    );
    assert!(
        !lane.path("evidence/exit.txt").exists(),
        "the evidence keeps the exit of the earlier attempt: {step:?}"
    );
    assert!(
        !lane.path("evidence/run.txt").exists(),
        "the evidence keeps the output of the earlier attempt: {step:?}"
    );
}

#[test]
fn the_frame_run_passes_the_tracked_dictionary_and_its_nonzero_exit_fails_the_lane() {
    let frame = |lane: &Lane, frame_exit| {
        campaign(
            lane,
            Answers {
                frame_exit,
                ..Default::default()
            },
            &[("STUB_FRAME_ARGS", lane.path("frame-args.txt").as_os_str())],
        )
    };
    let lane = Lane::new();
    let (step, recorded) = frame(&lane, 1);
    let args = fs::read_to_string(lane.path("frame-args.txt"))
        .unwrap_or_else(|e| panic!("frame args: {e}; {step:?}"));
    let lines = record_lines(args);
    let dicts: Vec<_> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, arg)| arg.strip_prefix("-dict=").map(|path| (i, Path::new(path))))
        .collect();
    assert_eq!(dicts.len(), 1, "{lines:?}");
    let (at, path) = dicts[0];
    let separator = lines
        .iter()
        .position(|arg| *arg == "--")
        .expect("frame args contain --");
    assert!(at > separator, "{lines:?}");
    assert!(path.is_absolute(), "{path:?}");
    let stat = fs::metadata(path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    let tracked = fs::metadata(top().join("crates/kestrike/fuzz/frame.dict")).unwrap();
    assert_eq!(
        (stat.dev(), stat.ino()),
        (tracked.dev(), tracked.ino()),
        "{path:?}"
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    assert_eq!(newlines(lane.read("evidence/exit.txt")), "1\n");
    assert_eq!(
        newlines(lane.read("evidence/failure.txt")),
        "the fuzz run exited 1; crash inputs are in artifacts/\n"
    );
    assert_eq!(recorded, "");
    let control = Lane::new();
    let (step, recorded) = frame(&control, 0);
    assert!(!recorded.is_empty(), "frame_exit=0: {step:?}");
}

#[test]
fn a_fuzz_package_whose_tracked_lock_does_not_hold_ends_the_lane_ahead_of_its_runs() {
    let lock = "crates/kestrike/fuzz/Cargo.lock";
    let lane = Lane::new();
    let mut git = lane.command("git");
    git.current_dir(top())
        .args(["ls-files", "--error-unmatch", lock]);
    let tracked = lane.run_within(git, LIMIT);
    assert_eq!(tracked.code, Some(0), "{lock} is tracked: {tracked:?}");
    let frame = lane.path("frame-args.txt");
    let (step, recorded) = campaign(
        &lane,
        Answers {
            fetch_exit: 101,
            ..Default::default()
        },
        &[("STUB_FRAME_ARGS", frame.as_os_str())],
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    assert_eq!(
        newlines(lane.read("campaign-build-env.txt.fetch")),
        "+nightly-2026-07-27 fetch --locked --manifest-path crates/kestrike/fuzz/Cargo.toml\n"
    );
    assert_eq!(
        newlines(lane.read("evidence/failure.txt")),
        "fuzz-lock failed; see fuzz-lock.txt in the evidence\n"
    );
    assert!(!frame.exists() && recorded.is_empty(), "{step:?}");
}

/// `rm --one-file-system` enters a bind mount of the evidence's own file system.
#[test]
fn a_fuzz_lane_ends_ahead_of_the_removal_of_a_directory_that_holds_a_mount() {
    const ID: &str =
        "rust_lane_fuzz::a_fuzz_lane_ends_ahead_of_the_removal_of_a_directory_that_holds_a_mount";
    for (held, tree) in [
        ("evidence/seeds/held", "evidence/seeds"),
        ("evidence/campaign-control", "evidence/campaign-control"),
        ("evidence/wire-artifacts/held", "evidence/wire-artifacts"),
    ] {
        let lane = Lane::new();
        let plan = lane.path("plan");
        fs::DirBuilder::new().mode(0o700).create(&plan).unwrap();
        for target in ["campaign", "record", "wire"] {
            let line = format!(
                "fuzz: {target} executed=500 pass=300 unsuccessful=0 invalid=200 incomplete=0 unsupported=0 failure=0 nonseed_pass=3\n"
            );
            fs::write(plan.join(format!("{target}.line")), line).unwrap();
        }
        let answers = Answers {
            worker: Some(PLANNED),
            held: Some(held),
            ..Default::default()
        };
        let (step, _) = campaign(&lane, answers, &[("STUB_FUZZ_PLAN", plan.as_os_str())]);
        if !lane.mount_kept(&step, "evidence", held, &lane.path(tree)) {
            return;
        }
    }
    println!("body ran {ID}");
}

#[test]
fn a_second_fuzz_run_in_one_evidence_directory_starts_from_the_tracked_seeds_and_no_crash_input() {
    let lane = Lane::new();
    let (first, _) = campaign(&lane, Answers::default(), &[]);
    let names = |directory: &str| {
        let entries = fs::read_dir(lane.path(directory)).expect("the directory of the evidence");
        let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let seeds = names("evidence/seeds");
    assert!(!seeds.is_empty(), "{first:?}");
    fs::write(lane.path("evidence/seeds/found-by-the-first-run"), "1").unwrap();
    fs::write(lane.path("evidence/artifacts/crash-of-the-first-run"), "1").unwrap();
    let (second, _) = campaign(&lane, Answers::default(), &[]);
    assert_eq!(names("evidence/seeds"), seeds, "{second:?}");
    assert_eq!(names("evidence/artifacts").len(), 0, "{second:?}");
}

#[test]
fn a_frame_run_with_no_input_past_its_seeds_fails_the_lane() {
    let lane = Lane::new();
    let (step, recorded) = campaign(
        &lane,
        Answers {
            seeds_only: true,
            ..Default::default()
        },
        &[],
    );
    assert_ne!(step.code, Some(0), "{step:?}");
    let reason = lane.read("evidence/failure.txt");
    assert!(
        reason.contains("the run executed no input past its"),
        "{reason:?}"
    );
    assert_eq!(recorded, "");

    let control = Lane::new();
    let (step, recorded) = campaign(&control, Answers::default(), &[]);
    assert!(!recorded.is_empty(), "seeds_only=false: {step:?}");
}

/// An encoded override takes precedence over the sanitizer flags in `RUSTFLAGS`.
#[test]
fn the_instrumented_worker_builds_without_ambient_encoded_rustflags() {
    let lane = Lane::new();
    let (step, recorded) = campaign(
        &lane,
        Answers {
            worker_exit: 1,
            ..Default::default()
        },
        &[("CARGO_ENCODED_RUSTFLAGS", OsStr::new("--cfg\x1fx"))],
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    let reason = lane.read("evidence/failure.txt");
    assert!(
        reason.contains("the worker wrote no campaign seeds"),
        "{reason:?}"
    );
    assert!(!recorded.is_empty(), "{step:?}");
    assert!(
        recorded.starts_with("encoded unset RUSTFLAGS=[-Zsanitizer=address "),
        "{recorded}"
    );
}

/// On aarch64, `RUSTFLAGS` overrides the `rustflags` that enable LSE in `.cargo/config.toml`.
#[test]
fn the_frame_run_and_the_worker_build_are_of_the_host_s_machine_and_state_lse_on_aarch64() {
    let ambient = OsStr::new("--cfg\x1fx");
    for (machine, frame, worker) in [
        (
            "x86_64",
            "encoded=[--cfg\x1fx] RUSTFLAGS=[-Dwarnings]\n",
            " -Cdebug-assertions]",
        ),
        (
            "aarch64",
            "encoded=[unset] RUSTFLAGS=[-C target-feature=+lse]\n",
            " -Cdebug-assertions -Ctarget-feature=+lse -Clink-arg=-Wl,-z,start-stop-gc]",
        ),
    ] {
        let lane = Lane::new();
        uname(&lane.bin(), machine);
        let args = lane.path("frame-args.txt");
        let (step, recorded) = campaign(
            &lane,
            Answers {
                worker_exit: 1,
                ..Default::default()
            },
            &[
                ("STUB_FRAME_ARGS", args.as_os_str()),
                ("CARGO_ENCODED_RUSTFLAGS", ambient),
                ("RUSTFLAGS", OsStr::new("-Dwarnings")),
            ],
        );
        assert_eq!(step.code, Some(1), "{machine}: {step:?}");
        assert_eq!(lane.read("frame-args.txt.env"), frame, "{machine}");
        let flags = recorded.lines().next().unwrap();
        assert!(flags.ends_with(worker), "{machine}: {recorded}");
        let build = record_lines(lane.read("campaign-build-env.txt.args"));
        let target = build.iter().position(|arg| arg == "--target");
        assert_eq!(
            target.map(|at| build[at + 1].as_str()),
            Some(format!("{machine}-unknown-linux-gnu").as_str()),
            "{build:?}"
        );
    }
}

#[test]
fn the_instrumented_worker_builds_at_the_lanes_unit_count_and_lto_setting_and_the_pins_name_both() {
    let units = library_test_units();
    let lto = library_test_lto();
    let lane = Lane::new();
    let (step, recorded) = campaign(
        &lane,
        Answers {
            worker_exit: 1,
            ..Default::default()
        },
        &[
            ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", OsStr::new("1")),
            ("CARGO_PROFILE_RELEASE_LTO", OsStr::new("fat")),
        ],
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    let reason = lane.read("evidence/failure.txt");
    assert!(
        reason.contains("the worker wrote no campaign seeds"),
        "{reason:?}"
    );
    assert_eq!(
        record_lines(recorded)
            .into_iter()
            .skip(1)
            .collect::<Vec<_>>(),
        [format!("units=[{units}] lto=[{lto}]")]
    );
    let pins = newlines(lane.read("evidence/pins.txt"));
    assert!(pins.contains(&format!("- release codegen units {units} (CARGO_PROFILE_RELEASE_CODEGEN_UNITS), the instrumented worker build\n")), "{pins:?}");
    assert!(
        pins.contains(&format!(
            "- release LTO {lto} (CARGO_PROFILE_RELEASE_LTO), the instrumented worker build\n"
        )),
        "{pins:?}"
    );
}

/// The campaign timeout must replace the successful frame exit in the evidence.
#[test]
fn an_interrupted_campaign_step_records_its_exit() {
    let lane = Lane::new();
    for (build_exit, worker_exit, failure) in [
        (124, 0, "the instrumented worker build exited 124"),
        (0, 124, "the worker wrote no campaign seeds"),
    ] {
        let (step, _) = campaign(
            &lane,
            Answers {
                build_exit,
                worker_exit,
                ..Default::default()
            },
            &[],
        );
        assert_eq!(step.code, Some(1), "{failure}: {step:?}");
        let reason = lane.read("evidence/failure.txt");
        assert!(reason.contains(failure), "{failure}: {reason:?}");
        assert_eq!(
            newlines(lane.read("evidence/exit.txt")),
            "124\n",
            "{failure}"
        );
    }
}

#[test]
fn a_seed_pass_without_a_counts_line_fails_with_its_exit_code() {
    let lane = Lane::new();
    let (step, _) = campaign(
        &lane,
        Answers {
            fuzz_exit: 2,
            ..Default::default()
        },
        &[],
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    let reason = lane.read("evidence/failure.txt");
    assert!(
        reason.contains("the campaign seed pass exited 2 without passing all 1 seeds"),
        "{reason:?}"
    );
    assert_eq!(newlines(lane.read("evidence/exit.txt")), "2\n");
}

/// The planted worker reports an audited wrong-byte violation on stderr and exits `code`.
fn controlled(code: &str) -> (Lane, Run, bool) {
    let lane = Lane::new();
    let plan = lane.path("plan");
    fs::DirBuilder::new().mode(0o700).create(&plan).unwrap();
    for (target, passed) in [("campaign", 3), ("record", 7), ("wire", 9)] {
        fs::write(plan.join(format!("{target}.line")), format!("fuzz: {target} executed=500 pass=300 unsuccessful=0 invalid=200 incomplete=0 unsupported=0 failure=0 nonseed_pass={passed}\n")).unwrap();
    }
    let (step, _) = campaign(
        &lane,
        Answers {
            worker: Some(PLANNED),
            ..Default::default()
        },
        &[
            ("STUB_FUZZ_PLAN", plan.as_os_str()),
            ("STUB_PLANTED_EXIT", OsStr::new(code)),
        ],
    );
    let timed = plan.join("timed").exists();
    (lane, step, timed)
}

/// Exit 124 indicates a deadline stop; 125 indicates an unread exit status. The control requires
/// the worker's own nonzero exit.
#[test]
fn the_wrong_byte_control_is_refused_at_an_exit_of_124_or_125() {
    for (code, credited) in [("124", false), ("125", false), ("1", true)] {
        let (lane, step, timed) = controlled(code);
        if credited {
            assert_eq!(step.code, Some(0), "{code}: {step:?}");
            assert!(timed, "{code}: no timed run followed the control");
            continue;
        }
        assert_eq!(step.code, Some(1), "{code}: {step:?}");
        assert_eq!(
            newlines(lane.read("evidence/failure.txt")),
            format!(
                "the wrong-byte control ended with {code}, the deadline's stop (124) or an exit \
                 that was not read (125); a control passes on its own nonzero exit alone; see \
                 campaign-control.txt\n"
            )
        );
        assert_eq!(
            newlines(lane.read("evidence/exit.txt")),
            format!("{code}\n")
        );
        assert!(!timed, "{code}: a timed run followed the refused control");
    }
}

/// The lane treats exits 129 (SIGHUP), 130 (SIGINT), 137 (SIGKILL), and 143 (SIGTERM) as signal
/// stops and ends
/// the campaign at the control even when the worker reports its violation.
#[test]
fn the_wrong_byte_control_is_refused_at_the_exit_of_a_stop_by_a_signal() {
    for code in ["129", "130", "137", "143"] {
        let (lane, step, timed) = controlled(code);
        assert_eq!(step.code, Some(1), "{code}: {step:?}");
        assert_eq!(
            newlines(lane.read("evidence/failure.txt")),
            format!(
                "the wrong-byte control ended with {code}, a stop by SIGHUP (129), SIGINT \
                 (130), SIGKILL (137) or SIGTERM (143); a control passes on its own nonzero \
                 exit alone; see campaign-control.txt\n"
            )
        );
        assert_eq!(
            newlines(lane.read("evidence/exit.txt")),
            format!("{code}\n")
        );
        assert!(!timed, "{code}: a timed run followed the refused control");
    }
}

/// The planted worker reports its violation, sends SIGTERM to its parent, the tool
/// `lane-supervise`, and sleeps. The tool stops the worker and exits 143, and the lane refuses the
/// control.
#[test]
fn the_wrong_byte_control_is_refused_where_a_term_stops_its_tool_behind_the_report() {
    let (lane, step, timed) = controlled("term-to-parent");
    assert_eq!(step.code, Some(1), "{step:?}");
    assert_eq!(
        newlines(lane.read("evidence/failure.txt")),
        "the wrong-byte control ended with 143, a stop by SIGHUP (129), SIGINT (130), SIGKILL \
         (137) or SIGTERM (143); a control passes on its own nonzero exit alone; see \
         campaign-control.txt\n"
    );
    assert_eq!(newlines(lane.read("evidence/exit.txt")), "143\n");
    let control = lane.read("evidence/campaign-control.txt");
    assert!(control.contains("deadly signal"), "{control}");
    assert!(!timed, "a timed run followed the refused control");
}

/// The planted worker reports its violation and then SIGKILL ends it, or ends its parent, the
/// tool `lane-supervise`, which leaves the worker running. The lane reads 137 in both rows and
/// refuses the control.
#[test]
fn the_wrong_byte_control_is_refused_where_sigkill_ends_it_or_its_tool() {
    for row in ["kill-to-self", "kill-to-parent"] {
        let (lane, step, timed) = controlled(row);
        assert_eq!(step.code, Some(1), "{row}: {step:?}");
        assert_eq!(
            newlines(lane.read("evidence/failure.txt")),
            "the wrong-byte control ended with 137, a stop by SIGHUP (129), SIGINT (130), SIGKILL \
             (137) or SIGTERM (143); a control passes on its own nonzero exit alone; see \
             campaign-control.txt\n",
            "{row}"
        );
        assert_eq!(newlines(lane.read("evidence/exit.txt")), "137\n", "{row}");
        let control = lane.read("evidence/campaign-control.txt");
        assert!(control.contains("deadly signal"), "{row}: {control}");
        assert!(!timed, "{row}: a timed run followed the refused control");
    }
}
