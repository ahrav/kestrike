//! The host's route-step lock ([`RouteStepLock`]) in a release and in a
//! failed bind's rollback: its place among the locks a replay holds, and
//! its wait.
//!
//! ROUTE-STEP: a replay of the ENI's network state takes the lock last,
//! behind its owner lock and the ENI's device lock, holds it from ahead of
//! its route read to behind its last route command, and acquires no lock
//! under it. A replay that cannot take it runs no route read. A second
//! holder waits and goes on once the first lets go.
//!
//! The cases probe each regular file of the fixture's state directory and
//! device lock directory for a lock, so a lock the replay held on any
//! entry of either would show, and read the second holder's request as
//! waiting in `/proc/locks` ([`lock_requests`]).

use std::cell::RefCell;
use std::fs;
use std::io;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{bind_eni, new_binder};
use super::fixture::{
    Action, ENI_BDF, FakeKernel, FakeMetadata, Fixture, ROUTE_READ, lock_requests,
};
use super::lock::{LOCK_NAME, ROUTE_STEP_LOCK, RouteStepLock};
use super::replay_control::ahead_of;

/// The one route command a replay of the fixture's record runs: the last
/// command of its route batch.
const LAST_ROUTE: &str =
    "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev if6";
/// The last command of the address batch a replay of the fixture's record
/// runs ahead of the route-step lock.
const LAST_ADDRESS: &str = "ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6";
/// The bound of the second holder's wait and of the wait for it. Both end
/// at once in a run that goes as the case states.
const HELD: Duration = Duration::from_secs(60);

/// The names of the regular files of the fixture's state directory and
/// device lock directory that hold a lock, sorted. A file holds one where
/// a second open file of it is refused the lock.
fn locked(fixture: &Fixture) -> Vec<String> {
    let mut locked = Vec::new();
    for dir in [fixture.state_dir(), fixture.device_locks()] {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let refused =
                |file: fs::File| matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock));
            if entry.file_type().is_ok_and(|kind| kind.is_file())
                && fs::File::open(entry.path()).is_ok_and(refused)
            {
                locked.extend(entry.file_name().into_string());
            }
        }
    }
    locked.sort();
    locked
}

/// Runs `replay` on a binder of a fresh fixture and returns its answer
/// with the fixture's locked entries at four instants: ahead of the
/// route-step lock's acquisition, at the first listing of the route read,
/// at the last route command, and behind the replay's return.
fn watched<T>(replay: impl FnOnce(&Binder<FakeKernel>) -> T) -> (T, [Vec<String>; 4]) {
    let fixture = Rc::new(Fixture::new(4096));
    let binder = Rc::new(new_binder(&fixture));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let look = {
        let (fixture, seen) = (Rc::clone(&fixture), Rc::clone(&seen));
        move || seen.borrow_mut().push(locked(&fixture))
    };
    let ahead = ahead_of("routeStepLock", look.clone());
    let (rearmed, at_the_route) = (Rc::clone(&binder), look.clone());
    let at_the_read = move || {
        look();
        let last: (String, Action) = (LAST_ROUTE.to_owned(), Box::new(at_the_route));
        rearmed.kernel.during_run.replace(Some(last));
    };
    let first: (String, Action) = (ROUTE_READ[0].to_owned(), Box::new(at_the_read));
    binder.kernel.during_run.replace(Some(first));
    let answer = replay(&binder);
    drop(ahead);
    let mut seen = seen.take();
    seen.push(locked(&fixture));
    let instants = <[Vec<String>; 4]>::try_from(seen).unwrap_or_else(|seen| {
        panic!("premise: the replay passed each of its three instants once: {seen:?}")
    });
    (answer, instants)
}

/// What the fixture's locked entries read at the four instants of
/// [`watched`] where the route-step lock is taken last and nothing under
/// it: the owner lock and the ENI's device lock ahead of it, those two and
/// the route-step lock from the route read to the last route command, and
/// none behind the return.
fn taken_last() -> [Vec<String>; 4] {
    let ahead = vec![format!("{ENI_BDF}.lock"), LOCK_NAME.to_owned()];
    let under = [ahead.clone(), vec![ROUTE_STEP_LOCK.to_owned()]].concat();
    [ahead, under.clone(), under, Vec::new()]
}

/// A release takes the route-step lock with its owner lock and the ENI's
/// device lock held, holds the three from its route read to its last route
/// command with no other entry locked, and holds none once it returned.
#[test]
fn a_release_takes_the_route_step_lock_behind_its_other_locks_and_no_lock_under_it() {
    let (released, instants) = watched(|binder| {
        bind_eni(binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
        binder.release(&[]).map_err(|error| format!("{error:?}"))
    });
    assert_eq!(
        (released, instants),
        (Ok(()), taken_last()),
        "(the release's answer, the locked entries ahead of the route-step lock, at the route read, at the \
         last route command and behind the release)"
    );
}

/// A failed bind's rollback restores the ENI through the function a
/// release restores it through: its replay holds the route-step lock at
/// the same instants, behind the bind's owner lock and the ENI's device
/// lock. The bind's write of the ENI to `vfio-pci` fails behind the ENI's
/// unbind from `ena`.
#[test]
fn a_failed_bind_s_rollback_holds_the_route_step_lock_as_a_release_does() {
    let (failed, instants) = watched(|binder| {
        binder.kernel.fail.replace(Some("vfio-pci/bind"));
        let answer = bind_eni(binder, None, &FakeMetadata::new());
        matches!(answer, Err(BindError::Step { step: "bind", .. }))
    });
    assert_eq!(
        (failed, instants),
        (true, taken_last()),
        "(the bind fails at its driver step, the locked entries ahead of the route-step lock, at the route \
         read, at the last route command and behind the bind)"
    );
}

/// A release that cannot take the route-step lock fails its `network` step
/// behind the addresses: it makes no route read, runs no route command and
/// keeps the record, and its line names the lock and its directory ahead of
/// the error. A directory stands at the lock's entry, which no acquisition
/// opens as a lock file: the kernel answers `EISDIR` to its open for
/// writing.
#[test]
fn a_release_that_cannot_take_the_route_step_lock_fails_its_network_step_ahead_of_the_route_read() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
    let entry =
        fs::create_dir(fixture.device_locks().join(ROUTE_STEP_LOCK)).map_err(|error| error.kind());
    binder.kernel.runs.borrow_mut().clear();
    let answer = binder.release(&[]);
    let runs = binder.kernel.runs.borrow();
    let failed = matches!(
        &answer,
        Err(BindError::Step {
            step: "network",
            error: Some(_),
            ..
        })
    );
    let named = format!(
        "network failed: the route-step lock in {}: {}; device now ",
        fixture.device_locks().display(),
        io::Error::from_raw_os_error(libc::EISDIR)
    );
    let line = answer.as_ref().map_err(ToString::to_string);
    assert_eq!(
        (
            entry,
            failed,
            line.is_err_and(|line| line.starts_with(&named)),
            mappings_path(&fixture.state_dir()).exists(),
            runs.last().map(String::as_str),
            runs.iter().any(|run| run == ROUTE_READ[0]),
        ),
        (Ok(()), true, true, true, Some(LAST_ADDRESS), false),
        "(the directory made at the lock's entry, the release fails at its network step, its line names the \
         lock and its directory ahead of the kernel's error, the record kept, the last command run, a route \
         read among the commands): {answer:?} behind {runs:?}"
    );
}

/// A second holder's acquisition waits while the first holds the lock, and
/// returns the lock once the first lets go. The case reads the second
/// request as waiting in `/proc/locks` before it looks for an answer, so
/// an acquisition that refused at once, or that took the lock beside its
/// holder, shows as an answer ahead of the wait.
#[test]
fn a_second_holder_of_the_route_step_lock_waits_and_goes_on_once_the_first_ends() {
    let fixture = Fixture::new(4096);
    let locks = fixture.device_locks();
    let first = RouteStepLock::acquire(&locks).map_err(|error| error.kind());
    let (answer, answered) = mpsc::channel();
    let second = {
        let locks = locks.clone();
        thread::spawn(move || {
            let held = RouteStepLock::acquire(&locks);
            let _ = answer.send(held.as_ref().map(drop).map_err(io::Error::kind));
            held
        })
    };
    let until = Instant::now() + HELD;
    let waits = || lock_requests(&locks).contains(&(ROUTE_STEP_LOCK.to_owned(), true));
    let (mut ahead_of_the_wait, mut waited) = (None, false);
    while ahead_of_the_wait.is_none() && !waited && Instant::now() < until {
        waited = waits();
        if !waited {
            ahead_of_the_wait = answered.recv_timeout(Duration::from_millis(2)).ok();
        }
    }
    let while_held = answered.try_recv().ok();
    let taken = first.as_ref().map(drop).map_err(|kind| *kind);
    drop(first);
    let once_free = answered.recv_timeout(HELD).ok();
    drop(second.join());
    assert_eq!(
        (taken, ahead_of_the_wait, waited, while_held, once_free),
        (Ok(()), None, true, None, Some(Ok(()))),
        "(the first holder's acquisition, the second's answer ahead of its wait, its request waiting, its \
         answer while the first holds the lock, its answer once the first let go)"
    );
}
