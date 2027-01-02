#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::environ::Environ;
use kestrike_tools::json::{self, Value};
use kestrike_tools::judge_quint::{bound_files, minted};
use kestrike_tools::text::Text;

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const WITHIN: Duration = Duration::from_secs(300);
const WORDS: [&str; 14] = [
    "trees",
    "installed",
    "identity",
    "judge",
    "pins",
    "shard",
    "artifact",
    "host-run",
    "derive",
    "model-files",
    "blocked-cases",
    "outcomes",
    "properties",
    "sources",
];
const RUN_VARIABLES: [&str; 4] = [
    "GITHUB_RUN_ID",
    "GITHUB_RUN_ATTEMPT",
    "QUINT_HOST_RUN",
    "GITHUB_JOB",
];
/// The variables that name a run.
type Variables = &'static [(&'static str, &'static str)];
/// A GitHub run, whose shards are the two that the workflow starts.
const GITHUB: [(&str, &str); 2] = [("GITHUB_RUN_ID", "42"), ("GITHUB_RUN_ATTEMPT", "3")];
/// A host run, whose shards are eight.
const HOST: [(&str, &str); 1] = [("QUINT_HOST_RUN", "host-20261204T112307Z-9f2c61ab")];

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `made` makes a scratch directory of this suite under the scratch root.
fn made() -> Scratch {
    Scratch::within(scratch_root(), "judge-quint")
}

struct Ended {
    code: Option<i32>,
    out: String,
    err: String,
}

fn ran(args: &[&str], variables: &[(&str, &str)]) -> Ended {
    ran_at(&tree(), args, variables)
}

fn ran_at(top: &Path, args: &[&str], variables: &[(&str, &str)]) -> Ended {
    let mut command = Command::new(BINARY);
    command
        .arg(top)
        .arg("judge-quint")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for name in RUN_VARIABLES {
        command.env_remove(name);
    }
    command.envs(variables.iter().copied());
    let mut child = command.spawn().expect("the tool starts");
    let mut out = child.stdout.take().expect("a pipe for standard output");
    let mut err = child.stderr.take().expect("a pipe for standard error");
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        out.read_to_string(&mut text).map(|_| text)
    });
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        err.read_to_string(&mut text).map(|_| text)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait().expect("the tool's status reads") {
            Some(status) => break status,
            None if started.elapsed() > WITHIN => {
                child.kill().expect("the late tool is killed");
                child.wait().expect("the killed tool is reaped");
                panic!("judge-quint {args:?} ran past {WITHIN:?}");
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    Ended {
        code: status.code(),
        out: reader
            .join()
            .expect("the reader ends")
            .expect("standard output is UTF-8"),
        err: errors
            .join()
            .expect("the reader ends")
            .expect("standard error is UTF-8"),
    }
}

fn last_line(text: &str) -> &str {
    text.lines().last().unwrap_or_default()
}

/// The help offers `--shard` no list of indices, in its usage line and among its options: the run
/// that the environment names holds the index to its kind.
#[test]
fn help_names_the_fourteen_words_with_nothing_on_standard_error() {
    let ended = ran(&["-h"], &[]);
    assert_eq!((ended.code, ended.err.as_str()), (Some(0), ""));
    let listed = format!("{{{}}}", WORDS.join(","));
    assert!(ended.out.contains(&listed), "{}", ended.out);
    assert_eq!(
        ended.out.matches("--shard SHARD").count(),
        2,
        "{}",
        ended.out
    );
    assert_eq!(ended.out.matches("--shard {").count(), 0, "{}", ended.out);
}

#[test]
fn a_word_outside_the_fourteen_and_a_word_without_its_arguments_exit_2() {
    let rows = [
        (
            vec!["frobnicate"],
            "judge-quint: error: argument command: invalid choice: 'frobnicate'",
        ),
        (vec!["shard"], "judge-quint: error: shard needs --shard"),
        (
            vec!["artifact"],
            "judge-quint: error: artifact needs --shard",
        ),
        (
            vec!["judge", "--shard", "0", "--evidence", "x"],
            "judge-quint: error: --shard selects a shard, names its artifact or records its producer identity",
        ),
        (
            vec!["identity", "--java", "j"],
            "judge-quint: error: identity needs its arguments; see the usage",
        ),
        (
            vec!["trees", "--node", "", "--modules", "m"],
            "judge-quint: error: trees needs its arguments; see the usage",
        ),
        (
            vec![
                "installed",
                "--node",
                "n",
                "--apalache",
                "a",
                "--modules",
                "m",
            ],
            "judge-quint: error: installed needs its arguments; see the usage",
        ),
        (
            vec!["judge"],
            "judge-quint: error: judge needs its arguments; see the usage",
        ),
        (
            vec!["sources"],
            "judge-quint: error: sources needs --revision",
        ),
        (
            vec!["sources", "--shard", "0", "--revision", ""],
            "judge-quint: error: --shard selects a shard, names its artifact or records its producer identity",
        ),
        (
            vec!["shard", "--shard", "2"],
            "judge-quint: Quint shards require a GitHub run and attempt",
        ),
        (
            vec!["shard", "--shard", "x"],
            "judge-quint: error: argument --shard: invalid int value: 'x'",
        ),
        (
            vec!["host-run", "extra"],
            "judge-quint: error: unrecognized arguments: extra",
        ),
        (
            vec!["derive", "--evidence=x", "--profile=pr"],
            "judge-quint: error: unrecognized arguments: --profile=pr",
        ),
    ];
    for (args, line) in rows {
        let ended = ran(&args, &[]);
        assert_eq!(ended.code, Some(2), "{args:?}");
        assert_eq!(ended.out, "", "{args:?}");
        assert!(
            last_line(&ended.err).starts_with(line),
            "{args:?}: {}",
            ended.err
        );
    }
}

#[test]
fn sources_passes_a_clean_checkout_with_nothing_printed_and_refuses_at_exit_2_with_one_line() {
    let scratch = made();
    let isolated = [
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ];
    let mut init = Command::new("git");
    init.arg("-C")
        .arg(&scratch.0)
        .args(["init", "--quiet", "--template="])
        .envs(isolated);
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            init.env_remove(name);
        }
    }
    let made = init.output().expect("git starts");
    assert!(made.status.success(), "{made:?}");
    let args = ["sources", "--revision", ""];
    let ended = ran_at(&scratch.0, &args, &isolated);
    assert_eq!(
        (ended.code, ended.out.as_str(), ended.err.as_str()),
        (Some(0), "", "")
    );
    fs::create_dir(scratch.0.join("scripts")).expect("the directory is made");
    fs::write(scratch.0.join("scripts/tool.sh"), "").expect("the file is written");
    let ended = ran_at(&scratch.0, &args, &isolated);
    assert_eq!(
        (ended.code, ended.out.as_str(), ended.err.as_str()),
        (
            Some(2),
            "",
            "judge-quint: the sources the Quint lane builds differ from the commit: ?? \
             scripts/tool.sh\n"
        )
    );
}

#[test]
fn trees_digests_the_two_staged_trees_and_refuses_another_tree_with_one_line() {
    let scratch = made();
    let (node, modules) = (scratch.0.join("node"), scratch.0.join("modules"));
    for directory in [&node, &modules] {
        fs::create_dir(directory).expect("the tree is made");
    }
    let ended = ran(
        &[
            "trees",
            "--node",
            node.to_str().expect("a UTF-8 path"),
            "--modules",
            modules.to_str().expect("a UTF-8 path"),
        ],
        &[],
    );
    assert_eq!((ended.code, ended.out.as_str()), (Some(2), ""));
    assert_eq!(ended.err.lines().count(), 1, "{}", ended.err);
    assert!(
        ended
            .err
            .starts_with("judge-quint: the staged node tree digests to "),
        "{}",
        ended.err
    );
}

#[test]
fn host_run_prints_one_name_that_the_judge_reads_as_minted() {
    let ended = ran(&["host-run"], &[]);
    assert_eq!((ended.code, ended.err.as_str()), (Some(0), ""));
    let name = ended.out.strip_suffix('\n').expect("one line");
    assert!(!name.contains('\n'), "{name}");
    assert!(minted(&Text::from(name)).is_some(), "{name}");
}

#[test]
fn artifact_names_the_shards_directory_for_the_one_run_of_its_environment() {
    let host = "host-20261204T112307Z-9f2c61ab";
    let github = [("GITHUB_RUN_ID", "42"), ("GITHUB_RUN_ATTEMPT", "3")];
    let ended = ran(&["artifact", "--shard", "1"], &github);
    assert_eq!(
        (ended.code, ended.out.as_str(), ended.err.as_str()),
        (Some(0), "quint-shard-1-42-3\n", "")
    );
    let ended = ran(&["artifact", "--shard", "0"], &[("QUINT_HOST_RUN", host)]);
    assert_eq!(
        (ended.code, ended.out.as_str()),
        (Some(0), format!("quint-shard-0-{host}\n").as_str())
    );
    let refusals: [(&[(&str, &str)], &str); 3] = [
        (
            &[],
            "judge-quint: Quint shards require a GitHub run and attempt",
        ),
        (
            &[("QUINT_HOST_RUN", host), ("GITHUB_RUN_ATTEMPT", "3")],
            "judge-quint: Quint shards name one run: QUINT_HOST_RUN is set beside GITHUB_RUN_ATTEMPT",
        ),
        (
            &[("QUINT_HOST_RUN", "42")],
            "judge-quint: QUINT_HOST_RUN holds '42', which is no host run's name",
        ),
    ];
    for (variables, line) in refusals {
        let ended = ran(&["artifact", "--shard", "0"], variables);
        assert_eq!(
            (ended.code, ended.out.as_str()),
            (Some(2), ""),
            "{variables:?}"
        );
        assert!(ended.err.starts_with(line), "{}", ended.err);
        assert_eq!(ended.err.lines().count(), 1);
    }
}

/// Each index of a run's kind names its own artifact: the two of a GitHub run and the eight of a
/// host run. A tool that read every index but 1 as 0 names shard 0's directory for a host run's
/// shards 2 to 7, and their evidence would join in shard 0's place.
#[test]
fn each_index_of_a_run_s_kind_names_its_own_artifact() {
    let rows: [(Variables, &str, usize); 2] = [
        (&GITHUB, "42-3", 2),
        (&HOST, "host-20261204T112307Z-9f2c61ab", 8),
    ];
    for (run, named, count) in rows {
        for index in 0..count {
            let ended = ran(&["artifact", "--shard", &index.to_string()], run);
            assert_eq!(
                (ended.code, ended.out.as_str(), ended.err.as_str()),
                (
                    Some(0),
                    format!("quint-shard-{index}-{named}\n").as_str(),
                    ""
                ),
                "{run:?}"
            );
        }
    }
}

/// The listing of each of the `count` shards of `run`, held to strict name order.
fn listed(run: &[(&str, &str)], count: usize) -> Vec<Vec<String>> {
    let names = |index: usize| -> Vec<String> {
        let ended = ran(&["shard", "--shard", &index.to_string()], run);
        assert_eq!(
            (ended.code, ended.err.as_str()),
            (Some(0), ""),
            "shard {index}"
        );
        let listed = ended.out.strip_suffix('\n');
        let listed =
            listed.unwrap_or_else(|| panic!("shard {index}'s listing ends in no line feed"));
        let names: Vec<String> = listed.split('\n').map(str::to_owned).collect();
        let named = |name: &String| !name.is_empty() && !name.contains('\r');
        assert!(
            names.iter().all(named),
            "shard {index} lists a line that is no name"
        );
        let rising = names.windows(2).all(|pair| pair[0] < pair[1]);
        assert!(rising, "shard {index}'s names stand in strict name order");
        names
    };
    (0..count).map(names).collect()
}

/// The names that the registry declares.
fn declared() -> BTreeSet<String> {
    let registry = fs::read_to_string(tree().join("verification/quint/expected.json"))
        .expect("the registry reads");
    let Ok(Value::Object(registry)) = json::parse_unique(&registry) else {
        panic!("the registry is no JSON object");
    };
    let Some(Value::Array(tests)) = registry.get("tests") else {
        panic!("the registry lists no tests");
    };
    tests
        .iter()
        .map(|name| match name {
            Value::String(name) => name.to_string(),
            other => panic!("{other:?} is no name"),
        })
        .collect()
}

#[test]
fn the_two_shards_share_no_name_and_hold_each_name_of_the_registry() {
    let shards = listed(&GITHUB, 2);
    let (first, second) = (&shards[0], &shards[1]);
    let both: BTreeSet<&String> = first.iter().chain(second).collect();
    assert_eq!(
        both.len(),
        first.len() + second.len(),
        "the shards share a name"
    );
    assert_eq!(
        both.into_iter().cloned().collect::<BTreeSet<_>>(),
        declared()
    );
}

/// The eight shards of a host run hold each name of today's registry once, and none is empty.
#[test]
fn the_eight_shards_of_a_host_run_share_no_name_and_hold_each_name_of_the_registry() {
    let shards = listed(&HOST, 8);
    let every: BTreeSet<&String> = shards.iter().flatten().collect();
    let held: usize = shards.iter().map(Vec::len).sum();
    assert_eq!(every.len(), held, "the shards share a name");
    assert_eq!(
        every.into_iter().cloned().collect::<BTreeSet<_>>(),
        declared()
    );
}

/// `shard_names` returns the listing of `shard`: the registry's `tests` names of that parity in
/// name order, each followed by a line feed.
fn shard_names(shard: usize) -> String {
    let registry = fs::read_to_string(tree().join("verification/quint/expected.json"))
        .expect("the registry reads");
    let Ok(Value::Object(registry)) = json::parse_unique(&registry) else {
        panic!("the registry is no JSON object");
    };
    let Some(Value::Array(tests)) = registry.get("tests") else {
        panic!("the registry lists no tests");
    };
    let mut names: Vec<String> = tests
        .iter()
        .map(|name| match name {
            Value::String(name) => name.to_string(),
            other => panic!("{other:?} is no name"),
        })
        .filter(|name| crate::judge_quint_words::shard_of(name, 2) == shard)
        .collect();
    names.sort_unstable();
    names.iter().map(|name| format!("{name}\n")).collect()
}

#[test]
fn a_model_whose_input_text_the_runner_refuses_leaves_the_shard_s_names_as_the_registry_lists_them()
{
    let scratch = made();
    let models = scratch.0.join("quint");
    fs::create_dir(&models).expect("the scratch quint directory is made");
    for entry in fs::read_dir(tree().join("quint")).expect("the models list") {
        let entry = entry.expect("a model entry");
        if entry.file_type().expect("the entry's type").is_file() {
            fs::copy(entry.path(), models.join(entry.file_name())).expect("a model is copied");
        }
    }
    let registry = scratch.0.join("verification/quint");
    fs::create_dir_all(&registry).expect("the scratch registry directory is made");
    fs::copy(
        tree().join("verification/quint/expected.json"),
        registry.join("expected.json"),
    )
    .expect("the registry is copied");
    let replay = models.join("replay.qnt");
    let text = fs::read_to_string(&replay).expect("the replay model reads");
    assert_eq!(text.matches("REPEATS = 2)").count(), 1);
    fs::write(&replay, text.replace("REPEATS = 2)", "REPEATS = 3)")).expect("the model is written");

    let listing = Command::new(BINARY)
        .arg(&scratch.0)
        .args(["quint-check", "cases"])
        .stdin(Stdio::null())
        .output()
        .expect("the runner's tool starts");
    assert_eq!(listing.status.code(), Some(2));
    assert!(listing.stdout.is_empty());
    let sentence = String::from_utf8_lossy(&listing.stderr);
    assert!(
        sentence.starts_with("replay.qnt binds ['REPEATS'] other than the runner's constants"),
        "{sentence}"
    );

    let ended = ran_at(&scratch.0, &["shard", "--shard", "0"], &GITHUB);
    assert_eq!((ended.code, ended.err.as_str()), (Some(0), ""));
    let unaltered = ran(&["shard", "--shard", "0"], &GITHUB);
    assert_eq!((unaltered.code, unaltered.err.as_str()), (Some(0), ""));
    assert!(!unaltered.out.is_empty());
    assert_eq!(ended.out, unaltered.out);
    assert_eq!(ended.out, shard_names(0));
}

#[test]
fn model_files_prints_the_librarys_listing_with_the_judges_sources_behind_it() {
    let ended = ran(&["model-files"], &[]);
    assert_eq!((ended.code, ended.err.as_str()), (Some(0), ""));
    let printed: Vec<&str> = ended.out.lines().collect();
    let environ: Environ = std::env::vars_os().collect();
    let mut seen = BTreeSet::new();
    let listed: Vec<String> = bound_files(&tree(), &environ)
        .expect("the listing")
        .into_iter()
        .filter(|path| seen.insert(path.clone()))
        .map(|path| path.to_str().expect("a UTF-8 path").to_owned())
        .collect();
    assert_eq!(printed, listed);
    assert!(printed.contains(&"quint/session.qnt"));
    for file in kestrike_tools::judge_quint::judge_files() {
        let file = file.to_str().expect("a UTF-8 path");
        assert!(printed.contains(&file), "{file}");
    }
    assert!(printed.contains(&"crates/kestrike-tools/src/judge_quint/view.rs"));
}

#[test]
fn outcomes_prints_each_case_s_expected_word_beside_its_two_properties() {
    let ended = ran(&["outcomes"], &[]);
    assert_eq!((ended.code, ended.err.as_str()), (Some(0), ""));
    let Ok(Value::Object(printed)) = json::parse_unique(&ended.out) else {
        panic!("outcomes prints no JSON object");
    };
    let line = |name: &str| {
        json::line_sorted(
            printed
                .get(name)
                .unwrap_or_else(|| panic!("no case {name}")),
        )
    };
    for (name, wanted) in [
        (
            "simulation",
            r#"{"expected": "ok", "invariant": "safety", "temporal": null}"#,
        ),
        (
            "typecheck",
            r#"{"expected": "ok", "invariant": null, "temporal": null}"#,
        ),
        (
            "allowance-run-mass-invalidation",
            r#"{"expected": "ok", "invariant": "runSafety", "temporal": null}"#,
        ),
        (
            "allowance-mutant-ChargeCountsRetired",
            r#"{"expected": "violation", "invariant": "ChargeCountsRetired", "temporal": null}"#,
        ),
        (
            "detect-declared-progress",
            r#"{"expected": "ok", "invariant": null, "temporal": "declaredProgress"}"#,
        ),
        (
            "broken-progress",
            r#"{"expected": "violation", "invariant": null, "temporal": "progress"}"#,
        ),
    ] {
        assert_eq!(line(name), wanted, "{name}");
    }
    let mut words = BTreeSet::new();
    for (name, case) in printed.iter() {
        let Value::Object(case) = case else {
            panic!("the case {name} is no object");
        };
        let keys: Vec<&str> = case
            .iter()
            .map(|(key, _)| key.to_str().expect("a UTF-8 key"))
            .collect();
        assert_eq!(keys, ["expected", "invariant", "temporal"], "{name}");
        let Some(Value::String(expected)) = case.get("expected") else {
            panic!("the case {name} has no expected word");
        };
        words.insert(expected.to_string());
    }
    assert_eq!(words.into_iter().collect::<Vec<_>>(), ["ok", "violation"]);
}

#[test]
fn properties_refuse_missing_and_unreadable_models() {
    let current = ran(&["properties", "session.qnt"], &[]);
    assert_eq!((current.code, current.err.as_str()), (Some(0), ""));
    let report = json::parse_unique(&current.out).unwrap();
    let Value::Object(report) = report else {
        panic!("expected an object")
    };
    assert!(matches!(report.get("properties"), Some(Value::Array(items)) if !items.is_empty()));
    let no_model = ran(&["properties", "not-a-model.qnt"], &[]);
    assert_eq!((no_model.code, no_model.err.as_str()), (Some(0), ""));
    let Value::Object(unread) = json::parse_unique(&no_model.out).unwrap() else {
        panic!("expected an unreadable document");
    };
    assert_eq!(unread.len(), 1);
    assert!(
        matches!(unread.get("unreadable"), Some(Value::String(reason)) if reason.to_string().contains("not-a-model.qnt"))
    );

    let scratch = made();
    let models = scratch.0.join("quint");
    fs::create_dir(&models).unwrap();
    let missing = ran_at(&scratch.0, &["properties", "session.qnt"], &[]);
    assert_eq!((missing.code, missing.out.as_str()), (Some(2), ""));
    assert!(
        missing.err.contains("No such file or directory"),
        "{}",
        missing.err
    );
    fs::write(models.join("session.qnt"), b"\xff").unwrap();
    let unreadable = ran_at(&scratch.0, &["properties", "session.qnt"], &[]);
    assert_eq!((unreadable.code, unreadable.out.as_str()), (Some(2), ""));
    assert!(
        unreadable.err.to_ascii_lowercase().contains("utf-8"),
        "{}",
        unreadable.err
    );
}

/// The checkout holds the committed models and the committed trace directories: the tool lists the
/// cases of the run table's families from the models under `quint/` and checks the names of a
/// family's committed traces, so a runner that loads is judged with its constants where both stand.
#[test]
fn a_runner_that_fails_to_load_or_to_list_its_cases_is_judged_into_a_report_and_its_receipt() {
    let scratch = made();
    let run = [("GITHUB_RUN_ID", "42"), ("GITHUB_RUN_ATTEMPT", "3")];
    let shards: Vec<String> = ["0", "1"]
        .iter()
        .map(|index| {
            let named = ran(&["artifact", "--shard", index], &run);
            assert_eq!((named.code, named.err.as_str()), (Some(0), ""));
            format!("joined/shards/{}", named.out.trim_end())
        })
        .collect();
    for directory in [
        "quint",
        "verification/quint",
        "loads",
        "fails",
        "lacks/shards/other",
        shards[0].as_str(),
        shards[1].as_str(),
    ] {
        fs::create_dir_all(scratch.0.join(directory)).expect("the directory is made");
    }
    let mut models = 0;
    for entry in fs::read_dir(tree().join("quint")).expect("the models list") {
        let entry = entry.expect("the models list");
        let name = entry.file_name();
        let model = name.to_str().is_some_and(|name| name.ends_with(".qnt"));
        if model && entry.file_type().expect("the entry's kind reads").is_file() {
            fs::copy(entry.path(), scratch.0.join("quint").join(&name)).expect("a model copies");
            models += 1;
        }
    }
    assert!(models > 1, "the checkout holds {models} models");
    let mut traces = 0;
    let mut pending = vec![PathBuf::from("crates/kestrike/src")];
    while let Some(below) = pending.pop() {
        for entry in fs::read_dir(tree().join(&below)).expect("the directory lists") {
            let entry = entry.expect("the directory lists");
            let path = below.join(entry.file_name());
            let kind = entry.file_type().expect("the entry's kind reads");
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file()
                && below
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with("_fixtures"))
            {
                fs::create_dir_all(scratch.0.join(&below)).expect("the directory is made");
                fs::copy(entry.path(), scratch.0.join(&path)).expect("a trace copies");
                traces += 1;
            }
        }
    }
    assert!(traces > 1, "the checkout holds {traces} traces");
    fs::copy(
        tree().join("verification/quint/expected.json"),
        scratch.0.join("verification/quint/expected.json"),
    )
    .expect("the registry is copied");
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .arg("-C")
            .arg(&scratch.0)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git starts");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    let session = scratch.0.join("quint/session.qnt");
    let lookup = scratch.0.join("quint/lookup.qnt");
    let sound = fs::read(&session).unwrap();
    for (file, evidence) in [
        (Some(&session), "fails"),
        (None, "loads"),
        (Some(&lookup), "lacks"),
        (Some(&lookup), "joined"),
    ] {
        fs::write(&session, &sound).unwrap();
        if let Some(file) = file {
            fs::write(file, b"\xff").unwrap();
        }
        git(&["add", "-A"]);
        let joined = evidence != "fails" && evidence != "loads";
        let evidence = scratch.0.join(evidence);
        let path = evidence.to_str().expect("a UTF-8 path");
        let ended = ran_at(
            &scratch.0,
            &["judge", "--evidence", path],
            if joined { &run } else { &[] },
        );
        let read = |name: &str| {
            let text = fs::read_to_string(evidence.join(name)).expect("the file is written");
            match json::parse_unique(&text) {
                Ok(Value::Object(object)) => object,
                _ => panic!("{name} is no JSON object"),
            }
        };
        let (report, receipt) = (read("report.json"), read("receipt.json"));
        let member = |object: &json::Object, key: &str| {
            json::line(object.get(key).unwrap_or_else(|| panic!("no {key}")))
        };
        let reason = match report.get("reason") {
            Some(Value::String(reason)) => reason.to_string(),
            other => panic!("{other:?} is no reason"),
        };
        let Some(Value::Object(bounds)) = receipt.get("bounds") else {
            panic!("the receipt holds no bounds");
        };
        let constants = || {
            let Some(Value::Object(constants)) = bounds.get("constants") else {
                panic!("the loaded runner has constants");
            };
            assert_eq!(member(constants, "FAULTS"), "\"2\"");
        };
        assert_eq!(ended.err, format!("judge-quint: {reason}\n"));
        assert_eq!(member(&receipt, "executions"), "0");
        if evidence.ends_with("lacks") {
            assert_eq!(ended.code, Some(3), "{reason}");
            assert_eq!(member(&report, "code"), "3");
            assert!(
                reason.starts_with("Quint needs precisely this attempt's shard artifacts: "),
                "{reason}"
            );
            constants();
            continue;
        }
        assert_eq!(ended.code, Some(2), "{reason}");
        assert_eq!(member(&report, "verdict"), "\"tool failure\"");
        assert_eq!(member(&receipt, "completion"), "\"tool failure\"");
        if joined {
            assert!(
                reason.contains(&lookup.display().to_string()) && reason.contains("UTF-8"),
                "{reason}"
            );
            constants();
        } else if file.is_none() {
            let unread = format!("unreadable {}/identity.json: ", evidence.display());
            assert!(reason.starts_with(&unread), "{reason}");
            let Some(Value::Object(constants)) = bounds.get("constants") else {
                panic!("the loaded runner has constants");
            };
            assert_eq!(member(constants, "FAULTS"), "\"2\"");
        } else {
            let unloaded = format!(
                "the runner {}/quint gives no cases: {}: ",
                scratch.0.display(),
                session.display()
            );
            assert!(
                reason.starts_with(&unloaded) && reason.contains("UTF-8"),
                "{reason}"
            );
            assert_eq!(member(&report, "cases"), "{}");
            assert_eq!(member(bounds, "constants"), "null");
        }
    }
}

#[test]
fn derive_prints_one_object_of_receipt_and_report_at_exit_0_for_refused_evidence() {
    let scratch = made();
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    let ended = ran(
        &[
            &format!("--evidence={}", evidence.display()),
            "derive",
            "--revision=",
        ],
        &[("GITHUB_RUN_ID", "42"), ("GITHUB_RUN_ATTEMPT", "3")],
    );
    assert_eq!((ended.code, ended.err.as_str()), (Some(0), ""));
    let line = ended.out.strip_suffix('\n').expect("one line");
    let Ok(Value::Object(pair)) = json::parse_unique(line) else {
        panic!("{line} is no JSON object");
    };
    let keys: Vec<String> = pair.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["receipt", "report"]);
    let Some(Value::Object(report)) = pair.get("report") else {
        panic!("the report is no object");
    };
    assert_eq!(json::line(report.get("code").expect("a code")), "2");
    let Some(Value::Object(receipt)) = pair.get("receipt") else {
        panic!("the receipt is no object");
    };
    assert_eq!(receipt.get("revision"), Some(&Value::Null));
    assert_eq!(
        json::line(receipt.get("ci").expect("the receipt's ci")),
        "{\"GITHUB_JOB\": null, \"GITHUB_RUN_ATTEMPT\": \"3\", \"GITHUB_RUN_ID\": \"42\"}"
    );
    assert_eq!(
        fs::read_dir(&evidence)
            .expect("the directory lists")
            .count(),
        0,
        "derive writes no file"
    );
}

#[test]
fn judge_writes_the_report_and_the_receipt_and_exits_with_the_reports_code() {
    let scratch = made();
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    let path = evidence.to_str().expect("a UTF-8 path");
    let ended = ran(&["judge", "--evidence", path, "--revision", "abc"], &[]);
    assert_eq!(ended.code, Some(2));
    let report = fs::read_to_string(evidence.join("report.json")).expect("the report is written");
    let Ok(Value::Object(report)) = json::parse_unique(&report) else {
        panic!("the report is no JSON object");
    };
    let reason = match report.get("reason") {
        Some(Value::String(reason)) => reason.to_string(),
        other => panic!("{other:?} is no reason"),
    };
    assert!(reason.starts_with("unreadable "), "{reason}");
    assert_eq!(ended.err, format!("judge-quint: {reason}\n"));
    assert_eq!(
        ended.out,
        format!("{}\n", json::line_sorted(&Value::Object(report)))
    );
    let receipt =
        fs::read_to_string(evidence.join("receipt.json")).expect("the receipt is written");
    let Ok(Value::Object(receipt)) = json::parse_unique(&receipt) else {
        panic!("the receipt is no JSON object");
    };
    let Some(Value::Object(inputs)) = receipt.get("inputs") else {
        panic!("the receipt holds no inputs");
    };
    let written = fs::read(evidence.join("report.json")).expect("the report reads");
    assert_eq!(
        inputs.get("report.json"),
        Some(&Value::String(
            kestrike_tools::python::hexdigest(&written).into()
        ))
    );
    assert!(
        inputs
            .get("crates/kestrike-tools/src/judge_quint/mod.rs")
            .is_some(),
        "the receipt binds the judge's sources"
    );
    let pins = ran(&["pins", "--evidence", path, "--revision", "abc"], &[]);
    assert_eq!((pins.code, pins.out.as_str()), (Some(2), ""));
    assert_eq!(pins.err, format!("judge-quint: {reason}\n"));
    let missing = scratch.0.join("absent");
    let ended = ran(
        &[
            "judge",
            "--evidence",
            missing.to_str().expect("a UTF-8 path"),
            "--revision",
            "abc",
        ],
        &[],
    );
    assert_eq!((ended.code, ended.out.as_str()), (Some(2), ""));
    assert!(!missing.exists(), "a refused write makes no directory");
}

fn lane() -> String {
    fs::read_to_string(tree().join("scripts/rust-lane.sh")).expect("the lane script reads")
}

#[test]
fn the_lanes_runner_deadline_is_the_judges_shard_deadline() {
    let script = lane();
    let quint = script
        .split_once("\nquint() {")
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .map(|(body, _)| body)
        .expect("the lane defines quint");
    let deadlines: Vec<&str> = quint
        .lines()
        .filter_map(|line| line.strip_prefix("  deadline "))
        .filter_map(|rest| rest.split_once("m ").map(|(minutes, _)| minutes))
        .collect();
    let wanted = kestrike_tools::judge_quint::SHARD_DEADLINE_MINUTES.to_string();
    assert_eq!(deadlines, [wanted.as_str()]);
}

/// The lane asks for a shard's artifact name three times: for its index and for index 0 ahead of
/// its first write, where it ends at an index that the run lacks, and for the name it prints.
#[test]
fn the_lane_and_the_workflows_join_start_the_tool_for_each_of_the_judges_words() {
    let script = lane();
    let starts: Vec<&str> = script
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_once("bash scripts/tool.sh judge-quint "))
        .filter_map(|(_, rest)| rest.split_whitespace().next())
        .collect();
    assert_eq!(
        starts,
        [
            "trees",
            "installed",
            "judge",
            "artifact",
            "artifact",
            "artifact",
            "shard",
            "identity",
            "sources",
            "sources"
        ]
    );
    let workflow = fs::read_to_string(tree().join(".github/workflows/agent-checks.yml"))
        .expect("the workflow reads");
    assert!(workflow.contains(
        "        run: bash scripts/tool.sh judge-quint judge --evidence \"$EVIDENCE\"\n"
    ));
    for text in [&script, &workflow] {
        assert!(!text.contains("scripts/judge-quint.py"));
    }
}
