#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::genmc::configuration::shapes_as_variable;
use kestrike_tools::python::hexdigest;

use crate::fis_support::absent;
use crate::fis_support::entry_rejections::root;
use crate::planted_support::{WORD, note, url};
use crate::pre_push_checks::push::{Run, directory, signal, top, waited, which};
use crate::restart::{executable, shell_word};
use crate::rust_lane::tool::{host, peak_binary};
use crate::rust_lane::{LIMIT, Lane};
use crate::rust_lane_checker_tools::mounting;

const SCRIPT: &str = "scripts/rust-lane.sh";

/// `quint_prefix` names this cache entry for [`DECLARATION`].
const PREFIX: &str = "aaaaaaaaaaaa-bbbbbbbbbbbb-cccccccccccc-dddddddddddd-eeeeeeeeeeee";

const DECLARATION: &str = concat!(
    "{\"java\": {\"sha256\": \"aaaaaaaaaaaa\", \"url\": \"https://example.invalid/jdk\"},\n",
    " \"node\": {\"sha256\": \"bbbbbbbbbbbb\", \"install\": \"ffffffffffff\",\n",
    "  \"url\": \"https://example.invalid/node-linux-x64.tar.xz\",\n",
    "  \"aarch64\": {\"sha256\": \"bbbbbbbbbbbb\", \"install\": \"ffffffffffff\",\n",
    "   \"url\": \"https://example.invalid/node-linux-arm64.tar.xz\"}},\n",
    " \"apalache\": {\"sha256\": \"cccccccccccc\", \"url\": \"https://example.invalid/apalache\",\n",
    "  \"version\": \"0.0.0\"},\n",
    " \"quint\": {\"sha256\": \"dddddddddddd\", \"url\": \"https://example.invalid/quint\",\n",
    "  \"install\": \"eeeeeeeeeeee\"},\n",
    " \"workers\": 1}\n",
);

/// `tlc_prefix` names the cache entry `0000000000000000-1111111111111111` for this declaration.
const TLC_DECLARATION: &str = concat!(
    "{\"java\": {\"sha256\": \"0000000000000000\", \"url\": \"https://example.invalid/jdk\"},\n",
    " \"jar\": {\"sha256\": \"1111111111111111\", \"url\": \"https://api.github.com/jar\"}}\n",
);

const JAR: &str = "home/.cache/kestrike-tlc/0000000000000000-1111111111111111/tla2tools.jar";

/// The lane removes these files of an earlier run before its tools step.
const EARLIER: [&str; 10] = [
    "results.json",
    "quint.exit",
    "quint.argv",
    "report.json",
    "receipt.json",
    "credit.json",
    "exit.txt",
    "cargo-config.json",
    "config.txt",
    "failure.txt",
];

/// A run and a join each remove these two files of [`EARLIER`] from the evidence directory.
const WITHDRAWN: [&str; 2] = ["cargo-config.json", "config.txt"];

const JOIN_REMOVES: [&str; 7] = [
    "failure.txt",
    "cargo-config.json",
    "config.txt",
    "credit.json",
    "exit.txt",
    "report.json",
    "receipt.json",
];

const JUDGE_WRITES: [&str; 2] = ["quint-shards.json", "pins.txt"];

const JUDGED: [&str; 4] = ["credit.json", "exit.txt", "report.json", "receipt.json"];

const BASH: &str = r#"#!/bin/bash
# Appends one call to the record $1 under STUB_SHARDS: the count of its arguments, then each argument, every
# field ended by a NUL byte, which no argument holds.
recorded() { local record=$STUB_SHARDS/$1; shift; printf '%s\0' "$#" "$@" >> "$record"; }
case "$1 $2" in
  *"/scripts/tool.sh lane-supervise") shift; exec @SUPERVISOR@ . "$@" ;;
  "scripts/tool.sh lane-read" | "scripts/tool.sh json-field" | "scripts/tool.sh cargo-config")
    shift; exec "$STUB_TOOLS" . "$@" ;;
esac
case "$1 $2 $3" in
  "scripts/tool.sh judge-quint trees") exec "$STUB_TOOLS" "$PWD" "${@:2}" ;;
  "scripts/tool.sh judge-quint installed" | "scripts/tool.sh judge-quint identity")
    [ -z "${STUB_STARTS:-}" ] || exec "$STUB_TOOLS" "$PWD" "${@:2}" ;;
esac
case "$1 $2 $3" in
  "scripts/tool.sh judge-quint installed") exit 0 ;;
  "scripts/tool.sh judge-tlc installed")
    [ -z "${STUB_JAR_DIFFERS:-}" ] || { echo "judge-tlc: the jar $7 differs" >&2; exit 2; }
    exit 0 ;;
  "scripts/tool.sh quint-check compiled") echo "$*" >> "$STUB_CALLS.compiled"; exit "${STUB_COMPILED:-0}" ;;
  "scripts/tool.sh judge-quint artifact")
    [ -z "${STUB_ARTIFACT:-}" ] || { printf '%s\n' "$STUB_ARTIFACT" >&2; exit 2; }
    [ -z "${STUB_JUDGE:-}" ] || exec "$STUB_TOOLS" "$PWD" "${@:2}"
    [ -z "${STUB_SHARDS:-}" ] || { recorded artifact "${@:4}"; exec cat "$STUB_SHARDS/artifact.$5"; }
    echo quint-shard-1-42-1; exit 0 ;;
  "scripts/tool.sh judge-quint shard")
    [ -z "${STUB_SELECTS:-}" ] || exit 1
    [ -z "${STUB_SHARDS:-}" ] || { recorded shard "${@:4}"; exec cat "$STUB_SHARDS/cases.$5"; }
    echo one-case; exit 0 ;;
  "scripts/tool.sh judge-quint identity")
    echo identity >> "$STUB_CALLS"
    [ -z "${STUB_SHARDS:-}" ] || recorded identity "${@:4}"
    exit 0 ;;
  "scripts/tool.sh judge-quint sources") exec "$STUB_TOOLS" "$PWD" "${@:2}" ;;
  "scripts/tool.sh judge-quint judge")
    echo judge >> "$STUB_CALLS"
    [ -z "${STUB_JUDGED:-}" ] || printf '%s\n' "${@:4}" > "$STUB_JUDGED"
    [ -z "${STUB_REPORT:-}" ] || { printf '%s\n' "$STUB_REPORT" > "$5/report.json"; echo judged > "$5/receipt.json"; }
    [ -z "${STUB_AT_JUDGE:-}" ] || eval "$STUB_AT_JUDGE"
    exit "${STUB_JUDGE:-0}" ;;
esac
case "$1 $2" in
  "scripts/tool.sh --fresh-build")
    echo tools >> "$STUB_CALLS"
    printf '%s\n' "$@"
    [ -n "$(ls -A "$3")" ] || echo empty
    [ "${STUB_BUILD:-}" != fails ] || exit 1
    [ "${STUB_BUILD:-}" != bare ] || exit 0
    mkdir -p "$3/stub-host/debug"
    printf '#!/bin/bash\n' > "$3/stub-host/debug/kestrike-tools"
    chmod +x "$3/stub-host/debug/kestrike-tools"
    exit 0 ;;
  "scripts/tool.sh quint-check")
    echo runner >> "$STUB_CALLS"
    [ -z "${STUB_SHARDS:-}" ] || recorded runner "${@:3}"
    printf 'replay tools: %s\n' "${KESTRIKE_REPLAY_TOOLS-unset}"
    [ ! -x "${KESTRIKE_REPLAY_TOOLS-}" ] || echo executable
    printf 'TLA+ tools: %s\n' "${TLA_TOOLS_JAR-unset}"
    [ -z "${STUB_LOCK:-}" ] || printf '# resolved\n' >> "$STUB_LOCK"
    [ -z "${STUB_SOURCE:-}" ] || { mkdir -p "${STUB_SOURCE%/*}" && : > "$STUB_SOURCE"; }
    [ -z "${STUB_RECEIVED:-}" ] || printf '%s\n' "${CARGO_PROFILE_DEV_OPT_LEVEL-}" "${CARGO_PROFILE_DEV_DEBUG-}" \
      "${CARGO_TARGET_DIR-}" > "$STUB_RECEIVED"
    [ -z "${STUB_CONFIGURED:-}" ] || printf '{"paths":["/override"]}\n' > "$STUB_CONFIGURED"
    [ -z "${STUB_MOVED:-}" ] || git -c user.name=case -c user.email=case@example.invalid \
      -c commit.gpgsign=false -c core.hooksPath= commit --quiet --allow-empty -m moved
    [ -z "${STUB_SLOW:-}" ] || trap 'echo term >> "$STUB_CALLS"; sleep 1; exit 143' TERM
    [ -z "${STUB_HELD:-}" ] || { : > "$STUB_HELD"; while :; do sleep 0.05; done; }
    exit 0 ;;
esac
exec /bin/bash "$@"
"#;

const CURL: &str =
    "#!/bin/bash\necho curl >> \"$STUB_CALLS\"\nsleep \"${STUB_FETCH:-0}\"\nexit 22\n";

const REACHED: &str = "identity\ntools\nrunner\n";

/// A shard needs its artifact name to place its evidence under the correct run. The lane exits
/// with status 1 and records the judge command followed by `refused: ` and the judge's diagnostic
/// in `evidence/failure.txt`.
#[test]
fn a_quint_shard_whose_artifact_the_judge_refuses_ends_ahead_of_the_tools() {
    let refusal = "judge-quint: Quint shards require a GitHub run and attempt";
    for refused in [true, false] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let mut command = quint(&lane, &root, &["quint", "0"]);
        if refused {
            command.env("STUB_ARTIFACT", refusal);
        }
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{refused}: {}", shown(&step));
        if refused {
            assert_eq!(calls(&lane), "", "{}", shown(&step));
            let line =
                format!("bash scripts/tool.sh judge-quint artifact --shard 0 refused: {refusal}");
            assert!(
                step.stdout.contains(&format!("::error::{line}\n")),
                "{}",
                shown(&step)
            );
            assert_eq!(lane.read("evidence/failure.txt"), format!("{line}\n"));
        } else {
            assert_eq!(calls(&lane), "curl\n", "{}", shown(&step));
        }
    }
    // A host run's name that is wrong in its form: the dispatch takes `7` under it, since the variable is
    // set, and the lane ends where it ends the first shard of a shell that names no run, at the line of the
    // checkout's own judge and behind its removal of the earlier records.
    let lane = Lane::new();
    let root = rooted(&lane, false);
    earlier(&lane.path("evidence"));
    let mut command = quint(&lane, &root, &["quint", "7"]);
    hosted(&mut command)
        .env("QUINT_HOST_RUN", "host-of-no-form")
        .env("STUB_JUDGE", "own");
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "", "{}", shown(&step));
    let line = "bash scripts/tool.sh judge-quint artifact --shard 7 refused: judge-quint: \
                QUINT_HOST_RUN holds 'host-of-no-form', which is no host run's name";
    assert_eq!(lane.read("evidence/failure.txt"), format!("{line}\n"));
    cleared(&lane.path("evidence"), &shown(&step));
}

#[test]
fn a_quint_shard_whose_lock_changed_ends_ahead_of_its_exit_record() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let lock = root.join("Cargo.lock");
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("STUB_LOCK", &lock);
    let step = lane.run(command);
    assert!(read(&lock).contains("# resolved\n"), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(
        lane.read("evidence/failure.txt"),
        unsourced(
            &head(&lane, &root),
            "the sources the Quint lane builds differ from the commit:  M Cargo.lock"
        )
    );
    assert!(lane.path("evidence/quint.argv").is_file());
    assert!(absent(&lane.path("evidence/quint.exit")));
}

fn built(lane: &Lane, root: &Path) -> (PathBuf, PathBuf) {
    let text = lane.read("evidence/quint-tools.txt");
    let words: Vec<&str> = text.lines().collect();
    let [
        "scripts/tool.sh",
        "--fresh-build",
        directory,
        "binder_fixtures",
        "--help",
        "empty",
    ] = words[..]
    else {
        panic!("the launcher's words: {words:?}");
    };
    let directory = PathBuf::from(directory);
    let target = fs::canonicalize(root)
        .expect("the starting directory resolves")
        .join("target");
    assert_eq!(directory.parent(), Some(target.as_path()));
    let name = directory.file_name().expect("the directory has a name");
    assert!(
        name.as_encoded_bytes().starts_with(b"quint-tools."),
        "{name:?}"
    );
    let binary = directory.join("stub-host/debug/kestrike-tools");
    (directory, binary)
}

#[test]
fn the_runner_takes_the_lanes_own_tools_build_and_declared_jar_over_inherited_ones() {
    for words in [&["quint"][..], &["quint", "1"]] {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        let evidence = lane.path("evidence");
        for name in WITHDRAWN {
            written(&evidence.join(name), "earlier\n");
        }
        let mut command = quint(&lane, &root, words);
        command
            .env("KESTRIKE_REPLAY_TOOLS", lane.path("foreign-tools"))
            .env("TLA_TOOLS_JAR", lane.path("foreign.jar"));
        let step = lane.run(command);
        assert_eq!(step.code, Some(0), "{words:?}: {}", shown(&step));
        assert_eq!(lane.read("evidence/quint.exit"), "0\n", "{words:?}");
        for name in WITHDRAWN {
            assert!(absent(&evidence.join(name)), "{words:?}: {name}");
        }
        let (directory, binary) = built(&lane, &root);
        assert_eq!(
            lane.read("evidence/quint.txt"),
            format!(
                "replay tools: {}\nexecutable\nTLA+ tools: {}\n",
                binary.display(),
                fs::canonicalize(lane.path(JAR))
                    .expect("the jar resolves")
                    .display()
            ),
            "{words:?}"
        );
        assert!(absent(&directory), "{words:?}: the lane removes its build");
    }
}

/// One start a run compares the TLA+ texts with their Quint modules: a single run's and the first shard's,
/// with the Quint that the runner gets and a directory of the lane's own tools build. The second shard starts
/// no comparison. A text that differs ends its own run or shard ahead of the models.
#[test]
fn a_run_and_the_first_shard_alone_compare_the_tla_texts_ahead_of_the_models() {
    let rows = [
        (&["quint"][..], true),
        (&["quint", "0"], true),
        (&["quint", "1"], false),
    ];
    for (words, compares) in rows {
        for differs in [false, true] {
            let lane = Lane::new();
            let root = rooted(&lane, true);
            let mut command = quint(&lane, &root, words);
            command.env("STUB_COMPILED", if differs { "1" } else { "0" });
            let step = lane.run(command);
            let row = format!("{words:?}, differs: {differs}: {}", shown(&step));
            let started = lane.path("calls.compiled");
            let started = (!absent(&started)).then(|| read(&started));
            assert_eq!(started.is_some(), compares, "{row}");
            if let Some(started) = &started {
                assert_eq!(started.lines().count(), 1, "{row}: {started}");
            }
            if compares && differs {
                assert_eq!(step.code, Some(1), "{row}");
                assert_eq!(calls(&lane), "identity\ntools\n", "{row}");
                let failure = "quint-compiled failed; see quint-compiled.txt in the evidence\n";
                assert_eq!(lane.read("evidence/failure.txt"), failure, "{row}");
            } else {
                assert_eq!(step.code, Some(0), "{row}");
                assert!(calls(&lane).starts_with(REACHED), "{row}");
                if let Some(started) = started {
                    let argv = lane.read("evidence/quint.argv");
                    let quint = argv.lines().nth(4).expect("the runner's --quint");
                    let (directory, _) = built(&lane, &root);
                    let directory = directory.display();
                    let expected = format!(
                        "scripts/tool.sh quint-check compiled --quint {quint} --output {directory}/compiled\n"
                    );
                    assert_eq!(started, expected, "{row}");
                }
            }
        }
    }
}

/// The usage the lane prints for a word of `quint` that it does not take, in every shell but one that names a
/// host run alone: the words of every run.
const USAGE: &str = "usage: rust-lane.sh quint [0|1|join]\n";

/// The usage under a host run's name alone, whose run has the words `2` to `7` as well.
const HOST_USAGE: &str = "usage: rust-lane.sh quint [0|1|2|3|4|5|6|7|join]\n";

/// A host run's name in the form that `judge-quint host-run` mints.
const HOST: &str = "host-20261204T112307Z-9f2c61ab";

/// Names the host run [`HOST`] alone to `command`: neither variable of a run of the workflow stays set.
fn hosted(command: &mut Command) -> &mut Command {
    command
        .env("QUINT_HOST_RUN", HOST)
        .env_remove("GITHUB_RUN_ID")
        .env_remove("GITHUB_RUN_ATTEMPT")
}

/// The lane takes the words of its usage alone, under the workflow's run and under a host run's name. The
/// judge's reader takes a number in further spellings, so one of the first shard would run that shard's
/// models with no comparison ahead of them, and no run has a shard 8.
#[test]
fn a_shard_index_in_another_spelling_ends_the_quint_lane_ahead_of_its_evidence() {
    for (host, usage) in [(false, USAGE), (true, HOST_USAGE)] {
        for word in ["00", "+0", " 0", "0_0", "8", "0\n", "07"] {
            let lane = Lane::new();
            let root = rooted(&lane, true);
            written(&lane.path("evidence/results.json"), "earlier\n");
            let mut command = quint(&lane, &root, &["quint", word]);
            if host {
                hosted(&mut command);
            }
            let step = lane.run(command);
            assert_eq!(step.code, Some(2), "{word:?}: {}", shown(&step));
            assert_eq!(step.stderr, usage, "{word:?}");
            assert_eq!(calls(&lane), "", "{word:?}");
            assert_eq!(lane.read("evidence/results.json"), "earlier\n");
        }
    }
}

/// The lane takes one operand. A second one ends it at its usage with status 2, ahead of its evidence and of
/// each tool, whatever the first operand is and whichever kind of run the shell names: a lane that dropped the
/// second would run shard 0 for `quint 0 1` and a single run of every case for an empty first operand ahead of
/// an index.
#[test]
fn a_surplus_operand_ends_the_quint_lane_at_its_usage_ahead_of_its_evidence() {
    let rows: [&[&str]; 5] = [
        &["quint", "0", "1"],
        &["quint", "7", "join"],
        &["quint", "join", "0"],
        &["quint", "", "0"],
        &["quint", "0", ""],
    ];
    for (host, usage) in [(false, USAGE), (true, HOST_USAGE)] {
        for words in rows {
            let lane = Lane::new();
            let root = rooted(&lane, true);
            written(&lane.path("evidence/results.json"), "earlier\n");
            let mut command = quint(&lane, &root, words);
            if host {
                hosted(&mut command);
            }
            let step = lane.run(command);
            assert_eq!(step.code, Some(2), "{words:?}: {}", shown(&step));
            assert_eq!(step.stderr, usage, "{words:?}");
            assert_eq!(step.stdout, "", "{words:?}");
            assert_eq!(calls(&lane), "", "{words:?}");
            assert_eq!(lane.read("evidence/results.json"), "earlier\n");
        }
    }
}

/// A tool that answers each start with status 0 and no line, and leaves the file that `STUB_STARTED` names.
const MARKING: &str = "#!/bin/bash\n: > \"$STUB_STARTED\"\nexit 0\n";

/// How a row's evidence directory stands ahead of the lane's start.
#[derive(Clone, Copy, Debug)]
enum Stands {
    /// A directory with the records of an earlier run.
    Populated,
    /// No entry at the name.
    Absent,
    /// A directory with no entry.
    Empty,
    /// A link to a directory that holds the records of an earlier run.
    Link,
    /// The checkout's `target`, under which the launcher builds the tools, with the records of an earlier
    /// run in it.
    Build,
}

/// A shell's name, the variables it sets and the variables it leaves unset.
type Shell<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a [&'a str]);

/// The words `2` to `7` are a host run's alone. In a shell that names no run, both kinds of run, an empty
/// host name or a run of the workflow, the lane ends them at its usage with status 2, as it ends a word that
/// no run has: with no tool started and nothing written. Each row starts the lane against one state of its
/// evidence directory, which [`Stands`] lists, and compares every entry of the case's scratch directory
/// before and behind, the evidence, the checkout, the home and the step summary among them: each file's
/// bytes, each link's target, each directory and the kind of each entry.
///
/// Each row runs under one of two sets of tools. The checkout's own judge refuses a shell that names no one
/// run, so a lane that asked it only behind its removal of the earlier records leaves a `failure.txt` in their
/// place. The marking tools answer each start with status 0 and leave the file `started`, so a lane that
/// starts any tool ahead of its refusal leaves that file, and one that takes a tool's answer about the index
/// for leave to go on removes the earlier records under them.
///
/// Under a host run's name alone the same two words reach their runner, under the name that the checkout's
/// judge gives the shard: a lane that turned `2` to `7` away in every shell ends those rows at its usage.
#[test]
fn a_host_run_s_shard_index_ends_the_quint_lane_at_its_usage_in_every_other_shell() {
    let shells: [Shell<'_>; 6] = [
        ("no run", &[], &["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT"]),
        ("both kinds of run", &[("QUINT_HOST_RUN", HOST)], &[]),
        (
            "a host's name beside an empty GITHUB_RUN_ID",
            &[("QUINT_HOST_RUN", HOST), ("GITHUB_RUN_ID", "")],
            &["GITHUB_RUN_ATTEMPT"],
        ),
        (
            "a host's name beside an empty GITHUB_RUN_ATTEMPT",
            &[("QUINT_HOST_RUN", HOST), ("GITHUB_RUN_ATTEMPT", "")],
            &["GITHUB_RUN_ID"],
        ),
        (
            "an empty host name",
            &[("QUINT_HOST_RUN", "")],
            &["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT"],
        ),
        ("a run of the workflow", &[], &[]),
    ];
    let mut ended = Vec::new();
    for (shell, set, unset) in shells {
        for (index, stands, marking) in [
            ("2", Stands::Populated, false),
            ("7", Stands::Populated, true),
            ("2", Stands::Absent, true),
            ("7", Stands::Absent, false),
            ("2", Stands::Empty, false),
            ("7", Stands::Link, true),
            ("2", Stands::Build, true),
        ] {
            let lane = Lane::new();
            let root = rooted(&lane, true);
            let evidence = lane.path("evidence");
            let mut command = quint(&lane, &root, &["quint", index]);
            match stands {
                Stands::Populated => earlier(&evidence),
                Stands::Absent => fs::remove_dir(&evidence).expect("the directory is removed"),
                Stands::Empty => {}
                Stands::Link => {
                    fs::remove_dir(&evidence).expect("the directory is removed");
                    earlier(&lane.path("kept"));
                    symlink(lane.path("kept"), &evidence).expect("the link is made");
                }
                Stands::Build => {
                    earlier(&root.join("target"));
                    command.env("EVIDENCE", root.join("target"));
                }
            }
            command.env("STUB_JUDGE", "own");
            if marking {
                executable(&lane.path("marking"), MARKING);
                command
                    .env("STUB_TOOLS", lane.path("marking"))
                    .env("STUB_STARTED", lane.path("started"));
            }
            for (name, value) in set {
                command.env(name, value);
            }
            for name in unset {
                command.env_remove(name);
            }
            let before = standing(lane.dir());
            let step = lane.run(command);
            let mut faults = differing(&before, &standing(lane.dir()));
            if (step.code, step.stderr.as_str(), step.stdout.as_str()) != (Some(2), USAGE, "") {
                faults.push(format!(
                    "exit {:?}, stderr {:?}, stdout {:?}",
                    step.code, step.stderr, step.stdout
                ));
            }
            if !faults.is_empty() {
                let tools = if marking { "marking" } else { "the checkout's" };
                ended.push(format!(
                    "quint {index}, {shell}, evidence {stands:?}, {tools} tools: {}",
                    faults.join("; ")
                ));
            }
        }
    }
    assert!(
        ended.is_empty(),
        "the lane went past its usage with a word that its run's kind lacks:\n{}",
        ended.join("\n")
    );
    for index in ["2", "7"] {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        let mut command = quint(&lane, &root, &["quint", index]);
        hosted(&mut command).env("STUB_JUDGE", "own");
        let step = lane.run(command);
        assert_eq!(step.code, Some(0), "{}", shown(&step));
        assert_eq!(calls(&lane), REACHED, "{}", shown(&step));
        let joins =
            format!("Quint shard {index}'s evidence joins as shards/quint-shard-{index}-{HOST}\n");
        assert!(step.stdout.contains(&joins), "{}", shown(&step));
    }
}

/// What stands at one name: a regular file with its bytes, a directory, a link with its target, or an entry
/// of another kind.
#[derive(Debug, PartialEq, Eq)]
enum Entry {
    File(Vec<u8>),
    Directory,
    Link(PathBuf),
    Other,
}

/// Each entry at or below `directory` by its path below it, `directory` itself under the empty path: each
/// file with its bytes, each link with its target and each directory, an empty one among them. A name at
/// which nothing stands gives no entry.
fn standing(directory: &Path) -> std::collections::BTreeMap<PathBuf, Entry> {
    let mut found = std::collections::BTreeMap::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(below) = pending.pop() {
        let at = if below.as_os_str().is_empty() {
            directory.to_path_buf()
        } else {
            directory.join(&below)
        };
        let unread = |error: std::io::Error| -> ! { panic!("{}: {error}", at.display()) };
        let kind = match fs::symlink_metadata(&at) {
            Ok(read) => read.file_type(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => unread(error),
        };
        let entry = if kind.is_symlink() {
            Entry::Link(fs::read_link(&at).unwrap_or_else(|error| unread(error)))
        } else if kind.is_dir() {
            pending.extend(entries(&at).into_iter().map(|name| below.join(name)));
            Entry::Directory
        } else if kind.is_file() {
            Entry::File(fs::read(&at).unwrap_or_else(|error| unread(error)))
        } else {
            Entry::Other
        };
        found.insert(below, entry);
    }
    found
}

/// One line for each path whose entry differs between `before` and `behind`: removed, changed or made.
fn differing(
    before: &std::collections::BTreeMap<PathBuf, Entry>,
    behind: &std::collections::BTreeMap<PathBuf, Entry>,
) -> Vec<String> {
    let mut lines = Vec::new();
    for (path, entry) in before {
        match behind.get(path) {
            None => lines.push(format!("removed {}", path.display())),
            Some(now) if now != entry => lines.push(format!("changed {}", path.display())),
            Some(_) => {}
        }
    }
    for path in behind.keys().filter(|path| !before.contains_key(*path)) {
        lines.push(format!("made {}", path.display()));
    }
    lines
}

/// The lane hands its word on unchanged. Started under a host run's name with an index from 0 to 7, it asks
/// the judge for the artifact's name and for the shard's cases, each with that index and no other argument of
/// an index, writes the identity record once with that index, prints the name the judge gave for it in one
/// line, and starts the runner once, with the cases the judge listed for it, in the judge's order and with no
/// other case. The first shard alone compares the TLA+ texts ahead of its models. Started with `join`, it
/// reaches the join's judge.
///
/// The stand-ins answer each index from the files the case writes under `STUB_SHARDS`: a name of its own, and
/// a list of its own names and its own length, eight names or more, in an order that is not the names' order.
/// They record each call's arguments whole, and the case holds each call to the arguments it writes out for
/// that word: every argument, in order. So a lane that takes one index for another fails here, and so does one
/// that gives a call an argument more or fewer, a value attached to its option as `--shard=6`, an option twice
/// or another order, one that drops or adds a case, and a check of the word that ends an index from 2 to 7 at
/// the usage under a host run's name.
///
/// The judge, the runner and the tools are stand-ins, so the case holds none of these: which cases an index
/// selects, which indices a run's kind has, and what a join of real shards earns.
#[test]
fn each_index_from_0_to_7_of_a_host_run_reaches_its_runner_and_the_join_its_judge() {
    let artifact = |index: usize| format!("artifact-of-shard-{index}");
    let listed = |index: usize| -> Vec<String> {
        let count = 8 + index;
        let odd = (0..count).filter(|at| at % 2 == 1);
        let even = (0..count).filter(|at| at % 2 == 0);
        odd.chain(even)
            .map(|at| format!("case-{at}-of-shard-{index}"))
            .collect()
    };
    let mut ended = Vec::new();
    for index in 0..8 {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        let answers = lane.path("answers");
        for other in 0..8 {
            let name = format!("{}\n", artifact(other));
            written(&answers.join(format!("artifact.{other}")), &name);
            let names = format!("{}\n", listed(other).join("\n"));
            written(&answers.join(format!("cases.{other}")), &names);
        }
        let word = index.to_string();
        let mut command = quint(&lane, &root, &["quint", &word]);
        hosted(&mut command).env("STUB_SHARDS", &answers);
        let step = lane.run(command);
        let prefix = lane.path("home/.cache/kestrike-quint").join(PREFIX);
        let prefix = fs::canonicalize(prefix).expect("the tools' cache entry resolves");
        let prefix = prefix.display();
        let evidence = fs::canonicalize(lane.path("evidence")).expect("the evidence resolves");
        let evidence = evidence.display();
        let quint = format!("{prefix}/npm/node_modules/.bin/quint");
        let owned = |words: &[&str]| -> Vec<String> {
            words.iter().map(|word| (*word).to_owned()).collect()
        };
        let asked = owned(&["--shard", &word]);
        let identity = owned(&[
            "--java",
            &format!("{prefix}/jdk/bin/java"),
            "--node",
            &format!("{prefix}/node/bin/node"),
            "--apalache",
            &format!("{prefix}/home/apalache-dist-0.0.0"),
            "--quint",
            &quint,
            "--evidence",
            &evidence.to_string(),
            "--shard",
            &word,
        ]);
        let mut runner = owned(&[
            "--quint",
            &quint,
            "--workers",
            "1",
            "--output",
            &format!("{evidence}/quint"),
        ]);
        for name in listed(index) {
            runner.extend(["--case".to_owned(), name]);
        }
        let joins = format!(
            "Quint shard {word}'s evidence joins as shards/{}",
            artifact(index)
        );
        let named = step.stdout.lines().filter(|line| *line == joins).count();
        let started = calls(&lane);
        let mut faults = Vec::new();
        if step.code != Some(0) || started != REACHED || named != 1 {
            faults.push(format!(
                "exit {:?}, started {started:?}, the line of its artifact's name stands {named} times, stderr {:?}",
                step.code, step.stderr
            ));
        }
        let compared = !absent(&lane.path("calls.compiled"));
        if compared != (index == 0) {
            faults.push(format!(
                "the comparison of the TLA+ texts started: {compared}"
            ));
        }
        for call in ["artifact", "shard"] {
            let found = recorded(&answers.join(call));
            if found.is_empty() || found.iter().any(|arguments| *arguments != asked) {
                faults.push(format!("the call `{call}` got {found:?}"));
            }
        }
        let held = [("identity", vec![identity]), ("runner", vec![runner])];
        for (call, arguments) in held {
            let found = recorded(&answers.join(call));
            if found != arguments {
                faults.push(format!("the call `{call}` got {found:?}"));
            }
        }
        if !faults.is_empty() {
            ended.push(format!("quint {word}: {}", faults.join("; ")));
        }
    }
    let lane = Lane::new();
    let root = rooted(&lane, false);
    directory(&lane.path("evidence/shards/one"), 0o700);
    let mut command = quint(&lane, &root, &["quint", "join"]);
    hosted(&mut command).env("STUB_REPORT", r#"{"code": 0}"#);
    let step = lane.run(command);
    let started = calls(&lane);
    if step.code != Some(0) || started != "judge\n" {
        ended.push(format!(
            "quint join: exit {:?}, started {started:?}, stderr {:?}",
            step.code, step.stderr
        ));
    }
    assert!(
        ended.is_empty(),
        "the lane took a word elsewhere than to its own shard's runner or to the join's judge:\n{}",
        ended.join("\n")
    );
}

#[test]
fn a_cached_jar_that_differs_from_its_declaration_ends_the_quint_lane_ahead_of_its_build() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("STUB_JAR_DIFFERS", "1").env_remove("GH_TOKEN");
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "identity\n");
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.contains("the lane starts nothing of the cached TLC install"),
        "{failure}"
    );
    assert!(absent(&lane.path("evidence/quint.argv")));
}

#[test]
fn a_tools_build_that_fails_or_leaves_no_binary_ends_the_lane_and_removes_its_directory() {
    for build in ["fails", "bare"] {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        let mut command = quint(&lane, &root, &["quint", "1"]);
        command.env("STUB_BUILD", build);
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{build}: {}", shown(&step));
        assert_eq!(calls(&lane), "identity\ntools\n", "{build}");
        let (directory, _) = built(&lane, &root);
        let reason = match build {
            "fails" => "quint-tools failed; see quint-tools.txt in the evidence\n".to_owned(),
            _ => format!(
                "the tools' build left no one binary under {}\n",
                directory.display()
            ),
        };
        assert_eq!(lane.read("evidence/failure.txt"), reason, "{build}");
        assert!(absent(&directory), "{build}: the lane removes its build");
    }
}

#[test]
fn a_tools_directory_that_cannot_be_made_ends_the_lane_and_leaves_an_inherited_one() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    written(&root.join("target"), "a file\n");
    let inherited = lane.path("inherited");
    written(&inherited.join("kept"), "kept\n");
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("QUINT_TOOLS", &inherited);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "identity\n");
    assert_eq!(
        lane.read("evidence/failure.txt"),
        "the Quint lane could not make the directory target for its tools build\n"
    );
    assert_eq!(read(&inherited.join("kept")), "kept\n");
}

#[test]
fn a_failed_build_under_an_inherited_name_and_a_missing_summary_removes_the_lanes_directory_alone()
{
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let inherited = lane.path("inherited");
    written(&inherited.join("kept"), "kept\n");
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command
        .env("STUB_BUILD", "fails")
        .env("QUINT_TOOLS", &inherited)
        .env("GITHUB_STEP_SUMMARY", lane.path("missing/summary.md"));
    let step = lane.run(command);
    assert_ne!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), "identity\ntools\n");
    let (directory, _) = built(&lane, &root);
    assert_eq!(read(&inherited.join("kept")), "kept\n");
    assert!(absent(&directory), "the lane removes its build");
}

#[test]
fn a_stop_during_the_runner_removes_the_lanes_tools_build() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("STUB_HELD", lane.path("held"));
    let running = lane.start(command);
    assert!(
        waited(|| lane.path("held").exists()),
        "the stand-in runner started"
    );
    let (directory, binary) = built(&lane, &root);
    assert!(binary.is_file(), "the build stands while the runner runs");
    signal(running.pid(), libc::SIGTERM);
    let (status, stdout, stderr) = running.wait(LIMIT);
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert!(absent(&directory), "the stopped lane removes its build");
}

/// `PASSED_OVER` is shorter than the Quint fetch step's `deadline 10m` and than the grace of
/// `lane-supervise` (`GRACE`, 30 seconds), so a case fails where its lane waits out the fetch's
/// deadline or the grace behind the runner's `TERM`.
const PASSED_OVER: Duration = Duration::from_secs(20);

#[test]
fn a_fetch_that_fails_early_ends_the_lane_inside_its_ten_minutes() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let mut command = quint(&lane, &root, &["quint"]);
    command.env("STUB_FETCH", "1");
    let step = lane.run_within(command, PASSED_OVER);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "curl\n");
    assert_eq!(
        lane.read("evidence/failure.txt"),
        "fetch failed; see fetch.txt in the evidence\n"
    );
}

#[test]
fn a_runner_that_ends_at_its_term_ends_the_lane_inside_the_tools_grace() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command
        .env("STUB_HELD", lane.path("held"))
        .env("STUB_SLOW", "1");
    let running = lane.start(command);
    assert!(
        waited(|| lane.path("held").exists()),
        "the stand-in runner started"
    );
    let (directory, _) = built(&lane, &root);
    signal(running.pid(), libc::SIGTERM);
    let (status, stdout, stderr) = running.wait(PASSED_OVER);
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert!(calls(&lane).ends_with("runner\nterm\n"), "{}", calls(&lane));
    assert!(absent(&directory), "the stopped lane removes its build");
}

const EXPORTED: &str = "RUST_LANE_QUINT_EXPORTED";

fn scratch_git(lane: &Lane, mut command: Command) -> Command {
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", lane.path("gitconfig"));
    command
}

fn git(lane: &Lane, root: &Path, words: &[&str]) {
    let mut command = scratch_git(lane, lane.command(which("git")));
    crate::git_support::unmaintained(&mut command)
        .args(words)
        .current_dir(root);
    let made = lane.run(command);
    assert_eq!(made.code, Some(0), "{words:?}: {}", made.stderr);
}

fn rooted(lane: &Lane, installed: bool) -> PathBuf {
    rooted_at(lane, "root", installed)
}

const IDENTITY: [&str; 8] = [
    "-c",
    "user.name=case",
    "-c",
    "user.email=case@example.invalid",
    "-c",
    "commit.gpgsign=false",
    "-c",
    "core.hooksPath=",
];

fn declared_jar(lane: &Lane, root: &Path) {
    directory(&root.join("verification/tlc"), 0o700);
    fs::write(root.join("verification/tlc/expected.json"), TLC_DECLARATION)
        .expect("the declaration of the TLA+ tools");
    let jar = lane.path(JAR);
    directory(jar.parent().expect("the jar has a parent"), 0o700);
    fs::write(jar, "").expect("the jar");
}

fn rooted_at(lane: &Lane, name: &str, installed: bool) -> PathBuf {
    let root = lane.path(name);
    directory(&root.join("verification/quint"), 0o700);
    fs::write(root.join("verification/quint/expected.json"), DECLARATION).expect("the declaration");
    declared_jar(lane, &root);
    fs::write(root.join("Cargo.lock"), "# tracked\n").expect("the lock file");
    fs::write(lane.path("gitconfig"), "").expect("the scratch configuration");
    git(lane, &root, &["init", "--quiet", "--template="]);
    git(lane, &root, &["add", "Cargo.lock"]);
    git(
        lane,
        &root,
        &[&IDENTITY[..], &["commit", "--quiet", "-m", "lock"]].concat(),
    );
    let supervisor = shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools")));
    executable(
        &lane.bin().join("bash"),
        &BASH.replace("@SUPERVISOR@", &supervisor),
    );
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

/// `quint` gives the lane `bash scripts/rust-lane.sh <words>` in `root` under a scratch `HOME`.
/// The stand-in `bash` starts the tools' binary that the checkout's launcher built for the
/// lane's reads of the declaration, `lane-read` and `json-field`, as the launcher starts it.
///
/// # Panics
///
/// `quint` panics where the launcher finds no pinned toolchain to build that binary with.
fn quint(lane: &Lane, root: &Path, words: &[&str]) -> Command {
    let host = host().expect("the launcher builds the tools' binary with the pinned toolchain");
    let mut command = scratch_git(lane, lane.lane(root, &top().join(SCRIPT), words));
    command
        .env("HOME", lane.path("home"))
        .env("STUB_CALLS", lane.path("calls"))
        .env("STUB_TOOLS", peak_binary(&host))
        .env("GITHUB_RUN_ID", "42")
        .env("GITHUB_RUN_ATTEMPT", "1")
        .env_remove("QUINT_HOST_RUN");
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(shapes_as_variable) {
            command.env_remove(name);
        }
    }
    command
}

fn calls(lane: &Lane) -> String {
    if absent(&lane.path("calls")) {
        return String::new();
    }
    lane.read("calls")
}

/// The calls the stand-ins recorded in `record`, each as its arguments in their order, and none where no call
/// was recorded. A call's record is the count of its arguments and then each argument, every field ended by a
/// NUL byte, so an argument's bytes name neither a boundary between two arguments nor one between two calls.
fn recorded(record: &Path) -> Vec<Vec<String>> {
    if absent(record) {
        return Vec::new();
    }
    let bytes = fs::read(record).unwrap_or_else(|error| panic!("{}: {error}", record.display()));
    let text = String::from_utf8(bytes).expect("the recorded arguments are UTF-8");
    let mut fields = text.split_terminator('\0');
    let mut calls = Vec::new();
    while let Some(count) = fields.next() {
        let count: usize = count.parse().expect("a call's record opens with its count");
        let call: Vec<String> = fields.by_ref().take(count).map(str::to_owned).collect();
        assert_eq!(
            call.len(),
            count,
            "{}: a call's record is cut",
            record.display()
        );
        calls.push(call);
    }
    calls
}

fn shown(step: &Run) -> String {
    format!("stdout:\n{}\nstderr:\n{}", step.stdout, step.stderr)
}

fn head(lane: &Lane, root: &Path) -> String {
    let mut command = scratch_git(lane, lane.command(which("git")));
    command.args(["rev-parse", "HEAD"]).current_dir(root);
    let read = lane.run(command);
    assert_eq!(read.code, Some(0), "{}", read.stderr);
    read.stdout.trim().to_owned()
}

fn unsourced(revision: &str, reason: &str) -> String {
    format!(
        "bash scripts/tool.sh judge-quint sources --revision {revision} refused: judge-quint: \
         {reason}\n"
    )
}

fn written(path: &Path, text: &str) {
    directory(path.parent().expect("a file has a parent"), 0o700);
    fs::write(path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn earlier(evidence: &Path) {
    written(&evidence.join("quint/results.json"), "earlier\n");
    for name in EARLIER {
        written(&evidence.join(name), "earlier\n");
    }
}

fn cleared(evidence: &Path, shown: &str) {
    assert!(absent(&evidence.join("quint")), "{shown}");
    for name in &EARLIER[..EARLIER.len() - 1] {
        assert!(absent(&evidence.join(name)), "{shown}: {name}");
    }
}

fn kept(evidence: &Path, shown: &str) {
    assert_eq!(
        read(&evidence.join("quint/results.json")),
        "earlier\n",
        "{shown}"
    );
    for name in &EARLIER[..EARLIER.len() - 1] {
        assert_eq!(read(&evidence.join(name)), "earlier\n", "{shown}: {name}");
    }
}

#[test]
fn a_failed_tools_step_leaves_no_result_of_an_earlier_run() {
    for words in [&["quint"][..], &["quint", "1"]] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let evidence = lane.path("evidence");
        earlier(&evidence);
        let step = lane.run(quint(&lane, &root, words));
        assert_eq!(step.code, Some(1), "{words:?}: {}", shown(&step));
        assert_eq!(calls(&lane), "curl\n", "{words:?}");
        cleared(&evidence, &format!("{words:?}"));
        assert_eq!(
            lane.read("evidence/failure.txt"),
            "fetch failed; see fetch.txt in the evidence\n",
            "{words:?}"
        );
    }
}

const TREES: [(&str, &str, &str, &str); 4] = [
    ("java", "jdk.tar.gz", "jdk", "bin/java"),
    ("node", "node.tar.xz", "node", "bin/node"),
    (
        "apalache",
        "apalache.tgz",
        "home/apalache-dist-0.0.0",
        "apalache/bin/apalache-mc",
    ),
    ("quint", "quint.tgz", "npm/node_modules", ".bin/quint"),
];

const STAND_IN: &str = "#!/bin/sh\nprintf '%s %s\\n' \"$0\" \"$*\" >> \"$STUB_STARTS\"\n[ \"${2:-}\" != ci ] || { cp -R \"$STUB_TREES/quint.tgz\" \"$4/node_modules\" && : > \"$4/node_modules/.package-lock.json\"; }\n";

const TAG: (&str, &str) = (
    "@informalsystems/quint/dist/src/apalache.js",
    "DEFAULT_APALACHE_VERSION_TAG = '0.0.0'\n",
);

const FETCHED: &str =
    "#!/bin/bash\necho curl >> \"$STUB_CALLS\"\nprintf '%s\\n' \"${3##*/}\" > \"$3\"\n";

const UNPACKED: &str = "#!/bin/bash\ncp -R \"$STUB_TREES/${2##*/}/.\" \"$4\"\n";

fn stand_in(other: bool) -> String {
    format!("{STAND_IN}{}", if other { "# other\n" } else { "" })
}

fn plant(tree: &Path, program: &str, other: bool) {
    let path = tree.join(program);
    directory(path.parent().expect("a program has a parent"), 0o700);
    executable(&path, &stand_in(other));
    if program == ".bin/quint" {
        written(&tree.join(TAG.0), TAG.1);
    }
}

fn manifest(program: &str, other: bool) -> String {
    let mut lines = format!("x {} {program}\n", hexdigest(stand_in(other).as_bytes()));
    if program == ".bin/quint" {
        lines += &format!("- {} {}\n", hexdigest(TAG.1.as_bytes()), TAG.0);
    }
    hexdigest(lines.as_bytes())
}

struct Kept {
    lane: Lane,
    root: PathBuf,
    entry: PathBuf,
}

fn cached(planted: Option<&str>, unpacked: &str) -> Kept {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let mut names = Vec::new();
    let tools = TREES.map(|(tool, archive, _, program)| {
        let sha256 = hexdigest(format!("{archive}\n").as_bytes());
        names.push(sha256[..12].to_owned());
        plant(&lane.path("trees").join(archive), program, tool == unpacked);
        let pin = |archive: &str| {
            format!(
                r#""sha256": "{sha256}", "url": "https://example.invalid/{archive}", "version": "0.0.0", "install": "{}""#,
                manifest(program, false)
            )
        };
        if tool == "node" {
            let [x64, arm64] = ["x64", "arm64"].map(|own| pin(&format!("node-linux-{own}.tar.xz")));
            return format!(r#""{tool}": {{{x64}, "aarch64": {{{arm64}}}}}"#);
        }
        format!(r#""{tool}": {{{}}}"#, pin(archive))
    });
    names.push(manifest(".bin/quint", false)[..12].to_owned());
    let entry = lane
        .path("home/.cache/kestrike-quint")
        .join(names.join("-"));
    if let Some(differs) = planted {
        for (tool, _, tree, program) in TREES {
            plant(&entry.join(tree), program, tool == differs);
        }
    }
    let quint = root.join("verification/quint");
    fs::write(
        quint.join("expected.json"),
        format!("{{{}, \"workers\": 1}}\n", tools.join(", ")),
    )
    .expect("the declaration is written");
    for name in ["package.json", "package-lock.json"] {
        fs::write(quint.join(name), "{}\n").expect("the package file is written");
    }
    Kept { lane, root, entry }
}

impl Kept {
    fn run(&self, word: &str) -> (Run, Option<String>) {
        self.run_under(word, &[])
    }

    fn run_under(&self, word: &str, inherited: &[(&str, &str)]) -> (Run, Option<String>) {
        let mut command = quint(&self.lane, &self.root, &[word]);
        command
            .env("STUB_STARTS", self.lane.path("starts"))
            .env("STUB_TREES", self.lane.path("trees"))
            .envs(inherited.iter().copied());
        let step = self.lane.run(command);
        let starts = self.lane.path("starts");
        (step, (!absent(&starts)).then(|| read(&starts)))
    }
}

#[test]
fn a_cached_quint_install_that_differs_from_its_declaration_is_refused_with_nothing_of_it_started()
{
    let kept = cached(Some("none"), "none");
    let (step, starts) = kept.run("quint");
    let started = [
        "jdk/bin/java -version",
        "node/bin/node --version",
        "npm/node_modules/.bin/quint --version",
    ]
    .map(|start| format!("{}/{start}\n", kept.entry.display()));
    assert_eq!(starts, Some(started.concat()), "{}", shown(&step));
    assert_eq!(
        calls(&kept.lane),
        "",
        "an entry as declared fetches nothing"
    );
    for (tool, _, tree, program) in TREES {
        let kept = cached(Some(tool), "none");
        let (step, starts) = kept.run("quint");
        assert_eq!(step.code, Some(1), "{tool}: {}", shown(&step));
        assert_eq!(starts, None, "{tool}: {}", shown(&step));
        assert_eq!(calls(&kept.lane), "curl\n", "{tool}");
        assert_eq!(
            kept.lane.read("evidence/failure.txt"),
            format!(
                "fetch failed; see fetch.txt in the evidence; the lane starts nothing of the cached Quint install, which did not pass the comparison with its declaration: judge-quint: the {tool} tree {}/{tree} digests to {}, declared {}\n",
                kept.entry.display(),
                manifest(program, true),
                manifest(program, false)
            )
        );
    }
}

/// The cached trees are as the registry declares them, and its Node.js archives are of a third architecture, so
/// the host has no pin: the lane takes nothing of the cache and fetches nothing.
#[test]
fn a_cached_quint_install_is_taken_under_a_pin_of_the_host_s_architecture_alone() {
    let kept = cached(Some("none"), "none");
    let path = kept.root.join("verification/quint/expected.json");
    let declared = read(&path);
    let foreign = declared.replace("-linux-x64.", "-linux-s390x.");
    let foreign = foreign.replace("-linux-arm64.", "-linux-s390x.");
    assert_ne!(foreign, declared);
    fs::write(&path, foreign).expect("the declaration is written");
    for word in ["quinttools", "quint"] {
        let (step, starts) = kept.run(word);
        assert_eq!(step.code, Some(1), "{word}: {}", shown(&step));
        assert!(
            shown(&step).contains("no whole Node.js pin for this host"),
            "{word}: {}",
            shown(&step)
        );
        assert_eq!(starts, None, "{word}");
        assert_eq!(calls(&kept.lane), "", "{word}");
    }
}

#[test]
fn a_quint_install_is_compared_behind_its_fetch_and_takes_the_place_of_an_entry_that_differs() {
    for (planted, unpacked) in [
        (None, "none"),
        (Some("java"), "none"),
        (Some("quint"), "none"),
        (Some("node"), "java"),
        (None, "apalache"),
    ] {
        let row = format!("{planted:?} {unpacked}");
        let kept = cached(planted, unpacked);
        executable(&kept.lane.bin().join("curl"), FETCHED);
        executable(&kept.lane.bin().join("tar"), UNPACKED);
        let (step, starts) = kept.run("quinttools");
        let entry = kept.entry.display();
        let install = format!(
            "{entry}.partial/node/bin/node {entry}.partial/node/bin/npm ci --prefix {entry}.partial/npm --no-audit --no-fund --ignore-scripts\n"
        );
        assert_eq!(starts, Some(install), "{row}: {}", shown(&step));
        assert_eq!(calls(&kept.lane), "curl\n".repeat(4), "{row}");
        for (tool, _, tree, program) in TREES {
            let stands = read(&kept.entry.join(tree).join(program));
            assert_eq!(stands, stand_in(tool == unpacked), "{row}: {tool}");
        }
        let differing = TREES.iter().find(|(tool, ..)| *tool == unpacked);
        assert_eq!(
            step.code,
            Some(i32::from(differing.is_some())),
            "{row}: {}",
            shown(&step)
        );
        if let Some((tool, _, tree, program)) = differing {
            assert_eq!(
                kept.lane.read("evidence/failure.txt"),
                format!(
                    "the Quint tools differ from their declaration behind their install: judge-quint: the {tool} tree {entry}/{tree} digests to {}, declared {}\n",
                    manifest(program, true),
                    manifest(program, false)
                ),
                "{row}"
            );
        }
    }
}

#[test]
fn a_declared_digest_that_names_a_path_outside_the_quint_cache_removes_nothing_and_fetches_nothing()
{
    for (part, planted) in [
        ("aaaaaaaaaaaa", "../../victim"),
        ("bbbbbbbbbbbb", "/../../../b/"),
        ("cccccccccccc", "/../../../c/"),
        ("dddddddddddd", "/../../../d/"),
        ("eeeeeeeeeeee", "/../../../e/"),
        ("eeeeeeeeeeee", "EEEEEEEEEEEE"),
    ] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let declared = DECLARATION.replace(part, planted);
        fs::write(root.join("verification/quint/expected.json"), declared)
            .expect("the declaration is written");
        let step = lane.run(quint(&lane, &root, &["quinttools"]));
        assert_eq!(step.code, Some(1), "{planted}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{planted}");
        let failure = lane.read("evidence/failure.txt");
        let reason = "the Quint tool cache entry is not 12 lowercase hexadecimal digits of each declared digest under ";
        assert!(failure.starts_with(reason), "{planted}: {failure}");
        assert!(failure.contains(planted), "{planted}: {failure}");
    }
    for word in ["quinttools", "quint"] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let declared = DECLARATION.replace("aaaaaaaaaaaa", "../../victim");
        fs::write(root.join("verification/quint/expected.json"), declared)
            .expect("the declaration is written");
        let name = PREFIX.replace("aaaaaaaaaaaa", "victim");
        let outside = lane.path("home").join(name).join("kept");
        written(&outside, "kept\n");
        directory(&lane.path("home/.cache/kestrike-quint"), 0o700);
        let step = lane.run(quint(&lane, &root, &[word]));
        assert_eq!(step.code, Some(1), "{word}: {}", shown(&step));
        assert_eq!(read(&outside), "kept\n", "{word}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{word}");
        let failure = lane.read("evidence/failure.txt");
        let reason = "the Quint tool cache entry is not 12 lowercase hexadecimal digits of each declared digest under ";
        assert!(failure.starts_with(reason), "{word}: {failure}");
    }
}

#[test]
fn an_apalache_version_that_is_no_directory_name_or_no_text_leaves_the_quint_cache_as_it_stands() {
    let no_name = "the declared Apalache version gives ";
    let unread = "rust-lane.sh failed at line ";
    for (version, reason) in [
        (r#""version": "/../../../../victim""#, no_name),
        (r#""version": """#, no_name),
        (r#""version": "0.0.0/x""#, no_name),
        (r#""versions": "0.0.0""#, unread),
    ] {
        for (planted, word) in [
            (None, "quinttools"),
            (Some("none"), "quinttools"),
            (Some("java"), "quinttools"),
            (Some("java"), "quint"),
        ] {
            let kept = cached(planted, "none");
            let at = kept.root.join("verification/quint/expected.json");
            let declared = read(&at);
            let (ahead, apalache) = declared.split_once(r#""apalache": {"#).expect("the tool");
            let apalache = apalache.replacen(r#""version": "0.0.0""#, version, 1);
            fs::write(&at, format!("{ahead}\"apalache\": {{{apalache}")).expect("the pins");
            let outside = kept.lane.path("home/.cache/victim/kept");
            written(&outside, "kept\n");
            let (step, starts) = kept.run(word);
            let row = format!("{version} {planted:?} {word}: {}", shown(&step));
            assert_eq!(step.code, Some(1), "{row}");
            assert_eq!((calls(&kept.lane).as_str(), starts), ("", None), "{row}");
            let failure = kept.lane.read("evidence/failure.txt");
            assert!(failure.starts_with(reason), "{row}: {failure}");
            assert!(
                failure.contains("quint_apalache") || reason == no_name,
                "{row}: {failure}"
            );
            assert_eq!(read(&outside), "kept\n", "{row}");
            let java = kept.entry.join("jdk/bin/java");
            assert_eq!(java.is_file(), planted.is_some(), "{row}");
        }
    }
}

#[test]
fn a_quint_install_that_cannot_clear_or_replace_its_cache_entry_ends_at_that_command() {
    let removal = "the lane could not remove the tool cache entry ";
    let staged = "the lane could not stage the Quint package in ";
    for (program, on, fetched, reason) in [
        ("mount", "/mounted", 0, removal),
        ("mount", "", 0, removal),
        ("rm", "-rf*", 0, removal),
        ("mkdir", "*.partial/jdk*", 0, "the lane could not make "),
        ("cp", "verification/*", 4, staged),
        (
            "rm",
            "*/archives.sha256",
            4,
            "the lane could not remove the archives and npm's lockfile from ",
        ),
        (
            "mv",
            "-T*",
            4,
            "the lane could not put the Quint install in place at ",
        ),
    ] {
        let kept = cached(Some("java"), "none");
        executable(&kept.lane.bin().join("curl"), FETCHED);
        executable(&kept.lane.bin().join("tar"), UNPACKED);
        let mut startup = None;
        if program == "mount" {
            fs::remove_dir_all(kept.lane.path("home/.cache/kestrike-tlc"))
                .expect("the Quint entry stands alone");
            startup = mounting(&kept.lane, on);
            if startup.is_none() {
                continue;
            }
        } else {
            let real = shell_word(&which(program));
            let fails =
                format!("#!/bin/bash\ncase \"$*\" in {on}) exit 1 ;; esac\nexec {real} \"$@\"\n");
            executable(&kept.lane.bin().join(program), &fails);
        }
        let inherited: Vec<(&str, &str)> = startup.iter().map(|at| ("BASH_ENV", &**at)).collect();
        let (step, _) = kept.run_under("quinttools", &inherited);
        let row = format!("{program} {on}: {}", shown(&step));
        assert_eq!(step.code, Some(1), "{row}");
        let failure = kept.lane.read("evidence/failure.txt");
        assert!(failure.starts_with(reason), "{row}: {failure}");
        assert!(
            failure.contains("; the lane starts nothing of the cached Quint install, "),
            "{row}: {failure}"
        );
        assert_eq!(calls(&kept.lane), "curl\n".repeat(fetched), "{row}");
        if startup.is_some() {
            assert_eq!(read(&kept.root.join("kept")), "mounted\n", "{row}");
        }
    }
}

#[test]
fn a_run_ends_at_an_evidence_directory_it_may_not_clear() {
    let lead = "a Quint run removes the earlier records under EVIDENCE, and";
    for (arm, words) in [
        ("link", &["quint"][..]),
        ("step", &["quint", "1"]),
        ("top", &["quint"]),
        ("tracked", &["quint", "1"]),
        ("alias", &["quint"]),
        ("named", &["quint", "1"]),
        ("slash", &["quint"]),
        ("dot", &["quint", "1"]),
        ("other", &["quint"]),
        ("nested", &["quint", "1"]),
        ("inner", &["quint"]),
        ("between", &["quint", "1"]),
        ("worktree", &["quint", "1"]),
        ("configured", &["quint", "1"]),
    ] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let held = match arm {
            "top" => root.clone(),
            "tracked" | "worktree" | "configured" => root.join("held"),
            "alias" => root.join("real/held"),
            "named" => root.join("verification"),
            "other" => lane.path("other/held"),
            "inner" => root.join("inner/held"),
            "between" => root.join("mid/inner/held"),
            _ => lane.path("held"),
        };
        earlier(&held);
        let (named, reason) = match arm {
            "link" | "slash" | "dot" => {
                let link = lane.path("link");
                symlink(&held, &link).expect("the link is made");
                let reason = format!("{lead} {} is a symbolic link\n", link.display());
                let ending = match arm {
                    "slash" => "/",
                    "dot" => "/.",
                    _ => "",
                };
                (PathBuf::from(format!("{}{ending}", link.display())), reason)
            }
            "step" => {
                let spelled = lane.path("evidence/../held");
                let reason = format!("{lead} {} holds a .. step\n", spelled.display());
                (spelled, reason)
            }
            "top" => (
                held.clone(),
                format!("{lead} {} is the checkout's top\n", held.display()),
            ),
            "alias" => {
                git(&lane, &root, &["add", "real/held/quint.argv"]);
                symlink("real", root.join("alias")).expect("the link is made");
                let spelled = root.join("alias/held");
                let reason = format!(
                    "{lead} Git tracks real/held/quint.argv under {}\n",
                    spelled.display()
                );
                (spelled, reason)
            }
            "named" => {
                git(&lane, &root, &["add", "verification/quint/expected.json"]);
                symlink("verification", root.join("v")).expect("the link is made");
                let link = root.join("v");
                let reason = format!("{lead} {} is a symbolic link\n", link.display());
                (PathBuf::from(format!("{}/", link.display())), reason)
            }
            "other" => {
                let other = lane.path("other");
                git(&lane, &other, &["init", "--quiet", "--template="]);
                git(&lane, &other, &["add", "held/quint.argv"]);
                let reason = format!(
                    "{lead} Git tracks held/quint.argv under {}\n",
                    held.display()
                );
                (held.clone(), reason)
            }
            "inner" => {
                git(&lane, &root, &["add", "inner/held/quint.argv"]);
                let inner = root.join("inner");
                git(&lane, &inner, &["init", "--quiet", "--template="]);
                let reason = format!(
                    "{lead} Git tracks inner/held/quint.argv under {}\n",
                    held.display()
                );
                (held.clone(), reason)
            }
            "between" => {
                let mid = root.join("mid");
                git(&lane, &mid, &["init", "--quiet", "--template="]);
                git(&lane, &mid, &["add", "inner/held/quint.argv"]);
                let inner = mid.join("inner");
                git(&lane, &inner, &["init", "--quiet", "--template="]);
                let reason = format!(
                    "{lead} Git tracks inner/held/quint.argv under {}\n",
                    held.display()
                );
                (held.clone(), reason)
            }
            "nested" => {
                let inner = held.join("quint/inner");
                directory(&inner, 0o700);
                git(&lane, &inner, &["init", "--quiet", "--template="]);
                let inner = fs::canonicalize(&inner).expect("the work tree resolves");
                let reason = format!(
                    "{lead} {} holds a Git work tree at {}\n",
                    held.display(),
                    inner.display()
                );
                (held.clone(), reason)
            }
            _ => {
                let above = root.parent().expect("the top has a parent");
                if arm == "configured" {
                    git(&lane, &root, &["config", "core.worktree", utf8(above)]);
                }
                git(&lane, &root, &["add", "held/quint.argv"]);
                if arm == "worktree" {
                    git(&lane, &root, &["config", "core.worktree", utf8(above)]);
                }
                let listed = match arm {
                    "configured" => "root/held/quint.argv",
                    _ => "held/quint.argv",
                };
                let reason = format!("{lead} Git tracks {listed} under {}\n", held.display());
                (held.clone(), reason)
            }
        };
        let before = entries(&held);
        let mut command = quint(&lane, &root, words);
        command.env("EVIDENCE", &named);
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{arm}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{arm}");
        assert_eq!(
            (step.stdout.as_str(), step.stderr.as_str()),
            ("", format!("::error::{reason}").as_str()),
            "{arm}"
        );
        assert_eq!(lane.read("summary.md"), format!("- red: {reason}"), "{arm}");
        assert_eq!(read(&held.join("failure.txt")), "earlier\n", "{arm}");
        assert_eq!(entries(&held), before, "{arm}");
        kept(&held, arm);
    }
}

fn entries(directory: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| entry.expect("the entry reads").file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn a_refused_evidence_directory_that_holds_the_step_summary_gains_no_file() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let held = root.join("held");
    earlier(&held);
    git(&lane, &root, &["add", "held/quint.argv"]);
    let before = entries(&held);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command
        .env("EVIDENCE", &held)
        .env("GITHUB_STEP_SUMMARY", held.join("summary.md"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(
        step.stderr,
        format!(
            "::error::a Quint run removes the earlier records under EVIDENCE, and Git tracks held/quint.argv under {}\n",
            held.display()
        )
    );
    assert_eq!(entries(&held), before);
    assert!(absent(&lane.path("summary.md")));
    kept(&held, "the summary stands inside");
}

#[test]
fn a_refusal_appends_no_summary_through_a_link_and_a_parent_step_into_the_refused_directory() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let held = root.join("held");
    earlier(&held);
    git(&lane, &root, &["add", "held/quint.argv"]);
    directory(&held.join("below"), 0o700);
    symlink(held.join("below"), lane.path("link")).expect("the link is made");
    let before = entries(&held);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command
        .env("EVIDENCE", &held)
        .env("GITHUB_STEP_SUMMARY", lane.path("link/../summary.md"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(
        step.stderr,
        format!(
            "::error::a Quint run removes the earlier records under EVIDENCE, and Git tracks held/quint.argv under {}\n",
            held.display()
        )
    );
    assert_eq!(entries(&held), before);
    assert!(absent(&lane.path("summary.md")));
    kept(
        &held,
        "the summary is named through a link and a parent step",
    );
}

#[test]
fn a_run_ends_at_an_evidence_name_that_holds_a_line_feed() {
    for (name, words) in [("held\n", &["quint", "1"][..]), ("he\nld", &["quint"])] {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        let evidence = lane.path(name);
        earlier(&evidence);
        let before = entries(&evidence);
        let mut command = quint(&lane, &root, words);
        command.env("EVIDENCE", &evidence);
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{name:?}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{name:?}");
        assert_eq!(
            step.stderr,
            format!(
                "::error::a Quint run writes its records under EVIDENCE, and the name of {} holds a line feed\n",
                evidence.display()
            ),
            "{name:?}"
        );
        assert_eq!(entries(&evidence), before, "{name:?}");
        assert_eq!(read(&evidence.join("failure.txt")), "earlier\n", "{name:?}");
        kept(&evidence, name);
        assert!(absent(&lane.path("held")), "{name:?}");
    }
}

#[test]
fn the_tools_build_stands_under_a_starting_directory_whose_name_ends_in_a_line_feed() {
    let lane = Lane::new();
    let root = rooted_at(&lane, "root\n", true);
    let step = lane.run(quint(&lane, &root, &["quint", "1"]));
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    let runner = lane.read("evidence/quint.txt");
    let target = fs::canonicalize(&root)
        .expect("the starting directory resolves")
        .join("target");
    let lead = format!("replay tools: {}/quint-tools.", target.display());
    assert!(runner.starts_with(&lead), "{runner:?}");
    assert!(
        runner.contains("/stub-host/debug/kestrike-tools\nexecutable\n"),
        "{runner:?}"
    );
    assert!(absent(&lane.path("root")));
}

#[test]
fn a_refusal_appends_to_a_relative_summary_under_an_exported_directory_search_path() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let held = root.join("held");
    earlier(&held);
    git(&lane, &root, &["add", "held/quint.argv"]);
    directory(&root.join("sub"), 0o700);
    directory(&lane.path("other/sub"), 0o700);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command
        .env("EVIDENCE", &held)
        .env("GITHUB_STEP_SUMMARY", "sub/summary.md")
        .env("CDPATH", lane.path("other"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    let reason = format!(
        "a Quint run removes the earlier records under EVIDENCE, and Git tracks held/quint.argv under {}\n",
        held.display()
    );
    assert_eq!(step.stderr, format!("::error::{reason}"));
    assert_eq!(
        read(&root.join("sub/summary.md")),
        format!("- red: {reason}")
    );
    assert!(entries(&lane.path("other/sub")).is_empty());
    kept(&held, "a directory search path is exported");
}

#[test]
fn a_run_ends_at_tracked_records_whose_directory_name_ends_in_a_line_feed() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let held = root.join("held\n");
    earlier(&held);
    git(&lane, &root, &["add", "held\n/quint.argv"]);
    let before = entries(&held);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("EVIDENCE", &held);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "");
    assert_eq!(
        step.stderr,
        format!(
            "::error::a Quint run writes its records under EVIDENCE, and the name of {} holds a line feed\n",
            held.display()
        )
    );
    assert_eq!(entries(&held), before);
    kept(&held, "a name that ends in a line feed");
}

#[test]
fn a_run_names_the_shards_ahead_of_a_work_tree_beneath_them() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let inner = lane.path("evidence/shards/one");
    directory(&inner, 0o700);
    git(&lane, &inner, &["init", "--quiet", "--template="]);
    let step = lane.run(quint(&lane, &root, &["quint"]));
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "");
    assert_eq!(
        lane.read("evidence/failure.txt"),
        format!(
            "a single Quint run judges its own evidence, and {} holds shards; name another evidence directory\n",
            lane.path("evidence").display()
        )
    );
}

#[test]
fn a_run_clears_the_records_of_an_evidence_directory_whose_name_holds_an_ampersand() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let evidence = lane.path("ev&idence");
    earlier(&evidence);
    let sibling = lane.path("evidence");
    written(&sibling.join("results.json"), "sibling\n");
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("EVIDENCE", &evidence);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "curl\n");
    cleared(&evidence, "an ampersand in the name");
    assert_eq!(read(&sibling.join("results.json")), "sibling\n");
}

#[test]
fn a_run_reads_an_evidence_name_with_a_star_as_that_name_alone() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let evidence = root.join("held*");
    earlier(&evidence);
    written(&root.join("heldx/quint.argv"), "tracked\n");
    git(&lane, &root, &["add", "heldx/quint.argv"]);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("EVIDENCE", &evidence);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "curl\n");
    cleared(&evidence, "a star in the name");
    assert_eq!(read(&root.join("heldx/quint.argv")), "tracked\n");
}

#[test]
fn a_run_ends_at_a_record_name_that_is_a_directory() {
    for name in ["results.json", WITHDRAWN[0], WITHDRAWN[1]] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let evidence = lane.path("evidence");
        written(&evidence.join(name).join("kept"), "kept\n");
        written(&evidence.join("quint.exit"), "earlier\n");
        let before = entries(&evidence);
        let step = lane.run(quint(&lane, &root, &["quint", "1"]));
        assert_eq!(step.code, Some(1), "{name}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{name}");
        assert_eq!(
            step.stderr,
            format!(
                "::error::a Quint run removes the earlier records under EVIDENCE, and {}/{name} is a directory\n",
                evidence.display()
            )
        );
        assert_eq!(read(&evidence.join(name).join("kept")), "kept\n", "{name}");
        assert_eq!(read(&evidence.join("quint.exit")), "earlier\n", "{name}");
        assert_eq!(entries(&evidence), before, "{name}");
    }
}

const RM: &str = r#"#!/bin/bash
code=0
options=()
for word in "$@"; do
  case $word in
    --) ;;
    -*) options+=("$word") ;;
    */results.json) echo "rm: cannot remove '$word': Operation not permitted" >&2; code=1 ;;
    *) command -p rm "${options[@]}" -- "$word" || code=1 ;;
  esac
done
exit "$code"
"#;

#[test]
fn a_record_the_lane_cannot_unlink_keeps_no_other_record_beside_it() {
    for words in [&["quint"][..], &["quint", "1"]] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let evidence = lane.path("evidence");
        earlier(&evidence);
        executable(&lane.bin().join("rm"), RM);
        let step = lane.run(quint(&lane, &root, words));
        assert_eq!(step.code, Some(1), "{words:?}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{words:?}");
        assert_eq!(
            read(&evidence.join("results.json")),
            "earlier\n",
            "{words:?}"
        );
        assert_eq!(
            read(&evidence.join("quint/results.json")),
            "earlier\n",
            "{words:?}"
        );
        for name in &EARLIER[1..EARLIER.len() - 1] {
            assert!(absent(&evidence.join(name)), "{words:?}: {name}");
        }
        let failure = lane.read("evidence/failure.txt");
        assert!(
            failure.starts_with("rust-lane.sh failed at line "),
            "{words:?}: {failure}"
        );
        assert!(failure.contains("rm -f"), "{words:?}: {failure}");
    }
}

#[test]
fn a_run_ends_at_an_evidence_directory_that_holds_shards() {
    let rows = [
        (
            &["quint"][..],
            false,
            "a single Quint run judges its own evidence",
        ),
        (
            &["quint"],
            true,
            "a single Quint run judges its own evidence",
        ),
        (
            &["quint", "1"],
            false,
            "Quint shard 1 writes its own evidence",
        ),
        (
            &["quint", "1"],
            true,
            "Quint shard 1 writes its own evidence",
        ),
    ];
    for (words, link, lead) in rows {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let evidence = lane.path("evidence");
        if link {
            symlink("absent", evidence.join("shards")).expect("the link is made");
        } else {
            directory(&evidence.join("shards"), 0o700);
        }
        for name in ["report.json", "receipt.json", "exit.txt"] {
            written(&evidence.join(name), "the join's\n");
        }
        let step = lane.run(quint(&lane, &root, words));
        let row = format!("{words:?} {link}");
        assert_eq!(step.code, Some(1), "{row}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{row}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            format!(
                "{lead}, and {} holds shards; name another evidence directory\n",
                evidence.display()
            ),
            "{row}"
        );
        for name in ["report.json", "receipt.json", "exit.txt"] {
            assert_eq!(read(&evidence.join(name)), "the join's\n", "{row}: {name}");
        }
    }
}

#[test]
fn every_exit_behind_the_refusals_leaves_no_record_of_an_earlier_run() {
    for (words, selects, declared) in [
        (&["quint"][..], "", "{"),
        (&["quint", "1"], "", "{"),
        (&["quint", "1"], "refused", DECLARATION),
    ] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let evidence = lane.path("evidence");
        earlier(&evidence);
        written(&root.join("verification/quint/expected.json"), declared);
        let mut command = quint(&lane, &root, words);
        command.env("STUB_SELECTS", selects);
        let step = lane.run(command);
        let row = format!("{words:?} {selects}");
        assert_eq!(step.code, Some(1), "{row}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{row}");
        cleared(&evidence, &row);
        let failure = lane.read("evidence/failure.txt");
        if selects.is_empty() {
            assert!(
                failure.starts_with("rust-lane.sh failed at line "),
                "{row}: {failure}"
            );
        } else {
            assert_eq!(failure, "could not select Quint shard 1\n", "{row}");
        }
    }
}

#[test]
fn a_directory_the_lane_cannot_remove_keeps_no_record_beside_it() {
    if root() {
        return;
    }
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let evidence = lane.path("evidence");
    earlier(&evidence);
    let held = evidence.join("quint");
    fs::set_permissions(&held, fs::Permissions::from_mode(0o500)).expect("the mode is set");
    let step = lane.run(quint(&lane, &root, &["quint"]));
    fs::set_permissions(&held, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "");
    assert_eq!(read(&held.join("results.json")), "earlier\n");
    for name in &EARLIER[..EARLIER.len() - 1] {
        assert!(absent(&evidence.join(name)), "{name}");
    }
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.starts_with("rust-lane.sh failed at line "),
        "{failure}"
    );
    assert!(failure.contains("rm -rf"), "{failure}");
}

#[test]
fn a_join_ends_at_a_shards_entry_that_is_a_link_or_holds_no_directory_and_keeps_a_single_run_s_records()
 {
    for (planted, reason) in [
        ("link", "is a symbolic link"),
        ("empty", "holds no directory"),
    ] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let held = root.join("held");
        earlier(&held);
        let shards = held.join("shards");
        if planted == "link" {
            directory(&lane.path("elsewhere"), 0o700);
            symlink(lane.path("elsewhere"), &shards).expect("the link is made");
        } else {
            directory(&shards, 0o700);
        }
        let mut command = quint(&lane, &root, &["quint", "join"]);
        command.env("EVIDENCE", &held);
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{planted}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{planted}");
        let line = format!(
            "::error::the Quint join reads each shard's evidence under {shards}, and {shards} \
             {reason}\n",
            shards = shards.display()
        );
        assert!(step.stderr.ends_with(&line), "{planted}: {}", shown(&step));
        kept(&held, planted);
        assert_eq!(read(&held.join("failure.txt")), "earlier\n", "{planted}");
    }
}

#[test]
fn a_run_ends_where_the_start_resolved_no_directory_behind_a_check_that_passed() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    symlink("absent", root.join("dangling")).expect("the link is made");
    let held = root.join("dangling/held");
    let host = host().expect("the launcher builds the tools' binary");
    let passing = format!(
        "#!/bin/bash\n[ \"$2 $3\" != 'lane-read evidence' ] || exit 0\nexec {} \"$@\"\n",
        shell_word(&peak_binary(&host))
    );
    executable(&lane.path("passing-tools"), &passing);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command
        .env("EVIDENCE", &held)
        .env("STUB_TOOLS", lane.path("passing-tools"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    let line = format!(
        "::error::EVIDENCE cannot be entered at {}, whose earlier records a Quint run removes\n",
        held.display()
    );
    assert!(step.stderr.ends_with(&line), "{}", shown(&step));
    assert_eq!(calls(&lane), "");
}

#[test]
fn a_join_removes_the_failure_of_an_earlier_single_run() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let evidence = lane.path("evidence");
    for name in WITHDRAWN {
        written(&evidence.join(name), "earlier\n");
    }
    for name in JUDGED {
        written(&evidence.join(name), "a single run's\n");
    }
    let step = lane.run(quint(&lane, &root, &["quint", "join"]));
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "");
    assert_eq!(
        lane.read("evidence/failure.txt"),
        format!(
            "the Quint join needs each shard's evidence under {}/shards\n",
            evidence.display()
        )
    );
    for name in WITHDRAWN {
        assert_eq!(read(&evidence.join(name)), "earlier\n", "{name}");
    }
    for name in JUDGED {
        assert_eq!(read(&evidence.join(name)), "a single run's\n", "{name}");
    }
    directory(&evidence.join("shards"), 0o700);
    written(&evidence.join("failure.txt"), "earlier\n");
    let shard = evidence.join("shards/quint-shard-1-42-1");
    for name in WITHDRAWN {
        written(&evidence.join(name), "earlier\n");
        written(&shard.join(name), "the shard's\n");
    }
    let step = lane.run(quint(&lane, &root, &["quint", "join"]));
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), "judge\n");
    assert!(absent(&evidence.join("failure.txt")));
    for name in WITHDRAWN {
        assert!(absent(&evidence.join(name)), "{name}");
        assert_eq!(read(&shard.join(name)), "the shard's\n", "{name}");
    }
    assert_eq!(lane.read("evidence/exit.txt"), "0\n");
    let held = evidence.join(WITHDRAWN[0]);
    written(&held.join("kept"), "kept\n");
    written(&evidence.join(WITHDRAWN[1]), "earlier\n");
    let step = lane.run(quint(&lane, &root, &["quint", "join"]));
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "judge\n");
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.starts_with("rust-lane.sh failed at line "),
        "{failure}"
    );
    assert!(failure.contains("rm -f"), "{failure}");
    assert_eq!(read(&held.join("kept")), "kept\n");
    assert!(absent(&evidence.join(WITHDRAWN[1])));
    for name in JUDGED {
        assert!(absent(&evidence.join(name)), "{name}");
    }
    fs::remove_dir_all(&held).expect("the directory is removed");
    let link = lane.path("link");
    symlink(&evidence, &link).expect("the link is made");
    for ending in ["/", "/."] {
        for name in WITHDRAWN.iter().chain(&JUDGED) {
            written(&evidence.join(name), "earlier\n");
        }
        let mut command = quint(&lane, &root, &["quint", "join"]);
        command.env("EVIDENCE", format!("{}{ending}", link.display()));
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{ending}: {}", shown(&step));
        assert_eq!(calls(&lane), "judge\n", "{ending}");
        for name in WITHDRAWN.iter().chain(&JUDGED) {
            assert_eq!(read(&evidence.join(name)), "earlier\n", "{ending}: {name}");
        }
        assert_eq!(
            lane.read("evidence/failure.txt"),
            format!(
                "the Quint join reads EVIDENCE as it is named, and {} is a symbolic link\n",
                link.display()
            ),
            "{ending}"
        );
    }
}

fn commit(lane: &Lane, root: &Path, name: &str) -> String {
    let mut command = scratch_git(lane, lane.command(which("git")));
    command
        .args(["rev-parse", "--verify", name])
        .current_dir(root);
    let read = lane.run(command);
    assert_eq!(read.code, Some(0), "{name}: {}", read.stderr);
    read.stdout.trim().to_owned()
}

fn utf8(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 scratch path")
}

const SHA256SUM: &str = r#"#!/bin/bash
: > "$STUB_REACHED"
while [ ! -e "$STUB_SIGNALLED" ]; do sleep 0.01; done
exec "$STUB_SHA256SUM"
"#;

/// Under `.git/refs/heads` the names `failure.txt` and `exit.txt` are branches' loose refs. At
/// startup, `sha256sum` reads `Cargo.lock` to compute `LOCK_DIGEST`.
#[test]
fn a_start_that_fails_or_that_a_signal_ends_writes_nothing_under_an_unchecked_evidence_directory() {
    for (arm, words) in [
        ("unread", &["quint"][..]),
        ("unread", &["quint", "1"]),
        ("unread", &["quint", "join"]),
        ("signal", &["quint"]),
        ("signal", &["quint", "1"]),
        ("signal", &["quint", "join"]),
    ] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let at = head(&lane, &root);
        let held = root.join(".git/refs/heads");
        for branch in ["failure.txt", "exit.txt", "shards/one"] {
            let name = format!("refs/heads/{branch}");
            git(&lane, &root, &["update-ref", &name, &at]);
        }
        let before = entries(&held);
        let mut command = quint(&lane, &root, words);
        command.env("EVIDENCE", &held);
        let row = format!("{arm} {words:?}");
        let said = if arm == "unread" {
            executable(&lane.bin().join("sha256sum"), "#!/bin/sh\nexit 1\n");
            let step = lane.run(command);
            assert_eq!(step.code, Some(1), "{row}: {}", shown(&step));
            Some(step)
        } else {
            executable(&lane.bin().join("sha256sum"), SHA256SUM);
            command
                .env("STUB_REACHED", lane.path("reached"))
                .env("STUB_SIGNALLED", lane.path("signalled"))
                .env("STUB_SHA256SUM", which("sha256sum"));
            let running = lane.start(command);
            assert!(
                waited(|| lane.path("reached").exists()),
                "{row}: the lane's start reads the lock"
            );
            signal(running.pid(), libc::SIGTERM);
            written(&lane.path("signalled"), "");
            let (status, stdout, stderr) = running.wait(LIMIT);
            assert_eq!(status.code(), Some(143), "{row}: {stdout}{stderr}");
            None
        };
        assert_eq!(calls(&lane), "", "{row}");
        for branch in ["failure.txt", "exit.txt", "shards/one"] {
            let name = format!("refs/heads/{branch}");
            assert_eq!(commit(&lane, &root, &name), at, "{row}: {branch}");
        }
        assert_eq!(entries(&held), before, "{row}");
        if let Some(step) = said {
            let line = "::error::sha256sum cannot read Cargo.lock at the lane's start\n";
            assert!(step.stderr.ends_with(line), "{row}: {}", shown(&step));
            assert_eq!(lane.read("summary.md"), format!("- red: {}", &line[9..]));
        }
    }
}

#[test]
fn an_evidence_directory_the_lane_makes_is_made_behind_its_checks() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let lead = "a Quint run removes the earlier records under EVIDENCE, and";
    let refused = root.join(".git/refs/heads/made/deeper");
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("EVIDENCE", &refused);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(
        step.stderr,
        format!(
            "::error::{lead} {} stands in a directory named .git\n",
            refused.display()
        )
    );
    assert!(absent(&root.join(".git/refs/heads/made")));
    assert_eq!(calls(&lane), "");
    let made = lane.path("new/deeper");
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("EVIDENCE", &made);
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    assert_eq!(read(&made.join("quint.exit")), "0\n");
}

/// Under `.git/refs/heads` each record's name is a branch's loose ref and `quint` holds the
/// branches below that name. The branch `shards/one` gives the join its `shards` directory.
#[test]
fn a_run_and_a_join_end_at_an_evidence_directory_inside_a_git_directory() {
    let branches = [
        "cargo-config.json",
        "config.txt",
        "results.json",
        "report.json",
        "receipt.json",
        "exit.txt",
        "failure.txt",
        "quint/one",
        "shards/one",
    ];
    for (arm, words) in [
        ("heads", &["quint"][..]),
        ("heads", &["quint", "1"]),
        ("heads", &["quint", "join"]),
        ("linked", &["quint", "join"]),
        ("separate", &["quint"]),
        ("separate", &["quint", "join"]),
        ("tree", &["quint", "1"]),
        ("tree", &["quint", "join"]),
        ("inside", &["quint"]),
        ("inside", &["quint", "join"]),
    ] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let at = head(&lane, &root);
        let kind = if words.ends_with(&["join"]) {
            "join"
        } else {
            "run"
        };
        let lead = format!("a Quint {kind} removes the earlier records under EVIDENCE, and");
        let (held, named, reason) = match arm {
            "heads" | "linked" => {
                let held = root.join(".git/refs/heads");
                for branch in branches {
                    let name = format!("refs/heads/{branch}");
                    git(&lane, &root, &["update-ref", &name, &at]);
                }
                let named = if arm == "linked" {
                    let link = lane.path("link");
                    symlink(&held, &link).expect("the link is made");
                    link
                } else {
                    held.clone()
                };
                let reason = format!(
                    "{lead} {} stands in a directory named .git\n",
                    named.display()
                );
                (held, named, reason)
            }
            "separate" => {
                let (meta, work) = (lane.path("meta"), lane.path("work"));
                directory(&work, 0o700);
                let init = ["init", "--quiet", "--template=", "--separate-git-dir"];
                git(&lane, &work, &[&init[..], &[utf8(&meta)]].concat());
                let held = meta.join("refs/heads");
                earlier(&held);
                directory(&held.join("shards/one"), 0o700);
                let meta = fs::canonicalize(&meta).expect("the Git directory resolves");
                let reason = format!(
                    "{lead} {} stands in the Git directory {}\n",
                    held.display(),
                    meta.display()
                );
                (held.clone(), held, reason)
            }
            _ => {
                let bare = lane.path("bare");
                let clone = ["clone", "--quiet", "--bare", "--template=", "."];
                git(&lane, &root, &[&clone[..], &[utf8(&bare)]].concat());
                let tree = match arm {
                    "inside" => bare.join("inside"),
                    _ => lane.path("tree"),
                };
                git(&lane, &bare, &["worktree", "add", "--quiet", utf8(&tree)]);
                let (held, stands) = match arm {
                    "inside" => (tree.join("held"), "common directory"),
                    _ => (bare.join("worktrees/tree"), "Git directory"),
                };
                earlier(&held);
                directory(&held.join("shards/one"), 0o700);
                let inside = match arm {
                    "inside" => fs::canonicalize(&bare),
                    _ => fs::canonicalize(&held),
                };
                let reason = format!(
                    "{lead} {} stands in the {stands} {}\n",
                    held.display(),
                    inside.expect("the Git directory resolves").display()
                );
                (held.clone(), held, reason)
            }
        };
        let before = entries(&held);
        let mut command = quint(&lane, &root, words);
        command.env("EVIDENCE", &named);
        let step = lane.run(command);
        let row = format!("{arm} {words:?}");
        assert_eq!(step.code, Some(1), "{row}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{row}");
        assert_eq!(
            (step.stdout.as_str(), step.stderr.as_str()),
            ("", format!("::error::{reason}").as_str()),
            "{row}"
        );
        assert_eq!(lane.read("summary.md"), format!("- red: {reason}"), "{row}");
        assert_eq!(entries(&held), before, "{row}");
        if matches!(arm, "heads" | "linked") {
            for branch in branches {
                let name = format!("refs/heads/{branch}");
                assert_eq!(commit(&lane, &root, &name), at, "{row}: {branch}");
            }
        } else {
            assert_eq!(read(&held.join("failure.txt")), "earlier\n", "{row}");
            kept(&held, &row);
        }
    }
}

#[test]
fn a_join_ends_at_an_evidence_directory_it_may_not_write() {
    let lead = "a Quint join removes the earlier records under EVIDENCE, and";
    let mut arms = vec![
        ("step", ""),
        ("top", ""),
        ("tree", ""),
        ("other", "config.txt"),
        ("linked", "config.txt"),
        ("summary", "config.txt"),
        ("unsharded", "config.txt"),
        ("ampersand", "exit.txt"),
        ("worktree", "report.json"),
        ("configured", "report.json"),
    ];
    arms.extend(
        JOIN_REMOVES
            .iter()
            .chain(&JUDGE_WRITES)
            .map(|name| ("tracked", *name)),
    );
    for (arm, name) in arms {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let held = match arm {
            "step" => lane.path("held"),
            "top" => root.clone(),
            "tree" => lane.path("other"),
            "other" => lane.path("other/held"),
            "ampersand" => root.join("r&d/held"),
            _ => root.join("held"),
        };
        if arm != "unsharded" {
            directory(&held.join("shards/one"), 0o700);
        }
        for kept in JOIN_REMOVES.iter().chain(&JUDGE_WRITES) {
            written(&held.join(kept), "earlier\n");
        }
        let (named, reason) = match arm {
            "step" => {
                let spelled = lane.path("evidence/../held");
                let reason = format!("{lead} {} holds a .. step\n", spelled.display());
                (spelled, reason)
            }
            "top" => (
                held.clone(),
                format!("{lead} {} is the checkout's top\n", held.display()),
            ),
            "tree" => {
                git(&lane, &held, &["init", "--quiet", "--template="]);
                let inside = fs::canonicalize(&held).expect("the work tree resolves");
                let reason = format!(
                    "{lead} {} holds a Git work tree at {}\n",
                    held.display(),
                    inside.display()
                );
                (held.clone(), reason)
            }
            "other" => {
                let other = lane.path("other");
                git(&lane, &other, &["init", "--quiet", "--template="]);
                git(&lane, &other, &["add", "held/config.txt"]);
                let reason = format!(
                    "{lead} Git tracks held/config.txt under {}\n",
                    held.display()
                );
                (held.clone(), reason)
            }
            "linked" => {
                git(&lane, &root, &["add", "held/config.txt"]);
                let link = lane.path("link");
                symlink(&held, &link).expect("the link is made");
                let reason = format!(
                    "{lead} Git tracks held/config.txt under {}\n",
                    link.display()
                );
                (link, reason)
            }
            _ => {
                let tracked = held
                    .strip_prefix(&root)
                    .expect("the directory stands under the top")
                    .join(name);
                let tracked = utf8(&tracked);
                let above = root.parent().expect("the top has a parent");
                if arm == "configured" {
                    git(&lane, &root, &["config", "core.worktree", utf8(above)]);
                }
                git(&lane, &root, &["add", tracked]);
                if arm == "worktree" {
                    git(&lane, &root, &["config", "core.worktree", utf8(above)]);
                }
                written(&held.join(name), "edited\n");
                let listed = match arm {
                    "configured" => format!("root/{tracked}"),
                    _ => tracked.to_owned(),
                };
                let reason = format!("{lead} Git tracks {listed} under {}\n", held.display());
                (held.clone(), reason)
            }
        };
        let before = entries(&held);
        let mut command = quint(&lane, &root, &["quint", "join"]);
        command.env("EVIDENCE", &named);
        if arm == "summary" {
            command.env("GITHUB_STEP_SUMMARY", held.join("summary.md"));
        }
        let step = lane.run(command);
        let row = format!("{arm} {name}");
        assert_eq!(step.code, Some(1), "{row}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{row}");
        assert_eq!(
            (step.stdout.as_str(), step.stderr.as_str()),
            ("", format!("::error::{reason}").as_str()),
            "{row}"
        );
        if arm == "summary" {
            assert!(absent(&lane.path("summary.md")), "{row}");
        } else {
            assert_eq!(lane.read("summary.md"), format!("- red: {reason}"), "{row}");
        }
        assert_eq!(entries(&held), before, "{row}");
        for kept in JOIN_REMOVES.iter().chain(&JUDGE_WRITES) {
            let edited = matches!(
                arm,
                "tracked" | "summary" | "ampersand" | "worktree" | "configured" | "unsharded"
            );
            let bytes = if edited && *kept == name {
                "edited\n"
            } else {
                "earlier\n"
            };
            assert_eq!(read(&held.join(kept)), bytes, "{row}: {kept}");
        }
    }
}

#[test]
fn a_join_writes_under_a_linked_ancestor_and_beside_tracked_files_it_leaves() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let real = lane.path("real/join");
    directory(&real.join("shards/one"), 0o700);
    symlink("real", lane.path("alias")).expect("the link is made");
    let spelled = lane.path("alias/join");
    let mut command = quint(&lane, &root, &["quint", "join"]);
    command
        .env("EVIDENCE", &spelled)
        .env("STUB_JUDGED", lane.path("judged"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), "judge\n");
    assert_eq!(
        lane.read("judged"),
        format!("--evidence\n{}\n", spelled.display())
    );
    assert_eq!(read(&real.join("exit.txt")), "0\n");
    let held = root.join("held");
    let tracked = [
        "held/notes.txt",
        "held/shards/quint-shard-1-42-1/results.json",
    ];
    for path in tracked {
        written(&root.join(path), "tracked\n");
        git(&lane, &root, &["add", path]);
    }
    let mut command = quint(&lane, &root, &["quint", "join"]);
    command.env("EVIDENCE", &held);
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), "judge\njudge\n");
    assert_eq!(read(&held.join("exit.txt")), "0\n");
    for path in tracked {
        assert_eq!(read(&root.join(path)), "tracked\n", "{path}");
    }
}

#[test]
fn a_join_that_ends_ahead_of_its_report_leaves_no_record_of_an_earlier_join() {
    for arm in ["unlink", "judge"] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let evidence = lane.path("evidence");
        directory(&evidence.join("shards/one"), 0o700);
        for name in JUDGED {
            written(&evidence.join(name), "an earlier join's\n");
        }
        for name in JUDGE_WRITES {
            written(&evidence.join(name), "an earlier join's\n");
        }
        let mut command = quint(&lane, &root, &["quint", "join"]);
        if arm == "unlink" {
            written(&evidence.join(WITHDRAWN[0]).join("kept"), "kept\n");
        } else {
            command.env("STUB_JUDGE", "2");
        }
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{arm}: {}", shown(&step));
        let failure = lane.read("evidence/failure.txt");
        if arm == "unlink" {
            assert_eq!(calls(&lane), "", "{arm}");
            assert!(
                failure.starts_with("rust-lane.sh failed at line ") && failure.contains("rm -f"),
                "{failure}"
            );
            assert!(absent(&evidence.join("exit.txt")), "{arm}");
        } else {
            assert_eq!(calls(&lane), "judge\n", "{arm}");
            assert_eq!(failure, "the Quint judge exited 2 and wrote no report\n");
            assert_eq!(lane.read("evidence/exit.txt"), "2\n", "{arm}");
        }
        for name in ["credit.json", "report.json", "receipt.json"] {
            assert!(absent(&evidence.join(name)), "{arm}: {name}");
        }
        for name in JUDGE_WRITES {
            let kept = read(&evidence.join(name));
            assert_eq!(kept, "an earlier join's\n", "{arm}: {name}");
        }
    }
}

#[test]
fn a_join_whose_judge_writes_a_report_ends_with_its_reason_or_keeps_the_new_report() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let evidence = lane.path("evidence");
    directory(&evidence.join("shards/one"), 0o700);
    written(&evidence.join("report.json"), "an earlier join's\n");
    let mut refused = quint(&lane, &root, &["quint", "join"]);
    refused
        .env("STUB_JUDGE", "1")
        .env("STUB_REPORT", r#"{"reason": "a shard is refused"}"#);
    let step = lane.run(refused);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "judge\n");
    assert_eq!(
        lane.read("evidence/failure.txt"),
        "the Quint judgment refused: a shard is refused\n"
    );
    assert_eq!(lane.read("evidence/exit.txt"), "1\n");
    let mut passed = quint(&lane, &root, &["quint", "join"]);
    passed.env("STUB_REPORT", r#"{"code": 0}"#);
    let step = lane.run(passed);
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), "judge\njudge\n");
    assert_eq!(lane.read("evidence/report.json"), "{\"code\": 0}\n");
    assert_eq!(lane.read("evidence/exit.txt"), "0\n");
    assert!(absent(&evidence.join("failure.txt")));
    let lock =
        "Cargo.lock changed during the lane; a command resolved the workspace without --locked\n";
    for (at, code, failure) in [
        ("kill -KILL \"$PPID\"", None, None),
        ("printf '# resolved\\n' >> Cargo.lock", Some(1), Some(lock)),
    ] {
        let mut ended = quint(&lane, &root, &["quint", "join"]);
        ended
            .env("STUB_REPORT", r#"{"code": 0}"#)
            .env("STUB_AT_JUDGE", at);
        let step = lane.run(ended);
        assert_eq!(step.code, code, "{at}: {}", shown(&step));
        assert_eq!(lane.read("evidence/exit.txt"), "pending\n", "{at}");
        assert_eq!(lane.read("evidence/receipt.json"), "judged\n", "{at}");
        let written = evidence.join("failure.txt");
        let written = (!absent(&written)).then(|| read(&written));
        assert_eq!(written.as_deref(), failure, "{at}");
    }
}

#[test]
fn a_join_stopped_in_its_removal_leaves_no_receipt_without_its_end() {
    let removed = [&JUDGED[..], &WITHDRAWN[..], &["failure.txt"]].concat();
    for last in &removed {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let evidence = lane.path("evidence");
        directory(&evidence.join("shards/one"), 0o700);
        for name in &removed {
            written(&evidence.join(name), "an earlier join's\n");
        }
        let real = shell_word(&which("rm"));
        let stops = format!(
            "#!/bin/bash\nfor name in \"$@\"; do\n  [[ $name != -* ]] || continue\n  {real} -f -- \"$name\"\n  \
             [ \"${{name##*/}}\" != {last} ] || {{ kill -KILL \"$PPID\"; exit 1; }}\ndone\n"
        );
        executable(&lane.bin().join("rm"), &stops);
        let step = lane.run(quint(&lane, &root, &["quint", "join"]));
        assert_eq!(step.code, None, "{last}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{last}");
        assert!(absent(&evidence.join(last)), "{last}");
        for credit in ["receipt.json", "report.json", "credit.json"] {
            assert!(
                absent(&evidence.join(credit)) || !absent(&evidence.join("exit.txt")),
                "{credit} of the earlier join stands with no end behind the removal of {last}"
            );
        }
    }
}

#[test]
fn the_tools_build_starts_from_sources_the_commit_holds() {
    let refused = [
        ("crates/kestrike-tools/src/extra.rs", "", "??"),
        ("crates/kept-threads/build.rs", "", "??"),
        ("crates/unit-test-attribute/src/extra.rs", "", "??"),
        ("scripts/tool.sh", "", "??"),
        ("Cargo.toml", "", "??"),
        ("crates/kestrike/src/extra.rs", "", "??"),
        ("crates/spdk-sys/src/extra.rs", "", "??"),
        (".cargo/config.toml", "", "??"),
        (".github/workflows/agent-checks.yml", "", "??"),
        ("crates/kestrike-tools/src/extra.rs", "extra.rs\n", "!!"),
        ("crates/kestrike/src/extra.rs", "extra.rs\n", "!!"),
    ];
    for (path, ignore, mark) in refused {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        written(&root.join(path), "\n");
        written(&root.join(".gitignore"), ignore);
        let step = lane.run(quint(&lane, &root, &["quint", "1"]));
        assert_eq!(step.code, Some(1), "{path}: {}", shown(&step));
        assert_eq!(calls(&lane), "identity\n", "{path}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            unsourced(
                &head(&lane, &root),
                &format!("the sources the Quint lane builds differ from the commit: {mark} {path}")
            )
        );
    }
    let passed = [
        ("crates/campaign-supervisor/src/extra.rs", ""),
        (".cargo/mutants.toml", ""),
        (".github/workflows/extra.yml", ""),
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

fn committed(lane: &Lane, root: &Path) {
    written(&root.join("scripts/tool.sh"), "one\n");
    git(lane, root, &["add", "scripts/tool.sh"]);
    let commit = ["commit", "--quiet", "-m", "one"];
    git(lane, root, &[&IDENTITY[..], &commit[..]].concat());
}

#[test]
fn the_tools_build_ends_at_a_changed_tracked_source_and_at_a_failed_listing() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    committed(&lane, &root);
    let at = head(&lane, &root);
    let step = lane.run(quint(&lane, &root, &["quint", "1"]));
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    fs::write(root.join("scripts/tool.sh"), "two\n").expect("the launcher is rewritten");
    let step = lane.run(quint(&lane, &root, &["quint", "1"]));
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), format!("{REACHED}identity\n"));
    assert_eq!(
        lane.read("evidence/failure.txt"),
        unsourced(
            &at,
            "the sources the Quint lane builds differ from the commit:  M scripts/tool.sh"
        )
    );
    let mut outside = quint(&lane, &root, &["quint", "1"]);
    outside.env("GIT_DIR", lane.path("absent"));
    let step = lane.run(outside);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), format!("{REACHED}identity\nidentity\n"));
    assert_eq!(
        lane.read("evidence/failure.txt"),
        unsourced(
            &at,
            "the sources the Quint lane builds differ from the commit:  M scripts/tool.sh"
        )
    );
    executable(
        &lane.bin().join("git"),
        "#!/bin/bash\ncase \" $* \" in *\" status \"*) exit 1 ;; esac\nexec \"$STUB_GIT\" \"$@\"\n",
    );
    let mut unlisted = quint(&lane, &root, &["quint", "1"]);
    unlisted.env("STUB_GIT", which("git"));
    let step = lane.run(unlisted);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(
        calls(&lane),
        format!("{REACHED}identity\nidentity\nidentity\n")
    );
    assert_eq!(
        lane.read("evidence/failure.txt"),
        unsourced(
            &at,
            "git status could not list the sources the Quint lane builds: git exited 1: "
        )
    );
}

#[test]
fn the_tools_build_ends_at_a_changed_source_a_replace_ref_shows_as_the_commit_s() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    committed(&lane, &root);
    fs::write(root.join("scripts/tool.sh"), "two\n").expect("the launcher is rewritten");
    git(&lane, &root, &["add", "scripts/tool.sh"]);
    let commit = [
        "-c",
        "user.name=case",
        "-c",
        "user.email=case@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "core.hooksPath=",
        "commit",
        "--quiet",
        "-m",
        "two",
    ];
    git(&lane, &root, &commit);
    git(&lane, &root, &["reset", "--quiet", "--soft", "HEAD~1"]);
    git(&lane, &root, &["replace", "HEAD", "ORIG_HEAD"]);
    let step = lane.run(quint(&lane, &root, &["quint", "1"]));
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "identity\n");
    assert_eq!(
        lane.read("evidence/failure.txt"),
        unsourced(
            &head(&lane, &root),
            "the sources the Quint lane builds differ from the commit: M  scripts/tool.sh"
        )
    );
}

#[test]
fn the_tools_build_ends_at_a_changed_source_whose_index_entry_git_skips() {
    for (mark, tag) in [("--assume-unchanged", "h"), ("--skip-worktree", "S")] {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        committed(&lane, &root);
        git(&lane, &root, &["update-index", mark, "scripts/tool.sh"]);
        fs::write(root.join("scripts/tool.sh"), "two\n").expect("the launcher is rewritten");
        let step = lane.run(quint(&lane, &root, &["quint", "1"]));
        assert_eq!(step.code, Some(1), "{mark}: {}", shown(&step));
        assert_eq!(calls(&lane), "identity\n", "{mark}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            unsourced(
                &head(&lane, &root),
                &format!(
                    "the sources the Quint lane builds hold an index entry marked to be skipped: \
                     {tag} scripts/tool.sh"
                )
            ),
            "{mark}"
        );
    }
}

#[test]
fn the_tools_build_ends_at_a_changed_source_a_stale_monitor_passes_over() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    committed(&lane, &root);
    let at = head(&lane, &root);
    let monitor = lane.path("monitor");
    executable(&monitor, "#!/bin/sh\nprintf 'token\\0'\n");
    let hook = monitor.to_str().expect("a UTF-8 scratch path");
    git(&lane, &root, &["config", "core.fsmonitor", hook]);
    git(&lane, &root, &["config", "core.fsmonitorHookVersion", "2"]);
    git(&lane, &root, &["update-index", "--fsmonitor"]);
    git(&lane, &root, &["status", "--porcelain"]);
    fs::write(root.join("scripts/tool.sh"), "two\n").expect("the launcher is rewritten");
    let step = lane.run(quint(&lane, &root, &["quint", "1"]));
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "identity\n");
    assert_eq!(
        lane.read("evidence/failure.txt"),
        unsourced(
            &at,
            "the sources the Quint lane builds differ from the commit:  M scripts/tool.sh"
        )
    );
}

/// Cargo reads a `.cargo/config` at the checkout's top, and a link of that name stands for the
/// file Cargo would read once the link's target exists. The lane ends at a file and at a link
/// whose target is absent.
#[test]
fn the_tools_build_ends_at_a_root_cargo_config() {
    for linked in [false, true] {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        if linked {
            directory(&root.join(".cargo"), 0o700);
            symlink("absent", root.join(".cargo/config")).expect("the link is made");
        } else {
            written(&root.join(".cargo/config"), "");
        }
        let step = lane.run(quint(&lane, &root, &["quint", "1"]));
        assert_eq!(step.code, Some(1), "{linked}: {}", shown(&step));
        assert_eq!(calls(&lane), "identity\n", "{linked}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            unsourced(
                &head(&lane, &root),
                "the tools' build would read .cargo/config, which the Quint identity leaves unbound"
            ),
            "{linked}"
        );
    }
}

/// The lane checks its sources again behind the runner, ahead of the exit record. A file that
/// appears under a crate the replay builds while the runner runs ends the lane with the runner's
/// words recorded, no exit record and the tools' build removed.
#[test]
fn a_source_that_changes_while_the_runner_runs_ends_the_lane_ahead_of_its_exit_record() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("STUB_SOURCE", root.join("crates/kestrike/src/extra.rs"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    assert_eq!(
        lane.read("evidence/failure.txt"),
        unsourced(
            &head(&lane, &root),
            "the sources the Quint lane builds differ from the commit: ?? \
             crates/kestrike/src/extra.rs"
        )
    );
    assert!(lane.path("evidence/quint.argv").is_file());
    assert!(absent(&lane.path("evidence/quint.exit")));
    let (directory, _) = built(&lane, &root);
    assert!(absent(&directory), "the lane removes its build");
}

/// The workspace's `Cargo.toml` holds the profiles and the members of the lane's builds. A change
/// to the tracked manifest that stands behind the runner ends the lane ahead of the exit record,
/// with the manifest's name in the refusal.
#[test]
fn a_workspace_manifest_that_changes_while_the_runner_runs_ends_the_lane_ahead_of_its_exit_record()
{
    let lane = Lane::new();
    let root = rooted(&lane, true);
    written(&root.join("Cargo.toml"), "[workspace]\n");
    git(&lane, &root, &["add", "Cargo.toml"]);
    committed(&lane, &root);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("STUB_SOURCE", root.join("Cargo.toml"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    assert_eq!(
        lane.read("evidence/failure.txt"),
        unsourced(
            &head(&lane, &root),
            "the sources the Quint lane builds differ from the commit:  M Cargo.toml"
        )
    );
    assert!(absent(&lane.path("evidence/quint.exit")));
}

#[test]
fn a_cargo_configuration_or_a_toolchain_pin_that_changes_while_the_runner_runs_ends_the_lane() {
    for path in [".cargo/config.toml", ".github/workflows/agent-checks.yml"] {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        written(&root.join(path), "tracked\n");
        git(&lane, &root, &["add", path]);
        committed(&lane, &root);
        let mut command = quint(&lane, &root, &["quint", "1"]);
        command.env("STUB_SOURCE", root.join(path));
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{path}: {}", shown(&step));
        assert_eq!(calls(&lane), REACHED, "{path}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            unsourced(
                &head(&lane, &root),
                &format!("the sources the Quint lane builds differ from the commit:  M {path}")
            ),
            "{path}"
        );
        assert!(absent(&lane.path("evidence/quint.exit")), "{path}");
    }
}

/// A checkout that stands clean at another commit behind the runner holds other sources than the
/// identity named. The runner here adds a commit and leaves the tree clean: the lane ends ahead
/// of the exit record, names both commits and removes its build.
#[test]
fn a_checkout_that_moves_to_another_commit_while_the_runner_runs_ends_the_lane() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    committed(&lane, &root);
    let before = head(&lane, &root);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("STUB_MOVED", "1");
    let step = lane.run(command);
    let after = head(&lane, &root);
    assert_ne!(before, after, "the stand-in runner adds a commit");
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    assert_eq!(
        lane.read("evidence/failure.txt"),
        unsourced(
            &before,
            &format!(
                "the checkout moved from the commit {before} to the commit {after} while the \
                 Quint lane ran"
            )
        )
    );
    assert!(lane.path("evidence/quint.argv").is_file());
    assert!(absent(&lane.path("evidence/quint.exit")));
    let (directory, _) = built(&lane, &root);
    assert!(absent(&directory), "the lane removes its build");
}

/// The lane succeeds when `GIT_OBJECT_DIRECTORY` points to an empty directory. A `show-ref` that
/// exits 128 with a line other than Git's for an unborn HEAD, or that prints a second line beside
/// the commit ID, ends the lane with exit 1 and no further call of the judge.
#[test]
fn the_lane_reads_head_without_an_exported_object_directory_and_ends_at_a_read_that_fails() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let empty = lane.path("objects");
    directory(&empty, 0o700);
    let mut exported = quint(&lane, &root, &["quint", "1"]);
    exported.env("GIT_OBJECT_DIRECTORY", &empty);
    let step = lane.run(exported);
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    let rows = [
        (
            "echo 'fatal: the stand-in reads no ref' >&2; exit 128",
            "git show-ref could not read the checkout's commit: fatal: the stand-in reads no ref\n",
        ),
        (
            "echo 'warning: the stand-in adds a line'; exec \"$STUB_GIT\" \"$@\"",
            "git show-ref printed no commit ID for HEAD: warning: the stand-in adds a line\n",
        ),
    ];
    for (body, failure) in rows {
        let script = format!(
            "#!/bin/bash\ncase \" $* \" in *\" show-ref \"*) {body} ;; esac\nexec \"$STUB_GIT\" \"$@\"\n"
        );
        executable(&lane.bin().join("git"), &script);
        let mut unread = quint(&lane, &root, &["quint", "1"]);
        unread.env("STUB_GIT", which("git"));
        let step = lane.run(unread);
        assert_eq!(step.code, Some(1), "{body}: {}", shown(&step));
        assert_eq!(calls(&lane), REACHED, "{body}");
        assert_eq!(lane.read("evidence/failure.txt"), failure, "{body}");
    }
}

#[test]
fn a_process_that_keeps_the_read_of_head_s_output_open_holds_no_lane() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let held = lane.path("holder");
    let script = "#!/bin/bash\n[ \"$*\" != 'show-ref --verify --hash HEAD' ] || \
                  { setsid sleep 45 & echo $! > \"$STUB_HOLDER\"; }\nexec \"$STUB_GIT\" \"$@\"\n";
    executable(&lane.bin().join("git"), script);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command
        .env("STUB_GIT", which("git"))
        .env("STUB_HOLDER", &held);
    let began = std::time::Instant::now();
    let step = lane.run(command);
    let took = began.elapsed();
    let holder: u32 = read(&held).trim().parse().expect("the holder's ID");
    signal(holder, libc::SIGKILL);
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert!(took < Duration::from_secs(30), "{took:?}: {}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
}

#[test]
fn a_read_of_head_that_stalls_ends_the_lane_at_its_deadline_with_the_read_s_name() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let script = "#!/bin/bash\n[ \"$*\" != 'show-ref --verify --hash HEAD' ] || exec sleep 600\n\
                  exec \"$STUB_GIT\" \"$@\"\n";
    executable(&lane.bin().join("git"), script);
    let mut stalled = quint(&lane, &root, &["quint", "1"]);
    stalled.env("STUB_GIT", which("git"));
    let began = std::time::Instant::now();
    let step = lane.run_within(stalled, Duration::from_secs(150));
    let took = began.elapsed();
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert!(
        took >= Duration::from_secs(60),
        "{took:?}: {}",
        shown(&step)
    );
    assert_eq!(
        lane.read("evidence/failure.txt"),
        "git show-ref --verify --hash HEAD did not end within its 60s deadline\n"
    );
    assert_eq!(calls(&lane), "");
}

/// With an unborn HEAD and a tag named `HEAD`, the lane passes an empty `--revision` argument to
/// `judge-quint sources`.
#[test]
fn the_lane_reads_an_unborn_head_as_no_commit_beside_a_tag_named_head() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let tagged = head(&lane, &root);
    git(&lane, &root, &["update-ref", "refs/tags/HEAD", &tagged]);
    git(&lane, &root, &["symbolic-ref", "HEAD", "refs/heads/none"]);
    let step = lane.run(quint(&lane, &root, &["quint", "1"]));
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "identity\n");
    assert_eq!(
        lane.read("evidence/failure.txt"),
        unsourced(
            "",
            "the sources the Quint lane builds differ from the commit's blobs: Cargo.lock"
        )
    );
}

/// Git refuses `--literal-pathspecs` beside another pathspec mode that the environment sets.
#[test]
fn a_join_lists_tracked_entries_under_each_exported_pathspec_mode() {
    for name in [
        "GIT_LITERAL_PATHSPECS",
        "GIT_GLOB_PATHSPECS",
        "GIT_NOGLOB_PATHSPECS",
        "GIT_ICASE_PATHSPECS",
    ] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let held = root.join("held");
        directory(&held.join("shards/one"), 0o700);
        let mut join = quint(&lane, &root, &["quint", "join"]);
        join.env("EVIDENCE", &held).env(name, "1");
        let step = lane.run(join);
        assert_eq!(step.code, Some(0), "{name}: {}", shown(&step));
        assert_eq!(calls(&lane), "judge\n", "{name}");
        written(&held.join("report.json"), "tracked\n");
        git(&lane, &root, &["add", "held/report.json"]);
        let mut join = quint(&lane, &root, &["quint", "join"]);
        join.env("EVIDENCE", &held).env(name, "1");
        let step = lane.run(join);
        assert_eq!(step.code, Some(1), "{name}: {}", shown(&step));
        assert_eq!(
            step.stderr,
            format!(
                "::error::a Quint join removes the earlier records under EVIDENCE, and Git tracks \
                 held/report.json under {}\n",
                held.display()
            ),
            "{name}"
        );
        assert_eq!(read(&held.join("report.json")), "tracked\n", "{name}");
    }
}

/// `git ls-files` starts the program that `core.fsmonitor` names.
#[test]
fn the_lane_s_listing_starts_no_program_that_core_fsmonitor_names() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let started = lane.path("started");
    let monitor = lane.path("monitor");
    executable(
        &monitor,
        &format!("#!/bin/sh\n: > {}\nexit 1\n", shell_word(&started)),
    );
    let held = root.join("held");
    directory(&held.join("shards/one"), 0o700);
    written(&held.join("report.json"), "tracked\n");
    git(&lane, &root, &["add", "held/report.json"]);
    git(&lane, &root, &["config", "core.fsmonitor", utf8(&monitor)]);
    for words in [&["quint", "join"][..], &["quint", "1"]] {
        let mut command = quint(&lane, &root, words);
        command.env("EVIDENCE", &held);
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{words:?}: {}", shown(&step));
        assert!(
            step.stderr.contains("Git tracks held/report.json under"),
            "{words:?}: {}",
            shown(&step)
        );
        assert!(absent(&started), "{words:?}: the monitor started");
    }
}

/// Git recognizes a `HEAD` symlink into `refs/heads/` as a symbolic ref, including one whose target
/// branch does not exist.
#[test]
fn a_run_ends_at_a_git_directory_whose_head_is_a_dangling_link() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let bare = lane.path("bare");
    let clone = ["clone", "--quiet", "--bare", "--template=", "."];
    git(&lane, &root, &[&clone[..], &[utf8(&bare)]].concat());
    fs::remove_file(bare.join("HEAD")).expect("HEAD is removed");
    symlink("refs/heads/unborn", bare.join("HEAD")).expect("HEAD is linked");
    let held = bare.join("refs/heads");
    earlier(&held);
    let before = entries(&held);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("EVIDENCE", &held);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "");
    let inside = fs::canonicalize(&bare).expect("the Git directory resolves");
    assert_eq!(
        step.stderr,
        format!(
            "::error::a Quint run removes the earlier records under EVIDENCE, and {} stands in the \
             Git directory {}\n",
            held.display(),
            inside.display()
        )
    );
    assert_eq!(entries(&held), before);
    kept(&held, "a dangling HEAD");
}

#[test]
fn a_run_ends_at_a_directory_shaped_as_a_git_directory_whose_objects_is_a_dangling_link() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let shaped = root.join("shaped");
    written(&shaped.join("HEAD"), "ref: refs/heads/main\n");
    symlink("missing", shaped.join("objects")).expect("objects is linked");
    let held = shaped.join("refs/heads");
    earlier(&held);
    let before = entries(&held);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("EVIDENCE", &held);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "");
    let inside = fs::canonicalize(&shaped).expect("the directory resolves");
    assert_eq!(
        step.stderr,
        format!(
            "::error::a Quint run removes the earlier records under EVIDENCE, and {} stands in the \
             Git directory {}\n",
            held.display(),
            inside.display()
        )
    );
    assert_eq!(entries(&held), before);
    kept(&held, "a dangling objects");
}

#[test]
fn a_run_ends_at_a_bare_repository_that_holds_a_git_entry() {
    let lane = Lane::new();
    let root = rooted(&lane, false);
    let bare = lane.path("bare");
    let clone = ["clone", "--quiet", "--bare", "--template=", "."];
    git(&lane, &root, &[&clone[..], &[utf8(&bare)]].concat());
    let nested = lane.path("nested");
    directory(&nested, 0o700);
    git(&lane, &nested, &["init", "--quiet", "--template="]);
    fs::rename(nested.join(".git"), bare.join(".git")).expect("the entry is moved");
    let held = bare.join("refs/heads");
    earlier(&held);
    let before = entries(&held);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command.env("EVIDENCE", &held);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "");
    let inside = fs::canonicalize(&bare).expect("the Git directory resolves");
    assert_eq!(
        step.stderr,
        format!(
            "::error::a Quint run removes the earlier records under EVIDENCE, and {} stands in the \
             Git directory {}\n",
            held.display(),
            inside.display()
        )
    );
    assert_eq!(entries(&held), before);
    kept(&held, "a bare repository that holds a .git entry");
}

#[test]
fn each_git_read_of_the_lane_starts_with_lazy_fetch_off() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let record = lane.path("lazy");
    let script = "#!/bin/bash\nprintf '%s %s %s\\n' \"${GIT_NO_LAZY_FETCH-unset}\" \
                  \"${GIT_ALLOW_PROTOCOL+set}:${GIT_ALLOW_PROTOCOL-}\" \"$*\" >> \"$STUB_LAZY\"\n\
                  exec \"$STUB_GIT\" \"$@\"\n";
    executable(&lane.bin().join("git"), script);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command
        .env("EVIDENCE", root.join("held"))
        .env("STUB_GIT", which("git"))
        .env("STUB_LAZY", &record);
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    let lines = read(&record);
    let top = fs::canonicalize(&root).expect("the made repository resolves");
    let made = format!(" -C {} ", top.display());
    let seen = |read: &str| lines.lines().any(|line| line.contains(read));
    for words in [
        "rev-parse --path-format=absolute --git-dir",
        "rev-parse --path-format=absolute --git-common-dir",
        "rev-parse --path-format=absolute --git-path index",
        "--work-tree=. ls-files --full-name",
        "ls-files --full-name",
    ] {
        let read = format!("{made}{words}");
        assert!(seen(&read), "{read}: {lines}");
    }
    let exact = "1 set: show-ref --verify --hash HEAD";
    assert!(lines.lines().any(|line| line == exact), "{exact}: {lines}");
    assert!(seen(" cat-file -t "), "cat-file -t: {lines}");
    let unswitched: Vec<_> = lines
        .lines()
        .filter(|line| !line.starts_with("1 set: "))
        .collect();
    assert!(unswitched.is_empty(), "{unswitched:?}: {lines}");
}

#[test]
fn a_run_ends_at_a_git_read_of_the_chain_that_fails_or_names_no_directory() {
    let directory_line = |word: &str, root: &Path, held: &Path| {
        format!(
            "::error::git rev-parse {word} could not name a directory at {} for {}, whose earlier \
             records a Quint run removes\n",
            root.display(),
            held.display()
        )
    };
    let rows = [
        ("rev-parse", "exit 0", "--git-dir"),
        ("rev-parse", "echo relative; exit 0", "--git-dir"),
        (
            "rev-parse",
            "echo 'fatal: the stand-in names none' >&2; exit 128",
            "--git-dir",
        ),
        ("--git-common-dir", "exit 0", "--git-common-dir"),
        ("ls-files", "exit 128", ""),
        (
            "ls-files",
            "echo 'error: exceeded maximum allowed tree depth' >&2; exit 0",
            "",
        ),
    ];
    for (word, body, named) in rows {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        directory(&root.join("x"), 0o700);
        directory(&root.join("relative"), 0o700);
        let held = root.join("held");
        earlier(&held);
        let script = format!(
            "#!/bin/bash\ncase \" $* \" in *\" {word} \"*) {body} ;; esac\nexec \"$STUB_GIT\" \"$@\"\n"
        );
        executable(&lane.bin().join("git"), &script);
        let mut command = quint(&lane, &root, &["quint", "1"]);
        command.env("EVIDENCE", &held).env("STUB_GIT", which("git"));
        let step = lane.run(command);
        let row = format!("{word}: {body}");
        assert_eq!(step.code, Some(1), "{row}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{row}");
        let line = match named {
            "" => format!(
                "::error::git ls-files could not list {}, whose earlier records a Quint run removes\n",
                held.display()
            ),
            named => directory_line(named, &root, &held),
        };
        assert!(step.stderr.ends_with(&line), "{row}: {}", shown(&step));
        kept(&held, &row);
    }
}

#[test]
fn a_run_and_a_join_end_at_a_repository_whose_index_is_missing_beside_a_commit() {
    for words in [&["quint", "1"][..], &["quint", "join"]] {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let held = root.join("held");
        directory(&held.join("shards/one"), 0o700);
        written(&held.join("report.json"), "tracked\n");
        git(&lane, &root, &["add", "held/report.json"]);
        let commit = ["commit", "--quiet", "-m", "held"];
        git(&lane, &root, &[&IDENTITY[..], &commit[..]].concat());
        written(&held.join("report.json"), "edited\n");
        fs::remove_file(root.join(".git/index")).expect("the index is removed");
        let kind = if words.ends_with(&["join"]) {
            "join"
        } else {
            "run"
        };
        let mut command = quint(&lane, &root, words);
        command.env("EVIDENCE", &held);
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{words:?}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{words:?}");
        assert_eq!(
            step.stderr,
            format!(
                "::error::a Quint {kind} removes the earlier records under EVIDENCE, and the \
                 repository at {} holds a commit and no index, so Git lists no tracked entry under \
                 {}\n",
                fs::canonicalize(&root).expect("the top resolves").display(),
                held.display()
            ),
            "{words:?}"
        );
        assert_eq!(read(&held.join("report.json")), "edited\n", "{words:?}");
    }
}

#[test]
fn a_run_and_a_join_end_at_a_missing_index_beside_a_branch_git_cannot_read() {
    let rows = [
        (&["quint", "1"][..], "emptied", "run"),
        (&["quint", "join"], "emptied", "join"),
        (&["quint", "1"], "failed", "run"),
    ];
    for (words, arm, kind) in rows {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        git(&lane, &root, &["checkout", "--quiet", "-b", "held"]);
        let held = root.join("held");
        directory(&held.join("shards/one"), 0o700);
        written(&held.join("report.json"), "tracked\n");
        git(&lane, &root, &["add", "held/report.json"]);
        let commit = ["commit", "--quiet", "-m", "held"];
        git(&lane, &root, &[&IDENTITY[..], &commit[..]].concat());
        written(&held.join("report.json"), "edited\n");
        fs::remove_file(root.join(".git/index")).expect("the index is removed");
        let mut command = quint(&lane, &root, words);
        command.env("EVIDENCE", &held);
        let top = fs::canonicalize(&root).expect("the top resolves");
        let read_of = if arm == "emptied" {
            fs::write(root.join(".git/refs/heads/held"), "").expect("the branch is emptied");
            "git symbolic-ref could not name the branch of HEAD"
        } else {
            let script = "#!/bin/bash\ncase \" $* \" in *\" --exists \"*) exit 1 ;; esac\n\
                          exec \"$STUB_GIT\" \"$@\"\n";
            executable(&lane.bin().join("git"), script);
            command.env("STUB_GIT", which("git"));
            "git show-ref could not read refs/heads/held"
        };
        let step = lane.run(command);
        let row = format!("{words:?}: {arm}");
        assert_eq!(step.code, Some(1), "{row}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{row}");
        let line = format!(
            "::error::{read_of} at {} for {}, whose earlier records a Quint {kind} removes\n",
            top.display(),
            held.display()
        );
        assert!(step.stderr.ends_with(&line), "{row}: {}", shown(&step));
        assert_eq!(read(&held.join("report.json")), "edited\n", "{row}");
    }
}

#[test]
fn a_lane_whose_checkout_is_a_work_tree_inside_its_bare_repository_ends_at_each_evidence_directory()
{
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let bare = lane.path("bare");
    let clone = ["clone", "--quiet", "--bare", "--template=", "."];
    git(&lane, &root, &[&clone[..], &[utf8(&bare)]].concat());
    let inside = bare.join("inside");
    git(&lane, &bare, &["worktree", "add", "--quiet", utf8(&inside)]);
    directory(&inside.join("verification/quint"), 0o700);
    fs::write(inside.join("verification/quint/expected.json"), DECLARATION)
        .expect("the declaration");
    let within = fs::canonicalize(&bare).expect("the Git directory resolves");
    let evidence = inside.join("evidence");
    let mut command = quint(&lane, &inside, &["quint", "1"]);
    command.env("EVIDENCE", &evidence);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "");
    assert_eq!(
        step.stderr,
        format!(
            "::error::a Quint run removes the earlier records under EVIDENCE, and {} stands in the \
             common directory {}\n",
            evidence.display(),
            within.display()
        )
    );
    assert!(absent(&evidence));
    let build = bare.join("refs/heads/build");
    let add = ["worktree", "add", "--quiet", "--detach"];
    git(&lane, &bare, &[&add[..], &[utf8(&build)]].concat());
    let out = build.join("out");
    earlier(&out);
    let mut command = quint(&lane, &build, &["quint", "1"]);
    command.env("EVIDENCE", &out);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), "");
    assert_eq!(
        step.stderr,
        format!(
            "::error::a Quint run removes the earlier records under EVIDENCE, and {} stands in the \
             common directory {}\n",
            out.display(),
            within.display()
        )
    );
    kept(&out, "a work tree under the bare repository's refs/heads");
    let held = bare.join("refs/heads");
    earlier(&held);
    let before = entries(&held);
    for start in [&inside, &bare] {
        let mut command = quint(&lane, start, &["quint", "1"]);
        command.env("EVIDENCE", &held);
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{}", shown(&step));
        assert_eq!(calls(&lane), "", "{}", start.display());
        assert_eq!(
            step.stderr,
            format!(
                "::error::a Quint run removes the earlier records under EVIDENCE, and {} stands \
                 in the Git directory {}\n",
                held.display(),
                within.display()
            ),
            "{}",
            start.display()
        );
        assert_eq!(entries(&held), before, "{}", start.display());
        kept(&held, "a lane started in or under the bare repository");
    }
}

/// The join uses the checkout's index to decide whether cleanup would remove a tracked file.
#[test]
fn the_lane_reads_its_checkout_under_five_exported_variables_that_name_another_repository() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let other = lane.path("other");
    directory(&other, 0o700);
    git(&lane, &other, &["init", "--quiet", "--template="]);
    written(&other.join("held/report.json"), "the other repository's\n");
    git(&lane, &other, &["add", "held/report.json"]);
    let commit = ["commit", "--quiet", "-m", "other"];
    git(&lane, &other, &[&IDENTITY[..], &commit[..]].concat());
    assert_ne!(head(&lane, &other), head(&lane, &root));
    let state = |file: &str| fs::read(other.join(".git").join(file)).ok();
    let refs = || entries(&other.join(".git/refs/heads"));
    let before = (state("index"), state("HEAD"), state("config"), refs());
    let exported = |mut command: Command| {
        command
            .env("GIT_DIR", other.join(".git"))
            .env("GIT_WORK_TREE", &other)
            .env("GIT_INDEX_FILE", other.join(".git/index"))
            .env("GIT_COMMON_DIR", other.join(".git"))
            .env("GIT_OBJECT_DIRECTORY", other.join(".git/objects"));
        command
    };
    let step = lane.run(exported(quint(&lane, &root, &["quint", "1"])));
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    let held = root.join("held");
    directory(&held.join("shards/one"), 0o700);
    let mut join = exported(quint(&lane, &root, &["quint", "join"]));
    join.env("EVIDENCE", &held);
    let step = lane.run(join);
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), format!("{REACHED}judge\n"));
    written(&held.join("report.json"), "the checkout's\n");
    git(&lane, &root, &["add", "held/report.json"]);
    let mut join = exported(quint(&lane, &root, &["quint", "join"]));
    join.env("EVIDENCE", &held);
    let step = lane.run(join);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(
        step.stderr,
        format!(
            "::error::a Quint join removes the earlier records under EVIDENCE, and Git tracks \
             held/report.json under {}\n",
            held.display()
        )
    );
    assert_eq!(read(&held.join("report.json")), "the checkout's\n");
    assert_eq!(
        (state("index"), state("HEAD"), state("config"), refs()),
        before
    );
}

#[test]
fn the_cases_leave_the_repository_of_an_exported_git_dir_as_it_stands() {
    if std::env::var_os(EXPORTED).is_some() {
        return;
    }
    let lane = Lane::new();
    let other = lane.path("other");
    directory(&other, 0o700);
    fs::write(lane.path("gitconfig"), "").expect("the scratch configuration");
    git(&lane, &other, &["init", "--quiet", "--template="]);
    written(&other.join("staged.txt"), "staged\n");
    git(&lane, &other, &["add", "staged.txt"]);
    let state = |file: &str| fs::read(other.join(".git").join(file)).ok();
    let before = (state("index"), state("HEAD"), state("config"));
    let own = crate::case_id(module_path!(), "");
    let mut inner = lane.command(std::env::current_exe().expect("the test executable is known"));
    // The inner cases resolve the tools' binary with the `rustc` of the test process's own `PATH`,
    // which the lane's `PATH` hides behind its stand-in.
    inner
        .args([own.as_str(), "--test-threads=4"])
        .env(
            "PATH",
            std::env::var_os("PATH").expect("the test process has a PATH"),
        )
        .env("GIT_DIR", other.join(".git"))
        .env("GIT_WORK_TREE", &other)
        .env("GIT_INDEX_FILE", other.join(".git/index"))
        .env(EXPORTED, "1");
    let ran = lane.run_within(inner, Duration::from_secs(300));
    assert_eq!(ran.code, Some(0), "{}", shown(&ran));
    let first = "a_failed_tools_step_leaves_no_result_of_an_earlier_run ... ok";
    assert!(
        ran.stdout.contains(first) && ran.stdout.contains("test result: ok."),
        "{}",
        ran.stdout
    );
    assert_eq!((state("index"), state("HEAD"), state("config")), before);
    assert!(
        absent(&other.join(".git/refs/heads/master"))
            && absent(&other.join(".git/refs/heads/main"))
    );
}

const CHECK: &str = "bash scripts/tool.sh cargo-config check --directory . --assigned \
                     CARGO_PROFILE_DEV_OPT_LEVEL --assigned CARGO_PROFILE_DEV_DEBUG --assigned \
                     CARGO_TARGET_DIR refused: cargo-config: ";

#[test]
fn the_lane_ends_at_each_variable_that_shapes_a_build_and_names_it_ahead_of_the_identity() {
    let rows = [
        ("RUSTFLAGS", "--cfg marigold"),
        ("CARGO_ENCODED_RUSTFLAGS", "--cfg\x1fmarigold"),
        ("RUSTC", "/opt/marigold/rustc"),
        ("RUSTC_WRAPPER", ""),
        ("RUSTC_WORKSPACE_WRAPPER", "marigold"),
        ("RUSTC_BOOTSTRAP", "1"),
        ("CARGO_BUILD_TARGET", "marigold-unknown-linux-gnu"),
        ("CARGO_BUILD_RUSTFLAGS", "--cfg marigold"),
        ("CARGO_BUILD_RUSTC_WRAPPER", "marigold"),
        ("CARGO_PROFILE_DEV_LTO", "marigold"),
        ("CARGO_PROFILE_RELEASE_OPT_LEVEL", "0"),
        ("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER", "marigold"),
        ("CARGO_UNSTABLE_BUILD_STD", "marigold"),
        ("CARGO_RESOLVER_LOCKFILE_PATH", "/marigold/Cargo.lock"),
        ("RUSTDOCFLAGS", "--cfg marigold"),
    ];
    for (name, value) in rows {
        let lane = Lane::new();
        let root = rooted(&lane, false);
        let mut command = quint(&lane, &root, &["quint", "1"]);
        command.env(name, value);
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{name}: {}", shown(&step));
        assert_eq!(calls(&lane), "", "{name}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            format!(
                "{CHECK}the environment sets {name}, which Cargo or rustc reads as a compiler, \
                 flag, target, profile or source override\n"
            ),
            "{name}"
        );
        assert!(!shown(&step).contains(WORD), "{name}: {}", shown(&step));
    }
}

#[test]
fn the_lane_assigns_its_own_profile_and_target_directory_over_the_environment_s() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command
        .env("CARGO_PROFILE_DEV_OPT_LEVEL", "3")
        .env("CARGO_PROFILE_DEV_DEBUG", "2")
        .env("CARGO_TARGET_DIR", lane.path("elsewhere"))
        .env("CARGO_BUILD_JOBS", "4")
        .env("CARGO_TERM_COLOR", "never")
        .env("RUST_TEST_THREADS", "4")
        .env("STUB_RECEIVED", lane.path("received"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    assert!(absent(&lane.path("elsewhere")));
    let received = lane.read("received");
    let received: Vec<&str> = received.lines().collect();
    assert_eq!(received[..2], ["1", "line-tables-only"]);
    let cache = lane.path("home/.cache/kestrike-target");
    assert!(
        received.len() == 3 && Path::new(received[2]).starts_with(&cache),
        "{received:?}"
    );
}

#[test]
fn the_lane_ends_at_an_entry_of_cargo_s_merged_configuration_that_shapes_a_build() {
    let unshaping = format!(
        r#"{{"registry":{{"token":"{WORD}"}},"http":{{"proxy":"{}"}}}}"#,
        url("http", "a", "proxy.example")
    );
    let rows = [
        (
            r#"{"build":{"rustflags":["--cfg","marigold"]}}"#,
            "build.rustflags",
        ),
        (r#"{"env":{"OTHER":"marigold"}}"#, "env.OTHER"),
        (r#"{"paths":["/marigold"]}"#, "paths"),
        (
            r#"{"resolver":{"lockfile-path":"/marigold/Cargo.lock"}}"#,
            "resolver",
        ),
        (
            r#"{"profile":{"dev":{"opt-level":3}},"source":{"crates-io":{"replace-with":"marigold"}}}"#,
            "profile, source",
        ),
        (unshaping.as_str(), ""),
    ];
    for (config, entries) in rows {
        let lane = Lane::new();
        let root = rooted(&lane, entries.is_empty());
        let mut command = quint(&lane, &root, &["quint", "1"]);
        command
            .env("STUB_CARGO_CONFIG", config)
            .env("STUB_CARGO_NOTE", note());
        let step = lane.run(command);
        if entries.is_empty() {
            assert_eq!(step.code, Some(0), "{config}: {}", shown(&step));
            assert_eq!(calls(&lane), REACHED, "{config}");
        } else {
            assert_eq!(step.code, Some(1), "{config}: {}", shown(&step));
            assert_eq!(calls(&lane), "", "{config}");
            assert_eq!(
                lane.read("evidence/failure.txt"),
                format!("{CHECK}the cargo configuration sets {entries}\n"),
                "{config}"
            );
        }
        assert!(!shown(&step).contains(WORD), "{config}: {}", shown(&step));
        for name in fs::read_dir(lane.path("evidence")).expect("the evidence lists") {
            let path = name.expect("an entry reads").path();
            if path.is_file() {
                assert!(!read(&path).contains(WORD), "{}", path.display());
            }
        }
    }
}

#[test]
fn an_entry_that_shapes_a_build_and_appears_while_the_runner_runs_ends_the_lane() {
    let lane = Lane::new();
    let root = rooted(&lane, true);
    let mut command = quint(&lane, &root, &["quint", "1"]);
    command
        .env("STUB_CARGO_CONFIG_FILE", lane.path("merged"))
        .env("STUB_CONFIGURED", lane.path("merged"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    assert_eq!(calls(&lane), REACHED);
    assert_eq!(
        lane.read("evidence/failure.txt"),
        format!("{CHECK}the cargo configuration sets paths\n")
    );
    assert!(absent(&lane.path("evidence/quint.exit")));
}

/// The runner's cases and the replay read the models under `quint` while the runner runs. The
/// runner here rewrites a tracked model in one lane and adds a model in the other: each lane ends
/// ahead of the exit record and names the entry.
#[test]
fn a_model_that_changes_while_the_runner_runs_ends_the_lane_ahead_of_its_exit_record() {
    for (model, entry) in [
        ("quint/session.qnt", " M quint/session.qnt"),
        ("quint/added.qnt", "?? quint/added.qnt"),
    ] {
        let lane = Lane::new();
        let root = rooted(&lane, true);
        written(&root.join("quint/session.qnt"), "module session {}\n");
        git(&lane, &root, &["add", "quint/session.qnt"]);
        committed(&lane, &root);
        let mut command = quint(&lane, &root, &["quint", "1"]);
        command.env("STUB_SOURCE", root.join(model));
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{model}: {}", shown(&step));
        assert_eq!(calls(&lane), REACHED, "{model}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            unsourced(
                &head(&lane, &root),
                &format!("the sources the Quint lane builds differ from the commit: {entry}")
            ),
            "{model}"
        );
        assert!(absent(&lane.path("evidence/quint.exit")), "{model}");
    }
}
