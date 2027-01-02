//! Each run has its own case and controller start tokens, custody directory and clock. The case
//! role installs its SIGTERM disposition before publishing readiness.
//!
//! The hardware lane script produced the rows in `close_recorded.json` at the commit and the blobs
//! named in the fixture's head. The head's `in_source` member names each expected value these
//! cases state themselves. When replay behavior intentionally differs from a recorded script rule,
//! maintainers remove the rows governed by that rule, identify each removed row and the reason for
//! removal, and set `Family.rows` to the remaining row count; or they keep a row, name the
//! difference under `in_source`, and have the case state each member that differs and compare
//! every other member with the row. The cases also state the fence of a case that
//! outlives its grace, or ends inside it with no clean close and no acknowledged containment,
//! and the row the lane holds for that fence: neither is a member of a recorded row, so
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

/// The sentence that the fence of a ready case carries where the case ended inside its grace with no clean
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

/// The custody text of the lane's fence where it stays for the unproven device stop that
/// `sentence` names, and of its row under group 0.
fn device_custody(sentence: &str) -> String {
    format!("unknown: {sentence}; the host is left for an operator")
}

/// The bytes of the fence `starting-<supervisor>.json` of the case `the::case` as the ending
/// step leaves them where the fence stays with the custody text `custody`, as text: these
/// members and no other. The supervisor is this process, which runs the lane, with its start
/// time, and the record carries the word of a held end. The member
/// `release` stands where the cause is the grace that the ready case outlived, and with no
/// other cause.
fn fence_record(custody: &str) -> String {
    let release = if custody.contains("the ready case outlived its grace behind SIGTERM") {
        " \"release\": \"the case's device functions are shown stopped or the host is \
         contained\","
    } else {
        ""
    };
    format!(
        "{{\"boot\": \"{BOOT}\", \"case\": \"the::case\", \"custody\": \"{custody}\", \
         \"episode\": \"e1\", \"held\": true, \"pgid\": null, \"profile\": \"host-pair\",{release} \
         \"role\": \"owner\", \"supervisor\": {}, \"supervisor_started\": {}}}\n",
        std::process::id(),
        own_start()
    )
}

/// The start time of this process, the twentieth field behind the command of its record in
/// the kernel's process table, which a lane of this process writes into its fence.
fn own_start() -> u64 {
    let record = fs::read_to_string("/proc/self/stat").expect("the record reads");
    let (_, fields) = record
        .rsplit_once(") ")
        .expect("the record holds a command");
    let started = fields.split(' ').nth(19).expect("a start time");
    started.parse().expect("the start time is a number")
}

/// The bytes of the fence of the case `the::case` as the lane's start writes them.
fn fence_of_the_start() -> String {
    format!(
        "{{\"boot\": \"{BOOT}\", \"case\": \"the::case\", \"custody\": \"unknown: the::case was \
         starting when its supervisor ended\", \"episode\": \"e1\", \"pgid\": null, \
         \"profile\": \"host-pair\", \"role\": \"owner\", \"supervisor\": {}, \
         \"supervisor_started\": {}}}\n",
        std::process::id(),
        own_start()
    )
}

/// The name of the lane's fence in a case of this process.
fn fence_name() -> String {
    format!("starting-{}.json", std::process::id())
}

/// The sentence that a close leaves as `device_stop` where the wait of its grace ended with the
/// error that prints as `error`, for an entry with no mappings.
fn grace_unknown(error: &str) -> String {
    unshown(&format!(
        "the outcome of the ready case's grace behind SIGTERM is not known ({error})"
    ))
}

/// The sentence that names the stop of a case's device functions as unproven for the cause
/// `why`, for an entry with no mappings.
fn unshown(why: &str) -> String {
    format!(
        "the stop of the case's device functions is unproven: {why}; no mappings file names its \
         port"
    )
}

/// `fence` returns the bytes of the lane's fence, `starting-<this process>.json`, as text, or
/// none where the custody directory holds no entry of that name. An entry that stands there
/// and does not read as text fails the case: a directory, a file that cannot be read and
/// bytes that are no UTF-8 are no absence, and an admission holds the host for each.
fn fence(place: &Place) -> Option<String> {
    let path = place.custody.join(fence_name());
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        _ => match fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(error) => panic!("the entry at {} reads as text: {error}", path.display()),
        },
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
        // No close was attempted and the step holds the group, so the fence stays.
        let custody = device_custody(&unshown("the ending step holds the case's process group"));
        assert_eq!(lane.held()[0], (0, Text::from(custody.as_str())));
        assert_eq!(lane.held()[1].0, pid);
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
        assert_eq!(fence(&place), Some(fence_record(&custody)), "{name}");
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
        // The close does not know the outcome of the grace: it leaves the fence as the start
        // wrote it, holds no row yet and asks no controller. The ending step, which finds the
        // leader reaped elsewhere, leaves the fence with the close's cause.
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
        // The receipt's member says so at the close's return, as the fence does behind the
        // ending step.
        assert_eq!(
            entry.get("device_stop"),
            Some(&Value::String(Text::from(unknown.as_str()))),
            "{name}"
        );
        let custody = device_custody(&unknown);
        assert_eq!(fence(&place), Some(fence_of_the_start()), "{name}");
        assert!(lane.held().is_empty(), "{name}: {:?}", lane.held());
        assert!(!replying.taken(), "{name}: the close asked the controller");
        let ended = lane.end(&mut handle, &mut entry);
        assert!(
            matches!(&ended, Err(Error::Process(error)) if error.raw_os_error() == Some(libc::ECHILD)),
            "{name}: {ended:?}"
        );
        assert_eq!(fence(&place), Some(fence_record(&custody)), "{name}");
        assert_eq!(lane.held(), [(0, Text::from(custody.as_str()))]);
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
    let left: Vec<(u32, Text)> = silenced
        .iter()
        .map(|(_, custody)| (0, custody.clone()))
        .collect();
    // The close writes no marker and removes none: the fence stands as the start wrote it
    // through every return of the close, and the lane holds no row for it until the ending
    // step. Behind that step the fence stays, with its row under group 0 and its cause in the
    // file, for each row that showed neither a clean close nor an acknowledgement: a case that
    // outlives its grace, a ready case that ends inside its grace with no clean close and whose
    // containment no controller acknowledges, a stop proof that left members running, and a
    // containment that no controller acknowledged. Every other row lifts it: a clean close,
    // and a containment that the controller acknowledged.
    let stays = if name.starts_with("slow") {
        Some(device_custody(&format!("{UNPROVEN}{}", outlives(name).1)))
    } else if matches!(name, "survivor" | "brief-member") {
        Some(device_custody(UNCLEAN))
    } else if name == "not-stopped" {
        Some(device_custody(&unshown(
            "members of the case's process group still ran at the limit of its stop proof",
        )))
    } else if matches!(
        name,
        "wrong"
            | "no-controller"
            | "nonzero"
            | "timeout"
            | "delivered"
            | "signalled"
            | "missing"
            | "empty-controller"
            | "near"
            | "blank"
    ) {
        Some(device_custody(&unshown(
            "no controller acknowledged the case's containment",
        )))
    } else {
        None
    };
    assert_eq!(lane.held(), left);
    assert_eq!(fence(&place), Some(fence_of_the_start()), "{name}");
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
        (&place, stays.as_deref()),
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

/// `check_end` runs the ending step of a row of `close_row` and holds what it leaves: the
/// group's marker and row as the recorded row gives them, and the fence. With `stays`, the
/// custody text of a fence that stays, the fence holds that text with its release and its row
/// stands under group 0 ahead of each row the case took. With none the step lifted the fence:
/// no file of that name stands and the lane holds no row for it.
fn check_end(
    name: &str,
    lane: &mut Lane<'_, Clock<'_>>,
    handle: &mut Supervised,
    entry: &mut Object,
    expected: &Object,
    (place, stays): (&Place, Option<&str>),
    cleanup: &Cleanup,
) {
    let mut left: Vec<(u32, Text)> = stays
        .iter()
        .map(|custody| (0, Text::from(*custody)))
        .collect();
    left.extend(lane.held().iter().cloned());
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
    assert_eq!(fence(place), stays.map(fence_record), "{name}");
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

/// A ready case outlives its grace, so its fence would stay, and the
/// controller then acknowledges the case's containment. The lane reads the built process table,
/// where a stopped second member of the case's group stands through the 20 s behind the
/// acknowledged SIGKILL, on the case's own clock, so the lane leaves the group killed in its own
/// custody. The acknowledgement lifts the fence all the same: the group's row and
/// marker stand alone, with the sentence of `device_stop` behind the custody text.
///
/// The case rejects a release that waits for the group's end, which leaves the fence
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

/// A ready case outlives its grace, and the controller then acknowledges the case's
/// containment, so the lane sends the group its SIGKILL and the built process table shows no
/// member of it. A directory then takes the name of the record of process 1 in that table, so
/// the ending step's census of the group fails, its hold of the group fails on the same read,
/// and the step returns an error. The acknowledgement stands ahead of all of that: the ending
/// step lifts the fence, no file with no process group stands in the custody directory, and
/// the lane holds the row of the group whose stop the hold did not prove, and no other.
///
/// The case rejects a lane that holds the host for the device again where the ending step
/// fails behind an acknowledged containment: it leaves the fence with a row under group 0, or
/// writes a second file with no process group, beside the group's own row.
#[test]
fn a_hold_that_fails_behind_an_acknowledged_containment_leaves_no_fence() {
    if !isolated("a_hold_that_fails_behind_an_acknowledged_containment_leaves_no_fence") {
        return;
    }
    let place = Place::new("close-ack-unheld");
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
    let cmd = controller(&replying, "fixture-ack");
    lane.close(&case, &mut entry, &handle, Some(&cmd), 5.0)
        .unwrap();
    let Some(Value::Object(containment)) = entry.get("containment") else {
        panic!("the entry records the containment: {entry:?}");
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(true)));
    assert_eq!(
        place.markers(),
        [format!("{pid}.json"), fence_name()],
        "the fence stands until the ending step"
    );
    let unread = table.join("1/stat");
    fs::create_dir_all(&unread).unwrap();
    let ended = lane.end(&mut handle, &mut entry);
    assert!(ended.is_err(), "the ending step fails: {ended:?}");
    let unproven = format!("{UNPROVEN}no mappings file names its port");
    let custody = Text::from(format!(
        "unknown: the stop of process group {pid} is not proven: {} cannot be read: Is a \
         directory (os error 21); the group is left for an operator; {unproven}",
        unread.display()
    ));
    assert_eq!(lane.held(), [(pid, custody)]);
    assert_eq!(place.markers(), [format!("{pid}.json")]);
    assert!(lane.unwritten().is_empty(), "{:?}", lane.unwritten());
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
/// the controller does not acknowledge, leaves the host held by the fence. The leader
/// ignores SIGTERM and runs at every sample of its grace; at the reading that finds the grace
/// spent it exits 7, so only the observation behind that reading sees the exit and the close
/// records `exited within grace`. The controller answers for another case with exit 0. The
/// close leaves the fence as the start wrote it and the entry gains no `device_stop`. The
/// ending step then reaps the leader and leaves the fence, with the end with no clean close as
/// its cause in the file and in its row under group 0.
///
/// The case rejects a lane that lifts the fence of a ready case whose leader ended inside its
/// grace with another status than 0: the ending step then frees the host of a case whose
/// device stop nothing has shown.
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
    let row = [(0, Text::from(custody.as_str()))];
    assert_eq!(fence(&place), Some(fence_of_the_start()));
    assert!(lane.held().is_empty(), "{:?}", lane.held());
    lane.end(&mut handle, &mut entry).unwrap();
    assert!(crate::process::tests::released(&cleanup.record));
    assert_eq!(fence(&place), Some(fence_record(&custody)));
    assert_eq!(lane.held(), row);
    drop(cleanup);
}

/// The line by which the next reading of the custody directory reports the lane's fence with
/// the custody text `custody`, which the ending step wrote into it: it ends with the release
/// by a shown stop where the cause is the grace that the ready case outlived, and with the
/// condition of the start's file for every other cause.
fn fence_line(place: &Place, custody: &str) -> String {
    format!(
        "an unknown group of host-pair/owner (episode e1): {custody}; remove {}/{} once {}",
        place.custody.display(),
        fence_name(),
        crate::hardware_run::ending::tests::removal(custody)
    )
}

/// The sentence of a fence that the ending step leaves behind a close that read clean, where
/// the step fails or holds the group, for an entry that names no mappings file.
const UNCONFIRMED: &str = "the stop of the case's device functions is unproven: the close read the ready case's exit 0 inside its grace behind SIGTERM and no other member of its group, and the ending step failed or held the group; no mappings file names its port";

/// The sentence of a fence that the ending step leaves where it read a member of the case's
/// group behind the leader's end that its hold of the group then did not find, for an entry
/// that names no mappings file.
const SEEN: &str = "the stop of the case's device functions is unproven: the ending step read a member of the case's group behind its leader's end; no mappings file names its port";

/// The end of the row of a fence whose cause the ending step could not write into the file.
const OFFLINE: &str =
    "; this cause could not be written into the case's fence, so take this host offline";

/// A ready case exits 0 on SIGTERM inside its grace, and the close's census of the lane's
/// built process table lists no member of its group, so the close reads clean: it asks no
/// containment, leaves the fence as the start wrote it and holds no row. The ending step then
/// does not confirm it. In the row `held` a stopped member's record stands in the table by
/// then, as a member handed on by a fork that both passes of the close's census missed, and
/// the ending step holds the group. In the row `found` the leader left a member that the table
/// never lists: the ending step reaps the leader, and its probe of the kernel finds the member
/// and fails the step. In the row `clock` the group is gone and the ending step's one reading
/// of the clock fails, so the step reaps the leader and returns the clock's error. In the row
/// `seen` a stopped member's record stands in the table at the ending step's first read of the
/// group and is gone ahead of the last read of the step's hold: the hold takes no row, the
/// step reaps the leader and passes, and the member that the step saw once is the cause for
/// which the fence stays. On each
/// road the ending step leaves the fence and holds its row under group 0, with the cause of
/// the unconfirmed close, ahead of its return. In the rows `held` and `found` it writes that
/// cause into the fence. In the row `clock` the boot identity that the fence is written
/// under reads no more by then, so the cause cannot be written: the fence stands with the
/// words of the start, the step's result stays the clock's error, the lane gains no failure
/// of its own, and one line for the error stream names the file. Once the group has gone, the
/// next reading of the custody directory drops the group's marker and still holds the host by
/// the fence.
///
/// The case rejects an ending step that lets the close's clean result stand and lifts the
/// fence: the group's marker is then the only one, and it goes with the group with nothing
/// asked of the device. The row `found` rejects a fence that follows the hold alone, and the
/// row `clock` one that follows a member the step saw. The row `clock` rejects a lane as well
/// in which the failure of a later write stands as the role's failure ahead of the step's own
/// error.
#[test]
fn an_ending_step_that_does_not_confirm_a_clean_close_leaves_the_host_held_behind_the_group_s_end()
{
    let name = "an_ending_step_that_does_not_confirm_a_clean_close_leaves_the_host_held_behind_the_group_s_end";
    if !isolated(name) {
        return;
    }
    let mut left = Vec::new();
    let mut asked = Vec::new();
    for road in ["held", "found", "clock", "seen"] {
        let place = Place::new("close-contradicted");
        let unread = place.scratch.0.join("no-identity");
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
            fence(&place),
            Some(fence_of_the_start()),
            "{road}: the close read clean and left the fence as the start wrote it"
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
            "seen" => {
                // A stopped member's record stands in the table at the step's first read of
                // the group and is gone at the stop proof's reading of the clock, the
                // step's second, ahead of the hold's last read of the group.
                let member = pid + 1;
                let planted = table.join(member.to_string());
                fs::create_dir(&planted).unwrap();
                let record = format!("{member} (case) T 1 {pid} {}4321 0", "0 ".repeat(16));
                fs::write(planted.join("stat"), record).unwrap();
                let reads = std::cell::Cell::new(0);
                lane.clocks.before_read = Some(Box::new(move |_| {
                    reads.set(reads.get() + 1);
                    if reads.get() == 2 {
                        fs::remove_dir_all(&planted).unwrap();
                    }
                }));
                member
            }
            _ => {
                // The step's one reading of the clock fails, and the boot identity that the
                // fence is written under reads no more, so the cause cannot be written.
                lane.clocks.failing.set(Some(0));
                fs::write(&unread, "no identity\n").unwrap();
                lane.boot.clone_from(&unread);
                0
            }
        };
        let ended = lane.end(&mut handle, &mut entry);
        let custody = device_custody(if road == "seen" { SEEN } else { UNCONFIRMED });
        let mut line = fence_line(&place, &custody);
        // The row of a cause that could not be written into the fence ends with the
        // instruction to take the host offline.
        let row = if road == "clock" {
            format!("{custody}{OFFLINE}")
        } else {
            custody.clone()
        };
        let mut rows = vec![(0, Text::from(row.as_str()))];
        if road == "held" {
            ended.unwrap();
            let stopped =
                format!("held: process group {pid} stopped until an operator contains it");
            rows.push((pid, Text::from(stopped)));
            fs::remove_dir_all(table.join(member.to_string())).unwrap();
        } else if road == "seen" {
            // The step passes: the hold found the group gone and took no row for it.
            ended.unwrap();
            assert!(
                crate::process::tests::released(&cleanup.record),
                "the leader is reaped"
            );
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
            // The write of the cause that failed fails nothing and hides nothing: the step's
            // result is the clock's error, the lane has no failure of its own, the fence
            // stands with the words of the start, and one line names the file.
            assert_eq!(lane.first_failure(), None);
            assert_eq!(fence(&place), Some(fence_of_the_start()));
            let unwritten = format!(
                "the cause for which the::case leaves the host held could not be written into \
                 {} under {}: the boot identity at {} is unreadable, so no custody marker can \
                 be written",
                fence_name(),
                place.custody.display(),
                unread.display()
            );
            let noted: Vec<String> = lane.unwritten().iter().map(ToString::to_string).collect();
            assert_eq!(noted, [unwritten]);
            line = format!(
                "an unknown group of host-pair/owner (episode e1): unknown: the::case was \
                 starting when its supervisor ended; remove {}/{} once its case is contained",
                place.custody.display(),
                fence_name()
            );
        }
        drop(cleanup);
        let lines = held_custody(&place.custody, table, &place.boot).unwrap();
        let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
        left.push((road, lines, lane.held().to_vec(), place.markers()));
        asked.push((road, vec![line], rows, vec![fence_name()]));
    }
    assert_eq!(left, asked);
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
/// the error; no `grace`; the fence with the bytes of the start; and no row.
///
/// The leader then ends with status 7, on a cue where it ignored SIGTERM, and the ending step
/// reaps it and passes. `grace_fault` requires behind that reap that the fence stands with one
/// row under group 0, whose cause is the close's. With `unwritable` false the fence holds
/// that cause and its release, and the lane has no line for the error stream. With
/// `unwritable` true the lane's boot path names a file that holds no boot identity from the
/// start's return on, so the cause cannot be written: the fence stands with the bytes of the
/// start, the row reads the same, and one line for the error stream names the file. Last a
/// sweep of another episode asks admission with the place's custody directory, its process
/// table and its own boot identity, and is refused: its line names the fence, with the cause
/// where it was written and with the words of the start where it was not.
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
    let unread = place.scratch.0.join("no-identity");
    if unwritable {
        fs::write(&unread, "no identity\n").unwrap();
        lane.boot.clone_from(&unread);
    }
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
    let recorded = |entry: &Object, at: &str| {
        assert!(!replying.taken(), "{told}, {at}: the controller was asked");
        assert_eq!(entry.get("device_stop"), stated.as_ref(), "{told}, {at}");
        assert_eq!(entry.get("grace"), None, "{told}, {at}");
    };
    recorded(&entry, "at the close's return");
    assert_eq!(
        fence(&place),
        Some(fence_of_the_start()),
        "{told}: the close leaves the fence as the start wrote it"
    );
    assert!(lane.held().is_empty(), "{told}: {:?}", lane.held());
    fs::write(token.place().join("leave"), "").unwrap();
    until(|| held(pid).unwrap() == Held::Ended(7));
    lane.end(&mut handle, &mut entry).unwrap();
    assert!(
        crate::process::tests::released(&cleanup.record),
        "{told}: the ending step reaps the leader"
    );
    recorded(&entry, "behind the reap");
    // Where the cause could not be written into the fence, its row ends with the
    // instruction to take the host offline.
    let row = if unwritable {
        format!("{custody}{OFFLINE}")
    } else {
        custody.clone()
    };
    assert_eq!(
        lane.held(),
        [(0, Text::from(row.as_str()))],
        "{told}: the fence stays with its row"
    );
    let (bytes, lines) = if unwritable {
        let unwritten = format!(
            "the cause for which the::case leaves the host held could not be written into {} \
             under {}: the boot identity at {} is unreadable, so no custody marker can be \
             written",
            fence_name(),
            place.custody.display(),
            unread.display()
        );
        (fence_of_the_start(), vec![unwritten])
    } else {
        (fence_record(&custody), Vec::new())
    };
    assert_eq!(fence(&place), Some(bytes), "{told}: behind the reap");
    let unwritten: Vec<String> = lane.unwritten().iter().map(ToString::to_string).collect();
    assert_eq!(unwritten, lines, "{told}: the lines for the error stream");
    drop(cleanup);
    // A sweep of another episode asks admission with the same custody directory, behind the
    // end of the case's group, and is refused by the fence.
    let cause =
        format!("the outcome of the ready case's grace behind SIGTERM is not known ({printed})");
    let root = place.scratch.0.to_str().expect("the scratch path is UTF-8");
    crate::hardware_run::sweep::tests::fenced_at(root, (!unwritable).then_some(cause.as_str()));
}

/// The reading of the lane's clock that opens the grace of a ready case fails, so the close
/// does not know the outcome of the grace ([`grace_fault`]). The close returns the clock's
/// error, the first it met, asks no controller and leaves the fence as the start wrote it.
/// The ending step then reaps the leader, whose group is empty in the built process table,
/// and leaves the fence with the close's cause and its row.
///
/// The case rejects a lane that lifts the fence behind a close whose grace failed: once the
/// ending step has reaped the group, nothing on the host holds the next sweep. Its reading at
/// the close's return rejects a close that takes the fence away itself.
#[test]
fn an_error_behind_the_sigterm_leaves_the_fence_and_returns_the_first_error() {
    if !isolated("an_error_behind_the_sigterm_leaves_the_fence_and_returns_the_first_error") {
        return;
    }
    grace_fault("close-grace-unknown", Fault::Clock, false);
}

/// The first sleep of the grace of a ready case returns a signal, the third of the three
/// errors by which the wait of a grace ends, beside the clock's and that of the read of the
/// leader's status: the close does not know the outcome of the grace ([`grace_fault`]). It
/// returns the sleep's error, leaves `device_stop` and no `grace`, asks no controller and
/// leaves the fence, which the ending step then leaves with the close's cause and its row.
///
/// The case rejects a lane that holds the host for the clock's error and for the status
/// read's and lifts the fence behind the sleep's: the leader then ends, the ending step reaps
/// it and passes, and nothing holds the host.
#[test]
fn an_interrupted_sleep_in_the_grace_leaves_the_fence_and_returns_the_sleep_s_error() {
    let name = "an_interrupted_sleep_in_the_grace_leaves_the_fence_and_returns_the_sleep_s_error";
    if !isolated(name) {
        return;
    }
    grace_fault("close-grace-interrupted", Fault::Sleep, false);
}

/// The wait of a ready case's grace ends with an error while the boot identity cannot be
/// read, for the clock's fault and for the sleep's ([`grace_fault`] with `unwritable`), so the
/// ending step cannot write the cause into the fence it leaves. The fence is the file of the
/// start and stands with its bytes: the lane holds the one row of the cause, with no
/// instruction, and one line for the role's error stream names the file. A reading of the same
/// custody directory as the admission of a later sweep makes it holds the host by the fence.
///
/// The case rejects a lane whose hold of the host rests on a write at the road that found
/// the stop unproven: with that write failing, the ending step reaps the group and the next
/// admission of the boot finds the host free.
#[test]
fn a_cause_that_cannot_be_written_leaves_the_fence_of_the_start_with_its_row() {
    let name = "a_cause_that_cannot_be_written_leaves_the_fence_of_the_start_with_its_row";
    if !isolated(name) {
        return;
    }
    for fault in [Fault::Clock, Fault::Sleep] {
        grace_fault("close-grace-unwritten", fault, true);
    }
}

/// A ready case outlives its grace, so the stop of its device functions is not shown, and the
/// walk of the stop proof behind the group's SIGSTOP meets a record of the built process table
/// that fails to read with an error that is no absence, a directory at its name: that process
/// may be a member, so the proof gives no list and the stop is not proved. The close returns the
/// error, which names the record, and asks no controller, so no SIGKILL follows. The census of
/// the group's members meets the same record and gives the same error. The ending step's hold,
/// which meets the same record, leaves the fence beside the group's marker, with the outlived
/// grace as its cause in the file and in its row, and holds a row for the group whose stop it
/// did not prove.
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
    assert_eq!(place.markers(), [format!("{pid}.json"), fence_name()]);
    assert_eq!(fence(&place), Some(fence_record(&custody)));
    drop(cleanup);
}
