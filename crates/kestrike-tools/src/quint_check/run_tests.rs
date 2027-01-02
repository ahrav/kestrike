use std::cell::Cell;
use std::ffi::OsStr;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};
use std::os::unix::ffi::OsStrExt;
use std::sync::LazyLock;
use std::thread;

use super::*;
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::quint_check::case_tests::{object, text};
use crate::quint_check::recorded_tests;

#[path = "run_case_tests.rs"]
mod cases;
#[path = "run_family_tests.rs"]
mod family;
#[path = "run_session_tests.rs"]
mod session;

const SHIMS: &str = include_str!("run_shims_recorded.json");
const SHORT: Duration = Duration::from_secs(1);
pub(in crate::quint_check) const LONG: Duration = Duration::from_secs(60);
const PROMPT: Duration = Duration::from_secs(10);

static SHIM_ROWS: LazyLock<Vec<Value>> =
    LazyLock::new(|| recorded_tests::rows(SHIMS, "rows").unwrap());

#[test]
fn the_shard_deadline_outlasts_each_declared_case() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let lane = Duration::from_secs(60)
        .checked_mul(
            crate::judge_quint::SHARD_DEADLINE_MINUTES
                .try_into()
                .unwrap(),
        )
        .unwrap();
    let cases = crate::quint_check::DISPATCH.cases(&source).unwrap();
    assert!(!cases.is_empty());
    for case in &cases {
        let fields = case.fields();
        let limit = deadline(fields.deadline.as_ref(), CASE_SECONDS).unwrap();
        assert!(limit < lane, "{}: {limit:?} reaches {lane:?}", fields.name);
    }
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

struct Ran {
    scratch: Scratch,
    ended: Result<Bounded, String>,
    took: Duration,
    behind: Option<Duration>,
}

fn ran(
    script: &str,
    limits: (Duration, Duration),
    interrupt: &Interrupt,
    started: &mut dyn FnMut(&Child, &Path),
) -> Ran {
    let scratch = Scratch::new("quint-run");
    let log = File::create(scratch.0.join("quint.log")).unwrap();
    let argv = ["/bin/sh", "-c", script].map(OsString::from);
    let environ: Environ = std::env::vars_os().collect();
    let handed = Cell::new(None);
    let at = Instant::now();
    let ended = bounded(interrupt, limits.0, limits.1, || {
        let child = case_child(&argv, &scratch.0, &environ, &log).unwrap();
        started(&child, &scratch.0);
        handed.set(Some(Instant::now()));
        Ok(child)
    })
    .map_err(|error| error.to_string());
    let end = Instant::now();
    let behind = handed.get().map(|handed| end - handed);
    Ran {
        scratch,
        ended,
        took: end - at,
        behind,
    }
}

fn ran_behind_ids(script: &str, limits: (Duration, Duration), count: usize) -> Ran {
    let written = Cell::new(None);
    let run = ran(script, limits, &Interrupt::new(), &mut |_, directory| {
        written.set(Some(lines_within(&directory.join("pids"), count, LONG)));
    });
    let written = written.take();
    assert!(
        matches!(written, Some(Ok(true))),
        "the script writes its {count} IDs: {written:?}"
    );
    run
}

impl Ran {
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.scratch.0.join(name)).unwrap()
    }

    fn pids(&self) -> Vec<u32> {
        let record = crate::process_support::marker(&self.scratch.0.join("pids")).unwrap();
        let record = String::from_utf8(record).unwrap();
        record.lines().map(|line| line.parse().unwrap()).collect()
    }
}

fn sampled(limit: Instant, pause: Duration, probe: impl FnMut() -> bool) -> bool {
    sampled_on(Instant::now, limit, pause, probe)
}

/// `sampled_on` reads `now` ahead of each call of `probe`: the sample that begins at or behind
/// `limit` is the poll's last.
fn sampled_on(
    now: impl Fn() -> Instant,
    limit: Instant,
    pause: Duration,
    mut probe: impl FnMut() -> bool,
) -> bool {
    loop {
        let last = now() >= limit;
        if probe() {
            return true;
        }
        if last {
            return false;
        }
        thread::sleep(pause);
    }
}

fn left(record: io::Result<Option<crate::process_support::Stat>>) -> bool {
    match record {
        Ok(None) => true,
        Ok(Some(stat)) => stat.state == b'Z',
        Err(error) => panic!("a process's record is unread, which is no exit: {error}"),
    }
}

fn gone(pid: u32) -> bool {
    let pid = libc::pid_t::try_from(pid).expect("a process ID");
    let ended = || left(crate::process_support::Stat::read(pid));
    let limit = Instant::now() + Duration::from_secs(5);
    sampled(limit, Duration::from_millis(20), ended)
}

#[test]
fn a_process_is_gone_with_no_record_or_as_a_zombie_and_a_failed_read_is_no_exit() {
    let record = |state| crate::process_support::Stat {
        pid: 7,
        state,
        parent: 1,
        group: 7,
        start: 0,
    };
    assert!(left(Ok(None)), "no process holds the ID");
    assert!(left(Ok(Some(record(b'Z')))), "a zombie has exited");
    for state in *b"RSDT" {
        assert!(!left(Ok(Some(record(state)))), "state {}", state as char);
    }
    let refused = || left(Err(io::Error::from_raw_os_error(libc::EMFILE)));
    let refused = std::panic::catch_unwind(refused);
    assert!(refused.is_err(), "a read that fails shows no exit");
}

fn complete(path: &Path) -> io::Result<usize> {
    match crate::process_support::marker(path) {
        Ok(record) if record.ends_with(b"\n") => {
            Ok(record.split(|&byte| byte == b'\n').count() - 1)
        }
        Ok(_) => Ok(0),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

pub(in crate::quint_check) fn lines_within(
    path: &Path,
    count: usize,
    limit: Duration,
) -> io::Result<bool> {
    let mut refused = None;
    let written = sampled(
        Instant::now() + limit,
        Duration::from_millis(5),
        || match complete(path) {
            Ok(lines) => lines >= count,
            Err(error) => {
                refused = Some(error);
                true
            }
        },
    );
    refused.map_or(Ok(written), Err)
}

fn lines(path: &Path, count: usize) -> bool {
    lines_within(path, count, LONG).unwrap()
}

#[test]
fn a_poll_takes_one_sample_at_or_behind_its_limit() {
    let calls = Cell::new(0_u32);
    let probe = |found: bool, at: u32| {
        let sampled = calls.replace(calls.get() + 1);
        assert_eq!(sampled, at, "a poll behind its limit samples once");
        found
    };
    let passed = Instant::now();
    assert!(!sampled(passed, Duration::ZERO, || probe(false, 0)));
    assert!(sampled(passed, Duration::ZERO, || probe(true, 1)));
    assert!(!sampled(passed, LONG, || probe(false, 2)));
    assert!(sampled(passed, LONG, || probe(true, 3)));
    assert_eq!(calls.get(), 4, "each poll sampled once behind its limit");
    let took = passed.elapsed();
    assert!(took < LONG, "a poll behind its limit pauses: {took:?}");
    let limit = passed + SHORT;
    let (clock, taken) = (Cell::new(passed), Cell::new(0_u32));
    let spanning = || {
        let sampled = taken.replace(taken.get() + 1);
        assert!(sampled < 2, "a poll samples once at or behind its limit");
        clock.set(limit);
        false
    };
    assert!(!sampled_on(|| clock.get(), limit, Duration::ZERO, spanning));
    assert_eq!(
        taken.get(),
        2,
        "a probe that begins ahead of the limit and returns at it is followed by one sample"
    );
}

#[test]
fn a_record_that_is_no_regular_file_is_refused_with_no_wait_for_a_writer() {
    use rustix::fs::{CWD, FileType, Mode, mknodat};

    use crate::gameday::test_support::within_deadline;

    let scratch = Scratch::new("quint-run-record");
    let (pipe, link) = (scratch.0.join("pipe"), scratch.0.join("link"));
    mknodat(CWD, &pipe, FileType::Fifo, Mode::from_raw_mode(0o600), 0).unwrap();
    fs::write(scratch.0.join("kept"), b"1\n").unwrap();
    std::os::unix::fs::symlink("kept", &link).unwrap();
    let refused = within_deadline("the read of a named pipe with no writer", move || {
        [pipe, link].map(|path| {
            let read = lines_within(&path, 1, Duration::ZERO);
            read.map_err(|error| {
                (
                    error.kind() == io::ErrorKind::InvalidData,
                    error.raw_os_error(),
                )
            })
        })
    });
    assert_eq!(
        refused,
        [Err((true, None)), Err((false, Some(libc::ELOOP)))]
    );
    assert_eq!(complete(&scratch.0.join("kept")).ok(), Some(1));
    assert_eq!(complete(&scratch.0.join("absent")).ok(), Some(0));
}

fn gone_now(pid: u32) -> bool {
    fs::metadata(format!("/proc/{pid}")).is_err()
}

fn leader_of(child: &str) -> String {
    format!("echo $$ > pids; {child} & echo $! >> pids; wait")
}

#[test]
fn both_streams_go_to_one_log_in_turn_and_the_status_is_the_leader_s() {
    let run = ran(
        "echo out; echo err >&2; echo again; exit 3",
        (LONG, SHORT),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Exited(3)));
    assert_eq!(
        run.read("quint.log"),
        ["out", "err", "again", ""].join("\n")
    );
}

#[test]
fn a_leader_ended_by_a_signal_gives_the_negated_number() {
    let run = ran(
        "kill -9 $$",
        (LONG, SHORT),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Exited(-9)));
}

#[test]
fn an_unrepresentable_case_deadline_refuses_before_start() {
    let error = bounded(&Interrupt::new(), Duration::MAX, SHORT, || {
        panic!("an unrepresentable deadline starts no child")
    })
    .unwrap_err();
    assert!(
        matches!(error, ProcessError::Wait(ref cause) if cause.kind() == io::ErrorKind::InvalidInput)
    );
}

#[test]
fn an_occupied_case_log_leaf_is_refused_without_truncating_it() {
    let scratch = Scratch::new("quint-log-occupied");
    let original = scratch.0.join("kept");
    let log = scratch.0.join("quint.log");
    fs::write(&original, b"kept\n").unwrap();
    fs::hard_link(&original, &log).unwrap();
    assert_eq!(
        create_log(&log).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&original).unwrap(), b"kept\n");
    fs::remove_file(&log).unwrap();
    let name = std::ffi::CString::new(log.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: name is a NUL-terminated path inside the owned scratch directory.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert_eq!(
        create_log(&log).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    fs::remove_file(&log).unwrap();
    assert!(create_log(&log).unwrap().metadata().unwrap().is_file());
}

#[test]
fn the_case_stop_bounds_the_reap_after_sigkill() {
    let stop = case_stop(SHORT);
    assert_eq!(stop.reap(), Some(Duration::from_secs(10)));
    assert!(stop.kills_leader());
}

#[test]
fn the_deadline_stops_the_leader_and_its_child() {
    let run = ran_behind_ids(&leader_of("sleep 600"), (SHORT, SHORT), 2);
    assert_eq!(run.ended, Ok(Bounded::Deadline));
    let behind = run.behind.expect("the start hook returned");
    assert!(
        behind < PROMPT,
        "the run returned {behind:?} behind the leader's IDs"
    );
    let pids = run.pids();
    assert_eq!(pids.len(), 2);
    assert!(pids.into_iter().all(gone));
}

fn pipe_child(group: libc::pid_t) -> io::Result<Child> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "read -r line; exit 0"])
        .env_clear()
        .process_group(group)
        .stdin(Stdio::piped());
    crate::bounded_start::closed_above_2(&mut command);
    command.spawn()
}

fn collect_fixture_child(child: &mut Child) -> io::Result<Option<std::process::ExitStatus>> {
    if let Some(status) = child.try_wait()? {
        return Ok(Some(status));
    }
    child.kill()?;
    process::exited_within(child, Duration::from_secs(5), None)
}

#[test]
fn a_zero_deadline_wins_over_a_leader_already_exited_at_the_first_poll() {
    use std::os::fd::AsFd;
    use std::os::unix::process::ExitStatusExt;

    use rustix::io::Errno;
    use rustix::process::{Pid, WaitId, WaitIdOptions, WaitOptions, waitid, waitpid};

    process::refuse_ignored_sigchld().unwrap();
    let mut leader = pipe_child(0).unwrap();
    let id = leader.id();
    let group = Pid::from_child(&leader);
    let leader_fd = process::pidfd(id).unwrap_or_else(|error| {
        panic!(
            "pin the leader: {error}; cleanup: {:?}",
            collect_fixture_child(&mut leader)
        );
    });
    let mut member = pipe_child(group.as_raw_nonzero().get()).unwrap_or_else(|error| {
        panic!(
            "start the member: {error}; cleanup: {:?}",
            collect_fixture_child(&mut leader)
        );
    });
    let released = leader.stdin.take().map(|mut pipe| pipe.write_all(b"\n"));
    let fast_exit = process::leader_left_within(id, Duration::from_secs(10), POLL, &|| false);
    let live = member.try_wait();
    if !matches!(released, Some(Ok(())))
        || !matches!(fast_exit, Ok(Leader::Exited))
        || !matches!(live, Ok(None))
    {
        let leader_cleanup = collect_fixture_child(&mut leader);
        let member_cleanup = collect_fixture_child(&mut member);
        panic!(
            "fixture release: {released:?}; leader: {fast_exit:?}; member: {live:?}; cleanup: {leader_cleanup:?}, {member_cleanup:?}"
        );
    }

    let ended = bounded(&Interrupt::new(), Duration::ZERO, SHORT, || Ok(leader));
    let leader_wait = waitid(
        WaitId::PidFd(leader_fd.as_fd()),
        WaitIdOptions::EXITED | WaitIdOptions::NOHANG,
    );
    // The unreaped member keeps the group ID reserved through a fallback wait by ID.
    let leader_cleanup = match leader_wait {
        Err(error) if error != Errno::CHILD => Some(waitpid(Some(group), WaitOptions::NOHANG)),
        _ => None,
    };
    let member_end = process::exited_within(&mut member, Duration::from_secs(5), None);
    let member_cleanup = matches!(member_end, Ok(None)).then(|| collect_fixture_child(&mut member));

    assert_eq!(ended.unwrap(), Bounded::Deadline);
    assert!(
        matches!(leader_wait, Err(Errno::CHILD)),
        "the runner reaps the leader: {leader_wait:?}; cleanup: {leader_cleanup:?}"
    );
    let signal = member_end.unwrap().and_then(|status| status.signal());
    assert!(
        matches!(signal, Some(libc::SIGTERM | libc::SIGKILL)),
        "the runner stops the group member: {signal:?}; cleanup: {member_cleanup:?}"
    );
}

#[test]
fn the_deadline_kills_a_descendant_that_ignores_sigterm() {
    let child = "sh -c 'trap \"\" TERM; echo $$ >> pids; sleep 600'";
    let run = ran_behind_ids(&leader_of(child), (SHORT, LONG), 3);
    assert_eq!(run.ended, Ok(Bounded::Deadline));
    let behind = run.behind.expect("the start hook returned");
    assert!(
        behind < PROMPT,
        "the grace ends at the leader's exit: {behind:?}"
    );
    assert!(run.pids().into_iter().all(gone));
}

#[test]
fn the_deadline_kills_a_leader_that_ignores_sigterm_behind_the_grace() {
    let script = format!("trap '' TERM; {}", leader_of("sleep 600"));
    let run = ran_behind_ids(&script, (SHORT, SHORT), 2);
    assert_eq!(run.ended, Ok(Bounded::Deadline));
    let behind = run.behind.expect("the start hook returned");
    assert!(behind >= SHORT * 2, "the deadline and the grace both pass");
    assert!(run.pids().into_iter().all(gone));
}

#[test]
fn a_signal_recorded_before_the_call_starts_no_child() {
    let script = "echo started > marker";
    let interrupt = Interrupt::new();
    let control = ran(script, (LONG, SHORT), &interrupt, &mut |_, _| ());
    assert_eq!(control.ended, Ok(Bounded::Exited(0)));
    assert!(control.scratch.0.join("marker").exists());
    interrupt.record(libc::SIGTERM);
    let mut spawned = false;
    let run = ran(script, (LONG, SHORT), &interrupt, &mut |_, _| {
        spawned = true
    });
    assert_eq!(run.ended, Ok(Bounded::Stopped(libc::SIGTERM)));
    assert!(!spawned);
    assert!(!run.scratch.0.join("marker").exists());
}

#[test]
fn a_signal_recorded_during_the_start_stops_the_group_of_a_leader_that_exits_at_once() {
    let interrupt = Interrupt::new();
    let script = "sleep 600 & echo $! > pids; exit 0";
    let (written, left) = (Cell::new(None), Cell::new(None));
    let run = ran(
        script,
        (LONG, SHORT),
        &interrupt,
        &mut |child, directory| {
            written.set(Some(lines_within(&directory.join("pids"), 1, LONG)));
            let leader = process::leader_left_within(child.id(), LONG, POLL, &|| false);
            left.set(Some(leader));
            interrupt.record(libc::SIGINT);
        },
    );
    let (written, left) = (written.take(), left.take());
    assert!(
        matches!(written, Some(Ok(true))),
        "the leader writes its child's ID: {written:?}"
    );
    assert!(
        matches!(left, Some(Ok(Leader::Exited))),
        "the leader exits ahead of the record: {left:?}"
    );
    assert_eq!(run.ended, Ok(Bounded::Stopped(libc::SIGINT)));
    assert!(run.pids().into_iter().all(gone));
}

#[test]
fn a_signal_recorded_during_the_wait_stops_the_group() {
    let interrupt = Interrupt::new();
    let run = thread::scope(|scope| {
        let interrupt = &interrupt;
        ran(
            &leader_of("sleep 600"),
            (LONG, SHORT),
            interrupt,
            &mut |child, directory| {
                let pid = child.id();
                let pids = directory.join("pids");
                scope.spawn(move || {
                    assert!(lines(&pids, 2));
                    assert!(!gone_now(pid));
                    interrupt.record(libc::SIGTERM);
                });
            },
        )
    });
    assert_eq!(run.ended, Ok(Bounded::Stopped(libc::SIGTERM)));
    assert!(run.took < LONG);
    let pids = run.pids();
    assert_eq!(pids.len(), 2);
    assert!(pids.into_iter().all(gone));
}

#[test]
fn a_leader_that_exits_leaves_its_child_running() {
    let child = "(i=0; while [ ! -e release ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done; \
                 [ -e release ] && echo seen > ack)";
    let run = ran(
        &format!("echo $$ > pids; {child} & echo $! >> pids; exit 0"),
        (LONG, SHORT),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Exited(0)));
    assert!(!run.scratch.0.join("ack").exists());
    fs::write(run.scratch.0.join("release"), b"").unwrap();
    assert!(
        lines(&run.scratch.0.join("ack"), 1),
        "the child acts on a request made behind the run's return"
    );
}

#[test]
fn a_native_case_closes_inherited_descriptors_before_exec() {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    let scratch = Scratch::new("quint-inherited-fd");
    let input = File::create_new(scratch.0.join("inherited")).unwrap();
    // SAFETY: the file holds a valid descriptor, and a successful call returns a new descriptor.
    let fd = unsafe { libc::fcntl(input.as_raw_fd(), libc::F_DUPFD, 64) };
    assert!(fd >= 64);
    // SAFETY: this scope takes ownership of the descriptor returned by F_DUPFD.
    let inherited = unsafe { OwnedFd::from_raw_fd(fd) };
    let body = format!("[ ! -e /proc/self/fd/{fd} ] || exit 7; printf closed");
    let log_path = scratch.0.join("quint.log");
    let log = File::create_new(&log_path).unwrap();
    let argv = ["/bin/sh", "-c", body.as_str()].map(OsString::from);
    let end = bounded(&Interrupt::new(), LONG, SHORT, || {
        case_child(&argv, &scratch.0, &Environ::new(), &log)
    });
    assert_eq!(end.unwrap(), Bounded::Exited(0));
    assert_eq!(fs::read_to_string(log_path).unwrap(), "closed");
    drop(inherited);
}

#[test]
fn an_absent_log_leaf_refuses_even_while_the_case_holds_the_file() {
    let scratch = Scratch::new("quint-log-absent");
    let path = scratch.0.join(LOG_NAME);
    let mut log = create_log(&path).unwrap();
    log.write_all(b"case output\n").unwrap();
    fs::remove_file(&path).unwrap();

    let error = io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        read_case_log(&log, &path),
        Err(format!("{path:?}: {error}"))
    );
}

#[test]
fn a_log_symlink_to_the_held_file_refuses() {
    let scratch = Scratch::new("quint-log-symlink");
    let path = scratch.0.join(LOG_NAME);
    let mut log = create_log(&path).unwrap();
    log.write_all(b"case output\n").unwrap();
    fs::rename(&path, scratch.0.join("held")).unwrap();
    std::os::unix::fs::symlink("held", &path).unwrap();

    assert_eq!(
        read_case_log(&log, &path),
        Err(format!("{path:?}: is not the log opened for this case"))
    );
}

#[test]
fn a_log_read_uses_the_held_file_after_the_checked_name_changes() {
    let scratch = Scratch::new("quint-log-read-held");
    let path = scratch.0.join(LOG_NAME);
    let mut log = create_log(&path).unwrap();
    log.write_all(b"case output\n").unwrap();

    let bytes = read_case_log_then(&log, &path, || {
        fs::remove_file(&path).unwrap();
        create_log(&path)
            .unwrap()
            .write_all(b"other output\n")
            .unwrap();
    });
    assert_eq!(fs::read(&path).unwrap(), b"other output\n");
    assert_eq!(bytes.unwrap(), b"case output\n");
}

#[test]
fn a_log_read_preserves_the_offset_shared_by_a_case_writer() {
    use std::io::{Seek, SeekFrom};

    let scratch = Scratch::new("quint-log-offset");
    let path = scratch.0.join(LOG_NAME);
    let log = create_log(&path).unwrap();
    let mut writer = log.try_clone().unwrap();
    writer.write_all(b"Quint output\n").unwrap();
    writer.seek(SeekFrom::Start(4096)).unwrap();

    assert_eq!(read_case_log(&log, &path).unwrap(), b"Quint output\n");
    assert_eq!(writer.stream_position().unwrap(), 4096);
}

#[test]
fn a_missing_program_is_a_start_failure() {
    let scratch = Scratch::new("quint-run");
    let log = File::create(scratch.0.join("quint.log")).unwrap();
    let argv = [OsString::from("/nonexistent/quint")];
    let ended = bounded(&Interrupt::new(), LONG, SHORT, || {
        case_child(&argv, &scratch.0, &Environ::new(), &log)
    });
    let error = ended.unwrap_err();
    assert!(
        matches!(error, ProcessError::Start(ref why) if why.kind() == io::ErrorKind::NotFound),
        "{error}"
    );
}

/// The option that narrows one socket's range of local ports, which `libc` does not name:
/// `IP_LOCAL_PORT_RANGE` of the kernel's `linux/in.h`, from Linux 6.3.
const IP_LOCAL_PORT_RANGE: libc::c_int = 51;

/// Narrows `socket`'s range of local ports to `only`. A socket that then asks the kernel for any port
/// is given `only` or none, so the kernel's answer for that one number is the same at every start.
fn narrow(socket: &OwnedFd, only: u16) {
    let range = u32::from(only) << 16 | u32::from(only);
    set_option(
        socket,
        libc::IPPROTO_IP,
        IP_LOCAL_PORT_RANGE,
        range.cast_signed(),
    )
    .unwrap();
}

/// A TCP socket as another program of the host opens one for `address`: of that address's family, and
/// an IPv6 one kept to IPv6 alone where `only6`.
fn other(address: IpAddr, only6: bool) -> OwnedFd {
    let family = if address.is_ipv4() {
        libc::AF_INET
    } else {
        libc::AF_INET6
    };
    // SAFETY: `socket` takes three integers and touches no memory of the caller.
    let fd = unsafe { libc::socket(family, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    assert!(fd >= 0, "{}", io::Error::last_os_error());
    // SAFETY: `socket` returned `fd` open, and nothing else owns it.
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    if family == libc::AF_INET6 {
        set_option(&socket, libc::IPPROTO_IPV6, libc::IPV6_V6ONLY, only6.into()).unwrap();
    }
    socket
}

type Act = unsafe extern "C" fn(libc::c_int, *const libc::sockaddr, libc::socklen_t) -> libc::c_int;

/// The local port of `socket` behind `act`, which is `libc::bind` or `libc::connect`, with `address`
/// at `port`.
fn named(socket: &OwnedFd, act: Act, address: IpAddr, port: u16) -> io::Result<u16> {
    let fd = socket.as_raw_fd();
    let status = match address {
        IpAddr::V4(ip) => {
            // SAFETY: an all-zero `sockaddr_in` is a valid value of it.
            let mut raw: libc::sockaddr_in = unsafe { std::mem::zeroed() };
            raw.sin_family = libc::AF_INET as libc::sa_family_t;
            raw.sin_port = port.to_be();
            raw.sin_addr.s_addr = u32::from(ip).to_be();
            let length = size_of_val(&raw) as libc::socklen_t;
            // SAFETY: `raw` is a readable address of `length` bytes that outlives the call.
            unsafe { act(fd, (&raw const raw).cast(), length) }
        }
        IpAddr::V6(ip) => {
            // SAFETY: an all-zero `sockaddr_in6` is a valid value of it.
            let mut raw: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
            raw.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            raw.sin6_port = port.to_be();
            raw.sin6_addr.s6_addr = ip.octets();
            let length = size_of_val(&raw) as libc::socklen_t;
            // SAFETY: `raw` is a readable address of `length` bytes that outlives the call.
            unsafe { act(fd, (&raw const raw).cast(), length) }
        }
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    let named = TcpStream::from(socket.try_clone()?).local_addr()?;
    Ok(named.port())
}

/// Each address another program binds, and whether its IPv6 socket keeps to IPv6 alone.
const OTHERS: [(IpAddr, bool); 6] = [
    (IpAddr::V4(Ipv4Addr::LOCALHOST), false),
    (IpAddr::V4(Ipv4Addr::UNSPECIFIED), false),
    (IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)), false),
    (IpAddr::V6(Ipv6Addr::LOCALHOST), false),
    (IpAddr::V6(Ipv6Addr::UNSPECIFIED), false),
    (IpAddr::V6(Ipv6Addr::UNSPECIFIED), true),
];

fn claimed() -> (u16, OwnedFd) {
    match claim_port(free_port, &Interrupt::new()).unwrap() {
        PortClaim::Claimed(port, held) => (port, held),
        PortClaim::Stopped(signal) => panic!("signal {signal} stopped the test's claim"),
    }
}

/// A draw of a claim that asks the kernel for `only` and for no other number.
fn narrowed(only: u16) -> io::Result<(u16, OwnedFd)> {
    let socket = claim_socket()?;
    narrow(&socket, only);
    hold_port(socket)
}

/// The case's own client connects from any port, and so does every other program of the host. The
/// kernel gives such a connection a number that no bound socket holds, and a claim that holds the
/// number for UDP alone leaves it free for each of them.
#[test]
fn no_outgoing_connection_that_asks_for_any_port_gets_a_claimed_number() {
    let (port, _held) = claimed();
    let refused = |peer: IpAddr, to: u16| {
        let asking = other(peer, false);
        narrow(&asking, port);
        let given = named(&asking, libc::connect, peer, to);
        assert_eq!(
            given.map_err(|error| error.raw_os_error()),
            Err(Some(libc::EADDRNOTAVAIL)),
            "{peer} at {to}"
        );
    };
    let mut played = 0;
    for peer in [
        IpAddr::from(Ipv4Addr::LOCALHOST),
        Ipv6Addr::LOCALHOST.into(),
    ] {
        // A host without the IPv6 loopback address has no such peer to connect to.
        let Ok(listener) = TcpListener::bind((peer, 0)) else {
            continue;
        };
        let to = listener.local_addr().unwrap().port();
        for _ in 0..16 {
            refused(peer, to);
        }
        played += 1;
    }
    assert!(played >= 1, "the IPv6 loopback address alone can be absent");
    // The case's own client: with no listener on the number yet, a connection to the number that
    // was given the number as its local port would meet itself and hold the number.
    refused(Ipv4Addr::LOCALHOST.into(), port);
}

/// Another program's listener asks for any port as well. The kernel holds such a bind against the
/// sockets whose address meets its own, so a claim on the IPv4 loopback address leaves the number to
/// a bind on the IPv6 one, on an IPv6 socket without IPv4, and on another address of the host.
#[test]
fn no_bind_that_asks_for_any_port_gets_a_claimed_number_on_any_address() {
    let (port, _held) = claimed();
    let mut played = 0;
    for (address, only6) in OTHERS {
        // An address the host does not hold is no road: no program binds it.
        if named(&other(address, only6), libc::bind, address, 0).is_err() {
            continue;
        }
        for reuse in [false, true] {
            let asking = other(address, only6);
            set_option(&asking, libc::SOL_SOCKET, libc::SO_REUSEADDR, reuse.into()).unwrap();
            narrow(&asking, port);
            let given = named(&asking, libc::bind, address, 0);
            assert_eq!(
                given.map_err(|error| error.kind()),
                Err(io::ErrorKind::AddrInUse),
                "{address}, IPv6 alone: {only6}, SO_REUSEADDR: {reuse}"
            );
        }
        played += 1;
    }
    assert!(played >= 5, "the IPv6 loopback address alone can be absent");
}

/// A program that names the number itself is refused it without `SO_REUSEADDR` and gets it with the
/// option, as the case's server does: a claim that lets the server in keeps no such program out.
#[test]
fn a_bind_that_names_a_claimed_number_gets_it_with_the_option_alone() {
    let (port, _held) = claimed();
    let mut played = 0;
    for (address, only6) in OTHERS {
        if named(&other(address, only6), libc::bind, address, 0).is_err() {
            continue;
        }
        let naming = other(address, only6);
        let given = named(&naming, libc::bind, address, port);
        assert_eq!(
            given.map_err(|error| error.kind()),
            Err(io::ErrorKind::AddrInUse),
            "{address}, IPv6 alone: {only6}"
        );
        set_option(&naming, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1).unwrap();
        let given = named(&naming, libc::bind, address, port);
        assert_eq!(given.ok(), Some(port), "{address}, IPv6 alone: {only6}");
        played += 1;
    }
    assert!(played >= 5, "the IPv6 loopback address alone can be absent");
}

/// The server binds the wildcard address of both families, so a number that a socket of any address
/// holds is no number for it. A draw on the IPv4 loopback address takes such a number.
#[test]
fn a_number_that_another_socket_holds_on_any_address_is_no_draw_of_a_claim() {
    let refused = |number: u16| {
        let drawn = narrowed(number).map(|(port, _)| port);
        drawn.map_err(|error| error.kind())
    };
    let peer = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let to = peer.local_addr().unwrap().port();
    let beside = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
    let connected = other(beside, false);
    let number = named(&connected, libc::bind, beside, 0).unwrap();
    named(&connected, libc::connect, Ipv4Addr::LOCALHOST.into(), to).unwrap();
    assert_eq!(refused(number), Err(io::ErrorKind::AddrInUse));
    // The host's IPv6 loopback address, where it holds one.
    if let Ok(listener) = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)) {
        let number = listener.local_addr().unwrap().port();
        assert_eq!(refused(number), Err(io::ErrorKind::AddrInUse));
    }
    // A server of an earlier case that still listens.
    let earlier = server(Ipv6Addr::UNSPECIFIED.into(), 0).unwrap();
    let number = earlier.local_addr().unwrap().port();
    assert_eq!(refused(number), Err(io::ErrorKind::AddrInUse));
}

/// The server's socket as its runtime opens it on `wildcard`: `SO_REUSEADDR` set, and IPv4 beside an
/// IPv6 one. It is bound to `port` and listens.
fn server(wildcard: IpAddr, port: u16) -> io::Result<TcpListener> {
    let socket = other(wildcard, false);
    set_option(&socket, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
    named(&socket, libc::bind, wildcard, port)?;
    // SAFETY: `listen` takes two integers and touches no memory of the caller.
    if unsafe { libc::listen(socket.as_raw_fd(), 16) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(socket.into())
}

/// A claim that listened, or one without `SO_REUSEADDR`, would keep other programs off the number
/// and the case's own server with them.
#[test]
fn a_server_with_the_option_listens_on_a_claimed_number_and_no_second_one_does() {
    let (port, _held) = claimed();
    for wildcard in [
        IpAddr::from(Ipv6Addr::UNSPECIFIED),
        Ipv4Addr::UNSPECIFIED.into(),
    ] {
        let listener = server(wildcard, port).unwrap();
        let client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let (served, _) = listener.accept().unwrap();
        assert_eq!(
            served.peer_addr().unwrap().port(),
            client.local_addr().unwrap().port()
        );
        let second = server(wildcard, port).map(|_| ());
        assert_eq!(
            second.map_err(|error| error.kind()),
            Err(io::ErrorKind::AddrInUse),
            "{wildcard}"
        );
    }
}

#[test]
fn a_free_port_is_one_no_socket_holds() {
    let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = held.local_addr().unwrap().port();
    for _ in 0..20 {
        let (drawn, _socket) = free_port().unwrap();
        assert_ne!(drawn, 0);
        assert_ne!(drawn, port);
    }
    drop(held);
}

#[test]
fn a_claimed_port_makes_the_next_claim_draw_again_and_a_closed_claim_frees_it() {
    let interrupt = Interrupt::new();
    let claimed = |draw: &dyn Fn() -> io::Result<(u16, OwnedFd)>| {
        let PortClaim::Claimed(port, socket) = claim_port(draw, &interrupt).unwrap() else {
            panic!("the test claims a port");
        };
        (port, socket)
    };
    for _ in 0..8 {
        let (port, claim) = claimed(&free_port);
        // The second claim's first draw asks for the first claim's number alone, and the kernel
        // refuses it that number.
        let draws = Cell::new(0);
        let (other, second) = claimed(&|| {
            draws.set(draws.get() + 1);
            if draws.get() == 1 {
                narrowed(port)
            } else {
                free_port()
            }
        });
        assert_eq!(draws.get(), 2);
        assert_ne!(other, port);
        drop(second);
        drop(claim);
        match narrowed(port) {
            Ok((third, _socket)) => {
                assert_eq!(third, port);
                return;
            }
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => (),
            Err(error) => panic!("bind after the claim's drop failed: {error}"),
        }
    }
    panic!("an uncontended port is available after its claim drops");
}

#[test]
fn a_recorded_signal_stops_port_claims_before_a_draw_or_after_a_successful_draw() {
    let before = Interrupt::new();
    before.record(libc::SIGTERM);
    let first = claim_port(|| panic!("the stopped case draws no port"), &before).unwrap();
    assert!(matches!(first, PortClaim::Stopped(libc::SIGTERM)));

    let during = Interrupt::new();
    let drawn = Cell::new(0);
    let first = claim_port(
        || {
            during.record(libc::SIGINT);
            let (port, socket) = free_port()?;
            drawn.set(port);
            Ok((port, socket))
        },
        &during,
    )
    .unwrap();
    assert!(matches!(first, PortClaim::Stopped(libc::SIGINT)));
    // The stopped claim keeps no socket on the number it drew.
    let port = drawn.get();
    let fresh = claim_port(|| narrowed(port), &Interrupt::new()).unwrap();
    assert!(matches!(fresh, PortClaim::Claimed(n, _) if n == port));
}

#[test]
fn repeated_port_collisions_stop_at_the_draw_limit() {
    let (port, _held) = free_port().unwrap();
    let draws = Cell::new(0);
    let error = claim_port(
        || {
            let draw = draws.get() + 1;
            assert!(draw <= PORT_DRAWS);
            draws.set(draw);
            narrowed(port)
        },
        &Interrupt::new(),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AddrInUse);
    assert_eq!(draws.get(), PORT_DRAWS);
}

#[test]
fn a_name_in_the_case_s_directory_is_one_plain_file_name() {
    for name in ["session.qnt", "witness²", "typecheck"] {
        assert_eq!(plain(name).unwrap(), Path::new(name), "{name}");
    }
    for name in ["", ".", "..", "/etc", "a/b", "a/", "../x", "a\0b"] {
        assert!(plain(name).is_err(), "{name}");
    }
}

/// A search path splits at each colon and quotes none, so `bin` under such a directory cannot be
/// one entry of the case's `PATH`: the refusal names the directory and makes nothing in it, for a
/// session replay and for a replay of another family. The colon stands in a directory above the
/// case's, as an output directory gives it, and in the directory's own name, as a case's name
/// gives it. The check reads the path's bytes: the third directory holds its colon two above the
/// case's, beside a byte outside UTF-8, as an output path can. The colon of the directory's path
/// alone is refused: the sibling's path holds a byte outside UTF-8 and no colon, and its `bin`,
/// with the shim in it, opens the returned `PATH` ahead of the inherited value. The sibling's
/// selected binary holds a colon in its path, which the shim names and no search path holds.
#[test]
fn a_replay_case_s_directory_whose_path_holds_a_colon_is_refused_ahead_of_its_bin() {
    let scratch = Scratch::new("quint-replay");
    let environ = vec![
        ("CARGO_TERM_QUIET".into(), "true".into()),
        ("PATH".into(), "/usr/bin:/bin".into()),
    ];
    for below in [
        OsStr::new("output:held/case"),
        OsStr::new("case:held"),
        OsStr::from_bytes(b"above:\xffheld/output/case"),
    ] {
        let directory = scratch.0.join(below);
        fs::create_dir_all(&directory).unwrap();
        let sentence = format!(
            "{directory:?}: holds a colon, so its bin cannot be one entry of the case's PATH"
        );
        for session in [false, true] {
            let refused =
                replay_environment(OsStr::new("/opt/quint"), session, &directory, &environ);
            assert_eq!(refused.as_ref(), Err(&sentence), "session: {session}");
            assert_eq!(fs::read_dir(&directory).unwrap().count(), 0, "{below:?}");
        }
    }
    let sibling = scratch.0.join(OsStr::from_bytes(b"plain\xffheld"));
    fs::create_dir(&sibling).unwrap();
    let taken = replay_environment(OsStr::new("/opt/quint:held"), false, &sibling, &environ);
    let mut path = sibling.join("bin").into_os_string();
    path.push(":/usr/bin:/bin");
    let quiet = ("CARGO_TERM_QUIET".into(), "false".into());
    assert_eq!(taken, Ok(vec![("PATH".into(), path), quiet]));
    assert!(sibling.join("bin/quint").is_file());
}

/// A sentence names its path in a form from which a reader can tell which path it was: a byte
/// outside UTF-8 and a line feed stand as escapes between double quotes, so the path's field stays
/// one line, and two names that differ in such a byte alone give two sentences. A backslash of the
/// name stands doubled, so a name that spells an escape reads otherwise than the byte it spells.
#[test]
fn a_path_sentence_escapes_a_byte_outside_utf_8_and_a_line_feed_between_double_quotes() {
    let scratch = Scratch::new("quint-path-form");
    let exists = io::Error::from_raw_os_error(libc::EEXIST);
    let parent = format!("{:?}", scratch.0);
    let parent = parent.strip_suffix('"').unwrap();
    for (name, written) in [
        (&b"out\xffput"[..], r"out\xFFput"),
        (b"out\xfeput", r"out\xFEput"),
        (b"out\nput", r"out\nput"),
        (br"out\xFFput", r"out\\xFFput"),
    ] {
        let standing = scratch.0.join(OsStr::from_bytes(name));
        fs::create_dir(&standing).unwrap();
        let sentence = format!("{parent}/{written}\": {exists}");
        assert_eq!(mkdir(&standing), Err(sentence));
    }
}

/// The search of a case's `PATH` passes over a shim that it cannot execute and starts the next
/// program of that name, so a shim that lost its execute bits behind its write is refused, for both
/// kinds of replay and for a temporal case. The kernel grants no process, user 0 included, execution
/// of a regular file with no execute bit.
#[test]
fn a_shim_that_cannot_be_executed_is_refused_with_its_path_and_the_system_s_reason() {
    let scratch = Scratch::new("quint-shim-mode");
    let environ = vec![("PATH".into(), "/usr/bin:/bin".into())];
    let quint = OsStr::new("/opt/quint");
    let denied = io::Error::from_raw_os_error(libc::EACCES);
    for (case, name, script) in [
        ("replay", "quint", shim(quint, false)),
        ("session", "quint", shim(quint, true)),
        ("temporal", "java", "#!/bin/sh\n".into()),
    ] {
        let directory = scratch.0.join(case);
        fs::create_dir(&directory).unwrap();
        let refused = first_on_path_then(&directory, name, &script, &environ, |shim| {
            fs::set_permissions(shim, fs::Permissions::from_mode(0o644)).unwrap();
        });
        let sentence = format!(
            "{:?}: cannot be executed, so the search of the case's PATH would pass it over: {denied}",
            directory.join("bin").join(name)
        );
        assert_eq!(refused, Err(sentence), "{case}");
    }
}

#[test]
fn a_temporal_case_s_java_puts_the_jar_ahead_of_the_class_path_of_tlc_alone() {
    let scratch = Scratch::new("quint-temporal");
    let jar = scratch.0.join("it's a jar.jar");
    fs::write(&jar, "").unwrap();
    let real = scratch.0.join("jdk");
    fs::create_dir(&real).unwrap();
    let told = b"#!/bin/sh\nprintf '%s\\n' \"PATH=$PATH\" \"$@\"\n";
    write_new(&real.join("java"), told, Some(0o755)).unwrap();
    let inherited = format!("{}:/usr/bin:/bin", real.display());
    let environ: Environ = vec![("PATH".into(), inherited.clone().into())];
    let directory = scratch.0.join("case");
    fs::create_dir(&directory).unwrap();
    let given = tlc_environment(&directory, &jar, &environ).unwrap();
    let ahead = format!("{}:/lib/apalache.jar", jar.display());
    let rows: [(&[&str], &[&str]); 4] = [
        (
            &["-Xmx8G", "-cp", "/lib/apalache.jar", "tlc2.TLC", "a b", ""],
            &["-Xmx8G", "-cp", &ahead, "tlc2.TLC", "a b", ""],
        ),
        (&["-version"], &["-version"]),
        (
            &["-cp", "/lib/apalache.jar", "at.forsyte.apalache.tla.Tool"],
            &["-cp", "/lib/apalache.jar", "at.forsyte.apalache.tla.Tool"],
        ),
        (
            &["-jar", "/lib/apalache.jar", "server"],
            &["-jar", "/lib/apalache.jar", "server"],
        ),
    ];
    for (words, wanted) in rows {
        let mut java = std::process::Command::new("/bin/sh");
        java.args(["-c", "exec java \"$@\"", "sh"]).args(words);
        java.env_clear().envs(given.iter().cloned());
        let output = java.output().unwrap();
        assert!(output.status.success(), "{words:?}: {output:?}");
        let mut lines = vec![format!("PATH={inherited}")];
        lines.extend(wanted.iter().map(|word| (*word).to_owned()));
        let printed = String::from_utf8(output.stdout).unwrap();
        assert_eq!(printed, lines.join("\n") + "\n", "{words:?}");
    }
}

#[test]
fn a_run_copies_the_jar_that_its_checkout_declares_and_no_other() {
    let scratch = Scratch::new("quint-jar");
    let held = |name: &str, bytes: &str| {
        let path = scratch.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    };
    let (own, other) = (held("own.jar", "own"), held("other.jar", "other"));
    let (colon, absent) = (held("a:b.jar", "own"), scratch.0.join("absent.jar"));
    let registry = scratch.0.join("verification/tlc");
    fs::create_dir_all(&registry).unwrap();
    // The SHA-256 of the three bytes `own`.
    let digest = "5b3975651c3cab92d044c096dc30a1c2d9525497457472de48c51ecb363d1f4a";
    let declared =
        format!("{{\"jar\": {{\"sha256\": \"{digest}\", \"banner\": \"TLC2 Version\"}}}}\n");
    fs::write(registry.join("expected.json"), declared).unwrap();
    let output = scratch.0.join("out");
    fs::create_dir(&output).unwrap();
    let copy = output.join("tla2tools.jar");
    let taken = |jar: Option<&Path>| {
        let named = jar.map(|jar| ("TLA_TOOLS_JAR".into(), jar.as_os_str().to_owned()));
        let environ: Environ = named.into_iter().collect();
        let copied = ToolsJar::copied(&scratch.0, &environ, &output);
        assert_eq!(copied.is_ok(), copy.exists(), "{jar:?}");
        copied.map(|jar| (jar.path, jar.digest))
    };
    let unnamed = "TLA_TOOLS_JAR names no tla2tools.jar".to_owned();
    assert_eq!(taken(None), Err(unnamed.clone()));
    assert_eq!(taken(Some(&absent)), Err(unnamed));
    let split = format!(
        "the jar path {} holds a colon, which splits a Java class path",
        colon.display()
    );
    assert_eq!(taken(Some(&colon)), Err(split));
    let differs = format!(
        "the jar {} digests to d9298a10d1b0735837dc4bd85dac641b0f3cef27a47e5d53a54f2f3f5b2fcffa, declared {digest}",
        other.display()
    );
    assert_eq!(taken(Some(&other)), Err(differs));
    let environ: Environ = vec![("TLA_TOOLS_JAR".into(), own.as_os_str().to_owned())];
    let beyond = scratch.0.join("out\u{e9}");
    fs::create_dir(&beyond).unwrap();
    let refused = ToolsJar::copied(&scratch.0, &environ, &beyond).err();
    let named = beyond.join("tla2tools.jar");
    let decoded = format!(
        "the jar path {} holds a byte outside ASCII, which Java's decode of a class path can change",
        named.display()
    );
    assert_eq!(refused, Some(decoded));
    assert!(!named.exists());
    assert_eq!(taken(Some(&own)), Ok((copy.clone(), digest.to_owned())));
    assert_eq!(fs::read(&copy).unwrap(), b"own");
    assert_eq!(fs::metadata(&copy).unwrap().mode() & 0o777, 0o444);
}

#[test]
fn a_temporal_case_with_no_checked_jar_starts_nothing_and_another_tlc_case_asks_for_none() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let loaded = crate::quint_check::DISPATCH.load_cases(&source).unwrap();
    let scratch = Scratch::new("quint-temporal-refused");
    let quint = scratch.0.join("quint");
    let started = scratch.0.join("started");
    let body = format!("#!/bin/sh\necho >> '{}'\nexit 3\n", started.display());
    write_new(&quint, body.as_bytes(), Some(0o755)).unwrap();
    let environ: Environ = vec![("PATH".into(), "/usr/bin:/bin".into())];
    for (name, starts) in [("tail-progress", false), ("tail-safety", true)] {
        let mut cases = loaded.cases().iter();
        let case = cases.find(|case| case.fields().name == name).unwrap();
        let (interrupt, mut out) = (Interrupt::new(), Vec::new());
        let end = Runner::new(&environ, &interrupt, &mut out).run_case(
            &loaded,
            case,
            &source,
            &scratch.0,
            quint.as_os_str(),
            &Integer::from(1u64),
        );
        assert_eq!(started.exists(), starts, "{name}: {end:?}");
        if !starts {
            let refused = format!("{name}: the run holds no TLA+ tools jar");
            assert_eq!(end, End::Failed(refused));
        }
    }
}

#[test]
fn the_shims_hold_the_recorded_bytes_of_each_path() {
    assert_eq!(SHIM_ROWS.len(), 10);
    for row in SHIM_ROWS.iter() {
        let row = object(row);
        let path = unhex(text(row.get("path").unwrap()));
        let quint = OsStr::from_bytes(&path);
        for (shim, made) in [
            ("session", shim(quint, true)),
            ("family", shim(quint, false)),
        ] {
            if let Value::String(bytes) = row.get(shim).unwrap() {
                let recorded = unhex(bytes.to_str().unwrap());
                assert_eq!(made.as_bytes(), recorded, "{shim} of {path:?}");
                continue;
            }
            let raised = row.get(&format!("{shim}_raised")).unwrap();
            assert_eq!(text(raised), "UnicodeEncodeError");
            assert!(std::str::from_utf8(&path).is_err());
            let quoted = [b"'", &path[..], b"'"].concat();
            let held = made.as_bytes().windows(quoted.len()).any(|w| w == quoted);
            assert!(held, "{shim} of {path:?}");
        }
    }
}

#[test]
fn the_shim_rows_name_the_tree_s_runner() {
    let Value::Object(document) = crate::json::parse_unique(SHIMS).unwrap() else {
        panic!("the document is an object")
    };
    let head = object(document.get("recorded").unwrap());
    assert_eq!(text(head.get("python").unwrap()), "3.9.25");
    assert_eq!(
        crate::quint_check::sweep_tests::frozen_blob("quint/check.py"),
        text(head.get("blob").unwrap())
    );
    assert!(!SHIMS.contains("/home/") && !SHIMS.contains("/data/"));
}
