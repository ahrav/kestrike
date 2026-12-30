//! A POSIX `sh` wrapper starts this test executable as `cargo` or as `rustc`. It passes the child's
//! arguments after `--`, hands the real standard output and standard error to the stand-in as
//! descriptors 3 and 4, and sends libtest's own lines to `/dev/null`.
//!
//! A stand-in writes the bytes and exits with the status that `replay.json` of its state directory gives
//! its call: `version`, `metadata` and `build` for `cargo`, `rustc` for `rustc`. The stand-in asserts the
//! arguments of each call. For `metadata` and `build`, the stand-in expects the replay answer's `argv`
//! when present and the library's default arguments otherwise. It appends the call, its codegen
//! units and its LTO setting to `units.log`. When `hang` names the call, the stand-in runs `hung`. A
//! stand-in that panics after its role's check writes its role, its arguments and the panic to
//! `standin.failed`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};

use crate::restart::{executable, role_needs_its_token, shell_token, shell_word, started_by_shell};

const ROLE: &str = "TEST_RUN_STANDIN";
const STARTS: &str = "TEST_RUN_STANDIN_STARTS";
pub const STATE: &str = "TEST_RUN_STANDIN_STATE";
pub const GRANDCHILD: &str = "TEST_RUN_GRANDCHILD";
pub const SENTINEL: &str = "TEST_RUN_SENTINEL";
const ROLE_TEST: &str = "test_run::standins::role";
const UNITS: &str = "CARGO_PROFILE_RELEASE_CODEGEN_UNITS";
const LTO: &str = "CARGO_PROFILE_RELEASE_LTO";
/// The longest sleep of a stand-in that hangs and of its grandchild.
const HANG: Duration = Duration::from_secs(600);

/// `install` writes the wrappers `<state>/cargo` and `<state>/bin/rustc`, makes `<state>/starts`, the
/// directory of their tokens, and writes this process's working directory to `<state>/cwd`, which each
/// stand-in requires as its own. It writes `<state>/bin/git`, which appends the line of [`noted`] for
/// `git` to `units.log` and then runs Git by its absolute path with its own arguments.
pub fn install(state: &Path) {
    fs::create_dir(state.join("starts")).expect("the starts directory is made");
    fs::create_dir_all(state.join("bin")).expect("the bin directory is made");
    let here = std::env::current_dir().expect("the working directory is named");
    fs::write(state.join("cwd"), here.as_os_str().as_encoded_bytes()).expect("cwd is written");
    executable(&state.join("cargo"), &wrapper("cargo", state));
    executable(&state.join("bin/rustc"), &wrapper("rustc", state));
    let git = ["/usr/bin/git", "/bin/git"]
        .into_iter()
        .find(|git| Path::new(git).is_file())
        .expect("Git stands in /usr/bin or /bin");
    let noted = format!(
        "#!/bin/sh\nprintf 'git %s %s\\n' \"${{{UNITS}+set:}}${{{UNITS}-unset}}\" \
         \"${{{LTO}+set:}}${{{LTO}-unset}}\" >> {}\nexec {git} \"$@\"\n",
        shell_word(&state.join("units.log"))
    );
    executable(&state.join("bin/git"), &noted);
}

fn wrapper(role: &str, state: &Path) -> String {
    let exe = std::env::current_exe().expect("the test executable is known");
    format!(
        "#!/bin/sh\n{ROLE}={role}\n{STARTS}={}\n{STATE}={}\nexport {ROLE} {STARTS} {STATE}\n{}exec {} \
         --exact {ROLE_TEST} --test-threads 1 -- \"$@\" 3>&1 4>&2 1>/dev/null 2>/dev/null\n",
        shell_word(&state.join("starts")),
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
    let role = std::env::var(ROLE).expect("the wrapper names its role");
    let args: Vec<String> = std::env::args()
        .skip_while(|arg| arg != "--")
        .skip(1)
        .collect();
    let state = PathBuf::from(std::env::var_os(STATE).expect("the wrapper names its state"));
    let call = match (role.as_str(), args.first().map(String::as_str)) {
        ("rustc", _) => "rustc",
        ("cargo", Some("-V")) => "version",
        ("cargo", Some("metadata")) => "metadata",
        ("cargo", _) => "build",
        other => panic!("no stand-in plays {other:?}"),
    };
    let failed = state.join("standin.failed");
    let shown = format!("{role} {args:?}");
    std::panic::set_hook(Box::new(move |info| {
        let _ = fs::write(&failed, format!("{shown}: {info}\n"));
    }));
    let answer = answered(&state, call);
    let passed: Vec<String> = match call {
        "rustc" => words(&["-vV"]),
        "version" => words(&["-V"]),
        "metadata" => {
            built(answer.as_ref()).unwrap_or_else(|| words(&["metadata", "--format-version", "1"]))
        }
        _ => built(answer.as_ref()).unwrap_or_else(|| {
            words(&[
                "test",
                "-p",
                "kestrike",
                "--lib",
                "--no-run",
                "--message-format=json",
            ])
        }),
    };
    assert_eq!(args, passed, "the stand-in gets the row's arguments");
    let here = std::env::current_dir().expect("the working directory is named");
    let wanted = fs::read(state.join("cwd")).expect("cwd is read");
    assert_eq!(
        here.as_os_str().as_encoded_bytes(),
        wanted,
        "the stand-in runs in the caller's directory"
    );
    assert_eq!(
        std::env::var_os(SENTINEL).as_deref(),
        Some(std::ffi::OsStr::new("given")),
        "the stand-in gets the run's environment"
    );
    let hang = fs::read_to_string(state.join("hang")).unwrap_or_default();
    noted(&state, call);
    if hang.trim() == call {
        hung(&state);
    }
    let Some(answer) = answer else {
        panic!("the replay holds no answer for {call}");
    };
    std::process::exit(replayed(&state, &answer));
}

#[test]
fn the_role_acts_only_where_it_claims_its_token() {
    role_needs_its_token(
        ROLE_TEST,
        &[ROLE, STARTS, STATE],
        STARTS,
        "no stand-in plays",
    );
}

fn answered(state: &Path, call: &str) -> Option<Object> {
    let text = fs::read_to_string(state.join("replay.json")).expect("the replay is read");
    let Ok(Value::Object(replay)) = json::parse(&text) else {
        panic!("the replay is an object");
    };
    match replay.get(call) {
        Some(Value::Object(answer)) => Some(answer.clone()),
        None => None,
        Some(other) => panic!("the answer for {call} is an object, not {other:?}"),
    }
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// `built` is the `argv` of the call's answer, the call's arguments behind the Cargo
/// program, or `None` where the replay holds no answer or the answer no `argv`.
fn built(answer: Option<&Object>) -> Option<Vec<String>> {
    let answer = answer?;
    let Value::Array(argv) = answer.get("argv")? else {
        panic!("the build's argv is a list");
    };
    let word = |value: &Value| match value {
        Value::String(word) => word.to_string(),
        other => panic!("a word is a text, not {other:?}"),
    };
    Some(argv.iter().map(word).collect())
}

/// `noted` appends a line to `units.log` of the state: the call, then for each of
/// `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` and `CARGO_PROFILE_RELEASE_LTO` `set:` and the value it was
/// given, or `unset` where it was given none.
fn noted(state: &Path, call: &str) {
    let [units, lto] = [UNITS, LTO].map(|name| match std::env::var_os(name) {
        Some(value) => format!("set:{}", value.to_string_lossy()),
        None => "unset".to_owned(),
    });
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(state.join("units.log"))
        .expect("units.log opens");
    log.write_all(format!("{call} {units} {lto}\n").as_bytes())
        .expect("units.log is written");
}

/// `replayed` writes the answer's recorded streams, with `<state>` read as the state's path, and returns
/// its recorded exit, 0 where the row records none.
fn replayed(state: &Path, answer: &Object) -> i32 {
    for (stream, descriptor) in [("stdout", "/dev/fd/3"), ("stderr", "/dev/fd/4")] {
        let bytes = answer
            .get(stream)
            .map_or_else(Vec::new, |value| raw(value, state));
        let mut out = OpenOptions::new()
            .append(true)
            .open(descriptor)
            .unwrap_or_else(|error| panic!("{descriptor}: {error}"));
        out.write_all(&bytes)
            .unwrap_or_else(|error| panic!("{descriptor}: {error}"));
    }
    match answer.get("exit") {
        None => 0,
        Some(Value::Integer(code)) => code
            .to_string()
            .parse::<u8>()
            .map(i32::from)
            .unwrap_or_else(|_| panic!("the exit {code} is no status from 0 to 255")),
        Some(other) => panic!("the exit {other:?} is no integer"),
    }
}

/// `raw` is the bytes a recorded `{"text": ...}` or `{"hex": ...}` holds, with `<state>` read as
/// `state`.
pub fn raw(value: &Value, state: &Path) -> Vec<u8> {
    let Value::Object(value) = value else {
        panic!("recorded bytes are an object");
    };
    let bytes = match (value.get("text"), value.get("hex")) {
        (Some(Value::String(text)), None) => text.to_string().into_bytes(),
        (None, Some(Value::String(hex))) => {
            let digits = hex.to_string();
            (0..digits.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hex digits"))
                .collect()
        }
        _ => panic!("recorded bytes hold one text or one hex text"),
    };
    let marker = b"<state>";
    let path = state.as_os_str().as_encoded_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes.as_slice();
    while let Some(at) = rest
        .windows(marker.len())
        .position(|window| window == marker)
    {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(path);
        rest = &rest[at + marker.len()..];
    }
    out.extend_from_slice(rest);
    out
}

/// `hung` installs a SIGTERM handler that sets a flag, starts a grandchild that publishes its own PID
/// once it ignores SIGTERM, and publishes the leader PID. It writes `leader.term` once if its wait loop
/// observes the flag and waits at least [`HANG`] before returning.
fn hung(state: &Path) {
    let termed = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(libc::SIGTERM, Arc::clone(&termed))
        .expect("the stand-in takes SIGTERM");
    let mut started = Command::new("/bin/sh")
        .args([
            "-c",
            "trap '' TERM; echo $$ > \"$TEST_RUN_GRANDCHILD/grandchild.staged\" && \
             /usr/bin/mv \"$TEST_RUN_GRANDCHILD/grandchild.staged\" \"$TEST_RUN_GRANDCHILD/grandchild.pid\" \
             && exec /usr/bin/sleep 600",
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
        if !written && termed.load(Ordering::SeqCst) {
            publish(&state.join("leader.term"), "term");
            written = true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = started.kill();
    let _ = started.wait();
}

/// `publish` writes `text` beside `path` and renames it into place, so a reader sees the whole text or
/// no file.
fn publish(path: &Path, text: &str) {
    let staged = path.with_extension("staged");
    fs::write(&staged, text).expect("the marker is staged");
    fs::rename(&staged, path).expect("the marker is published");
}
