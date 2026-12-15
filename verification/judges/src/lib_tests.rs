use super::*;

#[test]
fn the_installed_handler_records_the_judges_termination() {
    install();
    // SAFETY: `raise` takes a signal number; the handler `install` set records it.
    assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
    assert_eq!(STOP.load(Ordering::SeqCst), libc::SIGTERM);
    STOP.store(0, Ordering::SeqCst);
}

#[test]
fn each_outcome_exits_with_the_contracts_code() {
    let codes = [
        (Outcome::Credited, 0, "credited"),
        (Outcome::Mismatch, 1, "mismatch"),
        (Outcome::ToolFailure, 2, "tool-failure"),
        (Outcome::Incomplete, 3, "incomplete"),
    ];
    for (outcome, code, name) in codes {
        assert_eq!((outcome.code(), outcome.name()), (code, name));
    }
}
