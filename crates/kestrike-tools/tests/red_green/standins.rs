//! The stand-ins the real runner starts in a leg: a test executable and a `cargo`, each a POSIX `sh`
//! text that starts this test executable in a role, which reads the leg's plan, and a stub runner that
//! wraps the real runner. The test executable lists the test only when the carried
//! `table_tests.rs` is in its working directory; by default an attempt passes when `fix.marker` is there
//! and fails with the expected text otherwise, and a `plan.json` entry for the leg, named by the worktree
//! directory, sets another outcome.
//!
//! A role acts only in a process that claims the token of its start. The roles of a leg's two
//! programs and of the recorder put the streams their `sh` text handed over back on their standard
//! output and error before they act, so each of them and each child it starts holds the streams the
//! stand-in was started with.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::python::truthy;
use kestrike_tools::text::Text;
use rustix::process::{
    DumpableBehavior, Pid, Signal, dumpable_behavior, getppid, getsid, kill_process_group,
    set_dumpable_behavior,
};

use super::support::{
    BINARY, Done, EXPECT, FAILED, Fixture, PASSED, append, at, chmod, code_of, executable, members,
    private_dir, read, restored, state_of, text, write,
};
use crate::fis_support::role_aws::{object, string};
use crate::process_support::Pinned;
use crate::restart::{
    Start, TOKEN, bounded_started, role_needs_its_token, shell_token, shell_word, started_again,
    started_by_shell, waitable, without_token_with,
};

/// The variable that names the directory of the starts' tokens to the role of each stand-in a fixture
/// lays and to the recorder.
pub const STANDIN_STARTS: &str = "RED_GREEN_STANDIN_STARTS";
const EXECUTABLE_ROLE: &str = "red_green::standins::test_executable";
const CARGO_ROLE: &str = "red_green::standins::cargo";
const RECORDER_ROLE: &str = "red_green::standins::recorder";
/// The redirections with which a stand-in's `sh` text hands its standard output and error to its role
/// as descriptors 3 and 4, while libtest's own lines go to `/dev/null`.
const HANDED: &str = "3>&1 4>&2 1>/dev/null 2>/dev/null";
/// The byte a stand-in's `sh` text puts ahead of each word it hands to its role, which takes it off.
/// libtest reads each word behind `--` as the name of a case to run as well, and no case's name, a
/// Rust path, starts with this byte: a marked word selects no case.
const MARK: char = '=';
/// The exit status of a stand-in that refuses its words.
const REFUSED_WORDS: i32 = 124;

/// `plain_words` is shell text that ends its shell with [`REFUSED_WORDS`] and a line on standard error
/// where one of the shell's words holds a byte outside printable ASCII. libtest ends a start that
/// holds a word outside UTF-8 with exit 101 and no line, and each such word holds such a byte.
fn plain_words() -> String {
    format!(
        "(LC_ALL=C; for word do case \"$word\" in (*[!\\ -~]*) exit 1 ;; esac; done) || \
         {{ echo 'a stand-in takes words of printable ASCII alone' >&2; exit {REFUSED_WORDS}; }}\n"
    )
}

/// `role_text` is the POSIX `sh` text of a stand-in: it takes its token in `starts`, which `variable`
/// names to the role, and starts this test executable in `role` with the stand-in's words behind `--`
/// and its streams handed over as [`HANDED`] states. `words` is shell text that runs ahead of the
/// token, on the stand-in's words.
///
/// The words behind `--` reach libtest ahead of the role, and libtest holds them to two limits: each
/// is UTF-8, and each names a further case to run. [`marked_words`] is the `words` that keeps both
/// from a role: it refuses a word outside printable ASCII and marks each word. With no `words`, the
/// stand-in's caller hands over no word outside UTF-8 and none that is the name of a case.
///
/// The role runs under one test thread. libtest then waits for the case with no limit and prints
/// nothing while it runs; with more threads it writes a notice of a case that has run for 60 s to its
/// standard output, which a role that holds its leg would find on the stream it put back.
fn role_text(role: &str, variable: &str, starts: &Path, words: &str) -> String {
    let exe = std::env::current_exe().expect("the test executable is known");
    format!(
        "#!/bin/sh\n{variable}={}\nexport {variable}\n{words}{}exec {} --exact {role} \
         --test-threads 1 -- \"$@\" {HANDED}\n",
        shell_word(starts),
        shell_token(variable),
        shell_word(&exe)
    )
}

/// `marked_words` is shell text that refuses the shell's words as [`plain_words`] does and then puts
/// [`MARK`] ahead of each, which [`begun`] takes off.
fn marked_words() -> String {
    format!(
        "{}for word do set -- \"$@\" \"{MARK}$word\"; shift; done\n",
        plain_words()
    )
}

/// `lay` writes a leg's two programs into `state`: `kestrike`, the test executable, which starts the
/// role [`test_executable`], and `cargo`, which starts the role [`cargo`]. Each takes its token in
/// `starts` and hands its words over as [`marked_words`] leaves them.
pub fn lay(state: &Path, starts: &Path) {
    for (name, role) in [("kestrike", EXECUTABLE_ROLE), ("cargo", CARGO_ROLE)] {
        let text = role_text(role, STANDIN_STARTS, starts, &marked_words());
        executable(&state.join(name), &text);
    }
}

/// The shell words that start this test executable, the shell's `$0`, in the role [`recorder`] for the
/// leg `$1`, which they mark with [`MARK`], with the shell's streams handed over as [`HANDED`] states.
fn recorder_start() -> String {
    format!("\"$0\" --exact {RECORDER_ROLE} --test-threads 1 -- \"{MARK}$1\" {HANDED}")
}

/// `recorder_child` is shell text for a shell whose `$0` is this test executable and whose environment
/// names the directory of the starts in [`STANDIN_STARTS`]. The shell writes its own id there as the
/// token of one start, which no later redirection replaces while it stands, and starts the recorder
/// for the leg `$1` as its child, for which it does not wait. It exits 125 where the variable names no
/// absolute path, as the text of [`shell_token`] does, and refuses its words as [`plain_words`] does.
pub fn recorder_child() -> String {
    format!(
        "{}case \"${STANDIN_STARTS}\" in /*) (set -C; printf %s \"$$\" > \
         \"${STANDIN_STARTS}/{TOKEN}\") || exit 125 ;; *) exit 125 ;; esac; {} &",
        plain_words(),
        recorder_start()
    )
}

/// `recorder_exec` is shell text for such a shell, which takes the token of its own id and becomes
/// the recorder for the leg `$1`.
pub fn recorder_exec() -> String {
    format!(
        "{}{}exec {}",
        plain_words(),
        shell_token(STANDIN_STARTS),
        recorder_start()
    )
}

/// `begun` is the start of a role behind its token: the fixture's state directory and the stand-in's
/// words, each without the [`MARK`] its `sh` text put ahead of it; a word with no mark is the role's
/// failure. It reads the state first, so a claimed start with no environment of a fixture ends as a
/// failure of libtest's own, with exit 101 and nothing on the caller's streams. It then puts the
/// caller's standard error and standard output, which the stand-in's `sh` text handed over as
/// descriptors 4 and 3, back on descriptors 2 and 1. From the standard error on, a panic prints its
/// message there and ends the process with exit 1, and the standard output goes back behind that: no
/// result line of libtest's reaches the stand-in's output, so a stand-in that fails an expectation of
/// its own never reads as a test that failed.
fn begun() -> (PathBuf, Vec<String>) {
    let state = PathBuf::from(std::env::var_os("FAKE_STATE").expect("the stand-in has its state"));
    // SAFETY: each caller claimed the token of its start first, and the state read above stands, so
    // a fixture's stand-in started this process: the `sh` text that holds [`HANDED`] opened
    // descriptor 4, which nothing else in the process owns, as the caller's standard error.
    unsafe { restored(4, 2) };
    std::panic::set_hook(Box::new(|panic| {
        let _ = writeln!(io::stderr(), "{panic}");
        std::process::exit(1);
    }));
    // SAFETY: as for descriptor 4 above; descriptor 3 is the caller's standard output.
    unsafe { restored(3, 1) };
    let words = std::env::args()
        .skip_while(|arg| arg != "--")
        .skip(1)
        .map(|word| match word.strip_prefix(MARK) {
            Some(word) => word.to_owned(),
            None => panic!("the word {word:?} lacks the mark of a stand-in's word"),
        })
        .collect();
    (state, words)
}

/// `say` writes `text` to `stream` whole, with nothing left in a buffer of this process. A role writes
/// through the stream itself and never through a print macro: libtest captures what those write in a
/// case's thread, and a role's exit drops the capture with the process.
fn say(mut stream: impl Write, text: &str) {
    stream
        .write_all(text.as_bytes())
        .and_then(|()| stream.flush())
        .expect("the stand-in's output is written");
}

/// `named` is the path in `state` of the file whose name is `leg` and then `suffix`.
fn named(state: &Path, leg: &OsStr, suffix: &str) -> PathBuf {
    let mut name = leg.to_os_string();
    name.push(suffix);
    state.join(name)
}

/// `published` writes `text` to a file beside `path` that is named for this process and renames that
/// file to `path`, so a reader finds the file whole or not at all, also where two processes publish
/// the one path at a time.
fn published(path: &Path, text: &str) {
    let mut new = path.as_os_str().to_os_string();
    new.push(format!(".{}.new", std::process::id()));
    write(Path::new(&new), text);
    fs::rename(&new, path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `record_parent` reads this process's parent once and writes that id to `<leg>.pid`, then this
/// process's own id and the same parent id, as one line `<own> <parent>`, to `<leg>.standin`, which it
/// renames into place whole. A case that signals the recorded parent reads the pair and signals only
/// where the kernel still names that parent for the stand-in; `support::Fixture::recorded_parent`
/// holds that rule.
fn record_parent(state: &Path, leg: &OsStr) {
    let parent = std::os::unix::process::parent_id();
    write(&named(state, leg, ".pid"), parent.to_string());
    let record = format!("{} {parent}\n", std::process::id());
    published(&named(state, leg, ".standin"), &record);
}

/// `hung` writes this process's id to `supervised.pid`, starts a `sleep` of 600 s that holds this
/// process's streams and ignores SIGTERM where this process does, publishes that child's id in
/// `grandchild.pid`, and sleeps 600 s itself.
fn hung(state: &Path) {
    write(
        &state.join("supervised.pid"),
        std::process::id().to_string(),
    );
    let child = Command::new("/usr/bin/sleep")
        .arg("600")
        .spawn()
        .expect("the grandchild starts");
    published(&state.join("grandchild.pid"), &child.id().to_string());
    drop(child);
    std::thread::sleep(Duration::from_secs(600));
}

/// `input` is this process's standard input as a file: a second descriptor of the one open file. A
/// read through it fails where the caller handed over a descriptor that cannot be read, and a lock
/// dropped through it is the lock the caller's descriptor holds.
fn input() -> File {
    let duplicate = io::stdin().as_fd().try_clone_to_owned();
    File::from(duplicate.expect("standard input has a second descriptor"))
}

/// `path_text` is `path` as JSON text, each byte outside UTF-8 as the surrogate [`Text::from_os`]
/// gives.
fn path_text(path: &Path) -> Value {
    Value::String(Text::from_os(path.as_os_str()))
}

/// A leg as its stand-in reads it: the worktree the stand-in was started in, that directory's name,
/// and the leg's entry of the fixture's `plan.json`, empty where the plan names no such leg.
struct Leg {
    tree: PathBuf,
    name: OsString,
    plan: Object,
}

impl Leg {
    fn read(state: &Path) -> Self {
        let tree = std::env::current_dir().expect("the working directory is named");
        let name = tree
            .file_name()
            .expect("a leg tree has a name")
            .to_os_string();
        let Ok(Value::Object(legs)) = json::parse(&read(&state.join("plan.json"))) else {
            panic!("the plan is no JSON object");
        };
        let plan = match legs.get_text(&Text::from_os(&name)) {
            Some(Value::Object(leg)) => leg.clone(),
            None => Object::new(),
            Some(other) => panic!("the plan of the leg is no object: {other:?}"),
        };
        Self { tree, name, plan }
    }

    /// Whether the plan sets `key` to a value that holds as [`truthy`] reads it.
    fn sets(&self, key: &str) -> bool {
        self.plan.get(key).is_some_and(truthy)
    }

    /// `code` is the exit code the plan sets for `key`, 0 where it sets none.
    fn code(&self, key: &str) -> i32 {
        match self.plan.get(key) {
            Some(Value::Integer(code)) => code.to_string().parse().expect("an exit code fits"),
            None => 0,
            Some(other) => panic!("{key} is no integer: {other:?}"),
        }
    }
}

/// `snapshot` is each file under `tree` that is not named `.git`, keyed by its path below `tree`, with
/// its content as text: each byte outside UTF-8 as the surrogate [`Text::from_os`] gives, and `\r\n`
/// and `\r` read as `\n`. A link to a directory is no file and is not entered. A directory's entries
/// are taken whole or not at all, so one that cannot be listed to its end adds nothing, and each is a
/// directory where its entry says so: a directory that can be listed and not searched gives each
/// directory in it as one, which then cannot be listed.
fn snapshot(tree: &Path) -> Value {
    let (crlf, cr, lf) = (Text::from("\r\n"), Text::from("\r"), Text::from("\n"));
    let mut files = Object::new();
    let mut directories = vec![tree.to_path_buf()];
    while let Some(directory) = directories.pop() {
        let listed = fs::read_dir(&directory).and_then(Iterator::collect::<io::Result<Vec<_>>>);
        let Ok(entries) = listed else {
            continue;
        };
        for entry in entries {
            let (path, kind) = (entry.path(), entry.file_type());
            let linked = kind.as_ref().is_ok_and(fs::FileType::is_symlink) && path.is_dir();
            if kind.is_ok_and(|kind| kind.is_dir()) {
                directories.push(path);
            } else if !linked && path.file_name() != Some(OsStr::new(".git")) {
                let bytes =
                    fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                let content = Text::from_os(OsStr::from_bytes(&bytes));
                let below = path.strip_prefix(tree).expect("a listed file lies below");
                files.insert(
                    Text::from_os(below.as_os_str()),
                    Value::String(content.replace(&crlf, &lf).replace(&cr, &lf)),
                );
            }
        }
    }
    Value::Object(files)
}

/// `crash` ends this process by SIGSEGV. It first makes the process undumpable: such a process dies of
/// the signal with no core dump, so its end waits on no dump helper of the host and the watchdog counts
/// none. `flag` then holds what the kernel reads as the flag, ahead of the signal. The signal takes its
/// default action, where the Rust runtime's handler for it would return and let the process run on;
/// this thread no longer blocks it, where a start may have handed a mask that does; and it goes to
/// this thread, so the process ends before the call returns: a signal sent to the process can go to
/// another of its threads, and this one would run on until that thread took it.
fn crash(flag: &Path) -> ! {
    set_dumpable_behavior(DumpableBehavior::NotDumpable).expect("the process becomes undumpable");
    let dumpable = dumpable_behavior().expect("the kernel names the flag");
    write(flag, (dumpable as i32).to_string());
    let raised = signal_hook::low_level::emulate_default_handler(libc::SIGSEGV);
    panic!("SIGSEGV at its default action left the process running: {raised:?}");
}

/// `plant` puts an entry at the run's `receipt.json`, which the run then cannot write: a directory for
/// `block-receipt`, a file for `file-receipt` and for any other outcome a link to the fixture's
/// `planted.txt`. Each needs the name vacant: where an entry stands there, the role fails and the
/// entry stays as it was. The run's directory stands two levels above the attempt's output, which is
/// this process's standard output.
fn plant(state: &Path, outcome: &str) {
    let output = fs::read_link("/proc/self/fd/1").expect("standard output names a file");
    let run = output.parent().and_then(Path::parent);
    let receipt = run.expect("the output lies in a run").join("receipt.json");
    match outcome {
        "block-receipt" => fs::create_dir(&receipt),
        "file-receipt" => {
            File::create_new(&receipt).and_then(|mut file| file.write_all(b"planted\n"))
        }
        _ => std::os::unix::fs::symlink(state.join("planted.txt"), &receipt),
    }
    .unwrap_or_else(|error| panic!("{}: {error}", receipt.display()));
}

/// `failed` is what a failing attempt of `test` prints on standard output for `outcome`: libtest's
/// report with the panic message the outcome names, the expected text where it names no other, and for
/// the three `should_panic` outcomes that kind behind the test's name.
fn failed(test: &str, outcome: &str) -> String {
    let should_panic = " - should panic";
    let (kind, text) = match outcome {
        "other-text" | "stderr-text" => ("", "assertion failed: the counters moved"),
        "should-panic" => (
            should_panic,
            "note: panic did not contain expected string\n      panic message: \"the counters moved\"\n \
             expected substring: \"zzz\"",
        ),
        "non-string" => (
            should_panic,
            "Box<dyn Any>\nnote: expected panic with string value,\n found non-string value: \
             `TypeId(0x1)`\n     expected substring: \"zzz\"",
        ),
        "test-message" => ("", "test fixture lost a completion"),
        "adjacent" => ("", "first payload line\nsecond payload line"),
        "split" => (
            "",
            "first payload line\nnote: run with the payload split\nsecond payload line",
        ),
        "no-panic" => (
            should_panic,
            "note: test did not panic as expected at table_tests.rs:9:5",
        ),
        _ => ("", EXPECT),
    };
    format!(
        "test {test}{kind} ... FAILED\n\nfailures:\n\n---- {test} stdout ----\n\n\
         thread '{test}' (4242) panicked at table_tests.rs:9:5:\n{text}\n\
         note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\
         note: Some details are omitted, run with `RUST_BACKTRACE=full` for a verbose backtrace.\n\
         stack backtrace:\n   0: table_tests::frame\n             at ./table_tests.rs:9:5\n\n\
         \nfailures:\n    {test}\n\n{FAILED}\n"
    )
}

/// The test executable of a leg, as the runner starts it. With `--list` it writes the tree's
/// [`snapshot`] to `<leg>-tree.json` and lists the test behind `--exact` where the tree holds
/// `table_tests.rs` and no `--ignored` is given. Otherwise it runs one attempt, whose outcome is the
/// plan's `attempt`, or `pass` where the tree holds `fix.marker` and `fail` where it holds none: `hang`
/// and `stubborn` hold the attempt as [`hung`] does, the second with SIGTERM ignored; `crash` ends by
/// SIGSEGV; an outcome that ends in `-receipt` blocks the run's receipt as [`plant`] does and passes;
/// `other-test` fails another test with the expected text; `stderr-text` puts the expected text on
/// standard error alone. A passing attempt exits 0 and a failing one prints [`failed`] and exits 101.
/// An `attempt` that holds as [`truthy`] reads it and is no string fails the role behind the attempt's
/// first line: taken for none, it would run the default outcome of a plan that names another.
#[test]
fn test_executable() {
    if started_by_shell(STANDIN_STARTS).is_none() {
        return;
    }
    let (state, words) = begun();
    let leg = Leg::read(&state);
    let has = |word: &str| words.iter().any(|given| given == word);
    let exact = words.iter().position(|word| word == "--exact");
    let mut test = words[exact.expect("the runner names a test") + 1].clone();
    record_parent(&state, &leg.name);
    if has("--list") {
        write(
            &named(&state, &leg.name, "-tree.json"),
            json::line(&snapshot(&leg.tree)),
        );
        let listed = leg.tree.join("table_tests.rs").exists() && !has("--ignored");
        let line = if listed {
            format!("{test}: test\n")
        } else {
            "\n".to_owned()
        };
        say(io::stdout(), &line);
        std::process::exit(0);
    }
    let planned = leg.plan.get("attempt").filter(|named| truthy(named));
    say(io::stdout(), "running 1 test\n");
    let mut outcome = match planned {
        Some(Value::String(named)) => named.to_string(),
        Some(other) => panic!("the plan's attempt is no string: {other:?}"),
        None if leg.tree.join("fix.marker").exists() => "pass".to_owned(),
        None => "fail".to_owned(),
    };
    if outcome == "hang" || outcome == "stubborn" {
        if outcome == "stubborn" {
            // SAFETY: `signal` takes an integer and the ignoring disposition, which SIGTERM takes.
            unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
        }
        hung(&state);
    }
    if outcome == "crash" {
        crash(&named(&state, &leg.name, ".dumpable"));
    }
    if outcome.ends_with("-receipt") {
        plant(&state, &outcome);
        outcome = "pass".to_owned();
    }
    if outcome == "other-test" {
        test = "storage::device::table_tests::another_test".to_owned();
        outcome = "fail".to_owned();
    }
    if outcome == "pass" {
        say(io::stdout(), &format!("test {test} ... ok\n\n{PASSED}\n"));
        std::process::exit(0);
    }
    if outcome == "stderr-text" {
        let panic =
            format!("thread '{test}' (4242) panicked at stderr_fixture.rs:1:1:\n{EXPECT}\n");
        say(io::stderr(), &panic);
    }
    say(io::stdout(), &failed(&test, &outcome));
    std::process::exit(101);
}

#[test]
fn the_test_executable_acts_only_where_it_claims_its_token() {
    guarded(EXECUTABLE_ROLE);
}

/// `lock_held` opens the build lock in `target` as the run names it and reports whether another open
/// of that file holds the lock. A lock the probe takes goes with the probe's close.
fn lock_held(target: &Path) -> bool {
    let probe = OpenOptions::new()
        .append(true)
        .create(true)
        .open(target.join("red-green.lock"))
        .expect("the build lock opens");
    match probe.try_lock() {
        Ok(()) => false,
        Err(TryLockError::WouldBlock) => true,
        Err(TryLockError::Error(error)) => panic!("the build lock is probed: {error}"),
    }
}

/// `build` is the line a build adds to `builds.txt`: the leg, the build's words, whether the probe
/// found the build lock `held`, what the build's standard input holds, the session of the runner that
/// started it, and the build directories, the count of codegen units and the LTO setting its environment names.
fn build(leg: &Leg, words: &[String], held: bool) -> Value {
    let variable = |name: &str| {
        std::env::var_os(name).map_or(Value::Null, |value| Value::String(Text::from_os(&value)))
    };
    let mut input_bytes = Vec::new();
    input()
        .read_to_end(&mut input_bytes)
        .expect("the build's standard input reads");
    let session = getsid(getppid()).expect("the runner has a session");
    let session =
        u64::try_from(session.as_raw_nonzero().get()).expect("a session's id is positive");
    object(vec![
        ("leg", Value::String(Text::from_os(&leg.name))),
        (
            "argv",
            Value::Array(words.iter().map(|word| string(word)).collect()),
        ),
        ("lock_held", Value::Bool(held)),
        (
            "stdin",
            Value::String(Text::from_os(OsStr::from_bytes(&input_bytes))),
        ),
        ("runner_session", Value::Integer(Integer::from(session))),
        ("target_dir", variable("CARGO_TARGET_DIR")),
        ("build_dir", variable("CARGO_BUILD_BUILD_DIR")),
        ("units", variable("CARGO_PROFILE_RELEASE_CODEGEN_UNITS")),
        ("lto", variable("CARGO_PROFILE_RELEASE_LTO")),
    ])
}

/// `artifact` is the message of a finished build: the test target behind `--test`, or the library of
/// `kestrike` where the words name none, with the fixture's test executable as what was built.
fn artifact(state: &Path, words: &[String]) -> Value {
    let (name, kind) = match words.iter().position(|word| word == "--test") {
        Some(at) => (words[at + 1].as_str(), "test"),
        None => ("kestrike", "lib"),
    };
    let target = object(vec![
        ("name", string(name)),
        ("kind", Value::Array(vec![string(kind)])),
    ]);
    object(vec![
        ("reason", string("compiler-artifact")),
        ("target", target),
        ("profile", object(vec![("test", Value::Bool(true))])),
        ("executable", path_text(&state.join("kestrike"))),
    ])
}

/// The `cargo` of a leg, as the runner starts it. `-V` prints a version and `metadata` the packages
/// `kestrike` and `fixture-pkg` at the tree's manifest, with the plan's `metadata_exit` as its exit
/// code; neither records a parent. Any other words are a build: it records its parent, adds its
/// [`build`] line to `builds.txt`, whose `lock_held` is the lock's state at that point, and at its end
/// prints its [`artifact`]. Between the line and the artifact the plan can have it replace the run's
/// temporary directory by a link to `link_temp`, unlock its standard input and record in
/// `unlocked-held` whether the build lock is still held (`unlock`), hold the build as [`hung`] does
/// (`build_hang`), or fail with the exit code `build_exit` and no artifact. A `link_temp` that holds
/// as [`truthy`] reads it and is no path fails the build ahead of any move of the temporary directory.
#[test]
fn cargo() {
    if started_by_shell(STANDIN_STARTS).is_none() {
        return;
    }
    let (state, words) = begun();
    let leg = Leg::read(&state);
    if words == ["-V"] {
        say(io::stdout(), "cargo 1.99.0 (5f94df478 2026-08-27)\n");
        std::process::exit(0);
    }
    if words.first().is_some_and(|word| word == "metadata") {
        let manifest = path_text(&leg.tree.join("Cargo.toml"));
        let packages = ["kestrike", "fixture-pkg"].map(|name| {
            object(vec![
                ("name", string(name)),
                ("version", string("0.1.0")),
                ("manifest_path", manifest.clone()),
            ])
        });
        let metadata = object(vec![("packages", Value::Array(packages.into()))]);
        say(io::stdout(), &format!("{}\n", json::line(&metadata)));
        std::process::exit(leg.code("metadata_exit"));
    }
    record_parent(&state, &leg.name);
    let target = std::env::var_os("CARGO_TARGET_DIR").expect("the leg names its build directory");
    let target = PathBuf::from(target);
    let line = json::line(&build(&leg, &words, lock_held(&target)));
    append(&state.join("builds.txt"), format!("{line}\n").as_bytes());
    if let Some(aim) = leg.plan.get("link_temp").filter(|aim| truthy(aim)) {
        let Value::String(aim) = aim else {
            panic!("the plan's link_temp is no string: {aim:?}");
        };
        let aim = aim.to_os().expect("the link's aim is a path");
        let temp = leg.tree.parent().expect("a leg tree lies in a directory");
        let mut moved = temp.as_os_str().to_os_string();
        moved.push(".moved");
        fs::rename(temp, &moved).expect("the temporary directory moves aside");
        std::os::unix::fs::symlink(aim, temp).expect("the link takes its place");
    }
    if leg.sets("unlock") {
        input()
            .unlock()
            .expect("the build's standard input is unlocked");
        write(&state.join("unlocked-held"), lock_held(&target).to_string());
    }
    if leg.sets("build_hang") {
        hung(&state);
    }
    if leg.sets("build_exit") {
        say(io::stderr(), "error: could not compile\n");
        std::process::exit(leg.code("build_exit"));
    }
    let message = json::line(&artifact(&state, &words));
    say(io::stdout(), &format!("{message}\n"));
    std::process::exit(0);
}

#[test]
fn the_cargo_acts_only_where_it_claims_its_token() {
    guarded(CARGO_ROLE);
}

/// The recorder records its parent for the leg its first word names, as the test executable of a leg
/// does at its start and the `cargo` at the start of a build, and sleeps 600 s. A shell starts it as
/// its child behind a token that holds the shell's own id, or becomes it behind the token a shell
/// takes for its own id.
#[test]
fn recorder() {
    if started_again(STANDIN_STARTS).is_none() && started_by_shell(STANDIN_STARTS).is_none() {
        return;
    }
    let (state, words) = begun();
    let leg = words.first().expect("the recorder is given its leg");
    record_parent(&state, OsStr::new(leg));
    std::thread::sleep(Duration::from_secs(600));
    std::process::exit(0);
}

#[test]
fn the_recorder_acts_only_where_it_claims_its_token() {
    guarded(RECORDER_ROLE);
}

/// `guarded` holds the role `case` to its token. With the directory of starts empty the role returns,
/// and behind a token of the shell's kind and no environment of a fixture it fails on the state it
/// lacks: [`role_needs_its_token`] asserts both. With no token and a fixture's state named to it, the
/// role returns as well and leaves each entry of that state as it stood, by name and by content.
fn guarded(case: &str) {
    let lacks = "the stand-in has its state";
    role_needs_its_token(case, &[STANDIN_STARTS], STANDIN_STARTS, lacks);
    let fx = Fixture::new();
    let held = || {
        let entries = fs::read_dir(&fx.state).expect("the state lists");
        let mut files: Vec<(OsString, Vec<u8>)> = entries
            .map(|entry| entry.expect("an entry lists"))
            .map(|entry| {
                let content = fs::read(entry.path()).expect("an entry of the state reads");
                (entry.file_name(), content)
            })
            .collect();
        files.sort();
        files
    };
    let before = held();
    let state = fx.state.to_str().expect("a scratch path is UTF-8");
    without_token_with(case, &[STANDIN_STARTS], &[("FAKE_STATE", state)]).passed();
    assert!(held() == before, "the role acted on a state with no token");
}

/// `standin` is a start of the fixture's stand-in `program` with `words`: in the fixture's repository,
/// with the fixture's environment, as the leader of a process group of its own.
fn standin(fx: &Fixture, program: &str, words: &[impl AsRef<OsStr>]) -> Command {
    let mut command = Command::new(fx.state.join(program));
    command
        .args(words)
        .current_dir(&fx.repo)
        .env_clear()
        .envs(fx.env.iter().cloned())
        .process_group(0);
    command
}

/// `ended` starts `command`, the leader of a group of its own, and returns its end with what it wrote
/// to the standard output and standard error it has as pipes. A start that has not ended and closed
/// both inside [`WAIT`] is killed with its group and fails the case.
fn ended(mut command: Command) -> Done {
    waitable().unwrap_or_else(|reason| panic!("the stand-in is not started: {reason}"));
    let child = command.spawn().expect("the stand-in starts");
    let output = bounded_started(child, WAIT);
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    Done {
        code: code_of(output.status),
        stdout: text(&output.stdout),
        stderr: text(&output.stderr),
    }
}

/// `direct` starts the fixture's stand-in `program` with `words` as [`standin`] does, with `input` as
/// its standard input, and returns its end as [`ended`] does.
fn direct(fx: &Fixture, program: &str, words: &[impl AsRef<OsStr>], input: Stdio) -> Done {
    let mut command = standin(fx, program, words);
    command
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    ended(command)
}

/// `recorder_shell` is a start of `/bin/sh` with `text`, one of the recorder's two shell texts, for
/// the leg `leg`: the shell's `$0` is this test executable, it runs in the fixture's state directory
/// with the fixture's environment, which names the fixture's directory of starts in
/// [`STANDIN_STARTS`], and it leads a process group of its own.
fn recorder_shell(fx: &Fixture, text: &str, leg: &OsStr) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", text])
        .arg(std::env::current_exe().expect("the test executable is known"))
        .arg(leg)
        .current_dir(&fx.state)
        .env_clear()
        .envs(fx.env.iter().cloned())
        .env(STANDIN_STARTS, &fx.starts)
        .process_group(0);
    command
}

/// A role that fails an expectation of its own, here a plan that is no object, ends with exit 1 and
/// its words on standard error alone. A result line of libtest's on its standard output, with
/// libtest's exit 101, would read to the runner as a test that failed.
#[test]
fn a_role_that_fails_an_expectation_of_its_own_exits_1_and_prints_no_result_line() {
    let fx = Fixture::new();
    fx.plan("[]");
    let done = direct(&fx, "kestrike", &["--exact", "a::test"], Stdio::null());
    assert_eq!(done.code, 1, "{}", done.shown());
    assert_eq!(done.stdout, "", "{}", done.shown());
    assert!(
        done.stderr.contains("the plan is no JSON object"),
        "{}",
        done.shown()
    );
}

/// A plan's `attempt` or `link_temp` that holds and is no string fails its role with exit 1: the
/// attempt behind its first line and with no summary, the build with the fixture's root where it
/// stood. A role that took such a value for none would run the default outcome and build, and the run
/// of a plan that names another outcome would read as proven.
#[test]
fn a_plan_value_that_holds_and_is_no_string_fails_its_role() {
    let mut fx = Fixture::new();
    fx.plan(r#"{"repo": {"attempt": true, "link_temp": 1}}"#);
    let done = direct(&fx, "kestrike", &["--exact", "a::test"], Stdio::null());
    assert_eq!(done.code, 1, "{}", done.shown());
    assert_eq!(done.stdout, "running 1 test\n", "{}", done.shown());
    assert!(
        done.stderr.contains("the plan's attempt is no string"),
        "{}",
        done.shown()
    );
    let build_directory = fx.root.clone().into_os_string();
    fx.env.push(("CARGO_TARGET_DIR".into(), build_directory));
    let done = direct(&fx, "cargo", &["test", "--no-run"], Stdio::null());
    assert_eq!(done.code, 1, "{}", done.shown());
    assert_eq!(done.stdout, "", "{}", done.shown());
    assert!(
        done.stderr.contains("the plan's link_temp is no string"),
        "{}",
        done.shown()
    );
    let mut moved = fx.root.clone().into_os_string();
    moved.push(".moved");
    assert!(
        fx.repo.is_dir() && !Path::new(&moved).exists(),
        "the fixture's root stands where it stood: {}",
        done.shown()
    );
}

/// A build whose standard input cannot be read fails with exit 1 and adds no line to `builds.txt`.
/// The cases that require an emptied lock file on a build's standard input rest on that: a read that
/// took such a descriptor as empty would meet them.
#[test]
fn a_build_whose_standard_input_cannot_be_read_fails() {
    let mut fx = Fixture::new();
    let unreadable = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(fx.root.join("write-only"))
        .expect("the file opens for writing alone");
    let build_directory = fx.root.clone().into_os_string();
    fx.env.push(("CARGO_TARGET_DIR".into(), build_directory));
    let done = direct(&fx, "cargo", &["test", "--no-run"], unreadable.into());
    assert_eq!(done.code, 1, "{}", done.shown());
    assert_eq!(done.stdout, "", "{}", done.shown());
    assert!(
        done.stderr.contains("the build's standard input reads"),
        "{}",
        done.shown()
    );
    assert!(fx.builds().is_empty(), "{}", done.shown());
}

/// A build's line holds what the build's standard input holds: here the bytes of a file it is handed
/// for reading. The cases that require an emptied lock file there read this member, and a line that
/// always held an empty text would meet them over a lock file that was not emptied.
#[test]
fn a_build_s_line_holds_what_its_standard_input_holds() {
    let mut fx = Fixture::new();
    let held = fx.root.join("held");
    write(&held, "held\n");
    let build_directory = fx.root.clone().into_os_string();
    fx.env.push(("CARGO_TARGET_DIR".into(), build_directory));
    let input = File::open(&held).expect("the file opens for reading");
    let done = direct(&fx, "cargo", &["test", "--no-run"], input.into());
    assert_eq!(done.code, 0, "{}", done.shown());
    let inputs: Vec<String> = fx
        .builds()
        .iter()
        .map(|build| text(at(build, "stdin")))
        .collect();
    assert_eq!(inputs, ["held\n"], "{}", done.shown());
}

/// Each stand-in ends with the exit code its outcome names: 101 for an attempt that fails, and for the
/// `cargo` the code its plan gives a `metadata` and a build. Each code here is one that a role's own
/// failure, which ends with exit 1, does not give.
#[test]
fn a_stand_in_ends_with_the_exit_code_its_outcome_names() {
    let mut fx = Fixture::new();
    fx.plan(r#"{"repo": {"attempt": "fail", "metadata_exit": 3, "build_exit": 7}}"#);
    let attempt = direct(&fx, "kestrike", &["--exact", "a::test"], Stdio::null());
    assert_eq!(attempt.code, 101, "{}", attempt.shown());
    assert!(
        attempt
            .stdout
            .starts_with("running 1 test\ntest a::test ... FAILED\n")
            && attempt.stdout.ends_with(&format!("\n{FAILED}\n")),
        "{}",
        attempt.shown()
    );
    let words = ["metadata", "--format-version", "1"];
    let metadata = direct(&fx, "cargo", &words, Stdio::null());
    assert_eq!(metadata.code, 3, "{}", metadata.shown());
    assert!(
        metadata.stdout.starts_with(r#"{"packages":"#),
        "{}",
        metadata.shown()
    );
    let build_directory = fx.root.clone().into_os_string();
    fx.env.push(("CARGO_TARGET_DIR".into(), build_directory));
    let build = direct(&fx, "cargo", &["test", "--no-run"], Stdio::null());
    assert_eq!(build.code, 7, "{}", build.shown());
    assert_eq!(
        [build.stdout.as_str(), build.stderr.as_str()],
        ["", "error: could not compile\n"],
        "{}",
        build.shown()
    );
}

/// A listing names the test where its tree holds `table_tests.rs` and its words hold no `--ignored`,
/// and prints one empty line otherwise, each with exit 0 and nothing on standard error, and each
/// writes the snapshot of its tree. The runner takes a test that the listing under `--ignored` names
/// for an ignored one, and a test that no listing names for absent.
#[test]
fn a_listing_names_the_test_in_a_tree_that_holds_it_and_none_under_ignored() {
    let fx = Fixture::new();
    let bare = fx.root.join("bare");
    private_dir(&bare);
    write(&bare.join("notes.txt"), "notes\n");
    for (tree, words, listed) in [
        (
            &fx.repo,
            &["--list", "--exact", "a::test"][..],
            "a::test: test\n",
        ),
        (
            &fx.repo,
            &["--list", "--exact", "--ignored", "a::test"][..],
            "\n",
        ),
        (&bare, &["--list", "--exact", "a::test"][..], "\n"),
    ] {
        let mut command = standin(&fx, "kestrike", words);
        command
            .current_dir(tree)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let done = ended(command);
        let shown = format!("{words:?} in {}: {}", tree.display(), done.shown());
        assert_eq!(done.code, 0, "{shown}");
        assert_eq!(
            [done.stdout.as_str(), done.stderr.as_str()],
            [listed, ""],
            "{shown}"
        );
    }
    let notes = BTreeMap::from([("notes.txt".to_owned(), "notes\n".to_owned())]);
    assert_eq!(members(&fx.tree_of("bare")), notes);
    assert!(members(&fx.tree_of("repo")).contains_key("table_tests.rs"));
}

/// The `cargo` answers `-V` with its version line and `metadata` with the packages `kestrike` and
/// `fixture-pkg` at the manifest of the tree it runs in, each as one line on standard output with
/// exit 0 and nothing on standard error. Neither is a build: neither adds a line to `builds.txt` or
/// records a parent.
#[test]
fn the_cargo_prints_its_version_line_and_the_two_packages_at_the_tree_s_manifest() {
    let fx = Fixture::new();
    let manifest = json::line(&path_text(&fx.repo.join("Cargo.toml")));
    let package = |name: &str| {
        format!(r#"{{"name": "{name}", "version": "0.1.0", "manifest_path": {manifest}}}"#)
    };
    let packages = format!(
        "{{\"packages\": [{}, {}]}}\n",
        package("kestrike"),
        package("fixture-pkg")
    );
    for (words, printed) in [
        (&["-V"][..], "cargo 1.99.0 (5f94df478 2026-08-27)\n"),
        (
            &["metadata", "--format-version", "1"][..],
            packages.as_str(),
        ),
    ] {
        let done = direct(&fx, "cargo", words, Stdio::null());
        assert_eq!(done.code, 0, "{words:?}: {}", done.shown());
        assert_eq!(
            [done.stdout.as_str(), done.stderr.as_str()],
            [printed, ""],
            "{words:?}"
        );
    }
    assert!(fx.builds().is_empty(), "neither start is a build");
    assert!(
        !fx.state.join("repo.standin").exists(),
        "neither start records a parent"
    );
}

/// A plan value that does not hold, as [`truthy`] reads it, is read as none. An `attempt` that is
/// empty, null, zero or false leaves the outcome to the tree, which here holds `fix.marker`, so the
/// attempt passes. A build whose `link_temp`, `unlock`, `build_hang` and `build_exit` do not hold
/// moves no directory, unlocks nothing and ends with its artifact and exit 0. A role that took a
/// value's presence for its holding would fail such an attempt and end such a build without its
/// artifact.
#[test]
fn a_plan_value_that_does_not_hold_is_read_as_none() {
    let mut fx = Fixture::new();
    for attempt in [r#""""#, "null", "0", "false"] {
        fx.plan(&format!(r#"{{"repo": {{"attempt": {attempt}}}}}"#));
        let done = direct(&fx, "kestrike", &["--exact", "a::test"], Stdio::null());
        assert_eq!(done.code, 0, "{attempt}: {}", done.shown());
        assert_eq!(
            [done.stdout.as_str(), done.stderr.as_str()],
            [
                format!("running 1 test\ntest a::test ... ok\n\n{PASSED}\n").as_str(),
                ""
            ],
            "{attempt}"
        );
    }
    fx.plan(r#"{"repo": {"link_temp": "", "unlock": 0, "build_hang": false, "build_exit": null}}"#);
    let build_directory = fx.root.clone().into_os_string();
    fx.env.push(("CARGO_TARGET_DIR".into(), build_directory));
    let done = direct(&fx, "cargo", &["test", "--no-run"], Stdio::null());
    assert_eq!(done.code, 0, "{}", done.shown());
    assert!(
        done.stdout
            .starts_with(r#"{"reason": "compiler-artifact", "#)
            && done.stdout.ends_with("}\n"),
        "{}",
        done.shown()
    );
    assert_eq!(done.stderr, "", "{}", done.shown());
    let mut moved = fx.root.clone().into_os_string();
    moved.push(".moved");
    assert!(
        fx.repo.is_dir() && !Path::new(&moved).exists(),
        "the fixture's root stands where it stood: {}",
        done.shown()
    );
    assert!(
        !fx.state.join("unlocked-held").exists(),
        "the build unlocked nothing: {}",
        done.shown()
    );
}

/// A word that is the name of a case of this executable reaches its stand-in as a word and starts no
/// case: here the test executable's stand-in runs the attempt of a test named as the `cargo` role is.
/// libtest takes each word behind `--` for a case to run as well, so the word as it stands would start
/// that role first, which would claim the stand-in's token and act in its place. The recorder's shell
/// text marks its leg as well: started for a leg that has the `cargo` role's name, the shell becomes
/// the recorder, which records its parent for that leg, and no build is logged.
#[test]
fn a_word_that_names_a_case_reaches_its_stand_in_as_a_word() {
    let fx = Fixture::new();
    fx.plan(r#"{"repo": {"attempt": "pass"}}"#);
    let done = direct(&fx, "kestrike", &["--exact", CARGO_ROLE], Stdio::null());
    assert_eq!(done.code, 0, "{}", done.shown());
    assert_eq!(
        done.stdout,
        format!("running 1 test\ntest {CARGO_ROLE} ... ok\n\n{PASSED}\n"),
        "{}",
        done.shown()
    );
    assert_eq!(done.stderr, "", "{}", done.shown());
    let mut shell = recorder_shell(&fx, &recorder_exec(), OsStr::new(CARGO_ROLE))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the shell starts");
    let _guard = Pinned::child(&shell);
    let record = fx.state.join(format!("{CARGO_ROLE}.standin"));
    let begun = Instant::now();
    while !record.exists() {
        if let Some(status) = shell.try_wait().expect("the shell is polled") {
            panic!("the shell ended with no record: {status}");
        }
        assert!(begun.elapsed() < WAIT, "no record inside {WAIT:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fx.build_legs(), Vec::<String>::new());
    // The shell is unreaped here, so its id names the group it leads.
    kill_process_group(Pid::from_child(&shell), Signal::KILL).expect("the shell's group ends");
    shell.wait().expect("the recorder is reaped");
}

/// A stand-in refuses a word that holds a byte outside printable ASCII, with a line of its own on
/// standard error and [`REFUSED_WORDS`], ahead of its token: the directory of starts stays empty. A
/// word outside UTF-8 is such a word; handed on, it would end the start inside libtest with exit 101
/// and no line on either stream. Each of the recorder's two shell texts refuses such a leg likewise.
#[test]
fn a_stand_in_refuses_a_word_outside_printable_ascii() {
    let fx = Fixture::new();
    let refused = |what: String, done: Done| {
        let shown = format!("{what}: {}", done.shown());
        assert_eq!(done.code, REFUSED_WORDS, "{shown}");
        assert_eq!(done.stdout, "", "{shown}");
        assert_eq!(
            done.stderr, "a stand-in takes words of printable ASCII alone\n",
            "{shown}"
        );
        let starts = fs::read_dir(&fx.starts).expect("the starts list");
        assert_eq!(starts.count(), 0, "{shown}");
    };
    for word in [&b"a\xffb"[..], "caf\u{e9}".as_bytes(), b"a\tb"] {
        for program in ["kestrike", "cargo"] {
            let words = [OsStr::new("--exact"), OsStr::from_bytes(word)];
            let done = direct(&fx, program, &words, Stdio::null());
            refused(format!("{program} {word:?}"), done);
        }
    }
    for (name, text) in [
        ("recorder_child", recorder_child()),
        ("recorder_exec", recorder_exec()),
    ] {
        let mut shell = recorder_shell(&fx, &text, OsStr::from_bytes(b"a\xffb"));
        shell
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        refused(name.to_owned(), ended(shell));
    }
}

/// A `crash` attempt ends by SIGSEGV where its start hands it a mask that blocks the signal, with its
/// first line alone on its output and the undumpable flag recorded. A role that set the default action
/// and raised the signal under that mask would run on, into the failure of the role with exit 1.
#[test]
fn a_crash_attempt_dies_of_sigsegv_where_its_start_blocks_the_signal() {
    let fx = Fixture::new();
    fx.plan(r#"{"repo": {"attempt": "crash"}}"#);
    let mut command = Command::new("/usr/bin/env");
    command
        .arg("--block-signal=SEGV")
        .arg(fx.state.join("kestrike"))
        .args(["--exact", "a::test"])
        .current_dir(&fx.repo)
        .env_clear()
        .envs(fx.env.iter().cloned())
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let done = ended(command);
    assert_eq!(done.code, -libc::SIGSEGV, "{}", done.shown());
    assert_eq!(
        [done.stdout.as_str(), done.stderr.as_str()],
        ["running 1 test\n", ""],
        "{}",
        done.shown()
    );
    assert_eq!(read(&fx.state.join("repo.dumpable")), "0");
}

/// An attempt that plants a receipt replaces no entry: where a file or a link stands at the run's
/// `receipt.json`, each of the three outcomes fails its role with exit 1 behind the attempt's first
/// line, and the entry, and the file a link names, stay as they were. A file planted by a write that
/// truncates would empty either.
#[test]
fn a_planted_receipt_replaces_no_entry_that_stands() {
    let fx = Fixture::new();
    let (run, kept) = (fx.root.join("run"), fx.root.join("kept.txt"));
    let (leg, receipt) = (run.join("leg"), run.join("receipt.json"));
    private_dir(&run);
    private_dir(&leg);
    write(&kept, "kept\n");
    for linked in [false, true] {
        if linked {
            fs::remove_file(&receipt).expect("the standing file goes");
            std::os::unix::fs::symlink(&kept, &receipt).expect("the link is made");
        } else {
            write(&receipt, "kept\n");
        }
        for outcome in ["block-receipt", "file-receipt", "link-receipt"] {
            fx.plan(&format!(r#"{{"repo": {{"attempt": "{outcome}"}}}}"#));
            let output = leg.join("attempt.stdout");
            let mut command = standin(&fx, "kestrike", &["--exact", "a::test"]);
            command
                .stdin(Stdio::null())
                .stdout(File::create(&output).expect("the attempt's output opens"))
                .stderr(Stdio::piped());
            let done = ended(command);
            let shown = format!("{outcome}, linked {linked}: {}", done.shown());
            assert_eq!(done.code, 1, "{shown}");
            assert!(done.stderr.contains("receipt.json"), "{shown}");
            assert_eq!(read(&output), "running 1 test\n", "{shown}");
            assert_eq!(receipt.is_symlink(), linked, "{shown}");
            assert_eq!(
                [read(&receipt), read(&kept)],
                ["kept\n", "kept\n"],
                "{shown}"
            );
        }
    }
}

/// The snapshot holds each file below the tree by its path and as text, `\r\n` and `\r` read as `\n`
/// and a byte outside UTF-8 as its surrogate, which is no replacement character. It holds no file
/// named `.git`, enters no link to a directory, and takes nothing from a directory it cannot list,
/// which a directory inside one that can be listed and not searched is; a user who can list every
/// directory, as root can, lists those too.
#[test]
fn a_snapshot_reads_each_file_as_text_and_enters_no_linked_or_unlistable_directory() {
    let fx = Fixture::new();
    let tree = fx.root.join("tree");
    let below = tree.join("closed/below");
    for directory in [
        &tree,
        &tree.join("sub"),
        &tree.join("sealed"),
        &tree.join("closed"),
        &below,
    ] {
        private_dir(directory);
    }
    for (path, content) in [
        ("returns.txt", "a\r\nb\rc\n"),
        (".git", "gitdir: elsewhere\n"),
        ("sub/inner.rs", "inner\n"),
        ("sealed/hidden.rs", "hidden\n"),
        ("closed/below/deep.rs", "deep\n"),
    ] {
        write(&tree.join(path), content);
    }
    write(&tree.join("raw.txt"), b"a\xffb\n");
    std::os::unix::fs::symlink(tree.join("sub"), tree.join("linked")).expect("the link is made");
    chmod(&tree.join("sealed"), 0o000);
    chmod(&tree.join("closed"), 0o400);
    let mut expected = vec![
        ("raw.txt", "a\u{fffd}b\n"),
        ("returns.txt", "a\nb\nc\n"),
        ("sub/inner.rs", "inner\n"),
    ];
    if fs::read_dir(tree.join("sealed")).is_ok() {
        expected.push(("sealed/hidden.rs", "hidden\n"));
    }
    if fs::read_dir(&below).is_ok() {
        expected.push(("closed/below/deep.rs", "deep\n"));
    }
    let expected: BTreeMap<String, String> = expected
        .into_iter()
        .map(|(path, content)| (path.to_owned(), content.to_owned()))
        .collect();
    let taken = snapshot(&tree);
    assert_eq!(members(&taken), expected);
    let Value::Object(files) = &taken else {
        panic!("a snapshot is an object: {taken:?}");
    };
    let raw = Value::String(Text::from_os(OsStr::from_bytes(b"a\xffb\n")));
    assert_eq!(files.get("raw.txt"), Some(&raw), "{taken:?}");
}

const STUB_STARTS: &str = "RED_GREEN_STUB_STARTS";
const STUB_ROLE: &str = "red_green::standins::stub";
const LESSOR_STARTED: &str = "RED_GREEN_LESSOR_STARTED";
const LESSOR_ROLE: &str = "red_green::standins::lessor";
/// `WAIT` bounds each stub or lessor wait and each direct start of a stand-in.
const WAIT: Duration = Duration::from_secs(60);

/// `stub_runner` writes at `path` the POSIX `sh` stub runner: it starts this test executable in the
/// role [`stub`] with the stub's arguments, its standard output as descriptor 3 and its standard error
/// as descriptor 4, and takes its token in `starts`.
pub fn stub_runner(path: &Path, starts: &Path) {
    if !starts.exists() {
        fs::create_dir(starts).expect("the stub's starts directory is made");
    }
    executable(path, &role_text(STUB_ROLE, STUB_STARTS, starts, ""));
}

/// In the leg's `stub` mode `stop`, from `plan.json`, the stub prints a traceback line and exits 1
/// before it starts the tool. In the other modes it forwards the arguments after `--` to the built
/// tool, and its mode can drop the verdict or the announcement, remove the stderr file, announce the
/// base leg's artifact, leave a named pipe with no writer in the artifact's place (`pipe`), or, in
/// `leased` mode, name the leg's `attempt-1.stdout` to the [`lessor`] that the case started and wait
/// for the write lease that it takes there and holds until the case has sent its signal. In `holder` mode, the stub writes its process
/// ID to `stub.pid`, leaves a `sleep` that holds its standard error open, records the `sleep` process
/// ID in `holder.pid`, and exits with the tool's output.
#[test]
fn stub() {
    if started_by_shell(STUB_STARTS).is_none() {
        return;
    }
    let state = PathBuf::from(std::env::var_os("FAKE_STATE").expect("the stub has its state"));
    for descriptor in [3, 4] {
        // SAFETY: `fcntl` takes two integers and a flag; the wrapper opened both descriptors.
        let set = unsafe { libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC) };
        assert_eq!(set, 0, "descriptor {descriptor} closes on exec");
    }
    // SAFETY: the wrapper opened descriptors 3 and 4 for this process, and nothing else owns them.
    let (mut out, mut err) = unsafe { (File::from_raw_fd(3), File::from_raw_fd(4)) };
    let here = std::env::current_dir().expect("the working directory is named");
    let leg = here
        .file_name()
        .expect("a leg tree has a name")
        .to_string_lossy();
    let plan = json::parse(&fs::read_to_string(state.join("plan.json")).unwrap_or_default())
        .unwrap_or(Value::Null);
    let mode = match &plan {
        Value::Object(plan) => match plan.get(&leg) {
            Some(Value::Object(step)) => match step.get("stub") {
                Some(Value::String(mode)) => mode.to_string(),
                _ => "stop".to_owned(),
            },
            _ => "stop".to_owned(),
        },
        _ => "stop".to_owned(),
    };
    if mode == "stop" {
        out.write_all(b"Traceback (most recent call last): the runner stopped\n")
            .expect("the line is written");
        std::process::exit(1);
    }
    let args: Vec<OsString> = std::env::args_os()
        .skip_while(|arg| arg != "--")
        .skip(1)
        .collect();
    let done = Command::new(BINARY)
        .args(&args)
        .stdin(Stdio::inherit())
        .output()
        .expect("the built tool runs");
    let mut stdout = String::from_utf8_lossy(&done.stdout).into_owned();
    let mut stderr = String::from_utf8_lossy(&done.stderr).into_owned();
    let own = stderr
        .lines()
        .filter_map(|line| line.strip_prefix("artifact: "))
        .next_back()
        .map(PathBuf::from)
        .expect("the tool names its artifact");
    match mode.as_str() {
        "no-verdict" => stdout.clear(),
        "no-artifact" => {
            stderr = stderr
                .split_inclusive('\n')
                .filter(|line| !line.starts_with("artifact: "))
                .collect();
        }
        "no-stderr" => {
            fs::remove_file(own.with_file_name("attempt-1.stderr")).expect("the file goes");
        }
        "other-leg" => {
            let run = own.parent().and_then(Path::parent).expect("the leg's run");
            let base = fs::read_dir(run)
                .expect("the run lists")
                .map(|entry| entry.expect("an entry lists").path())
                .find(|path| path.to_string_lossy().ends_with("-base"))
                .expect("the base leg's directory stands");
            stderr.push_str(&format!(
                "artifact: {}\n",
                base.join("artifact.json").display()
            ));
        }
        "pipe" => {
            fs::remove_file(&own).expect("the artifact goes");
            let mut made = Command::new("/usr/bin/mkfifo");
            made.arg(&own).stdin(Stdio::null());
            assert!(
                made.status().expect("mkfifo runs").success(),
                "the pipe is made"
            );
        }
        "leased" => leased(
            &own.with_file_name("attempt-1.stdout"),
            &state.join(format!("{leg}-leased")),
        ),
        "holder" => held(&state, &err),
        _ => {}
    }
    out.write_all(stdout.as_bytes())
        .expect("the output is written");
    err.write_all(stderr.as_bytes())
        .expect("the errors are written");
    std::process::exit(done.status.code().unwrap_or(1));
}

#[test]
fn the_stub_acts_only_where_it_claims_its_token() {
    role_needs_its_token(
        STUB_ROLE,
        &[STUB_STARTS],
        STUB_STARTS,
        "the stub has its state",
    );
}

/// `leased` publishes the path of the leg's attempt output in the mark `ready`, for the [`lessor`]
/// that the case started ahead of its run, and waits until that lessor has decided its lease: it
/// holds its write lease on `output`, or it has left the mark of a mount that grants none or of a
/// call that failed.
fn leased(output: &Path, marker: &Path) {
    let path = output.to_str().expect("the attempt output's path is text");
    published(&marked(marker, "ready"), path);
    let decided = || {
        ["held", "unleasable", "failed"]
            .iter()
            .any(|kind| marked(marker, kind).exists())
    };
    let begun = Instant::now();
    while !decided() {
        assert!(begun.elapsed() < WAIT, "the lessor decides its lease");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The command that starts [`lessor`] for the marker prefix `marker`, with the token of its start.
/// With `refused`, the lessor gets the word [`UNLEASABLE`] behind the marker and acts as on a
/// mount that grants no lease. The caller sets the command's streams, owns the child and holds
/// the token until the child has ended.
pub(crate) fn lessor_start(marker: &Path, refused: bool) -> (Command, Start) {
    let exe = std::env::current_exe().expect("the test executable is known");
    let mut command = Command::new(exe);
    command
        .args(["--exact", LESSOR_ROLE, "--test-threads", "1", "--"])
        .arg(marker);
    if refused {
        command.arg(UNLEASABLE);
    }
    let start = Start::of(&mut command, LESSOR_STARTED);
    (command, start)
}

/// The word behind the lessor's marker with which a case has the lessor act as on a mount that
/// grants no lease, and the kind of the mark the lessor leaves for such a mount.
const UNLEASABLE: &str = "unleasable";

/// The mark `kind` of the marker prefix `marker`: the prefix, a dot and the kind.
fn marked(marker: &Path, kind: &str) -> PathBuf {
    let mut path = marker.as_os_str().to_os_string();
    path.push(".");
    path.push(kind);
    PathBuf::from(path)
}

/// `held` writes this process's ID to `stub.pid` and starts a `sleep` that holds `err` as its standard
/// error, with the `sleep` process ID published whole in `holder.pid`.
fn held(state: &Path, err: &File) {
    fs::write(state.join("stub.pid"), std::process::id().to_string()).expect("stub.pid");
    let holder = Command::new("/usr/bin/sleep")
        .arg("600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(err.try_clone().expect("the errors are held")))
        .process_group(0)
        .spawn()
        .expect("the holder starts");
    published(&state.join("holder.pid"), &holder.id().to_string());
    drop(holder);
}

/// The value of `F_SETSIG` in Linux's `fcntl.h`.
const F_SETSIG: libc::c_int = 10;

/// `READY_WAIT` bounds the lessor's wait for the stub's `ready` mark: the case starts the lessor
/// ahead of its run, and the legs ahead of the leased one run first.
const READY_WAIT: Duration = Duration::from_secs(120);

/// `LEASE_WAIT` bounds the lessor's retries of a lease that the kernel answers with `EAGAIN`. It
/// ends ahead of [`WAIT`], within which the stub waits for the lessor's decision, so the stub reads
/// that decision and not the end of its own wait.
const LEASE_WAIT: Duration = Duration::from_secs(30);

/// The lessor is a child of the case, which starts it ahead of its run through [`lessor_start`],
/// asks its good exit behind the run's end, and ends it where the case fails first. It takes the
/// marker prefix as its first argument, and the word [`UNLEASABLE`] behind it where the case has
/// it act as on a mount that grants no lease. Each mark is written under another name and
/// renamed, so a
/// reader finds it whole, and each failed call or failed mark is a failing exit: the lessor first
/// leaves `MARKER.failed` with the call and its error, which the case's waits read.
///
/// The lessor waits up to [`READY_WAIT`] for `MARKER.ready`, in which the stub names the leg's
/// attempt output. Under the word [`UNLEASABLE`] it then leaves `MARKER.unleasable` and ends
/// well, with no open of that output. Else it opens that output with no wait, holds the
/// descriptor to a regular file, and
/// takes a write lease on it. A mount that grants no lease answers `EINVAL`: the lessor leaves
/// `MARKER.unleasable` with the error and ends well. The kernel answers `EAGAIN` while another
/// open file description of the output stands, as a copy that a fork of another process holds
/// until its exec; one that still stands at [`LEASE_WAIT`] is a lease that the mount grants and
/// the fixture cannot take, and a failed call like every other error. With its lease the lessor
/// creates `MARKER.held`.
///
/// The tool's first open of the leased output, which does not wait, begins the lease's break, and
/// its second open waits for the lessor. Once the break has begun, the lessor creates
/// `MARKER.reached` and waits up to 60 s for `MARKER.signalled`, which the case puts in place
/// whole behind its signal and which holds the run's process ID. If `MARKER.signalled` exists,
/// the lessor creates `MARKER.released`. It then reads whether the run still lives, lets the lease
/// go, and creates `MARKER.freed` where the run lived: a run that ended at the signal, ahead of
/// its read, is a zombie of the case by then and leaves no `MARKER.freed`. The tool's open lasts
/// until the lessor lets the lease go. The kernel sends the lease's break signal as SIGURG, which
/// the lessor ignores by default.
#[test]
fn lessor() {
    if started_again(LESSOR_STARTED).is_none() {
        return;
    }
    let args: Vec<PathBuf> = std::env::args_os()
        .skip_while(|arg| arg != "--")
        .skip(1)
        .map(PathBuf::from)
        .collect();
    let (marker, refused) = match args.as_slice() {
        [marker] => (marker, false),
        [marker, word] if word.as_os_str() == UNLEASABLE => (marker, true),
        _ => panic!("the lessor takes a marker and the word {UNLEASABLE}: {args:?}"),
    };
    let mark = |kind: &str, text: &str| published(&marked(marker, kind), text);
    let fail = |call: &str, error: &dyn std::fmt::Display| -> ! {
        let reason = format!("{call}: {error}");
        mark("failed", &reason);
        panic!("{reason}");
    };
    let ready = marked(marker, "ready");
    let begun = Instant::now();
    let output = loop {
        match fs::read_to_string(&ready) {
            Ok(path) => break PathBuf::from(path),
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                fail("the read of the stub's ready mark", &error)
            }
            Err(_) if begun.elapsed() < READY_WAIT => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => fail(
                "the wait for the stub's ready mark",
                &format_args!("none within {}s", READY_WAIT.as_secs()),
            ),
        }
    };
    if refused {
        return mark(UNLEASABLE, "the case has the lessor take no lease");
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(&output)
        .unwrap_or_else(|error| fail("the open of the attempt output", &error));
    match file.metadata() {
        Ok(status) if status.is_file() => {}
        Ok(_) => fail("the attempt output", &"the entry is no regular file"),
        Err(error) => fail("the status of the attempt output", &error),
    }
    let descriptor = file.as_raw_fd();
    // SAFETY: `file` keeps the descriptor open, and `F_SETSIG` takes an integer signal number.
    let signalled = || unsafe { libc::fcntl(descriptor, F_SETSIG, libc::SIGURG) };
    // SAFETY: `file` keeps the descriptor open, and `F_SETLEASE` takes an integer lease type.
    let lease = |kind: libc::c_int| unsafe { libc::fcntl(descriptor, libc::F_SETLEASE, kind) };
    // SAFETY: `file` keeps the descriptor open, and `F_GETLEASE` takes no argument.
    let kind = || unsafe { libc::fcntl(descriptor, libc::F_GETLEASE) };
    let begun = Instant::now();
    loop {
        if signalled() != 0 {
            fail("F_SETSIG", &io::Error::last_os_error());
        }
        if lease(libc::F_WRLCK) == 0 {
            break;
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EINVAL) => return mark(UNLEASABLE, &error.to_string()),
            Some(libc::EAGAIN) if begun.elapsed() < LEASE_WAIT => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Some(libc::EAGAIN) => fail(
                "F_SETLEASE",
                &format_args!(
                    "{error}: another open of the attempt output stood for {}s",
                    LEASE_WAIT.as_secs()
                ),
            ),
            _ => fail("F_SETLEASE", &error),
        }
    }
    mark("held", "");
    let waited = Instant::now();
    loop {
        match kind() {
            libc::F_WRLCK if waited.elapsed() < WAIT => {
                std::thread::sleep(Duration::from_millis(5));
            }
            libc::F_WRLCK => fail(
                "the wait for the lease's break",
                &format_args!("none began within {}s", WAIT.as_secs()),
            ),
            state if state < 0 => fail("F_GETLEASE", &io::Error::last_os_error()),
            _ => break,
        }
    }
    mark("reached", "");
    let signal = marked(marker, "signalled");
    let waited = Instant::now();
    while !signal.exists() && waited.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    if signal.exists() {
        mark("released", "");
    }
    std::thread::sleep(Duration::from_millis(200));
    let run = fs::read_to_string(&signal)
        .ok()
        .and_then(|pid| pid.trim().parse::<i32>().ok());
    let lived = run.is_some_and(|pid| state_of(pid).is_some_and(|state| state != 'Z'));
    if lease(libc::F_UNLCK) != 0 {
        fail(
            "F_SETLEASE to let the lease go",
            &io::Error::last_os_error(),
        );
    }
    if lived {
        mark("freed", "");
    }
}

/// The role's part of a trace of its thread, which the case makes through `Running::traced`.
/// The role names the thread that runs the tool, its own, in `MARKER.thread`, and waits up to
/// [`WAIT`] for the case's word: `MARKER.traced` once the case traces that thread, or
/// `MARKER.untraced` where the host refused the trace. The role calls this ahead of the run, so
/// a trace that stands does so ahead of the run's first step and of each leg's start.
pub(crate) fn await_tracer(marker: &Path) {
    let task = fs::read_link("/proc/thread-self").expect("the kernel names the role's thread");
    let thread = task.file_name().expect("the thread's entry has a name");
    published(&marked(marker, "thread"), &thread.to_string_lossy());
    let decided = || {
        ["traced", "untraced"]
            .iter()
            .any(|kind| marked(marker, kind).exists())
    };
    let begun = Instant::now();
    while !decided() {
        assert!(begun.elapsed() < WAIT, "the case decides its trace");
        std::thread::sleep(Duration::from_millis(10));
    }
}
