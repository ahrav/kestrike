//! A walk whose first stat of a process's `task` directory is refused, and
//! whose process then loses a thread to an exec.
//!
//! `Walker::stat_tasks` stats a process's `task` directory before the read
//! of its leader's table, and the later listing of that directory makes a
//! stat of its own. When the first stat fails and the second succeeds, the
//! walk must not answer as for a process that had no other thread before
//! the read of its leader's table.
//!
//! The documentation of `Walker::recheck` says the walk reads the table
//! under the process's ID again unless its witness thread remains.
//! `Host::opened` returns `None` when a table cannot be read for a reason
//! other than its process vanishing. The test accepts either outcome and
//! refuses the third: an answer that lacks the device the process held
//! throughout. A further test asserts that the refused stat fails the
//! walk.
//!
//! A process the host releases during that first stat did vanish: procfs
//! answers `ESRCH` for the stat and `ENOENT` for the process's directory
//! from then on, and the walk skips the process.

use std::ffi::{CStr, CString};
use std::io;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::{Facts, Node, Os, Queue, Status, TASK_LINKS, Unanswered, Walker, answer};

/// Above every ID the kernel assigns, so the process is not the test's own.
const PID: u32 = 1 << 23;
const TID: u32 = PID + 1;
/// The clock tick the walk began in; both threads started in earlier ones.
const BEGUN: u64 = 1_000;
const LEADER_STARTED: u64 = 800;
const THREAD_STARTED: u64 = 900;
/// The minor of the device the leader's table holds.
const LEADERS: u32 = 1;
/// The minor of the device the thread's private table holds.
const THREADS: u32 = 7;

fn device(minor: u32) -> Node {
    Node::Device {
        block: true,
        major: 259,
        minor,
    }
}

fn enoent() -> io::Error {
    io::Error::from_raw_os_error(libc::ENOENT)
}

/// One process whose leader and one other thread, both started before the
/// walk, each use a table of one device. The thread execs when the walk
/// stats the process's `task` directory for the second time, which the walk
/// does once every read of the leader's table has ended: from then the
/// process's ID names the thread's table, the process has one thread, and
/// the thread's former ID names nothing. The host starts no task. With
/// `refuses` set, the first stat of the `task` directory, the one
/// `Walker::stat_tasks` makes, fails with `ENOMEM`.
struct Execs {
    refuses: bool,
    /// Stats of the process's `task` directory so far.
    counted: AtomicUsize,
    /// Whether the first of those stats was refused.
    refused: AtomicBool,
    execed: AtomicBool,
}

/// What one walk of [`Execs`] did.
struct Walked {
    answer: Option<Vec<Node>>,
    /// The cause of a walk that has no answer.
    unanswered: Option<Unanswered>,
    listed: bool,
    refused: bool,
    execed: bool,
    counted: usize,
}

impl Execs {
    fn minors(&self, path: &str) -> Option<Vec<u32>> {
        let execed = self.execed.load(Ordering::Acquire);
        if path == format!("{PID}/fd") {
            Some(vec![if execed { THREADS } else { LEADERS }])
        } else if path == format!("{PID}/task/{TID}/fd") && !execed {
            Some(vec![THREADS])
        } else {
            None
        }
    }

    #[unit_fixture]
    /// Lists the process table and walks it with one walker, as one round
    /// of `Host::opened` does, on a kernel that reports table sizes and
    /// resolves `kcmp`.
    fn walk(refuses: bool) -> Walked {
        let tasks = Self {
            refuses,
            counted: AtomicUsize::new(0),
            refused: AtomicBool::new(false),
            execed: AtomicBool::new(false),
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
        let answer = answer(found, listed);
        Walked {
            unanswered: answer.as_ref().err().copied(),
            answer: answer.ok(),
            listed: listed.is_ok(),
            refused: tasks.refused.load(Ordering::Acquire),
            execed: tasks.execed.load(Ordering::Acquire),
            counted: tasks.counted.load(Ordering::Acquire),
        }
    }
}

impl Os for Execs {
    type Table = String;

    fn status(&self, path: &CStr) -> io::Result<Status> {
        let path = path.to_str().map_err(|_| enoent())?;
        if path == format!("{PID}/task") {
            let earlier = self.counted.fetch_add(1, Ordering::AcqRel);
            if earlier == 0 {
                if self.refuses {
                    self.refused.store(true, Ordering::Release);
                    return Err(io::Error::from_raw_os_error(libc::ENOMEM));
                }
                // The leader and the thread.
                return Ok(Status {
                    size: 0,
                    links: TASK_LINKS + 2,
                });
            }
            self.execed.store(true, Ordering::Release);
            // The thread that execed, under the process's ID.
            return Ok(Status {
                size: 0,
                links: TASK_LINKS + 1,
            });
        }
        if path == PID.to_string() {
            // The process stays through the walk, so its directory is present.
            return Ok(Status { size: 0, links: 2 });
        }
        let minors = self.minors(path).ok_or_else(enoent)?;
        Ok(Status {
            size: libc::off_t::try_from(minors.len()).unwrap(),
            links: 2,
        })
    }

    fn open(&self, path: &CStr) -> io::Result<String> {
        let path = path.to_str().map_err(|_| enoent())?.to_owned();
        if self.minors(&path).is_none() && path != format!("{PID}/task") {
            return Err(enoent());
        }
        Ok(path)
    }

    fn entries(
        &self,
        table: &String,
        _records: &mut [u8],
        mut visit: impl FnMut(&CStr),
    ) -> io::Result<()> {
        let names: Vec<String> = if table.is_empty() {
            vec![PID.to_string()]
        } else if *table == format!("{PID}/task") {
            if self.execed.load(Ordering::Acquire) {
                vec![PID.to_string()]
            } else {
                vec![PID.to_string(), TID.to_string()]
            }
        } else {
            let count = self.minors(table).ok_or_else(enoent)?.len();
            (0..count).map(|fd| fd.to_string()).collect()
        };
        for name in names {
            visit(&CString::new(name).unwrap());
        }
        Ok(())
    }

    fn node(&self, table: &String, name: &CStr) -> io::Result<Option<Node>> {
        let fd = name.to_str().unwrap().parse::<usize>().unwrap();
        let minors = self.minors(table).ok_or_else(enoent)?;
        minors
            .get(fd)
            .map(|minor| Some(device(*minor)))
            .ok_or_else(enoent)
    }

    /// The thread uses a table of its own until it execs.
    fn shares_leader_table(&self, _pid: u32, _tid: u32) -> bool {
        false
    }

    fn started(&self, _pid: u32, tid: u32) -> Option<u64> {
        if tid == PID {
            Some(LEADER_STARTED)
        } else {
            (!self.execed.load(Ordering::Acquire)).then_some(THREAD_STARTED)
        }
    }

    /// The host starts no task during the walk.
    fn last_task(&self) -> Option<u32> {
        Some(0)
    }
}

const RULE: &str = "the walk reads the table under the process's ID again unless its witness \
     thread remains; or the walk returns None when a table cannot be read for a reason other \
     than its process vanishing";

/// The sibling without the fault: the first stat of the `task` directory
/// counts two threads, the thread execs before the walk lists the threads,
/// and the recheck reads the table the exec left under the process's ID.
#[test]
fn a_thread_that_execs_before_the_thread_listing_is_read_under_the_process_s_id() {
    let walked = Execs::walk(false);
    assert!(walked.listed, "premise: the process table was listed");
    assert!(!walked.refused, "premise: no stat was refused");
    assert!(walked.execed, "premise: the thread execed");
    assert_eq!(
        walked.answer,
        Some(vec![device(LEADERS), device(THREADS)]),
        "{RULE}"
    );
}

/// The same steps with the first stat of the `task` directory refused with
/// `ENOMEM`. The process had another thread before the read of its
/// leader's table, so the walk owes the reread of the table under the
/// process's ID, or the failure of the walk for the directory it could not
/// read. It may not answer without the device the thread held before the
/// exec and the process holds after it.
#[test]
fn a_refused_stat_of_the_task_directory_does_not_hide_a_thread_that_execs() {
    let walked = Execs::walk(true);
    assert!(walked.listed, "premise: the process table was listed");
    assert!(
        walked.refused,
        "premise: the first stat of the task directory was refused"
    );
    assert!(walked.execed, "premise: the thread execed");
    assert!(
        walked.counted >= 2,
        "premise: the walk stat-ed the task directory again"
    );
    let hidden = walked
        .answer
        .as_ref()
        .is_some_and(|found| !found.contains(&device(THREADS)));
    assert!(
        !hidden,
        "{RULE}; the walk answered {:?} without the device of the thread that execed",
        walked.answer
    );
}

/// The refused stat itself fails the walk, whatever the recheck reads
/// afterward: the process is present, so the refusal is no vanished
/// process, and the walk answers only when it could stat the `task`
/// directory of every process present.
#[test]
fn a_refused_stat_of_the_task_directory_of_a_present_process_fails_the_walk() {
    let walked = Execs::walk(true);
    assert!(walked.listed, "premise: the process table was listed");
    assert!(
        walked.refused,
        "premise: the first stat of the task directory was refused"
    );
    assert_eq!(
        walked.answer, None,
        "a stat of a present process's task directory that fails with ENOMEM fails the walk"
    );
    assert_eq!(
        walked.unanswered,
        Some(Unanswered::Unread),
        "the refused stat is a failed read"
    );
}

/// One process the host releases while the walk stats its `task`
/// directory: that stat answers `ESRCH`, as procfs does for a path under
/// the directory of a process released during the lookup, and every path
/// of the process answers `ENOENT` from then on. The host starts no task.
struct Reaped {
    /// Stats of the process's `task` directory so far.
    counted: AtomicUsize,
}

impl Os for Reaped {
    type Table = String;

    fn status(&self, path: &CStr) -> io::Result<Status> {
        let first = path
            .to_str()
            .is_ok_and(|path| path == format!("{PID}/task"))
            && self.counted.fetch_add(1, Ordering::AcqRel) == 0;
        Err(if first {
            io::Error::from_raw_os_error(libc::ESRCH)
        } else {
            enoent()
        })
    }

    fn open(&self, _path: &CStr) -> io::Result<String> {
        Err(enoent())
    }

    /// The process table still lists the process.
    fn entries(
        &self,
        _table: &String,
        _records: &mut [u8],
        mut visit: impl FnMut(&CStr),
    ) -> io::Result<()> {
        visit(&CString::new(PID.to_string()).unwrap());
        Ok(())
    }

    fn node(&self, _table: &String, _name: &CStr) -> io::Result<Option<Node>> {
        Err(enoent())
    }

    fn shares_leader_table(&self, _pid: u32, _tid: u32) -> bool {
        false
    }

    /// The listing read the leader's start tick while the process was
    /// present.
    fn started(&self, _pid: u32, tid: u32) -> Option<u64> {
        (tid == PID).then_some(LEADER_STARTED)
    }

    /// The host starts no task during the walk.
    fn last_task(&self) -> Option<u32> {
        Some(0)
    }
}

/// A process released during the stat of its `task` directory vanished
/// during the walk, whatever error that stat answered: the walk skips it
/// and answers with the devices of the other processes, here none.
#[test]
fn a_process_released_during_the_stat_of_its_task_directory_is_skipped() {
    let tasks = Reaped {
        counted: AtomicUsize::new(0),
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
    assert!(listed.is_ok(), "premise: the process table was listed");
    assert!(
        tasks.counted.load(Ordering::Acquire) >= 1,
        "premise: the walk stat-ed the task directory"
    );
    assert_eq!(
        answer(found, listed).ok(),
        Some(Vec::new()),
        "a process that vanishes during the walk is skipped"
    );
}
