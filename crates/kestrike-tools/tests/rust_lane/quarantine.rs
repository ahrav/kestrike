//! Each case runs `bash scripts/rust-lane.sh quarantine` from the directory `work` of its [`Lane`],
//! which holds copies of the selector, the inventory and the obligation catalog, the test registry
//! the case writes, and a launcher `scripts/tool.sh`. The stand-ins [`CARGO`] and [`RUSTC`] play
//! Cargo and `rustc`, and [`EXECUTABLE`] plays each test executable. [`CARGO`] logs its build
//! arguments and [`EXECUTABLE`] its listings and attempts in the state directory that `FAKE_STATE`
//! names. The lane's inline program runs under the host's `python3` and loads the copied selector.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};
use sha2::{Digest, Sha256};

use super::{LIMIT, Lane, led_by, made};
use crate::pre_push_checks::push::{Run, top};
use crate::process_support::{Pinned, Stat, marker};
use crate::restart::executable;

const CHURN: &str = "storage::churn_tests::churn_replay";
const HISTORY: &str = "campaign_histories_satisfy_the_store_contract";
const STABLE: &str = "1.99.0";
const PREFIX: &str = "RUSTUP_TOOLCHAIN=1.99.0 CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only";
const TOOL: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The longest wait for the attempt stand-in's announcement, on the monotonic clock.
const ANNOUNCED: Duration = Duration::from_secs(60);

const CARGO: &str = r#"#!/bin/sh
state=$FAKE_STATE
case "$1" in
  -V) echo 'cargo 1.99.0 (5f94df478 2026-08-27)'; exit 0 ;;
  metadata)
    printf '{"packages": [{"name": "loom", "version": "0.7.2", "manifest_path": "/registry/loom-0.7.2/Cargo.toml", "source": "registry+https://github.com/rust-lang/crates.io-index"}, {"name": "kestrike", "version": "0.1.0", "manifest_path": "%s/pkg/Cargo.toml"}]}\n' "$state"
    exit 0 ;;
esac
/usr/bin/env | /usr/bin/grep -E '^(RUSTUP_TOOLCHAIN|CARGO_PROFILE_DEV_OPT_LEVEL|CARGO_PROFILE_DEV_DEBUG|RUST_BACKTRACE)=' | /usr/bin/sort > "$state/build-env"
echo "$*" >> "$state/builds.txt"
for target in kestrike:lib store_history:test; do
  printf '{"reason": "compiler-artifact", "target": {"name": "%s", "kind": ["%s"]}, "profile": {"test": true}, "executable": "%s/%s"}\n' "${target%:*}" "${target#*:}" "$state" "${target%:*}"
done
echo '{"reason": "build-finished", "success": true}'
"#;

const RUSTC: &str = "#!/bin/sh\necho 'rustc 1.99.0 (00000000 2026-01-01)'\n";

/// A listing reports its final argument as the one listed test. An attempt runs the outcome that
/// `outcome` in the state directory names; `announce` writes the stand-in's id to `attempt.standin`
/// and execs `/usr/bin/sleep 600`, and `hang` execs it at once.
const EXECUTABLE: &str = r#"#!/bin/sh
state=$FAKE_STATE
case " $* " in
  *" --list "*)
    echo "cwd=$PWD" >> "$state/lists.txt"
    for test; do :; done
    printf '%s: test\n\n1 tests, 0 benchmarks\n' "$test"
    exit 0 ;;
esac
echo "${0##*/} $* cwd=$PWD" >> "$state/runs.txt"
test=$2
echo 'running 1 test'
echo 'attempt stderr' >&2
passed() {
  printf 'test %s ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1418 filtered out; finished in 0.00s\n' "$test"
}
case $(/usr/bin/cat "$state/outcome") in
  pass) passed ;;
  fail)
    printf 'test %s ... FAILED\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 1418 filtered out; finished in 0.00s\n' "$test"
    exit 101 ;;
  block-artifact)
    record=$(/usr/bin/readlink /proc/$$/fd/1)
    record=${record%/*}/artifact.json
    /usr/bin/rm "$record" && /usr/bin/mkdir "$record" || exit 9
    passed ;;
  announce)
    echo "$$" > "$state/attempt.standin.new"
    /usr/bin/mv "$state/attempt.standin.new" "$state/attempt.standin"
    exec /usr/bin/sleep 600 ;;
  hang) exec /usr/bin/sleep 600 ;;
esac
"#;

/// The launcher `scripts/tool.sh`, with `TOOL` for the tools executable's path. A query start
/// sources `query` in the state directory if that file exists, and a start without
/// `--registry-key` sources `run` there if that file exists, so the case sets how a start ends; a
/// fragment can start the tool through `tool`. Each start that reaches the last lines records an id
/// in `reproducer.pid`: the content of `recorded` where the case wrote one, else the launcher's own
/// id, which the tool keeps across the `exec`.
const LAUNCHER: &str = r#"#!/bin/sh
state=$FAKE_STATE
tool() { 'TOOL' "${0%/*}/.." "$@"; }
if [ "$2" = --registry-key ] && [ -f "$state/query" ]; then
  . "$state/query"
elif [ "$2" != --registry-key ] && [ -f "$state/run" ]; then
  . "$state/run"
fi
if [ -f "$state/recorded" ]; then
  /usr/bin/cp "$state/recorded" "$state/reproducer.pid"
else
  echo "$$" > "$state/reproducer.pid"
fi
exec 'TOOL' "${0%/*}/.." "$@"
"#;

/// A case's [`Lane`] with the directories `state`, `work` and `quarantine-bin` in it.
struct Quarantine {
    lane: Lane,
    state: PathBuf,
    work: PathBuf,
}

impl Quarantine {
    fn new() -> Self {
        let lane = Lane::new();
        let (state, work, bin) = (
            lane.path("state"),
            lane.path("work"),
            lane.path("quarantine-bin"),
        );
        for directory in [
            &state,
            &state.join("pkg"),
            &work,
            &work.join("scripts"),
            &work.join("verification"),
            &bin,
        ] {
            made(directory);
        }
        for name in [
            "scripts/select-tests.py",
            "scripts/test-inventory.json",
            "verification/obligations.json",
        ] {
            let text = fs::read(top().join(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
            written_new(&work.join(name), &text);
        }
        assert!(!TOOL.contains('\''), "{TOOL} stands in single quotes");
        executable(
            &work.join("scripts/tool.sh"),
            &LAUNCHER.replace("TOOL", TOOL),
        );
        executable(&bin.join("cargo"), CARGO);
        executable(&bin.join("rustc"), RUSTC);
        for name in ["kestrike", "store_history"] {
            executable(&state.join(name), EXECUTABLE);
        }
        Self { lane, state, work }
    }

    fn outcome(&self, outcome: &str) {
        fs::write(self.state.join("outcome"), outcome).expect("the outcome is written");
    }

    fn file(&self, name: &str) -> Option<String> {
        match fs::read_to_string(self.state.join(name)) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => panic!("{name}: {error}"),
        }
    }

    fn command(&self, program: &str) -> Command {
        let mut command = self.lane.command(program);
        command
            .env("PATH", led_by(&self.lane.path("quarantine-bin")))
            .env("FAKE_STATE", &self.state)
            .current_dir(&self.work);
        command
    }

    /// `registry` writes the committed registry with each row of a test `recipes` names in the class
    /// `flaky-quarantine` with that recipe, every cfg of the test alike, and each other row of that
    /// class as `diagnostic-replay`.
    fn registry(&self, recipes: &[(&str, &str)]) {
        let text = fs::read_to_string(top().join("scripts/test-registry.json"))
            .expect("the registry reads");
        let Ok(Value::Object(mut registry)) = json::parse(&text) else {
            panic!("the committed registry is an object");
        };
        let Some(Value::Array(rows)) = registry.get_mut("rows") else {
            panic!("the committed registry holds rows");
        };
        for row in rows.iter_mut() {
            let Value::Object(row) = row else {
                panic!("a row is an object");
            };
            let id = match row.get("id") {
                Some(Value::String(id)) => id.to_string(),
                other => panic!("a row's id is text, not {other:?}"),
            };
            if let Some((_, recipe)) = recipes.iter().find(|(test, _)| *test == id) {
                row.insert("class", Value::String("flaky-quarantine".into()));
                row.insert("cause", Value::String("flaky: fixture".into()));
                row.insert("recipe", Value::String((*recipe).into()));
            } else if matches!(row.get("class"), Some(Value::String(class)) if *class == "flaky-quarantine")
            {
                row.insert("class", Value::String("diagnostic-replay".into()));
            }
        }
        fs::write(
            self.work.join("scripts/test-registry.json"),
            json::dump(&Value::Object(registry)),
        )
        .expect("the registry is written");
    }

    fn lane(&self, recipes: &[(&str, &str)], env: &[(&str, &str)]) -> Laned {
        self.registry(recipes);
        let mut command = self.lane_command();
        command.envs(env.iter().copied());
        self.laned(self.lane.run(command))
    }

    /// `lane_command` clears the inherited [`GITHUB`] variables, so a lane whose further variables
    /// leave them unset keys its run directory and its summary's link as a local run.
    fn lane_command(&self) -> Command {
        let mut command = self.command("bash");
        command
            .arg(top().join("scripts/rust-lane.sh"))
            .arg("quarantine");
        for name in GITHUB {
            command.env_remove(name);
        }
        command
    }

    fn laned(&self, run: Run) -> Laned {
        let summary = self.lane.path("summary.md");
        let summary = match fs::read_to_string(&summary) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("{}: {error}", summary.display()),
        };
        Laned {
            code: run.code,
            summary,
            output: run.stdout + &run.stderr,
        }
    }

    fn digest(&self, name: &str) -> String {
        let bytes = fs::read(self.state.join(name)).expect("the executable reads");
        Sha256::digest(&bytes)
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn records(&self) -> Vec<PathBuf> {
        let reproduce = self.lane.path("evidence/reproduce");
        let mut found: Vec<PathBuf> = fs::read_dir(&reproduce)
            .unwrap_or_else(|error| panic!("{}: {error}", reproduce.display()))
            .map(|entry| {
                entry
                    .expect("the directory lists")
                    .path()
                    .join("artifact.json")
            })
            .filter(|record| record.is_file())
            .collect();
        found.sort();
        found
    }
}

/// The variables of a GitHub run that the lane and the tool read.
const GITHUB: [&str; 5] = [
    "GITHUB_RUN_ID",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_SERVER_URL",
    "GITHUB_REPOSITORY",
    "GITHUB_JOB",
];

/// A lane's exit, the summary file as the lane left it, and both streams joined.
struct Laned {
    code: Option<i32>,
    summary: String,
    output: String,
}

impl Laned {
    fn shown(&self) -> String {
        format!("{}{}", self.summary, self.output)
    }

    /// `last` returns the whole summary where `### Quarantine` is absent.
    fn last(&self) -> &str {
        self.summary
            .rsplit("### Quarantine")
            .next()
            .unwrap_or_default()
    }
}

fn recipe(target: &str, test: &str) -> String {
    format!(
        "bash scripts/tool.sh reproduce-test --package kestrike --target {target} --test {test} --attempts 2"
    )
}

fn pinned_recipe() -> String {
    format!(
        "{PREFIX} bash scripts/tool.sh reproduce-test --package kestrike --target store_history --test {HISTORY} \
         --attempts 20"
    )
}

fn written_new(path: &Path, bytes: &[u8]) {
    File::create_new(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn record(path: &Path) -> json::Object {
    let text =
        fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    match json::parse(&text) {
        Ok(Value::Object(record)) => record,
        other => panic!("{}: no object: {other:?}", path.display()),
    }
}

fn member(record: &json::Object, key: &str) -> String {
    match record.get(key) {
        Some(Value::String(text)) => text.to_string(),
        Some(other) => json::text(other),
        None => panic!("the record holds no {key}"),
    }
}

fn environment(record: &json::Object) -> json::Object {
    match record.get("environment") {
        Some(Value::Object(environment)) => environment.clone(),
        other => panic!("the record's environment is an object, not {other:?}"),
    }
}

fn build_env(quarantine: &Quarantine) -> Vec<String> {
    let text = quarantine.file("build-env").expect("the build ran");
    text.lines().map(str::to_owned).collect()
}

const PINS: [(&str, &str); 3] = [
    ("RUSTUP_TOOLCHAIN", STABLE),
    ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
    ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
];

const AMBIENT: [(&str, &str); 3] = [
    ("RUSTUP_TOOLCHAIN", "ambient-toolchain"),
    ("CARGO_PROFILE_DEV_OPT_LEVEL", "3"),
    ("CARGO_PROFILE_DEV_DEBUG", "full"),
];

#[test]
fn a_pinned_recipe_runs_twenty_attempts_with_its_pinned_environment() {
    let quarantine = Quarantine::new();
    quarantine.outcome("pass");
    let recipe = pinned_recipe();
    let env = [&AMBIENT[..], &[("RUST_BACKTRACE", "1")]].concat();
    let laned = quarantine.lane(&[(HISTORY, &recipe)], &env);
    assert_eq!(laned.code, Some(0), "{}", laned.shown());
    let wanted = format!("- `{HISTORY}`: not reproduced in 20 attempts (exit 0)");
    assert!(laned.summary.contains(&wanted), "{}", laned.summary);
    let gap = format!("- policy gap: {HISTORY} lacks text for ticket, date, expiry, first_failure");
    assert!(laned.summary.contains(&gap), "{}", laned.summary);
    assert!(laned.summary.contains("not evidence of a fix"));
    let records = quarantine.records();
    assert_eq!(records.len(), 1, "{records:?}");
    let record = record(&records[0]);
    assert_eq!(member(&record, "attempts_requested"), "20");
    assert!(matches!(record.get("attempts"), Some(Value::Array(tried)) if tried.len() == 20));
    assert_eq!(member(&record, "watchdog_seconds"), "1500.0");
    let named = ["package", "target", "test_id"].map(|key| member(&record, key));
    assert_eq!(named, ["kestrike", "store_history", HISTORY]);
    let recorded = environment(&record);
    let built = build_env(&quarantine);
    for (name, value) in [&PINS[..], &[("RUST_BACKTRACE", "1")]].concat() {
        assert_eq!(member(&recorded, name), value, "{name}");
        assert!(
            built.contains(&format!("{name}={value}")),
            "{name}: {built:?}"
        );
    }
    assert_eq!(
        quarantine
            .file("builds.txt")
            .map(|text| text.lines().count()),
        Some(1)
    );
    let runs = quarantine.file("runs.txt").expect("the attempts ran");
    let root = quarantine.state.join("pkg");
    let attempt = format!(
        "store_history --exact {HISTORY} --test-threads=1 --ignored cwd={}",
        root.display()
    );
    assert_eq!(runs.lines().collect::<Vec<_>>(), vec![attempt.as_str(); 20]);
}

#[test]
fn a_pinned_recipe_keeps_its_pins_when_pasted_in_a_shell() {
    let quarantine = Quarantine::new();
    quarantine.outcome("pass");
    let artifacts = quarantine.work.join("manual");
    let mut command = quarantine.command("bash");
    command
        .args(["--noprofile", "--norc", "-c"])
        .arg(format!(
            "{} --artifacts '{}'",
            pinned_recipe(),
            artifacts.display()
        ))
        .envs(AMBIENT);
    let run = quarantine.lane.run(command);
    assert_eq!(run.code, Some(0), "{}{}", run.stdout, run.stderr);
    assert_eq!(run.stdout.trim(), "not reproduced in 20 attempts");
    let made: Vec<PathBuf> = fs::read_dir(&artifacts)
        .expect("the run's directory lists")
        .map(|entry| {
            entry
                .expect("the directory lists")
                .path()
                .join("artifact.json")
        })
        .collect();
    assert_eq!(made.len(), 1, "{made:?}");
    let recorded = environment(&record(&made[0]));
    let built = build_env(&quarantine);
    for (name, value) in PINS {
        assert_eq!(member(&recorded, name), value, "{name}");
        assert!(
            built.contains(&format!("{name}={value}")),
            "{name}: {built:?}"
        );
    }
}

#[test]
fn a_library_row_runs_by_its_lib_target() {
    let quarantine = Quarantine::new();
    quarantine.outcome("pass");
    let laned = quarantine.lane(&[(CHURN, &recipe("lib", CHURN))], &AMBIENT[1..]);
    assert_eq!(laned.code, Some(0), "{}", laned.shown());
    let built = build_env(&quarantine);
    for line in [
        "RUSTUP_TOOLCHAIN=1.99.0",
        "CARGO_PROFILE_DEV_OPT_LEVEL=3",
        "CARGO_PROFILE_DEV_DEBUG=full",
    ] {
        assert!(built.iter().any(|built| built == line), "{line}: {built:?}");
    }
    let digest = quarantine.digest("kestrike");
    for line in [
        format!("- `{CHURN}`: not reproduced in 2 attempts (exit 0)"),
        format!(
            "- `{CHURN}`: executable `kestrike` sha256 `{digest}`, 2 of 2 attempts, last `test result: ok. 1 \
             passed; 0 failed; 0 ignored;"
        ),
        format!("- `{CHURN}` (miri): reproduced through its ordinary row"),
        "### Quarantine: 1 flaky-quarantine row(s) by exact ID".to_owned(),
    ] {
        assert!(laned.summary.contains(&line), "{line}\n{}", laned.summary);
    }
    let runs = quarantine.file("runs.txt").expect("the attempts ran");
    let programs: Vec<&str> = runs
        .lines()
        .filter_map(|run| run.split(' ').next())
        .collect();
    assert_eq!(programs, ["kestrike", "kestrike"]);
}

fn id(quarantine: &Quarantine, name: &str) -> libc::pid_t {
    let text = quarantine
        .file(name)
        .unwrap_or_else(|| panic!("{name} is written"));
    text.trim()
        .parse()
        .unwrap_or_else(|error| panic!("{name}: {text:?}: {error}"))
}

/// `parent_killed` sends SIGKILL to `recorded` where the kernel names it as the parent of
/// `standin` at two reads with a pin of `recorded` by a pidfd between them, so the signal reaches
/// the stand-in's parent alone. The pin also requires that `recorded` carries the state directory
/// in `FAKE_STATE`.
///
/// # Errors
///
/// `parent_killed` returns `InvalidData` where either read names another parent, and the errors of
/// the stat read, the pin and the signal. A read's error returns ahead of the signal.
fn parent_killed(state: &Path, standin: libc::pid_t, recorded: libc::pid_t) -> io::Result<()> {
    let named = |check: &str| match Stat::read(standin)? {
        Some(stat) if stat.parent == recorded => Ok(()),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "at the {check} check the kernel names {:?} as the parent of the stand-in {standin}, \
                 and the launcher recorded {recorded}",
                other.map(|stat| stat.parent)
            ),
        )),
    };
    named("first")?;
    let held = Pinned::carrying(recorded, "FAKE_STATE", state.as_os_str())?;
    if let Err(error) = named("second") {
        held.released();
        return Err(error);
    }
    let sent = held.signal(libc::SIGKILL);
    held.released();
    sent.map(drop)
}

/// `killed` runs the lane over a row whose attempt announces itself, waits for the announcement,
/// and then calls [`parent_killed`] with the id in `reproducer.pid`, which the launcher writes from
/// `recorded` where that is given. The case then ends the stand-in through a pidfd, and `killed`
/// returns the lane's ending and the result of [`parent_killed`].
fn killed(quarantine: &Quarantine, recorded: Option<libc::pid_t>) -> (Laned, io::Result<()>) {
    if let Some(pid) = recorded {
        written_new(
            &quarantine.state.join("recorded"),
            pid.to_string().as_bytes(),
        );
    }
    quarantine.outcome("announce");
    quarantine.registry(&[(HISTORY, &recipe("store_history", HISTORY))]);
    let command = quarantine.lane_command();
    let begun = Instant::now();
    let running = quarantine.lane.start(command);
    let announcement = quarantine.state.join("attempt.standin");
    while marker(&announcement).is_err() {
        assert!(
            begun.elapsed() < ANNOUNCED && !running.ended(),
            "the attempt announced itself within {ANNOUNCED:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let standin = id(quarantine, "attempt.standin");
    let reproducer = id(quarantine, "reproducer.pid");
    let sent = parent_killed(&quarantine.state, standin, reproducer);
    drop(
        Pinned::carrying(standin, "FAKE_STATE", quarantine.state.as_os_str())
            .expect("the case pins the attempt's stand-in"),
    );
    let (status, stdout, stderr) = running.wait(LIMIT.saturating_sub(begun.elapsed()));
    let run = Run {
        code: status.code(),
        stdout,
        stderr,
    };
    (quarantine.laned(run), sent)
}

#[test]
fn a_reproduction_is_reported_and_an_unreported_exit_is_red() {
    let quarantine = Quarantine::new();
    let recipe = recipe("store_history", HISTORY);
    let recipes = [(HISTORY, recipe.as_str())];
    quarantine.outcome("fail");
    let laned = quarantine.lane(&recipes, &[]);
    assert_eq!(laned.code, Some(0), "{}", laned.shown());
    let line = format!("- `{HISTORY}`: reproduced: reproduced on attempt 1 (exit 1)");
    assert!(laned.summary.contains(&line), "{}", laned.summary);
    let digest = quarantine.digest("store_history");
    let line = format!(
        "- `{HISTORY}`: executable `store_history` sha256 `{digest}`, 1 of 2 attempts, last `test result: \
         FAILED."
    );
    assert!(laned.summary.contains(&line), "{}", laned.summary);
    quarantine.outcome("hang");
    let watched = format!("{recipe} --watchdog 1");
    let laned = quarantine.lane(&[(HISTORY, &watched)], &[]);
    assert_eq!(laned.code, Some(0), "watchdog: {}", laned.shown());
    let line =
        format!("- `{HISTORY}`: watchdog expiry: attempt 1 exceeded the 1.0 s watchdog (exit 6)");
    assert!(laned.summary.contains(&line), "{}", laned.summary);
    let run = quarantine.state.join("run");
    fs::write(&run, "echo 'reproduced: on another exit'; exit 0").expect("the fragment is written");
    let laned = quarantine.lane(&recipes, &[]);
    assert_eq!(
        laned.code,
        Some(1),
        "a verdict of another exit: {}",
        laned.shown()
    );
    let line = format!("::error::{HISTORY}: reproduced: on another exit (exit 0)");
    assert!(laned.output.contains(&line), "{}", laned.output);
    fs::remove_file(&run).expect("the fragment is removed");
    quarantine.outcome("block-artifact");
    let laned = quarantine.lane(&recipes, &[]);
    assert_eq!(laned.code, Some(1), "block-artifact: {}", laned.shown());
    assert!(
        laned.output.contains(&format!("::error::{HISTORY}: ")),
        "{}",
        laned.output
    );
    assert!(!laned.output.contains("Traceback"), "{}", laned.output);
    assert!(!laned.last().contains("executable `"), "{}", laned.summary);
    let (laned, sent) = killed(&quarantine, None);
    assert!(sent.is_ok(), "the reproducer is signalled: {sent:?}");
    assert_eq!(laned.code, Some(1), "kill: {}", laned.shown());
    let line = format!("::error::{HISTORY}: exit -9 (exit -9)");
    assert!(laned.output.contains(&line), "{}", laned.output);
    assert!(!laned.output.contains("Traceback"), "{}", laned.output);
}

#[test]
fn the_test_binary_that_kills_its_reproducer_signals_no_process_that_is_not_its_parent() {
    let quarantine = Quarantine::new();
    let mut bystander = Command::new("/usr/bin/sleep")
        .arg("600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the bystander starts");
    let held = Pinned::child(&bystander);
    let pid = libc::pid_t::try_from(bystander.id()).expect("a process id fits pid_t");
    let (laned, sent) = killed(&quarantine, Some(pid));
    let refused = sent.expect_err("the record names a process that is not the stand-in's parent");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert!(
        refused.to_string().contains("at the first check"),
        "{refused}"
    );
    assert_eq!(bystander.try_wait().expect("the bystander is polled"), None);
    assert_eq!(laned.code, Some(1), "{}", laned.shown());
    assert!(
        laned
            .output
            .contains(&format!("::error::{HISTORY}: crash: ")),
        "{}",
        laned.output
    );
    assert!(!laned.output.contains("exit -9"), "{}", laned.output);
    drop(held);
    let _ = bystander.wait();
}

#[test]
fn other_environment_prefixes_are_unusable_without_running_a_build() {
    let quarantine = Quarantine::new();
    quarantine.outcome("pass");
    let command = recipe("store_history", HISTORY);
    let toolchain = format!("RUSTUP_TOOLCHAIN={STABLE}");
    let marker = quarantine.work.join("injected");
    let touched = format!("{PREFIX}; /usr/bin/touch {};", marker.display());
    let reversed: Vec<&str> = PREFIX.split(' ').rev().collect();
    let prefixes = [
        toolchain.clone(),
        PREFIX.replace(&toolchain, "RUSTUP_TOOLCHAIN=0.0.0"),
        PREFIX.replace("OPT_LEVEL=1", "OPT_LEVEL=3"),
        PREFIX.replace("DEBUG=line-tables-only", "DEBUG=0"),
        format!("RUSTC_WRAPPER=unexpected {PREFIX}"),
        format!("{PREFIX} RUSTC_WRAPPER=unexpected"),
        format!("{PREFIX} CARGO_PROFILE_DEV_DEBUG_ASSERTIONS=false"),
        format!("{PREFIX} {toolchain}"),
        touched.clone(),
        format!("{PREFIX}$(/usr/bin/touch {})", marker.display()),
        format!("env {PREFIX}"),
        reversed.join(" "),
    ];
    for prefix in &prefixes {
        let laned = quarantine.lane(&[(HISTORY, &format!("{prefix} {command}"))], &[]);
        assert_eq!(laned.code, Some(1), "{prefix}: {}", laned.shown());
        let line = format!("::error::{HISTORY}: unusable recipe");
        assert!(laned.output.contains(&line), "{prefix}: {}", laned.output);
        assert!(
            !laned.output.contains("Traceback"),
            "{prefix}: {}",
            laned.output
        );
        assert_eq!(quarantine.file("builds.txt"), None, "{prefix}");
        assert_eq!(quarantine.file("runs.txt"), None, "{prefix}");
        assert!(!marker.exists(), "{prefix}");
    }
    let mut shell = quarantine.command("bash");
    shell.args([
        "--noprofile",
        "--norc",
        "-c",
        &format!("{touched} {command}"),
    ]);
    let run = quarantine.lane.run(shell);
    assert_eq!(run.code, Some(0), "{}{}", run.stdout, run.stderr);
    assert!(marker.exists(), "the shell made the marker");
    assert!(
        quarantine.file("builds.txt").is_some(),
        "the shell's start built"
    );
}

#[test]
fn a_malformed_recipe_is_unusable_and_later_rows_still_run() {
    let quarantine = Quarantine::new();
    quarantine.outcome("pass");
    let unterminated = "bash scripts/tool.sh reproduce-test --test 'unterminated";
    let laned = quarantine.lane(
        &[
            (CHURN, unterminated),
            (HISTORY, &recipe("store_history", HISTORY)),
        ],
        &[],
    );
    assert_eq!(laned.code, Some(1), "{}", laned.shown());
    assert!(!laned.output.contains("Traceback"), "{}", laned.output);
    let line = format!("::error::{CHURN}: unusable recipe");
    assert!(laned.output.contains(&line), "{}", laned.output);
    let digest = quarantine.digest("store_history");
    for line in [
        format!(
            "- `{CHURN}`: not run; the recipe needs `bash scripts/tool.sh reproduce-test` with"
        ),
        format!("- `{HISTORY}`: not reproduced in 2 attempts (exit 0)"),
        format!(
            "- `{HISTORY}`: executable `store_history` sha256 `{digest}`, 2 of 2 attempts, last `test \
             result: ok. 1 passed; 0 failed; 0 ignored;"
        ),
    ] {
        assert!(laned.summary.contains(&line), "{line}\n{}", laned.summary);
    }
}

#[test]
fn each_end_of_the_key_query_but_its_credited_one_is_an_unusable_recipe() {
    let quarantine = Quarantine::new();
    quarantine.outcome("pass");
    let recipe = recipe("store_history", HISTORY);
    let fragments = [
        "exit 127".to_owned(),
        "exit 3".to_owned(),
        "kill -KILL $$".to_owned(),
        "printf 'a warning\\n' >&2".to_owned(),
        r#"out=$(tool "$@"); printf '%s\n' "${out%?}"; exit 0"#.to_owned(),
        r#"out=$(tool "$@"); printf '%s' "$out"; exit 0"#.to_owned(),
        "printf '[]\\n'; exit 0".to_owned(),
        format!(
            r#"printf '{{"target": "store_history", "id": "{HISTORY}", "reported": {{}}, "more": 1}}\n'; exit 0"#
        ),
        format!(
            r#"printf '{{"target": "store_history", "id": "{HISTORY}", "reported": []}}\n'; exit 0"#
        ),
        r#"printf '{"target": "store_history", "id": "other", "reported": {}}\n'; exit 0"#
            .to_owned(),
        format!(
            r#"printf '{{"target": "kestrike", "id": "{HISTORY}", "reported": {{}}}}\n'; exit 0"#
        ),
    ];
    let query = quarantine.state.join("query");
    for fragment in &fragments {
        fs::write(&query, fragment).expect("the fragment is written");
        let laned = quarantine.lane(&[(HISTORY, &recipe)], &[]);
        assert_eq!(laned.code, Some(1), "{fragment}: {}", laned.shown());
        let line = format!("::error::{HISTORY}: unusable recipe");
        assert!(laned.output.contains(&line), "{fragment}: {}", laned.output);
        assert!(
            !laned.output.contains("Traceback"),
            "{fragment}: {}",
            laned.output
        );
        assert_eq!(quarantine.file("builds.txt"), None, "{fragment}");
        assert_eq!(quarantine.file("runs.txt"), None, "{fragment}");
    }
    let valid = format!(
        r#"printf '{{"target": "store_history", "id": "{HISTORY}", "reported": {{}}}}\n'; exit 0"#
    );
    let others = [
        (
            Some(&valid),
            format!(
                "python3 scripts/reproduce-test.py --package kestrike --target store_history --test {HISTORY} --attempts 2"
            ),
        ),
        (
            Some(&valid),
            format!(
                "bash scripts/tool.sh red-green --package kestrike --target store_history --test {HISTORY} --attempts 2"
            ),
        ),
        (
            None,
            recipe.replace("--target store_history", "--target lib"),
        ),
    ];
    for (fragment, other) in &others {
        match fragment {
            Some(fragment) => fs::write(&query, fragment).expect("the fragment is written"),
            None => fs::remove_file(&query).expect("the fragment is removed"),
        }
        let laned = quarantine.lane(&[(HISTORY, other)], &[]);
        assert_eq!(laned.code, Some(1), "{other}: {}", laned.shown());
        let line = format!("::error::{HISTORY}: unusable recipe");
        assert!(laned.output.contains(&line), "{other}: {}", laned.output);
        assert_eq!(quarantine.file("builds.txt"), None, "{other}");
        assert_eq!(quarantine.file("runs.txt"), None, "{other}");
    }
    let laned = quarantine.lane(&[(HISTORY, &recipe)], &[]);
    assert_eq!(laned.code, Some(0), "{}", laned.shown());
    assert!(
        quarantine.file("builds.txt").is_some(),
        "the control arm builds"
    );
    assert!(
        quarantine.file("runs.txt").is_some(),
        "the control arm runs its attempts"
    );
}
