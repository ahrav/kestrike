//! The two roles this test executable plays for the cases of `hardware_run`: [`role`], which calls
//! `run` and exits with its code, and [`standin`], which plays `cargo` or `rustc` from the state's
//! `replay.json`. Each acts only where it claims the token its case or the role's wrapper made.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kestrike_tools::hardware_host::Kernel;
use kestrike_tools::hardware_run::{FactSources, run};
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::text::Text;

use super::fixture::{
    HELD, NUL, NUL_MANIFEST, PENDING, RAISE, ROLE_TEST, STALE, STANDIN, STANDIN_STARTS,
    STANDIN_TEST, STARTS, STATE,
};
use crate::restart::{role_needs_its_token, started_by_shell};

/// The longest sleep of a stand-in that hangs.
const HANG: Duration = Duration::from_secs(600);

fn passed_arguments() -> Vec<OsString> {
    std::env::args_os()
        .skip_while(|argument| argument != "--")
        .skip(1)
        .collect()
}

fn state() -> PathBuf {
    PathBuf::from(std::env::var_os(STATE).expect("the case names its state"))
}

#[test]
fn role() {
    if started_by_shell(STARTS).is_none() {
        return;
    }
    let state = state();
    assert!(
        state.join("proc").is_dir(),
        "the state holds the scratch host"
    );
    let failed = state.join("role.failed");
    std::panic::set_hook(Box::new(move |info| {
        let _ = fs::write(&failed, format!("{info}\n"));
    }));
    // SAFETY: `signal` sets the disposition of SIGXFSZ to ignored and reads no memory of the caller.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
    }
    let kernel = Kernel::new(
        [
            "Linux",
            "test-node",
            "6.12.0-test",
            "#1 SMP test",
            "aarch64",
        ]
        .map(Text::from),
        Text::from("aarch64"),
        4096,
        [65536, 65536],
    );
    let (proc, sys) = (state.join("proc"), state.join("sys"));
    let refused = state.join("registry.refused");
    let seen = state.join("registry.seen");
    let held = std::env::var(HELD).ok();
    let flags = |held: &str| -> String {
        held.split(',')
            .map(|held| {
                let number: libc::c_int = held.parse().expect("a descriptor is a number");
                // SAFETY: `fcntl` with `F_GETFD` reads the flags of descriptor `number` and no memory.
                let state = match unsafe { libc::fcntl(number, libc::F_GETFD) } {
                    -1 => "closed",
                    flags if flags & libc::FD_CLOEXEC != 0 => "open close-on-exec",
                    _ => "open inherited by children",
                };
                format!("{held} {state}\n")
            })
            .collect()
    };
    let report = |name: &str| {
        if let Some(held) = &held {
            fs::write(state.join(name), flags(held)).expect("the report is written");
        }
    };
    let registry = |profiles: &Value| -> Result<Object, String> {
        fs::write(&seen, json::text(profiles)).expect("the profiles are written");
        report("held.registry");
        let raised = std::env::var(RAISE).unwrap_or_default();
        for signal in raised.split(',').filter(|signal| !signal.is_empty()) {
            let signal: libc::c_int = signal.parse().expect("a signal is a number");
            // SAFETY: `raise` sends `signal` to the calling thread and reads no memory of the caller.
            assert_eq!(unsafe { libc::raise(signal) }, 0, "the signal is raised");
        }
        fs::read_to_string(&refused).map_or_else(|_| Ok(Object::new()), Err)
    };
    let stream = |path: &str| {
        OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap_or_else(|error| panic!("{path}: {error}"))
    };
    let (mut out, mut err) = (stream("/dev/fd/3"), stream("/dev/fd/4"));
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let boot = state.join("boot_id");
    let sources = FactSources::new(&proc, &sys, &kernel, &boot);
    report("held.before");
    let mut arguments = passed_arguments();
    if let Ok(spelled) = std::env::var(NUL_MANIFEST) {
        arguments.push(OsString::from("--manifest"));
        arguments.push(OsString::from(spelled.replace("%00", "\0")));
    }
    if let Ok(spelled) = std::env::var(NUL) {
        arguments.push(OsString::from("--artifacts"));
        arguments.push(OsString::from(spelled.replace("%00", "\0")));
    }
    fs::write(state.join("role.pid"), format!("{}\n", std::process::id()))
        .expect("the role's id is written");
    if let Ok(stale) = std::env::var(STALE) {
        let (signal, disposition) = match stale.as_str() {
            "15" => (libc::SIGTERM, libc::SIG_DFL),
            "2" => (libc::SIGINT, libc::SIG_IGN),
            other => panic!("no stale registration for {other}"),
        };
        // SAFETY: the registered action is an empty closure, which is async-signal-safe.
        let id = unsafe { signal_hook::low_level::register(signal, || {}) }
            .expect("the earlier registration stands");
        assert!(
            signal_hook::low_level::unregister(id),
            "the earlier registration is removed"
        );
        // SAFETY: `signal` sets the disposition of `signal` and reads no memory of the caller.
        assert_ne!(unsafe { libc::signal(signal, disposition) }, libc::SIG_ERR);
    }
    if let Ok(pending) = std::env::var(PENDING) {
        let signal: libc::c_int = pending.parse().expect("a signal is a number");
        // SAFETY: `raise` sends `signal` to the calling thread and reads no memory of the caller.
        assert_eq!(unsafe { libc::raise(signal) }, 0, "the signal is raised");
        // SAFETY: `sigpending` writes the pending set into `set`, a zeroed `sigset_t` this frame
        // owns, and `sigismember` reads it.
        let held = unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            assert_eq!(libc::sigpending(&mut set), 0, "the pending set reads");
            libc::sigismember(&set, signal)
        };
        assert_eq!(held, 1, "signal {signal} is pending ahead of run");
    }
    let code = run(&top, &arguments, sources, registry, &mut out, &mut err)
        .expect("the streams take the role's lines");
    report("held.report");
    std::process::exit(i32::from(code));
}

#[test]
fn the_role_acts_only_where_it_claims_its_token() {
    role_needs_its_token(
        ROLE_TEST,
        &[STATE, STARTS],
        STARTS,
        "the state holds the scratch host",
    );
}

/// `standin` appends its call to `calls.txt`, writes the targets of its open descriptors to
/// `fds.<call>` and its `KESTRIKE_MAPPINGS` to `env.<call>`, and then writes the bytes and exits with
/// the status that `replay.json` gives the
/// call. Where the file `hang` names the call, it publishes its process id in `<call>.pid` and
/// sleeps for [`HANG`] first.
#[test]
fn standin() {
    if started_by_shell(STANDIN_STARTS).is_none() {
        return;
    }
    let state = state();
    let role = std::env::var(STANDIN).expect("the wrapper names its role");
    let arguments: Vec<String> = passed_arguments()
        .into_iter()
        .map(|argument| argument.into_string().expect("an argument is UTF-8"))
        .collect();
    let call = match (role.as_str(), arguments.first().map(String::as_str)) {
        ("rustc", _) => "rustc",
        ("cargo", Some("-V")) => "version",
        ("cargo", Some("metadata")) => "metadata",
        ("cargo", _) => "build",
        other => panic!("no stand-in plays {other:?}"),
    };
    let failed = state.join("standin.failed");
    let shown = format!("{role} {arguments:?}");
    std::panic::set_hook(Box::new(move |info| {
        let _ = fs::write(&failed, format!("{shown}: {info}\n"));
    }));
    let passed: &[&str] = match call {
        "rustc" => &["-vV"],
        "version" => &["-V"],
        "metadata" => &["metadata", "--format-version", "1"],
        _ => &[
            "test",
            "-p",
            "kestrike",
            "--lib",
            "--no-run",
            "--message-format=json",
        ],
    };
    assert_eq!(
        arguments, passed,
        "the stand-in gets the library's arguments"
    );
    let mut calls = OpenOptions::new()
        .create(true)
        .append(true)
        .open(state.join("calls.txt"))
        .expect("the calls open");
    writeln!(calls, "{call} {}", arguments.join(" ")).expect("the call is written");
    let mut targets = String::new();
    for entry in fs::read_dir("/proc/self/fd").expect("the descriptors list") {
        let entry = entry.expect("the descriptors list");
        if let Ok(target) = fs::read_link(entry.path()) {
            targets.push_str(&format!(
                "{} {}\n",
                entry.file_name().to_string_lossy(),
                target.display()
            ));
        }
    }
    fs::write(state.join(format!("fds.{call}")), targets).expect("the descriptors are written");
    let mappings = std::env::var("KESTRIKE_MAPPINGS").unwrap_or_default();
    fs::write(state.join(format!("env.{call}")), mappings).expect("the mapping is written");
    if fs::read_to_string(state.join("hang")).is_ok_and(|hang| hang.trim() == call) {
        let staged = state.join(format!("{call}.staged"));
        fs::write(&staged, format!("{}\n", std::process::id())).expect("the id is staged");
        fs::rename(&staged, state.join(format!("{call}.pid"))).expect("the id is published");
        let begun = Instant::now();
        while begun.elapsed() < HANG {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let text = fs::read_to_string(state.join("replay.json")).expect("the replay is read");
    let Value::Object(replay) = json::parse(&text).expect("the replay is JSON") else {
        panic!("the replay is an object");
    };
    let Some(Value::Object(answer)) = replay.get(call) else {
        panic!("the replay holds no answer for {call}");
    };
    if matches!(answer.get("block_receipt"), Some(Value::Bool(true))) {
        let out = fs::read_link("/proc/self/fd/3").expect("the stand-in's output is named");
        let run = out
            .parent()
            .expect("the output stands in the run directory");
        fs::create_dir(run.join("receipt.json")).expect("the receipt's name is taken");
    }
    let marked = |value: Option<&Value>| match value {
        Some(Value::String(text)) => text
            .to_string()
            .replace("<state>", state.to_str().expect("the state is UTF-8")),
        _ => String::new(),
    };
    for (stream, descriptor) in [("stdout", "/dev/fd/3"), ("stderr", "/dev/fd/4")] {
        let mut out = OpenOptions::new()
            .append(true)
            .open(descriptor)
            .unwrap_or_else(|error| panic!("{descriptor}: {error}"));
        out.write_all(marked(answer.get(stream)).as_bytes())
            .unwrap_or_else(|error| panic!("{descriptor}: {error}"));
    }
    let code = match answer.get("exit") {
        None => 0,
        Some(Value::Integer(code)) => code.to_string().parse().expect("an exit is a status"),
        Some(other) => panic!("the exit {other:?} is no integer"),
    };
    std::process::exit(code);
}

#[test]
fn the_stand_in_acts_only_where_it_claims_its_token() {
    role_needs_its_token(
        STANDIN_TEST,
        &[STATE, STANDIN, STANDIN_STARTS],
        STANDIN_STARTS,
        "no stand-in plays",
    );
}
