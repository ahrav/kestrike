use std::io;

use super::{End, one_process, signalled};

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
