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

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::entering_task_tests::{HOLDER, Step, played};
use super::fixture::{Fixture, hold_ring, ring_info};
use super::identity::ring_label;
use super::reading_label_tests::printed;
use super::rings::Kernel;
use super::tool_tests::refuse;
use super::walk::{ENTRY, PLANTED_ENTRY, Unanswered};
use crate::exact_child;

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
    let (answer, made) = played(steps, || fixture.host.registered_through(|_| true, true));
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
    let refused = fixture.host.registered_through(|_| true, true);
    assert_eq!(refused, Err(Unanswered::Unread));
    assert_eq!(
        fixture.host.registered_through(|_| true, false),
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
        fixture.host.registered_through(|_| true, true),
        Ok(vec!["file".to_owned()]),
        "premise: the pass answers while the count of entered tasks stands"
    );
    let entered = AtomicU64::new(1);
    let entering = |_: &str| {
        let count = entered.fetch_add(1, Ordering::SeqCst) + 1;
        fixture.file("proc/stat", &format!("processes {count}\n"));
        true
    };
    let refused = fixture.host.registered_through(entering, true);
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
    let kernel = Kernel::read(&fixture.host.proc);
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
