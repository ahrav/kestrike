//! The cases test SIGINT, SIGHUP and SIGQUIT under a `Serving` guard and while a thread is parked in `hold`.

use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use super::serving::Serving;
use super::serving_tests::{
    REFUSED_EPERM, action_of, answered, dispose, mask_one, reinstall_inherited, thread_blocks,
    thread_mask,
};
use crate::exact_child::{self, ExactChild, Outcome, default_action, on_standard_error};
use crate::native::{ControllerSupervisor, Supervisor};
use crate::storage::device::connect::{HELD, hold};

const MODULE: &str = "net::serving_terminal_tests";
const LIMIT: Duration = Duration::from_secs(600);
const DEADLINE: Duration = Duration::from_secs(30);
const PROMPT: Duration = Duration::from_secs(10);
const SETTLED: Duration = Duration::from_millis(200);
const WHY: &str = "the case's park";
const NOTICE: &str = "kestrike: the case's park; custody stays held until the host is contained\n\
     kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them \
     proves the device contained\n";

fn id(name: &str) -> String {
    format!("{MODULE}::{name}")
}

fn defaults() {
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
        default_action(signal);
        reinstall_inherited(signal);
    }
}

fn handler_of(signal: libc::c_int) -> libc::sighandler_t {
    action_of(signal).0
}

fn sent(signal: libc::c_int) {
    assert!(
        !thread_blocks(signal),
        "premise: this thread leaves signal {signal} unblocked"
    );
    // SAFETY: `getpid` names the calling process, and `kill` takes both arguments by value.
    assert_eq!(unsafe { libc::kill(libc::getpid(), signal) }, 0);
    std::thread::sleep(SETTLED);
}

fn parking(ahead: impl FnOnce() + Send + 'static) -> mpsc::Receiver<String> {
    let (parked, park) = mpsc::channel();
    std::thread::spawn(move || {
        HELD.set(Some(Box::new(move |why: &str| {
            let _ = parked.send(why.to_owned());
        })));
        ahead();
        hold(WHY)
    });
    park
}

fn parked(park: &mpsc::Receiver<String>) {
    assert_eq!(
        park.recv_timeout(PROMPT).as_deref(),
        Ok(WHY),
        "the thread reaches its park"
    );
}

fn ignored() -> bool {
    [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT]
        .into_iter()
        .all(|signal| handler_of(signal) == libc::SIG_IGN)
}

fn standard_error_at(target: std::os::fd::BorrowedFd<'_>) -> OwnedFd {
    let saved = std::io::stderr().as_fd().try_clone_to_owned().unwrap();
    // SAFETY: `target` is a live descriptor, and `dup2` repoints descriptor 2 in this one-case child.
    assert_eq!(unsafe { libc::dup2(target.as_raw_fd(), 2) }, 2);
    saved
}

#[test]
fn a_guard_takes_sigint_and_sighup_and_its_drop_restores_the_action_each_had() {
    let id = id("a_guard_takes_sigint_and_sighup_and_its_drop_restores_the_action_each_had");
    exact_child::run(&id, DEADLINE, || {
        defaults();
        // SAFETY: `planted` is a zeroed `sigaction` filled before the call, and a null old action is valid.
        unsafe {
            let mut planted: libc::sigaction = std::mem::zeroed();
            planted.sa_sigaction = inherited as extern "C" fn(libc::c_int) as libc::sighandler_t;
            planted.sa_flags = libc::SA_NODEFER;
            libc::sigemptyset(&mut planted.sa_mask);
            libc::sigaddset(&mut planted.sa_mask, libc::SIGUSR1);
            assert_eq!(
                libc::sigaction(libc::SIGHUP, &planted, std::ptr::null_mut()),
                0
            );
        }
        mask_one(libc::SIG_BLOCK, libc::SIGINT);
        let before = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP].map(action_of);
        let mask = thread_mask();
        let guard = Serving::try_installed().unwrap();
        let held = action_of(libc::SIGTERM);
        assert_ne!(held.0, before[0].0, "the guard holds SIGTERM");
        assert_eq!(
            action_of(libc::SIGINT),
            held,
            "SIGINT has the close handler"
        );
        assert_eq!(
            action_of(libc::SIGHUP),
            held,
            "SIGHUP has the close handler"
        );
        assert_eq!(
            guard.banner(LIMIT),
            "owner serving until 600s or SIGTERM, SIGINT, SIGHUP"
        );
        let mut open = mask.clone();
        open[usize::try_from(libc::SIGINT - 1).unwrap()] = false;
        assert_eq!(
            thread_mask(),
            open,
            "the install opened SIGINT on its thread and changed no other bit of its mask"
        );
        // SAFETY: The guard installed the process-wide SIGINT handler and unblocked SIGINT on the calling
        // thread, which `raise` targets.
        assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
        assert!(
            Serving::requested(),
            "a SIGINT the banner names reaches the handler on a thread that had it blocked"
        );
        assert_eq!(Serving::asked(), "SIGINT");
        drop(guard);
        assert_eq!(
            [libc::SIGTERM, libc::SIGINT, libc::SIGHUP].map(action_of),
            before,
            "the drop restored the handler, the flags and the mask of each action"
        );
        assert_eq!(
            thread_mask(),
            mask,
            "the drop blocked SIGINT again and left SIGHUP open"
        );
    });
}

extern "C" fn inherited(_: libc::c_int) {}

#[test]
fn a_guard_leaves_an_ignored_sigint_or_sighup_ignored_and_its_banner_names_the_signals_it_took() {
    let id = id(
        "a_guard_leaves_an_ignored_sigint_or_sighup_ignored_and_its_banner_names_the_signals_it_took",
    );
    exact_child::run(&id, DEADLINE, || {
        defaults();
        let actions = || [libc::SIGINT, libc::SIGHUP].map(action_of);
        dispose(libc::SIGHUP, libc::SIG_IGN);
        let inherited = actions();
        let guard = Serving::try_installed().unwrap();
        assert_eq!(actions()[1], inherited[1], "SIGHUP stays ignored");
        assert_eq!(
            guard.banner(LIMIT),
            "owner serving until 600s or SIGTERM, SIGINT"
        );
        sent(libc::SIGHUP);
        assert!(!Serving::requested(), "an ignored SIGHUP requests no close");
        drop(guard);
        assert_eq!(actions(), inherited);

        dispose(libc::SIGINT, libc::SIG_IGN);
        let inherited = actions();
        let guard = Serving::try_installed().unwrap();
        assert_eq!(actions(), inherited, "both signals stay ignored");
        assert_eq!(guard.banner(LIMIT), "owner serving until 600s or SIGTERM");
        sent(libc::SIGINT);
        sent(libc::SIGHUP);
        assert!(!Serving::requested(), "an ignored signal requests no close");
        drop(guard);
        assert_eq!(actions(), inherited);
    });
}

#[test]
fn a_close_notice_names_the_first_signal_that_asked_and_a_later_signal_leaves_that_name() {
    use std::io::Read;
    let id =
        id("a_close_notice_names_the_first_signal_that_asked_and_a_later_signal_leaves_that_name");
    exact_child::run(&id, DEADLINE, || {
        for (first, second, name) in [
            (libc::SIGINT, libc::SIGTERM, "SIGINT"),
            (libc::SIGHUP, libc::SIGINT, "SIGHUP"),
            (libc::SIGTERM, libc::SIGHUP, "SIGTERM"),
        ] {
            defaults();
            let (mut reader, writer) = std::io::pipe().unwrap();
            let ran = on_standard_error(writer.as_fd(), || {
                let mut guard = Serving::start(LIMIT);
                assert!(guard.keep(), "{name}: no signal has asked");
                // SAFETY: the guard installed a handler for `first`.
                assert_eq!(unsafe { libc::raise(first) }, 0);
                assert!(Serving::requested(), "{name} requested the close");
                assert_eq!(Serving::asked(), name);
                // SAFETY: the guard installed a handler for `first`.
                assert_eq!(unsafe { libc::raise(first) }, 0);
                assert_eq!(Serving::asked(), name, "the handler takes a second {name}");
                // SAFETY: the guard installed a handler for `second`.
                assert_eq!(unsafe { libc::raise(second) }, 0);
                assert_eq!(Serving::asked(), name, "the first signal's name stays");
                assert!(!guard.keep(), "{name}: the loop ends on the request");
                assert!(guard.signalled());
            });
            drop(writer);
            assert!(ran.is_ok(), "{name}: the loop's assertions hold");
            let mut lines = String::new();
            reader.read_to_string(&mut lines).unwrap();
            let lines: Vec<&str> = lines.lines().collect();
            assert_eq!(lines.len(), 2, "{name}: {lines:?}");
            assert_eq!(
                lines[0],
                "owner serving until 600s or SIGTERM, SIGINT, SIGHUP"
            );
            let notice = format!("close requested by {name} after ");
            assert!(lines[1].starts_with(&notice), "{name}: {lines:?}");
        }
    });
}

fn refused_at(refused: libc::c_int) {
    defaults();
    let (term, int, hup) = (
        action_of(libc::SIGTERM),
        action_of(libc::SIGINT),
        action_of(libc::SIGHUP),
    );
    answered(libc::SYS_rt_sigaction, refused, REFUSED_EPERM);
    let install = Serving::try_installed().map(drop);
    assert_eq!(
        install.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EPERM)),
        "the install returns the refused call's error number"
    );
    assert_eq!(
        action_of(libc::SIGTERM),
        term,
        "the refused install restored SIGTERM's action"
    );
    for (signal, action) in [(libc::SIGINT, int), (libc::SIGHUP, hup)] {
        if signal != refused {
            assert_eq!(action_of(signal), action, "signal {signal} has its action");
        }
    }
    assert!(
        Serving::claimed().is_ok(),
        "the refused install released the guard's ownership"
    );
}

#[test]
fn a_refused_read_of_sigint_s_action_fails_the_install_and_restores_sigterm() {
    let id = id("a_refused_read_of_sigint_s_action_fails_the_install_and_restores_sigterm");
    exact_child::run(&id, DEADLINE, || refused_at(libc::SIGINT));
}

#[test]
fn a_refused_read_of_sighup_s_action_fails_the_install_and_restores_sigint_and_sigterm() {
    let id =
        id("a_refused_read_of_sighup_s_action_fails_the_install_and_restores_sigint_and_sigterm");
    exact_child::run(&id, DEADLINE, || refused_at(libc::SIGHUP));
}

#[test]
fn a_sigquit_under_a_guard_with_no_park_ends_the_process_by_the_signal() {
    let id = id("a_sigquit_under_a_guard_with_no_park_ends_the_process_by_the_signal");
    if exact_child::is_child(&id) {
        exact_child::report(&exact_child::entered(&id));
        defaults();
        let no_core = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `no_core` is an initialized `rlimit`, which the call reads.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_CORE, &no_core) }, 0);
        let _guard = Serving::try_installed().unwrap();
        assert_eq!(handler_of(libc::SIGQUIT), libc::SIG_DFL);
        sent(libc::SIGQUIT);
        return;
    }
    let child = ExactChild::spawn(&id, &[]).unwrap();
    let outcome = child.finish(Instant::now() + DEADLINE);
    assert!(
        matches!(&outcome, Outcome::Crashed { signal, .. } if *signal == libc::SIGQUIT),
        "{outcome:?}"
    );
}

#[test]
fn a_park_ignores_sigint_sighup_and_sigquit_sent_to_the_process_while_another_thread_leaves_them_unblocked()
 {
    let id = id(
        "a_park_ignores_sigint_sighup_and_sigquit_sent_to_the_process_while_another_thread_leaves_them_unblocked",
    );
    exact_child::run(&id, DEADLINE, || {
        use std::io::Read;
        defaults();
        let (mut reader, writer) = std::io::pipe().unwrap();
        let saved = standard_error_at(writer.as_fd());
        let park = parking(|| {});
        parked(&park);
        drop(standard_error_at(saved.as_fd()));
        drop(writer);
        let mut notice = String::new();
        reader.read_to_string(&mut notice).unwrap();
        assert_eq!(notice, NOTICE);
        assert!(ignored(), "the park set the three signals ignored");
        for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
            sent(signal);
        }
    });
}

#[test]
fn a_guard_dropped_beside_a_park_leaves_sigint_and_sighup_ignored() {
    let id = id("a_guard_dropped_beside_a_park_leaves_sigint_and_sighup_ignored");
    exact_child::run(&id, DEADLINE, || {
        defaults();
        let term = action_of(libc::SIGTERM);
        let guard = Serving::try_installed().unwrap();
        let held = action_of(libc::SIGTERM);
        assert_eq!(
            (action_of(libc::SIGINT), action_of(libc::SIGHUP)),
            (held.clone(), held),
            "premise: the guard took both signals"
        );
        let park = parking(|| {});
        parked(&park);
        assert!(ignored(), "the park replaced the guard's handlers");
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let unwound = catch_unwind(AssertUnwindSafe(move || {
            let _guard = guard;
            panic!("the case's unwind");
        }));
        std::panic::set_hook(hook);
        assert!(unwound.is_err(), "the guard dropped during an unwind");
        assert!(ignored(), "the guard's drop left the three signals ignored");
        assert_eq!(
            action_of(libc::SIGTERM),
            term,
            "the guard's drop restored SIGTERM's action"
        );
        sent(libc::SIGINT);
        sent(libc::SIGHUP);

        let later = Serving::try_installed().unwrap();
        assert!(ignored(), "a later guard takes neither signal");
        assert_eq!(later.banner(LIMIT), "owner serving until 600s or SIGTERM");
        drop(later);
        assert!(ignored(), "the later guard's drop left them ignored");
        sent(libc::SIGINT);
        sent(libc::SIGHUP);
    });
}

/// Polls `reached` five milliseconds apart until it holds, and fails with `what` at a poll that finds it unmet at
/// or behind [`PROMPT`] from the call's start. A poll that finds it met returns, also where the sleep ahead of that
/// poll passed the bound.
fn until(reached: impl Fn() -> bool, what: &str) {
    let began = Instant::now();
    while !reached() {
        assert!(began.elapsed() < PROMPT, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn until_ignored() {
    until(
        ignored,
        "the three signals are ignored once a thread has entered its park",
    );
}

#[test]
fn a_caller_a_lost_containment_channel_parks_ignores_sigint_sighup_and_sigquit() {
    let id = id("a_caller_a_lost_containment_channel_parks_ignores_sigint_sighup_and_sigquit");
    exact_child::run(&id, DEADLINE, || {
        defaults();
        let lost = ControllerSupervisor::new("endpoint-0", Vec::new(), std::io::empty());
        let lost = Arc::new(lost.unwrap());
        let caller = {
            let lost = Arc::clone(&lost);
            std::thread::spawn(move || lost.contain())
        };
        until_ignored();
        // The supervisor asks for the three ahead of its exchange, so the request is waited for as well.
        until(|| lost.requested(), "the request goes out");
        assert!(
            !lost.acknowledged(),
            "premise: the channel ended with no acknowledgement"
        );
        for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
            sent(signal);
        }
        assert!(!caller.is_finished(), "the caller stays parked");
    });
}

#[test]
fn a_park_ignores_the_three_signals_while_its_notice_waits_on_a_full_pipe() {
    use std::io::Write;
    let id = id("a_park_ignores_the_three_signals_while_its_notice_waits_on_a_full_pipe");
    exact_child::run(&id, DEADLINE, || {
        defaults();
        let (reader, mut writer) = std::io::pipe().unwrap();
        // SAFETY: `writer` is a live pipe descriptor, and `F_GETPIPE_SZ` reads its capacity.
        let capacity = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) };
        let capacity = usize::try_from(capacity).expect("the pipe states its capacity");
        writer.write_all(&vec![b'.'; capacity]).unwrap();
        let saved = standard_error_at(writer.as_fd());
        let park = parking(|| {});
        until_ignored();
        for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
            sent(signal);
        }
        assert_eq!(
            park.try_recv(),
            Err(mpsc::TryRecvError::Empty),
            "premise: the thread still waits inside its notice's write"
        );
        drop(standard_error_at(saved.as_fd()));
        drop(reader);
    });
}

#[test]
fn a_park_whose_mask_call_is_refused_writes_no_notice_and_ignores_the_three_signals() {
    use std::io::Read;
    let id = id("a_park_whose_mask_call_is_refused_writes_no_notice_and_ignores_the_three_signals");
    exact_child::run(&id, DEADLINE, || {
        defaults();
        let (mut reader, writer) = std::io::pipe().unwrap();
        let saved = standard_error_at(writer.as_fd());
        let park = parking(|| {
            answered(libc::SYS_rt_sigprocmask, libc::SIG_BLOCK, REFUSED_EPERM);
        });
        parked(&park);
        drop(standard_error_at(saved.as_fd()));
        drop(writer);
        let mut notice = String::new();
        reader.read_to_string(&mut notice).unwrap();
        assert_eq!(
            notice, "",
            "a thread that cannot block the write's signals writes no notice"
        );
        assert!(ignored(), "the park set the three signals ignored");
        for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
            sent(signal);
        }
    });
}

#[test]
fn a_park_whose_ignore_of_sigint_is_refused_still_parks_and_ignores_sighup_and_sigquit() {
    let id =
        id("a_park_whose_ignore_of_sigint_is_refused_still_parks_and_ignores_sighup_and_sigquit");
    exact_child::run(&id, DEADLINE, || {
        defaults();
        let int = action_of(libc::SIGINT);
        let park = parking(|| {
            answered(libc::SYS_rt_sigaction, libc::SIGINT, REFUSED_EPERM);
        });
        parked(&park);
        assert_eq!(
            action_of(libc::SIGINT),
            int,
            "premise: the kernel refused the park's change of SIGINT's action"
        );
        for signal in [libc::SIGHUP, libc::SIGQUIT] {
            assert_eq!(handler_of(signal), libc::SIG_IGN, "signal {signal}");
            sent(signal);
        }
    });
}

#[test]
fn a_park_under_sigpipe_s_default_action_outlives_a_notice_to_a_pipe_whose_reader_closed() {
    let id =
        id("a_park_under_sigpipe_s_default_action_outlives_a_notice_to_a_pipe_whose_reader_closed");
    exact_child::run(&id, DEADLINE, || {
        defaults();
        dispose(libc::SIGPIPE, libc::SIG_DFL);
        mask_one(libc::SIG_UNBLOCK, libc::SIGPIPE);
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let saved = standard_error_at(writer.as_fd());
        let park = parking(|| {});
        parked(&park);
        drop(standard_error_at(saved.as_fd()));
        assert_eq!(
            handler_of(libc::SIGPIPE),
            libc::SIG_DFL,
            "SIGPIPE keeps its default action"
        );
        assert!(ignored(), "the park set the three signals ignored");
        for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
            sent(signal);
        }
    });
}
