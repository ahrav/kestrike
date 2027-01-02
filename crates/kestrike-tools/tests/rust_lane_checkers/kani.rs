//! The Kani and `kani-compare` lane cases run with a stand-in Kani install under the `Lane`'s home, a
//! stand-in `cargo` and a tree whose `scripts/tool.sh` starts this package's built binary on that
//! tree, so the lane runs the case's own build whenever it invokes `judge-kani`.

mod batches;
mod compare_outputs;
mod fixture;
pub(super) mod left;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};

use super::{
    BINARY, PLANTED_RECORD, SCRIPT, WORD, archive_kept, assert_one_home,
    assert_unresolved_start_refused, borrowed, checkout, cleared, commands, count, env_dump,
    exists, holding, home_rows, items, linked_start, made, member, names, object, parsed,
    planted_config, planted_note, private_top, quoted, read_file, run_file, string, text, written,
};
use crate::pre_push_checks::push::Run;
use crate::restart::{bounded, executable};
use crate::rust_lane::Lane;
use crate::rust_lane::cancel::cancel;
use crate::rust_lane::tool::{SAID, unread};
use crate::rust_lane_text::function;

const LIMIT: Duration = Duration::from_secs(120);

/// A row of the worker bound's case: the profile, the variables the row sets and the worker count
/// the batch's argv names.
type Row<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);

const KANI: &str = "0.68.0";

const BANNER: &str = "#!/usr/bin/env bash\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\n";

/// `tools_in` writes `scripts/tool.sh` under `top`, a stand-in that starts [`BINARY`] with `top` as
/// its checkout, and returns `top`.
pub(super) fn tools_in(top: PathBuf) -> PathBuf {
    tools_led_in(top, "")
}

/// `tools_led_in` is [`tools_in`] with `ahead` as the launcher's lines ahead of its start of
/// [`BINARY`].
pub(super) fn tools_led_in(top: PathBuf, ahead: &str) -> PathBuf {
    made(&top.join("scripts"));
    executable(
        &top.join("scripts/tool.sh"),
        &format!(
            "#!/usr/bin/env bash\n{ahead}exec {} {} \"$@\"\n",
            quoted(Path::new(BINARY)),
            quoted(&top)
        ),
    );
    top
}

/// `kani_toolchain` creates a Kani cache under the `Lane`'s home in the layout the lane script's
/// `kani_toolchain` reuses, and returns the environment each lane of the case starts in.
fn kani_toolchain(lane: &Lane) -> Vec<(&'static str, OsString)> {
    let root = lane.path(&format!("home/.cache/kestrike-kani/{KANI}"));
    made(&root.join("bin"));
    executable(&root.join("bin/cargo-kani"), BANNER);
    let bundle = root.join(format!("home/kani-{KANI}"));
    made(&bundle.join("bin"));
    for name in ["kani-compiler", "kani-driver", "cbmc"] {
        written(&bundle.join("bin").join(name), format!("{name}\n"));
    }
    written(
        &bundle.join("rust-toolchain-version"),
        "nightly-2026-08-21-x86_64-unknown-linux-gnu",
    );
    let toolchain =
        lane.path("home/.rustup/toolchains/nightly-2026-08-21-x86_64-unknown-linux-gnu");
    made(&toolchain.join("bin"));
    executable(&toolchain.join("bin/cargo"), "#!/usr/bin/env bash\n");
    symlink(&toolchain, bundle.join("toolchain")).expect("the toolchain link is made");
    written(&root.join("home/complete"), "");
    vec![
        ("HOME", lane.path("home").into_os_string()),
        ("KANI", OsString::from(KANI)),
        ("KANI_PROFILE", OsString::from("pr")),
    ]
}

fn kani_command(
    lane: &Lane,
    cwd: &Path,
    options: &[&str],
    words: &[&str],
    env: &[(&str, &OsStr)],
) -> Command {
    let mut command = lane.command("bash");
    command
        .args(options)
        .arg(SCRIPT)
        .args(words)
        .current_dir(cwd);
    for name in ["CARGO_BUILD_JOBS", "KANI_JOBS", "KANI_TOTAL", "RUNNER_TEMP"] {
        command.env_remove(name);
    }
    command
        .env("GIT_CEILING_DIRECTORIES", lane.dir())
        .envs(env.iter().copied());
    command
}

#[test]
fn a_kani_case_s_lane_takes_no_target_directory_from_the_test_process() {
    let lane = Lane::new();
    let command = kani_command(&lane, lane.dir(), &[], &["kani", "pr"], &[]);
    let held: Vec<_> = command
        .get_envs()
        .filter(|(name, _)| *name == "RUNNER_TEMP")
        .collect();
    assert_eq!(held, [(OsStr::new("RUNNER_TEMP"), None)]);
}

fn kani_lane(lane: &Lane, cwd: &Path, words: &[&str], env: &[(&str, &OsStr)]) -> Run {
    lane.run_within(kani_command(lane, cwd, &[], words, env), LIMIT)
}

#[test]
fn cancelled_kani_step_leaves_no_process() {
    let lane = Lane::new();
    let env = kani_toolchain(&lane);
    let mut env = borrowed(&env);
    env.extend([
        ("CARGO_BUILD_JOBS", OsStr::new("")),
        ("KANI_JOBS", OsStr::new("")),
        ("KANI_TOTAL", OsStr::new("")),
        ("RUNNER_TEMP", lane.dir().as_os_str()),
        ("GIT_CEILING_DIRECTORIES", lane.dir().as_os_str()),
    ]);
    let root = tools_in(private_top(&lane));
    let left = cancel(&lane, "kani", commands().get("kani"), &root, &env);
    assert_eq!(left, Vec::new());
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    let pins = lane.read("evidence/pins.txt");
    assert!(
        pins.contains("- Kani Rust Verifier 0.68.0 (cargo plugin); cargo-kani sha256 "),
        "{pins}"
    );
    assert_eq!(
        parsed(&lane.path("evidence/cargo-config.json")),
        Value::Object(Object::new()),
        "the lane recorded the cargo configuration"
    );
}

/// The bundle's `rust-toolchain-version` stands before `cargo kani setup` installs and links the
/// toolchain, so the lane reruns setup if either `complete` or the linked toolchain is missing.
#[test]
fn a_kani_setup_that_stopped_after_extracting_its_bundle_is_run_again() {
    let lane = Lane::new();
    let top = tools_in(private_top(&lane));
    for broken in ["complete", "toolchain"] {
        let env = kani_toolchain(&lane);
        let root = lane.path(&format!("home/.cache/kestrike-kani/{KANI}"));
        let log = lane.path("cargo-kani.log");
        cleared(&log);
        executable(
            &root.join("bin/cargo-kani"),
            &format!(
                "#!/usr/bin/env bash\necho \"$*\" >> {}\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\n",
                quoted(&log)
            ),
        );
        if broken == "complete" {
            fs::remove_file(root.join("home/complete")).expect("complete is removed");
        } else {
            fs::remove_dir_all(lane.path("home/.rustup")).expect("the toolchains are removed");
        }
        assert!(
            root.join(format!("home/kani-{KANI}/rust-toolchain-version"))
                .is_file()
        );
        let run = run_file(&lane, "installed\n");
        let mut env = borrowed(&env);
        env.push(("STUB_RUN", run.as_os_str()));
        let step = kani_lane(&lane, &top, &["kani", "pr"], &env);
        assert_eq!(step.code, Some(1), "{broken}: {}", step.stderr);
        assert!(
            read_file(&log).lines().any(|line| line == "setup"),
            "the install without {broken} was reused"
        );
        assert!(
            !exists(&root.join(format!("home/kani-{KANI}/bin/cbmc"))),
            "the incomplete bundle survived the new setup"
        );
        fs::remove_dir_all(&root).expect("the install is removed");
        match fs::remove_dir_all(lane.path("home/.rustup")) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => panic!("{error}"),
            _ => {}
        }
    }
}

#[test]
fn a_cold_kani_provision_builds_cargo_kani_without_ambient_overrides() {
    let lane = Lane::new();
    let env = kani_toolchain(&lane);
    let root = lane.path(&format!("home/.cache/kestrike-kani/{KANI}"));
    fs::remove_file(root.join("home/complete")).expect("complete is removed");
    let run = run_file(&lane, "installed\n");
    let dump = lane.path("cargo-env-dump.txt");
    let ambient = [
        ("RUSTFLAGS", "--cfg x"),
        ("CARGO_ENCODED_RUSTFLAGS", "--cfg\x1fx"),
        ("RUSTC_WRAPPER", "sccache"),
        ("CARGO_PROFILE_RELEASE_OPT_LEVEL", "0"),
        ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS", "--cfg x"),
        ("CARGO_BUILD_DEP_INFO_BASEDIR", "/elsewhere"),
    ];
    let mut env = borrowed(&env);
    env.extend(
        ambient
            .iter()
            .map(|(name, value)| (*name, OsStr::new(*value))),
    );
    env.push(("STUB_RUN", run.as_os_str()));
    env.push(("STUB_ENV_DUMP", dump.as_os_str()));
    let step = kani_lane(&lane, &tools_in(private_top(&lane)), &["kani", "pr"], &env);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let received = env_dump(&dump);
    let survived: Vec<&String> = received
        .keys()
        .filter(|name| ambient.iter().any(|(set, _)| set == name))
        .collect();
    assert_eq!(survived, Vec::<&String>::new());
}

#[test]
fn a_kani_deadline_is_a_positive_base_10_count() {
    let script = read_file(&checkout(SCRIPT));
    let body = function(&script, "seconds_of");
    let rows: [(&str, Option<&str>); 14] = [
        ("45", Some("45")),
        ("6s", Some("6")),
        ("30m", Some("1800")),
        ("210m", Some("12600")),
        ("3h", Some("10800")),
        ("010m", Some("600")),
        ("08m", Some("480")),
        ("0", None),
        ("0m", None),
        ("1.5m", None),
        ("10d", None),
        ("999999", Some("999999")),
        ("1234567", None),
        ("", None),
    ];
    for (given, seconds) in rows {
        let mut command = Command::new("bash");
        command.args([
            "-c",
            &format!("seconds_of() {{{body}\n}}\nseconds_of \"$1\""),
            "-",
            given,
        ]);
        let ran = bounded(command, LIMIT);
        let printed = String::from_utf8(ran.stdout).expect("the output is UTF-8");
        let printed = printed.trim();
        assert_eq!(
            (
                ran.status.success(),
                (!printed.is_empty()).then_some(printed)
            ),
            (seconds.is_some(), seconds),
            "{given:?}"
        );
    }
}

fn declared_cbmc() -> Vec<String> {
    items(member(
        &parsed(&checkout("verification/kani/expected.json")),
        "cbmc",
    ))
    .iter()
    .map(string)
    .collect()
}

/// The case's fixture tree holds a copy of the lane script, the stand-in `scripts/tool.sh` and a
/// declaration of one harness of each profile, so the tool `judge-kani` runs one batch per profile
/// under each worker bound.
#[test]
fn the_kani_run_keeps_to_the_per_job_worker_bound() {
    let lane = Lane::new();
    let toolchain = kani_toolchain(&lane);
    let fixture = lane.path("worker-fixture");
    let fixture = tools_in(fixture);
    fs::copy(checkout(SCRIPT), fixture.join(SCRIPT))
        .unwrap_or_else(|error| panic!("{SCRIPT}: {error}"));
    made(&fixture.join("crates/kestrike"));
    written(&fixture.join("Cargo.lock"), "");
    let cbmc = declared_cbmc();
    let (pr_case, scheduled_case) = ("fixture::pr_work", "fixture::scheduled_work");
    let declaration = object(vec![
        ("kani", text(KANI)),
        ("package", text("kestrike")),
        ("cbmc", Value::Array(cbmc.iter().map(text).collect())),
        ("sources", Value::Array(Vec::new())),
        (
            "singles",
            object(vec![(pr_case, count(1)), (scheduled_case, count(1))]),
        ),
        ("families", object(Vec::new())),
        (
            "compared",
            Value::Array(vec![text(pr_case), text(scheduled_case)]),
        ),
        ("argument_only", object(Vec::new())),
        ("pr", Value::Array(vec![text(pr_case)])),
        (
            "batch_budget",
            object(vec![("pr", count(2)), ("scheduled", count(2))]),
        ),
    ]);
    for (path, data) in [
        ("kani/expected.json", declaration),
        (
            "verus/expected.json",
            object(vec![("tests", Value::Array(Vec::new()))]),
        ),
        (
            "verus/inventory.json",
            object(vec![("rows", Value::Array(Vec::new()))]),
        ),
    ] {
        let file = fixture.join("verification").join(path);
        made(file.parent().expect("the file has a directory"));
        written(&file, json::line(&data));
    }
    let listing = lane.path("kani-list.json");
    let run = run_file(&lane, "stub Kani output\n");
    let evidence = lane.path("evidence");
    let dump = lane.path("kani-env-dump.txt");
    let mut base = borrowed(&toolchain);
    base.extend([
        ("RUNNER_TEMP", lane.dir().as_os_str()),
        ("GIT_CEILING_DIRECTORIES", lane.dir().as_os_str()),
        ("STUB_RUN", run.as_os_str()),
        ("STUB_LISTING", listing.as_os_str()),
    ]);
    let rows: [Row<'_>; 14] = [
        ("pr", &[("CARGO_BUILD_JOBS", "4")], "2"),
        ("pr", &[], "2"),
        ("pr", &[("CARGO_BUILD_JOBS", "2")], "2"),
        ("pr", &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "4")], "4"),
        ("pr", &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "3")], "3"),
        ("pr", &[("MALLOC_ARENA_MAX", "8")], "2"),
        ("scheduled", &[("CARGO_BUILD_JOBS", "4")], "4"),
        ("scheduled", &[], "4"),
        ("scheduled", &[("CARGO_BUILD_JOBS", "8")], "4"),
        ("scheduled", &[("CARGO_BUILD_JOBS", "3")], "3"),
        ("scheduled", &[("CARGO_BUILD_JOBS", "2")], "2"),
        (
            "scheduled",
            &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "4")],
            "4",
        ),
        (
            "scheduled",
            &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "3")],
            "3",
        ),
        (
            "scheduled",
            &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "2")],
            "2",
        ),
    ];
    for (profile, set, jobs) in rows {
        let row = format!("{profile} {set:?}");
        let harnesses = object(vec![(
            "standard-harnesses",
            object(vec![(
                "src/lib.rs",
                Value::Array(vec![text(pr_case), text(scheduled_case)]),
            )]),
        )]);
        fs::write(&listing, json::line(&harnesses)).expect("the listing is written");
        cleared(&dump);
        let mut env = base.clone();
        env.extend(set.iter().map(|(name, value)| (*name, OsStr::new(*value))));
        env.push(("STUB_ENV_DUMP", dump.as_os_str()));
        let step = kani_lane(&lane, &fixture, &["kani", profile], &env);
        assert_eq!(step.code, Some(1), "{row}: {}{}", step.stdout, step.stderr);
        assert_eq!(
            read_file(&evidence.join("kani.txt")),
            "stub Kani output\n",
            "{row}"
        );
        let record = parsed(&evidence.join("kani-run.json"));
        assert_eq!(member(&record, "complete"), &Value::Bool(true), "{row}");
        assert_eq!(member(&record, "count"), &count(1), "{row}");
        let ran: Vec<String> = items(member(&items(member(&record, "runs"))[0], "harnesses"))
            .iter()
            .map(string)
            .collect();
        let expected: &[&str] = if profile == "pr" {
            &[pr_case]
        } else {
            &[pr_case, scheduled_case]
        };
        assert_eq!(ran, expected, "{row}");
        let argv = read_file(&evidence.join("kani.argv"));
        let argv: Vec<&str> = argv.lines().collect();
        let at = argv
            .iter()
            .position(|word| *word == "-j")
            .expect("the argv names -j");
        assert_eq!(argv.get(at + 1), Some(&jobs), "{row}: {argv:?}");
        assert_eq!(
            env_dump(&dump).get("MALLOC_ARENA_MAX").map(String::as_str),
            Some("2"),
            "{row}"
        );
        let at = argv
            .iter()
            .position(|word| *word == "--target-dir")
            .expect("the argv names --target-dir");
        let mut tail = vec!["-Z", "unstable-options", "--cbmc-args"];
        tail.extend(cbmc.iter().map(String::as_str));
        assert_eq!(argv.get(at + 2..), Some(tail.as_slice()), "{row}");
    }
    let refusals: [(&[(&str, &str)], &str); 3] = [
        (
            &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "8")],
            "KANI_JOBS=8 exceeds the per-job worker bound CARGO_BUILD_JOBS=4",
        ),
        (
            &[("KANI_JOBS", "1")],
            "the Kani judge credits only a run of 2 or more workers",
        ),
        (
            &[("CARGO_BUILD_JOBS", "1")],
            "the Kani judge credits only a run of 2 or more workers",
        ),
    ];
    for (set, reason) in refusals {
        let mut env = base.clone();
        env.extend(set.iter().map(|(name, value)| (*name, OsStr::new(*value))));
        let step = kani_lane(&lane, &fixture, &["kani", "pr"], &env);
        assert_eq!(
            step.code,
            Some(1),
            "{set:?}: {}{}",
            step.stdout,
            step.stderr
        );
        assert!(
            read_file(&evidence.join("failure.txt")).contains(reason),
            "{set:?}"
        );
        assert_eq!(
            names(&evidence, "kani", ".argv"),
            Vec::<String>::new(),
            "a refused worker count recorded a batch"
        );
    }
}

/// The stand-in `cargo` writes no export, so the judge refuses the comparison.
#[test]
fn the_comparison_lane_records_both_arms_and_hands_them_to_the_judge() {
    let lane = Lane::new();
    let toolchain = kani_toolchain(&lane);
    let run = run_file(&lane, "compared\n");
    let declared = parsed(&checkout("verification/kani/expected.json"));
    let harnesses: Vec<String> = items(member(&declared, "compared"))
        .iter()
        .take(2)
        .map(string)
        .collect();
    let cbmc = declared_cbmc();
    let evidence = lane.path("evidence");
    let mut env = borrowed(&toolchain);
    env.extend([
        ("RUNNER_TEMP", lane.dir().as_os_str()),
        ("STUB_RUN", run.as_os_str()),
    ]);
    let mut words = vec!["kani-compare"];
    words.extend(harnesses.iter().map(String::as_str));
    let mut first = env.clone();
    first.push(("CARGO_BUILD_JOBS", OsStr::new("4")));
    let root = tools_in(private_top(&lane));
    let step = kani_lane(&lane, &root, &words, &first);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let target = fs::canonicalize(lane.dir())
        .expect("the lane's directory resolves")
        .join("kani-target")
        .display()
        .to_string();
    let head: Vec<String> = [
        "cargo",
        "kani",
        "-p",
        "kestrike",
        "--lib",
        "--exact",
        "--harness",
        &harnesses[0],
        "--harness",
        &harnesses[1],
        "-j",
        "2",
        "--output-format",
        "terse",
        "--target-dir",
        &target,
        "-Z",
        "unstable-options",
        "--export-json",
    ]
    .map(str::to_owned)
    .to_vec();
    let arm = |name: &str| {
        read_file(&evidence.join(format!("compare-{name}.argv")))
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let mut without = head.clone();
    without.push(evidence.join("compare-without.json").display().to_string());
    assert_eq!(arm("without"), without);
    let mut under = head;
    under.push(evidence.join("compare-with.json").display().to_string());
    under.push("--cbmc-args".to_owned());
    under.extend(cbmc);
    assert_eq!(arm("with"), under);
    for name in ["without", "with"] {
        assert_eq!(
            read_file(&evidence.join(format!("compare-{name}.exit"))),
            "0\n"
        );
        assert_eq!(
            read_file(&evidence.join(format!("compare-{name}.txt"))),
            "compared\n",
            "the {name} arm ran the stand-in cargo"
        );
    }
    assert_eq!(read_file(&evidence.join("exit.txt")), "2\n");
    let failure = read_file(&evidence.join("failure.txt"));
    assert!(failure.contains("the comparison refused"), "{failure}");
    assert!(failure.contains("compare-without.json"), "{failure}");
    fs::remove_file(evidence.join("failure.txt")).expect("the failure is removed");
    let step = kani_lane(&lane, &root, &["kani-compare"], &env);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(
        read_file(&evidence.join("failure.txt"))
            .contains("usage: rust-lane.sh kani-compare HARNESS...")
    );
}

/// When the first arm exits with 125, 129, 130, 137 or 143, the lane goes on to the judgment with
/// that arm alone, and the judge reports its status.
#[test]
fn a_comparison_arm_that_exits_125_starts_no_second_arm() {
    for code in ["125", "129", "130", "137", "143"] {
        assert_first_arm_ends_the_comparison(code);
    }
}

fn assert_first_arm_ends_the_comparison(code: &str) {
    let (_lane, evidence, step) = compared_at(code);
    assert_eq!(step.code, Some(1), "{code}: {}", step.stderr);
    assert_eq!(
        (
            read_file(&evidence.join("compare-without.txt")),
            read_file(&evidence.join("compare-without.exit"))
        ),
        ("compared\n".to_owned(), format!("{code}\n"))
    );
    assert_eq!(
        names(&evidence, "compare-with.", ""),
        Vec::<String>::new(),
        "the lane started the second arm behind {code}"
    );
    assert_refused_by_the_first_arm(&evidence, code);
}

/// When the first arm exits with 1 or 124, the lane runs both arms, and the judge cites the first
/// arm's exit code as the reason for refusal.
#[test]
fn a_comparison_arm_that_exits_1_or_124_goes_on_to_the_second_arm() {
    for code in ["1", "124"] {
        assert_both_arms_ran(code);
    }
}

#[test]
fn a_comparison_arm_that_exits_beside_a_stop_code_goes_on_to_the_second_arm() {
    for code in ["126", "128", "131", "136", "138", "142", "144"] {
        assert_both_arms_ran(code);
    }
}

fn assert_both_arms_ran(code: &str) {
    let (_lane, evidence, step) = compared_at(code);
    assert_eq!(step.code, Some(1), "{code}: {}", step.stderr);
    for arm in ["without", "with"] {
        assert_eq!(
            (
                read_file(&evidence.join(format!("compare-{arm}.txt"))),
                read_file(&evidence.join(format!("compare-{arm}.exit")))
            ),
            ("compared\n".to_owned(), format!("{code}\n")),
            "{code}: the {arm} arm"
        );
    }
    assert_refused_by_the_first_arm(&evidence, code);
}

fn compared_at(code: &str) -> (Lane, PathBuf, Run) {
    compared(&[("STUB_RUN_EXIT", OsStr::new(code))], true, "")
}

/// With `printing`, each arm's stand-in prints `compared` and exits; without it, the stand-in
/// runs until `lane-supervise` stops it. `ahead` is the lines of the lane's launcher ahead of
/// its start of the tool.
fn compared(overrides: &[(&str, &OsStr)], printing: bool, ahead: &str) -> (Lane, PathBuf, Run) {
    let lane = Lane::new();
    let toolchain = kani_toolchain(&lane);
    let run = run_file(&lane, "compared\n");
    let declared = parsed(&checkout("verification/kani/expected.json"));
    let harness = string(&items(member(&declared, "compared"))[0]);
    let evidence = lane.path("evidence");
    let mut env = borrowed(&toolchain);
    env.push(("RUNNER_TEMP", lane.dir().as_os_str()));
    if printing {
        env.push(("STUB_RUN", run.as_os_str()));
    }
    env.extend(overrides.iter().copied());
    let root = tools_led_in(private_top(&lane), ahead);
    let words = ["kani-compare", harness.as_str()];
    let step = kani_lane(&lane, &root, &words, &env);
    (lane, evidence, step)
}

/// `stopped_arms` runs the comparison with `KANI_TOTAL=1` beside `overrides`, under a launcher
/// with `ahead` as its lines ahead of the tool's start, and holds the stop of each arm at its
/// one-second deadline: `124` in the arm's exit file, one stand-in started for each arm, and the
/// comparison refused by the first arm's exit. It returns the two arms' logs by their names.
fn stopped_arms(overrides: &[(&str, &OsStr)], ahead: &str) -> [(&'static str, String); 2] {
    let mut total = vec![("KANI_TOTAL", OsStr::new("1"))];
    total.extend(overrides.iter().copied());
    let (lane, evidence, step) = compared(&total, false, ahead);
    assert_eq!(step.code, Some(1), "{step:?}");
    let logs = ["without", "with"].map(|arm| {
        assert_eq!(
            read_file(&evidence.join(format!("compare-{arm}.exit"))),
            "124\n",
            "the {arm} arm"
        );
        (arm, read_file(&evidence.join(format!("compare-{arm}.txt"))))
    });
    assert_eq!(
        lane.read("pids").lines().count(),
        2,
        "each arm starts one stand-in that runs to its limit"
    );
    assert_refused_by_the_first_arm(&evidence, "124");
    logs
}

/// The lines of `log` that open as a line of the tool's does.
fn said(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|line| line.starts_with("deadline: "))
        .collect()
}

/// With `KANI_TOTAL=1`, `lane-supervise` stops each arm's stand-in after its one-second deadline
/// expires and exits 124, which the lane writes to the arm's exit file. The tool gives the write
/// of its limit line one second and goes on to its stop, so an arm's log holds that line, with
/// the limit of 1, or no line of the tool's.
#[test]
fn a_comparison_arm_runs_under_the_kani_total() {
    for (arm, log) in stopped_arms(&[], "") {
        let said = said(&log);
        assert!(
            said.is_empty() || said == ["deadline: cargo passed 1; stopping it"],
            "the {arm} arm's log holds another line of the tool's than the limit of 1: {log}"
        );
    }
}

/// Where the write of the tool's limit line can succeed, each arm's log holds that line, whole,
/// with the limit of 1, and no other line of the tool's. Each arm's stand-in stays at its `TERM`
/// until the arm's log, its own standard error and the tool's, holds a line of the tool's, as
/// [`SAID`] states, so the tool lives until its line is written. A tool that writes no limit
/// line fails the case at the first arm's log.
#[test]
fn a_comparison_arm_s_log_holds_the_tool_s_limit_line_where_the_write_of_it_can_succeed() {
    for (arm, log) in stopped_arms(&[("STUB_SAID", OsStr::new(SAID))], "") {
        assert_eq!(
            said(&log),
            ["deadline: cargo passed 1; stopping it"],
            "the {arm} arm's log: {log}"
        );
    }
}

/// A comparison arm whose tool writes its limit line where nobody reads is still stopped at the
/// Kani total: the lane's launcher gives the tool a full pipe with an idle reader as its
/// standard error, as [`unread`] states, each arm's log holds no line of the tool's, and
/// [`stopped_arms`] holds the stop as it does where the line is written.
#[test]
fn a_comparison_arm_whose_tool_writes_where_nobody_reads_is_stopped_at_the_kani_total() {
    let (_held, taking) = crate::lane_supervise::full();
    for (arm, log) in stopped_arms(&[], &unread(&taking)) {
        assert_eq!(said(&log), Vec::<&str>::new(), "the {arm} arm's log: {log}");
    }
}

fn assert_refused_by_the_first_arm(evidence: &Path, code: &str) {
    let failure = read_file(&evidence.join("failure.txt"));
    assert!(
        failure.contains("the comparison refused: ")
            && failure.contains(&format!(
                "the run without the cbmc arguments exited {code};"
            )),
        "{code}: {failure}"
    );
}

#[test]
fn a_comparison_arm_reads_which_of_its_command_and_its_supervisor_sigkill_ended() {
    let rows = [
        (
            "self",
            "signal 9\n",
            "compare-without ended with 137: SIGKILL ended the command, and its supervisor stated \
             that end",
        ),
        (
            "supervisor",
            "",
            "compare-without ended with 137 and no end of its command stated: SIGKILL ended the \
             supervisor, and the command may still run",
        ),
    ];
    for (killed, end, line) in rows {
        let lane = Lane::new();
        let toolchain = kani_toolchain(&lane);
        let run = run_file(&lane, "compared\n");
        let declared = parsed(&checkout("verification/kani/expected.json"));
        let harness = string(&items(member(&declared, "compared"))[0]);
        let evidence = lane.path("evidence");
        let mut env = borrowed(&toolchain);
        env.extend([
            ("RUNNER_TEMP", lane.dir().as_os_str()),
            ("STUB_RUN", run.as_os_str()),
            ("STUB_RUN_KILL", OsStr::new(killed)),
        ]);
        let root = tools_in(private_top(&lane));
        let words = ["kani-compare", harness.as_str()];
        let step = kani_lane(&lane, &root, &words, &env);
        assert_eq!(step.code, Some(1), "{killed}: {}", step.stderr);
        assert_eq!(
            (
                read_file(&evidence.join("compare-without.exit")).as_str(),
                read_file(&evidence.join("compare-without.end")).as_str()
            ),
            ("137\n", end),
            "{killed}"
        );
        assert_eq!(
            names(&evidence, "compare-with.", ""),
            Vec::<String>::new(),
            "{killed}: the lane started the second arm behind 137"
        );
        assert_eq!(
            read_file(&evidence.join("exit.txt")),
            "2\n",
            "{killed}: the judge runs behind the stop"
        );
        let said: Vec<_> = step
            .stdout
            .lines()
            .filter(|said| said.starts_with("compare-without ended with 137"))
            .collect();
        assert_eq!(said, [line], "{killed}: {}", step.stdout);
    }
}

#[test]
fn the_kani_lane_clears_every_target_scoped_cargo_override() {
    let lane = Lane::new();
    let toolchain = kani_toolchain(&lane);
    let ambient = [
        ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS", "--cfg x"),
        (
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER",
            "/elsewhere/ld",
        ),
        (
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER",
            "/elsewhere/run",
        ),
        ("CARGO_TARGET_DIR", "/elsewhere/target"),
        ("RUSTFLAGS", "--cfg x"),
        ("CARGO_ENCODED_RUSTFLAGS", "--cfg\x1fx"),
        ("CARGO_BUILD_RUSTFLAGS", "--cfg x"),
        ("CARGO_BUILD_TARGET", "aarch64-unknown-linux-gnu"),
        ("RUSTC_WRAPPER", "sccache"),
        ("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false"),
        ("CARGO_ALIAS_KANI", "run --bin fake"),
        ("CARGO_RESOLVER_LOCKFILE_PATH", "/elsewhere/Cargo.lock"),
        ("CARGO_HOST_RUSTFLAGS", "--cfg x"),
        ("CARGO_HOST_LINKER", "/elsewhere/ld"),
        ("CARGO_HOST_RUNNER", "/elsewhere/run"),
        ("CARGO_UNSTABLE_HOST_CONFIG", "true"),
        ("CARGO_UNSTABLE_TARGET_APPLIES_TO_HOST", "true"),
        ("CARGO_BUILD_BUILD_DIR", "/elsewhere/build"),
        ("CARGO_BUILD_TARGET_DIR", "/elsewhere/target"),
    ];
    let run = run_file(&lane, "listed\n");
    let dump = lane.path("cargo-env-dump.txt");
    let mut env = borrowed(&toolchain);
    env.extend(
        ambient
            .iter()
            .map(|(name, value)| (*name, OsStr::new(*value))),
    );
    env.extend([
        ("RUNNER_TEMP", lane.dir().as_os_str()),
        ("STUB_RUN", run.as_os_str()),
        ("STUB_ENV_DUMP", dump.as_os_str()),
    ]);
    let step = kani_lane(&lane, &tools_in(private_top(&lane)), &["kani", "pr"], &env);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(
        !step.stderr.contains("survived clearing") && !step.stdout.contains("survived clearing"),
        "{}{}",
        step.stdout,
        step.stderr
    );
    let received = env_dump(&dump);
    let target = fs::canonicalize(lane.dir())
        .expect("the lane's directory resolves")
        .join("kani-target");
    assert_eq!(
        received.get("CARGO_TARGET_DIR").map(String::as_str),
        Some(target.to_str().expect("the scratch path is UTF-8"))
    );
    let survived: Vec<(&String, &String)> = received
        .iter()
        .filter(|(name, _)| *name != "CARGO_TARGET_DIR")
        .filter(|(name, _)| {
            ambient.iter().any(|(set, _)| set == name)
                || [
                    "RUSTC",
                    "CARGO_TARGET_",
                    "CARGO_PROFILE_",
                    "CARGO_BUILD_RUSTC",
                    "CARGO_ALIAS_",
                    "CARGO_HOST_",
                    "CARGO_UNSTABLE_",
                ]
                .iter()
                .any(|prefix| name.starts_with(prefix))
        })
        .collect();
    assert_eq!(survived, Vec::<(&String, &String)>::new());
}

#[test]
fn a_token_and_a_credentialed_proxy_of_the_merged_configuration_reach_no_kani_evidence() {
    let lane = Lane::new();
    let env = kani_toolchain(&lane);
    let run = run_file(&lane, "listed\n");
    let (config, note) = (planted_config(), planted_note());
    let mut env = borrowed(&env);
    env.extend([
        ("STUB_RUN", run.as_os_str()),
        ("STUB_CARGO_CONFIG", OsStr::new(&config)),
        ("STUB_CARGO_NOTE", OsStr::new(&note)),
    ]);
    let step = kani_lane(&lane, &tools_in(private_top(&lane)), &["kani", "pr"], &env);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert_eq!(
        lane.read("evidence/failure.txt"),
        "cargo kani --lib list wrote no kani-list.json\n"
    );
    assert_eq!(lane.read("evidence/cargo-config.json"), PLANTED_RECORD);
    assert_eq!(holding(&lane.path("evidence"), WORD), Vec::<PathBuf>::new());
    assert!(!step.stdout.contains(WORD), "{}", step.stdout);
    assert!(!step.stderr.contains(WORD), "{}", step.stderr);
}

#[test]
fn the_kani_lane_refuses_an_evidence_path_that_is_a_link_or_holds_a_parent_step() {
    let lane = Lane::new();
    let env = kani_toolchain(&lane);
    let run = run_file(&lane, "listed\n");
    let top = tools_in(private_top(&lane));
    archive_kept(&lane, "kani", |evidence| {
        let mut env = borrowed(&env);
        env.extend([("STUB_RUN", run.as_os_str()), ("EVIDENCE", evidence)]);
        kani_lane(&lane, &top, &["kani", "pr"], &env)
    });
}

/// The lane starts the launcher and each batch in its starting directory and reads the Cargo
/// configuration and the listing in `crates/kestrike`. The lane starts in a link, so the home a
/// relative `CARGO_HOME` is anchored to is the physical one.
#[test]
fn the_kani_lane_gives_every_start_of_the_launcher_and_of_cargo_one_cargo_home() {
    let fixture = fixture::BatchLane::new();
    let log = fixture.recording();
    let (link, physical) = linked_start(&fixture.lane, &fixture.top);
    let places = [
        ("launcher", physical.clone()),
        ("cargo", physical.clone()),
        ("cargo", physical.join("crates/kestrike")),
    ];
    for (given, read) in home_rows(&fixture.lane, &physical) {
        let row = format!("CARGO_HOME={given:?}");
        cleared(&log);
        let step = fixture.run_at(&link, "pr", &[("CARGO_HOME", &given)]);
        assert_eq!(step.code, Some(0), "{row}: {step:?}");
        assert_eq!(fixture.ran(), fixture.pr, "{row}: the batches that ran");
        assert_one_home(&log, &places, &read, &row);
    }
}

#[test]
fn the_kani_lane_refuses_a_relative_cargo_home_where_its_starting_directory_does_not_resolve() {
    assert_unresolved_start_refused(&Lane::new(), &["kani", "pr"]);
}

/// Bash passes dotted names to child processes. `${!CARGO_HOST_@}` and `${!CARGO_UNSTABLE_@}` expand
/// only to shell identifiers, so the dotted entries survive `unset`.
#[test]
fn the_kani_lane_refuses_a_host_or_unstable_override_that_its_unset_leaves_in_the_environment() {
    use std::os::unix::ffi::OsStrExt;
    let rows: [(&str, &[u8]); 3] = [
        ("CARGO_HOST_A.B", b"1"),
        ("CARGO_UNSTABLE_A.B", b"1"),
        ("CARGO_UNSTABLE_A.B", b"\xff"),
    ];
    for (name, value) in rows {
        let lane = Lane::new();
        let toolchain = kani_toolchain(&lane);
        let run = run_file(&lane, "listed\n");
        let calls = lane.path("cargo-calls.txt");
        let mut env = borrowed(&toolchain);
        env.extend([
            (name, OsStr::from_bytes(value)),
            ("LC_ALL", OsStr::new("C.UTF-8")),
            ("RUNNER_TEMP", lane.dir().as_os_str()),
            ("STUB_RUN", run.as_os_str()),
            ("STUB_ENV", calls.as_os_str()),
        ]);
        let step = kani_lane(&lane, &tools_in(private_top(&lane)), &["kani", "pr"], &env);
        assert_eq!(step.code, Some(1), "{name}: {}", step.stderr);
        assert_eq!(
            lane.read("evidence/failure.txt"),
            format!(
                "ambient compiler, flag, target, profile or lock file overrides survived clearing: \
                 {name} \n"
            ),
        );
        assert!(!calls.exists(), "{name}: {}", read_file(&calls));
    }
}

#[test]
fn the_kani_lane_ends_at_a_grep_that_exits_2_on_its_survivor_read() {
    let lane = Lane::new();
    executable(
        &lane.bin().join("grep"),
        "#!/bin/bash\ncase \" $* \" in\n  *\" -zaE \"*) cat > /dev/null; exit 2 ;;\nesac\n\
         PATH=${PATH#*:} exec grep \"$@\"\n",
    );
    let toolchain = kani_toolchain(&lane);
    let run = run_file(&lane, "listed\n");
    let calls = lane.path("cargo-calls.txt");
    let mut env = borrowed(&toolchain);
    env.extend([
        ("CARGO_UNSTABLE_A.B", OsStr::new("1")),
        ("RUNNER_TEMP", lane.dir().as_os_str()),
        ("STUB_RUN", run.as_os_str()),
        ("STUB_ENV", calls.as_os_str()),
    ]);
    let step = kani_lane(&lane, &tools_in(private_top(&lane)), &["kani", "pr"], &env);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert_eq!(
        lane.read("evidence/failure.txt"),
        "the lane could not read its environment for the check of the overrides that survive \
         clearing\n"
    );
    assert!(!calls.exists(), "{}", read_file(&calls));
}

/// The stand-in Cargo prints a configuration that sets `build.rustflags`. The lane records it,
/// starts no `cargo kani list` and no batch, and ends with the judgment's refusal beside its
/// report and receipt. With an empty configuration the lane starts `cargo kani list`.
#[test]
fn a_recorded_configuration_that_shapes_the_build_reaches_the_judgment_ahead_of_the_listing() {
    for (config, entry) in [
        (
            r#"{"build":{"rustflags":["--cfg","x"]}}"#,
            Some("build.rustflags"),
        ),
        (
            r#"{"build":{"dep-info-basedir":"/elsewhere"}}"#,
            Some("build.dep-info-basedir"),
        ),
        ("{}", None),
    ] {
        let listed = entry.is_none();
        let lane = Lane::new();
        let toolchain = kani_toolchain(&lane);
        let run = run_file(&lane, "listed\n");
        let calls = lane.path("cargo-calls.txt");
        let mut env = borrowed(&toolchain);
        env.extend([
            ("RUNNER_TEMP", lane.dir().as_os_str()),
            ("STUB_RUN", run.as_os_str()),
            ("STUB_ENV", calls.as_os_str()),
            ("STUB_CARGO_CONFIG", OsStr::new(config)),
        ]);
        let step = kani_lane(&lane, &tools_in(private_top(&lane)), &["kani", "pr"], &env);
        assert_eq!(step.code, Some(1), "{config}: {}", step.stderr);
        let started = read_file(&calls);
        assert!(started.contains(" config get "), "{config}: {started}");
        assert_eq!(
            started.contains(" kani --lib list "),
            listed,
            "{config}: {started}"
        );
        assert!(
            !started.contains(" kani -p kestrike "),
            "{config}: {started}"
        );
        let failure = lane.read("evidence/failure.txt");
        let Some(entry) = entry else {
            assert_eq!(failure, "cargo kani --lib list wrote no kani-list.json\n");
            assert_eq!(lane.read("evidence/config.txt"), "", "{config}");
            continue;
        };
        assert!(
            failure.starts_with("the Kani judgment refused: "),
            "{config}: {failure}"
        );
        assert!(
            lane.read("evidence/config.txt")
                .contains(&format!("the cargo configuration sets {entry}")),
            "{config}"
        );
        for record in ["report.json", "receipt.json"] {
            assert!(
                lane.path("evidence").join(record).is_file(),
                "{config}: {record}"
            );
        }
    }
}
