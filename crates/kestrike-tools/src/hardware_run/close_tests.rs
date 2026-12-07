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
        assert_eq!(std::env::var("VERB").unwrap(), "contain");
        let mut output = fs::OpenOptions::new()
            .write(true)
            .open("/proc/self/fd/3")
            .unwrap();
        let (code, bytes): (_, &[u8]) = match name {
            "ack" => (0, b" contained the::case\n"),
            "wrong" => (0, b"contained other"),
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
    let handler = match name.as_str() {
        "clean" | "survivor" | "withheld" => clean as extern "C" fn(i32) as libc::sighandler_t,
        "failed" => failed as extern "C" fn(i32) as libc::sighandler_t,
        _ => libc::SIG_IGN,
    };
    if name == "survivor" {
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
    // SAFETY: `handler` is SIG_IGN or an extern C handler that calls only `_exit`.
    assert_ne!(
        unsafe { libc::signal(libc::SIGTERM, handler) },
        libc::SIG_ERR
    );
    println!("READY");
    fs::write(root.join("armed"), "").unwrap();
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
}

impl Clocks for Clock<'_> {
    fn monotonic_ns(&self) -> io::Result<u64> {
        Ok(self.now)
    }
    fn wall(&self) -> f64 {
        0.0
    }
    fn sleep(&mut self, _: &mut Record<'_>, pause: Duration) -> Result<(), Interrupted> {
        until(|| self.token.place().join("armed").exists());
        if self.stop {
            self.interrupt.record(libc::SIGTERM);
        }
        self.now += u64::try_from(pause.as_nanos()).unwrap();
        thread::sleep(Duration::from_millis(2));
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
        // SAFETY: PR_SET_CHILD_SUBREAPER reads the integer flag and touches no caller memory.
        assert_eq!(
            unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) },
            0
        );
        return true;
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    let token = Token::of(&mut command, OUTER);
    command.args([
        "--exact",
        &format!("hardware_run::close::tests::{name}"),
        "--nocapture",
        "--test-threads=1",
    ]);
    let output = crate::restart::bounded(command, Duration::from_secs(90));
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    token.expect_taken();
    false
}

#[test]
fn controller_answers_and_concurrent_requests() {
    if !isolated("controller_answers_and_concurrent_requests") {
        return;
    }
    let expected = rows("ask");
    thread::scope(|scope| {
        let mut threads = Vec::new();
        for (name, value) in expected.iter() {
            threads.push(scope.spawn(move || {
                let name = name.to_str().unwrap();
                let token = Token::new(KEY);
                let seconds = if name == "timeout" { 0.1 } else { 5.0 };
                let (code, out) = ask(controller(&token, name), seconds, Text::from("contain"), Object::new());
                let Value::Array(row) = value else { unreachable!() };
                assert_eq!(code.map_or(Value::Null, |n| Value::Integer(Integer::from(u64::try_from(n).unwrap()))), row[0]);
                if name == "missing" {
                    assert_eq!(out, format!("unavailable: {}", io::Error::from_raw_os_error(libc::ENOENT)));
                    assert!(matches!(&row[1], Value::String(text) if text.to_str().unwrap().contains("[Errno 2]")));
                } else {
                    assert_eq!(Value::String(Text::from(out)), row[1]);
                    if name != "timeout" { assert_eq!(fs::read(token.place().join("request")).unwrap(), b"{}"); }
                    if token.place().join("controller").exists() { assert_controller_reaped(&token); }
                }
            }));
        }
        for t in threads {
            t.join().unwrap();
        }
    });
    for (mode, expected) in [
        ("helper", (None, "no answer within 3.0 s")),
        ("answer-helper", (Some(0), "early")),
    ] {
        let token = Token::new(KEY);
        let answer = ask(
            controller(&token, mode),
            3.0,
            Text::from("contain"),
            Object::new(),
        );
        assert_eq!((answer.0, answer.1.as_str()), expected);
        let member = pid_at(token.place(), "member");
        until(|| status_of(member) == 'Z');
        reap(i32::try_from(member).unwrap());
        assert_controller_reaped(&token);
    }
    assert_eq!(
        ask(Text::from("'"), 1.0, Text::from("contain"), Object::new()),
        (None, "unavailable: No closing quotation".into())
    );
    let token = Token::new(KEY);
    let cmd = controller(&token, "ack");
    // SAFETY: this isolated process owns the SIGCHLD disposition and has reaped its children.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
    assert_ne!(previous, libc::SIG_ERR);
    let answer = ask(cmd.clone(), 5.0, Text::from("contain"), Object::new());
    assert_eq!(answer.0, None);
    assert!(answer.1.contains("SIGCHLD"), "{answer:?}");
    assert!(!token.taken());
    // SAFETY: the preceding successful call returned the disposition of SIGCHLD in this process.
    assert_ne!(
        unsafe { libc::signal(libc::SIGCHLD, previous) },
        libc::SIG_ERR
    );
    assert_eq!(
        ask(cmd, 5.0, Text::from("contain"), Object::new()).0,
        Some(0)
    );
    assert!(token.taken());
    assert_controller_reaped(&token);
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
}

fn close_row(name: &str, row: &Value) {
    let place = Place::new("case-close");
    let token = Token::new(KEY);
    mode(&token, name);
    let mut case = super::super::lane::tests::case("120");
    case.restoration = json::parse(r#"["repair", null]"#).unwrap();
    let mut entry = entry();
    case.closes_on_sigterm = matches!(
        name,
        "clean" | "withheld" | "failed" | "survivor" | "slow" | "unready"
    );
    case.grace = if name == "slow" { 0.1 } else { 5.0 };
    let interrupt = Interrupt::new();
    let clocks = Clock {
        now: 1_000_000_000,
        token: &token,
        interrupt: &interrupt,
        stop: name != "withheld",
    };
    let role = role(
        "owner",
        match name {
            "unready" => "{}",
            "withheld" => r#"{"ready":"READY","kill":0}"#,
            _ => r#"{"ready":"READY"}"#,
        },
    );
    let synthetic = matches!(name, "not-stopped" | "late-member");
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
    if name == "withheld" {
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
        "timeout" => "timeout",
        "missing" => "missing",
        _ => "ack",
    };
    let cmd = controller(&replying, answer);
    let cmd = match name {
        "empty-controller" => Some(Text::new()),
        "survivor" | "no-controller" => None,
        _ => Some(cmd),
    };
    let seconds = if name == "timeout" { 0.1 } else { 5.0 };
    let start = lane.clocks.now;
    lane.close(&case, &mut entry, &handle, cmd.as_ref(), seconds)
        .unwrap();
    assert_eq!(entry.get("stop"), stop.as_ref());
    assert_eq!(entry.get("custody"), None);
    assert!(lane.held().is_empty());
    let expected = json::line(row).replace("456789", &pid.to_string()).replace(
        "[Errno 2] No such file or directory: '/nonexistent-1826-controller'",
        &io::Error::from_raw_os_error(libc::ENOENT).to_string(),
    );
    let Value::Object(mut expected) = json::parse(&expected).unwrap() else {
        unreachable!()
    };
    if expected.get("close_requested").is_some() {
        expected.insert(
            "close_requested",
            Value::Float(Duration::from_nanos(start).as_secs_f64()),
        );
    }
    if name == "late-member" {
        assert!(lane.clocks.now - start >= 10_000_000_000);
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
        assert!(matches!(held(pid), Ok(Held::Ended(_))));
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
