//! The cases of [`crate::descriptor`]: a value `pidfd_open` returns is
//! owned only once `/proc` shows it as a process descriptor of its
//! process, and each `/proc` record is read beneath a held root, within a
//! bound and on the process file system. The cases start their children
//! through the supervisor's control child.

use std::cell::RefCell;
use std::ffi::{CString, OsStr};
use std::fs;
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::super::{ExactChild, Outcome, READERS, credited, entered, is_child, report, run};
use super::*;
use crate::descriptor::{
    FDINFO_LIMIT, ROOT_FLAGS, STATUS_LIMIT, adopted, bounded, check_proc, child_of, failed,
    identifies, in_own_namespace, in_proc, kind, names_pid, names_process, of_child, of_process,
    open_descriptor, opened, parented, proc_numbers_caller, proc_root, record, regular, returned,
    seen,
};
use crate::detaches::detaches;
use crate::forget_payload;

fn proc() -> fs::File {
    proc_root().expect("premise: `/proc` is the process file system")
}

fn recorded(root: &fs::File, name: &Path, limit: u64) -> Recorded {
    record(root, name, limit).map(|read| (read.bytes, read.device))
}

const REFUSED: &str = "returned 0, which is refused as a descriptor number";

#[test]
fn only_a_positive_result_reads_as_a_descriptor_number() {
    // SAFETY: `close` takes a descriptor number by value, and -1 names none.
    let failed = unsafe { raw(libc::SYS_close, [-1, 0, 0, 0, 0, 0]) };
    assert_eq!(failed, -1, "premise: a close of -1 fails");
    assert_eq!(
        returned("close", failed).map_err(|error| error.raw_os_error()),
        Err(Some(libc::EBADF)),
        "a negative result does not read as the call's error"
    );
    assert_eq!(
        returned("openat2", 0).map_err(|error| (error.kind(), error.to_string())),
        Err((io::ErrorKind::InvalidData, format!("`openat2` {REFUSED}"))),
    );
    assert_eq!(returned("openat2", 1).ok(), Some(1));
    assert_eq!(returned("openat2", 7).ok(), Some(7));
    let past = libc::c_long::from(RawFd::MAX) + 1;
    assert!(
        returned("openat2", past).is_err(),
        "{past} reads as a number"
    );
}

#[test]
fn only_minus_one_beside_a_kernel_error_number_reads_as_an_os_error() {
    let read = |errno: libc::c_int, result: libc::c_long| {
        // SAFETY: `__errno_location` returns the address of the calling
        // thread's `errno`, which lives as long as the thread.
        unsafe { *libc::__errno_location() = errno };
        returned("pidfd_open", result).map_err(|error| (error.kind(), error.raw_os_error()))
    };
    let undecoded = Err((io::ErrorKind::InvalidData, None));
    let numbered = |errno| Err((io::Error::from_raw_os_error(errno).kind(), Some(errno)));
    let rows = [
        (libc::ESRCH, -5000, undecoded),
        (libc::ESRCH, -4096, undecoded),
        (libc::ESRCH, -2, undecoded),
        (0, -1, undecoded),
        (4096, -1, undecoded),
        (libc::ESRCH, -1, numbered(libc::ESRCH)),
        (4095, -1, numbered(4095)),
    ];
    let given: Vec<_> = rows.iter().map(|row| read(row.0, row.1)).collect();
    let wanted: Vec<_> = rows.iter().map(|row| row.2).collect();
    assert_eq!(given, wanted, "by the rows (`errno`, result): {rows:?}");
}

#[test]
fn a_minus_one_beside_an_errno_that_the_raw_call_left_unwritten_reads_as_no_os_error() {
    let stale = |errno: libc::c_int| {
        // SAFETY: `__errno_location` returns the address of the calling
        // thread's `errno`, which lives as long as the thread.
        unsafe { *libc::__errno_location() = errno };
    };
    stale(libc::ESRCH);
    // SAFETY: `SYS_getpid` ignores all six argument slots.
    let own = unsafe { crate::descriptor::raw(libc::SYS_getpid, [0; 6]) };
    assert_eq!(
        (own > 0, crate::descriptor::decoded(-1)),
        (true, Err(crate::descriptor::UNDECODED)),
        "a -1 beside the `errno` of a call that succeeded beside a stale `ESRCH`"
    );
    stale(libc::ESRCH);
    // SAFETY: `close` takes a descriptor number by value, and -1 names none.
    let failed = unsafe { crate::descriptor::raw(libc::SYS_close, [-1, 0, 0, 0, 0, 0]) };
    assert_eq!(
        (failed, crate::descriptor::decoded(failed)),
        (-1, Err(libc::EBADF)),
        "a call that fails beside a stale `ESRCH`"
    );
}

#[test]
fn a_failed_call_carries_an_os_code_only_beside_its_own_error_number() {
    let read = |errno: libc::c_int, call: &str, result: libc::c_long| {
        // SAFETY: `__errno_location` returns the address of the calling
        // thread's `errno`, which lives as long as the thread.
        unsafe { *libc::__errno_location() = errno };
        let error = failed(call, result);
        (error.kind(), error.raw_os_error(), error.to_string())
    };
    let invalid = |told: &str| (io::ErrorKind::InvalidData, None, told.to_owned());
    assert_eq!(
        read(libc::ESRCH, "waitid", -5000),
        invalid("`waitid` returned -5000 beside no error number of the kernel's")
    );
    assert_eq!(
        read(0, "read", -1),
        invalid("`read` returned -1 beside no error number of the kernel's")
    );
    assert_eq!(
        read(libc::ESRCH, "fstatfs", 5),
        invalid("`fstatfs` returned 5, and its one success result is 0")
    );
    let numbered = io::Error::from_raw_os_error(libc::EBADF);
    assert_eq!(
        read(libc::EBADF, "statx", -1),
        (numbered.kind(), Some(libc::EBADF), numbered.to_string())
    );
}

#[test]
fn the_kind_of_a_descriptor_is_the_file_type_and_the_device_that_fstat_reports() {
    let dir = fs::File::open("/").expect("premise: the case opens the root directory");
    let record = fs::File::open("/proc/self/status").expect("premise: the case opens its status");
    let (pipe, _write) = io::pipe().expect("premise: the case makes a pipe");
    let rows = [
        (dir.as_raw_fd(), libc::S_IFDIR),
        (record.as_raw_fd(), libc::S_IFREG),
        (pipe.as_raw_fd(), libc::S_IFIFO),
    ];
    for (held, wanted) in rows {
        // SAFETY: `stat` holds integers alone, so all-zero bytes are a value
        // of it.
        let mut found: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `fstat` takes `held` by value and writes `found`, storage
        // for one `stat`.
        let read = unsafe { libc::fstat(held, &raw mut found) };
        assert_eq!(
            (read, found.st_mode & libc::S_IFMT),
            (0, wanted),
            "premise: `fstat` reads the file type of descriptor {held}"
        );
        assert_eq!(
            kind(held).map_err(|error| error.to_string()),
            Ok((wanted, found.st_dev)),
            "descriptor {held}"
        );
    }
    assert_eq!(
        kind(libc::AT_FDCWD).map_err(|error| error.kind()),
        Err(io::ErrorKind::InvalidInput),
        "`AT_FDCWD`, which `statx` reads as the working directory"
    );
}

/// `NARROWED` lies outside the kernel's error range. A wrapper that checks
/// the kernel's result for an error number before it narrows the result to a
/// C `int` returns `-1` for `NARROWED` and leaves `errno` unchanged.
const NARROWED: i64 = 0xFFFF_FFFF;

/// Each row pairs the call's result with the number of replies the
/// listener forged for that call.
type Forged = (Result<(), (io::ErrorKind, Option<i32>, String)>, usize);

/// The module reports an OS code only when the failing call sets `errno`.
#[test]
fn a_forged_result_beside_a_stale_error_number_carries_no_os_code() {
    let id =
        "child::tests::descriptor::a_forged_result_beside_a_stale_error_number_carries_no_os_code";
    run(id, DEADLINE, || {
        let root = proc();
        let checked = check_proc().expect("premise: `/proc` numbers the case");
        let own = std::process::id();
        let (read, write) = io::pipe().expect("premise: the case makes a pipe");
        let (held, vacant) = (read.as_raw_fd(), RawFd::MAX);
        let reserved = read
            .try_clone()
            .expect("premise: the case duplicates the pipe");
        let taken = reserved.as_raw_fd();
        let word = held.cast_unsigned();
        let (first, second) = ([Arg::Low { index: 0, word }], [Arg::Low { index: 1, word }]);
        let query = [
            Arg::Low {
                index: 0,
                word: taken.cast_unsigned(),
            },
            Arg::Low {
                index: 1,
                word: libc::F_GETFD.cast_unsigned(),
            },
        ];
        let filter = reporting(&[
            (libc::SYS_waitid, &second),
            (libc::SYS_fstatfs, &first),
            (libc::SYS_statx, &first),
            (libc::SYS_read, &first),
            (libc::SYS_fcntl, &query),
            (libc::SYS_pidfd_open, &[]),
        ]);
        let forged = Arc::new(Mutex::new(None::<libc::seccomp_notif_resp>));
        let answered = Arc::new(AtomicUsize::new(0));
        let (forges, counts) = (Arc::clone(&forged), Arc::clone(&answered));
        let attended = attending_after(id, filter, move |_| {
            let forged = *forges.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(forged.map_or_else(continued, |answer| {
                let repeated = counts.fetch_add(1, Ordering::SeqCst) > 0;
                if repeated { failure(libc::EIO) } else { answer }
            }))
        });
        type Reply = Option<libc::seccomp_notif_resp>;
        let row = |stale: libc::c_int, answer: Reply, call: &dyn Fn() -> io::Result<()>| {
            *forged.lock().unwrap_or_else(PoisonError::into_inner) = answer;
            answered.store(0, Ordering::SeqCst);
            // SAFETY: `__errno_location` returns the address of the calling
            // thread's `errno`, which lives as long as the thread.
            unsafe { *libc::__errno_location() = stale };
            let told =
                call().map_err(|error| (error.kind(), error.raw_os_error(), error.to_string()));
            *forged.lock().unwrap_or_else(PoisonError::into_inner) = None;
            (told, answered.load(Ordering::SeqCst))
        };
        let invalid = |told: String| (Err((io::ErrorKind::InvalidData, None, told)), 1);
        let undecoded = |call: &str, result: i64| {
            invalid(format!(
                "`{call}` returned {result} beside no error number of the kernel's"
            ))
        };
        let numbered = |errno: libc::c_int, answers: usize| {
            let error = io::Error::from_raw_os_error(errno);
            (Err((error.kind(), Some(errno), error.to_string())), answers)
        };
        let mut rows: Vec<(String, Forged, Forged)> = Vec::new();
        type Made = fn(RawFd) -> io::Result<()>;
        let narrowing: [(&str, Made); 2] =
            [("waitid", crate::descriptor::waits), ("fstatfs", in_proc)];
        for (call, made) in narrowing {
            for (result, read) in [(NARROWED, -1), (BELOW_ERRORS, BELOW_ERRORS)] {
                rows.push((
                    format!("`{call}` answered {result}"),
                    row(libc::ECHILD, Some(value(result)), &|| made(held)),
                    undecoded(call, read),
                ));
            }
            rows.push((
                format!("`{call}` of a number with no descriptor"),
                row(libc::ECHILD, None, &|| made(vacant)),
                numbered(libc::EBADF, 0),
            ));
        }
        rows.push((
            "`fstatfs` answered 5".to_owned(),
            row(libc::ECHILD, Some(value(5)), &|| in_proc(held)),
            invalid("`fstatfs` returned 5, and its one success result is 0".to_owned()),
        ));
        let below = Some(value(BELOW_ERRORS));
        rows.push((
            format!("`statx` answered {NARROWED}"),
            row(libc::ECHILD, Some(value(NARROWED)), &|| {
                kind(held).map(drop)
            }),
            invalid(format!(
                "`statx` returned {NARROWED} and wrote no file type and inode"
            )),
        ));
        rows.push((
            format!("`statx` answered {BELOW_ERRORS}"),
            row(libc::ECHILD, below, &|| kind(held).map(drop)),
            undecoded("statx", BELOW_ERRORS),
        ));
        rows.push((
            "`statx` of a number with no descriptor".to_owned(),
            row(libc::ECHILD, None, &|| kind(vacant).map(drop)),
            numbered(libc::EBADF, 0),
        ));
        rows.push((
            format!("`read` answered {BELOW_ERRORS}"),
            row(libc::EINTR, below, &|| bounded(read.as_fd(), 64).map(drop)),
            undecoded("read", BELOW_ERRORS),
        ));
        rows.push((
            "`read` of the pipe's write end".to_owned(),
            row(libc::EINTR, None, &|| bounded(write.as_fd(), 64).map(drop)),
            numbered(libc::EBADF, 0),
        ));
        rows.push((
            format!("`pidfd_open` answered {BELOW_ERRORS}"),
            row(libc::ESRCH, below, &|| checked.of_process(own).map(drop)),
            undecoded("pidfd_open", BELOW_ERRORS),
        ));
        rows.push((
            "`pidfd_open` answered `ESRCH`".to_owned(),
            row(libc::ECHILD, Some(failure(libc::ESRCH)), &|| {
                checked.of_process(own).map(drop)
            }),
            numbered(libc::ESRCH, 1),
        ));
        rows.push((
            "`pidfd_open` of this process".to_owned(),
            row(libc::ESRCH, None, &|| checked.of_process(own).map(drop)),
            (Ok(()), 0),
        ));
        drop(reserved);
        assert_eq!(
            free_number(),
            Some(taken),
            "premise: the next open takes the number the case reserved"
        );
        rows.push((
            format!("`F_GETFD` answered {BELOW_ERRORS}"),
            row(libc::ECHILD, below, &|| {
                opened(&root, c"thread-self/status").map(drop)
            }),
            invalid(format!(
                "`openat2` returned {taken}, which names no open descriptor: `fcntl` returned \
                 {BELOW_ERRORS} beside no error number of the kernel's"
            )),
        ));
        assert_eq!(attended.ended(), Ok(()));
        let wrong: Vec<_> = rows
            .iter()
            .filter(|(_, given, wanted)| given != wanted)
            .collect();
        assert!(
            wrong.is_empty(),
            "by the rows (call, given, wanted), each an outcome beside the calls the listener \
             answered: {wrong:#?}"
        );
    });
}

const PREMISE_FLAGS: libc::c_int =
    libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY | libc::O_CLOEXEC;

#[test]
fn only_one_parent_line_of_the_caller_passes() {
    let status = |lines: &str| format!("Name:\tcase\nTgid:\t9\n{lines}TracerPid:\t7\n");
    assert!(child_of(&status("PPid:\t7\n"), 7));
    let named_in_other_bytes = String::from_utf8_lossy(b"Name:\t\xff\nPPid:\t7\n");
    assert!(child_of(&named_in_other_bytes, 7));
    for refused in [
        "PPid:\t8\n",
        "PPid:\t70\n",
        "PPid:\t7\nPPid:\t7\n",
        "PPid:\t8\nPPid:\t7\n",
        "PPid:\t7\nPPid:\t8\n",
        "PPid: 7\n",
        "PPid:\t7 \n",
        "",
    ] {
        assert!(!child_of(&status(refused), 7), "{refused:?}");
    }
}

/// The case traces a process that its control child spawned, so `waits`
/// finds that process through a descriptor the case opened for it.
/// `open_descriptor` returns `InvalidData` for that process: the error names
/// its `PPid:` line and the descriptor `pidfd_open` returned, which stays open.
/// Where `PTRACE_SEIZE` fails with `EPERM`, the case prints `not run:` and checks the control child alone.
#[test]
fn a_process_the_caller_traces_and_did_not_spawn_is_refused() {
    let id = "child::tests::descriptor::a_process_the_caller_traces_and_did_not_spawn_is_refused";
    run(id, DEADLINE, || {
        let mut bearer =
            ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("bears"))]).unwrap();
        let until = Instant::now() + DEADLINE;
        let borne: libc::pid_t = loop {
            let line = bearer
                .next_report(until)
                .expect("premise: the control child reports its child inside the deadline");
            if let Some(pid) = line.strip_prefix("bore ") {
                break pid.parse().expect("premise: the report holds a process ID");
            }
        };
        let mut unwaited = None;
        let release = HELD.take();
        let (root, own) = (proc(), std::process::id());
        let numbered = proc_numbers_caller(&root).unwrap();
        let direct = open_descriptor(bearer.id(), &root, numbered);
        drop(direct.unwrap_or_else(|error| panic!("a direct child is refused: {error}")));

        let named = RawFd::try_from(opens(borne)).unwrap();
        assert!(
            named > 0,
            "premise: the case opens a process descriptor for process {borne}: {}",
            io::Error::last_os_error()
        );
        // SAFETY: `named` is the new descriptor that the `pidfd_open` above
        // returned. The caller transfers sole ownership of `named` to the
        // `OwnedFd`.
        let named = unsafe { OwnedFd::from_raw_fd(named) };
        let untraced = waits(named.as_raw_fd()).map_err(|error| error.raw_os_error());
        assert_eq!(
            untraced,
            Err(Some(libc::ECHILD)),
            "premise: no wait finds a process of another parent"
        );
        let seize = Word::from(libc::PTRACE_SEIZE);
        // SAFETY: `PTRACE_SEIZE` takes the process ID by value, ignores the
        // address and reads the data word as options, here none.
        let seized = unsafe { raw(libc::SYS_ptrace, [seize, Word::from(borne), 0, 0, 0, 0]) };
        let refusal = io::Error::last_os_error();
        if seized != 0 && refusal.raw_os_error() == Some(libc::EPERM) {
            eprintln!("not run: this host refuses the trace of a descendant: {refusal}");
        } else {
            assert_eq!(
                seized, 0,
                "premise: the case traces process {borne}: {refusal}"
            );
            unwaited = Some(Unreaped {
                case: id,
                pid: borne,
                status: None,
            });
            waits(named.as_raw_fd()).expect("premise: a wait finds a process the caller traces");
            names_process(&root, named.as_raw_fd(), borne, numbered)
                .expect("premise: the descriptor names the traced process");

            let before = open_descriptors();
            let adopted = open_descriptor(u32::try_from(borne).unwrap(), &root, numbered);
            let Err(error) = adopted else {
                panic!("a start owns a descriptor of a process that another process spawned");
            };
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
            let text = error.to_string();
            let parent = [format!("PPid:\t{}", bearer.id())];
            let returned: RawFd = text
                .strip_prefix("`pidfd_open` returned ")
                .and_then(|rest| {
                    rest.strip_suffix(&format!(
                        " for process {borne}, which is no child of process {own}: its status \
                         holds the `PPid:` lines {parent:?}"
                    ))
                })
                .and_then(|number| number.parse().ok())
                .unwrap_or_else(|| panic!("{text}"));
            assert!(!before.contains(&returned), "{text}");
            let left: Vec<RawFd> = open_descriptors().difference(&before).copied().collect();
            assert_eq!(
                left,
                [returned],
                "the refusal leaves other descriptors open than the refused value"
            );
            names_process(&root, returned, borne, numbered)
                .unwrap_or_else(|error| panic!("behind the refusal: {error}"));
        }

        drop(release);
        if let Some(mut traced) = unwaited {
            traced
                .reap()
                .unwrap_or_else(|outstanding| panic!("{outstanding}"));
        }
        let outcome = bearer.finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
    });
}

#[test]
fn only_a_leading_pid_line_of_the_wanted_process_passes() {
    let head = "pos:\t0\nflags:\t02000002\nmnt_id:\t4\n";
    for genuine in [
        format!("{head}ino:\t51234\nPid:\t123\nNSpid:\t123\n"),
        format!("{head}Pid:\t123\n"),
        format!("{head}ino:\t7\nlock:\t1: FLOCK  ADVISORY  WRITE 9 00:0e:7 0 EOF\nPid:\t123\n"),
    ] {
        assert!(names_pid(&genuine, 123), "{genuine:?}");
    }
    let dma_buf_named_with_the_line =
        format!("{head}ino:\t9\nsize:\t4096\ncount:\t1\nexp_name:\tudmabuf\nname:\tx\nPid:\t123\n");
    for refused in [
        dma_buf_named_with_the_line,
        format!("{head}ino:\t9\nPid:\t1234\nNSpid:\t1234\n"),
        format!("{head}ino:\t9\nPid:\t-1\nNSpid:\t-1\n"),
        format!("{head}ino:\t9\nPid:\t123\nPid:\t123\n"),
        format!("{head}ino:\t9\nNSpid:\t123\n"),
        format!("{head}ino:\t9\nPid: 123\n"),
        format!("{head}ino:\t9\n"),
    ] {
        assert!(!names_pid(&refused, 123), "{refused:?}");
    }
}

/// `Tgid:` must match the caller's TGID. When present, `NStgid:` must
/// contain that ID alone.
#[test]
fn only_a_status_of_the_callers_own_namespace_passes() {
    let status = |lines: &str| format!("Name:\tcase\nUmask:\t0022\n{lines}Threads:\t1\n");
    assert!(in_own_namespace(
        &status("Tgid:\t7\nPid:\t7\nNStgid:\t7\nNSpid:\t7\n"),
        7
    ));
    assert!(in_own_namespace(&status("Tgid:\t7\nPid:\t7\n"), 7));
    let named_in_other_bytes = String::from_utf8_lossy(b"Name:\t\xff\nTgid:\t7\nNStgid:\t7\n");
    assert!(in_own_namespace(&named_in_other_bytes, 7));
    for refused in [
        "Tgid:\t900\nPid:\t900\nNStgid:\t900\t7\nNSpid:\t900\t7\n",
        "Tgid:\t7\nPid:\t7\nNStgid:\t7\t7\nNSpid:\t7\t7\n",
        "Tgid:\t8\nPid:\t8\nNStgid:\t8\nNSpid:\t8\n",
        "Pid:\t7\nNStgid:\t7\n",
        "",
    ] {
        assert!(!in_own_namespace(&status(refused), 7), "{refused:?}");
    }
}

#[test]
fn a_number_with_no_fdinfo_fails_the_check_with_the_reads_error() {
    let error =
        names_process(&proc(), i32::MAX, 1, 0).expect_err("no descriptor stands at that number");
    assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
    assert!(
        error.to_string().starts_with(&format!(
            "`pidfd_open` returned {}, whose fdinfo is unread: ",
            i32::MAX
        )),
        "{error}"
    );
}

/// `Users` supplies the caller and overflow UIDs and the namespace context
/// for the directory ownership check.
#[derive(Clone, Copy)]
struct Users {
    caller: u32,
    overflow: u32,
    /// True where the calling process's user namespace is the initial one,
    /// so user 0 is the host's root.
    root: bool,
}

impl Users {
    fn read() -> Result<Self, String> {
        let mapping = premise_file(Path::new(MAPPING), 16 << 10)?;
        Ok(Self {
            caller: effective_user(),
            overflow: overflow_user()?,
            root: hosts_root(&mapping, Some(user_namespace()?)),
        })
    }
}

fn keeps_entries(owner: u32, mode: u32, users: Users) -> bool {
    owner != users.overflow
        && (owner == users.caller || (owner == 0 && users.root))
        && (mode & 0o1000 != 0 || mode & 0o022 == 0)
}

const MAPPING: &str = "/proc/thread-self/uid_map";

/// The initial user namespace shows one mapping line: ID 0 onto ID 0 for
/// 4294967295 IDs.
fn initial(mapping: &[u8]) -> bool {
    std::str::from_utf8(mapping)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
        .is_some_and(|line| {
            let fields = line.split(' ').filter(|field| !field.is_empty());
            fields.eq(["0", "0", "4294967295"])
        })
}

/// The kernel gives the initial user namespace this inode number.
const INITIAL_USER_NAMESPACE: u64 = 0xEFFF_FFFD;

/// `namespace` is the inode number on the calling process's `ns/user`
/// link. With `None`, `hosts_root` returns `false`.
fn hosts_root(mapping: &[u8], namespace: Option<u64>) -> bool {
    initial(mapping) && namespace == Some(INITIAL_USER_NAMESPACE)
}

fn numbered(link: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(link).ok()?;
    let digits = text.strip_prefix("user:[")?.strip_suffix(']')?;
    let plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    plain.then(|| digits.parse().ok())?
}

/// The held `ns` descriptor anchors the final `user` lookup to the
/// directory checked by `in_proc`.
fn user_namespace() -> Result<u64, String> {
    let name = format!("{}/ns", std::process::id());
    let unread = |error: io::Error| format!("premise: \"/proc/{name}/user\" is unread: {error}");
    let root = proc_root().map_err(unread)?;
    let dir = CString::new(name.as_str()).expect("a decimal name holds no NUL byte");
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: All-zero bytes form a valid `open_how`.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = u64::from(flags.cast_unsigned());
    how.resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
    let size = Word::try_from(size_of::<libc::open_how>()).unwrap();
    // SAFETY: `openat2` reads the NUL-terminated `dir` and `how`, whose
    // size the fourth word gives; both live through the call. `root` keeps
    // its descriptor open across the call.
    let held = unsafe {
        raw(
            libc::SYS_openat2,
            [
                Word::from(root.as_raw_fd()),
                dir.as_ptr() as usize as Word,
                (&raw const how) as usize as Word,
                size,
                0,
                0,
            ],
        )
    };
    let held = returned("openat2", held).map_err(unread)?;
    if kind(held).map_err(unread)?.0 != libc::S_IFDIR {
        return Err(unread(io::Error::other("the entry is no directory")));
    }
    in_proc(held).map_err(unread)?;
    // SAFETY: `held` is the descriptor that the `openat2` above returned.
    // With a kernel-provided result, the caller owns `held` exclusively until `from_raw_fd` takes ownership.
    let held = unsafe { OwnedFd::from_raw_fd(held) };
    let mut link = [0_u8; 64];
    // SAFETY: `readlinkat` reads the NUL-terminated name and writes at most
    // 64 bytes to `link`. `held` keeps its descriptor open across the call.
    let length = unsafe {
        libc::readlinkat(
            held.as_raw_fd(),
            c"user".as_ptr(),
            link.as_mut_ptr().cast(),
            link.len(),
        )
    };
    let length = usize::try_from(length).map_err(|_| unread(io::Error::last_os_error()))?;
    numbered(&link[..length]).ok_or_else(|| {
        format!(
            "premise: \"/proc/{name}/user\" names a user namespace by its number: {:?}",
            String::from_utf8_lossy(&link[..length])
        )
    })
}

const OVERFLOW: &str = "/proc/sys/kernel/overflowuid";

fn overflow_user() -> Result<u32, String> {
    overflow_user_at(Path::new(OVERFLOW))
}

fn overflow_user_at(path: &Path) -> Result<u32, String> {
    let text = premise_file(path, 16)?;
    std::str::from_utf8(&text)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| format!("premise: {path:?} holds a user ID and one line feed"))
}

#[derive(Clone, Copy)]
struct Standing {
    owner: u32,
    mode: u32,
    mount: u64,
}

fn opened_at(path: &Path, flags: libc::c_int) -> io::Result<RawFd> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    returned("openat", open_result(&name, flags))
}

/// `open_result` returns the `openat` result unread, a negative error
/// value included, so that [`adopted`] can be its first use.
fn open_result(name: &std::ffi::CStr, flags: libc::c_int) -> libc::c_long {
    // SAFETY: `openat` reads the NUL-terminated `name`, which lives
    // through the call.
    unsafe {
        raw(
            libc::SYS_openat,
            [
                Word::from(libc::AT_FDCWD),
                name.as_ptr() as usize as Word,
                Word::from(flags),
                0,
                0,
                0,
            ],
        )
    }
}

fn standing(dir: &Path) -> Result<Standing, String> {
    let unread = |error: io::Error| format!("premise: {dir:?} is unread: {error}");
    let held = opened_at(dir, ROOT_FLAGS).map_err(unread)?;
    let wanted = libc::STATX_TYPE | libc::STATX_MODE | libc::STATX_UID | libc::STATX_MNT_ID;
    // SAFETY: All-zero bytes form a valid `libc::statx`.
    let mut read: libc::statx = unsafe { std::mem::zeroed() };
    // SAFETY: with `AT_EMPTY_PATH` the call reads the empty NUL-terminated
    // path and answers for `held`, which stays open across the call. It
    // writes `read`, storage for one `statx`.
    let done = unsafe {
        libc::statx(
            held,
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            wanted,
            &raw mut read,
        )
    };
    if done != 0 {
        return Err(unread(io::Error::last_os_error()));
    }
    if read.stx_mask & wanted != wanted {
        return Err(unread(io::Error::other(
            "the kernel gives no owner, mode or mount ID",
        )));
    }
    let mode = u32::from(read.stx_mode);
    if mode & libc::S_IFMT != libc::S_IFDIR {
        return Err(unread(io::Error::other("the entry is no directory")));
    }
    // SAFETY: `opened_at` must transfer exclusive ownership of an open
    // `held` to `standing` for `OwnedFd::from_raw_fd` to take ownership.
    drop(unsafe { OwnedFd::from_raw_fd(held) });
    Ok(Standing {
        owner: read.stx_uid,
        mode,
        mount: read.stx_mnt_id,
    })
}

/// `walked` visits `root` and its ancestors outermost first. Each visit
/// opens the directory once.
fn walked(
    root: &Path,
    holds: impl FnMut(&Path, &Standing) -> Result<(), String>,
) -> Result<(), String> {
    walked_by(root, standing, holds)
}

/// [`walked`] with `read` as the reader of a directory.
fn walked_by(
    root: &Path,
    read: impl Fn(&Path) -> Result<Standing, String>,
    mut holds: impl FnMut(&Path, &Standing) -> Result<(), String>,
) -> Result<(), String> {
    let mut chain: Vec<&Path> = root.ancestors().collect();
    chain.reverse();
    chain
        .into_iter()
        .try_for_each(|dir| holds(dir, &read(dir)?))
}

fn kept(dir: &Path, read: &Standing, users: Users) -> Result<(), String> {
    let owner = read.owner;
    if read.mode & libc::S_IFMT == libc::S_IFDIR && keeps_entries(owner, read.mode, users) {
        return Ok(());
    }
    let owner = if owner == users.overflow {
        "the kernel's overflow user"
    } else if owner == users.caller {
        "the case's user"
    } else if owner == 0 && users.root {
        "root"
    } else if owner == 0 {
        "user 0 of a user namespace other than the initial one"
    } else {
        "another user"
    };
    Err(format!(
        "premise: {dir:?} stands on the way to the scratch root with mode {:o}, owned by {owner}",
        read.mode
    ))
}

fn kept_chain(root: &Path, users: Users) -> Result<(), String> {
    walked(root, |dir, read| kept(dir, read, users))
}

/// `setfsuid` returns the thread's previous file-system user ID as a C
/// `int`, whose bits are the kernel's unsigned ID. The all-ones value is
/// the kernel's invalid ID.
fn agree(returned: libc::c_int, effective: libc::uid_t) -> bool {
    returned != -1 && returned.cast_unsigned() == effective
}

fn effective_user() -> u32 {
    // SAFETY: `geteuid` takes no argument. `setfsuid` takes its ID by
    // value, and `libc::uid_t::MAX` leaves the thread's file-system user
    // ID unchanged; the call returns that ID.
    let (effective, filesystem) = unsafe { (libc::geteuid(), libc::setfsuid(libc::uid_t::MAX)) };
    assert!(
        agree(filesystem, effective),
        "premise: the thread's effective and file-system user IDs agree"
    );
    effective
}

/// A case's private directory in the scratch root, created with mode 0700
/// less the umask. This `Scratch` stays apart from the tools crate's checked
/// helper: that helper is test-build code of the tools crate, and this crate
/// has no dependency edge to it.
struct Scratch {
    dir: PathBuf,
    names: &'static [&'static str],
}

const LOCAL: [&str; 8] = [
    "xfs", "tmpfs", "ext4", "btrfs", "zfs", "f2fs", "bcachefs", "overlay",
];

const MOUNTS: &str = "/proc/self/mountinfo";

fn premise_file(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(io::Error::from)
        .and_then(|name| {
            let number = open_result(&name, PREMISE_FLAGS);
            // SAFETY: `number` is the value `raw` returned for the `openat`
            // of `open_result`, and no call has used it since.
            let held = unsafe { adopted("openat", number) }?;
            regular(held.as_raw_fd())?;
            in_proc(held.as_raw_fd())?;
            bounded(held.as_fd(), limit)
        })
        .map_err(|error| format!("premise: {path:?} is unread: {error}"))
}

#[test]
fn a_premise_file_whose_open_answers_a_number_that_names_no_descriptor_is_refused() {
    let id = "child::tests::descriptor::a_premise_file_whose_open_answers_a_number_that_names_no_descriptor_is_refused";
    run(id, DEADLINE, || {
        let status = fs::File::open("/proc/thread-self/status").unwrap();
        let count = || {
            let mut text = String::new();
            (&status).rewind().unwrap();
            (&status).read_to_string(&mut text).unwrap();
            let counted = text
                .lines()
                .find_map(|line| line.strip_prefix("Seccomp_filters:"));
            counted.and_then(|counted| counted.trim().parse::<usize>().ok())
        };
        let mut filter = [
            statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
            libc::sock_filter {
                jf: 1,
                ..statement(
                    libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
                    u32::try_from(libc::SYS_openat).unwrap(),
                )
            },
            statement(libc::BPF_RET, libc::SECCOMP_RET_USER_NOTIF),
            statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
        ];
        let flags =
            libc::SECCOMP_FILTER_FLAG_NEW_LISTENER | libc::SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV;
        let before = count();
        let number = RawFd::try_from(installed(&mut filter, flags)).unwrap();
        let added = count();
        let names = fs::read_link(format!("/proc/thread-self/fd/{number}"));
        assert!(
            before
                .and_then(|before| before.checked_add(1))
                .is_some_and(|after| Some(after) == added)
                && names
                    .as_ref()
                    .is_ok_and(|names| names.as_os_str() == "anon_inode:seccomp notify"),
            "{NO_LISTENER}: {before:?} filters before, {added:?} after, and {number} names {names:?}"
        );
        // SAFETY: `number` names a seccomp listener, which the `seccomp`
        // call above created with the one filter it added, and this value
        // alone owns it.
        let listener = unsafe { OwnedFd::from_raw_fd(number) };
        let vacant = RawFd::MAX;
        let answers = answering(id, listener, libc::SYS_openat, 1, move |_| {
            Ok(Some(value(i64::from(vacant))))
        });
        let read = premise_file(Path::new(OVERFLOW), 16);
        assert_eq!(answers.join().unwrap(), Ok(()));
        let refused = format!(
            "premise: {:?} is unread: `openat` returned {vacant}, which names no open descriptor: {}",
            Path::new(OVERFLOW),
            io::Error::from_raw_os_error(libc::EBADF)
        );
        assert_eq!(read, Err(refused));
    });
}

/// The C library reads a result from -4095 to -1 as an error number, and
/// -5000 lies below that range.
#[test]
fn a_premise_file_whose_f_getfd_answers_a_value_below_the_error_range_is_refused() {
    let id = "child::tests::descriptor::a_premise_file_whose_f_getfd_answers_a_value_below_the_error_range_is_refused";
    run(id, DEADLINE, || {
        let (read, answered) = std::thread::scope(|scope| {
            let (give, take) = std::sync::mpsc::channel::<OwnedFd>();
            // The scope starts the `answers` thread before the case thread
            // installs the filter, so the `answers` thread keeps its
            // original filters.
            let answers = scope.spawn(move || {
                let listener = take
                    .recv_timeout(DEADLINE)
                    .map_err(|error| format!("{id}: no listener reaches the answers: {error}"))?;
                let get_fd = u64::try_from(libc::F_GETFD).unwrap();
                let answered = answering(id, listener, libc::SYS_fcntl, 1, move |notice| {
                    if notice.data.args[1] != get_fd {
                        return Err(format!("the `fcntl` command is {}", notice.data.args[1]));
                    }
                    Ok(Some(value(-5000)))
                });
                answered.join().unwrap()
            });
            let case = scope.spawn(move || {
                let status = fs::File::open("/proc/thread-self/status").unwrap();
                let count = || {
                    let mut text = String::new();
                    (&status).rewind().unwrap();
                    (&status).read_to_string(&mut text).unwrap();
                    let counted = text
                        .lines()
                        .find_map(|line| line.strip_prefix("Seccomp_filters:"));
                    counted.and_then(|counted| counted.trim().parse::<usize>().ok())
                };
                let mut filter = [
                    statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
                    libc::sock_filter {
                        jf: 1,
                        ..statement(
                            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
                            u32::try_from(libc::SYS_fcntl).unwrap(),
                        )
                    },
                    statement(libc::BPF_RET, libc::SECCOMP_RET_USER_NOTIF),
                    statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
                ];
                let flags = libc::SECCOMP_FILTER_FLAG_NEW_LISTENER
                    | libc::SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV;
                let before = count();
                let number = RawFd::try_from(installed(&mut filter, flags)).unwrap();
                let added = count();
                let names = fs::read_link(format!("/proc/thread-self/fd/{number}"));
                assert!(
                    before
                        .and_then(|before| before.checked_add(1))
                        .is_some_and(|after| Some(after) == added)
                        && names
                            .as_ref()
                            .is_ok_and(|names| names.as_os_str() == "anon_inode:seccomp notify"),
                    "{NO_LISTENER}: {before:?} filters before, {added:?} after, and {number} names {names:?}"
                );
                // SAFETY: `number` names the seccomp listener that the `seccomp`
                // call above created with the one filter it added, and `listener`
                // takes sole ownership of that descriptor.
                let listener = unsafe { OwnedFd::from_raw_fd(number) };
                give.send(listener).unwrap();
                premise_file(Path::new(OVERFLOW), 16)
            });
            joined(case, answers)
        });
        assert_eq!(answered, Ok(()));
        let refused = format!("premise: {:?} is unread: ", Path::new(OVERFLOW));
        let undecoded = ", which names no open descriptor: `fcntl` returned -5000 beside no error \
                         number of the kernel's";
        assert!(
            read.as_ref()
                .is_err_and(|told| told.starts_with(&refused) && told.ends_with(undecoded)),
            "{read:?}"
        );
    });
}

fn joined<C, A>(
    case: std::thread::ScopedJoinHandle<'_, C>,
    answers: std::thread::ScopedJoinHandle<'_, A>,
) -> (C, A) {
    joining(answers, || {
        case.join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

struct Unruly;

impl Drop for Unruly {
    fn drop(&mut self) {
        panic!("the answering thread's payload panics as it drops");
    }
}

/// A second panic during an unwind aborts the process, so the case runs in
/// a fresh child, whose abort fails the case.
#[test]
fn a_join_where_both_threads_panic_resumes_the_case_s_panic_and_drops_no_other_payload() {
    let id = "child::tests::descriptor::a_join_where_both_threads_panic_resumes_the_case_s_panic_and_drops_no_other_payload";
    run(id, DEADLINE, || {
        let left = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            std::thread::scope(|scope| {
                let answers = scope.spawn(|| std::panic::resume_unwind(Box::new(Unruly)));
                let case =
                    scope.spawn(|| std::panic::resume_unwind(Box::new("the case's own panic")));
                joined(case, answers)
            })
        }));
        let payload = left
            .err()
            .and_then(|payload| payload.downcast_ref::<&str>().copied());
        assert_eq!(payload, Some("the case's own panic"));
    });
}

#[test]
fn a_joining_where_the_caller_and_the_worker_panic_resumes_the_caller_s_panic() {
    let id = "child::tests::descriptor::a_joining_where_the_caller_and_the_worker_panic_resumes_the_caller_s_panic";
    run(id, DEADLINE, || {
        let before = detaches();
        let left = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            std::thread::scope(|scope| {
                let worker = scope.spawn(|| std::panic::resume_unwind(Box::new(Unruly)));
                joining(worker, || -> () {
                    std::panic::resume_unwind(Box::new("the caller's own panic"))
                })
            })
        }));
        let payload = left
            .err()
            .and_then(|payload| payload.downcast_ref::<&str>().copied());
        assert_eq!(payload, Some("the caller's own panic"));
        assert_eq!(detaches() - before, 0, "the join detached no thread");
    });
}

#[test]
fn a_case_thread_s_panic_leaves_the_join_once_the_answering_thread_has_ended() {
    let ended = std::sync::atomic::AtomicUsize::new(0);
    let (left, ended) = std::thread::scope(|scope| {
        let ended = &ended;
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let answers = scope.spawn(move || {
            let _ = held.recv_timeout(DEADLINE);
            std::thread::sleep(Duration::from_millis(50));
            ended.store(1, Ordering::SeqCst);
        });
        let case = scope.spawn(move || {
            let _hold = hold;
            std::panic::resume_unwind(Box::new("the case's own panic"));
        });
        let left = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| joined(case, answers)));
        (left.err(), ended.load(Ordering::SeqCst))
    });
    let payload = left.and_then(|payload| payload.downcast_ref::<&str>().copied());
    assert_eq!(payload, Some("the case's own panic"));
    assert_eq!(ended, 1, "the answering thread ended ahead of the panic");
}

#[test]
fn a_premise_file_s_refusals_leave_the_count_of_open_descriptors_as_it_stood() {
    let id = "child::tests::descriptor::a_premise_file_s_refusals_leave_the_count_of_open_descriptors_as_it_stood";
    run(id, DEADLINE, || {
        let executable = std::env::current_exe().expect("premise: the test executable has a path");
        let absent = io::Error::from_raw_os_error(libc::ENOENT).to_string();
        let refusals = [
            (
                Path::new("/proc/sys/kernel"),
                16,
                "a directory",
                "the entry is no regular file",
            ),
            (
                executable.as_path(),
                16,
                "a regular file outside procfs",
                "the entry stands outside the process file system",
            ),
            (
                Path::new(OVERFLOW),
                1,
                "a procfs file past its limit",
                "the entry is longer than 1 bytes",
            ),
            (
                Path::new("/proc/self/no-such-entry"),
                16,
                "a path with no entry",
                absent.as_str(),
            ),
        ];
        let before = open_descriptors();
        for (path, limit, kind, refusal) in refusals {
            let read = premise_file(path, limit);
            let after = open_descriptors();
            assert_eq!(
                read,
                Err(format!("premise: {path:?} is unread: {refusal}")),
                "{kind} is refused at its own check"
            );
            assert_eq!(after, before, "the refusal of {kind} closes what it opened");
        }
    });
}

fn mount_info_at(path: &Path) -> Result<Vec<u8>, String> {
    premise_file(path, 16 << 20)
}

fn mount_info() -> Result<Vec<u8>, String> {
    mount_info_at(Path::new(MOUNTS))
}

struct Mount {
    id: u64,
    kind: String,
    idmapped: bool,
}

/// A mount point is absolute, and each backslash in it starts an escape of
/// three octal digits.
fn escaped_path(point: &[u8]) -> bool {
    let octal = |digits: &[u8]| digits.iter().all(|digit| (b'0'..=b'7').contains(digit));
    let mut rest = point;
    if rest.first() != Some(&b'/') {
        return false;
    }
    while let Some(at) = rest.iter().position(|byte| *byte == b'\\') {
        if !rest.get(at + 1..at + 4).is_some_and(octal) {
            return false;
        }
        rest = &rest[at + 4..];
    }
    true
}

fn mounts(info: &[u8]) -> Result<Vec<Mount>, String> {
    let record = |line: &[u8]| {
        let fields: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
        let separator = fields.iter().position(|field| *field == b"-")?;
        if separator < 6
            || fields.len() != separator + 4
            || fields.iter().any(|field| field.is_empty())
        {
            return None;
        }
        let id = std::str::from_utf8(fields[0]).ok()?;
        let id = id
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| id.parse().ok())??;
        if !escaped_path(fields[4]) {
            return None;
        }
        let kind = std::str::from_utf8(fields[separator + 1]).ok()?;
        let mut options = fields[5].split(|byte| *byte == b',');
        Some(Mount {
            id,
            kind: kind.to_owned(),
            idmapped: options.any(|option| option == b"idmapped"),
        })
    };
    let Some(records) = info.strip_suffix(b"\n") else {
        return Err(format!(
            "premise: {MOUNTS} ends with the line feed of its last record"
        ));
    };
    records
        .split(|byte| *byte == b'\n')
        .map(|line| {
            record(line).ok_or_else(|| {
                format!(
                    "premise: {MOUNTS} holds a line that is no mount record: {:?}",
                    String::from_utf8_lossy(line)
                )
            })
        })
        .collect()
}

fn mount_id(dir: &Path) -> Result<u64, String> {
    standing(dir).map(|read| read.mount)
}

fn admitted(mounts: &[Mount], id: u64, dir: &Path) -> Result<(), String> {
    let mut records = mounts.iter().filter(|mount| mount.id == id);
    let (Some(mount), None) = (records.next(), records.next()) else {
        return Err(format!(
            "premise: {MOUNTS} holds one record of mount {id}, on which {dir:?} stands"
        ));
    };
    if mount.idmapped {
        return Err(format!(
            "premise: {dir:?} stands on the way to the scratch root on an ID-mapped mount, which \
             shows translated owners"
        ));
    }
    let kind = &mount.kind;
    if !LOCAL.contains(&kind.as_str()) {
        return Err(format!(
            "premise: {dir:?} stands on the way to the scratch root on a file system of kind \
             {kind:?}, and the fixture admits the kinds {LOCAL:?}"
        ));
    }
    Ok(())
}

/// `held_to` refuses `dir`, read as `read`, where its group or others can
/// write the level `above` it and the two stand on different mounts.
/// [`kept`] admits such a level only where it is sticky. Other accounts can
/// make entries there, and a mount shows the walk its own root in place of
/// the entry it covers.
fn held_to(above: &Standing, dir: &Path, read: &Standing) -> Result<(), String> {
    if above.mode & 0o022 == 0 || above.mount == read.mount {
        return Ok(());
    }
    Err(format!(
        "premise: {dir:?} stands on the way to the scratch root on another mount than the sticky \
         directory above it, which its group or others can write"
    ))
}

fn local_chain(root: &Path, mounts: &[Mount]) -> Result<(), String> {
    walked(root, |dir, read| admitted(mounts, read.mount, dir))
}

impl Scratch {
    fn new(case: &str, names: &'static [&'static str]) -> Self {
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap_or_else(|error| panic!("premise: the scratch root resolves: {error}"));
        Users::read()
            .and_then(|users| Self::beneath(&root, users, &mount_info()?, case, names))
            .unwrap_or_else(|premise| panic!("{premise}"))
    }

    fn beneath(
        root: &Path,
        users: Users,
        info: &[u8],
        case: &str,
        names: &'static [&'static str],
    ) -> Result<Self, String> {
        Self::beneath_by(root, users, info, case, names, standing)
    }

    /// [`Scratch::beneath`] with `read` as the reader of a directory.
    fn beneath_by(
        root: &Path,
        users: Users,
        info: &[u8],
        case: &str,
        names: &'static [&'static str],
        read: impl Fn(&Path) -> Result<Standing, String>,
    ) -> Result<Self, String> {
        let mounts = mounts(info)?;
        let mut above: Option<Standing> = None;
        walked_by(root, read, |dir, read| {
            kept(dir, read, users)?;
            admitted(&mounts, read.mount, dir)?;
            above
                .replace(*read)
                .map_or(Ok(()), |above| held_to(&above, dir, read))
        })?;
        let fresh = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = root.join(format!(
            "kept-threads-{case}-{}-{fresh}",
            std::process::id()
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|error| format!("premise: the scratch directory is new: {error}"))?;
        Ok(Self { dir, names })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for name in self.names {
            let entry = self.dir.join(name);
            let _ = fs::remove_file(&entry).or_else(|_| fs::remove_dir(&entry));
        }
        let _ = fs::remove_dir(&self.dir);
    }
}

fn fifo_at(fifo: &Path) {
    let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that lives through the
    // call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    let refused_fifo = io::Error::last_os_error();
    assert_eq!(made, 0, "premise: the case makes a FIFO: {refused_fifo}");
}

#[test]
fn the_premise_readers_refuse_a_fifo_without_waiting_for_a_writer() {
    let scratch = Scratch::new("readers", &["fifo"]);
    let fifo = scratch.dir.join("fifo");
    fifo_at(&fifo);
    let (told, read) = std::sync::mpsc::channel();
    let path = fifo.clone();
    let readers = std::thread::spawn(move || {
        let overflow = overflow_user_at(&path).map(|_| ());
        let mounts = mount_info_at(&path).map(|_| ());
        let _ = told.send((overflow, mounts));
    });
    let answered = read.recv_timeout(Duration::from_secs(20));
    if answered.is_err() {
        let _writer = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo);
        let _ = readers.join();
        panic!("a premise reader waits for a writer of {fifo:?}");
    }
    readers.join().unwrap();
    let refused = Err(format!(
        "premise: {fifo:?} is unread: the entry is no regular file"
    ));
    assert_eq!(answered.ok(), Some((refused.clone(), refused)));
}

fn create_new(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

fn created(path: &Path, text: &str) {
    let mut file =
        create_new(path).unwrap_or_else(|error| panic!("premise: {path:?} is new: {error}"));
    file.write_all(text.as_bytes()).unwrap();
}

#[test]
fn a_scratch_file_that_already_stands_fails_its_creation() {
    let scratch = Scratch::new("taken", &["file"]);
    let file = scratch.dir.join("file");
    created(&file, "first");
    let second = create_new(&file).map(|_| ()).map_err(|error| error.kind());
    assert_eq!(second, Err(io::ErrorKind::AlreadyExists));
    assert_eq!(fs::read(&file).unwrap(), b"first");
}

#[test]
fn the_one_record_of_a_mount_gives_its_kind() {
    let info = b"21 1 8:1 / / rw,relatime shared:1 - xfs /dev/a rw\n\
        22 21 0:30 / /tmp rw - fuse.sshfs host:/tmp rw\n\
        23 21 0:40 / /mnt/a\\040b rw shared:2 master:1 - nfs4 host:/x rw\n\
        24 21 0:41 / /var/lib/c rw - overlay overlay rw,lowerdir=/l\n\
        25 21 0:42 /sub /srv/data rw - 9p share rw\n\
        26 21 0:43 / /a rw - xfs /dev/b rw\n\
        26 21 0:44 / /b rw - xfs /dev/c rw\n\
        28 21 0:45 / /m rw,relatime,idmapped - ext4 /dev/d rw\n\
        29 21 0:46 / /n rw,relatime - ext4 /dev/e rw\n";
    let table = mounts(info).unwrap();
    let dir = Path::new("/case");
    let refused = |id: u64, kind: &str| {
        let told = format!(
            "premise: {dir:?} stands on the way to the scratch root on a file system of kind \
             {kind:?}, and the fixture admits the kinds {LOCAL:?}"
        );
        assert_eq!(admitted(&table, id, dir), Err(told));
    };
    assert_eq!(admitted(&table, 21, dir), Ok(()));
    assert_eq!(admitted(&table, 24, dir), Ok(()));
    assert_eq!(admitted(&table, 29, dir), Ok(()));
    assert_eq!(
        admitted(&table, 28, dir),
        Err(format!(
            "premise: {dir:?} stands on the way to the scratch root on an ID-mapped mount, which \
             shows translated owners"
        ))
    );
    refused(22, "fuse.sshfs");
    refused(23, "nfs4");
    refused(25, "9p");
    for id in [26, 27] {
        assert_eq!(
            admitted(&table, id, dir),
            Err(format!(
                "premise: {MOUNTS} holds one record of mount {id}, on which {dir:?} stands"
            ))
        );
    }
    for malformed in [
        &b"21 1 8:1 / / rw xfs /dev/a rw\n"[..],
        b"21 1 8:1 / - xfs /dev/a rw\n",
        b"21 1 8:1 / / rw -\n",
        b"21 1 8:1 / / rw - xfs\n",
        b"21 1 8:1 / / rw - xfs /dev/a\n",
        b"21 1 8:1 / / rw - xfs /dev/a rw more\n",
        b"+21 1 8:1 / / rw - xfs /dev/a rw\n",
        b"21 1 8:1 / / rw - xfs /dev/a rw\n\n",
        b"21 1 8:1 / / rw - xfs /dev/a rw",
        b"21 1 8:1 / mnt rw - xfs /dev/a rw\n",
        b"21 1 8:1 / /mnt/a\\04 rw - xfs /dev/a rw\n",
        b"21 1 8:1 / /mnt/a\\048b rw - xfs /dev/a rw\n",
        b"",
    ] {
        assert!(
            mounts(malformed).is_err(),
            "{:?}",
            String::from_utf8_lossy(malformed)
        );
    }
}

/// The reader plants the mode of `sticky`, the mounts of `sticky` and of
/// `inner` in it, and the case's own mount for each other level; `other` has a
/// record of an admitted kind, so no level's kind refuses it. The modes take
/// the sticky bit, the group's write bit and the others' one each on its own.
/// The root asked for is `inner`, the last level, or `deeper` in it.
///
/// With either write bit and no sticky bit the fixture refuses `sticky`. With
/// either write bit and the sticky bit it refuses `inner` unless the two
/// mounts are one. With no write bit but the owner's it passes. A level whose
/// mount is unread is refused whatever the modes are. A refusal makes nothing
/// in the root asked for. Rejects a fixture that compares for one of the two
/// write bits alone, and one that compares the last two levels alone.
#[test]
fn a_scratch_level_on_another_mount_is_refused_directly_below_a_sticky_one_others_can_write() {
    let names = &["sticky/inner/deeper", "sticky/inner", "sticky"];
    let scratch = Scratch::new("crossed", names);
    let sticky = scratch.dir.join("sticky");
    let inner = sticky.join("inner");
    let deeper = inner.join("deeper");
    for dir in [&sticky, &inner, &deeper] {
        fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    let mut info = mount_info().unwrap();
    let other = mounts(&info).unwrap().iter().map(|mount| mount.id).max();
    let other = other.expect("premise: the table holds a mount") + 1;
    info.extend_from_slice(format!("{other} 1 0:99 / / rw - ext4 /dev/x rw\n").as_bytes());
    let (own, users) = (mount_id(&inner).unwrap(), Users::read().unwrap());
    let unread = |dir: &Path| format!("premise: {dir:?} is unread: no mount ID");
    let pinned = UNIX_EPOCH + Duration::from_secs(86_400);
    for mode in [0o755, 0o775, 0o757, 0o777, 0o1755, 0o1775, 0o1757, 0o1777] {
        for (above, below) in [
            (Some(other), Some(other)),
            (Some(own), Some(other)),
            (None, Some(own)),
            (Some(own), None),
        ] {
            let read = |dir: &Path| {
                let mut read = standing(dir)?;
                let planted = match dir {
                    _ if dir == sticky => above,
                    _ if dir == inner => below,
                    _ => Some(own),
                };
                read.mount = planted.ok_or_else(|| unread(dir))?;
                if dir == sticky {
                    read.mode = libc::S_IFDIR | mode;
                }
                Ok(read)
            };
            let expected = match (mode, above, below) {
                (_, None, _) => Err(unread(&sticky)),
                (0o775 | 0o757 | 0o777, ..) => Err(format!(
                    "premise: {sticky:?} stands on the way to the scratch root with mode {:o}, \
                     owned by the case's user",
                    libc::S_IFDIR | mode
                )),
                (_, _, None) => Err(unread(&inner)),
                (0o1775 | 0o1757 | 0o1777, above, below) if above != below => Err(format!(
                    "premise: {inner:?} stands on the way to the scratch root on another mount \
                     than the sticky directory above it, which its group or others can write"
                )),
                _ => Ok(()),
            };
            for root in [&inner, &deeper] {
                let held = fs::File::open(root).unwrap();
                held.set_modified(pinned)
                    .expect("premise: the case sets its directory's time");
                let made = Scratch::beneath_by(root, users, &info, "crossed", &[], read);
                let row = format!("{mode:o} {above:?} {below:?} {root:?}");
                assert_eq!(made.map(drop), expected, "{row}");
                let modified = held.metadata().unwrap().modified().unwrap();
                assert_eq!(modified == pinned, expected.is_err(), "{row}");
            }
        }
    }
}

#[test]
fn a_scratch_fixture_makes_nothing_on_a_file_system_outside_its_kinds() {
    let scratch = Scratch::new("kinds", &["inner"]);
    let inner = scratch.dir.join("inner");
    fs::DirBuilder::new().mode(0o700).create(&inner).unwrap();
    let info = mount_info().unwrap();
    let users = Users::read().unwrap();
    let made = Scratch::beneath(&inner, users, &info, "control", &[])
        .map(|control| control.dir.clone())
        .expect("premise: the control stands on an admitted kind");
    let left = fs::symlink_metadata(&made).map_err(|error| error.kind());
    assert_eq!(left.err(), Some(io::ErrorKind::NotFound), "{made:?}");

    let pinned = UNIX_EPOCH + Duration::from_secs(86_400);
    let held = fs::File::open(&inner).unwrap();
    held.set_modified(pinned)
        .expect("premise: the case sets its directory's time");
    let root = mount_id(Path::new("/")).unwrap();
    let others: Vec<u8> = info
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| !line.starts_with(format!("{root} ").as_bytes()))
        .flatten()
        .copied()
        .collect();
    let planted = |record: &str| {
        let mut table = others.clone();
        table.extend_from_slice(format!("{root} {record}\n").as_bytes());
        Scratch::beneath(&inner, users, &table, "refused", &[]).map(|made| made.dir.clone())
    };
    assert_eq!(
        planted("1 0:99 / / rw - nfs4 host:/export rw"),
        Err(format!(
            "premise: \"/\" stands on the way to the scratch root on a file system of kind \
             \"nfs4\", and the fixture admits the kinds {LOCAL:?}"
        ))
    );
    assert_eq!(
        planted("1 0:99 / / rw,idmapped - xfs /dev/x rw"),
        Err(
            "premise: \"/\" stands on the way to the scratch root on an ID-mapped mount, which \
             shows translated owners"
                .to_owned()
        )
    );
    assert_eq!(
        held.metadata().unwrap().modified().unwrap(),
        pinned,
        "an entry was created in the refused directory"
    );
    assert_eq!(fs::read_dir(&inner).unwrap().count(), 0);
}

#[test]
fn a_directory_keeps_its_entries_only_from_users_who_cannot_replace_them() {
    let (caller, other) = (1000, 1001);
    let overflow = 65534;
    let keeps = |owner: u32, caller: u32, overflow: u32, mode: u32| {
        let users = Users {
            caller,
            overflow,
            root: true,
        };
        keeps_entries(owner, mode, users)
    };
    assert!(keeps(0, caller, overflow, 0o1777));
    assert!(keeps(caller, caller, overflow, 0o700));
    assert!(keeps(0, caller, overflow, 0o755));
    assert!(keeps(caller, caller, overflow, 0o1777));
    assert!(!keeps(other, caller, overflow, 0o777));
    assert!(!keeps(other, caller, overflow, 0o755));
    assert!(!keeps(caller, caller, overflow, 0o777));
    assert!(!keeps(0, caller, overflow, 0o775));
    assert!(!keeps(other, caller, overflow, 0o1777));
    assert!(!keeps(overflow, caller, overflow, 0o1777));
    assert!(!keeps(caller, caller, caller, 0o700));
    assert!(!keeps(caller, caller, caller, 0o1777));
    assert!(!keeps(0, caller, 0, 0o755));
    assert!(!keeps(0, caller, 0, 0o1777));

    let whole = b"         0          0 4294967295\n";
    let under = |mapping: &[u8], namespace: Option<u64>| Users {
        caller,
        overflow,
        root: hosts_root(mapping, namespace),
    };
    let host = under(whole, Some(INITIAL_USER_NAMESPACE));
    assert!(keeps_entries(0, 0o755, host));
    assert!(keeps_entries(caller, 0o700, host));
    for other in [
        under(
            b"         0       1000          1\n",
            Some(INITIAL_USER_NAMESPACE),
        ),
        under(whole, Some(INITIAL_USER_NAMESPACE + 0x1000_0431)),
        under(whole, Some(0)),
        under(whole, None),
    ] {
        assert!(!keeps_entries(0, 0o755, other));
        assert!(!keeps_entries(0, 0o1777, other));
        assert!(keeps_entries(caller, 0o700, other));
        let as_zero = Users { caller: 0, ..other };
        assert!(keeps_entries(0, 0o700, as_zero));
    }
}

#[test]
fn only_a_user_namespaces_link_text_gives_its_number() {
    assert_eq!(numbered(b"user:[4026531837]"), Some(INITIAL_USER_NAMESPACE));
    for other in [
        &b"user:[4026531837"[..],
        b"net:[4026531837]",
        b"user:[]",
        b"user:[+4026531837]",
        b"user:[ 4026531837]",
        b"user:[4026531837]\n",
        b"user:[99999999999999999999999]",
        b"",
    ] {
        assert_eq!(
            numbered(other),
            None,
            "{:?}",
            String::from_utf8_lossy(other)
        );
    }
}

#[test]
fn a_new_user_namespace_shows_another_number_than_the_initial_one() {
    let id =
        "child::tests::descriptor::a_new_user_namespace_shows_another_number_than_the_initial_one";
    if !is_child(id) {
        let unshared = ["--user", "--map-root-user"];
        if !unshares(&unshared) {
            return;
        }
        let outcome = ExactChild::spawn_under_through(Launch::spawn, "unshare", &unshared, id, &[])
            .expect("premise: `unshare` starts")
            .finish(Instant::now() + DEADLINE);
        assert!(credited(id, &outcome), "{outcome:?}");
        return;
    }
    report(&entered(id));
    let namespace = user_namespace().expect("premise: `/proc` shows the namespace's link");
    assert_ne!(namespace, INITIAL_USER_NAMESPACE);
    let whole = b"         0          0 4294967295\n";
    assert!(!hosts_root(whole, Some(namespace)));
    let users = Users::read().expect("premise: the fixture reads its users");
    assert!(!users.root);
}

#[test]
fn only_the_whole_range_mapped_onto_itself_reads_as_the_initial_namespace() {
    for whole in [
        &b"         0          0 4294967295\n"[..],
        b"0 0 4294967295\n",
    ] {
        assert!(initial(whole), "{:?}", String::from_utf8_lossy(whole));
    }
    for other in [
        &b"         0       1000          1\n"[..],
        b"         0          0 4294967294\n",
        b"         0          0      65536\n",
        b"         0          1 4294967295\n",
        b"         1          0 4294967295\n",
        b"         0          0          1\n         1          1 4294967294\n",
        b"         0          0 4294967295\n\n",
        b"         0          0 4294967295",
        b"0\t0\t4294967295\n",
        b"0 0 4294967295 0\n",
        b"",
    ] {
        assert!(!initial(other), "{:?}", String::from_utf8_lossy(other));
    }
}

#[test]
fn a_file_system_user_id_agrees_with_the_effective_one_as_unsigned() {
    let high = 3_000_000_000_u32;
    assert!(agree(high.cast_signed(), high));
    assert!(agree(i32::MIN, 1 << 31));
    assert!(agree(1000, 1000));
    assert!(!agree(high.cast_signed(), high + 1));
    assert!(!agree(1000, 1001));
    assert!(!agree(-1, 0));
    assert!(!agree(-1, u32::MAX));
    assert!(agree(-2, 4_294_967_294));
}

#[test]
fn a_scratch_fixture_makes_nothing_under_an_owner_zero_that_is_not_the_hosts_root() {
    let scratch = Scratch::new("zero", &["inner"]);
    let inner = scratch.dir.join("inner");
    fs::DirBuilder::new().mode(0o700).create(&inner).unwrap();
    let info = mount_info().unwrap();
    let read = Users::read().unwrap();
    let slash = standing(Path::new("/")).unwrap();
    assert_eq!(slash.owner, 0, "premise: user 0 owns the root directory");
    let made = Scratch::beneath(&inner, read, &info, "control", &[])
        .map(|control| control.dir.clone())
        .expect("premise: the control stands under the host's own mapping");
    let left = fs::symlink_metadata(&made).map_err(|error| error.kind());
    assert_eq!(left.err(), Some(io::ErrorKind::NotFound), "{made:?}");

    let pinned = UNIX_EPOCH + Duration::from_secs(86_400);
    let held = fs::File::open(&inner).unwrap();
    held.set_modified(pinned)
        .expect("premise: the case sets its directory's time");
    let whole = b"         0          0 4294967295\n";
    for root in [
        hosts_root(
            b"         0       1000          1\n",
            Some(INITIAL_USER_NAMESPACE),
        ),
        hosts_root(whole, Some(INITIAL_USER_NAMESPACE + 0x1000_0431)),
        hosts_root(whole, None),
    ] {
        let planted = Users {
            caller: if read.caller == 0 { 1 } else { read.caller },
            root,
            ..read
        };
        let refused =
            Scratch::beneath(&inner, planted, &info, "refused", &[]).map(|made| made.dir.clone());
        assert_eq!(
            refused,
            Err(format!(
                "premise: \"/\" stands on the way to the scratch root with mode {:o}, owned by \
                 user 0 of a user namespace other than the initial one",
                slash.mode
            ))
        );
    }
    assert_eq!(
        held.metadata().unwrap().modified().unwrap(),
        pinned,
        "an entry was created in the refused directory"
    );
    assert_eq!(fs::read_dir(&inner).unwrap().count(), 0);
}

#[test]
fn the_premise_readers_refuse_a_file_outside_the_process_file_system() {
    let scratch = Scratch::new("type", &["file"]);
    let file = scratch.dir.join("file");
    created(&file, "65534\n");
    let refused = Err(format!(
        "premise: {file:?} is unread: the entry stands outside the process file system"
    ));
    assert_eq!(overflow_user_at(&file), refused);
    assert_eq!(mount_info_at(&file).map(|_| ()), refused.map(|_: u32| ()));
    assert!(overflow_user().is_ok());
    assert!(mount_info().is_ok());
}

#[test]
fn the_scratch_premise_fails_at_the_first_directory_others_can_write() {
    let scratch = Scratch::new("premise", &["open"]);
    let open = scratch.dir.join("open");
    fs::DirBuilder::new().mode(0o700).create(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    let users = Users::read().unwrap();
    assert_eq!(kept_chain(&scratch.dir, users), Ok(()));
    assert_eq!(
        kept_chain(&open.join("below"), users),
        Err(format!(
            "premise: {open:?} stands on the way to the scratch root with mode 40777, owned by \
             the case's user"
        ))
    );
}

const RECORD: [&str; 4] = ["fifo", "long", "full", "link"];

fn padded(length: usize) -> String {
    let matching = "pos:\t0\nflags:\t02000002\nmnt_id:\t4\nino:\t9\nPid:\t123\n";
    format!("{matching}{}", "x".repeat(length - matching.len()))
}

thread_local! {
    static PLACED: RefCell<PathBuf> = RefCell::default();
}

/// The environment variable through which a parent names the working
/// directory of its case's child.
const PLACE: &str = "DESCRIPTOR_CASE_DIRECTORY";

fn placed(launch: &mut Launch) -> io::Result<Launched> {
    PLACED.with_borrow(|dir| launch.env(PLACE, dir).spawn())
}

/// The child enters the working directory its parent names through
/// [`PLACE`].
fn enter_placed() {
    let dir = std::env::var_os(PLACE).expect("premise: the parent names the case's directory");
    std::env::set_current_dir(dir).expect("premise: the child enters the case's directory");
}

thread_local! {
    static HANDED: RefCell<(&'static str, PathBuf)> = RefCell::default();
}

fn handed(launch: &mut Launch) -> io::Result<Launched> {
    HANDED.with_borrow(|(key, path)| launch.env(key, path).spawn())
}

#[test]
fn a_case_creates_nothing_under_a_scratch_root_others_can_write() {
    let id =
        "child::tests::descriptor::a_case_creates_nothing_under_a_scratch_root_others_can_write";
    if is_child(id) {
        report(&entered(id));
        let _scratch = Scratch::new("refused", &[]);
        return;
    }
    let scratch = Scratch::new("root", &["open\nroot"]);
    let open = scratch.dir.join("open\nroot");
    fs::DirBuilder::new().mode(0o700).create(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    // An entry created in `open` or removed from it moves the time pinned
    // here.
    let pinned = UNIX_EPOCH + Duration::from_secs(86_400);
    let held = fs::File::open(&open).unwrap();
    held.set_modified(pinned)
        .expect("premise: the case sets its directory's time");
    HANDED.set(("TMPDIR", open.clone()));
    let outcome = ExactChild::spawn_through(handed, id, &[])
        .unwrap()
        .finish(Instant::now() + DEADLINE);
    let Outcome::Failed { stderr, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    let premise = format!(
        "premise: {open:?} stands on the way to the scratch root with mode 40777, owned by the \
         case's user"
    );
    assert!(stderr.contains(&premise), "{outcome:?}");
    assert_eq!(
        held.metadata().unwrap().modified().unwrap(),
        pinned,
        "an entry was created in the refused root"
    );
    assert_eq!(fs::read_dir(&open).unwrap().count(), 0);
}

/// A blocking read-open of `fifo` would wait for a writer past the
/// 20-second deadline.
#[test]
fn a_record_is_a_regular_files_text_within_the_bound() {
    let id = "child::tests::descriptor::a_record_is_a_regular_files_text_within_the_bound";
    let limit = usize::try_from(FDINFO_LIMIT).unwrap();
    if !is_child(id) {
        let scratch = Scratch::new("record", &RECORD);
        let dir = scratch.dir.clone();
        let [fifo, long, full, link] = RECORD.map(|name| dir.join(name));
        fifo_at(&fifo);
        created(&full, &padded(limit));
        created(&long, &padded(limit + 1));
        symlink(&full, &link).unwrap();
        PLACED.set(dir.clone());
        let outcome = ExactChild::spawn_through(placed, id, &[])
            .unwrap()
            .finish(Instant::now() + Duration::from_secs(20));
        drop(scratch);
        assert!(credited(id, &outcome), "{outcome:?}");
        let left = fs::symlink_metadata(&dir).map_err(|error| error.kind());
        assert_eq!(left.err(), Some(io::ErrorKind::NotFound), "{dir:?}");
        return;
    }
    report(&entered(id));
    enter_placed();
    {
        let [fifo, long, full, link] = RECORD.map(Path::new);
        let dir = fs::File::open(".").unwrap();
        let read = |path: &Path| {
            let name = CString::new(path.as_os_str().as_bytes()).unwrap();
            opened(&dir, &name).and_then(|file| {
                regular(file.as_raw_fd())?;
                bounded(file.as_fd(), FDINFO_LIMIT)
            })
        };
        let text = |error: io::Error| (error.kind(), error.to_string());
        let other_kind = Err((
            io::ErrorKind::InvalidData,
            "the entry is no regular file".to_owned(),
        ));
        assert_eq!(read(fifo).map_err(text), other_kind);
        assert_eq!(
            read(long).map_err(text),
            Err((
                io::ErrorKind::InvalidData,
                format!("the entry is longer than {FDINFO_LIMIT} bytes")
            ))
        );
        let followed = read(link).map_err(|error| error.raw_os_error());
        assert_eq!(followed, Err(Some(libc::ELOOP)));
        assert!(names_pid(&padded(limit + 1), 123));
        assert_eq!(read(full).unwrap(), padded(limit).into_bytes());

        let bytes =
            |root: &fs::File, name: &Path| recorded(root, name, FDINFO_LIMIT).map(|(read, _)| read);
        assert_eq!(bytes(&dir, fifo).map_err(text), other_kind);
        let followed = bytes(&dir, link).map_err(|error| error.raw_os_error());
        assert_eq!(followed, Err(Some(libc::ELOOP)));
        assert_eq!(
            bytes(&dir, full).map_err(text),
            Err((
                io::ErrorKind::InvalidData,
                "the entry stands outside the process file system".to_owned()
            ))
        );
        let table = bytes(&proc(), Path::new("thread-self/fd"));
        assert_eq!(table.map_err(text), other_kind);
    }
}

#[test]
fn a_refusal_of_a_records_content_closes_the_record() {
    let id = "child::tests::descriptor::a_refusal_of_a_records_content_closes_the_record";
    run(id, DEADLINE, || {
        let child = control("stall");
        let fd = descriptor(&child).as_raw_fd();
        let pid = libc::pid_t::try_from(child.id()).unwrap();
        let own = libc::pid_t::try_from(std::process::id()).unwrap();
        let root = proc();
        let numbered = proc_numbers_caller(&root).unwrap();
        let before = open_descriptors();
        for _ in 0..3 {
            check_proc().expect("premise: `/proc` numbers the case");
            let refusals = [
                names_process(&root, fd, pid, numbered.wrapping_add(1)),
                names_process(&root, fd, own, numbered),
                parented(&root, fd, pid, numbered.wrapping_add(1)),
                parented(&root, fd, own, numbered),
            ];
            for refused in refusals {
                let refused = refused.expect_err("a record of another content passes");
                assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            }
        }
        assert_eq!(
            open_descriptors(),
            before,
            "a refusal of a record's content leaves the record open"
        );
        parented(&root, fd, pid, numbered).expect("the case is its child's parent");
        let outcome = child.kill();
        assert!(
            matches!(
                outcome,
                Outcome::Crashed {
                    signal: libc::SIGKILL,
                    ..
                }
            ),
            "{outcome:?}"
        );
    });
}

/// The device check rejects the caller's own process and leaves its
/// descriptor open and unowned.
#[test]
fn a_descriptor_passes_on_the_status_file_system_while_its_process_is_unreleased() {
    let id = "child::tests::descriptor::a_descriptor_passes_on_the_status_file_system_while_its_process_is_unreleased";
    run(id, DEADLINE, || {
        let child = control("stall");
        let fd = descriptor(&child).as_raw_fd();
        let pid = libc::pid_t::try_from(child.id()).unwrap();
        let root = proc();
        let numbered = proc_numbers_caller(&root).unwrap();
        names_process(&root, fd, pid, numbered).unwrap();
        let elsewhere = names_process(&root, fd, pid, numbered.wrapping_add(1)).unwrap_err();
        let own = std::process::id();
        let opened = open_descriptor(own, &root, numbered.wrapping_add(1)).unwrap_err();
        for elsewhere in [elsewhere, opened] {
            assert_eq!(elsewhere.kind(), io::ErrorKind::InvalidData, "{elsewhere}");
            assert!(
                elsewhere.to_string().ends_with(
                    "whose fdinfo stands on another file system than the caller's status"
                ),
                "{elsewhere}"
            );
        }
        let kept = descriptor(&child).try_clone().unwrap();
        send(kept.as_fd(), 0).unwrap();
        waits(kept.as_raw_fd()).unwrap();
        let own = opens(libc::pid_t::try_from(std::process::id()).unwrap());
        let own = RawFd::try_from(own).unwrap();
        assert!(
            own > 0,
            "premise: this process opens a process descriptor for itself: {}",
            io::Error::last_os_error()
        );
        // SAFETY: `own` is the new descriptor that the `pidfd_open` above
        // returned, and this value alone owns it.
        let own = unsafe { OwnedFd::from_raw_fd(own) };
        send(own.as_fd(), 0).unwrap();
        let no_child = waits(own.as_raw_fd()).unwrap_err();
        assert_eq!(no_child.raw_os_error(), Some(libc::ECHILD), "{no_child}");
        let outcome = child.kill();
        assert!(
            matches!(
                outcome,
                Outcome::Crashed {
                    signal: libc::SIGKILL,
                    ..
                }
            ),
            "{outcome:?}"
        );
        let released = send(kept.as_fd(), 0).unwrap_err();
        assert_eq!(released.raw_os_error(), Some(libc::ESRCH), "{released}");
        let reaped = waits(kept.as_raw_fd()).unwrap_err();
        assert_eq!(reaped.raw_os_error(), Some(libc::ECHILD), "{reaped}");
    });
}

#[test]
fn a_record_outside_the_process_file_system_is_refused() {
    let scratch = Scratch::new("proc", &["fdinfo"]);
    let child = control("stall");
    let pid = libc::pid_t::try_from(child.id()).unwrap();
    let matching = format!("pos:\t0\nflags:\t02000002\nmnt_id:\t4\nino:\t9\nPid:\t{pid}\n");
    assert!(
        names_pid(&matching, pid),
        "premise: the fixture names the child"
    );
    created(&scratch.dir.join("fdinfo"), &matching);
    let elsewhere = fs::File::open(&scratch.dir).unwrap();
    let refused = recorded(&elsewhere, Path::new("fdinfo"), FDINFO_LIMIT)
        .map_err(|error| (error.kind(), error.to_string()));
    assert_eq!(
        refused,
        Err((
            io::ErrorKind::InvalidData,
            "the entry stands outside the process file system".to_owned()
        ))
    );
    let genuine = format!("thread-self/fdinfo/{}", descriptor(&child).as_raw_fd());
    let (read, _) = recorded(&proc(), Path::new(&genuine), FDINFO_LIMIT).unwrap();
    assert!(names_pid(&String::from_utf8(read).unwrap(), pid));
}

type Recorded = io::Result<(Vec<u8>, u64)>;

#[repr(C)]
struct Marked {
    aligned: [libc::statfs; 0],
    bytes: [u8; size_of::<libc::statfs>()],
}

/// `stained` writes the process file system's type across 512 words of the
/// stack below its caller so the next call can reuse those words.
#[inline(never)]
fn stained() {
    std::hint::black_box([libc::PROC_SUPER_MAGIC; 512]);
}

/// [`of_child`] owns a process descriptor of a child of the caller and
/// refuses the caller's own process, which no wait finds. [`of_process`]
/// owns a process descriptor of the caller's own process. Behind a filter
/// that answers `pidfd_open` with 0, each refuses the value and descriptor
/// 0 stays the file it was. An error of the read of `/proc` carries no OS
/// error code, so a caller reads `ESRCH` as `pidfd_open`'s own answer.
/// The refused open of the caller's own process
/// leaves its descriptor open and unowned, and the filter binds the case's
/// thread, so the case runs alone in a child process.
#[test]
fn each_open_owns_a_value_only_once_it_names_its_process() {
    let id = "child::tests::descriptor::each_open_owns_a_value_only_once_it_names_its_process";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        let child = stalled.id();
        let own = std::process::id();
        let root = proc();
        let numbered = proc_numbers_caller(&root).expect("premise: `/proc` numbers the case");
        let names = |held: &OwnedFd, process: u32| {
            let pid = libc::pid_t::try_from(process).unwrap();
            names_process(&root, held.as_raw_fd(), pid, numbered)
        };

        let held = of_child(child).expect("a child's process descriptor is owned");
        names(&held, child).expect("the descriptor names the child");
        waits(held.as_raw_fd()).expect("a wait finds the child through the descriptor");
        let named = of_process(own).expect("a process descriptor of this process is owned");
        names(&named, own).expect("the descriptor names this process");
        let no_child = of_child(own).expect_err("this process is a child of itself");
        assert!(
            no_child
                .to_string()
                .contains(&format!("through which no wait finds process {own}")),
            "{no_child}"
        );

        for refused in [of_child(0), of_process(0), of_process(u32::MAX)] {
            let refused = refused.expect_err("an ID of no one process gives a descriptor");
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
            assert_eq!(refused.raw_os_error(), None, "{refused}");
        }

        let before = descriptor_zero();
        answered(&[libc::SYS_pidfd_open], libc::SECCOMP_RET_ERRNO);
        for refused in [of_child(child), of_process(child), of_process(own)] {
            let refused = refused.expect_err("a `pidfd_open` that returns 0 is owned");
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            assert_eq!(
                refused.to_string(),
                "`pidfd_open` returned 0, which is refused as a descriptor number"
            );
        }
        assert_eq!(
            descriptor_zero(),
            before,
            "a refused open closed or replaced descriptor 0"
        );

        let unread = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::ESRCH).unwrap();
        answered(&[libc::SYS_openat2], unread);
        for refused in [of_child(child), of_process(own)] {
            let refused = refused.expect_err("an unread `/proc` gives a descriptor");
            assert_eq!(refused.raw_os_error(), None, "{refused}");
            assert!(
                refused.to_string().starts_with("check `/proc`: "),
                "{refused}"
            );
        }

        drop((held, named));
        let outcome = stalled.kill();
        assert!(
            matches!(
                outcome,
                Outcome::Crashed {
                    signal: libc::SIGKILL,
                    ..
                }
            ),
            "{outcome:?}"
        );
    });
}

/// The seccomp filter returns 0 for `fstatfs` and leaves the output buffer
/// unchanged. The filter binds the case's thread, so the case runs alone in
/// a child process.
/// `black_box` discourages inlining of `in_proc`, so its
/// `statfs` storage can reuse the stack words that `stained` wrote.
#[test]
fn a_statfs_answer_that_writes_nothing_is_refused() {
    let id = "child::tests::descriptor::a_statfs_answer_that_writes_nothing_is_refused";
    run(id, DEADLINE, || {
        let root = proc();
        let outside = fs::File::open(std::env::current_exe().unwrap()).unwrap();
        let inside = fs::File::open("/proc/thread-self/comm").unwrap();
        let check: fn(RawFd) -> io::Result<()> = std::hint::black_box(in_proc);
        let refused = |file: &fs::File| {
            stained();
            check(file.as_raw_fd()).map_err(|error| (error.kind(), error.to_string()))
        };
        let elsewhere = Err((
            io::ErrorKind::InvalidData,
            "the entry stands outside the process file system".to_owned(),
        ));
        assert_eq!(
            refused(&inside),
            Ok(()),
            "premise: `/proc` shows the thread's name"
        );
        assert_eq!(
            refused(&outside),
            elsewhere,
            "premise: the test executable stands outside the process file system"
        );

        answered(&[libc::SYS_fstatfs], libc::SECCOMP_RET_ERRNO);
        let mut marked = Marked {
            aligned: [],
            bytes: [0xa5; size_of::<libc::statfs>()],
        };
        // SAFETY: `inside` keeps its descriptor open across the call, and
        // `marked` provides writable storage the size of one `statfs`.
        let answer = unsafe { libc::fstatfs(inside.as_raw_fd(), (&raw mut marked).cast()) };
        assert_eq!(
            (answer, marked.bytes),
            (0, [0xa5; size_of::<libc::statfs>()]),
            "premise: the filter answers `fstatfs` with 0 and nothing is written"
        );

        assert_eq!(refused(&outside), elsewhere);
        assert_eq!(refused(&inside), elsewhere);
        let through: fn(&fs::File, &Path, u64) -> Recorded = std::hint::black_box(recorded);
        stained();
        let status = through(&root, Path::new("thread-self/status"), STATUS_LIMIT)
            .map(|_| ())
            .map_err(|error| (error.kind(), error.to_string()));
        assert_eq!(status, elsewhere);
        let table = record(&root, Path::new("thread-self/fd"), FDINFO_LIMIT)
            .map(|_| ())
            .map_err(|error| (error.kind(), error.to_string()));
        let other_kind = Err((
            io::ErrorKind::InvalidData,
            "the entry is no regular file".to_owned(),
        ));
        assert_eq!(table, other_kind);
    });
}

#[test]
fn a_bounded_read_repeats_an_interrupted_call() {
    let id = "child::tests::descriptor::a_bounded_read_repeats_an_interrupted_call";
    run(id, DEADLINE, || {
        // SAFETY: All-zero bytes form a valid `sigaction` with an empty
        // mask and no flags.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = interrupted as extern "C" fn(libc::c_int) as libc::sighandler_t;
        // SAFETY: `sigaction` reads `action`, which lives through the call,
        // and takes a null pointer for the former action. The handler
        // calls one atomic add.
        let installed =
            unsafe { libc::sigaction(libc::SIGUSR1, &raw const action, std::ptr::null_mut()) };
        assert_eq!(installed, 0, "premise: the case installs a handler");
        let reader = Thread::this();
        let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
        let (text, sent) = std::thread::scope(|scope| {
            let writer = scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                // SAFETY: `joining` joins `writer` before the reading
                // thread leaves the scope, on return and on unwind, so
                // `reader` names a live thread through `pthread_kill`.
                let sent = unsafe { reader.interrupt() };
                std::thread::sleep(Duration::from_millis(300));
                write.write_all(b"whole").unwrap();
                sent
            });
            joining(writer, || {
                bounded(read.as_fd(), 64).map_err(|error| error.kind())
            })
        });
        assert_eq!(sent, 0, "premise: the signal is sent");
        assert_eq!(
            INTERRUPTS.load(Ordering::SeqCst),
            1,
            "premise: the handler ran once"
        );
        assert_eq!(text, Ok(b"whole".to_vec()));
    });
}

#[test]
fn a_bounded_read_goes_on_behind_a_short_read() {
    let pieces = |limit: u64| {
        let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
        let writer = std::thread::spawn(move || {
            for piece in [&b"abc"[..], b"def", b"ghi"] {
                let _ = write.write_all(piece);
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let text = bounded(read.as_fd(), limit).map_err(|error| error.to_string());
        drop(read);
        writer.join().unwrap();
        text
    };
    assert_eq!(pieces(64), Ok(b"abcdefghi".to_vec()));
    assert_eq!(pieces(9), Ok(b"abcdefghi".to_vec()));
    assert_eq!(
        pieces(8),
        Err("the entry is longer than 8 bytes".to_owned())
    );
}

#[test]
fn a_bounded_read_stops_one_byte_past_its_bound() {
    let scratch = Scratch::new("bound", &["long"]);
    let long = scratch.dir.join("long");
    created(&long, &"x".repeat(3 * 4096 + 100));
    for limit in [5000_u64, 4096, 4095, 1] {
        let mut file = fs::File::open(&long).unwrap();
        let refused =
            bounded(file.as_fd(), limit).map_err(|error| (error.kind(), error.to_string()));
        assert_eq!(
            refused,
            Err((
                io::ErrorKind::InvalidData,
                format!("the entry is longer than {limit} bytes")
            ))
        );
        assert_eq!(
            file.stream_position().unwrap(),
            limit + 1,
            "a read bounded at {limit} bytes moves the file's offset past the bound's next byte"
        );
    }
}

#[test]
fn record_refuses_an_entry_one_byte_past_its_bound() {
    let (root, comm) = (proc(), Path::new("thread-self/comm"));
    let (name, _) =
        recorded(&root, comm, 16).expect("premise: `/proc` shows the calling thread's name");
    let length = u64::try_from(name.len()).unwrap();
    assert!(length > 0, "premise: the name's entry holds a byte");
    let (read, _) = recorded(&root, comm, length).unwrap();
    assert_eq!(read, name);
    let refused =
        recorded(&root, comm, length - 1).map_err(|error| (error.kind(), error.to_string()));
    assert_eq!(
        refused,
        Err((
            io::ErrorKind::InvalidData,
            format!("the entry is longer than {} bytes", length - 1)
        ))
    );
}

#[test]
fn the_held_root_is_opened_as_a_path() {
    let root = proc();
    let entry = format!("thread-self/fdinfo/{}", root.as_raw_fd());
    let (info, _) = recorded(&root, Path::new(&entry), FDINFO_LIMIT).unwrap();
    let info = String::from_utf8(info).unwrap();
    let flags = info
        .lines()
        .find_map(|line| line.strip_prefix("flags:\t"))
        .and_then(|flags| libc::c_int::from_str_radix(flags, 8).ok())
        .unwrap_or_else(|| panic!("premise: the record holds the open's flags: {info}"));
    assert_eq!(flags & libc::O_PATH, libc::O_PATH, "{flags:#o}");
    assert_eq!(flags & libc::O_DIRECTORY, libc::O_DIRECTORY, "{flags:#o}");
}

#[test]
fn record_refuses_a_link_of_the_process_file_system() {
    let link = fs::symlink_metadata("/proc/self").expect("premise: `/proc` shows the process");
    assert!(link.is_symlink(), "premise: the entry is a link");
    let refused =
        recorded(&proc(), Path::new("self"), FDINFO_LIMIT).map_err(|error| error.raw_os_error());
    assert_eq!(refused, Err(Some(libc::ELOOP)));
}

fn named_outside_utf8() {
    std::thread::scope(|scope| {
        let renamed = scope.spawn(|| {
            let name = b"\xff\0";
            let unused: libc::c_ulong = 0;
            let named: libc::c_ulong = name.as_ptr() as usize as libc::c_ulong;
            // SAFETY: `name` is NUL-terminated and lives through the call,
            // which copies at most 16 bytes of it.
            let named = unsafe { libc::prctl(libc::PR_SET_NAME, named, unused, unused, unused) };
            assert_eq!(
                named,
                0,
                "premise: a thread renames itself: {}",
                io::Error::last_os_error()
            );
            let root = proc();
            let (status, _) = recorded(&root, Path::new("thread-self/status"), STATUS_LIMIT)
                .expect("premise: `/proc` shows the thread's status");
            assert!(
                String::from_utf8(status).is_err(),
                "premise: the thread's status holds its name's byte"
            );
            proc_numbers_caller(&root).map(|_| ())
        });
        renamed.join().unwrap().unwrap();
    });
}

#[test]
fn a_status_with_a_name_outside_utf8_passes_the_namespace_check() {
    named_outside_utf8();
}

#[test]
fn a_thread_names_itself_under_a_read_only_proc() {
    let id = "child::tests::descriptor::a_thread_names_itself_under_a_read_only_proc";
    if !is_child(id) {
        if !mount_namespace() {
            return;
        }
        let outcome = ExactChild::spawn_under_through(Launch::spawn, "unshare", &MOUNTING, id, &[])
            .expect("premise: `unshare` starts")
            .finish(Instant::now() + DEADLINE);
        assert!(credited(id, &outcome), "{outcome:?}");
        println!("body ran {id}");
        return;
    }
    report(&entered(id));
    let mount = format!("{} ", mount_id(Path::new("/proc")).unwrap());
    let options = || {
        let info = mount_info().unwrap();
        let record = info
            .split(|byte| *byte == b'\n')
            .find(|line| line.starts_with(mount.as_bytes()))
            .expect("premise: the mount of `/proc` has a record");
        let options = record.split(|byte| *byte == b' ').nth(5).unwrap();
        String::from_utf8_lossy(options).into_owned()
    };
    let kept = options();
    let kept = kept.split(',').map(|option| match option {
        "nosuid" => libc::MS_NOSUID,
        "nodev" => libc::MS_NODEV,
        "noexec" => libc::MS_NOEXEC,
        "noatime" => libc::MS_NOATIME,
        "nodiratime" => libc::MS_NODIRATIME,
        "relatime" => libc::MS_RELATIME,
        _ => 0,
    });
    let read_only = libc::MS_REMOUNT | libc::MS_BIND | libc::MS_RDONLY;
    let read_only = kept.fold(read_only, |all, one| all | one);
    mounted(Path::new("proc"), Path::new("/proc"), c"", read_only);
    let now = options();
    assert!(
        now.split(',').any(|option| option == "ro"),
        "premise: `/proc` is mounted read-only: {now}"
    );
    named_outside_utf8();
}

const PROBE: (Duration, Duration) = (Duration::from_secs(15), Duration::from_secs(5));

/// On early return, `KeptReader` transfers the probe's stderr reader handle
/// to [`READERS`].
struct KeptReader(Option<std::thread::JoinHandle<()>>);

impl Drop for KeptReader {
    fn drop(&mut self) {
        if let Some(reader) = self.0.take() {
            READERS.keep_and_join_finished([reader], forget_payload);
        }
    }
}

fn probed(program: &Path, unshared: &[&str], bounds: (Duration, Duration)) -> Result<bool, String> {
    let (ends, killed) = bounds;
    let mut probe = Command::new("timeout")
        .arg(format!("--kill-after={}s", killed.as_secs()))
        .arg(format!("{}s", ends.as_secs()))
        .arg(program)
        .args(unshared)
        .arg("true")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("premise: `timeout` starts: {error}"))?;
    let mut pipe = probe
        .stderr
        .take()
        .expect("the probe's standard error is piped");
    let (told, read) = std::sync::mpsc::channel();
    let mut reader = KeptReader(Some(std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = pipe.read_to_end(&mut text);
        let _ = told.send(text);
    })));
    let until = Instant::now() + ends + killed + killed;
    let status = loop {
        let polled = probe
            .try_wait()
            .map_err(|error| format!("premise: the probe of {program:?} is waited for: {error}"))?;
        if let Some(status) = polled {
            break status;
        }
        if Instant::now() >= until {
            let _ = probe.kill();
            let _ = probe.wait();
            return Err(format!(
                "premise: the probe of {program:?} ends inside its bound"
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let refusal = read
        .recv_timeout(until.saturating_duration_since(Instant::now()))
        .map_err(|_| {
            format!("premise: the output of the probe of {program:?} closes inside its bound")
        })?;
    if let Some(sent) = reader.0.take() {
        forget_payload(sent.join());
    }
    let refusal = String::from_utf8_lossy(&refusal);
    match status.code() {
        Some(0) => Ok(true),
        Some(1 | 127) => {
            eprintln!(
                "not run: `unshare {}` makes no namespace on this host: {}",
                unshared.join(" "),
                refusal.trim()
            );
            Ok(false)
        }
        _ => Err(format!(
            "premise: the probe of {program:?} exits with 0, 1 or 127: {status}: {}",
            refusal.trim()
        )),
    }
}

fn unshares(unshared: &[&str]) -> bool {
    probed(Path::new("unshare"), unshared, PROBE).unwrap_or_else(|premise| panic!("{premise}"))
}

#[test]
fn the_probe_fails_inside_its_bound_behind_a_program_that_outlives_its_signal() {
    let scratch = Scratch::new("probe", &[]);
    let detached = detaches();
    let bounds = (Duration::from_secs(1), Duration::from_secs(1));
    // `sh` reads each program from its argument, so the case starts no file that it wrote.
    let shell = Path::new("sh");
    let stubborn = "trap '' TERM\nsetsid sleep 30 &\nsleep 30\n";
    let began = Instant::now();
    let told = probed(shell, &["-c", stubborn], bounds);
    let took = began.elapsed();
    assert_eq!(
        told,
        Err(format!(
            "premise: the output of the probe of {shell:?} closes inside its bound"
        ))
    );
    assert!(took < Duration::from_secs(10), "{took:?}");

    let refusing = "echo refused >&2\nexit 1\n";
    assert_eq!(probed(shell, &["-c", refusing], bounds), Ok(false));
    let odd = "echo odd >&2\nexit 2\n";
    assert_eq!(
        probed(shell, &["-c", odd], bounds),
        Err(format!(
            "premise: the probe of {shell:?} exits with 0, 1 or 127: exit status: 2: odd"
        ))
    );
    assert_eq!(probed(Path::new("true"), &[], bounds), Ok(true));
    assert_eq!(probed(&scratch.dir.join("absent"), &[], bounds), Ok(false));
    assert_eq!(detaches() - detached, 0, "a probe detaches its reader");
}

/// The case's child runs under `unshare` in a new PID namespace with its
/// parent's `/proc` still mounted, so its status there holds two IDs. Each
/// refused open or check preserves the thread's descriptor table.
/// Where the probe of `unshare` exits with 1 or 127, `unshares` prints
/// `not run:` and the case returns before it starts its child.
#[test]
fn an_open_fails_where_proc_numbers_another_namespace() {
    let id = "child::tests::descriptor::an_open_fails_where_proc_numbers_another_namespace";
    if is_child(id) {
        report(&entered(id));
        let own = std::process::id();
        let before = open_descriptors();
        let refusals = [
            of_process(own).map(drop),
            of_child(own).map(drop),
            check_proc().map(drop),
            of_process(own).map(drop),
        ];
        assert_eq!(
            open_descriptors(),
            before,
            "a refusal of the PID namespace leaves a descriptor open"
        );
        for refused in refusals {
            let Err(error) = refused else {
                panic!("an open succeeds under a `/proc` of another PID namespace");
            };
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
            assert!(
                error.to_string().starts_with(
                    "check `/proc`: `/proc` numbers processes in another PID namespace"
                ),
                "{error}"
            );
        }
        return;
    }
    let unshared = ["--user", "--map-root-user", "--pid", "--kill-child"];
    if !unshares(&unshared) {
        return;
    }
    let outcome = ExactChild::spawn_under_through(Launch::spawn, "unshare", &unshared, id, &[])
        .expect("premise: `unshare` starts")
        .finish(Instant::now() + DEADLINE);
    assert!(credited(id, &outcome), "{outcome:?}");
}

fn mounted(source: &Path, target: &Path, kind: &std::ffi::CStr, flags: libc::c_ulong) {
    let [from, onto] =
        [source, target].map(|path| CString::new(path.as_os_str().as_bytes()).unwrap());
    // SAFETY: `from`, `onto` and `kind` are NUL-terminated and valid
    // through the call, and the data pointer is null.
    let bound = unsafe {
        libc::mount(
            from.as_ptr(),
            onto.as_ptr(),
            kind.as_ptr(),
            flags,
            std::ptr::null(),
        )
    };
    assert_eq!(
        bound,
        0,
        "premise: the case mounts {source:?} over {target:?}: {}",
        io::Error::last_os_error()
    );
}

fn bound(source: &str, target: &str) {
    mounted(Path::new(source), Path::new(target), c"", libc::MS_BIND);
}

const MOUNTING: [&str; 3] = ["--user", "--map-root-user", "--mount"];

fn mount_namespace() -> bool {
    let made = unshares(&MOUNTING);
    assert!(
        made || std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
        "not run where KESTRIKE_REQUIRE_BODY requires the case's body"
    );
    made
}

fn kind_at(dir: &Path, mounts: &[Mount]) -> Option<String> {
    let id = mount_id(dir).ok()?;
    let mut records = mounts.iter().filter(|mount| mount.id == id);
    records.next().map(|mount| mount.kind.clone())
}

#[test]
fn a_directory_takes_the_kind_of_the_mount_it_stands_on() {
    let id = "child::tests::descriptor::a_directory_takes_the_kind_of_the_mount_it_stands_on";
    if !is_child(id) {
        let scratch = Scratch::new("stack", &["a"]);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(scratch.dir.join("a"))
            .unwrap();
        if !mount_namespace() {
            return;
        }
        PLACED.set(scratch.dir.clone());
        let outcome = ExactChild::spawn_under_through(placed, "unshare", &MOUNTING, id, &[])
            .expect("premise: `unshare` starts")
            .finish(Instant::now() + DEADLINE);
        assert!(credited(id, &outcome), "{outcome:?}");
        println!("body ran {id}");
        return;
    }
    report(&entered(id));
    enter_placed();
    let a = std::env::current_dir().unwrap().join("a");
    let hidden = a.join("random");
    let table = || mounts(&mount_info().unwrap()).unwrap();
    mounted(Path::new("tmpfs"), &a, c"tmpfs", 0);
    fs::DirBuilder::new().mode(0o700).create(&hidden).unwrap();
    mounted(Path::new("tmpfs"), &hidden, c"tmpfs", 0);
    let before = table();
    assert_eq!(kind_at(&hidden, &before).as_deref(), Some("tmpfs"));
    assert_eq!(local_chain(&hidden, &before), Ok(()));

    mounted(Path::new("/proc/sys/kernel"), &a, c"", libc::MS_BIND);
    let after = table();
    assert_eq!(kind_at(&hidden, &after).as_deref(), Some("proc"));
    assert_eq!(
        local_chain(&hidden, &after),
        Err(format!(
            "premise: {a:?} stands on the way to the scratch root on a file system of kind \
             \"proc\", and the fixture admits the kinds {LOCAL:?}"
        ))
    );
}

#[test]
fn a_record_on_another_mount_is_refused() {
    let id = "child::tests::descriptor::a_record_on_another_mount_is_refused";
    if !is_child(id) {
        if !mount_namespace() {
            return;
        }
        let outcome = ExactChild::spawn_under_through(Launch::spawn, "unshare", &MOUNTING, id, &[])
            .expect("premise: `unshare` starts")
            .finish(Instant::now() + DEADLINE);
        assert!(credited(id, &outcome), "{outcome:?}");
        println!("body ran {id}");
        return;
    }
    report(&entered(id));
    let root = proc();
    let child = control("stall");
    let pid = libc::pid_t::try_from(child.id()).unwrap();
    let numbered = proc_numbers_caller(&root).unwrap();
    let held = descriptor(&child).as_raw_fd();
    let entry = format!("thread-self/fdinfo/{held}");
    names_process(&root, held, pid, numbered).unwrap();

    let leader = format!("/proc/self/task/{}/fdinfo", std::process::id());
    bound(&leader, "/proc/thread-self/fdinfo");
    let by_path = fs::File::open(format!("/proc/{entry}")).unwrap();
    assert_eq!(
        regular(by_path.as_raw_fd()).ok(),
        Some(numbered),
        "premise: the mounted record stands on the device of the caller's status"
    );
    in_proc(by_path.as_raw_fd())
        .expect("premise: the mounted record is of the process file system");
    let text = String::from_utf8(bounded(by_path.as_fd(), FDINFO_LIMIT).unwrap()).unwrap();
    assert!(
        names_pid(&text, pid),
        "premise: the mounted record names the child: {text}"
    );

    let crossed = recorded(&root, Path::new(&entry), FDINFO_LIMIT).map(|(read, _)| read);
    assert_eq!(
        crossed.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EXDEV))
    );
    let refused = names_process(&root, held, pid, numbered).unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::CrossesDevices, "{refused}");

    bound("/proc/self/status", "/proc/thread-self/status");
    let unread = proc_numbers_caller(&root).unwrap_err();
    assert_eq!(unread.kind(), io::ErrorKind::CrossesDevices, "{unread}");
    let opened = of_process(std::process::id());
    let Err(error) = opened else {
        panic!("an open succeeds where a mount stands over the caller's status");
    };
    assert_eq!(error.kind(), io::ErrorKind::CrossesDevices, "{error}");

    let outcome = child.kill();
    assert!(
        matches!(
            outcome,
            Outcome::Crashed {
                signal: libc::SIGKILL,
                ..
            }
        ),
        "{outcome:?}"
    );
}

fn descriptor_limit() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes `limit`, storage for one `rlimit`.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) };
    assert_eq!(read, 0, "premise: the case reads its descriptor limit");
    limit
}

/// `COUNTED` caps the soft `RLIMIT_NOFILE` limit for leak-case children.
const COUNTED: libc::rlim_t = 1 << 12;

/// `counted_limit` sets the soft limit of `RLIMIT_NOFILE` to [`COUNTED`],
/// or to the hard limit where that is lower, and returns it. While the
/// returned limit applies, the kernel assigns each newly opened or
/// duplicated descriptor a number below it.
fn counted_limit() -> RawFd {
    let mut limit = descriptor_limit();
    let counted = limit.rlim_max.min(COUNTED);
    if limit.rlim_cur != counted {
        limit.rlim_cur = counted;
        // SAFETY: `setrlimit` reads `limit`, which lives through the call.
        let set = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit) };
        assert_eq!(set, 0, "premise: the case sets its soft descriptor limit");
    }
    RawFd::try_from(counted).expect("the counted limit fits a descriptor number")
}

/// The scan covers every number the kernel can assign while
/// [`counted_limit`] applies, at most [`COUNTED`] numbers. A descriptor
/// opened at a higher number before the first count is outside every
/// count. Each probe is one `fcntl` call, so the count works where a mount
/// hides `/proc`.
fn held_numbers() -> usize {
    let limit = counted_limit();
    // SAFETY: `F_GETFD` takes a descriptor number by value and returns
    // `EBADF` for an unassigned one.
    let open = |number: &RawFd| unsafe { libc::fcntl(*number, libc::F_GETFD, 0) } != -1;
    (0..limit).filter(open).count()
}

/// Capping the soft limit bounds each count to at most [`COUNTED`] `fcntl`
/// calls.
#[test]
fn a_count_of_held_numbers_probes_a_range_the_case_bounds() {
    let id = "child::tests::descriptor::a_count_of_held_numbers_probes_a_range_the_case_bounds";
    run(id, DEADLINE, || {
        let mut limit = descriptor_limit();
        limit.rlim_cur = limit.rlim_max;
        // SAFETY: `setrlimit` reads `limit`, which lives through the call.
        let lifted = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit) };
        assert_eq!(lifted, 0, "premise: the case lifts its soft limit");
        held_numbers();
        let probed = descriptor_limit().rlim_cur;
        assert!(
            probed <= COUNTED,
            "a count probes the {probed} numbers below the host's limit"
        );
    });
}

/// A leak case compares two counts, so the count must change for a
/// descriptor at any number the kernel can give. The case places one at
/// the highest such number because a plain open takes the lowest free
/// number.
#[test]
fn the_count_of_held_numbers_holds_the_highest_number_the_limit_admits() {
    let id = "child::tests::descriptor::the_count_of_held_numbers_holds_the_highest_number_the_limit_admits";
    run(id, DEADLINE, || {
        let highest = counted_limit() - 1;
        let (read, _write) = io::pipe().expect("premise: the case makes a pipe");
        let before = held_numbers();
        // SAFETY: `F_DUPFD_CLOEXEC` takes the descriptor and the least
        // number by value.
        let high = unsafe { libc::fcntl(read.as_raw_fd(), libc::F_DUPFD_CLOEXEC, highest) };
        assert_eq!(
            high,
            highest,
            "premise: the pipe is duplicated at the limit's highest number: {}",
            io::Error::last_os_error()
        );
        assert_eq!(
            held_numbers(),
            before + 1,
            "the count misses descriptor {high}"
        );
        // SAFETY: `high` is the descriptor the duplication just returned,
        // which this case alone holds.
        drop(unsafe { OwnedFd::from_raw_fd(high) });
        assert_eq!(
            held_numbers(),
            before,
            "the count holds the closed descriptor {high}"
        );
    });
}

fn under_mounts(id: &str, case: impl FnOnce()) {
    if is_child(id) {
        report(&entered(id));
        case();
        return;
    }
    if !mount_namespace() {
        return;
    }
    let outcome = ExactChild::spawn_under_through(Launch::spawn, "unshare", &MOUNTING, id, &[])
        .expect("premise: `unshare` starts")
        .finish(Instant::now() + DEADLINE);
    assert!(credited(id, &outcome), "{outcome:?}");
    println!("body ran {id}");
}

const ROUNDS: usize = 16;

#[test]
fn a_refused_root_or_record_leaves_no_descriptor_open() {
    let id = "child::tests::descriptor::a_refused_root_or_record_leaves_no_descriptor_open";
    under_mounts(id, || {
        let own = std::process::id();
        let root = proc();
        let before = held_numbers();
        for _ in 0..ROUNDS {
            let long = record(&root, Path::new("thread-self/status"), 8).unwrap_err();
            assert_eq!(
                (long.kind(), long.to_string()),
                (
                    io::ErrorKind::InvalidData,
                    "the entry is longer than 8 bytes".to_owned()
                )
            );
            let table = record(&root, Path::new("thread-self/fd"), FDINFO_LIMIT).unwrap_err();
            assert_eq!(table.to_string(), "the entry is no regular file");
        }
        assert_eq!(
            held_numbers(),
            before,
            "{ROUNDS} refusals of a record's kind and length left records open"
        );
        drop(root);

        mounted(Path::new("none"), Path::new("/proc"), c"tmpfs", 0);
        let before = held_numbers();
        for _ in 0..ROUNDS {
            let refusals = [
                check_proc().map(drop),
                of_process(own).map(drop),
                of_child(own).map(drop),
            ];
            for refused in refusals {
                let refused = refused.expect_err("an open passes a `/proc` that is a tmpfs");
                assert_eq!(
                    (refused.kind(), refused.to_string()),
                    (
                        io::ErrorKind::InvalidData,
                        "check `/proc`: the entry stands outside the process file system"
                            .to_owned()
                    )
                );
            }
        }
        assert_eq!(
            held_numbers(),
            before,
            "{ROUNDS} refusals of a `/proc` outside the process file system left roots open"
        );
    });
}

fn same_pipe(held: RawFd, write: &mut io::PipeWriter, was: (u64, u64)) -> bool {
    // SAFETY: `stat` holds integers alone, so all-zero bytes are a value
    // of it.
    let mut found: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `fstat` takes `held` by value and writes `found`, storage
    // for one `stat`.
    let read = unsafe { libc::fstat(held, &raw mut found) };
    let mut byte = [0_u8; 1];
    let sent = write.write_all(b"p").is_ok();
    // SAFETY: `byte` provides writable storage for one byte throughout the
    // `read` call.
    let got = unsafe { libc::read(held, byte.as_mut_ptr().cast(), 1) };
    read == 0 && (found.st_dev, found.st_ino) == was && sent && got == 1 && byte == *b"p"
}

fn free_number() -> Option<RawFd> {
    let limit = RawFd::try_from(descriptor_limit().rlim_cur).unwrap_or(RawFd::MAX);
    (0..limit).find(|number| closed(*number))
}

/// Whether no descriptor stands at `number`.
fn closed(number: RawFd) -> bool {
    // SAFETY: `F_GETFD` takes a descriptor number by value and returns
    // `EBADF` for an unassigned one.
    let flags = unsafe { libc::fcntl(number, libc::F_GETFD, 0) };
    flags == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EBADF)
}

/// The module owns the number an open returns ahead of its checks, so a
/// number that reads as another file than the opened name is closed with
/// the refusal. A listener answers the open of a record, and then the
/// open of `/proc`, with the number of a pipe the case holds: each
/// refusal names the number and leaves no descriptor at it.
///
/// Each listener's filter stays on the thread, so the test exercises
/// `openat2` before installing the `openat` filter.
#[test]
fn an_open_answered_with_a_held_number_is_refused_and_that_number_closed() {
    use std::os::fd::IntoRawFd;
    let id = "child::tests::descriptor::an_open_answered_with_a_held_number_is_refused_and_that_number_closed";
    run(id, DEADLINE, || {
        check_proc().expect("premise: `/proc` numbers the case");
        let root_flags = (libc::BPF_JEQ, u32::try_from(ROOT_FLAGS).unwrap());
        let mut root_open = comparison(
            libc::SYS_openat,
            2,
            root_flags,
            libc::SECCOMP_RET_USER_NOTIF,
            libc::SECCOMP_RET_ALLOW,
        );
        let answers = [
            (libc::SYS_openat2, "read the caller's status in `/proc`: "),
            (libc::SYS_openat, ""),
        ];
        for (call, reading) in answers {
            let (read, _write) = io::pipe().expect("premise: the case makes a pipe");
            let held = read.into_raw_fd();
            let listener = if call == libc::SYS_openat {
                listener(&mut root_open)
            } else {
                listened(call)
            };
            let forger = answering(id, listener, call, 1, move |_| {
                Ok(Some(value(i64::from(held))))
            });
            let refused = check_proc().expect_err("a pipe passes as an entry of `/proc`");
            let left = closed(held);
            forger.join().unwrap().unwrap();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let text = refused.to_string();
            let told = format!("returned {held}, which is another file than the name gives");
            assert!(
                text.starts_with(&format!("check `/proc`: {reading}the open of "))
                    && text.ends_with(&told),
                "{text}"
            );
            assert!(
                left,
                "the refusal of call {call}'s answer left the returned number {held} open"
            );
        }
    });
}

#[test]
fn an_open_whose_descriptor_probe_is_refused_leaves_no_descriptor_at_its_number() {
    let id = "child::tests::descriptor::an_open_whose_descriptor_probe_is_refused_leaves_no_descriptor_at_its_number";
    run(id, DEADLINE, || {
        let root = proc();
        let (read, _write) = io::pipe().expect("premise: the case makes a pipe");
        let reserved = read
            .try_clone()
            .expect("premise: the case duplicates the pipe");
        let taken = reserved.as_raw_fd();
        let query = [
            Arg::Low {
                index: 0,
                word: taken.cast_unsigned(),
            },
            Arg::Low {
                index: 1,
                word: libc::F_GETFD.cast_unsigned(),
            },
        ];
        let filter = reporting(&[(libc::SYS_fcntl, &query)]);
        let forged = Arc::new(Mutex::new(None::<libc::seccomp_notif_resp>));
        let forges = Arc::clone(&forged);
        let attended = attending_after(id, filter, move |_| {
            let mut forged = forges.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(forged.take().unwrap_or_else(continued))
        });
        drop(reserved);
        assert_eq!(
            free_number(),
            Some(taken),
            "premise: the next open takes the number the case reserved"
        );
        let probed = |answer: Option<libc::seccomp_notif_resp>| {
            *forged.lock().unwrap_or_else(PoisonError::into_inner) = answer;
            let held = opened(&root, c"thread-self/status");
            let number = held.as_ref().map(AsRawFd::as_raw_fd);
            (number.map_err(io::Error::kind), closed(taken))
        };
        let refused = (Err(io::ErrorKind::InvalidData), true);
        let rows = [
            (
                "answered below the error range",
                probed(Some(value(BELOW_ERRORS))),
                refused,
            ),
            (
                "failed with `EIO`",
                probed(Some(failure(libc::EIO))),
                refused,
            ),
            ("answered by the kernel", probed(None), (Ok(taken), false)),
        ];
        assert_eq!(attended.ended(), Ok(()));
        let wrong: Vec<_> = rows
            .iter()
            .filter(|(_, given, wanted)| given != wanted)
            .collect();
        assert!(
            wrong.is_empty(),
            "by the rows (the `F_GETFD` probe of the opened number {taken}, given, wanted), each \
             the open's result beside whether the number is closed behind it: {wrong:#?}"
        );
    });
}

#[test]
fn an_open_answered_with_a_number_that_names_no_descriptor_adopts_nothing() {
    let id = "child::tests::descriptor::an_open_answered_with_a_number_that_names_no_descriptor_adopts_nothing";
    run(id, DEADLINE, || {
        check_proc().expect("premise: `/proc` numbers the case");
        let dead = RawFd::MAX;
        compared(
            libc::SYS_close,
            0,
            (libc::BPF_JEQ, u32::try_from(dead).unwrap()),
            libc::SECCOMP_RET_TRAP,
            libc::SECCOMP_RET_ALLOW,
        );
        let listener = listened(libc::SYS_openat2);
        let forger = answering(id, listener, libc::SYS_openat2, 1, move |_| {
            Ok(Some(value(i64::from(dead))))
        });
        let refused = check_proc().expect_err("a number with no descriptor passes as a record");
        forger.join().unwrap().unwrap();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        let told = format!("returned {dead}, which names no open descriptor");
        assert!(refused.to_string().contains(&told), "{refused}");
        assert!(closed(dead), "the refusal left a descriptor at {dead}");
    });
}

/// A mount over the caller's `fdinfo` directory leaves the caller's
/// status readable beneath `/proc`.
#[test]
fn a_check_fails_where_the_callers_fdinfo_stands_behind_a_mount() {
    let id =
        "child::tests::descriptor::a_check_fails_where_the_callers_fdinfo_stands_behind_a_mount";
    under_mounts(id, || {
        check_proc().expect("premise: `/proc` numbers the case");
        let leader = format!("/proc/self/task/{}/fdinfo", std::process::id());
        bound(&leader, "/proc/thread-self/fdinfo");
        proc_numbers_caller(&proc()).expect("premise: the caller's status reads beneath `/proc`");
        let before = held_numbers();
        let refused = check_proc().expect_err("a check passes an `fdinfo` behind a mount");
        assert_eq!(refused.kind(), io::ErrorKind::CrossesDevices, "{refused}");
        assert_eq!(refused.raw_os_error(), None, "{refused}");
        assert!(
            refused
                .to_string()
                .starts_with("check `/proc`: read the fdinfo of descriptor "),
            "{refused}"
        );
        let own = std::process::id();
        for open in [of_process(own).map(drop), of_child(own).map(drop)] {
            let open = open.expect_err("an open passes an `fdinfo` behind a mount");
            assert_eq!(open.kind(), io::ErrorKind::CrossesDevices, "{open}");
            assert!(
                open.to_string()
                    .starts_with("check `/proc`: read the fdinfo of descriptor "),
                "{open}"
            );
        }
        assert_eq!(
            held_numbers(),
            before,
            "the refused check left its root open"
        );
    });
}

/// The case mounts a tmpfs over `/proc` behind its check and its child's
/// start.
#[test]
fn a_checked_root_opens_its_child_behind_a_mount_over_proc() {
    let id = "child::tests::descriptor::a_checked_root_opens_its_child_behind_a_mount_over_proc";
    under_mounts(id, || {
        let checked = check_proc().expect("premise: `/proc` numbers the case");
        let child = control("stall");
        mounted(Path::new("none"), Path::new("/proc"), c"tmpfs", 0);
        let again = of_child(child.id()).expect_err("an open passes a `/proc` that is a tmpfs");
        assert!(again.to_string().starts_with("check `/proc`: "), "{again}");
        let opened = checked
            .of_child(child.id())
            .expect("the held root reads the child's records");
        let waited = crate::descriptor::waits(opened.as_raw_fd());
        assert!(waited.is_ok(), "{waited:?}");
        let by_process = checked.of_process(child.id());
        assert!(by_process.is_ok(), "{by_process:?}");
        let outcome = child.kill();
        assert!(
            matches!(
                outcome,
                Outcome::Crashed {
                    signal: libc::SIGKILL,
                    ..
                }
            ),
            "{outcome:?}"
        );
    });
}

fn identity(file: &fs::File) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let status = file
        .metadata()
        .expect("premise: the held file reads its status");
    (status.dev(), status.ino())
}

#[test]
fn a_refused_status_of_the_name_fails_an_open_before_any_descriptor() {
    let id = "child::tests::descriptor::a_refused_status_of_the_name_fails_an_open_before_any_descriptor";
    run(id, DEADLINE, || {
        let own = std::process::id();
        let root = proc();
        let before = held_numbers();
        let refused = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_statx], refused);
        for _ in 0..ROUNDS {
            let opens = [
                check_proc().map(drop),
                of_process(own).map(drop),
                of_child(own).map(drop),
            ];
            for open in opens {
                let open = open.expect_err("an open passes a refused status of `/proc`");
                assert_eq!(open.kind(), io::ErrorKind::PermissionDenied, "{open}");
                assert!(open.to_string().starts_with("check `/proc`: "), "{open}");
            }
            let read = record(&root, Path::new("thread-self/status"), STATUS_LIMIT)
                .expect_err("a record passes a refused status of its name");
            assert_eq!(read.kind(), io::ErrorKind::PermissionDenied, "{read}");
        }
        assert_eq!(
            held_numbers(),
            before,
            "{ROUNDS} refused status calls left descriptors open"
        );
    });
}

/// The filter answers each `statx` of an empty path with `EPERM`, except
/// through descriptor `kept`, and allows every other system call: the
/// status of a name passes, and so does the status of `kept`.
fn refuses_status_of_numbers_but(kept: RawFd) {
    let jump = |k: u32, jt: u8, jf: u8| libc::sock_filter {
        jt,
        jf,
        ..statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, k)
    };
    // `seccomp_data` holds each argument as 8 bytes from offset 16. A
    // big-endian target stores an argument's low word 4 bytes further.
    let low = if cfg!(target_endian = "big") { 4 } else { 0 };
    let load = |index: u32| {
        statement(
            libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
            16 + 8 * index + low,
        )
    };
    let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        jump(u32::try_from(libc::SYS_statx).unwrap(), 0, 5),
        load(2),
        jump(u32::try_from(libc::AT_EMPTY_PATH).unwrap(), 0, 3),
        load(0),
        jump(kept.cast_unsigned(), 1, 0),
        statement(libc::BPF_RET, refusal),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
    ];
    install(&mut filter);
}

/// A refused status call of the number an open returned closes that
/// number. The filter refuses the `statx` of an empty path alone, so each
/// open of a record and of `/proc` passes the status of its name, opens,
/// and fails at the status of the opened number.
#[test]
fn a_refused_status_of_an_opened_number_leaves_no_descriptor_open() {
    let id =
        "child::tests::descriptor::a_refused_status_of_an_opened_number_leaves_no_descriptor_open";
    run(id, DEADLINE, || {
        let root = proc();
        refuses_status_of_numbers_but(root.as_raw_fd());
        seen(root.as_raw_fd(), c"", libc::AT_EMPTY_PATH)
            .expect("premise: the held root reads its status");
        seen(libc::AT_FDCWD, c"/proc", libc::AT_SYMLINK_NOFOLLOW)
            .expect("premise: the status of a name passes");
        let before = held_numbers();
        for _ in 0..ROUNDS {
            let read = record(&root, Path::new("thread-self/status"), STATUS_LIMIT)
                .expect_err("a record passes a refused status of its number");
            assert_eq!(read.kind(), io::ErrorKind::PermissionDenied, "{read}");
            let checked =
                check_proc().expect_err("an open of `/proc` passes a refused status of its number");
            assert_eq!(checked.kind(), io::ErrorKind::PermissionDenied, "{checked}");
            assert!(
                checked.to_string().starts_with("check `/proc`: "),
                "{checked}"
            );
        }
        assert_eq!(
            held_numbers(),
            before,
            "{ROUNDS} refused status calls of opened numbers left descriptors open"
        );
    });
}

/// Two `statx` calls of a name bracket its open. If the second fails,
/// the module must close the descriptor the open returned. Both calls
/// match the `AT_SYMLINK_NOFOLLOW` filter, so a listener tells them
/// apart by their order: it lets the first run and fails the second with
/// `EPERM`. At the second call the listener requires a descriptor at the
/// lowest number that was free at the first, the number the open took.
#[test]
fn a_refused_second_status_of_the_name_leaves_no_descriptor_open() {
    let id =
        "child::tests::descriptor::a_refused_second_status_of_the_name_leaves_no_descriptor_open";
    run(id, DEADLINE, || {
        let root = proc();
        let before = held_numbers();
        let unfollowed = u32::try_from(libc::AT_SYMLINK_NOFOLLOW).unwrap();
        let mut of_names = comparison(
            libc::SYS_statx,
            2,
            (libc::BPF_JEQ, unfollowed),
            libc::SECCOMP_RET_USER_NOTIF,
            libc::SECCOMP_RET_ALLOW,
        );
        let mut free = None;
        let answer = move |_: &libc::seccomp_notif| match free.take() {
            None => {
                free = free_number();
                Ok(Some(continued()))
            }
            Some(taken) if closed(taken) => Err(format!(
                "premise: an open took {taken} ahead of its name's second status"
            )),
            Some(_) => Ok(Some(failure(libc::EPERM))),
        };
        let refuser = answering(
            id,
            listener(&mut of_names),
            libc::SYS_statx,
            4 * ROUNDS,
            answer,
        );
        for _ in 0..ROUNDS {
            let read = record(&root, Path::new("thread-self/status"), STATUS_LIMIT)
                .expect_err("a record passes a refused second status of its name");
            assert_eq!(read.kind(), io::ErrorKind::PermissionDenied, "{read}");
            let checked = check_proc()
                .expect_err("an open of `/proc` passes a refused second status of its name");
            assert_eq!(checked.kind(), io::ErrorKind::PermissionDenied, "{checked}");
            assert!(
                checked.to_string().starts_with("check `/proc`: "),
                "{checked}"
            );
        }
        refuser.join().unwrap().unwrap();
        assert_eq!(
            held_numbers(),
            before,
            "{ROUNDS} refused second status calls of names left descriptors open"
        );
    });
}

#[test]
fn an_unwritten_status_leaves_a_held_number_unowned() {
    let id = "child::tests::descriptor::an_unwritten_status_leaves_a_held_number_unowned";
    run(id, DEADLINE, || {
        let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
        let held = read.as_raw_fd();
        let was = identity(&fs::File::from(OwnedFd::from(read.try_clone().unwrap())));
        let root = proc();
        let beneath = seen(root.as_raw_fd(), c"", libc::AT_EMPTY_PATH)
            .expect("premise: the held `/proc` reads its status");
        answered(&[libc::SYS_statx], libc::SECCOMP_RET_ERRNO);
        let unwritten = "`statx` returned 0 and wrote no file type and inode";
        let checks = [
            identifies(held, libc::AT_FDCWD, c"/proc", None),
            identifies(
                held,
                root.as_raw_fd(),
                c"thread-self/status",
                Some(&beneath),
            ),
        ];
        for checked in checks {
            let checked = checked.expect_err("two unwritten status records pass as one file");
            assert_eq!(
                (checked.kind(), checked.to_string()),
                (io::ErrorKind::InvalidData, unwritten.to_owned())
            );
            assert!(
                same_pipe(held, &mut write, was),
                "the refusal closed or replaced the held pipe"
            );
        }
        let checked = check_proc().expect_err("a check passes an unwritten status of `/proc`");
        assert_eq!(
            (checked.kind(), checked.to_string()),
            (
                io::ErrorKind::InvalidData,
                format!("check `/proc`: {unwritten}")
            )
        );
    });
}

#[test]
fn a_record_name_behind_a_mount_leaves_a_held_number_unowned() {
    let id = "child::tests::descriptor::a_record_name_behind_a_mount_leaves_a_held_number_unowned";
    under_mounts(id, || {
        let root = proc();
        let beneath = seen(root.as_raw_fd(), c"", libc::AT_EMPTY_PATH)
            .expect("premise: the held `/proc` reads its status");
        let program = std::env::current_exe().expect("premise: the case names its program");
        let elsewhere = fs::File::open(&program).expect("premise: the program opens");
        let sibling = fs::File::open("/proc/self/status").expect("premise: a record opens");
        let sources = [
            (program.to_str().expect("premise: a text path"), &elsewhere),
            ("/proc/self/status", &sibling),
        ];
        let name = c"thread-self/status";
        for (source, held) in sources {
            let was = identity(held);
            bound(source, "/proc/thread-self/status");
            let by_name = fs::File::open("/proc/thread-self/status")
                .expect("premise: the mounted name opens by its path");
            assert_eq!(
                identity(&by_name),
                was,
                "premise: the name gives the held file behind the mount"
            );
            let checked = identifies(held.as_raw_fd(), root.as_raw_fd(), name, Some(&beneath));
            let checked = checked.expect_err("a number passes on a name behind a mount");
            assert_eq!(
                (checked.kind(), checked.to_string()),
                (
                    io::ErrorKind::InvalidData,
                    format!("the name {name:?} stands on another mount than the held `/proc`")
                )
            );
            assert_eq!(identity(held), was, "the refusal replaced the held file");
        }
    });
}
