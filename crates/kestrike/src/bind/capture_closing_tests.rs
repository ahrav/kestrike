//! A bind checks its namespace twice, and the check before the driver move
//! is the one that makes closing passes.
//!
//! The early check ends each of its readings with the rounds, which read
//! the tables of the tasks the process table lists. A namespace held only
//! in the copy of a table whose task the host has yet to enter passes it.
//! The bind then takes its device locks and publishes its record, and the
//! second capture, which precedes the controller's move, makes the whole
//! check: its walk and both of its ring readings follow their rounds with
//! closing passes. So a holder the host enters behind the rounds of either
//! check is refused there with `InUse`, before any driver write, and the
//! bind removes its record and releases its locks.
//!
//! Each history of a holder that the host enters late, behind the rounds
//! of a check, is one of `entering_task_tests` or `entering_ring_tests`,
//! played at one of a whole bind's two checks. The case of a ring whose
//! slot is a root alone has another history, which neither module
//! scripts: a holder that the process table lists from the start takes a
//! ring at the second capture's first count of entered tasks and closes
//! it at that capture's second. The histories script the host's steps at
//! the check's own reads, as those modules do. The early check reads no
//! count of entered tasks, so the
//! first read of the process table's `stat` is the second capture's, and a
//! step there sees what the bind has done by then.
//!
//! In two cases the process table gains no task and its count of entered
//! tasks moves all the same: with the same player the count moves across
//! the first windows of the second capture's first ring reading and then
//! stands, and the bind goes through.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use super::binder::{BindError, BindRequest, Binder, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_volume, new_binder, observed, untouched};
use super::entering_task_tests::{ENTERED, ENTERED_TICK, Entry, HOLDER, Step, UPTIME, played};
use super::fixture::{BDF, FakeKernel, Fixture, VOLUME, hold_ring, ring_info};
use super::identity::IdentityError;
use super::kind::DeviceRequest;
use super::lock::{DeviceLock, OwnerLock};
use super::mappings::Mappings;
use super::tool_tests::refuse;
use super::walk::PLANTED_ENTRY;
use crate::exact_child;

/// The time a case's child has to end.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// The descriptor number the ring holds in each table of a ring history.
const RING: u32 = 3;
/// Counts of entered tasks the second capture reads before the rounds of
/// its second ring reading have ended, while no count moves: two of the
/// first ring reading and two of the walk.
const COUNTS_BEFORE_SECOND_RING_READING: usize = 4;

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
/// namespace's node open in it, and counts it.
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
    fixture.file("proc/stat", "processes 2\n");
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

/// Each pair has the same task counts and one device event. In one arm
/// the very first device sample already includes the event; in the other
/// it comes inside the last preflight's first process reading. The
/// budget of closing windows can admit the seventeenth window. The bind
/// retries the invalidated preflight once and binds on the retry.
#[test]
fn extending_the_first_ring_reading_does_not_renew_the_device_snapshot() {
    let mut rows = Vec::new();
    for moves in [15, 16] {
        for inside in [false, true] {
            let fixture = Fixture::new(4096);
            let seq = fixture.host.sys.join("kernel/uevent_seqnum");
            assert_eq!(fs::read_to_string(&seq).unwrap(), "7065\n");
            let first = if inside { "7065\n" } else { "7066\n" };
            let mut steps = vec![Step::at(&seq, first, || ())];
            let stat = fixture.host.proc.join("stat");
            let processes = |i| format!("processes {}\n", 1 + i);
            for i in 0..=moves {
                let seq = &seq;
                steps.push(Step::at(&stat, &processes(i), move || {
                    if inside && i == 1 {
                        fs::write(seq, "7066\n").unwrap();
                    }
                }));
            }
            // The first equal count ends the first ring reading; the walk
            // and the second ring reading each need two equal samples.
            steps.extend((0..5).map(|_| Step::at(&stat, &processes(moves), || ())));
            let binder = new_binder(&fixture);
            let manifest = Fixture::manifest_of(&binder.host);
            let request = BindRequest {
                device: Some(DeviceRequest::ebs(VOLUME)),
                eni: None,
                posture: ALLOWLISTED,
                wc: &manifest,
                others: &[],
            };
            let ((result, _, _, asked), made) = played(steps, || binder.bind_listed(&request));
            assert_eq!(fs::read_to_string(&seq).unwrap(), "7066\n");
            let answer = match result {
                Ok(_) => "bound",
                Err(BindError::Identity(IdentityError::Unverifiable(what))) => what,
                Err(error) => panic!("unexpected refusal: {error}"),
            };
            rows.push((
                made.checked_sub(1).expect("first device sample"),
                answer,
                asked.len(),
                untouched(&binder),
                mappings_path(&fixture.state_dir()).exists(),
            ));
        }
    }
    assert_eq!(
        rows,
        [
            (21, "bound", 0, false, true),
            (21, "bound", 1, false, true),
            (22, "bound", 0, false, true),
            (22, "bound", 1, false, true),
        ],
        "(steps the reads reached, answer, retries, no driver write, the record stands)"
    );
}

/// The count of entered tasks moves across each of the first sixteen
/// windows of the bind's first closing reading, the first ring reading of
/// the second capture, and stands from then on. A host that starts an
/// unrelated task in each of sixteen windows and none in the window
/// behind them shows the binder those sixteen rises and one quiet window.
/// A host's count need not stand beyond that window, since the walk
/// itself can start worker threads: it is the fixture that leaves the
/// last count in place for every later read. The fixture's
/// process table gains no task. The count behind the seventeenth window
/// equals the count ahead of it, which ends that reading, and the bind
/// goes through at its first try. `proc/stat` gives the count by the order
/// of the binder's own reads of it: the count ahead of the first window,
/// one more behind each of sixteen windows, and that last count at every
/// later read, of this bind and of a bind made again.
///
/// A binder whose closing reading gives up at sixteen windows that each
/// showed a moved count refuses this bind under the rings' moving label,
/// and binds when the same bind is made again, since the count stands by
/// then: a refusal that shows nothing of the namespace and that a retry
/// cures. Where the first bind is refused, the case makes the bind again,
/// with the same binder over the same fixture, and fails with the line
/// the tool prints for the refusal and with what the second bind did.
/// `extending_the_first_ring_reading_does_not_renew_the_device_snapshot`
/// holds the same bound for another reason, the device snapshot that a
/// longer first ring reading does not renew, and makes no second bind on
/// the same fixture.
#[test]
fn a_bind_over_a_count_that_moves_across_sixteen_windows_and_then_stands_binds_at_its_first_try() {
    let fixture = Fixture::new(4096);
    let stat = fixture.host.proc.join("stat");
    // The early check reads no count of entered tasks, so the first read
    // of `stat` is the count ahead of the second capture's first window,
    // and each of the sixteen reads behind it closes a window on a count
    // one above the count before it. The last step leaves its count at
    // the path as a plain file, which every later read finds.
    let steps: Vec<Step<'_>> = (1..=17)
        .map(|entered| Step::at(&stat, &format!("processes {entered}\n"), || ()))
        .collect();
    let counts = steps.len();
    let binder = new_binder(&fixture);
    let printed = |bound: Result<Mappings, BindError>| match bound {
        Ok(_) => "bound".to_owned(),
        Err(refusal) => format!("kestrike-bind: {refusal}"),
    };
    let ((first, again), made) = played(steps, || {
        let first = bind_volume(&binder, VOLUME, ALLOWLISTED);
        let again = (first.is_err()).then(|| bind_volume(&binder, VOLUME, ALLOWLISTED));
        (first, again)
    });
    assert_eq!(
        (printed(first), again.map(printed), made),
        ("bound".to_owned(), None, counts),
        "(the first bind, the same bind made again behind a refusal, counts the binds read \
         from the history)"
    );
}

impl Bound {
    /// Asserts that the second capture refused the namespace as in use and
    /// the bind rolled back: the bind's reads reached each of the
    /// history's `steps`, `sighted`, taken inside the second capture, shows
    /// the record published and the device lock held, and after the bind
    /// the record is gone, both locks are free and no driver file was
    /// written.
    fn refused_at_the_second_capture(
        &self,
        fixture: &Fixture,
        steps: usize,
        sighted: &Mutex<Sighted>,
    ) {
        assert!(
            matches!(
                &self.result,
                Err(BindError::Identity(IdentityError::InUse(device))) if device == "nvme1n1"
            ),
            "a namespace in use at every instant of the bind's last check: {:?}",
            self.result
        );
        self.rolled_back_at_the_second_capture(fixture, steps, sighted);
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::InUse("nvme1n1".into())),
            "premise: the entered task holds the namespace"
        );
    }

    /// Asserts that a bind the second capture refused rolled back: the
    /// bind's reads reached each of the history's `steps`, `sighted`,
    /// taken inside the second capture, shows the record published and
    /// the device lock held, and after the bind the record is gone, both
    /// locks are free, no driver file was written and no device call was
    /// made, so the refusal came ahead of the count of the namespace's open
    /// files.
    fn rolled_back_at_the_second_capture(
        &self,
        fixture: &Fixture,
        steps: usize,
        sighted: &Mutex<Sighted>,
    ) {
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
        super::fixture::acquired_once_free(&fixture.state_dir())
            .expect("the refused bind released its owner lock");
        assert!(
            untouched(&self.binder),
            "{:?}",
            self.binder.kernel.writes.borrow()
        );
        assert_eq!(
            *self.binder.kernel.disk.calls.borrow(),
            Vec::<String>::new(),
            "the refused bind made no device call"
        );
        assert_eq!(observed(fixture, BDF), (Some("nvme".into()), None));
    }
}

/// A wait behind a closing pass that the host refuses fails the reading
/// that made it, and the bind refuses as it does for any reading of its
/// second capture that has no answer. A filter answers the two sleep
/// calls of the thread that binds with `EPERM`, as a host's system call
/// policy can; the early check waits for no window, so the first wait is
/// the second capture's, behind the first closing pass of its first ring
/// reading. The bind refuses under the rings' unread label, with its
/// record published and its device lock held at that reading, and rolls
/// back: the record is gone, both locks are free and no driver file was
/// written. A wait that panicked would pass that rollback by and leave
/// the record, which refuses the next bind.
#[test]
fn a_bind_whose_closing_wait_the_host_refuses_is_refused_as_unread_and_rolls_back() {
    exact_child::run(
        "bind::capture_closing_tests::a_bind_whose_closing_wait_the_host_refuses_is_refused_as_unread_and_rolls_back",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            fixture.file(&format!("proc/{PLANTED_ENTRY}"), "");
            let sighted = Mutex::new(None);
            // The early check reads no count of entered tasks, so this read
            // of `stat` is the second capture's first count.
            let steps = vec![Step::at(
                &fixture.host.proc.join("stat"),
                "processes 1\n",
                || sight(&fixture, &sighted),
            )];
            let binder = new_binder(&fixture);
            let (result, made) = played(steps, || {
                refuse(libc::SYS_clock_nanosleep, libc::EPERM);
                refuse(libc::SYS_nanosleep, libc::EPERM);
                bind_volume(&binder, VOLUME, ALLOWLISTED)
            });
            let bound = Bound {
                result,
                made,
                binder,
            };
            assert!(
                matches!(
                    &bound.result,
                    Err(BindError::Identity(IdentityError::Unverifiable(
                        "rings-unread"
                    )))
                ),
                "a bind whose first closing wait the host refused: {:?}",
                bound.result
            );
            bound.rolled_back_at_the_second_capture(&fixture, 1, &sighted);
        },
    );
}

/// A ring whose table holds a slot whose text is `/` and no more shows the
/// check no name for that slot's file, which may be the namespace's node,
/// so a bind whose second capture meets such a ring refuses under the
/// rings' unread label and moves no driver. [`HOLDER`] takes the ring
/// behind the early check, at the second capture's first count of entered
/// tasks, and closes it at that capture's second count, so the first
/// closing pass of the capture's first ring reading reads it and no later
/// pass or reading does. The refused bind never takes that second count:
/// it refuses in that pass, with its record published and its device lock
/// held, and rolls back: the record is gone, both locks are free, no
/// driver file was written and no device call was made. Control: in the
/// same history a ring over another file leaves the bind, its record
/// published and its device lock held at the first count as well, to take
/// the second count, keep its record and write the driver's files.
#[test]
fn a_bind_whose_second_capture_meets_a_slot_that_is_a_root_alone_is_refused_as_unread() {
    let ringed = |slot: &str| {
        let fixture = Fixture::new(4096);
        fixture.process(HOLDER);
        let sighted = Mutex::new(None);
        let count = fixture.host.proc.join("stat");
        let steps = vec![
            Step::at(&count, "processes 1\n", || {
                sight(&fixture, &sighted);
                hold_ring(&fixture, &HOLDER.to_string(), RING, &ring_info(&[slot]));
            }),
            Step::at(&count, "processes 1\n", || close_ring(&fixture)),
        ];
        let bound = bound(&fixture, steps);
        (fixture, sighted, bound)
    };
    let (fixture, sighted, refused) = ringed("/");
    let answer =
        (refused.result.as_ref().map(drop)).map_err(|refusal| format!("kestrike-bind: {refusal}"));
    println!("a bind whose second capture met a ring's slot `/` answered {answer:?}");
    assert_eq!(
        answer,
        Err("kestrike-bind: identity: unverifiable what=rings-unread".to_owned()),
        "a bind beside a ring whose slot shows no name"
    );
    refused.rolled_back_at_the_second_capture(&fixture, 1, &sighted);

    let (fixture, sighted, bound) = ringed("/dev/null");
    assert!(
        bound.result.is_ok(),
        "control: a bind beside a ring over another file: {:?}",
        bound.result
    );
    assert_eq!(
        (bound.made, *sighted.lock().unwrap()),
        (2, Some((true, Err(io::ErrorKind::WouldBlock)))),
        "control: the ring stood from the second capture's first count to its second, record \
         published"
    );
    assert!(
        mappings_path(&fixture.state_dir()).exists() && !untouched(&bound.binder),
        "control: the bind kept its record and wrote the driver's files"
    );
    assert!(
        !bound.binder.kernel.disk.calls.borrow().is_empty(),
        "control: the bind counted the namespace's open files"
    );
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
/// behind the early check, beside the claim that check left. As the second
/// capture's walk begins, the host has copied the process's table for a
/// task and the process closes its descriptor. The host enters the task,
/// as `entry` states, behind the walk's second listing of the process
/// table, which ends the rounds, so only a closing pass reads its table.
fn held_behind_the_rounds_of_the_second_capture(entry: Entry) {
    let fixture = Fixture::new(4096);
    fixture.process(HOLDER);
    let (node, uptime, descriptor, stat) = walk_paths(&fixture);
    let started = fs::read_to_string(&stat).unwrap();
    let sighted = Mutex::new(None);
    let steps = vec![
        Step::at(&fixture.host.proc.join("stat"), "processes 1\n", || {
            sight(&fixture, &sighted);
            fixture.open(HOLDER, &node);
        }),
        Step::at(&uptime, UPTIME, || fs::remove_file(&descriptor).unwrap()),
        Step::at(&stat, &started, || ()),
        Step::at(&stat, &started, || enter(&fixture, entry, &node)),
    ];
    let count = steps.len();
    bound(&fixture, steps).refused_at_the_second_capture(&fixture, count, &sighted);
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
    bound(&fixture, steps).refused_at_the_second_capture(&fixture, count, &sighted);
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
/// it, and counts it.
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
    fixture.file("proc/stat", "processes 2\n");
}

/// The ring history at the second capture. Behind the second capture's
/// walk, a ring of [`HOLDER`] takes the namespace as a registered file. As
/// the second ring reading's rounds begin, the host has copied the
/// process's table for a task and the process closes its ring. The host
/// enters the task, as `entry` states, behind the last listing those
/// rounds make, so only that reading's closing pass reads the ring.
fn ringed_behind_the_rounds_of_the_second_capture(entry: Entry) {
    let fixture = Fixture::new(4096);
    fixture.process(HOLDER);
    let stat = (fixture.host.proc).join(format!("{HOLDER}/task/{HOLDER}/stat"));
    let started = fs::read_to_string(&stat).unwrap();
    let count = fixture.host.proc.join("stat");
    let sighted = Mutex::new(None);
    let mut steps = vec![Step::at(&count, "processes 1\n", || {
        sight(&fixture, &sighted);
    })];
    let still = 2..COUNTS_BEFORE_SECOND_RING_READING;
    steps.extend(still.map(|_| Step::at(&count, "processes 1\n", || ())));
    steps.push(Step::at(&count, "processes 1\n", || {
        hold_ring(&fixture, &HOLDER.to_string(), RING, &registration());
    }));
    // The reading's rounds list the process table four times: two runs of
    // two rounds, the second of which lists no new process.
    steps.push(Step::at(&stat, &started, || close_ring(&fixture)));
    steps.extend((0..2).map(|_| Step::at(&stat, &started, || ())));
    steps.push(Step::at(&stat, &started, || {
        enter_with_ring(&fixture, entry);
    }));
    let count = steps.len();
    bound(&fixture, steps).refused_at_the_second_capture(&fixture, count, &sighted);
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
    bound(&fixture, steps).refused_at_the_second_capture(&fixture, count, &sighted);
}

#[test]
fn a_ring_of_a_process_entered_behind_the_early_rounds_is_refused_at_the_second_capture() {
    ringed_behind_the_rounds_of_the_early_check(Entry::Process);
}

#[test]
fn a_ring_of_a_thread_entered_behind_the_early_rounds_is_refused_at_the_second_capture() {
    ringed_behind_the_rounds_of_the_early_check(Entry::Thread);
}
