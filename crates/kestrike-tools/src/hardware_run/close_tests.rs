//! Each case starts its child, and each controller, as the test executable again under the role
//! `role_of_the_closed_cases`, which reads its mode from the directory `ROLE` names. A case's child
//! leads a group of its own and sets SIGKILL as its parent-death signal; [`Kept`] kills that group
//! and reaps the child within [`LIMIT`] on return and on unwinding while the child is unreaped. The
//! rows of `close_recorded.json` capture results from `scripts/hardware-lane.py` for children its
//! recorder started; each case here replays one section of them on the live `/proc`, or on a
//! written process table where the recorder replaced the script's stop proof or group check.

use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::Closing;
use crate::hardware_host::{Clocks, GroupSignal, Leader, System, send};
use crate::hardware_run::Controller;
use crate::hardware_run::held::{Held, held};
use crate::hardware_run::lane::tests::Hooked;
use crate::hardware_run::lane::tests::{Place, role};
use crate::hardware_run::{Case, Error, Lane, Start, Supervised};
use crate::host_stop::{Interrupted, Record};
use crate::json::{self, Object, Value};
use crate::process::Interrupt;
use crate::restart::{Start as Token, started_again};
use crate::text::Text;

const STARTED: &str = "KESTRIKE_TOOLS_HARDWARE_CLOSE_STARTED";
const ROLE: &str = "KESTRIKE_TOOLS_HARDWARE_CLOSE_ROLE";
const CASE: &str = "hardware_run::close::tests::role_of_the_closed_cases";
pub(crate) const LIMIT: Duration = Duration::from_secs(60);
/// A PID above every PID a process of this host takes, for a member of a written table.
pub(crate) const OUTSIDE: u32 = 4_194_303;
const VOLATILE: [&str; 3] = ["monotonic_ns", "wall_diagnostic", "host"];

extern "C" fn exit_0(_: libc::c_int) {
    // SAFETY: `_exit` is async-signal-safe and ends the process at once.
    unsafe { libc::_exit(0) }
}

extern "C" fn exit_1(_: libc::c_int) {
    // SAFETY: `_exit` is async-signal-safe and ends the process at once.
    unsafe { libc::_exit(1) }
}

fn on_sigterm(action: libc::sighandler_t) {
    // SAFETY: `signal` takes a signal number and a disposition: `SIG_IGN` or a handler that calls
    // `_exit` alone.
    let previous = unsafe { libc::signal(libc::SIGTERM, action) };
    assert_ne!(previous, libc::SIG_ERR, "the SIGTERM action is set");
}

fn sleeper(output: Stdio) -> Child {
    Command::new("/usr/bin/sleep")
        .arg("120")
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(Stdio::null())
        .spawn()
        .expect("the sleeper starts")
}

/// The role receives SIGKILL when its parent dies. On SIGTERM, `term-0` exits with status 0 and
/// `term-1` with status 1. `term-fork` starts a member that ignores SIGTERM, then installs a handler
/// that exits the role with status 0 on SIGTERM. `ignore-term` ignores SIGTERM and `wait` keeps its
/// default. Modes that return from the match write `ran` and sleep for 120 seconds. `exit-0` and
/// `fork-exit` write `ran` and exit 0; before writing `ran`, `fork-exit` starts a member.
/// `observe-ready` prints an observation and the readiness line `READY`. Every other mode runs
/// [`controlled`].
#[test]
fn role_of_the_closed_cases() {
    if started_again(STARTED).is_none() {
        return;
    }
    let directory = PathBuf::from(std::env::var_os(ROLE).expect("the role is given a directory"));
    let mode = fs::read_to_string(directory.join("mode")).expect("the mode is read");
    let signal = libc::c_ulong::try_from(libc::SIGKILL).expect("a signal number");
    let unused: libc::c_ulong = 0;
    // SAFETY: `prctl` reads four variadic operands as `c_ulong`, and the call passes four values of
    // that type; it reads no memory of the caller.
    let set = unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, signal, unused, unused, unused) };
    assert_eq!(set, 0, "the parent-death signal is set");
    let ran = || fs::write(directory.join("ran"), "").expect("the role records its run");
    match mode.as_str() {
        "term-0" => on_sigterm(exit_0 as *const () as libc::sighandler_t),
        "term-1" => on_sigterm(exit_1 as *const () as libc::sighandler_t),
        "term-fork" => {
            on_sigterm(libc::SIG_IGN);
            std::mem::forget(sleeper(Stdio::null()));
            on_sigterm(exit_0 as *const () as libc::sighandler_t);
        }
        "ignore-term" => on_sigterm(libc::SIG_IGN),
        "wait" => {}
        "pass" => {
            ran();
            return;
        }
        "exit-0" | "fork-exit" => {
            if mode == "fork-exit" {
                let member = sleeper(Stdio::null());
                fs::write(directory.join("member"), member.id().to_string()).expect("member");
                std::mem::forget(member);
            }
            ran();
            std::process::exit(0);
        }
        "observe-ready" => println!("\nobserve: a 1\nREADY"),
        asked if asked.starts_with("ask-") => asked_under(&directory, &asked["ask-".len()..]),
        controller => controlled(&directory, controller),
    }
    ran();
    thread::sleep(Duration::from_secs(120));
}

/// `asked_under` sets, in the role's own process, the action `mode` names: `SIGCHLD` ignored
/// (`ignored`), `SIGCHLD` with `SA_NOCLDWAIT` (`nocldwait`), `SIGXFSZ` ignored (`xfsz`), or none
/// (`default`). It then asks the controller `dispositions` and writes the formatted answer, the
/// unanswered reason or the error message to `result`.
fn asked_under(directory: &Path, mode: &str) {
    let asking = asking(directory, "dispositions", 30.0);
    // SAFETY: all-zero bytes are a valid `sigaction` whose action is `SIG_DFL`, `action` outlives
    // the call, and the role runs this function in a process of its own.
    let set = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        let signal = match mode {
            "ignored" => {
                action.sa_sigaction = libc::SIG_IGN;
                libc::SIGCHLD
            }
            "nocldwait" => {
                action.sa_flags = libc::SA_NOCLDWAIT;
                libc::SIGCHLD
            }
            "xfsz" => {
                action.sa_sigaction = libc::SIG_IGN;
                libc::SIGXFSZ
            }
            _ => 0,
        };
        if signal == 0 {
            0
        } else {
            libc::sigaction(signal, &action, std::ptr::null_mut())
        }
    };
    assert_eq!(set, 0, "the action is set");
    let request = json::parse(r#"{"case": "the::case"}"#).expect("JSON");
    let result =
        match crate::hardware_run::ask(&asking.controller, "contain", &request, &mut System) {
            Ok(crate::hardware_run::Asked::Answer { code, output }) => format!("{code}: {output}"),
            Ok(crate::hardware_run::Asked::Unanswered(reason)) => reason.to_string(),
            Err(error) => error.to_string(),
        };
    fs::write(directory.join("result"), result).expect("the result is written");
}

fn controlled(directory: &Path, mode: &str) -> ! {
    if mode == "mute" {
        fs::write(directory.join("pid"), std::process::id().to_string()).expect("pid");
        thread::sleep(Duration::from_secs(120));
        std::process::exit(0);
    }
    let words: Vec<String> = std::env::args().collect();
    let [.., verb, request] = words.as_slice() else {
        panic!("the controller is given a verb and a request");
    };
    let mut asked = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("asked"))
        .expect("asked opens");
    asked
        .write_all(format!("{verb}\n{request}\n").as_bytes())
        .expect("asked");
    fs::write(directory.join("pid"), std::process::id().to_string()).expect("pid");
    let open = |path: &str| {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("the controller's output opens")
    };
    let mut answer = open("/proc/self/fd/3");
    let mut said = |bytes: &[u8]| answer.write_all(bytes).expect("the answer is written");
    let code = match mode {
        "ack" => {
            said(b"contained the::case\n");
            0
        }
        "padded" => {
            said(b"  contained the::case \n\n");
            0
        }
        "extended" => {
            said(b"contained the::case2\n");
            0
        }
        "two-lines" => {
            said(b"contained the::case\nmore\n");
            0
        }
        "ack-signal" => {
            said(b"contained the::case\n");
            // SAFETY: `raise` takes a signal number and reads no memory of the caller.
            unsafe { libc::raise(libc::SIGTERM) };
            thread::sleep(Duration::from_secs(120));
            0
        }
        "large" => {
            said(&[b'a'; 70_000]);
            let mut error = open("/proc/self/fd/2");
            error.write_all(&[b'b'; 70_000]).expect("written");
            0
        }
        "gated" | "gated-other" => {
            until("the release", || directory.join("release").exists());
            said(if mode == "gated" {
                b"contained the::case\n"
            } else {
                b"nope\n"
            });
            0
        }
        "other" => {
            said(b"nope\n");
            0
        }
        "invalid" => {
            said(b"\xffcontained\n");
            0
        }
        "exit-3" => {
            said(b"contained the::case\n");
            3
        }
        "stderr" => {
            let mut error = open("/proc/self/fd/2");
            error.write_all(b"contained the::case\n").expect("written");
            0
        }
        "silent" => {
            thread::sleep(Duration::from_secs(120));
            0
        }
        "dispositions" => {
            let status = fs::read_to_string("/proc/self/status").expect("the status reads");
            let ignored = status.lines().find(|line| line.starts_with("SigIgn:"));
            fs::write(directory.join("ignored"), ignored.expect("SigIgn")).expect("ignored");
            let stat = fs::read_to_string("/proc/self/stat").expect("the record reads");
            let rest = stat.rsplit_once(')').map(|(_, rest)| rest.to_owned());
            let session = rest.and_then(|rest| rest.split_whitespace().nth(3).map(str::to_owned));
            fs::write(directory.join("session"), session.expect("a session")).expect("session");
            said(b"contained the::case\n");
            0
        }
        "helper" => {
            let helper = sleeper(Stdio::from(open("/proc/self/fd/3")));
            fs::write(directory.join("helper"), helper.id().to_string()).expect("helper");
            std::mem::forget(helper);
            0
        }
        "signal" => {
            // SAFETY: `raise` takes a signal number and reads no memory of the caller; SIGTERM keeps
            // its default action in the controller, so the role ends by it.
            unsafe { libc::raise(libc::SIGTERM) };
            thread::sleep(Duration::from_secs(120));
            0
        }
        other => panic!("no mode {other}"),
    };
    std::process::exit(code)
}

#[test]
fn the_closed_role_runs_only_with_the_token_of_its_start() {
    crate::restart::role_needs_its_token(
        module_path!(),
        "role_of_the_closed_cases",
        STARTED,
        &[ROLE],
        &|directory| fs::write(directory.join("mode"), "pass").expect("the mode is written"),
        "the mode is read",
    );
}

/// `Kept` runs [`release`] on drop.
pub(crate) struct Kept {
    pub(crate) child: Child,
    pub(crate) directory: PathBuf,
    record: fs::File,
    _token: Token,
}

impl Drop for Kept {
    fn drop(&mut self) {
        release(&mut self.child, &self.record);
    }
}

/// `record` is the child's `stat` record, opened while the child was unreaped; a read of it fails
/// once the child is reaped, whatever process holds its PID then, and `release` then returns at
/// once. Where the read succeeds, `release` attempts to send SIGKILL to the child's group through
/// [`send`] if `Leader::new` succeeds, and polls `try_wait` until it reaps the child, meets an
/// error, or reaches [`LIMIT`].
fn release(child: &mut Child, record: &fs::File) {
    use std::os::unix::fs::FileExt;
    if record.read_at(&mut [0], 0).is_err() {
        return;
    }
    if let Ok(leader) = Leader::new(child) {
        let _ = send(&leader, GroupSignal::Kill);
    }
    let begun = Instant::now();
    while matches!(child.try_wait(), Ok(None)) && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(10));
    }
}

fn pinned(child: &Child) -> fs::File {
    crate::process::tests::open_record(libc::pid_t::try_from(child.id()).expect("a pid"))
}

fn role_words() -> Vec<std::ffi::OsString> {
    let executable = std::env::current_exe().expect("the test executable is named");
    let mut words = vec![executable.into_os_string()];
    words.extend(["--exact", CASE, "--test-threads=1", "--nocapture"].map(Into::into));
    words
}

fn directory(scratch: &Path, name: &str, mode: &str) -> PathBuf {
    let directory = scratch.join(name);
    fs::create_dir(&directory).expect("the role directory is made");
    fs::write(directory.join("mode"), mode).expect("the mode is written");
    directory
}

pub(crate) fn until(what: &str, condition: impl Fn() -> bool) {
    let begun = Instant::now();
    while !condition() {
        assert!(begun.elapsed() < LIMIT, "{what} within {LIMIT:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// `started` starts the role in `mode` as the leader of a group of its own with its streams on the
/// null device, and returns once it wrote `ran` and, for `exit-0` and `fork-exit`, once it exited.
pub(crate) fn started(place: &Place, mode: &str) -> Kept {
    let directory = directory(&place.scratch.0, "case", mode);
    let token = Token::new(STARTED);
    let words = role_words();
    let child = Command::new(&words[0])
        .args(&words[1..])
        .env(STARTED, token.place())
        .env(ROLE, &directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("the role starts");
    let kept = Kept {
        record: pinned(&child),
        child,
        directory,
        _token: token,
    };
    until("the role ran", || kept.directory.join("ran").exists());
    if mode == "exit-0" || mode == "fork-exit" {
        until("the role exited", || {
            matches!(held(kept.child.id()), Ok(Held::Ended(_)))
        });
    }
    kept
}

/// The command and the environment of one start of the role in `mode` through
/// [`Lane::supervise`], with the token the child claims.
pub(crate) struct Supervisable {
    pub(crate) argv: Vec<std::ffi::OsString>,
    pub(crate) environ: crate::environ::Environ,
    pub(crate) directory: PathBuf,
    _token: Token,
}

pub(crate) fn supervisable(place: &Place, mode: &str) -> Supervisable {
    let directory = directory(&place.scratch.0, "case", mode);
    let token = Token::new(STARTED);
    let environ = vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        (STARTED.into(), token.place().as_os_str().to_owned()),
        (ROLE.into(), directory.clone().into_os_string()),
    ];
    Supervisable {
        argv: role_words(),
        environ,
        directory,
        _token: token,
    }
}

/// The controller claims the start token that `Asking` holds.
pub(crate) struct Asking {
    pub(crate) directory: PathBuf,
    pub(crate) controller: Controller,
    _token: Token,
}

/// `asking` names the role in `mode` as a controller with a window of `seconds`: `env` sets
/// `STARTED` to the token's path and `ROLE` to the role directory, and `sh` points descriptor 3 at
/// the controller's standard output and the test executable's own standard output at the null
/// device.
pub(crate) fn asking(scratch: &Path, mode: &str, seconds: f64) -> Asking {
    let directory = directory(scratch, "controller", mode);
    let token = Token::new(STARTED);
    let assigned = |name: &str, path: &Path| Text::from(format!("{name}={}", path.display()));
    let mut words = vec![
        Text::from("/usr/bin/env"),
        assigned(STARTED, token.place()),
        assigned(ROLE, &directory),
        Text::from("/bin/sh"),
        Text::from("-c"),
        Text::from("exec \"$0\" \"$@\" 3>&1 >/dev/null"),
    ];
    words.extend(role_words().iter().map(|word| Text::from_os(word)));
    let command = crate::shell::join(&words);
    let controller = Controller::new(&command, seconds).expect("the controller's words");
    Asking {
        directory,
        controller,
        _token: token,
    }
}

/// `Fast` gives its first reading of the system's monotonic clock plus one second for each earlier
/// reading, and sleeps one millisecond for each sleep. A reading past [`FAST_READS`] readings, or a
/// reading or a sleep at least [`LIMIT`] after `Fast` was made, panics. Each sleep counts in
/// `slept`; each sleep that finds the PID in the file `watched` reaped adds one to `behind_kill`,
/// and such a sleep with `leader` set and `killed_first` unset polls `leader` for up to [`LIMIT`]
/// for `Held::Ended(-9)` and stores whether the final check found it in `killed_first`.
pub(crate) struct Fast {
    reads: std::cell::Cell<u64>,
    origin: std::cell::Cell<Option<u64>>,
    begun: Instant,
    pub(crate) watched: Option<PathBuf>,
    pub(crate) leader: Option<u32>,
    pub(crate) killed_first: Option<bool>,
    pub(crate) behind_kill: u32,
    pub(crate) slept: u32,
}

pub(crate) const FAST_READS: u64 = 200_000;

impl Default for Fast {
    fn default() -> Self {
        Self {
            reads: std::cell::Cell::new(0),
            origin: std::cell::Cell::new(None),
            begun: Instant::now(),
            watched: None,
            leader: None,
            killed_first: None,
            behind_kill: 0,
            slept: 0,
        }
    }
}

impl Clocks for Fast {
    fn monotonic_ns(&self) -> std::io::Result<u64> {
        let reads = self.reads.get();
        assert!(reads < FAST_READS, "a wait read the clock {reads} times");
        assert!(self.begun.elapsed() < LIMIT, "a wait ran past {LIMIT:?}");
        self.reads.set(reads + 1);
        let origin = match self.origin.get() {
            Some(origin) => origin,
            None => System.monotonic_ns()?,
        };
        self.origin.set(Some(origin));
        Ok(origin + reads * 1_000_000_000)
    }

    fn wall(&self) -> f64 {
        System.wall()
    }

    fn sleep(&mut self, _: &mut Record<'_>, _: Duration) -> Result<(), Interrupted> {
        assert!(self.begun.elapsed() < LIMIT, "a wait ran past {LIMIT:?}");
        self.slept += 1;
        let asked = self
            .watched
            .as_ref()
            .and_then(|pid| fs::read_to_string(pid).ok());
        let asked = asked.and_then(|pid| pid.parse().ok());
        if asked.is_some_and(|pid| held(pid).is_ok_and(|state| state == Held::Gone)) {
            self.behind_kill += 1;
            if let (Some(leader), None) = (self.leader, self.killed_first) {
                let begun = Instant::now();
                let killed = || held(leader).is_ok_and(|state| state == Held::Ended(-9));
                while !killed() && begun.elapsed() < LIMIT {
                    thread::sleep(Duration::from_millis(10));
                }
                self.killed_first = Some(killed());
            }
        }
        thread::sleep(Duration::from_millis(1));
        Ok(())
    }
}

/// `Guarded` holds a supervised case, the `stat` record of its leader opened while the leader was
/// unreaped, and an optional `Supervisable` role; `Guarded` calls [`release`] before dropping its
/// fields.
pub(crate) struct Guarded(pub(crate) Supervised, fs::File, Option<Supervisable>);

impl Guarded {
    pub(crate) fn new(supervised: Supervised, role: Option<Supervisable>) -> Self {
        let record = pinned(&supervised.child);
        Self(supervised, record, role)
    }
}

impl Drop for Guarded {
    fn drop(&mut self) {
        release(&mut self.0.child, &self.1);
        drop(self.2.take());
    }
}

pub(crate) struct Failing<'f>(pub(crate) Box<dyn Fn() -> bool + 'f>);

impl Clocks for Failing<'_> {
    fn monotonic_ns(&self) -> std::io::Result<u64> {
        if (self.0)() {
            return Err(std::io::Error::from_raw_os_error(libc::EINVAL));
        }
        System.monotonic_ns()
    }

    fn wall(&self) -> f64 {
        System.wall()
    }

    fn sleep(&mut self, record: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        System.sleep(record, length)
    }
}

pub(crate) struct Gated {
    started: Option<PathBuf>,
    frozen: std::cell::Cell<Option<u64>>,
    behind: std::cell::Cell<u64>,
    begun: Instant,
}

impl Gated {
    pub(crate) fn new(started: Option<PathBuf>) -> Self {
        Self {
            started,
            frozen: std::cell::Cell::new(None),
            behind: std::cell::Cell::new(0),
            begun: Instant::now(),
        }
    }
}

impl Clocks for Gated {
    fn monotonic_ns(&self) -> std::io::Result<u64> {
        let now = System.monotonic_ns()?;
        let Some(started) = &self.started else {
            return Ok(now);
        };
        let nonempty = fs::metadata(started).is_ok_and(|file| file.len() > 0);
        if self.behind.get() == 0 && nonempty {
            let frozen = self.frozen.get().unwrap_or(now);
            self.behind.set(now - frozen);
        }
        if self.behind.get() > 0 || nonempty {
            return Ok(now - self.behind.get());
        }
        assert!(self.begun.elapsed() < LIMIT, "the controller starts");
        let frozen = self.frozen.get().unwrap_or(now);
        self.frozen.set(Some(frozen));
        Ok(frozen)
    }

    fn wall(&self) -> f64 {
        System.wall()
    }

    fn sleep(&mut self, record: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        System.sleep(record, length)
    }
}

/// `record` writes a 23-field `stat` record of `pid` in the group `pgid` with the start time 7,
/// and the same record as its one task.
pub(crate) fn record(proc: &Path, pid: u32, state: &str, pgid: u32) {
    let mut fields = vec![state.to_owned(), "1".to_owned(), pgid.to_string()];
    fields.extend(std::iter::repeat_n("0".to_owned(), 16));
    fields.extend(["7".to_owned(), "0".to_owned()]);
    let line = format!("{pid} (case) {}\n", fields.join(" "));
    let task = proc
        .join(pid.to_string())
        .join("task")
        .join(pid.to_string());
    fs::create_dir_all(&task).expect("the task directory is made");
    fs::write(task.join("stat"), &line).expect("the task record is written");
    fs::write(proc.join(pid.to_string()).join("stat"), line).expect("the record is written");
}

pub(crate) fn rows(section: &str) -> Vec<Object> {
    let document = json::parse(include_str!("close_recorded.json")).expect("the rows are JSON");
    let Value::Object(document) = document else {
        panic!("the recorded file is an object");
    };
    let Some(Value::Array(rows)) = document.get(section) else {
        panic!("the recorded file holds {section}");
    };
    rows.iter()
        .map(|row| match row {
            Value::Object(row) => row.clone(),
            other => panic!("a row of {section} is an object, not {other:?}"),
        })
        .collect()
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

/// `digits_masked` writes `<pgid>` in place of each run of digits that equals `pid`.
fn digits_masked(text: &str, pid: &str) -> String {
    let mut masked = String::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while let Some(code) = text[at..].chars().next() {
        let before = at > 0 && bytes[at - 1].is_ascii_digit();
        let after = bytes.get(at + pid.len()).is_some_and(u8::is_ascii_digit);
        if !pid.is_empty() && text[at..].starts_with(pid) && !before && !after {
            masked.push_str("<pgid>");
            at += pid.len();
        } else {
            masked.push(code);
            at += code.len_utf8();
        }
    }
    masked
}

/// `masked` writes `<pgid>` in place of each integer equal to `pid` and each such run of digits in
/// a text, and `<scratch>` in place of the scratch directory's path in a text.
pub(crate) fn masked(value: &Value, pid: &str, scratch: &str) -> Value {
    match value {
        Value::Integer(integer) if integer.to_string() == pid => string("<pgid>"),
        Value::String(text) => match text.to_str() {
            Some(text) => string(&digits_masked(&text.replace(scratch, "<scratch>"), pid)),
            None => value.clone(),
        },
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| masked(item, pid, scratch))
                .collect(),
        ),
        Value::Object(members) => {
            let mut object = Object::new();
            for (key, member) in members.iter() {
                let key = digits_masked(&key.to_string(), pid);
                object.insert(key.as_str(), masked(member, pid, scratch));
            }
            Value::Object(object)
        }
        other => other.clone(),
    }
}

/// `agrees` compares objects by their members in any order. A recorded text that holds `[Errno N]`,
/// the Python `OSError` marker, matches only if `ours` starts with the text before the first
/// `[Errno` and ends with the text after the last apostrophe following that marker (an empty
/// suffix if none occurs), and the text between them is the recorded one or holds `(os error N)`,
/// the Rust standard library's form of the same error number.
pub(crate) fn agrees(ours: &Value, script: &Value) -> bool {
    match (ours, script) {
        (Value::String(ours), Value::String(script)) => {
            let (ours, script) = (ours.to_string(), script.to_string());
            match script.split_once("[Errno") {
                Some((ahead, error)) => {
                    let behind = error.rsplit_once('\'').map_or("", |(_, behind)| behind);
                    let number = error.trim_start().split(']').next().unwrap_or("");
                    let recorded = &script[ahead.len()..script.len() - behind.len()];
                    let between = ours
                        .strip_prefix(ahead)
                        .and_then(|rest| rest.strip_suffix(behind));
                    between.is_some_and(|between| {
                        between == recorded || between.contains(&format!("(os error {number})"))
                    })
                }
                None => ours == script,
            }
        }
        (Value::Array(ours), Value::Array(script)) => {
            ours.len() == script.len() && ours.iter().zip(script).all(|(a, b)| agrees(a, b))
        }
        (Value::Object(ours), Value::Object(script)) => {
            ours.len() == script.len()
                && script.iter().all(|(key, value)| {
                    let key = key.to_string();
                    ours.get(&key).is_some_and(|ours| agrees(ours, value))
                })
        }
        (ours, script) => ours == script,
    }
}

pub(crate) fn stable(value: &Value) -> Value {
    match value {
        Value::Object(event) => {
            let mut kept = Object::new();
            for (key, member) in event.iter() {
                if !VOLATILE.iter().any(|volatile| *key == *volatile) {
                    kept.insert(key.clone(), member.clone());
                }
            }
            Value::Object(kept)
        }
        other => other.clone(),
    }
}

pub(crate) struct Inputs<'i> {
    pub(crate) case: &'i Case,
    pub(crate) closing: &'i Closing,
    pub(crate) child: Option<&'i Child>,
    pub(crate) relayed: &'i mut Vec<(PathBuf, u64)>,
    pub(crate) entry: &'i mut Object,
}

fn member<'r>(row: &'r Object, name: &str) -> &'r Value {
    row.get(name).unwrap_or(&Value::Null)
}

fn text_member(row: &Object, name: &str) -> Option<String> {
    match member(row, name) {
        Value::String(text) => Some(text.to_string()),
        _ => None,
    }
}

/// `markers` reads each marker of `custody` and writes, for its `members`, the sorted list of
/// `<pgid>` for the member `pid` and `<member>` for each other.
fn markers(custody: &Path, pid: &str) -> Value {
    let Ok(listed) = fs::read_dir(custody) else {
        return Value::Null;
    };
    let mut names: Vec<String> = listed
        .map(|entry| {
            entry
                .expect("an entry lists")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort();
    let mut files = Object::new();
    for name in names {
        let text = fs::read_to_string(custody.join(&name)).expect("a marker reads");
        let Value::Object(mut marker) = json::parse(&text).expect("a marker is JSON") else {
            panic!("a marker is an object");
        };
        if let Some(Value::Object(members)) = marker.get("members") {
            let mut labels: Vec<&str> = members
                .iter()
                .map(|(key, _)| if *key == pid { "<pgid>" } else { "<member>" })
                .collect();
            labels.sort_unstable();
            let labels = labels.into_iter().map(string).collect();
            marker.insert("members", Value::Array(labels));
        }
        files.insert(name.as_str(), Value::Object(marker));
    }
    Value::Object(files)
}

/// `custody_alone` keeps the custody of each group marker and the whole kill marker.
fn custody_alone(markers: &Value) -> Value {
    let Value::Object(files) = markers else {
        return markers.clone();
    };
    let mut kept = Object::new();
    for (name, marker) in files.iter() {
        match marker {
            Value::Object(marker) if !name.to_string().starts_with("killed-") => {
                let mut custody = Object::new();
                custody.insert("custody", member(marker, "custody").clone());
                kept.insert(name.clone(), Value::Object(custody));
            }
            other => kept.insert(name.clone(), other.clone()),
        }
    }
    Value::Object(kept)
}

/// `replay` creates the place and entry, configures a controller if the row names `controller`,
/// starts a child if the row names `mode`, and runs `call` on a lane over the live `/proc`, or over
/// a written table where the recorder replaced `stopped` or `group_alive`. It asserts that the
/// returned value, the entry, the first failure, the held list, the markers and any recorded
/// controller request agree with the row. For a case with a child, `replay` then checks that the
/// case's group is held under its marker or contains at most its leader, and that any controller
/// process it started was reaped.
pub(crate) fn replay<C: Clocks>(
    row: &Object,
    clock: impl FnOnce(Option<PathBuf>) -> C,
    call: impl FnOnce(&mut Lane<'_, C>, Inputs<'_>) -> Value,
) {
    let name = text_member(row, "name").expect("a row has a name");
    let place = Place::new("close-row");
    if member(row, "custody_file") == &Value::Bool(true) {
        fs::write(&place.custody, "").expect("the custody path is a file");
    }
    let observer = match text_member(row, "observer").as_deref() {
        Some("log") => place.observer.clone(),
        Some("blocked") => {
            fs::write(place.scratch.0.join("file"), "").expect("the file is written");
            place.scratch.0.join("file/observer")
        }
        _ => PathBuf::new(),
    };
    let seconds = match member(row, "seconds") {
        Value::Float(seconds) => *seconds,
        other => panic!("{name}: the window is a float, not {other:?}"),
    };
    let asking = match text_member(row, "controller").as_deref() {
        Some("absent") | None => None,
        Some(mode) => Some(asking(&place.scratch.0, mode, seconds)),
    };
    let controller = match (&asking, text_member(row, "controller")) {
        (Some(asking), _) => Some(asking.controller.clone()),
        (None, Some(_)) => {
            let absent = Text::from_os(place.scratch.0.join("absent").as_os_str());
            let words = crate::shell::join(&[absent]);
            Some(Controller::new(&words, seconds).expect("words"))
        }
        (None, None) => None,
    };
    let Value::Object(declared) = member(row, "case") else {
        panic!("{name}: the row holds its case");
    };
    let closing = Closing::new(declared, controller).expect("the case's close is admitted");
    let case = crate::hardware_run::lane::tests::case("30");
    let kept = text_member(row, "mode").map(|mode| started(&place, &mode));
    let pid = kept.as_ref().map_or(0, |kept| kept.child.id());
    let patched = member(row, "patched").clone();
    let table = patched != Value::Array(Vec::new());
    if patched == Value::Array(vec![string("stopped")]) {
        record(&place.proc, pid, "T", pid);
        record(&place.proc, OUTSIDE, "R", pid);
    } else if table {
        record(&place.proc, pid, "Z", pid);
        record(&place.proc, OUTSIDE, "T", pid);
    }
    let proc = if table {
        place.proc.clone()
    } else {
        PathBuf::from("/proc")
    };
    let interrupt = Interrupt::new();
    let host = place.host(observer.as_os_str());
    let started = asking.as_ref().filter(|_| seconds < 1.0).map(|asking| {
        let helps = text_member(row, "controller").as_deref() == Some("helper");
        asking.directory.join(if helps { "helper" } else { "pid" })
    });
    let mut lane = Lane::new_over(
        &host,
        &proc,
        role("owner", "{}"),
        &interrupt,
        clock(started),
    )
    .expect("a lane");
    let Value::Object(mut entry) = member(row, "entry_given").clone() else {
        panic!("{name}: the row holds its entry");
    };
    let mut relayed = Vec::new();
    if let Value::Object(streams) = member(row, "streams") {
        for (stream, written) in streams.iter() {
            let Value::Array(written) = written else {
                panic!("{name}: a stream is its text and offset");
            };
            let (Value::String(text), Value::Integer(offset)) = (&written[0], &written[1]) else {
                panic!("{name}: a stream is its text and offset");
            };
            let path = place.scratch.0.join(stream.to_string());
            fs::write(&path, text.to_string()).expect("the stream is written");
            relayed.push((path, offset.to_string().parse().expect("an offset")));
        }
    }
    let inputs = Inputs {
        case: &case,
        closing: &closing,
        child: kept.as_ref().map(|kept| &kept.child),
        relayed: &mut relayed,
        entry: &mut entry,
    };
    let returned = call(&mut lane, inputs);
    agreed(row, &name, &lane, &place, table, pid, returned, entry);
    if let Some(kept) = &kept {
        let marked = place.custody.join(format!("{pid}.json")).exists();
        let held = lane.held().iter().any(|(group, _)| *group == pid);
        let leader = Leader::new(&kept.child).expect("the leader");
        let alive = crate::hardware_host::group_alive(&leader, Path::new("/proc")).expect("read");
        if held {
            assert!(
                marked || !place.custody.is_dir(),
                "{name}: the held group has its marker"
            );
            if !table {
                let states = live_states(pid);
                assert!(
                    states.iter().all(|(_, state)| *state == 'T'),
                    "{name}: the held group stays stopped: {states:?}"
                );
            }
        } else {
            assert!(!alive, "{name}: the group that is not held has ended");
        }
    }
    if let Some(asking) = &asking {
        let started = fs::read_to_string(asking.directory.join("pid"));
        let started = started.ok().and_then(|pid| pid.parse::<u32>().ok());
        assert!(
            started.is_some() || member(row, "asked") == &Value::Null,
            "{name}: the asked controller wrote its pid"
        );
        if let Some(pid) = started {
            assert_eq!(
                held(pid).ok(),
                Some(Held::Gone),
                "{name}: the controller is reaped"
            );
        }
        if text_member(row, "controller").as_deref() == Some("helper") {
            let helper = fs::read_to_string(asking.directory.join("helper")).expect("the helper");
            let stat = format!("/proc/{helper}/stat");
            until("the helper ends with its group", || {
                fs::read_to_string(&stat).map_or(true, |stat| {
                    let state = stat.rsplit_once(')').map(|(_, rest)| rest.trim_start());
                    state.is_some_and(|state| state.starts_with('Z'))
                })
            });
        }
    }
}

/// `live_states` reads the live `/proc` and lists the PID and state of each process of the group
/// `pgid` whose state is neither `Z` nor `X`.
fn live_states(pgid: u32) -> Vec<(u32, char)> {
    let mut states = Vec::new();
    for entry in fs::read_dir("/proc")
        .expect("the process table lists")
        .flatten()
    {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some((_, rest)) = stat.rsplit_once(')') else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let state = fields.first().and_then(|state| state.chars().next());
        let group = fields.get(2).and_then(|group| group.parse::<u32>().ok());
        if let (Some(state), Some(group)) = (state, group)
            && group == pgid
            && state != 'Z'
            && state != 'X'
        {
            states.push((pid, state));
        }
    }
    states
}

#[allow(clippy::too_many_arguments)]
fn agreed<C: Clocks>(
    row: &Object,
    name: &str,
    lane: &Lane<'_, C>,
    place: &Place,
    table: bool,
    pid: u32,
    returned: Value,
    mut entry: Object,
) {
    if let Some(requested) = entry.get("close_requested") {
        assert!(
            matches!(requested, Value::Float(_)),
            "{name}: {requested:?}"
        );
        entry.insert("close_requested", string("<monotonic>"));
    }
    if let Some(killed) = entry.get("killed") {
        let killed = stable(killed);
        entry.insert("killed", killed);
    }
    if let Some(Value::Array(events)) = entry.get("observed") {
        let events = events.iter().map(stable).collect();
        entry.insert("observed", Value::Array(events));
    }
    let held = lane
        .held()
        .iter()
        .map(|(group, custody)| {
            let group = Value::Integer(crate::json::Integer::from(u64::from(*group)));
            Value::Array(vec![group, Value::String(custody.clone())])
        })
        .collect();
    let first = lane
        .first_failure()
        .cloned()
        .map_or(Value::Null, Value::String);
    let asked = fs::read_to_string(place.scratch.0.join("controller/asked"))
        .map_or(Value::Null, |asked| string(&asked));
    let pid = if pid == 0 {
        String::new()
    } else {
        pid.to_string()
    };
    let scratch = place.scratch.0.display().to_string();
    let mut ours = markers(&place.custody, &pid);
    let mut script = member(row, "markers").clone();
    if table {
        ours = custody_alone(&ours);
        script = custody_alone(&script);
    }
    let compared = [
        ("returned", returned, member(row, "returned").clone()),
        ("entry", Value::Object(entry), member(row, "entry").clone()),
        ("first_failure", first, member(row, "first_failure").clone()),
        ("held", Value::Array(held), member(row, "held").clone()),
        ("markers", ours, script),
        ("asked", asked, member(row, "asked").clone()),
    ];
    for (what, ours, script) in compared {
        let ours = masked(&ours, &pid, &scratch);
        assert!(
            agrees(&ours, &script),
            "{name}: the {what} differ\nours:   {}\nscript: {}",
            json::line(&ours),
            json::line(&script)
        );
    }
}

fn closed<C: Clocks>(lane: &mut Lane<'_, C>, inputs: Inputs<'_>) -> Value {
    let child = inputs.child.expect("a case's child");
    if let Err(error) = lane.close(inputs.case, inputs.closing, child, inputs.entry) {
        panic!("the close ends: {error}");
    }
    Value::Null
}

fn contained<C: Clocks>(lane: &mut Lane<'_, C>, inputs: Inputs<'_>) -> Value {
    let child = inputs.child.expect("a case's child");
    if let Err(error) = lane.contain_or_hold(inputs.case, inputs.closing, child, inputs.entry) {
        panic!("the containment ends: {error}");
    }
    Value::Null
}

#[test]
fn every_recorded_close_sets_the_script_s_members_and_sentences() {
    for row in rows("close") {
        replay(&row, Gated::new, closed);
    }
}

/// In `nobody but the exited leader`, `contain_or_hold` finds the group empty and, in the rows that
/// name a controller, asks it; the hold returns at its group check. In `a member runs past the
/// proof`, a written table shows a member that still runs, on a clock that passes the stop proof's
/// limit.
#[test]
fn every_recorded_containment_sets_the_script_s_members_and_sentences() {
    for row in rows("contain_or_hold") {
        if member(&row, "patched") == &Value::Array(Vec::new()) {
            replay(&row, Gated::new, contained);
        } else {
            replay(&row, |_| Fast::default(), contained);
        }
    }
}

fn state(pid: u32) -> String {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).expect("the record reads");
    let (_, rest) = stat.rsplit_once(')').expect("the record names its command");
    rest.split_whitespace().next().expect("a state").to_owned()
}

/// The control arm's `exit-0` leaves an empty group, so `survivors` preserves the entry.
#[test]
fn the_census_of_an_exited_leader_s_group_reads_it_behind_a_proved_stop() {
    let place = Place::new("close-census");
    let interrupt = Interrupt::new();
    let kept = started(&place, "fork-exit");
    let member: u32 = fs::read_to_string(kept.directory.join("member"))
        .expect("the member's pid")
        .parse()
        .expect("a pid");
    until("the member sleeps", || state(member) == "S");
    let armed = std::cell::Cell::new(false);
    let mut clocks = Hooked::new();
    clocks.on_read = Box::new(|_| {
        if armed.replace(false) {
            until(
                "the member stops ahead of the proof's first reading",
                || state(member) == "T",
            );
        }
    });
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new(&host, role("owner", "{}"), &interrupt, clocks).expect("a lane");
    let mut entry = crate::hardware_run::lane::tests::entry();
    armed.set(true);
    assert!(
        lane.survivors(&kept.child, &mut entry)
            .expect("the census reads")
    );
    assert!(!armed.get(), "the proof read the clock");
    assert_eq!(state(member), "T", "the member stopped ahead of the read");
    let left = string("left running after the case exited");
    assert_eq!(entry.get("descendants"), Some(&left));
    assert_eq!(entry.get("stopped"), None);
    let place = Place::new("close-census-empty");
    let kept = started(&place, "exit-0");
    let mut entry = crate::hardware_run::lane::tests::entry();
    assert!(
        !lane
            .survivors(&kept.child, &mut entry)
            .expect("the census reads")
    );
    assert_eq!(
        entry,
        crate::hardware_run::lane::tests::entry(),
        "an empty group's entry"
    );
    let place = Place::new("close-census-running");
    let kept = started(&place, "exit-0");
    let pid = kept.child.id();
    record(&place.proc, pid, "Z", pid);
    record(&place.proc, OUTSIDE, "R", pid);
    let host = place.host(OsStr::new(""));
    let role = role("owner", "{}");
    let mut lane =
        Lane::new_over(&host, &place.proc, role, &interrupt, Fast::default()).expect("a lane");
    let mut entry = crate::hardware_run::lane::tests::entry();
    assert!(
        lane.survivors(&kept.child, &mut entry)
            .expect("the census reads"),
        "a member that runs past the proof counts as left"
    );
    assert_eq!(entry.get("descendants"), Some(&left));
    let place = Place::new("close-census-leaves");
    let kept = started(&place, "exit-0");
    let pid = kept.child.id();
    record(&place.proc, pid, "Z", pid);
    record(&place.proc, OUTSIDE, "R", pid);
    let mut clocks = Hooked::new();
    clocks.sleeps = false;
    let leaving = place.proc.join(OUTSIDE.to_string());
    clocks.on_sleep = Box::new(move |slept| {
        if slept == 0 {
            fs::remove_dir_all(&leaving).expect("the member leaves the table");
        }
    });
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new_over(
        &host,
        &place.proc,
        crate::hardware_run::lane::tests::role("owner", "{}"),
        &interrupt,
        clocks,
    )
    .expect("a lane");
    let mut entry = crate::hardware_run::lane::tests::entry();
    assert!(
        !lane
            .survivors(&kept.child, &mut entry)
            .expect("the census reads"),
        "the group is read behind the proof, which the member left during"
    );
    assert_eq!(lane.clocks.slept, 1, "the proof walked the table twice");
}

#[test]
fn an_acknowledged_kill_waits_to_its_bound_and_leaves_the_group_to_the_ending_step() {
    let place = Place::new("close-killed-bound");
    let kept = started(&place, "wait");
    let pid = kept.child.id();
    record(&place.proc, pid, "T", pid);
    record(&place.proc, OUTSIDE, "T", pid);
    let asking = asking(&place.scratch.0, "ack", 100_000.0);
    let declared = r#"{"grace": 5, "closes_on_sigterm": false, "restoration": null}"#;
    let Value::Object(declared) = json::parse(declared).expect("JSON") else {
        panic!("an object");
    };
    let closing = Closing::new(&declared, Some(asking.controller.clone())).expect("admitted");
    let interrupt = Interrupt::new();
    let host = place.host(OsStr::new(""));
    let role = role("owner", "{}");
    let clocks = Fast {
        watched: Some(asking.directory.join("pid")),
        leader: Some(pid),
        ..Fast::default()
    };
    let mut lane = Lane::new_over(&host, &place.proc, role, &interrupt, clocks).expect("a lane");
    let mut entry = crate::hardware_run::lane::tests::entry();
    let case = crate::hardware_run::lane::tests::case("30");
    lane.contain_or_hold(&case, &closing, &kept.child, &mut entry)
        .expect("the containment ends");
    assert_eq!(
        lane.clocks.behind_kill, 9,
        "the wait behind the kill sleeps between its ten readings"
    );
    assert_eq!(
        lane.clocks.killed_first,
        Some(true),
        "the SIGKILL ended the leader ahead of the wait's first sleep"
    );
    let Some(Value::Object(containment)) = entry.get("containment") else {
        panic!("the containment is recorded");
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(true)));
    assert!(lane.held().is_empty(), "the wait holds nothing");
    until("the killed leader ends", || {
        held(pid).is_ok_and(|state| state == Held::Ended(-libc::SIGKILL))
    });
}

#[test]
fn a_close_declaration_out_of_its_bounds_is_refused() {
    let refused = |declared: &str| {
        let Value::Object(declared) = json::parse(declared).expect("JSON") else {
            panic!("an object");
        };
        match Closing::new(&declared, None) {
            Err(crate::hardware_run::Error::Refused { reason, .. }) => reason.to_string(),
            other => panic!("{declared:?}: {other:?}"),
        }
    };
    let grace = "x's grace is no count of seconds above 0";
    for value in ["0", "-1", "\"5\"", "true", "1e300", "1e19"] {
        let declared = format!(
            r#"{{"id": "x", "grace": {value}, "closes_on_sigterm": true, "restoration": 1}}"#
        );
        assert_eq!(refused(&declared), grace, "{value}");
    }
    let declared = r#"{"id": "x", "grace": 1, "closes_on_sigterm": 1, "restoration": 1}"#;
    assert_eq!(refused(declared), "x's closes_on_sigterm is no boolean");
    let declared = r#"{"id": "x", "grace": 1, "closes_on_sigterm": false}"#;
    assert_eq!(refused(declared), "x names no restoration");
}

#[test]
fn a_grace_past_the_clock_s_range_at_the_close_is_an_error() {
    let now = 7_000_000_000;
    assert_eq!(
        super::cutoff(now, Duration::from_secs(5)).ok(),
        Some(12_000_000_000)
    );
    let failed = super::cutoff(now, Duration::from_secs(u64::MAX / 1_000_000_000));
    assert!(
        matches!(&failed, Err(Error::Process(error)) if error.kind() == std::io::ErrorKind::InvalidInput),
        "{failed:?}"
    );
    let place = Place::new("close-grace-range");
    let interrupt = Interrupt::new();
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new(&host, role("owner", "{}"), &interrupt, System).expect("a lane");
    let mut entry = crate::hardware_run::lane::tests::entry();
    let guarded = supervised(&mut lane, &place, "ignore-term", "0.3", &mut entry);
    let mut guarded = guarded;
    let pid = guarded.0.pid();
    entry.insert("ready", Value::Null);
    let mut closing = closes("5");
    closing.grace = Duration::MAX;
    let case = crate::hardware_run::lane::tests::case("0.3");
    let failed = lane.finish(&case, &closing, &mut guarded.0, &mut entry);
    assert!(
        matches!(&failed, Err(Error::Process(error)) if error.kind() == std::io::ErrorKind::InvalidInput),
        "{failed:?}"
    );
    assert_eq!(entry.get("grace"), None);
    assert!(entry.get("close_requested").is_some());
    assert!(
        lane.held().iter().any(|(group, _)| *group == pid),
        "the ending step held the group"
    );
}

pub(crate) fn supervised<C: Clocks>(
    lane: &mut Lane<'_, C>,
    place: &Place,
    mode: &str,
    deadline: &str,
    entry: &mut Object,
) -> Guarded {
    let role = supervisable(place, mode);
    let start = Start {
        argv: &role.argv,
        environ: &role.environ,
        cwd: Some(&place.scratch.0),
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let case = crate::hardware_run::lane::tests::case(deadline);
    let supervised = match lane.supervise(&case, entry, &start) {
        Ok(supervised) => supervised,
        Err(error) => panic!("the case starts: {error}"),
    };
    let ran = role.directory.join("ran");
    let guarded = Guarded::new(supervised, Some(role));
    until("the role ran", || ran.exists());
    guarded
}

fn closes(grace: &str) -> Closing {
    let declared =
        format!(r#"{{"grace": {grace}, "closes_on_sigterm": true, "restoration": null}}"#);
    let Value::Object(declared) = json::parse(&declared).expect("JSON") else {
        panic!("an object");
    };
    Closing::new(&declared, None).expect("admitted")
}

#[test]
fn a_close_that_fails_still_runs_the_ending_step_and_returns_its_own_error() {
    let place = Place::new("close-fails");
    let interrupt = Interrupt::new();
    let fails = std::cell::Cell::new(false);
    let clocks = Failing(Box::new(|| fails.replace(false)));
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new(&host, role("owner", "{}"), &interrupt, clocks).expect("a lane");
    let mut entry = crate::hardware_run::lane::tests::entry();
    let mut guarded = supervised(&mut lane, &place, "wait", "0.3", &mut entry);
    let pid = guarded.0.pid();
    entry.insert("ready", Value::Null);
    let case = crate::hardware_run::lane::tests::case("0.3");
    let other = Place::new("close-foreign");
    let other_host = other.host(OsStr::new(""));
    let mut foreign =
        Lane::new(&other_host, role("owner", "{}"), &interrupt, System).expect("a lane");
    foreign.running = Some(pid);
    let before = entry.clone();
    until("the role sleeps", || state(pid) == "S");
    let refused = foreign.finish(&case, &closes("5"), &mut guarded.0, &mut entry);
    assert!(
        matches!(&refused, Err(Error::Refused { .. })),
        "{refused:?}"
    );
    assert_eq!(
        entry, before,
        "an open case of another lane is refused ahead of any step"
    );
    assert_eq!(state(pid), "S", "no signal reached the open case");
    fails.set(true);
    let failed = lane.finish(&case, &closes("5"), &mut guarded.0, &mut entry);
    assert!(matches!(&failed, Err(Error::Clock(_))), "{failed:?}");
    assert_eq!(entry.get("close_requested"), None);
    assert!(
        entry.get("seconds").is_some(),
        "the ending step's reading succeeded behind the close's failed one"
    );
    let custody = format!("held: process group {pid} stopped until an operator contains it");
    assert_eq!(lane.held(), [(pid, Text::from(custody.as_str()))]);
    assert_eq!(state(pid), "T", "the ending step stopped the group");
    let again = lane.finish(&case, &closes("5"), &mut guarded.0, &mut entry);
    assert!(matches!(&again, Err(Error::Refused { .. })), "{again:?}");
    lane.running = Some(pid);
    let before = entry.clone();
    let spent = lane.finish(&case, &closes("5"), &mut guarded.0, &mut entry);
    assert!(matches!(&spent, Err(Error::Refused { .. })), "{spent:?}");
    assert_eq!(entry, before, "a spent case is refused ahead of any step");
    lane.running = None;
}

#[test]
fn a_supervision_that_ended_by_an_error_goes_to_the_ending_step_alone() {
    let place = Place::new("close-errored");
    let interrupt = Interrupt::new();
    let fails = std::cell::Cell::new(true);
    let clocks = Failing(Box::new(|| fails.replace(false)));
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new(&host, role("owner", "{}"), &interrupt, clocks).expect("a lane");
    let mut entry = crate::hardware_run::lane::tests::entry();
    let mut guarded = supervised(&mut lane, &place, "wait", "30", &mut entry);
    let pid = guarded.0.pid();
    assert!(matches!(guarded.0.ended(), Err(Error::Clock(_))));
    let case = crate::hardware_run::lane::tests::case("30");
    let finished = lane.finish(&case, &closes("5"), &mut guarded.0, &mut entry);
    assert!(matches!(&finished, Ok(None)), "{finished:?}");
    assert!(matches!(guarded.0.ended(), Err(Error::Clock(_))));
    assert_eq!(entry.get("stop"), Some(&string("lane error")));
    assert_eq!(entry.get("grace"), None, "no close ran");
    assert!(lane.held().iter().any(|(group, _)| *group == pid));
    assert_eq!(state(pid), "T");
}

#[test]
fn the_close_s_wait_runs_to_its_grace_on_the_lane_s_clock() {
    for grace in [3_u32, 5] {
        let place = Place::new("close-grace");
        let kept = started(&place, "ignore-term");
        let pid = kept.child.id();
        record(&place.proc, pid, "T", pid);
        let interrupt = Interrupt::new();
        let host = place.host(OsStr::new(""));
        let role = role("owner", "{}");
        let mut lane =
            Lane::new_over(&host, &place.proc, role, &interrupt, Fast::default()).expect("a lane");
        let mut entry = crate::hardware_run::lane::tests::entry();
        entry.insert("ready", Value::Null);
        let case = crate::hardware_run::lane::tests::case("30");
        let closing = closes(&grace.to_string());
        lane.close(&case, &closing, &kept.child, &mut entry)
            .expect("the close ends");
        assert_eq!(entry.get("grace"), Some(&string("alive after grace")));
        assert_eq!(lane.clocks.slept, grace - 1, "grace {grace}");
    }
}

#[test]
fn the_comparator_takes_an_error_by_its_number_inside_the_script_s_frame() {
    let script = string("unavailable: [Errno 2] No such file or directory: '/x'");
    let ours = string("unavailable: No such file or directory (os error 2)");
    assert!(agrees(&ours, &script));
    let other = string("unavailable: Permission denied (os error 13)");
    assert!(!agrees(&other, &script), "another error number");
    assert!(!agrees(&string("unavailable: "), &script), "no error");
    let framed = string("under d ([Errno 17] File exists: 'd'), so go");
    let ours = string("under d (File exists (os error 17)), so go");
    assert!(agrees(&ours, &framed));
    let cut = string("under d (File exists (os error 17))");
    assert!(!agrees(&cut, &framed), "the frame's end is missing");
}

struct Panicking(std::cell::Cell<bool>);

impl Clocks for Panicking {
    fn monotonic_ns(&self) -> std::io::Result<u64> {
        assert!(!self.0.replace(false), "the armed clock panics");
        System.monotonic_ns()
    }

    fn wall(&self) -> f64 {
        System.wall()
    }

    fn sleep(&mut self, record: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        System.sleep(record, length)
    }
}

#[test]
fn a_step_that_panics_runs_the_ending_step_and_the_panic_resumes() {
    let place = Place::new("close-panics");
    let interrupt = Interrupt::new();
    let host = place.host(OsStr::new(""));
    let clocks = Panicking(std::cell::Cell::new(false));
    let mut lane = Lane::new(&host, role("owner", "{}"), &interrupt, clocks).expect("a lane");
    let mut entry = crate::hardware_run::lane::tests::entry();
    let mut guarded = supervised(&mut lane, &place, "wait", "0.3", &mut entry);
    let pid = guarded.0.pid();
    until("the supervision stops the case", || {
        guarded.0.ended().is_ok()
    });
    entry.insert("ready", Value::Null);
    let case = crate::hardware_run::lane::tests::case("0.3");
    lane.clocks.0.set(true);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        lane.finish(&case, &closes("5"), &mut guarded.0, &mut entry)
    }));
    assert!(unwound.is_err(), "the step's panic resumes");
    assert_eq!(entry.get("close_requested"), None);
    assert!(entry.get("seconds").is_some(), "the ending step ran");
    assert!(lane.held().iter().any(|(group, _)| *group == pid));
    assert_eq!(state(pid), "T", "the ending step stopped the group");
    let again = lane.finish(&case, &closes("5"), &mut guarded.0, &mut entry);
    assert!(matches!(&again, Err(Error::Refused { .. })), "{again:?}");
}

struct Tripped<'t> {
    trips: Box<dyn Fn() -> bool + 't>,
    tripped: std::cell::Cell<bool>,
}

impl Clocks for Tripped<'_> {
    fn monotonic_ns(&self) -> std::io::Result<u64> {
        if !self.tripped.get() && (self.trips)() {
            self.tripped.set(true);
            panic!("the clock trips");
        }
        System.monotonic_ns()
    }

    fn wall(&self) -> f64 {
        System.wall()
    }

    fn sleep(&mut self, record: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        System.sleep(record, length)
    }
}

#[test]
fn a_second_finish_behind_a_panic_of_the_ending_step_runs_the_ending_step_alone() {
    let place = Place::new("close-twice");
    let asking = asking(&place.scratch.0, "other", 30.0);
    let declared = r#"{"grace": 5, "closes_on_sigterm": false, "restoration": null}"#;
    let Value::Object(declared) = json::parse(declared).expect("JSON") else {
        panic!("an object");
    };
    let closing = Closing::new(&declared, Some(asking.controller.clone())).expect("admitted");
    let custody = place.custody.clone();
    let held_marker = move || {
        let entries = fs::read_dir(&custody).into_iter().flatten().flatten();
        entries
            .map(|entry| fs::read_to_string(entry.path()).unwrap_or_default())
            .any(|marker| marker.contains("held: process group"))
    };
    let clocks = Tripped {
        trips: Box::new(held_marker),
        tripped: std::cell::Cell::new(false),
    };
    let interrupt = Interrupt::new();
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new(&host, role("owner", "{}"), &interrupt, clocks).expect("a lane");
    let mut entry = crate::hardware_run::lane::tests::entry();
    let mut guarded = supervised(&mut lane, &place, "wait", "0.3", &mut entry);
    let pid = guarded.0.pid();
    until("the supervision stops the case", || {
        guarded.0.ended().is_ok()
    });
    let case = crate::hardware_run::lane::tests::case("0.3");
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        lane.finish(&case, &closing, &mut guarded.0, &mut entry)
    }));
    assert!(
        unwound.is_err(),
        "the ending step's panic passes through finish"
    );
    assert_eq!(
        entry.get("seconds"),
        None,
        "the ending step panicked at its first reading"
    );
    assert_eq!(lane.held().len(), 1);
    let again = lane.finish(&case, &closing, &mut guarded.0, &mut entry);
    assert!(matches!(&again, Ok(None)), "{again:?}");
    assert!(
        entry.get("seconds").is_some(),
        "the second call ran the ending step"
    );
    assert_eq!(lane.held().len(), 1, "one held row");
    assert!(lane.held().iter().any(|(group, _)| *group == pid));
    let asked = fs::read_to_string(asking.directory.join("asked")).expect("asked");
    assert_eq!(
        asked.matches("contain\n").count(),
        1,
        "the controller was asked once"
    );
    assert_eq!(state(pid), "T");
}
