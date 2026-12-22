use std::io::{self, Read};
use std::process::Command;
use std::time::Duration;

use super::launch::{End, Interruptions, Launched, launch};
use crate::sys;

const ALONE: Duration = Duration::from_secs(60);

fn worker() -> Command {
    Command::new("/bin/true")
}

#[test]
fn a_worker_whose_wait_fails_is_retained_only_while_its_id_stays_its_own() {
    use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
    const ID: &str = "sim::launch_tests::\
        a_worker_whose_wait_fails_is_retained_only_while_its_id_stays_its_own";
    static ANSWER: AtomicI64 = AtomicI64::new(0);
    static SPARED: AtomicU64 = AtomicU64::new(0);
    if !crate::store::fixture::processes() {
        return;
    }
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
    if !crate::store::fixture::processes() {
        return;
    }
    if !crate::store::fixture::enters_alone(ID, ALONE) {
        return;
    }
    let mut interruptions = Interruptions::block().unwrap();
    let (mut noted, note) = std::io::pipe().unwrap();
    let mut command = worker();
    crate::sys::tests::forks_a_group_member(&mut command, note.as_raw_fd());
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
