#![cfg(target_os = "linux")]
//! These cases exercise `suite-with-selection` with stand-ins for Cargo and `uname` and the selection judge.
//!
//! Each case runs the tool as a caller does, in a directory of its own, with two stand-in programs ahead
//! of the real ones on `PATH` and a `TMPDIR` of its own. The stand-in `uname` prints `aarch64`, so the
//! judge is asked for an aarch64 build on any host. The stand-in Cargo reads a plan with one step for each
//! call of a run: the build step's two calls, the calls of the three streams and the two calls of each
//! listing, with what each prints on each stream and how it ends. It prints as Cargo does, the target
//! headers on standard error and the rest on standard output, puts what a test program writes to standard
//! error in the `.err` file beside the call's own file where the call holds a runner word, and records each call: its arguments, its target
//! directory, its working directory and the file its two streams are.
//!
//! The plan of a passing run is derived from the inventory as the judge loads it: every declared target
//! with its required controls less those of the modules the inventory declares unbuilt for aarch64, a case
//! of each required module and the target's registered ignores, so a case that ends 0 holds a run the
//! judge credits, and a refusal carries the judge's own line. A target stands in the call that runs it:
//! the three targets of `kestrike-tools` in the calls of the first two streams, and every other in the
//! last stream's `--tests` call or, a doc-test target, in its `--doc` call.
//!
//! [`loaded`] runs `select-tests inventory` for `top` and parses the declared inventory it prints.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};

use kestrike_tools::json::{Object, Value, line, parse};
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;
use kestrike_tools::tools::suite_with_selection::refused;

use crate::chaos_receipt_replay::streams::{
    Asleep, asleep, reopened, sleeps_and_wakes, status_flags,
};
use crate::pre_push_checks::push::{filled, subreaper};
use crate::process_support::{Stat, polls_refused};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const ARCH: &str = "aarch64";
/// The library target whose controls the cases plant a skip and a failure among.
const LIBRARY: &str = "kestrike";
const DOC_PREFIX: &str = "doc:";
/// The time a case waits for an event before it reads the wait as a hang. A case's judgment rests on the
/// event: the limit ends a wait that would not end, on a host however loaded.
const LIMIT: Duration = Duration::from_secs(120);
/// The tool's own marker, which stands in the judged text behind the markers that it carries there.
const FOUND: &str = "\n##[error]suite-with-selection: by a line of its standard error, a test program \
                     was canceled or timed out\n";
/// The seconds a stand-in suite that waits for a stop signal would run on, longer than a case waits for
/// anything. It ends itself sooner once the tool that started it is gone.
const LONG: u32 = 600;

/// The stand-in Cargo. It names the step of its call by the call's words: `build`, `list` or `ignored` with
/// `-tools` or `-others` for a call of the build step or of a listing, by `--no-run`, `--list`, `--ignored`
/// and `--workspace`; and for a call of a stream `tools` (`--test`), `library`, `library-doc`, `others`
/// (`--workspace`) or `others-doc` (`--workspace` with `--doc`). Its plan is a directory `STAND_IN_PLAN`
/// with one directory for each step: the chunks it prints, in the order of their names, each `NNNN.times`
/// times; its exit status in `exit`; and, where the step has them, the files below. A chunk `NNNN.out` goes
/// to standard output and `NNNN.err` to standard error, as Cargo's own lines do. A chunk `NNNN.program` is
/// what a test program writes to standard error: where the call holds a runner word, the stand-in appends
/// it to the stream's standard-error file, as a program started through that runner would, and else it
/// writes it to its own standard error, which a program that Cargo starts directly inherits. The
/// stand-in takes that file as the one that stands beside its two streams' file under the stream's name
/// with `.err`, and reads no path from the word: the cases hold the word's file to that path. The file
/// stands as a regular file with one name and no link, as the runner's entry asks, or the step ends 96
/// at such a chunk with nothing made or written; the stand-in looks at the name and then appends by
/// the name, a second lookup that the entry does not make.
///
/// The files of a step: `signal` (a signal it sends itself in place of its exit), `trap` (it records each
/// stop signal and ends 0 half a second after the first), `after` (a path it waits for ahead of its first
/// chunk, with its traps standing), `ready` (a path it makes behind its first chunk),
/// `release` (a path it waits for behind its first chunk), `keep` (a path to which it
/// copies, ahead of its first chunk, the file `run.txt` that stands beside its two streams' file, the
/// text the tool hands the judge), `appended` (a text that it appends behind its last chunk to its two
/// streams' file, through an open of its own), `ends` (a path it makes behind that), `sleep` (seconds it
/// sleeps behind the chunk `sleep_behind`), `spoil` (it makes a directory `held` of mode 000 with one
/// file beside its two streams' file, which its user cannot remove), `link` with `linked` (it makes,
/// beside its two streams' file, a symbolic link of the name in `link` to the path in `linked`),
/// `outlast` (a stop signal's name: with `trap`, it ends 0 once it has recorded that signal, and no
/// sooner for another), `leave` (a path: in the wait behind a chunk it ends 0 once the path stands,
/// whatever signals it has recorded), and `late` with `late_text` and `late_done` (it leaves behind a
/// process that
/// holds its standard output, waits for the path in `late`, writes the text of `late_text` there and
/// makes the path in `late_done`). A wait for a path ends 97 after
/// the limit, the wait of the process left behind among them, which then writes no text and makes
/// no path. A step that
/// waits ends 98 once the process that started it is gone, so no case has a process to end by its number.
/// Each wait runs builtins and `sleep` alone: bash runs the trap of a SIGINT that arrives while it waits
/// for `sleep`, and drops one that arrives while it waits for a command substitution.
///
/// It records each call in `STAND_IN_CALLS`: a line with its process id, its step, its target directory,
/// the files its two streams are and its working directory, then a line for each argument, and a line
/// for each stop signal it
/// traps. Every line holds the process id, so the lines of calls that run side by side are told apart.
const STAND_IN_CARGO: &str = r#"#!/bin/bash
plan=$STAND_IN_PLAN
kind=run; workspace=; test=; doc=; runner=
for argument in "$@"; do
  case $argument in
    --workspace) workspace=1;;
    --no-run) kind=build;;
    --list) kind=list;;
    --ignored) kind=ignored;;
    --test) test=1;;
    --doc) doc=1;;
    target.*.runner=*) runner=1;;
  esac
done
if [ "$kind" = run ]; then
  if [ -n "$workspace" ]; then step=others; elif [ -n "$test" ]; then step=tools; else step=library; fi
  [ -n "$doc" ] && step=$step-doc
elif [ -n "$workspace" ]; then step=$kind-others
else step=$kind-tools
fi
first_stream=$(readlink /proc/$$/fd/1)
second_stream=$(readlink /proc/$$/fd/2)
if [ -e "$plan/$step/spoil" ]; then
  held=${first_stream%/*}/held
  mkdir "$held" && : > "$held/file" && chmod 000 "$held"
fi
if [ -e "$plan/$step/link" ]; then
  ln -s "$(cat "$plan/$step/linked")" "${first_stream%/*}/$(cat "$plan/$step/link")"
fi
{
  printf 'call\t%s\t%s\t%s\t%s\t%s\t%s\n' "$$" "$step" "${CARGO_TARGET_DIR-}" "$first_stream" "$second_stream" "$(pwd -P)"
  for argument in "$@"; do printf 'arg\t%s\t%s\n' "$$" "$argument"; done
} >> "$STAND_IN_CALLS"
parent() { local _; read -r _ _ _ seen _ < /proc/$$/stat; }
parent
started_by=$seen
awaited() {
  local end=$((SECONDS + STAND_IN_LIMIT))
  until [ -e "$1" ]; do
    [ "$SECONDS" -gt "$end" ] && exit 97
    parent
    [ "$seen" = "$started_by" ] || exit 98
    sleep 0.01
  done
}
sleep=; [ -e "$plan/$step/sleep" ] && sleep=$(cat "$plan/$step/sleep")
sleep_behind=0; [ -e "$plan/$step/sleep_behind" ] && sleep_behind=$(cat "$plan/$step/sleep_behind")
ready=; [ -e "$plan/$step/ready" ] && ready=$(cat "$plan/$step/ready")
after=; [ -e "$plan/$step/after" ] && after=$(cat "$plan/$step/after")
release=; [ -e "$plan/$step/release" ] && release=$(cat "$plan/$step/release")
ends=; [ -e "$plan/$step/ends" ] && ends=$(cat "$plan/$step/ends")
keep=; [ -e "$plan/$step/keep" ] && keep=$(cat "$plan/$step/keep")
outlast=; [ -e "$plan/$step/outlast" ] && outlast=$(cat "$plan/$step/outlast")
leave=; [ -e "$plan/$step/leave" ] && leave=$(cat "$plan/$step/leave")
first=; outlasted=
if [ -e "$plan/$step/trap" ]; then
  for name in TERM INT HUP; do
    trap "printf 'signal\t%s\t%s\n' $$ $name >> \"\$STAND_IN_CALLS\"; [ -n \"\$first\" ] || first=\${EPOCHREALTIME/[.,]/}; [ $name = \"\$outlast\" ] && outlasted=1" "$name"
  done
fi
[ -n "$after" ] && awaited "$after"
[ -n "$keep" ] && cat "${first_stream%/*}/run.txt" > "$keep"
number=0
for chunk in $(ls "$plan/$step/chunks" | grep -v '\.times$' | sort); do
  path=$plan/$step/chunks/$chunk
  times=1; [ -e "${path%.*}.times" ] && times=$(cat "${path%.*}.times")
  for ((i = 0; i < times; i++)); do
    case $chunk in
      *.err) cat "$path" >&2;;
      *.program) if [ -z "$runner" ]; then cat "$path" >&2; else
          errors=${first_stream%.txt}.err
          [ -f "$errors" ] && [ ! -L "$errors" ] && stat -c %h "$errors" | { read -r names; [ "$names" = 1 ]; } || exit 96
          cat "$path" >> "$errors" || exit 96
        fi;;
      *) cat "$path";;
    esac
  done
  [ "$number" = 0 ] && [ -n "$ready" ] && : > "$ready"
  [ "$number" = 0 ] && [ -n "$release" ] && awaited "$release"
  if [ "$number" = "$sleep_behind" ] && [ -n "$sleep" ]; then
    end=$((SECONDS + sleep))
    while [ "$SECONDS" -lt "$end" ]; do
      sleep 0.05
      [ -n "$leave" ] && [ -e "$leave" ] && exit 0
      if [ -n "$outlast" ]; then
        [ -n "$outlasted" ] && exit 0
      elif [ -n "$first" ] && [ $((${EPOCHREALTIME/[.,]/} - first)) -ge 500000 ]; then exit 0; fi
      parent
      [ "$seen" = "$started_by" ] || exit 98
    done
  fi
  number=$((number + 1))
done
[ -e "$plan/$step/appended" ] && cat "$plan/$step/appended" >> "$first_stream"
[ -n "$ends" ] && : > "$ends"
if [ -e "$plan/$step/late" ]; then
  late=$(cat "$plan/$step/late"); late_done=$(cat "$plan/$step/late_done")
  (
    end=$((SECONDS + STAND_IN_LIMIT))
    until [ -e "$late" ]; do [ "$SECONDS" -gt "$end" ] && exit 97; sleep 0.01; done
    cat "$plan/$step/late_text" && : > "$late_done"
  ) &
fi
[ -e "$plan/$step/signal" ] && kill -"$(cat "$plan/$step/signal")" $$
exit "$(cat "$plan/$step/exit")"
"#;

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// Who writes a chunk of a step: Cargo on its standard output, where a test program's standard output
/// stands too; Cargo on its standard error; or a test program on its standard error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Writer {
    Out,
    Err,
    Program,
}

/// One chunk of a step: who writes it, its text, and how often the step prints it.
#[derive(Clone, Debug)]
struct Chunk {
    writer: Writer,
    text: String,
    times: usize,
}

fn chunk(writer: Writer, text: String) -> Chunk {
    Chunk {
        writer,
        text,
        times: 1,
    }
}

fn out(text: String) -> Chunk {
    chunk(Writer::Out, text)
}

fn err(text: String) -> Chunk {
    chunk(Writer::Err, text)
}

/// What the stand-in Cargo does in one step.
#[derive(Clone, Debug, Default)]
struct Step {
    chunks: Vec<Chunk>,
    exit: i32,
    signal: Option<i32>,
    trap: bool,
    ready: Option<PathBuf>,
    after: Option<PathBuf>,
    release: Option<PathBuf>,
    keep: Option<PathBuf>,
    /// What the step appends to its two streams' file through an open of its own.
    appended: Option<&'static str>,
    ends: Option<PathBuf>,
    sleep: Option<u32>,
    sleep_behind: usize,
    spoil: bool,
    /// A name beside the step's file, and the path a symbolic link of that name leads to.
    link: Option<(&'static str, PathBuf)>,
    /// The stop signal that ends the step, where it traps the stop signals.
    outlast: Option<&'static str>,
    /// The path whose standing ends the step in its wait behind a chunk.
    leave: Option<PathBuf>,
    /// The path a process that the step leaves behind waits for, the text it then writes to the
    /// step's standard output, and the path it makes behind the write.
    late: Option<(PathBuf, String, PathBuf)>,
}

impl Step {
    /// What the step's chunks of the writers `writers` hold, in the order it writes them.
    fn text(&self, writers: &[Writer]) -> String {
        self.chunks
            .iter()
            .filter(|chunk| writers.contains(&chunk.writer))
            .map(|chunk| chunk.text.repeat(chunk.times))
            .collect()
    }

    /// What the step prints on Cargo's two streams, in the order it writes them.
    fn printed(&self) -> String {
        self.text(&[Writer::Out, Writer::Err])
    }

    fn write(&self, place: &Path) {
        let chunks = place.join("chunks");
        fs::create_dir_all(&chunks).expect("the step's directory is made");
        for (number, chunk) in self.chunks.iter().enumerate() {
            let stream = match chunk.writer {
                Writer::Out => "out",
                Writer::Err => "err",
                Writer::Program => "program",
            };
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
        if let Some((name, path)) = &self.link {
            put("link", (*name).to_owned());
            put("linked", path.display().to_string());
        }
        if let Some(name) = self.outlast {
            put("outlast", name.to_owned());
        }
        if let Some(text) = self.appended {
            put("appended", text.to_owned());
        }
        if let Some((release, text, done)) = &self.late {
            put("late", release.display().to_string());
            put("late_text", text.clone());
            put("late_done", done.display().to_string());
        }
        for (name, path) in [
            ("ready", &self.ready),
            ("after", &self.after),
            ("release", &self.release),
            ("keep", &self.keep),
            ("ends", &self.ends),
            ("leave", &self.leave),
        ] {
            if let Some(path) = path {
                put(name, path.display().to_string());
            }
        }
        if let Some(sleep) = self.sleep {
            put("sleep", sleep.to_string());
            put("sleep_behind", self.sleep_behind.to_string());
        }
    }
}

/// The steps of the build step's two calls, in their order.
const BUILD: [&str; 2] = ["build-tools", "build-others"];
/// The streams in the table's order: each stream's name and the steps of its calls in their order. A
/// stream's first step has the stream's name.
const STREAMS: [(&str, &[&str]); 3] = [
    ("tools", &["tools"]),
    ("library", &["library", "library-doc"]),
    ("others", &["others", "others-doc"]),
];
/// The steps of the two calls of each listing, in their order.
const LIST: [&str; 2] = ["list-tools", "list-others"];
const IGNORED: [&str; 2] = ["ignored-tools", "ignored-others"];

/// The line the tool writes ahead of what the test programs of the stream `stream` wrote to standard
/// error.
fn marker(stream: &str) -> String {
    format!(
        "suite-with-selection: what the test programs of the stream {stream} wrote to standard error, apart \
         from the judged text:\n"
    )
}

/// The stand-in Cargo's plan: one step for each call of a run, by the step's name.
#[derive(Clone, Debug)]
struct Plan {
    steps: BTreeMap<&'static str, Step>,
}

impl Plan {
    fn of(&self, name: &str) -> &Step {
        self.steps
            .get(name)
            .unwrap_or_else(|| panic!("{name} is a step of the plan"))
    }

    fn step(&mut self, name: &str) -> &mut Step {
        self.steps
            .get_mut(name)
            .unwrap_or_else(|| panic!("{name} is a step of the plan"))
    }

    /// What the steps `names` print on Cargo's two streams, one step's text behind the other's.
    fn text(&self, names: &[&str]) -> String {
        names.iter().map(|name| self.of(name).printed()).collect()
    }

    /// What the tool prints on standard output ahead of the judge's report: the build step's text, then
    /// for each stream in the table's order the text of its calls and, where its test programs wrote to
    /// standard error, the tool's line and what they wrote, ended at a line end. A call's text that ends at
    /// no line feed gets one where a further call or a further stream follows.
    fn printed(&self) -> String {
        let mut printed = self.text(&BUILD);
        for (place, (stream, calls)) in STREAMS.iter().enumerate() {
            for (at, call) in calls.iter().enumerate() {
                let text = self.of(call).printed();
                printed.push_str(&text);
                let last = place + 1 == STREAMS.len() && at + 1 == calls.len();
                if !last && !text.is_empty() && !text.ends_with('\n') {
                    printed.push('\n');
                }
            }
            let apart: String = calls
                .iter()
                .map(|call| self.of(call).text(&[Writer::Program]))
                .collect();
            if !apart.is_empty() {
                if place + 1 == STREAMS.len() && !printed.ends_with('\n') {
                    printed.push('\n');
                }
                printed.push_str(&marker(stream));
                printed.push_str(&apart);
                if !apart.ends_with('\n') {
                    printed.push('\n');
                }
            }
        }
        printed
    }

    /// What the tool has printed once the first chunk of the first stream stands on its standard output:
    /// the build step's text and that chunk.
    fn lead(&self) -> String {
        self.text(&BUILD) + &self.of("tools").chunks[0].text
    }

    /// Holds the run in its streams. The first call of each stream traps the stop signals and waits
    /// [`LONG`] seconds behind its first chunk, and the first stream prints that chunk once the two
    /// others have printed theirs, by marks under `dir`: the row `library` marks its chunk, the row
    /// `others` waits for that mark and marks its own, and the first stream waits for that one. A case
    /// that has read [`Plan::lead`] from the tool therefore has three calls that run, each in the wait
    /// in which it records a stop signal it gets.
    fn held(&mut self, dir: &Path) {
        let [library, others] = ["library", "others"].map(|name| dir.join(format!("ready-{name}")));
        for (stream, _) in STREAMS {
            let step = self.step(stream);
            step.sleep = Some(LONG);
            step.trap = true;
        }
        self.step("library").ready = Some(library.clone());
        self.step("others").after = Some(library);
        self.step("others").ready = Some(others.clone());
        self.step("tools").after = Some(others);
    }

    /// Leaves the build step's two calls nothing to print, so the first text the tool has to write is the
    /// first stream's.
    fn quiet_build(&mut self) {
        for step in BUILD {
            self.step(step).chunks.clear();
        }
    }

    fn write(&self, place: &Path) {
        for (name, step) in &self.steps {
            step.write(&place.join(name));
        }
    }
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

/// `loaded` returns the inventory that `select-tests inventory` prints for `top`.
fn loaded(top: &Path) -> Value {
    let mut command = Command::new(BINARY);
    command.arg(top).args(["select-tests", "inventory"]);
    let (status, printed, errors) = ran(command, "the helper that loads the inventory did not end");
    assert!(status.success(), "the tool loads its inventory: {errors}");
    parse(printed.trim_end()).expect("the declared inventory is JSON")
}

/// # Panics
///
/// `committed` panics where the child fails to start, exits nonzero, prints no JSON, or leaves a
/// wait of `loaded` unanswered past `LIMIT`.
pub(crate) fn committed() -> &'static Value {
    static LOADED: OnceLock<Value> = OnceLock::new();
    LOADED.get_or_init(|| loaded(&tree()))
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

/// The chunks of one call of a listing, `-- --list` or the same with `--ignored`, over `targets`.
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

/// The step of the call that runs the target `target`: the call of the table's row that names it, or
/// the last stream's `--tests` or `--doc` call.
fn runs(target: &str) -> &'static str {
    match target {
        "tools" => "tools",
        "kestrike_tools" => "library",
        "doc:kestrike_tools" => "library-doc",
        doc if doc.starts_with(DOC_PREFIX) => "others-doc",
        _ => "others",
    }
}

/// The targets of `targets` that the calls of the steps `steps` run, in the order of `targets`.
fn run_by(targets: &[Target], steps: &[&str]) -> Vec<Target> {
    targets
        .iter()
        .filter(|(target, _, _)| steps.contains(&runs(target)))
        .cloned()
        .collect()
}

/// The stand-in Cargo's plan for a workspace of `targets`: a build step whose two calls print a line
/// each and end 0, the calls of the streams over the targets each runs, and both listings over the
/// targets of each of the two selections. A stream's call that runs a name of `failed` ends `status`;
/// where `failed` is empty, the last stream's `--doc` call ends `status`, behind a first call that
/// ends 0.
fn plan(targets: &[Target], failed: &[&str], status: i32) -> Plan {
    let step = |chunks| Step {
        chunks,
        ..Step::default()
    };
    let mut steps = BTreeMap::new();
    for (name, program) in BUILD.into_iter().zip(["kestrike_tools", "kestrike"]) {
        let line =
            format!("  Executable unittests src/lib.rs (target/debug/deps/{program}-0123abcd)\n");
        steps.insert(name, step(vec![err(line)]));
    }
    for (_, calls) in STREAMS {
        for call in calls.iter().copied() {
            let run = run_by(targets, &[call]);
            let fails = run
                .iter()
                .flat_map(|(_, runnable, _)| runnable)
                .any(|name| failed.contains(&name.as_str()));
            let mut planned = step(suite(&run, failed));
            if fails || (failed.is_empty() && call == "others-doc") {
                planned.exit = status;
            }
            steps.insert(call, planned);
        }
    }
    let selections = [
        run_by(targets, &["tools", "library", "library-doc"]),
        run_by(targets, &["others", "others-doc"]),
    ];
    for (names, ignored_alone) in [(LIST, false), (IGNORED, true)] {
        for (name, selection) in names.into_iter().zip(&selections) {
            steps.insert(name, step(listing(selection, ignored_alone)));
        }
    }
    Plan { steps }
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

/// Has the build of `targets` ignore the library's test `name`: both listings name it and the run
/// reports it ignored, so a suite that runs `targets` passes and the judge refuses the run.
fn skip(targets: &mut [Target], name: &str) {
    let library = targets
        .iter_mut()
        .find(|(target, _, _)| target == LIBRARY)
        .expect("the library is a target");
    library.1.retain(|runnable| runnable != name);
    library.2.push(name.to_owned());
}

fn closing(code: i32, statuses: [i32; 4]) -> String {
    format!(
        "suite-with-selection: exit {code}: the suite ended {}, the listing {}, the ignored listing {}, the \
         selection judge {}\n",
        statuses[0], statuses[1], statuses[2], statuses[3]
    )
}

/// One call of the stand-in Cargo, or one stop signal that a call of it recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Record {
    Call {
        step: String,
        pid: u32,
        target: String,
        streams: [String; 2],
        directory: String,
        argv: Vec<String>,
    },
    Signal {
        pid: u32,
        name: String,
    },
}

/// A case's directory: the stand-ins in `bin`, the tool's `TMPDIR` in `tmp`, the caller's working
/// directory in `caller`, the plan in `plan` and the stand-in Cargo's record in `calls`.
struct Case {
    dir: PathBuf,
    tmp: PathBuf,
    /// The tools binary the case starts.
    binary: PathBuf,
}

impl Drop for Case {
    /// Removes the case's directory, on a case's pass and on its failure alike: the path that
    /// [`Case::rooted`] made under the resolved scratch root, in whose lineage no other user can
    /// put another directory at a name. A stand-in suite that
    /// spoils the tool's directory leaves a directory `held` of mode 000 there, which this opens first.
    fn drop(&mut self) {
        if let Ok(left) = fs::read_dir(&self.tmp) {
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

impl Tool {
    /// Starts `command`, and refuses to where this process cannot wait for a child: under an ignored
    /// SIGCHLD, or one set with `SA_NOCLDWAIT`, the kernel reaps the child by itself, and the kill of a
    /// drop could then reach another process that has the child's number.
    fn start(command: &mut Command) -> Self {
        let program = command.get_program().to_owned();
        let program = program.display();
        crate::restart::waitable()
            .unwrap_or_else(|reason| panic!("{program} is not started: {reason}"));
        Self(
            command
                .spawn()
                .unwrap_or_else(|error| panic!("{program} does not start: {error}")),
        )
    }
}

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
                Record::Signal { .. } => None,
            })
            .collect()
    }

    /// The tool's work directory, where the stand-in Cargo's calls had their files.
    fn work(&self) -> String {
        let file = self
            .records
            .iter()
            .find_map(|record| match record {
                Record::Call { streams, .. } => Some(Path::new(&streams[0])),
                Record::Signal { .. } => None,
            })
            .expect("the stand-in recorded a call");
        let work = file.parent().expect("the call's file has a directory");
        work.to_str().expect("a UTF-8 path").to_owned()
    }
}

impl Case {
    fn new() -> Self {
        Self::under("tmp")
    }

    /// A case for [`ends_behind_calls`]: this process becomes the subreaper of what it starts, so a call
    /// that the tool leaves behind at its end is this process's child then. The attribute stays with the
    /// process, as cases of other modules set it too, and so does a child that another case adopted. No
    /// case of this file meets one: each asks for a process by the id that its own record gives.
    fn adopting() -> Self {
        subreaper();
        Self::new()
    }

    /// A case whose `TMPDIR` for the tool is the entry `tmp` of the case's directory, under the
    /// repository's scratch root.
    fn under(tmp: impl AsRef<OsStr>) -> Self {
        Self::rooted(crate::scratch_support::scratch_root(), tmp)
            .unwrap_or_else(|refusal| panic!("{refusal}"))
    }

    /// A case under the scratch root `root`, or why none is made there, with nothing made. The
    /// root's links are resolved first, and the case's directory is made under the resolved
    /// path: that is the path the case keeps and that its drop removes with all under it. A
    /// root is refused where the test support's `judgment` refuses its resolved lineage for a
    /// member that another user than this one and root owns or that its group or other users
    /// can write: such a user can put another directory at a name of that lineage,
    /// the case's own among them, between the case's making and its removal, and the removal
    /// would then take a directory that is none of the case's.
    fn rooted(root: &Path, tmp: impl AsRef<OsStr>) -> Result<Self, String> {
        let resolved = root
            .canonicalize()
            .map_err(|error| format!("the scratch root {}: {error}", root.display()))?;
        let resolved = crate::scratch_support::judgment(&resolved).map_err(|refusal| {
            format!(
                "no case is made under the scratch root {}: {refusal}",
                resolved.display()
            )
        })?;
        let dir = make_temp_dir("suite-with-selection-", &resolved)
            .expect("the case's directory is made");
        let tmp = dir.join(tmp.as_ref());
        for made in [&dir.join("bin"), &tmp, &dir.join("caller")] {
            DirBuilder::new()
                .mode(0o700)
                .create(made)
                .expect("the case's directory is made");
        }
        let case = Self {
            dir,
            tmp,
            binary: PathBuf::from(BINARY),
        };
        case.stand_in("cargo", STAND_IN_CARGO);
        case.stand_in("uname", &format!("#!/bin/sh\necho {ARCH}\n"));
        Ok(case)
    }

    fn stand_in(&self, name: &str, text: &str) {
        crate::stand_in::executable(&self.dir.join("bin").join(name), text);
    }

    /// The stand-in Cargo's records, none where it recorded no call and so made no record file. A
    /// record file that cannot be read, or that holds another text than the stand-in writes, fails
    /// the case: it is no sign that no call started.
    fn records(&self) -> Vec<Record> {
        let text = match fs::read(self.dir.join("calls")) {
            Ok(bytes) => String::from_utf8(bytes).expect("the stand-in's record is UTF-8 text"),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => panic!("the stand-in's record cannot be read: {error}"),
        };
        let id = |pid: &str| -> u32 { pid.parse().expect("a process id") };
        let mut records = Vec::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.as_slice() {
                ["call", pid, step, target, first, second, directory] => {
                    records.push(Record::Call {
                        step: (*step).to_owned(),
                        pid: id(pid),
                        target: (*target).to_owned(),
                        streams: [(*first).to_owned(), (*second).to_owned()],
                        directory: (*directory).to_owned(),
                        argv: Vec::new(),
                    });
                }
                ["arg", pid, argument] => {
                    let of = id(pid);
                    let argv = records
                        .iter_mut()
                        .rev()
                        .find_map(|record| match record {
                            Record::Call { pid, argv, .. } if *pid == of => Some(argv),
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("an argument of {of} stands behind no call"));
                    argv.push((*argument).to_owned());
                }
                ["signal", pid, name] => records.push(Record::Signal {
                    pid: id(pid),
                    name: (*name).to_owned(),
                }),
                other => panic!("the stand-in recorded {other:?}"),
            }
        }
        records
    }

    /// The tool's command over the top `top` and the stand-in Cargo's plan `planned`, which this writes.
    fn command(&self, top: &Path, planned: &Plan, arguments: &[&str]) -> Command {
        let place = self.dir.join("plan");
        let _ = fs::remove_dir_all(&place);
        planned.write(&place);
        let path = std::env::var_os("PATH").expect("PATH is set");
        let mut ahead = self.dir.join("bin").into_os_string();
        ahead.push(":");
        ahead.push(path);
        let mut command = Command::new(&self.binary);
        command
            .arg(top)
            .arg("suite-with-selection")
            .args(arguments)
            .current_dir(self.dir.join("caller"))
            .env("PATH", ahead)
            .env("TMPDIR", &self.tmp)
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
        Tool::start(
            self.command(top, planned, arguments)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        )
    }

    /// Starts the tool with `out` as its standard output and a pipe as its standard error, after `setting`
    /// was made in the tool's process ahead of its exec and behind [`default_stop_signals`]. A setting
    /// that holds for a whole process, a signal's disposition or a resource limit, is made there, so it
    /// holds for the tool and for no case of this test process.
    fn start_after(&self, planned: &Plan, out: Stdio, setting: Setting) -> Tool {
        let mut command = self.command(&tree(), planned, &[]);
        command.stdout(out).stderr(Stdio::piped());
        setting.ahead_of(&mut command);
        Tool::start(&mut command)
    }

    /// Starts the tool with the write ends `out` and `err` as its two streams.
    fn start_on(&self, planned: &Plan, out: File, err: File) -> Tool {
        Tool::start(self.command(&tree(), planned, &[]).stdout(out).stderr(err))
    }

    /// The process ids of the first call of each stream, in the table's order, and the file that the
    /// first stream's two streams are, once the stand-in Cargo has recorded the three calls. A case
    /// sends such a process signal 0 alone: a stand-in call that waits ends itself once the tool is
    /// gone, and each case ends the tool, its own child.
    fn stream_calls(&self) -> ([u32; 3], String) {
        until(
            || {
                let records = self.records();
                let call = |stream: &str| {
                    records.iter().find_map(|record| match record {
                        Record::Call {
                            step, pid, streams, ..
                        } if step == stream => Some((*pid, streams[0].clone())),
                        _ => None,
                    })
                };
                let (tools, file) = call("tools")?;
                Some(([tools, call("library")?.0, call("others")?.0], file))
            },
            "the three streams did not start",
        )
    }

    fn start(&self, planned: &Plan, arguments: &[&str]) -> Tool {
        self.start_in(&tree(), planned, arguments)
    }

    /// The tool's exit status, what it printed on each stream and the stand-in Cargo's records, after
    /// the checks of [`Case::checked`].
    fn ended(&self, started: Tool) -> Ended {
        let (code, out, err) = streams(started);
        Ended {
            code,
            out,
            err,
            records: self.checked(),
        }
    }

    /// The stand-in Cargo's records of a tool that has ended, after checking that each call ran in the
    /// caller's working directory, so that a relative target directory is one directory for every call,
    /// that each call's two streams
    /// were one file in the tool's one directory under `TMPDIR`, the file of the call's chain: one for
    /// the build step, one for each stream and one for each listing; and that nothing stands under
    /// `TMPDIR` now and nothing in the caller's working directory, where a run leaves no file.
    fn checked(&self) -> Vec<Record> {
        let records = self.records();
        let caller = self.dir.join("caller");
        let mut homes = Vec::new();
        for record in &records {
            if let Record::Call {
                step,
                streams,
                directory,
                ..
            } = record
            {
                assert_eq!(Path::new(directory), caller, "{step}");
                assert_eq!(streams[0], streams[1], "{step}");
                let name = match step.as_str() {
                    "build-tools" | "build-others" => "build.txt",
                    "tools" => "tools.txt",
                    "library" | "library-doc" => "library.txt",
                    "others" | "others-doc" => "others.txt",
                    "list-tools" | "list-others" => "list.txt",
                    "ignored-tools" | "ignored-others" => "ignored.txt",
                    other => panic!("{other} is no step of a run"),
                };
                let file = Path::new(&streams[0]);
                assert_eq!(file.file_name(), Some(OsStr::new(name)), "{step}");
                let home = file.parent().expect("the file has a directory");
                assert_eq!(home.parent(), Some(self.tmp.as_path()), "{step}");
                homes.push(home);
            }
        }
        homes.dedup();
        assert!(homes.len() <= 1, "{homes:?}");
        assert_eq!(
            fs::read_dir(&self.tmp)
                .expect("the tool's TMPDIR is listed")
                .count(),
            0,
            "the tool's files are gone"
        );
        assert_eq!(
            fs::read_dir(&caller)
                .expect("the caller's directory is listed")
                .count(),
            0,
            "the tool left an entry in its caller's directory"
        );
        records
    }

    fn judged(&self, planned: &Plan, arguments: &[&str]) -> Ended {
        self.ended(self.start(planned, arguments))
    }
}

/// The judge's report, which stands on standard output as one line behind the whole text of the build
/// step and of the streams.
fn report(planned: &Plan, out: &str) -> Value {
    let text = planned.printed();
    assert!(
        out.starts_with(&text),
        "the run's text leads standard output"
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

/// Sets the pipe of the write end `end` to packet mode: each write of 1 to `PIPE_BUF` bytes is one
/// packet, and a read takes one packet.
fn packet_mode(end: &File) {
    // SAFETY: `fcntl` with `F_SETFL` takes the pipe's descriptor and an integer.
    let set = unsafe { libc::fcntl(end.as_raw_fd(), libc::F_SETFL, libc::O_DIRECT) };
    assert_eq!(set, 0, "{}", io::Error::last_os_error());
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

/// Whether a poll with no wait reports that the pipe behind the write end `end` takes a page.
fn takes(end: &impl AsRawFd) -> bool {
    let mut state = libc::pollfd {
        fd: end.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: `state` is one initialized `pollfd` that outlives the call, and the count is 1.
    let polled = unsafe { libc::poll(&raw mut state, 1, 0) };
    assert!(
        polled >= 0,
        "the pipe is polled: {}",
        io::Error::last_os_error()
    );
    polled > 0
}

/// Waits until the pipe that a tool fills and nobody reads reports no room, by the loss of `POLLOUT`,
/// which is what the tool waits on, and returns the bytes it then holds. The kernel takes that report
/// back once each buffer of the pipe is taken, though a small write could still join the last one. That
/// can be short of the pipe's
/// size: a buffer that a write left partly empty counts as taken. So a case compares with this count
/// and not with [`pipe_size`]. `write` is a duplicate of the write end, which this asks what the tool
/// asks, without a write, and closes at its return, so that a later read of the pipe comes to an end.
/// Two looks in a row have to find the refusal at one count, so that a write which fills the last
/// buffer during the first has ended.
fn refused_at(output: &File, write: File) -> usize {
    let mut before = None;
    until(
        || {
            let held = (!takes(&write)).then(|| unread(output));
            let still = held.filter(|_| held == before);
            before = held;
            still
        },
        "the pipe did not refuse more data",
    )
}

/// The bytes at which the empty pipe between `output` and `write` refuses more data where it is filled
/// as the tool fills it, in pieces of `PIPE_BUF` bytes, until one is refused. A pipe's last page can take a
/// piece although no slot is free, where a page is longer than a piece. The pipe is
/// empty again at the return.
fn holds(mut output: &File, write: &File) -> usize {
    let mut filler = File::options()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(format!("/proc/self/fd/{}", write.as_raw_fd()))
        .expect("the pipe opens a second time");
    let refused = loop {
        if let Err(error) = filler.write_all(&[0; libc::PIPE_BUF]) {
            break error.kind();
        }
    };
    assert_eq!(refused, io::ErrorKind::WouldBlock);
    let held = unread(output);
    output
        .read_exact(&mut vec![0; held])
        .expect("the pipe is read empty");
    held
}

/// `poll` reports `POLLERR` on a pipe's write end once every read end is closed. A child that another test thread
/// forks holds a copy of the read end until its `execve`.
fn readerless(end: &impl AsRawFd) -> bool {
    let mut state = libc::pollfd {
        fd: end.as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: `state` is one initialized `pollfd` that outlives the call, and the count is 1.
    let polled = unsafe { libc::poll(&raw mut state, 1, 0) };
    if polled < 0 {
        let error = io::Error::last_os_error();
        assert_eq!(
            error.kind(),
            io::ErrorKind::Interrupted,
            "the pipe is polled: {error}"
        );
        return false;
    }
    state.revents & libc::POLLERR != 0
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
/// reaped, state `Z` in `/proc/PID/stat`. It is no sign that the tool read the process's end.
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

/// [`ends`] for a tool that is to have waited for each of `calls`, which it started. A process whose end
/// the tool has read is gone from the process table. One that it left behind, whether that process runs
/// or has ended, is a child of this process once the tool has ended, since this process is its subreaper
/// by [`Case::adopting`]. The case fails with the id and the state of each call that was left so.
fn ends_behind_calls<const N: usize>(started: &mut Child, what: &str, calls: [u32; N]) -> i32 {
    let code = ends(started, what);
    let id = |pid: u32| libc::pid_t::try_from(pid).expect("a process id");
    let left: Vec<(libc::pid_t, char)> = calls
        .into_iter()
        .filter_map(|call| Stat::read(id(call)).expect("the call's record is read"))
        .filter(|stat| stat.parent == id(std::process::id()))
        .map(|stat| (stat.pid, char::from(stat.state)))
        .collect();
    assert!(
        left.is_empty(),
        "the tool ended behind {what} and did not wait for the calls {left:?}"
    );
    code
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

/// The steps of the stand-in Cargo's records: a call's step, and `signal NAME` for a stop signal a call
/// got.
fn steps(records: &[Record]) -> Vec<String> {
    records
        .iter()
        .map(|record| match record {
            Record::Call { step, .. } => step.clone(),
            Record::Signal { name, .. } => format!("signal {name}"),
        })
        .collect()
}

/// The steps of a run that a stop or a fault ended in its streams, as [`steps`] gives them with the
/// records behind the build step's in ascending order: the build step's two calls, the first call of
/// each stream, and the signal `name` once for each of the three.
fn ended_in_streams(name: &str) -> Vec<String> {
    let signal = format!("signal {name}");
    let mut steps: Vec<String> = BUILD.iter().map(|step| (*step).to_owned()).collect();
    steps.extend(["library", "others", &signal, &signal, &signal, "tools"].map(str::to_owned));
    steps
}

/// The [`steps`] of `records` with those behind the build step's two calls in ascending order, since the
/// streams record side by side, after checking that each stop signal went to a call of its own.
fn sorted_steps(records: &[Record]) -> Vec<String> {
    let mut signalled: Vec<u32> = records
        .iter()
        .filter_map(|record| match record {
            Record::Signal { pid, .. } => Some(*pid),
            Record::Call { .. } => None,
        })
        .collect();
    let sent = signalled.len();
    signalled.sort_unstable();
    signalled.dedup();
    assert_eq!(signalled.len(), sent, "a call got a stop signal twice");
    let mut steps = steps(records);
    let built = BUILD.len().min(steps.len());
    steps[built..].sort();
    steps
}

/// The steps of a whole run as [`sorted_steps`] gives them: the build step's two calls, then every call
/// of the streams and of the listings in ascending order.
fn whole() -> Vec<String> {
    let mut steps: Vec<&str> = STREAMS
        .iter()
        .flat_map(|(_, calls)| calls.iter().copied())
        .chain(LIST)
        .chain(IGNORED)
        .collect();
    steps.sort_unstable();
    BUILD.into_iter().chain(steps).map(str::to_owned).collect()
}

/// Reads from `reader` as many bytes as `lead` holds and returns the reader behind them. The case fails
/// where the tool printed another text, or printed less in [`LIMIT`].
fn led<R: Read + Send + 'static>(mut reader: BufReader<R>, lead: &str) -> BufReader<R> {
    let mut read = vec![0; lead.len()];
    let (read, reader) = within("the tool did not print its lead", move || {
        reader
            .read_exact(&mut read)
            .expect("standard output is read");
        (read, reader)
    });
    assert_eq!(String::from_utf8_lossy(&read), lead);
    reader
}

/// What stands on `stream` up to its end, which the case waits for no longer than [`LIMIT`].
fn rest(stream: impl Read + Send + 'static) -> String {
    within("the stream did not end", move || text_of(stream))
}

/// The line the tool writes on standard error where a stop signal ends it.
fn stopped(number: i32) -> String {
    format!("suite-with-selection: stopped by signal {number}\n")
}

/// The words of the runner that the Cargo configuration word `word` declares for every target: the
/// strings of the array behind the key. The crate's JSON reader reads the array: a TOML basic string
/// with the escapes the tool writes, of a quote, of a backslash and `\uXXXX`, is a JSON string with
/// the same text, and the reader refuses, as TOML does, a control character that stands unescaped.
fn runner_words(word: &str) -> Vec<String> {
    let array = word
        .strip_prefix(r#"target."cfg(all())".runner="#)
        .unwrap_or_else(|| panic!("{word:?} is no runner word"));
    let read = parse(array).unwrap_or_else(|error| panic!("{word:?} holds no array: {error:?}"));
    texts(Some(&read))
}

/// The tools binary a case starts, the top level it names and the tool's work directory, as the tool
/// itself names each: the three paths that the runner word of a run holds.
struct Named {
    binary: String,
    top: String,
    work: String,
}

impl Named {
    /// The paths of a run of the case's binary over the checkout's top with an absolute `TMPDIR`. The
    /// tool names its binary as the system does, with each link of the path resolved.
    fn plain(ended: &Ended) -> Self {
        let binary = fs::canonicalize(BINARY).expect("the tools binary's path resolves");
        Self {
            binary: binary.to_str().expect("a UTF-8 path").to_owned(),
            top: tree().to_str().expect("a UTF-8 path").to_owned(),
            work: ended.work(),
        }
    }
}

/// Holds the stand-in Cargo's calls of one whole run to `expected`, which gives each call as its step
/// and its words, with `@` for the runner word of the call's stream: the build step's two calls in
/// their order; then the five calls of the streams, compared as a set, since the streams record side
/// by side, with the two calls of a row in their order; then the four calls of the listings in their
/// order. A runner word is the word behind `--config`, and it declares these words: the tools binary,
/// the top level, the tool's name, the word of the runner's entry and the stream's standard-error file
/// in the work directory, with the three paths as `named` gives them. Each call keeps the caller's
/// target directory.
fn held_to(ended: &Ended, named: &Named, expected: &[(&str, &str); 11]) {
    let want: Vec<(&str, Vec<String>)> = expected
        .iter()
        .map(|(step, words)| (*step, words.split(' ').map(str::to_owned).collect()))
        .collect();
    let got: Vec<(&str, Vec<String>)> = ended
        .calls()
        .into_iter()
        .map(|(step, argv, target)| {
            assert_eq!(target, "the-callers-target", "{step}");
            let stream = step.strip_suffix("-doc").unwrap_or(step);
            let mut words = Vec::new();
            for word in argv {
                if words.last().is_some_and(|last| last == "--config") {
                    let file = format!("{}/{stream}.err", named.work);
                    assert_eq!(
                        runner_words(word),
                        [
                            named.binary.as_str(),
                            named.top.as_str(),
                            "suite-with-selection",
                            "--test-program-runner",
                            file.as_str(),
                        ],
                        "{step}"
                    );
                    words.push("@".to_owned());
                } else {
                    words.push(word.to_owned());
                }
            }
            (step, words)
        })
        .collect();
    assert_eq!(got.len(), want.len(), "{got:?}");
    let build = BUILD.len();
    let streams = build + STREAMS.iter().map(|(_, calls)| calls.len()).sum::<usize>();
    assert_eq!(got[..build], want[..build]);
    assert_eq!(got[streams..], want[streams..]);
    let (mut ran, mut expected) = (got[build..streams].to_vec(), want[build..streams].to_vec());
    ran.sort();
    expected.sort();
    assert_eq!(ran, expected);
    for (stream, calls) in STREAMS {
        let places = calls
            .iter()
            .map(|call| got.iter().position(|(step, _)| step == call));
        assert!(places.is_sorted(), "{stream}: {got:?}");
    }
}

/// The tool ends 0 where the suite passed and the judge credits its run. Standard output holds what the
/// build step and the streams printed, each stream's text whole, and then the judge's report. The build
/// step's calls get the caller's words ahead of `--`; each call of a stream gets its row's words,
/// `--no-fail-fast` and the caller's words on both sides of `--`; each listing gets those ahead of `--`,
/// so that it reads the same build, and none behind it, so that a filter on the run is no filter on the
/// listing. Every call keeps the caller's target directory.
#[test]
fn a_suite_that_ran_every_required_test_ends_0_behind_its_text_and_the_judge_s_report() {
    let case = Case::new();
    let planned = passing();
    // `TMPDIR` here reaches the case's directory through the tool's own working directory, by a
    // name that another process reads as another directory. The runner word names the stream's file
    // by the path with its links resolved, which `held_to` holds to the stand-in's own files.
    let mut command = case.command(&tree(), &planned, &["--locked", "--", "--test-threads=4"]);
    command
        .env("TMPDIR", "/proc/self/cwd/../tmp")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let ended = case.ended(Tool::start(&mut command));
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
    held_to(
        &ended,
        &Named::plain(&ended),
        &[
            ("build-tools", "test -p kestrike-tools --no-run --locked"),
            (
                "build-others",
                "test --workspace --exclude kestrike-tools --no-run --locked",
            ),
            (
                "tools",
                "test -p kestrike-tools --test tools --no-fail-fast --config @ --locked -- --test-threads=4",
            ),
            (
                "library",
                "test -p kestrike-tools --lib --no-fail-fast --config @ --locked -- --test-threads=4",
            ),
            (
                "library-doc",
                "test -p kestrike-tools --doc --no-fail-fast --locked -- --test-threads=4",
            ),
            (
                "others",
                "test --workspace --exclude kestrike-tools --tests --no-fail-fast --config @ --locked -- \
                 --test-threads=4",
            ),
            (
                "others-doc",
                "test --workspace --exclude kestrike-tools --exclude no-python --exclude unit-test-attribute --doc --no-fail-fast --locked -- --test-threads=4",
            ),
            ("list-tools", "test -p kestrike-tools --locked -- --list"),
            (
                "list-others",
                "test --workspace --exclude kestrike-tools --locked -- --list",
            ),
            (
                "ignored-tools",
                "test -p kestrike-tools --locked -- --list --ignored",
            ),
            (
                "ignored-others",
                "test --workspace --exclude kestrike-tools --locked -- --list --ignored",
            ),
        ],
    );
}

/// Copies the files `names` of the checkout, by their paths from its top, to the same paths under `top`.
fn copied(top: &Path, names: &[&str]) {
    for name in names {
        let to = top.join(name);
        fs::create_dir_all(to.parent().expect("the file has a directory"))
            .expect("the copy's directory is made");
        fs::copy(tree().join(name), &to).expect("the judge's file is copied");
    }
}

/// The entries under the directory `top`, each by its path from `top`, in ascending order: the
/// files, the directories and the links, each as it stands. A directory's path ends in `/`, a
/// link's in `@`, and that of an entry that is neither one of them nor a regular file in `?`. The
/// walk goes into an entry only where the listing itself reports a directory, so it follows no link
/// and names nothing under one.
fn entries_under(top: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut left = vec![top.to_path_buf()];
    while let Some(directory) = left.pop() {
        for entry in fs::read_dir(&directory).expect("the directory is listed") {
            let entry = entry.expect("an entry is read");
            let path = entry.path();
            let name = path
                .strip_prefix(top)
                .expect("the entry stands under the top");
            let mut name = name.to_str().expect("a UTF-8 path").to_owned();
            let kind = entry.file_type().expect("the entry's kind is read");
            if kind.is_dir() {
                name.push('/');
                left.push(path);
            } else if kind.is_symlink() {
                name.push('@');
            } else if !kind.is_file() {
                name.push('?');
            }
            found.push(name);
        }
    }
    found.sort();
    found
}

/// [`entries_under`] names each entry of a directory with its kind and follows no link. The case's
/// directory holds a file, a directory with no entry and a link to a directory outside it that holds
/// a file: the walk names the three and nothing under the link. A walk that asks each path whether
/// it is a directory follows the link, names the file under it, and names neither directory.
/// A link to that file and a directory at the file's name are two other lists: a walk that gives the
/// names alone gives one list for the three.
#[test]
fn the_walk_of_a_run_s_top_level_names_each_entry_and_follows_no_link() {
    let case = Case::new();
    let [walked, outside] = ["walked", "outside"].map(|name| case.dir.join(name));
    for made in [&walked, &outside, &walked.join("a-directory")] {
        fs::create_dir(made).expect("the directory is made");
    }
    for file in [walked.join("a-file"), outside.join("a-file-outside")] {
        fs::write(file, "").expect("the file is made");
    }
    std::os::unix::fs::symlink(&outside, walked.join("a-link")).expect("the link is made");
    assert_eq!(
        entries_under(&walked),
        ["a-directory/", "a-file", "a-link@"]
    );
    let expected = walked.join("a-file");
    fs::remove_file(&expected).expect("the file is removed");
    std::os::unix::fs::symlink(outside.join("a-file-outside"), &expected)
        .expect("the link is made");
    assert_eq!(
        entries_under(&walked),
        ["a-directory/", "a-file@", "a-link@"]
    );
    fs::remove_file(&expected).expect("the link is removed");
    fs::create_dir(&expected).expect("the directory is made");
    assert_eq!(
        entries_under(&walked),
        ["a-directory/", "a-file/", "a-link@"]
    );
}

/// The build step and each stream start with the table's words and the caller's. The caller's words here
/// are chosen for their routing, not for a run Cargo would take: a package in each of Cargo's five
/// spellings, the three attached ones each ahead of a word that selects none, a last `-p` ahead of a
/// word that starts with `-`
/// and so names no package, and a test word behind `--`. A word that selects a package, with the name
/// behind it where it takes one, goes to the calls that hold `--workspace` and to no other. Every other
/// word ahead of `--` goes to every call, `--exclude` and its name among them, and the test word to the
/// streams' calls alone. The last row's `--doc` call excludes by name the two members whose library sets
/// `doctest = false`. The row's own words name no package but those it excludes, so a package outside
/// the named rows runs there.
///
/// The runner word stands on the three calls that start test programs through Cargo, and on no `--doc`
/// call, no call of the build step and no listing's call. It declares the tools binary, the top level,
/// the tool's name, the word of the runner's entry and the stream's standard-error file. Each of the
/// three paths holds a quote, a backslash and a control character here: the case starts the binary by
/// a link in such a directory, over a copy of the judge's files under such a top, with such a `TMPDIR`.
/// `held_to` reads each as a TOML basic string and gets the path back. `TMPDIR` is relative to the
/// caller's directory, and the word names the file from the root: Cargo starts a test program, and so
/// the runner, in the program's package directory. A test program of the first stream writes a line
/// to standard error under these paths: the file the tool hands the judge, which the first listing
/// call copies for the case, holds the three streams' text and no byte of that line.
///
/// A run in streams leaves no file behind it, and a receipt or a record of its judgment would be one.
/// The top level here is the copy, which holds the judge's three files: behind the credited run it
/// holds those three, their two directories and no other entry, a directory and a link among them, and the cases' common check holds the caller's directory and
/// `TMPDIR` empty. A file that a run wrote in another place is outside this case.
#[test]
fn each_call_gets_its_row_s_words_and_the_caller_s_and_a_package_word_reaches_the_workspace_calls_alone()
 {
    let odd = "o\"d\\d\u{1}";
    let mut case = Case::under(format!("tmp-{odd}"));
    let top = case.dir.join(format!("top-{odd}"));
    let loaded = [
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
        "verification/obligations.json",
    ];
    copied(&top, &loaded);
    let linked = case.dir.join(format!("bin-{odd}")).join("kestrike-tools");
    fs::create_dir(linked.parent().expect("the link has a directory"))
        .expect("the link's directory is made");
    if fs::hard_link(BINARY, &linked).is_err() {
        // The crate's writer of stand-ins makes the copy, so no thread of this process holds the file
        // open for writing when the case starts it.
        let image = fs::read(BINARY).expect("the tools binary is read");
        crate::stand_in::executable_mode(&linked, image, 0o755);
    }
    case.binary = linked;
    let mut planned = passing();
    let written = "a test program's line on standard error under an odd path\n";
    planned
        .step("tools")
        .chunks
        .push(chunk(Writer::Program, written.to_owned()));
    let kept = case.dir.join("judged");
    planned.step("list-tools").keep = Some(kept.clone());
    let relative = Path::new("..").join(case.tmp.file_name().expect("TMPDIR has a name"));
    let mut command = case.command(
        &top,
        &planned,
        &[
            "-p",
            "kestrike",
            "--locked",
            "-pkestrike-aws",
            "--offline",
            "-p=sim-host",
            "--exclude",
            "no-python",
            "--package",
            "kept-threads",
            "--package=spdk-sys",
            "-q",
            "-p",
            "-v",
            "--",
            "--test-threads=2",
        ],
    );
    command
        .env("TMPDIR", relative)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let ended = case.ended(Tool::start(&mut command));
    assert_eq!(ended.code, 0, "{}", ended.err);
    assert!(
        ended.out.starts_with(&planned.printed()),
        "the program's line stands under the tool's line behind the first stream's text"
    );
    let text = |path: &Path| path.to_str().expect("a UTF-8 path").to_owned();
    let made = ended.work();
    let made = Path::new(&made)
        .file_name()
        .expect("the work directory has a name");
    let named = Named {
        binary: text(&case.binary),
        top: text(&top),
        work: text(&case.dir.join(format!("tmp-{odd}")).join(made)),
    };
    let some = "--locked --offline --exclude no-python -q -v";
    let all = "-p kestrike --locked -pkestrike-aws --offline -p=sim-host --exclude no-python --package \
               kept-threads --package=spdk-sys -q -p -v";
    let [package, others] = ["-p kestrike-tools", "--workspace --exclude kestrike-tools"];
    let doc = "--exclude no-python --exclude unit-test-attribute --doc";
    let behind = "-- --test-threads=2";
    let calls = [
        ("build-tools", format!("test {package} --no-run {some}")),
        ("build-others", format!("test {others} --no-run {all}")),
        (
            "tools",
            format!("test {package} --test tools --no-fail-fast --config @ {some} {behind}"),
        ),
        (
            "library",
            format!("test {package} --lib --no-fail-fast --config @ {some} {behind}"),
        ),
        (
            "library-doc",
            format!("test {package} --doc --no-fail-fast {some} {behind}"),
        ),
        (
            "others",
            format!("test {others} --tests --no-fail-fast --config @ {all} {behind}"),
        ),
        (
            "others-doc",
            format!("test {others} {doc} --no-fail-fast {all} {behind}"),
        ),
        ("list-tools", format!("test {package} {some} -- --list")),
        ("list-others", format!("test {others} {all} -- --list")),
        (
            "ignored-tools",
            format!("test {package} {some} -- --list --ignored"),
        ),
        (
            "ignored-others",
            format!("test {others} {all} -- --list --ignored"),
        ),
    ];
    held_to(
        &ended,
        &named,
        &calls
            .each_ref()
            .map(|(step, words)| (*step, words.as_str())),
    );
    let streams: String = STREAMS
        .iter()
        .map(|(_, calls)| planned.text(calls))
        .collect();
    let judged_text = fs::read_to_string(&kept).expect("the listing call copied the judged text");
    assert_eq!(judged_text, streams, "the judged text under odd paths");
    assert!(
        !judged_text.contains(written),
        "the program's line stands in the judged text"
    );
    assert_eq!(
        entries_under(&top),
        [
            "scripts/",
            "scripts/test-inventory.json",
            "scripts/test-registry.json",
            "verification/",
            "verification/obligations.json",
        ],
        "the run left an entry under its top level"
    );
}

/// Runs `command` with no standard input and returns its status and what it printed on each stream. The
/// case fails with `what` where the command has not ended at a deadline, and `Tool` then kills and
/// reaps it.
fn ran(mut command: Command, what: &str) -> (ExitStatus, String, String) {
    let mut child = Tool::start(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    let (printed, errors) = drained(
        child.stdout.take().expect("standard output is a pipe"),
        child.stderr.take().expect("standard error is a pipe"),
    );
    (finished(&mut child, what), printed, errors)
}

/// Where every stream passes, the report and the closing line are those of one `cargo test --workspace`
/// over the same listings and outcomes. The case writes one listing of every target, one ignored listing
/// and one run text, as one command over the stand-in workspace writes them, and has the selection judge
/// of the tools binary judge them with the words the tool gives its own judge. The tool's report line is
/// that judge's, byte for byte, and its closing line names four statuses of 0.
#[test]
fn a_run_in_streams_leaves_the_report_and_the_closing_line_of_one_command_over_the_same_outcomes() {
    let case = Case::new();
    let planned = passing();
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 0, "{}", ended.err);
    let reported = ended
        .out
        .strip_prefix(planned.printed().as_str())
        .expect("the run's text leads standard output");
    let targets = workspace(committed());
    let mut judge = Command::new(BINARY);
    judge
        .arg(tree())
        .args(["select-tests", "run", "--cfg", "ordinary", "--arch", ARCH]);
    for (word, chunks) in [
        ("--list", listing(&targets, false)),
        ("--ignored", listing(&targets, true)),
        ("--output", suite(&targets, &[])),
    ] {
        let file = case.dir.join(&word[2..]);
        let text: String = chunks.into_iter().map(|chunk| chunk.text).collect();
        fs::write(&file, text).expect("the one command's file is written");
        judge.arg(word).arg(file);
    }
    judge.args(["--exit", "0"]);
    let (status, judged, errors) = ran(judge, "the judge of one command's files did not end");
    assert_eq!(status.code(), Some(0), "{errors}");
    assert_eq!(reported, judged);
    assert_eq!(
        field(&parse(reported.trim_end()).expect("JSON"), &["credited"]),
        &Value::Bool(true)
    );
    assert!(ended.err.ends_with(&closing(0, [0; 4])), "{}", ended.err);
}

/// Where a stream fails a test, the others run to their end, the judge's report stands ahead of the
/// closing line, and the tool ends with the suite's status, Cargo's 101. The calls here pass their last
/// chunk in an order that marks force. The last row's `--doc` call, which ends 200 in a first run and 1
/// in a second, passes it first. Then
/// the `--lib` call of the row `library`, which printed its first chunk and waited for that mark, fails a
/// test and ends 101. The row's `--doc` call runs all the same and ends 137. Last the first stream, which
/// waited behind its first chunk for the mark of that call, ends 0. A stream's status is the first
/// above 0 of its two calls, 101
/// and the last row's here, and the suite's the first above 0 in the table's order: neither the call
/// that fails first in time nor the greatest status nor the least above 0 decides. The judge is told 101
/// and the closing line names 101.
/// Standard output holds every stream's whole text ahead of the report, and the record every call of a
/// whole run. In the second run the tool's two streams are one open file, which then holds the tool's
/// writes in their order: the streams' text, the report's one line, the judge's line and, last, the
/// closing line.
///
/// A build step that fails starts no stream. Its second call runs behind the first, which ends 101; the
/// record then holds the two calls of each listing and no call of a stream, and the closing line names
/// the build step's status as the suite's. The judge, given a run text with no line and that status,
/// refuses the run.
#[test]
fn a_stream_that_fails_a_test_leaves_the_others_to_their_end_and_ends_the_tool_101_behind_the_report()
 {
    for (later, one_file) in [(200, false), (1, true)] {
        let case = Case::new();
        let mut planned = passing();
        let run = run_by(&workspace(committed()), &["library"]);
        let failed = run[0].1[0].clone();
        let [last, row] = ["last-row-ended", "library-ended"].map(|name| case.dir.join(name));
        let end = planned.step("others-doc");
        end.exit = later;
        end.ends = Some(last.clone());
        let library = planned.step("library");
        library.chunks = suite(&run, &[failed.as_str()]);
        library.exit = 101;
        library.release = Some(last);
        let doc = planned.step("library-doc");
        doc.exit = 137;
        doc.ends = Some(row.clone());
        planned.step("tools").release = Some(row);
        let reason = format!("{} failed 1 tests", run[0].0);
        let said = format!("select-tests: {reason}\n");
        let closed = closing(101, [101, 0, 0, 4]);
        if one_file {
            let path = case.dir.join("both-streams");
            let both = File::create(&path).expect("the file of both streams is made");
            let second = both.try_clone().expect("the file is duplicated");
            let mut started = case.start_on(&planned, both, second);
            assert_eq!(ends(&mut started, "a failed stream"), 101);
            let text = fs::read_to_string(&path).expect("the file of both streams is read");
            let behind = text
                .strip_prefix(planned.printed().as_str())
                .expect("the streams' text leads the file");
            let (reported, lines) = behind.split_once('\n').expect("the report is one line");
            let reported = parse(reported).expect("the judge's report is JSON");
            assert_eq!(word(field(&reported, &["reason"])), reason);
            assert!(lines.contains(&said), "{lines}");
            assert!(lines.ends_with(&closed), "{lines}");
            assert_eq!(sorted_steps(&case.checked()), whole());
            continue;
        }
        let ended = case.judged(&planned, &[]);
        assert_eq!(ended.code, 101, "{}", ended.err);
        assert_eq!(
            word(field(&report(&planned, &ended.out), &["reason"])),
            reason
        );
        assert!(ended.err.contains(&said), "{}", ended.err);
        assert!(ended.err.ends_with(&closed), "{}", ended.err);
        assert_eq!(sorted_steps(&ended.records), whole());
    }

    let case = Case::new();
    let mut planned = passing();
    let build = planned.step("build-tools");
    build.exit = 101;
    build.chunks.push(err(
        "error: could not compile `kestrike-tools` (lib test)\n".to_owned(),
    ));
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 101, "{}", ended.err);
    let reported = ended
        .out
        .strip_prefix(planned.text(&BUILD).as_str())
        .expect("the build step's text leads standard output");
    assert_eq!(reported.matches('\n').count(), 1, "{reported}");
    let judged = parse(reported.trim_end()).expect("the judge's report is JSON");
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(false));
    assert_eq!(
        steps(&ended.records),
        [BUILD, LIST, IGNORED].concat(),
        "a failed build step starts no stream"
    );
    assert!(
        ended.err.ends_with(&closing(101, [101, 0, 0, 4])),
        "{}",
        ended.err
    );
}

/// A joined listing that lacks a declared target is refused by the judge as one command's listing that
/// lacks it is. Here the first call of each listing lists the library and the doc tests of
/// `kestrike-tools` and not its test target `tools`, as the listing of a selection that lost the target
/// would, while the first stream ran it.
///
/// The other way round, a summary of a target that no listing holds ends the run above 0 by the judge's
/// line. Here the last stream's `--doc` call prints a doc-test summary for a library that the listings
/// leave out, as `cargo test --doc` does for a member whose library sets `doctest = false` and that the
/// call does not exclude: the listings carry no `--doc` and list no doc tests of such a library.
#[test]
fn a_joined_listing_that_lacks_a_declared_target_is_refused_by_the_judge() {
    let case = Case::new();
    let mut planned = passing();
    let listed = run_by(&workspace(committed()), &["library", "library-doc"]);
    planned.step("list-tools").chunks = listing(&listed, false);
    planned.step("ignored-tools").chunks = listing(&listed, true);
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 1, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    let reason = "declared targets absent from the --list listing ['tools']";
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(false));
    assert_eq!(word(field(&judged, &["reason"])), reason);
    assert!(ended.err.contains(&format!("select-tests: {reason}\n")));
    assert!(
        ended.err.ends_with(&closing(1, [0, 0, 0, 1])),
        "{}",
        ended.err
    );

    let case = Case::new();
    let mut planned = passing();
    let unlisted = [("doc:a_library".to_owned(), Vec::new(), Vec::new())];
    planned
        .step("others-doc")
        .chunks
        .extend(suite(&unlisted, &[]));
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 4, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    let reason = "summaries from unlisted targets ['doc:a_library']";
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(false));
    assert_eq!(word(field(&judged, &["reason"])), reason);
    assert!(ended.err.contains(&format!("select-tests: {reason}\n")));
    assert!(
        ended.err.ends_with(&closing(4, [0, 0, 0, 4])),
        "{}",
        ended.err
    );
}

/// A run that holds two causes of a refusal is refused for the one the judge reaches first in the joined
/// listing, which holds the targets of `kestrike-tools` ahead of every other package's. Every Cargo
/// call ends 0 here. The listing of the tools package's doc tests names one test twice, with a count
/// that agrees with its lines, and the listing of the library target `kestrike`, an ordinary target of
/// another package, lacks its count line. The judge reads the doc tests of `kestrike-tools` first and
/// refuses the run for the repeated name, an inventory mismatch, its code 1: the run is not credited,
/// and the tool ends 1 behind the closing line that names that status. One command's listing holds
/// every ordinary target ahead of the doc tests, so its judge would reach the missing count line
/// first: this case holds what the tool names and compares the refusal with no other run's.
#[test]
fn a_run_with_two_causes_of_a_refusal_is_refused_for_the_one_the_joined_listing_holds_first() {
    let doc = "doc:kestrike_tools";
    let case = Case::new();
    let mut planned = passing();
    let targets = workspace(committed());
    let mut tools = run_by(&targets, &["tools", "library", "library-doc"]);
    let (_, runnable, _) = tools
        .iter_mut()
        .find(|(target, _, _)| target == doc)
        .expect("the tools package has doc tests");
    let repeated = runnable[0].clone();
    runnable.push(repeated.clone());
    planned.step("list-tools").chunks = listing(&tools, false);
    let others = run_by(&targets, &["others", "others-doc"]);
    let at = others
        .iter()
        .position(|(target, _, _)| target == LIBRARY)
        .expect("the library is a target of the second selection");
    let counted = &mut planned.step("list-others").chunks[2 * at + 1];
    let names = counted
        .text
        .rsplitn(4, '\n')
        .last()
        .expect("the chunk holds lines")
        .to_owned();
    counted.text = names;
    assert!(!counted.text.contains("benchmarks"));
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 1, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    let reason = format!("--list lists ['{repeated}'] twice in {doc}");
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(false));
    assert_eq!(word(field(&judged, &["reason"])), reason);
    assert_eq!(line(field(&judged, &["code"])), "1");
    assert!(ended.err.contains(&format!("select-tests: {reason}\n")));
    assert!(
        ended.err.ends_with(&closing(1, [0, 0, 0, 1])),
        "{}",
        ended.err
    );
}

/// Standard output holds the build step's text, then each stream's text whole in the table's order, each
/// with what its test programs wrote to standard error behind it, then the report. Here the first stream
/// prints nothing until the two others have ended, by a mark that each row's last call makes at its end.
/// It then prints its first chunk and waits for a file that this case makes once it has read that chunk
/// from the tool. The tool printed the chunk in a pass over the three streams' files, with the two
/// others' whole text standing in theirs: a tool that printed text as it came would have printed theirs
/// in that pass, ahead of the rest of the first stream's. A test program of the first stream writes a
/// line to standard error and one of the last stream writes bytes with no line end. Each stands behind
/// its stream's text under the tool's line, the second ended at a line end. The test programs of the
/// row `library` write nothing there, and no line of the tool's stands behind that row's text. The file
/// the tool hands the judge, which the first listing call copies for the case, holds the three streams'
/// text in the table's order and nothing else: no line of the build step and no byte that a test
/// program wrote to standard error.
#[test]
fn standard_output_holds_each_stream_s_text_whole_in_the_table_s_order_ahead_of_the_report() {
    let case = Case::new();
    let mut planned = passing();
    let [library, others, released, kept] =
        ["library-ended", "others-ended", "released", "judged"].map(|name| case.dir.join(name));
    let [line, bytes] = [
        "tools: a test program's line on standard error\n",
        "others: a test program's bytes with no line end",
    ];
    planned.step("list-tools").keep = Some(kept.clone());
    planned.step("library-doc").ends = Some(library.clone());
    let last = planned.step("others");
    last.after = Some(library);
    last.chunks
        .insert(1, chunk(Writer::Program, bytes.to_owned()));
    planned.step("others-doc").ends = Some(others.clone());
    let first = planned.step("tools");
    first.after = Some(others);
    first.release = Some(released.clone());
    first.chunks.push(chunk(Writer::Program, line.to_owned()));
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let lead = planned.lead();
    let reader = led(reader, &lead);
    File::create(&released).expect("the release is made");
    let (rest, errors) = drained(
        reader,
        started.stderr.take().expect("standard error is a pipe"),
    );
    assert_eq!(ends(&mut started, "the release"), 0, "{errors}");
    let out = lead + &rest;
    let streams = [
        planned.text(&["tools"]),
        planned.text(&["library", "library-doc"]),
        planned.text(&["others", "others-doc"]),
    ];
    let texts = [
        planned.text(&BUILD),
        streams[0].clone(),
        marker("tools"),
        line.to_owned(),
        streams[1].clone(),
        streams[2].clone(),
        marker("others"),
        format!("{bytes}\n"),
    ];
    let reported = out
        .strip_prefix(texts.concat().as_str())
        .expect("each stream's text stands whole and in the table's order");
    assert_eq!(reported.matches('\n').count(), 1, "{reported}");
    assert_eq!(
        field(&report(&planned, &out), &["credited"]),
        &Value::Bool(true)
    );
    let judged = fs::read_to_string(kept).expect("the listing call copied the judged text");
    assert_eq!(judged, streams.concat());
    case.checked();
}

/// The judge reads the bytes that the tool printed of each stream, and a later stream's text is copied
/// as it is written once the streams ahead of it have ended. Here the first stream's one call ends at
/// once and leaves behind a process that holds the stream's file. The row `library` prints its first
/// chunk and waits. The case reads from the tool the build step's text, the first stream's text whole
/// and that chunk while the row `library` still runs: the tool has gone past the first stream's text
/// and copies the second's as it is written. The process left behind then writes one line more into
/// the first stream's file, the outcome of a test that no listing holds, and the case lets the row
/// `library` go on once that line is written. Standard output holds no byte of the line; the file the
/// tool hands the judge, which the first listing call copies for the case, holds the three streams'
/// text as standard output holds it; and the judge credits the run. A tool that read the streams'
/// files again for the judge, behind the streams' end, would hand it the line.
///
/// A line written while the tool's last copy of a stream's file runs stays out as well: that copy ends
/// where the file ended when it began. In the second run the caller reads nothing at first. The first
/// stream prints twice the pipe's size and waits. Once the pipe refuses more data and the tool has read
/// more of the stream's file than the pipe holds, the tool stands inside a copy that it cannot end. The
/// stream then prints its text and four times the pipe's size more and ends, and leaves the process behind.
/// The case now reads the stream's first chunk and one byte more. The copy that printed that byte began
/// in a pass behind the tool's read of the end of the stream's call, so it is the stream's
/// last, and the pipe holds less than what is left of it. The process left behind writes its line, and
/// the case reads on to the end. Standard output and the judged text hold no byte of the line, and the
/// judge credits the run. A tool whose copy read on to the file's end as it stands would print the line
/// and hand it to the judge.
#[test]
fn the_judge_reads_what_the_tool_printed_of_a_stream_and_no_byte_written_behind_it() {
    let case = Case::new();
    let mut planned = passing();
    let [write, written, released, kept] =
        ["write-late", "late-written", "released", "judged"].map(|name| case.dir.join(name));
    let late = "test written::behind_the_stream_s_end ... ok\n";
    planned.step("list-tools").keep = Some(kept.clone());
    planned.step("tools").late = Some((write.clone(), late.to_owned(), written.clone()));
    planned.step("library").release = Some(released.clone());
    let mut started = case.start(&planned, &[]);
    let (_, file) = case.stream_calls();
    // The late line's mark says that a line was written; this says that it stands in the stream's file.
    let holds_late = |file: &str| {
        let held = fs::read_to_string(file).expect("the first stream's file is read");
        assert!(held.ends_with(late), "the late line is not in {file}");
    };
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let lead =
        planned.text(&BUILD) + &planned.text(&["tools"]) + &planned.of("library").chunks[0].text;
    let reader = led(reader, &lead);
    File::create(&write).expect("the late write's release is made");
    until(
        || written.exists().then_some(()),
        "the line behind the stream's end was not written",
    );
    holds_late(&file);
    File::create(&released).expect("the stream's release is made");
    let (rest, errors) = drained(
        reader,
        started.stderr.take().expect("standard error is a pipe"),
    );
    assert_eq!(ends(&mut started, "the release"), 0, "{errors}");
    let out = lead + &rest;
    assert!(!out.contains("written::behind_the_stream_s_end"));
    assert_eq!(
        field(&report(&planned, &out), &["credited"]),
        &Value::Bool(true)
    );
    let judged = fs::read_to_string(kept).expect("the listing call copied the judged text");
    let streams: String = STREAMS
        .iter()
        .map(|(_, calls)| planned.text(calls))
        .collect();
    assert_eq!(judged, streams);
    case.checked();

    // A line written into the first stream's file while the tool's last copy of that file runs.
    let case = Case::new();
    let mut planned = passing();
    let [write, written, released, kept] =
        ["write-late", "late-written", "released", "judged"].map(|name| case.dir.join(name));
    let (output, sink) = pipe();
    let duplicate = sink
        .try_clone()
        .expect("the pipe's write end is duplicated");
    let size = pipe_size(&output);
    let (errors, second) = pipe();
    let unread_line = "the first stream prints a line that nobody reads\n";
    let lines = |bytes: usize| {
        let mut text = unread_line.repeat(bytes / unread_line.len() + 1);
        text.truncate(bytes - 1);
        text + "\n"
    };
    planned.quiet_build();
    planned.step("list-tools").keep = Some(kept.clone());
    let first = planned.step("tools");
    first.chunks.insert(0, chunk(Writer::Out, lines(2 * size)));
    first.chunks.push(chunk(Writer::Out, lines(4 * size)));
    first.release = Some(released.clone());
    first.late = Some((write.clone(), late.to_owned(), written.clone()));
    let mut started = case.start_on(&planned, sink, second);
    let (calls, file) = case.stream_calls();
    let held = u64::try_from(refused_at(&output, duplicate)).expect("a file position");
    until(
        || {
            let ahead = position(started.id(), &file).is_some_and(|read| read > held);
            ahead.then_some(())
        },
        "the tool did not stop inside its copy of the first chunk",
    );
    File::create(&released).expect("the stream's release is made");
    until(
        || gone(calls[0]).then_some(()),
        "the first stream's call did not end",
    );
    let mut reader = output;
    let (lead, reader) = within("the tool did not print past the first chunk", move || {
        let mut lead = vec![0; 2 * size + 1];
        reader
            .read_exact(&mut lead)
            .expect("standard output is read");
        (lead, reader)
    });
    File::create(&write).expect("the late write's release is made");
    until(
        || written.exists().then_some(()),
        "the line inside the last copy was not written",
    );
    holds_late(&file);
    let (rest, errors) = drained(reader, errors);
    assert_eq!(ends(&mut started, "the late write"), 0, "{errors}");
    let out = String::from_utf8(lead).expect("the run's text is UTF-8") + &rest;
    assert!(!out.contains("written::behind_the_stream_s_end"));
    assert_eq!(
        field(&report(&planned, &out), &["credited"]),
        &Value::Bool(true)
    );
    let judged = fs::read_to_string(kept).expect("the listing call copied the judged text");
    let streams: String = STREAMS
        .iter()
        .map(|(_, calls)| planned.text(calls))
        .collect();
    assert!(judged == streams, "the judged text is the streams' text");
    case.checked();
}

/// A line that a test program, or a process that inherits its standard error, writes to standard error
/// between an outcome's word and its line end stays out of the judged text. libtest writes the word and
/// the line end in two writes. Here a test program of the row `library` writes such a line between the
/// two writes of its first outcome, and the line reads as the outcome of a test that no listing holds.
/// The stand-in Cargo puts the line in the `.err` file beside the call's own file where the call holds
/// a runner word. In a call without that word it writes the line to its own standard error, into the stream's
/// file, where the judge would read one outcome that names no listed test and refuse the run. The judge
/// credits this run with the program's listed tests counted. The file the tool hands the judge, which
/// the first listing call copies for the case, holds the outcome's line whole and no byte of the written
/// line, and the line stands behind the stream's text under the tool's line.
#[test]
fn a_line_written_to_standard_error_inside_an_outcome_s_line_stays_out_of_the_judged_text() {
    let case = Case::new();
    let mut planned = passing();
    let run = run_by(&workspace(committed()), &["library"]);
    let (target, runnable, _) = &run[0];
    let written = "test written::to_standard_error ... ok\n";
    let outcome = format!("test {} ... ok", runnable[0]);
    let kept = case.dir.join("judged");
    planned.step("list-tools").keep = Some(kept.clone());
    let library = planned.step("library");
    let printed = library
        .chunks
        .pop()
        .expect("the call holds its program's standard output");
    let (ahead, behind) = printed
        .text
        .split_once(&outcome)
        .expect("the program reports its first test");
    assert!(behind.starts_with('\n'), "{behind}");
    library.chunks.extend([
        out(format!("{ahead}{outcome}")),
        chunk(Writer::Program, written.to_owned()),
        out(behind.to_owned()),
    ]);
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 0, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(true));
    assert_eq!(
        line(field(&judged, &["targets", target, "executed"])),
        runnable.len().to_string()
    );
    let judged_text = fs::read_to_string(kept).expect("the listing call copied the judged text");
    assert!(judged_text.contains(&format!("{outcome}\n")));
    assert!(!judged_text.contains("written::to_standard_error"));
    assert!(ended.out.contains(&(marker("library") + written)));
}

/// A line that the judge reads as a cancel or timeout marker reaches the judge where a test program
/// writes it to standard error. Under one command such a line stands in the run's text and the judge
/// refuses the run. The tool holds a test program's standard error apart from the judged text and
/// carries each such line of it into that text, behind the streams' texts, cut and judged by the judge's
/// own rule. This run passes otherwise: every call ends 0 and every listed test is reported. A test
/// program of the first stream writes a line with the workflow runner's cancel marker between space and
/// ahead of a carriage return, and behind it a line that holds a marker's word inside other words. The
/// lines it writes ahead of the marker's line fill the first 65,536 bytes of the section, the piece by
/// which the tool copies a file, but for the marker's first ten bytes: the marker's line stands across
/// two pieces of the copy, and a tool that read each piece's lines alone would find no marker in
/// either. A test program of the second stream writes the line `Terminated` with no line end, behind a
/// text that ends at a carriage return and no line feed: the judge's reader cuts a line there, and so
/// does the tool. A test program of the last stream writes a plain line: the tool ends a section's
/// last line where the section ends, so `Terminated` is a line of its own and not the head of a line
/// that the next section's first bytes end.
/// The judge refuses the run for the first marker, the tool ends with the judge's status behind the
/// closing line that names it, and each stream's status stays 0. The file the tool hands the judge,
/// which the first listing call copies for the case, holds the three streams' text and behind it the
/// two markers, each a line of its own without the space around it, the tool's own marker, and no other
/// byte that a test program wrote to standard error. Standard output holds each written text under the tool's line, as
/// it does with no marker.
#[test]
fn a_cancel_or_timeout_marker_on_a_test_program_s_standard_error_reaches_the_judge() {
    let case = Case::new();
    let mut planned = passing();
    let kept = case.dir.join("judged");
    planned.step("list-tools").keep = Some(kept.clone());
    let [canceled, terminated] = ["##[error]The operation was canceled.", "Terminated"];
    let piece = 1 << 16;
    let mut ahead = "a line of a test program\n".repeat(piece / 25 + 1);
    ahead.truncate(piece - 13);
    let written = format!("{ahead}\n  {canceled}\t\r\nthe worker was Terminated early\n");
    assert_eq!(written.find(canceled), Some(piece - 10));
    planned
        .step("tools")
        .chunks
        .push(chunk(Writer::Program, written));
    let returned = format!("a text that ends at a carriage return\r{terminated}");
    planned
        .step("library")
        .chunks
        .insert(1, chunk(Writer::Program, returned));
    let plain = "a line of a test program of the last stream\n";
    planned
        .step("others")
        .chunks
        .insert(1, chunk(Writer::Program, plain.to_owned()));
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 4, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(false));
    let reason = word(field(&judged, &["reason"]));
    assert!(
        reason.starts_with("cancel or timeout marker: ") && reason.contains(canceled),
        "{reason}"
    );
    let said = format!("select-tests: {reason}\n");
    assert!(ended.err.contains(&said), "{}", ended.err);
    let closed = closing(4, [0, 0, 0, 4]);
    assert!(ended.err.ends_with(&closed), "{}", ended.err);
    let streams: String = STREAMS
        .iter()
        .map(|(_, calls)| planned.text(calls))
        .collect();
    let judged_text = fs::read_to_string(kept).expect("the listing call copied the judged text");
    assert_eq!(
        judged_text,
        format!("{streams}\n{canceled}\n\n{terminated}\n{FOUND}")
    );
    assert_eq!(sorted_steps(&ended.records), whole());
}

/// A cancel or timeout marker that carries terminal formatting reaches the judge as well. The judge
/// reads a run's text through the selector's reader of an input, which takes each control sequence
/// of the form of Cargo's colors out ahead of the parser, and the marker's pattern stands at a line's start: under one
/// command, a marker inside a color sequence makes the judge refuse the run. The tool reads a test
/// program's standard error for markers through that same reader. This run passes otherwise: every
/// call ends 0 and every listed test is reported. A test program of the row `library` writes one line
/// to standard error, the workflow runner's cancel marker between a color sequence and its reset. The
/// judge refuses the run for the marker, and the tool ends with the judge's status behind the closing
/// line, with each stream's status 0. The file the tool hands the judge, which the first listing call
/// copies for the case, holds the three streams' text and behind it the marker as a line of its own
/// without the two sequences, ahead of the tool's own. Standard output holds the line as the program wrote it, under the tool's
/// line. A tool that judged the line as the program wrote it would find no marker there, since the
/// line starts with the sequence, and would end 0 with the run credited.
#[test]
fn a_marker_inside_terminal_formatting_on_standard_error_reaches_the_judge() {
    let case = Case::new();
    let mut planned = passing();
    let kept = case.dir.join("judged");
    planned.step("list-tools").keep = Some(kept.clone());
    let canceled = "##[error]The operation was canceled.";
    let written = format!("\u{1b}[1;31m{canceled}\u{1b}[0m\n");
    planned
        .step("library")
        .chunks
        .push(chunk(Writer::Program, written.clone()));
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 4, "{}", ended.err);
    let judged = report(&planned, &ended.out);
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(false));
    let reason = word(field(&judged, &["reason"]));
    assert!(
        reason.starts_with("cancel or timeout marker: ") && reason.contains(canceled),
        "{reason}"
    );
    let closed = closing(4, [0, 0, 0, 4]);
    assert!(ended.err.ends_with(&closed), "{}", ended.err);
    assert!(ended.out.contains(&(marker("library") + &written)));
    let streams: String = STREAMS
        .iter()
        .map(|(_, calls)| planned.text(calls))
        .collect();
    let judged_text = fs::read_to_string(kept).expect("the listing call copied the judged text");
    assert_eq!(judged_text, format!("{streams}\n{canceled}\n{FOUND}"));
}

/// One line feed stands between two streams' texts where the first of them ends at no line end. The
/// judge reads `Terminated` as a cancel or timeout marker only where it is a line by itself, and the
/// tool hands the judge the streams' texts in one file: a text that ends with that word and no line
/// end would stand on one line with the next stream's first bytes, a line the judge passes over, and
/// the run would be credited. This run passes otherwise: every call ends 0, both listings are whole
/// and every listed test is reported. The first stream's call writes `Terminated` with no line end
/// behind its last summary, as a process that holds a test program's standard output can, and runs
/// on. The row `library` opens with a line of Cargo's that is no header and no outcome. The case
/// reads the first stream's text whole from the tool while that stream still runs and then lets the
/// stream end, so the tool's copy of the stream's file behind the stream's end finds no byte: the
/// tool knows the text's last byte from an earlier copy alone. The judge refuses the run for the
/// marker, the tool ends with the judge's status behind the closing line that names it, and each
/// stream's status stays 0. Standard output holds one line feed between the first stream's text and
/// the second's, and so does the file the tool hands the judge, which the first listing call copies
/// for the case; neither holds another byte beside the streams' texts, and the texts of the two later
/// streams, which end at a line feed, follow each other with no byte between them. A tool that wrote
/// no line feed there would end 0 with the run credited.
#[test]
fn a_stream_s_text_that_ends_at_no_line_end_gets_one_line_feed_ahead_of_the_next_stream_s_text() {
    let case = Case::new();
    let mut planned = passing();
    let [over, kept] = ["first-stream-over", "judged"].map(|name| case.dir.join(name));
    let terminated = "Terminated";
    let finished = "    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.05s\n";
    planned.step("list-tools").keep = Some(kept.clone());
    let first = planned.step("tools");
    first.chunks.push(out(terminated.to_owned()));
    first.sleep = Some(LONG);
    first.sleep_behind = first.chunks.len() - 1;
    first.leave = Some(over.clone());
    planned
        .step("library")
        .chunks
        .insert(0, err(finished.to_owned()));
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let ahead = planned.text(&["tools"]);
    assert!(ahead.ends_with(&format!("\n{terminated}")), "{ahead}");
    let lead = planned.text(&BUILD) + &ahead;
    let reader = led(reader, &lead);
    File::create(&over).expect("the first stream is let to its end");
    let (rest, errors) = drained(
        reader,
        started.stderr.take().expect("standard error is a pipe"),
    );
    let code = ends(&mut started, "the first stream's end");
    let judged = report(&planned, &(lead + &rest));
    assert_eq!(
        field(&judged, &["credited"]),
        &Value::Bool(false),
        "the judge credited a run whose text holds the marker"
    );
    assert_eq!(code, 4, "{errors}");
    let reason = word(field(&judged, &["reason"]));
    assert!(
        reason.starts_with("cancel or timeout marker: ") && reason.contains(terminated),
        "{reason}"
    );
    let said = format!("select-tests: {reason}\n");
    assert!(errors.contains(&said), "{errors}");
    let closed = closing(4, [0, 0, 0, 4]);
    assert!(errors.ends_with(&closed), "{errors}");
    let later: String = STREAMS[1..]
        .iter()
        .map(|(_, calls)| planned.text(calls))
        .collect();
    assert!(later.starts_with(finished), "{later}");
    let judged_text = fs::read_to_string(kept).expect("the listing call copied the judged text");
    assert!(
        judged_text == format!("{ahead}\n{later}"),
        "the judged text holds one line feed behind the first stream's text, and the later streams' \
         texts as they were written"
    );
    assert_eq!(sorted_steps(&case.checked()), whole());
}

/// A first stream whose last line stands open when the tool reads it, and which ends that line afterwards,
/// gets no line feed of the tool's: the text's last byte decides, and not the last byte of an earlier
/// copy. The first stream prints an open line and waits. The case reads that line from the tool while the
/// stream runs and then lets the stream go on, which ends the line and prints its text. Standard output
/// and the text that the judge reads hold the streams' texts with no byte between them, and the judge
/// credits the run. A tool that adds its line feed where a copy ends open prints an empty line there.
#[test]
fn a_stream_that_ends_its_open_line_behind_the_tool_s_read_gets_no_line_feed() {
    let case = Case::new();
    let mut planned = passing();
    let [over, kept] = ["first-stream-goes-on", "judged"].map(|name| case.dir.join(name));
    let open = "a line that stands open";
    planned.step("list-tools").keep = Some(kept.clone());
    let first = planned.step("tools");
    first.chunks[0].text.insert(0, '\n');
    first.chunks.insert(0, out(open.to_owned()));
    first.release = Some(over.clone());
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let lead = planned.text(&BUILD) + open;
    let reader = led(reader, &lead);
    File::create(&over).expect("the first stream is let go on");
    let (rest, errors) = drained(
        reader,
        started.stderr.take().expect("standard error is a pipe"),
    );
    assert_eq!(ends(&mut started, "the first stream's end"), 0, "{errors}");
    let judged = report(&planned, &(lead + &rest));
    assert_eq!(field(&judged, &["credited"]), &Value::Bool(true));
    let streams: String = STREAMS
        .iter()
        .map(|(_, calls)| planned.text(calls))
        .collect();
    let judged_text = fs::read_to_string(kept).expect("the listing call copied the judged text");
    assert!(
        judged_text == streams,
        "the judged text is the streams' text"
    );
    assert_eq!(sorted_steps(&case.checked()), whole());
}

/// The last stream's text gets no line feed where it ends at no line end: no further stream follows it.
/// The run passes otherwise, and the last call's last chunk is a line with no end. Standard output
/// holds the judge's report behind that line's last byte, and the text that the judge reads ends with it.
/// A tool that ends each stream's open line puts a line feed there. In the second run a test program of that
/// stream wrote to standard error: the tool's line on that text then starts at a line's start on standard
/// output, behind a line feed that the judge's text does not hold.
#[test]
fn the_last_stream_s_text_that_ends_at_no_line_end_gets_no_line_feed() {
    let open = "a last line that stands open";
    for apart in ["", "a test program's line on standard error\n"] {
        let case = Case::new();
        let mut planned = passing();
        let kept = case.dir.join("judged");
        planned.step("list-tools").keep = Some(kept.clone());
        planned.step("others-doc").chunks.push(out(open.to_owned()));
        if !apart.is_empty() {
            let written = chunk(Writer::Program, apart.to_owned());
            planned.step("others").chunks.push(written);
        }
        let ended = case.judged(&planned, &[]);
        assert_eq!(ended.code, 0, "{apart:?}: {}", ended.err);
        let judged = report(&planned, &ended.out);
        assert_eq!(field(&judged, &["credited"]), &Value::Bool(true));
        let judged_text = fs::read_to_string(kept).expect("the listing call copied the text");
        assert!(judged_text.ends_with(open), "a byte stands behind the text");
        assert_eq!(sorted_steps(&ended.records), whole());
    }
}

/// One line feed stands between two calls of one stream where the first of them leaves its last line
/// open. The calls of a stream write into one file, and the judge reads `Terminated` as a cancel or
/// timeout marker only where it is a line by itself: a call that ends with that word and no line end
/// would hand it to the judge on one line with the next call's first bytes, a line the judge passes
/// over, and the run would be credited. This run passes otherwise: every call ends 0, both listings
/// are whole and every listed test is reported. The first call of the row `library` writes the word
/// behind its last summary, and the row's second call opens with a line of Cargo's that is no header
/// and no outcome. The judge refuses the run for the marker, and each stream's status stays 0.
///
/// The first call of the last stream ends at a carriage return, which is no line feed, so one stands
/// behind it as well; the last stream's last call leaves its last line open, and nothing follows it.
/// Standard output holds those two line feeds beside the calls' texts and the report, and the file the
/// tool hands the judge, which the first listing call copies for the case, holds them beside the
/// streams' texts. A tool that writes no line feed between two calls credits the run; one that takes
/// a carriage return for the end of a line, or that ends the last line of a file's last call, holds
/// another text.
#[test]
fn a_call_that_leaves_its_last_line_open_gets_one_line_feed_ahead_of_its_stream_s_next_call() {
    let case = Case::new();
    let mut planned = passing();
    let kept = case.dir.join("judged");
    planned.step("list-tools").keep = Some(kept.clone());
    let terminated = "Terminated";
    let finished = "    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.05s\n";
    planned
        .step("library")
        .chunks
        .push(out(terminated.to_owned()));
    planned
        .step("library-doc")
        .chunks
        .insert(0, err(finished.to_owned()));
    planned.step("others").chunks.push(out("\r".to_owned()));
    let summary = "finished in 0.00s";
    let last = planned.step("others-doc").chunks.last_mut();
    let last = last.expect("the last call reports its doc tests");
    last.text = last.text.trim_end().to_owned();
    assert!(last.text.ends_with(summary), "{}", last.text);
    let ended = case.judged(&planned, &[]);
    // The report stands behind the open last line of the last stream's text.
    let (_, reported) = ended
        .out
        .rsplit_once(summary)
        .expect("the report follows the last summary");
    let judged = parse(reported.trim()).expect("the judge's report is JSON");
    assert_eq!(
        field(&judged, &["credited"]),
        &Value::Bool(false),
        "the judge credited a run whose text holds the marker"
    );
    assert_eq!(ended.code, 4, "{}", ended.err);
    let reason = word(field(&judged, &["reason"]));
    assert!(
        reason.starts_with("cancel or timeout marker: ") && reason.contains(terminated),
        "{reason}"
    );
    let closed = closing(4, [0, 0, 0, 4]);
    assert!(ended.err.ends_with(&closed), "{}", ended.err);
    let streams = [
        planned.text(&["tools", "library"]),
        planned.text(&["library-doc", "others"]),
        planned.text(&["others-doc"]),
    ]
    .join("\n");
    assert!(streams.contains(&format!("\n{terminated}\n{finished}")));
    let report = format!("{}\n", reported.trim());
    assert!(
        ended.out == planned.text(&BUILD) + &streams + &report,
        "standard output holds the calls' texts, one line feed at each of the two joins, and the report"
    );
    let judged_text = fs::read_to_string(kept).expect("the listing call copied the judged text");
    assert!(
        judged_text == streams,
        "the judged text holds the calls' texts and one line feed at each of the two joins"
    );
    assert_eq!(sorted_steps(&ended.records), whole());
}

/// What a call appends to its stream's file through an open of its own stands ahead of the next call's
/// text, and a line feed behind it where it leaves its last line open. Such an append moves the file's end
/// and not the position of the open file that the calls share. The first call of the row `library` appends
/// `Terminated` so, with no line end, and the first call of the row `others` a whole line. The run passes
/// otherwise, and the judge refuses it for the marker. A tool whose calls write at their shared position
/// loses both texts to the next calls' first bytes, and credits the run.
#[test]
fn what_a_call_appends_through_an_open_of_its_own_stands_ahead_of_its_stream_s_next_call() {
    let case = Case::new();
    let mut planned = passing();
    let kept = case.dir.join("judged");
    planned.step("list-tools").keep = Some(kept.clone());
    let (terminated, line) = ("Terminated", "a line through an open of its own\n");
    planned.step("library").appended = Some(terminated);
    planned.step("others").appended = Some(line);
    let ended = case.judged(&planned, &[]);
    let streams = [
        planned.text(&["tools", "library"]).as_str(),
        terminated,
        "\n",
        planned.text(&["library-doc", "others"]).as_str(),
        line,
        planned.text(&["others-doc"]).as_str(),
    ]
    .concat();
    let judged_text = fs::read_to_string(kept).expect("the listing call copied the judged text");
    assert!(
        judged_text == streams,
        "the judged text holds both appended texts ahead of the next calls' texts"
    );
    let reported = ended
        .out
        .strip_prefix(&(planned.text(&BUILD) + &streams))
        .expect("standard output holds the build step's text and the judged text");
    let judged = parse(reported.trim_end()).expect("the judge's report is JSON");
    assert_eq!(
        field(&judged, &["credited"]),
        &Value::Bool(false),
        "the judge credited a run whose text holds the marker"
    );
    assert_eq!(ended.code, 4, "{}", ended.err);
    assert_eq!(sorted_steps(&ended.records), whole());
}

/// One line feed stands between the two calls of a listing where the first of them leaves its last
/// line open. The calls of a listing write into one file, and the judge reads a test, a footer and a
/// header each as a line by itself. In this run, which passes otherwise, the first call of each listing
/// ends its last footer with no line end, and the second call's first header follows. The judge credits
/// the run and the tool ends 0. A tool that writes no line feed there hands the judge the footer and the
/// header as one line, which is neither, and the judge refuses a sound run.
#[test]
fn a_listing_s_call_that_leaves_its_footer_open_gets_one_line_feed_ahead_of_the_next_call() {
    let case = Case::new();
    let mut planned = passing();
    for step in ["list-tools", "ignored-tools"] {
        let footer = planned.step(step).chunks.last_mut().expect("a footer");
        footer.text = footer.text.trim_end().to_owned();
        assert!(footer.text.ends_with(" benchmarks"), "{}", footer.text);
    }
    let ended = case.judged(&planned, &[]);
    assert_eq!(
        field(&report(&planned, &ended.out), &["credited"]),
        &Value::Bool(true),
        "the judge refused a sound run: {}",
        ended.err
    );
    assert_eq!(ended.code, 0, "{}", ended.err);
    assert!(ended.err.ends_with(&closing(0, [0; 4])), "{}", ended.err);
    assert_eq!(sorted_steps(&ended.records), whole());
}

/// A line feed between two calls that cannot be written is a fault: the tool ends 1 behind a line that
/// names the calls' file, and starts no further call of that stream and no listing. The tool runs under
/// a soft file size limit, and the first call of the row `library` writes as many bytes as the limit
/// with no line feed among them, so the line feed behind them alone passes the limit; the other calls
/// write nothing. A tool that drops the error of that write starts the row's second call.
#[test]
fn a_line_feed_between_two_calls_that_cannot_be_written_ends_the_tool_1_behind_the_file_s_name() {
    let case = Case::new();
    let mut planned = plan(&[], &[], 0);
    let limit = usize::try_from(FILE_LIMIT).expect("the limit is a length");
    planned.step("library").chunks.push(out("z".repeat(limit)));
    let ended = case.ended(case.start_after(&planned, Stdio::piped(), Setting::FileSizeLimited));
    ends_behind(&ended, "cannot write", "File too large (os error 27)");
}

/// A last byte that cannot be read between two calls is a fault as well: the tool ends 1 behind a line
/// that names the calls' file and starts no further call of that stream and no listing. The kernel
/// answers each read of one byte at a named place with `EIO`, as a failing device does, and the first
/// call of the row `library` writes one line; the other calls write nothing. A tool that takes the
/// failed read for a file that ends its last line starts the row's second call.
#[test]
fn a_last_byte_between_two_calls_that_cannot_be_read_ends_the_tool_1_behind_the_file_s_name() {
    let case = Case::new();
    let mut planned = plan(&[], &[], 0);
    planned
        .step("library")
        .chunks
        .push(out("a line\n".to_owned()));
    let ended =
        case.ended(case.start_after(&planned, Stdio::piped(), Setting::OneByteReadsRefused));
    ends_behind(&ended, "cannot read", "Input/output error (os error 5)");
}

/// Holds a run to the fault `fault` with the error `error` on the file of the stream `library` between
/// that stream's two calls: the tool ended 1 behind its one line, which names the file, and started
/// neither the stream's second call nor a listing.
fn ends_behind(ended: &Ended, fault: &str, error: &str) {
    assert_eq!(ended.code, 1, "{}", ended.err);
    let file = format!("{}/library.txt", ended.work());
    assert_eq!(
        ended.err,
        format!("suite-with-selection: {fault} {file}: {error}\n")
    );
    let started = steps(&ended.records);
    let behind = ["library-doc", LIST[0], IGNORED[0]];
    assert!(
        !started.iter().any(|step| behind.contains(&step.as_str())),
        "{started:?}"
    );
}

/// The guard of a case that writes to the file a runner word names and starts the word's binary:
/// `guarded` appends `line` to the file `expected` only where the words `runner` of the runner word
/// are the case's own and `expected` stands where a run of the case's tool keeps the first stream's
/// standard-error file. The words are five; the first is the tools binary the case was built with,
/// by its resolved path; the second is `top`, the top level the case gave the tool; the third and
/// the fourth are the tool's name and its entry word; and the last is `expected`, byte for byte, the
/// file the case
/// itself names beside the file that the stand-in recorded as its call's two streams: a spelling of
/// it that ends in a separator, or in a separator and a dot, is another word, as it is one that the
/// entry refuses. That
/// recorded path is one the tool under test chose, so the guard holds `expected` to the name
/// `tools.err` in a directory that stands directly under `tmp`, the `TMPDIR` the case gave the
/// tool, and that no link names. The guard opens the file for appending, makes none, follows no link and waits for no
/// reader, and it takes the opened file only where it is a regular file with one name, as the
/// runner's entry does; it writes through that open. A word that differs, a file in another place
/// and a file that the guard does not take is the reason `guarded` returns, ahead of any write: a
/// tool that names another file, another top level or another binary in its word then has the case
/// write nowhere and start nothing.
fn guarded(
    runner: &[String],
    top: &Path,
    tmp: &Path,
    expected: &Path,
    line: &str,
) -> Result<(), String> {
    let binary = fs::canonicalize(BINARY)
        .map_err(|error| format!("the tools binary's path does not resolve: {error}"))?;
    let [first, second, name, entry, file] = runner else {
        return Err(format!("the runner word holds {} words", runner.len()));
    };
    if Path::new(first) != binary {
        return Err(format!(
            "the word starts {first}, which is not the case's own binary"
        ));
    }
    if Path::new(second) != top {
        return Err(format!("the word names the top level {second}"));
    }
    if (name.as_str(), entry.as_str()) != ("suite-with-selection", "--test-program-runner") {
        return Err(format!("the word's entry is {name} {entry}"));
    }
    if OsStr::new(file) != expected.as_os_str() {
        return Err(format!("the word names the file {file}"));
    }
    let home = expected.parent().and_then(Path::parent);
    if expected.file_name() != Some(OsStr::new("tools.err")) || home != Some(tmp) {
        return Err(format!(
            "the file {file} is no tools.err of a directory under the case's TMPDIR"
        ));
    }
    let directory = expected.parent().map(fs::symlink_metadata);
    if !directory.is_some_and(|held| held.is_ok_and(|held| held.is_dir())) {
        return Err(format!(
            "the file {file} stands in no directory, or a link names its directory"
        ));
    }
    let unfit =
        |error: io::Error| format!("the stream's file does not stand and take a line: {error}");
    let mut seeded = OpenOptions::new()
        .append(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(expected)
        .map_err(unfit)?;
    let held = seeded.metadata().map_err(unfit)?;
    if !held.is_file() || held.nlink() != 1 {
        return Err(format!(
            "the stream's file {file} is no regular file with one name"
        ));
    }
    seeded.write_all(line.as_bytes()).map_err(unfit)
}

/// [`guarded`] refuses a misdirected word before any write. This case gives it a file of the case's
/// own, which holds no byte, beside a sentinel file, and a word misdirected one way at a time: its
/// file is the sentinel, or the expected file by a spelling that ends in a separator or in a separator
/// and a dot; its binary is another program; its top level is another directory; it
/// holds four words, or six; its third and
/// fourth words are no entry of the tool. Each is refused with its reason, and the sentinel holds
/// its bytes at its modification time, the case's file holds no byte, and the directory holds the
/// entries it held. The case's own word is refused too where a link to the sentinel stands at the
/// expected file's name, and where nothing stands there, and no file is made. With the file in its
/// place the case's own word is taken, and the line stands in the file.
///
/// The guard takes a file as the runner's entry does. A word and a file that agree with each other
/// are refused where the file stands outside the `TMPDIR` the case gave the tool, or under
/// another name than `tools.err`, or in a directory under that `TMPDIR` that is a link to one
/// outside it, and the file there holds its bytes. The case's own word is
/// refused where the expected file has a second name, which holds no byte behind the refusal, and
/// where a FIFO stands at the file's name: the guard returns with no reader on the FIFO, inside
/// the case's limit, where an open that waits for a reader does not return.
#[test]
fn the_guard_of_the_runner_s_case_refuses_a_misdirected_word_before_any_write() {
    let case = Case::new();
    let home = case.tmp.join("work");
    fs::create_dir(&home).expect("the directory is made");
    let [expected, sentinel] = ["tools.err", "sentinel"].map(|name| home.join(name));
    let bytes = "the bytes of the sentinel\n";
    fs::write(&sentinel, bytes).expect("the sentinel is written");
    fs::write(&expected, "").expect("the case's file is made");
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    File::options()
        .write(true)
        .open(&sentinel)
        .and_then(|opened| opened.set_modified(old))
        .expect("the sentinel's time is set");
    let text = |path: &Path| path.to_str().expect("a UTF-8 path").to_owned();
    let binary = fs::canonicalize(BINARY).expect("the tools binary's path resolves");
    let own = [
        text(&binary),
        text(&tree()),
        "suite-with-selection".to_owned(),
        "--test-program-runner".to_owned(),
        text(&expected),
    ];
    let with = |at: usize, word: &str| {
        let mut words = own.to_vec();
        words[at] = word.to_owned();
        words
    };
    let entries = || {
        let mut names: Vec<_> = fs::read_dir(&home)
            .expect("the directory is listed")
            .map(|entry| entry.expect("an entry is read").file_name())
            .collect();
        names.sort_unstable();
        names
    };
    let line = "a line of the case\n";
    let untouched = |what: &str| {
        let held = fs::read_to_string(&sentinel).expect("the sentinel is read");
        assert_eq!(held, bytes, "{what}");
        assert_eq!(modified(&sentinel), old, "{what}");
    };
    let misdirected = [
        (
            with(4, &text(&sentinel)),
            format!("the word names the file {}", sentinel.display()),
        ),
        (
            with(0, "/bin/sh"),
            "the word starts /bin/sh, which is not the case's own binary".to_owned(),
        ),
        (
            with(1, "/another/top"),
            "the word names the top level /another/top".to_owned(),
        ),
        (
            own[..4].to_vec(),
            "the runner word holds 4 words".to_owned(),
        ),
        (
            [&own[..], &[text(&sentinel)]].concat(),
            "the runner word holds 6 words".to_owned(),
        ),
        (
            with(3, "--another-word"),
            "the word's entry is suite-with-selection --another-word".to_owned(),
        ),
        (
            with(2, "another-tool"),
            "the word's entry is another-tool --test-program-runner".to_owned(),
        ),
        (
            with(4, &format!("{}/", text(&expected))),
            format!("the word names the file {}/", expected.display()),
        ),
        (
            with(4, &format!("{}/.", text(&expected))),
            format!("the word names the file {}/.", expected.display()),
        ),
    ];
    let stood = entries();
    let (top, tmp) = (tree(), case.tmp.clone());
    let guard = |words: &[String], file: &Path| guarded(words, &top, &tmp, file, line);
    for (words, reason) in misdirected {
        assert_eq!(guard(&words, &expected), Err(reason.clone()));
        untouched(&reason);
        let held = fs::read(&expected).expect("the case's file is read");
        assert_eq!(held, b"", "{reason}");
        assert_eq!(entries(), stood, "{reason}");
    }
    let outside = case.dir.join("outside").join("work");
    fs::create_dir_all(&outside).expect("the directory outside is made");
    for elsewhere in [outside.join("tools.err"), home.join("other.err")] {
        fs::write(&elsewhere, bytes).expect("the file elsewhere is written");
        let named = text(&elsewhere);
        assert_eq!(
            guard(&with(4, &named), &elsewhere),
            Err(format!(
                "the file {named} is no tools.err of a directory under the case's TMPDIR"
            ))
        );
        let held = fs::read_to_string(&elsewhere).expect("the file elsewhere is read");
        assert_eq!(held, bytes, "{named}");
        fs::remove_file(&elsewhere).expect("the file elsewhere is removed");
    }
    let linked = case.tmp.join("linked");
    std::os::unix::fs::symlink(&outside, &linked).expect("the link to the directory is made");
    let through = linked.join("tools.err");
    fs::write(&through, bytes).expect("the file under the link is written");
    let named = text(&through);
    assert_eq!(
        guard(&with(4, &named), &through),
        Err(format!(
            "the file {named} stands in no directory, or a link names its directory"
        ))
    );
    let held = fs::read_to_string(&through).expect("the file under the link is read");
    assert_eq!(held, bytes, "a file under a link to another directory");
    fs::remove_file(&through).expect("the file under the link is removed");
    fs::remove_file(&linked).expect("the link to the directory is removed");
    let second = home.join("second-name");
    fs::hard_link(&expected, &second).expect("the second name is made");
    assert_eq!(
        guard(&own, &expected),
        Err(format!(
            "the stream's file {} is no regular file with one name",
            expected.display()
        ))
    );
    let held = fs::read(&second).expect("the second name is read");
    assert_eq!(held, b"", "a file with a second name took the line");
    fs::remove_file(&second).expect("the second name is removed");
    fs::remove_file(&expected).expect("the case's file is removed");
    let absent = guard(&own, &expected).expect_err("a name with no entry takes no line");
    assert!(absent.contains("No such file or directory"), "{absent}");
    assert_eq!(entries(), ["sentinel"], "the guard made a file");
    std::os::unix::fs::symlink(&sentinel, &expected).expect("the link is made");
    let linked = guard(&own, &expected).expect_err("a link takes no line");
    assert!(
        linked.starts_with("the stream's file does not stand"),
        "{linked}"
    );
    untouched("a link at the expected file's name");
    fs::remove_file(&expected).expect("the link is removed");
    fifo_at(&expected);
    let (done, wait) = mpsc::channel();
    let (keep, kept) = mpsc::channel();
    let (words, top, tmp, file) = (own.to_vec(), tree(), case.tmp.clone(), expected.clone());
    let opening = std::thread::spawn(move || {
        let _ = done.send(guarded(&words, &top, &tmp, &file, line));
        // A reader that the wait left on the FIFO at its bound stands until the guard has
        // returned from its open.
        drop(kept);
    });
    let unread = answered(&wait, &expected, LIMIT, &keep);
    let unread = unread.expect_err("a FIFO takes no line");
    assert!(unread.contains("No such device or address"), "{unread}");
    opening.join().expect("the guard's thread ends");
    fs::remove_file(&expected).expect("the FIFO is removed");
    fs::write(&expected, "").expect("the case's file is made");
    assert_eq!(guard(&own, &expected), Ok(()));
    let held = fs::read_to_string(&expected).expect("the case's file is read");
    assert_eq!(held, line);
    untouched("the case's own word");
}

/// What the guard's thread sent on `wait` within `bound`, for the row of a FIFO at `fifo`. The
/// row fails at once where that thread ended with no answer: no writer then waits in an open of the
/// FIFO, so nothing opens it, and an open for reading would wait for a writer that never comes.
/// Where the bound passes, the thread may wait in an open of the FIFO for a reader, or may reach
/// that open later. Then, and at no point ahead of the bound, the wait opens the FIFO for
/// reading, with an open that waits for no writer, hands the reader to `kept` and fails the row
/// without waiting for the thread. The reader stays on the FIFO while the receiver of `kept`
/// stands, and the row's writer holds that receiver until its open has returned: an open of the
/// FIFO for writing then ends whenever it is reached, ahead of the bound's end or behind it. The
/// reader lets such an open end and does nothing else: a thread that waits at another place
/// stays there, and where the reader's own open fails, no reader is kept.
fn answered<T>(
    wait: &mpsc::Receiver<T>,
    fifo: &Path,
    bound: Duration,
    kept: &mpsc::Sender<File>,
) -> T {
    match wait.recv_timeout(bound) {
        Ok(answer) => answer,
        Err(RecvTimeoutError::Disconnected) => {
            panic!("the guard's thread ended with no answer for a FIFO at the expected file's name")
        }
        Err(RecvTimeoutError::Timeout) => {
            let reader = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(fifo);
            if let Ok(reader) = reader {
                // The channel holds the reader until its receiver goes; where the receiver is
                // gone, so is the writer that held it.
                let _ = kept.send(reader);
            }
            panic!("the guard waited for a reader of a FIFO at the expected file's name");
        }
    }
}

/// Makes a FIFO at `path`, which no process has open.
fn fifo_at(path: &Path) {
    let mode = rustix::fs::Mode::from_raw_mode(0o600);
    rustix::fs::mkfifoat(rustix::fs::CWD, path, mode).expect("the FIFO is made");
}

/// A FIFO that the case `case` makes in its directory and that no process has open.
fn fifo_of(case: &Case) -> PathBuf {
    let fifo = case.dir.join("fifo");
    fifo_at(&fifo);
    fifo
}

/// The words that [`answered`] fails with for `wait` and the FIFO `fifo` under `bound`, with
/// `keep` for the reader it leaves, or `None` where it took an answer. The wait runs on a thread
/// of its own, and one that does not end in [`LIMIT`] fails the case there. Such a wait can stand in
/// an open of the FIFO that waits for a writer, so this then opens both ends of the FIFO, an open that
/// waits for nobody and ends that one, and gives the thread as long again to end.
fn unanswered(
    wait: mpsc::Receiver<()>,
    fifo: PathBuf,
    bound: Duration,
    keep: mpsc::Sender<File>,
) -> Option<String> {
    let named = fifo.clone();
    let (done, ended) = mpsc::channel();
    let waiting = std::thread::spawn(move || {
        let wait = std::panic::AssertUnwindSafe(|| answered(&wait, &fifo, bound, &keep));
        let _ = done.send(std::panic::catch_unwind(wait).err());
    });
    let Ok(failed) = ended.recv_timeout(LIMIT) else {
        let _both = OpenOptions::new().read(true).write(true).open(named);
        let ended = ended.recv_timeout(LIMIT).is_ok() && waiting.join().is_ok();
        panic!(
            "the wait for the guard's answer did not end in {} seconds; behind an open of the FIFO \
             its thread ended: {ended}",
            LIMIT.as_secs()
        )
    };
    waiting.join().expect("the wait's thread ends");
    let failed = failed?;
    let said = failed
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| failed.downcast_ref::<&str>().map(|said| (*said).to_owned()));
    Some(said.unwrap_or_default())
}

/// The FIFO row of the guard's case fails at once where the guard's thread ended with no answer, as
/// behind a panic in the guard, and opens no FIFO for it. The wait is given a channel whose sender
/// is gone and a FIFO that no process has open: it fails inside the bound of the cases, by the words
/// of the ended thread, and hands no reader on. A wait that opens the FIFO for reading there waits
/// for a writer that never comes, and this case then fails at that bound.
#[test]
fn the_fifo_row_s_wait_fails_at_once_where_the_guard_s_thread_ended_with_no_answer() {
    let case = Case::new();
    let fifo = fifo_of(&case);
    let (done, wait) = mpsc::channel::<()>();
    drop(done);
    let (keep, kept) = mpsc::channel();
    let failed = unanswered(wait, fifo, LIMIT, keep);
    let ended = "the guard's thread ended with no answer for a FIFO at the expected file's name";
    assert_eq!(failed.as_deref(), Some(ended));
    assert!(kept.try_recv().is_err(), "the wait opened the FIFO");
}

/// Where its bound passes, the FIFO row's wait leaves a reader on the FIFO, so a writer that
/// reaches its open of the FIFO only behind the bound ends that open, as one that waits in it
/// when the bound passes does. The wait is given a channel whose sender stands and sends nothing,
/// a FIFO that no process has open, for writing or for reading, and a bound of no time. It fails by
/// the words of the bound that passed, which a wait that read the thread as ended does not say, and
/// inside the bound of the cases, where a wait whose own open waits for a writer does not return.
/// The case takes the reader that the wait handed on. Only behind that it starts the writer, a shell
/// that opens the FIFO for writing and writes nothing: the writer's open is reached behind the wait's
/// end whatever the host's load. The open ends, by the shell's status 0, inside the bound of the
/// cases. The case opens no reader of its own, and holds the wait's until the writer has ended.
#[test]
fn the_fifo_row_s_wait_leaves_a_reader_for_a_writer_that_opens_behind_its_bound() {
    let case = Case::new();
    let fifo = fifo_of(&case);
    let (live, wait) = mpsc::channel::<()>();
    let (keep, kept) = mpsc::channel();
    let failed = unanswered(wait, fifo.clone(), Duration::ZERO, keep);
    drop(live);
    let passed = "the guard waited for a reader of a FIFO at the expected file's name";
    assert_eq!(failed.as_deref(), Some(passed));
    let reader = kept.try_recv().expect("the wait hands its reader on");
    let mut writer = Command::new("sh");
    writer.args(["-c", ": > \"$1\"", "sh"]).arg(&fifo);
    let (status, printed, errors) = ran(writer, "the open that waited for a reader did not end");
    assert_eq!(
        (status.code(), printed.as_str(), errors.as_str()),
        (Some(0), "", ""),
        "{status:?}"
    );
    drop(reader);
}

/// The made program of the runner's case. By the path its first argument gives, it records its
/// environment as the kernel handed it over, its arguments, its working directory and the process that
/// started it, and then it writes a line to standard output and one to standard error and ends 7.
const MADE_PROGRAM: &str = r#"#!/bin/sh
cat "/proc/$$/environ" > "$1.environ"
cat "/proc/$$/cmdline" > "$1.arguments"
readlink "/proc/$$/cwd" > "$1.directory"
echo "$PPID" > "$1.parent"
echo 'made: a line on standard output'
echo 'made: a line on standard error' >&2
exit 7
"#;

/// A test program that Cargo starts through the runner word gets what it gets without the word, but for
/// its standard error. The first stream's call waits ahead of its first chunk until the case has put a
/// line into the stream's standard-error file, which stands by then, and behind that chunk until the
/// case lets the stream end.
/// This case takes the runner word from that stream's recorded call and starts a made program twice, in
/// a directory and with an environment and arguments of the case's own: once as it stands, and once
/// behind the words the runner word declares, as Cargo starts a test program. Both starts go through
/// `env -i`, which hands on the variables in the order of its words, an order that is not the order
/// of their names: the first record holds that order, and the program's two records
/// are equal byte for byte: its environment as the kernel handed it over, the names in their order and
/// the values, its arguments and its working directory. The process that started it is the case in
/// both starts: the entry replaces itself with the program and starts none. In both starts the case
/// reads the program's line on standard output, on that stream alone, and its status, 7. The
/// standard-error line of the first start stands on the
/// case's pipe. The line of the second stands in the stream's standard-error file, behind a line that
/// stood there before the start, and on no pipe, and
/// the tool prints both behind the stream's text once the case lets the stream end. The earlier line
/// stands in the file before the stream prints its first chunk, so the copy that printed that chunk
/// found the file with a line in it and the stream running: a tool that printed a section while its
/// stream runs would print the line there, inside the stream's text.
///
/// The entry fails closed, each time behind one line on the standard error it was started with, with
/// nothing on standard output, no program started and no byte added to the stream's file, but for
/// the line feed that ends a file's open last line ahead of a start that then fails at `execve`
/// itself; a start that the entry refuses ahead of that try adds no byte to such a file. Given no
/// program, it ends 2 behind its usage line. It ends 1 for a file that is absent, for a link to the
/// stream's file, for a FIFO, which it does not wait on, and for a file with a second name. It ends
/// 126 for a program that is absent, for one its user may not run, and for a file that the kernel
/// refuses to run and a shell would read: a text with no interpreter line that says `exit 0`.
#[test]
fn a_program_started_through_the_runner_word_keeps_its_environment_arguments_and_directory() {
    let case = Case::new();
    let mut planned = passing();
    let [seeded, released] = ["seeded", "released"].map(|name| case.dir.join(name));
    let first = planned.step("tools");
    first.after = Some(seeded.clone());
    first.release = Some(released.clone());
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let word = until(
        || {
            case.records().into_iter().find_map(|record| match record {
                Record::Call { step, argv, .. } if step == "tools" => {
                    let at = argv.iter().position(|word| word == "--config")?;
                    argv.get(at + 1).cloned()
                }
                _ => None,
            })
        },
        "the first stream's call recorded no runner word",
    );
    let runner = runner_words(&word);
    // The stream's standard-error file as the case names it, beside the file that the stand-in
    // recorded as its call's two streams. The guard holds the word to it and to the case's own
    // binary ahead of any write there and of any start, and seeds the file with a line.
    let (_, stream) = case.stream_calls();
    let expected = Path::new(&stream).with_extension("err");
    let earlier = "an earlier program's line on standard error\n";
    guarded(&runner, &tree(), &case.tmp, &expected, earlier)
        .expect("the runner word is the case's own");
    let file = expected.as_path();
    let made = case.dir.join("made");
    crate::stand_in::executable(&made, MADE_PROGRAM);
    let record = case.dir.join("record");
    File::create(&seeded).expect("the first stream's start is released");
    let lead = planned.lead();
    let reader = led(reader, &lead);
    let line = "made: a line on standard error\n";
    let path = std::env::var("PATH").expect("PATH is set");
    let run = |ahead: &[String], behind: &[&Path]| {
        let mut command = Command::new("env");
        command
            .arg("-i")
            .args(["ZED=1", "ALPHA=two words", "MIDDLE=3"])
            .arg(format!("PATH={path}"))
            .args(ahead)
            .args(behind)
            .current_dir(case.dir.join("caller"));
        let (status, printed, errors) = ran(command, "the made program did not end");
        let recorded = ["environ", "arguments", "directory", "parent"].map(|part| {
            let part = record.with_extension(part);
            let held = fs::read(&part).ok();
            let _ = fs::remove_file(&part);
            held
        });
        (status.code(), printed, errors, recorded)
    };
    let words = [made.as_path(), record.as_path(), Path::new("a second word")];
    let output = "made: a line on standard output\n";
    let (code, printed, errors, direct) = run(&[], &words);
    assert_eq!(
        (code, printed.as_str(), errors.as_str()),
        (Some(7), output, line)
    );
    assert!(direct.iter().all(Option::is_some), "{direct:?}");
    let order = format!("ZED=1\0ALPHA=two words\0MIDDLE=3\0PATH={path}\0");
    assert_eq!(
        direct[0].as_deref(),
        Some(order.as_bytes()),
        "the program gets its variables in the order of the start's words"
    );
    let case_s_own = format!("{}\n", std::process::id()).into_bytes();
    assert_eq!(direct[3].as_ref(), Some(&case_s_own));
    let (code, printed, errors, through) = run(&runner, &words);
    assert_eq!(
        (code, printed.as_str(), errors.as_str()),
        (Some(7), output, "")
    );
    assert!(
        through == direct,
        "the program's records differ under the runner"
    );
    let held = earlier.to_owned() + line;
    let stands = || fs::read_to_string(file).expect("the stream's file is read");
    assert_eq!(stands(), held);

    // A refusal: the entry's status, its one line on the standard error of its start, nothing on
    // standard output, no record of a started program and the stream's file as it stood.
    let refused = |ahead: &[String], behind: &[&Path], status: i32, said: String| {
        let (code, printed, errors, recorded) = run(ahead, behind);
        assert_eq!(
            (code, printed.as_str(), errors),
            (Some(status), "", said),
            "{behind:?}"
        );
        assert!(recorded.iter().all(Option::is_none), "{recorded:?}");
        assert_eq!(stands(), held, "{behind:?}");
    };
    refused(
        &runner,
        &[],
        2,
        "suite-with-selection: usage: suite-with-selection --test-program-runner FILE PROGRAM \
         [ARGUMENT...]\n"
            .to_owned(),
    );
    let given = |name: &str| {
        let other = case.dir.join(name);
        let mut words = runner[..4].to_vec();
        words.push(other.to_str().expect("a UTF-8 path").to_owned());
        (other, words)
    };
    let unopened = |other: &Path, why: &str| {
        format!(
            "suite-with-selection: cannot open {} for the standard error of {}: {why}\n",
            other.display(),
            made.display()
        )
    };
    let (absent, ahead) = given("absent.err");
    let why = "No such file or directory (os error 2)";
    refused(&ahead, &words, 1, unopened(&absent, why));
    let (link, ahead) = given("link.err");
    std::os::unix::fs::symlink(file, &link).expect("the link is made");
    refused(&ahead, &words, 1, unopened(&link, "it is no regular file"));
    let (fifo, ahead) = given("fifo.err");
    fifo_at(&fifo);
    refused(&ahead, &words, 1, unopened(&fifo, "it is no regular file"));
    let (twice, ahead) = given("twice.err");
    fs::write(&twice, "").expect("the file is made");
    fs::hard_link(&twice, case.dir.join("second-name.err")).expect("the second name is made");
    refused(
        &ahead,
        &words,
        1,
        unopened(&twice, "it has more than one name"),
    );
    let unstarted = |program: &Path, why: &str| {
        format!(
            "suite-with-selection: cannot start {}: {why}\n",
            program.display()
        )
    };
    let missing = case.dir.join("no-program");
    let why = "No such file or directory (os error 2)";
    refused(&runner, &[missing.as_path()], 126, unstarted(&missing, why));
    let barred = case.dir.join("barred");
    fs::write(&barred, MADE_PROGRAM).expect("the file is made");
    let why = "Permission denied (os error 13)";
    refused(
        &runner,
        &[barred.as_path(), record.as_path()],
        126,
        unstarted(&barred, why),
    );
    let text = case.dir.join("text");
    crate::stand_in::executable(&text, "exit 0\n");
    let why = "Exec format error (os error 8)";
    refused(&runner, &[text.as_path()], 126, unstarted(&text, why));
    // A file whose last line stands open. A start that the entry refuses ahead of its try of the
    // replacement, here a program of one name that no file can have, adds no byte to it; a start
    // that fails at `execve` itself has ended that line.
    let (open, ahead) = given("open.err");
    let seeded = "a last line that stands open";
    fs::write(&open, seeded).expect("the file is seeded");
    let stood = || fs::read_to_string(&open).expect("the file is read");
    let long = PathBuf::from("p".repeat(300));
    let why = "File name too long (os error 36)";
    refused(&ahead, &[long.as_path()], 126, unstarted(&long, why));
    assert_eq!(stood(), seeded, "a start refused ahead of its try");
    let why = "No such file or directory (os error 2)";
    refused(&ahead, &[missing.as_path()], 126, unstarted(&missing, why));
    assert_eq!(
        stood(),
        format!("{seeded}\n"),
        "a start that failed at execve"
    );

    File::create(&released).expect("the release is made");
    let (rest, errors) = drained(
        reader,
        started.stderr.take().expect("standard error is a pipe"),
    );
    assert_eq!(ends(&mut started, "the release"), 0, "{errors}");
    let stream = planned.text(&["tools"]) + &marker("tools") + &held;
    assert!((lead + &rest).contains(&stream));
    case.checked();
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
    copied(
        &top,
        &[
            "scripts/test-registry.json",
            "verification/obligations.json",
        ],
    );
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

    let loaded = loaded(&top);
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
/// no judge started: the judge is asked for the architecture `uname` printed and for no other. The build
/// step, the streams and both listings have run by then, so their text stands on standard output with
/// no report behind it.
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
    assert_eq!(ended.out, planned.printed());
    assert_eq!(sorted_steps(&ended.records), whole());
}

/// The tool takes at most 256 bytes of what `uname -m` prints as an architecture, and reads one
/// byte more to see longer output. Output of
/// 257 bytes, a name of 256 letters and a line end, ends the tool 1 behind one line, with its directory
/// removed and no judge started, as output that is no UTF-8 text does: the run's text stands on
/// standard output with no report behind it. Output of 256 bytes, a name of 255 letters and a line end,
/// is within the bound and reaches the judge, which refuses the name as none of its architectures: the
/// judge's line names the 255 letters, and the tool ends with the judge's status behind the closing
/// line.
#[test]
fn uname_output_of_more_than_256_bytes_ends_the_tool_1_and_starts_no_judge() {
    let planned = passing();
    let printing = |letters: usize| format!("#!/bin/sh\necho {}\n", "a".repeat(letters));
    let case = Case::new();
    case.stand_in("uname", &printing(256));
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 1, "{}", ended.err);
    assert_eq!(
        ended.err,
        "suite-with-selection: uname printed more than 256 bytes\n"
    );
    assert_eq!(ended.out, planned.printed());
    assert_eq!(sorted_steps(&ended.records), whole());

    let case = Case::new();
    case.stand_in("uname", &printing(255));
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.code, 2, "{}", ended.err);
    let named = format!("invalid choice: '{}'", "a".repeat(255));
    assert!(ended.err.contains(&named), "{}", ended.err);
    assert!(
        ended.err.ends_with(&closing(2, [0, 0, 0, 2])),
        "{}",
        ended.err
    );
    assert_eq!(ended.out, planned.printed());
}

/// A `uname` that fails is a fault, also where it printed an architecture first: the tool ends 1 behind the
/// line that names its status, and no judge is asked for what a failed command printed.
#[test]
fn a_uname_that_ends_above_0_ends_the_tool_1_with_no_report() {
    let case = Case::new();
    case.stand_in("uname", &format!("#!/bin/sh\necho {ARCH}\nexit 3\n"));
    let planned = passing();
    let ended = case.judged(&planned, &[]);
    assert_eq!(ended.err, "suite-with-selection: uname ended 3\n");
    assert_eq!((ended.code, ended.out), (1, planned.printed()));
    assert_eq!(sorted_steps(&ended.records), whole());
}

/// A stand-in `uname` that runs the command `ahead` and then runs on until a SIGTERM ends it, which it
/// records in the file that `UNAME_SIGNALS` names. By itself it ends as a waiting step of the stand-in
/// Cargo does, 98 once the process that started it is gone and 97 at the cases' limit, and it prints
/// nothing behind `ahead`. A path is data of the script, read from its variable inside double quotes.
fn uname_runs_on(ahead: &str) -> String {
    format!(
        "#!/bin/bash\n\
         trap 'printf \"TERM\\n\" >> \"$UNAME_SIGNALS\"; exit 0' TERM\n\
         parent() {{ local _; read -r _ _ _ seen _ < /proc/$$/stat; }}\n\
         parent; started_by=$seen\n\
         {ahead}\n\
         end=$((SECONDS + STAND_IN_LIMIT))\n\
         while [ \"$SECONDS\" -le \"$end\" ]; do\n\
           parent; [ \"$seen\" = \"$started_by\" ] || exit 98\n\
           sleep 0.05\n\
         done\n\
         exit 97\n"
    )
}

/// A `uname` that has printed more than the tool takes of it is not waited for to its own end,
/// where it ends on SIGTERM. The
/// tool looks at the length of `uname`'s output while `uname` runs, and a length above 256 bytes is
/// the fault then: the tool sends `uname` SIGTERM, waits for it, and ends 1 behind the one line,
/// with no judge started and its directory removed. The stand-in here prints 301 bytes and runs
/// on; it recorded the SIGTERM, so the tool did not wait for the stand-in's own end. A tool that
/// reads the output behind `uname`'s end alone sends it nothing, and the record holds no line.
#[test]
fn uname_that_prints_more_than_256_bytes_and_runs_on_gets_sigterm_and_ends_the_tool_1() {
    let case = Case::new();
    let signals = case.dir.join("uname-signals");
    case.stand_in("uname", &uname_runs_on("printf '%0300d\\n' 0"));
    let planned = passing();
    let mut command = case.command(&tree(), &planned, &[]);
    command
        .env("UNAME_SIGNALS", &signals)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let ended = case.ended(Tool::start(&mut command));
    assert_eq!(ended.code, 1, "{}", ended.err);
    assert_eq!(
        ended.err,
        "suite-with-selection: uname printed more than 256 bytes\n"
    );
    assert_eq!(ended.out, planned.printed());
    assert_eq!(
        fs::read_to_string(&signals).ok().as_deref(),
        Some("TERM\n"),
        "the tool sent uname SIGTERM while it ran"
    );
    assert_eq!(sorted_steps(&ended.records), whole());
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
    skip(&mut targets, &skipped);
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

/// A stream's call that SIGKILL ended has the status a shell gives it, 137, for its stream, for the
/// suite, for the judge and for the tool.
#[test]
fn a_suite_that_a_signal_ended_ends_the_tool_with_128_and_the_signal() {
    let case = Case::new();
    let mut planned = passing();
    planned.step("tools").signal = Some(libc::SIGKILL);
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
/// ends with it though the suite passed. The cut stands at the end of the joined listing, in the text of
/// its second call.
#[test]
fn a_listing_the_judge_cannot_read_ends_with_the_judge_s_status() {
    let case = Case::new();
    let mut planned = passing();
    let listed = run_by(&workspace(committed()), &["others", "others-doc"]);
    let target = &listed.last().expect("the selection holds a target").0;
    let cut = planned
        .step("list-others")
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

/// A listing whose call fails is no listing, whatever it printed: where each listing is whole, so that
/// the judge credits the run, and a call of one of the two ends nonzero, the tool ends with the listing's
/// status, the first above 0 of its two calls, and standard error holds what both calls printed. In
/// the first row the first call of the listing fails alone; in the second both calls of the listing
/// fail and the first one's status stands; in the third the second call of the ignored listing fails
/// alone. In the fourth a call of each listing fails: standard error holds the listing's text and then
/// the ignored listing's, the closing line names both statuses, and the tool ends with the listing's,
/// which stands ahead of the ignored listing's. In the fifth the suite ends 101 beside two failed
/// listings, each line of it passing, so the judge refuses the run for that status: the tool ends
/// with the suite's status, ahead of the listings' and of the judge's, and the closing line names the
/// four, each another number. In the last two the suite ends 0 and reports a required test ignored, so
/// the judge refuses the run with its status 1: beside a failed call of the listing in one, and of the
/// ignored listing in the other, the tool ends with that listing's status, ahead of the judge's.
#[test]
fn a_listing_that_ends_nonzero_ends_the_tool_with_its_status_behind_its_text() {
    let complete = workspace(committed());
    let mut skipping = complete.clone();
    skip(&mut skipping, &control());
    for (targets, suite, exits, status, statuses) in [
        (&complete, 0, [7, 0, 0, 0], 7, [0, 7, 0, 0]),
        (&complete, 0, [8, 7, 0, 0], 8, [0, 8, 0, 0]),
        (&complete, 0, [0, 0, 0, 9], 9, [0, 0, 9, 0]),
        (&complete, 0, [0, 7, 9, 8], 7, [0, 7, 9, 0]),
        (&complete, 101, [0, 7, 0, 9], 101, [101, 7, 9, 4]),
        (&skipping, 0, [7, 0, 0, 0], 7, [0, 7, 0, 1]),
        (&skipping, 0, [0, 0, 0, 9], 9, [0, 0, 9, 1]),
    ] {
        let case = Case::new();
        let mut planned = plan(targets, &[], suite);
        let mut printed = String::new();
        for (listing, exits) in [(LIST, &exits[..2]), (IGNORED, &exits[2..])] {
            for (step, exit) in listing.into_iter().zip(exits) {
                let failing = planned.step(step);
                failing.exit = *exit;
                if *exit != 0 {
                    let line = format!("error: the stand-in {step} failed\n");
                    failing.chunks.push(err(line));
                }
            }
            if exits.iter().any(|exit| *exit != 0) {
                printed.push_str(&planned.text(&listing));
            }
        }
        let ended = case.judged(&planned, &[]);
        assert_eq!(ended.code, status, "{exits:?}: {}", ended.err);
        assert_eq!(
            field(&report(&planned, &ended.out), &["credited"]),
            &Value::Bool(statuses[3] == 0),
            "{exits:?}"
        );
        assert!(ended.err.starts_with(&printed), "{exits:?}");
        assert!(
            ended.err.ends_with(&closing(status, statuses)),
            "{exits:?}: {}",
            ended.err
        );
    }
}

/// Copies the judge's files to `top` with the first ordinary row of the library in the registry turned
/// into a quarantine whose last day has passed, and returns the judge's line on that policy gap.
fn with_a_gap(top: &Path) -> String {
    let registry = "scripts/test-registry.json";
    copied(
        top,
        &[
            registry,
            "scripts/test-inventory.json",
            "verification/obligations.json",
        ],
    );
    let place = top.join(registry);
    let text = fs::read_to_string(&place).expect("the registry is read");
    let mut held = parse(&text).expect("the registry is JSON");
    let Value::Object(object) = &mut held else {
        panic!("the registry is an object");
    };
    let Some(Value::Array(rows)) = object.get_mut("rows") else {
        panic!("the registry holds its rows");
    };
    let is = |row: &Value, key: &str, text: &str| member(row, key).is_some_and(|v| word(v) == text);
    let row = rows
        .iter_mut()
        .find(|row| is(row, "cfg", "ordinary") && is(row, "target", LIBRARY))
        .expect("the library has an ordinary row");
    let id = word(field(row, &["id"])).to_owned();
    let Value::Object(row) = row else {
        panic!("a row is an object");
    };
    for (key, text) in [
        ("class", "flaky-quarantine"),
        ("cause", "flaky: the case fails one run in many"),
        ("ticket", "steady-the-case"),
        ("recipe", "bash scripts/tool.sh reproduce-test"),
        ("first_failure", "the workspace lane's first red run"),
        ("date", "2026-06-10"),
        ("expiry", "2026-09-01"),
    ] {
        row.insert(key, Value::String(Text::from(text)));
    }
    fs::write(&place, line(&held)).expect("the registry is written");
    format!("select-tests: policy gap: {id} expired on 2026-09-01\n")
}

/// A failed listing whose text ends at no line end gets one, so the tool's own next line starts at a line's
/// start. The judge's line on a policy gap of the registry stands behind that line end and ahead of the
/// closing line, which is the last. The tool runs over a top whose registry has that gap, and the line of a
/// further one, which the checkout's own registry can have, is passed over.
#[test]
fn a_failed_listing_that_leaves_its_last_line_open_gets_a_line_feed_ahead_of_the_tool_s_line() {
    let case = Case::new();
    let top = case.dir.join("tree");
    let gap = with_a_gap(&top);
    let mut planned = passing();
    let failing = planned.step(LIST[1]);
    failing.exit = 7;
    failing.chunks.push(err("error: the listing failed".into()));
    let ended = case.ended(case.start_in(&top, &planned, &[]));
    assert_eq!(ended.code, 7, "{}", ended.err);
    let printed = planned.text(&LIST);
    assert!(printed.ends_with("error: the listing failed"));
    let closed = closing(7, [0, 7, 0, 0]);
    let behind = ended
        .err
        .strip_prefix(&format!("{printed}\n"))
        .expect("the listing's text stands first and ends its line");
    let own: String = behind
        .split_inclusive('\n')
        .filter(|line| *line == gap || !line.starts_with("select-tests: policy gap: "))
        .collect();
    assert_eq!(own, format!("{gap}{closed}"), "{behind}");
}

/// A test filter that the caller gives ahead of `--` goes to every call: the build step's, the streams'
/// and both listings', so the listings lack the tests it leaves out as the run does. The judge refuses
/// the run all the same: the summary of each target counts the tests the filter left out, and the
/// ordinary judgment takes no count but 0. Here the filter leaves out one test of the last target of
/// the last stream's `--tests` call, which no listing names and whose summary counts it.
#[test]
fn a_test_filter_ahead_of_the_separator_ends_with_the_judge_s_refusal() {
    let case = Case::new();
    let mut planned = passing();
    let run = run_by(&workspace(committed()), &["others"]);
    let target = &run.last().expect("the call runs a target").0;
    let summary = planned
        .step("others")
        .chunks
        .last_mut()
        .expect("the call holds a chunk");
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
    held_to(
        &ended,
        &Named::plain(&ended),
        &[
            ("build-tools", "test -p kestrike-tools --no-run a_filter"),
            (
                "build-others",
                "test --workspace --exclude kestrike-tools --no-run a_filter",
            ),
            (
                "tools",
                "test -p kestrike-tools --test tools --no-fail-fast --config @ a_filter",
            ),
            (
                "library",
                "test -p kestrike-tools --lib --no-fail-fast --config @ a_filter",
            ),
            (
                "library-doc",
                "test -p kestrike-tools --doc --no-fail-fast a_filter",
            ),
            (
                "others",
                "test --workspace --exclude kestrike-tools --tests --no-fail-fast --config @ a_filter",
            ),
            (
                "others-doc",
                "test --workspace --exclude kestrike-tools --exclude no-python --exclude unit-test-attribute --doc --no-fail-fast a_filter",
            ),
            ("list-tools", "test -p kestrike-tools a_filter -- --list"),
            (
                "list-others",
                "test --workspace --exclude kestrike-tools a_filter -- --list",
            ),
            (
                "ignored-tools",
                "test -p kestrike-tools a_filter -- --list --ignored",
            ),
            (
                "ignored-others",
                "test --workspace --exclude kestrike-tools a_filter -- --list --ignored",
            ),
        ],
    );
}

/// The caller reads what the build step and the first stream have printed while each still runs. The
/// build step's first call prints its line and waits for a file this case makes once it has read that
/// line from the tool. The first stream then prints its first target's header and waits for a second
/// file, which the case makes once it has read the rest of the build step's text and that header. A tool
/// that printed nothing until a step had ended would leave the stand-in call to end 97 unreleased.
///
/// The two calls of the build step and of a listing run one after the other. While the build step's
/// first call waits, the record holds no second call. The listing's first call marks its first chunk
/// and waits for a third file, and the record holds no second call of the listing when the case, having
/// seen the mark, makes that file.
///
/// While the first stream waits, the tool holds its output pipe under two descriptors, the caller's and
/// the second open that it keeps, and the stream's call holds it under none. A tool that opens the pipe
/// for each piece holds one, and an open without `O_CLOEXEC` shows in the call.
#[test]
fn the_suite_s_text_is_printed_while_the_suite_runs() {
    let case = Case::new();
    let mut planned = passing();
    let [built, released, listing, listed] =
        ["built", "released", "listing", "listed"].map(|name| case.dir.join(name));
    planned.step("build-tools").release = Some(built.clone());
    planned.step("tools").release = Some(released.clone());
    let list = planned.step("list-tools");
    list.ready = Some(listing.clone());
    list.release = Some(listed.clone());
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let first = planned.of("build-tools").chunks[0].text.clone();
    let reader = led(reader, &first);
    assert_eq!(steps(&case.records()), ["build-tools"]);
    File::create(&built).expect("the build step's release is made");
    let lead = planned.lead();
    let reader = led(reader, &lead[first.len()..]);
    let ([call, ..], _) = case.stream_calls();
    let printed = fs::read_link(format!("/proc/{}/fd/1", started.id())).expect("the pipe is named");
    let holds = |pid: u32| {
        fs::read_dir(format!("/proc/{pid}/fd"))
            .expect("the process's descriptors are listed")
            .flatten()
            .filter(|entry| fs::read_link(entry.path()).is_ok_and(|link| link == printed))
            .count()
    };
    assert_eq!([started.id(), call].map(holds), [2, 0], "the output pipe");
    File::create(&released).expect("the stream's release is made");
    let errors = started.stderr.take().expect("standard error is a pipe");
    let read = std::thread::spawn(move || drained(reader, errors));
    until(|| listing.exists().then_some(()), "no listing started");
    let called = steps(&case.records());
    assert!(
        !called.iter().any(|step| step == "list-others"),
        "{called:?}"
    );
    File::create(&listed).expect("the listing's release is made");
    let (rest, errors) = read.join().expect("the tool's streams are read");
    assert_eq!(ends(&mut started, "the release"), 0, "{errors}");
    assert_eq!(
        field(&report(&planned, &(lead + &rest)), &["credited"]),
        &Value::Bool(true)
    );
    assert_eq!(
        fs::read_dir(&case.tmp)
            .expect("the tool's TMPDIR is listed")
            .count(),
        0
    );
}

/// On SIGTERM, SIGINT or SIGHUP the tool sends the signal once to each Cargo it runs, waits for each,
/// starts no further call of a stream and no listing, removes its files and ends 128 plus the signal.
/// The three streams run when the signal comes. The first call of each records each signal it gets and
/// ends 0 half a second after one, where it would run ten minutes: each got one, and the tool leaves none
/// of the three behind when it ends, so it waited for each.
///
/// A stop that comes behind the streams, while the first call of the first listing runs, reaches that
/// call once and ends the tool: the record holds the calls of the streams, that one call of the listing
/// and its one signal, and no second call of the listing and no call of the ignored listing. Standard
/// output holds the run's text and no report. The tool leaves that call behind neither. A tool that
/// waited for a listing's call with no look at
/// the stop record would send it nothing, and the case's wait for the tool's end would reach its limit.
#[test]
fn a_stop_signal_reaches_the_running_suite_once_and_leaves_no_file() {
    for (number, name) in [
        (libc::SIGTERM, "TERM"),
        (libc::SIGINT, "INT"),
        (libc::SIGHUP, "HUP"),
    ] {
        let case = Case::adopting();
        let mut planned = passing();
        planned.held(&case.dir);
        let mut started = case.start(&planned, &[]);
        let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
        let reader = led(reader, &planned.lead());
        let (streams, _) = case.stream_calls();
        assert!(signal(started.id(), number), "{name}");
        let code = ends_behind_calls(&mut started, name, streams);
        let err = rest(started.stderr.take().expect("standard error is a pipe"));
        assert_eq!((code, rest(reader).as_str()), (128 + number, ""), "{err}");
        assert_eq!(err, stopped(number));
        assert_eq!(sorted_steps(&case.checked()), ended_in_streams(name));
    }

    // A stop behind the streams: the first call of the first listing marks its first chunk and
    // would run ten minutes more.
    let case = Case::adopting();
    let mut planned = passing();
    let listing = case.dir.join("listing");
    let list = planned.step("list-tools");
    list.trap = true;
    list.sleep = Some(LONG);
    list.ready = Some(listing.clone());
    let mut started = case.start(&planned, &[]);
    let out = started.stdout.take().expect("standard output is a pipe");
    let err = started.stderr.take().expect("standard error is a pipe");
    let read = std::thread::spawn(move || drained(out, err));
    until(|| listing.exists().then_some(()), "no listing started");
    let called = case.records().into_iter().find_map(|record| match record {
        Record::Call { step, pid, .. } if step == "list-tools" => Some(pid),
        _ => None,
    });
    let called = [called.expect("the listing's call is recorded")];
    assert!(signal(started.id(), libc::SIGTERM));
    let code = ends_behind_calls(&mut started, "TERM while a listing runs", called);
    let (out, err) = read.join().expect("the tool's streams are read");
    assert_eq!(code, 128 + libc::SIGTERM, "{err}");
    assert!(out == planned.printed(), "the run's text and no report");
    assert_eq!(err, stopped(libc::SIGTERM));
    let mut behind: Vec<&str> = STREAMS
        .iter()
        .flat_map(|(_, calls)| calls.iter().copied())
        .chain(["list-tools", "signal TERM"])
        .collect();
    behind.sort_unstable();
    let expected: Vec<&str> = BUILD.into_iter().chain(behind).collect();
    assert_eq!(sorted_steps(&case.checked()), expected);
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
    let case = Case::adopting();
    let mut planned = passing();
    planned.held(&case.dir);
    let mut started = case.start_after(&planned, Stdio::piped(), Setting::SigintIgnored);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let reader = led(reader, &planned.lead());
    let (streams, _) = case.stream_calls();
    assert!(signal(started.id(), libc::SIGINT));
    until(
        || (!pending(started.id(), libc::SIGINT)).then_some(()),
        "SIGINT stayed pending for the tool",
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(signal(started.id(), libc::SIGTERM));
    let code = ends_behind_calls(&mut started, "TERM behind an ignored INT", streams);
    let err = rest(started.stderr.take().expect("standard error is a pipe"));
    assert_eq!(
        (code, rest(reader).as_str()),
        (128 + libc::SIGTERM, ""),
        "{err}"
    );
    assert_eq!(err, stopped(libc::SIGTERM));
    assert_eq!(sorted_steps(&case.checked()), ended_in_streams("TERM"));
}

/// A caller that has stopped reading leaves the tool with a full pipe on standard output, and a stop
/// signal then still reaches each of the three streams once and ends the tool 128 plus the signal, with
/// no file left. This case reads nothing and sends a stop signal once the pipe refuses more data and the
/// tool has more of the first stream's text to write. The first three forms send a signal each, and the
/// first call of each stream records the one it got: the tool sends on the signal that came. The build
/// step prints nothing here, so the tool writes the first stream's text alone. In the first two forms
/// the first stream prints four times the pipe's size at once. In the third it prints the bytes at
/// which the pipe refuses more, then one line more once the pipe does, and the case sends the signal when
/// the tool's position on the stream's file stands behind that line: the tool has read the line and has a
/// write to start that could move nothing. Where standard error is a pipe of its own the tool's line
/// stands there; where both streams are the one full pipe the tool ends without it. The pipe is this
/// case's own, made ahead of the plan, so the bytes the plan fills are those the pipe takes from the
/// tool: a host gives a pipe 64 KiB or, past its user's limit, 8 KiB.
///
/// The fourth form is the first with one byte of the case's in the pipe ahead of the tool's start. Where
/// a page is 4096 bytes no piece of the tool shares a buffer with that byte, so a pipe of 64 KiB refuses
/// at 61,441 bytes and never holds its size: a case that waits for the size waits there to its limit.
///
/// Each form sends its signal behind the tool's first read of the first stream, which prints behind the
/// traps of all three calls: a pipe of one buffer refuses by the case's byte alone, ahead of them.
#[test]
fn a_stop_signal_reaches_the_suite_while_nobody_reads_what_the_tool_prints() {
    for (form, one_pipe, flood, ahead, number, name) in [
        ("two pipes", false, true, "", libc::SIGTERM, "TERM"),
        ("one pipe", true, true, "", libc::SIGINT, "INT"),
        (
            "a pipe filled to its refusal",
            false,
            false,
            "",
            libc::SIGHUP,
            "HUP",
        ),
        (
            "a pipe that holds one byte ahead of the tool's start",
            false,
            true,
            "+",
            libc::SIGTERM,
            "TERM",
        ),
    ] {
        let case = Case::adopting();
        let released = case.dir.join("released");
        let (output, mut write) = pipe();
        let size = pipe_size(&output);
        let more = "one line more\n";
        let mut planned = passing();
        planned.held(&case.dir);
        planned.quiet_build();
        let mut first = "the suite prints a line that nobody reads\n".repeat(size);
        first.truncate(if flood {
            4 * size
        } else {
            holds(&output, &write)
        });
        let stream = planned.step("tools");
        if flood {
            stream.chunks.insert(0, out(first.clone()));
        } else {
            stream.chunks.insert(0, out(more.to_owned()));
            stream.chunks.insert(0, out(first.clone()));
            stream.release = Some(released.clone());
            stream.sleep_behind = 1;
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
        write
            .write_all(ahead.as_bytes())
            .expect("the empty pipe takes a byte");
        let duplicate = write
            .try_clone()
            .expect("the pipe's write end is duplicated");
        let mut started = case.start_on(&planned, write, second);
        assert_eq!(pipe_size(&output), size, "{form}");
        let held = if flood {
            refused_at(&output, duplicate)
        } else {
            // The tool can stand between two writes with no slot of the pipe free and room in its last page.
            drop(duplicate);
            until(
                || (unread(&output) == first.len()).then_some(first.len()),
                "the pipe did not take the first stream's text",
            )
        };
        let (streams, file) = case.stream_calls();
        until(
            || position(started.id(), &file).filter(|read| *read > 0),
            "the tool read nothing of the first stream",
        );
        if !flood {
            File::create(&released).expect("the release is made");
            let behind = u64::try_from(held + more.len()).expect("a file position");
            until(
                || (position(started.id(), &file) == Some(behind)).then_some(()),
                "the tool did not read the released line",
            );
        }
        assert!(signal(started.id(), number), "{form}");
        let code = ends_behind_calls(&mut started, &format!("{name}, {form}"), streams);
        let err = errors.map(rest);
        assert_eq!(code, 128 + number, "{form}: {err:?}");
        let text = rest(output);
        assert_eq!(text.len(), held, "{form}");
        assert!(
            text == format!("{ahead}{}", &first[..held - ahead.len()]),
            "{form}"
        );
        assert_eq!(err, (!one_pipe).then(|| stopped(number)), "{form}");
        assert_eq!(
            sorted_steps(&case.checked()),
            ended_in_streams(name),
            "{form}"
        );
    }
}

/// A second open of the pipe behind the write end `end`, for writes that wait for no room.
fn second_open(end: &File) -> File {
    File::options()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(format!("/proc/self/fd/{}", end.as_raw_fd()))
        .expect("the pipe opens a second time")
}

/// The pages that [`contended`] frees at most ahead of its end.
const PAGES: usize = 1024;

/// Frees the full pipe `output` page by page and fills each page again through `filler`, a second open
/// of the pipe that does not block, while the tool `pid` has text to write there on its descriptor 1.
/// The tool polls that pipe and then writes, and the fill comes a while behind the free, so that it can
/// take the room between the two: by the page's number from none to 16 microseconds, about
/// the time in which an idle host wakes the tool, and at every other page to 192, for a host that is
/// slower. The host's timing decides whether a page is taken there. Once
/// the pipe is full again and the tool sleeps, `contended` looks where. It returns that place, behind
/// the look that finds the tool in a `write` on the descriptor the case gave it, which it then leaves
/// asleep, and else behind [`PAGES`] pages.
///
/// # Panics
///
/// The case is not reached: the host refuses the look, or the tool does not come to rest in [`LIMIT`].
fn contended(mut output: &File, mut filler: &File, pid: u32) -> Asleep {
    let mut page = [0; libc::PIPE_BUF];
    for freed in 0.. {
        let limit = Instant::now() + LIMIT;
        let at = loop {
            let seen = asleep(pid, 1);
            let seen = seen.unwrap_or_else(|error| {
                panic!("not reached: the host refuses the look at the tool's system call: {error}")
            });
            if let (false, Some(at)) = (takes(filler), seen) {
                break at;
            }
            assert!(
                Instant::now() < limit,
                "not reached: the tool sleeps on no full pipe behind {freed} pages: {seen:?}"
            );
            std::thread::yield_now();
        };
        if at == Asleep::InWrite || freed == PAGES {
            return at;
        }
        output.read_exact(&mut page).expect("a page is freed");
        let step = u32::try_from(freed / 2 % 64).expect("a step below 64");
        let unit = if freed % 2 == 0 { 250 } else { 3_000 };
        let fill = Instant::now() + Duration::from_nanos(unit) * step;
        while Instant::now() < fill {
            std::hint::spin_loop();
        }
        if let Err(error) = filler.write_all(&page) {
            assert_eq!(error.kind(), io::ErrorKind::WouldBlock, "{error}");
        }
    }
    unreachable!("the loop returns behind its last page")
}

/// A stop signal ends the tool with 128 plus its number also while another process keeps the tool's
/// output pipe full. A `poll` that reports room says nothing of the write behind it where another
/// writer takes that room between the two: on a descriptor that blocks, that write sleeps until the
/// pipe's reader takes data, and a stop signal that arrives then is read when it returns. The case
/// holds a second writer on the tool's standard output and frees the pipe page by page, as
/// [`contended`] does, while the first stream's text is longer than the pages it frees. It is reached
/// where the tool sleeps in such a write, or where it polls a second open of the pipe that does not
/// block behind every page. Then nobody reads, and SIGTERM goes to the tool: the tool ends 143 with its
/// line on standard error, each of the three calls that ran has got the signal once and been waited for,
/// and no file is left. The descriptor that the case gave the tool keeps its file status flags: another
/// process can hold the same open pipe, and its writes would fail under a flag of the tool's.
#[test]
fn a_stop_signal_ends_the_tool_while_another_writer_keeps_its_output_pipe_full() {
    let case = Case::adopting();
    let (output, write) = pipe();
    let kept = write
        .try_clone()
        .expect("the pipe's write end is duplicated");
    let flags = status_flags(&kept);
    let filler = second_open(&kept);
    let mut planned = passing();
    planned.held(&case.dir);
    planned.quiet_build();
    let text = PAGES * libc::PIPE_BUF + 2 * pipe_size(&output);
    let line = "the suite prints a line beside another writer\n";
    let first = line.repeat(text / line.len() + 1);
    planned.step("tools").chunks.insert(0, out(first));
    let (errors, second) = pipe();
    let mut started = case.start_on(&planned, write, second);
    let (streams, _) = case.stream_calls();
    let at = contended(&output, &filler, started.id());
    assert_ne!(
        at,
        Asleep::OnGiven,
        "not reached: no page of {PAGES} was taken between the tool's poll and its write"
    );
    assert!(signal(started.id(), libc::SIGTERM));
    let code = ends_behind_calls(
        &mut started,
        "TERM beside another writer of its output pipe",
        streams,
    );
    let err = rest(errors);
    assert_eq!((code, err), (128 + libc::SIGTERM, stopped(libc::SIGTERM)));
    assert_eq!(status_flags(&kept), flags, "the caller's descriptor");
    assert_eq!(sorted_steps(&case.checked()), ended_in_streams("TERM"));
}

/// The same end where the pipe is full behind the `poll` whatever the host's timing. The kernel refuses
/// each `poll` of the tool, behind which the tool writes at once, as it does behind a `poll` that
/// reported room which another writer took, and the case has filled the pipe ahead of the tool's start.
/// Once the tool has opened that pipe again, for its first write, and pauses behind a write that the
/// pipe refused, SIGTERM ends it 143. A write on the descriptor that the case gave the tool sleeps there,
/// whatever the tool polls, and a tool that tries again with no pause does not sleep.
///
/// The second run gives the tool a write end in packet mode. An open that takes that mode over and loses
/// `O_NONBLOCK` sleeps in its write.
#[test]
fn a_stop_signal_ends_the_tool_where_its_output_pipe_is_full_behind_the_poll() {
    for packets in [false, true] {
        let case = Case::adopting();
        let (output, write) = pipe();
        if packets {
            packet_mode(&write);
        }
        let filled = filled(&second_open(&write));
        let mut planned = passing();
        planned.held(&case.dir);
        planned.quiet_build();
        let mut started = case.start_after(&planned, Stdio::from(write), Setting::PollsRefused);
        let (streams, _) = case.stream_calls();
        until(
            || reopened(started.id(), 1).then_some(()),
            "the tool did not open its output pipe again",
        );
        until(
            || sleeps_and_wakes(started.id()).then_some(()),
            "the tool did not pause behind a write that the full pipe refused",
        );
        assert!(signal(started.id(), libc::SIGTERM));
        let code = ends_behind_calls(
            &mut started,
            &format!("TERM behind a poll that another writer outran, packets: {packets}"),
            streams,
        );
        let err = rest(started.stderr.take().expect("standard error is a pipe"));
        // The pipe of standard error is empty, so it takes the line of the stop with no `poll`.
        assert_eq!((code, err), (128 + libc::SIGTERM, stopped(libc::SIGTERM)));
        assert_eq!(unread(&output), filled, "the pipe holds the case's bytes");
        assert_eq!(sorted_steps(&case.checked()), ended_in_streams("TERM"));
    }
}

/// A piece that the full pipe refuses is written again in its place: the caller gets every byte once and
/// in order. The kernel refuses each `poll` of the tool, so it writes into a pipe of one page at once,
/// and the case reads only once the tool has read the first stream's text. A tool that goes on to the
/// next piece behind `EAGAIN` loses bytes.
#[test]
fn a_piece_that_the_full_output_pipe_refuses_is_written_again_in_its_place() {
    let case = Case::new();
    let planned = passing();
    let (output, write) = pipe();
    let page = libc::c_int::try_from(libc::PIPE_BUF).expect("a page's bytes");
    // SAFETY: `fcntl` with `F_SETPIPE_SZ` takes the pipe's descriptor and an integer.
    let size = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, page) };
    assert!(size >= page, "{}", io::Error::last_os_error());
    let mut started = case.start_after(&planned, Stdio::from(write), Setting::PollsRefused);
    let (_, file) = case.stream_calls();
    until(
        || (position(started.id(), &file)? > 0).then_some(()),
        "the tool did not read the first stream's text",
    );
    let errors = started.stderr.take().expect("standard error is a pipe");
    let (out, err) = drained(output, errors);
    let code = ends(&mut started, "its text's end");
    assert_eq!((code, err), (0, closing(0, [0; 4])));
    assert_eq!(
        field(&report(&planned, &out), &["credited"]),
        &Value::Bool(true)
    );
    case.checked();
}

/// The kernel refuses the tool's second open of its output pipe with `EMFILE`, as where a process has no
/// descriptor left, and the tool writes on the descriptor it was given. The case holds a page in the pipe
/// and reads nothing. The tool fills the rest, a page at a time, and sleeps in `poll` on that descriptor,
/// where SIGTERM ends it 143. A tool that takes the refused open as a failure does not get there, and one
/// that writes without a `poll`, or a piece of more than `PIPE_BUF` bytes, sleeps in `write`.
#[test]
fn a_stop_signal_ends_the_tool_that_is_refused_a_second_open_of_its_output_pipe() {
    let case = Case::adopting();
    let (output, mut write) = pipe();
    let size = pipe_size(&output);
    let ahead = ".".repeat(libc::PIPE_BUF);
    write
        .write_all(ahead.as_bytes())
        .expect("the pipe takes a page");
    let mut planned = passing();
    planned.held(&case.dir);
    planned.quiet_build();
    let text = "the suite prints a line that nobody reads\n".repeat(size);
    planned.step("tools").chunks.insert(0, out(text.clone()));
    let duplicate = write
        .try_clone()
        .expect("the pipe's write end is duplicated");
    let mut started = case.start_after(&planned, Stdio::from(write), Setting::SecondOpensRefused);
    let (streams, _) = case.stream_calls();
    let held = refused_at(&output, duplicate);
    let at = until(
        || asleep(started.id(), 1).expect("the host shows the tool's system call"),
        "the tool does not sleep on its full pipe",
    );
    assert_eq!(at, Asleep::OnGiven);
    assert!(signal(started.id(), libc::SIGTERM));
    let code = ends_behind_calls(
        &mut started,
        "TERM with no second open of its output pipe",
        streams,
    );
    let err = rest(started.stderr.take().expect("standard error is a pipe"));
    assert_eq!((code, err), (128 + libc::SIGTERM, stopped(libc::SIGTERM)));
    assert!(rest(output) == ahead + &text[..held - libc::PIPE_BUF]);
    assert_eq!(sorted_steps(&case.checked()), ended_in_streams("TERM"));
}

/// A reader of an output pipe in packet mode gets the tool's pieces apart: its reads cut the text where
/// the build step's text ends. A second open that loses the caller's packet mode joins the pieces. One call
/// of the build step prints and the other nothing, so the text that the case waits for is two packets: a
/// packet takes a buffer of its own, and a user past its limit of pipe memory gets a pipe of two.
#[test]
fn a_reader_of_an_output_pipe_in_packet_mode_gets_the_tool_s_pieces_apart() {
    let case = Case::new();
    let mut planned = passing();
    planned.held(&case.dir);
    planned.step(BUILD[1]).chunks.clear();
    let (mut output, write) = pipe();
    packet_mode(&write);
    let (errors, second) = pipe();
    let mut started = case.start_on(&planned, write, second);
    let lead = planned.lead();
    until(
        || (unread(&output) == lead.len()).then_some(()),
        "the pipe does not hold the tool's lead",
    );
    let (mut read, mut cuts) = (vec![0; lead.len()], vec![0]);
    while let Some(&at) = cuts.last().filter(|&&at| at < lead.len()) {
        cuts.push(at + output.read(&mut read[at..]).expect("a packet is read"));
    }
    assert_eq!(String::from_utf8_lossy(&read), lead);
    let built = planned.text(&BUILD).len();
    assert!(cuts.contains(&built), "{built} is none of {cuts:?}");
    assert!(signal(started.id(), libc::SIGTERM));
    let code = ends(&mut started, "TERM behind its packets");
    assert_eq!(
        (code, rest(errors)),
        (128 + libc::SIGTERM, stopped(libc::SIGTERM))
    );
    case.checked();
}

/// A write to a stream that the caller has closed fails, and the tool then ends each call it runs before
/// it ends itself: it sends each SIGTERM once, waits for each, removes its files and ends 1 behind the
/// error's line. This case reads the tool's text up to the first stream's first line, closes its end of
/// standard output and lets that stream print its next chunk, which the tool cannot write. The three
/// streams' calls would run ten minutes more, and the tool leaves none of them behind when it ends.
///
/// The test waits for `readerless` to return true before releasing the chunk because the tool's write can
/// succeed while a forked child holds a copy of the read end.
#[test]
fn a_caller_that_closes_standard_output_does_not_leave_the_suite_running() {
    let case = Case::adopting();
    let released = case.dir.join("released");
    let mut planned = passing();
    planned.held(&case.dir);
    planned.step("tools").release = Some(released.clone());
    planned.step("tools").sleep_behind = 1;
    let (output, write) = pipe();
    let kept = write
        .try_clone()
        .expect("the pipe's write end is duplicated");
    let (errors, second) = pipe();
    let mut started = case.start_on(&planned, write, second);
    let reader = led(BufReader::new(output), &planned.lead());
    let (streams, _) = case.stream_calls();
    drop(reader);
    until(
        || readerless(&kept).then_some(()),
        "the pipe did not lose its last reader",
    );
    File::create(&released).expect("the release is made");
    let code = ends_behind_calls(&mut started, "a closed standard output", streams);
    let err = rest(errors);
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        err,
        "suite-with-selection: cannot write to descriptor 1: Broken pipe (os error 32)\n"
    );
    assert_eq!(sorted_steps(&case.checked()), ended_in_streams("TERM"));
}

/// The first stop signal the tool gets, where it arrives while the tool waits behind a fault and is
/// no SIGTERM, reaches each call the tool still
/// waits for. This case is the one above with calls that do not end on SIGTERM: the first call
/// of each stream records each stop signal it gets and ends once it has recorded SIGINT. The caller
/// closes standard output, the tool's next write fails, and the tool sends each of the three SIGTERM
/// and waits. Once each has recorded SIGTERM and none SIGINT, the case sends the tool SIGINT. Each call
/// records SIGINT behind its SIGTERM and ends, and the tool ends 1 behind the fault's line with its
/// directory removed. A tool that waited for the three with no look at the stop record would wait on,
/// and the case's wait for its end would reach its limit.
///
/// A SIGTERM that arrives during that wait goes to no call a second time: each has the fault's. In
/// the second run the calls end on no stop signal the tool gets, but once a file stands that the case
/// makes. The case sends the tool SIGTERM, waits until the signal no longer stands pending for the
/// tool and three hundred milliseconds more, sixty of the tool's looks in that wait, and makes the
/// file. Each call has then recorded SIGTERM once. The pause gives a tool that sent the signal on its
/// time to send it; a tool that sends none passes with or without it.
#[test]
fn a_stop_signal_behind_a_fault_reaches_each_call_the_tool_still_waits_for() {
    stopped_behind_a_fault(libc::SIGINT, "INT", "TERM INT");
    stopped_behind_a_fault(libc::SIGTERM, "HUP", "TERM");
}

/// Runs the case above with the stop signal `stop`. The first call of each stream ends once it has
/// recorded the signal `outlast`, or once the file stands that this makes behind a `stop` of SIGTERM,
/// and has recorded the signals `recorded` when the tool has ended.
fn stopped_behind_a_fault(stop: i32, outlast: &'static str, recorded: &str) {
    let case = Case::adopting();
    let [released, leave] = ["released", "leave"].map(|name| case.dir.join(name));
    let mut planned = passing();
    planned.held(&case.dir);
    for (stream, _) in STREAMS {
        let step = planned.step(stream);
        step.outlast = Some(outlast);
        step.leave = Some(leave.clone());
    }
    planned.step("tools").release = Some(released.clone());
    planned.step("tools").sleep_behind = 1;
    let (output, write) = pipe();
    let kept = write
        .try_clone()
        .expect("the pipe's write end is duplicated");
    let (errors, second) = pipe();
    let mut started = case.start_on(&planned, write, second);
    let reader = led(BufReader::new(output), &planned.lead());
    let (streams, _) = case.stream_calls();
    drop(reader);
    until(
        || readerless(&kept).then_some(()),
        "the pipe did not lose its last reader",
    );
    File::create(&released).expect("the release is made");
    let got = |records: &[Record]| {
        streams.map(|call| {
            let names: Vec<String> = records
                .iter()
                .filter_map(|record| match record {
                    Record::Signal { pid, name } if *pid == call => Some(name.clone()),
                    _ => None,
                })
                .collect();
            names.join(" ")
        })
    };
    until(
        || (got(&case.records()) == ["TERM"; 3]).then_some(()),
        "the three calls did not each record SIGTERM alone",
    );
    assert!(signal(started.id(), stop));
    if stop == libc::SIGTERM {
        until(
            || (!pending(started.id(), stop)).then_some(()),
            "SIGTERM stayed pending for the tool",
        );
        std::thread::sleep(Duration::from_millis(300));
        File::create(&leave).expect("the calls' leave is made");
    }
    let code = ends_behind_calls(&mut started, "a stop behind a fault", streams);
    let err = rest(errors);
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        err,
        "suite-with-selection: cannot write to descriptor 1: Broken pipe (os error 32)\n"
    );
    assert_eq!(got(&case.checked()), [recorded; 3]);
}

/// The second copy of the read end stands in for the one that a child forked by another test thread
/// holds until its `execve`.
#[test]
fn a_pipe_is_readerless_once_each_copy_of_its_read_end_is_closed() {
    let (output, write) = pipe();
    let copy = output
        .try_clone()
        .expect("the pipe's read end is duplicated");
    drop(output);
    assert!(!readerless(&write), "the copy reads the pipe");
    drop(copy);
    until(
        || readerless(&write).then_some(()),
        "the pipe did not lose its last reader",
    );
}

/// A standard output that is opened for reading alone takes no write, and no poll ever reports it ready:
/// the tool does not wait for it. This case gives the tool the read end of a pipe whose write end the
/// case keeps open. The build step prints nothing here, so the tool's first write is of the first
/// stream's first line, while the three streams run. It fails, and the tool ends each call it runs,
/// removes its directory and ends 1 behind the error's line, where a tool that waited for the stream to
/// take data would run on until a stop signal came.
#[test]
fn a_standard_output_opened_for_reading_alone_ends_the_tool_1_behind_its_first_write() {
    let case = Case::new();
    let (read_end, _write_end) = pipe();
    let (errors, second) = pipe();
    let mut planned = passing();
    planned.held(&case.dir);
    planned.quiet_build();
    let mut started = case.start_on(&planned, read_end, second);
    let code = ends(&mut started, "a standard output opened for reading alone");
    let err = rest(errors);
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        err,
        "suite-with-selection: cannot write to descriptor 1: Bad file descriptor (os error 9)\n"
    );
    assert_eq!(sorted_steps(&case.checked()), ended_in_streams("TERM"));
}

/// A stand-in call that waits for a stop signal ends itself once the tool that started it is gone, so no
/// case ends a process by a number it read from a file: a case sends such a number signal 0 alone. Here
/// the case kills the tool, its own child, while the first call of each stream would run ten minutes,
/// and the processes that were the three end within the limit of a wait.
#[test]
fn a_stand_in_suite_ends_itself_once_the_tool_is_gone() {
    let case = Case::new();
    let mut planned = passing();
    planned.held(&case.dir);
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let _reader = led(reader, &planned.lead());
    let (streams, _) = case.stream_calls();
    assert!(!streams.into_iter().any(gone));
    started.kill().expect("the tool is killed");
    finished(&mut started, "the killed tool did not end");
    until(
        || streams.into_iter().all(gone).then_some(()),
        "a stand-in call did not end behind the tool",
    );
    assert_eq!(
        sorted_steps(&case.records()),
        ["build-tools", "build-others", "library", "others", "tools"]
    );
}

/// The process that a step of the stand-in Cargo leaves behind writes its late text only once its
/// release stands. A wait for the release that reaches the stand-in's limit ends that process with
/// no write and no mark, as the stand-in's other waits end at the limit: a case that waits for the
/// mark then fails at its own limit, and reads no text that an expired wait wrote. This case
/// starts the stand-in alone, with the words of the first stream's call, a limit of one second
/// and a plan whose one step leaves such a process behind, and it makes no release. It reads the
/// call's two streams to their end, which comes once the process left behind has ended: the call
/// ended 0 and printed its chunk and no byte of the late text, and neither the mark nor the
/// release stands. A stand-in that reads the expired wait as a release writes the late text and
/// makes the mark.
#[test]
fn a_late_writer_of_the_stand_in_whose_wait_expires_writes_nothing_and_makes_no_mark() {
    let case = Case::new();
    let place = case.dir.join("plan");
    let [release, done] = ["late-release", "late-done"].map(|name| case.dir.join(name));
    let (printed, late) = (
        "a line of the call\n",
        "a line written behind the call's end\n",
    );
    let step = Step {
        chunks: vec![out(printed.to_owned())],
        late: Some((release.clone(), late.to_owned(), done.clone())),
        ..Step::default()
    };
    step.write(&place.join("tools"));
    let mut command = Command::new(case.dir.join("bin").join("cargo"));
    command
        .args(["test", "-p", "kestrike-tools", "--test", "tools"])
        .env("STAND_IN_PLAN", &place)
        .env("STAND_IN_CALLS", case.dir.join("calls"))
        .env("STAND_IN_LIMIT", "1");
    let (status, held, errors) = ran(command, "the stand-in did not end");
    assert_eq!(
        (status.code(), held.as_str(), errors.as_str()),
        (Some(0), printed, "")
    );
    for mark in [&done, &release] {
        let stands = fs::symlink_metadata(mark).map(|_| ());
        assert_eq!(
            stands.map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound),
            "{}",
            mark.display()
        );
    }
}

/// The stand-in Cargo writes what a test program writes to standard error only to a file that
/// stands beside its call's own as a regular file and no link, and it makes none: where the
/// runner's entry would start no program, the stand-in writes nothing. This case starts the stand-in
/// alone, with the words of the first stream's call and a runner word, its two streams a file
/// `tools.txt` of the case's, and a plan of one chunk on standard output and one of a test program.
/// Where no entry stands at `tools.err` beside that file, the stand-in ends 96 at the program's
/// chunk: its file holds the first chunk alone, and the directory holds that file and no other
/// entry. Where a link to a file of the case's stands there, it ends 96 the same way, and the
/// linked file holds its bytes. A file with a second name there, and a FIFO, end it 96 the same way
/// too: the second name's file holds its bytes, and the stand-in waits for no reader of the FIFO. Where
/// a regular file with one name stands there, it ends with its plan's status,
/// 0, and the program's chunk stands in that file.
#[test]
fn a_stand_in_call_ends_96_where_no_regular_file_stands_for_a_test_program_s_standard_error() {
    let case = Case::new();
    let home = case.dir.join("work");
    fs::create_dir(&home).expect("the directory is made");
    let [stream, errors] = ["tools.txt", "tools.err"].map(|name| home.join(name));
    let (printed, line) = (
        "a line of the call\n",
        "a test program's line on standard error\n",
    );
    let place = case.dir.join("plan");
    let step = Step {
        chunks: vec![
            out(printed.to_owned()),
            chunk(Writer::Program, line.to_owned()),
        ],
        ..Step::default()
    };
    step.write(&place.join("tools"));
    // The stand-in's status and what its two streams' file holds behind it.
    let call = || {
        let sink = File::create(&stream).expect("the call's file is made");
        let second = sink.try_clone().expect("the call's file is duplicated");
        let mut command = Command::new(case.dir.join("bin").join("cargo"));
        command
            .args([
                "test",
                "-p",
                "kestrike-tools",
                "--test",
                "tools",
                "--config",
            ])
            .arg(r#"target."cfg(all())".runner=["a-runner"]"#)
            .env("STAND_IN_PLAN", &place)
            .env("STAND_IN_CALLS", case.dir.join("calls"))
            .env("STAND_IN_LIMIT", LIMIT.as_secs().to_string())
            .stdin(Stdio::null())
            .stdout(sink)
            .stderr(second);
        let mut started = Tool::start(&mut command);
        let status = finished(&mut started, "the stand-in did not end");
        let held = fs::read_to_string(&stream).expect("the call's file is read");
        (status.code(), held)
    };
    let entries = || {
        let mut names: Vec<_> = fs::read_dir(&home)
            .expect("the directory is listed")
            .map(|entry| entry.expect("an entry is read").file_name())
            .collect();
        names.sort_unstable();
        names
    };
    assert_eq!(call(), (Some(96), printed.to_owned()), "no entry");
    assert_eq!(entries(), ["tools.txt"], "the stand-in made a file");
    let kept = case.dir.join("a-file-of-the-case");
    let bytes = "the bytes of a file of the case\n";
    fs::write(&kept, bytes).expect("the case's file is written");
    std::os::unix::fs::symlink(&kept, &errors).expect("the link is made");
    assert_eq!(call(), (Some(96), printed.to_owned()), "a link");
    let held = fs::read_to_string(&kept).expect("the case's file is read");
    assert_eq!(held, bytes, "the stand-in wrote through the link");
    fs::remove_file(&errors).expect("the link is removed");
    fs::hard_link(&kept, &errors).expect("the second name is made");
    assert_eq!(call(), (Some(96), printed.to_owned()), "a second name");
    let held = fs::read_to_string(&kept).expect("the case's file is read");
    assert_eq!(
        held, bytes,
        "the stand-in wrote to a file with a second name"
    );
    fs::remove_file(&errors).expect("the second name is removed");
    fifo_at(&errors);
    assert_eq!(call(), (Some(96), printed.to_owned()), "a FIFO");
    fs::remove_file(&errors).expect("the FIFO is removed");
    fs::write(&errors, "").expect("the file is made");
    assert_eq!(call(), (Some(0), printed.to_owned()), "a regular file");
    let held = fs::read_to_string(&errors).expect("the file is read");
    assert_eq!(held, line);
    assert_eq!(steps(&case.records()), ["tools"; 5]);
}

/// The tool reads a stream's file a piece at a time, so its memory does not follow what the suite prints.
/// The first stream prints its first line and, once this case has read the tool's text up to that line,
/// a burst of 16 MiB. The case reads nothing until the stream's file holds the burst, then all of it.
/// The tool's peak resident memory, `VmHWM` of `/proc/PID/status`, has then grown by less than a quarter
/// of the burst; a second reading below the first counts as no growth. A tool that read the unread rest
/// of the file whole would have held half the burst or more at once: what it had read when the pipe
/// filled, or the rest.
#[test]
fn the_tool_holds_a_piece_of_the_suite_s_text_and_not_all_that_is_unread() {
    let case = Case::new();
    let released = case.dir.join("released");
    let mut block = "the suite prints a burst\n".repeat(4096);
    block.truncate(1 << 16);
    let times = 1 << 8;
    let burst = block.len() * times;
    let mut planned = passing();
    planned.held(&case.dir);
    let stream = planned.step("tools");
    let first = stream.chunks[0].text.clone();
    stream.chunks.insert(
        1,
        Chunk {
            writer: Writer::Out,
            text: block,
            times,
        },
    );
    stream.release = Some(released.clone());
    stream.sleep_behind = 1;
    let lead = planned.lead();
    let mut started = case.start(&planned, &[]);
    let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
    let mut reader = led(reader, &lead);
    assert!(reader.buffer().is_empty());
    let (_, file) = case.stream_calls();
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

/// What the tool holds for the markers of its standard-error sections is one line of a section at a time,
/// whatever the count of the markers and their bytes together. In each row the first stream waits behind its
/// first line for the case, which reads the tool's peak resident memory there, `VmHWM` of
/// `/proc/PID/status`, and lets the run go on. The first listing's first call waits behind its first line as
/// well, and the case reads the peak again: the streams have ended by then, the markers stand behind their
/// texts in the judge's text, and no judge has read that text, which the judge reads whole. The peak has
/// grown by less than the row's bound.
///
/// - The test programs of two streams write 131,072 lines `Killed` each. A tool that keeps a text for each
///   marker until the last stream has ended holds some tens of bytes for each beside its six. The
///   judge's text holds each marker as a line of its own behind the streams' texts.
/// - The same count of marker lines holds 16 MiB together, twice the bound. A tool that reads the file of
///   the markers whole, for its copy into the judge's text, holds them all.
/// - A test program writes one marker line of 8 MiB that is escape characters but for its two ends. In the
///   judge's text three bytes stand in the place of each: a tool that builds that text of the line ahead of
///   its write holds three times the line beside the copies it has of it.
/// - A test program writes one line of 8 MiB that is no marker. A tool that collects the line's pieces and
///   then trims each in a copy of its own holds one copy of the line more.
///
/// The peak of the last two rows grows by 10 MB, and of the first two by 1.5 MB, on an aarch64 host with
/// pages of 4 KiB, glibc's allocator and an optimized build. A host with larger pages or another allocator
/// can hold more, and the bounds leave 6 MB for that.
///
/// The judge refuses the first three runs for their marker and credits the fourth.
#[test]
fn the_tool_holds_one_line_of_a_standard_error_file_and_no_marker_it_has_found() {
    const MIB: u64 = 1 << 20;
    let line = 8 << 20;
    let killed = "Killed\n".repeat(1 << 17);
    // Each marker takes 65 bytes of the markers' file, with the line feed ahead of it.
    let longer = format!("##[error]{} was canceled\n", "x".repeat(41)).repeat(1 << 17);
    let escaped = format!("##[error]{} was canceled\n", "\u{1b}".repeat(line));
    let plain = format!("{}\n", "x".repeat(line));
    let rows = [
        (
            "many markers",
            [killed.clone(), killed],
            8 * MIB,
            Some("'Killed'"),
        ),
        (
            "many markers of more bytes",
            [longer.clone(), longer],
            8 * MIB,
            Some("'##[error]"),
        ),
        (
            "a marker of escape characters",
            [escaped, String::new()],
            16 * MIB,
            Some("'##[error]"),
        ),
        ("one long line", [plain, String::new()], 16 * MIB, None),
    ];
    for (what, written, bound, marker) in rows {
        let case = Case::new();
        let [go, listing, judge, kept] =
            ["go", "listing", "judge", "judged"].map(|name| case.dir.join(name));
        let mut planned = passing();
        planned.step("tools").release = Some(go.clone());
        for (stream, text) in ["tools", "library"].into_iter().zip(&written) {
            if !text.is_empty() {
                let chunks = &mut planned.step(stream).chunks;
                chunks.push(chunk(Writer::Program, text.clone()));
            }
        }
        let listed = planned.step("list-tools");
        listed.ready = Some(listing.clone());
        listed.release = Some(judge.clone());
        listed.keep = Some(kept.clone());
        let lead = planned.lead();
        let mut started = case.start(&planned, &[]);
        let reader = BufReader::new(started.stdout.take().expect("standard output is a pipe"));
        let reader = led(reader, &lead);
        let before = peak(started.id());
        let printed = std::thread::spawn(move || text_of(reader));
        File::create(&go).expect("the first stream goes on");
        until(
            || listing.exists().then_some(()),
            "the first listing did not start",
        );
        let grown = peak(started.id()).saturating_sub(before);
        File::create(&judge).expect("the listing goes on");
        assert!(
            grown < bound,
            "{what}: the tool's peak resident memory grew by {grown} bytes"
        );
        let err = rest(started.stderr.take().expect("standard error is a pipe"));
        let code = ends(&mut started, "its last listing");
        let printed = within("standard output did not end", move || printed.join());
        let out = lead + &printed.expect("standard output is read");
        let judged = report(&planned, &out);
        assert_eq!(
            (code, field(&judged, &["credited"])),
            match marker {
                Some(_) => (4, &Value::Bool(false)),
                None => (0, &Value::Bool(true)),
            },
            "{what}: {err}"
        );
        if let Some(marker) = marker {
            let reason = word(field(&judged, &["reason"]));
            let refused = format!("cancel or timeout marker: {marker}");
            assert!(reason.starts_with(&refused), "{what}: {reason}");
        }
        let streams: String = STREAMS
            .iter()
            .map(|(_, calls)| planned.text(calls))
            .collect();
        let carried: String = match marker {
            Some(_) => written
                .iter()
                .flat_map(|text| text.lines())
                .map(|line| format!("\n{}\n", line.replace('\u{1b}', "\u{fffd}")))
                .chain([FOUND.to_owned()])
                .collect(),
            None => String::new(),
        };
        let judged = fs::read_to_string(kept).expect("the listing call copied the judged text");
        assert!(
            judged == streams + &carried,
            "{what}: the judge's text is the streams' texts and each marker as a line of its own"
        );
        case.checked();
    }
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

/// The two actions that a case sets for a signal. Neither is a handler, so no caller of
/// [`dispose`] can hand `signal` the address of code.
#[derive(Clone, Copy)]
enum Action {
    /// The signal's default action, `SIG_DFL`.
    Default,
    /// No action: the signal is ignored, `SIG_IGN`.
    Ignore,
}

/// Sets the disposition of the signal `number` to `action` in the process that calls it.
fn dispose(number: i32, action: Action) -> io::Result<()> {
    let action = match action {
        Action::Default => libc::SIG_DFL,
        Action::Ignore => libc::SIG_IGN,
    };
    // SAFETY: `signal` takes two integers and changes one disposition of the calling process.
    // `action` is `SIG_DFL` or `SIG_IGN` and no other value: neither is the address of a handler,
    // so the call lays down no code for a signal to run, and `signal` refuses a `number` that
    // names no signal whose disposition can be set.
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
        .try_for_each(|number| dispose(number, Action::Default))
}

/// A setting that a case makes in a process that it starts. The list is closed, so the safety text of
/// [`Setting::ahead_of`] holds for each setting that a caller can name.
#[derive(Clone, Copy)]
enum Setting {
    SigchldIgnored,
    SigintIgnored,
    SigxfszIgnored,
    SigxfszDefault,
    SigpipeDefault,
    FileSizeLimited,
    OneByteReadsRefused,
    SecondOpensRefused,
    PollsRefused,
}

impl Setting {
    /// Makes the setting in the process that calls it.
    fn make(self) -> io::Result<()> {
        match self {
            Self::SigchldIgnored => dispose(libc::SIGCHLD, Action::Ignore),
            Self::SigintIgnored => dispose(libc::SIGINT, Action::Ignore),
            Self::SigxfszIgnored => dispose(libc::SIGXFSZ, Action::Ignore),
            Self::SigxfszDefault => default_sigxfsz(),
            Self::SigpipeDefault => default_sigpipe(),
            Self::FileSizeLimited => limit_file_size(),
            Self::OneByteReadsRefused => refuse_one_byte_reads_at_a_place(),
            Self::SecondOpensRefused => refuse_second_opens(),
            Self::PollsRefused => polls_refused(),
        }
    }

    /// Has the process that `command` starts make the setting ahead of its exec, behind what `command`
    /// holds for that moment already.
    fn ahead_of(self, command: &mut Command) {
        // SAFETY: `make` runs between `fork` and `execve` in the started process. Each arm makes
        // async-signal-safe system calls alone, touches no memory that the parent shares, sets no
        // handler, and returns a refusal of the kernel's as its error number, which the start then
        // reports.
        unsafe { command.pre_exec(move || self.make()) };
    }
}

/// Sets SIGXFSZ to its default action in the process that calls it, whatever disposition the test
/// runner inherited.
fn default_sigxfsz() -> io::Result<()> {
    dispose(libc::SIGXFSZ, Action::Default)
}

/// Blocks SIGXFSZ in the thread that calls it and sends the process of that thread one instance
/// of the signal, which then stands pending, with the signal at its default action: the state in
/// which a program starts that inherits the signal blocked and pending.
///
/// The block is the calling thread's alone and the instance is the process's: in a process of more
/// threads the kernel can hand the instance to a thread that leaves the signal unblocked, where the
/// default action ends the process.
///
/// # Safety
///
/// The caller is the one thread of its process. A case calls this between `fork` and `execve` of a
/// process it starts, and from no thread of the test process.
unsafe fn pend_sigxfsz() -> io::Result<()> {
    dispose(libc::SIGXFSZ, Action::Default)?;
    let mut set = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigemptyset` initializes the set that `set` names, `sigaddset` adds one signal to that
    // initialized set, and `sigprocmask` reads it; a null old set makes it write nothing back. The
    // call blocks the signal in the calling thread alone, which is the one thread of its
    // process by the function's premise.
    let blocked = unsafe {
        libc::sigemptyset(set.as_mut_ptr());
        libc::sigaddset(set.as_mut_ptr(), libc::SIGXFSZ);
        libc::sigprocmask(libc::SIG_BLOCK, set.as_ptr(), std::ptr::null_mut())
    };
    if blocked != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `getpid` takes no argument, and `kill` takes two integers: the calling process
    // sends itself a signal that its one thread has blocked, by the function's premise, so the
    // instance stands pending, runs no handler and ends nothing. In a process of more threads
    // a thread that leaves the signal unblocked could take it, and the default action would end
    // the process.
    if unsafe { libc::kill(libc::getpid(), libc::SIGXFSZ) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Unblocks the signal `number` in the thread that calls it, which may have inherited it blocked.
fn unblock(number: i32) -> io::Result<()> {
    let mut set = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigemptyset` initializes the set that `set` names, `sigaddset` adds one signal to that
    // initialized set, and `sigprocmask` reads it; a null old set makes it write nothing back.
    let unblocked = unsafe {
        libc::sigemptyset(set.as_mut_ptr());
        libc::sigaddset(set.as_mut_ptr(), number);
        libc::sigprocmask(libc::SIG_UNBLOCK, set.as_ptr(), std::ptr::null_mut())
    };
    if unblocked != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Sets SIGPIPE to its default action and unblocks it in the process that calls it: a write to a
/// pipe with no reader then ends a process that does not ignore the signal, whatever disposition
/// and mask the test runner inherited.
fn default_sigpipe() -> io::Result<()> {
    dispose(libc::SIGPIPE, Action::Default)?;
    unblock(libc::SIGPIPE)
}

/// Has the kernel answer each `pread64` of one byte of the process that calls it, and of what it
/// starts, with `EIO`: the read by which the tool looks at a file's last byte at its place. A read of
/// more bytes passes, as the loader's are.
fn refuse_one_byte_reads_at_a_place() -> io::Result<()> {
    crate::process_support::argument_answered(libc::SYS_pread64, 2, 1, libc::EIO)
}

/// Has the kernel answer with `EMFILE` each `openat` whose flags are those of the tool's second open of a
/// pipe, in the process that calls it and in each that it starts.
fn refuse_second_opens() -> io::Result<()> {
    let flags = libc::O_WRONLY | libc::O_NONBLOCK | libc::O_CLOEXEC;
    crate::process_support::argument_answered(
        libc::SYS_openat,
        2,
        flags.cast_unsigned(),
        libc::EMFILE,
    )
}

/// Sets the soft file size limit of the process that calls it to [`FILE_LIMIT`] bytes and keeps its hard
/// limit, with SIGXFSZ at its default action and unblocked: a write past the limit then ends a process
/// that does not catch the signal, whatever disposition and mask the test runner inherited.
fn limit_file_size() -> io::Result<()> {
    dispose(libc::SIGXFSZ, Action::Default)?;
    unblock(libc::SIGXFSZ)?;
    let mut limit = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit64` writes one `rlimit64` through the pointer, which names `limit`.
    if unsafe { libc::getrlimit64(libc::RLIMIT_FSIZE, &raw mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    limit.rlim_cur = FILE_LIMIT;
    // SAFETY: `setrlimit64` reads one initialized `rlimit64` through the pointer.
    if unsafe { libc::setrlimit64(libc::RLIMIT_FSIZE, &raw const limit) } != 0 {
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
/// build step's first call being the first command the tool starts.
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
        (65534, 0o040_700, 1000, false),
        (65534, 0o041_777, 1000, false),
        (65534, 0o040_700, 65534, true),
    ] {
        assert_eq!(
            refused(owner, mode, user).is_none(),
            passes,
            "{owner} {mode:o} {user}"
        );
    }
    let case = Case::new();
    let planned = passing();
    let parent = case.tmp.clone();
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

/// A case's directory is made under the resolved scratch root and under no root that another
/// user can write. A case's drop removes the path the case kept with all under it, so no other
/// user may be able to put another directory at a name of that path. The stand-in root here is
/// a directory of this case's own, reached through a link. While its owner alone can write it, a
/// case is made there: its directory stands in the resolved root, not under the link's name,
/// and is gone once the case is dropped. Once other users can write the root, no case is made:
/// the refusal names the resolved root, and the root holds no entry. A constructor that makes
/// its directory first and judges nothing returns a case there.
#[test]
fn a_case_is_made_under_the_resolved_scratch_root_and_under_none_another_user_can_write() {
    let outer = Case::new();
    let [root, link] = ["root", "link"].map(|name| outer.dir.join(name));
    DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .expect("the stand-in root is made");
    std::os::unix::fs::symlink(&root, &link).expect("the link to the stand-in root is made");
    let entries = || {
        fs::read_dir(&root)
            .expect("the stand-in root is listed")
            .count()
    };
    {
        let case = Case::rooted(&link, "tmp").unwrap_or_else(|refusal| panic!("{refusal}"));
        assert_eq!(case.dir.parent(), Some(root.as_path()));
        assert_eq!(case.tmp, case.dir.join("tmp"));
        assert_eq!(
            entries(),
            1,
            "the case's directory stands in the resolved root"
        );
    }
    assert_eq!(entries(), 0, "the dropped case left an entry");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o777))
        .expect("the stand-in root's mode is set");
    let Err(refusal) = Case::rooted(&link, "tmp") else {
        panic!("a case was made under a root that other users can write");
    };
    assert_eq!(
        refusal,
        format!(
            "no case is made under the scratch root {}: another user owns or can write {:?}; build \
             under a target directory of your own",
            root.display(),
            [&root]
        )
    );
    assert_eq!(entries(), 0, "the refused root holds an entry");
}

/// A `TMPDIR` whose path does not resolve ends the tool 1 behind one line that names it, ahead of
/// its work directory and of every command: the tool takes no spelling it could not resolve into
/// the runner word. The first run names a path with no entry, the second a link to such a path.
/// Each ends 1 with nothing on standard output, the stand-in Cargo recorded no call, and neither
/// the named path nor the link's target stands behind the run. A tool that falls back to the
/// spelling refuses the first with another line, of a parent it cannot read.
#[test]
fn a_tmpdir_whose_path_does_not_resolve_ends_the_tool_1_ahead_of_its_work_directory() {
    let case = Case::new();
    let planned = passing();
    let [absent, link] = ["absent", "link"].map(|name| case.dir.join(name));
    std::os::unix::fs::symlink(&absent, &link).expect("the link is made");
    for named in [&absent, &link] {
        let mut command = case.command(&tree(), &planned, &[]);
        command
            .env("TMPDIR", named)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let ended = case.ended(Tool::start(&mut command));
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{}", ended.err);
        assert_eq!(
            ended.err,
            format!(
                "suite-with-selection: the work directory's parent {} cannot be resolved: No such \
                 file or directory (os error 2)\n",
                named.display()
            )
        );
        assert_eq!(ended.records, []);
        let made = fs::symlink_metadata(&absent).map(|_| ());
        assert_eq!(
            made.map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound),
            "the tool made an entry at the path it could not resolve"
        );
    }
}

/// The runner word holds three paths as text: the work directory's, the top level's and the tools
/// binary's. Where one of them is no UTF-8 text, the tool ends 1 with its one line ahead of the build
/// step, starts no command, which the stand-in Cargo's absent record shows, and leaves no directory. A
/// `TMPDIR` whose name holds such a byte gives such a work directory; the top level here is a link of
/// such a name to the checkout; and the tools binary is started by a second name in a directory of
/// such a name.
#[test]
fn a_path_of_the_runner_word_that_is_no_utf_8_text_ends_the_tool_1_ahead_of_the_build_step() {
    let planned = passing();
    let unheld = " has a path that is no UTF-8 text, which the runner word cannot hold\n";
    let case = Case::under(OsStr::from_bytes(b"tmp\xff"));
    let ended = case.judged(&planned, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{}", ended.err);
    let shown = format!(
        "suite-with-selection: the work directory {}/suite-with-selection.",
        case.tmp.display()
    );
    assert!(ended.err.starts_with(&shown), "{}", ended.err);
    assert!(ended.err.ends_with(unheld), "{}", ended.err);
    assert_eq!(ended.err.lines().count(), 1, "{}", ended.err);
    assert_eq!(ended.records, []);

    let case = Case::new();
    let top = case.dir.join(OsStr::from_bytes(b"top\xff"));
    std::os::unix::fs::symlink(tree(), &top).expect("the link to the checkout is made");
    let ended = case.ended(case.start_in(&top, &planned, &[]));
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{}", ended.err);
    assert_eq!(
        ended.err,
        format!(
            "suite-with-selection: the top level {}{unheld}",
            top.display()
        )
    );
    assert_eq!(ended.records, []);

    let mut case = Case::new();
    let linked = case
        .dir
        .join(OsStr::from_bytes(b"bin\xff"))
        .join("kestrike-tools");
    fs::create_dir(linked.parent().expect("the link has a directory"))
        .expect("the link's directory is made");
    if fs::hard_link(BINARY, &linked).is_err() {
        let image = fs::read(BINARY).expect("the tools binary is read");
        crate::stand_in::executable_mode(&linked, image, 0o755);
    }
    case.binary = linked;
    let ended = case.judged(&planned, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{}", ended.err);
    assert_eq!(
        ended.err,
        format!(
            "suite-with-selection: the tools binary {}{unheld}",
            case.binary.display()
        )
    );
    assert_eq!(ended.records, []);
}

/// Started with SIGCHLD ignored, the tool ends 1 with the crate's refusal, makes no directory and starts
/// no command: under that disposition the kernel reaps each child, so no wait reads a child's exit. The
/// parent's modification time, set ahead of the run, shows that no entry was made there, and the
/// stand-in Cargo's empty record that the build step's first call, the tool's first command, did not
/// start.
#[test]
fn a_start_with_sigchld_ignored_is_refused_before_any_command() {
    let case = Case::new();
    let parent = case.tmp.clone();
    let old = aged(&parent);
    let started = case.start_after(&passing(), Stdio::piped(), Setting::SigchldIgnored);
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

/// A process that ignores SIGCHLD starts no child of a case. The case starts the test executable again
/// with the signal ignored, and there [`Tool::start`] refuses a program that would start. A fixture that
/// starts it holds a child that the kernel reaps by itself, whose number its kill can find with another
/// process.
#[test]
fn a_case_starts_no_child_where_the_kernel_would_reap_it() {
    const ROLE: &str = "KESTRIKE_TOOLS_SUITE_UNWAITABLE";
    if crate::restart::started_again(ROLE).is_some() {
        let started = std::panic::catch_unwind(|| Tool::start(&mut Command::new("true")));
        let refused = started.err().expect("the fixture started a child");
        let refused = refused.downcast_ref::<String>().map(String::as_str);
        assert_eq!(
            refused,
            Some("true is not started: SIGCHLD is ignored, so the kernel reaps the child")
        );
        return;
    }
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command.arg("--exact").arg(crate::case_id(
        module_path!(),
        "a_case_starts_no_child_where_the_kernel_would_reap_it",
    ));
    Setting::SigchldIgnored.ahead_of(&mut command);
    let start = crate::restart::Start::of(&mut command, ROLE);
    let output = crate::restart::bounded(command, LIMIT);
    assert!(
        output.status.success() && start.taken(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

/// A command that cannot be started is a fault: the tool ends 1 behind one line that names the
/// program and the system's error, with its directory removed. The tool here runs with a `PATH` of
/// one directory that holds no entry, so its first command, the build step's first call, finds no
/// `cargo`. Standard output holds no byte, the stand-in Cargo recorded no call, and no file is
/// left. A tool that lost the program's name writes a line that names none.
#[test]
fn a_command_that_cannot_be_started_ends_the_tool_1_behind_a_line_that_names_it() {
    let case = Case::new();
    let empty = case.dir.join("no-commands");
    fs::create_dir(&empty).expect("the directory is made");
    let mut command = case.command(&tree(), &passing(), &[]);
    command
        .env("PATH", &empty)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let ended = case.ended(Tool::start(&mut command));
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{}", ended.err);
    assert_eq!(
        ended.err,
        "suite-with-selection: cannot start cargo: No such file or directory (os error 2)\n"
    );
    assert_eq!(ended.records, []);
}

/// A write past the caller's soft file size limit is a write that fails: the tool ends each call it
/// runs, removes its directory and ends 1 behind the error's line. Standard output is a file ten bytes
/// short of the limit and the build step prints nothing, so the tool's copy of the first stream's first
/// line moves ten bytes and then none, while the three streams run. The tool catches SIGXFSZ, whose
/// default action would end it there with its directory left and the streams running.
#[test]
fn a_write_past_the_file_size_limit_ends_the_tool_1_with_its_directory_removed() {
    let case = Case::new();
    let log = case.dir.join("log");
    let room = 10;
    let held = usize::try_from(FILE_LIMIT).expect("a count of bytes") - room;
    fs::write(&log, vec![b'.'; held]).expect("the log is filled");
    let mut planned = passing();
    planned.held(&case.dir);
    planned.quiet_build();
    assert!(planned.lead().len() > room);
    let out = OpenOptions::new()
        .append(true)
        .open(&log)
        .expect("the log opens");
    let mut started = case.start_after(&planned, Stdio::from(out), Setting::FileSizeLimited);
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
    assert_eq!(sorted_steps(&case.checked()), ended_in_streams("TERM"));
}

/// A write to the judge's text that fails is a fault: the tool ends 1 behind the error's line and
/// starts no listing and no judge. The tool runs under a soft file size limit, with standard
/// output a pipe that the case reads, so no write to it fails; each stream's own file and the
/// stand-in's record pass the limit in none of the runs. The case holds the record under it: a
/// record at the limit takes the line of no further call, so it names no listing that starts. In
/// the first run the three streams' texts hold 30,000
/// bytes each: the judge's text, which takes each piece behind the write that prints it, passes
/// the limit in the last stream's. In the second the three texts hold 64,000 bytes together,
/// under the limit, and a test program of the first stream wrote one cancel marker of some 2,000
/// bytes to standard error: the marker's append behind the streams' texts alone passes the limit.
/// In the third the first stream's text holds as many bytes as the limit and ends at no line feed,
/// and the two later streams write nothing: the line feed that the tool writes behind that text
/// alone passes the limit. Standard output holds that line feed: the tool prints each byte ahead of
/// its write to the judge's text, and one that writes the judge's text first leaves the line open.
/// A tool that drops the error of one of the three writes goes on to the listings.
#[test]
fn a_failed_write_to_the_judge_s_text_ends_the_tool_1_and_starts_no_listing() {
    let line = format!("{}\n", "x".repeat(999));
    let filled = |thousands: [usize; 3]| {
        let mut planned = plan(&[], &[], 0);
        for ((stream, _), times) in STREAMS.into_iter().zip(thousands) {
            planned.step(stream).chunks = vec![out(line.repeat(times))];
        }
        planned
    };
    let passed = filled([30, 30, 30]);
    let mut marked = filled([20, 20, 24]);
    let canceled = format!(
        "##[error]The operation {} was canceled.\n",
        "y".repeat(2000)
    );
    marked
        .step("tools")
        .chunks
        .push(chunk(Writer::Program, canceled));
    let limit = usize::try_from(FILE_LIMIT).expect("the limit is a length");
    let mut joined = filled([limit / line.len(), 0, 0]);
    let rest = "z".repeat(limit % line.len());
    joined.step("tools").chunks[0].text.push_str(&rest);
    let built = passed.text(&BUILD);
    let ended_line = joined.text(&[BUILD[0], BUILD[1], "tools"]) + "\n";
    let runs = [
        (passed, "the streams' texts", built.clone()),
        (marked, "a marker", built),
        (
            joined,
            "the line feed between two streams' texts",
            ended_line,
        ),
    ];
    for (planned, what, printed) in runs {
        let case = Case::new();
        let ended =
            case.ended(case.start_after(&planned, Stdio::piped(), Setting::FileSizeLimited));
        let recorded = fs::metadata(case.dir.join("calls")).expect("the stand-in's record stands");
        assert!(recorded.len() < FILE_LIMIT, "{what}: {recorded:?}");
        assert_eq!(ended.code, 1, "{what}: {}", ended.err);
        assert_eq!(
            ended.err,
            "suite-with-selection: cannot write the judge's text: File too large (os error 27)\n",
            "{what}"
        );
        assert!(ended.out.starts_with(&printed), "{what}");
        let listed = ended.records.iter().any(|record| {
            matches!(record, Record::Call { step, .. } if LIST.contains(&step.as_str())
                || IGNORED.contains(&step.as_str()))
        });
        assert!(!listed, "{what}: a listing started");
    }
}

/// A write to the file of the markers that fails is a fault: the tool ends 1 behind a line that names the
/// marker lines, and starts no listing and no judge. The tool runs under a soft file size limit of 65,536
/// bytes, and a test program of the first stream writes one marker line of 30,000 escape characters. The
/// stream's standard-error file holds them within the limit, and three bytes stand in the place of each in
/// the file of the markers, which passes it. No text of a stream is written, so a tool that drops the
/// error hands the judge a text that lacks the marker.
#[test]
fn a_failed_write_of_a_marker_ends_the_tool_1_and_starts_no_listing() {
    let case = Case::new();
    let mut planned = plan(&[], &[], 0);
    let escapes = "\u{1b}".repeat(30_000);
    planned.step("tools").chunks.push(chunk(
        Writer::Program,
        format!("##[error]{escapes} was canceled\n"),
    ));
    let ended = case.ended(case.start_after(&planned, Stdio::piped(), Setting::FileSizeLimited));
    assert_eq!(
        (ended.code, ended.err.as_str()),
        (
            1,
            "suite-with-selection: cannot write the marker lines: File too large (os error 27)\n"
        )
    );
    let listed = steps(&ended.records)
        .iter()
        .any(|step| LIST.contains(&step.as_str()) || IGNORED.contains(&step.as_str()));
    assert!(!listed, "a listing started");
}

/// A work directory that the tool cannot remove ends the tool 1 behind a line that names the directory
/// and the error, whatever the four statuses were. The first stream's call leaves a directory of mode 000
/// with one file beside the stream's file, which the tool's user cannot empty; root can, so the case
/// judges nothing where root runs it. The case's directory opens `held` again where it is dropped, on a
/// pass and on a failure alike, so the case leaves nothing.
#[test]
fn a_work_directory_that_cannot_be_removed_ends_the_tool_1_with_its_line() {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        crate::restart::not_run(
            "root removes a directory of mode 000, so the removal does not fail",
        );
        return;
    }
    let case = Case::new();
    let mut planned = passing();
    planned.step("tools").spoil = true;
    let (code, out, err) = streams(case.start(&planned, &[]));
    let left: Vec<PathBuf> = fs::read_dir(&case.tmp)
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

/// A stop signal reaches `uname` as it reaches a Cargo call, and the tool then ends with the
/// stop. The stand-in `uname` here marks its start, records a SIGTERM and ends on it, and prints
/// nothing. The case sends the tool SIGTERM once the mark stands, behind the streams and the listings.
/// The tool ends 128 plus the signal behind the stop's
/// line, standard output holds the run's text and no report, `uname` recorded the signal, and no file
/// is left. A tool that waited for `uname` with no look at the stop record would send it nothing.
/// The two marks stand under a directory whose name holds an apostrophe and a dollar word, and the
/// stand-in reads their paths from its environment: a stand-in whose text held the paths would
/// mark another place, or none, under such a name.
#[test]
fn a_stop_signal_reaches_uname_and_ends_the_tool_with_no_report() {
    let case = Case::new();
    let marks = case.dir.join("it's $HOME");
    fs::create_dir(&marks).expect("the marks' directory is made");
    let [begun, signals] = ["uname-started", "uname-signals"].map(|name| marks.join(name));
    // The script's text holds neither path. It takes both from variables of its environment, each
    // expanded inside double quotes, so a path is data to it whatever characters the path holds.
    case.stand_in("uname", &uname_runs_on(": > \"$UNAME_STARTED\""));
    let planned = passing();
    let mut command = case.command(&tree(), &planned, &[]);
    command
        .env("UNAME_STARTED", &begun)
        .env("UNAME_SIGNALS", &signals)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut started = Tool::start(&mut command);
    let out = started.stdout.take().expect("standard output is a pipe");
    let err = started.stderr.take().expect("standard error is a pipe");
    let read = std::thread::spawn(move || drained(out, err));
    until(|| begun.exists().then_some(()), "uname did not start");
    assert!(signal(started.id(), libc::SIGTERM));
    let code = ends(&mut started, "TERM while uname runs");
    let (out, err) = read.join().expect("the tool's streams are read");
    assert_eq!(code, 128 + libc::SIGTERM, "{err}");
    assert!(out == planned.printed(), "the run's text and no report");
    assert_eq!(err, stopped(libc::SIGTERM));
    assert_eq!(
        fs::read_to_string(&signals).ok().as_deref(),
        Some("TERM\n"),
        "uname got the stop"
    );
    assert_eq!(sorted_steps(&case.checked()), whole());
}

/// Has the kernel send the process `pid` the signal `number` at the next open of `path` by another
/// process, ahead of that open's return: a write lease of this process on the file, whose break raises that
/// signal at `pid`. An open that does not block fails with `EAGAIN` then. The lease stands until the
/// returned file is dropped.
///
/// # Errors
///
/// The host gives no lease on the file, as where its file system knows none.
///
/// # Panics
///
/// Another open of the file stands for [`LIMIT`]: the kernel refuses a lease beside one with `EAGAIN`, as
/// beside that of a child which another thread of this process is about to start.
fn signals_at_its_open(path: &Path, pid: u32, number: libc::c_int) -> io::Result<File> {
    /// The value of `F_SETSIG` in Linux's `fcntl.h`, which the libc crate does not name.
    const F_SETSIG: libc::c_int = 10;
    let file = File::open(path).expect("the leased file opens");
    let set = |command: libc::c_int, value: libc::c_int| {
        // SAFETY: `file` is open for the call, and each command that this is called with takes an integer.
        let taken = unsafe { libc::fcntl(file.as_raw_fd(), command, libc::c_long::from(value)) };
        if taken == 0 {
            return Ok(());
        }
        Err(io::Error::last_os_error())
    };
    let pid = libc::pid_t::try_from(pid).expect("a process id");
    set(libc::F_SETOWN, pid).expect("the signal's process is set");
    set(F_SETSIG, number).expect("the signal is set");
    let leased = until(
        || match set(libc::F_SETLEASE, libc::F_WRLCK) {
            Err(error) if error.raw_os_error() == Some(libc::EAGAIN) => None,
            leased => Some(leased),
        },
        "not reached: another open of the leased file stands",
    );
    leased.map(|()| file)
}

/// A stop signal that arrives behind the last command, while the tool judges the run, ends the tool ahead
/// of the report. The output is a regular file, which always has room, so a tool that reads the stop
/// record only while it waits for room prints the judge's report and does not end by the signal. The tool
/// runs over a top of its own, and the kernel sends it SIGTERM at the judge's open of the inventory there:
/// each command has ended by then and no byte of the report is written, whatever the host's load. That open
/// fails, so the report would be the judge's refusal. The build step's first call waits until the signal
/// is set. A host that gives no lease on the inventory has no such signal, and the case judges nothing there.
#[test]
fn a_stop_signal_behind_the_last_command_ends_the_tool_with_no_report() {
    let case = Case::new();
    let top = case.dir.join("tree");
    let inventory = "scripts/test-inventory.json";
    copied(
        &top,
        &[
            inventory,
            "scripts/test-registry.json",
            "verification/obligations.json",
        ],
    );
    let [printed, set] = ["printed", "set"].map(|name| case.dir.join(name));
    let mut planned = passing();
    planned.step(BUILD[0]).release = Some(set.clone());
    let mut command = case.command(&top, &planned, &[]);
    command
        .stdout(File::create(&printed).expect("the output file is made"))
        .stderr(Stdio::piped());
    let mut started = Tool::start(&mut command);
    let _lease = match signals_at_its_open(&top.join(inventory), started.id(), libc::SIGTERM) {
        Ok(lease) => lease,
        Err(error) => {
            crate::restart::not_run(&format!("the host gives no write lease: {error}"));
            return;
        }
    };
    File::create(&set).expect("the build step's release is made");
    let code = ends(&mut started, "TERM behind its last command");
    let err = rest(started.stderr.take().expect("standard error is a pipe"));
    assert_eq!((code, err), (128 + libc::SIGTERM, stopped(libc::SIGTERM)));
    let printed = fs::read_to_string(&printed).expect("the output is read");
    assert!(printed == planned.printed(), "the run's text and no report");
    assert_eq!(sorted_steps(&case.checked()), whole());
}

/// The runner's entry returns its status where its one line cannot be written. Given a program that
/// is absent, it ends 126 in three runs: where its standard error is a pipe with no reader, where it is
/// a file that stands at the file size limit of the entry's process, and where it is a full pipe with a
/// reader, on a descriptor that does not block. The write fails, and no signal ends the entry. The
/// standard library sets SIGPIPE to its default ahead of the try to start the
/// program, and SIGXFSZ ends a process by default. The case starts the entry with each signal at
/// its default action and unblocked, and the first once no copy of the pipe's read end stands: an
/// entry that does not ignore SIGPIPE then ends by it, whatever the test runner blocks or ignores
/// and whatever another thread of this process starts meanwhile. It waits for each entry no longer
/// than [`LIMIT`]: an entry that tries its line again until the full pipe takes it does not end.
#[test]
fn the_runner_s_entry_ends_with_its_status_where_its_line_cannot_be_written() {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    fs::write(&file, "").expect("the stream's file is made");
    let missing = case.dir.join("no-program");
    let entry = |errors: File, setting: Setting| {
        let mut command = Command::new(BINARY);
        command
            .arg(tree())
            .args(["suite-with-selection", "--test-program-runner"])
            .arg(&file)
            .arg(&missing)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(errors);
        setting.ahead_of(&mut command);
        let mut entry = Tool::start(&mut command);
        finished(&mut entry, "the entry did not end")
    };
    let (read_end, write_end) = pipe();
    drop(read_end);
    // Another thread of this process can hold a copy of the read end from a start of its own
    // until that start's replacement: a write to the pipe moves its bytes while such a copy
    // stands, and raises no signal.
    until(
        || readerless(&write_end).then_some(()),
        "a copy of the pipe's read end stayed open",
    );
    let unread = entry(write_end, Setting::SigpipeDefault);
    let full = case.dir.join("full");
    File::create(&full)
        .and_then(|made| made.set_len(FILE_LIMIT))
        .expect("the file at the limit is made");
    let at_limit = OpenOptions::new()
        .append(true)
        .open(&full)
        .expect("the file at the limit is opened");
    let limited = entry(at_limit, Setting::FileSizeLimited);
    let (kept, write_end) = pipe();
    let full_pipe = second_open(&write_end);
    let held = filled(&full_pipe);
    let refused = entry(full_pipe, Setting::SigpipeDefault);
    assert_eq!(
        (unread.code(), limited.code(), refused.code()),
        (Some(126), Some(126), Some(126)),
        "{unread:?} {limited:?} {refused:?}"
    );
    assert_eq!(self::unread(&kept), held, "the pipe holds the case's bytes");
    let length = fs::metadata(&full).expect("the file is read").len();
    assert_eq!(length, FILE_LIMIT);
    assert_eq!(fs::read(&file).expect("the stream's file is read"), b"");
}

/// What the runner's entry did for a program over a stream's file: its exit status, what it printed on each
/// stream, and whether the program started.
type Entered = (Option<i32>, String, String, bool);

/// Starts the program `made`, a [`MADE_PROGRAM`], through the runner's entry over the file as `spelled`,
/// with `record` for the program's record, which is removed behind the read.
fn entered(spelled: &Path, made: &Path, record: &Path) -> Entered {
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["suite-with-selection", "--test-program-runner"])
        .args([spelled, made, record]);
    let (status, printed, errors) = ran(command, "the entry did not end");
    let started = record.with_extension("parent").exists();
    for part in ["environ", "arguments", "directory", "parent"] {
        let _ = fs::remove_file(record.with_extension(part));
    }
    (status.code(), printed, errors, started)
}

/// The runner's entry takes its file only under a directory of its own user that no link names and
/// that neither its group nor other users can write. Once a tool has removed its directory under a
/// sticky parent that other users can write, another user can make a link at that directory's name
/// to a directory of the tool's user, as the work directory of a second run is, which holds a
/// regular file with one name under the name of a stream's standard-error file. This case makes
/// that link in a directory of its own: `first` names the directory `second`, which holds
/// `tools.err` with a line. An entry that is given the file under the link's name ends 1 behind its
/// one line, with nothing on standard output: it starts no program, and the file of `second` holds
/// its line and no other byte. An entry whose file stands in a directory that its group can write
/// ends the same way, and so does one whose file stands in a directory that other users can write
/// and its group cannot. An entry that is given a name under a directory of another user, as `/`,
/// `/usr` and `/etc` are for a user other than root on most hosts, ends 1 behind the line of a
/// directory of another user, ahead of any look at the name. The entry that is given the file under `second`'s own name starts the
/// program, which ends 7, and the program's line stands in the file behind the first: the
/// refusals rest on the directory and on nothing else of the start.
#[test]
fn the_runner_s_entry_takes_no_file_under_a_link_or_under_a_directory_others_can_write() {
    let case = Case::new();
    let [second, shared, open] = ["second", "shared", "open"].map(|name| case.dir.join(name));
    let held = "a line of the second run\n";
    for (home, mode) in [(&second, 0o700), (&shared, 0o770), (&open, 0o707)] {
        fs::create_dir(home).expect("the directory is made");
        fs::write(home.join("tools.err"), held).expect("the directory's file is written");
        fs::set_permissions(home, fs::Permissions::from_mode(mode)).expect("the mode is set");
    }
    let first = case.dir.join("first");
    std::os::unix::fs::symlink(&second, &first).expect("the link is made");
    let made = case.dir.join("made");
    crate::stand_in::executable(&made, MADE_PROGRAM);
    let record = case.dir.join("record");
    // The entry's answer for the file `tools.err` under `home`.
    let entry = |home: &Path| entered(&home.join("tools.err"), &made, &record);
    let stands = |home: &Path| {
        fs::read_to_string(home.join("tools.err")).expect("the directory's file is read")
    };
    let unopened = |home: &Path, why: &str| {
        format!(
            "suite-with-selection: cannot open {} for the standard error of {}: {why}\n",
            home.join("tools.err").display(),
            made.display()
        )
    };
    assert_eq!(
        entry(&first),
        (
            Some(1),
            String::new(),
            unopened(&first, "Not a directory (os error 20)"),
            false
        )
    );
    assert_eq!(stands(&second), held, "the entry wrote through the link");
    let why = "its directory can be written by its group or by other users";
    for home in [&shared, &open] {
        assert_eq!(
            entry(home),
            (Some(1), String::new(), unopened(home, why), false)
        );
        assert_eq!(stands(home), held);
    }
    // A directory of another user: the first of these whose owner the kernel reports as another
    // than the case's user. Root owns each on most hosts; where the case's user owns each, as
    // where root runs the case, this one step is not run.
    // SAFETY: `geteuid` takes no argument, touches no memory of the caller and always succeeds.
    let user = unsafe { libc::geteuid() };
    let foreign = ["/", "/usr", "/etc"]
        .map(Path::new)
        .into_iter()
        .find(|home| fs::metadata(home).is_ok_and(|held| held.uid() != user));
    if let Some(home) = foreign {
        let why = "its directory is another user's";
        assert_eq!(
            entry(home),
            (Some(1), String::new(), unopened(home, why), false)
        );
    } else {
        crate::restart::not_run("the case's user owns each directory that could be another's");
    }
    let output = "made: a line on standard output\n";
    assert_eq!(
        entry(&second),
        (Some(7), output.to_owned(), String::new(), true)
    );
    assert_eq!(
        stands(&second),
        format!("{held}made: a line on standard error\n")
    );
}

/// The runner's entry takes no file under a spelling that names a directory: one that ends in a
/// separator, or in a separator and a dot. An open of such a spelling finds no regular file, and
/// the directory and the name that the entry looks under hold neither end. This case gives the
/// entry a regular file of its own user whose last line stands open, under each of the two
/// spellings: the entry ends 1 behind its one line, with nothing on standard output, starts no
/// program and leaves the file's bytes as they stood, with no line feed behind them. Under the
/// file's plain spelling the entry starts the program, which ends 7, and the file holds the line
/// feed and the program's line behind its first bytes: the two refusals rest on the spelling's end
/// alone.
#[test]
fn the_runner_s_entry_takes_no_file_under_a_spelling_that_names_a_directory() {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    let held = "a line that stands open";
    fs::write(&file, held).expect("the stream's file is written");
    let made = case.dir.join("made");
    crate::stand_in::executable(&made, MADE_PROGRAM);
    let record = case.dir.join("record");
    // The entry's answer for the file under its spelling with `end` behind it.
    let entry = |end: &str| {
        let mut spelled = file.clone().into_os_string();
        spelled.push(end);
        entered(Path::new(&spelled), &made, &record)
    };
    let stands = || fs::read_to_string(&file).expect("the stream's file is read");
    for end in ["/", "/."] {
        let unopened = format!(
            "suite-with-selection: cannot open {}{end} for the standard error of {}: its spelling \
             names a directory\n",
            file.display(),
            made.display()
        );
        assert_eq!(
            entry(end),
            (Some(1), String::new(), unopened, false),
            "{end:?}"
        );
        assert_eq!(stands(), held, "{end:?}");
    }
    let output = "made: a line on standard output\n";
    assert_eq!(entry(""), (Some(7), output.to_owned(), String::new(), true));
    assert_eq!(
        stands(),
        format!("{held}\nmade: a line on standard error\n")
    );
}

/// The text of a program that records lines of its own status and then writes a text to its
/// standard error: it writes each line of `/proc/self/status` that matches `kept`, a pattern of
/// its shell's `case`, to the file its second argument names, and then its first argument to
/// standard error. It names its process by no number: a number is the process's own in its
/// process namespace, and the process file system at `/proc` can be one of another namespace,
/// where that number names another process. And it starts no other program: it reads its status
/// through a redirect of its own shell and writes with that shell's builtins. A shell can change
/// its signals where it starts a program: dash empties its mask of blocked signals there, and a
/// signal that stood blocked and pending then ends that shell at its default action.
///
/// One `read` takes the whole text ahead of the first pick. A `read` of one line seeks back to that
/// line's end, and the kernel renders the text again at each seek. The line `SigQ` counts the
/// signals queued for every process of the user, so where that count loses a digit between two such
/// reads, the next line comes without its first byte and matches no pattern. A program whose record
/// holds no byte ends with [`UNREAD`] and writes no text. Under `-p` Bash runs no file that
/// `BASH_ENV` names, which could start a program ahead of the script.
fn status_recorder(kept: &str) -> String {
    format!(
        r#"#!/bin/bash -p
IFS=$'\n' read -r -d '' -a lines < /proc/self/status
for line in "${{lines[@]}}"; do
  case $line in {kept}) printf '%s\n' "$line";; esac
done > "$2"
[ -s "$2" ] || exit {UNREAD}
printf '%s' "$1" >&2
"#
    )
}

/// The status of a program of [`status_recorder`] that picked no line of its status.
const UNREAD: i32 = 9;

/// What [`ran`] gives for `command`, which starts a program of [`status_recorder`] by itself or
/// through the runner's entry. A program that ended with [`UNREAD`] fails the case here, by the name
/// of its read and ahead of every comparison of a mask.
fn recorder_ran(command: Command) -> (ExitStatus, String, String) {
    let ended = ran(command, "the program did not end");
    assert_ne!(
        ended.0.code(),
        Some(UNREAD),
        "the program's read of its own /proc/self/status gave its record no line"
    );
    ended
}

/// The runner's entry starts each program's standard error at a line's start: where the stream's
/// file holds a byte and its last ends no line, the entry appends a line feed ahead of the start. The
/// stream's file takes every test program of its stream, and a marker that a program writes first,
/// such as `Terminated`, is a marker only as a whole line. This case starts a program through the
/// entry ten times: over one file six times with SIGXFSZ at its default action and then twice with
/// it ignored, and then twice at the default action over files of their own. The first leaves `.` with
/// no line end; the second writes
/// `Terminated` and its line end, which then stands on a line of its own; the third writes a line
/// behind that line end, and the fourth nothing behind the third's, and neither gains a byte. The
/// fifth leaves a line that a carriage return ends, at which the judge's reader ends a line as at
/// a line feed: the sixth's `Killed` stands behind it with no byte between, where an entry that
/// knows the line feed alone appends one. The last two starts go over a file of one byte and one of two
/// that end at a line feed, fewer bytes than the entry reads of a longer file, and add the program's
/// line alone: an entry that looks at three bytes whatever the file holds finds no line break at
/// their end and appends one. Each
/// program records the signals it ignores, from its own status and through no other program,
/// and each record equals that of the program started
/// with no entry: the entry, which writes its line feed with SIGXFSZ blocked in its thread and
/// changes no disposition, hands the program the
/// disposition it was started with. The case holds that for two dispositions, each set in the
/// started process: the default action, under which the record of the program started with no
/// entry holds no SIGXFSZ, and SIGXFSZ ignored, under which the record of the program started with no
/// entry holds that signal, and under which a start through the entry writes the entry's line
/// feed. An entry that sets the default behind its line feed hands on another record there, and one
/// that leaves the signal ignored behind it hands on another record under the default.
#[test]
fn a_program_started_through_the_entry_writes_its_standard_error_from_a_line_s_start() {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    fs::write(&file, "").expect("the stream's file is made");
    let [writer, record] = ["writer", "record"].map(|name| case.dir.join(name));
    crate::stand_in::executable(&writer, &status_recorder("SigIgn:*"));
    // The signals that the program ignores, started behind the words `ahead` with `text` to write,
    // after `setting`, where one is given, was made in the started process.
    let ignored = |ahead: Option<&Path>, text: &str, setting: Option<Setting>| {
        let mut command = match ahead {
            Some(file) => {
                let mut command = Command::new(BINARY);
                command
                    .arg(tree())
                    .args(["suite-with-selection", "--test-program-runner"])
                    .arg(file)
                    .arg(&writer);
                command
            }
            None => Command::new(&writer),
        };
        command.arg(text).arg(&record);
        if let Some(setting) = setting {
            setting.ahead_of(&mut command);
        }
        let (status, printed, errors) = recorder_ran(command);
        let through = ahead.is_some();
        assert_eq!(
            (status.code(), printed.as_str(), errors.as_str()),
            (Some(0), "", if through { "" } else { text }),
            "{text:?}"
        );
        let ignored = fs::read_to_string(&record).expect("the program's record is read");
        fs::remove_file(&record).expect("the program's record is removed");
        ignored
    };
    let stands = || fs::read_to_string(&file).expect("the stream's file is read");
    let plain = Some(Setting::SigxfszDefault);
    let direct = ignored(None, ".", plain);
    assert!(direct.starts_with("SigIgn:"), "{direct:?}");
    let clear = direct.trim_start_matches("SigIgn:").trim();
    let clear = u64::from_str_radix(clear, 16).expect("the record is a mask of signals");
    assert_eq!(clear & (1 << (libc::SIGXFSZ - 1)), 0, "{direct:?}");
    assert_eq!(ignored(Some(&file), ".", plain), direct);
    assert_eq!(stands(), ".");
    assert_eq!(ignored(Some(&file), "Terminated\n", plain), direct);
    assert_eq!(stands(), ".\nTerminated\n");
    assert_eq!(ignored(Some(&file), "a later line\n", plain), direct);
    assert_eq!(stands(), ".\nTerminated\na later line\n");
    assert_eq!(ignored(Some(&file), "", plain), direct);
    assert_eq!(stands(), ".\nTerminated\na later line\n");
    assert_eq!(ignored(Some(&file), "a returned line\r", plain), direct);
    assert_eq!(ignored(Some(&file), "Killed\n", plain), direct);
    let held = ".\nTerminated\na later line\na returned line\rKilled\n";
    assert_eq!(stands(), held);
    // The same under a disposition that is not the default: each start has SIGXFSZ ignored, and
    // the second start through the entry writes its line feed.
    let kept = ignored(None, ".", Some(Setting::SigxfszIgnored));
    let mask = kept.trim_start_matches("SigIgn:").trim();
    let mask = u64::from_str_radix(mask, 16).expect("the record is a mask of signals");
    assert_ne!(mask & (1 << (libc::SIGXFSZ - 1)), 0, "{kept:?}");
    assert_eq!(
        ignored(Some(&file), "open", Some(Setting::SigxfszIgnored)),
        kept
    );
    assert_eq!(
        ignored(Some(&file), "closed\n", Some(Setting::SigxfszIgnored)),
        kept
    );
    assert_eq!(stands(), format!("{held}open\nclosed\n"));
    for short in ["\n", "a\n"] {
        fs::write(&file, short).expect("the stream's file is written");
        assert_eq!(ignored(Some(&file), "Killed\n", plain), direct);
        assert_eq!(stands(), format!("{short}Killed\n"));
    }
}

/// A program that the entry starts holds its stream's file as its standard error and under no other
/// descriptor: the entry's own opens of the file, the one for appending and the one that reads the
/// file's last bytes, close as the program takes the entry's place. A program that held one more could
/// close its standard error and keep the file. The program here is a shell that has `readlink` name
/// what each of its descriptors is; the file ends in an open line, so the entry has made both opens.
/// Descriptors that the test runner handed down can stand beside the three streams, and the case reads
/// of them that they are not the file.
#[test]
fn a_program_that_the_entry_starts_holds_its_stream_s_file_as_its_standard_error_alone() {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    fs::write(&file, "open").expect("the stream's file is made");
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["suite-with-selection", "--test-program-runner"])
        .arg(&file)
        .args(["sh", "-c", "readlink /proc/$$/fd/2 /proc/$$/fd/*; exit 7"]);
    let (status, printed, errors) = ran(command, "the program did not end");
    assert_eq!(
        (status.code(), errors.as_str()),
        (Some(7), ""),
        "{status:?}"
    );
    let named = file.to_str().expect("a UTF-8 path");
    let mut held = printed.lines();
    assert_eq!(held.next(), Some(named), "{printed}");
    assert_eq!(held.filter(|held| *held == named).count(), 1, "{printed}");
}

/// What a program recorded in the file at `path`, as text. A case reads the record once the
/// program has ended, through the cases' reader of a marker,
/// [`marker`](crate::process_support::marker): one open that follows no link at the name and
/// cannot wait, of a regular file alone, and a read of that reader's bound at most. An entry of
/// another kind at the record's name, a FIFO among them, and a record of more bytes than the
/// bound fail the case there and hold it for no longer than that read.
fn record_at(path: &Path) -> String {
    let bytes = crate::process_support::marker(path).expect("the program's record is read");
    String::from_utf8(bytes).expect("the program's record is UTF-8 text")
}

/// The last bytes of the file at `path`, `most` at most, and every byte of a file that holds no
/// more. The file is opened once, by an open that follows no link at the name and cannot wait,
/// and is held to a regular file; the read starts `most` bytes ahead of the file's end as its
/// status gives it and takes `most` bytes at most. A case that expects a file's bytes asks for
/// one byte more than it expects: a file that holds a byte ahead of them then gives another
/// answer, and the case has read no further byte of it.
fn ending(path: &Path, most: u64) -> Vec<u8> {
    use std::io::{Seek, SeekFrom};
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .expect("the file opens");
    let found = file.metadata().expect("the file's status is read");
    assert!(found.is_file(), "{} is no regular file", path.display());
    file.seek(SeekFrom::Start(found.len().saturating_sub(most)))
        .expect("the file's position is set");
    let mut bytes = Vec::new();
    file.take(most)
        .read_to_end(&mut bytes)
        .expect("the file's last bytes are read");
    bytes
}

/// Sets the soft limit of the processes of the calling process's user to none and keeps the hard
/// limit. The process, and each program it becomes, can then start no further process: the
/// kernel refuses each `fork` of a user that is over its limit, but for a user it holds to no
/// such limit, as root. A case sets it in a process whose program is to start no other program.
fn no_further_process() -> io::Result<()> {
    let mut limit = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit64` writes one `rlimit64` through the pointer, which names `limit`.
    if unsafe { libc::getrlimit64(libc::RLIMIT_NPROC, &raw mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    limit.rlim_cur = 0;
    // SAFETY: `setrlimit64` reads one initialized `rlimit64` through the pointer.
    if unsafe { libc::setrlimit64(libc::RLIMIT_NPROC, &raw const limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The mask of signals that the line `name` of a program's status holds in `recorded`, the
/// program's record of lines of that status.
fn mask_of(recorded: &str, name: &str) -> u64 {
    let line = recorded.lines().find_map(|line| line.strip_prefix(name));
    let mask = line.unwrap_or_else(|| panic!("the record holds no {name}: {recorded:?}"));
    u64::from_str_radix(mask.trim(), 16).expect("the record holds a mask of signals")
}

/// A program that the entry starts gets a blocked signal and a pending instance of it as the
/// entry got them, also where the entry writes its line feed: an entry that finds SIGXFSZ
/// blocked in its thread writes with that mask, changes none, takes no pending instance and
/// changes no disposition. The case starts the
/// entry with SIGXFSZ blocked and one instance of it pending, both set in the started process,
/// over a file whose last line stands open, so the entry appends its line feed. The program
/// records the masks of its blocked and of its pending signals from its own status, which it
/// reads by no process number and through no other program, as [`status_recorder`] states:
/// SIGXFSZ is
/// blocked there and pending there, and the stream's file holds the line feed and the program's
/// line. The setup sends its instance to the process, so the case asks the process's pending
/// set alone, `ShdPnd`: an instance that stands pending for the program's thread alone is
/// another one, as an entry would leave that took the process's and raised one for its own
/// thread, and a program whose other thread unblocks the signal gets the first and not the
/// second. The started process is held to no further process, where its user is one that the
/// kernel holds to that limit: a recorder that starts another program then leaves no record,
/// on any shell. The case reads the record through an open that cannot wait, as a regular file and
/// within a bound, and of the stream's file its last bytes alone, one more than it expects. An
/// entry that sets the signal to ignore for its write discards the pending instance,
/// and the program's record holds none; one that leaves the signal unblocked behind its write
/// hands on another mask.
#[test]
fn a_program_started_through_the_entry_gets_a_signal_that_stood_blocked_and_pending() {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    fs::write(&file, "open").expect("the stream's file is made");
    let [recorder, record] = ["recorder", "record"].map(|name| case.dir.join(name));
    crate::stand_in::executable(&recorder, &status_recorder("SigBlk:*|SigPnd:*|ShdPnd:*"));
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["suite-with-selection", "--test-program-runner"])
        .args([&file, &recorder])
        .arg("a line\n")
        .arg(&record);
    // SAFETY: `pend_sigxfsz` and `no_further_process` make async-signal-safe system calls
    // alone, set no handler and touch no memory the parent shares. They run between `fork` and
    // `execve` in the started process, which has one thread there: the premise of
    // `pend_sigxfsz`.
    unsafe {
        command.pre_exec(|| {
            pend_sigxfsz()?;
            no_further_process()
        });
    }
    let (status, printed, errors) = recorder_ran(command);
    assert_eq!(
        (status.code(), printed.as_str(), errors.as_str()),
        (Some(0), "", ""),
        "{status:?}"
    );
    let recorded = record_at(&record);
    let mask = |name: &str| mask_of(&recorded, name);
    let signal = 1 << (libc::SIGXFSZ - 1);
    assert_ne!(
        mask("SigBlk:") & signal,
        0,
        "SIGXFSZ is not blocked in the program: {recorded:?}"
    );
    assert_ne!(
        mask("ShdPnd:") & signal,
        0,
        "no SIGXFSZ stands pending for the program's process: {recorded:?}"
    );
    assert_eq!(ending(&file, 13), b"open\na line\n");
}

/// An entry that cannot end its file's open last line starts no program. The stream's file stands
/// at the file size limit of the entry's process and its last byte is no line feed, so the entry's
/// line feed is a write past the limit. The write fails and no signal ends the entry: it ends 1
/// behind its one line, the program has made no file, and the stream's file holds its bytes.
#[test]
fn an_entry_that_cannot_end_its_file_s_open_last_line_starts_no_program() {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    File::create(&file)
        .and_then(|made| made.set_len(FILE_LIMIT))
        .expect("the file at the limit is made");
    let [maker, started] = ["maker", "started"].map(|name| case.dir.join(name));
    crate::stand_in::executable(&maker, "#!/bin/sh\n: > \"$1\"\n");
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["suite-with-selection", "--test-program-runner"])
        .args([&file, &maker, &started]);
    Setting::FileSizeLimited.ahead_of(&mut command);
    let (status, printed, errors) = ran(command, "the entry did not end");
    let said = format!(
        "suite-with-selection: cannot open {} for the standard error of {}: its last line cannot be \
         ended: File too large (os error 27)\n",
        file.display(),
        maker.display()
    );
    assert_eq!(
        (status.code(), printed.as_str(), errors),
        (Some(1), "", said),
        "{status:?}"
    );
    assert!(!started.exists(), "the program started");
    let length = fs::metadata(&file).expect("the file is read").len();
    assert_eq!(length, FILE_LIMIT);
}

/// A file whose last line a line break of more bytes than one ends takes no line feed. The stream's
/// file stands at the file size limit of the entry's process and ends in U+0085, U+2028 or U+2029,
/// at each of which the judge's reader ends a line: the entry writes nothing, the program starts,
/// by its status and the file it makes, and the stream's file holds its bytes. An entry that knows
/// the line breaks of one byte alone writes its line feed past the limit there and starts no
/// program. A fourth file ends in U+00E9 and U+0085, so the three bytes that the entry reads
/// start inside the character ahead of the line break and are no UTF-8 text as a whole: the
/// program starts there too, where an entry that reads the three bytes as one text finds no
/// line break, writes its line feed past the limit and starts none. The last byte of such a
/// character with no lead byte ahead of it is no line break: the
/// entry's line feed fails at the limit, and no program starts.
#[test]
fn an_entry_whose_file_ends_at_a_line_break_of_more_bytes_starts_its_program_at_the_limit() {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    let [maker, started] = ["maker", "started"].map(|name| case.dir.join(name));
    crate::stand_in::executable(&maker, "#!/bin/sh\n: > \"$1\"\n");
    let limit = usize::try_from(FILE_LIMIT).expect("the limit is a length");
    // The entry's status and line and whether the program started, over a file at the limit that
    // ends in `ending` and holds its bytes behind the start.
    let start = |ending: &[u8]| {
        let mut text = vec![b'.'; limit - ending.len()];
        text.extend_from_slice(ending);
        fs::write(&file, &text).expect("the file at the limit is made");
        let mut command = Command::new(BINARY);
        command
            .arg(tree())
            .args(["suite-with-selection", "--test-program-runner"])
            .args([&file, &maker, &started]);
        Setting::FileSizeLimited.ahead_of(&mut command);
        let (status, printed, errors) = ran(command, "the entry did not end");
        assert_eq!(printed, "", "{ending:?}");
        let held = fs::read(&file).expect("the stream's file is read");
        assert!(held == text, "the stream's file changed behind {ending:?}");
        let ran = started.exists();
        if ran {
            fs::remove_file(&started).expect("the program's file is removed");
        }
        (status.code(), errors, ran)
    };
    for ending in ["\u{85}", "\u{2028}", "\u{2029}", "\u{e9}\u{85}"] {
        assert_eq!(
            start(ending.as_bytes()),
            (Some(0), String::new(), true),
            "{ending:?}"
        );
    }
    let (code, errors, ran) = start(b"\x85");
    assert_eq!((code, ran), (Some(1), false), "{errors}");
    assert!(
        errors.ends_with("its last line cannot be ended: File too large (os error 27)\n"),
        "{errors}"
    );
}

/// A program that starts behind the entry's line feed has SIGXFSZ unblocked where the entry was
/// started with it unblocked: the entry blocks the signal for its write and unblocks it behind
/// the write. The case starts the entry with SIGXFSZ unblocked at its default action, both set
/// in the started process, over a file whose last line stands open, so the entry appends its
/// line feed. The program records its mask of blocked signals from its own status, and the bit
/// of SIGXFSZ is clear there; the stream's file holds the line feed and the program's line. An
/// entry that leaves the signal blocked behind its write hands the program another mask: a
/// write of that program past its file size limit then fails where the default action would
/// end the program.
///
/// The case runs once as it is and once where the kernel refuses each `rt_sigpending` of the started
/// process, and the program starts all the
/// same: the entry asks for no set of pending signals. An entry that asks for one ahead of its write
/// and takes the refusal for a failure starts no program.
#[test]
fn a_program_started_behind_the_entry_s_line_feed_has_sigxfsz_unblocked_as_the_entry_had_it() {
    sigxfsz_stays_unblocked(false);
    sigxfsz_stays_unblocked(true);
}

fn sigxfsz_stays_unblocked(denied: bool) {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    fs::write(&file, "open").expect("the stream's file is made");
    let [recorder, record] = ["recorder", "record"].map(|name| case.dir.join(name));
    crate::stand_in::executable(&recorder, &status_recorder("SigBlk:*"));
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["suite-with-selection", "--test-program-runner"])
        .args([&file, &recorder])
        .arg("a line\n")
        .arg(&record);
    // SAFETY: `default_sigxfsz` and `unblock` make async-signal-safe system calls alone, set no
    // handler and touch no memory the parent shares. `try_call_answered` makes two system calls and
    // allocates nothing, and its error, a number of the kernel's, ends the start.
    unsafe {
        command.pre_exec(move || {
            default_sigxfsz()?;
            unblock(libc::SIGXFSZ)?;
            if denied {
                crate::process_support::try_call_answered(libc::SYS_rt_sigpending, libc::EPERM)?;
            }
            Ok(())
        });
    }
    let (status, printed, errors) = recorder_ran(command);
    assert_eq!(
        (status.code(), printed.as_str(), errors.as_str()),
        (Some(0), "", ""),
        "{status:?}, rt_sigpending refused: {denied}"
    );
    let recorded = record_at(&record);
    assert_eq!(
        mask_of(&recorded, "SigBlk:") & (1 << (libc::SIGXFSZ - 1)),
        0,
        "SIGXFSZ is blocked in the program: {recorded:?}, rt_sigpending refused: {denied}"
    );
    assert_eq!(ending(&file, 13), b"open\na line\n");
}

/// Sets the whole mask of blocked signals of the thread that calls it to `mask`, a mask as a
/// process's status shows one, through the kernel's own call and not through the C library's,
/// which takes the signals it keeps for itself out of a mask it is given: the kernel blocks
/// those too. The kernel's set of signals is the eight bytes of `mask` on each target whose
/// kernel knows 64 signals.
fn mask_through_the_kernel(mask: u64) -> io::Result<()> {
    let set = (&raw const mask) as usize as libc::c_long;
    let how = libc::c_long::from(libc::SIG_SETMASK);
    // SAFETY: `rt_sigprocmask` reads eight bytes through its second word, which names `mask`,
    // a live value of that size, and writes no former mask through a null third word.
    let set =
        unsafe { crate::process_support::raw(libc::SYS_rt_sigprocmask, [how, set, 0, 8, 0, 0]) };
    if set != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// A program that starts behind the entry's line feed gets the whole mask of blocked signals
/// that the entry got: the entry blocks SIGXFSZ for its write and unblocks that one signal
/// behind it, and writes no whole mask. The case starts the entry with SIGXFSZ unblocked and
/// with the signals 32 and 33 blocked and no other, set through the kernel's own call in the
/// started process. glibc keeps those two for itself and takes them out of each mask it is
/// given, so an entry that reads its mask and sets that whole mask back behind its write
/// unblocks them: the program then starts with another mask where the stream's file ended in an
/// open line than where it did not. The program records its mask of blocked signals from its
/// own status. Over a file whose last line stands ended the entry writes nothing, and the
/// record is the mask that was set, which is the case's premise: a C library that unblocks
/// those signals at each program's start, as glibc ahead of 2.34 does in a program that holds
/// its thread library, hands on another mask there. Over a file whose last line stands open the
/// entry appends its line feed, and the record is the same whole mask.
#[test]
fn a_program_started_behind_the_entry_s_line_feed_gets_the_whole_mask_the_entry_got() {
    /// The signals 32 and 33, as a mask of a process's status.
    const KEPT: u64 = 0b11 << 31;
    let case = Case::new();
    let file = case.dir.join("stream.err");
    let [recorder, record] = ["recorder", "record"].map(|name| case.dir.join(name));
    crate::stand_in::executable(&recorder, &status_recorder("SigBlk:*"));
    // The program's mask of blocked signals and the last bytes of the stream's file, behind a
    // start through the entry over that file with `held` as its bytes.
    let started = |held: &str| {
        fs::write(&file, held).expect("the stream's file is written");
        let mut command = Command::new(BINARY);
        command
            .arg(tree())
            .args(["suite-with-selection", "--test-program-runner"])
            .args([&file, &recorder])
            .arg("a line\n")
            .arg(&record);
        // SAFETY: `default_sigxfsz` and `mask_through_the_kernel` make async-signal-safe system
        // calls alone, set no handler and touch no memory the parent shares.
        unsafe {
            command.pre_exec(|| {
                default_sigxfsz()?;
                mask_through_the_kernel(KEPT)
            });
        }
        let (status, printed, errors) = recorder_ran(command);
        assert_eq!(
            (status.code(), printed.as_str(), errors.as_str()),
            (Some(0), "", ""),
            "{held:?}"
        );
        let recorded = record_at(&record);
        fs::remove_file(&record).expect("the program's record is removed");
        let blocked = format!("{:016x}", mask_of(&recorded, "SigBlk:"));
        (blocked, ending(&file, 16))
    };
    let kept = format!("{KEPT:016x}");
    assert_eq!(
        started("closed\n"),
        (kept.clone(), b"closed\na line\n".to_vec()),
        "premise: a program that the entry starts with no write keeps the mask that was set"
    );
    assert_eq!(
        started("open"),
        (kept, b"open\na line\n".to_vec()),
        "behind the entry's line feed"
    );
}

/// Where the entry's take of its write's signal is refused, the entry ends with its status behind
/// its line and no signal ends it. The stream's file stands at the file size limit of the entry's
/// process with an open last line, and SIGXFSZ stands unblocked at its default action, so the
/// entry blocks the signal, its line feed fails past the limit and the write's signal stands
/// pending. The started process also holds a filter of system calls, the cases' injector, that
/// answers each `rt_sigtimedwait`, the call through which the C library of a 64-bit target takes
/// a pending signal, with `EPERM`. The entry reads that answer: it leaves the signal blocked,
/// ends 1 behind a line that names the write's error and the take's, and starts no program. An
/// entry that drops the answer unblocks the signal with the instance still pending, which ends
/// it at the default action with no line and no status.
#[cfg(target_pointer_width = "64")]
#[test]
fn an_entry_whose_take_of_its_write_s_signal_is_refused_ends_1_behind_its_line() {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    File::create(&file)
        .and_then(|made| made.set_len(FILE_LIMIT))
        .expect("the file at the limit is made");
    let [maker, started] = ["maker", "started"].map(|name| case.dir.join(name));
    crate::stand_in::executable(&maker, "#!/bin/sh\n: > \"$1\"\n");
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["suite-with-selection", "--test-program-runner"])
        .args([&file, &maker, &started]);
    // SAFETY: `limit_file_size` makes async-signal-safe system calls alone and touches no memory
    // the parent shares. `call_answered` makes two system calls and allocates nothing where the
    // kernel takes the filter; where the kernel refuses it, the helper's panic aborts the
    // started process, which the case then reads as a status that is no code.
    unsafe {
        command.pre_exec(|| {
            limit_file_size()?;
            crate::process_support::call_answered(libc::SYS_rt_sigtimedwait, libc::EPERM);
            Ok(())
        });
    }
    let (status, printed, errors) = ran(command, "the entry did not end");
    let said = format!(
        "suite-with-selection: cannot open {} for the standard error of {}: its last line cannot be \
         ended: File too large (os error 27), and the pending SIGXFSZ of that write could not be \
         taken: Operation not permitted (os error 1)\n",
        file.display(),
        maker.display()
    );
    assert_eq!(
        (status.code(), printed.as_str(), errors),
        (Some(1), "", said),
        "{status:?}"
    );
    assert!(!started.exists(), "the program started");
    let length = fs::metadata(&file).expect("the file is read").len();
    assert_eq!(length, FILE_LIMIT);
}

/// Installs on the thread that calls it a filter of system calls for the case of a write that
/// fails for another cause than a size limit. The filter answers each `write` of one byte with
/// `ENOSPC`, the error of a file system that is full, ends the process with SIGSYS at an
/// `rt_sigtimedwait`, and allows every other call, a write of more bytes among them. It stays
/// on the program that the process becomes.
fn refuse_one_byte_writes_and_end_at_a_take() -> io::Result<()> {
    let statement = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt,
        jf,
        k,
    };
    let number = |call: libc::c_long| u32::try_from(call).expect("a system call number");
    // `seccomp_data` holds the call's number at offset 0 and each argument as 8 bytes from
    // offset 16. A big-endian target stores an argument's low word 4 bytes further.
    let low = if cfg!(target_endian = "big") { 4 } else { 0 };
    let count = 16 + 8 * 2;
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let full = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::ENOSPC).expect("an errno");
    let mut filter = [
        statement(load, 0, 0, 0),
        statement(equal, 7, 0, number(libc::SYS_rt_sigtimedwait)),
        statement(equal, 0, 5, number(libc::SYS_write)),
        statement(load, 0, 0, count + low),
        statement(equal, 0, 3, 1),
        statement(load, 0, 0, count + 4 - low),
        statement(equal, 0, 1, 0),
        statement(libc::BPF_RET, 0, 0, full),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_KILL_PROCESS),
    ];
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).expect("the filter's length fits"),
        filter: filter.as_mut_ptr(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `PR_SET_NO_NEW_PRIVS` takes its arguments by value.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mode =
        libc::c_long::try_from(u64::from(libc::SECCOMP_SET_MODE_FILTER)).expect("the mode fits");
    let read = (&raw const program) as usize as libc::c_long;
    // SAFETY: `seccomp` reads `program` and the statements of `filter`, which both live through
    // the call, and writes nothing. The filter it installs runs no code of this process: it
    // answers a call, ends the process or allows the call, and touches no value that Rust code
    // owns or borrows.
    let installed =
        unsafe { crate::process_support::raw(libc::SYS_seccomp, [mode, 0, read, 0, 0, 0]) };
    if installed != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Behind a write that failed for another cause than the file size limit the entry takes no
/// pending instance of SIGXFSZ: such a write raised none, and an instance that stands pending
/// then is another sender's. The stream's file holds an open last line, SIGXFSZ stands
/// unblocked at its default action, and the started process holds a filter of system calls
/// that answers the entry's write of its line feed, a write of one byte, with `ENOSPC` and
/// ends the process with SIGSYS where it asks to take a pending signal. The entry ends 1 behind
/// the line of that write's error, which is a write of more bytes and passes the filter, and
/// starts no program; the stream's file holds its bytes. An entry that takes an instance behind
/// every failed write ends by SIGSYS there, with no line and no status.
#[test]
fn an_entry_whose_line_feed_fails_for_another_cause_than_the_limit_takes_no_signal() {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    fs::write(&file, "open").expect("the stream's file is made");
    let [maker, started] = ["maker", "started"].map(|name| case.dir.join(name));
    crate::stand_in::executable(&maker, "#!/bin/sh\n: > \"$1\"\n");
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["suite-with-selection", "--test-program-runner"])
        .args([&file, &maker, &started]);
    // SAFETY: the three helpers make async-signal-safe system calls alone, allocate nothing and
    // touch no memory the parent shares; the filter runs no code of the started process.
    unsafe {
        command.pre_exec(|| {
            default_sigxfsz()?;
            unblock(libc::SIGXFSZ)?;
            refuse_one_byte_writes_and_end_at_a_take()
        });
    }
    let (status, printed, errors) = ran(command, "the entry did not end");
    let said = format!(
        "suite-with-selection: cannot open {} for the standard error of {}: its last line cannot be \
         ended: No space left on device (os error 28)\n",
        file.display(),
        maker.display()
    );
    assert_eq!(
        (status.code(), printed.as_str(), errors),
        (Some(1), "", said),
        "{status:?}"
    );
    assert!(!started.exists(), "the program started");
    assert_eq!(ending(&file, 5), b"open");
}

/// Sets the soft limit of open descriptors of the process that calls it to `count` and keeps its hard
/// limit: the process then opens the descriptors below `count` and no further one. Ahead of that it marks
/// each descriptor from 3 to 65,535 that the process holds to close at its `execve`, so the program it
/// becomes has each number between its three streams and `count` free, whatever descriptors the test runner
/// inherited.
fn limit_descriptors(count: libc::rlim64_t) -> io::Result<()> {
    let mut limit = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit64` writes one `rlimit64` through the pointer, which names `limit`.
    if unsafe { libc::getrlimit64(libc::RLIMIT_NOFILE, &raw mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let held = i32::try_from(limit.rlim_cur.min(1 << 16)).unwrap_or(1 << 16);
    for descriptor in 3..held {
        // SAFETY: `fcntl` with `F_SETFD` takes a descriptor's number and one flag word by value; a
        // number that names no open descriptor is refused and changes nothing.
        unsafe { libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    limit.rlim_cur = count;
    // SAFETY: `setrlimit64` reads one initialized `rlimit64` through the pointer.
    if unsafe { libc::setrlimit64(libc::RLIMIT_NOFILE, &raw const limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The entry's open for appending holds the directory of its file no longer than the look at the
/// file needs it. The entry is started here with its three streams and a limit of seven open
/// descriptors, over an empty file: beside the copy of its standard error and the look at the file
/// it then has two descriptors left, which the directory of its descriptors' entries and one
/// further open take. The program starts, by its own status and the file it makes, and the stream's
/// file holds no byte. An entry that keeps its file's directory open through that open needs an
/// eighth descriptor and ends 1 there, with no program started.
#[test]
fn the_entry_s_open_for_appending_starts_its_program_with_four_descriptors_left() {
    let started = (Some(0), String::new(), true, String::new());
    assert_eq!(entry_with_descriptors(7, ""), started);
}

/// The entry's read of its file's last line needs one descriptor more than the read asks, since the crate's
/// reopen of a held file keeps its look at that file open through its open for data. At a limit of seven
/// descriptors a start over a file that holds one whole line ends 1 behind the entry's line, with no program
/// started and the file as it was. At a limit of eight the program starts over the same file. Over an empty
/// file, which the entry does not read, it starts at seven. A reopen that closes its look first starts the
/// program in each row: the decision that keeps the limit then goes, and this case with it.
#[test]
fn the_entry_s_read_of_its_last_line_starts_no_program_with_four_descriptors_left() {
    let refusal = "suite-with-selection: cannot open FILE for the standard error of touch: its last line \
                   cannot be ended: Too many open files (os error 24)\n";
    let rows = [
        (7, "a line\n", (Some(1), refusal, false)),
        (8, "a line\n", (Some(0), "", true)),
        (7, "", (Some(0), "", true)),
    ];
    for (count, held, (code, said, started)) in rows {
        let expected = (code, said.to_owned(), started, held.to_owned());
        let ended = entry_with_descriptors(count, held);
        assert_eq!(ended, expected, "{count}, {held:?}");
    }
}

/// Starts the entry with its three streams and a limit of `count` open descriptors, over a file with `held` as
/// its bytes. It returns the exit code, standard error with `FILE` for the file's path, whether the program
/// started, and the bytes of the file behind the end.
fn entry_with_descriptors(
    count: libc::rlim64_t,
    held: &str,
) -> (Option<i32>, String, bool, String) {
    let case = Case::new();
    let file = case.dir.join("stream.err");
    fs::write(&file, held).expect("the stream's file is made");
    let started = case.dir.join("started");
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["suite-with-selection", "--test-program-runner"])
        .arg(&file)
        .arg("touch")
        .arg(&started);
    // SAFETY: `limit_descriptors` makes async-signal-safe system calls alone and touches no memory
    // the parent shares.
    unsafe { command.pre_exec(move || limit_descriptors(count)) };
    let (status, printed, errors) = ran(command, "the entry did not end");
    assert_eq!(printed, "", "{status:?}");
    let shown = file.to_str().expect("a UTF-8 path");
    let own = errors.replace(shown, "");
    assert!(!own.contains("FILE"), "the entry's own words: {own}");
    (
        status.code(),
        errors.replace(shown, "FILE"),
        started.exists(),
        fs::read_to_string(&file).expect("the stream's file is read"),
    )
}

/// The tool makes each work file once, under a name that holds no entry, and an entry at such a name is
/// a fault: the tool neither follows nor cuts it. Here the build step's first call leaves, beside its
/// file, a link of a later work file's name to a file of the case's: the standard-error file of the
/// first stream, the file of the last stream, the file of the markers, and the first listing. The tool ends 1 behind the line
/// that names the file it could not make, with its directory removed, and the case's file holds its
/// bytes. Where the name is a stream's or the markers', no call of a stream started; where it is the listing's, the
/// streams ran and no listing's call started.
#[test]
fn an_entry_at_a_work_file_s_name_ends_the_tool_1_and_is_neither_followed_nor_cut() {
    for (name, streams_ran) in [
        ("tools.err", false),
        ("others.txt", false),
        ("markers.txt", false),
        ("list.txt", true),
    ] {
        let case = Case::new();
        let mut planned = passing();
        let kept = case.dir.join("a-file-of-the-case");
        let bytes = "the bytes of a file of the case\n";
        fs::write(&kept, bytes).expect("the case's file is written");
        planned.step("build-tools").link = Some((name, kept.clone()));
        let ended = case.judged(&planned, &[]);
        assert_eq!(ended.code, 1, "{name}: {}", ended.err);
        assert_eq!(
            ended.err,
            format!(
                "suite-with-selection: cannot make {}/{name}: File exists (os error 17)\n",
                ended.work()
            )
        );
        assert_eq!(
            fs::read_to_string(&kept).expect("the case's file is read"),
            bytes,
            "{name}"
        );
        let mut expected = BUILD.to_vec();
        if streams_ran {
            let mut calls: Vec<&str> = STREAMS
                .iter()
                .flat_map(|(_, calls)| calls.iter().copied())
                .collect();
            calls.sort_unstable();
            expected.extend(calls);
        }
        assert_eq!(sorted_steps(&ended.records), expected, "{name}");
    }
}

/// The last stream's `--doc` call excludes, beside the tools package, each member whose library sets
/// `doctest = false`, and no other: `cargo test --doc` runs such a library's doc tests all the same,
/// under a target that no listing holds. This case takes the excluded names from the recorded call of
/// a run and the field from each member's manifest, the members being the directories of `crates`
/// that hold one. A member that gains or drops the field without its name's edit in the tool's table
/// fails here, where a whole run would end at the judge's refusal. It also holds each member excluded
/// there to no dependency, target or feature table.
#[test]
fn the_last_doc_call_excludes_the_members_whose_library_sets_doctest_false_and_no_other() {
    let case = Case::new();
    let ended = case.judged(&passing(), &[]);
    assert_eq!(ended.code, 0, "{}", ended.err);
    let calls = ended.calls();
    let (_, words, _) = calls
        .iter()
        .find(|(step, _, _)| *step == "others-doc")
        .expect("the last stream's doc call ran");
    let mut excluded: Vec<&str> = words
        .windows(2)
        .filter(|pair| pair[0] == "--exclude" && pair[1] != "kestrike-tools")
        .map(|pair| pair[1])
        .collect();
    excluded.sort_unstable();
    let mut unset = Vec::new();
    for entry in fs::read_dir(tree().join("crates")).expect("the members' directory is listed") {
        let manifest = entry
            .expect("a member's entry is read")
            .path()
            .join("Cargo.toml");
        let Ok(text) = fs::read_to_string(&manifest) else {
            continue;
        };
        let document = toml::de::DeTable::parse(&text)
            .unwrap_or_else(|error| panic!("{} is no TOML: {error}", manifest.display()));
        let tables = document.get_ref();
        let field = |table: &str, key: &str| {
            let found = tables.get(table)?.get_ref().get(key)?;
            Some(found.get_ref().clone())
        };
        if matches!(
            field("lib", "doctest"),
            Some(toml::de::DeValue::Boolean(false))
        ) {
            let name = field("package", "name");
            let name = name
                .as_ref()
                .and_then(|name| name.as_str())
                .unwrap_or_else(|| panic!("{} names its package", manifest.display()));
            // The call that excludes the member finds the build step's builds while the member
            // holds no dependency, target or feature table, an empty table among them.
            for table in [
                "dependencies",
                "dev-dependencies",
                "build-dependencies",
                "target",
                "features",
            ] {
                assert!(
                    tables.get(table).is_none(),
                    "{name} declares the table {table}"
                );
            }
            unset.push(name.to_owned());
        }
    }
    unset.sort_unstable();
    assert_eq!(excluded, unset);
}
