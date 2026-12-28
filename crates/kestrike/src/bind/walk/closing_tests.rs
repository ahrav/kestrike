//! The closing passes of a walk read a task the host entered behind the
//! walk's listings, and end the walk only across a span in which the host
//! entered none.
//!
//! The host copies a descriptor table for a new task that will not share
//! its parent's, gives the task its ID, and only then enters it in the
//! process table and among its process's threads. Between the copy and
//! that entry no listing names the task. In each history here one table
//! holds the device when the walk begins and closes it before the walk
//! reads that table, and a task the host has yet to enter holds the device
//! in the copy of that table the host took earlier. Some table holds the
//! device at every instant, so the tests refuse an answer that lacks it.
//! In three histories the copy is the one the host took for a leader's
//! `unshare(CLONE_FILES)`, which the leader installs behind the rounds:
//! a leader beside a thread from before the walk, a leader alone in its
//! process on a table that a task of another process uses too, and a
//! leader that installs the copy inside a closing pass that walks its
//! process from its leader's table, since the pass's listing read no
//! start tick for the process.
//! Seven more histories of such a copy state when a thread on the leader's
//! table does not spare a closing pass its read of the table under the
//! process's ID: the pass's comparison or its listing of the threads
//! fails, the thread started in the walk, or a thread that started in the
//! walk took its ID behind the comparisons.
//! Three histories list a process under the test process's own ID: two
//! over a table that names no calling process, where the walk owes the
//! process every read, and one over a table that names it.
//! Two histories state when a walk whose walker failed ends: behind the
//! round or the closing pass in which the walker failed, ahead of any
//! further round and of that pass's wait.
//!
//! [`Table`] is a scripted process table. Its rounds are those of
//! `task_change_tests::walk`: one walker over the processes
//! [`Queue::list`] queues. The tests run them through [`ended`], as
//! `Host::opened` does, with the table's count of entered tasks and a wait
//! that only records itself, so they judge the answer `Host::opened` gives
//! over such a table. The tests of [`closed`] alone script its three
//! closures. A history numbers its tasks, and the table lists them from
//! [`FIRST_PID`] up unless the test states another ID for number zero.
//!
//! No scripted test depends on time passing or on the count the kernel
//! keeps. Two tests do: one times a walk of a fixture host through
//! `Host::opened`, which waits by the clock, and one reads the running
//! host's own count on both sides of a thread's start.
//!
//! Two tests at the end of the file count what a walk's closing pass and
//! its set of listed process generations hold, over fixture tables planted
//! with processes, threads and descriptors. The byte counts are those of
//! the test allocator on the calling thread, which makes a closing pass
//! alone, taken from before the pass.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ffi::{CStr, CString};
use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::super::fixture::{Fixture, listened};
use super::super::host::Host;
use super::super::identity::{ring_label, walk_label};
use super::super::reading_label_tests::printed;
use super::super::tool_tests::refuse;
use super::{
    CLOSINGS, Directory, ENTRY, Facts, LISTING, Listed, Node, Os, PLANTED_ENTRY, Procfs, Queue,
    RECORDS, ROUNDS, STALLS, Status, TASK_LINKS, Unanswered, Walker, answer, closed, closing,
    ended, entered, entry_guard, settled, slept,
};
use crate::exact_child;
use crate::instrument::{live_bytes, peak_bytes, reset_peak};

/// The time a case's child has to end.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// The ID a scripted table lists a history's task number zero under, above
/// every ID the kernel assigns, so no task of the table is the test's own.
const FIRST_PID: u32 = 1 << 23;
/// The clock tick the walk began in.
const BEGUN: u64 = 1_000;
const DEVICE: Node = Node::Device {
    block: true,
    major: 259,
    minor: 1,
};
const FILE: Node = Node::File {
    major: 8,
    minor: 1,
    inode: 7,
};

fn enoent() -> io::Error {
    io::Error::from_raw_os_error(libc::ENOENT)
}

/// One task the process table lists. A history numbers its tasks, in its
/// script and in the trace of its walk, and the table lists each under the
/// ID its walk states for that number.
#[derive(Debug, Clone)]
struct Task {
    pid: u32,
    tid: u32,
    /// The clock tick the task started in, where its `stat` entry shows one.
    started: Option<u64>,
    /// The descriptors of the task's own table, by number, or `None` for a
    /// thread on its leader's table.
    table: Option<Vec<(u32, Node)>>,
}

impl Task {
    /// The leader of process `pid`, started in tick `started`, on a table
    /// that holds a file, and the device when `device` is set.
    fn leader(pid: u32, started: u64, device: bool) -> Self {
        Self::thread(pid, pid, started, Some(device))
    }

    /// Thread `tid` of `pid`: on its leader's table without `device`, and
    /// otherwise on its own, which holds a file, and the device when
    /// `device` is set.
    fn thread(pid: u32, tid: u32, started: u64, device: Option<bool>) -> Self {
        let table = device.map(|device| {
            let held = device.then_some((3, DEVICE));
            [(0, FILE)].into_iter().chain(held).collect()
        });
        Self {
            pid,
            tid,
            started: Some(started),
            table,
        }
    }
}

/// A read of the walk that a history's change follows, or, for
/// [`Read::Table`], precedes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    /// A listing of the process table has returned its last entry.
    Listed,
    /// A listing of the process table has returned this process's entry.
    Passed(u32),
    /// The open of the table under this process's ID, which follows.
    Table(u32),
    /// The start tick of this thread has been read.
    Tick(u32),
    /// A listing of this process's threads has returned its entries.
    Threads(u32),
    /// This thread's table has been compared with its leader's.
    Compared(u32),
    /// The wait behind a closing pass has ended.
    Waited,
}

/// What the host does at one read.
#[derive(Debug, Clone)]
enum Change {
    /// Enters the task in the process table and counts it.
    Enter(Task),
    /// The task under this thread ID leaves the process table.
    Leave(u32),
    /// The table of the task under this thread ID closes the device.
    Close(u32),
    /// The thread under this ID execs: every other thread of its process
    /// leaves, and it takes the process's ID and the leader's start tick
    /// with its own table.
    Exec(u32),
    /// The host gives this ID to a task.
    Give(u32),
    /// The leader of this process installs a table of its own, as an
    /// `unshare(CLONE_FILES)` ends: the copy the host took of the leader's
    /// table when that call began, which holds the device. Each thread on
    /// the table the leader leaves keeps it.
    Install(u32),
    /// From now on the `stat` entry of the task under this ID shows this
    /// start tick, or none.
    Shows(u32, Option<u64>),
    /// The thread under this ID installs a table of its own, as its
    /// `unshare(CLONE_FILES)` ends: the copy the host took of its leader's
    /// table when that call began, which holds the device.
    Unshare(u32),
}

/// A read of the process table that fails, by its number among the reads
/// of its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// This listing of the process table.
    Listing(usize),
    /// This open of the process table.
    Open(usize),
    /// This listing of a process's threads, which finds the directory gone.
    Threads(usize),
    /// This comparison of a thread's table with its leader's, which reports
    /// no shared table, as a `kcmp` that fails does.
    Comparison(usize),
    /// This open of a descriptor table, which the host refuses for a
    /// reason other than a task that left.
    Table(usize),
}

/// A directory the walk opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// The process table.
    Root,
    /// A process's directory.
    Process(u32),
    /// A process's `task` directory.
    Threads(u32),
    /// The descriptor table of a thread of a process: the leader's under
    /// the process's ID.
    Fd(u32, u32),
}

/// A scripted process table: the tasks the host has entered, the count it
/// keeps of them, the last ID it gave, and the changes it makes at the
/// walk's reads.
struct Table {
    state: Mutex<State>,
    /// The ID the table lists a history's task number zero under: it lists
    /// the task a history numbers `n` under the ID `first + n`.
    first: u32,
    /// The number of the task the table names as the calling process.
    own: Option<u32>,
}

impl Table {
    /// The ID the table lists the task a history numbers `number` under.
    fn id(&self, number: u32) -> u32 {
        self.first.wrapping_add(number)
    }

    /// The directory `path` names, by the numbers of its tasks.
    fn place(&self, path: &CStr) -> Option<Place> {
        let path = path.to_str().ok()?;
        let number = |name: &str| Some(name.parse::<u32>().ok()?.wrapping_sub(self.first));
        match path.split('/').collect::<Vec<_>>()[..] {
            ["."] => Some(Place::Root),
            [pid] => Some(Place::Process(number(pid)?)),
            [pid, "task"] => Some(Place::Threads(number(pid)?)),
            [pid, "fd"] => Some(Place::Fd(number(pid)?, number(pid)?)),
            [pid, "task", tid, "fd"] => Some(Place::Fd(number(pid)?, number(tid)?)),
            _ => None,
        }
    }
}

struct State {
    tasks: Vec<Task>,
    /// The tasks the host has entered since the history began.
    entered: u64,
    last: u32,
    /// Each change with the read it is made at and that read's number
    /// among the reads equal to it.
    script: Vec<(Read, usize, Vec<Change>)>,
    fault: Option<Fault>,
    /// The reads a change can be made at, in order.
    reads: Vec<Read>,
    /// Listings and opens of the process table so far.
    listings: usize,
    opens: usize,
    /// Opens of a descriptor table so far.
    tables: usize,
    /// Listings of a process's threads, and comparisons of a thread's table
    /// with its leader's, so far.
    thread_listings: usize,
    comparisons: usize,
    /// The reads and changes that order the history, in order.
    trace: Vec<String>,
}

impl State {
    /// Makes the changes the script holds for this occurrence of `read`.
    fn at(&mut self, read: Read) {
        self.reads.push(read);
        let nth = self.reads.iter().filter(|made| **made == read).count();
        let due: Vec<Change> = (self.script.iter())
            .filter(|(at, number, _)| (*at, *number) == (read, nth))
            .flat_map(|(_, _, changes)| changes.clone())
            .collect();
        for change in due {
            self.make(change);
        }
    }

    fn make(&mut self, change: Change) {
        match change {
            Change::Enter(task) => {
                self.trace.push(format!("enter {}", task.tid));
                self.tasks.push(task);
                self.entered += 1;
            }
            Change::Leave(tid) => {
                self.trace.push(format!("leave {tid}"));
                self.tasks.retain(|task| task.tid != tid);
            }
            Change::Close(tid) => {
                let task = self.tasks.iter_mut().find(|task| task.tid == tid);
                let table = task.and_then(|task| task.table.as_mut()).unwrap();
                table.retain(|(_, node)| *node != DEVICE);
            }
            Change::Exec(tid) => {
                let pid = self.task(tid).unwrap().pid;
                let started = self.task(pid).unwrap().started;
                self.trace.push(format!("exec {tid}"));
                self.tasks.retain(|task| task.pid != pid || task.tid == tid);
                let task = self.tasks.iter_mut().find(|task| task.tid == tid).unwrap();
                (task.tid, task.started) = (pid, started);
            }
            Change::Give(id) => self.last = id,
            Change::Unshare(tid) => {
                self.trace.push(format!("unshare {tid}"));
                let task = self.tasks.iter_mut().find(|task| task.tid == tid).unwrap();
                task.table = Task::thread(task.pid, tid, 0, Some(true)).table;
            }
            Change::Install(pid) => {
                self.trace.push(format!("install {pid}"));
                let left = self.task(pid).unwrap().table.clone();
                for task in &mut self.tasks {
                    if task.pid == pid && task.tid == pid {
                        task.table = Task::leader(pid, 0, true).table;
                    } else if task.pid == pid && task.table.is_none() {
                        task.table.clone_from(&left);
                    }
                }
            }
            Change::Shows(tid, started) => {
                let task = self.tasks.iter_mut().find(|task| task.tid == tid);
                task.unwrap().started = started;
            }
        }
    }

    fn task(&self, tid: u32) -> Option<&Task> {
        self.tasks.iter().find(|task| task.tid == tid)
    }

    /// The IDs of the threads of `pid`, its leader among them, ascending.
    fn threads(&self, pid: u32) -> Vec<u32> {
        let mut tids: Vec<u32> = (self.tasks.iter())
            .filter(|task| task.pid == pid)
            .map(|task| task.tid)
            .collect();
        tids.sort_unstable();
        tids
    }

    /// The descriptors of the table thread `tid` of `pid` uses.
    fn table(&self, pid: u32, tid: u32) -> io::Result<Vec<(u32, Node)>> {
        let task = self.task(tid).filter(|task| task.pid == pid);
        let own = task.ok_or_else(enoent)?.table.clone();
        own.or_else(|| self.task(pid)?.table.clone())
            .ok_or_else(enoent)
    }
}

impl Os for Table {
    type Table = Place;

    fn status(&self, path: &CStr) -> io::Result<Status> {
        let state = self.state.lock().unwrap();
        let (size, links) = match self.place(path).ok_or_else(enoent)? {
            Place::Root => (0, 2),
            Place::Process(pid) | Place::Threads(pid) => {
                let threads = state.threads(pid).len();
                if threads == 0 {
                    return Err(enoent());
                }
                (0, TASK_LINKS + libc::nlink_t::try_from(threads).unwrap())
            }
            Place::Fd(pid, tid) => (state.table(pid, tid)?.len(), 2),
        };
        Ok(Status {
            size: libc::off_t::try_from(size).unwrap(),
            links,
        })
    }

    fn open(&self, path: &CStr) -> io::Result<Place> {
        let mut state = self.state.lock().unwrap();
        let place = self.place(path).ok_or_else(enoent)?;
        match place {
            Place::Root => {
                state.opens += 1;
                if state.fault == Some(Fault::Open(state.opens)) {
                    return Err(io::Error::other("the process table did not open"));
                }
            }
            Place::Process(pid) | Place::Threads(pid) => {
                if state.threads(pid).is_empty() {
                    return Err(enoent());
                }
            }
            Place::Fd(pid, tid) => {
                if pid == tid {
                    state.at(Read::Table(pid));
                }
                state.table(pid, tid)?;
                let thread = if pid == tid {
                    String::new()
                } else {
                    format!("/{tid}")
                };
                state.tables += 1;
                if state.fault == Some(Fault::Table(state.tables)) {
                    state.trace.push(format!("table {pid}{thread} unread"));
                    return Err(io::Error::other("the descriptor table did not open"));
                }
                state.trace.push(format!("table {pid}{thread}"));
            }
        }
        Ok(place)
    }

    fn entries(
        &self,
        place: &Place,
        _records: &mut [u8],
        mut visit: impl FnMut(&CStr),
    ) -> io::Result<()> {
        let mut name = |number: u32| visit(&CString::new(number.to_string()).unwrap());
        let mut state = self.state.lock().unwrap();
        match *place {
            Place::Root => {
                state.listings += 1;
                if state.fault == Some(Fault::Listing(state.listings)) {
                    return Err(io::Error::other("the listing did not read"));
                }
                // The kernel lists the process table in ascending ID order,
                // and a listing names the processes the table holds as it
                // reaches each ID.
                let mut named = Vec::new();
                while let Some(pid) = (state.tasks.iter())
                    .map(|task| task.pid)
                    .filter(|pid| named.last().is_none_or(|passed| pid > passed))
                    .min()
                {
                    name(self.id(pid));
                    named.push(pid);
                    state.at(Read::Passed(pid));
                }
                state.trace.push(format!("list {named:?}"));
                state.at(Read::Listed);
            }
            Place::Process(_) => return Err(enoent()),
            Place::Threads(pid) => {
                state.thread_listings += 1;
                if state.fault == Some(Fault::Threads(state.thread_listings)) {
                    state.trace.push(format!("threads {pid} unread"));
                    return Err(enoent());
                }
                let tids = state.threads(pid);
                tids.iter().for_each(|tid| name(self.id(*tid)));
                let others: Vec<u32> = tids.into_iter().filter(|tid| *tid != pid).collect();
                state.trace.push(format!("threads {pid} {others:?}"));
                state.at(Read::Threads(pid));
            }
            Place::Fd(pid, tid) => {
                let table = state.table(pid, tid)?;
                table.into_iter().for_each(|(fd, _)| name(fd));
            }
        }
        Ok(())
    }

    fn node(&self, place: &Place, name: &CStr) -> io::Result<Option<Node>> {
        let fd: u32 = name.to_str().unwrap().parse().unwrap();
        let Place::Fd(pid, tid) = *place else {
            return Err(enoent());
        };
        let table = self.state.lock().unwrap().table(pid, tid)?;
        let held = table.into_iter().find(|(number, _)| *number == fd);
        held.map(|(_, node)| Some(node)).ok_or_else(enoent)
    }

    fn shares_leader_table(&self, pid: u32, tid: u32) -> bool {
        let (pid, tid) = (pid.wrapping_sub(self.first), tid.wrapping_sub(self.first));
        let mut state = self.state.lock().unwrap();
        state.comparisons += 1;
        let failed = state.fault == Some(Fault::Comparison(state.comparisons));
        let task = state.task(tid).filter(|task| task.pid == pid);
        let shared = !failed && task.is_some_and(|task| task.table.is_none());
        state.at(Read::Compared(tid));
        shared
    }

    fn started(&self, pid: u32, tid: u32) -> Option<u64> {
        let (pid, tid) = (pid.wrapping_sub(self.first), tid.wrapping_sub(self.first));
        let mut state = self.state.lock().unwrap();
        let task = state.task(tid).filter(|task| task.pid == pid);
        let started = task.and_then(|task| task.started);
        state.at(Read::Tick(tid));
        started
    }

    fn last_task(&self) -> Option<u32> {
        Some(self.id(self.state.lock().unwrap().last))
    }

    fn own_process(&self) -> Option<u32> {
        self.own.map(|number| self.id(number))
    }
}

/// One history: the tasks the process table holds as the walk begins, the
/// last ID the host gave before it, the changes the host makes at the
/// walk's reads, and a read that fails.
struct History {
    tasks: Vec<Task>,
    last: u32,
    script: Vec<(Read, usize, Vec<Change>)>,
    fault: Option<Fault>,
}

/// What one walk over a [`History`] did.
struct Walked {
    answer: Option<Vec<Node>>,
    /// The cause of a walk that has no answer.
    unanswered: Option<Unanswered>,
    /// The listings, the opens of descriptor tables, the counts, the waits
    /// and the changes of tasks, in order.
    trace: Vec<String>,
}

impl History {
    /// Runs [`walk_from`](Self::walk_from) over a table that lists the
    /// history's tasks from [`FIRST_PID`] up and names no calling process.
    fn walk(self) -> Walked {
        self.walk_from(FIRST_PID, None)
    }

    /// Runs one walk over the history to its end, on a kernel that reports
    /// table sizes and resolves `kcmp`: rounds of one walker, then the
    /// closing passes. The table lists the task the history numbers `n`
    /// under the ID `first + n`, and names the task numbered `own` as the
    /// calling process. The rounds leave that process to their caller, as
    /// [`Queue::list`] does, so a closing pass alone takes it up.
    fn walk_from(self, first: u32, own: Option<u32>) -> Walked {
        let table = Table {
            first,
            own,
            state: Mutex::new(State {
                tasks: self.tasks,
                entered: 0,
                last: self.last,
                script: self.script,
                fault: self.fault,
                reads: Vec::new(),
                listings: 0,
                opens: 0,
                tables: 0,
                thread_listings: 0,
                comparisons: 0,
                trace: Vec::new(),
            }),
        };
        let facts = Facts {
            reports_count: true,
            kcmp: true,
            begun: Some(BEGUN),
            walkers: 1,
        };
        let found = Mutex::new(Ok(Vec::new()));
        let matches = |_| true;
        let round = |seen: &mut BTreeSet<Listed>| {
            let queue = Queue::<Place>::default();
            let listed = queue.list(&table, &Place::Root, seen);
            Walker::new(&table, &queue, &matches, facts).walk(&found);
            listed
        };
        let count = || {
            let mut state = table.state.lock().unwrap();
            state.trace.push("count".to_owned());
            Some(state.entered)
        };
        let wait = || {
            let mut state = table.state.lock().unwrap();
            state.trace.push("wait".to_owned());
            state.at(Read::Waited);
            Ok(())
        };
        let walked = ended(&table, &matches, facts, &found, round, Some((count, wait)));
        let answer = answer(found, walked);
        Walked {
            unanswered: answer.as_ref().err().copied(),
            answer: answer.ok(),
            trace: table.state.into_inner().unwrap().trace,
        }
    }
}

impl Walked {
    /// The listings of the process table and of threads, and the changes of
    /// tasks, that precede the first count: those of the rounds.
    fn rounds(&self) -> Vec<&str> {
        let trace = self.trace.iter().map(String::as_str);
        trace
            .take_while(|entry| *entry != "count")
            .filter(|entry| !entry.starts_with("table"))
            .collect()
    }

    /// The counts, the waits, the listings of the process table and the
    /// changes of tasks from the first count on: those of the closing
    /// passes.
    fn closing(&self) -> Vec<&str> {
        let trace = self.trace.iter().map(String::as_str);
        trace
            .skip_while(|entry| *entry != "count")
            .filter(|entry| !entry.starts_with("table") && !entry.starts_with("threads"))
            .collect()
    }

    /// Every entry of the trace from the first count on: the counts, the
    /// waits, the listings, the opens of descriptor tables and the changes
    /// of tasks of the closing passes, in order.
    fn behind_the_rounds(&self) -> Vec<&str> {
        let trace = self.trace.iter().map(String::as_str);
        trace.skip_while(|entry| *entry != "count").collect()
    }

    /// Whether a closing pass opened the table `table` names in the trace.
    fn closing_read(&self, table: &str) -> bool {
        let trace = self.trace.iter().skip_while(|entry| *entry != "count");
        trace.into_iter().any(|entry| entry == table)
    }
}

/// The process table holds one process, whose table holds the device. The
/// host has copied that table for a process it has yet to enter, under an
/// ID given before the walk, and the first process closes the device as
/// the walk opens its table. The host enters the new process behind the
/// second listing of the process table, which names no new process and
/// ends the rounds. The first closing pass lists the new process and reads
/// its table, and the count stands across it.
#[test]
fn a_process_entered_behind_the_rounds_last_listing_is_read_by_a_closing_pass() {
    let walked = History {
        tasks: vec![Task::leader(100, 800, true)],
        last: 101,
        script: vec![
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (
                Read::Listed,
                2,
                vec![Change::Enter(Task::leader(101, BEGUN + 1, true))],
            ),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.rounds(),
        ["list [100]", "list [100]", "enter 101"],
        "premise: the rounds listed the process table twice, and the host entered the process \
         behind the second listing"
    );
    assert_eq!(walked.answer, Some(vec![DEVICE, FILE]));
    assert_eq!(
        walked.closing(),
        ["count", "list [100, 101]", "wait", "count"],
        "one closing pass listed the entered process, and the count stood across it"
    );
    assert!(walked.closing_read("table 101"), "{:?}", walked.trace);
}

/// A leader and a thread that started before the walk share a table that
/// holds the device. The host has copied that table for a new thread, under
/// an ID given before the walk, and the earlier thread closes the device
/// as the walk opens the table. The host enters the new thread behind the
/// walk's last reads of the process: the recheck's listing of the threads
/// and the start tick read for the earlier thread. The second round lists
/// the process as one it has walked. The closing pass lists the process's
/// threads again and reads the new thread's table.
#[test]
fn a_thread_entered_behind_its_process_s_last_listing_is_read_by_a_closing_pass() {
    let joined = Task::thread(100, 102, BEGUN + 1, Some(true));
    let walked = History {
        tasks: vec![
            Task::leader(100, 800, true),
            Task::thread(100, 101, 900, None),
        ],
        last: 102,
        script: vec![
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (Read::Tick(101), 3, vec![Change::Enter(joined)]),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.rounds(),
        [
            "list [100]",
            "threads 100 [101]",
            "threads 100 [101]",
            "enter 102",
            "list [100]"
        ],
        "premise: the rounds listed the process's threads twice, and the host entered the \
         thread behind the second listing"
    );
    assert_eq!(walked.answer, Some(vec![DEVICE, FILE]));
    assert_eq!(walked.closing(), ["count", "list [100]", "wait", "count"]);
    assert!(walked.closing_read("table 100/102"), "{:?}", walked.trace);
}

/// The form that needs single-threaded processes alone. Process 500 holds
/// the device and has forked process 900, under an ID the host gave before
/// the walk, after which the ID cursor turned back to 20. The host enters
/// 900 behind the first listing, which therefore lacks it, and 500 closes
/// the device as the walk opens its table. As the second listing has
/// passed 500, process 900 forks 21, an ID that listing has passed, and
/// leaves before the listing reaches it. That listing names no new process
/// and the last ID has risen, so the rounds end with the device in the
/// table of 21 alone. The closing pass lists 21 and reads its table.
#[test]
fn a_child_under_an_id_a_listing_had_passed_is_read_once_its_unlisted_parent_has_left() {
    let walked = History {
        tasks: vec![Task::leader(500, 800, true)],
        last: 20,
        script: vec![
            (
                Read::Listed,
                1,
                vec![Change::Enter(Task::leader(900, BEGUN + 1, true))],
            ),
            (Read::Table(500), 1, vec![Change::Close(500)]),
            (
                Read::Passed(500),
                2,
                vec![
                    Change::Enter(Task::leader(21, BEGUN + 2, true)),
                    Change::Give(21),
                    Change::Leave(900),
                ],
            ),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.rounds(),
        [
            "list [500]",
            "enter 900",
            "enter 21",
            "leave 900",
            "list [500]"
        ],
        "premise: neither listing of the rounds named the parent or its child"
    );
    assert_eq!(walked.answer, Some(vec![DEVICE, FILE]));
    assert_eq!(
        walked.closing(),
        ["count", "list [21, 500]", "wait", "count"]
    );
    assert!(walked.closing_read("table 21"), "{:?}", walked.trace);
}

/// The host enters the process behind the first closing pass's listing, so
/// that pass reads no table of it, and the count that follows the pass's
/// wait has moved. The walk makes a second pass, which lists the process
/// and reads its table, and ends on the count that stands across that
/// pass.
#[test]
fn a_process_entered_behind_a_closing_listing_moves_the_count_and_is_read_by_the_next_pass() {
    let walked = History {
        tasks: vec![Task::leader(100, 800, true)],
        last: 101,
        script: vec![
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (
                Read::Listed,
                3,
                vec![Change::Enter(Task::leader(101, BEGUN + 1, true))],
            ),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.rounds(),
        ["list [100]", "list [100]"],
        "premise: the rounds ended without the process"
    );
    assert_eq!(walked.answer, Some(vec![DEVICE, FILE]));
    assert_eq!(
        walked.closing(),
        [
            "count",
            "list [100]",
            "enter 101",
            "wait",
            "count",
            "list [100, 101]",
            "wait",
            "count"
        ],
        "the host entered the process behind the first pass's listing, and a second pass \
         followed the moved count"
    );
}

/// The thread the host enters behind the walk's last listing of its
/// process's threads execs at once: the earlier thread and the leader
/// leave, and the thread takes the process's ID and the leader's start
/// tick with its own table, which holds the device. The second round and
/// the closing pass both list the process as one the walk has walked, with
/// no other thread. The closing pass finds no thread that started before
/// the walk, so it reads the table under the process's ID again.
#[test]
fn a_thread_that_took_its_process_s_id_by_exec_behind_the_last_listing_is_read_again() {
    let joined = Task::thread(100, 102, BEGUN + 1, Some(true));
    let walked = History {
        tasks: vec![
            Task::leader(100, 800, true),
            Task::thread(100, 101, 900, None),
        ],
        last: 102,
        script: vec![
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (
                Read::Tick(101),
                3,
                vec![Change::Enter(joined), Change::Exec(102)],
            ),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.rounds(),
        [
            "list [100]",
            "threads 100 [101]",
            "threads 100 [101]",
            "enter 102",
            "exec 102",
            "list [100]"
        ],
        "premise: the thread entered and execed behind the rounds' last listing of the threads"
    );
    assert_eq!(walked.answer, Some(vec![DEVICE, FILE]));
    assert_eq!(walked.closing(), ["count", "list [100]", "wait", "count"]);
    assert!(walked.closing_read("table 100"), "{:?}", walked.trace);
}

/// The ID a table lists a history's task number zero under so that it
/// lists number 100 under the test process's own ID.
fn own_at_100() -> u32 {
    std::process::id().wrapping_sub(100)
}

/// The entries of `trace` behind the first count that list the threads of
/// process `pid`.
fn closing_listings(trace: &[String], pid: u32) -> usize {
    let listing = format!("threads {pid} ");
    let closing = trace.iter().skip_while(|entry| *entry != "count");
    closing.filter(|entry| entry.starts_with(&listing)).count()
}

/// The process table of another PID namespace can list a process under
/// the number the calling process holds in its own. Such a table names no
/// calling process, and the walk owes that process every read it owes
/// another. The table here lists the process under the test process's own
/// ID. The thread the host enters behind the rounds' last listing execs at
/// once: the earlier thread and the leader leave, and the thread takes the
/// process's ID and the leader's start tick with its own table, which
/// holds the device. The closing pass finds no other thread, so it reads
/// the table under the process's ID again.
#[test]
fn a_process_listed_under_the_caller_s_number_by_a_table_that_names_no_caller_is_read_again() {
    let joined = Task::thread(100, 102, BEGUN + 1, Some(true));
    let walked = History {
        tasks: vec![
            Task::leader(100, 800, true),
            Task::thread(100, 101, 900, None),
        ],
        last: 102,
        script: vec![
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (
                Read::Listed,
                2,
                vec![Change::Enter(joined), Change::Exec(102)],
            ),
        ],
        fault: None,
    }
    .walk_from(own_at_100(), None);
    let steps: Vec<&str> = (walked.rounds().into_iter())
        .filter(|entry| !entry.starts_with("threads"))
        .collect();
    assert_eq!(
        steps,
        ["list [100]", "list [100]", "enter 102", "exec 102"],
        "premise: the thread entered and execed behind the rounds' last listing"
    );
    assert_eq!(walked.answer, Some(vec![DEVICE, FILE]));
    assert_eq!(walked.closing(), ["count", "list [100]", "wait", "count"]);
    assert!(walked.closing_read("table 100"), "{:?}", walked.trace);
}

/// The walk skips a thread that `kcmp` places on its leader's table only
/// when the first listed thread started before the walk. That holds of a
/// process a table lists under the test process's own ID while it names no
/// calling process: the one other thread started during the walk, so the
/// walk reads its table whatever `kcmp` reports. The case tests
/// `Walker::threads` alone: it walks with `kcmp` over a table that names
/// no calling process, and `Host::opened` walks such a table without
/// `kcmp`, where no comparison skips a thread.
#[test]
fn a_thread_of_a_process_listed_under_the_caller_s_number_is_skipped_by_no_comparison_alone() {
    let walked = History {
        tasks: vec![
            Task::leader(100, 800, false),
            Task::thread(100, 101, BEGUN + 1, None),
        ],
        last: 101,
        script: Vec::new(),
        fault: None,
    }
    .walk_from(own_at_100(), None);
    assert_eq!(walked.answer, Some(vec![FILE]), "premise");
    assert!(
        walked.trace.iter().any(|entry| entry == "table 100/101"),
        "{:?}",
        walked.trace
    );
}

/// Where the table names the process as the calling one, the walk leaves
/// that process's threads to its leader's table: the walker threads are
/// among them, started during the walk on that table. The closing pass
/// lists the process's threads once and reads no table of the thread that
/// `kcmp` places on the leader's, though the first listed thread started
/// during the walk. It then leaves the process without a recheck: it lists
/// the threads no second time and does not read the table under the
/// process's ID again.
#[test]
fn the_process_a_table_names_as_the_caller_is_read_through_its_leader_and_not_rechecked() {
    let walked = History {
        tasks: vec![
            Task::leader(100, 800, false),
            Task::thread(100, 101, BEGUN + 1, None),
        ],
        last: 101,
        script: Vec::new(),
        fault: None,
    }
    .walk_from(own_at_100(), Some(100));
    assert_eq!(
        walked.closing(),
        ["count", "list [100]", "wait", "count"],
        "premise: one closing pass listed the process"
    );
    assert!(
        !walked.closing_read("table 100/101"),
        "the pass read the table of a thread on the calling process's leader's table: {:?}",
        walked.trace
    );
    assert_eq!(
        closing_listings(&walked.trace, 100),
        1,
        "the pass rechecked the calling process: {:?}",
        walked.trace
    );
    assert!(
        !walked.closing_read("table 100"),
        "the pass rechecked the calling process: {:?}",
        walked.trace
    );
    assert_eq!(walked.answer, Some(Vec::new()), "{:?}", walked.trace);
}

/// A leader and a thread that started before the walk share a table that
/// holds the device. The host has copied that table for the leader's
/// `unshare(CLONE_FILES)`, and the thread closes the device as the walk
/// opens the table. The leader installs the copy behind the rounds' last
/// listing, and the thread keeps the table the leader left. The closing
/// pass lists the thread first, as one that started before the walk: it
/// shows that no exec replaced the leader, while `kcmp` places it on
/// another table than the leader's. So the pass reads the thread's table,
/// and the table under the process's ID again.
#[test]
fn a_copy_the_leader_installs_behind_the_rounds_is_read_under_the_process_s_id() {
    let walked = History {
        tasks: vec![
            Task::leader(100, 800, true),
            Task::thread(100, 101, 900, None),
        ],
        last: 101,
        script: vec![
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (Read::Listed, 2, vec![Change::Install(100)]),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.rounds(),
        [
            "list [100]",
            "threads 100 [101]",
            "threads 100 [101]",
            "list [100]",
            "install 100"
        ],
        "premise: the leader installed the copy behind the rounds' last listing"
    );
    assert_eq!(walked.answer, Some(vec![DEVICE, FILE]));
    assert_eq!(walked.closing(), ["count", "list [100]", "wait", "count"]);
    assert!(walked.closing_read("table 100/101"), "{:?}", walked.trace);
    assert!(walked.closing_read("table 100"), "{:?}", walked.trace);
}

/// A leader alone in its process uses a table that the leader of another
/// process uses too, as after a `clone` with `CLONE_FILES` and without
/// `CLONE_THREAD`, and the table holds the device. The host has copied
/// that table for the first leader's `unshare(CLONE_FILES)`, and the other
/// process closes the device as the walk's first listing ends, before the
/// walk opens either table: the history gives each leader a table of the
/// same content and closes the device in both at one read. The first
/// leader installs the copy behind the rounds'
/// last listing. Its process shows no other thread, so its recheck has no
/// witness, and the closing pass reads the table under the process's ID
/// again by the rule for a process without one, which no comparison
/// decides. That read reports the device.
#[test]
fn a_copy_a_lone_leader_installs_behind_the_rounds_is_read_for_want_of_a_witness() {
    let walked = History {
        tasks: vec![Task::leader(100, 800, true), Task::leader(200, 800, true)],
        last: 200,
        script: vec![
            (
                Read::Listed,
                1,
                vec![Change::Close(100), Change::Close(200)],
            ),
            (Read::Listed, 2, vec![Change::Install(100)]),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.rounds(),
        ["list [100, 200]", "list [100, 200]", "install 100"],
        "premise: neither process showed a second thread, and the leader installed the copy \
         behind the rounds' last listing"
    );
    assert_eq!(walked.answer, Some(vec![DEVICE, FILE]));
    assert_eq!(
        walked.closing(),
        ["count", "list [100, 200]", "wait", "count"]
    );
    assert!(walked.closing_read("table 100"), "{:?}", walked.trace);
}

/// A use the walk does not show, as the module documentation names it. A
/// leader and a thread that started before the walk share a table that
/// holds the device. The host has copied that table for the thread's
/// `unshare(CLONE_FILES)`, and the leader closes the device as the walk
/// opens the table. The thread installs the copy during the wait behind
/// the closing pass, whose comparison placed it on the leader's table. The
/// call enters no task, so the count stands across the pass and its wait,
/// and the walk reads nothing behind the wait: its answer lacks the
/// device, which some table held at every instant. A walk that compared
/// the thread again behind its wait would read the copy, and this test
/// would then state that answer.
#[test]
fn a_copy_a_thread_s_unshare_installs_behind_the_last_pass_is_not_in_the_answer() {
    let walked = History {
        tasks: vec![
            Task::leader(100, 800, true),
            Task::thread(100, 101, 900, None),
        ],
        last: 101,
        script: vec![
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (Read::Waited, 1, vec![Change::Unshare(101)]),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.closing(),
        ["count", "list [100]", "wait", "unshare 101", "count"],
        "premise: one closing pass, and the thread installed its copy behind it"
    );
    assert!(
        !walked.closing_read("table 100/101"),
        "premise: the pass's comparison placed the thread on its leader's table: {:?}",
        walked.trace
    );
    assert_eq!(
        walked.answer,
        Some(vec![FILE]),
        "the limit the module documentation names: {:?}",
        walked.trace
    );
}

/// The history of
/// [`a_copy_the_leader_installs_behind_the_rounds_is_read_under_the_process_s_id`],
/// with the leader's `stat` entry showing no start tick from the rounds'
/// last listing on, where `install` is set, and the install as the first
/// closing pass lists the process's threads. The pass lists the process
/// without the tick the rounds read for it, takes it for one no listing
/// named and walks it from its leader's table.
fn listed_without_its_tick(install: bool) -> Walked {
    let installs = (Read::Threads(100), 3, vec![Change::Install(100)]);
    History {
        tasks: vec![
            Task::leader(100, 800, true),
            Task::thread(100, 101, 900, None),
        ],
        last: 101,
        script: [
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (Read::Tick(100), 2, vec![Change::Shows(100, None)]),
        ]
        .into_iter()
        .chain(install.then_some(installs))
        .collect(),
        fault: None,
    }
    .walk()
}

/// A closing pass walks a process from its leader's table where its
/// listing reads another start tick for the process than the rounds read,
/// or none. That read precedes the pass's comparisons of the process's
/// threads. Here the leader installs the copy the host took for its
/// `unshare(CLONE_FILES)` between the two, and the thread, one from before
/// the walk, keeps the table the leader left: `kcmp` places it on another
/// table than the leader's. The pass rechecks the process as it rechecks
/// one it takes up at its threads, and reads the table under the
/// process's ID again behind the comparisons.
#[test]
fn a_process_a_closing_pass_walks_from_its_leader_s_table_is_rechecked_as_the_pass_s_own() {
    let walked = listed_without_its_tick(true);
    let behind = walked.behind_the_rounds();
    let installed = [
        "count",
        "list [100]",
        "table 100",
        "threads 100 [101]",
        "install 100",
    ];
    assert!(
        behind.starts_with(&installed),
        "premise: the pass read the table under the process's ID, and the leader installed the \
         copy before the pass compared the thread: {:?}",
        walked.trace
    );
    assert_eq!(
        walked.answer,
        Some(vec![DEVICE, FILE]),
        "{:?}",
        walked.trace
    );
    assert_eq!(
        behind[installed.len()..],
        [
            "table 100/101",
            "table 100",
            "threads 100 [101]",
            "wait",
            "count"
        ]
    );
}

/// The sibling without the install: `kcmp` places the thread from before
/// the walk on the leader's table, which shows that the process's ID names
/// the table the pass read, so the pass reads that table once.
#[test]
fn a_process_a_closing_pass_walks_from_its_leader_s_table_is_read_once_where_a_thread_shows_it() {
    let walked = listed_without_its_tick(false);
    assert_eq!(walked.answer, Some(vec![FILE]), "{:?}", walked.trace);
    assert_eq!(
        walked.behind_the_rounds(),
        [
            "count",
            "list [100]",
            "table 100",
            "threads 100 [101]",
            "threads 100 [101]",
            "wait",
            "count"
        ]
    );
}

/// A leader and a thread that started before the walk share a table that
/// holds the device, which the thread closes as the walk opens the table,
/// and the host has copied that table for the leader's
/// `unshare(CLONE_FILES)`. The host gave the ID `last` last before the
/// walk, and makes the changes of `script` behind that close.
fn unshared(last: u32, script: Vec<(Read, usize, Vec<Change>)>, fault: Option<Fault>) -> Walked {
    let closes = (Read::Table(100), 1, vec![Change::Close(100)]);
    History {
        tasks: vec![
            Task::leader(100, 800, true),
            Task::thread(100, 101, 900, None),
        ],
        last,
        script: [closes].into_iter().chain(script).collect(),
        fault,
    }
    .walk()
}

impl Walked {
    /// Whether a round opened the table `table` names in the trace.
    fn round_read(&self, table: &str) -> bool {
        let trace = self.trace.iter().take_while(|entry| *entry != "count");
        trace.into_iter().any(|entry| entry == table)
    }

    /// Every entry of the trace behind the first count and ahead of the
    /// first wait: the listings, the opens of descriptor tables and the
    /// changes of tasks of the first closing pass, in order.
    fn first_pass(&self) -> Vec<&str> {
        let behind = self.behind_the_rounds().into_iter().skip(1);
        behind.take_while(|entry| *entry != "wait").collect()
    }
}

/// A closing pass asks its own comparisons alone which table the
/// process's ID names. The round's comparison placed the thread on the
/// leader's table. The first closing pass's comparison of the thread
/// fails, and the leader then installs the copy. A comparison that fails
/// places no thread, so the pass reads the thread's table, and the table
/// under the process's ID again, behind the install.
#[test]
fn a_closing_pass_whose_comparison_fails_reads_the_table_under_the_process_s_id_again() {
    let installs = (Read::Compared(101), 2, vec![Change::Install(100)]);
    let walked = unshared(101, vec![installs], Some(Fault::Comparison(2)));
    assert!(
        walked.round_read("table 100") && !walked.round_read("table 100/101"),
        "premise: the round's comparison placed the thread on the leader's table: {:?}",
        walked.trace
    );
    assert_eq!(
        walked.answer,
        Some(vec![DEVICE, FILE]),
        "{:?}",
        walked.trace
    );
    assert_eq!(
        walked.first_pass(),
        [
            "list [100]",
            "threads 100 [101]",
            "install 100",
            "table 100/101",
            "table 100",
            "threads 100 [101]"
        ]
    );
}

/// The leader installs the copy behind the rounds' last listing, and the
/// first closing pass's listing of the process's threads finds their
/// directory gone. The pass has compared no thread, so none shows which
/// table the process's ID names: its recheck lists the thread, reads its
/// table, and reads the table under the process's ID again.
#[test]
fn a_closing_pass_whose_listing_of_the_threads_fails_reads_the_table_under_the_process_s_id_again()
{
    let installs = (Read::Listed, 2, vec![Change::Install(100)]);
    let walked = unshared(101, vec![installs], Some(Fault::Threads(3)));
    assert!(
        walked.round_read("table 100") && !walked.round_read("table 100/101"),
        "premise: the round's comparison placed the thread on the leader's table: {:?}",
        walked.trace
    );
    assert_eq!(
        walked.answer,
        Some(vec![DEVICE, FILE]),
        "{:?}",
        walked.trace
    );
    assert_eq!(
        walked.first_pass(),
        [
            "list [100]",
            "threads 100 unread",
            "threads 100 [101]",
            "table 100/101",
            "table 100",
            "threads 100 [101]"
        ]
    );
}

/// The first closing pass's comparison places the first listed thread,
/// one from before the walk, on the leader's table. Behind the comparison
/// that thread exits, the leader installs the copy and starts a thread on
/// it, and the host gives that thread the ID of the one that exited. The
/// recheck reads the start tick under the ID behind the comparisons, and
/// finds a thread that started in the walk: the ID names no thread that
/// shows which table the process's ID named. So the pass reads the table
/// under the process's ID again.
#[test]
fn a_thread_that_took_the_first_listed_thread_s_id_behind_the_comparisons_does_not_show_the_table()
{
    let taken = vec![
        Change::Leave(101),
        Change::Install(100),
        Change::Give(101),
        Change::Enter(Task::thread(100, 101, BEGUN + 1, None)),
    ];
    let walked = unshared(150, vec![(Read::Compared(101), 2, taken)], None);
    let swapped = [
        "list [100]",
        "threads 100 [101]",
        "leave 101",
        "install 100",
        "enter 101",
    ];
    let pass = walked.first_pass();
    assert!(
        !walked.round_read("table 100/101") && pass.starts_with(&swapped),
        "premise: a round and the pass each compared the thread from before the walk, and the \
         other thread took its ID behind the pass's comparison: {:?}",
        walked.trace
    );
    assert_eq!(
        walked.answer,
        Some(vec![DEVICE, FILE]),
        "{:?}",
        walked.trace
    );
    assert_eq!(
        pass[swapped.len()..],
        [
            "table 100/101",
            "threads 100 [101]",
            "table 100/101",
            "table 100",
            "threads 100 [101]"
        ]
    );
}

/// The first listed thread, one from before the walk, holds a table of
/// its own that never held the device, and the second, from before the
/// walk as well, uses the leader's. The first closing pass's comparisons
/// place the second thread on the leader's table. Behind them that thread
/// exits, the leader installs the copy and starts a thread on it, and the
/// host gives that thread the ID of the one that exited. No comparison of
/// that pass or a later one places the first listed thread on the
/// leader's table, and each pass skips the table of the thread on it, so
/// the read under the process's ID alone reaches the copy. The recheck
/// reads the start tick under the ID the comparisons placed there, finds
/// a thread that started in the walk, and makes that read.
#[test]
fn a_thread_that_took_the_id_of_a_later_thread_on_the_leader_s_table_does_not_show_the_table() {
    let taken = vec![
        Change::Leave(102),
        Change::Install(100),
        Change::Give(102),
        Change::Enter(Task::thread(100, 102, BEGUN + 1, None)),
    ];
    let walked = History {
        tasks: vec![
            Task::leader(100, 800, true),
            Task::thread(100, 101, 900, Some(false)),
            Task::thread(100, 102, 900, None),
        ],
        last: 150,
        script: vec![
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (Read::Compared(102), 2, taken),
        ],
        fault: None,
    }
    .walk();
    let swapped = [
        "list [100]",
        "threads 100 [101, 102]",
        "leave 102",
        "install 100",
        "enter 102",
    ];
    let pass = walked.first_pass();
    assert!(
        !walked.round_read("table 100/102") && pass.starts_with(&swapped),
        "premise: a round and the pass each compared the second thread from before the walk, \
         and the other thread took its ID behind the pass's comparisons: {:?}",
        walked.trace
    );
    assert_eq!(
        walked.answer,
        Some(vec![DEVICE, FILE]),
        "{:?}",
        walked.trace
    );
    assert_eq!(
        pass[swapped.len()..],
        [
            "table 100/101",
            "table 100",
            "threads 100 [101, 102]",
            "threads 100 [101, 102]"
        ]
    );
}

/// The history of [`unshared`] with the thread from before the walk under
/// the ID 105, above the last ID the host gave before the walk, 102: the
/// host's ID sequence has cycled since that thread started. Behind the
/// rounds' last listing the leader installs the copy and starts a thread
/// on it, under the ID `tid` and in the tick `tick`. The thread from
/// before the walk keeps the table the leader left.
fn started_on_the_copy(tid: u32, tick: u64) -> Walked {
    let started = vec![
        Change::Install(100),
        Change::Give(tid),
        Change::Enter(Task::thread(100, tid, tick, None)),
    ];
    let walked = History {
        tasks: vec![
            Task::leader(100, 800, true),
            Task::thread(100, 105, 900, None),
        ],
        last: 102,
        script: vec![
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (Read::Listed, 2, started),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.rounds(),
        [
            "list [100]".to_owned(),
            "threads 100 [105]".to_owned(),
            "threads 100 [105]".to_owned(),
            "list [100]".to_owned(),
            "install 100".to_owned(),
            format!("enter {tid}")
        ],
        "premise: the leader installed the copy and started the thread behind the rounds' last \
         listing"
    );
    walked
}

/// The thread the leader starts on the copy is listed behind the thread
/// from before the walk. A closing pass's comparisons place the earlier
/// thread on another table than the leader's and the later one on the
/// leader's, so the pass skips the later thread's table. That thread
/// started in the walk and shows nothing of the table the walk read under
/// the process's ID before it: the pass reads that table again, and no
/// other read of the walk reaches the copy.
#[test]
fn a_copy_the_leader_installs_is_read_though_a_thread_it_starts_on_it_is_listed_later() {
    let walked = started_on_the_copy(107, BEGUN + 1);
    assert_eq!(
        walked.answer,
        Some(vec![DEVICE, FILE]),
        "{:?}",
        walked.trace
    );
    assert_eq!(
        walked.first_pass(),
        [
            "list [100]",
            "threads 100 [105, 107]",
            "table 100/105",
            "table 100",
            "threads 100 [105, 107]"
        ]
    );
}

/// That thread starts in the clock tick the walk began in. A tick spans
/// the walk's start, so a thread that started in it may have started in
/// the walk: only an earlier tick shows a thread from before the walk. The
/// pass reads the table under the process's ID again, as for a thread
/// from a later tick.
#[test]
fn a_thread_on_the_leader_s_table_that_started_in_the_tick_the_walk_began_in_does_not_show_the_table()
 {
    let walked = started_on_the_copy(107, BEGUN);
    assert_eq!(
        walked.answer,
        Some(vec![DEVICE, FILE]),
        "{:?}",
        walked.trace
    );
    assert_eq!(
        walked.first_pass(),
        [
            "list [100]",
            "threads 100 [105, 107]",
            "table 100/105",
            "table 100",
            "threads 100 [105, 107]"
        ]
    );
}

/// The thread the leader starts on the copy is listed ahead of the thread
/// from before the walk. A closing pass's comparisons place it on the
/// leader's table, as the first listed thread there. It started in the
/// walk, so the recheck has no witness and asks no thread which table the
/// process's ID names: the pass reads the table of each thread, and the
/// table under the process's ID again.
#[test]
fn a_copy_the_leader_installs_is_read_though_a_thread_it_starts_on_it_is_listed_first() {
    let walked = started_on_the_copy(103, BEGUN + 1);
    assert_eq!(
        walked.answer,
        Some(vec![DEVICE, FILE]),
        "{:?}",
        walked.trace
    );
    assert_eq!(
        walked.first_pass(),
        [
            "list [100]",
            "threads 100 [103, 105]",
            "table 100/105",
            "table 100/103",
            "threads 100 [103, 105]",
            "table 100",
            "threads 100 [103, 105]"
        ]
    );
}

/// The host enters a new process behind each of [`ROUNDS`] listings, so
/// every round lists a process no earlier round listed and the rounds do
/// not end. A closing pass would list the last of them, read it and find
/// the count standing. The walk makes none and has no answer.
#[test]
fn a_walk_whose_rounds_do_not_end_has_no_answer_where_a_closing_pass_would_end_it() {
    let rounds = u32::try_from(ROUNDS).unwrap();
    let entered = |round: u32| {
        let process = Task::leader(100 + round, BEGUN + u64::from(round), false);
        (Read::Listed, round as usize, vec![Change::Enter(process)])
    };
    let walked = History {
        tasks: vec![Task::leader(100, 800, false)],
        last: 100,
        script: (1..=rounds).map(entered).collect(),
        fault: None,
    }
    .walk();
    let listings = walked
        .rounds()
        .into_iter()
        .filter(|entry| entry.starts_with("list"));
    assert_eq!(listings.count(), ROUNDS, "premise: {:?}", walked.trace);
    assert_eq!(walked.answer, None);
    assert_eq!(walked.unanswered, Some(Unanswered::Listing));
    assert_eq!(walked.closing(), [""; 0], "the walk made a closing pass");
}

/// The first closing pass's listing of the process table fails.
#[test]
fn a_closing_pass_whose_listing_fails_fails_the_walk() {
    let walked = History {
        tasks: vec![Task::leader(100, 800, false)],
        last: 100,
        script: Vec::new(),
        fault: Some(Fault::Listing(3)),
    }
    .walk();
    assert_eq!(walked.rounds(), ["list [100]", "list [100]"], "premise");
    assert_eq!(walked.answer, None);
    assert_eq!(walked.unanswered, Some(Unanswered::Unread));
    assert_eq!(walked.closing(), ["count"]);
}

/// The rounds of [`History::walk`] list the process table through a
/// directory the walk never opened, so the first open of the process table
/// is the first closing pass's.
#[test]
fn a_closing_pass_that_cannot_open_the_process_table_fails_the_walk() {
    let walked = History {
        tasks: vec![Task::leader(100, 800, false)],
        last: 100,
        script: Vec::new(),
        fault: Some(Fault::Open(1)),
    }
    .walk();
    assert_eq!(walked.rounds(), ["list [100]", "list [100]"], "premise");
    assert_eq!(walked.answer, None);
    assert_eq!(walked.unanswered, Some(Unanswered::Unread));
    assert_eq!(walked.closing(), ["count"]);
}

/// The host enters process 200, whose start tick no listing can read,
/// behind the rounds' last listing, and process 300 behind the first
/// closing pass's. That pass lists 200 as a process the walk has yet to
/// take up and walks it. The count has moved, and the second pass lists
/// 200 without a start tick under an ID the walk holds without one: it
/// cannot tell the process from one the host gave the ID since, so the
/// walk fails.
#[test]
fn a_closing_pass_that_lists_a_process_without_a_start_tick_again_fails_the_walk() {
    let unidentified = Task {
        pid: 200,
        tid: 200,
        started: None,
        table: Some(vec![(0, FILE)]),
    };
    let walked = History {
        tasks: vec![Task::leader(100, 800, false)],
        last: 100,
        script: vec![
            (Read::Listed, 2, vec![Change::Enter(unidentified)]),
            (
                Read::Listed,
                3,
                vec![Change::Enter(Task::leader(300, BEGUN + 1, false))],
            ),
        ],
        fault: None,
    }
    .walk();
    let listed_again = [
        "count",
        "list [100, 200]",
        "enter 300",
        "wait",
        "count",
        "list [100, 200, 300]",
    ];
    assert!(
        walked.closing().starts_with(&listed_again),
        "premise: the second pass listed the process without a start tick again: {:?}",
        walked.trace
    );
    assert_eq!(walked.answer, None);
    assert_eq!(
        walked.unanswered,
        Some(Unanswered::Unread),
        "a process no listing can identify is a cause the list does not name"
    );
    assert_eq!(walked.closing(), listed_again, "the walk went on");
}

/// Runs [`closed`] over closures that record their calls. Each pass
/// returns `pass`, and each count reads the next of `counts`, or nothing
/// once they are used up. Returns what `closed` returned and the calls.
fn closed_over(
    counts: &[Option<u64>],
    pass: Result<(), Unanswered>,
) -> (Result<(), Unanswered>, Vec<&'static str>) {
    closed_behind(counts, pass, || Ok(()))
}

/// [`closed_over`] with each wait returning what `waited` returns.
fn closed_behind(
    counts: &[Option<u64>],
    pass: Result<(), Unanswered>,
    waited: impl Fn() -> io::Result<()>,
) -> (Result<(), Unanswered>, Vec<&'static str>) {
    let calls = RefCell::new(Vec::new());
    let count = || {
        let mut calls = calls.borrow_mut();
        let read = calls.iter().filter(|call| **call == "count").count();
        calls.push("count");
        counts.get(read).copied().flatten()
    };
    let ended = closed(
        || {
            calls.borrow_mut().push("pass");
            pass
        },
        count,
        || {
            calls.borrow_mut().push("wait");
            waited()
        },
    );
    (ended, calls.into_inner())
}

/// [`closed_over`] with passes that succeed when `pass` is set and fail as
/// an unread table otherwise, and whether the walk ended in place of what
/// `closed` returned.
fn close(counts: &[Option<u64>], pass: bool) -> (bool, Vec<&'static str>) {
    let pass = pass.then_some(()).ok_or(Unanswered::Unread);
    let (ended, calls) = closed_over(counts, pass);
    (ended.is_ok(), calls)
}

#[test]
fn a_pass_ends_the_walk_when_the_count_behind_its_wait_equals_the_count_before_it() {
    assert_eq!(
        close(&[Some(7), Some(7)], true),
        (true, vec!["count", "pass", "wait", "count"])
    );
}

/// The count moves across the first pass and stands across the second: the
/// second pass is judged by the count read behind the first.
#[test]
fn a_pass_that_follows_a_moved_count_is_judged_by_that_count() {
    let calls = vec!["count", "pass", "wait", "count", "pass", "wait", "count"];
    assert_eq!(close(&[Some(1), Some(2), Some(2)], true), (true, calls));
}

/// A count below the count before it has moved as one above it has: the
/// window it closes is not quiet, and the pass behind it is judged by the
/// lower count.
#[test]
fn a_count_that_fell_across_a_window_has_moved_and_does_not_end_the_walk() {
    let calls = vec!["count", "pass", "wait", "count", "pass", "wait", "count"];
    assert_eq!(close(&[Some(2), Some(1), Some(1)], true), (true, calls));
}

#[test]
fn a_walk_that_cannot_count_the_entered_tasks_makes_no_closing_pass_and_fails() {
    assert_eq!(close(&[None], true), (false, vec!["count"]));
}

#[test]
fn a_count_that_cannot_be_read_behind_a_closing_pass_fails_the_walk() {
    assert_eq!(
        close(&[Some(1), None], true),
        (false, vec!["count", "pass", "wait", "count"])
    );
}

/// The counts stand, so the pass alone fails the walk.
#[test]
fn a_failed_closing_pass_fails_the_walk_before_its_wait() {
    assert_eq!(
        close(&[Some(1), Some(1)], false),
        (false, vec!["count", "pass"])
    );
}

/// Each count is one above the count before it, so no pass ends the walk:
/// it fails once 300 windows have each shown a moved count, and the check
/// prints that cause under the moving label of the reading that met it.
#[test]
fn a_count_that_moves_across_every_closing_pass_fails_the_walk_at_the_bound() {
    let counts: Vec<Option<u64>> = (0..).map(Some).take(308).collect();
    let (ended, calls) = closed_over(&counts, Ok(()));
    let made = |call: &str| calls.iter().filter(|made| **made == call).count();
    assert_eq!(
        (ended, made("pass"), made("wait"), made("count")),
        (Err(Unanswered::Moving), 300, 300, 301)
    );
    let moving = ended.unwrap_err();
    assert_eq!(
        printed(walk_label(moving)),
        "kestrike-bind: identity: unverifiable what=processes-moving"
    );
    assert_eq!(
        printed(ring_label(moving)),
        "kestrike-bind: identity: unverifiable what=rings-moving"
    );
}

/// The count moves across each of the first sixteen passes and stands
/// across the seventeenth, as on a host where unrelated tasks start during
/// sixteen windows in a row: the one quiet window ends the walk.
#[test]
fn a_count_that_moves_across_sixteen_passes_and_then_stands_ends_the_walk() {
    let counts: Vec<Option<u64>> = (0..=16).chain([16]).map(Some).collect();
    let (ended, calls) = close(&counts, true);
    let made = |call: &str| calls.iter().filter(|made| **made == call).count();
    assert_eq!(
        (ended, made("pass"), made("wait"), made("count")),
        (true, 17, 17, 18)
    );
}

/// The last window of the budget still ends the walk: the count moves
/// across 299 windows and stands across the 300th.
#[test]
fn a_count_that_stands_across_the_last_window_of_the_budget_ends_the_walk() {
    let counts: Vec<Option<u64>> = (0..=299).chain([299]).map(Some).collect();
    let (ended, calls) = closed_over(&counts, Ok(()));
    let made = |call: &str| calls.iter().filter(|made| **made == call).count();
    assert_eq!(
        (ended, made("pass"), made("wait"), made("count")),
        (Ok(()), 300, 300, 301)
    );
}

/// Two hosts start the same 300 tasks across the 300 windows of one
/// budget, ten a second where a window is its wait alone. The first starts
/// one task in every window and the reading has no answer behind 300
/// waits. The second starts all 300 inside the first window and the
/// reading ends at its second window. Two readings of the count taken the
/// budget apart are the same pair on both hosts, 0 and 300, so a mean rate
/// of starts does not tell which of the two a host is.
#[test]
fn the_same_starts_in_one_window_end_a_reading_that_one_start_a_window_refuses() {
    let waits = |calls: &[&'static str]| calls.iter().filter(|made| **made == "wait").count();
    let spread: Vec<Option<u64>> = (0..=300).map(Some).collect();
    let (ended, calls) = closed_over(&spread, Ok(()));
    assert_eq!((ended, waits(&calls)), (Err(Unanswered::Moving), 300));
    let burst: [Option<u64>; 3] = [Some(0), Some(300), Some(300)];
    let (ended, calls) = closed_over(&burst, Ok(()));
    assert_eq!((ended, waits(&calls)), (Ok(()), 2));
    assert_eq!(
        (spread[0], spread[300]),
        (burst[0], burst[2]),
        "premise: both hosts show the same two counts a budget apart"
    );
}

/// A count that cannot be read fails the reading as a failed read, ahead
/// of the first pass and behind a pass alike, and a pass that fails gives
/// the reading its own cause ahead of its wait. Neither goes on to a
/// further pass or wait, and the check prints the unread count under the
/// label of the reading that met it.
#[test]
fn an_unread_count_and_a_failed_pass_fail_the_reading_at_once_with_their_cause() {
    let (uncounted, calls) = closed_over(&[None], Ok(()));
    assert_eq!((uncounted, calls), (Err(Unanswered::Unread), vec!["count"]));
    assert_eq!(
        closed_over(&[Some(1), None], Ok(())),
        (
            Err(Unanswered::Unread),
            vec!["count", "pass", "wait", "count"]
        )
    );
    let failed = [
        Unanswered::Threads,
        Unanswered::Descriptors,
        Unanswered::Reads,
        Unanswered::Passes,
        Unanswered::Walker,
        Unanswered::Unread,
    ];
    for cause in failed {
        assert_eq!(
            closed_over(&[Some(1), Some(2)], Err(cause)),
            (Err(cause), vec!["count", "pass"]),
            "{cause:?}"
        );
    }
    let unread = uncounted.unwrap_err();
    assert_eq!(
        printed(walk_label(unread)),
        "kestrike-bind: identity: unverifiable what=processes-unread"
    );
    assert_eq!(
        printed(ring_label(unread)),
        "kestrike-bind: identity: unverifiable what=rings-unread"
    );
}

/// A wait that failed was no window. The counts here stand, so a wait
/// that returned would end the reading: the reading fails at once as a
/// failed read, takes no count behind the failed wait and makes no
/// further pass, and the check prints the cause under the unread label of
/// the reading that met it.
#[test]
fn a_wait_that_fails_fails_the_reading_at_once_with_no_count_behind_it() {
    let refused = || Err(io::Error::from_raw_os_error(libc::EPERM));
    let (ended, calls) = closed_behind(&[Some(1), Some(1)], Ok(()), refused);
    assert_eq!(
        (ended, calls),
        (Err(Unanswered::Unread), vec!["count", "pass", "wait"])
    );
    let unread = ended.unwrap_err();
    assert_eq!(
        printed(walk_label(unread)),
        "kestrike-bind: identity: unverifiable what=processes-unread"
    );
    assert_eq!(
        printed(ring_label(unread)),
        "kestrike-bind: identity: unverifiable what=rings-unread"
    );
}

/// The wait behind a closing pass takes no path through the standard
/// library's sleep, which panics on an error answer of its system call. A
/// filter answers the two sleep calls of this thread with `EPERM`, as a
/// host's system call policy can. The reading's own wait, over counts
/// that stand, then fails the reading as a failed read behind its first
/// pass, with no count behind the refused wait: the caller gets a refusal
/// with its cause, where a panic would pass by the caller's handling of a
/// refusal.
#[test]
fn a_sleep_the_host_refuses_fails_the_reading_as_unread_and_raises_no_panic() {
    exact_child::run(
        "bind::walk::closing_tests::a_sleep_the_host_refuses_fails_the_reading_as_unread_and_raises_no_panic",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_clock_nanosleep, libc::EPERM);
            refuse(libc::SYS_nanosleep, libc::EPERM);
            let (_count, wait) = entry_guard(Path::new("/proc"));
            let calls = RefCell::new(Vec::new());
            let ended = closed(
                || {
                    calls.borrow_mut().push("pass");
                    Ok(())
                },
                || {
                    calls.borrow_mut().push("count");
                    Some(1)
                },
                wait,
            );
            assert_eq!(
                (ended, calls.into_inner()),
                (Err(Unanswered::Unread), vec!["count", "pass"])
            );
        },
    );
}

/// A sleep the kernel ran and a signal interrupted reports the span it
/// left, which is above zero. A filter answers the two sleep calls of this
/// thread with `EINTR` and runs no sleep, so no call reports a span left.
/// The wait fails on its first call, where a wait that slept on through
/// that answer would return with no span waited or turn without end, and
/// the reading's own wait, over counts that stand, fails the reading as a
/// failed read behind its first pass, with no count behind the wait.
#[test]
fn an_interrupt_that_reports_nothing_left_fails_the_wait_and_the_reading_as_unread() {
    exact_child::run(
        "bind::walk::closing_tests::an_interrupt_that_reports_nothing_left_fails_the_wait_and_the_reading_as_unread",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_clock_nanosleep, libc::EINTR);
            refuse(libc::SYS_nanosleep, libc::EINTR);
            let waited = slept(ENTRY);
            assert_eq!(
                waited.as_ref().map_err(io::Error::kind),
                Err(io::ErrorKind::Interrupted),
                "the wait: {waited:?}"
            );
            let (_count, wait) = entry_guard(Path::new("/proc"));
            let calls = RefCell::new(Vec::new());
            let ended = closed(
                || {
                    calls.borrow_mut().push("pass");
                    Ok(())
                },
                || {
                    calls.borrow_mut().push("count");
                    Some(1)
                },
                wait,
            );
            assert_eq!(
                (ended, calls.into_inner()),
                (Err(Unanswered::Unread), vec!["count", "pass"])
            );
        },
    );
}

/// The sleep calls a case lets a wait make before the listener completes
/// one. A wait that sleeps on through a span that stands reaches that
/// call and returns, so the case judges what the wait returned and waits
/// for no deadline.
const TURNS: usize = 64;

/// Runs `body` on a thread of its own whose two sleep calls a listener
/// answers in the kernel's place, as a host's system call policy can, and
/// returns `body`'s value with the span each call asked for, in order.
/// `left` gets that span. Where it returns a span, the call fails with
/// `EINTR` and reports that span as what the sleep left; where it returns
/// `None`, the call returns 0. No call runs a sleep.
fn answered_sleeps<T: Send>(
    body: impl FnOnce() -> T + Send,
    mut left: impl FnMut(Duration) -> Option<Duration>,
) -> (T, Vec<Duration>) {
    use std::os::unix::fs::FileExt;
    // A `timespec` is two words of 64 bits on the hosts these cases run
    // on: its seconds, then its nanoseconds.
    const WORD: usize = size_of::<u64>();
    const _: () = assert!(size_of::<libc::timespec>() == 2 * WORD);
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt: 0,
        jf: 0,
        k,
    };
    let reported = |call: libc::c_long, jt: u8| libc::sock_filter {
        jt,
        ..statement(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            u32::try_from(call).expect("a system call number"),
        )
    };
    // The system call's number is the first word of `seccomp_data`.
    let filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        reported(libc::SYS_nanosleep, 2),
        reported(libc::SYS_clock_nanosleep, 1),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, libc::SECCOMP_RET_USER_NOTIF),
    ];
    let memory = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/proc/self/mem")
        .expect("premise: this process's memory opens for the listener");
    let mut asked = Vec::new();
    let value = listened(&filter, body, |call| {
        // `nanosleep` takes the span and the remainder as its first two
        // arguments, `clock_nanosleep` behind a clock and its flags.
        let first = if libc::c_long::from(call.nr) == libc::SYS_nanosleep {
            0
        } else {
            2
        };
        let (span, remainder) = (call.args[first], call.args[first + 1]);
        let mut words = [0u8; 2 * WORD];
        (memory.read_exact_at(&mut words, span)).expect("premise: the call's span is readable");
        let word = |at: usize| {
            let word = words[at * WORD..][..WORD].try_into().expect("one word");
            u64::from_ne_bytes(word)
        };
        let nanos = u32::try_from(word(1)).expect("premise: the wait asks for a valid span");
        let span = Duration::new(word(0), nanos);
        asked.push(span);
        Some(match left(span) {
            Some(left) => {
                let nanos = u64::from(left.subsec_nanos());
                let words = [left.as_secs().to_ne_bytes(), nanos.to_ne_bytes()].concat();
                (memory.write_all_at(&words, remainder))
                    .expect("premise: the call's remainder is writable");
                libc::EINTR
            }
            None => 0,
        })
    });
    (value, asked)
}

/// A sleep that ran leaves less than it was asked for, so an interrupt
/// that reports the span asked for, or more, shows no time slept. A
/// listener answers the sleep calls of the waiting thread in the kernel's
/// place, as a host's system call policy can. Where every interrupt
/// reports the span asked for, the wait asks for the same span at each
/// call and fails with the interrupt at its bound of eight such interrupts
/// in a row, where a wait that slept on through that answer would last as
/// long as the answer repeats. Where every interrupt reports twice the
/// span asked for, the wait asks for no more than its span and fails at
/// the same bound. The reading's own wait, over counts that stand, then
/// fails the reading as a failed read behind its first pass, with no
/// count behind the wait. Controls: an interrupt that leaves the span
/// asked for and then interrupts that each leave half end in a completed
/// wait; so do seven interrupts that leave the span, one that leaves half
/// and seven more that leave that half, since a span that fell sets the
/// count back; and an interrupt that reports nothing left fails the wait
/// at its first call.
#[test]
fn a_wait_whose_interrupts_leave_its_span_standing_fails_at_its_bound_of_them() {
    exact_child::run(
        "bind::walk::closing_tests::a_wait_whose_interrupts_leave_its_span_standing_fails_at_its_bound_of_them",
        CHILD_DEADLINE,
        || {
            // Interrupts each call with what `left` makes of the span asked
            // for, and completes the call that is one of `TURNS`.
            let every = |left: fn(Duration) -> Duration| {
                let mut calls = 0;
                move |asked: Duration| {
                    calls += 1;
                    (calls < TURNS).then(|| left(asked))
                }
            };
            let interrupt = Err(io::ErrorKind::Interrupted);
            let stood: fn(Duration) -> Duration = |asked| asked;
            let rose: fn(Duration) -> Duration = |asked| 2 * asked;
            for (left, stated) in [
                (stood, "the span asked for"),
                (rose, "twice the span asked for"),
            ] {
                let (waited, asked) = answered_sleeps(|| slept(ENTRY), every(left));
                assert_eq!(
                    waited.as_ref().map_err(io::Error::kind),
                    interrupt,
                    "a wait whose every interrupt left {stated}, behind {} calls",
                    asked.len()
                );
                assert_eq!(asked, [ENTRY; STALLS], "interrupts that left {stated}");
            }
            let reading = || {
                let (_count, wait) = entry_guard(Path::new("/proc"));
                let calls = RefCell::new(Vec::new());
                let ended = closed(
                    || {
                        calls.borrow_mut().push("pass");
                        Ok(())
                    },
                    || {
                        calls.borrow_mut().push("count");
                        Some(1)
                    },
                    wait,
                );
                (ended, calls.into_inner())
            };
            let (ended, asked) = answered_sleeps(reading, every(stood));
            assert_eq!(ended, (Err(Unanswered::Unread), vec!["count", "pass"]));
            assert_eq!(asked, [ENTRY; STALLS], "the reading's wait");
            assert_eq!(
                printed(ring_label(Unanswered::Unread)),
                "kestrike-bind: identity: unverifiable what=rings-unread"
            );
            assert_eq!(
                printed(walk_label(Unanswered::Unread)),
                "kestrike-bind: identity: unverifiable what=processes-unread"
            );

            let mut calls = 0;
            let (waited, asked) = answered_sleeps(
                || slept(ENTRY),
                |asked| {
                    calls += 1;
                    match calls {
                        1 => Some(asked),
                        2 | 3 => Some(asked / 2),
                        _ => None,
                    }
                },
            );
            assert!(
                waited.is_ok(),
                "control: a span that falls behind one that stood: {waited:?}"
            );
            assert_eq!(asked, [ENTRY, ENTRY, ENTRY / 2, ENTRY / 4]);

            let mut calls = 0;
            let (waited, asked) = answered_sleeps(
                || slept(ENTRY),
                |asked| {
                    calls += 1;
                    match calls {
                        fell if fell == STALLS => Some(asked / 2),
                        stood if stood < 2 * STALLS => Some(asked),
                        _ => None,
                    }
                },
            );
            assert!(
                waited.is_ok(),
                "control: a fall between two runs one short of the bound: {waited:?}"
            );
            let halved = [ENTRY / 2; STALLS];
            assert_eq!(asked, [[ENTRY; STALLS], halved].concat());

            let (waited, asked) = answered_sleeps(|| slept(ENTRY), |_| Some(Duration::ZERO));
            assert_eq!(
                waited.as_ref().map_err(io::Error::kind),
                interrupt,
                "control: an interrupt that reports nothing left: {waited:?}"
            );
            assert_eq!(asked, [ENTRY]);
        },
    );
}

/// Signals this case's handler has taken.
static TAKEN: AtomicUsize = AtomicUsize::new(0);

/// Counts a signal in [`TAKEN`].
extern "C" fn taken(_signal: libc::c_int) {
    TAKEN.fetch_add(1, Ordering::Relaxed);
}

/// A signal ends the kernel's sleep early, and the wait sleeps on through
/// what the signal left: a wait that returned lasted its whole span, so a
/// window is never shorter than the quiet-window rule takes it to be. A
/// second thread signals the waiting thread every few milliseconds, with
/// a handler installed, through a wait of three times the entry wait.
#[test]
fn a_wait_that_signals_interrupt_lasts_its_whole_span() {
    exact_child::run(
        "bind::walk::closing_tests::a_wait_that_signals_interrupt_lasts_its_whole_span",
        CHILD_DEADLINE,
        || {
            // SAFETY: a zeroed `sigaction` is a valid value of the type.
            let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
            action.sa_sigaction = taken as extern "C" fn(libc::c_int) as libc::sighandler_t;
            // SAFETY: `action` is a valid `sigaction` whose handler only
            // adds to an atomic, and a null third argument is allowed.
            let installed =
                unsafe { libc::sigaction(libc::SIGWINCH, &raw const action, std::ptr::null_mut()) };
            assert_eq!(installed, 0, "premise: the handler is installed");
            // SAFETY: `pthread_self` takes no argument and cannot fail.
            let waiter = unsafe { libc::pthread_self() };
            let done = AtomicBool::new(false);
            let span = 3 * ENTRY;
            let (waited, took) = thread::scope(|scope| {
                scope.spawn(|| {
                    while !done.load(Ordering::Acquire) {
                        // SAFETY: `waiter` names the thread that holds this
                        // scope open, so it is alive.
                        unsafe { libc::pthread_kill(waiter, libc::SIGWINCH) };
                        thread::sleep(Duration::from_millis(5));
                    }
                });
                let began = Instant::now();
                let waited = slept(span);
                let took = began.elapsed();
                done.store(true, Ordering::Release);
                (waited, took)
            });
            assert!(
                TAKEN.load(Ordering::Relaxed) > 0,
                "premise: a signal reached the waiting thread"
            );
            assert!(waited.is_ok(), "the wait failed: {waited:?}");
            assert!(took >= span, "the wait returned after {took:?}");
        },
    );
}

/// Rounds that each list a process no earlier round listed, and rounds
/// that each follow a fall of the last task ID, do not settle: the reading
/// fails once it has made its sixteen listings, and the check prints that
/// cause under the listing label of the reading that met it. A round that
/// fails gives the reading its own cause at once.
#[test]
fn rounds_that_do_not_settle_fail_the_reading_under_the_listing_label() {
    let mut listings = 0u32;
    let new_each = |seen: &mut BTreeSet<u32>| {
        listings += 1;
        seen.insert(listings);
        Ok(())
    };
    let unsettled = settled(new_each, || None);
    assert_eq!((unsettled, listings), (Err(Unanswered::Listing), 16));

    let (mut listings, last) = (0u32, Cell::new(1_000u32));
    let falling = || {
        last.set(last.get() - 1);
        Some(last.get())
    };
    let none_new = |_: &mut BTreeSet<u32>| {
        listings += 1;
        Ok(())
    };
    assert_eq!(settled(none_new, falling), Err(Unanswered::Listing));
    assert_eq!(listings, 16);

    let mut listings = 0u32;
    let failing = |_: &mut BTreeSet<u32>| {
        listings += 1;
        Err(Unanswered::Threads)
    };
    assert_eq!(settled(failing, || None), Err(Unanswered::Threads));
    assert_eq!(listings, 1);

    let listing = unsettled.unwrap_err();
    assert_eq!(
        printed(walk_label(listing)),
        "kestrike-bind: identity: unverifiable what=processes-listing"
    );
    assert_eq!(
        printed(ring_label(listing)),
        "kestrike-bind: identity: unverifiable what=rings-listing"
    );
}

/// The changes of a host that enters a process behind the wait of every
/// window, where the process it entered behind the window before leaves:
/// the count of entered tasks moves across each of 300 windows while the
/// table stays two processes long.
fn a_task_entered_in_every_window() -> Vec<(Read, usize, Vec<Change>)> {
    (1..=300u32)
        .map(|window| {
            let enters = Change::Enter(Task::leader(1_000 + window, BEGUN + 1, false));
            let leaves = (window > 1).then(|| Change::Leave(1_000 + window - 1));
            let changes = [enters].into_iter().chain(leaves).collect();
            (Read::Waited, window as usize, changes)
        })
        .collect()
}

/// The host enters a process behind every closing pass, and the process it
/// entered behind the pass before leaves, so the count of entered tasks
/// moves across every window while the table stays two processes long.
/// Each pass reads the process entered behind the pass before it, and the
/// walk fails as moving once it has waited its 300 windows, through its
/// own rounds and closing passes.
#[test]
fn a_host_that_enters_a_task_in_every_window_fails_the_walk_as_moving() {
    let walked = History {
        tasks: vec![Task::leader(100, 800, false)],
        last: 100,
        script: a_task_entered_in_every_window(),
        fault: None,
    }
    .walk();
    let made = |entry: &str| {
        walked
            .closing()
            .iter()
            .filter(|made| **made == entry)
            .count()
    };
    assert_eq!(
        (walked.unanswered, made("wait"), made("count")),
        (Some(Unanswered::Moving), 300, 301),
        "{:?}",
        &walked.trace[walked.trace.len().saturating_sub(12)..]
    );
    assert!(
        walked.closing_read("table 1299"),
        "premise: the last pass read the process entered behind the pass before it"
    );
}

/// The closing listings of the process table, the waits and the counts a
/// walk made, with the cause it has no answer for.
fn windows(walked: &Walked) -> (Option<Unanswered>, usize, usize, usize) {
    let closing = walked.closing();
    let made = |entry: &str| {
        closing
            .iter()
            .filter(|made| made.starts_with(entry))
            .count()
    };
    (walked.unanswered, made("list"), made("wait"), made("count"))
}

/// A walker that fails ends the walk at once with its cause. The host
/// enters a task behind every window, so a walk that went on would wait
/// through its 300 windows. The round reads the one process's table twice,
/// at its listing and at its recheck. The first closing pass reads that
/// table under the process's ID again, and the host refuses that open: the
/// pass's walker fails, and the walk returns its cause behind that one
/// pass, ahead of the pass's wait.
#[test]
fn a_walker_that_fails_in_a_closing_pass_ends_the_walk_behind_that_pass_with_its_cause() {
    let walked = History {
        tasks: vec![Task::leader(100, 800, false)],
        last: 100,
        script: a_task_entered_in_every_window(),
        fault: Some(Fault::Table(3)),
    }
    .walk();
    assert!(
        (walked.behind_the_rounds()).starts_with(&["count", "list [100]", "table 100 unread"]),
        "premise: the first closing pass's own read failed: {:?}",
        &walked.trace[..walked.trace.len().min(12)]
    );
    assert_eq!(windows(&walked), (Some(Unanswered::Unread), 1, 0, 1));
}

/// A walker that failed in a round ends the walk behind that round: the
/// host refuses the round's first open of the one process's table, the
/// round joins its walkers, and the walk returns the walker's cause with
/// no further round, no count and no closing pass. The host enters a task
/// behind every window, so a walk that went on to its closing passes
/// would wait through its 300 windows.
#[test]
fn a_walker_that_failed_in_a_round_ends_the_walk_behind_that_round_with_its_cause() {
    let walked = History {
        tasks: vec![Task::leader(100, 800, false)],
        last: 100,
        script: a_task_entered_in_every_window(),
        fault: Some(Fault::Table(1)),
    }
    .walk();
    assert_eq!(
        walked.trace,
        ["list [100]", "table 100 unread", "table 100"],
        "the walk made its first round, whose first read of the table failed, and nothing more"
    );
    assert_eq!(windows(&walked), (Some(Unanswered::Unread), 0, 0, 0));
}

#[test]
fn the_count_of_entered_tasks_is_the_number_on_the_processes_line_of_stat() {
    let stat = "cpu  10 0 20 300 0 0 0 0 0 0\nintr 5 1 2\nctxt 99\nbtime 1700000000\n\
                processes 4242\nprocs_running 2\nprocs_blocked 0\nsoftirq 7 1 2";
    assert_eq!(entered(stat), Some(4242));
    assert_eq!(
        entered("ctxt 99\nprocs_running 2\nprocs_blocked 0"),
        None,
        "no processes line"
    );
    assert_eq!(entered("processes many"), None, "no number");
    assert_eq!(
        entered("processes 18446744073709551616"),
        None,
        "a number past the count's range"
    );
}

/// `Host::opened` waits [`ENTRY`] by the clock behind each closing pass.
/// The premise every walk relies on gives the host that span to enter and
/// count a task once it has copied a table for it, so a walk that answered
/// sooner could read its later count before the host had counted a task
/// copied during the pass. The fixture's process table lists no process
/// and its count stands, so the walk makes one closing pass and one wait.
#[test]
fn a_walk_over_a_quiet_host_answers_no_sooner_than_the_entry_wait() {
    let fixture = Fixture::new(4096);
    fixture.file(&format!("proc/{PLANTED_ENTRY}"), "");
    let began = Instant::now();
    let answer = fixture.host.opened(|_| true);
    let took = began.elapsed();
    assert_eq!(answer, Some(Vec::new()), "premise: the walk answers");
    assert!(took >= ENTRY, "the walk answered after {took:?}");
}

#[test]
fn a_walk_over_a_fixture_sleeps_behind_its_closing_pass_only_where_the_entry_is_planted() {
    exact_child::run(
        "bind::walk::closing_tests::a_walk_over_a_fixture_sleeps_behind_its_closing_pass_only_where_the_entry_is_planted",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            refuse(libc::SYS_clock_nanosleep, libc::EPERM);
            refuse(libc::SYS_nanosleep, libc::EPERM);
            let planted = fixture.host.proc.join(PLANTED_ENTRY);
            assert_eq!(
                fixture.host.opened_through(|_| true, true),
                Ok(Vec::new()),
                "the walk over a fixture whose sleep calls fail; an entry at {} reads {}",
                planted.display(),
                planted.exists()
            );
            fixture.file(&format!("proc/{PLANTED_ENTRY}"), "");
            assert_eq!(
                fixture.host.opened_through(|_| true, true),
                Err(Unanswered::Unread),
                "the same walk behind the planted entry"
            );
        },
    );
}

/// The count a walk and a ring pass read over the running host is the
/// kernel's own: the
/// host's `stat` shows it, and a thread this process starts moves it, not
/// a new process alone. A count that stood across a thread's start would
/// end a walk with that thread's table unread.
#[test]
fn the_host_s_count_of_entered_tasks_moves_when_this_process_starts_a_thread() {
    let host = Host::system();
    let (count, _wait) = entry_guard(&host.proc);
    let before = count();
    thread::spawn(|| ()).join().unwrap();
    let after = count();
    assert!(
        before.is_some(),
        "the host's `stat` shows no count of entered tasks"
    );
    assert!(
        after > before,
        "the count stood at {before:?} across a thread start, and read {after:?} behind it"
    );
}

/// A process table planted for a count of what a walk's closing pass
/// holds: `processes` processes, each with `descriptors` descriptors on
/// one file in the table under its ID and with one more thread, on a
/// table of its own that holds one descriptor, for each of `threads`
/// above one.
#[derive(Clone, Copy, Debug)]
struct Planted {
    processes: usize,
    threads: usize,
    descriptors: usize,
}

/// The bytes a closing pass may hold for one listed process: its ID twice,
/// four bytes each in lists with room for at most twice their length, its
/// start tick, sixteen bytes, and its record for the pass with the two
/// places that hold it, 104 bytes.
const LISTED: usize = 136;
/// The bytes a closing pass may hold for one thread on a table of its own:
/// its ID in its process's list of threads and its place in the queue of
/// tables to read, 40 bytes, which the pass holds for every such thread of
/// the table at once.
const THREAD: usize = 40;
/// The bytes a closing pass may hold more for one such thread while it
/// lists that thread's process: 32, for the threads of one process at a
/// time.
const LISTED_THREAD: usize = 32;
/// The bytes a closing pass may hold for one descriptor of the table it is
/// reading: the descriptor's number as a name in the table's first
/// listing and in the listing that follows it, at most 46 bytes in each,
/// and as a number in the set of those read, 12 bytes.
const DESCRIPTOR: usize = 104;
/// The bytes a closing pass may hold of paths, each relative to the
/// process table: eight of at most 64 bytes.
const PATHS: usize = 8 * 64;
/// The bytes a walk's set of listed process generations may hold for one
/// entry, and for its root. An entry is an ID and a start tick, 24 bytes,
/// in a tree whose nodes hold eleven entries and stand at least five
/// entries full: 280 bytes for each five entries in the leaves, and 376
/// for each twenty-five in the nodes above them.
const GENERATION: usize = 72;
const SET_ROOT: usize = 376;

impl Planted {
    /// A fixture whose process table holds these counts, its processes
    /// under the IDs from 3000 up, each started in tick 0.
    fn table(self) -> Fixture {
        let fixture = Fixture::new(4096);
        let file = fixture.root.join("dev/held");
        for process in 0..self.processes {
            let pid = 3000 + u32::try_from(process).unwrap();
            fixture.process(pid);
            for _ in 0..self.descriptors {
                fixture.open(pid, &file);
            }
            for thread in 1..self.threads {
                let tid = 10_000 * u32::try_from(thread).unwrap() + pid;
                fixture.open_on_thread(pid, tid, &file);
            }
        }
        fixture
    }

    /// The most bytes one closing pass may hold live at once over this
    /// table, beside the walk's set: the buffers it lists the process
    /// table and a descriptor table through, what it holds for each
    /// listed process and for each thread on a table of its own, what it
    /// holds more for the threads of the one process it is listing, the
    /// descriptors of the one table it is reading, and its paths.
    fn ceiling(self) -> usize {
        RECORDS
            + LISTING
            + LISTED * self.processes
            + THREAD * self.processes * (self.threads - 1)
            + LISTED_THREAD * (self.threads - 1)
            + DESCRIPTOR * self.descriptors
            + PATHS
    }
}

/// The process table of `fixture`, as `Host::opened` reads it, with no
/// calling process named in it.
fn planted(fixture: &Fixture) -> Procfs<'_> {
    let path = CString::new(fixture.host.proc.as_os_str().as_encoded_bytes()).unwrap();
    Procfs {
        root: Directory::open(libc::AT_FDCWD, &path).unwrap(),
        proc: &fixture.host.proc,
        own: false,
    }
}

/// What one closing pass of a walk over `os` held, with `seen` as the
/// walk's set: the most bytes live at once beside what the calling thread
/// held before the pass, the bytes it left live behind it, and the
/// descriptors it read. The pass accepts no node, so it keeps none.
fn closing_pass_held(os: &Procfs<'_>, seen: &mut BTreeSet<Listed>) -> (usize, usize, usize) {
    // The fixture's tables report no entry count and `kcmp` knows none of
    // their tasks, so the pass reads every table it lists.
    let facts = Facts {
        reports_count: false,
        kcmp: false,
        begun: Some(BEGUN),
        walkers: 1,
    };
    let found = Mutex::new(Ok(Vec::new()));
    let read = AtomicUsize::new(0);
    let counting = |_| {
        read.fetch_add(1, Ordering::SeqCst);
        false
    };
    let before = live_bytes();
    reset_peak();
    let pass = closing(os, &counting, facts, seen, &found);
    let peak = peak_bytes().wrapping_sub(before);
    let left = live_bytes().wrapping_sub(before);
    assert_eq!(pass, Ok(()), "premise: the closing pass listed the table");
    assert_eq!(
        found.into_inner().unwrap(),
        Ok(Vec::new()),
        "premise: no walker of the pass failed"
    );
    (peak, left, read.load(Ordering::SeqCst))
}

/// What a walk's closing pass holds for its listings follows the table's
/// count of processes, its count of threads on tables of their own, and
/// the descriptors of one table: the pass lists the process table with a
/// start tick for each ID, queues a record for each listed process and a
/// place for each such thread, and lists one descriptor table at a time.
/// A pass that kept every table's listing until its end, or a path for
/// each thread, would hold more than these rows allow.
///
/// Each row's first pass takes the table's processes into the walk's set
/// and walks them as a round does, and its second, which the row counts,
/// takes each up at its threads, as the closing passes of a walk do with
/// the processes its rounds read. Each row holds the bytes of both passes
/// against the ceiling of its counts, and each row but the first against
/// the first, which it differs from in one count: the bytes that count
/// added against the count's own term.
#[test]
fn a_walk_s_closing_pass_holds_its_listings_under_a_ceiling_of_the_table_s_counts() {
    let few = Planted {
        processes: 64,
        threads: 1,
        descriptors: 4,
    };
    let rows = [
        (few, 0),
        (
            Planted {
                processes: 1024,
                ..few
            },
            LISTED * (1024 - 64),
        ),
        (
            Planted { threads: 16, ..few },
            THREAD * 64 * (16 - 1) + LISTED_THREAD * (16 - 1),
        ),
        (
            Planted {
                descriptors: 1024,
                ..few
            },
            DESCRIPTOR * (1024 - 4),
        ),
    ];
    let mut first = None;
    for (row, added) in rows {
        let fixture = row.table();
        let os = planted(&fixture);
        let mut seen = BTreeSet::new();
        let (taken, set, took) = closing_pass_held(&os, &mut seen);
        let (peak, left, read) = closing_pass_held(&os, &mut seen);
        let ceiling = row.ceiling();
        println!(
            "a walk's closing pass over {row:?}: {peak} bytes live at once, and {taken} as it \
             took the processes up, under a ceiling of {ceiling}; the set holds {set} bytes"
        );
        assert_eq!(
            seen.len(),
            row.processes,
            "premise: the walk's set holds each process of {row:?} once"
        );
        // A pass reads the table under each process's ID, with its
        // descriptors, and the table of each other thread, which holds one.
        let tabled = row.processes * (row.descriptors + row.threads - 1);
        assert!(
            took >= tabled && read >= tabled,
            "premise: each pass read every table of {row:?}, {tabled} descriptors: the first \
             read {took} and the counted pass {read}"
        );
        assert!(
            peak >= RECORDS + LISTING + 4 * row.processes,
            "premise: the {peak} bytes over {row:?} hold the pass's buffers and its list of IDs"
        );
        assert!(
            peak <= ceiling && taken <= ceiling + set,
            "a closing pass over {row:?} held {peak} bytes live at once, and {taken} as it \
             took the processes up beside a set of {set}, above {ceiling}"
        );
        assert_eq!(left, 0, "a closing pass over {row:?} left bytes live");
        let base = *first.get_or_insert(peak);
        assert!(
            peak.saturating_sub(base) <= added,
            "a closing pass over {row:?} held {} bytes more than over {few:?}, above {added}",
            peak.saturating_sub(base)
        );
    }
}

/// A walk keeps one set of the process generations its listings named,
/// from its first round through its last closing pass, up to [`CLOSINGS`]
/// of them, and one check makes up to four walks, each with a set of its
/// own. The set takes one entry for each generation a listing names, an ID
/// with the tick its leader started in, and nothing else of a pass stays
/// behind it: over a table that stands, 300 closing passes leave the set
/// as the first left it, and where two processes start under listed IDs
/// ahead of each pass, the set holds two entries more for each. A walk
/// that kept each pass's listing, or an entry for each listing of a
/// process, would hold more than the case allows.
#[test]
fn a_walk_s_set_holds_one_entry_for_each_process_generation_its_closing_passes_listed() {
    let row = Planted {
        processes: 64,
        threads: 1,
        descriptors: 4,
    };
    let fixture = row.table();
    let os = planted(&fixture);
    let mut seen = BTreeSet::new();
    let before = live_bytes();
    for pass in 0..CLOSINGS {
        closing_pass_held(&os, &mut seen);
        assert_eq!(
            seen.len(),
            row.processes,
            "the set behind closing pass {pass} over a table that stands"
        );
    }
    let standing = live_bytes().wrapping_sub(before);
    for pass in 1..=CLOSINGS {
        // Two processes start under IDs the table held: each ID's leader
        // shows a start tick no listing read for it.
        for started in [2 * pass, 2 * pass + 1] {
            let pid = 3000 + u32::try_from(started % row.processes).unwrap();
            fixture.thread_started(pid, pid, u64::try_from(pass).unwrap());
        }
        closing_pass_held(&os, &mut seen);
    }
    let held = live_bytes().wrapping_sub(before);
    let entries = row.processes + 2 * CLOSINGS;
    println!(
        "a walk's set of {} entries holds {standing} bytes, and of {entries} entries {held}, \
         under a ceiling of {}",
        row.processes,
        GENERATION * entries + SET_ROOT
    );
    assert_eq!(
        seen.len(),
        entries,
        "the set's entries behind 300 closing passes that each listed two new generations"
    );
    for (entries, held) in [(row.processes, standing), (entries, held)] {
        assert!(
            (24 * entries..=GENERATION * entries + SET_ROOT).contains(&held),
            "a set of {entries} entries held {held} bytes"
        );
    }
}
