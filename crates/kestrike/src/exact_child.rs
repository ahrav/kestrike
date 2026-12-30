//! Runs one libtest case of this crate in a fresh process of the test
//! executable, through [`kept_threads::child`], which supervises the child
//! and credits it only from its completed one-test run.
//!
//! A child of this crate is created by a thread of [`apart`], whose
//! descriptor table holds the three standard descriptors and what the
//! supervisors of this module made there. Such a child never holds a copy of
//! a descriptor that a case of the parent has open, a lock's file among them,
//! so its start waits for no fixture and no test membership: on such a thread
//! [`spawn_quiet`] gives its guard at once, and a caller may hold a fixture or
//! a test membership while it starts a child here. The crate opens every lock
//! close-on-exec, and the executed child starts with the crate's lock
//! descriptors closed. Inside [`on_the_caller`] a child starts on the calling
//! thread, where `spawn_quiet` waits until no fixture or test membership
//! lives, as it does for every start by another road.

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::io;
use std::time::{Duration, Instant};

use kept_threads::child;
pub(crate) use kept_threads::child::{
    DRAINS, Outcome, credited, entered, is_child, report, signals_sent,
};
use kept_threads::child::{Launch, Launched};

use crate::bind::fixture::spawn_quiet;

/// Spawns `launch` while no fixture or test membership lives, or at once on
/// a thread of [`apart`].
fn quiet(launch: &mut Launch) -> io::Result<Launched> {
    let quiet = spawn_quiet();
    let child = launch.spawn();
    drop(quiet);
    child
}

/// Threads that share one descriptor table apart from the process's: the
/// table of the first thread, which took it by `CLOSE_RANGE_UNSHARE` in one
/// call, so that it holds the three standard descriptors alone and never held
/// a copy of another. Each piece of work runs on a thread of its own that the
/// first thread starts, which shares that table; a child created there takes
/// a copy of that table and of no other.
mod apart {
    use std::any::Any;
    use std::io;
    use std::path::PathBuf;
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Mutex, OnceLock, PoisonError};
    use std::thread;

    type Job = Box<dyn FnOnce() + Send + 'static>;

    /// The sender of the first thread's work, made with that thread at the
    /// first call.
    fn first() -> &'static Mutex<Sender<Job>> {
        static FIRST: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
        FIRST.get_or_init(|| {
            let (jobs, taken) = mpsc::channel::<Job>();
            let (told, own) = mpsc::channel::<io::Result<()>>();
            thread::Builder::new()
                .name("descriptors apart".to_owned())
                .spawn(move || {
                    // SAFETY: the call takes no pointer. It gives the calling thread a
                    // descriptor table of its own that holds the three standard descriptors
                    // alone, in one step, so that this thread never holds a copy of a
                    // descriptor a case has open, a lock among them. No Rust value of this
                    // thread owns a descriptor yet.
                    let own = unsafe {
                        crate::bind::raw(
                            libc::SYS_close_range,
                            [
                                3,
                                crate::bind::Word::from(u32::MAX),
                                crate::bind::Word::from(libc::CLOSE_RANGE_UNSHARE),
                                0,
                                0,
                                0,
                            ],
                        )
                    };
                    let taken_apart = match own {
                        0 => Ok(()),
                        _ => Err(io::Error::last_os_error()),
                    };
                    let refused = taken_apart.is_err();
                    let _ = told.send(taken_apart);
                    if refused {
                        return;
                    }
                    for job in taken {
                        // A thread shares the table of the thread that starts it.
                        if let Err(error) = thread::Builder::new().spawn(job) {
                            // The dropped job closes its answer's channel, and its
                            // caller panics there.
                            eprintln!("kestrike: a thread of the table apart: {error}");
                        }
                    }
                })
                .expect("the first thread of the table apart starts");
            own.recv()
                .expect("the first thread answers")
                .unwrap_or_else(|error| panic!("close_range with CLOSE_RANGE_UNSHARE: {error}"));
            Mutex::new(jobs)
        })
    }

    /// Runs `work` on a thread of the table apart and returns what it
    /// returns. The thread takes the caller's signal mask and, in a
    /// file-system context of its own, the caller's working directory, which
    /// a child created there inherits as it would from the caller. A panic of
    /// `work` resumes on the caller.
    pub(super) fn on<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let mut mask = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
        // SAFETY: a null new set reads the calling thread's mask into `mask`, which is
        // writable for one set.
        let read = unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), mask.as_mut_ptr())
        };
        assert_eq!(read, 0, "the caller's signal mask is read");
        // SAFETY: the successful call above wrote the set.
        let mask = unsafe { mask.assume_init() };
        let directory: Option<PathBuf> = std::env::current_dir().ok();
        let (done, ended) = mpsc::channel::<Result<T, Box<dyn Any + Send>>>();
        let job: Job = Box::new(move || {
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::bind::fixture::table_apart();
                // SAFETY: `mask` is an initialized set, and a null old set is valid.
                let set = unsafe {
                    libc::pthread_sigmask(libc::SIG_SETMASK, &mask, std::ptr::null_mut())
                };
                assert_eq!(set, 0, "the caller's signal mask is set");
                if let Some(directory) = &directory {
                    // SAFETY: the call takes no pointer and leaves the thread on the
                    // table apart; the working directory it changes next is then its own.
                    let own = unsafe { libc::unshare(libc::CLONE_FS) };
                    assert_eq!(own, 0, "unshare(CLONE_FS): {}", io::Error::last_os_error());
                    std::env::set_current_dir(directory).expect("the caller's working directory");
                }
                work()
            }));
            let _ = done.send(ran);
        });
        first()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(job)
            .expect("the first thread of the table apart lives");
        match ended
            .recv()
            .expect("a thread of the table apart ran the work")
        {
            Ok(answer) => answer,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }
}

thread_local! {
    /// Whether this thread asked, through [`on_the_caller`], that its
    /// supervisors start and end on it.
    static ON_THE_CALLER: Cell<bool> = const { Cell::new(false) };
}

/// Runs `body` with each supervisor it makes started on the calling thread,
/// where [`spawn_quiet`] waits until no fixture or test membership lives, and
/// with each call on such a supervisor's child made by the thread that calls
/// it. A case that counts the calling thread's signals, or whose seccomp
/// filter answers the supervisor's system calls on its own thread, runs its
/// supervisors so, and ends each on the thread that made it.
pub(crate) fn on_the_caller<R>(body: impl FnOnce() -> R) -> R {
    struct Restored(bool);
    impl Drop for Restored {
        fn drop(&mut self) {
            ON_THE_CALLER.with(|asked| asked.set(self.0));
        }
    }
    let _restored = Restored(ON_THE_CALLER.with(|asked| asked.replace(true)));
    body()
}

/// Runs `work` on a thread of [`apart`], or on the calling thread where
/// `here` is true.
fn supervised<T: Send + 'static>(here: bool, work: impl FnOnce() -> T + Send + 'static) -> T {
    if here { work() } else { apart::on(work) }
}

/// The owned words of a child's added environment.
fn owned(env: &[(&str, &OsStr)]) -> Vec<(String, OsString)> {
    env.iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

/// Runs `body` as test `id` in a fresh child, as [`child::run`] does. The
/// parent creates and supervises the child on a thread of [`apart`] and waits
/// for no fixture and no test membership; inside [`on_the_caller`] it blocks
/// until none lives before the child spawns.
///
/// # Panics
///
/// As [`child::run`].
pub(crate) fn run(id: &str, deadline: Duration, body: impl FnOnce()) {
    if !is_child(id) && !ON_THE_CALLER.with(Cell::get) {
        return fresh(id, deadline);
    }
    child::run_through(quiet, id, deadline, || {
        child_only();
        body();
        let _ = crate::soak::writers_joined(Duration::from_secs(2));
    });
}

/// The parent's side of [`run`], as [`child::run_through`] takes it, on a
/// thread of [`apart`].
///
/// # Panics
///
/// As [`child::run`].
fn fresh(id: &str, deadline: Duration) {
    let caller = std::thread::current();
    assert_eq!(
        caller.name(),
        Some(id),
        "the test on this thread declares another ID"
    );
    let named = id.to_owned();
    let outcome = apart::on(move || {
        child::ExactChild::spawn_through(quiet, &named, &[])
            .map(|child| child.finish(Instant::now() + deadline))
    })
    .unwrap_or_else(|error| panic!("spawn {id}: {error}"));
    assert!(credited(id, &outcome), "{id} in a fresh child: {outcome:?}");
}

#[track_caller]
pub(crate) fn child_only() {
    let marked = child::marked();
    assert!(
        marked,
        "this start belongs in a one-case child: reach it through `exact_child::run` or \
         `ExactChild::spawn`, or start under `spawn_quiet`"
    );
}

/// One supervised child of this crate running one test ID: a
/// [`child::ExactChild`] that a thread of [`apart`] created, with each call on
/// the child's process descriptor made on such a thread, where that
/// descriptor stands; or, made inside [`on_the_caller`], one that spawned
/// through [`spawn_quiet`] on the thread that made it. The flag is true for
/// the second. Dropping an unsettled supervisor attempts to kill and reap its
/// child.
pub(crate) struct ExactChild(Option<child::ExactChild>, bool);

impl ExactChild {
    /// Starts the current test executable on test `id` alone, with the
    /// marker naming it and `env` added to the child's command. The child
    /// holds no copy of a descriptor of this process's cases, so the caller
    /// may hold a fixture or a test membership; inside [`on_the_caller`]
    /// `spawn` blocks until none lives, so the caller holds none there.
    ///
    /// # Errors
    ///
    /// As [`child::ExactChild::spawn`].
    pub(crate) fn spawn(id: &str, env: &[(&str, &OsStr)]) -> io::Result<Self> {
        let (id, env) = (id.to_owned(), owned(env));
        let here = ON_THE_CALLER.with(Cell::get);
        supervised(here, move || {
            let env: Vec<(&str, &OsStr)> = env
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_os_str()))
                .collect();
            child::ExactChild::spawn_through(quiet, &id, &env)
        })
        .map(|child| Self(Some(child), here))
    }

    /// Starts test `id` as [`Self::spawn`] does, through `program` and its
    /// `leading` arguments, which execute the test executable's command line
    /// after them, such as `unshare --net`. The child includes ignored
    /// tests, so an ignored case runs by its exact ID.
    ///
    /// # Errors
    ///
    /// As [`Self::spawn`].
    pub(crate) fn spawn_under(
        program: &str,
        leading: &[&str],
        id: &str,
        env: &[(&str, &OsStr)],
    ) -> io::Result<Self> {
        let (program, id, env) = (program.to_owned(), id.to_owned(), owned(env));
        let leading: Vec<String> = leading.iter().map(|word| (*word).to_owned()).collect();
        let here = ON_THE_CALLER.with(Cell::get);
        supervised(here, move || {
            let env: Vec<(&str, &OsStr)> = env
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_os_str()))
                .collect();
            let leading: Vec<&str> = leading.iter().map(String::as_str).collect();
            child::ExactChild::spawn_under_through(quiet, &program, &leading, &id, &env)
        })
        .map(|child| Self(Some(child), here))
    }

    pub(crate) fn id(&self) -> u32 {
        let child = self.0.as_ref();
        child
            .expect("a supervisor holds its child until the call that ends it")
            .id()
    }

    /// As [`child::ExactChild::next_report`], which reads the lines its
    /// readers hand over and makes no call on a descriptor.
    pub(crate) fn next_report(&mut self, until: Instant) -> Option<String> {
        let child = self.0.as_mut();
        child
            .expect("a supervisor holds its child until the call that ends it")
            .next_report(until)
    }

    /// As [`child::ExactChild::finish`].
    pub(crate) fn finish(mut self, deadline: Instant) -> Outcome {
        let child = self.0.take();
        let child = child.expect("a supervisor holds its child until the call that ends it");
        supervised(self.1, move || child.finish(deadline))
    }

    /// As [`child::ExactChild::finish_observed`].
    pub(crate) fn finish_observed(mut self, deadline: Instant) -> (Outcome, Vec<String>) {
        let child = self.0.take();
        let child = child.expect("a supervisor holds its child until the call that ends it");
        supervised(self.1, move || child.finish_observed(deadline))
    }

    /// As [`child::ExactChild::kill`].
    pub(crate) fn kill(mut self) -> Outcome {
        let child = self.0.take();
        let child = child.expect("a supervisor holds its child until the call that ends it");
        supervised(self.1, move || child.kill())
    }
}

impl Drop for ExactChild {
    /// The inner supervisor's drop signals and waits through the child's
    /// process descriptor, so it runs where that descriptor stands.
    fn drop(&mut self) {
        if let Some(child) = self.0.take() {
            supervised(self.1, move || drop(child));
        }
    }
}

pub(crate) fn default_action(signal: libc::c_int) {
    let open = crate::net::serving::only(signal);
    // SAFETY: `SIG_DFL` selects the kernel's default action for `signal` alone, `open` is an initialized set,
    // and a null old mask is valid.
    unsafe {
        assert_ne!(libc::signal(signal, libc::SIG_DFL), libc::SIG_ERR);
        assert_eq!(
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &open, std::ptr::null_mut()),
            0
        );
    }
}

/// `on_standard_error` restores descriptor 2 before returning `body`'s value or panic payload, so subsequent writes to
/// descriptor 2 reach the original standard error. The saved copy is close-on-exec and released on every path; a failed
/// swap or restore makes `on_standard_error` panic. The caller must reserve descriptor 2 for the redirection because
/// descriptor 2 is process-wide.
pub(crate) fn on_standard_error<R>(
    target: std::os::fd::BorrowedFd<'_>,
    body: impl FnOnce() -> R,
) -> std::thread::Result<R> {
    use std::os::fd::{AsFd, AsRawFd};
    let saved = std::io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .expect("descriptor 2 is saved");
    // SAFETY: `target` supplies a live source descriptor, and the caller reserves process-wide standard error for the
    // redirection.
    assert_eq!(
        unsafe { libc::dup2(target.as_raw_fd(), 2) },
        2,
        "descriptor 2 points at the target"
    );
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    // SAFETY: `saved` is a live descriptor this function owns, and `dup2` repoints descriptor 2 at it.
    assert_eq!(
        unsafe { libc::dup2(saved.as_raw_fd(), 2) },
        2,
        "descriptor 2 is restored"
    );
    result
}
