//! Tests hold a thread start of their own thread. `pthread_create` below is
//! the test executable's own definition, which the linker binds every call
//! of the executable to in place of the C library's: it first runs what the
//! calling thread armed with `before_next_start`, then passes the call to
//! the C library.

use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_ulong, c_void};
use std::sync::OnceLock;

thread_local! {
    static BEFORE: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// The calling thread's next thread start runs `act` first, on the calling
/// thread, before the new thread exists.
pub(crate) fn before_next_start(act: impl FnOnce() + 'static) {
    BEFORE.with(|before| *before.borrow_mut() = Some(Box::new(act)));
}

/// `pthread_t` on Linux.
type Handle = c_ulong;

type Start = extern "C" fn(*mut c_void) -> *mut c_void;

type Create = unsafe extern "C" fn(*mut Handle, *const c_void, Start, *mut c_void) -> c_int;

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// glibc's `RTLD_NEXT`: `dlsym` searches the objects loaded behind the
/// executable, where the C library's definition is the first.
const NEXT: *mut c_void = usize::MAX as *mut c_void;

/// Runs what the calling thread armed, then starts the thread through the
/// C library. A thread whose thread-locals are already destroyed has armed
/// nothing.
#[unsafe(no_mangle)]
pub extern "C" fn pthread_create(
    thread: *mut Handle,
    attributes: *const c_void,
    start: Start,
    argument: *mut c_void,
) -> c_int {
    static LIBRARY: OnceLock<Create> = OnceLock::new();
    let armed = BEFORE.try_with(|before| before.borrow_mut().take());
    if let Ok(Some(act)) = armed {
        act();
    }
    let create = LIBRARY.get_or_init(|| {
        // SAFETY: the symbol name is a NUL-terminated string, and `NEXT` is
        // a handle `dlsym` defines.
        let found = unsafe { dlsym(NEXT, c"pthread_create".as_ptr()) };
        assert!(!found.is_null(), "the C library defines pthread_create");
        // SAFETY: the address is the C library's `pthread_create`, a
        // function of this signature.
        unsafe { std::mem::transmute::<*mut c_void, Create>(found) }
    });
    // SAFETY: the four arguments are the caller's, passed on unchanged, so
    // the caller's contract with `pthread_create` holds for this call.
    unsafe { create(thread, attributes, start, argument) }
}

/// An armed act runs once, on the thread that armed it, before the thread
/// it starts runs. A start by another thread leaves it armed, and a later
/// start by the arming thread runs nothing. Without this, a case that
/// holds a start would pass in an executable whose starts reach the C
/// library directly.
#[test]
fn an_armed_act_runs_once_before_the_arming_threads_next_start() {
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::thread;

    let order = Arc::new(Mutex::new(Vec::new()));
    let record = |what: &'static str| {
        let order = Arc::clone(&order);
        move || order.lock().unwrap().push((what, thread::current().id()))
    };
    let (go, goes) = mpsc::channel::<()>();
    let other = record("another thread's start");
    let elsewhere = thread::spawn(move || {
        goes.recv().unwrap();
        thread::spawn(other).join().unwrap();
    });
    before_next_start(record("act"));
    go.send(()).unwrap();
    elsewhere.join().unwrap();
    thread::spawn(record("first")).join().unwrap();
    thread::spawn(record("second")).join().unwrap();
    let order = order.lock().unwrap();
    let names: Vec<&str> = order.iter().map(|(what, _)| *what).collect();
    assert_eq!(names, ["another thread's start", "act", "first", "second"]);
    assert_eq!(order[1].1, thread::current().id());
}
