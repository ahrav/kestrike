#![cfg(target_os = "linux")]
//! The tool `suite-with-selection` with a stand-in Cargo, a stand-in `uname` and the committed selection
//! judge.
//!
//! Each case runs the tool as a caller does, in a directory of its own, with two stand-in programs ahead
//! of the real ones on `PATH` and a `TMPDIR` of its own. The stand-in `uname` prints `aarch64`, so the
//! judge is asked for an aarch64 build on any host. The stand-in Cargo reads a plan: what the suite prints
//! on each stream and how it ends, and the same for the two listings. It prints as Cargo does, the target
//! headers on standard error and the rest on standard output, and records each call: its arguments, its
//! target directory and the file its two streams are.
//!
//! The plan of a passing run is derived from the inventory as the judge loads it: every declared target
//! with its required controls less those of the modules the inventory declares unbuilt for aarch64, a case
//! of each required module and the target's registered ignores. The judge is the committed
//! `scripts/select-tests.py`, so a case that ends 0 holds a run the judge credits, and a refusal carries
//! the judge's own line.
//!
//! [`loaded`] starts `/usr/bin/python3 -I -B` on [`LOADER`], which loads the committed judge by its path and
//! prints what its `load_inventory` returns; the tool under test starts `python3` on the judge itself. Both
//! leave with the judge's own port.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};

use kestrike_tools::json::{Object, Value, line, parse};
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;
use kestrike_tools::tools::suite_with_selection::refused;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const ARCH: &str = "aarch64";
/// The library target whose controls the cases plant a skip and a failure among.
const LIBRARY: &str = "kestrike";
const DOC_PREFIX: &str = "doc:";
/// The time a case waits for an event before it reads the wait as a hang. A case's judgment rests on the
/// event: the limit ends a wait that would not end, on a host however loaded.
const LIMIT: Duration = Duration::from_secs(120);
/// The seconds a stand-in suite that waits for a stop signal would run on, longer than a case waits for
/// anything. It ends itself sooner once the tool that started it is gone.
const LONG: u32 = 600;

/// The lines `/usr/bin/python3 -I -B` runs for [`loaded`]: the committed judge's `load_inventory` of the inventory at
/// the second argument, or of the judge's own where there is none, as one line of JSON.
const LOADER: &str = "\
import importlib.util, json, sys
spec = importlib.util.spec_from_file_location('select_tests', sys.argv[1])
judge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(judge)
print(json.dumps(judge.load_inventory(sys.argv[2] if len(sys.argv) > 2 else judge.INVENTORY)))
";

/// The stand-in Cargo. Its plan is a directory `STAND_IN_PLAN` with one directory for each step: the
/// chunks it prints, in the order of their names, `NNNN.out` on standard output and `NNNN.err` on standard
/// error, each `NNNN.times` times; its exit status in `exit`; and, where the step has them, `signal` (a
/// signal it sends itself in place of its exit), `trap` (it records each stop signal and ends 0 half a
/// second after the first), `release` (a path it waits for behind its first chunk, ending 97 after the
/// limit), `sleep` (seconds it sleeps behind the chunk `sleep_behind`), `spoil` (it makes a directory `held`
/// of mode 000 with one file beside its two streams' file, which its user cannot remove). A step that waits ends 98 once the
/// process that started it is gone, so no case has a process to end by its number. Each wait runs builtins
/// and `sleep` alone: bash runs the trap of a SIGINT that arrives while it waits for `sleep`, and drops one
/// that arrives while it waits for a command substitution.
const STAND_IN_CARGO: &str = r#"#!/bin/bash
plan=$STAND_IN_PLAN
step=suite
for argument in "$@"; do [ "$argument" = --list ] && step=list; done
for argument in "$@"; do [ "$argument" = --ignored ] && step=ignored; done
first_stream=$(readlink /proc/$$/fd/1)
second_stream=$(readlink /proc/$$/fd/2)
if [ -e "$plan/$step/spoil" ]; then
  held=${first_stream%/*}/held
  mkdir "$held" && : > "$held/file" && chmod 000 "$held"
fi
{
  printf 'call\t%s\t%s\t%s\t%s\t%s\n' "$step" "$$" "${CARGO_TARGET_DIR-}" "$first_stream" "$second_stream"
  for argument in "$@"; do printf 'arg\t%s\n' "$argument"; done
} >> "$STAND_IN_CALLS"
parent() { local _; read -r _ _ _ seen _ < /proc/$$/stat; }
parent
started_by=$seen
first=
if [ -e "$plan/$step/trap" ]; then
  for name in TERM INT HUP; do
    trap "printf 'signal\t%s\n' $name >> \"\$STAND_IN_CALLS\"; [ -n \"\$first\" ] || first=\${EPOCHREALTIME/[.,]/}" "$name"
  done
fi
sleep=; [ -e "$plan/$step/sleep" ] && sleep=$(cat "$plan/$step/sleep")
sleep_behind=0; [ -e "$plan/$step/sleep_behind" ] && sleep_behind=$(cat "$plan/$step/sleep_behind")
number=0
for chunk in $(ls "$plan/$step/chunks" | grep -v '\.times$' | sort); do
  path=$plan/$step/chunks/$chunk
  times=1; [ -e "${path%.*}.times" ] && times=$(cat "${path%.*}.times")
  for ((i = 0; i < times; i++)); do
    case $chunk in *.err) cat "$path" >&2;; *) cat "$path";; esac
  done
  if [ "$number" = 0 ] && [ -e "$plan/$step/release" ]; then
    release=$(cat "$plan/$step/release"); end=$((SECONDS + STAND_IN_LIMIT))
    until [ -e "$release" ]; do
      [ "$SECONDS" -gt "$end" ] && exit 97
      parent
      [ "$seen" = "$started_by" ] || exit 98
      sleep 0.01
    done
  fi
  if [ "$number" = "$sleep_behind" ] && [ -n "$sleep" ]; then
    end=$((SECONDS + sleep))
    while [ "$SECONDS" -lt "$end" ]; do
      sleep 0.05
      if [ -n "$first" ] && [ $((${EPOCHREALTIME/[.,]/} - first)) -ge 500000 ]; then exit 0; fi
      parent
      [ "$seen" = "$started_by" ] || exit 98
    done
  fi
  number=$((number + 1))
done
[ -e "$plan/$step/signal" ] && kill -"$(cat "$plan/$step/signal")" $$
exit "$(cat "$plan/$step/exit")"
"#;

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// One chunk of a step: whether it goes to standard error, its text, and how often the step prints it.
#[derive(Clone, Debug)]
struct Chunk {
    err: bool,
    text: String,
    times: usize,
}

fn out(text: String) -> Chunk {
    Chunk {
        err: false,
        text,
        times: 1,
    }
}

fn err(text: String) -> Chunk {
    Chunk {
        err: true,
        text,
        times: 1,
    }
}

/// What the stand-in Cargo does in one step.
#[derive(Clone, Debug, Default)]
struct Step {
    chunks: Vec<Chunk>,
    exit: i32,
    signal: Option<i32>,
    trap: bool,
    release: Option<PathBuf>,
    sleep: Option<u32>,
    sleep_behind: usize,
    spoil: bool,
}

impl Step {
    /// What the step prints, both streams in the order it writes them.
    fn printed(&self) -> String {
        self.chunks
            .iter()
            .map(|chunk| chunk.text.repeat(chunk.times))
            .collect()
    }

    fn write(&self, place: &Path) {
        let chunks = place.join("chunks");
        fs::create_dir_all(&chunks).expect("the step's directory is made");
        for (number, chunk) in self.chunks.iter().enumerate() {
            let stream = if chunk.err { "err" } else { "out" };
            fs::write(chunks.join(format!("{number:04}.{stream}")), &chunk.text)
                .expect("the chunk is written");
            if chunk.times != 1 {
                fs::write(
                    chunks.join(format!("{number:04}.times")),
                    chunk.times.to_string(),
                )
                .expect("the chunk's count is written");
            }
        }
        let put = |name: &str, text: String| {
            fs::write(place.join(name), text).expect("the step's file is written");
        };
        put("exit", self.exit.to_string());
        if let Some(signal) = self.signal {
            put("signal", signal.to_string());
        }
        if self.trap {
            put("trap", String::new());
        }
        if self.spoil {
            put("spoil", String::new());
        }
        if let Some(release) = &self.release {
            put("release", release.display().to_string());
        }
        if let Some(sleep) = self.sleep {
            put("sleep", sleep.to_string());
            put("sleep_behind", self.sleep_behind.to_string());
        }
    }
}

/// The stand-in Cargo's plan: the suite and the two listings.
#[derive(Clone, Debug)]
struct Plan {
    suite: Step,
    list: Step,
    ignored: Step,
}

/// One target of the stand-in workspace: its name, its runnable tests and its ignored tests.
type Target = (String, Vec<String>, Vec<String>);

pub(crate) fn member<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
}

/// `texts` returns no names for `None` and the names of a JSON array of strings.
///
/// # Panics
///
/// `texts` panics where `value` holds a value other than an array, `null` among them, or an array
/// item other than a UTF-8 string.
pub(crate) fn texts(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.to_str().expect("a UTF-8 name").to_owned(),
                other => panic!("{other:?} is a name"),
            })
            .collect(),
        None => Vec::new(),
        Some(other) => panic!("{other:?} is a list of names"),
    }
}

/// The inventory as the committed judge loads it: the file at `inventory`, or the judge's own.
fn loaded(judge: &Path, inventory: Option<&Path>) -> Value {
    let mut command = Command::new("/usr/bin/python3");
    command.args(["-I", "-B", "-c", LOADER]).arg(judge);
    if let Some(inventory) = inventory {
        command.arg(inventory);
    }
    // A helper that has not ended at a deadline below fails the case, and `Tool` then kills and reaps it.
    let mut child = Tool(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("python3 starts"),
    );
    let (printed, errors) = drained(
        child.stdout.take().expect("standard output is a pipe"),
        child.stderr.take().expect("standard error is a pipe"),
    );
    let status = finished(
        &mut child,
        "the helper that loads the inventory did not end",
    );
    assert!(status.success(), "the judge loads its inventory: {errors}");
    parse(printed.trim_end()).expect("the judge's inventory is JSON")
}

/// The committed inventory as the committed judge loads it, read once.
///
/// The first call starts `/usr/bin/python3 -I -B` through `loaded`, and `LOADED` keeps the
/// document of a successful load for every later call of the process.
///
/// # Panics
///
/// `committed` panics where the child fails to start, exits nonzero, prints no JSON, or leaves a
/// wait of `loaded` unanswered past `LIMIT`.
pub(crate) fn committed() -> &'static Value {
    static LOADED: OnceLock<Value> = OnceLock::new();
    LOADED.get_or_init(|| loaded(&tree().join("scripts/select-tests.py"), None))
}

/// Each target that `inventory` declares with its runnable and ignored test names, as an aarch64 build
/// that the judge credits lists them.
fn workspace(inventory: &Value) -> Vec<Target> {
    let Some(Value::Object(crates)) = member(inventory, "ordinary") else {
        panic!("the inventory holds its ordinary crates");
    };
    let mut targets = Vec::new();
    for (_, declared) in crates.iter() {
        for target in texts(member(declared, "targets")) {
            let required = member(declared, "required").and_then(|all| member(all, &target));
            let unbuilt: Vec<String> = texts(
                required
                    .and_then(|witnesses| member(witnesses, "unbuilt"))
                    .and_then(|by_arch| member(by_arch, ARCH)),
            )
            .into_iter()
            .map(|module| module + "::")
            .collect();
            let under = |name: &str| {
                unbuilt
                    .iter()
                    .any(|module| name.starts_with(module.as_str()))
            };
            let mut runnable: Vec<String> = texts(required.and_then(|w| member(w, "tests")))
                .into_iter()
                .filter(|name| !under(name))
                .collect();
            for module in texts(required.and_then(|w| member(w, "modules"))) {
                let prefix = format!("{module}::");
                if !under(&prefix) && !runnable.iter().any(|name| name.starts_with(&prefix)) {
                    runnable.push(format!("{module}::a_case"));
                }
            }
            if runnable.is_empty() {
                runnable.push("a_case".to_owned());
            }
            let ignored = texts(member(declared, "ignored").and_then(|all| member(all, &target)));
            targets.push((target, runnable, ignored));
        }
    }
    targets
}

/// The line Cargo prints on standard error ahead of a target's listing or run.
fn header(target: &str) -> String {
    match target.strip_prefix(DOC_PREFIX) {
        Some(name) => format!("   Doc-tests {name}\n"),
        None => {
            format!("     Running unittests src/lib.rs (target/debug/deps/{target}-0123abcd)\n")
        }
    }
}

/// The chunks of `cargo test --workspace -- --list`, or of the same with `--ignored`, over `targets`.
fn listing(targets: &[Target], ignored_alone: bool) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    for (target, runnable, ignored) in targets {
        let names: Vec<&String> = if ignored_alone {
            ignored.iter().collect()
        } else {
            runnable.iter().chain(ignored).collect()
        };
        let lines: String = names.iter().map(|name| format!("{name}: test\n")).collect();
        chunks.push(err(header(target)));
        chunks.push(out(format!(
            "{lines}\n{} tests, 0 benchmarks\n\n",
            names.len()
        )));
    }
    chunks
}

/// The chunks of the suite's run over `targets`, the names in `failed` failing.
fn suite(targets: &[Target], failed: &[&str]) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    for (target, runnable, ignored) in targets {
        let lost = runnable
            .iter()
            .filter(|name| failed.contains(&name.as_str()))
            .count();
        let mut lines = String::new();
        for name in runnable {
            let outcome = if failed.contains(&name.as_str()) {
                "FAILED"
            } else {
                "ok"
            };
            lines.push_str(&format!("test {name} ... {outcome}\n"));
        }
        for name in ignored {
            lines.push_str(&format!("test {name} ... ignored, needs its host\n"));
        }
        chunks.push(err(header(target)));
        chunks.push(out(format!(
            "\nrunning {} tests\n{lines}\ntest result: {}. {} passed; {lost} failed; {} ignored; 0 measured; \
             0 filtered out; finished in 0.00s\n\n",
            runnable.len() + ignored.len(),
            if lost > 0 { "FAILED" } else { "ok" },
            runnable.len() - lost,
            ignored.len(),
        )));
    }
    chunks
}

/// The stand-in Cargo's plan for a workspace of `targets`: both listings and a suite that ends `status`.
fn plan(targets: &[Target], failed: &[&str], status: i32) -> Plan {
    Plan {
        suite: Step {
            chunks: suite(targets, failed),
            exit: status,
            ..Step::default()
        },
        list: Step {
            chunks: listing(targets, false),
            ..Step::default()
        },
        ignored: Step {
            chunks: listing(targets, true),
            ..Step::default()
        },
    }
}

/// The plan of a run that the judge credits over the committed inventory.
fn passing() -> Plan {
    plan(&workspace(committed()), &[], 0)
}

/// A required control of the library that an aarch64 build runs.
fn control() -> String {
    let targets = workspace(committed());
    let (_, runnable, _) = targets
        .iter()
        .find(|(target, _, _)| target == LIBRARY)
        .expect("the library is a target");
    runnable[0].clone()
}

fn closing(code: i32, statuses: [i32; 4]) -> String {
    format!(
        "suite-with-selection: exit {code}: the suite ended {}, the listing {}, the ignored listing {}, the \
         selection judge {}\n",
        statuses[0], statuses[1], statuses[2], statuses[3]
    )
}

/// One call of the stand-in Cargo, or one stop signal it recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Record {
    Call {
        step: String,
        pid: u32,
        target: String,
        streams: [String; 2],
        argv: Vec<String>,
    },
    Signal(String),
}

/// A case's directory: the stand-ins in `bin`, the tool's `TMPDIR` in `tmp`, the caller's working
/// directory in `caller`, the plan in `plan` and the stand-in Cargo's record in `calls`.
struct Case {
    dir: PathBuf,
}

impl Drop for Case {
    /// Removes the case's directory, on a case's pass and on its failure alike. A stand-in suite that
    /// spoils the tool's directory leaves a directory `held` of mode 000 there, which this opens first.
    fn drop(&mut self) {
        if let Ok(left) = fs::read_dir(self.dir.join("tmp")) {
            for entry in left.flatten() {
                let _ = fs::set_permissions(
                    entry.path().join("held"),
                    fs::Permissions::from_mode(0o700),
                );
            }
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A child as a case started it: the tool, or the helper that loads the inventory. A case that fails with
/// the child running kills and reaps it here, and a stand-in suite that waits for the tool then ends
/// itself.
struct Tool(Child);

impl std::ops::Deref for Tool {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for Tool {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Tool {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What a run of the tool left: its exit status, what it printed on each stream and the stand-in Cargo's
/// records.
struct Ended {
    code: i32,
    out: String,
    err: String,
    records: Vec<Record>,
}

impl Ended {
    fn calls(&self) -> Vec<(&str, Vec<&str>, &str)> {
        self.records
            .iter()
            .filter_map(|record| match record {
                Record::Call {
                    step, argv, target, ..
                } => Some((
                    step.as_str(),
                    argv.iter().map(String::as_str).collect(),
                    target.as_str(),
                )),
                Record::Signal(_) => None,
            })
            .collect()
    }
}

impl Case {
    fn new() -> Self {
        let dir = make_temp_dir(
            "suite-with-selection-",
            crate::scratch_support::scratch_root(),
        )
        .expect("the case's directory is made");
        for name in ["bin", "tmp", "caller"] {
            DirBuilder::new()
                .mode(0o700)
                .create(dir.join(name))
                .expect("the case's directory is made");
        }
        let case = Self { dir };
        case.stand_in("cargo", STAND_IN_CARGO);
        case.stand_in("uname", &format!("#!/bin/sh\necho {ARCH}\n"));
        case
    }

    fn stand_in(&self, name: &str, text: &str) {
        let path = self.dir.join("bin").join(name);
        fs::write(&path, text).expect("the stand-in is written");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
            .expect("the stand-in is executable");
    }

    fn records(&self) -> Vec<Record> {
        let Ok(text) = fs::read_to_string(self.dir.join("calls")) else {
            return Vec::new();
        };
        let mut records = Vec::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.as_slice() {
                ["call", step, pid, target, first, second] => records.push(Record::Call {
                    step: (*step).to_owned(),
                    pid: pid.parse().expect("a process id"),
                    target: (*target).to_owned(),
                    streams: [(*first).to_owned(), (*second).to_owned()],
                    argv: Vec::new(),
                }),
                ["arg", argument] => match records.last_mut() {
                    Some(Record::Call { argv, .. }) => argv.push((*argument).to_owned()),
                    other => panic!("an argument stands behind {other:?}"),
                },
                ["signal", name] => records.push(Record::Signal((*name).to_owned())),
                other => panic!("the stand-in recorded {other:?}"),
            }
        }
        records
    }

    /// The tool's command over the top `top` and the stand-in Cargo's plan `planned`, which this writes.
    fn command(&self, top: &Path, planned: &Plan, arguments: &[&str]) -> Command {
        let place = self.dir.join("plan");
        let _ = fs::remove_dir_all(&place);
        planned.suite.write(&place.join("suite"));
        planned.list.write(&place.join("list"));
        planned.ignored.write(&place.join("ignored"));
        let path = std::env::var_os("PATH").expect("PATH is set");
        let mut ahead = self.dir.join("bin").into_os_string();
        ahead.push(":");
        ahead.push(path);
        let mut command = Command::new(BINARY);
        command
            .arg(top)
            .arg("suite-with-selection")
            .args(arguments)
            .current_dir(self.dir.join("caller"))
            .env("PATH", ahead)
            .env("TMPDIR", self.dir.join("tmp"))
            .env("STAND_IN_PLAN", &place)
            .env("STAND_IN_CALLS", self.dir.join("calls"))
            .env("STAND_IN_LIMIT", LIMIT.as_secs().to_string())
            .env("CARGO_TARGET_DIR", "the-callers-target")
            .stdin(Stdio::null());
        // SAFETY: `default_stop_signals` makes async-signal-safe system calls alone and touches no memory
        // the parent shares.
        unsafe { command.pre_exec(default_stop_signals) };
        command
    }

    /// Starts the tool over the top `top` and the stand-in Cargo's plan `planned`, its two streams two
    /// pipes.
    fn start_in(&self, top: &Path, planned: &Plan, arguments: &[&str]) -> Tool {
        Tool(
            self.command(top, planned, arguments)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("the tool starts"),
        )
    }

    /// Starts the tool with `out` as its standard output and a pipe as its standard error, after `setup`
    /// has run in the tool's process ahead of its exec and behind [`default_stop_signals`]. A setting
    /// that holds for a whole process, a signal's disposition or a resource limit, is made there, so it
    /// holds for the tool and for no case of this test process.
    fn start_after(&self, planned: &Plan, out: Stdio, setup: fn() -> io::Result<()>) -> Tool {
        let mut command = self.command(&tree(), planned, &[]);
        command.stdout(out).stderr(Stdio::piped());
        // SAFETY: `setup` is `ignore_sigchld`, `ignore_sigint` or `limit_file_size` of this file, each of
        // which makes async-signal-safe system calls alone and touches no memory the parent shares.
        unsafe { command.pre_exec(setup) };
        Tool(command.spawn().expect("the tool starts"))
    }

    /// Starts the tool with the write ends `out` and `err` as its two streams.
    fn start_on(&self, planned: &Plan, out: File, err: File) -> Tool {
        Tool(
            self.command(&tree(), planned, &[])
                .stdout(out)
                .stderr(err)
                .spawn()
                .expect("the tool starts"),
        )
    }

    /// The stand-in suite's process id and the file its streams are, once the suite has recorded its
    /// call. A case sends that process signal 0 alone: a stand-in suite that waits ends itself once the
    /// tool is gone, and each case ends the tool, its own child.
    fn suite_call(&self) -> (u32, String) {
        until(
            || match self.records().first() {
                Some(Record::Call { pid, streams, .. }) => Some((*pid, streams[0].clone())),
                _ => None,
            },
            "no suite started",
        )
    }

    fn start(&self, planned: &Plan, arguments: &[&str]) -> Tool {
        self.start_in(&tree(), planned, arguments)
    }

    /// The tool's exit status, what it printed on each stream and the stand-in Cargo's records, after
    /// checking that each call's two streams were one file of its own in the tool's directory under
    /// `TMPDIR`, and that nothing stands under `TMPDIR` now.
    fn ended(&self, started: Tool) -> Ended {
        let (code, out, err) = streams(started);
        Ended {
            code,
            out,
            err,
            records: self.checked(),
        }
    }

    /// The stand-in Cargo's records of a tool that has ended, after checking that each call's two streams
    /// were one file of its own in the tool's directory under `TMPDIR`, and that nothing stands under
    /// `TMPDIR` now.
    fn checked(&self) -> Vec<Record> {
        let records = self.records();
        let mut files = Vec::new();
        for record in &records {
            if let Record::Call { step, streams, .. } = record {
                assert_eq!(streams[0], streams[1], "{step}");
                let file = Path::new(&streams[0]);
                assert_eq!(
                    file.parent().and_then(Path::parent),
                    Some(self.dir.join("tmp").as_path()),
                    "{step}"
                );
                files.push(file.to_owned());
            }
        }
        let mut distinct = files.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), files.len(), "{files:?}");
        let mut homes: Vec<_> = files.iter().map(|file| file.parent()).collect();
        homes.dedup();
        assert!(homes.len() <= 1, "{files:?}");
        assert_eq!(
            fs::read_dir(self.dir.join("tmp"))
                .expect("the tool's TMPDIR is listed")
                .count(),
            0,
            "the tool's files are gone"
        );
        records
    }

    fn judged(&self, planned: &Plan, arguments: &[&str]) -> Ended {
        self.ended(self.start(planned, arguments))
    }
}

/// The judge's report, which stands on standard output as one line behind the suite's whole text.
fn report(planned: &Plan, out: &str) -> Value {
    let text = planned.suite.printed();
    assert!(
        out.starts_with(&text),
        "the suite's text leads standard output"
    );
    let rest = &out[text.len()..];
    assert_eq!(
        rest.matches('\n').count(),
        1,
        "{}",
        &rest[..rest.len().min(200)]
    );
    parse(rest.trim_end()).expect("the judge's report is JSON")
}

fn field<'v>(value: &'v Value, path: &[&str]) -> &'v Value {
    path.iter().fold(value, |at, key| {
        member(at, key).unwrap_or_else(|| panic!("{key} stands in the report"))
    })
}

fn word(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("UTF-8"),
        other => panic!("{other:?} is a text"),
    }
}

/// Waits until `event` returns a value and returns it, looking every hundredth of a second. The case fails
/// with `what` where the event has not come in [`LIMIT`].
fn until<T>(mut event: impl FnMut() -> Option<T>, what: &str) -> T {
    let limit = Instant::now() + LIMIT;
    loop {
        if let Some(seen) = event() {
            return seen;
        }
        assert!(
            Instant::now() < limit,
            "{what} in {} seconds",
            LIMIT.as_secs()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A pipe's read end and its write end, both closed on an exec.
fn pipe() -> (File, File) {
    let mut ends = [0; 2];
    // SAFETY: `ends` holds the two descriptors that `pipe2` writes.
    let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) };
    assert_eq!(made, 0, "a pipe is made");
    // SAFETY: `pipe2` returned the two descriptors open, and nothing else holds them.
    unsafe { (File::from_raw_fd(ends[0]), File::from_raw_fd(ends[1])) }
}

/// The bytes the pipe `end` can hold.
fn pipe_size(end: &impl AsRawFd) -> usize {
    // SAFETY: `F_GETPIPE_SZ` takes no argument and reads the open descriptor's pipe.
    let size = unsafe { libc::fcntl(end.as_raw_fd(), libc::F_GETPIPE_SZ) };
    usize::try_from(size).expect("the descriptor is a pipe")
}

/// The bytes that stand unread in the pipe `end`.
fn unread(end: &impl AsRawFd) -> usize {
    let mut held: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes one `c_int` through the pointer, which names `held`.
    let asked = unsafe { libc::ioctl(end.as_raw_fd(), libc::FIONREAD, &raw mut held) };
    assert_eq!(asked, 0, "the pipe's unread bytes are counted");
    usize::try_from(held).expect("a count of bytes")
}

/// Sends the process `pid` the signal `number`.
fn signal(pid: u32, number: i32) -> bool {
    let pid = libc::pid_t::try_from(pid).expect("a process id");
    // SAFETY: `kill` takes two integers and touches no memory of this process.
    unsafe { libc::kill(pid, number) == 0 }
}

/// Whether the signal `number` stands pending for the process `pid` or for its first thread, by the two
/// masks `ShdPnd` and `SigPnd` of `/proc/PID/status`.
fn pending(pid: u32, number: i32) -> bool {
    let status =
        fs::read_to_string(format!("/proc/{pid}/status")).expect("the process's status is read");
    status
        .lines()
        .filter_map(|line| {
            line.strip_prefix("ShdPnd:")
                .or_else(|| line.strip_prefix("SigPnd:"))
        })
        .any(|mask| {
            let mask = u64::from_str_radix(mask.trim(), 16).expect("a mask of signals");
            mask & (1 << (number - 1)) != 0
        })
}

/// Whether the process `pid` has ended: no process has the number, or the one that has it waits to be
/// reaped, state `Z` in `/proc/PID/stat`.
fn gone(pid: u32) -> bool {
    if !signal(pid, 0) {
        return true;
    }
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let state = stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().next());
            state == Some("Z")
        }
        Err(_) => true,
    }
}

/// Runs `work` on a thread of its own and returns what it returns. The case fails with `what` where the
/// work has not ended in [`LIMIT`], so a read that a hung tool would hold ends the case at that bound.
fn within<T: Send + 'static>(what: &str, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (done, wait) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(work());
    });
    match wait.recv_timeout(LIMIT) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => panic!("{what} in {} seconds", LIMIT.as_secs()),
        Err(RecvTimeoutError::Disconnected) => panic!("{what}: the work failed"),
    }
}

/// What stands on `out` and on `err` up to the end of each, read at once on two threads, so neither
/// stream waits for the other's reader.
fn drained(out: impl Read + Send + 'static, err: impl Read + Send + 'static) -> (String, String) {
    let (done, wait) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(text_of(err));
    });
    let out = rest(out);
    let err = match wait.recv_timeout(LIMIT) {
        Ok(text) => text,
        Err(_) => panic!("standard error did not end in {} seconds", LIMIT.as_secs()),
    };
    (out, err)
}

/// Reads `stream` to its end.
fn text_of(mut stream: impl Read) -> String {
    let mut text = String::new();
    stream
        .read_to_string(&mut text)
        .expect("the stream is read to its end");
    text
}

/// Waits for `child` to end and returns its status. The case fails with `what` where it has not ended in
/// [`LIMIT`].
fn finished(child: &mut Child, what: &str) -> ExitStatus {
    until(|| child.try_wait().expect("the child is looked at"), what)
}

/// Waits for the tool to end and returns its exit status. The case fails where it has not ended
/// [`LIMIT`] behind `what`.
fn ends(started: &mut Child, what: &str) -> i32 {
    finished(started, &format!("the tool did not end behind {what}"))
        .code()
        .expect("the tool ends with a status")
}

/// The tool's exit status and what it printed on standard output and on standard error, both pipes, each
/// read to its end with no order between them and each wait bounded by [`LIMIT`].
fn streams(mut started: Tool) -> (i32, String, String) {
    let (out, err) = drained(
        started.stdout.take().expect("standard output is a pipe"),
        started.stderr.take().expect("standard error is a pipe"),
    );
    (ends(&mut started, "its streams' end"), out, err)
}

/// The position of the process `pid` on the file `path` in its descriptor opened for reading alone, from
/// `/proc/PID/fdinfo`, or `None` where it has no such descriptor.
fn position(pid: u32, path: &str) -> Option<u64> {
    for entry in fs::read_dir(format!("/proc/{pid}/fd")).ok()? {
        let name = entry.ok()?.file_name();
        let fd = name.to_str()?;
        let Ok(target) = fs::read_link(format!("/proc/{pid}/fd/{fd}")) else {
            continue;
        };
        if target != Path::new(path) {
            continue;
        }
        let Ok(info) = fs::read_to_string(format!("/proc/{pid}/fdinfo/{fd}")) else {
            continue;
        };
        let field = |name: &str| {
            info.lines()
                .find_map(|line| line.strip_prefix(name))
                .map(str::trim)
        };
        let flags = field("flags:").and_then(|flags| u32::from_str_radix(flags, 8).ok());
        if flags.is_some_and(|flags| flags & 3 == 0) {
            return field("pos:").and_then(|pos| pos.parse().ok());
        }
    }
    None
}

/// The peak resident memory of the process `pid` in bytes, `VmHWM` of `/proc/PID/status`.
fn peak(pid: u32) -> u64 {
    let status =
        fs::read_to_string(format!("/proc/{pid}/status")).expect("the tool's status is read");
    let kilobytes: u64 = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|count| count.parse().ok())
        .expect("the status names VmHWM");
    kilobytes * 1024
}

/// The steps of the stand-in Cargo's records: a call's step, and `signal NAME` for a stop signal it got.
fn steps(records: &[Record]) -> Vec<String> {
    records
        .iter()
        .map(|record| match record {
            Record::Call { step, .. } => step.clone(),
            Record::Signal(name) => format!("signal {name}"),
        })
        .collect()
}

/// What stands on `stream` up to its end, which the case waits for no longer than [`LIMIT`].
fn rest(stream: impl Read + Send + 'static) -> String {
    within("the stream did not end", move || text_of(stream))
}

/// The line the tool writes on standard error where a stop signal ends it.
fn stopped(number: i32) -> String {
    format!("suite-with-selection: stopped by signal {number}\n")
}

/// The first line the tool prints on standard output, once it stands there, and the reader behind it.
/// The case fails where no line has come in [`LIMIT`].
fn first_line(mut reader: BufReader<ChildStdout>) -> (String, BufReader<ChildStdout>) {
    within("the tool printed no line", move || {
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .expect("standard output is read");
        (line, reader)
    })
}

/// The tool ends 0 where the suite passed and the judge credits its run. Standard output holds what the
/// suite printed on both streams, in its order, and then the judge's report. The suite gets the caller's
/// arguments behind `--no-fail-fast`; each listing gets those ahead of `--`, so that it reads the same
/// build, and none behind it, so that a filter on the run is no filter on the listing. The three calls
/// keep the caller's target directory.
#[test]
fn a_suite_that_ran_every_required_test_ends_0_behind_its_text_and_the_judge_s_report() {
    let case = Case::new();
    let planned = passing();
    let ended = case.judged(&planned, &["--locked", "--", "--test-threads=4"]);
    assert_eq!(ended.code, 0, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(true));
    assert_eq!(word(field(&judged, &["cfg"])), "ordinary");
    let controls = texts(Some(field(
        &judged,
        &["targets", LIBRARY, "witnesses", "controls"],
    )));
    assert!(controls.contains(&control()));
    let targets = workspace(committed());
    let (_, runnable, _) = targets
        .iter()
        .find(|(target, _, _)| target == LIBRARY)
        .expect("the library is a target");
    assert_eq!(
        line(field(&judged, &["targets", LIBRARY, "executed"])),
        runnable.len().to_string()
    );
    let lines: Vec<&str> = ended.err.split_inclusive('\n').collect();
    assert_eq!(lines.last().copied(), Some(closing(0, [0; 4]).as_str()));
    let others: Vec<&&str> = lines[..lines.len() - 1]
        .iter()
        .filter(|line| !line.starts_with("select-tests: policy gap: "))
        .collect();
    assert!(others.is_empty(), "{others:?}");
    assert_eq!(
        ended.calls(),
        [
            (
                "suite",
                vec![
                    "test",
                    "--workspace",
                    "--no-fail-fast",
                    "--locked",
                    "--",
                    "--test-threads=4"
                ],
                "the-callers-target"
            ),
            (
                "list",
                vec!["test", "--workspace", "--locked", "--", "--list"],
                "the-callers-target"
            ),
            (
                "ignored",
                vec![
                    "test",
                    "--workspace",
                    "--locked",
                    "--",
                    "--list",
                    "--ignored"
                ],
                "the-callers-target"
            ),
        ]
    );
}

/// The tool passes the judge `--arch` with what `uname -m` prints. This case runs the tool over a top of its
/// own: a copy of the judge and of the files the judge loads, with an inventory that also declares
/// `bind::uptime_tests` unbuilt for aarch64 in the library. The stand-in workspace lacks the controls of
/// that module, as an aarch64 build under that declaration does. Where the stand-in `uname` prints
/// `aarch64` the judge credits the run. Where it prints `x86_64` the judge refuses the same run for the
/// controls it lacks, so the architecture the judge is asked for is the one `uname` prints. That refusal
/// names the controls of every module the inventory declares unbuilt for aarch64, the committed
/// declarations with the added one.
#[test]
fn the_judge_is_asked_for_the_architecture_that_uname_prints() {
    let module = "bind::uptime_tests";
    let case = Case::new();
    let top = case.dir.join("tree");
    for name in [
        "scripts/select-tests.py",
        "scripts/test-registry.json",
        "verification/obligations.json",
    ] {
        let to = top.join(name);
        fs::create_dir_all(to.parent().expect("the file has a directory"))
            .expect("the copy's directory is made");
        fs::copy(tree().join(name), &to).expect("the judge's file is copied");
    }
    let committed_text = fs::read_to_string(tree().join("scripts/test-inventory.json"))
        .expect("the committed inventory is read");
    let mut declared = parse(&committed_text).expect("the committed inventory is JSON");
    let mut witnesses = &mut declared;
    for key in ["ordinary", "kestrike", "required", LIBRARY] {
        witnesses = match witnesses {
            Value::Object(object) => object
                .get_mut(key)
                .unwrap_or_else(|| panic!("{key} stands in the inventory")),
            other => panic!("{other:?} is an object"),
        };
    }
    let Value::Object(witnesses) = witnesses else {
        panic!("the library's required controls are an object");
    };
    let mut unbuilt = texts(
        witnesses
            .get("unbuilt")
            .and_then(|by_arch| member(by_arch, ARCH)),
    );
    assert!(
        !unbuilt.iter().any(|declared| declared == module),
        "{unbuilt:?}"
    );
    unbuilt.push(module.to_owned());
    let mut by_arch = match witnesses.get("unbuilt") {
        Some(Value::Object(by_arch)) => by_arch.clone(),
        _ => Object::new(),
    };
    by_arch.insert(
        ARCH,
        Value::Array(
            unbuilt
                .iter()
                .map(|name| Value::String(Text::from(name.as_str())))
                .collect(),
        ),
    );
    witnesses.insert("unbuilt", Value::Object(by_arch));
    let inventory = top.join("scripts/test-inventory.json");
    fs::write(&inventory, line(&declared)).expect("the inventory is written");

    let loaded = loaded(&top.join("scripts/select-tests.py"), Some(&inventory));
    let prefix = format!("{module}::");
    let mut gated: Vec<String> = texts(Some(field(
        &loaded,
        &["ordinary", "kestrike", "required", LIBRARY, "tests"],
    )))
    .into_iter()
    .filter(|name| name.starts_with(&prefix))
    .collect();
    gated.sort();
    let targets = workspace(&loaded);
    let runnable = |targets: &[Target]| -> Vec<String> {
        let (_, runnable, _) = targets
            .iter()
            .find(|(target, _, _)| target == LIBRARY)
            .expect("the library is a target");
        let mut names = runnable.clone();
        names.sort();
        names
    };
    let built = runnable(&targets);
    assert!(
        !gated.is_empty() && !gated.iter().any(|name| built.contains(name)),
        "{gated:?}"
    );
    let mut whole = built.clone();
    whole.extend(gated.iter().cloned());
    whole.sort();
    assert_eq!(whole, runnable(&workspace(committed())));

    let planned = plan(&targets, &[], 0);
    let ended = case.ended(case.start_in(&top, &planned, &[]));
    assert_eq!(ended.code, 0, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(true));
    let controls = texts(Some(field(
        &judged,
        &["targets", LIBRARY, "witnesses", "controls"],
    )));
    assert!(!controls.is_empty() && !gated.iter().any(|name| controls.contains(name)));
    assert!(ended.err.ends_with(&closing(0, [0; 4])), "{}", ended.err);

    fs::remove_file(case.dir.join("calls")).expect("the stand-in's record is removed");
    case.stand_in("uname", "#!/bin/sh\necho x86_64\n");
    let ended = case.ended(case.start_in(&top, &planned, &[]));
    assert_eq!(ended.code, 1, "{}", ended.err);
    let mut lacking: Vec<String> = texts(Some(field(
        &loaded,
        &["ordinary", "kestrike", "required", LIBRARY, "tests"],
    )))
    .into_iter()
    .filter(|name| {
        unbuilt
            .iter()
            .any(|module| name.starts_with(&format!("{module}::")))
    })
    .collect();
    lacking.sort();
    assert!(gated.iter().all(|name| lacking.contains(name)));
    let listed: Vec<String> = lacking.iter().map(|name| format!("'{name}'")).collect();
    assert_eq!(
        word(field(&report(&planned, &ended.out), &["reason"])),
        format!("{LIBRARY} omits required controls [{}]", listed.join(", "))
    );
    assert!(
        ended.err.ends_with(&closing(1, [0, 0, 0, 1])),
        "{}",
        ended.err
    );
}

/// A `uname` whose output is no UTF-8 text ends the tool 1 behind one line, with its directory removed and
/// no judge started: the judge is asked for the architecture `uname` printed and for no other. The suite
/// and both listings have run by then, so the suite's text stands on standard output with no report
/// behind it.
#[test]
fn an_architecture_that_is_no_utf_8_text_ends_the_tool_1_and_starts_no_judge() {
    let case = Case::new();
    case.stand_in("uname", "#!/bin/sh\nprintf '\\377\\n'\n");
    let planned = passing();
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 1, "{}", ended.err);
    assert!(
        ended
            .err
            .starts_with("suite-with-selection: uname printed no UTF-8 text: "),
        "{}",
        ended.err
    );
    assert_eq!(ended.err.lines().count(), 1, "{}", ended.err);
    assert_eq!(ended.out, planned.suite.printed());
    assert_eq!(steps(&ended.records), ["suite", "list", "ignored"]);
}

/// A required control that the build ignores is in both listings and the run reports it ignored, so the
/// suite ends 0 and only the judge refuses: the tool ends with the judge's status, 1 for an inventory
/// mismatch, its report says so behind the suite's text, and standard error holds the judge's line and
/// the closing line.
#[test]
fn one_skipped_required_test_ends_with_the_judge_s_status_and_line() {
    let case = Case::new();
    let skipped = control();
    let mut targets = workspace(committed());
    let library = targets
        .iter_mut()
        .find(|(target, _, _)| target == LIBRARY)
        .expect("the library is a target");
    library.1.retain(|name| name != &skipped);
    library.2.push(skipped.clone());
    let planned = plan(&targets, &[], 0);
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 1, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    let reason = format!("ignored tests without a registry row ['{LIBRARY}: {skipped}']");
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(false));
    assert_eq!(word(field(&judged, &["reason"])), reason);
    assert!(ended.err.contains(&format!("select-tests: {reason}\n")));
    assert!(
        ended.err.ends_with(&closing(1, [0, 0, 0, 1])),
        "{}",
        ended.err
    );
}

/// Where a test fails, Cargo ends 101 and the judge, told that status, refuses the run as an execution
/// mismatch, its status 4. The tool ends with the suite's status, and the judge's line names the target.
#[test]
fn one_failing_test_ends_with_the_suite_s_status() {
    let case = Case::new();
    let failed = control();
    let planned = plan(&workspace(committed()), &[failed.as_str()], 101);
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 101, "{}", ended.err);
    let reason = format!("{LIBRARY} failed 1 tests");
    assert_eq!(
        word(field(&report(&planned, &ended.out), &["reason"])),
        reason
    );
    assert!(ended.err.contains(&format!("select-tests: {reason}\n")));
    assert!(
        ended.err.ends_with(&closing(101, [101, 0, 0, 4])),
        "{}",
        ended.err
    );
}

/// A suite whose every line passes and whose status is 101 is refused by the judge for that status alone.
#[test]
fn the_judge_is_told_the_suite_s_status() {
    let case = Case::new();
    let planned = plan(&workspace(committed()), &[], 101);
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 101, "{}", ended.err);
    assert_eq!(
        word(field(&report(&planned, &ended.out), &["reason"])),
        "the run exited 101"
    );
    assert!(
        ended.err.ends_with(&closing(101, [101, 0, 0, 4])),
        "{}",
        ended.err
    );
}

/// A suite that SIGKILL ended has the status a shell gives it, 137, for the judge and for the tool.
#[test]
fn a_suite_that_a_signal_ended_ends_the_tool_with_128_and_the_signal() {
    let case = Case::new();
    let mut planned = passing();
    planned.suite.signal = Some(libc::SIGKILL);
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 137, "{}", ended.err);
    assert_eq!(
        word(field(&report(&planned, &ended.out), &["reason"])),
        "the run exited 137"
    );
    assert!(
        ended.err.ends_with(&closing(137, [137, 0, 0, 4])),
        "{}",
        ended.err
    );
}

/// A listing cut short ahead of its last footer is a tool failure to the judge, its status 2, and the tool
/// ends with it though the suite passed.
#[test]
fn a_listing_the_judge_cannot_read_ends_with_the_judge_s_status() {
    let case = Case::new();
    let mut planned = passing();
    let targets = workspace(committed());
    let target = &targets.last().expect("the workspace holds a target").0;
    let cut = planned
        .list
        .chunks
        .last_mut()
        .expect("the listing holds a chunk");
    let kept = cut
        .text
        .rsplitn(4, '\n')
        .last()
        .expect("the chunk holds lines")
        .to_owned();
    cut.text = kept;
    assert!(!cut.text.contains("benchmarks"));
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 2, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    let reason = format!("--list lacks the test count footer for {target}");
    assert_eq!(word(field(&judged, &["verdict"])), "tool failure");
    assert_eq!(word(field(&judged, &["reason"])), reason);
    assert!(ended.err.contains(&format!("select-tests: {reason}\n")));
    assert!(
        ended.err.ends_with(&closing(2, [0, 0, 0, 2])),
        "{}",
        ended.err
    );
}

/// A listing command that fails is no listing, whatever it printed: where each listing is whole, so that
/// the judge credits the run, and one of the two commands ends nonzero, the tool ends with that status and
/// standard error holds what the command printed.
#[test]
fn a_listing_that_ends_nonzero_ends_the_tool_with_its_status_behind_its_text() {
    for (step, status, statuses) in [("list", 7, [0, 7, 0, 0]), ("ignored", 9, [0, 0, 9, 0])] {
        let case = Case::new();
        let mut planned = passing();
        let failing = if step == "list" {
            &mut planned.list
        } else {
            &mut planned.ignored
        };
        failing.exit = status;
        failing
            .chunks
            .push(err(format!("error: the stand-in {step} failed\n")));
        let printed = failing.printed();
        let ended = case.judged(&planned, &[]);
        assert_eq!(ended.code, status, "{step}: {}", ended.err);
        assert_eq!(
            field(&report(&planned, &ended.out), &["credited"]),
            &Value::Bool(true),
            "{step}"
        );
        assert!(ended.err.starts_with(&printed), "{step}");
        assert!(
            ended.err.ends_with(&closing(status, statuses)),
            "{step}: {}",
            ended.err
        );
    }
}

/// A test filter that the caller gives ahead of `--` goes to the suite and to both listings, so the
/// listings lack the tests it leaves out as the run does. The judge refuses the run all the same: the
/// summary of each target counts the tests the filter left out, and the ordinary judgment takes no count
/// but 0. Here the filter leaves out one test of the last target, which no listing names and whose
/// summary counts it.
#[test]
fn a_test_filter_ahead_of_the_separator_ends_with_the_judge_s_refusal() {
    let case = Case::new();
    let mut planned = passing();
    let targets = workspace(committed());
    let target = &targets.last().expect("the workspace holds a target").0;
    let summary = planned
        .suite
        .chunks
        .last_mut()
        .expect("the suite holds a chunk");
    assert_eq!(summary.text.matches("; 0 filtered out;").count(), 1);
    summary.text = summary
        .text
        .replace("; 0 filtered out;", "; 1 filtered out;");
    let ended = case.judged(&planned, &["a_filter"]);
    assert_eq!(ended.code, 4, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    let reason = format!("{target} filtered out 1 tests");
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(false));
    assert_eq!(word(field(&judged, &["reason"])), reason);
    assert!(ended.err.contains(&format!("select-tests: {reason}\n")));
    assert!(
        ended.err.ends_with(&closing(4, [0, 0, 0, 4])),
        "{}",
        ended.err
    );
    let argv: Vec<Vec<&str>> = ended.calls().into_iter().map(|(_, argv, _)| argv).collect();
    assert_eq!(
        argv,
        [
            vec!["test", "--workspace", "--no-fail-fast", "a_filter"],
            vec!["test", "--workspace", "a_filter", "--", "--list"],
            vec![
                "test",
                "--workspace",
                "a_filter",
                "--",
                "--list",
                "--ignored"
            ],
        ]
    );
}

/// The caller reads what the suite has printed while the suite still runs: the stand-in suite prints its
/// first target's header and waits for a file this case makes once it has read that header from the tool.
/// A tool that printed nothing until the suite ended would leave the stand-in suite to end 97 unreleased.
#[test]
fn the_suite_s_text_is_printed_while_the_suite_runs() {
    let case = Case::new();
    let mut planned = passing();
    let released = case.dir.join("released");
    planned.suite.release = Some(released.clone());
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let (first, reader) = first_line(reader);
    assert_eq!(first, planned.suite.chunks[0].text);
    File::create(&released).expect("the release is made");
    let (rest, errors) = drained(
        reader,
        started.stderr.take().expect("standard error is a pipe"),
    );
    assert_eq!(ends(&mut started, "the release"), 0, "{errors}");
    assert_eq!(
        field(&report(&planned, &(first + &rest)), &["credited"]),
        &Value::Bool(true)
    );
    assert_eq!(
        fs::read_dir(case.dir.join("tmp"))
            .expect("the tool's TMPDIR is listed")
            .count(),
        0
    );
}

/// On SIGTERM, SIGINT or SIGHUP the tool sends the signal once to the Cargo it runs, waits for it, starts
/// no listing, removes its files and ends 128 plus the signal. The stand-in suite records each signal it
/// gets and ends 0 half a second after one, where it would run ten minutes: it got one, and the process
/// that was it is gone when the tool ends, so the tool waited for it.
#[test]
fn a_stop_signal_reaches_the_running_suite_once_and_leaves_no_file() {
    for (number, name) in [
        (libc::SIGTERM, "TERM"),
        (libc::SIGINT, "INT"),
        (libc::SIGHUP, "HUP"),
    ] {
        let case = Case::new();
        let mut planned = passing();
        planned.suite.sleep = Some(LONG);
        planned.suite.trap = true;
        let mut started = case.start(&planned, &[]);
        let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
        let (first, reader) = first_line(reader);
        assert_eq!(first, planned.suite.chunks[0].text, "{name}");
        let (suite, _) = case.suite_call();
        assert!(signal(started.id(), number), "{name}");
        let code = ends(&mut started, name);
        assert!(gone(suite), "{name}");
        let err = rest(started.stderr.take().expect("standard error is a pipe"));
        assert_eq!((code, rest(reader).as_str()), (128 + number, ""), "{err}");
        assert_eq!(err, stopped(number));
        assert_eq!(
            steps(&case.checked()),
            ["suite".to_owned(), format!("signal {name}")]
        );
    }
}

/// The tool keeps a stop signal ignored that it inherits ignored, as the crate's `install_handlers` does,
/// and the suite it starts inherits the same. Started with SIGINT ignored, the tool here gets SIGINT and,
/// once that signal no longer stands pending for it, SIGTERM. It ends 128 plus SIGTERM's number behind
/// SIGTERM's line, and the stand-in suite records SIGTERM alone. The kernel drops an ignored signal where
/// it is sent. A tool that handled the inherited SIGINT would take it ahead of the SIGTERM, record it as
/// the stop and end 128 plus SIGINT's number. The case sends the two apart, with a pause of three of the
/// tool's ticks between them, because a process that takes two pending signals at once runs the handler
/// of the higher number first: the pause gives a handler of SIGINT its time to run, and a tool that
/// ignores the signal passes with or without it.
#[test]
fn a_stop_signal_that_the_tool_inherits_ignored_stays_ignored() {
    let case = Case::new();
    let mut planned = passing();
    planned.suite.sleep = Some(LONG);
    planned.suite.trap = true;
    let mut started = case.start_after(&planned, Stdio::piped(), ignore_sigint);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let (first, reader) = first_line(reader);
    assert_eq!(first, planned.suite.chunks[0].text);
    let (suite, _) = case.suite_call();
    assert!(signal(started.id(), libc::SIGINT));
    until(
        || (!pending(started.id(), libc::SIGINT)).then_some(()),
        "SIGINT stayed pending for the tool",
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(signal(started.id(), libc::SIGTERM));
    let code = ends(&mut started, "TERM behind an ignored INT");
    assert!(gone(suite));
    let err = rest(started.stderr.take().expect("standard error is a pipe"));
    assert_eq!(
        (code, rest(reader).as_str()),
        (128 + libc::SIGTERM, ""),
        "{err}"
    );
    assert_eq!(err, stopped(libc::SIGTERM));
    assert_eq!(steps(&case.checked()), ["suite", "signal TERM"]);
}

/// A caller that has stopped reading leaves the tool with a full pipe on standard output, and a stop
/// signal then still reaches the suite once and ends the tool 128 plus the signal, with no file left. This
/// case reads nothing and sends a stop signal once the pipe holds all it can and the tool has more of the
/// suite's text to write. Each form sends a signal of its own, and the stand-in suite records the one it
/// got: the tool sends on the signal that came. In the first two forms the stand-in suite prints four
/// times the pipe's size at once. In the third it prints the pipe's size, then one line more once the pipe
/// is full, and the case sends the signal when the tool's position on the suite's file stands behind that
/// line: the tool has read the line and has a write to start that could move nothing. Where standard error
/// is a pipe of its own the tool's line stands there; where both streams are the one full pipe the tool
/// ends without it. The pipe is this case's own, made ahead of the plan, so the size the plan fills is the
/// size of the pipe the tool writes: a host gives a pipe 64 KiB or, past its user's limit, 8 KiB.
#[test]
fn a_stop_signal_reaches_the_suite_while_nobody_reads_what_the_tool_prints() {
    for (form, one_pipe, flood, number, name) in [
        ("two pipes", false, true, libc::SIGTERM, "TERM"),
        ("one pipe", true, true, libc::SIGINT, "INT"),
        (
            "a pipe filled to its size",
            false,
            false,
            libc::SIGHUP,
            "HUP",
        ),
    ] {
        let case = Case::new();
        let released = case.dir.join("released");
        let (output, write) = pipe();
        let size = pipe_size(&output);
        let mut first = "the suite prints a line that nobody reads\n".repeat(size);
        first.truncate(if flood { 4 * size } else { size });
        let more = "one line more\n";
        let mut planned = passing();
        planned.suite.sleep = Some(LONG);
        planned.suite.trap = true;
        if flood {
            planned.suite.chunks.insert(0, out(first.clone()));
        } else {
            planned.suite.chunks.insert(0, out(more.to_owned()));
            planned.suite.chunks.insert(0, out(first.clone()));
            planned.suite.release = Some(released.clone());
            planned.suite.sleep_behind = 1;
        }
        let (errors, second) = if one_pipe {
            let second = write
                .try_clone()
                .expect("the pipe's write end is duplicated");
            (None, second)
        } else {
            let (errors, second) = pipe();
            (Some(errors), second)
        };
        let mut started = case.start_on(&planned, write, second);
        assert_eq!(pipe_size(&output), size, "{form}");
        until(
            || (unread(&output) == size).then_some(()),
            "the pipe did not fill",
        );
        let (suite, file) = case.suite_call();
        if !flood {
            File::create(&released).expect("the release is made");
            let behind = u64::try_from(size + more.len()).expect("a file position");
            until(
                || (position(started.id(), &file) == Some(behind)).then_some(()),
                "the tool did not read the released line",
            );
        }
        assert!(signal(started.id(), number), "{form}");
        let code = ends(&mut started, &format!("{name} under a full pipe"));
        assert!(gone(suite), "{form}");
        let err = errors.map(rest);
        assert_eq!(code, 128 + number, "{form}: {err:?}");
        let held = rest(output);
        assert_eq!(held.len(), size, "{form}");
        assert!(held == first[..size], "{form}");
        assert_eq!(err, (!one_pipe).then(|| stopped(number)), "{form}");
        assert_eq!(
            steps(&case.checked()),
            ["suite".to_owned(), format!("signal {name}")],
            "{form}"
        );
    }
}

/// A write to a stream that the caller has closed fails, and the tool then ends the suite it runs before
/// it ends itself: it sends SIGTERM once, waits, removes its files and ends 1 behind the error's line.
/// This case reads the suite's first line, closes its end of standard output and lets the stand-in suite
/// print its next chunk, which the tool cannot write. The stand-in suite would run ten minutes more; the
/// process that was it is gone when the tool ends.
#[test]
fn a_caller_that_closes_standard_output_does_not_leave_the_suite_running() {
    let case = Case::new();
    let released = case.dir.join("released");
    let mut planned = passing();
    planned.suite.release = Some(released.clone());
    planned.suite.sleep = Some(LONG);
    planned.suite.sleep_behind = 1;
    planned.suite.trap = true;
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let (first, reader) = first_line(reader);
    assert_eq!(first, planned.suite.chunks[0].text);
    let (suite, _) = case.suite_call();
    drop(reader);
    File::create(&released).expect("the release is made");
    let code = ends(&mut started, "a closed standard output");
    assert!(gone(suite));
    let err = rest(started.stderr.take().expect("standard error is a pipe"));
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        err,
        "suite-with-selection: cannot write to descriptor 1: Broken pipe (os error 32)\n"
    );
    assert_eq!(steps(&case.checked()), ["suite", "signal TERM"]);
}

/// A standard output that is opened for reading alone takes no write, and no poll ever reports it ready:
/// the tool does not wait for it. This case gives the tool the read end of a pipe whose write end the
/// case keeps open. The tool's first write fails, and it ends the suite it runs, removes its directory
/// and ends 1 behind the error's line, where a tool that waited for the stream to take data would run on
/// until a stop signal came.
#[test]
fn a_standard_output_opened_for_reading_alone_ends_the_tool_1_behind_its_first_write() {
    let case = Case::new();
    let (read_end, _write_end) = pipe();
    let (errors, second) = pipe();
    let mut planned = passing();
    planned.suite.sleep = Some(LONG);
    planned.suite.trap = true;
    let mut started = case.start_on(&planned, read_end, second);
    let code = ends(&mut started, "a standard output opened for reading alone");
    let err = rest(errors);
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        err,
        "suite-with-selection: cannot write to descriptor 1: Bad file descriptor (os error 9)\n"
    );
    assert_eq!(steps(&case.checked()), ["suite", "signal TERM"]);
}

/// A stand-in suite that waits for a stop signal ends itself once the tool that started it is gone, so no
/// case ends a process by a number it read from a file: a case sends such a number signal 0 alone. Here
/// the case kills the tool, its own child, while the stand-in suite would run ten minutes, and the process
/// that was the suite ends within the limit of a wait.
#[test]
fn a_stand_in_suite_ends_itself_once_the_tool_is_gone() {
    let case = Case::new();
    let mut planned = passing();
    planned.suite.sleep = Some(LONG);
    planned.suite.trap = true;
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let (first, _reader) = first_line(reader);
    assert_eq!(first, planned.suite.chunks[0].text);
    let (suite, _) = case.suite_call();
    assert!(!gone(suite));
    started.kill().expect("the tool is killed");
    finished(&mut started, "the killed tool did not end");
    until(
        || gone(suite).then_some(()),
        "the stand-in suite did not end behind the tool",
    );
    assert_eq!(steps(&case.records()), ["suite"]);
}

/// The tool reads the suite's file a piece at a time, so its memory does not follow what the suite prints.
/// The stand-in suite prints its first line and, once this case has read that line from the tool, a burst
/// of 16 MiB. The case reads nothing until the suite's file holds the burst, then all of it. The tool's
/// peak resident memory, `VmHWM` of `/proc/PID/status`, has then grown by less than a quarter of the
/// burst; a second reading below the first counts as no growth. A tool that read the unread rest of the file whole would have held half the burst or more at
/// once: what it had read when the pipe filled, or the rest.
#[test]
fn the_tool_holds_a_piece_of_the_suite_s_text_and_not_all_that_is_unread() {
    let case = Case::new();
    let released = case.dir.join("released");
    let mut block = "the suite prints a burst\n".repeat(4096);
    block.truncate(1 << 16);
    let times = 1 << 8;
    let burst = block.len() * times;
    let mut planned = passing();
    let first = planned.suite.chunks[0].text.clone();
    planned.suite.chunks.insert(
        1,
        Chunk {
            err: false,
            text: block,
            times,
        },
    );
    planned.suite.release = Some(released.clone());
    planned.suite.sleep = Some(LONG);
    planned.suite.sleep_behind = 1;
    planned.suite.trap = true;
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let (line, mut reader) = first_line(reader);
    assert_eq!(line, first);
    assert!(reader.buffer().is_empty());
    let (_, file) = case.suite_call();
    let before = peak(started.id());
    File::create(&released).expect("the release is made");
    let whole = u64::try_from(first.len() + burst).expect("a file size");
    until(
        || (fs::metadata(&file).ok()?.len() == whole).then_some(()),
        "the suite's file does not hold the burst",
    );
    let mut left = burst;
    let mut piece = vec![0; 1 << 20];
    while left > 0 {
        until(
            || (unread(reader.get_ref()) > 0).then_some(()),
            "the tool wrote no more of the burst",
        );
        let most = left.min(piece.len());
        left -= reader
            .get_mut()
            .read(&mut piece[..most])
            .expect("the burst is read");
    }
    let grown = peak(started.id()).saturating_sub(before);
    let quarter = u64::try_from(burst / 4).expect("a count of bytes");
    assert!(
        grown < quarter,
        "the tool's peak resident memory grew by {grown} bytes"
    );
    assert!(signal(started.id(), libc::SIGTERM));
    let code = ends(&mut started, "SIGTERM");
    let err = rest(started.stderr.take().expect("standard error is a pipe"));
    assert_eq!(
        (code, rest(reader).as_str()),
        (128 + libc::SIGTERM, ""),
        "{err}"
    );
    assert_eq!(err, stopped(libc::SIGTERM));
    case.checked();
}

/// Sets the modification time of the directory `path` to one second behind the epoch and returns that
/// time. An entry that is made in the directory or removed from it moves the time to the present, so a
/// directory that still reads this time has had no entry made in it.
fn aged(path: &Path) -> SystemTime {
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    File::open(path)
        .expect("the directory opens")
        .set_modified(old)
        .expect("the directory's time is set");
    old
}

/// The modification time of the directory `path`.
fn modified(path: &Path) -> SystemTime {
    fs::metadata(path)
        .and_then(|found| found.modified())
        .expect("the directory's time is read")
}

/// The bytes of the soft file size limit the tool runs under in the case of that limit.
const FILE_LIMIT: u64 = 1 << 16;

/// Sets the disposition of the signal `number` to `action` in the process that calls it.
fn dispose(number: i32, action: libc::sighandler_t) -> io::Result<()> {
    // SAFETY: `signal` takes two integers and changes one disposition of the calling process.
    if unsafe { libc::signal(number, action) } == libc::SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Sets SIGINT, SIGTERM and SIGHUP to their default actions in the process that calls it. Every case
/// starts the tool behind this: the tool keeps a stop signal ignored that it inherits ignored, and a test
/// runner started in the background or under `nohup` hands its children SIGINT or SIGHUP ignored.
fn default_stop_signals() -> io::Result<()> {
    [libc::SIGINT, libc::SIGTERM, libc::SIGHUP]
        .into_iter()
        .try_for_each(|number| dispose(number, libc::SIG_DFL))
}

/// Ignores SIGCHLD in the process that calls it.
fn ignore_sigchld() -> io::Result<()> {
    dispose(libc::SIGCHLD, libc::SIG_IGN)
}

/// Ignores SIGINT in the process that calls it.
fn ignore_sigint() -> io::Result<()> {
    dispose(libc::SIGINT, libc::SIG_IGN)
}

/// Sets the soft file size limit of the process that calls it to [`FILE_LIMIT`] bytes and keeps its hard
/// limit, with SIGXFSZ at its default action and unblocked: a write past the limit then ends a process
/// that does not catch the signal, whatever disposition and mask the test runner inherited.
fn limit_file_size() -> io::Result<()> {
    dispose(libc::SIGXFSZ, libc::SIG_DFL)?;
    let mut set = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigemptyset` initializes the set that `set` names, `sigaddset` adds one signal to that
    // initialized set, and `sigprocmask` reads it; a null old set makes it write nothing back.
    let unblocked = unsafe {
        libc::sigemptyset(set.as_mut_ptr());
        libc::sigaddset(set.as_mut_ptr(), libc::SIGXFSZ);
        libc::sigprocmask(libc::SIG_UNBLOCK, set.as_ptr(), std::ptr::null_mut())
    };
    if unblocked != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which names `limit`.
    if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    limit.rlim_cur = FILE_LIMIT;
    // SAFETY: `setrlimit` reads one initialized `rlimit` through the pointer.
    if unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The tool makes its work directory only under a parent in which its own user and root alone can rename
/// an entry: the parent's owner is the tool's user or root, and a parent that its group or other users
/// can write is sticky. The rows hold the judgment for each kind of parent. Under a `TMPDIR` of mode 777
/// the tool then ends 1 with its one line, makes no directory and starts no command, and under the same
/// directory with the sticky bit it runs the suite and the judge credits the run. That no directory was
/// made is read from the parent's modification time, which the case sets ahead of the run and which an
/// entry made there would move; that no command started is read from the stand-in Cargo's record, the
/// suite being the first command the tool starts.
#[test]
fn the_tool_refuses_a_parent_of_its_work_directory_that_another_user_can_rename_in() {
    for (owner, mode, user, passes) in [
        (1000, 0o040_700, 1000, true),
        (1000, 0o040_755, 1000, true),
        (0, 0o040_755, 1000, true),
        (0, 0o041_777, 1000, true),
        (1000, 0o041_777, 1000, true),
        (1000, 0o040_777, 1000, false),
        (1000, 0o040_770, 1000, false),
        (1000, 0o040_702, 1000, false),
        (0, 0o040_777, 1000, false),
        (1001, 0o040_700, 1000, false),
        (1001, 0o041_777, 1000, false),
        (0, 0o040_700, 0, true),
        (1000, 0o040_700, 0, false),
    ] {
        assert_eq!(
            refused(owner, mode, user).is_none(),
            passes,
            "{owner} {mode:o} {user}"
        );
    }
    let case = Case::new();
    let planned = passing();
    let parent = case.dir.join("tmp");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o777))
        .expect("the parent's mode is set");
    let old = aged(&parent);
    let ended = case.judged(&planned, &[]);
    assert_eq!(
        modified(&parent),
        old,
        "the tool made an entry in its parent"
    );
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{}", ended.err);
    assert_eq!(
        ended.err,
        format!(
            "suite-with-selection: the work directory's parent {} can be written by its group or by other \
             users and is not sticky, so another user can rename the tool's directory there; name another \
             directory in TMPDIR\n",
            parent.display()
        )
    );
    assert_eq!(ended.records, []);
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o1777))
        .expect("the parent's mode is set");
    let ended = case.judged(&planned, &[]);
    assert_ne!(modified(&parent), old, "a run's directory moves the time");
    assert_eq!(ended.code, 0, "{}", ended.err);
    assert_eq!(
        field(&report(&planned, &ended.out), &["credited"]),
        &Value::Bool(true)
    );
}

/// Started with SIGCHLD ignored, the tool ends 1 with the crate's refusal, makes no directory and starts
/// no command: under that disposition the kernel reaps each child, so no wait reads a child's exit. The
/// parent's modification time, set ahead of the run, shows that no entry was made there, and the
/// stand-in Cargo's empty record that the suite, the tool's first command, did not start.
#[test]
fn a_start_with_sigchld_ignored_is_refused_before_any_command() {
    let case = Case::new();
    let parent = case.dir.join("tmp");
    let old = aged(&parent);
    let started = case.start_after(&passing(), Stdio::piped(), ignore_sigchld);
    let (code, out, err) = streams(started);
    assert_eq!(
        modified(&parent),
        old,
        "the tool made an entry in its parent"
    );
    assert_eq!((code, out.as_str()), (1, ""), "{err}");
    assert_eq!(
        err,
        "suite-with-selection: SIGCHLD is ignored, so the child's exit cannot be read\n"
    );
    assert_eq!(case.checked(), []);
}

/// A write past the caller's soft file size limit is a write that fails: the tool ends the suite it runs,
/// removes its directory and ends 1 behind the error's line. Standard output is a file ten bytes short of
/// the limit, so the tool's copy of the suite's first line moves ten bytes and then none. The tool
/// catches SIGXFSZ, whose default action would end it there with its directory left and the suite
/// running.
#[test]
fn a_write_past_the_file_size_limit_ends_the_tool_1_with_its_directory_removed() {
    let case = Case::new();
    let log = case.dir.join("log");
    let room = 10;
    let held = usize::try_from(FILE_LIMIT).expect("a count of bytes") - room;
    fs::write(&log, vec![b'.'; held]).expect("the log is filled");
    let mut planned = passing();
    planned.suite.sleep = Some(LONG);
    planned.suite.trap = true;
    assert!(planned.suite.chunks[0].text.len() > room);
    let out = OpenOptions::new()
        .append(true)
        .open(&log)
        .expect("the log opens");
    let mut started = case.start_after(&planned, Stdio::from(out), limit_file_size);
    let code = ends(&mut started, "a write past the file size limit");
    let err = rest(started.stderr.take().expect("standard error is a pipe"));
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        err,
        "suite-with-selection: cannot write to descriptor 1: File too large (os error 27)\n"
    );
    assert_eq!(
        fs::metadata(&log).expect("the log is read").len(),
        FILE_LIMIT
    );
    assert_eq!(steps(&case.checked()), ["suite", "signal TERM"]);
}

/// A work directory that the tool cannot remove ends the tool 1 behind a line that names the directory
/// and the error, whatever the four statuses were. The stand-in suite leaves a directory of mode 000 with
/// one file beside the suite's file, which the tool's user cannot empty; root can, so the case judges
/// nothing where root runs it. The case's directory opens `held` again where it is dropped, on a pass
/// and on a failure alike, so the case leaves nothing.
#[test]
fn a_work_directory_that_cannot_be_removed_ends_the_tool_1_with_its_line() {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root removes a directory of mode 000, so the removal does not fail");
        return;
    }
    let case = Case::new();
    let mut planned = passing();
    planned.suite.spoil = true;
    let (code, out, err) = streams(case.start(&planned, &[]));
    let left: Vec<PathBuf> = fs::read_dir(case.dir.join("tmp"))
        .expect("the tool's TMPDIR is listed")
        .map(|entry| entry.expect("an entry is read").path())
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        field(&report(&planned, &out), &["credited"]),
        &Value::Bool(true)
    );
    let lines: Vec<&str> = err.split_inclusive('\n').collect();
    let last = lines.last().copied().unwrap_or_default();
    assert_eq!(
        lines.get(lines.len().wrapping_sub(2)).copied(),
        Some(closing(0, [0; 4]).as_str())
    );
    assert!(
        last.starts_with(&format!(
            "suite-with-selection: cannot remove the work directory {}: ",
            left[0].display()
        )),
        "{last}"
    );
    assert!(last.ends_with("(os error 13)\n"), "{last}");
}
