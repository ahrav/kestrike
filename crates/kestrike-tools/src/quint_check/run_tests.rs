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

const SHIMS: &str = include_str!("run_shims_recorded.json");
const SHORT: Duration = Duration::from_secs(1);
const LONG: Duration = Duration::from_secs(60);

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
    assert_eq!(cases.len(), 2607);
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
    let at = Instant::now();
    let ended = bounded(interrupt, limits.0, limits.1, || {
        let child = test_run::start_with_files(
            &argv,
            log.try_clone().unwrap(),
            log.try_clone().unwrap(),
            Some(&scratch.0),
            &environ,
        )
        .unwrap()
        .unwrap();
        started(&child, &scratch.0);
        Ok(child)
    })
    .map_err(|error| error.to_string());
    Ran {
        scratch,
        ended,
        took: at.elapsed(),
    }
}

impl Ran {
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.scratch.0.join(name)).unwrap()
    }

    fn pids(&self) -> Vec<u32> {
        self.read("pids")
            .lines()
            .map(|line| line.parse().unwrap())
            .collect()
    }
}

fn gone(pid: u32) -> bool {
    let limit = Instant::now() + Duration::from_secs(5);
    while Instant::now() < limit {
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => return true,
            Ok(stat)
                if stat
                    .rsplit_once(") ")
                    .is_some_and(|(_, rest)| rest.starts_with('Z')) =>
            {
                return true;
            }
            Ok(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
    false
}

fn lines(path: &Path, count: usize) -> bool {
    let limit = Instant::now() + Duration::from_secs(10);
    while Instant::now() < limit {
        let read = fs::read_to_string(path).unwrap_or_default();
        if read.ends_with('\n') && read.lines().count() >= count {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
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
    let run = ran(
        &leader_of("sleep 60"),
        (SHORT, SHORT),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Deadline));
    assert!(run.took < SHORT * 10);
    let pids = run.pids();
    assert_eq!(pids.len(), 2);
    assert!(pids.into_iter().all(gone));
}

#[test]
fn a_zero_deadline_wins_over_a_leader_already_exited_at_the_first_poll() {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::{Command, Stdio};

    let mut leader = Command::new("/bin/sh")
        .args(["-c", "read -r line; exit 0"])
        .env_clear()
        .process_group(0)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let id = leader.id();
    let leader_fd = process::pidfd(id);
    let mut member = Command::new("/bin/sleep")
        .arg("60")
        .env_clear()
        .process_group(id.try_into().unwrap())
        .spawn();
    drop(leader.stdin.take());
    let fast_exit = process::leader_left_within(id, Duration::from_secs(10), POLL, &|| false);
    let live = member.as_mut().ok().map(Child::try_wait);

    let ended = bounded(&Interrupt::new(), Duration::ZERO, SHORT, || Ok(leader));
    let leader_wait = leader_fd.map(|fd| {
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::uninit();
        // SAFETY: The descriptor pins the leader, and the writable result lives through the call.
        let result = unsafe {
            libc::waitid(
                libc::P_PIDFD,
                fd.as_raw_fd().try_into().unwrap(),
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOHANG,
            )
        };
        if result == -1 {
            io::Error::last_os_error().raw_os_error()
        } else {
            None
        }
    });
    let mut member = member.unwrap();
    let member_end = process::exited_within(&mut member, Duration::from_secs(5), None);
    if !matches!(member_end, Ok(Some(_))) {
        let _ = member.kill();
        let _ = process::exited_within(&mut member, Duration::from_secs(5), None);
    }

    assert_eq!(fast_exit.unwrap(), Leader::Exited);
    assert!(
        matches!(live, Some(Ok(None))),
        "the member starts live: {live:?}"
    );
    assert_eq!(ended.unwrap(), Bounded::Deadline);
    assert_eq!(
        leader_wait.unwrap(),
        Some(libc::ECHILD),
        "the runner reaps the leader"
    );
    let signal = member_end.unwrap().and_then(|status| status.signal());
    assert!(
        matches!(signal, Some(libc::SIGTERM | libc::SIGKILL)),
        "the runner stops the group member: {signal:?}"
    );
}

#[test]
fn the_deadline_kills_a_descendant_that_ignores_sigterm() {
    let child = "sh -c 'trap \"\" TERM; sleep 60'";
    let run = ran(
        &leader_of(child),
        (SHORT, LONG),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Deadline));
    assert!(run.took < LONG, "the grace ends at the leader's exit");
    assert!(run.pids().into_iter().all(gone));
}

#[test]
fn the_deadline_kills_a_leader_that_ignores_sigterm_behind_the_grace() {
    let script = format!("trap '' TERM; {}", leader_of("sleep 60"));
    let run = ran(&script, (SHORT, SHORT), &Interrupt::new(), &mut |_, _| ());
    assert_eq!(run.ended, Ok(Bounded::Deadline));
    assert!(
        run.took >= SHORT * 2,
        "the deadline and the grace both pass"
    );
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
    let script = "sleep 60 & echo $! > pids; exit 0";
    let run = ran(script, (LONG, SHORT), &interrupt, &mut |_, directory| {
        assert!(lines(&directory.join("pids"), 1));
        interrupt.record(libc::SIGINT);
    });
    assert_eq!(run.ended, Ok(Bounded::Stopped(libc::SIGINT)));
    assert!(run.pids().into_iter().all(gone));
}

#[test]
fn a_signal_recorded_during_the_wait_stops_the_group() {
    let interrupt = Interrupt::new();
    let run = thread::scope(|scope| {
        let interrupt = &interrupt;
        ran(
            &leader_of("sleep 60"),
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
    let end = run_bounded(
        &argv,
        &scratch.0,
        &Environ::new(),
        &log,
        LONG,
        SHORT,
        &Interrupt::new(),
    );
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
        Err(format!("{}: {error}", path.display()))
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
        Err(format!(
            "{}: is not the log opened for this case",
            path.display()
        ))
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
    let ended = run_bounded(
        &argv,
        &scratch.0,
        &Environ::new(),
        &log,
        LONG,
        SHORT,
        &Interrupt::new(),
    );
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
    for name in ["", ".", "..", "/etc", "a/b", "a/", "../x"] {
        assert!(plain(name).is_err(), "{name}");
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
