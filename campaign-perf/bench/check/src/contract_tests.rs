use std::fs;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::building::{CHECK_NAME, DRIVER, DRIVER_NAME, LINK, OUT};
use crate::custody_tests::{Scratch, repository};
use crate::measuring::{
    ALLOWANCES, BASE, MAX_LIMIT_S, MEASURE, Named, PASSED, SHAPE, UNKNOWN, WORKLOAD, contract,
};

fn project() -> String {
    fs::read_to_string(repository().join("campaign-perf/project.toml")).expect("project.toml reads")
}

fn tracked(path: &str) -> String {
    let path = repository().join(path);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn member(text: &str, name: &str) -> u64 {
    let opened = format!("\"{name}\": ");
    let (_, rest) = text.split_once(&opened).expect("the member stands");
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().expect("a whole number")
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

#[test]
fn the_policy_bars_a_harness_task_from_every_source_that_the_check_includes() {
    let own = tracked("campaign-perf/bench/check/src/main.rs");
    let included = own.split("#[path = \"../../src/").skip(1);
    let included: Vec<&str> = included.filter_map(|rest| rest.split('"').next()).collect();
    assert!(!included.is_empty());
    let policy = tracked("campaign-perf/policy.md");
    let policy = policy.split_whitespace().collect::<Vec<_>>().join(" ");
    let (_, rest) = policy
        .split_once("A harness task changes none of ")
        .expect("the policy states the bar");
    let (bar, _) = rest.split_once(". ").expect("the sentence ends");
    assert!(bar.contains("`campaign-perf/bench/check/`"), "{bar}");
    for source in included {
        let named = format!("`campaign-perf/bench/src/{source}`");
        assert!(bar.contains(&named), "{named}");
    }
}

#[test]
fn env_pass_carries_each_name_the_check_reads() {
    let passed = command(&project(), "env_pass");
    for name in PASSED.iter().chain(&ALLOWANCES).chain([&BASE, &LINK]) {
        assert!(passed.iter().any(|carried| carried == name), "{name}");
    }
}

#[test]
fn the_correctness_command_s_seed_and_bytes_are_the_workload_s() {
    let correctness = command(&project(), "correctness");
    let workload = tracked(WORKLOAD);
    let (_, seeds) = workload
        .split_once("\"seeds\": [")
        .expect("the seeds stand");
    let (seeds, _) = seeds.split_once(']').expect("the seeds close");
    let seeds: Vec<&str> = seeds.split(',').map(str::trim).collect();
    assert!(seeds.contains(&after(&correctness, "--seed")), "{seeds:?}");
    let bytes: u64 = after(&correctness, "--bytes").parse().expect("a number");
    assert_eq!(bytes, member(&workload, "volume_gib") << 30);
}

#[test]
fn the_workload_is_the_sealed_ebs_workload_but_for_the_five_ruled_values() {
    let sealed = tracked("verification/measurement/targets/workload-ebs.json");
    let own = tracked(WORKLOAD);
    let (sealed, own): (Vec<&str>, Vec<&str>) =
        (sealed.split('\n').collect(), own.split('\n').collect());
    assert_eq!(sealed.len(), own.len());
    let differing: Vec<(&str, &str)> = (sealed.iter().zip(&own))
        .filter(|(sealed, own)| sealed != own)
        .map(|(sealed, own)| (*sealed, *own))
        .collect();
    let ruled = [
        (
            "  \"population_objects\": 600000,",
            "  \"population_objects\": 60000,",
        ),
        ("  \"concurrency\": 8,", "  \"concurrency\": 16,"),
        ("  \"steady_s\": 300,", "  \"steady_s\": 1,"),
        ("  \"restart_span_s\": 60,", "  \"restart_span_s\": 1,"),
        ("  \"refill_cap_s\": 1800", "  \"refill_cap_s\": 300"),
    ];
    assert_eq!(differing, ruled);
}

#[test]
fn the_shape_record_is_the_ceiling_s_shape_at_the_workload_s_depth() {
    let depth = member(&tracked(WORKLOAD), "concurrency");
    let shape = tracked(SHAPE);
    let found: Vec<(&str, u64)> = (shape.lines())
        .filter_map(|line| {
            let (name, value) = line.trim().trim_end_matches(',').split_once(": ")?;
            Some((name.trim_matches('"'), value.parse().ok()?))
        })
        .collect();
    let wanted = [
        ("read_ops", depth),
        ("read_commands", depth),
        ("read_ahead", 0),
        ("buffer_bytes", 262_144),
        ("table_depth", 24),
        ("metadata_commands", 1),
    ];
    assert_eq!(found, wanted);
    assert_eq!(shape.lines().count(), wanted.len() + 2);
}

#[test]
fn the_words_that_the_check_takes_from_other_programs_stand_in_their_sources() {
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let words = tracked(&format!("{cell}/subcommands.rs"));
    assert!(words.contains(&format!("Self::Measure => {MEASURE:?},")));
    let tools = "crates/kestrike-tools/src/tools";
    let named = |module: &str, name: &str| {
        let text = tracked(&format!("{tools}/{module}"));
        assert!(
            text.contains(&format!("pub const NAME: &str = \"{name}\";")),
            "{module}"
        );
    };
    named("measure_symbols/mod.rs", "measure-symbols");
    named("cargo_config/mod.rs", "cargo-config");
    let symbols = tracked(&format!("{tools}/measure_symbols/check.rs"));
    assert!(symbols.contains("format!(\"{digest}  passed\\n\")"));
    assert!(symbols.contains("Ok(()) => u8::from(!passed),"));
}

#[test]
fn each_package_is_a_std_only_workspace_of_its_own_and_the_driver_s_executable_is_driver() {
    let check = "campaign-perf/bench/check/Cargo.toml";
    for manifest in [DRIVER, check] {
        let text = tracked(manifest);
        assert!(text.lines().any(|line| line == "[workspace]"), "{manifest}");
        let depends = |line: &str| line.starts_with('[') && line.contains("dependencies");
        assert!(!text.lines().any(depends), "{manifest}");
        let lock = tracked(&manifest.replace("Cargo.toml", "Cargo.lock"));
        assert_eq!(lock.matches("[[package]]").count(), 1, "{manifest}");
    }
    let driver = tracked(DRIVER);
    let (_, bin) = driver.split_once("[[bin]]").expect("an executable target");
    assert!(bin.contains(&format!("name = \"{DRIVER_NAME}\"")), "{bin}");
    assert!(bin.contains("path = \"src/main.rs\""), "{bin}");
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
    let run = |arguments: &[&str]| {
        let ran = Command::new(&check)
            .args(arguments)
            .current_dir(&copy)
            .env_clear()
            .output()
            .expect("the check starts");
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        (ran.status.code(), said)
    };
    let unknown = Some(i32::from(UNKNOWN));
    let (code, said) = run(&[
        "verify",
        "--bytes",
        "4096",
        "--seed",
        "1",
        "--limit-s",
        "60",
    ]);
    assert_eq!(code, unknown, "{said}");
    assert!(said.contains("CAMPAIGN_PERF_DEVICE is unset"), "{said}");
    let unread = |arguments: &[&str]| {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        drop(reader);
        let ran = Command::new(&check)
            .args(arguments)
            .current_dir(&copy)
            .env_clear()
            .stderr(writer)
            .output()
            .expect("the check starts");
        ran.status.code()
    };
    let refused = [
        "verify",
        "--bytes",
        "4096",
        "--seed",
        "1",
        "--limit-s",
        "60",
    ];
    assert_eq!(unread(&refused), unknown);
    assert_eq!(unread(&["verify"]), unknown);
    for usage in [
        &[][..],
        &["verify"],
        &["verify", "--bytes", "4096"],
        &["build"],
        &["judge"],
    ] {
        let (code, said) = run(usage);
        assert_eq!(code, unknown, "{usage:?}: {said}");
        assert!(said.contains("usage: check build"), "{usage:?}: {said}");
    }
    let line = crate::recipe::command();
    let section = crate::recipe::SECTION;
    for (recipe, block, count) in [
        ("none.md", "cargo build".to_owned(), 0),
        ("two.md", format!("{line}\n{line}"), 2),
    ] {
        let text = format!("{section}\n\n```bash\n{block}\n```\n");
        fs::write(copy.join(recipe), text).expect("the recipe is written");
        let (code, said) = run(&["build", recipe]);
        assert_eq!(code, Some(1), "{recipe}: {said}");
        let refusal = format!("check build: {recipe}: holds {count} measure build lines");
        assert!(said.starts_with(&refusal), "{recipe}: {said}");
    }
}
