//! Tests count the threads their own thread detaches. The standard library
//! detaches a thread when its `JoinHandle` drops unjoined, so the count is
//! the number of handles the calling thread dropped. On Linux with the GNU C
//! library, `pthread_detach` below is the test executable's own definition,
//! which the linker binds every call of the executable to in place of the C
//! library's: it counts the call for the calling thread and passes it to
//! the C library. On other systems nothing is counted and `detaches` reads
//! zero.

use std::cell::Cell;

thread_local! {
    /// The cell has no destructor, so a detach in a thread that is ending
    /// still finds it.
    static DETACHES: Cell<usize> = const { Cell::new(0) };
}

/// The number of threads the calling thread has detached.
pub(crate) fn detaches() -> usize {
    DETACHES.get()
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod counted {
    use std::ffi::{c_char, c_int, c_ulong, c_void};
    use std::sync::OnceLock;

    use super::{DETACHES, detaches};

    /// `pthread_t` on Linux.
    type Handle = c_ulong;

    type Detach = unsafe extern "C" fn(Handle) -> c_int;

    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    /// glibc's `RTLD_NEXT`: `dlsym` searches the objects loaded behind the
    /// executable, where the C library's definition is the first.
    const NEXT: *mut c_void = usize::MAX as *mut c_void;

    /// Counts the call for the calling thread, then detaches `thread`
    /// through the C library.
    #[unsafe(no_mangle)]
    pub extern "C" fn pthread_detach(thread: Handle) -> c_int {
        static LIBRARY: OnceLock<Detach> = OnceLock::new();
        DETACHES.set(DETACHES.get() + 1);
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

    /// A handle that drops unjoined counts once for the thread that drops it
    /// and for no other thread, and a joined handle counts for none. Without
    /// this, a count of zero would also be what an executable reads whose
    /// calls reach the C library directly.
    #[test]
    fn a_dropped_handle_counts_once_for_its_dropper_and_a_joined_one_never() {
        use std::sync::mpsc;
        use std::thread;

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
}
