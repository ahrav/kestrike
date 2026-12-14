#![cfg(target_os = "linux")]

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::ffi::OsStr;
use std::fs::File;
use std::io::Read as _;
use std::os::fd::{AsFd as _, AsRawFd as _, FromRawFd as _, OwnedFd};

use super::super::core::evidence_support::Run;
use super::super::core::judge::Stage;
use super::{alone, arm, columns_on};
use crate::heap::limited;
use crate::tools::chaos_validate_contract::{Refusing, disarm, fallible};

/// `terminal_of` opens a pseudoterminal and sets its window to `columns` columns; it gives the
/// controlling end and the terminal's end.
fn terminal_of(columns: u16) -> (OwnedFd, OwnedFd) {
    let (mut controller, mut terminal) = (-1, -1);
    let size = libc::winsize {
        ws_row: 24,
        ws_col: columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `openpty` writes one descriptor through each of the first two pointers, which name
    // live integers; the name and the settings are null, and `size` is live for the call.
    let opened = unsafe {
        libc::openpty(
            &raw mut controller,
            &raw mut terminal,
            std::ptr::null_mut(),
            std::ptr::null(),
            &raw const size,
        )
    };
    assert_eq!(opened, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `openpty` returned 0, so both descriptors are open and this call alone owns them.
    unsafe {
        (
            OwnedFd::from_raw_fd(controller),
            OwnedFd::from_raw_fd(terminal),
        )
    }
}

#[test]
fn the_columns_are_the_window_s_on_a_terminal_and_none_on_another_descriptor() {
    for columns in [40, 0, 120] {
        let (_controller, terminal) = terminal_of(columns);
        assert_eq!(columns_on(terminal.as_fd()), Some(columns));
    }
    let file = File::open("/dev/null").expect("the null device opens");
    assert_eq!(columns_on(file.as_fd()), None);
    let (read, _write) = std::io::pipe().expect("a pipe");
    assert!(read.as_raw_fd() >= 0);
    assert_eq!(columns_on(read.as_fd()), None);
}

/// `Registered` forwards `GlobalAlloc` calls to the test executable's registered allocator,
/// `heap::Counting`, which returns null for a request above the thread's limit.
struct Registered;

// SAFETY: each method passes its arguments to the function of `std::alloc` of the same name, whose
// contract is that of the registered allocator.
unsafe impl GlobalAlloc for Registered {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { std::alloc::alloc(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { std::alloc::dealloc(block, layout) }
    }
}

/// `Armed` selects the child's allocator behavior after the child redirects descriptors 1 and 2.
#[derive(Clone, Copy, Debug)]
enum Armed {
    /// The child arms a fault on `descriptor` that ends with `exit`, then allocates.
    Through { descriptor: libc::c_int, exit: u8 },
    /// The child arms a fault on descriptor 1 with exit 2, then allocates inside [`fallible`].
    Exempt,
    /// The child arms a fault on descriptor 1 with exit 2, then calls [`disarm`] before
    /// allocating.
    Disarmed,
    /// The child arms `Stage::Fault` on descriptor 1 with exit 2, arms `Stage::Receipt` with
    /// [`CANNOT`] on descriptor 2 with exit 2, then arms `Stage::Created` and allocates.
    Removing,
    /// The child follows `Removing` through `Stage::Receipt`, then allocates.
    Prepared,
    /// The child follows `Removing`, then arms `Stage::Settled` ahead of allocating.
    Settled,
    /// The child follows `Removing`, then closes its descriptor of the receipt's directory
    /// ahead of allocating.
    Closed,
}

const LINE: &str = "i-one: invalid: judge fault: MemoryError: \n";

const CANNOT: &str = "i-one: cannot report the verdict: MemoryError\n";

/// `ended` forks under a limit of 256 bytes. The child puts `out` on descriptor 1 and `err` on
/// descriptor 2, arms the allocator as `armed` says and asks a [`Refusing`] for a page. `ended`
/// returns the child's exit code: `Fault.exit` on armed refusal, 97 where the child's
/// setup failed and 98 where the allocator returned null to its caller.
fn ended(out: &File, err: &File, armed: Armed, folder: &File) -> Option<i32> {
    let heap = Refusing(Registered);
    let page = Layout::from_size_align(4096, 8).expect("a layout");
    let (out, err) = (out.as_raw_fd(), err.as_raw_fd());
    // SAFETY: After `dup2`, the child allocates each stage's line before calling `arm`. `arm`
    // allocates one record for each stage with a line and copies the receipt name for the
    // receipt's stage. Each
    // allocation fits the 256-byte limit. The allocator handles the page's request on the
    // refusal path before it reaches the system allocator, and the child ends in `_exit`.
    let child = limited(256, || unsafe {
        let child = libc::fork();
        if child == 0 {
            if libc::dup2(out, 1) != 1 || libc::dup2(err, 2) != 2 {
                libc::_exit(97);
            }
            let (descriptor, exit) = match armed {
                Armed::Through { descriptor, exit } => (descriptor, exit),
                _ => (libc::STDOUT_FILENO, 2),
            };
            let prepared = Cell::new(None);
            arm(
                Stage::Fault {
                    descriptor,
                    line: LINE.to_owned(),
                    exit,
                    cannot: None,
                },
                &prepared,
            );
            let receipt = matches!(
                armed,
                Armed::Removing | Armed::Prepared | Armed::Settled | Armed::Closed
            );
            if receipt {
                arm(
                    Stage::Receipt {
                        descriptor: libc::STDERR_FILENO,
                        line: CANNOT.to_owned(),
                        exit: 2,
                        folder: folder.as_fd(),
                        name: OsStr::new("receipt.json"),
                    },
                    &prepared,
                );
            }
            if receipt && !matches!(armed, Armed::Prepared) {
                arm(Stage::Created, &prepared);
            }
            if matches!(armed, Armed::Settled) {
                arm(Stage::Settled, &prepared);
            }
            if matches!(armed, Armed::Closed) {
                libc::close(folder.as_raw_fd());
            }
            let got = match armed {
                Armed::Exempt => fallible(|| heap.alloc(page)),
                Armed::Disarmed => {
                    disarm();
                    heap.alloc(page)
                }
                _ => heap.alloc(page),
            };
            libc::_exit(if std::hint::black_box(got).is_null() {
                98
            } else {
                99
            });
        }
        child
    });
    assert!(child > 0, "the fork");
    let mut status = 0;
    loop {
        // SAFETY: `waitpid` writes one integer behind the pointer, which points to `status`.
        let waited = unsafe { libc::waitpid(child, &raw mut status, 0) };
        if waited == child {
            break;
        }
        let error = std::io::Error::last_os_error();
        assert_eq!(error.raw_os_error(), Some(libc::EINTR), "the wait: {error}");
    }
    libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status))
}

/// `streams` makes a scratch directory with a receipt in it and two files for the child's
/// standard output and standard error.
fn streams() -> (Run, File, File, File) {
    let run = Run::new("r-one");
    run.write("receipt.json", b"{}\n");
    let make = |name: &str| {
        let mut made = File::options();
        made.read(true).write(true).create_new(true);
        made.open(run.directory().join(name))
            .expect("a stream's file")
    };
    let (out, err) = (make("stdout"), make("stderr"));
    let folder = File::open(run.directory()).expect("the scratch opens");
    (run, out, err, folder)
}

fn read(run: &Run, name: &str) -> String {
    let mut text = String::new();
    let mut file = File::open(run.directory().join(name)).expect("a stream's file opens");
    file.read_to_string(&mut text).expect("a stream reads");
    text
}

/// Under Python 3.9.25 and an address space limit, `chaos/judges/core/validity.py` printed
/// `<row>: invalid: judge fault: MemoryError: ` on standard output and exited 2 for a
/// `MemoryError` raised from the ledger's read to the decision, and ended with a traceback on
/// standard error and exit 1 for one raised while it hashed its sources at the start.
#[test]
fn an_armed_judge_ends_a_refused_allocation_with_the_stage_s_line_and_exit() {
    for (descriptor, exit, name, other) in [(1, 2, "stdout", "stderr"), (2, 1, "stderr", "stdout")]
    {
        let (run, out, err, folder) = streams();
        let armed = Armed::Through { descriptor, exit };
        assert_eq!(ended(&out, &err, armed, &folder), Some(i32::from(exit)));
        assert_eq!(read(&run, name), LINE, "{name}");
        assert_eq!(read(&run, other), "", "{name}");
        assert!(run.directory().join("receipt.json").is_file());
    }
}

#[test]
fn a_fallible_reservation_and_a_disarmed_judge_get_the_null_back() {
    for armed in [Armed::Exempt, Armed::Disarmed] {
        let (run, out, err, folder) = streams();
        assert_eq!(ended(&out, &err, armed, &folder), Some(98), "{armed:?}");
        assert_eq!(read(&run, "stdout"), "", "{armed:?}");
        assert_eq!(read(&run, "stderr"), "", "{armed:?}");
    }
}

/// Under Python 3.9.25, `chaos/judges/core/validity.py` whose report raised `MemoryError`
/// after it created the receipt removed that receipt, wrote
/// `<row>: cannot report the verdict: MemoryError` on standard error and exited 2. The allocator
/// removes the receipt through its own descriptor of the directory, so a caller that closed its
/// descriptor gets the same result.
#[test]
fn an_armed_judge_removes_the_receipt_it_created_ahead_of_its_line() {
    for armed in [Armed::Removing, Armed::Closed] {
        let (run, out, err, folder) = streams();
        assert_eq!(ended(&out, &err, armed, &folder), Some(2), "{armed:?}");
        assert_eq!(read(&run, "stderr"), CANNOT, "{armed:?}");
        assert_eq!(read(&run, "stdout"), "", "{armed:?}");
        assert!(!run.directory().join("receipt.json").exists(), "{armed:?}");
    }
}

/// Under Python 3.9.25, `chaos/judges/core/validity.py` keeps a receipt it has written once it
/// has printed the verdict line, and removes only a receipt that its own exclusive creation
/// made. On refusal at `Armed::Settled`, the allocator writes `CANNOT` to stderr and keeps the
/// receipt. At `Armed::Prepared`, it writes `LINE` to stdout and keeps the existing
/// `receipt.json`.
#[test]
fn an_armed_judge_keeps_a_reported_receipt_and_a_file_it_did_not_create() {
    let (run, out, err, folder) = streams();
    assert_eq!(ended(&out, &err, Armed::Settled, &folder), Some(2));
    assert_eq!(read(&run, "stderr"), CANNOT);
    assert!(run.directory().join("receipt.json").is_file());
    let (run, out, err, folder) = streams();
    assert_eq!(ended(&out, &err, Armed::Prepared, &folder), Some(2));
    assert_eq!(read(&run, "stdout"), LINE);
    assert_eq!(read(&run, "stderr"), "");
    assert!(run.directory().join("receipt.json").is_file());
}

/// The test harness runs each case on a thread beside its main thread, so the process holds
/// more than one thread and `localized` leaves its locale as it stands.
#[test]
fn a_process_with_more_than_one_thread_is_not_alone() {
    assert!(!alone());
}
