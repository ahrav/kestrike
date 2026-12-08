//! The Quint lane builds `kestrike-tools` in a fresh directory so replay results reflect the
//! checkout's sources.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::json::{self, Value};

use crate::pre_push_checks::push::top;
use crate::restart::executable;

use super::lock::LOCK_REASON;
use super::{Lane, led_by, made};

const PYTHON: &str = r#"#!/bin/bash
case "$1 $2" in
  "scripts/judge-quint.py artifact") echo quint-shard-1-42-1; exit 0 ;;
  "scripts/judge-quint.py shard") echo one-case; exit 0 ;;
  "scripts/judge-quint.py identity" | "scripts/judge-quint.py judge") exit 0 ;;
  "quint/check.py --quint")
    printf '%s\n' "${KESTRIKE_REPLAY_TOOLS-unset}" > "$STUB_RUNNER"
    [ ! -x "${KESTRIKE_REPLAY_TOOLS-}" ] || echo executable >> "$STUB_RUNNER"
    [ -z "${STUB_LOCK-}" ] || printf '# resolved\n' >> "$STUB_LOCK"
    exit 0 ;;
esac
PATH=${PATH#*:} exec python3 "$@"
"#;

const BASH: &str = r#"#!/bin/bash
[ "$1" = scripts/tool.sh ] || exec /bin/bash "$@"
printf '%s\n' "$@" > "$STUB_LAUNCHER"
[ "$2" = --fresh-build ] || exit 0
[ -n "$(ls -A "$3")" ] || echo empty >> "$STUB_LAUNCHER"
mkdir -p "$3/stub-host/debug"
printf '#!/bin/bash\n' > "$3/stub-host/debug/kestrike-tools"
chmod +x "$3/stub-host/debug/kestrike-tools"
"#;

fn prefix(home: &Path) -> PathBuf {
    let path = top().join("verification/quint/expected.json");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let Ok(Value::Object(expected)) = json::parse_unique(&text) else {
        panic!("{} holds an object", path.display());
    };
    let digits = |tool: &str, key: &str| {
        let Some(Value::Object(declared)) = expected.get(tool) else {
            panic!("{tool} is declared");
        };
        let Some(Value::String(digest)) = declared.get(key) else {
            panic!("{tool} declares {key}");
        };
        digest.to_str().expect("a digest is text")[..12].to_owned()
    };
    let mut name: Vec<String> = ["java", "node", "apalache", "quint"]
        .iter()
        .map(|tool| digits(tool, "sha256"))
        .collect();
    name.push(digits("quint", "install"));
    home.join(".cache/kestrike-quint").join(name.join("-"))
}

/// The fixture keeps `Cargo.lock` local so the runner can modify it without changing the checkout.
fn quint_lane(lane: &Lane, words: &[&str]) -> (Command, PathBuf) {
    let stub = lane.path("quint-bin");
    made(&stub);
    executable(&stub.join("python3"), PYTHON);
    executable(&stub.join("bash"), BASH);
    let quint = prefix(&lane.path("home")).join("npm/node_modules/.bin");
    fs::create_dir_all(&quint).expect("the prefix is made");
    executable(&quint.join("quint"), "#!/bin/bash\nexit 0\n");
    let root = lane.path("root");
    made(&root);
    for name in ["scripts", "verification", "quint"] {
        std::os::unix::fs::symlink(top().join(name), root.join(name)).expect("the link is made");
    }
    fs::write(root.join("Cargo.lock"), "# tracked\n").expect("the lock is written");
    let mut command = lane.lane(&root, &top().join("scripts/rust-lane.sh"), words);
    command
        .env("PATH", led_by(&stub))
        .env("HOME", lane.path("home"))
        .env("STUB_RUNNER", lane.path("runner"))
        .env("STUB_LAUNCHER", lane.path("launcher"));
    (command, root)
}

#[test]
fn the_quint_lane_gives_its_runner_a_tools_binary_built_in_a_new_directory_and_removes_it() {
    let lane = Lane::new();
    let (command, root) = quint_lane(&lane, &["quint"]);
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);

    let launcher = lane.read("launcher");
    let words: Vec<&str> = launcher.lines().collect();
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
    let directory = Path::new(directory);
    let built = fs::canonicalize(&root).expect("the starting directory resolves");
    assert_eq!(directory.parent(), Some(built.join("target").as_path()));
    let binary = directory.join("stub-host/debug/kestrike-tools");
    assert_eq!(
        lane.read("runner"),
        format!("{}\nexecutable\n", binary.display())
    );
    assert!(!directory.exists(), "the lane removes its build");

    let reader = top().join("crates/kestrike/src/bind/fixture.rs");
    let source =
        fs::read_to_string(&reader).unwrap_or_else(|e| panic!("{}: {e}", reader.display()));
    assert!(
        source.contains(r#"std::env::var_os("KESTRIKE_REPLAY_TOOLS")"#),
        "the replay tests read the variable the lane sets"
    );
}

/// Its control is the case above, whose runner leaves the lock and whose lane exits 0.
#[test]
fn a_quint_shard_whose_lock_changed_ends_ahead_of_its_exit_record() {
    let lane = Lane::new();
    let (mut command, root) = quint_lane(&lane, &["quint", "1"]);
    command.env("STUB_LOCK", root.join("Cargo.lock"));
    let step = lane.run(command);
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads");
    assert!(
        lock.contains("# resolved\n"),
        "the stand-in runner wrote the lock"
    );
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(
        lane.read("evidence/failure.txt"),
        format!("{LOCK_REASON}\n")
    );
    assert!(
        lane.path("evidence/quint.argv").exists(),
        "the shard reached its runner"
    );
    assert!(!lane.path("evidence/quint.exit").exists());
    let launcher = lane.read("launcher");
    let directory = launcher.lines().nth(2).expect("the launcher's directory");
    assert!(!Path::new(directory).exists(), "the lane removes its build");
}
