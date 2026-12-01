//! At most one `Serving` holds the SIGTERM disposition: while one is live, a
//! second `Serving::start` panics before it installs a handler or clears the
//! live loop's close request, and a start after the first is dropped
//! succeeds. The live loop reads its close request through `Serving::keep`
//! and `Serving::signalled`, so a refused start leaves the loop ending on the
//! SIGTERM it took. The control runs the same steps with no second start.

use std::panic::catch_unwind;
use std::time::Duration;

use super::serving::Serving;

/// The libtest ID of `a_second_start_beside_a_live_serving_panics_and_leaves_sigterm_as_it_was`, under which a child process runs that test's body.
const ID: &str =
    "net::serving_tests::a_second_start_beside_a_live_serving_panics_and_leaves_sigterm_as_it_was";
/// The libtest ID of `a_live_serving_that_took_sigterm_keeps_it_until_its_drop`, under which a child process runs that test's body.
const CONTROL: &str =
    "net::serving_tests::a_live_serving_that_took_sigterm_keeps_it_until_its_drop";
const REFUSED: &str = "net::serving_tests::a_refused_install_returns_its_errno_and_leaves_sigterm_for_a_later_install";
const SECOND: &str =
    "net::serving_tests::a_guard_installed_on_a_second_signal_restores_that_signal_at_its_drop";
const REFUSING: &str =
    "net::serving_tests::a_start_returns_its_guard_installed_when_standard_error_refuses_its_line";
const OWNERSHIP: &str = "one serving loop owns SIGTERM at a time";
/// Far past a child's deadline, so only a close request ends a loop.
const LIMIT: Duration = Duration::from_secs(600);
const DEADLINE: Duration = Duration::from_secs(30);

/// A SIGTERM action as comparable parts: handler, flags and the mask's membership of signals 1 through 64.
type Action = (libc::sighandler_t, libc::c_int, Vec<bool>);

/// The process's SIGTERM action as comparable parts: handler, flags and the mask's membership of signals 1 through 64, the signal range of x86-64 and aarch64 Linux.
fn sigterm_action() -> Action {
    action_of(libc::SIGTERM)
}

fn action_of(signal: libc::c_int) -> Action {
    // SAFETY: a zeroed `sigaction` is a valid out-parameter, a null new action reads the disposition without changing it, and `sigismember` reads the mask `sigaction` filled.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        assert_eq!(libc::sigaction(signal, std::ptr::null(), &mut action), 0);
        let mask = (1..=64)
            .map(|signal| libc::sigismember(&action.sa_mask, signal) == 1)
            .collect();
        (action.sa_sigaction, action.sa_flags, mask)
    }
}

/// Reinstalling the inherited action for `signal` includes any libc-added flags in the baseline for comparison after restoration. On x86_64, glibc adds a restorer flag.
fn reinstall_inherited(signal: libc::c_int) {
    // SAFETY: reads the process's action and installs the same action; a zeroed `sigaction` is a valid out-parameter.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        assert_eq!(libc::sigaction(signal, std::ptr::null(), &mut action), 0);
        assert_eq!(libc::sigaction(signal, &action, std::ptr::null_mut()), 0);
    }
}

/// A start that must be refused: its panic's message, with any `Serving` it built dropped.
fn refused_start() -> String {
    let panic = catch_unwind(|| Serving::start(LIMIT))
        .err()
        .expect("a second start beside a live Serving returned a second Serving");
    panic_message(panic.as_ref()).to_owned()
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> &str {
    panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or_default()
}

/// Runs `body` with descriptor 2 pointed at `target` and returns its result once descriptor 2 is restored, so a
/// caller's assertion failures after the call reach the original standard error. `body` must not unwind.
fn on_standard_error<R>(target: std::os::fd::BorrowedFd<'_>, body: impl FnOnce() -> R) -> R {
    use std::os::fd::AsRawFd;
    // SAFETY: descriptor 2 is open; `F_DUPFD_CLOEXEC` copies it to a new close-on-exec number this function owns.
    let saved = unsafe { libc::fcntl(2, libc::F_DUPFD_CLOEXEC, 0) };
    assert!(saved >= 0, "descriptor 2 is saved");
    // SAFETY: both descriptors are open, and `dup2` repoints descriptor 2, which no `OwnedFd` owns.
    assert_eq!(unsafe { libc::dup2(target.as_raw_fd(), 2) }, 2);
    let result = body();
    // SAFETY: `saved` is open, and `dup2` repoints descriptor 2 at it.
    let restored = unsafe { libc::dup2(saved, 2) };
    // SAFETY: `saved` is open and owned by this function alone.
    let closed = unsafe { libc::close(saved) };
    assert_eq!((restored, closed), (2, 0), "descriptor 2 is restored");
    result
}

/// A start in a process with no live `Serving`, which then takes one SIGTERM: the guard and the action read while it holds SIGTERM.
/// The premises of both tests are checked here: the start replaced the inherited handler with no request pending, and the raised SIGTERM set the close request and left the action alone.
fn live_serving_with_a_request(inherited: &Action) -> (Serving, Action) {
    let serving = Serving::start(LIMIT);
    let held = sigterm_action();
    assert_ne!(
        held.0, inherited.0,
        "the live Serving installed its handler"
    );
    assert!(
        !Serving::requested(),
        "a first start has no request pending"
    );
    // SAFETY: raises SIGTERM on this thread; the handler `Serving::start` installed, checked above, takes it.
    assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
    assert!(Serving::requested(), "the live loop saw its close request");
    assert_eq!(
        sigterm_action(),
        held,
        "taking SIGTERM leaves the action installed"
    );
    (serving, held)
}

/// The end of a live loop's turn and what follows it: the loop ends on its pending request, its drop restores `inherited`, and a later start installs `held`'s handler again with no request pending. Returns the later `Serving`, live.
fn turn_ends_and_a_later_start_owns(
    mut first: Serving,
    inherited: &Action,
    held: &Action,
) -> Serving {
    assert!(
        !first.keep(),
        "the live loop ends on its pending close request"
    );
    assert!(
        first.signalled(),
        "the live loop reports that SIGTERM ended it"
    );
    drop(first);
    assert_eq!(
        &sigterm_action(),
        inherited,
        "dropping the one Serving restores the inherited action"
    );
    assert!(
        Serving::requested(),
        "the request is still set when the later start runs, so the start is what clears it"
    );
    let later = Serving::start(LIMIT);
    assert_eq!(
        &sigterm_action(),
        held,
        "a start after the drop holds SIGTERM again"
    );
    assert!(!Serving::requested(), "a new loop starts with no request");
    later
}

/// In a process of its own, one live `Serving` holds SIGTERM: a second start panics with the ownership message and leaves the installed action and the live loop's pending close request as they were, twice over, and the live loop then ends on that request; dropping the first restores the inherited action, and a later start then succeeds, installs the same handler again and is the one owner in its turn.
#[test]
fn a_second_start_beside_a_live_serving_panics_and_leaves_sigterm_as_it_was() {
    crate::exact_child::run(ID, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        let inherited = sigterm_action();
        let (first, held) = live_serving_with_a_request(&inherited);

        for attempt in 0..2 {
            let message = refused_start();
            assert!(
                message.contains(OWNERSHIP),
                "attempt {attempt} panicked with `{message}`"
            );
            assert_eq!(
                sigterm_action(),
                held,
                "attempt {attempt}: the refused start left the SIGTERM action alone"
            );
            assert!(
                Serving::requested(),
                "attempt {attempt}: the refused start kept the live loop's close request"
            );
        }

        let mut later = turn_ends_and_a_later_start_owns(first, &inherited, &held);
        assert!(
            refused_start().contains(OWNERSHIP),
            "the later Serving is the one owner in its turn"
        );
        assert_eq!(
            sigterm_action(),
            held,
            "the start refused beside the later Serving left its action as it was"
        );
        assert!(
            !Serving::requested(),
            "the start refused beside the later Serving raised no request"
        );
        assert!(
            later.keep(),
            "the later Serving runs on: no request and no limit reached"
        );
        drop(later);
        assert_eq!(sigterm_action(), inherited);
    });
}

/// The control: the same steps with no start beside the live `Serving`. The action and the close request stay through two reads, the loop ends on the request, its drop restores the inherited action, and a later start installs the same handler with no request pending and runs on.
#[test]
fn a_live_serving_that_took_sigterm_keeps_it_until_its_drop() {
    crate::exact_child::run(CONTROL, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        let inherited = sigterm_action();
        let (first, held) = live_serving_with_a_request(&inherited);
        for read in 0..2 {
            assert_eq!(
                sigterm_action(),
                held,
                "read {read}: the action stays while the Serving lives"
            );
            assert!(
                Serving::requested(),
                "read {read}: the close request stays pending"
            );
        }
        let mut later = turn_ends_and_a_later_start_owns(first, &inherited, &held);
        assert!(
            later.keep(),
            "the later loop runs on: no request and no limit reached"
        );
        drop(later);
        assert_eq!(
            sigterm_action(),
            inherited,
            "the later Serving's drop restores the inherited action"
        );
    });
}

#[test]
fn a_start_returns_its_guard_installed_when_standard_error_refuses_its_line() {
    use std::io::Read;
    use std::os::fd::AsFd;
    crate::exact_child::run(REFUSING, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        let inherited = sigterm_action();
        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let (written, refusal, started) = on_standard_error(full.as_fd(), || {
            // SAFETY: the one-byte buffer lives across the call.
            let written = unsafe { libc::write(2, b"x".as_ptr().cast(), 1) };
            let refusal = std::io::Error::last_os_error().raw_os_error();
            (written, refusal, catch_unwind(|| Serving::start(LIMIT)))
        });
        assert_eq!(
            (written, refusal),
            (-1, Some(libc::ENOSPC)),
            "standard error refused the write"
        );
        let serving = started.unwrap_or_else(|panic| {
            panic!(
                "the start panicked with `{}`",
                panic_message(panic.as_ref())
            )
        });
        assert_ne!(
            sigterm_action().0,
            inherited.0,
            "the returned guard holds SIGTERM"
        );
        drop(serving);
        assert_eq!(
            sigterm_action(),
            inherited,
            "the guard's drop restores the inherited action"
        );

        let (mut reader, writer) = std::io::pipe().unwrap();
        let later = on_standard_error(writer.as_fd(), || catch_unwind(|| Serving::start(LIMIT)));
        drop(writer);
        drop(later.unwrap_or_else(|panic| {
            panic!(
                "a start onto a pipe panicked with `{}`",
                panic_message(panic.as_ref())
            )
        }));
        let mut line = String::new();
        reader.read_to_string(&mut line).unwrap();
        assert_eq!(
            line, "owner serving until 600s or SIGTERM\n",
            "the start writes its ready mark to descriptor 2"
        );
    });
}

#[test]
fn a_refused_install_returns_its_errno_and_leaves_sigterm_for_a_later_install() {
    crate::exact_child::run(REFUSED, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        let inherited = sigterm_action();
        let refused = Serving::installed_on(libc::SIGKILL).map(drop);
        assert_eq!(
            refused.map_err(|error| error.raw_os_error()),
            Err(Some(libc::EINVAL))
        );
        assert_eq!(sigterm_action(), inherited);
        let later = Serving::try_installed().expect("the refused install released SIGTERM");
        let held = sigterm_action();
        assert_ne!(held.0, inherited.0, "the later install holds SIGTERM");
        let beside = Serving::try_installed().map(drop);
        assert_eq!(
            beside.map_err(|error| (error.raw_os_error(), error.to_string())),
            Err((None, OWNERSHIP.to_owned()))
        );
        assert_eq!(sigterm_action(), held);
        drop(later);
        assert_eq!(sigterm_action(), inherited);
    });
}

#[test]
fn a_guard_installed_on_a_second_signal_restores_that_signal_at_its_drop() {
    crate::exact_child::run(SECOND, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        reinstall_inherited(libc::SIGUSR1);
        let (term, user) = (sigterm_action(), action_of(libc::SIGUSR1));
        let guard = Serving::installed_on(libc::SIGUSR1).unwrap();
        assert_ne!(
            action_of(libc::SIGUSR1).0,
            user.0,
            "the guard holds SIGUSR1"
        );
        assert_eq!(sigterm_action(), term);
        drop(guard);
        assert_eq!(action_of(libc::SIGUSR1), user);
        assert_eq!(sigterm_action(), term);
    });
}
