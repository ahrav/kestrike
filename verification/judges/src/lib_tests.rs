use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

use super::*;

pub struct Scratch(PathBuf);

impl Scratch {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn fresh() -> Scratch {
    use std::os::unix::fs::DirBuilderExt;
    static TAKEN: AtomicU32 = AtomicU32::new(0);
    let base = std::env::var_os("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    let taken = TAKEN.fetch_add(1, Ordering::SeqCst);
    let nanos = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    let dir = base.join(format!(
        "kestrike-judges-case.{}.{taken}.{nanos:x}",
        std::process::id()
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("a fresh scratch directory");
    Scratch(dir)
}

/// Counts the bytes each thread requests while [`allocated`] measures it.
struct Counting;

thread_local! {
    static COUNTED: Cell<Option<usize>> = const { Cell::new(None) };
}

fn count(bytes: usize) {
    let _ = COUNTED.try_with(|counted| {
        if let Some(sum) = counted.get() {
            counted.set(Some(sum.saturating_add(bytes)));
        }
    });
}

// SAFETY: each method forwards its operands to `System` unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller's contract for `alloc` is the contract of `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System` with `layout`, as the caller guarantees.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller's contract for `alloc_zeroed` is that of `System::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size);
        // SAFETY: the caller's contract for `realloc` is the contract of `System::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

pub fn allocated<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let outer = COUNTED.with(|counted| counted.replace(Some(0)));
    let result = work();
    let bytes = COUNTED.with(|counted| counted.get()).unwrap_or(0);
    COUNTED.with(|counted| counted.set(outer.map(|sum| sum.saturating_add(bytes))));
    (result, bytes)
}

#[test]
fn the_installed_handler_unblocks_and_records_the_judges_interrupt_and_termination() {
    // SAFETY: `sigset_t` admits an all-zero bit pattern.
    let mut stops: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: `stops` is a live, writable `sigset_t`; the case blocks the two signals on its own
    // thread, as an inherited mask would.
    let blocked = unsafe {
        libc::sigemptyset(&mut stops) == 0
            && libc::sigaddset(&mut stops, libc::SIGINT) == 0
            && libc::sigaddset(&mut stops, libc::SIGTERM) == 0
            && libc::pthread_sigmask(libc::SIG_BLOCK, &stops, std::ptr::null_mut()) == 0
    };
    assert!(blocked);
    install().expect("the handler installs");
    // SAFETY: an all-zero `sigaction` is a valid value for `sigaction` to fill.
    let mut held: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: a null new action makes `sigaction` only read SIGXFSZ's disposition into `held`.
    assert_eq!(
        unsafe { libc::sigaction(libc::SIGXFSZ, std::ptr::null(), &mut held) },
        0
    );
    assert_eq!(held.sa_sigaction, libc::SIG_IGN);
    for signal in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: `raise` takes a signal number; the handler `install` set records it.
        assert_eq!(unsafe { libc::raise(signal) }, 0);
        assert_eq!(STOP.load(Ordering::SeqCst), signal);
        STOP.store(0, Ordering::SeqCst);
    }
}

#[test]
fn each_outcome_exits_with_the_contracts_code() {
    let codes = [
        (Outcome::Credited, 0, "credited"),
        (Outcome::Mismatch, 1, "mismatch"),
        (Outcome::ToolFailure, 2, "tool-failure"),
        (Outcome::Incomplete, 3, "incomplete"),
    ];
    for (outcome, code, name) in codes {
        assert_eq!((outcome.code(), outcome.name()), (code, name));
    }
}

#[test]
fn the_count_of_a_measured_thread_holds_what_it_allocated() {
    let (kept, bytes) = allocated(|| vec![0u8; 1 << 20]);
    assert_eq!(kept.len(), 1 << 20);
    assert!(bytes >= 1 << 20, "{bytes}");
    let (_, bytes) = allocated(|| 7);
    assert_eq!(bytes, 0);
}

#[test]
fn a_nested_measurement_adds_its_bytes_to_the_enclosing_one() {
    let ((inner, kept), outer) = allocated(|| {
        let first = vec![0u8; 4096];
        let (second, inner) = allocated(|| vec![0u8; 8192]);
        (inner, (first, second))
    });
    drop(kept);
    assert!(inner >= 8192, "{inner}");
    assert!(outer >= 4096 + 8192, "{outer}");
}
