//! Tests count the threads their own thread detaches, and the threads the
//! whole process detaches. The standard library detaches a thread when its
//! `JoinHandle` drops unjoined, so a count is a number of handles dropped.
//! On Linux with the GNU C library, `pthread_detach` below is the test
//! executable's own definition, which the linker binds every call of the
//! executable to in place of the C library's: it counts the call for the
//! calling thread and for the process and passes it to the C library. The
//! name is hidden: an object that links this module binds its own calls to
//! the definition and exports the name to no other object, so a shared
//! object built with this module gives the process that loads it no
//! `pthread_detach`. On
//! other systems nothing is counted and both counts read zero.
//!
//! An executable whose calls reached the C library directly would read
//! zero as well, so each test executable that reads a count runs
//! [`assert_counts_a_thread`] in a case of its own. Other cases of an
//! executable detach threads of their own, so a case that reads the
//! process's count runs alone in a child process.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

thread_local! {
    /// The cell has no destructor, so a detach in a thread that is ending
    /// still finds it.
    static DETACHES: Cell<usize> = const { Cell::new(0) };
}

/// The number of threads the calling thread has detached.
pub fn detaches() -> usize {
    DETACHES.get()
}

static PROCESS: AtomicUsize = AtomicUsize::new(0);

/// The number of threads the threads of this process have detached.
pub fn process_detaches() -> usize {
    PROCESS.load(Ordering::SeqCst)
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod counted {
    use std::ffi::{c_char, c_int, c_ulong, c_void};
    use std::sync::OnceLock;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::thread;

    use super::{DETACHES, PROCESS, detaches, process_detaches};

    /// `pthread_t` on Linux.
    type Handle = c_ulong;

    type Detach = unsafe extern "C" fn(Handle) -> c_int;

    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    /// glibc's `RTLD_NEXT`: `dlsym` searches the objects loaded behind the
    /// executable, where the C library's definition is the first.
    const NEXT: *mut c_void = usize::MAX as *mut c_void;

    // Gives `pthread_detach` hidden visibility in the object that holds the
    // definition below.
    core::arch::global_asm!(".hidden pthread_detach");

    /// Counts the call for the calling thread and for the process, then
    /// detaches `thread` through the C library.
    #[unsafe(no_mangle)]
    pub extern "C" fn pthread_detach(thread: Handle) -> c_int {
        static LIBRARY: OnceLock<Detach> = OnceLock::new();
        DETACHES.set(DETACHES.get() + 1);
        PROCESS.fetch_add(1, Ordering::SeqCst);
        let detach = LIBRARY.get_or_init(|| {
            // SAFETY: the symbol name is a NUL-terminated string, and `NEXT`
            // is a handle `dlsym` defines.
            let found = unsafe { dlsym(NEXT, c"pthread_detach".as_ptr()) };
            assert!(!found.is_null(), "the C library defines pthread_detach");
            // SAFETY: the address is the C library's `pthread_detach`, a
            // function of this signature.
            unsafe { std::mem::transmute::<*mut c_void, Detach>(found) }
        });
        // SAFETY: `thread` is the caller's argument, passed on unchanged, so
        // the caller's contract with `pthread_detach` holds for this call.
        unsafe { detach(thread) }
    }

    /// Panics unless the calling executable counts its detaches by thread:
    /// a handle that drops unjoined counts once for the thread that drops
    /// it and for no other thread, and a joined handle counts for none.
    pub fn assert_counts_a_thread() {
        let before = detaches();
        thread::spawn(|| ()).join().unwrap();
        assert_eq!(detaches() - before, 0);
        let (release, held) = mpsc::channel::<()>();
        drop(thread::spawn(move || held.recv()));
        assert_eq!(detaches() - before, 1);
        let elsewhere = thread::spawn(detaches).join().unwrap();
        assert_eq!(elsewhere, 0);
        drop(release);
    }

    /// Panics unless the calling executable counts its detaches for the
    /// process: a handle that another thread drops unjoined counts once
    /// for the process and not for the calling thread, and a joined handle
    /// counts for neither. The caller runs alone in a child process.
    pub fn assert_counts_the_process() {
        let (own, process) = (detaches(), process_detaches());
        thread::spawn(|| ()).join().unwrap();
        assert_eq!(process_detaches() - process, 0);
        let (release, held) = mpsc::channel::<()>();
        let dropper = thread::spawn(move || drop(thread::spawn(move || held.recv())));
        dropper.join().unwrap();
        assert_eq!(process_detaches() - process, 1);
        assert_eq!(detaches() - own, 0);
        drop(release);
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub use counted::{assert_counts_a_thread, assert_counts_the_process};

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod tests {
    use std::time::Duration;

    use super::{assert_counts_a_thread, assert_counts_the_process};
    use crate::child;

    /// This executable counts a dropped handle once for its dropper and a
    /// joined one never.
    #[test]
    fn a_dropped_handle_counts_once_for_its_dropper_and_a_joined_one_never() {
        assert_counts_a_thread();
    }

    /// This executable counts a handle that another thread drops once for
    /// the process. The case runs alone in a child process.
    #[test]
    fn a_handle_dropped_by_another_thread_counts_once_for_the_process() {
        child::run(
            "detaches::tests::a_handle_dropped_by_another_thread_counts_once_for_the_process",
            Duration::from_secs(60),
            assert_counts_the_process,
        );
    }
}
