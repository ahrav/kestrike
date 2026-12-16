//! The cases of the launch's reads of `CLOCK_MONOTONIC`. The test
//! executable defines `clock_gettime` and sends each unarmed read to the
//! next definition through `dlsym`, so the module builds only where the
//! executable links glibc dynamically.

use std::cell::Cell;
use std::sync::OnceLock;

use super::*;

/// The result an armed read returns in place of the clock's.
///
/// A `clock_gettime` caller that checks only for -1 treats every other
/// result as success and may read a record it passed uninitialized, so an
/// armed read writes both time words wherever its result is not -1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    /// When `result` is -1, the read leaves the caller's record unchanged.
    /// Every other `result` comes with [`NO_READING`] in the record.
    Fails {
        result: libc::c_int,
        errno: libc::c_int,
    },
    Writes {
        seconds: libc::time_t,
        nanos: libc::c_long,
    },
}

const DENIED: Answer = Answer::Fails {
    result: -1,
    errno: libc::EPERM,
};

/// [`Answer::Fails`] writes this record beside every `result` other than
/// -1.
const NO_READING: libc::timespec = libc::timespec {
    tv_sec: -1,
    tv_nsec: -1,
};

impl Answer {
    /// # Safety
    ///
    /// `time` is valid for the write of one `timespec`.
    unsafe fn given(self, time: *mut libc::timespec) -> libc::c_int {
        let (result, written) = match self {
            Self::Fails { result, errno } => {
                // SAFETY: `__errno_location` returns the address of the
                // calling thread's `errno`, which lives as long as the
                // thread.
                unsafe { *libc::__errno_location() = errno };
                (result, (result != -1).then_some(NO_READING))
            }
            Self::Writes { seconds, nanos } => {
                let read = libc::timespec {
                    tv_sec: seconds,
                    tv_nsec: nanos,
                };
                (0, Some(read))
            }
        };
        if let Some(written) = written {
            // SAFETY: the caller guarantees that `time` is valid for this
            // write.
            unsafe { time.write(written) };
        }
        result
    }
}

/// `Clock` controls how the test executable's `clock_gettime` handles the
/// calling thread's `CLOCK_MONOTONIC` reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock {
    /// Each read reaches the next `clock_gettime` definition.
    Read,
    /// After `passes` eligible reads reach the next `clock_gettime`
    /// definition, the next eligible read returns `answer`. With `created`
    /// clear, every read is eligible. With `created` set, a read is
    /// eligible exactly when `bears()` returns `true` for that read. With
    /// `lasting` set, each read after the answered one returns `answer`
    /// too.
    Armed {
        passes: usize,
        created: bool,
        lasting: bool,
        answer: Answer,
    },
    /// `reads` reads returned an answer. `child` is true when the process
    /// had a child at the first of them. Each later read returns the
    /// answer in `lasting`.
    Refused {
        child: bool,
        reads: usize,
        lasting: Option<Answer>,
    },
}

thread_local! {
    static CLOCK: Cell<Clock> = const { Cell::new(Clock::Read) };
}

/// The count of reads that returned an answer, over every thread of the
/// process.
static REFUSALS: AtomicUsize = AtomicUsize::new(0);

/// A read that observes `MENDED` as true uses [`Clock::Read`], whatever
/// state the calling thread holds.
static MENDED: AtomicBool = AtomicBool::new(false);

/// `bears` returns `true` when the process has a child, running or exited.
/// The wait leaves an exited child's record for a later wait.
fn bears() -> bool {
    // SAFETY: `siginfo_t` holds integers and pointers alone, so all-zero
    // bytes are a value of it.
    let mut state: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `state` provides writable, aligned storage for one
    // `siginfo_t` throughout the `waitid` call.
    unsafe { libc::waitid(libc::P_ALL, 0, &raw mut state, options) == 0 }
}

type Reads = unsafe extern "C" fn(libc::clockid_t, *mut libc::timespec) -> libc::c_int;

/// The test executable exports this definition for calls that resolve
/// `clock_gettime` through its symbol table. A read of `CLOCK_MONOTONIC`
/// that the calling thread's [`Clock`] answers returns that answer. Every
/// other read goes to the next `clock_gettime` definition in the dynamic
/// linker's search order.
///
/// # Safety
///
/// `time` is valid for the write of one `timespec`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clock_gettime(
    clock: libc::clockid_t,
    time: *mut libc::timespec,
) -> libc::c_int {
    static NEXT: OnceLock<Reads> = OnceLock::new();
    let state = match MENDED.load(Ordering::SeqCst) {
        true => Clock::Read,
        false => CLOCK.try_with(Cell::get).unwrap_or(Clock::Read),
    };
    let answer = match state {
        _ if clock != libc::CLOCK_MONOTONIC => None,
        Clock::Armed {
            passes,
            created,
            lasting,
            answer,
        } => {
            let child = bears();
            let (next, answer) = match passes.checked_sub(1) {
                _ if created && !child => (state, None),
                Some(passes) => {
                    let next = Clock::Armed {
                        passes,
                        created,
                        lasting,
                        answer,
                    };
                    (next, None)
                }
                None => {
                    let next = Clock::Refused {
                        child,
                        reads: 1,
                        lasting: lasting.then_some(answer),
                    };
                    (next, Some(answer))
                }
            };
            CLOCK.set(next);
            answer
        }
        Clock::Refused {
            child,
            reads,
            lasting: Some(answer),
        } => {
            CLOCK.set(Clock::Refused {
                child,
                reads: reads.saturating_add(1),
                lasting: Some(answer),
            });
            Some(answer)
        }
        Clock::Read | Clock::Refused { lasting: None, .. } => None,
    };
    if let Some(answer) = answer {
        REFUSALS.fetch_add(1, Ordering::SeqCst);
        // SAFETY: the caller guarantees that `time` is valid for the write
        // of one `timespec`.
        return unsafe { answer.given(time) };
    }
    let read = NEXT.get_or_init(|| {
        // SAFETY: the symbol name is a NUL-terminated string, and
        // `RTLD_NEXT` is a handle `dlsym` defines.
        let found = unsafe { libc::dlsym(libc::RTLD_NEXT, c"clock_gettime".as_ptr()) };
        assert!(
            !found.is_null(),
            "premise: an object loaded behind the executable defines `clock_gettime`"
        );
        // SAFETY: `found` is non-null by the assertion above, and it is the
        // address of the next definition of the C symbol `clock_gettime`,
        // a function of the C ABI with the parameter and return types of
        // `Reads`.
        unsafe { std::mem::transmute::<*mut libc::c_void, Reads>(found) }
    });
    // SAFETY: the caller guarantees that `time` is valid for the write of
    // one `timespec`, and `clock` and `time` pass unchanged to the resolved
    // function.
    unsafe { read(clock, time) }
}

/// `armed` returns the state that answers one read with [`DENIED`] behind
/// `passes` eligible reads.
fn armed(passes: usize, created: bool) -> Clock {
    Clock::Armed {
        passes,
        created,
        lasting: false,
        answer: DENIED,
    }
}

/// `taken` is the state [`armed`] leaves behind its one answered read.
fn taken(child: bool) -> Clock {
    Clock::Refused {
        child,
        reads: 1,
        lasting: None,
    }
}

/// `refusing` sets the calling thread's state to `clock`, runs `act`, and
/// restores the state the thread had before the call, also where `act`
/// unwinds. It returns the result of `act` and the state `act` left.
fn refusing<T>(clock: Clock, act: impl FnOnce() -> T) -> (T, Clock) {
    struct Restored(Clock);
    impl Drop for Restored {
        fn drop(&mut self) {
            CLOCK.set(self.0);
        }
    }
    let restored = Restored(CLOCK.replace(clock));
    let done = act();
    let left = CLOCK.get();
    drop(restored);
    (done, left)
}

/// `reads` returns `true` when a `CLOCK_MONOTONIC` read of the calling
/// thread returns 0.
fn reads() -> bool {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` provides writable storage for one `timespec`
    // throughout the `clock_gettime` call.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut time) == 0 }
}

const UNREAD_CLOCK: &str =
    "the launch's read of the monotonic clock failed: Operation not permitted (os error 1)";

#[test]
fn a_refusal_ends_with_its_act_and_restores_the_state_around_it() {
    let id = "child::tests::clock::a_refusal_ends_with_its_act_and_restores_the_state_around_it";
    run(id, DEADLINE, || {
        let unwound = std::panic::catch_unwind(|| {
            refusing(armed(0, false), || {
                panic!("the act ends ahead of a clock read")
            })
        });
        assert!(unwound.is_err(), "premise: the act unwinds");
        forget_payload(unwound);
        assert_eq!(
            CLOCK.get(),
            Clock::Read,
            "an act that unwound left a refusal armed"
        );
        assert!(reads(), "a read behind an act that unwound fails");
        let _ = Instant::now();
        let outer = armed(1, false);
        let (inner, left) = refusing(outer, || {
            let inner = refusing(armed(0, false), reads);
            assert_eq!(
                CLOCK.get(),
                outer,
                "an inner refusal changed the state around it"
            );
            inner
        });
        assert_eq!(inner, (false, taken(false)));
        assert_eq!(
            left, outer,
            "the inner refusal's read counted for the outer one"
        );
        let (read, left) = refusing(outer, || (reads(), reads(), reads()));
        assert_eq!((read, left), ((true, false, true), taken(false)));
        assert_eq!(CLOCK.get(), Clock::Read);
    });
}

/// `answered` arms `answer` for the calling thread's next
/// `CLOCK_MONOTONIC` read.
fn answered(
    answer: Answer,
    held: (libc::time_t, libc::c_long),
) -> (libc::c_int, (libc::time_t, libc::c_long)) {
    let mut time = libc::timespec {
        tv_sec: held.0,
        tv_nsec: held.1,
    };
    let scripted = Clock::Armed {
        passes: 0,
        created: false,
        lasting: false,
        answer,
    };
    let (result, clock) = refusing(scripted, || {
        // SAFETY: `time` provides writable storage for one `timespec`
        // throughout the `clock_gettime` call.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut time) }
    });
    assert_eq!(
        clock,
        taken(false),
        "premise: the case's read returns {answer:?}"
    );
    (result, (time.tv_sec, time.tv_nsec))
}

#[test]
fn an_armed_read_writes_both_time_words_wherever_its_result_is_not_minus_one() {
    let id = "child::tests::clock::\
              an_armed_read_writes_both_time_words_wherever_its_result_is_not_minus_one";
    run(id, DEADLINE, || {
        let fails = |result, errno| Answer::Fails { result, errno };
        let writes = |seconds, nanos| Answer::Writes { seconds, nanos };
        let no_reading = Some((NO_READING.tv_sec, NO_READING.tv_nsec));
        let rows = [
            (fails(-1, libc::EPERM), -1, None),
            (fails(-1, 0), -1, None),
            (fails(0, 0), 0, no_reading),
            (fails(-2, libc::EPERM), -2, no_reading),
            (fails(5, 0), 5, no_reading),
            (fails(libc::c_int::MIN, 0), libc::c_int::MIN, no_reading),
            (fails(libc::c_int::MAX, 0), libc::c_int::MAX, no_reading),
            (writes(0, 0), 0, Some((0, 0))),
            (writes(7, 999_999_999), 0, Some((7, 999_999_999))),
            (writes(-1, -1), 0, Some((-1, -1))),
            (
                writes(libc::time_t::MIN, libc::c_long::MAX),
                0,
                Some((libc::time_t::MIN, libc::c_long::MAX)),
            ),
            (
                writes(libc::time_t::MAX, libc::c_long::MIN),
                0,
                Some((libc::time_t::MAX, libc::c_long::MIN)),
            ),
        ];
        // The two records differ in both words, so a word the read leaves
        // differs from the written word in one of them.
        let records = [
            (libc::time_t::MIN, libc::c_long::MIN),
            (libc::time_t::MAX, libc::c_long::MAX),
        ];
        for (answer, result, written) in rows {
            assert_eq!(
                written.is_some(),
                result != -1,
                "premise: the row of {answer:?} names a written record for a result other than -1 alone"
            );
            for held in records {
                assert_eq!(
                    answered(answer, held),
                    (result, written.unwrap_or(held)),
                    "{answer:?}, read into a record of {held:?}"
                );
            }
        }
    });
}

#[test]
fn a_launch_whose_first_clock_read_behind_its_creation_fails_kills_and_reaps_its_child() {
    let id = "child::tests::clock::\
              a_launch_whose_first_clock_read_behind_its_creation_fails_kills_and_reaps_its_child";
    run(id, DEADLINE, || {
        assert!(childless(), "premise: the case's process has no child");
        let before = (open_descriptors(), signals_sent(), unreaped());
        let (input, held) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("/bin/sh");
        launch.stdin(input);
        let (launched, clock) = refusing(armed(0, true), move || launch.spawn_within(DEADLINE));
        assert_eq!(
            clock,
            taken(true),
            "premise: one clock read of the launch fails behind its creation"
        );
        let Err(error) = launched else {
            panic!("a launch returned a child behind a clock read that failed");
        };
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        assert!(error.to_string().ends_with(UNREAD_CLOCK), "{error}");
        drop(held);
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, before.2),
            "{error}"
        );
        assert!(
            childless(),
            "the launch left the child it killed unreaped: {error}"
        );
    });
}

/// The case blocks `SIGUSR2` first, so a launch that restores its caller's
/// mask differs from one that clears it.
#[test]
fn a_launch_returns_the_error_of_whichever_clock_read_fails_and_leaves_no_child() {
    let id = "child::tests::clock::\
              a_launch_returns_the_error_of_whichever_clock_read_fails_and_leaves_no_child";
    run(id, DEADLINE, || {
        assert!(childless(), "premise: the case's process has no child");
        // SAFETY: all-zero bytes are a value of `sigset_t`.
        let mut usr2: libc::sigset_t = unsafe { std::mem::zeroed() };
        // SAFETY: each call writes or reads `usr2`, which lives through it.
        unsafe {
            libc::sigemptyset(&raw mut usr2);
            libc::sigaddset(&raw mut usr2, libc::SIGUSR2);
            libc::pthread_sigmask(libc::SIG_BLOCK, &raw const usr2, std::ptr::null_mut());
        }
        let mask = blocked_signals();
        assert_eq!(mask, [libc::SIGUSR2], "premise: the case blocks one signal");
        let (mut ahead, mut behind) = (0, 0);
        for passes in 0.. {
            let before = (open_descriptors(), signals_sent());
            let (input, held) = io::pipe().expect("premise: the case makes a pipe");
            let mut launch = Launch::of("/bin/sh");
            launch.stdin(input);
            let (launched, clock) =
                refusing(armed(passes, false), move || launch.spawn_within(DEADLINE));
            drop(held);
            let child = match clock {
                Clock::Refused { child, .. } => child,
                _ => {
                    let mut launched =
                        launched.expect("a launch whose clock reads all pass failed");
                    let ended = launched.wait();
                    assert!(ended.is_ok_and(|status| status.success()));
                    break;
                }
            };
            let Err(error) = launched else {
                panic!("a launch returned a child behind its clock read {passes}, which failed");
            };
            assert_eq!(
                error.kind(),
                io::ErrorKind::PermissionDenied,
                "read {passes}: {error}"
            );
            assert!(
                error.to_string().ends_with(UNREAD_CLOCK),
                "read {passes}: {error}"
            );
            assert_eq!(
                (
                    open_descriptors(),
                    signals_sent(),
                    unreaped(),
                    blocked_signals()
                ),
                (before.0, before.1 + u64::from(child), 0, mask.clone()),
                "read {passes}: {error}"
            );
            assert!(
                childless(),
                "read {passes}: the launch left a child: {error}"
            );
            if child {
                behind += 1;
            } else {
                ahead += 1;
            }
        }
        assert!(
            ahead > 0 && behind > 0,
            "premise: a launch reads its clock ahead of its creation and behind it: {ahead} and \
             {behind} reads"
        );
    });
}

/// The listener replies 0 to the cleanup's `SIGKILL` while the child keeps
/// running, so each wait behind the kill finds the child standing. The
/// cleanup's clock read `passes` fails. The cleanup makes one wait behind
/// its kill, returns inside [`GRACE`] and leaves the child in `UNREAPED`,
/// and a later sweep reaps the child after it exits.
fn cleanup_past_a_refused_read(id: &'static str, passes: usize) {
    run(id, DEADLINE, move || {
        let mut child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, "silent")])
            .unwrap_or_else(|error| panic!("premise: the case starts a held child: {error}"));
        let release = HELD.take().expect("the start made the child's pipe");
        let until = Instant::now() + REAP;
        let silencing =
            std::iter::from_fn(|| child.next_report(until)).find(|line| line == "silencing");
        assert!(silencing.is_some(), "premise: the child closes its pipes");
        let (pid, number) = (child.id(), descriptor(&child).as_raw_fd());
        let kill = u64::try_from(libc::SIGKILL).unwrap();
        let waits = Arc::new(AtomicUsize::new(0));
        let waited = Arc::clone(&waits);
        let mut killed = false;
        let attended = attending(
            id,
            listener(&mut on_the_descriptor(number)),
            move |notice| {
                if libc::c_long::from(notice.data.nr) == libc::SYS_pidfd_send_signal {
                    killed |= notice.data.args[1] == kill;
                    return Ok(if killed { value(0) } else { continued() });
                }
                if killed {
                    waited.fetch_add(1, Ordering::SeqCst);
                }
                Ok(continued())
            },
        );
        let sent = signals_sent();
        let began = Instant::now();
        let ((), clock) = refusing(armed(passes, false), || drop(child));
        let took = began.elapsed();
        assert_eq!(
            clock,
            taken(true),
            "premise: the cleanup's clock read {passes} fails"
        );
        assert!(
            took < GRACE,
            "the cleanup returned {took:?} behind a clock read that failed"
        );
        assert_eq!(
            waits.load(Ordering::SeqCst),
            1,
            "the cleanup's waits behind its kill and a clock read that failed"
        );
        assert_eq!(signals_sent() - sent, 1);
        let listed = UNREAPED
            .lock()
            .unwrap()
            .first()
            .map(|kept| (kept.id(), kept.descriptor().as_raw_fd()));
        assert_eq!((unreaped(), listed), (1, Some((pid, number))));
        assert!(
            state_of(pid).is_some_and(|state| state != 'Z'),
            "premise: the listener's answer delivered no kill to child {pid}"
        );
        drop(release);
        exits(pid);
        reap_unreaped(None);
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "a later sweep leaves child {pid}"
        );
    });
}

#[test]
fn a_cleanup_whose_first_clock_read_fails_waits_once_and_keeps_its_standing_child() {
    cleanup_past_a_refused_read(
        "child::tests::clock::\
         a_cleanup_whose_first_clock_read_fails_waits_once_and_keeps_its_standing_child",
        0,
    );
}

#[test]
fn a_cleanup_whose_clock_read_ahead_of_its_sleep_fails_waits_once_and_keeps_its_standing_child() {
    cleanup_past_a_refused_read(
        "child::tests::clock::\
         a_cleanup_whose_clock_read_ahead_of_its_sleep_fails_waits_once_and_keeps_its_standing_child",
        1,
    );
}

#[test]
fn a_cleanup_whose_clock_read_behind_its_sleep_fails_waits_once_and_keeps_its_standing_child() {
    cleanup_past_a_refused_read(
        "child::tests::clock::\
         a_cleanup_whose_clock_read_behind_its_sleep_fails_waits_once_and_keeps_its_standing_child",
        2,
    );
}

#[test]
fn a_cleanup_whose_first_clock_read_fails_reaps_the_child_that_has_exited() {
    let id = "child::tests::clock::\
              a_cleanup_whose_first_clock_read_fails_reaps_the_child_that_has_exited";
    run(id, DEADLINE, || {
        let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, "release")])
            .unwrap_or_else(|error| panic!("premise: the case starts a held child: {error}"));
        drop(HELD.take());
        exits(child.id());
        let sent = signals_sent();
        let ((), clock) = refusing(armed(0, false), || drop(child));
        assert_eq!(
            clock,
            taken(true),
            "premise: the cleanup's first clock read fails"
        );
        assert_eq!(signals_sent() - sent, 1);
        assert_eq!(unreaped(), 0, "the cleanup kept the child that had exited");
        assert!(childless(), "the cleanup left the exited child unreaped");
    });
}

/// The child of a launch reports `ENOENT` for its program, and the
/// listener holds the child's first `exit_group` until the launch returns.
/// The launch's seventh clock read behind the creation, the first of its
/// wait for the held child, fails. The launch kills and reaps the child
/// inside [`GRACE`] and returns the setup's error.
#[test]
fn a_launch_whose_clock_read_fails_in_its_wait_behind_a_setup_error_kills_its_child() {
    let id = "child::tests::clock::\
              a_launch_whose_clock_read_fails_in_its_wait_behind_a_setup_error_kills_its_child";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let (returned, returns) = std::sync::mpsc::channel::<()>();
        let mut exits = 0;
        let attended = attending(id, listened(libc::SYS_exit_group), move |_| {
            exits += 1;
            if exits == 1 {
                let _ = returns.recv_timeout(REAP);
            }
            Ok(continued())
        });
        let began = Instant::now();
        let (launched, clock) = refusing(armed(6, true), || {
            Launch::of("/kept-threads/no/such/program").spawn_within(DEADLINE)
        });
        let took = began.elapsed();
        drop(returned);
        assert_eq!(
            clock,
            taken(true),
            "premise: the launch's seventh clock read behind its creation fails"
        );
        let refused = launched.map(|_| ()).map_err(|error| error.raw_os_error());
        assert_eq!(refused, Err(Some(libc::ENOENT)));
        assert_eq!(attended.ended(), Ok(()));
        assert!(
            took < GRACE,
            "the launch waited {took:?} for the held child behind a clock read that failed"
        );
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, 0),
            "the launch sent the held child other than one `SIGKILL`, or kept it"
        );
        assert!(childless(), "the launch left the child it killed unreaped");
    });
}

/// `left_unowned` takes the one descriptor a refused launch left open
/// beside `before`, which names the created child of `told`, and kills and
/// reaps that child.
fn left_unowned(id: &'static str, before: &BTreeSet<RawFd>, told: &str) {
    let created = told
        .strip_prefix("the creation of child ")
        .and_then(|told| told.split(' ').next())
        .and_then(|pid| pid.parse::<libc::pid_t>().ok())
        .unwrap_or_else(|| panic!("the error names no created child: {told}"));
    let after = open_descriptors();
    let left: Vec<RawFd> = after.difference(before).copied().collect();
    let [written] = left[..] else {
        panic!("the refused launch left the descriptors {left:?} open");
    };
    assert!(
        after.is_superset(before),
        "the refused launch closed a descriptor"
    );
    names_process(written, created);
    // SAFETY: `written` names the process descriptor that the kernel wrote
    // for the creation and that the refused launch left unowned. The new
    // `OwnedFd` takes sole ownership of `written`.
    let written = unsafe { OwnedFd::from_raw_fd(written) };
    let _ = send(written.as_fd(), libc::SIGKILL);
    let mut left = Unreaped {
        case: id,
        pid: created,
        status: None,
    };
    let reaped = left.reap();
    assert!(
        reaped.is_ok(),
        "premise: the case reaps the created child: {reaped:?}"
    );
}

/// A listener answers the launching thread's first read of a thread ID
/// with that thread's own ID and leaves the child's report in the pipe,
/// and the clock read behind that read fails. The launch returns the
/// clock's error, reads the report no further, sends no signal and leaves
/// the creation's descriptor open and unowned.
#[test]
fn a_launch_whose_clock_read_fails_behind_another_thread_id_reads_the_report_no_further() {
    let id = "child::tests::clock::\
              a_launch_whose_clock_read_fails_behind_another_thread_id_reads_the_report_no_further";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent(), unreaped());
        let this = caller();
        let size = u32::try_from(size_of::<libc::pid_t>()).unwrap();
        let counted = [Arg::Low {
            index: 2,
            word: size,
        }];
        let filter = reporting(&[(libc::SYS_read, &counted)]);
        let reads = Arc::new(AtomicUsize::new(0));
        let read = Arc::clone(&reads);
        let attended = attending_after(id, filter, move |notice| {
            if notice.pid != this.cast_unsigned() || read.fetch_add(1, Ordering::SeqCst) > 0 {
                return Ok(continued());
            }
            let room = notice.data.args[1] as usize as *mut libc::pid_t;
            // SAFETY: the case's thread stays in its `read` until the
            // answer, and the call's second argument addresses the four
            // bytes of a thread ID in its frame.
            unsafe { room.write_unaligned(this) };
            Ok(value(i64::from(size)))
        });
        let (input, writer) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let (launched, clock) = refusing(armed(2, true), move || launch.spawn_within(DEADLINE));
        assert_eq!(
            clock,
            taken(true),
            "premise: the clock read behind the thread ID's read fails"
        );
        let Err(error) = launched else {
            panic!("a launch returns the child whose report gave another thread ID");
        };
        let told = error.to_string();
        let reported = format!(
            "and its child reported the thread ID {this} ahead of a clock read that failed: \
             {UNREAD_CLOCK}"
        );
        assert!(
            error.kind() == io::ErrorKind::PermissionDenied && told.ends_with(&reported),
            "{told}"
        );
        assert_eq!(
            (reads.load(Ordering::SeqCst), signals_sent(), unreaped()),
            (1, before.1, before.2),
            "the launch read the report again behind a whole thread ID, sent a signal or kept \
             the child: {told}"
        );
        drop(writer);
        assert_eq!(attended.ended(), Ok(()));
        left_unowned(id, &before.0, &told);
    });
}

/// `Broken` selects which calls of a launch fail after the launch has
/// read the first two bytes of the thread ID.
#[derive(Clone, Copy)]
struct Broken {
    /// The call the listener fails, with its error number: the launching
    /// thread's second poll, or its first read of two bytes. With `None`,
    /// the listener continues each poll and answers that read with the
    /// thread ID's other two bytes.
    call: Option<(libc::c_long, libc::c_int)>,
    clock: bool,
    late: bool,
}

fn completes_the_bytes_it_holds(id: &'static str, broken: Broken) {
    run(id, DEADLINE, move || {
        let before = (open_descriptors(), signals_sent(), unreaped());
        let this = caller().cast_unsigned();
        let whole = size_of::<libc::pid_t>();
        let (first, rest) = (2, whole - 2);
        let sized = |size: usize| {
            [Arg::Low {
                index: 2,
                word: u32::try_from(size).unwrap(),
            }]
        };
        let (frame, suffix) = (sized(whole), sized(rest));
        let filter = reporting(&[
            (libc::SYS_read, &frame),
            (libc::SYS_read, &suffix),
            (libc::SYS_ppoll, &[]),
        ]);
        let answers = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
        let counted = Arc::clone(&answers);
        let (bound, hold) = if broken.late {
            (Duration::from_millis(500), Duration::from_secs(1))
        } else {
            (DEADLINE, Duration::ZERO)
        };
        let failing = |call: libc::c_long| match broken.call {
            Some((failed, errno)) if failed == call => Some(errno),
            _ => None,
        };
        let (poll, read) = (failing(libc::SYS_ppoll), failing(libc::SYS_read));
        let mut told = [0_u8; size_of::<libc::pid_t>()];
        let mut polled = 0;
        let attended = attending_after(id, filter, move |notice| {
            if notice.pid != this {
                return Ok(continued());
            }
            if libc::c_long::from(notice.data.nr) == libc::SYS_ppoll {
                polled += 1;
                return Ok(match poll {
                    Some(errno) if polled == 2 => {
                        std::thread::sleep(hold);
                        failure(errno)
                    }
                    _ => continued(),
                });
            }
            let [frames, suffixes] = &*counted;
            let room = notice.data.args[1] as usize as *mut u8;
            if notice.data.args[2] == u64::try_from(whole).unwrap() {
                if frames.fetch_add(1, Ordering::SeqCst) > 0 {
                    return Ok(continued());
                }
                let report = libc::c_int::try_from(notice.data.args[0])
                    .map_err(|error| error.to_string())?;
                // SAFETY: `told` provides writable storage for one thread
                // ID throughout the `read` call, and the case's thread
                // keeps `report` open while it stays in its own read.
                let taken = unsafe { libc::read(report, told.as_mut_ptr().cast(), whole) };
                if usize::try_from(taken) != Ok(whole) {
                    return Err(format!("the report gave {taken} bytes of a thread ID"));
                }
                let unheld = told.map(|byte| !byte);
                // SAFETY: the case's thread stays in its `read` until the
                // answer, and the call's second argument addresses four
                // bytes in its frame. The two bytes after the first two
                // get the complement of the thread ID's bytes there.
                unsafe {
                    room.copy_from_nonoverlapping(unheld.as_ptr(), whole);
                    room.copy_from_nonoverlapping(told.as_ptr(), first);
                }
                return Ok(value(i64::try_from(first).unwrap()));
            }
            match (suffixes.fetch_add(1, Ordering::SeqCst), read) {
                (0, Some(errno)) => {
                    std::thread::sleep(hold);
                    return Ok(failure(errno));
                }
                (0, None) | (1, Some(_)) => {}
                _ => return Ok(continued()),
            }
            // SAFETY: the case's thread stays in its `read` until the
            // answer, and the call's second argument addresses the two
            // bytes its third argument counts.
            unsafe { room.copy_from_nonoverlapping(told.as_ptr().add(first), rest) };
            Ok(value(i64::try_from(rest).unwrap()))
        });
        let (input, writer) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let passes = match broken {
            Broken { clock: false, .. } => usize::MAX,
            Broken { call: None, .. } => 2,
            Broken {
                call: Some((libc::SYS_ppoll, _)),
                ..
            } => 4,
            Broken { call: Some(_), .. } => 5,
        };
        let (launched, clock) = refusing(armed(passes, true), move || launch.spawn_within(bound));
        drop(writer);
        assert_eq!(
            clock == taken(true),
            broken.clock,
            "premise: one clock read of the launch fails behind its creation, or none: {clock:?}"
        );
        let Err(error) = launched else {
            panic!("a launch returned a child behind a thread ID's read that failed");
        };
        let told = error.to_string();
        let (kind, cause) = match broken.call {
            None => (io::ErrorKind::PermissionDenied, UNREAD_CLOCK.to_owned()),
            Some((call, errno)) => {
                let refused = io::Error::from_raw_os_error(errno);
                let name = if call == libc::SYS_ppoll {
                    "poll"
                } else {
                    "read"
                };
                match broken.late {
                    true => (
                        io::ErrorKind::TimedOut,
                        format!("the report's {name} failed past the deadline: {refused}"),
                    ),
                    false => (refused.kind(), refused.to_string()),
                }
            }
        };
        let failed = format!("and the read of its child's thread ID failed: {cause}");
        assert!(
            error.kind() == kind && told.ends_with(&failed),
            "the launch ends the thread ID's read with another error than the first call that \
             failed in it gives: {told}"
        );
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            answers.each_ref().map(|count| count.load(Ordering::SeqCst)),
            [1, if read.is_some() { 2 } else { 1 }],
            "the launch reads a whole thread ID once, and the two bytes it lacks once behind \
             each read of them that failed"
        );
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, before.2),
            "{told}"
        );
        assert!(childless(), "the launch left its child unreaped: {told}");
    });
}

/// A listener takes the child's thread ID out of the report at the
/// launching thread's first read of it and answers that read with the
/// ID's first two bytes, and the clock read behind that read fails. The
/// listener answers the launch's next read, of two bytes, with the other
/// two. The launch completes the thread ID from the bytes it holds, kills
/// and reaps its child and returns the clock's error.
#[test]
fn a_launch_whose_clock_read_fails_inside_a_thread_id_completes_the_bytes_it_holds() {
    completes_the_bytes_it_holds(
        "child::tests::clock::\
         a_launch_whose_clock_read_fails_inside_a_thread_id_completes_the_bytes_it_holds",
        Broken {
            call: None,
            clock: true,
            late: false,
        },
    );
}

#[test]
fn a_launch_whose_poll_fails_inside_a_thread_id_completes_the_bytes_it_holds() {
    completes_the_bytes_it_holds(
        "child::tests::clock::\
         a_launch_whose_poll_fails_inside_a_thread_id_completes_the_bytes_it_holds",
        Broken {
            call: Some((libc::SYS_ppoll, libc::EPERM)),
            clock: false,
            late: false,
        },
    );
}

#[test]
fn a_launch_whose_read_fails_inside_a_thread_id_completes_the_bytes_it_holds() {
    completes_the_bytes_it_holds(
        "child::tests::clock::\
         a_launch_whose_read_fails_inside_a_thread_id_completes_the_bytes_it_holds",
        Broken {
            call: Some((libc::SYS_read, libc::EIO)),
            clock: false,
            late: false,
        },
    );
}

/// The listener fails the launch's second poll with `EINTR`, and the
/// clock read after that poll fails.
#[test]
fn a_launch_whose_poll_and_clock_read_fail_together_inside_a_thread_id_completes_the_bytes_it_holds()
 {
    completes_the_bytes_it_holds(
        "child::tests::clock::\
         a_launch_whose_poll_and_clock_read_fail_together_inside_a_thread_id_completes_the_bytes_it_holds",
        Broken {
            call: Some((libc::SYS_ppoll, libc::EINTR)),
            clock: true,
            late: false,
        },
    );
}

/// The listener fails the launch's first read of two bytes with `EINTR`,
/// and the clock read after that read fails.
#[test]
fn a_launch_whose_read_and_clock_read_fail_together_inside_a_thread_id_completes_the_bytes_it_holds()
 {
    completes_the_bytes_it_holds(
        "child::tests::clock::\
         a_launch_whose_read_and_clock_read_fail_together_inside_a_thread_id_completes_the_bytes_it_holds",
        Broken {
            call: Some((libc::SYS_read, libc::EINTR)),
            clock: true,
            late: false,
        },
    );
}

#[test]
fn a_launch_whose_poll_fails_past_its_deadline_inside_a_thread_id_completes_the_bytes_it_holds() {
    completes_the_bytes_it_holds(
        "child::tests::clock::\
         a_launch_whose_poll_fails_past_its_deadline_inside_a_thread_id_completes_the_bytes_it_holds",
        Broken {
            call: Some((libc::SYS_ppoll, libc::ENOMEM)),
            clock: false,
            late: true,
        },
    );
}

#[test]
fn a_launch_whose_read_fails_past_its_deadline_inside_a_thread_id_completes_the_bytes_it_holds() {
    completes_the_bytes_it_holds(
        "child::tests::clock::\
         a_launch_whose_read_fails_past_its_deadline_inside_a_thread_id_completes_the_bytes_it_holds",
        Broken {
            call: Some((libc::SYS_read, libc::EIO)),
            clock: false,
            late: true,
        },
    );
}

/// A listener holds the child's write of its thread ID until two clock
/// reads of the launch have failed: the first behind the creation, and
/// the one behind the launch's read of the empty report. Each clock read
/// from the first failed one on fails. The launch sleeps between its
/// reads of the report until the thread ID arrives, sends its child one
/// `SIGKILL`, and reaps the child or keeps it in `UNREAPED`.
#[test]
fn a_launch_whose_clock_reads_keep_failing_waits_for_the_thread_id_and_kills_its_child() {
    let id = "child::tests::clock::\
              a_launch_whose_clock_reads_keep_failing_waits_for_the_thread_id_and_kills_its_child";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent(), unreaped());
        let this = caller().cast_unsigned();
        let size = u32::try_from(size_of::<libc::pid_t>()).unwrap();
        let counted = [Arg::Low {
            index: 2,
            word: size,
        }];
        let filter = reporting(&[(libc::SYS_write, &counted)]);
        let refusals = REFUSALS.load(Ordering::SeqCst);
        let mut held = false;
        let attended = attending_after(id, filter, move |notice| {
            if notice.pid != this && !std::mem::replace(&mut held, true) {
                let until = Instant::now() + REAP;
                while REFUSALS.load(Ordering::SeqCst) < refusals + 2 {
                    if Instant::now() >= until {
                        return Err("the launch's second clock read failed at no time".to_owned());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            Ok(continued())
        });
        let (input, writer) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let lasting = Clock::Armed {
            passes: 0,
            created: true,
            lasting: true,
            answer: DENIED,
        };
        let (launched, clock) = refusing(lasting, move || launch.spawn_within(DEADLINE));
        let failed = match clock {
            Clock::Refused {
                child: true,
                reads,
                lasting: Some(_),
            } => reads,
            _ => 0,
        };
        assert!(
            failed >= 2,
            "premise: the clock read behind the creation and each later one fail: {clock:?}"
        );
        let Err(error) = launched else {
            panic!("a launch returned a child behind clock reads that failed");
        };
        let told = error.to_string();
        let unread = format!("and the read of its child's thread ID failed: {UNREAD_CLOCK}");
        assert!(
            error.kind() == io::ErrorKind::PermissionDenied && told.ends_with(&unread),
            "{told}"
        );
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            signals_sent(),
            before.1 + 1,
            "the launch sent other than one `SIGKILL` to the child whose thread ID it read: {told}"
        );
        drop(writer);
        let kept = UNREAPED.lock().unwrap().first().map(Launched::id);
        assert!(
            unreaped() <= before.2 + 1,
            "the list holds {} children",
            unreaped()
        );
        if let Some(pid) = kept {
            exits(pid);
            reap_unreaped(None);
        }
        assert_eq!(
            (open_descriptors(), unreaped()),
            (before.0, before.2),
            "the launch left a descriptor open, or a sweep left its child: {told}"
        );
        assert!(childless(), "the launch left its child unlisted: {told}");
    });
}

/// The listener holds the child's write of its thread ID until the case
/// drops `returned` or [`REAP`] passes, and each clock read of the
/// launching thread from its first with a child returns [`DENIED`]. The
/// write stays pending through the launch's second read of the report.
/// That read sleeps 10 milliseconds per retry until its sleeps total
/// [`GRACE`], and its next failed clock read ends it.
#[test]
fn a_launch_whose_clock_reads_keep_failing_gives_up_a_held_thread_id_behind_the_sleeps_of_one_grace()
 {
    let id = "child::tests::clock::\
              a_launch_whose_clock_reads_keep_failing_gives_up_a_held_thread_id_behind_the_sleeps_of_one_grace";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent(), unreaped());
        let this = caller().cast_unsigned();
        let size = u32::try_from(size_of::<libc::pid_t>()).unwrap();
        let counted = [Arg::Low {
            index: 2,
            word: size,
        }];
        let filter = reporting(&[(libc::SYS_write, &counted)]);
        let (returned, returns) = std::sync::mpsc::channel::<()>();
        let mut held = false;
        let attended = attending_after(id, filter, move |notice| {
            if notice.pid != this && !std::mem::replace(&mut held, true) {
                let _ = returns.recv_timeout(REAP);
            }
            Ok(continued())
        });
        let (input, writer) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let lasting = Clock::Armed {
            passes: 0,
            created: true,
            lasting: true,
            answer: DENIED,
        };
        let began = Instant::now();
        let (launched, clock) = refusing(lasting, move || launch.spawn_within(DEADLINE));
        let took = began.elapsed();
        drop(returned);
        let sleeps = usize::try_from(GRACE.as_millis() / 10).unwrap();
        assert_eq!(
            clock,
            Clock::Refused {
                child: true,
                reads: sleeps + 2,
                lasting: Some(DENIED),
            },
            "the launch's clock reads that failed: one of the first read of the report, one \
             ahead of each of {sleeps} sleeps and the one that ends the wait"
        );
        assert!(
            took >= GRACE,
            "the launch gave up the thread ID after {took:?}, inside the sleeps of one `GRACE`"
        );
        let Err(error) = launched else {
            panic!("a launch returned a child whose thread ID it read at no time");
        };
        let told = error.to_string();
        let unread = format!("and the read of its child's thread ID failed: {UNREAD_CLOCK}");
        assert!(
            error.kind() == io::ErrorKind::PermissionDenied && told.ends_with(&unread),
            "{told}"
        );
        assert_eq!(
            (signals_sent(), unreaped()),
            (before.1, before.2),
            "the launch sent a signal to the child whose thread ID it read at no time, or \
             kept it: {told}"
        );
        drop(writer);
        assert_eq!(attended.ended(), Ok(()));
        left_unowned(id, &before.0, &told);
    });
}

/// The listener holds the child's thread-ID write until the launching
/// thread accumulates 401 failed clock reads. It answers the launch's
/// `SIGKILL` with 0 while the child keeps running, and sets [`MENDED`]
/// before that answer.
#[test]
fn a_launch_that_kills_its_child_past_its_deadline_behind_failed_clock_reads_waits_until_one_grace_past_the_deadline()
 {
    let id = "child::tests::clock::\
              a_launch_that_kills_its_child_past_its_deadline_behind_failed_clock_reads_waits_until_one_grace_past_the_deadline";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent(), unreaped());
        let this = caller().cast_unsigned();
        let size = u32::try_from(size_of::<libc::pid_t>()).unwrap();
        let counted = [Arg::Low {
            index: 2,
            word: size,
        }];
        let filter = reporting(&[
            (libc::SYS_write, &counted),
            (libc::SYS_pidfd_send_signal, &[]),
        ]);
        let refusals = REFUSALS.load(Ordering::SeqCst);
        let late = 401;
        let (arriving, arrived) = std::sync::mpsc::channel::<Instant>();
        let (mut held, mut killed) = (false, false);
        let attended = attending_after(id, filter, move |notice| {
            if libc::c_long::from(notice.data.nr) == libc::SYS_pidfd_send_signal {
                if notice.pid != this || std::mem::replace(&mut killed, true) {
                    return Ok(continued());
                }
                MENDED.store(true, Ordering::SeqCst);
                return Ok(value(0));
            }
            if notice.pid != this && !std::mem::replace(&mut held, true) {
                let until = Instant::now() + REAP;
                while REFUSALS.load(Ordering::SeqCst) < refusals + late {
                    if Instant::now() >= until {
                        return Err(format!("the launch's clock read {late} failed at no time"));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                let _ = arriving.send(Instant::now());
            }
            Ok(continued())
        });
        let (input, writer) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let lasting = Clock::Armed {
            passes: 0,
            created: true,
            lasting: true,
            answer: DENIED,
        };
        let (bound, slack) = (Duration::from_millis(500), Duration::from_secs(2));
        let began = Instant::now();
        let (launched, clock) = refusing(lasting, move || launch.spawn_within(bound));
        let took = began.elapsed();
        let arrived = arrived.try_recv().map(|at| at.duration_since(began));
        assert!(
            arrived.is_ok_and(|arrived| arrived >= bound + slack),
            "premise: the thread ID arrives {slack:?} or more past the launch's deadline, so a \
             wait of `GRACE` from the kill ends past the limit below: {arrived:?}"
        );
        assert!(
            matches!(
                clock,
                Clock::Refused {
                    child: true,
                    lasting: Some(_),
                    ..
                }
            ),
            "premise: the clock read behind the creation and each later one fail until the \
             launch's kill: {clock:?}"
        );
        let Err(error) = launched else {
            panic!("a launch returned a child behind clock reads that failed");
        };
        let told = error.to_string();
        let unread = format!("and the read of its child's thread ID failed: {UNREAD_CLOCK}");
        assert!(
            error.kind() == io::ErrorKind::PermissionDenied && told.ends_with(&unread),
            "{told}"
        );
        assert_eq!(attended.ended(), Ok(()));
        let listed = UNREAPED.lock().unwrap().first().map(Launched::id);
        assert_eq!(
            (signals_sent(), unreaped(), listed.is_some()),
            (before.1 + 1, before.2 + 1, true),
            "the launch sent other than one `SIGKILL`, or left the standing child unlisted: {told}"
        );
        assert!(
            took >= bound + GRACE && took < bound + GRACE + slack,
            "the launch's wait for the standing child ended {took:?} behind its entry, where \
             `GRACE` past its deadline lies {:?} behind it",
            bound + GRACE
        );
        drop(writer);
        if let Some(pid) = listed {
            exits(pid);
            reap_unreaped(None);
        }
        assert_eq!(
            (open_descriptors(), unreaped()),
            (before.0, before.2),
            "the launch left a descriptor open, or a sweep left its child: {told}"
        );
        assert!(childless(), "a sweep left the launch's child: {told}");
    });
}

/// `first_read` starts a launch whose first clock read returns `answer`,
/// and requires that read to be the one answered. It returns the launch's
/// result once the launch has left the descriptors, the signal count and
/// the list of unreaped children as they were.
fn first_read(answer: Answer, bound: Duration) -> io::Result<()> {
    let before = (open_descriptors(), signals_sent(), unreaped());
    let (input, held) = io::pipe().expect("premise: the case makes a pipe");
    let mut launch = Launch::of("/bin/sh");
    launch.stdin(input);
    let scripted = Clock::Armed {
        passes: 0,
        created: false,
        lasting: false,
        answer,
    };
    let (launched, clock) = refusing(scripted, move || launch.spawn_within(bound));
    drop(held);
    assert_eq!(
        clock,
        taken(false),
        "premise: the launch's first clock read returns {answer:?}"
    );
    let launched = launched.map(|mut launched| {
        let ended = launched.wait();
        assert!(ended.is_ok_and(|status| status.success()), "{answer:?}");
    });
    assert_eq!(
        (open_descriptors(), signals_sent(), unreaped()),
        before,
        "{answer:?}: {launched:?}"
    );
    assert!(childless(), "{answer:?}: the launch left a child");
    launched
}

#[test]
fn a_launch_refuses_each_answer_of_its_first_clock_read_that_is_no_reading() {
    let id = "child::tests::clock::\
              a_launch_refuses_each_answer_of_its_first_clock_read_that_is_no_reading";
    run(id, DEADLINE, || {
        let fails = |result, errno| Answer::Fails { result, errno };
        let writes = |seconds, nanos| Answer::Writes { seconds, nanos };
        let undecoded = "a call returned a negative result outside the kernel's error numbers";
        let left = |seconds: i64, nanos: i64| {
            format!("`clock_gettime` returned 0 and left its time words at {seconds} and {nanos}")
        };
        let numbered = |errno| io::Error::from_raw_os_error(errno);
        let invalid = |told: &str| io::Error::new(io::ErrorKind::InvalidData, told.to_owned());
        let rows = [
            (fails(-1, libc::EINVAL), numbered(libc::EINVAL)),
            (fails(-1, 4095), numbered(4095)),
            (fails(-1, 4096), invalid(undecoded)),
            (fails(-1, 0), invalid(undecoded)),
            (fails(-2, libc::EPERM), invalid(undecoded)),
            (
                fails(5, 0),
                invalid("`clock_gettime` returned 5, and its one success result is 0"),
            ),
            (writes(-1, -1), invalid(&left(-1, -1))),
            (writes(-1, 7), invalid(&left(-1, 7))),
            (writes(-7, 0), invalid(&left(-7, 0))),
            (writes(7, 1_000_000_000), invalid(&left(7, 1_000_000_000))),
            (writes(7, -1), invalid(&left(7, -1))),
        ];
        for (answer, expected) in rows {
            let Err(error) = first_read(answer, DEADLINE) else {
                panic!("a launch took {answer:?} as a reading of its clock");
            };
            let told = format!("the launch's read of the monotonic clock failed: {expected}");
            assert_eq!(
                (error.kind(), error.to_string()),
                (expected.kind(), told),
                "{answer:?}"
            );
        }
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `now` provides writable storage for one `timespec`
        // throughout the `clock_gettime` call.
        let read = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now) };
        assert_eq!(read, 0, "premise: the case reads its clock");
        for nanos in [0, 999_999_999] {
            let launched = first_read(writes(now.tv_sec, nanos), DEADLINE);
            assert!(
                launched.is_ok(),
                "a launch refused a reading of {nanos} nanoseconds: {launched:?}"
            );
        }
        let early = first_read(writes(0, 0), Duration::ZERO);
        assert_eq!(
            early.map_err(|error| error.kind()),
            Err(io::ErrorKind::TimedOut),
            "a launch of bound zero whose first reading is the clock's origin ends at its \
             deadline, which that reading is"
        );
    });
}
