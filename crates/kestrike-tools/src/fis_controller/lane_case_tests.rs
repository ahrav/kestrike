use std::ffi::OsString;
use std::fs::File;
use std::io;

use super::{End, LaneCase, LaneStart, one_process, signalled};
use crate::fis_controller::{Case, Failure, Launch};
use crate::host_stop::{Delivered, Record};

fn reaped_behind_the_launcher() -> LaneCase {
    let log = File::open("/dev/null").expect("the log opens");
    let words = ["/bin/sh", "-c", "exit 0"].map(OsString::from);
    let case = LaneStart::new(Vec::new())
        .start(&Launch {
            words: &words,
            environment: &[],
            log: &log,
            reservation: None,
        })
        .expect("the case starts");
    let id = one_process(case.child.id()).expect("the case's id names one process");
    let mut status = 0;
    // SAFETY: `waitpid` writes the status through a pointer to a local `c_int`, which lives across
    // the call.
    let reaped = unsafe { libc::waitpid(id, &mut status, 0) };
    assert_eq!(reaped, id, "{}", io::Error::last_os_error());
    assert_eq!(case.end, End::Open, "the launcher has not looked");
    case
}

#[test]
fn a_signal_to_a_case_reaped_behind_the_launcher_marks_it_lost() {
    let mut case = reaped_behind_the_launcher();
    let refused = case.terminate().expect_err("the id names no process");
    assert_eq!(refused.raw_os_error(), Some(libc::ESRCH));
    assert_eq!(case.end, End::Lost, "SIGTERM marks the case lost");
    case.terminate().expect("a lost case is sent no signal");

    let mut case = reaped_behind_the_launcher();
    let delivered = Delivered::new();
    let Err(Failure::System(refused)) = case.kill(&mut Record::new(&delivered)) else {
        panic!("the id names no process");
    };
    assert_eq!(refused.errno(), Some(libc::ESRCH));
    assert_eq!(case.end, End::Lost, "SIGKILL marks the case lost");
    let looked = case.ended().expect_err("a lost case has no end to read");
    assert_eq!(looked.raw_os_error(), Some(libc::ECHILD));
}

#[test]
fn an_id_that_names_a_group_or_passes_pid_t_is_no_one_process() {
    for id in [0, u32::MAX, 1 << 31] {
        let refused = one_process(id).expect_err("the id is refused");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{id}");
    }
    assert_eq!(one_process(7).ok(), Some(7));
    assert_eq!(one_process(i32::MAX as u32).ok(), Some(i32::MAX));
}

/// A signal that fails with `ESRCH` marks the case lost and returns its error; one that is sent, or
/// that fails with another error, leaves the case open.
#[test]
fn a_signal_that_finds_no_process_marks_the_case_lost() {
    let mut end = End::Open;
    assert_eq!(signalled(&mut end, Ok(())).ok(), Some(()));
    assert_eq!(end, End::Open);
    let eperm = signalled(&mut end, Err(io::Error::from_raw_os_error(libc::EPERM)));
    assert_eq!(
        eperm.expect_err("the error stays").raw_os_error(),
        Some(libc::EPERM)
    );
    assert_eq!(end, End::Open);
    let esrch = signalled(&mut end, Err(io::Error::from_raw_os_error(libc::ESRCH)));
    assert_eq!(
        esrch.expect_err("the error stays").raw_os_error(),
        Some(libc::ESRCH)
    );
    assert_eq!(end, End::Lost);
}
