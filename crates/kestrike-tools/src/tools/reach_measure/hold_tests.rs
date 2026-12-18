use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::{ended_by, whole};
use crate::paths::tests::Scratch;

/// The worker thread confines the `waitid` filter to one `ended_by` read.
#[test]
fn a_state_read_that_waitid_interrupts_at_every_call_reads_as_unknown() {
    let (sent, taken) = mpsc::channel();
    thread::spawn(move || {
        crate::process_support::call_answered(libc::SYS_waitid, libc::EINTR);
        let deadline = Instant::now() + Duration::from_secs(1);
        let _ = sent.send(ended_by(std::process::id(), deadline));
    });
    let answer = taken.recv_timeout(Duration::from_secs(10));
    assert_eq!(
        answer,
        Ok(None),
        "the read of a waitid that EINTR answers at each call"
    );
}

#[test]
fn an_empty_pass_is_taken_only_from_a_procfs_that_lists_every_process() {
    let scratch = Scratch::new("reach-hold");
    let root = "25 1 0:24 / / rw,relatime - xfs /dev/root rw";
    let proc = |options: &str| format!("26 25 0:25 / /proc rw,nosuid - proc proc {options}");
    let legs = [
        (vec![root.to_owned(), proc("rw")], true),
        (vec![proc("rw,hidepid=0")], true),
        (vec![proc("rw,hidepid=off,subset=pid")], true),
        (vec![proc("rw,hidepid=1")], true),
        (vec![proc("rw,hidepid=noaccess")], true),
        (vec![proc("rw,hidepid=invisible")], false),
        (vec![proc("rw,hidepid=2")], false),
        (vec![proc("rw,hidepid=ptraceable")], false),
        (vec![proc("rw,hidepid=4")], false),
        (vec![proc("rw,hidepid=noaccess,hidepid=invisible")], false),
        (vec![root.to_owned()], false),
        (
            vec![
                proc("rw"),
                "27 26 0:26 / /proc rw - tmpfs tmpfs rw".to_owned(),
            ],
            false,
        ),
        (
            vec![
                proc("rw,hidepid=invisible"),
                "27 26 0:26 / /proc rw - proc proc rw".to_owned(),
            ],
            true,
        ),
        (vec![proc("rw"), "28 25 0:27 / /x rw".to_owned()], false),
    ];
    for (at, (lines, accepted)) in legs.iter().enumerate() {
        let table = scratch.0.join(format!("mountinfo-{at}"));
        std::fs::write(&table, lines.join("\n") + "\n").expect("the table is written");
        let read = whole(&table);
        assert_eq!(read.is_ok(), *accepted, "{lines:?}: {read:?}");
    }
    let large = scratch.0.join("mountinfo-large");
    let line = proc("rw") + "\n";
    let count = (1 << 20) / line.len() + 1;
    std::fs::write(&large, line.repeat(count)).expect("the table is written");
    assert!(whole(&large).is_err(), "a table past its bound");
    assert!(whole(&scratch.0.join("absent")).is_err(), "an absent table");
}
