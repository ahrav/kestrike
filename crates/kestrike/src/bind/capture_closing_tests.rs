//! A bind checks its namespace twice, and the check before the driver move
//! is the one that makes a closing pass behind each reading's rounds.
//!
//! The early check ends each of its readings with the rounds, which read
//! the tables of the tasks the process table lists. A namespace held only
//! in the copy of a table whose task the host has yet to enter passes it.
//! The bind then takes its device locks and publishes its record, and the
//! second capture, which precedes the controller's move, makes the whole
//! check: its walk and both of its ring readings follow their rounds with
//! a wait and a closing pass. So a holder the host enters behind the
//! rounds of either check is refused there, before any driver write, and
//! the bind removes its record and releases its locks: with `InUse` where
//! a round or the closing pass reads the holder's table, and with
//! `Unverifiable("processes")` where the holder enters as a process
//! behind the rounds of a reading of the second capture, whose closing
//! pass then lists a process its rounds lacked.
//!
//! Each history here is one of `entering_task_tests` or
//! `entering_ring_tests`, played at one of a whole bind's two checks. The
//! histories script the host's steps at the check's own reads, as those
//! modules do. A reading reads nothing between the last listing of its
//! rounds and its wait, so a task the host enters behind that listing
//! enters as the wait begins. Each check's walk reads `uptime` once, as it
//! begins, so the second read of `uptime` is the second capture's, and a
//! step there sees what the bind has done by then. The histories at the
//! second capture count the listings of the process table from the early
//! check's walk on, each by its read of the first process's leader `stat`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_volume, new_binder, observed, untouched};
use super::entering_task_tests::{ENTERED, ENTERED_TICK, Entry, HOLDER, Step, UPTIME, played};
use super::fixture::{BDF, FakeKernel, Fixture, VOLUME, hold_ring, ring_info};
use super::identity::IdentityError;
use super::lock::{DeviceLock, OwnerLock};
use super::mappings::Mappings;

/// The descriptor number the ring holds in each table of a ring history.
const RING: u32 = 3;
/// Listings of the process table the rounds of one walk make over a
/// history's table: two rounds, the second of which lists no new process.
/// The walk's closing pass makes one more.
const WALK_ROUNDS: usize = 2;
/// Listings of the process table the rounds of one ring reading make over
/// a history's table: two runs of two rounds, the second of which lists no
/// new process. A ring reading's closing pass lists once more and reads
/// each listed leader's `stat` again; no history here holds a step at
/// that read, since the step behind each ring reading's rounds stands at
/// `uptime`.
const RING_ROUNDS: usize = 4;

/// What a step of a history found of the bind's own state: whether the
/// record was published, and what an attempt at the controller's device
/// lock answered.
type Sighted = Option<(bool, Result<(), io::ErrorKind>)>;

/// Notes in `sighted` whether the bind has published its record and holds
/// the controller's device lock.
fn sight(fixture: &Fixture, sighted: &Mutex<Sighted>) {
    let published = mappings_path(&fixture.state_dir()).exists();
    let lock = DeviceLock::acquire(&fixture.device_locks(), BDF)
        .map(drop)
        .map_err(|error| error.kind());
    *sighted.lock().unwrap() = Some((published, lock));
}

/// The host enters the task that holds the copied table, with the
/// namespace's node open in it.
fn enter(fixture: &Fixture, entry: Entry, node: &Path) {
    match entry {
        Entry::Process => {
            fixture.thread_started(ENTERED, ENTERED, ENTERED_TICK);
            fixture.open(ENTERED, node);
        }
        Entry::Thread => {
            fixture.thread_started(HOLDER, ENTERED, ENTERED_TICK);
            fixture.open_on_thread(HOLDER, ENTERED, node);
        }
    }
}

/// One bind of the fixture's volume beside the history `steps`.
struct Bound {
    result: Result<Mappings, BindError>,
    /// Steps of the history the bind's reads reached.
    made: usize,
    binder: Binder<FakeKernel>,
}

fn bound(fixture: &Fixture, steps: Vec<Step<'_>>) -> Bound {
    let binder = new_binder(fixture);
    let (result, made) = played(steps, || bind_volume(&binder, VOLUME, ALLOWLISTED));
    Bound {
        result,
        made,
        binder,
    }
}

impl Bound {
    /// Asserts that the second capture refused the namespace, as in use
    /// or, with `unanswered`, for want of an answer over the process
    /// table, and the bind rolled back: the bind's reads reached each of the
    /// history's `steps`, `sighted`, taken inside the second capture, shows
    /// the record published and the device lock held, and after the bind
    /// the record is gone, both locks are free and no driver file was
    /// written.
    fn refused_at_the_second_capture(
        &self,
        fixture: &Fixture,
        steps: usize,
        sighted: &Mutex<Sighted>,
        unanswered: bool,
    ) {
        let refused = match &self.result {
            Err(BindError::Identity(IdentityError::InUse(device))) => {
                !unanswered && device == "nvme1n1"
            }
            Err(BindError::Identity(IdentityError::Unverifiable(reading))) => {
                unanswered && *reading == "processes"
            }
            _ => false,
        };
        assert!(
            refused,
            "a namespace in use at every instant of the bind's last check: {:?}",
            self.result
        );
        assert_eq!(
            self.made, steps,
            "premise: the bind made every read the history holds"
        );
        assert_eq!(
            *sighted.lock().unwrap(),
            Some((true, Err(io::ErrorKind::WouldBlock))),
            "the refusal came with the record published and the device lock held"
        );
        assert!(
            !mappings_path(&fixture.state_dir()).exists(),
            "the refused bind removed its record"
        );
        drop(fixture.lock_device(BDF));
        OwnerLock::acquire(&fixture.state_dir()).expect("the refused bind released its owner lock");
        assert!(
            untouched(&self.binder),
            "{:?}",
            self.binder.kernel.writes.borrow()
        );
        assert_eq!(observed(fixture, BDF), (Some("nvme".into()), None));
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::InUse("nvme1n1".into())),
            "premise: the entered task holds the namespace"
        );
    }
}

/// The namespace's node and the paths a walk history scripts: the walk's
/// `uptime`, [`HOLDER`]'s descriptor and its leader's `stat`.
fn walk_paths(fixture: &Fixture) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let proc = &fixture.host.proc;
    (
        fixture.host.dev.join("nvme1n1"),
        proc.join("uptime"),
        proc.join(format!("{HOLDER}/fd/3")),
        proc.join(format!("{HOLDER}/task/{HOLDER}/stat")),
    )
}

/// The walk history at the second capture. [`HOLDER`] opens the namespace
/// behind the last listing of the process table the early check makes,
/// beside the claim that check ends with. As the second capture's walk
/// begins, the host has copied the process's table for a task and the
/// process closes its descriptor. The host enters the task, as `entry`
/// states, behind the walk's second listing of the process table, which
/// ends the rounds, so the task enters as the walk's wait begins and only
/// the closing pass lists it: it reads the table of a thread, and has no
/// answer over a process its rounds lacked.
fn held_behind_the_rounds_of_the_second_capture(entry: Entry) {
    let fixture = Fixture::new(4096);
    fixture.process(HOLDER);
    let (node, uptime, descriptor, stat) = walk_paths(&fixture);
    let started = fs::read_to_string(&stat).unwrap();
    let sighted = Mutex::new(None);
    let listed = |listings: usize| (0..listings).map(|_| Step::at(&stat, &started, || ()));
    let mut steps = vec![Step::at(&uptime, UPTIME, || ())];
    // The early check: its walk's rounds and those of its second ring
    // reading, whose last listing is the check's last.
    steps.extend(listed(WALK_ROUNDS + RING_ROUNDS - 1));
    steps.push(Step::at(&stat, &started, || fixture.open(HOLDER, &node)));
    // The second capture: the rounds of its first ring reading, then its
    // walk.
    steps.extend(listed(RING_ROUNDS));
    steps.push(Step::at(&uptime, UPTIME, || {
        sight(&fixture, &sighted);
        fs::remove_file(&descriptor).unwrap();
    }));
    steps.extend(listed(WALK_ROUNDS - 1));
    steps.push(Step::at(&stat, &started, || enter(&fixture, entry, &node)));
    let count = steps.len();
    let unanswered = matches!(entry, Entry::Process);
    bound(&fixture, steps).refused_at_the_second_capture(&fixture, count, &sighted, unanswered);
}

#[test]
fn a_bind_refuses_a_namespace_only_a_process_entered_behind_its_last_walk_s_rounds_holds() {
    held_behind_the_rounds_of_the_second_capture(Entry::Process);
}

#[test]
fn a_bind_refuses_a_namespace_only_a_thread_entered_behind_its_last_walk_s_rounds_holds() {
    held_behind_the_rounds_of_the_second_capture(Entry::Thread);
}

/// The walk history at the early check. [`HOLDER`] holds the namespace
/// when the bind begins. As the early check's walk begins, the host has
/// copied the process's table for a task and the process closes its
/// descriptor. The host enters the task, as `entry` states, behind that
/// walk's second listing, which ends its rounds. The early check makes no
/// closing pass and admits the namespace; the second capture's walk lists
/// the task and refuses. The second capture's read of `uptime` sights the
/// bind's state.
fn held_behind_the_rounds_of_the_early_check(entry: Entry) {
    let fixture = Fixture::new(4096);
    let (node, uptime, descriptor, stat) = walk_paths(&fixture);
    fixture.open(HOLDER, &node);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the process's descriptor alone is found"
    );
    let started = fs::read_to_string(&stat).unwrap();
    let sighted = Mutex::new(None);
    let steps = vec![
        Step::at(&uptime, UPTIME, || fs::remove_file(&descriptor).unwrap()),
        Step::at(&stat, &started, || ()),
        Step::at(&stat, &started, || enter(&fixture, entry, &node)),
        Step::at(&uptime, UPTIME, || sight(&fixture, &sighted)),
    ];
    let count = steps.len();
    bound(&fixture, steps).refused_at_the_second_capture(&fixture, count, &sighted, false);
}

#[test]
fn a_process_entered_behind_the_early_rounds_is_refused_at_the_second_capture() {
    held_behind_the_rounds_of_the_early_check(Entry::Process);
}

#[test]
fn a_thread_entered_behind_the_early_rounds_is_refused_at_the_second_capture() {
    held_behind_the_rounds_of_the_early_check(Entry::Thread);
}

/// The `fdinfo` text of a ring that holds the namespace registered.
fn registration() -> String {
    ring_info(&["nvme1n1"])
}

/// [`HOLDER`]'s ring, which holds the namespace registered, leaves the
/// process's table: the process closes it.
fn close_ring(fixture: &Fixture) {
    let holder = fixture.host.proc.join(HOLDER.to_string());
    fs::remove_file(holder.join(format!("fd/{RING}"))).unwrap();
    fs::remove_file(holder.join(format!("fdinfo/{RING}"))).unwrap();
}

/// The host enters the task that holds the copied table, with the ring in
/// it.
fn enter_with_ring(fixture: &Fixture, entry: Entry) {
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
    hold_ring(fixture, &task, RING, &registration());
}

/// The ring history at the second capture. Behind the last listing of the
/// second capture's walk, its closing pass's, a ring of [`HOLDER`] takes
/// the namespace as a registered file. As the second ring reading's rounds
/// begin, the host has copied the process's table for a task and the
/// process closes its ring. The host enters the task, as `entry` states,
/// behind the last listing those rounds make, so the task enters as that
/// reading's wait begins and only its closing pass lists it: it reads the
/// ring of a thread, and has no answer over a process its rounds lacked.
fn ringed_behind_the_rounds_of_the_second_capture(entry: Entry) {
    let fixture = Fixture::new(4096);
    fixture.process(HOLDER);
    let stat = (fixture.host.proc).join(format!("{HOLDER}/task/{HOLDER}/stat"));
    let started = fs::read_to_string(&stat).unwrap();
    let uptime = fixture.host.proc.join("uptime");
    let sighted = Mutex::new(None);
    let listed = |listings: usize| (0..listings).map(|_| Step::at(&stat, &started, || ()));
    let mut steps = vec![Step::at(&uptime, UPTIME, || ())];
    // The early check from its walk on, and the rounds of the second
    // capture's first ring reading.
    steps.extend(listed(WALK_ROUNDS + RING_ROUNDS + RING_ROUNDS));
    // The second capture's walk: its rounds, and its closing pass.
    steps.push(Step::at(&uptime, UPTIME, || sight(&fixture, &sighted)));
    steps.extend(listed(WALK_ROUNDS));
    steps.push(Step::at(&stat, &started, || {
        hold_ring(&fixture, &HOLDER.to_string(), RING, &registration());
    }));
    // The rounds of the second capture's second ring reading.
    steps.push(Step::at(&stat, &started, || close_ring(&fixture)));
    steps.extend(listed(RING_ROUNDS - 2));
    steps.push(Step::at(&stat, &started, || {
        enter_with_ring(&fixture, entry);
    }));
    let count = steps.len();
    let unanswered = matches!(entry, Entry::Process);
    bound(&fixture, steps).refused_at_the_second_capture(&fixture, count, &sighted, unanswered);
}

#[test]
fn a_bind_refuses_a_namespace_a_ring_of_a_process_entered_behind_its_last_ring_rounds_holds() {
    ringed_behind_the_rounds_of_the_second_capture(Entry::Process);
}

#[test]
fn a_bind_refuses_a_namespace_a_ring_of_a_thread_entered_behind_its_last_ring_rounds_holds() {
    ringed_behind_the_rounds_of_the_second_capture(Entry::Thread);
}

/// The ring history at the early check. Before the bind begins, the host
/// has copied the table of [`HOLDER`], whose ring holds the namespace
/// registered, for a task, and the process has closed its ring. The host
/// enters the task, as `entry` states, behind the last listing of the
/// process table that the rounds of the early check's second ring reading
/// make: the two listings of its walk's rounds and three of that reading's
/// precede it. The early check admits the namespace, and the second
/// capture's first ring reading lists the task and reads its ring. The
/// second capture's read of `uptime` sights the bind's state.
fn ringed_behind_the_rounds_of_the_early_check(entry: Entry) {
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, &HOLDER.to_string(), RING, &registration());
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the process's ring alone is found"
    );
    close_ring(&fixture);
    let stat = (fixture.host.proc).join(format!("{HOLDER}/task/{HOLDER}/stat"));
    let started = fs::read_to_string(&stat).unwrap();
    let uptime = fixture.host.proc.join("uptime");
    let sighted = Mutex::new(None);
    let mut steps = vec![Step::at(&uptime, UPTIME, || ())];
    steps.extend((0..5).map(|_| Step::at(&stat, &started, || ())));
    steps.push(Step::at(&stat, &started, || {
        enter_with_ring(&fixture, entry);
    }));
    steps.push(Step::at(&uptime, UPTIME, || sight(&fixture, &sighted)));
    let count = steps.len();
    bound(&fixture, steps).refused_at_the_second_capture(&fixture, count, &sighted, false);
}

#[test]
fn a_ring_of_a_process_entered_behind_the_early_rounds_is_refused_at_the_second_capture() {
    ringed_behind_the_rounds_of_the_early_check(Entry::Process);
}

#[test]
fn a_ring_of_a_thread_entered_behind_the_early_rounds_is_refused_at_the_second_capture() {
    ringed_behind_the_rounds_of_the_early_check(Entry::Thread);
}
