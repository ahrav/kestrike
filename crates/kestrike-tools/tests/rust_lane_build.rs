#![cfg(target_os = "linux")]
//! Cases of the workspace lane's build steps, listings, build record and suite runner. Most cut
//! their lines out of `scripts/rust-lane.sh` and run them in a [`Lane`] over a stand-in Cargo that
//! is a shell file; the whitespace case runs the whole lane and then the pinned stable's Cargo.
//! The cases whose lines start the tool `peak-rss` through the launcher take its build from
//! [`tool::host`] and skip with its line where the pinned toolchain is missing.

use std::fs::{self, File, FileTimes};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use crate::fis_support::absent;
use crate::locale_support::turkish;
use crate::pre_push_checks::push::{Run, top};
use crate::restart::{bounded, executable, shell_word};
use crate::rust_lane::suite::{RUSTC, body, first, made};
use crate::rust_lane::tool;
use crate::rust_lane::{LIMIT, Lane};
use crate::rust_lane_deadline::{PAIR, await_untracked, cut, lane_script, tracked};
use crate::rust_lane_workflows::workflow::workflow_jobs;
use kestrike_tools::json::{self, Text, Value};

/// The seconds one minute of a deadline lasts in the listing lane's cut lines, so the listing
/// cases wait seconds where the lane waits minutes.
const LISTING_MINUTE: u64 = 10;

type Case<'a> = (&'a str, Vec<(&'a str, String)>, Vec<(String, bool)>);

/// The three listings `same_features` asks of Cargo ahead of the build steps: the whole selection,
/// then `build-library`'s and `build-tools-library`'s.
const FEATURES: [&str; 3] = [
    "tree --locked --workspace --prefix none --format {p} [{f}]",
    "tree --locked --workspace --prefix none --format {p} [{f}] --exclude campaign-supervisor --exclude \
     kept-threads --exclude kestrike-aws --exclude kestrike-c --exclude kestrike-tools --exclude sim-host \
     --exclude source-anchors --exclude spdk-sys --exclude unit-test-attribute",
    "tree --locked --workspace --prefix none --format {p} [{f}] --exclude campaign-supervisor --exclude \
     kept-threads --exclude kestrike-aws --exclude kestrike-c --exclude sim-host --exclude spdk-sys \
     --exclude unit-test-attribute",
];

const BUILDS: [&str; 8] = [
    "test --locked --workspace --no-run --test sim_worker",
    "test --locked --workspace --no-run --test net_unit",
    "test --locked --workspace --no-run --test failover_unit",
    "test --locked --workspace --no-run --test storage_unit",
    "test --locked --workspace --no-run --test cell_unit",
    "test --locked --workspace --no-run --lib --exclude campaign-supervisor --exclude kept-threads \
     --exclude kestrike-aws --exclude kestrike-c --exclude kestrike-tools --exclude sim-host \
     --exclude source-anchors --exclude spdk-sys --exclude unit-test-attribute",
    "test --locked --workspace --no-run --lib --exclude campaign-supervisor --exclude kept-threads \
     --exclude kestrike-aws --exclude kestrike-c --exclude sim-host --exclude spdk-sys \
     --exclude unit-test-attribute",
    "test --locked --workspace --no-run --message-format=json-render-diagnostics",
];

fn bash(lane: &Lane, program: &str) -> Command {
    let mut command = lane.command("bash");
    command.args(["-c", program]);
    command
}

#[test]
fn the_compiler_bound_fails_a_build_step_on_two_jobs_and_states_its_figure_on_another_count() {
    if tool::host().is_none() {
        return;
    }
    let script = lane_script();
    let bound = body(&script, "compiler_bound");
    let mib: u64 = first(r"(?m)^COMPILER_PEAK_MIB=(\d+)$", &script)[1]
        .parse()
        .expect("the bound is a count");
    assert!(
        mib < 24 << 10,
        "the bound stands under the memory maximum of 24 GiB that a build runner of this lane gives its service"
    );
    let at = mib << 10;
    let remedy_line = first(r#"(?m)^COMPILER_REMEDY="([^"\n]+)"$"#, &script);
    for named in [
        "the compile of Kestrike's whole module tree to shrink",
        "test support",
        "each target of the tree compiles again",
    ] {
        assert!(
            remedy_line[1].contains(named),
            "the remedy names {named}: {}",
            &remedy_line[1]
        );
    }
    let remedy = format!("; {}", &remedy_line[1]);
    let remedy_line = remedy_line[0].to_owned();
    let row = |kib: u64| format!("cargo\texit 0\t{kib}\n");
    let said = |step: &str, figure: u64, word: &str| {
        format!(
            "the largest process of the {step} step, cargo (exit 0) peaked at {figure} MiB resident, {word} its bound of {mib} MiB"
        )
    };
    let no_row =
        "no peak resident memory recorded for a test process named cargo in second-peak.txt"
            .to_owned();
    // Each case gives a name, the records of the steps that have one, and for each step the line
    // the check prints and whether it fails; a missing record's line ends with the system's reason.
    let cases: [Case<'_>; 4] = [
        (
            "at the bound",
            vec![("first", row(at >> 1)), ("second", row(at))],
            vec![
                (said("first", mib >> 1, "within"), false),
                (said("second", mib, "within"), false),
            ],
        ),
        (
            "one KiB over the bound",
            vec![("first", row(at + 1)), ("second", row(at))],
            vec![
                (said("first", mib + 1, "above"), true),
                (said("second", mib, "within"), false),
            ],
        ),
        (
            "a record with no row of Cargo",
            vec![
                ("first", row(at)),
                ("second", "rustc\texit 0\t1024\n".to_owned()),
            ],
            vec![(said("first", mib, "within"), false), (no_row, true)],
        ),
        (
            "no record",
            vec![("first", row(at))],
            vec![
                (said("first", mib, "within"), false),
                ("no peak resident memory recorded: ".to_owned(), true),
            ],
        ),
    ];
    let lane = Lane::new();
    let mut count = 0;
    for jobs in [Some("2"), Some("8"), None] {
        for (name, records, lines) in &cases {
            count += 1;
            let evidence = lane.path(&format!("evidence-{count}"));
            made(&evidence);
            for (step, record) in records {
                fs::write(evidence.join(format!("{step}-peak.txt")), record)
                    .expect("the record is written");
            }
            let program = format!(
                "fail() {{ echo \"$1\"; exit 1; }}\nsummary() {{ echo \"summary: ${{1#- }}\"; }}\n\
                 EVIDENCE={}\nCOMPILER_PEAK_MIB={mib}\n{remedy_line}\ncompiler_bound() {{{bound}\n}}\ncompiler_bound first second\n",
                shell_word(&evidence)
            );
            let mut command = bash(&lane, &program);
            command.current_dir(top()).env_remove("CARGO_BUILD_JOBS");
            if let Some(jobs) = jobs {
                command.env("CARGO_BUILD_JOBS", jobs);
            }
            let judged = lane.run(command);
            let shown = format!("{name} on {jobs:?}: {}", judged.stdout);
            let failed = jobs == Some("2") && lines.iter().any(|(_, fails)| *fails);
            let read = match lines.iter().position(|(_, fails)| *fails) {
                Some(at) if failed => &lines[..=at],
                _ => &lines[..],
            };
            let ran = format!(
                "; the bound is judged on two Cargo jobs, and this build ran on {}",
                jobs.unwrap_or("a count Cargo chose")
            );
            assert_eq!(
                (judged.code, judged.stderr.as_str()),
                (Some(i32::from(failed)), ""),
                "{shown}"
            );
            let printed: Vec<&str> = judged.stdout.lines().collect();
            let logged: Vec<&str> = printed
                .iter()
                .copied()
                .filter(|line| !line.starts_with("summary: "))
                .collect();
            let summarized: Vec<String> = printed
                .iter()
                .filter(|line| line.starts_with("summary: "))
                .map(|line| (*line).to_owned())
                .collect();
            // A step the lane passes prints its line in its output and in its summary; a step it
            // fails prints its line once, through `fail`.
            let shown_lines = if failed {
                &logged[..logged.len() - 1]
            } else {
                &logged[..]
            };
            let expected: Vec<String> = shown_lines
                .iter()
                .map(|line| format!("summary: {line}"))
                .collect();
            assert_eq!(expected, summarized, "{shown}");
            assert_eq!(logged.len(), read.len(), "{shown}");
            for (line, (expected, fails)) in logged.iter().zip(read) {
                assert!(line.starts_with(expected.as_str()), "{shown}");
                assert_eq!(line.ends_with(&ran), *fails && jobs != Some("2"), "{shown}");
                let stated = line.strip_suffix(&ran).unwrap_or(line);
                let above = expected.contains(" above its bound of ");
                assert_eq!(
                    stated.ends_with(&remedy),
                    above && jobs == Some("2"),
                    "{shown}"
                );
                if !expected.ends_with(": ") {
                    assert_eq!(
                        stated.strip_suffix(&remedy).unwrap_or(stated),
                        expected,
                        "{shown}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_build_step_that_fails_states_its_peak_and_its_remedy_ahead_of_the_lane_s_failure() {
    if tool::host().is_none() {
        return;
    }
    let script = lane_script();
    let (bound, step) = (body(&script, "compiler_bound"), body(&script, "step"));
    let mib: u64 = first(r"(?m)^COMPILER_PEAK_MIB=(\d+)$", &script)[1]
        .parse()
        .expect("the bound is a count");
    let at = mib << 10;
    let remedy_line = first(r#"(?m)^COMPILER_REMEDY="([^"\n]+)"$"#, &script);
    let remedy = format!("; {}", &remedy_line[1]);
    let said = |end: &str, figure: u64, word: &str| {
        format!(
            "the largest process of the build-net step, cargo ({end}) peaked at {figure} MiB resident, {word} its bound of {mib} MiB"
        )
    };
    let other = "; the bound is judged on two Cargo jobs, and this build ran on 8";
    let cases: [(&str, Option<String>, &str, Option<String>); 6] = [
        (
            "build-net-peak.txt",
            Some(format!("cargo\texit 101\t{}\n", at + 1)),
            "2",
            Some(format!("{}{remedy}", said("exit 101", mib + 1, "above"))),
        ),
        (
            "build-net-peak.txt",
            Some(format!("cargo\tsignal 9\t{}\n", at + 1)),
            "2",
            Some(format!("{}{remedy}", said("signal 9", mib + 1, "above"))),
        ),
        (
            "build-net-peak.txt",
            Some(format!("cargo\texit 101\t{at}\n")),
            "2",
            Some(said("exit 101", mib, "within")),
        ),
        (
            "build-net-peak.txt",
            None,
            "2",
            Some("no peak resident memory recorded: No such file or directory: ".to_owned()),
        ),
        (
            "build-net-peak.txt",
            Some(format!("cargo\texit 101\t{}\n", at + 1)),
            "8",
            Some(format!("{}{other}", said("exit 101", mib + 1, "above"))),
        ),
        (
            "other-peak.txt",
            Some(format!("cargo\texit 101\t{}\n", at + 1)),
            "2",
            None,
        ),
    ];
    let lane = Lane::new();
    for (count, (record, row, jobs, verdict)) in cases.into_iter().enumerate() {
        let evidence = lane.path(&format!("evidence-{count}"));
        made(&evidence);
        let written = row.map_or_else(String::new, |row| {
            format!(
                "printf %s {} > \"$PEAK_RSS_RECORD\"; ",
                shell_word(row.as_ref())
            )
        });
        let build = format!("{written}echo 'error: the unit does not compile'; exit 101");
        let program = format!(
            "fail() {{ echo \"$1\"; exit 1; }}\nsummary() {{ echo \"summary: ${{1#- }}\"; }}\n\
             EVIDENCE={}\nCOMPILER_PEAK_MIB={mib}\n{}\ncompiler_bound() {{{bound}\n}}\nstep() {{{step}\n}}\n\
             step build-net env PEAK_RSS_RECORD=\"$EVIDENCE/{record}\" bash -c {}\necho behind the step\n",
            shell_word(&evidence),
            &remedy_line[0],
            shell_word(build.as_ref()),
        );
        let mut command = bash(&lane, &program);
        command.current_dir(top()).env("CARGO_BUILD_JOBS", jobs);
        let judged = lane.run(command);
        let shown = format!("case {count}: {judged:?}");
        let mut lines = judged.stdout.lines();
        let took = lines.next().unwrap_or_default();
        assert!(
            took.starts_with("build-net took ") && took.ends_with(" s"),
            "{shown}"
        );
        assert_eq!(
            lines.next(),
            Some("error: the unit does not compile"),
            "{shown}"
        );
        if let Some(verdict) = verdict {
            let stated = lines.next().unwrap_or_default();
            match verdict.strip_suffix(": ") {
                Some(_) => assert!(stated.starts_with(&verdict), "{shown}"),
                None => assert_eq!(stated, verdict, "{shown}"),
            }
        }
        assert_eq!(
            (
                lines.next(),
                lines.next(),
                judged.code,
                judged.stderr.as_str()
            ),
            (
                Some("build-net failed; see build-net.txt in the evidence"),
                None,
                Some(1),
                ""
            ),
            "{shown}"
        );
    }
}

#[test]
fn a_build_step_that_fails_states_its_failure_where_the_peak_s_check_does_not_answer() {
    let script = lane_script();
    let (bound, step) = (body(&script, "compiler_bound"), body(&script, "step"));
    assert_eq!(bound.matches("limited=(timeout 30s)").count(), 1, "{bound}");
    let lane = Lane::new();
    let (root, evidence) = (lane.path("root"), lane.path("evidence"));
    made(&root.join("scripts"));
    made(&evidence);
    executable(&root.join("scripts/tool.sh"), "#!/bin/sh\nexec sleep 600\n");
    let program = format!(
        "fail() {{ echo \"$1\"; exit 1; }}\nsummary() {{ echo \"summary: ${{1#- }}\"; }}\n\
         EVIDENCE={}\nCOMPILER_PEAK_MIB=1\nCOMPILER_REMEDY=remedy\ncompiler_bound() {{{bound}\n}}\nstep() {{{step}\n}}\n\
         step build-net env PEAK_RSS_RECORD=\"$EVIDENCE/build-net-peak.txt\" false\n",
        shell_word(&evidence),
    );
    let mut command = bash(&lane, &program);
    command.current_dir(&root).env("CARGO_BUILD_JOBS", "2");
    let began = Instant::now();
    let judged = lane.run_within(command, Duration::from_secs(300));
    let lines: Vec<&str> = judged.stdout.lines().collect();
    assert_eq!(
        (&lines[1..], judged.code),
        (
            &[
                "the peak record of the build-net step gave no verdict inside 30 s",
                "build-net failed; see build-net.txt in the evidence"
            ][..],
            Some(1)
        ),
        "{judged:?}"
    );
    assert!(began.elapsed() >= Duration::from_secs(30), "{judged:?}");
}

/// The stand-in Cargo of the feature comparison: a `tree` call prints the file `part` of
/// `$FEATURES_STATE` where its words hold `--exclude` and the file `whole` elsewhere, and exits
/// with the count in the file `exit`.
const FEATURES_CARGO: &str = r#"#!/usr/bin/env bash
[ "$2" = tree ] || { echo "unexpected cargo $*" >&2; exit 97; }
case " $* " in
  *" --exclude "*) cat "$FEATURES_STATE/part" ;;
  *) cat "$FEATURES_STATE/whole" ;;
esac
exit "$(cat "$FEATURES_STATE/exit")"
"#;

/// `features_program` is the lane's `same_features` and the functions it calls, cut from the lane
/// script and set up as the lane sets them up, then `lines`.
fn features_program(lines: &str) -> String {
    let cut = cut(
        &lane_script(),
        &[
            "on_signal",
            "deadline",
            "fail",
            "summary",
            "step",
            "same_features",
        ],
    );
    format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\nSTABLE_CARGO=(cargo \"+$STABLE\")\nCHILD= STARTING= LAUNCHER=$PWD/scripts/tool.sh\n\
         {cut}trap on_signal TERM INT\n{lines}"
    )
}

/// `fresh` creates the file `path` with `text`. It panics where `path` exists or cannot be
/// written.
fn fresh(path: &Path, text: &str) {
    File::create_new(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// The lane's sentence for a selection whose packages `differ` from those of `test --workspace`.
fn other_features(step: &str, listing: &str, differ: &str) -> String {
    format!(
        "the selection of {step} gives these packages other features than `test --workspace`: {differ}; see \
         {step}-{listing}.txt in the evidence, and name the features in a member the step keeps, or change the \
         members it excludes\n"
    )
}

#[test]
fn a_selection_that_gives_a_package_other_features_fails_the_lane_with_the_package() {
    if tool::host().is_none() {
        return;
    }
    let program = features_program(
        "same_features workspace\nsame_features build-library --exclude member\necho reached\n",
    );
    let lane = Lane::new();
    executable(&lane.bin().join("cargo"), FEATURES_CARGO);
    let whole = "a v1 [x]\nb v2 (/checkout/b) [y,z]\n\nb v2 (/checkout/b) [y,z] (*)\nc v3 (proc-macro) []\n";
    let waiting = "    Blocking waiting for file lock on package cache\n";
    let no_package = "the listing of build-library's selection is not compared with the whole selection's: the listing names no package; see build-library-features.txt in the evidence\n";
    let rows: [(&str, &str, &str, &str, Option<String>); 7] = [
        (
            "the selection's packages are packages of the whole, a repeated one too",
            whole,
            "b v2 (/checkout/b) [y,z] (*)\n\na v1 [x]\na v1 [x]\nc v3 (proc-macro) []\n",
            "0",
            None,
        ),
        (
            "a line of Cargo's own in the selection's listing alone",
            whole,
            &format!("{waiting}a v1 [x]\n"),
            "0",
            None,
        ),
        (
            "two packages with other features, each named once",
            whole,
            "a v1 [x]\nb v2 (/checkout/b) [y]\nb v2 (/checkout/b) [y] (*)\nc v3 []\n",
            "0",
            Some(other_features(
                "build-library",
                "features",
                "b v2 (/checkout/b) [y]; c v3 []",
            )),
        ),
        (
            "a listing with no line",
            whole,
            "",
            "0",
            Some(no_package.to_owned()),
        ),
        (
            "a listing with no package's line",
            whole,
            &format!("\n{waiting}\n"),
            "0",
            Some(no_package.to_owned()),
        ),
        (
            "a whole listing with no line",
            "",
            "a v1 [x]\n",
            "0",
            Some(other_features("build-library", "features", "a v1 [x]")),
        ),
        (
            "a listing Cargo fails",
            whole,
            "a v1 [x]\n",
            "101",
            Some(
                "workspace-features failed; see workspace-features.txt in the evidence\n"
                    .to_owned(),
            ),
        ),
    ];
    for (at, (case, whole, part, exit, refused)) in rows.into_iter().enumerate() {
        let state = lane.path(&format!("state-{at}"));
        made(&state);
        fresh(&state.join("whole"), whole);
        fresh(&state.join("part"), part);
        fresh(&state.join("exit"), exit);
        let evidence = lane.path(&format!("evidence-{at}"));
        let mut command = bash(&lane, &program);
        command
            .current_dir(top())
            .envs(tool::homes())
            .env("RUSTUP_AUTO_INSTALL", "0")
            .env("FEATURES_STATE", &state)
            .env("EVIDENCE", &evidence)
            .env(
                "GITHUB_STEP_SUMMARY",
                lane.path(&format!("summary-{at}.md")),
            );
        let ran = lane.run(command);
        let shown = format!("{case}: {}{}", ran.stdout, ran.stderr);
        let failure = evidence.join("failure.txt");
        match refused {
            None => {
                assert_eq!(ran.code, Some(0), "{shown}");
                assert!(ran.stdout.ends_with("\nreached\n"), "{shown}");
                assert!(absent(&failure), "{shown}");
                for listing in ["features", "target-features"] {
                    assert_eq!(
                        lane.read(&format!("evidence-{at}/workspace-{listing}.txt")),
                        whole,
                        "{shown}"
                    );
                    assert_eq!(
                        lane.read(&format!("evidence-{at}/build-library-{listing}.txt")),
                        part,
                        "{shown}"
                    );
                }
            }
            Some(reason) => {
                assert_eq!(ran.code, Some(1), "{shown}");
                assert!(!ran.stdout.contains("reached"), "{shown}");
                assert_eq!(lane.read_path(&failure), reason, "{shown}");
                assert!(
                    absent(&evidence.join("build-library-target-features.txt")),
                    "the lane stops at the first listing that fails: {shown}"
                );
            }
        }
    }
}

/// `pinned_cargo` is the `cargo` of the test process's `PATH` and the host target that
/// `rustc -vV` names, where the pinned `stable` answers through that `PATH`. Elsewhere it prints
/// the skip's line with `what` and returns `None`.
fn pinned_cargo(stable: &str, what: &str) -> Option<(PathBuf, String)> {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let cargo = std::env::split_paths(&path)
        .map(|directory| directory.join("cargo"))
        .find(|found| found.is_file() && executable_by_user(found));
    let mut probe = Command::new("rustc");
    probe
        .arg("-vV")
        .env("RUSTUP_TOOLCHAIN", stable)
        .env("RUSTUP_AUTO_INSTALL", "0");
    let probed = cargo
        .as_ref()
        .map(|_| bounded(probe, Duration::from_secs(60)));
    let release = format!("\nrelease: {stable}\n");
    match (cargo, probed) {
        (Some(cargo), Some(probed))
            if probed.status.success()
                && String::from_utf8_lossy(&probed.stdout).contains(&release) =>
        {
            let text = String::from_utf8_lossy(&probed.stdout).into_owned();
            Some((cargo, first(r"(?m)^host: (\S+)$", &text)[1].to_owned()))
        }
        _ => {
            println!("skipped: no cargo and rustc {stable} on PATH; {what}");
            None
        }
    }
}

fn pinned_stable() -> String {
    let workflow = fs::read_to_string(top().join(".github/workflows/agent-checks.yml"))
        .expect("the workflow reads");
    first(r#"(?m)^  STABLE: "([^"\n]+)"$"#, &workflow)[1].to_owned()
}

/// `compared` runs `lines` behind the lane's `same_features` in `directory`. The `cargo` and the
/// `rustc` of the lane's `PATH` start `cargo` and the `rustc` beside it, so the pinned stable's
/// Cargo asks its own compiler for the host.
fn compared(
    lane: &Lane,
    (stable, cargo): (&str, &Path),
    directory: &Path,
    name: &str,
    lines: &str,
) -> Run {
    if absent(&lane.path("pinned")) {
        fresh(&lane.path("pinned"), "");
        for program in [cargo.to_owned(), cargo.with_file_name("rustc")] {
            let stand_in = lane
                .bin()
                .join(program.file_name().expect("a program has a name"));
            executable(
                &stand_in,
                &format!(
                    "#!/usr/bin/env bash\nexec {} \"$@\"\n",
                    shell_word(&program)
                ),
            );
        }
    }
    let launcher = directory.join("scripts/tool.sh");
    if absent(&launcher) {
        made(&directory.join("scripts"));
        symlink(top().join("scripts/tool.sh"), &launcher).expect("the launcher is linked");
    }
    let mut command = bash(lane, &features_program(lines));
    command
        .current_dir(directory)
        .envs(tool::homes())
        .env("STABLE", stable)
        .env("RUSTUP_AUTO_INSTALL", "0")
        .env("EVIDENCE", lane.path(name))
        .env("GITHUB_STEP_SUMMARY", lane.path(&format!("{name}.md")));
    lane.run(command)
}

/// `workspace_of` writes a workspace of three members and the package `shared` outside it under
/// `root`. The members `kernel` and `tools` take `shared` as a dev-dependency, `tools` with its
/// feature `process`, and `monitor` takes it with that feature where `aligned` holds.
fn workspace_of(root: &Path, aligned: bool) {
    made(root);
    fresh(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"kernel\", \"monitor\", \"tools\"]\nexclude = [\"shared\"]\nresolver = \"3\"\n",
    );
    let with =
        "\n[dev-dependencies]\nshared = { path = \"../shared\", features = [\"process\"] }\n";
    let built = format!("{with}\n[build-dependencies]\nshared = {{ path = \"../shared\" }}\n");
    let rows = [
        (
            "kernel",
            "\n[dev-dependencies]\nshared = { path = \"../shared\" }\n",
            true,
        ),
        ("monitor", if aligned { with } else { "" }, aligned),
        ("shared", "\n[features]\nprocess = []\n", false),
        ("tools", built.as_str(), true),
    ];
    let mut lock = "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\n\
                    version = 4\n"
        .to_owned();
    for (name, tables, depends) in rows {
        let package = root.join(name);
        made(&package);
        made(&package.join("src"));
        fresh(&package.join("src/lib.rs"), "");
        if name == "tools" {
            fresh(&package.join("build.rs"), "fn main() {}\n");
        }
        fresh(
            &package.join("Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n{tables}"
            ),
        );
        lock.push_str(&format!(
            "\n[[package]]\nname = \"{name}\"\nversion = \"0.0.0\"\n"
        ));
        if depends {
            lock.push_str("dependencies = [\n \"shared\",\n]\n");
        }
    }
    fresh(&root.join("Cargo.lock"), &lock);
}

#[test]
fn the_pinned_cargo_s_listings_fail_a_selection_whose_excluded_member_alone_enables_a_feature() {
    let stable = pinned_stable();
    let Some((cargo, _)) = pinned_cargo(
        &stable,
        "the case lists a fixture workspace with the pinned stable's Cargo",
    ) else {
        return;
    };
    if tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let lines =
        "same_features workspace\nsame_features build-library --exclude tools\necho reached\n";
    let drifted = lane.path("drifted");
    workspace_of(&drifted, false);
    let ran = compared(
        &lane,
        (&stable, &cargo),
        &drifted,
        "drifted-evidence",
        lines,
    );
    let shown = format!("{}{}", ran.stdout, ran.stderr);
    assert_eq!(ran.code, Some(1), "{shown}");
    let failure = lane.read("drifted-evidence/failure.txt");
    let package = r"shared v0\.0\.0 \([^)\n]*/drifted/shared\) \[\]";
    let differ = first(
        &format!(r"other features than `test --workspace`: ({package}); see "),
        &failure,
    )[1]
    .to_owned();
    assert_eq!(
        failure,
        other_features("build-library", "target-features", &differ),
        "{shown}"
    );
    let listed = |name: &str, features: &str| {
        let text = lane.read(&format!("drifted-evidence/{name}.txt"));
        regex::Regex::new(&format!(
            r"(?m)^shared v0\.0\.0 \([^)\n]*/drifted/shared\) \[{features}\]$"
        ))
        .expect("the pattern compiles")
        .is_match(&text)
    };
    for (name, with, without) in [
        ("workspace-features", true, true),
        ("workspace-target-features", true, false),
        ("build-library-features", false, true),
        ("build-library-target-features", false, true),
    ] {
        assert_eq!(listed(name, "process"), with, "{name} and `process`");
        assert_eq!(listed(name, ""), without, "{name} and no feature");
    }
    let aligned = lane.path("aligned");
    workspace_of(&aligned, true);
    let ran = compared(
        &lane,
        (&stable, &cargo),
        &aligned,
        "aligned-evidence",
        lines,
    );
    let shown = format!("{}{}", ran.stdout, ran.stderr);
    assert_eq!(ran.code, Some(0), "{shown}");
    assert!(ran.stdout.ends_with("\nreached\n"), "{shown}");
    for name in ["build-library-features", "build-library-target-features"] {
        let listed = lane.read(&format!("aligned-evidence/{name}.txt"));
        first(
            r"(?m)^shared v0\.0\.0 \([^)\n]*/aligned/shared\) \[process\]$",
            &listed,
        );
        assert!(
            !listed.contains("tools v0.0.0"),
            "{name} leaves the excluded member out: {listed}"
        );
    }
}

#[test]
fn each_build_step_that_excludes_members_selects_packages_with_the_workspace_s_features() {
    let stable = pinned_stable();
    let Some((cargo, _)) = pinned_cargo(
        &stable,
        "the case lists this checkout's selections with the pinned stable's Cargo",
    ) else {
        return;
    };
    if tool::host().is_none() {
        return;
    }
    let script = lane_script();
    let lines = first(
        r"(?s)\n(  library=\(.*?\n  same_features build-tools-library [^\n]*\n)",
        body(&script, "workspace"),
    )[1]
    .to_owned();
    assert_eq!(
        lines.matches("\n  same_features ").count(),
        3,
        "the lane compares the whole selection with each of the two that exclude members: {lines}"
    );
    let lane = Lane::new();
    let ran = compared(
        &lane,
        (&stable, &cargo),
        top(),
        "checkout-evidence",
        &format!("{lines}echo reached\n"),
    );
    let shown = format!("{}{}", ran.stdout, ran.stderr);
    assert_eq!(ran.code, Some(0), "{shown}");
    assert!(ran.stdout.ends_with("\nreached\n"), "{shown}");
    let member = |listing: &str, name: &str| {
        let text = lane.read(&format!("checkout-evidence/{listing}.txt"));
        regex::Regex::new(&format!(r"(?m)^{name} v\d[^\n]* \[[^\]\n]*\]$"))
            .expect("the pattern compiles")
            .is_match(&text)
    };
    for (selection, tools) in [
        ("workspace", true),
        ("build-library", false),
        ("build-tools-library", true),
    ] {
        for edges in ["features", "target-features"] {
            let listing = format!("{selection}-{edges}");
            assert!(
                member(&listing, "kestrike"),
                "{listing} lists the kernel crate"
            );
            assert_eq!(
                member(&listing, "kestrike-tools"),
                tools,
                "{listing} and the tools crate"
            );
        }
    }
}

fn feature_listings(script: &str) -> Vec<String> {
    let kinds = first(
        r"\n  for kind in ([a-z -]+); do\n",
        body(script, "same_features"),
    )[1]
    .to_owned();
    ["workspace", "build-library", "build-tools-library"]
        .iter()
        .flat_map(|selection| {
            kinds
                .split(' ')
                .map(move |kind| format!("{selection}-{kind}"))
        })
        .collect()
}

fn listing_limits(script: &str) -> (String, u64) {
    let lane = body(script, "workspace");
    let lines = first(
        r"(?s)\n  step clippy [^\n]*\n(.*?\n)  listings --cfg ordinary\n",
        lane,
    )[1]
    .to_owned();
    let minutes = first(r"(?m)^  LIST=\(deadline (\d+)m ", &lines)[1]
        .parse()
        .expect("the minutes are a count");
    (lines, minutes)
}

struct Listed {
    lane: Lane,
    ran: Run,
    calls: Vec<String>,
    spent: Duration,
}

impl Listed {
    fn evidence(&self, name: &str) -> String {
        self.lane.read(&format!("evidence/{name}"))
    }
}

/// `record` is the dependency file beside the library that the stand-in Cargo's messages name.
fn record(lane: &Lane) -> PathBuf {
    lane.path("deps/kestrike-0123abcd.d")
}

/// `messages` are the three artifact messages the stand-in Cargo prints under
/// `--message-format=json-render-diagnostics`: another crate's library, the kernel crate's library
/// built outside `cfg(test)` and a test build of that library.
fn messages(lane: &Lane) -> Vec<String> {
    let deps = lane.path("deps");
    let deps = deps.display();
    let file = |name: &str| json::line(&Value::String(Text::from(format!("{deps}/{name}"))));
    [("libc", false, "89ab"), ("kestrike", false, "0123abcd"), ("kestrike", true, "4567")]
        .iter()
        .map(|(name, test, digits)| {
            let (rlib, rmeta) = (
                file(&format!("lib{name}-{digits}.rlib")),
                file(&format!("lib{name}-{digits}.rmeta")),
            );
            format!(
                "{{\"reason\": \"compiler-artifact\", \"target\": {{\"name\": \"{name}\", \"kind\": [\"lib\"]}}, \
                 \"profile\": {{\"test\": {test}}}, \"filenames\": [{rlib}, {rmeta}]}}"
            )
        })
        .collect()
}

/// The first call of a selection, the words ahead of `--no-run` or `--`, sleeps `compile` seconds
/// and leaves a mark of the selection in `$state`, so a later call of the same selection skips the
/// sleep.
const LISTING_CARGO: &str = r#"printf '%s\n' "$*" >> "$state/calls"
if [ "$2" = tree ]; then
  echo "member v0.1.0 (/checkout/member) [default]"
  exit 0
fi
selection=()
for argument; do
  case $argument in --no-run | --) break ;; esac
  selection+=("$argument")
done
built=$state/built-$(printf '%s' "${selection[*]}" | sha256sum | cut -c1-16)
if [ ! -e "$built" ]; then
  echo "   Compiling member v0.1.0"
  sleep "$compile"
  touch "$built"
fi
case " $* " in *" --message-format=json-render-diagnostics "*) printf '%s\n' "${messages[@]}" ;; esac
echo "    Finished the test profile"
case " $* " in
  *" --no-run "*) exit 0 ;;
  *" -- --list --ignored "*) printf '\n0 tests, 0 benchmarks\n'; exit 0 ;;
  *" -- --list "*)
    while [ "$hang" = 1 ]; do sleep 0.1; done
    printf 'member::a_case: test\n\n1 test, 0 benchmarks\n'; exit 0 ;;
esac
echo "unexpected cargo $*" >&2; exit 97
"#;

/// `listing_lane` runs the lane's lines between its clippy step and its `listings`, then the lines
/// of `listings` ahead of the listing judge, all cut from the lane script and stripped of comment
/// lines, under the lane's stop handler with each minute of a deadline read as [`LISTING_MINUTE`]
/// seconds and `CARGO_BUILD_JOBS` at 2. The stand-in Cargo's first command of a selection, the
/// words ahead of `--no-run` or `--`, takes `compile` seconds and leaves the selection built; a
/// listing prints one case, a listing of the ignored cases none, and with `hang` a listing prints
/// nothing until it is stopped. The lines' shell writes its `SECONDS` to `seconds` at its end.
/// The lines start the tool `peak-rss` through the launcher in the step `tool` and the build
/// steps; `listing_lane` is `None` where [`tool::host`] skips.
fn listing_lane(compile: u64, hang: bool) -> Option<Listed> {
    tool::host()?;
    let script = lane_script();
    let (lines, _) = listing_limits(&script);
    let listed = first(
        r"(?s)\nlistings\(\) \{\n(.*?\n)  bash scripts/tool\.sh select-tests listing ",
        &script,
    )[1]
    .to_owned();
    let cut = cut(
        &script,
        &[
            "on_signal",
            "deadline",
            "fail",
            "summary",
            "step",
            "compiler_bound",
            "same_features",
        ],
    );
    let stripped: String = format!("{lines}{listed}")
        .split_inclusive('\n')
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    let minute = regex::Regex::new(r"\bdeadline (\d+)m ").expect("the pattern compiles");
    let replaced = minute.find_iter(&stripped).count();
    assert_eq!(
        replaced,
        stripped.matches("deadline ").count(),
        "every deadline of the cut lines is a count of minutes"
    );
    let scaled = minute.replace_all(&stripped, |found: &regex::Captures<'_>| {
        let minutes: u64 = found[1].parse().expect("the minutes are a count");
        format!("deadline {}s ", minutes * LISTING_MINUTE)
    });
    let bound = first(
        r#"(?m)^COMPILER_PEAK_MIB=\d+\nCOMPILER_REMEDY="[^"\n]+"$"#,
        &script,
    )[0]
    .to_owned();
    let program = format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\nSTABLE_CARGO=(cargo \"+$STABLE\")\n{bound}\nCHILD= STARTING= LAUNCHER=$PWD/scripts/tool.sh\n\
         trap 'echo \"$SECONDS\" > \"$EVIDENCE/../seconds\"' EXIT\n{cut}trap on_signal TERM INT\n{scaled}\
         printf \"%s\" \"$record\" > \"$EVIDENCE/given.txt\"\n"
    );
    let lane = Lane::new();
    let state = lane.path("stand-in");
    made(&state);
    let record = record(&lane);
    made(&lane.path("deps"));
    fs::write(&record, "the library's dependency file\n").expect("the record is written");
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    File::options()
        .write(true)
        .open(&record)
        .and_then(|file| file.set_times(FileTimes::new().set_accessed(time).set_modified(time)))
        .expect("the record's times are set");
    let quoted: Vec<String> = messages(&lane)
        .iter()
        .map(|message| shell_word(Path::new(message)))
        .collect();
    let cargo = format!(
        "#!/usr/bin/env bash\nstate={}\ncompile={compile}\nhang={}\nmessages=({})\n{LISTING_CARGO}",
        shell_word(&state),
        u8::from(hang),
        quoted.join(" "),
    );
    executable(&lane.bin().join("cargo"), &cargo);
    let mut command = bash(&lane, &program);
    command.current_dir(top()).env("CARGO_BUILD_JOBS", "2");
    let began = Instant::now();
    let ran = lane.run_within(command, Duration::from_secs(compile + 120));
    let spent = began.elapsed();
    let calls = fs::read_to_string(state.join("calls")).unwrap_or_default();
    let calls = calls.lines().map(str::to_owned).collect();
    Some(Listed {
        lane,
        ran,
        calls,
        spent,
    })
}

fn stable_calls(builds: &[&str], listings: &[&str]) -> Vec<String> {
    let listed = "tree --locked --workspace --prefix none --format {p} [{f}]";
    let features = FEATURES.iter().flat_map(|call| {
        let rest = call
            .strip_prefix(listed)
            .unwrap_or_else(|| panic!("{call:?} opens with the listing's words"));
        [
            (*call).to_owned(),
            format!("{listed} -e no-build,no-proc-macro{rest}"),
        ]
    });
    features
        .chain(builds.iter().chain(listings).map(|call| (*call).to_owned()))
        .map(|call| format!("+1.99.0 {call}"))
        .collect()
}

#[test]
fn a_build_longer_than_the_listing_s_deadline_passes_the_workspace_lane_s_listings() {
    let (_, minutes) = listing_limits(&lane_script());
    let Some(listed) = listing_lane(minutes * LISTING_MINUTE + 2, false) else {
        return;
    };
    let shown = format!("{}{}", listed.ran.stdout, listed.ran.stderr);
    assert_eq!(listed.ran.code, Some(0), "{shown}");
    let listings = [
        "test --locked --workspace -- --list",
        "test --locked --workspace -- --list --ignored",
    ];
    assert_eq!(listed.calls, stable_calls(&BUILDS, &listings));
    let finished = "    Finished the test profile\n";
    assert_eq!(
        listed.evidence("build-worker.txt"),
        format!("   Compiling member v0.1.0\n{finished}")
    );
    let lane = &listed.lane;
    let printed: String = messages(lane)
        .iter()
        .map(|message| format!("{message}\n"))
        .collect();
    let later: Vec<String> = [
        "build-net",
        "build-failover",
        "build-storage",
        "build-cell",
        "build-library",
        "build-tools-library",
        "build",
    ]
    .iter()
    .map(|step| listed.evidence(&format!("{step}.txt")))
    .collect();
    let expected = [
        finished.to_owned(),
        finished.to_owned(),
        finished.to_owned(),
        finished.to_owned(),
        finished.to_owned(),
        finished.to_owned(),
        format!("{printed}{finished}"),
    ];
    assert_eq!(later, expected);
    for name in feature_listings(&lane_script()) {
        assert_eq!(
            listed.evidence(&format!("{name}.txt")),
            "member v0.1.0 (/checkout/member) [default]\n",
            "{name}"
        );
    }
    for step in [
        "build-worker",
        "build-net",
        "build-failover",
        "build-storage",
        "build-cell",
        "build-library",
        "build-tools-library",
        "build",
    ] {
        first(
            r"\Acargo\texit 0\t\d+\n\z",
            &listed.evidence(&format!("{step}-peak.txt")),
        );
    }
    let record = record(lane);
    let summary = format!(
        r"\A(- the largest process of the build(-worker|-net|-failover|-storage|-cell|-library|-tools-library)? step, cargo \(exit 0\) peaked at \d+ MiB resident, within its bound of \d+ MiB\n){{8}}- the suite's run of `weaken-orderings check` on the checkout is given build-record\.d in the evidence, a copy that keeps the time of the build record {}\n\z",
        regex::escape(&record.display().to_string())
    );
    first(&summary, &lane.read("summary.md"));
    fs::write(&record, "another checkout's build\n").expect("the record is rewritten");
    let copy = lane.path("evidence/build-record.d");
    let status = fs::metadata(&copy).expect("the copy stands");
    let nanoseconds = i128::from(status.mtime()) * 1_000_000_000 + i128::from(status.mtime_nsec());
    assert_eq!(
        (listed.evidence("build-record.d"), nanoseconds),
        (
            "the library's dependency file\n".to_owned(),
            10_i128.pow(18)
        )
    );
    assert_eq!(
        listed.evidence("given.txt"),
        copy.display().to_string(),
        "the lines leave the copy's path for the suite's run"
    );
    assert_eq!(
        listed.evidence("list.txt"),
        format!("{finished}member::a_case: test\n\n1 test, 0 benchmarks\n")
    );
    assert_eq!(
        listed.evidence("ignored.txt"),
        format!("{finished}\n0 tests, 0 benchmarks\n")
    );
    assert!(
        absent(&lane.path("evidence/exit.txt")),
        "a step reached its deadline"
    );
}

#[test]
fn a_listing_that_hangs_behind_the_build_fails_at_the_listing_s_own_deadline() {
    let (lines, minutes) = listing_limits(&lane_script());
    let build_minutes: u64 = first(r"(?m)^  step build deadline (\d+)m ", &lines)[1]
        .parse()
        .expect("a count");
    assert!(
        minutes < build_minutes,
        "the listing's deadline is shorter than the build's"
    );
    let (limit, build) = (minutes * LISTING_MINUTE, build_minutes * LISTING_MINUTE);
    let Some(listed) = listing_lane(0, true) else {
        return;
    };
    let reason = "list failed; see list.txt in the evidence";
    let shown = format!("{}{}", listed.ran.stdout, listed.ran.stderr);
    assert_eq!(listed.ran.code, Some(1), "{shown}");
    assert_eq!(
        listed.calls,
        stable_calls(&BUILDS, &["test --locked --workspace -- --list"])
    );
    // The tool gives the write of its limit line one second and goes on to its stop, so the line
    // stands behind the listing's own line or is absent. `exit.txt` holds the stop either way.
    let finished = "    Finished the test profile\n";
    let stopped = format!("{finished}deadline: cargo passed {limit}s; stopping it\n");
    let list = listed.evidence("list.txt");
    assert!(
        list == stopped || list == finished,
        "list.txt holds another line than the listing's and the tool's limit line: {list}"
    );
    assert_eq!(
        listed.ran.stdout.lines().last(),
        Some(format!("::error::{reason}").as_str())
    );
    assert_eq!(listed.evidence("failure.txt"), format!("{reason}\n"));
    assert_eq!(listed.evidence("exit.txt"), "124\n");
    assert!(
        listed.spent >= Duration::from_secs(limit),
        "{:?}",
        listed.spent
    );
    // The stand-in build steps sleep no time, so a listing stopped at its own deadline ends the
    // lane's run at or after `limit` seconds and before `build` seconds.
    assert!(
        listed.spent < Duration::from_secs(build),
        "the listing was stopped at the build's deadline: {:?}",
        listed.spent
    );
    await_untracked(&listed.lane, 0);
    assert_eq!(
        tracked(&listed.lane),
        Vec::new(),
        "a process of the stopped listing outlived the lane's lines"
    );
}

#[test]
fn the_workspace_lane_s_output_states_what_each_build_step_and_each_listing_took() {
    let (lines, minutes) = listing_limits(&lane_script());
    let step =
        regex::Regex::new(r"(?m)^  step (\S+) deadline (\d+)m ").expect("the pattern compiles");
    let mut limits: Vec<(String, u64)> = step
        .captures_iter(&lines)
        .map(|found| {
            (
                found[1].to_owned(),
                found[2].parse::<u64>().expect("a count") * LISTING_MINUTE,
            )
        })
        .collect();
    limits.push(("list".to_owned(), minutes * LISTING_MINUTE));
    limits.push(("ignored".to_owned(), minutes * LISTING_MINUTE));
    // The listings of `same_features` keep their seconds: the cut lines scale minutes alone.
    let listing: u64 = first(
        r#"\n    step "\$name-\$kind" deadline (\d+)s "#,
        body(&lane_script(), "same_features"),
    )[1]
    .parse()
    .expect("a count");
    let features = feature_listings(&lane_script());
    assert_eq!(
        features,
        [
            "workspace-features",
            "workspace-target-features",
            "build-library-features",
            "build-library-target-features",
            "build-tools-library-features",
            "build-tools-library-target-features",
        ]
    );
    for name in &features {
        limits.push((name.clone(), listing));
    }
    let limit = |name: &str| {
        limits
            .iter()
            .find(|(step, _)| step == name)
            .map(|(_, limit)| *limit)
    };
    let Some(listed) = listing_lane(5, false) else {
        return;
    };
    let shown = format!("{}{}", listed.ran.stdout, listed.ran.stderr);
    assert_eq!(listed.ran.code, Some(0), "{shown}");
    let took: Vec<(String, u64, u64)> = listed
        .ran
        .stdout
        .lines()
        .filter(|line| line.contains(" took "))
        .map(|line| {
            let found = first(r"\A(\S+) took (\d+) s of its (\d+)s deadline\z", line);
            let count = |at: usize| found[at].parse::<u64>().expect("a count");
            (found[1].to_owned(), count(2), count(3))
        })
        .collect();
    let order: Vec<&str> = ["tool"]
        .into_iter()
        .chain(features.iter().map(String::as_str))
        .chain([
            "build-worker",
            "build-net",
            "build-failover",
            "build-storage",
            "build-cell",
            "build-library",
            "build-tools-library",
            "build",
            "list",
            "ignored",
        ])
        .collect();
    let named: Vec<(String, u64)> = took
        .iter()
        .map(|(name, _, limit)| (name.clone(), *limit))
        .collect();
    let expected: Vec<(String, u64)> = order
        .iter()
        .map(|name| {
            (
                (*name).to_owned(),
                limit(name).expect("the lines set the step's deadline"),
            )
        })
        .collect();
    assert_eq!(named, expected, "{shown}");
    let worker = took
        .iter()
        .find(|(name, _, _)| name == "build-worker")
        .expect("the lines state the first build step");
    assert!(
        worker.1 >= 5,
        "the first build step's figure holds the compile"
    );
    let whole: u64 = listed
        .lane
        .read("seconds")
        .trim_end()
        .parse()
        .expect("the lines state their seconds");
    let sum = took
        .iter()
        .try_fold(0u64, |sum, (_, seconds, _)| sum.checked_add(*seconds))
        .expect("the steps' seconds sum inside a u64");
    assert!(
        sum <= whole,
        "a later step states the compile again: {sum} of {whole}"
    );
}

#[test]
fn the_lane_fails_where_its_build_names_two_libraries_of_the_kernel_crate_or_none() {
    let (lines, _) = listing_limits(&lane_script());
    let lookup = first(
        r"(?s)\n(  record=\$\(bash scripts/tool\.sh lane-read build-record .*?\n)  cp -p ",
        &lines,
    )[1]
    .to_owned();
    let lane = Lane::new();
    let given = messages(&lane);
    let refused = |count: usize| {
        format!(
            "the build step names no build record for the suite: the build reported {count} kestrike library artifacts; see build.txt in the evidence\n"
        )
    };
    let mut twice = given.clone();
    twice.push(given[1].replace("0123abcd", "cdef"));
    let alone = vec![given[0].clone(), given[2].clone()];
    let rows = [
        (twice, (Some(1), refused(2))),
        (alone, (Some(1), refused(0))),
        (given, (Some(0), format!("{}\n", record(&lane).display()))),
    ];
    for (printed, end) in rows {
        let text: String = printed
            .iter()
            .map(|message| format!("{message}\n"))
            .collect();
        fs::write(lane.path("build.txt"), text).expect("build.txt is written");
        let program = format!("fail() {{ echo \"$1\"; exit 1; }}\n{lookup}echo \"$record\"\n");
        let mut command = bash(&lane, &program);
        command.current_dir(top()).env("EVIDENCE", lane.dir());
        let ran = lane.run(command);
        assert_eq!((ran.code, ran.stdout), end, "{}", ran.stderr);
    }
}

#[test]
fn the_workspace_suite_runs_through_the_peak_runner_and_holds_the_library_to_its_bound() {
    let script = lane_script();
    let lane_text = body(&script, "workspace");
    let run = "\n  runner_variable\n  RUN=(env \"$RUNNER=$BUILT . peak-rss run\" PEAK_RSS_RECORD=\"$EVIDENCE/peak-rss.txt\" \
               PEAK_RSS_OUTCOMES=\"$EVIDENCE\"\n    PEAK_RSS_THREADS=tools=8 WEAKEN_BUILD_RECORD=\"$record\" \"${HELD[@]}\" \"${STABLE_CARGO[@]}\" \
               test --locked --workspace --no-fail-fast)\n  rm -f \"$EVIDENCE/peak-rss.txt\"\n  \
               judge 150m --cfg ordinary --outcomes \"$EVIDENCE\"\n";
    assert!(lane_text.contains(run), "{lane_text}");
    first(
        r"\n  suite_hold\n(?:  #[^\n]*\n)*  runner_variable\n",
        lane_text,
    );
    assert_eq!(
        script.matches("WEAKEN_BUILD_RECORD=").count(),
        1,
        "the suite's run alone starts with the build record"
    );
    let case =
        fs::read_to_string(top().join("crates/kestrike-tools/tests/weaken_orderings/check.rs"))
            .expect("the case reads");
    let counts = (
        case.matches("\nconst RECORD: &str = \"WEAKEN_BUILD_RECORD\";\n")
            .count(),
        case.matches("std::env::var_os(RECORD)").count(),
    );
    assert_eq!(
        counts,
        (1, 1),
        "the case on the checkout reads the variable the lane sets"
    );
    assert_eq!(
        lane_text.matches("unheld_case").count(),
        1,
        "the cases that mount run outside the hold once, ahead of the suite"
    );
    let hold = body(&script, "suite_hold");
    let limit: u64 = first(
        r#"\n  if deadline (\d+)s bash scripts/tool\.sh peak-rss holds "\$EVIDENCE"; then\n"#,
        hold,
    )[1]
    .parse()
    .expect("a count");
    let runner = fs::read_to_string(top().join("crates/kestrike-tools/src/peak_rss/hold.rs"))
        .expect("the hold reads");
    let probe: u64 = first(
        r"(?m)^(?:pub(?:\([a-z]+\))? )?const PROBE_SECONDS: u64 = (\d+);$",
        &runner,
    )[1]
    .parse()
    .expect("a count");
    assert!(
        limit > probe,
        "the probe's own bound answers ahead of the lane's"
    );
    let again = body(&script, "unheld_case");
    let second: u64 = first(
        r#"\n  deadline (\d+)s env KESTRIKE_REQUIRE_BODY=1 "\$\{STABLE_CARGO\[@\]\}" test --locked --workspace --lib --test tools \\\n    --exclude kestrike-c -- --exact "\$\{MOUNT_CASE\[@\]\}" --show-output >&"\$log" 2>&1 \{log\}>&- \|\| code=\$\?\n"#,
        again,
    )[1]
        .parse()
        .expect("a count");
    assert!(
        !again.contains("HELD"),
        "the lane runs the cases in every run, held or not"
    );
    assert!(
        limit + second <= 90,
        "the lane's two bounds in seconds stay inside the workspace step's margin"
    );
    assert!(lane_text.contains("\n  listings --cfg ordinary\n  unheld_case\n  suite_hold\n"));
    first(
        r"\n  step census deadline 1m bash scripts/tool\.sh classify-atomics check\n  peak_bound\n",
        lane_text,
    );
    first(r"\nLIBRARY_PEAK_MIB=\d+\n", &script);
    first(
        r"\nUNIT_TEST_PROCESSES=\('kestrike-\[0-9a-f\]\+' 'net_unit-\[0-9a-f\]\+' 'failover_unit-\[0-9a-f\]\+' 'storage_unit-\[0-9a-f\]\+' 'cell_unit-\[0-9a-f\]\+'\)\n",
        &script,
    );
    let bound = body(&script, "peak_bound");
    let checked = "for process in \"${UNIT_TEST_PROCESSES[@]}\"; do\n    verdict=$(bash scripts/tool.sh peak-rss own \
                   \"$EVIDENCE/peak-rss.txt\" \"$process\" \"$LIBRARY_PEAK_MIB\" \\\n      \
                   \"$LIBRARY_TREE_PEAK_MIB\")";
    assert!(bound.contains(checked), "{bound}");
    assert!(bound.contains("|| fail \"$verdict\""), "{bound}");
    let program = body(&script, "runner_variable");
    let lane = Lane::new();
    executable(&lane.bin().join("rustc"), RUSTC);
    let named = format!(
        "fail() {{ echo \"$1\" >&2; exit 1; }}\nSTABLE=1.99.0\n{{{program}\n}}\necho \"$RUNNER\"\necho \"$BUILT\""
    );
    let ran = lane.run(bash(&lane, &named));
    let expected = (
        Some(0),
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER\ntarget/tools/aarch64-unknown-linux-gnu/debug/kestrike-tools\n",
    );
    assert_eq!((ran.code, ran.stdout.as_str()), expected, "{}", ran.stderr);
}

/// The `printf` override makes the uppercase host target empty, exercising `runner_variable`'s
/// error path.
#[test]
fn the_runner_variable_holds_ascii_capitals_under_a_turkish_locale_and_an_empty_name_is_refused() {
    let lane = Lane::new();
    executable(&lane.bin().join("rustc"), RUSTC);
    let script = lane_script();
    let function = format!(
        "fail() {{ echo \"$1\" >&2; exit 1; }}\nSTABLE=1.99.0\nrunner_variable() {{{}\n}}\n",
        body(&script, "runner_variable")
    );
    let emptied =
        format!("{function}printf() {{ :; }}\nrunner_variable\necho \"reached $RUNNER\"\n");
    let ran = lane.run(bash(&lane, &emptied));
    assert_eq!(
        (ran.code, ran.stdout.as_str(), ran.stderr.as_str()),
        (
            Some(1),
            "",
            "the host target aarch64-unknown-linux-gnu has no upper-case form in the C locale, so \
             Cargo's runner variable has no name\n"
        )
    );
    let Some(locale) = turkish(lane.dir()) else {
        return;
    };
    let mut named = bash(
        &lane,
        &format!("{function}runner_variable\necho \"$RUNNER\"\n"),
    );
    named.envs(locale.iter().map(|(name, value)| (name, value)));
    let ran = lane.run(named);
    assert_eq!(
        (ran.code, ran.stdout.as_str(), ran.stderr.as_str()),
        (
            Some(0),
            "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER\n",
            ""
        )
    );
    let attributed = format!(
        "declare -l LC_ALL\ndeclare -p LC_ALL\n{function}runner_variable\necho \"$RUNNER\"\n"
    );
    let mut attributed = bash(&lane, &attributed);
    attributed.envs(locale.iter().map(|(name, value)| (name, value)));
    let ran = lane.run(attributed);
    assert_eq!(
        (ran.code, ran.stdout.as_str(), ran.stderr.as_str()),
        (
            Some(0),
            "declare -xl LC_ALL=\"tr_TR.UTF-8\"\nCARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER\n",
            ""
        ),
        "a lowercase attribute on LC_ALL"
    );
}

#[test]
fn a_host_target_the_runner_variable_cannot_name_fails_the_lane_once_with_that_reason() {
    let script = lane_script();
    let lane_text = body(&script, "workspace");
    let call = first(r#"\n  ([^\n]+)\n  RUN=\(env "\$RUNNER="#, lane_text)[1].to_owned();
    assert!(call.contains("runner_variable"), "{call}");
    let mut pieces = vec![
        first(r"(?m)^set -\w+ pipefail$", &script)[0].to_owned(),
        "STABLE=1.99.0".to_owned(),
        first(r"(?m)^trap 'on_error [^\n]*' ERR$", &script)[0].to_owned(),
    ];
    for name in ["fail", "on_error", "runner_variable"] {
        pieces.push(format!("{name}() {{{}\n}}", body(&script, name)));
    }
    pieces.push(call);
    pieces.push("echo \"reached $RUNNER\"".to_owned());
    let program = pieces.join("\n");
    let lane = Lane::new();
    made(&lane.path("evidence"));
    let no_host = regex::escape("rustc +1.99.0 -vV names no host target\n");
    let other = "rustc +1.99.0 -vV names a host target of another form than lowercase letters, \
                 digits, `_` and `-`: ";
    let two = regex::escape(&format!("{other}$'a-b\\nc-d'\n"));
    let slash = regex::escape(&format!("{other}a/b\n"));
    let command = r#"rust-lane\.sh failed at line \d+: host=\$\(rustc "\+\$STABLE" -vV \| sed -n 's/\^host: //p'\)\n"#;
    for (case, stand_in, reason, once) in [
        (
            "no host line",
            "echo \"rustc 1.99.0\"",
            no_host.as_str(),
            true,
        ),
        ("rustc fails", "exit 1", command, false),
        (
            "two host lines",
            "echo 'host: a-b'; echo 'host: c-d'",
            two.as_str(),
            true,
        ),
        (
            "a host with a slash",
            "echo 'host: a/b'",
            slash.as_str(),
            true,
        ),
    ] {
        let rustc = lane.bin().join("rustc");
        fs::remove_file(&rustc).expect("the lane's rustc is removed");
        executable(&rustc, &format!("#!/usr/bin/env bash\n{stand_in}\n"));
        cleared(&lane.path("summary.md"), false);
        let ran = lane.run(bash(&lane, &program));
        assert_eq!(ran.code, Some(1), "{case}: {}", ran.stderr);
        first(&format!(r"\A::error::{reason}\z"), &ran.stdout);
        first(
            &format!(r"\A{reason}\z"),
            &lane.read("evidence/failure.txt"),
        );
        let summary = lane.read("summary.md");
        let reds: Vec<&str> = summary.split_inclusive('\n').collect();
        first(
            &format!(r"\A- red: {reason}\z"),
            reds.last().expect("the summary holds a line"),
        );
        if once {
            assert_eq!(reds.len(), 1, "{case}: {reds:?}");
        }
    }
}

#[test]
fn cargo_starts_the_workspace_lane_s_runner_from_a_checkout_path_that_holds_whitespace() {
    let Some(built_host) = tool::host() else {
        return;
    };
    let built = format!("target/tools/{built_host}/debug/kestrike-tools");
    assert!(
        executable_by_user(&top().join(&built)),
        "Cargo starts the file as the program"
    );
    let cases = [
        ("a space", "check out"),
        ("a no-break space", "check\u{a0}out"),
    ];
    let lane = Lane::new();
    let evidence = lane.path("evidence");
    for (case, name) in cases {
        cleared(&evidence, true);
        let checkout = lane.path(name);
        made(&checkout);
        made(&checkout.join("scripts"));
        let launcher = tool::supervising("#!/bin/bash\n[ \"$1\" = cargo-config ] || exit 97\n");
        executable(&checkout.join("scripts/tool.sh"), &launcher);
        let mut command = lane.command("bash");
        command
            .arg(top().join("scripts/rust-lane.sh"))
            .arg("workspace")
            .current_dir(&checkout);
        let ran = lane.run(command);
        assert_eq!(ran.code, Some(1), "{case}: {}", ran.stderr);
        let failure = lane.read("evidence/failure.txt");
        assert!(
            failure.starts_with("DPDK metadata unavailable in "),
            "{case}: {failure}"
        );
    }
    let workflow = fs::read_to_string(top().join(".github/workflows/agent-checks.yml"))
        .expect("the workflow reads");
    let stable = first(r#"(?m)^  STABLE: "([^"\n]+)"$"#, &workflow)[1].to_owned();
    let jobs = workflow_jobs(&workflow);
    // The skip below fires where the pinned stable is missing, so the `workspace` job must run
    // `toolchains`, which installs `"$STABLE"`, before running `workspace`.
    first(
        r"(?s)\n +bash scripts/rust-lane\.sh toolchains\n.*\n +bash scripts/rust-lane\.sh workspace\n",
        jobs.get("workspace"),
    );
    first(
        r#"(?m)^ *rustup toolchain install "\$STABLE" "#,
        body(&lane_script(), "toolchains"),
    );
    let record = lane.path("peak-rss.txt");
    let environment = |command: &mut Command| {
        command
            .env("RUSTUP_TOOLCHAIN", &stable)
            .env("RUSTUP_AUTO_INSTALL", "0")
            .env("PEAK_RSS_RECORD", &record)
            .env("CARGO_TARGET_DIR", lane.path("target"))
            .env("CARGO_BUILD_BUILD_DIR", lane.path("build"))
            .env("BUILT", &built);
    };
    let Some((cargo, host)) =
        pinned_cargo(&stable, "the cases below start the pinned stable's Cargo")
    else {
        return;
    };
    let value = first(
        r#"\n  RUN=\(env ("\$RUNNER=[^"\n]+") "#,
        body(&lane_script(), "workspace"),
    )[1]
    .to_owned();
    let variable = format!(
        "CARGO_TARGET_{}_RUNNER",
        host.to_uppercase().replace('-', "_")
    );
    let member = format!(
        "#[test]\nfn runs_where_the_runner_s_path_names_no_file() {{\n    \
         assert!(!std::path::Path::new({built:?}).exists());\n}}\n"
    );
    for (case, name) in cases {
        let checkout = lane.path(name);
        let package = checkout.join("crates/spaced");
        made(&package.join("src"));
        symlink(top().join("target"), checkout.join("target")).expect("target is linked");
        let manifest = "[workspace]\nmembers = [\"crates/spaced\"]\nresolver = \"2\"\n";
        fs::write(checkout.join("Cargo.toml"), manifest).expect("the workspace is written");
        let package_manifest =
            "[package]\nname = \"spaced\"\nversion = \"0.0.0\"\nedition = \"2021\"\n";
        fs::write(package.join("Cargo.toml"), package_manifest).expect("the package is written");
        fs::write(package.join("src/lib.rs"), &member).expect("the member is written");
        cleared(&record, false);
        let mut command = Command::new("bash");
        command
            .arg("-c")
            .arg(format!(
                "exec env {value} \"$0\" test --workspace --offline"
            ))
            .arg(&cargo)
            .current_dir(&checkout)
            .env("RUNNER", &variable);
        environment(&mut command);
        let ran = bounded(command, Duration::from_secs(300));
        assert!(
            ran.status.success(),
            "{case}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        let text = fs::read_to_string(&record).expect("the record reads");
        first(r"\Aspaced-[0-9a-f]+\texit 0\t[0-9]+\n", &text);
    }
}

/// `owner_fixture` writes under `root` a package `kestrike-aws` with no dependency, a workspace of its own, and
/// one binary, `kestrike-owner`, which prints `built by cargo with N variables patches=` and [`PAIR`] on
/// standard error for the N variables of its environment and exits 2.
fn owner_fixture(root: &Path) {
    made(root);
    made(&root.join("src"));
    fresh(
        &root.join("Cargo.toml"),
        "[package]\nname = \"kestrike-aws\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
         [[bin]]\nname = \"kestrike-owner\"\npath = \"src/main.rs\"\n\n[workspace]\n",
    );
    fresh(
        &root.join("Cargo.lock"),
        "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\n\
         version = 4\n\n[[package]]\nname = \"kestrike-aws\"\nversion = \"0.0.0\"\n",
    );
    fresh(
        &root.join("src/main.rs"),
        &format!(
            "fn main() {{\n    eprintln!(\"built by cargo with {{}} variables patches={{}}\", \
             std::env::vars_os().count(), {PAIR:?});\n    std::process::exit(2);\n}}\n"
        ),
    );
}

/// The workspace lane starts the lab-built owner binary through Cargo, so it starts the file Cargo built for
/// the package and no file left where a build without a target triple puts the binary. The lane's own line,
/// taken from its text, runs behind the lane's `fail`, `step` and `runner_variable` over the pinned
/// stable's Cargo and a fixture package whose binary states the count of its environment's variables; the
/// launcher is a stand-in that starts the tools' binary Cargo built for this test executable. With the
/// host triple named as Cargo's build target, and with no target named, the probe passes on the built binary's
/// line, which counts no variable and ends with a pair of digests, while a stand-in that prints another line and
/// exits 2 stands at the host
/// path ahead of the start. Under the triple the stand-in keeps its bytes: Cargo wrote the binary elsewhere.
#[test]
fn the_lane_starts_the_owner_binary_that_cargo_built_and_no_file_left_at_the_host_path() {
    let stable = pinned_stable();
    let Some((cargo, host)) = pinned_cargo(
        &stable,
        "the case builds a fixture package with the pinned stable's Cargo",
    ) else {
        return;
    };
    let script = lane_script();
    let start = first(
        r#"\n  (step lab-line deadline 1m bash scripts/tool\.sh lane-probe pair 2 '' "\$lab_line" env "\$RUNNER=env -i nice -n 0" "\$\{lab\[@\]\}" run [^\n]+)\n"#,
        body(&script, "workspace"),
    )[1]
    .to_owned();
    let functions = cut(&script, &["fail", "step", "runner_variable"]);
    let program = format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\n{functions}deadline() {{ shift; \"$@\"; }}\nrunner_variable\n\
         lab=(env CARGO_TARGET_DIR=\"$LAB\" CARGO_BUILD_BUILD_DIR=\"$LAB\" cargo \"+$STABLE\")\n\
         lab_line='built by cargo with 0 variables patches='\nset -o noclobber\n{start}\n"
    );
    let left = "#!/bin/sh\necho 'left at the host path' >&2\nexit 2\n";
    let rows = [
        (
            "the host triple named as the build target",
            Some(host.as_str()),
        ),
        ("no build target named", None),
    ];
    for (row, target) in rows {
        let lane = Lane::new();
        for program in [cargo.clone(), cargo.with_file_name("rustc")] {
            let stand_in = lane
                .bin()
                .join(program.file_name().expect("a program has a name"));
            executable(
                &stand_in,
                &format!(
                    "#!/usr/bin/env bash\nexec {} \"$@\"\n",
                    shell_word(&program)
                ),
            );
        }
        let package = lane.path("package");
        owner_fixture(&package);
        made(&package.join("scripts"));
        executable(
            &package.join("scripts/tool.sh"),
            &format!(
                "#!/bin/bash\nexec {} . \"$@\"\n",
                shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools")))
            ),
        );
        let lab = lane.path("lab");
        made(&lab);
        made(&lab.join("debug"));
        let standing = lab.join("debug/kestrike-owner");
        executable(&standing, left);
        let mut command = bash(&lane, &program);
        command
            .current_dir(&package)
            .envs(tool::homes())
            .env("STABLE", &stable)
            .env("RUSTUP_AUTO_INSTALL", "0")
            .env("LAB", &lab)
            .env_remove("CARGO_BUILD_TARGET");
        if let Some(target) = target {
            command.env("CARGO_BUILD_TARGET", target);
        }
        let ran = lane.run(command);
        let shown = format!("{}{}", ran.stdout, ran.stderr);
        assert_eq!(ran.code, Some(0), "{row}: {shown}");
        assert_eq!(
            lane.read("evidence/lab-line.txt"),
            format!("built by cargo with 0 variables patches={PAIR}\n"),
            "{row}: {shown}"
        );
        let kept = fs::read_to_string(&standing).unwrap_or_default() == left;
        assert_eq!(kept, target.is_some(), "{row}: {shown}");
    }
}

/// A stand-in for Cargo in the lab step's lines. Each call appends its subcommand, its target directory and
/// its build directory to `calls.txt` in the working directory, and the subcommand `LAB_FAILS` names exits 1.
/// The build of the owner binary writes the run's name, `LAB_RUN`, at the binary's place in its target
/// directory, marks the run in the directory `LAB_BUILT` and polls there 3,000 times, 10 ms apart, for the mark
/// of the run `LAB_OTHER`, so of two runs at once each has written its binary before either starts. The start
/// of the binary copies the file at that place to `started.txt` in the working directory and exits 2, and
/// every other build exits 101, as a build the guard refuses does.
const LAB_CARGO: &str = r#"#!/usr/bin/env bash
printf '%s\t%s\t%s\n' "$2" "${CARGO_TARGET_DIR-}" "${CARGO_BUILD_BUILD_DIR-}" >> calls.txt
[ "$2" != "${LAB_FAILS-}" ] || exit 1
place=${CARGO_TARGET_DIR-}/debug/kestrike-owner
case " $* " in
  *" build "*" --bin kestrike-owner "*)
    mkdir -p "${place%/*}" && printf '%s\n' "$LAB_RUN" > "$place" && : > "$LAB_BUILT/$LAB_RUN" || exit 1
    for _ in {1..3000}; do [ ! -e "$LAB_BUILT/$LAB_OTHER" ] || exit 0; sleep 0.01; done
    exit 1 ;;
  *" build "*) exit 101 ;;
  *" run "*) cat "$place" > started.txt || exit 1; exit 2 ;;
esac
"#;

/// A stand-in for the launcher in the lab step's lines: it starts the command of a `lane-probe` call, the
/// words behind `pair` where that word stands and behind the three words that follow, and exits 0 whatever
/// the command's ending. The probes' verdicts are the cases of `rust_lane_deadline`.
const LAB_LAUNCHER: &str =
    "#!/bin/bash\nshift\n[ \"$1\" != pair ] || shift\nshift 3\n\"$@\" > /dev/null 2>&1\nexit 0\n";

/// The lab step as the lane runs it: its own lines, from the one that assigns the step's flags to the end of
/// `workspace`, inside a function `workspace` under that function's own `local` lines, behind the lane's head,
/// from its first line to the line that sets its shell options, and behind the lane's `on_error`, `fail` and
/// `step` with the lane's trap on `ERR`. Each function and the step's lines are taken from the lane's text.
/// Cargo and the launcher are stand-ins, and the four names that `fail` reads beside `EVIDENCE` and the
/// summary's path are set here, so none comes from the environment of the test process. The function returns
/// ahead of the shell's end, so the exit trap runs outside it, where none of its local names stands.
fn lab_program(script: &str) -> String {
    let (head, _) = script
        .split_once("\nset -Eeuo pipefail\n")
        .expect("the lane's head ends at the line of its shell options");
    let (ahead, lines) = body(script, "workspace")
        .split_once("\n  lab_flags=")
        .expect("workspace runs the lab step");
    let locals: Vec<&str> = ahead
        .lines()
        .filter(|line| line.starts_with("  local "))
        .collect();
    assert!(
        locals.iter().any(|line| line.contains(" lab_flags ")),
        "workspace declares the lab step's names local: {locals:?}"
    );
    let functions = cut(script, &["on_error", "fail", "step"]);
    format!(
        "{head}\nset -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\n{functions}deadline() {{ shift; \"$@\"; }}\n\
         unheld_kept() {{ :; }}\nSTABLE_CARGO=(cargo \"+$STABLE\")\nRUNNER=LANE_RUNNER\nLAB_CASES=()\n\
         LAB_DOC_CASES=()\nLANE_WORD=workspace QUINT_UNCHECKED='' OWN_SUMMARY='' CACHE_DIFFERS=''\n\
         trap 'on_error \"$LINENO\" \"$BASH_COMMAND\"' ERR\n\
         workspace() {{\n{}\n  lab_flags={lines}\n}}\nworkspace\n",
        locals.join("\n")
    )
}

/// One run of [`lab_program`] in the top `name` of `lane`, which `lab_step` makes with its `target` and its
/// stand-in launcher. The run shares `run` of the lane as `CARGO_TARGET_DIR` with each other run of the lane
/// and marks its build in `built`, where the stand-in Cargo waits for the mark of the run `other`. The
/// subcommand `fails` of the stand-in Cargo exits 1.
fn lab_step(lane: &Lane, program: &str, name: &str, other: &str, fails: &str) -> Command {
    let top = lane.path(name);
    for directory in [
        top.clone(),
        top.join("target"),
        top.join("scripts"),
        lane.path("built"),
    ] {
        made(&directory);
    }
    executable(&top.join("scripts/tool.sh"), LAB_LAUNCHER);
    let mut command = bash(lane, program);
    command
        .current_dir(&top)
        .env("EVIDENCE", top.join("evidence"))
        .env("GITHUB_STEP_SUMMARY", top.join("summary.md"))
        .env("CARGO_TARGET_DIR", lane.path("run"))
        .env("LAB_BUILT", lane.path("built"))
        .env("LAB_RUN", name)
        .env("LAB_OTHER", other)
        .env("LAB_FAILS", fails);
    command
}

/// The directory that the first call of the run `name` names to the stand-in Cargo as its target directory.
fn lab_directory(lane: &Lane, name: &str) -> String {
    let calls = lane.read(&format!("{name}/calls.txt"));
    let first = calls.lines().next().expect("a first call");
    first.split('\t').nth(1).expect("a directory").to_owned()
}

/// The entries of `target` in the top `name` of `lane`: the lab step makes its directory there.
fn lab_left(lane: &Lane, name: &str) -> Vec<String> {
    let mut left: Vec<String> = fs::read_dir(lane.path(name).join("target"))
        .expect("the top's target lists")
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    left
}

/// The eight calls of a lab step that passed, as the stand-in Cargo logs them: each names `directory` as its
/// target directory and as its build directory.
fn lab_calls(directory: &str) -> String {
    [
        "clippy", "test", "test", "build", "run", "build", "build", "build",
    ]
    .iter()
    .map(|command| format!("{command}\t{directory}\t{directory}\n"))
    .collect()
}

/// The lab step's own lines, run as [`lab_program`] gives them: inside a function, under `workspace`'s own
/// `local` lines. Two
/// runs at once, in the tops of two checkouts that share one `CARGO_TARGET_DIR` as two lanes of one account
/// do, each hand Cargo one directory as its target directory and as its build directory in all eight
/// commands: another directory than the other run's and than the name the two would share, `CARGO_TARGET_DIR`
/// with `-lab` behind it. Each run starts the file its own build wrote, though both builds have written before
/// either start, and each leaves no directory behind it. A run whose `lab-test` fails leaves none either: the
/// shell's exit removes it, behind the step's two first commands and the failure record of `lab-test`. The
/// exit trap runs behind the function's return, so a `LAB_DIR` that the function's `local` lines declared
/// would leave each run's directory behind and fail the case.
#[test]
fn two_lab_steps_at_once_each_build_and_start_in_a_directory_of_their_own_and_leave_none_behind() {
    let program = lab_program(&lane_script());
    let lane = Lane::new();
    executable(&lane.bin().join("cargo"), LAB_CARGO);
    let shared = lane.path("run");
    let started = |name: &str, other: &str, fails: &str| {
        lane.start(lab_step(&lane, &program, name, other, fails))
    };
    // The directory a run's first call names as its target directory.
    let named = |name: &str| lab_directory(&lane, name);
    let runs = [
        ("first", started("first", "second", "")),
        ("second", started("second", "first", "")),
    ];
    let mut directories = Vec::new();
    for (name, running) in runs {
        let (status, stdout, stderr) = running.wait(LIMIT);
        let shown = format!("{name}: {stdout}{stderr}");
        assert_eq!(status.code(), Some(0), "{shown}");
        let directory = named(name);
        assert_eq!(
            lane.read(&format!("{name}/calls.txt")),
            lab_calls(&directory),
            "{shown}"
        );
        assert_ne!(directory, format!("{}-lab", shared.display()), "{shown}");
        assert_eq!(
            lane.read(&format!("{name}/started.txt")),
            format!("{name}\n"),
            "{shown}"
        );
        assert!(absent(Path::new(&directory)), "{shown}");
        directories.push(directory);
    }
    assert_ne!(directories[0], directories[1]);
    let (status, stdout, stderr) = started("third", "third", "test").wait(LIMIT);
    assert_eq!(status.code(), Some(1), "{stdout}{stderr}");
    let directory = named("third");
    assert_eq!(
        lane.read("third/calls.txt"),
        format!("clippy\t{directory}\t{directory}\ntest\t{directory}\t{directory}\n"),
        "{stdout}{stderr}"
    );
    assert_eq!(
        lane.read("third/evidence/failure.txt"),
        "lab-test failed; see lab-test.txt in the evidence\n",
        "{stdout}{stderr}"
    );
    assert!(absent(Path::new(&directory)), "{stdout}{stderr}");
}

/// A startup file leaves `LAB_DIR` as a reference to `record`, a local name of `workspace`, and the caller's
/// environment names a directory of its own under `record` where `outside` holds: the case takes an inherited
/// `record` out of the step's environment first, so the trap of a step that kept the reference reads no path
/// from outside the case. The step clears the reference, so its directory stands under the lane's own name:
/// each of the step's eight commands gets it, the exit trap removes it, and the caller's directory stays.
fn lab_under_a_reference(outside: bool) {
    let program = lab_program(&lane_script());
    let lane = Lane::new();
    executable(&lane.bin().join("cargo"), LAB_CARGO);
    let startup = lane.path("startup");
    fs::write(&startup, "declare -n LAB_DIR=record\n").expect("the startup file is written");
    let callers = lane.path("callers");
    made(&callers);
    fs::write(callers.join("kept"), "kept\n").expect("the caller's file is written");
    let mut command = lab_step(&lane, &program, "top", "top", "");
    command.env_remove("record").env("BASH_ENV", &startup);
    if outside {
        command.env("record", &callers);
    }
    let ran = lane.run(command);
    let shown = format!("{}{}", ran.stdout, ran.stderr);
    assert_eq!(
        fs::read_to_string(callers.join("kept")).ok().as_deref(),
        Some("kept\n"),
        "the caller's directory: {shown}"
    );
    assert_eq!(lab_left(&lane, "top"), Vec::<String>::new(), "{shown}");
    assert_eq!(ran.code, Some(0), "{shown}");
    let directory = lab_directory(&lane, "top");
    let target = lane.path("top/target/lab.");
    assert!(directory.starts_with(target.to_str().unwrap()), "{shown}");
    assert_eq!(lane.read("top/calls.txt"), lab_calls(&directory), "{shown}");
}

/// Under a reference that stood, the step would write its directory's name into the function's local
/// `record`, and the exit trap, which runs outside the function, would read the caller's `record` and remove
/// the directory it names.
#[test]
fn a_lab_name_left_as_a_reference_leaves_a_directory_the_caller_s_environment_names() {
    lab_under_a_reference(true);
}

/// Under a reference that stood and with no `record` outside the function, the exit trap would read no name
/// and leave the step's directory under `target`.
#[test]
fn a_lab_name_left_as_a_reference_to_a_local_of_the_lane_leaves_no_lab_directory_behind() {
    lab_under_a_reference(false);
}

/// One run of the lab step behind a startup file that holds `line`, in which `CALLERS` stands for the path
/// of a directory of the caller; the caller's environment names the same directory under `record`. The step
/// ends at the line that clears the name, which is ahead of its exit trap and of each of its commands: Bash
/// says on standard error that the name does not unset, the lane ends with status 1 and a failure record that
/// names the name, and the caller's directory stays.
fn lab_under_a_readonly_name(line: &str) {
    let program = lab_program(&lane_script());
    let lane = Lane::new();
    executable(&lane.bin().join("cargo"), LAB_CARGO);
    let callers = lane.path("callers");
    made(&callers);
    fs::write(callers.join("kept"), "kept\n").expect("the caller's file is written");
    let startup = lane.path("startup");
    let line = line.replace("CALLERS", &shell_word(&callers));
    fs::write(&startup, format!("{line}\n")).expect("the startup file is written");
    let mut command = lab_step(&lane, &program, "top", "top", "");
    command
        .env("record", &callers)
        .env("BASH_ENV", &startup)
        .env("LC_ALL", "C");
    let ran = lane.run(command);
    let shown = format!("{line}: {}{}", ran.stdout, ran.stderr);
    assert_eq!(
        fs::read_to_string(callers.join("kept")).ok().as_deref(),
        Some("kept\n"),
        "the caller's directory: {shown}"
    );
    assert_eq!(ran.code, Some(1), "{shown}");
    let said = ran
        .stderr
        .lines()
        .filter(|line| line.ends_with(": unset: LAB_DIR: cannot unset: readonly variable"))
        .count();
    assert_eq!(said, 1, "Bash's line of the name: {shown}");
    let failure = lane.read("top/evidence/failure.txt");
    assert!(failure.contains("LAB_DIR"), "{failure}: {shown}");
    assert_eq!(lab_left(&lane, "top"), Vec::<String>::new(), "{shown}");
    assert!(absent(&lane.path("top/calls.txt")), "{shown}");
}

/// A startup file makes `LAB_DIR` readonly, with the path of a directory of the caller and with no value. A
/// lane that ended at its head for the name would end with another status and no failure record, and a lane
/// that went on behind a failed `unset` would set its exit trap over the path that the startup file left.
#[test]
fn a_readonly_lab_name_ends_the_lab_step_at_its_place_with_a_failure_record() {
    lab_under_a_readonly_name("readonly LAB_DIR=CALLERS");
    lab_under_a_readonly_name("readonly LAB_DIR");
}

/// A startup file leaves `LAB_DIR` as a readonly reference to `record`. The reference does not clear, so the
/// step ends as for a readonly name. A step that cleared by `unset -v` alone would go on under the reference,
/// and its exit trap would read the caller's `record` behind the function's return.
#[test]
fn a_readonly_reference_under_the_lab_name_ends_the_lab_step_at_its_place() {
    lab_under_a_readonly_name("declare -rn LAB_DIR=record");
}

/// A stand-in for `mktemp` in the lab step's lines. It starts the program `LAB_REAL` names with its own words,
/// which makes the directory, writes its words and that program's line to the file `LAB_MARK` names, prints
/// the line and exits 1.
const LAB_MKTEMP: &str = r#"#!/bin/bash
made=$("$LAB_REAL" "$@") || exit 2
printf '%s\n%s\n' "$*" "$made" > "$LAB_MARK" || exit 2
printf '%s\n' "$made"
exit 1
"#;

/// The case holds the first sentence of the entry of 2026-12-28 in `docs/DECISIONS.md`: "The `workspace`
/// lane's lab step builds into a directory that the run makes and removes". A `mktemp` that makes the step's
/// directory under `target`, prints its path and exits 1 fails the lane with the step's own line, ahead of
/// each command of the step, and the exit trap removes the directory: `target` holds no entry. The stand-in's
/// mark holds the words of the step's call and the path of the directory that it made there. A step that
/// emptied the name behind a failed `mktemp` would leave that directory under `target`.
#[test]
fn a_mktemp_that_makes_the_lab_directory_and_fails_ends_the_lab_step_and_leaves_no_directory() {
    let program = lab_program(&lane_script());
    let lane = Lane::new();
    executable(&lane.bin().join("cargo"), LAB_CARGO);
    executable(&lane.bin().join("mktemp"), LAB_MKTEMP);
    let mut command = lab_step(&lane, &program, "top", "top", "");
    command
        .env("LAB_REAL", lane.path("shell/mktemp"))
        .env("LAB_MARK", lane.path("mark"));
    let ran = lane.run(command);
    let shown = format!("{}{}", ran.stdout, ran.stderr);
    let mark = lane.read("mark");
    let target = format!("{}/target/lab.", lane.path("top").display());
    let made = mark
        .strip_prefix(&format!("-d {target}XXXXXX\n{target}"))
        .expect("the stand-in's mark holds the step's words and a path under target");
    assert_eq!(
        (made.len(), made.ends_with('\n'), made.contains('/')),
        (7, true, false),
        "the made directory's name: {mark}: {shown}"
    );
    assert_eq!(lab_left(&lane, "top"), Vec::<String>::new(), "{shown}");
    assert_eq!(ran.code, Some(1), "{shown}");
    assert_eq!(
        lane.read("top/evidence/failure.txt"),
        "mktemp could not make the lab step's directory under target\n",
        "{shown}"
    );
    assert!(absent(&lane.path("top/calls.txt")), "{shown}");
}

/// A stand-in for `rm` in the lab step's lines, which starts the program `LAB_REAL` names with its own words
/// for each call but a removal of a tree. A removal of a tree, the words `-rf` first, is the exit trap's: the
/// stand-in says a line and exits 1, and removes nothing.
const LAB_RM: &str = r#"#!/bin/bash
[ "$1" = -rf ] || exec "$LAB_REAL" "$@"
echo "the stand-in rm removes nothing" >&2
exit 1
"#;

/// The case holds one sentence of the entry of 2026-12-28 in `docs/DECISIONS.md` that opens "The `workspace`
/// lane's lab step builds into a directory": "a removal that fails fails the lane". A lab step whose eight
/// commands passed, over an `rm` that says its line and removes nothing in the exit trap, ends with status 1
/// and the failure record of the lane's error trap, which runs for the removal inside the exit trap, and the
/// directory stays under `target`. A trap that passed over the removal's status would end the lane with
/// status 0 and no failure record.
#[test]
fn a_removal_that_fails_at_the_lane_s_end_fails_the_lane() {
    let program = lab_program(&lane_script());
    let lane = Lane::new();
    executable(&lane.bin().join("cargo"), LAB_CARGO);
    executable(&lane.bin().join("rm"), LAB_RM);
    let mut command = lab_step(&lane, &program, "top", "top", "");
    command.env("LAB_REAL", lane.path("shell/rm"));
    let ran = lane.run(command);
    let shown = format!("{}{}", ran.stdout, ran.stderr);
    assert!(
        ran.stderr.contains("the stand-in rm removes nothing\n"),
        "{shown}"
    );
    let directory = lab_directory(&lane, "top");
    assert_eq!(lane.read("top/calls.txt"), lab_calls(&directory), "{shown}");
    assert_eq!(ran.code, Some(1), "{shown}");
    let failure = lane.read("top/evidence/failure.txt");
    assert!(
        failure.starts_with("rust-lane.sh failed at line "),
        "{failure}: {shown}"
    );
    assert_eq!(lab_left(&lane, "top").len(), 1, "{shown}");
}

/// `cleared` removes the file at `path`, or the directory tree where `tree` holds, if present.
///
/// # Panics
///
/// Where the removal fails with an error other than `NotFound`, a directory at a file's path or a
/// file at a tree's path among them.
fn cleared(path: &Path, tree: bool) {
    let removed = if tree {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    match removed {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            panic!("{}: {error}", path.display())
        }
        _ => {}
    }
}

/// `executable_by_user` holds where `access(2)` grants the test's real user the right to execute
/// `path`.
fn executable_by_user(path: &Path) -> bool {
    let Ok(named) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    // SAFETY: `named` is a NUL-terminated path that outlives the call, which only reads it.
    unsafe { libc::access(named.as_ptr(), libc::X_OK) == 0 }
}
