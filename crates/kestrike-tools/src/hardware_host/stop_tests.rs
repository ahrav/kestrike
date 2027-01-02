//! Each case writes its own process table, boot identity and custody directory in a scratch directory
//! and supplies a per-case clock for reads. A case that sends SIGSTOP starts its child as the leader
//! of a group of its own, with its streams on the null device and SIGKILL as its parent-death signal,
//! and holds it in a guard that kills that group and reaps the child on return and on unwinding while
//! the child is still unreaped.
//!
//! The families `running`, `custody` and `hold` of `stop_recorded.json` hold what the lane script gave
//! on the same tables, entries and children; the document's `recorded` member names the commit and
//! the blob of each file the recorder loaded, and holds the recorder's program. A change that departs
//! by intent from a rule the recorded script held removes the rows that rule decides in the same
//! change and names them there with its reason; the repository's history keeps the rows.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{
    Custody, Leader, Marked, StopError, dumping, group_alive, group_dumping, group_running,
    refused, stop_proved, stopped,
};
use crate::hardware_host::marker::tests::{
    boot, decoded, files, listing, parsed, recorded, rows, text,
};
use crate::hardware_host::probe::{alone, chosen, finished, sigchld};
use crate::hardware_host::registry::recording;
use crate::hardware_host::{Clocks, CustodyError, POLL};
use crate::host_stop::{Interrupted, Record, Signal};
use crate::json::{Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::process::tests::Held;
use crate::process::{SIGCHLD_IGNORED, SIGCHLD_NOCLDWAIT};
use crate::text::Text;

type Hook = Box<dyn FnMut(usize)>;

/// `Scripted` returns `EINVAL` for the reading at index `fail_at`; at every other index it calls
/// `on_read` with the index, then gives the value of `readings` there and panics past their end, so
/// a proof that reads more often than its case expects fails where it would loop. At each sleep it
/// asserts a [`POLL`] length, an unarmed record and a reading since the sleep before, calls
/// `on_sleep` with the number of earlier sleeps and returns at once, with `Interrupted` where
/// `interrupt` holds a signal.
struct Scripted {
    readings: Vec<u64>,
    read: Cell<usize>,
    slept: usize,
    read_at_sleep: usize,
    fail_at: Option<usize>,
    interrupt: Option<Signal>,
    on_read: RefCell<Hook>,
    on_sleep: Hook,
}

impl Scripted {
    fn new(readings: &[u64]) -> Self {
        Self {
            readings: readings.to_vec(),
            read: Cell::new(0),
            slept: 0,
            read_at_sleep: 0,
            fail_at: None,
            interrupt: None,
            on_read: RefCell::new(Box::new(|_| {})),
            on_sleep: Box::new(|_| {}),
        }
    }
}

impl Clocks for Scripted {
    fn monotonic_ns(&self) -> io::Result<u64> {
        let at = self.read.get();
        self.read.set(at + 1);
        if self.fail_at == Some(at) {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        (self.on_read.borrow_mut())(at);
        let reading = self.readings.get(at).copied();
        Ok(reading.unwrap_or_else(|| panic!("reading {at} lies past the script")))
    }

    fn wall(&self) -> f64 {
        0.0
    }

    fn sleep(&mut self, record: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        assert_eq!(length, POLL, "each sleep is one poll");
        assert!(!record.is_armed(), "the proof's record stays unarmed");
        assert!(
            self.read.get() > self.read_at_sleep,
            "a reading stands between two sleeps"
        );
        self.read_at_sleep = self.read.get();
        (self.on_sleep)(self.slept);
        self.slept += 1;
        self.interrupt
            .map_or(Ok(()), |signal| Err(Interrupted(signal)))
    }
}

const SECOND: u64 = 1_000_000_000;

const ORIGIN: u64 = 1_000 * SECOND;

const POLL_NS: u64 = 50_000_000;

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

/// `spelled` writes a 23-field member record to `<proc>/<pid>/stat` with `group` and `start` as the
/// text of fields 5 and 22, and the same record as its one task.
fn spelled(proc: &Path, pid: u32, state: &str, group: &str, start: &str) {
    let mut fields = vec![state.to_owned(), "1".to_owned(), group.to_owned()];
    fields.extend(std::iter::repeat_n("0".to_owned(), 16));
    fields.extend([start.to_owned(), "0".to_owned()]);
    let record = format!("{pid} (sleep) {}\n", fields.join(" "));
    let task = proc
        .join(pid.to_string())
        .join("task")
        .join(pid.to_string());
    fs::create_dir_all(&task).expect("the task directory is made");
    fs::write(task.join("stat"), &record).expect("the task record is written");
    fs::write(proc.join(pid.to_string()).join("stat"), record).expect("the record is written");
}

fn full(proc: &Path, pid: u32, state: &str, pgid: u32, start: u64) {
    spelled(proc, pid, state, &pgid.to_string(), &start.to_string());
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

fn member<'a>(row: &'a Object, name: &str) -> &'a Value {
    row.get(name)
        .unwrap_or_else(|| panic!("the row holds no {name}"))
}

/// `raised` is the class and the message of the exception a row records, or `None` for a null
/// `raises`.
fn raised(row: &Object) -> Option<(String, String)> {
    match member(row, "raises") {
        Value::Null => None,
        Value::Object(raises) => Some((text(raises, "class"), text(raises, "text"))),
        other => panic!("the row's raises is an object or null, not {other:?}"),
    }
}

/// `raised_as` says whether `error` is the tool's error where the script raises an exception of
/// `class` with the message `said`: a `KeyError` names the entry's absent member, a `TypeError` the
/// entry's `custody` of another kind than text, a `ValueError` the field that reads as no integer, a
/// `FileNotFoundError` the table that cannot be listed, and a `UnicodeDecodeError` the record that is
/// no UTF-8.
fn raised_as(class: &str, said: &str, error: &StopError) -> bool {
    match (class, said, error) {
        ("KeyError", "'custody'", StopError::Entry(member)) => *member == "custody",
        ("KeyError", "'id'", StopError::Entry(member)) => *member == "id",
        ("TypeError", _, StopError::Entry(member)) => *member == "custody",
        ("ValueError", said, StopError::Processes(CustodyError::Number(field))) => {
            let literal = format!("invalid literal for int() with base 10: {}", field.repr());
            said == literal
        }
        ("FileNotFoundError", _, StopError::Processes(CustodyError::Processes(error))) => {
            error.kind() == io::ErrorKind::NotFound
        }
        ("UnicodeDecodeError", _, StopError::Processes(CustodyError::Undecodable(_))) => true,
        _ => false,
    }
}

/// The families of the document behind its head, each with the count of its rows.
const FAMILIES: [(&str, usize); 6] = [
    ("markers", 6),
    ("refused", 3),
    ("dead", 13),
    ("running", 8),
    ("custody", 8),
    ("hold", 6),
];

#[test]
fn the_document_names_its_recording_and_holds_each_family_s_rows() {
    let document = recorded();
    let in_source = [
        "a_refused_stop_passes_over_a_missing_group_and_names_every_other_error",
        "raised_as",
    ];
    recording(member(&document, "recorded"), &in_source).expect("the head holds");
    let families: Vec<(String, usize)> = document
        .iter()
        .skip(1)
        .map(|(name, _)| {
            let name = name.to_str().expect("UTF-8").to_owned();
            let count = rows(&document, &name).len();
            (name, count)
        })
        .collect();
    let expected: Vec<(String, usize)> = FAMILIES
        .iter()
        .map(|(name, count)| ((*name).to_owned(), *count))
        .collect();
    assert_eq!(families, expected);
}

#[test]
fn every_recorded_tree_lists_the_script_s_running_members_by_ascending_pid() {
    let document = recorded();
    let running = rows(&document, "running");
    assert_eq!(running.len(), 8);
    let mut refused = 0;
    for (at, row) in running.iter().enumerate() {
        let scratch = Scratch::new("stop-running");
        let proc = scratch.0.join(format!("proc-{at}"));
        match text(row, "table").as_str() {
            "present" => {
                recorded_tree(&proc, member(row, "tree"));
                let Value::Object(raw) = member(row, "raw") else {
                    panic!("the raw records are an object");
                };
                for (pid, _) in raw.iter() {
                    let pid = pid.to_str().expect("UTF-8");
                    fs::create_dir(proc.join(pid)).expect("made");
                    fs::write(proc.join(pid).join("stat"), decoded(&text(raw, pid)))
                        .expect("written");
                }
            }
            "absent" => {}
            other => panic!("row {at}: no table {other}"),
        }
        let pgid = small(member(row, "pgid"));
        match (
            member(row, "running"),
            raised(row),
            group_running(pgid, &proc),
        ) {
            (Value::Array(listed), None, Ok(found)) => {
                let listed: Vec<u32> = listed.iter().map(small).collect();
                assert_eq!(found, integers(&listed), "row {at}");
            }
            (Value::Null, Some((class, said)), Err(error)) => {
                refused += 1;
                let error = StopError::Processes(error);
                assert!(raised_as(&class, &said, &error), "row {at}: {error:?}");
            }
            other => panic!("row {at}: {other:?}"),
        }
    }
    assert_eq!(refused, 3);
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
        (303, &["Z", "S"]),
        (304, &["Z", "T"]),
        (400, &["R"]),
    ] {
        let pgid = if pid < 400 { 300 } else { 400 };
        short(&proc, pid, states[0], pgid, states);
    }
    assert_eq!(
        group_running(300, &proc).expect("read"),
        integers(&[301, 303])
    );
    assert_eq!(group_running(400, &proc).expect("read"), integers(&[400]));
    assert_eq!(group_running(500, &proc).expect("read"), []);
}

/// A member whose `status` holds `CoreDumping: 1` is at rest once each of its tasks reads `S`, `I`
/// or a stopped state, and runs while a task reads `D` or `R`; without that line the same sleeping
/// tasks run. For a member with `CoreDumping: 1`, [`dumping`] returns `Some` of field 52's low
/// seven bits, or `Some(0)` if the field is absent. With `CoreDumping: 0`, it returns `None`.
#[test]
fn a_member_the_kernel_dumps_is_at_rest_once_its_tasks_sleep() {
    let scratch = Scratch::new("stop-dumping");
    let proc = scratch.0.join("proc");
    fs::create_dir_all(&proc).expect("made");
    for (pid, states, marked) in [
        (600, ["S", "I"].as_slice(), true),
        (601, &["S", "D"], true),
        (602, &["R"], true),
        (603, &["S", "I"], false),
    ] {
        short(&proc, pid, states[0], 600, states);
        let flag = if marked { 1 } else { 0 };
        let status = format!("Name:\tcase\nCoreDumping:\t{flag}\n");
        fs::write(proc.join(pid.to_string()).join("status"), status).expect("written");
    }
    assert_eq!(
        group_running(600, &proc).expect("read"),
        integers(&[601, 602, 603])
    );
    assert_eq!(dumping(600, &proc).expect("read"), Some(0));
    assert_eq!(dumping(603, &proc).expect("read"), None);
    assert_eq!(dumping(999, &proc).expect("read"), None);
    full(&proc, 700, "S", 700, START);
    let record = fs::read_to_string(proc.join("700/stat")).expect("read");
    let long = format!("{} {}\n", record.trim_end(), ["0"; 28].join(" ") + " 139");
    fs::write(proc.join("700/stat"), long).expect("written");
    fs::write(proc.join("700/status"), "CoreDumping:\t1\n").expect("written");
    assert_eq!(dumping(700, &proc).expect("read"), Some(11));
    assert_eq!(group_dumping(700, &proc).expect("read"), integers(&[700]));
    assert_eq!(group_dumping(600, &proc).expect("read"), []);
}

#[test]
fn the_stopped_line_names_the_runners_then_the_dumped_members_then_the_step() {
    let (runners, dumped) = (integers(&[7, 9]), integers(&[8]));
    for (running, dumped, line) in [
        (
            &runners[..],
            &dumped[..],
            "members [7, 9] still running 10.0 s after SIGSTOP",
        ),
        (
            &[],
            &dumped[..],
            "every member but [8], whose core the kernel still dumps, stopped before the step",
        ),
        (&[], &[], "every member stopped before the step"),
    ] {
        assert_eq!(stop_proved(running, dumped, "the step"), Text::from(line));
    }
}

#[test]
fn a_failed_listing_of_the_table_is_an_error_and_a_task_list_that_is_absent_counts_none() {
    let scratch = Scratch::new("stop-listing");
    let proc = scratch.0.join("proc");
    assert!(matches!(
        group_running(7, &proc),
        Err(CustodyError::Processes(_))
    ));
    short(&proc, 7, "T", 7, &[]);
    fs::remove_dir(proc.join("7/task")).expect("removed");
    assert_eq!(
        group_running(7, &proc).expect("read"),
        [],
        "the stopped record alone"
    );
    short(&proc, 10, "R", 7, &[]);
    fs::remove_dir(proc.join("10/task")).expect("removed");
    short(&proc, 11, "X", 7, &["X"]);
    assert_eq!(
        group_running(7, &proc).expect("read"),
        integers(&[10]),
        "a running record whose tasks cannot be listed runs, and a dead member does not"
    );
    // An entry under a PID's name that is no directory: the read of its record fails with
    // `ENOTDIR`, which is no absence, so the walk gives no list and names the record.
    fs::write(proc.join("8"), "").expect("written");
    let failed = group_running(7, &proc);
    assert!(
        matches!(&failed, Err(CustodyError::Unread(path, error))
            if *path == proc.join("8/stat") && error.raw_os_error() == Some(libc::ENOTDIR)),
        "{failed:?}"
    );
    fs::remove_file(proc.join("8")).expect("removed");
    fs::create_dir_all(proc.join("9")).expect("made");
    fs::write(proc.join("9/stat"), b"9 (x) R 1 7 \xff\n").expect("written");
    assert!(matches!(
        group_running(7, &proc),
        Err(CustodyError::Undecodable(_))
    ));
    fs::write(proc.join("9/stat"), b"9 (\xff) R 1 7\n").expect("written");
    assert_eq!(group_running(7, &proc).expect("read"), integers(&[9, 10]));
}

/// `arabic` spells `value` in the Arabic-Indic digits U+0660 to U+0669.
fn arabic(value: u32) -> String {
    value
        .to_string()
        .chars()
        .map(|digit| char::from_u32(0x660 + digit.to_digit(10).expect("a digit")).expect("a digit"))
        .collect()
}

#[test]
fn a_group_field_that_is_no_integer_is_an_error_and_one_of_unicode_digits_reads_as_python_s_int() {
    let scratch = Scratch::new("stop-number");
    let child = started("/bin/sleep", &["600"], 0);
    let leader = Leader::new(&child).expect("the child leads its group");
    let pgid = child.id();
    let proc = scratch.0.join("proc");
    let member = proc.join((pgid + 1).to_string());
    fs::create_dir_all(&member).expect("made");
    let record = format!("{} (k) R 1 {}\n", pgid + 1, arabic(pgid));
    fs::write(member.join("stat"), record).expect("written");
    assert_eq!(
        group_running(pgid, &proc).expect("read"),
        integers(&[pgid + 1])
    );
    assert!(group_alive(&leader, &proc).expect("read"));
    fs::write(member.join("stat"), format!("{} (k) R 1 x\n", pgid + 1)).expect("written");
    for failed in [
        group_running(pgid, &proc).map(|_| ()),
        group_alive(&leader, &proc).map(|_| ()),
    ] {
        assert!(
            matches!(&failed, Err(CustodyError::Number(field)) if *field == "x"),
            "{failed:?}"
        );
    }
    for empty in [
        group_running(pgid, Path::new("")).map(|_| ()),
        group_alive(&leader, Path::new("")).map(|_| ()),
    ] {
        assert!(
            matches!(&empty, Err(CustodyError::Processes(error)) if error.kind() == io::ErrorKind::InvalidInput),
            "{empty:?}"
        );
    }
}

/// `Row` holds a process's PID offset, state, process group ID offset and task states, in that order;
/// both offsets are relative to the held leader's PID.
type Row<'a> = (u32, &'a str, u32, &'a [&'a str]);

#[test]
fn the_leader_counts_while_its_record_or_a_task_reads_outside_z_and_x_and_every_other_member_counts()
 {
    let scratch = Scratch::new("stop-alive");
    let child = started("/bin/sleep", &["600"], 0);
    let leader = Leader::new(&child).expect("the child leads its group");
    let pid = child.id();
    let table = |name: &str, rows: &[Row]| {
        let proc = scratch.0.join(name);
        fs::create_dir_all(&proc).expect("made");
        for &(at, state, group, tasks) in rows {
            short(&proc, pid + at, state, pid + group, tasks);
        }
        proc
    };
    let cases: [(&str, &[Row], bool); 10] = [
        ("none", &[(2, "S", 2, &["S"])], false),
        ("stopped leader", &[(0, "T", 0, &["T"])], true),
        ("stopped leader with no task", &[(0, "T", 0, &[])], true),
        ("a state of two letters", &[(0, "ZX", 0, &["ZX"])], true),
        ("zombie leader", &[(0, "Z", 0, &["Z"])], false),
        ("dead leader", &[(0, "X", 0, &[])], false),
        ("first thread ended", &[(0, "Z", 0, &["Z", "S"])], true),
        (
            "a zombie member",
            &[(0, "Z", 0, &["Z"]), (1, "Z", 0, &["Z"])],
            true,
        ),
        ("a member alone", &[(1, "T", 0, &["T"])], true),
        (
            "another group",
            &[(0, "Z", 0, &["Z"]), (1, "S", 2, &["S"])],
            false,
        ),
    ];
    for (name, rows, alive) in cases {
        assert_eq!(
            group_alive(&leader, &table(name, rows)).expect("read"),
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
    let mut clocks = Scripted::new(&[
        ORIGIN,
        ORIGIN + SECOND,
        ORIGIN + 9 * SECOND,
        ORIGIN + 10 * SECOND,
    ]);
    assert_eq!(
        stopped(7, limit, &proc, &mut clocks).expect("walked"),
        integers(&[8])
    );
    assert_eq!(
        (clocks.read.get(), clocks.slept),
        (4, 2),
        "the walk ends at the deadline"
    );
    let mut clocks = Scripted::new(&[0, 11 * SECOND]);
    let past = stopped(7, limit, &proc, &mut clocks).expect("walked");
    assert_eq!(
        (past, clocks.read.get(), clocks.slept),
        (integers(&[8]), 2, 0)
    );
    let mut clocks = Scripted::new(&[5 * SECOND, 5 * SECOND]);
    let zero = stopped(7, Duration::ZERO, &proc, &mut clocks).expect("walked");
    assert_eq!(
        (zero, clocks.read.get(), clocks.slept),
        (integers(&[8]), 2, 0)
    );
}

fn restate(proc: &Path, pid: u32, state: &str, pgid: u32) {
    let entry = proc.join(pid.to_string());
    let line = format!("{pid} (kestrike) {state} 1 {pgid} {pgid} 0 -1\n");
    fs::write(entry.join("stat"), &line).expect("the record is written");
    let task = entry.join("task").join(pid.to_string()).join("stat");
    fs::write(task, line).expect("the task record is written");
}

#[test]
fn each_walk_reads_the_table_as_it_stands_then() {
    let scratch = Scratch::new("stop-walks");
    let proc = scratch.0.join("proc");
    short(&proc, 7, "T", 7, &["T"]);
    short(&proc, 8, "R", 7, &["R"]);
    let limit = Duration::from_secs(10);
    let table = proc.clone();
    let mut clocks = Scripted::new(&[0, SECOND]);
    clocks.on_sleep = Box::new(move |_| restate(&table, 8, "T", 7));
    assert_eq!(stopped(7, limit, &proc, &mut clocks).expect("walked"), []);
    assert_eq!(
        (clocks.read.get(), clocks.slept),
        (2, 1),
        "a second walk sees the stop"
    );
    short(&proc, 9, "R", 7, &["R"]);
    restate(&proc, 8, "R", 7);
    let table = proc.clone();
    let mut clocks = Scripted::new(&[0, SECOND, 10 * SECOND]);
    clocks.on_sleep = Box::new(move |_| restate(&table, 8, "T", 7));
    assert_eq!(
        stopped(7, limit, &proc, &mut clocks).expect("walked"),
        integers(&[9]),
        "the last walk's list"
    );
    assert_eq!((clocks.read.get(), clocks.slept), (3, 1));
    // Member 9 stops at the reading that stands at the limit, behind the one walk that listed it
    // as running. The proof's answer is the list of a walk behind that reading, which is empty; a
    // proof that returns the earlier walk's list names a member that had stopped. The added walk
    // reads no clock and no sleep precedes it.
    let table = proc.clone();
    let mut clocks = Scripted::new(&[0, 10 * SECOND]);
    clocks.on_read = RefCell::new(Box::new(move |at| {
        if at == 1 {
            restate(&table, 9, "T", 7);
        }
    }));
    assert_eq!(
        stopped(7, limit, &proc, &mut clocks).expect("walked"),
        [],
        "a walk behind the reading at the limit sees the stop"
    );
    assert_eq!((clocks.read.get(), clocks.slept), (2, 0));
    // A record whose group field cannot be read stands at the reading at the limit, behind a
    // walk that listed member 9 as running. The last walk's error is the proof's answer; a proof
    // that answers with the earlier walk's list names a member from a table it could not read.
    restate(&proc, 9, "R", 7);
    let table = proc.clone();
    let mut clocks = Scripted::new(&[0, 10 * SECOND]);
    clocks.on_read = RefCell::new(Box::new(move |at| {
        if at == 1 {
            let record = table.join("9").join("stat");
            fs::write(record, "9 (kestrike) R 1 x\n").expect("the record is written");
        }
    }));
    let failed = stopped(7, limit, &proc, &mut clocks);
    assert!(
        matches!(&failed, Err(StopError::Processes(CustodyError::Number(field))) if *field == "x"),
        "{failed:?}"
    );
    assert_eq!((clocks.read.get(), clocks.slept), (2, 0));
}

/// `reaped_at` puts at `record` a link to the record of a process of the kernel's table that
/// has been reaped. It starts a child, opens the child's record while the child is unreaped,
/// reaps the child and links `record` to that descriptor, which it returns open: the link reads
/// while the caller keeps the file. A read through the link opens the same record, and the
/// kernel fails it with `ESRCH`: the process is gone, and its number names nothing the read
/// could reach.
fn reaped_at(record: &Path) -> fs::File {
    use std::os::fd::AsRawFd;
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", ":"])
        .spawn()
        .expect("a child starts");
    let kept = fs::File::open(format!("/proc/{}/stat", child.id()));
    let kept = kept.expect("the child's record opens");
    child.wait().expect("the child is reaped");
    fs::remove_file(record).expect("the record is removed");
    std::os::unix::fs::symlink(format!("/proc/self/fd/{}", kept.as_raw_fd()), record)
        .expect("the link takes the record's name");
    let read = fs::read(record).expect_err("the read of a reaped process's record fails");
    assert_eq!(read.raw_os_error(), Some(libc::ESRCH), "{read}");
    kept
}

/// A member that ran at the walk ahead of the limit and whose record cannot be read at the limit,
/// for another cause than its absence, refuses the proof. Each row stands member 9 as running
/// beside the stopped leader 7 and changes the table at the reading that stands at the limit,
/// behind the one walk that listed 9 as running. The first row puts a directory where the
/// member's record stood, whose read the kernel fails with `EISDIR`. The second restates the
/// member as stopped and puts a directory where the record of its one task stood. The third
/// restates the member as stopped and puts a file where its task list stood, whose listing the
/// kernel fails with `ENOTDIR`. Each is an error of the last walk that names the path of the read
/// that failed ([`CustodyError::Unread`]) with the kernel's number.
///
/// The case rejects a proof that takes a read that failed for a member or a task that is gone:
/// its last walk lists no running member in each row, which reads as every member stopped, and
/// the close then asks the controller. The control rows change the table at that reading to
/// what a read finds absent, and each leaves an empty list and a proof that passes. The first
/// removes the member's entry whole. The second keeps the member's directory and removes its
/// record alone, and the third restates the member as stopped and removes the record of its one
/// task alone, so the walk lists the member's name and the read finds no record. The last two
/// put a link to a record of the kernel's table whose process has been reaped at the member's
/// record and at its task's ([`reaped_at`]): the kernel fails the read with `ESRCH`, as it does
/// for a process that ends between a listing and a read.
///
/// The control rows reject a proof that takes an absent record for a fault: one that fails on a
/// record missing under a listed name, which the first row alone never reads, and one that takes
/// `ENOENT` alone for absence.
#[test]
fn a_record_that_cannot_be_read_at_the_limit_for_another_cause_than_absence_refuses_the_proof() {
    // A change gives back the file whose descriptor its link names, and the row keeps it
    // until its proof has returned.
    type Change = fn(&Path) -> Option<fs::File>;
    // A row's name, its change and, where the proof is refused, the path under the table of
    // the read that failed with the kernel's number for it.
    type Row = (&'static str, Change, Option<(&'static str, i32)>);
    let member: Change = |proc| {
        let record = proc.join("9/stat");
        fs::remove_file(&record).expect("the member's record is removed");
        fs::create_dir(&record).expect("a directory takes the record's name");
        None
    };
    let task: Change = |proc| {
        restate(proc, 9, "T", 7);
        let record = proc.join("9/task/9/stat");
        fs::remove_file(&record).expect("the task's record is removed");
        fs::create_dir(&record).expect("a directory takes the task record's name");
        None
    };
    let tasks: Change = |proc| {
        restate(proc, 9, "T", 7);
        let list = proc.join("9/task");
        fs::remove_dir_all(&list).expect("the task list is removed");
        fs::write(&list, "").expect("a file takes the task list's name");
        None
    };
    let gone: Change = |proc| {
        fs::remove_dir_all(proc.join("9")).expect("the member goes");
        None
    };
    let record_gone: Change = |proc| {
        fs::remove_file(proc.join("9/stat")).expect("the member's record is removed");
        None
    };
    let task_gone: Change = |proc| {
        restate(proc, 9, "T", 7);
        fs::remove_file(proc.join("9/task/9/stat")).expect("the task's record is removed");
        None
    };
    let record_reaped: Change = |proc| Some(reaped_at(&proc.join("9/stat")));
    let task_reaped: Change = |proc| {
        restate(proc, 9, "T", 7);
        Some(reaped_at(&proc.join("9/task/9/stat")))
    };
    let rows: [Row; 8] = [
        ("member", member, Some(("9/stat", libc::EISDIR))),
        ("task", task, Some(("9/task/9/stat", libc::EISDIR))),
        ("tasks", tasks, Some(("9/task", libc::ENOTDIR))),
        ("gone", gone, None),
        ("record-gone", record_gone, None),
        ("task-gone", task_gone, None),
        ("record-reaped", record_reaped, None),
        ("task-reaped", task_reaped, None),
    ];
    let mut wrong = Vec::new();
    for (name, change, refusal) in rows {
        let scratch = Scratch::new("stop-unread");
        let proc = scratch.0.join(name);
        short(&proc, 7, "T", 7, &["T"]);
        short(&proc, 9, "R", 7, &["R"]);
        assert_eq!(
            group_running(7, &proc).expect("the table reads ahead of the limit"),
            integers(&[9]),
            "{name}: the member runs at the walk ahead of the limit"
        );
        let table = proc.clone();
        let mut clocks = Scripted::new(&[0, 10 * SECOND]);
        let mut kept = Vec::new();
        clocks.on_read = RefCell::new(Box::new(move |at| {
            if at == 1 {
                kept.extend(change(&table));
            }
        }));
        let proved = stopped(7, Duration::from_secs(10), &proc, &mut clocks);
        assert_eq!((clocks.read.get(), clocks.slept), (2, 0), "{name}");
        match (refusal, &proved) {
            (None, Ok(running)) if running.is_empty() => {}
            (
                Some((read, number)),
                Err(StopError::Processes(CustodyError::Unread(path, error))),
            ) if *path == proc.join(read) && error.raw_os_error() == Some(number) => {}
            _ => wrong.push(format!("{name}: the proof gave {proved:?}")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_failed_reading_of_the_clock_is_an_error() {
    let scratch = Scratch::new("stop-failing-clock");
    let proc = scratch.0.join("proc");
    short(&proc, 7, "T", 7, &["T"]);
    let mut clocks = Scripted::new(&[]);
    clocks.fail_at = Some(0);
    let failed = stopped(7, Duration::from_secs(10), &proc, &mut clocks);
    assert!(matches!(failed, Err(StopError::Clock(_))), "{failed:?}");
    short(&proc, 8, "R", 7, &["R"]);
    let mut clocks = Scripted::new(&[0]);
    clocks.fail_at = Some(1);
    let failed = stopped(7, Duration::from_secs(10), &proc, &mut clocks).expect_err("failed");
    assert!(matches!(failed, StopError::Clock(_)), "{failed:?}");
    assert_eq!(
        clocks.slept, 0,
        "a failed reading behind a walk ends the proof"
    );
    assert_eq!(
        failed.to_string(),
        format!(
            "the monotonic clock cannot be read: {}",
            io::Error::from_raw_os_error(libc::EINVAL)
        )
    );
}

fn custody(scratch: &Scratch, boot: &Path, proc: &Path) -> Custody {
    let (episode, profile, role) = ("proof", "spdk-volume", "owner");
    Custody::new(
        &scratch.0.join("custody"),
        proc,
        boot,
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

fn case(custody: Option<&str>) -> Object {
    let mut case = Object::new();
    case.insert("id", Value::String(Text::from("the::case")));
    if let Some(custody) = custody {
        case.insert("custody", Value::String(Text::from(custody)));
    }
    case
}

#[test]
fn every_recorded_custody_row_writes_the_script_s_marker_or_its_sentences() {
    let document = recorded();
    let marked = rows(&document, "custody");
    assert_eq!(marked.len(), 8);
    let mut refused = 0;
    for row in marked {
        let name = text(&row, "name");
        let scratch = Scratch::new("stop-custody");
        let proc = scratch.0.join("proc");
        match text(&row, "table").as_str() {
            "empty" => fs::create_dir(&proc).expect("an empty table"),
            "absent" => {}
            other => panic!("{name}: no table {other}"),
        }
        let boot = match member(&row, "readable") {
            Value::Bool(true) => boot(&scratch),
            Value::Bool(false) => scratch.0.join("no-boot"),
            other => panic!("{name}: readable is {other:?}"),
        };
        let held = custody(&scratch, &boot, &proc);
        let directory = scratch.0.join("custody");
        let (directory_text, boot_text) = (
            directory.to_str().expect("UTF-8"),
            boot.to_str().expect("UTF-8"),
        );
        let mut case = entry(&row, "given");
        let given = match member(&row, "custody") {
            Value::String(given) => Some(given.clone()),
            Value::Null => None,
            other => panic!("{name}: the custody is {other:?}"),
        };
        let marked = held.mark_custody(1 << 22, &mut case, given.as_ref());
        let failure = match member(&row, "failure") {
            Value::String(failure) => Some(Text::from(
                failure
                    .to_str()
                    .expect("UTF-8")
                    .replace("<custody>", directory_text)
                    .replace("<boot>", boot_text)
                    .as_str(),
            )),
            Value::Null => None,
            other => panic!("{name}: the failure is {other:?}"),
        };
        match (member(&row, "returned"), failure, raised(&row), marked) {
            (Value::Bool(true), None, None, Ok(Marked::Written))
            | (Value::Bool(false), None, None, Ok(Marked::Noted)) => {}
            (Value::Bool(false), Some(failure), None, Ok(Marked::Failed(found))) => {
                assert_eq!(found, failure, "{name}");
            }
            (Value::Null, None, Some((class, said)), Err(error)) => {
                refused += 1;
                assert!(raised_as(&class, &said, &error), "{name}: {error:?}");
            }
            other => panic!("{name}: {other:?}"),
        }
        let recorded = replaced(
            &replaced(&entry(&row, "entry"), "<custody>", directory_text),
            "<boot>",
            boot_text,
        );
        assert_eq!(case, recorded, "{name}");
        assert_eq!(
            unsupervised(&directory),
            files(&row, directory_text),
            "{name}"
        );
    }
    assert_eq!(refused, 4);
}

#[test]
fn a_listing_of_the_table_that_fails_is_named_in_the_entry_s_custody() {
    let scratch = Scratch::new("stop-unlisted");
    let proc = scratch.0.join("no-proc");
    let held = custody(&scratch, &boot(&scratch), &proc);
    let mut case = case(Some("held: x"));
    assert_eq!(
        held.mark_custody(7, &mut case, None).expect("marked"),
        Marked::Noted
    );
    let expected = format!(
        "held: x; its marker could not be written under {} ([Errno 2] No such file or directory: {}), so take this host offline",
        scratch.0.join("custody").display(),
        Text::from_os(proc.as_os_str()).repr()
    );
    assert_eq!(
        case.get("custody"),
        Some(&Value::String(Text::from(expected.as_str())))
    );
    assert!(!scratch.0.join("custody").exists(), "no marker is written");
}

fn marker(scratch: &Scratch, pgid: u32) -> Object {
    parsed(&scratch.0.join(format!("custody/{pgid}.json")))
}

#[test]
fn the_marker_records_each_member_of_the_group_that_is_no_zombie_with_its_start_time() {
    let scratch = Scratch::new("stop-census");
    let proc = scratch.0.join("proc");
    full(&proc, 7, "T", 7, 100);
    full(&proc, 8, "S", 7, 200);
    full(&proc, 9, "Z", 7, 250);
    full(&proc, 10, "S", 11, 260);
    spelled(&proc, 12, "T", &arabic(7), &arabic(300));
    let held = custody(&scratch, &boot(&scratch), &proc);
    let mut case = case(Some("held: x"));
    assert_eq!(
        held.mark_custody(7, &mut case, None).expect("marked"),
        Marked::Written
    );
    let mut members = Object::new();
    for (pid, start) in [("12", 300_u64), ("7", 100), ("8", 200)] {
        members.insert(pid, Value::Integer(Integer::from(start)));
    }
    assert_eq!(
        marker(&scratch, 7).get("members"),
        Some(&Value::Object(members))
    );
}

#[test]
fn an_entry_with_no_id_or_custody_where_one_is_read_is_an_error() {
    let scratch = Scratch::new("stop-entry");
    let proc = scratch.0.join("proc");
    fs::create_dir(&proc).expect("an empty table");
    let readable = custody(&scratch, &boot(&scratch), &proc);
    let unbooted = custody(&scratch, &scratch.0.join("no-boot"), &proc);
    let unlisted = custody(&scratch, &boot(&scratch), &scratch.0.join("no-proc"));
    let given = Text::from("held: y");
    let mut no_id = Object::new();
    no_id.insert("custody", Value::String(Text::from("held: x")));
    let mut listed = case(None);
    listed.insert("custody", Value::Array(Vec::new()));
    let cases: [(&Custody, Object, Option<&Text>, &str); 4] = [
        (&readable, case(None), None, "custody"),
        (&readable, no_id, None, "id"),
        (&unbooted, listed, None, "custody"),
        (&unlisted, Object::new(), Some(&given), "id"),
    ];
    for (held, mut entry, given, member) in cases {
        let failed = held.mark_custody(7, &mut entry, given);
        assert!(
            matches!(failed, Err(StopError::Entry(name)) if name == member),
            "{member}: {failed:?}"
        );
    }
    let empty = custody(&scratch, &boot(&scratch), Path::new(""));
    let failed = empty.mark_custody(7, &mut case(Some("held: x")), None);
    assert!(
        matches!(&failed, Err(StopError::Processes(CustodyError::Processes(error))) if error.kind() == io::ErrorKind::InvalidInput),
        "{failed:?}"
    );
    assert!(!scratch.0.join("custody").exists(), "no marker is written");
}

/// Starts `program` with its streams on the null device, in the process group `group`: 0 makes a
/// group whose ID is the child's PID.
fn started(program: &str, arguments: &[&str], group: libc::pid_t) -> Held {
    let mut command = Command::new(program);
    crate::process::refuse_ignored_sigchld().expect("SIGCHLD leaves an ended child waitable");
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut command, group);
    let parent = pid_t(std::process::id());
    let signal = libc::c_ulong::try_from(libc::SIGKILL).expect("a signal number");
    let unused: libc::c_ulong = 0;
    // SAFETY: the hook runs in the forked child ahead of exec and calls `prctl` and `getppid`, which
    // are async-signal-safe and allocate nothing here; `prctl` receives `PR_SET_PDEATHSIG`, the signal
    // and three zeros of `c_ulong`, because the C library's wrapper of `prctl` may read all four
    // operands after the option. Comparing the PID
    // `getppid` returns with `parent` behind the `prctl` refuses a child whose parent ended before the
    // signal was set.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut command, move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, signal, unused, unused, unused) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    Held::new(command.spawn().expect("the child starts"))
}

fn pid_t(pid: u32) -> libc::pid_t {
    libc::pid_t::try_from(pid).expect("a pid")
}

/// Polls `waitid` with `WNOWAIT` for an event of `flags` from `pid`. A matching event remains
/// waitable, and `waited` returns its `si_code` and `si_status`; once `bound` has elapsed on the
/// monotonic clock, a poll that finds no event returns `None`.
fn waited(pid: u32, flags: libc::c_int, bound: Duration) -> Option<(libc::c_int, libc::c_int)> {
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
            // SAFETY: `waitid` filled `info` for this child's event.
            return Some((info.si_code, unsafe { info.si_status() }));
        }
        if Instant::now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

const STOPPED: Option<(libc::c_int, libc::c_int)> = Some((libc::CLD_STOPPED, libc::SIGSTOP));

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

/// Runs `hold` for `child` using `proc` and `clocks`, then checks the entry, the held list and the
/// custody directory's files against the recorded `outcome`.
fn held_as_recorded(
    scratch: &Scratch,
    child: &Child,
    proc: &Path,
    clocks: &mut Scripted,
    outcome: &str,
) {
    let document = recorded();
    let row = hold_row(&document, outcome);
    assert_eq!(raised(&row), None, "{outcome} is no refusal");
    let pid = child.id();
    let boot = boot(scratch);
    let directory = scratch.0.join("custody");
    let (mut case, mut held) = (entry(&row, "given"), Vec::new());
    let leader = Leader::new(child).expect("the child leads its group");
    custody(scratch, &boot, proc)
        .hold(&leader, &mut case, &mut held, clocks)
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
    let files = files(&row, "").map(|files| {
        files
            .into_iter()
            .map(|(name, body)| (masked(&name, pid, START), masked(&body, pid, START)))
            .collect()
    });
    assert_eq!(unsupervised(&directory), files, "the marker of {outcome}");
}

/// The listing of the custody directory `directory` with the member `supervisor` taken out
/// of each marker where it names this process: the recorded script wrote none, and the
/// marker of a group names the process that supervises the group's case. A marker that
/// names another process keeps the member and so differs from its recorded row.
fn unsupervised(directory: &Path) -> Option<std::collections::BTreeMap<String, String>> {
    let own = format!(", \"supervisor\": {}", std::process::id());
    let listed = listing(directory)?.into_iter();
    Some(
        listed
            .map(|(name, body)| {
                let named = body.matches(own.as_str()).count();
                assert!(named <= 1, "{name} names its supervisor once: {body}");
                (name, body.replacen(own.as_str(), "", 1))
            })
            .collect(),
    )
}

/// The outcomes of the `hold` rows in the document's order: three that return and three refusals.
const HOLDS: [&str; 6] = [
    "held",
    "unknown",
    "gone",
    "an entry with no id",
    "a group field that is no integer",
    "a table that cannot be listed",
];

#[test]
fn every_recorded_refusal_of_a_hold_leaves_the_script_s_entry_and_no_held_row() {
    let document = recorded();
    let rows = rows(&document, "hold");
    let outcomes: Vec<String> = rows.iter().map(|row| text(row, "outcome")).collect();
    assert_eq!(outcomes, HOLDS);
    let mut refused = 0;
    for row in &rows {
        let Some((class, said)) = raised(row) else {
            continue;
        };
        let outcome = text(row, "outcome");
        let scratch = Scratch::new("stop-hold-refused");
        let sleep = ["/bin/sleep", "600"].map(|word| Value::String(Text::from(word)));
        assert_eq!(member(row, "program"), &Value::Array(sleep.to_vec()));
        let child = started("/bin/sleep", &["600"], 0);
        let pid = child.id();
        let proc = scratch.0.join("proc");
        match text(row, "table").as_str() {
            "stopped" => full(&proc, pid, "T", pid, START),
            "no integer" => {
                full(&proc, pid, "T", pid, START);
                let beside = proc.join((pid + 1).to_string());
                fs::create_dir(&beside).expect("made");
                fs::write(beside.join("stat"), format!("{} (k) R 1 x\n", pid + 1))
                    .expect("written");
            }
            "absent" => {}
            other => panic!("{outcome}: no table {other}"),
        }
        let (mut case, mut held) = (entry(row, "given"), Vec::new());
        let leader = Leader::new(&child).expect("the child leads its group");
        let failed = custody(&scratch, &boot(&scratch), &proc)
            .hold(&leader, &mut case, &mut held, &mut Scripted::new(&[0]))
            .expect_err("the hold is refused");
        assert!(raised_as(&class, &said, &failed), "{outcome}: {failed:?}");
        let expected = replaced(&entry(row, "entry"), "<pid>", &pid.to_string());
        assert_eq!(case, expected, "the entry of {outcome}");
        assert_eq!(member(row, "held"), &Value::Array(Vec::new()), "{outcome}");
        assert!(held.is_empty(), "{outcome}: {held:?}");
        assert_eq!(
            listing(&scratch.0.join("custody")),
            files(row, ""),
            "the custody directory of {outcome}"
        );
        refused += 1;
    }
    assert_eq!(refused, 3);
}

fn groups(child: &Child) -> (libc::pid_t, libc::pid_t) {
    let pid = pid_t(child.id());
    // SAFETY: `getpgid` takes `pid` by value; `getpgrp` takes no arguments. Neither call requires
    // caller-provided memory.
    unsafe { (libc::getpgid(pid), libc::getpgrp()) }
}

fn own_group(child: &Child) -> bool {
    let (group, ours) = groups(child);
    group == pid_t(child.id()) && group != ours
}

#[test]
fn a_hold_proves_the_group_stopped_before_it_reports_custody() {
    let scratch = Scratch::new("stop-hold");
    let child = started("/bin/sleep", &["600"], 0);
    assert!(
        own_group(&child),
        "the child leads a group other than the test process's"
    );
    let pid = child.id();
    let proc = scratch.0.join("proc");
    full(&proc, pid, "R", pid, START);
    let starting = Text::from(format!("running: process group {pid} started the::case"));
    let early = custody(&scratch, &boot(&scratch), &proc).mark_custody(
        pid,
        &mut case(None),
        Some(&starting),
    );
    assert_eq!(
        early.expect("marked"),
        Marked::Written,
        "the case's start marker"
    );
    let (table, directory) = (proc.clone(), scratch.0.join("custody"));
    let mut clocks = Scripted::new(&[0]);
    clocks.on_read = RefCell::new(Box::new(move |at| {
        if at == 0 {
            let stop = waited(pid, libc::WSTOPPED, Duration::from_secs(10));
            assert_eq!(
                stop, STOPPED,
                "SIGSTOP reached the child ahead of the proof"
            );
            let marker = fs::read_to_string(directory.join(format!("{pid}.json"))).expect("read");
            assert!(marker.contains("running: process group"), "{marker}");
            full(&table, pid, "T", pid, START);
        }
    }));
    held_as_recorded(&scratch, &child, &proc, &mut clocks, "held");
    assert_eq!(
        (clocks.read.get(), clocks.slept),
        (1, 0),
        "one walk under the limit"
    );
    assert_eq!(group_running(pid, &proc).expect("read"), []);
    short(&proc, pid + 1, "R", pid, &["R"]);
    let mut clocks = Scripted::new(&[ORIGIN, ORIGIN + 10 * SECOND - POLL_NS, ORIGIN + 10 * SECOND]);
    held_as_recorded(&scratch, &child, &proc, &mut clocks, "unknown");
    assert_eq!(
        (clocks.read.get(), clocks.slept),
        (3, 1),
        "a reading under 10 s walks again and the reading at 10 s ends the proof"
    );
    let stop = waited(pid, libc::WSTOPPED, Duration::ZERO);
    assert_eq!(
        stop, STOPPED,
        "hold reaps nothing and the child stays waitable"
    );
}

#[test]
fn a_group_that_ended_gets_no_custody_no_marker_and_no_row() {
    let scratch = Scratch::new("stop-gone");
    let child = started("/bin/true", &[], 0);
    let pid = child.id();
    let exited = Some((libc::CLD_EXITED, 0));
    let exit = waited(pid, libc::WEXITED, Duration::from_secs(10));
    assert_eq!(exit, exited, "the child exited and stays unreaped");
    let proc = scratch.0.join("proc");
    full(&proc, pid, "Z", pid, START);
    held_as_recorded(&scratch, &child, &proc, &mut Scripted::new(&[0]), "gone");
    assert!(!scratch.0.join("custody").exists(), "no marker is written");
    let exit = waited(pid, libc::WEXITED, Duration::ZERO);
    assert_eq!(exit, exited, "hold leaves the exited leader unreaped");
}

#[test]
fn the_stop_reaches_the_group_the_held_child_leads_and_a_child_that_leads_none_is_refused() {
    let scratch = Scratch::new("stop-reach");
    let proc = scratch.0.join("proc");
    fs::create_dir(&proc).expect("an empty table");
    let leader = started("/bin/sleep", &["600"], 0);
    assert!(own_group(&leader));
    let peer = started("/bin/sleep", &["600"], pid_t(leader.id()));
    assert_eq!(
        groups(&peer).0,
        pid_t(leader.id()),
        "the peer joined the leader's group"
    );
    let (mut case, mut held) = (case(None), Vec::new());
    let holder = custody(&scratch, &boot(&scratch), &proc);
    let admitted = Leader::new(&leader).expect("the child leads its group");
    holder
        .hold(&admitted, &mut case, &mut held, &mut Scripted::new(&[0]))
        .expect("held");
    for (who, pid) in [("the leader", leader.id()), ("its peer", peer.id())] {
        let stop = waited(pid, libc::WSTOPPED, Duration::from_secs(10));
        assert_eq!(stop, STOPPED, "{who} stops with the group");
    }
    assert!(held.is_empty(), "an empty table shows no group");
    let disposable = started("/bin/sleep", &["600"], 0);
    let group = pid_t(disposable.id());
    let member = started("/bin/sleep", &["600"], group);
    let (joined, ours) = groups(&member);
    assert_eq!(joined, group, "the member joined the disposable group");
    assert_ne!(
        joined, ours,
        "the disposable group is another than the test process's"
    );
    assert_ne!(joined, pid_t(member.id()), "the member leads no group");
    let refused = Leader::new(&member).expect_err("a member that leads no group is refused");
    assert_eq!(
        refused.to_string(),
        format!(
            "the child {} is in the process group {group}, which it does not lead",
            member.id()
        )
    );
    let bound = Duration::from_millis(500);
    assert_eq!(
        waited(member.id(), libc::WSTOPPED, bound),
        None,
        "the member runs"
    );
    assert_eq!(
        waited(disposable.id(), libc::WSTOPPED, bound),
        None,
        "its leader runs"
    );
}

#[test]
fn an_empty_path_of_the_process_table_is_refused_before_any_signal() {
    let scratch = Scratch::new("stop-empty-proc");
    let child = started("/bin/sleep", &["600"], 0);
    let (mut case, mut held) = (case(None), vec![(7, Text::from("an earlier row"))]);
    let (case_before, held_before) = (case.clone(), held.clone());
    let leader = Leader::new(&child).expect("the child leads its group");
    let failed = custody(&scratch, &boot(&scratch), Path::new("")).hold(
        &leader,
        &mut case,
        &mut held,
        &mut Scripted::new(&[]),
    );
    assert!(
        matches!(&failed, Err(StopError::Processes(CustodyError::Processes(error))) if error.kind() == io::ErrorKind::InvalidInput),
        "{failed:?}"
    );
    let bound = Duration::from_millis(500);
    assert_eq!(
        waited(child.id(), libc::WSTOPPED, bound),
        None,
        "no stop is sent"
    );
    assert_eq!(
        (case, held),
        (case_before, held_before),
        "the outputs stand"
    );
    assert!(!scratch.0.join("custody").exists(), "no marker is written");
}

fn held_over(
    scratch: &Scratch,
    child: &Child,
    proc: &Path,
    boot: &Path,
    case: &mut Object,
) -> Vec<(u32, Text)> {
    let mut held = Vec::new();
    let leader = Leader::new(child).expect("the child leads its group");
    custody(scratch, boot, proc)
        .hold(&leader, case, &mut held, &mut Scripted::new(&[0]))
        .expect("held");
    held
}

fn held_text(pid: u32) -> Text {
    Text::from(format!(
        "held: process group {pid} stopped until an operator contains it"
    ))
}

#[test]
fn a_leader_that_reads_z_beside_a_stopped_thread_is_held_with_no_member() {
    let scratch = Scratch::new("stop-first-thread");
    let child = started("/bin/sleep", &["600"], 0);
    assert!(own_group(&child));
    let pid = child.id();
    let proc = scratch.0.join("proc");
    full(&proc, pid, "Z", pid, START);
    let thread = proc.join(format!("{pid}/task/{}", pid + 1));
    fs::create_dir_all(&thread).expect("made");
    let record = format!("{} (sleep) T 1 {pid} {pid} 0 -1\n", pid + 1);
    fs::write(thread.join("stat"), record).expect("written");
    let mut case = case(None);
    case.insert("stopped", Value::String(Text::from("an earlier sentence")));
    let held = held_over(&scratch, &child, &proc, &boot(&scratch), &mut case);
    assert_eq!(held, [(pid, held_text(pid))]);
    assert_eq!(
        case.get("stopped"),
        Some(&Value::String(Text::from("an earlier sentence")))
    );
    let mut members = Object::new();
    members.insert(pid.to_string(), Value::Integer(Integer::from(START)));
    assert_eq!(
        marker(&scratch, pid).get("members"),
        Some(&Value::Object(members))
    );
}

#[test]
fn a_zombie_member_beside_an_exited_leader_is_held_with_no_member() {
    let scratch = Scratch::new("stop-zombies");
    let child = started("/bin/true", &[], 0);
    let pid = child.id();
    let exited = Some((libc::CLD_EXITED, 0));
    let exit = waited(pid, libc::WEXITED, Duration::from_secs(10));
    assert_eq!(exit, exited, "the leader exited and stays unreaped");
    let proc = scratch.0.join("proc");
    full(&proc, pid, "Z", pid, START);
    full(&proc, pid + 1, "Z", pid, START + 1);
    let mut case = case(None);
    let held = held_over(&scratch, &child, &proc, &boot(&scratch), &mut case);
    assert_eq!(held, [(pid, held_text(pid))]);
    let stopped = Text::from("every member stopped before custody was reported");
    assert_eq!(case.get("stopped"), Some(&Value::String(stopped)));
    assert_eq!(
        marker(&scratch, pid).get("members"),
        Some(&Value::Object(Object::new()))
    );
    let exit = waited(pid, libc::WEXITED, Duration::ZERO);
    assert_eq!(exit, exited, "hold leaves the exited leader unreaped");
}

/// A group held for an entry that carries the member `device_stop` has that sentence behind its
/// custody text, in the entry, in the held row and in the group's marker alike. An entry without
/// the member keeps the custody text as it is.
///
/// The case rejects a hold that drops the sentence of an entry that carries it, so that the
/// marker and the role's custody line name no device function, and a hold that writes a sentence
/// for an entry that carries none.
#[test]
fn a_held_group_s_custody_ends_with_its_entry_s_device_stop() {
    let unproven = "the stop of the case's device functions is unproven: the ready case outlived \
                    its grace behind SIGTERM; port 10.0.1.5, PCI functions ['0000:00:06.0', \
                    '0000:00:1f.0']";
    for carried in [None, Some(unproven)] {
        let scratch = Scratch::new("stop-device-stop");
        let child = started("/bin/sleep", &["600"], 0);
        let pid = child.id();
        let proc = scratch.0.join("proc");
        full(&proc, pid, "T", pid, START);
        let mut case = case(None);
        if let Some(sentence) = carried {
            case.insert("device_stop", Value::String(Text::from(sentence)));
        }
        let held = held_over(&scratch, &child, &proc, &boot(&scratch), &mut case);
        let custody = match carried {
            None => held_text(pid),
            Some(sentence) => Text::from(format!(
                "held: process group {pid} stopped until an operator contains it; {sentence}"
            )),
        };
        assert_eq!(held, [(pid, custody.clone())], "{carried:?}");
        let custody = Value::String(custody);
        assert_eq!(case.get("custody"), Some(&custody), "{carried:?}");
        assert_eq!(marker(&scratch, pid).get("custody"), Some(&custody));
    }
}

#[test]
fn a_marker_that_cannot_be_written_is_named_in_the_held_row() {
    let scratch = Scratch::new("stop-unwritten");
    let child = started("/bin/sleep", &["600"], 0);
    let pid = child.id();
    let proc = scratch.0.join("proc");
    full(&proc, pid, "T", pid, START);
    let boot = scratch.0.join("no-boot");
    let mut case = case(None);
    let held = held_over(&scratch, &child, &proc, &boot, &mut case);
    let mut custody = held_text(pid);
    custody.push_text(&Text::from(format!(
        "; its marker could not be written under {} (the boot identity at {} is unreadable, so no custody marker can be written), so take this host offline",
        scratch.0.join("custody").display(),
        boot.display()
    )));
    assert_eq!(held, [(pid, custody.clone())]);
    assert_eq!(case.get("custody"), Some(&Value::String(custody)));
    assert!(!scratch.0.join("custody").exists(), "no directory is made");
}

#[test]
fn a_signal_that_ends_the_proof_s_sleep_is_an_error() {
    let scratch = Scratch::new("stop-interrupted");
    let proc = scratch.0.join("proc");
    short(&proc, 8, "R", 7, &["R"]);
    let mut clocks = Scripted::new(&[0, SECOND]);
    clocks.interrupt = Some(Signal::Terminate);
    let failed = stopped(7, Duration::from_secs(10), &proc, &mut clocks).expect_err("ended");
    assert!(
        matches!(
            failed,
            StopError::Interrupted(Interrupted(Signal::Terminate))
        ),
        "{failed:?}"
    );
    assert_eq!(
        failed.to_string(),
        format!(
            "the stop proof's sleep ended by {}",
            Interrupted(Signal::Terminate)
        )
    );
    assert_eq!((clocks.read.get(), clocks.slept), (2, 1));
}

#[test]
fn a_census_that_meets_a_start_time_of_no_integer_is_an_error_that_writes_nothing() {
    let scratch = Scratch::new("stop-census-fault");
    let proc = scratch.0.join("proc");
    spelled(&proc, 7, "S", "7", "x");
    let held = custody(&scratch, &boot(&scratch), &proc);
    let mut case = case(Some("held: x"));
    let before = case.clone();
    let failed = held.mark_custody(7, &mut case, None);
    assert!(
        matches!(&failed, Err(StopError::Processes(CustodyError::Number(field))) if *field == "x"),
        "{failed:?}"
    );
    assert_eq!(case, before, "the entry's custody stands");
    assert!(!scratch.0.join("custody").exists(), "no marker is written");
}

/// A record of the table that fails to read with an error that is no absence, a directory at its name
/// here, can be a member's, so the census gives no list that leaves it out: `mark_custody` returns
/// the error with the record's path, writes no marker and leaves the entry's custody, and
/// `group_dumping` returns the same error. With no record at that name the process has ended, and
/// the marker records the group's one live member.
#[test]
fn a_census_that_meets_a_record_it_cannot_read_is_an_error_that_writes_nothing() {
    let scratch = Scratch::new("stop-census-unread");
    let proc = scratch.0.join("proc");
    full(&proc, 7, "T", 7, 100);
    let record = proc.join("8/stat");
    fs::create_dir_all(&record).expect("a directory as the record");
    let held = custody(&scratch, &boot(&scratch), &proc);
    let mut case = case(Some("held: x"));
    let before = case.clone();
    let unread = |error: &CustodyError| {
        matches!(error, CustodyError::Unread(path, error)
            if *path == record && error.raw_os_error() == Some(libc::EISDIR))
    };
    let failed = held.mark_custody(7, &mut case, None);
    assert!(
        matches!(&failed, Err(StopError::Processes(error)) if unread(error)),
        "{failed:?}"
    );
    assert_eq!(case, before, "the entry's custody stands");
    assert!(!scratch.0.join("custody").exists(), "no marker is written");
    let dumped = group_dumping(7, &proc);
    assert!(matches!(&dumped, Err(error) if unread(error)), "{dumped:?}");
    fs::remove_dir(&record).expect("the record's directory is removed");
    assert_eq!(
        held.mark_custody(7, &mut case, None).expect("marked"),
        Marked::Written
    );
    let mut members = Object::new();
    members.insert("7", Value::Integer(Integer::from(100_u64)));
    assert_eq!(
        marker(&scratch, 7).get("members"),
        Some(&Value::Object(members))
    );
}

#[test]
fn an_ended_leader_whose_tasks_cannot_be_read_is_an_error() {
    let scratch = Scratch::new("stop-unread-tasks");
    let child = started("/bin/sleep", &["600"], 0);
    let leader = Leader::new(&child).expect("the child leads its group");
    let pid = child.id();
    let table = |name: &str| {
        let proc = scratch.0.join(name);
        short(&proc, pid, "Z", pid, &[]);
        proc.join(format!("{pid}/task"))
    };
    let unlisted = table("unlisted");
    fs::remove_dir(&unlisted).expect("removed");
    fs::write(&unlisted, "").expect("a file in the task directory's place");
    let unread = table("unread");
    fs::create_dir_all(unread.join(format!("{pid}/stat"))).expect("a directory as the record");
    let gone = table("gone");
    fs::create_dir(gone.join(pid.to_string())).expect("a task with no record");
    let own = scratch.0.join("own");
    fs::create_dir_all(own.join(format!("{pid}/stat")))
        .expect("a directory as the leader's record");
    for name in ["unlisted", "unread", "own"] {
        let failed = group_alive(&leader, &scratch.0.join(name));
        assert!(
            matches!(&failed, Err(CustodyError::Processes(_))),
            "{name}: {failed:?}"
        );
    }
    assert!(
        !group_alive(&leader, &scratch.0.join("gone")).expect("read"),
        "a task whose record is gone counts as ended"
    );
    short(&scratch.0.join("unlisted"), pid + 1, "S", pid, &["S"]);
    assert!(
        group_alive(&leader, &scratch.0.join("unlisted")).expect("read"),
        "a living member beside a leader whose tasks cannot be listed proves the group alive"
    );
    fs::remove_dir_all(scratch.0.join(format!("unlisted/{}", pid + 1))).expect("removed");
    let untasked = table("untasked");
    fs::remove_dir(&untasked).expect("removed");
    assert!(
        !group_alive(&leader, &scratch.0.join("untasked")).expect("read"),
        "a leader in `Z` whose task directory is absent holds no task"
    );
    let padded = scratch.0.join(format!("padded/0{pid}"));
    fs::create_dir_all(padded.join("task")).expect("made");
    let record = format!("{pid} (kestrike) S 1 {pid} {pid} 0 -1\n");
    fs::write(padded.join("stat"), record).expect("written");
    assert!(
        group_alive(&leader, &scratch.0.join("padded")).expect("read"),
        "the leader's record is read under the name the table lists"
    );
    let spelled = |table: &str, name: &str, state: &str, tasks: &[&str]| {
        let entry = scratch.0.join(table).join(name);
        fs::create_dir_all(entry.join("task")).expect("made");
        let line = |id: u32, state: &str| format!("{id} (kestrike) {state} 1 {pid} {pid} 0 -1\n");
        fs::write(entry.join("stat"), line(pid, state)).expect("written");
        for (n, task) in tasks.iter().enumerate() {
            let id = pid + 100 * u32::try_from(n).expect("a few tasks");
            let directory = entry.join("task").join(id.to_string());
            fs::create_dir(&directory).expect("made");
            fs::write(directory.join("stat"), line(id, task)).expect("written");
        }
    };
    let padded_unread = scratch.0.join(format!("padded-unread/0{pid}/stat"));
    fs::create_dir_all(padded_unread).expect("a directory as the record");
    assert!(
        matches!(
            group_alive(&leader, &scratch.0.join("padded-unread")),
            Err(CustodyError::Processes(_))
        ),
        "a padded name alone with an unreadable record is an error, as the plain name gives"
    );
    let plain = pid.to_string();
    let padded = format!("0{pid}");
    for (table, living, ended) in [
        ("plain-lives", &plain, &padded),
        ("padded-lives", &padded, &plain),
    ] {
        spelled(table, living, "S", &["S"]);
        spelled(table, ended, "Z", &["Z"]);
        assert!(
            group_alive(&leader, &scratch.0.join(table)).expect("read"),
            "{table}: each spelling of the leader is judged"
        );
    }
    spelled("padded-thread", &padded, "Z", &["Z", "S"]);
    assert!(
        group_alive(&leader, &scratch.0.join("padded-thread")).expect("read"),
        "a padded leader's living thread is read under the padded name"
    );
    spelled("unread-member", &plain, "Z", &["Z"]);
    let unreadable = scratch.0.join(format!("unread-member/{}/stat", pid + 1));
    fs::create_dir_all(unreadable).expect("a directory as the member's record");
    assert!(
        matches!(
            group_alive(&leader, &scratch.0.join("unread-member")),
            Err(CustodyError::Processes(_))
        ),
        "a member whose record cannot be read leaves the group's life unknown"
    );
    short(&scratch.0.join("unread-member"), pid + 2, "S", pid, &["S"]);
    assert!(
        group_alive(&leader, &scratch.0.join("unread-member")).expect("read"),
        "a living member beside the unreadable one proves the group alive"
    );
    spelled("beside-ended", &plain, "Z", &["Z"]);
    short(&scratch.0.join("beside-ended"), pid + 1, "S", pid, &["S"]);
    assert!(
        group_alive(&leader, &scratch.0.join("beside-ended")).expect("read"),
        "a member beside an ended leader reads as a living group"
    );
    let (mut case, mut held) = (case(None), Vec::new());
    let failed = custody(&scratch, &boot(&scratch), &scratch.0.join("unlisted")).hold(
        &leader,
        &mut case,
        &mut held,
        &mut Scripted::new(&[0]),
    );
    // The walk of the hold's stop proof names the task list that it could not read.
    assert!(
        matches!(
            &failed,
            Err(StopError::Processes(CustodyError::Unread(path, error)))
                if *path == unlisted && error.raw_os_error() == Some(libc::ENOTDIR)
        ),
        "{failed:?}"
    );
    assert!(held.is_empty());
}

/// `entry_named` writes a record whose process ID and group field are both `pid`, in state `state`,
/// at `<proc>/<name>/stat`, with one task record per `tasks` entry under `<proc>/<name>/task/`;
/// `unreadable` writes a directory in the record's place.
fn entry_named(proc: &Path, name: &str, pid: u32, state: &str, tasks: &[&str], unreadable: bool) {
    let entry = proc.join(name);
    fs::create_dir_all(entry.join("task")).expect("made");
    let line = |id: u32, state: &str| format!("{id} (kestrike) {state} 1 {pid} {pid} 0 -1\n");
    if unreadable {
        fs::create_dir(entry.join("stat")).expect("a directory as the record");
    } else {
        fs::write(entry.join("stat"), line(pid, state)).expect("written");
    }
    for (n, task) in tasks.iter().enumerate() {
        let id = pid + 100 * u32::try_from(n).expect("a few tasks");
        let directory = entry.join("task").join(id.to_string());
        fs::create_dir(&directory).expect("made");
        fs::write(directory.join("stat"), line(id, task)).expect("written");
    }
}

#[test]
fn an_unreadable_spelling_of_the_leader_leaves_the_answer_to_the_spelling_beside_it() {
    let scratch = Scratch::new("stop-spellings");
    let child = started("/bin/sleep", &["600"], 0);
    let leader = Leader::new(&child).expect("the child leads its group");
    let pid = child.id();
    let (plain, padded) = (pid.to_string(), format!("0{pid}"));
    for (state, tasks, alive) in [("T", ["T"], true), ("Z", ["Z"], false)] {
        for (unread, other) in [(&plain, &padded), (&padded, &plain)] {
            for (made, second) in [(unread, other), (other, unread)] {
                let proc = scratch.0.join(format!("{state}-{unread}-{made}"));
                entry_named(&proc, made, pid, state, &tasks, made == unread);
                entry_named(&proc, second, pid, state, &tasks, second == unread);
                let answer = group_alive(&leader, &proc);
                let row =
                    format!("{unread} unreadable beside {other} in {state}, {made} made first");
                if alive {
                    assert!(answer.expect("read"), "{row}");
                } else {
                    assert!(
                        matches!(&answer, Err(CustodyError::Processes(_))),
                        "{row}: {answer:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn an_entry_under_the_leader_s_pid_lives_by_its_own_record() {
    let scratch = Scratch::new("stop-own-entry");
    let child = started("/bin/sleep", &["600"], 0);
    let leader = Leader::new(&child).expect("the child leads its group");
    let pid = child.id();
    for name in [pid.to_string(), format!("0{pid}")] {
        for (state, alive) in [("S", true), ("Z", false)] {
            let proc = scratch.0.join(format!("{state}-{name}"));
            entry_named(&proc, &name, pid, state, &[state], false);
            assert_eq!(
                group_alive(&leader, &proc).expect("read"),
                alive,
                "{name} in {state}"
            );
        }
    }
}

#[test]
fn an_unreadable_member_beside_an_ended_leader_leaves_the_answer_to_a_living_member() {
    let scratch = Scratch::new("stop-unread-member");
    let child = started("/bin/sleep", &["600"], 0);
    let leader = Leader::new(&child).expect("the child leads its group");
    let pid = child.id();
    let (first, second) = ((pid + 1).to_string(), (pid + 2).to_string());
    let alone = scratch.0.join("alone");
    entry_named(&alone, &pid.to_string(), pid, "Z", &["Z"], false);
    entry_named(&alone, &first, pid, "S", &["S"], true);
    let answer = group_alive(&leader, &alone);
    assert!(
        matches!(&answer, Err(CustodyError::Processes(_))),
        "{answer:?}"
    );
    for (unread, living) in [(&first, &second), (&second, &first)] {
        for (made, other) in [(unread, living), (living, unread)] {
            let proc = scratch.0.join(format!("unread-{unread}-{made}"));
            entry_named(&proc, &pid.to_string(), pid, "Z", &["Z"], false);
            entry_named(&proc, made, pid, "S", &["S"], made == unread);
            entry_named(&proc, other, pid, "S", &["S"], other == unread);
            assert!(
                group_alive(&leader, &proc).expect("read"),
                "{unread} unreadable beside {living}, {made} made first"
            );
        }
    }
}

/// For each leader state, the test reverses entry creation order so that a listing by creation order
/// visits each entry first in one case.
#[test]
fn a_group_field_of_no_integer_leaves_the_answer_to_a_living_leader() {
    let scratch = Scratch::new("stop-peer-number");
    let child = started("/bin/sleep", &["600"], 0);
    let leader = Leader::new(&child).expect("the child leads its group");
    let pid = child.id();
    let peer = (pid + 1).to_string();
    let malformed = |proc: &Path| {
        fs::create_dir_all(proc.join(&peer)).expect("made");
        fs::write(proc.join(&peer).join("stat"), format!("{peer} (k) S 1 x\n")).expect("written");
    };
    for (state, alive) in [("T", true), ("Z", false)] {
        for leader_first in [true, false] {
            let proc = scratch.0.join(format!("{state}-{leader_first}"));
            if !leader_first {
                malformed(&proc);
            }
            entry_named(&proc, &pid.to_string(), pid, state, &[state], false);
            if leader_first {
                malformed(&proc);
            }
            let answer = group_alive(&leader, &proc);
            let row = format!("a leader in {state}, made first: {leader_first}");
            if alive {
                assert!(answer.expect("read"), "{row}");
            } else {
                assert!(
                    matches!(&answer, Err(CustodyError::Number(field)) if *field == "x"),
                    "{row}: {answer:?}"
                );
            }
        }
    }
}

/// `serve` waits for a reader of the FIFO at `fifo` until `done` is set. With a reader, it writes
/// `line`, renames `record` over the FIFO's name and `member` to `joined`, and closes the FIFO; where
/// a step fails, `serve` attempts to remove `fifo` before closing the writer and returns the original
/// error. With no reader and `done` set, it holds the FIFO open for writing while it renames `record`
/// over the name, so an open of the FIFO finds a writer during the rename attempt. `serve` then closes
/// the holder and returns `Ok(false)` on success or the rename error on failure.
fn serve(
    fifo: &Path,
    line: &str,
    record: &Path,
    member: &Path,
    joined: &Path,
    done: &AtomicBool,
) -> io::Result<bool> {
    let mut writer = loop {
        match fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo)
        {
            Ok(writer) => break writer,
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {
                if done.load(Ordering::SeqCst) {
                    let holder = fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(fifo)?;
                    let replaced = fs::rename(record, fifo);
                    drop(holder);
                    return replaced.map(|()| false);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(error) => return Err(error),
        }
    };
    let served = io::Write::write_all(&mut writer, line.as_bytes())
        .and_then(|()| fs::rename(record, fifo))
        .and_then(|()| fs::rename(member, joined));
    let removed = match served {
        Ok(()) => Ok(()),
        Err(_) => fs::remove_file(fifo),
    };
    drop(writer);
    served.and(removed).map(|()| true)
}

#[test]
fn a_member_that_joins_the_table_behind_the_first_pass_proves_the_group_alive() {
    let scratch = Scratch::new("stop-second-pass");
    let child = started("/bin/sleep", &["600"], 0);
    let leader = Leader::new(&child).expect("the child leads its group");
    let pid = child.id();
    let (proc, staged) = (scratch.0.join("proc"), scratch.0.join("staged"));
    short(&proc, pid, "Z", pid, &["Z"]);
    short(&staged, pid, "Z", pid, &[]);
    short(&staged, pid + 1, "S", pid, &["S"]);
    let fifo = proc.join(format!("{pid}/stat"));
    fs::remove_file(&fifo).expect("removed");
    let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("no NUL");
    // SAFETY: `name` is a NUL-terminated path that lives across the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", io::Error::last_os_error());
    let line = format!("{pid} (kestrike) Z 1 {pid} {pid} 0 -1\n");
    let record = staged.join(format!("{pid}/stat"));
    let (member, joined) = (
        staged.join((pid + 1).to_string()),
        proc.join((pid + 1).to_string()),
    );
    let done = std::sync::Arc::new(AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&done);
    let server = std::thread::spawn(move || serve(&fifo, &line, &record, &member, &joined, &flag));
    let answer = group_alive(&leader, &proc);
    done.store(true, Ordering::SeqCst);
    let served = server.join().expect("the server returns");
    assert!(served.expect("served"), "the leader's record is read");
    assert!(answer.expect("read"));
}

#[test]
fn a_refused_stop_passes_over_a_missing_group_and_names_every_other_error() {
    assert!(refused(libc::SIGSTOP, io::Error::from_raw_os_error(libc::ESRCH)).is_ok());
    for (signal, name) in [
        (libc::SIGSTOP, "SIGSTOP"),
        (libc::SIGTERM, "SIGTERM"),
        (libc::SIGKILL, "SIGKILL"),
        (123, "signal 123"),
    ] {
        let failed = refused(signal, io::Error::from_raw_os_error(libc::EPERM)).unwrap_err();
        assert!(
            matches!(&failed, StopError::Signal(n, e) if *n == signal && e.raw_os_error() == Some(libc::EPERM))
        );
        assert_eq!(
            failed.to_string(),
            format!(
                "{name} to the case's process group failed: {}",
                io::Error::from_raw_os_error(libc::EPERM)
            )
        );
    }
}

/// `Restored` sets the SIGCHLD action back to `SIG_DFL` on drop, on return and on unwinding alike.
struct Restored;

impl Drop for Restored {
    fn drop(&mut self) {
        // SAFETY: all-zero bytes are a valid `sigaction` whose action is `SIG_DFL`, `action` outlives
        // the call, and the probe that holds `Restored` runs alone in its process.
        let set = unsafe {
            let action: libc::sigaction = std::mem::zeroed();
            libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
        };
        assert_eq!(set, 0, "sigaction: {}", io::Error::last_os_error());
    }
}

/// Runs in a child of [`a_sigchld_that_reaps_each_child_refuses_the_leader`] alone and returns at
/// once in any other run: it starts a leader, sets the SIGCHLD action that the file `mode` names and
/// writes `admitted` on success or the error's display text on failure to the file `result`.
#[test]
fn sigchld_probe() {
    let Some(directory) = chosen("hardware_host::stop::tests::sigchld_probe") else {
        return;
    };
    let child = started("/bin/sleep", &["600"], 0);
    let mode = fs::read_to_string(directory.join("mode")).expect("the mode reads");
    let _restored = Restored;
    sigchld(&mode);
    let result = match Leader::new(&child) {
        Ok(_) => "admitted".to_owned(),
        Err(error) => error.to_string(),
    };
    fs::write(directory.join("result"), result).expect("written");
    finished(&directory);
}

#[test]
fn a_sigchld_that_reaps_each_child_refuses_the_leader() {
    for (mode, expected) in [
        ("ignored", SIGCHLD_IGNORED),
        ("nocldwait", SIGCHLD_NOCLDWAIT),
        ("default", "admitted"),
    ] {
        let scratch = Scratch::new("stop-sigchld");
        fs::write(scratch.0.join("mode"), mode).expect("written");
        alone(
            "hardware_host::stop::tests::sigchld_probe",
            &scratch.0,
            None,
        );
        let result = fs::read_to_string(scratch.0.join("result")).expect("the result reads");
        assert_eq!(result, expected, "{mode}");
    }
}

#[test]
fn a_boot_path_that_is_no_utf_8_keeps_its_bytes_in_the_entry_and_the_failure() {
    let scratch = Scratch::new("stop-boot-bytes");
    let proc = scratch.0.join("proc");
    fs::create_dir(&proc).expect("an empty table");
    let boot = scratch.0.join(std::ffi::OsStr::from_bytes(b"no-boot-\xff"));
    let held = custody(&scratch, &boot, &proc);
    let directory = Text::from_os(scratch.0.join("custody").as_os_str());
    let mut refusal = Text::from("the boot identity at ");
    refusal.push_text(&Text::from_os(boot.as_os_str()));
    refusal.push_text(&Text::from(
        " is unreadable, so no custody marker can be written",
    ));
    let mut case = case(Some("held: x"));
    assert_eq!(
        held.mark_custody(7, &mut case, None).expect("marked"),
        Marked::Noted
    );
    let mut noted = Text::from("held: x; its marker could not be written under ");
    noted.push_text(&directory);
    noted.push_text(&Text::from(" ("));
    noted.push_text(&refusal);
    noted.push_text(&Text::from("), so take this host offline"));
    assert_eq!(case.get("custody"), Some(&Value::String(noted)));
    let mut failed = Text::from("the::case's custody marker could not be written under ");
    failed.push_text(&directory);
    failed.push_text(&Text::from(": "));
    failed.push_text(&refusal);
    let given = Text::from("held: y");
    assert_eq!(
        held.mark_custody(7, &mut self::case(None), Some(&given))
            .expect("marked"),
        Marked::Failed(failed)
    );
}

#[test]
fn an_entry_nested_to_the_reader_s_depth_is_named_in_its_custody_and_writes_nothing() {
    let scratch = Scratch::new("stop-deep-entry");
    let proc = scratch.0.join("proc");
    fs::create_dir(&proc).expect("an empty table");
    let mut deep = Value::Array(Vec::new());
    for _ in 1..crate::json::MAX_DEPTH {
        deep = Value::Array(vec![deep]);
    }
    let mut case = case(Some("held: x"));
    case.insert("id", deep);
    let held = custody(&scratch, &boot(&scratch), &proc);
    assert_eq!(
        held.mark_custody(7, &mut case, None).expect("marked"),
        Marked::Noted
    );
    let expected = format!(
        "held: x; its marker could not be written under {} ('case' nests {} levels or more, so no custody marker is written), so take this host offline",
        scratch.0.join("custody").display(),
        crate::json::MAX_DEPTH
    );
    assert_eq!(
        case.get("custody"),
        Some(&Value::String(Text::from(expected.as_str())))
    );
    let unbooted = custody(&scratch, &scratch.0.join("no-boot"), &proc);
    let mut deep = Value::Array(Vec::new());
    for _ in 1..crate::json::MAX_DEPTH {
        deep = Value::Array(vec![deep]);
    }
    let mut case = self::case(Some("held: x"));
    case.insert("id", deep);
    assert_eq!(
        unbooted.mark_custody(7, &mut case, None).expect("marked"),
        Marked::Noted
    );
    let expected = format!(
        "held: x; its marker could not be written under {} (the boot identity at {} is unreadable, so no custody marker can be written), so take this host offline",
        scratch.0.join("custody").display(),
        scratch.0.join("no-boot").display()
    );
    assert_eq!(
        case.get("custody"),
        Some(&Value::String(Text::from(expected.as_str()))),
        "the boot check stands ahead of the depth check"
    );
    assert!(!scratch.0.join("custody").exists(), "no marker is written");
}

#[test]
fn a_failed_write_for_an_id_nested_to_the_reader_s_depth_names_the_case_by_its_depth() {
    let scratch = Scratch::new("stop-deep-id");
    let proc = scratch.0.join("proc");
    fs::create_dir(&proc).expect("an empty table");
    let unbooted = custody(&scratch, &scratch.0.join("no-boot"), &proc);
    let given = Text::from("held: y");
    for depth in [crate::json::MAX_DEPTH, 4 * crate::json::MAX_DEPTH] {
        let mut deep = Value::Array(Vec::new());
        for _ in 1..depth {
            deep = Value::Array(vec![deep]);
        }
        let mut entry = Object::new();
        entry.insert("id", deep);
        let marked = unbooted
            .mark_custody(7, &mut entry, Some(&given))
            .expect("marked");
        let expected = format!(
            "the case whose id nests {} levels or more's custody marker could not be written under {}: the boot identity at {} is unreadable, so no custody marker can be written",
            crate::json::MAX_DEPTH,
            scratch.0.join("custody").display(),
            scratch.0.join("no-boot").display()
        );
        assert_eq!(
            marked,
            Marked::Failed(Text::from(expected.as_str())),
            "depth {depth}"
        );
        assert!(entry.get("custody").is_none(), "depth {depth}");
        assert!(!scratch.0.join("custody").exists(), "no marker is written");
        let mut value = entry.remove("id").expect("the id stands");
        while let Value::Array(mut items) = value {
            value = items.pop().unwrap_or(Value::Null);
        }
    }
    let readable = custody(&scratch, &boot(&scratch), &proc);
    let mut deep = Value::Array(Vec::new());
    for _ in 1..crate::json::MAX_DEPTH {
        deep = Value::Array(vec![deep]);
    }
    let mut entry = Object::new();
    entry.insert("id", deep);
    let marked = readable
        .mark_custody(7, &mut entry, Some(&given))
        .expect("marked");
    let expected = format!(
        "the case whose id nests {depth} levels or more's custody marker could not be written under {}: 'case' nests {depth} levels or more, so no custody marker is written",
        scratch.0.join("custody").display(),
        depth = crate::json::MAX_DEPTH
    );
    assert_eq!(
        marked,
        Marked::Failed(Text::from(expected.as_str())),
        "a readable boot identity"
    );
    assert!(!scratch.0.join("custody").exists(), "no marker is written");
    let mut value = entry.remove("id").expect("the id stands");
    while let Value::Array(mut items) = value {
        value = items.pop().unwrap_or(Value::Null);
    }
    let mut shallow = Value::Array(Vec::new());
    for _ in 1..crate::json::MAX_DEPTH - 1 {
        shallow = Value::Array(vec![shallow]);
    }
    let mut entry = Object::new();
    entry.insert("id", shallow);
    let marked = unbooted
        .mark_custody(7, &mut entry, Some(&given))
        .expect("marked");
    let levels = crate::json::MAX_DEPTH - 1;
    let expected = format!(
        "{}{}'s custody marker could not be written under {}: the boot identity at {} is unreadable, so no custody marker can be written",
        "[".repeat(levels),
        "]".repeat(levels),
        scratch.0.join("custody").display(),
        scratch.0.join("no-boot").display()
    );
    assert_eq!(
        marked,
        Marked::Failed(Text::from(expected.as_str())),
        "an id within the depth is written whole"
    );
}

/// A `status` that cannot be read decides nothing of a core dump. A process with no entry
/// in the table has gone, and [`dumping`] gives none for it. A `status` whose read fails
/// with an error that is no absence, a directory at its name, is the error of that read,
/// with its path: it is no reading of a process that the kernel does not dump. The two
/// reads of one dump by a stop proof then cannot disagree in silence: a member whose flag
/// read as set in the walk of the running members, which leaves a sleeping task of a
/// dumped member out, and whose `status` does not read at the listing of the dumped members
/// fails that listing.
///
/// The case rejects a reader that takes each `status` it cannot read for one with no flag:
/// a watch then sends a kill to a leader that may be dumping, and a stop proof prints every
/// member stopped beside a sleeping task that it left out for a dump it then does not name.
#[test]
fn a_status_that_cannot_be_read_decides_nothing_of_a_core_dump() {
    let scratch = Scratch::new("stop-dump-unread");
    let proc = scratch.0.join("proc");
    fs::create_dir_all(&proc).expect("made");
    assert_eq!(dumping(800, &proc).expect("read"), None, "no entry");
    full(&proc, 800, "S", 800, START);
    assert_eq!(dumping(800, &proc).expect("read"), None, "no status");
    let status = proc.join("800/status");
    fs::write(&status, "CoreDumping:\t1\n").expect("written");
    assert_eq!(group_running(800, &proc).expect("read"), []);
    fs::remove_file(&status).expect("removed");
    fs::create_dir(&status).expect("a directory takes the status's name");
    for unread in [
        dumping(800, &proc).map(drop),
        group_dumping(800, &proc).map(drop),
    ] {
        match unread {
            Err(CustodyError::Unread(path, error)) => {
                assert_eq!(path, status);
                assert_eq!(error.raw_os_error(), Some(libc::EISDIR));
            }
            other => panic!("the read of the flag fails with its path, not {other:?}"),
        }
    }
}

/// The marker of a group is made by the write of its case's start, and a later write adds
/// to what that start recorded. In the first half a file stands at the marker's name that
/// holds the host: the marker of an earlier group of the same number, whose recorded member
/// lives in another group. The start's write of the new group's marker leaves that file
/// with its bytes and fails, in the words of a marker that could not be written. In the
/// second half the start's write records the members 7 and 8 of the group 7. The member 8
/// then leaves the group and the member 9 joins it, and the write of a hold records the
/// member 8 still, with its start time, beside the members 7 and 9.
///
/// The case rejects a start that writes its marker over the file at the name, which loses
/// the earlier group's recorded holder, and a later write that replaces the start's census
/// with its own, which loses a recorded member that left the group.
#[test]
fn the_start_s_marker_leaves_a_file_that_holds_and_a_later_write_adds_to_its_census() {
    let scratch = Scratch::new("stop-marker-made");
    let proc = scratch.0.join("proc");
    let held = custody(&scratch, &boot(&scratch), &proc);
    // The earlier group 7 recorded the process 30, which lives in the group 30.
    full(&proc, 30, "S", 30, 900);
    let identity = fs::read_to_string(boot(&scratch)).expect("the boot identity reads");
    let identity = identity.trim();
    let earlier = format!(
        "{{\"boot\": \"{identity}\", \"case\": \"the::earlier\", \"custody\": \"held: x\", \
         \"episode\": \"e0\", \"members\": {{\"30\": 900}}, \"pgid\": 7, \"profile\": \
         \"spdk-volume\", \"role\": \"owner\", \"supervisor\": 1}}\n"
    );
    let marker_file = scratch.0.join("custody/7.json");
    fs::create_dir_all(scratch.0.join("custody")).expect("the custody directory is made");
    fs::write(&marker_file, &earlier).expect("the earlier marker is laid");
    full(&proc, 7, "S", 7, 100);
    let running = Text::from("running: x");
    let mut entry = case(None);
    let marked = held.mark_custody(7, &mut entry, Some(&running));
    assert!(
        matches!(&marked, Ok(Marked::Failed(failure)) if failure.to_string().contains("7.json")),
        "{marked:?}"
    );
    let stands = fs::read_to_string(&marker_file).expect("the earlier marker reads");
    assert_eq!(stands, earlier, "the earlier marker stands as it stood");

    fs::remove_file(&marker_file).expect("the earlier marker goes");
    full(&proc, 8, "S", 7, 200);
    let mut entry = case(None);
    let marked = held.mark_custody(7, &mut entry, Some(&running));
    assert_eq!(marked.expect("marked"), Marked::Written);
    // The member 8 leaves the group for one of its own, and the member 9 joins the group.
    full(&proc, 8, "S", 8, 200);
    full(&proc, 9, "S", 7, 300);
    let mut entry = case(Some("held: y"));
    let marked = held.mark_custody(7, &mut entry, None);
    assert_eq!(marked.expect("marked"), Marked::Written);
    let mut members = Object::new();
    for (pid, start) in [("7", 100_u64), ("8", 200), ("9", 300)] {
        members.insert(pid, Value::Integer(Integer::from(start)));
    }
    assert_eq!(
        marker(&scratch, 7).get("members"),
        Some(&Value::Object(members)),
        "the start's census stands, and the later one adds to it"
    );
}
