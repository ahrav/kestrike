//! `run` checks the chaos contract with the arguments and the environment the process is given. It
//! catches SIGXFSZ first, so a write past the soft file size limit fails with `EFBIG` and reaches the
//! validator's refusal of a failed write. It wraps the usage and the help for the terminal on
//! standard output where `COLUMNS` names no width, as the script's argument reader does. A standard
//! descriptor that was closed at startup denotes an unavailable validator stream, as the
//! script's interpreter holds `None` for it. On Linux, `record` identifies standard descriptors
//! closed at startup; on other targets, each standard descriptor reads as open. `run` sets the
//! validator's codec at startup after arming its allocator and catching SIGXFSZ. On Linux, `locale::of_environment` reads the
//! codeset of the
//! locale the environment names; on other targets, and where the environment names no installed
//! locale or names `C` or `POSIX`, the codec stays UTF-8. Under ARMSCII-8, EUC-TW or
//! GEORGIAN-PS, `run` writes the script interpreter's startup text and returns 1. Under another
//! codeset without a codec, `run` writes a line of its own and returns 2.

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::ffi::CStr;
use std::os::fd::{BorrowedFd, IntoRawFd as _};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use crate::chaos_contract::locale::{Codec, Unknown, of_environment};

pub const NAME: &str = "chaos-validate-contract";

/// `CLOSED[fd]` holds once [`record`] has found descriptor `fd` closed.
static CLOSED: [AtomicBool; 3] = [
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
];

/// `record` stores in [`CLOSED`] which of the descriptors 0, 1 and 2 the process started without.
/// The Rust runtime opens the null device on each such descriptor before `main`, so `record`
/// checks the descriptors during `.init_array` processing, before Rust initializes them. It is
/// registered on Linux; on another target [`closed_at_start`] reads each descriptor as open and
/// the validator writes to the null device the runtime opened.
#[cfg(target_os = "linux")]
extern "C" fn record() {
    for (fd, closed) in (0..).zip(&CLOSED) {
        // SAFETY: `fcntl` with `F_GETFD` queries the flags of descriptor `fd` by its number alone.
        // musl's variadic `fcntl` reads the third operand as `c_ulong`.
        let absent = unsafe { libc::fcntl(fd, libc::F_GETFD, 0 as libc::c_ulong) } == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::EBADF);
        closed.store(absent, Ordering::Relaxed);
    }
}

/// On Linux, `.init_array` schedules `record` before Rust initializes the standard descriptors.
// SAFETY: the C library calls each function of `.init_array` once, on the main thread, ahead of
// `main`, in each Linux executable that keeps this entry. `record` ignores the arguments the C
// library passes. Its whole effect is three calls of `fcntl`, a read of the calling thread's
// `errno` where a call returns `-1`, and one store in each atomic of `CLOSED`, `true` for
// `EBADF` alone.
#[cfg(target_os = "linux")]
#[used]
#[unsafe(link_section = ".init_array")]
static RECORD: extern "C" fn() = record;

/// `closed_at_start` holds where the process started without descriptor `fd`, one of 0, 1 and 2,
/// on Linux, and gives `false` on every other target.
pub fn closed_at_start(fd: usize) -> bool {
    CLOSED
        .get(fd)
        .is_some_and(|closed| closed.load(Ordering::Relaxed))
}

/// The script prints `EXHAUSTED` for an uncaught `MemoryError`.
pub const EXHAUSTED: &str =
    "validate_contract: the check itself failed and decided nothing: MemoryError: \n";

/// What [`refused`] does after a failed write of the record's line.
#[derive(Clone, Copy)]
enum Unwritten {
    /// The script's interpreter writes the line through `sys.stderr` and exits 120 with text it
    /// cannot flush.
    Unflushed,
    /// The script writes the line with one `os.write`, suppresses its `OSError` and exits with
    /// the record's status.
    Lost,
    /// The script's `report` raises the `OSError` of the write. The script then writes this
    /// text, the error's class and a line feed on descriptor 2 with one `os.write`, suppresses
    /// its `OSError` and exits with the record's status.
    Reported(&'static str),
}

/// `unwritten_for` selects the write-failure policy for descriptor 2 by exit status `code`.
/// Status 1 is the interpreter's exit for an uncaught exception, whose traceback it writes
/// through `sys.stderr`. For every other exit status, the script writes the line with `warn`.
fn unwritten_for(code: u8) -> Unwritten {
    if code == 1 {
        Unwritten::Unflushed
    } else {
        Unwritten::Lost
    }
}

/// The record an arming call installs for [`refused`].
struct Armed {
    /// `None` selects the descriptor as the script's `print(file=sys.stderr)` does: descriptor 2,
    /// descriptor 1 where the process started without descriptor 2, and none where it started
    /// without both.
    descriptor: Option<libc::c_int>,
    line: &'static str,
    code: libc::c_int,
    /// The directory descriptor and the name of a file [`refused`] unlinks ahead of the line.
    /// The descriptor is a duplicate that [`prepare_removing`] made and that stays open for the
    /// rest of the process.
    created: Option<(libc::c_int, &'static CStr)>,
    /// Holds while the removal of `created` is owed: [`settle`] and the first [`refused`] that
    /// reads the record clear it, so the record gives one unlink attempt at most.
    owed: AtomicBool,
    unwritten: Unwritten,
}

/// `ARMED` points to the most recently installed [`Armed`] record, or is null while no tool has
/// armed the allocator.
static ARMED: AtomicPtr<Armed> = AtomicPtr::new(std::ptr::null_mut());

thread_local! {
    /// The number of [`fallible`] calls the thread is inside.
    static EXEMPT: Cell<usize> = const { Cell::new(0) };
    /// The number of [`unyielding`] calls the thread is inside.
    static KEEPING: Cell<usize> = const { Cell::new(0) };
}

/// The record of the first [`arm`] call, which `arm` stores without asking the allocator.
static FIRST: OnceLock<Armed> = OnceLock::new();

/// `arm` makes each [`Refusing`] allocator of the process end the process at a failed allocation
/// outside [`fallible`], after attempting to write `line` to the selected descriptor, if one
/// exists. The first arming call sets the line; later `arm` calls preserve the installed record.
/// `arm` allocates nothing.
pub fn arm(line: &'static str) {
    let armed = FIRST.get_or_init(|| Armed {
        descriptor: None,
        line,
        code: 2,
        created: None,
        owed: AtomicBool::new(false),
        unwritten: Unwritten::Unflushed,
    });
    let _ = ARMED.compare_exchange(
        std::ptr::null_mut(),
        std::ptr::from_ref(armed).cast_mut(),
        Ordering::AcqRel,
        Ordering::Acquire,
    );
}

/// `arm_on` makes each [`Refusing`] allocator of the process end the process at a failed
/// allocation outside [`fallible`], after attempting to write `line` on `descriptor`. The exit
/// status is `code` for complete or empty output. A failed write ends as the script ends for a
/// line of that status. With a `code` of 1, [`refused`] writes until the line is complete and
/// exits 120 if `write` returns zero or reports an error other than `EINTR`. With any other
/// `code`, [`refused`] calls `writev` once, retries `EINTR` and exits with `code` whatever the
/// call returns. Each call replaces the installed record, so a tool arms once for
/// each stage of its run with the line and the status the script gives a `MemoryError` raised in
/// that stage. Each call leaks one record, which a failed allocation on another thread may still
/// read.
pub fn arm_on(descriptor: libc::c_int, line: &'static str, code: u8) {
    let armed = Box::new(Armed {
        descriptor: Some(descriptor),
        line,
        code: libc::c_int::from(code),
        created: None,
        owed: AtomicBool::new(false),
        unwritten: unwritten_for(code),
    });
    ARMED.store(Box::into_raw(armed), Ordering::Release);
}

/// `arm_reported` is [`arm_on`] for a verdict line on descriptor 1, which the script writes
/// with `report`. [`refused`] writes until `line` is complete. If `write` returns zero or
/// reports an error other than `EINTR`, [`refused`] calls `writev` once on descriptor 2 with
/// `cannot`, the class Python 3 gives an `OSError` of that error number and a line feed,
/// retries `EINTR` and exits with `code` whatever the call returns. A zero return counts as
/// error number 0, whose class is `OSError`. `cannot` is the head of the script's line,
/// `<row>: cannot report the verdict: `.
pub fn arm_reported(line: &'static str, code: u8, cannot: &'static str) {
    let armed = Box::new(Armed {
        descriptor: Some(libc::STDOUT_FILENO),
        line,
        code: libc::c_int::from(code),
        created: None,
        owed: AtomicBool::new(false),
        unwritten: Unwritten::Reported(cannot),
    });
    ARMED.store(Box::into_raw(armed), Ordering::Release);
}

/// A record that [`prepare_removing`] built and leaked and that [`Prepared::commit`] installs.
#[derive(Clone, Copy)]
pub struct Prepared(*mut Armed);

/// `prepare_removing` builds the record of [`arm_on`] with a file the allocator unlinks ahead of
/// the line: `name` in the directory `folder` holds, as the script removes a receipt it created
/// when the verdict cannot be reported. The caller installs the returned record with
/// [`Prepared::commit`]. The record holds a close-on-exec
/// duplicate of `folder`, which stays open for the rest of the process, so a refusal that read
/// the record unlinks in that directory whatever the caller does with `folder` afterwards. A
/// tool prepares the record ahead of the file's creation and commits it once the file exists.
///
/// # Errors
///
/// `prepare_removing` returns the I/O error if duplicating `folder` fails.
pub fn prepare_removing(
    descriptor: libc::c_int,
    line: &'static str,
    code: u8,
    folder: BorrowedFd<'_>,
    name: &'static CStr,
) -> std::io::Result<Prepared> {
    let kept = folder.try_clone_to_owned()?.into_raw_fd();
    let armed = Box::new(Armed {
        descriptor: Some(descriptor),
        line,
        code: libc::c_int::from(code),
        created: Some((kept, name)),
        owed: AtomicBool::new(true),
        unwritten: unwritten_for(code),
    });
    Ok(Prepared(Box::into_raw(armed)))
}

impl Prepared {
    /// `commit` replaces the installed record with the prepared record. It allocates nothing,
    /// so a tool commits right behind the file's creation with no allocation between them.
    pub fn commit(self) {
        ARMED.store(self.0, Ordering::Release);
    }
}

/// `settle` ends the removal the installed record owes and keeps its line, descriptor and
/// status. A later refusal using that record skips `unlinkat` and follows the record's output
/// policy. A tool calls `settle` once the tool reports the verdict or removes the file.
/// `settle` allocates nothing. An unlink that a refusal on another thread already claimed still
/// runs, in the directory the record's own descriptor holds.
pub fn settle() {
    let armed = ARMED.load(Ordering::Acquire);
    if !armed.is_null() {
        // SAFETY: a non-null `ARMED` points to a record in the static `FIRST` or to one leaked
        // from a `Box`, valid for the rest of the process; the flag is atomic.
        unsafe { &*armed }.owed.store(false, Ordering::Release);
    }
}

/// `disarm` clears the installed record, so a failed allocation goes back to its caller as
/// before the first arming call.
pub fn disarm() {
    ARMED.store(std::ptr::null_mut(), Ordering::Release);
}

/// `fallible` runs `work` with the calling thread exempt from the armed ending: an allocation
/// that fails inside `work` returns null to its caller, so a reservation through `try_reserve`
/// gives its error to the code that asked. An allocation that fails in infallible code inside
/// `work` ends the process through the allocation error handler. Calls nest.
pub fn fallible<T>(work: impl FnOnce() -> T) -> T {
    /// `Leave` releases one exemption level when `work` returns or unwinds.
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            let _ = EXEMPT.try_with(|depth| depth.set(depth.get().saturating_sub(1)));
        }
    }
    EXEMPT.with(|depth| depth.set(depth.get().saturating_add(1)));
    let _leave = Leave;
    work()
}

/// `unyielding` runs `work` inside [`fallible`] and keeps the decision reserve of [`reserve`]
/// on the calling thread. When the inner allocator refuses an allocation inside `work`,
/// [`Refusing`] returns null after one attempt, preserves the reserve's mapping and leaves the
/// flag read by [`short`] unchanged. Calls nest.
pub fn unyielding<T>(work: impl FnOnce() -> T) -> T {
    /// `Leave` releases one level when `work` returns or unwinds.
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            let _ = KEEPING.try_with(|depth| depth.set(depth.get().saturating_sub(1)));
        }
    }
    KEEPING.with(|depth| depth.set(depth.get().saturating_add(1)));
    let _leave = Leave;
    fallible(work)
}

/// `whole` writes `rest` on `fd` until it is complete and retries `EINTR`.
///
/// # Errors
///
/// `whole` returns the error number of a failed `write`, and 0 if `write` returns zero.
fn whole(fd: libc::c_int, mut rest: &[u8]) -> Result<(), libc::c_int> {
    while !rest.is_empty() {
        // SAFETY: `rest` is an initialized slice that outlives the call, and the count is its
        // length.
        let wrote = unsafe { libc::write(fd, rest.as_ptr().cast(), rest.len()) };
        match usize::try_from(wrote) {
            Ok(0) => return Err(0),
            Ok(wrote) => rest = &rest[wrote.min(rest.len())..],
            Err(_) => {
                let number = std::io::Error::last_os_error().raw_os_error();
                if number != Some(libc::EINTR) {
                    return Err(number.unwrap_or(0));
                }
            }
        }
    }
    Ok(())
}

/// `once` submits the three slices of `parts` in one `writev` on `fd`, matching the script's
/// single `os.write` call. `once` retries after `EINTR` and returns after any other result,
/// including a partial write.
fn once(fd: libc::c_int, parts: [&[u8]; 3]) {
    let vectors = parts.map(|part| libc::iovec {
        iov_base: part.as_ptr().cast_mut().cast(),
        iov_len: part.len(),
    });
    loop {
        // SAFETY: the three vectors name initialized slices that outlive the call, and
        // `writev` reads them and writes none.
        let wrote = unsafe { libc::writev(fd, vectors.as_ptr(), 3) };
        if wrote >= 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return;
        }
    }
}

/// `refused` returns if the allocator is unarmed or the calling thread is inside [`fallible`].
/// Armed by [`arm`], it writes the line where the script's `print(file=sys.stderr)`
/// writes: on descriptor 2, on descriptor 1 where the process started without descriptor 2, and
/// nowhere where it started without both. Armed by [`arm_on`], [`arm_reported`] or a committed
/// [`Prepared`], it writes the line on that record's descriptor. For a committed record whose
/// removal is still owed it first claims the removal and attempts one `unlinkat` of the
/// record's name in the record's directory, whose result changes nothing. It then ends the
/// process with the arming's status, 2 for [`arm`], after completing or skipping output. On
/// write failure, `refused` exits with status 120 for [`arm`], and for [`arm_on`] or a
/// committed [`Prepared`] with status 1. For [`arm_reported`], `refused` retries only on
/// `EINTR` when it calls `writev` on descriptor 2 with the report of the failure, and keeps
/// the status. For [`Unwritten::Lost`], `refused` calls `writev`, retries only on `EINTR`, and
/// keeps the status.
fn refused() {
    let armed = ARMED.load(Ordering::Acquire);
    if armed.is_null() || EXEMPT.try_with(Cell::get).is_ok_and(|depth| depth > 0) {
        return;
    }
    // SAFETY: a non-null `ARMED` points to the record `arm` initialized in the static `FIRST` or
    // to a record that `arm_on`, `arm_reported` or `prepare_removing` leaked from a `Box`, so it
    // stays valid for the rest of the process, and its one changing field is atomic.
    let armed = unsafe { &*armed };
    if let Some((folder, name)) = armed.created
        && armed.owed.swap(false, Ordering::AcqRel)
    {
        // SAFETY: `name` is a NUL-terminated string that lives for the process, `folder` is the
        // record's own duplicate, which stays open, and `unlinkat` reads the name and takes
        // two integers.
        unsafe { libc::unlinkat(folder, name.as_ptr(), 0) };
    }
    let stream = match armed.descriptor {
        Some(descriptor) => Some(descriptor),
        None => [libc::STDERR_FILENO, libc::STDOUT_FILENO]
            .into_iter()
            .find(|fd| !closed_at_start(usize::try_from(*fd).unwrap_or(usize::MAX))),
    };
    let mut code = armed.code;
    let line = armed.line.as_bytes();
    if let Some(fd) = stream
        && !line.is_empty()
    {
        match armed.unwritten {
            Unwritten::Unflushed => {
                if whole(fd, line).is_err() {
                    code = 120;
                }
            }
            Unwritten::Lost => once(fd, [line, b"", b""]),
            Unwritten::Reported(cannot) => {
                if let Err(number) = whole(fd, line) {
                    let class = crate::python_errors::os_error_class(number);
                    let parts = [cannot.as_bytes(), class.as_bytes(), b"\n"];
                    once(libc::STDERR_FILENO, parts);
                }
            }
        }
    }
    // SAFETY: `_exit` takes an integer and does not return.
    unsafe { libc::_exit(code) }
}

/// [`reserve`] maps the judges' byte limit for reading one judge source.
const ROOM: usize = 1 << 22;

/// `RESERVED` points to the mapping [`reserve`] holds, or is null.
static RESERVED: AtomicPtr<libc::c_void> = AtomicPtr::new(std::ptr::null_mut());

/// `SHORT` records an allocation refusal that released the decision reserve.
static SHORT: AtomicBool = AtomicBool::new(false);

/// `reserve` maps [`ROOM`] bytes for a stage whose refused allocation the tool reports with a
/// result it must allocate for, as a judge files the receipt of a judge fault. At the first
/// refused allocation on a thread outside [`unyielding`] while the mapping stands, the allocator
/// unmaps it, records the refusal for [`short`] and retries the allocation once. If the retry
/// fails, an armed allocator ends the process according to the installed record and an
/// unarmed allocator returns null. If the mapping fails, the decision proceeds.
/// `reserve` first unmaps a mapping an earlier call left and allocates nothing from the heap.
pub fn reserve() {
    released();
    // SAFETY: an anonymous private mapping with no address hint reads no memory of the caller.
    let room = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            ROOM,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    let mapped = room != libc::MAP_FAILED;
    if mapped {
        RESERVED.store(room, Ordering::Release);
    }
    SHORT.store(false, Ordering::Release);
}

/// `released` unmaps the mapping of [`reserve`] and returns `true`, or returns `false` where
/// none stands. The swap gives the mapping to one caller.
fn released() -> bool {
    let room = RESERVED.swap(std::ptr::null_mut(), Ordering::AcqRel);
    if room.is_null() {
        return false;
    }
    // SAFETY: `room` is the whole mapping of `ROOM` bytes that `reserve` made, the swap gave
    // it to this caller alone, and no code reads or writes the mapping.
    unsafe { libc::munmap(room, ROOM) };
    true
}

/// `short` unmaps the mapping of [`reserve`] if it still stands and returns `true` if the
/// refusal flag records an allocation that released the mapping. `short` clears the flag
/// and allocates nothing.
pub fn short() -> bool {
    released();
    SHORT.swap(false, Ordering::AcqRel)
}

/// `yielded` releases the decision reserve once and records the refusal. A fallible
/// caller receives the second refusal as an allocation error. On a thread inside
/// [`unyielding`], `yielded` preserves the reserve's mapping and the refusal flag and returns
/// `false`.
fn yielded() -> bool {
    if KEEPING.try_with(Cell::get).is_ok_and(|depth| depth > 0) || !released() {
        return false;
    }
    SHORT.store(true, Ordering::Release);
    true
}

/// `yielded_to_stack` releases the decision reserve when the soft `RLIMIT_AS` limit is finite
/// or `getrlimit` fails, and records the release for [`short`]. The decision reserve and stack
/// growth share the soft `RLIMIT_AS` budget. A soft limit of `RLIM_INFINITY` preserves the
/// reserve.
///
/// After the reserve is released, [`yielded`] returns `false`, and the allocator passes
/// each null allocation result to [`refused`]. A judge that reads `true` from [`short`]
/// replaces its decision's verdict, a decode diagnostic included, with a judge fault. Both
/// effects fail closed: the stage ends as [`refused`] ends it or with a judge fault, which
/// reads `INVALID`.
pub fn yielded_to_stack() {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which names `limit` for the
    // length of the call.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_AS, &raw mut limit) } == 0;
    let unlimited = read && limit.rlim_cur == libc::RLIM_INFINITY;
    if !unlimited && released() {
        SHORT.store(true, Ordering::Release);
    }
}

/// `Refusing` passes each call to the allocator it holds and returns that allocator's result. At
/// a null result of `alloc`, `alloc_zeroed` or `realloc`, if [`yielded`] returns `true`,
/// `Refusing` passes the call to the inner allocator once more. A null result that remains
/// goes to [`refused`], which ends the
/// process once a tool has called [`arm`], [`arm_on`] or [`arm_reported`], as the script ends at a `MemoryError`,
/// and returns on a thread inside [`fallible`]. The binary registers a `Refusing` over the system
/// allocator.
pub struct Refusing<A>(pub A);

// SAFETY: every method passes its arguments to the inner allocator unchanged and returns the inner
// allocator's result, so the contract a caller must keep and the blocks a caller gets are the
// inner allocator's. The wrapper retries with the same arguments only if the result is null
// and `yielded()` returns `true`; a null `realloc` leaves its block valid for the retry.
// `yielded` allocates nothing and does not unwind: it reads the thread's `KEEPING`, a
// thread-local `Cell` with a constant initializer and no destructor, swaps one
// atomic pointer and calls `munmap` on the mapping `reserve` made. `refused`
// allocates nothing and does not unwind. `refused` returns
// immediately if `ARMED` is null or the thread's `EXEMPT`, a thread-local `Cell` with a constant
// initializer and no destructor, counts a call of `fallible`. Otherwise, it reads the leaked
// record, claims an owed removal with one atomic swap and calls `unlinkat` for it, selects the
// first descriptor open at startup from 2 and 1 when the record's
// `descriptor` is `None`, and calls `write` or `writev` before `_exit` only if the line is
// nonempty and a descriptor is available. `os_error_class` matches an integer against constants.
unsafe impl<A: GlobalAlloc> GlobalAlloc for Refusing<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut block = unsafe { self.0.alloc(layout) };
        if block.is_null() && yielded() {
            block = unsafe { self.0.alloc(layout) };
        }
        if block.is_null() {
            refused();
        }
        block
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let mut block = unsafe { self.0.alloc_zeroed(layout) };
        if block.is_null() && yielded() {
            block = unsafe { self.0.alloc_zeroed(layout) };
        }
        if block.is_null() {
            refused();
        }
        block
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let mut grown = unsafe { self.0.realloc(block, layout, size) };
        if grown.is_null() && yielded() {
            grown = unsafe { self.0.realloc(block, layout, size) };
        }
        if grown.is_null() {
            refused();
        }
        grown
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { self.0.dealloc(block, layout) }
    }
}

/// `terminal` asks the terminal on descriptor 1 for its window size and gives its columns, or
/// `None` where the descriptor is no terminal.
fn terminal() -> Option<u16> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `TIOCGWINSZ` writes one `winsize` through the pointer, which names `size` for the
    // length of the call.
    let answered = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &raw mut size) };
    (answered == 0).then_some(size.ws_col)
}

/// `block_size` gives the block size the status of descriptor 1 names, and 8,192 where the
/// status call fails or names a size of 1 or less, as Python sizes the buffer of `sys.stdout`.
fn block_size() -> usize {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `fstat` writes one `libc::stat` behind the pointer, which points to storage of this
    // frame.
    if unsafe { libc::fstat(libc::STDOUT_FILENO, status.as_mut_ptr()) } != 0 {
        return crate::chaos_contract::streams::CHUNK;
    }
    // SAFETY: `fstat` returned 0, so it wrote the whole structure.
    let size = unsafe { status.assume_init() }.st_blksize;
    usize::try_from(size)
        .ok()
        .filter(|size| *size > 1)
        .unwrap_or(crate::chaos_contract::streams::CHUNK)
}

/// `unstarted` gives the text a root writes on standard error for `unknown`. For a codeset with
/// [`Unknown::startup`], the second member is [`Unknown::EXIT`], the root's exit status even if
/// the write fails. For any other codeset it is `None`.
fn unstarted(tool: &str, holder: &str, unknown: &Unknown) -> (String, Option<u8>) {
    match unknown.startup() {
        Some(lines) => (lines, Some(Unknown::EXIT)),
        None => {
            let codeset = &unknown.0;
            let line =
                format!("{tool}: the {holder} holds no codec for the locale's codeset {codeset}\n");
            (line, None)
        }
    }
}

/// `codec_at_start` reads the codec of the locale the environment names, for the root of `tool`
/// to pass to `locale::set`.
///
/// # Errors
///
/// `codec_at_start` returns the exit status of the root for a codeset `of_environment` has no
/// codec for. For a codeset with [`Unknown::startup`], `codec_at_start` writes the startup text
/// to standard error and returns [`Unknown::EXIT`] (1) even if the write fails, matching the
/// interpreter. For any other codeset it writes
/// `<tool>: the <holder> holds no codec for the locale's codeset <name>` on standard error and
/// returns 2, or 120 if `emit` returns an error.
pub fn codec_at_start(tool: &str, holder: &str) -> Result<Option<Codec>, u8> {
    use std::os::fd::AsFd as _;

    use crate::stream::emit;

    let unknown = match of_environment() {
        Ok(codec) => return Ok(codec),
        Err(unknown) => unknown,
    };
    let (text, fixed) = unstarted(tool, holder, &unknown);
    let written = emit(std::io::stderr().as_fd(), &text);
    Err(fixed.unwrap_or_else(|| written.map_or(120, |()| 2)))
}

/// `run` arms the allocator and catches SIGXFSZ. Where SIGXFSZ cannot be caught, `run` writes
/// one line on standard error and returns 2, or 120 if `emit` returns an error. `run` then
/// calls [`codec_at_start`] and returns its exit status for a codeset without a codec, as the
/// script's interpreter ends before the script starts. Where [`closed_at_start`] holds for descriptor 0, `run` marks the
/// null device the runtime opened there close-on-exec, so a Git child starts without the
/// descriptor, as under the script; where the mark fails, `run` ends as for SIGXFSZ.
pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd as _;

    use crate::chaos_contract::streams::Streams;
    use crate::stream::{Unbuffered, catch_file_size_signal, emit};

    arm(EXHAUSTED);
    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    match codec_at_start(NAME, "validator") {
        Ok(Some(codec)) => crate::chaos_contract::locale::set(codec),
        Ok(None) => {}
        Err(exit) => return exit,
    }
    // SAFETY: `fcntl` with `F_SETFD` takes a descriptor number and a flag and reads no memory of
    // the caller.
    if closed_at_start(0)
        && unsafe { libc::fcntl(libc::STDIN_FILENO, libc::F_SETFD, libc::FD_CLOEXEC) } != 0
    {
        let error = io::Error::last_os_error();
        let line = format!("{NAME}: descriptor 0 cannot be marked close-on-exec: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let mut out = Unbuffered(stdout.as_fd());
    let mut err = Unbuffered(stderr.as_fd());
    // SAFETY: `isatty` takes a descriptor number and reads no memory of the caller.
    let lines = unsafe { libc::isatty(libc::STDOUT_FILENO) } == 1;
    let streams = Streams {
        out: (!closed_at_start(1)).then_some(&mut out as &mut dyn io::Write),
        err: (!closed_at_start(2)).then_some(&mut err as &mut dyn io::Write),
        block: block_size(),
        lines,
    };
    crate::chaos_contract::entry::run_with(NAME, args, &environ, terminal(), streams)
}

#[cfg(test)]
#[path = "../chaos_contract/tool_root_tests.rs"]
mod tests;
