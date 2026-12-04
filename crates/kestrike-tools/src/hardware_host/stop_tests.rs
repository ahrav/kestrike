//! Each case writes its own process table, boot identity and custody directory in a scratch directory
//! and supplies a per-case clock for reads. A case that sends SIGSTOP starts its child as the leader
//! of a group of its own, with its streams on the null device, and a guard kills that group and reaps
//! the child on every exit.

use std::cell::Cell;
use std::fs;
use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{Custody, Leader, Marked, StopError, group_alive, group_running, stopped};
use crate::hardware_host::Clocks;
use crate::hardware_host::marker::tests::{boot, files, listing, recorded, rows, text};
use crate::host_stop::{Interrupted, Record};
use crate::json::{Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

/// `Scripted` returns successive values from `readings`, then repeats the last value, and counts each
/// reading and each sleep; a sleep returns at once.
struct Scripted {
    readings: Vec<u64>,
    read: Cell<usize>,
    slept: usize,
}

impl Scripted {
    fn new(readings: &[u64]) -> Self {
        Self {
            readings: readings.to_vec(),
            read: Cell::new(0),
            slept: 0,
        }
    }
}

impl Clocks for Scripted {
    fn monotonic_ns(&self) -> io::Result<u64> {
        let at = self.read.get();
        self.read.set(at + 1);
        Ok(self.readings[at.min(self.readings.len() - 1)])
    }

    fn wall(&self) -> f64 {
        0.0
    }

    fn sleep(&mut self, _: &mut Record<'_>, _: Duration) -> Result<(), Interrupted> {
        self.slept += 1;
        Ok(())
    }
}

const SECOND: u64 = 1_000_000_000;

/// `short` writes `<proc>/<pid>/stat` with six fields after the command name and one task record per
/// `tasks` entry, the first at `<proc>/<pid>/task/<pid>/stat`.
fn short(proc: &Path, pid: u32, state: &str, pgid: u32, tasks: &[&str]) {
    let entry = proc.join(pid.to_string());
    fs::create_dir_all(entry.join("task")).expect("the process directory is made");
    let line = |pid: u32, state: &str| format!("{pid} (kestrike) {state} 1 {pgid} {pgid} 0 -1\n");
    fs::write(entry.join("stat"), line(pid, state)).expect("the record is written");
    for (n, state) in tasks.iter().enumerate() {
        let task = pid + 100 * u32::try_from(n).expect("a few tasks");
        let directory = entry.join("task").join(task.to_string());
        fs::create_dir(&directory).expect("the task directory is made");
        fs::write(directory.join("stat"), line(task, state)).expect("the task record is written");
    }
}

/// `full` writes a 23-field member record to `<proc>/<pid>/stat`: the state, the group and the start
/// time at fields 3, 5 and 22, and the same record as its one task.
fn full(proc: &Path, pid: u32, state: &str, pgid: u32, start: u64) {
    let mut fields = vec![state.to_owned(), "1".to_owned(), pgid.to_string()];
    fields.extend(std::iter::repeat_n("0".to_owned(), 16));
    fields.extend([start.to_string(), "0".to_owned()]);
    let record = format!("{pid} (sleep) {}\n", fields.join(" "));
    let task = proc
        .join(pid.to_string())
        .join("task")
        .join(pid.to_string());
    fs::create_dir_all(&task).expect("the task directory is made");
    fs::write(task.join("stat"), &record).expect("the task record is written");
    fs::write(proc.join(pid.to_string()).join("stat"), record).expect("the record is written");
}

fn integers(values: &[u32]) -> Vec<Integer> {
    values
        .iter()
        .map(|&value| Integer::from(u64::from(value)))
        .collect()
}

fn small(value: &Value) -> u32 {
    match value {
        Value::Integer(number) => number.to_string().parse().expect("a small integer"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn state(value: &Value) -> &str {
    match value {
        Value::String(state) => state.to_str().expect("UTF-8"),
        other => panic!("a state, not {other:?}"),
    }
}

fn recorded_tree(proc: &Path, tree: &Value) {
    let Value::Array(members) = tree else {
        panic!("a tree is an array");
    };
    fs::create_dir_all(proc.join("self")).expect("made");
    for member in members {
        let Value::Array(fields) = member else {
            panic!("a member is an array");
        };
        let (pid, pgid) = (small(&fields[0]), small(&fields[2]));
        let Value::Array(states) = &fields[1] else {
            panic!("the states are an array");
        };
        let states: Vec<&str> = states.iter().map(state).collect();
        match states.first() {
            Some(&first) => short(proc, pid, first, pgid, &states),
            None => {
                let entry = proc.join(pid.to_string());
                fs::create_dir_all(&entry).expect("made");
                fs::write(entry.join("stat"), format!("{pid} (kes trike) R 1\n")).expect("written");
            }
        }
    }
}

#[test]
fn every_recorded_tree_lists_the_script_s_running_members_by_ascending_pid() {
    let document = recorded();
    let running = rows(&document, "running");
    assert_eq!(running.len(), 5);
    for (at, row) in running.iter().enumerate() {
        let scratch = Scratch::new("stop-running");
        let proc = scratch.0.join(format!("proc-{at}"));
        recorded_tree(&proc, row.get("tree").expect("a tree"));
        let pgid = small(row.get("pgid").expect("a group"));
        let Some(Value::Array(listed)) = row.get("running") else {
            panic!("the row lists its running members");
        };
        let mut expected: Vec<u32> = listed.iter().map(small).collect();
        expected.sort_unstable();
        assert_eq!(
            group_running(pgid, &proc).expect("read"),
            integers(&expected),
            "row {at}"
        );
    }
}

#[test]
fn a_member_runs_while_any_of_its_tasks_runs() {
    let scratch = Scratch::new("stop-tasks");
    let proc = scratch.0.join("proc");
    fs::create_dir_all(proc.join("self")).expect("made");
    for (pid, states) in [
        (300, ["T", "T"].as_slice()),
        (301, &["T", "R"]),
        (302, &["Z"]),
        (400, &["R"]),
    ] {
        let pgid = if pid < 400 { 300 } else { 400 };
        short(&proc, pid, states[0], pgid, states);
    }
    assert_eq!(group_running(300, &proc).expect("read"), integers(&[301]));
    assert_eq!(group_running(400, &proc).expect("read"), integers(&[400]));
    assert_eq!(group_running(500, &proc).expect("read"), []);
}

#[test]
fn a_listing_of_the_process_table_that_fails_is_an_error_and_a_task_listing_that_fails_counts_none()
{
    let scratch = Scratch::new("stop-listing");
    let proc = scratch.0.join("proc");
    assert!(matches!(
        group_running(7, &proc),
        Err(crate::hardware_host::CustodyError::Processes(_))
    ));
    short(&proc, 7, "T", 7, &[]);
    fs::remove_dir(proc.join("7/task")).expect("removed");
    assert_eq!(
        group_running(7, &proc).expect("read"),
        [],
        "the stopped record alone"
    );
    fs::write(proc.join("8"), "").expect("written");
    fs::create_dir_all(proc.join("9")).expect("made");
    fs::write(proc.join("9/stat"), b"9 (\xff) R 1 7\n").expect("written");
    assert!(matches!(
        group_running(7, &proc),
        Err(crate::hardware_host::CustodyError::Undecodable(_))
    ));
}

type Row<'a> = (u32, &'a str, u32, &'a [&'a str]);

#[test]
fn the_leader_counts_while_its_record_or_a_task_reads_outside_z_and_x_and_every_other_member_counts()
 {
    let scratch = Scratch::new("stop-alive");
    let table = |name: &str, rows: &[Row]| {
        let proc = scratch.0.join(name);
        fs::create_dir_all(&proc).expect("made");
        for &(pid, state, pgid, tasks) in rows {
            short(&proc, pid, state, pgid, tasks);
        }
        proc
    };
    let cases: [(&str, &[Row], bool); 8] = [
        ("none", &[(9, "S", 9, &["S"])], false),
        ("stopped leader", &[(7, "T", 7, &["T"])], true),
        ("zombie leader", &[(7, "Z", 7, &["Z"])], false),
        ("dead leader", &[(7, "X", 7, &[])], false),
        ("first thread ended", &[(7, "Z", 7, &["Z", "S"])], true),
        (
            "a zombie member",
            &[(7, "Z", 7, &["Z"]), (8, "Z", 7, &["Z"])],
            true,
        ),
        ("a member alone", &[(8, "T", 7, &["T"])], true),
        (
            "another group",
            &[(7, "Z", 7, &["Z"]), (8, "S", 9, &["S"])],
            false,
        ),
    ];
    for (name, rows, alive) in cases {
        assert_eq!(
            group_alive(7, 7, &table(name, rows)).expect("read"),
            alive,
            "{name}"
        );
    }
}

#[test]
fn the_proof_reads_once_ahead_of_the_first_walk_and_once_behind_each_walk_that_finds_a_runner() {
    let scratch = Scratch::new("stop-clock");
    let proc = scratch.0.join("proc");
    short(&proc, 7, "T", 7, &["T"]);
    let mut clocks = Scripted::new(&[0]);
    let limit = Duration::from_secs(10);
    assert_eq!(stopped(7, limit, &proc, &mut clocks).expect("walked"), []);
    assert_eq!(
        (clocks.read.get(), clocks.slept),
        (1, 0),
        "a stopped group reads the clock once"
    );
    short(&proc, 8, "R", 7, &["R"]);
    let mut clocks = Scripted::new(&[0, SECOND, 10 * SECOND - 1, 10 * SECOND]);
    assert_eq!(
        stopped(7, limit, &proc, &mut clocks).expect("walked"),
        integers(&[8])
    );
    assert_eq!(
        (clocks.read.get(), clocks.slept),
        (4, 2),
        "the walk ends at the deadline"
    );
    let mut clocks = Scripted::new(&[5 * SECOND]);
    let zero = stopped(7, Duration::ZERO, &proc, &mut clocks).expect("walked");
    assert_eq!(
        (zero, clocks.read.get(), clocks.slept),
        (integers(&[8]), 2, 0)
    );
}

struct Failing;

impl Clocks for Failing {
    fn monotonic_ns(&self) -> io::Result<u64> {
        Err(io::Error::from_raw_os_error(libc::EINVAL))
    }

    fn wall(&self) -> f64 {
        0.0
    }

    fn sleep(&mut self, _: &mut Record<'_>, _: Duration) -> Result<(), Interrupted> {
        Ok(())
    }
}

#[test]
fn a_failed_reading_of_the_clock_is_an_error() {
    let scratch = Scratch::new("stop-failing-clock");
    let proc = scratch.0.join("proc");
    short(&proc, 7, "T", 7, &["T"]);
    let failed = stopped(7, Duration::from_secs(10), &proc, &mut Failing);
    assert!(matches!(failed, Err(StopError::Clock(_))), "{failed:?}");
}

fn custody(scratch: &Scratch, boot: &Path, proc: &Path) -> Custody {
    let (episode, profile, role) = ("proof", "spdk-volume", "owner");
    Custody::new(
        &scratch.0.join("custody"),
        boot,
        proc,
        Text::from(episode),
        Text::from(profile),
        Text::from(role),
    )
}

fn entry(row: &Object, name: &str) -> Object {
    match row.get(name) {
        Some(Value::Object(entry)) => entry.clone(),
        other => panic!("the row's {name} is an object, not {other:?}"),
    }
}

fn replaced(entry: &Object, from: &str, to: &str) -> Object {
    let mut out = Object::new();
    for (key, value) in entry.iter() {
        let value = match value {
            Value::String(text) => Value::String(Text::from(
                text.to_str().expect("UTF-8").replace(from, to).as_str(),
            )),
            other => other.clone(),
        };
        out.insert(key.clone(), value);
    }
    out
}

#[test]
fn every_recorded_custody_row_writes_the_script_s_marker_or_its_sentences() {
    let document = recorded();
    let marked = rows(&document, "custody");
    assert_eq!(marked.len(), 4);
    for row in marked {
        let scratch = Scratch::new("stop-custody");
        let proc = scratch.0.join("proc");
        fs::create_dir(&proc).expect("an empty table");
        let boot = match row.get("readable") {
            Some(Value::Bool(true)) => boot(&scratch),
            _ => scratch.0.join("no-boot"),
        };
        let held = custody(&scratch, &boot, &proc);
        let directory = scratch.0.join("custody");
        let (directory_text, boot_text) = (
            directory.to_str().expect("UTF-8"),
            boot.to_str().expect("UTF-8"),
        );
        let mut case = Object::new();
        case.insert("id", Value::String(Text::from("the::case")));
        if row.get("custody") == Some(&Value::Null) {
            case.insert("custody", Value::String(Text::from("held: x")));
        }
        let given = match row.get("custody") {
            Some(Value::String(given)) => Some(given.clone()),
            _ => None,
        };
        let marked = held
            .mark_custody(1 << 22, &mut case, given.as_ref())
            .expect("marked");
        let failure = match row.get("failure") {
            Some(Value::String(failure)) => Some(
                failure
                    .to_str()
                    .expect("UTF-8")
                    .replace("<custody>", directory_text)
                    .replace("<boot>", boot_text),
            ),
            _ => None,
        };
        let expected = match (row.get("returned"), failure) {
            (Some(Value::Bool(true)), _) => Marked::Written,
            (_, Some(failure)) => Marked::Failed(Text::from(failure.as_str())),
            _ => Marked::Noted,
        };
        assert_eq!(marked, expected);
        let recorded = replaced(
            &replaced(&entry(&row, "entry"), "<custody>", directory_text),
            "<boot>",
            boot_text,
        );
        assert_eq!(case, recorded);
        assert_eq!(listing(&directory), files(&row, directory_text));
    }
}

#[test]
fn a_listing_of_the_table_that_fails_is_named_in_the_entry_s_custody() {
    let scratch = Scratch::new("stop-unlisted");
    let proc = scratch.0.join("no-proc");
    let held = custody(&scratch, &boot(&scratch), &proc);
    let mut case = Object::new();
    case.insert("id", Value::String(Text::from("the::case")));
    case.insert("custody", Value::String(Text::from("held: x")));
    assert_eq!(
        held.mark_custody(7, &mut case, None).expect("marked"),
        Marked::Noted
    );
    let expected = format!(
        "held: x; its marker could not be written under {} ([Errno 2] No such file or directory: '{}'), so take this host offline",
        scratch.0.join("custody").display(),
        proc.display()
    );
    assert_eq!(
        case.get("custody"),
        Some(&Value::String(Text::from(expected.as_str())))
    );
    assert!(!scratch.0.join("custody").exists(), "no marker is written");
}

/// `Guarded` sends SIGKILL to the group whose ID is the child's PID and to the child, then reaps the
/// child, on drop.
struct Guarded(Child);

impl Drop for Guarded {
    fn drop(&mut self) {
        if let Ok(pgid) = libc::pid_t::try_from(self.0.id()) {
            // SAFETY: `killpg` reads its two integer arguments alone. The child's PID stays reserved
            // until the `wait` below reaps it, so `pgid` names the child's group or no group.
            unsafe { libc::killpg(pgid, libc::SIGKILL) };
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `program` with its streams on the null device, in a group whose ID is its PID when `own`
/// holds.
fn started(program: &str, arguments: &[&str], own: bool) -> Guarded {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if own {
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
    }
    Guarded(command.spawn().expect("the child starts"))
}

fn pid_t(pid: u32) -> libc::pid_t {
    libc::pid_t::try_from(pid).expect("a pid")
}

/// Polls `waitid` with `WNOWAIT` for an event of `flags` from `pid`. A matching event remains
/// waitable, and `waited` returns `Some(info.si_code)`; once `bound` has elapsed on the monotonic
/// clock, a poll that finds no event returns `None`.
fn waited(pid: u32, flags: libc::c_int, bound: Duration) -> Option<libc::c_int> {
    let end = Instant::now() + bound;
    loop {
        // SAFETY: An all-zero bit pattern is valid for `siginfo_t`.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let id = libc::id_t::from(pid);
        // SAFETY: `info` is a writable `siginfo_t` that outlives the call.
        let done = unsafe {
            libc::waitid(
                libc::P_PID,
                id,
                &mut info,
                flags | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        assert_eq!(done, 0, "the child is waitable");
        // SAFETY: `waitid` filled `info` for a child event or left it zeroed.
        if unsafe { info.si_pid() } == pid_t(pid) {
            return Some(info.si_code);
        }
        if Instant::now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn hold_row(document: &Object, outcome: &str) -> Object {
    rows(document, "hold")
        .into_iter()
        .find(|row| text(row, "outcome") == outcome)
        .expect("the outcome is recorded")
}

fn masked(text: &str, pid: u32, start: u64) -> String {
    text.replace("<pid+1>", &(pid + 1).to_string())
        .replace("<pid>", &pid.to_string())
        .replace("<start>", &start.to_string())
}

const START: u64 = 4_321;

/// Runs `hold` for `child` using `proc` and clock readings from `readings`, then checks the entry, the
/// held list and the files against the recorded `outcome`.
fn held_as_recorded(
    scratch: &Scratch,
    child: &Child,
    proc: &Path,
    readings: &[u64],
    outcome: &str,
) -> Scripted {
    let document = recorded();
    let row = hold_row(&document, outcome);
    let pid = child.id();
    let boot = boot(scratch);
    let directory = scratch.0.join("custody");
    let _ = fs::remove_dir_all(&directory);
    let mut clocks = Scripted::new(readings);
    let (mut case, mut held) = (Object::new(), Vec::new());
    case.insert("id", Value::String(Text::from("the::case")));
    custody(scratch, &boot, proc)
        .hold(&Leader::new(child), &mut case, &mut held, &mut clocks)
        .expect("held");
    let expected = entry(&row, "entry");
    let next = (pid + 1).to_string();
    let expected = replaced(
        &replaced(&expected, "<pid+1>", &next),
        "<pid>",
        &pid.to_string(),
    );
    assert_eq!(case, expected, "the entry of {outcome}");
    let Some(Value::Array(recorded_held)) = row.get("held") else {
        panic!("the row holds its held list");
    };
    let recorded_held: Vec<(u32, Text)> = recorded_held
        .iter()
        .map(|pair| {
            let Value::Array(pair) = pair else {
                panic!("a pair")
            };
            let group = masked(state(&pair[0]), pid, 0).parse().expect("a group");
            (group, Text::from(masked(state(&pair[1]), pid, 0).as_str()))
        })
        .collect();
    assert_eq!(held, recorded_held, "the held list of {outcome}");
    let files: std::collections::BTreeMap<String, String> = files(&row, "")
        .unwrap_or_default()
        .into_iter()
        .map(|(name, body)| (masked(&name, pid, START), masked(&body, pid, START)))
        .collect();
    assert_eq!(
        listing(&directory).unwrap_or_default(),
        files,
        "the marker of {outcome}"
    );
    clocks
}

fn own_group(child: &Child) -> bool {
    let pid = pid_t(child.id());
    // SAFETY: `getpgid` takes `pid` by value; `getpgrp` takes no arguments. Neither call requires
    // caller-provided memory.
    let (group, ours) = unsafe { (libc::getpgid(pid), libc::getpgrp()) };
    group == pid && group != ours
}

#[test]
fn a_hold_proves_the_group_stopped_before_it_reports_custody() {
    let scratch = Scratch::new("stop-hold");
    let guarded = started("/bin/sleep", &["600"], true);
    let child = &guarded.0;
    assert!(
        own_group(child),
        "the child leads a group other than the test process's"
    );
    let pid = child.id();
    let proc = scratch.0.join("proc");
    full(&proc, pid, "T", pid, START);
    let clocks = held_as_recorded(&scratch, child, &proc, &[0], "held");
    assert_eq!(
        (clocks.read.get(), clocks.slept),
        (1, 0),
        "one walk under the limit"
    );
    let stop = waited(pid, libc::WSTOPPED, Duration::from_secs(10));
    assert_eq!(
        stop,
        Some(libc::CLD_STOPPED),
        "the child stopped and stays waitable"
    );
    assert_eq!(group_running(pid, &proc).expect("read"), []);
    short(&proc, pid + 1, "R", pid, &["R"]);
    let clocks = held_as_recorded(&scratch, child, &proc, &[0, 10 * SECOND], "unknown");
    assert_eq!(
        (clocks.read.get(), clocks.slept),
        (2, 0),
        "the limit passed behind one walk"
    );
    let mut guarded = guarded;
    assert!(
        guarded
            .0
            .try_wait()
            .expect("the child is waitable")
            .is_none(),
        "hold reaps nothing"
    );
}

#[test]
fn a_group_that_ended_gets_no_custody_no_marker_and_no_row() {
    let scratch = Scratch::new("stop-gone");
    let guarded = started("/bin/true", &[], true);
    let pid = guarded.0.id();
    let exit = waited(pid, libc::WEXITED, Duration::from_secs(10));
    assert_eq!(
        exit,
        Some(libc::CLD_EXITED),
        "the child exited and stays unreaped"
    );
    let proc = scratch.0.join("proc");
    full(&proc, pid, "Z", pid, START);
    held_as_recorded(&scratch, &guarded.0, &proc, &[0], "gone");
    assert!(!scratch.0.join("custody").exists(), "no marker is written");
}

#[test]
fn the_stop_reaches_the_group_the_held_child_leads_and_no_other() {
    for own in [true, false] {
        let scratch = Scratch::new("stop-reach");
        let guarded = started("/bin/sleep", &["600"], own);
        assert_eq!(own_group(&guarded.0), own);
        let proc = scratch.0.join("proc");
        fs::create_dir(&proc).expect("an empty table");
        let (mut case, mut held) = (Object::new(), Vec::new());
        case.insert("id", Value::String(Text::from("the::case")));
        custody(&scratch, &boot(&scratch), &proc)
            .hold(
                &Leader::new(&guarded.0),
                &mut case,
                &mut held,
                &mut Scripted::new(&[0]),
            )
            .expect("held");
        let bound = Duration::from_millis(if own { 10_000 } else { 500 });
        let stop = waited(guarded.0.id(), libc::WSTOPPED, bound);
        assert_eq!(stop, own.then_some(libc::CLD_STOPPED), "own group: {own}");
        assert!(held.is_empty(), "an empty table shows no group");
    }
}

#[test]
fn a_leader_that_reads_z_beside_a_stopped_thread_is_held_with_no_member() {
    let scratch = Scratch::new("stop-first-thread");
    let guarded = started("/bin/sleep", &["600"], true);
    assert!(own_group(&guarded.0));
    let pid = guarded.0.id();
    let proc = scratch.0.join("proc");
    full(&proc, pid, "Z", pid, START);
    let thread = proc.join(format!("{pid}/task/{}", pid + 1));
    fs::create_dir_all(&thread).expect("made");
    let record = format!("{} (sleep) T 1 {pid} {pid} 0 -1\n", pid + 1);
    fs::write(thread.join("stat"), record).expect("written");
    let (mut case, mut held) = (Object::new(), Vec::new());
    case.insert("id", Value::String(Text::from("the::case")));
    custody(&scratch, &boot(&scratch), &proc)
        .hold(
            &Leader::new(&guarded.0),
            &mut case,
            &mut held,
            &mut Scripted::new(&[0]),
        )
        .expect("held");
    let custody = format!("held: process group {pid} stopped until an operator contains it");
    assert_eq!(held, [(pid, Text::from(custody.as_str()))]);
    let marker = fs::read_to_string(scratch.0.join(format!("custody/{pid}.json"))).expect("read");
    assert!(marker.contains(r#""members": {}"#), "{marker}");
}
