use std::cell::Cell;
use std::ffi::OsStr;
use std::fs;
use std::net::TcpListener;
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

#[test]
fn a_free_port_is_one_no_socket_holds() {
    let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = held.local_addr().unwrap().port();
    for _ in 0..20 {
        let drawn = free_port().unwrap();
        assert_ne!(drawn, 0);
        assert_ne!(drawn, port);
    }
    drop(held);
}

#[test]
fn a_claimed_port_makes_the_next_claim_draw_again_and_a_closed_claim_frees_it() {
    let interrupt = Interrupt::new();
    let claimed = |draw: &dyn Fn() -> io::Result<u16>| {
        let PortClaim::Claimed(port, socket) = claim_port(draw, &interrupt).unwrap() else {
            panic!("the test claims a port");
        };
        (port, socket)
    };
    for _ in 0..8 {
        let (port, claim) = claimed(&free_port);
        let first = Cell::new(Some(port));
        let (other, second) = claimed(&|| first.take().map_or_else(free_port, Ok));
        assert_ne!(other, port);
        drop(second);
        drop(claim);
        match UdpSocket::bind((Ipv4Addr::LOCALHOST, port)) {
            Ok(third) => {
                assert_eq!(third.local_addr().unwrap().port(), port);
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
    let port = free_port().unwrap();
    let first = claim_port(
        || {
            during.record(libc::SIGINT);
            Ok(port)
        },
        &during,
    )
    .unwrap();
    assert!(matches!(first, PortClaim::Stopped(libc::SIGINT)));
    let fresh = claim_port(|| Ok(port), &Interrupt::new()).unwrap();
    assert!(matches!(fresh, PortClaim::Claimed(n, _) if n == port));
}

#[test]
fn repeated_port_collisions_stop_at_the_draw_limit() {
    let held = std::net::UdpSocket::bind(("127.0.0.1", 0)).unwrap();
    let port = held.local_addr().unwrap().port();
    let draws = Cell::new(0);
    let error = claim_port(
        || {
            let draw = draws.get() + 1;
            assert!(draw <= PORT_DRAWS);
            draws.set(draw);
            Ok(port)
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
            let refused = replay_environment(
                OsStr::new("/opt/quint"),
                session,
                None,
                &directory,
                &environ,
            );
            assert_eq!(refused.as_ref(), Err(&sentence), "session: {session}");
            assert_eq!(fs::read_dir(&directory).unwrap().count(), 0, "{below:?}");
        }
    }
    let sibling = scratch.0.join(OsStr::from_bytes(b"plain\xffheld"));
    fs::create_dir(&sibling).unwrap();
    let taken = replay_environment(
        OsStr::new("/opt/quint:held"),
        false,
        None,
        &sibling,
        &environ,
    );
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

const REPLAY: &str = "capture-replay";
const CONTROL: &str = "capture-replay-mutant-side-list-emptied";
const RUN: &str = "quint run case.qnt --main captureCase";

/// The ends of the test of [`REPLAY`]: agreement, and the failure that [`CONTROL`] declares.
const AGREES: &str =
    "echo 'core replay: traces=4 actions=43 agreement=all'; echo 'test result: ok. 1 passed;'";
const DIFFERS: &str = "echo \"thread 'storage::capture_replay_tests::generated_capture_traces_replay' (7) panicked at a.rs:1:1:\"
    echo \"overflow: the committed trace differs from the model's\"
    echo 'test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s'; exit 101";

/// What a run of a capture replay left.
struct Replayed {
    end: End,
    /// The reports of a changed model in its log, in turn.
    said: String,
    /// The model that the selected Quint read beside each declared trace, where it read one.
    read: [Option<String>; 4],
    /// The status of each start that the stand-in made of `quint`.
    statuses: String,
}

/// Runs the capture replay `name` over the checkout's models, with its output and its stand-ins under `place` and `quint`
/// as the selected Quint. A stand-in takes Cargo's place. Behind the command `ahead` it makes the trace writer's copy of
/// the model in a directory of each declared trace and runs `start` there, and then it ends as the test does, by `ends`.
/// The caller's environment gives `marker` in the variable of the changed model, or leaves that variable out.
fn replayed(
    place: &Path,
    name: &str,
    quint: &Path,
    marker: Option<&Path>,
    [ahead, start, ends]: [&str; 3],
) -> Replayed {
    use crate::fixtures::tests::script;

    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = top.canonicalize().unwrap().join("quint");
    let loaded = crate::quint_check::DISPATCH.load_chosen(&source, &[REPLAY]);
    let loaded = loaded.unwrap();
    let named = |case: &&Case| case.fields().name == name;
    let case = loaded.cases().iter().find(named).unwrap();
    let (output, made) = (place.join("output"), place.join("made").join(name));
    let bin = made.join("bin");
    for directory in [&output, &bin] {
        fs::create_dir_all(directory).unwrap();
    }
    let cargo = format!(
        "#!/bin/sh\nSTAGED='{}/{name}/capture.qnt'\n{ahead}\n\
         for trace in reuse boundExcluded overflow visited; do\n\
         made='{}'/$trace\nmkdir \"$made\"\ncp quint/capture.qnt \"$made\"\n(cd \"$made\" || exit 9\n{start}\n)\n\
         echo $? >> '{}'\ndone\n{ends}\n",
        output.display(),
        made.display(),
        made.join("statuses").display()
    );
    script(&bin.join("cargo"), &cargo);
    let mut path = bin.into_os_string();
    path.push(":/usr/bin:/bin");
    let mut environ: Environ = vec![("PATH".into(), path)];
    environ.extend(marker.map(|marker| ("KESTRIKE_CHANGED_MODEL".into(), marker.into())));
    let (interrupt, mut out) = (Interrupt::new(), Vec::new());
    let end = Runner::new(&environ, &interrupt, &mut out).run_case(
        &loaded,
        case,
        &source,
        &output,
        quint.as_os_str(),
        &Integer::from(1u64),
    );
    let log = fs::read_to_string(output.join(name).join("quint.log")).unwrap();
    let reports = log.split_inclusive('\n');
    Replayed {
        end,
        said: reports
            .filter(|line| line.starts_with("quint-check: "))
            .collect(),
        read: ["reuse", "boundExcluded", "overflow", "visited"]
            .map(|trace| fs::read_to_string(made.join(trace).join("read.qnt")).ok()),
        statuses: fs::read_to_string(made.join("statuses")).unwrap(),
    }
}

/// A scratch directory with a stand-in for the selected Quint, which copies the model beside it, and the checkout's
/// model with the changed one.
fn capture_world() -> (Scratch, std::path::PathBuf, [String; 2]) {
    let scratch = Scratch::new("quint-control");
    let selected = scratch.0.join("selected");
    crate::fixtures::tests::script(&selected, "#!/bin/sh\ncp capture.qnt read.qnt\n");
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint/capture.qnt");
    let model = fs::read_to_string(model).unwrap();
    let emptied = model.replace("> CAP) st.side else", "> CAP) Set() else");
    assert_ne!(model, emptied);
    (scratch, selected, [model, emptied])
}

/// The report of the model `text` beside each declared trace, in turn.
fn four_reports(text: &str) -> String {
    let digest = crate::python::hexdigest(text.as_bytes());
    ["reuse", "boundExcluded", "overflow", "visited"]
        .map(|trace| format!("quint-check: Quint reads the changed model {digest} in {trace}\n"))
        .concat()
}

/// The Quint of a regeneration's control reads the staged model, whose one line is changed, in the place of the copy
/// that the writer made of the checkout's, beside each of the four traces. The replay's own Quint reads the writer's
/// copies. The control's log names the file that stands beside each trace, by its digest, and the replay's names none.
/// The control fails where the staged model is gone ahead of the first start: no Quint starts, and each start ends at the
/// failed copy's status. It fails where the committed model stands in the staged one's place, though its log names the
/// file that Quint read. It fails where the test ends in the declared words over no start of `quint`, as an ordinary replay
/// can, and where its log names another model. Called otherwise than the writer calls it, for the version, in other words
/// over the same file, over another file or in a directory of another name, the control's `quint` leaves the model that
/// stands there as it was. The runner names the staged model to it itself: the passing rows hold under a caller's
/// environment that leaves the variable out and under one that names another model in it.
#[test]
fn the_quint_of_a_regeneration_s_control_reads_the_staged_model_over_the_writer_s_copy() {
    let (_models, _, [model, emptied]) = capture_world();
    let (ran, failed) = ("0\n".repeat(4), "1\n".repeat(4));
    let printed = four_reports(&model);
    let printed = printed.lines().nth(2).unwrap();
    let unnamed = "the log does not say ahead of 'overflow: the committed trace differs from the model's' that Quint read the changed model for that trace";
    let another = "the log says that Quint read another model than the one staged for the case";
    let replaced = "is not the text that the runner staged";
    let marked = |call: &str| format!("echo marked > capture.qnt; {call}");
    let elsewhere =
        "mkdir other; cd other; echo marked > capture.qnt; quint run case.qnt && mv read.qnt ..";
    for (name, ahead, start, read, said, statuses, refusal) in [
        (REPLAY, "", RUN, Some(&*model), String::new(), &ran, None),
        (
            CONTROL,
            "",
            RUN,
            Some(&*emptied),
            four_reports(&emptied),
            &ran,
            None,
        ),
        (
            CONTROL,
            "mv \"$STAGED\" \"$STAGED.gone\"",
            RUN,
            None,
            String::new(),
            &failed,
            Some(unnamed),
        ),
        (
            CONTROL,
            "cp quint/capture.qnt \"$STAGED\"",
            RUN,
            Some(&*model),
            four_reports(&model),
            &ran,
            Some(replaced),
        ),
        (CONTROL, "", ":", None, String::new(), &ran, Some(unnamed)),
        (
            CONTROL,
            "",
            &*format!("echo '{printed}'"),
            None,
            format!("{printed}\n").repeat(4),
            &ran,
            Some(another),
        ),
        (
            CONTROL,
            "",
            &*marked("quint --version"),
            Some("marked\n"),
            String::new(),
            &ran,
            Some(unnamed),
        ),
        (
            CONTROL,
            "",
            &*marked("quint typecheck case.qnt"),
            Some("marked\n"),
            String::new(),
            &ran,
            Some(unnamed),
        ),
        (
            CONTROL,
            "",
            &*marked("quint run other.qnt"),
            Some("marked\n"),
            String::new(),
            &ran,
            Some(unnamed),
        ),
        (
            CONTROL,
            "",
            elsewhere,
            Some("marked\n"),
            String::new(),
            &ran,
            Some(unnamed),
        ),
    ] {
        let foreign = Some(Path::new("/elsewhere/capture.qnt"));
        let markers: &[_] = if refusal.is_none() {
            &[None, foreign]
        } else {
            &[None]
        };
        for &marker in markers {
            let row = format!("{name}: {marker:?}: {ahead}: {start}");
            let (scratch, selected, _) = capture_world();
            let ends = if name == CONTROL { DIFFERS } else { AGREES };
            let left = replayed(&scratch.0, name, &selected, marker, [ahead, start, ends]);
            assert_eq!(
                left.read,
                [read; 4].map(|read| read.map(str::to_owned)),
                "{row}"
            );
            assert_eq!(left.said, said, "{row}");
            assert_eq!(&left.statuses, statuses, "{row}");
            match (left.end, refusal) {
                (End::Passed(_), None) => {}
                (End::Failed(reason), Some(refusal)) if reason.ends_with(refusal) => {}
                (end, _) => panic!("{row}: {end:?}"),
            }
        }
    }
}

/// The `quint` that a control leaves in its directory gives a later replay that selects it the writer's own copies, which
/// hold the committed model: the later run is another one, though its writer calls `quint` in the same words beside
/// traces of the same names, and though its caller's environment names the control's staged model, which the runner
/// clears.
#[test]
fn a_later_replay_over_the_quint_of_a_control_runs_the_committed_model() {
    let (scratch, selected, [model, emptied]) = capture_world();
    let staged = scratch.0.join("output").join(CONTROL).join("capture.qnt");
    let marker = Some(&*staged);
    let first = replayed(&scratch.0, CONTROL, &selected, marker, ["", RUN, DIFFERS]);
    assert!(matches!(first.end, End::Passed(_)), "{:?}", first.end);
    assert_eq!(first.said, four_reports(&emptied));
    let left = staged.with_file_name("bin/quint");
    let second = replayed(&scratch.0, REPLAY, &left, marker, ["", RUN, AGREES]);
    assert_eq!(second.read, [(); 4].map(|()| Some(model.clone())));
    assert_eq!((&*second.said, &*second.statuses), ("", "0\n0\n0\n0\n"));
    assert!(matches!(second.end, End::Passed(_)), "{:?}", second.end);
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
