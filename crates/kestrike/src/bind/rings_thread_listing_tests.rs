//! The ring pass reads the table of each thread of a process as a listing of
//! the process's `task` directory names it, in each of its two runs
//! (`Reader::process`). The kernel resumes a `task` listing by count once
//! the thread it stood on has exited, so a listing during which threads
//! exit passes over a thread that stays (bind/walk.rs, `Walker::tids`).
//! These cases put a thread that holds a ring in a private table behind
//! such a listing in both runs: the real `task` directory of this process,
//! real threads and real rings, with the exits timed from the pass's own
//! `matches` calls.
//!
//! One case starts as many threads as exit in each timed gap, so the
//! listing names as many tasks as the directory's link count reports and
//! still lacks the thread that stays. The case without exits requires the
//! pass to answer.
//!
//! A pass may fail in place of an answer, as it does when the listings of
//! a `task` directory hold no exact pair, and the cases accept runs that
//! fail while threads exit beside them. One case makes the runs fail that
//! way: a process without an exact pair enters the fixture's process table
//! behind the last timed exits.
//!
//! Each case runs in a fresh child process that starts about 2,050 threads.
//! The cases hold [`ONE_CHILD`], so one such child lives at a time.
//!
//! One more case stands here beside the helpers that make a real ring. It
//! reads the record the kernel prints for a ring of its process at two
//! sizes of its table, for the record's length against a ceiling of its
//! slots, in a one-case child of its own, which starts none of those threads.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::Kernel;
use crate::bind::fixture::{Fixture, TRACER};
use crate::bind::identity::{IdentityError, ring_label};
use crate::bind::reading_label_tests::printed;
use crate::bind::walk::Unanswered;
use crate::exact_child;

/// Bounds a case's fresh child, which starts as many threads as two
/// [`READDIR_BUFFER`] calls list: about 2,050 where a thread ID has five to
/// twelve digits.
const CHILD_DEADLINE: Duration = Duration::from_secs(180);
/// Held by each case from its start to its end. libtest runs the cases on
/// threads of one process, and each case waits there for its child, so
/// without the lock a child of every case lives at once and their threads
/// count together against the host's limits. A case that panics poisons
/// the lock, and the next case takes it all the same. A child runs its one
/// case alone and finds the lock free. [`CHILD_DEADLINE`] starts once the
/// child has spawned, which is behind the lock's grant.
static ONE_CHILD: Mutex<()> = Mutex::new(());
/// The bytes one `getdents64` call of `fs::read_dir` asks for: glibc's
/// directory buffer for a directory whose block size is below it.
const READDIR_BUFFER: usize = 32 * 1024;
/// The registered file of the ring the staying thread holds.
const HELD: &str = "listing-held";
/// The registered file of a ring in the listing's first batch.
const FIRST: &str = "listing-first-batch";
/// The registered file of a ring in the listing's second batch.
const SECOND: &str = "listing-second-batch";
/// The ID of the fixture's process whose `task` directory gives no exact
/// pair of listings. Linux keeps every task's ID below it
/// (`PID_MAX_LIMIT`), so this ID and the two above it, which that
/// directory names, are free of tasks: each differs from this process's
/// ID, and `kcmp` fails on each.
const UNPAIRED: u32 = 1 << 22;

const SYS_IO_URING_SETUP: libc::c_long = 425;
const SYS_IO_URING_REGISTER: libc::c_long = 427;
const IORING_REGISTER_FILES: libc::c_uint = 2;
const IORING_UNREGISTER_FILES: libc::c_uint = 3;

/// A thread of this process that stays until released.
struct Staying {
    tid: u32,
    release: mpsc::Sender<()>,
    thread: thread::JoinHandle<()>,
}

/// A ring of this process with no file registered.
pub(super) fn ring() -> OwnedFd {
    crate::exact_child::child_only();
    let mut params = [0u64; 15];
    // SAFETY: `params` is writable for the 120 bytes of `io_uring_params`.
    let ring = unsafe { libc::syscall(SYS_IO_URING_SETUP, 1 as libc::c_uint, params.as_mut_ptr()) };
    assert!(
        ring >= 0,
        "premise: io_uring_setup: {}",
        io::Error::last_os_error()
    );
    // SAFETY: a nonnegative result is a descriptor this thread now owns.
    unsafe { OwnedFd::from_raw_fd(libc::c_int::try_from(ring).unwrap()) }
}

/// Registers `files` with `ring` as its table of registered files, a slot
/// each in their order.
pub(super) fn register(ring: &OwnedFd, files: &[&File]) {
    crate::exact_child::child_only();
    let files: Vec<_> = files.iter().map(|file| file.as_raw_fd()).collect();
    let slots = libc::c_uint::try_from(files.len()).unwrap();
    // SAFETY: `files` holds the descriptors the count names.
    let registered = unsafe {
        libc::syscall(
            SYS_IO_URING_REGISTER,
            ring.as_raw_fd(),
            IORING_REGISTER_FILES,
            files.as_ptr(),
            slots,
        )
    };
    assert_eq!(
        registered,
        0,
        "premise: register: {}",
        io::Error::last_os_error()
    );
}

/// Takes from `ring` its table of registered files, so that the ring can
/// register another.
pub(super) fn unregister(ring: &OwnedFd) {
    crate::exact_child::child_only();
    // SAFETY: the call reads no memory: its argument is null and its count 0.
    let unregistered = unsafe {
        libc::syscall(
            SYS_IO_URING_REGISTER,
            ring.as_raw_fd(),
            IORING_UNREGISTER_FILES,
            std::ptr::null::<libc::c_void>(),
            0 as libc::c_uint,
        )
    };
    assert_eq!(
        unregistered,
        0,
        "premise: unregister: {}",
        io::Error::last_os_error()
    );
}

/// A ring with the file at `path` registered, and that file.
fn ring_holding(path: &Path) -> (OwnedFd, File) {
    crate::exact_child::child_only();
    let file = File::create(path).unwrap();
    let holding = ring();
    register(&holding, &[&file]);
    (holding, file)
}

/// Starts a thread that stays until released. With `registered`, it takes a
/// descriptor table of its own and holds there a ring with the file of that
/// name, under `dir`, registered.
fn staying(registered: Option<&'static str>, dir: &Path) -> Staying {
    crate::exact_child::child_only();
    let (release, released) = mpsc::channel::<()>();
    let (started, start) = mpsc::channel();
    let dir = dir.to_owned();
    let thread = thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(move || {
            let ring = registered.map(|name| {
                // SAFETY: `unshare` takes no memory arguments.
                let unshared = unsafe { libc::unshare(libc::CLONE_FILES) };
                assert_eq!(unshared, 0, "premise: unshare");
                ring_holding(&dir.join(name))
            });
            // SAFETY: `gettid` takes no arguments.
            started
                .send(u32::try_from(unsafe { libc::gettid() }).unwrap())
                .unwrap();
            let _ = released.recv();
            drop(ring);
        })
        .expect("premise: the host starts the thread");
    let tid = start.recv().expect("premise: the thread holds its ring");
    Staying {
        tid,
        release,
        thread,
    }
}

/// Ends `threads` and returns once the host lists none of them.
fn end(threads: Vec<Staying>) {
    let mut tids = Vec::new();
    for Staying {
        tid,
        release,
        thread,
    } in threads
    {
        drop(release);
        thread.join().unwrap();
        tids.push(tid);
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    for tid in tids {
        while fs::symlink_metadata(format!("/proc/self/task/{tid}")).is_ok() {
            assert!(
                Instant::now() < deadline,
                "premise: thread {tid} leaves the listing"
            );
            thread::yield_now();
        }
    }
}

/// The thread IDs each `getdents64` call of one listing of this process's
/// `task` directory returns, with `buffer` bytes a call.
fn listing(buffer: usize) -> Vec<Vec<u32>> {
    let dir = File::open("/proc/self/task").unwrap();
    let mut records = vec![0u8; buffer];
    let mut calls = Vec::new();
    loop {
        // SAFETY: `records` is writable for its length.
        let filled = unsafe {
            libc::syscall(
                libc::SYS_getdents64,
                dir.as_raw_fd(),
                records.as_mut_ptr(),
                records.len(),
            )
        };
        let filled = usize::try_from(filled).expect("premise: the task directory lists");
        if filled == 0 {
            return calls;
        }
        let mut tids = Vec::new();
        let mut at = 0;
        while at < filled {
            let length = usize::from(u16::from_ne_bytes([records[at + 16], records[at + 17]]));
            let name = &records[at + 19..at + length];
            let name = &name[..name.iter().position(|byte| *byte == 0).unwrap()];
            tids.extend(
                std::str::from_utf8(name)
                    .ok()
                    .and_then(|name| name.parse::<u32>().ok()),
            );
            at += length;
        }
        calls.push(tids);
    }
}

/// Whether thread `tid`'s own table shows a ring whose `fdinfo` lists `name`.
fn shows(tid: u32, name: &str) -> bool {
    let task = PathBuf::from(format!("/proc/self/task/{tid}"));
    fs::read_dir(task.join("fd")).unwrap().any(|fd| {
        let fd = fd.unwrap();
        fs::read_link(fd.path()).is_ok_and(|link| link.as_os_str() == "anon_inode:[io_uring]")
            && fs::read_to_string(task.join("fdinfo").join(fd.file_name()))
                .is_ok_and(|info| info.lines().any(|line| line.trim_end().ends_with(name)))
    })
}

/// Enters in `fixture`'s process table a process whose `task` directory
/// gives no exact pair of listings: its link count reports two tasks, the
/// leader and one more, and every listing names a third beside them
/// through a link. A run of the ring pass that lists the process fails for
/// want of an exact pair.
pub(in crate::bind) fn unpaired(fixture: &Fixture) {
    fixture.process(UNPAIRED);
    let task = fixture.host.proc.join(format!("{UNPAIRED}/task"));
    symlink(UNPAIRED.to_string(), task.join((UNPAIRED + 1).to_string())).unwrap();
    fs::create_dir(task.join((UNPAIRED + 2).to_string())).unwrap();
}

/// Makes the runs of a ring pass (`Host::ring_runs`) over this process
/// alone, through its real `task` directory, while a thread that started
/// before the runs and stays to their end holds a ring with [`HELD`]
/// registered in a table of its own. With `exits` set, threads the listing
/// has already named exit while it stands between two `getdents64` calls,
/// in each of the two runs. With `starts` set as well, as many threads
/// start in the same gap as exited there, and stay. With `fails` set as
/// well, the process [`unpaired`] makes enters the fixture's process table
/// in the second run's gap, behind the exits: that run reads this process
/// to its end, and its next round lists the new process and fails. Returns
/// the runs' answer and whether the staying thread's table showed the ring
/// before and after the runs.
///
/// A whole pass follows its runs with a closing pass, which lists the
/// `task` directory once more after the timed exits and would report the
/// ring whatever the runs read. The cases therefore judge the runs alone.
fn pass_beside(exits: bool, starts: bool, fails: bool) -> (Option<Vec<String>>, bool) {
    let fixture = Fixture::new(4096);
    let pid = std::process::id();
    fixture.file(
        "proc/self/status",
        &format!("Name:\ttest\nNStgid:\t{pid}\n{TRACER}"),
    );
    let files = fixture.root.join("listing-files");
    fs::create_dir_all(&files).unwrap();
    // A record's size follows the digits of its thread ID, so each batch
    // is filled by the listing itself: threads start until the newest no
    // longer fits the call that holds the batch. A later thread has a
    // higher ID and no shorter a record, so it does not fit that call
    // either.
    let mut batch_one = vec![staying(Some(FIRST), &files)];
    while listing(READDIR_BUFFER).len() < 2 {
        batch_one.push(staying(None, &files));
    }
    end(vec![batch_one.pop().unwrap()]);
    let trigger = staying(Some(SECOND), &files);
    let mut exit_first = Vec::new();
    while listing(READDIR_BUFFER).len() < 3 {
        exit_first.push(staying(None, &files));
    }
    let saved = exit_first.last().unwrap().tid;
    let holder = staying(Some(HELD), &files);
    // The premise: the listing `fs::read_dir` makes ends its first call
    // after the first batch and before the second ring's thread, and its
    // second call before the thread that precedes the holder.
    let calls = listing(READDIR_BUFFER);
    let layout = (
        calls.len(),
        calls[0].last().copied(),
        calls[1].first().copied(),
        calls[2].clone(),
    );
    assert_eq!(
        layout,
        (
            3,
            batch_one.last().map(|last| last.tid),
            Some(trigger.tid),
            vec![saved, holder.tid]
        ),
        "premise: the listing's calls end where the case plans"
    );
    assert!(
        batch_one.len() >= 2 && exit_first.len() >= 2,
        "premise: each batch holds a thread to end beside its ring's thread"
    );
    let exit_second = vec![batch_one.pop().unwrap(), trigger];
    let (exit_first, exit_second) = (Mutex::new(exit_first), Mutex::new(exit_second));
    let started = Mutex::new(Vec::new());
    // Ends the threads of `batch` and, with `starts`, starts as many.
    let replace = |batch: &Mutex<Vec<Staying>>| {
        let batch = std::mem::take(&mut *batch.lock().unwrap());
        let ended = batch.len();
        end(batch);
        if starts {
            let threads = (0..ended).map(|_| staying(None, &files));
            started.lock().unwrap().extend(threads);
        }
    };
    symlink(
        format!("/proc/{pid}"),
        fixture.host.proc.join(pid.to_string()),
    )
    .unwrap();
    let before = shows(holder.tid, HELD);
    let step = AtomicU32::new(0);
    let advance = |from: u32| {
        step.compare_exchange(from, from + 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    };
    let matches = |name: &str| {
        // Run one: the listing's second call has returned, and its third
        // has not begun. Run two: the first has returned, and the second
        // has not begun.
        if exits && name == SECOND && advance(0) {
            replace(&exit_first);
        }
        if exits && name == FIRST && advance(1) {
            replace(&exit_second);
            if fails {
                unpaired(&fixture);
            }
        }
        name == HELD
    };
    let kernel = Kernel::read(&fixture.host.proc);
    let mut names = BTreeSet::new();
    let reported = (fixture.host)
        .ring_runs(kernel, &matches, &mut names)
        .map(|()| names.into_iter().collect::<Vec<String>>());
    let after = shows(holder.tid, HELD);
    assert_eq!(
        step.load(Ordering::Acquire),
        if exits { 2 } else { 0 },
        "premise: the runs read both rings beside the listing, in order"
    );
    end(batch_one);
    end(exit_first.into_inner().unwrap());
    end(exit_second.into_inner().unwrap());
    let started = started.into_inner().unwrap();
    assert_eq!(
        started.is_empty(),
        !(exits && starts),
        "premise: a thread started for each that exited beside the listing"
    );
    end(started);
    end(vec![holder]);
    assert_eq!(
        fixture.host.proc.join(UNPAIRED.to_string()).exists(),
        fails,
        "premise: the process without an exact pair enters the table only where the runs are to fail"
    );
    if fails {
        assert_eq!(
            reported,
            Err(Unanswered::Threads),
            "premise: the runs fail on the process without an exact pair"
        );
    }
    (reported.ok(), before && after)
}

/// The judgment the cases share: the thread held its ring through the runs,
/// and the runs either failed or reported the ring's registered file. Runs
/// that no thread starts or exits beside have no reason to fail, so they
/// must answer. Beside exits a failure is accepted, since the pass may fail
/// there for want of an exact pair of listings.
fn judge(exits: bool, starts: bool, fails: bool) {
    let (reported, held) = pass_beside(exits, starts, fails);
    assert!(
        held,
        "premise: the thread's own table shows its ring before and after the runs"
    );
    assert!(
        exits || reported.is_some(),
        "no thread started or exited beside the runs of the ring pass, and they failed"
    );
    assert!(
        reported
            .as_ref()
            .is_none_or(|names| names.iter().any(|name| name == HELD)),
        "a thread held a ring with {HELD} registered, in a table of its own, from before \
         the runs of the ring pass to after them, and the runs answered {reported:?} without it"
    );
}

#[test]
fn a_ring_in_a_staying_thread_s_table_is_reported_while_listed_threads_exit() {
    let _one = ONE_CHILD.lock().unwrap_or_else(PoisonError::into_inner);
    exact_child::run(
        "bind::rings::thread_listing_tests::a_ring_in_a_staying_thread_s_table_is_reported_while_listed_threads_exit",
        CHILD_DEADLINE,
        || judge(true, false, false),
    );
}

#[test]
fn a_ring_in_a_staying_thread_s_table_is_reported_while_as_many_threads_start_as_exit() {
    let _one = ONE_CHILD.lock().unwrap_or_else(PoisonError::into_inner);
    exact_child::run(
        "bind::rings::thread_listing_tests::a_ring_in_a_staying_thread_s_table_is_reported_while_as_many_threads_start_as_exit",
        CHILD_DEADLINE,
        || judge(true, true, false),
    );
}

#[test]
fn a_ring_in_a_staying_thread_s_table_is_reported_while_no_thread_exits() {
    let _one = ONE_CHILD.lock().unwrap_or_else(PoisonError::into_inner);
    exact_child::run(
        "bind::rings::thread_listing_tests::a_ring_in_a_staying_thread_s_table_is_reported_while_no_thread_exits",
        CHILD_DEADLINE,
        || judge(false, false, false),
    );
}

#[test]
fn a_pass_that_fails_while_threads_exit_beside_it_is_accepted() {
    let _one = ONE_CHILD.lock().unwrap_or_else(PoisonError::into_inner);
    exact_child::run(
        "bind::rings::thread_listing_tests::a_pass_that_fails_while_threads_exit_beside_it_is_accepted",
        CHILD_DEADLINE,
        || judge(true, false, true),
    );
}

/// A process whose `task` directory gives no exact pair of listings fails
/// the ring pass at its bound on those listings, and the in-use check,
/// whose first reading of the processes is a ring pass, refuses with that
/// cause under the rings' threads label. The process is the fixture's own
/// and holds no thread of this one, so the case starts none.
#[test]
fn a_process_whose_listings_hold_no_exact_pair_refuses_under_the_threads_label() {
    let fixture = Fixture::new(4096);
    assert_eq!(
        fixture.host.registered_through(|_| true, false),
        Ok(Vec::new()),
        "premise: the pass answers over the fixture's own table"
    );
    unpaired(&fixture);
    let refused = fixture.host.registered_through(|_| true, false);
    assert_eq!(refused, Err(Unanswered::Threads));
    assert_eq!(
        refused.map_err(|cause| printed(ring_label(cause))),
        Err("kestrike-bind: identity: unverifiable what=rings-threads".to_owned())
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("rings-threads"))
    );
}

/// The slots of the two tables the case of the kernel's record registers
/// with one ring, one after the other. The kernel refuses a table of more
/// slots than the caller may hold open files, 1,024 on a host that sets
/// no limit of its own.
const TABLES: [usize; 2] = [8, 1000];
/// Bounds the fresh child of the case of the kernel's record, which
/// registers two tables with one ring and reads the record of each.
const RECORD_DEADLINE: Duration = Duration::from_secs(60);
/// The readings the case of the kernel's record makes of one table's
/// record while a reading shows no slot's line, and the pause between two
/// of them.
const RECORD_READS: usize = 8;
const RECORD_PAUSE: Duration = Duration::from_millis(1);

/// The kernel renders a ring's record into a buffer of its own, which the
/// reader's bound does not cover and which grows with the ring's table.
/// The record's length follows the table's slots: a slot's line is the
/// slot's number in at least five places, a colon and a blank, the file's
/// name or, from Linux 6.14, its path, with four bytes for each blank,
/// tab, line feed and backslash of it, and a line feed, and the rest of a
/// ring at rest is under a page. The kernel hands the record over from
/// one buffer, the first of one page, two, four and so on that the record
/// fits in with a byte to spare, so that buffer is at most twice the
/// record's length where the record is longer than a page, and at most
/// twice the ceiling.
///
/// The ring here is a real ring of this process with one file in each
/// slot of its table, at two sizes of the table. One read with room for
/// twice the ceiling returns the whole record, as a read from one buffer
/// does, and the record holds a line for each slot. A kernel that printed
/// more for a slot than the ceiling counts would fail the case. No read
/// shows the kernel's buffer: the case computes its size from the
/// record's length by the rule above, which is read in the kernel's
/// source, and a kernel that sized its buffer by another rule would pass.
/// The case runs in a child of its own, where the helpers of a real ring
/// may run.
#[test]
fn the_kernel_s_record_of_a_real_ring_stays_under_a_ceiling_of_its_slots() {
    exact_child::run(
        "bind::rings::thread_listing_tests::the_kernel_s_record_of_a_real_ring_stays_under_a_ceiling_of_its_slots",
        RECORD_DEADLINE,
        the_kernel_s_record_stays_under_a_ceiling_of_its_slots,
    );
}

fn the_kernel_s_record_stays_under_a_ceiling_of_its_slots() {
    let fixture = Fixture::new(4096);
    let path = fixture.root.join("registered");
    let file = File::create(&path).unwrap();
    // The kernel prints the path it resolved, whatever links the fixture's
    // own path passes.
    let path = fs::canonicalize(&path).unwrap();
    let held = ring();
    let info = format!("/proc/self/fdinfo/{}", held.as_raw_fd());
    // SAFETY: `sysconf` takes a name alone.
    let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap();
    // The path as the kernel prints it from Linux 6.14: four bytes for a
    // byte it escapes and one for any other.
    let escaped = |byte: &u8| b" \t\n\\".contains(byte);
    let printed: usize = (path.as_os_str().as_encoded_bytes().iter())
        .map(|byte| if escaped(byte) { 4 } else { 1 })
        .sum();
    // A slot's line: blanks, the slot's number, a colon and a blank.
    let slot = |line: &&[u8]| {
        let number = line.trim_ascii_start();
        let digits = number
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        digits > 0 && number[digits..].starts_with(b": ")
    };
    let shown = |text: &[u8]| text.split(|byte| *byte == b'\n').any(|line| slot(&line));
    let mut lengths = Vec::new();
    for slots in TABLES {
        register(&held, &vec![&file; slots]);
        let line = 5.max(slots.to_string().len()) + 2 + printed + 1;
        let ceiling = page + slots * line;
        let mut whole = vec![0u8; 2 * ceiling];
        // The kernel prints a ring's slots only where it takes the ring's
        // lock without a wait, so a reading made while another reader of
        // the ring holds the lock, as a scan of the host's rings does,
        // shows no slot's line. The two readings are made again, behind a
        // pause, while either shows none.
        let mut readings = 0;
        let (read, record) = loop {
            let read = io::Read::read(&mut File::open(&info).unwrap(), &mut whole).unwrap();
            let record = fs::read(&info).unwrap();
            readings += 1;
            if readings == RECORD_READS || (shown(&whole[..read]) && shown(&record)) {
                break (read, record);
            }
            thread::sleep(RECORD_PAUSE);
        };
        unregister(&held);
        assert_eq!(
            &whole[..read],
            record,
            "premise: one read returned the record of {slots} slots whole"
        );
        let listed: Vec<&[u8]> = record.split(|byte| *byte == b'\n').filter(slot).collect();
        assert_eq!(
            listed.len(),
            slots,
            "premise: the record holds a line for each slot of the table"
        );
        let longest = listed.iter().map(|line| line.len() + 1).max().unwrap();
        let unslotted = read - listed.iter().map(|line| line.len() + 1).sum::<usize>();
        // No read shows the kernel's buffer. Its size here is computed
        // from the record's length by the rule the case's comment gives,
        // so the last assertion's half on it follows from the ceiling of
        // the record and holds no kernel to that rule.
        let mut buffer = page;
        while buffer <= read {
            buffer *= 2;
        }
        println!(
            "the kernel's record of a ring of {slots} slots: {read} bytes, {unslotted} outside \
             the slots' lines and at most {longest} a line, under a ceiling of {ceiling}; the \
             kernel's buffer for it holds {buffer} bytes, under {}",
            2 * ceiling
        );
        assert!(
            longest <= line && unslotted <= page,
            "the record of {slots} slots holds a line of {longest} bytes, against {line}, and \
             {unslotted} bytes outside its slots' lines, against a page of {page}"
        );
        assert!(read <= ceiling && buffer <= 2 * ceiling);
        lengths.push(read);
    }
    assert!(
        lengths[0] + (TABLES[1] - TABLES[0]) <= lengths[1],
        "premise: the record grows with the table's slots: {lengths:?}"
    );
}
