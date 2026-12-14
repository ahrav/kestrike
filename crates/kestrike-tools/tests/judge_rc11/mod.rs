//! The cases start the built binary as `kestrike-tools <top> judge-rc11 ...` and read its exit status,
//! standard output and standard error. Only the child runs in the case's working directory.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::restart::executable;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn judge(cwd: &Path, args: &[&str]) -> Output {
    Command::new(BINARY)
        .arg(top())
        .arg("judge-rc11")
        .args(args)
        .current_dir(cwd)
        .env_remove("HERDLIB")
        .stdin(Stdio::null())
        .output()
        .expect("the binary starts")
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("UTF-8")
}

#[test]
fn options_prints_the_checkout_s_declared_options_and_another_word_is_refused() {
    let ran = judge(&top(), &["options"]);
    assert_eq!(ran.status.code(), Some(0), "{}", text(&ran.stderr));
    assert_eq!(text(&ran.stdout), "-model\nrc11.cat\n-speedcheck\nfalse\n");
    assert!(ran.stderr.is_empty());
    let ran = judge(&top(), &["review"]);
    assert_eq!(ran.status.code(), Some(2));
    assert!(ran.stdout.is_empty());
    assert!(text(&ran.stderr).ends_with(
        "judge-rc11: error: argument command: invalid choice: 'review' (choose from 'options', 'identity', 'judge', 'derive')\n"
    ));
}

#[test]
fn identity_refuses_a_closure_file_in_its_working_directory() {
    let root = kestrike_tools::temp_dir::make_temp_dir("judge-rc11-identity-", scratch_root())
        .expect("the scratch directory is made");
    let libdir = root.join("lib");
    let work = root.join("work");
    fs::create_dir(&libdir).expect("makes");
    fs::create_dir(&work).expect("makes");
    for name in ["rc11.cat", "stdlib.cat"] {
        fs::write(libdir.join(name), "let x = 0\n").expect("writes");
    }
    let herd = root.join("herd7");
    executable(&herd, "#!/bin/sh\necho '7.58, Rev: exported'\n");
    let (herd, libdir) = (herd.display().to_string(), libdir.display().to_string());
    let evidence = root.join("evidence").display().to_string();
    let args = [
        "identity",
        "--herd7",
        &herd,
        "--libdir",
        &libdir,
        "--evidence",
        &evidence,
    ];
    let ran = judge(&work, &args);
    assert_eq!(ran.status.code(), Some(0), "{}", text(&ran.stderr));
    fs::write(work.join("rc11.cat"), "let x = 1\n").expect("writes");
    let fresh = root.join("fresh").display().to_string();
    let args = [
        "identity",
        "--herd7",
        &herd,
        "--libdir",
        &libdir,
        "--evidence",
        &fresh,
    ];
    let ran = judge(&work, &args);
    assert_eq!(ran.status.code(), Some(2));
    assert_eq!(
        text(&ran.stderr),
        "judge-rc11: the working directory holds closure files ['rc11.cat'], which herd7 would load first\n"
    );
    assert!(!root.join("fresh").exists());
    fs::remove_dir_all(&root).expect("the scratch directory is removed");
}

#[test]
fn the_rc11_job_installs_the_toolchain_and_builds_the_judge_ahead_of_the_lane() {
    let workflow =
        fs::read_to_string(top().join(".github/workflows/agent-checks.yml")).expect("reads");
    let (_, job) = workflow.split_once("\n  rc11:\n").expect("the job stands");
    let job = job.split("\n  barriers:\n").next().expect("the job ends");
    let steps = [
        "exec timeout --kill-after=60s 25m\n          bash scripts/rust-lane.sh herdtools\n",
        "exec timeout --kill-after=30s 5m\n          rustup toolchain install \"$STABLE\" --profile minimal\n",
        "exec timeout --kill-after=30s 5m\n          bash scripts/tool.sh judge-rc11 options > /dev/null\n",
        "exec timeout --kill-after=60s 15m\n          bash scripts/rust-lane.sh rc11\n",
    ];
    let at: Vec<usize> = steps
        .iter()
        .map(|step| job.find(step).unwrap_or_else(|| panic!("{step}")))
        .collect();
    assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "{at:?}");
    assert!(job.contains("    timeout-minutes: 60\n"));
}
