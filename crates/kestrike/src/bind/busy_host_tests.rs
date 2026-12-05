//! A host that starts ten tasks a second still gets an answer from the
//! in-use check.
//!
//! The count of entered tasks that `stat` reports moves with every task the
//! host enters, whichever process starts it, and the check reads no such
//! count: each reading ends with one wait and one closing pass, however
//! many tasks the host enters meanwhile, and has no answer only where that
//! pass lists a process its rounds lacked. So a namespace nothing
//! holds is admitted, and one a listed table holds is refused as in use,
//! on a host whose count never stands and whose new tasks no listing
//! names.
//! The fixture's count moves once every 100 ms while the check runs,
//! written beside the file and renamed over it, so every read finds a
//! whole count.

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use super::fixture::Fixture;
use super::identity::IdentityError;

/// The answer of one check of the fixture's namespace while the host's
/// count of entered tasks moves ten times a second.
fn checked_on_a_busy_host(fixture: &Fixture) -> Result<(), IdentityError> {
    let stat = fixture.host.proc.join("stat");
    let staged = fixture.host.proc.join("stat.staged");
    let ended = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut entered = 1u64;
            while !ended.load(Ordering::Acquire) {
                entered += 1;
                fs::write(&staged, format!("processes {entered}\n")).unwrap();
                fs::rename(&staged, &stat).unwrap();
                thread::sleep(Duration::from_millis(100));
            }
        });
        let answer = fixture.host.check_unused("nvme1n1").map(drop);
        ended.store(true, Ordering::Release);
        answer
    })
}

#[test]
fn an_unused_namespace_is_admitted_while_the_host_enters_ten_tasks_a_second() {
    let fixture = Fixture::new(4096);
    assert_eq!(checked_on_a_busy_host(&fixture), Ok(()));
}

#[test]
fn a_held_namespace_is_refused_as_in_use_while_the_host_enters_ten_tasks_a_second() {
    let fixture = Fixture::new(4096);
    fixture.open(4242, &fixture.host.dev.join("nvme1n1"));
    assert_eq!(
        checked_on_a_busy_host(&fixture),
        Err(IdentityError::InUse("nvme1n1".into()))
    );
}
