//! The supervisor credits only a child's completed one-test run and reaps
//! every child it starts. The cases run `a_control_child` of this
//! executable in a child, with the scenario its environment names.

use std::ffi::CString;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{
    ExactChild, FDINFO_LIMIT, Outcome, credited, entered, enters, in_own_namespace, is_child,
    names_pid, names_process, proc_numbers_caller, record, report, run, send, signals_sent,
};
use crate::detaches::detaches;

const CONTROL: &str = "child::tests::a_control_child";
const SCENARIO: &str = "EXACT_CHILD_SCENARIO";
const DEADLINE: Duration = Duration::from_secs(60);
/// Bounds a stalled control child's lifetime if its parent is killed.
const STRAY: Duration = Duration::from_secs(600);

/// An ordinary run passes `a_control_child` at once; its scenarios run only
/// under the supervisor.
#[test]
fn a_control_child() {
    if !is_child(CONTROL) {
        return;
    }
    report(&entered(CONTROL));
    match std::env::var(SCENARIO).as_deref() {
        Ok("pass") => report("passing"),
        Ok("panic") => panic!("the control child's test fails"),
        Ok("stall") => {
            report("stalling");
            let start = Instant::now();
            while start.elapsed() < STRAY {
                std::thread::park_timeout(STRAY);
            }
            std::process::exit(4);
        }
        scenario => panic!("no scenario {scenario:?}"),
    }
}

fn control(scenario: &str) -> ExactChild {
    ExactChild::spawn(CONTROL, &[(SCENARIO, scenario)]).unwrap()
}

/// A child that exits zero after its one test passed is credited, with the
/// lines it reported, in order.
#[test]
fn a_child_that_passes_its_one_test_is_credited_with_its_reports() {
    let outcome = control("pass").finish(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome), "{outcome:?}");
    let Outcome::Completed { reports } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(reports, [entered(CONTROL), "passing".to_owned()]);
}

/// A child whose one test fails is not credited, although it entered the
/// body: libtest exits 101, and the outcome carries the child's output.
#[test]
fn a_child_whose_test_fails_is_not_credited() {
    let outcome = control("panic").finish(Instant::now() + DEADLINE);
    assert!(!credited(CONTROL, &outcome), "{outcome:?}");
    let Outcome::Failed { status, stdout, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(status.code(), Some(101));
    assert!(stdout.iter().any(|line| line.contains(&entered(CONTROL))));
}

/// A child still running at its deadline is killed and reaped before
/// `finish` returns: the outcome is a stall that holds what the child
/// reported, it is not credited, and the child's process is gone.
#[test]
fn a_child_still_running_at_its_deadline_is_killed_and_reaped() {
    let mut child = control("stall");
    let id = child.id();
    let until = Instant::now() + DEADLINE;
    while child
        .next_report(until)
        .is_some_and(|line| line != "stalling")
    {}
    let outcome = child.finish(Instant::now());
    assert!(!credited(CONTROL, &outcome), "{outcome:?}");
    let Outcome::Stalled { reports, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(*reports, [entered(CONTROL), "stalling".to_owned()]);
    assert!(!Path::new(&format!("/proc/{id}")).exists());
}

/// A child that outlives its bound is killed and reaped at the bound: the
/// call returns well inside the minute the child would sleep, the outcome
/// is a stall, which nothing credits, and the child's process is gone.
#[test]
fn a_child_that_outlives_its_bound_is_killed_at_the_bound() {
    let id = "child::tests::a_child_that_outlives_its_bound_is_killed_at_the_bound";
    if is_child(id) {
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let started = Instant::now();
    let child = ExactChild::spawn(id, &[]).unwrap();
    let process = child.id();
    let outcome = child.finish(Instant::now() + Duration::from_millis(500));
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(30), "{elapsed:?}");
    assert!(matches!(outcome, Outcome::Stalled { .. }), "{outcome:?}");
    assert!(!credited(id, &outcome), "{outcome:?}");
    assert!(
        format!("{outcome:?}").starts_with("stalled\n"),
        "{outcome:?}"
    );
    assert!(!Path::new(&format!("/proc/{process}")).exists());
}

/// The threads that read a child's pipes are kept: the calling thread
/// detaches no thread across a child's start and its end.
#[test]
fn a_childs_start_and_end_detach_no_thread() {
    let before = detaches();
    let outcome = control("pass").finish(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome), "{outcome:?}");
    assert_eq!(detaches() - before, 0);
}

/// `enters` is true in the child alone, where the marker names the case,
/// and false in the parent once the child's one test has passed.
#[test]
fn enters_is_true_in_the_child_alone() {
    let id = "child::tests::enters_is_true_in_the_child_alone";
    if !enters(id, DEADLINE) {
        assert!(!is_child(id));
        return;
    }
    assert!(is_child(id));
    report("the child entered");
}

/// `run` runs its body in the child alone, where the marker names the
/// case, and returns in the parent once the child's one test has passed.
#[test]
fn run_runs_its_body_in_the_child_alone() {
    let id = "child::tests::run_runs_its_body_in_the_child_alone";
    run(id, DEADLINE, || {
        assert!(is_child(id));
        report("the body ran");
    });
}

/// A child that has ended with both its pipes closed leaves no reader
/// thread unjoined: the supervisor joins each reader once the drain of its
/// pipe finds the reader gone. The case runs alone in a child process, so
/// the list of kept readers there holds this case's own and no other's.
#[test]
fn a_finished_childs_readers_are_joined_at_its_end() {
    let id = "child::tests::a_finished_childs_readers_are_joined_at_its_end";
    run(id, DEADLINE, || {
        let outcome = control("pass").finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        assert_eq!(super::READERS.held(), 0);
    });
}

/// `answered` installs a seccomp filter on the calling thread. The filter
/// returns `verdict` for each system call in `calls` and allows every other
/// system call. If `prctl` or `seccomp` fails, `answered` panics with the
/// failing call's OS error.
fn answered(calls: &[libc::c_long], verdict: u32) {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: u16::try_from(code).unwrap(),
        jt: 0,
        jf: 0,
        k,
    };
    // `seccomp_data` holds the system call's number at offset 0. Each
    // comparison jumps to the last statement, which returns `verdict`, when
    // the number equals the comparison's `k` field.
    let mut filter = vec![statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0)];
    for (to_verdict, call) in (1..=calls.len()).rev().zip(calls) {
        filter.push(libc::sock_filter {
            jt: u8::try_from(to_verdict).unwrap(),
            k: u32::try_from(*call).unwrap(),
            ..statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 0)
        });
    }
    filter.push(statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW));
    filter.push(statement(libc::BPF_RET, verdict));
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).unwrap(),
        filter: filter.as_mut_ptr(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    let (mode, flags): (libc::c_long, libc::c_long) = (libc::SECCOMP_SET_MODE_FILTER.into(), 0);
    // SAFETY: `PR_SET_NO_NEW_PRIVS` takes its arguments by value.
    let unprivileged =
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
    assert_eq!(
        unprivileged,
        0,
        "premise: this thread sets no_new_privs: {}",
        io::Error::last_os_error()
    );
    // SAFETY: `program.filter` points to the statements in `filter`'s
    // buffer. Both `program` and the buffer live through the `seccomp`
    // call, during which the kernel copies the statements.
    let installed = unsafe { libc::syscall(libc::SYS_seccomp, mode, flags, &raw const program) };
    assert_eq!(
        installed,
        0,
        "premise: this thread installs a seccomp filter: {}",
        io::Error::last_os_error()
    );
}

fn descriptor_zero() -> (PathBuf, String) {
    (
        fs::read_link("/proc/thread-self/fd/0").expect("descriptor 0 is open"),
        fs::read_to_string("/proc/thread-self/fdinfo/0").expect("descriptor 0 is open"),
    )
}

/// `refused_start` starts a control child and returns the text of the
/// start's error. It asserts that the start returns an `InvalidData` error
/// of the open step, that descriptor 0 names the same file after the start
/// as before it, and that the signal-attempt count stays unchanged. The
/// caller first installs a filter that answers `pidfd_open` with 0.
fn refused_start() -> String {
    let before = (descriptor_zero(), signals_sent());
    let started = ExactChild::spawn(CONTROL, &[(SCENARIO, "pass")]);
    let after = (descriptor_zero(), signals_sent());
    let Err(error) = started else {
        panic!("a start owns descriptor 0, the value a filter answered for `pidfd_open`");
    };
    assert_eq!(
        after, before,
        "a refused start changes descriptor 0 or attempts a signal"
    );
    assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
    let text = error.to_string();
    assert!(
        text.starts_with("open a process descriptor for child ")
            && text
                .contains(": `pidfd_open` returned 0, which is no process descriptor of process "),
        "{text}"
    );
    text
}

/// A supervisor owns the value `pidfd_open` returns only once `/proc` shows
/// it as a process descriptor of its own child. Behind a filter that
/// answers `pidfd_open` with 0, a start fails while descriptor 0 is a file
/// of another kind, and fails again while descriptor 0 duplicates a
/// process descriptor of the case's own process. Each failed start leaves
/// descriptor 0 open on the same file and the signal-attempt count
/// unchanged. A second filter kills the process at any signal call that
/// takes a process or thread ID, so the case's one signal, the `SIGKILL`
/// that ends the child started before filter installation, goes through
/// that child's process descriptor. The case runs alone in a child
/// process: its filters bind the case's thread and the children that
/// thread spawns after filter installation.
#[test]
fn a_start_owns_only_a_process_descriptor_of_its_own_child() {
    let id = "child::tests::a_start_owns_only_a_process_descriptor_of_its_own_child";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        let stalled_id = stalled.id();

        let own = libc::pid_t::try_from(std::process::id()).unwrap();
        // SAFETY: `pidfd_open` takes both arguments by value.
        let opened = unsafe { libc::syscall(libc::SYS_pidfd_open, own, 0) };
        let opened = libc::c_int::try_from(opened).unwrap();
        assert!(
            opened > 0,
            "premise: this process opens a process descriptor for itself: {}",
            io::Error::last_os_error()
        );

        answered(&[libc::SYS_pidfd_open], libc::SECCOMP_RET_ERRNO);
        // SAFETY: `pidfd_open` takes both arguments by value.
        let answer = unsafe { libc::syscall(libc::SYS_pidfd_open, own, 0) };
        assert_eq!(answer, 0, "premise: the filter answers `pidfd_open` with 0");
        answered(
            &[
                libc::SYS_kill,
                libc::SYS_tkill,
                libc::SYS_tgkill,
                libc::SYS_rt_sigqueueinfo,
                libc::SYS_rt_tgsigqueueinfo,
            ],
            libc::SECCOMP_RET_KILL_PROCESS,
        );

        let other_kind = refused_start();
        assert!(
            other_kind.ends_with(": its fdinfo holds the `Pid:` lines []"),
            "{other_kind}"
        );

        // SAFETY: `dup2` takes both descriptors by value. It makes
        // descriptor 0 a duplicate of `opened`, this process's own process
        // descriptor, which stays open across the call.
        let duplicated = unsafe { libc::dup2(opened, 0) };
        assert_eq!(
            duplicated,
            0,
            "premise: descriptor 0 duplicates a process descriptor: {}",
            io::Error::last_os_error()
        );
        let other_process = refused_start();
        assert!(
            other_process.ends_with(&format!(
                ": its fdinfo holds the `Pid:` lines {:?}",
                [format!("Pid:\t{own}")]
            )),
            "{other_process}"
        );

        let sent = signals_sent();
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
        assert_eq!(signals_sent() - sent, 1);
        assert!(!Path::new(&format!("/proc/{stalled_id}")).exists());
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
    let error = names_process(i32::MAX, 1, 0).expect_err("no descriptor stands at that number");
    assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
    assert!(
        error.to_string().starts_with(&format!(
            "`pidfd_open` returned {}, whose fdinfo is unread: ",
            i32::MAX
        )),
        "{error}"
    );
}

const SCRATCH: &str = "EXACT_CHILD_SCRATCH";

/// A blocking read-open of `fifo` would wait for a writer past the
/// 20-second deadline.
#[test]
fn a_record_is_a_regular_files_text_within_the_bound() {
    let id = "child::tests::a_record_is_a_regular_files_text_within_the_bound";
    if !is_child(id) {
        let fresh = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "kept-threads-record-{}-{fresh}",
            std::process::id()
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("premise: the scratch directory is new");
        let outcome = ExactChild::spawn(id, &[(SCRATCH, dir.to_str().unwrap())])
            .unwrap()
            .finish(Instant::now() + Duration::from_secs(20));
        for name in ["fifo", "long", "full", "link"] {
            let _ = fs::remove_file(dir.join(name));
        }
        fs::remove_dir(&dir).unwrap();
        assert!(credited(id, &outcome), "{outcome:?}");
        return;
    }
    report(&entered(id));
    {
        let dir = PathBuf::from(std::env::var_os(SCRATCH).unwrap());
        let [fifo, long, full, link] = ["fifo", "long", "full", "link"].map(|name| dir.join(name));
        let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a NUL-terminated path that lives through the
        // call.
        let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        let refused_fifo = io::Error::last_os_error();
        let matching = "pos:\t0\nflags:\t02000002\nmnt_id:\t4\nino:\t9\nPid:\t123\n";
        let limit = usize::try_from(FDINFO_LIMIT).unwrap();
        let padded = |length: usize| format!("{matching}{}", "x".repeat(length - matching.len()));
        fs::write(&full, padded(limit)).unwrap();
        fs::write(&long, padded(limit + 1)).unwrap();
        symlink(&full, &link).unwrap();
        let refused = [&fifo, &long].map(|path| {
            record(path, FDINFO_LIMIT).map_err(|error| (error.kind(), error.to_string()))
        });
        let followed = record(&link, FDINFO_LIMIT).map_err(|error| error.raw_os_error());
        let read = record(&full, FDINFO_LIMIT);
        assert_eq!(made, 0, "premise: the case makes a FIFO: {refused_fifo}");
        assert_eq!(
            refused,
            [
                Err((
                    io::ErrorKind::InvalidData,
                    "the entry is no regular file".to_owned()
                )),
                Err((
                    io::ErrorKind::InvalidData,
                    format!("the entry is longer than {FDINFO_LIMIT} bytes")
                )),
            ]
        );
        assert_eq!(followed, Err(Some(libc::ELOOP)));
        assert!(names_pid(&padded(limit + 1), 123));
        assert_eq!(read.unwrap().0, padded(limit).into_bytes());
    }
}

#[test]
fn a_descriptor_passes_on_the_status_file_system_while_its_process_is_unreleased() {
    let child = control("stall");
    let fd = child.descriptor.as_raw_fd();
    let pid = libc::pid_t::try_from(child.id()).unwrap();
    let numbered = proc_numbers_caller().unwrap();
    names_process(fd, pid, numbered).unwrap();
    let elsewhere = names_process(fd, pid, numbered.wrapping_add(1)).unwrap_err();
    assert_eq!(elsewhere.kind(), io::ErrorKind::InvalidData, "{elsewhere}");
    assert!(
        elsewhere
            .to_string()
            .ends_with("whose fdinfo stands on another file system than the caller's status"),
        "{elsewhere}"
    );
    let kept = child.descriptor.try_clone().unwrap();
    send(kept.as_raw_fd(), 0).unwrap();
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
    let released = send(kept.as_raw_fd(), 0).unwrap_err();
    assert_eq!(released.raw_os_error(), Some(libc::ESRCH), "{released}");
}

fn unspawned(_: &mut Command) -> io::Result<Child> {
    panic!("a start spawns under a `/proc` of another PID namespace");
}

/// The case's child runs under `unshare` in a new PID namespace with its
/// parent's `/proc` still mounted, so its status there holds two IDs.
#[test]
fn a_start_fails_before_its_spawn_where_proc_numbers_another_namespace() {
    let id = "child::tests::a_start_fails_before_its_spawn_where_proc_numbers_another_namespace";
    if is_child(id) {
        report(&entered(id));
        let started = ExactChild::spawn_through(unspawned, CONTROL, &[(SCENARIO, "pass")]);
        let Err(error) = started else {
            panic!("a start succeeds under a `/proc` of another PID namespace");
        };
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
        assert!(
            error
                .to_string()
                .starts_with("`/proc` numbers processes in another PID namespace"),
            "{error}"
        );
        return;
    }
    let unshared = ["--user", "--map-root-user", "--pid", "--kill-child"];
    let outcome = ExactChild::spawn_under_through(Command::spawn, "unshare", &unshared, id, &[])
        .expect("premise: `unshare` starts")
        .finish(Instant::now() + DEADLINE);
    assert!(
        credited(id, &outcome),
        "premise: `unshare` makes a user and a PID namespace: {outcome:?}"
    );
}
