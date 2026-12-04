//! Tests refuse a thread start of their own thread. `pthread_create` below
//! is the test executable's own definition, which the linker binds every
//! call of the executable to in place of the C library's: it counts down
//! what the calling thread armed with `refuse_start_after`, refuses the
//! armed start with `EAGAIN` as an operating system at its thread limit
//! does, and passes every other call to the C library.

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_ulong, c_void};
use std::sync::OnceLock;

thread_local! {
    /// The number of starts of the calling thread that still pass before
    /// the refused one, while a refusal is armed.
    static PASSES: Cell<Option<usize>> = const { Cell::new(None) };
    /// What the refused start runs first.
    static FIRST: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// The calling thread's next `passed` thread starts pass. The start after
/// them runs `first` on the calling thread and is then refused with
/// `EAGAIN`, and later starts pass again.
pub(crate) fn refuse_start_after(passed: usize, first: impl FnOnce() + 'static) {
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

/// Refuses the start the calling thread armed, and starts every other
/// thread through the C library. A thread whose thread-locals are already
/// destroyed has armed nothing.
#[unsafe(no_mangle)]
pub extern "C" fn pthread_create(
    thread: *mut Handle,
    attributes: *const c_void,
    start: Start,
    argument: *mut c_void,
) -> c_int {
    static LIBRARY: OnceLock<Create> = OnceLock::new();
    match PASSES.try_with(Cell::get) {
        Ok(Some(0)) => {
            PASSES.set(None);
            if let Some(first) = FIRST.with(|armed| armed.borrow_mut().take()) {
                first();
            }
            return libc::EAGAIN;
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

/// An armed refusal lets the starts before it pass, runs its act and
/// refuses one start of the arming thread, and lets the next start pass. A
/// start by another thread is not counted. Without this, a case that
/// refuses a start would read a start that succeeded in an executable
/// whose starts reach the C library directly.
#[test]
fn an_armed_refusal_refuses_one_start_of_the_arming_thread() {
    use std::rc::Rc;
    use std::thread::Builder;

    let ran = Rc::new(Cell::new(false));
    let act = Rc::clone(&ran);
    refuse_start_after(1, move || act.set(true));
    std::thread::spawn(|| std::thread::spawn(|| ()).join().unwrap())
        .join()
        .unwrap();
    assert!(!ran.get());
    let refused = Builder::new().spawn(|| ()).map(|_| ());
    assert!(ran.get());
    assert_eq!(
        refused.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EAGAIN))
    );
    Builder::new().spawn(|| ()).unwrap().join().unwrap();
}
