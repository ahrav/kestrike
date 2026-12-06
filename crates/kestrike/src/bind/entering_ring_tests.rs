//! A task that holds the only ring a namespace is registered with before
//! the process table lists it keeps the namespace in use.
//!
//! A ring is a descriptor, and it holds each file registered with it open
//! with no descriptor on that file. The host copies a descriptor table for
//! a new task that will not share its parent's, and enters the task in the
//! process table, or among its process's threads, only later. Between the
//! two no listing names the task, and its copy holds each ring the table
//! held when copied. When the table it was copied from then closes the
//! ring, the task alone holds it, and the ring still holds the namespace:
//! the kernel grants the check's exclusive open beside a registered file
//! as beside any plain open.
//!
//! Each history here starts with one process whose ring holds the
//! namespace registered. Before the check begins, the host has copied that
//! process's table for a task, and the process closes its ring, so each
//! ring reading of the check reads the process's table without it, and
//! the descriptor walk between them finds no descriptor on the namespace.
//! The host enters the task behind the last listing of the process table
//! that the rounds of the second ring reading make: as a process of its
//! own in one history, and as a thread of the first process, on a table of
//! its own, in the other. That listing names no new process and ends the
//! reading's rounds, and the first process's threads were last listed
//! before it. The reading reads nothing between that listing and its wait,
//! so the task enters as the wait begins, and the closing pass behind the
//! wait lists it.
//!
//! The ring holds the namespace registered at every instant of the check,
//! so [`Host::check_unused`] must not admit it. Where the task enters as a
//! thread, the closing pass reads its ring and the check refuses with
//! `InUse`. Where it enters as a process, the closing pass lists a process
//! the rounds lacked, the reading has no answer, and the check refuses
//! with `Unverifiable("processes")`.
//!
//! In a third history the host enters the process behind the listing of
//! that reading's closing pass. The copy then surfaced later than the wait
//! that every ring reading relies on, no read follows the pass, and the
//! check admits the namespace: the ring pass's documentation names that
//! use among those it does not show, and the test states the answer.
//!
//! The tests script the host's steps at the check's own reads, as
//! `entering_task_tests` does. `uptime`, which the walk reads once as it
//! begins, behind the first ring reading, is a FIFO, and so is what the
//! second ring reading reads behind the listing a history names: the first
//! process's leader `stat`, which each round's listing of the process
//! table reads after it has read the table's entries, or the `fdinfo` of a
//! second ring the first process keeps, which each read of that process's
//! table reads, the closing pass's behind its listing. A read of a FIFO
//! waits until the writer of `entering_task_tests::played` has made that
//! read's change.

use std::fs;
use std::path::PathBuf;

use super::entering_task_tests::{ENTERED, ENTERED_TICK, Entry, HOLDER, Step, UPTIME, played};
use super::fixture::{Fixture, hold_ring, ring_info};
use super::host::Host;
use super::identity::IdentityError;

/// The descriptor number the ring holds in each table of a history.
const RING: u32 = 3;
/// Listings of the process table one walk over a history's table makes:
/// two rounds, the second of which lists no new process, and one closing
/// pass.
const WALK_LISTINGS: usize = 3;
/// Listings of the process table the rounds of one ring reading make over
/// a history's table: two runs of two rounds, the second of which lists no
/// new process.
const RING_LISTINGS: usize = 4;
/// The descriptor number of the ring the first process keeps through the
/// history of [`Behind::Closing`], with another file registered.
const KEPT: u32 = 4;
/// Reads of one ring's `fdinfo` that the rounds of one ring reading make
/// over a history's table: each of two runs reads the process once, each
/// read of a process reads the table under its ID before and after its
/// threads, and each of those reads passes over the table twice.
const ROUNDS_INFO_READS: usize = 8;

/// The listing of the second ring reading that the host enters the task
/// behind.
#[derive(Clone, Copy)]
enum Behind {
    /// The last listing of the reading's rounds.
    Rounds,
    /// The listing of the reading's closing pass.
    Closing,
}

fn in_use() -> Result<(), IdentityError> {
    Err(IdentityError::InUse("nvme1n1".into()))
}

/// The `fdinfo` text of the ring that holds the namespace registered.
fn registration() -> String {
    ring_info(&["nvme1n1"])
}

/// The answer of one check over the history: the ring of [`HOLDER`] holds
/// the namespace registered, the host copies the process's table for a
/// task, and the process closes its ring before the check begins. The host
/// enters the task, as `entry` states, behind the listing of the check's
/// second ring reading that `behind` names. With [`Behind::Closing`] the
/// process keeps a second ring, with another file registered, whose
/// `fdinfo` the history scripts.
///
/// # Panics
///
/// When a premise fails: the process's ring alone is not found before the
/// history, a check that ends before the host enters the task finds a
/// ring, the check ended with a step of the history unmade, or the entered
/// task's ring is not found after it.
fn checked(entry: Entry, behind: Behind) -> Result<(), IdentityError> {
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, &HOLDER.to_string(), RING, &registration());
    let check = |host: &Host| host.check_unused("nvme1n1").map(drop);
    assert_eq!(
        check(&fixture.host),
        in_use(),
        "premise: the process's ring alone is found"
    );
    let holder = fixture.host.proc.join(HOLDER.to_string());
    fs::remove_file(holder.join(format!("fd/{RING}"))).unwrap();
    fs::remove_file(holder.join(format!("fdinfo/{RING}"))).unwrap();
    let kept = ring_info(&["kept"]);
    if matches!(behind, Behind::Closing) {
        hold_ring(&fixture, &HOLDER.to_string(), KEPT, &kept);
    }
    assert_eq!(
        check(&fixture.host),
        Ok(()),
        "premise: no task the process table lists holds the ring"
    );
    let stat: PathBuf = holder.join(format!("task/{HOLDER}/stat"));
    let started = fs::read_to_string(&stat).unwrap();
    let enter = || {
        let task = match entry {
            Entry::Process => {
                fixture.thread_started(ENTERED, ENTERED, ENTERED_TICK);
                ENTERED.to_string()
            }
            Entry::Thread => {
                fixture.thread_started(HOLDER, ENTERED, ENTERED_TICK);
                format!("{HOLDER}/task/{ENTERED}")
            }
        };
        hold_ring(&fixture, &task, RING, &registration());
    };
    let mut steps = vec![Step::at(&fixture.host.proc.join("uptime"), UPTIME, || ())];
    match behind {
        Behind::Rounds => {
            let listed = WALK_LISTINGS + RING_LISTINGS - 1;
            steps.extend((0..listed).map(|_| Step::at(&stat, &started, || ())));
            steps.push(Step::at(&stat, &started, enter));
        }
        // The walk reads no `fdinfo`, so the first read of the kept ring's
        // behind the walk's `uptime` is the second ring reading's, and the
        // first behind that reading's rounds is its closing pass's, which
        // follows that pass's listing.
        Behind::Closing => {
            let info = holder.join(format!("fdinfo/{KEPT}"));
            steps.extend((0..ROUNDS_INFO_READS).map(|_| Step::at(&info, &kept, || ())));
            steps.push(Step::at(&info, &kept, enter));
        }
    }
    let count = steps.len();
    let (result, made) = played(steps, || check(&fixture.host));
    assert_eq!(
        made, count,
        "premise: the check made every read the history holds, and the host entered the \
         task at the last of them"
    );
    assert_eq!(
        check(&fixture.host),
        in_use(),
        "premise: the entered task's ring holds the namespace registered"
    );
    result
}

#[test]
fn a_namespace_a_ring_of_a_process_entered_behind_the_last_ring_listing_holds_is_refused() {
    assert_eq!(
        checked(Entry::Process, Behind::Rounds),
        Err(IdentityError::Unverifiable("processes")),
        "a namespace a ring held registered at every instant of the check was admitted, or \
         the check answered behind a closing pass that listed a process its rounds lacked"
    );
}

#[test]
fn a_namespace_a_ring_of_a_thread_entered_behind_the_last_ring_listing_holds_is_in_use() {
    assert_eq!(
        checked(Entry::Thread, Behind::Rounds),
        in_use(),
        "a namespace a ring held registered at every instant of the check was admitted"
    );
}

/// A use the check does not show, as the ring pass's documentation names
/// it. The second ring reading's rounds end without the process, and its
/// closing pass lists the process table before the host enters the
/// process, so the pass reads no table of it. The reading reads nothing
/// behind its one closing pass, and the check admits the namespace, which
/// the ring held registered at every instant.
#[test]
fn a_namespace_a_ring_of_a_process_entered_behind_the_ring_closing_pass_s_listing_holds_is_admitted()
 {
    assert_eq!(
        checked(Entry::Process, Behind::Closing),
        Ok(()),
        "the limit the ring pass's documentation names"
    );
}
