use std::fs;
use std::os::unix::fs::symlink;

use super::holder;
use crate::paths::tests::Scratch;

#[test]
fn a_drive_is_held_by_udev_s_queue_or_by_a_process_that_opened_it_or_a_partition() {
    let scratch = Scratch::new("measure-host-held");
    let (proc, queue) = (scratch.0.join("proc"), scratch.0.join("queue"));
    let table = proc.join("71/fd");
    fs::create_dir_all(&table).expect("a process");
    fs::create_dir_all(proc.join("72")).expect("a process that ended");
    fs::create_dir_all(proc.join("self/fd")).expect("no process");
    let ask = || holder(&proc, &queue, "/dev/nvme0n1").expect("the tables read");
    symlink("/dev/nvme0n10", table.join("3")).expect("another drive");
    symlink("/dev/nvme0n1", proc.join("self/fd/3")).expect("an entry that is no process");
    assert_eq!(ask(), None);
    for held in ["/dev/nvme0n1", "/dev/nvme0n1p1"] {
        symlink(held, table.join("4")).expect("an open file");
        assert_eq!(ask().as_deref(), Some("process 71"), "{held}");
        fs::remove_file(table.join("4")).expect("its close");
    }
    fs::write(&queue, "").expect("the queue");
    assert_eq!(ask().as_deref(), Some("udev's queue of events"));
    let absent = holder(
        &scratch.0.join("absent"),
        &scratch.0.join("none"),
        "/dev/nvme0n1",
    );
    assert!(absent.is_err(), "a table that is not read is no free drive");
}
