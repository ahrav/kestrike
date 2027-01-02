//! The closing passes of the ring pass: what ends a ring pass once its
//! rounds have ended, and what fails it there.
//!
//! A ring pass ends its rounds as a walk does, under `walk::closed`: it
//! counts the tasks the host has entered, makes a closing pass over every
//! table, waits `ENTRY` and counts again, until two counts on both sides
//! of a pass are equal. `entering_ring_tests` holds the histories in which
//! a closing pass reads a ring that the rounds could not; the tests here
//! judge what else the ring pass takes from the guard: the count it cannot
//! read, the count that moves across every window, the wait by the clock,
//! a closing pass that fails, and the one thread a closing pass runs on.
//!
//! Two tests script the host at the pass's own reads, with the player of
//! `entering_task_tests`: the leader `stat` of the one listed process is a
//! FIFO, which each round's listing of the process table reads once, so
//! the change a test makes at the fourth read stands behind the last
//! listing of the rounds and ahead of the first closing pass.
//!
//! Two tests count what a closing pass holds for its listings, over
//! fixture tables planted with processes, threads, descriptors and rings.
//! The byte counts are those of the test allocator on the calling thread,
//! which makes a closing pass alone, taken from before the pass, so the
//! fixture's own text stands outside them.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::entering_task_tests::{HOLDER, Step, played};
use super::fixture::{Fixture, hold_ring, ring_info};
use super::host::CHUNK;
use super::identity::ring_label;
use super::reading_label_tests::printed;
use super::rings::{CARRY, Kernel, Release, SCRATCH};
use super::tool_tests::refuse;
use super::walk::{CLOSINGS, ENTRY, PLANTED_ENTRY, RECORDS, Unanswered, closed};
use crate::exact_child;
use crate::instrument::{live_bytes, peak_bytes, reset_peak};

/// Listings of the process table the rounds of one ring pass make over a
/// table of one process: two runs of two rounds, the second of which lists
/// no new process.
const ROUND_LISTINGS: usize = 4;

/// Bounds the fresh child of the thread-count case, which makes one
/// closing pass and one round over a fixture, and that of the case of a
/// count that moves across every window, which makes 300 closing passes
/// over a table of one process with each wait answered at once.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// The answer of one ring pass over a table whose one process, [`HOLDER`],
/// holds a ring with `file` registered, where the host makes `change`
/// behind the last listing of the pass's rounds.
///
/// # Panics
///
/// When a premise fails: a pass over the unchanged table does not report
/// the ring's file, or the pass ended with a listing of its rounds unmade.
fn changed_behind_the_rounds(
    fixture: &Fixture,
    change: impl FnOnce() + Send,
) -> Result<Vec<String>, Unanswered> {
    hold_ring(fixture, &HOLDER.to_string(), 5, &ring_info(&["file"]));
    assert_eq!(
        fixture.host.registered(|_| true),
        Some(vec!["file".to_owned()]),
        "premise: the pass over the unchanged table answers"
    );
    let stat = (fixture.host.proc).join(format!("{HOLDER}/task/{HOLDER}/stat"));
    let started = fs::read_to_string(&stat).unwrap();
    let mut steps: Vec<Step<'_>> = (1..ROUND_LISTINGS)
        .map(|_| Step::at(&stat, &started, || ()))
        .collect();
    steps.push(Step::at(&stat, &started, change));
    let (answer, made) = played(steps, || {
        fixture
            .host
            .registered_through(Release::read(&fixture.host), |_| true, true)
    });
    assert_eq!(
        made, ROUND_LISTINGS,
        "premise: the rounds listed the process table four times, and the host made its \
         change behind the last of those listings"
    );
    answer
}

/// A closing pass reads every table again, and a table it cannot read
/// while its task is present may hold a ring. Here the `fd` entry of the
/// listed process turns into a file once the rounds have read it.
#[test]
fn a_table_that_turns_unreadable_behind_the_rounds_fails_the_ring_pass() {
    let fixture = Fixture::new(4096);
    let table = fixture.host.proc.join(format!("{HOLDER}/fd"));
    let answer = changed_behind_the_rounds(&fixture, || {
        fs::remove_dir_all(&table).unwrap();
        fs::write(&table, "").unwrap();
    });
    assert_eq!(
        answer,
        Err(Unanswered::Unread),
        "the pass answered over a table it could not read, or gave another cause"
    );
}

/// A closing pass that cannot list the process table has read no task the
/// host entered behind the rounds. Here the process table refuses a
/// listing once the rounds have ended, while each entry under it,
/// `stat` among them, still reads by its path.
#[test]
fn a_process_table_that_cannot_be_listed_behind_the_rounds_fails_the_ring_pass() {
    // The refusal below is a mode bit, which root reads through.
    // SAFETY: reads the effective user ID.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let fixture = Fixture::new(4096);
    let table = &fixture.host.proc;
    let mode = |mode| fs::set_permissions(table, fs::Permissions::from_mode(mode)).unwrap();
    let answer = changed_behind_the_rounds(&fixture, || mode(0o311));
    let refused = fs::read_dir(table).is_err();
    mode(0o755);
    assert!(refused, "premise: the process table refused a listing");
    assert_eq!(
        answer,
        Err(Unanswered::Unread),
        "the pass answered without a closing listing, or gave another cause"
    );
}

/// The ring pass ends only on two equal counts of the tasks the host has
/// entered. A process table whose `stat` cannot be read shows no count, so
/// the pass over it has no answer: it fails as a failed read, which the
/// check prints under the rings' unread label.
#[test]
fn a_ring_pass_over_a_process_table_that_shows_no_count_of_entered_tasks_has_no_answer() {
    let fixture = Fixture::new(4096);
    assert_eq!(
        fixture.host.registered(|_| true),
        Some(Vec::new()),
        "premise: the pass answers while the table shows the count"
    );
    fs::remove_file(fixture.host.proc.join("stat")).unwrap();
    assert_eq!(fixture.host.registered(|_| true), None);
    let refused = fixture
        .host
        .registered_through(Release::read(&fixture.host), |_| true, true);
    assert_eq!(refused, Err(Unanswered::Unread));
    assert_eq!(
        fixture
            .host
            .registered_through(Release::read(&fixture.host), |_| true, false),
        Ok(Vec::new()),
        "a pass without closing passes reads no count"
    );
    assert_eq!(
        refused.map_err(|cause| printed(ring_label(cause))),
        Err("kestrike-bind: identity: unverifiable what=rings-unread".to_owned())
    );
}

// The case runs in a fresh child of the test executable, so the filter
// that answers its sleeps stands over this case's thread alone.
#[test]
fn a_ring_pass_over_a_host_that_enters_a_task_in_every_window_refuses_as_moving() {
    exact_child::run(
        "bind::rings_closing_tests::a_ring_pass_over_a_host_that_enters_a_task_in_every_window_refuses_as_moving",
        CHILD_DEADLINE,
        a_ring_pass_spends_its_windows_while_the_host_enters_a_task_in_each,
    );
}

/// A ring pass over a host that enters a task in every window has no
/// answer: its own closing passes spend their windows, and the pass
/// returns that cause through `Host::registered_through`, which the check
/// prints under the rings' moving label. The predicate moves the
/// fixture's count of entered tasks at each of its calls, and every
/// closing pass calls it for the one ring's registered file, so the count
/// read behind a pass is never the count read ahead of it. A pass that
/// answered once its windows ran out on a moved count would report the
/// ring's file here, as the pass does over the same table while the count
/// stands.
///
/// A filter answers each sleep of the calling thread with success and runs
/// none, so the wait behind a closing pass returns at once and the windows
/// take no time by the clock.
fn a_ring_pass_spends_its_windows_while_the_host_enters_a_task_in_each() {
    refuse(libc::SYS_clock_nanosleep, 0);
    refuse(libc::SYS_nanosleep, 0);
    let fixture = Fixture::new(4096);
    fixture.file(&format!("proc/{PLANTED_ENTRY}"), "");
    hold_ring(&fixture, &HOLDER.to_string(), 5, &ring_info(&["file"]));
    assert_eq!(
        fixture
            .host
            .registered_through(Release::read(&fixture.host), |_| true, true),
        Ok(vec!["file".to_owned()]),
        "premise: the pass answers while the count of entered tasks stands"
    );
    let entered = AtomicU64::new(1);
    let entering = |_: &str| {
        let count = entered.fetch_add(1, Ordering::SeqCst) + 1;
        fixture.file("proc/stat", &format!("processes {count}\n"));
        true
    };
    let refused = fixture
        .host
        .registered_through(Release::read(&fixture.host), entering, true);
    assert_eq!(
        refused,
        Err(Unanswered::Moving),
        "the pass answered on a count that moved across every window, or gave another cause"
    );
    assert_eq!(
        refused.map_err(|cause| printed(ring_label(cause))),
        Err("kestrike-bind: identity: unverifiable what=rings-moving".to_owned())
    );
}

/// `Host::registered` waits [`ENTRY`] by the clock behind each closing
/// pass. The premise every ring pass relies on gives the host that span to
/// enter and count a task once it has copied a table for it, so a pass
/// that answered sooner could read its later count before the host had
/// counted a task copied during the pass. The fixture's process table
/// lists no process and its count stands, so the pass makes one closing
/// pass and one wait.
#[test]
fn a_ring_pass_over_a_quiet_host_answers_no_sooner_than_the_entry_wait() {
    let fixture = Fixture::new(4096);
    fixture.file(&format!("proc/{PLANTED_ENTRY}"), "");
    let began = Instant::now();
    let answer = fixture.host.registered(|_| true);
    let took = began.elapsed();
    assert_eq!(answer, Some(Vec::new()), "premise: the pass answers");
    assert!(took >= ENTRY, "the pass answered after {took:?}");
}

// The case runs in a fresh child of the test executable that runs only
// this case, so the threads the child holds are this case's own.
#[test]
fn a_closing_pass_of_the_ring_pass_starts_no_thread() {
    exact_child::run(
        "bind::rings_closing_tests::a_closing_pass_of_the_ring_pass_starts_no_thread",
        CHILD_DEADLINE,
        a_closing_pass_reads_a_table_of_many_processes_on_the_calling_thread,
    );
}

/// The host counts each thread a process starts among the tasks it has
/// entered, and a closing pass is judged by that count on both sides of
/// it, so a closing pass that started a reader thread would move the
/// count it must find standing. The table here holds sixty-four processes,
/// which a round shares among reader threads. The predicate counts this
/// process's threads at each of its calls: a round starts its readers
/// before any of them reads, so a call during a round counts them.
fn a_closing_pass_reads_a_table_of_many_processes_on_the_calling_thread() {
    let fixture = Fixture::new(4096);
    let mut expected = BTreeSet::new();
    for pid in 3000u32..3064 {
        let file = format!("file{pid}");
        hold_ring(&fixture, &pid.to_string(), 5, &ring_info(&[&file]));
        expected.insert(file);
    }
    let kernel = Kernel::read(&fixture.host);
    let threads = || fs::read_dir("/proc/self/task").unwrap().count();
    let most = AtomicUsize::new(0);
    let counting = |_: &str| {
        most.fetch_max(threads(), Ordering::SeqCst);
        true
    };
    let before = threads();
    let mut names = BTreeSet::new();
    let closing = fixture.host.ring_closing(kernel, &counting, &mut names);
    assert_eq!(closing, Ok(()), "premise: the closing pass read the table");
    assert_eq!(
        names, expected,
        "premise: the pass read every process's ring"
    );
    assert_eq!(
        most.load(Ordering::SeqCst),
        before,
        "a closing pass ran beside a thread it started"
    );
    if thread::available_parallelism().is_ok_and(|cores| cores.get() > 1) {
        let round = (fixture.host).ring_round(kernel, &counting, &mut BTreeSet::new(), &mut names);
        assert_eq!(round, Ok(()), "control: the round read the table");
        assert!(
            most.load(Ordering::SeqCst) > before,
            "control: a round over this table starts reader threads, and the predicate counts them"
        );
    }
}

/// A process table planted for a count of what a closing pass holds:
/// `processes` processes, each with `descriptors` descriptors on one file
/// and `rings` rings in the table under its ID, each ring with one file
/// registered, and with one more thread for each of `threads` above one,
/// on a table of its own that holds one descriptor and one ring with one
/// file registered.
#[derive(Clone, Copy, Debug)]
struct Planted {
    processes: usize,
    threads: usize,
    descriptors: usize,
    rings: usize,
}

/// The bytes a closing pass may hold for one listed process: its ID, four
/// bytes, in a list with room for at most twice the IDs it holds.
const LISTED: usize = 8;
/// The bytes a closing pass may hold for one thread of the process it is
/// reading: the thread's ID as a name in three sets at once, the threads
/// read and the two listings of a pair, at most 96 bytes in each.
const THREAD: usize = 288;
/// The bytes a closing pass may hold for one ring of the table it is
/// reading: the ring's number as a name in the rings two passes over the
/// table found, at most 64 bytes in each.
const RING: usize = 128;
/// The paths a closing pass may hold of the one task it is reading, each
/// as long as the process table's own path and at most 64 bytes more.
const PATHS: usize = 16;
/// The reads a closing pass makes of the record of a ring that stands in
/// the table under its process's ID.
const READS: usize = 4;
/// The reads a closing pass makes of the record of a ring that stands in
/// a thread's own table: one in each of its two passes over that table.
const THREAD_READS: usize = 2;

impl Planted {
    /// A fixture whose process table holds these counts, its processes
    /// under the IDs from 3000 up.
    fn table(self) -> Fixture {
        let fixture = Fixture::new(4096);
        let file = fixture.root.join("dev/held");
        for process in 0..self.processes {
            let pid = 3000 + u32::try_from(process).unwrap();
            fixture.process(pid);
            for _ in 0..self.descriptors {
                fixture.open(pid, &file);
            }
            for ring in 0..self.rings {
                let number = 100_000 + u32::try_from(ring).unwrap();
                hold_ring(&fixture, &pid.to_string(), number, &ring_info(&["file"]));
            }
            for thread in 1..self.threads {
                let tid = 10_000 * u32::try_from(thread).unwrap() + pid;
                fixture.open_on_thread(pid, tid, &file);
                let table = format!("{pid}/task/{tid}");
                hold_ring(&fixture, &table, 100_000, &ring_info(&["file"]));
            }
        }
        fixture
    }

    /// The most bytes one closing pass may hold live at once over this
    /// table in `fixture`: the buffer it lists a descriptor table through,
    /// a reader's scratch for a ring's record, the list of the table's
    /// processes, and of the one process it is reading the threads, the
    /// rings of one table and the task's paths. No term counts a
    /// descriptor: the pass reads each link as the listing returns it and
    /// keeps none. A thread's table holds one ring, no more than the table
    /// under a process's ID in any row, so the term of the rings covers it.
    fn ceiling(self, fixture: &Fixture) -> usize {
        let path = fixture.host.proc.as_os_str().len() + 64;
        RECORDS
            + SCRATCH
            + LISTED * self.processes
            + THREAD * self.threads
            + RING * self.rings
            + PATHS * path
    }

    /// The slots a closing pass reads of the rings' records over this
    /// table: each ring holds one file registered, a ring in the table
    /// under a process's ID is read [`READS`] times and the one ring in
    /// each other thread's table [`THREAD_READS`] times.
    fn slots(self) -> usize {
        self.processes * (READS * self.rings + THREAD_READS * (self.threads - 1))
    }
}

/// What one closing pass over `fixture`'s table held: the most bytes live
/// at once beside what the calling thread held before the pass, the bytes
/// it left live behind it, and the slots it read of rings' records. The
/// pass accepts no name, so it keeps none, and it reads each ring's
/// record as [`Planted::slots`] counts: the table under a process's ID
/// ahead of the process's threads and behind them, in two passes each, and
/// each other thread's table once between them, in two passes.
fn closing_pass_held(fixture: &Fixture) -> (usize, usize, usize) {
    let kernel = Kernel::read(&fixture.host);
    let slots = AtomicUsize::new(0);
    let counting = |_: &str| {
        slots.fetch_add(1, Ordering::SeqCst);
        false
    };
    let mut names = BTreeSet::new();
    let before = live_bytes();
    reset_peak();
    let closing = fixture.host.ring_closing(kernel, &counting, &mut names);
    let peak = peak_bytes().wrapping_sub(before);
    let left = live_bytes().wrapping_sub(before);
    assert_eq!(closing, Ok(()), "premise: the closing pass read the table");
    (peak, left, slots.load(Ordering::SeqCst))
}

/// What a closing pass holds for its listings follows the table's count
/// of processes, at four to eight bytes each, the threads of one process
/// and the rings of one table, and no count of descriptors: the pass
/// lists the process table into one list of IDs, holds the threads of the
/// one process it is reading as names and the rings of one table by
/// number, and reads each descriptor's link as the listing returns it. A
/// pass that kept a path for each process, or a name for each descriptor
/// of a table, would hold more than these rows allow. A ring stands in
/// each thread's own table as well, and the pass reads its slot: a pass
/// that read no thread's table would read fewer slots than the row holds.
///
/// Each row holds the bytes a pass held against the ceiling of its
/// counts, and each row but the first against the first, which it differs
/// from in one count: the bytes that count added against the count's own
/// term. The rows of 65 and 1,025 processes each stand one ID above a
/// doubling of the list, so one list of IDs fills the term of the
/// processes, eight bytes each, and a pass that held the IDs a second
/// time would pass it. A closing pass is the calling thread's alone, so
/// the counts are the pass's whole.
#[test]
fn a_closing_pass_holds_its_listings_under_a_ceiling_of_the_table_s_counts() {
    let few = Planted {
        processes: 65,
        threads: 1,
        descriptors: 4,
        rings: 1,
    };
    let rows = [
        (few, 0),
        (
            Planted {
                processes: 1025,
                ..few
            },
            LISTED * (1025 - 65),
        ),
        (Planted { threads: 64, ..few }, THREAD * (64 - 1)),
        (
            Planted {
                descriptors: 256,
                ..few
            },
            0,
        ),
        (Planted { rings: 16, ..few }, RING * (16 - 1)),
    ];
    let mut first = None;
    for (row, added) in rows {
        let fixture = row.table();
        let (peak, left, slots) = closing_pass_held(&fixture);
        let ceiling = row.ceiling(&fixture);
        println!(
            "a closing pass over {row:?}: {peak} bytes live at once, under a ceiling of {ceiling}"
        );
        assert_eq!(
            slots,
            row.slots(),
            "premise: the pass read every ring of {row:?}"
        );
        assert!(
            peak >= RECORDS + CHUNK + CARRY + 4 * row.processes,
            "premise: the {peak} bytes over {row:?} hold the pass's buffers and its list of IDs"
        );
        assert!(
            peak <= ceiling,
            "a closing pass over {row:?} held {peak} bytes live at once, above {ceiling}"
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

/// One try of the in-use check makes two ring readings, and each spends
/// up to [`CLOSINGS`] closing passes while the host enters a task in each
/// window: 600 passes a try, and 2,400 through the four tries of one
/// check. A closing pass keeps nothing of its listings for the next, so
/// the passes of a try hold at once what one pass holds, however many a
/// reading makes. A pass that kept its list of IDs, or a reader, from one
/// pass to the next would hold more with each.
///
/// The count of entered tasks the case supplies moves at every reading of
/// it, and its wait returns at once, so each reading runs to its last
/// window and takes no time by the clock.
#[test]
fn the_closing_passes_of_one_try_hold_at_once_what_one_pass_holds() {
    let row = Planted {
        processes: 64,
        threads: 4,
        descriptors: 4,
        rings: 1,
    };
    let fixture = row.table();
    let (one, _, slots) = closing_pass_held(&fixture);
    assert_eq!(
        slots,
        row.slots(),
        "premise: a pass reads every ring of {row:?}"
    );
    assert!(
        one >= RECORDS + CHUNK + CARRY + 4 * row.processes,
        "premise: the {one} bytes of one pass hold its buffers and its list of IDs"
    );
    let kernel = Kernel::read(&fixture.host);
    let mut names = BTreeSet::new();
    let (passes, entered) = (AtomicUsize::new(0), AtomicU64::new(0));
    let before = live_bytes();
    reset_peak();
    for _ in 0..2 {
        let pass = || {
            passes.fetch_add(1, Ordering::SeqCst);
            (fixture.host).ring_closing(kernel, &|_: &str| false, &mut names)
        };
        let count = || Some(entered.fetch_add(1, Ordering::SeqCst));
        assert_eq!(
            closed(pass, count, || Ok(())),
            Err(Unanswered::Moving),
            "premise: the reading spent every window on a count that moved"
        );
    }
    let peak = peak_bytes().wrapping_sub(before);
    let left = live_bytes().wrapping_sub(before);
    assert_eq!(
        passes.load(Ordering::SeqCst),
        2 * CLOSINGS,
        "premise: the two readings made the closing passes of one try"
    );
    println!("600 closing passes over {row:?}: {peak} bytes live at once, and one pass {one}");
    assert_eq!(
        peak, one,
        "the bytes the closing passes of one try held live at once, against one pass's"
    );
    assert_eq!(left, 0, "the closing passes of one try left bytes live");
}
