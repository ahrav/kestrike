use std::fs;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::building::{CHECK_NAME, OUT};
use crate::custody_tests::{Scratch, repository};
use crate::measuring::{MAX_LIMIT_S, Named, SHAPE, UNKNOWN, WORKLOAD, contract};

fn project() -> String {
    fs::read_to_string(repository().join("campaign-perf/project.toml")).expect("project.toml reads")
}

fn command(project: &str, name: &str) -> Vec<String> {
    let opened = format!("\n{name} = [");
    let (_, rest) = project.split_once(&opened).expect("the command stands");
    let (body, _) = rest.split_once(']').expect("the command closes");
    body.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

fn number(project: &str, key: &str) -> u64 {
    let line = project
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{key} = ")))
        .expect("the key stands");
    line.trim().parse().expect("a whole number")
}

fn after<'a>(words: &'a [String], flag: &str) -> &'a str {
    let at = words
        .iter()
        .position(|word| word == flag)
        .expect("the flag stands");
    &words[at + 1]
}

#[test]
fn the_correctness_command_runs_the_check_that_the_build_publishes() {
    let project = project();
    let correctness = command(&project, "correctness");
    assert_eq!(correctness[0], format!("{OUT}/{CHECK_NAME}"));
    assert_eq!(correctness[1], "verify");
    let build = command(&project, "build");
    let manifest = after(&build, "--manifest-path");
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    assert_eq!(
        fs::canonicalize(repository().join(manifest)).expect("the manifest resolves"),
        fs::canonicalize(own).expect("this package's manifest resolves")
    );
    assert!(manifest.starts_with("campaign-perf/bench/"), "{manifest}");
}

#[test]
fn the_kill_bound_holds_the_run_s_limit_the_gate_s_wait_and_the_teardown() {
    let project = project();
    let limit: u64 = after(&command(&project, "correctness"), "--limit-s")
        .parse()
        .expect("a whole number");
    assert!((1..=MAX_LIMIT_S).contains(&limit), "{limit}");
    let wait = crate::measuring::gate_wait(limit).as_secs();
    assert!(number(&project, "kill_seconds") >= limit + wait + 180);
    assert!(number(&project, "kill_seconds") >= limit + 300);
}

#[test]
fn the_policy_holds_the_driver_to_each_admission_rule_of_verify() {
    let policy = fs::read_to_string(repository().join("campaign-perf/policy.md")).expect("reads");
    let bullets: Vec<String> = policy
        .split("\n- ")
        .map(|bullet| {
            let bullet = bullet.split("\n\n").next().unwrap_or_default();
            bullet.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .collect();
    for rule in [
        "equals `CAMPAIGN_PERF_VOLUME`",
        "the driver takes the same lock",
        "holds such a mark of the current",
        "holds such a record of the current boot",
        "holds a link or another entry",
    ] {
        let bullet = bullets
            .iter()
            .find(|bullet| bullet.contains(rule))
            .unwrap_or_else(|| panic!("the policy states no rule {rule:?}"));
        assert!(bullet.contains("`check verify`"), "{rule}: {bullet}");
        assert!(bullet.contains("the driver"), "{rule}: {bullet}");
    }
}

fn kept_by_judge_9(listed: &[u8]) -> Vec<&[u8]> {
    listed
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .filter(|path| {
            !path.starts_with(b"campaign-perf/") || path.starts_with(b"campaign-perf/bench/")
        })
        .collect()
}

fn lay(repo: &Path, copy: &Path) {
    let listed = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output()
        .expect("git starts");
    assert!(listed.status.success(), "{listed:?}");
    for path in kept_by_judge_9(&listed.stdout) {
        let path = Path::new(std::ffi::OsStr::from_bytes(path));
        let (from, to) = (repo.join(path), copy.join(path));
        let Ok(found) = fs::symlink_metadata(&from) else {
            continue;
        };
        fs::create_dir_all(to.parent().expect("a parent")).expect("made");
        if found.file_type().is_symlink() {
            let target = fs::read_link(&from).expect("the link reads");
            std::os::unix::fs::symlink(target, &to).expect("linked");
        } else if found.is_file() {
            fs::copy(&from, &to).expect("copied");
        }
    }
}

#[test]
fn the_check_builds_and_reads_its_inputs_in_a_copy_made_as_judge_9_makes_one() {
    let repo = fs::canonicalize(repository()).expect("the repository resolves");
    let scratch = Scratch::new("judged-copy");
    let copy = scratch.0.join("copy");
    lay(&repo, &copy);
    assert!(!copy.join("campaign-perf/project.toml").exists());
    assert!(!copy.join("campaign-perf/policy.md").exists());
    let build = command(&project(), "build");
    let manifest = after(&build, "--manifest-path");
    assert!(copy.join(manifest).is_file(), "{manifest}");
    let recipe = build.last().expect("the build names its recipe");
    assert!(copy.join(recipe).is_file(), "{recipe}");
    let found = contract(&copy, None).expect("verify finds its inputs in the copy");
    assert_eq!(found.workload, copy.join(WORKLOAD));
    assert_eq!(found.shape, copy.join(SHAPE));
    assert!(matches!(&found.named, Named::Tree(id) if id.len() == 40));
    let target = scratch.0.join("target");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let built = Command::new(cargo)
        .args([
            "build",
            "--quiet",
            "--offline",
            "--locked",
            "--manifest-path",
            manifest,
        ])
        .current_dir(&copy)
        .env("CARGO_TARGET_DIR", &target)
        .status()
        .expect("Cargo starts");
    assert!(built.success(), "{built}");
    let check: PathBuf = target.join("debug/check");
    let ran = Command::new(&check)
        .args([
            "verify",
            "--bytes",
            "4096",
            "--seed",
            "1",
            "--limit-s",
            "60",
        ])
        .current_dir(&copy)
        .env_clear()
        .output()
        .expect("the check starts");
    assert_eq!(ran.status.code(), Some(i32::from(UNKNOWN)), "{ran:?}");
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(said.contains("CAMPAIGN_PERF_DEVICE is unset"), "{said}");
}
