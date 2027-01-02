//! A proven run: what the receipt binds and what both legs saw.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use kestrike_tools::json::Value;
use kestrike_tools::python::say;
use kestrike_tools::text::Text;

use super::support::{
    Call, Done, EXPECT, Fixture, RECORD, TEST, at, chmod, executable, has, json_of, keys, members,
    private_dir, read, sha256, split, text, texts, write,
};
use crate::main_ref_support::{CARRIERS, MAIN, READS, calls_of, link_main, tag_fifo};

/// The settings that a receipt quotes, each with a value of its own. The table and the next one are
/// written by hand: no list of the tool stands behind them.
const QUOTED: [(&str, &str); 12] = [
    ("RUSTFLAGS", "--cfg loom"),
    ("CARGO_ENCODED_RUSTFLAGS", "--cfg=encoded"),
    ("RUSTUP_TOOLCHAIN", "a-named-toolchain"),
    ("RUST_MIN_STACK", "3145728"),
    ("CARGO_BUILD_TARGET", "a-named-target"),
    ("CARGO_UNSTABLE_BUILD_STD", "core,alloc"),
    ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
    ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
    ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "7"),
    ("CARGO_PROFILE_RELEASE_LTO", "thin"),
    ("LOOM_MAX_PREEMPTIONS", "3"),
    ("LOOM_MAX_BRANCHES", "4096"),
];

/// The other variables that the runner records of a leg, which a receipt names alone, with one under the
/// prefix of a private variable. The fixture sets `RUSTC` itself.
const NAMED: [&str; 10] = [
    "RUST_BACKTRACE",
    "SPDK_PKG_CONFIG_PATH",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "ASAN_OPTIONS",
    "LOOM_CHECKPOINT_FILE",
    "GITHUB_RUN_ID",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_JOB",
    "KESTRIKE_A_TOKEN",
];

/// The run is proven under the fixture's own environment, which holds no setting of a caller's, and the
/// receipt binds both legs as it does under the environment that holds every name the runner records.
#[test]
fn a_red_base_and_a_green_head_are_proven_under_the_fixture_s_own_environment() {
    proven_and_bound(false);
}

#[test]
fn a_red_base_and_a_green_head_are_proven_and_the_receipt_binds_both_legs() {
    proven_and_bound(true);
}

/// The proven run of the fixture and what its receipt binds. Where `populated` holds, the run's
/// environment holds each name of [`QUOTED`] and of [`NAMED`], and the receipt's names are held to the two
/// tables. Under the fixture's own environment each name of the receipt is held to the leg's own record:
/// a setting shows what that record holds, and every other name shows null.
fn proven_and_bound(populated: bool) {
    let fx = Fixture::new();
    let done = fx.run(|call| {
        call.cargo = Some(String::new());
        let mut env = fx.path_env(&fx.state);
        if populated {
            env.extend(QUOTED.map(|(name, value)| (name.into(), value.into())));
            env.extend(NAMED.map(|name| {
                // The runtime of the address sanitizer reads its own variable, so that one holds an option it
                // knows.
                let value = if name == "ASAN_OPTIONS" {
                    "verbosity=0"
                } else {
                    "harmless-mark"
                };
                (name.into(), value.into())
            }));
            env.push(("RUSTFLAGS_OTHER".into(), "harmless-mark".into()));
        }
        call.env = Some(env);
        call.input = b"the command's standard input\n".to_vec();
    });
    assert_eq!(done.code, 0, "{}", done.shown());
    assert_eq!(
        done.stdout,
        format!(
            "red-green: {TEST} failed on {} with \"{EXPECT}\" and passed on {}\n",
            &fx.base[..12],
            &fx.head[..12]
        )
    );
    let (path, receipt) = fx.receipt(&done);
    let run = path
        .parent()
        .expect("the receipt stands in its run directory");
    assert_eq!(
        run.parent(),
        Some(fx.repo.join("target/red-green").as_path())
    );
    assert_eq!(
        [
            text(at(&receipt, "base")),
            text(at(&receipt, "head")),
            text(at(&receipt, "result"))
        ],
        [fx.base.clone(), fx.head.clone(), "proven".to_owned()]
    );
    let blob = fx.git(&["rev-parse", &format!("{}:table_tests.rs", fx.head)]);
    assert_eq!(
        json_of(at(&receipt, "carried")),
        format!("[{{\"blob\":\"{blob}\",\"path\":\"table_tests.rs\"}}]")
    );
    assert_eq!(
        keys(&receipt),
        [
            "base",
            "cargo_target_dir",
            "carried",
            "command",
            "expect",
            "head",
            "legs",
            "package",
            "release",
            "result",
            "target",
            "test",
            "tool",
            "watchdog_seconds"
        ]
    );
    let image = std::env::current_exe().expect("the test executable is known");
    assert_eq!(
        text(at(at(&receipt, "tool"), "executable")),
        sha256(&image),
        "the role's receipt digests the test executable it runs"
    );
    for (leg, commit, code, verdict, dirty) in [
        (
            "base",
            &fx.base,
            "1",
            "reproduced: reproduced on attempt 1",
            "true",
        ),
        (
            "head",
            &fx.head,
            "0",
            "not reproduced in 1 attempts",
            "false",
        ),
    ] {
        let entry = at(at(&receipt, "legs"), leg);
        let artifact = PathBuf::from(text(at(entry, "artifact")));
        assert_eq!(
            artifact.parent().and_then(|parent| parent.parent()),
            Some(run)
        );
        assert_eq!(text(at(entry, "sha256")), sha256(&artifact));
        assert_eq!(json_of(at(entry, "exit")), code);
        assert_eq!(text(at(entry, "verdict")), verdict);
        assert!(
            json_of(at(entry, "seconds"))
                .parse::<f64>()
                .expect("seconds")
                > 0.0
        );
        for stream in ["stdout", "stderr"] {
            let output = artifact.with_file_name(format!("attempt-1.{stream}"));
            assert_eq!(
                text(at(at(entry, "attempt_sha256"), stream)),
                sha256(&output)
            );
        }
        let record = kestrike_tools::json::parse(&read(&artifact)).expect("JSON");
        // The command of the receipt names no variable, so the settings that a repeat needs stand here. Any
        // other variable of the leg is named alone: its value stands in the leg's own file. No failure here
        // prints a value that the case inherited.
        let (environment, recorded) = (at(entry, "environment"), at(&record, "environment"));
        assert_eq!(keys(environment), keys(recorded));
        if populated {
            assert_eq!(text(at(environment, "RUSTFLAGS")), "--cfg loom");
            assert_eq!(
                text(at(environment, "RUSTUP_TOOLCHAIN")),
                "a-named-toolchain"
            );
            assert_eq!(json_of(at(environment, "KESTRIKE_A_TOKEN")), "null");
            assert!(read(&artifact).contains("harmless-mark"));
            assert!(
                *at(recorded, "KESTRIKE_A_TOKEN") == Value::String(Text::from("harmless-mark")),
                "the runner's record does not hold KESTRIKE_A_TOKEN as the fixture sets it"
            );
            for name in QUOTED.map(|(name, _)| name).iter().chain(&NAMED) {
                assert!(has(environment, name), "the receipt does not name {name}");
            }
        }
        // The fixture sets `RUSTC` itself, under either environment.
        assert!(has(environment, "RUSTC"), "the receipt does not name RUSTC");
        // A name that only begins as a setting does is none of the runner's.
        assert!(!has(environment, "RUSTFLAGS_OTHER"));
        for name in keys(environment) {
            let quoted = QUOTED.iter().find(|(quoted, _)| *quoted == name);
            let shown = match quoted {
                Some((_, value)) if populated => Value::String(Text::from(*value)),
                // Under the fixture's own environment a setting holds what the host gave the case. The leg's
                // own record says what, and no line of a failure prints it.
                Some(_) => at(recorded, &name).clone(),
                None => Value::Null,
            };
            assert!(
                *at(environment, &name) == shown,
                "the receipt shows {name} otherwise than the table or the leg's record has it"
            );
        }
        let fields: Vec<String> = [
            "revision",
            "test_id",
            "attempts_requested",
            "watchdog_seconds",
            "release",
            "package",
            "target",
            "dirty",
            "untracked",
        ]
        .iter()
        .map(|name| json_of(at(&record, name)))
        .collect();
        assert_eq!(
            fields,
            [
                format!("\"{commit}\""),
                format!("\"{TEST}\""),
                "1".to_owned(),
                "30.0".to_owned(),
                "false".to_owned(),
                "\"kestrike\"".to_owned(),
                "\"lib\"".to_owned(),
                dirty.to_owned(),
                "[]".to_owned(),
            ]
        );
    }
    assert!(fx.attempt_output(&receipt, "stdout").contains(EXPECT));
    assert_eq!(
        texts(at(at(at(&receipt, "legs"), "base"), "expect_streams")),
        ["stdout"]
    );
    let command = split(&text(at(&receipt, "command")));
    assert_eq!(
        command,
        [
            "bash".to_owned(),
            "scripts/tool.sh".to_owned(),
            "red-green".to_owned(),
            "--package=kestrike".to_owned(),
            "--target=lib".to_owned(),
            format!("--test={TEST}"),
            format!("--expect={EXPECT}"),
            "--carry=table_tests.rs".to_owned(),
            format!("--base={}", fx.base),
            format!("--head={}", fx.head),
            "--watchdog=30.0".to_owned(),
        ]
    );
    assert_eq!(
        members(&fx.tree_of("base")),
        [
            (".gitignore", "/target\n"),
            ("Cargo.toml", "[package]\n"),
            ("table.rs", "unfixed\n"),
            ("table_tests.rs", "#[test]\n"),
        ]
        .map(|(path, content)| (path.to_owned(), content.to_owned()))
        .into_iter()
        .collect()
    );
    let builds = fx.builds();
    assert_eq!(fx.build_legs(), ["base", "head"]);
    let build_dir = fx
        .repo
        .join("target/red-green/build")
        .to_string_lossy()
        .into_owned();
    for build in &builds {
        assert_eq!(
            [
                text(at(build, "target_dir")),
                text(at(build, "build_dir")),
                json_of(at(build, "lock_held"))
            ],
            [build_dir.clone(), build_dir.clone(), "true".to_owned()]
        );
        assert_eq!(text(at(build, "stdin")), "");
    }
    let argv: Vec<Vec<String>> = builds
        .iter()
        .map(|build| texts(at(build, "argv")))
        .collect();
    assert_eq!(argv[0], argv[1]);
    assert_eq!(argv[0][..4], ["test", "-p", "kestrike", "--lib"]);
    fx.assert_checkout_unchanged();
}

/// A post-checkout hook in the checkout runs in no leg worktree: the base, which holds the fix marker
/// that the hook would remove, passes and is refused as such, and the hook's log stays absent.
#[test]
fn a_checkout_hook_never_runs_in_a_leg_worktree() {
    let fx = Fixture::new();
    let head = fx.commit(&[(b"notes.txt", "a later head file\n")]);
    let log = fx.state.join("hook.log");
    let hook = fx.repo.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().expect("a parent")).expect("made");
    executable(
        &hook,
        &format!(
            "#!/bin/sh\necho \"$PWD\" >> \"{}\"\ncase \"$PWD\" in */base) rm -f fix.marker;; esac\n",
            log.display()
        ),
    );
    let done = fx.run(|call| {
        call.base = Some(fx.head.clone());
        call.head = Some(head.clone());
    });
    assert_eq!(done.code, 1, "{}", done.shown());
    assert!(
        done.stdout
            .starts_with("red-green refused: the test passes on the base: "),
        "{}",
        done.stdout
    );
    assert!(!log.exists(), "a post-checkout hook ran in a leg worktree");
    assert!(members(&fx.tree_of("base")).contains_key("fix.marker"));
    fx.assert_checkout_unchanged();
    // The control: the same worktree step with the checkout's hooks runs the hook.
    let control = fx.root.join("control");
    fx.git(&[
        "worktree",
        "add",
        "--quiet",
        "--detach",
        &control.to_string_lossy(),
        &fx.head,
    ]);
    assert!(log.exists(), "the hook runs where hooks are enabled");
    fx.git(&["worktree", "remove", "--force", &control.to_string_lossy()]);
}

/// The legs run in worktrees of two commits, so a change of the checkout that no commit holds is in
/// neither. The run says so once on standard error, for a tracked file changed in the working tree and
/// for one changed in the index alone, and goes on to the result of the two commits. An untracked file,
/// which a later commit has to name first, adds no line, and neither does a Git whose look at the changes
/// ends above 0. Standard error holds the line, where it comes, and the receipt's own, and nothing else.
/// The run refreshes no entry of the index, whose bytes are read on both sides of the whole run, ahead of
/// any other Git: a tracked file with its old bytes and another time stands in each row.
#[test]
fn uncommitted_changes_of_the_checkout_are_named_and_the_run_goes_on() {
    const LINE: &str = "red-green: tracked changes of this checkout are not copied into the two worktrees \
                        that the legs run in\n";
    let mut fx = Fixture::new();
    write(&fx.repo.join("scratch.txt"), "untracked\n");
    for (at, (name, told)) in [
        ("untracked", 0),
        ("working", 1),
        ("staged", 1),
        ("failed", 0),
    ]
    .into_iter()
    .enumerate()
    {
        if name == "working" {
            write(&fx.repo.join("table.rs"), "a later fix\n");
        }
        if name == "staged" {
            fx.git(&["add", "table.rs"]);
        }
        fx.status = fx.git(&["status", "--porcelain"]);
        let env = (name == "failed").then(|| {
            fx.git_wrapper(
                "case \"$*\" in *' status '*) echo ' M table.rs'; exit 1;; esac\nexec GIT \"$@\"\n",
            )
        });
        let notes = fs::File::options()
            .write(true)
            .open(fx.repo.join("notes.txt"));
        let time = UNIX_EPOCH + Duration::from_secs(1_000_000_000 + at as u64);
        notes
            .expect("a tracked file")
            .set_modified(time)
            .expect("another time");
        let index = fx.repo.join(".git/index");
        let bytes = fs::read(&index).expect("the index");
        let done = fx.run(|call| call.env = env.or(call.env.take()));
        assert!(
            bytes == fs::read(&index).expect("the index"),
            "{name}: the run wrote the index"
        );
        assert_eq!(done.code, 0, "{name}: {}", done.shown());
        assert_eq!(
            done.stderr.matches(LINE).count(),
            told,
            "{name}: {}",
            done.shown()
        );
        let (receipt, _) = fx.receipt(&done);
        let lines = format!("{}receipt: {}\n", LINE.repeat(told), receipt.display());
        assert_eq!(done.stderr, lines, "{name}");
        fx.assert_checkout_unchanged();
    }
}

/// A line on the checkout's open changes that standard error does not take ends the run there. The
/// checkout holds a changed tracked file, and `/dev/full` takes no byte of the line: the command exits 1,
/// builds no leg and writes no receipt, so nothing of that line can stand ahead of a `receipt: PATH` line.
/// A command that drops the failed write builds both legs and writes the receipt before it exits 1 at the
/// receipt's own line. That is the run of a clean checkout, which has no such line: it comes to both legs
/// and to its receipt, and ends 1 at the receipt's line.
#[test]
fn a_line_on_open_changes_that_standard_error_refuses_ends_the_run_ahead_of_its_legs() {
    for open in [true, false] {
        let mut fx = Fixture::new();
        if open {
            write(&fx.repo.join("table.rs"), "a later fix\n");
            fx.status = fx.git(&["status", "--porcelain"]);
        }
        let done = fx
            .spawn_tool_after(&Call::default(), "exec 2>/dev/full")
            .finish();
        assert_eq!(done.code, 1, "open changes: {open}: {}", done.shown());
        assert_eq!(done.stdout, "", "open changes: {open}: {}", done.shown());
        let legs: &[&str] = if open { &[] } else { &["base", "head"] };
        assert_eq!(fx.build_legs(), legs, "open changes: {open}");
        assert_eq!(
            fx.receipts().len(),
            usize::from(!open),
            "open changes: {open}"
        );
        fx.assert_checkout_unchanged();
    }
}

/// A named head, package, integration target, release profile and build directory reach both legs: the
/// default base is the merge base with `refs/remotes/origin/main`, a `--cargo` without a directory
/// part runs from `PATH`, and the invoking checkout's index and working tree stay as they were. Each
/// release leg builds at 16 codegen units with link-time optimization off, whatever values the invoking
/// environment names, and the receipt holds the values the leg's own record names.
#[test]
fn a_named_head_package_target_release_and_build_directory_reach_both_legs() {
    let mut fx = Fixture::new();
    fx.git(&["checkout", "-q", "-b", "side", &fx.base]);
    let later = fx.commit(&[(b"table_tests.rs", "#[test] later\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &later]);
    write(&fx.repo.join("table_tests.rs"), "staged\n");
    fx.git(&["add", "table_tests.rs"]);
    write(&fx.repo.join("table_tests.rs"), "working\n");
    write(&fx.repo.join("scratch.txt"), "untracked\n");
    fx.status = fx.git(&["status", "--porcelain"]);
    let staged = fx.git(&["rev-parse", ":table_tests.rs"]);
    let binaries = fx.root.join("bin");
    private_dir(&binaries);
    symlink(fx.state.join("cargo"), binaries.join("-cargo")).expect("linked");
    let elsewhere = fx.root.join("elsewhere");
    let mut env = fx.path_env(&binaries);
    env.push(("CARGO_TARGET_DIR".into(), "../shared".into()));
    env.push(("CARGO_BUILD_BUILD_DIR".into(), elsewhere.into_os_string()));
    env.push(("CARGO_PROFILE_RELEASE_CODEGEN_UNITS".into(), "1".into()));
    env.push(("CARGO_PROFILE_RELEASE_LTO".into(), "fat".into()));
    let done = fx.red_green(&Call {
        extra: vec!["--release".into()],
        package: "fixture-pkg".to_owned(),
        target: "table_it".to_owned(),
        base: Some(String::new()),
        cargo: Some("-cargo".to_owned()),
        env: Some(env),
        ..Call::default()
    });
    assert_eq!(done.code, 0, "{}", done.shown());
    let (_, receipt) = fx.receipt(&done);
    let target = fx
        .root
        .join("shared/red-green")
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        [
            text(at(&receipt, "base")),
            text(at(&receipt, "head")),
            json_of(at(&receipt, "release")),
            text(at(&receipt, "cargo_target_dir")),
        ],
        [
            fx.base.clone(),
            fx.head.clone(),
            "true".to_owned(),
            target.clone()
        ]
    );
    let blob = fx.git(&["rev-parse", &format!("{}:table_tests.rs", fx.head)]);
    assert_eq!(
        json_of(at(&receipt, "carried")),
        format!("[{{\"blob\":\"{blob}\",\"path\":\"table_tests.rs\"}}]")
    );
    for (leg, commit) in [("base", &fx.base), ("head", &fx.head)] {
        let artifact = PathBuf::from(text(at(at(at(&receipt, "legs"), leg), "artifact")));
        let record = kestrike_tools::json::parse(&read(&artifact)).expect("JSON");
        assert_eq!(
            [
                text(at(&record, "revision")),
                json_of(at(&record, "release")),
                text(at(&record, "package")),
                text(at(&record, "target")),
            ],
            [
                commit.clone(),
                "true".to_owned(),
                "fixture-pkg".to_owned(),
                "table_it".to_owned()
            ]
        );
        for (variable, member, value) in [
            ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "codegen_units", "16"),
            ("CARGO_PROFILE_RELEASE_LTO", "lto", "false"),
        ] {
            assert_eq!(
                [
                    text(at(at(&record, "environment"), variable)),
                    text(at(at(at(&receipt, "legs"), leg), member)),
                ],
                [value, value],
                "{leg}"
            );
        }
    }
    assert_eq!(text(at(&fx.tree_of("base"), "table_tests.rs")), "#[test]\n");
    let builds = fx.builds();
    for build in &builds {
        assert_eq!(text(at(build, "units")), "16");
        assert_eq!(text(at(build, "lto")), "false");
        let argv = texts(at(build, "argv"));
        assert_eq!(
            argv[..5],
            ["test", "-p", "fixture-pkg", "--test", "table_it"]
        );
        assert!(argv.contains(&"--release".to_owned()));
        assert_eq!(
            [text(at(build, "target_dir")), text(at(build, "build_dir"))],
            [target.clone(), target.clone()]
        );
    }
    assert_eq!(builds.len(), 2);
    let command = split(&text(at(&receipt, "command")));
    assert!(
        command.contains(&"--release".to_owned()) && command.contains(&"--cargo=-cargo".to_owned())
    );
    assert_eq!(
        (
            fx.git(&["rev-parse", ":table_tests.rs"]),
            read(&fx.repo.join("table_tests.rs"))
        ),
        (staged, "working\n".to_owned())
    );
    fx.assert_checkout_unchanged();
}

/// The default base is the merge base with `refs/remotes/origin/main` and the default head `HEAD`,
/// and the tool resolves a relative `--artifacts` and a `--cargo` with a directory part against the
/// invoking directory, in the receipt's command too.
#[test]
fn the_default_base_is_the_merge_base_and_relative_paths_are_anchored_at_the_invoking_directory() {
    let fx = Fixture::new();
    let side = fx.git(&[
        "commit-tree",
        &format!("{}^{{tree}}", fx.base),
        "-p",
        &fx.base,
        "-m",
        "side",
    ]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &side]);
    let later = fx.commit(&[(b"notes.txt", "a later head\n")]);
    let done = fx.red_green(&Call {
        extra: vec!["--artifacts".into(), "../receipts".into()],
        base: Some(String::new()),
        head: Some(String::new()),
        cargo: Some("../state/cargo".to_owned()),
        ..Call::default()
    });
    assert_eq!(done.code, 0, "{}", done.shown());
    let (path, receipt) = fx.receipt(&done);
    assert_eq!(
        path.parent().and_then(|run| run.parent()),
        Some(fx.root.join("receipts").as_path())
    );
    assert_eq!(
        [text(at(&receipt, "base")), text(at(&receipt, "head"))],
        [fx.base.clone(), later]
    );
    for leg in ["base", "head"] {
        assert!(PathBuf::from(text(at(at(at(&receipt, "legs"), leg), "artifact"))).is_file());
    }
    assert_eq!(fx.build_legs(), ["base", "head"]);
    let command = split(&text(at(&receipt, "command")));
    assert!(command.contains(&format!(
        "--artifacts={}",
        fx.root.join("receipts").display()
    )));
    assert!(command.contains(&format!("--cargo={}", fx.state.join("cargo").display())));
    fx.assert_checkout_unchanged();
}

fn assert_proven(fx: &Fixture, done: &Done, head: &str) {
    assert_eq!(done.code, 0, "{}", done.shown());
    let (_, receipt) = fx.receipt(done);
    assert_eq!(
        [text(at(&receipt, "base")), text(at(&receipt, "head"))],
        [fx.base.as_str(), head]
    );
    assert_eq!(fx.build_legs(), ["base", "head"]);
    fx.assert_checkout_unchanged();
}

/// The fixture holds the remote-tracking ref at its base. Placing `shadow` at the head makes selection
/// of the wrong ref observable: a base that is the head is rejected, and the receipt of a proven run
/// names the base it took.
fn shadowed(shadow: &str) {
    let fx = Fixture::new();
    fx.git(&["update-ref", shadow, &fx.head]);
    let done = fx.run(|call| call.base = Some(String::new()));
    assert_proven(&fx, &done, &fx.head);
}

/// A tag `origin/main` at the head, which Git reads ahead of the remote-tracking ref for the short
/// name, leaves the default base at the commit the remote-tracking ref names.
#[test]
fn a_tag_named_origin_main_at_the_head_leaves_the_default_base_at_the_remote_tracking_ref() {
    shadowed("refs/tags/origin/main");
}

#[test]
fn a_branch_named_origin_main_at_the_head_leaves_the_default_base_at_the_remote_tracking_ref() {
    shadowed("refs/heads/origin/main");
}

/// Git gives the exact remote-tracking ref precedence over a branch or tag that carries its full
/// name.
#[test]
fn a_ref_that_carries_the_full_name_at_the_head_leaves_the_default_base_at_the_remote_tracking_ref()
{
    for carrier in CARRIERS {
        shadowed(carrier);
    }
}

/// The remote-tracking ref is a symbolic link whose text names the branch at the fixture's base, the
/// form Git writes under `core.preferSymlinkRefs`. A listing of refs can leave the link out, and a
/// read by the exact name follows it to that branch.
#[test]
fn a_remote_tracking_ref_stored_as_a_symbolic_link_names_the_default_base() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", MAIN, &fx.base]);
    fx.git(&["update-ref", "refs/heads/early", &fx.base]);
    link_main(&fx.repo.join(".git"), "refs/heads/early");
    let done = fx.run(|call| call.base = Some(String::new()));
    assert_proven(&fx, &done, &fx.head);
}

/// The remote-tracking ref stands at a commit beside the head, and a FIFO stands at the loose path
/// of a tag named by that commit's ID. A lookup of a ref spelled as the ID opens the FIFO, and its
/// read waits while the case holds the FIFO open. The tool runs `git merge-base` with
/// `core.warnAmbiguousRefs` off, so Git accepts the ID at once and the run is proven from the
/// fixture's base. The merge base is the fixture's base, another ID than the FIFO's name, because the
/// tool's later Git calls perform ref lookup on the merge base's ID. On timeout, the harness kills
/// the run's process group, which holds the blocked Git child, and fails the case.
#[test]
fn a_fifo_at_the_tag_path_of_the_ref_s_id_leaves_the_merge_base_call_to_return() {
    let fx = Fixture::new();
    let tree = format!("{}^{{tree}}", fx.base);
    let tip = fx.git(&["commit-tree", &tree, "-p", &fx.base, "-m", "main moves on"]);
    fx.git(&["update-ref", MAIN, &tip]);
    let _held = tag_fifo(&fx.repo.join(".git"), &tip);
    let done = fx.red_green_grouped(&Call {
        base: Some(String::new()),
        ..Call::default()
    });
    assert_proven(&fx, &done, &fx.head);
}

/// The stand-in Git records each call. The run without `--base` makes one
/// `show-ref --verify --hash` call for the remote-tracking ref, passes that ref's ID and the head's
/// ID to `git merge-base` in that order and uses the returned ID directly. With `--base`, the run
/// uses `rev-parse` on the named base as its sole base lookup and uses the resolved commit for the
/// proof.
#[test]
fn a_named_base_starts_no_read_of_the_remote_tracking_ref() {
    let fx = Fixture::new();
    let env = fx.git_wrapper(&format!("{RECORD}exec GIT \"$@\"\n"));
    let record = fx.state.join("git_calls");
    let resolved =
        |rev: &str| format!("rev-parse --verify --quiet --end-of-options {rev}^{{commit}}");
    let (head, base) = (resolved(&fx.head), resolved(&fx.base));
    let (top, probe) = ("rev-parse --show-toplevel", "rev-parse HEAD");
    let merged = format!("merge-base {} {}", fx.base, fx.head);
    let ancestry = format!("merge-base --is-ancestor {} {}", fx.base, fx.head);
    let done = fx.run(|call| {
        call.base = Some(String::new());
        call.env = Some(env.clone());
    });
    assert_proven(&fx, &done, &fx.head);
    let calls = read(&record);
    assert_eq!(calls_of(&calls, "show-ref"), READS[..1], "{calls}");
    assert_eq!(
        calls_of(&calls, "merge-base"),
        [merged.as_str(), ancestry.as_str()],
        "{calls}"
    );
    assert_eq!(
        calls_of(&calls, "rev-parse"),
        [top, head.as_str(), top, probe, top, probe],
        "{calls}"
    );
    fs::remove_file(&record).expect("the record is cleared");
    fx.clear_builds();
    let done = fx.run(|call| call.env = Some(env));
    assert_proven(&fx, &done, &fx.head);
    let calls = read(&record);
    assert_eq!(
        calls_of(&calls, "rev-parse"),
        [top, head.as_str(), base.as_str(), top, probe, top, probe],
        "{calls}"
    );
    assert_eq!(
        calls_of(&calls, "merge-base"),
        [ancestry.as_str()],
        "{calls}"
    );
    assert_eq!(calls_of(&calls, "show-ref"), [""; 0], "{calls}");
}

/// A loose ref in a directory of mode 0300 opens by its name while the directory's entries stay
/// hidden from a listing. A user who can list such a directory, as root can, ends the case early.
#[test]
fn a_remote_tracking_ref_in_a_directory_that_cannot_be_listed_names_the_default_base() {
    let fx = Fixture::new();
    let directory = fx.repo.join(".git/refs/remotes/origin");
    chmod(&directory, 0o300);
    if fs::read_dir(&directory).is_ok() {
        return;
    }
    assert!(fs::read(directory.join("main")).is_ok());
    let done = fx.run(|call| call.base = Some(String::new()));
    chmod(&directory, 0o700);
    assert_proven(&fx, &done, &fx.head);
}

/// Deleting the remote-tracking ref behind its read exposes a second lookup: Git would resolve the
/// same name to the branch at the head, and the run rejects a base equal to the head.
#[test]
fn a_ref_deleted_behind_its_read_leaves_the_base_the_read_named() {
    let fx = Fixture::new();
    fx.git(&["update-ref", CARRIERS[0], &fx.head]);
    let dropping = format!(
        "case \"$1\" in show-ref) id=$(GIT \"$@\") || exit\n\
         GIT update-ref -d {MAIN} || exit 97\nprintf '%s\\n' \"$id\"\nexit 0;;\nesac\n\
         exec GIT \"$@\"\n"
    );
    let env = fx.git_wrapper(&dropping);
    let done = fx.run(|call| {
        call.base = Some(String::new());
        call.env = Some(env);
    });
    assert_proven(&fx, &done, &fx.head);
    assert_eq!(
        fx.git(&["for-each-ref", MAIN]),
        "",
        "the stand-in deleted the ref"
    );
}

/// The tag `origin/main` stands at the fixture's base and the remote-tracking ref at its head, below
/// a later head, so a receipt naming the fixture's base shows that `--base origin/main` reached Git
/// for tag resolution.
#[test]
fn a_named_base_is_used_beside_a_tag_named_origin_main() {
    let fx = Fixture::new();
    let later = fx.commit(&[(b"notes.txt", "a later head\n")]);
    fx.git(&["update-ref", MAIN, &fx.head]);
    fx.git(&["update-ref", "refs/tags/origin/main", &fx.base]);
    let done = fx.run(|call| {
        call.base = Some("origin/main".to_owned());
        call.head = Some(later.clone());
    });
    assert_proven(&fx, &done, &later);
}

/// A Cargo home that all users can write is used as the environment provides it: the run proves.
#[test]
fn a_cargo_home_another_user_can_write_is_used_as_the_environment_provides_it() {
    let fx = Fixture::new();
    let home = fx.root.join("cargo-home");
    private_dir(&home);
    chmod(&home, 0o777);
    let done = fx.red_green(&Call {
        env: Some(fx.with_env(&[("CARGO_HOME", home.as_os_str())])),
        ..Call::default()
    });
    assert_eq!(done.code, 0, "{}", done.shown());
}

/// A receipt directory whose name holds an escape sequence is printed escaped on the `receipt: ` line,
/// and the receipt stands under it.
#[test]
fn a_path_with_control_characters_is_printed_escaped() {
    let fx = Fixture::new();
    let erasing = fx.root.join("e\u{1b}[2Kx");
    let done = fx.red_green(&Call {
        extra: vec!["--artifacts".into(), erasing.clone().into_os_string()],
        ..Call::default()
    });
    assert_eq!(done.code, 0, "{}", done.shown());
    assert!(!done.stderr.contains('\u{1b}'));
    assert!(done.stderr.contains("receipt: "));
    let receipts = fs::read_dir(&erasing)
        .expect("lists")
        .filter(|entry| {
            entry
                .as_ref()
                .is_ok_and(|entry| entry.path().join("receipt.json").is_file())
        })
        .count();
    assert_eq!(receipts, 1);
}

/// A result line escapes each control character, C1 controls and the line and paragraph separators
/// among them, as Python's `repr` writes it.
#[test]
fn a_result_line_escapes_control_characters() {
    let mut out = Vec::new();
    say(
        &mut out,
        &Text::from("a\u{1b}[100Db\u{8}c\u{7f}d\u{9b}e\tf\u{2028}g"),
    )
    .expect("written");
    assert_eq!(
        String::from_utf8(out).expect("UTF-8"),
        "a\\x1b[100Db\\x08c\\x7fd\\x9be\\tf\\u2028g\n"
    );
}
