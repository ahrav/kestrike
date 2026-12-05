//! The closing pass of the ring pass: what ends a ring pass once its
//! rounds have ended, and what fails it there.
//!
//! A ring pass ends its rounds as a walk does, under `walk::closed`: it
//! waits `ENTRY` and makes one closing pass over every table.
//! `entering_ring_tests` holds the histories in which the closing pass
//! reads a ring that the rounds could not; the tests here judge what else
//! the ring pass takes from that ending: no count of entered tasks, the
//! wait by the clock, a closing pass that fails, and the readers a
//! closing pass runs on.
//!
//! Two tests script the host at the pass's own reads, with the player of
//! `entering_task_tests`: the leader `stat` of the one listed process is a
//! FIFO, which each round's listing of the process table reads once, so
//! the change a test makes at the fourth read stands behind the last
//! listing of the rounds and ahead of the closing pass.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::entering_task_tests::{HOLDER, Step, played};
use super::fixture::{Fixture, hold_ring, ring_info};
use super::rings::Kernel;
use super::walk::ENTRY;
use crate::exact_child;

/// Listings of the process table the rounds of one ring pass make over a
/// table of one process: two runs of two rounds, the second of which lists
/// no new process.
const ROUND_LISTINGS: usize = 4;

/// Bounds the fresh child of the readers' case, which makes one closing
/// pass and one round over a fixture.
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
) -> Option<Vec<String>> {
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
    let (answer, made) = played(steps, || fixture.host.registered(|_| true));
    assert_eq!(
        made, ROUND_LISTINGS,
        "premise: the rounds listed the process table four times, and the host made its \
         change behind the last of those listings"
    );
    answer
}

/// The closing pass reads every table again, and a table it cannot read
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
        answer, None,
        "the pass answered over a table it could not read"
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
    assert_eq!(answer, None, "the pass answered without a closing listing");
}

/// A round takes up a process whose leader's `stat` shows no start tick
/// under its ID alone. A closing listing that names a process without a
/// start tick under that ID again cannot tell it from one the host gave
/// the ID since, which no round read and which is then a process the
/// rounds lacked: the closing pass fails, as a round does.
#[test]
fn a_closing_pass_that_lists_a_process_without_a_start_tick_again_fails_the_ring_pass() {
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, &HOLDER.to_string(), 5, &ring_info(&["file"]));
    let stat = (fixture.host.proc).join(format!("{HOLDER}/task/{HOLDER}/stat"));
    fs::write(&stat, "no start tick\n").unwrap();
    let kernel = Kernel::read(&fixture.host.proc);
    let every = |_: &str| true;
    let (mut listed, mut names) = (BTreeSet::new(), BTreeSet::new());
    assert_eq!(
        (fixture.host).ring_round(kernel, &every, &mut listed, &mut names),
        Some(()),
        "premise: a round takes the process up under its ID alone"
    );
    assert_eq!(
        names.into_iter().collect::<Vec<_>>(),
        ["file"],
        "premise: the round read the process's ring"
    );
    assert_eq!(
        (fixture.host).ring_closing(kernel, &every, &mut BTreeSet::new(), &mut listed),
        None,
        "the closing pass answered over a process it could not identify"
    );
}

/// The ring pass reads no count of entered tasks, so a process table
/// whose `stat` cannot be read is answered as any other, with the ring a
/// task holds.
#[test]
fn a_ring_pass_over_a_process_table_that_shows_no_count_of_entered_tasks_is_answered() {
    let fixture = Fixture::new(4096);
    fs::remove_file(fixture.host.proc.join("stat")).unwrap();
    assert_eq!(fixture.host.registered(|_| true), Some(Vec::new()));
    hold_ring(&fixture, &HOLDER.to_string(), 5, &ring_info(&["file"]));
    assert_eq!(
        fixture.host.registered(|_| true),
        Some(vec!["file".to_owned()]),
        "the pass over such a table missed a ring"
    );
}

/// `Host::registered` waits [`ENTRY`] by the clock between its rounds and
/// its closing pass. The premise every ring pass relies on gives a copy
/// that span to surface once the host has taken it, so a pass that
/// answered sooner would have listed for its closing pass before a copy
/// taken as the rounds ended had to surface. The fixture's process table
/// lists no process, so the pass is its rounds, one wait and one closing
/// pass.
#[test]
fn a_ring_pass_over_a_quiet_host_answers_no_sooner_than_the_entry_wait() {
    let fixture = Fixture::new(4096);
    let began = Instant::now();
    let answer = fixture.host.registered(|_| true);
    let took = began.elapsed();
    assert_eq!(answer, Some(Vec::new()), "premise: the pass answers");
    assert!(took >= ENTRY, "the pass answered after {took:?}");
}

// The case runs in a fresh child of the test executable that runs only
// this case, so the threads the child holds are this case's own.
#[test]
fn a_closing_pass_of_the_ring_pass_reads_on_as_many_threads_as_a_round() {
    exact_child::run(
        "bind::rings_closing_tests::a_closing_pass_of_the_ring_pass_reads_on_as_many_threads_as_a_round",
        CHILD_DEADLINE,
        a_closing_pass_shares_a_table_of_many_processes_among_readers_as_a_round_does,
    );
}

/// A closing pass reads every listed process again, and nothing judges it
/// by the tasks the host enters meanwhile, so it shares a large table
/// among reader threads as a round does. The table here holds sixty-four
/// processes. The predicate notes this process's thread count at each of
/// its calls: a pass starts its readers before any of them reads, so a
/// call during a pass that started one counts it. On a host of one
/// processor neither starts a reader.
fn a_closing_pass_shares_a_table_of_many_processes_among_readers_as_a_round_does() {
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
    let (mut listed, mut names) = (BTreeSet::new(), BTreeSet::new());
    let round = (fixture.host).ring_round(kernel, &counting, &mut listed, &mut names);
    assert_eq!(round, Some(()), "premise: the round read the table");
    let beside_round = most.swap(0, Ordering::SeqCst);
    let mut names = BTreeSet::new();
    let closing = (fixture.host).ring_closing(kernel, &counting, &mut names, &mut listed);
    assert_eq!(
        closing,
        Some(()),
        "premise: the closing pass listed the processes the round had, and read the table"
    );
    assert_eq!(
        names, expected,
        "premise: the pass read every process's ring"
    );
    let beside_closing = most.load(Ordering::SeqCst);
    let several = thread::available_parallelism().is_ok_and(|cores| cores.get() > 1);
    assert_eq!(
        beside_round > before,
        several,
        "premise: a round over this table starts reader threads where the host has several \
         processors, and the predicate counts them"
    );
    assert_eq!(
        beside_closing > before,
        several,
        "a closing pass over a table a round shares among readers read it alone"
    );
}
