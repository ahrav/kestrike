//! A thread that joins its process after the walk's first reads of the
//! process, under an ID the host gave before the walk noted the last ID.
//!
//! The host gives a new thread its ID before the thread counts among its
//! process's threads, so a walk's reading of the last task ID and its count
//! of the process's threads can both fall between the two: the last ID
//! already holds the new thread's ID, and the count lacks the thread. The
//! thread then runs on a table of its own, the leader closes its copy of
//! the device, and the thread execs before the walk lists the process's
//! threads, which leaves one thread as before and the last ID unchanged.
//! The tests accept a walk that fails and one that reports the device, and
//! refuse an answer that lacks the device some task of the process held at
//! every instant.
//!
//! `Host::opened` does not stop at one round: `settled` lists the process
//! table again after each round and walks every process no earlier round
//! listed, and it reads the last task ID before the first round and after
//! each one. Two of the tests run [`Joins`] through `settled` as
//! `task_change_tests::walk` does, so they judge the answer the rounds of
//! `Host::opened` give, which its closing passes only add nodes to. A
//! thread that execs keeps its process's ID and its leader's
//! start tick, so the later rounds list the process as one they have
//! walked, and the last task ID never moves, so no round is repeated for
//! it.

use std::collections::BTreeSet;
use std::ffi::{CStr, CString};
use std::io;
use std::sync::Mutex;

use super::{Facts, Listed, Node, Os, Queue, Status, TASK_LINKS, Walker, answer, settled};

/// Above every ID the kernel assigns, so the process is not the test's own.
const PID: u32 = 1 << 23;
/// The ID the host gives the thread.
const TID: u32 = PID + 1;
/// The clock tick the walk began in; the leader started in an earlier one.
const BEGUN: u64 = 1_000;
const LEADER_STARTED: u64 = 800;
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    /// One thread, the leader, whose table holds the device. The host has
    /// copied that table for the new thread, and with `early` set has given
    /// the thread its ID.
    Alone,
    /// The thread counts among the process's threads and uses its copy of
    /// the table, and the leader has closed the device in its own.
    Joined,
    /// The thread has execed: the process has one thread again, and its ID
    /// names the thread's table, which holds the device.
    Execed,
}

/// One process whose leader starts a thread on a table of its own. The
/// thread joins the process after the walk's first read of the process: a
/// stat of the `task` directory finds the leader alone and the thread joins
/// behind it, and a stat or an open of the leader's table finds the thread
/// joined and the device closed there. The thread execs when the walk next
/// stats the `task` directory, which the walk does once every read of the
/// leader's table has ended. The host starts no other task. With `early`
/// set the host gave the thread its ID before the walk's first reading of
/// the last task ID; without it the host gives the ID as the thread joins.
struct Joins {
    early: bool,
    state: Mutex<State>,
}

struct State {
    step: Step,
    /// The walk's reads that order the history, in order.
    reads: Vec<&'static str>,
}

/// What one walk of [`Joins`] did.
struct Walked {
    answer: Option<Vec<Node>>,
    step: Step,
    reads: Vec<&'static str>,
}

impl Joins {
    /// The descriptors of the table at `path`, by number, once the thread
    /// has joined: no read of the walk finds a table earlier.
    fn table(state: &mut State, path: &str) -> Option<Vec<(u32, Node)>> {
        if state.step == Step::Alone {
            state.step = Step::Joined;
        }
        let step = state.step;
        let leaders = path == format!("{PID}/fd");
        let threads = path == format!("{PID}/task/{TID}/fd");
        match step {
            Step::Joined if leaders => Some(vec![(0, FILE)]),
            Step::Joined if threads => Some(vec![(0, FILE), (3, DEVICE)]),
            Step::Execed if leaders => Some(vec![(0, FILE), (3, DEVICE)]),
            _ => None,
        }
    }

    #[unit_fixture]
    /// Lists the process table and walks it with one walker, as one round
    /// of `Host::opened` does, on a kernel that reports table sizes and
    /// resolves `kcmp`.
    fn walk(early: bool) -> Walked {
        let tasks = Self {
            early,
            state: Mutex::new(State {
                step: Step::Alone,
                reads: Vec::new(),
            }),
        };
        let facts = Facts {
            reports_count: true,
            kcmp: true,
            begun: Some(BEGUN),
            walkers: 1,
        };
        let queue = Queue::<String>::default();
        let found = Mutex::new(Ok(Vec::new()));
        let listed = queue.list(&tasks, &String::new(), &mut Default::default());
        Walker::new(&tasks, &queue, &|_| true, facts).walk(&found);
        let state = tasks.state.into_inner().unwrap();
        Walked {
            answer: answer(found, listed).ok(),
            step: state.step,
            reads: state.reads,
        }
    }
}

impl Os for Joins {
    type Table = String;

    fn status(&self, path: &CStr) -> io::Result<Status> {
        let path = path.to_str().map_err(|_| enoent())?;
        let mut state = self.state.lock().unwrap();
        if path == format!("{PID}/task") {
            // Each of these stats finds one thread: the leader before the
            // thread joins, and the thread that execed afterward.
            state.step = match state.step {
                Step::Alone => {
                    state.reads.push("count");
                    Step::Joined
                }
                _ => Step::Execed,
            };
            return Ok(Status {
                size: 0,
                links: TASK_LINKS + 1,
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
        Self::table(&mut state, path).ok_or_else(enoent)?;
        if path == format!("{PID}/fd") {
            let read = match state.step {
                Step::Execed => "table after the exec",
                _ => "table before the exec",
            };
            state.reads.push(read);
        }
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
        for (fd, _) in Self::table(&mut state, table).ok_or_else(enoent)? {
            visit(&CString::new(fd.to_string()).unwrap());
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

    fn shares_leader_table(&self, _pid: u32, _tid: u32) -> bool {
        false
    }

    fn started(&self, pid: u32, tid: u32) -> Option<u64> {
        let step = self.state.lock().unwrap().step;
        if tid == pid {
            Some(LEADER_STARTED)
        } else {
            (tid == TID && step == Step::Joined).then_some(BEGUN + 1)
        }
    }

    fn last_task(&self) -> Option<u32> {
        let mut state = self.state.lock().unwrap();
        state.reads.push("last");
        let given = self.early || state.step != Step::Alone;
        Some(if given { TID } else { TID - 1 })
    }
}

/// Some task of the process holds the device at every instant: the leader
/// until the thread joined on its copy, the thread from then, under the
/// process's ID once it execed. So the walk fails or reports the device.
/// The first walk gives the thread its ID as it joins, after the walk
/// noted the last ID; it reads the table under the process's ID again and
/// reports the device.
#[test]
fn a_thread_whose_id_was_given_before_the_walk_noted_the_last_id_leaves_its_table_reported() {
    let late = Joins::walk(false);
    let early = Joins::walk(true);
    for walked in [&late, &early] {
        assert_eq!(
            walked.step,
            Step::Execed,
            "premise: the thread joined and execed during the walk"
        );
        assert_eq!(
            walked.reads.first(),
            Some(&"last"),
            "premise: the walk noted the last ID before any read of the process"
        );
        let before = walked
            .reads
            .iter()
            .position(|read| *read == "table before the exec");
        let after = walked
            .reads
            .iter()
            .position(|read| *read == "table after the exec");
        assert!(
            before.is_some_and(|before| after.is_none_or(|after| before < after)),
            "premise: the walk read the leader's table between the join and the exec: {:?}",
            walked.reads
        );
    }
    assert_eq!(
        late.answer,
        Some(vec![DEVICE, FILE]),
        "with the ID given after the walk noted the last ID, the walk reports the device"
    );
    assert!(late.reads.contains(&"table after the exec"));
    assert!(
        (early.answer.as_ref()).is_none_or(|found| found.contains(&DEVICE)),
        "the walk answered {:?} without the device the process held throughout; its reads: {:?}",
        early.answer,
        early.reads
    );
}

/// What the rounds over one [`Joins`] did.
struct Rounds {
    walked: Walked,
    /// Whether the rounds settled, as `Host::opened` requires for an
    /// answer.
    settled: bool,
    /// How many rounds listed the process table.
    rounds: u32,
}

impl Joins {
    #[unit_fixture]
    /// Runs rounds of one walker over the process until `settled` ends
    /// them, on a kernel that reports table sizes and resolves `kcmp`.
    fn rounds(early: bool) -> Rounds {
        let tasks = Self {
            early,
            state: Mutex::new(State {
                step: Step::Alone,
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
        let mut rounds = 0;
        let round = |seen: &mut BTreeSet<Listed>| {
            rounds += 1;
            let queue = Queue::<String>::default();
            let listed = queue.list(&tasks, &String::new(), seen);
            Walker::new(&tasks, &queue, &matches, facts).walk(&found);
            listed
        };
        let ended = settled(round, || tasks.last_task());
        let state = tasks.state.into_inner().unwrap();
        Rounds {
            walked: Walked {
                answer: answer(found, ended).ok(),
                step: state.step,
                reads: state.reads,
            },
            settled: ended.is_ok(),
            rounds,
        }
    }
}

#[unit_fixture]
/// The premises of both tests over the rounds: the history formed in its
/// order. The rounds and then the walker noted the last ID, the walk read
/// the leader's table after the thread joined and before it execed, and
/// the thread execed before the walk ended. A walk that counts the
/// process's threads counted them after the walker noted the last ID and
/// before the thread joined.
fn premises(rounds: &Rounds) {
    let reads = &rounds.walked.reads;
    let at = |read: &str| reads.iter().position(|seen| *seen == read);
    let noted = |until: usize| {
        reads[..until]
            .iter()
            .filter(|read| **read == "last")
            .count()
    };
    assert_eq!(
        rounds.walked.step,
        Step::Execed,
        "premise: the thread joined and execed during the walk"
    );
    assert_eq!(
        reads.first(),
        Some(&"last"),
        "premise: the rounds noted the last ID before any read of the process"
    );
    let before = at("table before the exec")
        .expect("premise: the walk read the leader's table between the join and the exec");
    assert!(
        noted(before) >= 2 && at("table after the exec").is_none_or(|after| before < after),
        "premise: the walker noted the last ID, then read the leader's table, before the exec: \
         {reads:?}"
    );
    if let Some(count) = at("count") {
        assert!(
            noted(count) >= 2 && count < before,
            "premise: the walker counted the threads after it noted the last ID and before it \
             read the leader's table: {reads:?}"
        );
    }
}

/// The host gives the thread its ID as the thread joins, after the walker
/// noted the last ID. The recheck reads the table under the process's ID
/// again, and the rounds settle with the device reported.
#[test]
fn rounds_report_the_device_when_the_id_is_given_as_the_thread_joins() {
    let rounds = Joins::rounds(false);
    premises(&rounds);
    assert!(rounds.settled, "the rounds settled");
    assert!(
        rounds.walked.reads.contains(&"table after the exec"),
        "the recheck read the table under the process's ID again: {:?}",
        rounds.walked.reads
    );
    assert_eq!(rounds.walked.answer, Some(vec![DEVICE, FILE]));
}

/// Some task of the process holds the device at every instant, so the
/// rounds of `Host::opened` fail or report the device. The
/// host gave the thread its ID before the walker noted the last ID, and
/// counted the thread only after the walker counted the process's threads.
#[test]
fn rounds_report_the_device_when_the_id_was_given_before_the_walk_noted_the_last_id() {
    let rounds = Joins::rounds(true);
    premises(&rounds);
    assert!(
        (rounds.walked.answer.as_ref()).is_none_or(|found| found.contains(&DEVICE)),
        "after {} rounds (settled: {}) the walk answered {:?} without the device the process \
         held throughout; its reads: {:?}",
        rounds.rounds,
        rounds.settled,
        rounds.walked.answer,
        rounds.walked.reads
    );
}
