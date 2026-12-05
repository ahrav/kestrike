//! The closing pass of a walk reads a task the host entered behind the
//! rounds' listings, and a copy a task installed behind them, once the
//! walk has waited for both to surface.
//!
//! The host copies a descriptor table for a new task that will not share
//! its parent's, gives the task its ID, and only then enters it in the
//! process table and among its process's threads. Between the copy and
//! that entry no listing names the task. In each history here one table
//! holds the device when the walk begins and closes it before the walk
//! reads that table, and a task the host has yet to enter holds the device
//! in the copy of that table the host took earlier. Some table holds the
//! device at every instant, so the tests refuse an answer that lacks it,
//! but for the histories the module documentation names as uses the walk
//! does not show, whose tests state the answer without the device. A
//! history whose closing pass lists a process the rounds lacked has no
//! answer. In
//! some histories the copy is the one the host took for a task's
//! `unshare(CLONE_FILES)`, which the task installs behind the rounds or
//! during the wait: among them a leader beside a thread from before the
//! walk, a leader alone in its process on a table that a task of another
//! process uses too, and a leader that installs the copy as the closing
//! pass's listing ends, a listing that read no start tick for its process
//! and so takes it for one the rounds lacked.
//! Seven more histories of such a copy state when a thread on the leader's
//! table does not spare the closing pass its read of the table under the
//! process's ID: the pass's comparison or its listing of the threads
//! fails, the thread started in the walk, or a thread that started in the
//! walk took its ID behind the comparisons.
//! Three histories list a process under the test process's own ID: two
//! over a table that names no calling process, where the walk owes the
//! process every read, and one over a table that names it.
//!
//! [`Table`] is a scripted process table. Its rounds are those of
//! `task_change_tests::walk`: one walker over the processes
//! [`Queue::list`] queues. The tests run them through [`ended`], as
//! `Host::opened` does, with a wait
//! that only records itself and makes the host's changes scripted at it,
//! and a closing pass of one walker, so
//! they judge the answer `Host::opened` gives over such a table. The tests
//! of [`closed`] alone script its two closures, and the controls beside
//! them end the same histories with the wait or the pass left out. A
//! history numbers its tasks, and the table lists them from [`FIRST_PID`]
//! up unless the test states another ID for number zero.
//!
//! No scripted test depends on time passing. One test at the end of the
//! file does: it times a walk of a fixture host through `Host::opened`,
//! which waits by the clock.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::{CStr, CString};
use std::io;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use super::super::fixture::Fixture;
use super::{
    ENTRY, Facts, Listed, Node, Os, Queue, ROUNDS, Status, TASK_LINKS, Walker, answer, closed,
    ended,
};
use crate::exact_child;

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
    /// A wait has ended: the first is the wait behind the rounds, which the
    /// closing pass follows.
    Waited,
}

/// What the host does at one read.
#[derive(Debug, Clone)]
enum Change {
    /// Enters the task in the process table.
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

/// A scripted process table: the tasks the host has entered, the last ID
/// it gave, and the changes it makes at the walk's reads.
struct Table {
    state: Mutex<State>,
    /// The ID the table lists a history's task number zero under: it lists
    /// the task a history numbers `n` under the ID `first + n`.
    first: u32,
    /// The number of the task the table names as the calling process.
    own: Option<u32>,
    /// The thread that walks the table: the one the history's walk is
    /// called on.
    caller: thread::ThreadId,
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
    /// Listings of a process's threads, and comparisons of a thread's table
    /// with its leader's, so far.
    thread_listings: usize,
    comparisons: usize,
    /// The reads and changes that order the history, in order.
    trace: Vec<String>,
    /// The processes whose threads the calling thread listed behind the
    /// wait.
    listed_by_caller: Vec<u32>,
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
                let waited = state.trace.iter().any(|entry| entry == "wait");
                if waited && thread::current().id() == self.caller {
                    state.listed_by_caller.push(pid);
                }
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
    /// The listings, the opens of descriptor tables, the wait and the
    /// changes of tasks, in order.
    trace: Vec<String>,
    /// The processes whose threads the closing pass listed on the thread
    /// the walk was called on.
    listed_by_caller: Vec<u32>,
}

impl History {
    /// Runs [`walk_from`](Self::walk_from) over a table that lists the
    /// history's tasks from [`FIRST_PID`] up and names no calling process.
    fn walk(self) -> Walked {
        self.walk_from(FIRST_PID, None)
    }

    /// Runs one walk over the history to its end, on a kernel that reports
    /// table sizes and resolves `kcmp`: rounds of one walker, then the wait
    /// and the closing pass, as [`Ending::Whole`] names them. The table lists the task the history numbers `n`
    /// under the ID `first + n`, and names the task numbered `own` as the
    /// calling process. The rounds leave that process to their caller, as
    /// [`Queue::list`] does, so a closing pass alone takes it up.
    fn walk_from(self, first: u32, own: Option<u32>) -> Walked {
        self.walk_to(first, own, Ending::Whole)
    }

    /// [`walk_from`](Self::walk_from) with the walk ended as `ending`
    /// states.
    fn walk_to(self, first: u32, own: Option<u32>, ending: Ending) -> Walked {
        let table = Table {
            first,
            own,
            caller: thread::current().id(),
            state: Mutex::new(State {
                tasks: self.tasks,
                last: self.last,
                script: self.script,
                fault: self.fault,
                reads: Vec::new(),
                listings: 0,
                opens: 0,
                thread_listings: 0,
                comparisons: 0,
                trace: Vec::new(),
                listed_by_caller: Vec::new(),
            }),
        };
        let facts = Facts {
            reports_count: true,
            kcmp: true,
            begun: Some(BEGUN),
            walkers: 1,
        };
        let found = Mutex::new(Some(Vec::new()));
        let matches = |_| true;
        let round = |seen: &mut BTreeSet<Listed>| {
            let queue = Queue::<Place>::default();
            let listed = queue.list(&table, &Place::Root, seen);
            Walker::new(&table, &queue, &matches, facts).walk(&found);
            listed
        };
        let wait = || {
            let mut state = table.state.lock().unwrap();
            state.trace.push("wait".to_owned());
            state.at(Read::Waited);
        };
        let walked = match ending {
            Ending::Whole => ended(&table, &matches, facts, &found, round, Some(wait)),
            // The rounds, and then the pass with no wait ahead of it.
            Ending::NoWait => ended(&table, &matches, facts, &found, round, Some(|| ())),
            // The rounds and the wait, with no pass behind it.
            Ending::NoPass => {
                let ended = ended(&table, &matches, facts, &found, round, None::<fn()>);
                wait();
                ended
            }
        };
        let state = table.state.into_inner().unwrap();
        Walked {
            answer: answer(found, walked),
            trace: state.trace,
            listed_by_caller: state.listed_by_caller,
        }
    }
}

/// How a history's walk ends once its rounds have ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// As `Host::opened` ends it: the wait, then the closing pass.
    Whole,
    /// A control: the closing pass at once, with no wait ahead of it.
    NoWait,
    /// A control: the wait, and no closing pass behind it.
    NoPass,
}

impl Walked {
    /// The listings of the process table and of threads, and the changes of
    /// tasks, that precede the wait: those of the rounds.
    fn rounds(&self) -> Vec<&str> {
        let trace = self.trace.iter().map(String::as_str);
        trace
            .take_while(|entry| *entry != "wait")
            .filter(|entry| !entry.starts_with("table"))
            .collect()
    }

    /// The wait, the listings of the process table and the changes of
    /// tasks from the wait on: those of the closing pass.
    fn closing(&self) -> Vec<&str> {
        let trace = self.trace.iter().map(String::as_str);
        trace
            .skip_while(|entry| *entry != "wait")
            .filter(|entry| !entry.starts_with("table") && !entry.starts_with("threads"))
            .collect()
    }

    /// Every entry of the trace from the first wait on: the waits, the
    /// listings, the opens of descriptor tables and the changes of tasks
    /// of the closing pass, in order.
    fn behind_the_rounds(&self) -> Vec<&str> {
        let trace = self.trace.iter().map(String::as_str);
        trace.skip_while(|entry| *entry != "wait").collect()
    }

    /// Whether the closing pass opened the table `table` names in the trace.
    fn closing_read(&self, table: &str) -> bool {
        let trace = self.trace.iter().skip_while(|entry| *entry != "wait");
        trace.into_iter().any(|entry| entry == table)
    }
}

/// The process table holds one process, whose table holds the device. The
/// host has copied that table for a process it has yet to enter, under an
/// ID given before the walk, and the first process closes the device as
/// the walk opens its table. The host enters the new process behind the
/// second listing of the process table, which names no new process and
/// ends the rounds. The closing pass, behind the wait, lists the new
/// process: the process table changed behind the rounds, and the walk has
/// no answer. It does not answer without the device, and the pass reads
/// no table.
#[test]
fn a_process_entered_behind_the_rounds_last_listing_has_no_answer() {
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
    assert_eq!(walked.answer, None, "{:?}", walked.trace);
    assert_eq!(
        walked.behind_the_rounds(),
        ["wait", "list [100, 101]"],
        "the closing pass followed the wait and listed the entered process, and a read or a \
         second wait followed its listing"
    );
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
    assert_eq!(walked.closing(), ["wait", "list [100]"]);
    assert!(walked.closing_read("table 100/102"), "{:?}", walked.trace);
    assert!(
        closing_listings(&walked.trace, 100) > 0 && walked.listed_by_caller.is_empty(),
        "the pass listed the threads of a process that is not the caller's on the calling \
         thread, or not at all: {:?}",
        walked.trace
    );
}

/// The form that needs single-threaded processes alone. Process 500 holds
/// the device and has forked process 900, under an ID the host gave before
/// the walk, after which the ID cursor turned back to 20. The host enters
/// 900 behind the first listing, which therefore lacks it, and 500 closes
/// the device as the walk opens its table. As the second listing has
/// passed 500, process 900 forks 21, an ID that listing has passed, and
/// leaves before the listing reaches it. That listing names no new process
/// and the last ID has risen, so the rounds end with the device in the
/// table of 21 alone. The closing pass lists 21, a process the rounds
/// lacked, and the walk has no answer.
#[test]
fn a_child_under_an_id_a_listing_had_passed_has_no_answer_once_its_unlisted_parent_has_left() {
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
    assert_eq!(walked.answer, None, "{:?}", walked.trace);
    assert_eq!(walked.behind_the_rounds(), ["wait", "list [21, 500]"]);
}

/// A copy of a copy whose first copy leaves under the closing pass's
/// listing. Process 500 holds the device and has forked process 900, under
/// the last ID the host gave before the walk, and closes the device as
/// the walk opens its table. The host enters 900 during the wait. As the
/// closing pass's listing has passed 500, process 900 forks `child`, under
/// an ID that listing has passed, and leaves before the listing reaches
/// it. The listing names neither, and the device is in the table of
/// `child` alone. The host gave the ID `last` last before the walk, and
/// gives `in_the_wait`, where it names one, as it enters 900.
fn handed_on_under_the_closing_listing(last: u32, in_the_wait: Option<u32>, child: u32) -> Walked {
    let entered = Change::Enter(Task::leader(900, BEGUN + 1, true));
    let walked = History {
        tasks: vec![Task::leader(500, 800, true)],
        last,
        script: vec![
            (Read::Table(500), 1, vec![Change::Close(500)]),
            (
                Read::Waited,
                1,
                [entered]
                    .into_iter()
                    .chain(in_the_wait.map(Change::Give))
                    .collect(),
            ),
            (
                Read::Passed(500),
                3,
                vec![
                    Change::Enter(Task::leader(child, BEGUN + 2, true)),
                    Change::Give(child),
                    Change::Leave(900),
                ],
            ),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.closing(),
        [
            "wait".to_owned(),
            "enter 900".to_owned(),
            format!("enter {child}"),
            "leave 900".to_owned(),
            "list [500]".to_owned()
        ],
        "premise: the closing pass's listing named neither the first copy nor its child"
    );
    walked
}

/// The child's ID lies below its parent's, so the host's sequence of IDs
/// turned back between the two. Here it turned back behind the rounds:
/// the last ID the host gave reads 900 at the rounds' end and 21 behind
/// the closing pass's listing. The pass takes that fall for a process
/// table it cannot have listed whole, and the walk has no answer.
#[test]
fn a_child_under_an_id_the_closing_listing_had_passed_has_no_answer_where_the_last_id_fell() {
    let walked = handed_on_under_the_closing_listing(900, None, 21);
    assert_eq!(
        walked.answer, None,
        "the walk answered though the last ID fell across its closing pass: {:?}",
        walked.trace
    );
}

/// The rounds read 20 as the last ID. During the wait the host gives IDs
/// up to 950, and its sequence turns back while the closing pass lists:
/// the child's ID, 21, lies above the rounds' reading and below the one
/// the pass made ahead of its listing. The pass holds its reading behind
/// the listing to both, so the walk has no answer.
#[test]
fn a_child_under_an_id_the_closing_listing_had_passed_has_no_answer_where_the_last_id_fell_across_the_listing()
 {
    let walked = handed_on_under_the_closing_listing(20, Some(950), 21);
    assert_eq!(
        walked.answer, None,
        "the walk answered though the last ID fell across its closing listing: {:?}",
        walked.trace
    );
}

/// The host's sequence turns back during the wait and has passed the
/// rounds' reading again when the closing pass's listing ends: the rounds
/// read 100, the pass reads 30 ahead of its listing, and the child's ID
/// is 150. The pass holds its reading ahead of the listing to the rounds'
/// reading, so the walk has no answer.
#[test]
fn a_child_under_an_id_the_closing_listing_had_passed_has_no_answer_where_the_last_id_fell_across_the_wait()
 {
    let walked = handed_on_under_the_closing_listing(100, Some(30), 150);
    assert_eq!(
        walked.answer, None,
        "the walk answered though the last ID fell across its wait: {:?}",
        walked.trace
    );
}

/// A use the walk does not show, as the module documentation names it.
/// The host's sequence of IDs turned back before the rounds' last reading
/// of the last ID, after the host gave the first copy its ID: that reading
/// shows 20, and the child's ID, 21, is no fall from it. The walk answers
/// without the device, which some table held at every instant.
#[test]
fn a_child_under_an_id_the_closing_listing_had_passed_is_not_in_the_answer_where_the_ids_turned_back_earlier()
 {
    let walked = handed_on_under_the_closing_listing(20, None, 21);
    assert_eq!(
        walked.answer,
        Some(vec![FILE]),
        "the limit the module documentation names: {:?}",
        walked.trace
    );
}

/// A use the walk does not show, as the module documentation names it:
/// a copy that surfaces later than the wait. The host has copied the first
/// process's table for a process before the walk, and enters that process
/// behind the closing pass's listing, so the pass reads no table of it.
/// Nothing follows the pass: the walk's answer lacks the device, which
/// some table held at every instant.
#[test]
fn a_process_entered_behind_the_closing_pass_s_listing_is_not_in_the_answer() {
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
    assert_eq!(
        walked.closing(),
        ["wait", "list [100]", "enter 101"],
        "premise: the host entered the process behind the one closing pass's listing"
    );
    assert_eq!(
        walked.answer,
        Some(vec![FILE]),
        "the limit the module documentation names: {:?}",
        walked.trace
    );
}

/// The host enters one process during the wait, on no table with the
/// device. The closing pass lists it, so the process table changed behind
/// the rounds: the walk has no answer, whatever the process holds, and
/// the pass reads no table and no second wait follows it.
#[test]
fn a_process_entered_in_the_wait_has_no_answer() {
    let walked = History {
        tasks: vec![Task::leader(100, 800, false)],
        last: 100,
        script: vec![(
            Read::Waited,
            1,
            vec![Change::Enter(Task::leader(300, BEGUN + 1, false))],
        )],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.behind_the_rounds(),
        ["wait", "enter 300", "list [100, 300]"],
        "{:?}",
        walked.trace
    );
    assert_eq!(walked.answer, None);
}

/// The host enters one process during the wait and one more behind the
/// closing pass's listing. The pass lists the first: the process table
/// changed behind the rounds, the second task may hold a copy of a table
/// the first held, and the walk has no answer. It reads no table and does
/// not wait for the second.
#[test]
fn a_process_table_that_changes_twice_behind_the_rounds_has_no_answer() {
    let walked = History {
        tasks: vec![Task::leader(100, 800, false)],
        last: 100,
        script: vec![
            (
                Read::Waited,
                1,
                vec![Change::Enter(Task::leader(300, BEGUN + 1, false))],
            ),
            (
                Read::Listed,
                3,
                vec![Change::Enter(Task::leader(301, BEGUN + 2, false))],
            ),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.behind_the_rounds(),
        ["wait", "enter 300", "list [100, 300]", "enter 301"],
        "premise: {:?}",
        walked.trace
    );
    assert_eq!(walked.answer, None);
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
    assert_eq!(walked.closing(), ["wait", "list [100]"]);
    assert!(walked.closing_read("table 100"), "{:?}", walked.trace);
}

/// The ID a table lists a history's task number zero under so that it
/// lists number 100 under the test process's own ID.
fn own_at_100() -> u32 {
    std::process::id().wrapping_sub(100)
}

/// The entries of `trace` behind the wait that list the threads of process
/// `pid`.
fn closing_listings(trace: &[String], pid: u32) -> usize {
    let listing = format!("threads {pid} ");
    let closing = trace.iter().skip_while(|entry| *entry != "wait");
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
    assert_eq!(walked.closing(), ["wait", "list [100]"]);
    assert!(walked.closing_read("table 100"), "{:?}", walked.trace);
    assert_eq!(
        walked.listed_by_caller, [0u32; 0],
        "the pass left a process the table does not name as the caller to the calling thread"
    );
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
/// process's ID again. The pass's walkers are threads of that process, so
/// its step is the calling thread's, behind them.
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
        ["wait", "list [100]"],
        "premise: the closing pass listed the process"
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
    assert_eq!(
        walked.listed_by_caller,
        [100],
        "a walker of the pass listed the threads of the calling process"
    );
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
    assert_eq!(walked.closing(), ["wait", "list [100]"]);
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
    assert_eq!(walked.closing(), ["wait", "list [100, 200]"]);
    assert!(walked.closing_read("table 100"), "{:?}", walked.trace);
}

/// A use the walk does not show, as the module documentation names it. A
/// leader and a thread that started before the walk share a table that
/// holds the device. The host has copied that table for the thread's
/// `unshare(CLONE_FILES)`, and the leader closes the device as the walk
/// opens the table. The thread installs the copy behind the closing pass's
/// comparison, which placed it on the leader's table: at the read of its
/// start tick that follows the comparisons of the pass, the fourth the
/// walk makes of that tick. The walk compares the thread no more, so its
/// answer lacks the device, which some table held at every instant.
#[test]
fn a_copy_a_thread_s_unshare_installs_behind_the_closing_pass_s_comparison_is_not_in_the_answer() {
    let walked = History {
        tasks: vec![
            Task::leader(100, 800, true),
            Task::thread(100, 101, 900, None),
        ],
        last: 101,
        script: vec![
            (Read::Table(100), 1, vec![Change::Close(100)]),
            (Read::Tick(101), 4, vec![Change::Unshare(101)]),
        ],
        fault: None,
    }
    .walk();
    assert_eq!(
        walked.closing(),
        ["wait", "list [100]", "unshare 101"],
        "premise: the thread installed its copy behind the closing pass's listing"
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
/// last listing on, and, where `install` is set, the leader's install of
/// the copy as the closing pass's listing ends. The pass lists the process
/// without the tick the rounds read for it and takes it for one no listing
/// named.
fn listed_without_its_tick(install: bool) -> Walked {
    let installs = (Read::Listed, 3, vec![Change::Install(100)]);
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

/// The closing pass's listing reads no start tick for a process the
/// rounds read under one, and takes it for a process the rounds lacked:
/// the walk has no answer, and the pass reads no table. It is so where
/// the leader installs the copy the host took for its
/// `unshare(CLONE_FILES)` as that listing ends, with the device in that
/// copy alone, and where it installs none. A closing pass that walked
/// such a process from its leader's table read that table ahead of its
/// comparisons of the process's threads, and missed a copy installed
/// between the two unless it rechecked the process as its own; the one
/// closing pass of this form walks no process from its leader's table.
#[test]
fn a_process_the_closing_listing_reads_without_its_start_tick_has_no_answer() {
    for (install, behind) in [
        (true, &["wait", "list [100]", "install 100"][..]),
        (false, &["wait", "list [100]"][..]),
    ] {
        let walked = listed_without_its_tick(install);
        assert_eq!(
            walked.behind_the_rounds(),
            behind,
            "premise: the pass listed the process and read no table: {:?}",
            walked.trace
        );
        assert_eq!(walked.answer, None, "{:?}", walked.trace);
    }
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
        let trace = self.trace.iter().take_while(|entry| *entry != "wait");
        trace.into_iter().any(|entry| entry == table)
    }

    /// Every entry of the trace behind the first wait and ahead of a
    /// second: the listings, the opens of descriptor tables and the
    /// changes of tasks of the closing pass, in order.
    fn first_pass(&self) -> Vec<&str> {
        let behind = self.behind_the_rounds().into_iter().skip(1);
        behind.take_while(|entry| *entry != "wait").collect()
    }
}

/// The closing pass asks its own comparisons alone which table the
/// process's ID names. The round's comparison placed the thread on the
/// leader's table. The closing pass's comparison of the thread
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
/// closing pass's listing of the process's threads finds their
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

/// The closing pass's comparison places the first listed thread,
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
/// walk as well, uses the leader's. The closing pass's comparisons
/// place the second thread on the leader's table. Behind them that thread
/// exits, the leader installs the copy and starts a thread on it, and the
/// host gives that thread the ID of the one that exited. No comparison of
/// the pass places the first listed thread on the
/// leader's table, and the pass skips the table of the thread on it, so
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
/// from before the walk. The closing pass's comparisons place the earlier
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
/// from before the walk. The closing pass's comparisons place it on the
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
/// not end. A closing pass would list the last of them and read it. The
/// walk neither waits nor makes one, and has no answer.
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
    assert_eq!(
        walked.closing(),
        [""; 0],
        "the walk waited for a closing pass"
    );
}

/// The closing pass's listing of the process table fails.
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
    assert_eq!(walked.closing(), ["wait"]);
}

/// The rounds of [`History::walk`] list the process table through a
/// directory the walk never opened, so the first open of the process table
/// is the closing pass's.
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
    assert_eq!(walked.closing(), ["wait"]);
}

/// The first listing names process 200 without a start tick, and the walk
/// takes it up under its ID alone. The host then gives the ID to a process
/// whose tick reads, which the second round takes up as a new one, and the
/// third round ends the rounds. During the wait the host gives the ID to a
/// process whose tick no listing can read. The closing pass lists it
/// without a start tick under an ID the walk holds without one: it cannot
/// tell the process from the one the first round read, so the walk fails.
#[test]
fn a_closing_pass_that_lists_a_process_without_a_start_tick_again_fails_the_walk() {
    let process = |started| Task {
        pid: 200,
        tid: 200,
        started,
        table: Some(vec![(0, FILE)]),
    };
    let replaced = |started| vec![Change::Leave(200), Change::Enter(process(started))];
    let walked = History {
        tasks: vec![Task::leader(100, 800, false), process(None)],
        last: 200,
        script: vec![
            (Read::Tick(200), 1, replaced(Some(BEGUN + 1))),
            (Read::Waited, 1, replaced(None)),
        ],
        fault: None,
    }
    .walk();
    let listings = (walked.rounds().into_iter())
        .filter(|entry| entry.starts_with("list"))
        .count();
    assert_eq!(
        listings, 3,
        "premise: the rounds ended at their third listing: {:?}",
        walked.trace
    );
    assert_eq!(
        walked.closing(),
        ["wait", "leave 200", "enter 200", "list [100, 200]"],
        "premise: the closing pass listed the process without a start tick again"
    );
    assert_eq!(walked.answer, None);
}

/// Runs [`closed`] over closures that record their calls, with a pass
/// that reports `pass`.
fn close(pass: bool) -> (bool, Vec<&'static str>) {
    let calls = RefCell::new(Vec::new());
    let ended = closed(
        || {
            calls.borrow_mut().push("pass");
            pass
        },
        || calls.borrow_mut().push("wait"),
    );
    (ended, calls.into_inner())
}

#[test]
fn the_one_closing_pass_follows_the_wait_and_ends_the_walk() {
    assert_eq!(close(true), (true, vec!["wait", "pass"]));
}

/// A pass fails where its listing or a read failed, and where its listing
/// named a process no round listed. No wait and no second pass follows
/// it.
#[test]
fn a_failed_closing_pass_fails_the_walk_behind_its_wait() {
    assert_eq!(close(false), (false, vec!["wait", "pass"]));
}

/// A history whose process 100 closes the device as the walk opens its
/// table, and whose host makes `then` at one later read.
fn closes_as_the_walk_opens(
    tasks: Vec<Task>,
    last: u32,
    then: (Read, usize, Vec<Change>),
) -> History {
    History {
        tasks,
        last,
        script: vec![(Read::Table(100), 1, vec![Change::Close(100)]), then],
        fault: None,
    }
}

/// A leader and `threads` threads that started before the walk, on one
/// table that holds the device.
fn shared(threads: u32) -> Vec<Task> {
    let others = (1..=threads).map(|thread| Task::thread(100, 100 + thread, 900, None));
    std::iter::once(Task::leader(100, 800, true))
        .chain(others)
        .collect()
}

/// The controls of the wait and of the pass. A history's walk that ends
/// as [`closed`] ends it holds the device or has no answer; the same
/// history's walk with the pass at once behind the rounds, or with the
/// wait and no pass, answers without the device.
mod controls {
    use super::*;

    /// The answer of `history`'s walk ended as `ending` states.
    fn answered(history: History, ending: Ending) -> Option<Vec<Node>> {
        history.walk_to(FIRST_PID, None, ending).answer
    }

    /// A process the host enters during the wait, on a copy of the first
    /// process's table.
    fn entered_in_the_wait() -> History {
        let enter = vec![Change::Enter(Task::leader(101, BEGUN + 1, true))];
        closes_as_the_walk_opens(
            vec![Task::leader(100, 800, true)],
            101,
            (Read::Waited, 1, enter),
        )
    }

    /// A thread that installs the copy of its `unshare` during the wait.
    fn installed_in_the_wait() -> History {
        closes_as_the_walk_opens(
            shared(1),
            101,
            (Read::Waited, 1, vec![Change::Unshare(101)]),
        )
    }

    /// A process the host enters behind the rounds' last listing.
    fn entered_behind_the_rounds() -> History {
        let enter = vec![Change::Enter(Task::leader(101, BEGUN + 1, true))];
        closes_as_the_walk_opens(
            vec![Task::leader(100, 800, true)],
            101,
            (Read::Listed, 2, enter),
        )
    }

    /// A history and the answer of its walk as `closed` ends it.
    type Whole = (fn() -> History, Option<&'static [Node]>);

    /// What the walk as `closed` ends it answers over each history: the
    /// device for a copy a thread installs, which the pass reads, and
    /// nothing for a copy that surfaces as a process, which the pass
    /// lists as one the rounds lacked.
    const WHOLE: [Whole; 3] = [
        (installed_in_the_wait, Some(&[DEVICE, FILE])),
        (entered_in_the_wait, None),
        (entered_behind_the_rounds, None),
    ];

    #[test]
    fn a_closing_pass_with_no_wait_ahead_of_it_misses_a_copy_that_surfaces_in_the_wait() {
        for (history, whole) in &WHOLE[..2] {
            assert_eq!(
                answered(history(), Ending::Whole).as_deref(),
                *whole,
                "the walk as `closed` ends it"
            );
            assert_eq!(
                answered(history(), Ending::NoWait),
                Some(vec![FILE]),
                "control: a pass with no wait ahead of it read or listed the copy"
            );
        }
    }

    #[test]
    fn a_wait_with_no_closing_pass_behind_it_misses_a_copy_that_surfaces_behind_the_rounds() {
        for (history, whole) in &WHOLE {
            assert_eq!(
                answered(history(), Ending::Whole).as_deref(),
                *whole,
                "the walk as `closed` ends it"
            );
            assert_eq!(
                answered(history(), Ending::NoPass),
                Some(vec![FILE]),
                "control: a walk with no closing pass read or listed the copy"
            );
        }
    }
}

/// `Host::opened` waits [`ENTRY`] by the clock between its rounds and its
/// closing pass. The premise every walk relies on gives a copy that span
/// to surface once the host has taken it, so a walk that answered sooner
/// would have listed for its closing pass before a copy taken as the
/// rounds ended had to surface. The fixture's process table lists no
/// process, so the walk is its rounds, one wait and one closing pass.
#[test]
fn a_walk_over_a_quiet_host_answers_no_sooner_than_the_entry_wait() {
    let fixture = Fixture::new(4096);
    let began = Instant::now();
    let answer = fixture.host.opened(|_| true);
    let took = began.elapsed();
    assert_eq!(answer, Some(Vec::new()), "premise: the walk answers");
    assert!(took >= ENTRY, "the walk answered after {took:?}");
}

/// Bounds the fresh child of the case whose thread starts fail, which walks
/// one scripted history twice.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// Puts the calling thread under a seccomp filter that fails each `clone`
/// and `clone3` system call with `EAGAIN`, as the kernel fails a thread
/// start past a limit of tasks. `PR_SET_NO_NEW_PRIVS` and the filter last
/// for the thread's life.
fn refuse_thread_starts() {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    };
    let refused = |call: libc::c_long, jt: u8| libc::sock_filter {
        code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
        jt,
        jf: 0,
        k: call as u32,
    };
    // The system call's number is the first word of `seccomp_data`.
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        refused(libc::SYS_clone3, 2),
        refused(libc::SYS_clone, 1),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ERRNO | libc::EAGAIN as u32),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: `PR_SET_NO_NEW_PRIVS` takes no memory arguments, and the
    // kernel copies the filter `program` points at during the call.
    let (unprivileged, filtered) = unsafe {
        (
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0),
            libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                0,
                &raw const program,
            ),
        )
    };
    assert!(
        unprivileged == 0 && filtered == 0,
        "premise: this thread installs a seccomp filter"
    );
}

// The case runs in a fresh child of the test executable that runs only
// this case, so the filter that fails thread starts ends with the child.
#[test]
fn a_closing_pass_whose_walkers_cannot_start_has_no_answer() {
    exact_child::run(
        "bind::walk::closing_tests::a_closing_pass_whose_walkers_cannot_start_has_no_answer",
        CHILD_DEADLINE,
        a_walk_whose_closing_pass_starts_no_walker_fails,
    );
}

/// The closing pass reads on the walkers it starts, and the calling thread
/// has no share of their queue. A pass that started none has read no
/// table, so the walk has no answer, though its listing succeeded. The
/// rounds of [`History::walk`] start no thread, so the pass's start is the
/// first the filter fails.
fn a_walk_whose_closing_pass_starts_no_walker_fails() {
    let history = || History {
        tasks: vec![Task::leader(100, 800, false)],
        last: 100,
        script: Vec::new(),
        fault: None,
    };
    assert_eq!(
        history().walk().answer,
        Some(vec![FILE]),
        "premise: the walk answers while its closing pass starts its walker"
    );
    refuse_thread_starts();
    assert!(
        thread::Builder::new().spawn(|| ()).is_err(),
        "premise: a thread start on this thread fails"
    );
    let walked = history().walk();
    assert_eq!(
        walked.closing(),
        ["wait", "list [100]"],
        "premise: the closing pass listed the process table"
    );
    assert!(
        !walked.closing_read("table 100"),
        "premise: the closing pass read no table: {:?}",
        walked.trace
    );
    assert_eq!(
        walked.answer, None,
        "a closing pass that started no walker answered"
    );
}

/// Histories judged by the walk's answer alone, whatever order of waits
/// and passes ends the walk. In each, some table holds the device at every
/// instant, and no walk answers without it. The first five hold it, once
/// the rounds have ended, in a first copy: a copy of a table the process
/// table listed when the rounds read it, which surfaces before the closing
/// pass lists. The first of them surfaces as a process, which the pass
/// lists as one the rounds lacked, and its walk has no answer; the other
/// four surface in a process the rounds listed, and the device is in the
/// answer. The sixth holds it in a copy of a copy.
mod answers {
    use super::*;

    #[test]
    fn a_process_entered_behind_the_rounds_last_listing_has_no_answer() {
        let enter = vec![Change::Enter(Task::leader(101, BEGUN + 1, true))];
        let history = closes_as_the_walk_opens(
            vec![Task::leader(100, 800, true)],
            101,
            (Read::Listed, 2, enter),
        );
        assert_eq!(history.walk().answer, None);
    }

    #[test]
    fn a_thread_entered_behind_its_process_s_last_listing_is_in_the_answer() {
        let enter = vec![Change::Enter(Task::thread(100, 102, BEGUN + 1, Some(true)))];
        let history = closes_as_the_walk_opens(shared(1), 102, (Read::Tick(101), 3, enter));
        assert_eq!(history.walk().answer, Some(vec![DEVICE, FILE]));
    }

    #[test]
    fn a_copy_the_leader_installs_behind_the_rounds_is_in_the_answer() {
        let install = vec![Change::Install(100)];
        let history = closes_as_the_walk_opens(shared(1), 101, (Read::Listed, 2, install));
        assert_eq!(history.walk().answer, Some(vec![DEVICE, FILE]));
    }

    /// The thread is the first its process lists, so a comparison of each
    /// process's first listed thread alone would find it.
    #[test]
    fn a_copy_the_first_listed_thread_installs_during_the_wait_is_in_the_answer() {
        let install = vec![Change::Unshare(101)];
        let history = closes_as_the_walk_opens(shared(1), 101, (Read::Waited, 1, install));
        assert_eq!(history.walk().answer, Some(vec![DEVICE, FILE]));
    }

    /// The first listed thread stays on the leader's table, so only a
    /// comparison of every listed thread finds the second apart.
    #[test]
    fn a_copy_a_second_thread_installs_during_the_wait_is_in_the_answer() {
        let install = vec![Change::Unshare(102)];
        let history = closes_as_the_walk_opens(shared(2), 102, (Read::Waited, 1, install));
        assert_eq!(history.walk().answer, Some(vec![DEVICE, FILE]));
    }

    /// A copy of a copy. The host enters process 101, on a copy of the
    /// first process's table, behind the rounds' last listing. As the
    /// closing pass's listing ends, the process has copied its table
    /// for process 102 and closes the device, and the host enters 102
    /// there, behind the pass's listing. The pass listed a process no
    /// round had, so the
    /// walk has no answer: it does not answer without the device, which
    /// some table held at every instant.
    #[test]
    fn a_copy_of_a_copy_entered_behind_the_closing_pass_s_listing_has_no_answer() {
        let history = History {
            tasks: vec![Task::leader(100, 800, true)],
            last: 102,
            script: vec![
                (Read::Table(100), 1, vec![Change::Close(100)]),
                (
                    Read::Listed,
                    2,
                    vec![Change::Enter(Task::leader(101, BEGUN + 1, true))],
                ),
                (
                    Read::Listed,
                    3,
                    vec![
                        Change::Close(101),
                        Change::Enter(Task::leader(102, BEGUN + 2, true)),
                    ],
                ),
            ],
            fault: None,
        };
        let walked = history.walk();
        assert_eq!(
            walked.behind_the_rounds(),
            ["wait", "list [100, 101]", "enter 102"],
            "premise: the pass listed the first copy, and the host entered the second behind \
             that listing: {:?}",
            walked.trace
        );
        assert_eq!(
            walked.answer, None,
            "the walk answered over a process table that changed behind its rounds: {:?}",
            walked.trace
        );
    }
}
