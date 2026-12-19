//! At most one `Serving` holds the SIGTERM disposition: while one is live, a
//! second `Serving::start` panics before it installs a handler or clears the
//! live loop's close request, and a start after the first is dropped
//! succeeds. The live loop reads its close request through `Serving::keep`
//! and `Serving::signalled`, so a refused start leaves the loop ending on the
//! SIGTERM it took. The control runs the same steps with no second start.

use std::mem::MaybeUninit;
use std::panic::catch_unwind;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::serving::Serving;
use crate::exact_child::on_standard_error;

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
const MASKED: &str = "net::serving_tests::a_guard_opens_an_inherited_sigterm_block_and_blocks_sigterm_again_at_its_end_leaving_other_bits_as_the_thread_set_them";
const OPEN: &str =
    "net::serving_tests::a_guard_on_a_thread_with_sigterm_open_leaves_it_open_behind_its_end";
const PENDING: &str = "net::serving_tests::a_sigterm_pending_under_an_inherited_block_sets_the_request_by_the_install_s_return";
const UNBLOCK_REFUSED: &str = "net::serving_tests::a_refused_unblock_returns_its_errno_restores_the_inherited_action_and_releases_sigterm";
const ORDER: &str = "net::serving_tests::a_guard_s_end_restores_the_action_with_sigterm_blocked_again_and_ownership_held";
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

fn thread_mask() -> Vec<bool> {
    let mut mask = MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: With a null new set, `pthread_sigmask` only queries the calling thread's mask. `mask` provides writable
    // storage for one `sigset_t`, and `sigismember` reads it after the query succeeds.
    unsafe {
        assert_eq!(
            libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), mask.as_mut_ptr()),
            0
        );
        (1..=64)
            .map(|signal| libc::sigismember(mask.as_ptr(), signal) == 1)
            .collect()
    }
}

fn bit(signal: libc::c_int) -> usize {
    usize::try_from(signal - 1).expect("a signal number is positive")
}

fn thread_blocks(signal: libc::c_int) -> bool {
    thread_mask()[bit(signal)]
}

fn with(mut mask: Vec<bool>, signal: libc::c_int, blocked: bool) -> Vec<bool> {
    mask[bit(signal)] = blocked;
    mask
}

fn mask_one(how: libc::c_int, signal: libc::c_int) {
    // SAFETY: `only` returns an initialized set, and a null old mask is valid.
    assert_eq!(
        unsafe { libc::pthread_sigmask(how, &super::serving::only(signal), std::ptr::null_mut()) },
        0
    );
    assert_eq!(
        thread_blocks(signal),
        how == libc::SIG_BLOCK,
        "the fixture's mask change took effect on signal {signal}"
    );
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

/// The first SIGPIPE handler invocation to replace `UNSET` in `AT_SIGPIPE` records its SIGTERM query result until reset. `QUERY_FAILED` marks a failed query.
static AT_SIGPIPE: AtomicUsize = AtomicUsize::new(UNSET);
const UNSET: usize = usize::MAX;
const QUERY_FAILED: usize = usize::MAX - 1;

extern "C" fn record_sigterm_handler(_: libc::c_int) {
    // SAFETY: a zeroed `sigaction` is a valid out-parameter, and a null new action reads the disposition without changing it.
    let handler = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        match libc::sigaction(libc::SIGTERM, std::ptr::null(), &mut action) {
            0 => action.sa_sigaction,
            _ => QUERY_FAILED,
        }
    };
    let _ = AT_SIGPIPE.compare_exchange(UNSET, handler, Ordering::Relaxed, Ordering::Relaxed);
}

fn recording_at_sigpipe() -> (MaybeUninit<libc::sigaction>, MaybeUninit<libc::sigset_t>) {
    let mut previous = MaybeUninit::<libc::sigaction>::zeroed();
    let mut mask = MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: the handler calls `sigaction` and performs one atomic store, both async-signal-safe; `action`
    // is a zeroed `sigaction` filled before the call, and `previous` is writable storage for one `sigaction`.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction =
            record_sigterm_handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::sigemptyset(&mut action.sa_mask);
        assert_eq!(
            libc::sigaction(libc::SIGPIPE, &action, previous.as_mut_ptr()),
            0
        );
    }
    // SAFETY: `pipe` is a zeroed `sigset_t` that `sigemptyset` and `sigaddset` fill before the call, and
    // `mask` is writable storage for one `sigset_t`.
    unsafe {
        let mut pipe: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut pipe);
        libc::sigaddset(&mut pipe, libc::SIGPIPE);
        assert_eq!(
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &pipe, mask.as_mut_ptr()),
            0
        );
    }
    (previous, mask)
}

/// # Safety
///
/// `action` and `mask` are the storage one call of `recording_at_sigpipe` returned, unchanged, and the caller
/// runs on the thread that made that call.
unsafe fn set_sigpipe(action: &MaybeUninit<libc::sigaction>, mask: &MaybeUninit<libc::sigset_t>) {
    // SAFETY: `action` is the storage `sigaction` filled for SIGPIPE, and a null old action is valid.
    assert_eq!(
        unsafe { libc::sigaction(libc::SIGPIPE, action.as_ptr(), std::ptr::null_mut()) },
        0
    );
    // SAFETY: `mask` is the storage `pthread_sigmask` filled on this thread, and a null old mask is valid.
    assert_eq!(
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, mask.as_ptr(), std::ptr::null_mut()) },
        0
    );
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
    use std::io::{Read, Write};
    use std::os::fd::AsFd;
    crate::exact_child::run(REFUSING, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        dispose(libc::SIGINT, libc::SIG_DFL);
        dispose(libc::SIGHUP, libc::SIG_DFL);
        let inherited = sigterm_action();
        let (mut ready_reader, ready_writer) = std::io::pipe().unwrap();
        let (mut refused_reader, refused_writer) = std::io::pipe().unwrap();
        // The test drains each pipe after both starts return, so a panic report that exceeds the
        // remaining pipe capacity can block a start. The hook installed here discards the report.
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let ready = on_standard_error(ready_writer.as_fd(), || Serving::start(LIMIT));
        drop(ready_writer);
        let held = sigterm_action();
        let refused = on_standard_error(refused_writer.as_fd(), refused_start);
        drop(refused_writer);
        std::panic::set_hook(hook);
        let ready = ready.unwrap_or_else(|panic| {
            panic!(
                "a start onto a pipe panicked with `{}`",
                panic_message(panic.as_ref())
            )
        });
        assert_ne!(held.0, inherited.0, "the start onto a pipe holds SIGTERM");
        drop(ready);
        let message = refused.unwrap_or_else(|panic| {
            panic!(
                "a refused start's check panicked with `{}`",
                panic_message(panic.as_ref())
            )
        });
        assert!(
            message.contains(OWNERSHIP),
            "the start beside the live guard panicked with `{message}`"
        );
        let mut line = String::new();
        ready_reader.read_to_string(&mut line).unwrap();
        assert_eq!(
            line, "owner serving until 600s or SIGTERM, SIGINT, SIGHUP\n",
            "the start writes its ready mark to descriptor 2"
        );
        let mut refused_text = String::new();
        refused_reader.read_to_string(&mut refused_text).unwrap();
        assert!(
            !refused_text.contains("owner serving until"),
            "a start refused its install writes no ready mark: `{refused_text}`"
        );

        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let (reader, gone) = std::io::pipe().unwrap();
        drop(reader);
        for (target, errno) in [(full.as_fd(), libc::ENOSPC), (gone.as_fd(), libc::EPIPE)] {
            // A write to a pipe whose read end is closed raises SIGPIPE on the writing thread, which
            // `recording_at_sigpipe` unblocks there, so `record_sigterm_handler` runs inside the
            // start's write of its line.
            let piped = (errno == libc::EPIPE).then(recording_at_sigpipe);
            let started = on_standard_error(target, || {
                let refusal = std::io::stderr()
                    .write(b"x")
                    .err()
                    .and_then(|error| error.raw_os_error());
                AT_SIGPIPE.store(UNSET, Ordering::Relaxed);
                (refusal, Serving::start(LIMIT))
            });
            let at_write = AT_SIGPIPE.load(Ordering::Relaxed);
            if let Some((action, mask)) = &piped {
                // SAFETY: `action` and `mask` refer to the unchanged pair that `recording_at_sigpipe` returned on this thread.
                unsafe { set_sigpipe(action, mask) };
            }
            let (refusal, serving) = started.unwrap_or_else(|panic| {
                panic!(
                    "the start panicked with `{}`",
                    panic_message(panic.as_ref())
                )
            });
            assert_eq!(refusal, Some(errno), "standard error refused the write");
            if piped.is_some() {
                assert_eq!(
                    at_write, held.0,
                    "the handler the guard holds stood for SIGTERM at the start's first write"
                );
            }
            assert_eq!(
                sigterm_action(),
                held,
                "errno {errno}: the returned guard holds the action the start onto a pipe held"
            );
            drop(serving);
            assert_eq!(
                sigterm_action(),
                inherited,
                "errno {errno}: the guard's drop restores the inherited action"
            );
        }
    });
}

#[test]
fn a_refused_install_returns_its_errno_and_leaves_sigterm_for_a_later_install() {
    crate::exact_child::run(REFUSED, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        let inherited = sigterm_action();
        mask_one(libc::SIG_BLOCK, libc::SIGUSR1);
        let before = thread_mask();
        let refused = Serving::installed_on(libc::SIGKILL).map(drop);
        assert_eq!(
            refused.map_err(|error| error.raw_os_error()),
            Err(Some(libc::EINVAL))
        );
        assert_eq!(
            thread_mask(),
            before,
            "the refused install left the thread's mask as it was"
        );
        assert_eq!(sigterm_action(), inherited);
        mask_one(libc::SIG_UNBLOCK, libc::SIGTERM);
        let later = Serving::try_installed().expect("the refused install released SIGTERM");
        let held = sigterm_action();
        assert_ne!(held.0, inherited.0, "the later install holds SIGTERM");
        mask_one(libc::SIG_BLOCK, libc::SIGTERM);
        let blocked = thread_mask();
        assert!(blocked[bit(libc::SIGTERM)], "the premise: SIGTERM blocked");
        let beside = Serving::try_installed().map(drop);
        assert_eq!(
            beside.map_err(|error| (error.raw_os_error(), error.to_string())),
            Err((None, OWNERSHIP.to_owned()))
        );
        assert_eq!(
            thread_mask(),
            blocked,
            "the install refused beside the live guard left SIGTERM blocked"
        );
        assert_eq!(sigterm_action(), held);
        drop(later);
        assert_eq!(
            thread_mask(),
            blocked,
            "the later guard's end left the thread's mask as the thread set it"
        );
        assert_eq!(sigterm_action(), inherited);
        answered(libc::SYS_rt_sigaction, libc::SIGTERM, REFUSED_EPERM);
        let refused = Serving::try_installed().map(drop);
        assert_eq!(
            refused.map_err(|error| error.raw_os_error()),
            Err(Some(libc::EPERM))
        );
        assert_eq!(
            thread_mask(),
            blocked,
            "a sigaction refused under a blocked SIGTERM left the thread's mask as it was"
        );
    });
}

#[test]
fn a_guard_installed_on_a_second_signal_restores_that_signal_at_its_drop() {
    crate::exact_child::run(SECOND, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        reinstall_inherited(libc::SIGUSR1);
        let (term, user) = (sigterm_action(), action_of(libc::SIGUSR1));
        mask_one(libc::SIG_BLOCK, libc::SIGUSR1);
        mask_one(libc::SIG_UNBLOCK, libc::SIGTERM);
        let before = thread_mask();
        let guard = Serving::installed_on(libc::SIGUSR1).unwrap();
        assert_ne!(
            action_of(libc::SIGUSR1).0,
            user.0,
            "the guard holds SIGUSR1"
        );
        assert_eq!(sigterm_action(), term);
        assert_eq!(
            thread_mask(),
            with(before.clone(), libc::SIGUSR1, false),
            "the guard opened SIGUSR1 alone and left SIGTERM open"
        );
        drop(guard);
        assert_eq!(action_of(libc::SIGUSR1), user);
        assert_eq!(sigterm_action(), term);
        assert_eq!(
            thread_mask(),
            before,
            "the guard's end blocked SIGUSR1 again and left SIGTERM open"
        );
    });
}

#[test]
fn a_guard_opens_an_inherited_sigterm_block_and_blocks_sigterm_again_at_its_end_leaving_other_bits_as_the_thread_set_them()
 {
    crate::exact_child::run(MASKED, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        let inherited = sigterm_action();
        mask_one(libc::SIG_BLOCK, libc::SIGUSR1);
        mask_one(libc::SIG_UNBLOCK, libc::SIGUSR2);
        mask_one(libc::SIG_BLOCK, libc::SIGTERM);
        assert!(thread_blocks(libc::SIGTERM), "the premise: SIGTERM blocked");
        let before = thread_mask();
        let guard = Serving::try_installed().unwrap();
        assert!(
            !thread_blocks(libc::SIGTERM),
            "the live guard opened SIGTERM on its thread"
        );
        assert!(
            !Serving::requested(),
            "no SIGTERM was pending, so the install leaves the request clear"
        );
        assert_eq!(
            thread_mask(),
            with(before, libc::SIGTERM, false),
            "the install opened SIGTERM alone and left SIGUSR1 blocked"
        );
        mask_one(libc::SIG_UNBLOCK, libc::SIGUSR1);
        mask_one(libc::SIG_BLOCK, libc::SIGUSR2);
        let live = thread_mask();
        drop(guard);
        assert!(
            thread_blocks(libc::SIGTERM),
            "the guard's end blocked SIGTERM again"
        );
        assert!(
            thread_blocks(libc::SIGUSR2),
            "the guard's end left the thread's own block of SIGUSR2"
        );
        assert_eq!(
            thread_mask(),
            with(live, libc::SIGTERM, true),
            "the guard's end blocked SIGTERM alone and left SIGUSR1 open"
        );
        assert_eq!(sigterm_action(), inherited);
    });
}

#[test]
fn a_guard_on_a_thread_with_sigterm_open_leaves_it_open_behind_its_end() {
    crate::exact_child::run(OPEN, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        let inherited = sigterm_action();
        mask_one(libc::SIG_UNBLOCK, libc::SIGTERM);
        mask_one(libc::SIG_BLOCK, libc::SIGUSR1);
        mask_one(libc::SIG_UNBLOCK, libc::SIGUSR2);
        let before = thread_mask();
        assert!(
            !before[bit(libc::SIGTERM)] && before[bit(libc::SIGUSR1)],
            "the premise: SIGTERM open and SIGUSR1 blocked"
        );
        let guard = Serving::try_installed().unwrap();
        assert!(
            !thread_blocks(libc::SIGTERM),
            "the live guard keeps SIGTERM open"
        );
        mask_one(libc::SIG_BLOCK, libc::SIGUSR2);
        drop(guard);
        assert_eq!(
            thread_mask(),
            with(before, libc::SIGUSR2, true),
            "the guard's end leaves SIGTERM open, SIGUSR1 blocked and the thread's block of SIGUSR2"
        );
        assert_eq!(sigterm_action(), inherited);
    });
}

#[test]
fn a_sigterm_pending_under_an_inherited_block_sets_the_request_by_the_install_s_return() {
    crate::exact_child::run(PENDING, DEADLINE, || {
        reinstall_inherited(libc::SIGTERM);
        let inherited = sigterm_action();
        mask_one(libc::SIG_BLOCK, libc::SIGTERM);
        // SAFETY: `libc::raise` targets the calling thread, whose mask keeps SIGTERM pending.
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        let guard = Serving::try_installed().unwrap();
        assert!(
            Serving::requested(),
            "the pending SIGTERM set the request by the install's return"
        );
        assert!(
            !thread_blocks(libc::SIGTERM),
            "the live guard opened SIGTERM on its thread"
        );
        drop(guard);
        assert!(thread_blocks(libc::SIGTERM));
        assert_eq!(sigterm_action(), inherited);
    });
}

const REFUSED_EPERM: u32 = libc::SECCOMP_RET_ERRNO | (libc::EPERM as u32 & libc::SECCOMP_RET_DATA);

/// The calling thread's seccomp filter returns `verdict` for each system call `call` whose first
/// argument is `first` and allows every other system call.
fn answered(call: libc::c_long, first: libc::c_int, verdict: u32) {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    };
    let equal = |k: u32, jt: u8, jf: u8| libc::sock_filter {
        code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
        jt,
        jf,
        k,
    };
    // `seccomp_data` holds the system call's number at offset 0 and the low word of its first
    // argument at offset 16 on little-endian x86-64 and aarch64.
    let filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        equal(call as u32, 0, 3),
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 16),
        equal(first as u32, 0, 1),
        statement(libc::BPF_RET, verdict),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
    ];
    crate::seccomp::install(&filter, 0);
}

#[test]
fn a_refused_unblock_returns_its_errno_restores_the_inherited_action_and_releases_sigterm() {
    crate::exact_child::run(UNBLOCK_REFUSED, DEADLINE, || {
        // SAFETY: `planted` is a zeroed `sigaction` filled before the call, and a null old action is valid.
        unsafe {
            let mut planted: libc::sigaction = std::mem::zeroed();
            planted.sa_sigaction =
                record_sigterm_handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
            planted.sa_flags = libc::SA_NODEFER;
            libc::sigemptyset(&mut planted.sa_mask);
            libc::sigaddset(&mut planted.sa_mask, libc::SIGUSR1);
            assert_eq!(
                libc::sigaction(libc::SIGTERM, &planted, std::ptr::null_mut()),
                0
            );
        }
        let inherited = sigterm_action();
        mask_one(libc::SIG_UNBLOCK, libc::SIGTERM);
        mask_one(libc::SIG_BLOCK, libc::SIGUSR1);
        answered(libc::SYS_rt_sigprocmask, libc::SIG_UNBLOCK, REFUSED_EPERM);
        for install in ["first", "second", "third", "fourth"] {
            if install == "third" {
                mask_one(libc::SIG_BLOCK, libc::SIGTERM);
            }
            let before = thread_mask();
            let refused = Serving::try_installed().map(drop);
            assert_eq!(
                refused.map_err(|error| (error.raw_os_error(), error.to_string())),
                Err((
                    Some(libc::EPERM),
                    std::io::Error::from_raw_os_error(libc::EPERM).to_string()
                )),
                "the {install} install returns the refused unblock's error number"
            );
            assert_eq!(
                sigterm_action(),
                inherited,
                "the {install} install's rollback restored the inherited action"
            );
            assert_eq!(
                thread_mask(),
                before,
                "the {install} install left the thread's mask as it was"
            );
        }
    });
}

static AT_RESTORE: AtomicUsize = AtomicUsize::new(UNSET);

extern "C" fn record_restore(_: libc::c_int, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
    // SAFETY: the kernel passes the `ucontext_t` of the trapped call, and `sigismember` reads the thread's mask at that call from its `uc_sigmask`.
    let blocked = unsafe {
        let mask = &raw const (*context.cast::<libc::ucontext_t>()).uc_sigmask;
        libc::sigismember(mask, libc::SIGTERM) == 1
    };
    let owned =
        Serving::installed_on(libc::SIGKILL).is_err_and(|held| held.raw_os_error().is_none());
    AT_RESTORE.store(
        usize::from(blocked) | usize::from(owned) << 1,
        Ordering::Relaxed,
    );
}

#[test]
fn a_guard_s_end_restores_the_action_with_sigterm_blocked_again_and_ownership_held() {
    crate::exact_child::run(ORDER, DEADLINE, || {
        mask_one(libc::SIG_BLOCK, libc::SIGTERM);
        let guard = Serving::try_installed().unwrap();
        // SAFETY: `action` is a zeroed `sigaction` filled before the call, and a null old action is valid. The trap raises
        // SIGSYS on this thread when the guard calls `rt_sigaction` for SIGTERM.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = record_restore as extern "C" fn(_, _, _) as libc::sighandler_t;
            action.sa_flags = libc::SA_SIGINFO;
            libc::sigemptyset(&mut action.sa_mask);
            assert_eq!(
                libc::sigaction(libc::SIGSYS, &action, std::ptr::null_mut()),
                0
            );
        }
        answered(
            libc::SYS_rt_sigaction,
            libc::SIGTERM,
            libc::SECCOMP_RET_TRAP,
        );
        drop(guard);
        assert_eq!(
            AT_RESTORE.load(Ordering::Relaxed),
            0b11,
            "the end's restore ran with SIGTERM blocked again (bit 0) and ownership held (bit 1)"
        );
    });
}

const TERMINAL_TAKEN: &str = "net::serving_tests::a_start_takes_sigint_and_sighup_and_its_drop_restores_their_inherited_actions";
const TERMINAL_IGNORED: &str =
    "net::serving_tests::a_start_leaves_an_ignored_sigint_and_sighup_ignored";
const TERMINAL_ASKED: &str =
    "net::serving_tests::a_sigint_under_a_start_sets_the_request_and_asked_names_the_first_signal";

fn dispose(signal: libc::c_int, disposition: libc::sighandler_t) {
    // SAFETY: Each caller passes `SIG_IGN` or `SIG_DFL`; `libc::signal` treats both as built-in dispositions.
    assert_ne!(unsafe { libc::signal(signal, disposition) }, libc::SIG_ERR);
}

#[test]
fn a_start_takes_sigint_and_sighup_and_its_drop_restores_their_inherited_actions() {
    crate::exact_child::run(TERMINAL_TAKEN, DEADLINE, || {
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            dispose(signal, libc::SIG_DFL);
            reinstall_inherited(signal);
        }
        let (int, hup) = (action_of(libc::SIGINT), action_of(libc::SIGHUP));
        let guard = Serving::start(LIMIT);
        let held = sigterm_action();
        assert_eq!(
            action_of(libc::SIGINT),
            held,
            "SIGINT holds the close handler"
        );
        assert_eq!(
            action_of(libc::SIGHUP),
            held,
            "SIGHUP holds the close handler"
        );
        drop(guard);
        assert_eq!(action_of(libc::SIGINT), int);
        assert_eq!(action_of(libc::SIGHUP), hup);
    });
}

#[test]
fn a_start_leaves_an_ignored_sigint_and_sighup_ignored() {
    crate::exact_child::run(TERMINAL_IGNORED, DEADLINE, || {
        dispose(libc::SIGINT, libc::SIG_IGN);
        dispose(libc::SIGHUP, libc::SIG_IGN);
        let (int, hup) = (action_of(libc::SIGINT), action_of(libc::SIGHUP));
        let guard = Serving::start(LIMIT);
        assert_eq!(action_of(libc::SIGINT), int);
        assert_eq!(action_of(libc::SIGHUP), hup);
        // SAFETY: both signals are ignored, so raising them on this thread runs no handler.
        unsafe {
            assert_eq!(libc::raise(libc::SIGINT), 0);
            assert_eq!(libc::raise(libc::SIGHUP), 0);
        }
        assert!(!Serving::requested(), "an ignored signal asks for no close");
        drop(guard);
        assert_eq!(action_of(libc::SIGINT), int);
        assert_eq!(action_of(libc::SIGHUP), hup);
    });
}

#[test]
fn a_sigint_under_a_start_sets_the_request_and_asked_names_the_first_signal() {
    crate::exact_child::run(TERMINAL_ASKED, DEADLINE, || {
        for (first, second, name) in [
            (libc::SIGINT, libc::SIGTERM, "SIGINT"),
            (libc::SIGHUP, libc::SIGINT, "SIGHUP"),
            (libc::SIGTERM, libc::SIGHUP, "SIGTERM"),
        ] {
            dispose(libc::SIGINT, libc::SIG_DFL);
            dispose(libc::SIGHUP, libc::SIG_DFL);
            let mut guard = Serving::start(LIMIT);
            assert!(!Serving::requested());
            assert!(guard.keep());
            // SAFETY: `Serving::start` installed the close handler for `first` and `second` on this thread.
            assert_eq!(unsafe { libc::raise(first) }, 0);
            assert!(Serving::requested(), "{name} set the close request");
            assert_eq!(Serving::asked(), name);
            // SAFETY: as above.
            assert_eq!(unsafe { libc::raise(second) }, 0);
            assert_eq!(Serving::asked(), name, "the first signal's name stays");
            assert!(!guard.keep(), "the loop ends on the request");
            assert!(guard.signalled());
            drop(guard);
        }
    });
}
