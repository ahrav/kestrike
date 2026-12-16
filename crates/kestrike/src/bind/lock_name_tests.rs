use std::fs;
use std::io;

use super::fixture::{BDF, Fixture};
use super::lock::DeviceLock;

#[test]
fn a_device_lock_excludes_a_second_holder_only_on_the_file_its_holder_locked() {
    let fixture = Fixture::new(4096);
    drop(fixture.lock_device("0000:00:1e.0"));
    let locks = fixture.device_locks();
    let first = DeviceLock::acquire(&locks, BDF).unwrap();
    let beside = DeviceLock::acquire(&locks, BDF)
        .map(drop)
        .map_err(|error| error.kind());
    fs::remove_file(locks.join(format!("{BDF}.lock"))).unwrap();
    let renamed = DeviceLock::acquire(&locks, BDF)
        .map(drop)
        .map_err(|error| error.kind());
    let elsewhere = fixture.root.join("second-lock-directory");
    let apart = DeviceLock::acquire(&elsewhere, BDF)
        .map(drop)
        .map_err(|error| error.kind());
    drop(first);
    drop(fixture);
    assert_eq!(beside, Err(io::ErrorKind::WouldBlock));
    assert_eq!(renamed, Ok(()), "a new file under the lock's name");
    assert_eq!(apart, Ok(()), "the same address under a second directory");
}
