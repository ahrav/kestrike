//! The cases run [`Refusing`] over the process's registered allocator, which in this test
//! executable is `heap::Counting`: under `heap::limited` it returns null for a request above the
//! thread's limit before it reaches the system allocator.

use std::alloc::{GlobalAlloc, Layout};
use std::io::Read as _;

use super::{EXHAUSTED, Refusing, arm};
use crate::heap::limited;

/// `Registered` forwards `GlobalAlloc` calls to the test executable's registered allocator.
struct Registered;

// SAFETY: each method passes its arguments to the function of `std::alloc` of the same name, whose
// contract is that of the registered allocator.
unsafe impl GlobalAlloc for Registered {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { std::alloc::alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        unsafe { std::alloc::alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        unsafe { std::alloc::realloc(block, layout, size) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { std::alloc::dealloc(block, layout) }
    }
}

fn page() -> Layout {
    Layout::from_size_align(4096, 8).expect("a layout")
}

/// The armed case calls [`arm`] only in a forked child, so the parent stays unarmed. Each result
/// passes through `black_box`, so the optimizer keeps the call it comes from.
#[test]
fn an_unarmed_allocator_gives_its_caller_the_null_of_each_entry_point() {
    use std::hint::black_box;

    let heap = Refusing(Registered);
    let small = Layout::from_size_align(16, 8).expect("a layout");
    // SAFETY: each layout has a nonzero size. A block reaches `realloc` and `dealloc` only where
    // its pointer is non-null, and is released once under the layout it was last granted with.
    let nulls = limited(64, || unsafe {
        let block = black_box(heap.alloc(small));
        let whole = black_box(heap.alloc(black_box(page())));
        let zeroed = black_box(heap.alloc_zeroed(black_box(page())));
        let grown =
            (!block.is_null()).then(|| black_box(heap.realloc(block, small, black_box(4096))));
        let nulls = [
            block.is_null(),
            whole.is_null(),
            zeroed.is_null(),
            grown.is_some_and(|grown| grown.is_null()),
        ];
        for extra in [whole, zeroed] {
            if !extra.is_null() {
                heap.dealloc(extra, page());
            }
        }
        match grown {
            Some(grown) if !grown.is_null() => heap.dealloc(grown, page()),
            Some(_) => heap.dealloc(block, small),
            None => {}
        }
        nulls
    });
    assert_eq!(nulls, [false, true, true, true]);
    // SAFETY: `page()` has nonzero size. `heap` releases a non-null `block` exactly once with the
    // same layout.
    let granted = unsafe {
        let block = black_box(heap.alloc(black_box(page())));
        if !block.is_null() {
            heap.dealloc(block, page());
        }
        !block.is_null()
    };
    assert!(granted, "the same request is granted with the limit lifted");
}

#[derive(Clone, Copy, Debug)]
enum Entry {
    Alloc,
    Zeroed,
    Realloc,
}

/// `ended` forks under a limit of 64 bytes. The child puts `sink` on descriptor `on`, marks each
/// descriptor of `closed` as closed at the start, arms the allocator and asks a [`Refusing`] for
/// a page through `entry`. `ended` gives the child's exit status: 2 or 120 from the armed
/// allocator, 97 where the child's setup failed, 98 or 99 where the allocator returned.
fn ended(
    sink: &impl std::os::fd::AsRawFd,
    on: libc::c_int,
    closed: &[usize],
    entry: Entry,
) -> Option<i32> {
    let heap = Refusing(Registered);
    let small = Layout::from_size_align(16, 8).expect("a layout");
    let sink = sink.as_raw_fd();
    // SAFETY: If `heap.alloc(small)` returns a non-null pointer, the parent releases the block
    // exactly once with its original layout.
    // The child of the fork calls `dup2`, atomic stores, `arm` (one `OnceLock` store of a
    // constant), the allocator, which handles the over-limit request on the armed refusal path
    // before it reaches the system allocator, and `_exit`. Each is safe in the child of a process
    // with other threads.
    let child = limited(64, || unsafe {
        let block = heap.alloc(small);
        let child = libc::fork();
        if child == 0 {
            if block.is_null() || libc::dup2(sink, on) != on {
                libc::_exit(97);
            }
            for fd in closed {
                super::CLOSED[*fd].store(true, std::sync::atomic::Ordering::Relaxed);
            }
            arm(EXHAUSTED);
            let got = match entry {
                Entry::Alloc => heap.alloc(page()),
                Entry::Zeroed => heap.alloc_zeroed(page()),
                Entry::Realloc => heap.realloc(block, small, 4096),
            };
            libc::_exit(if std::hint::black_box(got).is_null() {
                98
            } else {
                99
            });
        }
        if !block.is_null() {
            heap.dealloc(block, small);
        }
        child
    });
    assert!(child > 0, "the fork");
    exit_of(child)
}

/// `exit_of` waits for `child` and gives its exit status, or `None` where a signal ended it.
fn exit_of(child: libc::pid_t) -> Option<i32> {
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

fn read(mut reader: std::io::PipeReader) -> String {
    let mut line = String::new();
    reader.read_to_string(&mut line).expect("the line is read");
    line
}

/// Under a limit of address space the frozen script ends with [`EXHAUSTED`] on standard error and
/// the exit status 2 (Python 3.9.25, a ledger of 120 MiB under 150,000 and 300,000 KiB).
#[test]
fn an_armed_allocator_ends_the_process_with_the_script_s_line_at_a_null() {
    for entry in [Entry::Alloc, Entry::Zeroed, Entry::Realloc] {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        assert_eq!(
            ended(&writer, libc::STDERR_FILENO, &[], entry),
            Some(2),
            "{entry:?}"
        );
        drop(writer);
        assert_eq!(read(reader), EXHAUSTED, "{entry:?}");
    }
    assert_eq!(
        EXHAUSTED,
        "validate_contract: the check itself failed and decided nothing: MemoryError: \n"
    );
}

/// The script's `print(file=sys.stderr)` writes on standard output where `sys.stderr` is `None`
/// and nowhere where both streams are.
#[test]
fn an_armed_allocator_writes_where_the_script_s_print_does_for_a_closed_stream() {
    let (reader, writer) = std::io::pipe().expect("a pipe");
    assert_eq!(
        ended(&writer, libc::STDOUT_FILENO, &[2], Entry::Alloc),
        Some(2)
    );
    drop(writer);
    assert_eq!(read(reader), EXHAUSTED);
    let (reader, writer) = std::io::pipe().expect("a pipe");
    assert_eq!(
        ended(&writer, libc::STDOUT_FILENO, &[1, 2], Entry::Alloc),
        Some(2)
    );
    drop(writer);
    assert_eq!(read(reader), "");
}

#[cfg(target_os = "linux")]
#[test]
fn an_armed_allocator_whose_line_cannot_be_written_ends_120() {
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens");
    assert_eq!(
        ended(&full, libc::STDERR_FILENO, &[], Entry::Alloc),
        Some(120)
    );
}

/// `judged` forks under a limit of 256 bytes. The child puts `out` on descriptor 1 and `err` on
/// descriptor 2, calls `arming`, and asks a [`Refusing`] for a page. `judged` gives the child's
/// exit status: the armed ending's, 97 if either `dup2` fails, 98 if the allocator returns
/// null, or 99 if it returns a non-null pointer.
#[cfg(target_os = "linux")]
fn judged(
    out: &impl std::os::fd::AsRawFd,
    err: &impl std::os::fd::AsRawFd,
    arming: impl Fn(),
) -> Option<i32> {
    let heap = Refusing(Registered);
    let (out, err) = (out.as_raw_fd(), err.as_raw_fd());
    // SAFETY: the child of the fork calls `dup2`, `arming`, the allocator, which handles the
    // over-limit request on the armed refusal path before it reaches the system allocator, and
    // `_exit`. The page's layout has a nonzero size.
    let child = limited(256, || unsafe {
        let child = libc::fork();
        if child == 0 {
            if libc::dup2(out, 1) != 1 || libc::dup2(err, 2) != 2 {
                libc::_exit(97);
            }
            arming();
            let got = heap.alloc(page());
            libc::_exit(if std::hint::black_box(got).is_null() {
                98
            } else {
                99
            });
        }
        child
    });
    assert!(child > 0, "the fork");
    exit_of(child)
}

/// `unread` returns once `poll` reports `POLLERR` for `writer`, the state of a pipe whose every
/// reading end is closed. A child that another test thread forked holds a copy of the reading
/// end until its `execve`. `unread` panics after ten seconds without that report.
#[cfg(target_os = "linux")]
fn unread(writer: &std::fs::File) {
    use std::os::fd::AsRawFd as _;

    let begun = std::time::Instant::now();
    loop {
        let mut state = libc::pollfd {
            fd: writer.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: `state` is one initialized `pollfd` that outlives the call, and the count is 1.
        let polled = unsafe { libc::poll(&raw mut state, 1, 10) };
        if polled >= 0 && state.revents & libc::POLLERR != 0 {
            return;
        }
        let waited = begun.elapsed();
        assert!(waited.as_secs() < 10, "the pipe keeps a reader");
    }
}

#[cfg(target_os = "linux")]
fn unwritable() -> [(&'static str, std::fs::File); 2] {
    let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);
    let broken = std::fs::File::from(std::os::fd::OwnedFd::from(writer));
    unread(&broken);
    [("full", full.expect("/dev/full opens")), ("broken", broken)]
}

#[cfg(target_os = "linux")]
fn null() -> std::fs::File {
    let null = std::fs::OpenOptions::new().write(true).open("/dev/null");
    null.expect("the null device opens")
}

#[cfg(target_os = "linux")]
const VERDICT: &str = "i-one: invalid: judge fault: MemoryError: \n";

#[cfg(target_os = "linux")]
const CANNOT: &str = "i-one: cannot report the verdict: ";

/// Under Python 3.9.25 and 102,400 KiB of address space, `chaos/judges/core/validity.py` with
/// `--receipt` and both streams on `/dev/full` removed the receipt it had created and exited
/// 2: it unlinks the receipt and then writes `cannot report the verdict` with `warn`.
#[cfg(target_os = "linux")]
#[test]
fn a_committed_record_whose_line_cannot_be_written_removes_its_file_and_ends_2() {
    use std::os::fd::AsFd as _;

    use crate::chaos_judges::core::evidence_support::Run;

    for (name, sink) in unwritable() {
        let run = Run::new("r-one");
        run.write("receipt.json", b"{}\n");
        let folder = std::fs::File::open(run.directory()).expect("the scratch opens");
        let line = "i-one: cannot report the verdict: MemoryError\n";
        let exit = judged(&null(), &sink, || {
            let folder = folder.as_fd();
            match super::prepare_removing(libc::STDERR_FILENO, line, 2, folder, c"receipt.json") {
                Ok(record) => record.commit(),
                // SAFETY: `_exit` takes an integer and does not return.
                Err(_) => unsafe { libc::_exit(97) },
            }
        });
        assert_eq!(exit, Some(2), "{name}");
        assert!(!run.directory().join("receipt.json").exists(), "{name}");
    }
}

/// Under Python 3.9.25, `chaos/judges/core/validity.py` writes a start line and a
/// `cannot report the verdict` line with `warn`, one `os.write` whose `OSError` it suppresses,
/// and exits 2 with standard error on `/dev/full` or on a pipe with no reader (rows
/// `armed.decision.stdout-full.stderr-full` and `armed.decision.stdout-broken.stderr-broken`
/// of `roots_command_recorded.json`).
#[cfg(target_os = "linux")]
#[test]
fn a_judge_line_of_status_2_that_cannot_be_written_ends_2() {
    for (name, sink) in unwritable() {
        let line = "i-one: cannot report the verdict: MemoryError\n";
        let exit = judged(&null(), &sink, || {
            super::arm_on(libc::STDERR_FILENO, line, 2)
        });
        assert_eq!(exit, Some(2), "{name}");
    }
    let (reader, writer) = std::io::pipe().expect("a pipe");
    let line = "i-one: cannot report the verdict: MemoryError\n";
    let exit = judged(&null(), &writer, || {
        super::arm_on(libc::STDERR_FILENO, line, 2);
    });
    assert_eq!(exit, Some(2));
    drop(writer);
    assert_eq!(read(reader), line);
}

/// Under Python 3.9.25, the interpreter exits 120 where it cannot write the traceback of a
/// `MemoryError` raised in the script's digest pass on standard error, and 1 where it can (rows
/// `armed.digest.stderr-full` and `armed.digest.stderr-broken`).
#[cfg(target_os = "linux")]
#[test]
fn a_judge_line_of_status_1_that_cannot_be_written_ends_120() {
    for (name, sink) in unwritable() {
        let exit = judged(&null(), &sink, || {
            super::arm_on(libc::STDERR_FILENO, "MemoryError\n", 1);
        });
        assert_eq!(exit, Some(120), "{name}");
    }
    let (reader, writer) = std::io::pipe().expect("a pipe");
    let exit = judged(&null(), &writer, || {
        super::arm_on(libc::STDERR_FILENO, "MemoryError\n", 1);
    });
    assert_eq!(exit, Some(1));
    drop(writer);
    assert_eq!(read(reader), "MemoryError\n");
}

/// Under Python 3.9.25, the script whose `report` cannot write the verdict line of a judge
/// fault writes `<row>: cannot report the verdict: OSError` on standard error for `/dev/full`
/// and `BrokenPipeError` for a pipe with no reader, and exits 2 (rows
/// `armed.decision.stdout-full` and `armed.decision.stdout-broken`). With standard error
/// unwritable too it exits 2.
#[cfg(target_os = "linux")]
#[test]
fn a_verdict_line_that_cannot_be_written_is_reported_on_descriptor_2_and_ends_2() {
    let reported = || super::arm_reported(VERDICT, 2, CANNOT);
    for ((name, sink), class) in unwritable().into_iter().zip(["OSError", "BrokenPipeError"]) {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        assert_eq!(judged(&sink, &writer, reported), Some(2), "{name}");
        drop(writer);
        assert_eq!(read(reader), format!("{CANNOT}{class}\n"), "{name}");
        let [(_, other), _] = unwritable();
        assert_eq!(judged(&sink, &other, reported), Some(2), "{name}");
    }
    let (verdict, out) = std::io::pipe().expect("a pipe");
    let (report, err) = std::io::pipe().expect("a pipe");
    assert_eq!(judged(&out, &err, reported), Some(2));
    drop((out, err));
    assert_eq!(read(verdict), VERDICT);
    assert_eq!(read(report), "");
}

/// Under Python 3.9.25 and `LC_ALL=zh_TW.EUC-TW`, the interpreter of each frozen script writes
/// its path configuration and `LookupError: unknown encoding: EUC-TW` on standard error and
/// exits 1 (rows `codec.contract.euc-tw`, `codec.harness.euc-tw` and `codec.probe.euc-tw`).
#[test]
fn a_root_names_a_codeset_in_its_own_line_unless_the_interpreter_ends_at_it() {
    use crate::chaos_contract::locale::Unknown;

    let named = |codeset: &str| {
        super::unstarted("chaos-reach-probe", "probe", &Unknown(codeset.to_owned()))
    };
    let (line, fixed) = named("X-NONE");
    let owed = "chaos-reach-probe: the probe holds no codec for the locale's codeset X-NONE\n";
    assert_eq!((line.as_str(), fixed), (owed, None));
    let (text, fixed) = named("EUC-TW");
    assert!(text.starts_with("Python path configuration:\n"), "{text}");
    let named = "\nLookupError: unknown encoding: EUC-TW\n\nCurrent thread 0x";
    assert!(text.contains(named), "{text}");
    assert!(text.ends_with(" (most recent call first):\n<no Python frame>\n"));
    assert_eq!(fixed, Some(1));
}

/// `mapped` gives the bytes of address space the process holds, the first field of
/// `/proc/self/statm` in pages, read with `open` and `read` into a buffer of the frame.
fn mapped() -> Option<usize> {
    let mut text = [0_u8; 64];
    // SAFETY: the path is a NUL-terminated string, `read` writes at most the buffer's length
    // behind the pointer, and the descriptor is closed once.
    let got = unsafe {
        let fd = libc::open(c"/proc/self/statm".as_ptr(), libc::O_RDONLY);
        if fd < 0 {
            return None;
        }
        let got = libc::read(fd, text.as_mut_ptr().cast(), text.len());
        libc::close(fd);
        got
    };
    let digits = text.get(..usize::try_from(got).ok()?)?;
    let mut pages = 0_usize;
    for digit in digits.iter().take_while(|byte| byte.is_ascii_digit()) {
        pages = pages
            .checked_mul(10)?
            .checked_add(usize::from(digit - b'0'))?;
    }
    // SAFETY: `sysconf` takes an integer and reads no memory of the caller.
    let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?;
    pages.checked_mul(page)
}

/// The child holds the reserve and sets its address space limit one mebibyte above what it
/// holds, so the system refuses a request of three mebibytes until the reserve's four are
/// unmapped. The child exits 0 where the request is granted, `short` reports the refusal once
/// and reports none at its second call.
#[test]
fn a_reserve_gives_its_room_to_the_first_allocation_the_system_refuses() {
    /// `Mapped` asks the system for each block as a mapping of its own.
    struct Mapped;

    // SAFETY: `alloc` gives a new page-aligned mapping of the layout's size or null, and
    // `dealloc` unmaps the mapping `alloc` gave for the same layout.
    unsafe impl GlobalAlloc for Mapped {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let (access, kind) = (
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            );
            // SAFETY: an anonymous private mapping with no address hint reads no memory of
            // the caller.
            let block =
                unsafe { libc::mmap(std::ptr::null_mut(), layout.size(), access, kind, -1, 0) };
            match block == libc::MAP_FAILED {
                true => std::ptr::null_mut(),
                false => block.cast(),
            }
        }

        unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
            // SAFETY: the caller passes a block `alloc` gave with this layout.
            unsafe { libc::munmap(block.cast(), layout.size()) };
        }
    }

    let heap = Refusing(Mapped);
    let large = Layout::from_size_align(3 << 20, 8).expect("a layout");
    // SAFETY: the child of the fork calls `mmap`, `open`, `read`, `close`, `sysconf`,
    // `setrlimit`, `munmap`, atomic stores and `_exit`, each safe in the child of a process
    // with other threads. The layout has a nonzero size, and the child ends without releasing
    // the block.
    let child = unsafe { libc::fork() };
    if child == 0 {
        super::reserve();
        let limit = mapped()
            .and_then(|held| held.checked_add(1 << 20))
            .and_then(|limit| libc::rlim_t::try_from(limit).ok());
        let Some(limit) = limit else {
            // SAFETY: `_exit` takes an integer and does not return.
            unsafe { libc::_exit(97) }
        };
        let limit = libc::rlimit {
            rlim_cur: limit,
            rlim_max: limit,
        };
        // SAFETY: `setrlimit` reads one `rlimit` behind the pointer, which points to `limit`;
        // `alloc` gets a layout of nonzero size; `_exit` takes an integer.
        unsafe {
            if libc::setrlimit(libc::RLIMIT_AS, &raw const limit) != 0 {
                libc::_exit(97);
            }
            let block = std::hint::black_box(heap.alloc(large));
            let code = match (block.is_null(), super::short(), super::short()) {
                (false, true, false) => 0,
                (true, _, _) => 98,
                _ => 99,
            };
            libc::_exit(code);
        }
    }
    assert!(child > 0, "the fork");
    assert_eq!(exit_of(child), Some(0));
}
