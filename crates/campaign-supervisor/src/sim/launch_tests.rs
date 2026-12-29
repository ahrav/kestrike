use std::io::{self, Read};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use super::launch::{End, Interruptions, Launched, launch};
use crate::sys;

const ALONE: Duration = Duration::from_secs(60);
const EARLY: Duration = Duration::from_secs(5);

fn worker() -> sys::Passed {
    sys::Passed::new("/bin/true")
}

#[test]
fn a_worker_whose_wait_fails_is_retained_only_while_its_id_stays_its_own() {
    use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
    const ID: &str = "sim::launch_tests::\
        a_worker_whose_wait_fails_is_retained_only_while_its_id_stays_its_own";
    static ANSWER: AtomicI64 = AtomicI64::new(0);
    static SPARED: AtomicU64 = AtomicU64::new(0);
    let _processes = crate::store::fixture::processes();
    if !crate::store::fixture::enters_alone(ID, ALONE) {
        return;
    }
    let mut interruptions = Interruptions::block().unwrap();
    crate::sys::tests::answered(libc::SYS_wait4, |data| {
        let answer = ANSWER.load(Ordering::SeqCst);
        let named = i32::try_from(data.args[0]).is_ok_and(|pid| pid > 0)
            && data.args[0] != SPARED.load(Ordering::SeqCst);
        (answer != 0 && named).then_some(answer)
    });
    let root = std::path::Path::new("/");
    let watchdog = Duration::from_secs(30);
    let failed_with = |launched: &Launched, errno: i32| {
        let expected = io::Error::from_raw_os_error(errno).to_string();
        matches!(&launched.end, End::Failed(error) if error.to_string() == expected)
    };

    ANSWER.store(-i64::from(libc::EIO), Ordering::SeqCst);
    let failed = launch(worker(), root, watchdog, &mut interruptions);
    ANSWER.store(0, Ordering::SeqCst);
    let kept = crate::sys::tests::retained();
    assert!(failed_with(&failed, libc::EIO), "{failed:?}");
    assert_eq!(kept.len(), 1, "a worker whose wait failed is retained");
    assert_eq!(
        sys::exited(kept[0]).map_err(|error| error.raw_os_error()),
        Ok(true),
        "the retained worker {} is unreaped, so its ID stays its own",
        kept[0]
    );
    assert!(
        !failed.drained && failed.status.is_none(),
        "no group wait runs behind a worker's failed wait: {failed:?}"
    );

    SPARED.store(kept[0].into(), Ordering::SeqCst);
    ANSWER.store(-i64::from(libc::ECHILD), Ordering::SeqCst);
    let gone = launch(worker(), root, watchdog, &mut interruptions);
    ANSWER.store(0, Ordering::SeqCst);
    assert!(failed_with(&gone, libc::ECHILD), "{gone:?}");
    assert_eq!(
        crate::sys::tests::retained(),
        [0; 0],
        "the second spawn reaps the first worker, and a worker whose wait \
         reports ECHILD is no child to retain"
    );
    assert_eq!(
        sys::exited(kept[0]).map_err(|error| error.raw_os_error()),
        Err(Some(libc::ECHILD)),
        "the first worker is reaped"
    );
}

#[test]
fn a_worker_that_reports_its_hook_s_failure_is_drained_with_the_member_its_earlier_hook_forked() {
    use std::os::fd::AsRawFd;
    const ID: &str = "sim::launch_tests::\
        a_worker_that_reports_its_hook_s_failure_is_drained_with_the_member_its_earlier_hook_forked";
    let _processes = crate::store::fixture::processes();
    if !crate::store::fixture::enters_alone(ID, ALONE) {
        return;
    }
    let mut interruptions = Interruptions::block().unwrap();
    let (mut noted, note) = std::io::pipe().unwrap();
    let mut command = Command::new("/bin/true");
    crate::sys::tests::forks_a_group_member(&mut command, note.as_raw_fd());
    let command = crate::sys::tests::hooked(command);
    let absent = std::path::Path::new("/nonexistent/directory");
    let launched = launch(command, absent, Duration::from_secs(30), &mut interruptions);
    let mut group = [0; size_of::<libc::pid_t>()];
    noted.read_exact(&mut group).unwrap();
    let group = u32::try_from(libc::pid_t::from_ne_bytes(group)).unwrap();
    assert!(
        matches!(&launched.end, End::Failed(error) if error.raw_os_error() == Some(libc::ENOENT)),
        "{launched:?}"
    );
    assert!(launched.drained && launched.closed, "{launched:?}");
    assert!(
        !sys::group_alive(group).unwrap(),
        "a launch that reads drained leaves a process in the worker's group {group}"
    );
}

fn shell(script: &str) -> sys::Passed {
    let mut worker = sys::Passed::new("/bin/sh");
    worker.args(["-c", script]);
    worker
}

const WITH_A_STOPPED_MEMBER: &str = "sh -c 'kill -STOP $$' & echo $!";

#[test]
fn a_drain_reaps_each_adopted_member_by_its_own_id_ahead_of_its_leader() {
    use std::sync::Mutex;
    const ID: &str = "sim::launch_tests::\
        a_drain_reaps_each_adopted_member_by_its_own_id_ahead_of_its_leader";
    static WAITS: Mutex<Vec<i64>> = Mutex::new(Vec::new());
    let _processes = crate::store::fixture::processes();
    if !crate::store::fixture::enters_alone(ID, ALONE) {
        return;
    }
    let mut interruptions = Interruptions::block().unwrap();
    crate::sys::tests::reported(libc::SYS_wait4, |data| {
        WAITS.lock().unwrap().push(data.args[0].cast_signed());
    });
    let watchdog = Duration::from_secs(30);
    let worker = shell(WITH_A_STOPPED_MEMBER);
    let launched = launch(worker, Path::new("/"), watchdog, &mut interruptions);
    assert!(matches!(launched.end, End::Exited(0)), "{launched:?}");
    assert!(launched.drained && launched.closed, "{launched:?}");
    let member = String::from_utf8_lossy(&launched.stdout);
    let member: i64 = member.trim().parse().expect("the worker prints its member");
    let waits = WAITS.lock().unwrap().clone();
    let named = |pid: &i64| i64::from(*pid as i32);
    let waits: Vec<i64> = waits.iter().map(named).collect();
    assert!(
        waits.iter().all(|pid| *pid >= -1),
        "a wait names a process group: {waits:?}"
    );
    let own: Vec<i64> = waits.into_iter().filter(|pid| *pid > 0).collect();
    let reaped = own.iter().rposition(|pid| *pid == member);
    let leader = own.iter().position(|pid| *pid != member);
    assert!(
        reaped.is_some() && reaped < leader,
        "the member's reap by its ID comes ahead of its leader's: {own:?}"
    );
}

#[test]
fn a_worker_whose_wait_stays_interrupted_is_left_at_the_drain_s_bound_and_retained() {
    const ID: &str = "sim::launch_tests::\
        a_worker_whose_wait_stays_interrupted_is_left_at_the_drain_s_bound_and_retained";
    let _processes = crate::store::fixture::processes();
    if !crate::store::fixture::enters_alone(ID, ALONE) {
        return;
    }
    let mut interruptions = Interruptions::block().unwrap();
    crate::sys::tests::answered(libc::SYS_wait4, |data| {
        let named = i32::try_from(data.args[0]).is_ok_and(|pid| pid > 0);
        named.then_some(-i64::from(libc::EINTR))
    });
    let began = Instant::now();
    let watchdog = Duration::from_secs(30);
    let launched = launch(worker(), Path::new("/"), watchdog, &mut interruptions);
    let waited = began.elapsed();
    assert!(
        matches!(&launched.end, End::Failed(error) if error.kind() == io::ErrorKind::TimedOut),
        "{launched:?}"
    );
    assert!(
        !launched.drained && launched.status.is_none(),
        "{launched:?}"
    );
    assert!(
        waited >= Duration::from_secs(10) && waited < Duration::from_secs(30),
        "{waited:?}"
    );
    let kept = crate::sys::tests::retained();
    assert_eq!(kept.len(), 1, "the worker left at the bound is retained");
    assert_eq!(sys::exited(kept[0]).ok(), Some(true), "it is unreaped");
}

#[test]
fn a_drain_and_a_pipe_collection_whose_pause_is_refused_end_with_the_worker_retained() {
    use std::sync::atomic::{AtomicBool, Ordering};
    const ID: &str = "sim::launch_tests::\
        a_drain_and_a_pipe_collection_whose_pause_is_refused_end_with_the_worker_retained";
    static FAULTY: AtomicBool = AtomicBool::new(true);
    let _processes = crate::store::fixture::processes();
    if !crate::store::fixture::enters_alone(ID, ALONE) {
        return;
    }
    let mut interruptions = Interruptions::block().unwrap();
    crate::sys::tests::answered_each(&[libc::SYS_clock_nanosleep, libc::SYS_kill], |data| {
        if !FAULTY.load(Ordering::SeqCst) {
            return None;
        }
        let paused = libc::c_long::from(data.nr) == libc::SYS_clock_nanosleep;
        Some(if paused { -i64::from(libc::ECHILD) } else { 0 })
    });
    let watchdog = Duration::from_millis(100);
    let worker = shell("while :; do :; done");
    let began = Instant::now();
    let launched = launch(worker, Path::new("/"), watchdog, &mut interruptions);
    let spent = began.elapsed();
    FAULTY.store(false, Ordering::SeqCst);
    let kept = crate::sys::tests::retained();
    for worker in &kept {
        let killed = Command::new("kill")
            .args(["-KILL", &worker.to_string()])
            .status();
        assert!(killed.unwrap().success(), "premise: the case ends {worker}");
    }
    assert!(matches!(launched.end, End::Watchdog), "{launched:?}");
    assert!(
        !launched.drained && !launched.closed && launched.status.is_none(),
        "{launched:?}"
    );
    assert_eq!(kept.len(), 1, "the worker of the refused drain is retained");
    assert!(spent < EARLY, "a refused pause ends no loop: {spent:?}");
}

#[test]
fn a_member_that_stays_unreaped_at_a_refused_pause_leaves_the_launch_undrained() {
    use std::sync::atomic::{AtomicU64, Ordering};
    const ID: &str = "sim::launch_tests::\
        a_member_that_stays_unreaped_at_a_refused_pause_leaves_the_launch_undrained";
    static LEADER: AtomicU64 = AtomicU64::new(0);
    let _processes = crate::store::fixture::processes();
    if !crate::store::fixture::enters_alone(ID, ALONE) {
        return;
    }
    let mut interruptions = Interruptions::block().unwrap();
    crate::sys::tests::answered_each(&[libc::SYS_clock_nanosleep, libc::SYS_waitid], |data| {
        if libc::c_long::from(data.nr) == libc::SYS_clock_nanosleep {
            return Some(-i64::from(libc::EPERM));
        }
        let first = LEADER.compare_exchange(0, data.args[1], Ordering::SeqCst, Ordering::SeqCst);
        let leader = first.map_or_else(|held| held, |_| data.args[1]);
        (data.args[1] != leader).then_some(0)
    });
    let watchdog = Duration::from_secs(30);
    let worker = shell(WITH_A_STOPPED_MEMBER);
    let began = Instant::now();
    let launched = launch(worker, Path::new("/"), watchdog, &mut interruptions);
    let spent = began.elapsed();
    assert!(matches!(launched.end, End::Escaped), "{launched:?}");
    assert!(!launched.drained, "{launched:?}");
    assert!(
        launched.status.is_some(),
        "the leader is reaped: {launched:?}"
    );
    assert!(spent < EARLY, "a refused pause ends no loop: {spent:?}");
}

#[test]
fn a_member_that_the_listing_omits_leaves_the_launch_undrained() {
    const ID: &str =
        "sim::launch_tests::a_member_that_the_listing_omits_leaves_the_launch_undrained";
    let _processes = crate::store::fixture::processes();
    if !crate::store::fixture::enters_alone(ID, ALONE) {
        return;
    }
    let mut interruptions = Interruptions::block().unwrap();
    crate::sys::tests::answered(libc::SYS_getpgid, |data| {
        (data.args[0] != 0).then_some(-i64::from(libc::EACCES))
    });
    let watchdog = Duration::from_secs(30);
    let clean = launch(worker(), Path::new("/"), watchdog, &mut interruptions);
    assert!(
        matches!(clean.end, End::Exited(0)) && clean.drained,
        "{clean:?}"
    );
    let worker = shell(WITH_A_STOPPED_MEMBER);
    let launched = launch(worker, Path::new("/"), watchdog, &mut interruptions);
    assert!(matches!(launched.end, End::Escaped), "{launched:?}");
    assert!(
        !launched.drained && launched.closed && launched.status.is_some(),
        "{launched:?}"
    );
}
