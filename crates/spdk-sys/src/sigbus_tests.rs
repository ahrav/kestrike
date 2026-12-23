//! For a fault outside every mapped BAR, SPDK's SIGBUS handler invokes the SIGBUS action in
//! effect before SPDK's constructor ran.
//!
//! The crate links SPDK's `sigbus_handler.o` whole, so the constructor of that object installs
//! SPDK's SIGBUS handler in every process that links the crate. A Rust case runs this test binary
//! as a child that takes a SIGBUS outside every mapped BAR: a read of a mapped page behind its
//! file's end, or a signal that the child sends itself. The child must end by SIGBUS under
//! the default action, and in the program's own handler where the program set one ahead of the
//! constructor. A child still running at [`BOUND`] fails its case.

use std::ffi::{CStr, OsStr, c_char, c_int, c_long, c_ulong, c_void};
use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus, Stdio};
use std::string::String;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use std::vec::Vec;

const SIGBUS: c_int = 7;
const SA_SIGINFO: c_int = 4;
const PROT_READ: c_int = 1;
const MAP_SHARED: c_int = 1;
const MAP_PRIVATE_FIXED_ANONYMOUS: c_int = 0x32;
const PR_SET_DUMPABLE: c_int = 4;
const STANDARD_ERROR: c_int = 2;
const PAGE: usize = 4096;

/// The layout of glibc's `struct sigaction` on 64-bit Linux.
#[repr(C)]
struct Action {
    handler: extern "C" fn(c_int, *const usize, *const c_void),
    mask: [u64; 16],
    flags: c_int,
    restorer: usize,
}

type MapBar = extern "C" fn(*mut c_void, u32, *mut *mut c_void, *mut u64, *mut u64) -> c_int;
type UnmapBar = extern "C" fn(*mut c_void, u32, *mut c_void) -> c_int;

unsafe extern "C" {
    fn mmap(
        address: *mut c_void,
        length: usize,
        protection: c_int,
        flags: c_int,
        descriptor: c_int,
        offset: i64,
    ) -> *mut c_void;
    fn signal(number: c_int, handler: usize) -> usize;
    fn sigaction(number: c_int, action: *const Action, old: *mut Action) -> c_int;
    fn getenv(name: *const c_char) -> *const c_char;
    fn write(descriptor: c_int, bytes: *const c_void, count: usize) -> isize;
    fn prctl(option: c_int, ...) -> c_int;
    fn raise(number: c_int) -> c_int;
    fn getpid() -> c_int;
    fn syscall(number: c_long, ...) -> c_long;
    fn _exit(status: c_int) -> !;
    fn spdk_pci_device_map_bar(
        device: *mut c_void,
        bar: u32,
        mapped: *mut *mut c_void,
        physical: *mut u64,
        size: *mut u64,
    ) -> c_int;
    fn spdk_pci_device_unmap_bar(device: *mut c_void, bar: u32, address: *mut c_void) -> c_int;
    fn spdk_pci_register_error_handler(
        handler: extern "C" fn(*const c_void, *mut c_void),
        context: *mut c_void,
    ) -> c_int;
}

const CHILD: &str = "sigbus_tests::a_sigbus_child_reads_a_mapped_page_behind_its_file_s_end";
const BAR_CHILD: &str = "sigbus_tests::a_sigbus_child_faults_outside_and_then_inside_a_mapped_bar";
const SENT_CHILD: &str = "sigbus_tests::a_sigbus_child_sends_itself_the_signal";
/// `QUEUED` names the environment variable whose value is the `si_code` of a SIGBUS that the
/// BAR child queues for its own thread in place of its read outside the BAR.
const QUEUED: &str = "SPDK_SYS_SIGBUS_QUEUED";
const SIG_IGN: usize = 1;
#[cfg(target_arch = "aarch64")]
const SYS_GETTID_AND_QUEUE: (c_long, c_long) = (178, 240);
#[cfg(target_arch = "x86_64")]
const SYS_GETTID_AND_QUEUE: (c_long, c_long) = (186, 297);
/// `MAPPED` names the environment variable whose value supplies the child's empty-file path.
const MAPPED: &str = "SPDK_SYS_SIGBUS_MAPPED";
/// Setting `EARLY` makes `early` install a SIGBUS handler before SPDK's constructor runs.
const EARLY: &CStr = c"SPDK_SYS_SIGBUS_EARLY";
const TAKEN: &str = "the program's SIGBUS handler took the fault\n";
const TAKEN_STATUS: c_int = 86;
pub(crate) const BOUND: Duration = Duration::from_secs(10);
/// `PROBE_MODE` names the environment variable that selects the probe's case.
const PROBE_MODE: &str = "SPDK_SYS_SIGBUS_PROBE";
const PROBE_REPAIRED: &str = "read 0: the error handler repaired 1\n";

static OUTSIDE: AtomicUsize = AtomicUsize::new(0);
static INSIDE: AtomicUsize = AtomicUsize::new(0);
static REPAIRED: AtomicUsize = AtomicUsize::new(0);
static REMOVED: AtomicUsize = AtomicUsize::new(0);

/// The section priority makes `early` run before SPDK's default-priority `device_set_signal`
/// constructor.
#[used]
#[unsafe(link_section = ".init_array.00101")]
static AHEAD_OF_THE_CONSTRUCTORS: extern "C" fn() = early;

extern "C" fn early() {
    // SAFETY: `EARLY` is a NUL-terminated string, and this binary changes its environment in
    // no thread.
    let value = unsafe { getenv(EARLY.as_ptr()) };
    if value.is_null() {
        return;
    }
    // SAFETY: `getenv` returned a NUL-terminated string of the environment.
    let mode = unsafe { CStr::from_ptr(value) }.to_bytes();
    if mode == b"repair" {
        let action = Action {
            handler: repaired,
            mask: [0; 16],
            flags: SA_SIGINFO,
            restorer: 0,
        };
        // SAFETY: `action` matches the layout `sigaction` expects, and `repaired` has the
        // three-argument signature required by `SA_SIGINFO`.
        unsafe { sigaction(SIGBUS, &raw const action, std::ptr::null_mut()) };
    } else if mode == b"ignore" {
        // SAFETY: `SIG_IGN` is the value that `signal` takes for the ignoring action.
        unsafe { signal(SIGBUS, SIG_IGN) };
    } else {
        let handler: extern "C" fn(c_int) = taken;
        // SAFETY: `taken` has the handler signature `signal` expects and calls async-signal-safe
        // functions alone.
        unsafe { signal(SIGBUS, handler as usize) };
    }
}

extern "C" fn taken(_signal: c_int) {
    // SAFETY: `write` reads the bytes of a static string, and `write` and `_exit` are
    // async-signal-safe.
    unsafe {
        write(STANDARD_ERROR, TAKEN.as_ptr().cast(), TAKEN.len());
        _exit(TAKEN_STATUS)
    }
}

fn repair(page: usize) {
    // SAFETY: `page` is the address of a page that this test mapped, and the fixed mapping
    // replaces that page alone.
    unsafe {
        mmap(
            page as *mut c_void,
            PAGE,
            PROT_READ,
            MAP_PRIVATE_FIXED_ANONYMOUS,
            -1,
            0,
        )
    };
}

extern "C" fn repaired(_signal: c_int, information: *const usize, _context: *const c_void) {
    // SAFETY: on 64-bit Linux the third word of the kernel's `siginfo_t` holds the address of
    // a fault.
    let address = unsafe { information.add(2).read() };
    if address == OUTSIDE.load(Ordering::Relaxed) {
        REPAIRED.fetch_add(1, Ordering::Relaxed);
        repair(address);
    } else if address == INSIDE.load(Ordering::Relaxed) {
        repair(address);
    }
}

extern "C" fn removed(address: *const c_void, _context: *mut c_void) {
    if address as usize == INSIDE.load(Ordering::Relaxed) {
        REMOVED.fetch_add(1, Ordering::Relaxed);
        repair(address as usize);
    }
}

extern "C" fn map_bar(
    _device: *mut c_void,
    _bar: u32,
    mapped: *mut *mut c_void,
    physical: *mut u64,
    size: *mut u64,
) -> c_int {
    // SAFETY: The `spdk_pci_device_map_bar` caller supplies writable output slots for
    // `mapped`, `physical`, and `size`.
    unsafe {
        mapped.write(INSIDE.load(Ordering::Relaxed) as *mut c_void);
        physical.write(0);
        size.write(PAGE as u64);
    }
    0
}

extern "C" fn unmap_bar(_device: *mut c_void, _bar: u32, _address: *mut c_void) -> c_int {
    0
}

/// The SIGBUS tests skip their faulting reads when `MAPPED` is unset.
fn mapped_file() -> Option<File> {
    let file = File::open(std::env::var_os(MAPPED)?).unwrap();
    assert_eq!(
        file.metadata().unwrap().len(),
        0,
        "the mapped file is empty"
    );
    // SAFETY: `PR_SET_DUMPABLE` expects an integer argument; `0` disables core dumps for the
    // child.
    assert_eq!(unsafe { prctl(PR_SET_DUMPABLE, c_ulong::from(0u8)) }, 0);
    Some(file)
}

fn page_behind_the_end(file: &File) -> usize {
    // SAFETY: the kernel chooses the address of the shared read-only mapping, so it overlaps
    // no mapping of the process.
    let page = unsafe {
        mmap(
            std::ptr::null_mut(),
            PAGE,
            PROT_READ,
            MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    assert_ne!(
        page as isize,
        -1,
        "mapping the file: {}",
        std::io::Error::last_os_error()
    );
    page as usize
}

fn read(page: usize) -> u8 {
    // SAFETY: The read targets a readable mapped page beyond the empty file's end, so the
    // kernel raises SIGBUS.
    unsafe { (page as *const u8).read_volatile() }
}

#[test]
fn a_sigbus_child_reads_a_mapped_page_behind_its_file_s_end() {
    let Some(file) = mapped_file() else {
        return;
    };
    let byte = read(page_behind_the_end(&file));
    std::println!("the read behind the file's end returned {byte}");
}

#[test]
fn a_sigbus_child_faults_outside_and_then_inside_a_mapped_bar() {
    let Some(file) = mapped_file() else {
        return;
    };
    let (outside, inside) = (page_behind_the_end(&file), page_behind_the_end(&file));
    OUTSIDE.store(outside, Ordering::Relaxed);
    INSIDE.store(inside, Ordering::Relaxed);
    let first = match std::env::var(QUEUED) {
        Ok(code) => {
            let mut information = [0 as c_int; 32];
            information[0] = SIGBUS;
            information[2] = code.parse().unwrap();
            let (gettid, queue) = SYS_GETTID_AND_QUEUE;
            // SAFETY: `information` has the size of the kernel's `siginfo_t` and outlives the
            // call, which queues the signal for the calling thread.
            let rc = unsafe {
                let thread = syscall(gettid);
                syscall(queue, getpid(), thread, SIGBUS, information.as_ptr())
            };
            assert_eq!(rc, 0, "queueing the signal");
            0
        }
        Err(_) => read(outside),
    };
    // The test models the 64-bit Linux `spdk_pci_device` layout with `map_bar` at word offset 6
    // and `unmap_bar` at word offset 7.
    let mut device = [0usize; 15];
    device[6] = map_bar as MapBar as usize;
    device[7] = unmap_bar as UnmapBar as usize;
    let device = device.as_mut_ptr().cast::<c_void>();
    let (mut mapped, mut physical, mut size) = (std::ptr::null_mut(), 0u64, 0u64);
    // SAFETY: `device` supplies the `map_bar` callback. `mapped`, `physical`, and `size` remain
    // writable throughout the call.
    let rc = unsafe {
        spdk_pci_device_map_bar(device, 0, &raw mut mapped, &raw mut physical, &raw mut size)
    };
    assert_eq!((rc, mapped as usize, size), (0, inside, PAGE as u64));
    // SAFETY: `removed` matches the PCI error handler signature and accepts a null context
    // pointer.
    let registered = unsafe { spdk_pci_register_error_handler(removed, std::ptr::null_mut()) };
    assert_eq!(registered, 0);
    let second = read(inside);
    // SAFETY: `device` supplies the `unmap_bar` callback, and `mapped` is the address that
    // `spdk_pci_device_map_bar` returned for it.
    assert_eq!(unsafe { spdk_pci_device_unmap_bar(device, 0, mapped) }, 0);
    std::println!(
        "read {first} and {second}: the program's handler repaired {} and the error handler {}",
        REPAIRED.load(Ordering::Relaxed),
        REMOVED.load(Ordering::Relaxed)
    );
}

#[test]
fn a_sigbus_child_sends_itself_the_signal() {
    if mapped_file().is_none() {
        return;
    }
    // SAFETY: `raise` sends the calling thread one signal.
    let rc = unsafe { raise(SIGBUS) };
    std::println!("raise returned {rc}");
}

struct Ended {
    status: ExitStatus,
    stdout: String,
    stderr: String,
}

fn drained<R: Read + Send + 'static>(mut stream: R) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stream.read_to_end(&mut text);
        text
    })
}

pub(crate) fn waited(command: &mut Command) -> (Option<ExitStatus>, String, String) {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let out = drained(child.stdout.take().unwrap());
    let err = drained(child.stderr.take().unwrap());
    let began = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if began.elapsed() >= BOUND {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = String::from_utf8_lossy(&out.join().unwrap()).into_owned();
    let stderr = String::from_utf8_lossy(&err.join().unwrap()).into_owned();
    (status, stdout, stderr)
}

fn ended(case: &str, waited: (Option<ExitStatus>, String, String)) -> Ended {
    let (status, stdout, stderr) = waited;
    let Some(status) = status else {
        std::panic!(
            "{case}: the child still ran at {BOUND:?}, so a SIGBUS handler returned to a \
             faulting read:\n{stdout}\n{stderr}"
        );
    };
    Ended {
        status,
        stdout,
        stderr,
    }
}

fn faulted(case: &str, child: &str, early: Option<&str>, queued: Option<&str>) -> Ended {
    let dir = crate::generators_tests::scratch(case);
    let mapped = dir.join("mapped");
    File::create_new(&mapped).unwrap();
    let name = OsStr::new(EARLY.to_str().unwrap());
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", child, "--test-threads=1", "--nocapture"])
        .env(MAPPED, &mapped)
        .env_remove(name)
        .env_remove(QUEUED);
    if let Some(early) = early {
        command.env(name, early);
    }
    if let Some(queued) = queued {
        command.env(QUEUED, queued);
    }
    let waited = waited(&mut command);
    std::fs::remove_file(&mapped).unwrap();
    std::fs::remove_dir(&dir).unwrap();
    ended(case, waited)
}

fn probed(case: &str, mode: Option<&str>) -> Ended {
    let dir = crate::generators_tests::scratch(case);
    let files = [
        "sigbus_probe.c",
        "sigbus_probe.o",
        "sigbus_probe",
        "stub.rs",
        "mapped",
    ]
    .map(|name| dir.join(name));
    let [source, object, binary, _, mapped] = &files;
    std::fs::write(source, PROBE).unwrap();
    let compiled = Command::new("cc")
        .args(["-c", "-fPIC", "-o"])
        .args([object, source])
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "compiling the probe: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    crate::registry_tests::link(&dir, "sigbus_probe.o", binary, None, None);
    File::create_new(mapped).unwrap();
    let mut command = Command::new(binary);
    command.arg(mapped).env_remove(PROBE_MODE);
    if let Some(mode) = mode {
        command.env(PROBE_MODE, mode);
    }
    let waited = waited(&mut command);
    for file in &files {
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_dir(&dir).unwrap();
    ended(case, waited)
}

#[test]
fn a_read_behind_a_mapped_file_s_end_ends_the_process_by_sigbus() {
    let ended = faulted("sigbus-default", CHILD, None, None);
    assert_eq!(
        (ended.status.signal(), ended.status.code()),
        (Some(SIGBUS), None),
        "the child ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
}

#[test]
fn a_sigbus_that_the_process_sends_itself_ends_it_by_sigbus() {
    let ended = faulted("sigbus-sent", SENT_CHILD, None, None);
    assert_eq!(
        (ended.status.signal(), ended.status.code()),
        (Some(SIGBUS), None),
        "the child ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
}

#[test]
fn a_handler_the_program_set_ahead_of_the_constructor_takes_the_fault() {
    let ended = faulted("sigbus-early", CHILD, Some("exit"), None);
    assert_eq!(
        ended.status.code(),
        Some(TAKEN_STATUS),
        "the child ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
    assert!(
        ended.stderr.contains(TAKEN),
        "the program's handler wrote its line:\n{}",
        ended.stderr
    );
}

#[test]
fn an_ignored_kernel_signal_with_no_address_ends_the_process_by_sigbus() {
    let ended = faulted("sigbus-kernel", BAR_CHILD, Some("ignore"), Some("128"));
    assert_eq!(
        (ended.status.signal(), ended.status.code()),
        (Some(SIGBUS), None),
        "the child ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
}

#[test]
fn an_ignored_advisory_memory_error_leaves_a_fault_inside_a_mapped_bar_to_spdk_s_handlers() {
    let ended = faulted("sigbus-advisory", BAR_CHILD, Some("ignore"), Some("5"));
    assert!(
        ended.status.success(),
        "the child ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
    let counted = "read 0 and 0: the program's handler repaired 0 and the error handler 1\n";
    assert!(
        ended.stdout.contains(counted),
        "the error handler took the fault inside the BAR:\n{}\n{}",
        ended.stdout,
        ended.stderr
    );
}

#[test]
fn an_ignored_fault_ends_the_process_by_sigbus() {
    let ended = faulted("sigbus-ignored-fault", CHILD, Some("ignore"), None);
    assert_eq!(
        (ended.status.signal(), ended.status.code()),
        (Some(SIGBUS), None),
        "the child ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
}

#[test]
fn an_ignored_sigbus_that_the_process_sends_itself_is_dropped() {
    let ended = faulted("sigbus-ignored-sent", SENT_CHILD, Some("ignore"), None);
    assert!(
        ended.status.success() && ended.stdout.contains("raise returned 0\n"),
        "the child ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
}

#[test]
fn a_program_handler_that_returns_leaves_a_fault_inside_a_mapped_bar_to_spdk_s_handlers() {
    let ended = faulted("sigbus-bar", BAR_CHILD, Some("repair"), None);
    assert!(
        ended.status.success(),
        "the child ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
    let counted = "read 0 and 0: the program's handler repaired 1 and the error handler 1\n";
    assert!(
        ended.stdout.contains(counted),
        "each handler took its own fault once:\n{}\n{}",
        ended.stdout,
        ended.stderr
    );
}

/// `PROBE` maps the page behind its file's end as a BAR, registers an error handler and reads the
/// page. [`PROBE_MODE`] selects one change to that run. `unread` refuses each `rt_sigaction` call
/// with a null action, from a constructor that runs before SPDK's. `refused` refuses every
/// `rt_sigaction` call and reads the page outside the BAR ranges. `rollback` fails the allocation
/// of the first map and maps the BAR again inside that map's unmap callback. `exit` reads the page
/// from a destructor that runs after the default-priority destructors.
const PROBE: &str = r#"#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <unistd.h>

typedef void (*error_handler)(const void *address, void *context);
int spdk_pci_device_map_bar(void *device, uint32_t bar, void **mapped, uint64_t *physical,
			    uint64_t *size);
int spdk_pci_register_error_handler(error_handler handler, void *context);
void *__libc_calloc(size_t count, size_t size);
void __libc_free(void *pointer);

static void *device[15];
static volatile char *page;
static void *record;
static volatile int repaired;
static int refuse, registering, released, remap, remapped = -1;

static void stop(const char *what)
{
	fprintf(stderr, "the probe stopped: %s\n", what);
	_exit(99);
}

void *calloc(size_t count, size_t size)
{
	void *made;

	if (refuse) {
		refuse = 0;
		errno = ENOMEM;
		return NULL;
	}
	made = __libc_calloc(count, size);
	if (registering) {
		record = made;
	}
	return made;
}

void free(void *pointer)
{
	if (pointer != NULL && pointer == record) {
		released = 1;
		return;
	}
	__libc_free(pointer);
}

static int map_bar(void *dev, uint32_t bar, void **mapped, uint64_t *physical, uint64_t *size)
{
	(void)dev;
	(void)bar;
	*mapped = (void *)page;
	*physical = 0;
	*size = 4096;
	return 0;
}

static int unmap_bar(void *dev, uint32_t bar, void *address)
{
	void *mapped;
	uint64_t physical, size;

	(void)address;
	if (remap) {
		remap = 0;
		remapped = spdk_pci_device_map_bar(dev, bar, &mapped, &physical, &size);
	}
	return 0;
}

static void repair(const void *address, void *context)
{
	(void)context;
	if (address == page) {
		repaired++;
		mmap((void *)page, 4096, PROT_READ, MAP_PRIVATE | MAP_FIXED | MAP_ANONYMOUS, -1, 0);
	}
}

static int filtered(int reads_alone)
{
	struct sock_filter every[] = {
		BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
		BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_rt_sigaction, 0, 1),
		BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EPERM),
		BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
	};
	struct sock_filter reads[] = {
		BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
		BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_rt_sigaction, 0, 5),
		BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, args[1])),
		BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, 0, 0, 3),
		BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, args[1]) + 4),
		BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, 0, 0, 1),
		BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EPERM),
		BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
	};
	struct sock_fprog program = {
		.len = reads_alone ? sizeof(reads) / sizeof(reads[0]) : sizeof(every) / sizeof(every[0]),
		.filter = reads_alone ? reads : every,
	};

	return prctl(PR_SET_NO_NEW_PRIVS, 1L, 0L, 0L, 0L) == 0 &&
	       prctl(PR_SET_SECCOMP, (long)SECCOMP_MODE_FILTER, &program) == 0;
}

static int mode(const char *name)
{
	const char *value = getenv("SPDK_SYS_SIGBUS_PROBE");

	return value != NULL && strcmp(value, name) == 0;
}

static int read_refused(void)
{
	struct sigaction standing;

	return sigaction(SIGBUS, NULL, &standing) != 0 && errno == EPERM;
}

__attribute__((constructor(101))) static void ahead_of_the_load(void)
{
	if (mode("unread") && !filtered(1)) {
		stop("the filter ahead of the load");
	}
}

__attribute__((destructor(101))) static void behind_the_destructors(void)
{
	int byte;

	if (!mode("exit")) {
		return;
	}
	if (released) {
		stop("the library freed the error handler ahead of this destructor");
	}
	byte = page[0];
	printf("read %d behind the destructors: the error handler repaired %d\n", byte, repaired);
	fflush(stdout);
	_exit(0);
}

int main(int argc, char **argv)
{
	void *mapped = NULL;
	uint64_t physical, size;
	int byte, fd, rc;

	if (argc != 2 || prctl(PR_SET_DUMPABLE, 0L, 0L, 0L, 0L) != 0) {
		stop("its file argument or the dumpable flag");
	}
	fd = open(argv[1], O_RDONLY);
	page = mmap(NULL, 4096, PROT_READ, MAP_SHARED, fd, 0);
	if (fd < 0 || page == MAP_FAILED) {
		stop("the mapping of its file");
	}
	device[6] = (void *)map_bar;
	device[7] = (void *)unmap_bar;
	if (mode("refused")) {
		if (!filtered(0) || !read_refused()) {
			stop("the filter behind the load");
		}
		byte = page[0];
		printf("read %d under the filter\n", byte);
		return 0;
	}
	if (mode("unread") && !read_refused()) {
		stop("a read of the action under the filter");
	}
	if (mode("rollback")) {
		refuse = 1;
		remap = 1;
		rc = spdk_pci_device_map_bar(device, 0, &mapped, &physical, &size);
		if (rc != -ENOMEM || refuse || remap || remapped != 0) {
			stop("the refused map or the map inside its rollback");
		}
	} else if (spdk_pci_device_map_bar(device, 0, &mapped, &physical, &size) != 0 ||
		   mapped != page) {
		stop("the map of the bar");
	}
	registering = 1;
	rc = spdk_pci_register_error_handler(repair, NULL);
	registering = 0;
	if (rc != 0 || record == NULL) {
		stop("the registration of the error handler");
	}
	if (mode("exit")) {
		return 0;
	}
	byte = page[0];
	printf("read %d: the error handler repaired %d\n", byte, repaired);
	return 0;
}
"#;

#[test]
fn the_probe_s_fault_inside_its_mapped_bar_reaches_the_error_handler() {
    let ended = probed("sigbus-probe", None);
    assert!(
        ended.status.success() && ended.stdout == PROBE_REPAIRED,
        "the probe ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
}

#[test]
fn a_constructor_that_cannot_read_the_standing_action_installs_no_handler() {
    let ended = probed("sigbus-unread", Some("unread"));
    assert_eq!(
        (
            ended.status.signal(),
            ended.status.code(),
            ended.stdout.as_str()
        ),
        (Some(SIGBUS), None, ""),
        "the probe ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
}

#[test]
fn a_fault_that_can_set_no_default_action_exits_with_status_135() {
    let ended = probed("sigbus-refused", Some("refused"));
    assert_eq!(
        (
            ended.status.signal(),
            ended.status.code(),
            ended.stdout.as_str()
        ),
        (None, Some(128 + SIGBUS), ""),
        "the probe ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
}

#[test]
fn a_map_whose_range_is_not_recorded_keeps_the_range_of_a_map_made_inside_its_rollback() {
    let ended = probed("sigbus-rollback", Some("rollback"));
    assert!(
        ended.status.success() && ended.stdout == PROBE_REPAIRED,
        "the probe ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
}

#[test]
fn a_fault_inside_a_mapped_bar_behind_the_destructors_reaches_the_error_handler() {
    let ended = probed("sigbus-exit", Some("exit"));
    let counted = "read 0 behind the destructors: the error handler repaired 1\n";
    assert!(
        ended.status.success() && ended.stdout == counted,
        "the probe ended {:?}:\n{}\n{}",
        ended.status,
        ended.stdout,
        ended.stderr
    );
}
