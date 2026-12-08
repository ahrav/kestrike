#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use crate::fis_support::absent;
use crate::pre_push_checks::push::{Run, directory, top, which};
use crate::restart::executable;
use crate::rust_lane::Lane;

const SCRIPT: &str = "scripts/rust-lane.sh";

/// `quint_prefix` names this cache entry for [`DECLARATION`].
const PREFIX: &str = "aaaaaaaaaaaa-bbbbbbbbbbbb-cccccccccccc-dddddddddddd-eeeeeeeeeeee";

const DECLARATION: &str = concat!(
    "{\"java\": {\"sha256\": \"aaaaaaaaaaaa\", \"url\": \"https://example.invalid/jdk\"},\n",
    " \"node\": {\"sha256\": \"bbbbbbbbbbbb\", \"url\": \"https://example.invalid/node\"},\n",
    " \"apalache\": {\"sha256\": \"cccccccccccc\", \"url\": \"https://example.invalid/apalache\",\n",
    "  \"version\": \"0.0.0\"},\n",
    " \"quint\": {\"sha256\": \"dddddddddddd\", \"url\": \"https://example.invalid/quint\",\n",
    "  \"install\": \"eeeeeeeeeeee\"},\n",
    " \"workers\": 1}\n",
);

/// The lane removes these files of an earlier run before its tools step.
const EARLIER: [&str; 7] = [
    "results.json",
    "quint.exit",
    "quint.argv",
    "report.json",
    "receipt.json",
    "exit.txt",
    "failure.txt",
];

const PYTHON: &str = r#"#!/bin/bash
case "$1 $2" in
  "scripts/judge-quint.py artifact") echo quint-shard-1-42-1; exit 0 ;;
  "scripts/judge-quint.py shard") echo one-case; exit 0 ;;
  "scripts/judge-quint.py identity") echo identity >> "$STUB_CALLS"; exit 0 ;;
  "quint/check.py --quint") echo runner >> "$STUB_CALLS"; exit 0 ;;
esac
exec "$STUB_PYTHON" "$@"
"#;

const BASH: &str = r#"#!/bin/bash
[ "$1" != scripts/tool.sh ] || { echo tools >> "$STUB_CALLS"; exit 0; }
exec /bin/bash "$@"
"#;

const CURL: &str = "#!/bin/bash\necho curl >> \"$STUB_CALLS\"\nexit 22\n";

fn rooted(lane: &Lane, installed: bool) -> PathBuf {
    let root = lane.path("root");
    directory(&root.join("verification/quint"), 0o700);
    fs::write(root.join("verification/quint/expected.json"), DECLARATION).expect("the declaration");
    fs::write(root.join("Cargo.lock"), "# tracked\n").expect("the lock file");
    let mut init = lane.command(which("git"));
    init.args(["init", "--quiet"]).current_dir(&root);
    let made = lane.run(init);
    assert_eq!(made.code, Some(0), "{}", made.stderr);
    executable(&lane.bin().join("python3"), PYTHON);
    executable(&lane.bin().join("bash"), BASH);
    executable(&lane.bin().join("curl"), CURL);
    directory(&lane.path("evidence"), 0o700);
    if installed {
        let tools = lane
            .path("home/.cache/kestrike-quint")
            .join(PREFIX)
            .join("npm/node_modules/.bin");
        directory(&tools, 0o700);
        executable(&tools.join("quint"), "#!/bin/bash\nexit 0\n");
    }
    root
}

fn quint(lane: &Lane, root: &Path, words: &[&str]) -> std::process::Command {
    let mut command = lane.lane(root, &top().join(SCRIPT), words);
    command
        .env("HOME", lane.path("home"))
        .env("STUB_CALLS", lane.path("calls"))
        .env("STUB_PYTHON", which("python3"))
        .env("GITHUB_RUN_ID", "42")
        .env("GITHUB_RUN_ATTEMPT", "1")
        .env_remove("QUINT_HOST_RUN");
    command
}

fn calls(lane: &Lane) -> String {
    if absent(&lane.path("calls")) {
        return String::new();
    }
    lane.read("calls")
}

fn shown(step: &Run) -> String {
    format!("stdout:\n{}\nstderr:\n{}", step.stdout, step.stderr)
}

fn written(path: &Path, text: &str) {
    directory(path.parent().expect("a file has a parent"), 0o700);
    fs::write(path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

#[test]
fn a_failed_tools_step_leaves_no_result_of_an_earlier_run() {
    for words in [&["quint"][..], &["quint", "1"]] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let evidence = lane.path("evidence");
        written(&evidence.join("quint/results.json"), "earlier\n");
        for name in EARLIER {
            written(&evidence.join(name), "earlier\n");
        }
        let step = lane.run(quint(&lane, &root, words));
        assert_eq!(step.code, Some(1), "{words:?}: {}", shown(&step));
        assert_eq!(calls(&lane), "curl\n", "{words:?}");
        assert!(absent(&evidence.join("quint")), "{words:?}");
        for name in &EARLIER[..6] {
            assert!(absent(&evidence.join(name)), "{words:?}: {name}");
        }
        assert_eq!(
            lane.read("evidence/failure.txt"),
            "fetch failed; see fetch.txt in the evidence\n",
            "{words:?}"
        );
    }
}

#[test]
fn a_single_run_ends_at_an_evidence_directory_that_holds_shards() {
    for link in [false, true] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let evidence = lane.path("evidence");
        if link {
            symlink("absent", evidence.join("shards")).expect("the link is made");
        } else {
            directory(&evidence.join("shards"), 0o700);
        }
        written(&evidence.join("report.json"), "earlier\n");
        let step = lane.run(quint(&lane, &root, &["quint"]));
        assert_eq!(step.code, Some(1), "{link}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{link}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            format!(
                "a single Quint run judges its own evidence, and {} holds shards; name another \
                 evidence directory\n",
                evidence.display()
            ),
            "{link}"
        );
        assert_eq!(lane.read("evidence/report.json"), "earlier\n", "{link}");
        let step = lane.run(quint(&lane, &root, &["quint", "1"]));
        assert_eq!(step.code, Some(1), "{link}: {}", shown(&step));
        assert_eq!(calls(&lane), "curl\n", "{link}");
    }
}

const REACHED: &str = "identity\ntools\nrunner\n";

#[test]
fn the_tools_build_starts_from_sources_the_commit_holds() {
    let refused = [
        "crates/kestrike-tools/src/extra.rs",
        "crates/kept-threads/build.rs",
        "crates/unit-test-attribute/src/extra.rs",
        "scripts/tool.sh",
    ];
    for path in refused {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        written(&root.join(path), "\n");
        let step = lane.run(quint(&lane, &root, &["quint", "1"]));
        assert_eq!(step.code, Some(1), "{path}: {}", shown(&step));
        assert_eq!(calls(&lane), "identity\n", "{path}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            format!("the trace writer's sources differ from the commit: ?? {path}\n")
        );
    }
    let passed = [
        ("crates/kestrike/src/extra.rs", ""),
        ("crates/kestrike-tools/src/extra.rs", "extra.rs\n"),
        (".cargo/config.toml", ""),
    ];
    for (path, ignore) in passed {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        written(&root.join(path), "\n");
        written(&root.join(".gitignore"), ignore);
        let step = lane.run(quint(&lane, &root, &["quint", "1"]));
        assert_eq!(step.code, Some(0), "{path}: {}", shown(&step));
        assert_eq!(calls(&lane), REACHED, "{path}");
        assert_eq!(lane.read("evidence/quint.exit"), "0\n", "{path}");
    }
}

#[test]
fn the_tools_build_ends_at_a_changed_tracked_source_and_at_a_failed_listing() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    written(&root.join("scripts/tool.sh"), "one\n");
    for words in [
        &["add", "scripts/tool.sh"][..],
        &[
            "-c",
            "user.name=case",
            "-c",
            "user.email=case@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "one",
        ],
    ] {
        let mut git = lane.command(which("git"));
        git.args(words).current_dir(&root);
        let made = lane.run(git);
        assert_eq!(made.code, Some(0), "{words:?}: {}", made.stderr);
    }
    let step = lane.run(quint(&lane, &root, &["quint", "1"]));
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    fs::write(root.join("scripts/tool.sh"), "two\n").expect("the launcher is rewritten");
    let step = lane.run(quint(&lane, &root, &["quint", "1"]));
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), format!("{REACHED}identity\n"));
    assert_eq!(
        lane.read("evidence/failure.txt"),
        "the trace writer's sources differ from the commit:  M scripts/tool.sh\n"
    );
    let mut outside = quint(&lane, &root, &["quint", "1"]);
    outside.env("GIT_DIR", lane.path("absent"));
    let step = lane.run(outside);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), format!("{REACHED}identity\nidentity\n"));
    assert_eq!(
        lane.read("evidence/failure.txt"),
        "git status could not list the trace writer's sources\n"
    );
}

#[test]
fn the_tools_build_ends_at_a_root_cargo_config() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    written(&root.join(".cargo/config"), "");
    let step = lane.run(quint(&lane, &root, &["quint", "1"]));
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "identity\n");
    assert_eq!(
        lane.read("evidence/failure.txt"),
        "the tools' build would read .cargo/config, which the Quint identity leaves unbound\n"
    );
}
