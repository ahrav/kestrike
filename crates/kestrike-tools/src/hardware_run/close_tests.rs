//! Each run has its own case and controller start tokens, custody directory and clock. The case
//! role installs its SIGTERM disposition before publishing readiness.
//!
//! The hardware lane script produced the rows in `close_recorded.json` at the commit and the blobs
//! named in the fixture's head. The head's `in_source` member names each expected value these
//! cases state themselves. When replay behavior intentionally differs from a recorded script rule,
//! maintainers remove the rows governed by that rule, identify each removed row and the reason for
//! removal, and set `Family.rows` to the remaining row count; or they keep a row, name the
//! difference under `in_source`, and have the case state each member that differs and compare
//! every other member with the row. The cases also state the device marker of a case that
//! outlives its grace, or ends inside it with no clean close and no acknowledged containment,
//! and the row the lane holds for that marker: neither is a member of a recorded row, so
//! `in_source` names neither.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::*;
use crate::hardware_host::{CustodyError, StopError, group_alive, group_running, held_custody};
use crate::hardware_run::ask;
use crate::hardware_run::lane::tests::{BOOT, Place, entry, role};
use crate::hardware_run::recorded::{Family, SCRIPTS, admitted};
use crate::hardware_run::supervise::NOTICE_END;
use crate::hardware_run::{Ended, Start};
use crate::host_stop::{Interrupted, Signal};
use crate::json;
use crate::process::Interrupt;
use crate::restart::{Start as Token, started_again};
use crate::shell;

const KEY: &str = "KESTRIKE_CLOSE_START";
const ROLE: &str = "hardware_run::close::tests::child_role";
const OUTER: &str = "KESTRIKE_CLOSE_ROWS";
const LIMIT: Duration = Duration::from_secs(15);
const CLOSE_NS: u64 = 1_570_000_000;

/// The sentence a ready case that outlived its grace behind SIGTERM leaves in its entry as
/// `device_stop` and behind its custody text, up to what it names of the port.
const UNPROVEN: &str = "the stop of the case's device functions is unproven: the ready case outlived its grace behind SIGTERM; ";

/// The sentence of the device marker of a ready case that ended inside its grace with no clean
/// close, for an entry that names no mappings file.
const UNCLEAN: &str = "the stop of the case's device functions is unproven: the ready case ended inside its grace behind SIGTERM with no clean close; no mappings file names its port";

/// What a row of a case that outlives its grace plants as its entry's `mappings`, where it plants
/// one, and the end of its sentence: the port by the mappings' `address` and the PCI functions by
/// their `functions`, `unnamed` for a null address, `unreadable` for functions that are no flat
/// array of texts, and no port for an entry whose `mappings` is null, as the lane's start writes
/// it for a case that names no mappings path, or absent.
fn outlives(name: &str) -> (Option<&'static str>, &'static str) {
    match name {
        "slow-mapped" => (
            Some(r#"{"address":"10.0.1.5","functions":["0000:00:06.0","0000:00:1f.0"]}"#),
            "port 10.0.1.5, PCI functions ['0000:00:06.0', '0000:00:1f.0']",
        ),
        "slow-unnamed" => (
            Some(r#"{"address":null,"functions":["0000:00:1f.0"]}"#),
            "port unnamed, PCI functions ['0000:00:1f.0']",
        ),
        "slow-malformed" => (
            Some(r#"{"address":"10.0.1.5","functions":[["0000:00:06.0"],"0000:00:1f.0"]}"#),
            "port 10.0.1.5, PCI functions unreadable",
        ),
        "slow-null" => (Some("null"), "no mappings file names its port"),
        "slow" => (None, "no mappings file names its port"),
        _ => (None, ""),
    }
}

/// The custody text of the marker `device-<episode>-<pgid>.json`, which holds the host for the
/// unproven device stop that `sentence` names.
fn device_custody(sentence: &str) -> String {
    format!("unknown: {sentence}; the host is left for an operator")
}

/// The bytes of the marker `device-e1-<pgid>.json` of the case `the::case` whose custody text is
/// `custody`, as text: these members and no other.
fn device_record(custody: &str) -> String {
    format!(
        "{{\"boot\": \"{BOOT}\", \"case\": \"the::case\", \"custody\": \"{custody}\", \
         \"episode\": \"e1\", \"pgid\": null, \"profile\": \"host-pair\", \"release\": \"the \
         case's device functions are shown stopped or the host is contained\", \"role\": \
         \"owner\"}}\n"
    )
}

/// The sentence that a close leaves as `device_stop` where the wait of its grace ended with the
/// error that prints as `error`, for an entry with no mappings.
fn grace_unknown(error: &str) -> String {
    format!(
        "the stop of the case's device functions is unproven: the outcome of the ready case's \
         grace behind SIGTERM is not known ({error}); no mappings file names its port"
    )
}

/// `device_marker` returns the bytes of the marker `device-e1-<pid>.json` as text, or none where
/// no entry of the custody directory has a name that starts with `device-`. It panics where
/// another entry of such a name stands.
fn device_marker(place: &Place, pid: u32) -> Option<String> {
    let mut devices = place.markers();
    devices.retain(|name| name.starts_with("device-"));
    match devices.as_slice() {
        [] => None,
        [name] if *name == format!("device-e1-{pid}.json") => {
            Some(fs::read_to_string(place.custody.join(name)).unwrap())
        }
        other => panic!("the custody directory holds the device markers {other:?}"),
    }
}

/// The families of the recorded document: a close row is the case's whole entry, and a controller
/// row is the exit status and the answer.
const FAMILIES: [Family; 2] = [
    Family {
        name: "close",
        rows: 18,
        outputs: &["id"],
    },
    Family {
        name: "ask",
        rows: 8,
        outputs: &["code", "answer"],
    },
];

fn rows(name: &str) -> Object {
    let document = admitted(
        include_str!("close_recorded.json"),
        "recorded",
        &SCRIPTS,
        &FAMILIES,
    );
    let mut document = document.unwrap_or_else(|refusal| panic!("close_recorded.json: {refusal}"));
    let Some(Value::Object(rows)) = document.remove(name) else {
        unreachable!()
    };
    rows
}

fn mode(token: &Token, name: &str) {
    fs::write(token.place().join("mode"), name).unwrap();
}

extern "C" fn clean(_: i32) {
    // SAFETY: `_exit` is async-signal-safe and takes only the exit status.
    unsafe { libc::_exit(0) }
}

extern "C" fn failed(_: i32) {
    // SAFETY: `_exit` is async-signal-safe and takes only the exit status.
    unsafe { libc::_exit(7) }
}

#[test]
fn child_role() {
    let parent = std::os::unix::process::parent_id();
    if let Some(member) = started_again("KESTRIKE_CLOSE_MEMBER") {
        // SAFETY: the kernel copies the initialized signal event and one-shot monotonic deadline.
        // Both refer only to this process. Its timer lasts until exit, including during SIGSTOP.
        unsafe {
            let mut event: libc::sigevent = std::mem::zeroed();
            event.sigev_notify = libc::SIGEV_SIGNAL;
            event.sigev_signo = libc::SIGKILL;
            let mut timer = std::ptr::null_mut();
            let mut deadline: libc::itimerspec = std::mem::zeroed();
            deadline.it_value.tv_sec = 90;
            assert_eq!(
                libc::timer_create(libc::CLOCK_MONOTONIC, &mut event, &mut timer),
                0
            );
            assert_eq!(
                libc::timer_settime(timer, 0, &deadline, std::ptr::null_mut()),
                0
            );
        }
        fs::write(member.join("armed"), "").unwrap();
        thread::sleep(Duration::from_secs(90));
        return;
    }
    let Some(root) = started_again(KEY) else {
        return;
    };
    let name = fs::read_to_string(root.join("mode")).unwrap();
    if let Some(name) = name.strip_prefix("controller-") {
        let request = std::env::var("REQUEST").unwrap();
        if let Value::Object(fields) = json::parse(&request).unwrap()
            && let Some(Value::Integer(id)) = fields.get("pid")
        {
            let pid = id.to_string().parse().unwrap();
            let all_stopped = || group_running(pid, Path::new("/proc")).unwrap().is_empty();
            if name == "fixture-ack" {
                until(|| status_of(pid) == 'T' && all_stopped());
            }
            if name == "clear" {
                assert_eq!(status_of(pid), 'T');
                let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
                assert_eq!(mask(&status, "ShdPnd:") & (1 << (libc::SIGTERM - 1)), 0);
            }
            assert!(all_stopped());
        }
        fs::write(root.join("request"), request).unwrap();
        let verb = std::env::var("VERB").unwrap();
        if let Some(peer) = name.strip_prefix("peer-") {
            assert_eq!(verb, name);
            assert_eq!(
                fs::read_to_string(root.join("request")).unwrap(),
                format!(r#"{{"peer": "{peer}"}}"#)
            );
            let bytes = fs::read(root.join("other")).unwrap();
            let request = Path::new(OsStr::from_bytes(&bytes)).join("request");
            until(|| request.exists());
            assert_eq!(std::env::var("CLOSE_PROBE").unwrap(), "inherited");
            assert_eq!(fs::read("inherited").unwrap(), b"caller");
        } else {
            assert_eq!(verb, "contain");
        }
        // SAFETY: getsid with zero reads this process's session ID.
        let sid = unsafe { libc::getsid(0) };
        assert_eq!(sid, i32::try_from(std::process::id()).unwrap());
        let mut output = fs::OpenOptions::new()
            .write(true)
            .open("/proc/self/fd/3")
            .unwrap();
        let (code, bytes): (_, &[u8]) = match name {
            "ack" | "clear" | "fixture-ack" => (0, b" contained the::case\n"),
            "wrong" => (0, b"contained other"),
            "near" => (0, b"contained the::case extra"),
            "peer-a" => (3, b"first"),
            "peer-b" => (4, b"second"),
            "drained" => {
                output.write_all(b"early").unwrap();
                drop(output);
                // SAFETY: the isolated controller owns the three output descriptors its launcher set.
                for fd in [1, 2, 3] {
                    assert_eq!(unsafe { libc::close(fd) }, 0);
                }
                fs::write(root.join("drained"), "").unwrap();
                thread::sleep(LIMIT);
                std::process::exit(0);
            }
            "refusal" | "signalled" => (7, b"contained the::case"),
            "bytes" => (0, b"x\xff"),
            "timeout" => {
                thread::sleep(LIMIT);
                (0, b"late")
            }
            "helper" | "answer-helper" => {
                let err = if name == "helper" {
                    io::stderr().as_fd().try_clone_to_owned().unwrap().into()
                } else {
                    Stdio::null()
                };
                let helper = Command::new("/bin/sh")
                    .args(["-c", "exec 3>&-; exec /bin/sleep 15"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(err)
                    .spawn()
                    .unwrap();
                leave_for_subreaper(helper, &root);
                (0, b"early")
            }
            _ => unreachable!(),
        };
        output.write_all(bytes).unwrap();
        if name == "signalled" {
            // SAFETY: raise targets this controller thread; SIGKILL terminates its process.
            unsafe { libc::raise(libc::SIGKILL) };
            unreachable!();
        }
        std::process::exit(code);
    }
    let kill = libc::SIGKILL as libc::c_ulong;
    let z = 0 as libc::c_ulong;
    // SAFETY: PR_SET_PDEATHSIG takes a signal number followed by three unused unsigned longs.
    assert_eq!(
        unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, kill, z, z, z) },
        0
    );
    assert_eq!(std::os::unix::process::parent_id(), parent);
    let handler = match name.as_str() {
        "clean" | "survivor" | "withheld" | "noticed-clean" => {
            clean as extern "C" fn(i32) as libc::sighandler_t
        }
        "failed" => failed as extern "C" fn(i32) as libc::sighandler_t,
        "slow" | "slow-mapped" | "slow-unnamed" | "slow-malformed" | "slow-null" | "noticed"
        | "noticed-failed" | "brief-member" | "deadline-clean" | "deadline-failed"
        | "deadline-gone" => libc::SIG_IGN,
        _ => libc::SIG_DFL,
    };
    if matches!(name.as_str(), "survivor" | "natural-survivor") {
        let argv = args();
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let member = Token::of(&mut cmd, "KESTRIKE_CLOSE_MEMBER");
        leave_for_subreaper(
            crate::process::blocked(|| cmd.spawn()).unwrap().unwrap(),
            &root,
        );
        until(|| member.place().join("armed").exists());
    }
    // SAFETY: `handler` is a disposition constant or an extern C handler that calls only `_exit`.
    assert_ne!(
        unsafe { libc::signal(libc::SIGTERM, handler) },
        libc::SIG_ERR
    );
    if name.starts_with("noticed") {
        println!("kestrike: the case's device may still reach memory; {NOTICE_END}");
    }
    if name != "unready" {
        println!("READY");
    }
    fs::write(root.join("armed"), "").unwrap();
    let leaves = match name.as_str() {
        "brief-member" | "deadline-clean" | "deadline-gone" => Some(0),
        "deadline-failed" | "noticed-failed" => Some(7),
        _ => None,
    };
    if let Some(code) = leaves {
        until(|| root.join("leave").exists());
        std::process::exit(code);
    }
    if name.starts_with("natural-") {
        std::process::exit(0);
    }
    thread::sleep(Duration::from_secs(60));
}

fn leave_for_subreaper(child: std::process::Child, root: &Path) {
    fs::write(root.join("member"), child.id().to_string()).unwrap();
}

fn until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < LIMIT, "child exceeded its window");
        thread::sleep(Duration::from_millis(2));
    }
}

fn args() -> Vec<OsString> {
    vec![
        std::env::current_exe().unwrap().into_os_string(),
        "--exact".into(),
        ROLE.into(),
        "--test-threads=1".into(),
        "--nocapture".into(),
    ]
}

fn controller(token: &Token, name: &str) -> Text {
    mode(token, &format!("controller-{name}"));
    if name == "missing" {
        return Text::from("/nonexistent-1826-controller");
    }
    let mut words = vec![
        Text::from("/bin/sh"),
        Text::from("-c"),
        Text::from(
            r#"export KESTRIKE_CLOSE_START="$1" VERB="$3" REQUEST="$4"; printf %s "$$" > "$1/controller"; exec "$2" --exact hardware_run::close::tests::child_role --test-threads=1 --nocapture 3>&1 >&2"#,
        ),
        Text::from("controller"),
        Text::from_os(token.place().as_os_str()),
    ];
    words.push(Text::from_os(std::env::current_exe().unwrap().as_os_str()));
    shell::join(&words)
}

fn pid_at(dir: &Path, name: &str) -> u32 {
    fs::read_to_string(dir.join(name)).unwrap().parse().unwrap()
}

fn mask(status: &str, field: &str) -> u64 {
    let bits = status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .unwrap();
    u64::from_str_radix(bits.trim(), 16).unwrap()
}

fn status_of(pid: u32) -> char {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .unwrap()
        .rsplit_once(") ")
        .unwrap()
        .1
        .chars()
        .next()
        .unwrap()
}

struct Clock<'a> {
    now: u64,
    pauses: Vec<Duration>,
    after_pause: Option<Box<dyn FnMut(u64) + 'a>>,
    /// Called with the reading ahead of each answer of `monotonic_ns`.
    before_read: Option<Box<dyn Fn(u64) + 'a>>,
    token: &'a Token,
    interrupt: &'a Interrupt,
    stop: bool,
    synthetic: bool,
    replying: &'a Token,
    after_request: std::cell::Cell<Option<u64>>,
    /// The count of readings that still answer ahead of the one reading that fails, or none where
    /// every reading answers.
    failing: std::cell::Cell<Option<u32>>,
    /// Whether the next sleep returns SIGINT in the place of its pause.
    interrupted: std::cell::Cell<bool>,
}

impl Clocks for Clock<'_> {
    fn monotonic_ns(&self) -> io::Result<u64> {
        match self.failing.get() {
            Some(0) => {
                self.failing.set(None);
                return Err(io::Error::other("clock unavailable"));
            }
            Some(answers) => self.failing.set(Some(answers - 1)),
            None => {}
        }
        if self.after_request.get().is_none() && self.replying.taken() {
            self.after_request.set(Some(self.now));
        }
        if let Some(read) = &self.before_read {
            read(self.now);
        }
        Ok(self.now)
    }
    fn wall(&self) -> f64 {
        0.0
    }
    fn sleep(&mut self, _: &mut Record<'_>, pause: Duration) -> Result<(), Interrupted> {
        if self.interrupted.replace(false) {
            return Err(Interrupted(Signal::Interrupt));
        }
        if self.stop {
            until(|| self.token.place().join("armed").exists());
            self.interrupt.record(libc::SIGTERM);
        }
        self.pauses.push(pause);
        self.now += u64::try_from(pause.as_nanos()).unwrap();
        if let Some(update) = self.after_pause.as_mut() {
            update(self.now);
        }
        thread::sleep(if self.synthetic {
            Duration::from_millis(1)
        } else {
            pause
        });
        Ok(())
    }
}

fn children() -> String {
    fs::read_to_string("/proc/thread-self/children").unwrap()
}

struct Cleanup {
    pid: libc::pid_t,
    record: File,
}

impl Cleanup {
    fn new(pid: u32) -> Self {
        let pid = i32::try_from(pid).unwrap();
        Self {
            pid,
            record: crate::process::tests::open_record(pid),
        }
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if crate::process::tests::released(&self.record) {
            return;
        }
        // SAFETY: this test is the sole waiter. Its open proc record still identifies the session
        // leader, whose positive PID is the group ID for the duration of the send.
        assert_eq!(unsafe { libc::killpg(self.pid, libc::SIGKILL) }, 0);
        reap(self.pid);
    }
}

fn reap(pid: i32) {
    assert!(pid > 1);
    until(|| {
        // SAFETY: the positive PID selects one child and a null status pointer discards the status.
        let result = unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
        assert!(result >= 0 || io::Error::last_os_error().kind() == io::ErrorKind::Interrupted);
        result == pid
    });
}

fn isolated(name: &str) -> bool {
    if started_again(OUTER).is_some() {
        let z: libc::c_ulong = 0;
        // SAFETY: PR_SET_CHILD_SUBREAPER takes an unsigned long flag and three unused unsigned longs.
        let set = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, z + 1, z, z, z) };
        assert_eq!(set, 0);
        return true;
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    let root = Token::new(KEY);
    fs::write(root.place().join("inherited"), b"caller").unwrap();
    command
        .env("CLOSE_PROBE", "inherited")
        .current_dir(root.place());
    crate::restart::rerun(command, module_path!(), name, OUTER);
    false
}

fn invoke(cmd: Text, seconds: f64, verb: &str) -> (Option<i32>, String) {
    ask(cmd, seconds, Text::from(verb), Object::new())
}

fn refused(cmd: Text, seconds: f64, verb: &str, reason: &str) {
    assert_eq!(
        invoke(cmd, seconds, verb),
        (None, format!("unavailable: {reason}"))
    );
}

#[test]
fn controller_answers_and_concurrent_requests() {
    if !isolated("controller_answers_and_concurrent_requests") {
        return;
    }
    let expected = rows("ask");
    let ran = std::sync::atomic::AtomicUsize::new(0);
    thread::scope(|scope| {
        for (name, value) in expected.iter() {
            let ran = &ran;
            scope.spawn(move || {
                let name = name.to_str().unwrap();
                let token = Token::new(KEY);
                let seconds = if name == "timeout" { 0.1 } else { 5.0 };
                let before = children();
                let (code, out) = invoke(controller(&token, name), seconds, "contain");
                assert_eq!(children(), before);
                let Value::Array(row) = value else {
                    unreachable!()
                };
                let code = code.map_or_else(|| "null".into(), |n| n.to_string());
                assert_eq!(code, json::line(&row[0]));
                let Value::String(want) = &row[1] else {
                    unreachable!()
                };
                assert_eq!(out, local_error_text(want.to_str().unwrap()));
                if !matches!(name, "timeout" | "missing") {
                    assert_eq!(fs::read(token.place().join("request")).unwrap(), b"{}");
                    assert_controller_reaped(&token);
                }
                ran.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            });
        }
    });
    assert_eq!(ran.into_inner(), 8, "each recorded controller row ran");
    let (a, b) = (Token::new(KEY), Token::new(KEY));
    thread::scope(|scope| {
        for (own, other, peer, code, reply) in
            [(&a, &b, "a", 3, "first"), (&b, &a, "b", 4, "second")]
        {
            scope.spawn(move || {
                fs::write(
                    own.place().join("other"),
                    other.place().as_os_str().as_bytes(),
                )
                .unwrap();
                let mode = format!("peer-{peer}");
                let mut request = Object::new();
                request.insert("peer", Value::String(Text::from(peer)));
                assert_eq!(
                    ask(controller(own, &mode), 10.0, Text::from(mode), request),
                    (Some(code), reply.into())
                );
                assert_controller_reaped(own);
            });
        }
    });
    thread::scope(|scope| {
        for (mode, expected) in [
            ("helper", (None, "no answer within 3.0 s")),
            ("answer-helper", (Some(0), "early")),
            ("drained", (None, "no answer within 3.0 s")),
        ] {
            let token = Token::new(KEY);
            scope.spawn(move || {
                let answer = invoke(controller(&token, mode), 3.0, "contain");
                assert_eq!((answer.0, answer.1.as_str()), expected);
                if mode == "drained" {
                    assert!(token.place().join("drained").exists());
                } else {
                    let member = pid_at(token.place(), "member");
                    until(|| matches!(held(member).unwrap(), Held::Ended(_)));
                    let status = held(member).unwrap();
                    reap(i32::try_from(member).unwrap());
                    assert_eq!(status, Held::Ended(-libc::SIGKILL));
                }
                assert_controller_reaped(&token);
            });
        }
    });
    let Value::String(bad) = json::parse(r#""\ud800""#).unwrap() else {
        unreachable!()
    };
    for (cmd, reason) in [
        (bad, "a controller word cannot be encoded"),
        ("foo\\".into(), "No escaped character"),
        ("'".into(), "No closing quotation"),
    ] {
        refused(cmd, 1.0, "contain", reason);
    }
    let no_words = "the controller command has no words";
    for blank in ["", " \t"] {
        refused(blank.into(), 1.0, "/bin/mkdir", no_words);
        assert!(!Path::new("{}").exists());
    }
    assert_eq!(invoke("/bin/mkdir".into(), 1.0, "positive").0, Some(0));
    assert!(Path::new("{}").is_dir());
    let token = Token::new(KEY);
    let cmd = controller(&token, "ack");
    let window_error = "the controller window must be finite and nonnegative";
    for window in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.5] {
        refused(cmd.clone(), window, "contain", window_error);
        assert!(!token.taken());
    }
    let other = Token::new(KEY);
    let before = children();
    assert_eq!(
        invoke(controller(&other, "ack"), 0.0, "contain"),
        (None, "no answer within 0.0 s".into())
    );
    assert_eq!(children(), before);
    let missing = io::Error::from_raw_os_error(libc::ENOENT).to_string();
    for seconds in [0.0, 3e6] {
        refused(controller(&other, "missing"), seconds, "contain", &missing);
    }
    use super::super::controller::poll_millis;
    let edge = f64::from(i32::MAX) / 1000.0;
    assert_eq!(poll_millis(edge).unwrap(), i32::MAX);
    assert!(poll_millis(edge + 0.0005).is_err());
    // SAFETY: this isolated process owns the SIGCHLD disposition and has reaped its children.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
    assert_ne!(previous, libc::SIG_ERR);
    let answer = invoke(cmd.clone(), 5.0, "contain");
    assert_eq!(answer.0, None);
    assert!(answer.1.contains("SIGCHLD"), "{answer:?}");
    assert!(!token.taken());
    // SAFETY: the preceding successful call returned the disposition of SIGCHLD in this process.
    assert_ne!(
        unsafe { libc::signal(libc::SIGCHLD, previous) },
        libc::SIG_ERR
    );
    assert_eq!(invoke(cmd, 5.0, "contain").0, Some(0));
    assert!(token.taken());
    assert_controller_reaped(&token);
    // SAFETY: this isolated caller owns the SIGXFSZ disposition through the controller probe.
    let old = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
    assert_ne!(old, libc::SIG_ERR);
    crate::process::blocked(|| {
        let parent = fs::read_to_string("/proc/thread-self/status").unwrap();
        let term = [libc::SIGINT, libc::SIGHUP, libc::SIGTERM]
            .iter()
            .fold(0, |bits, n| bits | 1 << (n - 1));
        let size = 1 << (libc::SIGXFSZ - 1);
        assert_eq!(mask(&parent, "SigBlk:") & term, term);
        assert_ne!(mask(&parent, "SigIgn:") & size, 0);
        let (code, child) = invoke("/bin/cat".into(), 5.0, "/proc/thread-self/status");
        assert_eq!(code, Some(1));
        assert_eq!(mask(&child, "SigBlk:") & term, 0);
        assert_eq!(mask(&child, "SigIgn:") & size, 0);
    })
    .unwrap();
    // SAFETY: `old` is the disposition returned by the successful call in this isolated process.
    assert_ne!(unsafe { libc::signal(libc::SIGXFSZ, old) }, libc::SIG_ERR);
}

#[test]
fn drained_pipes_leave_one_status_sample_at_expiry() {
    use super::super::controller::collect;
    use std::cell::Cell;
    if !isolated("drained_pipes_leave_one_status_sample_at_expiry") {
        return;
    }
    for ended in [true, false] {
        let mut child = Command::new("/usr/bin/head")
            .args(["-c", "32768", "/dev/zero"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let fd = child.stdout.as_ref().unwrap().as_raw_fd();
        // SAFETY: `fd` borrows the open pipe; F_SETPIPE_SZ takes its capacity in bytes.
        assert!(unsafe { libc::fcntl(fd, libc::F_SETPIPE_SZ, 32_768) } >= 32_768);
        until(|| held(child.id()).unwrap() == Held::Ended(0));
        let mut stderr = libc::pollfd {
            fd: child.stderr.as_ref().unwrap().as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: `stderr` is one writable poll entry borrowing the child's open pipe reader.
        assert_eq!(unsafe { libc::poll(&mut stderr, 1, 0) }, 1);
        assert_ne!(stderr.revents & libc::POLLHUP, 0);
        let awake = Cell::new(false);
        let credit = Cell::new(5);
        let observed = collect(
            &mut child,
            || f64::from(credit.replace(credit.get() - 1)) - 0.5,
            |pid| {
                if awake.get() && ended {
                    held(pid)
                } else {
                    Ok(Held::Running)
                }
            },
            |_| assert!(!awake.replace(true)),
        )
        .unwrap();
        assert!(observed == ended.then(|| (0, vec![0; 32_768])));
        for samples in [0, 1] {
            let credit = Cell::new(samples);
            let left = || f64::from(credit.replace(credit.get() - 1));
            let batch = collect(&mut child, left, held, |_| unreachable!()).unwrap();
            assert_eq!(batch, (samples == 1).then(|| (0, vec![])));
        }
        for errno in [libc::ECHILD, libc::EIO] {
            let read = |_| match errno {
                libc::ECHILD => Ok(Held::Gone),
                _ => Err(io::Error::from_raw_os_error(errno)),
            };
            let err = collect(&mut child, || 1.0, read, |_| unreachable!()).unwrap_err();
            assert_eq!(err.raw_os_error(), Some(errno));
        }
        let reaped = crate::process::exited_within(&mut child, LIMIT, None).unwrap();
        assert!(reaped.unwrap().success());
    }
}

#[test]
fn cleanup_errors_withhold_the_answer_and_preserve_wait_ownership() {
    use super::super::controller::{cleanup, kill_controller, reply};
    use std::os::unix::process::CommandExt;
    let mut child = Command::new("/bin/sleep")
        .arg("30")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let guard = Cleanup::new(pid);
    let reserved = children();
    assert_eq!(reserved.trim(), pid.to_string());
    let token = Token::new(KEY);
    refused(
        controller(&token, "ack"),
        3e6,
        "contain",
        "the controller window exceeds the poll limit",
    );
    assert_eq!(children(), reserved);
    let eio = || io::Error::from_raw_os_error(libc::EIO);
    let why = cleanup(
        &mut child,
        Ok(Held::Gone),
        |_| panic!("lost child signaled"),
        |_, _| panic!("lost child waited"),
    )
    .unwrap_err();
    assert_eq!(why, io::Error::from_raw_os_error(libc::ECHILD).to_string());
    assert_eq!(held(pid).unwrap(), Held::Running);
    let why = cleanup(
        &mut child,
        Ok(Held::Running),
        |_| Err("send failed".into()),
        |child, limit| {
            assert!(limit.is_zero());
            Ok(child.try_wait()?.is_some())
        },
    )
    .unwrap_err();
    assert_eq!(
        why,
        format!("send failed; controller {pid} is still unreaped")
    );
    let ack = || Ok(Some((0, b"contained the::case".to_vec())));
    assert_eq!(
        reply(ack(), || Err(why.clone()), 1.0),
        (None, format!("unavailable: {why}"))
    );
    for (wait, reason) in [
        (
            Ok(false),
            format!("controller {pid} still runs after SIGKILL"),
        ),
        (Err(eio()), format!("wait: {}", eio())),
    ] {
        let result = cleanup(
            &mut child,
            Ok(Held::Running),
            |_| Ok(()),
            |_, limit| {
                assert_eq!(limit, Duration::from_secs(10));
                wait
            },
        );
        assert_eq!(
            reply(ack(), || result, 1.0),
            (None, format!("unavailable: {reason}"))
        );
    }
    assert_eq!(
        reply(Err(eio()), || Ok(()), 1.0),
        (None, format!("unavailable: {}", eio()))
    );
    let lost = io::Error::from_raw_os_error(libc::ECHILD);
    let expected = (None, format!("unavailable: {lost}"));
    assert_eq!(
        reply(Err(lost), || panic!("probed a lost child"), 1.0),
        expected
    );
    let why = cleanup(&mut child, Err(eio()), kill_controller, |child, limit| {
        let result = crate::process::exited_within(child, limit, None)?.unwrap();
        assert_eq!(crate::process::exit_code(result), -libc::SIGKILL);
        Ok(true)
    })
    .unwrap_err();
    assert_eq!(why, eio().to_string());
    assert_eq!(held(pid).unwrap(), Held::Gone);
    drop(guard);
}

fn local_error_text(recorded: &str) -> String {
    recorded.replace(
        "[Errno 2] No such file or directory: '/nonexistent-1826-controller'",
        &io::Error::from_raw_os_error(libc::ENOENT).to_string(),
    )
}

fn assert_controller_reaped(token: &Token) {
    let pid = pid_at(token.place(), "controller");
    assert_eq!(held(pid).unwrap(), Held::Gone);
    assert!(
        fs::metadata(format!("/proc/{pid}")).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    );
}

#[test]
fn close_receipts_and_group_disposition() {
    if !isolated("close_receipts_and_group_disposition") {
        return;
    }
    let rows = rows("close");
    let mut covered = std::collections::BTreeSet::new();
    for (name, recorded, closes, answer) in [
        ("clean", "clean", true, "ack"),
        ("failed", "failed", true, "ack"),
        ("survivor", "survivor", true, "none"),
        ("brief-member", "survivor", true, "none"),
        ("slow", "slow", true, "wrong"),
        ("slow-mapped", "slow", true, "wrong"),
        ("slow-unnamed", "slow", true, "wrong"),
        ("slow-malformed", "slow", true, "wrong"),
        ("slow-null", "slow", true, "wrong"),
        ("deadline-clean", "clean", true, "ack"),
        ("deadline-failed", "failed", true, "ack"),
        ("deadline-gone", "clean", true, "ack"),
        ("wrong", "wrong", false, "wrong"),
        ("disabled", "disabled", false, "clear"),
        ("unready", "unready", true, "clear"),
        ("no-controller", "no-controller", false, "none"),
        ("not-stopped", "not-stopped", false, "ack"),
        ("nonzero", "nonzero", false, "refusal"),
        ("timeout", "timeout", false, "timeout"),
        ("delivered", "delivered", false, "timeout"),
        ("signalled", "signalled", false, "signalled"),
        ("missing", "missing", false, "missing"),
        ("withheld", "clean", true, "ack"),
        ("late-member", "disabled", false, "ack"),
        ("empty-controller", "empty-controller", false, ""),
        ("near", "near", false, "near"),
        ("blank", "no-controller", false, " "),
        ("natural-survivor", "natural-survivor", false, "ack"),
        ("natural-clean", "natural-clean", false, "ack"),
        ("short-stat", "disabled", false, "fixture-ack"),
        ("clock-error", "disabled", false, "ack"),
    ] {
        covered.insert(recorded);
        close_row(name, rows.get(recorded).unwrap(), closes, answer);
    }
    assert_eq!(covered.len(), 18, "each recorded close row ran");
}

fn rejects(
    entry: &mut Object,
    token: &Token,
    reason: &str,
    run: impl FnOnce(&mut Object) -> Result<(), Error>,
) {
    let before = entry.clone();
    let Err(Error::Refused { reason: actual, .. }) = run(entry) else {
        panic!("expected {reason}")
    };
    assert!(actual.to_string().contains(reason), "{actual}");
    assert_eq!(*entry, before);
    assert!(!token.taken());
}

fn close_row(name: &str, row: &Value, closes: bool, answer: &str) {
    let place = Place::new("case-close");
    let token = Token::new(KEY);
    mode(&token, name);
    let mut entry = entry();
    let expires = name.starts_with("slow") || name.starts_with("deadline-");
    let grace = if expires { 0.125 } else { 5.0 };
    let mut manifest = entry.clone();
    manifest.insert("deadline", Value::Float(120.0));
    manifest.insert("closes_on_sigterm", Value::Bool(closes));
    manifest.insert("grace", Value::Float(grace));
    manifest.insert("restoration", json::parse(r#"["repair",null]"#).unwrap());
    let case = Case::new(&manifest).unwrap();
    assert_eq!(case.grace, grace);
    if let (Some(mappings), _) = outlives(name) {
        entry.insert("mappings", json::parse(mappings).unwrap());
    }
    let synthetic = matches!(
        name,
        "not-stopped" | "late-member" | "short-stat" | "brief-member"
    );
    let replying = Token::new(KEY);
    let interrupt = Interrupt::new();
    let clocks = Clock {
        now: 1_000_000_000,
        pauses: Vec::new(),
        after_pause: None,
        before_read: None,
        token: &token,
        interrupt: &interrupt,
        stop: name != "withheld" && !name.starts_with("natural-"),
        synthetic: name == "not-stopped",
        replying: &replying,
        after_request: std::cell::Cell::new(None),
        failing: std::cell::Cell::new((name == "clock-error").then_some(0)),
        interrupted: std::cell::Cell::new(false),
    };
    let configured_role = role(
        "owner",
        match name {
            "unready" => r#"{"ready":"READY","closing":"CLOSED"}"#,
            "withheld" => r#"{"ready":"READY","kill":0}"#,
            _ => r#"{"ready":"READY"}"#,
        },
    );
    let proc = if synthetic {
        place.proc.as_path()
    } else {
        Path::new("/proc")
    };
    let mut lane = Lane::new_over(
        &place.host(OsStr::new("")),
        proc,
        configured_role,
        &interrupt,
        clocks,
    )
    .unwrap();
    let start = Start {
        argv: &args(),
        environ: &vec![(KEY.into(), token.place().into())],
        cwd: None,
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    if name == "unready" {
        entry.insert("ready", Value::Null);
        let refused = lane.supervise(&case, &mut entry, &start).unwrap_err();
        assert!(refused.to_string().contains("already holds readiness"));
        assert!(!token.taken());
        let sentinel = place
            .custody
            .join(format!("starting-{}.json", std::process::id()));
        assert!(fs::symlink_metadata(sentinel).is_err_and(|e| e.kind() == io::ErrorKind::NotFound));
        entry.remove("ready");
    }
    let mut handle = lane.supervise(&case, &mut entry, &start).unwrap();
    let pid = handle.pid();
    let cleanup = Cleanup::new(pid);
    let stop = entry.get("stop").cloned();
    if name == "clock-error" {
        assert!(matches!(handle.ended(), Err(Error::Clock(_))));
        let cmd = controller(&replying, "ack");
        until(|| token.place().join("armed").exists());
        for method in [Lane::close, Lane::contain_or_hold] {
            rejects(&mut entry, &replying, "requires", |e| {
                method(&mut lane, &case, e, &handle, Some(&cmd), 5.0)
            });
            assert!(!matches!(status_of(pid), 'T' | 'Z'));
        }
        lane.end(&mut handle, &mut entry).unwrap();
        assert_eq!(status_of(pid), 'T');
        assert_eq!(lane.held()[0].0, pid);
        let record = fs::read_to_string(place.custody.join(format!("{pid}.json"))).unwrap();
        let Value::Object(marker) = json::parse(&record).unwrap() else {
            unreachable!()
        };
        assert_eq!(marker.get("custody"), entry.get("custody"));
        for method in [Lane::close, Lane::contain_or_hold] {
            rejects(&mut entry, &replying, "not an open case", |e| {
                method(&mut lane, &case, e, &handle, Some(&cmd), 5.0)
            });
        }
        assert_eq!(device_marker(&place, pid), None, "{name}");
        return;
    }
    if name.starts_with("natural-") {
        assert_eq!(
            handle.ended().unwrap(),
            &Ended::Exited {
                status: 0,
                descendants: name == "natural-survivor"
            }
        );
    } else if name == "withheld" {
        assert_eq!(handle.ended().unwrap(), &Ended::Kill);
        assert_eq!(stop, None);
    } else {
        assert!(matches!(handle.ended(), Ok(Ended::Stopped(_))));
    }
    if name == "short-stat" {
        let dir = proc.join(pid.to_string());
        fs::create_dir(&dir).unwrap();
        let record = dir.join("stat");
        fs::create_dir(&record).unwrap();
        // A directory at the record's name fails the record's read with `EISDIR`, which is no
        // absence, so the walk of the stop proof gives no list and names the record.
        let unread = group_running(pid, proc);
        assert!(
            matches!(&unread, Err(CustodyError::Unread(path, error))
                if *path == record && error.raw_os_error() == Some(libc::EISDIR)),
            "{unread:?}"
        );
        fs::remove_dir(&record).unwrap();
        fs::write(&record, format!("{pid} (case) T")).unwrap();
        let leader = Leader::new(handle.child(lane.id).unwrap()).unwrap();
        assert!(!group_alive(&leader, proc).unwrap());
    } else if synthetic {
        if name == "late-member" {
            std::os::unix::fs::symlink(format!("/proc/{pid}"), proc.join(pid.to_string())).unwrap();
        }
        let (member, state) = match name {
            "not-stopped" => (pid, "R"),
            "brief-member" => (pid + 1, "T"),
            _ => (pid + 1, "Z"),
        };
        let dir = proc.join(member.to_string());
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("stat"),
            format!("{member} (case) {state} 1 {pid} {}", "0 ".repeat(17)),
        )
        .unwrap();
        if name == "brief-member" {
            let leave = token.place().join("leave");
            lane.clocks.after_pause = Some(Box::new(move |now| {
                if now >= CLOSE_NS + 2_000_000 && !leave.exists() {
                    fs::write(&leave, "").unwrap();
                    until(|| held(pid).unwrap() == Held::Ended(0));
                }
                if now >= CLOSE_NS + 20_000_000 && dir.exists() {
                    fs::remove_dir_all(&dir).unwrap();
                }
            }));
        }
    }
    if name.starts_with("deadline-") {
        // The leader runs at every sample of its grace and ends at the reading that finds the
        // grace spent, behind the last of those samples: only an observation behind that reading
        // sees the exit. A close that reports from the sample ahead of it writes `alive after
        // grace` and `device_stop`, and asks the controller to contain the case that exited 0.
        // A last observation that took any exit for a clean close would leave the case that
        // exited 7 uncontained. In the row `deadline-gone` the leader is also reaped at that
        // reading, so the last observation fails.
        let leave = token.place().join("leave");
        let reaped = name == "deadline-gone";
        lane.clocks.before_read = Some(Box::new(move |now| {
            if now >= CLOSE_NS + 125_000_000 && !leave.exists() {
                fs::write(&leave, "").unwrap();
                until(|| matches!(held(pid).unwrap(), Held::Ended(_)));
                if reaped {
                    reap(i32::try_from(pid).unwrap());
                }
            }
        }));
    }
    let cmd = match answer {
        "none" => None,
        "" | " " => Some(Text::from(answer)),
        _ => Some(controller(&replying, answer)),
    };
    let seconds = if name == "timeout" { 0.1 } else { 5.0 };
    lane.clocks.now = CLOSE_NS;
    lane.clocks.pauses.clear();
    assert_eq!(entry.get("ready").is_some(), name != "unready");
    if name == "disabled" {
        let before = entry.clone();
        let mut other = case.clone();
        other.id = Text::from("other");
        let mut other_entry = before.clone();
        other_entry.insert("id", Value::String(other.id.clone()));
        for (candidate, mut receipt) in [(&other, before.clone()), (&case, other_entry)] {
            rejects(&mut receipt, &replying, "another supervision", |e| {
                lane.close(candidate, e, &handle, cmd.as_ref(), seconds)
            });
            assert!(!matches!(status_of(pid), 'T' | 'Z'));
        }
        let foreign = Place::new("foreign-close");
        let mut foreign_lane = Lane::new_over(
            &foreign.host(OsStr::new("")),
            Path::new("/proc"),
            role("owner", "{}"),
            &interrupt,
            crate::hardware_host::System,
        )
        .unwrap();
        for method in [Lane::close, Lane::contain_or_hold] {
            rejects(&mut entry, &replying, "not an open case", |e| {
                method(&mut foreign_lane, &case, e, &handle, cmd.as_ref(), seconds)
            });
        }
    }
    let caller_children = children();
    if name == "natural-survivor" {
        rejects(&mut entry, &replying, "close requires", |e| {
            lane.close(&case, e, &handle, cmd.as_ref(), seconds)
        });
        let member = pid_at(token.place(), "member");
        thread::scope(|scope| {
            scope.spawn(move || {
                until(|| matches!(held(member), Ok(Held::Ended(_))));
                let status = held(member).unwrap();
                reap(i32::try_from(member).unwrap());
                assert_eq!(status, Held::Ended(-libc::SIGKILL));
            });
            lane.contain_or_hold(&case, &mut entry, &handle, cmd.as_ref(), seconds)
                .unwrap();
        });
    } else if name == "natural-clean" {
        for method in [Lane::close, Lane::contain_or_hold] {
            rejects(&mut entry, &replying, "requires", |e| {
                method(&mut lane, &case, e, &handle, cmd.as_ref(), seconds)
            });
        }
    } else if name == "deadline-gone" {
        // The error of the last observation passes out ahead of any word on the grace. A `wait`
        // that took a failed last observation for a timeout would write `alive after grace`.
        // The close does not know the outcome of the grace, so it lays the device's marker and
        // holds its row ahead of the error's return, and asks no controller.
        let lost = lane
            .close(&case, &mut entry, &handle, cmd.as_ref(), seconds)
            .unwrap_err();
        assert!(
            matches!(&lost, Error::Process(error) if error.raw_os_error() == Some(libc::ECHILD)),
            "{lost}"
        );
        assert_eq!(entry.get("grace"), None);
        let gone = io::Error::from_raw_os_error(libc::ECHILD);
        let unknown = grace_unknown(&format!(
            "the case's leader cannot be read or stopped: {gone}"
        ));
        let custody = device_custody(&unknown);
        assert_eq!(
            device_marker(&place, pid),
            Some(device_record(&custody)),
            "{name}"
        );
        assert_eq!(lane.held(), [(0, Text::from(custody.as_str()))]);
        assert!(!replying.taken(), "{name}: the close asked the controller");
        return;
    } else {
        rejects(&mut entry, &replying, "exit with survivors", |e| {
            lane.contain_or_hold(&case, e, &handle, cmd.as_ref(), seconds)
        });
        lane.close(&case, &mut entry, &handle, cmd.as_ref(), seconds)
            .unwrap();
    }
    if matches!(name, "timeout" | "delivered") {
        assert_eq!(children(), caller_children);
        let other = Token::new(KEY);
        let reply = controller(&other, "ack");
        rejects(&mut entry, &other, "already had", |e| {
            lane.close(&case, e, &handle, Some(&reply), seconds)
        });
        rejects(&mut entry, &other, "exit with survivors", |e| {
            lane.contain_or_hold(&case, e, &handle, Some(&reply), seconds)
        });
    }
    let elapsed = lane.clocks.now - CLOSE_NS;
    if name == "brief-member" {
        for key in ["descendants", "stopped", "containment"] {
            assert!(entry.get(key).is_some(), "brief member: missing {key}");
        }
        assert_eq!(lane.clocks.pauses, [1, 2].map(Duration::from_millis));
        let delivered = Delivered::new();
        lane.clocks
            .sleep(&mut Record::new(&delivered), Duration::from_millis(17))
            .unwrap();
    }
    if name == "not-stopped" {
        assert_eq!(elapsed, 10_000_000_000);
    }
    if expires {
        let grace = [1, 2, 4, 8, 16, 32, 50, 12].map(Duration::from_millis);
        assert!(
            lane.clocks.pauses.starts_with(&grace),
            "{:?}",
            lane.clocks.pauses
        );
        assert!((125_000_000..5_000_000_000).contains(&elapsed));
        if name == "deadline-clean" {
            // The close ends at the observation behind the reading that finds the grace spent.
            // A `wait` that pauses between that reading and its last observation adds a pause
            // and its length here.
            assert_eq!(lane.clocks.pauses, grace);
            assert_eq!(elapsed, 125_000_000);
        }
    }
    assert_eq!(entry.get("stop"), stop.as_ref());
    assert_eq!(entry.get("custody"), None);
    let silenced = matches!(name, "timeout" | "delivered").then(|| silenced(&entry, &place));
    let mut left: Vec<(u32, Text)> = silenced
        .iter()
        .map(|(_, custody)| (0, custody.clone()))
        .collect();
    // A row whose case outlives its grace holds the host by the device marker, whose row stands
    // under group 0 and whose file holds these members and no other. So does a row whose ready
    // case ends inside its grace with no clean close and whose containment no controller
    // acknowledges: the rows of a member left behind an exit 0. Every other row leaves no such
    // file: a clean close, a close the case does not declare, and an end inside the grace
    // whose containment the controller acknowledged.
    let device = if name.starts_with("slow") {
        Some(device_custody(&format!("{UNPROVEN}{}", outlives(name).1)))
    } else if matches!(name, "survivor" | "brief-member") {
        Some(device_custody(UNCLEAN))
    } else {
        None
    };
    if let Some(custody) = &device {
        left.push((0, Text::from(custody.as_str())));
    }
    assert_eq!(lane.held(), left);
    let record = device.map(|custody| device_record(&custody));
    assert_eq!(device_marker(&place, pid), record, "{name}");
    let expected = local_error_text(&json::line(row).replace("456789", &pid.to_string()));
    let Value::Object(mut expected) = json::parse(&expected).unwrap() else {
        unreachable!()
    };
    if let Some((read, _)) = &silenced {
        let Some(Value::Object(c)) = expected.get_mut("containment") else {
            unreachable!()
        };
        let Some(Value::String(silent)) = c.get("answer").cloned() else {
            unreachable!()
        };
        c.insert("answer", Value::String(text!(silent, "; ", read)));
    }
    if name == "brief-member" {
        expected.remove("custody");
    }
    if name == "blank" {
        let Some(Value::Object(c)) = expected.get_mut("containment") else {
            unreachable!()
        };
        let answer = "unavailable: the controller command has no words";
        c.insert("answer", Value::String(Text::from(answer)));
    }
    if expected.get("close_requested").is_some() {
        expected.insert("close_requested", Value::Float(1.57));
    }
    if name.starts_with("slow") {
        let (mappings, port) = outlives(name);
        let unproven = format!("{UNPROVEN}{port}");
        let mut stated = Object::new();
        for (key, value) in expected.iter() {
            let key = key.to_string();
            if key == "custody" {
                let Value::String(recorded) = value else {
                    unreachable!()
                };
                let custody = text!(recorded, "; ", unproven.as_str());
                stated.insert("custody", Value::String(custody));
            } else {
                stated.insert(key.as_str(), value.clone());
            }
            if let (Some(mappings), "id") = (mappings, key.as_str()) {
                stated.insert("mappings", json::parse(mappings).unwrap());
            }
            if key == "grace" {
                stated.insert("device_stop", Value::String(Text::from(unproven.as_str())));
            }
        }
        expected = stated;
    }
    if name == "late-member" {
        assert!(lane.clocks.pauses.iter().all(|&pause| pause <= POLL));
        assert!(lane.clocks.now - lane.clocks.after_request.get().unwrap() < 20_000_000_000);
        expected.insert(
            "custody",
            Value::String(Text::from(format!(
                "held: process group {pid} stopped until an operator contains it"
            ))),
        );
    }
    check_end(
        name,
        &mut lane,
        &mut handle,
        &mut entry,
        &expected,
        &place,
        &cleanup,
    );
    if name != "timeout" && replying.place().join("controller").exists() {
        assert_controller_reaped(&replying);
    }
    if name != "timeout" {
        let asked = entry.get("containment").is_some()
            && name != "not-stopped"
            && !matches!(answer, "missing" | "none" | "" | " ");
        assert_eq!(replying.taken(), asked, "{name}");
        if asked {
            let Some(Value::Object(c)) = entry.get("containment") else {
                unreachable!()
            };
            let request = fs::read_to_string(replying.place().join("request")).unwrap();
            assert_eq!(request, json::line(c.get("requested").unwrap()));
        }
    }
    if name == "survivor" {
        let member = pid_at(token.place(), "member");
        assert_eq!(status_of(member), 'T');
        let status = fs::read_to_string(format!("/proc/{member}/status")).unwrap();
        assert_ne!(mask(&status, "ShdPnd:") & (1 << (libc::SIGTERM - 1)), 0);
    }
    drop(cleanup);
    if name == "survivor" {
        reap(i32::try_from(pid_at(token.place(), "member")).unwrap());
    }
}

/// `silenced` reads the answer of a row whose controller gave none within its window. It
/// returns the expected timeout suffix built from the answer's process group and the custody
/// line of the controller's marker. `silenced` checks the custody line against the saved
/// marker's `custody` field.
fn silenced(entry: &Object, place: &Place) -> (String, Text) {
    let Some(Value::Object(containment)) = entry.get("containment") else {
        panic!("{entry:?}");
    };
    let Some(Value::String(answer)) = containment.get("answer") else {
        panic!("{containment:?}");
    };
    let answer = answer.to_str().unwrap();
    let (_, rest) = answer.split_once("process group ").unwrap();
    let group: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let read = format!(
        "within 10.0 s of the SIGKILL of its process group {group} the controller had ended with \
         status -9 and its pipes had closed: the lane read no process of it, and one that left \
         its session and released the pipes may still be at work"
    );
    let custody = Text::from(format!("unknown: {read}; the host is left for an operator"));
    let name = format!("controller-e1-{group}.json");
    let record = fs::read_to_string(place.custody.join(&name)).unwrap();
    let Value::Object(marker) = json::parse(&record).unwrap() else {
        unreachable!()
    };
    assert_eq!(marker.get("pgid"), Some(&Value::Null));
    assert_eq!(marker.get("custody"), Some(&Value::String(custody.clone())));
    assert_eq!(
        marker.get("case"),
        Some(&Value::String(Text::from("the::case")))
    );
    let said = format!("{read}; the marker {name} holds the host for an operator");
    (said, custody)
}

fn check_end(
    name: &str,
    lane: &mut Lane<'_, Clock<'_>>,
    handle: &mut Supervised,
    entry: &mut Object,
    expected: &Object,
    place: &Place,
    cleanup: &Cleanup,
) {
    let left = lane.held().to_vec();
    let pid = handle.pid();
    assert!(!crate::process::tests::released(&cleanup.record));
    let held_row = expected.get("custody");
    if held_row.is_some() && !matches!(name, "survivor" | "late-member") {
        until(|| status_of(pid) == 'T');
    } else {
        let code = match name {
            "clean" | "withheld" | "survivor" | "brief-member" | "natural-clean"
            | "natural-survivor" | "deadline-clean" => 0,
            "failed" | "deadline-failed" => 7,
            _ => -libc::SIGKILL,
        };
        assert_eq!(held(pid).unwrap(), Held::Ended(code));
    }
    lane.end(handle, entry).unwrap();
    let marker = fs::read_to_string(place.custody.join(format!("{pid}.json"))).unwrap();
    let Value::Object(marker) = json::parse(&marker).unwrap() else {
        unreachable!()
    };
    assert_eq!(
        marker.get("pgid"),
        Some(&Value::Integer(Integer::from(u64::from(pid))))
    );
    match held_row {
        Some(Value::String(custody)) => {
            assert_eq!(
                lane.held(),
                [left.as_slice(), &[(pid, custody.clone())]].concat()
            );
            assert_eq!(marker.get("custody"), held_row);
            assert!(!crate::process::tests::released(&cleanup.record));
            if !matches!(name, "survivor" | "late-member") {
                assert_eq!(status_of(pid), 'T');
            }
        }
        None => {
            assert_eq!(lane.held(), left);
            assert!(crate::process::tests::released(&cleanup.record));
            assert_eq!(
                marker.get("custody"),
                Some(&Value::String(Text::from(format!(
                    "running: process group {pid} started the::case; its supervisor has not recorded an end"
                ))))
            );
        }
        _ => panic!("invalid recorded custody"),
    }
    entry.remove("stop");
    assert!(entry.remove("seconds").is_some());
    assert_eq!(
        json::line(&Value::Object(entry.clone())),
        json::line(&Value::Object(expected.clone())),
        "{name}"
    );
    assert!(handle.child(lane.id).is_err());
}

/// A ready case outlives its grace, so the lane holds the host by the device marker, and the
/// controller then acknowledges the case's containment. The lane reads the built process table,
/// where a stopped second member of the case's group stands through the 20 s behind the
/// acknowledged SIGKILL, on the case's own clock, so the lane leaves the group killed in its own
/// custody. The acknowledgement releases the device hold all the same: the group's row and
/// marker stand alone, with the sentence of `device_stop` behind the custody text.
///
/// The case rejects a release that waits for the group's end, which leaves the device marker
/// and its row beside a group whose containment the controller acknowledged.
#[test]
fn a_group_that_outlives_its_acknowledged_sigkill_keeps_its_own_custody_alone() {
    if !isolated("a_group_that_outlives_its_acknowledged_sigkill_keeps_its_own_custody_alone") {
        return;
    }
    let place = Place::new("close-outlived");
    let token = Token::new(KEY);
    mode(&token, "slow");
    let mut entry = entry();
    let mut manifest = entry.clone();
    manifest.insert("deadline", Value::Float(120.0));
    manifest.insert("closes_on_sigterm", Value::Bool(true));
    manifest.insert("grace", Value::Float(0.125));
    manifest.insert("restoration", Value::Null);
    let case = Case::new(&manifest).unwrap();
    let replying = Token::new(KEY);
    let interrupt = Interrupt::new();
    let clocks = Clock {
        now: 1_000_000_000,
        pauses: Vec::new(),
        after_pause: None,
        before_read: None,
        token: &token,
        interrupt: &interrupt,
        stop: true,
        synthetic: true,
        replying: &replying,
        after_request: std::cell::Cell::new(None),
        failing: std::cell::Cell::new(None),
        interrupted: std::cell::Cell::new(false),
    };
    let ready = role("owner", r#"{"ready":"READY"}"#);
    let table = place.proc.as_path();
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new_over(&host, table, ready, &interrupt, clocks).unwrap();
    let start = Start {
        argv: &args(),
        environ: &vec![(KEY.into(), token.place().into())],
        cwd: None,
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let mut handle = lane.supervise(&case, &mut entry, &start).unwrap();
    let pid = handle.pid();
    let cleanup = Cleanup::new(pid);
    assert!(matches!(handle.ended(), Ok(Ended::Stopped(_))));
    let member = pid + 1;
    fs::create_dir(table.join(member.to_string())).unwrap();
    let record = format!("{member} (case) T 1 {pid} {}", "0 ".repeat(17));
    fs::write(table.join(member.to_string()).join("stat"), record).unwrap();
    let cmd = controller(&replying, "fixture-ack");
    lane.close(&case, &mut entry, &handle, Some(&cmd), 5.0)
        .unwrap();
    let Some(Value::Object(containment)) = entry.get("containment") else {
        panic!("the entry records the containment: {entry:?}");
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(true)));
    let unproven = format!("{UNPROVEN}no mappings file names its port");
    assert_eq!(
        entry.get("device_stop"),
        Some(&Value::String(Text::from(unproven.as_str())))
    );
    let custody = Text::from(format!(
        "unknown: members [{member}] of process group {pid} alive 20.0 s after the SIGKILL of \
         their acknowledged containment; the group is left for an operator; {unproven}"
    ));
    lane.end(&mut handle, &mut entry).unwrap();
    assert_eq!(lane.held(), [(pid, custody.clone())]);
    assert_eq!(place.markers(), [format!("{pid}.json")]);
    let marker = fs::read_to_string(place.custody.join(format!("{pid}.json"))).unwrap();
    let Value::Object(marker) = json::parse(&marker).unwrap() else {
        unreachable!()
    };
    assert_eq!(marker.get("custody"), Some(&Value::String(custody)));
    drop(cleanup);
}

/// The lane reads the built process table, where the case's leader stands as a running member
/// of its group at each walk of the stop proof. At the reading that finds the proof's limit
/// reached, a directory takes the place of the member's record, so the last walk's read of it
/// fails for another cause than the member's absence. The close returns the proof's error: the
/// entry holds neither `stopped` nor `containment`, no controller starts, and the case's process
/// stands stopped with no SIGKILL sent.
///
/// The case rejects a proof that takes the failed read for a member that is gone: its last walk
/// lists no member, the entry records every member stopped, and the lane asks the controller,
/// whose acknowledgement sends the group its SIGKILL.
#[test]
fn a_record_unread_at_the_proof_s_limit_refuses_the_proof_and_asks_no_controller() {
    if !isolated("a_record_unread_at_the_proof_s_limit_refuses_the_proof_and_asks_no_controller") {
        return;
    }
    let place = Place::new("close-unread-member");
    let token = Token::new(KEY);
    mode(&token, "disabled");
    let mut entry = entry();
    let mut manifest = entry.clone();
    manifest.insert("deadline", Value::Float(120.0));
    manifest.insert("closes_on_sigterm", Value::Bool(false));
    manifest.insert("grace", Value::Float(5.0));
    manifest.insert("restoration", Value::Null);
    let case = Case::new(&manifest).unwrap();
    let replying = Token::new(KEY);
    let interrupt = Interrupt::new();
    let clocks = Clock {
        now: 1_000_000_000,
        pauses: Vec::new(),
        after_pause: None,
        before_read: None,
        token: &token,
        interrupt: &interrupt,
        stop: true,
        synthetic: true,
        replying: &replying,
        after_request: std::cell::Cell::new(None),
        failing: std::cell::Cell::new(None),
        interrupted: std::cell::Cell::new(false),
    };
    let ready = role("owner", r#"{"ready":"READY"}"#);
    let table = place.proc.as_path();
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new_over(&host, table, ready, &interrupt, clocks).unwrap();
    let start = Start {
        argv: &args(),
        environ: &vec![(KEY.into(), token.place().into())],
        cwd: None,
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let handle = lane.supervise(&case, &mut entry, &start).unwrap();
    let pid = handle.pid();
    let cleanup = Cleanup::new(pid);
    assert!(matches!(handle.ended(), Ok(Ended::Stopped(_))));
    let record = table.join(pid.to_string()).join("stat");
    fs::create_dir(table.join(pid.to_string())).unwrap();
    fs::write(
        &record,
        format!("{pid} (case) R 1 {pid} {}", "0 ".repeat(17)),
    )
    .unwrap();
    assert_eq!(group_running(pid, table).unwrap().len(), 1);
    lane.clocks.now = CLOSE_NS;
    let (limit, unread) = (CLOSE_NS + 10_000_000_000, record.clone());
    lane.clocks.before_read = Some(Box::new(move |now| {
        if now >= limit && unread.is_file() {
            fs::remove_file(&unread).unwrap();
            fs::create_dir(&unread).unwrap();
        }
    }));
    let cmd = controller(&replying, "fixture-ack");
    let refused = lane.close(&case, &mut entry, &handle, Some(&cmd), 5.0);
    let Err(Error::Custody(StopError::Processes(CustodyError::Unread(path, error)))) = &refused
    else {
        panic!("the close gave {refused:?} with the entry {entry:?}");
    };
    assert_eq!(error.raw_os_error(), Some(libc::EISDIR), "{error}");
    assert_eq!(*path, record, "the error names the member's record");
    assert!(record.is_dir(), "the proof ran to its limit");
    assert_eq!(
        lane.clocks.now, limit,
        "the close ends at the walk at the limit"
    );
    assert_eq!(entry.get("stopped"), None);
    assert_eq!(entry.get("containment"), None);
    assert!(!replying.taken(), "no controller starts");
    assert_eq!(status_of(pid), 'T', "the group stands stopped and unkilled");
    drop(cleanup);
}

/// A ready case that ends abnormally at the last reading of its grace, and whose containment
/// the controller does not acknowledge, leaves the host held by the device marker. The leader
/// ignores SIGTERM and runs at every sample of its grace; at the reading that finds the grace
/// spent it exits 7, so only the observation behind that reading sees the exit and the close
/// records `exited within grace`. The controller answers for another case with exit 0. The
/// close writes the device marker, which names no group and gives the end with no clean close
/// as its cause, and holds its row under group 0; the entry gains no `device_stop`. The ending
/// step then reaps the leader with the marker and the row standing.
///
/// The case rejects a close that marks the host only where the leader is alive behind its
/// grace: the exit at the last reading then leaves no marker and no row, and the ending step
/// frees the host of a case whose device stop nothing has shown.
#[test]
fn a_ready_case_that_ends_abnormally_at_the_last_reading_of_its_grace_leaves_the_host_held() {
    let name =
        "a_ready_case_that_ends_abnormally_at_the_last_reading_of_its_grace_leaves_the_host_held";
    if !isolated(name) {
        return;
    }
    let place = Place::new("close-unclean-end");
    let token = Token::new(KEY);
    mode(&token, "deadline-failed");
    let mut entry = entry();
    let mut manifest = entry.clone();
    manifest.insert("deadline", Value::Float(120.0));
    manifest.insert("closes_on_sigterm", Value::Bool(true));
    manifest.insert("grace", Value::Float(0.125));
    manifest.insert("restoration", Value::Null);
    let case = Case::new(&manifest).unwrap();
    let replying = Token::new(KEY);
    let interrupt = Interrupt::new();
    let clocks = Clock {
        now: 1_000_000_000,
        pauses: Vec::new(),
        after_pause: None,
        before_read: None,
        token: &token,
        interrupt: &interrupt,
        stop: true,
        synthetic: false,
        replying: &replying,
        after_request: std::cell::Cell::new(None),
        failing: std::cell::Cell::new(None),
        interrupted: std::cell::Cell::new(false),
    };
    let ready = role("owner", r#"{"ready":"READY"}"#);
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new_over(&host, Path::new("/proc"), ready, &interrupt, clocks).unwrap();
    let start = Start {
        argv: &args(),
        environ: &vec![(KEY.into(), token.place().into())],
        cwd: None,
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let mut handle = lane.supervise(&case, &mut entry, &start).unwrap();
    let pid = handle.pid();
    let cleanup = Cleanup::new(pid);
    assert!(matches!(handle.ended(), Ok(Ended::Stopped(_))));
    let leave = token.place().join("leave");
    lane.clocks.before_read = Some(Box::new(move |now| {
        if now >= CLOSE_NS + 125_000_000 && !leave.exists() {
            fs::write(&leave, "").unwrap();
            until(|| matches!(held(pid).unwrap(), Held::Ended(_)));
        }
    }));
    lane.clocks.now = CLOSE_NS;
    lane.clocks.pauses.clear();
    let cmd = controller(&replying, "wrong");
    lane.close(&case, &mut entry, &handle, Some(&cmd), 5.0)
        .unwrap();
    let grace = [1, 2, 4, 8, 16, 32, 50, 12].map(Duration::from_millis);
    assert!(
        lane.clocks.pauses.starts_with(&grace),
        "the leader runs at every sample of its grace: {:?}",
        lane.clocks.pauses
    );
    assert_eq!(held(pid).unwrap(), Held::Ended(7));
    let stated = |text: &str| Some(Value::String(Text::from(text)));
    assert_eq!(entry.get("grace").cloned(), stated("exited within grace"));
    let Some(Value::Object(containment)) = entry.get("containment") else {
        panic!("the close asks containment: {entry:?}");
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(false)));
    assert_eq!(
        containment.get("answer").cloned(),
        stated("exit 0: contained other")
    );
    assert_eq!(entry.get("device_stop"), None);
    let custody = device_custody(UNCLEAN);
    let record = format!(
        "{{\"boot\": \"{BOOT}\", \"case\": \"the::case\", \"custody\": \"{custody}\", \
         \"episode\": \"e1\", \"pgid\": null, \"profile\": \"host-pair\", \"release\": \"the \
         case's device functions are shown stopped or the host is contained\", \"role\": \
         \"owner\"}}\n"
    );
    let row = [(0, Text::from(custody.as_str()))];
    assert_eq!(device_marker(&place, pid), Some(record.clone()));
    assert_eq!(lane.held(), row);
    lane.end(&mut handle, &mut entry).unwrap();
    assert!(crate::process::tests::released(&cleanup.record));
    assert_eq!(device_marker(&place, pid), Some(record));
    assert_eq!(lane.held(), row);
    drop(cleanup);
}

/// The sentence of the device marker of a case whose kill the watch withheld for a custody
/// notice, for an entry that names no mappings file.
const WITHHELD: &str = "the stop of the case's device functions is unproven: the case's kill was withheld at its kill point: the case's output holds a custody notice; no mappings file names its port";

/// The line by which the next reading of the custody directory reports the device marker of
/// the case `pid` with the custody text `custody`.
fn device_line(place: &Place, pid: u32, custody: &str) -> String {
    format!(
        "an unknown group of host-pair/owner (episode e1): {custody}; remove \
         {}/device-e1-{pid}.json once the case's device functions are shown stopped or the host \
         is contained",
        place.custody.display()
    )
}

/// The role's kill point stands at its readiness, and the case writes a custody notice ahead
/// of its readiness line, so the watch withholds the kill and the close marks the host at its
/// start. The boot path of the lane's marks names a file that holds no boot identity then, so
/// that first write fails ahead of SIGTERM. The leader ignores SIGTERM and outlives its grace,
/// and no controller is asked.
///
/// In the row `mended` the file holds the boot identity from the first clock reading behind
/// the grace's first pause. The close writes the marker at the reading that finds the grace
/// spent, with the cause of the withheld kill, and holds one row of it that gives no
/// instruction; the entry's `device_stop` names the outlived grace. Once the group has gone,
/// the next reading of the custody directory still holds the host by the marker. In the other
/// row the file never holds an identity: the second write fails as the first did, and the lane
/// holds one row, which says to take the host offline.
///
/// The case rejects a close that takes a write it attempted for one it made: it skips the
/// write at the grace's end, no marker stands, and the host is free once the group has gone.
/// The second row rejects a close that holds a row for each attempt.
#[test]
fn a_device_marker_whose_first_write_failed_is_written_at_the_grace_s_end_with_its_first_cause() {
    let name = "a_device_marker_whose_first_write_failed_is_written_at_the_grace_s_end_with_its_first_cause";
    if !isolated(name) {
        return;
    }
    for mended in [true, false] {
        let place = Place::new("close-marker-again");
        let token = Token::new(KEY);
        mode(&token, "noticed");
        let mut entry = entry();
        let mut manifest = entry.clone();
        manifest.insert("deadline", Value::Float(120.0));
        manifest.insert("closes_on_sigterm", Value::Bool(true));
        manifest.insert("grace", Value::Float(0.125));
        manifest.insert("restoration", Value::Null);
        let case = Case::new(&manifest).unwrap();
        let replying = Token::new(KEY);
        let interrupt = Interrupt::new();
        let clocks = Clock {
            now: 1_000_000_000,
            pauses: Vec::new(),
            after_pause: None,
            before_read: None,
            token: &token,
            interrupt: &interrupt,
            stop: false,
            synthetic: false,
            replying: &replying,
            after_request: std::cell::Cell::new(None),
            failing: std::cell::Cell::new(None),
            interrupted: std::cell::Cell::new(false),
        };
        let kills = role("owner", r#"{"ready":"READY","kill":0}"#);
        let host = place.host(OsStr::new(""));
        let mut lane =
            Lane::new_over(&host, Path::new("/proc"), kills, &interrupt, clocks).unwrap();
        let start = Start {
            argv: &args(),
            environ: &vec![(KEY.into(), token.place().into())],
            cwd: None,
            stdout: place.stdout(),
            stderr: place.stderr(),
        };
        let mut handle = lane.supervise(&case, &mut entry, &start).unwrap();
        let pid = handle.pid();
        let cleanup = Cleanup::new(pid);
        let withheld = "kill withheld: the case's output holds a custody notice";
        assert!(
            matches!(handle.ended(), Ok(Ended::Stopped(stop)) if *stop == withheld),
            "{:?}",
            handle.ended()
        );
        let boot = place.scratch.0.join("no-identity");
        fs::write(&boot, "no identity\n").unwrap();
        lane.marks.boot.clone_from(&boot);
        lane.clocks.now = CLOSE_NS;
        if mended {
            let identity = boot.clone();
            lane.clocks.before_read = Some(Box::new(move |now| {
                if now > CLOSE_NS {
                    fs::write(&identity, format!("{BOOT}\n")).unwrap();
                }
            }));
        }
        lane.close(&case, &mut entry, &handle, None, 5.0).unwrap();
        let stated = |text: &str| Some(Value::String(Text::from(text)));
        assert_eq!(entry.get("grace").cloned(), stated("alive after grace"));
        let custody = device_custody(WITHHELD);
        if mended {
            let record = format!(
                "{{\"boot\": \"{BOOT}\", \"case\": \"the::case\", \"custody\": \"{custody}\", \
                 \"episode\": \"e1\", \"pgid\": null, \"profile\": \"host-pair\", \"release\": \
                 \"the case's device functions are shown stopped or the host is contained\", \
                 \"role\": \"owner\"}}\n"
            );
            assert_eq!(device_marker(&place, pid), Some(record));
            assert_eq!(lane.held(), [(0, Text::from(custody.as_str()))]);
        } else {
            assert_eq!(device_marker(&place, pid), None);
            let [(0, row)] = lane.held() else {
                panic!("the lane holds one row of the marker: {:?}", lane.held());
            };
            let row = row.to_string();
            assert!(row.starts_with(&format!(
                "{custody}; its marker could not be written under "
            )));
            assert!(row.ends_with(", so take this host offline"), "{row}");
        }
        let unproven = format!("{UNPROVEN}no mappings file names its port");
        assert_eq!(entry.get("device_stop").cloned(), stated(&unproven));
        lane.end(&mut handle, &mut entry).unwrap();
        drop(cleanup);
        if mended {
            let held = held_custody(&place.custody, Path::new("/proc"), &boot).unwrap();
            let held: Vec<String> = held.iter().map(ToString::to_string).collect();
            assert_eq!(held, [device_line(&place, pid, &custody)]);
        }
    }
}

/// The sentence of the device marker that the ending step lays behind a close that read clean,
/// where the step fails or holds the group, for an entry that names no mappings file.
const UNCONFIRMED: &str = "the stop of the case's device functions is unproven: the close read the ready case's exit 0 inside its grace behind SIGTERM and no other member of its group, and the ending step failed or held the group; no mappings file names its port";

/// A ready case exits 0 on SIGTERM inside its grace, and the close's census of the lane's
/// built process table lists no member of its group, so the close reads clean: it asks no
/// containment, writes no device marker and holds no row. The ending step then does not
/// confirm it. In the row `held` a stopped member's record stands in the table by then, as a
/// member handed on by a fork that both passes of the close's census missed, and the ending
/// step holds the group. In the row `found` the leader left a member that the table never
/// lists: the ending step reaps the leader, and its probe of the kernel finds the member and
/// fails the step. In the row `clock` the group is gone and the ending step's one reading of
/// the clock fails, so the step reaps the leader and returns the clock's error. On each road
/// the ending step lays the device marker with its own cause and holds its row under group 0
/// ahead of its return. Once the group has gone, the next reading of the custody directory
/// drops the group's marker and still holds the host by the device marker.
///
/// The case rejects an ending step that lets the close's clean result stand: the group's
/// marker is then the only one, and it goes with the group with nothing asked of the device.
/// The row `found` rejects a marker that follows the hold alone, and the row `clock` one that
/// follows a member the step saw.
#[test]
fn an_ending_step_that_does_not_confirm_a_clean_close_leaves_the_host_held_behind_the_group_s_end()
{
    let name = "an_ending_step_that_does_not_confirm_a_clean_close_leaves_the_host_held_behind_the_group_s_end";
    if !isolated(name) {
        return;
    }
    let mut left = Vec::new();
    let mut asked = Vec::new();
    for road in ["held", "found", "clock"] {
        let place = Place::new("close-contradicted");
        let token = Token::new(KEY);
        mode(&token, if road == "found" { "survivor" } else { "clean" });
        let mut entry = entry();
        let mut manifest = entry.clone();
        manifest.insert("deadline", Value::Float(120.0));
        manifest.insert("closes_on_sigterm", Value::Bool(true));
        manifest.insert("grace", Value::Float(5.0));
        manifest.insert("restoration", Value::Null);
        let case = Case::new(&manifest).unwrap();
        let replying = Token::new(KEY);
        let interrupt = Interrupt::new();
        let clocks = Clock {
            now: 1_000_000_000,
            pauses: Vec::new(),
            after_pause: None,
            before_read: None,
            token: &token,
            interrupt: &interrupt,
            stop: true,
            synthetic: false,
            replying: &replying,
            after_request: std::cell::Cell::new(None),
            failing: std::cell::Cell::new(None),
            interrupted: std::cell::Cell::new(false),
        };
        let ready = role("owner", r#"{"ready":"READY"}"#);
        let table = place.proc.as_path();
        let host = place.host(OsStr::new(""));
        let mut lane = Lane::new_over(&host, table, ready, &interrupt, clocks).unwrap();
        let start = Start {
            argv: &args(),
            environ: &vec![(KEY.into(), token.place().into())],
            cwd: None,
            stdout: place.stdout(),
            stderr: place.stderr(),
        };
        let mut handle = lane.supervise(&case, &mut entry, &start).unwrap();
        let pid = handle.pid();
        let cleanup = Cleanup::new(pid);
        assert!(matches!(handle.ended(), Ok(Ended::Stopped(_))), "{road}");
        // The leader's exit is awaited inside the first pause of its grace.
        lane.clocks.after_pause = Some(Box::new(move |_| {
            until(|| matches!(held(pid), Ok(Held::Ended(_))));
        }));
        lane.close(&case, &mut entry, &handle, None, 5.0).unwrap();
        lane.clocks.after_pause = None;
        let stated = |text: &str| Some(Value::String(Text::from(text)));
        assert_eq!(entry.get("grace").cloned(), stated("exited within grace"));
        assert_eq!(entry.get("containment"), None, "{road}");
        assert_eq!(
            device_marker(&place, pid),
            None,
            "{road}: the close read clean"
        );
        assert!(lane.held().is_empty(), "{road}: {:?}", lane.held());
        let member = match road {
            "held" => {
                let member = pid + 1;
                fs::create_dir(table.join(member.to_string())).unwrap();
                // The start time, the twentieth field behind the command, is above 0, as the
                // next reading of the group's marker asks of each member it records.
                let record = format!("{member} (case) T 1 {pid} {}4321 0", "0 ".repeat(16));
                fs::write(table.join(member.to_string()).join("stat"), record).unwrap();
                member
            }
            "found" => pid_at(token.place(), "member"),
            _ => {
                lane.clocks.failing.set(Some(0));
                0
            }
        };
        let ended = lane.end(&mut handle, &mut entry);
        let custody = device_custody(UNCONFIRMED);
        let mut rows = vec![(0, Text::from(custody.as_str()))];
        if road == "held" {
            ended.unwrap();
            let stopped =
                format!("held: process group {pid} stopped until an operator contains it");
            rows.insert(0, (pid, Text::from(stopped)));
            fs::remove_dir_all(table.join(member.to_string())).unwrap();
        } else if road == "found" {
            let Err(Error::Process(found)) = &ended else {
                panic!("the probe behind the reap finds the member: {ended:?}");
            };
            let stands =
                format!("a process stands in the case's group {pid} behind its leader's reap");
            assert_eq!(found.to_string(), stands);
            let member = i32::try_from(member).unwrap();
            // SAFETY: `kill` takes two integers; `member` is the pid of the process the leader
            // started, which this process reaps as its subreaper.
            assert_eq!(unsafe { libc::kill(member, libc::SIGKILL) }, 0);
            reap(member);
        } else {
            assert!(matches!(&ended, Err(Error::Clock(_))), "{ended:?}");
            assert!(
                crate::process::tests::released(&cleanup.record),
                "the leader is reaped"
            );
        }
        drop(cleanup);
        let lines = held_custody(&place.custody, table, &place.boot).unwrap();
        let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
        left.push((road, lines, lane.held().to_vec(), place.markers()));
        let line = device_line(&place, pid, &custody);
        asked.push((
            road,
            vec![line],
            rows,
            vec![format!("device-e1-{pid}.json")],
        ));
    }
    assert_eq!(left, asked);
}

/// `noticed` starts a case under a role whose kill point stands at its readiness. The case
/// writes a custody notice ahead of its readiness line, so the watch withholds the kill, and
/// `noticed` returns the handle of that stop. The boot path of the lane's marks then names
/// the returned file, which holds no boot identity, so the write of the device marker at the
/// close's start fails.
fn noticed<'a>(
    lane: &mut Lane<'a, Clock<'a>>,
    case: &Case,
    entry: &mut Object,
    place: &Place,
    token: &Token,
) -> (Supervised, std::path::PathBuf) {
    let start = Start {
        argv: &args(),
        environ: &vec![(KEY.into(), token.place().into())],
        cwd: None,
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let handle = lane.supervise(case, entry, &start).unwrap();
    let withheld = "kill withheld: the case's output holds a custody notice";
    assert!(
        matches!(handle.ended(), Ok(Ended::Stopped(stop)) if *stop == withheld),
        "{:?}",
        handle.ended()
    );
    let boot = place.scratch.0.join("no-identity");
    fs::write(&boot, "no identity\n").unwrap();
    lane.marks.boot.clone_from(&boot);
    lane.clocks.now = CLOSE_NS;
    (handle, boot)
}

/// The bytes of the device marker of a case whose kill the watch withheld for a custody
/// notice, for an entry that names no mappings file.
fn withheld_record() -> String {
    format!(
        "{{\"boot\": \"{BOOT}\", \"case\": \"the::case\", \"custody\": \"{}\", \"episode\": \
         \"e1\", \"pgid\": null, \"profile\": \"host-pair\", \"release\": \"the case's device \
         functions are shown stopped or the host is contained\", \"role\": \"owner\"}}\n",
        device_custody(WITHHELD)
    )
}

/// The manifest of a case that closes on SIGTERM with a grace of 5 s, over the entry `entry`.
fn closing(entry: &Object) -> Case {
    let mut manifest = entry.clone();
    manifest.insert("deadline", Value::Float(120.0));
    manifest.insert("closes_on_sigterm", Value::Bool(true));
    manifest.insert("grace", Value::Float(5.0));
    manifest.insert("restoration", Value::Null);
    Case::new(&manifest).unwrap()
}

/// The watch withholds the kill of a case for its custody notice, and the close's write of
/// the device marker at its start fails, since the boot path names a file that holds no boot
/// identity. The leader ignores SIGTERM. From the first clock reading behind the grace's
/// first pause the file holds the boot identity, and at that reading the leader is given its
/// cue and exits with status 7, inside its grace of 5 s. No controller is asked. The close
/// finds an end inside the grace with no clean close and writes the marker there, with the
/// cause of the withheld kill, and holds one row of it that gives no instruction; the entry
/// gains no `device_stop`. Once the group has gone, the next reading of the custody directory
/// holds the host by the marker.
///
/// The case rejects a close that writes at an end inside the grace only where no marker was
/// attempted: it takes the write that failed for one it made, no marker stands, and the host
/// is free once the group has gone. It rejects a marker that names the end with no clean
/// close in the place of the withheld kill.
#[test]
fn a_device_marker_whose_first_write_failed_is_written_at_an_unclean_end_inside_the_grace() {
    let name =
        "a_device_marker_whose_first_write_failed_is_written_at_an_unclean_end_inside_the_grace";
    if !isolated(name) {
        return;
    }
    let place = Place::new("close-marker-unclean");
    let token = Token::new(KEY);
    mode(&token, "noticed-failed");
    let mut entry = entry();
    let case = closing(&entry);
    let replying = Token::new(KEY);
    let interrupt = Interrupt::new();
    let clocks = Clock {
        now: 1_000_000_000,
        pauses: Vec::new(),
        after_pause: None,
        before_read: None,
        token: &token,
        interrupt: &interrupt,
        stop: false,
        synthetic: false,
        replying: &replying,
        after_request: std::cell::Cell::new(None),
        failing: std::cell::Cell::new(None),
        interrupted: std::cell::Cell::new(false),
    };
    let kills = role("owner", r#"{"ready":"READY","kill":0}"#);
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new_over(&host, Path::new("/proc"), kills, &interrupt, clocks).unwrap();
    let (mut handle, boot) = noticed(&mut lane, &case, &mut entry, &place, &token);
    let pid = handle.pid();
    let cleanup = Cleanup::new(pid);
    let (identity, leave) = (boot.clone(), token.place().join("leave"));
    lane.clocks.before_read = Some(Box::new(move |now| {
        if now > CLOSE_NS && !leave.exists() {
            fs::write(&identity, format!("{BOOT}\n")).unwrap();
            fs::write(&leave, "").unwrap();
            until(|| matches!(held(pid).unwrap(), Held::Ended(_)));
        }
    }));
    lane.close(&case, &mut entry, &handle, None, 5.0).unwrap();
    assert_eq!(held(pid).unwrap(), Held::Ended(7));
    let stated = |text: &str| Some(Value::String(Text::from(text)));
    assert_eq!(entry.get("grace").cloned(), stated("exited within grace"));
    let Some(Value::Object(containment)) = entry.get("containment") else {
        panic!("the close asks containment: {entry:?}");
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(false)));
    assert_eq!(containment.get("answer").cloned(), stated("no controller"));
    assert_eq!(entry.get("device_stop"), None);
    let custody = device_custody(WITHHELD);
    assert_eq!(device_marker(&place, pid), Some(withheld_record()));
    assert_eq!(lane.held(), [(0, Text::from(custody.as_str()))]);
    lane.end(&mut handle, &mut entry).unwrap();
    assert!(crate::process::tests::released(&cleanup.record));
    drop(cleanup);
    let lines = held_custody(&place.custody, Path::new("/proc"), &boot).unwrap();
    let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
    assert_eq!(lines, [device_line(&place, pid, &custody)]);
}

/// The watch withholds the kill of a case for its custody notice, and the close's write of
/// the device marker at its start fails, since the boot path names a file that holds no boot
/// identity. The leader exits 0 on SIGTERM inside its grace with no other member in its
/// group, so the close reads clean: it reaches no later marking point, and the lane holds
/// the row of the write that failed, which says to take the host offline. The file holds the
/// boot identity from then on. In the row `fails` the ending step's one reading of the clock
/// fails, so the step reaps the leader and returns the clock's error. In the row `passes`
/// the step reads its clock, reaps the leader and passes. On either road the step writes the
/// marker ahead of its return, with the cause of the withheld kill, and the row of that
/// write takes the place of the first one. Once the group has gone, the next reading of the
/// custody directory holds the host by the marker.
///
/// The case rejects a close that takes a marker whose write failed for a written one: the
/// ending step then writes nothing, the role ends with its row and no file, and nothing
/// holds the next sweep of the boot. It rejects an ending step that names its own cause in
/// the place of the first write's, and one that holds a row for each attempt. The row
/// `passes` rejects an ending step that writes an outstanding marker only where it fails or
/// holds the group.
#[test]
fn an_ending_step_behind_a_clean_close_writes_a_device_marker_whose_first_write_failed() {
    let name =
        "an_ending_step_behind_a_clean_close_writes_a_device_marker_whose_first_write_failed";
    if !isolated(name) {
        return;
    }
    for fails in [true, false] {
        let place = Place::new("close-marker-at-the-end");
        let token = Token::new(KEY);
        mode(&token, "noticed-clean");
        let mut entry = entry();
        let case = closing(&entry);
        let replying = Token::new(KEY);
        let interrupt = Interrupt::new();
        let clocks = Clock {
            now: 1_000_000_000,
            pauses: Vec::new(),
            after_pause: None,
            before_read: None,
            token: &token,
            interrupt: &interrupt,
            stop: false,
            synthetic: false,
            replying: &replying,
            after_request: std::cell::Cell::new(None),
            failing: std::cell::Cell::new(None),
            interrupted: std::cell::Cell::new(false),
        };
        let kills = role("owner", r#"{"ready":"READY","kill":0}"#);
        let host = place.host(OsStr::new(""));
        let mut lane =
            Lane::new_over(&host, Path::new("/proc"), kills, &interrupt, clocks).unwrap();
        let (mut handle, boot) = noticed(&mut lane, &case, &mut entry, &place, &token);
        let pid = handle.pid();
        let cleanup = Cleanup::new(pid);
        // The leader's exit is awaited inside the first pause of its grace.
        lane.clocks.after_pause = Some(Box::new(move |_| {
            until(|| matches!(held(pid), Ok(Held::Ended(_))));
        }));
        lane.close(&case, &mut entry, &handle, None, 5.0).unwrap();
        lane.clocks.after_pause = None;
        assert_eq!(held(pid).unwrap(), Held::Ended(0));
        let stated = |text: &str| Some(Value::String(Text::from(text)));
        assert_eq!(entry.get("grace").cloned(), stated("exited within grace"));
        assert_eq!(entry.get("containment"), None);
        assert_eq!(device_marker(&place, pid), None, "the first write failed");
        let custody = device_custody(WITHHELD);
        let [(0, row)] = lane.held() else {
            panic!("the lane holds one row of the marker: {:?}", lane.held());
        };
        let row = row.to_string();
        let unwritten = format!("{custody}; its marker could not be written under ");
        assert!(row.starts_with(&unwritten), "{row}");
        assert!(row.ends_with(", so take this host offline"), "{row}");
        fs::write(&boot, format!("{BOOT}\n")).unwrap();
        lane.clocks.failing.set(fails.then_some(0));
        let ended = lane.end(&mut handle, &mut entry);
        if fails {
            assert!(matches!(&ended, Err(Error::Clock(_))), "{ended:?}");
        } else {
            assert!(ended.is_ok(), "{ended:?}");
        }
        assert!(
            crate::process::tests::released(&cleanup.record),
            "fails {fails}: the leader is reaped"
        );
        drop(cleanup);
        assert_eq!(
            device_marker(&place, pid),
            Some(withheld_record()),
            "fails {fails}"
        );
        assert_eq!(
            lane.held(),
            [(0, Text::from(custody.as_str()))],
            "fails {fails}"
        );
        let lines = held_custody(&place.custody, Path::new("/proc"), &boot).unwrap();
        let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
        assert_eq!(lines, [device_line(&place, pid, &custody)], "fails {fails}");
    }
}

/// The watch withholds the kill of a case for its custody notice. The lane reads the
/// place's built process table, which lists no member of the case's group. The leader
/// ignores SIGTERM and, given its cue at the first clock reading behind the grace's first
/// pause, exits with status 7 inside its grace, so the close finds an end with no clean
/// close, its second marking point, and asks a containment that no controller
/// acknowledges.
///
/// In the rows `unwritten` and `passes` the boot path names a file that holds no boot
/// identity through the close, so the marker's write fails at the close's start and again
/// at the end inside the grace, and the lane holds the one row of the write that failed.
/// The file holds the identity from the close's return on. In the row `unwritten` a record
/// that is no UTF-8 then stands in the table: the ending step's census fails and its hold is
/// refused, and the step holds a row for the group that names the hold's error. At its end
/// the step writes the marker once more, with the cause of the withheld kill, and the row
/// of that write takes the place of the first, ahead of the group's row. In the row `passes`
/// the table stays
/// as it was: the ending step reaps the leader and passes, and writes the marker once more
/// as well, with the same cause and one row.
///
/// In the row `written` the boot path holds the identity at the close's start. At the
/// close's first reading of its clock, which stands ahead of its SIGTERM, the marker stands
/// with the cause of the withheld kill; the case then puts a file that holds no boot
/// identity at the boot path, so a write from then on fails and shows in the lane's rows.
/// Neither later marking point, the end inside the grace and the ending step behind its
/// refused hold, writes: the
/// marker's bytes and its row stand as the first write left them.
///
/// In each row the marker holds the host once the group has gone, and the role's failure is
/// the sentence of the withheld kill.
///
/// The rows `unwritten` and `passes` reject an ending step that writes an outstanding marker
/// on some of its ends alone, as one that writes it only behind a close that read clean, only
/// where the step fails or only where it passes: the role then ends with the row of a write
/// that failed and no file. The row `unwritten` rejects a second row for the later write as
/// well. The
/// row `written` rejects a marking point that writes a written marker anew: that write fails
/// on the boot path, and the marker's row gains the instruction to take the host offline.
/// Its check at the first reading rejects a close that writes the withheld kill's marker
/// behind SIGTERM.
#[test]
fn an_ending_step_writes_a_marker_whose_writes_failed_and_leaves_a_written_one_as_it_stands() {
    let name =
        "an_ending_step_writes_a_marker_whose_writes_failed_and_leaves_a_written_one_as_it_stands";
    if !isolated(name) {
        return;
    }
    for (road, written, refused) in [
        ("unwritten", false, true),
        ("passes", false, false),
        ("written", true, true),
    ] {
        let place = Place::new("close-marker-at-the-hold");
        let token = Token::new(KEY);
        mode(&token, "noticed-failed");
        let mut entry = entry();
        let case = closing(&entry);
        let replying = Token::new(KEY);
        let interrupt = Interrupt::new();
        let clocks = Clock {
            now: 1_000_000_000,
            pauses: Vec::new(),
            after_pause: None,
            before_read: None,
            token: &token,
            interrupt: &interrupt,
            stop: false,
            synthetic: false,
            replying: &replying,
            after_request: std::cell::Cell::new(None),
            failing: std::cell::Cell::new(None),
            interrupted: std::cell::Cell::new(false),
        };
        let kills = role("owner", r#"{"ready":"READY","kill":0}"#);
        let table = place.proc.as_path();
        let host = place.host(OsStr::new(""));
        let mut lane = Lane::new_over(&host, table, kills, &interrupt, clocks).unwrap();
        let (mut handle, boot) = noticed(&mut lane, &case, &mut entry, &place, &token);
        let pid = handle.pid();
        let cleanup = Cleanup::new(pid);
        if written {
            fs::write(&boot, format!("{BOOT}\n")).unwrap();
        }
        let (identity, leave, spot) = (boot.clone(), token.place().join("leave"), &place);
        let first = std::cell::Cell::new(true);
        lane.clocks.before_read = Some(Box::new(move |now| {
            if first.replace(false) && written {
                assert_eq!(
                    device_marker(spot, pid),
                    Some(withheld_record()),
                    "the marker stands at the close's first reading of its clock"
                );
                fs::write(&identity, "no identity\n").unwrap();
            }
            if now > CLOSE_NS && !leave.exists() {
                fs::write(&leave, "").unwrap();
                until(|| matches!(held(pid).unwrap(), Held::Ended(_)));
            }
        }));
        lane.close(&case, &mut entry, &handle, None, 5.0).unwrap();
        lane.clocks.before_read = None;
        assert_eq!(held(pid).unwrap(), Held::Ended(7), "{road}");
        let stated = |text: &str| Some(Value::String(Text::from(text)));
        assert_eq!(entry.get("grace").cloned(), stated("exited within grace"));
        let Some(Value::Object(containment)) = entry.get("containment") else {
            panic!("the close asks containment: {entry:?}");
        };
        assert_eq!(containment.get("answer").cloned(), stated("no controller"));
        let custody = device_custody(WITHHELD);
        if written {
            assert_eq!(device_marker(&place, pid), Some(withheld_record()));
            assert_eq!(lane.held(), [(0, Text::from(custody.as_str()))]);
        } else {
            assert_eq!(device_marker(&place, pid), None, "both writes failed");
            let [(0, row)] = lane.held() else {
                panic!("the lane holds one row of the marker: {:?}", lane.held());
            };
            let row = row.to_string();
            let unwritten = format!("{custody}; its marker could not be written under ");
            assert!(row.starts_with(&unwritten), "{row}");
            assert!(row.ends_with(", so take this host offline"), "{row}");
            fs::write(&boot, format!("{BOOT}\n")).unwrap();
        }
        let mut rows = vec![(0, Text::from(custody.as_str()))];
        if refused {
            let record = table.join("1");
            fs::create_dir(&record).unwrap();
            fs::write(record.join("stat"), b"1 (init) \xff").unwrap();
            let group = format!(
                "unknown: the stop of process group {pid} is not proven: {} is no UTF-8; the \
                 group is left for an operator",
                record.join("stat").display()
            );
            rows.push((pid, Text::from(group)));
        }
        let ended = lane.end(&mut handle, &mut entry);
        if refused {
            assert!(matches!(&ended, Err(Error::Processes(_))), "{ended:?}");
        } else {
            assert!(ended.is_ok(), "{road}: {ended:?}");
            assert!(
                crate::process::tests::released(&cleanup.record),
                "{road}: the leader is reaped"
            );
        }
        assert_eq!(lane.held(), rows, "{road}");
        assert_eq!(
            device_marker(&place, pid),
            Some(withheld_record()),
            "{road}"
        );
        let failure = lane.first_failure().map(ToString::to_string);
        let withheld = "the::case: kill withheld: the case's output holds a custody notice";
        assert_eq!(failure.as_deref(), Some(withheld), "{road}");
        drop(cleanup);
        let lines = held_custody(&place.custody, Path::new("/proc"), &place.boot).unwrap();
        let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
        assert_eq!(lines, [device_line(&place, pid, &custody)], "{road}");
    }
}

/// What ends the wait of the grace with an error in the close that [`grace_fault`] makes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    /// The reading of the lane's clock that opens the grace fails.
    Clock,
    /// The first sleep of the grace returns SIGINT.
    Sleep,
}

/// `grace_fault` closes a ready case the wait of whose grace ends with the error of `fault`, so
/// the close does not know the outcome of the grace. For the clock's fault the leader ends by
/// its SIGTERM handler with status 7, and the reading that opens the grace fails. For the
/// sleep's fault the leader ignores SIGTERM, so the first observation of the grace finds it
/// running, and the sleep behind that observation returns SIGINT. The lane reads the place's
/// built process table, which lists no member of the case's group, and the controller would
/// acknowledge the case if the close asked it.
///
/// `grace_fault` requires what the close leaves at its return, ahead of the ending step: the
/// error of the fault, the first the close met, by its kind; no request to the controller;
/// `device_stop` with the sentence that the outcome of the grace is not known and that gives
/// the error; no `grace`; and the device's marker with its one row under group 0. With
/// `unwritable` false the marker stands with its exact bytes and the row gives no
/// instruction. With `unwritable` true the boot path of the lane's marks names a file that
/// holds no boot identity through the close, so the marker's write fails: no marker stands, and
/// the one row says to take the host offline. The file holds the identity from the close's
/// return on.
///
/// The leader then ends with status 7, on a cue where it ignored SIGTERM, and the ending step
/// reaps it and passes. `grace_fault` requires the same once more behind that reap, where the
/// marker stands with its exact bytes and one row with no instruction on both roads: the
/// ending step wrote the marker whose write had failed once more. Last it reads the custody
/// directory as the admission of a later sweep does: the marker holds the host by its line.
fn grace_fault(label: &str, fault: Fault, unwritable: bool) {
    let place = Place::new(label);
    let token = Token::new(KEY);
    mode(
        &token,
        match fault {
            Fault::Clock => "failed",
            Fault::Sleep => "deadline-failed",
        },
    );
    let mut entry = entry();
    let mut manifest = entry.clone();
    manifest.insert("deadline", Value::Float(120.0));
    manifest.insert("closes_on_sigterm", Value::Bool(true));
    manifest.insert("grace", Value::Float(5.0));
    manifest.insert("restoration", Value::Null);
    let case = Case::new(&manifest).unwrap();
    let replying = Token::new(KEY);
    let interrupt = Interrupt::new();
    let clocks = Clock {
        now: 1_000_000_000,
        pauses: Vec::new(),
        after_pause: None,
        before_read: None,
        token: &token,
        interrupt: &interrupt,
        stop: true,
        synthetic: true,
        replying: &replying,
        after_request: std::cell::Cell::new(None),
        failing: std::cell::Cell::new(None),
        interrupted: std::cell::Cell::new(false),
    };
    let ready = role("owner", r#"{"ready":"READY"}"#);
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new_over(&host, place.proc.as_path(), ready, &interrupt, clocks).unwrap();
    let start = Start {
        argv: &args(),
        environ: &vec![(KEY.into(), token.place().into())],
        cwd: None,
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let mut handle = lane.supervise(&case, &mut entry, &start).unwrap();
    let pid = handle.pid();
    let cleanup = Cleanup::new(pid);
    assert!(matches!(handle.ended(), Ok(Ended::Stopped(_))));
    let cmd = controller(&replying, "ack");
    let boot = if unwritable {
        let boot = place.scratch.0.join("no-identity");
        fs::write(&boot, "no identity\n").unwrap();
        lane.marks.boot.clone_from(&boot);
        boot
    } else {
        place.boot.clone()
    };
    let told = format!("{fault:?}, unwritable {unwritable}");
    let printed = match fault {
        // The close reads the clock once ahead of its SIGTERM, and the next reading opens the
        // grace.
        Fault::Clock => {
            lane.clocks.failing.set(Some(1));
            "the monotonic clock cannot be read: clock unavailable"
        }
        Fault::Sleep => {
            lane.clocks.interrupted.set(true);
            "the lane's sleep ended by SIGINT"
        }
    };
    let failed = lane
        .close(&case, &mut entry, &handle, Some(&cmd), 5.0)
        .unwrap_err();
    let kind = match fault {
        Fault::Clock => {
            matches!(&failed, Error::Clock(error) if error.to_string() == "clock unavailable")
        }
        Fault::Sleep => matches!(&failed, Error::Sleep(Interrupted(Signal::Interrupt))),
    };
    assert!(kind, "{told}: {failed}");
    let sentence = grace_unknown(printed);
    let custody = device_custody(&sentence);
    let stated = Some(Value::String(Text::from(sentence.as_str())));
    let left = |lane: &Lane<'_, Clock<'_>>, entry: &Object, at: &str| {
        assert!(!replying.taken(), "{told}, {at}: the controller was asked");
        assert_eq!(entry.get("device_stop"), stated.as_ref(), "{told}, {at}");
        assert_eq!(entry.get("grace"), None, "{told}, {at}");
        assert_eq!(
            device_marker(&place, pid),
            Some(device_record(&custody)),
            "{told}, {at}"
        );
        assert_eq!(
            lane.held(),
            [(0, Text::from(custody.as_str()))],
            "{told}, {at}"
        );
    };
    if unwritable {
        assert!(!replying.taken(), "{told}: the controller was asked");
        assert_eq!(entry.get("device_stop"), stated.as_ref(), "{told}");
        assert_eq!(entry.get("grace"), None, "{told}");
        assert_eq!(device_marker(&place, pid), None, "{told}: the write failed");
        let [(0, row)] = lane.held() else {
            panic!(
                "{told}: the lane holds one row of the marker: {:?}",
                lane.held()
            );
        };
        let row = row.to_string();
        let unwritten = format!("{custody}; its marker could not be written under ");
        assert!(row.starts_with(&unwritten), "{told}: {row}");
        assert!(
            row.ends_with(", so take this host offline"),
            "{told}: {row}"
        );
        fs::write(&boot, format!("{BOOT}\n")).unwrap();
    } else {
        left(&lane, &entry, "at the close's return");
    }
    fs::write(token.place().join("leave"), "").unwrap();
    until(|| held(pid).unwrap() == Held::Ended(7));
    lane.end(&mut handle, &mut entry).unwrap();
    assert!(
        crate::process::tests::released(&cleanup.record),
        "{told}: the ending step reaps the leader"
    );
    left(&lane, &entry, "behind the reap");
    drop(cleanup);
    let lines = held_custody(&place.custody, Path::new("/proc"), &boot).unwrap();
    let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
    assert_eq!(lines, [device_line(&place, pid, &custody)], "{told}");
}

/// The reading of the lane's clock that opens the grace of a ready case fails, so the close
/// does not know the outcome of the grace ([`grace_fault`]). The close lays the device's marker
/// ahead of its return, holds the marker's row under group 0, returns the clock's error, the
/// first it met, and asks no controller. The ending step then reaps the leader, whose group is
/// empty in the built process table, and leaves the marker and the row.
///
/// The case rejects a close that returns the error ahead of the marker: once the ending step has
/// reaped the group, nothing on the host holds the next sweep. Its reading at the close's
/// return rejects a lane that leaves that marker to its ending step: a lane that ends between
/// the two leaves no marker.
#[test]
fn an_error_behind_the_sigterm_lays_the_device_marker_and_returns_the_first_error() {
    if !isolated("an_error_behind_the_sigterm_lays_the_device_marker_and_returns_the_first_error") {
        return;
    }
    grace_fault("close-grace-unknown", Fault::Clock, false);
}

/// The first sleep of the grace of a ready case returns a signal, the third of the three
/// errors by which the wait of a grace ends, beside the clock's and that of the read of the
/// leader's status: the close does not know the outcome of the grace ([`grace_fault`]). It
/// lays the device's marker ahead of its return, holds the marker's one row, leaves
/// `device_stop` and no `grace`, returns the sleep's error and asks no controller.
///
/// The case rejects a close that marks the host for the clock's error and for the status
/// read's and returns the sleep's error bare: the leader then ends, the ending step reaps it
/// and passes, and nothing holds the host.
#[test]
fn an_interrupted_sleep_in_the_grace_lays_the_device_marker_and_returns_the_sleep_s_error() {
    let name =
        "an_interrupted_sleep_in_the_grace_lays_the_device_marker_and_returns_the_sleep_s_error";
    if !isolated(name) {
        return;
    }
    grace_fault("close-grace-interrupted", Fault::Sleep, false);
}

/// The wait of a ready case's grace ends with an error while the boot identity cannot be
/// read, so the write of the device's marker at that error fails as well, for the clock's
/// fault and for the sleep's ([`grace_fault`] with `unwritable`). The close holds the one row
/// that says to take the host offline, and no marker stands. The boot identity reads from the
/// close's return on, and the ending step, which reaps the leader and passes, writes the
/// marker once more for its first cause. A reading of the same custody directory as the
/// admission of a later sweep makes it then holds the host by the marker.
///
/// The case rejects a close that writes the marker of a grace that failed by itself and
/// keeps none for the ending step: the step then writes nothing, the role ends with a row and
/// no file, and the next admission of the boot finds the host free.
#[test]
fn a_marker_unwritten_at_a_grace_that_failed_is_written_by_the_ending_step_and_holds_the_host() {
    let name = "a_marker_unwritten_at_a_grace_that_failed_is_written_by_the_ending_step_and_holds_the_host";
    if !isolated(name) {
        return;
    }
    for fault in [Fault::Clock, Fault::Sleep] {
        grace_fault("close-grace-unwritten", fault, true);
    }
}

/// A ready case outlives its grace, so the lane holds the host by the device marker, and the
/// walk of the stop proof behind the group's SIGSTOP meets a record of the built process table
/// that fails to read with an error that is no absence, a directory at its name: that process
/// may be a member, so the proof gives no list and the stop is not proved. The close returns the
/// error, which names the record, and asks no controller, so no SIGKILL follows. The census of
/// the group's members meets the same record and gives the same error. The device's marker and
/// its row stand beside the group's marker, and the ending step's hold, which meets the same
/// record, leaves all three and holds a row for the group whose stop it did not prove.
#[test]
fn a_census_that_cannot_read_a_record_behind_the_stop_leaves_both_markers_and_sends_no_kill() {
    if !isolated(
        "a_census_that_cannot_read_a_record_behind_the_stop_leaves_both_markers_and_sends_no_kill",
    ) {
        return;
    }
    let place = Place::new("close-census-unread");
    let token = Token::new(KEY);
    mode(&token, "slow");
    let mut entry = entry();
    let mut manifest = entry.clone();
    manifest.insert("deadline", Value::Float(120.0));
    manifest.insert("closes_on_sigterm", Value::Bool(true));
    manifest.insert("grace", Value::Float(0.125));
    manifest.insert("restoration", Value::Null);
    let case = Case::new(&manifest).unwrap();
    let replying = Token::new(KEY);
    let interrupt = Interrupt::new();
    let clocks = Clock {
        now: 1_000_000_000,
        pauses: Vec::new(),
        after_pause: None,
        before_read: None,
        token: &token,
        interrupt: &interrupt,
        stop: true,
        synthetic: true,
        replying: &replying,
        after_request: std::cell::Cell::new(None),
        failing: std::cell::Cell::new(None),
        interrupted: std::cell::Cell::new(false),
    };
    let ready = role("owner", r#"{"ready":"READY"}"#);
    let table = place.proc.as_path();
    let host = place.host(OsStr::new(""));
    let mut lane = Lane::new_over(&host, table, ready, &interrupt, clocks).unwrap();
    let start = Start {
        argv: &args(),
        environ: &vec![(KEY.into(), token.place().into())],
        cwd: None,
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let mut handle = lane.supervise(&case, &mut entry, &start).unwrap();
    let pid = handle.pid();
    let cleanup = Cleanup::new(pid);
    assert!(matches!(handle.ended(), Ok(Ended::Stopped(_))));
    let record = table.join(format!("{}/stat", pid + 1));
    fs::create_dir_all(&record).unwrap();
    let unread = |error: &CustodyError| {
        matches!(error, CustodyError::Unread(path, error)
            if *path == record && error.raw_os_error() == Some(libc::EISDIR))
    };
    let cmd = controller(&replying, "ack");
    let failed = lane
        .close(&case, &mut entry, &handle, Some(&cmd), 5.0)
        .unwrap_err();
    // The walk of the close's stop proof meets the record ahead of the census of the dumped
    // members, so the error is the proof's.
    assert!(
        matches!(&failed, Error::Custody(StopError::Processes(error)) if unread(error)),
        "{failed}"
    );
    assert_eq!(entry.get("stopped"), None);
    assert!(!replying.taken(), "the close asked the controller");
    let members = crate::hardware_run::kill::members_of(table, pid);
    assert!(
        matches!(&members, Err(Error::Processes(error)) if unread(error)),
        "{members:?}"
    );
    let ending = lane.end(&mut handle, &mut entry);
    assert!(
        matches!(&ending, Err(Error::Custody(StopError::Processes(error))) if unread(error)),
        "{ending:?}"
    );
    until(|| status_of(pid) == 'T');
    let sentence = format!("{UNPROVEN}no mappings file names its port");
    let custody = device_custody(&sentence);
    // The hold that returned an error did not establish custody of the group, so the lane
    // holds a row for the group as well, which names the read that failed.
    let group = format!(
        "unknown: the stop of process group {pid} is not proven: {} cannot be read: {}; the \
         group is left for an operator; {sentence}",
        record.display(),
        io::Error::from_raw_os_error(libc::EISDIR)
    );
    assert_eq!(
        lane.held(),
        [(0, Text::from(custody.as_str())), (pid, Text::from(group))]
    );
    assert_eq!(
        place.markers(),
        [format!("{pid}.json"), format!("device-e1-{pid}.json")]
    );
    assert_eq!(device_marker(&place, pid), Some(device_record(&custody)));
    drop(cleanup);
}
