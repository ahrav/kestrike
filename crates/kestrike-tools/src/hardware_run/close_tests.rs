//! Each run has its own case and controller start tokens, custody directory and clock. The case
//! role installs its SIGTERM disposition before publishing readiness.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::*;
use crate::hardware_run::lane::tests::{Place, entry, role};
use crate::hardware_run::{Ended, Start};
use crate::host_stop::Interrupted;
use crate::json;
use crate::process::Interrupt;
use crate::restart::{Start as Token, started_again};
use crate::shell;

const KEY: &str = "KESTRIKE_CLOSE_START";
const ROLE: &str = "hardware_run::close::tests::child_role";
const OUTER: &str = "KESTRIKE_CLOSE_ROWS";
const LIMIT: Duration = Duration::from_secs(15);

fn rows(name: &str) -> Object {
    let Value::Object(mut doc) = json::parse(include_str!("close_recorded.json")).unwrap() else {
        unreachable!()
    };
    let Some(Value::Object(rows)) = doc.remove(name) else {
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
    // SAFETY: getppid takes no pointers and observes only this process's parent.
    let parent = unsafe { libc::getppid() };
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
            assert!(
                crate::hardware_host::group_running(pid, Path::new("/proc"))
                    .unwrap()
                    .is_empty()
            );
        }
        fs::write(root.join("request"), request).unwrap();
        let verb = std::env::var("VERB").unwrap();
        if let Some(peer) = name.strip_prefix("peer-") {
            assert_eq!(verb, name);
            assert_eq!(
                fs::read_to_string(root.join("request")).unwrap(),
                format!(r#"{{"peer": "{peer}"}}"#)
            );
            let other = fs::read_to_string(root.join("other")).unwrap();
            until(|| Path::new(&other).join("request").exists());
            assert_eq!(std::env::var("CLOSE_PROBE").unwrap(), "inherited");
            assert_eq!(fs::read("inherited").unwrap(), b"caller");
        } else {
            assert_eq!(verb, "contain");
        }
        // SAFETY: getsid with zero reads this process's session ID.
        assert_eq!(
            unsafe { libc::getsid(0) },
            i32::try_from(std::process::id()).unwrap()
        );
        let mut output = fs::OpenOptions::new()
            .write(true)
            .open("/proc/self/fd/3")
            .unwrap();
        let (code, bytes): (_, &[u8]) = match name {
            "ack" => (0, b" contained the::case\n"),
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
            "refusal" => (7, b"contained the::case"),
            "bytes" => (0, b"x\xff"),
            "timeout" => {
                thread::sleep(LIMIT);
                (0, b"late")
            }
            "helper" | "answer-helper" => {
                let err = if name == "helper" {
                    Stdio::from(
                        fs::OpenOptions::new()
                            .write(true)
                            .open("/proc/self/fd/2")
                            .unwrap(),
                    )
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
        std::process::exit(code);
    }
    let unused: libc::c_ulong = 0;
    // SAFETY: PR_SET_PDEATHSIG takes a signal number and three unused c_ulong operands;
    // getppid takes no pointers. A changed parent means the arming window was missed.
    unsafe {
        assert_eq!(
            libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                unused,
                unused,
                unused
            ),
            0
        );
        if libc::getppid() != parent {
            libc::_exit(1);
        }
    }
    let handler = match name.as_str() {
        "clean" | "survivor" | "withheld" => clean as extern "C" fn(i32) as libc::sighandler_t,
        "failed" => failed as extern "C" fn(i32) as libc::sighandler_t,
        "slow" => libc::SIG_IGN,
        _ => libc::SIG_DFL,
    };
    if matches!(name.as_str(), "survivor" | "natural-survivor") {
        let member = Command::new("/bin/sh")
            .args([
                "-c",
                "trap '' TERM; printf armed > member-ready; exec /bin/sleep 30",
            ])
            .current_dir(&root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        leave_for_subreaper(member, &root);
        until(|| root.join("member-ready").exists());
    }
    // SAFETY: `handler` is a disposition constant or an extern C handler that calls only `_exit`.
    assert_ne!(
        unsafe { libc::signal(libc::SIGTERM, handler) },
        libc::SIG_ERR
    );
    if name != "unready" {
        println!("READY");
    }
    fs::write(root.join("armed"), "").unwrap();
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
    token: &'a Token,
    interrupt: &'a Interrupt,
    stop: bool,
    synthetic: bool,
}

impl Clocks for Clock<'_> {
    fn monotonic_ns(&self) -> io::Result<u64> {
        Ok(self.now)
    }
    fn wall(&self) -> f64 {
        0.0
    }
    fn sleep(&mut self, _: &mut Record<'_>, pause: Duration) -> Result<(), Interrupted> {
        if self.stop {
            until(|| self.token.place().join("armed").exists());
            self.interrupt.record(libc::SIGTERM);
        }
        self.now += u64::try_from(pause.as_nanos()).unwrap();
        thread::sleep(if self.synthetic {
            Duration::from_millis(1)
        } else {
            pause
        });
        Ok(())
    }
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
        let zero: libc::c_ulong = 0;
        // SAFETY: PR_SET_CHILD_SUBREAPER takes four c_ulong operands and touches no caller memory.
        assert_eq!(
            unsafe {
                libc::prctl(
                    libc::PR_SET_CHILD_SUBREAPER,
                    1 as libc::c_ulong,
                    zero,
                    zero,
                    zero,
                )
            },
            0
        );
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
    thread::scope(|scope| {
        for (name, value) in expected.iter() {
            scope.spawn(move || {
                let name = name.to_str().unwrap();
                let token = Token::new(KEY);
                let seconds = if name == "timeout" { 0.1 } else { 5.0 };
                let (code, out) = invoke(controller(&token, name), seconds, "contain");
                let Value::Array(row) = value else {
                    unreachable!()
                };
                assert_eq!(
                    code.map_or(Value::Null, |n| Value::Integer(Integer::from(
                        u64::try_from(n).unwrap()
                    ))),
                    row[0]
                );
                let Value::String(want) = &row[1] else {
                    unreachable!()
                };
                assert_eq!(out, local_error_text(want.to_str().unwrap()));
                if !matches!(name, "timeout" | "missing") {
                    assert_eq!(fs::read(token.place().join("request")).unwrap(), b"{}");
                }
                if token.place().join("controller").exists() {
                    assert_controller_reaped(&token);
                }
            });
        }
    });
    let (a, b) = (Token::new(KEY), Token::new(KEY));
    thread::scope(|scope| {
        for (own, other, peer, code, reply) in
            [(&a, &b, "a", 3, "first"), (&b, &a, "b", 4, "second")]
        {
            scope.spawn(move || {
                fs::write(
                    own.place().join("other"),
                    other.place().as_os_str().as_encoded_bytes(),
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
    for (mode, expected) in [
        ("helper", (None, "no answer within 3.0 s")),
        ("answer-helper", (Some(0), "early")),
        ("drained", (None, "no answer within 3.0 s")),
    ] {
        let token = Token::new(KEY);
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
    }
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
    for blank in ["", " \t"] {
        refused(
            blank.into(),
            1.0,
            "/bin/mkdir",
            "the controller command has no words",
        );
        assert!(!Path::new("{}").exists());
    }
    assert_eq!(invoke("/bin/mkdir".into(), 1.0, "positive").0, Some(0));
    assert!(Path::new("{}").is_dir());
    let token = Token::new(KEY);
    let cmd = controller(&token, "ack");
    for window in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.5] {
        refused(
            cmd.clone(),
            window,
            "contain",
            "the controller window must be finite and nonnegative",
        );
        assert!(!token.taken());
    }
    for (window, reason) in [
        (0.0, "no answer within 0.0 s"),
        (
            3e6,
            "unavailable: the controller window exceeds the poll limit",
        ),
    ] {
        let other = Token::new(KEY);
        assert_eq!(
            invoke(controller(&other, "ack"), window, "contain"),
            (None, reason.into())
        );
        if other.place().join("controller").exists() {
            assert_controller_reaped(&other);
        }
    }
    let edge = f64::from(i32::MAX) / 1000.0;
    assert_eq!(
        super::super::controller::poll_millis(edge).unwrap(),
        i32::MAX
    );
    assert!(super::super::controller::poll_millis(edge + 0.001).is_err());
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
    for (name, row) in rows.iter() {
        close_row(name.to_str().unwrap(), row);
    }
    close_row("withheld", rows.get("clean").unwrap());
    close_row("late-member", rows.get("disabled").unwrap());
    close_row("empty-controller", rows.get("no-controller").unwrap());
    close_row("near", rows.get("nonzero").unwrap());
    close_row("blank", rows.get("no-controller").unwrap());
    close_row("natural-survivor", rows.get("survivor").unwrap());
    close_row("natural-clean", rows.get("clean").unwrap());
}

fn close_row(name: &str, row: &Value) {
    let place = Place::new("case-close");
    let token = Token::new(KEY);
    mode(&token, name);
    let mut entry = entry();
    let closes = matches!(
        name,
        "clean" | "withheld" | "failed" | "survivor" | "slow" | "unready"
    );
    let grace = if name == "slow" { 0.1 } else { 5.0 };
    let mut manifest = entry.clone();
    manifest.insert("deadline", Value::Float(120.0));
    manifest.insert("closes_on_sigterm", Value::Bool(closes));
    manifest.insert("grace", Value::Float(grace));
    manifest.insert("restoration", json::parse(r#"["repair",null]"#).unwrap());
    let case = Case::new(&manifest).unwrap();
    assert_eq!(case.grace, grace);
    let synthetic = matches!(name, "not-stopped" | "late-member");
    let interrupt = Interrupt::new();
    let clocks = Clock {
        now: 1_000_000_000,
        token: &token,
        interrupt: &interrupt,
        stop: name != "withheld" && !name.starts_with("natural-"),
        synthetic,
    };
    let role = role(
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
    let mut lane =
        Lane::new_over(&place.host(OsStr::new("")), proc, role, &interrupt, clocks).unwrap();
    let mut handle = lane
        .supervise(
            &case,
            &mut entry,
            &Start {
                argv: &args(),
                environ: &vec![(KEY.into(), token.place().into())],
                cwd: None,
                stdout: place.stdout(),
                stderr: place.stderr(),
            },
        )
        .unwrap();
    let pid = handle.pid();
    let cleanup = Cleanup::new(pid);
    let stop = entry.get("stop").cloned();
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
    if synthetic {
        if name == "late-member" {
            std::os::unix::fs::symlink(format!("/proc/{pid}"), proc.join(pid.to_string())).unwrap();
        }
        let (member, state) = if name == "not-stopped" {
            (pid, "R")
        } else {
            (pid + 1, "Z")
        };
        let dir = proc.join(member.to_string());
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("stat"),
            format!("{member} (case) {state} 1 {pid} {}", "0 ".repeat(17)),
        )
        .unwrap();
    }
    let replying = Token::new(KEY);
    let answer = match name {
        "slow" => "wrong",
        "nonzero" => "refusal",
        "near" => "near",
        "timeout" => "timeout",
        "missing" => "missing",
        _ => "ack",
    };
    let cmd = controller(&replying, answer);
    let cmd = match name {
        "empty-controller" => Some(Text::new()),
        "blank" => Some(Text::from(" \t")),
        "survivor" | "no-controller" => None,
        _ => Some(cmd),
    };
    let seconds = if name == "timeout" { 0.1 } else { 5.0 };
    lane.clocks.now = 1_570_000_000;
    assert_eq!(entry.get("ready").is_some(), name != "unready");
    if name == "natural-survivor" {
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
        let before = entry.clone();
        assert!(matches!(
            lane.close(&case, &mut entry, &handle, cmd.as_ref(), seconds),
            Err(Error::Refused { .. })
        ));
        assert!(matches!(
            lane.contain_or_hold(&case, &mut entry, &handle, cmd.as_ref(), seconds),
            Err(Error::Refused { .. })
        ));
        assert_eq!(entry, before);
        assert!(!replying.taken());
    } else {
        lane.close(&case, &mut entry, &handle, cmd.as_ref(), seconds)
            .unwrap();
    }
    let elapsed = lane.clocks.now - 1_570_000_000;
    if name == "not-stopped" {
        assert_eq!(elapsed, 10_000_000_000);
    }
    if name == "slow" {
        assert!((100_000_000..5_000_000_000).contains(&elapsed));
    }
    assert_eq!(entry.get("stop"), stop.as_ref());
    assert_eq!(entry.get("custody"), None);
    assert!(lane.held().is_empty());
    let expected = local_error_text(&json::line(row).replace("456789", &pid.to_string()));
    let Value::Object(mut expected) = json::parse(&expected).unwrap() else {
        unreachable!()
    };
    if name.starts_with("natural-") {
        expected.remove("close_requested");
        expected.remove("grace");
    }
    if matches!(name, "natural-survivor" | "near" | "blank") {
        let Some(Value::Object(mut c)) = expected.remove("containment") else {
            unreachable!()
        };
        let custody = expected.remove("custody").unwrap();
        let (ack, answer) = match name {
            "near" => (false, "exit 0: contained the::case extra"),
            "blank" => (false, "unavailable: the controller command has no words"),
            _ => (true, "exit 0: contained the::case"),
        };
        c.insert("acknowledged", Value::Bool(ack));
        c.insert("answer", Value::String(Text::from(answer)));
        expected.insert("containment", Value::Object(c));
        if !ack {
            expected.insert("custody", custody);
        }
    }
    if expected.get("close_requested").is_some() {
        expected.insert("close_requested", Value::Float(1.57));
    }
    if name == "late-member" {
        assert!((10_000_000_000..20_000_000_000).contains(&elapsed));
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
    if replying.place().join("controller").exists() {
        assert_controller_reaped(&replying);
    }
    if replying.taken() && name != "timeout" {
        let Some(Value::Object(containment)) = entry.get("containment") else {
            unreachable!()
        };
        assert_eq!(
            fs::read_to_string(replying.place().join("request")).unwrap(),
            json::line(containment.get("requested").unwrap())
        );
    } else {
        assert!(
            matches!(
                name,
                "clean"
                    | "withheld"
                    | "not-stopped"
                    | "missing"
                    | "survivor"
                    | "no-controller"
                    | "empty-controller"
                    | "natural-clean"
                    | "blank"
                    | "timeout"
            ),
            "{name}"
        );
    }
    if name == "survivor" {
        assert_eq!(status_of(pid_at(token.place(), "member")), 'T');
    }
    drop(cleanup);
    if name == "survivor" {
        reap(i32::try_from(pid_at(token.place(), "member")).unwrap());
    }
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
    let pid = handle.pid();
    assert!(!crate::process::tests::released(&cleanup.record));
    let held_row = expected.get("custody");
    if held_row.is_some() && !matches!(name, "survivor" | "late-member") {
        until(|| status_of(pid) == 'T');
    } else {
        let code = match name {
            "clean" | "withheld" | "survivor" | "natural-clean" | "natural-survivor" => 0,
            "failed" => 7,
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
            assert_eq!(lane.held(), &[(pid, custody.clone())]);
            assert_eq!(marker.get("custody"), held_row);
            assert!(!crate::process::tests::released(&cleanup.record));
            if !matches!(name, "survivor" | "late-member") {
                assert_eq!(status_of(pid), 'T');
            }
        }
        None => {
            assert!(lane.held().is_empty());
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
