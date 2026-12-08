//! Each row of `attempts_recorded.json` holds one arrangement of the test executable that `select` and
//! `attempt` start: the answer to each of its calls (the arguments it receives, the bytes of its two
//! streams and how it ends), the outcome of `select` with the `artifact.json` bytes behind it, the
//! outcome of each attempt with its entry of `attempts` less the clock members, the run directory's
//! names with the bytes of the listing and attempt files, and the lines in which the executable logs
//! its calls. The member `recorded` names the commit, the interpreter's release, the blob of each file
//! the recorder loaded, the host's `uname` and `cpu`, the stand-in Cargo's answers and the recorder's
//! command text. A row's `library` member holds the outcomes, entries, bytes or logs that replace the
//! recorded ones.
//!
//! Each row runs in a state of its own: the stand-ins of [`super::standins`] play Cargo and `rustc`,
//! and this test executable runs [`role`] behind a POSIX `sh` wrapper that sets the core file size
//! limit to 0 and passes the original stdout and stderr as descriptors 3 and 4.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::process::Interrupt;
use kestrike_tools::test_run::{Run, Stop, attempt, build, select};
use kestrike_tools::text::Text;
use sha2::{Digest, Sha256};

use super::fixture::{self, FALLBACK, State};
use super::recorded::{array, artifact, object, string};
use super::standins::raw;
use crate::process_support::{Pinned, marker};
use crate::restart::{executable, role_needs_its_token, shell_token, shell_word, started_by_shell};

const ROLE_TEST: &str = "test_run::attempts::role";
const STARTS: &str = "TEST_RUN_ATTEMPTS_STARTS";
pub(super) const STATE: &str = "TEST_RUN_ATTEMPTS_STATE";
pub(super) const GRANDCHILD: &str = "TEST_RUN_ATTEMPTS_GRANDCHILD";
const NAME: &str = "TEST_RUN_ATTEMPTS_NAME";
/// The longest sleep of a role that hangs.
const HANG: Duration = Duration::from_secs(60);
/// The bound of each wait of a case for a marker or for a process's end.
const LIMIT: Duration = Duration::from_secs(120);
/// The first grace of the group's stop, which a leader that outlives SIGTERM waits out before SIGKILL.
const GRACE: Duration = Duration::from_secs(10);
/// The role's exit where its arguments differ from the recorded call in `id.expected`'s word alone.
const ID_EXPECTED: i32 = 3;
/// The role's exit on every other list of arguments while `id.expected` stands.
const ID_OTHER: i32 = 4;
/// The longest sleep of a hanging role's grandchild. It passes the steps ahead of a case's poll of
/// the grandchild's end (the two waits for the published ids, the role's [`HANG`] and the stop's two
/// graces) and that poll's [`LIMIT`], so a grandchild that the stop never reached outlives the poll.
const LIFE: Duration = Duration::from_secs(600);
const _: () = assert!(
    LIFE.as_secs() > 2 * LIMIT.as_secs() + HANG.as_secs() + 2 * GRACE.as_secs() + LIMIT.as_secs()
);

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("attempts_recorded.json")).expect("the document is JSON") {
        Value::Object(document) => document,
        other => panic!("the document is an object, not {other:?}"),
    }
});

fn recorded() -> &'static Object {
    object(DOCUMENT.get("recorded"))
}

fn rows() -> impl Iterator<Item = &'static Object> {
    array(DOCUMENT.get("rows"))
        .iter()
        .map(|row| object(Some(row)))
}

fn row_named(name: &str) -> &'static Object {
    rows()
        .find(|row| string(row.get("name")) == name)
        .unwrap_or_else(|| panic!("the row {name} is recorded"))
}

/// `wrapper` returns the `sh` script for `<state>/kestrike`. The role claims the token the shell
/// writes. The shell exports the last component of `$0` as the role's `NAME`.
pub(super) fn wrapper(state: &Path) -> String {
    let exe = std::env::current_exe().expect("the test executable is known");
    format!(
        "#!/bin/sh\nulimit -c 0\n{STARTS}={}\n{STATE}={}\n{NAME}=\"${{0##*/}}\"\nexport {STARTS} \
         {STATE} {NAME}\n{}exec {} --exact {ROLE_TEST} --test-threads 1 -- \"$@\" 3>&1 4>&2 \
         1>/dev/null 2>/dev/null\n",
        shell_word(&state.join("attempt-starts")),
        shell_word(state),
        shell_token(STARTS),
        shell_word(&exe)
    )
}

#[test]
fn role() {
    if started_by_shell(STARTS).is_none() {
        return;
    }
    let state = PathBuf::from(std::env::var_os(STATE).expect("the wrapper names its state"));
    let text = fs::read_to_string(state.join("answers.json")).expect("the answers are read");
    let answers = json::parse(&text).expect("the answers are JSON");
    let args: Vec<String> = std::env::args()
        .skip_while(|arg| arg != "--")
        .skip(1)
        .collect();
    let here = std::env::current_dir().expect("the working directory is named");
    let here = here.to_str().expect("the working directory is UTF-8");
    let (call, log, line) = if args.iter().any(|arg| arg == "--list") {
        let ignored = args.iter().any(|arg| arg == "--ignored");
        let call = if ignored { "list-ignored" } else { "list" };
        (call.to_owned(), "lists.txt", format!("cwd={here}"))
    } else {
        let before = match fs::read_to_string(state.join("runs.txt")) {
            Ok(log) => log,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("runs.txt: {error}"),
        };
        let name = std::env::var(NAME).expect("the wrapper names the executable");
        (
            format!("attempt-{}", before.lines().count() + 1),
            "runs.txt",
            format!("{name} {} cwd={here}", args.join(" ")),
        )
    };
    let failed = state.join("standin.failed");
    let shown = format!("{call} {args:?}");
    std::panic::set_hook(Box::new(move |info| {
        let _ = fs::write(&failed, format!("{shown}: {info}\n"));
    }));
    let answer = object(object(Some(&answers)).get(&call));
    if let Some(Value::Float(pause)) = answer.get("pause") {
        thread::sleep(Duration::from_secs_f64(*pause));
    }
    let mut logged = OpenOptions::new()
        .create(true)
        .append(true)
        .open(state.join(log))
        .expect("the log opens");
    writeln!(logged, "{line}").expect("the call is logged");
    let wanted: Vec<String> = array(answer.get("args"))
        .iter()
        .map(|word| marked(&string(Some(word)), &state))
        .collect();
    let (program, wanted) = wanted.split_first().expect("a call names its program");
    if let Ok(expected) = fs::read_to_string(state.join("id.expected")) {
        let differing: Vec<usize> = (0..args.len())
            .filter(|&at| wanted.get(at) != args.get(at))
            .collect();
        let alone = args.len() == wanted.len()
            && matches!(differing.as_slice(), [at] if args[*at] == expected);
        std::process::exit(if alone { ID_EXPECTED } else { ID_OTHER });
    }
    assert_eq!(args, wanted, "the executable gets the call's arguments");
    let name = std::env::var(NAME).expect("the wrapper names the executable");
    assert!(
        program.ends_with(&format!("/{name}")),
        "the call starts {program}"
    );
    for (stream, descriptor) in [("stdout", "/dev/fd/3"), ("stderr", "/dev/fd/4")] {
        let bytes = raw(answer.get(stream).expect("a stream is answered"), &state);
        let mut out = OpenOptions::new()
            .append(true)
            .open(descriptor)
            .unwrap_or_else(|error| panic!("{descriptor}: {error}"));
        out.write_all(&bytes)
            .unwrap_or_else(|error| panic!("{descriptor}: {error}"));
    }
    let end = object(answer.get("end"));
    if let Some(Value::Integer(code)) = end.get("exit") {
        let code: u8 = code.to_string().parse().expect("an exit is a byte");
        std::process::exit(i32::from(code));
    }
    if let Some(Value::Integer(signal)) = end.get("signal") {
        let signal = signal.to_string().parse().expect("a signal fits i32");
        signal_hook::low_level::emulate_default_handler(signal).expect("the signal is known");
    }
    hung(&state, &string(end.get("hang")));
}

#[test]
fn the_role_acts_only_where_it_claims_its_token() {
    role_needs_its_token(
        ROLE_TEST,
        &[STARTS, STATE, NAME],
        STARTS,
        "the answers are read",
    );
}

fn marked(text: &str, state: &Path) -> String {
    text.replace(
        "<state>",
        state.to_str().expect("the scratch path is UTF-8"),
    )
}

fn hung(state: &Path, kind: &str) {
    let stubborn = kind == "stubborn";
    let termed = Arc::new(AtomicBool::new(false));
    if stubborn {
        signal_hook::flag::register(libc::SIGTERM, Arc::clone(&termed))
            .expect("the role takes SIGTERM");
    }
    if !stubborn {
        // The handler takes SIGTERM's default action, whatever disposition the role's parent left it.
        signal_hook::flag::register_conditional_default(
            libc::SIGTERM,
            Arc::new(AtomicBool::new(true)),
        )
        .expect("the role takes SIGTERM's default");
    }
    let then = if stubborn { "" } else { "; exit 0" };
    let trap = format!("trap '/usr/bin/touch \"${GRANDCHILD}/grandchild.term\"{then}' TERM; ");
    let mut started = Command::new("/usr/bin/env")
        .args([
            "--default-signal=TERM",
            "/bin/sh",
            "-c",
            &format!(
                "{trap}echo $$ > \"${GRANDCHILD}/grandchild.staged\" && /usr/bin/mv \"${GRANDCHILD}/grandchild.staged\" \
                 \"${GRANDCHILD}/grandchild.pid\" && i=0 && while [ $i -lt {} ]; do /usr/bin/sleep 1; \
                 i=$((i + 1)); done",
                LIFE.as_secs()
            ),
        ])
        .env(GRANDCHILD, state)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the grandchild starts");
    publish(&state.join("leader.pid"), &std::process::id().to_string());
    let begun = Instant::now();
    let mut written = false;
    while begun.elapsed() < HANG {
        if kind == "stray" && state.join("go").exists() {
            std::process::exit(0);
        }
        if !written && termed.load(Ordering::SeqCst) {
            publish(&state.join("leader.term"), "term");
            written = true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let _ = started.kill();
    let _ = started.wait();
}

fn publish(path: &Path, text: &str) {
    let staged = path.with_extension("staged");
    fs::write(&staged, text).expect("the marker is staged");
    fs::rename(&staged, path).expect("the marker is published");
}

/// The case's watch of a step that hangs: none, a signal recorded once the role hangs, the watchdog's
/// expiry, or the release of a role that leaves its grandchild running.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Watch {
    None,
    Interrupt,
    Expiry,
    Stray,
}

/// `Recording` records SIGTERM in its interrupt when it drops, so a watcher that panics still ends the
/// wait of the step it watches.
struct Recording<'a>(&'a Interrupt);

impl Drop for Recording<'_> {
    fn drop(&mut self) {
        self.0.record(libc::SIGTERM);
    }
}

/// `Release` attempts to create the empty `go` marker on drop, including during panic unwinding. The
/// marker lets a `stray` role exit.
struct Release<'a>(&'a Path);

impl Drop for Release<'_> {
    fn drop(&mut self) {
        let _ = fs::write(self.0.join("go"), "");
    }
}

struct Held {
    leader: Pinned,
    grandchild: Pinned,
    released: Instant,
}

fn published(path: &Path) -> libc::pid_t {
    let begun = Instant::now();
    loop {
        if let Ok(bytes) = marker(path) {
            return String::from_utf8(bytes)
                .expect("an id is UTF-8")
                .trim()
                .parse()
                .expect("an id is a number");
        }
        assert!(begun.elapsed() < LIMIT, "{} is published", path.display());
        thread::sleep(Duration::from_millis(10));
    }
}

/// `watched` pins the role and its grandchild by the tokens of their environments and finds both
/// running. Its guards then record SIGTERM for [`Watch::Interrupt`] and attempt to create `go` for
/// [`Watch::Stray`]. `watched` samples `Held::released` before either guard acts.
fn watched(state: &Path, interrupt: &Interrupt, watch: Watch) -> Held {
    let _recording = (watch == Watch::Interrupt).then(|| Recording(interrupt));
    let _release = (watch == Watch::Stray).then(|| Release(state));
    let token = state.as_os_str();
    let grandchild = Pinned::carrying(published(&state.join("grandchild.pid")), GRANDCHILD, token)
        .expect("the grandchild is pinned");
    let leader = Pinned::carrying(published(&state.join("leader.pid")), STATE, token)
        .expect("the role is pinned");
    assert!(
        !grandchild.ended() && !leader.ended(),
        "both run while the step waits"
    );
    Held {
        leader,
        grandchild,
        released: Instant::now(),
    }
}

/// `ends` polls `pinned` until it ends or [`LIMIT`] elapses because the call that sends SIGKILL can
/// return before its target exits.
fn ends(pinned: &Pinned) -> bool {
    let begun = Instant::now();
    while !pinned.ended() {
        if begun.elapsed() >= LIMIT {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
    true
}

fn host() -> kestrike_tools::test_run::Host {
    fixture::host(
        &string(recorded().get("uname")),
        &string(recorded().get("cpu")),
    )
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock reads past the epoch")
        .as_secs_f64()
}

fn library(row: &Object) -> Option<&Object> {
    row.get("library").map(|library| object(Some(library)))
}

fn member<'a>(row: &'a Object, key: &str) -> Option<&'a Value> {
    library(row)
        .and_then(|library| library.get(key))
        .or_else(|| row.get(key))
}

/// `step_at` is the recorded step `index`, with each member of the library's `step` in place of the
/// recorded one where `index` is the row's last step.
fn step_at(row: &Object, index: usize) -> Object {
    let done = array(row.get("done"));
    let mut step = object(done.get(index)).clone();
    let replaced = library(row).and_then(|library| library.get("step"));
    if let Some(replacement) = replaced.filter(|_| index + 1 == done.len()) {
        for (key, value) in object(Some(replacement)).iter() {
            step.insert(key.clone(), value.clone());
        }
    }
    step
}

fn refusal(state: &State, outcome: &Object) -> Stop {
    if let Some(fault) = outcome.get("fault") {
        return Stop::Fault(Text::from(state.marked(&string(Some(fault)))));
    }
    match (outcome.get("code"), outcome.get("reason")) {
        (Some(Value::Integer(code)), Some(reason)) => Stop::Refused {
            code: code.to_string().parse().expect("a code fits i32"),
            reason: Text::from(state.marked(&string(Some(reason)))),
        },
        _ => panic!("the outcome {outcome:?} needs the library's outcome"),
    }
}

fn selected(state: &State, outcome: Option<&Value>) -> Result<bool, Stop> {
    let outcome = object(outcome);
    match outcome.get("returned") {
        Some(Value::Bool(flag)) => Ok(*flag),
        _ => Err(refusal(state, outcome)),
    }
}

fn attempted(state: &State, outcome: Option<&Value>) -> Result<(), Stop> {
    match outcome {
        Some(Value::String(ok)) if *ok == "ok" => Ok(()),
        other => Err(refusal(state, object(other))),
    }
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("the run directory lists")
        .map(|entry| {
            entry
                .expect("the run directory lists")
                .file_name()
                .into_string()
                .expect("a name is UTF-8")
        })
        .collect();
    names.sort();
    names
}

fn lines(path: &Path) -> Vec<String> {
    let log = match fs::read_to_string(path) {
        Ok(log) => log,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => panic!("{}: {error}", path.display()),
    };
    log.lines().map(str::to_owned).collect()
}

struct Replayed {
    state: State,
    held: Option<Held>,
    deliveries: usize,
    attempted: Option<Instant>,
    seconds: Option<f64>,
    finished: Instant,
}

/// `replayed` runs `open`, `resolve` and `build` over the stand-in Cargo, then each recorded step of
/// `row`. It checks each step's outcome, the bytes of `artifact.json` after `select`, and each
/// attempt's entry, whose clock members it checks against the case's own readings of the clock. It
/// compares run-directory names with `files`, file contents with `bytes`, and role log lines with
/// `logs`.
fn replayed(row: &Object, watch: Watch) -> Replayed {
    let name = string(row.get("name"));
    let (state, digest) = arranged(row);
    let environ = state.environ(None);
    let interrupt = Interrupt::new();
    let mut run = Run::new(request(&state, row), &interrupt, &environ);
    run.open(&Text::from(FALLBACK), host())
        .expect("the run opens");
    run.resolve().expect("the run resolves");
    let executable = build(&mut run).expect("the build names the executable");
    let chmod = row.get("chmod").map(|step| string(Some(step)));
    let block = row.get("block").map(|file| string(Some(file)));
    let dir = run.dir().expect("the run has a directory").to_path_buf();
    let unstartable = |step: &str| {
        if chmod.as_deref() == Some(step) {
            let mode = fs::Permissions::from_mode(0o644);
            fs::set_permissions(&executable, mode).expect("the executable's mode changes");
        }
        if let Some(file) = &block
            && file.starts_with(step)
        {
            fs::create_dir(dir.join(file)).expect("the output's name is taken");
        }
    };
    unstartable("list");
    unstartable("select");
    let watchdog = watchdog_of(row);
    let marked = |text: &str| state.marked(text).replace("<sha256>", &digest);
    let steps = array(row.get("done")).len();
    let mut attempted = None;
    let mut seconds = None;
    let held = thread::scope(|scope| {
        let watcher =
            (watch != Watch::None).then(|| scope.spawn(|| watched(&state.path, &interrupt, watch)));
        let mut ignored = false;
        let mut after = None;
        for index in 0..steps {
            let step = step_at(row, index);
            if string(step.get("step")) == "select" {
                let mut record = run.record().clone();
                let outcome = select(&mut run, &executable);
                if let Ok(flag) = outcome {
                    record.insert("ignored", Value::Bool(flag));
                }
                assert_eq!(
                    Value::Object(run.record().clone()),
                    Value::Object(record),
                    "{name}: the record behind select"
                );
                assert_eq!(
                    outcome,
                    selected(&state, step.get("outcome")),
                    "{name}: select"
                );
                ignored = outcome.unwrap_or(false);
                after = Some(marked(&string(step.get("after"))));
                assert_eq!(artifact(&run), after, "{name}: artifact.json behind select");
                continue;
            }
            let number = match step.get("number") {
                Some(Value::Integer(number)) => number.to_string().parse().expect("a number"),
                other => panic!("an attempt is numbered, not {other:?}"),
            };
            if number == 1 {
                unstartable("attempt");
            }
            attempted = Some(Instant::now());
            let earlier = array(run.record().get("attempts")).to_vec();
            let before = now();
            let outcome = attempt(&mut run, &executable, number, ignored, watchdog);
            let ended = now();
            let wanted = self::attempted(&state, step.get("outcome"));
            assert_eq!(outcome, wanted, "{name}: attempt {number}");
            let entries = array(run.record().get("attempts"));
            assert_eq!(
                entries.len(),
                earlier.len() + 1,
                "{name}: attempt {number} joins one entry"
            );
            assert_eq!(
                entries[..earlier.len()],
                earlier[..],
                "{name}: attempt {number} keeps the earlier entries"
            );
            let entry = object(entries.last());
            seconds = held_to(&name, number, entry, &step, (before, ended), &marked);
        }
        assert_eq!(artifact(&run), after, "{name}: the attempts save nothing");
        watcher.map(|watcher| {
            watcher
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
    });
    let finished = Instant::now();
    let files: Vec<String> = array(member(row, "files"))
        .iter()
        .map(|file| string(Some(file)))
        .collect();
    assert_eq!(names_in(&dir), files, "{name}: the run directory");
    for (file, bytes) in object(member(row, "bytes")).iter() {
        let file = file.to_string();
        let written = fs::read(dir.join(&file)).expect("a child's file is read");
        assert_eq!(written, raw(bytes, &state.path), "{name}: {file}");
    }
    let canonical = fs::canonicalize(&state.path).expect("the state resolves");
    let canonical = canonical.to_str().expect("the scratch path is UTF-8");
    for (log, wanted) in object(member(row, "logs")).iter() {
        let wanted: Vec<String> = array(Some(wanted))
            .iter()
            .map(|line| string(Some(line)).replace("<state>", canonical))
            .collect();
        let logged = lines(&state.path.join(format!("{log}.txt")));
        assert_eq!(logged, wanted, "{name}: {log}.txt");
    }
    assert!(
        !state.path.join("standin.failed").exists(),
        "{name}: {}",
        fs::read_to_string(state.path.join("standin.failed")).unwrap_or_default()
    );
    let deliveries = interrupt.deliveries();
    drop(run);
    Replayed {
        state,
        held,
        deliveries,
        attempted,
        seconds,
        finished,
    }
}

fn arranged(row: &Object) -> (State, String) {
    let state = State::new(&Object::new(), &[("kestrike", Vec::new())]);
    fs::create_dir(state.path.join("attempt-starts")).expect("the starts directory is made");
    executable(&state.path.join("kestrike"), &wrapper(&state.path));
    let digest: String = Sha256::digest(fs::read(state.path.join("kestrike")).expect("read"))
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let cargo = json::text(&Value::Object(object(recorded().get("cargo")).clone()));
    fs::write(state.path.join("replay.json"), cargo).expect("the replay is written");
    let answers = json::text(member(row, "answers").expect("the row answers its calls"));
    fs::write(state.path.join("answers.json"), answers).expect("the answers are written");
    (state, digest)
}

fn request(state: &State, row: &Object) -> kestrike_tools::test_run::Request {
    let mut request = state.request(None);
    request.test = Text::from(string(row.get("test")));
    request
}

/// `held_to` compares `entry` less `started` and `seconds` with the step's entry, and each clock
/// member with the step's `clocks`: present where the script's entry held it, `started` between the
/// case's two readings around the attempt, and, when both clocks are present, `seconds` at least zero,
/// rounded to three places, and `started` plus `seconds` at most the later reading plus 0.0005. It
/// returns `seconds`.
fn held_to(
    name: &str,
    number: usize,
    entry: &Object,
    step: &Object,
    (before, ended): (f64, f64),
    marked: &dyn Fn(&str) -> String,
) -> Option<f64> {
    let mut entry = entry.clone();
    let clocks: Vec<String> = array(step.get("clocks"))
        .iter()
        .map(|clock| string(Some(clock)))
        .collect();
    let mut read = [None, None];
    for (at, clock) in ["started", "seconds"].into_iter().enumerate() {
        let value = entry.remove(clock);
        assert_eq!(
            value.is_some(),
            clocks.iter().any(|held| held == clock),
            "{name}: attempt {number} holds {clock} where the script's entry does"
        );
        read[at] = value.map(|value| match value {
            Value::Float(value) => value,
            other => panic!("{name}: {clock} is a float, not {other:?}"),
        });
    }
    let [started, seconds] = read;
    if let Some(started) = started {
        assert!(
            before <= started && started <= ended,
            "{name}: attempt {number}'s start {started} stands between {before} and {ended}"
        );
        if let Some(seconds) = seconds {
            assert_eq!(
                (seconds * 1000.0).round() / 1000.0,
                seconds,
                "{name}: attempt {number}'s seconds are rounded to three places"
            );
            assert!(
                seconds >= 0.0 && started + seconds <= ended + 0.0005,
                "{name}: attempt {number}'s {seconds} seconds end by {ended}"
            );
        }
    }
    let wanted = marked(&json::text(
        step.get("entry").expect("an attempt records its entry"),
    ));
    assert_eq!(
        json::text(&Value::Object(entry)),
        wanted,
        "{name}: attempt {number}'s entry"
    );
    seconds
}

fn watchdog_of(row: &Object) -> f64 {
    match row.get("watchdog") {
        Some(Value::Float(watchdog)) => *watchdog,
        other => panic!("a watchdog is a float, not {other:?}"),
    }
}

fn termed(state: &State) -> bool {
    state.path.join("grandchild.term").exists()
}

const HANG_ROW: &str = "build_failure_crash_and_watchdog_have_distinct_codes, hang";
const STUBBORN_ROW: &str = "build_failure_crash_and_watchdog_have_distinct_codes, stubborn";
const STRAY_ROW: &str = "a_passing_attempt_leaves_no_group_members_behind";
const INTERRUPTED_ROW: &str = "an_interruption_stops_the_attempt_and_keeps_its_artifact";
const LISTING_ROW: &str = "an_interruption_during_the_listing_stops_the_listing_group";
const ROOT_ROW: &str = "the_listing_and_attempts_run_from_the_package_root";
const OWN_CASES: [&str; 6] = [
    HANG_ROW,
    STUBBORN_ROW,
    STRAY_ROW,
    INTERRUPTED_ROW,
    LISTING_ROW,
    ROOT_ROW,
];
const REPLACED: [&str; 13] = [
    "a listing that cannot start",
    "a passing summary with a digit Unicode assigned after 13.0",
    "a summary count of more digits than the interpreter converts",
    "an attempt that cannot start",
    "a watchdog above the interpreter's longest wait",
    "an attempt that cannot start under a watchdog past the longest wait",
    "an attempt whose output file is a directory under a watchdog past the longest wait",
    "summary counts that each fit the integer conversion and sum past it",
    "a watchdog of 9223372036.854774 s at the edge of Python 3.9.25's longest wait",
    "a watchdog of 9223372036.854776 s at the edge of Python 3.9.25's longest wait",
    "a watchdog of 9223372036.854778 s at the edge of Python 3.9.25's longest wait",
    "an attempt whose output file is a directory",
    "a listing whose output file is a directory",
];
const GENUINE_ROW: &str = "an_attempt_passes_only_on_the_requested_id_s_own_ok_outcome, genuine";

fn attempts_in(row: &Object) -> bool {
    array(row.get("done"))
        .iter()
        .any(|step| string(object(Some(step)).get("step")) == "attempt")
}

fn shared(attempts: bool) -> impl Iterator<Item = &'static Object> {
    rows().filter(move |row| {
        !OWN_CASES.contains(&string(row.get("name")).as_str()) && attempts_in(row) == attempts
    })
}

#[test]
fn each_row_stands_in_one_case() {
    let held = shared(false).count() + shared(true).count() + OWN_CASES.len();
    assert_eq!(held, rows().count());
    let replaced: Vec<String> = rows()
        .filter(|row| row.get("library").is_some())
        .map(|row| string(row.get("name")))
        .collect();
    assert_eq!(replaced, REPLACED);
    for name in OWN_CASES {
        row_named(name);
    }
}

#[test]
fn every_selection_row_gives_the_scripts_outcome_record_and_files() {
    for row in shared(false) {
        replayed(row, Watch::None);
    }
}

#[test]
fn every_judgment_row_gives_the_scripts_outcomes_entries_and_files() {
    for row in shared(true) {
        replayed(row, Watch::None);
    }
}

/// The role takes SIGTERM's default action, so the stop ends the group within the first grace behind
/// the watchdog's expiry.
#[test]
fn an_attempt_past_its_watchdog_stops_its_group_by_sigterm() {
    let row = row_named(HANG_ROW);
    let watchdog = watchdog_of(row);
    let replayed = replayed(row, Watch::Expiry);
    let held = replayed.held.expect("the watch pinned the group");
    assert!(held.leader.ended(), "the role has ended");
    assert!(ends(&held.grandchild), "the grandchild is gone or a zombie");
    let seconds = replayed.seconds.expect("the entry holds its seconds");
    assert!(
        seconds >= watchdog,
        "the entry's {seconds} seconds cover the watchdog"
    );
    let waited = replayed.finished - replayed.attempted.expect("the row attempts");
    let limit = Duration::from_secs_f64(watchdog);
    assert!(
        waited >= limit && waited < limit + GRACE,
        "the stop follows the {watchdog} s watchdog within the grace: {waited:?}"
    );
}

/// The role and its grandchild run on through SIGTERM, so only the stop's SIGKILL behind its first
/// grace ends them; both saw the SIGTERM ahead of it.
#[test]
fn a_stubborn_attempt_past_its_watchdog_is_stopped_by_sigkill() {
    let row = row_named(STUBBORN_ROW);
    let watchdog = watchdog_of(row);
    let replayed = replayed(row, Watch::Expiry);
    let held = replayed.held.expect("the watch pinned the group");
    assert!(held.leader.ended(), "the role has ended");
    assert!(ends(&held.grandchild), "the grandchild is gone or a zombie");
    assert!(
        replayed.state.path.join("leader.term").exists(),
        "SIGTERM reached the role while it ran"
    );
    assert!(termed(&replayed.state), "SIGTERM reached the grandchild");
    let seconds = replayed.seconds.expect("the entry holds its seconds");
    assert!(
        seconds >= watchdog + GRACE.as_secs_f64(),
        "the entry's {seconds} seconds cover the grace"
    );
    let waited = replayed.finished - replayed.attempted.expect("the row attempts");
    assert!(
        waited >= Duration::from_secs_f64(watchdog) + GRACE && waited < HANG,
        "SIGKILL follows the watchdog and the grace, ahead of the role's own end: {waited:?}"
    );
}

/// The first attempt's role exits 0 once the watch has pinned its grandchild, which sleeps on; the
/// stop behind the leader's exit ends the grandchild within the case's poll of [`LIMIT`].
#[test]
fn a_passing_attempt_leaves_no_group_members_behind() {
    let replayed = replayed(row_named(STRAY_ROW), Watch::Stray);
    let held = replayed.held.expect("the watch pinned the group");
    assert!(held.leader.ended(), "the role has ended");
    assert!(ends(&held.grandchild), "the grandchild is gone or a zombie");
}

fn interrupted(row: &str) {
    let replayed = replayed(row_named(row), Watch::Interrupt);
    let held = replayed.held.expect("the watch pinned the group");
    assert_eq!(replayed.deliveries, 1, "the watch records one signal");
    assert!(held.leader.ended(), "the role has ended");
    assert!(ends(&held.grandchild), "the grandchild is gone or a zombie");
    let waited = replayed.finished - held.released;
    assert!(
        waited < GRACE,
        "SIGTERM ends the group within the grace: {waited:?}"
    );
}

#[test]
fn an_interruption_stops_the_attempt_and_keeps_its_artifact() {
    interrupted(INTERRUPTED_ROW);
}

#[test]
fn an_interruption_during_the_listing_stops_the_listing_group() {
    interrupted(LISTING_ROW);
}

#[test]
fn the_listing_and_attempts_run_from_the_package_root() {
    replayed(row_named(ROOT_ROW), Watch::None);
}

/// The rows hold the runner's behavior only while its text is the one the recorder loaded, so a change
/// of `scripts/reproduce-test.py` fails this case until the rows are recorded again. The head also names
/// the blob of `scripts/select-tests.py` that the recorder loaded, as 40 lowercase hexadecimal digits.
#[test]
fn the_recorded_script_is_the_script_in_the_tree() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(
        top.join("Cargo.toml").is_file(),
        "the workspace's top is found"
    );
    let loaded = object(recorded().get("loaded"));
    let path = "scripts/reproduce-test.py";
    let script = fs::read(top.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
    assert_eq!(
        string(loaded.get(path)),
        kestrike_tools::red_green::tree::blob_id::<sha1::Sha1>(&script),
        "{path}"
    );
    let selector = string(loaded.get("scripts/select-tests.py"));
    assert!(
        selector.len() == 40
            && selector
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
        "{selector}"
    );
}

/// `CUT_SELECTOR` is the Git blob id of `scripts/select-tests.py` that its Python loaders last passed
/// against. The receipt verifier judges a lane's run with the file's `verdict` beside the tool's report.
/// `the_cut_selector_library_is_its_pinned_blob` fails when the file's blob id differs from
/// `CUT_SELECTOR` and passes when the file is missing.
const CUT_SELECTOR: &str = "67ea9ca3e01de49003c92423e7269673b2b28c5b";

#[test]
fn the_cut_selector_library_is_its_pinned_blob() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/select-tests.py");
    let script = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => panic!("{}: {error}", path.display()),
    };
    assert_eq!(
        kestrike_tools::red_green::tree::blob_id::<sha1::Sha1>(&script),
        CUT_SELECTOR
    );
    let text = String::from_utf8(script).expect("UTF-8");
    assert!(
        text.ends_with(
            "if __name__ == \"__main__\":\n    sys.exit(print(\"select-tests.py: start bash scripts/tool.sh select-tests\", file=sys.stderr) or 2)\n"
        ),
        "a direct start of the file refuses with exit 2 and names the tool"
    );
}

/// The 30.0-second control shows that the same run can record attempt 1 and create
/// `attempt-1.stdout` after the watchdog fault.
#[test]
fn a_watchdog_that_is_no_positive_number_adds_no_entry_and_starts_nothing() {
    let row = row_named(GENUINE_ROW);
    let (state, _) = arranged(row);
    let environ = state.environ(None);
    let interrupt = Interrupt::new();
    let mut run = Run::new(request(&state, row), &interrupt, &environ);
    run.open(&Text::from(FALLBACK), host())
        .expect("the run opens");
    run.resolve().expect("the run resolves");
    let executable = build(&mut run).expect("the build names the executable");
    assert_eq!(select(&mut run, &executable), Ok(false));
    let dir = run.dir().expect("the run has a directory").to_path_buf();
    let wanted = "attempt-1: the watchdog 0.0 is no positive finite number of seconds";
    assert_eq!(
        attempt(&mut run, &executable, 1, false, 0.0),
        Err(Stop::Fault(Text::from(wanted)))
    );
    assert_eq!(array(run.record().get("attempts")).len(), 0);
    assert!(!dir.join("attempt-1.stdout").exists());
    assert_eq!(attempt(&mut run, &executable, 1, false, 30.0), Ok(()));
    assert_eq!(array(run.record().get("attempts")).len(), 1);
    assert!(dir.join("attempt-1.stdout").exists());
}

fn opened(row: &Object, test: Option<Text>) -> (State, Run<'static>) {
    let (state, _) = arranged(row);
    let environ = Box::leak(Box::new(state.environ(None)));
    let interrupt = Box::leak(Box::new(Interrupt::new()));
    let mut request = request(&state, row);
    if let Some(test) = test {
        request.test = test;
    }
    let mut run = Run::new(request, interrupt, environ);
    run.open(&Text::from(FALLBACK), host())
        .expect("the run opens");
    (state, run)
}

fn fault(sentence: &str) -> Result<bool, Stop> {
    Err(Stop::Fault(Text::from(sentence)))
}

/// The opened run skips `resolve`, so both steps find no package root. The control resolves the same
/// run and lists with the same wrapper, which logs both listings.
#[test]
fn a_step_ahead_of_resolve_is_a_fault_and_starts_nothing() {
    let (state, mut run) = opened(row_named(GENUINE_ROW), None);
    let dir = run.dir().expect("the run has a directory").to_path_buf();
    let executable = state.path.join("kestrike");
    assert_eq!(
        select(&mut run, &executable),
        fault("select: the run has no package root")
    );
    assert_eq!(
        attempt(&mut run, &executable, 1, false, 30.0).map(|()| false),
        fault("attempt-1: the run has no package root")
    );
    assert_eq!(array(run.record().get("attempts")).len(), 0);
    assert_eq!(run.record().get("ignored"), None);
    assert!(!dir.join("list.stdout").exists());
    assert!(!dir.join("attempt-1.stdout").exists());
    assert!(lines(&state.path.join("lists.txt")).is_empty());
    run.resolve().expect("the run resolves");
    assert_eq!(select(&mut run, &executable), Ok(false));
    assert_eq!(lines(&state.path.join("lists.txt")).len(), 2);
}

/// U+D800 has no byte-escape encoding. A test ID that holds it, or an `attempts` member set to `null`,
/// gives `Stop::Fault` while the record holds no entry and the run directory no output file.
#[test]
fn an_unencodable_id_or_an_attempts_member_that_is_no_list_is_a_fault() {
    let lone = Text::from_code_points([0xd800]).expect("U+D800 is a code point");
    let (state, mut run) = opened(row_named(GENUINE_ROW), Some(lone));
    run.resolve().expect("the run resolves");
    let dir = run.dir().expect("the run has a directory").to_path_buf();
    let executable = state.path.join("kestrike");
    assert_eq!(
        select(&mut run, &executable),
        fault("select: the test ID holds a surrogate")
    );
    assert_eq!(
        attempt(&mut run, &executable, 1, false, 30.0).map(|()| false),
        fault("attempt-1: the test ID holds a surrogate")
    );
    assert_eq!(array(run.record().get("attempts")).len(), 0);
    let (state, mut run) = opened(row_named(GENUINE_ROW), None);
    run.resolve().expect("the run resolves");
    let dir_of_list = run.dir().expect("the run has a directory").to_path_buf();
    run.record_mut().insert("attempts", Value::Null);
    assert_eq!(
        attempt(&mut run, &state.path.join("kestrike"), 1, false, 30.0).map(|()| false),
        fault("attempt-1: the record's attempts are no list")
    );
    for directory in [dir, dir_of_list] {
        assert!(!directory.join("list.stdout").exists());
        assert!(!directory.join("attempt-1.stdout").exists());
    }
    assert!(lines(&state.path.join("runs.txt")).is_empty());
}

/// U+DCC3 U+DCA9 escape the bytes C3 A9, so the child gets `é` where the request holds the two
/// surrogates. The role reads `id.expected` and exits [`ID_EXPECTED`] where its arguments differ from
/// the recorded call in one word alone and that word is `é`, and [`ID_OTHER`] on every other list.
#[test]
fn the_record_and_the_refusal_name_the_requested_id() {
    let escaped = Text::from_code_points([0xdcc3, 0xdca9]).expect("both are code points");
    let (state, mut run) = opened(row_named(GENUINE_ROW), Some(escaped.clone()));
    fs::write(state.path.join("id.expected"), "é").expect("the expected word is written");
    run.resolve().expect("the run resolves");
    let executable = state.path.join("kestrike");
    let words = [
        Text::from_os(executable.as_os_str()),
        Text::from("--list"),
        Text::from("--exact"),
        escaped.clone(),
        Text::from(format!("exited {ID_EXPECTED}")),
    ];
    let wanted = Stop::Refused {
        code: kestrike_tools::test_run::REJECTED,
        reason: Text::join(" ", &words),
    };
    assert_eq!(select(&mut run, &executable), Err(wanted));
    assert!(attempt(&mut run, &executable, 1, false, 30.0).is_err());
    let entry = object(array(run.record().get("attempts")).first());
    let command = array(entry.get("command"));
    assert_eq!(command.get(2), Some(&Value::String(escaped)));
}

#[test]
fn an_attempt_waits_out_a_watchdog_of_a_fractional_second_count() {
    let (_state, mut run) = opened(row_named(HANG_ROW), None);
    run.resolve().expect("the run resolves");
    let executable = build(&mut run).expect("the build names the executable");
    let begun = Instant::now();
    let outcome = attempt(&mut run, &executable, 1, false, 2.5);
    let waited = begun.elapsed();
    let wanted = Stop::Refused {
        code: kestrike_tools::test_run::WATCHDOG,
        reason: Text::from("attempt 1 exceeded the 2.5 s watchdog"),
    };
    assert_eq!(outcome, Err(wanted));
    assert!(
        waited >= Duration::from_millis(2500) && waited < Duration::from_millis(4500),
        "the wait ends behind 2.5 s and ahead of 4.5 s: {waited:?}"
    );
}
