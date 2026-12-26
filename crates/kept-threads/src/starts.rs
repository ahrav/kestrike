//! Tests hold a thread start of their own thread, and make one fail.
//! `pthread_create` below is the test executable's own definition, which
//! the linker binds every call of the executable to in place of the C
//! library's. The name is hidden: an object that links this module binds
//! its own calls to the definition and exports the name to no other
//! object, so a shared object built with this module gives the process
//! that loads it no `pthread_create`. It first runs what the calling
//! thread armed with
//! `before_next_start`. It then counts down what the calling thread armed
//! with `refuse_start_after` and refuses the armed start with `EAGAIN`, as
//! an operating system at its thread limit does. Every other call it
//! passes to the C library.
//!
//! An executable whose starts reached the C library directly would run no
//! armed act and refuse no start, so each test executable that holds a
//! start runs [`assert_holds_a_start`] in a case of its own, and each that
//! refuses one runs [`assert_refuses_a_start`].

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_ulong, c_void};
use std::fs;
use std::mem::MaybeUninit;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

thread_local! {
    static BEFORE: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    /// The number of starts of the calling thread that still pass before
    /// the refused one, while a refusal is armed.
    static PASSES: Cell<Option<usize>> = const { Cell::new(None) };
    /// What the refused start runs first.
    static FIRST: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// `EAGAIN` on Linux.
const EAGAIN: c_int = 11;

/// The calling thread's next thread start runs `act` first, on the calling
/// thread, before the new thread exists.
pub fn before_next_start(act: impl FnOnce() + 'static) {
    BEFORE.with(|before| *before.borrow_mut() = Some(Box::new(act)));
}

/// The calling thread's next `passed` thread starts pass. The start after
/// them runs `first` on the calling thread and is then refused with
/// `EAGAIN`, and later starts pass again.
pub fn refuse_start_after(passed: usize, first: impl FnOnce() + 'static) {
    FIRST.with(|armed| *armed.borrow_mut() = Some(Box::new(first)));
    PASSES.set(Some(passed));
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

// Gives `pthread_create` hidden visibility in the object that holds the
// definition below.
core::arch::global_asm!(".hidden pthread_create");

/// Runs what the calling thread armed to run first, refuses the start the
/// calling thread armed a refusal for, and starts every other thread
/// through the C library. A thread whose thread-locals are already
/// destroyed has armed nothing.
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
    match PASSES.try_with(Cell::get) {
        Ok(Some(0)) => {
            PASSES.set(None);
            if let Some(first) = FIRST.with(|armed| armed.borrow_mut().take()) {
                first();
            }
            return EAGAIN;
        }
        Ok(Some(passes)) => PASSES.set(Some(passes - 1)),
        Ok(None) | Err(_) => {}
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

/// Panics unless the calling executable holds its thread starts: an armed
/// act runs once, on the thread that armed it, before the thread it starts
/// runs. A start by another thread leaves it armed, and a later start by
/// the arming thread runs nothing.
pub fn assert_holds_a_start() {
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

/// Panics unless the calling executable refuses the starts a thread arms:
/// an armed refusal lets the starts before it pass, runs its act and
/// refuses one start of the arming thread, and lets the next start pass. A
/// start by another thread is not counted.
pub fn assert_refuses_a_start() {
    use std::rc::Rc;
    use std::thread::Builder;

    let ran = Rc::new(Cell::new(false));
    let act = Rc::clone(&ran);
    refuse_start_after(1, move || act.set(true));
    thread::spawn(|| thread::spawn(|| ()).join().unwrap())
        .join()
        .unwrap();
    assert!(!ran.get());
    let refused = Builder::new().spawn(|| ()).map(|_| ());
    assert!(ran.get());
    assert_eq!(
        refused.map_err(|error| error.raw_os_error()),
        Err(Some(EAGAIN))
    );
    Builder::new().spawn(|| ()).unwrap().join().unwrap();
}

unsafe extern "C" {
    fn getrlimit(resource: i32, limit: *mut [u64; 2]) -> i32;
    fn setrlimit(resource: i32, limit: *const [u64; 2]) -> i32;
    fn getpagesize() -> i32;
}

/// `RLIMIT_AS` on Linux.
const ADDRESS_SPACE: i32 = 9;

/// Runs `act` with the process's address space limited to 1 MiB more than
/// it holds, which leaves no room for a thread's stack, and lifts the
/// limit again. Only a child process calls this: the limit holds for
/// every thread of the process.
pub fn without_room_for_a_stack<T>(act: impl FnOnce() -> T) -> T {
    let statm = fs::read_to_string("/proc/self/statm").unwrap();
    let pages: u64 = statm.split(' ').next().unwrap().parse().unwrap();
    let mut lifted = MaybeUninit::<[u64; 2]>::uninit();
    // SAFETY: `getpagesize` takes no argument. `getrlimit` fills `lifted`,
    // which has the layout of `struct rlimit` on 64-bit Linux, two
    // unsigned 64-bit limits, and `setrlimit` reads a value of that
    // layout.
    unsafe {
        let page = u64::try_from(getpagesize()).unwrap();
        assert_eq!(getrlimit(ADDRESS_SPACE, lifted.as_mut_ptr()), 0);
        let lifted = lifted.assume_init();
        let tight = [pages * page + (1 << 20), lifted[1]];
        assert_eq!(setrlimit(ADDRESS_SPACE, &tight), 0);
        let done = act();
        assert_eq!(setrlimit(ADDRESS_SPACE, &lifted), 0);
        done
    }
}

/// This executable holds a thread start: without this, a case that holds
/// a start would pass in an executable whose starts reach the C library
/// directly.
#[test]
fn an_armed_act_runs_once_before_the_arming_threads_next_start() {
    assert_holds_a_start();
}

/// This executable refuses a thread start: without this, a case that
/// refuses a start would read a start that succeeded in an executable
/// whose starts reach the C library directly.
#[test]
fn an_armed_refusal_refuses_one_start_of_the_arming_thread() {
    assert_refuses_a_start();
}

/// The two names this crate defines for the C library's calls,
/// `pthread_create` here and `pthread_detach` of `detaches`, are local
/// symbols of this executable, which `nm` lists with a `t`: a hidden name
/// is local to the object that links it, so a shared object built with the
/// two modules exports neither. A definition of default visibility is
/// listed with a `T`.
#[test]
fn the_names_defined_for_the_c_library_s_calls_are_local_to_this_executable() {
    let executable = std::env::current_exe().expect("the test executable has a path");
    let listed = std::process::Command::new("nm")
        .arg(&executable)
        .env("LC_ALL", "C")
        .output()
        .expect("nm starts");
    let failure = String::from_utf8_lossy(&listed.stderr);
    assert!(listed.status.success(), "nm ended with {failure}");
    let symbols = String::from_utf8(listed.stdout).expect("nm prints UTF-8");
    for defined in ["pthread_create", "pthread_detach"] {
        let kinds: Vec<&str> = symbols
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let (_, kind, name) = (words.next()?, words.next()?, words.next()?);
                (name == defined).then_some(kind)
            })
            .collect();
        assert_eq!(kinds, ["t"], "the symbols named {defined}");
    }
}
