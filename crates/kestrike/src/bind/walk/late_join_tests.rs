//! A thread that joins its process after the walk listed the process's
//! threads, under an ID the host gave before the walk noted the last ID.
//!
//! The host copies a table for a new thread and gives the thread its ID
//! before the thread counts among its process's threads, so a walk can note
//! the last ID, read the leader's table and list the process's threads
//! between the two: the last ID already holds the new thread's ID, and the
//! listing lacks the thread. A thread that started before the walk shares
//! the leader's table and closes the device there before the walk reads
//! that table, which leaves the device in the new thread's copy alone. The
//! listing names that earlier thread, `kcmp` reports it on the leader's
//! table, and the last ID stands where the walk noted it. The new thread
//! then joins on its copy. The tests refuse an answer that lacks the
//! device, which some table of the process held at every instant.
//!
//! `Host::opened` does not stop at one round: `settled` lists the process
//! table again after each round and walks every process no earlier round
//! listed, and it reads the last task ID before the first round and after
//! each one. The tests run [`Late`] through `settled` as
//! `task_change_tests::walk` does, so they judge the answer the rounds of
//! `Host::opened` give, which its closing passes only add nodes to. The
//! process keeps its ID and its leader's start tick, so the
//! later rounds list it as one they have walked, and the last task ID never
//! falls, so no round is repeated for it.

use std::collections::BTreeSet;
use std::ffi::{CStr, CString};
use std::io;
use std::sync::Mutex;

use super::{Facts, Listed, Node, Os, Queue, Status, TASK_LINKS, Walker, answer, settled};

/// Above every ID the kernel assigns, so the process is not the test's own.
const PID: u32 = 1 << 23;
/// The thread that started before the walk and shares the leader's table.
const EARLIER: u32 = PID + 1;
/// The ID the host gives the new thread.
const TID: u32 = PID + 2;
/// The clock tick the walk began in; the leader and the earlier thread
/// started in earlier ones.
const BEGUN: u64 = 1_000;
const LEADER_STARTED: u64 = 800;
const EARLIER_STARTED: u64 = 900;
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

/// Where the process stands. Each step follows the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The leader and the earlier thread share a table that holds the
    /// device. The host has copied that table for the new thread, and with
    /// `early` set has given the thread its ID.
    Copied,
    /// The earlier thread has closed the device in the shared table.
    Closed,
    /// The new thread counts among the process's threads and uses its copy
    /// of the table, which holds the device.
    Joined,
}

/// One process of a leader and a thread that started before the walk, on
/// one table, which starts a thread on a table of its own. The earlier
/// thread closes the device in the shared table before the walk's first
/// read of a table of the process. The new thread joins the process behind
/// the stat of the `task` directory that follows the first listing of that
/// directory, so the listing and the thread count it is checked against
/// both lack the thread. The host starts no other task. With `early` set
/// the host gave the thread its ID before the walk's first reading of the
/// last task ID; without it the host gives the ID as the thread joins.
struct Late {
    early: bool,
    state: Mutex<State>,
}

struct State {
    step: Step,
    /// The walk's reads that order the history, in order.
    reads: Vec<&'static str>,
}

/// What the rounds over one [`Late`] did.
struct Walked {
    answer: Option<Vec<Node>>,
    /// Whether the rounds settled, as `Host::opened` requires for an
    /// answer.
    settled: bool,
    step: Step,
    reads: Vec<&'static str>,
}

impl Late {
    /// The descriptors of the table at `path`, by number, once the earlier
    /// thread has closed the device in the shared table: no read of the
    /// walk finds a table earlier. The new thread's table answers once the
    /// thread has joined.
    fn table(state: &mut State, path: &str) -> Option<Vec<(u32, Node)>> {
        if state.step == Step::Copied {
            state.step = Step::Closed;
        }
        let shared = path == format!("{PID}/fd") || path == format!("{PID}/task/{EARLIER}/fd");
        let copy = path == format!("{PID}/task/{TID}/fd") && state.step == Step::Joined;
        match (shared, copy) {
            (true, _) => Some(vec![(0, FILE)]),
            (_, true) => Some(vec![(0, FILE), (3, DEVICE)]),
            _ => None,
        }
    }

    #[unit_fixture]
    /// Runs rounds of one walker over the process until `settled` ends
    /// them, on a kernel that reports table sizes and resolves `kcmp`.
    fn rounds(early: bool) -> Walked {
        let tasks = Self {
            early,
            state: Mutex::new(State {
                step: Step::Copied,
                reads: Vec::new(),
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
            let queue = Queue::<String>::default();
            let listed = queue.list(&tasks, &String::new(), seen);
            Walker::new(&tasks, &queue, &matches, facts).walk(&found);
            listed
        };
        let ended = settled(round, || tasks.last_task());
        let state = tasks.state.into_inner().unwrap();
        Walked {
            answer: answer(found, ended).ok(),
            settled: ended.is_ok(),
            step: state.step,
            reads: state.reads,
        }
    }
}

impl Os for Late {
    type Table = String;

    fn status(&self, path: &CStr) -> io::Result<Status> {
        let path = path.to_str().map_err(|_| enoent())?;
        let mut state = self.state.lock().unwrap();
        if path == format!("{PID}/task") {
            let joined = state.step == Step::Joined;
            // The thread joins behind the stat that follows the first
            // listing, so that stat counts the threads the listing named.
            if state.step == Step::Closed && state.reads.contains(&"listing without the thread") {
                state.step = Step::Joined;
                state.reads.push("join");
            }
            return Ok(Status {
                size: 0,
                links: TASK_LINKS + 2 + libc::nlink_t::from(joined),
            });
        }
        let table = Self::table(&mut state, path).ok_or_else(enoent)?;
        Ok(Status {
            size: libc::off_t::try_from(table.len()).unwrap(),
            links: 2,
        })
    }

    fn open(&self, path: &CStr) -> io::Result<String> {
        let path = path.to_str().map_err(|_| enoent())?;
        let mut state = self.state.lock().unwrap();
        if path == format!("{PID}/task") {
            return Ok(path.to_owned());
        }
        Self::table(&mut state, path).ok_or_else(enoent)?;
        let read = if path == format!("{PID}/fd") {
            "leader's table"
        } else if path == format!("{PID}/task/{EARLIER}/fd") {
            "earlier thread's table"
        } else {
            "new thread's table"
        };
        state.reads.push(read);
        Ok(path.to_owned())
    }

    fn entries(
        &self,
        table: &String,
        _records: &mut [u8],
        mut visit: impl FnMut(&CStr),
    ) -> io::Result<()> {
        if table.is_empty() {
            visit(&CString::new(PID.to_string()).unwrap());
            return Ok(());
        }
        let mut state = self.state.lock().unwrap();
        let names: Vec<u32> = if *table == format!("{PID}/task") {
            let joined = state.step == Step::Joined;
            state.reads.push(if joined {
                "listing with the thread"
            } else {
                "listing without the thread"
            });
            [PID, EARLIER]
                .into_iter()
                .chain(joined.then_some(TID))
                .collect()
        } else {
            let table = Self::table(&mut state, table).ok_or_else(enoent)?;
            table.into_iter().map(|(fd, _)| fd).collect()
        };
        for name in names {
            visit(&CString::new(name.to_string()).unwrap());
        }
        Ok(())
    }

    fn node(&self, table: &String, name: &CStr) -> io::Result<Option<Node>> {
        let fd: u32 = name.to_str().unwrap().parse().unwrap();
        let mut state = self.state.lock().unwrap();
        Self::table(&mut state, table)
            .ok_or_else(enoent)?
            .into_iter()
            .find_map(|(held, node)| (held == fd).then_some(Some(node)))
            .ok_or_else(enoent)
    }

    fn shares_leader_table(&self, _pid: u32, tid: u32) -> bool {
        tid == EARLIER
    }

    fn started(&self, pid: u32, tid: u32) -> Option<u64> {
        let step = self.state.lock().unwrap().step;
        match tid {
            tid if tid == pid => Some(LEADER_STARTED),
            EARLIER => Some(EARLIER_STARTED),
            TID if step == Step::Joined => Some(BEGUN + 1),
            _ => None,
        }
    }

    fn last_task(&self) -> Option<u32> {
        let mut state = self.state.lock().unwrap();
        state.reads.push("last");
        let given = self.early || state.step == Step::Joined;
        Some(if given { TID } else { TID - 1 })
    }
}

#[unit_fixture]
/// The premises of both tests: the history formed in its order. The rounds
/// and then the walker noted the last ID, the walk then read the leader's
/// table, which the device had left, and then listed the process's threads
/// without the new thread, which joined behind that listing. `kcmp` showed
/// the earlier thread on the leader's table, so the walk read no table
/// under that thread's ID.
fn premises(walked: &Walked) {
    let reads = &walked.reads;
    let at = |read: &str| reads.iter().position(|seen| *seen == read);
    assert_eq!(
        reads.first(),
        Some(&"last"),
        "premise: the rounds noted the last ID before any read of the process"
    );
    let table = at("leader's table").expect("premise: the walk read the leader's table");
    let listing = at("listing without the thread")
        .expect("premise: the walk listed the threads before the new thread joined");
    let noted = reads[..table]
        .iter()
        .filter(|read| **read == "last")
        .count();
    assert!(
        noted >= 2 && table < listing,
        "premise: the walker noted the last ID, read the leader's table and then listed the \
         threads: {reads:?}"
    );
    assert!(
        walked.step == Step::Joined && at("join").is_some_and(|join| listing < join),
        "premise: the thread joined behind the first listing of the threads: {reads:?}"
    );
    assert!(
        !reads.contains(&"earlier thread's table"),
        "premise: the walk left the earlier thread's table to the read of the leader's: \
         {reads:?}"
    );
}

/// The host gives the thread its ID as the thread joins, after the walker
/// noted the last ID. The walk lists the process's threads again, reads
/// the new thread's table, and the rounds settle with the device reported.
#[test]
fn a_thread_that_joins_after_the_listing_as_its_id_is_given_leaves_its_table_reported() {
    let walked = Late::rounds(false);
    premises(&walked);
    assert!(walked.settled, "the rounds settled");
    assert!(
        walked.reads.contains(&"listing with the thread"),
        "the walk listed the threads again once the thread had joined: {:?}",
        walked.reads
    );
    assert_eq!(walked.answer, Some(vec![DEVICE, FILE]));
}

/// Some table of the process holds the device at every instant: the shared
/// one until the earlier thread closed the device there, and the new
/// thread's copy from before that close. The host gave the thread its ID
/// before the walker noted the last ID, so every reading of the last ID
/// stands where the walker noted it, and the rounds report the device all
/// the same.
#[test]
fn a_thread_that_joins_after_the_listing_under_an_earlier_id_leaves_its_table_reported() {
    let walked = Late::rounds(true);
    premises(&walked);
    assert_eq!(
        walked.answer,
        Some(vec![DEVICE, FILE]),
        "the walk (settled: {}) answered without the device the new thread's table held \
         throughout; its reads: {:?}",
        walked.settled,
        walked.reads
    );
}
